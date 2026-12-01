//! Direct video acquisition policy. Renderers own intent, visibility, and playback.

use super::{media_url_mimetype, verify_download, Media, MediaLoadingResult};
use crate::{Fetcher, RunState, GLOBALS};
use nostr_types::{FileMetadata, Url};
use std::future::Future;
use tokio::{sync::oneshot, task::AbortHandle};

/// Identity of the bytes a renderer is allowed to display. A hashless result
/// must never satisfy a checksummed occurrence of the same URL.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct VideoRequest {
    url: Url,
    sha256: Option<String>,
    volatile: bool,
}

impl VideoRequest {
    pub fn new(url: Url, volatile: bool, metadata: Option<&FileMetadata>) -> Self {
        Self {
            url,
            sha256: metadata.and_then(|metadata| metadata.x.clone()),
            volatile,
        }
    }

    pub fn url(&self) -> &Url {
        &self.url
    }
}

pub enum PreparedVideo {
    Local(Vec<u8>),
    Stream(Url),
}

#[derive(Clone, Copy)]
struct Settings {
    online_media: bool,
    prefer_streaming: bool,
}

impl Settings {
    fn current() -> Self {
        Self {
            online_media: Media::video_available(),
            prefer_streaming: GLOBALS.db().read_setting_net_load_media_prefer_streaming(),
        }
    }

    fn can_stream(self) -> bool {
        self.online_media && self.prefer_streaming
    }

    fn plan(self, request: &VideoRequest, renderer_can_stream: bool) -> Plan {
        if !self.online_media {
            return Plan::Disabled;
        }
        if request.sha256.is_some() || !renderer_can_stream || !self.prefer_streaming {
            return Plan::Download;
        }
        let url = request.url.as_url_crate_url();
        if matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none()
            && media_url_mimetype(url.path()).is_some_and(|mime| mime.starts_with("video/"))
        {
            Plan::Stream {
                cache_first: !request.volatile,
            }
        } else {
            Plan::Download
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Plan {
    Disabled,
    Download,
    Stream { cache_first: bool },
}

struct Pending<T> {
    result: oneshot::Receiver<T>,
    cancel: AbortHandle,
}

impl<T: Send + 'static> Pending<T> {
    fn spawn(work: impl Future<Output = T> + Send + 'static) -> Self {
        let (send, result) = oneshot::channel();
        let task = GLOBALS.runtime.spawn(async move {
            let _ = send.send(work.await);
            GLOBALS.notify_ui_redraw.notify_waiters();
        });
        Self {
            result,
            cancel: task.abort_handle(),
        }
    }
}

impl<T> Drop for Pending<T> {
    fn drop(&mut self) {
        self.cancel.abort();
    }
}

enum Phase {
    Probing(Pending<Option<PreparedVideo>>),
    Stream,
    Download {
        fallback: bool,
        pending: Option<Pending<Result<Vec<u8>, String>>>,
    },
    Local,
    Finished,
}

impl Phase {
    fn allowed(&self, settings: Settings) -> bool {
        settings.online_media
            && !matches!(self, Self::Finished)
            && (settings.prefer_streaming
                || !matches!(
                    self,
                    Self::Probing(_) | Self::Stream | Self::Download { fallback: true, .. }
                ))
    }

    fn fall_back(&mut self, settings: Settings) -> bool {
        if matches!(self, Self::Probing(_) | Self::Stream) && self.allowed(settings) {
            *self = Self::Download {
                fallback: true,
                pending: None,
            };
            true
        } else {
            false
        }
    }
}

/// One permitted playback attempt. Drop when intent or visibility is lost.
/// Only a stream probe or stream startup error can transition to a fallback.
pub struct VideoAcquisition {
    request: VideoRequest,
    phase: Phase,
}

impl Media {
    pub fn video_available() -> bool {
        video_network_allowed(
            GLOBALS.db().read_setting_net_load_media(),
            GLOBALS.db().read_setting_offline(),
            *GLOBALS.read_runstate.borrow(),
        )
    }

    /// Call only after consent and while the video widget is visible.
    pub fn acquire_video(
        &self,
        request: VideoRequest,
        renderer_can_stream: bool,
    ) -> Option<VideoAcquisition> {
        let phase = match Settings::current().plan(&request, renderer_can_stream) {
            Plan::Disabled => return None,
            Plan::Download => Phase::Download {
                fallback: false,
                pending: None,
            },
            Plan::Stream { cache_first } => {
                let url = request.url.clone();
                Phase::Probing(Pending::spawn(async move {
                    prepare_stream(
                        cache_first,
                        || GLOBALS.fetcher.read_fresh_cached(&url),
                        || async {
                            // Settings can change before the task starts or during cache I/O.
                            if !Settings::current().can_stream() {
                                return None;
                            }
                            Fetcher::resolve_video_stream(&url).await.ok()
                        },
                    )
                    .await
                }))
            }
        };
        Some(VideoAcquisition { request, phase })
    }
}

fn video_network_allowed(fetch_media: bool, offline: bool, runstate: RunState) -> bool {
    fetch_media && !offline && !runstate.going_offline()
}

async fn prepare_stream<C, P>(
    cache_first: bool,
    cached: impl FnOnce() -> C,
    probe: impl FnOnce() -> P,
) -> Option<PreparedVideo>
where
    C: Future<Output = Option<Vec<u8>>>,
    P: Future<Output = Option<Url>>,
{
    if cache_first {
        if let Some(bytes) = cached().await {
            return Some(PreparedVideo::Local(bytes));
        }
    }
    probe().await.map(PreparedVideo::Stream)
}

impl VideoAcquisition {
    /// Whether this attempt (including an already running player) may continue.
    pub fn is_allowed(&self) -> bool {
        self.phase.allowed(Settings::current())
    }

    /// Report failure before the remote renderer began playback. The next
    /// visible poll can download if the settings still permit the attempt.
    pub fn stream_start_failed(&mut self) -> bool {
        matches!(self.phase, Phase::Stream) && self.phase.fall_back(Settings::current())
    }

    /// Poll only while visible. Delivers a prepared source once.
    pub fn poll(&mut self) -> MediaLoadingResult<PreparedVideo> {
        let settings = Settings::current();
        if !self.phase.allowed(settings) {
            self.phase = Phase::Finished;
            return MediaLoadingResult::Disabled;
        }
        if let Phase::Probing(probe) = &mut self.phase {
            match probe.result.try_recv() {
                Ok(Some(prepared)) => {
                    self.phase = match prepared {
                        PreparedVideo::Local(_) => Phase::Local,
                        PreparedVideo::Stream(_) => Phase::Stream,
                    };
                    return MediaLoadingResult::Ready(prepared);
                }
                Err(oneshot::error::TryRecvError::Empty) => return MediaLoadingResult::Loading,
                Ok(None) | Err(oneshot::error::TryRecvError::Closed) => {
                    self.phase.fall_back(settings);
                }
            }
        }
        let Phase::Download { fallback, pending } = &mut self.phase else {
            return MediaLoadingResult::Disabled;
        };
        let pending = pending.get_or_insert_with(|| {
            let request = self.request.clone();
            let fallback = *fallback;
            Pending::spawn(async move {
                let settings = Settings::current();
                if !settings.online_media || (fallback && !settings.can_stream()) {
                    return Err("Video acquisition stopped".to_owned());
                }
                let bytes = GLOBALS
                    .fetcher
                    .download_video(&request.url, !request.volatile)
                    .await?;
                verify_download(bytes, request.sha256.as_deref()).map_err(str::to_owned)
            })
        });
        match pending.result.try_recv() {
            Ok(Ok(bytes)) => {
                self.phase = Phase::Local;
                MediaLoadingResult::Ready(PreparedVideo::Local(bytes))
            }
            Err(oneshot::error::TryRecvError::Empty) => MediaLoadingResult::Loading,
            Ok(Err(error)) => {
                self.phase = Phase::Finished;
                MediaLoadingResult::Failed(error)
            }
            Err(oneshot::error::TryRecvError::Closed) => {
                self.phase = Phase::Finished;
                MediaLoadingResult::Failed("Video download interrupted".to_owned())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, future::ready};

    const ENABLED: Settings = Settings {
        online_media: true,
        prefer_streaming: true,
    };

    fn request(url: &str) -> VideoRequest {
        VideoRequest::new(Url::try_from_str(url).unwrap(), false, None)
    }

    #[test]
    fn fetching_disabled_offline_or_shutting_down_suppresses_acquisition_and_playback() {
        for (fetch_media, offline, runstate) in [
            (false, false, RunState::Online),
            (true, true, RunState::Online),
            (true, false, RunState::Offline),
            (true, false, RunState::ShuttingDown),
        ] {
            let settings = Settings {
                online_media: video_network_allowed(fetch_media, offline, runstate),
                ..ENABLED
            };
            assert_eq!(
                settings.plan(&request("https://example.org/clip.mp4"), true),
                Plan::Disabled
            );
            assert!(!Phase::Local.allowed(settings));
            assert!(!Phase::Stream.allowed(settings));
            assert!(!Phase::Stream.fall_back(settings));
        }
        assert!(video_network_allowed(true, false, RunState::Online));
    }

    #[test]
    fn streaming_requires_preference_renderer_support_and_eligible_url() {
        let eligible = request("https://example.org/clip.MOV?signature=hidden");
        assert_eq!(
            ENABLED.plan(&eligible, true),
            Plan::Stream { cache_first: true }
        );
        assert_eq!(ENABLED.plan(&eligible, false), Plan::Download);
        assert_eq!(
            Settings {
                prefer_streaming: false,
                ..ENABLED
            }
            .plan(&eligible, true),
            Plan::Download
        );
        for url in [
            "ftp://example.org/clip.mp4",
            "https://user:pass@example.org/clip.mp4",
            "https://example.org/page.html?fake=.mp4",
        ] {
            assert_eq!(ENABLED.plan(&request(url), true), Plan::Download);
        }
    }

    #[test]
    fn declared_sha256_skips_probe_even_if_invalid_and_downloads_must_verify() {
        let mut checksummed = request("https://example.org/clip.mp4");
        for volatile in [true, false] {
            checksummed.volatile = volatile;
            checksummed.sha256 = Some(String::new());
            assert_eq!(ENABLED.plan(&checksummed, true), Plan::Download);
            assert_eq!(
                verify_download(b"video".to_vec(), checksummed.sha256.as_deref()),
                Err("Hash Mismatch")
            );
        }
        let digest = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(b"video"));
        checksummed.sha256 = Some(digest);
        assert_eq!(ENABLED.plan(&checksummed, true), Plan::Download);
        assert_eq!(
            verify_download(b"video".to_vec(), checksummed.sha256.as_deref()).unwrap(),
            b"video"
        );
        assert!(verify_download(b"changed".to_vec(), checksummed.sha256.as_deref()).is_err());
    }

    #[tokio::test]
    async fn cache_first_bypasses_probe_on_hit_and_volatile_bypasses_cache() {
        for (volatile, cache_hit, expected) in [
            (false, true, &['c'][..]),
            (false, false, &['c', 'p'][..]),
            (true, true, &['p'][..]),
        ] {
            let mut video = request("https://example.org/clip.mp4");
            video.volatile = volatile;
            let Plan::Stream { cache_first } = ENABLED.plan(&video, true) else {
                panic!("eligible video");
            };
            let calls = RefCell::new(Vec::new());
            let prepared = prepare_stream(
                cache_first,
                || {
                    calls.borrow_mut().push('c');
                    ready(cache_hit.then(|| b"cached".to_vec()))
                },
                || {
                    calls.borrow_mut().push('p');
                    ready(Some(video.url.clone()))
                },
            )
            .await;
            assert_eq!(*calls.borrow(), expected);
            if cache_hit && !volatile {
                assert!(
                    matches!(prepared, Some(PreparedVideo::Local(bytes)) if bytes == b"cached")
                );
            } else {
                assert!(matches!(prepared, Some(PreparedVideo::Stream(url)) if url == video.url));
            }
        }
    }

    #[tokio::test]
    async fn probe_or_startup_failure_can_fall_back_once_and_settings_can_stop_it() {
        let (_send, result) = oneshot::channel();
        let task = tokio::spawn(std::future::pending::<()>());
        let probing = Phase::Probing(Pending {
            result,
            cancel: task.abort_handle(),
        });
        let download_only = Settings {
            prefer_streaming: false,
            ..ENABLED
        };
        for mut phase in [probing, Phase::Stream] {
            assert!(!phase.allowed(download_only));
            assert!(!phase.fall_back(download_only));
            assert!(phase.fall_back(ENABLED));
            assert!(matches!(
                phase,
                Phase::Download {
                    fallback: true,
                    pending: None
                }
            ));
            assert!(!phase.fall_back(ENABLED));
            assert!(!phase.allowed(download_only));
        }
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(!Phase::Local.fall_back(ENABLED));
        assert!(Phase::Local.allowed(download_only));
        assert!(Phase::Download {
            fallback: false,
            pending: None
        }
        .allowed(download_only));
    }
}

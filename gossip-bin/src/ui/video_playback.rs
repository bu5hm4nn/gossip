use std::collections::{HashMap, HashSet};
use std::hash::Hash;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum VideoSource {
    Download,
    Http,
}

impl VideoSource {
    pub(super) fn select(
        url: &url::Url,
        has_hash: bool,
        supports_streaming: bool,
        prefer_streaming: bool,
    ) -> Self {
        if prefer_streaming
            && supports_streaming
            && !has_hash
            && matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none()
            && gossip_lib::media_url_mimetype(url.path())
                .is_some_and(|mime| mime.starts_with("video/"))
        {
            Self::Http
        } else {
            Self::Download
        }
    }
}

pub(super) type VideoKey = (nostr_types::Url, VideoSource);

pub(super) enum PreparedVideo {
    Cached(Vec<u8>),
    Stream(nostr_types::Url),
}

pub(super) enum VideoEntry {
    WaitingForVisibility,
    Resolving(
        tokio::sync::oneshot::Receiver<Result<PreparedVideo, String>>,
        tokio::task::AbortHandle,
    ),
    Streaming {
        player: egui_video::EmbeddedPlayer,
        saw_frame: bool,
    },
    FallingBack {
        play_when_ready: bool,
    },
    Player(egui_video::EmbeddedPlayer),
}

impl VideoEntry {
    pub(super) fn resolve(
        url: nostr_types::Url,
        use_cache: bool,
        ctx: eframe::egui::Context,
    ) -> Self {
        let (send, receive) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let cached = if use_cache {
                gossip_lib::GLOBALS.fetcher.read_fresh_cached(&url).await
            } else {
                None
            };
            let result = match cached {
                Some(bytes) => Ok(PreparedVideo::Cached(bytes)),
                None => gossip_lib::Fetcher::resolve_video_stream(&url)
                    .await
                    .map(PreparedVideo::Stream)
                    // Do not expose potentially signed URLs in the feed.
                    .map_err(|_| "Could not connect to the video stream".to_owned()),
            };
            let _ = send.send(result);
            ctx.request_repaint();
        });
        Self::Resolving(receive, task.abort_handle())
    }
}

impl Playback for VideoEntry {
    fn stop(&mut self) {
        match self {
            Self::WaitingForVisibility | Self::FallingBack { .. } => {}
            Self::Resolving(_, task) => task.abort(),
            Self::Streaming { player, .. } | Self::Player(player) => {
                egui_video::VideoPlayer::stop(player)
            }
        }
    }
}

pub(super) trait Playback {
    fn stop(&mut self);
}

/// The players belong to the current view, and only visible widgets renew their lifetime.
pub(super) struct VideoPlayers<K, P> {
    players: HashMap<K, P>,
    visible: HashSet<K>,
    suppressed: HashSet<K>,
    rendering: bool,
}

impl<K, P> Default for VideoPlayers<K, P> {
    fn default() -> Self {
        Self {
            players: HashMap::new(),
            visible: HashSet::new(),
            suppressed: HashSet::new(),
            rendering: false,
        }
    }
}

impl<K: Clone + Eq + Hash, P: Playback> VideoPlayers<K, P> {
    pub(super) fn begin_pass(&mut self) {
        self.visible.clear();
        self.suppressed.clear();
        self.rendering = true;
    }

    pub(super) fn record_visible(&mut self, key: &K) {
        if self.allows_rendering(key) {
            self.visible.insert(key.clone());
        }
    }

    pub(super) fn insert(&mut self, key: K, player: P) -> &mut P {
        debug_assert!(self.allows_rendering(&key));
        match self.players.entry(key) {
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                entry.get_mut().stop();
                drop(entry.insert(player));
                entry.into_mut()
            }
            std::collections::hash_map::Entry::Vacant(entry) => entry.insert(player),
        }
    }

    pub(super) fn finish_pass(&mut self) {
        self.rendering = false;
        self.players.retain(|key, player| {
            let keep = self.visible.contains(key);
            if !keep {
                player.stop();
            }
            keep
        });
    }

    pub(super) fn stop_where(&mut self, mut should_stop: impl FnMut(&K) -> bool) {
        self.players.retain(|key, player| {
            let stop = should_stop(key);
            if stop {
                player.stop();
            }
            !stop
        });
    }

    pub(super) fn allows_rendering(&self, key: &K) -> bool {
        self.rendering && !self.suppressed.contains(key)
    }

    pub(super) fn get_mut(&mut self, key: &K) -> Option<&mut P> {
        self.players.get_mut(key)
    }

    pub(super) fn suppress_for_pass(&mut self, key: &K) {
        self.visible.remove(key);
        self.suppressed.insert(key.clone());
        if let Some(mut player) = self.players.remove(key) {
            player.stop();
        }
    }

    pub(super) fn leave_view(&mut self) {
        // Navigation can happen inside an old view's render loop. Disallow any more
        // playback work until the next pass, even if the destination uses the same URL.
        self.visible.clear();
        self.finish_pass();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    #[derive(Default)]
    struct Probe(Rc<RefCell<Vec<&'static str>>>);

    impl Playback for Probe {
        fn stop(&mut self) {
            self.0.borrow_mut().push("stop");
        }
    }

    impl Drop for Probe {
        fn drop(&mut self) {
            self.0.borrow_mut().push("drop");
        }
    }

    #[test]
    fn try_streaming_recognized_hashless_http_videos_when_preferred() {
        let cases = [
            (
                "http://example.org/clip.mp4",
                false,
                true,
                VideoSource::Http,
            ),
            (
                "https://example.org/clip.mp4?q=signed",
                false,
                true,
                VideoSource::Http,
            ),
            (
                "https://example.org/clip.mp4",
                true,
                true,
                VideoSource::Download,
            ),
            (
                "https://example.org/clip.mp4",
                false,
                false,
                VideoSource::Download,
            ),
            (
                "ftp://example.org/clip.mp4",
                false,
                true,
                VideoSource::Download,
            ),
            (
                "https://user:pass@example.org/clip.mp4",
                false,
                true,
                VideoSource::Download,
            ),
            (
                "https://example.org/clip.webm",
                false,
                true,
                VideoSource::Http,
            ),
            (
                "https://example.org/clip.MOV",
                false,
                true,
                VideoSource::Http,
            ),
            (
                "https://example.org/image.png",
                false,
                true,
                VideoSource::Download,
            ),
        ];
        for (url, has_hash, supported, expected) in cases {
            let url = url.parse().unwrap();
            assert_eq!(
                VideoSource::select(&url, has_hash, supported, true),
                expected
            );
            assert_eq!(
                VideoSource::select(&url, has_hash, supported, false),
                VideoSource::Download
            );
        }
    }

    #[test]
    fn blocking_streams_drops_only_http_players_even_for_the_same_url() {
        let mut players = VideoPlayers::default();
        let stream = ("clip", VideoSource::Http);
        let download = ("clip", VideoSource::Download);
        let stream_events = Rc::new(RefCell::new(Vec::new()));
        let download_events = Rc::new(RefCell::new(Vec::new()));
        players.begin_pass();
        players.insert(stream, Probe(stream_events.clone()));
        players.insert(download, Probe(download_events.clone()));
        players.record_visible(&stream);
        players.record_visible(&download);
        players.finish_pass();
        players.stop_where(|(_, source)| *source == VideoSource::Http);
        assert_eq!(*stream_events.borrow(), ["stop", "drop"]);
        assert!(download_events.borrow().is_empty());
    }

    #[test]
    fn skipped_note_is_stopped_and_dropped_without_interrupting_visible_video() {
        let mut players = VideoPlayers::default();
        players.begin_pass();
        let skipped = players.insert("skipped", Probe::default()).0.clone();
        let visible = players.insert("visible", Probe::default()).0.clone();
        players.record_visible(&"skipped");
        players.record_visible(&"visible");
        players.finish_pass();

        players.begin_pass();
        players.record_visible(&"visible");
        players.finish_pass();

        assert_eq!(*skipped.borrow(), ["stop", "drop"]);
        assert!(visible.borrow().is_empty());
    }

    #[test]
    fn empty_render_pass_evicts_players_from_previous_view_of_ui() {
        let mut players = VideoPlayers::default();
        players.begin_pass();
        let playing = players.insert("video", Probe::default()).0.clone();
        players.record_visible(&"video");
        players.finish_pass();

        // An early-return screen does not visit any of the media widgets.
        players.begin_pass();
        players.finish_pass();
        assert_eq!(*playing.borrow(), ["stop", "drop"]);
    }

    #[test]
    fn navigation_rejects_stale_rendering_and_reopens_same_url_fresh() {
        let mut players = VideoPlayers::default();
        players.begin_pass();
        let old = players.insert("shared", Probe::default()).0.clone();
        players.record_visible(&"shared");
        players.leave_view();
        assert_eq!(*old.borrow(), ["stop", "drop"]);
        assert!(!players.allows_rendering(&"shared"));
        players.record_visible(&"shared");
        players.finish_pass();

        players.begin_pass();
        assert!(players.allows_rendering(&"shared"));
        assert!(players.get_mut(&"shared").is_none());
        let new = players.insert("shared", Probe::default()).0.clone();
        players.record_visible(&"shared");
        players.finish_pass();
        assert!(new.borrow().is_empty());
    }

    #[test]
    fn same_url_occurrences_share_player_and_explicit_collapse_only_evicts_that_url() {
        let mut players = VideoPlayers::default();
        players.begin_pass();
        let shared = players.insert("shared", Probe::default()).0.clone();
        let other = players.insert("other", Probe::default()).0.clone();
        players.record_visible(&"shared");
        // A later occurrence of the same URL is clipped and reports no visibility.
        assert!(Rc::ptr_eq(&shared, &players.get_mut(&"shared").unwrap().0));
        players.record_visible(&"other");
        players.finish_pass();
        assert!(shared.borrow().is_empty());

        players.begin_pass();
        players.record_visible(&"shared");
        players.suppress_for_pass(&"shared");
        assert_eq!(*shared.borrow(), ["stop", "drop"]);
        assert!(!players.allows_rendering(&"shared"));
        players.record_visible(&"shared");
        players.record_visible(&"other");
        players.finish_pass();
        assert_eq!(*shared.borrow(), ["stop", "drop"]);
        assert!(other.borrow().is_empty());

        players.begin_pass();
        assert!(players.allows_rendering(&"shared"));
    }

    #[test]
    fn replacing_player_stops_and_drops_old_instance() {
        let mut players = VideoPlayers::default();
        players.begin_pass();
        let old = players.insert("same", Probe::default()).0.clone();
        let replacement = players.insert("same", Probe::default()).0.clone();
        players.record_visible(&"same");
        players.finish_pass();

        assert_eq!(*old.borrow(), ["stop", "drop"]);
        assert!(replacement.borrow().is_empty());
    }
}

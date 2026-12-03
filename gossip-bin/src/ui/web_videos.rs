//! Apple Silicon inline video: one WebKit view for YouTube and direct video.

use eframe::egui::{self, Context, Id, Sense, Ui};
use egui_webview::shared_player::{FeedPlayer, LocalVideo, RemoteVideo, Source};
use gossip_lib::{
    Media, MediaLoadingResult, PreparedVideo, VideoAcquisition, VideoRequest, GLOBALS,
};
use nostr_types::{FileMetadata, Url};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::sync::oneshot;

const RETAINED_VIDEOS: usize = 4;
const TICK: Duration = Duration::from_millis(100);
type Staged = Option<Arc<LocalVideo>>;

struct Cached {
    asset: VideoRequest,
    file: Staged,
    last_seen: u64,
    play_on_pass: Option<u64>,
}

struct Request {
    id: Id,
    asset: VideoRequest,
    acquisition: VideoAcquisition,
    staged: Option<oneshot::Receiver<Staged>>,
    seen: bool,
}

struct Stream {
    asset: VideoRequest,
    acquisition: Option<VideoAcquisition>,
    source: Source,
    last_seen: u64,
    play_on_pass: Option<u64>,
}

pub(super) struct WebVideos {
    player: FeedPlayer,
    cached: HashMap<Id, Cached>,
    request: Option<Request>,
    streams: HashMap<Id, Stream>,
    pass: u64,
}

impl WebVideos {
    pub(super) fn new() -> Self {
        Self {
            player: FeedPlayer::new("com.mikedilger.gossip").expect("valid Gossip identifier"),
            cached: HashMap::new(),
            request: None,
            streams: HashMap::new(),
            pass: 0,
        }
    }

    pub(super) fn begin_pass(&mut self) {
        self.pass += 1;
        self.player.begin_pass();
        if let Some(request) = &mut self.request {
            request.seen = false;
        }
    }

    pub(super) fn close_page(&mut self) {
        self.player.close_page();
        self.request = None;
        self.streams.clear();
        self.cached.clear();
    }

    pub(super) fn finish_pass(&mut self, ctx: &Context, frame: &eframe::Frame) {
        if !Media::video_available() {
            if self.request.is_some()
                || !self.streams.is_empty()
                || !self.cached.is_empty()
                || self.player.has_active()
            {
                self.close_page();
            }
            return;
        }
        if self
            .request
            .as_ref()
            .is_some_and(|request| !request.seen || !request.acquisition.is_allowed())
        {
            self.request = None;
        }
        for (&id, stream) in &mut self.streams {
            if stream
                .acquisition
                .as_ref()
                .is_some_and(|acquisition| !acquisition.is_allowed())
            {
                self.player.stop_remote(id);
                stream.acquisition = None;
                stream.play_on_pass = None;
            }
        }
        if self.player.finish_pass(ctx, frame, true).is_err() {
            self.close_page();
            tracing::warn!("Could not update the inline webview");
        }
        // Let a disappearing slot finish its paused capture before unloading
        // the remote document. A network-policy change still stops it above.
        for (&id, stream) in &mut self.streams {
            let still_preparing = stream.play_on_pass.is_some_and(|pass| pass > self.pass);
            if stream.acquisition.is_some()
                && !still_preparing
                && !self.player.is_rendered(ctx, id, &stream.source)
                && !self.player.is_capturing_offscreen(id)
            {
                self.player.stop_remote(id);
                stream.acquisition = None;
                stream.play_on_pass = None;
            }
        }
        self.update_streams(ctx);
        while self.cached.len() > RETAINED_VIDEOS {
            let Some((&id, _)) = self
                .cached
                .iter()
                .filter(|(id, _)| !self.player.is_active(**id))
                .min_by_key(|(_, entry)| entry.last_seen)
            else {
                break;
            };
            self.cached.remove(&id);
            self.player.forget_preview(id);
        }
    }

    fn update_streams(&mut self, ctx: &Context) {
        let mut failures = Vec::new();
        for (&id, stream) in &mut self.streams {
            if stream.acquisition.is_none() {
                continue;
            }
            let startup_failed = self.player.remote_start_failed(id);
            let failed = startup_failed || self.player.failed(id);
            if failed {
                failures.push((id, startup_failed));
            } else if stream.play_on_pass.is_none_or(|pass| pass <= self.pass)
                && !self.player.is_active_or_requested(id, &stream.source)
            {
                // Keep the snapshot, but require a new Play/acquisition after handoff.
                stream.acquisition = None;
            }
        }
        for (id, startup_failed) in failures {
            self.player.stop_remote(id);
            self.player.forget_preview(id);
            let stream = self.streams.remove(&id).expect("known stream");
            if startup_failed {
                if !self.has_new_play_intent() {
                    let mut acquisition = stream.acquisition.expect("stream attempt");
                    if acquisition.stream_start_failed() {
                        self.request = Some(Request {
                            id,
                            asset: stream.asset,
                            acquisition,
                            staged: None,
                            seen: false,
                        });
                    }
                }
            } else {
                self.remember(id, stream.asset, None);
            }
            ctx.request_repaint();
        }
        while self.streams.len() > RETAINED_VIDEOS {
            let Some((&id, _)) = self
                .streams
                .iter()
                .filter(|(_, stream)| stream.acquisition.is_none())
                .min_by_key(|(_, stream)| stream.last_seen)
            else {
                break;
            };
            self.streams.remove(&id);
            self.player.forget_preview(id);
        }
    }

    fn has_new_play_intent(&self) -> bool {
        self.request.is_some()
            || self
                .cached
                .values()
                .any(|cached| cached.play_on_pass == Some(self.pass + 1))
            || self
                .streams
                .values()
                .any(|stream| stream.play_on_pass == Some(self.pass + 1))
    }

    fn remember(&mut self, id: Id, asset: VideoRequest, file: Staged) {
        if self.streams.remove(&id).is_some() {
            self.player.forget_preview(id);
        }
        let play_on_pass = file.as_ref().map(|_| self.pass + 1);
        self.cached.insert(
            id,
            Cached {
                asset,
                file,
                last_seen: self.pass,
                play_on_pass,
            },
        );
    }

    fn cancel_preparing(&mut self) {
        self.request = None;
        for cached in self.cached.values_mut() {
            cached.play_on_pass = None;
        }
        for stream in self.streams.values_mut() {
            stream.play_on_pass = None;
        }
    }

    pub(super) fn show_youtube(&mut self, ui: &mut Ui, id: Id, source: Source) {
        if self.player.show(ui, id, source, false) {
            self.cancel_preparing();
        }
    }

    /// Returns false if this occurrence should use the normal media link instead.
    pub(super) fn show_direct(
        &mut self,
        ui: &mut Ui,
        id: Id,
        url: &Url,
        volatile: bool,
        metadata: Option<&FileMetadata>,
    ) -> bool {
        if !Media::video_available() {
            return false;
        }
        let asset = VideoRequest::new(url.clone(), volatile, metadata);
        if self
            .cached
            .get(&id)
            .is_some_and(|cached| cached.asset != asset)
        {
            self.cached.remove(&id);
            self.player.forget_preview(id);
        }
        if let Some(cached) = self.cached.get_mut(&id) {
            cached.last_seen = self.pass;
            if self.player.failed(id) {
                return false;
            }
            let Some(file) = &cached.file else {
                return false;
            };
            let activate = cached.play_on_pass.take() == Some(self.pass);
            if self
                .player
                .show(ui, id, Source::Local(file.clone()), activate)
            {
                self.cancel_preparing();
            }
            return true;
        }
        if self
            .streams
            .get(&id)
            .is_some_and(|stream| stream.asset != asset)
        {
            self.player.stop_remote(id);
            self.streams.remove(&id);
            self.player.forget_preview(id);
        }
        let loading = self
            .request
            .as_ref()
            .is_some_and(|request| request.id == id && request.asset == asset);
        if !loading {
            if let Some(stream) = self.streams.get_mut(&id) {
                stream.last_seen = self.pass;
                let source = stream.source.clone();
                if stream
                    .acquisition
                    .as_ref()
                    .is_some_and(VideoAcquisition::is_allowed)
                {
                    let activate = stream.play_on_pass.take() == Some(self.pass);
                    if self.player.show(ui, id, source, activate) {
                        self.cancel_preparing();
                    }
                } else if self.player.show_preview(ui, id, source)
                    && FeedPlayer::unobscured(ui.ctx(), ui.layer_id())
                {
                    self.play(ui.ctx(), id, asset);
                }
                return true;
            }
        }

        let width = ui.available_width();
        let min_side = 200.0 / ui.ctx().zoom_factor();
        if !width.is_finite() || width < min_side {
            return false;
        }
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(width, (width * 9.0 / 16.0).max(min_side)),
            Sense::click(),
        );
        let visible = ui.is_enabled()
            && ui.is_visible()
            && !ui.is_sizing_pass()
            && ui.clip_rect().contains_rect(rect)
            && FeedPlayer::unobscured(ui.ctx(), ui.layer_id());
        ui.painter().rect_filled(rect, 0.0, egui::Color32::BLACK);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            if loading {
                "Preparing video…"
            } else {
                "Play video"
            },
            egui::TextStyle::Body.resolve(ui.style()),
            egui::Color32::WHITE,
        );
        if visible && loading {
            self.poll_request(ui.ctx());
        } else if visible && response.clicked() {
            self.play(ui.ctx(), id, asset);
        }
        true
    }

    fn play(&mut self, ctx: &Context, id: Id, asset: VideoRequest) {
        let can_stream = RemoteVideo::supports_scheme(&asset.url().as_url_crate_url());
        if let Some(acquisition) = GLOBALS.media.acquire_video(asset.clone(), can_stream) {
            self.player.cancel_requested();
            self.cancel_preparing();
            self.request = Some(Request {
                id,
                asset,
                acquisition,
                staged: None,
                seen: true,
            });
            ctx.request_repaint();
        }
    }

    fn poll_request(&mut self, ctx: &Context) {
        let mut request = self.request.take().expect("visible request");
        request.seen = true;
        if !request.acquisition.is_allowed() {
            return;
        }
        if let Some(staged) = &mut request.staged {
            match staged.try_recv() {
                Ok(file) => {
                    self.remember(request.id, request.asset, file);
                    ctx.request_repaint();
                    return;
                }
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.remember(request.id, request.asset, None);
                    ctx.request_repaint();
                    return;
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
        } else {
            match request.acquisition.poll() {
                MediaLoadingResult::Loading => {}
                MediaLoadingResult::Disabled => return,
                MediaLoadingResult::Failed(_) => {
                    self.remember(request.id, request.asset, None);
                    ctx.request_repaint();
                    return;
                }
                MediaLoadingResult::Ready(PreparedVideo::Local(bytes)) => {
                    request.staged = Some(stage(ctx, request.asset.url(), bytes));
                }
                MediaLoadingResult::Ready(PreparedVideo::Stream(url)) => {
                    if let Some(remote) = RemoteVideo::from_resolved(url.as_url_crate_url()) {
                        // Keep the old native document available for the regular
                        // handoff. The new slot owns the only remaining Play intent.
                        self.streams.insert(
                            request.id,
                            Stream {
                                asset: request.asset,
                                acquisition: Some(request.acquisition),
                                source: Source::Remote(remote),
                                last_seen: self.pass,
                                play_on_pass: Some(self.pass + 1),
                            },
                        );
                        ctx.request_repaint();
                        return;
                    }
                    if !request.acquisition.stream_start_failed() {
                        return;
                    }
                }
            }
        }
        self.request = Some(request);
        ctx.request_repaint_after(TICK);
    }
}

fn stage(ctx: &Context, url: &Url, bytes: Vec<u8>) -> oneshot::Receiver<Staged> {
    let extension = url
        .as_url_crate_url()
        .path_segments()
        .and_then(Iterator::last)
        .and_then(|file| file.rsplit_once('.').map(|(_, ext)| ext.to_owned()))
        .unwrap_or_else(|| "mp4".to_owned());
    let (tx, rx) = oneshot::channel();
    let ctx = ctx.clone();
    GLOBALS.runtime.spawn_blocking(move || {
        if !tx.is_closed() {
            let _ = tx.send(LocalVideo::stage(&bytes, &extension).ok());
        }
        ctx.request_repaint();
    });
    rx
}

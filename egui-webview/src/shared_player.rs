//! Inline player: one native child view, one document active at a time.

use super::*;
use objc2_foundation::{NSString, NSURL};
use std::cell::RefCell;
use std::os::unix::fs::PermissionsExt;
use std::rc::Rc;
use std::sync::Arc;

#[cfg(feature = "native-e2e")]
#[path = "../tests/native/capture_controls.rs"]
mod capture_controls;
#[cfg(feature = "native-e2e")]
pub(super) fn run_capture_controls() -> Result<(), Box<dyn std::error::Error>> {
    capture_controls::run()
}

pub const MP4: &str = "https://blossom.primal.net/ebf7c014eee050db7c2016745c6be0e3f61a472983cc3dd31a1cee66a3a8f5ae.mp4";
const TICK: Duration = Duration::from_millis(100);
const PREVIEW_INTERVAL: Duration = Duration::from_millis(1250);
const PAUSED_CONTROLS_SETTLE: Duration = Duration::from_millis(300);
const HANDOFF_TIMEOUT: Duration = Duration::from_millis(900);

// Inline video leaves baseline space below it, overflowing a viewport-height document.
const VIDEO_LAYOUT: &str = "html,body{margin:0;width:100%;height:100%;overflow:hidden;background:black}video{display:block;width:100%;height:100%;object-fit:contain}";

fn ready_to_capture_player(paused_for: Duration) -> bool {
    paused_for >= PAUSED_CONTROLS_SETTLE
}

#[derive(Clone, PartialEq, Eq)]
pub enum Source {
    PrimalMp4,
    YouTube(String),
    Local(Arc<LocalVideo>),
    Remote(RemoteVideo),
}

impl Source {
    pub fn youtube(url: &Url) -> Option<Self> {
        crate::video_id(url).map(Self::YouTube)
    }
}

/// An application-resolved HTTPS media URL, never a document navigation.
#[derive(Clone, PartialEq, Eq)]
pub struct RemoteVideo(Url);

impl RemoteVideo {
    /// WebKit's exact-origin CSP uses HTTPS (an HTTP source also permits upgrades).
    pub fn supports_scheme(url: &Url) -> bool {
        url.scheme() == "https"
    }

    pub fn from_resolved(url: Url) -> Option<Self> {
        (Self::supports_scheme(&url)
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none())
        .then_some(Self(url))
    }

    fn html(&self, generation: u64, start: u32) -> String {
        let url = &self.0;
        // url::Host's serialized form includes brackets for IPv6 literals.
        let origin = format!(
            "https://{}:{}",
            url.host().unwrap(),
            url.port_or_known_default().unwrap()
        );
        let src = url
            .as_str()
            .replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        format!(
            r#"<!doctype html><html data-load="{generation}"><meta charset="utf-8">
<meta name="referrer" content="no-referrer">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; base-uri 'none'; form-action 'none'; media-src {origin}; style-src 'unsafe-inline'; script-src 'unsafe-inline'">
<style>{VIDEO_LAYOUT}</style>
<video controls playsinline preload="auto" src="{src}"></video>
<script>
const v = document.querySelector('video');
v.addEventListener('loadedmetadata', () => {{ if ({start} > 0) v.currentTime = {start}; }});
v.addEventListener('playing', () => {{ v.dataset.started = 'true'; }});
</script>"#
        )
    }
}

/// A private staged copy of a video supplied by the host, with no WebKit network access.
pub struct LocalVideo(tempfile::TempDir);

impl PartialEq for LocalVideo {
    fn eq(&self, other: &Self) -> bool {
        self.0.path() == other.0.path()
    }
}

impl Eq for LocalVideo {}

impl LocalVideo {
    /// Stage video bytes off the UI thread. The extension is used only for the
    /// browser's local media type detection and may not contain a path.
    pub fn stage(bytes: &[u8], extension: &str) -> std::io::Result<Arc<Self>> {
        if extension.is_empty()
            || extension.len() > 10
            || !extension.bytes().all(|c| c.is_ascii_alphanumeric())
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid video extension",
            ));
        }
        let directory = tempfile::Builder::new()
            .prefix("gossip-web-video-")
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()?;
        let filename = format!("video.{extension}");
        std::fs::write(directory.path().join(&filename), bytes)?;
        std::fs::write(
            directory.path().join("player.html"),
            format!(
                r#"<!doctype html><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; media-src file:; style-src 'unsafe-inline'">
<style>{VIDEO_LAYOUT}</style>
<video controls playsinline preload="auto" src="{filename}"></video>"#
            ),
        )?;
        Ok(Arc::new(Self(directory)))
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Target {
    id: Id,
    source: Source,
}

#[derive(Default)]
struct Preview {
    seconds: u32,
    image: Option<egui::TextureHandle>,
    paused_image: Option<egui::TextureHandle>,
}

impl Preview {
    fn displayed_image(&self, awaiting_pause_capture: bool) -> Option<&egui::TextureHandle> {
        self.paused_image.as_ref().or({
            if awaiting_pause_capture {
                None
            } else {
                self.image.as_ref()
            }
        })
    }
}

#[derive(serde::Deserialize)]
struct Status {
    seconds: f64,
    failed: bool,
    can_play: bool,
    started: bool,
}

struct Active {
    target: Target,
    check: String,
    requested_at: Instant,
    status: Option<Status>,
    pending: Option<mpsc::Receiver<Option<Status>>>,
    last_check: Option<Instant>,
    autoplay: bool,
    local_start: u32,
    preview_capture: Option<snapshot::VideoFrame>,
    last_capture: Option<(f64, Instant)>,
}

struct Handoff {
    started: Instant,
    position: mpsc::Receiver<u32>,
    paused_at: Option<Instant>,
    capture: Option<snapshot::VideoFrame>,
}

pub struct FeedPlayer {
    referer: http::HeaderValue,
    view: Option<WebView>,
    allowed_url: Rc<RefCell<Option<Url>>>,
    scroll: Option<ScrollMonitor>,
    slots: HashMap<Id, (Source, Slot)>,
    previews: HashMap<Id, (Source, Preview)>,
    youtube_previews: Previews,
    active: Option<Active>,
    requested: Option<Target>,
    handoff: Option<Handoff>,
    failed_remote_load: Option<Id>,
    bounds: Option<Rect>,
    visible: bool,
    load_number: u64,
    builds: usize,
}

impl FeedPlayer {
    pub fn new(app_id: &str) -> Result<Self, http::header::InvalidHeaderValue> {
        Ok(Self {
            referer: http::HeaderValue::from_str(&format!("https://{app_id}"))?,
            view: None,
            allowed_url: Rc::default(),
            scroll: None,
            slots: HashMap::new(),
            previews: HashMap::new(),
            youtube_previews: Previews::default(),
            active: None,
            requested: None,
            handoff: None,
            failed_remote_load: None,
            bounds: None,
            visible: false,
            load_number: 0,
            builds: 0,
        })
    }

    pub fn begin_pass(&mut self) {
        self.slots.clear();
        self.youtube_previews.begin_pass();
    }

    pub fn has_active(&self) -> bool {
        self.active.is_some()
    }

    pub fn failed(&self, id: Id) -> bool {
        self.active.as_ref().is_some_and(|active| {
            active.target.id == id && active.status.as_ref().is_some_and(|status| status.failed)
        })
    }

    /// Report a remote renderer's startup failure, not errors after it began playing.
    pub fn remote_start_failed(&self, id: Id) -> bool {
        self.failed_remote_load == Some(id)
            || self.active.as_ref().is_some_and(|active| {
                active.target.id == id
                    && matches!(active.target.source, Source::Remote(_))
                    && active
                        .status
                        .as_ref()
                        .is_some_and(|status| status.failed && !status.started)
            })
    }

    pub fn is_rendered(&self, ctx: &Context, id: Id, source: &Source) -> bool {
        self.rect(ctx, id, source).is_some()
    }

    /// A clipped player is parked outside the window until its snapshot settles.
    pub fn is_capturing_offscreen(&self, id: Id) -> bool {
        self.visible && self.bounds.is_none() && self.handoff.is_some() && self.is_active(id)
    }

    pub fn stop_remote(&mut self, id: Id) {
        if self.failed_remote_load == Some(id) {
            self.failed_remote_load = None;
        }
        let matches_remote =
            |target: &Target| id == target.id && matches!(target.source, Source::Remote(_));
        if self.requested.as_ref().is_some_and(matches_remote) {
            self.requested = None;
            self.handoff = None;
        }
        if let Some(active) = self
            .active
            .as_ref()
            .filter(|active| matches_remote(&active.target))
        {
            if let Some(status) = active.status.as_ref().filter(|status| !status.failed) {
                Self::preview_for(&mut self.previews, &active.target).seconds =
                    status.seconds as u32;
            }
            self.clear_document();
            self.active = None;
            self.handoff = None;
        }
    }

    pub fn is_active_or_requested(&self, id: Id, source: &Source) -> bool {
        let matches = |target: &Target| target.id == id && &target.source == source;
        self.active
            .as_ref()
            .is_some_and(|active| matches(&active.target))
            || self.requested.as_ref().is_some_and(matches)
    }

    pub fn cancel_requested(&mut self) {
        self.requested = None;
        self.handoff = None;
    }

    pub fn is_active(&self, id: Id) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| active.target.id == id)
    }

    pub fn forget_preview(&mut self, id: Id) {
        self.previews.remove(&id);
    }

    pub fn show(&mut self, ui: &mut Ui, id: Id, source: Source, activate: bool) -> bool {
        self.show_slot(ui, id, source, activate, true)
    }

    /// Display the saved preview without giving this source to the native view.
    /// A click is returned to the host so it can acquire the media again.
    pub fn show_preview(&mut self, ui: &mut Ui, id: Id, source: Source) -> bool {
        self.show_slot(ui, id, source, false, false)
    }

    fn show_slot(
        &mut self,
        ui: &mut Ui,
        id: Id,
        source: Source,
        activate: bool,
        embed: bool,
    ) -> bool {
        if let Source::YouTube(id) = &source {
            if id.len() != 11
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                return false;
            }
        }
        let min_side = MIN_PLAYER_SIZE / ui.ctx().zoom_factor();
        let width = ui.available_width();
        if !width.is_finite() || width <= 0.0 {
            return false;
        }
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(width, (width * 9.0 / 16.0).max(min_side)),
            Sense::click(),
        );
        let can_embed = width >= min_side
            && ui.is_enabled()
            && ui.is_visible()
            && !ui.is_sizing_pass()
            && ui.clip_rect().contains_rect(rect);
        if let Source::YouTube(video_id) = &source {
            if ui.is_visible()
                && !ui.is_sizing_pass()
                && ui.clip_rect().intersect(rect).is_positive()
            {
                self.youtube_previews.request(video_id);
            }
        }
        let target = Target {
            id,
            source: source.clone(),
        };
        let activated = can_embed && (response.clicked() || activate);
        if embed && activated {
            self.requested = Some(target.clone());
        }
        ui.painter().rect_filled(rect, 0.0, egui::Color32::BLACK);
        let preview = self
            .previews
            .get(&id)
            .filter(|(kind, _)| kind == &source)
            .map(|(_, preview)| preview);
        // egui draws the card before finish_pass can pause and park the native
        // view. Don't flash a frame-only texture or thumbnail in that gap.
        let awaiting_pause_capture = self.visible
            && self
                .active
                .as_ref()
                .is_some_and(|active| active.target == target)
            && (!can_embed
                || !embed
                || !Self::unobscured(ui.ctx(), ui.layer_id())
                || self.handoff.is_some());
        if let Some(image) =
            preview.and_then(|preview| preview.displayed_image(awaiting_pause_capture))
        {
            ui.painter().image(
                image.id(),
                rect,
                Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        } else if let Source::YouTube(id) = &source {
            if let Some(texture) = (!awaiting_pause_capture)
                .then(|| self.youtube_previews.get(id))
                .flatten()
                .and_then(|preview| preview.texture.as_ref())
            {
                ui.painter().image(
                    texture.id(),
                    rect,
                    cover_uv(texture.size_vec2(), rect.size()),
                    egui::Color32::WHITE,
                );
            }
        }
        let name = match source {
            Source::PrimalMp4 => "MP4",
            Source::YouTube(_) => "YouTube",
            Source::Local(_) | Source::Remote(_) => "video",
        };
        let loading = self
            .active
            .as_ref()
            .is_some_and(|active| active.target == target && active.status.is_none());
        let failed = self.active.as_ref().is_some_and(|active| {
            active.target == target && active.status.as_ref().is_some_and(|status| status.failed)
        });
        let label = if awaiting_pause_capture
            && preview.is_none_or(|preview| preview.paused_image.is_none())
        {
            format!("Pausing {name}…")
        } else if loading {
            format!("Loading {name}…")
        } else if failed {
            format!("Could not load {name} — click to retry")
        } else if let Some(preview) = preview.filter(|preview| preview.seconds > 0) {
            format!(
                "Resume {name} at {}:{:02}",
                preview.seconds / 60,
                preview.seconds % 60
            )
        } else {
            format!("Play {name}")
        };
        ui.painter().rect_filled(
            Rect::from_center_size(rect.center(), egui::vec2(width.min(300.0), 27.0)),
            4.0,
            egui::Color32::from_black_alpha(190),
        );
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::TextStyle::Body.resolve(ui.style()),
            egui::Color32::WHITE,
        );
        if embed && can_embed {
            let layer = ui.layer_id();
            let rect = ui
                .ctx()
                .layer_transform_to_global(layer)
                .map_or(rect, |t| t * rect);
            self.slots.insert(id, (source, Slot { rect, layer }));
        }
        activated
    }

    fn rect(&self, ctx: &Context, id: Id, source: &Source) -> Option<Rect> {
        let (shown, slot) = self.slots.get(&id)?;
        (shown == source && Self::unobscured(ctx, slot.layer)).then_some(slot.rect)
    }

    pub fn unobscured(ctx: &Context, layer: egui::LayerId) -> bool {
        !ctx.memory(|mem| {
            mem.any_popup_open()
                || mem
                    .areas()
                    .visible_layer_ids()
                    .iter()
                    .any(|other| other.order > layer.order)
        })
    }

    pub fn close_page(&mut self) {
        self.clear_document();
        self.active = None;
        self.slots.clear();
        self.requested = None;
        self.handoff = None;
        self.failed_remote_load = None;
        self.previews.clear();
    }

    fn clear_document(&mut self) {
        self.hide();
        *self.allowed_url.borrow_mut() = None;
        if self
            .view
            .as_ref()
            .is_some_and(|view| view.load_html("<!doctype html>").is_err())
        {
            self.view = None;
        }
    }

    fn hide(&mut self) {
        if self.visible {
            if let Some(view) = &self.view {
                let _ = view.evaluate_script("document.querySelector('video')?.pause()");
                set_media_suspended(view, true);
                if view.set_visible(false).is_err() {
                    self.view = None;
                    self.active = None;
                }
            }
            self.visible = false;
            self.scroll = None;
            self.bounds = None;
        }
    }

    fn ensure_view(&mut self, window: &impl HasWindowHandle) -> wry::Result<()> {
        if self.view.is_some() {
            return Ok(());
        }
        let allowed = self.allowed_url.clone();
        self.view = Some(
            WebViewBuilder::new()
                .with_incognito(true)
                .with_visible(false)
                .with_autoplay(true)
                .with_html("<!doctype html>")
                .with_navigation_handler(move |url| {
                    url == "about:blank"
                        || Url::parse(&url).is_ok_and(|url| allowed.borrow().as_ref() == Some(&url))
                })
                .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
                .with_download_started_handler(|_, _| false)
                .build_as_child(window)?,
        );
        self.builds += 1;
        Ok(())
    }

    fn load(&mut self, window: &impl HasWindowHandle, target: Target) -> wry::Result<()> {
        self.hide();
        self.ensure_view(window)?;
        self.load_number += 1;
        let generation = self.load_number;
        let start = self
            .previews
            .get(&target.id)
            .filter(|(kind, _)| kind == &target.source)
            .map_or(0, |(_, preview)| preview.seconds);
        let view = self.view.as_ref().unwrap();
        set_media_suspended(view, false);
        let check = match &target.source {
            Source::PrimalMp4 => {
                *self.allowed_url.borrow_mut() = None;
                view.load_html(&format!(r#"<!doctype html><html data-load="{generation}"><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; media-src https://blossom.primal.net https://r2a.primal.net; style-src 'unsafe-inline'; script-src 'unsafe-inline'">
<style>{VIDEO_LAYOUT}</style>
<video controls playsinline preload="auto" src="{MP4}"></video>
<script>const v = document.querySelector('video'); v.addEventListener('loadedmetadata', () => {{ if ({start} > 0) v.currentTime = {start}; }});</script>"#))?;
                format!("document.documentElement.dataset.load === '{generation}' && v && (v.error || (v.readyState >= 2 && !v.seeking))")
            }
            Source::Remote(remote) => {
                *self.allowed_url.borrow_mut() = None;
                view.load_html(&remote.html(generation, start))?;
                format!("document.documentElement.dataset.load === '{generation}' && v")
            }
            Source::Local(local) => {
                let path = local.0.path().join("player.html");
                let document = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
                let directory = NSURL::fileURLWithPath_isDirectory(
                    &NSString::from_str(&local.0.path().to_string_lossy()),
                    true,
                );
                let url = Url::parse(
                    &document
                        .absoluteString()
                        .expect("file URL is absolute")
                        .to_string(),
                )
                .expect("valid file URL");
                *self.allowed_url.borrow_mut() = Some(url.clone());
                // SAFETY: Both URLs were created from our private temporary
                // directory. Never give WebKit access to a host-supplied path.
                unsafe {
                    view.webview()
                        .loadFileURL_allowingReadAccessToURL(&document, &directory);
                }
                let expected = serde_json::to_string(url.as_str()).expect("URL serializes");
                format!("location.href === {expected} && v && (v.error || v.readyState >= 2)")
            }
            Source::YouTube(id) => {
                let mut url = Url::parse(&embed_url(
                    &format!("/embed/{id}"),
                    LoadOptions {
                        autoplay: false,
                        start_seconds: start,
                    },
                ))
                .expect("canonical embed URL");
                url.query_pairs_mut()
                    .append_pair("gossip_demo_load", &generation.to_string());
                *self.allowed_url.borrow_mut() = Some(url.clone());
                let mut headers = http::HeaderMap::new();
                headers.insert(http::header::REFERER, self.referer.clone());
                view.load_url_with_headers(url.as_str(), headers)?;
                format!("location.origin === 'https://{EMBED_HOST}' && location.pathname === '/embed/{id}' && new URLSearchParams(location.search).get('gossip_demo_load') === '{generation}' && document.readyState !== 'loading'")
            }
        };
        self.active = Some(Active {
            target,
            check,
            requested_at: Instant::now(),
            status: None,
            pending: None,
            last_check: None,
            autoplay: true,
            local_start: start,
            preview_capture: None,
            last_capture: None,
        });
        Ok(())
    }

    fn check_document(&mut self) -> wry::Result<()> {
        let Some((view, active)) = self.view.as_ref().zip(self.active.as_mut()) else {
            return Ok(());
        };
        if let Some(receiver) = active.pending.take() {
            match receiver.try_recv() {
                Ok(Some(status)) => active.status = Some(status),
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {}
                Err(mpsc::TryRecvError::Empty) => active.pending = Some(receiver),
            }
        }
        let still_starting = if matches!(active.target.source, Source::Remote(_)) {
            active
                .status
                .as_ref()
                .is_none_or(|status| !status.started && !status.failed)
        } else {
            active.status.is_none()
        };
        if still_starting && active.requested_at.elapsed() > Duration::from_secs(15) {
            active.status = Some(Status {
                seconds: 0.0,
                failed: true,
                can_play: false,
                started: false,
            });
        }
        if active.pending.is_none()
            && !active.status.as_ref().is_some_and(|status| status.failed)
            && active.last_check.is_none_or(|last| last.elapsed() >= TICK)
        {
            let (tx, rx) = mpsc::channel();
            let can_play = match active.target.source {
                Source::PrimalMp4 | Source::Local(_) | Source::Remote(_) => "!!v && v.readyState >= 2",
                Source::YouTube(_) => "typeof document.querySelector('#movie_player')?.playVideo === 'function' || !!v?.currentSrc",
            };
            let script = format!("(() => {{const v = document.querySelector('video'); return ({}) ? {{seconds: v?.currentTime ?? 0, failed: !!v?.error || v?.dataset.playFailed === 'true', can_play: {can_play}, started: v?.dataset.started === 'true'}} : null;}})()", active.check);
            view.evaluate_script_with_callback(&script, move |json| {
                let _ = tx.send(serde_json::from_str(&json).ok().flatten());
            })?;
            active.pending = Some(rx);
            active.last_check = Some(Instant::now());
        }
        Ok(())
    }

    fn poll_preview(&mut self, ctx: &Context) {
        let Some(active) = &mut self.active else {
            return;
        };
        let Some(capture) = &mut active.preview_capture else {
            return;
        };
        let view = self.view.as_ref().filter(|_| self.visible);
        let result = capture.poll(view, ctx);
        if let Some(result) = result {
            active.preview_capture = None;
            if let Some(image) = result {
                let preview = Self::preview_for(&mut self.previews, &active.target);
                preview.image = Some(snapshot::texture(ctx, &image));
            }
        } else if active
            .last_capture
            .is_some_and(|(_, started)| started.elapsed() > Duration::from_secs(2))
        {
            active.preview_capture = None;
        }
    }

    fn capture_playing_preview(&mut self, ctx: &Context) {
        let Some((view, active)) = self.view.as_ref().zip(self.active.as_mut()) else {
            return;
        };
        let Some(status) = active
            .status
            .as_ref()
            .filter(|status| status.can_play && !status.failed && status.seconds > 0.0)
        else {
            return;
        };
        if active.preview_capture.is_some()
            || active.last_capture.is_some_and(|(seconds, started)| {
                (seconds - status.seconds).abs() < 0.2 || started.elapsed() < PREVIEW_INTERVAL
            })
        {
            return;
        }
        active.last_capture = Some((status.seconds, Instant::now()));
        active.preview_capture = Some(snapshot::VideoFrame::start(view, ctx));
    }

    fn preview_for<'a>(
        previews: &'a mut HashMap<Id, (Source, Preview)>,
        target: &Target,
    ) -> &'a mut Preview {
        let entry = previews
            .entry(target.id)
            .or_insert_with(|| (target.source.clone(), Preview::default()));
        if entry.0 != target.source {
            *entry = (target.source.clone(), Preview::default());
        }
        &mut entry.1
    }

    fn park_for_capture(&mut self, ctx: &Context) -> wry::Result<()> {
        let (Some(view), Some(rect)) = (&self.view, self.bounds.take()) else {
            return Ok(());
        };
        let scale = ctx.zoom_factor();
        let (width, height) = (rect.width() * scale, rect.height() * scale);
        // Keep the document paintable for WebKit, but make the child view
        // unreachable by pointer and invisible in the host during capture.
        view.set_bounds(wry::Rect {
            position: wry::dpi::LogicalPosition::new(-f64::from(width) - 1.0, 0.0).into(),
            size: wry::dpi::LogicalSize::new(width, height).into(),
        })?;
        self.scroll = None;
        Ok(())
    }

    fn handoff_ready(&mut self, ctx: &Context) -> wry::Result<bool> {
        let Some(active) = &mut self.active else {
            return Ok(true);
        };
        if !self.visible || active.status.as_ref().is_none_or(|status| status.failed) {
            return Ok(true);
        }
        let view = self.view.as_ref().unwrap();
        let handoff = match &mut self.handoff {
            Some(handoff) => handoff,
            None => {
                active.preview_capture = None;
                let (tx, rx) = mpsc::channel();
                // Pause via YouTube's player when available so it updates its
                // own paused UI (including the controls) before the snapshot.
                let pause = r#"(() => {
                    const video = document.querySelector('video');
                    const player = document.querySelector('#movie_player');
                    if (typeof player?.pauseVideo === 'function') player.pauseVideo();
                    else if (video) {
                        video.pause();
                        if (video.controls) {
                            // Recreate WebKit's native controls after auto-hide.
                            video.controls = false;
                            video.controls = true;
                        }
                    }
                    for (const controls of player?.querySelectorAll('.ytp-chrome-bottom, .ytp-chrome-controls') ?? []) {
                        const saved = ['opacity', 'visibility', 'transition'].map(name =>
                            [name, controls.style.getPropertyValue(name), controls.style.getPropertyPriority(name)]);
                        controls.style.setProperty('transition', 'none', 'important');
                        controls.style.setProperty('opacity', '1', 'important');
                        controls.style.setProperty('visibility', 'visible', 'important');
                        setTimeout(() => {
                            for (const [name, value, priority] of saved) controls.style.setProperty(name, value, priority);
                        }, 900);
                    }
                    return video?.currentTime ?? 0;
                })()"#;
                view.evaluate_script_with_callback(pause, move |json| {
                    let _ = tx.send(position_seconds(&json).unwrap_or(0));
                })?;
                self.handoff = Some(Handoff {
                    started: Instant::now(),
                    position: rx,
                    paused_at: None,
                    capture: None,
                });
                return Ok(false);
            }
        };
        let preview = Self::preview_for(&mut self.previews, &active.target);
        if let Some(capture) = &mut handoff.capture {
            if let Some(result) = capture.poll(Some(view), ctx) {
                if let Some(image) = result {
                    preview.paused_image = Some(snapshot::texture(ctx, &image));
                }
                return Ok(true);
            }
        } else {
            if handoff.paused_at.is_none() {
                if let Ok(seconds) = handoff.position.try_recv() {
                    preview.seconds = seconds;
                    handoff.paused_at = Some(Instant::now());
                }
            }
            if handoff
                .paused_at
                .is_some_and(|paused| ready_to_capture_player(paused.elapsed()))
            {
                handoff.capture = Some(snapshot::VideoFrame::start_player(view, ctx));
            }
        }
        Ok(handoff.started.elapsed() >= HANDOFF_TIMEOUT)
    }

    pub fn finish_pass(
        &mut self,
        ctx: &Context,
        window: &impl HasWindowHandle,
        scroll_passthrough: bool,
    ) -> wry::Result<()> {
        self.youtube_previews.update(ctx);
        self.poll_preview(ctx);
        if self.active.as_ref().is_some_and(|active| {
            self.rect(ctx, active.target.id, &active.target.source)
                .is_none()
        }) {
            if let Some((target, status)) = self.active.as_mut().map(|active| {
                active.autoplay = false;
                (active.target.clone(), active.status.as_ref())
            }) {
                if let Some(status) = status.filter(|status| !status.failed) {
                    Self::preview_for(&mut self.previews, &target).seconds = status.seconds as u32;
                }
            }
            if self.visible && !ctx.memory(|mem| mem.any_popup_open()) {
                self.park_for_capture(ctx)?;
                if !self.handoff_ready(ctx)? {
                    ctx.request_repaint_after(TICK);
                    return Ok(());
                }
            }
            self.hide();
            self.handoff = None;
        }
        if let Some(request) = self.requested.clone() {
            let already_active = self.active.as_ref().is_some_and(|active| {
                active.target == request
                    && active.status.as_ref().is_none_or(|status| !status.failed)
            });
            if self.rect(ctx, request.id, &request.source).is_none() || already_active {
                self.requested = None;
                self.handoff = None;
            } else if self.handoff_ready(ctx)? {
                self.requested = None;
                self.handoff = None;
                let id = request.id;
                let remote = matches!(request.source, Source::Remote(_));
                if let Err(error) = self.load(window, request) {
                    if !remote {
                        return Err(error);
                    }
                    self.failed_remote_load = Some(id);
                    // Do not accidentally bring back the previous document.
                    self.clear_document();
                    self.active = None;
                }
            }
        }
        self.check_document()?;
        if self
            .active
            .as_ref()
            .is_some_and(|active| active.status.as_ref().is_some_and(|status| status.failed))
        {
            self.hide();
        }
        let rect = self
            .active
            .as_ref()
            .and_then(|active| self.rect(ctx, active.target.id, &active.target.source));
        if self.requested.is_none()
            && self
                .active
                .as_ref()
                .is_some_and(|active| active.status.as_ref().is_some_and(|status| !status.failed))
        {
            if let Some(rect) = rect {
                let view = self.view.as_ref().unwrap();
                if self.bounds != Some(rect) {
                    let scale = ctx.zoom_factor();
                    view.set_bounds(wry::Rect {
                        position: wry::dpi::LogicalPosition::new(
                            rect.min.x * scale,
                            rect.min.y * scale,
                        )
                        .into(),
                        size: wry::dpi::LogicalSize::new(
                            rect.width() * scale,
                            rect.height() * scale,
                        )
                        .into(),
                    })?;
                    self.bounds = Some(rect);
                }
                if !self.visible {
                    view.set_visible(true)?;
                    set_media_suspended(view, false);
                    self.visible = true;
                }
                // A click grants one play attempt for this load. Wait for the
                // visible embed's player API, which can appear after the page.
                let active = self.active.as_mut().unwrap();
                if active.autoplay && active.status.as_ref().is_some_and(|status| status.can_play) {
                    let play = match active.target.source {
                        Source::PrimalMp4 => {
                            "document.querySelector('video')?.play().catch(() => {})"
                        }
                        Source::Remote(_) => {
                            "(() => { const v = document.querySelector('video'); v?.play().catch(() => { v.dataset.playFailed = 'true'; }); })()"
                        }
                        Source::Local(_) => {
                            view.evaluate_script(&format!("(() => {{const v = document.querySelector('video'); if (v) v.currentTime = {};}})()", active.local_start))?;
                            "document.querySelector('video')?.play().catch(() => {})"
                        }
                        Source::YouTube(_) => {
                            r#"(() => {
                            const player = document.querySelector('#movie_player');
                            if (typeof player?.playVideo === 'function') player.playVideo();
                            else document.querySelector('video')?.play().catch(() => {});
                        })()"#
                        }
                    };
                    view.evaluate_script(play)?;
                    active.autoplay = false;
                }
                if scroll_passthrough && self.scroll.is_none() {
                    self.scroll = ScrollMonitor::install(view);
                }
                if !scroll_passthrough {
                    self.scroll = None;
                }
            }
        }
        if self.visible && self.handoff.is_none() {
            self.capture_playing_preview(ctx);
        }
        if self.active.is_some() {
            ctx.request_repaint_after(TICK);
        }
        Ok(())
    }

    #[cfg(feature = "native-e2e")]
    pub(super) fn probe_document_fits_viewport(&self) -> wry::Result<mpsc::Receiver<bool>> {
        let (tx, rx) = mpsc::channel();
        if let Some(view) = &self.view {
            view.evaluate_script_with_callback(
                "(() => { const root = document.documentElement; return root.scrollHeight <= root.clientHeight && root.scrollWidth <= root.clientWidth; })()",
                move |result| { let _ = tx.send(result == "true"); },
            )?;
        }
        Ok(rx)
    }

    pub fn ready_position(&self, id: Id) -> Option<f64> {
        let active = self
            .active
            .as_ref()
            .filter(|active| active.target.id == id)?;
        let status = active.status.as_ref().filter(|status| !status.failed)?;
        self.visible.then_some(status.seconds)
    }

    pub fn has_snapshot(&self, id: Id) -> bool {
        self.previews
            .get(&id)
            .is_some_and(|(_, preview)| preview.displayed_image(false).is_some())
    }

    pub fn views_created(&self) -> usize {
        self.builds
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_pause_capture_does_not_display_a_playing_frame() {
        let ctx = Context::default();
        let texture = |label| {
            ctx.load_texture(
                label,
                egui::ColorImage::new([1, 1], egui::Color32::WHITE),
                Default::default(),
            )
        };
        let mut preview = Preview {
            image: Some(texture("playing frame")),
            ..Default::default()
        };
        assert!(preview.displayed_image(true).is_none());
        assert_eq!(
            preview.displayed_image(false).unwrap().id(),
            preview.image.as_ref().unwrap().id()
        );
        preview.paused_image = Some(texture("completed pause capture"));
        for pending in [true, false] {
            assert_eq!(
                preview.displayed_image(pending).unwrap().id(),
                preview.paused_image.as_ref().unwrap().id()
            );
        }
    }

    #[test]
    fn paused_capture_waits_for_controls_to_paint() {
        assert!(!ready_to_capture_player(Duration::ZERO));
        assert!(!ready_to_capture_player(
            PAUSED_CONTROLS_SETTLE - Duration::from_millis(1)
        ));
        assert!(ready_to_capture_player(PAUSED_CONTROLS_SETTLE));
    }

    #[test]
    fn direct_video_documents_cannot_overflow_their_viewport() {
        let remote =
            RemoteVideo::from_resolved(Url::parse("https://example.com/video.mp4").unwrap())
                .unwrap();
        let local = LocalVideo::stage(b"fixture", "mp4").unwrap();
        let local_html = std::fs::read_to_string(local.0.path().join("player.html")).unwrap();
        for html in [remote.html(1, 0), local_html] {
            assert!(html.contains("overflow:hidden"));
            assert!(html.contains("video{display:block;width:100%;height:100%;object-fit:contain}"));
        }
    }

    #[test]
    fn remote_html_uses_one_exact_origin_and_escapes_the_signed_resource_attribute() {
        let url = Url::parse("https://video.example:8443/clip.mp4?k=1&v='%22'><iframe>").unwrap();
        let html = RemoteVideo::from_resolved(url).unwrap().html(7, 3);
        assert!(html.contains("media-src https://video.example:8443;"));
        assert!(html.contains("default-src 'none'; base-uri 'none'; form-action 'none'"));
        assert!(html.contains("name=\"referrer\" content=\"no-referrer\""));
        assert!(html.contains("clip.mp4?k=1&amp;v="));
        assert!(!html.contains("<iframe>"));
        let ipv6 =
            RemoteVideo::from_resolved(Url::parse("https://[2600::1]/clip.mp4").unwrap()).unwrap();
        assert!(ipv6.html(1, 0).contains("media-src https://[2600::1]:443;"));
    }

    #[test]
    fn remote_document_rejects_non_https_or_credentialed_sources() {
        for url in [
            "http://video.example/clip.mp4",
            "file:///clip.mp4",
            "https://user:pass@video.example/clip.mp4",
        ] {
            assert!(RemoteVideo::from_resolved(Url::parse(url).unwrap()).is_none());
        }
    }

    #[test]
    fn staged_video_is_private_and_removed_on_drop() {
        let video = LocalVideo::stage(b"fixture", "mp4").unwrap();
        let directory = video.0.path().to_owned();
        assert_eq!(
            directory.metadata().unwrap().permissions().mode() & 0o077,
            0
        );
        assert_eq!(
            std::fs::read(directory.join("video.mp4")).unwrap(),
            b"fixture"
        );
        drop(video);
        assert!(!directory.exists());
    }

    #[test]
    fn staging_rejects_path_components() {
        assert!(LocalVideo::stage(b"fixture", "../mp4").is_err());
    }
}

//! Independent native players over egui slots. When clipped, suspend the player and let
//! egui draw the thumbnail; resizing the webview would resize the YouTube player.

use std::collections::HashMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use egui::{Context, Id, LayerId, Rect, Sense, Ui};
use objc2::MainThreadMarker;
use objc2_web_kit::{WKWebViewConfiguration, WKWebsiteDataStore};
use raw_window_handle::HasWindowHandle;
use url::Url;
use wry::{
    http, NewWindowResponse, WebView, WebViewBuilder, WebViewBuilderExtMacos, WebViewExtMacOS,
};

use crate::preview::{Previews, YouTubeMetadata};
use crate::scroll::ScrollMonitor;

// The opt-in harness exercises private placement and lifecycle hooks.
#[cfg(feature = "native-e2e")]
#[path = "../tests/native/mod.rs"]
mod native_e2e;
#[cfg(feature = "native-e2e")]
pub use native_e2e::run as run_native_e2e;

#[cfg(feature = "shared-player")]
#[path = "shared_player.rs"]
pub mod shared_player;

#[cfg(feature = "webview-snapshot")]
#[path = "snapshot.rs"]
mod snapshot;

const EMBED_HOST: &str = "www.youtube.com";
const MIN_PLAYER_SIZE: f32 = 200.0;
const MAX_HIDDEN_WEBVIEWS: usize = 2;
const POSITION_INTERVAL: Duration = Duration::from_secs(1);
const POSITION_CALLBACK_TIMEOUT: Duration = Duration::from_secs(2);

// The embed is the top-level document, so this can read its HTML media element
// directly. Ignore ads, live streams and an uninitialized player at time zero.
const POSITION_SCRIPT: &str = r#"(() => {
    const media = document.querySelector('video') ?? document.querySelector('audio');
    if (!media || media.readyState < 1 || !Number.isFinite(media.duration) ||
        document.querySelector('.ad-showing, .ytp-live') ||
        (media.currentTime === 0 && media.played.length === 0)) return null;
    return media.currentTime;
})()"#;

#[derive(Clone, Copy)]
struct LoadOptions {
    autoplay: bool,
    start_seconds: u32,
}

#[derive(Default)]
struct Position {
    seconds: u32,
    last_request: Option<Instant>,
    pending: Option<mpsc::Receiver<u32>>,
}

impl Position {
    fn collect(&mut self) {
        if let Some(receiver) = self.pending.take() {
            match receiver.try_recv() {
                Ok(seconds) => self.seconds = seconds,
                Err(mpsc::TryRecvError::Empty) => self.pending = Some(receiver),
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
        }
    }

    fn snapshot(&mut self, view: &WebView, ctx: &Context, force: bool) {
        let now = Instant::now();
        let elapsed = self.last_request.map(|time| now - time);
        let due = elapsed.is_none_or(|elapsed| elapsed >= POSITION_INTERVAL);
        let can_request = self.pending.is_none()
            || elapsed.is_some_and(|elapsed| elapsed >= POSITION_CALLBACK_TIMEOUT);
        if (force || due) && can_request {
            let (tx, rx) = mpsc::sync_channel(1);
            let ctx = ctx.clone();
            self.last_request = Some(now);
            if view
                .evaluate_script_with_callback(POSITION_SCRIPT, move |json| {
                    if let Some(seconds) = position_seconds(&json) {
                        let _ = tx.try_send(seconds);
                        if force {
                            ctx.request_repaint();
                        }
                    }
                })
                .is_ok()
            {
                self.pending = Some(rx);
            }
        }
    }
}

fn position_seconds(json: &str) -> Option<u32> {
    let time = serde_json::from_str::<f64>(json).ok()?;
    (0.0..=f64::from(u32::MAX))
        .contains(&time)
        .then_some(time as u32)
}

struct Slot {
    rect: Rect,
    layer: LayerId,
}

struct Playback {
    video: String,
    slot: Option<Slot>,
    scroll_monitor: Option<ScrollMonitor>,
    webview: Option<WebView>,
    last_bounds: Option<Rect>,
    last_visible_pass: u64,
    suspended: bool,
    autoplay_on_load: bool,
    position: Position,
    failed: bool,
}

/// Host-owned players. Call `begin_pass` and `finish_pass` around the UI on the
/// main thread, even on passes where no player widget is drawn.
pub struct YouTubePlayer {
    referer: http::HeaderValue,
    playbacks: HashMap<Id, Playback>,
    previews: Previews,
    scroll_passthrough: bool,
    pass: u64,
}

impl YouTubePlayer {
    /// Use the host app's macOS bundle identifier for YouTube's client identity.
    pub fn new(app_id: &str) -> Result<Self, http::header::InvalidHeaderValue> {
        Ok(Self {
            referer: http::HeaderValue::from_str(&format!("https://{app_id}"))?,
            playbacks: HashMap::new(),
            previews: Previews::default(),
            scroll_passthrough: false,
            pass: 0,
        })
    }

    /// When enabled, wheel and trackpad scrolling over the player goes to the
    /// host view instead. Off by default; clicks still go to YouTube either way.
    pub fn set_scroll_passthrough(&mut self, enabled: bool) {
        self.scroll_passthrough = enabled;
    }

    pub fn begin_pass(&mut self) {
        self.pass += 1;
        self.previews.begin_pass();
        for playback in self.playbacks.values_mut() {
            playback.slot = None;
        }
    }

    /// Close all players, e.g. when the host changes pages.
    pub fn close(&mut self) {
        self.playbacks.clear();
    }

    fn load_slot(&mut self, id: Id, video: String) {
        self.playbacks.insert(
            id,
            Playback {
                video,
                slot: None,
                scroll_monitor: None,
                webview: None,
                last_bounds: None,
                last_visible_pass: 0,
                suspended: false,
                autoplay_on_load: true,
                position: Position::default(),
                failed: false,
            },
        );
    }

    fn close_slot(&mut self, id: Id) {
        self.playbacks.remove(&id);
    }

    /// Cached oEmbed metadata for a previously visible video ID, if available.
    pub fn metadata(&self, video_id: &str) -> Option<&YouTubeMetadata> {
        self.previews.get(video_id).map(|preview| &preview.metadata)
    }

    /// Draw a slot with a stable ID unique to this occurrence of the link.
    /// Returns false for unsupported URLs so the host can draw a normal link.
    pub fn show(&mut self, ui: &mut Ui, id: Id, url: &Url) -> bool {
        let Some(video) = crate::video_id(url) else {
            self.close_slot(id);
            return false;
        };
        if self
            .playbacks
            .get(&id)
            .is_some_and(|playback| playback.video != video)
        {
            self.close_slot(id);
        }
        if ui.cursor().min.x > ui.max_rect().min.x {
            ui.end_row();
        }
        let row_height = ui.cursor().height();
        let width = ui.available_width();
        let min_side = MIN_PLAYER_SIZE / ui.ctx().zoom_factor();
        let usable = ui.is_enabled() && ui.is_visible() && !ui.is_sizing_pass();
        if !width.is_finite() || width <= 0.0 {
            ui.set_row_height(row_height);
            return true;
        }
        let size = egui::vec2(width, (width * 9.0 / 16.0).max(min_side));
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        // Gossip may render invisible notes to measure them. Only enqueue a fetch
        // if some of the card actually intersects the current viewport's clip.
        let visible = usable && ui.clip_rect().intersect(rect).is_positive();
        if visible {
            self.previews.request(&video);
        }
        let failed = self
            .playbacks
            .get(&id)
            .is_some_and(|playback| playback.failed);
        let can_embed = visible && width >= min_side && ui.clip_rect().contains_rect(rect);
        let response = ui.interact(rect, id.with("youtube-preview"), Sense::click());
        let can_activate = can_embed && (!self.playbacks.contains_key(&id) || failed);
        if response.clicked() && can_activate {
            self.load_slot(id, video.clone());
        }
        if can_activate {
            response
                .clone()
                .on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        response.context_menu(|ui| {
            if ui.button("Open on YouTube").clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url.as_str()));
                ui.close_menu();
            }
            if self.playbacks.contains_key(&id) && ui.button("Unload player").clicked() {
                self.close_slot(id);
                ui.close_menu();
            }
        });

        ui.painter()
            .rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
        if let Some(texture) = self
            .previews
            .get(&video)
            .and_then(|preview| preview.texture.as_ref())
        {
            let uv = cover_uv(texture.size_vec2(), rect.size());
            ui.painter()
                .image(texture.id(), rect, uv, egui::Color32::WHITE);
        }
        paint_youtube_badge(ui.painter(), rect);
        if failed {
            ui.painter().with_clip_rect(rect).text(
                rect.center_bottom() - egui::vec2(0.0, 8.0),
                egui::Align2::CENTER_BOTTOM,
                "Could not load the player. Click to retry.",
                egui::TextStyle::Body.resolve(ui.style()),
                egui::Color32::WHITE,
            );
        }
        if can_embed {
            let layer = ui.layer_id();
            let rect = ui
                .ctx()
                .layer_transform_to_global(layer)
                .map_or(rect, |t| t * rect);
            if let Some(playback) = self
                .playbacks
                .get_mut(&id)
                .filter(|playback| !playback.failed)
            {
                playback.slot = Some(Slot { rect, layer });
            }
        }
        ui.end_row();
        ui.set_row_height(row_height);
        true
    }

    pub fn finish_pass(&mut self, ctx: &Context, window: &impl HasWindowHandle) {
        self.previews.update(ctx);
        self.sync_players(ctx, |bounds, video, referer, options| {
            build_webview(window, video, referer.clone(), bounds, ctx.clone(), options)
        });
    }

    fn sync_players(
        &mut self,
        ctx: &Context,
        mut build: impl FnMut(wry::Rect, &str, &http::HeaderValue, LoadOptions) -> wry::Result<WebView>,
    ) {
        for playback in self.playbacks.values_mut() {
            playback.finish_pass(
                ctx,
                self.pass,
                self.scroll_passthrough,
                |bounds, video, options| build(bounds, video, &self.referer, options),
            );
        }
        self.trim_hidden_webviews(MAX_HIDDEN_WEBVIEWS);
    }

    fn trim_hidden_webviews(&mut self, limit: usize) {
        let hidden = self.playbacks.iter().filter_map(|(&id, playback)| {
            (playback.suspended && playback.webview.is_some())
                .then_some((id, playback.last_visible_pass))
        });
        for (id, _) in hidden_webviews_to_evict(hidden, limit) {
            if let Some(playback) = self.playbacks.get_mut(&id) {
                playback.drop_webview();
            }
        }
    }
}

fn hidden_webviews_to_evict(
    hidden: impl Iterator<Item = (Id, u64)>,
    limit: usize,
) -> Vec<(Id, u64)> {
    let mut hidden: Vec<_> = hidden.collect();
    if hidden.len() > limit {
        // Break ties by ID when slots were last visible on the same pass.
        hidden.sort_unstable_by_key(|(id, pass)| (*pass, id.value()));
        hidden.truncate(hidden.len() - limit);
    } else {
        hidden.clear();
    }
    hidden
}

impl Playback {
    fn visible_slot(&mut self, ctx: &Context) -> Option<Rect> {
        self.slot
            .take()
            .filter(|slot| {
                // Native views are drawn over egui regardless of its z-order.
                !ctx.memory(|mem| {
                    mem.any_popup_open()
                        || mem
                            .areas()
                            .visible_layer_ids()
                            .iter()
                            .any(|layer| layer.order > slot.layer.order)
                })
            })
            .map(|slot| slot.rect)
    }

    fn update_scroll_monitor(&mut self, enabled: bool) {
        if !enabled {
            self.scroll_monitor = None;
        } else if self.scroll_monitor.is_none() {
            self.scroll_monitor = self.webview.as_ref().and_then(ScrollMonitor::install);
        }
    }

    fn drop_webview(&mut self) {
        self.position.collect();
        self.scroll_monitor = None;
        self.webview = None;
        self.last_bounds = None;
        self.suspended = false;
    }

    fn suspend(&mut self, ctx: &Context) {
        // Never defer automatic playback until a later scroll or page reveal.
        self.autoplay_on_load = false;
        self.scroll_monitor = None;
        self.last_bounds = None;
        let Some(view) = &self.webview else { return };
        if self.suspended {
            return;
        }
        self.position.snapshot(view, ctx, true);
        // A hidden view can continue playing audio. On older macOS or on a native
        // visibility error, drop it instead. The slot stays active in either case.
        if set_media_suspended(view, true) && view.set_visible(false).is_ok() {
            self.suspended = true;
        } else {
            self.drop_webview();
        }
    }

    fn finish_pass(
        &mut self,
        ctx: &Context,
        pass: u64,
        scroll_passthrough: bool,
        build: impl FnOnce(wry::Rect, &str, LoadOptions) -> wry::Result<WebView>,
    ) {
        self.position.collect();
        let Some(rect) = self.visible_slot(ctx) else {
            self.suspend(ctx);
            return;
        };
        self.last_visible_pass = pass;
        if let Some(view) = &self.webview {
            self.position.snapshot(view, ctx, false);
        }
        ctx.request_repaint_after(POSITION_INTERVAL);
        // Wry's logical bounds use AppKit points, not zoomed egui points.
        let scale = ctx.zoom_factor();
        let rect = Rect::from_min_max(rect.min * scale, rect.max * scale);
        if self.last_bounds == Some(rect) {
            self.update_scroll_monitor(scroll_passthrough);
            return;
        }
        let bounds = wry::Rect {
            position: wry::dpi::LogicalPosition::new(rect.min.x, rect.min.y).into(),
            size: wry::dpi::LogicalSize::new(rect.width(), rect.height()).into(),
        };
        let result = if let Some(view) = &self.webview {
            view.set_bounds(bounds).and_then(|()| {
                if self.suspended {
                    view.set_visible(true)?;
                    set_media_suspended(view, false);
                    self.suspended = false;
                }
                Ok(())
            })
        } else {
            // The preview click grants autoplay for this creation only, not
            // for a later recreation after eviction, hiding, or a native error.
            let options = LoadOptions {
                autoplay: std::mem::take(&mut self.autoplay_on_load),
                start_seconds: self.position.seconds,
            };
            self.position.pending = None;
            self.position.last_request = None;
            build(bounds, &self.video, options).map(|view| self.webview = Some(view))
        };
        match result {
            Ok(()) => {
                self.last_bounds = Some(rect);
                self.update_scroll_monitor(scroll_passthrough);
            }
            Err(err) => {
                tracing::warn!(%err, "Could not display the YouTube webview");
                self.drop_webview();
                self.failed = true;
                ctx.request_repaint();
            }
        }
    }
}

// Fill the player rectangle without stretching the thumbnail. Crop the excess
// symmetrically on the axis that would extend beyond the player bounds.
fn cover_uv(source: egui::Vec2, target: egui::Vec2) -> Rect {
    let scale = (target.x / source.x).max(target.y / source.y);
    let visible = target / (source * scale);
    Rect::from_center_size(egui::pos2(0.5, 0.5), visible)
}

fn paint_youtube_badge(painter: &egui::Painter, slot: Rect) {
    let width = (slot.width() * 0.2).min(68.0);
    let badge = Rect::from_center_size(slot.center(), egui::vec2(width, width * 48.0 / 68.0));
    let painter = painter.with_clip_rect(slot);
    painter.rect_filled(badge, width * 0.16, egui::Color32::from_rgb(255, 0, 51));
    let center = badge.center();
    let point = |x, y| center + egui::vec2(x, y) * width;
    painter.add(egui::Shape::convex_polygon(
        vec![point(-0.13, -0.16), point(0.18, 0.0), point(-0.13, 0.16)],
        egui::Color32::WHITE,
        egui::Stroke::NONE,
    ));
}

fn set_media_suspended(view: &WebView, suspended: bool) -> bool {
    if !objc2::available!(macos = 12.0) {
        return false;
    }
    // SAFETY: Called on the main thread for a live WKWebView. Availability is
    // checked above and the optional completion block may be None.
    unsafe {
        let native = view.webview();
        if suspended {
            // Suspension alone lets WebKit resume the prior playback on return.
            // Explicitly pause first; unsuspending only re-enables controls.
            native.pauseAllMediaPlaybackWithCompletionHandler(None);
        }
        native.setAllMediaPlaybackSuspended_completionHandler(suspended, None);
    }
    true
}

fn build_webview(
    window: &impl HasWindowHandle,
    id: &str,
    referer: http::HeaderValue,
    bounds: wry::Rect,
    ctx: Context,
    options: LoadOptions,
) -> wry::Result<WebView> {
    let mtm = MainThreadMarker::new().ok_or(wry::Error::NotMainThread)?;
    // SAFETY: The configuration and data store are created and configured on
    // the main thread before WebKit starts loading the embed.
    let configuration = unsafe {
        let configuration = WKWebViewConfiguration::new(mtm);
        configuration.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        configuration
            .preferences()
            .setJavaScriptCanOpenWindowsAutomatically(false);
        configuration
    };
    let path = format!("/embed/{id}");
    let url = embed_url(&path, options);
    let mut headers = http::HeaderMap::new();
    headers.insert(http::header::REFERER, referer);
    let id = id.to_owned();
    WebViewBuilder::new()
        .with_webview_configuration(configuration)
        .with_autoplay(options.autoplay)
        .with_bounds(bounds)
        .with_url_and_headers(url, headers)
        .with_navigation_handler(move |target| {
            Url::parse(&target).is_ok_and(|url| {
                url.scheme() == "https"
                    && url.host_str() == Some(EMBED_HOST)
                    && url.port().is_none()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.path() == path
            })
        })
        .with_new_window_req_handler(move |target, _| {
            // Honor the player's Watch on YouTube action only for this video.
            // Open the canonical URL, dropping tracking and redirect parameters.
            if let Some(watch_url) = external_watch_url(&target, &id) {
                ctx.open_url(egui::OpenUrl::new_tab(watch_url));
                ctx.request_repaint();
            }
            NewWindowResponse::Deny
        })
        .with_download_started_handler(|_, _| false)
        .build_as_child(window)
}

fn embed_url(path: &str, options: LoadOptions) -> String {
    let autoplay = u8::from(options.autoplay);
    let mut url = format!("https://{EMBED_HOST}{path}?autoplay={autoplay}");
    if options.start_seconds > 0 {
        use std::fmt::Write;
        let _ = write!(url, "&start={}", options.start_seconds);
    }
    url
}

fn external_watch_url(target: &str, id: &str) -> Option<String> {
    let url = Url::parse(target).ok()?;
    (url.scheme() == "https"
        && url.host_str() == Some(EMBED_HOST)
        && url.path() == "/watch"
        && crate::video_id(&url).as_deref() == Some(id))
    .then(|| format!("https://{EMBED_HOST}/watch?v={id}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEO: &str = "dQw4w9WgXcQ";

    fn draw(player: &mut YouTubePlayer, ctx: &Context, clipped: bool, popup: bool) -> f32 {
        player.begin_pass();
        let mut height = 0.0;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(640.0, 600.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    if clipped {
                        ui.set_clip_rect(ui.clip_rect().with_max_y(100.0));
                    }
                    if popup {
                        ctx.memory_mut(|mem| mem.open_popup(Id::new("menu")));
                    }
                    let url = Url::parse(&format!("https://youtu.be/{VIDEO}")).unwrap();
                    height = ui
                        .horizontal_wrapped(|ui| {
                            ui.label("Example note text before the link");
                            assert!(player.show(ui, Id::new("slot"), &url));
                        })
                        .response
                        .rect
                        .height();
                });
            },
        );
        height
    }

    #[test]
    fn player_needs_activation_and_a_current_visible_slot() {
        let mut player = YouTubePlayer::new("com.example.app").unwrap();
        let ctx = Context::default();
        let inactive_height = draw(&mut player, &ctx, false, false);
        let id = Id::new("slot");
        assert!(player.playbacks.is_empty());

        player.load_slot(id, VIDEO.into());
        let full_height = draw(&mut player, &ctx, false, false);
        assert!(player
            .playbacks
            .get_mut(&id)
            .unwrap()
            .visible_slot(&ctx)
            .is_some());
        assert_eq!(full_height, inactive_height);

        let clipped_height = draw(&mut player, &ctx, true, false);
        assert!(player
            .playbacks
            .get_mut(&id)
            .unwrap()
            .visible_slot(&ctx)
            .is_none());
        assert_eq!(clipped_height, full_height);

        player.begin_pass(); // Virtualized away; no slot was reported this pass.
        assert!(player
            .playbacks
            .get_mut(&id)
            .unwrap()
            .visible_slot(&ctx)
            .is_none());

        draw(&mut player, &ctx, false, false);
        assert!(player
            .playbacks
            .get_mut(&id)
            .unwrap()
            .visible_slot(&ctx)
            .is_some());
        player.close(); // Explicit close or page change.
        assert!(player.playbacks.is_empty());
    }

    #[test]
    fn partial_clip_or_popup_does_not_disarm_player() {
        for (clipped, popup) in [(true, false), (false, true)] {
            let mut player = YouTubePlayer::new("com.example.app").unwrap();
            let ctx = Context::default();
            let id = Id::new("slot");
            player.load_slot(id, VIDEO.into());
            draw(&mut player, &ctx, clipped, popup);
            assert!(player
                .playbacks
                .get_mut(&id)
                .unwrap()
                .visible_slot(&ctx)
                .is_none());
        }
    }

    #[test]
    fn same_video_in_two_notes_has_independent_playback() {
        let mut player = YouTubePlayer::new("com.example.app").unwrap();
        let first = Id::new("note 3");
        let second = Id::new("note 9");
        let ctx = Context::default();
        let url = Url::parse(&format!("https://youtu.be/{VIDEO}")).unwrap();
        player.load_slot(first, VIDEO.into());
        player.load_slot(second, VIDEO.into());

        player.begin_pass();
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(480.0, 750.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    assert!(player.show(ui, first, &url));
                    assert!(player.show(ui, second, &url));
                });
            },
        );
        let first_rect = player
            .playbacks
            .get_mut(&first)
            .unwrap()
            .visible_slot(&ctx)
            .unwrap();
        let second_rect = player
            .playbacks
            .get_mut(&second)
            .unwrap()
            .visible_slot(&ctx)
            .unwrap();
        assert!(first_rect.bottom() <= second_rect.top());

        player.close_slot(first);
        assert!(!player.playbacks.contains_key(&first));
        assert!(player.playbacks.contains_key(&second));
    }

    #[test]
    fn thumbnail_click_activates_the_slot() {
        let mut player = YouTubePlayer::new("com.example.app").unwrap();
        let ctx = Context::default();
        let url = Url::parse(&format!("https://youtu.be/{VIDEO}")).unwrap();
        let id = Id::new("preview");
        let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 600.0));
        let pos = egui::pos2(100.0, 100.0);
        let mut draw = |events| {
            player.begin_pass();
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        assert!(player.show(ui, id, &url));
                    });
                },
            );
            player
                .playbacks
                .get_mut(&id)
                .and_then(|playback| playback.visible_slot(&ctx))
        };
        assert!(draw(vec![]).is_none());
        for pressed in [true, false] {
            let slot = draw(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            assert_eq!(slot.is_some(), !pressed);
        }
    }

    #[test]
    fn hidden_webview_budget_evicts_least_recently_visible_first() {
        let oldest = Id::new("oldest");
        let second = Id::new("second oldest");
        let third = Id::new("third oldest");
        let newest = Id::new("newest");
        let hidden = [(newest, 17), (oldest, 5), (third, 16), (second, 11)];
        assert_eq!(
            hidden_webviews_to_evict(hidden.into_iter(), MAX_HIDDEN_WEBVIEWS),
            [(oldest, 5), (second, 11)]
        );
        assert_eq!(
            hidden_webviews_to_evict([(newest, 17)].into_iter(), MAX_HIDDEN_WEBVIEWS).len(),
            0
        );
    }

    #[test]
    fn autoplay_is_not_deferred_after_the_slot_is_hidden() {
        let mut player = YouTubePlayer::new("com.example.app").unwrap();
        let id = Id::new("slot");
        let ctx = Context::default();
        player.load_slot(id, VIDEO.into());
        assert!(player.playbacks[&id].autoplay_on_load);

        // The slot disappears before the builder runs (e.g. a popup opened).
        player.sync_players(&ctx, |_, _, _, _| panic!("hidden slot must not build"));
        draw(&mut player, &ctx, false, false);
        let mut attempted = false;
        player.sync_players(&ctx, |_, _, _, options| {
            attempted = true;
            assert!(!options.autoplay);
            assert_eq!(options.start_seconds, 0);
            Err(wry::Error::NotMainThread) // No actual webview needed for this test.
        });
        assert!(attempted);
    }

    #[test]
    fn saved_position_is_validated_and_passed_to_the_embed() {
        assert_eq!(position_seconds("123.9"), Some(123));
        assert_eq!(position_seconds("0"), Some(0));
        for invalid in ["null", "-1", "1e100", "\"42\""] {
            assert_eq!(position_seconds(invalid), None);
        }
        let path = format!("/embed/{VIDEO}");
        assert_eq!(
            embed_url(
                &path,
                LoadOptions {
                    autoplay: false,
                    start_seconds: 123
                }
            ),
            format!("https://www.youtube.com{path}?autoplay=0&start=123")
        );
        assert_eq!(
            embed_url(
                &path,
                LoadOptions {
                    autoplay: true,
                    start_seconds: 0
                }
            ),
            format!("https://www.youtube.com{path}?autoplay=1")
        );
    }

    #[test]
    fn browser_handoff_is_restricted_to_the_same_video() {
        let canonical = format!("https://www.youtube.com/watch?v={VIDEO}");
        let tracked = format!("{canonical}&embeds_referring_euri=https%3A%2F%2Fother.example");
        assert_eq!(
            external_watch_url(&tracked, VIDEO).as_deref(),
            Some(canonical.as_str())
        );
        assert!(external_watch_url(&canonical, "abcdefghijk").is_none());
        assert!(
            external_watch_url(&format!("https://example.org/watch?v={VIDEO}"), VIDEO).is_none()
        );
        assert!(external_watch_url(
            &format!("https://www.youtube.com/redirect?v={VIDEO}"),
            VIDEO
        )
        .is_none());
    }

    #[test]
    fn thumbnail_fills_the_player_without_stretching() {
        let slot = egui::vec2(640.0, 360.0);
        let uv = cover_uv(egui::vec2(480.0, 360.0), slot);
        assert_eq!(uv.min, egui::pos2(0.0, 0.125));
        assert_eq!(uv.max, egui::pos2(1.0, 0.875));
        assert_eq!(cover_uv(slot, slot).size(), egui::Vec2::splat(1.0));
    }
}

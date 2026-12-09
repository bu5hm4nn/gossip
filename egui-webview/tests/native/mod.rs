//! Opt-in local fixture: real eframe window, AppKit child views, and WebKit media.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::*;

mod reuse_mp4;
#[cfg(feature = "shared-player")]
mod shared_remote;

const VIDEO: &str = "dQw4w9WgXcQ"; // Slot identity only; no YouTube requests.
const INITIAL_WIDTH: f32 = 780.0;
const RESIZED_WIDTH: f32 = 900.0;
const HEIGHT: f32 = 590.0;
const PROBE: &str = "(() => { const media = document.querySelector('audio'); return media && {paused: media.paused, time: media.currentTime}; })()";
// A muted, looping, ten-second PCM WAV generated in the page. An HTML media
// element (rather than a simulated state variable) exercises WKWebView's pause.
const FIXTURE: &str = r#"<!doctype html><meta charset="utf-8"><audio muted autoplay loop></audio>
<script>
const samples = 80000;
const wav = new ArrayBuffer(44 + 2 * samples);
const bytes = new Uint8Array(wav);
const view = new DataView(wav);
const ascii = (offset, text) => bytes.set([...text].map(c => c.charCodeAt(0)), offset);
const u16 = (offset, value) => view.setUint16(offset, value, true);
const u32 = (offset, value) => view.setUint32(offset, value, true);
ascii(0, 'RIFF'); u32(4, wav.byteLength - 8); ascii(8, 'WAVEfmt ');
u32(16, 16); u16(20, 1); u16(22, 1); u32(24, 8000); u32(28, 16000);
u16(32, 2); u16(34, 16); ascii(36, 'data'); u32(40, samples * 2);
document.querySelector('audio').src = URL.createObjectURL(new Blob([wav], {type: 'audio/wav'}));
</script>"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Playing,
    Clipped,
    Restored,
    Resized,
    Evicted,
    Recreated,
    Closed,
}

#[derive(Deserialize)]
struct Media {
    paused: bool,
    time: f64,
}

struct Harness {
    player: YouTubePlayer,
    slots: [Id; 2],
    url: Url,
    stage: Stage,
    deadline: Instant,
    native_builds: usize,
    recreated_start: Option<u32>,
    pending_media: Option<mpsc::Receiver<Option<Media>>>,
    before_clip: f64,
    restored_time: Option<(f64, Instant)>,
    initial_width: f64,
    passed: Rc<Cell<bool>>,
}

impl Harness {
    fn advance(&mut self, stage: Stage) {
        println!("PASS {:?}", self.stage);
        self.stage = stage;
        self.deadline = Instant::now() + Duration::from_secs(10);
        self.pending_media = None;
    }

    fn view(&self, index: usize) -> Option<&WebView> {
        self.player
            .playbacks
            .get(&self.slots[index])?
            .webview
            .as_ref()
    }

    fn media(&mut self, index: usize) -> Option<Media> {
        if let Some(receiver) = self.pending_media.take() {
            match receiver.try_recv() {
                Ok(result) => return result,
                Err(mpsc::TryRecvError::Empty) => {
                    self.pending_media = Some(receiver);
                    return None;
                }
                Err(mpsc::TryRecvError::Disconnected) => return None,
            }
        }
        let (sender, receiver) = mpsc::channel();
        self.view(index)?
            .evaluate_script_with_callback(PROBE, move |result| {
                let _ = sender.send(serde_json::from_str::<Media>(&result).ok());
            })
            .ok()?;
        self.pending_media = Some(receiver);
        None
    }

    fn check(&mut self, ctx: &Context) {
        if Instant::now() >= self.deadline {
            eprintln!(
                "FAIL {:?}: timed out ({} native views built)",
                self.stage, self.native_builds
            );
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let visible = |view: &WebView| !view.webview().isHiddenOrHasHiddenAncestor();
        match self.stage {
            Stage::Playing => {
                if self.view(0).is_some_and(visible) && self.view(1).is_some_and(visible) {
                    let first = self.view(0).unwrap().webview();
                    let second = self.view(1).unwrap().webview();
                    if std::ptr::eq(&*first, &*second)
                        || first.frame().origin.x == second.frame().origin.x
                    {
                        return; // Different note IDs must have different actual child views and positions.
                    }
                    if let Some(media) = self
                        .media(0)
                        .filter(|media| !media.paused && media.time > 2.25)
                    {
                        self.before_clip = media.time;
                        self.initial_width = first.frame().size.width;
                        self.advance(Stage::Clipped);
                    }
                }
            }
            Stage::Clipped => {
                if self.view(0).is_some_and(|view| !visible(view))
                    && self.view(1).is_some_and(visible)
                    && self.media(0).is_some_and(|media| media.paused)
                {
                    self.advance(Stage::Restored);
                }
            }
            Stage::Restored => {
                if self.native_builds == 2
                    && self.view(0).is_some_and(visible)
                    && self.view(1).is_some_and(visible)
                {
                    if let Some(media) = self.media(0) {
                        if !media.paused || media.time < self.before_clip {
                            eprintln!("FAIL Restored: media resumed or lost its position");
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            return;
                        }
                        let (time, started) = *self
                            .restored_time
                            .get_or_insert_with(|| (media.time, Instant::now()));
                        if (media.time - time).abs() > 0.05 {
                            eprintln!("FAIL Restored: media position changed while paused");
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            return;
                        }
                        if started.elapsed() >= Duration::from_millis(400) {
                            self.advance(Stage::Resized);
                            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                                RESIZED_WIDTH,
                                HEIGHT,
                            )));
                        }
                    }
                }
            }
            Stage::Resized => {
                if self.native_builds == 2
                    && self.view(0).is_some_and(|view| {
                        visible(view)
                            && view.webview().frame().size.width > self.initial_width + 20.0
                    })
                    && self.view(1).is_some_and(visible)
                {
                    self.advance(Stage::Evicted);
                }
            }
            Stage::Evicted => {
                // Use a zero budget here to exercise eviction with just two
                // child views. The LRU policy at the real limit has a unit test.
                self.player.trim_hidden_webviews(0);
                if self.view(0).is_none() && self.view(1).is_some_and(visible) {
                    self.advance(Stage::Recreated);
                }
            }
            Stage::Recreated => {
                if self.native_builds == 3
                    && self.view(0).is_some_and(visible)
                    && self.view(1).is_some_and(visible)
                    && self.recreated_start.is_some_and(|start| start >= 2)
                    && self.media(0).is_some_and(|media| {
                        media.paused
                            && (media.time - f64::from(self.recreated_start.unwrap())).abs() < 0.05
                    })
                {
                    self.player.close_slot(self.slots[0]);
                    self.advance(Stage::Closed);
                }
            }
            Stage::Closed => {
                if self.view(0).is_none() && self.view(1).is_some_and(visible) {
                    self.player.close();
                    println!("PASS {:?}", self.stage);
                    self.passed.set(true);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }
}

impl eframe::App for Harness {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        self.player.begin_pass();
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.columns(2, |columns| {
                for (index, ui) in columns.iter_mut().enumerate() {
                    let offset =
                        if index == 0 && matches!(self.stage, Stage::Clipped | Stage::Evicted) {
                            190.0
                        } else {
                            0.0
                        };
                    egui::ScrollArea::vertical()
                        .id_salt(index)
                        .vertical_scroll_offset(offset)
                        .show(ui, |ui| {
                            ui.add_space(70.0);
                            assert!(self.player.show(ui, self.slots[index], &self.url));
                            ui.add_space(700.0);
                        });
                }
            });
        });
        // Run production layout/reconciliation with a local builder. Do not pump
        // the oEmbed queue: this suite must pass with networking unavailable.
        self.player.sync_players(ctx, |bounds, _, _, options| {
            let html = if options.autoplay {
                FIXTURE.into()
            } else {
                self.recreated_start = Some(options.start_seconds);
                format!(
                    "{}<script>const media = document.querySelector('audio'); media.addEventListener('loadedmetadata', () => {{ media.currentTime = {}; }});</script>",
                    FIXTURE.replace(" autoplay", ""), options.start_seconds
                )
            };
            let view = WebViewBuilder::new()
                .with_incognito(true)
                .with_autoplay(options.autoplay)
                .with_html(html)
                .with_bounds(bounds)
                .build_as_child(frame)?;
            self.native_builds += 1;
            Ok(view)
        });
        self.check(ctx);
        ctx.request_repaint_after(Duration::from_millis(30));
    }
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(feature = "shared-player")]
    if std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--capture-controls")
    {
        return super::shared_player::run_capture_controls();
    }
    #[cfg(feature = "shared-player")]
    if std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--shared-remote-mp4")
    {
        return shared_remote::run();
    }
    if std::env::args_os().skip(1).any(|arg| arg == "--reuse-mp4") {
        return reuse_mp4::run();
    }
    if !objc2::available!(macos = 12.0) {
        return Err("The pause/restore native test requires macOS 12 or later".into());
    }
    let passed = Rc::new(Cell::new(false));
    let report = passed.clone();
    eframe::run_native(
        "egui-webview native E2E (offline)",
        eframe::NativeOptions {
            renderer: eframe::Renderer::Wgpu,
            viewport: egui::ViewportBuilder::default().with_inner_size([INITIAL_WIDTH, HEIGHT]),
            ..Default::default()
        },
        Box::new(move |_| {
            let mut player = YouTubePlayer::new("com.mikedilger.gossip")?;
            let slots = [Id::new("first note"), Id::new("second note")];
            for slot in slots {
                player.load_slot(slot, VIDEO.into());
            }
            Ok(Box::new(Harness {
                player,
                slots,
                url: Url::parse(&format!("https://youtu.be/{VIDEO}"))?,
                stage: Stage::Playing,
                deadline: Instant::now() + Duration::from_secs(10),
                native_builds: 0,
                recreated_start: None,
                pending_media: None,
                before_clip: 0.0,
                restored_time: None,
                initial_width: 0.0,
                passed: report,
            }))
        }),
    )?;
    if passed.get() {
        Ok(())
    } else {
        Err("Native YouTube E2E did not complete".into())
    }
}

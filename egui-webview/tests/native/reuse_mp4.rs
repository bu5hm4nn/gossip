//! Opt-in live experiment: move one WKWebView between two egui video slots.

use super::super::snapshot;
use super::*;

const HTML: &str = r#"<!doctype html><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; media-src https://blossom.primal.net https://r2a.primal.net; style-src 'unsafe-inline'; script-src 'unsafe-inline'">
<style>html,body,video{margin:0;width:100%;height:100%;background:black}</style>
<video playsinline preload="auto"></video>
<script>
const media = document.querySelector('video');
function activate(slot, start, url) {
    media.pause();
    media.removeAttribute('src');
    media.load();
    media.dataset.slot = slot;
    media.src = url;
    media.onloadedmetadata = () => { if (start > 0) media.currentTime = start; };
    media.load();
}
</script>"#;
const MP4: &str = "https://blossom.primal.net/ebf7c014eee050db7c2016745c6be0e3f61a472983cc3dd31a1cee66a3a8f5ae.mp4";
const PROBE: &str = r#"(() => {
    const v = document.querySelector('video');
    return {slot: Number(v.dataset.slot ?? -1), paused: v.paused, time: v.currentTime,
        ready: v.readyState >= 2 && !v.seeking, error: v.error?.code ?? null};
})()"#;

#[derive(Debug, Clone, Copy)]
enum Stage {
    LoadA,
    PlayA,
    PauseA,
    CaptureA,
    LoadB,
    PlayB,
    RestoreA,
    Hidden,
    Closed,
}

#[derive(Deserialize)]
struct Probe {
    slot: i32,
    paused: bool,
    time: f64,
    ready: bool,
    error: Option<u16>,
}

struct Reuse {
    view: Option<WebView>,
    native_view: Option<usize>,
    stage: Stage,
    since: Instant,
    saved_a: f64,
    probe: Option<mpsc::Receiver<Probe>>,
    snapshot: Option<mpsc::Receiver<snapshot::Snapshot>>,
    poster: Option<egui::TextureHandle>,
    hidden_at: Option<(f64, Instant)>,
    report: Rc<Cell<bool>>,
}

impl Reuse {
    fn advance(&mut self, stage: Stage) {
        println!("PASS {:?}", self.stage);
        self.stage = stage;
        self.since = Instant::now();
        self.probe = None;
    }

    fn view(&self) -> &WebView {
        self.view.as_ref().expect("single view is initialized")
    }

    fn probe(&mut self) -> Option<Probe> {
        if let Some(receiver) = &self.probe {
            match receiver.try_recv() {
                Ok(result) => {
                    self.probe = None;
                    return Some(result);
                }
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => self.probe = None,
            }
        }
        let (tx, rx) = mpsc::channel();
        self.view()
            .evaluate_script_with_callback(PROBE, move |json| {
                if let Ok(probe) = serde_json::from_str(&json) {
                    let _ = tx.send(probe);
                }
            })
            .ok()?;
        self.probe = Some(rx);
        None
    }

    fn activate(&self, slot: usize, start: f64) -> wry::Result<()> {
        self.view().set_visible(false)?;
        // Both slots deliberately use the same remote fixture. Removing the old
        // src and loading anew tests isolation of their playback positions.
        self.view()
            .evaluate_script(&format!("activate({slot}, {start}, '{MP4}')"))
    }

    fn show(&self, ctx: &Context, rect: Rect) -> wry::Result<()> {
        let scale = ctx.zoom_factor();
        self.view().set_bounds(wry::Rect {
            position: wry::dpi::LogicalPosition::new(rect.min.x * scale, rect.min.y * scale).into(),
            size: wry::dpi::LogicalSize::new(rect.width() * scale, rect.height() * scale).into(),
        })?;
        self.view().set_visible(true)
    }

    fn record_snapshot(&mut self, ctx: &Context, result: snapshot::Snapshot) {
        if let Some(image) = snapshot::decode(result) {
            let (w, h) = image.dimensions();
            let (lit, samples) = snapshot::interior_coverage(&image);
            println!("SNAPSHOT {w}x{h}: {lit}/{samples} interior samples nonblack");
            if samples > 0 && lit * 20 > samples {
                self.poster = Some(snapshot::texture(ctx, &image));
                return;
            }
        }
        println!("SNAPSHOT fallback: keep the placeholder rather than showing a blank capture");
    }

    fn check(&mut self, ctx: &Context, slots: [Rect; 2]) -> Result<(), Box<dyn std::error::Error>> {
        if self.since.elapsed() > Duration::from_secs(25) {
            return Err(format!("timed out in {:?}", self.stage).into());
        }
        let native = self.view().webview();
        if self.native_view != Some((&*native as *const _) as usize) {
            return Err("native view identity changed".into());
        }
        if matches!(self.stage, Stage::CaptureA) {
            let result = match self
                .snapshot
                .as_ref()
                .expect("capture requested")
                .try_recv()
            {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return Ok(()),
                Err(mpsc::TryRecvError::Disconnected) => Err("snapshot callback disconnected"),
            };
            self.snapshot = None;
            self.record_snapshot(ctx, result);
            self.activate(1, 0.0)?;
            self.advance(Stage::LoadB);
            return Ok(());
        }
        let Some(probe) = self.probe() else {
            return Ok(());
        };
        if let Some(code) = probe.error {
            return Err(format!("HTML media error {code} in {:?}", self.stage).into());
        }
        match self.stage {
            Stage::LoadA if probe.slot == 0 && probe.ready => {
                self.show(ctx, slots[0])?;
                self.view()
                    .evaluate_script("media.play().catch(console.error)")?;
                self.advance(Stage::PlayA);
            }
            Stage::PlayA if !probe.paused && probe.time >= 2.0 => {
                self.view().evaluate_script("media.pause()")?;
                self.advance(Stage::PauseA);
            }
            Stage::PauseA if probe.paused && probe.ready => {
                self.saved_a = probe.time;
                self.snapshot = Some(snapshot::capture(self.view(), ctx));
                self.advance(Stage::CaptureA);
            }
            Stage::LoadB if probe.slot == 1 && probe.ready && probe.paused && probe.time < 0.1 => {
                self.show(ctx, slots[1])?;
                if native.frame().origin.x < f64::from(slots[1].min.x * ctx.zoom_factor() - 1.0) {
                    return Err("native view did not move to B".into());
                }
                self.view()
                    .evaluate_script("media.play().catch(console.error)")?;
                self.advance(Stage::PlayB);
            }
            Stage::PlayB if !probe.paused && probe.time >= 0.5 => {
                self.activate(0, self.saved_a)?;
                self.advance(Stage::RestoreA);
            }
            Stage::RestoreA
                if probe.slot == 0
                    && probe.paused
                    && probe.ready
                    && (probe.time - self.saved_a).abs() < 0.2 =>
            {
                self.show(ctx, slots[0])?;
                self.view()
                    .evaluate_script("media.play().catch(console.error)")?;
                self.advance(Stage::Hidden);
            }
            Stage::Hidden => {
                if let Some((time, started)) = self.hidden_at {
                    if !probe.paused || (probe.time - time).abs() > 0.2 {
                        return Err("hidden media continued playing".into());
                    }
                    if started.elapsed() > Duration::from_millis(400) {
                        self.view = None;
                        self.advance(Stage::Closed);
                        println!("PASS Closed: one native view used for A → B → A");
                        self.report.set(true);
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                } else if !probe.paused && probe.time > self.saved_a + 0.2 {
                    set_media_suspended(self.view(), true);
                    self.view().set_visible(false)?;
                    self.hidden_at = Some((probe.time, Instant::now()));
                }
            }
            _ => {}
        }
        Ok(())
    }
}

impl eframe::App for Reuse {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        let mut slots = [Rect::NOTHING; 2];
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Single webview: A → B → A");
            ui.columns(2, |columns| {
                for (i, ui) in columns.iter_mut().enumerate() {
                    ui.label(if i == 0 { "Post A" } else { "Post B" });
                    let width = ui.available_width();
                    let (rect, _) = ui
                        .allocate_exact_size(egui::vec2(width, width * 9.0 / 16.0), Sense::hover());
                    slots[i] = rect;
                    ui.painter().rect_filled(rect, 0.0, egui::Color32::BLACK);
                    if let Some(poster) = self.poster.as_ref().filter(|_| i == 0) {
                        ui.painter().image(
                            poster.id(),
                            rect,
                            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE,
                        );
                    } else {
                        let label = if i == 0 && self.saved_a > 0.0 {
                            format!("Paused at {:.1}s", self.saved_a)
                        } else {
                            "Video preview".to_owned()
                        };
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            label,
                            egui::TextStyle::Body.resolve(ui.style()),
                            egui::Color32::WHITE,
                        );
                    }
                }
            });
        });
        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            if self.view.is_none() && matches!(self.stage, Stage::LoadA) {
                let view = WebViewBuilder::new()
                    .with_incognito(true)
                    .with_visible(false)
                    .with_autoplay(true)
                    .with_html(HTML)
                    .with_navigation_handler(|target| target == "about:blank")
                    .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
                    .with_download_started_handler(|_, _| false)
                    .build_as_child(frame)?;
                self.native_view = Some((&*view.webview() as *const _) as usize);
                self.view = Some(view);
            }
            if self.view.is_some() {
                // Wait for the local page before sending the first activation.
                if matches!(self.stage, Stage::LoadA) {
                    self.view().evaluate_script(&format!("if (typeof activate === 'function' && !media.dataset.slot) activate(0, 0, '{MP4}')"))?;
                }
                self.check(ctx, slots)?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            eprintln!("FAIL {:?}: {error}", self.stage);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(Duration::from_millis(30));
    }
}

pub(super) fn run() -> Result<(), Box<dyn std::error::Error>> {
    if !objc2::available!(macos = 12.0) {
        return Err("The native reuse experiment requires macOS 12 or later".into());
    }
    let passed = Rc::new(Cell::new(false));
    let report = passed.clone();
    eframe::run_native(
        "egui-webview single webview MP4 experiment",
        eframe::NativeOptions {
            renderer: eframe::Renderer::Wgpu,
            viewport: egui::ViewportBuilder::default().with_inner_size([900.0, 600.0]),
            ..Default::default()
        },
        Box::new(move |_| {
            Ok(Box::new(Reuse {
                view: None,
                native_view: None,
                stage: Stage::LoadA,
                since: Instant::now(),
                saved_a: 0.0,
                probe: None,
                snapshot: None,
                poster: None,
                hidden_at: None,
                report,
            }))
        }),
    )?;
    if passed.get() {
        Ok(())
    } else {
        Err("native webview reuse did not pass".into())
    }
}

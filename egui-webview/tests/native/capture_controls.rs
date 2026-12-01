//! Opt-in red test: compare the paused native controls with the frozen card.

use super::*;
use image::RgbaImage;
use objc2_core_graphics::{CGEvent, CGEventTapLocation, CGEventType, CGMouseButton};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Test {
    player: FeedPlayer,
    source: Source,
    window: Option<isize>,
    paused: Option<Instant>,
    live: Option<RgbaImage>,
    frozen_at: Option<Instant>,
    start: Instant,
    output: PathBuf,
    passed: Rc<Cell<bool>>,
    done: bool,
    scroll: bool,
    scrolled_out: bool,
    scroll_while_playing: bool,
    resume_from: Option<f64>,
    ready_to_scroll: bool,
    post_pointer_move: bool,
    next_hidden_check: Option<Instant>,
}

impl Test {
    fn move_pointer(&mut self, ctx: &Context, position: egui::Pos2) {
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorPosition(position));
        self.post_pointer_move = true;
    }

    fn capture_slot(&self, name: &str, slot: Rect, viewport: Rect) -> Result<RgbaImage, String> {
        let window = self.window.ok_or("No AppKit window")?.to_string();
        let path = self.output.join(format!("{name}-window.png"));
        let capture = Command::new("/usr/sbin/screencapture")
            .args(["-x", "-o", "-l", &window])
            .arg(&path)
            .output()
            .map_err(|e| e.to_string())?;
        if !capture.status.success() {
            return Err(format!(
                "Window capture failed (check Screen Recording permission): {}",
                String::from_utf8_lossy(&capture.stderr)
            ));
        }
        let image = image::open(path).map_err(|e| e.to_string())?.into_rgba8();
        let sx = image.width() as f32 / viewport.width();
        let sy = image.height() as f32 / viewport.height();
        // The harness window has no titlebar; use the same logical slot for
        // both captures and handle either Retina or 1x window images.
        let x = ((slot.left() - viewport.left()) * sx).round() as u32;
        let y = ((slot.top() - viewport.top()) * sy).round() as u32;
        let w = ((slot.width() * sx).round() as u32).min(image.width().saturating_sub(x));
        let h = ((slot.height() * sy).round() as u32).min(image.height().saturating_sub(y));
        if w < 100 || h < 100 {
            return Err("Invalid player crop".into());
        }
        let crop = image::imageops::crop_imm(&image, x, y, w, h).to_image();
        crop.save(self.output.join(format!("{name}-player.png")))
            .map_err(|e| e.to_string())?;
        Ok(crop)
    }

    fn check(&mut self, ctx: &Context, id: Id, slot: Rect) -> Result<bool, String> {
        if self.start.elapsed() > Duration::from_secs(30) {
            return Err("Timed out waiting for a playing video or frozen preview".into());
        }
        if self.live.is_none() {
            if self.paused.is_none()
                && self
                    .player
                    .ready_position(id)
                    .is_some_and(|time| time > 2.0)
            {
                let view = self.player.view.as_ref().ok_or("No live webview")?;
                self.window = view.webview().window().map(|window| window.windowNumber());
                view.evaluate_script(r#"(() => {
                    const video = document.querySelector('video');
                    const player = document.querySelector('#movie_player');
                    if (typeof player?.pauseVideo === 'function') player.pauseVideo();
                    else video?.pause();
                    for (const controls of player?.querySelectorAll('.ytp-chrome-bottom, .ytp-chrome-controls') ?? []) {
                        controls.style.setProperty('opacity', '1', 'important');
                        controls.style.setProperty('visibility', 'visible', 'important');
                    }
                })()"#).map_err(|e| e.to_string())?;
                if self.scroll_while_playing {
                    self.move_pointer(ctx, slot.center());
                }
                self.paused = Some(Instant::now());
            }
            if self
                .paused
                .is_some_and(|at| at.elapsed() > Duration::from_millis(350))
            {
                self.live = Some(self.capture_slot("live-paused", slot, ctx.screen_rect())?);
                if self.scroll_while_playing {
                    // Move the real pointer out of the video but keep it in
                    // the harness window. Waiting alone leaves controls up.
                    self.move_pointer(ctx, egui::pos2(slot.center().x, slot.bottom() + 32.0));
                    self.resume_from = self.player.ready_position(id);
                    self.player
                        .view
                        .as_ref()
                        .ok_or("No video to resume")?
                        .evaluate_script("document.querySelector('video').play().catch(() => {})")
                        .map_err(|e| e.to_string())?;
                } else {
                    self.ready_to_scroll = true;
                }
            }
        } else if self.scroll_while_playing && !self.ready_to_scroll {
            if self
                .next_hidden_check
                .is_none_or(|time| Instant::now() >= time)
                && self.resume_from.is_some_and(|start| {
                    self.player
                        .ready_position(id)
                        .is_some_and(|time| time >= start + 4.0)
                })
            {
                let playing =
                    self.capture_slot("playing-after-pointer-exit", slot, ctx.screen_rect())?;
                let (_, retained) = compare_preview(
                    self.live.as_ref().ok_or("Missing paused reference")?,
                    &playing,
                )
                .ok_or("Paused reference lacks visible control glyphs")?;
                println!(
                    "Playing after pointer exit: {retained:.0}% of paused control glyphs visible"
                );
                if retained >= 30.0 {
                    self.next_hidden_check = Some(Instant::now() + Duration::from_millis(750));
                    return Ok(false);
                }
                self.ready_to_scroll = true;
            }
        } else if self.scroll && !self.scrolled_out {
            if self.player.is_capturing_offscreen(id) {
                let frame = self
                    .player
                    .view
                    .as_ref()
                    .ok_or("Missing parked view")?
                    .webview()
                    .frame();
                if frame.origin.x + frame.size.width > 0.0 {
                    return Err("Capturing webview still covers the feed".into());
                }
            }
            if self.player.is_active(id)
                && !self.player.visible
                && self.player.rect(ctx, id, &self.source).is_none()
            {
                self.scrolled_out = true;
                println!("PASS feed scroll hid the original native player before switching");
            }
        } else if let Some(live) = self
            .live
            .as_ref()
            .filter(|_| !self.player.is_active(id) && self.player.has_snapshot(id))
        {
            let at = self.frozen_at.get_or_insert_with(Instant::now);
            if at.elapsed() > Duration::from_millis(350) {
                let frozen = self.capture_slot("frozen", slot, ctx.screen_rect())?;
                let (body, controls) = compare_preview(live, &frozen)
                    .ok_or("Live reference lacks visible control glyphs")?;
                println!("Preview difference (0–255): video {body:.1}; control glyphs retained: {controls:.0}%");
                // WebKit may omit AppKit's translucent blur behind the controls.
                // Compare their bright glyphs and labels rather than the blur.
                if body > 16.0 || controls < 75.0 {
                    return Err(
                        "Frozen card does not match the paused player; inspect the captured PNGs"
                            .into(),
                    );
                }
                return Ok(true);
            }
        }
        Ok(false)
    }
}

fn compare_preview(live: &RgbaImage, frozen: &RgbaImage) -> Option<(f64, f64)> {
    let frozen = image::imageops::resize(
        frozen,
        live.width(),
        live.height(),
        image::imageops::FilterType::Triangle,
    );
    let (w, h) = live.dimensions();
    let mean = |start: u32, end: u32| {
        let mut sum = 0u64;
        let mut count = 0u64;
        for y in (h * start / 100..h * end / 100).step_by(2) {
            for x in (w * 2 / 100..w * 98 / 100).step_by(2) {
                for channel in 0..3 {
                    sum += u64::from(
                        live.get_pixel(x, y)[channel].abs_diff(frozen.get_pixel(x, y)[channel]),
                    );
                    count += 1;
                }
            }
        }
        sum as f64 / count as f64
    };
    let bright = |pixel: &image::Rgba<u8>| pixel.0[..3].iter().all(|&channel| channel >= 220);
    let mut reference = 0;
    let mut retained = 0;
    // The lower quarter contains the control labels without the Resume overlay.
    // WebKit can show only a small play icon in the bottom-left corner
    // when the pointer is away. Include the edges as well as the full bar.
    for y in h * 3 / 4..h {
        for x in 0..w {
            if bright(live.get_pixel(x, y)) {
                reference += 1;
                if (y.saturating_sub(2)..=(y + 2).min(h - 1)).any(|py| {
                    (x.saturating_sub(2)..=(x + 2).min(w - 1))
                        .any(|px| bright(frozen.get_pixel(px, py)))
                }) {
                    retained += 1;
                }
            }
        }
    }
    (reference >= 24).then(|| {
        (
            mean(20, 40),
            100.0 * f64::from(retained) / f64::from(reference),
        )
    })
}

#[cfg(test)]
#[test]
fn controls_comparison_rejects_a_bare_frame_but_allows_a_different_backdrop() {
    let bare = RgbaImage::from_pixel(160, 100, image::Rgba([30, 30, 30, 255]));
    let mut live = bare.clone();
    let mut frozen = bare.clone();
    for y in 76..97 {
        for x in 4..156 {
            live.put_pixel(x, y, image::Rgba([65, 65, 65, 255]));
            if (y % 8 < 4) && (x % 20 < 8) {
                let white = image::Rgba([255, 255, 255, 255]);
                live.put_pixel(x, y, white);
                frozen.put_pixel(x, y, white);
            }
        }
    }
    let (_, retained) = compare_preview(&live, &bare).unwrap();
    assert_eq!(retained, 0.0);
    let (_, retained) = compare_preview(&live, &frozen).unwrap();
    assert_eq!(retained, 100.0);
}

impl eframe::App for Test {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        if self.done {
            return;
        }
        if std::mem::take(&mut self.post_pointer_move) {
            // Winit warps the cursor. A real mouse-moved event at the new
            // location tells WebKit's tracking areas that the pointer left.
            if let Some(position) = CGEvent::new(None) {
                if let Some(event) = CGEvent::new_mouse_event(
                    None,
                    CGEventType::MouseMoved,
                    CGEvent::location(Some(&position)),
                    CGMouseButton::Left,
                ) {
                    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
                }
            }
        }
        let id = Id::new("capture subject");
        let mut slot = Rect::NOTHING;
        self.player.begin_pass();
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.columns(2, |cols| {
                let hide = self.scroll && self.ready_to_scroll && self.player.is_active(id);
                egui::ScrollArea::vertical()
                    .id_salt("capture feed")
                    .vertical_scroll_offset(if hide { 360.0 } else { 0.0 })
                    .show(&mut cols[0], |ui| {
                        let width = ui.available_width();
                        slot = Rect::from_min_size(
                            ui.cursor().min,
                            egui::vec2(width, width * 9.0 / 16.0),
                        );
                        self.player.show(
                            ui,
                            id,
                            self.source.clone(),
                            self.live.is_none() && self.paused.is_none(),
                        );
                        ui.add_space(750.0);
                    });
                self.player.show(
                    &mut cols[1],
                    Id::new("next slot"),
                    Source::PrimalMp4,
                    self.live.is_some() && (!self.scroll || self.scrolled_out),
                );
            });
        });
        match self
            .player
            .finish_pass(ctx, frame, false)
            .map_err(|e| e.to_string())
            .and_then(|()| self.check(ctx, id, slot))
        {
            Ok(false) => ctx.request_repaint_after(Duration::from_millis(50)),
            Ok(true) => {
                self.done = true;
                self.passed.set(true);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(error) => {
                self.done = true;
                eprintln!("FAIL: {error}");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

pub(super) fn run() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::env::var_os("EGUI_CAPTURE_OUTPUT")
        .ok_or("Set EGUI_CAPTURE_OUTPUT to a fresh directory for the PNGs")?;
    let output = PathBuf::from(output);
    std::fs::create_dir(&output)?;
    let source = match std::env::var_os("EGUI_LOCAL_MP4") {
        Some(path) => Source::Local(LocalVideo::stage(&std::fs::read(Path::new(&path))?, "mp4")?),
        None => {
            let url = std::env::var("EGUI_YOUTUBE_URL")
                .unwrap_or_else(|_| "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into());
            Source::youtube(&Url::parse(&url)?).ok_or("Unsupported YouTube URL")?
        }
    };
    let passed = Rc::new(Cell::new(false));
    let report = passed.clone();
    eframe::run_native(
        "Frozen player controls E2E",
        eframe::NativeOptions {
            renderer: eframe::Renderer::Wgpu,
            viewport: egui::ViewportBuilder::default()
                .with_decorations(false)
                .with_inner_size([940.0, 410.0]),
            ..Default::default()
        },
        Box::new(move |_| {
            Ok(Box::new(Test {
                player: FeedPlayer::new("com.mikedilger.gossip")?,
                source,
                window: None,
                paused: None,
                live: None,
                frozen_at: None,
                start: Instant::now(),
                output,
                passed: report,
                done: false,
                scroll: std::env::args_os()
                    .skip(1)
                    .any(|arg| arg == "--scroll-out" || arg == "--scroll-while-playing"),
                scrolled_out: false,
                scroll_while_playing: std::env::args_os()
                    .skip(1)
                    .any(|arg| arg == "--scroll-while-playing"),
                resume_from: None,
                ready_to_scroll: false,
                post_pointer_move: false,
                next_hidden_check: None,
            }))
        }),
    )?;
    if passed.get() {
        Ok(())
    } else {
        Err("Frozen controls E2E did not pass".into())
    }
}

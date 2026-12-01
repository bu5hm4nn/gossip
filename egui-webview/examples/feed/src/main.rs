#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn main() -> eframe::Result {
    use eframe::egui;
    use egui_webview::shared_player::{FeedPlayer, LocalVideo, Source};
    use std::time::{Duration, Instant};

    struct Demo {
        player: FeedPlayer,
        direct: Source,
        youtube_url: String,
        feed: bool,
        scroll_passthrough: bool,
        smoke: Option<(usize, Instant)>,
        error: Option<String>,
    }

    impl eframe::App for Demo {
        fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
            self.player.begin_pass();
            egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut self.feed, "Show feed").changed() && !self.feed {
                        self.player.close_page();
                    }
                    ui.checkbox(&mut self.scroll_passthrough, "Scroll feed over video");
                    ui.menu_button("Test menu", |ui| {
                        ui.label("The native view must not cover this menu.");
                    });
                    ui.label(format!(
                        "Native views created: {}",
                        self.player.views_created()
                    ));
                });
                ui.text_edit_singleline(&mut self.youtube_url);
                if let Some(error) = &self.error {
                    ui.label(error);
                }
            });
            let slots = [egui::Id::new("primal-mp4"), egui::Id::new("youtube-embed")];
            let smoke_stage = self.smoke.map(|(stage, _)| stage);
            egui::CentralPanel::default().show(ctx, |ui| {
                if !self.feed {
                    ui.heading("Other page");
                    return;
                }
                let youtube = url::Url::parse(&self.youtube_url)
                    .ok()
                    .and_then(|url| Source::youtube(&url));
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.label("Post A · Direct MP4");
                    self.player.show(
                        ui,
                        slots[0],
                        self.direct.clone(),
                        matches!(smoke_stage, Some(0 | 2)),
                    );
                    ui.separator();
                    ui.label("Post B · YouTube");
                    if let Some(youtube) = youtube {
                        self.player
                            .show(ui, slots[1], youtube, matches!(smoke_stage, Some(1 | 3)));
                    } else {
                        ui.label("Enter a supported YouTube URL above.");
                    }
                    for index in 3..=30 {
                        ui.separator();
                        ui.label(format!(
                            "Example note {index} · scroll to test the player lifecycle"
                        ));
                    }
                });
            });
            if let Err(error) = self.player.finish_pass(ctx, frame, self.scroll_passthrough) {
                self.player.close_page();
                self.error = Some(format!("Webview error: {error}"));
                eprintln!("{}", self.error.as_deref().unwrap());
            }
            if let Some((stage, start)) = self.smoke {
                let youtube_stage = stage % 2 == 1;
                let ready = if youtube_stage {
                    let threshold = if stage == 1 { 2.0 } else { 2.5 };
                    self.player
                        .ready_position(slots[1])
                        .is_some_and(|seconds| seconds >= threshold)
                } else {
                    self.player
                        .ready_position(slots[0])
                        .is_some_and(|seconds| seconds >= 2.0)
                };
                if ready {
                    println!(
                        "PASS slot {}: {} native view(s) built",
                        if youtube_stage { "YouTube" } else { "MP4" },
                        self.player.views_created()
                    );
                    if stage == 1 {
                        println!(
                            "MP4 preview captured: {}",
                            self.player.has_snapshot(slots[0])
                        );
                    }
                    if stage == 2 {
                        println!(
                            "YouTube preview captured: {}",
                            self.player.has_snapshot(slots[1])
                        );
                    }
                    if stage == 3 {
                        if self.player.views_created() == 1 {
                            println!("PASS MP4 → YouTube → MP4 → YouTube reused one native view");
                        }
                        self.smoke = None;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    } else {
                        self.smoke = Some((stage + 1, Instant::now()));
                        ctx.request_repaint();
                    }
                } else if start.elapsed() > Duration::from_secs(20) {
                    eprintln!("FAIL switch demo at stage {stage}");
                    self.smoke = None;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else {
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
            }
        }
    }

    let app_id =
        std::env::var("YOUTUBE_DEMO_APP_ID").unwrap_or_else(|_| "com.mikedilger.gossip".into());
    let smoke = std::env::var_os("EGUI_DIRECT_MP4_SMOKE").is_some();
    eframe::run_native(
        "Single webview video feed demo",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size([680.0, 940.0]),
            renderer: eframe::Renderer::Wgpu,
            ..Default::default()
        },
        Box::new(move |_| {
            let direct = match std::env::var_os("EGUI_LOCAL_MP4") {
                Some(path) => Source::Local(LocalVideo::stage(&std::fs::read(path)?, "mp4")?),
                None => Source::PrimalMp4,
            };
            Ok(Box::new(Demo {
                player: FeedPlayer::new(&app_id)?,
                direct,
                youtube_url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into(),
                feed: true,
                scroll_passthrough: true,
                smoke: smoke.then(|| (0, Instant::now())),
                error: None,
            }))
        }),
    )
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn main() {
    eprintln!("The inline video demo requires Apple Silicon macOS.");
}

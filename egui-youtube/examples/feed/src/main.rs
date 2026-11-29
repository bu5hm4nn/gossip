#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn main() -> eframe::Result {
    use eframe::egui;
    use egui_youtube::YouTubePlayer;

    struct Demo {
        player: YouTubePlayer,
        url: String,
        feed: bool,
        scroll_passthrough: bool,
    }

    impl eframe::App for Demo {
        fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
            self.player.begin_pass();
            egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut self.feed, "Show feed").changed() {
                        self.player.close();
                    }
                    if ui
                        .checkbox(&mut self.scroll_passthrough, "Scroll feed over video")
                        .changed()
                    {
                        self.player.set_scroll_passthrough(self.scroll_passthrough);
                    }
                    ui.menu_button("Test menu", |ui| {
                        ui.label("The native view must not cover this menu.");
                    });
                });
                ui.text_edit_singleline(&mut self.url);
            });
            egui::CentralPanel::default().show(ctx, |ui| {
                if !self.feed {
                    ui.heading("Other page");
                    return;
                }
                let url = url::Url::parse(&self.url).ok();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for index in 0..30 {
                        ui.push_id(index, |ui| {
                            ui.label(format!("Example note {}", index + 1));
                            if index == 2 || index == 8 {
                                if let Some(url) = &url {
                                    let id = ui.make_persistent_id("video");
                                    self.player.show(ui, id, url);
                                }
                            } else {
                                ui.label("Scroll past this note to test the player lifecycle.");
                            }
                            ui.separator();
                        });
                    }
                });
            });
            self.player.finish_pass(ctx, frame);
        }
    }

    let app_id =
        std::env::var("YOUTUBE_DEMO_APP_ID").unwrap_or_else(|_| "com.mikedilger.gossip".into());
    eframe::run_native(
        "Inline YouTube feed demo",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size([740.0, 850.0]),
            renderer: eframe::Renderer::Wgpu,
            ..Default::default()
        },
        Box::new(move |_| {
            Ok(Box::new(Demo {
                player: YouTubePlayer::new(&app_id)?,
                url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into(),
                feed: true,
                scroll_passthrough: false,
            }))
        }),
    )
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn main() {
    eprintln!("The inline YouTube demo requires Apple Silicon macOS.");
}

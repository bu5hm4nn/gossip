//! Opt-in smoke test for the production remote-media document in the shared view.

use super::*;
use crate::shared_player::{FeedPlayer, RemoteVideo, Source, MP4};

struct Demo {
    player: FeedPlayer,
    source: Source,
    stage: usize,
    deadline: Instant,
    passed: Rc<Cell<bool>>,
    layout: Option<mpsc::Receiver<bool>>,
}

impl eframe::App for Demo {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        let ids = [Id::new("Primal MP4 A"), Id::new("Primal MP4 B")];
        self.player.begin_pass();
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.columns(2, |columns| {
                for (index, column) in columns.iter_mut().enumerate() {
                    self.player.show(
                        column,
                        ids[index],
                        self.source.clone(),
                        self.stage == index + 1,
                    );
                }
            });
        });
        let updated = self.player.finish_pass(ctx, frame, false).is_ok();
        let failed = !updated
            || ids
                .iter()
                .any(|&id| self.player.remote_start_failed(id) || self.player.failed(id));
        if failed || Instant::now() >= self.deadline {
            eprintln!("FAIL shared remote MP4 at stage {}", self.stage);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if self.stage == 0 && self.player.views_created() == 0 {
            println!("PASS no view before Play");
            self.stage = 1;
        } else if self.stage > 0
            && self
                .player
                .ready_position(ids[self.stage - 1])
                .is_some_and(|seconds| seconds > 1.0)
        {
            if let Some(layout) = &self.layout {
                match layout.try_recv() {
                    Ok(true) => self.layout = None,
                    Err(mpsc::TryRecvError::Empty) => {
                        ctx.request_repaint_after(Duration::from_millis(100));
                        return;
                    }
                    _ => {
                        eprintln!("FAIL direct video document overflowed its viewport");
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        return;
                    }
                }
            } else {
                self.layout = self.player.probe_document_fits_viewport().ok();
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            println!(
                "PASS shared remote MP4 slot {} fits its viewport",
                self.stage
            );
            if self.stage == 2 && self.player.views_created() == 1 {
                self.player.close_page();
                self.passed.set(!self.player.has_active());
                println!("PASS one native view reused and playback closed");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if self.stage == 1 {
                self.stage = 2;
                self.deadline = Instant::now() + Duration::from_secs(30);
            }
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }
}

pub(super) fn run() -> Result<(), Box<dyn std::error::Error>> {
    // This exercises the renderer, not Gossip's HTTP client. Resolve the public
    // test fixture outside WebKit and never print the effective URL.
    let fixture = std::env::var("EGUI_REMOTE_MP4").unwrap_or_else(|_| MP4.to_owned());
    let probe = std::process::Command::new("/usr/bin/curl")
        .args([
            "--silent",
            "--fail",
            "--location",
            "--max-redirs",
            "10",
            "--max-time",
            "20",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--range",
            "0-1",
            "--output",
            "/dev/null",
            "--write-out",
            "%{url_effective}",
            "--",
            &fixture,
        ])
        .output()?;
    if !probe.status.success() {
        return Err("Could not resolve the public Primal MP4".into());
    }
    let url = Url::parse(std::str::from_utf8(&probe.stdout)?)?;
    let remote = RemoteVideo::from_resolved(url).ok_or("Unexpected Primal MP4 origin")?;
    let passed = Rc::new(Cell::new(false));
    let report = passed.clone();
    eframe::run_native(
        "Gossip shared remote MP4 smoke test",
        eframe::NativeOptions {
            renderer: eframe::Renderer::Wgpu,
            viewport: egui::ViewportBuilder::default().with_inner_size([900.0, 500.0]),
            ..Default::default()
        },
        Box::new(move |_| {
            Ok(Box::new(Demo {
                player: FeedPlayer::new("com.mikedilger.gossip")?,
                source: Source::Remote(remote),
                stage: 0,
                deadline: Instant::now() + Duration::from_secs(30),
                passed: report,
                layout: None,
            }))
        }),
    )?;
    if passed.get() {
        Ok(())
    } else {
        Err("Shared remote video smoke test did not pass".into())
    }
}

use super::super::widgets::{self, CopyButton};
use super::{GossipUi, Page};
use eframe::egui;
use eframe::epaint::PathStroke;
use egui::{Align, Frame, Image, Layout, RichText, Ui};
use gossip_lib::{Profile, GLOBALS};
use std::path::Path;
use std::process::Command;

const CONTENT_WIDTH: f32 = 600.0;

pub(super) fn update(app: &mut GossipUi, ui: &mut Ui) {
    app.vert_scroll_area().show(ui, |ui| {
        let width = (ui.available_width() - 32.0).clamp(0.0, CONTENT_WIDTH);
        ui.vertical_centered(|ui| {
            ui.add_space(36.0);
            ui.allocate_ui_with_layout(
                egui::vec2(width, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(width);
                    header(app, ui);
                    ui.add_space(24.0);
                    build_details(app, ui);
                    ui.add_space(24.0);
                    local_data(app, ui);
                    ui.add_space(24.0);
                    credits(app, ui);
                    ui.add_space(24.0);
                },
            );
        });
    });
}

fn header(app: &GossipUi, ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.add(Image::new(&app.icon).fit_to_exact_size(egui::vec2(56.0, 56.0)));
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.heading(RichText::new("Gossip").color(app.theme.accent_color()));
            ui.weak(&app.about.description);
        });
    });
    ui.add_space(12.0);
    ui.horizontal_wrapped(|ui| {
        ui.hyperlink_to("Source code", &app.about.homepage);
        ui.weak("·");
        ui.hyperlink_to(
            "Learn about Nostr",
            "https://github.com/nostr-protocol/nostr",
        );
    });
}

fn build_details(app: &mut GossipUi, ui: &mut Ui) {
    Frame::group(ui.style())
        .fill(ui.visuals().faint_bg_color)
        .inner_margin(16.0)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new("BUILD VERSION").weak().small());
            ui.add(egui::Label::new(RichText::new(&app.about.version).strong()).selectable(true));
            ui.add_space(12.0);
            show_source_revision(app, ui);
            ui.add_space(12.0);
            ui.label(RichText::new("EXECUTABLE HASH").weak().small());
            match gossip_lib::executable_hash::result() {
                None => {
                    ui.label("Computing…");
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(50));
                }
                Some(Err(error)) => {
                    ui.label("Unavailable").on_hover_text(error.to_string());
                }
                Some(Ok(hash)) => show_hash(app, ui, hash),
            }
            show_attestations(app, ui);
        });
}

fn show_source_revision(app: &GossipUi, ui: &mut Ui) {
    ui.label(RichText::new("SOURCE COMMIT").weak().small());
    let commit = env!("GIT_HASH");
    if commit.is_empty() {
        ui.weak("Not recorded in this build");
        return;
    }

    ui.horizontal(|ui| {
        let width = width_before_copy_icon(ui);
        widgets::truncated_middle_label(
            ui,
            commit,
            width,
            format!("git checkout --detach {commit}"),
        );
        copy_icon(app, ui, commit, "Copy full Git commit");
    });
    ui.weak("Check out this commit and use the release build recipe to try to reproduce this executable.");
}

fn show_hash(app: &GossipUi, ui: &mut Ui, hash: &str) {
    ui.horizontal(|ui| {
        let width = width_before_copy_icon(ui);
        widgets::truncated_middle_label(ui, hash, width, format!("SHA-512: {hash}"));
        copy_icon(app, ui, hash, "Copy SHA-512 hash");
    });
}

fn show_attestations(app: &mut GossipUi, ui: &mut Ui) {
    ui.add_space(12.0);
    let header_response = ui.label(RichText::new("REBUILD ATTESTATIONS").weak().small());

    let Some(snapshot) = GLOBALS
        .build_attestations
        .snapshot(app.about_attestations_request)
    else {
        ui.label("Processing...");
        return;
    };

    if let Ok(signers) = snapshot.as_ref() {
        widgets::paint_count_badge_colored(
            ui,
            &app.theme,
            &header_response,
            signers.len(),
            Some(app.theme.lime_500()),
        );
    }

    match snapshot.as_ref() {
        Err(error) => {
            ui.label("Attestations unavailable").on_hover_text(error);
        }
        Ok(signers) if signers.is_empty() => {
            ui.label("No attestations seen from accounts you follow.");
        }
        Ok(signers) => {
            let mut page = None;
            ui.horizontal(|ui| {
                let mut signers = signers.iter().peekable();
                while let Some(signer) = signers.next() {
                    if ui
                        .link(&signer.name)
                        .on_hover_text(signer.pubkey.as_bech32_string())
                        .clicked()
                    {
                        page = Some(Page::Event(signer.event_id));
                    }
                    if signers.peek().is_some() {
                        ui.label(", ");
                    }
                }
            });
            if let Some(page) = page {
                app.set_page(ui.ctx(), page);
            }
        }
    }
}

fn width_before_copy_icon(ui: &Ui) -> f32 {
    (ui.available_width() - 20.0 - ui.spacing().item_spacing.x).max(0.0)
}

fn copy_icon(app: &GossipUi, ui: &mut Ui, text: &str, tooltip: &str) {
    let copy = CopyButton::new().stroke(PathStroke::new(1.4_f32, app.theme.accent_color()));
    if ui.add(copy).on_hover_text(tooltip).clicked() {
        ui.ctx().copy_text(text.to_owned());
    }
}

fn local_data(app: &GossipUi, ui: &mut Ui) {
    ui.heading("Local data");
    ui.add_space(5.0);
    ui.label(
        "Gossip keeps your keys, settings, relay information, and cached events on this device.",
    );
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let width = width_before_copy_icon(ui);
        let path = &app.about.storage_path;
        ui.scope(|ui| {
            ui.set_max_width(width);
            ui.add(
                egui::Label::new(RichText::new(path).monospace())
                    .wrap()
                    .selectable(true),
            );
        });
        copy_icon(app, ui, path, "Copy local data path");
    });
    ui.add_space(4.0);
    if ui.link("Open in file manager").clicked() {
        let ctx = ui.ctx().clone();
        GLOBALS.runtime.spawn_blocking(move || {
            let result = Profile::profile_dir()
                .map_err(|error| error.to_string())
                .and_then(|path| open_data_folder(&path));
            if let Err(error) = result {
                GLOBALS
                    .status_queue
                    .write()
                    .write(format!("Could not open the local data folder: {error}"));
                ctx.request_repaint();
            }
        });
    }
}

fn open_data_folder(path: &Path) -> Result<(), String> {
    let path = std::path::absolute(path).map_err(|error| error.to_string())?;
    if !path.is_dir() {
        return Err("the profile directory is unavailable".to_owned());
    }

    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer.exe"
    } else {
        "xdg-open"
    };
    let status = Command::new(program)
        .arg(path)
        .status()
        .map_err(|error| format!("{program}: {error}"))?;
    // Explorer can return 1 after handing the folder off to the running shell.
    if status.success() || (cfg!(target_os = "windows") && status.code() == Some(1)) {
        Ok(())
    } else {
        Err(format!("{program}: {status}"))
    }
}

fn credits(app: &GossipUi, ui: &mut Ui) {
    ui.separator();
    ui.add_space(8.0);
    let authors = app
        .about
        .authors
        .split(':')
        .map(|author| {
            author
                .split_once('<')
                .map_or(author, |(name, _)| name)
                .trim()
        })
        .collect::<Vec<_>>()
        .join(", ");
    ui.label(RichText::new(format!("Built by {authors}.")).small().weak());
    ui.label(
        RichText::new(format!(
            "{} license · Provided without warranty",
            app.about.license
        ))
        .small()
        .weak(),
    );
}

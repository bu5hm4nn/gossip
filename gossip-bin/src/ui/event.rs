use super::{widgets, GossipUi};
use eframe::egui::{Label, Ui};
use gossip_lib::GLOBALS;
use nostr_types::Id;

pub(super) fn update(app: &GossipUi, ui: &mut Ui, id: Id) {
    ui.heading("Event");
    ui.add(Label::new(id.as_bech32_string()).wrap().selectable(true));

    let event = match GLOBALS.db().read_event(id) {
        Ok(Some(event)) => event,
        Ok(None) => {
            ui.label("This event is no longer available locally.");
            return;
        }
        Err(error) => {
            ui.label("Could not read this event.")
                .on_hover_text(error.to_string());
            return;
        }
    };

    let json = match serde_json::to_string_pretty(&event) {
        Ok(json) => json,
        Err(error) => {
            ui.label("Could not format this event as JSON.")
                .on_hover_text(error.to_string());
            return;
        }
    };

    ui.horizontal(|ui| {
        ui.weak(format!("Kind {}", u32::from(event.kind)));
        if ui.button("Copy JSON").clicked() {
            ui.ctx().copy_text(json.clone());
        }
    });
    ui.separator();
    app.vert_scroll_area().id_salt(id).show(ui, |ui| {
        widgets::show_json(ui, &json);
    });
}

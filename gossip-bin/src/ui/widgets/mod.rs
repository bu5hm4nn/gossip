mod avatar;
use std::sync::Arc;

pub(crate) use avatar::{paint_avatar, paint_avatar_only, AvatarSize};

mod button;
pub use button::Button;

mod contact_search;
pub(super) use contact_search::{capture_keyboard_for_search, show_contact_search};

mod link_context_menu;
pub(super) use link_context_menu::{show_link_context, show_media_link_context};

mod copy_button;
pub(crate) mod list_entry;
pub use copy_button::{CopyButton, COPY_SYMBOL_SIZE};

mod nav_item;
use eframe::egui::{vec2, Color32, FontId, Galley, Pos2, Rect};
use egui_extras::syntax_highlighting::{code_view_ui, CodeTheme};
use egui_winit::egui::text::LayoutJob;
use egui_winit::egui::{
    self, Align, CornerRadius, FontSelection, Response, RichText, Sense, Ui, WidgetText,
};
pub use nav_item::NavItem;

mod relay_entry;
use nostr_types::RelayUrl;
pub use relay_entry::RelayEntry;

mod modal_popup;
pub use modal_popup::{modal_popup, modal_popup_dyn, ModalEntry};

mod more_menu;
pub(super) use more_menu::{
    MoreMenu, MoreMenuButton, MoreMenuItem, MoreMenuSubMenu, MoreMenuSwitch,
};

mod information_popup;
pub use information_popup::InformationPopup;
pub use information_popup::ProfilePopup;

mod switch;
pub use switch::switch_custom_at;
pub use switch::Switch;

mod textedit;
pub use textedit::TextEdit;

use super::assets::Assets;
use super::{GossipUi, Theme};

pub const DROPDOWN_DISTANCE: f32 = 10.0;
pub const TAGG_WIDTH: f32 = 200.0;

pub enum WidgetState {
    Default,
    Hovered,
    Active,
    Disabled,
    Focused,
}

pub fn page_header<R>(
    ui: &mut Ui,
    title: impl Into<egui::RichText>,
    right_aligned_content: impl FnOnce(&mut Ui) -> R,
) {
    let mut layout = LayoutJob::default();
    let title: RichText = title
        .into()
        .heading()
        .color(ui.visuals().widgets.noninteractive.fg_stroke.color);
    title.append_to(&mut layout, ui.style(), FontSelection::Default, Align::LEFT);
    let galley = ui.fonts(|fonts| fonts.layout_job(layout));
    page_header_layout(ui, galley, right_aligned_content)
}

pub fn page_header_layout<R>(
    ui: &mut Ui,
    galley: Arc<Galley>,
    right_aligned_content: impl FnOnce(&mut Ui) -> R,
) {
    ui.vertical(|ui| {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add_space(2.0);
                ui.label(galley);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(20.0);
                right_aligned_content(ui);
            });
        });
        ui.add_space(10.0);
    });
}

/// Paint a count pill to the right of a label without advancing the layout.
pub fn paint_count_badge(ui: &Ui, theme: &Theme, label: &Response, count: usize) {
    paint_count_badge_colored(ui, theme, label, count, None);
}

pub fn paint_count_badge_colored(
    ui: &Ui,
    theme: &Theme,
    label: &Response,
    count: usize,
    color: Option<Color32>,
) {
    let painter = ui.painter();
    let background = painter.add(egui::Shape::Noop);
    let pos = label.rect.right_center() + vec2(10.0, 1.0);
    let rect = painter
        .text(
            pos,
            egui::Align2::LEFT_CENTER,
            count.to_string(),
            FontId::proportional(8.0),
            badge_text_color(theme),
        )
        .expand2(vec2(5.0, 2.0))
        .translate(vec2(0.0, -1.0));
    painter.set(
        background,
        egui::Shape::rect_filled(
            rect,
            CornerRadius::same(rect.height() as u8),
            color.unwrap_or(theme.accent_color()),
        ),
    );
}

/// Paint a clickable help badge beside a label and render the supplied UI in its popup.
pub fn paint_help_badge(
    ui: &mut Ui,
    theme: &Theme,
    label: &Response,
    add_contents: impl FnOnce(&mut Ui),
) {
    let size = vec2(20.0, 20.0);
    let beside_label = Rect::from_center_size(label.rect.right_center() + vec2(16.0, 0.0), size);
    let right_edge = ui.max_rect().right().min(ui.clip_rect().right());
    let rect = if beside_label.right() <= right_edge {
        beside_label
    } else {
        ui.allocate_space(size).1
    };
    let response = ui
        .interact(rect, label.id.with("help_badge"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), "Help")
    });

    let fill = if response.hovered() || response.has_focus() {
        if ui.visuals().dark_mode {
            theme.accent_dark_b20()
        } else {
            theme.accent_light_b20()
        }
    } else {
        theme.accent_color()
    };
    let painter = ui.painter();
    painter.circle_filled(rect.center(), 7.0, fill);
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "?",
        FontId::new(10.0, egui::FontFamily::Name("Bold".into())),
        badge_text_color(theme),
    );

    let popup_id = response.id.with("popup");
    if response.clicked() {
        ui.memory_mut(|memory| memory.toggle_popup(popup_id));
    }
    egui::popup::popup_below_widget(
        ui,
        popup_id,
        &response,
        egui::popup::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_max_width(380.0);
            add_contents(ui);
        },
    );
}

fn badge_text_color(theme: &Theme) -> Color32 {
    if theme.dark_mode {
        theme.neutral_900()
    } else {
        theme.neutral_100()
    }
}

pub(super) fn show_json(ui: &mut Ui, json: &str) {
    code_view_ui(ui, &CodeTheme::from_style(ui.style()), json, "json");
}

/// Create a label which truncates after max_width
pub fn truncated_label(ui: &mut Ui, text: impl Into<WidgetText>, max_width: f32) -> Response {
    show_truncated_label(ui, text.into(), max_width, None)
}

/// Create a truncated label with a custom tooltip instead of the automatic full text.
pub fn truncated_label_with_tooltip(
    ui: &mut Ui,
    text: impl Into<WidgetText>,
    max_width: f32,
    tooltip: impl Into<WidgetText>,
) -> Response {
    show_truncated_label(ui, text.into(), max_width, Some(tooltip.into()))
}

/// Create a label that keeps both ends of the text visible when it has to truncate.
pub fn truncated_middle_label(
    ui: &mut Ui,
    text: &str,
    max_width: f32,
    tooltip: impl Into<WidgetText>,
) -> Response {
    let font = FontSelection::Default.resolve(ui.style());
    let text = ui.fonts(|fonts| {
        middle_elide(text, |candidate| {
            fonts
                .layout_no_wrap(
                    candidate.to_owned(),
                    font.clone(),
                    egui::Color32::PLACEHOLDER,
                )
                .size()
                .x
                <= max_width
        })
    });
    truncated_label_with_tooltip(ui, text.as_ref(), max_width, tooltip)
}

fn middle_elide<'a>(text: &'a str, fits: impl Fn(&str) -> bool) -> std::borrow::Cow<'a, str> {
    if fits(text) {
        return text.into();
    }
    if !fits("…") {
        return "".into();
    }

    let boundaries: Vec<_> = text
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(text.len()))
        .collect();
    let count = boundaries.len() - 1;
    let mut best = "…".to_owned();
    // Keep as many characters as fit, split as evenly as possible between the two ends.
    let (mut low, mut high) = (1, count.saturating_sub(1));
    while low <= high {
        let kept = low + (high - low) / 2;
        let prefix = &text[..boundaries[kept.div_ceil(2)]];
        let suffix = &text[boundaries[count - kept / 2]..];
        let candidate = format!("{prefix}…{suffix}");
        if fits(&candidate) {
            best = candidate;
            low = kept + 1;
        } else {
            high = kept - 1;
        }
    }
    best.into()
}

#[cfg(test)]
#[test]
fn middle_elision_keeps_both_ends_and_respects_utf8_boundaries() {
    let text = "éabc🦀";
    let elide = |width| middle_elide(text, |s| s.chars().count() <= width);
    assert_eq!(elide(5), text);
    assert_eq!(elide(4), "éa…🦀");
    assert_eq!(elide(3), "é…🦀");
    assert_eq!(elide(1), "…");
    assert_eq!(elide(0), "");
}

fn show_truncated_label(
    ui: &mut Ui,
    text: WidgetText,
    max_width: f32,
    tooltip: Option<WidgetText>,
) -> Response {
    let mut job = text.into_layout_job(
        ui.style(),
        FontSelection::Default,
        ui.layout().vertical_align(),
    );
    job.sections.first_mut().unwrap().format.color =
        ui.visuals().widgets.noninteractive.fg_stroke.color;
    job.wrap.break_anywhere = true;
    job.wrap.max_width = max_width;
    job.wrap.max_rows = 1;

    // new way of creating a galley since the above only creates a job now
    let galley = ui.fonts(|fonts| fonts.layout_job(job));

    let Some(tooltip) = tooltip else {
        return ui.label(galley);
    };

    // Use the label's layout, but paint it directly to skip egui's automatic elision tooltip.
    let (pos, galley, response) = egui::Label::new(galley)
        .sense(egui::Sense::click())
        .layout_in_ui(ui);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, ui.is_enabled(), galley.text())
    });
    ui.painter().galley(pos, galley, ui.visuals().text_color());
    response.on_hover_text(tooltip)
}

/// Display a relay-URL
pub fn relay_url(ui: &mut Ui, theme: &Theme, url: &RelayUrl) -> Response {
    let (symbol, color, spacer) = if url.as_url_crate_url().scheme() != "wss" {
        (
            "\u{00A0}\u{00A0}\u{1F513}",
            theme.red_500(),
            "\u{00A0}\u{00A0}\u{00A0}",
        )
    } else {
        ("", theme.accent_color(), "")
    };
    let text = format!(
        "{}{}",
        spacer,
        url.as_url_crate_url().domain().unwrap_or_default()
    );
    let response = ui.link(text);

    let mut font = FontId::default();
    font.size *= 0.7;

    ui.painter().text(
        response.rect.left_center(),
        egui::Align2::CENTER_CENTER,
        symbol,
        font,
        color,
    );

    response
}

pub fn relay_url_at(
    ui: &mut Ui,
    theme: &Theme,
    pos: Pos2,
    max_width: f32,
    url: &RelayUrl,
    font_size: Option<f32>,
    with_path: bool,
) -> Response {
    let (symbol, color, spacer) = if url.as_url_crate_url().scheme() != "wss" {
        (
            "\u{00A0}\u{00A0}\u{1F513}",
            theme.red_500(),
            "\u{00A0}\u{00A0}\u{00A0}",
        )
    } else {
        ("", theme.accent_color(), "")
    };
    let url = url.as_url_crate_url();
    let text = format!("{}{}", spacer, url.host_str().unwrap_or_default());
    let text = if let Some(size) = font_size {
        RichText::new(text).size(size)
    } else {
        RichText::new(text)
    };

    let rect = if !with_path {
        let galley = list_entry::text_to_galley_max_width(ui, text.into(), Align::LEFT, max_width);
        list_entry::draw_text_galley_at(ui, pos, galley, Some(theme.accent_color()), None)
    } else {
        let galley = list_entry::text_to_galley_max_width(ui, text.into(), Align::LEFT, max_width);
        let max_width = max_width - galley.rect.width();

        let path_text = if let Some(host) = url.host_str() {
            url.as_str()
                .split_once(host)
                .and_then(|(_before, after)| if after.len() > 1 { Some(after) } else { None })
        } else {
            url.as_str().split_once("/").map(|(_before, after)| after)
        };

        let path_text = format!(
            "\u{00A0}\u{00A0}{}",
            path_text.unwrap_or_default().trim_end_matches('/')
        );

        let path_text = if let Some(size) = font_size {
            RichText::new(path_text).size(size)
        } else {
            RichText::new(path_text)
        };
        let path_galley =
            list_entry::text_to_galley_max_width(ui, path_text.into(), Align::LEFT, max_width);

        let rect =
            list_entry::draw_text_galley_at(ui, pos, galley, Some(theme.accent_color()), None);
        let path_rect = list_entry::draw_text_galley_at(
            ui,
            pos + vec2(rect.width(), 0.0),
            path_galley,
            None,
            None,
        );

        rect.union(path_rect)
    };

    let response = ui.interact(rect, ui.next_auto_id().with("rtitle"), Sense::hover());

    let mut font = FontId::default();
    font.size = font_size.unwrap_or(font.size) * 0.7;

    ui.painter().text(
        response.rect.left_center(),
        egui::Align2::CENTER_CENTER,
        symbol,
        font,
        color,
    );

    response
}

/// Create a clickable label
pub fn clickable_label(ui: &mut Ui, enabled: bool, text: impl Into<WidgetText>) -> Response {
    let label = egui::Label::new(text)
        .selectable(false)
        .sense(Sense::click());
    ui.add_enabled(enabled, label)
}

pub fn break_anywhere_hyperlink_to(
    ui: &mut Ui,
    app: &mut GossipUi,
    text: impl Into<WidgetText>,
    url: impl ToString,
) {
    let mut job = text.into().into_layout_job(
        ui.style(),
        FontSelection::Default,
        ui.layout().vertical_align(),
    );
    job.wrap.break_anywhere = true;
    let url_string = url.to_string();
    ui.hyperlink_to(job, url).context_menu(|ui| {
        show_link_context(ui, app, url_string);
    });
}

pub fn options_menu_button(ui: &mut Ui, theme: &Theme, assets: &Assets) -> Response {
    let (response, painter) = ui.allocate_painter(vec2(20.0, 20.0), egui::Sense::click());
    let btn_rect = response.rect;
    let color = if response.hovered() {
        theme.accent_color()
    } else {
        ui.visuals().text_color()
    };
    let mut mesh = egui::Mesh::with_texture((&assets.options_symbol).into());
    mesh.add_rect_with_uv(
        btn_rect.shrink(2.0),
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        color,
    );
    painter.add(egui::Shape::mesh(mesh));
    response
}

pub fn giant_spinner(ui: &mut Ui, theme: &Theme) -> Response {
    // show a spinner
    let size = ui.available_width() / 2.0;
    ui.horizontal(|ui| {
        ui.add_space((ui.available_width() - size) / 2.0);
        let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
        {
            ui.ctx().request_repaint(); // because it is animated

            let spinner_color = if theme.dark_mode {
                theme.neutral_950()
            } else {
                egui::Color32::WHITE
            };
            let radius = (rect.height() / 2.0) - 2.0;
            let n_points = 240;
            let time = ui.input(|i| i.time);
            let start_angle = time * std::f64::consts::TAU;
            let end_angle = start_angle + 240f64.to_radians() * time.sin();
            let points: Vec<egui::Pos2> = (0..n_points)
                .map(|i| {
                    let angle = egui::lerp(start_angle..=end_angle, i as f64 / n_points as f64);
                    let (sin, cos) = angle.sin_cos();
                    rect.center() + radius * egui::vec2(cos as f32, sin as f32)
                })
                .collect();
            for point in points {
                ui.painter().circle_filled(point, 15.0, spinner_color);
            }
        }
        ui.painter().text(
            response.rect.center(),
            egui::Align2::CENTER_CENTER,
            "Loading",
            FontId::proportional(16.0),
            ui.visuals().text_color(),
        );
    })
    .response
}

pub(super) fn set_important_button_visuals(ui: &mut Ui, app: &GossipUi) {
    let visuals = ui.visuals_mut();
    visuals.widgets.inactive.weak_bg_fill = app.theme.accent_color();
    visuals.widgets.inactive.fg_stroke.width = 1.0;
    visuals.widgets.inactive.fg_stroke.color = app.theme.get_style().visuals.extreme_bg_color;
    visuals.widgets.hovered.weak_bg_fill = app.theme.navigation_text_color();
    visuals.widgets.hovered.fg_stroke.color = app.theme.accent_color();
    visuals.widgets.inactive.fg_stroke.color = app.theme.get_style().visuals.extreme_bg_color;
}

#[allow(dead_code)]
pub(crate) fn warning_frame<R>(
    ui: &mut Ui,
    app: &mut GossipUi,
    inner: impl FnOnce(&mut Ui, &mut GossipUi) -> R,
) -> R {
    egui::Frame::NONE
        .outer_margin(egui::Margin {
            left: 0,
            right: 0,
            top: 10,
            bottom: 20,
        })
        .inner_margin(egui::Margin::same(20))
        .fill(egui::Color32::from_rgb(0xFB, 0xBF, 0x24))
        .corner_radius(CornerRadius::same(4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.visuals_mut().override_text_color =
                    Some(egui::Color32::from_rgb(0x0a, 0x0a, 0x0a));
                inner(ui, app)
            })
            .inner
        })
        .inner
}

// /// UTF-8 safe truncate (String::truncate() can panic)
// #[inline]
// pub fn safe_truncate(s: &str, max_chars: usize) -> &str {
//     let v: Vec<&str> = s.split('\n').collect();
//     let s = v.first().unwrap_or(&s);
//     match s.char_indices().nth(max_chars) {
//         None => s,
//         Some((idx, _)) => &s[..idx],
//     }
// }

// #[test]
// fn safe_truncate_single_line() {
//     let input = "0123456789";
//     let output = safe_truncate(input, 5);
//     assert_eq!(&input[0..5], output);
// }

// #[test]
// fn safe_truncate_multi_line() {
//     let input = "1234567890\nabcdefg\nhijklmn";
//     let output = safe_truncate(input, 20);
//     assert_eq!(&input[0..10], output);
// }

fn interact_widget_state(ui: &mut Ui, response: &Response) -> WidgetState {
    if response.is_pointer_button_down_on() {
        WidgetState::Active
    } else if response.has_focus() {
        WidgetState::Focused
    } else if response.hovered() || response.highlighted() {
        WidgetState::Hovered
    } else if !ui.is_enabled() {
        WidgetState::Disabled
    } else {
        WidgetState::Default
    }
}

use crate::ui::widgets::{self};
use crate::ui::GossipUi;
#[cfg(feature = "egui-video")]
use crate::ui::{video_playback::PreparedVideo, VideoEntry, VideoSource};
use eframe::{egui, epaint};
use egui::{Image, Response, RichText, Ui};
use epaint::Vec2;
use gossip_lib::comms::ToOverlordMessage;
use gossip_lib::{MediaLoadingResult, GLOBALS};
use nostr_types::{FileMetadata, Url};

pub fn show_image(
    app: &mut GossipUi,
    ui: &mut Ui,
    url: Url,
    privacy_issue: bool,
    volatile: bool,
    file_metadata: Option<FileMetadata>,
) {
    // insert a newline if the current line has text
    if ui.cursor().min.x > ui.max_rect().min.x {
        ui.end_row();
    }
    let row_height = ui.cursor().height();
    let mut show_link = true;

    // Show image or loading placeholder
    if show(app, &url, privacy_issue) {
        if try_render_image(app, ui, url.clone(), volatile, file_metadata) {
            show_link = false;
        }
    }

    // Show link
    if show_link {
        let url_string = url.to_string();

        // show media toggle
        let response = if privacy_issue {
            ui.link("[ PRIVACY RISK Image ]").on_hover_text(format!("The sender might be trying to associate your nostr pubkey with your IP address. URL={}", url_string))
        } else {
            // show url on hover
            ui.link("[ Image ]").on_hover_text(url_string.clone())
        };

        if response.clicked() {
            app.media_hide_list.remove(&url);
            app.media_show_list.insert(url.clone());
            if !read_setting!(net_load_media) {
                GLOBALS.status_queue.write().write("Fetch Media setting is disabled. Right-click link to open in browser or copy URL".to_owned());
            }
        }

        response.context_menu(|ui| {
            widgets::show_media_link_context(ui, app, url);
        });
    }

    ui.end_row();

    // workaround for egui bug where image enlarges the cursor height
    ui.set_row_height(row_height);
}

pub fn show_video(
    app: &mut GossipUi,
    ui: &mut Ui,
    url: Url,
    privacy_issue: bool,
    volatile: bool,
    file_metadata: Option<FileMetadata>,
) {
    // insert a newline if the current line has text
    if ui.cursor().min.x > ui.max_rect().min.x {
        ui.end_row();
    }
    let row_height = ui.cursor().height();
    let mut show_link = true;

    // Show video player or loading placeholder
    if show(app, &url, privacy_issue) {
        if try_render_video(app, ui, url.clone(), volatile, file_metadata) {
            show_link = false;
        }
    }

    // Show link
    if show_link {
        let url_string = url.to_string();

        // show media toggle
        let response = if privacy_issue {
            ui.link("[ PRIVACY RISK Video ]").on_hover_text(format!(
                "The sender might be trying to associate your pubkey with your IP address. URL={}",
                url_string
            ))
        } else {
            // show url on hover
            ui.link("[ Video ]").on_hover_text(url_string.clone())
        };

        if response.clicked() {
            app.media_hide_list.remove(&url);
            app.media_show_list.insert(url.clone());
            if !read_setting!(net_load_media) {
                GLOBALS.status_queue.write().write("Fetch Media setting is disabled. Right-click link to open in browser or copy URL".to_owned());
            }
        }

        response.context_menu(|ui| {
            widgets::show_media_link_context(ui, app, url);
        });
    }

    ui.end_row();

    // workaround for egui bug where image enlarges the cursor height
    ui.set_row_height(row_height);
}

/// Try to fetch and render a piece of media
///  - return: true if successfully rendered, false otherwise
fn try_render_image(
    app: &mut GossipUi,
    ui: &mut Ui,
    url: Url,
    volatile: bool,
    file_metadata: Option<FileMetadata>,
) -> bool {
    match app.try_get_media(ui.ctx(), url.clone(), volatile, file_metadata.as_ref()) {
        MediaLoadingResult::Disabled => {
            // will render link
            false
        }
        MediaLoadingResult::Loading => {
            egui::Frame::NONE
                .inner_margin(egui::Margin::same(0))
                .outer_margin(egui::Margin {
                    top: 10,
                    left: 0,
                    right: 0,
                    bottom: 10,
                })
                .fill(egui::Color32::TRANSPARENT)
                .corner_radius(ui.style().noninteractive().corner_radius)
                .show(ui, |ui| {
                    let text = if let Some(fm) = &file_metadata {
                        if let Some(alt) = &fm.alt {
                            &format!("Loading image: {alt}")
                        } else if let Some(summary) = &fm.summary {
                            &format!("Loading image: {summary}")
                        } else {
                            "Loading image..."
                        }
                    } else {
                        "Loading image..."
                    };
                    let color = app.theme.notice_marker_text_color();
                    ui.label(RichText::new(text).color(color))
                });
            true
        }
        MediaLoadingResult::Ready(media) => {
            let size = media_scale(
                app.media_full_width_list.contains(&url),
                ui,
                media.size_vec2(),
            );

            // render the image with a nice frame around it
            egui::Frame::NONE
                .inner_margin(egui::Margin::same(0))
                .outer_margin(egui::Margin {
                    top: 10,
                    left: 0,
                    right: 0,
                    bottom: 10,
                })
                .fill(egui::Color32::TRANSPARENT)
                .corner_radius(ui.style().noninteractive().corner_radius)
                .show(ui, |ui| {
                    let response = ui.add(
                        Image::new(&media)
                            .max_size(size)
                            .maintain_aspect_ratio(true)
                            .sense(egui::Sense::click()),
                    );
                    if response.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }

                    // full-width toggle
                    if response.clicked() {
                        if app.media_full_width_list.contains(&url) {
                            app.media_full_width_list.remove(&url);
                        } else {
                            app.media_full_width_list.insert(url.clone());
                        }
                    }

                    add_media_menu(app, ui, url, &response, true);
                });
            true
        }
        MediaLoadingResult::Failed(ref s) => {
            let color = app.theme.notice_marker_text_color();
            ui.label(RichText::new(format!("COULD NOT LOAD MEDIA: {s}")).color(color));
            ui.end_row();
            false
        }
    }
}

#[cfg(feature = "egui-video")]
fn try_render_video(
    app: &mut GossipUi,
    ui: &mut Ui,
    url: Url,
    volatile: bool,
    file_metadata: Option<FileMetadata>,
) -> bool {
    let Some(video) = &app.video_context else {
        return false;
    };
    let source = VideoSource::select(
        &url.as_url_crate_url(),
        file_metadata
            .as_ref()
            .is_some_and(|metadata| metadata.x.is_some()),
        video.supports_http_streaming(),
        read_setting!(net_load_media_prefer_streaming),
    );
    if source == VideoSource::Http && !GossipUi::http_video_allowed() {
        return false;
    }
    // A stream from another occurrence of this URL cannot satisfy hash verification.
    let key = (url.clone(), source);
    if !app.video_players.allows_rendering(&key) {
        return false;
    }

    let show_full_width = app.media_full_width_list.contains(&url);
    let size = app
        .video_sizes
        .get(&url)
        .map(|&size| media_scale(show_full_width, ui, size));
    let height = size.map_or_else(|| media_size_limit(show_full_width, ui).y, |size| size.y);
    if skip_video_load(ui, height, app.video_players.get_mut(&key).is_some()) {
        if let Some(size) = size.filter(|_| read_setting!(net_load_media)) {
            ui.allocate_space(size);
            return true;
        }
        return false;
    }

    match app.ensure_video_player(&key, volatile, file_metadata.as_ref()) {
        MediaLoadingResult::Disabled => {
            // will render link
            false
        }
        MediaLoadingResult::Loading => {
            egui::Frame::NONE
                .inner_margin(egui::Margin::same(0))
                .outer_margin(egui::Margin {
                    top: 10,
                    left: 0,
                    right: 0,
                    bottom: 10,
                })
                .fill(egui::Color32::TRANSPARENT)
                .corner_radius(ui.style().noninteractive().corner_radius)
                .show(ui, |ui| {
                    let text = if let Some(fm) = &file_metadata {
                        // FIXME do blurhash
                        if let Some(alt) = &fm.alt {
                            &format!("Loading video: {alt}")
                        } else if let Some(summary) = &fm.summary {
                            &format!("Loading video: {summary}")
                        } else {
                            "Loading video..."
                        }
                    } else {
                        "Loading video..."
                    };
                    let color = app.theme.notice_marker_text_color();
                    ui.label(RichText::new(text).color(color))
                });
            true
        }
        MediaLoadingResult::Ready(()) => {
            use egui_video::VideoPlayer;

            let entry = app.video_players.get_mut(&key).expect("player is ready");
            let dimensions = match entry {
                VideoEntry::Streaming { player, .. } | VideoEntry::Player(player) => player
                    .dimensions()
                    .map(|[w, h]| Vec2::new(w as f32, h as f32)),
                _ => None,
            };
            if let Some(dimensions) = dimensions {
                app.video_sizes.insert(url.clone(), dimensions);
            }
            let size = if let Some(intrinsic_size) =
                dimensions.or_else(|| app.video_sizes.get(&url).copied())
            {
                media_scale(show_full_width, ui, intrinsic_size)
            } else {
                let limit = media_size_limit(show_full_width, ui);
                let width = limit.x.min(limit.y * 16.0 / 9.0).max(1.0);
                Vec2::new(width, width * 9.0 / 16.0)
            };
            let response = match entry {
                VideoEntry::WaitingForVisibility => {
                    let response = ui.add_sized(size, egui::Label::new("Connecting to video…"));
                    if video_rect_visible(ui, response.rect) {
                        *entry = VideoEntry::resolve(url.clone(), !volatile, ui.ctx().clone());
                    }
                    response
                }
                VideoEntry::Resolving(result, _) => {
                    use tokio::sync::oneshot::error::TryRecvError;
                    let response = ui.add_sized(size, egui::Label::new("Connecting to video…"));
                    if video_rect_visible(ui, response.rect) {
                        let resolved = match result.try_recv() {
                            Ok(result) => Some(result),
                            Err(TryRecvError::Empty) => None,
                            Err(TryRecvError::Closed) => {
                                Some(Err("Video stream request interrupted".into()))
                            }
                        };
                        if let Some(resolved) = resolved {
                            let video = app.video_context.as_ref().expect("video context is ready");
                            // Prepare the player without starting playback.
                            *entry = match resolved {
                                Ok(PreparedVideo::Cached(bytes)) => {
                                    match video.from_bytes(&bytes) {
                                        Ok(player) => VideoEntry::Player(player),
                                        Err(_) => VideoEntry::resolve(
                                            url.clone(),
                                            false,
                                            ui.ctx().clone(),
                                        ),
                                    }
                                }
                                result => {
                                    let streaming = match result {
                                        Ok(PreparedVideo::Stream(url)) => {
                                            video.from_url(url.as_str()).ok()
                                        }
                                        _ => None,
                                    };
                                    match streaming {
                                        Some(player) => VideoEntry::Streaming {
                                            player,
                                            saw_frame: false,
                                        },
                                        None => VideoEntry::FallingBack {
                                            play_when_ready: false,
                                        },
                                    }
                                }
                            };
                            ui.ctx().request_repaint();
                        }
                    }
                    response
                }
                VideoEntry::Streaming { player, saw_frame } => {
                    let response = player.ui(ui, [size.x, size.y]);
                    *saw_frame |= player.dimensions().is_some();
                    if video_rect_visible(ui, response.rect) {
                        if let Some(error) = player.take_error() {
                            if *saw_frame {
                                return video_load_error(app, ui, &url, error.to_string());
                            }
                            // Startup can only fail once playback was requested. Keep that
                            // request, but recheck visibility before starting the download.
                            *entry = VideoEntry::FallingBack {
                                play_when_ready: true,
                            };
                            ui.ctx().request_repaint();
                        }
                    }
                    response
                }
                VideoEntry::FallingBack { play_when_ready } => {
                    let response = ui.add_sized(
                        size,
                        egui::Label::new("Streaming failed; downloading instead…"),
                    );
                    if video_rect_visible(ui, response.rect) && GossipUi::http_video_allowed() {
                        let video = app.video_context.as_ref().expect("video context is ready");
                        match GossipUi::open_downloaded_video(
                            video,
                            &url,
                            volatile,
                            file_metadata.as_ref(),
                        ) {
                            MediaLoadingResult::Ready(mut player) => {
                                if *play_when_ready {
                                    player.play();
                                }
                                *entry = VideoEntry::Player(player);
                                ui.ctx().request_repaint();
                            }
                            MediaLoadingResult::Failed(error) => {
                                return video_load_error(app, ui, &url, error);
                            }
                            MediaLoadingResult::Disabled | MediaLoadingResult::Loading => {}
                        }
                    }
                    response
                }
                VideoEntry::Player(player) => {
                    let response = player.ui(ui, [size.x, size.y]);
                    if let Some(error) = player.take_error() {
                        return video_load_error(app, ui, &url, error.to_string());
                    }
                    response
                }
            };

            if video_rect_visible(ui, response.rect) {
                app.video_players.record_visible(&key);
            }

            // A preview click can expand the video, but clicks on the expanded
            // video belong to the player's play/pause control, not to resizing.
            if !show_full_width && response.clicked() {
                app.media_full_width_list.insert(url.clone());
            }
            add_media_menu(app, ui, url, &response, false);
            true
        }
        MediaLoadingResult::Failed(ref s) => {
            let color = app.theme.notice_marker_text_color();
            ui.label(RichText::new(format!("COULD NOT LOAD MEDIA: {s}")).color(color));
            ui.end_row();
            false
        }
    }
}

#[cfg(feature = "egui-video")]
fn video_load_error(app: &GossipUi, ui: &mut Ui, url: &Url, failure: String) -> bool {
    GLOBALS
        .media
        .set_has_failed(&url.to_unchecked_url(), failure.clone());
    ui.colored_label(app.theme.notice_marker_text_color(), failure);
    false
}

#[cfg(not(feature = "egui-video"))]
fn try_render_video(
    _app: &mut GossipUi,
    _ui: &mut Ui,
    _url: Url,
    _volatile: bool,
    _file_metadata: Option<FileMetadata>,
) -> bool {
    false
}

// Should we show the media, or fall back to a link?
fn show(app: &mut GossipUi, url: &Url, privacy_issue: bool) -> bool {
    // FIXME show/hide lists should persist app restarts
    let show_media_setting = read_setting!(show_media);
    let overriding_hide = app.media_hide_list.contains(url);
    let overriding_show = app.media_show_list.contains(url);
    overriding_show || (show_media_setting && !overriding_hide && !privacy_issue)
}

#[cfg(feature = "egui-video")]
fn skip_video_load(ui: &Ui, height: f32, has_player: bool) -> bool {
    // An existing player must report its actual widget rectangle for this pass.
    if has_player {
        return false;
    }
    if !ui.is_visible() {
        return true;
    }

    let row = ui.cursor();
    // Only estimate bounds at the start of a left-to-right row, where the widget
    // won't wrap again. Centering can move a video above the point returned by
    // next_widget_position(), which measures a zero-sized widget.
    if ui.layout().main_dir() != egui::Direction::LeftToRight || row.left() > ui.max_rect().left() {
        return false;
    }
    let clip = ui.clip_rect();
    row.top() >= clip.bottom() || row.bottom().max(row.top() + height) <= clip.top()
}

#[cfg(all(test, feature = "egui-video"))]
#[test]
fn wrapped_video_strip_at_lower_clip_edge_is_not_culled() {
    egui::__run_test_ui(|ui| {
        ui.horizontal_wrapped(|ui| {
            let top = ui.cursor().top();
            let clip = ui.clip_rect();
            let size = egui::vec2(80.0, 32.0);
            ui.set_clip_rect(clip.with_max_y(top));
            assert!(skip_video_load(ui, size.y, false));
            assert!(!skip_video_load(ui, size.y, true));

            ui.set_clip_rect(clip.with_max_y(top + 2.0));
            assert!(ui.next_widget_position().y > ui.clip_rect().bottom());

            let cull_cached = skip_video_load(ui, size.y, true);
            let cull_unloaded = skip_video_load(ui, size.y, false);
            let (_, response) = ui.allocate_exact_size(size, egui::Sense::click());
            assert!(video_rect_visible(ui, response.rect));
            assert!(response.rect.bottom() > ui.clip_rect().bottom());
            assert!(!cull_cached, "cached playback must reach the real widget");
            assert!(
                !cull_unloaded,
                "a potentially visible video must be loadable"
            );
        });
    });
}

#[cfg(feature = "egui-video")]
fn video_rect_visible(ui: &Ui, rect: egui::Rect) -> bool {
    ui.is_visible() && ui.clip_rect().intersect(rect).is_positive()
}

#[cfg(all(test, feature = "egui-video"))]
#[test]
fn video_visibility_requires_positive_overlap_with_ui_clip() {
    egui::__run_test_ui(|ui| {
        use egui::{pos2, Rect};

        ui.set_clip_rect(Rect::from_min_max(pos2(50.0, 50.0), pos2(150.0, 150.0)));
        assert!(video_rect_visible(
            ui,
            Rect::from_min_max(pos2(25.0, 25.0), pos2(75.0, 75.0))
        ));
        assert!(!video_rect_visible(
            ui,
            Rect::from_min_max(pos2(25.0, 25.0), pos2(50.0, 50.0))
        ));
        assert!(!video_rect_visible(
            ui,
            Rect::from_min_max(pos2(0.0, 60.0), pos2(30.0, 100.0))
        ));
        ui.scope_builder(egui::UiBuilder::new().invisible(), |ui| {
            assert!(!video_rect_visible(ui, ui.clip_rect()));
        });
    });
}

fn media_size_limit(show_full_width: bool, ui: &Ui) -> Vec2 {
    if show_full_width {
        Vec2::new(
            ui.available_width() * 0.9,
            ui.ctx().screen_rect().height() * 0.9,
        )
    } else {
        Vec2::new(
            ui.available_width() / 2.0,
            ui.ctx().screen_rect().height() / 3.0,
        )
    }
}

fn media_scale(show_full_width: bool, ui: &Ui, media_size: Vec2) -> Vec2 {
    let aspect = media_size.x / media_size.y;
    let ui_max = media_size_limit(show_full_width, ui);

    // determine maximum x and y sizes
    let max_x = if ui_max.x > media_size.x {
        media_size.x
    } else {
        ui_max.x
    };
    let max_y = if ui_max.y > media_size.y {
        media_size.y
    } else {
        ui_max.y
    };

    // now determine if we are constrained by x or by y and
    // calculate the resulting size
    let mut size = Vec2::new(0.0, 0.0);
    size.x = if max_x > max_y * aspect {
        max_y * aspect
    } else {
        max_x
    };
    size.y = if max_y > max_x / aspect {
        max_x / aspect
    } else {
        max_y
    };
    size
}

fn add_media_menu(app: &mut GossipUi, ui: &mut Ui, url: Url, response: &Response, is_image: bool) {
    // image button menu to the right of the image
    static BTN_SIZE: Vec2 = Vec2 { x: 20.0, y: 20.0 };
    static TXT_SIZE: f32 = 9.0;
    static SPACE: f32 = 10.0;
    let extend_area = egui::Rect {
        min: response.rect.right_top(),
        max: response.rect.right_bottom() + egui::Vec2::new(BTN_SIZE.x, 0.0),
    };
    let extend_area = extend_area.expand(SPACE * 2.0);
    if let Some(pointer_pos) = ui.ctx().pointer_latest_pos() {
        if extend_area.contains(pointer_pos) && ui.is_enabled() {
            ui.add_space(SPACE);
            ui.vertical(|ui| {
                ui.add_space(SPACE);
                if ui
                    .add_sized(
                        BTN_SIZE,
                        egui::Button::new(RichText::new("\u{274C}").size(TXT_SIZE)),
                    )
                    .on_hover_text("Hide (return to a link)")
                    .clicked()
                {
                    app.media_hide_list.insert(url.clone());
                    app.media_show_list.remove(&url);
                    #[cfg(feature = "egui-video")]
                    app.suppress_video_for_pass(&url);
                    ui.ctx().request_repaint();
                }
                ui.add_space(SPACE);
                if ui
                    .add_sized(
                        BTN_SIZE,
                        egui::Button::new(RichText::new("\u{1F310}").size(TXT_SIZE)),
                    )
                    .on_hover_text("View in Browser")
                    .clicked()
                {
                    let modifiers = ui.ctx().input(|i| i.modifiers);
                    ui.ctx().output_mut(|o| {
                        o.commands
                            .push(egui::OutputCommand::OpenUrl(egui::output::OpenUrl {
                                url: url.to_string(),
                                new_tab: modifiers.any(),
                            }));
                    });
                }
                ui.add_space(SPACE);
                if ui
                    .add_sized(
                        BTN_SIZE,
                        egui::Button::new(RichText::new("\u{1F4CB}").size(TXT_SIZE)),
                    )
                    .on_hover_text("Copy URL")
                    .clicked()
                {
                    ui.output_mut(|o| {
                        o.commands
                            .push(egui::OutputCommand::CopyText(url.to_string()))
                    });
                }

                if is_image {
                    ui.add_space(SPACE);
                    if ui
                        .add_sized(
                            BTN_SIZE,
                            egui::Button::new(RichText::new("\u{1F4CB}").size(TXT_SIZE)),
                        )
                        .on_hover_text("Copy Image")
                        .clicked()
                    {
                        let _ = GLOBALS
                            .to_overlord
                            .send(ToOverlordMessage::LoadImageToCopy(url));
                    }
                } else {
                    ui.add_space(SPACE);
                    let expanded = app.media_full_width_list.contains(&url);
                    let (icon, label) = if expanded {
                        ("−", "Collapse video")
                    } else {
                        ("+", "Expand video")
                    };
                    if ui
                        .add_sized(
                            BTN_SIZE,
                            egui::Button::new(RichText::new(icon).size(TXT_SIZE)),
                        )
                        .on_hover_text(label)
                        .clicked()
                    {
                        if expanded {
                            app.media_full_width_list.remove(&url);
                            #[cfg(feature = "egui-video")]
                            app.suppress_video_for_pass(&url);
                            ui.ctx().request_repaint();
                        } else {
                            app.media_full_width_list.insert(url);
                        }
                    }
                }
            });
        }
    }
}

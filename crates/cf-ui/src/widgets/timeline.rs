//! Timeline surface: ruler, tracks, clips and the playhead.
//!
//! The widget owns no state. It takes the project's tracks plus a
//! `TimelineView`, draws them, and reports what the user did as a
//! `TimelineAction`. The app layer decides what those actions mean.

use crate::i18n::tr;
use crate::theme::{Metrics, Palette};
use crate::widgets::snap::{self, SnapKind, SnapResult};
use crate::widgets::timeline_view::{format_tick, visible_ticks, TimelineView, TRACK_HEAD_WIDTH};
use cf_core::domain::{format_chapter_timestamp, ChapterId, ClipRef, TrackKind};
use cf_core::shortcuts::ShortcutAction;
use cf_core::time::Time;
use cf_core::ClipId;
use egui::{pos2, vec2, Align2, FontId, Rect, Response, Sense, Stroke, StrokeKind, Ui};
use std::collections::BTreeSet;

const RULER_HEIGHT: f32 = 26.0;
const TRACK_GAP: f32 = 6.0;
const CLIP_RADIUS: u8 = 5;
/// Horizontal text inset reserved on every clip so selecting a clip and
/// revealing its trim handles never shifts or re-truncates the label.
const CLIP_TEXT_INSET: f32 = 12.0;

/// Which part of a clip a drag grabbed.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DragEdge {
    /// Drag the body: move the clip.
    Body,
    /// Drag the left handle: change the in-point.
    Start,
    /// Drag the right handle: change the out-point.
    End,
}

/// What the user did on the timeline this frame.
#[derive(Clone, Debug, PartialEq)]
pub enum TimelineAction {
    ToggleSnapping,
    ToggleClip(ClipId),
    SelectRange(ClipId),
    MarqueeStarted(Marquee),
    MarqueeSelection(BTreeSet<ClipId>, bool),
    MarqueeCancelled,
    CloseGap(Time),
    CloseAllGaps,
    Ungroup(cf_core::ClipId),
    CoverFrame,
    CoverFile,
    CoverRemove,
    /// Move the playhead to this position.
    Seek {
        time: Time,
        precise: bool,
    },
    /// Select (or clear, with `None`) a clip.
    Select(Option<cf_core::ClipId>),
    /// Scroll horizontally by a pixel delta.
    Scroll {
        dx_pixels: f32,
    },
    /// Zoom by a multiplicative factor around a pixel position in the track area.
    Zoom {
        anchor_x: f32,
        factor: f32,
    },
    SetPreviewQuality(cf_core::PreviewQuality),
    /// Zoom to fit the whole project.
    Fit,
    /// A drag gesture started on a clip. `edge` distinguishes trimming from
    /// moving. The app records the pre-drag state so the commit is one undo step.
    DragStarted {
        clip: cf_core::ClipId,
        edge: DragEdge,
        grab_offset: Time,
        press: egui::Pos2,
    },
    /// The pointer moved during a drag. `at` is where the clipboard goes:
    /// body drags report the clip's start, trims report the moving edge.
    DragMoved {
        at: Time,
        snap: SnapResult,
    },
    /// The pointer was released; the app commits the edit.
    DragFinished,
    /// The drag was cancelled (Escape).
    DragCancelled,
    CopyClip,
    PasteClip,
    DuplicateClip,
    SplitAt(cf_core::ClipId, Time),
    /// Split the selected clip at the playhead.
    Split,
    /// Delete the selected clip.
    Delete,
    /// Merge the selected clip with its neighbour.
    Merge,
    /// Undo / redo, mirrored here so the timeline owns its own edit controls.
    Undo,
    Redo,
    /// Add a chapter marker at the current playhead.
    AddChapter,
    /// Add a chapter marker at a specific timeline position.
    AddChapterAt(Time),
    /// Jump playhead to an existing chapter marker.
    JumpChapter(ChapterId),
    /// Rename an existing chapter marker.
    RenameChapter {
        id: ChapterId,
        title: String,
    },
    /// Delete a chapter marker.
    DeleteChapter(ChapterId),
    /// Remove every chapter marker.
    ClearChapters,
    /// Generate chapter markers from video clip start edges.
    ChaptersFromClips,
    /// Copy plain-text chapter timestamp list to the clipboard.
    CopyChaptersText,
    /// Start dragging a chapter marker along the ruler.
    ChapterDragStarted {
        id: ChapterId,
    },
    /// Pointer moved while dragging a chapter marker.
    ChapterDragMoved {
        at: Time,
        snap: SnapResult,
    },
    /// Commit chapter drag.
    ChapterDragFinished,
    /// Cancel chapter drag (Escape).
    ChapterDragCancelled,
}

/// Inputs the timeline needs from the app.
pub struct TimelineInput<'a> {
    pub cover: Option<&'a egui::TextureHandle>,
    pub cover_busy: bool,
    pub has_cover: bool,
    pub view: &'a TimelineView,
    pub project: &'a cf_core::Project,
    pub playhead: Time,
    pub can_paste: bool,
    pub selected: &'a BTreeSet<ClipId>,
    pub anchor: Option<ClipId>,
    pub marquee: Option<&'a Marquee>,
    pub content_end: Time,
    pub preview_quality: cf_core::PreviewQuality,
    pub title: &'a str,
    pub empty_hint: &'a str,
    /// In-flight drag, owned by the app so a drag survives frames.
    pub drag: Option<&'a DragState>,
    /// In-flight chapter marker drag, owned by the app.
    pub chapter_drag: Option<&'a ChapterDragState>,
    /// Active inline chapter title draft `(chapter_id, buffer)`.
    pub chapter_edit: &'a mut Option<(ChapterId, String)>,
    /// True while a ruler scrub is in progress (owned by the app so it
    /// survives the pointer leaving the widget).
    pub scrubbing: bool,
    pub snapping: bool,
    pub shortcuts: &'a cf_core::shortcuts::ShortcutMap,
    /// Which edit buttons are enabled.
    pub edit: crate::widgets::transport::EditAvailability,
    pub icons: Option<&'a crate::icons::IconSet>,
}

impl TimelineInput<'_> {
    fn hint(&self, label: String, action: cf_core::shortcuts::ShortcutAction) -> String {
        format!("{label} ({})", self.shortcuts.binding(action))
    }
}

/// A drag in progress. The app holds this between frames; nothing is written
/// to the project until the pointer is released.
#[derive(Clone, Debug, PartialEq)]
pub struct Marquee {
    pub start: egui::Pos2,
    pub original: BTreeSet<ClipId>,
    pub anchor: Option<ClipId>,
    pub additive: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DragState {
    pub press: egui::Pos2,
    pub moved: bool,
    pub moving: BTreeSet<ClipId>,
    pub origin: Time,
    pub span: Time,
    pub clip: cf_core::ClipId,
    pub edge: DragEdge,
    /// Distance from the grabbed point to the clip's edge, so the clip does not
    /// jump on the first frame of the drag.
    pub grab_offset: Time,
    /// Previewed position, drawn instead of the committed one.
    pub preview_at: Time,
    pub snap: Option<SnapResult>,
}

/// A chapter marker drag in progress.
#[derive(Clone, Debug, PartialEq)]
pub struct ChapterDragState {
    pub id: ChapterId,
    pub preview_at: Time,
    pub snap: Option<SnapResult>,
}

/// Draws the timeline and returns everything the user did.
///
/// Also returns the width of the track area it actually drew, because the app
/// layer needs that number for zoom anchoring and scrolling.
pub fn timeline(
    ui: &mut Ui,
    p: &Palette,
    input: &mut TimelineInput<'_>,
) -> (Vec<TimelineAction>, f32) {
    let mut actions = Vec::new();
    let popup_was_open = egui::Popup::is_any_open(ui.ctx());
    ui.spacing_mut().item_spacing.y = 0.0;

    header(ui, p, input, &mut actions);

    let avail = ui.available_rect_before_wrap();
    // Claim the full remaining height so `Panel::bottom` paints `bg_panel`
    // seamlessly down to the status bar (no bottom black gap while dragging)
    // and keeps the user's resized height instead of shrinking back to `min_size`.
    ui.allocate_rect(avail, Sense::hover());

    let rect = Rect::from_min_max(
        pos2(avail.left() + 12.0, avail.top()),
        pos2(
            (avail.right() - 12.0).max(avail.left() + 13.0),
            (avail.bottom() - 18.0).max(avail.top() + 40.0),
        ),
    );
    let response = ui.interact(
        rect,
        ui.scope_id().with("timeline_body"),
        Sense::click_and_drag(),
    );

    let painter = ui.painter().clone();
    let body_left = rect.left() + TRACK_HEAD_WIDTH;
    let body_right = rect.right();
    let body_width = (body_right - body_left).max(1.0);

    // A local copy so drawing uses the same width the pointer math assumes.
    let mut view = *input.view;
    view.width = body_width;

    painter.rect(
        rect,
        Metrics::RADIUS_MD_C,
        p.bg_sunken,
        Stroke::new(1.0, p.divider),
        StrokeKind::Inside,
    );

    let ruler = Rect::from_min_max(
        pos2(body_left, rect.top()),
        pos2(body_right, rect.top() + RULER_HEIGHT),
    );

    draw_track_heads(p, &painter, rect, body_left);
    draw_ruler(p, &painter, ruler, &view);
    draw_tracks(p, &painter, rect, ruler, &view, input, &mut actions);
    let chapter_hit = draw_and_interact_chapters(ui, p, ruler, &view, input, &mut actions);
    draw_playhead(p, &painter, rect, ruler, &view, input.playhead);
    draw_empty_hint(p, &painter, rect, body_left, input);
    draw_snap_guide(
        p,
        &painter,
        rect,
        ruler,
        &view,
        input.drag,
        input.chapter_drag,
    );
    draw_seams(p, &painter, rect, ruler, &view, input.project);

    if !input.project.sources.is_empty() {
        let cell = Rect::from_min_max(rect.min, pos2(body_left, ruler.bottom())).shrink(2.0);
        let hit = ui
            .interact(cell, ui.scope_id().with("cover"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        painter.rect_filled(
            cell,
            Metrics::RADIUS_XS_C,
            if hit.hovered() {
                p.bg_hover
            } else {
                p.accent_soft
            },
        );
        if let Some(tex) = input.cover {
            let size = tex.size_vec2();
            let scale = (cell.width() / size.x).min(cell.height() / size.y);
            painter.image(
                tex.id(),
                Rect::from_center_size(cell.center(), size * scale),
                Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                egui::Color32::WHITE,
            );
        } else {
            let label = if input.cover_busy {
                "…".to_owned()
            } else if input.has_cover {
                tr("cover.edit")
            } else {
                tr("cover.title")
            };
            painter.text(
                cell.center(),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(11.5),
                p.accent,
            );
        }
        egui::Popup::menu(&hit).show(|ui| {
            if let Some(tex) = input.cover {
                ui.add(egui::Image::new(tex).max_size(vec2(260., 160.)));
                ui.separator();
            }
            if ui.button(tr("cover.frame")).clicked() {
                actions.push(TimelineAction::CoverFrame);
                ui.close();
            }
            if ui.button(tr("cover.file")).clicked() {
                actions.push(TimelineAction::CoverFile);
                ui.close();
            }
            if input.has_cover && ui.button(tr("cover.remove")).clicked() {
                actions.push(TimelineAction::CoverRemove);
                ui.close();
            }
        });
    }
    let busy = input.marquee.is_some()
        || input.scrubbing
        || input.drag.is_some()
        || input.chapter_drag.is_some();
    let blocked = popup_was_open || egui::Popup::is_any_open(ui.ctx());
    let bar = Rect::from_min_size(pos2(body_left, rect.bottom() + 3.), vec2(body_width, 13.));
    scrollbar(
        ui,
        p,
        bar,
        &view,
        input.content_end,
        !busy && !blocked && !ui.input(|i| i.pointer.middle_down()),
        &mut actions,
    );
    if !busy && !blocked && response.dragged_by(egui::PointerButton::Middle) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        actions.push(TimelineAction::Scroll {
            dx_pixels: -response.drag_delta().x,
        });
        return (actions, view.width);
    }
    if (input.scrubbing || input.drag.is_some_and(|d| d.moved))
        && ui.input(|i| i.pointer.primary_down())
    {
        if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
            let dx =
                edge_speed(pos.x - body_left, body_width) * ui.input(|i| i.stable_dt.min(0.05));
            let can_scroll = if dx > 0. {
                input.drag.is_some_and(|drag| drag.edge == DragEdge::Body)
                    || view.scroll < view.max_scroll(input.content_end)
            } else {
                dx < 0. && view.scroll > Time::ZERO
            };
            if can_scroll {
                actions.push(TimelineAction::Scroll { dx_pixels: dx });
                ui.ctx().request_repaint();
            }
        }
    }
    if let Some(marquee) = input.marquee {
        let (pos, released, escape) = ui.input(|i| {
            (
                i.pointer.latest_pos(),
                !i.pointer.primary_down(),
                i.key_pressed(egui::Key::Escape),
            )
        });
        if escape || response.double_clicked() {
            actions.push(TimelineAction::MarqueeCancelled);
            if !escape {
                actions.push(TimelineAction::Fit);
            }
        } else {
            let pos = pos.unwrap_or(marquee.start);
            let mut selected = BTreeSet::new();
            if pos.distance(marquee.start) > 2. {
                if marquee.additive {
                    selected.clone_from(&marquee.original);
                }
                let area = Rect::from_two_pos(marquee.start, pos)
                    .intersect(Rect::from_min_max(ruler.left_bottom(), rect.max));
                painter.rect(
                    area,
                    2.,
                    p.accent_soft,
                    Stroke::new(1., p.accent),
                    StrokeKind::Inside,
                );
                for (index, track) in input.project.tracks.iter().enumerate() {
                    let (_, body) = track_row(rect, ruler, index, input.project.tracks.len());
                    if !body.intersects(area) {
                        continue;
                    }
                    let from = view.x_to_time(area.left() - body_left);
                    let to = view.x_to_time(area.right() - body_left);
                    selected.extend(
                        track
                            .clips
                            .iter()
                            .filter(|c| c.timeline_start < to && c.timeline_end() > from)
                            .map(|c| c.id),
                    );
                }
            }
            actions.push(TimelineAction::MarqueeSelection(selected, released));
        }
        return (actions, view.width);
    }
    handle_pointer(
        ui,
        &response,
        rect,
        ruler,
        &view,
        input,
        chapter_hit,
        popup_was_open,
        &mut actions,
    );
    if !busy && !ui.input(|i| i.pointer.middle_down()) {
        handle_timeline_context_menu(ui, &response, ruler, &view, input, &mut actions);
        handle_wheel(ui, &response, &view, &mut actions);
    }

    (actions, view.width)
}

fn edge_speed(x: f32, width: f32) -> f32 {
    let zone = 32_f32.min(width * 0.5);
    let depth = (1. - x.min(width - x) / zone).clamp(0., 1.);
    depth * depth * 900. * (x - width * 0.5).signum()
}

fn scrollbar(
    ui: &mut Ui,
    p: &Palette,
    bar: Rect,
    view: &TimelineView,
    end: Time,
    enabled: bool,
    actions: &mut Vec<TimelineAction>,
) {
    let max = view.max_scroll(end).as_secs_f64() as f32;
    let visible = view.visible_duration().as_secs_f64() as f32;
    let width = (bar.width() * visible / (visible + max))
        .max(24.)
        .min(bar.width());
    let travel = bar.width() - width;
    let active = enabled && max > 0. && travel > 0.;
    let left = bar.left()
        + travel * (view.scroll.as_secs_f64() as f32 / max.max(f32::EPSILON)).clamp(0., 1.);
    let thumb = Rect::from_min_size(pos2(left, bar.top()), vec2(width, bar.height()));
    let id = ui.scope_id().with("timeline_scroll");
    let response = ui.interact(
        bar,
        id,
        if active {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        },
    );
    let hot = active && (response.hovered() || response.dragged());
    ui.painter()
        .rect_filled(bar.shrink2(vec2(0., 3.)), 4., p.bg_sunken);
    ui.painter().rect_filled(
        thumb.shrink2(vec2(0., 3.)),
        4.,
        if hot {
            p.text_secondary
        } else {
            p.border_strong
        },
    );
    if active && response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down()) {
        if let Some(pos) = response.interact_pointer_pos() {
            let offset = ui.data_mut(|d| {
                if d.get_temp::<f32>(id).is_none() {
                    d.insert_temp(
                        id,
                        if thumb.contains(pos) {
                            pos.x - left
                        } else {
                            width * 0.5
                        },
                    );
                }
                d.get_temp::<f32>(id).unwrap_or_default()
            });
            let target = ((pos.x - bar.left() - offset) / travel).clamp(0., 1.) * max;
            actions.push(TimelineAction::Scroll {
                dx_pixels: (target - view.scroll.as_secs_f64() as f32) * view.px_per_sec,
            });
            ui.ctx().request_repaint();
        }
    } else {
        ui.data_mut(|d| d.remove::<f32>(id));
    }
}

fn header(
    ui: &mut Ui,
    p: &Palette,
    input: &mut TimelineInput<'_>,
    actions: &mut Vec<TimelineAction>,
) {
    let magnet_id = ui.scope_id().with("timeline_magnet");
    // Exact same height as the transport bar above it, with left and right
    // clusters both locked to `bar_rect.center().y` so every label and icon
    // shares one horizontal centerline.
    let (bar_rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), Metrics::TRANSPORT_HEIGHT),
        Sense::hover(),
    );
    let inner = Rect::from_min_max(
        pos2(bar_rect.left() + 16.0, bar_rect.top()),
        pos2(bar_rect.right() - 16.0, bar_rect.bottom()),
    );

    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(
                egui::RichText::new(input.title)
                    .size(12.5)
                    .strong()
                    .color(p.text_primary),
            );

            crate::widgets::controls::toolbar_divider(ui, p, 20.0);

            // History tools (Undo / Redo) — clean borderless cluster.
            if edit_button(
                ui,
                p,
                input.icons,
                crate::icons::Icon::Undo,
                &input.hint(tr("toolbar.undo"), ShortcutAction::Undo),
                input.edit.can_undo,
                false,
            )
            .clicked()
            {
                actions.push(TimelineAction::Undo);
            }
            if edit_button(
                ui,
                p,
                input.icons,
                crate::icons::Icon::Redo,
                &input.hint(tr("toolbar.redo"), ShortcutAction::Redo),
                input.edit.can_redo,
                false,
            )
            .clicked()
            {
                actions.push(TimelineAction::Redo);
            }

            crate::widgets::controls::toolbar_divider(ui, p, 20.0);

            // Clip edit tools (Split / Merge / Duplicate / Delete)
            if edit_button(
                ui,
                p,
                input.icons,
                crate::icons::Icon::Split,
                &input.hint(tr("edit.split_hint"), ShortcutAction::Split),
                input.edit.has_selection,
                false,
            )
            .clicked()
            {
                actions.push(TimelineAction::Split);
            }
            if edit_button(
                ui,
                p,
                input.icons,
                crate::icons::Icon::Merge,
                &input.hint(tr("edit.merge_hint"), ShortcutAction::Merge),
                input.edit.has_selection,
                false,
            )
            .clicked()
            {
                actions.push(TimelineAction::Merge);
            }
            if edit_button(
                ui,
                p,
                input.icons,
                crate::icons::Icon::Duplicate,
                &input.hint(tr("edit.duplicate_hint"), ShortcutAction::DuplicateClip),
                input.edit.has_selection,
                false,
            )
            .clicked()
            {
                actions.push(TimelineAction::DuplicateClip);
            }
            if edit_button(
                ui,
                p,
                input.icons,
                crate::icons::Icon::Trash,
                &input.hint(tr("toolbar.delete"), ShortcutAction::Delete),
                input.edit.has_selection,
                true,
            )
            .clicked()
            {
                actions.push(TimelineAction::Delete);
            }
            let (rect, toggle) = ui.allocate_exact_size(vec2(28.0, 26.0), Sense::click());
            // Keep a stable lookup for the centered rect without a second click target.
            ui.interact(rect, magnet_id, Sense::hover());
            let toggle = toggle
                .on_hover_text(if input.snapping {
                    tr("edit.snap_on")
                } else {
                    tr("edit.snap_off")
                })
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let hovered = toggle.hovered();
            edit_button_background(ui, p, rect, hovered, toggle.is_pointer_button_down_on());
            if let Some(icons) = input.icons {
                let color = match (input.snapping, hovered) {
                    (true, true) => p.accent_hover,
                    (true, false) => p.accent,
                    (false, true) => p.text_primary,
                    (false, false) => p.text_secondary,
                };
                crate::icons::paint_centered(
                    ui.painter(),
                    icons,
                    crate::icons::Icon::Magnet,
                    rect,
                    15.5,
                    color,
                );
            }
            if toggle.clicked() {
                actions.push(TimelineAction::ToggleSnapping);
            }
        },
    );

    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
        |ui| {
            // Compact unified zoom pill matching the toolbar segmented track.
            tool_group_frame(p).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if header_text_button(
                        ui,
                        p,
                        &crate::i18n::tr("timeline.fit"),
                        &input.hint(tr("timeline.fit_hint"), ShortcutAction::FitTimeline),
                        false,
                    )
                    .clicked()
                    {
                        actions.push(TimelineAction::Fit);
                    }
                    if header_text_button(ui, p, "+", &crate::i18n::tr("timeline.zoom_in"), true)
                        .clicked()
                    {
                        actions.push(TimelineAction::Zoom {
                            anchor_x: input.view.width * 0.5,
                            factor: 1.5,
                        });
                    }
                    if header_text_button(ui, p, "−", &crate::i18n::tr("timeline.zoom_out"), true)
                        .clicked()
                    {
                        actions.push(TimelineAction::Zoom {
                            anchor_x: input.view.width * 0.5,
                            factor: 1.0 / 1.5,
                        });
                    }
                });
            });

            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(crate::i18n::tr("timeline.zoom"))
                    .size(11.5)
                    .color(p.text_muted),
            );

            // Chapter pill sits right beside the zoom group and only appears
            // once the project actually has chapters (imported or user-added).
            if !input.project.chapters.is_empty() {
                crate::widgets::controls::toolbar_divider(ui, p, 20.0);
                let has_media = !input.project.sources.is_empty();
                let list_label =
                    format!("{} ({})", tr("chapter.title"), input.project.chapters.len());
                let mut list_btn = None;
                tool_group_frame(p).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        // Parent layout is right-to-left, so list_btn first
                        // places `+` on the left and `Chapters (N)` on the right.
                        let btn = header_text_button_enabled(
                            ui,
                            p,
                            &list_label,
                            &tr("chapter.list_hint"),
                            false,
                            true,
                        );
                        list_btn = Some(btn);
                        if header_text_button_enabled(
                            ui,
                            p,
                            "+",
                            &input.hint(tr("chapter.add_hint"), ShortcutAction::AddChapter),
                            true,
                            has_media,
                        )
                        .clicked()
                        {
                            actions.push(TimelineAction::AddChapter);
                        }
                    });
                });
                if let Some(btn) = list_btn {
                    egui::Popup::menu(&btn)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| {
                            chapters_popover(ui, p, input, actions);
                        });
                }
            }

            crate::widgets::controls::toolbar_divider(ui, p, 20.0);
            let options = cf_core::PreviewQuality::ALL.map(|q| (q, q.label()));
            let mut quality = input.preview_quality;
            if crate::widgets::controls::segmented_compact(ui, p, &mut quality, &options) {
                actions.push(TimelineAction::SetPreviewQuality(quality));
            }
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(crate::i18n::tr("quality.label"))
                    .size(11.5)
                    .color(p.text_muted),
            );
        },
    );
}

fn tool_group_frame(p: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(p.bg_sunken)
        .stroke(Stroke::new(1.0, p.divider))
        .corner_radius(Metrics::RADIUS_SM_C)
        .inner_margin(egui::Margin::symmetric(3, 2))
}

fn header_text_button(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    tooltip: &str,
    square: bool,
) -> Response {
    header_text_button_enabled(ui, p, label, tooltip, square, true)
}

fn header_text_button_enabled(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    tooltip: &str,
    square: bool,
    enabled: bool,
) -> Response {
    let font = FontId::proportional(if square { 13.5 } else { 11.5 });
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), p.text_secondary);
    let width = if square {
        24.0
    } else {
        (galley.size().x + 14.0).max(36.0)
    };
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 22.0), sense);
    let response = response.on_hover_text(tooltip);
    let hovered = enabled && response.hovered();
    let pressed = enabled && response.is_pointer_button_down_on();
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if hovered || pressed {
        let fill = if pressed { p.accent_soft } else { p.bg_hover };
        ui.painter().rect_filled(rect, Metrics::RADIUS_XS_C, fill);
    }
    let color = if !enabled {
        p.text_muted.gamma_multiply(0.6)
    } else if pressed {
        p.accent
    } else if hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    ui.painter()
        .text(rect.center(), Align2::CENTER_CENTER, label, font, color);
    response
}

fn chapters_popover(
    ui: &mut Ui,
    p: &Palette,
    input: &mut TimelineInput<'_>,
    actions: &mut Vec<TimelineAction>,
) {
    ui.set_min_width(336.0);
    ui.set_max_width(360.0);
    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);

    let has_clips = input
        .project
        .video_track()
        .is_some_and(|t| !t.clips.is_empty());
    let chapters = &input.project.chapters;

    // Action row at top of popover.
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if ui
            .add_enabled(
                has_clips,
                egui::Button::new(format!("+ {}", tr("chapter.add"))),
            )
            .on_hover_text(input.hint(tr("chapter.add_hint"), ShortcutAction::AddChapter))
            .clicked()
        {
            actions.push(TimelineAction::AddChapter);
        }
        if has_clips
            && ui
                .button(tr("chapter.from_clips"))
                .on_hover_text(tr("chapter.from_clips_hint"))
                .clicked()
        {
            actions.push(TimelineAction::ChaptersFromClips);
        }
        if !chapters.is_empty()
            && ui
                .button(tr("chapter.copy_text"))
                .on_hover_text(tr("chapter.copy_text_hint"))
                .clicked()
        {
            actions.push(TimelineAction::CopyChaptersText);
        }
    });

    ui.separator();

    if chapters.is_empty() {
        ui.add(
            egui::Label::new(
                egui::RichText::new(tr("chapter.empty"))
                    .size(11.5)
                    .color(p.text_muted),
            )
            .wrap(),
        );
        return;
    }

    let include_hours = chapters
        .iter()
        .any(|c| c.time.micros() >= 3_600_i64 * 1_000_000);

    egui::ScrollArea::vertical()
        .id_salt("clipforge_chapters_list")
        .max_height(240.0)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for ch in chapters {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let ts = format_chapter_timestamp(ch.time, include_hours);
                    let ts_btn = ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new(ts)
                                    .monospace()
                                    .size(11.5)
                                    .color(p.chapter),
                            )
                            .fill(p.bg_sunken)
                            .stroke(Stroke::new(1.0, p.divider)),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if ts_btn.clicked() {
                        actions.push(TimelineAction::JumpChapter(ch.id));
                    }

                    let editing_this = input
                        .chapter_edit
                        .as_ref()
                        .is_some_and(|(id, _)| *id == ch.id);
                    let mut buf = if editing_this {
                        input
                            .chapter_edit
                            .as_ref()
                            .map(|(_, s)| s.clone())
                            .unwrap_or_else(|| ch.title.clone())
                    } else {
                        ch.title.clone()
                    };

                    // Reserve room for the delete button AND the vertical
                    // scrollbar so the delete button is never covered.
                    let edit_w = (ui.available_width() - 48.0).max(110.0);
                    let resp = ui.add_sized(
                        [edit_w, Metrics::CONTROL_HEIGHT],
                        egui::TextEdit::singleline(&mut buf)
                            .align(Align2::LEFT_CENTER)
                            .font(FontId::proportional(12.5))
                            .margin(egui::Margin::symmetric(8, 5))
                            .hint_text(tr("chapter.rename_placeholder")),
                    );

                    if resp.gained_focus() || (resp.has_focus() && resp.changed()) {
                        *input.chapter_edit = Some((ch.id, buf.clone()));
                    } else if editing_this && resp.has_focus() {
                        if let Some((_, draft)) = input.chapter_edit.as_mut() {
                            *draft = buf.clone();
                        }
                    }

                    let enter = resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let esc = resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape));
                    if esc {
                        *input.chapter_edit = None;
                        resp.surrender_focus();
                    } else if editing_this && (resp.lost_focus() || enter) {
                        if let Some((_, draft)) = input.chapter_edit.take() {
                            let trimmed = draft.trim().to_owned();
                            if !trimmed.is_empty() && trimmed != ch.title {
                                actions.push(TimelineAction::RenameChapter {
                                    id: ch.id,
                                    title: trimmed,
                                });
                            }
                        }
                        if enter {
                            resp.surrender_focus();
                        }
                    }

                    let (del_rect, del_resp) =
                        ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                    let del = del_resp
                        .on_hover_text(tr("chapter.delete"))
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if del.hovered() {
                        ui.painter()
                            .rect_filled(del_rect, Metrics::RADIUS_XS_C, p.bg_hover);
                    }
                    ui.painter().text(
                        del_rect.center(),
                        Align2::CENTER_CENTER,
                        "×",
                        FontId::proportional(14.0),
                        if del.hovered() { p.error } else { p.text_muted },
                    );
                    if del.clicked() {
                        if editing_this {
                            *input.chapter_edit = None;
                        }
                        actions.push(TimelineAction::DeleteChapter(ch.id));
                    }
                    ui.add_space(12.0);
                });
            }
        });

    if chapters.len() >= 2 {
        ui.separator();
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new(tr("chapter.clear"))
                            .size(11.5)
                            .color(p.error),
                    )
                    .frame(false),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                *input.chapter_edit = None;
                actions.push(TimelineAction::ClearChapters);
            }
        });
    }
}

fn edit_button_background(ui: &Ui, p: &Palette, rect: Rect, hovered: bool, pressed: bool) {
    if hovered || pressed {
        let fill = if pressed { p.accent_soft } else { p.bg_hover };
        ui.painter().rect_filled(rect, Metrics::RADIUS_SM_C, fill);
    }
}

/// Toolbar-style icon button: icon when available, first label char otherwise.
///
/// The tooltip always carries the full label so the control is never
/// icon-only for meaning.
fn edit_button(
    ui: &mut Ui,
    p: &Palette,
    icons: Option<&crate::icons::IconSet>,
    icon: crate::icons::Icon,
    label: &str,
    enabled: bool,
    destructive: bool,
) -> Response {
    let size = vec2(28.0, 26.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let response = response.on_hover_text(label);

    let hovered = enabled && response.hovered();
    let pressed = enabled && response.is_pointer_button_down_on();

    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    edit_button_background(ui, p, rect, hovered, pressed);

    let color = if !enabled {
        p.text_muted.gamma_multiply(0.6)
    } else if destructive && (hovered || pressed) {
        p.error
    } else if pressed {
        p.accent
    } else if hovered {
        p.text_primary
    } else {
        p.text_secondary
    };

    let painted = icons
        .map(|set| crate::icons::paint_centered(ui.painter(), set, icon, rect, 15.5, color))
        .unwrap_or(false);

    if !painted {
        let glyph: String = label.chars().take(1).collect();
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            glyph,
            FontId::proportional(13.0),
            color,
        );
    }

    response
}

fn draw_track_heads(p: &Palette, painter: &egui::Painter, rect: Rect, body_left: f32) {
    let head = Rect::from_min_max(
        pos2(rect.left() + 1.0, rect.top() + 1.0),
        pos2(body_left, rect.bottom() - 1.0),
    );
    painter.rect_filled(
        head,
        egui::CornerRadius {
            nw: Metrics::RADIUS_MD.saturating_sub(1),
            sw: Metrics::RADIUS_MD.saturating_sub(1),
            ne: 0,
            se: 0,
        },
        p.bg_panel,
    );
    painter.line_segment(
        [
            pos2(body_left, rect.top() + 1.0),
            pos2(body_left, rect.bottom() - 1.0),
        ],
        Stroke::new(1.0, p.divider),
    );
    // Ruler bottom seam extends cleanly across the top-left corner cell.
    painter.line_segment(
        [
            pos2(rect.left() + 1.0, rect.top() + RULER_HEIGHT),
            pos2(body_left, rect.top() + RULER_HEIGHT),
        ],
        Stroke::new(1.0, p.divider),
    );
}

fn draw_ruler(p: &Palette, painter: &egui::Painter, ruler: Rect, view: &TimelineView) {
    let bg = Rect::from_min_max(
        pos2(ruler.left(), ruler.top() + 1.0),
        pos2(ruler.right() - 1.0, ruler.bottom()),
    );
    painter.rect_filled(
        bg,
        egui::CornerRadius {
            nw: 0,
            ne: Metrics::RADIUS_MD.saturating_sub(1),
            sw: 0,
            se: 0,
        },
        p.bg_panel,
    );
    painter.line_segment(
        [
            ruler.left_bottom(),
            pos2(ruler.right() - 1.0, ruler.bottom()),
        ],
        Stroke::new(1.0, p.divider),
    );

    let (major_step, _) = crate::widgets::timeline_view::tick_steps(view.px_per_sec);
    let clipped = painter.with_clip_rect(ruler);
    for tick in visible_ticks(view, 400) {
        let x = ruler.left() + tick.x;
        let height = if tick.major { 7.0 } else { 3.5 };
        clipped.line_segment(
            [pos2(x, ruler.bottom() - height), pos2(x, ruler.bottom())],
            Stroke::new(
                1.0,
                if tick.major {
                    p.border_strong
                } else {
                    p.border.gamma_multiply(0.8)
                },
            ),
        );
        if tick.major {
            let label_x = if tick.x < 2.0 { x + 8.0 } else { x + 4.0 };
            clipped.text(
                pos2(label_x, ruler.top() + 9.0),
                Align2::LEFT_CENTER,
                format_tick(tick.time, major_step),
                FontId::monospace(10.0),
                p.text_muted,
            );
        }
    }
}

/// Vertical layout of one track row.
fn track_row(rect: Rect, ruler: Rect, index: usize, count: usize) -> (Rect, Rect) {
    let top = ruler.bottom() + 4.0;
    let available = (rect.bottom() - 4.0 - top).max(40.0);
    let count = count.max(1) as f32;
    let track_height = ((available - TRACK_GAP * (count - 1.0)) / count).max(28.0);

    let y = top + index as f32 * (track_height + TRACK_GAP);
    let row = Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), track_height));
    let body = Rect::from_min_max(
        pos2(rect.left() + TRACK_HEAD_WIDTH, row.top()),
        pos2(rect.right(), row.bottom()),
    );
    (row, body)
}

fn draw_tracks(
    p: &Palette,
    painter: &egui::Painter,
    rect: Rect,
    ruler: Rect,
    view: &TimelineView,
    input: &TimelineInput<'_>,
    actions: &mut Vec<TimelineAction>,
) {
    let count = input.project.tracks.len();
    let _ = actions;
    for (index, track) in input.project.tracks.iter().enumerate() {
        let (row, body) = track_row(rect, ruler, index, count);
        if row.bottom() > rect.bottom() {
            break;
        }

        let head = Rect::from_min_max(row.min, pos2(rect.left() + TRACK_HEAD_WIDTH, row.bottom()));
        let tint = match track.kind {
            TrackKind::Video => p.accent,
            TrackKind::Audio => p.cyan,
        };
        let badge = Rect::from_center_size(head.center(), vec2(32.0, 20.0));
        painter.rect(
            badge,
            Metrics::RADIUS_XS_C,
            tint.gamma_multiply(0.15),
            Stroke::new(1.0, tint.gamma_multiply(0.32)),
            StrokeKind::Inside,
        );
        painter.text(
            badge.center(),
            Align2::CENTER_CENTER,
            track.label(),
            FontId::monospace(10.5),
            tint,
        );

        let lane_rect = Rect::from_min_max(
            pos2(body.left() + 1.0, body.top()),
            pos2(body.right() - 1.0, body.bottom()),
        );
        painter.rect(
            lane_rect,
            Metrics::RADIUS_XS_C,
            p.track_bg,
            Stroke::new(1.0, p.divider.gamma_multiply(0.7)),
            StrokeKind::Inside,
        );

        let clipped = painter.with_clip_rect(body);
        draw_grid(&clipped, p, body, view);

        // Paint moving clips last so a rightward reorder stays visible.
        let moving = |c: &&cf_core::Clip| input.drag.is_some_and(|d| d.moving.contains(&c.id));
        let stationary = track.clips.iter().filter(|c| !moving(c));
        let dragged = track.clips.iter().filter(moving);
        for clip in stationary.chain(dragged) {
            // While dragging, draw the clip at its previewed position instead
            // of its committed one.
            let preview = input
                .drag
                .filter(|d| d.moved && d.moving.contains(&clip.id))
                .map(|d| {
                    if d.edge == DragEdge::Body {
                        d.preview_at
                            .saturating_add(clip.timeline_start.saturating_sub(d.origin))
                    } else {
                        d.preview_at
                    }
                });

            draw_clip(
                &clipped,
                p,
                body,
                view,
                ClipRef { track, clip },
                input.selected.contains(&clip.id),
                track.kind,
                preview,
                input.drag.as_ref().map(|drag| drag.edge),
            );
        }
    }
}

fn draw_grid(painter: &egui::Painter, p: &Palette, body: Rect, view: &TimelineView) {
    // Major ticks only: subtle vertical rhythm without graph-paper noise.
    for tick in visible_ticks(view, 400).into_iter().filter(|t| t.major) {
        let x = body.left() + tick.x;
        painter.line_segment(
            [pos2(x, body.top()), pos2(x, body.bottom())],
            Stroke::new(1.0, p.divider.gamma_multiply(0.6)),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_clip(
    painter: &egui::Painter,
    p: &Palette,
    body: Rect,
    view: &TimelineView,
    entry: ClipRef<'_>,
    selected: bool,
    kind: TrackKind,
    preview_start: Option<Time>,
    drag_edge: Option<DragEdge>,
) {
    // A body drag moves both edges; an edge drag moves only that side.
    let (timeline_start, timeline_end) = match (preview_start, drag_edge) {
        (Some(at), Some(DragEdge::Body)) => {
            let duration = entry.clip.duration();
            (at, at.saturating_add(duration))
        }
        (Some(at), Some(DragEdge::Start)) => (at, entry.clip.timeline_end()),
        (Some(at), Some(DragEdge::End)) => (entry.clip.timeline_start, at),
        _ => (entry.clip.timeline_start, entry.clip.timeline_end()),
    };
    if timeline_end <= timeline_start {
        return;
    }

    let start_x = body.left() + view.time_to_x(timeline_start);
    let end_x = body.left() + view.time_to_x(timeline_end);
    if end_x <= body.left() || start_x >= body.right() {
        return;
    }

    // Clamp to the track body so a long clip does not paint past the edge.
    let left = start_x.max(body.left());
    let right = end_x.min(body.right());
    if right - left < 1.0 {
        return;
    }

    let clip_rect = Rect::from_min_max(
        pos2(left, body.top() + 3.0),
        pos2(right, body.bottom() - 3.0),
    );

    let fill = match kind {
        TrackKind::Video => p.clip_video,
        TrackKind::Audio => p.clip_audio,
    };
    let fill = if selected {
        fill.gamma_multiply(1.12)
    } else {
        fill
    };
    let top_accent = match (kind, selected) {
        (TrackKind::Video, true) => p.clip_selected,
        (TrackKind::Video, false) => p.accent.gamma_multiply(0.85),
        (TrackKind::Audio, true) => p.cyan,
        (TrackKind::Audio, false) => p.cyan.gamma_multiply(0.75),
    };
    let stroke = if selected {
        Stroke::new(1.5, p.clip_selected)
    } else {
        Stroke::new(1.0, p.border_strong.gamma_multiply(0.55))
    };

    painter.rect(clip_rect, CLIP_RADIUS, fill, stroke, StrokeKind::Inside);

    if entry.clip.group.is_some() {
        let y = clip_rect.bottom() - 4.;
        painter.line_segment([pos2(left, y), pos2(right, y)], Stroke::new(3., p.cyan));
    }

    // Refined top accent header bar (NLE clip signature).
    let header_bar = Rect::from_min_size(
        pos2(clip_rect.left() + 1.0, clip_rect.top() + 1.0),
        vec2((clip_rect.width() - 2.0).max(0.0), 3.0),
    );
    painter.rect_filled(
        header_bar,
        egui::CornerRadius {
            nw: CLIP_RADIUS.saturating_sub(1),
            ne: CLIP_RADIUS.saturating_sub(1),
            sw: 0,
            se: 0,
        },
        top_accent,
    );

    // Tactile trim handle grips on left and right edges when selected.
    if selected && clip_rect.width() > 36.0 {
        let grip_h = (clip_rect.height() * 0.34).clamp(10.0, 18.0);
        let grip_y = clip_rect.center().y - grip_h * 0.5 + 1.0;
        let grip_color = p.on_clip.gamma_multiply(0.65);
        for gx in [clip_rect.left() + 4.5, clip_rect.right() - 6.5] {
            painter.rect_filled(
                Rect::from_min_size(pos2(gx, grip_y), vec2(2.0, grip_h)),
                egui::CornerRadius::same(1),
                grip_color,
            );
        }
    }

    // Label, only when there is room for it. Always reserve `CLIP_TEXT_INSET`
    // on both edges so selecting a clip (and revealing its trim handles) never
    // shifts the text position or changes its truncation width.
    if clip_rect.width() > 42.0 {
        let text = painter.with_clip_rect(clip_rect.shrink(3.0));
        let text_left = clip_rect.left() + CLIP_TEXT_INSET;
        let show_dur = clip_rect.width() > 150.0;
        let dur_color = p.on_clip.gamma_multiply(0.6);
        let dur_galley = show_dur.then(|| {
            let dur_label = format_clip_duration(timeline_end.saturating_sub(timeline_start));
            text.layout_no_wrap(dur_label, FontId::monospace(10.0), dur_color)
        });
        let right_reserve = match &dur_galley {
            Some(galley) => CLIP_TEXT_INSET + galley.size().x + 8.0,
            None => CLIP_TEXT_INSET,
        };
        let name_budget = (clip_rect.right() - text_left - right_reserve).max(16.0);

        let mut job = egui::text::LayoutJob::single_section(
            entry.clip.name.clone(),
            egui::TextFormat {
                font_id: FontId::proportional(11.5),
                color: if kind == TrackKind::Video {
                    p.on_clip
                } else {
                    p.text_secondary
                },
                ..Default::default()
            },
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(name_budget);
        let galley = text.layout_job(job);
        text.galley(
            pos2(
                text_left,
                clip_rect.center().y - galley.size().y * 0.5 + 1.0,
            ),
            galley,
            egui::Color32::WHITE,
        );

        if let Some(dur_galley) = dur_galley {
            let dur_right = clip_rect.right() - CLIP_TEXT_INSET;
            text.galley(
                pos2(
                    dur_right - dur_galley.size().x,
                    clip_rect.center().y - dur_galley.size().y * 0.5 + 1.0,
                ),
                dur_galley,
                dur_color,
            );
        }
    }
}

fn format_clip_duration(d: Time) -> String {
    let total_secs = d.micros().max(0) / 1_000_000;
    let h = total_secs / 3_600;
    let m = (total_secs / 60) % 60;
    let s = total_secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn draw_playhead(
    p: &Palette,
    painter: &egui::Painter,
    rect: Rect,
    ruler: Rect,
    view: &TimelineView,
    playhead: Time,
) {
    let body_left = rect.left() + TRACK_HEAD_WIDTH;
    let x = body_left + view.time_to_x(playhead);
    if x < body_left || x > rect.right() {
        return;
    }

    painter.line_segment(
        [pos2(x, ruler.bottom()), pos2(x, rect.bottom() - 4.0)],
        Stroke::new(1.5, p.playhead),
    );
    // Low-profile shield cap anchored at the ruler base so it clears timestamps.
    let head = vec![
        pos2(x - 5.0, ruler.bottom() - 9.5),
        pos2(x + 5.0, ruler.bottom() - 9.5),
        pos2(x + 5.0, ruler.bottom() - 4.5),
        pos2(x, ruler.bottom() + 0.5),
        pos2(x - 5.0, ruler.bottom() - 4.5),
    ];
    painter.add(egui::Shape::convex_polygon(head, p.playhead, Stroke::NONE));
}

fn draw_empty_hint(
    p: &Palette,
    painter: &egui::Painter,
    rect: Rect,
    body_left: f32,
    input: &TimelineInput<'_>,
) {
    let has_clips = input
        .project
        .tracks
        .iter()
        .any(|track| !track.clips.is_empty());
    if has_clips {
        return;
    }

    let ruler = Rect::from_min_max(
        pos2(body_left, rect.top()),
        pos2(rect.right(), rect.top() + RULER_HEIGHT),
    );
    let (_, first_lane) = track_row(rect, ruler, 0, input.project.tracks.len());
    let center = pos2((body_left + rect.right()) * 0.5, first_lane.center().y);
    let galley = painter.layout_no_wrap(
        input.empty_hint.to_owned(),
        FontId::proportional(11.5),
        p.text_muted,
    );
    painter.galley(
        pos2(
            center.x - galley.size().x * 0.5,
            center.y - galley.size().y * 0.5,
        ),
        galley,
        p.text_muted,
    );
}

fn draw_and_interact_chapters(
    ui: &mut Ui,
    p: &Palette,
    ruler: Rect,
    view: &TimelineView,
    input: &mut TimelineInput<'_>,
    actions: &mut Vec<TimelineAction>,
) -> bool {
    if input.project.chapters.is_empty() {
        return false;
    }

    let body_left = ruler.left();
    let chapters = &input.project.chapters;
    let include_hours = chapters
        .iter()
        .any(|c| c.time.micros() >= 3_600_i64 * 1_000_000);

    let mut any_pin_interacted = false;
    let press_pos = ui.input(|i| i.pointer.press_origin().or(i.pointer.latest_pos()));

    for ch in chapters {
        let time = input
            .chapter_drag
            .filter(|d| d.id == ch.id)
            .map(|d| d.preview_at)
            .unwrap_or(ch.time);
        let x = body_left + view.time_to_x(time);
        if x < ruler.left() - 6.0 || x > ruler.right() + 6.0 {
            continue;
        }

        let pin_rect = Rect::from_center_size(pos2(x, ruler.bottom() - 6.5), vec2(14.0, 13.0));
        if press_pos.is_some_and(|pos| pin_rect.contains(pos)) {
            any_pin_interacted = true;
        }

        let pin = ui.interact(
            pin_rect,
            ui.scope_id().with(("chapter_pin", ch.id.0)),
            Sense::click_and_drag(),
        );
        let is_dragged = input.chapter_drag.is_some_and(|d| d.id == ch.id);
        let highlighted = pin.hovered() || is_dragged;

        if pin.hovered() {
            ui.ctx().set_cursor_icon(if is_dragged {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::PointingHand
            });
        }

        // Compact diamond pin anchored to the bottom edge of the ruler.
        let half = if highlighted { 4.5 } else { 3.8 };
        let cy = ruler.bottom() - 5.0;
        let pin_shape = vec![
            pos2(x, cy - half),
            pos2(x + half, cy),
            pos2(x, ruler.bottom() + 0.5),
            pos2(x - half, cy),
        ];
        ui.painter().add(egui::Shape::convex_polygon(
            pin_shape,
            p.chapter,
            Stroke::NONE,
        ));

        let ts = format_chapter_timestamp(time, include_hours);
        let tip = format!("{ts} · {}\n{}", ch.title, tr("chapter.marker_hint"));
        let pin = pin.on_hover_text(tip);

        if pin.drag_started_by(egui::PointerButton::Primary) && input.drag.is_none() {
            any_pin_interacted = true;
            actions.push(TimelineAction::ChapterDragStarted { id: ch.id });
        } else if pin.clicked_by(egui::PointerButton::Primary) && input.chapter_drag.is_none() {
            any_pin_interacted = true;
            actions.push(TimelineAction::JumpChapter(ch.id));
        }

        // Right-click inline edit popover right on the marker.
        egui::Popup::context_menu(&pin)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_min_width(210.0);
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(
                    egui::RichText::new(format!("{ts} · {}", tr("chapter.title")))
                        .monospace()
                        .size(11.0)
                        .color(p.chapter),
                );
                let editing_this = input
                    .chapter_edit
                    .as_ref()
                    .is_some_and(|(id, _)| *id == ch.id);
                let mut buf = if editing_this {
                    input
                        .chapter_edit
                        .as_ref()
                        .map(|(_, s)| s.clone())
                        .unwrap_or_else(|| ch.title.clone())
                } else {
                    ch.title.clone()
                };
                let resp = ui.add_sized(
                    [200.0, Metrics::CONTROL_HEIGHT],
                    egui::TextEdit::singleline(&mut buf)
                        .align(Align2::LEFT_CENTER)
                        .font(FontId::proportional(12.5))
                        .margin(egui::Margin::symmetric(8, 5))
                        .hint_text(tr("chapter.rename_placeholder")),
                );
                if resp.gained_focus() || (resp.has_focus() && resp.changed()) {
                    *input.chapter_edit = Some((ch.id, buf.clone()));
                } else if editing_this && resp.has_focus() {
                    if let Some((_, draft)) = input.chapter_edit.as_mut() {
                        *draft = buf.clone();
                    }
                }
                let enter = resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if editing_this && (resp.lost_focus() || enter) {
                    if let Some((_, draft)) = input.chapter_edit.take() {
                        let trimmed = draft.trim().to_owned();
                        if !trimmed.is_empty() && trimmed != ch.title {
                            actions.push(TimelineAction::RenameChapter {
                                id: ch.id,
                                title: trimmed,
                            });
                        }
                    }
                    if enter {
                        ui.close();
                    }
                }
                ui.separator();
                if ui
                    .button(egui::RichText::new(tr("chapter.delete")).color(p.error))
                    .clicked()
                {
                    if editing_this {
                        *input.chapter_edit = None;
                    }
                    actions.push(TimelineAction::DeleteChapter(ch.id));
                    ui.close();
                }
            });
    }

    any_pin_interacted
}

#[allow(clippy::too_many_arguments)]
fn handle_pointer(
    ui: &Ui,
    response: &Response,
    rect: Rect,
    ruler: Rect,
    view: &TimelineView,
    input: &TimelineInput<'_>,
    chapter_hit: bool,
    popup_was_open: bool,
    actions: &mut Vec<TimelineAction>,
) {
    // Escape cancels an in-flight clip or chapter drag.
    if input.chapter_drag.is_some() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        actions.push(TimelineAction::ChapterDragCancelled);
        return;
    }
    if input.drag.is_some() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        actions.push(TimelineAction::DragCancelled);
        return;
    }
    let body_left = rect.left() + TRACK_HEAD_WIDTH;

    let (just_pressed, pressed_pos, released, pointer_down, live_pos) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.press_origin(),
            i.pointer.primary_released(),
            i.pointer.primary_down(),
            i.pointer.latest_pos(),
        )
    });

    // --- chapter marker drag lifecycle ----------------------------------
    if let Some(ch_drag) = input.chapter_drag {
        if pointer_down || released {
            if let Some(pos) = live_pos {
                let x = (pos.x - body_left).max(0.0);
                let raw = view.x_to_time(x).clamp(Time::ZERO, input.content_end);
                let result = if input.snapping {
                    let candidates =
                        snap::candidates_for_chapter(input.project, ch_drag.id, input.playhead);
                    snap::snap(raw, &[raw], &candidates, view, snap::SNAP_PX)
                } else {
                    SnapResult::unsnapped(raw)
                };
                actions.push(TimelineAction::ChapterDragMoved {
                    at: result.time.clamp(Time::ZERO, input.content_end),
                    snap: result,
                });
            }
        }
        if released {
            actions.push(TimelineAction::ChapterDragFinished);
        }
        return;
    }

    // Clicking or dragging in the ruler scrubs; dragging keeps seeking with
    // fast (keyframe) seeks and the release does the precise seek.
    let ruler_rect = Rect::from_min_max(
        pos2(body_left, rect.top()),
        pos2(rect.right(), ruler.bottom()),
    );

    // Scrubbing follows the raw pointer once started, not `response.dragged()`:
    // egui stops reporting a drag as soon as the pointer leaves the widget rect,
    // which made the playhead stick whenever the user dragged up or down out of
    // the ruler. However, a scrub or clip drag must only *start* on the frame
    // the button is pressed (`primary_pressed`) and never while another widget
    // (e.g. the timeline panel's resize handle) owns the drag — otherwise
    // resizing the timeline upward moves `ruler_rect` over the old press origin
    // and hijacks the resize gesture into a scrub.
    let press_pos = pressed_pos.or(live_pos);
    let other_widget_dragging = ui.ctx().dragged_id().is_some_and(|id| id != response.id);
    // Any open popup (cover menu, chapters list, right-click context menu)
    // floats above the timeline. Ignore raw pointer presses while a popup is
    // open so clicking a popup button never starts a phantom scrub or clip drag
    // underneath (which would otherwise commit an old snapshot on release).
    let popup_open = popup_was_open || egui::Popup::is_any_open(ui.ctx());

    if !input.scrubbing && input.drag.is_none() && ui.input(|i| i.pointer.middle_down()) {
        return;
    }
    let playhead_x = body_left + view.time_to_x(input.playhead);
    let on_line = |pos: egui::Pos2| {
        rect.contains(pos)
            && pos.y > ruler.bottom()
            && (body_left..=rect.right()).contains(&playhead_x)
            && (pos.x - playhead_x).abs() <= 3.
    };
    if response.hover_pos().is_some_and(on_line) && input.drag.is_none() && !popup_open {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    let start_scrub = just_pressed
        && !other_widget_dragging
        && !chapter_hit
        && !popup_open
        && input.drag.is_none()
        && response.contains_pointer()
        && press_pos.is_some_and(|pos| ruler_rect.contains(pos) || on_line(pos));
    if input.scrubbing || start_scrub {
        if pointer_down || released {
            if let Some(pos) = live_pos.or(press_pos) {
                let x = (pos.x - body_left).max(0.0);
                actions.push(TimelineAction::Seek {
                    time: scrub_time(view, input, x),
                    precise: released,
                });
            }
        }
        return;
    }

    let pointer = live_pos;
    let in_ruler = pointer.is_some_and(|pos| ruler_rect.contains(pos));

    // Double-click in the track area fits the project.
    if response.double_clicked() && !in_ruler && !popup_open {
        if input.drag.is_some() {
            actions.push(TimelineAction::DragCancelled);
        }
        actions.push(TimelineAction::Fit);
        return;
    }

    // --- clip drag lifecycle -------------------------------------------
    // Start a drag on the clip under the initial press point.
    let press_in_tracks = !other_widget_dragging
        && !popup_open
        && input.drag.is_none()
        && just_pressed
        && response.contains_pointer()
        && press_pos
            .is_some_and(|pos| pos.x >= body_left && rect.contains(pos) && pos.y > ruler.bottom());

    if press_in_tracks {
        if let Some(pos) = press_pos {
            let x = pos.x - body_left;
            let time = view.x_to_time(x.max(0.0));
            let mods = ui.input(|i| {
                i.events
                    .iter()
                    .find_map(|event| match event {
                        egui::Event::PointerButton {
                            button: egui::PointerButton::Primary,
                            pressed: true,
                            modifiers,
                            ..
                        } => Some(*modifiers),
                        _ => None,
                    })
                    .unwrap_or(i.modifiers)
            });
            let toggle = mods.ctrl || mods.command;
            if let Some(hit) = hit_test(input, pos, time, rect, ruler) {
                if mods.shift {
                    actions.push(TimelineAction::SelectRange(hit.clip));
                } else if toggle {
                    actions.push(TimelineAction::ToggleClip(hit.clip));
                } else if released {
                    actions.push(TimelineAction::Select(Some(hit.clip)));
                } else {
                    actions.push(TimelineAction::DragStarted {
                        clip: hit.clip,
                        edge: hit.edge,
                        grab_offset: hit.grab_offset,
                        press: pos,
                    });
                }
            } else if released {
                actions.push(TimelineAction::Select(None));
            } else {
                actions.push(TimelineAction::MarqueeStarted(Marquee {
                    start: pos,
                    original: input.selected.clone(),
                    anchor: input.anchor,
                    additive: toggle || mods.shift,
                }));
            }
        }
    }

    // Report movement while a drag is active.
    if let Some(drag) = input.drag {
        if !drag.moved && pointer.is_some_and(|p| p.distance(drag.press) < 2.) {
            if released {
                actions.push(TimelineAction::DragCancelled);
                actions.push(TimelineAction::Select(Some(drag.clip)));
            }
            return;
        }
        if pointer_down || released {
            if let Some(pos) = pointer {
                let x = (pos.x - body_left).max(0.0);
                let pointer_time = view.x_to_time(x).max(Time::ZERO);

                // `raw` is the value the drag edits: for a body move that is
                // the clip's start, for a trim it is the edge itself. `snap`
                // returns a corrected version of the same value, so the app can
                // commit it without further conversion.
                let raw = match drag.edge {
                    DragEdge::Body => pointer_time.saturating_sub(drag.grab_offset),
                    DragEdge::Start | DragEdge::End => pointer_time,
                }
                .max(Time::ZERO);

                let result = if input.snapping {
                    let edges = edges_for(drag, raw);
                    let candidates = snap::candidates_with_exclusions(
                        input.project,
                        |id| drag.moving.contains(&id),
                        None,
                        input.playhead,
                    );
                    let mut result = snap::snap(raw, &edges, &candidates, view, snap::SNAP_PX);

                    if !result.is_snapped() {
                        if let Some(rate) = clip_frame_rate(input.project, drag.clip) {
                            let frame = snap::snap_to_frame(result.time, rate, view, snap::SNAP_PX);
                            if frame.is_snapped() {
                                result = frame;
                            }
                        }
                    }

                    result
                } else {
                    SnapResult::unsnapped(raw)
                };
                actions.push(TimelineAction::DragMoved {
                    at: result.time.max(Time::ZERO),
                    snap: result,
                });
            }
        }

        // The release is tracked globally, so a drag that ends outside the
        // timeline still commits instead of leaving the clip in limbo.
        if released {
            actions.push(TimelineAction::DragFinished);
        }
    }
}

/// Result of hit testing a pointer against the clips.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ClipHit {
    pub clip: cf_core::ClipId,
    pub edge: DragEdge,
    /// Distance from the grabbed point to the clip's start edge.
    pub grab_offset: Time,
}

/// Pixels either side of a clip edge that grab the trim handle.
pub const TRIM_HANDLE_PX: f32 = 6.0;

/// Finds the clip edge under `pos`, using the same row layout as drawing.
///
/// Handles win over the body, so a clip only 12 px wide can still be trimmed
/// from either side.
fn hit_test(
    input: &TimelineInput<'_>,
    pos: egui::Pos2,
    time: Time,
    rect: Rect,
    ruler: Rect,
) -> Option<ClipHit> {
    let body_left = ruler.left();
    let view = input.view;

    for (index, track) in input.project.tracks.iter().enumerate() {
        if !track_row(rect, ruler, index, input.project.tracks.len())
            .1
            .contains(pos)
        {
            continue;
        }
        let Some(clip) = track.clip_at(time) else {
            continue;
        };

        let start_x = view.time_to_x(clip.timeline_start);
        let end_x = view.time_to_x(clip.timeline_end());
        let local = pos.x - body_left;

        let near_start = (local - start_x).abs() <= TRIM_HANDLE_PX;
        let near_end = (local - end_x).abs() <= TRIM_HANDLE_PX;

        // A very narrow clip cannot offer two handles; prefer the start.
        let edge = if near_start && !near_end {
            DragEdge::Start
        } else if near_end && !near_start {
            DragEdge::End
        } else if near_start && near_end {
            DragEdge::Start
        } else {
            DragEdge::Body
        };

        let grab_offset = match edge {
            DragEdge::End => clip.duration(),
            _ => time.saturating_sub(clip.timeline_start),
        };

        return Some(ClipHit {
            clip: clip.id,
            edge,
            grab_offset,
        });
    }

    None
}

/// Edges of the dragged clip at the candidate position.
///
/// A body drag exposes *both* ends so the clip sticks to a neighbour whichever
/// side reaches it first. Trimming only moves one edge, so only that edge can
/// snap. Snapping the grab point instead (as a body drag used to) meant a clip
/// grabbed in the middle never lined up with anything.
/// Maps a ruler x to a playhead time, snapping to clip edges and the origin.
///
/// Without the snap a scrub can never land exactly on 0 or on a clip edge at
/// normal zoom levels, which makes "put the playhead at the start" impossible
/// by mouse alone.
fn scrub_time(view: &TimelineView, input: &TimelineInput<'_>, x: f32) -> Time {
    let raw = view.x_to_time(x).min(input.content_end);
    if !input.snapping {
        return raw;
    }
    // Exclude the playhead itself: it is the thing being dragged, so snapping
    // to its own position would pin the scrub in place.
    let candidates: Vec<_> = snap::candidates(input.project, None, input.playhead)
        .into_iter()
        .filter(|(_, kind)| *kind != SnapKind::Playhead)
        .collect();
    let snapped = snap::snap(raw, &[raw], &candidates, view, snap::SNAP_PX);
    snapped.time.min(input.content_end).max(Time::ZERO)
}

fn edges_for(drag: &DragState, at: Time) -> Vec<Time> {
    match drag.edge {
        DragEdge::Body => vec![at, at.saturating_add(drag.span)],
        _ => vec![at],
    }
}

fn clip_frame_rate(
    project: &cf_core::Project,
    clip: cf_core::ClipId,
) -> Option<cf_core::FrameRate> {
    let entry = project.clip(clip)?;
    project
        .source(entry.clip.source_id)
        .map(|source| source.info.video.frame_rate)
}

/// Draws the snap guide line while dragging a clip or chapter marker.
fn draw_snap_guide(
    p: &Palette,
    painter: &egui::Painter,
    rect: Rect,
    ruler: Rect,
    view: &TimelineView,
    drag: Option<&DragState>,
    chapter_drag: Option<&ChapterDragState>,
) {
    let (snap, color) = if let Some(snap) = drag.and_then(|d| d.snap).filter(|s| s.is_snapped()) {
        (snap, p.accent)
    } else if let Some(snap) = chapter_drag.and_then(|d| d.snap).filter(|s| s.is_snapped()) {
        (snap, p.chapter)
    } else {
        return;
    };

    let x = rect.left() + TRACK_HEAD_WIDTH + view.time_to_x(snap.time);
    painter.line_segment(
        [pos2(x, ruler.bottom()), pos2(x, rect.bottom() - 4.0)],
        Stroke::new(1.0, color.gamma_multiply(0.7)),
    );
    painter.circle_filled(pos2(x, ruler.bottom()), 3.0, color);
}

/// Marks seams between grouped clips so "merged but not really merged" reads
/// as intentional rather than as a rendering glitch.
fn draw_seams(
    p: &Palette,
    painter: &egui::Painter,
    rect: Rect,
    ruler: Rect,
    view: &TimelineView,
    project: &cf_core::Project,
) {
    let count = project.tracks.len();
    for (index, track) in project.tracks.iter().enumerate() {
        let (row, body) = track_row(rect, ruler, index, count);
        if row.bottom() > rect.bottom() {
            break;
        }
        let clipped = painter.with_clip_rect(body);

        for window in track.clips.windows(2) {
            let (left, right) = (&window[0], &window[1]);
            let grouped = match (left.group, right.group) {
                (Some(a), Some(b)) => a == b,
                _ => false,
            };
            if !grouped || left.timeline_end() != right.timeline_start {
                continue;
            }

            let x = body.left() + view.time_to_x(left.timeline_end());
            clipped.line_segment(
                [pos2(x, body.top() + 3.0), pos2(x, body.bottom() - 3.0)],
                Stroke::new(1.5, p.accent.gamma_multiply(0.85)),
            );
        }
    }
}

fn handle_timeline_context_menu(
    ui: &Ui,
    response: &Response,
    ruler: Rect,
    view: &TimelineView,
    input: &TimelineInput<'_>,
    actions: &mut Vec<TimelineAction>,
) {
    if input.project.sources.is_empty() && !input.can_paste {
        return;
    }

    let click_time_id = ui.scope_id().with("timeline_ctx_time");
    if response.secondary_clicked() {
        let clicked = ui
            .input(|i| i.pointer.interact_pos())
            .filter(|pos| pos.x >= ruler.left() && pos.x <= ruler.right())
            .map(|pos| {
                let x = (pos.x - ruler.left()).max(0.0);
                let playhead_x = view.time_to_x(input.playhead);
                let near_playhead = (x - playhead_x).abs() <= 14.0;
                let at = view.x_to_time(x).clamp(Time::ZERO, input.content_end);
                let clip = input
                    .project
                    .tracks
                    .iter()
                    .enumerate()
                    .find_map(|(index, track)| {
                        let (_, body) =
                            track_row(response.rect, ruler, index, input.project.tracks.len());
                        if !body.contains(pos) || track.kind != cf_core::TrackKind::Video {
                            return None;
                        }
                        track.clip_at(at).map(|clip| clip.id)
                    });
                if let Some(id) = clip {
                    if !input.selected.contains(&id) {
                        actions.push(TimelineAction::Select(Some(id)));
                    }
                }
                (at, near_playhead, clip)
            });
        ui.data_mut(|d| {
            if let Some(val) = clicked {
                d.insert_temp(click_time_id, val);
            } else {
                d.remove::<(Time, bool, Option<cf_core::ClipId>)>(click_time_id);
            }
        });
    }

    let has_clips = input
        .project
        .video_track()
        .is_some_and(|t| !t.clips.is_empty());
    let include_hours = input.content_end.micros() >= 3_600_i64 * 1_000_000;

    egui::Popup::context_menu(response).show(|ui| {
        ui.set_min_width(180.0);
        let clicked =
            ui.data(|d| d.get_temp::<(Time, bool, Option<cf_core::ClipId>)>(click_time_id));
        let target = clicked.and_then(|(at, _, clip)| clip.map(|id| (id, at)));
        if let Some((at, _, None)) = clicked {
            if input.project.gap_at(at).is_some() && ui.button(tr("edit.close_gap")).clicked() {
                actions.push(TimelineAction::CloseGap(at));
                ui.close();
            }
        }
        if input.project.gaps().next().is_some() && ui.button(tr("edit.close_all")).clicked() {
            actions.push(TimelineAction::CloseAllGaps);
            ui.close();
        }
        if let Some((id, at)) = target {
            if input
                .project
                .clip(id)
                .is_some_and(|entry| entry.clip.group.is_some())
                && ui.button(tr("edit.ungroup")).clicked()
            {
                actions.push(TimelineAction::Ungroup(id));
                ui.close();
            }
            for (key, action, enabled) in [
                ("edit.copy", TimelineAction::CopyClip, true),
                ("edit.paste", TimelineAction::PasteClip, input.can_paste),
                ("edit.duplicate", TimelineAction::DuplicateClip, true),
                ("edit.split", TimelineAction::SplitAt(id, at), true),
                ("edit.delete", TimelineAction::Delete, true),
            ] {
                if ui
                    .add_enabled(enabled, egui::Button::new(tr(key)))
                    .clicked()
                {
                    // Playback may have moved the selection while the menu was open.
                    if !input.selected.contains(&id) {
                        actions.push(TimelineAction::Select(Some(id)));
                    }
                    actions.push(action);
                    ui.close();
                }
            }
            ui.separator();
        } else if input.can_paste {
            if ui.button(tr("edit.paste")).clicked() {
                actions.push(TimelineAction::PasteClip);
                ui.close();
            }
            ui.separator();
        }
        if let Some((at, false, _)) = clicked {
            let ts = format_chapter_timestamp(at, include_hours);
            let label = tr("chapter.add_here").replace("{}", &ts);
            if ui.button(label).clicked() {
                actions.push(TimelineAction::AddChapterAt(at));
                ui.close();
            }
        }
        if ui
            .button(input.hint(tr("chapter.add_hint"), ShortcutAction::AddChapter))
            .clicked()
        {
            actions.push(TimelineAction::AddChapter);
            ui.close();
        }
        if has_clips && ui.button(tr("chapter.from_clips")).clicked() {
            actions.push(TimelineAction::ChaptersFromClips);
            ui.close();
        }
    });
}

fn handle_wheel(
    ui: &Ui,
    response: &Response,
    view: &TimelineView,
    actions: &mut Vec<TimelineAction>,
) {
    if !response.hovered() || egui::Popup::is_any_open(ui.ctx()) {
        return;
    }

    let (scroll, zoom, shift) =
        ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers.shift));

    let anchor_x = response
        .hover_pos()
        .map(|pos| (pos.x - response.rect.left() - TRACK_HEAD_WIDTH).max(0.0))
        .unwrap_or(view.width * 0.5);

    // Vertical wheel = zoom, anchored at the pointer. That is what people
    // reach for on a timeline, and it needs no modifier.
    let mut consumed_vertical = false;
    if scroll.y.abs() > f32::EPSILON && !shift {
        // One notch (~50 px) maps to a comfortable ~1.18x step.
        let factor = (scroll.y * 0.004).exp();
        actions.push(TimelineAction::Zoom { anchor_x, factor });
        consumed_vertical = true;
    }

    // Pinch gestures report through `zoom_delta`.
    if (zoom - 1.0).abs() > 0.01 {
        actions.push(TimelineAction::Zoom {
            anchor_x,
            factor: zoom,
        });
    }

    // Horizontal scrolling: trackpad horizontal delta, plus Shift+wheel.
    let dx = if scroll.x.abs() > f32::EPSILON {
        scroll.x
    } else if shift && !consumed_vertical {
        scroll.y
    } else {
        0.0
    };

    if dx.abs() > f32::EPSILON {
        let _ = view;
        actions.push(TimelineAction::Scroll { dx_pixels: dx });
    }
}

#[cfg(test)]
fn ellipsize(text: &str, max_chars: usize) -> String {
    if max_chars < 4 {
        return String::new();
    }
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let head: String = text.chars().take(max_chars - 1).collect();
    format!("{head}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_scroll_accelerates_and_caps_outside() {
        assert_eq!(super::edge_speed(32., 800.), 0.);
        assert!(super::edge_speed(780., 800.) > 0.);
        assert!(super::edge_speed(1., 800.) < super::edge_speed(20., 800.));
        assert_eq!(super::edge_speed(850., 800.), 900.);
    }

    #[test]
    fn ellipsize_respects_the_budget() {
        assert_eq!(ellipsize("short", 10), "short");
        let long = ellipsize("a rather long clip name", 10);
        assert_eq!(long.chars().count(), 10);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn ellipsize_hides_text_when_there_is_no_room() {
        assert_eq!(ellipsize("anything", 2), "");
    }

    #[test]
    fn clip_text_position_and_size_do_not_change_when_selected() {
        use cf_core::domain::{Clip, SourceId, Track, TrackId};

        fn collect_texts(
            selected: bool,
            clip_duration_secs: f64,
            name: &str,
        ) -> Vec<(String, egui::Pos2, egui::Vec2)> {
            let ctx = egui::Context::default();
            let palette = crate::theme::apply(&ctx, cf_core::ThemeMode::Dark);
            let mut track = Track::new(TrackId(1), TrackKind::Video, 1);
            let clip = Clip {
                id: ClipId(1),
                source_id: SourceId(1),
                source_in: Time::ZERO,
                source_out: Time::from_secs(clip_duration_secs),
                timeline_start: Time::ZERO,
                group: None,
                name: name.to_owned(),
            };
            track.insert(clip);
            let view = TimelineView::new(20.0, 400.0);
            let body = Rect::from_min_size(pos2(64.0, 30.0), vec2(400.0, 44.0));

            ctx.begin_pass(egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 200.0))),
                ..Default::default()
            });
            let painter = ctx.layer_painter(egui::LayerId::background());
            draw_clip(
                &painter,
                &palette,
                body,
                &view,
                ClipRef {
                    track: &track,
                    clip: &track.clips[0],
                },
                selected,
                TrackKind::Video,
                None,
                None,
            );
            let mut out = ctx.end_pass();
            out.textures_delta.clear();

            fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2, egui::Vec2)>) {
                match shape {
                    egui::Shape::Text(text) => {
                        out.push((text.galley.text().to_owned(), text.pos, text.galley.size()));
                    }
                    egui::Shape::Vec(shapes) => {
                        for s in shapes {
                            walk(s, out);
                        }
                    }
                    _ => {}
                }
            }

            let mut texts = Vec::new();
            for clipped in &out.shapes {
                walk(&clipped.shape, &mut texts);
            }
            texts
        }

        // Wide clip (220 px): displays both filename and duration.
        let wide_unselected = collect_texts(false, 11.0, "summer_aerial_long_clip_name.mp4");
        let wide_selected = collect_texts(true, 11.0, "summer_aerial_long_clip_name.mp4");
        assert_eq!(wide_unselected.len(), 2);
        assert_eq!(wide_unselected, wide_selected);

        // Medium clip (100 px): displays truncated filename only.
        let narrow_unselected = collect_texts(false, 5.0, "summer_aerial_long_clip_name.mp4");
        let narrow_selected = collect_texts(true, 5.0, "summer_aerial_long_clip_name.mp4");
        assert_eq!(narrow_unselected.len(), 1);
        assert_eq!(narrow_unselected, narrow_selected);
    }
}

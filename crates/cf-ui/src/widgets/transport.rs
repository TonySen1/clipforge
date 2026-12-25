//! Playback transport bar.
//!
//! Full-width studio transport strip separating the preview viewport from the
//! timeline: unboxed tabular timecode on the left, balanced playback controls
//! centered optically, and a clean speaker + volume slider on the right.

use crate::i18n::tr;
use crate::icons::{paint_centered, Icon, IconSet};
use crate::theme::{Metrics, Palette};
use cf_core::time::Time;
use egui::{pos2, vec2, CornerRadius, Rect, Sense, Shape, Stroke, StrokeKind, Ui};

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum TransportAction {
    PlayPause,
    PrevFrame,
    NextFrame,
    MuteToggle,
    /// Save the frame under the playhead as an image.
    Capture,
    CoverFrame,
    /// Volume changed in 0.0..=1.0.
    Volume(f32),
    /// Jump the playhead to the given timeline position.
    Seek(Time),
}

/// UI state for inline editing of the transport bar's playhead timecode.
#[derive(Clone, Debug, Default)]
pub struct TimecodeEditState {
    editing: bool,
    buffer: String,
    initial: String,
    just_started: bool,
}

impl TimecodeEditState {
    pub fn is_editing(&self) -> bool {
        self.editing
    }

    pub fn cancel(&mut self) {
        self.editing = false;
        self.just_started = false;
        self.buffer.clear();
        self.initial.clear();
    }

    fn begin(&mut self, current: String) {
        self.editing = true;
        self.just_started = true;
        self.buffer = current.clone();
        self.initial = current;
    }
}

/// Which editing controls are currently usable.
///
/// Passed in rather than derived so widgets stay dumb views: the app owns the
/// undo stack and the selection.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct EditAvailability {
    pub has_selection: bool,
    pub can_undo: bool,
    pub can_redo: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Glyph {
    PrevFrame,
    NextFrame,
    Play,
    Pause,
    Volume,
    Muted,
    Capture,
}

impl Glyph {
    fn icon(self) -> Icon {
        match self {
            Self::PrevFrame => Icon::PrevFrame,
            Self::NextFrame => Icon::NextFrame,
            Self::Play => Icon::Play,
            Self::Pause => Icon::Pause,
            Self::Volume => Icon::Volume,
            Self::Muted => Icon::VolumeMuted,
            Self::Capture => Icon::Capture,
        }
    }
}

/// Draws the transport bar and returns the action the user triggered, if any.
#[allow(clippy::too_many_arguments)]
pub fn transport(
    ui: &mut Ui,
    p: &Palette,
    position: Time,
    duration: Time,
    playing: bool,
    muted: bool,
    volume: f32,
    enabled: bool,
    icons: Option<&IconSet>,
    timecode_edit: &mut TimecodeEditState,
) -> Option<TransportAction> {
    let mut action = None;
    let active = p.text_primary;
    let idle = p.text_muted;

    let row = ui.available_rect_before_wrap();
    let height = row.height().clamp(34.0, Metrics::TRANSPORT_HEIGHT);
    let bar = Rect::from_min_size(row.min, vec2(row.width(), height));

    let response = ui.allocate_rect(bar, Sense::hover());
    let painter = ui.painter().clone();
    let painter = &painter;

    // Dedicated transport strip surface with a clean 1 px top hairline.
    painter.rect_filled(bar, 0.0, p.bg_panel);
    painter.line_segment(
        [bar.left_top(), bar.right_top()],
        Stroke::new(1.0, p.divider),
    );

    const PAD_X: f32 = 16.0;

    // --- timecode readout, left aligned (inline-editable when enabled) ---
    let time_color = if enabled { active } else { idle };
    let position_str = format_timecode(position);
    let position_text = painter.layout_no_wrap(
        position_str.clone(),
        egui::FontId::monospace(12.5),
        time_color,
    );
    let min_pos_width = painter
        .layout_no_wrap(
            "00:00:00.000".to_owned(),
            egui::FontId::monospace(12.5),
            time_color,
        )
        .size()
        .x;
    let slot_width = position_text.size().x.max(min_pos_width);
    let slash_text = painter.layout_no_wrap("/".to_owned(), egui::FontId::proportional(11.5), idle);
    let duration_text = painter.layout_no_wrap(
        format_timecode(duration),
        egui::FontId::monospace(12.5),
        idle,
    );

    if !enabled {
        timecode_edit.cancel();
    }

    let pos_left = bar.left() + PAD_X;
    let mut right_edge = pos_left + slot_width;

    if !enabled {
        painter.galley(
            pos2(pos_left, bar.center().y - position_text.size().y * 0.5),
            position_text.clone(),
            time_color,
        );
    } else if !timecode_edit.editing {
        let pos_rect = Rect::from_min_size(
            pos2(pos_left - 6.0, bar.center().y - 11.0),
            vec2(slot_width + 12.0, 22.0),
        );
        let hit = ui
            .interact(
                pos_rect,
                ui.scope_id().with("transport_timecode"),
                Sense::click(),
            )
            .on_hover_text(tr("transport.timecode_hint"));
        if hit.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
            let hover_fill = if p.dark { p.bg_hover } else { p.bg_elevated };
            painter.rect(
                pos_rect,
                Metrics::RADIUS_XS_C,
                hover_fill,
                Stroke::new(1.0, p.border),
                StrokeKind::Inside,
            );
        }
        painter.galley(
            pos2(pos_left, bar.center().y - position_text.size().y * 0.5),
            position_text.clone(),
            time_color,
        );
        if hit.clicked() {
            timecode_edit.begin(position_str);
        }
    } else {
        let edit_w = (slot_width + 16.0).max(104.0);
        let edit_rect = Rect::from_min_size(
            pos2(pos_left - 8.0, bar.center().y - 13.0),
            vec2(edit_w, 26.0),
        );
        let inner_pill = edit_rect.shrink(2.0);
        right_edge = edit_rect.right();
        let valid = Time::parse_timecode(&timecode_edit.buffer).is_some();
        let edit_id = ui.scope_id().with("transport_timecode_input");
        let was_just_started = timecode_edit.just_started;

        // Match `segmented_compact` two-layer capsule styling.
        painter.rect(
            edit_rect,
            Metrics::RADIUS_SM_C,
            p.bg_sunken,
            Stroke::new(1.0, if valid { p.divider } else { p.error }),
            StrokeKind::Inside,
        );
        let pill_fill = if p.dark { p.bg_hover } else { p.bg_elevated };
        let pill_stroke = Stroke::new(1.0, if valid { p.border } else { p.error });
        painter.rect(
            inner_pill,
            Metrics::RADIUS_XS_C,
            pill_fill,
            pill_stroke,
            StrokeKind::Inside,
        );

        let text_rect = Rect::from_min_size(
            pos2(pos_left, inner_pill.top()),
            vec2(
                (inner_pill.right() - 6.0 - pos_left).max(60.0),
                inner_pill.height(),
            ),
        );

        let mut output = ui
            .scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
                // `TextEditStyle` enforces `spacing.interact_size.y` (28 px globally) as a
                // minimum height, which would push the field down past `inner_pill`. Match the
                // pill height so `LEFT_CENTER` aligns the text to `bar.center().y` exactly.
                ui.spacing_mut().interact_size.y = inner_pill.height();
                let visuals = &mut ui.style_mut().visuals;
                // `selection.stroke.color` paints the glyphs inside a text selection; keeping
                // it `text_primary` keeps selected text crisp (and `.frame(Frame::NONE)`
                // already suppresses any focus border).
                visuals.selection.stroke = Stroke::new(1.0, p.text_primary);
                visuals.override_text_color = Some(p.text_primary);

                egui::TextEdit::singleline(&mut timecode_edit.buffer)
                    .id(edit_id)
                    .frame(egui::Frame::NONE)
                    .margin(egui::Margin::ZERO)
                    .font(egui::FontId::monospace(12.5))
                    .align(egui::Align2::LEFT_CENTER)
                    .desired_width(text_rect.width())
                    .show(ui)
            })
            .inner;

        if was_just_started {
            output.response.request_focus();
            let range = egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(timecode_edit.buffer.chars().count()),
            );
            output.state.cursor.set_char_range(Some(range));
            output.state.store(ui.ctx(), output.response.id);
            timecode_edit.just_started = false;
        } else {
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));

            if escape && (output.response.has_focus() || output.response.lost_focus()) {
                timecode_edit.cancel();
                output.response.surrender_focus();
            } else if output.response.lost_focus() && enter {
                if let Some(target) = Time::parse_timecode(&timecode_edit.buffer) {
                    action = Some(TransportAction::Seek(target.clamp(Time::ZERO, duration)));
                    timecode_edit.cancel();
                } else {
                    output.response.request_focus();
                }
            } else if output.response.lost_focus() {
                if timecode_edit.buffer != timecode_edit.initial {
                    if let Some(target) = Time::parse_timecode(&timecode_edit.buffer) {
                        action = Some(TransportAction::Seek(target.clamp(Time::ZERO, duration)));
                    }
                }
                timecode_edit.cancel();
            }
        }
    }

    let mut x = right_edge + 7.0;
    painter.galley(
        pos2(x, bar.center().y - slash_text.size().y * 0.5),
        slash_text.clone(),
        idle,
    );
    x += slash_text.size().x + 7.0;
    painter.galley(
        pos2(x, bar.center().y - duration_text.size().y * 0.5),
        duration_text.clone(),
        idle,
    );

    // --- transport cluster, horizontally centered ----------------------
    const STEP_W: f32 = 28.0;
    const PLAY_D: f32 = 32.0;
    const BTN_H: f32 = 28.0;
    const GAP: f32 = 6.0;
    const SEP_W: f32 = 18.0;

    let core_w = STEP_W + GAP + PLAY_D + GAP + STEP_W;
    let core_left = bar.center().x - core_w * 0.5;

    let prev_rect = Rect::from_min_size(
        pos2(core_left, bar.center().y - BTN_H * 0.5),
        vec2(STEP_W, BTN_H),
    );
    let play_rect = Rect::from_min_size(
        pos2(prev_rect.right() + GAP, bar.center().y - PLAY_D * 0.5),
        vec2(PLAY_D, PLAY_D),
    );
    let next_rect = Rect::from_min_size(
        pos2(play_rect.right() + GAP, bar.center().y - BTN_H * 0.5),
        vec2(STEP_W, BTN_H),
    );
    let sep_x = next_rect.right() + SEP_W * 0.5;
    let capture_rect = Rect::from_min_size(
        pos2(next_rect.right() + SEP_W, bar.center().y - BTN_H * 0.5),
        vec2(STEP_W, BTN_H),
    );

    painter.line_segment(
        [
            pos2(sep_x, bar.center().y - 7.0),
            pos2(sep_x, bar.center().y + 7.0),
        ],
        Stroke::new(1.0, p.divider),
    );

    let items = [
        (
            0usize,
            prev_rect,
            Glyph::PrevFrame,
            TransportAction::PrevFrame,
            false,
        ),
        (
            1,
            play_rect,
            if playing { Glyph::Pause } else { Glyph::Play },
            TransportAction::PlayPause,
            true,
        ),
        (
            2,
            next_rect,
            Glyph::NextFrame,
            TransportAction::NextFrame,
            false,
        ),
        (
            3,
            capture_rect,
            Glyph::Capture,
            TransportAction::Capture,
            false,
        ),
    ];

    for (index, rect, glyph, kind, is_primary) in items {
        let sense = if enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let hit = ui.interact(rect, ui.scope_id().with(("transport", index)), sense);
        let hovered = enabled && hit.hovered();
        let pressed = enabled && hit.is_pointer_button_down_on();
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        if is_primary {
            // Tactile circular studio button: elevated neutral surface at rest,
            // soft accent ring when playing — never competes with the toolbar CTA.
            let (fill, ring) = if !enabled {
                (p.bg_base, Stroke::new(1.0, p.divider))
            } else if playing {
                (
                    p.accent_soft,
                    Stroke::new(1.0, p.accent.gamma_multiply(0.75)),
                )
            } else if pressed {
                (p.bg_sunken, Stroke::new(1.0, p.border_strong))
            } else if hovered {
                (p.bg_hover, Stroke::new(1.0, p.border_strong))
            } else {
                (p.bg_elevated, Stroke::new(1.0, p.border))
            };
            painter.circle(rect.center(), rect.height() * 0.5, fill, ring);
        } else if hovered || pressed {
            let fill = if pressed { p.accent_soft } else { p.bg_hover };
            painter.rect_filled(rect, Metrics::RADIUS_SM_C, fill);
        }

        let fg = if !enabled {
            p.text_muted.gamma_multiply(0.65)
        } else if (is_primary && playing) || pressed {
            p.accent
        } else if is_primary || hovered {
            p.text_primary
        } else {
            p.text_secondary
        };

        let side = match glyph {
            Glyph::Play | Glyph::Pause => 15.5,
            Glyph::Capture => 16.0,
            _ => 15.5,
        };
        // Optically center the play triangle inside the circle.
        let icon_rect = if glyph == Glyph::Play {
            rect.translate(vec2(1.2, 0.0))
        } else {
            rect
        };
        let drawn = icons
            .map(|set| paint_centered(painter, set, glyph.icon(), icon_rect, side, fg))
            .unwrap_or(false);
        if !drawn {
            draw_glyph(painter, icon_rect, glyph, fg);
        }

        if enabled && glyph == Glyph::Capture {
            hit.context_menu(|ui| {
                if ui.button(tr("cover.frame")).clicked() {
                    action = Some(TransportAction::CoverFrame);
                    ui.close();
                }
            });
            hit.clone().on_hover_text(tr("cover.tip"));
        }
        if enabled && hit.clicked() {
            action = Some(kind);
        }
    }

    // --- mute button + volume slider, right aligned --------------------
    let slider_width = 84.0;
    let slider_rect = Rect::from_min_size(
        pos2(bar.right() - PAD_X - slider_width, bar.center().y - 1.5),
        vec2(slider_width, 3.0),
    );
    let mute_rect = Rect::from_min_size(
        pos2(
            slider_rect.left() - STEP_W - 8.0,
            bar.center().y - BTN_H * 0.5,
        ),
        vec2(STEP_W, BTN_H),
    );

    let mute_hit = ui
        .interact(
            mute_rect,
            ui.scope_id().with("transport_mute"),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);

    if mute_hit.hovered() || mute_hit.is_pointer_button_down_on() {
        let fill = if mute_hit.is_pointer_button_down_on() {
            p.accent_soft
        } else {
            p.bg_hover
        };
        painter.rect_filled(mute_rect, Metrics::RADIUS_SM_C, fill);
    }

    let vol_glyph = if muted { Glyph::Muted } else { Glyph::Volume };
    let vol_color = if muted {
        p.text_muted
    } else if mute_hit.hovered() {
        p.text_primary
    } else {
        p.text_secondary
    };
    let drawn = icons
        .map(|set| paint_centered(painter, set, vol_glyph.icon(), mute_rect, 16.5, vol_color))
        .unwrap_or(false);
    if !drawn {
        draw_glyph(painter, mute_rect, vol_glyph, vol_color);
    }
    if mute_hit.clicked() {
        action = Some(TransportAction::MuteToggle);
    }

    let slider = ui.interact(
        slider_rect.expand2(vec2(4.0, 10.0)),
        ui.scope_id().with("transport_volume"),
        Sense::click_and_drag(),
    );
    let slider_active = slider.hovered() || slider.dragged();
    if slider_active {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    // Subtle neutral track at rest, shifting to accent on interaction so the
    // slider stays quiet until touched.
    let fill_color = if muted {
        p.text_muted.gamma_multiply(0.5)
    } else if slider_active {
        p.accent
    } else {
        p.text_secondary
    };
    painter.rect_filled(slider_rect, CornerRadius::same(2), p.border);
    let fill_w = slider_rect.width() * volume.clamp(0.0, 1.0);
    if fill_w > 0.0 {
        painter.rect_filled(
            Rect::from_min_size(slider_rect.min, vec2(fill_w, slider_rect.height())),
            CornerRadius::same(2),
            fill_color,
        );
    }
    let knob_x = slider_rect.left() + fill_w;
    let knob_r = if slider_active { 5.2 } else { 4.2 };
    let knob_fill = if muted {
        p.text_muted
    } else if slider_active {
        p.accent_hover
    } else {
        p.text_primary
    };
    painter.circle_filled(
        pos2(knob_x, slider_rect.center().y + 0.5),
        knob_r,
        p.shadow.gamma_multiply(0.45),
    );
    painter.circle_filled(pos2(knob_x, slider_rect.center().y), knob_r, knob_fill);

    if slider.dragged() || slider.clicked() {
        if let Some(pos) = slider.interact_pointer_pos() {
            let ratio = ((pos.x - slider_rect.left()) / slider_rect.width()).clamp(0.0, 1.0);
            action = Some(TransportAction::Volume(ratio));
        }
    }

    let _ = response;
    action
}

fn format_timecode(t: Time) -> String {
    let micros = t.micros().max(0);
    let total_ms = micros / 1_000;
    let ms = total_ms % 1_000;
    let total_secs = total_ms / 1_000;
    let secs = total_secs % 60;
    let mins = (total_secs / 60) % 60;
    let hours = total_secs / 3_600;
    format!("{hours:02}:{mins:02}:{secs:02}.{ms:03}")
}

fn draw_glyph(painter: &egui::Painter, rect: Rect, glyph: Glyph, color: egui::Color32) {
    let c = rect.center();
    let s = if matches!(glyph, Glyph::Play | Glyph::Pause) {
        7.5
    } else {
        6.5
    };
    match glyph {
        Glyph::Play => {
            painter.add(Shape::convex_polygon(
                vec![
                    pos2(c.x - s * 0.55, c.y - s),
                    pos2(c.x - s * 0.55, c.y + s),
                    pos2(c.x + s * 0.85, c.y),
                ],
                color,
                Stroke::NONE,
            ));
        }
        Glyph::Pause => {
            let bar = vec2(3.0, s * 1.75);
            for dx in [-3.8, 3.8] {
                painter.rect_filled(Rect::from_center_size(pos2(c.x + dx, c.y), bar), 1.0, color);
            }
        }
        Glyph::PrevFrame | Glyph::NextFrame => {
            let dir = if glyph == Glyph::PrevFrame { -1.0 } else { 1.0 };
            painter.add(Shape::convex_polygon(
                vec![
                    pos2(c.x - dir * s * 0.9, c.y - s),
                    pos2(c.x - dir * s * 0.9, c.y + s),
                    pos2(c.x + dir * s * 0.55, c.y),
                ],
                color,
                Stroke::NONE,
            ));
            let bx = c.x + dir * s * 0.95;
            painter.line_segment(
                [pos2(bx, c.y - s), pos2(bx, c.y + s)],
                Stroke::new(1.8, color),
            );
        }
        Glyph::Capture => {
            let body = Rect::from_center_size(c, vec2(s * 1.9, s * 1.4));
            painter.rect_stroke(body, 2.0, Stroke::new(1.5, color), StrokeKind::Inside);
            painter.circle_stroke(c, s * 0.48, Stroke::new(1.5, color));
        }
        Glyph::Volume | Glyph::Muted => {
            let body = Rect::from_center_size(pos2(c.x - 3.0, c.y), vec2(5.0, 6.0));
            painter.rect_filled(body, 1.0, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme;
    use cf_core::ThemeMode;

    #[test]
    fn timecode_editor_is_vertically_centered_and_selected_text_is_visible() {
        let ctx = egui::Context::default();
        let palette = theme::apply(&ctx, ThemeMode::Dark);
        let mut edit = TimecodeEditState::default();
        edit.begin("00:00:06.488".to_owned());

        let bar_rect =
            Rect::from_min_size(pos2(0.0, 100.0), vec2(800.0, Metrics::TRANSPORT_HEIGHT));

        // Frame 1 starts editing (requests focus + selects all).
        // Frame 2 paints the focused, fully-selected TextEdit.
        let mut last_shapes = Vec::new();
        for _ in 0..2 {
            ctx.begin_pass(egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
                ..Default::default()
            });
            egui::Area::new(egui::Id::unique("transport_test"))
                .fixed_pos(bar_rect.min)
                .show(&ctx, |ui| {
                    ui.set_min_size(bar_rect.size());
                    ui.set_max_size(bar_rect.size());
                    transport(
                        ui,
                        &palette,
                        Time(6_488_000),
                        Time(12_266_000),
                        false,
                        false,
                        0.8,
                        true,
                        None,
                        &mut edit,
                    );
                });
            let mut out = ctx.end_pass();
            out.textures_delta.clear();
            last_shapes = out.shapes;
        }

        let mut edit_galley_center_y = None;
        let mut duration_galley_center_y = None;
        let mut selected_glyph_alpha_nonzero = false;

        fn inspect_shape(
            shape: &Shape,
            edit_y: &mut Option<f32>,
            dur_y: &mut Option<f32>,
            visible_selected: &mut bool,
        ) {
            match shape {
                Shape::Text(text) => {
                    let s = text.galley.text();
                    let center_y = text.pos.y + text.galley.size().y * 0.5;
                    if s == "00:00:06.488" {
                        *edit_y = Some(center_y);
                        for row in &text.galley.rows {
                            for v in &row.visuals.mesh.vertices {
                                // Glyph vertices have UV coordinates outside the white pixel.
                                if v.uv.x > 0.0 && v.color.a() > 0 {
                                    *visible_selected = true;
                                }
                            }
                        }
                    } else if s == "00:00:12.266" {
                        *dur_y = Some(center_y);
                    }
                }
                Shape::Vec(shapes) => {
                    for s in shapes {
                        inspect_shape(s, edit_y, dur_y, visible_selected);
                    }
                }
                _ => {}
            }
        }

        for clipped in &last_shapes {
            inspect_shape(
                &clipped.shape,
                &mut edit_galley_center_y,
                &mut duration_galley_center_y,
                &mut selected_glyph_alpha_nonzero,
            );
        }

        let edit_y = edit_galley_center_y.expect("editing timecode galley should be painted");
        let dur_y = duration_galley_center_y.expect("duration timecode galley should be painted");
        assert!(
            (edit_y - dur_y).abs() <= 0.5,
            "editing timecode y ({edit_y}) should align with duration y ({dur_y})"
        );
        assert!(
            (edit_y - bar_rect.center().y).abs() <= 0.5,
            "editing timecode y ({edit_y}) should center on bar ({})",
            bar_rect.center().y
        );
        assert!(
            selected_glyph_alpha_nonzero,
            "selected timecode text must remain visible (non-zero alpha)"
        );
    }
}

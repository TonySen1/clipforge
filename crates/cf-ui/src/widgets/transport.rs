//! Playback transport bar.
//!
//! Uses the unified 64 px UI icon set so transport controls match the toolbar
//! and timeline in stroke weight, corner radii and optical balance, with clean
//! geometric fallbacks if textures are absent.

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
    /// Volume changed in 0.0..=1.0.
    Volume(f32),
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
) -> Option<TransportAction> {
    let mut action = None;
    let active = p.text_primary;
    let idle = p.text_muted;

    let row = ui.available_rect_before_wrap();
    let height = row.height().clamp(28.0, Metrics::TRANSPORT_HEIGHT);
    let bar = Rect::from_min_size(row.min, vec2(row.width(), height));

    let response = ui.allocate_rect(bar, Sense::hover());
    let painter = ui.painter();

    // --- timecode pill, left aligned -----------------------------------
    let time_color = if enabled { active } else { idle };
    let position_text = painter.layout_no_wrap(
        format_timecode(position),
        egui::FontId::monospace(12.5),
        time_color,
    );
    let slash_text = painter.layout_no_wrap("/".to_owned(), egui::FontId::proportional(11.5), idle);
    let duration_text = painter.layout_no_wrap(
        format_timecode(duration),
        egui::FontId::monospace(12.5),
        idle,
    );

    let tc_inner_w = position_text.size().x + slash_text.size().x + duration_text.size().x + 14.0;
    let tc_pill = Rect::from_min_size(
        pos2(bar.left() + 2.0, bar.center().y - 13.0),
        vec2(tc_inner_w + 20.0, 26.0),
    );
    painter.rect(
        tc_pill,
        Metrics::RADIUS_SM_C,
        p.bg_sunken,
        Stroke::new(1.0, p.divider),
        StrokeKind::Inside,
    );

    let mut x = tc_pill.left() + 10.0;
    painter.galley(
        pos2(x, tc_pill.center().y - position_text.size().y * 0.5),
        position_text.clone(),
        time_color,
    );
    x += position_text.size().x + 7.0;
    painter.galley(
        pos2(x, tc_pill.center().y - slash_text.size().y * 0.5),
        slash_text.clone(),
        idle,
    );
    x += slash_text.size().x + 7.0;
    painter.galley(
        pos2(x, tc_pill.center().y - duration_text.size().y * 0.5),
        duration_text.clone(),
        idle,
    );

    // --- transport cluster, horizontally centered ----------------------
    const STEP_W: f32 = 30.0;
    const PLAY_W: f32 = 42.0;
    const PLAY_H: f32 = 30.0;
    const BTN_H: f32 = 28.0;
    const GAP: f32 = 4.0;
    const SEP_W: f32 = 16.0;

    // Keep Prev / Play / Next centered symmetrically around the frame midpoint,
    // with Capture cleanly separated to the right of Next.
    let core_w = STEP_W + GAP + PLAY_W + GAP + STEP_W;
    let core_left = bar.center().x - core_w * 0.5;

    let prev_rect = Rect::from_min_size(
        pos2(core_left, bar.center().y - BTN_H * 0.5),
        vec2(STEP_W, BTN_H),
    );
    let play_rect = Rect::from_min_size(
        pos2(prev_rect.right() + GAP, bar.center().y - PLAY_H * 0.5),
        vec2(PLAY_W, PLAY_H),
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

    // Subtle divider between playback cluster and capture button.
    painter.line_segment(
        [
            pos2(sep_x, bar.center().y - 8.0),
            pos2(sep_x, bar.center().y + 8.0),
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
            let (fill, stroke, fg) = if !enabled {
                (p.bg_elevated, Stroke::new(1.0, p.divider), p.text_muted)
            } else if pressed {
                (p.accent, Stroke::new(1.0, p.accent), p.text_on_accent)
            } else if hovered || playing {
                (
                    p.accent_hover,
                    Stroke::new(1.0, p.accent_hover),
                    p.text_on_accent,
                )
            } else {
                (p.accent, Stroke::new(1.0, p.accent), p.text_on_accent)
            };
            painter.rect(
                rect,
                CornerRadius::same(15),
                fill,
                stroke,
                StrokeKind::Inside,
            );
            let drawn = icons
                .map(|set| paint_centered(painter, set, glyph.icon(), rect, 16.0, fg))
                .unwrap_or(false);
            if !drawn {
                draw_glyph(painter, rect, glyph, fg);
            }
        } else {
            if hovered || pressed {
                let fill = if pressed { p.accent_soft } else { p.bg_hover };
                let border = if pressed {
                    Stroke::new(1.0, p.accent.gamma_multiply(0.5))
                } else {
                    Stroke::new(1.0, p.border)
                };
                painter.rect(rect, Metrics::RADIUS_SM_C, fill, border, StrokeKind::Inside);
            }
            let fg = if !enabled {
                p.text_muted.gamma_multiply(0.75)
            } else if pressed {
                p.accent
            } else if hovered {
                p.text_primary
            } else {
                p.text_secondary
            };
            let side = if glyph == Glyph::Capture { 16.5 } else { 16.0 };
            let drawn = icons
                .map(|set| paint_centered(painter, set, glyph.icon(), rect, side, fg))
                .unwrap_or(false);
            if !drawn {
                draw_glyph(painter, rect, glyph, fg);
            }
        }

        if enabled && hit.clicked() {
            action = Some(kind);
        }
    }

    // --- volume slider + mute, right aligned ---------------------------
    let slider_width = 88.0;
    let mute_rect = Rect::from_min_size(
        pos2(bar.right() - STEP_W - 2.0, bar.center().y - BTN_H * 0.5),
        vec2(STEP_W, BTN_H),
    );

    let slider_rect = Rect::from_min_size(
        pos2(mute_rect.left() - slider_width - 10.0, bar.center().y - 2.0),
        vec2(slider_width, 4.0),
    );
    let slider = ui.interact(
        slider_rect.expand2(vec2(0.0, 9.0)),
        ui.scope_id().with("transport_volume"),
        Sense::click_and_drag(),
    );
    if slider.hovered() || slider.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    // Track and filled portion: muted visibly dims the slider to text_muted.
    let fill_color = if muted {
        p.text_muted.gamma_multiply(0.6)
    } else if slider.hovered() || slider.dragged() {
        p.accent_hover
    } else {
        p.accent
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
    let knob_r = if slider.hovered() || slider.dragged() {
        5.5
    } else {
        4.5
    };
    painter.circle_filled(pos2(knob_x, slider_rect.center().y), knob_r, fill_color);

    if slider.dragged() || slider.clicked() {
        if let Some(pos) = slider.interact_pointer_pos() {
            let ratio = ((pos.x - slider_rect.left()) / slider_rect.width()).clamp(0.0, 1.0);
            action = Some(TransportAction::Volume(ratio));
        }
    }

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
        painter.rect(
            mute_rect,
            Metrics::RADIUS_SM_C,
            fill,
            Stroke::new(1.0, p.border),
            StrokeKind::Inside,
        );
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
        .map(|set| paint_centered(painter, set, vol_glyph.icon(), mute_rect, 17.5, vol_color))
        .unwrap_or(false);
    if !drawn {
        draw_glyph(painter, mute_rect, vol_glyph, vol_color);
    }
    if mute_hit.clicked() {
        action = Some(TransportAction::MuteToggle);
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
    let s = 7.0;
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
            let bar = vec2(2.6, s * 1.8);
            for dx in [-3.4, 3.4] {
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

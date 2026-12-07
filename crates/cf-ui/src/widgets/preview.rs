//! Video preview stage.
//!
//! Two states share one layout: an empty placeholder and a decoded frame.
//! The frame is letterboxed inside the stage rect so switching between sources
//! of different aspect ratios never shifts the surrounding chrome.

use crate::icons::{paint_centered, Icon, IconSet};
use crate::theme::{Metrics, Palette};
use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, FontId, Rect, Response, Sense, Shape, Stroke,
    StrokeKind, TextureHandle, Ui,
};

/// Draws the empty state: no source selected, or nothing decoded yet.
///
/// When `clickable` is true, hovering highlights the centered invitation card
/// and clicking returns `response.clicked() == true` so the caller can open
/// the file picker directly from the empty stage.
pub fn preview_empty(
    ui: &mut Ui,
    p: &Palette,
    empty_title: &str,
    empty_hint: &str,
    icons: Option<&IconSet>,
    clickable: bool,
) -> Response {
    let rect = ui.available_rect_before_wrap();
    let stage_response = ui.allocate_rect(rect, Sense::hover());
    let painter = ui.painter();

    // Clean, restrained cinema viewport backdrop (single outer frame, no double
    // black-box nesting).
    painter.rect(
        rect,
        Metrics::RADIUS_LG_C,
        p.bg_stage,
        Stroke::new(1.0, p.divider),
        StrokeKind::Inside,
    );

    // Subtle centered drop/import invitation card sized proportionally to the
    // available stage.
    let card_w = (rect.width() - 48.0).clamp(260.0, 440.0);
    let card_h = (rect.height() - 40.0).clamp(150.0, 236.0);
    let card = Rect::from_center_size(rect.center(), vec2(card_w, card_h));

    let sense = if clickable {
        Sense::click()
    } else {
        Sense::hover()
    };
    let card_response = ui.interact(card, ui.scope_id().with("preview_empty_card"), sense);
    let hovered = clickable && card_response.hovered();

    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let card_fill = if hovered {
        p.bg_panel
    } else {
        p.bg_stage_inset
    };
    let card_border = if hovered {
        Stroke::new(1.5, p.accent.gamma_multiply(0.75))
    } else {
        Stroke::new(1.0, p.border)
    };
    painter.rect(
        card,
        CornerRadius::same(16),
        card_fill,
        card_border,
        StrokeKind::Inside,
    );

    // Optical center: soft circular emblem -> title -> hint -> format chips.
    let icon_center = pos2(card.center().x, card.center().y - 38.0);
    draw_empty_badge(painter, p, icons, icon_center, 56.0, hovered, clickable);

    painter.text(
        pos2(card.center().x, card.center().y + 14.0),
        Align2::CENTER_CENTER,
        empty_title,
        FontId::proportional(15.5),
        p.text_primary,
    );
    painter.text(
        pos2(card.center().x, card.center().y + 39.0),
        Align2::CENTER_CENTER,
        empty_hint,
        FontId::proportional(12.0),
        p.text_secondary,
    );

    if clickable && card.height() >= 200.0 {
        let formats = "MP4  ·  MKV  ·  MOV  ·  WebM";
        let galley =
            painter.layout_no_wrap(formats.to_owned(), FontId::monospace(10.5), p.text_muted);
        let pill = Rect::from_center_size(
            pos2(card.center().x, card.center().y + 74.0),
            vec2(galley.size().x + 22.0, 22.0),
        );
        painter.rect(
            pill,
            CornerRadius::same(6),
            p.bg_sunken,
            Stroke::new(1.0, p.divider),
            StrokeKind::Inside,
        );
        painter.galley(
            pos2(
                pill.center().x - galley.size().x * 0.5,
                pill.center().y - galley.size().y * 0.5,
            ),
            galley,
            p.text_muted,
        );
    }

    if clickable {
        card_response
    } else {
        stage_response
    }
}

/// Draws a decoded frame, letterboxed to preserve its aspect ratio.
///
/// `frame_aspect` is width/height of the *decoded* frame, which already has
/// rotation baked in.
pub fn preview_frame(
    ui: &mut Ui,
    p: &Palette,
    texture: &TextureHandle,
    frame_aspect: f32,
) -> Response {
    let rect = ui.available_rect_before_wrap();
    let response = ui.allocate_rect(rect, Sense::hover());
    let painter = ui.painter();

    painter.rect(
        rect,
        Metrics::RADIUS_LG_C,
        p.bg_stage,
        Stroke::new(1.0, p.divider),
        StrokeKind::Inside,
    );

    let stage = fit_16_9(rect);
    let image = fit_aspect(stage, frame_aspect);

    painter.add(Shape::image(
        texture.id(),
        image,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    ));

    response
}

/// A centered 16:9 box inside `outer`, used for the stage in both states.
fn fit_16_9(outer: Rect) -> Rect {
    let avail = outer.shrink(14.0);
    let (mut w, mut h) = (avail.width(), avail.width() * 9.0 / 16.0);
    if h > avail.height() {
        h = avail.height();
        w = h * 16.0 / 9.0;
    }
    Rect::from_center_size(outer.center(), vec2(w, h))
}

/// Largest rect with `aspect` centered inside `outer`.
fn fit_aspect(outer: Rect, aspect: f32) -> Rect {
    if !aspect.is_finite() || aspect <= 0.0 {
        return outer;
    }
    let avail = outer.shrink(2.0);
    let (mut w, mut h) = (avail.width(), avail.width() / aspect);
    if h > avail.height() {
        h = avail.height();
        w = h * aspect;
    }
    Rect::from_center_size(outer.center(), vec2(w, h))
}

fn draw_empty_badge(
    painter: &egui::Painter,
    p: &Palette,
    icons: Option<&IconSet>,
    center: egui::Pos2,
    size: f32,
    hovered: bool,
    clickable: bool,
) {
    let fill = if hovered {
        p.accent.gamma_multiply(0.24)
    } else {
        p.accent_soft
    };
    let ring = if hovered {
        p.accent.gamma_multiply(0.85)
    } else {
        p.accent.gamma_multiply(0.45)
    };
    painter.circle_filled(center, size * 0.5, fill);
    painter.circle_stroke(center, size * 0.5, Stroke::new(1.2, ring));

    let badge_rect = Rect::from_center_size(center, vec2(size, size));
    let icon = if clickable { Icon::Import } else { Icon::Play };
    let drawn = icons
        .map(|set| paint_centered(painter, set, icon, badge_rect, 24.0, p.accent))
        .unwrap_or(false);

    if !drawn {
        let r = size * 0.17;
        let tri = vec![
            pos2(center.x - r * 0.72, center.y - r),
            pos2(center.x - r * 0.72, center.y + r),
            pos2(center.x + r, center.y),
        ];
        painter.add(Shape::convex_polygon(tri, p.accent, Stroke::NONE));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sixteen_nine_stage_is_centered() {
        let outer = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 1000.0));
        let stage = fit_16_9(outer);
        assert!((stage.width() / stage.height() - 16.0 / 9.0).abs() < 0.01);
        assert_eq!(stage.center(), outer.center());
    }

    #[test]
    fn wide_stage_shrinks_to_height() {
        let outer = Rect::from_min_size(pos2(0.0, 0.0), vec2(2000.0, 300.0));
        let stage = fit_16_9(outer);
        assert!(stage.height() <= 300.0);
        assert!(stage.width() <= 2000.0);
    }

    #[test]
    fn portrait_frame_fits_by_height() {
        let stage = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 562.0));
        let image = fit_aspect(stage, 9.0 / 16.0);
        assert!(image.height() <= stage.height());
        assert!((image.width() / image.height() - 9.0 / 16.0).abs() < 0.01);
    }

    #[test]
    fn landscape_frame_fits_by_width() {
        let stage = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 562.0));
        let image = fit_aspect(stage, 21.0 / 9.0);
        assert!(image.width() <= stage.width());
        assert!((image.width() / image.height() - 21.0 / 9.0).abs() < 0.01);
    }

    #[test]
    fn invalid_aspect_falls_back_to_full_rect() {
        let stage = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0));
        assert_eq!(fit_aspect(stage, 0.0), stage);
        assert_eq!(fit_aspect(stage, f32::NAN), stage);
    }
}

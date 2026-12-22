//! Video preview stage.
//!
//! Two states share one full-bleed cinema viewport: an architectural drop zone
//! when empty, and a cleanly letterboxed frame once media is loaded.

use crate::icons::{paint_centered, Icon, IconSet};
use crate::theme::{Metrics, Palette};
use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Shape, Stroke,
    StrokeKind, TextureHandle, Ui,
};

/// Draws the empty state: no source selected, or nothing decoded yet.
///
/// When `clickable` is true, hovering highlights the centered drop zone and
/// clicking returns `response.clicked() == true` so the caller can open the
/// file picker directly from the stage.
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

    // Full-bleed studio matte: no redundant nested outer frame.
    painter.rect_filled(rect, 0.0, p.bg_stage);

    let card_w = (rect.width() - 64.0).clamp(260.0, 420.0);
    let card_h = (rect.height() - 48.0).clamp(150.0, 212.0);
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
    let card_radius = 14.0;
    painter.rect_filled(card, CornerRadius::same(card_radius as u8), card_fill);

    // Subtle dashed perimeter: unmistakably reads as a drop target without the
    // heavy box-in-a-box feel of a solid outline.
    let dash_color = if hovered {
        p.accent.gamma_multiply(0.85)
    } else {
        p.border
    };
    draw_dashed_rounded_rect(
        painter,
        card.shrink(0.5),
        card_radius,
        Stroke::new(1.0, dash_color),
        6.0,
        5.0,
    );

    let icon_center = pos2(card.center().x, card.center().y - 36.0);
    draw_empty_badge(painter, p, icons, icon_center, 48.0, hovered, clickable);

    painter.text(
        pos2(card.center().x, card.center().y + 12.0),
        Align2::CENTER_CENTER,
        empty_title,
        FontId::proportional(15.0),
        p.text_primary,
    );
    painter.text(
        pos2(card.center().x, card.center().y + 35.0),
        Align2::CENTER_CENTER,
        empty_hint,
        FontId::proportional(12.0),
        p.text_secondary,
    );

    if clickable && card.height() >= 190.0 {
        draw_format_tags(painter, p, pos2(card.center().x, card.center().y + 68.0));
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

    painter.rect_filled(rect, 0.0, p.bg_stage);

    let inset = rect.shrink(16.0);
    let image = fit_aspect(inset, frame_aspect);

    painter.add(Shape::image(
        texture.id(),
        image,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    ));
    // Crisp 1 px frame boundary so dark video scenes remain defined against the matte.
    painter.rect_stroke(
        image,
        0.0,
        Stroke::new(1.0, p.divider.gamma_multiply(0.85)),
        StrokeKind::Outside,
    );

    response
}

/// A centered 16:9 box inside `outer`.
#[allow(dead_code)]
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
    if avail.width() <= 0.0 || avail.height() <= 0.0 {
        return outer;
    }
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
    center: Pos2,
    size: f32,
    hovered: bool,
    clickable: bool,
) {
    let fill = if hovered {
        p.accent_soft
    } else {
        p.bg_elevated
    };
    let ring = if hovered {
        p.accent.gamma_multiply(0.75)
    } else {
        p.border
    };
    let icon_color = if hovered { p.accent } else { p.text_secondary };

    painter.circle_filled(center, size * 0.5, fill);
    painter.circle_stroke(center, size * 0.5, Stroke::new(1.0, ring));

    let badge_rect = Rect::from_center_size(center, vec2(size, size));
    let icon = if clickable { Icon::Import } else { Icon::Play };
    let drawn = icons
        .map(|set| paint_centered(painter, set, icon, badge_rect, 21.0, icon_color))
        .unwrap_or(false);

    if !drawn {
        let r = size * 0.17;
        let tri = vec![
            pos2(center.x - r * 0.72, center.y - r),
            pos2(center.x - r * 0.72, center.y + r),
            pos2(center.x + r, center.y),
        ];
        painter.add(Shape::convex_polygon(tri, icon_color, Stroke::NONE));
    }
}

fn draw_format_tags(painter: &egui::Painter, p: &Palette, center: Pos2) {
    const FORMATS: [&str; 4] = ["MP4", "MKV", "MOV", "WebM"];
    const GAP: f32 = 6.0;
    const PAD_X: f32 = 8.0;
    const TAG_H: f32 = 20.0;

    let font = FontId::monospace(10.0);
    let galleys: Vec<_> = FORMATS
        .iter()
        .map(|label| painter.layout_no_wrap((*label).to_owned(), font.clone(), p.text_secondary))
        .collect();
    let widths: Vec<f32> = galleys
        .iter()
        .map(|g| (g.size().x + PAD_X * 2.0).ceil())
        .collect();
    let total_w = widths.iter().sum::<f32>() + GAP * (FORMATS.len() - 1) as f32;

    let mut x = center.x - total_w * 0.5;
    for (w, galley) in widths.into_iter().zip(galleys) {
        let tag = Rect::from_min_size(pos2(x, center.y - TAG_H * 0.5), vec2(w, TAG_H));
        painter.rect(
            tag,
            Metrics::RADIUS_XS_C,
            p.bg_sunken,
            Stroke::new(1.0, p.divider),
            StrokeKind::Inside,
        );
        painter.galley(
            pos2(
                tag.center().x - galley.size().x * 0.5,
                tag.center().y - galley.size().y * 0.5,
            ),
            galley,
            p.text_muted,
        );
        x += w + GAP;
    }
}

/// Paints a crisp dashed stroke along a rounded rectangle perimeter.
fn draw_dashed_rounded_rect(
    painter: &egui::Painter,
    rect: Rect,
    radius: f32,
    stroke: Stroke,
    dash: f32,
    gap: f32,
) {
    let r = radius.min(rect.width() * 0.5).min(rect.height() * 0.5);
    const CORNER_STEPS: usize = 6;
    let mut pts = Vec::with_capacity(4 * (CORNER_STEPS + 1) + 1);

    let corners = [
        (
            pos2(rect.right() - r, rect.top() + r),
            -std::f32::consts::FRAC_PI_2,
            0.0,
        ),
        (
            pos2(rect.right() - r, rect.bottom() - r),
            0.0,
            std::f32::consts::FRAC_PI_2,
        ),
        (
            pos2(rect.left() + r, rect.bottom() - r),
            std::f32::consts::FRAC_PI_2,
            std::f32::consts::PI,
        ),
        (
            pos2(rect.left() + r, rect.top() + r),
            std::f32::consts::PI,
            std::f32::consts::PI * 1.5,
        ),
    ];

    for (c, a0, a1) in corners {
        for i in 0..=CORNER_STEPS {
            let t = i as f32 / CORNER_STEPS as f32;
            let a = a0 + (a1 - a0) * t;
            pts.push(pos2(c.x + r * a.cos(), c.y + r * a.sin()));
        }
    }
    if let Some(&first) = pts.first() {
        pts.push(first);
    }

    let period = (dash + gap).max(1.0);
    let mut dist = 0.0_f32;
    let mut current: Vec<Pos2> = Vec::new();
    let mut drawing = true;

    for pair in pts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let seg = b - a;
        let len = seg.length();
        if len < 0.001 {
            continue;
        }
        let dir = seg / len;
        let mut cursor = 0.0_f32;
        while cursor < len {
            let phase = dist % period;
            let in_dash = phase < dash;
            let remain_in_phase = if in_dash {
                dash - phase
            } else {
                period - phase
            };
            let step = (len - cursor).min(remain_in_phase);
            let p0 = a + dir * cursor;
            let p1 = a + dir * (cursor + step);

            if in_dash {
                if !drawing || current.is_empty() {
                    current.clear();
                    current.push(p0);
                }
                current.push(p1);
                drawing = true;
            } else if drawing && current.len() >= 2 {
                painter.add(Shape::line(std::mem::take(&mut current), stroke));
                drawing = false;
            }

            cursor += step;
            dist += step;
        }
    }
    if drawing && current.len() >= 2 {
        painter.add(Shape::line(current, stroke));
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

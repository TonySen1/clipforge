//! Small button helpers that keep call sites free of styling details.

use crate::icons::{paint_centered, Icon, IconSet};
use crate::theme::{Metrics, Palette};
use egui::{
    pos2, vec2, Align2, Button, Color32, FontId, Rect, Response, RichText, Sense, Stroke,
    StrokeKind, Ui,
};

/// Filled, accent-colored button for the primary action in a view.
pub fn primary_button(ui: &mut Ui, p: &Palette, label: impl Into<String>) -> Response {
    let label = label.into();
    ui.scope(|ui| {
        let style = ui.style_mut();
        let w = &mut style.visuals.widgets;
        w.inactive.weak_bg_fill = p.accent;
        w.inactive.bg_fill = p.accent;
        w.inactive.bg_stroke = Stroke::new(1.0, p.accent);
        w.inactive.fg_stroke = Stroke::new(1.0, p.text_on_accent);
        w.hovered.weak_bg_fill = p.accent_hover;
        w.hovered.bg_fill = p.accent_hover;
        w.hovered.bg_stroke = Stroke::new(1.0, p.accent_hover);
        w.hovered.fg_stroke = Stroke::new(1.0, p.text_on_accent);
        w.active.weak_bg_fill = p.accent;
        w.active.bg_fill = p.accent;
        w.active.bg_stroke = Stroke::new(1.0, p.accent_hover);
        w.active.fg_stroke = Stroke::new(1.5, p.text_on_accent);

        ui.add(
            Button::new(RichText::new(label).color(p.text_on_accent).strong())
                .frame(true)
                .min_size(vec2(0.0, Metrics::CONTROL_HEIGHT)),
        )
    })
    .inner
}

/// Outlined button for secondary actions.
pub fn subtle_button(ui: &mut Ui, p: &Palette, label: impl Into<String>) -> Response {
    let label = label.into();
    ui.scope(|ui| {
        let style = ui.style_mut();
        let w = &mut style.visuals.widgets;
        w.inactive.weak_bg_fill = Color32::TRANSPARENT;
        w.inactive.bg_fill = Color32::TRANSPARENT;
        w.inactive.bg_stroke = Stroke::new(1.0, p.border);
        w.inactive.fg_stroke = Stroke::new(1.0, p.text_secondary);
        w.hovered.weak_bg_fill = p.bg_hover;
        w.hovered.bg_fill = p.bg_hover;
        w.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
        w.hovered.fg_stroke = Stroke::new(1.0, p.text_primary);
        w.active.weak_bg_fill = p.accent_soft;
        w.active.bg_fill = p.accent_soft;
        w.active.bg_stroke = Stroke::new(1.0, p.accent);
        w.active.fg_stroke = Stroke::new(1.0, p.accent);

        ui.add(
            Button::new(RichText::new(label).color(p.text_secondary))
                .frame(true)
                .min_size(vec2(0.0, Metrics::CONTROL_HEIGHT)),
        )
    })
    .inner
}

/// Borderless button used in the toolbar.
pub fn ghost_button(ui: &mut Ui, p: &Palette, label: impl Into<String>) -> Response {
    let label = label.into();
    ui.scope(|ui| {
        let style = ui.style_mut();
        let w = &mut style.visuals.widgets;
        w.inactive.weak_bg_fill = Color32::TRANSPARENT;
        w.inactive.bg_stroke = Stroke::NONE;
        w.inactive.fg_stroke = Stroke::new(1.0, p.text_secondary);
        w.hovered.weak_bg_fill = p.bg_hover;
        w.hovered.bg_stroke = Stroke::NONE;
        w.hovered.fg_stroke = Stroke::new(1.0, p.text_primary);
        w.active.weak_bg_fill = p.accent_soft;
        w.active.bg_stroke = Stroke::NONE;
        w.active.fg_stroke = Stroke::new(1.0, p.accent);

        ui.add(
            Button::new(RichText::new(label).color(p.text_secondary))
                .frame(true)
                .min_size(vec2(0.0, Metrics::CONTROL_HEIGHT)),
        )
    })
    .inner
}

/// Icon + label action button used for primary/secondary toolbar actions.
#[allow(clippy::too_many_arguments)]
pub fn action_button(
    ui: &mut Ui,
    p: &Palette,
    icons: &IconSet,
    icon: Icon,
    label: &str,
    tooltip: &str,
    primary: bool,
    enabled: bool,
) -> Response {
    let font = FontId::proportional(13.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, p.text_primary);

    let icon_side = 15.5;
    let pad_x = 12.0;
    let gap = 6.0;
    let width = (pad_x * 2.0 + icon_side + gap + galley.size().x).ceil();
    let size = vec2(width, Metrics::CONTROL_HEIGHT);

    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let response = response.on_hover_text(tooltip);

    let hovered = enabled && response.hovered();
    let pressed = enabled && response.is_pointer_button_down_on();

    let (fill, stroke, fg) = if !enabled {
        (
            p.bg_sunken.gamma_multiply(0.7),
            Stroke::new(1.0, p.divider),
            p.text_muted,
        )
    } else if primary {
        let bg = if pressed {
            p.accent
        } else if hovered {
            p.accent_hover
        } else {
            p.accent
        };
        (bg, Stroke::new(1.0, bg), p.text_on_accent)
    } else {
        let bg = if pressed {
            p.accent_soft
        } else if hovered {
            p.bg_hover
        } else {
            p.bg_elevated
        };
        let border = if pressed {
            p.accent
        } else if hovered {
            p.border_strong
        } else {
            p.border
        };
        let text = if pressed { p.accent } else { p.text_primary };
        (bg, Stroke::new(1.0, border), text)
    };

    let painter = ui.painter();
    painter.rect(rect, Metrics::RADIUS_SM_C, fill, stroke, StrokeKind::Inside);

    let icon_box = Rect::from_min_size(
        pos2(rect.left() + pad_x, rect.center().y - icon_side * 0.5),
        vec2(icon_side, icon_side),
    );
    paint_centered(painter, icons, icon, icon_box, icon_side, fg);

    let text_x = icon_box.right() + gap;
    painter.text(
        pos2(text_x, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        fg,
    );

    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    response
}

/// Icon-only button for the toolbar.
///
/// `selected` gives the accent treatment used by the theme picker; `enabled`
/// greys the label out without hiding it, so the layout never shifts.
pub fn icon_button(
    ui: &mut Ui,
    p: &Palette,
    icons: &IconSet,
    icon: Icon,
    tooltip: &str,
    selected: bool,
    enabled: bool,
) -> Response {
    let size = vec2(32.0, Metrics::CONTROL_HEIGHT);
    // A disabled button must not report clicks, so it only senses hover.
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let response = response.on_hover_text(tooltip);

    let hovered = enabled && response.hovered();
    let pressed = enabled && response.is_pointer_button_down_on();

    if selected || hovered || pressed {
        let fill = if selected || pressed {
            p.accent_soft
        } else {
            p.bg_hover
        };
        let border = if selected || pressed {
            Stroke::new(1.0, p.accent.gamma_multiply(0.55))
        } else {
            Stroke::new(1.0, p.border)
        };
        ui.painter()
            .rect(rect, Metrics::RADIUS_SM_C, fill, border, StrokeKind::Inside);
    }

    let color = if !enabled {
        p.text_muted.gamma_multiply(0.75)
    } else if selected {
        p.accent
    } else if hovered {
        p.text_primary
    } else {
        p.text_secondary
    };

    paint_centered(ui.painter(), icons, icon, rect, 17.5, color);

    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    response
}

/// A subtle 1 px vertical divider for grouping toolbar clusters.
pub fn toolbar_divider(ui: &mut Ui, p: &Palette, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, height), Sense::hover());
    ui.painter().line_segment(
        [
            pos2(rect.center().x, rect.top() + 2.0),
            pos2(rect.center().x, rect.bottom() - 2.0),
        ],
        Stroke::new(1.0, p.border),
    );
}

/// A small pill/chip with a muted background, used for metadata.
pub fn chip(ui: &mut Ui, p: &Palette, text: impl Into<String>) {
    let text = text.into();
    egui::Frame::new()
        .fill(p.bg_sunken)
        .stroke(Stroke::new(1.0, p.divider))
        .corner_radius(Metrics::RADIUS_SM_C)
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).color(p.text_secondary));
        });
}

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

/// Toolbar actions share a neutral surface. Only the primary label is accented.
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
    let font = FontId::proportional(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, p.text_primary);

    let icon_side = 14.5;
    let pad_x = 11.0;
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

    // Single-accent discipline: only the current primary CTA uses solid accent;
    // secondary actions sit on a clean neutral surface and disabled buttons stay quiet.
    let (fill, stroke, fg) = if !enabled {
        (
            Color32::TRANSPARENT,
            Stroke::new(1.0, p.divider),
            p.text_muted.gamma_multiply(0.65),
        )
    } else if primary {
        let bg = if pressed {
            p.accent
        } else if hovered {
            p.accent_hover
        } else {
            p.accent
        };
        (bg, Stroke::NONE, p.text_on_accent)
    } else {
        let bg = if pressed {
            p.bg_sunken
        } else if hovered {
            p.bg_hover
        } else {
            p.bg_elevated
        };
        let border = if hovered || pressed {
            Stroke::new(1.0, p.border_strong)
        } else {
            Stroke::new(1.0, p.border)
        };
        (bg, border, p.text_primary)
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
        FontId::proportional(12.5),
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
    let size = vec2(28.0, Metrics::CONTROL_HEIGHT);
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
            Stroke::new(1.0, p.accent.gamma_multiply(0.45))
        } else {
            Stroke::NONE
        };
        ui.painter()
            .rect(rect, Metrics::RADIUS_SM_C, fill, border, StrokeKind::Inside);
    }

    let color = if !enabled {
        p.text_muted.gamma_multiply(0.7)
    } else if selected {
        p.accent
    } else if hovered {
        p.text_primary
    } else {
        p.text_secondary
    };

    paint_centered(ui.painter(), icons, icon, rect, 16.5, color);

    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    response
}

/// A subtle 1 px vertical divider for grouping toolbar clusters.
pub fn toolbar_divider(ui: &mut Ui, p: &Palette, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(10.0, height), Sense::hover());
    ui.painter().line_segment(
        [
            pos2(rect.center().x, rect.top() + 3.0),
            pos2(rect.center().x, rect.bottom() - 3.0),
        ],
        Stroke::new(1.0, p.divider),
    );
}

/// Compact monospace segmented control for toolbar pickers (e.g. preview scale).
/// Shares the exact visual grammar of `segmented` at `Metrics::CONTROL_HEIGHT`.
pub fn segmented_compact<T: Copy + PartialEq, S: AsRef<str>>(
    ui: &mut Ui,
    p: &Palette,
    current: &mut T,
    options: &[(T, S)],
) -> bool {
    const INSET: f32 = 3.0;
    const ITEM_H: f32 = 22.0;
    const PAD_X: f32 = 9.0;

    let font = FontId::monospace(11.5);
    let galleys: Vec<_> = options
        .iter()
        .map(|(_, label)| {
            ui.painter()
                .layout_no_wrap(label.as_ref().to_owned(), font.clone(), p.text_primary)
        })
        .collect();
    let widths: Vec<f32> = galleys
        .iter()
        .map(|g| (g.size().x + PAD_X * 2.0).max(34.0).ceil())
        .collect();
    let total = widths.iter().sum::<f32>() + INSET * 2.0;

    let (rect, response) =
        ui.allocate_exact_size(vec2(total, ITEM_H + INSET * 2.0), Sense::click());

    let mut items = Vec::with_capacity(options.len());
    let mut x = rect.left() + INSET;
    for w in &widths {
        items.push(Rect::from_min_size(
            pos2(x, rect.top() + INSET),
            vec2(*w, ITEM_H),
        ));
        x += w;
    }

    let hover_index = response
        .hover_pos()
        .and_then(|pos| items.iter().position(|r| r.contains(pos)));
    let mut changed = false;
    if response.clicked() {
        if let Some(index) = response
            .interact_pointer_pos()
            .and_then(|pos| items.iter().position(|r| r.contains(pos)))
        {
            if options[index].0 != *current {
                *current = options[index].0;
                changed = true;
            }
        }
    }
    if hover_index.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let selected = options.iter().position(|(v, _)| v == current);
    let painter = ui.painter();
    painter.rect(
        rect,
        Metrics::RADIUS_SM_C,
        p.bg_sunken,
        Stroke::new(1.0, p.divider),
        StrokeKind::Inside,
    );

    if let Some(index) = selected {
        let target = items[index];
        let ctx = ui.ctx();
        let left = ctx.animate_value_with_time(response.id.with("segc_l"), target.left(), 0.14);
        let width = ctx.animate_value_with_time(response.id.with("segc_w"), target.width(), 0.14);
        let pill = Rect::from_min_size(pos2(left, target.top()), vec2(width, ITEM_H));
        let fill = if p.dark { p.bg_hover } else { p.bg_elevated };
        painter.rect(
            pill,
            Metrics::RADIUS_XS_C,
            fill,
            Stroke::new(1.0, p.border),
            StrokeKind::Inside,
        );
    }

    for (index, (item, galley)) in items.iter().zip(galleys).enumerate() {
        let color = if Some(index) == selected || Some(index) == hover_index {
            p.text_primary
        } else {
            p.text_muted
        };
        painter.galley(
            pos2(
                item.center().x - galley.size().x * 0.5,
                item.center().y - galley.size().y * 0.5,
            ),
            galley,
            color,
        );
    }

    changed
}

/// iOS-style segmented control: a sunken track with a raised pill on the
/// selected option. Returns true when the selection changed.
///
/// One shared control for every "pick one of a few" choice, so the toolbar
/// quality picker and the settings dialog look and behave the same.
pub fn segmented<T: Copy + PartialEq, S: AsRef<str>>(
    ui: &mut Ui,
    p: &Palette,
    current: &mut T,
    options: &[(T, S)],
) -> bool {
    const INSET: f32 = 3.0;
    const ITEM_H: f32 = 24.0;
    const PAD_X: f32 = 11.0;

    let font = FontId::proportional(12.5);
    let galleys: Vec<_> = options
        .iter()
        .map(|(_, label)| {
            ui.painter()
                .layout_no_wrap(label.as_ref().to_owned(), font.clone(), p.text_primary)
        })
        .collect();
    let widths: Vec<f32> = galleys
        .iter()
        .map(|g| (g.size().x + PAD_X * 2.0).max(38.0).ceil())
        .collect();
    let total = widths.iter().sum::<f32>() + INSET * 2.0;

    let (rect, response) =
        ui.allocate_exact_size(vec2(total, ITEM_H + INSET * 2.0), Sense::click());

    let mut items = Vec::with_capacity(options.len());
    let mut x = rect.left() + INSET;
    for w in &widths {
        items.push(Rect::from_min_size(
            pos2(x, rect.top() + INSET),
            vec2(*w, ITEM_H),
        ));
        x += w;
    }

    let hover_index = response
        .hover_pos()
        .and_then(|pos| items.iter().position(|r| r.contains(pos)));
    let mut changed = false;
    if response.clicked() {
        if let Some(index) = response
            .interact_pointer_pos()
            .and_then(|pos| items.iter().position(|r| r.contains(pos)))
        {
            if options[index].0 != *current {
                *current = options[index].0;
                changed = true;
            }
        }
    }
    if hover_index.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let selected = options.iter().position(|(v, _)| v == current);
    let painter = ui.painter();
    painter.rect(
        rect,
        Metrics::RADIUS_SM_C,
        p.bg_sunken,
        Stroke::new(1.0, p.divider),
        StrokeKind::Inside,
    );

    // Slide the pill between options instead of jumping.
    if let Some(index) = selected {
        let target = items[index];
        let ctx = ui.ctx();
        let left = ctx.animate_value_with_time(response.id.with("seg_l"), target.left(), 0.14);
        let width = ctx.animate_value_with_time(response.id.with("seg_w"), target.width(), 0.14);
        let pill = Rect::from_min_size(pos2(left, target.top()), vec2(width, ITEM_H));
        let fill = if p.dark { p.bg_hover } else { p.bg_elevated };
        painter.rect(
            pill.translate(vec2(0.0, 1.0)),
            egui::CornerRadius::same(Metrics::RADIUS_XS + 1),
            p.shadow.gamma_multiply(0.35),
            Stroke::NONE,
            StrokeKind::Inside,
        );
        painter.rect(
            pill,
            egui::CornerRadius::same(Metrics::RADIUS_XS + 1),
            fill,
            Stroke::new(1.0, p.border),
            StrokeKind::Inside,
        );
    }

    for (index, (item, galley)) in items.iter().zip(galleys).enumerate() {
        let color = if Some(index) == selected || Some(index) == hover_index {
            p.text_primary
        } else {
            p.text_secondary
        };
        painter.galley(
            pos2(
                item.center().x - galley.size().x * 0.5,
                item.center().y - galley.size().y * 0.5,
            ),
            galley,
            color,
        );
    }

    changed
}

/// Animated on/off switch. Returns true when toggled.
pub fn toggle_switch(ui: &mut Ui, p: &Palette, on: &mut bool) -> bool {
    let size = vec2(38.0, 22.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let mut changed = false;
    if response.clicked() {
        *on = !*on;
        changed = true;
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let t = ui.ctx().animate_bool_with_time(response.id, *on, 0.14);
    let off_track = if response.hovered() {
        p.border_strong
    } else {
        p.border_strong.gamma_multiply(0.8)
    };
    let on_track = if response.hovered() {
        p.accent_hover
    } else {
        p.accent
    };
    let track = lerp_color(off_track, on_track, t);
    let radius = egui::CornerRadius::same((rect.height() * 0.5) as u8);
    ui.painter()
        .rect(rect, radius, track, Stroke::NONE, StrokeKind::Inside);

    let knob_r = rect.height() * 0.5 - 3.0;
    let x = egui::lerp(
        (rect.left() + 3.0 + knob_r)..=(rect.right() - 3.0 - knob_r),
        t,
    );
    ui.painter().circle_filled(
        pos2(x, rect.center().y + 0.5),
        knob_r,
        p.shadow.gamma_multiply(0.5),
    );
    ui.painter()
        .circle_filled(pos2(x, rect.center().y), knob_r, p.text_on_accent);

    changed
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

/// Small square icon-less close button (an X drawn with two strokes).
pub fn close_button(ui: &mut Ui, p: &Palette, tooltip: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    let response = response.on_hover_text(tooltip);
    let hovered = response.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter()
            .rect_filled(rect, Metrics::RADIUS_SM_C, p.bg_hover);
    }
    let color = if hovered {
        p.text_primary
    } else {
        p.text_muted
    };
    let c = rect.center();
    let s = 4.5;
    let stroke = Stroke::new(1.5, color);
    ui.painter()
        .line_segment([pos2(c.x - s, c.y - s), pos2(c.x + s, c.y + s)], stroke);
    ui.painter()
        .line_segment([pos2(c.x + s, c.y - s), pos2(c.x - s, c.y + s)], stroke);
    response
}

/// Uppercase-style small section caption used above grouped content.
pub fn section_label(ui: &mut Ui, p: &Palette, text: &str) {
    ui.label(RichText::new(text).size(11.5).strong().color(p.text_muted));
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

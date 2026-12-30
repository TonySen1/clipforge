//! Common surfaces and spacing for the settings and about dialogs.
use crate::theme::{Metrics, Palette};
use crate::widgets::controls::close_button;
use egui::{vec2, Align, Frame, Id, Layout, Margin, Modal, RichText, Stroke, Ui};

pub(super) fn modal(id: Id, p: &Palette) -> Modal {
    let frame = Frame::new()
        .fill(p.bg_elevated)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(Metrics::RADIUS_LG_C)
        .inner_margin(Margin::symmetric(22, 18))
        .shadow(egui::epaint::Shadow {
            offset: [0, 12],
            blur: 36,
            spread: 0,
            color: p.shadow,
        });
    Modal::new(id).frame(frame).backdrop_color(p.scrim_modal)
}

pub(super) fn header(ui: &mut Ui, p: &Palette, title: &str, close: &str) -> bool {
    ui.set_width(520.0);
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(title)
                .size(18.0)
                .strong()
                .color(p.text_primary),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            clicked = close_button(ui, p, close).clicked();
        });
    });
    ui.add_space(12.0);
    clicked
}

/// Inset surface that groups related rows.
pub(super) fn card(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(p.bg_panel)
        .stroke(Stroke::new(1.0, p.divider))
        .corner_radius(Metrics::RADIUS_MD_C)
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            add(ui);
        });
}

pub(super) fn simple_row(ui: &mut Ui, p: &Palette, title: &str, control: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), Metrics::CONTROL_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.label(RichText::new(title).size(13.5).color(p.text_primary));
            ui.with_layout(Layout::right_to_left(Align::Center), control);
        },
    );
}

pub(super) fn row_divider(ui: &mut Ui, p: &Palette) {
    divider_with_spacing(ui, p, 11.);
}

pub(super) fn divider_with_spacing(ui: &mut Ui, p: &Palette, spacing: f32) {
    ui.add_space(spacing);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, p.divider);
    ui.add_space(spacing);
}

/// Shared look for the editable fields so they match the segmented track.
pub(super) fn field_style(ui: &mut Ui, p: &Palette) {
    let w = &mut ui.style_mut().visuals.widgets;
    for state in [&mut w.inactive, &mut w.hovered, &mut w.active] {
        state.bg_fill = p.bg_sunken;
        state.weak_bg_fill = p.bg_sunken;
        state.fg_stroke = Stroke::new(1.0, p.text_primary);
        state.corner_radius = Metrics::RADIUS_SM_C;
    }
    w.inactive.bg_stroke = Stroke::new(1.0, p.divider);
    w.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
    w.active.bg_stroke = Stroke::new(1.0, p.accent);
    ui.style_mut().visuals.selection.stroke = Stroke::new(1.0, p.accent);
    ui.spacing_mut().interact_size.y = 30.0;
    ui.spacing_mut().button_padding = vec2(10.0, 5.0);
}

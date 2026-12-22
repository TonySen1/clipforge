//! Brand lockup shown in the toolbar and about dialog.

use crate::theme::Palette;
use egui::{load::SizedTexture, Image, RichText, TextureHandle, Ui};

pub fn brand(ui: &mut Ui, p: &Palette, mark: Option<&TextureHandle>, title: &str, tagline: &str) {
    ui.horizontal_centered(|ui| {
        let compact = tagline.is_empty();
        ui.spacing_mut().item_spacing.x = if compact { 8.0 } else { 10.0 };
        if let Some(tex) = mark {
            let side = if compact { 24.0 } else { 32.0 };
            let radius = if compact { 6 } else { 7 };
            ui.add(
                Image::from_texture(SizedTexture::new(tex.id(), egui::vec2(side, side)))
                    .corner_radius(egui::CornerRadius::same(radius)),
            );
        }
        if compact {
            ui.label(
                RichText::new(title)
                    .size(14.5)
                    .strong()
                    .color(p.text_primary),
            );
        } else {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(
                    RichText::new(title)
                        .size(15.5)
                        .strong()
                        .color(p.text_primary),
                );
                ui.label(RichText::new(tagline).size(11.0).color(p.text_muted));
            });
        }
    });
}

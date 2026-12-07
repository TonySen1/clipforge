//! Brand lockup shown in the toolbar and about dialog.

use crate::theme::Palette;
use egui::{load::SizedTexture, Image, RichText, TextureHandle, Ui};

pub fn brand(ui: &mut Ui, p: &Palette, mark: Option<&TextureHandle>, title: &str, tagline: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        if let Some(tex) = mark {
            let size = egui::vec2(32.0, 32.0);
            ui.add(
                Image::from_texture(SizedTexture::new(tex.id(), size))
                    .corner_radius(egui::CornerRadius::same(7)),
            );
        }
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
    });
}

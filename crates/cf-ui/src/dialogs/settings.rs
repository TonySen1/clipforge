//! Settings dialog: grouped cards of "label + description | control" rows,
//! applied immediately.

use super::layout::{card, field_style, header, modal, row_divider, simple_row};
use crate::i18n::tr;
use crate::theme::{Metrics, Palette};
use crate::widgets::controls::{primary_button, section_label, segmented, toggle_switch};
use cf_core::{CaptureFormat, Locale, Preferences};
use egui::{vec2, Align, Context, Id, Layout, Margin, RichText, ScrollArea, Ui};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SettingsAction {
    None,
    Close,
    Changed,
}

pub fn show(ctx: &Context, p: &Palette, prefs: &mut Preferences) -> SettingsAction {
    let before = prefs.clone();
    let mut close = false;

    // Fit the body to the window so the dialog normally needs no scrollbar;
    // only very short windows fall back to scrolling.
    let max_body = (ctx.content_rect().height() - 190.0).clamp(180.0, 600.0);

    let response = modal(Id::unique("clipforge_settings"), p).show(ctx, |ui| {
        close = header(ui, p, &tr("settings.title"), &tr("settings.close"));

        // --- body ---------------------------------------------------
        ScrollArea::vertical()
            .max_height(max_body)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;

                section_label(ui, p, &tr("settings.general"));
                card(ui, p, |ui| {
                    row(
                        ui,
                        p,
                        &tr("settings.language"),
                        &tr("settings.language_hint"),
                        200.0,
                        |ui| {
                            let options: Vec<_> = Locale::ALL
                                .iter()
                                .map(|l| (*l, tr(l.i18n_key()).to_string()))
                                .collect();
                            segmented(ui, p, &mut prefs.locale, &options);
                        },
                    );
                    row_divider(ui, p);

                    let hint = if prefs.arrow_by_seconds {
                        tr("settings.shift_frame").replace("{}", &prefs.arrow_seconds.to_string())
                    } else {
                        tr("settings.shift_second").to_string()
                    };
                    row(ui, p, &tr("settings.arrows"), &hint, 250.0, |ui| {
                        // Right-to-left: the seconds field sits at the far
                        // edge and only appears in "by seconds" mode.
                        if prefs.arrow_by_seconds {
                            number_field(ui, p, &mut prefs.arrow_seconds);
                        }
                        let options = [
                            (false, tr("settings.frame_step").to_string()),
                            (true, tr("settings.time_step").to_string()),
                        ];
                        segmented(ui, p, &mut prefs.arrow_by_seconds, &options);
                    });
                    row_divider(ui, p);

                    row(
                        ui,
                        p,
                        &tr("settings.selection_follows_playhead"),
                        &tr("settings.selection_follows_playhead_hint"),
                        60.0,
                        |ui| {
                            toggle_switch(ui, p, &mut prefs.selection_follows_playhead);
                        },
                    );
                });

                ui.add_space(10.0);
                section_label(ui, p, &tr("settings.export"));
                card(ui, p, |ui| {
                    row(
                        ui,
                        p,
                        &tr("settings.remove_gaps"),
                        &tr("settings.remove_gaps_hint"),
                        60.0,
                        |ui| {
                            toggle_switch(ui, p, &mut prefs.remove_gaps_on_export);
                        },
                    );
                });

                ui.add_space(10.0);
                section_label(ui, p, &tr("settings.capture"));
                card(ui, p, |ui| {
                    row(
                        ui,
                        p,
                        &tr("settings.capture_suffix"),
                        &tr("settings.capture_hint"),
                        170.0,
                        |ui| {
                            text_field(ui, p, &mut prefs.capture_suffix);
                        },
                    );
                    row_divider(ui, p);
                    simple_row(ui, p, &tr("settings.capture_format"), |ui| {
                        let options: Vec<_> = CaptureFormat::ALL
                            .iter()
                            .map(|f| (*f, f.label().to_string()))
                            .collect();
                        segmented(ui, p, &mut prefs.capture_format, &options);
                    });
                });
            });

        // --- footer -------------------------------------------------
        ui.add_space(16.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if primary_button(ui, p, tr("settings.done")).clicked() {
                close = true;
            }
        });
    });

    // Compare the whole preferences struct rather than listing fields: adding a
    // control used to need a matching line here, and forgetting it silently
    // dropped the change on close (which is how the capture settings first
    // shipped).
    if close || response.should_close() {
        SettingsAction::Close
    } else if *prefs != before {
        SettingsAction::Changed
    } else {
        SettingsAction::None
    }
}

/// One dialog row: title and description on the left, the control
/// vertically centred on the right. `reserve` is the width kept for the
/// control so long descriptions wrap instead of pushing it off the card.
fn row(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    hint: &str,
    reserve: f32,
    control: impl FnOnce(&mut Ui),
) {
    let full = ui.available_width();
    let left_w = (full - reserve - 16.0).max(140.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        let left =
            ui.allocate_ui_with_layout(vec2(left_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(left_w);
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(RichText::new(title).size(13.5).color(p.text_primary));

                ui.add(egui::Label::new(RichText::new(hint).size(11.5).color(p.text_muted)).wrap());
            });
        let height = left.response.rect.height().max(Metrics::CONTROL_HEIGHT);
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), height),
            Layout::right_to_left(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                control(ui);
            },
        );
    });
}

fn number_field(ui: &mut Ui, p: &Palette, value: &mut u32) {
    ui.scope(|ui| {
        field_style(ui, p);
        ui.add_sized(
            [72.0, 30.0],
            egui::DragValue::new(value)
                .range(1..=3600)
                .suffix(tr("settings.seconds")),
        );
    });
}

fn text_field(ui: &mut Ui, p: &Palette, value: &mut String) {
    ui.scope(|ui| {
        field_style(ui, p);
        ui.add(
            egui::TextEdit::singleline(value)
                .desired_width(150.0)
                .margin(Margin::symmetric(10, 7))
                .hint_text(cf_core::media::capture::DEFAULT_SUFFIX),
        );
    });
}

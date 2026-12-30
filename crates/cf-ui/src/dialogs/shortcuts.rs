//! Keyboard shortcut editor. Recording is local to this modal.
use super::layout::{card, divider_with_spacing, header, modal, simple_row};
use crate::i18n::tr;
use crate::shortcuts::{binding, label};
use crate::theme::Palette;
use crate::widgets::controls::{primary_button, subtle_button};
use cf_core::shortcuts::{ShortcutAction, ShortcutMap};
use egui::{vec2, Align, Context, Id, Layout, RichText, ScrollArea, Ui};

#[derive(Clone, Copy, Default)]
struct Recorder {
    target: Option<ShortcutAction>,
    conflict: Option<ShortcutAction>,
}

fn recorder_id() -> Id {
    Id::unique("shortcut_recorder")
}

pub fn recording(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<Recorder>(recorder_id()))
        .is_some_and(|r| r.target.is_some())
}

impl Recorder {
    fn capture(&mut self, ctx: &Context, map: &mut ShortcutMap) {
        let Some(action) = self.target else {
            return;
        };
        // Consume the recording before the modal sees Escape or a focused button sees Space.
        ctx.input_mut(|input| {
            input.events.retain(|event| match event {
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if self.target.is_some() => {
                    if *key == egui::Key::Escape {
                        *self = Self::default();
                    } else if let Some(key) = binding(*key, *modifiers) {
                        match map.set(action, key) {
                            Ok(()) => *self = Self::default(),
                            Err(other) => self.conflict = Some(other),
                        }
                    }
                    false
                }
                egui::Event::Key { .. } | egui::Event::Text(_) => false,
                _ => true,
            })
        });
    }

    fn draw(&mut self, ui: &mut Ui, p: &Palette, map: &mut ShortcutMap) {
        card(ui, p, |ui| {
            for action in ShortcutAction::ALL {
                if action != ShortcutAction::PlayPause {
                    divider_with_spacing(ui, p, 4.);
                }
                let active = self.target == Some(action);
                simple_row(ui, p, &label(action), |ui| {
                    let text = if active {
                        tr("shortcuts.record")
                    } else {
                        map.binding(action).to_string()
                    };
                    let button =
                        egui::Button::new(RichText::new(text).size(12.5).color(if active {
                            p.accent
                        } else {
                            p.text_primary
                        }))
                        .min_size(vec2(90., 26.))
                        .corner_radius(13.)
                        .fill(if active { p.accent_soft } else { p.bg_sunken })
                        .stroke(egui::Stroke::new(
                            1.,
                            if active { p.accent } else { p.border },
                        ));
                    let response = ui.add(button);
                    if response.clicked() {
                        response.surrender_focus();
                        self.target = Some(action);
                        self.conflict = None;
                    }
                });
                if active {
                    if let Some(other) = self.conflict {
                        ui.colored_label(
                            p.error,
                            tr("shortcuts.conflict").replace("{}", &label(other)),
                        );
                    }
                }
            }
        });
    }
}

/// Returns true when the dialog should close. Edits apply immediately.
pub fn show(ctx: &Context, p: &Palette, map: &mut ShortcutMap) -> bool {
    let mut recorder = ctx
        .data(|d| d.get_temp::<Recorder>(recorder_id()))
        .unwrap_or_default();
    recorder.capture(ctx, map);
    let mut close = false;
    let response = modal(Id::unique("clipforge_shortcuts"), p).show(ctx, |ui| {
        close = header(ui, p, &tr("shortcuts.title"), &tr("shortcuts.close"));
        ScrollArea::vertical()
            .max_height((ctx.content_rect().height() - 190.).clamp(180., 640.))
            .auto_shrink([false, true])
            .show(ui, |ui| recorder.draw(ui, p, map));
        ui.add_space(16.);
        ui.horizontal(|ui| {
            if subtle_button(ui, p, tr("shortcuts.reset")).clicked() {
                map.reset();
                recorder = Recorder::default();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if primary_button(ui, p, tr("shortcuts.done")).clicked() {
                    close = true;
                }
            });
        });
    });
    let closing = close || response.should_close();
    ctx.data_mut(|d| {
        if closing {
            d.remove::<Recorder>(recorder_id());
        } else {
            d.insert_temp(recorder_id(), recorder);
        }
    });
    closing
}

//! Export dialog: pick a destination, see the real cut points, then watch or
//! cancel the job.
//!
//! The drift warning is the important part of this dialog. A lossless cut can
//! only land on keyframes, so the UI shows what will *actually* be cut before
//! the user commits, instead of silently producing a different clip.

use super::layout::{card, field_style, header, modal, row_divider, simple_row};
use crate::i18n::tr;
use crate::theme::{Metrics, Palette};
use crate::widgets::controls::{
    primary_button, section_label, segmented, subtle_button, toggle_switch,
};
use cf_core::media::export::{
    format_drift, CompatReport, EncoderSpeed, ExportBlocker, ExportMode, LosslessPlan, PrecisePlan,
};
use cf_core::time::Time;
use egui::{Align, Context, Frame, Id, Margin, RichText, Stroke, Ui};

/// What the dialog asks the app to do.
#[derive(Clone, Debug, PartialEq)]
pub enum ExportAction {
    None,
    Close,
    Browse,
    Start,
    Cancel,
    /// Switch between lossless and precise.
    SetMode(ExportMode),
    /// Switch to precise because lossless was blocked by incompatible clips.
    SwitchToPrecise,
    /// The user finished editing the output path text.
    OutputEdited,
    /// The user pressed the format shortcut next to the path.
    SetContainer(crate::dialogs::export::ContainerChoice),
    /// The user picked how much effort the encoder spends per frame.
    SetSpeed(EncoderSpeed),
    /// Toggle remembering the last export directory as the default.
    SetRememberExportDir(bool),
}

/// Container picked from the extension buttons under the path field.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ContainerChoice {
    Mp4,
    Mkv,
    Mov,
    Webm,
}

impl ContainerChoice {
    pub const ALL: [Self; 4] = [Self::Mp4, Self::Mkv, Self::Mov, Self::Webm];

    pub fn label(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
            Self::Mov => "mov",
            Self::Webm => "webm",
        }
    }

    /// True when `path` already ends with this container's extension.
    pub fn matches(self, path: &std::path::Path) -> bool {
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.eq_ignore_ascii_case(self.label()))
            .unwrap_or(false)
    }

    /// Replaces the extension of `path`, keeping the stem.
    pub fn apply(self, path: &std::path::Path) -> std::path::PathBuf {
        let mut out = path.to_path_buf();
        out.set_extension(self.label());
        out
    }
}

/// Everything the dialog renders.
pub struct ExportDialogState<'a> {
    pub smart: &'a mut bool,
    pub smart_hint: &'a str,
    pub cover_hint: Option<&'a str>,
    pub chapters_hint: Option<&'a str>,
    pub cover_busy: bool,
    pub mode: ExportMode,
    pub plan: Option<&'a LosslessPlan>,
    pub precise: Option<&'a PrecisePlan>,
    pub blocker: Option<ExportBlocker>,
    /// Set when lossless is blocked by incompatible segments; the dialog offers
    /// a one-click switch to precise mode.
    pub compat: Option<&'a CompatReport>,
    pub output: Option<&'a std::path::Path>,
    /// Editable text for the output path. Separate from `output` because the
    /// user can type an invalid path; the app re-parses it after editing.
    pub output_text: &'a mut String,
    /// Whether future exports default to the last exported directory.
    pub remember_export_dir: bool,
    /// Present while a job runs.
    pub running: Option<RunningState>,
    /// Set after a failure so the dialog can show why.
    pub error: Option<&'a str>,
    /// Last lines of FFmpeg output, shown in a collapsible section.
    pub log_tail: Option<&'a str>,
}

#[derive(Clone, Debug, Default)]
pub struct RunningState {
    pub percent: f32,
    pub done: Time,
    pub total: Time,
    pub speed: Option<u32>,
    pub elapsed: std::time::Duration,
    pub cancelling: bool,
    pub stage: Option<&'static str>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExitAction {
    Pending,
    Continue,
    Abort,
}

pub fn confirm_exit(ctx: &Context, p: &Palette) -> ExitAction {
    let mut action = ExitAction::Pending;
    let response = modal(Id::unique("clipforge_export_exit"), p).show(ctx, |ui| {
        if header(
            ui,
            p,
            &tr("export.exit_title"),
            &tr("export.keep_exporting"),
        ) {
            action = ExitAction::Continue;
        }
        ui.label(RichText::new(tr("export.exit_message")).color(p.text_secondary));
        ui.add_space(18.0);
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if primary_button(ui, p, tr("export.keep_exporting")).clicked() {
                action = ExitAction::Continue;
            }
            let abort = RichText::new(tr("export.abort_exit")).color(p.error);
            if ui
                .add(egui::Button::new(abort).min_size(egui::vec2(0., Metrics::CONTROL_HEIGHT)))
                .clicked()
            {
                action = ExitAction::Abort;
            }
        });
    });
    if response.should_close()
        || (action == ExitAction::Pending && ctx.input(|i| i.key_pressed(egui::Key::Enter)))
    {
        ExitAction::Continue
    } else {
        action
    }
}

pub fn show(ctx: &Context, p: &Palette, state: &mut ExportDialogState<'_>) -> ExportAction {
    let mut action = ExportAction::None;
    let response = modal(Id::unique("clipforge_export"), p).show(ctx, |ui| {
        if let Some(running) = &state.running {
            let title = if running.cancelling {
                tr("export.cancelling")
            } else {
                tr("export.exporting")
            };
            // Closing the progress view hides it without cancelling the job.
            if header(ui, p, &title, &tr("export.hide")) {
                action = ExportAction::Close;
            }
            card(ui, p, |ui| running_body(ui, p, running));
        } else {
            if header(ui, p, &tr("export.title"), &tr("export.close")) {
                action = ExportAction::Close;
            }
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 162.0).clamp(180.0, 600.0))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    setup_body(ui, p, state, &mut action);
                });
        }
        ui.add_space(16.0);
        footer(ui, p, state, &mut action);
    });
    if response.should_close() && state.running.is_none() {
        return ExportAction::Close;
    }
    action
}

fn setup_body(
    ui: &mut Ui,
    p: &Palette,
    state: &mut ExportDialogState<'_>,
    action: &mut ExportAction,
) {
    section_label(ui, p, &tr("export.output"));
    card(ui, p, |ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), 30.0),
            egui::Layout::right_to_left(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if subtle_button(ui, p, tr("export.browse")).clicked() {
                    *action = ExportAction::Browse;
                }
                // Let the localized button size itself first, then fill the remaining width.
                field_style(ui, p);
                let response = ui.add_sized(
                    [ui.available_width(), 30.0],
                    egui::TextEdit::singleline(state.output_text)
                        .align(egui::Align2::LEFT_CENTER)
                        .hint_text(tr("export.no_output"))
                        .margin(Margin::symmetric(10, 7)),
                );
                if *action == ExportAction::None
                    && (response.lost_focus()
                        || (response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))))
                {
                    *action = ExportAction::OutputEdited;
                }
            },
        );
        row_divider(ui, p);
        simple_row(ui, p, &tr("export.container"), |ui| {
            let mut selected = ContainerChoice::ALL
                .into_iter()
                .find(|c| state.output.is_some_and(|path| c.matches(path)));
            let options = ContainerChoice::ALL.map(|c| (Some(c), c.label().to_ascii_uppercase()));
            if segmented(ui, p, &mut selected, &options) {
                if let Some(choice) = selected {
                    *action = ExportAction::SetContainer(choice);
                }
            }
        });
        row_divider(ui, p);
        toggle_row(
            ui,
            p,
            &tr("export.remember_dir"),
            &tr(if state.remember_export_dir {
                "export.remember_dir_on"
            } else {
                "export.remember_dir_off"
            }),
            state.remember_export_dir,
            |next| *action = ExportAction::SetRememberExportDir(next),
        );
    });

    ui.add_space(10.0);
    section_label(ui, p, &tr("export.mode"));
    card(ui, p, |ui| {
        simple_row(ui, p, &tr("export.mode"), |ui| {
            let mut mode = state.mode;
            let modes = ExportMode::ALL.map(|m| (m, tr(m.i18n_key())));
            if segmented(ui, p, &mut mode, &modes) {
                *action = ExportAction::SetMode(mode);
            }
        });
        ui.add_space(6.0);
        ui.label(
            RichText::new(tr(state.mode.hint_key()))
                .size(11.5)
                .color(p.text_muted),
        );
        if let (ExportMode::Precise, Some(plan)) = (state.mode, state.precise) {
            row_divider(ui, p);
            simple_row(ui, p, &tr("export.speed_label"), |ui| {
                let mut speed = plan.settings.speed;
                let options = EncoderSpeed::ALL.map(|s| (s, tr(s.i18n_key())));
                if segmented(ui, p, &mut speed, &options) {
                    *action = ExportAction::SetSpeed(speed);
                }
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new(tr(plan.settings.speed.hint_key()))
                    .size(11.5)
                    .color(p.text_muted),
            );
            row_divider(ui, p);
            let hint = if *state.smart {
                state.smart_hint.to_owned()
            } else {
                tr("smart.off")
            };
            toggle_row(ui, p, &tr("smart.title"), &hint, *state.smart, |value| {
                *state.smart = value
            });
        }
        if let Some(hint) = state.cover_hint {
            row_divider(ui, p);
            ui.label(RichText::new(hint).color(p.text_secondary).size(12.0));
        }
        if let Some(hint) = state.chapters_hint {
            row_divider(ui, p);
            ui.label(RichText::new(hint).color(p.text_secondary).size(12.0));
        }
    });

    ui.add_space(10.0);
    match (state.mode, state.plan, state.precise) {
        (ExportMode::Lossless, Some(plan), _) => plan_body(ui, p, plan),
        (ExportMode::Precise, _, Some(plan)) => precise_body(ui, p, plan),
        _ if state.blocker.is_none() => {
            ui.label(
                RichText::new(tr("export.no_selection"))
                    .size(12.0)
                    .color(p.text_muted),
            );
        }
        _ => {}
    }

    if let Some(blocker) = &state.blocker {
        ui.add_space(10.0);
        Frame::new()
            .fill(p.bg_sunken)
            .stroke(Stroke::new(1.0, p.error))
            .corner_radius(Metrics::RADIUS_MD_C)
            .inner_margin(Margin::symmetric(16, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(tr("export.cannot_export"))
                        .size(11.5)
                        .strong()
                        .color(p.error),
                );
                ui.label(
                    RichText::new(tr(blocker.i18n_key()))
                        .size(12.0)
                        .color(p.text_secondary),
                );

                let details = blocker.details();
                if !details.is_empty() {
                    ui.add_space(4.0);
                    for line in details.iter().take(6) {
                        ui.label(
                            RichText::new(line)
                                .size(12.0)
                                .monospace()
                                .color(p.text_muted),
                        );
                    }
                    if details.len() > 6 {
                        ui.label(
                            RichText::new(format!("+{}", details.len() - 6))
                                .size(12.0)
                                .color(p.text_muted),
                        );
                    }
                }

                // The incompatibility card is the one place where a different
                // mode is a genuine fix, so offer it inline.
                if matches!(
                    blocker,
                    ExportBlocker::IncompatibleSegments(_) | ExportBlocker::TimelineHasGaps
                ) && state.mode == ExportMode::Lossless
                {
                    ui.add_space(8.0);
                    if subtle_button(ui, p, tr("export.switch_precise")).clicked() {
                        *action = ExportAction::SwitchToPrecise;
                    }
                }
            });
    }

    if let Some(error) = state.error {
        ui.add_space(10.0);
        Frame::new()
            .fill(p.bg_sunken)
            .stroke(Stroke::new(1.0, p.error))
            .corner_radius(Metrics::RADIUS_MD_C)
            .inner_margin(Margin::symmetric(16, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(tr("export.failed"))
                        .size(11.5)
                        .strong()
                        .color(p.error),
                );
                ui.label(
                    RichText::new(error)
                        .size(11.5)
                        .monospace()
                        .color(p.text_secondary),
                );
            });
    }

    if let Some(log) = state.log_tail {
        if !log.is_empty() {
            ui.add_space(8.0);
            egui::CollapsingHeader::new(
                RichText::new(tr("export.details"))
                    .size(12.0)
                    .color(p.text_muted),
            )
            .id_salt("export_log")
            .show(ui, |ui| {
                Frame::new()
                    .fill(p.bg_sunken)
                    .corner_radius(Metrics::RADIUS_XS_C)
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("export_log_scroll")
                            .max_height(110.0)
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(log)
                                        .size(12.0)
                                        .monospace()
                                        .color(p.text_muted),
                                );
                            });
                    });
            });
        }
    }
}

fn toggle_row(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    hint: &str,
    current: bool,
    on_change: impl FnOnce(bool),
) {
    let full = ui.available_width();
    let left_w = (full - 56.0).max(160.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let left = ui.allocate_ui_with_layout(
            egui::vec2(left_w, 0.0),
            egui::Layout::top_down(Align::Min),
            |ui| {
                ui.set_width(left_w);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(title).size(13.5).color(p.text_primary));
                ui.add(egui::Label::new(RichText::new(hint).size(11.5).color(p.text_muted)).wrap());
            },
        );
        let height = left.response.rect.height().max(Metrics::CONTROL_HEIGHT);
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), height),
            egui::Layout::right_to_left(Align::Center),
            |ui| {
                let mut value = current;
                if toggle_switch(ui, p, &mut value) {
                    on_change(value);
                }
            },
        );
    });
}

fn summary_card(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    fields: &[(&'static str, String)],
    note: Option<(&str, Option<String>)>,
) {
    section_label(ui, p, title);
    card(ui, p, |ui| {
        ui.columns(fields.len(), |cols| {
            for (col, (key, value)) in cols.iter_mut().zip(fields) {
                col.label(RichText::new(tr(key)).size(11.5).color(p.text_muted));
                col.add_space(4.0);
                col.label(
                    RichText::new(value)
                        .size(13.0)
                        .monospace()
                        .color(p.text_primary),
                );
            }
        });
        if let Some((headline, detail)) = note {
            row_divider(ui, p);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (dot_rect, _) =
                    ui.allocate_exact_size(egui::vec2(7.0, 14.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(dot_rect.center(), 3.0, p.warning);
                ui.label(RichText::new(headline).size(12.0).strong().color(p.warning));
                if let Some(detail) = detail {
                    ui.label(
                        RichText::new(detail)
                            .size(11.5)
                            .monospace()
                            .color(p.text_secondary),
                    );
                }
            });
        }
    });
}

fn plan_body(ui: &mut Ui, p: &Palette, plan: &LosslessPlan) {
    let drifted = plan.start_drift.micros() != 0 || plan.end_drift.micros() != 0;
    let drift_headline = tr("export.drift_warning");
    let drift_detail = drifted.then(|| {
        format!(
            "{} {}   {} {}",
            tr("export.drift_in"),
            format_drift(plan.start_drift),
            tr("export.drift_out"),
            format_drift(plan.end_drift),
        )
    });
    if plan.cuts.len() > 1 {
        summary_card(
            ui,
            p,
            &tr("export.cut_points"),
            &[
                ("export.segments", plan.cuts.len().to_string()),
                ("export.real_duration", plan.real_duration.to_string()),
                (
                    "export.total_drift",
                    format_drift(plan.end_drift.saturating_sub(plan.start_drift)),
                ),
            ],
            drifted.then_some((drift_headline.as_str(), drift_detail)),
        );
        return;
    }
    summary_card(
        ui,
        p,
        &tr("export.cut_points"),
        &[
            ("export.real_in", plan.real_start.to_string()),
            ("export.real_out", plan.real_end.to_string()),
            ("export.real_duration", plan.real_duration.to_string()),
        ],
        drifted.then_some((drift_headline.as_str(), drift_detail)),
    );
}

fn precise_body(ui: &mut Ui, p: &Palette, plan: &PrecisePlan) {
    let has_gaps = plan.pieces.iter().any(|piece| piece.is_gap());
    let gaps_headline = tr("export.gaps_filled");
    summary_card(
        ui,
        p,
        &tr("export.precise_summary"),
        &[
            ("export.real_duration", plan.duration.to_string()),
            (
                "media.resolution",
                format!("{} × {}", plan.width, plan.height),
            ),
            (
                "media.frame_rate",
                format!("{} fps", trim_fps(plan.frame_rate.fps())),
            ),
            ("export.segments", plan.pieces.len().to_string()),
        ],
        has_gaps.then_some((gaps_headline.as_str(), None)),
    );
}

fn trim_fps(fps: f64) -> String {
    if (fps - fps.round()).abs() < 0.001 {
        format!("{}", fps.round() as i64)
    } else {
        format!("{fps:.3}")
    }
}

impl RunningState {
    pub fn label(&self) -> String {
        if self.cancelling {
            tr("export.cancelling")
        } else {
            format!("{} {:.0}%", tr("export.progress_label"), self.percent)
        }
    }

    pub fn status(&self) -> String {
        format!("{}  ·  {}", self.label(), format_elapsed(self.elapsed))
    }
}

fn format_elapsed(elapsed: std::time::Duration) -> String {
    let total_secs = elapsed.as_secs();
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

fn running_body(ui: &mut Ui, p: &Palette, running: &RunningState) {
    ui.horizontal(|ui| {
        if let Some(key) = running.stage {
            ui.label(tr(key));
        }
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format_elapsed(running.elapsed))
                    .size(12.0)
                    .monospace()
                    .color(p.text_secondary),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(tr("export.elapsed"))
                    .size(12.0)
                    .color(p.text_muted),
            );
        });
    });
    ui.add_space(6.0);
    crate::widgets::progress::striped_progress(ui, p, running.percent / 100.0, 14.0);

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{} / {}", running.done, running.total))
                .size(12.0)
                .monospace()
                .color(p.text_secondary),
        );

        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if let Some(speed) = running.speed {
                ui.label(
                    RichText::new(format!("{speed}x"))
                        .size(12.0)
                        .monospace()
                        .color(p.text_muted),
                );
                ui.add_space(8.0);
            }
            ui.label(
                RichText::new(format!("{:.0}%", running.percent))
                    .size(12.0)
                    .monospace()
                    .color(p.accent),
            );
        });
    });
}

fn footer(ui: &mut Ui, p: &Palette, state: &ExportDialogState<'_>, action: &mut ExportAction) {
    let running = state.running.is_some();
    // A zero-height row keeps the buttons at their natural height. A plain
    // `ui.with_layout` would take all the space left in the parent, which
    // matters after switching from the tall setup page to the short running
    // page: the modal would keep the old height and show a large blank gap.
    let row = egui::vec2(ui.available_width(), 0.0);
    ui.allocate_ui_with_layout(row, egui::Layout::right_to_left(Align::Center), |ui| {
        if !running {
            // Each mode has its own plan; the lossless plan is absent in
            // precise mode, so checking only `plan` would keep the button
            // disabled forever.
            let has_plan = match state.mode {
                ExportMode::Lossless => state.plan.is_some(),
                ExportMode::Precise => state.precise.is_some(),
            };
            let can_start =
                !state.cover_busy && has_plan && state.blocker.is_none() && state.output.is_some();
            ui.add_enabled_ui(can_start, |ui| {
                if primary_button(ui, p, tr("export.start")).clicked() {
                    *action = ExportAction::Start;
                }
            });
        }

        if let Some(progress) = &state.running {
            if primary_button(ui, p, tr("export.hide")).clicked() {
                *action = ExportAction::Close;
            }
            if !progress.cancelling && subtle_button(ui, p, tr("export.cancel")).clicked() {
                *action = ExportAction::Cancel;
            }
        } else if subtle_button(ui, p, tr("export.close")).clicked() {
            *action = ExportAction::Close;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::format_elapsed;
    use std::time::Duration;

    #[test]
    fn format_elapsed_under_one_hour() {
        assert_eq!(format_elapsed(Duration::ZERO), "00:00");
        assert_eq!(format_elapsed(Duration::from_secs(9)), "00:09");
        assert_eq!(format_elapsed(Duration::from_secs(65)), "01:05");
        assert_eq!(format_elapsed(Duration::from_secs(3599)), "59:59");
    }

    #[test]
    fn format_elapsed_one_hour_or_more() {
        assert_eq!(format_elapsed(Duration::from_secs(3600)), "01:00:00");
        assert_eq!(format_elapsed(Duration::from_secs(3661)), "01:01:01");
    }
}

//! About dialog: identity, license and engine information.

use super::layout::{card, header, modal, row_divider, simple_row};
use crate::fonts::FontSource;
use crate::i18n::tr;
use crate::icons::{Icon, IconSet};
use crate::theme::Palette;
use crate::widgets::controls::{icon_button, primary_button, subtle_button};
use egui::{
    load::SizedTexture, vec2, Align, Context, Id, Image, Layout, RichText, TextureHandle, Ui,
};

/// Where the repository button points. Kept next to the dialog so the link and
/// the About copy cannot drift apart.
pub const REPOSITORY_URL: &str = "https://github.com/TonySen1/clipforge";

#[derive(Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    Current,
    Failed,
    Available(String),
    Downloading(u8),
    InstallerOpen,
    DownloadFailed(String, &'static str),
}

impl UpdateStatus {
    pub fn message(&self) -> Option<String> {
        match self {
            Self::Available(tag) => Some(tr("update.available").replace("{}", tag)),
            Self::Downloading(percent) => {
                Some(tr("update.progress").replace("{}", &percent.to_string()))
            }
            Self::InstallerOpen => Some(tr("update.opened")),
            Self::DownloadFailed(_, key) => Some(tr("update.retry").replace("{}", &tr(key))),
            _ => None,
        }
    }
}

pub enum Action {
    Close,
    Check,
    Download,
}

pub fn show(
    ctx: &Context,
    p: &Palette,
    logo: Option<&TextureHandle>,
    icons: &IconSet,
    version: &str,
    font: FontSource,
    update: &UpdateStatus,
) -> Option<Action> {
    let mut action = None;

    let response = modal(Id::unique("clipforge_about"), p).show(ctx, |ui| {
        if header(ui, p, &tr("about.title"), &tr("about.close")) {
            action = Some(Action::Close);
        }
        ui.spacing_mut().item_spacing.y = 6.0;
        card(ui, p, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                if let Some(tex) = logo {
                    ui.add(Image::from_texture(SizedTexture::new(
                        tex.id(),
                        vec2(56.0, 56.0),
                    )));
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            RichText::new(tr("about.version"))
                                .size(13.5)
                                .color(p.text_primary),
                        );
                        ui.hyperlink_to(
                            RichText::new(version).size(13.5).color(p.accent),
                            REPOSITORY_URL,
                        );
                        if icon_button(ui, p, icons, Icon::Github, REPOSITORY_URL, false, true)
                            .clicked()
                        {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(REPOSITORY_URL));
                        }
                    });
                    ui.label(
                        RichText::new(tr("about.description"))
                            .size(12.0)
                            .color(p.text_secondary),
                    );
                });
            });
        });

        ui.add_space(10.0);
        card(ui, p, |ui| {
            info_row(ui, p, &tr("about.license"), &tr("about.license_value"));
            row_divider(ui, p);
            info_row(ui, p, &tr("about.ffmpeg"), &tr("about.ffmpeg_value"));
            row_divider(ui, p);
            info_row(ui, p, &tr("about.font"), font.label());
        });

        ui.add_space(16.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if primary_button(ui, p, tr("about.close")).clicked() {
                action = Some(Action::Close);
            }
            let (key, next) = match update {
                UpdateStatus::Available(_) | UpdateStatus::DownloadFailed(..) => {
                    ("update.download", Some(Action::Download))
                }
                UpdateStatus::Checking => ("update.checking", None),
                UpdateStatus::Downloading(_) => ("update.downloading", None),
                UpdateStatus::InstallerOpen => ("update.download", None),
                _ => ("update.check", Some(Action::Check)),
            };
            let button = ui
                .add_enabled_ui(next.is_some(), |ui| subtle_button(ui, p, tr(key)))
                .inner;
            if button.clicked() {
                action = next;
            } else if matches!(next, Some(Action::Download)) {
                button.on_hover_text(tr("update.hint"));
            }
            let status = match update {
                UpdateStatus::Current => Some((tr("update.current"), p.success)),
                UpdateStatus::Failed => Some((tr("update.failed"), p.error)),
                UpdateStatus::DownloadFailed(_, key) => Some((tr(key), p.error)),
                _ => update.message().map(|text| (text, p.text_secondary)),
            };
            if let Some((text, color)) = status {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(color)).wrap());
                });
            }
        });
    });
    if response.should_close() {
        Some(Action::Close)
    } else {
        action
    }
}

fn info_row(ui: &mut Ui, p: &Palette, label: &str, value: &str) {
    simple_row(ui, p, label, |ui| {
        ui.label(RichText::new(value).size(12.5).color(p.text_secondary));
    });
}

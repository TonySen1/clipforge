//! Application shell: window layout, state and action handling.
//!
//! P1 adds the import pipeline (FFmpeg discovery, probing, keyframe indexing)
//! and the media/metadata panels. Preview playback arrives in P2.

use crate::export::{ExportEvent, ExportJob, ExportWorker, JobSource};
use crate::import::{EngineInfo, ImportEvent, ImportWorker};
use crate::preview::{PreviewRequest, PreviewWorker};
use cf_core::media::export::{
    analyze_smart_cut, check_compat, only_segments, plan_precise, resolve_export_chapters,
    timeline_pieces, CompatReport, EncoderSpeed, ExportChapter, ExportMode, ExportRange,
    PreciseSettings,
};
use cf_core::media::preview::SeekMode;
use cf_core::{CoreError, History, MergeOutcome, Preferences, ThemeMode, TrimEdge};
use cf_ui::dialogs::export::{self, ExportAction, ExportDialogState, RunningState};
use cf_ui::dialogs::{about, settings, shortcuts};
use cf_ui::fonts::FontSource;
use cf_ui::i18n::{self, tr};
use cf_ui::theme::{self, Metrics, Palette};
use cf_ui::widgets::timeline::{ChapterDragState, DragEdge, DragState};
use cf_ui::widgets::transport::EditAvailability;
use cf_ui::widgets::{self, TransportAction};
use eframe::CreationContext;
use egui::{Align, CentralPanel, Context, Frame, Layout, Margin, Panel, Stroke, TextureHandle, Ui};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Status-bar content. Stores keys rather than translated text so a locale
/// switch re-renders the message in the new language.
#[derive(Clone, Debug, PartialEq, Eq)]
enum StatusMessage {
    Ready,
    ClipNotice(&'static str),
    SettingsSaved,
    Importing(String),
    Imported(String),
    ImportFailed(String),
    EngineMissing,
    EditFailed(String),
    Undone(&'static str),
    Redone(&'static str),
    Exported(String),
    ExportFailed(String),
    ExportCancelled,
    Captured(String),
    CaptureFailed(String),
    ChapterAdded(String),
    ChaptersGenerated(usize),
    ChaptersCopied(usize),
}

impl StatusMessage {
    fn text(&self) -> String {
        match self {
            Self::ClipNotice(key) => tr(key),
            Self::Ready => tr("status.ready"),
            Self::SettingsSaved => tr("settings.saved"),
            Self::Importing(name) => format!("{}: {name}", tr("status.importing")),
            Self::Imported(name) => format!("{}: {name}", tr("status.imported")),
            Self::ImportFailed(detail) => format!("{}: {detail}", tr("status.import_failed")),
            Self::EngineMissing => tr("status.engine_missing").to_string(),
            Self::EditFailed(detail) => format!("{}: {detail}", tr("status.edit_failed")),
            Self::Undone(label) => format!("{}: {}", tr("status.undone"), tr(label)),
            Self::Redone(label) => format!("{}: {}", tr("status.redone"), tr(label)),
            Self::Exported(path) => format!("{}: {path}", tr("status.exported")),
            Self::ExportFailed(detail) => {
                format!("{}: {detail}", tr("status.export_failed"))
            }
            Self::ExportCancelled => tr("status.export_cancelled").to_string(),
            Self::Captured(name) => format!("{}: {name}", tr("status.captured")),
            Self::CaptureFailed(detail) => {
                format!("{}: {detail}", tr("status.capture_failed"))
            }
            Self::ChapterAdded(title) => format!("{}: {title}", tr("status.chapter_added")),
            Self::ChaptersGenerated(count) => {
                tr("status.chapters_generated").replace("{}", &count.to_string())
            }
            Self::ChaptersCopied(count) => {
                tr("status.chapters_copied").replace("{}", &count.to_string())
            }
        }
    }

    /// Failures stay on screen until replaced; confirmations fade.
    fn sticky(&self) -> bool {
        matches!(
            self,
            Self::ImportFailed(_)
                | Self::EngineMissing
                | Self::EditFailed(_)
                | Self::ExportFailed(_)
                | Self::CaptureFailed(_)
        )
    }

    fn is_error(&self) -> bool {
        matches!(
            self,
            Self::ImportFailed(_)
                | Self::EngineMissing
                | Self::EditFailed(_)
                | Self::ExportFailed(_)
                | Self::CaptureFailed(_)
        )
    }
}

pub struct ClipForgeApp {
    prefs: Preferences,
    #[cfg(test)]
    test_prefs_path: Option<PathBuf>,
    palette: Palette,
    font: FontSource,

    icons: cf_ui::icons::IconSet,

    logo_light: Option<TextureHandle>,
    logo_dark: Option<TextureHandle>,
    /// Transparent-background mark for the toolbar; works on both themes.
    mark: Option<TextureHandle>,

    settings_open: bool,
    shortcuts_open: bool,
    about_open: bool,

    status: StatusMessage,
    status_until: Option<Instant>,

    system_dark: bool,
    sync_native_theme: bool,
    last_theme_check: Instant,
    /// Last observed `pixels_per_point`, used to resync `MinInnerSize` after
    /// monitor DPI or zoom changes.
    last_pixels_per_point: Option<f32>,
    last_client_size: Option<egui::Vec2>,

    // --- P1: media ------------------------------------------------------
    importer: ImportWorker,
    engine: Option<EngineInfo>,
    engine_error: Option<Arc<CoreError>>,
    /// The editable document: sources, tracks, clips and the timeline playhead.
    project: cf_core::Project,
    /// Clip last clicked, drawn with a selection highlight.
    selected_clip: Option<cf_core::ClipId>,
    // The primary clip is also the anchor for Shift selection.
    secondary_clips: BTreeSet<cf_core::ClipId>,
    marquee: Option<widgets::timeline::Marquee>,
    clip_clipboard: Option<Vec<cf_core::Clip>>,
    /// Which source the preview worker is currently pointed at.
    preview_source: Option<cf_core::SourceId>,
    /// Horizontal scroll and zoom of the timeline.
    timeline_view: cf_ui::widgets::timeline_view::TimelineView,
    /// Names of files currently being probed, shown as a loading hint.
    pending_imports: Vec<String>,
    import_frame: Option<(crate::import::Timing, Instant)>,

    // --- P2: preview ----------------------------------------------------
    preview: PreviewWorker,
    /// Current frame texture. Recreated when the frame size changes.
    frame_texture: Option<TextureHandle>,
    frame_aspect: f32,
    samples: crate::preview::Samples,
    /// Bumped on every request so stale frames can be dropped.
    preview_generation: u64,
    /// Generation the UI is currently waiting for; `None` means idle.
    awaiting: Option<u64>,
    /// True while the transport is in playback (not scrubbing).
    playing_preview: bool,
    playback: Option<crate::preview::Playback>,
    deferred_seek: Option<(Instant, PreviewRequest)>,
    strip_texture: Option<TextureHandle>,
    shown_strip: Option<(cf_core::SourceId, usize)>,
    /// Auto-scroll the timeline so the playhead stays visible.
    follow_playhead: bool,
    /// Follow sequence length and panel width until the user zooms manually.
    fit_timeline: bool,

    // --- P4: editing ----------------------------------------------------
    history: History,
    /// In-flight clip drag; nothing is written until the pointer is released.
    drag: Option<cf_ui::widgets::timeline::DragState>,
    /// Project snapshot taken when the drag started, for a single undo step.
    drag_before: Option<cf_core::Project>,
    /// In-flight chapter marker drag.
    chapter_drag: Option<ChapterDragState>,
    /// Project snapshot taken when a chapter drag started.
    chapter_drag_before: Option<cf_core::Project>,
    /// Active inline chapter title draft `(chapter_id, buffer)`.
    chapter_edit: Option<(cf_core::ChapterId, String)>,
    /// True while the user is dragging the playhead on the ruler.
    scrubbing: bool,
    /// True if playback was active when a ruler scrub started, so releasing
    /// the pointer resumes playback from the new position.
    resume_after_scrub: bool,
    /// Inline editor state for the transport bar's playhead timecode.
    timecode_edit: cf_ui::widgets::TimecodeEditState,
    /// Accumulated mouse wheel / trackpad deltas over the preview viewport.
    preview_wheel: PreviewWheel,

    // --- audio ----------------------------------------------------------
    audio: crate::audio::AudioEngine,
    /// Background decoder for the preview audio chunks.
    audio_worker: crate::audio::AudioWorker,
    /// Coalesce slider changes until the pointer is released.
    audio_prefs_dirty: bool,
    /// Bumped whenever the queued audio is dropped (seek, source change), so
    /// decode results from the previous position are ignored.
    audio_generation: u64,
    /// End of the timeline span audio has been queued or requested for.
    /// Prefetch continues from here, keeping chunks contiguous.
    audio_ahead_until: Option<cf_core::Time>,
    audio_pending: bool,
    /// Source the queued audio was decoded from, so resuming after an edit
    /// cannot play PCM belonging to a different file.
    audio_source: Option<cf_core::SourceId>,
    /// True once the first frame of this playback run is on screen. Audio waits
    /// for it so sound never runs ahead of the picture after a seek.
    playback_frame_shown: bool,

    // --- capture --------------------------------------------------------
    /// Paths written this session, so a second capture never reuses a name
    /// even before the filesystem reports the first one.
    captured_paths: Vec<PathBuf>,
    cover: Option<(crate::cover::Attachment, TextureHandle)>,
    cover_pending: Option<std::sync::mpsc::Receiver<Result<crate::cover::Snapshot, String>>>,
    cover_removed: bool,

    // --- update check ---------------------------------------------------
    /// Receiver from the one-shot GitHub release check.
    update_rx: Option<std::sync::mpsc::Receiver<crate::update::UpdateEvent>>,
    update_due: Instant,
    update_status: about::UpdateStatus,

    // --- P5: export -----------------------------------------------------
    export_open: bool,
    confirm_export_exit: bool,
    export_output: Option<PathBuf>,
    /// Mirror of `export_output` as text, so the dialog can edit it freely.
    export_output_text: String,
    /// Plan for the currently selected clip, refreshed whenever it changes.
    export_plan: Option<cf_core::media::export::LosslessPlan>,
    export_blocker: Option<cf_core::media::export::ExportBlocker>,
    export_running: Option<ExportWorker>,
    export_progress: RunningState,
    export_error: Option<String>,
    export_log: Option<String>,
    export_mode: ExportMode,
    export_range: ExportRange,
    /// Encoder effort for precise exports; the dialog lets the user change it.
    export_speed: EncoderSpeed,
    /// Set when lossless is blocked by incompatible segments, to offer the
    /// "switch to precise" escape hatch in the dialog.
    export_compat: Option<CompatReport>,
    /// Plan for precise mode; recomputed with the mode.
    original_cover: Option<crate::cover::Attachment>,
    smart_enabled: bool,
    smart_plan: Result<cf_core::media::export::SmartCutPlan, &'static str>,
    export_precise_plan: Option<cf_core::media::export::PrecisePlan>,
}

/// Audio decoded per request. Long enough that boundaries are rare, short
/// enough that the first chunk is ready almost immediately (~20-50 ms) and
/// memory stays small (~7 MB).
const AUDIO_CHUNK: cf_core::Time = cf_core::Time(20_000_000);
/// Decode the next chunk when this much audio is left.
const AUDIO_PREFETCH: cf_core::Time = cf_core::Time(5_000_000);
impl ClipForgeApp {
    pub fn new(cc: &CreationContext<'_>) -> Self {
        crate::win_dpi::install(cc, crate::win_dpi::MIN_WINDOW_SIZE);

        let app = Self::with_context(&cc.egui_ctx, Preferences::load());
        app.importer.discover(app.prefs.ffmpeg_path.clone());
        app
    }

    fn with_context(ctx: &Context, prefs: Preferences) -> Self {
        i18n::set_locale(prefs.locale);

        let font = cf_ui::fonts::install(ctx);
        let palette = theme::apply(ctx, prefs.theme);

        let (logo_light, logo_dark, mark) = load_brand_textures(ctx);
        let audio = crate::audio::AudioEngine::new();
        audio.set_volume(prefs.preview_volume());
        audio.set_muted(prefs.preview_muted);

        Self {
            prefs,
            #[cfg(test)]
            test_prefs_path: None,
            palette,
            font,
            icons: cf_ui::icons::IconSet::load(ctx),

            logo_light,
            logo_dark,
            mark,
            captured_paths: Vec::new(),
            cover: None,
            cover_pending: None,
            cover_removed: false,
            update_rx: None,
            update_due: Instant::now() + crate::update::STARTUP_DELAY,
            update_status: about::UpdateStatus::Idle,
            settings_open: false,
            shortcuts_open: false,
            about_open: false,
            status: StatusMessage::Ready,
            status_until: None,
            system_dark: theme::resolve_dark(ThemeMode::System),
            sync_native_theme: false,
            last_theme_check: Instant::now(),
            last_pixels_per_point: None,
            last_client_size: None,

            importer: ImportWorker::spawn(ctx.clone()),
            engine: None,
            engine_error: None,
            project: cf_core::Project::empty(),
            selected_clip: None,
            secondary_clips: BTreeSet::new(),
            marquee: None,
            clip_clipboard: None,
            preview_source: None,
            timeline_view: cf_ui::widgets::timeline_view::TimelineView::default(),
            pending_imports: Vec::new(),
            import_frame: None,

            preview: PreviewWorker::spawn(ctx.clone()),
            frame_texture: None,
            frame_aspect: 16.0 / 9.0,
            samples: crate::preview::Samples::spawn(ctx.clone()),
            preview_generation: 0,
            awaiting: None,
            playing_preview: false,
            playback: None,
            deferred_seek: None,
            strip_texture: None,
            shown_strip: None,
            follow_playhead: true,
            fit_timeline: true,

            history: History::default(),
            drag: None,
            drag_before: None,
            chapter_drag: None,
            chapter_drag_before: None,
            chapter_edit: None,
            scrubbing: false,
            resume_after_scrub: false,
            timecode_edit: Default::default(),
            preview_wheel: PreviewWheel::default(),

            audio,
            audio_worker: crate::audio::AudioWorker::spawn(),
            audio_prefs_dirty: false,
            audio_generation: 0,
            audio_ahead_until: None,
            audio_pending: false,
            audio_source: None,
            playback_frame_shown: false,

            export_open: false,
            confirm_export_exit: false,
            export_output: None,
            export_output_text: String::new(),
            export_plan: None,
            export_blocker: None,
            export_running: None,
            export_progress: RunningState::default(),
            export_error: None,
            export_log: None,
            export_mode: ExportMode::default(),
            export_range: ExportRange::default(),
            export_speed: EncoderSpeed::default(),
            export_compat: None,
            original_cover: None,
            smart_enabled: true,
            smart_plan: Err("smart.range"),
            export_precise_plan: None,
        }
    }

    fn toolbar(&mut self, ctx: &Context, ui: &mut Ui) {
        let p = self.palette;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            #[cfg(windows)]
            let brand_start = ui.available_rect_before_wrap();
            widgets::brand::brand(ui, &p, self.mark.as_ref(), &tr("app.name"), "");

            #[cfg(windows)]
            let brand_end = ui.cursor().left();
            ui.add_space(4.0);
            widgets::controls::toolbar_divider(ui, &p, 22.0);
            ui.add_space(2.0);

            let can_export = self.export_running.is_some() || self.duration() > cf_core::Time::ZERO;
            let export_label = if self.export_running.is_some() {
                self.export_progress.label()
            } else {
                tr("toolbar.export")
            };
            let import_is_primary = !can_export;

            if widgets::controls::action_button(
                ui,
                &p,
                &self.icons,
                cf_ui::icons::Icon::Import,
                &tr("toolbar.import"),
                &tr("toolbar.import"),
                import_is_primary,
                true,
            )
            .clicked()
            {
                self.pick_file();
            }

            if widgets::controls::action_button(
                ui,
                &p,
                &self.icons,
                cf_ui::icons::Icon::Export,
                &export_label,
                &format!(
                    "{} ({})",
                    tr("toolbar.export"),
                    self.prefs
                        .shortcuts
                        .binding(cf_core::shortcuts::ShortcutAction::Export)
                ),
                can_export,
                can_export,
            )
            .clicked()
            {
                self.open_export();
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                #[cfg(windows)]
                crate::title_bar::buttons(
                    ui,
                    &p,
                    self.export_running.is_some() && self.export_open && !self.confirm_export_exit,
                );
                ui.spacing_mut().item_spacing.x = 4.0;
                if widgets::controls::icon_button(
                    ui,
                    &p,
                    &self.icons,
                    cf_ui::icons::Icon::Info,
                    &tr("toolbar.about"),
                    false,
                    true,
                )
                .clicked()
                {
                    self.about_open = true;
                }
                if widgets::controls::icon_button(
                    ui,
                    &p,
                    &self.icons,
                    cf_ui::icons::Icon::Settings,
                    &tr("toolbar.settings"),
                    false,
                    true,
                )
                .clicked()
                {
                    self.settings_open = true;
                }

                if widgets::controls::icon_button(
                    ui,
                    &p,
                    &self.icons,
                    cf_ui::icons::Icon::Keyboard,
                    &tr("toolbar.shortcuts"),
                    false,
                    true,
                )
                .clicked()
                {
                    self.shortcuts_open = true;
                }

                let next_theme = self.prefs.theme.next();
                let icon = match self.prefs.theme {
                    cf_core::ThemeMode::Light => cf_ui::icons::Icon::ThemeLight,
                    cf_core::ThemeMode::Dark => cf_ui::icons::Icon::ThemeDark,
                    cf_core::ThemeMode::System => cf_ui::icons::Icon::ThemeAuto,
                };
                let tooltip = format!(
                    "{}: {} → {}",
                    tr("settings.theme"),
                    tr(self.prefs.theme.i18n_key()),
                    tr(next_theme.i18n_key())
                );
                if widgets::controls::icon_button(ui, &p, &self.icons, icon, &tooltip, false, true)
                    .clicked()
                {
                    self.prefs.theme = next_theme;
                    self.apply_preferences(ctx, None);
                }

                #[cfg(windows)]
                {
                    let gap = ui.available_rect_before_wrap();
                    crate::title_bar::set_drag_regions(ui, brand_start, brand_end, gap);
                }
            });
        });
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let p = self.palette;
        if let Some(until) = self.status_until {
            if Instant::now() >= until && !self.status.sticky() {
                self.status = StatusMessage::Ready;
                self.status_until = None;
            }
        }

        ui.horizontal_centered(|ui| {
            if self.export_running.is_some() {
                let progress = egui::RichText::new(self.export_progress.status())
                    .size(11.5)
                    .color(p.accent);
                if ui.link(progress).clicked() {
                    self.open_export();
                }
                ui.separator();
            }
            let dot = if self.status.is_error() {
                p.error
            } else if self.status_until.is_some() {
                p.accent
            } else {
                p.success
            };
            let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
            ui.painter().circle_filled(rect.center(), 3.0, dot);
            ui.label(
                egui::RichText::new(self.status.text())
                    .size(11.5)
                    .color(p.text_secondary),
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(text) = self.audio_status_text() {
                    ui.add_space(10.0);
                    ui.label(egui::RichText::new(text).size(11.0).color(p.warning));
                }
                ui.add_space(4.0);
                match &self.engine {
                    Some(info) => {
                        ui.label(
                            egui::RichText::new(format!("FFmpeg {}", info.version_label()))
                                .size(11.0)
                                .color(p.text_muted),
                        )
                        .on_hover_text(self.engine_status_text());
                    }
                    None => {
                        ui.label(
                            egui::RichText::new(self.engine_status_text())
                                .size(11.0)
                                .color(p.warning),
                        );
                    }
                }

                if let Some(text) = self.update_status.message() {
                    use about::UpdateStatus;
                    ui.add_space(10.0);
                    let label = egui::RichText::new(text).size(11.5);
                    match self.update_status {
                        UpdateStatus::Available(_) | UpdateStatus::DownloadFailed(..) => {
                            if ui
                                .link(label.color(p.accent))
                                .on_hover_text(tr("update.hint"))
                                .clicked()
                            {
                                self.download_update(ui.ctx());
                            }
                        }
                        _ => {
                            ui.label(label.color(p.text_secondary));
                        }
                    }
                }
            });
        });
    }

    fn preview_panel(&mut self, ui: &mut Ui) {
        let p = self.palette;
        ui.spacing_mut().item_spacing.y = 0.0;
        let transport_h = Metrics::TRANSPORT_HEIGHT;
        let preview_h = (ui.available_height() - transport_h).max(120.0);

        if let Some(error) = &self.engine_error {
            let detail = error.detail();
            ui.allocate_ui(egui::vec2(ui.available_width(), preview_h), |ui| {
                Frame::new()
                    .fill(p.bg_stage)
                    .inner_margin(Margin::same(24))
                    .show(ui, |ui| {
                        widgets::media_panel::engine_missing_card(ui, &p, Some(&detail));
                    });
            });
            return;
        }

        let has_clips = self.project.duration() > cf_core::Time::ZERO;
        let duration = self.duration();

        let mut pick_requested = false;
        let preview_area = ui.allocate_ui(egui::vec2(ui.available_width(), preview_h), |ui| {
            if has_clips && self.clip_under_playhead().is_none() {
                let (rect, response) =
                    ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
                ui.painter().rect_filled(rect, 0., theme::GAP_FRAME);
                return response;
            }
            match (
                if self.shown_strip.is_some() {
                    self.strip_texture.as_ref()
                } else {
                    self.frame_texture.as_ref()
                },
                has_clips,
            ) {
                (Some(texture), _) => {
                    widgets::preview::preview_frame(ui, &p, texture, self.frame_aspect)
                }
                _ if has_clips && self.awaiting.is_some() => widgets::preview::preview_empty(
                    ui,
                    &p,
                    &tr("preview.loading"),
                    &tr("preview.loading_hint"),
                    Some(&self.icons),
                    false,
                ),
                _ => {
                    let resp = widgets::preview::preview_empty(
                        ui,
                        &p,
                        &tr("preview.empty"),
                        &tr("preview.hint"),
                        Some(&self.icons),
                        true,
                    );
                    if resp.clicked() {
                        pick_requested = true;
                    }
                    resp
                }
            }
        });
        let preview_hovered =
            preview_area.inner.hovered() || ui.rect_contains_pointer(preview_area.response.rect);
        if has_clips {
            self.handle_preview_wheel(ui, preview_hovered);
        } else {
            self.preview_wheel.clear();
        }
        if pick_requested {
            self.pick_file();
        }

        let enabled = has_clips;
        let action = widgets::transport::transport(
            ui,
            &p,
            self.project.playhead,
            duration,
            self.playing_preview,
            self.prefs.preview_muted,
            self.prefs.preview_volume(),
            enabled,
            Some(&self.icons),
            &mut self.timecode_edit,
        );
        if let Some(action) = action {
            self.handle_transport(action);
        }
        if self.audio_prefs_dirty && !ui.input(|i| i.pointer.primary_down()) {
            self.flush_audio_prefs();
        }
    }

    // --- preview plumbing -------------------------------------------------

    /// Re-decodes the current frame after the preview quality changed.
    ///
    /// The old texture is kept on screen until the new frame arrives: clearing
    /// it made the preview flash "no video imported" for a frame or two, which
    /// reads like the project was lost.
    fn change_preview_quality(&mut self) {
        let resume = self.playing_preview;
        // Force the worker to re-point at the source with the new size cap.
        self.preview_source = None;
        // Cached frames were decoded at the previous scale; drop them so the
        // new size is not silently mixed with old pixels.
        self.preview.send(PreviewRequest::ClearCache);
        if resume {
            self.pause_transport();
            self.start_playback();
        } else {
            self.request_seek(false);
        }
    }

    /// Long-edge cap for preview decoding at the selected quality.
    fn preview_max_edge(&self) -> u32 {
        self.prefs
            .preview_quality
            .max_edge(self.prefs.preview_max_height)
    }

    fn duration(&self) -> cf_core::Time {
        self.project.duration()
    }

    /// Clip under the current playhead, including the exact end of the
    /// timeline where the ruler stops one microsecond past the last clip's
    /// half-open `[start, end)` range.
    fn clip_under_playhead(&self) -> Option<cf_core::ClipId> {
        let track = self.project.video_track()?;
        let playhead = self.project.playhead;
        if let Some(clip) = track.clip_at(playhead) {
            return Some(clip.id);
        }
        let duration = track.end();
        if duration > cf_core::Time::ZERO && playhead >= duration {
            return track
                .clip_at(duration.saturating_sub(cf_core::Time(1)))
                .map(|clip| clip.id);
        }
        None
    }

    fn selection(&self) -> BTreeSet<cf_core::ClipId> {
        let mut ids = self.secondary_clips.clone();
        ids.extend(self.selected_clip);
        ids
    }

    fn select_only(&mut self, clip: Option<cf_core::ClipId>) {
        self.secondary_clips.clear();
        self.selected_clip = clip;
    }

    fn select_many(
        &mut self,
        mut ids: BTreeSet<cf_core::ClipId>,
        primary: Option<cf_core::ClipId>,
    ) {
        self.selected_clip = primary
            .filter(|id| ids.remove(id))
            .or_else(|| ids.pop_first());
        self.secondary_clips = ids;
    }

    fn range_select(&mut self, id: cf_core::ClipId) {
        let Some(anchor) = self.selected_clip else {
            self.select_only(Some(id));
            return;
        };
        if let Some(track) = self.project.video_track() {
            let index = |id| track.clips.iter().position(|c| c.id == id);
            if let (Some(a), Some(b)) = (index(anchor), index(id)) {
                self.secondary_clips = track.clips[a.min(b)..=a.max(b)]
                    .iter()
                    .map(|c| c.id)
                    .filter(|&other| other != anchor)
                    .collect();
            }
        }
    }

    /// Syncs clip selection to whatever sits under the playhead when enabled.
    fn sync_selection_to_playhead(&mut self) {
        if !self.prefs.selection_follows_playhead {
            return;
        }
        let target = self.clip_under_playhead();
        if self.selected_clip != target || !self.secondary_clips.is_empty() {
            self.select_only(target);
            if self.export_open {
                self.refresh_export_plan();
            }
        }
    }

    /// Moves the playhead and updates auto-selection when enabled.
    fn set_playhead(&mut self, time: cf_core::Time) {
        let previous = self.project.playhead;
        self.project.set_playhead(time);
        if previous != self.project.playhead {
            self.sync_selection_to_playhead();
        }
    }

    /// Steps the playhead by `steps` units using the same rules as `← / →`
    /// (frame vs seconds preference, inverted while `shift` is held).
    fn step_playhead(&mut self, steps: i64, shift: bool) {
        if steps == 0 || self.duration() <= cf_core::Time::ZERO {
            return;
        }
        let by_frame = shift == self.prefs.arrow_by_seconds;
        let step = if by_frame {
            self.active_frame_rate().frame_duration()
        } else {
            cf_core::Time::from_secs(if self.prefs.arrow_by_seconds {
                self.prefs.arrow_seconds as f64
            } else {
                1.0
            })
        };
        let signed = cf_core::Time(step.micros().saturating_mul(steps));
        if by_frame {
            self.timecode_edit.cancel();
            self.resume_after_scrub = false;
            self.scrubbing = false;
            self.pause_transport();
            self.set_playhead(self.project.playhead.saturating_add(signed));
            self.follow_playhead = true;
            self.request_seek(true);
        } else {
            let target = self
                .project
                .playhead
                .saturating_add(signed)
                .clamp(cf_core::Time::ZERO, self.duration());
            self.seek_keeping_playback(target, true);
        }
    }

    /// Mouse wheel over the preview stage steps the playhead like `← / →`.
    fn handle_preview_wheel(&mut self, ui: &Ui, hovered: bool) {
        if !hovered
            || self.settings_open
            || self.shortcuts_open
            || self.about_open
            || self.export_open
            || self.confirm_export_exit
            || self.drag.is_some()
            || self.chapter_drag.is_some()
            || egui::Popup::is_any_open(ui.ctx())
        {
            self.preview_wheel.clear();
            return;
        }

        let events: Vec<(egui::MouseWheelUnit, egui::Vec2, egui::Modifiers)> = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::MouseWheel {
                        unit,
                        delta,
                        modifiers,
                        ..
                    } => Some((*unit, *delta, *modifiers)),
                    _ => None,
                })
                .collect()
        });
        if events.is_empty() {
            return;
        }

        let now = Instant::now();
        let mut batched: Option<(i64, bool)> = None;
        for (unit, delta, modifiers) in events {
            // Reserve Ctrl/Cmd/Alt + wheel (e.g. future preview canvas zoom).
            if modifiers.ctrl || modifiers.command || modifiers.alt {
                continue;
            }
            let steps = self.preview_wheel.push(unit, delta, now);
            if steps == 0 {
                continue;
            }
            match &mut batched {
                Some((acc, shift)) if *shift == modifiers.shift => {
                    *acc = acc.saturating_add(steps);
                }
                Some((acc, shift)) => {
                    let (prev_steps, prev_shift) = (*acc, *shift);
                    batched = Some((steps, modifiers.shift));
                    self.step_playhead(prev_steps, prev_shift);
                }
                None => {
                    batched = Some((steps, modifiers.shift));
                }
            }
        }
        if let Some((steps, shift)) = batched {
            self.step_playhead(steps, shift);
        }
    }

    /// Frame rate of whatever sits under the playhead, used for frame stepping.
    fn active_frame_rate(&self) -> cf_core::FrameRate {
        self.project
            .resolve(self.project.playhead)
            .map(|(source, _)| source.info.video.frame_rate)
            .unwrap_or_default()
    }

    /// Maps a timeline position to the source that should be shown there.
    fn media_at(&self, timeline: cf_core::Time) -> Option<(cf_core::SourceId, cf_core::Time)> {
        self.project
            .resolve(timeline)
            .map(|(source, source_time)| (source.id, source_time))
    }

    /// Requests the frame for the current timeline playhead.
    ///
    /// Crossing a clip boundary repoints the worker at a different source, so
    /// one function covers gaps, clip edges and source switches.
    fn request_seek(&mut self, precise: bool) {
        self.seek_frame(precise, false);
    }
    fn seek_frame(&mut self, precise: bool, dragging: bool) {
        self.pause_transport();
        self.finish_import_frame("superseded");
        self.deferred_seek = None;
        let Some(engine) = &self.engine else {
            return;
        };

        // The ruler includes the end position, while clip ranges exclude it.
        // Keep the playhead there but show the last decodable frame.
        let at = self
            .project
            .playhead
            .min(self.duration().saturating_sub(cf_core::Time(1)));
        let Some((source_id, source_time)) = self.media_at(at) else {
            self.samples.clear();
            self.preview.send(PreviewRequest::Stop);
            self.shown_strip = None;
            self.frame_texture = None;
            self.awaiting = None;
            return;
        };
        let Some(source) = self.project.source(source_id) else {
            return;
        };

        // FFmpeg rounds a seek up to the next frame. Past the final frame's
        // timestamp there is no next frame, even within the container duration.
        let frame = source.info.video.frame_rate.frame_duration();
        let last = source
            .duration
            .saturating_sub(frame)
            .saturating_sub(cf_core::Time(1))
            .max(cf_core::Time::ZERO);
        let source_time = source_time.min(last);
        if self.preview_source != Some(source_id) {
            self.awaiting = None;
            self.preview.send(PreviewRequest::Source {
                id: source.id,
                install: engine.install.clone(),
                path: source.path().clone(),
                info: source.info.clone(),
                max_edge: self.preview_max_edge(),
            });
            self.preview_source = Some(source_id);
            // The old texture stays on screen until the new frame arrives; it
            // is replaced wholesale when the size differs (see poll_preview),
            // and blanking it here made the preview flash its empty state.
        }

        let sampled = !precise
            && source
                .thumbs
                .as_ref()
                .is_some_and(|strip| self.samples.request(source_id, strip.clone(), source_time));
        if !sampled {
            self.samples.clear();
        }
        self.preview_generation += 1;
        let generation = self.preview_generation;
        let request = PreviewRequest::Seek {
            generation,
            time: source_time,
            mode: if precise {
                SeekMode::Precise
            } else if dragging && !sampled {
                SeekMode::Keyframe
            } else {
                SeekMode::Fast
            },
        };
        if dragging && sampled {
            if self.awaiting.take().is_some() {
                self.preview.send(PreviewRequest::Stop);
            }
            let delay = Duration::from_millis(90);
            self.deferred_seek = Some((Instant::now() + delay, request));
            self.preview.wake_after(delay);
        } else if dragging && self.awaiting.is_some() {
            // A slow seek must finish even when the pointer moves every frame.
            // Keep only the newest target. Release bypasses this queue.
            self.deferred_seek = Some((Instant::now(), request));
        } else {
            self.dispatch_seek(request);
        }
    }

    fn dispatch_seek(&mut self, request: PreviewRequest) {
        let PreviewRequest::Seek {
            generation,
            time,
            mode,
        } = request
        else {
            unreachable!()
        };
        self.awaiting = Some(generation);
        self.preview.send(request);
        // If the pointer rests without being released, refine the rough frame.
        // Any new movement replaces this timer with the latest drag target.
        if mode == SeekMode::Keyframe {
            self.preview_generation += 1;
            let delay = Duration::from_millis(100);
            self.deferred_seek = Some((
                Instant::now() + delay,
                PreviewRequest::Seek {
                    generation: self.preview_generation,
                    time,
                    mode: SeekMode::Fast,
                },
            ));
            self.preview.wake_after(delay);
        }
    }

    fn start_playback(&mut self) {
        use crate::preview::Span;
        if self.project.playhead >= self.duration() {
            self.set_playhead(cf_core::Time::ZERO);
        }
        let Some(engine) = &self.engine else {
            return;
        };
        let Some(track) = self.project.video_track() else {
            return;
        };
        let from = self.project.playhead;
        let mut spans: Vec<Span> = Vec::new();
        for clip in &track.clips {
            let start = clip.timeline_start.max(from);
            if clip.timeline_end() <= start {
                continue;
            }
            let Some(source) = self.project.source(clip.source_id) else {
                continue;
            };
            let source_in = clip.source_time_at(start);
            if let Some(prev) = spans.last_mut() {
                if prev.end == start
                    && prev.path == *source.path()
                    && prev
                        .source_in
                        .saturating_add(start.saturating_sub(prev.start))
                        == source_in
                {
                    prev.end = clip.timeline_end();
                    continue;
                }
            }
            spans.push(Span {
                path: source.path().clone(),
                info: source.info.clone(),
                start,
                end: clip.timeline_end(),
                source_in,
            });
        }
        if spans.is_empty() {
            return;
        }
        self.deferred_seek = None;
        self.samples.clear();
        self.awaiting = None;
        let install = engine.install.clone();
        self.finish_import_frame("superseded");
        self.playing_preview = true;
        self.playback = Some(
            self.preview
                .play(install, spans, from, self.preview_max_edge()),
        );
        self.begin_audio_from(from);
    }

    fn reset_audio(&mut self) {
        self.audio_generation += 1;
        self.audio_pending = false;
        self.audio.clear();
        self.audio_ahead_until = None;
        self.audio_source = None;
        self.playback_frame_shown = false;
    }

    /// Arms audio for a playback run starting at `at`.
    ///
    /// Never decodes here: a request goes to the audio worker, so pressing play
    /// stays instantaneous no matter how long the clip is.
    fn begin_audio_from(&mut self, at: cf_core::Time) {
        let expected = self.media_at(at).map(|(source, _)| source);
        let reusable = self.audio.covers(at) && self.audio_source == expected;
        if !reusable {
            self.audio_generation += 1;
            self.audio_pending = false;
            self.audio.clear();
            self.audio_ahead_until = None;
            self.audio_source = None;
        }
        self.playback_frame_shown = false;
        self.ensure_audio_ahead();
    }

    /// Queues the next chunk when the playhead approaches the decoded edge.
    ///
    /// Chunks are contiguous: each one starts where the previous ended, so the
    /// callback can cross a boundary with a plain `pop_front`.
    fn ensure_audio_ahead(&mut self) {
        if !self.playing_preview || self.prefs.preview_muted || !self.audio.is_available() {
            return;
        }
        let playhead = self.project.playhead;
        if self.audio_pending || !self.audio.has_room() {
            return;
        }
        let ahead = self.audio_ahead_until.unwrap_or(cf_core::Time::ZERO);
        if ahead.saturating_sub(playhead) > AUDIO_PREFETCH {
            return;
        }
        let from = ahead.max(playhead);
        self.request_audio(from);
    }

    /// Asks the worker for one chunk starting at `from`.
    fn request_audio(&mut self, from: cf_core::Time) {
        let Some(engine) = &self.engine else {
            return;
        };
        let Some(entry) = self
            .project
            .video_track()
            .and_then(|track| track.clip_at(from))
            .cloned()
        else {
            // A gap has no audio. Aim at the next clip so the prefetch loop
            // does not retry the same empty spot; past the last clip there is
            // nothing left to decode at all.
            let next = self.project.video_track().and_then(|track| {
                track
                    .clips
                    .iter()
                    .find(|clip| clip.timeline_start > from)
                    .map(|clip| clip.timeline_start)
            });
            self.audio_ahead_until = Some(match next {
                Some(start) => start,
                None => cf_core::Time::MAX,
            });
            return;
        };
        let Some(source) = self.project.source(entry.source_id) else {
            return;
        };

        let span = entry.timeline_end().saturating_sub(from).min(AUDIO_CHUNK);
        if span <= cf_core::Time::ZERO {
            return;
        }

        self.audio_pending = true;
        self.audio_worker.request(crate::audio::AudioDecodeJob {
            generation: self.audio_generation,
            install: engine.install.clone(),
            path: source.path().clone(),
            source_start: entry.source_time_at(from),
            span,
            timeline_start: from,
        });
        self.audio_source = Some(source.id);
        self.audio_ahead_until = Some(from.saturating_add(span));
    }

    /// Applies decoded audio and starts the clock when both picture and sound
    /// are ready.
    fn poll_audio(&mut self, ctx: &egui::Context) {
        let mut got_audio = false;
        for decoded in self.audio_worker.drain() {
            if decoded.generation != self.audio_generation {
                continue;
            }
            self.audio_pending = false;
            if let Some(detail) = decoded.failed {
                log::warn!("audio decode failed: {detail}");
                continue;
            }
            if decoded.buffer.is_empty() {
                log::debug!("no audio in the requested span");
                continue;
            }
            self.audio.set_volume(self.prefs.preview_volume());
            self.audio.set_muted(self.prefs.preview_muted);
            self.audio.push(decoded.buffer);
            got_audio = true;
        }

        if got_audio {
            self.maybe_start_audio();
            ctx.request_repaint();
        }
    }

    /// Starts (or restarts) the audio clock at the picture's position once the
    /// first frame is on screen and sound is queued.
    ///
    /// Starting earlier would run sound ahead of the picture after a seek;
    /// starting later would leave it behind, so this is called on every
    /// playback frame and is a no-op once the clock is running.
    fn maybe_start_audio(&mut self) {
        if !self.playing_preview
            || self.prefs.preview_muted
            || !self.audio.is_available()
            || !self.playback_frame_shown
        {
            return;
        }
        if self.audio.is_playing() {
            return;
        }

        let playhead = self.project.playhead;
        if !self.audio.covers(playhead) {
            // Nothing queued for this instant yet (decode in flight, a gap, or
            // a silent source). Keep the prefetch going and try next frame.
            self.ensure_audio_ahead();
            return;
        }

        self.audio.play_from(playhead);
    }

    fn pause_transport(&mut self) {
        if !self.playing_preview {
            return;
        }
        self.playing_preview = false;
        self.playback = None;
        self.playback_frame_shown = false;
        self.audio.stop();
    }

    fn stop_playback(&mut self) {
        self.resume_after_scrub = false;
        self.scrubbing = false;
        if self.playing_preview {
            self.pause_transport();
            self.request_seek(false);
        }
    }

    /// Moves the playhead to `target`, continuing playback if it was running
    /// and the destination is before the end of the timeline.
    fn seek_keeping_playback(&mut self, target: cf_core::Time, precise_if_paused: bool) {
        let was_playing = self.playing_preview;
        self.resume_after_scrub = false;
        self.scrubbing = false;
        self.timecode_edit.cancel();
        self.set_playhead(target);
        self.reset_audio();
        self.follow_playhead = true;
        if was_playing && self.project.playhead < self.duration() {
            self.pause_transport();
            self.start_playback();
            if !self.playing_preview {
                self.request_seek(precise_if_paused);
            }
        } else {
            self.pause_transport();
            self.request_seek(precise_if_paused);
        }
    }

    fn handle_timeline_seek(&mut self, time: cf_core::Time, precise: bool) {
        self.timecode_edit.cancel();
        // A held pointer emits Seek every repaint, even at rest.
        if self.scrubbing && !precise && time == self.project.playhead {
            return;
        }
        if !precise {
            if !self.scrubbing {
                self.resume_after_scrub = self.playing_preview;
            }
            self.pause_transport();
            self.set_playhead(time);
            // Invalidate the queued audio: it belongs to the old spot.
            self.reset_audio();
            self.seek_frame(false, true);
            self.scrubbing = true;
        } else {
            let resume = std::mem::take(&mut self.resume_after_scrub) || self.playing_preview;
            self.scrubbing = false;
            self.set_playhead(time);
            self.reset_audio();
            if resume && self.project.playhead < self.duration() {
                self.pause_transport();
                self.start_playback();
                if !self.playing_preview {
                    self.seek_frame(true, false);
                }
            } else {
                self.pause_transport();
                self.seek_frame(true, false);
            }
        }
    }

    fn finish_import_frame(&mut self, stage: &str) {
        if let Some((timing, started)) = self.import_frame.take() {
            timing.mark(stage, started);
        }
    }

    fn poll_preview(&mut self, ctx: &egui::Context) {
        self.present_preview(ctx);
        if self.awaiting.is_some() {
            return;
        }
        if let Some((deadline, _)) = &self.deferred_seek {
            let delay = deadline.saturating_duration_since(Instant::now());
            if delay.is_zero() {
                if let Some((_, req)) = self.deferred_seek.take() {
                    self.dispatch_seek(req);
                }
            } else {
                ctx.request_repaint_after(delay);
            }
        }
    }

    fn present_preview(&mut self, ctx: &egui::Context) {
        use crate::preview::Presentation;
        let drained = self.preview.drain();
        for (generation, detail) in drained.failures {
            if self.awaiting == Some(generation) {
                self.finish_import_frame("frame_failed");
                log::warn!("preview decode failed: {detail}");
                self.awaiting = None;
            }
        }
        let frame = if let Some(run) = self.playback.as_mut() {
            let audio = if !self.prefs.preview_muted && self.audio.is_playing() {
                self.audio.position()
            } else {
                None
            };
            match run.poll(ctx, audio, Instant::now()) {
                Presentation::Wait => {
                    if let Some(at) = run.position(Instant::now()) {
                        self.set_playhead(at);
                        self.ensure_audio_ahead();
                        self.maybe_start_audio();
                    }
                    return;
                }
                Presentation::Finished(end) => {
                    self.pause_transport();
                    self.set_playhead(end);
                    return;
                }
                Presentation::Failed(e) => {
                    self.pause_transport();
                    log::warn!("playback failed: {e}");
                    return;
                }
                Presentation::Picture(frame) => {
                    self.playback_frame_shown = true;
                    self.set_playhead(audio.unwrap_or(frame.time));
                    self.follow_playhead = true;
                    self.maybe_start_audio();
                    self.ensure_audio_ahead();
                    frame
                }
            }
        } else {
            let Some(incoming) = drained.newest_frame else {
                return;
            };
            if self.awaiting != Some(incoming.generation) {
                return;
            }
            self.awaiting = None;
            if incoming.size.frame_bytes() != incoming.frame.rgba.len() {
                return;
            }
            incoming.frame
        };
        self.samples.clear();
        self.shown_strip = None;
        self.frame_aspect = frame.width as f32 / frame.height as f32;
        Self::upload_frame(
            &mut self.frame_texture,
            ctx,
            &frame.rgba,
            frame.width as usize,
            frame.height as usize,
        );
        self.finish_import_frame("first_frame");
        if let Some(run) = &self.playback {
            run.recycle(frame);
        }
    }

    /// Uploads RGBA pixels into the preview texture, resizing it if needed.
    fn upload_frame(
        target: &mut Option<TextureHandle>,
        ctx: &egui::Context,
        rgba: &[u8],
        width: usize,
        height: usize,
    ) {
        let image = egui::ColorImage::from_rgba_unmultiplied([width, height], rgba);
        let wanted = [width, height];

        match target {
            Some(texture) if texture.size() == wanted => {
                texture.set(image, egui::TextureOptions::LINEAR);
            }
            _ => {
                *target =
                    Some(ctx.load_texture("clipforge_frame", image, egui::TextureOptions::LINEAR));
            }
        }
    }

    // --- export ----------------------------------------------------------

    /// Recomputes the lossless plan for the selected clip.
    ///
    /// Called whenever the selection, edit state or output path changes, so
    /// the dialog always shows the cut points the current project would
    /// actually produce.
    /// The project the export actually encodes.
    ///
    /// When "remove gaps on export" is on, empty spans collapse so the output
    /// jumps straight from one clip to the next. This is a copy: the timeline
    /// the user sees keeps its layout, and the setting only changes the
    /// rendered result.
    fn export_project(&self) -> cf_core::Project {
        if self.prefs.remove_gaps_on_export {
            self.project.without_gaps()
        } else {
            self.project.clone()
        }
    }

    /// Path of the source behind the first real segment of the whole-timeline
    /// export; the default output name is derived from it.
    fn timeline_first_source(&self) -> Option<PathBuf> {
        let (start, end) = ExportRange::Timeline.resolve(&self.project).ok()?;
        let pieces = timeline_pieces(&self.project, start, end).ok()?;
        let segment = only_segments(&pieces).into_iter().next()?;
        self.project
            .source(segment.source_id)
            .map(|source| source.path().clone())
    }

    fn refresh_export_plan(&mut self) {
        self.export_plan = None;
        self.export_precise_plan = None;
        self.original_cover = None;
        self.smart_plan = Err("smart.range");
        self.export_blocker = None;
        self.export_compat = None;

        let project = self.export_project();
        let Ok((start, end)) = self.export_range.resolve(&project) else {
            return;
        };

        let pieces = match timeline_pieces(&project, start, end) {
            Ok(pieces) => pieces,
            Err(blocker) => {
                self.export_blocker = Some(blocker);
                return;
            }
        };

        let real = only_segments(&pieces);
        if real.is_empty() {
            self.export_blocker = Some(cf_core::media::export::ExportBlocker::RangeEmpty);
            return;
        }

        self.original_cover = project.source(real[0].source_id).and_then(|s| {
            s.info
                .cover_index()
                .map(|index| crate::cover::Attachment::Original(s.path().clone(), index))
        });
        let output = self.export_output.clone().unwrap_or_else(|| {
            default_export_path(
                &real_output_stem(&project, &real),
                self.preferred_export_dir(),
            )
        });

        match self.export_mode {
            ExportMode::Precise => {
                // The container decides the codecs: VP9+Opus for webm, H.264+AAC
                // otherwise. Letting the user pick a webm path and then failing
                // at mux time would be a bad trade.
                let container = self
                    .export_output
                    .as_deref()
                    .and_then(cf_core::media::export::container_for)
                    .unwrap_or("mp4");
                let mut settings = match &self.engine {
                    Some(engine) => PreciseSettings::for_container(container, &engine.install),
                    None => PreciseSettings::default(),
                };
                settings.speed = self.export_speed;
                let plan = plan_precise(&project, start, end, settings);
                self.export_blocker = plan.blocker.clone();
                self.smart_plan =
                    analyze_smart_cut(&project, start, end, &plan.settings).and_then(|smart| {
                        if let Some(engine) = &self.engine {
                            smart.check_encoders(&engine.install)?;
                        }
                        Ok(smart)
                    });
                self.export_precise_plan = Some(plan);
            }
            ExportMode::Lossless => {
                // Compatibility first: an incompatible set can never be
                // concatenated without re-encoding, and saying so up front is
                // more useful than a downstream muxer error.
                let source_ids: Vec<cf_core::SourceId> = real.iter().map(|s| s.source_id).collect();
                let unique: Vec<cf_core::SourceId> = {
                    let mut seen = Vec::new();
                    for id in source_ids {
                        if !seen.contains(&id) {
                            seen.push(id);
                        }
                    }
                    seen
                };

                let report = check_compat(&project, &unique);
                if !report.is_compatible() {
                    self.export_compat = Some(report.clone());
                    self.export_blocker = Some(
                        cf_core::media::export::ExportBlocker::IncompatibleSegments(report),
                    );
                    return;
                }

                // A stream copy cannot represent gaps.
                if pieces.iter().any(|piece| piece.is_gap()) {
                    self.export_blocker =
                        Some(cf_core::media::export::ExportBlocker::TimelineHasGaps);
                    return;
                }

                match cf_core::media::export::plan_lossless_segments(&project, &real, &output) {
                    Ok(plan) => self.export_plan = Some(plan),
                    Err(reason) => self.export_blocker = Some(reason),
                }
            }
        }
    }

    /// Opens the export dialog for the whole timeline. Nothing on the timeline
    /// needs to be selected first; a selection only narrows the range later.
    fn open_export(&mut self) {
        if self.export_running.is_some() {
            self.export_open = true;
            return;
        }
        if self.project.duration() <= cf_core::Time::ZERO {
            self.notify(StatusMessage::EditFailed(
                tr("export.blocker.nothing").to_string(),
            ));
            return;
        }

        // Default to the whole timeline: that is the case users expect when they
        // hit Export, and it is also the one where compatibility checks matter.
        self.export_range = ExportRange::Timeline;
        if self.export_output.is_none() {
            let preferred_dir = self.preferred_export_dir().map(PathBuf::from);
            if let Some(path) = self
                .timeline_first_source()
                .map(|source| default_export_path(&source, preferred_dir.as_deref()))
            {
                self.export_output_text = path.display().to_string();
                self.export_output = Some(path);
            }
        }
        self.export_error = None;
        self.export_log = None;
        self.refresh_export_plan();
        self.export_open = true;
    }

    /// Returns the remembered export directory when the preference is enabled
    /// and the directory still exists on disk.
    fn preferred_export_dir(&self) -> Option<&std::path::Path> {
        if !self.prefs.remember_export_dir {
            return None;
        }
        self.prefs
            .last_export_dir
            .as_deref()
            .filter(|dir| dir.is_dir())
    }

    /// Persists the parent directory of an export path when memory is enabled.
    fn remember_export_dir_from(&mut self, output: &std::path::Path) {
        if !self.prefs.remember_export_dir {
            return;
        }
        let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) else {
            return;
        };
        if self.prefs.last_export_dir.as_deref() != Some(parent) {
            self.prefs.last_export_dir = Some(parent.to_path_buf());
            self.persist_prefs();
        }
    }

    /// Updates `remember_export_dir` and immediately reflects the directory
    /// switch in the dialog's output path when applicable.
    fn apply_remember_export_dir(&mut self, enabled: bool) -> bool {
        if self.prefs.remember_export_dir == enabled {
            return false;
        }
        self.prefs.remember_export_dir = enabled;

        let Some(current) = self.export_output.clone() else {
            return true;
        };
        let Some(name) = current.file_name().map(|n| n.to_os_string()) else {
            return true;
        };

        let next_dir = if enabled {
            self.preferred_export_dir().map(PathBuf::from)
        } else if current.parent() == self.prefs.last_export_dir.as_deref() {
            self.timeline_first_source()
                .and_then(|source| source.parent().map(PathBuf::from))
        } else {
            None
        };

        if let Some(dir) = next_dir {
            let next = dir.join(name);
            if next != current {
                self.set_export_output(next);
            }
        }
        true
    }

    fn set_remember_export_dir(&mut self, enabled: bool) {
        if self.apply_remember_export_dir(enabled) {
            self.persist_prefs();
        }
    }

    /// Applies the dialog's edited text, if it parses as a usable path.
    fn commit_output_text(&mut self) {
        let trimmed = self.export_output_text.trim().to_string();
        if trimmed.is_empty() {
            self.export_output = None;
            self.refresh_export_plan();
            return;
        }
        self.set_export_output(PathBuf::from(trimmed));
    }

    /// Single place that updates both the path and its text mirror.
    fn set_export_output(&mut self, path: PathBuf) {
        self.export_output_text = path.display().to_string();
        self.export_output = Some(path);
        self.refresh_export_plan();
    }

    fn pick_export_output(&mut self) {
        let mut dialog = rfd::FileDialog::new().add_filter("Video", &["mp4", "mkv", "mov", "webm"]);
        let mut dir_set = false;
        if let Some(current) = &self.export_output {
            if let Some(parent) = current.parent().filter(|p| p.is_dir()) {
                dialog = dialog.set_directory(parent);
                dir_set = true;
            }
            if let Some(name) = current.file_name() {
                dialog = dialog.set_file_name(name.to_string_lossy());
            }
        }
        if !dir_set {
            if let Some(dir) = self.preferred_export_dir() {
                dialog = dialog.set_directory(dir);
            }
        }

        if let Some(path) = dialog.save_file() {
            self.remember_export_dir_from(&path);
            self.set_export_output(path);
        }
    }

    /// Starts the export described by the current plan.
    fn start_export(&mut self, ctx: &egui::Context) {
        if self.export_running.is_some() {
            return;
        }

        let Some(output) = self.export_output.clone() else {
            return;
        };
        if self.export_blocker.is_some() {
            return;
        }

        let Some(engine) = &self.engine else {
            self.export_error = Some(tr("export.blocker.engine_missing").to_string());
            return;
        };
        let install = engine.install.clone();

        // Refuse to overwrite an input file even if the user typed its path.
        if let Err(blocker) = cf_core::media::export::validate_output(&output, &self.project) {
            self.export_blocker = Some(blocker);
            return;
        }

        self.remember_export_dir_from(&output);

        let job = match self.export_mode {
            ExportMode::Precise => {
                let Some(plan) = self.export_precise_plan.clone() else {
                    return;
                };
                let sources = self.job_sources();
                let label = self.export_label();
                // Most precise exports of keyframe-rich material can copy the
                // bulk and re-encode only the cut points.
                let smart = if self.smart_enabled {
                    self.smart_plan.clone().ok()
                } else {
                    None
                };
                ExportJob::Precise {
                    label,
                    install,
                    sources,
                    output,
                    plan,
                    smart,
                }
            }
            ExportMode::Lossless => {
                let Some(plan) = self.export_plan.clone() else {
                    return;
                };
                let project = self.export_project();
                if let [cut] = plan.cuts.as_slice() {
                    let Some(source) = project.source(cut.requested.source_id) else {
                        return;
                    };
                    ExportJob::LosslessSingle {
                        label: self.export_label(),
                        install,
                        source: source.path().clone(),
                        whole_mp4: cut.start == cf_core::Time::ZERO
                            && cut.end >= source.info.duration
                            && cf_core::media::export::container_for(source.path()) == Some("mp4")
                            && cf_core::media::export::container_for(&output) == Some("mp4"),
                        output,
                        plan,
                        has_audio: source.has_audio(),
                    }
                } else {
                    let sources = project
                        .sources
                        .iter()
                        .filter(|source| {
                            plan.cuts
                                .iter()
                                .any(|cut| cut.requested.source_id == source.id)
                        })
                        .map(|source| JobSource {
                            id: source.id,
                            path: source.path().clone(),
                            has_audio: source.has_audio(),
                        })
                        .collect();
                    ExportJob::LosslessConcat {
                        label: self.export_label(),
                        install,
                        sources,
                        segments: plan.cuts,
                        output,
                        total: plan.real_duration,
                    }
                }
            }
        };

        self.export_error = None;
        self.export_log = None;
        self.export_progress = RunningState::default();
        if self.cover_pending.is_some() {
            self.export_error = Some(tr("cover.busy"));
            return;
        }
        let cover = if cf_core::media::export::container_for(job.output()) == Some("mp4") {
            self.export_cover()
        } else {
            None
        };
        let chapters = self.resolved_export_chapters();
        self.export_running = Some(ExportWorker::start(job, cover, chapters, ctx.clone()));
    }

    /// Resolves timeline chapters into the exported file's output timeline.
    fn resolved_export_chapters(&self) -> Vec<ExportChapter> {
        let project = self.export_project();
        if project.chapters.is_empty() {
            return Vec::new();
        }
        let Ok((range_start, range_end)) = self.export_range.resolve(&project) else {
            return Vec::new();
        };
        match self.export_mode {
            ExportMode::Precise => {
                let Some(plan) = &self.export_precise_plan else {
                    return Vec::new();
                };
                resolve_export_chapters(&project.chapters, range_start, range_end, plan.duration)
            }
            ExportMode::Lossless => {
                let Some(plan) = &self.export_plan else {
                    return Vec::new();
                };
                if plan.cuts.len() == 1 {
                    let start = range_start.saturating_add(plan.start_drift);
                    return resolve_export_chapters(
                        &project.chapters,
                        start,
                        start.saturating_add(plan.real_duration),
                        plan.real_duration,
                    );
                }
                // A marker on a seam belongs to the new segment. Interior
                // markers follow the same source frame after lead-in padding.
                let mut chapters = resolve_export_chapters(
                    &project.chapters,
                    range_start,
                    range_end,
                    plan.real_duration,
                );
                let mut offset = cf_core::Time::ZERO;
                let mut markers = chapters.iter_mut().peekable();
                for cut in &plan.cuts {
                    let segment = &cut.requested;
                    while let Some(ch) = markers
                        .next_if(|ch| range_start.saturating_add(ch.start) < segment.timeline_end)
                    {
                        let at = range_start.saturating_add(ch.start);
                        let mut local = at.saturating_sub(segment.timeline_start);
                        if local > cf_core::Time::ZERO {
                            local =
                                local.saturating_add(segment.source_in.saturating_sub(cut.start));
                        }
                        ch.start = offset.saturating_add(local);
                    }
                    offset = offset.saturating_add(cut.duration());
                }
                let mut end = plan.real_duration;
                for ch in chapters.iter_mut().rev() {
                    ch.end = end;
                    end = ch.start;
                }
                chapters
            }
        }
    }

    /// One entry per source the current export touches.
    fn job_sources(&self) -> Vec<JobSource> {
        let project = self.export_project();
        let Ok((start, end)) = self.export_range.resolve(&project) else {
            return Vec::new();
        };
        let Ok(pieces) = timeline_pieces(&project, start, end) else {
            return Vec::new();
        };

        let mut out: Vec<JobSource> = Vec::new();
        for segment in only_segments(&pieces) {
            if out.iter().any(|s| s.id == segment.source_id) {
                continue;
            }
            if let Some(source) = project.source(segment.source_id) {
                out.push(JobSource {
                    id: source.id,
                    path: source.path().clone(),
                    has_audio: source.has_audio(),
                });
            }
        }
        out
    }

    /// Human-readable job label for logs.
    fn export_label(&self) -> String {
        match &self.export_range {
            ExportRange::Clip(id) => self
                .project
                .clip(*id)
                .map(|entry| entry.clip.name.clone())
                .unwrap_or_else(|| "timeline".to_owned()),
            _ => "timeline".to_owned(),
        }
    }

    // eframe calls logic even when a minimized window skips the UI pass.
    fn export_logic(&mut self, ctx: &egui::Context) {
        if self.export_running.is_some() && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            self.confirm_export_exit = true;
            ctx.request_repaint();
        }
        self.poll_export();
        if self.export_running.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        } else {
            self.confirm_export_exit = false;
        }
    }

    fn resolve_export_exit(&mut self, ctx: &egui::Context, action: export::ExitAction) {
        match action {
            export::ExitAction::Pending => return,
            export::ExitAction::Continue => {}
            export::ExitAction::Abort => {
                self.shutdown_export();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        self.confirm_export_exit = false;
    }

    fn shutdown_export(&mut self) {
        if let Some(mut worker) = self.export_running.take() {
            worker.shutdown();
        }
    }

    /// Drains export events into the dialog state.
    fn poll_export(&mut self) {
        let Some(worker) = &mut self.export_running else {
            return;
        };

        let drained = worker.drain();

        if let Some(stage) = drained.stage {
            self.export_progress.stage = Some(stage);
        }
        if let Some((done, total, percent, speed)) = drained.progress {
            self.export_progress.done = done;
            self.export_progress.total = total;
            self.export_progress.percent = percent;
            self.export_progress.speed = speed;
        }
        self.export_progress.elapsed = worker.elapsed();
        self.export_progress.cancelling = worker.is_cancelling();

        let Some(outcome) = drained.outcome else {
            return;
        };

        self.export_running = None;
        match outcome {
            ExportEvent::Succeeded { output, log_tail } => {
                self.remember_export_dir_from(&output);
                self.export_progress.percent = 100.0;
                self.export_log = Some(log_tail);
                self.notify(StatusMessage::Exported(output.display().to_string()));
                self.export_open = false;
            }
            ExportEvent::Failed { detail, log_tail } => {
                self.export_error = Some(detail.clone());
                self.export_log = Some(log_tail);
                self.notify(StatusMessage::ExportFailed(detail));
            }
            ExportEvent::Cancelled => {
                self.export_progress = RunningState::default();
                self.notify(StatusMessage::ExportCancelled);
            }
            ExportEvent::Progress { .. } | ExportEvent::Stage(_) => {}
        }
    }

    fn export_dialog(&mut self, ctx: &egui::Context) {
        if !self.export_open {
            return;
        }

        let running = self
            .export_running
            .as_ref()
            .map(|_| self.export_progress.clone());

        let smart_hint = match &self.smart_plan {
            Ok(plan) => format!(
                "{} {} ({:.2}%)   ·   {} {}   ·   {}",
                tr("smart.copy"),
                plan.copied,
                100.0 * plan.copied.as_secs_f64() / plan.duration.as_secs_f64(),
                tr("smart.encode"),
                plan.duration.saturating_sub(plan.copied),
                tr("smart.audio")
            ),
            Err(key) => format!("{}{}", tr(key), tr("smart.fallback")),
        };
        let cover_hint = if self.cover_pending.is_some() {
            Some(tr("cover.busy"))
        } else if self.export_cover().is_some() {
            Some(tr(
                if self
                    .export_output
                    .as_deref()
                    .and_then(cf_core::media::export::container_for)
                    == Some("mp4")
                {
                    "cover.embed"
                } else {
                    "cover.skip"
                },
            ))
        } else {
            None
        };
        let chapters_count = self.resolved_export_chapters().len();
        let chapters_hint = (chapters_count > 0)
            .then(|| tr("chapter.export_embed").replace("{}", &chapters_count.to_string()));
        let mut state = ExportDialogState {
            smart: &mut self.smart_enabled,
            smart_hint: &smart_hint,
            cover_hint: cover_hint.as_deref(),
            chapters_hint: chapters_hint.as_deref(),
            cover_busy: self.cover_pending.is_some(),
            output_text: &mut self.export_output_text,
            remember_export_dir: self.prefs.remember_export_dir,
            mode: self.export_mode,
            plan: self.export_plan.as_ref(),
            precise: self.export_precise_plan.as_ref(),
            blocker: self.export_blocker.clone(),
            compat: self.export_compat.as_ref(),
            output: self.export_output.as_deref(),
            running,
            error: self.export_error.as_deref(),
            log_tail: self.export_log.as_deref(),
        };

        let action = export::show(ctx, &self.palette, &mut state);

        match action {
            ExportAction::Close => {
                // Closing while a job runs hides the dialog but keeps it going.
                self.export_open = false;
            }
            ExportAction::Browse => self.pick_export_output(),
            ExportAction::OutputEdited => self.commit_output_text(),
            ExportAction::SetContainer(choice) => {
                // Same blur race as `Start`: fold in whatever the user just
                // typed so the chip rewrites the path they can see.
                self.commit_output_text();
                if let Some(current) = self.export_output.clone() {
                    let next = choice.apply(&current);
                    self.set_export_output(next);
                }
            }
            ExportAction::SetMode(mode) => {
                self.export_mode = mode;
                self.refresh_export_plan();
            }
            ExportAction::SetSpeed(speed) => {
                self.export_speed = speed;
                self.refresh_export_plan();
            }
            ExportAction::SetRememberExportDir(enabled) => {
                self.set_remember_export_dir(enabled);
            }
            ExportAction::SwitchToPrecise => {
                self.export_mode = ExportMode::Precise;
                self.refresh_export_plan();
            }
            ExportAction::Start => {
                // A click on the button blurs the path field in the same
                // frame, so `OutputEdited` would be overwritten by `Start`.
                // Commit here to keep the job pointed at the typed path.
                self.commit_output_text();
                self.start_export(ctx);
            }
            ExportAction::Cancel => {
                if let Some(worker) = &mut self.export_running {
                    worker.cancel();
                }
            }
            ExportAction::None => {}
        }
    }

    fn commit_timeline_edit(
        &mut self,
        label: &'static str,
        edit: impl FnOnce(&mut cf_core::Project) -> Result<(), cf_core::EditError>,
    ) {
        match self.history.commit(&mut self.project, label, edit) {
            Ok(()) => self.after_edit(),
            Err(err) => self.notify(StatusMessage::EditFailed(err.to_string())),
        }
    }

    fn timeline_panel(&mut self, ui: &mut Ui) {
        use cf_ui::widgets::timeline::{timeline, TimelineAction, TimelineInput};

        let p = self.palette;
        let content_end = self.duration().max(cf_core::Time::from_secs(1.0));

        let mut view = self.timeline_view;
        let width = (ui.available_width() - 24.0 - cf_ui::widgets::timeline_view::TRACK_HEAD_WIDTH)
            .max(1.0);
        // Keep pointer-to-time mapping stable throughout a trim or chapter drag.
        if self.drag.is_none() && self.chapter_drag.is_none() {
            view.layout(width, content_end, self.fit_timeline);
        }

        // Keep the playhead visible while playing.
        if self.follow_playhead && content_end > view.visible_duration() {
            let playhead = self.project.playhead;
            if playhead < view.scroll {
                view.scroll = playhead;
            } else if playhead > view.scroll.saturating_add(view.visible_duration()) {
                view.scroll = playhead.saturating_sub(view.visible_duration());
            }
        }

        self.timeline_view = view;
        let (actions, drawn_width) = {
            let selection = self.selection();
            let mut input = TimelineInput {
                can_paste: self.clip_clipboard.is_some(),
                cover: self.cover.as_ref().map(|(_, tex)| tex),
                cover_busy: self.cover_pending.is_some(),
                has_cover: self.cover.is_some()
                    || self.cover_pending.is_some()
                    || (!self.cover_removed
                        && self
                            .project
                            .sources
                            .iter()
                            .any(|s| s.info.cover_index().is_some())),
                view: &view,
                project: &self.project,
                playhead: self.project.playhead,
                selected: &selection,
                anchor: self.selected_clip,
                marquee: self.marquee.as_ref(),
                content_end,
                preview_quality: self.prefs.preview_quality,
                title: &tr("timeline.title"),
                empty_hint: &tr("timeline.empty"),
                drag: self.drag.as_ref(),
                chapter_drag: self.chapter_drag.as_ref(),
                chapter_edit: &mut self.chapter_edit,
                scrubbing: self.scrubbing,
                snapping: self.prefs.snapping,
                shortcuts: &self.prefs.shortcuts,
                edit: EditAvailability {
                    has_selection: self.selected_clip.is_some(),
                    can_undo: self.history.can_undo(),
                    can_redo: self.history.can_redo(),
                },
                icons: Some(&self.icons),
            };
            timeline(ui, &p, &mut input)
        };

        // Mirror the geometry the widget actually used so next frame's zoom
        // anchoring and scroll clamping agree with what was drawn.
        if drawn_width > 1.0 {
            self.timeline_view.width = drawn_width;
        }

        for action in actions {
            match action {
                TimelineAction::Seek { time, precise } => {
                    self.handle_timeline_seek(time, precise);
                }
                TimelineAction::Select(clip) => self.select_only(clip),
                TimelineAction::ToggleClip(id) => {
                    let mut ids = self.selection();
                    if !ids.remove(&id) {
                        ids.insert(id);
                    }
                    self.select_many(ids, Some(id));
                }
                TimelineAction::SelectRange(id) => self.range_select(id),
                TimelineAction::MarqueeStarted(state) => {
                    self.stop_playback();
                    self.marquee = Some(state);
                }
                TimelineAction::MarqueeSelection(ids, finished) => {
                    self.select_many(ids, self.selected_clip);
                    if finished {
                        self.marquee = None;
                    }
                }
                TimelineAction::MarqueeCancelled => {
                    if let Some(state) = self.marquee.take() {
                        self.select_many(state.original, state.anchor);
                    }
                }
                TimelineAction::ToggleSnapping => {
                    self.prefs.snapping = !self.prefs.snapping;
                    self.persist_prefs();
                }
                TimelineAction::CloseGap(time) => {
                    if self.project.gap_at(time).is_some() {
                        self.commit_timeline_edit("edit.close_gap", |p| {
                            p.close_gap_at(time);
                            Ok(())
                        });
                    }
                }
                TimelineAction::CloseAllGaps => self.commit_timeline_edit("edit.close_all", |p| {
                    p.close_all_gaps();
                    Ok(())
                }),
                TimelineAction::Ungroup(id) => {
                    self.commit_timeline_edit("edit.ungroup", |p| p.ungroup_clip(id))
                }
                TimelineAction::Scroll { dx_pixels } => {
                    let delta = cf_core::Time::from_secs(
                        (dx_pixels / self.timeline_view.px_per_sec) as f64,
                    );
                    let mut view = self.timeline_view;
                    if self.drag.as_ref().is_some_and(|d| d.edge == DragEdge::Body)
                        && !self.fit_timeline
                    {
                        view.scroll = view.scroll.saturating_add(delta).max(cf_core::Time::ZERO);
                    } else {
                        view.scroll_by(delta, content_end);
                    }
                    self.timeline_view = view;
                    self.follow_playhead = false;
                }
                TimelineAction::Zoom { anchor_x, factor } => {
                    let mut view = self.timeline_view;
                    view.zoom_at(anchor_x, factor, content_end);
                    self.fit_timeline = view.is_fitted(content_end);
                    self.follow_playhead = false;
                    ui.ctx().request_repaint();
                    self.timeline_view = view;
                }
                TimelineAction::SetPreviewQuality(quality) => {
                    self.prefs.preview_quality = quality;
                    self.persist_prefs();
                    self.change_preview_quality();
                }
                TimelineAction::Fit => {
                    let mut view = self.timeline_view;
                    self.fit_timeline = true;
                    ui.ctx().request_repaint();
                    view.fit(content_end);
                    self.timeline_view = view;
                    self.follow_playhead = false;
                }
                TimelineAction::DragStarted {
                    clip,
                    edge,
                    grab_offset,
                    press,
                } => {
                    self.stop_playback();
                    if !self.selection().contains(&clip) {
                        self.select_only(Some(clip));
                    }
                    let moving = if edge == DragEdge::Body {
                        self.project.moving_clips(&self.selection())
                    } else {
                        BTreeSet::from([clip])
                    };
                    let Some(grabbed) = self.project.clip(clip) else {
                        continue;
                    };
                    let mut origin = grabbed.clip.timeline_start;
                    let mut end = grabbed.clip.timeline_end();
                    for entry in self.project.clips().filter(|e| moving.contains(&e.clip.id)) {
                        origin = origin.min(entry.clip.timeline_start);
                        end = end.max(entry.clip.timeline_end());
                    }
                    let grab_offset = grab_offset
                        .saturating_add(grabbed.clip.timeline_start.saturating_sub(origin));
                    self.drag_before = Some(self.project.clone());
                    self.drag = Some(DragState {
                        moved: false,
                        clip,
                        edge,
                        press,
                        moving,
                        origin,
                        span: end.saturating_sub(origin),
                        grab_offset,
                        preview_at: origin,
                        snap: None,
                    });
                }
                TimelineAction::DragMoved { at, snap } => {
                    if let Some(drag) = &mut self.drag {
                        drag.moved = true;
                        drag.preview_at = at;
                        drag.snap = snap.is_snapped().then_some(snap);
                    }
                }
                TimelineAction::CoverFrame => self.cover_frame(),
                TimelineAction::CoverFile => {
                    self.pause_transport();
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("JPEG / PNG", &["jpg", "jpeg", "png"])
                        .pick_file()
                    {
                        self.prepare_cover(crate::cover::Input::File(path));
                    }
                }
                TimelineAction::CoverRemove => {
                    self.cover = None;
                    self.cover_pending = None;
                    self.cover_removed = true;
                }
                TimelineAction::Split => self.split_at_playhead(),
                TimelineAction::CopyClip => self.copy_clip(),
                TimelineAction::PasteClip => self.paste_clip(),
                TimelineAction::DuplicateClip => self.duplicate_clip(),
                TimelineAction::SplitAt(id, at) => self.split_clip_at(id, at),
                TimelineAction::Merge => self.merge_selected(),
                TimelineAction::Delete => self.delete_selected(),
                TimelineAction::Undo => self.undo(),
                TimelineAction::Redo => self.redo(),
                TimelineAction::DragFinished => self.commit_drag(),
                TimelineAction::DragCancelled => {
                    // Restore the snapshot: the preview never touched the
                    // project, but a cancelled drag should also clear state.
                    if let Some(before) = self.drag_before.take() {
                        self.project = before;
                    }
                    self.drag = None;
                }
                TimelineAction::AddChapter => self.add_chapter_at(self.project.playhead),
                TimelineAction::AddChapterAt(time) => self.add_chapter_at(time),
                TimelineAction::JumpChapter(id) => self.jump_to_chapter(id),
                TimelineAction::RenameChapter { id, title } => self.rename_chapter(id, title),
                TimelineAction::DeleteChapter(id) => self.delete_chapter(id),
                TimelineAction::ClearChapters => self.clear_chapters(),
                TimelineAction::ChaptersFromClips => self.generate_chapters_from_clips(),
                TimelineAction::CopyChaptersText => self.copy_chapters_text(ui.ctx()),
                TimelineAction::ChapterDragStarted { id } => {
                    if let Some(ch) = self.project.chapter(id) {
                        self.chapter_drag_before = Some(self.project.clone());
                        self.chapter_drag = Some(ChapterDragState {
                            id,
                            preview_at: ch.time,
                            snap: None,
                        });
                    }
                }
                TimelineAction::ChapterDragMoved { at, snap } => {
                    if let Some(drag) = &mut self.chapter_drag {
                        drag.preview_at = at;
                        drag.snap = snap.is_snapped().then_some(snap);
                    }
                }
                TimelineAction::ChapterDragFinished => self.commit_chapter_drag(),
                TimelineAction::ChapterDragCancelled => {
                    if let Some(before) = self.chapter_drag_before.take() {
                        self.project = before;
                    }
                    self.chapter_drag = None;
                }
            }
        }
    }

    fn add_chapter_at_playhead(&mut self) {
        self.add_chapter_at(self.project.playhead);
    }

    fn add_chapter_at(&mut self, time: cf_core::Time) {
        if self.project.sources.is_empty() {
            return;
        }
        let before = self.project.clone();
        let title = format!(
            "{} {}",
            tr("chapter.default_name"),
            self.project.chapters.len() + 1
        );
        self.project.add_chapter(time, title.clone());
        self.history
            .push("edit.chapter_add", before, self.project.clone());
        self.notify(StatusMessage::ChapterAdded(title));
    }

    fn jump_to_chapter(&mut self, id: cf_core::ChapterId) {
        let Some(time) = self.project.chapter(id).map(|ch| ch.time) else {
            return;
        };
        self.seek_keeping_playback(time, true);
    }

    fn rename_chapter(&mut self, id: cf_core::ChapterId, title: String) {
        let before = self.project.clone();
        if self.project.rename_chapter(id, title) {
            self.history
                .push("edit.chapter_rename", before, self.project.clone());
        }
    }

    fn delete_chapter(&mut self, id: cf_core::ChapterId) {
        let before = self.project.clone();
        if self.project.delete_chapter(id) {
            self.history
                .push("edit.chapter_delete", before, self.project.clone());
        }
    }

    fn clear_chapters(&mut self) {
        let before = self.project.clone();
        if self.project.clear_chapters() {
            self.history
                .push("edit.chapter_clear", before, self.project.clone());
        }
    }

    fn generate_chapters_from_clips(&mut self) {
        let before = self.project.clone();
        let added = self.project.chapters_from_clips();
        if added > 0 {
            self.history
                .push("edit.chapter_generate", before, self.project.clone());
            self.notify(StatusMessage::ChaptersGenerated(added));
        }
    }

    fn copy_chapters_text(&mut self, ctx: &Context) {
        if self.project.chapters.is_empty() {
            return;
        }
        let text = cf_core::format_chapters_text(&self.project.chapters);
        ctx.copy_text(text);
        self.notify(StatusMessage::ChaptersCopied(self.project.chapters.len()));
    }

    fn commit_chapter_drag(&mut self) {
        let Some(drag) = self.chapter_drag.take() else {
            return;
        };
        let Some(before) = self.chapter_drag_before.take() else {
            return;
        };
        let mut after = before.clone();
        if after.move_chapter(drag.id, drag.preview_at) {
            self.project = after;
            self.history
                .push("edit.chapter_move", before, self.project.clone());
        }
    }

    /// Applies the in-flight drag to the project as one undoable edit.
    fn commit_drag(&mut self) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        let Some(before) = self.drag_before.take() else {
            return;
        };

        let target = drag.preview_at;
        let frame_rate = self.active_frame_rate();

        let mut after = before.clone();
        let result = match drag.edge {
            DragEdge::Body => after
                .move_clips_or_reorder(&drag.moving, target)
                .map(|()| EditOutcome::Moved),
            DragEdge::Start => after
                .trim_clip(drag.clip, TrimEdge::Start, target, frame_rate)
                .map(|()| EditOutcome::Trimmed),
            DragEdge::End => after
                .trim_clip(drag.clip, TrimEdge::End, target, frame_rate)
                .map(|()| EditOutcome::Trimmed),
        };

        match result {
            Ok(outcome) => {
                if after == before {
                    return;
                }
                let label = outcome.label();
                self.project = after;
                self.history.push(label, before, self.project.clone());
                self.after_edit();
            }
            Err(err) => {
                // Leave the project exactly as it was and say why.
                self.notify(StatusMessage::EditFailed(err.to_string()));
            }
        }
    }

    // --- edit commands ---------------------------------------------------

    /// Splits the selected clip (or the clip under the playhead) at the playhead.
    fn split_at_playhead(&mut self) {
        let at = self.project.playhead;
        let clip_id = self
            .selected_clip
            .filter(|id| {
                self.project
                    .clip(*id)
                    .is_some_and(|e| e.clip.timeline_start < at && at < e.clip.timeline_end())
            })
            .or_else(|| {
                self.project
                    .video_track()
                    .and_then(|track| track.clip_at(at))
                    .map(|clip| clip.id)
            })
            .or(self.selected_clip);

        let Some(clip_id) = clip_id else {
            self.notify(StatusMessage::EditFailed(
                tr("edit.select_first").to_string(),
            ));
            return;
        };

        self.split_clip_at(clip_id, at);
    }

    fn split_clip_at(&mut self, clip_id: cf_core::ClipId, at: cf_core::Time) {
        let rate = self.active_frame_rate();
        let result = self
            .history
            .commit(&mut self.project, "edit.split", |project| {
                project.split_clip(clip_id, at, rate)
            });

        match result {
            Ok(()) => {
                if self.prefs.selection_follows_playhead {
                    self.sync_selection_to_playhead();
                } else {
                    self.select_only(Some(clip_id));
                }
                self.after_edit();
            }
            Err(err) => self.notify(StatusMessage::EditFailed(err.to_string())),
        }
    }

    fn selected_on_track(&self) -> impl DoubleEndedIterator<Item = &cf_core::Clip> {
        self.project
            .video_track()
            .into_iter()
            .flat_map(|t| &t.clips)
            .filter(|c| self.selected_clip == Some(c.id) || self.secondary_clips.contains(&c.id))
    }

    fn copy_clip(&mut self) {
        let clips: Vec<_> = self.selected_on_track().cloned().collect();
        if !clips.is_empty() {
            let notice = if clips.len() > 1 {
                "edit.copied_many"
            } else {
                "edit.copied"
            };
            self.clip_clipboard = Some(clips);
            self.notify(StatusMessage::ClipNotice(notice));
        }
    }
    fn paste_clip(&mut self) {
        if let Some(clips) = self.clip_clipboard.clone() {
            self.insert_copy(clips, "edit.paste");
        }
    }
    fn duplicate_clip(&mut self) {
        self.insert_copy(
            self.selected_on_track().cloned().collect(),
            "edit.duplicate",
        );
    }
    fn insert_copy(&mut self, clips: Vec<cf_core::Clip>, label: &'static str) {
        if clips.is_empty() {
            return;
        }
        let after = self.selected_on_track().next_back().map(|c| c.id);
        match self.history.commit(&mut self.project, label, |project| {
            project.insert_clip_copies(&clips, after)
        }) {
            Ok(ids) => {
                let primary = ids.last().copied();
                self.select_many(ids.into_iter().collect(), primary);
                self.after_edit();
                self.notify(StatusMessage::ClipNotice(label));
            }
            Err(cf_core::EditError::MissingSource(_)) => {
                self.clip_clipboard = None;
                self.notify(StatusMessage::ClipNotice("edit.source_removed"));
            }
            Err(err) => self.notify(StatusMessage::EditFailed(err.to_string())),
        }
    }

    fn delete_selected(&mut self) {
        let ids = self.selection();
        if ids.is_empty() {
            self.notify(StatusMessage::EditFailed(
                tr("edit.select_first").to_string(),
            ));
            return;
        };

        if self
            .history
            .commit(&mut self.project, "edit.delete", |project| {
                project.delete_clips(&ids)
            })
            .is_ok()
        {
            self.select_only(None);
            self.after_edit();
        }
    }

    /// Merges the selected clip with its neighbour across the nearest seam.
    fn merge_selected(&mut self) {
        let Some(clip_id) = self.selected_clip else {
            self.notify(StatusMessage::EditFailed(
                tr("edit.select_first").to_string(),
            ));
            return;
        };

        let Some((left, right)) = self.project.adjacent_pair_at(clip_id) else {
            self.notify(StatusMessage::EditFailed(
                tr("edit.no_neighbour").to_string(),
            ));
            return;
        };

        match self
            .history
            .commit(&mut self.project, "edit.merge", |project| {
                project.merge_clips(left, right)
            }) {
            Ok(MergeOutcome::Merged { kept, .. }) => {
                self.select_only(Some(kept));
                self.after_edit();
                self.notify(StatusMessage::ClipNotice("edit.merged"));
            }
            Ok(MergeOutcome::Grouped { .. }) => {
                // Both clips survive and are now grouped; keep the selection.
                self.select_only(Some(clip_id));
                self.after_edit();
                self.notify(StatusMessage::ClipNotice("edit.grouped"));
            }
            Err(err) => self.notify(StatusMessage::EditFailed(err.to_string())),
        }
    }

    fn undo(&mut self) {
        let before_playhead = self.project.playhead;
        match self.history.undo(&mut self.project) {
            Some(label) => {
                // The clip the user was looking at may be gone; drop the
                // selection rather than pointing at a stale id.
                if self
                    .selected_clip
                    .is_some_and(|id| self.project.clip(id).is_none())
                {
                    self.select_only(None);
                }
                if self.project.playhead != before_playhead {
                    self.sync_selection_to_playhead();
                }
                self.notify(StatusMessage::Undone(label));
                self.after_edit();
            }
            None => self.notify(StatusMessage::EditFailed(
                tr("edit.nothing_to_undo").to_string(),
            )),
        }
    }

    fn redo(&mut self) {
        let before_playhead = self.project.playhead;
        match self.history.redo(&mut self.project) {
            Some(label) => {
                if self
                    .selected_clip
                    .is_some_and(|id| self.project.clip(id).is_none())
                {
                    self.select_only(None);
                }
                if self.project.playhead != before_playhead {
                    self.sync_selection_to_playhead();
                }
                self.notify(StatusMessage::Redone(label));
                self.after_edit();
            }
            None => self.notify(StatusMessage::EditFailed(
                tr("edit.nothing_to_redo").to_string(),
            )),
        }
    }

    /// Shared post-edit bookkeeping: clamp the playhead, refresh the frame,
    /// and recompute the export plan (the clip shape may have changed).
    fn after_edit(&mut self) {
        self.secondary_clips
            .retain(|id| self.project.clip(*id).is_some());
        self.chapter_edit = None;
        let duration = self.duration();
        let playhead = self.project.playhead;
        let clamped = playhead.min(duration);
        self.project.set_playhead(clamped);
        if clamped != playhead || self.selected_clip.is_none() {
            self.sync_selection_to_playhead();
        }
        // The clip shape changed under the playhead; queued PCM may now map to
        // different source times.
        self.reset_audio();
        self.request_seek(false);
        self.refresh_export_plan();
    }

    // Native clipboard shortcuts are disabled so an empty OS clipboard
    // cannot swallow Ctrl+V. Restore egui's text commands for focused inputs.
    fn text_clipboard_shortcuts(ctx: &egui::Context) {
        use egui::{Event, Key};
        let paste = ctx.input_mut(|input| {
            let mut paste = false;
            for event in &mut input.events {
                let Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = event
                else {
                    continue;
                };
                let command = modifiers.command_only();
                let windows = cfg!(windows);
                if *key == Key::Copy
                    || (command && *key == Key::C)
                    || (windows && modifiers.ctrl && *key == Key::Insert)
                {
                    *event = Event::Copy;
                } else if *key == Key::Cut
                    || (command && *key == Key::X)
                    || (windows && modifiers.shift && *key == Key::Delete)
                {
                    *event = Event::Cut;
                } else if *key == Key::Paste
                    || (command && *key == Key::V)
                    || (windows && modifiers.shift && *key == Key::Insert)
                {
                    paste = true;
                }
            }
            paste
        });
        if paste {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            ctx.request_repaint();
        }
    }

    /// Keyboard shortcuts. Ignored while a modal is open or a drag is running.
    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        use cf_core::shortcuts::{ShortcutAction::*, ShortcutKey};
        if self.confirm_export_exit || (self.shortcuts_open && shortcuts::recording(ctx)) {
            return;
        }
        if ctx.egui_wants_keyboard_input() {
            Self::text_clipboard_shortcuts(ctx);
            return;
        }
        if self.settings_open
            || self.shortcuts_open
            || self.about_open
            || self.export_open
            || self.scrubbing
            || self.drag.is_some()
            || self.chapter_drag.is_some()
            || self.marquee.is_some()
            || ctx.dragged_id().is_some()
        {
            return;
        }
        // Preserve event order, including multiple presses in a single frame.
        let mut commands = Vec::new();
        ctx.input_mut(|i| {
            i.events.retain(|event| {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = event
                else {
                    return true;
                };
                let Some(binding) = cf_ui::shortcuts::binding(*key, *modifiers) else {
                    return true;
                };
                let action = self.prefs.shortcuts.resolve(binding);
                if action.is_none()
                    && (binding.ctrl
                        || binding.alt
                        || !matches!(
                            binding.key,
                            ShortcutKey::ArrowLeft | ShortcutKey::ArrowRight
                        ))
                {
                    return true;
                }
                commands.push((action, binding));
                false
            })
        });
        for (action, binding) in commands {
            match action {
                Some(PlayPause) if self.playing_preview => self.stop_playback(),
                Some(PlayPause) => self.start_playback(),
                Some(Split) => self.split_at_playhead(),
                Some(Merge) => self.merge_selected(),
                Some(Delete) => self.delete_selected(),
                Some(PrevCut) => self.jump_to_clip_edge(true),
                Some(NextCut) => self.jump_to_clip_edge(false),
                Some(AddChapter) => self.add_chapter_at_playhead(),
                Some(FitTimeline) => {
                    self.fit_timeline = true;
                    self.follow_playhead = false;
                }
                Some(CopyClip) => self.copy_clip(),
                Some(PasteClip) => self.paste_clip(),
                Some(DuplicateClip) => self.duplicate_clip(),
                Some(Undo) => self.undo(),
                Some(Redo) => self.redo(),
                Some(Export) => {
                    self.open_export();
                    break;
                }
                None => self.step_playhead(
                    if binding.key == ShortcutKey::ArrowLeft {
                        -1
                    } else {
                        1
                    },
                    binding.shift,
                ),
            }
        }
    }

    /// Removes an imported source and everything placed from it.
    fn remove_source(&mut self, ctx: &Context, source_id: cf_core::SourceId) {
        let Some(name) = self
            .project
            .sources
            .iter()
            .find(|source| source.id == source_id)
            .map(|source| source.display_name())
        else {
            return;
        };

        self.stop_playback();
        self.reset_audio();

        let before = self.project.clone();
        if !self.project.remove_source(source_id) {
            return;
        }

        if self.project.is_empty() {
            self.reset_empty_project(ctx);
            self.notify(StatusMessage::Ready);
            return;
        }

        // Forget the preview pointer so the next seek re-points the worker at
        // whatever is under the playhead now. No message is sent because the
        // stale source is only read when a seek asks for it.
        if self.preview_source == Some(source_id) {
            self.preview_source = None;
            self.awaiting = None;
            self.frame_texture = None;
        }

        self.select_only(None);
        self.history
            .push("edit.delete", before, self.project.clone());
        self.refresh_export_plan();
        self.request_seek(false);
        self.notify(StatusMessage::Imported(format!(
            "{}: {name}",
            tr("media.removed")
        )));
    }

    fn reset_empty_project(&mut self, ctx: &Context) {
        self.cover = None;
        self.cover_pending = None;
        self.cover_removed = false;
        self.smart_enabled = true;
        // Keep source IDs monotonic for outstanding imports and thumbnails.
        self.select_only(None);
        self.history = History::default();
        self.marquee = None;
        self.drag = None;
        self.drag_before = None;
        self.scrubbing = false;
        self.timecode_edit.cancel();
        self.preview_wheel.clear();
        self.timeline_view = Default::default();
        self.fit_timeline = true;
        self.follow_playhead = true;

        // A fresh channel discards late playback frames and EOF events.
        self.preview.send(PreviewRequest::Shutdown);
        self.finish_import_frame("superseded");
        self.preview = PreviewWorker::spawn(ctx.clone());
        self.preview_source = None;
        self.awaiting = None;
        self.frame_texture = None;
        self.frame_aspect = 16.0 / 9.0;
        self.samples = crate::preview::Samples::spawn(ctx.clone());
        self.pause_transport();
        self.deferred_seek = None;
        self.strip_texture = None;
        self.shown_strip = None;

        self.export_output = None;
        self.export_output_text.clear();
        self.export_range = ExportRange::default();
        self.export_mode = ExportMode::default();
        self.export_speed = EncoderSpeed::default();
        self.export_error = None;
        self.export_log = None;
        self.refresh_export_plan();
        if self.export_running.is_none() {
            self.export_open = false;
            self.export_progress = RunningState::default();
        }
    }

    /// Seek to the strictly previous or next boundary, including gap edges.
    fn jump_to_clip_edge(&mut self, start: bool) {
        let Some(track) = self.project.video_track() else {
            return;
        };
        let end = self.duration();
        let mut cuts = vec![cf_core::Time::ZERO, end];
        cuts.extend(
            track
                .clips
                .iter()
                .flat_map(|clip| [clip.timeline_start, clip.timeline_end()]),
        );
        cuts.sort_unstable();
        cuts.dedup();
        let at = self.project.playhead;
        let target = if start {
            cuts[cuts.partition_point(|&t| t < at).saturating_sub(1)]
        } else {
            cuts.get(cuts.partition_point(|&t| t <= at))
                .copied()
                .unwrap_or(end)
        };

        self.seek_keeping_playback(target, true);
    }

    fn media_sidebar(&mut self, ui: &mut Ui) {
        let p = self.palette;

        widgets::controls::section_label(ui, &p, &tr("media.sources"));
        ui.add_space(6.0);

        // Highlight the source belonging to the currently selected clip.
        let selected_source_index = self
            .selected_clip
            .and_then(|id| self.project.clip(id))
            .and_then(|entry| {
                self.project
                    .sources
                    .iter()
                    .position(|s| s.id == entry.clip.source_id)
            });

        let mut reveal = None;
        let mut remove = None;
        if let Some(action) = widgets::media_panel::source_list(
            ui,
            &p,
            &self.project.sources,
            selected_source_index,
            &self.pending_imports,
            Some(&self.icons),
        ) {
            match action {
                widgets::media_panel::SourceAction::Select(index) => {
                    reveal = self.project.sources.get(index).map(|s| s.id);
                }
                widgets::media_panel::SourceAction::Delete(index) => {
                    remove = self.project.sources.get(index).map(|s| s.id);
                }
            }
        }

        if let Some(source_id) = remove {
            self.remove_source(ui.ctx(), source_id);
        }

        // Jump the playhead to the first clip that uses the clicked source.
        if let Some(source_id) = reveal {
            let start = self
                .project
                .clips()
                .find(|entry| entry.clip.source_id == source_id)
                .map(|entry| entry.clip.timeline_start);
            if let Some(start) = start {
                self.stop_playback();
                self.set_playhead(start);
                self.request_seek(false);
            }
        }

        ui.add_space(14.0);
        widgets::controls::section_label(ui, &p, &tr("media.metadata"));
        ui.add_space(6.0);

        if !self.secondary_clips.is_empty() {
            let total = self
                .selected_on_track()
                .fold(cf_core::Time::ZERO, |sum, c| {
                    sum.saturating_add(c.duration())
                });
            ui.label(
                tr("media.selected_count")
                    .replace("{}", &(self.secondary_clips.len() + 1).to_string()),
            );
            ui.label(tr("media.selected_duration").replace("{}", &total.to_string()));
            return;
        }

        // Detail panel follows the selected clip's source.
        let selected = self
            .selected_clip
            .and_then(|id| self.project.clip(id))
            .and_then(|entry| self.project.source(entry.clip.source_id));
        egui::ScrollArea::vertical()
            .id_salt("clipforge_metadata")
            .show(ui, |ui| {
                widgets::media_panel::metadata(ui, &p, selected);
            });
    }

    fn engine_status_text(&self) -> String {
        match &self.engine {
            Some(info) => format!(
                "FFmpeg {} · {} · {}",
                info.version_label(),
                info.source.label(),
                if info.install.version.gpl {
                    "GPL"
                } else {
                    "LGPL"
                }
            ),
            None => tr("media.engine_missing").to_string(),
        }
    }

    /// Short audio-output indicator; only shown when audio is unavailable,
    /// because silence with no explanation is the worst possible state.
    fn audio_status_text(&self) -> Option<String> {
        if self.audio.is_available() {
            return None;
        }
        Some(format!(
            "{}: {}",
            tr("media.audio_unavailable"),
            self.audio.unavailable_reason().unwrap_or("unknown")
        ))
    }

    fn handle_transport(&mut self, action: TransportAction) {
        match action {
            TransportAction::PlayPause => {
                if self.playing_preview {
                    self.stop_playback();
                } else {
                    self.start_playback();
                }
            }
            TransportAction::MuteToggle => {
                self.prefs.preview_muted = !self.prefs.preview_muted;
                self.audio_prefs_dirty = true;
                self.audio.set_muted(self.prefs.preview_muted);
                if self.playing_preview {
                    self.reset_audio();
                    if !self.prefs.preview_muted {
                        self.begin_audio_from(self.project.playhead);
                    }
                }
            }
            TransportAction::Volume(value) => {
                self.prefs.preview_volume_milli = (value.clamp(0.0, 1.0) * 1000.0).round() as u16;
                self.audio.set_volume(self.prefs.preview_volume());
                self.audio_prefs_dirty = true;
            }
            TransportAction::PrevFrame => {
                self.stop_playback();
                self.set_playhead(crate::preview::step_frames(
                    self.project.playhead,
                    self.active_frame_rate(),
                    -1,
                    self.duration(),
                ));
                self.request_seek(true);
            }
            TransportAction::NextFrame => {
                self.stop_playback();
                self.set_playhead(crate::preview::step_frames(
                    self.project.playhead,
                    self.active_frame_rate(),
                    1,
                    self.duration(),
                ));
                self.request_seek(true);
            }
            TransportAction::CoverFrame => self.cover_frame(),
            TransportAction::Capture => self.capture_frame(),
            TransportAction::Seek(target) => {
                self.seek_keeping_playback(
                    target.clamp(cf_core::Time::ZERO, self.duration()),
                    true,
                );
            }
        }
    }

    /// Saves the frame under the playhead next to its source video.
    ///
    /// Synchronous: one FFmpeg call for a single frame takes a few hundred
    /// milliseconds even at 4K, and the alternative (a worker plus progress
    /// UI) is more machinery than a button that writes one file justifies.
    fn cover_frame(&mut self) {
        self.pause_transport();
        let Some((id, time)) = self.media_at(self.project.playhead) else {
            self.notify(StatusMessage::CaptureFailed(tr("status.capture_no_frame")));
            return;
        };
        if let (Some(source), Some(engine)) = (self.project.source(id), &self.engine) {
            self.prepare_cover(crate::cover::Input::Frame(
                engine.install.clone(),
                source.path().clone(),
                source.info.clone(),
                time,
            ));
        }
    }

    fn prepare_cover(&mut self, input: crate::cover::Input) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.cover_pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(crate::cover::prepare(input));
        });
    }

    fn poll_cover(&mut self, ctx: &Context) {
        let Some(rx) = &self.cover_pending else {
            return;
        };
        match rx.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(50));
                return;
            }
            Ok(Ok(snapshot)) => {
                let texture =
                    ctx.load_texture("cover", snapshot.preview, egui::TextureOptions::LINEAR);
                self.cover = Some((crate::cover::Attachment::Custom(snapshot.folder), texture));
                self.cover_removed = false;
            }
            Ok(Err(err)) => self.notify(StatusMessage::CaptureFailed(err)),
            Err(_) => self.notify(StatusMessage::CaptureFailed(tr("cover.failed"))),
        }
        self.cover_pending = None;
    }

    fn export_cover(&self) -> Option<crate::cover::Attachment> {
        if self.cover_removed {
            return None;
        }
        if let Some((cover, _)) = &self.cover {
            return Some(cover.clone());
        }
        self.original_cover.clone()
    }

    fn capture_frame(&mut self) {
        let Some((source_id, source_time)) = self.media_at(self.project.playhead) else {
            self.notify(StatusMessage::CaptureFailed(tr("status.capture_no_frame")));
            return;
        };
        let Some(engine) = &self.engine else {
            self.notify(StatusMessage::CaptureFailed(tr("status.engine_missing")));
            return;
        };
        let Some(source) = self.project.source(source_id) else {
            return;
        };

        let output = cf_core::media::capture::capture_path(
            source.path(),
            &self.prefs.capture_suffix,
            self.capture_image_format(),
            &self.captured_paths,
        );

        match cf_core::media::capture::capture_frame(
            &engine.install,
            source.path(),
            &source.info,
            source_time,
            &output,
        ) {
            Ok(path) => {
                log::info!("captured {} at {}", path.display(), source_time);
                // Remember it so a second capture in this session never picks
                // the same name, even before the file is visible on disk.
                self.captured_paths.push(path.clone());
                let name = file_label(&path);
                self.notify(StatusMessage::Captured(name));
            }
            Err(err) => {
                log::warn!("capture failed: {}", err.detail());
                self.notify(StatusMessage::CaptureFailed(err.detail()));
            }
        }
    }

    fn capture_image_format(&self) -> cf_core::media::ImageFormat {
        match self.prefs.capture_format {
            cf_core::CaptureFormat::Png => cf_core::media::ImageFormat::Png,
            cf_core::CaptureFormat::Jpg => cf_core::media::ImageFormat::Jpeg,
        }
    }

    fn pick_file(&mut self) {
        let mut dialog = rfd::FileDialog::new()
            .add_filter("Video", &["mp4", "mkv", "mov", "webm", "avi", "m4v"]);
        if let Some(dir) = &self.prefs.last_import_dir {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.prefs.last_import_dir = path.parent().map(|p| p.to_path_buf());
            self.persist_prefs();
            self.request_import(path);
        }
    }

    /// Public entry point for the startup arguments path.
    pub fn queue_import(&mut self, path: PathBuf) {
        self.request_import(path);
    }

    /// Kicks off a background import. Duplicate paths are ignored so dropping
    /// the same file twice does not produce two sources.
    fn request_import(&mut self, path: PathBuf) {
        // Re-importing an existing file selects it rather than adding a copy.
        if let Some(index) = self
            .project
            .sources
            .iter()
            .position(|source| source.path() == &path)
        {
            let source_id = self.project.sources[index].id;
            let start = self
                .project
                .clips()
                .find(|entry| entry.clip.source_id == source_id)
                .map(|entry| entry.clip.timeline_start);
            if let Some(start) = start {
                self.stop_playback();
                self.set_playhead(start);
                self.request_seek(false);
            }
            return;
        }

        if self.engine.is_none() && self.engine_error.is_some() {
            self.notify(StatusMessage::EngineMissing);
            return;
        }

        let id = self.project.alloc_source_id().0;
        self.pending_imports.push(
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
        );
        self.importer.import(path, id);
    }

    fn check_updates(&mut self, ctx: &Context) {
        if self.update_rx.is_none() {
            self.update_status = about::UpdateStatus::Checking;
            self.update_rx = Some(crate::update::check_async(ctx.clone()));
        }
    }

    fn poll_update(&mut self, ctx: &Context) {
        use crate::update::UpdateEvent;
        use about::UpdateStatus;
        if self.update_status == UpdateStatus::Idle {
            let delay = self.update_due.saturating_duration_since(Instant::now());
            if delay.is_zero() {
                self.check_updates(ctx);
            } else {
                ctx.request_repaint_after(delay);
            }
        }
        while let Some(event) = self.update_rx.as_ref().and_then(crate::update::poll) {
            self.update_status = match event {
                UpdateEvent::Progress(percent) => UpdateStatus::Downloading(percent),
                UpdateEvent::InstallerOpen => UpdateStatus::InstallerOpen,
                UpdateEvent::Available { tag, .. } | UpdateEvent::InstallerClosed(tag) => {
                    UpdateStatus::Available(tag)
                }
                UpdateEvent::UpToDate => UpdateStatus::Current,
                UpdateEvent::Failed(detail) => {
                    log::debug!("update check failed: {detail}");
                    UpdateStatus::Failed
                }
                UpdateEvent::DownloadFailed(tag, key, detail) => {
                    log::warn!("update download or launch failed: {detail}");
                    UpdateStatus::DownloadFailed(tag, key)
                }
            };
            if !matches!(
                self.update_status,
                UpdateStatus::Downloading(_) | UpdateStatus::InstallerOpen
            ) {
                self.update_rx = None;
            }
        }
    }

    fn download_update(&mut self, ctx: &Context) {
        use about::UpdateStatus;
        if self.update_rx.is_some() {
            return;
        }
        if let UpdateStatus::Available(tag) | UpdateStatus::DownloadFailed(tag, _) =
            &self.update_status
        {
            self.update_rx = Some(crate::update::installer::start(ctx.clone(), tag.clone()));
            self.update_status = UpdateStatus::Downloading(0);
        }
    }

    // Arc identity distinguishes a re-import even when undo reuses a source ID.
    fn enrich_source(
        &mut self,
        info: &Arc<cf_core::MediaInfo>,
        apply: impl Fn(&mut cf_core::MediaSource),
    ) {
        for project in std::iter::once(&mut self.project)
            .chain(self.drag_before.iter_mut())
            .chain(self.chapter_drag_before.iter_mut())
            .chain(self.history.snapshots_mut())
        {
            if let Some(source) = project
                .sources
                .iter_mut()
                .find(|s| Arc::ptr_eq(info, &s.info))
            {
                apply(source);
            }
        }
    }

    fn poll_imports(&mut self) {
        while let Some(event) = self.importer.try_recv() {
            match event {
                ImportEvent::Engine(result) => match result {
                    Ok(info) => {
                        log::info!(
                            "FFmpeg {} found via {}",
                            info.version_label(),
                            info.source.label()
                        );
                        self.engine = Some(info);
                        self.engine_error = None;
                    }
                    Err(error) => {
                        log::warn!("FFmpeg not found: {}", error.detail());
                        self.engine = None;
                        self.engine_error = Some(error);
                        self.notify(StatusMessage::EngineMissing);
                    }
                },
                ImportEvent::Started { path } => {
                    let name = file_label(&path);
                    self.notify(StatusMessage::Importing(name));
                }
                ImportEvent::Metadata {
                    source,
                    timing,
                    ready,
                } => {
                    let name = source.display_name();
                    self.pending_imports.retain(|pending| pending != &name);
                    // Place the source on the video track right away; P4 makes
                    // the resulting clip editable.
                    let clip_id = self.project.add_source(source);
                    let start = self
                        .project
                        .clip(clip_id)
                        .map(|entry| entry.clip.timeline_start)
                        .unwrap_or(cf_core::Time::ZERO);

                    self.select_only(Some(clip_id));
                    self.pause_transport();
                    self.project.set_playhead(start);
                    // Fit the view once, when the first clip arrives.
                    if self
                        .project
                        .video_track()
                        .is_some_and(|t| t.clips.len() == 1)
                    {
                        self.fit_timeline = true;
                    }
                    self.request_seek(false);
                    timing.mark("timeline", ready);
                    self.import_frame = Some((timing, Instant::now()));
                    self.notify(StatusMessage::Imported(name));
                }
                ImportEvent::Index { info, index } => {
                    self.enrich_source(&info, |s| s.keyframes = index.clone());
                    if self.export_open {
                        self.refresh_export_plan();
                    }
                }
                ImportEvent::Thumbs { info, strip } => {
                    self.enrich_source(&info, |s| s.thumbs = Some(strip.clone()));
                }
                ImportEvent::Failed { path, error } => {
                    let name = file_label(&path);
                    self.pending_imports.retain(|pending| pending != &name);
                    log::warn!("import of {} failed: {}", path.display(), error.detail());
                    self.notify(StatusMessage::ImportFailed(error.detail()));
                }
            }
        }
    }

    fn notify(&mut self, message: StatusMessage) {
        self.status = message;
        self.status_until = Some(Instant::now() + Duration::from_secs(4));
    }

    fn flush_audio_prefs(&mut self) {
        if std::mem::take(&mut self.audio_prefs_dirty) {
            self.persist_prefs();
        }
    }

    fn persist_prefs(&self) {
        #[cfg(test)]
        if let Some(path) = &self.test_prefs_path {
            self.prefs.save_to(path).unwrap();
            return;
        }
        if let Err(err) = self.prefs.save() {
            log::warn!("failed to save preferences: {err}");
        }
    }

    /// Applies theme and locale. The status text is stored as a key so it is
    /// re-translated after the locale switch rather than frozen in the old one.
    fn apply_preferences(&mut self, ctx: &Context, message: Option<StatusMessage>) {
        let prev_dark = self.palette.dark;
        i18n::set_locale(self.prefs.locale);
        self.palette = theme::apply(ctx, self.prefs.theme);
        if self.prefs.theme == ThemeMode::System {
            self.system_dark = self.palette.dark;
        }
        self.persist_prefs();
        if let Some(message) = message {
            self.notify(message);
        }
        // Discard the current mid-frame pass immediately so the window never
        // presents a half-old / half-new theme frame or waits for the next event.
        // Re-emit `SetTheme` on the replacement pass because pass 1's viewport
        // commands are discarded along with pass 1.
        if self.palette.dark != prev_dark {
            self.sync_native_theme = true;
        }
        ctx.request_discard("preferences changed");
        ctx.request_repaint();
    }

    /// Keeps `egui-winit`'s minimum inner size aligned with the active monitor
    /// scale factor, since `egui-winit` converts `min_inner_size` to physical
    /// pixels once at window creation and never updates it on DPI changes.
    fn sync_min_inner_size(&mut self, ctx: &Context) {
        let current = ctx.pixels_per_point();
        if !current.is_finite() || current <= 0.0 {
            return;
        }
        let changed = self
            .last_pixels_per_point
            .is_none_or(|prev| (prev - current).abs() > 1e-3);
        if changed {
            self.last_pixels_per_point = Some(current);
            ctx.request_repaint();
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::Vec2::from(
                crate::win_dpi::MIN_WINDOW_SIZE,
            )));
        }
    }

    fn maybe_follow_system_theme(&mut self, ctx: &Context) {
        if self.prefs.theme != ThemeMode::System {
            return;
        }
        if self.last_theme_check.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_theme_check = Instant::now();
        let dark = theme::resolve_dark(ThemeMode::System);
        if dark != self.system_dark {
            self.system_dark = dark;
            self.palette = theme::apply(ctx, ThemeMode::System);
            ctx.request_repaint();
        }
    }

    fn handle_dropped_files(&mut self, ctx: &Context) {
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        for path in dropped {
            self.request_import(path);
        }
    }

    fn draw_drop_overlay(&self, ctx: &Context) {
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if hovering && !self.settings_open && !self.shortcuts_open && !self.about_open {
            widgets::drop_overlay::drop_overlay(
                ctx,
                &self.palette,
                &tr("drop.title"),
                &tr("drop.subtitle"),
            );
        }
    }

    fn dialogs(&mut self, ctx: &Context) {
        if self.shortcuts_open {
            let before = self.prefs.shortcuts.clone();
            self.shortcuts_open = !shortcuts::show(ctx, &self.palette, &mut self.prefs.shortcuts);
            if before != self.prefs.shortcuts {
                self.persist_prefs();
                self.notify(StatusMessage::SettingsSaved);
            }
        }

        if self.settings_open {
            let p = self.palette;
            let was_follow = self.prefs.selection_follows_playhead;
            match settings::show(ctx, &p, &mut self.prefs) {
                settings::SettingsAction::Close => self.settings_open = false,
                settings::SettingsAction::Changed => {
                    if !was_follow && self.prefs.selection_follows_playhead {
                        self.sync_selection_to_playhead();
                    }
                    self.apply_preferences(ctx, Some(StatusMessage::SettingsSaved));
                }
                settings::SettingsAction::None => {}
            }
        }

        if self.about_open {
            let logo = if self.palette.dark {
                self.logo_dark.as_ref()
            } else {
                self.logo_light.as_ref()
            };
            match about::show(
                ctx,
                &self.palette,
                logo,
                &self.icons,
                env!("CARGO_PKG_VERSION"),
                self.font,
                &self.update_status,
            ) {
                Some(about::Action::Close) => self.about_open = false,
                Some(about::Action::Check) => self.check_updates(ctx),
                Some(about::Action::Download) => self.download_update(ctx),
                None => {}
            }
        }
    }
}

impl eframe::App for ClipForgeApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.export_logic(ctx);
    }

    fn on_exit(&mut self) {
        self.shutdown_export();
        self.flush_audio_prefs();
        self.preview.send(PreviewRequest::Shutdown);
        self.importer.shutdown();
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_imports();
        self.poll_cover(&ctx);
        // A scrub paints the nearest keyframe before anything else this frame;
        // the exact frame, when it lands, replaces it.
        if let Some((key, frame)) = self.samples.take() {
            if self.shown_strip != Some(key) {
                self.shown_strip = Some(key);
                self.frame_aspect = frame.width as f32 / frame.height as f32;
                Self::upload_frame(
                    &mut self.strip_texture,
                    &ctx,
                    &frame.rgba,
                    frame.width as usize,
                    frame.height as usize,
                );
            }
        }
        self.poll_preview(&ctx);
        self.poll_audio(&ctx);
        self.poll_update(&ctx);
        self.handle_shortcuts(&ctx);
        self.sync_min_inner_size(&ctx);
        // One deferred pass after the last size change also covers a skipped
        // presentation during swap-chain reconfiguration. Never poll at idle.
        let size = ui.max_rect().size();
        if size.x > 0. && size.y > 0. && self.last_client_size != Some(size) {
            self.last_client_size = Some(size);
            ctx.request_repaint_after(Duration::from_millis(60));
        }
        self.maybe_follow_system_theme(&ctx);
        if self.sync_native_theme {
            self.sync_native_theme = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(if self.palette.dark {
                egui::SystemTheme::Dark
            } else {
                egui::SystemTheme::Light
            }));
        }
        self.handle_dropped_files(&ctx);

        let p = self.palette;

        // Single-edge hairlines instead of 4-sided panel strokes prevent double
        // seams between adjacent panels and harsh lines along window edges.
        let toolbar_resp = Panel::top("clipforge_toolbar")
            .exact_size(Metrics::TOOLBAR_HEIGHT)
            .frame(Frame::new().fill(p.bg_panel).inner_margin(Margin {
                left: 14,
                right: if cfg!(windows) { 0 } else { 14 },
                ..Default::default()
            }))
            .show(ui, |ui| self.toolbar(&ctx, ui));
        ui.painter().line_segment(
            [
                toolbar_resp.response.rect.left_bottom(),
                toolbar_resp.response.rect.right_bottom(),
            ],
            Stroke::new(1.0, p.divider),
        );

        let status_resp = Panel::bottom("clipforge_status")
            .exact_size(Metrics::STATUS_HEIGHT)
            .frame(
                Frame::new()
                    .fill(p.bg_panel)
                    .inner_margin(Margin::symmetric(14, 0)),
            )
            .show(ui, |ui| self.status_bar(ui));
        ui.painter().line_segment(
            [
                status_resp.response.rect.left_top(),
                status_resp.response.rect.right_top(),
            ],
            Stroke::new(1.0, p.divider),
        );

        // Leave room for the preview and transport when shrinking a window
        // that previously had a tall timeline panel.
        let timeline_max = (ui.available_height() - 210.).clamp(160., 440.);
        let timeline_resp = Panel::bottom("clipforge_timeline")
            .resizable(true)
            .default_size(Metrics::TIMELINE_DEFAULT_HEIGHT)
            .min_size(160.0)
            .max_size(timeline_max)
            .frame(Frame::new().fill(p.bg_panel).inner_margin(Margin::ZERO))
            .show(ui, |ui| self.timeline_panel(ui));
        ui.painter().line_segment(
            [
                timeline_resp.response.rect.left_top(),
                timeline_resp.response.rect.right_top(),
            ],
            Stroke::new(1.0, p.divider),
        );

        if self.project.is_empty() && self.pending_imports.is_empty() {
            CentralPanel::default()
                .frame(Frame::new().fill(p.bg_stage).inner_margin(Margin::ZERO))
                .show(ui, |ui| self.preview_panel(ui));
        } else {
            let media_resp = Panel::right("clipforge_media")
                .resizable(true)
                .default_size(284.0)
                .min_size(230.0)
                .max_size(420.0)
                .frame(
                    Frame::new()
                        .fill(p.bg_panel)
                        .inner_margin(Margin::symmetric(14, 12)),
                )
                .show(ui, |ui| self.media_sidebar(ui));
            ui.painter().line_segment(
                [
                    media_resp.response.rect.left_top(),
                    media_resp.response.rect.left_bottom(),
                ],
                Stroke::new(1.0, p.divider),
            );

            CentralPanel::default()
                .frame(Frame::new().fill(p.bg_stage).inner_margin(Margin::ZERO))
                .show(ui, |ui| self.preview_panel(ui));
        }

        if self.confirm_export_exit {
            let action = export::confirm_exit(&ctx, &self.palette);
            self.resolve_export_exit(&ctx, action);
        } else {
            self.dialogs(&ctx);
            self.export_dialog(&ctx);
        }
        self.draw_drop_overlay(&ctx);
    }
}

/// Accumulates mouse wheel / trackpad deltas over the preview viewport into
/// discrete playhead steps.
#[derive(Clone, Debug, Default)]
struct PreviewWheel {
    line_accum: f32,
    point_accum: f32,
    last_event: Option<Instant>,
}

impl PreviewWheel {
    /// Trackpad logical pixels required for one discrete step.
    const POINT_STEP: f32 = 24.0;
    /// Clear leftover fractional accumulation after a pause.
    const IDLE_RESET: Duration = Duration::from_millis(300);

    fn clear(&mut self) {
        self.line_accum = 0.0;
        self.point_accum = 0.0;
        self.last_event = None;
    }

    fn push(&mut self, unit: egui::MouseWheelUnit, delta: egui::Vec2, now: Instant) -> i64 {
        if self
            .last_event
            .is_some_and(|prev| now.saturating_duration_since(prev) >= Self::IDLE_RESET)
        {
            self.line_accum = 0.0;
            self.point_accum = 0.0;
        }
        self.last_event = Some(now);

        // Scroll down (negative y) or right (negative x) advances forward (`->`);
        // scroll up or left steps backward (`<-`).
        let raw = if delta.y.abs() >= delta.x.abs() {
            -delta.y
        } else {
            -delta.x
        };
        if !raw.is_finite() || raw == 0.0 {
            return 0;
        }

        match unit {
            egui::MouseWheelUnit::Line => {
                if self.line_accum != 0.0 && self.line_accum.signum() != raw.signum() {
                    self.line_accum = 0.0;
                }
                self.line_accum += raw;
                let steps = self.line_accum.trunc() as i64;
                self.line_accum -= steps as f32;
                steps
            }
            egui::MouseWheelUnit::Point => {
                if self.point_accum != 0.0 && self.point_accum.signum() != raw.signum() {
                    self.point_accum = 0.0;
                }
                self.point_accum += raw;
                let steps = (self.point_accum / Self::POINT_STEP).trunc() as i64;
                self.point_accum -= steps as f32 * Self::POINT_STEP;
                steps
            }
            egui::MouseWheelUnit::Page => {
                if raw > 0.0 {
                    1
                } else {
                    -1
                }
            }
        }
    }
}

/// Which edit a drag commit produced, used for the undo label.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum EditOutcome {
    Moved,
    Trimmed,
}

impl EditOutcome {
    fn label(self) -> &'static str {
        match self {
            Self::Moved => "edit.move",
            Self::Trimmed => "edit.trim",
        }
    }
}

/// Source path used to derive a default output name for a segment list.
fn real_output_stem(
    project: &cf_core::Project,
    segments: &[cf_core::media::export::Segment],
) -> std::path::PathBuf {
    segments
        .first()
        .and_then(|segment| project.source(segment.source_id))
        .map(|source| source.path().clone())
        .unwrap_or_else(|| std::path::PathBuf::from("output.mp4"))
}

/// `clip.mp4` becomes `clip-edited.mp4` inside `preferred_dir` (when provided)
/// or next to the source video otherwise.
fn default_export_path(
    source: &std::path::Path,
    preferred_dir: Option<&std::path::Path>,
) -> PathBuf {
    let stem = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "output".to_owned());
    let ext = source
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_else(|| "mp4".to_owned());

    let name = format!("{stem}-edited.{ext}");
    preferred_dir
        .or_else(|| source.parent())
        .map(|parent| parent.join(&name))
        .unwrap_or_else(|| PathBuf::from(name))
}

fn file_label(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn load_brand_textures(
    ctx: &Context,
) -> (
    Option<TextureHandle>,
    Option<TextureHandle>,
    Option<TextureHandle>,
) {
    (
        // The 3D mark carries its own dark tile, so it works unchanged on a
        // light or dark dialog. The old light/dark pair is kept in the repo but
        // no longer loaded, otherwise About would show a different logo than
        // the taskbar and Explorer.
        load_png(
            ctx,
            "clipforge_logo_light",
            include_bytes!("../../../assets/icons/logo-3d-256.png"),
        ),
        load_png(
            ctx,
            "clipforge_logo_dark",
            include_bytes!("../../../assets/icons/logo-3d-256.png"),
        ),
        load_png(
            ctx,
            "clipforge_mark",
            include_bytes!("../../../assets/icons/icon-64.png"),
        ),
    )
}

fn load_png(ctx: &Context, name: &str, bytes: &[u8]) -> Option<TextureHandle> {
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
    Some(ctx.load_texture(name, color, egui::TextureOptions::LINEAR))
}

#[cfg(test)]
mod project_tests {
    use super::*;

    fn add_video(app: &mut ClipForgeApp, name: &str) -> cf_core::SourceId {
        let info = cf_core::media::probe::parse(
            std::path::Path::new(name),
            include_bytes!("../../../tests/fixtures/ffprobe/sample_h264.json"),
        )
        .unwrap();
        let id = app.project.alloc_source_id();
        app.selected_clip = Some(app.project.add_source(cf_core::MediaSource::new(
            id,
            info,
            cf_core::KeyframeIndex::new(vec![cf_core::Time::ZERO]),
        )));
        id
    }

    mod timeline_input {
        use super::*;
        use cf_core::Time;
        use egui::{pos2, vec2, Event, Key, Modifiers, PointerButton as Button, Pos2, Rect};

        struct Harness {
            ctx: Context,
            app: ClipForgeApp,
            clock: f64,
            body: Rect,
            magnet: Pos2,
            bar: Pos2,
            _dir: tempfile::TempDir,
        }
        impl Harness {
            fn new(count: usize) -> Self {
                let ctx = Context::default();
                let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
                let dir = tempfile::tempdir().unwrap();
                app.test_prefs_path = Some(dir.path().join("prefs.json"));
                for i in 0..count {
                    add_video(&mut app, &format!("clip{i}.mp4"));
                }
                let mut h = Self {
                    ctx,
                    app,
                    clock: 0.,
                    body: Rect::NOTHING,
                    magnet: Pos2::ZERO,
                    bar: Pos2::ZERO,
                    _dir: dir,
                };
                h.frame(vec![]);
                h.frame(vec![]);
                h
            }
            fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
                self.clock += 0.05;
                let mut out = self.ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            Pos2::ZERO,
                            vec2(
                                1200.,
                                if self.app.settings_open || self.app.shortcuts_open {
                                    950.
                                } else {
                                    380.
                                },
                            ),
                        )),
                        time: Some(self.clock),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        self.app.handle_shortcuts(&self.ctx);
                        ui.allocate_ui(vec2(ui.available_width(), Metrics::TOOLBAR_HEIGHT), |ui| {
                            self.app.toolbar(&self.ctx, ui);
                        });
                        if self.app.export_running.is_some() {
                            ui.allocate_ui(
                                vec2(ui.available_width(), Metrics::STATUS_HEIGHT),
                                |ui| {
                                    self.app.status_bar(ui);
                                },
                            );
                            if self.app.confirm_export_exit {
                                let action = export::confirm_exit(&self.ctx, &self.app.palette);
                                self.app.resolve_export_exit(&self.ctx, action);
                            } else {
                                self.app.export_dialog(&self.ctx);
                            }
                        }
                        let id = ui.scope_id();
                        self.app.timeline_panel(ui);
                        if self.app.settings_open || self.app.shortcuts_open {
                            self.app.dialogs(&self.ctx);
                        }
                        self.body = self
                            .ctx
                            .read_response(id.with("timeline_body"))
                            .unwrap()
                            .rect;
                        self.magnet = self
                            .ctx
                            .read_response(id.with("timeline_magnet"))
                            .unwrap()
                            .rect
                            .center();
                        self.bar = self
                            .ctx
                            .read_response(id.with("timeline_scroll"))
                            .unwrap()
                            .rect
                            .center();
                    },
                );
                out.textures_delta.clear();
                out
            }
            fn at(&self, seconds: f64) -> Pos2 {
                pos2(
                    self.body.right() - self.app.timeline_view.width
                        + self.app.timeline_view.time_to_x(Time::from_secs(seconds)),
                    self.body.top() + 65.,
                )
            }
            fn button(&mut self, pos: Pos2, button: Button, pressed: bool) {
                self.frame(vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ]);
            }
            fn drag(&mut self, start: Pos2, end: Pos2, button: Button) {
                self.button(start, button, true);
                self.frame(vec![Event::PointerMoved(end)]);
                self.button(end, button, false);
            }
            fn click(&mut self, pos: Pos2, button: Button) {
                self.button(pos, button, true);
                self.button(pos, button, false);
                self.frame(vec![]);
            }
            fn key(&mut self, key: Key, modifiers: Modifiers) {
                for pressed in [true, false] {
                    self.frame(vec![Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers,
                    }]);
                }
            }
            fn dialog_text(&mut self, label: &str) -> Option<Pos2> {
                self.frame(vec![])
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(t)
                            if t.galley.text() == label && shape.clip_rect.contains(t.pos) =>
                        {
                            Some(t.pos + t.galley.size() * 0.5)
                        }
                        _ => None,
                    })
            }
            fn click_dialog_text(&mut self, label: &str) {
                let pos = self
                    .dialog_text(label)
                    .unwrap_or_else(|| panic!("missing {label}"));
                self.click(pos, Button::Primary);
            }
            fn click_toolbar_icon(&mut self, icon: cf_ui::icons::Icon) {
                let texture = self.app.icons.get(icon).unwrap().id();
                let center = self
                    .frame(vec![])
                    .shapes
                    .into_iter()
                    .find_map(|shape| match shape.shape {
                        egui::Shape::Mesh(mesh) if mesh.texture_id == texture => {
                            Some(mesh.calc_bounds().center())
                        }
                        _ => None,
                    })
                    .expect("toolbar icon");
                #[cfg(windows)]
                {
                    let scale = self.ctx.pixels_per_point();
                    let width = (1200. * scale) as i32;
                    let y = (center.y * scale) as i32;
                    assert!(!crate::title_bar::is_caption(
                        (center.x * scale) as i32,
                        y,
                        width
                    ));
                    assert!(crate::title_bar::is_caption(width / 2, y, width));
                }
                self.click(center, Button::Primary);
                for _ in 0..4 {
                    self.frame(vec![]);
                }
            }
            fn modified_press(&mut self, pos: Pos2, modifiers: Modifiers) {
                self.frame(vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: Button::Primary,
                        pressed: true,
                        modifiers,
                    },
                ]);
            }
            fn modified_click(&mut self, time: f64, mods: Modifiers) {
                let pos = self.at(time);
                self.modified_press(pos, mods);
                self.button(pos, Button::Primary, false);
                self.frame(vec![]);
            }
            fn ids(&self) -> Vec<cf_core::ClipId> {
                self.app
                    .project
                    .video_track()
                    .unwrap()
                    .clips
                    .iter()
                    .map(|c| c.id)
                    .collect()
            }
            fn menu(&mut self, at: f64, key: &'static str) {
                self.click(self.at(at), Button::Secondary);
                let out = self.frame(vec![]);
                let label = tr(key);
                let pos = out
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == label => {
                            Some(t.pos + t.galley.size() * 0.5)
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing menu item {key}"));
                self.click(pos, Button::Primary);
            }
            fn start(&self, i: usize) -> Time {
                self.app.project.video_track().unwrap().clips[i].timeline_start
            }
            fn zoom(&mut self, factor: f32) {
                self.frame(vec![Event::PointerMoved(self.at(0.)), Event::Zoom(factor)]);
                self.frame(vec![]);
            }
        }

        #[test]
        fn hidden_export_reopens_without_resetting_the_job() {
            let mut h = Harness::new(1);
            let (worker, _tx) = ExportWorker::test_channel();
            h.app.export_running = Some(worker);
            h.app.export_output = Some("existing.mp4".into());
            h.app.export_output_text = "existing.mp4".into();
            h.app.export_error = Some("retained".into());
            h.app.export_progress.percent = 42.;
            h.click_toolbar_icon(cf_ui::icons::Icon::Export);
            assert!(h.app.export_open);
            h.click_dialog_text(&tr("export.hide"));
            assert!(!h.app.export_open);
            h.click_dialog_text(&h.app.export_progress.status());
            assert!(h.app.export_open);
            h.frame(vec![]);
            h.frame(vec![]);
            h.click_dialog_text(&tr("export.hide"));
            assert!(!h.app.export_open);
            h.key(Key::E, Modifiers::COMMAND);
            assert!(h.app.export_open);
            assert!(h.app.export_running.is_some());
            assert_eq!(
                h.app.export_output.as_deref(),
                Some(std::path::Path::new("existing.mp4"))
            );
            assert_eq!(h.app.export_output_text, "existing.mp4");
            assert_eq!(h.app.export_error.as_deref(), Some("retained"));
            assert_eq!(h.app.export_progress.percent, 42.);
        }

        #[test]
        fn export_close_intercepts_until_confirmed_or_finished() {
            let mut h = Harness::new(1);
            let (worker, tx) = ExportWorker::test_channel();
            h.app.export_running = Some(worker);
            let mut close = egui::RawInput::default();
            close
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .events
                .push(egui::ViewportEvent::Close);
            let out = h.ctx.run_logic(&close, |ctx| h.app.export_logic(ctx));
            assert!(out.viewport_commands[&egui::ViewportId::ROOT]
                .contains(&egui::ViewportCommand::CancelClose));
            assert!(h.app.confirm_export_exit);
            h.key(Key::E, Modifiers::COMMAND);
            assert!(!h.app.export_open);
            h.click_dialog_text(&tr("export.keep_exporting"));
            assert!(!h.app.confirm_export_exit);
            assert!(!h.app.export_running.as_ref().unwrap().is_cancelling());

            let _ = h.ctx.run_logic(&close, |ctx| h.app.export_logic(ctx));
            tx.send(ExportEvent::Succeeded {
                output: h._dir.path().join("done.mp4"),
                log_tail: String::new(),
            })
            .unwrap();
            let _ = h
                .ctx
                .run_logic(&Default::default(), |ctx| h.app.export_logic(ctx));
            assert!(!h.app.confirm_export_exit);
            assert!(h.app.export_running.is_none());

            let (worker, _tx) = ExportWorker::test_channel();
            h.app.export_running = Some(worker);
            let _ = h.ctx.run_logic(&close, |ctx| h.app.export_logic(ctx));
            let out = h.ctx.run_logic(&Default::default(), |ctx| {
                h.app.resolve_export_exit(ctx, export::ExitAction::Abort)
            });
            assert!(out.viewport_commands[&egui::ViewportId::ROOT]
                .contains(&egui::ViewportCommand::Close));
            assert!(h.app.export_running.is_none());
            let out = h.ctx.run_logic(&close, |ctx| h.app.export_logic(ctx));
            assert!(!out
                .viewport_commands
                .values()
                .flatten()
                .any(|cmd| *cmd == egui::ViewportCommand::CancelClose));
        }

        #[test]
        fn settings_and_shortcuts_are_independent() {
            let mut h = Harness::new(1);
            h.click_toolbar_icon(cf_ui::icons::Icon::Settings);
            assert!(h.app.settings_open && !h.app.shortcuts_open);
            assert!(h.dialog_text(&tr("settings.title")).is_some());
            assert!(h.dialog_text(&tr("shortcuts.title")).is_none());
            h.click_dialog_text(&tr("settings.done"));
            assert!(!h.app.settings_open);
            h.click_toolbar_icon(cf_ui::icons::Icon::Keyboard);
            assert!(h.dialog_text(&tr("shortcuts.title")).is_some());
            let panel = h.frame(vec![]);
            for action in cf_core::shortcuts::ShortcutAction::ALL {
                let name = cf_ui::shortcuts::label(action);
                assert!(panel.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==name && s.clip_rect.contains(t.pos))),"missing {name}");
            }
            h.key(Key::E, Modifiers::COMMAND);
            assert!(!h.app.export_open);
            h.key(Key::Escape, Modifiers::NONE);
            assert!(!h.app.shortcuts_open);
        }

        #[test]
        fn shortcut_panel_record_cancel_persist_and_reset() {
            use cf_core::shortcuts::{ShortcutAction::*, ShortcutKey, ShortcutMap};
            let mut h = Harness::new(1);
            h.app.set_playhead(Time::from_secs(2.));
            h.click_toolbar_icon(cf_ui::icons::Icon::Keyboard);
            assert!(h.app.shortcuts_open && !h.app.settings_open);
            h.click_dialog_text("M");
            assert!(shortcuts::recording(&h.ctx));
            h.key(Key::ControlLeft, Modifiers::CTRL);
            assert!(shortcuts::recording(&h.ctx));
            h.key(Key::S, Modifiers::NONE);
            let conflict = tr("shortcuts.conflict").replace("{}", &tr("shortcuts.split"));
            assert!(h.dialog_text(&conflict).is_some());
            assert_eq!(
                h.app.prefs.shortcuts.binding(Merge),
                Merge.default_binding()
            );
            assert_eq!(h.app.project.clips().count(), 1);
            h.key(Key::Escape, Modifiers::NONE);
            assert!(h.app.shortcuts_open && !shortcuts::recording(&h.ctx));
            h.click_dialog_text("S");
            h.key(Key::K, Modifiers::NONE);
            assert!(!shortcuts::recording(&h.ctx));
            let path = h.app.test_prefs_path.clone().unwrap();
            assert_eq!(
                Preferences::load_from(&path)
                    .unwrap()
                    .shortcuts
                    .binding(Split)
                    .key,
                ShortcutKey::K
            );
            assert!(h.dialog_text("K").is_some());
            h.click_dialog_text(&tr("shortcuts.done"));
            assert!(!h.app.shortcuts_open);
            h.key(Key::S, Modifiers::NONE);
            assert_eq!(h.app.project.clips().count(), 1);
            h.key(Key::K, Modifiers::NONE);
            assert_eq!(h.app.project.clips().count(), 2);
            h.click_toolbar_icon(cf_ui::icons::Icon::Keyboard);
            assert!(h.app.shortcuts_open && !h.app.settings_open);
            h.click_dialog_text("M");
            h.key(Key::K, Modifiers::NONE);
            assert!(h.dialog_text(&conflict).is_some());
            h.click_dialog_text(&tr("shortcuts.reset"));
            assert!(!shortcuts::recording(&h.ctx));
            assert!(h.dialog_text(&conflict).is_none());
            assert_eq!(h.app.prefs.shortcuts, ShortcutMap::default());
            assert_eq!(
                Preferences::load_from(&path).unwrap().shortcuts,
                ShortcutMap::default()
            );
        }

        #[test]
        fn shortcut_exact_modifiers_and_export() {
            let mut h = Harness::new(1);
            h.app.set_playhead(Time::from_secs(2.));
            h.key(Key::S, Modifiers::SHIFT);
            h.key(Key::S, Modifiers::ALT);
            assert_eq!(h.app.project.clips().count(), 1);
            let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
            h.key(Key::C, ctrl);
            assert!(h.app.clip_clipboard.is_some());
            assert!(h.app.project.chapters.is_empty());
            h.key(Key::C, Modifiers::NONE);
            assert_eq!(h.app.project.chapters.len(), 1);
            h.key(Key::Z, ctrl);
            assert!(h.app.project.chapters.is_empty());
            h.key(Key::Z, ctrl | Modifiers::SHIFT);
            assert_eq!(h.app.project.chapters.len(), 1);
            h.key(Key::E, ctrl);
            assert!(h.app.export_open);
        }

        #[test]
        fn batch_marquee_reorder_and_cancel() {
            let mut h = Harness::new(3);
            let ids = h.ids();
            let before = h.app.project.clone();
            let start = h.at(12.4) + vec2(0., 50.);
            let end = h.at(5.);
            h.button(start, Button::Primary, true);
            h.frame(vec![Event::PointerMoved(end)]);
            let pair = BTreeSet::from([ids[1], ids[2]]);
            assert_eq!(h.app.selection(), pair);
            h.button(end, Button::Primary, false);
            h.button(h.at(10.), Button::Primary, true);
            assert_eq!(h.app.drag.as_ref().unwrap().moving, pair);
            h.frame(vec![Event::PointerMoved(h.at(6.))]);
            assert_eq!(h.app.drag.as_ref().unwrap().preview_at, Time::ZERO);
            h.key(Key::Escape, Modifiers::NONE);
            h.button(h.at(6.), Button::Primary, false);
            assert_eq!(h.app.project, before);
            assert_eq!(h.app.selection(), pair);
            h.drag(h.at(6.), h.at(2.), Button::Primary);
            assert_eq!(h.ids(), [ids[1], ids[2], ids[0]]);
            assert_eq!(h.app.history.len(), 1);
            h.key(Key::Z, Modifiers::COMMAND);
            assert_eq!(h.app.project, before);
            h.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
            assert_eq!(h.ids(), [ids[1], ids[2], ids[0]]);
        }

        #[test]
        fn batch_modifiers_marquee_and_playhead() {
            let mut h = Harness::new(3);
            let ids = h.ids();
            h.click(h.at(2.), Button::Primary);
            h.modified_click(10., Modifiers::CTRL);
            assert_eq!(h.app.selection(), BTreeSet::from([ids[0], ids[2]]));
            h.modified_click(10., Modifiers::CTRL);
            assert_eq!(h.app.selection(), BTreeSet::from([ids[0]]));
            h.modified_click(10., Modifiers::SHIFT);
            assert_eq!(h.app.selection().len(), 3);
            h.click(h.at(6.), Button::Primary);
            assert_eq!(h.app.selection(), BTreeSet::from([ids[1]]));
            let blank = h.at(12.4) + vec2(0., 50.);
            h.modified_press(blank, Modifiers::CTRL);
            h.frame(vec![Event::PointerMoved(h.at(10.))]);
            assert_eq!(h.app.selection(), BTreeSet::from([ids[1], ids[2]]));
            h.key(Key::Escape, Modifiers::NONE);
            h.button(h.at(10.), Button::Primary, false);
            assert_eq!(h.app.selection(), BTreeSet::from([ids[1]]));
            h.click(blank, Button::Primary);
            assert!(h.app.selection().is_empty());
            h.drag(blank, h.at(5.), Button::Primary);
            h.key(Key::ArrowUp, Modifiers::NONE);
            assert_eq!(h.app.selection().len(), 2);
            h.key(Key::ArrowRight, Modifiers::NONE);
            assert_eq!(h.app.selection(), BTreeSet::from([ids[0]]));
        }

        #[test]
        fn batch_clipboard_delete_and_history() {
            let mut h = Harness::new(3);
            let ids = h.ids();
            h.click(h.at(6.), Button::Primary);
            h.modified_click(2., Modifiers::CTRL);
            h.key(Key::C, Modifiers::COMMAND);
            let before = h.app.project.clone();
            h.key(Key::V, Modifiers::COMMAND);
            let pasted = h.app.project.clone();
            let clips = &pasted.video_track().unwrap().clips;
            assert_eq!(clips.len(), 5);
            assert_eq!(clips[4].id, ids[2]);
            assert_eq!(clips[2].source_id, clips[0].source_id);
            assert_eq!(clips[3].source_id, clips[1].source_id);
            assert_eq!(
                h.app.selection(),
                BTreeSet::from([clips[2].id, clips[3].id])
            );
            h.key(Key::D, Modifiers::COMMAND);
            assert_eq!(h.ids().len(), 7);
            assert_eq!(h.app.selection().len(), 2);
            h.key(Key::Delete, Modifiers::NONE);
            assert_eq!(h.ids().len(), 5);
            h.key(Key::Z, Modifiers::COMMAND);
            assert_eq!(h.ids().len(), 7);
            h.key(Key::Z, Modifiers::COMMAND);
            assert_eq!(h.app.project, pasted);
            h.key(Key::Z, Modifiers::COMMAND);
            assert_eq!(h.app.project, before);
            h.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
            assert_eq!(h.app.project, pasted);
            h.click(h.at(2.), Button::Primary);
            h.modified_click(6., Modifiers::CTRL);
            h.menu(2., "edit.delete");
            assert_eq!(h.ids().len(), 3);
            h.key(Key::Z, Modifiers::COMMAND);
            assert_eq!(h.app.project, pasted);
        }

        #[test]
        fn batch_trim_summary_and_export() {
            let mut h = Harness::new(3);
            h.click(h.at(2.), Button::Primary);
            h.modified_click(6., Modifiers::CTRL);
            let original = h.app.project.clone();
            h.drag(h.at(4.) - vec2(2., 0.), h.at(3.), Button::Primary);
            let clips = &h.app.project.video_track().unwrap().clips;
            assert_eq!(clips[0].timeline_end(), Time::from_secs(3.));
            assert_eq!(clips[1..], original.video_track().unwrap().clips[1..]);
            assert_eq!(h.app.selection().len(), 2);
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(1000., 850.));
            let mut out = h.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ui| h.app.media_sidebar(ui),
            );
            out.textures_delta.clear();
            for label in [
                tr("media.selected_count").replace("{}", "2"),
                tr("media.selected_duration").replace("{}", &Time::from_secs(7.).to_string()),
            ] {
                assert!(out
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label)));
            }
            h.key(Key::E, Modifiers::COMMAND);
            for _ in 0..2 {
                let mut out = h.ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |_| h.app.export_dialog(&h.ctx),
                );
                out.textures_delta.clear();
                assert!(h.app.export_open);
            }
            assert_eq!(h.app.selection().len(), 2);
        }

        #[test]
        fn batch_gap_preview_is_black() {
            let mut h = Harness::new(2);
            h.app.project.video_track_mut().unwrap().clips[1].timeline_start = Time::from_secs(6.);
            h.frame(vec![]);
            h.click(h.at(5.) - vec2(0., 55.), Button::Primary);
            h.drag(h.at(10.3) + vec2(0., 40.), h.at(1.), Button::Primary);
            assert_eq!(h.app.selection().len(), 2);
            assert_eq!(h.app.clip_under_playhead(), None);
            let mut out = h.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 500.))),
                    ..Default::default()
                },
                |ui| h.app.preview_panel(ui),
            );
            out.textures_delta.clear();
            assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.fill==theme::GAP_FRAME && r.rect.height()>300.)));
            assert!(!out.shapes.iter().any(
                |s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==tr("preview.empty"))
            ));
        }

        #[test]
        fn inactive_scrollbar_does_not_seek_or_select() {
            for count in [0, 1] {
                let mut h = Harness::new(count);
                h.app.selected_clip = None;
                h.drag(h.bar, h.bar + vec2(120., -125.), Button::Primary);
                assert_eq!(h.app.timeline_view.scroll, Time::ZERO);
                assert_eq!(h.app.project.playhead, Time::ZERO);
                assert_eq!(h.app.selected_clip, None);
                assert!(!h.app.history.can_undo());
            }
        }

        #[test]
        fn zoom_out_and_move_past_end() {
            let mut h = Harness::new(1);
            let fit = h.app.timeline_view.px_per_sec;
            h.zoom(0.1);
            assert!((h.app.timeline_view.px_per_sec - fit / 5.).abs() < 0.01);
            assert!(h.at(14.).x < h.body.right());
            h.drag(h.at(2.), h.at(12.), Button::Primary);
            assert_eq!(h.start(0), Time::from_secs(10.));
            h.key(Key::Z, Modifiers::COMMAND);
            assert_eq!(h.start(0), Time::ZERO);
        }

        #[test]
        fn scroll_pan_and_hold_at_edges() {
            let mut h = Harness::new(1);
            h.zoom(3.);
            let initial = h.app.selected_clip;
            let thumb = pos2(h.at(0.).x + 50., h.bar.y);
            h.drag(thumb, thumb + vec2(120., 0.), Button::Primary);
            let first = h.app.timeline_view.scroll;
            assert!(first > Time::ZERO);
            h.click(h.bar + vec2(100., 0.), Button::Primary);
            assert!(h.app.timeline_view.scroll > first);
            let middle = h.body.center();
            let prev = h.app.timeline_view.scroll;
            h.drag(middle, middle + vec2(100., 0.), Button::Middle);
            assert!(h.app.timeline_view.scroll < prev);
            assert_eq!(h.app.selected_clip, initial);
            assert_eq!(h.app.project.playhead, Time::ZERO);
            assert!(!h.app.history.can_undo());
            h.click(pos2(middle.x, h.body.top() + 10.), Button::Primary);
            for scrub in [true, false] {
                let y = h.body.top() + 65.;
                let edge = pos2(
                    if scrub {
                        h.body.right() + 5.
                    } else {
                        h.body.left() + 65.
                    },
                    y,
                );
                h.button(pos2(middle.x, y), Button::Primary, true);
                assert_eq!(h.app.scrubbing, scrub);
                assert_eq!(h.app.drag.is_some(), !scrub);
                h.frame(vec![Event::PointerMoved(edge)]);
                let scroll = h.app.timeline_view.scroll;
                let position = |h: &Harness| {
                    if scrub {
                        h.app.project.playhead
                    } else {
                        h.app.drag.as_ref().unwrap().preview_at
                    }
                };
                let before = position(&h);
                for _ in 0..4 {
                    h.frame(vec![]);
                }
                if scrub {
                    assert!(h.app.timeline_view.scroll > scroll);
                    assert!(position(&h) > before);
                } else {
                    assert!(h.app.timeline_view.scroll < scroll);
                }
                h.button(edge, Button::Primary, false);
                assert!(!h.app.scrubbing && h.app.drag.is_none());
            }
        }

        #[test]
        fn magnetic_drag_and_preference() {
            let mut h = Harness::new(2);
            let from = h.at(6.);
            let to = from + vec2(6., 0.);
            h.drag(from, to, Button::Primary);
            assert_eq!(h.start(1), Time::from_secs(4.));
            h.click(h.magnet, Button::Primary);
            assert!(!h.app.prefs.snapping);
            assert!(
                !Preferences::load_from(h.app.test_prefs_path.as_ref().unwrap())
                    .unwrap()
                    .snapping
            );
            h.drag(from, to, Button::Primary);
            assert!(h.start(1) > Time::from_secs(4.));
            h.click(h.magnet, Button::Primary);
            assert!(h.app.prefs.snapping);
            h.drag(to, from + vec2(3., 0.), Button::Primary);
            assert_eq!(h.start(1), Time::from_secs(4.));
        }

        #[test]
        fn snap_switch_controls_scrub_chapter_and_trim() {
            for enabled in [true, false] {
                let mut h = Harness::new(2);
                if !enabled {
                    h.click(h.magnet, Button::Primary);
                }
                let near = h.at(4.) - vec2(5., 0.);
                let seam = Time::from_secs(4.);
                h.drag(
                    h.at(2.) - vec2(0., 55.),
                    near - vec2(0., 55.),
                    Button::Primary,
                );
                let expected = if enabled {
                    seam
                } else {
                    h.app.timeline_view.x_to_time(near.x - h.at(0.).x)
                };
                assert_eq!(h.app.project.playhead, expected);
                h.click(h.at(1.) - vec2(0., 55.), Button::Primary);
                h.app
                    .project
                    .add_chapter(Time::from_secs(2.), "chapter".into());
                h.frame(vec![]);
                h.drag(
                    h.at(2.) - vec2(0., 45.),
                    near - vec2(0., 45.),
                    Button::Primary,
                );
                assert_eq!(h.app.project.chapters[0].time, expected);
                assert_eq!(h.app.project.playhead, Time::from_secs(1.));
                h.drag(h.at(4.) - vec2(2., 0.), near, Button::Primary);
                let end = h.app.project.video_track().unwrap().clips[0].timeline_end();
                assert_eq!(end, expected);
            }
        }

        #[test]
        fn gap_menu_history_and_chapters() {
            let mut h = Harness::new(2);
            let p = &mut h.app.project;
            let clips = &mut p.video_track_mut().unwrap().clips;
            clips[0].timeline_start = Time::from_secs(2.);
            clips[1].timeline_start = Time::from_secs(8.);
            p.add_chapter(Time::from_secs(9.), "scene".into());
            p.set_playhead(Time::from_secs(11.));
            h.frame(vec![]);
            for (key, at, shift) in [("edit.close_gap", 7., 2.), ("edit.close_all", 3., 4.)] {
                let before = h.app.project.clone();
                h.menu(at, key);
                let after = h.app.project.clone();
                assert_eq!(h.start(1), Time::from_secs(8. - shift));
                assert_eq!(after.chapters[0].time, Time::from_secs(9. - shift));
                assert_eq!(after.playhead, Time::from_secs(11. - shift));
                h.key(Key::Z, Modifiers::COMMAND);
                assert_eq!(h.app.project, before);
                h.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
                assert_eq!(h.app.project, after);
                h.key(Key::Z, Modifiers::COMMAND);
            }
        }

        #[test]
        fn merge_split_ungroup_and_move_independently() {
            let mut h = Harness::new(2);
            h.key(Key::M, Modifiers::NONE);
            assert!(matches!(
                h.app.status,
                StatusMessage::ClipNotice("edit.grouped")
            ));
            h.menu(5., "edit.ungroup");
            assert!(h.app.project.clips().all(|c| c.clip.group.is_none()));
            h.drag(h.at(6.), h.at(6.3), Button::Primary);
            assert_eq!(h.start(0), Time::ZERO);
            assert!(h.start(1) > Time::from_secs(4.));
            h.key(Key::Z, Modifiers::COMMAND);
            h.key(Key::Z, Modifiers::COMMAND);
            assert!(h.app.project.clips().all(|c| c.clip.group.is_some()));
            h.click(h.at(6.) - vec2(0., 55.), Button::Primary);
            h.key(Key::S, Modifiers::NONE);
            assert_eq!(h.app.project.clips().count(), 3);
            assert!(h.app.project.clips().all(|c| c.clip.group.is_none()));
            h.drag(h.at(7.), h.at(7.3), Button::Primary);
            assert_eq!(h.start(1), Time::from_secs(4.));
            assert!(h.start(2) > Time::from_secs(6.));
            h.key(Key::Z, Modifiers::COMMAND);
            h.click(h.at(7.), Button::Primary);
            h.key(Key::M, Modifiers::NONE);
            assert!(matches!(
                h.app.status,
                StatusMessage::ClipNotice("edit.merged")
            ));
            assert_eq!(h.app.project.clips().count(), 2);
        }

        #[test]
        fn traverse_every_cut_in_both_directions() {
            let mut h = Harness::new(3);
            h.app.project.video_track_mut().unwrap().clips[2].timeline_start = Time::from_secs(10.);
            for (keys, expected) in [
                ([Key::ArrowDown, Key::PageDown], [4., 8., 10., 14., 14.]),
                ([Key::PageUp, Key::ArrowUp], [10., 8., 4., 0., 0.]),
            ] {
                for (i, t) in expected.into_iter().enumerate() {
                    h.key(keys[i % 2], Modifiers::NONE);
                    assert_eq!(h.app.project.playhead, Time::from_secs(t));
                    assert!(!h.app.playing_preview);
                }
            }
        }
    }

    #[test]
    fn cover_selection_and_smart_preflight_follow_the_project() {
        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
        let id = add_video(&mut app, "original.mp4");
        let info = Arc::make_mut(&mut app.project.sources[0].info);
        info.video.has_b_frames = 2;
        info.extra_streams.push(cf_core::media::probe::ExtraStream {
            index: 2,
            codec_type: "video".into(),
            codec: "mjpeg".into(),
        });
        app.export_mode = ExportMode::Precise;
        app.refresh_export_plan();
        assert!(app.smart_enabled);
        assert_eq!(app.smart_plan, Err("smart.bframes"));
        assert!(matches!(
            app.export_cover(),
            Some(crate::cover::Attachment::Original(_, 2))
        ));
        app.cover_removed = true;
        assert!(app.export_cover().is_none());
        app.remove_source(&ctx, id);
        assert!(!app.cover_removed);
        assert!(app.export_cover().is_none());
    }

    #[test]
    fn preview_audio_survives_restart_and_unmute() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preferences.json");
        std::fs::write(&path, "{}").unwrap();
        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::load_from(&path).unwrap());
        assert!(app.prefs.preview_muted);
        assert_eq!(app.prefs.preview_volume(), 0.8);
        app.handle_transport(TransportAction::Volume(0.375));
        app.handle_transport(TransportAction::MuteToggle);
        assert!(app.audio_prefs_dirty);
        app.prefs.save_to(&path).unwrap();
        drop(app);

        let mut app = ClipForgeApp::with_context(&ctx, Preferences::load_from(&path).unwrap());
        assert!(!app.prefs.preview_muted);
        assert_eq!(app.prefs.preview_volume(), 0.375);
        app.handle_transport(TransportAction::MuteToggle);
        assert!(app.audio_prefs_dirty);
        app.prefs.save_to(&path).unwrap();
        drop(app);

        let mut app = ClipForgeApp::with_context(&ctx, Preferences::load_from(&path).unwrap());
        assert!(app.prefs.preview_muted);
        app.handle_transport(TransportAction::MuteToggle);
        assert_eq!(app.prefs.preview_volume(), 0.375);
        assert!(!app.prefs.preview_muted);
    }

    #[test]
    fn transport_seek_moves_and_clamps_playhead() {
        use cf_core::Time;
        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
        add_video(&mut app, "test.mp4");
        let dur = app.duration();
        assert!(dur > Time(1_000_000));

        app.follow_playhead = false;
        app.handle_transport(TransportAction::Seek(Time(2_500_000)));
        assert_eq!(app.project.playhead, Time(2_500_000));
        assert!(app.follow_playhead);

        app.handle_transport(TransportAction::Seek(Time(-500_000)));
        assert_eq!(app.project.playhead, Time::ZERO);

        app.handle_transport(TransportAction::Seek(dur.saturating_add(Time(10_000_000))));
        assert_eq!(app.project.playhead, dur);
    }

    #[test]
    fn export_remembers_last_dir_by_default_and_switches_on_toggle() {
        let src_dir = tempfile::tempdir().unwrap();
        let out_dir = tempfile::tempdir().unwrap();
        let src_path = src_dir.path().join("Melos.mp4");

        let ctx = Context::default();
        let mut prefs = Preferences::default();
        assert!(prefs.remember_export_dir);
        prefs.last_export_dir = Some(out_dir.path().to_path_buf());

        let mut app = ClipForgeApp::with_context(&ctx, prefs);
        add_video(&mut app, src_path.to_str().unwrap());

        app.open_export();
        assert_eq!(
            app.export_output,
            Some(out_dir.path().join("Melos-edited.mp4"))
        );

        // Switching the container keeps the remembered directory.
        let mkv = out_dir.path().join("Melos-edited.mkv");
        app.set_export_output(mkv.clone());

        // Turning off memory returns the default output to the source folder
        // while keeping the chosen file name and extension.
        assert!(app.apply_remember_export_dir(false));
        assert_eq!(
            app.export_output,
            Some(src_dir.path().join("Melos-edited.mkv"))
        );

        // Turning it back on moves the file name back to the remembered folder.
        assert!(app.apply_remember_export_dir(true));
        assert_eq!(app.export_output, Some(mkv));

        // Non-existent remembered directory gracefully falls back to source dir.
        app.export_output = None;
        app.prefs.last_export_dir = Some(out_dir.path().join("does-not-exist"));
        app.open_export();
        assert_eq!(
            app.export_output,
            Some(src_dir.path().join("Melos-edited.mp4"))
        );
    }

    #[test]
    fn arrow_shortcuts_preserve_frame_mode_and_clamp_custom_steps() {
        use cf_core::Time;
        use egui::{Key, Modifiers};
        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
        add_video(&mut app, "test.mp4");
        let frame = app.active_frame_rate().frame_duration();
        let press = |app: &mut ClipForgeApp, key, modifiers| {
            ctx.begin_pass(egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            });
            app.handle_shortcuts(&ctx);
            ctx.end_pass().textures_delta.clear();
            app.project.playhead
        };
        assert_eq!(press(&mut app, Key::ArrowRight, Modifiers::NONE), frame);
        assert_eq!(
            press(&mut app, Key::ArrowRight, Modifiers::SHIFT),
            Time(1_000_000 + frame.micros())
        );
        app.prefs.arrow_by_seconds = true;
        app.prefs.arrow_seconds = 2;
        assert_eq!(
            press(&mut app, Key::ArrowLeft, Modifiers::SHIFT),
            Time(1_000_000)
        );
        assert_eq!(
            press(&mut app, Key::ArrowRight, Modifiers::NONE),
            Time(3_000_000)
        );
        assert_eq!(
            press(&mut app, Key::ArrowLeft, Modifiers::NONE),
            Time(1_000_000)
        );
        assert_eq!(press(&mut app, Key::ArrowLeft, Modifiers::NONE), Time::ZERO);
        app.prefs.arrow_by_seconds = false;
        assert_eq!(
            press(&mut app, Key::ArrowRight, Modifiers::SHIFT),
            Time(1_000_000)
        );
        app.prefs.arrow_by_seconds = true;
        assert_eq!(
            press(&mut app, Key::ArrowRight, Modifiers::NONE),
            Time(3_000_000)
        );
        app.prefs.arrow_seconds = 60;
        assert_eq!(
            press(&mut app, Key::ArrowRight, Modifiers::NONE),
            app.duration()
        );
    }

    #[test]
    fn ruler_scrub_tracks_resume_intent_and_stop_clears_it() {
        use cf_core::Time;
        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
        add_video(&mut app, "test.mp4");

        // Starting a ruler scrub while playing remembers to resume on release.
        app.playing_preview = true;
        app.handle_timeline_seek(Time(1_000_000), false);
        assert!(app.scrubbing);
        assert!(app.resume_after_scrub);
        assert!(!app.playing_preview);
        assert_eq!(app.project.playhead, Time(1_000_000));

        // Dragging further preserves resume intent.
        app.handle_timeline_seek(Time(2_000_000), false);
        assert!(app.resume_after_scrub);
        assert_eq!(app.project.playhead, Time(2_000_000));

        // Releasing consumes the resume flag and ends scrubbing.
        app.handle_timeline_seek(Time(2_500_000), true);
        assert!(!app.scrubbing);
        assert!(!app.resume_after_scrub);
        assert_eq!(app.project.playhead, Time(2_500_000));

        // Explicit stop_playback clears any pending resume flag.
        app.playing_preview = true;
        app.handle_timeline_seek(Time(1_000_000), false);
        assert!(app.resume_after_scrub);
        app.stop_playback();
        assert!(!app.scrubbing);
        assert!(!app.resume_after_scrub);
    }

    #[test]
    fn lossless_chapters_follow_snapped_seams_and_interior_frames() {
        use cf_core::Time;
        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
        add_video(&mut app, "input.mp4");
        app.project.sources[0].keyframes = Arc::new(cf_core::KeyframeIndex::new(vec![
            Time::ZERO,
            Time::from_secs(2.),
        ]));
        let clip = &mut app.project.video_track_mut().unwrap().clips[0];
        clip.source_in = Time::from_secs(0.5);
        clip.source_out = Time::from_secs(1.5);
        app.export_mode = ExportMode::Lossless;
        app.duplicate_clip();
        for at in [0., 0.75, 1., 1.25] {
            app.project.add_chapter(Time::from_secs(at), at.to_string());
        }
        app.refresh_export_plan();
        let chapters = app.resolved_export_chapters();
        assert_eq!(
            chapters.iter().map(|c| c.start).collect::<Vec<_>>(),
            [0., 1.25, 2., 2.75].map(Time::from_secs)
        );
        assert_eq!(chapters.last().unwrap().end, Time::from_secs(4.));
        assert!(chapters.windows(2).all(|w| w[0].end == w[1].start));
    }

    #[test]
    fn clip_shortcuts_chain_without_replacing_the_copied_source() {
        use egui::Key;
        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
        let source = add_video(&mut app, "one.mp4");
        let keys = |app: &mut ClipForgeApp, keys: &[Key]| {
            ctx.begin_pass(egui::RawInput {
                events: keys
                    .iter()
                    .map(|&key| egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
                    })
                    .collect(),
                ..Default::default()
            });
            app.handle_shortcuts(&ctx);
            ctx.end_pass().textures_delta.clear();
        };
        keys(&mut app, &[Key::C]);
        assert!(app.project.chapters.is_empty());
        let other = add_video(&mut app, "two.mp4");
        app.export_mode = ExportMode::Lossless;
        keys(&mut app, &[Key::D, Key::D, Key::V, Key::V]);
        let track = app.project.video_track().unwrap();
        assert_eq!(
            track
                .clips
                .iter()
                .map(|clip| clip.source_id)
                .collect::<Vec<_>>(),
            [source, other, other, other, source, source]
        );
        assert_eq!(app.selected_clip, track.clips.last().map(|clip| clip.id));
        assert_eq!(app.history.len(), 4);
        assert!(app.export_plan.is_some());
        assert!(app.export_blocker.is_none());
        app.export_open = true;
        keys(&mut app, &[Key::D, Key::V]);
        app.export_open = false;
        app.scrubbing = true;
        keys(&mut app, &[Key::D, Key::V]);
        app.scrubbing = false;
        assert_eq!(app.history.len(), 4);
        app.remove_source(&ctx, source);
        let steps = app.history.len();
        keys(&mut app, &[Key::V]);
        assert_eq!(app.history.len(), steps);
        assert!(app.clip_clipboard.is_none());
        assert!(matches!(
            app.status,
            StatusMessage::ClipNotice("edit.source_removed")
        ));
    }

    #[test]
    fn focused_input_keeps_clipboard_commands_for_text() {
        use egui::{Event, Key};
        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
        add_video(&mut app, "one.mp4");
        ctx.begin_pass(egui::RawInput {
            events: [Key::C, Key::V, Key::D, Key::X]
                .map(|key| Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
                })
                .to_vec(),
            ..Default::default()
        });
        ctx.memory_mut(|m| m.request_focus(egui::Id::unique("text")));
        app.handle_shortcuts(&ctx);
        ctx.input(|i| {
            assert!(i.events.contains(&Event::Copy));
            assert!(i.events.contains(&Event::Cut));
        });
        let mut output = ctx.end_pass();
        output.textures_delta.clear();
        assert!(output.viewport_output.values().any(|v| v
            .commands
            .iter()
            .any(|c| matches!(c, egui::ViewportCommand::RequestPaste))));
        assert!(app.clip_clipboard.is_none());
        assert_eq!(app.project.clips().count(), 1);
    }

    #[test]
    fn chapter_shortcut_edits_and_undo_redo_work() {
        use cf_core::Time;
        use egui::{Key, Modifiers};
        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
        add_video(&mut app, "test.mp4");
        app.project.set_playhead(Time(1_500_000));

        ctx.begin_pass(egui::RawInput {
            events: vec![egui::Event::Key {
                key: Key::C,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        });
        app.handle_shortcuts(&ctx);
        ctx.end_pass().textures_delta.clear();

        assert_eq!(app.project.chapters.len(), 1);
        let id = app.project.chapters[0].id;
        assert_eq!(app.project.chapters[0].time, Time(1_500_000));

        app.rename_chapter(id, "Climax".into());
        assert_eq!(app.project.chapter(id).unwrap().title, "Climax");

        app.undo();
        assert_ne!(app.project.chapter(id).unwrap().title, "Climax");

        app.undo();
        assert!(app.project.chapters.is_empty());

        app.redo();
        app.redo();
        assert_eq!(app.project.chapter(id).unwrap().title, "Climax");

        app.delete_chapter(id);
        assert!(app.project.chapters.is_empty());
        app.undo();
        assert_eq!(app.project.chapters.len(), 1);
    }

    #[test]
    #[ignore = "requires FFmpeg and the sample fixture"]
    fn scrub_without_strip_finishes_frames_while_moving() {
        use cf_core::{
            media::{discover, probe},
            Time,
        };
        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
        let (install, source) = discover(None).unwrap();
        let fixture = std::env::var_os("CLIPFORGE_SCRUB_FIXTURE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../tests/fixtures/media/sample_h264.mp4")
            });
        let info = probe::probe(&install, &fixture).unwrap();
        let id = app.project.alloc_source_id();
        app.project.add_source(cf_core::MediaSource::new(
            id,
            info,
            cf_core::KeyframeIndex::pending(),
        ));
        app.engine = Some(EngineInfo {
            install: Arc::new(install),
            source,
        });
        app.seek_frame(false, true);
        let first = app.awaiting.unwrap();
        for n in 1..=10 {
            app.project.set_playhead(Time(n * 100_000));
            app.seek_frame(false, true);
            assert_eq!(app.awaiting, Some(first));
        }
        let newest = app.preview_generation;
        let start = Instant::now();
        for generation in [first, newest] {
            while app.awaiting == Some(generation) {
                app.poll_preview(&ctx);
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(app.frame_texture.is_some());
            eprintln!("drag frame {generation} after {:?}", start.elapsed());
            if generation == first {
                assert_eq!(app.awaiting, Some(newest));
                app.frame_texture = None;
                app.project.set_playhead(Time(2_000_000));
                app.seek_frame(false, true);
            }
        }
        assert!(app.awaiting.is_some());
        let started = Instant::now();
        let mut updates = 0;
        for n in 1..=120 {
            app.project
                .set_playhead(Time(app.duration().micros() * n / 121));
            app.seek_frame(false, true);
            app.frame_texture = None;
            app.poll_preview(&ctx);
            updates += usize::from(app.frame_texture.is_some());
            std::thread::sleep(Duration::from_millis(16));
        }
        eprintln!("{updates} preview updates in {:?}", started.elapsed());
        app.request_seek(true);
        assert!(app.deferred_seek.is_none());
        assert_eq!(app.awaiting, Some(app.preview_generation));
        app.frame_texture = None;
        let released = Instant::now();
        while app.awaiting.is_some() {
            app.poll_preview(&ctx);
            assert!(released.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(app.frame_texture.is_some());
        eprintln!("release after {:?}", released.elapsed());

        app.project.set_playhead(app.duration());
        app.seek_frame(false, true);
        let idle = Instant::now();
        while app.deferred_seek.is_some() || app.awaiting.is_some() {
            app.frame_texture = None;
            app.poll_preview(&ctx);
            assert!(idle.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(app.frame_texture.is_some());
        assert_eq!(app.project.playhead, app.duration());
    }

    #[test]
    fn background_index_survives_undo_and_redo() {
        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
        let id = add_video(&mut app, "test.mp4");
        let source = &mut app.project.sources[0];
        source.keyframes = Arc::new(cf_core::KeyframeIndex::pending());
        let info = source.info.clone();
        app.export_mode = ExportMode::Lossless;
        app.refresh_export_plan();
        assert_eq!(
            app.export_blocker,
            Some(cf_core::media::export::ExportBlocker::KeyframesPending)
        );
        let unrelated = Arc::new((*info).clone());
        app.history
            .push("edit.split", app.project.clone(), app.project.clone());
        app.history.undo(&mut app.project);
        app.enrich_source(&unrelated, |_| panic!("same path, different import"));
        let index = Arc::new(cf_core::KeyframeIndex::new(vec![cf_core::Time::ZERO]));
        app.enrich_source(&info, |s| s.keyframes = index.clone());
        app.history.redo(&mut app.project);
        app.refresh_export_plan();
        assert_ne!(
            app.export_blocker,
            Some(cf_core::media::export::ExportBlocker::KeyframesPending)
        );
        assert!(Arc::ptr_eq(
            &app.project.source(id).unwrap().keyframes,
            &index
        ));
        app.history.undo(&mut app.project);
        assert!(Arc::ptr_eq(
            &app.project.source(id).unwrap().keyframes,
            &index
        ));
    }

    #[test]
    #[ignore = "requires FFmpeg and sample fixtures"]
    fn batch_import_reaches_timeline_before_analysis() {
        use cf_core::media::ffmpeg;
        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
        let (install, _) = ffmpeg::discover(None).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("long.mp4");
        let fixtures =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/media");
        assert!(ffmpeg::hidden_command(&install.ffmpeg)
            .args(["-v", "error", "-stream_loop", "14", "-i"])
            .arg(fixtures.join("sample_h264.mp4"))
            .args(["-c", "copy"])
            .arg(&path)
            .status()
            .unwrap()
            .success());
        app.importer.discover(None);
        let deadline = Instant::now() + Duration::from_secs(30);
        while app.engine.is_none() {
            app.poll_imports();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        let started = Instant::now();
        app.request_import(path.clone());
        app.request_import(fixtures.join("sample_noaudio.webm"));
        let mut observed = false;
        loop {
            app.poll_imports();
            app.poll_preview(&ctx);
            assert!(Instant::now() < deadline);
            if app.project.sources.len() == 2 {
                if !observed {
                    eprintln!("two timeline clips in {:?}", started.elapsed());
                    assert_eq!(app.project.sources[0].path(), &path);
                    assert!(app.project.sources[0].thumbs.is_none());
                    observed = true;
                }
                if app
                    .project
                    .sources
                    .iter()
                    .all(|s| !s.keyframes.is_pending() && s.thumbs.is_some())
                    && app.import_frame.is_none()
                {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(app.frame_texture.is_some());
        assert!(app.pending_imports.is_empty());
        eprintln!("background complete in {:?}", started.elapsed());
    }

    #[test]
    #[ignore = "requires FFmpeg; exercises the application clock and egui texture updates"]
    fn scrub_release_and_play_at_sixty_fps() {
        use cf_core::media::{discover, probe, thumbs};
        use cf_core::Time;
        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
        let (install, source) = discover(None).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("sample60.mp4");
        assert!(cf_core::media::ffmpeg::hidden_command(&install.ffmpeg)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=1280x720:rate=60",
                "-t",
                "2",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast"
            ])
            .arg(&path)
            .status()
            .unwrap()
            .success());
        let info = probe::probe(&install, &path).unwrap();
        let strip = thumbs::build(&install, &path, &info, 240, 1024 * 1024).unwrap();
        let id = app.project.alloc_source_id();
        let mut media =
            cf_core::MediaSource::new(id, info, cf_core::KeyframeIndex::new(vec![Time::ZERO]));
        media.set_thumbs(strip);
        app.project.add_source(media);
        app.engine = Some(EngineInfo {
            install: Arc::new(install),
            source,
        });
        for i in 0..40 {
            app.project.set_playhead(Time(i * 25000));
            app.seek_frame(false, true);
            assert!(app.awaiting.is_none());
        }
        assert!(app.deferred_seek.is_some());
        let sample_deadline = Instant::now() + Duration::from_secs(2);
        while app.samples.take().is_none() {
            assert!(Instant::now() < sample_deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        app.project.set_playhead(Time::ZERO);
        app.request_seek(true);
        assert!(app.deferred_seek.is_none());
        let deadline = Instant::now() + Duration::from_secs(6);
        while app.awaiting.is_some() {
            app.poll_preview(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(app.frame_texture.is_some());
        let started = Instant::now();
        app.start_playback();
        let mut count = 0;
        let mut first = None;
        while app.playing_preview {
            app.poll_preview(&ctx);
            if let Some(run) = &app.playback {
                count = run.presented();
                if count > 0 {
                    first.get_or_insert(started.elapsed());
                }
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        eprintln!(
            "headless egui: first {:?}, {count}/120 frames, elapsed {:?}",
            first,
            started.elapsed()
        );
        assert!((1..=120).contains(&count));
        assert_eq!(app.project.playhead, Time(2000000));
        assert!(started.elapsed() >= Duration::from_millis(1950));
    }

    #[test]
    fn update_check_deduplicates_and_reports_results() {
        use crate::update::UpdateEvent;
        use about::UpdateStatus;
        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
        app.poll_update(&ctx);
        assert_eq!(app.update_status, UpdateStatus::Idle);
        for (event, expected) in [
            (UpdateEvent::Failed("offline".into()), UpdateStatus::Failed),
            (UpdateEvent::UpToDate, UpdateStatus::Current),
            (
                UpdateEvent::Available {
                    tag: "v2.0.0".into(),
                    version: cf_core::version::Version::parse("2.0.0").unwrap(),
                },
                UpdateStatus::Available("v2.0.0".into()),
            ),
        ] {
            let (tx, rx) = std::sync::mpsc::channel();
            app.update_rx = Some(rx);
            app.update_status = UpdateStatus::Checking;
            app.check_updates(&ctx);
            tx.send(event).unwrap();
            app.poll_update(&ctx);
            assert_eq!(app.update_status, expected);
            assert!(app.update_rx.is_none());
            app.update_due = Instant::now();
            app.poll_update(&ctx);
            assert!(app.update_rx.is_none());
        }
        eframe::App::on_exit(&mut app);
    }

    #[test]
    fn download_keeps_the_worker_until_failure_or_installer_exit() {
        use crate::update::UpdateEvent;
        use about::UpdateStatus;
        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
        for failed in [true, false] {
            let (tx, rx) = std::sync::mpsc::channel();
            app.update_rx = Some(rx);
            app.update_status = UpdateStatus::Available("v2.0.0".into());
            app.download_update(&ctx);
            tx.send(UpdateEvent::Progress(35)).unwrap();
            app.poll_update(&ctx);
            assert_eq!(app.update_status, UpdateStatus::Downloading(35));
            if failed {
                tx.send(UpdateEvent::DownloadFailed(
                    "v2.0.0".into(),
                    "update.verify_failed",
                    "invalid digest".into(),
                ))
                .unwrap();
                app.poll_update(&ctx);
                assert_eq!(
                    app.update_status,
                    UpdateStatus::DownloadFailed("v2.0.0".into(), "update.verify_failed")
                );
            } else {
                tx.send(UpdateEvent::InstallerOpen).unwrap();
                app.poll_update(&ctx);
                assert_eq!(app.update_status, UpdateStatus::InstallerOpen);
                tx.send(UpdateEvent::InstallerClosed("v2.0.0".into()))
                    .unwrap();
                app.poll_update(&ctx);
                assert_eq!(app.update_status, UpdateStatus::Available("v2.0.0".into()));
            }
            assert!(app.update_rx.is_none());
        }
        eframe::App::on_exit(&mut app);
    }

    #[test]
    fn last_removal_forgets_export_destination_and_edits() {
        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
        let first = add_video(&mut app, "first.mp4");
        app.open_export();
        assert_eq!(app.export_output_text, "first-edited.mp4");
        app.export_output_text = "custom.mp4".into();
        app.commit_output_text();
        let extra = add_video(&mut app, "extra.mp4");
        app.remove_source(&ctx, extra);
        assert_eq!(app.export_output_text, "custom.mp4");
        assert!(app.history.can_undo());

        app.remove_source(&ctx, first);
        assert!(app.export_output.is_none());
        assert!(app.export_output_text.is_empty());
        assert!(!app.history.can_undo() && !app.history.can_redo());
        assert!(app.selected_clip.is_none());
        assert_eq!(app.project.playhead, cf_core::Time::ZERO);

        let second = add_video(&mut app, "second.mp4");
        assert_ne!(first, second);
        app.open_export();
        assert_eq!(app.export_output_text, "second-edited.mp4");
        assert_eq!(app.export_output, Some(PathBuf::from("second-edited.mp4")));
        eframe::App::on_exit(&mut app);
    }

    #[test]
    fn selection_follows_playhead_across_splits_gaps_and_end_boundary() {
        use cf_core::Time;
        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
        assert!(app.prefs.selection_follows_playhead);
        add_video(&mut app, "part1.mp4");
        let dur = app.duration();
        assert!(dur > Time(3_000_000));

        // Split at 1s -> playhead sits at start of the right half, so auto-select
        // moves to the right half and a second split at 2s works without clicking.
        app.handle_transport(TransportAction::Seek(Time(1_000_000)));
        let left_id = app.selected_clip.unwrap();
        app.split_at_playhead();
        let clips: Vec<_> = app.project.video_track().unwrap().clips.clone();
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].id, left_id);
        let right_id = clips[1].id;
        assert_eq!(app.selected_clip, Some(right_id));

        app.handle_transport(TransportAction::Seek(Time(2_000_000)));
        assert_eq!(app.selected_clip, Some(right_id));
        app.split_at_playhead();
        let clips: Vec<_> = app.project.video_track().unwrap().clips.clone();
        assert_eq!(clips.len(), 3);
        let middle_id = clips[1].id;
        let tail_id = clips[2].id;
        assert_eq!(app.selected_clip, Some(tail_id));

        // Seeking back into the first clip selects it; seeking to the exact
        // timeline end keeps the final clip selected.
        app.handle_timeline_seek(Time(500_000), true);
        assert_eq!(app.selected_clip, Some(left_id));
        app.handle_transport(TransportAction::Seek(dur));
        assert_eq!(app.selected_clip, Some(tail_id));

        // Deleting the middle clip creates a gap; moving the playhead into the
        // gap clears selection, and moving back onto a clip re-selects it.
        app.selected_clip = Some(middle_id);
        app.delete_selected();
        app.handle_transport(TransportAction::Seek(Time(1_500_000)));
        assert_eq!(app.selected_clip, None);
        app.handle_transport(TransportAction::Seek(Time(2_500_000)));
        assert_eq!(app.selected_clip, Some(tail_id));

        // Manual click onto another clip is preserved until the playhead moves.
        app.selected_clip = Some(left_id);
        assert_eq!(app.selected_clip, Some(left_id));
        app.step_playhead(1, false);
        assert_eq!(app.selected_clip, Some(tail_id));

        // Disabling the preference keeps selection sticky across playhead moves,
        // while `split_at_playhead` still splits the clip under the playhead.
        app.prefs.selection_follows_playhead = false;
        app.selected_clip = Some(left_id);
        app.handle_transport(TransportAction::Seek(Time(2_500_000)));
        assert_eq!(app.selected_clip, Some(left_id));
        app.split_at_playhead();
        assert_eq!(app.project.video_track().unwrap().clips.len(), 3);
        eframe::App::on_exit(&mut app);
    }

    #[test]
    fn preview_wheel_quantizes_lines_points_and_direction_reversals() {
        let mut wheel = PreviewWheel::default();
        let t0 = Instant::now();

        // Standard mouse wheel: down (-y) -> +1 (forward), up (+y) -> -1 (back).
        assert_eq!(
            wheel.push(egui::MouseWheelUnit::Line, egui::vec2(0.0, -1.0), t0),
            1
        );
        assert_eq!(
            wheel.push(egui::MouseWheelUnit::Line, egui::vec2(0.0, 1.0), t0),
            -1
        );
        // Horizontal tilt right (-x) -> +1 (forward).
        assert_eq!(
            wheel.push(egui::MouseWheelUnit::Line, egui::vec2(-1.0, 0.0), t0),
            1
        );

        // Fractional high-res mouse deltas accumulate to 1 step, and reversing
        // direction discards stale opposite-sign residue immediately.
        assert_eq!(
            wheel.push(egui::MouseWheelUnit::Line, egui::vec2(0.0, -0.4), t0),
            0
        );
        assert_eq!(
            wheel.push(egui::MouseWheelUnit::Line, egui::vec2(0.0, -0.4), t0),
            0
        );
        assert_eq!(
            wheel.push(egui::MouseWheelUnit::Line, egui::vec2(0.0, -0.4), t0),
            1
        );
        // Residual +0.2 is discarded when reversing upward.
        assert_eq!(
            wheel.push(egui::MouseWheelUnit::Line, egui::vec2(0.0, 1.0), t0),
            -1
        );

        // Touchpad pixel deltas step every 24 logical pixels.
        assert_eq!(
            wheel.push(egui::MouseWheelUnit::Point, egui::vec2(0.0, -12.0), t0),
            0
        );
        assert_eq!(
            wheel.push(egui::MouseWheelUnit::Point, egui::vec2(0.0, -12.0), t0),
            1
        );

        // Idle pause clears leftover sub-threshold accumulation.
        assert_eq!(
            wheel.push(egui::MouseWheelUnit::Point, egui::vec2(0.0, -20.0), t0),
            0
        );
        assert_eq!(
            wheel.push(
                egui::MouseWheelUnit::Point,
                egui::vec2(0.0, -10.0),
                t0 + PreviewWheel::IDLE_RESET
            ),
            0
        );
    }

    #[test]
    fn preview_panel_wheel_steps_playhead_and_respects_modifiers_and_hover() {
        use cf_core::Time;
        use egui::{Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase};

        let ctx = Context::default();
        let mut app = ClipForgeApp::with_context(&ctx, Preferences::default());
        add_video(&mut app, "test.mp4");
        let frame = app.active_frame_rate().frame_duration();

        let run_wheel = |app: &mut ClipForgeApp,
                         pointer: egui::Pos2,
                         delta: egui::Vec2,
                         modifiers: Modifiers| {
            let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 500.0));
            ctx.begin_pass(egui::RawInput {
                screen_rect: Some(screen),
                events: vec![
                    egui::Event::PointerMoved(pointer),
                    egui::Event::MouseWheel {
                        unit: MouseWheelUnit::Line,
                        delta,
                        phase: TouchPhase::Move,
                        source: MouseWheelSource::Wheel,
                        modifiers,
                    },
                ],
                ..Default::default()
            });
            egui::Area::new(egui::Id::unique("preview_wheel_test"))
                .fixed_pos(screen.min)
                .show(&ctx, |ui| {
                    ui.set_min_size(screen.size());
                    ui.set_max_size(screen.size());
                    app.preview_panel(ui);
                });
            ctx.end_pass().textures_delta.clear();
            app.project.playhead
        };

        let inside = egui::pos2(400.0, 200.0);
        let outside = egui::pos2(400.0, 495.0);

        // Load a dummy preview frame so `preview_frame` is exercised, and warm
        // up the test area so egui registers its layer for hit-testing.
        let img = egui::ColorImage::filled([4, 4], egui::Color32::BLACK);
        app.frame_texture = Some(ctx.load_texture("test_frame", img, egui::TextureOptions::LINEAR));
        for _ in 0..2 {
            let _ = run_wheel(&mut app, inside, egui::Vec2::ZERO, Modifiers::NONE);
        }
        assert_eq!(
            run_wheel(&mut app, inside, egui::vec2(0.0, -1.0), Modifiers::NONE),
            frame
        );
        // Shift + wheel down moves by 1 second (same as Shift + Right Arrow).
        assert_eq!(
            run_wheel(&mut app, inside, egui::vec2(0.0, -1.0), Modifiers::SHIFT),
            Time(1_000_000 + frame.micros())
        );
        // Wheel up moves back 1 frame.
        assert_eq!(
            run_wheel(&mut app, inside, egui::vec2(0.0, 1.0), Modifiers::NONE),
            Time(1_000_000)
        );
        // Still works when playhead is in a gap (no frame texture, hovering matte).
        app.frame_texture = None;
        let matte_corner = egui::pos2(20.0, 20.0);
        assert_eq!(
            run_wheel(
                &mut app,
                matte_corner,
                egui::vec2(0.0, -1.0),
                Modifiers::NONE
            ),
            Time(1_000_000 + frame.micros())
        );
        // Ctrl + wheel is ignored (reserved for future zoom).
        assert_eq!(
            run_wheel(&mut app, inside, egui::vec2(0.0, -1.0), Modifiers::CTRL),
            Time(1_000_000 + frame.micros())
        );
        // Wheel outside preview stage (over transport bar) does not step.
        assert_eq!(
            run_wheel(&mut app, outside, egui::vec2(0.0, -1.0), Modifiers::NONE),
            Time(1_000_000 + frame.micros())
        );
        // Wheel while a modal is open is ignored.
        app.shortcuts_open = true;
        assert_eq!(
            run_wheel(&mut app, inside, egui::vec2(0., -1.), Modifiers::NONE),
            Time(1_000_000 + frame.micros())
        );
        app.shortcuts_open = false;
        app.settings_open = true;
        assert_eq!(
            run_wheel(&mut app, inside, egui::vec2(0.0, -1.0), Modifiers::NONE),
            Time(1_000_000 + frame.micros())
        );

        eframe::App::on_exit(&mut app);
    }
}

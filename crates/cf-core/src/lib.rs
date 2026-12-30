//! ClipForge core: domain model, time math, media pipeline and preferences.
//!
//! This crate must stay UI-agnostic: no egui/eframe types, no user-facing
//! strings. Errors expose structured kinds that the UI localizes.

pub mod domain;
pub mod error;
pub mod media;
pub mod prefs;
pub mod shortcuts;
pub mod time;
pub mod version;

pub use domain::{
    format_chapter_timestamp, format_chapters_text, Chapter, ChapterId, Clip, ClipId, EditError,
    History, MediaSource, MergeOutcome, Project, SourceId, Track, TrackId, TrackKind, TrimEdge,
};
pub use error::CoreError;
pub use media::{FfmpegInstall, KeyframeIndex, MediaInfo, SourceChapter};
pub use prefs::{CaptureFormat, Locale, Preferences, PreviewQuality, ThemeMode};
pub use time::{FrameRate, Time, TimeRange};

use crate::{CoreError, Time};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Preview decode scale, relative to the preference's full resolution.
///
/// Scrubbing a 1080p source at full size means decoding and uploading 2 MP per
/// frame; at a quarter scale the same seek is several times faster, which is
/// what makes dragging feel immediate. "Full" is the honest option for judging
/// picture quality.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewQuality {
    Quarter,
    Third,
    Half,
    #[default]
    Full,
}

impl PreviewQuality {
    pub const ALL: [Self; 4] = [Self::Quarter, Self::Third, Self::Half, Self::Full];

    /// Multiplier applied to `preview_max_height`.
    pub fn scale(self) -> f32 {
        match self {
            Self::Quarter => 0.25,
            Self::Third => 1.0 / 3.0,
            Self::Half => 0.5,
            Self::Full => 1.0,
        }
    }

    /// Short label for the segmented control.
    pub fn label(self) -> &'static str {
        match self {
            Self::Quarter => "1/4",
            Self::Third => "1/3",
            Self::Half => "1/2",
            Self::Full => "1:1",
        }
    }

    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::Quarter => "quality.quarter",
            Self::Third => "quality.third",
            Self::Half => "quality.half",
            Self::Full => "quality.full",
        }
    }

    /// Effective long-edge cap for a full-resolution preference.
    ///
    /// Never drops below 120 px: below that the picture is unreadable and the
    /// user would think preview is broken rather than low quality.
    pub fn max_edge(self, full_height: u32) -> u32 {
        ((full_height as f32 * self.scale()).round() as u32).max(120)
    }
}

/// UI theme selection. `System` follows the operating system at runtime.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    Dark,
    #[default]
    System,
}

impl ThemeMode {
    pub const ALL: [Self; 3] = [Self::Light, Self::Dark, Self::System];

    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::Light => "theme.light",
            Self::Dark => "theme.dark",
            Self::System => "theme.system",
        }
    }

    /// The mode a click on the single theme button switches to.
    ///
    /// Light → Dark → System → Light: the two explicit modes are what people
    /// reach for, with "follow the system" as the third stop.
    pub fn next(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
            Self::System => Self::Light,
        }
    }
}

/// UI language. The string forms are persisted in preferences.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Locale {
    #[serde(rename = "en")]
    #[default]
    En,
    #[serde(rename = "zh-CN")]
    ZhCn,
}

impl Locale {
    pub const ALL: [Self; 2] = [Self::En, Self::ZhCn];

    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::ZhCn => "zh-CN",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|locale| locale.code() == code)
    }

    /// Key for the endonym shown in the language picker.
    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::En => "language.en",
            Self::ZhCn => "language.zh",
        }
    }
}

const fn snapping_default() -> bool {
    true
}

/// Application-level preferences, persisted outside the project/undo stack.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub theme: ThemeMode,
    pub locale: Locale,
    pub last_import_dir: Option<PathBuf>,
    /// Remember the directory of the last export and default future exports there.
    pub remember_export_dir: bool,
    pub last_export_dir: Option<PathBuf>,
    pub ffmpeg_path: Option<PathBuf>,
    /// Preferred preview height cap; resolution is further capped by source.
    pub preview_max_height: u32,
    pub preview_muted: bool,
    /// Gain in thousandths, matching the preview audio engine.
    pub preview_volume_milli: u16,
    #[serde(default = "snapping_default")]
    pub snapping: bool,
    #[serde(default)]
    pub shortcuts: crate::shortcuts::ShortcutMap,
    pub arrow_by_seconds: bool,
    /// Remember the last interval even while stepping by frame.
    pub arrow_seconds: u32,
    /// Automatically select the clip under the playhead whenever it moves.
    pub selection_follows_playhead: bool,
    pub preview_quality: PreviewQuality,
    /// Drop empty spans between clips instead of rendering them as black and
    /// silence. Lossless export cannot represent gaps at all, so this also
    /// decides whether a gapped timeline can be exported losslessly.
    pub remove_gaps_on_export: bool,
    /// Appended to the source file name when capturing a still.
    /// `Main Edit.mp4` + `-poster` -> `Main Edit-poster.png`.
    pub capture_suffix: String,
    /// File extension for captures: `png` or `jpg`.
    pub capture_format: CaptureFormat,
}

/// Image format written by the capture button.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptureFormat {
    #[default]
    Png,
    Jpg,
}

impl CaptureFormat {
    pub const ALL: [Self; 2] = [Self::Png, Self::Jpg];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpg => "jpg",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpg => "JPG",
        }
    }
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            locale: Locale::En,
            last_import_dir: None,
            remember_export_dir: true,
            last_export_dir: None,
            ffmpeg_path: None,
            preview_max_height: 720,
            preview_muted: true,
            preview_volume_milli: 800,
            arrow_by_seconds: false,
            snapping: snapping_default(),
            shortcuts: Default::default(),
            arrow_seconds: 1,
            selection_follows_playhead: true,
            preview_quality: PreviewQuality::default(),
            remove_gaps_on_export: false,
            capture_suffix: crate::media::capture::DEFAULT_SUFFIX.to_owned(),
            capture_format: CaptureFormat::default(),
        }
    }
}

impl Preferences {
    pub fn preview_volume(&self) -> f32 {
        self.preview_volume_milli.min(1000) as f32 / 1000.0
    }

    pub fn config_dir() -> Result<PathBuf, CoreError> {
        let dirs = directories::ProjectDirs::from("io", "ClipForge", "ClipForge")
            .ok_or(CoreError::NoConfigDir)?;
        Ok(dirs.config_dir().to_path_buf())
    }

    pub fn config_path() -> Result<PathBuf, CoreError> {
        Ok(Self::config_dir()?.join("preferences.json"))
    }

    /// Loads preferences, falling back to defaults on any read/parse failure.
    /// Failures are logged; the UI must never fail to start because of a
    /// corrupt preferences file.
    pub fn load() -> Self {
        match Self::try_load() {
            Ok(prefs) => prefs,
            Err(err) => {
                log::warn!("failed to load preferences, using defaults: {err}");
                Self::default()
            }
        }
    }

    pub fn try_load() -> Result<Self, CoreError> {
        let path = Self::config_path()?;
        Self::load_from(&path)
    }

    pub fn load_from(path: &Path) -> Result<Self, CoreError> {
        let data = std::fs::read_to_string(path).map_err(|source| CoreError::io(path, source))?;
        let json: serde_json::Value = serde_json::from_str(&data)?;
        // Older builds encoded the mode in the interval (0 = frame).
        let legacy_seconds = json.get("arrow_by_seconds").is_none()
            && json
                .get("arrow_seconds")
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
                > 0;
        let mut prefs: Self = serde_json::from_value(json)?;
        prefs.arrow_by_seconds |= legacy_seconds;
        prefs.arrow_seconds = prefs.arrow_seconds.clamp(1, 3600);
        Ok(prefs)
    }

    pub fn save(&self) -> Result<(), CoreError> {
        let path = Self::config_path()?;
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> Result<(), CoreError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| CoreError::io(parent, source))?;
        }

        let data = serde_json::to_vec_pretty(self)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, &data).map_err(|source| CoreError::io(&tmp, source))?;

        // `std::fs::rename` does not replace an existing file on Windows.
        #[cfg(windows)]
        if path.exists() {
            std::fs::remove_file(path).map_err(|source| CoreError::io(path, source))?;
        }

        std::fs::rename(&tmp, path).map_err(|source| CoreError::io(path, source))
    }
}

/// Formats a duration for the status bar; kept in core so tests can cover it
/// independently of the UI.
pub fn format_duration(duration: Time) -> String {
    duration.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_codes_round_trip() {
        for locale in Locale::ALL {
            assert_eq!(Locale::from_code(locale.code()), Some(locale));
        }
        assert_eq!(Locale::from_code("fr"), None);
    }

    #[test]
    fn arrow_interval_survives_frame_mode_and_restart() {
        let dir = std::env::temp_dir().join(format!("clipforge-arrows-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("preferences.json");
        for data in ["{}", r#"{"arrow_seconds":0}"#] {
            std::fs::write(&path, data).unwrap();
            let prefs = Preferences::load_from(&path).unwrap();
            assert!(!prefs.arrow_by_seconds);
            assert!(prefs.snapping);
            assert_eq!(prefs.arrow_seconds, 1);
        }
        std::fs::write(&path, r#"{"arrow_seconds":12}"#).unwrap();
        let mut prefs = Preferences::load_from(&path).unwrap();
        assert!(prefs.arrow_by_seconds);
        prefs.arrow_by_seconds = false;
        prefs.save_to(&path).unwrap();
        let mut restored = Preferences::load_from(&path).unwrap();
        assert!(!restored.arrow_by_seconds);
        restored.arrow_by_seconds = true;
        assert_eq!(restored.arrow_seconds, 12);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn preferences_round_trip() {
        let prefs = Preferences {
            theme: ThemeMode::Dark,
            locale: Locale::ZhCn,
            last_import_dir: Some(PathBuf::from("C:/media")),
            remember_export_dir: false,
            last_export_dir: Some(PathBuf::from("D:/exports")),
            ffmpeg_path: None,
            preview_max_height: 720,
            preview_quality: PreviewQuality::default(),
            preview_muted: false,
            preview_volume_milli: 375,
            arrow_by_seconds: true,
            snapping: false,
            shortcuts: Default::default(),
            arrow_seconds: 5,
            selection_follows_playhead: false,
            remove_gaps_on_export: true,
            capture_suffix: "-poster".to_owned(),
            capture_format: CaptureFormat::Jpg,
        };

        let dir = std::env::temp_dir().join("clipforge-prefs-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("preferences.json");
        prefs.save_to(&path).unwrap();
        assert_eq!(Preferences::load_from(&path).unwrap(), prefs);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn theme_cycles_light_dark_system() {
        assert_eq!(ThemeMode::Light.next(), ThemeMode::Dark);
        assert_eq!(ThemeMode::Dark.next(), ThemeMode::System);
        assert_eq!(ThemeMode::System.next(), ThemeMode::Light);
        // Three clicks return to the starting point.
        let start = ThemeMode::System;
        assert_eq!(start.next().next().next(), start);
    }

    #[test]
    fn quality_maps_to_edge_caps() {
        assert_eq!(PreviewQuality::Full.max_edge(720), 720);
        assert_eq!(PreviewQuality::Half.max_edge(720), 360);
        assert_eq!(PreviewQuality::Third.max_edge(720), 240);
        assert_eq!(PreviewQuality::Quarter.max_edge(720), 180);
        // Never absurdly small.
        assert_eq!(PreviewQuality::Quarter.max_edge(320), 120);
    }

    #[test]
    fn unknown_or_missing_fields_use_defaults() {
        let parsed: Preferences = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(parsed.theme, ThemeMode::Dark);
        assert_eq!(parsed.locale, Locale::En);
        assert_eq!(parsed.preview_max_height, 720);
        assert_eq!(parsed.preview_quality, PreviewQuality::Full);
        assert!(parsed.selection_follows_playhead);
        assert!(parsed.remember_export_dir);
        assert_eq!(parsed.last_export_dir, None);
    }
}

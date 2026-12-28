//! Design tokens: the single source of truth for colors, radii and spacing.
//!
//! No widget or dialog may hard-code a color. If a new semantic color is
//! needed, add it here and map it in both palettes.

use egui::{Color32, CornerRadius};

/// Radii and paddings shared by every widget.
pub struct Metrics;

impl Metrics {
    pub const RADIUS_XL: u8 = 16;
    pub const RADIUS_LG: u8 = 12;
    pub const RADIUS_MD: u8 = 8;
    pub const RADIUS_SM: u8 = 6;
    pub const RADIUS_XS: u8 = 4;

    pub const TOOLBAR_HEIGHT: f32 = 48.0;
    pub const STATUS_HEIGHT: f32 = 26.0;
    pub const TIMELINE_DEFAULT_HEIGHT: f32 = 228.0;
    pub const TRANSPORT_HEIGHT: f32 = 44.0;
    pub const GAP: f32 = 8.0;
    pub const CONTROL_HEIGHT: f32 = 28.0;

    pub const RADIUS_LG_C: CornerRadius = CornerRadius::same(Self::RADIUS_LG);
    pub const RADIUS_MD_C: CornerRadius = CornerRadius::same(Self::RADIUS_MD);
    pub const RADIUS_SM_C: CornerRadius = CornerRadius::same(Self::RADIUS_SM);
    pub const RADIUS_XS_C: CornerRadius = CornerRadius::same(Self::RADIUS_XS);
}

/// Semantic color palette for one theme.
///
/// Keep the field names semantic (`bg_panel`, `text_muted`, `clip_video`) and
/// not literal (`gray_20`, `blue_500`) so both themes stay in sync.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub dark: bool,

    // Surfaces, from the window backdrop up to elevated popups.
    pub bg_base: Color32,
    pub bg_panel: Color32,
    pub bg_elevated: Color32,
    pub bg_sunken: Color32,
    pub bg_hover: Color32,
    /// Outer preview surface. Follows the theme so the chrome stays cohesive.
    pub bg_stage: Color32,
    /// The 16:9 frame well behind the image.
    ///
    /// Near-black in dark mode so letterbox bars read as part of the player.
    /// In light mode it is a flat light grey: a black slab punched into a white
    /// panel looks like a rendering fault, which is exactly how it read.
    pub bg_stage_inset: Color32,
    pub track_bg: Color32,

    // Text.
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub text_on_accent: Color32,

    // Brand and state.
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_soft: Color32,
    pub cyan: Color32,
    pub violet: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub divider: Color32,

    // Timeline.
    pub clip_video: Color32,
    pub clip_audio: Color32,
    pub clip_selected: Color32,
    pub playhead: Color32,
    pub chapter: Color32,

    pub warning: Color32,
    pub error: Color32,
    pub success: Color32,

    // Scrims and text that sits on the stage.
    //
    // The scrims stay dark in both themes because they are translucent veils
    // over arbitrary content. On-stage text, however, follows `bg_stage_inset`:
    // light grey well -> dark text, black well -> light text.
    pub scrim_modal: Color32,
    pub scrim_overlay: Color32,
    pub scrim_chip: Color32,
    pub shadow: Color32,
    pub on_stage_primary: Color32,
    pub on_stage_muted: Color32,
    /// Text drawn on a clip block. Clip fills are saturated in dark mode and
    /// pale in light mode, so this is the one place where light mode wants
    /// *darker* text than dark mode.
    pub on_clip: Color32,
    /// Highlight painted along the top of a progress fill.
    pub progress_highlight: Color32,
    /// Lighter overlay used for the moving stripes inside a progress fill.
    pub progress_stripe: Color32,
}

impl Palette {
    pub const LIGHT: Self = Self {
        dark: false,
        bg_base: Color32::from_rgb(0xF1, 0xF2, 0xF4),
        bg_panel: Color32::from_rgb(0xF7, 0xF8, 0xFA),
        bg_elevated: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        bg_sunken: Color32::from_rgb(0xE7, 0xE9, 0xED),
        bg_hover: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        bg_stage: Color32::from_rgb(0xEA, 0xEC, 0xEF),
        // Subtle elevated light card inside the stage so the empty state feels
        // inviting rather than a flat grey hole.
        bg_stage_inset: Color32::from_rgb(0xF4, 0xF5, 0xF7),
        track_bg: Color32::from_rgb(0xED, 0xEF, 0xF2),
        text_primary: Color32::from_rgb(0x14, 0x15, 0x18),
        text_secondary: Color32::from_rgb(0x52, 0x56, 0x60),
        text_muted: Color32::from_rgb(0x82, 0x87, 0x94),
        text_on_accent: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        accent: Color32::from_rgb(0x2F, 0x72, 0xDE),
        accent_hover: Color32::from_rgb(0x22, 0x60, 0xC7),
        accent_soft: Color32::from_rgba_unmultiplied_const(0x2F, 0x72, 0xDE, 0x21),
        cyan: Color32::from_rgb(0x15, 0x9A, 0x82),
        violet: Color32::from_rgb(0x6F, 0x5B, 0xC8),
        border: Color32::from_rgb(0xD5, 0xD8, 0xDF),
        border_strong: Color32::from_rgb(0xB8, 0xBD, 0xC8),
        divider: Color32::from_rgb(0xE4, 0xE6, 0xEC),
        clip_video: Color32::from_rgb(0xC7, 0xDD, 0xFC),
        clip_audio: Color32::from_rgb(0xC3, 0xEA, 0xE0),
        clip_selected: Color32::from_rgb(0x2F, 0x72, 0xDE),
        playhead: Color32::from_rgb(0xE0, 0x44, 0x3E),
        chapter: Color32::from_rgb(0xD9, 0x77, 0x06),
        warning: Color32::from_rgb(0xB2, 0x6A, 0x00),
        error: Color32::from_rgb(0xC6, 0x28, 0x28),
        success: Color32::from_rgb(0x2E, 0x7D, 0x32),
        // A light theme needs a much lighter veil; black-90% over a light
        // surface reads as a broken theme rather than a modal backdrop.
        scrim_modal: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 64),
        scrim_overlay: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 150),
        scrim_chip: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 150),
        shadow: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 80),
        // The light well is ~234 grey, so on-stage text has to be dark.
        on_stage_primary: Color32::from_rgb(0x2C, 0x30, 0x38),
        on_stage_muted: Color32::from_rgb(0x6A, 0x70, 0x7D),
        on_clip: Color32::from_rgb(0x16, 0x26, 0x3B),
        progress_highlight: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 38),
        progress_stripe: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 46),
    };

    pub const DARK: Self = Self {
        dark: true,
        // Pure neutral studio graphite: avoids colour-cast bias when judging
        // video frames and removes the blue-slate web-template look.
        bg_base: Color32::from_rgb(0x11, 0x11, 0x14),
        bg_panel: Color32::from_rgb(0x17, 0x17, 0x1B),
        bg_elevated: Color32::from_rgb(0x20, 0x20, 0x26),
        bg_sunken: Color32::from_rgb(0x0A, 0x0A, 0x0C),
        bg_hover: Color32::from_rgb(0x2A, 0x2A, 0x32),
        bg_stage: Color32::from_rgb(0x0D, 0x0D, 0x10),
        bg_stage_inset: Color32::from_rgb(0x14, 0x14, 0x18),
        track_bg: Color32::from_rgb(0x13, 0x13, 0x17),
        text_primary: Color32::from_rgb(0xF0, 0xF0, 0xF4),
        text_secondary: Color32::from_rgb(0xA1, 0xA1, 0xAA),
        text_muted: Color32::from_rgb(0x6E, 0x6E, 0x78),
        text_on_accent: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        accent: Color32::from_rgb(0x4C, 0x8D, 0xF6),
        accent_hover: Color32::from_rgb(0x68, 0xA1, 0xFA),
        accent_soft: Color32::from_rgba_unmultiplied_const(0x4C, 0x8D, 0xF6, 0x28),
        cyan: Color32::from_rgb(0x3B, 0xBF, 0xA6),
        violet: Color32::from_rgb(0x9B, 0x8A, 0xFB),
        border: Color32::from_rgb(0x2E, 0x2E, 0x37),
        border_strong: Color32::from_rgb(0x42, 0x42, 0x4E),
        divider: Color32::from_rgb(0x23, 0x23, 0x2A),
        clip_video: Color32::from_rgb(0x24, 0x3B, 0x5C),
        clip_audio: Color32::from_rgb(0x1B, 0x42, 0x3B),
        clip_selected: Color32::from_rgb(0x5B, 0x9B, 0xFF),
        playhead: Color32::from_rgb(0xF0, 0x52, 0x52),
        chapter: Color32::from_rgb(0xF5, 0x9E, 0x0B),
        warning: Color32::from_rgb(0xE5, 0xA9, 0x3B),
        error: Color32::from_rgb(0xF0, 0x64, 0x64),
        success: Color32::from_rgb(0x46, 0xC4, 0x78),
        scrim_modal: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 155),
        scrim_overlay: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 155),
        scrim_chip: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 155),
        shadow: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 115),
        on_stage_primary: Color32::from_rgb(0xD4, 0xD4, 0xDC),
        on_stage_muted: Color32::from_rgb(0x7A, 0x7A, 0x86),
        on_clip: Color32::from_rgb(0xEE, 0xF2, 0xF9),
        progress_highlight: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 38),
        progress_stripe: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 46),
    };

    pub const fn of(dark: bool) -> Self {
        if dark {
            Self::DARK
        } else {
            Self::LIGHT
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_are_distinct_and_complete() {
        let light = Palette::LIGHT;
        let dark = Palette::DARK;
        assert_ne!(light.bg_base, dark.bg_base);
        assert_ne!(light.text_primary, dark.text_primary);
        assert_ne!(light.accent, dark.accent);
        assert!(!light.dark);
        assert!(dark.dark);
        assert_eq!(Palette::of(true), Palette::DARK);
        assert_eq!(Palette::of(false), Palette::LIGHT);
    }
}

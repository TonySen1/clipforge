//! UI icon set.
//!
//! Icons are author-time SVGs (`assets/icons/ui/*.svg`) rasterised by
//! `cargo xtask ui-icons` into white-on-transparent PNGs. Rendering them white
//! and tinting at draw time means one asset serves both themes.
//!
//! Everything is `include_bytes!`, so the binaries ship inside the executable
//! and a packaged build needs no asset directory.

use egui::{Color32, ColorImage, Context, Painter, Rect, TextureHandle, TextureOptions};

/// One icon in the set.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Split,
    Merge,
    Duplicate,
    Razor,
    Scissors,
    Trash,
    Undo,
    Redo,
    Select,
    Crop,
    Magnet,
    Speed,
    Volume,
    VolumeMuted,
    Play,
    Pause,
    PrevFrame,
    NextFrame,
    Github,
    Capture,
    Import,
    Export,
    Keyboard,
    Settings,
    Info,
    ThemeLight,
    ThemeDark,
    ThemeAuto,
}

impl Icon {
    pub const ALL: [Self; 28] = [
        Self::Split,
        Self::Merge,
        Self::Duplicate,
        Self::Razor,
        Self::Scissors,
        Self::Trash,
        Self::Undo,
        Self::Redo,
        Self::Select,
        Self::Crop,
        Self::Magnet,
        Self::Speed,
        Self::Volume,
        Self::VolumeMuted,
        Self::Play,
        Self::Pause,
        Self::PrevFrame,
        Self::NextFrame,
        Self::Github,
        Self::Capture,
        Self::Import,
        Self::Export,
        Self::Keyboard,
        Self::Settings,
        Self::Info,
        Self::ThemeLight,
        Self::ThemeDark,
        Self::ThemeAuto,
    ];

    fn stem(self) -> &'static str {
        match self {
            Self::Split => "split",
            Self::Merge => "merge",
            Self::Duplicate => "duplicate",
            Self::Razor => "razor",
            Self::Scissors => "scissors",
            Self::Trash => "trash",
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::Select => "select",
            Self::Crop => "crop",
            Self::Magnet => "magnet",
            Self::Speed => "speed",
            Self::Volume => "volume",
            Self::VolumeMuted => "volume-muted",
            Self::Play => "play",
            Self::Pause => "pause",
            Self::PrevFrame => "prev-frame",
            Self::NextFrame => "next-frame",
            Self::Github => "github",
            Self::Capture => "capture",
            Self::Import => "import",
            Self::Export => "export",
            Self::Keyboard => "keyboard",
            Self::Settings => "settings",
            Self::Info => "info",
            Self::ThemeLight => "theme-light",
            Self::ThemeDark => "theme-dark",
            Self::ThemeAuto => "theme-auto",
        }
    }

    /// 64 px PNG sources across the entire icon set keep 1.8 px strokes crisp
    /// on both 1x and HiDPI displays without stair-stepping.
    fn bytes(self) -> &'static [u8] {
        match self {
            Self::Split => include_bytes!("../../../assets/icons/ui-png/split-64.png"),
            Self::Merge => include_bytes!("../../../assets/icons/ui-png/merge-64.png"),
            Self::Duplicate => include_bytes!("../../../assets/icons/ui-png/duplicate-64.png"),
            Self::Razor => include_bytes!("../../../assets/icons/ui-png/razor-64.png"),
            Self::Scissors => include_bytes!("../../../assets/icons/ui-png/scissors-64.png"),
            Self::Trash => include_bytes!("../../../assets/icons/ui-png/trash-64.png"),
            Self::Undo => include_bytes!("../../../assets/icons/ui-png/undo-64.png"),
            Self::Redo => include_bytes!("../../../assets/icons/ui-png/redo-64.png"),
            Self::Select => include_bytes!("../../../assets/icons/ui-png/select-64.png"),
            Self::Crop => include_bytes!("../../../assets/icons/ui-png/crop-64.png"),
            Self::Magnet => include_bytes!("../../../assets/icons/ui-png/magnet-64.png"),
            Self::Speed => include_bytes!("../../../assets/icons/ui-png/speed-64.png"),
            Self::Volume => include_bytes!("../../../assets/icons/ui-png/volume-64.png"),
            Self::VolumeMuted => {
                include_bytes!("../../../assets/icons/ui-png/volume-muted-64.png")
            }
            Self::Play => include_bytes!("../../../assets/icons/ui-png/play-64.png"),
            Self::Pause => include_bytes!("../../../assets/icons/ui-png/pause-64.png"),
            Self::PrevFrame => include_bytes!("../../../assets/icons/ui-png/prev-frame-64.png"),
            Self::NextFrame => include_bytes!("../../../assets/icons/ui-png/next-frame-64.png"),
            Self::Github => include_bytes!("../../../assets/icons/ui-png/github-64.png"),
            Self::Capture => include_bytes!("../../../assets/icons/ui-png/capture-64.png"),
            Self::Import => include_bytes!("../../../assets/icons/ui-png/import-64.png"),
            Self::Export => include_bytes!("../../../assets/icons/ui-png/export-64.png"),
            Self::Keyboard => include_bytes!("../../../assets/icons/ui-png/keyboard-64.png"),
            Self::Settings => include_bytes!("../../../assets/icons/ui-png/settings-64.png"),
            Self::Info => include_bytes!("../../../assets/icons/ui-png/info-64.png"),
            Self::ThemeLight => include_bytes!("../../../assets/icons/ui-png/theme-light-64.png"),
            Self::ThemeDark => include_bytes!("../../../assets/icons/ui-png/theme-dark-64.png"),
            Self::ThemeAuto => include_bytes!("../../../assets/icons/ui-png/theme-auto-64.png"),
        }
    }
}

/// Handles for every icon, created once at startup.
pub struct IconSet {
    textures: Vec<(Icon, TextureHandle)>,
}

impl IconSet {
    pub fn load(ctx: &Context) -> Self {
        let textures = Icon::ALL
            .into_iter()
            .filter_map(|icon| load(ctx, icon).map(|handle| (icon, handle)))
            .collect();
        Self { textures }
    }

    pub fn get(&self, icon: Icon) -> Option<&TextureHandle> {
        self.textures
            .iter()
            .find(|(candidate, _)| *candidate == icon)
            .map(|(_, handle)| handle)
    }
}

fn load(ctx: &Context, icon: Icon) -> Option<TextureHandle> {
    let image = image::load_from_memory(icon.bytes()).ok()?.to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let color = ColorImage::from_rgba_unmultiplied(size, image.as_raw());
    Some(ctx.load_texture(
        format!("clipforge_icon_{}", icon.stem()),
        color,
        TextureOptions::LINEAR,
    ))
}

/// Draws an icon tinted to `color`, centered inside `container` at `side` × `side`.
pub fn paint_centered(
    painter: &Painter,
    icons: &IconSet,
    icon: Icon,
    container: Rect,
    side: f32,
    color: Color32,
) -> bool {
    let Some(texture) = icons.get(icon) else {
        return false;
    };
    let image_rect = Rect::from_center_size(container.center(), egui::vec2(side, side));
    let mut mesh = egui::Mesh::with_texture(texture.id());
    let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    mesh.add_rect_with_uv(image_rect, uv, color);
    painter.add(egui::Shape::mesh(mesh));
    true
}

/// Draws an icon tinted to `color`, centered in a `size` × `size` box.
///
/// Returns `false` when the texture failed to load, so callers can fall back to
/// a text label instead of leaving a hole.
pub fn draw(ui: &mut egui::Ui, icons: &IconSet, icon: Icon, size: f32, color: Color32) -> bool {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    paint_centered(ui.painter(), icons, icon, rect, size, color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_embedded_bytes() {
        for icon in Icon::ALL {
            assert!(!icon.bytes().is_empty(), "{:?} has no data", icon);
        }
    }

    #[test]
    fn stems_are_unique() {
        let mut stems: Vec<&str> = Icon::ALL.iter().map(|icon| icon.stem()).collect();
        stems.sort_unstable();
        let count = stems.len();
        stems.dedup();
        assert_eq!(stems.len(), count);
    }
}

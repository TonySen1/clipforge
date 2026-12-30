//! Platform-independent editing shortcuts. Only overrides are stored.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ShortcutAction {
    PlayPause,
    Split,
    Merge,
    Delete,
    PrevCut,
    NextCut,
    AddChapter,
    FitTimeline,
    CopyClip,
    PasteClip,
    DuplicateClip,
    Undo,
    Redo,
    Export,
}

impl ShortcutAction {
    pub const ALL: [Self; 14] = [
        Self::PlayPause,
        Self::Split,
        Self::Merge,
        Self::Delete,
        Self::PrevCut,
        Self::NextCut,
        Self::AddChapter,
        Self::FitTimeline,
        Self::CopyClip,
        Self::PasteClip,
        Self::DuplicateClip,
        Self::Undo,
        Self::Redo,
        Self::Export,
    ];
    pub fn default_binding(self) -> KeyBinding {
        use ShortcutKey::*;
        match self {
            Self::PlayPause => KeyBinding::new(Space, false, false, false),
            Self::Split => KeyBinding::new(S, false, false, false),
            Self::Merge => KeyBinding::new(M, false, false, false),
            Self::Delete => KeyBinding::new(Delete, false, false, false),
            Self::PrevCut => KeyBinding::new(ArrowUp, false, false, false),
            Self::NextCut => KeyBinding::new(ArrowDown, false, false, false),
            Self::AddChapter => KeyBinding::new(C, false, false, false),
            Self::FitTimeline => KeyBinding::new(Backslash, false, false, false),
            Self::CopyClip => KeyBinding::new(C, true, false, false),
            Self::PasteClip => KeyBinding::new(V, true, false, false),
            Self::DuplicateClip => KeyBinding::new(D, true, false, false),
            Self::Undo => KeyBinding::new(Z, true, false, false),
            Self::Redo => KeyBinding::new(Z, true, true, false),
            Self::Export => KeyBinding::new(E, true, false, false),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShortcutKey {
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    Tab,
    Backspace,
    Enter,
    Space,
    Insert,
    Delete,
    Home,
    End,
    PageUp,
    PageDown,
    Colon,
    Comma,
    Backslash,
    Slash,
    Pipe,
    Questionmark,
    Exclamationmark,
    OpenBracket,
    CloseBracket,
    OpenCurlyBracket,
    CloseCurlyBracket,
    Backtick,
    Minus,
    Period,
    Plus,
    Equals,
    Semicolon,
    Quote,
    Num0,
    Num1,
    Num2,
    Num3,
    Num4,
    Num5,
    Num6,
    Num7,
    Num8,
    Num9,
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    F13,
    F14,
    F15,
    F16,
    F17,
    F18,
    F19,
    F20,
    F21,
    F22,
    F23,
    F24,
    F25,
    F26,
    F27,
    F28,
    F29,
    F30,
    F31,
    F32,
    F33,
    F34,
    F35,
}

impl fmt::Display for ShortcutKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use ShortcutKey::*;
        let text = match self {
            ArrowDown => "↓",
            ArrowLeft => "←",
            ArrowRight => "→",
            ArrowUp => "↑",
            Colon => ":",
            Comma => ",",
            Backslash => "\\",
            Slash => "/",
            Pipe => "|",
            Questionmark => "?",
            Exclamationmark => "!",
            OpenBracket => "[",
            CloseBracket => "]",
            OpenCurlyBracket => "{",
            CloseCurlyBracket => "}",
            Backtick => "`",
            Minus => "-",
            Period => ".",
            Plus => "+",
            Equals => "=",
            Semicolon => ";",
            Quote => "'",
            Num0 => "0",
            Num1 => "1",
            Num2 => "2",
            Num3 => "3",
            Num4 => "4",
            Num5 => "5",
            Num6 => "6",
            Num7 => "7",
            Num8 => "8",
            Num9 => "9",
            _ => return write!(f, "{self:?}"),
        };
        f.write_str(text)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyBinding {
    pub key: ShortcutKey,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}
impl KeyBinding {
    pub const fn new(key: ShortcutKey, ctrl: bool, shift: bool, alt: bool) -> Self {
        Self {
            key,
            ctrl,
            shift,
            alt,
        }
    }
}
impl fmt::Display for KeyBinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.ctrl {
            f.write_str("Ctrl+")?;
        }
        if self.shift {
            f.write_str("Shift+")?;
        }
        if self.alt {
            f.write_str("Alt+")?;
        }
        self.key.fmt(f)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ShortcutMap(BTreeMap<ShortcutAction, KeyBinding>);
impl ShortcutMap {
    pub fn binding(&self, action: ShortcutAction) -> KeyBinding {
        self.0
            .get(&action)
            .copied()
            .unwrap_or_else(|| action.default_binding())
    }
    fn owner(&self, binding: KeyBinding) -> Option<ShortcutAction> {
        ShortcutAction::ALL
            .into_iter()
            .find(|&a| self.binding(a) == binding)
    }
    pub fn set(
        &mut self,
        action: ShortcutAction,
        binding: KeyBinding,
    ) -> Result<(), ShortcutAction> {
        if let Some(other) = self.owner(binding).filter(|&other| other != action) {
            return Err(other);
        }
        if binding == action.default_binding() {
            self.0.remove(&action);
        } else {
            self.0.insert(action, binding);
        }
        Ok(())
    }
    pub fn reset(&mut self) {
        self.0.clear();
    }
    pub fn resolve(&self, binding: KeyBinding) -> Option<ShortcutAction> {
        if let Some(action) = self.owner(binding) {
            return Some(action);
        }
        if binding.ctrl || binding.shift || binding.alt {
            return None;
        }
        let alias = match binding.key {
            ShortcutKey::PageUp => ShortcutAction::PrevCut,
            ShortcutKey::PageDown => ShortcutAction::NextCut,
            ShortcutKey::Backspace => ShortcutAction::Delete,
            _ => return None,
        };
        (!self.0.contains_key(&alias)).then_some(alias)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ShortcutAction::*;
    #[test]
    fn display_navigation_numbers_and_symbols() {
        use ShortcutKey::*;
        for (key, label) in [
            (PageUp, "PageUp"),
            (PageDown, "PageDown"),
            (Num0, "0"),
            (Num9, "9"),
            (Slash, "/"),
            (Comma, ","),
            (Colon, ":"),
            (Quote, "'"),
        ] {
            assert_eq!(key.to_string(), label);
        }
    }

    #[test]
    fn defaults_and_alias_precedence() {
        let mut map = ShortcutMap::default();
        for (action, label) in ShortcutAction::ALL.into_iter().zip([
            "Space",
            "S",
            "M",
            "Delete",
            "↑",
            "↓",
            "C",
            r"\",
            "Ctrl+C",
            "Ctrl+V",
            "Ctrl+D",
            "Ctrl+Z",
            "Ctrl+Shift+Z",
            "Ctrl+E",
        ]) {
            assert_eq!(map.binding(action).to_string(), label);
            assert_eq!(map.resolve(map.binding(action)), Some(action));
        }
        for (key, action) in [
            (ShortcutKey::Backspace, Delete),
            (ShortcutKey::PageUp, PrevCut),
            (ShortcutKey::PageDown, NextCut),
        ] {
            let alias = KeyBinding::new(key, false, false, false);
            assert_eq!(map.resolve(alias), Some(action));
            map.set(Split, alias).unwrap();
            assert_eq!(map.resolve(alias), Some(Split));
            map.reset();
            map.set(action, KeyBinding::new(ShortcutKey::K, false, false, false))
                .unwrap();
            assert_eq!(map.resolve(alias), None);
            map.reset();
        }
    }
    #[test]
    fn legacy_partial_conflict_and_roundtrip() {
        use crate::Preferences;
        let mut p: Preferences = serde_json::from_str("{}").unwrap();
        assert_eq!(p.shortcuts, ShortcutMap::default());
        assert_eq!(p.shortcuts.set(Merge, Split.default_binding()), Err(Split));
        assert_eq!(p.shortcuts.binding(Merge), Merge.default_binding());
        let custom = KeyBinding::new(ShortcutKey::K, true, false, true);
        p.shortcuts.set(Split, custom).unwrap();
        let mut restored: Preferences =
            serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(restored.shortcuts.binding(Split), custom);
        assert_eq!(restored.shortcuts.binding(Undo), Undo.default_binding());
        restored.shortcuts.reset();
        assert_eq!(restored.shortcuts, ShortcutMap::default());
    }
}

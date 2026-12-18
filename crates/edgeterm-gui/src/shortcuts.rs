//! Configurable application keyboard shortcuts: bindings, labels and validation.

use std::collections::BTreeMap;

use egui::{Key, Modifiers};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShortcutCommand {
    NewSession,
    CloseSession,
    PrevTab,
    NextTab,
    SplitRight,
    SplitDown,
    PrevPane,
    NextPane,
    Copy,
    Paste,
    SelectAll,
    Find,
    FindNext,
    Clear,
    RevealCwd,
    PanelSessions,
    PanelFiler,
    PanelSender,
}

impl ShortcutCommand {
    pub const ALL: [Self; 18] = [
        Self::NewSession,
        Self::CloseSession,
        Self::PrevTab,
        Self::NextTab,
        Self::SplitRight,
        Self::SplitDown,
        Self::PrevPane,
        Self::NextPane,
        Self::Copy,
        Self::Paste,
        Self::SelectAll,
        Self::Find,
        Self::FindNext,
        Self::Clear,
        Self::RevealCwd,
        Self::PanelSessions,
        Self::PanelFiler,
        Self::PanelSender,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::NewSession => "New Session",
            Self::CloseSession => "Close Session",
            Self::PrevTab => "Previous Session",
            Self::NextTab => "Next Session",
            Self::SplitRight => "Split Right",
            Self::SplitDown => "Split Down",
            Self::PrevPane => "Previous Pane",
            Self::NextPane => "Next Pane",
            Self::Copy => "Copy",
            Self::Paste => "Paste",
            Self::SelectAll => "Select All",
            Self::Find => "Find",
            Self::FindNext => "Find Next",
            Self::Clear => "Clear Buffer",
            Self::RevealCwd => "Reveal Working Directory",
            Self::PanelSessions => "Toggle Session Panel",
            Self::PanelFiler => "Toggle Filer Panel",
            Self::PanelSender => "Toggle Sender Panel",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::NewSession => "Open the new-session dialog",
            Self::CloseSession => "Close the current tab",
            Self::PrevTab => "Select the tab on the left",
            Self::NextTab => "Select the tab on the right",
            Self::SplitRight => "Open the current session's profile again in a pane to the right",
            Self::SplitDown => "Open the current session's profile again in a pane below",
            Self::PrevPane => "Focus the pane before this one",
            Self::NextPane => "Focus the pane after this one",
            Self::Copy => "Copy the terminal selection",
            Self::Paste => "Paste the clipboard into the terminal",
            Self::SelectAll => "Select the whole terminal buffer",
            Self::Find => "Search the terminal buffer",
            Self::FindNext => "Jump to the next match",
            Self::Clear => "Clear the screen and scrollback",
            Self::RevealCwd => "Point the Filer at the shell's directory",
            Self::PanelSessions => "Show or hide the left panel",
            Self::PanelFiler => "Show or hide the right panel",
            Self::PanelSender => "Show or hide the bottom panel",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutChord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    pub code: String,
}

pub type ShortcutBindings = BTreeMap<ShortcutCommand, Option<ShortcutChord>>;
pub type ShortcutOverrides = BTreeMap<ShortcutCommand, Option<ShortcutChord>>;

fn chord(code: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) -> ShortcutChord {
    ShortcutChord {
        ctrl,
        alt,
        shift,
        meta,
        code: code.to_string(),
    }
}

pub fn defaults() -> ShortcutBindings {
    let mut bindings = ShortcutBindings::new();
    let custom =
        |bindings: &mut ShortcutBindings, command: ShortcutCommand, chord: ShortcutChord| {
            bindings.insert(command, Some(chord));
        };
    if cfg!(target_os = "macos") {
        custom(
            &mut bindings,
            ShortcutCommand::NewSession,
            chord("KeyN", false, false, false, true),
        );
        custom(
            &mut bindings,
            ShortcutCommand::CloseSession,
            chord("KeyW", false, false, false, true),
        );
        custom(
            &mut bindings,
            ShortcutCommand::Find,
            chord("KeyF", false, false, false, true),
        );
        custom(
            &mut bindings,
            ShortcutCommand::FindNext,
            chord("KeyG", false, false, false, true),
        );
        custom(
            &mut bindings,
            ShortcutCommand::Clear,
            chord("KeyK", false, false, false, true),
        );
        custom(
            &mut bindings,
            ShortcutCommand::RevealCwd,
            chord("KeyJ", false, false, false, true),
        );
        custom(
            &mut bindings,
            ShortcutCommand::PrevTab,
            chord("BracketLeft", false, false, false, true),
        );
        custom(
            &mut bindings,
            ShortcutCommand::NextTab,
            chord("BracketRight", false, false, false, true),
        );
        custom(
            &mut bindings,
            ShortcutCommand::SplitRight,
            chord("Backslash", false, false, false, true),
        );
        custom(
            &mut bindings,
            ShortcutCommand::SplitDown,
            chord("Backslash", false, false, true, true),
        );
        custom(
            &mut bindings,
            ShortcutCommand::PrevPane,
            chord("BracketLeft", false, true, false, true),
        );
        custom(
            &mut bindings,
            ShortcutCommand::NextPane,
            chord("BracketRight", false, true, false, true),
        );
        custom(
            &mut bindings,
            ShortcutCommand::Copy,
            chord("KeyC", false, false, false, true),
        );
        custom(
            &mut bindings,
            ShortcutCommand::Paste,
            chord("KeyV", false, false, false, true),
        );
        custom(
            &mut bindings,
            ShortcutCommand::SelectAll,
            chord("KeyA", false, false, false, true),
        );
        custom(
            &mut bindings,
            ShortcutCommand::PanelSessions,
            chord("ArrowLeft", false, true, false, true),
        );
        custom(
            &mut bindings,
            ShortcutCommand::PanelFiler,
            chord("ArrowRight", false, true, false, true),
        );
        custom(
            &mut bindings,
            ShortcutCommand::PanelSender,
            chord("ArrowDown", false, true, false, true),
        );
    } else {
        custom(
            &mut bindings,
            ShortcutCommand::NewSession,
            chord("KeyN", false, true, false, false),
        );
        custom(
            &mut bindings,
            ShortcutCommand::CloseSession,
            chord("KeyW", true, false, true, false),
        );
        custom(
            &mut bindings,
            ShortcutCommand::Find,
            chord("KeyF", true, false, true, false),
        );
        custom(
            &mut bindings,
            ShortcutCommand::FindNext,
            chord("KeyG", true, false, true, false),
        );
        custom(
            &mut bindings,
            ShortcutCommand::Clear,
            chord("KeyK", false, true, false, false),
        );
        custom(
            &mut bindings,
            ShortcutCommand::RevealCwd,
            chord("KeyJ", true, false, true, false),
        );
        custom(
            &mut bindings,
            ShortcutCommand::PrevTab,
            chord("BracketLeft", false, true, false, false),
        );
        custom(
            &mut bindings,
            ShortcutCommand::NextTab,
            chord("BracketRight", false, true, false, false),
        );
        custom(
            &mut bindings,
            ShortcutCommand::SplitRight,
            chord("Backslash", true, false, true, false),
        );
        custom(
            &mut bindings,
            ShortcutCommand::SplitDown,
            chord("Backslash", true, true, false, false),
        );
        custom(
            &mut bindings,
            ShortcutCommand::PrevPane,
            chord("BracketLeft", true, true, false, false),
        );
        custom(
            &mut bindings,
            ShortcutCommand::NextPane,
            chord("BracketRight", true, true, false, false),
        );
        custom(
            &mut bindings,
            ShortcutCommand::Copy,
            chord("KeyC", true, false, true, false),
        );
        custom(
            &mut bindings,
            ShortcutCommand::Paste,
            chord("KeyV", true, false, true, false),
        );
        custom(
            &mut bindings,
            ShortcutCommand::SelectAll,
            chord("KeyA", true, false, true, false),
        );
        custom(
            &mut bindings,
            ShortcutCommand::PanelSessions,
            chord("ArrowLeft", true, true, false, false),
        );
        custom(
            &mut bindings,
            ShortcutCommand::PanelFiler,
            chord("ArrowRight", true, true, false, false),
        );
        custom(
            &mut bindings,
            ShortcutCommand::PanelSender,
            chord("ArrowDown", true, true, false, false),
        );
    }
    bindings
}

pub fn same_chord(a: &Option<ShortcutChord>, b: &Option<ShortcutChord>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.ctrl == b.ctrl
                && a.alt == b.alt
                && a.shift == b.shift
                && a.meta == b.meta
                && a.code == b.code
        }
        _ => false,
    }
}

fn code_character(code: &str) -> Option<String> {
    if let Some(letter) = code.strip_prefix("Key") {
        let bytes = letter.as_bytes();
        if bytes.len() == 1 && bytes[0].is_ascii_uppercase() {
            return Some(letter.to_ascii_lowercase());
        }
    }
    if let Some(digit) = code.strip_prefix("Digit") {
        let bytes = digit.as_bytes();
        if bytes.len() == 1 && bytes[0].is_ascii_digit() {
            return Some(digit.to_string());
        }
    }
    None
}

fn key_label(code: &str) -> String {
    let label = match code {
        "ArrowLeft" => "←",
        "ArrowRight" => "→",
        "ArrowUp" => "↑",
        "ArrowDown" => "↓",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Backslash" => "\\",
        "Semicolon" => ";",
        "Quote" => "'",
        "Comma" => ",",
        "Period" => ".",
        "Slash" => "/",
        "Minus" => "-",
        "Equal" => "=",
        "Backquote" => "`",
        "Space" => "Space",
        "Enter" => {
            if cfg!(target_os = "macos") {
                "↩"
            } else {
                "Enter"
            }
        }
        "Tab" => "Tab",
        "Backspace" => {
            if cfg!(target_os = "macos") {
                "⌫"
            } else {
                "Backspace"
            }
        }
        "Delete" => {
            if cfg!(target_os = "macos") {
                "⌦"
            } else {
                "Del"
            }
        }
        "Escape" => "Esc",
        "Home" => "Home",
        "End" => "End",
        "PageUp" => "PgUp",
        "PageDown" => "PgDn",
        "Insert" => "Ins",
        _ => {
            if let Some(rest) = code.strip_prefix("Key") {
                rest
            } else if let Some(rest) = code.strip_prefix("Digit") {
                rest
            } else {
                code
            }
        }
    };
    label.to_string()
}

pub fn chord_label(binding: &Option<ShortcutChord>) -> String {
    let Some(binding) = binding else {
        return String::new();
    };
    if cfg!(target_os = "macos") {
        let mut text = String::new();
        if binding.ctrl {
            text.push('⌃');
        }
        if binding.alt {
            text.push('⌥');
        }
        if binding.shift {
            text.push('⇧');
        }
        if binding.meta {
            text.push('⌘');
        }
        text.push_str(&key_label(&binding.code));
        return text;
    }
    let mut parts = Vec::new();
    if binding.ctrl {
        parts.push("Ctrl".to_string());
    }
    if binding.alt {
        parts.push("Alt".to_string());
    }
    if binding.shift {
        parts.push("Shift".to_string());
    }
    if binding.meta {
        parts.push(if cfg!(target_os = "windows") {
            "Win".to_string()
        } else {
            "Super".to_string()
        });
    }
    parts.push(key_label(&binding.code));
    parts.join("+")
}

pub fn chord_problem(binding: &ShortcutChord) -> Option<String> {
    let bare_shift = binding.shift
        && matches!(
            binding.code.as_str(),
            "Insert" | "Delete" | "Home" | "End" | "PageUp" | "PageDown"
        )
        || binding.shift
            && binding.code.strip_prefix('F').is_some_and(|number| {
                number
                    .parse::<u8>()
                    .is_ok_and(|value| value >= 1 && value <= 24)
            });
    if !binding.ctrl && !binding.alt && !binding.meta && !bare_shift {
        return Some(if cfg!(target_os = "macos") {
            crate::i18n::tr("Hold ⌘, ⌥ or ⌃ as well, or the key would be typed into the terminal.")
        } else {
            crate::i18n::tr(
                "Hold Ctrl or Alt as well, or the key would be typed into the terminal.",
            )
        });
    }
    if cfg!(target_os = "macos") {
        let reserved = [
            (chord("KeyX", false, false, false, true), "Cut"),
            (chord("KeyQ", false, false, false, true), "Quit EdgeTerm"),
            (chord("KeyH", false, false, false, true), "Hide EdgeTerm"),
            (chord("KeyM", false, false, false, true), "Minimize"),
        ];
        for (reserved, owner) in reserved {
            if binding == &reserved {
                return Some(crate::i18n::tr_with(
                    "{chord} is already {owner}.",
                    &[
                        ("chord", chord_label(&Some(binding.clone()))),
                        ("owner", crate::i18n::tr(owner)),
                    ],
                ));
            }
        }
    }
    if let Some(digit) = binding
        .code
        .strip_prefix("Digit")
        .filter(|digit| matches!(*digit, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"))
    {
        let switches_tabs = if cfg!(target_os = "macos") {
            binding.meta && !binding.ctrl && !binding.alt && !binding.shift
        } else {
            binding.alt && !binding.ctrl && !binding.meta && !binding.shift
        };
        if switches_tabs {
            return Some(crate::i18n::tr_with(
                "{chord} switches to tab {digit}.",
                &[
                    ("chord", chord_label(&Some(binding.clone()))),
                    ("digit", digit.to_string()),
                ],
            ));
        }
    }
    None
}

fn is_boolean(value: &serde_json::Value) -> bool {
    value.is_boolean()
}

fn parse_chord(value: &serde_json::Value) -> Option<ShortcutChord> {
    let object = value.as_object()?;
    let code = object
        .get("code")?
        .as_str()
        .filter(|code| !code.is_empty())?;
    let boolean = |key: &str| -> Option<bool> {
        let raw = object.get(key)?;
        is_boolean(raw).then(|| raw.as_bool()).flatten()
    };
    Some(ShortcutChord {
        ctrl: boolean("ctrl")?,
        alt: boolean("alt")?,
        shift: boolean("shift")?,
        meta: boolean("meta")?,
        code: code.chars().take(40).collect(),
    })
}

pub fn parse_shortcuts(
    value: &serde_json::Value,
    base: &ShortcutBindings,
) -> Option<ShortcutBindings> {
    let object = value.as_object()?;
    let mut bindings = base.clone();
    for command in ShortcutCommand::ALL {
        let key = match command {
            ShortcutCommand::NewSession => "newSession",
            ShortcutCommand::CloseSession => "closeSession",
            ShortcutCommand::PrevTab => "prevTab",
            ShortcutCommand::NextTab => "nextTab",
            ShortcutCommand::SplitRight => "splitRight",
            ShortcutCommand::SplitDown => "splitDown",
            ShortcutCommand::PrevPane => "prevPane",
            ShortcutCommand::NextPane => "nextPane",
            ShortcutCommand::Copy => "copy",
            ShortcutCommand::Paste => "paste",
            ShortcutCommand::SelectAll => "selectAll",
            ShortcutCommand::Find => "find",
            ShortcutCommand::FindNext => "findNext",
            ShortcutCommand::Clear => "clear",
            ShortcutCommand::RevealCwd => "revealCwd",
            ShortcutCommand::PanelSessions => "panelSessions",
            ShortcutCommand::PanelFiler => "panelFiler",
            ShortcutCommand::PanelSender => "panelSender",
        };
        let Some(entry) = object.get(key) else {
            continue;
        };
        if entry.is_null() {
            bindings.insert(command, None);
        } else if let Some(parsed) = parse_chord(entry) {
            bindings.insert(command, Some(parsed));
        }
    }
    Some(bindings)
}

pub fn overrides(bindings: &ShortcutBindings) -> ShortcutOverrides {
    let defaults = defaults();
    let mut overrides = ShortcutOverrides::new();
    for command in ShortcutCommand::ALL {
        let current = bindings.get(&command).cloned().flatten();
        let default = defaults.get(&command).cloned().flatten();
        if !same_chord(&current, &default) {
            overrides.insert(command, current);
        }
    }
    overrides
}

fn code_for_egui_key(key: Key) -> Option<&'static str> {
    Some(match key {
        Key::ArrowDown => "ArrowDown",
        Key::ArrowLeft => "ArrowLeft",
        Key::ArrowRight => "ArrowRight",
        Key::ArrowUp => "ArrowUp",
        Key::Escape => "Escape",
        Key::Tab => "Tab",
        Key::Backspace => "Backspace",
        Key::Enter => "Enter",
        Key::Space => "Space",
        Key::Insert => "Insert",
        Key::Delete => "Delete",
        Key::Home => "Home",
        Key::End => "End",
        Key::PageUp => "PageUp",
        Key::PageDown => "PageDown",
        Key::Comma => "Comma",
        Key::Backslash => "Backslash",
        Key::Slash => "Slash",
        Key::OpenBracket => "BracketLeft",
        Key::CloseBracket => "BracketRight",
        Key::Backtick => "Backquote",
        Key::Minus => "Minus",
        Key::Period => "Period",
        Key::Equals => "Equal",
        Key::Semicolon => "Semicolon",
        Key::Quote => "Quote",
        Key::Num0 => "Digit0",
        Key::Num1 => "Digit1",
        Key::Num2 => "Digit2",
        Key::Num3 => "Digit3",
        Key::Num4 => "Digit4",
        Key::Num5 => "Digit5",
        Key::Num6 => "Digit6",
        Key::Num7 => "Digit7",
        Key::Num8 => "Digit8",
        Key::Num9 => "Digit9",
        Key::A => "KeyA",
        Key::B => "KeyB",
        Key::C => "KeyC",
        Key::D => "KeyD",
        Key::E => "KeyE",
        Key::F => "KeyF",
        Key::G => "KeyG",
        Key::H => "KeyH",
        Key::I => "KeyI",
        Key::J => "KeyJ",
        Key::K => "KeyK",
        Key::L => "KeyL",
        Key::M => "KeyM",
        Key::N => "KeyN",
        Key::O => "KeyO",
        Key::P => "KeyP",
        Key::Q => "KeyQ",
        Key::R => "KeyR",
        Key::S => "KeyS",
        Key::T => "KeyT",
        Key::U => "KeyU",
        Key::V => "KeyV",
        Key::W => "KeyW",
        Key::X => "KeyX",
        Key::Y => "KeyY",
        Key::Z => "KeyZ",
        Key::F1 => "F1",
        Key::F2 => "F2",
        Key::F3 => "F3",
        Key::F4 => "F4",
        Key::F5 => "F5",
        Key::F6 => "F6",
        Key::F7 => "F7",
        Key::F8 => "F8",
        Key::F9 => "F9",
        Key::F10 => "F10",
        Key::F11 => "F11",
        Key::F12 => "F12",
        Key::F13 => "F13",
        Key::F14 => "F14",
        Key::F15 => "F15",
        Key::F16 => "F16",
        Key::F17 => "F17",
        Key::F18 => "F18",
        Key::F19 => "F19",
        Key::F20 => "F20",
        Key::F21 => "F21",
        Key::F22 => "F22",
        Key::F23 => "F23",
        Key::F24 => "F24",
        _ => return None,
    })
}

pub fn chord_from_egui(key: Key, modifiers: Modifiers) -> Option<ShortcutChord> {
    let code = code_for_egui_key(key)?;
    Some(ShortcutChord {
        ctrl: modifiers.ctrl,
        alt: modifiers.alt,
        shift: modifiers.shift,
        meta: modifiers.mac_cmd,
        code: code.to_string(),
    })
}

pub fn chord_matches(binding: &ShortcutChord, key: Key, modifiers: Modifiers) -> bool {
    let Some(chord) = chord_from_egui(key, modifiers) else {
        return false;
    };
    if binding.ctrl != chord.ctrl
        || binding.alt != chord.alt
        || binding.shift != chord.shift
        || binding.meta != chord.meta
    {
        return false;
    }
    if binding.code == chord.code {
        return true;
    }
    let character = code_character(&binding.code);
    if let Some(character) = character {
        if let Some(actual) = code_character(&chord.code) {
            return actual == character;
        }
    }
    false
}

pub fn match_shortcut(
    bindings: &ShortcutBindings,
    key: Key,
    modifiers: Modifiers,
) -> Option<ShortcutCommand> {
    for command in ShortcutCommand::ALL {
        if let Some(Some(binding)) = bindings.get(&command)
            && chord_matches(binding, key, modifiers)
        {
            return Some(command);
        }
    }
    None
}

pub fn tab_number_shortcut(key: Key, modifiers: Modifiers) -> Option<usize> {
    let index = match key {
        Key::Num1 => 1,
        Key::Num2 => 2,
        Key::Num3 => 3,
        Key::Num4 => 4,
        Key::Num5 => 5,
        Key::Num6 => 6,
        Key::Num7 => 7,
        Key::Num8 => 8,
        Key::Num9 => 9,
        _ => return None,
    };
    let modifier_matches = if cfg!(target_os = "macos") {
        modifiers.mac_cmd && !modifiers.ctrl && !modifiers.alt && !modifiers.shift
    } else {
        modifiers.alt && !modifiers.ctrl && !modifiers.mac_cmd && !modifiers.shift
    };
    modifier_matches.then(|| index - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_cover_every_command_and_validate() {
        let bindings = defaults();
        for command in ShortcutCommand::ALL {
            let binding = bindings
                .get(&command)
                .cloned()
                .flatten()
                .unwrap_or_else(|| panic!("missing default for {command:?}"));
            assert_eq!(chord_problem(&binding), None, "{command:?} invalid");
        }
        assert!(overrides(&bindings).is_empty());
    }

    #[test]
    fn parse_shortcuts_keeps_base_for_missing_and_supports_null() {
        let base = defaults();
        let value = serde_json::json!({
            "clear": null,
            "find": { "ctrl": true, "alt": false, "shift": false, "meta": false, "code": "KeyL" },
            "copy": { "ctrl": "bad" }
        });
        let parsed = parse_shortcuts(&value, &base).expect("shortcuts table");
        assert_eq!(parsed.get(&ShortcutCommand::Clear), Some(&None));
        assert_eq!(
            parsed
                .get(&ShortcutCommand::Find)
                .cloned()
                .flatten()
                .map(|chord| chord.code),
            Some("KeyL".into())
        );
        assert_eq!(
            parsed.get(&ShortcutCommand::Copy),
            base.get(&ShortcutCommand::Copy)
        );
        let diff = overrides(&parsed);
        assert!(diff.contains_key(&ShortcutCommand::Clear));
        assert!(diff.contains_key(&ShortcutCommand::Find));
        assert!(!diff.contains_key(&ShortcutCommand::Copy));
    }

    #[test]
    fn validation_rejects_bare_keys_and_tab_digits() {
        assert!(chord_problem(&chord("KeyA", false, false, false, false)).is_some());
        assert!(chord_problem(&chord("Insert", false, false, true, false)).is_none());
        assert!(chord_problem(&chord("Digit1", false, true, false, false)).is_some());
        assert!(chord_problem(&chord("KeyA", true, false, true, false)).is_none());
    }

    #[test]
    fn labels_and_egui_matching_follow_bindings() {
        let mut bindings = defaults();
        let binding = ShortcutChord {
            ctrl: true,
            alt: false,
            shift: false,
            meta: false,
            code: "KeyL".into(),
        };
        assert_eq!(chord_label(&Some(binding.clone())), "Ctrl+L");
        bindings.insert(ShortcutCommand::Find, Some(binding));
        let modifiers = Modifiers {
            ctrl: true,
            ..Modifiers::NONE
        };
        assert_eq!(
            match_shortcut(&bindings, Key::L, modifiers),
            Some(ShortcutCommand::Find)
        );
    }
}

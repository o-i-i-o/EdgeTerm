//! Configurable keyboard shortcuts, ported from `src/shortcuts.ts`.

use std::collections::BTreeMap;

use gpui::Modifiers;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyChord {
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub alt: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub meta: bool,
    pub code: String,
}

impl KeyChord {
    pub fn new(code: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) -> Self {
        Self {
            ctrl,
            alt,
            shift,
            meta,
            code: code.to_string(),
        }
    }

    pub fn label(&self) -> String {
        #[cfg(target_os = "macos")]
        {
            let mut out = String::new();
            if self.ctrl {
                out.push('⌃');
            }
            if self.alt {
                out.push('⌥');
            }
            if self.shift {
                out.push('⇧');
            }
            if self.meta {
                out.push('⌘');
            }
            out.push_str(&key_label(&self.code));
            return out;
        }
        #[cfg(not(target_os = "macos"))]
        {
            let mut parts = Vec::new();
            if self.ctrl {
                parts.push("Ctrl".to_string());
            }
            if self.alt {
                parts.push("Alt".to_string());
            }
            if self.shift {
                parts.push("Shift".to_string());
            }
            if self.meta {
                parts.push("Super".to_string());
            }
            parts.push(key_label(&self.code));
            parts.join("+")
        }
    }

    pub fn matches(&self, code: &str, mods: &Modifiers) -> bool {
        self.ctrl == mods.control
            && self.alt == mods.alt
            && self.shift == mods.shift
            && self.meta == mods.platform
            && self.code == code
    }
}

pub fn key_label(code: &str) -> String {
    match code {
        "ArrowLeft" => "←".into(),
        "ArrowRight" => "→".into(),
        "ArrowUp" => "↑".into(),
        "ArrowDown" => "↓".into(),
        "BracketLeft" => "[".into(),
        "BracketRight" => "]".into(),
        "Backslash" => "\\".into(),
        "Semicolon" => ";".into(),
        "Quote" => "'".into(),
        "Comma" => ",".into(),
        "Period" => ".".into(),
        "Slash" => "/".into(),
        "Minus" => "-".into(),
        "Equal" => "=".into(),
        "Backquote" => "`".into(),
        "Space" => "Space".into(),
        "Enter" => "Enter".into(),
        "Tab" => "Tab".into(),
        "Backspace" => "Backspace".into(),
        "Delete" => "Del".into(),
        "Escape" => "Esc".into(),
        "Home" | "End" | "PageUp" | "PageDown" | "Insert" => code.into(),
        _ => {
            if let Some(letter) = code.strip_prefix("Key") {
                letter.to_string()
            } else if let Some(digit) = code.strip_prefix("Digit") {
                digit.to_string()
            } else if let Some(num) = code.strip_prefix('F') {
                if num.chars().all(|c| c.is_ascii_digit()) {
                    return code.into();
                }
                code.into()
            } else {
                code.into()
            }
        }
    }
}

/// Converts a GPUI keystroke key into the physical-key style code used by
/// the original shortcut table (`KeyN`, `BracketLeft`, `ArrowLeft`, …).
pub fn code_from_key(key: &str) -> Option<String> {
    if key.is_empty() {
        return None;
    }
    let lower = key.to_ascii_lowercase();
    if lower.len() == 1 {
        let ch = lower.chars().next().unwrap();
        if ch.is_ascii_alphabetic() {
            return Some(format!("Key{}", ch.to_ascii_uppercase()));
        }
        if ch.is_ascii_digit() {
            return Some(format!("Digit{ch}"));
        }
    }
    let mapped = match lower.as_str() {
        "[" | "{" => "BracketLeft",
        "]" | "}" => "BracketRight",
        "\\" | "|" => "Backslash",
        ";" | ":" => "Semicolon",
        "'" | "\"" => "Quote",
        "," | "<" => "Comma",
        "." | ">" => "Period",
        "/" | "?" => "Slash",
        "-" | "_" => "Minus",
        "=" | "+" => "Equal",
        "`" | "~" => "Backquote",
        "space" => "Space",
        "enter" | "return" => "Enter",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "delete" | "del" => "Delete",
        "escape" | "esc" => "Escape",
        "left" | "arrowleft" => "ArrowLeft",
        "right" | "arrowright" => "ArrowRight",
        "up" | "arrowup" => "ArrowUp",
        "down" | "arrowdown" => "ArrowDown",
        "home" => "Home",
        "end" => "End",
        "pageup" | "page_up" => "PageUp",
        "pagedown" | "page_down" => "PageDown",
        "insert" | "ins" => "Insert",
        "f1" => "F1",
        "f2" => "F2",
        "f3" => "F3",
        "f4" => "F4",
        "f5" => "F5",
        "f6" => "F6",
        "f7" => "F7",
        "f8" => "F8",
        "f9" => "F9",
        "f10" => "F10",
        "f11" => "F11",
        "f12" => "F12",
        "f13" => "F13",
        "f14" => "F14",
        "f15" => "F15",
        "f16" => "F16",
        "f17" => "F17",
        "f18" => "F18",
        "f19" => "F19",
        "f20" => "F20",
        _ => return None,
    };
    Some(mapped.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppShortcut {
    NewSession,
    CloseSession,
    Find,
    FindNext,
    Clear,
    RevealCwd,
    PrevTab,
    NextTab,
    SplitRight,
    SplitDown,
    PrevPane,
    NextPane,
    Copy,
    Paste,
    SelectAll,
    PanelSessions,
    PanelFiler,
    PanelSender,
    Tab(usize),
}

pub struct ShortcutCommand {
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub action: AppShortcut,
}

pub const COMMANDS: &[ShortcutCommand] = &[
    ShortcutCommand {
        id: "newSession",
        label: "New Session",
        hint: "Open the new-session dialog",
        action: AppShortcut::NewSession,
    },
    ShortcutCommand {
        id: "closeSession",
        label: "Close Session",
        hint: "Close the current tab",
        action: AppShortcut::CloseSession,
    },
    ShortcutCommand {
        id: "prevTab",
        label: "Previous Session",
        hint: "Select the tab on the left",
        action: AppShortcut::PrevTab,
    },
    ShortcutCommand {
        id: "nextTab",
        label: "Next Session",
        hint: "Select the tab on the right",
        action: AppShortcut::NextTab,
    },
    ShortcutCommand {
        id: "splitRight",
        label: "Split Right",
        hint: "Open the current session's profile again in a pane to the right",
        action: AppShortcut::SplitRight,
    },
    ShortcutCommand {
        id: "splitDown",
        label: "Split Down",
        hint: "Open the current session's profile again in a pane below",
        action: AppShortcut::SplitDown,
    },
    ShortcutCommand {
        id: "prevPane",
        label: "Previous Pane",
        hint: "Focus the pane before this one",
        action: AppShortcut::PrevPane,
    },
    ShortcutCommand {
        id: "nextPane",
        label: "Next Pane",
        hint: "Focus the pane after this one",
        action: AppShortcut::NextPane,
    },
    ShortcutCommand {
        id: "copy",
        label: "Copy",
        hint: "Copy the terminal selection",
        action: AppShortcut::Copy,
    },
    ShortcutCommand {
        id: "paste",
        label: "Paste",
        hint: "Paste the clipboard into the terminal",
        action: AppShortcut::Paste,
    },
    ShortcutCommand {
        id: "selectAll",
        label: "Select All",
        hint: "Select the whole terminal buffer",
        action: AppShortcut::SelectAll,
    },
    ShortcutCommand {
        id: "find",
        label: "Find",
        hint: "Search the terminal buffer",
        action: AppShortcut::Find,
    },
    ShortcutCommand {
        id: "findNext",
        label: "Find Next",
        hint: "Jump to the next match",
        action: AppShortcut::FindNext,
    },
    ShortcutCommand {
        id: "clear",
        label: "Clear Buffer",
        hint: "Clear the screen and scrollback",
        action: AppShortcut::Clear,
    },
    ShortcutCommand {
        id: "revealCwd",
        label: "Reveal Working Directory",
        hint: "Point the Filer at the shell's directory",
        action: AppShortcut::RevealCwd,
    },
    ShortcutCommand {
        id: "panelSessions",
        label: "Toggle Session Panel",
        hint: "Show or hide the left panel",
        action: AppShortcut::PanelSessions,
    },
    ShortcutCommand {
        id: "panelFiler",
        label: "Toggle Filer Panel",
        hint: "Show or hide the right panel",
        action: AppShortcut::PanelFiler,
    },
    ShortcutCommand {
        id: "panelSender",
        label: "Toggle Sender Panel",
        hint: "Show or hide the bottom panel",
        action: AppShortcut::PanelSender,
    },
];

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ShortcutTable {
    #[serde(flatten)]
    pub bindings: BTreeMap<String, Option<KeyChord>>,
}

impl ShortcutTable {
    pub fn defaults() -> Self {
        let mut b = BTreeMap::new();
        #[cfg(target_os = "macos")]
        {
            b.insert("newSession".into(), Some(KeyChord::new("KeyN", false, false, false, true)));
            b.insert("closeSession".into(), Some(KeyChord::new("KeyW", false, false, false, true)));
            b.insert("find".into(), Some(KeyChord::new("KeyF", false, false, false, true)));
            b.insert("findNext".into(), Some(KeyChord::new("KeyG", false, false, false, true)));
            b.insert("clear".into(), Some(KeyChord::new("KeyK", false, false, false, true)));
            b.insert("revealCwd".into(), Some(KeyChord::new("KeyJ", false, false, false, true)));
            b.insert("prevTab".into(), Some(KeyChord::new("BracketLeft", false, false, false, true)));
            b.insert("nextTab".into(), Some(KeyChord::new("BracketRight", false, false, false, true)));
            b.insert("splitRight".into(), Some(KeyChord::new("Backslash", false, false, false, true)));
            b.insert("splitDown".into(), Some(KeyChord::new("Backslash", false, false, true, true)));
            b.insert("prevPane".into(), Some(KeyChord::new("BracketLeft", false, true, false, true)));
            b.insert("nextPane".into(), Some(KeyChord::new("BracketRight", false, true, false, true)));
            b.insert("copy".into(), Some(KeyChord::new("KeyC", false, false, false, true)));
            b.insert("paste".into(), Some(KeyChord::new("KeyV", false, false, false, true)));
            b.insert("selectAll".into(), Some(KeyChord::new("KeyA", false, false, false, true)));
            b.insert("panelSessions".into(), Some(KeyChord::new("ArrowLeft", false, true, false, true)));
            b.insert("panelFiler".into(), Some(KeyChord::new("ArrowRight", false, true, false, true)));
            b.insert("panelSender".into(), Some(KeyChord::new("ArrowDown", false, true, false, true)));
        }
        #[cfg(not(target_os = "macos"))]
        {
            b.insert("newSession".into(), Some(KeyChord::new("KeyN", false, true, false, false)));
            b.insert("closeSession".into(), Some(KeyChord::new("KeyW", true, false, true, false)));
            b.insert("find".into(), Some(KeyChord::new("KeyF", true, false, true, false)));
            b.insert("findNext".into(), Some(KeyChord::new("KeyG", true, false, true, false)));
            b.insert("clear".into(), Some(KeyChord::new("KeyK", false, true, false, false)));
            b.insert("revealCwd".into(), Some(KeyChord::new("KeyJ", true, false, true, false)));
            b.insert("prevTab".into(), Some(KeyChord::new("BracketLeft", false, true, false, false)));
            b.insert("nextTab".into(), Some(KeyChord::new("BracketRight", false, true, false, false)));
            b.insert("splitRight".into(), Some(KeyChord::new("Backslash", true, false, true, false)));
            b.insert("splitDown".into(), Some(KeyChord::new("Backslash", true, true, false, false)));
            b.insert("prevPane".into(), Some(KeyChord::new("BracketLeft", true, true, false, false)));
            b.insert("nextPane".into(), Some(KeyChord::new("BracketRight", true, true, false, false)));
            b.insert("copy".into(), Some(KeyChord::new("KeyC", true, false, true, false)));
            b.insert("paste".into(), Some(KeyChord::new("KeyV", true, false, true, false)));
            b.insert("selectAll".into(), Some(KeyChord::new("KeyA", true, false, true, false)));
            b.insert("panelSessions".into(), Some(KeyChord::new("ArrowLeft", true, true, false, false)));
            b.insert("panelFiler".into(), Some(KeyChord::new("ArrowRight", true, true, false, false)));
            b.insert("panelSender".into(), Some(KeyChord::new("ArrowDown", true, true, false, false)));
        }
        Self { bindings: b }
    }

    pub fn get(&self, id: &str) -> Option<&Option<KeyChord>> {
        self.bindings.get(id)
    }

    pub fn chord(&self, id: &str) -> Option<&KeyChord> {
        self.bindings.get(id).and_then(|c| c.as_ref())
    }

    pub fn label(&self, id: &str) -> String {
        self.chord(id).map(|c| c.label()).unwrap_or_default()
    }

    pub fn reset(&mut self) {
        *self = ShortcutTable::defaults();
    }

    /// Resolve an incoming key press to an app shortcut, or `None` when the
    /// key must go to the focused widget/terminal.
    pub fn match_shortcut(&self, key: &str, mods: &Modifiers) -> Option<AppShortcut> {
        let code = code_from_key(key)?;
        // Tab digits: Alt+1..9 (Cmd+1..9 on macOS), fixed.
        let digit = code.strip_prefix("Digit").and_then(|d| d.parse::<usize>().ok());
        if let Some(n) = digit {
            if (1..=9).contains(&n) {
                #[cfg(target_os = "macos")]
                let digit_mods = mods.platform && !mods.control && !mods.alt && !mods.shift;
                #[cfg(not(target_os = "macos"))]
                let digit_mods = mods.alt && !mods.control && !mods.platform && !mods.shift;
                if digit_mods {
                    return Some(AppShortcut::Tab(n));
                }
            }
        }
        for cmd in COMMANDS {
            if let Some(chord) = self.chord(cmd.id) {
                if chord.matches(&code, mods) {
                    return Some(cmd.action);
                }
            }
        }
        None
    }
}

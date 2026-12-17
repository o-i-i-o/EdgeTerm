//! Host-controlled paste gating shared by every paste entry point.

use egui_xterm_core::Terminal;

/// Decision returned by a host paste gate for clipboard text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasteAction {
    /// Paste this text into the terminal (respecting bracketed paste mode).
    Paste(String),
    /// Withhold the text and queue it for the host application to retrieve via
    /// [`crate::TerminalRuntime::take_blocked_pastes`].
    Block,
}

type PasteGateFn = Box<dyn FnMut(&str) -> PasteAction + Send>;

/// Per-runtime paste gate and queue of withheld clipboard text.
#[derive(Default)]
pub(crate) struct PasteGate {
    callback: Option<PasteGateFn>,
    blocked: Vec<String>,
}

impl PasteGate {
    pub(crate) fn set_callback(&mut self, callback: Option<PasteGateFn>) {
        self.callback = callback;
    }

    pub(crate) fn take_blocked(&mut self) -> Vec<String> {
        std::mem::take(&mut self.blocked)
    }

    /// Applies the installed gate and formats accepted text into `out_bytes`.
    ///
    /// Returns `true` when bytes were emitted for the backend.
    pub(crate) fn apply(
        &mut self,
        text: &str,
        terminal: &Terminal,
        out_bytes: &mut Vec<u8>,
    ) -> bool {
        let accepted = match &mut self.callback {
            Some(callback) => match callback(text) {
                PasteAction::Paste(text) => Some(text),
                PasteAction::Block => {
                    self.blocked.push(text.to_owned());
                    None
                }
            },
            None => Some(text.to_owned()),
        };
        match accepted {
            Some(text) if !text.is_empty() => {
                terminal.format_paste_into(&text, out_bytes);
                true
            }
            _ => false,
        }
    }
}

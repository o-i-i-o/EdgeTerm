//! Paste confirmation rules shared by every terminal paste entry point.
//!
//! Mirrors `src/terminalPaste.ts` and `TerminalController.paste` in `src/terminal.ts`.

/// How many characters a single-line paste may hold before it is confirmed.
pub const PASTE_WARNING_CHARS: usize = 2048;

fn strip_single_trailing_break(text: &str) -> &str {
    if let Some(stripped) = text.strip_suffix("\r\n") {
        stripped
    } else if let Some(stripped) = text.strip_suffix('\n') {
        stripped
    } else if let Some(stripped) = text.strip_suffix('\r') {
        stripped
    } else {
        text
    }
}

fn split_lines(body: &str) -> Vec<&str> {
    let bytes = body.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\r' {
            lines.push(&body[start..index]);
            index += if bytes.get(index + 1) == Some(&b'\n') {
                2
            } else {
                1
            };
            start = index;
        } else if bytes[index] == b'\n' {
            lines.push(&body[start..index]);
            index += 1;
            start = index;
        } else {
            index += 1;
        }
    }
    lines.push(&body[start..]);
    lines
}

/// The number of lines a paste would submit, ignoring one trailing line break.
pub fn paste_line_count(text: &str) -> usize {
    let body = strip_single_trailing_break(text);
    if body.is_empty() {
        0
    } else {
        split_lines(body).len()
    }
}

/// The paste split into the lines it would submit, for the dialog preview.
pub fn paste_lines(text: &str) -> Vec<&str> {
    let body = strip_single_trailing_break(text);
    if body.is_empty() {
        Vec::new()
    } else {
        split_lines(body)
    }
}

/// Whether the paste contains terminal controls beyond ordinary whitespace.
pub fn has_unsafe_paste_controls(text: &str) -> bool {
    text.chars().any(|character| {
        let code = character as u32;
        if matches!(character, '\t' | '\n' | '\r') {
            return false;
        }
        code < 0x20 || (0x7f..=0x9f).contains(&code)
    })
}

/// Removes terminal/line-editor controls while preserving tabs and line breaks.
pub fn strip_unsafe_paste_controls(text: &str) -> String {
    text.chars()
        .filter(|character| {
            let code = *character as u32;
            matches!(character, '\t' | '\n' | '\r')
                || (code >= 0x20 && code != 0x7f && !(0x80..=0x9f).contains(&code))
        })
        .collect()
}

/// Whether a paste is worth confirming when the warning preference is enabled.
pub fn needs_paste_warning(text: &str) -> bool {
    has_unsafe_paste_controls(text)
        || paste_line_count(text) > 1
        || text.chars().count() > PASTE_WARNING_CHARS
}

/// The outcome of planning a paste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PastePlan {
    /// Paste this text directly into the terminal.
    Paste(String),
    /// Ask the user to confirm before pasting.
    Confirm,
}

/// Decides whether `text` needs confirmation before being pasted.
///
/// Dangerous control sequences always require confirmation when a confirmer is available;
/// ordinary multi-line or long pastes only do so when `paste_warning` is enabled. Without a
/// confirmer, dangerous controls are stripped instead.
pub fn plan_paste(text: &str, paste_warning: bool, has_confirmer: bool) -> PastePlan {
    if has_unsafe_paste_controls(text) {
        if has_confirmer {
            return PastePlan::Confirm;
        }
        return PastePlan::Paste(strip_unsafe_paste_controls(text));
    }
    if paste_warning && has_confirmer && needs_paste_warning(text) {
        return PastePlan::Confirm;
    }
    PastePlan::Paste(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_submitted_lines() {
        assert_eq!(paste_line_count("uptime"), 1);
        assert_eq!(paste_line_count("uptime\n"), 1);
        assert_eq!(paste_line_count("uptime\r\n"), 1);
        assert_eq!(paste_line_count("uptime\r"), 1);
        assert_eq!(paste_line_count("cd /etc\nrm -rf nginx\n"), 2);
        assert_eq!(paste_line_count("a\rb\rc"), 3);
        assert_eq!(paste_line_count(""), 0);
        assert_eq!(paste_line_count("\n"), 0);
    }

    #[test]
    fn splits_lines_for_preview() {
        assert_eq!(paste_lines("cd /etc\nls\n"), vec!["cd /etc", "ls"]);
        assert!(paste_lines("").is_empty());
        assert_eq!(paste_lines("a\r\nb\rc\nd"), vec!["a", "b", "c", "d"]);
    }

    #[test]
    fn only_multiline_or_long_pastes_need_a_warning() {
        assert!(!needs_paste_warning("systemctl restart nginx"));
        assert!(!needs_paste_warning("systemctl restart nginx\n"));
        assert!(!needs_paste_warning("systemctl restart nginx\r\n"));
        assert!(needs_paste_warning("cd /srv\nrm -rf old\n"));
        assert!(needs_paste_warning("uptime\n\n"));
        assert!(!needs_paste_warning(&"x".repeat(2048)));
        assert!(needs_paste_warning(&"x".repeat(2049)));
    }

    #[test]
    fn detects_and_strips_unsafe_controls() {
        assert!(!has_unsafe_paste_controls("safe\ttext\n"));
        assert!(has_unsafe_paste_controls("\x1b[201~uptime\r"));
        assert!(has_unsafe_paste_controls("\x1b[200~"));
        assert!(has_unsafe_paste_controls("\x00"));
        assert!(needs_paste_warning("\x1b[201~uptime\r"));
        assert_eq!(
            strip_unsafe_paste_controls("ok\x1b[201~\x00!\t\r\n"),
            "ok[201~!\t\r\n"
        );
    }

    #[test]
    fn dangerous_controls_require_confirmation_even_with_warning_disabled() {
        assert_eq!(
            plan_paste("ok\r", false, true),
            PastePlan::Paste("ok\r".into())
        );
        assert_eq!(plan_paste("ok\x1b!", false, true), PastePlan::Confirm);
        assert_eq!(
            plan_paste("ok\x1b!", false, false),
            PastePlan::Paste("ok!".into())
        );
        assert_eq!(plan_paste("a\nb\n", true, true), PastePlan::Confirm);
        assert_eq!(
            plan_paste("a\nb\n", false, true),
            PastePlan::Paste("a\nb\n".into())
        );
    }
}

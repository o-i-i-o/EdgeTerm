//! Semantic coloring for terminal output that did not set its own ANSI
//! colors.
//!
//! Ported in spirit from the Tauri build's `semanticColors.ts`: unstyled
//! cells are painted in place through the core's decoration hook, so the
//! colors scroll with the text and are restored exactly when a program
//! rewrites a cell.

use egui_xterm_core::{CellDecoration, Terminal};

#[derive(Debug, Clone, Copy)]
struct Ink {
    fg: [u8; 3],
    underline: bool,
}

impl Ink {
    const fn new(fg: [u8; 3]) -> Self {
        Self {
            fg,
            underline: false,
        }
    }
    const fn link(fg: [u8; 3]) -> Self {
        Self {
            fg,
            underline: true,
        }
    }
}

struct Palette {
    red: [u8; 3],
    orange: [u8; 3],
    amber: [u8; 3],
    yellow: [u8; 3],
    gold: [u8; 3],
    green: [u8; 3],
    mint: [u8; 3],
    cyan: [u8; 3],
    sky: [u8; 3],
    blue: [u8; 3],
    purple: [u8; 3],
    pink: [u8; 3],
    coral: [u8; 3],
}

fn rgb(hex: u32) -> [u8; 3] {
    [
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
    ]
}

fn palette(light: bool) -> Palette {
    if light {
        Palette {
            red: rgb(0xd32f2f),
            orange: rgb(0xb85208),
            amber: rgb(0x9a6600),
            yellow: rgb(0x8a7000),
            gold: rgb(0x9a6b00),
            green: rgb(0x22804e),
            mint: rgb(0x0b7f70),
            cyan: rgb(0x0a7ea4),
            sky: rgb(0x1a6fd0),
            blue: rgb(0x1e5bb8),
            purple: rgb(0x7e3fbf),
            pink: rgb(0xc2185b),
            coral: rgb(0xc93d0a),
        }
    } else {
        Palette {
            red: rgb(0xff5c57),
            orange: rgb(0xfd971f),
            amber: rgb(0xffb454),
            yellow: rgb(0xe6db74),
            gold: rgb(0xffd866),
            green: rgb(0x3fd463),
            mint: rgb(0x5fd7c0),
            cyan: rgb(0x66d9ef),
            sky: rgb(0x7fb4ff),
            blue: rgb(0x6796e6),
            purple: rgb(0xae81ff),
            pink: rgb(0xf78fb3),
            coral: rgb(0xff7f50),
        }
    }
}

/// Paints semantic colors onto unstyled cells of the visible viewport.
pub fn apply_to_terminal(terminal: &mut Terminal, light: bool) {
    let pal = palette(light);
    let (rows, plan): (usize, Vec<Vec<CellDecoration>>) = {
        let snapshot = terminal.active_snapshot();
        let rows = usize::from(snapshot.rows);
        let cols = usize::from(snapshot.cols);
        if snapshot.is_alt_screen {
            (rows, Vec::new())
        } else {
            let plan = snapshot
                .visible_rows
                .iter()
                .take(rows)
                .map(|row| {
                    let cells: Vec<char> = row
                        .cells()
                        .iter()
                        .take(cols)
                        .map(|cell| {
                            if cell.is_wide_spacer()
                                || cell.is_wrap_spacer()
                                || cell.is_sized_spacer()
                            {
                                ' '
                            } else {
                                cell.codepoint
                            }
                        })
                        .collect();
                    decorate_line(&cells, &pal)
                })
                .collect();
            (rows, plan)
        }
    };
    for row in 0..rows {
        let decorations = plan.get(row).map_or(&[][..], Vec::as_slice);
        terminal.set_visible_row_decorations(u16::try_from(row).unwrap_or(u16::MAX), decorations);
    }
}

/// Computes the semantic color spans of one terminal row. `cells` is indexed
/// by terminal column.
fn decorate_line(cells: &[char], pal: &Palette) -> Vec<CellDecoration> {
    let mut out = Vec::new();
    let len = cells.len();
    let mut push = |start: usize, end: usize, ink: Ink| {
        if start < end && start < len {
            let end = end.min(len);
            if end > start {
                out.push(CellDecoration {
                    start_col: u16::try_from(start).unwrap_or(u16::MAX),
                    end_col: u16::try_from(end).unwrap_or(u16::MAX),
                    fg: Some(ink.fg),
                    bg: None,
                    underline: ink.underline,
                });
            }
        }
    };
    let mut i = 0usize;
    while i < len {
        let ch = cells[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch == '"' || ch == '\'' {
            let start = i;
            let quote = ch;
            i += 1;
            let mut escaped = false;
            while i < len {
                let c = cells[i];
                if escaped {
                    escaped = false;
                    i += 1;
                    continue;
                }
                if c == '\\' {
                    escaped = true;
                    i += 1;
                    continue;
                }
                i += 1;
                if c == quote {
                    break;
                }
            }
            push(start, i, Ink::new(pal.gold));
            continue;
        }
        if starts_with(cells, i, "https://")
            || starts_with(cells, i, "http://")
            || starts_with(cells, i, "ftp://")
            || starts_with(cells, i, "www.")
        {
            let start = i;
            while i < len
                && !cells[i].is_whitespace()
                && !matches!(cells[i], '"' | '\'' | ')' | ']' | '>' | ',')
            {
                i += 1;
            }
            push(start, i, Ink::link(pal.sky));
            continue;
        }
        let start = i;
        while i < len
            && !cells[i].is_whitespace()
            && !matches!(
                cells[i],
                '"' | '\'' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>'
            )
        {
            i += 1;
        }
        if i == start {
            i += 1;
            continue;
        }
        let token: String = cells[start..i].iter().collect();
        classify_token(&token, start, pal, &mut push);
    }
    out
}

fn classify_token(
    token: &str,
    start: usize,
    pal: &Palette,
    push: &mut impl FnMut(usize, usize, Ink),
) {
    let trimmed_start = token.len()
        - token
            .trim_start_matches([',', ';', ':', '!', '?', '.'])
            .len();
    let trimmed = token
        .trim_start_matches([',', ';', ':', '!', '?', '.'])
        .trim_end_matches([',', ';', ':', '!', '?']);
    if trimmed.is_empty() {
        return;
    }
    let base = start + trimmed_start;
    let lower = trimmed.to_ascii_lowercase();
    let whole = |push: &mut dyn FnMut(usize, usize, Ink), fg: [u8; 3]| {
        push(base, base + trimmed.chars().count(), Ink::new(fg));
    };
    match lower.as_str() {
        "error" | "err" | "fatal" | "panic" | "failed" | "fail" | "✗" | "✘" => {
            whole(push, pal.red);
            return;
        }
        "warn" | "warning" | "⚠" => {
            whole(push, pal.amber);
            return;
        }
        "ok" | "success" | "done" | "✓" | "✔" => {
            whole(push, pal.green);
            return;
        }
        "info" | "note" | "debug" => {
            whole(push, pal.sky);
            return;
        }
        "true" | "false" | "null" | "none" | "nil" => {
            whole(push, pal.purple);
            return;
        }
        _ => {}
    }
    let chars: Vec<char> = trimmed.chars().collect();
    // POSIX permission bits like `-rwxr-xr-x`.
    if chars.len() == 10
        && matches!(chars[0], '-' | 'd' | 'l')
        && chars[1..]
            .iter()
            .all(|c| matches!(c, 'r' | 'w' | 'x' | 's' | 'S' | 't' | 'T' | '-'))
    {
        let fg = if chars[0] == '-' { pal.red } else { pal.blue };
        whole(push, fg);
        return;
    }
    // Command-line options.
    if trimmed.starts_with('-')
        && trimmed.len() > 1
        && !trimmed[1..].chars().any(|c| c.is_whitespace())
    {
        whole(push, pal.orange);
        return;
    }
    // key=value pairs and environment variables.
    if let Some((key, value)) = trimmed.split_once('=')
        && !key.is_empty()
        && !key.contains('/')
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        let key_len = key.chars().count();
        push(base, base + key_len, Ink::new(pal.coral));
        if !value.is_empty() {
            classify_value(value, base + key_len + 1, pal, push);
        }
        return;
    }
    classify_value(trimmed, base, pal, push);
}

fn classify_value(
    value: &str,
    base: usize,
    pal: &Palette,
    push: &mut impl FnMut(usize, usize, Ink),
) {
    let chars: Vec<char> = value.chars().collect();
    let len = chars.len();
    let whole = |push: &mut dyn FnMut(usize, usize, Ink), fg: [u8; 3]| {
        push(base, base + len, Ink::new(fg));
    };
    // Email addresses.
    if let Some(at) = value.find('@')
        && at > 0
        && value[at + 1..].contains('.')
        && !value.contains('/')
    {
        whole(push, pal.cyan);
        return;
    }
    // IPv4 addresses.
    if is_ipv4(value) {
        whole(push, pal.mint);
        return;
    }
    // Timestamps.
    if value.contains(':')
        && value.chars().any(|c| c.is_ascii_digit())
        && value
            .chars()
            .all(|c| c.is_ascii_digit() || c == ':' || c == '.' || c == '-')
    {
        whole(push, pal.green);
        return;
    }
    // Numbers, percentages and sizes with units.
    if chars[0].is_ascii_digit() || (chars[0] == '-' && len > 1 && chars[1].is_ascii_digit()) {
        let is_unit = chars.last().is_some_and(|c| c.is_alphabetic() || *c == '%');
        let all_number = chars
            .iter()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '+' | '-' | '_' | 'e' | 'E'));
        if all_number && !is_unit {
            whole(push, pal.purple);
            return;
        }
        if chars.iter().any(|c| c.is_ascii_digit()) && value.len() <= 24 {
            whole(push, pal.amber);
            return;
        }
    }
    // UUIDs and git-style hashes.
    if len >= 7
        && len <= 40
        && chars.iter().all(|c| c.is_ascii_hexdigit() || *c == '-')
        && (len >= 32 || chars.iter().filter(|c| c.is_ascii_hexdigit()).count() == len)
        && (len == 7 || len == 8 || len == 40 || value.contains('-'))
    {
        whole(push, pal.pink);
        return;
    }
    // Paths and filenames.
    let looks_like_path = value.starts_with("~/")
        || value.starts_with("./")
        || value.starts_with("../")
        || value.starts_with('/')
        || (value.len() >= 3
            && value.as_bytes()[1] == b':'
            && matches!(value.as_bytes()[2], b'\\' | b'/'))
        || value.contains('/')
        || looks_like_filename(value);
    if looks_like_path {
        whole(push, pal.yellow);
    }
}

fn looks_like_filename(value: &str) -> bool {
    let Some((stem, ext)) = value.rsplit_once('.') else {
        return false;
    };
    !stem.is_empty()
        && !ext.is_empty()
        && ext.len() <= 8
        && ext.chars().all(|c| c.is_ascii_alphanumeric())
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '~' | '+' | '@'))
}

fn is_ipv4(value: &str) -> bool {
    let parts: Vec<&str> = value.split('.').collect();
    if parts.len() != 4 {
        return false;
    }
    parts.iter().all(|part| {
        !part.is_empty()
            && part.len() <= 3
            && part.chars().all(|c| c.is_ascii_digit())
            && part.parse::<u16>().is_ok_and(|n| n <= 255)
    })
}

fn starts_with(cells: &[char], at: usize, prefix: &str) -> bool {
    prefix
        .chars()
        .enumerate()
        .all(|(offset, expected)| cells.get(at + offset) == Some(&expected))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranges(cells: &[char], light: bool) -> Vec<(u16, u16, [u8; 3], bool)> {
        let pal = palette(light);
        decorate_line(cells, &pal)
            .into_iter()
            .map(|d| {
                (
                    d.start_col,
                    d.end_col,
                    d.fg.unwrap_or_default(),
                    d.underline,
                )
            })
            .collect()
    }

    #[test]
    fn highlights_urls_strings_options_and_numbers() {
        let text = "error see https://example.com/a --verbose \"x y\" 42 10ms";
        let line: Vec<char> = text.chars().collect();
        let spans = ranges(&line, false);
        let pal = palette(false);
        let span_at = |needle: &str| {
            let start = text.find(needle).unwrap();
            let end = start + needle.len();
            spans
                .iter()
                .find(|(s, e, _, _)| usize::from(*s) == start && usize::from(*e) == end)
                .copied()
        };
        assert_eq!(span_at("error"), Some((0, 5, pal.red, false)));
        let url_start = text.find("https://example.com/a").unwrap() as u16;
        let url_end = url_start + "https://example.com/a".len() as u16;
        let url = spans
            .iter()
            .find(|(s, e, _, _)| *s == url_start && *e == url_end)
            .map(|(_, _, fg, underline)| (*fg, *underline));
        assert_eq!(url, Some((pal.sky, true)));
        assert_eq!(
            span_at("--verbose").map(|(_, _, fg, _)| fg),
            Some(pal.orange)
        );
        assert_eq!(span_at("\"x y\"").map(|(_, _, fg, _)| fg), Some(pal.gold));
        assert_eq!(span_at("42").map(|(_, _, fg, _)| fg), Some(pal.purple));
        assert_eq!(span_at("10ms").map(|(_, _, fg, _)| fg), Some(pal.amber));
    }

    #[test]
    fn highlights_key_values_paths_and_ips() {
        let line: Vec<char> = "HOME=/tmp/a.log host=10.0.0.1".chars().collect();
        let spans = ranges(&line, true);
        let pal = palette(true);
        assert!(spans.contains(&(0, 4, pal.coral, false)));
        assert!(spans.contains(&(5, 15, pal.yellow, false)));
        assert!(spans.contains(&(21, 29, pal.mint, false)));
    }
}

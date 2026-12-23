//! Terminal screen state backed by `vt100` and the theme palettes.

use encoding_rs::Encoding;
use vt100::Callbacks;

use crate::semantic;
use crate::theme::Theme;

#[derive(Clone)]
pub struct Run {
    pub text: String,
    pub fg: u32,
    pub bg: u32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

/// A working directory the shell announced with an OSC sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportedCwd {
    /// Host part of an OSC 7 URL; empty when the sequence carried none.
    pub host: String,
    pub path: String,
}

/// FinalTerm/iTerm shell integration marker (OSC 133).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Osc133Marker {
    PromptStart,
    CommandStart,
    CommandExecuted,
    CommandFinished,
}

/// Callbacks that capture the OSC sequences the screen model ignores.
#[derive(Default)]
pub struct TermCallbacks {
    pub reported_cwd: Option<ReportedCwd>,
    pub markers: Vec<Osc133Marker>,
    pub title: Option<String>,
}

impl Callbacks for TermCallbacks {
    fn set_window_title(&mut self, _screen: &mut vt100::Screen, title: &[u8]) {
        self.title = Some(String::from_utf8_lossy(title).into_owned());
    }

    fn unhandled_osc(&mut self, _screen: &mut vt100::Screen, params: &[&[u8]]) {
        let Some(code) = params.first() else {
            return;
        };
        let payload = params[1..]
            .iter()
            .map(|part| String::from_utf8_lossy(part))
            .collect::<Vec<_>>()
            .join(";");
        match *code {
            b"7" => {
                if let Some(cwd) = parse_osc7(&payload) {
                    self.reported_cwd = Some(cwd);
                }
            }
            b"1337" => {
                if let Some(cwd) = parse_osc1337(&payload) {
                    self.reported_cwd = Some(cwd);
                }
            }
            b"9" => {
                if let Some(cwd) = parse_osc9(&payload) {
                    self.reported_cwd = Some(cwd);
                }
            }
            b"133" => {
                if let Some(marker) = parse_osc133(&payload) {
                    self.markers.push(marker);
                }
            }
            _ => {}
        }
    }
}

/// OSC 7 payload `file://host/path` (Terminal.app, WezTerm, fish, …).
pub fn parse_osc7(data: &str) -> Option<ReportedCwd> {
    let rest = data.strip_prefix("file://")?;
    let slash = rest.find('/')?;
    let host = rest[..slash].to_string();
    let path = percent_decode(&rest[slash..]);
    Some(ReportedCwd { host, path })
}

/// OSC 1337 payload `CurrentDir=path` (iTerm2 shell integration).
pub fn parse_osc1337(data: &str) -> Option<ReportedCwd> {
    let path = data.strip_prefix("CurrentDir=")?;
    if path.is_empty() {
        None
    } else {
        Some(ReportedCwd {
            host: String::new(),
            path: path.to_string(),
        })
    }
}

/// OSC 9 payload `9;path` (ConEmu / Windows Terminal), quotes optional.
pub fn parse_osc9(data: &str) -> Option<ReportedCwd> {
    let rest = data.strip_prefix("9;")?;
    let path = if rest.len() >= 2 && rest.starts_with('"') && rest.ends_with('"') {
        &rest[1..rest.len() - 1]
    } else {
        rest
    };
    if path.is_empty() {
        None
    } else {
        Some(ReportedCwd {
            host: String::new(),
            path: path.to_string(),
        })
    }
}

/// OSC 133 payload: the marker letter followed by optional `;` fields.
pub fn parse_osc133(data: &str) -> Option<Osc133Marker> {
    match data.split(';').next()? {
        "A" => Some(Osc133Marker::PromptStart),
        "B" => Some(Osc133Marker::CommandStart),
        "C" => Some(Osc133Marker::CommandExecuted),
        "D" => Some(Osc133Marker::CommandFinished),
        _ => None,
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                out.push((high << 4) | low);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub struct TerminalView {
    pub parser: vt100::Parser<TermCallbacks>,
    pub cols: u16,
    pub rows: u16,
    scrollback: usize,
    encoding_label: Option<String>,
}

impl TerminalView {
    pub fn new(cols: u16, rows: u16, encoding: Option<&str>, scrollback: usize) -> Self {
        let cols = cols.max(2);
        let rows = rows.max(1);
        let scrollback = scrollback.min(200_000);
        Self {
            parser: vt100::Parser::new_with_callbacks(
                rows,
                cols,
                scrollback,
                TermCallbacks::default(),
            ),
            cols,
            rows,
            scrollback,
            encoding_label: encoding.map(|e| e.to_string()),
        }
    }

    /// The latest working-directory report, consuming it.
    pub fn take_cwd(&mut self) -> Option<ReportedCwd> {
        self.parser.callbacks_mut().reported_cwd.take()
    }

    /// OSC 133 markers seen since the last call.
    pub fn take_markers(&mut self) -> Vec<Osc133Marker> {
        std::mem::take(&mut self.parser.callbacks_mut().markers)
    }

    /// The latest window title reported by the program, consuming it.
    pub fn take_title(&mut self) -> Option<String> {
        self.parser.callbacks_mut().title.take()
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(2);
        let rows = rows.max(1);
        if cols == self.cols && rows == self.rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.parser.screen_mut().set_size(rows, cols);
    }

    pub fn process(&mut self, bytes: &[u8]) {
        match self.encoding_label.as_deref() {
            None | Some("") | Some("utf-8") | Some("utf8") => {
                self.parser.process(bytes);
            }
            Some(label) => {
                if let Some(encoding) = Encoding::for_label(label.as_bytes()) {
                    if encoding == encoding_rs::UTF_8 {
                        self.parser.process(bytes);
                    } else {
                        let (decoded, _, _) = encoding.decode(bytes);
                        self.parser.process(decoded.as_bytes());
                    }
                } else {
                    self.parser.process(bytes);
                }
            }
        }
    }

    pub fn screen(&self) -> &vt100::Screen {
        self.parser.screen()
    }

    pub fn scroll(&mut self, delta_lines: i32) {
        let current = self.parser.screen().scrollback() as i32;
        let next = (current + delta_lines).max(0) as usize;
        self.parser.screen_mut().set_scrollback(next);
    }

    pub fn scroll_to_bottom(&mut self) {
        self.parser.screen_mut().set_scrollback(0);
    }

    pub fn clear(&mut self) {
        // Reset by replacing the parser while keeping dimensions and encoding.
        self.parser = vt100::Parser::new_with_callbacks(
            self.rows,
            self.cols,
            self.scrollback,
            TermCallbacks::default(),
        );
    }

    /// The logical line under the cursor up to the cursor column, joining
    /// soft-wrapped rows, or `None` on the alternate screen.
    pub fn cursor_line_text(&self) -> Option<String> {
        let screen = self.parser.screen();
        if screen.alternate_screen() {
            return None;
        }
        let (cursor_row, cursor_col) = screen.cursor_position();
        // vt100 does not expose wrapped flags per row; take the cursor row
        // from column 0 up to the cursor.
        let mut text = String::new();
        for col in 0..=cursor_col.min(self.cols.saturating_sub(1)) {
            if let Some(cell) = screen.cell(cursor_row, col) {
                if cell.is_wide_continuation() {
                    continue;
                }
                let contents = cell.contents();
                if contents.is_empty() {
                    text.push(' ');
                } else {
                    text.push_str(contents);
                }
            }
        }
        Some(text)
    }

    /// Extracts text between two inclusive (row, col) positions on the visible
    /// screen, trimming trailing blanks and joining rows with newlines.
    pub fn selection_text(&self, selection: Option<((u16, u16), (u16, u16))>) -> String {
        let Some(((r1, c1), (r2, c2))) = selection else {
            return String::new();
        };
        let (start, end) = if (r1, c1) <= (r2, c2) {
            ((r1, c1), (r2, c2))
        } else {
            ((r2, c2), (r1, c1))
        };
        let screen = self.parser.screen();
        let mut lines = Vec::new();
        for row in start.0..=end.0.min(self.rows.saturating_sub(1)) {
            let from = if row == start.0 { start.1 } else { 0 };
            let to = if row == end.0 {
                end.1
            } else {
                self.cols.saturating_sub(1)
            };
            let mut line = String::new();
            for col in from..=to.min(self.cols.saturating_sub(1)) {
                if let Some(cell) = screen.cell(row, col) {
                    if cell.is_wide_continuation() {
                        continue;
                    }
                    let text = cell.contents();
                    if text.is_empty() {
                        line.push(' ');
                    } else {
                        line.push_str(text);
                    }
                }
            }
            while line.ends_with(' ') {
                line.pop();
            }
            lines.push(line);
        }
        lines.join("\n")
    }

    pub fn contents(&self) -> String {
        self.parser.screen().contents()
    }

    pub fn visible_text(&self) -> String {
        let screen = self.parser.screen();
        let mut out = String::new();
        for row in 0..self.rows {
            for col in 0..self.cols {
                if let Some(cell) = screen.cell(row, col) {
                    out.push_str(cell.contents());
                }
            }
            out.push('\n');
        }
        out
    }

    pub fn match_count(&self, query: &str) -> usize {
        if query.is_empty() {
            return 0;
        }
        let needle = query.to_lowercase();
        let hay = self.contents().to_lowercase();
        hay.match_indices(&needle).count()
    }

    /// Whether a cell belongs to a find highlight for `query`. This is
    /// computed from the row's plain text so it stays consistent with what
    /// the renderer draws.
    fn row_matches(&self, row: u16, query: &str) -> Vec<bool> {
        let screen = self.parser.screen();
        let needle = query.to_ascii_lowercase();
        let mut chars: Vec<char> = Vec::with_capacity(self.cols as usize);
        for col in 0..self.cols {
            let text = screen
                .cell(row, col)
                .map(|cell| cell.contents())
                .unwrap_or(" ");
            let mut it = text.chars();
            chars.push(it.next().unwrap_or(' ').to_ascii_lowercase());
        }
        let mut marks = vec![false; chars.len()];
        if needle.is_empty() {
            return marks;
        }
        let needle_chars: Vec<char> = needle.chars().collect();
        let n = needle_chars.len();
        if n <= chars.len() {
            for start in 0..=(chars.len() - n) {
                if chars[start..start + n] == needle_chars[..] {
                    for mark in &mut marks[start..start + n] {
                        *mark = true;
                    }
                }
            }
        }
        marks
    }

    pub fn render_rows(
        &self,
        theme: &Theme,
        cursor_visible: bool,
        find_query: &str,
        selection: Option<((u16, u16), (u16, u16))>,
    ) -> Vec<Vec<Run>> {
        let screen = self.parser.screen();
        let (cursor_row, cursor_col) = screen.cursor_position();
        let hide_cursor = screen.hide_cursor() || !cursor_visible;
        let sel = selection.map(|(a, b)| if a <= b { (a, b) } else { (b, a) });
        let mut rows = Vec::with_capacity(self.rows as usize);
        for row in 0..self.rows {
            let marks = if find_query.is_empty() {
                Vec::new()
            } else {
                self.row_matches(row, find_query)
            };
            // Semantic coloring reads the row's text, then maps byte ranges
            // back onto columns (wide glyphs and combining marks included).
            let mut row_text = String::new();
            let mut byte_to_col: Vec<usize> = Vec::new();
            for col in 0..self.cols {
                let Some(cell) = screen.cell(row, col) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let contents = cell.contents();
                if contents.is_empty() {
                    row_text.push(' ');
                    byte_to_col.push(col as usize);
                } else {
                    for ch in contents.chars() {
                        row_text.push(ch);
                        for _ in 0..ch.len_utf8() {
                            byte_to_col.push(col as usize);
                        }
                    }
                }
            }
            byte_to_col.push(self.cols as usize);
            let trimmed_len = row_text.trim_end().len();
            row_text.truncate(trimmed_len);
            let mut fg_sem: Vec<Option<(u32, bool)>> = vec![None; self.cols as usize];
            let mut bg_sem: Vec<Option<u32>> = vec![None; self.cols as usize];
            let mut band_color: Option<u32> = None;
            if !row_text.is_empty() {
                let semantic_text = if row == cursor_row {
                    match semantic::shell_prompt_end(&row_text) {
                        Some(end) => &row_text[..end],
                        None => "",
                    }
                } else {
                    row_text.as_str()
                };
                if !semantic_text.is_empty() {
                    let line = semantic::semantic_line(semantic_text, theme.term_bg, theme.mode);
                    band_color = line.band;
                    for range in &line.ranges {
                        let start = byte_to_col
                            .get(range.start)
                            .copied()
                            .unwrap_or(0)
                            .min(self.cols as usize);
                        let end = byte_to_col
                            .get(range.end)
                            .copied()
                            .unwrap_or(self.cols as usize)
                            .min(self.cols as usize);
                        for slot in start..end {
                            if let Some(background) = range.background {
                                bg_sem[slot] = Some(background);
                            }
                            fg_sem[slot] = Some((range.color, range.underline));
                        }
                    }
                }
            }

            let mut runs: Vec<Run> = Vec::new();
            for col in 0..self.cols {
                let Some(cell) = screen.cell(row, col) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let mut text = cell.contents().to_string();
                if text.is_empty() {
                    text.push(' ');
                }
                let semantic_paintable = cell.fgcolor() == vt100::Color::Default
                    && cell.bgcolor() == vt100::Color::Default
                    && !cell.inverse()
                    && !cell.underline();
                let mut fg = resolve_color(cell.fgcolor(), theme, true);
                let mut bg = resolve_color(cell.bgcolor(), theme, false);
                let bold = cell.bold();
                let italic = cell.italic();
                let mut underline = cell.underline();
                if cell.inverse() {
                    std::mem::swap(&mut fg, &mut bg);
                }
                let marked = col < marks.len() as u16 && marks[col as usize];
                if marked {
                    bg = theme.term_selection;
                    fg = theme.term_fg;
                }
                let mut in_selection = false;
                if let Some(((sr, sc), (er, ec))) = sel {
                    in_selection = (row, col) >= (sr, sc) && (row, col) <= (er, ec);
                    if in_selection {
                        bg = theme.term_selection;
                    }
                }
                let is_cursor = !hide_cursor && row == cursor_row && col == cursor_col;
                if is_cursor {
                    bg = theme.term_cursor;
                    fg = theme.term_bg;
                }
                if semantic_paintable && !marked && !in_selection && !is_cursor {
                    let slot = col as usize;
                    if let Some(band) = band_color {
                        bg = band;
                    }
                    if let Some(background) = bg_sem.get(slot).and_then(|value| *value) {
                        bg = background;
                    }
                    if let Some((color, extra_underline)) =
                        fg_sem.get(slot).and_then(|value| *value)
                    {
                        fg = color;
                        if extra_underline {
                            underline = true;
                        }
                    }
                }
                let style = {
                    let last = runs.last_mut();
                    if let Some(last) = last {
                        if last.fg == fg
                            && last.bg == bg
                            && last.bold == bold
                            && last.italic == italic
                            && last.underline == underline
                        {
                            last.text.push_str(&text);
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if !style {
                    runs.push(Run {
                        text,
                        fg,
                        bg,
                        bold,
                        italic,
                        underline,
                    });
                }
            }
            if runs.is_empty() {
                runs.push(Run {
                    text: " ".to_string(),
                    fg: theme.term_fg,
                    bg: theme.term_bg,
                    bold: false,
                    italic: false,
                    underline: false,
                });
            }
            rows.push(runs);
        }
        rows
    }
}

fn resolve_color(color: vt100::Color, theme: &Theme, is_fg: bool) -> u32 {
    match color {
        vt100::Color::Default => {
            if is_fg {
                theme.term_fg
            } else {
                theme.term_bg
            }
        }
        vt100::Color::Idx(index) => indexed_color(index, theme),
        vt100::Color::Rgb(r, g, b) => ((r as u32) << 16) | ((g as u32) << 8) | b as u32,
    }
}

fn indexed_color(index: u8, theme: &Theme) -> u32 {
    if index < 16 {
        return theme.ansi[index as usize];
    }
    if index < 232 {
        let i = index as u32 - 16;
        let r = i / 36;
        let g = (i % 36) / 6;
        let b = i % 6;
        let map = |v: u32| -> u32 { if v == 0 { 0 } else { 55 + v * 40 } };
        return (map(r) << 16) | (map(g) << 8) | map(b);
    }
    let gray = 8 + (index as u32 - 232) * 10;
    (gray << 16) | (gray << 8) | gray
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_osc_cwd_reports() {
        assert_eq!(
            parse_osc7("file://host/tmp/a%20b"),
            Some(ReportedCwd {
                host: "host".into(),
                path: "/tmp/a b".into(),
            })
        );
        assert_eq!(parse_osc7("not-a-url"), None);
        assert_eq!(
            parse_osc1337("CurrentDir=/home/user"),
            Some(ReportedCwd {
                host: String::new(),
                path: "/home/user".into(),
            })
        );
        assert_eq!(parse_osc1337("CurrentDir="), None);
        assert_eq!(
            parse_osc9("9;\"C:\\Users\""),
            Some(ReportedCwd {
                host: String::new(),
                path: "C:\\Users".into(),
            })
        );
        assert_eq!(parse_osc9("7;/x"), None);
    }

    #[test]
    fn parses_osc_133_markers() {
        assert_eq!(parse_osc133("A"), Some(Osc133Marker::PromptStart));
        assert_eq!(parse_osc133("B"), Some(Osc133Marker::CommandStart));
        assert_eq!(parse_osc133("C;aid=1"), Some(Osc133Marker::CommandExecuted));
        assert_eq!(parse_osc133("D;0"), Some(Osc133Marker::CommandFinished));
        assert_eq!(parse_osc133("Z"), None);
    }

    #[test]
    fn parser_callbacks_capture_cwd_and_markers() {
        let mut view = TerminalView::new(20, 4, None, 10);
        view.process(b"\x1b]7;file://box/tmp/work\x07$ ");
        assert_eq!(
            view.take_cwd(),
            Some(ReportedCwd {
                host: "box".into(),
                path: "/tmp/work".into(),
            })
        );
        assert_eq!(view.take_cwd(), None);
        view.process(b"\x1b]133;C\x07ls\r\n\x1b]133;D;0\x07");
        assert_eq!(
            view.take_markers(),
            vec![Osc133Marker::CommandExecuted, Osc133Marker::CommandFinished]
        );
        assert!(view.visible_text().contains("$ ls"));
    }
}

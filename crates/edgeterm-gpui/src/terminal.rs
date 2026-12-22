//! Terminal screen state backed by `vt100` and the theme palettes.

use encoding_rs::Encoding;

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

pub struct TerminalView {
    pub parser: vt100::Parser,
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
            parser: vt100::Parser::new(rows, cols, scrollback),
            cols,
            rows,
            scrollback,
            encoding_label: encoding.map(|e| e.to_string()),
        }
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
        self.parser = vt100::Parser::new(self.rows, self.cols, self.scrollback);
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
            let to = if row == end.0 { end.1 } else { self.cols.saturating_sub(1) };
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
                let mut fg = resolve_color(cell.fgcolor(), theme, true);
                let mut bg = resolve_color(cell.bgcolor(), theme, false);
                let bold = cell.bold();
                let italic = cell.italic();
                let underline = cell.underline();
                if cell.inverse() {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if col < marks.len() as u16 && marks[col as usize] {
                    bg = theme.term_selection;
                    fg = theme.term_fg;
                }
                if let Some(((sr, sc), (er, ec))) = sel {
                    let in_selection = (row, col) >= (sr, sc) && (row, col) <= (er, ec);
                    if in_selection {
                        bg = theme.term_selection;
                    }
                }
                let is_cursor = !hide_cursor && row == cursor_row && col == cursor_col;
                if is_cursor {
                    bg = theme.term_cursor;
                    fg = theme.term_bg;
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
        let map = |v: u32| -> u32 {
            if v == 0 {
                0
            } else {
                55 + v * 40
            }
        };
        return (map(r) << 16) | (map(g) << 8) | map(b);
    }
    let gray = 8 + (index as u32 - 232) * 10;
    (gray << 16) | (gray << 8) | gray
}

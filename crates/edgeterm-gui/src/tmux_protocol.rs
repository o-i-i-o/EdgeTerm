//! `tmux -CC` control mode framing, ported from `src/tmuxProtocol.ts`.
//!
//! `tmux -CC` is a byte protocol inside DCS `1000p`, not a string for the
//! terminal emulator: protocol headers are ASCII and pane payloads stay raw
//! bytes with octal escapes.

use std::collections::VecDeque;
use std::sync::Arc;

use parking_lot::Mutex;

const START: &[u8] = b"\x1bP1000p";
const MAX_LINE: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TmuxStreamEvent {
    /// Ordinary terminal bytes to pass through unchanged.
    Data(Vec<u8>),
    /// A DCS 1000p control-mode block started.
    Start,
    /// One complete protocol line, CR stripped.
    Line(Vec<u8>),
    /// The control-mode block ended (ST).
    End,
    /// A framing problem worth surfacing.
    Error(String),
}

/// One protocol event tagged with the session whose PTY produced it.
#[derive(Debug)]
pub struct TmuxQueueEvent {
    pub session_id: String,
    pub event: TmuxStreamEvent,
}

pub type TmuxEventQueue = Arc<Mutex<VecDeque<TmuxQueueEvent>>>;

/// Splits a session's raw output into ordinary bytes and control-mode lines.
/// Read boundaries carry no meaning.
#[derive(Debug, Default)]
pub struct TmuxStream {
    prefix: Vec<u8>,
    line: Vec<u8>,
    escape: bool,
    dropping: bool,
    pub active: bool,
}

impl TmuxStream {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<TmuxStreamEvent> {
        let mut events = Vec::new();
        if !self.active && self.prefix.is_empty() && !bytes.contains(&0x1b) {
            events.push(TmuxStreamEvent::Data(bytes.to_vec()));
            return events;
        }
        let mut ordinary: Vec<u8> = Vec::new();
        for &byte in bytes {
            if !self.active {
                if byte == START[self.prefix.len()] {
                    self.prefix.push(byte);
                    if self.prefix.len() == START.len() {
                        if !ordinary.is_empty() {
                            events.push(TmuxStreamEvent::Data(std::mem::take(&mut ordinary)));
                        }
                        self.prefix.clear();
                        self.active = true;
                        events.push(TmuxStreamEvent::Start);
                    }
                } else {
                    ordinary.extend_from_slice(&self.prefix);
                    self.prefix.clear();
                    if byte == START[0] {
                        self.prefix.push(byte);
                    } else {
                        ordinary.push(byte);
                    }
                }
                continue;
            }
            if self.escape && byte == 0x5c {
                self.active = false;
                self.escape = false;
                self.line.clear();
                self.dropping = false;
                events.push(TmuxStreamEvent::End);
                continue;
            }
            if self.escape {
                self.line.push(0x1b);
            }
            self.escape = byte == 0x1b;
            if self.escape {
                continue;
            }
            if byte == 10 {
                if !self.dropping {
                    if self.line.last() == Some(&13) {
                        self.line.pop();
                    }
                    events.push(TmuxStreamEvent::Line(std::mem::take(&mut self.line)));
                }
                self.line.clear();
                self.dropping = false;
            } else if !self.dropping {
                self.line.push(byte);
                if self.line.len() > MAX_LINE {
                    self.line.clear();
                    self.dropping = true;
                    events.push(TmuxStreamEvent::Error(
                        "tmux sent an oversized protocol line.".into(),
                    ));
                }
            }
        }
        if !ordinary.is_empty() {
            events.push(TmuxStreamEvent::Data(ordinary));
        }
        events
    }

    pub fn reset(&mut self) {
        self.prefix.clear();
        self.line.clear();
        self.escape = false;
        self.dropping = false;
        self.active = false;
    }
}

/// Programs inside tmux see `TERM=screen`/`tmux`; its `ESC k` title string is
/// not xterm syntax. Rewrite it to `OSC 2;` as it passes through.
#[derive(Debug, Default)]
pub struct TmuxPaneStream {
    escape: bool,
}

impl TmuxPaneStream {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        if !self.escape && !bytes.contains(&0x1b) {
            return bytes.to_vec();
        }
        let mut output = Vec::with_capacity(bytes.len() + 8);
        for &byte in bytes {
            if self.escape {
                self.escape = false;
                if byte == 0x6b {
                    output.extend_from_slice(&[0x1b, b']', b'2', b';']);
                    continue;
                }
                output.push(0x1b);
            }
            if byte == 0x1b {
                self.escape = true;
            } else {
                output.push(byte);
            }
        }
        output
    }
}

/// Unescapes octal bytes without ever decoding the pane's character encoding.
pub fn tmux_bytes(input: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        if input[index] == b'\\'
            && index + 3 < input.len()
            && (b'0'..=b'3').contains(&input[index + 1])
            && (b'0'..=b'7').contains(&input[index + 2])
            && (b'0'..=b'7').contains(&input[index + 3])
        {
            let byte = (input[index + 1] - b'0') * 64
                + (input[index + 2] - b'0') * 8
                + (input[index + 3] - b'0');
            result.push(byte);
            index += 4;
        } else {
            result.push(input[index]);
            index += 1;
        }
    }
    result
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TmuxDirection {
    Row,
    Column,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TmuxLayout {
    pub cols: u32,
    pub rows: u32,
    pub x: u32,
    pub y: u32,
    pub pane: Option<String>,
    pub direction: Option<TmuxDirection>,
    pub children: Vec<TmuxLayout>,
}

/// tmux's cell geometry includes a one-cell separator between siblings.
pub fn parse_tmux_layout(value: &str) -> Result<TmuxLayout, String> {
    let bytes = value.as_bytes();
    let mut offset = value.find(',').map(|index| index + 1).unwrap_or(0);
    let mut count = 0usize;
    let root = parse_layout(value, bytes, &mut offset, 0, &mut count)?;
    if offset != bytes.len() {
        return Err("Trailing tmux layout data".into());
    }
    Ok(root)
}

fn parse_layout(
    value: &str,
    bytes: &[u8],
    offset: &mut usize,
    depth: usize,
    count: &mut usize,
) -> Result<TmuxLayout, String> {
    if depth > 64 || *count >= 1024 {
        return Err("tmux layout is too large".into());
    }
    *count += 1;
    let read_num = |offset: &mut usize| -> Result<u32, String> {
        let start = *offset;
        while *offset < bytes.len() && bytes[*offset].is_ascii_digit() {
            *offset += 1;
        }
        if *offset == start {
            return Err("Invalid tmux layout".into());
        }
        let number = value[start..*offset]
            .parse::<u32>()
            .map_err(|_| "Invalid tmux pane dimensions".to_string())?;
        if number > 100_000 {
            return Err("Invalid tmux pane dimensions".into());
        }
        Ok(number)
    };
    let cols = read_num(offset)?;
    if bytes.get(*offset) != Some(&b'x') {
        return Err("Invalid tmux layout".into());
    }
    *offset += 1;
    let rows = read_num(offset)?;
    if bytes.get(*offset) != Some(&b',') {
        return Err("Invalid tmux layout".into());
    }
    *offset += 1;
    let x = read_num(offset)?;
    if bytes.get(*offset) != Some(&b',') {
        return Err("Invalid tmux layout".into());
    }
    *offset += 1;
    let y = read_num(offset)?;
    if cols < 1 || rows < 1 {
        return Err("Invalid tmux pane dimensions".into());
    }
    let mut node = TmuxLayout {
        cols,
        rows,
        x,
        y,
        pane: None,
        direction: None,
        children: Vec::new(),
    };
    if bytes.get(*offset) == Some(&b',') {
        let rest = &value[*offset..];
        let digits_end = rest[1..]
            .find(|ch: char| !ch.is_ascii_digit())
            .map(|index| index + 1)
            .unwrap_or(rest.len());
        if digits_end < 2 {
            return Err("Invalid tmux pane ID".into());
        }
        let pane = format!("%{}", &rest[1..digits_end]);
        node.pane = Some(pane);
        *offset += digits_end;
        return Ok(node);
    }
    let open = *bytes
        .get(*offset)
        .ok_or_else(|| "Invalid tmux split".to_string())?;
    *offset += 1;
    let (direction, close) = match open {
        b'{' => (TmuxDirection::Row, b'}'),
        b'[' => (TmuxDirection::Column, b']'),
        _ => return Err("Invalid tmux split".into()),
    };
    node.direction = Some(direction);
    loop {
        let child = parse_layout(value, bytes, offset, depth + 1, count)?;
        node.children.push(child);
        if bytes.get(*offset) != Some(&b',') {
            break;
        }
        *offset += 1;
    }
    if bytes.get(*offset) != Some(&close) || node.children.len() < 2 {
        return Err("Invalid tmux split boundary".into());
    }
    *offset += 1;
    Ok(node)
}

pub fn tmux_leaves(node: &TmuxLayout) -> Vec<&TmuxLayout> {
    if node.pane.is_some() {
        return vec![node];
    }
    node.children.iter().flat_map(tmux_leaves).collect()
}

pub fn valid_tmux_id(id: &str, kind: char) -> bool {
    let Some(rest) = id.strip_prefix(kind) else {
        return false;
    };
    !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn translates_screen_title_strings_across_read_boundaries() {
        let mut stream = TmuxPaneStream::new();
        let mut output = Vec::new();
        for byte in b"\x1bkprintf\x1b\\hello\r\n\x1b[32mgreen" {
            output.extend(stream.feed(&[*byte]));
        }
        assert_eq!(
            String::from_utf8_lossy(&output),
            "\x1b]2;printf\x1b\\hello\r\n\x1b[32mgreen"
        );
    }

    #[test]
    fn detects_entry_lines_and_exit_at_every_read_boundary() {
        let wire = b"before\x1bP1000p%begin 1 2 0\r\n%end 1 2 0\r\n%output %0 hello\\015\\012\r\n%exit\r\n\x1b\\after";
        for cut in 0..=wire.len() {
            let mut stream = TmuxStream::new();
            let mut events = stream.feed(&wire[..cut]);
            events.extend(stream.feed(&wire[cut..]));
            let mut ordinary = Vec::new();
            let mut lines = Vec::new();
            let mut starts = 0;
            let mut ends = 0;
            for event in events {
                match event {
                    TmuxStreamEvent::Data(bytes) => ordinary.extend(bytes),
                    TmuxStreamEvent::Start => starts += 1,
                    TmuxStreamEvent::End => ends += 1,
                    TmuxStreamEvent::Line(line) => lines.push(String::from_utf8(line).unwrap()),
                    TmuxStreamEvent::Error(_) => {}
                }
            }
            assert_eq!(String::from_utf8(ordinary).unwrap(), "beforeafter");
            assert_eq!(
                lines,
                vec![
                    "%begin 1 2 0",
                    "%end 1 2 0",
                    "%output %0 hello\\015\\012",
                    "%exit"
                ]
            );
            assert_eq!((starts, ends), (1, 1));
            assert!(!stream.active);
        }
    }

    #[test]
    fn passes_ordinary_ansi_and_lookalikes_through_byte_for_byte() {
        let mut stream = TmuxStream::new();
        let wire = b"\x1b[31mred\x1b[0m\x1bP1001pvalue\x1b\\\x1b\x1b[H";
        let mut output = Vec::new();
        for byte in wire {
            for event in stream.feed(&[*byte]) {
                if let TmuxStreamEvent::Data(bytes) = event {
                    output.extend(bytes);
                }
            }
        }
        assert_eq!(output, wire);
    }

    #[test]
    fn unescapes_raw_bytes_without_interpreting_escaped_backslashes_twice() {
        let input = [
            255, b'\\', b'0', b'0', b'0', b'\\', b'0', b'3', b'3', b'\\', b'1', b'3', b'4', b'0',
            b'1', b'5', 195,
        ];
        assert_eq!(
            tmux_bytes(&input),
            vec![255, 0, 27, 92, b'0', b'1', b'5', 195]
        );
    }

    #[test]
    fn parses_nested_layouts_and_leaves() {
        let layout = parse_tmux_layout(
            "abcd,120x40,0,0{59x40,0,0,2,60x40,60,0[60x19,60,0,5,60x20,60,20,9]}",
        )
        .unwrap();
        assert_eq!(layout.direction, Some(TmuxDirection::Row));
        assert_eq!(layout.children[1].direction, Some(TmuxDirection::Column));
        let leaves: Vec<(String, u32, u32, u32, u32)> = tmux_leaves(&layout)
            .into_iter()
            .map(|leaf| {
                (
                    leaf.pane.clone().unwrap(),
                    leaf.x,
                    leaf.y,
                    leaf.cols,
                    leaf.rows,
                )
            })
            .collect();
        assert_eq!(
            leaves,
            vec![
                ("%2".into(), 0, 0, 59, 40),
                ("%5".into(), 60, 0, 60, 19),
                ("%9".into(), 60, 20, 60, 20),
            ]
        );
    }

    #[test]
    fn rejects_malformed_layouts() {
        for value in [
            "",
            "abcd,0x4,0,0,1",
            "abcd,80x24,0,0{40x24,0,0,1}",
            "abcd,80x24,0,0,1;kill-server",
        ] {
            assert!(parse_tmux_layout(value).is_err(), "should reject {value:?}");
        }
    }
}

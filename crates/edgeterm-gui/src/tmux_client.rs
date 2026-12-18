//! Serialised tmux control-mode command client, ported from `src/tmuxClient.ts`.
//!
//! Commands run one request at a time and unsolicited notifications never
//! consume a reply. The client is driven from the UI thread: `request` queues
//! work and records outgoing command lines, `on_line` consumes protocol lines
//! and reports output, notifications and completed batches.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::tmux_protocol::{tmux_bytes, valid_tmux_id};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_QUEUE: usize = 256;
const MAX_BLOCK_BYTES: usize = 32 * 1024 * 1024;

/// Who asked for a command list, so its reply can be applied in the right
/// place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientPurpose {
    ListWindows {
        generation: u64,
        layout_revision: u64,
    },
    RestorePane {
        pane: String,
        generation: u64,
    },
    Other,
}

pub type BatchResults = Vec<Vec<Vec<u8>>>;

#[derive(Debug, Default)]
pub struct ClientEvents {
    pub outputs: Vec<(String, Vec<u8>)>,
    pub notifications: Vec<String>,
    pub completed: Vec<(ClientPurpose, BatchResults)>,
    pub errors: Vec<String>,
    pub failed: Option<String>,
}

struct Request {
    commands: Vec<String>,
    results: BatchResults,
    purpose: ClientPurpose,
}

struct Block {
    guard: String,
    ours: bool,
    lines: Vec<Vec<u8>>,
    bytes: usize,
}

pub struct TmuxClient {
    queue: VecDeque<Request>,
    current: Option<Request>,
    block: Option<Block>,
    started: Option<Instant>,
    outbox: Vec<String>,
    stopped: bool,
}

impl Default for TmuxClient {
    fn default() -> Self {
        Self::new()
    }
}

impl TmuxClient {
    pub fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            current: None,
            block: None,
            started: None,
            outbox: Vec::new(),
            stopped: false,
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// Queues one command. An empty `commands` list or a command containing a
    /// newline is rejected outright so nothing can smuggle extra tmux lines.
    pub fn request(&mut self, commands: Vec<String>, purpose: ClientPurpose) -> Result<(), String> {
        if self.stopped {
            return Err("tmux is disconnected".into());
        }
        if commands.is_empty()
            || commands
                .iter()
                .any(|command| command.contains(['\r', '\n']))
        {
            return Err("Invalid tmux command".into());
        }
        if self.queue.len() >= MAX_QUEUE {
            return Err("tmux input queue is full".into());
        }
        self.queue.push_back(Request {
            commands,
            results: Vec::new(),
            purpose,
        });
        self.pump();
        Ok(())
    }

    fn pump(&mut self) {
        if self.current.is_some() || self.stopped {
            return;
        }
        let Some(request) = self.queue.pop_front() else {
            return;
        };
        self.started = Some(Instant::now());
        self.outbox
            .push(format!("{}\n", request.commands.join(" ; ")));
        self.current = Some(request);
    }

    pub fn take_outbox(&mut self) -> Vec<String> {
        std::mem::take(&mut self.outbox)
    }

    /// Gives up on a request that has waited too long.
    pub fn poll_timeout(&mut self, now: Instant, events: &mut ClientEvents) {
        if self.stopped {
            return;
        }
        if let Some(started) = self.started
            && now.duration_since(started) >= REQUEST_TIMEOUT
        {
            self.fail("tmux did not answer within 15 seconds.", events);
        }
    }

    fn fail(&mut self, message: &str, events: &mut ClientEvents) {
        if self.stopped {
            return;
        }
        self.stop();
        events.failed = Some(message.to_string());
    }

    pub fn stop(&mut self) {
        self.stopped = true;
        self.started = None;
        self.current = None;
        self.queue.clear();
        self.block = None;
    }

    pub fn on_line(&mut self, line: &[u8], events: &mut ClientEvents) {
        if self.stopped {
            return;
        }
        // Decode only protocol headers. Pane payload remains arbitrary bytes.
        let header_bytes = &line[..line.len().min(160)];
        let header = String::from_utf8_lossy(header_bytes).into_owned();
        if let Some(mut block) = self.block.take() {
            if header == format!("%end {}", block.guard)
                || header == format!("%error {}", block.guard)
            {
                if !block.ours {
                    return;
                }
                if header.starts_with("%error ") {
                    self.current = None;
                    self.started = None;
                    let message = block
                        .lines
                        .iter()
                        .map(|line| String::from_utf8_lossy(line).into_owned())
                        .collect::<Vec<_>>()
                        .join("\n");
                    events.errors.push(if message.is_empty() {
                        "tmux command failed".into()
                    } else {
                        message
                    });
                    self.pump();
                } else if let Some(mut request) = self.current.take() {
                    request.results.push(block.lines.clone());
                    if request.results.len() == request.commands.len() {
                        self.started = None;
                        events.completed.push((request.purpose, request.results));
                        self.pump();
                    } else {
                        self.current = Some(request);
                    }
                }
            } else {
                block.bytes += line.len();
                if block.bytes > MAX_BLOCK_BYTES {
                    self.fail("tmux reply exceeded 32 MiB.", events);
                } else {
                    block.lines.push(line.to_vec());
                    self.block = Some(block);
                }
            }
            return;
        }
        if let Some(rest) = header.strip_prefix("%begin ")
            && let Some(guard) = parse_begin_guard(rest)
        {
            let ours = guard
                .split(' ')
                .nth(2)
                .and_then(|value| value.parse::<u64>().ok())
                .is_some_and(|value| value & 1 != 0);
            self.block = Some(Block {
                guard,
                ours,
                lines: Vec::new(),
                bytes: 0,
            });
            return;
        }
        if let Some((pane, consumed)) = parse_output_header(&header) {
            events
                .outputs
                .push((pane, tmux_bytes(&line[consumed.min(line.len())..])));
            return;
        }
        events.notifications.push(header);
    }
}

fn parse_begin_guard(rest: &str) -> Option<String> {
    let trimmed = rest.trim_end();
    let tokens: Vec<&str> = trimmed.split(' ').collect();
    if tokens.len() != 3 || tokens.iter().any(|token| token.is_empty()) {
        return None;
    }
    if !tokens
        .iter()
        .all(|token| token.chars().all(|ch| ch.is_ascii_digit()))
    {
        return None;
    }
    Some(trimmed.to_string())
}

fn parse_output_header(header: &str) -> Option<(String, usize)> {
    if let Some(rest) = header.strip_prefix("%output ") {
        let (pane, _) = rest.split_once(' ')?;
        if !valid_tmux_id(pane, '%') {
            return None;
        }
        let consumed = "%output ".len() + pane.len() + 1;
        return Some((pane.to_string(), consumed));
    }
    // `%extended-output %id elapsed-ms: payload` is consumed through the
    // colon and space.
    let rest = header.strip_prefix("%extended-output ")?;
    let (pane, after) = rest.split_once(' ')?;
    if !valid_tmux_id(pane, '%') {
        return None;
    }
    let colon = after.find(": ")?;
    let consumed = "%extended-output ".len() + pane.len() + 1 + colon + 2;
    Some((pane.to_string(), consumed))
}

/// Keys, quotes and newlines are sent as literal hex bytes so they can never
/// become tmux commands.
pub fn send_keys_commands(pane: &str, bytes: &[u8]) -> Result<Vec<String>, String> {
    if !valid_tmux_id(pane, '%') {
        return Err("Invalid tmux pane".into());
    }
    let mut commands = Vec::new();
    for chunk in bytes.chunks(512) {
        let hex: Vec<String> = chunk.iter().map(|byte| format!("{byte:02x}")).collect();
        commands.push(format!("send-keys -H -t {pane} {}", hex.join(" ")));
    }
    Ok(commands)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn keeps_startup_reply_and_notifications_separate() {
        let mut client = TmuxClient::new();
        client
            .request(vec!["list-panes".into()], ClientPurpose::Other)
            .unwrap();
        assert_eq!(client.take_outbox(), vec!["list-panes\n"]);
        let mut events = ClientEvents::default();
        for line in [
            "%begin 1 1 0",
            "%end 1 1 0",
            "%output %4 \\377\\033[H",
            "%window-add @2",
            "%begin 1 2 1",
            "%output %4 this is captured text",
            "%end 1 999 1",
            "%end 1 2 1",
        ] {
            client.on_line(line.as_bytes(), &mut events);
        }
        assert_eq!(events.notifications, vec!["%window-add @2"]);
        assert_eq!(
            events.outputs,
            vec![("%4".to_string(), vec![255, 27, b'[', b'H'])]
        );
        assert_eq!(events.completed.len(), 1);
        let (_, results) = &events.completed[0];
        assert_eq!(results.len(), 1);
        assert_eq!(
            results[0]
                .iter()
                .map(|line| String::from_utf8_lossy(line).into_owned())
                .collect::<Vec<_>>(),
            vec!["%output %4 this is captured text", "%end 1 999 1"]
        );
    }

    #[test]
    fn finishes_a_snapshot_batch_before_subsequent_live_output() {
        let mut client = TmuxClient::new();
        client
            .request(
                vec!["capture-pane".into(), "display-message".into()],
                ClientPurpose::RestorePane {
                    pane: "%0".into(),
                    generation: 1,
                },
            )
            .unwrap();
        client
            .request(vec!["list-windows".into()], ClientPurpose::Other)
            .unwrap();
        assert_eq!(client.take_outbox().len(), 1);
        let mut events = ClientEvents::default();
        for line in [
            "%begin 1 1 1",
            "screen",
            "%end 1 1 1",
            "%begin 1 2 1",
            "modes",
            "%end 1 2 1",
            "%output %0 live",
        ] {
            client.on_line(line.as_bytes(), &mut events);
        }
        assert!(events.completed.iter().any(|(purpose, results)| {
            *purpose
                == ClientPurpose::RestorePane {
                    pane: "%0".into(),
                    generation: 1,
                }
                && results.len() == 2
        }));
        assert_eq!(events.outputs[0].1, b"live".to_vec());
        assert_eq!(client.take_outbox(), vec!["list-windows\n"]);
        events.errors.clear();
        for line in ["%begin 1 3 1", "%error 1 3 1"] {
            client.on_line(line.as_bytes(), &mut events);
        }
        assert_eq!(events.errors, vec!["tmux command failed"]);
    }

    #[test]
    fn bounds_a_hung_request() {
        let mut client = TmuxClient::new();
        client
            .request(vec!["list-panes".into()], ClientPurpose::Other)
            .unwrap();
        client
            .request(vec!["send-keys".into()], ClientPurpose::Other)
            .unwrap();
        let mut events = ClientEvents::default();
        client.poll_timeout(Instant::now() + Duration::from_secs(16), &mut events);
        assert_eq!(
            events.failed.as_deref(),
            Some("tmux did not answer within 15 seconds.")
        );
        assert!(client.is_stopped());
    }

    #[test]
    fn sends_unicode_escapes_and_newlines_as_literal_hex_bytes() {
        let commands = send_keys_commands("%3", "你\n'; kill-server\r".as_bytes()).unwrap();
        assert_eq!(
            commands,
            vec!["send-keys -H -t %3 e4 bd a0 0a 27 3b 20 6b 69 6c 6c 2d 73 65 72 76 65 72 0d"]
        );
        assert!(send_keys_commands("%3;kill-server", b"x").is_err());
    }

    #[test]
    fn parses_extended_output_payload_offset() {
        let mut client = TmuxClient::new();
        let mut events = ClientEvents::default();
        client.on_line(b"%extended-output %7 12: hello\\015", &mut events);
        assert_eq!(
            events.outputs,
            vec![("%7".to_string(), b"hello\r".to_vec())]
        );
    }
}

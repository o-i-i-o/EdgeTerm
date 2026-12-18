//! tmux control-mode session and workspace, ported from `src/tmux.ts` and
//! `src/components/TmuxWorkspace.tsx`.
//!
//! The base terminal shows the shell that ran `tmux -CC`; once a control-mode
//! block starts, every tmux pane gets its own terminal runtime and the tab
//! shows the tmux workspace instead. Snapshot captures restore scrollback,
//! alternate screen and input modes before live output is accepted.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use edgeterm_core::AppService;
use egui::Ui;
use egui_xterm::{
    ScaleMode, TerminalConfig, TerminalInput, TerminalIoError, TerminalRuntime, TerminalSize,
};
use parking_lot::Mutex;

use crate::i18n;
use crate::theme::{self, Palette, icons};
use crate::tmux_client::{
    BatchResults, ClientEvents, ClientPurpose, TmuxClient, send_keys_commands,
};
use crate::tmux_protocol::{
    TmuxDirection, TmuxLayout, TmuxPaneStream, parse_tmux_layout, tmux_bytes, tmux_leaves,
    valid_tmux_id,
};

const WINDOW_FORMAT: &str = "#{window_id}\t#{window_active}\t#{window_visible_layout}\t#{window_layout}\t#{pane_id}\t#{q:window_name}";
const MODE_FORMAT: &str = "#{cursor_x},#{cursor_y},#{alternate_on},#{cursor_flag},#{insert_flag},#{keypad_cursor_flag},#{keypad_flag},#{mouse_standard_flag},#{mouse_button_flag},#{mouse_all_flag},#{mouse_utf8_flag},#{mouse_sgr_flag},#{bracket_paste_flag},#{scroll_region_upper},#{scroll_region_lower},#{wrap_flag},#{alternate_saved_x},#{alternate_saved_y},#{pane_width},#{pane_height}";
const MAX_PENDING_INPUT: usize = 1024 * 1024;

fn monotonic_secs(now: Instant) -> f64 {
    static BASE: OnceLock<Instant> = OnceLock::new();
    now.duration_since(*BASE.get_or_init(Instant::now))
        .as_secs_f64()
}

#[derive(Debug, Clone)]
pub struct TmuxWindow {
    pub id: String,
    pub name: String,
    pub layout: TmuxLayout,
    pub full_layout: TmuxLayout,
    pub active_pane: String,
}

#[derive(Debug, Clone)]
pub struct TmuxSnapshot {
    pub windows: Vec<TmuxWindow>,
    pub active_window: String,
    pub active_pane: String,
    pub connected: bool,
    pub error: Option<String>,
}

type PaneQueue = Arc<Mutex<VecDeque<(String, Vec<u8>)>>>;

#[derive(Clone, Default)]
struct PaneSink {
    pending: PaneQueue,
}

struct TmuxPaneInput {
    sink: PaneSink,
    pane: String,
}

impl TerminalInput for TmuxPaneInput {
    fn poll_read(&mut self, _buf: &mut [u8]) -> Result<usize, TerminalIoError> {
        Ok(0)
    }

    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), TerminalIoError> {
        if !bytes.is_empty() {
            self.sink
                .pending
                .lock()
                .push_back((self.pane.clone(), bytes.to_vec()));
        }
        Ok(())
    }

    fn resize(&mut self, _size: TerminalSize) -> Result<(), TerminalIoError> {
        Ok(())
    }

    fn is_closed(&self) -> bool {
        false
    }
}

struct TmuxPane {
    runtime: TerminalRuntime<TmuxPaneInput>,
    ready: bool,
    restore_requested: bool,
    stream: TmuxPaneStream,
}

pub struct TmuxSession {
    pub session_id: String,
    service: Arc<AppService>,
    config_template: TerminalConfig,
    client: TmuxClient,
    view: Option<TmuxSnapshot>,
    panes: HashMap<String, TmuxPane>,
    generation: u64,
    layout_revision: u64,
    refreshing: bool,
    dirty: bool,
    refresh_at: Option<Instant>,
    sink: PaneSink,
    resize_remainders: HashMap<String, f32>,
    focus_pending: bool,
}

impl TmuxSession {
    pub fn new(service: Arc<AppService>, session_id: String, config: TerminalConfig) -> Self {
        Self {
            session_id,
            service,
            config_template: config,
            client: TmuxClient::new(),
            view: None,
            panes: HashMap::new(),
            generation: 0,
            layout_revision: 0,
            refreshing: false,
            dirty: false,
            refresh_at: None,
            sink: PaneSink::default(),
            resize_remainders: HashMap::new(),
            focus_pending: true,
        }
    }

    pub fn update_config(&mut self, config: TerminalConfig) {
        self.config_template = config;
        for pane in self.panes.values_mut() {
            let scale_mode = pane.runtime.config().scale_mode;
            let mut updated = self.config_template.clone();
            updated.scale_mode = scale_mode;
            updated.idle_poll_interval_ms = 0;
            *pane.runtime.config_mut() = updated;
        }
    }

    pub fn take_focus_pending(&mut self) -> bool {
        std::mem::take(&mut self.focus_pending)
    }

    pub fn snapshot(&self) -> Option<&TmuxSnapshot> {
        self.view.as_ref()
    }

    pub fn has_timer(&self) -> bool {
        self.refresh_at.is_some()
    }

    pub fn active_pane(&self) -> Option<&str> {
        self.view.as_ref().map(|view| view.active_pane.as_str())
    }

    fn set_error(&mut self, message: String) {
        if let Some(view) = &mut self.view {
            view.error = Some(message);
        }
    }

    fn flush_outbox(&mut self) {
        for command in self.client.take_outbox() {
            let _ = self
                .service
                .write_binary(&self.session_id, command.as_bytes());
        }
    }

    fn create_pane_runtime(
        &self,
        pane: &str,
        cols: u16,
        rows: u16,
    ) -> TerminalRuntime<TmuxPaneInput> {
        let mut config = self.config_template.clone();
        config.scale_mode = ScaleMode::AutoScaleToFit {
            cols: cols.max(1),
            rows: rows.max(1),
        };
        config.idle_poll_interval_ms = 0;
        let input = TmuxPaneInput {
            sink: self.sink.clone(),
            pane: pane.to_string(),
        };
        TerminalRuntime::with_config(input, config)
    }

    /// A control-mode block just started: forget old panes and ask tmux for
    /// its windows.
    pub fn start(&mut self, now: Instant) {
        self.generation += 1;
        self.client = TmuxClient::new();
        self.panes.clear();
        self.refreshing = false;
        self.dirty = false;
        self.refresh_at = None;
        self.resize_remainders.clear();
        self.focus_pending = true;
        self.sink.pending.lock().clear();
        self.view = Some(TmuxSnapshot {
            windows: Vec::new(),
            active_window: String::new(),
            active_pane: String::new(),
            connected: true,
            error: None,
        });
        self.schedule_refresh(now);
    }

    pub fn on_line(&mut self, line: &[u8], now: Instant) {
        if self.client.is_stopped() {
            return;
        }
        let mut events = ClientEvents::default();
        self.client.on_line(line, &mut events);
        self.apply_client_events(events, now);
        self.flush_outbox();
    }

    fn apply_client_events(&mut self, events: ClientEvents, now: Instant) {
        for (pane_id, bytes) in events.outputs {
            if let Some(pane) = self.panes.get_mut(&pane_id)
                && pane.ready
            {
                let fed = pane.stream.feed(&bytes);
                let secs = monotonic_secs(now);
                pane.runtime.terminal_mut().advance_with_time(&fed, secs);
            }
        }
        for (purpose, results) in events.completed {
            match purpose {
                ClientPurpose::RestorePane { pane, generation } => {
                    if generation == self.generation {
                        self.restore_pane(&pane, results, now);
                    }
                }
                ClientPurpose::ListWindows {
                    generation,
                    layout_revision,
                } => {
                    self.apply_windows(results, generation, layout_revision, now);
                }
                ClientPurpose::Other => {}
            }
        }
        for line in events.notifications {
            self.handle_notification(&line, now);
        }
        if let Some(message) = events.errors.first() {
            self.set_error(message.clone());
            if self.refreshing {
                self.finish_refresh(now);
            }
        }
        if let Some(message) = events.failed {
            self.set_error(message);
            self.refreshing = false;
        }
    }

    fn handle_notification(&mut self, line: &str, now: Instant) {
        if line.starts_with("%exit") {
            self.client.stop();
            return;
        }
        if let Some(rest) = line.strip_prefix("%layout-change ") {
            let mut parts = rest.split_whitespace();
            let (Some(window_id), Some(visible_text), Some(full_text)) =
                (parts.next(), parts.next(), parts.next())
            else {
                return;
            };
            self.layout_revision = self.layout_revision.wrapping_add(1);
            match (
                parse_tmux_layout(visible_text),
                parse_tmux_layout(full_text),
            ) {
                (Ok(visible), Ok(full)) => {
                    // Resize before any following %output: shell redraws in
                    // the same transport read already use the new grid.
                    for leaf in tmux_leaves(&visible) {
                        if let Some(pane_id) = &leaf.pane
                            && let Some(pane) = self.panes.get_mut(pane_id)
                        {
                            set_pane_grid(
                                &mut pane.runtime,
                                leaf.cols.clamp(1, u16::MAX as u32) as u16,
                                leaf.rows.clamp(1, u16::MAX as u32) as u16,
                            );
                        }
                    }
                    let all_ready = tmux_leaves(&full).iter().all(|leaf| {
                        leaf.pane.as_deref().is_some_and(|pane| {
                            self.panes.get(pane).is_some_and(|entry| entry.ready)
                        })
                    });
                    if all_ready && let Some(view) = self.view.as_mut() {
                        for window in view.windows.iter_mut() {
                            if window.id == window_id {
                                window.layout = visible.clone();
                                window.full_layout = full.clone();
                            }
                        }
                    }
                }
                (Err(error), _) | (_, Err(error)) => self.set_error(error),
            }
        }
        if line.starts_with("%window-")
            || line.starts_with("%session-")
            || line == "%sessions-changed"
            || line.starts_with("%layout-change")
            || line.starts_with("%pane-mode-changed")
        {
            self.schedule_refresh(now);
        } else if let Some(rest) = line.strip_prefix("%config-error ") {
            self.set_error(rest.to_string());
        }
    }

    fn schedule_refresh(&mut self, now: Instant) {
        self.dirty = true;
        if self.refreshing || self.refresh_at.is_some() {
            return;
        }
        self.refresh_at = Some(now + Duration::from_millis(25));
    }

    fn finish_refresh(&mut self, now: Instant) {
        self.refreshing = false;
        if self.dirty
            && self.view.as_ref().is_some_and(|view| view.connected)
            && self.refresh_at.is_none()
        {
            self.refresh_at = Some(now + Duration::from_millis(25));
        }
    }

    fn start_refresh(&mut self) {
        if !self.view.as_ref().is_some_and(|view| view.connected) {
            return;
        }
        self.refreshing = true;
        self.dirty = false;
        let command = format!("list-windows -F '{WINDOW_FORMAT}'");
        if let Err(error) = self.client.request(
            vec![command],
            ClientPurpose::ListWindows {
                generation: self.generation,
                layout_revision: self.layout_revision,
            },
        ) {
            self.refreshing = false;
            self.set_error(error);
        }
    }

    pub fn tick(&mut self, now: Instant) {
        let mut events = ClientEvents::default();
        self.client.poll_timeout(now, &mut events);
        self.apply_client_events(events, now);
        self.drain_pending_input();
        if let Some(at) = self.refresh_at
            && now >= at
        {
            self.refresh_at = None;
            if !self.refreshing && self.dirty {
                self.start_refresh();
            }
        }
        self.flush_outbox();
    }

    fn drain_pending_input(&mut self) {
        let queued: Vec<(String, Vec<u8>)> = {
            let mut pending = self.sink.pending.lock();
            pending.drain(..).collect()
        };
        if queued.is_empty() {
            return;
        }
        let total: usize = queued.iter().map(|(_, bytes)| bytes.len()).sum();
        if total > MAX_PENDING_INPUT {
            self.set_error(crate::i18n::tr(
                "tmux input queue is full. Wait for the connection to catch up.",
            ));
            return;
        }
        for (pane, bytes) in queued {
            match send_keys_commands(&pane, &bytes) {
                Ok(commands) => {
                    for command in commands {
                        if let Err(error) = self.client.request(vec![command], ClientPurpose::Other)
                        {
                            self.set_error(error);
                            break;
                        }
                    }
                }
                Err(error) => self.set_error(error),
            }
        }
    }

    fn apply_windows(
        &mut self,
        results: BatchResults,
        generation: u64,
        layout_revision: u64,
        now: Instant,
    ) {
        if generation != self.generation || layout_revision != self.layout_revision {
            self.finish_refresh(now);
            return;
        }
        let Some(lines) = results.first() else {
            self.finish_refresh(now);
            return;
        };
        let mut windows = Vec::new();
        let mut active_window = String::new();
        for line in lines {
            let text = String::from_utf8_lossy(line).into_owned();
            let mut fields = text.splitn(6, '\t');
            let (Some(id), Some(active), Some(layout), Some(full_layout), Some(active_pane)) = (
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
            ) else {
                self.set_error(crate::i18n::tr("Invalid tmux window listing"));
                self.finish_refresh(now);
                return;
            };
            if !valid_tmux_id(id, '@') || !valid_tmux_id(active_pane, '%') {
                self.set_error(crate::i18n::tr("Invalid tmux window id"));
                self.finish_refresh(now);
                return;
            }
            let (Ok(layout), Ok(full_layout)) =
                (parse_tmux_layout(layout), parse_tmux_layout(full_layout))
            else {
                self.set_error(crate::i18n::tr("Invalid tmux layout"));
                self.finish_refresh(now);
                return;
            };
            if active == "1" {
                active_window = id.to_string();
            }
            let name = unescape_window_name(fields.next().unwrap_or(""));
            windows.push(TmuxWindow {
                id: id.to_string(),
                name,
                layout,
                full_layout,
                active_pane: active_pane.to_string(),
            });
        }
        if active_window.is_empty() {
            active_window = windows
                .first()
                .map(|window| window.id.clone())
                .unwrap_or_default();
        }
        let wanted: HashSet<String> = windows
            .iter()
            .flat_map(|window| {
                tmux_leaves(&window.full_layout)
                    .into_iter()
                    .filter_map(|leaf| leaf.pane.clone())
                    .collect::<Vec<_>>()
            })
            .collect();
        self.panes.retain(|pane, _| wanted.contains(pane));

        let mut restores: Vec<String> = Vec::new();
        for window in &windows {
            let visible_leaves: Vec<TmuxLayout> =
                tmux_leaves(&window.layout).into_iter().cloned().collect();
            for full_leaf in tmux_leaves(&window.full_layout) {
                let leaf = visible_leaves
                    .iter()
                    .find(|item| item.pane == full_leaf.pane)
                    .unwrap_or(full_leaf);
                let Some(pane_id) = leaf.pane.clone() else {
                    continue;
                };
                let cols = leaf.cols.clamp(1, u16::MAX as u32) as u16;
                let rows = leaf.rows.clamp(1, u16::MAX as u32) as u16;
                if !self.panes.contains_key(&pane_id) {
                    let runtime = self.create_pane_runtime(&pane_id, cols, rows);
                    self.panes.insert(
                        pane_id.clone(),
                        TmuxPane {
                            runtime,
                            ready: false,
                            restore_requested: false,
                            stream: TmuxPaneStream::new(),
                        },
                    );
                }
                if let Some(entry) = self.panes.get_mut(&pane_id) {
                    set_pane_grid(&mut entry.runtime, cols, rows);
                    if !entry.ready && !entry.restore_requested {
                        entry.restore_requested = true;
                        restores.push(pane_id.clone());
                    }
                }
            }
        }
        for pane_id in restores {
            let history = self.config_template.scrollback_limit.min(20_000);
            let commands = vec![
                format!("capture-pane -p -e -C -J -a -q -t {pane_id}"),
                format!("capture-pane -p -e -C -J -S -{history} -t {pane_id}"),
                format!("display-message -p -t {pane_id} '{MODE_FORMAT}'"),
                format!("capture-pane -p -P -C -t {pane_id}"),
            ];
            if let Err(error) = self.client.request(
                commands,
                ClientPurpose::RestorePane {
                    pane: pane_id.clone(),
                    generation: self.generation,
                },
            ) {
                self.set_error(error);
                if let Some(entry) = self.panes.get_mut(&pane_id) {
                    entry.restore_requested = false;
                }
            }
        }
        let active_pane = windows
            .iter()
            .find(|window| window.id == active_window)
            .map(|window| window.active_pane.clone())
            .unwrap_or_default();
        let previous_active = self.view.as_ref().map(|view| view.active_pane.clone());
        if previous_active.as_deref() != Some(active_pane.as_str()) {
            self.focus_pending = true;
        }
        self.view = Some(TmuxSnapshot {
            windows,
            active_window,
            active_pane,
            connected: true,
            error: None,
        });
        self.finish_refresh(now);
    }

    fn restore_pane(&mut self, pane_id: &str, results: BatchResults, now: Instant) {
        let mut results = results.into_iter();
        let (Some(saved), Some(screen), Some(state), Some(pending)) = (
            results.next(),
            results.next(),
            results.next(),
            results.next(),
        ) else {
            if let Some(entry) = self.panes.get_mut(pane_id) {
                entry.restore_requested = false;
            }
            return;
        };
        let state_line = state
            .first()
            .map(|line| String::from_utf8_lossy(line).into_owned())
            .unwrap_or_default();
        let values: Vec<i64> = state_line
            .split(',')
            .map(|value| value.trim().parse::<i64>().unwrap_or(0))
            .collect();
        let mode = |index: usize| values.get(index).copied().unwrap_or(0);
        let Some(entry) = self.panes.get_mut(pane_id) else {
            return;
        };
        if mode(18) > 0 && mode(19) > 0 {
            set_pane_grid(
                &mut entry.runtime,
                mode(18).clamp(1, u16::MAX as i64) as u16,
                mode(19).clamp(1, u16::MAX as i64) as u16,
            );
        }
        let mut seq: Vec<u8> = Vec::new();
        let write_lines = |lines: &[Vec<u8>], seq: &mut Vec<u8>| {
            for (index, line) in lines.iter().enumerate() {
                seq.extend_from_slice(&tmux_bytes(line));
                if index + 1 < lines.len() {
                    seq.extend_from_slice(b"\r\n");
                }
            }
        };
        let dec = |number: i64, enabled: i64| {
            format!("\x1b[?{number}{}", if enabled != 0 { 'h' } else { 'l' })
        };
        seq.extend_from_slice(b"\x1bc");
        if mode(2) != 0 {
            write_lines(&saved, &mut seq);
            seq.extend_from_slice(
                format!("\x1b[{};{}H\x1b[?1049h\x1b[H", mode(17) + 1, mode(16) + 1).as_bytes(),
            );
        }
        write_lines(&screen, &mut seq);
        let mut modes = String::from("\x1b[0m");
        modes.push_str(&format!(
            "\x1b[{};{}r\x1b[{};{}H",
            mode(13) + 1,
            mode(14) + 1,
            mode(1) + 1,
            mode(0) + 1
        ));
        modes.push_str(&dec(25, mode(3)));
        modes.push_str(&dec(1, mode(5)));
        modes.push_str(&dec(7, mode(15)));
        modes.push_str(if mode(6) != 0 { "\x1b=" } else { "\x1b>" });
        modes.push_str(&format!("\x1b[4{}]", if mode(4) != 0 { 'h' } else { 'l' }));
        modes.push_str(&dec(1000, mode(7)));
        modes.push_str(&dec(1002, mode(8)));
        modes.push_str(&dec(1003, mode(9)));
        modes.push_str(&dec(1005, mode(10)));
        modes.push_str(&dec(1006, mode(11)));
        modes.push_str(&dec(2004, mode(12)));
        seq.extend_from_slice(modes.as_bytes());
        let secs = monotonic_secs(now);
        entry.runtime.terminal_mut().advance_with_time(&seq, secs);
        for line in pending {
            let bytes = tmux_bytes(&line);
            let fed = entry.stream.feed(&bytes);
            entry.runtime.terminal_mut().advance_with_time(&fed, secs);
        }
        entry.ready = true;
        entry.restore_requested = false;
        pump_pane_runtime(&mut entry.runtime);
    }

    fn send_command(&mut self, command: String) {
        if let Err(error) = self.client.request(vec![command], ClientPurpose::Other) {
            self.set_error(error);
        }
        self.flush_outbox();
    }

    pub fn select_window(&mut self, id: &str) {
        if !valid_tmux_id(id, '@') {
            return;
        }
        let Some(view) = self.view.as_ref() else {
            return;
        };
        let Some(window) = view.windows.iter().find(|window| window.id == id) else {
            return;
        };
        let active_pane = window.active_pane.clone();
        let connected = view.connected;
        if let Some(view) = self.view.as_mut() {
            view.active_window = id.to_string();
            view.active_pane = active_pane;
        }
        if connected {
            self.send_command(format!("select-window -t {id}"));
        }
        self.focus_pending = true;
    }

    pub fn select_pane(&mut self, id: &str) {
        if !valid_tmux_id(id, '%') || !self.panes.contains_key(id) {
            return;
        }
        let Some(view) = self.view.as_ref() else {
            return;
        };
        if view.active_pane == id {
            return;
        }
        let connected = view.connected;
        let active_window = view.active_window.clone();
        if let Some(view) = self.view.as_mut() {
            view.active_pane = id.to_string();
            for window in view.windows.iter_mut() {
                if window.id == active_window {
                    window.active_pane = id.to_string();
                }
            }
        }
        if connected {
            self.send_command(format!("select-pane -t {id}"));
        }
        self.focus_pending = true;
    }

    pub fn new_window(&mut self) {
        self.send_command("new-window".into());
        self.focus_pending = true;
    }

    pub fn split_right(&mut self) {
        let Some(pane) = self.active_pane().map(str::to_string) else {
            return;
        };
        if !valid_tmux_id(&pane, '%') {
            return;
        }
        self.send_command(format!("split-window -h -t {pane}"));
        self.focus_pending = true;
    }

    pub fn split_down(&mut self) {
        let Some(pane) = self.active_pane().map(str::to_string) else {
            return;
        };
        if !valid_tmux_id(&pane, '%') {
            return;
        }
        self.send_command(format!("split-window -v -t {pane}"));
        self.focus_pending = true;
    }

    pub fn close_pane(&mut self) {
        let Some(pane) = self.active_pane().map(str::to_string) else {
            return;
        };
        if !valid_tmux_id(&pane, '%') {
            return;
        }
        self.send_command(format!("kill-pane -t {pane}"));
    }

    pub fn detach(&mut self) {
        self.send_command("detach-client".into());
    }

    pub fn resize_pane(&mut self, pane: &str, direction: TmuxDirection, delta: i32) {
        if !valid_tmux_id(pane, '%') || delta == 0 {
            return;
        }
        let flag = match (direction, delta > 0) {
            (TmuxDirection::Row, true) => "R",
            (TmuxDirection::Row, false) => "L",
            (TmuxDirection::Column, true) => "D",
            (TmuxDirection::Column, false) => "U",
        };
        let cells = delta.unsigned_abs();
        self.send_command(format!("resize-pane -t {pane} -{flag} {cells}"));
    }

    /// Sends text to a single pane as literal bytes.
    pub fn write_pane_bytes(&mut self, pane: &str, bytes: &[u8]) {
        if !self.panes.contains_key(pane) {
            return;
        }
        match send_keys_commands(pane, bytes) {
            Ok(commands) => {
                for command in commands {
                    if let Err(error) = self.client.request(vec![command], ClientPurpose::Other) {
                        self.set_error(error);
                        break;
                    }
                }
                self.flush_outbox();
            }
            Err(error) => self.set_error(error),
        }
    }

    /// Sends text to the active pane; other session-level writers use this.
    pub fn write_active_text(&mut self, text: &str) {
        let Some(pane) = self.view.as_ref().and_then(|view| {
            (view.connected && !view.active_pane.is_empty()).then(|| view.active_pane.clone())
        }) else {
            return;
        };
        self.write_pane_bytes(&pane, text.as_bytes());
    }

    pub fn connection_closed(&mut self) {
        self.generation += 1;
        self.client.stop();
        self.refresh_at = None;
        self.refreshing = false;
        self.dirty = false;
        if let Some(view) = self.view.as_mut() {
            view.connected = false;
        }
    }

    /// Protocol or framing failure: stop issuing commands and show the error.
    pub fn fail(&mut self, message: &str) {
        self.client.stop();
        self.set_error(message.to_string());
    }
}

fn unescape_window_name(name: &str) -> String {
    let mut output = String::with_capacity(name.len());
    let mut chars = name.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(next) = chars.next() {
                output.push(next);
            }
        } else {
            output.push(ch);
        }
    }
    output
}

fn set_pane_grid(runtime: &mut TerminalRuntime<TmuxPaneInput>, cols: u16, rows: u16) {
    let cols = cols.max(1);
    let rows = rows.max(1);
    runtime.config_mut().scale_mode = ScaleMode::AutoScaleToFit { cols, rows };
    let snapshot = runtime.terminal().active_snapshot();
    if snapshot.cols != cols || snapshot.rows != rows {
        runtime.terminal_mut().resize(cols, rows);
    }
}

fn pump_pane_runtime(runtime: &mut TerminalRuntime<TmuxPaneInput>) {
    let outgoing = runtime.terminal_mut().drain_outgoing();
    if !outgoing.is_empty() {
        let _ = runtime.input_mut().write_bytes(&outgoing);
    }
    let _ = runtime.terminal_mut().drain_events();
}

#[derive(Default)]
pub struct TmuxUiResponse {
    pub clicked: bool,
    pub focused: bool,
    pub reconnect: bool,
    pub close_pane_request: Option<(String, String)>,
}

struct Divider {
    direction: TmuxDirection,
    rect: egui::Rect,
    target: String,
}

fn collect_dividers(
    node: &TmuxLayout,
    root: &TmuxLayout,
    content: egui::Rect,
    out: &mut Vec<Divider>,
) {
    let Some(direction) = node.direction else {
        return;
    };
    let row = direction == TmuxDirection::Row;
    for (index, child) in node.children.iter().enumerate() {
        collect_dividers(child, root, content, out);
        if index + 1 == node.children.len() {
            continue;
        }
        let x = if row { child.x + child.cols } else { node.x };
        let y = if row { node.y } else { child.y + child.rows };
        let root_cols = root.cols.max(1) as f32;
        let root_rows = root.rows.max(1) as f32;
        let left = content.left() + content.width() * x as f32 / root_cols;
        let top = content.top() + content.height() * y as f32 / root_rows;
        let width = if row {
            content.width() / root_cols
        } else {
            content.width() * node.cols as f32 / root_cols
        };
        let height = if row {
            content.height() * node.rows as f32 / root_rows
        } else {
            content.height() / root_rows
        };
        let Some(target) = tmux_leaves(child)
            .first()
            .and_then(|leaf| leaf.pane.clone())
        else {
            continue;
        };
        out.push(Divider {
            direction,
            rect: egui::Rect::from_min_size(
                egui::pos2(left, top),
                egui::vec2(width.max(1.0), height.max(1.0)),
            ),
            target,
        });
    }
}

fn icon_text(icon: char) -> egui::RichText {
    egui::RichText::new(icon)
        .family(egui::FontFamily::Name(theme::ICON_FONT.into()))
        .size(14.0)
}

/// Draws the tmux workspace for one session: toolbar with tmux windows and
/// actions, then the pane grid of the active window.
pub fn render_workspace(
    ui: &mut Ui,
    session: &mut TmuxSession,
    palette: &Palette,
    focused: bool,
    refocus: bool,
    split_right_hint: &str,
    split_down_hint: &str,
) -> TmuxUiResponse {
    let mut response = TmuxUiResponse::default();
    let Some(view) = session.snapshot().cloned() else {
        return response;
    };
    let available = ui.available_rect_before_wrap();
    if available.width() <= 2.0 || available.height() <= 2.0 {
        return response;
    }
    let toolbar_height = 34.0_f32;
    let toolbar_rect =
        egui::Rect::from_min_size(available.min, egui::vec2(available.width(), toolbar_height));
    ui.painter()
        .rect_filled(toolbar_rect, 0.0, palette.panel_alt);
    ui.painter().line_segment(
        [
            egui::pos2(toolbar_rect.left(), toolbar_rect.bottom() - 0.5),
            egui::pos2(toolbar_rect.right(), toolbar_rect.bottom() - 0.5),
        ],
        egui::Stroke::new(1.0, palette.border),
    );

    let window = view
        .windows
        .iter()
        .find(|window| window.id == view.active_window);
    let ready = view.connected && window.is_some();
    let actions_width = 240.0_f32.min((toolbar_rect.width() * 0.5).max(120.0));
    let actions_rect = egui::Rect::from_min_max(
        egui::pos2(toolbar_rect.right() - actions_width, toolbar_rect.top()),
        toolbar_rect.max,
    );
    let tabs_rect = egui::Rect::from_min_max(
        egui::pos2(toolbar_rect.left() + 48.0, toolbar_rect.top()),
        egui::pos2(actions_rect.left() - 4.0, toolbar_rect.bottom()),
    );

    {
        let mut bar = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(toolbar_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        bar.set_clip_rect(toolbar_rect);
        bar.add_space(8.0);
        bar.label(
            egui::RichText::new("tmux")
                .strong()
                .size(12.0)
                .color(palette.dim),
        );
    }
    if tabs_rect.width() > 4.0 {
        let mut tabs_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(tabs_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        tabs_ui.set_clip_rect(tabs_rect);
        egui::ScrollArea::horizontal()
            .id_salt(("tmux-windows", &session.session_id))
            .auto_shrink([true, true])
            .show(&mut tabs_ui, |ui| {
                ui.horizontal(|ui| {
                    for item in &view.windows {
                        let label = if item.name.is_empty() {
                            item.id.clone()
                        } else {
                            item.name.clone()
                        };
                        let selected = item.id == view.active_window;
                        if ui.selectable_label(selected, label).clicked() {
                            session.select_window(&item.id);
                        }
                    }
                });
            });
    }
    {
        let mut actions = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(actions_rect)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        actions.set_clip_rect(actions_rect);
        actions.add_space(4.0);
        if !view.connected && actions.button(i18n::tr("Reconnect")).clicked() {
            response.reconnect = true;
        }
        if actions
            .add_enabled(view.connected, egui::Button::new(i18n::tr("Detach")))
            .clicked()
        {
            session.detach();
        }
        if actions
            .add_enabled(
                ready,
                egui::Button::new(icon_text(icons::CLOSE)).frame(false),
            )
            .on_hover_text(i18n::tr("Close tmux Pane"))
            .clicked()
            && ready
        {
            response.close_pane_request =
                Some((session.session_id.clone(), view.active_pane.clone()));
        }
        let down_hint = if split_down_hint.is_empty() {
            i18n::tr("Split Down")
        } else {
            format!("{} ({split_down_hint})", i18n::tr("Split Down"))
        };
        if actions
            .add_enabled(
                ready,
                egui::Button::new(icon_text(icons::ARROW_DOWN)).frame(false),
            )
            .on_hover_text(format!(
                "{} — {down_hint}",
                i18n::tr("Split tmux Pane Down")
            ))
            .clicked()
        {
            session.split_down();
        }
        let right_hint = if split_right_hint.is_empty() {
            i18n::tr("Split Right")
        } else {
            format!("{} ({split_right_hint})", i18n::tr("Split Right"))
        };
        if actions
            .add_enabled(
                ready,
                egui::Button::new(icon_text(icons::ARROW_UP)).frame(false),
            )
            .on_hover_text(format!(
                "{} — {right_hint}",
                i18n::tr("Split tmux Pane Right")
            ))
            .clicked()
        {
            session.split_right();
        }
        if actions
            .add_enabled(ready, egui::Button::new(icon_text(icons::ADD)).frame(false))
            .on_hover_text(i18n::tr("New tmux Window"))
            .clicked()
        {
            session.new_window();
        }
    }

    let mut content_top = toolbar_rect.bottom();
    if let Some(error) = &view.error {
        let error_rect = egui::Rect::from_min_size(
            egui::pos2(available.left(), content_top),
            egui::vec2(available.width(), 24.0),
        );
        ui.painter()
            .rect_filled(error_rect, 0.0, theme::tint(palette.red, 26));
        let painter = ui.painter_at(error_rect);
        painter.text(
            egui::pos2(error_rect.left() + 8.0, error_rect.center().y),
            egui::Align2::LEFT_CENTER,
            error,
            egui::FontId::proportional(11.0),
            palette.red,
        );
        content_top += 24.0;
    }
    if !view.connected {
        let notice_rect = egui::Rect::from_min_size(
            egui::pos2(available.left(), content_top),
            egui::vec2(available.width(), 24.0),
        );
        ui.painter()
            .rect_filled(notice_rect, 0.0, palette.panel_alt);
        let painter = ui.painter_at(notice_rect);
        painter.text(
            egui::pos2(notice_rect.left() + 8.0, notice_rect.center().y),
            egui::Align2::LEFT_CENTER,
            i18n::tr(
                "Connection closed. Reconnect, then run tmux -CC attach to restore this workspace.",
            ),
            egui::FontId::proportional(11.0),
            palette.dim,
        );
        content_top += 24.0;
    }
    let content =
        egui::Rect::from_min_max(egui::pos2(available.left(), content_top), available.max);
    if content.width() <= 2.0 || content.height() <= 2.0 {
        return response;
    }
    let Some(active_window) = window else {
        ui.painter().rect_filled(content, 0.0, palette.terminal);
        ui.painter().text(
            content.center(),
            egui::Align2::CENTER_CENTER,
            i18n::tr("Loading tmux windows…"),
            egui::FontId::proportional(12.0),
            palette.faint,
        );
        return response;
    };

    let mut clicked_pane: Option<String> = None;
    let active_window_id = active_window.id.clone();
    let active_pane_id = view.active_pane.clone();
    for item in &view.windows {
        let visible_leaves: Vec<TmuxLayout> =
            tmux_leaves(&item.layout).into_iter().cloned().collect();
        let full_leaves: Vec<TmuxLayout> = tmux_leaves(&item.full_layout)
            .into_iter()
            .cloned()
            .collect();
        let base_cols = item.layout.cols.max(1) as f32;
        let base_rows = item.layout.rows.max(1) as f32;
        for full_leaf in full_leaves {
            let visible = visible_leaves
                .iter()
                .find(|leaf| leaf.pane == full_leaf.pane);
            let leaf = visible.unwrap_or(&full_leaf);
            let Some(pane_id) = leaf.pane.clone() else {
                continue;
            };
            let shown = item.id == active_window_id && visible.is_some();
            let left = content.left() + content.width() * leaf.x as f32 / base_cols;
            let top = content.top() + content.height() * leaf.y as f32 / base_rows;
            let width = content.width() * leaf.cols as f32 / base_cols;
            let height = content.height() * leaf.rows as f32 / base_rows;
            let pane_rect = egui::Rect::from_min_size(
                egui::pos2(left, top),
                egui::vec2(width.max(1.0), height.max(1.0)),
            )
            .intersect(content);
            if shown {
                if let Some(pane) = session.panes.get_mut(&pane_id) {
                    let shown_focused = focused && pane_id == active_pane_id;
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(pane_rect)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    child.set_clip_rect(pane_rect.intersect(ui.clip_rect()));
                    let light = (u32::from(palette.terminal.r()) * 299
                        + u32::from(palette.terminal.g()) * 587
                        + u32::from(palette.terminal.b()) * 114)
                        / 1000
                        > 128;
                    crate::semantic::apply_to_terminal(pane.runtime.terminal_mut(), light);
                    let terminal = pane.runtime.show(&mut child);
                    if refocus && shown_focused {
                        terminal.response.request_focus();
                    }
                    if shown_focused && terminal.response.has_focus() {
                        response.focused = true;
                    }
                    if terminal.response.hovered()
                        && ui.input(|input| input.pointer.primary_pressed())
                    {
                        response.clicked = true;
                        clicked_pane = Some(pane_id.clone());
                    }
                    if terminal.response.clicked() {
                        clicked_pane = Some(pane_id.clone());
                    }
                }
            } else if let Some(pane) = session.panes.get_mut(&pane_id) {
                pump_pane_runtime(&mut pane.runtime);
            }
            if shown && pane_id == active_pane_id {
                ui.painter().rect_stroke(
                    pane_rect.shrink(0.5),
                    0.0,
                    egui::Stroke::new(1.0, palette.accent),
                    egui::StrokeKind::Inside,
                );
            }
        }
    }
    if let Some(pane_id) = clicked_pane {
        session.select_pane(&pane_id);
    }

    // Dividers are overlays; pane terminals keep their order and scrollback.
    let mut dividers = Vec::new();
    collect_dividers(
        &active_window.layout,
        &active_window.layout,
        content,
        &mut dividers,
    );
    for divider in dividers {
        let row = divider.direction == TmuxDirection::Row;
        let hit = if row {
            egui::Rect::from_min_max(
                egui::pos2(divider.rect.left() - 3.5, content.top()),
                egui::pos2(divider.rect.left() + 3.5, content.bottom()),
            )
        } else {
            egui::Rect::from_min_max(
                egui::pos2(content.left(), divider.rect.top() - 3.5),
                egui::pos2(content.right(), divider.rect.top() + 3.5),
            )
        };
        let id = ui
            .scope_id()
            .with(("tmux-divider", &divider.target, row, &active_window_id));
        let drag = ui.interact(hit, id, egui::Sense::drag());
        let color = if drag.hovered() || drag.dragged() {
            palette.accent
        } else {
            palette.border
        };
        if row {
            ui.painter().rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(divider.rect.left() - 0.5, content.top()),
                    egui::vec2(1.0, content.height()),
                ),
                0.0,
                color,
            );
        } else {
            ui.painter().rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(content.left(), divider.rect.top() - 0.5),
                    egui::vec2(content.width(), 1.0),
                ),
                0.0,
                color,
            );
        }
        if drag.hovered() || drag.dragged() {
            ui.ctx().set_cursor_icon(if row {
                egui::CursorIcon::ResizeHorizontal
            } else {
                egui::CursorIcon::ResizeVertical
            });
        }
        if drag.dragged() {
            let delta = drag.drag_delta();
            let delta_px = if row { delta.x } else { delta.y };
            let total = if row {
                content.width()
            } else {
                content.height()
            };
            let cells_total = if row {
                active_window.layout.cols
            } else {
                active_window.layout.rows
            } as f32;
            if total > 0.0 {
                let key = format!("{}:{}", divider.target, if row { "row" } else { "column" });
                let accumulated = session.resize_remainders.entry(key).or_insert(0.0);
                *accumulated += delta_px * cells_total / total;
                let whole = accumulated.trunc();
                *accumulated -= whole;
                if whole != 0.0 {
                    let direction = divider.direction;
                    let target = divider.target.clone();
                    session.resize_pane(&target, direction, whole as i32);
                }
            }
        }
    }
    response
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::terminal::QueueHost;

    fn make_session() -> TmuxSession {
        let (tx, _rx) = crate::terminal::event_channel();
        let ctx = egui::Context::default();
        let host = Arc::new(QueueHost {
            queues: Arc::new(Mutex::new(Vec::new())),
            ctx,
            ui: tx.clone(),
        });
        let remote = Arc::new(crate::app::RemoteBridge(tx));
        let service = Arc::new(edgeterm_core::AppService::new(host, remote));
        let config = TerminalConfig {
            scrollback_limit: 1_000,
            ..Default::default()
        };
        TmuxSession::new(service, "session-1".into(), config)
    }

    fn feed(session: &mut TmuxSession, lines: &[&str], now: Instant) {
        for line in lines {
            session.on_line(line.as_bytes(), now);
        }
    }

    #[test]
    fn control_mode_round_trip_restores_pane_and_streams_output() {
        let mut session = make_session();
        let now = Instant::now();
        session.start(now);
        session.tick(now + Duration::from_millis(30));
        feed(
            &mut session,
            &[
                "%begin 1 1 1",
                "@1\t1\tabcd,80x24,0,0,0\tabcd,80x24,0,0,0\t%0\tdev box",
                "%end 1 1 1",
            ],
            now,
        );
        let view = session.snapshot().expect("snapshot after list-windows");
        assert!(
            view.error.is_none(),
            "unexpected tmux error: {:?}",
            view.error
        );
        assert_eq!(view.windows.len(), 1);
        assert_eq!(view.windows[0].name, "dev box");
        assert_eq!(view.windows[0].active_pane, "%0");
        assert_eq!(view.active_window, "@1");
        assert!(session.panes.contains_key("%0"));
        assert!(!session.panes["%0"].ready);

        let modes = "5,3,0,1,0,0,0,0,0,0,0,0,1,0,23,1,0,0,80,24";
        feed(
            &mut session,
            &[
                "%begin 2 1 1",
                "%end 2 1 1",
                "%begin 2 2 1",
                "%output %0 restored\\015\\012line",
                "%end 2 2 1",
                "%begin 2 3 1",
                modes,
                "%end 2 3 1",
                "%begin 2 4 1",
                "%end 2 4 1",
            ],
            now,
        );
        assert!(session.panes["%0"].ready);
        let snapshot = session.panes["%0"].runtime.terminal().active_snapshot();
        assert!(
            snapshot
                .line_text(0)
                .is_some_and(|line| line.contains("restored"))
        );
        assert!(
            snapshot
                .line_text(1)
                .is_some_and(|line| line.contains("line"))
        );

        feed(&mut session, &["%output %0 live"], now);
        let snapshot = session.panes["%0"].runtime.terminal().active_snapshot();
        assert!(
            snapshot
                .line_text(3)
                .is_some_and(|line| line.contains("live"))
        );

        feed(
            &mut session,
            &["%begin 3 1 1", "%output %0 ignored", "%error 3 1 1"],
            now,
        );
        assert!(session.snapshot().unwrap().error.is_some());
    }

    #[test]
    fn layout_notification_rescales_known_panes_and_requests_refresh() {
        let mut session = make_session();
        let now = Instant::now();
        session.start(now);
        session.tick(now + Duration::from_millis(30));
        feed(
            &mut session,
            &[
                "%begin 1 1 1",
                "@1\t1\tabcd,80x24,0,0,0\tabcd,80x24,0,0,0\t%0\tdev",
                "%end 1 1 1",
                "%layout-change @1 abcd,39x24,0,0,0 abcd,80x24,0,0{39x24,0,0,0,40x24,40,0,1}",
            ],
            now,
        );
        assert!(session.has_timer());
        let snapshot = session.panes["%0"].runtime.terminal().active_snapshot();
        assert_eq!((snapshot.cols, snapshot.rows), (39, 24));
    }
}

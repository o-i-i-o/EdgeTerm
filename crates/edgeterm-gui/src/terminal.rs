//! Byte queues, encoding and hidden-tab pumping for native terminals.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use crossbeam_channel::{Receiver, Sender, bounded};
use edgeterm_core::session::{EventSink, ProgressSink, TransferProgress};
use egui::Context;
use egui_xterm::{TerminalInput, TerminalIoError, TerminalRuntime, TerminalSize};
use encoding_rs::{Decoder, Encoding};
use parking_lot::{Condvar, Mutex};

use crate::UiEvent;
use crate::tmux_protocol::{TmuxEventQueue, TmuxQueueEvent, TmuxStream, TmuxStreamEvent};
use crate::xmodem::{XmodemBlockSize, XmodemNotice, XmodemTransfer};
use crate::zmodem::ZmodemController;

const QUEUE_CAPACITY: usize = 8 * 1024 * 1024;

pub type QueueMap = Arc<Mutex<Vec<(String, Arc<RawQueue>)>>>;

pub struct RawQueue {
    bytes: Mutex<VecDeque<u8>>,
    ready: Condvar,
    closed: Mutex<bool>,
}

impl RawQueue {
    fn push(&self, bytes: &[u8]) {
        let mut queue = self.bytes.lock();
        while queue.len() + bytes.len() > QUEUE_CAPACITY && !*self.closed.lock() {
            self.ready.wait(&mut queue);
        }
        if *self.closed.lock() {
            return;
        }
        queue.extend(bytes);
        self.ready.notify_all();
    }

    fn pop(&self, out: &mut [u8]) -> usize {
        let mut queue = self.bytes.lock();
        let n = out.len().min(queue.len());
        for slot in &mut out[..n] {
            *slot = queue.pop_front().unwrap_or_default();
        }
        drop(queue);
        if n > 0 {
            self.ready.notify_all();
        }
        n
    }

    fn close(&self) {
        *self.closed.lock() = true;
        self.ready.notify_all();
    }
}

/// Routes output directly to the tab's byte queue, not through the UI event channel.
#[derive(Clone)]
pub struct QueueHost {
    pub queues: QueueMap,
    pub ctx: Context,
    pub ui: Sender<UiEvent>,
}

impl QueueHost {
    pub fn queue(&self, id: &str) -> Option<Arc<RawQueue>> {
        self.queues
            .lock()
            .iter()
            .find(|(known, _)| known == id)
            .map(|(_, queue)| queue.clone())
    }

    pub fn register(&self, id: &str) -> Arc<RawQueue> {
        let queue = Arc::new(RawQueue {
            bytes: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
            closed: Mutex::new(false),
        });
        self.queues.lock().retain(|(known, _)| known != id);
        self.queues.lock().push((id.into(), queue.clone()));
        queue
    }

    pub fn unregister(&self, id: &str) {
        if let Some((_, queue)) = self
            .queues
            .lock()
            .iter()
            .find(|(known, _)| known == id)
            .cloned()
        {
            queue.close();
        }
        self.queues.lock().retain(|(known, _)| known != id);
    }
}

impl EventSink for QueueHost {
    fn output(&self, id: &str, bytes: &[u8]) {
        if let Some(queue) = self.queue(id) {
            queue.push(bytes);
        }
        self.ctx.request_repaint();
    }

    fn state(&self, id: &str, state: &str, message: Option<String>) {
        let _ = self.ui.send(UiEvent::SessionState {
            id: id.into(),
            state: state.into(),
            message,
        });
        self.ctx.request_repaint();
    }

    fn auth_prompt(&self, prompt: &edgeterm_core::model::AuthPrompt) -> bool {
        self.ui.send(UiEvent::AuthPrompt(prompt.clone())).is_ok()
    }
}

pub struct SessionInput {
    id: String,
    service: Arc<edgeterm_core::AppService>,
    raw: Arc<RawQueue>,
    decoder: Decoder,
    decoded: VecDeque<u8>,
    pending_input: VecDeque<u8>,
    xmodem: Option<XmodemTransfer>,
    zmodem: ZmodemController,
    pending_raw: VecDeque<u8>,
    transfer_notices: Vec<XmodemNotice>,
    closed: bool,
    tmux_stream: TmuxStream,
    tmux_sink: Option<TmuxEventQueue>,
}

impl SessionInput {
    pub fn new(
        id: String,
        service: Arc<edgeterm_core::AppService>,
        raw: Arc<RawQueue>,
        encoding: &'static Encoding,
    ) -> Self {
        let zmodem = ZmodemController::new(id.clone(), service.clone());
        Self {
            id,
            service,
            raw,
            decoder: encoding.new_decoder_without_bom_handling(),
            decoded: VecDeque::new(),
            pending_input: VecDeque::new(),
            xmodem: None,
            zmodem,
            pending_raw: VecDeque::new(),
            transfer_notices: Vec::new(),
            closed: false,
            tmux_stream: TmuxStream::new(),
            tmux_sink: None,
        }
    }

    /// Routes raw session output through a tmux control-mode framer, queueing
    /// protocol events for the UI thread while ordinary bytes still decode
    /// for the base terminal.
    pub fn set_tmux_sink(&mut self, sink: TmuxEventQueue) {
        self.tmux_sink = Some(sink);
    }

    pub fn tmux_stream_active(&self) -> bool {
        self.tmux_stream.active
    }

    pub fn start_xmodem_send(
        &mut self,
        path: PathBuf,
        block_size: XmodemBlockSize,
    ) -> Result<(), String> {
        if self.has_xmodem_transfer() {
            return Err(crate::i18n::tr("A file transfer is already running."));
        }
        let transfer =
            XmodemTransfer::start_send(self.service.clone(), self.id.clone(), path, block_size)?;
        self.xmodem = Some(transfer);
        Ok(())
    }

    pub fn start_xmodem_receive(&mut self, path: PathBuf) -> Result<(), String> {
        if self.has_xmodem_transfer() {
            return Err(crate::i18n::tr("A file transfer is already running."));
        }
        let transfer = XmodemTransfer::start_receive(self.service.clone(), self.id.clone(), path)?;
        self.xmodem = Some(transfer);
        Ok(())
    }

    pub fn cancel_xmodem(&mut self) {
        if let Some(transfer) = &self.xmodem {
            transfer.cancel(true);
        }
        self.zmodem.cancel();
    }

    pub fn abandon_xmodem(&mut self) {
        if let Some(transfer) = self.xmodem.take() {
            transfer.cancel(false);
        }
        self.zmodem.session_ended();
        self.pending_raw.clear();
    }

    pub fn has_xmodem_transfer(&self) -> bool {
        self.xmodem
            .as_ref()
            .is_some_and(|transfer| !transfer.is_finished())
            || self.zmodem.has_transfer()
    }

    pub fn take_xmodem_notices(&mut self) -> Vec<XmodemNotice> {
        self.poll_xmodem();
        self.poll_zmodem();
        std::mem::take(&mut self.transfer_notices)
    }

    fn poll_zmodem(&mut self) {
        self.transfer_notices.extend(self.zmodem.take_notices());
    }

    fn poll_xmodem(&mut self) {
        if let Some(transfer) = &mut self.xmodem {
            self.transfer_notices.extend(transfer.poll_notices());
            if transfer.is_finished() {
                if let Some(leftover) = transfer.take_leftover() {
                    self.pending_raw.extend(leftover);
                }
                self.xmodem = None;
            }
        }
    }

    /// Reuses this input for a reconnected session under the same id.
    pub fn reconnect(
        &mut self,
        service: Arc<edgeterm_core::AppService>,
        raw: Arc<RawQueue>,
        encoding: &'static Encoding,
        size: TerminalSize,
    ) {
        self.abandon_xmodem();
        self.transfer_notices.clear();
        self.service = service;
        self.zmodem = ZmodemController::new(self.id.clone(), self.service.clone());
        self.raw = raw;
        self.decoder = encoding.new_decoder_without_bom_handling();
        self.decoded.clear();
        self.pending_input.clear();
        self.closed = false;
        self.tmux_stream.reset();
        if size.cols > 0 && size.rows > 0 {
            let _ = TerminalInput::resize(self, size);
        }
    }

    fn flush_input(&mut self) {
        if self.pending_input.is_empty() {
            return;
        }
        let bytes: Vec<u8> = self.pending_input.iter().copied().collect();
        let Ok(text) = std::str::from_utf8(&bytes) else {
            self.pending_input.clear();
            return;
        };
        match self.service.write_text(&self.id, text) {
            Ok(()) => self.pending_input.clear(),
            Err(error)
                if error.kind() == edgeterm_core::error::ErrorKind::Retry
                    || error.message().contains("is not open") => {}
            Err(_) => {
                self.pending_input.clear();
                self.closed = true;
            }
        }
    }

    fn decode_more(&mut self) {
        let mut raw = [0_u8; 16 * 1024];
        let n = if !self.pending_raw.is_empty() {
            let n = self.pending_raw.len().min(raw.len());
            for slot in &mut raw[..n] {
                *slot = self.pending_raw.pop_front().unwrap_or_default();
            }
            n
        } else if let Some(transfer) = &self.xmodem {
            let mut count = 0;
            for _ in 0..16 {
                let n = self.raw.pop(&mut raw);
                if n == 0 {
                    break;
                }
                transfer.feed(&raw[..n]);
                count += n;
                if n < raw.len() {
                    break;
                }
            }
            if count == 0 {
                return;
            }
            self.poll_xmodem();
            return;
        } else {
            let n = self.raw.pop(&mut raw);
            if n == 0 {
                return;
            }
            n
        };
        let visible = self.zmodem.feed(&raw[..n]);
        if visible.is_empty() {
            return;
        }
        let mut plain: Vec<u8> = Vec::new();
        if self.tmux_sink.is_some() {
            for event in self.tmux_stream.feed(&visible) {
                match event {
                    TmuxStreamEvent::Data(bytes) => plain.extend_from_slice(&bytes),
                    TmuxStreamEvent::Start
                    | TmuxStreamEvent::Line(_)
                    | TmuxStreamEvent::End
                    | TmuxStreamEvent::Error(_) => {
                        if let Some(sink) = &self.tmux_sink {
                            sink.lock().push_back(TmuxQueueEvent {
                                session_id: self.id.clone(),
                                event,
                            });
                        }
                    }
                }
            }
        } else {
            plain.extend_from_slice(&visible);
        }
        if plain.is_empty() {
            return;
        }
        let mut out = vec![0_u8; plain.len() * 4 + 32];
        let (result, read, written, _) = self.decoder.decode_to_utf8(&plain, &mut out, false);
        let _ = (result, read);
        self.decoded.extend(&out[..written]);
    }
}

impl TerminalInput for SessionInput {
    fn poll_read(&mut self, buf: &mut [u8]) -> Result<usize, TerminalIoError> {
        self.flush_input();
        self.poll_xmodem();
        self.poll_zmodem();
        if self.decoded.is_empty() {
            self.decode_more();
        }
        let n = buf.len().min(self.decoded.len());
        for slot in &mut buf[..n] {
            *slot = self.decoded.pop_front().unwrap_or_default();
        }
        Ok(n)
    }

    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), TerminalIoError> {
        if self.has_xmodem_transfer() {
            return Ok(());
        }
        self.pending_input.extend(bytes);
        self.flush_input();
        Ok(())
    }

    fn resize(&mut self, size: TerminalSize) -> Result<(), TerminalIoError> {
        self.service
            .resize(&self.id, size.cols, size.rows)
            .map_err(|error| TerminalIoError::message(error.to_string()))
    }

    fn is_closed(&self) -> bool {
        self.closed
    }
}

pub type Runtime = TerminalRuntime<SessionInput>;

pub fn pump_hidden(runtime: &mut Runtime, now: f64) {
    let mut input = [0_u8; 65_536];
    let mut bytes = Vec::new();
    for _ in 0..16 {
        match runtime.input_mut().poll_read(&mut input) {
            Ok(0) => break,
            Ok(n) => bytes.extend_from_slice(&input[..n]),
            Err(error) if error.is_closed() => break,
            Err(_) => break,
        }
    }
    if !bytes.is_empty() {
        runtime.terminal_mut().advance_with_time(&bytes, now);
    }
    let outgoing = runtime.terminal_mut().drain_outgoing();
    if !outgoing.is_empty() {
        let _ = runtime.input_mut().write_bytes(&outgoing);
    }
    let _ = runtime.terminal_mut().drain_events();
}

/// Pumps the base terminal while tmux owns input: bytes still reach the
/// screen, but the terminal's replies are dropped instead of sent to the
/// control-mode transport.
pub fn pump_hidden_locked(runtime: &mut Runtime, now: f64) {
    let mut input = [0_u8; 65_536];
    let mut bytes = Vec::new();
    for _ in 0..16 {
        match runtime.input_mut().poll_read(&mut input) {
            Ok(0) => break,
            Ok(n) => bytes.extend_from_slice(&input[..n]),
            Err(_) => break,
        }
    }
    if !bytes.is_empty() {
        runtime.terminal_mut().advance_with_time(&bytes, now);
    }
    let _ = runtime.terminal_mut().drain_outgoing();
    let _ = runtime.terminal_mut().drain_events();
}

pub struct UiProgress {
    tx: Sender<UiEvent>,
    transfer: String,
    name: String,
}

impl UiProgress {
    pub fn new(tx: Sender<UiEvent>, transfer: String, name: String) -> Self {
        Self { tx, transfer, name }
    }
}

impl ProgressSink for UiProgress {
    fn send(&self, progress: TransferProgress) {
        let _ = self.tx.send(UiEvent::TransferProgress {
            id: self.transfer.clone(),
            transferred: progress.transferred,
            total: progress.total,
            name: self.name.clone(),
        });
    }
}

pub fn event_channel() -> (Sender<UiEvent>, Receiver<UiEvent>) {
    bounded(4096)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue() -> Arc<RawQueue> {
        Arc::new(RawQueue {
            bytes: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
            closed: Mutex::new(false),
        })
    }

    #[test]
    fn gbk_multibyte_character_survives_split_reads() {
        let raw = queue();
        raw.push(&[b'A', 0xc4]);
        let mut decoder = encoding_rs::GBK.new_decoder_without_bom_handling();
        let mut decoded = VecDeque::new();
        let mut decode = |raw: &[u8], decoded: &mut VecDeque<u8>, last: bool| {
            let mut out = [0_u8; 64];
            let (_, _, written, _) = decoder.decode_to_utf8(raw, &mut out, last);
            decoded.extend(&out[..written]);
        };
        let mut first = [0_u8; 8];
        let n = raw.pop(&mut first);
        decode(&first[..n], &mut decoded, false);
        assert_eq!(
            decoded.pop_front(),
            Some(b'A'),
            "ASCII is emitted immediately"
        );
        assert!(decoded.is_empty(), "lead byte must remain pending");
        raw.push(&[0xe3, b'B']);
        let n = raw.pop(&mut first);
        decode(&first[..n], &mut decoded, false);
        let text: Vec<u8> = decoded.drain(..).collect();
        assert_eq!(std::str::from_utf8(&text).ok(), Some("你B"));
    }

    #[test]
    fn consumed_output_wakes_a_blocked_producer() {
        let raw = queue();
        let filler = vec![0_u8; QUEUE_CAPACITY];
        raw.push(&filler);
        let producer = {
            let raw = raw.clone();
            std::thread::spawn(move || raw.push(b"x"))
        };
        let mut out = vec![0_u8; QUEUE_CAPACITY];
        assert_eq!(raw.pop(&mut out), QUEUE_CAPACITY);
        producer.join().expect("producer should be woken");
        assert_eq!(raw.pop(&mut out[..1]), 1);
    }
}

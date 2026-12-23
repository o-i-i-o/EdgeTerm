//! ZMODEM file transfer over a terminal session.
//!
//! A per-session controller watches ordinary output for the hex
//! `ZRQINIT` / `ZRINIT` headers that open a ZMODEM session. Once one is
//! recognized the controller owns the byte stream until the session ends:
//! incoming bytes feed the protocol state machine, outgoing bytes go back to
//! the session, and file I/O streams through the bounded bridge in
//! `transfer.rs`. The protocol itself is the `zmodem2` state machine; this
//! module supplies transport, timers, dialogs and notices.

use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use zmodem2::{Action, Event, FileInfo, Position, Receiver, Sender};

use edgeterm_core::app::{AppService, runtime};

use crate::transfer::{
    BufferedFileWriter, ChunkedFileReader, TransferEvent, TransferNoticeKind, format_bytes,
    format_progress,
};

/// `**`, ZDLE, 'B', then the first hex digit of the header type.
const MARKER: &[u8] = b"**\x18B";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ZmodemRole {
    Receive,
    Send,
}

enum ZmodemInput {
    Bytes(Vec<u8>),
    Cancel,
    SessionEnded,
}

struct ActiveZmodem {
    id: u64,
    input: async_channel::Sender<ZmodemInput>,
}

struct ZmodemInner {
    active: Option<ActiveZmodem>,
    pending: Vec<u8>,
    next_id: u64,
    disposed: bool,
}

#[derive(Clone)]
pub struct ZmodemController {
    session_id: String,
    service: Arc<AppService>,
    events: async_channel::Sender<TransferEvent>,
    inner: Arc<Mutex<ZmodemInner>>,
}

impl ZmodemController {
    pub fn new(
        service: Arc<AppService>,
        session_id: String,
        events: async_channel::Sender<TransferEvent>,
    ) -> Self {
        Self {
            session_id,
            service,
            events,
            inner: Arc::new(Mutex::new(ZmodemInner {
                active: None,
                pending: Vec::new(),
                next_id: 0,
                disposed: false,
            })),
        }
    }

    pub fn is_active(&self) -> bool {
        self.inner.lock().active.is_some()
    }

    /// Watches ordinary output and returns the bytes that belong to the
    /// terminal. While a session is active every byte is consumed by it.
    pub fn consume(&self, bytes: &[u8]) -> Vec<u8> {
        let mut inner = self.inner.lock();
        if inner.disposed {
            return bytes.to_vec();
        }
        let active_tx = inner.active.as_ref().map(|active| active.input.clone());
        if let Some(tx) = active_tx {
            match tx.try_send(ZmodemInput::Bytes(bytes.to_vec())) {
                Ok(()) => return Vec::new(),
                Err(_) => inner.active = None,
            }
        }
        let mut out = Vec::new();
        inner.pending.extend_from_slice(bytes);
        loop {
            let Some(pos) = find_subslice(&inner.pending, MARKER) else {
                let keep = longest_pattern_suffix(&inner.pending);
                let emit = inner.pending.len() - keep;
                out.extend(inner.pending.drain(..emit));
                break;
            };
            if pos > 0 {
                out.extend(inner.pending.drain(..pos));
            }
            if inner.pending.len() < MARKER.len() + 2 {
                break;
            }
            let high = inner.pending[4];
            let low = inner.pending[5];
            let role = match (high, low) {
                (b'0', b'0') => Some(ZmodemRole::Receive),
                (b'0', b'1') => Some(ZmodemRole::Send),
                _ => None,
            };
            if let Some(role) = role {
                let initial = std::mem::take(&mut inner.pending);
                self.start_session(&mut inner, role, initial);
                break;
            }
            out.push(inner.pending.remove(0));
        }
        out
    }

    pub fn cancel(&self) -> bool {
        let tx = self
            .inner
            .lock()
            .active
            .as_ref()
            .map(|active| active.input.clone());
        let Some(tx) = tx else {
            return false;
        };
        tx.try_send(ZmodemInput::Cancel).is_ok()
    }

    pub fn session_ended(&self) {
        let tx = self
            .inner
            .lock()
            .active
            .as_ref()
            .map(|active| active.input.clone());
        if let Some(tx) = tx {
            let _ = tx.try_send(ZmodemInput::SessionEnded);
        }
    }

    pub fn dispose(&self) {
        let tx = {
            let mut inner = self.inner.lock();
            inner.disposed = true;
            inner.pending.clear();
            inner.active.as_ref().map(|active| active.input.clone())
        };
        if let Some(tx) = tx {
            let _ = tx.try_send(ZmodemInput::SessionEnded);
        }
    }

    fn start_session(&self, inner: &mut ZmodemInner, role: ZmodemRole, initial: Vec<u8>) {
        let (tx, rx) = async_channel::unbounded();
        inner.next_id += 1;
        let id = inner.next_id;
        inner.active = Some(ActiveZmodem { id, input: tx });
        let controller = self.clone();
        let inner_arc = self.inner.clone();
        runtime().spawn(async move {
            controller.clone().run_session(role, initial, rx).await;
            if let Some(active) = inner_arc.lock().active.as_ref()
                && active.id == id
            {
                inner_arc.lock().active = None;
            }
            controller.close_dialog();
            let _ = controller.events.try_send(TransferEvent::SessionChanged {
                session_id: controller.session_id.clone(),
            });
        });
    }

    async fn run_session(
        self,
        role: ZmodemRole,
        initial: Vec<u8>,
        rx: async_channel::Receiver<ZmodemInput>,
    ) {
        match role {
            ZmodemRole::Receive => self.run_receive(initial, rx).await,
            ZmodemRole::Send => self.run_send(initial, rx).await,
        }
    }

    fn report(&self, message: String, kind: TransferNoticeKind) {
        let _ = self.events.try_send(TransferEvent::Notice {
            session_id: self.session_id.clone(),
            message,
            kind,
        });
    }

    fn close_dialog(&self) {
        let _ = self.events.try_send(TransferEvent::CloseTransferDialog {
            session_id: self.session_id.clone(),
        });
    }

    async fn write_wire(&self, bytes: Vec<u8>) -> Result<(), String> {
        self.service
            .write_session_bytes(&self.session_id, bytes)
            .await
            .map_err(|error| error.to_string())
    }

    async fn flush_out(&self, out: &mut Vec<u8>) -> Result<(), String> {
        if out.is_empty() {
            return Ok(());
        }
        let bytes = std::mem::take(out);
        self.write_wire(bytes).await
    }

    #[allow(unused_assignments)]
    async fn run_send(self, initial: Vec<u8>, rx: async_channel::Receiver<ZmodemInput>) {
        let mut sender = match Sender::new() {
            Ok(sender) => sender,
            Err(error) => {
                self.report(format!("ZMODEM failed: {error}"), TransferNoticeKind::Error);
                return;
            }
        };
        let mut pending_in = initial;
        let mut out = Vec::new();
        let mut files: Vec<SendFile> = Vec::new();
        let mut files_selected = false;
        let mut next_file = 0usize;
        let mut current: Option<usize> = None;
        let mut sent_count = 0usize;
        let mut canceled = false;
        let mut send_canceled = false;
        let mut ended = false;
        let mut failed = false;
        let mut last_report: Option<Instant> = None;

        loop {
            match sender_step(&mut sender) {
                SenderStep::Wire(bytes) => {
                    out.extend_from_slice(&bytes);
                    if out.len() >= 64 * 1024
                        && let Err(error) = self.flush_out(&mut out).await
                    {
                        self.report(format!("ZMODEM failed: {error}"), TransferNoticeKind::Error);
                        failed = true;
                        break;
                    }
                }
                SenderStep::ReadFile { offset, max_len } => {
                    let Some(index) = current else {
                        self.report(
                            "ZMODEM failed: no file is being sent".into(),
                            TransferNoticeKind::Error,
                        );
                        failed = true;
                        self.abort_sender(&mut sender, &mut out).await;
                        break;
                    };
                    let (name, size, reader) = {
                        let file = &files[index];
                        (file.name.clone(), file.size, file.reader.clone())
                    };
                    let data = match reader.read(u64::from(offset), max_len).await {
                        Ok(data) => data,
                        Err(error) => {
                            self.report(
                                format!("ZMODEM failed: {error}"),
                                TransferNoticeKind::Error,
                            );
                            failed = true;
                            self.abort_sender(&mut sender, &mut out).await;
                            break;
                        }
                    };
                    if let Err(error) = sender.submit_file(&data) {
                        self.report(format!("ZMODEM failed: {error}"), TransferNoticeKind::Error);
                        failed = true;
                        self.abort_sender(&mut sender, &mut out).await;
                        break;
                    }
                    let sent = u64::from(offset) + data.len() as u64;
                    if sent >= size
                        || last_report.is_none_or(|at| at.elapsed() >= Duration::from_millis(50))
                    {
                        last_report = Some(Instant::now());
                        self.report(
                            format!(
                                "ZMODEM sending {name}: {}",
                                format_progress(sent, Some(size))
                            ),
                            TransferNoticeKind::Active,
                        );
                    }
                }
                SenderStep::FileCompleted => {
                    if let Err(error) = self.flush_out(&mut out).await {
                        self.report(format!("ZMODEM failed: {error}"), TransferNoticeKind::Error);
                        failed = true;
                        break;
                    }
                    if let Some(index) = current.take() {
                        let name = files[index].name.clone();
                        let size = files[index].size;
                        if sender.last_file_skipped() {
                            self.report(
                                format!("ZMODEM: peer skipped {name}"),
                                TransferNoticeKind::Active,
                            );
                        } else {
                            sent_count += 1;
                            self.report(
                                format!("ZMODEM sent {name} ({})", format_bytes(size)),
                                TransferNoticeKind::Active,
                            );
                        }
                    }
                    if next_file < files.len() {
                        let file = &files[next_file];
                        let info = FileInfo::new(
                            file.name.as_bytes(),
                            Some(Position::new(file.size as u32)),
                        );
                        if let Err(error) = sender.start_file(info) {
                            self.report(
                                format!("ZMODEM failed: {error}"),
                                TransferNoticeKind::Error,
                            );
                            failed = true;
                            self.abort_sender(&mut sender, &mut out).await;
                            break;
                        }
                        current = Some(next_file);
                        next_file += 1;
                        last_report = None;
                    } else if let Err(error) = sender.finish() {
                        self.report(format!("ZMODEM failed: {error}"), TransferNoticeKind::Error);
                        failed = true;
                        self.abort_sender(&mut sender, &mut out).await;
                        break;
                    }
                }
                SenderStep::SessionCompleted => {
                    if let Err(error) = self.flush_out(&mut out).await {
                        self.report(format!("ZMODEM failed: {error}"), TransferNoticeKind::Error);
                    }
                    if send_canceled {
                        self.report("ZMODEM: send canceled".into(), TransferNoticeKind::Success);
                    } else if !failed && !ended && !canceled {
                        self.report(
                            format!(
                                "ZMODEM: sent {sent_count} file{}",
                                if sent_count == 1 { "" } else { "s" }
                            ),
                            TransferNoticeKind::Success,
                        );
                    }
                    break;
                }
                SenderStep::Aborted => {
                    if let Err(error) = self.flush_out(&mut out).await {
                        self.report(format!("ZMODEM failed: {error}"), TransferNoticeKind::Error);
                    }
                    if canceled {
                        self.report(
                            "ZMODEM: transfer canceled".into(),
                            TransferNoticeKind::Success,
                        );
                    } else if !failed && !ended {
                        self.report(
                            "ZMODEM failed: the other side canceled the transfer".into(),
                            TransferNoticeKind::Error,
                        );
                    }
                    break;
                }
                SenderStep::Idle => {
                    if let Err(error) = self.flush_out(&mut out).await {
                        self.report(format!("ZMODEM failed: {error}"), TransferNoticeKind::Error);
                        failed = true;
                        break;
                    }
                    if !files_selected {
                        files_selected = true;
                        self.report(
                            "ZMODEM: choose files to send…".into(),
                            TransferNoticeKind::Active,
                        );
                        match self.ask_send_files(&rx, &mut pending_in).await {
                            AskResult::Value(paths) => {
                                if paths.is_empty() {
                                    send_canceled = true;
                                    if let Err(error) = sender.finish() {
                                        self.report(
                                            format!("ZMODEM failed: {error}"),
                                            TransferNoticeKind::Error,
                                        );
                                        failed = true;
                                        self.abort_sender(&mut sender, &mut out).await;
                                        break;
                                    }
                                } else {
                                    let mut problem = None;
                                    for path in &paths {
                                        match self.service.zmodem_file_info(path).await {
                                            Ok(info) => {
                                                if info.size > u32::MAX as u64 {
                                                    problem = Some(format!(
                                                        "{} is too large for ZMODEM",
                                                        info.name
                                                    ));
                                                    break;
                                                }
                                                files.push(SendFile {
                                                    name: info.name,
                                                    size: info.size,
                                                    reader: Arc::new(ChunkedFileReader::new(
                                                        self.service.clone(),
                                                        path.clone(),
                                                        info.size,
                                                    )),
                                                });
                                            }
                                            Err(error) => {
                                                problem = Some(error.to_string());
                                                break;
                                            }
                                        }
                                    }
                                    if let Some(problem) = problem {
                                        self.report(
                                            format!("ZMODEM failed: {problem}"),
                                            TransferNoticeKind::Error,
                                        );
                                        failed = true;
                                        self.abort_sender(&mut sender, &mut out).await;
                                        break;
                                    }
                                    let file = &files[0];
                                    let info = FileInfo::new(
                                        file.name.as_bytes(),
                                        Some(Position::new(file.size as u32)),
                                    );
                                    if let Err(error) = sender.start_file(info) {
                                        self.report(
                                            format!("ZMODEM failed: {error}"),
                                            TransferNoticeKind::Error,
                                        );
                                        failed = true;
                                        self.abort_sender(&mut sender, &mut out).await;
                                        break;
                                    }
                                    current = Some(0);
                                    next_file = 1;
                                }
                            }
                            AskResult::Cancel => {
                                self.report(
                                    "ZMODEM: transfer canceled".into(),
                                    TransferNoticeKind::Success,
                                );
                                self.abort_sender(&mut sender, &mut out).await;
                                break;
                            }
                            AskResult::Ended => {
                                self.abort_sender(&mut sender, &mut out).await;
                                break;
                            }
                        }
                    }
                    if !pending_in.is_empty() {
                        match sender.submit_wire(&pending_in) {
                            Ok(0) => {}
                            Ok(consumed) => {
                                pending_in.drain(..consumed);
                                continue;
                            }
                            Err(error) => {
                                self.report(
                                    format!("ZMODEM failed: {error}"),
                                    TransferNoticeKind::Error,
                                );
                                failed = true;
                                self.abort_sender(&mut sender, &mut out).await;
                                break;
                            }
                        }
                    }
                    tokio::select! {
                        message = rx.recv() => match message {
                            Ok(ZmodemInput::Bytes(bytes)) => pending_in.extend_from_slice(&bytes),
                            Ok(ZmodemInput::Cancel) => {
                                canceled = true;
                                sender.abort();
                            }
                            Ok(ZmodemInput::SessionEnded) => {
                                ended = true;
                                sender.abort();
                            }
                            Err(_) => {
                                ended = true;
                                break;
                            }
                        },
                        _ = tokio::time::sleep(Duration::from_millis(1000)) => {
                            let _ = sender.timeout();
                        }
                    }
                }
                SenderStep::Other => {}
            }
        }
    }

    async fn abort_sender(&self, sender: &mut Sender, out: &mut Vec<u8>) {
        sender.abort();
        while let SenderStep::Wire(bytes) = sender_step(sender) {
            out.extend_from_slice(&bytes);
        }
        let _ = self.flush_out(out).await;
    }

    #[allow(unused_assignments)]
    async fn run_receive(self, initial: Vec<u8>, rx: async_channel::Receiver<ZmodemInput>) {
        let mut receiver = match Receiver::new() {
            Ok(receiver) => receiver,
            Err(error) => {
                self.report(format!("ZMODEM failed: {error}"), TransferNoticeKind::Error);
                return;
            }
        };
        receiver.set_manual_file_accept(true);
        self.report(
            "ZMODEM: waiting for a file offer…".into(),
            TransferNoticeKind::Active,
        );
        let mut pending_in = initial;
        let mut out = Vec::new();
        let mut writer: Option<BufferedFileWriter> = None;
        let mut current_name = String::new();
        let mut current_size: Option<u64> = None;
        let mut received_count = 0usize;
        let mut canceled = false;
        let mut ended = false;
        let mut failed = false;
        let mut last_report: Option<Instant> = None;
        let mut last_bytes = 0u64;

        loop {
            match receiver_step(&mut receiver) {
                ReceiverStep::Wire(bytes) => {
                    out.extend_from_slice(&bytes);
                    if out.len() >= 64 * 1024
                        && let Err(error) = self.flush_out(&mut out).await
                    {
                        self.report(format!("ZMODEM failed: {error}"), TransferNoticeKind::Error);
                        failed = true;
                        break;
                    }
                }
                ReceiverStep::WriteFile(bytes) => {
                    let len = bytes.len();
                    if let Some(active_writer) = writer.as_mut() {
                        if let Err(error) = active_writer.push(&bytes).await {
                            self.report(
                                format!("ZMODEM failed: {error}"),
                                TransferNoticeKind::Error,
                            );
                            failed = true;
                            self.abort_receiver(&mut receiver, &mut out).await;
                            break;
                        }
                        let written = active_writer.written();
                        if written != last_bytes
                            && (Some(written) == current_size
                                || last_report
                                    .is_none_or(|at| at.elapsed() >= Duration::from_millis(50)))
                        {
                            last_bytes = written;
                            last_report = Some(Instant::now());
                            self.report(
                                format!(
                                    "ZMODEM receiving {current_name}: {}",
                                    format_progress(written, current_size)
                                ),
                                TransferNoticeKind::Active,
                            );
                        }
                    }
                    if let Err(error) = receiver.file_written(len) {
                        self.report(format!("ZMODEM failed: {error}"), TransferNoticeKind::Error);
                        failed = true;
                        self.abort_receiver(&mut receiver, &mut out).await;
                        break;
                    }
                }
                ReceiverStep::FileStarted { name, size } => {
                    if let Err(error) = self.flush_out(&mut out).await {
                        self.report(format!("ZMODEM failed: {error}"), TransferNoticeKind::Error);
                        failed = true;
                        break;
                    }
                    let safe = safe_offered_name(&name);
                    self.report(
                        format!(
                            "ZMODEM: {safe} offered{}",
                            size.map(|bytes| format!(" ({})", format_bytes(bytes)))
                                .unwrap_or_default()
                        ),
                        TransferNoticeKind::Active,
                    );
                    match self.ask_offer(&safe, size, &rx, &mut pending_in).await {
                        AskResult::Value(Some(path)) => {
                            if let Err(error) = self.service.zmodem_create_file(&path).await {
                                self.report(
                                    format!("ZMODEM failed: {error}"),
                                    TransferNoticeKind::Error,
                                );
                                failed = true;
                                self.abort_receiver(&mut receiver, &mut out).await;
                                break;
                            }
                            writer = Some(BufferedFileWriter::new(self.service.clone(), path));
                            current_name = safe;
                            current_size = size;
                            last_report = None;
                            last_bytes = 0;
                            if let Err(error) = receiver.accept_file_at(0) {
                                self.report(
                                    format!("ZMODEM failed: {error}"),
                                    TransferNoticeKind::Error,
                                );
                                failed = true;
                                self.abort_receiver(&mut receiver, &mut out).await;
                                break;
                            }
                        }
                        AskResult::Value(None) => {
                            if let Err(error) = receiver.skip_file() {
                                self.report(
                                    format!("ZMODEM failed: {error}"),
                                    TransferNoticeKind::Error,
                                );
                                failed = true;
                                self.abort_receiver(&mut receiver, &mut out).await;
                                break;
                            }
                            self.report(
                                format!("ZMODEM: skipped {safe}"),
                                TransferNoticeKind::Active,
                            );
                        }
                        AskResult::Cancel => {
                            self.report(
                                "ZMODEM: transfer canceled".into(),
                                TransferNoticeKind::Success,
                            );
                            self.abort_receiver(&mut receiver, &mut out).await;
                            break;
                        }
                        AskResult::Ended => {
                            self.abort_receiver(&mut receiver, &mut out).await;
                            break;
                        }
                    }
                }
                ReceiverStep::FileCompleted => {
                    if let Err(error) = self.flush_out(&mut out).await {
                        self.report(format!("ZMODEM failed: {error}"), TransferNoticeKind::Error);
                        failed = true;
                        break;
                    }
                    if let Some(mut active_writer) = writer.take() {
                        match active_writer.finish().await {
                            Ok(size) => {
                                received_count += 1;
                                self.report(
                                    format!(
                                        "ZMODEM received {current_name} ({})",
                                        format_bytes(size)
                                    ),
                                    TransferNoticeKind::Active,
                                );
                            }
                            Err(error) => {
                                self.report(
                                    format!("ZMODEM failed: {error}"),
                                    TransferNoticeKind::Error,
                                );
                                failed = true;
                                self.abort_receiver(&mut receiver, &mut out).await;
                                break;
                            }
                        }
                    }
                }
                ReceiverStep::SessionCompleted => {
                    if let Err(error) = self.flush_out(&mut out).await {
                        self.report(format!("ZMODEM failed: {error}"), TransferNoticeKind::Error);
                        failed = true;
                    }
                    if canceled {
                        self.report(
                            "ZMODEM: transfer canceled".into(),
                            TransferNoticeKind::Success,
                        );
                    } else if !failed && !ended {
                        self.report(
                            if received_count > 0 {
                                format!(
                                    "ZMODEM: received {received_count} file{}",
                                    if received_count == 1 { "" } else { "s" }
                                )
                            } else {
                                "ZMODEM: receive session ended".into()
                            },
                            TransferNoticeKind::Success,
                        );
                    }
                    break;
                }
                ReceiverStep::Aborted => {
                    if let Err(error) = self.flush_out(&mut out).await {
                        self.report(format!("ZMODEM failed: {error}"), TransferNoticeKind::Error);
                    }
                    if canceled {
                        self.report(
                            "ZMODEM: transfer canceled".into(),
                            TransferNoticeKind::Success,
                        );
                    } else if !failed && !ended {
                        self.report(
                            "ZMODEM: receive session ended".into(),
                            TransferNoticeKind::Success,
                        );
                    }
                    break;
                }
                ReceiverStep::Idle => {
                    if let Err(error) = self.flush_out(&mut out).await {
                        self.report(format!("ZMODEM failed: {error}"), TransferNoticeKind::Error);
                        failed = true;
                        self.abort_receiver(&mut receiver, &mut out).await;
                        break;
                    }
                    if !pending_in.is_empty() {
                        match receiver.submit_wire(&pending_in) {
                            Ok(0) => {}
                            Ok(consumed) => {
                                pending_in.drain(..consumed);
                                continue;
                            }
                            Err(error) => {
                                self.report(
                                    format!("ZMODEM failed: {error}"),
                                    TransferNoticeKind::Error,
                                );
                                failed = true;
                                self.abort_receiver(&mut receiver, &mut out).await;
                                break;
                            }
                        }
                    }
                    tokio::select! {
                        message = rx.recv() => match message {
                            Ok(ZmodemInput::Bytes(bytes)) => pending_in.extend_from_slice(&bytes),
                            Ok(ZmodemInput::Cancel) => {
                                canceled = true;
                                let _ = receiver.abort();
                            }
                            Ok(ZmodemInput::SessionEnded) => {
                                ended = true;
                                let _ = receiver.abort();
                            }
                            Err(_) => {
                                ended = true;
                                break;
                            }
                        },
                        _ = tokio::time::sleep(Duration::from_millis(1000)) => {
                            let _ = receiver.timeout();
                        }
                    }
                }
                ReceiverStep::Other => {}
            }
        }
    }

    async fn abort_receiver(&self, receiver: &mut Receiver, out: &mut Vec<u8>) {
        let _ = receiver.abort();
        while let ReceiverStep::Wire(bytes) = receiver_step(receiver) {
            out.extend_from_slice(&bytes);
        }
        let _ = self.flush_out(out).await;
    }

    async fn ask_send_files(
        &self,
        rx: &async_channel::Receiver<ZmodemInput>,
        pending_in: &mut Vec<u8>,
    ) -> AskResult<Vec<String>> {
        let (respond, decision) = async_channel::unbounded();
        let _ = self.events.try_send(TransferEvent::ZmodemPickFiles {
            session_id: self.session_id.clone(),
            respond,
        });
        loop {
            tokio::select! {
                answer = decision.recv() => {
                    return match answer {
                        Ok(paths) => AskResult::Value(paths),
                        Err(_) => AskResult::Value(Vec::new()),
                    };
                }
                message = rx.recv() => match message {
                    Ok(ZmodemInput::Bytes(bytes)) => pending_in.extend_from_slice(&bytes),
                    Ok(ZmodemInput::Cancel) => {
                        self.close_dialog();
                        return AskResult::Cancel;
                    }
                    Ok(ZmodemInput::SessionEnded) => {
                        self.close_dialog();
                        return AskResult::Ended;
                    }
                    Err(_) => {
                        self.close_dialog();
                        return AskResult::Ended;
                    }
                },
            }
        }
    }

    async fn ask_offer(
        &self,
        name: &str,
        size: Option<u64>,
        rx: &async_channel::Receiver<ZmodemInput>,
        pending_in: &mut Vec<u8>,
    ) -> AskResult<Option<String>> {
        let (respond, decision) = async_channel::unbounded();
        let _ = self.events.try_send(TransferEvent::ZmodemOffer {
            session_id: self.session_id.clone(),
            name: name.to_string(),
            size,
            respond,
        });
        loop {
            tokio::select! {
                answer = decision.recv() => {
                    return match answer {
                        Ok(path) => AskResult::Value(path),
                        Err(_) => AskResult::Value(None),
                    };
                }
                message = rx.recv() => match message {
                    Ok(ZmodemInput::Bytes(bytes)) => pending_in.extend_from_slice(&bytes),
                    Ok(ZmodemInput::Cancel) => {
                        self.close_dialog();
                        return AskResult::Cancel;
                    }
                    Ok(ZmodemInput::SessionEnded) => {
                        self.close_dialog();
                        return AskResult::Ended;
                    }
                    Err(_) => {
                        self.close_dialog();
                        return AskResult::Ended;
                    }
                },
            }
        }
    }
}

enum AskResult<T> {
    Value(T),
    Cancel,
    Ended,
}

struct SendFile {
    name: String,
    size: u64,
    reader: Arc<ChunkedFileReader>,
}

enum SenderStep {
    Wire(Vec<u8>),
    ReadFile { offset: u32, max_len: usize },
    FileCompleted,
    SessionCompleted,
    Aborted,
    Idle,
    Other,
}

fn sender_step(sender: &mut Sender) -> SenderStep {
    match sender.poll() {
        Action::WriteWire(bytes) => {
            let copied = bytes.to_vec();
            let len = copied.len();
            sender.wire_written(len);
            SenderStep::Wire(copied)
        }
        Action::ReadFile { offset, max_len } => SenderStep::ReadFile {
            offset: offset.get(),
            max_len,
        },
        Action::Event(event) => match event {
            Event::FileCompleted => SenderStep::FileCompleted,
            Event::SessionCompleted => SenderStep::SessionCompleted,
            Event::Aborted => SenderStep::Aborted,
            _ => SenderStep::Other,
        },
        Action::Idle => SenderStep::Idle,
        _ => SenderStep::Other,
    }
}

enum ReceiverStep {
    Wire(Vec<u8>),
    WriteFile(Vec<u8>),
    FileStarted { name: String, size: Option<u64> },
    FileCompleted,
    SessionCompleted,
    Aborted,
    Idle,
    Other,
}

fn receiver_step(receiver: &mut Receiver) -> ReceiverStep {
    match receiver.poll() {
        Action::WriteWire(bytes) => {
            let copied = bytes.to_vec();
            let len = copied.len();
            receiver.wire_written(len);
            ReceiverStep::Wire(copied)
        }
        Action::WriteFile(bytes) => ReceiverStep::WriteFile(bytes.to_vec()),
        Action::Event(event) => match event {
            Event::FileStarted(info) => ReceiverStep::FileStarted {
                name: String::from_utf8_lossy(info.name).into_owned(),
                size: info.size.map(|position| u64::from(position.get())),
            },
            Event::FileCompleted => ReceiverStep::FileCompleted,
            Event::SessionCompleted => ReceiverStep::SessionCompleted,
            Event::Aborted => ReceiverStep::Aborted,
            _ => ReceiverStep::Other,
        },
        Action::Idle => ReceiverStep::Idle,
        _ => ReceiverStep::Other,
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Length of the longest suffix of `pending` that could be the start of a
/// marker split across reads.
fn longest_pattern_suffix(pending: &[u8]) -> usize {
    for length in (1..MARKER.len()).rev() {
        if pending.len() >= length && &pending[pending.len() - length..] == &MARKER[..length] {
            return length;
        }
    }
    0
}

/// Makes an offered file name safe for a local save path.
pub fn safe_offered_name(offered: &str) -> String {
    let leaf = offered.rsplit(['/', '\\']).next().unwrap_or("");
    let mut safe: String = leaf
        .chars()
        .map(|ch| {
            if matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*')
                || (ch as u32) < 0x20
                || ch as u32 == 0x7f
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    safe = safe.trim().to_string();
    while safe.ends_with('.') || safe.ends_with(' ') {
        safe.pop();
    }
    let lower = safe.to_ascii_lowercase();
    let reserved = [
        "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
        "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
    ];
    if reserved
        .iter()
        .any(|name| lower == *name || lower.starts_with(&format!("{name}.")))
    {
        safe = format!("_{safe}");
    }
    if safe.is_empty() || safe == "." || safe == ".." {
        "zmodem-download".into()
    } else {
        safe
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_offered_names() {
        assert_eq!(safe_offered_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_offered_name("a<b>c:d.txt"), "a_b_c_d.txt");
        assert_eq!(safe_offered_name("name. . "), "name");
        assert_eq!(safe_offered_name("CON"), "_CON");
        assert_eq!(safe_offered_name("con.txt"), "_con.txt");
        assert_eq!(safe_offered_name(".."), "zmodem-download");
        assert_eq!(safe_offered_name(""), "zmodem-download");
        assert_eq!(safe_offered_name("report\x01.bin"), "report_.bin");
    }

    #[test]
    fn keeps_partial_markers_across_reads() {
        assert_eq!(longest_pattern_suffix(b"hello*"), 1);
        assert_eq!(longest_pattern_suffix(b"hello**"), 2);
        assert_eq!(longest_pattern_suffix(b"hello**\x18"), 3);
        assert_eq!(longest_pattern_suffix(b"hello"), 0);
        assert_eq!(find_subslice(b"ab**\x18B00", MARKER), Some(2));
    }
}

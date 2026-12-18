//! XMODEM, XMODEM-CRC and XMODEM-1K over a terminal session.
//!
//! Port of `src/xmodem.ts`. The protocol core is synchronous and generic over
//! a byte reader, a link and a file source/sink; a worker thread drives it for
//! the GUI, feeding raw session output through a channel and writing protocol
//! bytes through `AppService::write_binary`.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use edgeterm_core::AppService;
use edgeterm_core::error::ErrorKind;
use parking_lot::Mutex;

const SOH: u8 = 0x01;
const STX: u8 = 0x02;
const EOT: u8 = 0x04;
const ACK: u8 = 0x06;
const NAK: u8 = 0x15;
const CAN: u8 = 0x18;
/// `C`: the receiver asks for CRC-16 blocks (XMODEM-CRC / -1K).
const CRC_REQUEST: u8 = 0x43;
/// `G`: the receiver asks for YMODEM-G streaming, which has no ACKs.
const STREAMING_REQUEST: u8 = 0x47;
/// ^Z, the traditional padding of a short last block.
const PAD: u8 = 0x1a;
const BACKSPACE: u8 = 0x08;

/// Retry budget for a single block, and for the handshake, before giving up.
const MAX_ERRORS: u32 = 10;
/// `sx -k` sends the tail of a file in 128-byte blocks once no more than this
/// many bytes remain.
const SHORT_TAIL_BYTES: u64 = 896;
/// U-Boot wants three CANs; lrzsz sends eight, followed by backspaces.
const CANCEL_SEQUENCE: [u8; 16] = [
    CAN, CAN, CAN, CAN, CAN, CAN, CAN, CAN, BACKSPACE, BACKSPACE, BACKSPACE, BACKSPACE, BACKSPACE,
    BACKSPACE, BACKSPACE, BACKSPACE,
];

/// How many times a busy session write is retried before giving up.
const WRITE_RETRY_ATTEMPTS: u32 = 200;
const WRITE_RETRY_DELAY: Duration = Duration::from_millis(10);
const CANCEL_WRITE_ATTEMPTS: u32 = 20;
/// Longest slice spent blocked waiting on the inbox before checking cancel.
const WAIT_SLICE: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XmodemBlockSize {
    Xmodem128,
    Xmodem1K,
}

impl XmodemBlockSize {
    fn bytes(self) -> usize {
        match self {
            XmodemBlockSize::Xmodem128 => 128,
            XmodemBlockSize::Xmodem1K => 1024,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XmodemNoticeKind {
    Active,
    Success,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmodemNotice {
    pub message: String,
    pub kind: XmodemNoticeKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CheckMode {
    Crc,
    Checksum,
}

#[derive(Debug, Clone, Copy)]
struct Timing {
    /// Between the receiver's `C` requests, before it falls back to NAK.
    crc_request_ms: u64,
    /// How many `C` requests go unanswered before the fallback.
    crc_requests: u32,
    /// For the first byte of a block, and for the sender's ACK.
    block_ms: u64,
    /// Between the bytes of one block.
    inter_byte_ms: u64,
    /// Silence that ends a purge after a corrupted block.
    purge_quiet_ms: u64,
    /// Wait for a second check byte after the first block, which tells a CRC
    /// block (two) from a checksum block (one).
    crc_probe_ms: u64,
    /// How long the sender waits for a receiver to ask for the first block.
    handshake_ms: u64,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            crc_request_ms: 3_000,
            crc_requests: 3,
            block_ms: 10_000,
            inter_byte_ms: 2_000,
            purge_quiet_ms: 1_000,
            crc_probe_ms: 300,
            handshake_ms: 60_000,
        }
    }
}

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

/// CRC-16/XMODEM: polynomial 0x1021, no initial value, no reflection.
fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &byte in data {
        crc ^= (byte as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn checksum(data: &[u8]) -> u8 {
    let mut sum: u8 = 0;
    for &byte in data {
        sum = sum.wrapping_add(byte);
    }
    sum
}

/// One block: header, sequence, its complement, `size` data bytes (padded), check.
fn build_block(sequence: u8, data: &[u8], size: XmodemBlockSize, mode: CheckMode) -> Vec<u8> {
    let block_size = size.bytes();
    assert!(
        data.len() <= block_size,
        "{} bytes do not fit a {}-byte block",
        data.len(),
        block_size
    );
    let check_len = match mode {
        CheckMode::Crc => 2,
        CheckMode::Checksum => 1,
    };
    let mut block = vec![0u8; 3 + block_size + check_len];
    block[0] = if size == XmodemBlockSize::Xmodem1K {
        STX
    } else {
        SOH
    };
    block[1] = sequence;
    block[2] = !sequence;
    block[3..3 + data.len()].copy_from_slice(data);
    block[3 + data.len()..3 + block_size].fill(PAD);
    let body = &block[3..3 + block_size];
    match mode {
        CheckMode::Crc => {
            let crc = crc16(body);
            block[3 + block_size] = (crc >> 8) as u8;
            block[4 + block_size] = (crc & 0xff) as u8;
        }
        CheckMode::Checksum => {
            block[3 + block_size] = checksum(body);
        }
    }
    block
}

#[derive(Debug)]
enum ReadError {
    Timeout,
    Canceled(String),
}

trait Reader {
    fn available(&mut self) -> usize;
    fn drain(&mut self);
    fn take_all(&mut self) -> Vec<u8>;
    fn wait_for(&mut self, count: usize, timeout: Duration) -> Result<(), ReadError>;
    fn read(&mut self, count: usize, timeout: Duration) -> Result<Vec<u8>, ReadError>;
}

struct ChannelReader {
    rx: Receiver<Vec<u8>>,
    queue: VecDeque<u8>,
    cancel: Arc<AtomicU8>,
}

impl ChannelReader {
    fn new(rx: Receiver<Vec<u8>>, cancel: Arc<AtomicU8>) -> Self {
        Self {
            rx,
            queue: VecDeque::new(),
            cancel,
        }
    }

    fn take(&mut self, count: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            match self.queue.pop_front() {
                Some(byte) => out.push(byte),
                None => break,
            }
        }
        out
    }

    /// Moves anything already queued in the channel into the byte queue.
    fn absorb_pending(&mut self) {
        while let Ok(chunk) = self.rx.try_recv() {
            if !chunk.is_empty() {
                self.queue.extend(chunk);
            }
        }
    }
}

impl Reader for ChannelReader {
    fn available(&mut self) -> usize {
        self.absorb_pending();
        self.queue.len()
    }

    fn drain(&mut self) {
        self.queue.clear();
        while self.rx.try_recv().is_ok() {}
    }

    fn take_all(&mut self) -> Vec<u8> {
        self.queue.drain(..).collect()
    }

    fn wait_for(&mut self, count: usize, timeout: Duration) -> Result<(), ReadError> {
        let mut deadline = Instant::now() + timeout;
        loop {
            let flag = self.cancel.load(Ordering::Acquire);
            if flag != 0 {
                return Err(ReadError::Canceled(cancel_message(flag)));
            }
            if self.queue.len() >= count {
                return Ok(());
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(ReadError::Timeout);
            }
            let slice = remaining.min(WAIT_SLICE);
            match self.rx.recv_timeout(slice) {
                Ok(chunk) => {
                    if !chunk.is_empty() {
                        self.queue.extend(chunk);
                        deadline = Instant::now() + timeout;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(ReadError::Canceled("the session ended".into()));
                }
            }
        }
    }

    fn read(&mut self, count: usize, timeout: Duration) -> Result<Vec<u8>, ReadError> {
        self.wait_for(count, timeout)?;
        Ok(self.take(count))
    }
}

#[derive(Debug)]
enum LinkError {
    Canceled(String),
    Failed(String),
}

trait Link {
    fn send(&mut self, bytes: &[u8]) -> Result<(), LinkError>;
}

trait Source {
    fn size(&self) -> u64;
    fn read(&mut self, offset: u64, length: usize) -> Result<Vec<u8>, String>;
}

trait Sink {
    fn write(&mut self, bytes: &[u8]) -> Result<(), String>;
}

#[derive(Debug)]
enum ProtoError {
    /// This side gave up; the message is the notice shown to the user.
    Canceled(String),
    /// The other side sent CANs.
    PeerCanceled,
    /// A protocol, transport or local file failure.
    Local(String),
}

impl From<LinkError> for ProtoError {
    fn from(error: LinkError) -> Self {
        match error {
            LinkError::Canceled(message) => ProtoError::Canceled(message),
            LinkError::Failed(message) => ProtoError::Local(message),
        }
    }
}

fn cancel_message(flag: u8) -> String {
    match flag {
        2 => "transfer abandoned".into(),
        _ => "transfer canceled".into(),
    }
}

fn note_cancel(streak: &mut u32, byte: u8) -> Result<(), ProtoError> {
    if byte != CAN {
        *streak = 0;
        return Ok(());
    }
    *streak += 1;
    if *streak >= 2 {
        return Err(ProtoError::PeerCanceled);
    }
    Ok(())
}

fn purge<R: Reader>(inbox: &mut R, timing: &Timing) -> Result<(), ProtoError> {
    loop {
        inbox.drain();
        match inbox.wait_for(1, ms(timing.purge_quiet_ms)) {
            Ok(()) => {}
            Err(ReadError::Timeout) => return Ok(()),
            Err(ReadError::Canceled(message)) => return Err(ProtoError::Canceled(message)),
        }
    }
}

/// Waits for the receiver's opening request and returns the mode it asked for.
fn await_receiver<R: Reader>(inbox: &mut R, timing: &Timing) -> Result<CheckMode, ProtoError> {
    let deadline = Instant::now() + ms(timing.handshake_ms);
    let mut mode: Option<CheckMode> = None;
    let mut cancel_streak = 0u32;
    loop {
        let now = Instant::now();
        if now >= deadline && inbox.available() == 0 {
            return Err(ProtoError::Local(
                "no receiver asked for the file (start rx or the device's XMODEM receive first)"
                    .into(),
            ));
        }
        let remaining = deadline
            .saturating_duration_since(now)
            .max(Duration::from_millis(1));
        let byte = match inbox.read(1, remaining) {
            Ok(bytes) => bytes[0],
            Err(ReadError::Timeout) => {
                return Err(ProtoError::Local(
                    "no receiver asked for the file (start rx or the device's XMODEM receive first)"
                        .into(),
                ));
            }
            Err(ReadError::Canceled(message)) => return Err(ProtoError::Canceled(message)),
        };
        if byte == CRC_REQUEST {
            mode = Some(CheckMode::Crc);
        } else if byte == NAK {
            mode = Some(CheckMode::Checksum);
        } else if byte == STREAMING_REQUEST {
            return Err(ProtoError::Local(
                "the receiver asked for YMODEM-G streaming, which is not supported".into(),
            ));
        } else {
            note_cancel(&mut cancel_streak, byte)?;
        }
        if mode.is_some() && inbox.available() == 0 {
            break;
        }
    }
    match mode {
        Some(mode) => Ok(mode),
        None => Err(ProtoError::Local(
            "no receiver asked for the file (start rx or the device's XMODEM receive first)".into(),
        )),
    }
}

/// ACK, NAK, or None on timeout. A repeated `C` from a receiver still opening
/// counts as a NAK for the first block only; anything else is noise, apart
/// from CANs.
fn await_reply<R: Reader>(
    inbox: &mut R,
    first_block: bool,
    timing: &Timing,
) -> Result<Option<u8>, ProtoError> {
    let deadline = Instant::now() + ms(timing.block_ms);
    let mut cancel_streak = 0u32;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(None);
        }
        let byte = match inbox.read(1, remaining) {
            Ok(bytes) => bytes[0],
            Err(ReadError::Timeout) => return Ok(None),
            Err(ReadError::Canceled(message)) => return Err(ProtoError::Canceled(message)),
        };
        if byte == ACK || byte == NAK {
            return Ok(Some(byte));
        }
        if byte == CRC_REQUEST && first_block {
            return Ok(Some(NAK));
        }
        note_cancel(&mut cancel_streak, byte)?;
    }
}

/// Sends `packet` until the receiver acknowledges it.
fn deliver<R: Reader, L: Link>(
    inbox: &mut R,
    link: &mut L,
    packet: &[u8],
    first_block: bool,
    timing: &Timing,
) -> Result<(), ProtoError> {
    let mut errors = 0u32;
    loop {
        link.send(packet)?;
        let reply = await_reply(inbox, first_block, timing)?;
        if reply == Some(ACK) {
            return Ok(());
        }
        errors += 1;
        if errors >= MAX_ERRORS {
            let message = if reply.is_none() {
                "the receiver stopped responding"
            } else {
                "the receiver rejected the block too many times"
            };
            return Err(ProtoError::Local(message.into()));
        }
    }
}

fn send_protocol<R: Reader, L: Link, S: Source>(
    inbox: &mut R,
    link: &mut L,
    source: &mut S,
    block_size: XmodemBlockSize,
    timing: &Timing,
    on_progress: &mut dyn FnMut(u64),
) -> Result<(), ProtoError> {
    let mode = await_receiver(inbox, timing)?;
    // Plain (checksum) XMODEM predates 1K blocks; a receiver that asks for
    // checksums may not know the STX header.
    let preferred = if mode == CheckMode::Checksum {
        XmodemBlockSize::Xmodem128
    } else {
        block_size
    };
    let total = source.size();
    let mut offset = 0u64;
    let mut sequence: u8 = 1;
    while offset < total {
        let remaining = total - offset;
        let size = if preferred == XmodemBlockSize::Xmodem1K && remaining <= SHORT_TAIL_BYTES {
            XmodemBlockSize::Xmodem128
        } else {
            preferred
        };
        let data = source
            .read(offset, size.bytes())
            .map_err(ProtoError::Local)?;
        if data.is_empty() {
            return Err(ProtoError::Local(
                "the file ended before its reported size".into(),
            ));
        }
        let packet = build_block(sequence, &data, size, mode);
        deliver(inbox, link, &packet, sequence == 1, timing)?;
        offset += data.len() as u64;
        sequence = sequence.wrapping_add(1);
        on_progress(offset);
    }
    deliver(inbox, link, &[EOT], false, timing)?;
    Ok(())
}

fn receive_protocol<R: Reader, L: Link, S: Sink>(
    inbox: &mut R,
    link: &mut L,
    sink: &mut S,
    timing: &Timing,
    on_progress: &mut dyn FnMut(u64),
) -> Result<u64, ProtoError> {
    let mut mode: Option<CheckMode> = None;
    let mut handshake = CRC_REQUEST;
    let mut crc_requests = 0u32;
    let mut errors = 0u32;
    let mut expected: u8 = 1;
    let mut received = 0u64;
    // The byte to send before the next wait; None after ignored input.
    let mut request: Option<u8> = Some(handshake);
    let mut cancel_streak = 0u32;

    'outer: loop {
        if let Some(byte) = request {
            link.send(&[byte])?;
        }

        let timeout = if mode.is_none() && handshake == CRC_REQUEST {
            timing.crc_request_ms
        } else {
            timing.block_ms
        };
        let header = match inbox.read(1, ms(timeout)) {
            Ok(bytes) => bytes[0],
            Err(ReadError::Timeout) => {
                if mode.is_none() && handshake == CRC_REQUEST {
                    crc_requests += 1;
                    if crc_requests >= timing.crc_requests {
                        handshake = NAK;
                    }
                }
                errors += 1;
                if errors >= MAX_ERRORS {
                    let message = if mode.is_none() {
                        "no sender answered (start sx or the device's XMODEM send first)"
                    } else {
                        "the sender stopped responding"
                    };
                    return Err(ProtoError::Local(message.into()));
                }
                request = Some(if mode.is_none() { handshake } else { NAK });
                continue;
            }
            Err(ReadError::Canceled(message)) => return Err(ProtoError::Canceled(message)),
        };

        let size = if header == SOH {
            XmodemBlockSize::Xmodem128
        } else if header == STX {
            XmodemBlockSize::Xmodem1K
        } else if header == EOT {
            link.send(&[ACK])?;
            return Ok(received);
        } else {
            note_cancel(&mut cancel_streak, header)?;
            if mode.is_none() {
                // Echo of the command line, a banner: not the sender yet.
                request = None;
            } else {
                purge(inbox, timing)?;
                errors += 1;
                if errors >= MAX_ERRORS {
                    return Err(ProtoError::Local("too much line noise".into()));
                }
                request = Some(NAK);
            }
            continue;
        };
        cancel_streak = 0;

        // Sequence, complement, data and the first check byte; a CRC block
        // has a second one, which settles the mode on the first block.
        let block_len = size.bytes();
        let fixed = match inbox.read(2 + block_len + 1, ms(timing.inter_byte_ms)) {
            Ok(bytes) => bytes,
            Err(ReadError::Timeout) => {
                purge(inbox, timing)?;
                errors += 1;
                if errors >= MAX_ERRORS {
                    return Err(ProtoError::Local(
                        "the sender kept sending incomplete blocks".into(),
                    ));
                }
                request = Some(if mode.is_none() { handshake } else { NAK });
                continue 'outer;
            }
            Err(ReadError::Canceled(message)) => return Err(ProtoError::Canceled(message)),
        };
        let mut second_check: Option<u8> = None;
        if mode != Some(CheckMode::Checksum) {
            let probe = if mode == Some(CheckMode::Crc) {
                timing.inter_byte_ms
            } else {
                timing.crc_probe_ms
            };
            match inbox.read(1, ms(probe)) {
                Ok(bytes) => second_check = Some(bytes[0]),
                Err(ReadError::Timeout) => {
                    if mode == Some(CheckMode::Crc) {
                        purge(inbox, timing)?;
                        errors += 1;
                        if errors >= MAX_ERRORS {
                            return Err(ProtoError::Local(
                                "the sender kept sending incomplete blocks".into(),
                            ));
                        }
                        request = Some(NAK);
                        continue 'outer;
                    }
                }
                Err(ReadError::Canceled(message)) => return Err(ProtoError::Canceled(message)),
            }
        }

        let sequence = fixed[0];
        let data = &fixed[2..2 + block_len];
        let first_check = fixed[2 + block_len];
        let block_mode = if second_check.is_some() {
            CheckMode::Crc
        } else {
            CheckMode::Checksum
        };
        let valid = fixed[1] == !sequence
            && match block_mode {
                CheckMode::Crc => {
                    let expected_crc =
                        ((first_check as u16) << 8) | second_check.unwrap_or_default() as u16;
                    crc16(data) == expected_crc
                }
                CheckMode::Checksum => checksum(data) == first_check,
            };
        if !valid {
            purge(inbox, timing)?;
            errors += 1;
            if errors >= MAX_ERRORS {
                return Err(ProtoError::Local("too many corrupted blocks".into()));
            }
            request = Some(if mode.is_none() { handshake } else { NAK });
            continue;
        }
        if mode.is_none() {
            mode = Some(block_mode);
        }

        if sequence == expected {
            sink.write(data).map_err(ProtoError::Local)?;
            received += block_len as u64;
            expected = expected.wrapping_add(1);
            errors = 0;
            on_progress(received);
        } else if sequence == expected.wrapping_sub(1) && received > 0 {
            // Our ACK was lost and the sender repeated the block.
        } else if sequence == 0 && expected == 1 {
            return Err(ProtoError::Local(
                "the sender is using YMODEM (it sent a file header block); only XMODEM is supported"
                    .into(),
            ));
        } else {
            return Err(ProtoError::Local(format!(
                "block sequence error: expected {expected}, received {sequence}"
            )));
        }
        request = Some(ACK);
    }
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let units = ["KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64 / 1024.0;
    let mut index = 0usize;
    while index + 1 < units.len() && value >= 1024.0 {
        value /= 1024.0;
        index += 1;
    }
    let precision = if value >= 10.0 { 1 } else { 2 };
    format!("{:.*} {}", precision, value, units[index])
}

fn format_progress(transferred: u64, total: u64) -> String {
    if total == 0 {
        return format_bytes(transferred);
    }
    let percent = std::cmp::min(100, (transferred * 100) / total);
    format!(
        "{percent}% ({} / {})",
        format_bytes(transferred),
        format_bytes(total)
    )
}

fn push_notice(
    notices: &Arc<Mutex<Vec<XmodemNotice>>>,
    message: impl Into<String>,
    kind: XmodemNoticeKind,
) {
    notices.lock().push(XmodemNotice {
        message: message.into(),
        kind,
    });
}

struct ServiceLink {
    service: Arc<AppService>,
    session_id: String,
    cancel: Arc<AtomicU8>,
}

impl Link for ServiceLink {
    fn send(&mut self, bytes: &[u8]) -> Result<(), LinkError> {
        let mut attempts = 0u32;
        loop {
            let flag = self.cancel.load(Ordering::Acquire);
            if flag != 0 {
                return Err(LinkError::Canceled(cancel_message(flag)));
            }
            match self.service.write_binary(&self.session_id, bytes) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    if error.kind() == ErrorKind::Retry {
                        attempts += 1;
                        if attempts >= WRITE_RETRY_ATTEMPTS {
                            return Err(LinkError::Failed(format!(
                                "cannot send to the session: {}",
                                error.message()
                            )));
                        }
                        thread::sleep(WRITE_RETRY_DELAY);
                    } else {
                        return Err(LinkError::Failed(format!(
                            "cannot send to the session: {}",
                            error.message()
                        )));
                    }
                }
            }
        }
    }
}

fn send_cancel_sequence(service: &AppService, session_id: &str) {
    let mut attempts = 0u32;
    loop {
        match service.write_binary(session_id, &CANCEL_SEQUENCE) {
            Ok(()) => return,
            Err(error) if error.kind() == ErrorKind::Retry && attempts < CANCEL_WRITE_ATTEMPTS => {
                attempts += 1;
                thread::sleep(WRITE_RETRY_DELAY);
            }
            Err(_) => return,
        }
    }
}

struct FileSource {
    file: File,
    size: u64,
}

impl Source for FileSource {
    fn size(&self) -> u64 {
        self.size
    }

    fn read(&mut self, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        self.file
            .seek(SeekFrom::Start(offset))
            .map_err(|error| format!("cannot read the file: {error}"))?;
        let mut out = vec![0u8; length];
        let mut filled = 0usize;
        while filled < length {
            match self.file.read(&mut out[filled..]) {
                Ok(0) => break,
                Ok(count) => filled += count,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(format!("cannot read the file: {error}")),
            }
        }
        out.truncate(filled);
        Ok(out)
    }
}

struct FileSink {
    file: File,
    name: String,
    written: u64,
}

impl Sink for FileSink {
    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.file
            .write_all(bytes)
            .map_err(|error| format!("cannot write {}: {error}", self.name))?;
        self.written += bytes.len() as u64;
        Ok(())
    }
}

impl FileSink {
    fn finish(&mut self) -> Result<(), String> {
        self.file
            .flush()
            .map_err(|error| format!("cannot write {}: {error}", self.name))?;
        self.file
            .set_len(self.written)
            .map_err(|error| format!("cannot write {}: {error}", self.name))
    }
}

enum WorkerJob {
    Send {
        source: FileSource,
        block_size: XmodemBlockSize,
    },
    Receive {
        sink: FileSink,
    },
}

struct WorkerContext {
    rx: Receiver<Vec<u8>>,
    cancel: Arc<AtomicU8>,
    feed_lock: Arc<Mutex<()>>,
    finished: Arc<AtomicBool>,
    notices: Arc<Mutex<Vec<XmodemNotice>>>,
    leftover: Arc<Mutex<Option<Vec<u8>>>>,
    service: Arc<AppService>,
    session_id: String,
}

fn run_worker(ctx: WorkerContext, job: WorkerJob, label: &'static str, name: String) {
    let WorkerContext {
        rx,
        cancel,
        feed_lock,
        finished,
        notices,
        leftover,
        service,
        session_id,
    } = ctx;
    let mut reader = ChannelReader::new(rx, cancel.clone());
    let mut link = ServiceLink {
        service: service.clone(),
        session_id: session_id.clone(),
        cancel: cancel.clone(),
    };
    let timing = Timing::default();
    let mut last_report: Option<Instant> = None;
    let is_send = matches!(&job, WorkerJob::Send { .. });

    let outcome: Result<u64, ProtoError> = match job {
        WorkerJob::Send {
            mut source,
            block_size,
        } => {
            let total = source.size();
            let mut progress = |sent: u64| {
                let now = Instant::now();
                let due = last_report
                    .is_none_or(|last| now.duration_since(last) >= Duration::from_millis(50))
                    || sent == total;
                if due {
                    last_report = Some(now);
                    push_notice(
                        &notices,
                        format!("{label} sending {name}: {}", format_progress(sent, total)),
                        XmodemNoticeKind::Active,
                    );
                }
            };
            let result = send_protocol(
                &mut reader,
                &mut link,
                &mut source,
                block_size,
                &timing,
                &mut progress,
            );
            result.map(|()| total)
        }
        WorkerJob::Receive { mut sink } => {
            let mut progress = |received: u64| {
                let now = Instant::now();
                let due = last_report
                    .is_none_or(|last| now.duration_since(last) >= Duration::from_millis(50));
                if due {
                    last_report = Some(now);
                    push_notice(
                        &notices,
                        format!("{label} receiving {name}: {}", format_bytes(received)),
                        XmodemNoticeKind::Active,
                    );
                }
            };
            let result =
                receive_protocol(&mut reader, &mut link, &mut sink, &timing, &mut progress);
            let finish = sink.finish();
            match (result, finish) {
                (Ok(received), Ok(())) => Ok(received),
                (Ok(_), Err(error)) => Err(ProtoError::Local(error)),
                (Err(error), _) => Err(error),
            }
        }
    };

    let cancel_flag = cancel.load(Ordering::Acquire);
    let notify = match &outcome {
        Ok(size) => {
            let verb = if is_send { "sent" } else { "received" };
            push_notice(
                &notices,
                format!("{label}: {verb} {name} ({})", format_bytes(*size)),
                XmodemNoticeKind::Success,
            );
            false
        }
        Err(ProtoError::PeerCanceled) => {
            push_notice(
                &notices,
                format!("{label} failed: the other side canceled the transfer"),
                XmodemNoticeKind::Error,
            );
            false
        }
        Err(ProtoError::Canceled(message)) => {
            push_notice(
                &notices,
                format!("{label}: {message}"),
                XmodemNoticeKind::Success,
            );
            cancel_flag == 1
        }
        Err(ProtoError::Local(message)) => {
            push_notice(
                &notices,
                format!("{label} failed: {message}"),
                XmodemNoticeKind::Error,
            );
            cancel_flag != 2
        }
    };
    if notify {
        send_cancel_sequence(&service, &session_id);
    }

    // Stop accepting feeds, collect what the protocol did not consume, then
    // publish it before marking the transfer finished.
    let _guard = feed_lock.lock();
    reader.absorb_pending();
    let rest = reader.take_all();
    *leftover.lock() = Some(rest);
    finished.store(true, Ordering::Release);
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

pub struct XmodemTransfer {
    tx: Sender<Vec<u8>>,
    cancel: Arc<AtomicU8>,
    feed_lock: Arc<Mutex<()>>,
    finished: Arc<AtomicBool>,
    notices: Arc<Mutex<Vec<XmodemNotice>>>,
    leftover: Arc<Mutex<Option<Vec<u8>>>>,
}

impl std::fmt::Debug for XmodemTransfer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("XmodemTransfer")
            .field("finished", &self.is_finished())
            .finish()
    }
}

impl XmodemTransfer {
    /// Starts sending `path` (size/name read from filesystem). `service.write_binary` is used for raw protocol bytes.
    pub fn start_send(
        service: Arc<AppService>,
        session_id: String,
        path: PathBuf,
        block_size: XmodemBlockSize,
    ) -> Result<Self, String> {
        let file = File::open(&path)
            .map_err(|error| format!("cannot open {}: {error}", path.display()))?;
        let size = file
            .metadata()
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?
            .len();
        let name = file_name(&path);
        let label = match block_size {
            XmodemBlockSize::Xmodem1K => "XMODEM-1K",
            XmodemBlockSize::Xmodem128 => "XMODEM",
        };
        let waiting = format!("{label}: waiting for the receiver to ask for {name}…");
        start_worker(
            service,
            session_id,
            WorkerJob::Send {
                source: FileSource { file, size },
                block_size,
            },
            label,
            name,
            waiting,
        )
    }

    /// Starts receiving to `path` (create/truncate it). `service.write_binary` is used for raw protocol bytes.
    pub fn start_receive(
        service: Arc<AppService>,
        session_id: String,
        path: PathBuf,
    ) -> Result<Self, String> {
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .map_err(|error| format!("cannot create {}: {error}", path.display()))?;
        let name = file_name(&path);
        let label = "XMODEM";
        let waiting = format!("{label}: waiting for the sender to start {name}…");
        start_worker(
            service,
            session_id,
            WorkerJob::Receive {
                sink: FileSink {
                    file,
                    name: name.clone(),
                    written: 0,
                },
            },
            label,
            name,
            waiting,
        )
    }

    /// Feed raw peer output bytes to the protocol worker (non-blocking, safe after finish; ignore if finished).
    pub fn feed(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let _guard = self.feed_lock.lock();
        if self.finished.load(Ordering::Acquire) {
            return;
        }
        let _ = self.tx.send(bytes.to_vec());
    }

    /// Cancel (notify_peer=true sends the CAN/BS cancel sequence) or abandon without telling the peer (notify_peer=false).
    pub fn cancel(&self, notify_peer: bool) {
        let flag = if notify_peer { 1 } else { 2 };
        let _ = self
            .cancel
            .compare_exchange(0, flag, Ordering::AcqRel, Ordering::Acquire);
        // Wake a worker blocked on the inbox so it notices the flag promptly.
        let _ = self.tx.send(Vec::new());
    }

    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }

    /// Drain queued UI notices since last call (also works after finish).
    pub fn poll_notices(&mut self) -> Vec<XmodemNotice> {
        std::mem::take(&mut *self.notices.lock())
    }

    /// After `is_finished()` is true, call once to take bytes the protocol did not consume (return to terminal display); None if not finished or already taken.
    pub fn take_leftover(&mut self) -> Option<Vec<u8>> {
        if !self.is_finished() {
            return None;
        }
        self.leftover.lock().take()
    }
}

impl Drop for XmodemTransfer {
    fn drop(&mut self) {
        if !self.finished.load(Ordering::Acquire) {
            self.cancel(false);
        }
    }
}

fn start_worker(
    service: Arc<AppService>,
    session_id: String,
    job: WorkerJob,
    label: &'static str,
    name: String,
    waiting_message: String,
) -> Result<XmodemTransfer, String> {
    let (tx, rx) = unbounded::<Vec<u8>>();
    let cancel = Arc::new(AtomicU8::new(0));
    let feed_lock = Arc::new(Mutex::new(()));
    let finished = Arc::new(AtomicBool::new(false));
    let notices = Arc::new(Mutex::new(vec![XmodemNotice {
        message: waiting_message,
        kind: XmodemNoticeKind::Active,
    }]));
    let leftover = Arc::new(Mutex::new(None));
    let ctx = WorkerContext {
        rx,
        cancel: cancel.clone(),
        feed_lock: feed_lock.clone(),
        finished: finished.clone(),
        notices: notices.clone(),
        leftover: leftover.clone(),
        service,
        session_id,
    };
    let transfer = XmodemTransfer {
        tx,
        cancel,
        feed_lock,
        finished,
        notices,
        leftover,
    };
    thread::Builder::new()
        .name("xmodem-transfer".into())
        .spawn(move || run_worker(ctx, job, label, name))
        .map_err(|error| format!("cannot start the transfer: {error}"))?;
    Ok(transfer)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use std::sync::atomic::AtomicUsize;

    const FAST: Timing = Timing {
        crc_request_ms: 30,
        crc_requests: 3,
        block_ms: 150,
        inter_byte_ms: 100,
        purge_quiet_ms: 20,
        crc_probe_ms: 30,
        handshake_ms: 150,
    };

    fn bytes(length: usize, seed: u64) -> Vec<u8> {
        let mut out = vec![0u8; length];
        let mut state = seed;
        for byte in &mut out {
            state = (state * 1103515245 + 12345) & 0x7fff_ffff;
            *byte = (state >> 16) as u8;
        }
        out
    }

    fn padded(data: &[u8], total: usize) -> Vec<u8> {
        let mut out = vec![PAD; total];
        let count = data.len().min(total);
        out[..count].copy_from_slice(&data[..count]);
        out
    }

    type Tamper = Arc<dyn Fn(&[u8], usize) -> Option<Vec<u8>> + Send + Sync>;

    struct ChannelLink {
        tx: Sender<Vec<u8>>,
        log: Arc<Mutex<Vec<Vec<u8>>>>,
        tamper: Option<Tamper>,
        count: usize,
    }

    impl Link for ChannelLink {
        fn send(&mut self, bytes: &[u8]) -> Result<(), LinkError> {
            let index = self.count;
            self.count += 1;
            self.log.lock().push(bytes.to_vec());
            let delivered = match &self.tamper {
                Some(tamper) => tamper(bytes, index),
                None => Some(bytes.to_vec()),
            };
            if let Some(data) = delivered {
                let _ = self.tx.send(data);
            }
            Ok(())
        }
    }

    struct MemSource {
        data: Vec<u8>,
    }

    impl Source for MemSource {
        fn size(&self) -> u64 {
            self.data.len() as u64
        }

        fn read(&mut self, offset: u64, length: usize) -> Result<Vec<u8>, String> {
            let start = offset as usize;
            if start >= self.data.len() {
                return Ok(Vec::new());
            }
            let end = (start + length).min(self.data.len());
            Ok(self.data[start..end].to_vec())
        }
    }

    struct MemSink {
        data: Arc<Mutex<Vec<u8>>>,
    }

    impl Sink for MemSink {
        fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
            self.data.lock().extend_from_slice(bytes);
            Ok(())
        }
    }

    struct Wire {
        to_receiver: Arc<Mutex<Vec<Vec<u8>>>>,
        to_sender: Arc<Mutex<Vec<Vec<u8>>>>,
        receiver_inbox: Receiver<Vec<u8>>,
        sender_inbox: Receiver<Vec<u8>>,
        receiver_tx: Sender<Vec<u8>>,
        sender_tx: Sender<Vec<u8>>,
        sender_timing: Timing,
        receiver_timing: Timing,
        sender_cancel: Arc<AtomicU8>,
        receiver_cancel: Arc<AtomicU8>,
    }

    type SendJoin = thread::JoinHandle<(Result<(), ProtoError>, Vec<u8>, Vec<u64>)>;
    type ReceiveJoin = thread::JoinHandle<(Result<u64, ProtoError>, Vec<u8>, Vec<u8>)>;

    impl Wire {
        fn new(sender_timing: Timing, receiver_timing: Timing) -> Self {
            let (sender_tx, receiver_inbox) = unbounded::<Vec<u8>>();
            let (receiver_tx, sender_inbox) = unbounded::<Vec<u8>>();
            Self {
                to_receiver: Arc::new(Mutex::new(Vec::new())),
                to_sender: Arc::new(Mutex::new(Vec::new())),
                receiver_inbox,
                sender_inbox,
                receiver_tx,
                sender_tx,
                sender_timing,
                receiver_timing,
                sender_cancel: Arc::new(AtomicU8::new(0)),
                receiver_cancel: Arc::new(AtomicU8::new(0)),
            }
        }

        fn block_headers(&self) -> Vec<u8> {
            self.to_receiver
                .lock()
                .iter()
                .filter(|chunk| chunk.first() == Some(&SOH) || chunk.first() == Some(&STX))
                .map(|chunk| chunk[0])
                .collect()
        }

        fn replies(&self) -> Vec<u8> {
            self.to_sender
                .lock()
                .iter()
                .filter(|chunk| chunk.len() == 1)
                .map(|chunk| chunk[0])
                .collect()
        }

        fn has_can(&self, to_sender: bool) -> bool {
            let log = if to_sender {
                &self.to_sender
            } else {
                &self.to_receiver
            };
            log.lock().iter().any(|chunk| chunk.first() == Some(&CAN))
        }

        fn spawn_send(
            &self,
            file: Vec<u8>,
            block_size: XmodemBlockSize,
            tamper: Option<Tamper>,
        ) -> SendJoin {
            let rx = self.sender_inbox.clone();
            let cancel = self.sender_cancel.clone();
            let timing = self.sender_timing;
            let tx = self.sender_tx.clone();
            let log = self.to_receiver.clone();
            thread::spawn(move || {
                let mut reader = ChannelReader::new(rx, cancel.clone());
                let mut link = ChannelLink {
                    tx,
                    log,
                    tamper,
                    count: 0,
                };
                let mut source = MemSource { data: file };
                let mut progress = Vec::new();
                let result = send_protocol(
                    &mut reader,
                    &mut link,
                    &mut source,
                    block_size,
                    &timing,
                    &mut |sent| progress.push(sent),
                );
                let notify = matches!(&result, Err(ProtoError::Local(_)))
                    || (matches!(&result, Err(ProtoError::Canceled(_)))
                        && cancel.load(Ordering::Acquire) == 1);
                if notify {
                    let _ = link.send(&CANCEL_SEQUENCE);
                }
                let leftover = reader.take_all();
                (result, leftover, progress)
            })
        }

        fn spawn_receive(&self, tamper: Option<Tamper>) -> ReceiveJoin {
            let rx = self.receiver_inbox.clone();
            let cancel = self.receiver_cancel.clone();
            let timing = self.receiver_timing;
            let tx = self.receiver_tx.clone();
            let log = self.to_sender.clone();
            thread::spawn(move || {
                let mut reader = ChannelReader::new(rx, cancel.clone());
                let mut link = ChannelLink {
                    tx,
                    log,
                    tamper,
                    count: 0,
                };
                let data = Arc::new(Mutex::new(Vec::new()));
                let mut sink = MemSink { data: data.clone() };
                let result =
                    receive_protocol(&mut reader, &mut link, &mut sink, &timing, &mut |_| {});
                let notify = matches!(&result, Err(ProtoError::Local(_)))
                    || (matches!(&result, Err(ProtoError::Canceled(_)))
                        && cancel.load(Ordering::Acquire) == 1);
                if notify {
                    let _ = link.send(&CANCEL_SEQUENCE);
                }
                let leftover = reader.take_all();
                let bytes = data.lock().clone();
                (result, bytes, leftover)
            })
        }
    }

    #[test]
    fn framing_vectors_and_default_timing() {
        let check = b"123456789";
        assert_eq!(crc16(check), 0x31c3);
        assert_eq!(crc16(&[]), 0);
        assert_eq!(checksum(&[0xff, 0x01, 0x02]), 0x02);

        let data = [1u8, 2, 3];
        let crc = build_block(1, &data, XmodemBlockSize::Xmodem128, CheckMode::Crc);
        assert_eq!(crc.len(), 133);
        assert_eq!(&crc[..6], &[SOH, 1, 0xfe, 1, 2, 3]);
        assert_eq!(crc[6], PAD);
        assert_eq!(crc[130], PAD);
        assert_eq!(
            ((crc[131] as u16) << 8) | crc[132] as u16,
            crc16(&crc[3..131])
        );

        let sum = build_block(255, &data, XmodemBlockSize::Xmodem1K, CheckMode::Checksum);
        assert_eq!(sum.len(), 1028);
        assert_eq!(&sum[..3], &[STX, 255, 0]);
        assert_eq!(sum[1027], checksum(&sum[3..1027]));

        let timing = Timing::default();
        assert_eq!(timing.crc_request_ms, 3_000);
        assert_eq!(timing.crc_requests, 3);
        assert_eq!(timing.block_ms, 10_000);
        assert_eq!(timing.inter_byte_ms, 2_000);
        assert_eq!(timing.purge_quiet_ms, 1_000);
        assert_eq!(timing.crc_probe_ms, 300);
        assert_eq!(timing.handshake_ms, 60_000);
        assert_eq!(
            CANCEL_SEQUENCE,
            [
                CAN, CAN, CAN, CAN, CAN, CAN, CAN, CAN, BACKSPACE, BACKSPACE, BACKSPACE, BACKSPACE,
                BACKSPACE, BACKSPACE, BACKSPACE, BACKSPACE
            ]
        );
    }

    #[test]
    fn round_trip_crc_128_with_padding() {
        let wire = Wire::new(FAST, FAST);
        let file = bytes(1000, 1);
        let send = wire.spawn_send(file.clone(), XmodemBlockSize::Xmodem128, None);
        let recv = wire.spawn_receive(None);
        let (send_result, _, progress) = send.join().unwrap();
        let (recv_result, received, recv_leftover) = recv.join().unwrap();
        send_result.unwrap();
        assert_eq!(recv_result.unwrap(), 1024);
        assert_eq!(received, padded(&file, 1024));
        assert_eq!(wire.block_headers(), vec![SOH; 8]);
        assert_eq!(wire.replies().first().copied(), Some(CRC_REQUEST));
        assert!(!wire.replies().contains(&NAK));
        assert_eq!(wire.to_receiver.lock().last().unwrap(), &vec![EOT]);
        assert_eq!(progress.last().copied(), Some(1000));
        assert!(
            wire.to_receiver
                .lock()
                .iter()
                .filter(|chunk| chunk.first() == Some(&SOH))
                .all(|chunk| chunk.len() == 133)
        );
        assert!(recv_leftover.is_empty());
    }

    #[test]
    fn round_trip_1k_with_short_tail_128() {
        let wire = Wire::new(FAST, FAST);
        let file = bytes(2500, 7);
        let send = wire.spawn_send(file.clone(), XmodemBlockSize::Xmodem1K, None);
        let recv = wire.spawn_receive(None);
        send.join().unwrap().0.unwrap();
        let (recv_result, received, _) = recv.join().unwrap();
        recv_result.unwrap();
        assert_eq!(wire.block_headers(), vec![STX, STX, SOH, SOH, SOH, SOH]);
        assert_eq!(received, padded(&file, 2560));
    }

    #[test]
    fn empty_file_is_a_bare_eot() {
        let wire = Wire::new(FAST, FAST);
        let send = wire.spawn_send(Vec::new(), XmodemBlockSize::Xmodem128, None);
        let recv = wire.spawn_receive(None);
        send.join().unwrap().0.unwrap();
        let (recv_result, received, _) = recv.join().unwrap();
        assert_eq!(recv_result.unwrap(), 0);
        assert!(received.is_empty());
        assert!(wire.block_headers().is_empty());
    }

    #[test]
    fn resends_block_rejected_as_corrupt() {
        let wire = Wire::new(FAST, FAST);
        let file = bytes(300, 3);
        let corrupted = Arc::new(AtomicUsize::new(0));
        let tamper: Tamper = {
            let corrupted = corrupted.clone();
            Arc::new(move |chunk: &[u8], _index: usize| {
                if chunk.first() == Some(&SOH)
                    && chunk.get(1) == Some(&2)
                    && corrupted.load(Ordering::Acquire) == 0
                {
                    corrupted.store(1, Ordering::Release);
                    let mut bad = chunk.to_vec();
                    bad[10] ^= 0xff;
                    return Some(bad);
                }
                Some(chunk.to_vec())
            })
        };
        let send = wire.spawn_send(file.clone(), XmodemBlockSize::Xmodem128, Some(tamper));
        let recv = wire.spawn_receive(None);
        send.join().unwrap().0.unwrap();
        let (recv_result, received, _) = recv.join().unwrap();
        recv_result.unwrap();
        assert_eq!(corrupted.load(Ordering::Acquire), 1);
        assert_eq!(received, padded(&file, 384));
        assert!(wire.replies().contains(&NAK));
        assert_eq!(wire.block_headers(), vec![SOH, SOH, SOH, SOH]);
    }

    #[test]
    fn repeats_block_whose_ack_was_lost() {
        let receiver_timing = Timing {
            block_ms: FAST.block_ms * 4,
            ..FAST
        };
        let wire = Wire::new(FAST, receiver_timing);
        let file = bytes(300, 5);
        let dropped = Arc::new(AtomicUsize::new(0));
        let acks = Arc::new(AtomicUsize::new(0));
        let tamper: Tamper = {
            let dropped = dropped.clone();
            let acks = acks.clone();
            Arc::new(move |chunk: &[u8], _index: usize| {
                if chunk == [ACK] {
                    let count = acks.fetch_add(1, Ordering::AcqRel) + 1;
                    if count == 2 && dropped.load(Ordering::Acquire) == 0 {
                        dropped.store(1, Ordering::Release);
                        return None;
                    }
                }
                Some(chunk.to_vec())
            })
        };
        let send = wire.spawn_send(file.clone(), XmodemBlockSize::Xmodem128, None);
        let recv = wire.spawn_receive(Some(tamper));
        send.join().unwrap().0.unwrap();
        let (recv_result, received, _) = recv.join().unwrap();
        recv_result.unwrap();
        assert_eq!(dropped.load(Ordering::Acquire), 1);
        assert_eq!(received, padded(&file, 384));
        assert_eq!(wire.block_headers(), vec![SOH, SOH, SOH, SOH]);
    }

    #[test]
    fn gives_up_after_peer_cancels() {
        let wire = Wire::new(FAST, FAST);
        let file = bytes(1000, 9);
        let receiver_cancel = wire.receiver_cancel.clone();
        let seen = Arc::new(AtomicUsize::new(0));
        let tamper: Tamper = {
            let seen = seen.clone();
            Arc::new(move |chunk: &[u8], _index: usize| {
                if chunk.first() == Some(&SOH) {
                    let count = seen.fetch_add(1, Ordering::AcqRel) + 1;
                    if count == 3 {
                        receiver_cancel.store(1, Ordering::Release);
                    }
                }
                Some(chunk.to_vec())
            })
        };
        let send = wire.spawn_send(file, XmodemBlockSize::Xmodem128, Some(tamper));
        let recv = wire.spawn_receive(None);
        let (send_result, _, _) = send.join().unwrap();
        let (recv_result, _, _) = recv.join().unwrap();
        assert!(matches!(send_result, Err(ProtoError::PeerCanceled)));
        match recv_result {
            Err(ProtoError::Canceled(message)) => assert_eq!(message, "transfer canceled"),
            other => panic!("unexpected receiver result: {other:?}"),
        }
        assert!(wire.has_can(true));
        assert!(!wire.has_can(false));
    }

    #[test]
    fn sender_fails_when_no_receiver_asks() {
        let wire = Wire::new(FAST, FAST);
        let (result, _, _) = wire
            .spawn_send(bytes(10, 1), XmodemBlockSize::Xmodem128, None)
            .join()
            .unwrap();
        match result {
            Err(ProtoError::Local(message)) => assert!(message.contains("no receiver asked")),
            other => panic!("unexpected result: {other:?}"),
        }
        assert!(wire.has_can(false));
    }

    #[test]
    fn abandon_does_not_notify_peer() {
        let wire = Wire::new(FAST, FAST);
        let recv = wire.spawn_receive(None);
        let deadline = Instant::now() + Duration::from_secs(1);
        while wire.to_sender.lock().is_empty() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(2));
        }
        wire.receiver_cancel.store(2, Ordering::Release);
        let _ = wire.sender_tx.send(Vec::new());
        let (recv_result, _, _) = recv.join().unwrap();
        match recv_result {
            Err(ProtoError::Canceled(message)) => assert!(message.contains("abandoned")),
            other => panic!("unexpected result: {other:?}"),
        }
        assert!(!wire.has_can(true));
    }

    #[test]
    fn trailing_bytes_are_left_over_for_the_terminal() {
        let wire = Wire::new(FAST, FAST);
        let acks = Arc::new(AtomicUsize::new(0));
        let tamper: Tamper = {
            let acks = acks.clone();
            Arc::new(move |chunk: &[u8], _index: usize| {
                if chunk == [ACK] {
                    let count = acks.fetch_add(1, Ordering::AcqRel) + 1;
                    if count == 2 {
                        let mut out = chunk.to_vec();
                        out.extend_from_slice(b"ok");
                        return Some(out);
                    }
                }
                Some(chunk.to_vec())
            })
        };
        let file = bytes(50, 21);
        let send = wire.spawn_send(file.clone(), XmodemBlockSize::Xmodem128, None);
        let recv = wire.spawn_receive(Some(tamper));
        let (send_result, leftover, _) = send.join().unwrap();
        let (recv_result, received, _) = recv.join().unwrap();
        send_result.unwrap();
        recv_result.unwrap();
        assert_eq!(received, padded(&file, 128));
        assert_eq!(leftover, b"ok");
    }

    /// A sender that predates XMODEM-CRC: it ignores `C` and answers only NAK.
    #[test]
    fn receives_from_checksum_only_sender_after_c_requests_go_unanswered() {
        let file = bytes(200, 11);
        let (receiver_tx, receiver_rx) = unbounded::<Vec<u8>>();
        let (peer_tx, peer_rx) = unbounded::<Vec<u8>>();
        let cancel = Arc::new(AtomicU8::new(0));
        let timing = FAST;
        let file_for_thread = file.clone();
        let recv_thread = thread::spawn(move || {
            let mut reader = ChannelReader::new(peer_rx, cancel);
            let mut link = ChannelLink {
                tx: receiver_tx,
                log: Arc::new(Mutex::new(Vec::new())),
                tamper: None,
                count: 0,
            };
            let data = Arc::new(Mutex::new(Vec::new()));
            let mut sink = MemSink { data: data.clone() };
            let result = receive_protocol(&mut reader, &mut link, &mut sink, &timing, &mut |_| {});
            (result, data.lock().clone())
        });

        let mut log = Vec::new();
        let mut block = 0usize;
        let blocks = file_for_thread.len().div_ceil(128);
        let mut sent_eot = false;
        loop {
            match receiver_rx.recv_timeout(Duration::from_millis(500)) {
                Ok(chunk) => {
                    for &byte in &chunk {
                        log.push(byte);
                        if sent_eot {
                            continue;
                        }
                        if byte == NAK || byte == ACK {
                            if byte == ACK {
                                block += 1;
                            }
                            if block >= blocks {
                                sent_eot = true;
                                let _ = peer_tx.send(vec![EOT]);
                            } else {
                                let start = block * 128;
                                let end = ((block + 1) * 128).min(file_for_thread.len());
                                let data = if start < file_for_thread.len() {
                                    &file_for_thread[start..end]
                                } else {
                                    &[]
                                };
                                let packet = build_block(
                                    (block + 1) as u8,
                                    data,
                                    XmodemBlockSize::Xmodem128,
                                    CheckMode::Checksum,
                                );
                                let _ = peer_tx.send(packet);
                            }
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        let (result, received) = recv_thread.join().unwrap();
        assert_eq!(result.unwrap(), 256);
        assert_eq!(received, padded(&file, 256));
        assert_eq!(&log[..FAST.crc_requests as usize], &[CRC_REQUEST; 3]);
        assert_eq!(log[FAST.crc_requests as usize], NAK);
        assert_eq!(log.iter().filter(|&&byte| byte == NAK).count(), 1);
    }

    #[test]
    fn falls_back_to_128_byte_blocks_for_checksum_receiver() {
        let file = bytes(400, 17);
        let (sender_tx, sender_rx) = unbounded::<Vec<u8>>();
        let (peer_tx, peer_rx) = unbounded::<Vec<u8>>();
        peer_tx.send(vec![CRC_REQUEST]).unwrap();
        peer_tx.send(vec![NAK]).unwrap();
        let cancel = Arc::new(AtomicU8::new(0));
        let timing = FAST;
        let file_for_thread = file.clone();
        let sender_thread = thread::spawn(move || {
            let mut reader = ChannelReader::new(peer_rx, cancel);
            let mut link = ChannelLink {
                tx: sender_tx,
                log: Arc::new(Mutex::new(Vec::new())),
                tamper: None,
                count: 0,
            };
            let mut source = MemSource {
                data: file_for_thread,
            };
            send_protocol(
                &mut reader,
                &mut link,
                &mut source,
                XmodemBlockSize::Xmodem1K,
                &timing,
                &mut |_| {},
            )
        });

        let mut headers = Vec::new();
        loop {
            match sender_rx.recv_timeout(Duration::from_millis(500)) {
                Ok(chunk) => {
                    if chunk.first() == Some(&SOH) || chunk.first() == Some(&STX) {
                        headers.push(chunk[0]);
                    }
                    let valid = chunk.first() == Some(&SOH)
                        && chunk.len() == 132
                        && checksum(&chunk[3..131]) == chunk[131];
                    if valid || chunk.first() == Some(&EOT) {
                        let _ = peer_tx.send(vec![ACK]);
                    } else {
                        let _ = peer_tx.send(vec![NAK]);
                    }
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        sender_thread.join().unwrap().unwrap();
        assert_eq!(headers, vec![SOH, SOH, SOH, SOH]);
    }

    #[test]
    fn rejects_ymodem_batch_header() {
        let (receiver_tx, receiver_rx) = unbounded::<Vec<u8>>();
        let (peer_tx, peer_rx) = unbounded::<Vec<u8>>();
        let cancel = Arc::new(AtomicU8::new(0));
        let timing = FAST;
        let recv_thread = thread::spawn(move || {
            let mut reader = ChannelReader::new(peer_rx, cancel.clone());
            let log = Arc::new(Mutex::new(Vec::new()));
            let mut link = ChannelLink {
                tx: receiver_tx,
                log: log.clone(),
                tamper: None,
                count: 0,
            };
            let data = Arc::new(Mutex::new(Vec::new()));
            let mut sink = MemSink { data };
            let result = receive_protocol(&mut reader, &mut link, &mut sink, &timing, &mut |_| {});
            if matches!(result, Err(ProtoError::Local(_))) {
                let _ = link.send(&CANCEL_SEQUENCE);
            }
            (result, log.lock().clone())
        });

        let mut sent = false;
        loop {
            match receiver_rx.recv_timeout(Duration::from_millis(500)) {
                Ok(chunk) => {
                    if !sent && chunk.contains(&CRC_REQUEST) {
                        sent = true;
                        let block = build_block(
                            0,
                            b"name\x00123",
                            XmodemBlockSize::Xmodem128,
                            CheckMode::Crc,
                        );
                        let _ = peer_tx.send(block);
                    }
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        let (result, log) = recv_thread.join().unwrap();
        match result {
            Err(ProtoError::Local(message)) => assert!(message.contains("YMODEM")),
            other => panic!("unexpected result: {other:?}"),
        }
        assert!(log.iter().any(|chunk| chunk.first() == Some(&CAN)));
    }
}

//! ZMODEM (lrzsz `rz`/`sz` compatible) autonegotiation and transfer over a
//! terminal session.
//!
//! This is a native port of the protocol core in `node_modules/zmodem.js` and
//! `src/zmodem.ts`. It is deliberately synchronous and non-blocking: the UI
//! thread feeds raw session output into [`ZmodemController::feed`] and gets back
//! the bytes that still belong on the terminal. Protocol replies are written
//! through `AppService::write_binary`.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use edgeterm_core::AppService;
use edgeterm_core::error::ErrorKind;

use crate::xmodem::{XmodemNotice, XmodemNoticeKind};

const ZPAD: u8 = 0x2a; // '*'
const ZDLE: u8 = 0x18;
const ZBIN: u8 = b'A';
const ZHEX: u8 = b'B';
const ZBIN32: u8 = b'C';
const XON: u8 = 0x11;
const XOFF: u8 = 0x13;
const CAN: u8 = 0x18;
const BS: u8 = 0x08;

const ZRQINIT: u8 = 0;
const ZRINIT: u8 = 1;
const ZSINIT: u8 = 2;
const ZACK: u8 = 3;
const ZFILE: u8 = 4;
const ZSKIP: u8 = 5;
const ZNAK: u8 = 6;
const ZABORT: u8 = 7;
const ZFIN: u8 = 8;
const ZRPOS: u8 = 9;
const ZDATA: u8 = 10;
const ZEOF: u8 = 11;
const ZFERR: u8 = 12;

const ZCRCE: u8 = 0x68; // 'h', frame ends, no ACK
const ZCRCG: u8 = 0x69; // 'i', frame continues, no ACK
const ZCRCQ: u8 = 0x6a; // 'j', frame continues, ACK expected
const ZCRCW: u8 = 0x6b; // 'k', frame ends, ACK expected

const ZRINIT_FLAGS: u8 = 0x01 | 0x02 | 0x20; // CANFDX | CANOVIO | CANFC32
const ZRINIT_ESCCTL: u8 = 0x40;
const ZSINIT_ESCCTL: u8 = 0x40;

/// `**`, ZDLE, `B`, `0`: both ZRQINIT (`00`) and ZRINIT (`01`) start with it.
const COMMON_ZM_HEX_START: [u8; 5] = [ZPAD, ZPAD, ZDLE, ZHEX, b'0'];

const ZRINIT_BUFFER_SIZE: u16 = 8192;
const MAX_CHUNK: usize = 8192;
const OUTBATCH_LIMIT: usize = 64 * 1024;
const WRITE_RETRIES: usize = 4;
const PEER_TIMEOUT: Duration = Duration::from_secs(15);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(50);
const MAX_DATA_ERRORS: u32 = 10;

const CANCEL_SEQUENCE: [u8; 10] = [CAN, CAN, CAN, CAN, CAN, BS, BS, BS, BS, BS];
const OVER_AND_OUT: [u8; 2] = [b'O', b'O'];

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

// ---------------------------------------------------------------------------
// Codec
// ---------------------------------------------------------------------------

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

fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xffff_ffff;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn crc_bytes(data: &[u8], crc_bits: u8) -> Vec<u8> {
    if crc_bits == 32 {
        crc32(data).to_le_bytes().to_vec()
    } else {
        crc16(data).to_be_bytes().to_vec()
    }
}

fn crc_ok(data: &[u8], got: &[u8], crc_bits: u8) -> bool {
    if crc_bits == 32 {
        got.len() == 4 && crc32(data).to_le_bytes().as_slice() == got
    } else {
        got.len() == 2 && crc16(data).to_be_bytes().as_slice() == got
    }
}

/// ZDLE encoding with control-character escaping enabled. This is the same
/// table zmodem.js builds with `escape_ctrl_chars = true`.
fn zdle_encode(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() * 2);
    for &byte in data {
        if byte & 0x60 == 0 {
            out.push(ZDLE);
            out.push(byte ^ 0x40);
        } else {
            out.push(byte);
        }
    }
    out
}

fn zdle_decode(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len());
    let mut index = 0;
    while index < data.len() {
        let byte = data[index];
        if byte == ZDLE {
            let next = *data.get(index + 1)?;
            out.push(next ^ 0x40);
            index += 2;
        } else {
            out.push(byte);
            index += 1;
        }
    }
    Some(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Header {
    typenum: u8,
    data: [u8; 4],
    crc_bits: u8,
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn encode_hex(typenum: u8, data: [u8; 4]) -> Vec<u8> {
    let crc_input = [typenum, data[0], data[1], data[2], data[3]];
    let crc = crc16(&crc_input);
    let octets = [
        typenum,
        data[0],
        data[1],
        data[2],
        data[3],
        (crc >> 8) as u8,
        crc as u8,
    ];
    let mut out = Vec::with_capacity(21);
    out.extend_from_slice(&[ZPAD, ZPAD, ZDLE, ZHEX]);
    for byte in octets {
        out.push(HEX_DIGITS[(byte >> 4) as usize]);
        out.push(HEX_DIGITS[(byte & 0x0f) as usize]);
    }
    out.extend_from_slice(&[0x0d, 0x0a]);
    if !matches!(typenum, ZACK | ZFIN) {
        out.push(XON);
    }
    out
}

fn encode_binary16(typenum: u8, data: [u8; 4]) -> Vec<u8> {
    let crc_input = [typenum, data[0], data[1], data[2], data[3]];
    let crc = crc16(&crc_input);
    let mut payload = Vec::with_capacity(7);
    payload.extend_from_slice(&crc_input);
    payload.extend_from_slice(&crc.to_be_bytes());
    let mut out = Vec::with_capacity(3 + payload.len() * 2);
    out.extend_from_slice(&[ZPAD, ZDLE, ZBIN]);
    out.extend_from_slice(&zdle_encode(&payload));
    out
}

#[allow(dead_code)]
fn encode_binary32(typenum: u8, data: [u8; 4]) -> Vec<u8> {
    let crc_input = [typenum, data[0], data[1], data[2], data[3]];
    let crc = crc32(&crc_input);
    let mut payload = Vec::with_capacity(9);
    payload.extend_from_slice(&crc_input);
    payload.extend_from_slice(&crc.to_le_bytes());
    let mut out = Vec::with_capacity(3 + payload.len() * 2);
    out.extend_from_slice(&[ZPAD, ZDLE, ZBIN32]);
    out.extend_from_slice(&zdle_encode(&payload));
    out
}

#[derive(Debug, PartialEq, Eq)]
enum HeaderParse {
    Header(Header, usize),
    NeedMore,
    Invalid,
}

fn parse_hex_at(buf: &[u8]) -> HeaderParse {
    let prefix = [ZPAD, ZPAD, ZDLE, ZHEX];
    if buf.len() < 4 {
        return if buf == &prefix[..buf.len()] {
            HeaderParse::NeedMore
        } else {
            HeaderParse::Invalid
        };
    }
    if buf[0] != ZPAD || buf[1] != ZPAD || buf[2] != ZDLE || buf[3] != ZHEX {
        return HeaderParse::Invalid;
    }
    let mut lf_pos = None;
    for (index, &byte) in buf.iter().enumerate().skip(4) {
        if byte == 0x0a || byte == 0x8a {
            lf_pos = Some(index);
            break;
        }
        if index > 21 {
            break;
        }
    }
    let Some(lf_pos) = lf_pos else {
        return if buf.len() > 21 {
            HeaderParse::Invalid
        } else {
            HeaderParse::NeedMore
        };
    };
    let before = &buf[..lf_pos];
    let hex_end = match before.len() {
        18 => 18,
        19 => {
            let last = before[18];
            if last != 0x0d && last != 0x8d {
                return HeaderParse::Invalid;
            }
            18
        }
        _ => return HeaderParse::Invalid,
    };
    let hex = &buf[4..hex_end];
    let mut octets = [0u8; 7];
    for index in 0..7 {
        let Some(hi) = hex_digit(hex[2 * index]) else {
            return HeaderParse::Invalid;
        };
        let Some(lo) = hex_digit(hex[2 * index + 1]) else {
            return HeaderParse::Invalid;
        };
        octets[index] = (hi << 4) | lo;
    }
    if !crc_ok(&octets[..5], &octets[5..], 16) {
        return HeaderParse::Invalid;
    }
    HeaderParse::Header(
        Header {
            typenum: octets[0],
            data: [octets[1], octets[2], octets[3], octets[4]],
            crc_bits: 16,
        },
        lf_pos + 1,
    )
}

fn parse_binary_at(buf: &[u8], crc_bits: u8) -> HeaderParse {
    let total_decoded = if crc_bits == 32 { 9 } else { 7 };
    let mut decoded = Vec::with_capacity(total_decoded);
    let mut index = 3;
    while decoded.len() < total_decoded {
        if index >= buf.len() {
            return if index > 3 + total_decoded * 2 {
                HeaderParse::Invalid
            } else {
                HeaderParse::NeedMore
            };
        }
        let byte = buf[index];
        if byte == ZDLE {
            let Some(&next) = buf.get(index + 1) else {
                return HeaderParse::NeedMore;
            };
            decoded.push(next ^ 0x40);
            index += 2;
        } else {
            decoded.push(byte);
            index += 1;
        }
    }
    let crc_len = if crc_bits == 32 { 4 } else { 2 };
    if !crc_ok(&decoded[..5], &decoded[5..5 + crc_len], crc_bits) {
        return HeaderParse::Invalid;
    }
    HeaderParse::Header(
        Header {
            typenum: decoded[0],
            data: [decoded[1], decoded[2], decoded[3], decoded[4]],
            crc_bits,
        },
        index,
    )
}

/// Removes garbage and one complete valid ZMODEM header from the front of
/// `buf`. Returns `None` when a header prefix is incomplete.
fn take_header(buf: &mut Vec<u8>) -> Option<Header> {
    loop {
        let Some(pos) = buf.iter().position(|&byte| byte == ZPAD) else {
            buf.clear();
            return None;
        };
        if pos > 0 {
            buf.drain(..pos);
        }
        if buf.len() < 2 {
            return None;
        }
        if buf[1] == ZPAD {
            let prefix = [ZPAD, ZPAD, ZDLE, ZHEX];
            if buf.len() < 4 {
                if buf.as_slice() == &prefix[..buf.len()] {
                    return None;
                }
                buf.remove(0);
                continue;
            }
            if buf[2] != ZDLE || buf[3] != ZHEX {
                buf.remove(0);
                continue;
            }
            match parse_hex_at(buf) {
                HeaderParse::NeedMore => return None,
                HeaderParse::Invalid => {
                    buf.remove(0);
                    continue;
                }
                HeaderParse::Header(header, len) => {
                    buf.drain(..len);
                    return Some(header);
                }
            }
        } else if buf[1] == ZDLE {
            if buf.len() < 3 {
                return None;
            }
            if buf[2] == ZBIN {
                match parse_binary_at(buf, 16) {
                    HeaderParse::NeedMore => return None,
                    HeaderParse::Invalid => {
                        buf.remove(0);
                        continue;
                    }
                    HeaderParse::Header(header, len) => {
                        buf.drain(..len);
                        return Some(header);
                    }
                }
            } else if buf[2] == ZBIN32 {
                match parse_binary_at(buf, 32) {
                    HeaderParse::NeedMore => return None,
                    HeaderParse::Invalid => {
                        buf.remove(0);
                        continue;
                    }
                    HeaderParse::Header(header, len) => {
                        buf.drain(..len);
                        return Some(header);
                    }
                }
            } else {
                buf.remove(0);
                continue;
            }
        } else {
            buf.remove(0);
            continue;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SubpacketParse {
    NeedMore,
    Parsed {
        payload: Vec<u8>,
        ending: u8,
        consumed: usize,
    },
    BadCrc {
        ending: u8,
        consumed: usize,
    },
}

fn encode_subpacket(payload: &[u8], ending: u8, crc_bits: u8) -> Vec<u8> {
    let mut crc_input = Vec::with_capacity(payload.len() + 1);
    crc_input.extend_from_slice(payload);
    crc_input.push(ending);
    let crc = crc_bytes(&crc_input, crc_bits);
    let mut out = zdle_encode(payload);
    out.push(ZDLE);
    out.push(ending);
    out.extend_from_slice(&zdle_encode(&crc));
    out
}

fn parse_subpacket(buf: &[u8], crc_bits: u8) -> SubpacketParse {
    let mut found = None;
    let mut index = 0;
    while index + 1 < buf.len() {
        if buf[index] == ZDLE && matches!(buf[index + 1], ZCRCE | ZCRCG | ZCRCQ | ZCRCW) {
            found = Some((index, buf[index + 1]));
            break;
        }
        index += 1;
    }
    let Some((zdle_pos, ending)) = found else {
        return SubpacketParse::NeedMore;
    };
    let crc_len = if crc_bits == 32 { 4 } else { 2 };
    let mut crc_index = zdle_pos + 2;
    let mut crc_bytes = Vec::with_capacity(crc_len);
    while crc_bytes.len() < crc_len {
        if crc_index >= buf.len() {
            return SubpacketParse::NeedMore;
        }
        if buf[crc_index] == ZDLE {
            let Some(&next) = buf.get(crc_index + 1) else {
                return SubpacketParse::NeedMore;
            };
            crc_bytes.push(next ^ 0x40);
            crc_index += 2;
        } else {
            crc_bytes.push(buf[crc_index]);
            crc_index += 1;
        }
    }
    let consumed = crc_index;
    let Some(payload) = zdle_decode(&buf[..zdle_pos]) else {
        return SubpacketParse::BadCrc { ending, consumed };
    };
    let mut crc_input = Vec::with_capacity(payload.len() + 1);
    crc_input.extend_from_slice(&payload);
    crc_input.push(ending);
    if crc_ok(&crc_input, &crc_bytes, crc_bits) {
        SubpacketParse::Parsed {
            payload,
            ending,
            consumed,
        }
    } else {
        SubpacketParse::BadCrc { ending, consumed }
    }
}

fn u32_from_le(data: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*data)
}

fn u32_to_le(value: u32) -> [u8; 4] {
    value.to_le_bytes()
}

fn zrinit_data() -> [u8; 4] {
    [
        (ZRINIT_BUFFER_SIZE & 0xff) as u8,
        (ZRINIT_BUFFER_SIZE >> 8) as u8,
        0,
        ZRINIT_FLAGS,
    ]
}

// ---------------------------------------------------------------------------
// Formatting and file-name safety
// ---------------------------------------------------------------------------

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

fn format_progress(transferred: u64, total: Option<u64>) -> String {
    match total {
        None | Some(0) => format_bytes(transferred),
        Some(total) => {
            let percent = if total == 0 {
                0
            } else {
                ((transferred as u128 * 100) / total as u128).min(100)
            };
            format!(
                "{percent}% ({} / {})",
                format_bytes(transferred),
                format_bytes(total)
            )
        }
    }
}

fn is_reserved_windows_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or("");
    matches!(stem, "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0')
}

fn safe_offered_name(offered: &str) -> String {
    let leaf = offered.rsplit(['/', '\\']).next().unwrap_or("");
    let replaced: String = leaf
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = replaced.trim();
    let mut safe = trimmed.trim_end_matches(['.', ' ']).to_string();
    if is_reserved_windows_name(&safe) {
        safe = format!("_{safe}");
    }
    if safe.is_empty() || safe == "." || safe == ".." {
        "zmodem-download".into()
    } else {
        safe
    }
}

struct OfferInfo {
    name: String,
    size: Option<u64>,
}

fn parse_offer_payload(payload: &[u8]) -> Result<OfferInfo, String> {
    let nul = payload
        .iter()
        .position(|&byte| byte == 0)
        .ok_or_else(|| "invalid ZFILE payload: missing name terminator".to_string())?;
    let raw_name = String::from_utf8_lossy(&payload[..nul]);
    let rest = String::from_utf8_lossy(&payload[nul + 1..]);
    let mut parts = rest.split_whitespace();
    let size = parts.next().and_then(|value| value.parse::<u64>().ok());
    let _mtime = parts.next();
    let _mode = parts.next();
    let _serial = parts.next();
    let _files_remaining = parts.next();
    let _bytes_remaining = parts.next();
    Ok(OfferInfo {
        name: safe_offered_name(&raw_name),
        size,
    })
}

#[derive(Clone)]
struct SendFile {
    path: PathBuf,
    name: String,
    size: u64,
    mtime: u64,
}

fn describe_file(path: PathBuf) -> Result<SendFile, String> {
    let metadata = std::fs::metadata(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    let size = metadata.len();
    if size > u32::MAX as u64 {
        return Err(format!("{} is too large for ZMODEM", path.display()));
    }
    let mtime = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    Ok(SendFile {
        path,
        name,
        size,
        mtime,
    })
}

fn build_offer_payload(file: &SendFile, files_remaining: u64, bytes_remaining: u64) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(file.name.as_bytes());
    out.push(0);
    let mut pieces = vec![
        file.size.to_string(),
        if file.mtime > 0 {
            format!("{:o}", file.mtime)
        } else {
            "0".to_string()
        },
        "0".to_string(),
        "0".to_string(),
    ];
    if files_remaining > 0 {
        pieces.push(files_remaining.to_string());
        if bytes_remaining > 0 {
            pieces.push(bytes_remaining.to_string());
        }
    }
    out.extend_from_slice(pieces.join(" ").as_bytes());
    out
}

// ---------------------------------------------------------------------------
// Backends: link and file dialogs
// ---------------------------------------------------------------------------

enum LinkError {
    Retry,
    Fatal(String),
}

trait Link {
    fn send(&mut self, bytes: &[u8]) -> Result<(), LinkError>;
}

struct ServiceLink {
    service: Arc<AppService>,
    session_id: String,
}

impl Link for ServiceLink {
    fn send(&mut self, bytes: &[u8]) -> Result<(), LinkError> {
        match self.service.write_binary(&self.session_id, bytes) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::Retry => Err(LinkError::Retry),
            Err(error) => Err(LinkError::Fatal(format!(
                "cannot send to the session: {}",
                error.message()
            ))),
        }
    }
}

trait Picker {
    fn pick_save(&mut self, default_name: &str) -> Option<PathBuf>;
    fn pick_files(&mut self) -> Vec<PathBuf>;
}

struct RfdPicker;

impl Picker for RfdPicker {
    fn pick_save(&mut self, default_name: &str) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_file_name(default_name)
            .save_file()
    }

    fn pick_files(&mut self) -> Vec<PathBuf> {
        rfd::FileDialog::new().pick_files().unwrap_or_default()
    }
}

// ---------------------------------------------------------------------------
// Session state machine
// ---------------------------------------------------------------------------

struct ActiveFile {
    file: File,
    name: String,
    size: Option<u64>,
    written: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RxPhase {
    BetweenFiles,
    ZsinitData,
    ZfileData,
    DataHeaders,
    DataSubpackets,
    WaitOO,
}

struct RecvFlow {
    phase: RxPhase,
    crc_bits: u8,
    file: Option<ActiveFile>,
    files_received: u32,
    data_errors: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TxPhase {
    WaitZack,
    WaitZrpos,
    WaitZrinit,
    WaitZfin,
}

struct SendFlow {
    phase: TxPhase,
    files: Vec<SendFile>,
    index: usize,
    bytes_remaining: u64,
    sent_files: u32,
    canceled_by_user: bool,
}

enum Flow {
    Receive(RecvFlow),
    Send(SendFlow),
}

impl Flow {
    fn wants_subpacket(&self) -> bool {
        matches!(
            self,
            Flow::Receive(recv)
                if matches!(
                    recv.phase,
                    RxPhase::ZsinitData | RxPhase::ZfileData | RxPhase::DataSubpackets
                )
        )
    }

    fn crc_bits(&self) -> u8 {
        match self {
            Flow::Receive(recv) => recv.crc_bits,
            Flow::Send(_) => 16,
        }
    }
}

struct Session {
    flow: Flow,
    inbuf: Vec<u8>,
    last_activity: Instant,
}

enum StepOutcome {
    Continue,
    Ended(Vec<u8>),
}

enum LoopResult {
    Continue,
    Ended(Vec<u8>),
    Failed,
}

fn is_ignored_input_byte(byte: u8) -> bool {
    matches!(byte, XON | 0x91 | XOFF | 0x93)
}

fn find_common_start(buf: &[u8]) -> Option<usize> {
    if buf.len() < COMMON_ZM_HEX_START.len() {
        return None;
    }
    buf.windows(COMMON_ZM_HEX_START.len())
        .position(|window| window == COMMON_ZM_HEX_START)
}

fn common_start_suffix_len(buf: &[u8]) -> usize {
    let max = buf.len().min(COMMON_ZM_HEX_START.len());
    for len in (1..=max).rev() {
        if buf[buf.len() - len..] == COMMON_ZM_HEX_START[..len] {
            return len;
        }
    }
    0
}

pub struct ZmodemController {
    link: Box<dyn Link>,
    picker: Box<dyn Picker>,
    session: Option<Session>,
    probe: Vec<u8>,
    notices: Vec<XmodemNotice>,
    pending_out: VecDeque<Vec<u8>>,
    can_run: u32,
    last_progress: Option<Instant>,
}

impl ZmodemController {
    pub fn new(session_id: String, service: Arc<AppService>) -> Self {
        Self::with_parts(
            Box::new(ServiceLink {
                service,
                session_id,
            }),
            Box::new(RfdPicker),
        )
    }

    fn with_parts(link: Box<dyn Link>, picker: Box<dyn Picker>) -> Self {
        Self {
            link,
            picker,
            session: None,
            probe: Vec::new(),
            notices: Vec::new(),
            pending_out: VecDeque::new(),
            can_run: 0,
            last_progress: None,
        }
    }

    /// Feed raw session output. Returns the bytes that should still be shown
    /// on the terminal.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut rest = bytes;
        while !rest.is_empty() {
            if self.session.is_some() {
                let mut cut = rest.len();
                for (index, &byte) in rest.iter().enumerate() {
                    if byte == CAN {
                        self.can_run += 1;
                        if self.can_run >= 5 {
                            cut = index;
                            break;
                        }
                    } else {
                        self.can_run = 0;
                    }
                }
                if cut > 0 {
                    self.append_session_input(&rest[..cut]);
                    if let Some(session) = self.session.as_mut() {
                        session.last_activity = Instant::now();
                    }
                }
                if cut < rest.len() {
                    self.peer_abort();
                    rest = &rest[cut + 1..];
                    while let Some((&first, tail)) = rest.split_first() {
                        if first == CAN || first == BS {
                            rest = tail;
                        } else {
                            break;
                        }
                    }
                    continue;
                }
                self.drive(&mut out);
                break;
            } else {
                self.feed_idle(rest, &mut out);
                break;
            }
        }
        out
    }

    #[allow(dead_code)]
    pub fn is_active(&self) -> bool {
        self.session.is_some()
    }

    pub fn has_transfer(&self) -> bool {
        self.session.is_some()
    }

    pub fn cancel(&mut self) {
        if self.session.is_none() {
            return;
        }
        self.session = None;
        self.probe.clear();
        self.pending_out.clear();
        self.can_run = 0;
        self.last_progress = None;
        self.notice("ZMODEM: transfer canceled", XmodemNoticeKind::Success);
        self.send_abort_best_effort();
    }

    pub fn session_ended(&mut self) {
        self.session = None;
        self.probe.clear();
        self.pending_out.clear();
        self.can_run = 0;
        self.last_progress = None;
    }

    pub fn take_notices(&mut self) -> Vec<XmodemNotice> {
        if let Err(error) = self.flush_pending() {
            self.fail_with_abort(error);
        }
        let timed_out = self
            .session
            .as_ref()
            .is_some_and(|session| session.last_activity.elapsed() >= PEER_TIMEOUT);
        if timed_out {
            self.fail_with_abort("timed out waiting for the other side");
        }
        std::mem::take(&mut self.notices)
    }

    // -- outbound plumbing -------------------------------------------------

    fn try_send_now(&mut self, bytes: &[u8]) -> Result<(), Option<String>> {
        for _ in 0..WRITE_RETRIES {
            match self.link.send(bytes) {
                Ok(()) => return Ok(()),
                Err(LinkError::Retry) => continue,
                Err(LinkError::Fatal(message)) => return Err(Some(message)),
            }
        }
        Err(None)
    }

    fn send_wire(&mut self, bytes: &[u8]) -> Result<(), String> {
        if bytes.is_empty() {
            return Ok(());
        }
        if !self.pending_out.is_empty() {
            self.pending_out.push_back(bytes.to_vec());
            return Ok(());
        }
        match self.try_send_now(bytes) {
            Ok(()) => Ok(()),
            Err(None) => {
                self.pending_out.push_back(bytes.to_vec());
                Ok(())
            }
            Err(Some(message)) => Err(message),
        }
    }

    fn flush_pending(&mut self) -> Result<(), String> {
        loop {
            let Some(chunk) = self.pending_out.pop_front() else {
                return Ok(());
            };
            match self.link.send(&chunk) {
                Ok(()) => {}
                Err(LinkError::Retry) => {
                    self.pending_out.push_front(chunk);
                    return Ok(());
                }
                Err(LinkError::Fatal(message)) => {
                    self.pending_out.clear();
                    return Err(message);
                }
            }
        }
    }

    fn send_abort_best_effort(&mut self) {
        for _ in 0..WRITE_RETRIES {
            match self.link.send(&CANCEL_SEQUENCE) {
                Ok(()) => return,
                Err(LinkError::Retry) => continue,
                Err(LinkError::Fatal(_)) => return,
            }
        }
    }

    fn notice(&mut self, message: impl Into<String>, kind: XmodemNoticeKind) {
        self.notices.push(XmodemNotice {
            message: message.into(),
            kind,
        });
    }

    fn maybe_progress(&mut self, message: String, force: bool) {
        let now = Instant::now();
        let due = force
            || self
                .last_progress
                .is_none_or(|last| now.duration_since(last) >= PROGRESS_INTERVAL);
        if due {
            self.last_progress = Some(now);
            self.notice(message, XmodemNoticeKind::Active);
        }
    }

    fn fail_with_abort(&mut self, message: impl Into<String>) {
        self.notice(
            format!("ZMODEM failed: {}", message.into()),
            XmodemNoticeKind::Error,
        );
        self.session = None;
        self.probe.clear();
        self.pending_out.clear();
        self.can_run = 0;
        self.last_progress = None;
        self.send_abort_best_effort();
    }

    fn peer_abort(&mut self) {
        self.notice(
            "ZMODEM failed: the other side canceled the transfer",
            XmodemNoticeKind::Error,
        );
        self.session = None;
        self.probe.clear();
        self.pending_out.clear();
        self.can_run = 0;
        self.last_progress = None;
    }

    // -- input plumbing ----------------------------------------------------

    fn append_session_input(&mut self, bytes: &[u8]) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        for &byte in bytes {
            if !is_ignored_input_byte(byte) {
                session.inbuf.push(byte);
            }
        }
    }

    fn feed_idle(&mut self, bytes: &[u8], out: &mut Vec<u8>) {
        self.probe.extend_from_slice(bytes);
        loop {
            let Some(pos) = find_common_start(&self.probe) else {
                let keep = common_start_suffix_len(&self.probe);
                let emit_len = self.probe.len() - keep;
                out.extend_from_slice(&self.probe[..emit_len]);
                self.probe.drain(..emit_len);
                return;
            };
            if pos > 0 {
                out.extend_from_slice(&self.probe[..pos]);
                self.probe.drain(..pos);
            }
            match parse_hex_at(&self.probe) {
                HeaderParse::NeedMore => return,
                HeaderParse::Invalid => {
                    let first = self.probe.remove(0);
                    out.push(first);
                    continue;
                }
                HeaderParse::Header(header, len) => {
                    if header.typenum == ZRQINIT || header.typenum == ZRINIT {
                        let rest: Vec<u8> = self.probe.drain(len..).collect();
                        self.probe.clear();
                        self.start_session(header, &rest, out);
                        return;
                    }
                    let first = self.probe.remove(0);
                    out.push(first);
                }
            }
        }
    }

    fn start_session(&mut self, header: Header, rest: &[u8], out: &mut Vec<u8>) {
        self.can_run = 0;
        if header.typenum == ZRQINIT {
            let session = Session {
                flow: Flow::Receive(RecvFlow {
                    phase: RxPhase::BetweenFiles,
                    crc_bits: 16,
                    file: None,
                    files_received: 0,
                    data_errors: 0,
                }),
                inbuf: Vec::new(),
                last_activity: Instant::now(),
            };
            self.notice(
                "ZMODEM: waiting for a file offer…",
                XmodemNoticeKind::Active,
            );
            let zrinit = encode_hex(ZRINIT, zrinit_data());
            if let Err(error) = self.send_wire(&zrinit) {
                self.fail_with_abort(error);
                return;
            }
            self.session = Some(session);
            self.append_session_input(rest);
            self.drive(out);
        } else if header.typenum == ZRINIT {
            self.start_send_session(header, rest, out);
        }
    }

    fn start_send_session(&mut self, header: Header, rest: &[u8], out: &mut Vec<u8>) {
        self.notice("ZMODEM: choose files to send…", XmodemNoticeKind::Active);
        let paths = self.picker.pick_files();
        if paths.is_empty() {
            let session = Session {
                flow: Flow::Send(SendFlow {
                    phase: TxPhase::WaitZfin,
                    files: Vec::new(),
                    index: 0,
                    bytes_remaining: 0,
                    sent_files: 0,
                    canceled_by_user: true,
                }),
                inbuf: Vec::new(),
                last_activity: Instant::now(),
            };
            if let Err(error) = self.send_wire(&encode_hex(ZFIN, [0; 4])) {
                self.fail_with_abort(error);
                return;
            }
            self.session = Some(session);
            self.append_session_input(rest);
            self.drive(out);
            return;
        }
        let mut files = Vec::with_capacity(paths.len());
        for path in paths {
            match describe_file(path) {
                Ok(file) => files.push(file),
                Err(error) => {
                    self.fail_with_abort(error);
                    return;
                }
            }
        }
        let bytes_remaining: u64 = files.iter().map(|file| file.size).sum();
        let mut flow = SendFlow {
            phase: TxPhase::WaitZrpos,
            files,
            index: 0,
            bytes_remaining,
            sent_files: 0,
            canceled_by_user: false,
        };
        if header.data[3] & ZRINIT_ESCCTL == 0 {
            let mut wire = encode_hex(ZSINIT, [0, 0, 0, ZSINIT_ESCCTL]);
            wire.extend_from_slice(&encode_subpacket(&[0], ZCRCW, 16));
            if let Err(error) = self.send_wire(&wire) {
                self.fail_with_abort(error);
                return;
            }
            flow.phase = TxPhase::WaitZack;
        } else if let Err(error) = self.send_current_offer(&mut flow) {
            self.fail_with_abort(error);
            return;
        }
        let session = Session {
            flow: Flow::Send(flow),
            inbuf: Vec::new(),
            last_activity: Instant::now(),
        };
        self.session = Some(session);
        self.append_session_input(rest);
        self.drive(out);
    }

    fn drive(&mut self, out: &mut Vec<u8>) {
        let Some(mut session) = self.session.take() else {
            return;
        };
        match self.run_session_loop(&mut session) {
            LoopResult::Continue => {
                self.session = Some(session);
            }
            LoopResult::Ended(trailing) => {
                out.extend_from_slice(&trailing);
                self.after_session();
            }
            LoopResult::Failed => {
                self.after_session();
            }
        }
    }

    fn after_session(&mut self) {
        self.session = None;
        self.probe.clear();
        self.can_run = 0;
        self.last_progress = None;
    }

    fn run_session_loop(&mut self, session: &mut Session) -> LoopResult {
        loop {
            if let Flow::Receive(recv) = &session.flow
                && recv.phase == RxPhase::WaitOO
            {
                while let Some(&byte) = session.inbuf.first() {
                    if matches!(byte, 0x0d | 0x0a | 0x8a | 0x8d) {
                        session.inbuf.remove(0);
                    } else {
                        break;
                    }
                }
                if session.inbuf.is_empty() {
                    return LoopResult::Continue;
                }
                if session.inbuf[0] == OVER_AND_OUT[0] {
                    if session.inbuf.len() < 2 {
                        return LoopResult::Continue;
                    }
                    if session.inbuf[1] != OVER_AND_OUT[1] {
                        let trailing = std::mem::take(&mut session.inbuf);
                        if let Flow::Receive(recv) = &session.flow {
                            self.emit_receive_summary(recv.files_received);
                        }
                        return LoopResult::Ended(trailing);
                    }
                    session.inbuf.drain(..2);
                }
                let trailing = std::mem::take(&mut session.inbuf);
                if let Flow::Receive(recv) = &session.flow {
                    self.emit_receive_summary(recv.files_received);
                }
                return LoopResult::Ended(trailing);
            }

            let wants_subpacket = session.flow.wants_subpacket();
            if wants_subpacket {
                let crc_bits = session.flow.crc_bits();
                match parse_subpacket(&session.inbuf, crc_bits) {
                    SubpacketParse::NeedMore => return LoopResult::Continue,
                    SubpacketParse::Parsed {
                        payload,
                        ending,
                        consumed,
                    } => {
                        session.inbuf.drain(..consumed);
                        session.last_activity = Instant::now();
                        let outcome = self.handle_subpacket(session, payload, ending);
                        if let Err(error) = outcome {
                            self.fail_with_abort(error);
                            return LoopResult::Failed;
                        }
                    }
                    SubpacketParse::BadCrc { ending, consumed } => {
                        session.inbuf.drain(..consumed);
                        session.last_activity = Instant::now();
                        if let Err(error) = self.handle_bad_subpacket(session, ending) {
                            self.fail_with_abort(error);
                            return LoopResult::Failed;
                        }
                    }
                }
            } else {
                let Some(header) = take_header(&mut session.inbuf) else {
                    return LoopResult::Continue;
                };
                session.last_activity = Instant::now();
                let outcome = match &mut session.flow {
                    Flow::Receive(_) => self.handle_receive_header(session, header),
                    Flow::Send(_) => self.handle_send_header(session, header),
                };
                match outcome {
                    Ok(StepOutcome::Continue) => {}
                    Ok(StepOutcome::Ended(trailing)) => return LoopResult::Ended(trailing),
                    Err(error) => {
                        self.fail_with_abort(error);
                        return LoopResult::Failed;
                    }
                }
            }
        }
    }

    // -- receiver ----------------------------------------------------------

    fn emit_receive_summary(&mut self, received: u32) {
        let message = if received > 0 {
            format!(
                "ZMODEM: received {received} file{}",
                if received == 1 { "" } else { "s" }
            )
        } else {
            "ZMODEM: receive session ended".to_string()
        };
        self.notice(message, XmodemNoticeKind::Success);
    }

    fn send_zrinit(&mut self) -> Result<(), String> {
        self.send_wire(&encode_hex(ZRINIT, zrinit_data()))
    }

    fn send_zrpos(&mut self, offset: u64) -> Result<(), String> {
        if offset > u32::MAX as u64 {
            return Err("transfer is too large for ZMODEM".into());
        }
        let wire = encode_hex(ZRPOS, u32_to_le(offset as u32));
        self.send_wire(&wire)
    }

    fn send_zack(&mut self, offset: u64) -> Result<(), String> {
        if offset > u32::MAX as u64 {
            return Err("transfer is too large for ZMODEM".into());
        }
        let wire = encode_hex(ZACK, u32_to_le(offset as u32));
        self.send_wire(&wire)
    }

    fn handle_receive_header(
        &mut self,
        session: &mut Session,
        header: Header,
    ) -> Result<StepOutcome, String> {
        let Flow::Receive(recv) = &mut session.flow else {
            return Ok(StepOutcome::Continue);
        };
        match header.typenum {
            ZRQINIT => {
                if recv.phase == RxPhase::BetweenFiles {
                    self.send_zrinit()?;
                }
            }
            ZSINIT => {
                if recv.phase == RxPhase::BetweenFiles || recv.phase == RxPhase::DataHeaders {
                    recv.crc_bits = header.crc_bits;
                    recv.phase = RxPhase::ZsinitData;
                }
            }
            ZFILE => {
                if recv.phase == RxPhase::BetweenFiles {
                    recv.crc_bits = header.crc_bits;
                    recv.phase = RxPhase::ZfileData;
                }
            }
            ZDATA => {
                let offset = u32_from_le(&header.data) as u64;
                if let Some(file) = recv.file.as_ref() {
                    if recv.phase == RxPhase::DataHeaders && offset == file.written {
                        recv.crc_bits = header.crc_bits;
                        recv.phase = RxPhase::DataSubpackets;
                    } else if recv.phase == RxPhase::DataHeaders {
                        let written = file.written;
                        self.send_zrpos(written)?;
                    }
                }
            }
            ZEOF => {
                let offset = u32_from_le(&header.data) as u64;
                let mut mismatch = None;
                let mut finished = None;
                if let Some(file) = recv.file.as_mut() {
                    if offset == file.written {
                        file.file
                            .flush()
                            .map_err(|error| format!("cannot write {}: {error}", file.name))?;
                        file.file
                            .set_len(file.written)
                            .map_err(|error| format!("cannot write {}: {error}", file.name))?;
                        finished = Some((file.name.clone(), file.written));
                    } else {
                        mismatch = Some(file.written);
                    }
                }
                if let Some(written) = mismatch {
                    self.send_zrpos(written)?;
                    recv.phase = RxPhase::DataHeaders;
                } else if let Some((name, written)) = finished {
                    recv.file = None;
                    recv.files_received += 1;
                    recv.phase = RxPhase::BetweenFiles;
                    self.notice(
                        format!("ZMODEM received {} ({})", name, format_bytes(written)),
                        XmodemNoticeKind::Success,
                    );
                    self.send_zrinit()?;
                }
            }
            ZFIN => {
                if recv.phase != RxPhase::WaitOO {
                    recv.file = None;
                    self.send_wire(&encode_hex(ZFIN, [0; 4]))?;
                    recv.phase = RxPhase::WaitOO;
                }
            }
            ZABORT | ZFERR => {
                return Err("the other side aborted the transfer".into());
            }
            ZNAK | ZRINIT | ZACK | ZSKIP => {}
            _ => {}
        }
        Ok(StepOutcome::Continue)
    }

    fn handle_subpacket(
        &mut self,
        session: &mut Session,
        payload: Vec<u8>,
        ending: u8,
    ) -> Result<(), String> {
        let Flow::Receive(recv) = &mut session.flow else {
            return Ok(());
        };
        match recv.phase {
            RxPhase::ZsinitData => {
                recv.phase = RxPhase::BetweenFiles;
                self.send_wire(&encode_hex(ZACK, [0; 4]))?;
                Ok(())
            }
            RxPhase::ZfileData => {
                let info = parse_offer_payload(&payload)?;
                let offered = match info.size {
                    Some(size) => format!("ZMODEM: {} offered ({})", info.name, format_bytes(size)),
                    None => format!("ZMODEM: {} offered", info.name),
                };
                self.notice(offered, XmodemNoticeKind::Active);
                let picked = self.picker.pick_save(&info.name);
                match picked {
                    None => {
                        self.send_wire(&encode_hex(ZSKIP, [0; 4]))?;
                        self.notice(
                            format!("ZMODEM: skipped {}", info.name),
                            XmodemNoticeKind::Active,
                        );
                        recv.phase = RxPhase::BetweenFiles;
                    }
                    Some(path) => {
                        let file = OpenOptions::new()
                            .write(true)
                            .create(true)
                            .truncate(true)
                            .open(&path)
                            .map_err(|error| {
                                format!("cannot create {}: {error}", path.display())
                            })?;
                        recv.file = Some(ActiveFile {
                            file,
                            name: info.name,
                            size: info.size,
                            written: 0,
                        });
                        recv.phase = RxPhase::DataHeaders;
                        recv.data_errors = 0;
                        self.last_progress = None;
                        self.send_zrpos(0)?;
                    }
                }
                session.last_activity = Instant::now();
                Ok(())
            }
            RxPhase::DataSubpackets => {
                let frame_end = matches!(ending, ZCRCE | ZCRCW);
                let ack_expected = matches!(ending, ZCRCQ | ZCRCW);
                let Some(file) = recv.file.as_mut() else {
                    return Ok(());
                };
                if !payload.is_empty() {
                    file.file
                        .write_all(&payload)
                        .map_err(|error| format!("cannot write {}: {error}", file.name))?;
                    file.written += payload.len() as u64;
                }
                let written = file.written;
                let name = file.name.clone();
                let size = file.size;
                recv.data_errors = 0;
                let progress = format!(
                    "ZMODEM receiving {name}: {}",
                    format_progress(written, size)
                );
                self.maybe_progress(progress, frame_end);
                if ack_expected {
                    self.send_zack(written)?;
                }
                if frame_end {
                    recv.phase = RxPhase::DataHeaders;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn handle_bad_subpacket(&mut self, session: &mut Session, _ending: u8) -> Result<(), String> {
        let Flow::Receive(recv) = &mut session.flow else {
            return Ok(());
        };
        if recv.phase != RxPhase::DataSubpackets {
            return Err("corrupted ZMODEM packet".into());
        }
        recv.data_errors += 1;
        if recv.data_errors > MAX_DATA_ERRORS {
            return Err("too many corrupted data packets".into());
        }
        let Some(file) = recv.file.as_ref() else {
            return Ok(());
        };
        let written = file.written;
        recv.phase = RxPhase::DataHeaders;
        self.send_zrpos(written)
    }

    // -- sender ------------------------------------------------------------

    fn send_current_offer(&mut self, flow: &mut SendFlow) -> Result<(), String> {
        let Some(file) = flow.files.get(flow.index) else {
            return Err("no file left to offer".into());
        };
        if file.size > u32::MAX as u64 {
            return Err("file is too large for ZMODEM".into());
        }
        let files_remaining = (flow.files.len() - flow.index) as u64;
        let payload = build_offer_payload(file, files_remaining, flow.bytes_remaining);
        let mut wire = encode_binary16(ZFILE, [0, 0, 0, 0]);
        wire.extend_from_slice(&encode_subpacket(&payload, ZCRCW, 16));
        self.send_wire(&wire)?;
        flow.phase = TxPhase::WaitZrpos;
        self.last_progress = None;
        Ok(())
    }

    fn offer_current_or_close(&mut self, flow: &mut SendFlow) -> Result<(), String> {
        if flow.index < flow.files.len() {
            self.send_current_offer(flow)
        } else {
            self.send_wire(&encode_hex(ZFIN, [0; 4]))?;
            flow.phase = TxPhase::WaitZfin;
            Ok(())
        }
    }

    fn send_file_from(&mut self, flow: &mut SendFlow, offset: u64) -> Result<(), String> {
        let Some(file_info) = flow.files.get(flow.index).cloned() else {
            return Err("no file left to send".into());
        };
        let size = file_info.size;
        if offset > size {
            return Err(format!(
                "requested offset {offset} is past the end of {}",
                file_info.name
            ));
        }
        let mut file = File::open(&file_info.path)
            .map_err(|error| format!("cannot open {}: {error}", file_info.path.display()))?;
        if offset > 0 {
            file.seek(SeekFrom::Start(offset))
                .map_err(|error| format!("cannot read {}: {error}", file_info.path.display()))?;
        }
        let mut batch = Vec::new();
        batch.extend_from_slice(&encode_binary16(ZDATA, u32_to_le(offset as u32)));
        let mut current = offset;
        self.last_progress = None;
        if current >= size {
            batch.extend_from_slice(&encode_subpacket(&[], ZCRCE, 16));
            let progress = format!(
                "ZMODEM sending {}: {}",
                file_info.name,
                format_progress(current, Some(size))
            );
            self.maybe_progress(progress, true);
        } else {
            let mut buf = vec![0u8; MAX_CHUNK];
            while current < size {
                let want = ((size - current) as usize).min(MAX_CHUNK);
                file.read_exact(&mut buf[..want]).map_err(|error| {
                    if error.kind() == std::io::ErrorKind::UnexpectedEof {
                        format!("{} ended before its reported size", file_info.name)
                    } else {
                        format!("cannot read {}: {error}", file_info.path.display())
                    }
                })?;
                current += want as u64;
                let ending = if current >= size { ZCRCE } else { ZCRCG };
                let encoded = encode_subpacket(&buf[..want], ending, 16);
                batch.extend_from_slice(&encoded);
                let progress = format!(
                    "ZMODEM sending {}: {}",
                    file_info.name,
                    format_progress(current, Some(size))
                );
                self.maybe_progress(progress, current >= size);
                if batch.len() >= OUTBATCH_LIMIT {
                    self.send_wire(&batch)?;
                    batch.clear();
                }
            }
        }
        batch.extend_from_slice(&encode_hex(ZEOF, u32_to_le(size as u32)));
        if !batch.is_empty() {
            self.send_wire(&batch)?;
        }
        flow.phase = TxPhase::WaitZrinit;
        Ok(())
    }

    fn handle_send_header(
        &mut self,
        session: &mut Session,
        header: Header,
    ) -> Result<StepOutcome, String> {
        let Flow::Send(flow) = &mut session.flow else {
            return Ok(StepOutcome::Continue);
        };
        match header.typenum {
            ZACK => {
                if flow.phase == TxPhase::WaitZack {
                    self.send_current_offer(flow)?;
                }
            }
            ZRPOS => {
                let offset = u32_from_le(&header.data) as u64;
                if flow.files.is_empty() {
                    return Ok(StepOutcome::Continue);
                }
                if !matches!(flow.phase, TxPhase::WaitZrpos | TxPhase::WaitZrinit) {
                    return Ok(StepOutcome::Continue);
                }
                let size = flow.files[flow.index].size;
                if offset > size {
                    return Err(format!(
                        "the receiver asked for offset {offset}, past the end of the file"
                    ));
                }
                self.send_file_from(flow, offset)?;
                session.last_activity = Instant::now();
            }
            ZSKIP => {
                if flow.phase != TxPhase::WaitZrpos {
                    return Ok(StepOutcome::Continue);
                }
                let Some(file) = flow.files.get(flow.index) else {
                    return Ok(StepOutcome::Continue);
                };
                let name = file.name.clone();
                let size = file.size;
                self.notice(
                    format!("ZMODEM: peer skipped {name}"),
                    XmodemNoticeKind::Active,
                );
                flow.bytes_remaining = flow.bytes_remaining.saturating_sub(size);
                flow.index += 1;
                self.offer_current_or_close(flow)?;
                session.last_activity = Instant::now();
            }
            ZRINIT => {
                if flow.phase == TxPhase::WaitZrinit {
                    if let Some(file) = flow.files.get(flow.index) {
                        let name = file.name.clone();
                        let size = file.size;
                        self.notice(
                            format!("ZMODEM sent {name} ({})", format_bytes(size)),
                            XmodemNoticeKind::Active,
                        );
                        flow.bytes_remaining = flow.bytes_remaining.saturating_sub(size);
                        flow.sent_files += 1;
                    }
                    flow.index += 1;
                    self.offer_current_or_close(flow)?;
                    session.last_activity = Instant::now();
                }
            }
            ZFIN => {
                if flow.phase == TxPhase::WaitZfin {
                    self.send_wire(&OVER_AND_OUT)?;
                    let canceled = flow.canceled_by_user;
                    let sent = flow.sent_files;
                    let message = if canceled {
                        "ZMODEM: send canceled".to_string()
                    } else {
                        format!(
                            "ZMODEM: sent {sent} file{}",
                            if sent == 1 { "" } else { "s" }
                        )
                    };
                    self.notice(message, XmodemNoticeKind::Success);
                    let trailing = std::mem::take(&mut session.inbuf);
                    return Ok(StepOutcome::Ended(trailing));
                }
            }
            _ => {}
        }
        Ok(StepOutcome::Continue)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use tempfile::tempdir;

    struct MemLink {
        sent: Rc<RefCell<Vec<u8>>>,
    }

    impl Link for MemLink {
        fn send(&mut self, bytes: &[u8]) -> Result<(), LinkError> {
            self.sent.borrow_mut().extend_from_slice(bytes);
            Ok(())
        }
    }

    struct TestPicker {
        save: RefCell<VecDeque<Option<PathBuf>>>,
        files: RefCell<Vec<PathBuf>>,
    }

    impl Picker for TestPicker {
        fn pick_save(&mut self, _default_name: &str) -> Option<PathBuf> {
            self.save.borrow_mut().pop_front().flatten()
        }

        fn pick_files(&mut self) -> Vec<PathBuf> {
            std::mem::take(&mut *self.files.borrow_mut())
        }
    }

    fn take_sent(sent: &Rc<RefCell<Vec<u8>>>) -> Vec<u8> {
        std::mem::take(&mut *sent.borrow_mut())
    }

    /// Mirror the receiver's input stage, which strips XON/XOFF bytes.
    fn strip_wire(bytes: &[u8]) -> Vec<u8> {
        bytes
            .iter()
            .copied()
            .filter(|byte| !is_ignored_input_byte(*byte))
            .collect()
    }

    #[test]
    fn crc_vectors_and_endianness() {
        assert_eq!(crc16(b"123456789"), 0x31c3);
        assert_eq!(crc16(&[]), 0);
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(crc_bytes(b"123456789", 16), vec![0x31, 0xc3]);
        assert_eq!(crc_bytes(b"123456789", 32), vec![0x26, 0x39, 0xf4, 0xcb]);
        assert!(crc_ok(b"123456789", &[0x31, 0xc3], 16));
        assert!(crc_ok(b"123456789", &[0x26, 0x39, 0xf4, 0xcb], 32));
        assert!(!crc_ok(b"123456789", &[0x31, 0xc2], 16));
        let offset = u32_to_le(0x1234_5678);
        assert_eq!(offset, [0x78, 0x56, 0x34, 0x12]);
        assert_eq!(u32_from_le(&offset), 0x1234_5678);
    }

    #[test]
    fn zdle_escape_and_unescape() {
        let data: Vec<u8> = (0u8..=255).collect();
        let encoded = zdle_encode(&data);
        // Control bytes (0x00..=0x1f, 0x80..=0x9f) are escaped, printable
        // ASCII and 0xa0..=0xff are passed through.
        assert_eq!(encoded.len(), data.len() + 64);
        assert_eq!(zdle_decode(&encoded), Some(data));
        assert_eq!(
            zdle_encode(&[ZDLE, XON, XOFF]),
            vec![ZDLE, ZDLE ^ 0x40, ZDLE, XON ^ 0x40, ZDLE, XOFF ^ 0x40]
        );
        assert_eq!(zdle_encode(b"abc"), b"abc");
    }

    #[test]
    fn header_round_trips_across_fragments() {
        let hex = encode_hex(ZRINIT, zrinit_data());
        assert_eq!(&hex[..14], b"**\x18B0100200023");
        assert_eq!(parse_hex_at(&hex[..5]), HeaderParse::NeedMore);
        let mut buf = Vec::new();
        let mut parsed = None;
        for byte in &hex {
            buf.push(*byte);
            match parse_hex_at(&buf) {
                HeaderParse::NeedMore => {}
                HeaderParse::Header(header, len) => {
                    parsed = Some(header);
                    buf.drain(..len);
                    break;
                }
                HeaderParse::Invalid => panic!("unexpected invalid header"),
            }
        }
        let header = parsed.expect("hex header");
        assert_eq!(header.typenum, ZRINIT);
        assert_eq!(header.data, zrinit_data());
        assert_eq!(header.crc_bits, 16);

        let bin16 = encode_binary16(ZFILE, [0, 0, 0, 0]);
        let mut buf = Vec::new();
        let mut parsed = None;
        for byte in &bin16 {
            buf.push(*byte);
            if let Some(header) = take_header(&mut buf) {
                parsed = Some(header);
                break;
            }
        }
        assert_eq!(
            parsed,
            Some(Header {
                typenum: ZFILE,
                data: [0, 0, 0, 0],
                crc_bits: 16
            })
        );
        assert!(buf.is_empty());

        let bin32 = encode_binary32(ZDATA, u32_to_le(0x89ab_cdef));
        assert_eq!(&bin32[..3], &[ZPAD, ZDLE, ZBIN32]);
        let mut buf = bin32.clone();
        let header = take_header(&mut buf).expect("bin32 header");
        assert_eq!(header.typenum, ZDATA);
        assert_eq!(u32_from_le(&header.data), 0x89ab_cdef);
        assert_eq!(header.crc_bits, 32);
        assert!(buf.is_empty());

        // A corrupted header is rejected and resynchronization skips it.
        let mut bad = encode_hex(ZRQINIT, [0; 4]);
        bad[8] = if bad[8] == b'0' { b'1' } else { b'0' };
        let mut buf = bad;
        buf.extend_from_slice(&encode_hex(ZRINIT, zrinit_data()));
        let header = take_header(&mut buf).expect("second header survives");
        assert_eq!(header.typenum, ZRINIT);
    }

    #[test]
    fn subpacket_round_trips_and_detects_crc_errors() {
        let payload: Vec<u8> = (0u8..=255).chain([0x18, 0x11, 0x13, 0x0d, 0x0a]).collect();
        for crc_bits in [16u8, 32] {
            for ending in [ZCRCE, ZCRCG, ZCRCQ, ZCRCW] {
                let encoded = encode_subpacket(&payload, ending, crc_bits);
                assert!(encoded.contains(&ZDLE));
                let mut stream = Vec::new();
                let mut parsed = None;
                for byte in &encoded {
                    stream.push(*byte);
                    match parse_subpacket(&stream, crc_bits) {
                        SubpacketParse::NeedMore => {}
                        SubpacketParse::Parsed {
                            payload: got,
                            ending: got_ending,
                            consumed,
                        } => {
                            assert_eq!(consumed, encoded.len());
                            parsed = Some((got, got_ending));
                            break;
                        }
                        SubpacketParse::BadCrc { .. } => panic!("unexpected CRC failure"),
                    }
                }
                let (got, got_ending) = parsed.expect("subpacket");
                assert_eq!(got, payload);
                assert_eq!(got_ending, ending);

                let mut bad = encoded.clone();
                let last = bad.len() - 1;
                bad[last] ^= 0x40;
                match parse_subpacket(&bad, crc_bits) {
                    SubpacketParse::BadCrc { consumed, .. } => {
                        assert_eq!(consumed, bad.len());
                    }
                    other => panic!("expected CRC failure, got {other:?}"),
                }
            }
        }
    }

    #[test]
    fn offer_parsing_and_safe_file_names() {
        let payload = b"../evil\\dir:na<me?\x00123 644 100644 0 2 456";
        let info = parse_offer_payload(payload).expect("offer");
        assert_eq!(info.name, "dir_na_me_");
        assert_eq!(info.size, Some(123));
        assert_eq!(safe_offered_name("CON.txt"), "_CON.txt");
        assert_eq!(safe_offered_name(".."), "zmodem-download");
        assert_eq!(safe_offered_name("  name.  "), "name");
        assert_eq!(safe_offered_name("/tmp/a/b"), "b");

        let file = SendFile {
            path: PathBuf::from("/tmp/x"),
            name: "x.bin".into(),
            size: 10,
            mtime: 0o1234,
        };
        let built = build_offer_payload(&file, 1, 10);
        assert_eq!(built, b"x.bin\x0010 1234 0 0 1 10");
    }

    #[test]
    fn receive_round_trip() {
        let dir = tempdir().expect("tempdir");
        let target = dir.path().join("received.bin");
        let sent = Rc::new(RefCell::new(Vec::new()));
        let mut controller = ZmodemController::with_parts(
            Box::new(MemLink { sent: sent.clone() }),
            Box::new(TestPicker {
                save: RefCell::new(VecDeque::from([Some(target.clone())])),
                files: RefCell::new(Vec::new()),
            }),
        );

        // Ordinary bytes pass through before detection.
        assert_eq!(controller.feed(b"hello "), b"hello ");
        assert!(!controller.is_active());

        // Fragmented ZRQINIT header, with the common marker split across feeds.
        let zrqinit = encode_hex(ZRQINIT, [0; 4]);
        let mut out = Vec::new();
        for chunk in zrqinit.chunks(3) {
            out.extend_from_slice(&controller.feed(chunk));
        }
        assert!(out.is_empty(), "initial header must be suppressed");
        assert!(controller.is_active());
        assert!(controller.has_transfer());
        let reply = take_sent(&sent);
        let mut reply_buf = strip_wire(&reply);
        let zrinit = take_header(&mut reply_buf).expect("ZRINIT reply");
        assert_eq!(zrinit.typenum, ZRINIT);
        assert_eq!(zrinit.data[3] & ZRINIT_FLAGS, ZRINIT_FLAGS);
        assert!(reply_buf.is_empty());

        let data: Vec<u8> = (0u8..=255).cycle().take(20_000).collect();
        let offer = b"download.bin\x00".to_vec();
        let mut offer_payload = offer;
        offer_payload
            .extend_from_slice(format!("{} 0 0 0 1 {}", data.len(), data.len()).as_bytes());
        let mut wire = encode_binary16(ZFILE, [0, 0, 0, 0]);
        wire.extend_from_slice(&encode_subpacket(&offer_payload, ZCRCW, 16));
        // Feed the ZFILE header and data packet in arbitrary fragments.
        for chunk in wire.chunks(7) {
            assert!(controller.feed(chunk).is_empty());
        }
        let reply = take_sent(&sent);
        let mut reply_buf = strip_wire(&reply);
        let zrpos = take_header(&mut reply_buf).expect("ZRPOS reply");
        assert_eq!(zrpos.typenum, ZRPOS);
        assert_eq!(u32_from_le(&zrpos.data), 0);
        assert!(reply_buf.is_empty());

        let mut stream = encode_binary16(ZDATA, u32_to_le(0));
        let chunks: Vec<&[u8]> = data.chunks(8192).collect();
        for (index, chunk) in chunks.iter().enumerate() {
            let ending = if index + 1 == chunks.len() {
                ZCRCE
            } else {
                ZCRCG
            };
            stream.extend_from_slice(&encode_subpacket(chunk, ending, 16));
        }
        stream.extend_from_slice(&encode_hex(ZEOF, u32_to_le(data.len() as u32)));
        for chunk in stream.chunks(11) {
            assert!(controller.feed(chunk).is_empty());
        }
        let reply = take_sent(&sent);
        let mut reply_buf = strip_wire(&reply);
        let after_eof = take_header(&mut reply_buf).expect("ZRINIT after ZEOF");
        assert_eq!(after_eof.typenum, ZRINIT);
        assert!(reply_buf.is_empty());
        assert_eq!(std::fs::read(&target).expect("read file"), data);

        // End of session: ZFIN -> ZFIN -> OO, and trailing bytes go back to
        // the terminal.
        assert!(controller.feed(&encode_hex(ZFIN, [0; 4])).is_empty());
        let reply = take_sent(&sent);
        let mut reply_buf = strip_wire(&reply);
        let zfin = take_header(&mut reply_buf).expect("ZFIN reply");
        assert_eq!(zfin.typenum, ZFIN);
        assert!(reply_buf.is_empty());

        let trailing = controller.feed(b"OOafter");
        assert_eq!(trailing, b"after");
        assert!(!controller.is_active());
        assert!(!controller.has_transfer());
        assert_eq!(controller.feed(b"plain"), b"plain");

        let notices = controller.take_notices();
        assert!(notices.iter().any(|notice| notice.message
            == format!(
                "ZMODEM received download.bin ({})",
                format_bytes(data.len() as u64)
            )
            && notice.kind == XmodemNoticeKind::Success));
        assert!(
            notices
                .iter()
                .any(|notice| notice.message == "ZMODEM: received 1 file"
                    && notice.kind == XmodemNoticeKind::Success)
        );
        assert!(notices.iter().any(|notice| {
            notice
                .message
                .starts_with("ZMODEM receiving download.bin: ")
        }));
    }

    #[test]
    fn receive_skips_file_when_dialog_is_canceled() {
        let sent = Rc::new(RefCell::new(Vec::new()));
        let mut controller = ZmodemController::with_parts(
            Box::new(MemLink { sent: sent.clone() }),
            Box::new(TestPicker {
                save: RefCell::new(VecDeque::from([None])),
                files: RefCell::new(Vec::new()),
            }),
        );
        assert!(controller.feed(&encode_hex(ZRQINIT, [0; 4])).is_empty());
        let _ = take_sent(&sent);

        let mut wire = encode_binary16(ZFILE, [0, 0, 0, 0]);
        wire.extend_from_slice(&encode_subpacket(b"skip.bin\x005 0 0 0 1 5", ZCRCW, 16));
        assert!(controller.feed(&wire).is_empty());
        let reply = take_sent(&sent);
        let mut reply_buf = strip_wire(&reply);
        let skip = take_header(&mut reply_buf).expect("ZSKIP reply");
        assert_eq!(skip.typenum, ZSKIP);

        assert!(controller.feed(&encode_hex(ZFIN, [0; 4])).is_empty());
        let reply = take_sent(&sent);
        let mut reply_buf = strip_wire(&reply);
        let zfin = take_header(&mut reply_buf).expect("ZFIN reply");
        assert_eq!(zfin.typenum, ZFIN);
        assert_eq!(controller.feed(b"OO"), b"");
        assert!(!controller.is_active());
        let notices = controller.take_notices();
        assert!(
            notices
                .iter()
                .any(|notice| notice.message == "ZMODEM: skipped skip.bin")
        );
        assert!(
            notices
                .iter()
                .any(|notice| notice.message == "ZMODEM: receive session ended")
        );
    }

    #[test]
    fn send_round_trip_multi_file_with_skip() {
        let dir = tempdir().expect("tempdir");
        let first_path = dir.path().join("first.bin");
        let second_path = dir.path().join("second.bin");
        let first_data: Vec<u8> = (0u8..=255).cycle().take(10_000).collect();
        std::fs::write(&first_path, &first_data).expect("write first");
        std::fs::write(&second_path, b"second").expect("write second");

        let sent = Rc::new(RefCell::new(Vec::new()));
        let mut controller = ZmodemController::with_parts(
            Box::new(MemLink { sent: sent.clone() }),
            Box::new(TestPicker {
                save: RefCell::new(VecDeque::new()),
                files: RefCell::new(vec![first_path, second_path]),
            }),
        );

        // lrzsz rz's ZRINIT without ESCCTL: sender negotiates with ZSINIT.
        assert!(
            controller
                .feed(&encode_hex(ZRINIT, [0, 0, 0, ZRINIT_FLAGS]))
                .is_empty()
        );
        assert!(controller.is_active());
        let reply = take_sent(&sent);
        let mut buf = strip_wire(&reply);
        let zsinit = take_header(&mut buf).expect("ZSINIT");
        assert_eq!(zsinit.typenum, ZSINIT);
        assert_eq!(zsinit.data[3] & ZSINIT_ESCCTL, ZSINIT_ESCCTL);
        match parse_subpacket(&buf, 16) {
            SubpacketParse::Parsed {
                payload,
                ending,
                consumed,
            } => {
                assert_eq!(payload, vec![0]);
                assert_eq!(ending, ZCRCW);
                buf.drain(..consumed);
            }
            other => panic!("expected ZSINIT subpacket, got {other:?}"),
        }
        assert!(buf.is_empty());

        // ZACK triggers the first ZFILE offer.
        assert!(controller.feed(&encode_hex(ZACK, [0; 4])).is_empty());
        let reply = take_sent(&sent);
        let mut buf = strip_wire(&reply);
        let zfile = take_header(&mut buf).expect("ZFILE");
        assert_eq!(zfile.typenum, ZFILE);
        assert_eq!(zfile.crc_bits, 16);
        let offer = match parse_subpacket(&buf, 16) {
            SubpacketParse::Parsed {
                payload,
                ending,
                consumed,
            } => {
                assert_eq!(ending, ZCRCW);
                buf.drain(..consumed);
                payload
            }
            other => panic!("expected ZFILE subpacket, got {other:?}"),
        };
        assert!(buf.is_empty());
        assert!(offer.starts_with(b"first.bin\x00"));
        let offer_text = String::from_utf8_lossy(&offer[10..]).into_owned();
        let fields: Vec<&str> = offer_text.split(' ').collect();
        assert_eq!(fields.len(), 6);
        assert_eq!(fields[0], first_data.len().to_string());
        assert!(u64::from_str_radix(fields[1], 8).is_ok());
        assert_eq!(fields[2], "0");
        assert_eq!(fields[3], "0");
        assert_eq!(fields[4], "2");
        assert_eq!(fields[5], (first_data.len() + 6).to_string());

        // Accept the first file at offset 0.
        assert!(controller.feed(&encode_hex(ZRPOS, u32_to_le(0))).is_empty());
        let reply = take_sent(&sent);
        let mut buf = strip_wire(&reply);
        let zdata = take_header(&mut buf).expect("ZDATA");
        assert_eq!(zdata.typenum, ZDATA);
        assert_eq!(u32_from_le(&zdata.data), 0);
        assert_eq!(zdata.crc_bits, 16);
        let mut received = Vec::new();
        loop {
            match parse_subpacket(&buf, 16) {
                SubpacketParse::NeedMore => panic!("missing end subpacket"),
                SubpacketParse::BadCrc { .. } => panic!("bad outgoing CRC"),
                SubpacketParse::Parsed {
                    payload,
                    ending,
                    consumed,
                } => {
                    buf.drain(..consumed);
                    received.extend_from_slice(&payload);
                    if ending == ZCRCE {
                        break;
                    }
                    assert_eq!(ending, ZCRCG);
                }
            }
        }
        assert_eq!(received, first_data);
        let zeof = take_header(&mut buf).expect("ZEOF");
        assert_eq!(zeof.typenum, ZEOF);
        assert_eq!(u32_from_le(&zeof.data) as usize, first_data.len());

        // Receiver's ZRINIT after ZEOF advances to the second file.
        assert!(
            controller
                .feed(&encode_hex(ZRINIT, [0, 0, 0, ZRINIT_FLAGS]))
                .is_empty()
        );
        let reply = take_sent(&sent);
        let mut buf = strip_wire(&reply);
        let zfile2 = take_header(&mut buf).expect("second ZFILE");
        assert_eq!(zfile2.typenum, ZFILE);
        match parse_subpacket(&buf, 16) {
            SubpacketParse::Parsed {
                payload, ending, ..
            } => {
                assert!(payload.starts_with(b"second.bin\x00"));
                assert_eq!(ending, ZCRCW);
            }
            other => panic!("expected second ZFILE subpacket, got {other:?}"),
        }

        // Skip the second file -> sender closes with ZFIN.
        assert!(controller.feed(&encode_hex(ZSKIP, [0; 4])).is_empty());
        let reply = take_sent(&sent);
        let mut buf = strip_wire(&reply);
        let zfin = take_header(&mut buf).expect("ZFIN");
        assert_eq!(zfin.typenum, ZFIN);
        assert!(buf.is_empty());

        // Peer confirms with ZFIN, sender sends OO and finishes.
        let reply = controller.feed(&encode_hex(ZFIN, [0; 4]));
        assert!(reply.is_empty());
        assert_eq!(take_sent(&sent), OVER_AND_OUT);
        assert!(!controller.is_active());
        assert_eq!(controller.feed(b"prompt"), b"prompt");

        let notices = controller.take_notices();
        assert!(notices.iter().any(|notice| notice.message
            == format!(
                "ZMODEM sent first.bin ({})",
                format_bytes(first_data.len() as u64)
            )));
        assert!(
            notices
                .iter()
                .any(|notice| notice.message == "ZMODEM: peer skipped second.bin")
        );
        assert!(
            notices
                .iter()
                .any(|notice| notice.message == "ZMODEM: sent 1 file"
                    && notice.kind == XmodemNoticeKind::Success)
        );
        assert!(
            notices
                .iter()
                .any(|notice| notice.message.starts_with("ZMODEM sending first.bin: "))
        );
    }

    #[test]
    fn cancel_and_peer_abort_restore_passthrough() {
        let sent = Rc::new(RefCell::new(Vec::new()));
        let mut controller = ZmodemController::with_parts(
            Box::new(MemLink { sent: sent.clone() }),
            Box::new(TestPicker {
                save: RefCell::new(VecDeque::new()),
                files: RefCell::new(Vec::new()),
            }),
        );
        assert!(controller.feed(&encode_hex(ZRQINIT, [0; 4])).is_empty());
        let _ = take_sent(&sent);
        controller.cancel();
        assert!(!controller.is_active());
        assert_eq!(take_sent(&sent), CANCEL_SEQUENCE);
        let notices = controller.take_notices();
        assert!(
            notices
                .iter()
                .any(|notice| notice.message == "ZMODEM: transfer canceled"
                    && notice.kind == XmodemNoticeKind::Success)
        );
        assert_eq!(controller.feed(b"back"), b"back");

        // Peer CAN abort ends the session and reports an error.
        assert!(controller.feed(&encode_hex(ZRQINIT, [0; 4])).is_empty());
        let _ = take_sent(&sent);
        let out = controller.feed(&[CAN, CAN, CAN, CAN, CAN, BS]);
        assert!(out.is_empty());
        assert!(!controller.is_active());
        let notices = controller.take_notices();
        assert!(notices.iter().any(|notice| notice.message
            == "ZMODEM failed: the other side canceled the transfer"
            && notice.kind == XmodemNoticeKind::Error));
        assert_eq!(controller.feed(b"ok"), b"ok");
    }
}

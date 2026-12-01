//! BYM1 wire protocol, shared by the helper (server side) and the scan
//! client. Everything is little-endian.
//!
//! Session: client connects, sends the 6-byte handshake (magic + u16
//! version), server answers 7 bytes (magic + its version + status byte:
//! 0 ok, 1 bad magic, 2 bad version). Then both sides talk length-prefixed
//! frames: `[u32 LE payload length][payload]`, where the payload starts
//! with a one-byte opcode:
//!
//! | op | frame       | payload after the opcode                                        |
//! |----|-------------|-----------------------------------------------------------------|
//! | 1  | ScanRequest | u16 len + UTF-8 path (the scan root)                            |
//! | 2  | Record      | file_ref u64, parent_ref u64, logical u64, allocated u64, attrs u32, mtime i64, u16 len + UTF-8 name |
//! | 3  | Done        | entries u64, logical_bytes u64 (session summary)                |
//! | 4  | Error       | u16 len + UTF-8 message (terminal: the server closes after it)  |
//! | 5  | UsnRequest  | u16 len + UTF-8 volume root, journal_id u64, since_usn i64      |
//! | 6  | UsnCheckpoint | journal_id u64, next_usn i64 (first frame of a volume scan)    |
//! | 7  | UsnChange   | u16 len + path, exists u8, attributes u32, logical u64, mtime i64 |
//! | 8  | UsnDone     | changes u64, unresolved u64                                     |

use std::io::{self, Read, Write};

use crate::{PROTOCOL_MAGIC, PROTOCOL_VERSION};

pub const OP_SCAN_REQUEST: u8 = 1;
pub const OP_RECORD: u8 = 2;
pub const OP_DONE: u8 = 3;
pub const OP_ERROR: u8 = 4;
pub const OP_USN_REQUEST: u8 = 5;
pub const OP_USN_CHECKPOINT: u8 = 6;
pub const OP_USN_CHANGE: u8 = 7;
pub const OP_USN_DONE: u8 = 8;

/// Hard cap on one frame's payload. Names and paths are small; anything
/// bigger is a protocol violation, not a scan.
pub const MAX_FRAME_PAYLOAD: u32 = 64 * 1024 * 1024;

/// Cap on one USN refresh, mirrored from `bytemap_core::refresh`.
/// Deliberately duplicated: the helper does not link the app's tree crate.
/// A bigger delta is refused rather than half-applied.
pub const MAX_USN_CHANGES: usize = 500_000;

/// One MFT record on the wire (P6.T3 streams these).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// Full MFT reference of the file (record number + sequence number).
    pub file_ref: u64,
    /// Full MFT reference of the containing directory.
    pub parent_ref: u64,
    pub logical_size: u64,
    pub allocated_size: u64,
    /// Win32 attribute flags (`FILE_ATTRIBUTE_*`): directory bit, hidden,
    /// system, reparse point, ...
    pub attributes: u32,
    /// Modification time as FILETIME ticks (100 ns since 1601-01-01), the
    /// same encoding the walker records; 0 when unknown. Tree nodes feed
    /// the Action Hub stale-guard (size + mtime re-check), so MFT nodes
    /// must carry a real mtime.
    pub mtime: i64,
    /// The file's name (longest Win32 name; UTF-8 on the wire).
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    ScanRequest {
        path: String,
    },
    Record(Record),
    Done {
        entries: u64,
        logical_bytes: u64,
    },
    Error {
        message: String,
    },
    /// Ask for every journal entry after `since_usn` on the volume.
    UsnRequest {
        path: String,
        journal_id: u64,
        since_usn: i64,
    },
    /// The journal cursor a whole-volume scan started from.
    UsnCheckpoint {
        journal_id: u64,
        next_usn: i64,
    },
    /// One changed path. `attributes` uses the Win32 `FILE_ATTRIBUTE_*`
    /// bits (the app turns them into tree flags and sizes).
    UsnChange {
        path: String,
        exists: bool,
        attributes: u32,
        logical: u64,
        mtime: i64,
    },
    /// End of a USN refresh: distinct changes sent and journal entries that
    /// could not be resolved to a live path.
    UsnDone {
        changes: u64,
        unresolved: u64,
    },
}

#[derive(Debug)]
pub enum HandshakeError {
    Io(io::Error),
    BadMagic,
    BadVersion(u16),
}

impl From<io::Error> for HandshakeError {
    fn from(err: io::Error) -> Self {
        HandshakeError::Io(err)
    }
}

impl core::fmt::Display for HandshakeError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            HandshakeError::Io(err) => write!(f, "handshake io error: {err}"),
            HandshakeError::BadMagic => write!(f, "handshake: bad magic"),
            HandshakeError::BadVersion(v) => {
                write!(f, "handshake: protocol version {v} != {PROTOCOL_VERSION}")
            }
        }
    }
}

impl std::error::Error for HandshakeError {}

/// Client side of the handshake: send magic + version, validate the reply.
pub fn handshake_client(stream: &mut (impl Read + Write)) -> Result<(), HandshakeError> {
    stream.write_all(&PROTOCOL_MAGIC)?;
    stream.write_all(&PROTOCOL_VERSION.to_le_bytes())?;
    let mut reply = [0u8; 7];
    stream.read_exact(&mut reply)?;
    if reply[0..4] != PROTOCOL_MAGIC {
        return Err(HandshakeError::BadMagic);
    }
    let version = u16::from_le_bytes([reply[4], reply[5]]);
    match reply[6] {
        0 => Ok(()),
        1 => Err(HandshakeError::BadMagic),
        2 => Err(HandshakeError::BadVersion(version)),
        status => Err(HandshakeError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unknown handshake status {status}"),
        ))),
    }
}

/// Server side of the handshake: validate the request, answer with status.
/// A rejected client always gets its reply before the error is returned.
pub fn handshake_server(stream: &mut (impl Read + Write)) -> Result<(), HandshakeError> {
    let mut request = [0u8; 6];
    stream.read_exact(&mut request)?;
    let version = u16::from_le_bytes([request[4], request[5]]);
    let (status, verdict) = if request[0..4] != PROTOCOL_MAGIC {
        (1u8, Some(HandshakeError::BadMagic))
    } else if version != PROTOCOL_VERSION {
        (2, Some(HandshakeError::BadVersion(version)))
    } else {
        (0, None)
    };
    let mut reply = Vec::with_capacity(7);
    reply.extend_from_slice(&PROTOCOL_MAGIC);
    reply.extend_from_slice(&PROTOCOL_VERSION.to_le_bytes());
    reply.push(status);
    stream.write_all(&reply)?;
    match verdict {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

/// Write one length-prefixed frame in a single `write_all`.
pub fn write_frame(stream: &mut impl Write, frame: &Frame) -> io::Result<()> {
    let mut wire = Vec::with_capacity(64);
    encode_frame(&mut wire, frame);
    stream.write_all(&wire)
}

/// Append one complete wire frame (4-byte length prefix + payload) to `out`.
///
/// This is the streaming primitive: a caller that appends many frames to one
/// buffer and writes it in one `write_all` produces exactly the bytes of
/// repeated [`write_frame`] calls, without a syscall or an allocation per
/// frame. The record stream needs that: a whole volume is millions of frames.
pub fn encode_frame(out: &mut Vec<u8>, frame: &Frame) {
    let start = out.len();
    out.extend_from_slice(&[0u8; 4]);
    encode_into(frame, out);
    let len = (out.len() - start - 4) as u32;
    out[start..start + 4].copy_from_slice(&len.to_le_bytes());
}

/// Read one length-prefixed frame.
pub fn read_frame(stream: &mut impl Read) -> io::Result<Frame> {
    let mut payload = Vec::new();
    read_frame_into(stream, &mut payload)
}

/// Read one frame, reusing `payload` as the decode buffer.
///
/// The record stream is millions of frames, so a fresh allocation per frame
/// is measurable: this keeps one buffer for the life of the reader. The
/// buffer is only a scratch area - the returned `Frame` owns its strings.
pub fn read_frame_into(stream: &mut impl Read, payload: &mut Vec<u8>) -> io::Result<Frame> {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header)?;
    let len = u32::from_le_bytes(header);
    if len > MAX_FRAME_PAYLOAD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame of {len} bytes exceeds the {MAX_FRAME_PAYLOAD}-byte cap"),
        ));
    }
    payload.clear();
    payload.resize(len as usize, 0);
    stream.read_exact(payload)?;
    decode(payload)
}

/// Append the payload of one frame (no length prefix) to `out`.
///
/// Appending instead of returning a fresh `Vec` is what lets the record
/// stream reuse a single buffer for a whole batch.
fn encode_into(frame: &Frame, out: &mut Vec<u8>) {
    match frame {
        Frame::ScanRequest { path } => {
            out.push(OP_SCAN_REQUEST);
            out.extend_from_slice(&(path.len() as u16).to_le_bytes());
            out.extend_from_slice(path.as_bytes());
        }
        Frame::Record(rec) => {
            out.push(OP_RECORD);
            out.extend_from_slice(&rec.file_ref.to_le_bytes());
            out.extend_from_slice(&rec.parent_ref.to_le_bytes());
            out.extend_from_slice(&rec.logical_size.to_le_bytes());
            out.extend_from_slice(&rec.allocated_size.to_le_bytes());
            out.extend_from_slice(&rec.attributes.to_le_bytes());
            out.extend_from_slice(&rec.mtime.to_le_bytes());
            out.extend_from_slice(&(rec.name.len() as u16).to_le_bytes());
            out.extend_from_slice(rec.name.as_bytes());
        }
        Frame::Done {
            entries,
            logical_bytes,
        } => {
            out.push(OP_DONE);
            out.extend_from_slice(&entries.to_le_bytes());
            out.extend_from_slice(&logical_bytes.to_le_bytes());
        }
        Frame::Error { message } => {
            out.push(OP_ERROR);
            out.extend_from_slice(&(message.len() as u16).to_le_bytes());
            out.extend_from_slice(message.as_bytes());
        }
        Frame::UsnRequest {
            path,
            journal_id,
            since_usn,
        } => {
            out.push(OP_USN_REQUEST);
            out.extend_from_slice(&(path.len() as u16).to_le_bytes());
            out.extend_from_slice(path.as_bytes());
            out.extend_from_slice(&journal_id.to_le_bytes());
            out.extend_from_slice(&since_usn.to_le_bytes());
        }
        Frame::UsnCheckpoint {
            journal_id,
            next_usn,
        } => {
            out.push(OP_USN_CHECKPOINT);
            out.extend_from_slice(&journal_id.to_le_bytes());
            out.extend_from_slice(&next_usn.to_le_bytes());
        }
        Frame::UsnChange {
            path,
            exists,
            attributes,
            logical,
            mtime,
        } => {
            out.push(OP_USN_CHANGE);
            out.extend_from_slice(&(path.len() as u16).to_le_bytes());
            out.extend_from_slice(path.as_bytes());
            out.push(u8::from(*exists));
            out.extend_from_slice(&attributes.to_le_bytes());
            out.extend_from_slice(&logical.to_le_bytes());
            out.extend_from_slice(&mtime.to_le_bytes());
        }
        Frame::UsnDone {
            changes,
            unresolved,
        } => {
            out.push(OP_USN_DONE);
            out.extend_from_slice(&changes.to_le_bytes());
            out.extend_from_slice(&unresolved.to_le_bytes());
        }
    }
}

fn decode(payload: &[u8]) -> io::Result<Frame> {
    let (&op, rest) = payload
        .split_first()
        .ok_or_else(|| bad_frame("empty frame"))?;
    match op {
        OP_SCAN_REQUEST => {
            let (path, rest) = take_string(rest)?;
            trailing(rest)?;
            Ok(Frame::ScanRequest { path })
        }
        OP_RECORD => {
            let fixed = 8 * 4 + 4 + 8;
            if rest.len() < fixed {
                return Err(bad_frame("record shorter than its fixed fields"));
            }
            let file_ref = u64::from_le_bytes(rest[0..8].try_into().expect("8 bytes"));
            let parent_ref = u64::from_le_bytes(rest[8..16].try_into().expect("8 bytes"));
            let logical_size = u64::from_le_bytes(rest[16..24].try_into().expect("8 bytes"));
            let allocated_size = u64::from_le_bytes(rest[24..32].try_into().expect("8 bytes"));
            let attributes = u32::from_le_bytes(rest[32..36].try_into().expect("4 bytes"));
            let mtime = i64::from_le_bytes(rest[36..44].try_into().expect("8 bytes"));
            let (name, rest) = take_string(&rest[fixed..])?;
            trailing(rest)?;
            Ok(Frame::Record(Record {
                file_ref,
                parent_ref,
                logical_size,
                allocated_size,
                attributes,
                mtime,
                name,
            }))
        }
        OP_DONE => {
            if rest.len() != 16 {
                return Err(bad_frame("done frame must carry exactly 16 bytes"));
            }
            let entries = u64::from_le_bytes(rest[0..8].try_into().expect("8 bytes"));
            let logical_bytes = u64::from_le_bytes(rest[8..16].try_into().expect("8 bytes"));
            Ok(Frame::Done {
                entries,
                logical_bytes,
            })
        }
        OP_ERROR => {
            let (message, rest) = take_string(rest)?;
            trailing(rest)?;
            Ok(Frame::Error { message })
        }
        OP_USN_REQUEST => {
            let (path, rest) = take_string(rest)?;
            if rest.len() != 16 {
                return Err(bad_frame("usn request must carry 16 bytes after the path"));
            }
            let journal_id = u64::from_le_bytes(rest[0..8].try_into().expect("8 bytes"));
            let since_usn = i64::from_le_bytes(rest[8..16].try_into().expect("8 bytes"));
            Ok(Frame::UsnRequest {
                path,
                journal_id,
                since_usn,
            })
        }
        OP_USN_CHECKPOINT => {
            if rest.len() != 16 {
                return Err(bad_frame("usn checkpoint must carry exactly 16 bytes"));
            }
            Ok(Frame::UsnCheckpoint {
                journal_id: u64::from_le_bytes(rest[0..8].try_into().expect("8 bytes")),
                next_usn: i64::from_le_bytes(rest[8..16].try_into().expect("8 bytes")),
            })
        }
        OP_USN_CHANGE => {
            let (path, rest) = take_string(rest)?;
            if rest.len() != 21 {
                return Err(bad_frame("usn change must carry 21 bytes after the path"));
            }
            let exists = match rest[0] {
                0 => false,
                1 => true,
                other => return Err(bad_frame(&format!("bad exists flag {other}"))),
            };
            Ok(Frame::UsnChange {
                path,
                exists,
                attributes: u32::from_le_bytes(rest[1..5].try_into().expect("4 bytes")),
                logical: u64::from_le_bytes(rest[5..13].try_into().expect("8 bytes")),
                mtime: i64::from_le_bytes(rest[13..21].try_into().expect("8 bytes")),
            })
        }
        OP_USN_DONE => {
            if rest.len() != 16 {
                return Err(bad_frame("usn done must carry exactly 16 bytes"));
            }
            Ok(Frame::UsnDone {
                changes: u64::from_le_bytes(rest[0..8].try_into().expect("8 bytes")),
                unresolved: u64::from_le_bytes(rest[8..16].try_into().expect("8 bytes")),
            })
        }
        _ => Err(bad_frame("unknown opcode {op}")),
    }
}

/// `u16 length + UTF-8 bytes`, bounds- and UTF-8-checked.
fn take_string(data: &[u8]) -> io::Result<(String, &[u8])> {
    if data.len() < 2 {
        return Err(bad_frame("string length prefix missing"));
    }
    let len = u16::from_le_bytes([data[0], data[1]]) as usize;
    let rest = &data[2..];
    if rest.len() < len {
        return Err(bad_frame("string shorter than its length prefix"));
    }
    let string = std::str::from_utf8(&rest[..len])
        .map_err(|_| bad_frame("string is not valid UTF-8"))?
        .to_owned();
    Ok((string, &rest[len..]))
}

fn trailing(rest: &[u8]) -> io::Result<()> {
    if rest.is_empty() {
        Ok(())
    } else {
        Err(bad_frame("trailing bytes after frame payload"))
    }
}

fn bad_frame(reason: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("protocol error: {reason}"),
    )
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn frames_round_trip() {
        let frames = [
            Frame::ScanRequest {
                path: r"C:\temp\späte-近".to_owned(),
            },
            Frame::Record(Record {
                file_ref: 0x1122_3344_5566_7788,
                parent_ref: 5,
                logical_size: 123_456_789,
                allocated_size: 123_457_536,
                attributes: 0x0020,
                mtime: 133_500_000_000_000_000,
                name: "報告書.txt".to_owned(),
            }),
            Frame::Done {
                entries: 101_112,
                logical_bytes: 9_876_543_210,
            },
            Frame::Error {
                message: "boom".to_owned(),
            },
            Frame::UsnRequest {
                path: r"C:\".to_owned(),
                journal_id: 0x0102_0304_0506_0708,
                since_usn: 123_456_789,
            },
            Frame::UsnCheckpoint {
                journal_id: 0x0102_0304_0506_0708,
                next_usn: 987_654_321,
            },
            Frame::UsnChange {
                path: r"C:\Users\späte\file.txt".to_owned(),
                exists: true,
                attributes: 0x0020,
                logical: 42,
                mtime: 133_500_000_000_000_000,
            },
            Frame::UsnDone {
                changes: 3,
                unresolved: 1,
            },
        ];
        for frame in frames {
            let mut wire = Vec::new();
            write_frame(&mut wire, &frame).unwrap();
            let decoded = read_frame(&mut Cursor::new(&wire)).unwrap();
            assert_eq!(decoded, frame);
        }
    }

    #[test]
    fn batched_frames_are_byte_identical_to_single_writes() {
        let frames = [
            Frame::Record(Record {
                file_ref: 7,
                parent_ref: 5,
                logical_size: 10,
                allocated_size: 0,
                attributes: 0x20,
                mtime: 0,
                name: "a.txt".to_owned(),
            }),
            Frame::Record(Record {
                file_ref: 8,
                parent_ref: 5,
                logical_size: 20,
                allocated_size: 0,
                attributes: 0x10,
                mtime: 1,
                name: "folder".to_owned(),
            }),
            Frame::Done {
                entries: 3,
                logical_bytes: 30,
            },
        ];

        // One buffer, three frames, one write: the batch path.
        let mut batched = Vec::new();
        for frame in &frames {
            encode_frame(&mut batched, frame);
        }

        // Three separate writes: the reference path.
        let mut single = Vec::new();
        for frame in &frames {
            write_frame(&mut single, frame).unwrap();
        }

        assert_eq!(batched, single);

        // And the batch still parses as the same frames in order.
        let mut cursor = Cursor::new(&batched);
        for frame in &frames {
            assert_eq!(&read_frame(&mut cursor).unwrap(), frame);
        }
    }

    #[test]
    fn oversized_frame_is_rejected_before_reading_the_payload() {
        let mut wire = (MAX_FRAME_PAYLOAD + 1).to_le_bytes().to_vec();
        wire.push(OP_ERROR); // payload never reached
        let err = read_frame(&mut Cursor::new(wire)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn unknown_opcode_is_rejected() {
        let wire = [1u8, 0, 0, 0, 99];
        let err = read_frame(&mut Cursor::new(wire)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn truncated_string_is_rejected() {
        let wire = [4u8, 0, 0, 0, OP_ERROR, 99, 0, b'a'];
        let err = read_frame(&mut Cursor::new(wire)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    /// A one-shot duplex buffer: `Read` drains `incoming`, `Write` appends
    /// to `outgoing`. Stands in for a pipe in handshake tests.
    struct Duplex {
        incoming: Vec<u8>,
        pos: usize,
        outgoing: Vec<u8>,
    }

    impl Duplex {
        fn new(incoming: Vec<u8>) -> Self {
            Self {
                incoming,
                pos: 0,
                outgoing: Vec::new(),
            }
        }
    }

    impl Read for Duplex {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let remaining = &self.incoming[self.pos..];
            let n = remaining.len().min(buf.len());
            buf[..n].copy_from_slice(&remaining[..n]);
            self.pos += n;
            Ok(n)
        }
    }

    impl Write for Duplex {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.outgoing.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn handshake_request(magic: &[u8; 4], version: u16) -> Vec<u8> {
        let mut request = Vec::new();
        request.extend_from_slice(magic);
        request.extend_from_slice(&version.to_le_bytes());
        request
    }

    #[test]
    fn server_handshake_replies_ok_over_a_real_buffer() {
        let mut stream = Duplex::new(handshake_request(&PROTOCOL_MAGIC, PROTOCOL_VERSION));
        handshake_server(&mut stream).unwrap();
        let mut expected = Vec::new();
        expected.extend_from_slice(&PROTOCOL_MAGIC);
        expected.extend_from_slice(&PROTOCOL_VERSION.to_le_bytes());
        expected.push(0);
        assert_eq!(
            stream.outgoing, expected,
            "reply must be magic + version + status 0"
        );
    }

    #[test]
    fn server_handshake_rejects_bad_magic_after_replying() {
        let mut stream = Duplex::new(handshake_request(b"NOPE", PROTOCOL_VERSION));
        let err = handshake_server(&mut stream).unwrap_err();
        assert!(matches!(err, HandshakeError::BadMagic));
        let mut expected = Vec::new();
        expected.extend_from_slice(&PROTOCOL_MAGIC);
        expected.extend_from_slice(&PROTOCOL_VERSION.to_le_bytes());
        expected.push(1);
        assert_eq!(
            stream.outgoing, expected,
            "status 1 must be sent before the rejection"
        );
    }

    #[test]
    fn client_handshake_accepts_ok_and_rejects_statuses() {
        let mut ok = handshake_request(&PROTOCOL_MAGIC, PROTOCOL_VERSION);
        ok.push(0);
        let mut stream = Duplex::new(ok);
        handshake_client(&mut stream).unwrap();
        assert_eq!(
            stream.outgoing,
            handshake_request(&PROTOCOL_MAGIC, PROTOCOL_VERSION),
            "the client must send magic + version"
        );

        let mut bad = handshake_request(&PROTOCOL_MAGIC, PROTOCOL_VERSION);
        bad.push(2);
        let mut stream = Duplex::new(bad);
        let err = handshake_client(&mut stream).unwrap_err();
        assert!(matches!(err, HandshakeError::BadVersion(PROTOCOL_VERSION)));
    }
}

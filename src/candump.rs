//! The candump lens: a CAN bus trace as `candump -l` writes it, read as the
//! payloads of its frames, for the bits cut to read signals from.
//!
//! Each line of a trace is one frame: `(1638973128.973117) can0 225#054552`,
//! its time, its interface, its ID in hex, three digits for an 11-bit ID and
//! eight for a 29-bit one, `#`, and its payload in hex. `ID#R` is a remote
//! frame, which carries no payload; `ID##` and a flags digit open an FD
//! frame's payload; an eight-digit ID with the error flag set is an error
//! frame. The lens reads the data frames, classic and FD, in the trace's
//! order, and leaves the remote and the error frames out.
//!
//! With `id=N` the lens reads the frames of that ID alone, each payload in a
//! slot as wide as the longest of them, zeros past a shorter one, so a
//! signal's bits are at one place in every slot and the bits cut reads the
//! signal of every frame from one grid. With no `id` it reads every data
//! frame as the record Linux's `struct can_frame` lays out: the ID in four
//! bytes, little-endian, with bit 31 set for a 29-bit ID, the payload's
//! length in one byte, three bytes of zero, then the payload in eight bytes;
//! where the trace holds an FD frame, every frame is read as a
//! `struct canfd_frame`, the same first eight bytes, then sixty-four bytes of
//! payload.

use crate::detect::Field;

/// The flag an eight-digit ID carries in an error frame.
const ERROR_FLAG: u32 = 0x2000_0000;
/// The flag a frame record's ID carries for a 29-bit ID, as `struct
/// can_frame` writes it.
const EXTENDED_FLAG: u32 = 0x8000_0000;

/// One data frame of a trace: its ID, whether the ID takes 29 bits, whether
/// it is an FD frame, its line, and where its payload's hex digits are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub id: u32,
    pub extended: bool,
    pub fd: bool,
    /// The line, from its first byte to the byte before its line feed.
    pub line: (usize, usize),
    /// Where the payload's hex digits start, two a byte.
    pub data: usize,
    /// How many bytes the payload holds.
    pub len: usize,
}

/// The data frames of `trace`, in order, with each payload's bytes appended
/// to `payloads`.
///
/// # Errors
///
/// In words, naming the line: a line that is no `candump -l` line, an ID
/// that is not hex of three or eight digits, or a payload that is not whole
/// bytes of hex.
pub fn frames(trace: &[u8], payloads: &mut Vec<u8>) -> Result<Vec<Frame>, String> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for (number, line) in trace.split(|&b| b == b'\n').enumerate() {
        let at = start;
        start += line.len() + 1;
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let bad = |what: &str| format!("line {}: {what}: {:?}", number + 1, String::from_utf8_lossy(line));
        let mut words = line.split(|b| b.is_ascii_whitespace()).filter(|word| !word.is_empty());
        let (Some(time), Some(_interface), Some(frame)) = (words.next(), words.next(), words.next()) else {
            return Err(bad("not a candump -l line, its time, interface and frame"));
        };
        if time.first() != Some(&b'(') || time.last() != Some(&b')') {
            return Err(bad("a time not in parentheses"));
        }
        let Some(hash) = frame.iter().position(|&b| b == b'#') else {
            return Err(bad("a frame with no #"));
        };
        let digits = &frame[..hash];
        let Some(id) = hex_number(digits) else {
            return Err(bad("an ID that is not hex"));
        };
        let extended = match digits.len() {
            3 => false,
            8 => true,
            _ => return Err(bad("an ID of other than three or eight hex digits")),
        };
        if extended && id & ERROR_FLAG != 0 {
            continue;
        }
        let rest = &frame[hash + 1..];
        let (fd, hex, hex_at) = match rest {
            [b'R', ..] => continue,
            [b'#', _flags, payload @ ..] => (true, payload, hash + 3),
            payload => (false, payload, hash + 1),
        };
        let frame_at = line.len() - frame.len() - remaining_after(line, frame);
        let before = payloads.len();
        let (digit_pairs, half) = hex.as_chunks::<2>();
        if !half.is_empty() {
            return Err(bad("a payload of a half byte"));
        }
        for &[first, second] in digit_pairs {
            let (Some(high), Some(low)) = (nibble(first), nibble(second)) else {
                return Err(bad("a payload that is not hex"));
            };
            payloads.push((high << 4) | low);
        }
        out.push(Frame { id, extended, fd, line: (at, at + line.len()), data: at + frame_at + hex_at, len: payloads.len() - before });
    }
    Ok(out)
}

/// The bytes of `line` after `word`, a slice of it.
fn remaining_after(line: &[u8], word: &[u8]) -> usize {
    let end = word.as_ptr() as usize + word.len() - line.as_ptr() as usize;
    line.len() - end
}

/// The value of one hex digit.
fn nibble(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

/// The number `digits`, one to eight hex digits, write.
fn hex_number(digits: &[u8]) -> Option<u32> {
    if digits.is_empty() || digits.len() > 8 {
        return None;
    }
    digits.iter().try_fold(0u32, |n, &d| nibble(d).map(|v| (n << 4) | u32::from(v)))
}

/// The ID a lens body's `id` value names: hex after `0x`, else decimal.
///
/// # Errors
///
/// In words: a value that is no number, or one past 29 bits.
pub fn parse_id(value: &str) -> Result<u32, String> {
    let parsed = match value.strip_prefix("0x").or_else(|| value.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => value.parse::<u32>(),
    };
    match parsed {
        Ok(id) if id < 1 << 29 => Ok(id),
        Ok(id) => Err(format!("id={value}: {id:#x} is past the 29 bits a CAN ID holds")),
        Err(e) => Err(format!("id={value}: a CAN ID is hex after 0x or decimal ({e})")),
    }
}

/// What the lens made of a trace: its bytes, where each stretch of them came
/// from among the trace's bytes, and the fields that say how they are laid
/// out.
#[derive(Debug)]
pub struct Read {
    pub bytes: Vec<u8>,
    /// Stretches of units: where each starts among the bytes made and among
    /// the trace's bytes, how many units it holds, and each one's length made
    /// and read.
    pub units: Vec<[usize; 5]>,
    pub fields: Vec<Field>,
}

/// Puts a stretch of `count` units of `made_len` bytes made from `read_len`
/// bytes read, starting at `made` and `read`, onto `units`, joining it to the
/// last where it carries on from it.
fn push_units(units: &mut Vec<[usize; 5]>, made: usize, read: usize, count: usize, made_len: usize, read_len: usize) {
    if count == 0 {
        return;
    }
    if let Some(last) = units.last_mut() {
        let [m, r, c, ml, rl] = *last;
        if ml == made_len && rl == read_len && m + c * ml == made && r + c * rl == read {
            last[2] += count;
            return;
        }
    }
    units.push([made, read, count, made_len, read_len]);
}

/// The trace `trace` read with the lens body's `id`: one ID's payloads in
/// slots, or every frame as a record.
///
/// # Errors
///
/// In words: a trace [`frames`] refuses, or an `id` no frame of the trace
/// has.
pub fn read(trace: &[u8], id: Option<u32>) -> Result<Read, String> {
    let mut payloads = Vec::new();
    let frames = frames(trace, &mut payloads)?;
    if frames.is_empty() {
        return Err("no data frame: a candump -l trace is a line a frame, (time) interface ID#payload".to_string());
    }
    let mut units = Vec::new();
    let mut bytes = Vec::new();
    let mut taken = 0usize;
    match id {
        Some(want) => {
            let mine: Vec<(usize, &Frame)> = frames
                .iter()
                .scan(0usize, |offset, frame| {
                    let at = *offset;
                    *offset += frame.len;
                    Some((at, frame))
                })
                .filter(|(_, frame)| frame.id == want)
                .collect();
            let Some(slot) = mine.iter().map(|(_, frame)| frame.len).max() else {
                let mut ids: Vec<u32> = frames.iter().map(|frame| frame.id).collect();
                ids.sort_unstable();
                ids.dedup();
                let shown: Vec<String> = ids.iter().take(12).map(|id| format!("{id:#x}")).collect();
                return Err(format!("no data frame has ID {want:#x}; the trace's IDs are {}{}", shown.join(", "), if ids.len() > 12 { ", ..." } else { "" }));
            };
            bytes.reserve(mine.len() * slot);
            for &(at, frame) in &mine {
                let made = bytes.len();
                bytes.extend_from_slice(&payloads[at..at + frame.len]);
                bytes.resize(made + slot, 0);
                push_units(&mut units, made, frame.data, frame.len, 1, 2);
                push_units(&mut units, made + frame.len, frame.data + 2 * frame.len, slot - frame.len, 1, 0);
            }
            taken += mine.len();
            Ok(Read {
                bytes,
                units,
                fields: vec![Field::int("id", u64::from(want)), Field::int("frames", taken as u64), Field::int("slot", slot as u64)],
            })
        }
        None => {
            let any_fd = frames.iter().any(|frame| frame.fd);
            let record = if any_fd { 72 } else { 16 };
            let mut offset = 0usize;
            bytes.reserve(frames.len() * record);
            for frame in &frames {
                let made = bytes.len();
                let flagged = if frame.extended { frame.id | EXTENDED_FLAG } else { frame.id };
                bytes.extend_from_slice(&flagged.to_le_bytes());
                bytes.push(frame.len as u8);
                bytes.extend_from_slice(&[0, 0, 0]);
                bytes.extend_from_slice(&payloads[offset..offset + frame.len]);
                bytes.resize(made + record, 0);
                offset += frame.len;
                push_units(&mut units, made, frame.line.0, 1, record, frame.line.1 - frame.line.0);
            }
            Ok(Read { bytes, units, fields: vec![Field::int("frames", frames.len() as u64), Field::int("record", record as u64)] })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACE: &[u8] = b"(1638973128.973117) can0 225#054552\n\
(1638973128.973118) can0 243#41016DFF75FF9899\n\
(1638973128.973119) can0 225#0A0B\n\
(1638973128.973120) can0 12345678#R\n\
(1638973128.973121) can0 20000080#0000000000000000\n\
(1638973128.973122) can0 18FEF100##1112233445566778899AABB\n\
\n\
(1638973128.973123) can0 225#FF\n";

    #[test]
    fn a_trace_reads_as_its_data_frames_in_order() {
        let mut payloads = Vec::new();
        let frames = frames(TRACE, &mut payloads).expect("a trace");
        let ids: Vec<u32> = frames.iter().map(|f| f.id).collect();
        assert_eq!(ids, [0x225, 0x243, 0x225, 0x18FE_F100, 0x225], "the remote and the error frame left out");
        assert_eq!(frames.iter().map(|f| f.len).collect::<Vec<_>>(), [3, 8, 2, 11, 1]);
        assert!(frames[3].extended && frames[3].fd && !frames[0].extended && !frames[0].fd);
        assert_eq!(&payloads[..3], &[0x05, 0x45, 0x52]);
        // Each payload's digits are where the frame says.
        for frame in &frames {
            let digits = &TRACE[frame.data..frame.data + 2 * frame.len];
            assert!(digits.iter().all(u8::is_ascii_hexdigit), "{:?}", String::from_utf8_lossy(digits));
            assert_eq!(&TRACE[frame.line.0..frame.line.0 + 1], b"(");
        }
    }

    #[test]
    fn one_ids_payloads_read_in_slots_of_the_longest() {
        let read = read(TRACE, Some(0x225)).expect("frames of 0x225");
        assert_eq!(read.bytes, [0x05, 0x45, 0x52, 0x0A, 0x0B, 0, 0xFF, 0, 0]);
        assert_eq!(read.fields, vec![Field::int("id", 0x225u32), Field::int("frames", 3u32), Field::int("slot", 3u32)]);
        // The first frame's three bytes come from its six digits at byte 29;
        // the second frame's two from its four digits at byte 111, its
        // padding from the end of them.
        assert_eq!(read.units[0], [0, 29, 3, 1, 2]);
        assert_eq!(read.units[1], [3, 111, 2, 1, 2]);
        assert_eq!(read.units[2], [5, 115, 1, 1, 0]);
        let refused = super::read(TRACE, Some(0x111)).expect_err("no such ID");
        assert!(refused.contains("no data frame has ID 0x111") && refused.contains("0x225"), "{refused}");
    }

    #[test]
    fn every_frame_reads_as_a_frame_record() {
        let read = read(TRACE, None).expect("every frame");
        assert_eq!(read.fields, vec![Field::int("frames", 5u32), Field::int("record", 72u32)], "an FD frame makes every record an FD one");
        assert_eq!(read.bytes.len(), 5 * 72);
        assert_eq!(&read.bytes[..8], &[0x25, 0x02, 0, 0, 3, 0, 0, 0]);
        assert_eq!(&read.bytes[3 * 72..3 * 72 + 5], &[0x00, 0xF1, 0xFE, 0x98, 11], "a 29-bit ID carries the extended flag");
        let classic = super::read(b"(1.0) can0 001#AB\n(2.0) can0 002#\n", None).expect("two frames");
        assert_eq!(classic.bytes, [1, 0, 0, 0, 1, 0, 0, 0, 0xAB, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn what_is_no_trace_is_refused_by_its_line() {
        for (trace, says) in [
            (&b"hello world\n"[..], "line 1: not a candump -l line"),
            (b"1.0 can0 123#00\n", "a time not in parentheses"),
            (b"(1.0) can0 12#00\n", "three or eight hex digits"),
            (b"(1.0) can0 123#0\n", "a half byte"),
            (b"(1.0) can0 123#0G\n", "not hex"),
            (b"(1.0) can0 1Z3#00\n", "an ID that is not hex"),
            (b"(1.0) can0 123\n", "no #"),
        ] {
            let refused = read(trace, None).expect_err(says);
            assert!(refused.contains(says), "{refused}");
        }
        assert!(read(b"\n\n", None).expect_err("empty").contains("no data frame"));
        assert_eq!(parse_id("0x3D2"), Ok(0x3D2));
        assert_eq!(parse_id("978"), Ok(978));
        assert!(parse_id("0x20000000").is_err() && parse_id("x").is_err());
    }
}

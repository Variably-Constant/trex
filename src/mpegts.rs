//! MPEG transport streams, as ISO/IEC 13818-1 lays them out: packets of 188
//! bytes, each opening with the sync byte 0x47, a transport error flag, a
//! payload unit start flag, a priority, a 13-bit PID, scrambling control,
//! adaptation field control and a continuity counter; a 192-byte form with a
//! four-byte timestamp before each packet, as Blu-ray discs record it, and a
//! 204-byte form with sixteen Reed-Solomon bytes after it. PID 0 carries the
//! program association table naming each program's map PID, and each program
//! map names its elementary streams by PID and stream type. The walk hands
//! each elementary stream over as one member: the payloads of its PES
//! packets one after another, from the first packet that starts one.

use crate::archive::{Member, Opened};
use crate::detect::Field;

pub const SYNC: u8 = 0x47;

/// The packet size and the offset of the sync byte within a packet, read
/// from where the sync bytes repeat: 188 or 204 with the sync first, 192
/// with it fourth. Two packets must agree, or the input must be one packet.
#[must_use]
pub fn packet_size(b: &[u8]) -> Option<(usize, usize)> {
    for (size, offset) in [(188usize, 0usize), (192, 4), (204, 0)] {
        if b.get(offset) != Some(&SYNC) {
            continue;
        }
        let packets = b.len() / size;
        let whole = b.len().is_multiple_of(size);
        let synced = (0..packets.min(8)).all(|k| b.get(k * size + offset) == Some(&SYNC));
        if synced && (packets >= 2 || (packets == 1 && whole)) {
            return Some((size, offset));
        }
    }
    None
}

/// Whether `b` opens a transport stream.
#[must_use]
pub fn is_mpegts(b: &[u8]) -> bool {
    packet_size(b).is_some()
}

/// One elementary stream a program map names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stream {
    pub pid: u16,
    pub stream_type: u8,
    /// The codec as ffmpeg names it.
    pub codec: String,
    /// Whether the stream type is a video, an audio or another kind.
    pub kind: &'static str,
}

/// A transport stream as its tables describe it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ts {
    pub packet_size: usize,
    /// How many packets the input holds.
    pub packets: usize,
    /// Each program's number and map PID, as the association table lists
    /// them.
    pub programs: Vec<(u16, u16)>,
    pub streams: Vec<Stream>,
}

/// A stream type, with its descriptors' registration where the type is
/// private data, as ffmpeg names the codec, and its kind.
fn codec_of(stream_type: u8, descriptors: &[u8]) -> (String, &'static str) {
    let registration = descriptors
        .windows(6)
        .find(|w| w[0] == 0x05 && w[1] >= 4)
        .map(|w| [w[2], w[3], w[4], w[5]]);
    let tags: Vec<u8> = {
        let mut out = Vec::new();
        let mut p = 0;
        while p + 2 <= descriptors.len() {
            out.push(descriptors[p]);
            p += 2 + usize::from(descriptors[p + 1]);
        }
        out
    };
    let (name, kind) = match stream_type {
        0x01 => ("mpeg1video", "video"),
        0x02 => ("mpeg2video", "video"),
        0x03 | 0x04 => ("mp3", "audio"),
        0x0F => ("aac", "audio"),
        0x10 => ("mpeg4", "video"),
        0x11 => ("aac_latm", "audio"),
        0x1B => ("h264", "video"),
        0x24 => ("hevc", "video"),
        0x33 => ("vvc", "video"),
        0x42 => ("cavs", "video"),
        0x80 => ("pcm_bluray", "audio"),
        0x81 => ("ac3", "audio"),
        0x82 | 0x85 | 0x86 => ("dts", "audio"),
        0x83 => ("truehd", "audio"),
        0x84 | 0x87 => ("eac3", "audio"),
        0x90 => ("hdmv_pgs_subtitle", "subtitle"),
        0x92 => ("hdmv_text_subtitle", "subtitle"),
        0xD1 => ("dirac", "video"),
        0xEA => ("vc1", "video"),
        0x06 => match registration {
            Some(r) if &r == b"AC-3" => ("ac3", "audio"),
            Some(r) if &r == b"EAC3" => ("eac3", "audio"),
            Some(r) if r.starts_with(b"DTS") => ("dts", "audio"),
            Some(r) if &r == b"Opus" => ("opus", "audio"),
            Some(r) if &r == b"BSSD" => ("pcm_s302m", "audio"),
            Some(r) if &r == b"VC-1" => ("vc1", "video"),
            Some(r) if &r == b"HEVC" => ("hevc", "video"),
            _ if tags.contains(&0x6A) => ("ac3", "audio"),
            _ if tags.contains(&0x7A) => ("eac3", "audio"),
            _ if tags.contains(&0x7B) => ("dts", "audio"),
            _ if tags.contains(&0x56) => ("dvb_teletext", "subtitle"),
            _ if tags.contains(&0x59) => ("dvb_subtitle", "subtitle"),
            _ => ("private", "data"),
        },
        _ => return (format!("0x{stream_type:02x}"), "data"),
    };
    (name.to_string(), kind)
}

/// The payload of the packet at `at`: past the header and the adaptation
/// field, with the PID and whether a unit starts. A table packet that starts
/// a unit opens with a pointer field, which [`section_start`] skips; a PES
/// packet has none.
fn payload(b: &[u8], at: usize) -> Option<(u16, bool, &[u8])> {
    let head = b.get(at..at + 4)?;
    if head[0] != SYNC || head[1] & 0x80 != 0 {
        return None;
    }
    let start = head[1] & 0x40 != 0;
    let pid = (u16::from(head[1] & 0x1F) << 8) | u16::from(head[2]);
    let adaptation = (head[3] >> 4) & 3;
    let mut p = at + 4;
    if adaptation == 0 || adaptation == 2 {
        return None;
    }
    if adaptation == 3 {
        p += 1 + usize::from(*b.get(p)?);
    }
    Some((pid, start, b.get(p..at + 188)?))
}

/// A table's bytes in the payload of a packet that starts a unit: past the
/// pointer field and the bytes it skips.
fn section_start(data: &[u8]) -> Option<&[u8]> {
    data.get(1 + usize::from(*data.first()?)..)
}

/// A section's body after its header: the table id must be `table`; the
/// bytes between the header and the CRC.
fn section(data: &[u8], table: u8) -> Option<&[u8]> {
    if *data.first()? != table || data.get(1)? & 0x80 == 0 {
        return None;
    }
    let len = (usize::from(data[1] & 0x0F) << 8) | usize::from(*data.get(2)?);
    let body = data.get(3..3 + len)?;
    body.get(5..body.len().checked_sub(4)?)
}

/// The stream `b`: its packet size, its programs and their streams, read
/// from the association and map tables in the packets until every program's
/// map is found or the input ends.
#[must_use]
pub fn read(b: &[u8]) -> Option<Ts> {
    let (size, offset) = packet_size(b)?;
    let packets = b.len() / size;
    let mut found = Ts { packet_size: size, packets, programs: Vec::new(), streams: Vec::new() };
    let mut pat = false;
    let mut maps_read: Vec<u16> = Vec::new();
    for k in 0..packets {
        let at = k * size + offset;
        let Some((pid, start, data)) = payload(b, at) else { continue };
        if !start {
            continue;
        }
        let Some(data) = section_start(data) else { continue };
        if pid == 0 && !pat {
            let Some(body) = section(data, 0) else { continue };
            for entry in body.as_chunks::<4>().0 {
                let program = u16::from_be_bytes([entry[0], entry[1]]);
                let map = (u16::from(entry[2] & 0x1F) << 8) | u16::from(entry[3]);
                if program != 0 {
                    found.programs.push((program, map));
                }
            }
            pat = true;
        } else if pat && found.programs.iter().any(|&(_, map)| map == pid) && !maps_read.contains(&pid) {
            let Some(body) = section(data, 2) else { continue };
            // The PCR PID, then the program info length and the info.
            let info_len = (usize::from(body.get(2)? & 0x0F) << 8) | usize::from(*body.get(3)?);
            let mut p = 4 + info_len;
            while p + 5 <= body.len() {
                let stream_type = body[p];
                let es_pid = (u16::from(body[p + 1] & 0x1F) << 8) | u16::from(body[p + 2]);
                let es_len = (usize::from(body[p + 3] & 0x0F) << 8) | usize::from(body[p + 4]);
                let descriptors = body.get(p + 5..p + 5 + es_len).unwrap_or(&[]);
                let (codec, kind) = codec_of(stream_type, descriptors);
                found.streams.push(Stream { pid: es_pid, stream_type, codec, kind });
                p += 5 + es_len;
            }
            maps_read.push(pid);
        }
        if pat && maps_read.len() == found.programs.len() {
            break;
        }
    }
    Some(found)
}

/// The payload of a PES packet whose first bytes are `data`: past the start
/// code, the stream id, the length and, for the stream ids that carry one,
/// the optional header. `None` where no PES start code opens it.
fn pes_payload(data: &[u8]) -> Option<&[u8]> {
    if data.get(..3)? != [0, 0, 1] {
        return None;
    }
    let id = *data.get(3)?;
    // Padding, private stream 2, ECM, EMM, the program stream map and
    // directory, DSMCC and H.222.1 type E carry no optional header.
    if matches!(id, 0xBC | 0xBE | 0xBF | 0xF0..=0xF2 | 0xF8 | 0xFF) {
        return data.get(6..);
    }
    let header_len = usize::from(*data.get(8)?);
    data.get(9 + header_len..)
}

/// The elementary streams of the transport stream `b` as members, one a
/// stream the program maps name: `video`, `audio`, `audio-2`, `subtitle`,
/// else `stream-PID`; each holds the payloads of its PES packets, from the
/// first packet that starts one, with `encoding`, `pid` and `stream_type` as
/// fields.
///
/// # Errors
///
/// No transport stream; a packet whose PES start does not read is an error
/// beside the members.
pub fn members(b: &[u8]) -> Result<Opened, String> {
    let ts = read(b).ok_or("no transport stream with repeating sync bytes")?;
    let mut buffers: Vec<Vec<u8>> = vec![Vec::new(); ts.streams.len()];
    let mut started = vec![false; ts.streams.len()];
    let mut errors = Vec::new();
    let (size, offset) = packet_size(b).ok_or("no transport stream with repeating sync bytes")?;
    for k in 0..ts.packets {
        let at = k * size + offset;
        let Some((pid, start, data)) = payload(b, at) else { continue };
        let Some(index) = ts.streams.iter().position(|s| s.pid == pid) else { continue };
        if start {
            match pes_payload(data) {
                Some(rest) => {
                    started[index] = true;
                    buffers[index].extend_from_slice(rest);
                }
                None => errors.push(format!("packet {k} of PID {pid} starts a unit with no PES header")),
            }
        } else if started[index] {
            buffers[index].extend_from_slice(data);
        }
    }
    let mut members = Vec::new();
    let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for (stream, bytes) in ts.streams.iter().zip(buffers) {
        let base = match stream.kind {
            "video" | "audio" | "subtitle" => stream.kind,
            _ => "stream",
        };
        let count = counts.entry(base).or_insert(0);
        let path = match (base, *count) {
            ("stream", _) => format!("stream-{}", stream.pid),
            (_, 0) => base.to_string(),
            (_, n) => format!("{base}-{}", n + 1),
        };
        *count += 1;
        let fields = vec![
            Field::text("encoding", stream.codec.clone()),
            Field::text("kind", stream.kind),
            Field::int("pid", u64::from(stream.pid)),
            Field::int("stream_type", u64::from(stream.stream_type)),
        ];
        members.push(Member { path, bytes: bytes.into(), fields });
    }
    if members.is_empty() {
        return Err("a transport stream whose program maps name no stream".to_string());
    }
    Ok(Opened { kind: "mpegts", members, errors })
}

/// The fields of a transport stream: `packet_size`, `packets`, `programs`,
/// `streams`, `encoding` from the first video stream and `audio_encoding`
/// from the first audio stream its maps name.
#[must_use]
pub fn fields(b: &[u8]) -> Vec<Field> {
    let Some(ts) = read(b) else { return Vec::new() };
    let mut out = vec![
        Field::int("packet_size", ts.packet_size as u64),
        Field::int("packets", ts.packets as u64),
        Field::int("programs", ts.programs.len() as u64),
        Field::int("streams", ts.streams.len() as u64),
    ];
    if let Some(video) = ts.streams.iter().find(|s| s.kind == "video") {
        out.push(Field::text("encoding", video.codec.clone()));
    } else if let Some(audio) = ts.streams.iter().find(|s| s.kind == "audio") {
        out.push(Field::text("encoding", audio.codec.clone()));
    }
    if let Some(audio) = ts.streams.iter().find(|s| s.kind == "audio") {
        out.push(Field::text("audio_encoding", audio.codec.clone()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A packet of `pid` whose payload starts a unit with `body`: a table
    /// behind a pointer field, or a PES packet as it is.
    fn packet(pid: u16, body: &[u8], table: bool) -> Vec<u8> {
        let mut out = vec![SYNC, 0x40 | (pid >> 8) as u8, pid as u8, 0x10];
        if table {
            out.push(0);
        }
        out.extend_from_slice(body);
        out.resize(188, 0xFF);
        out
    }

    fn table(id: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![id, 0xB0, 0];
        out.extend_from_slice(&[0, 1, 0xC1, 0, 0]);
        out.extend_from_slice(body);
        out.extend_from_slice(&[0, 0, 0, 0]);
        let len = out.len() - 3;
        out[1] = 0xB0 | (len >> 8) as u8;
        out[2] = len as u8;
        out
    }

    fn stream() -> Vec<u8> {
        let pat = table(0, &[0, 1, 0xE1, 0x00]);
        let mut pmt_body = vec![0xE1, 0x01, 0xF0, 0x00];
        pmt_body.extend_from_slice(&[0x1B, 0xE1, 0x01, 0xF0, 0x00]);
        pmt_body.extend_from_slice(&[0x06, 0xE1, 0x02, 0xF0, 0x06, 0x05, 0x04, b'A', b'C', b'-', b'3']);
        pmt_body.extend_from_slice(&[0x90, 0xE1, 0x03, 0xF0, 0x00]);
        let pmt = table(2, &pmt_body);
        let mut out = packet(0, &pat, true);
        out.extend(packet(0x100, &pmt, true));
        out.extend(packet(0x101, &[0, 0, 1, 0xE0, 0, 0, 0x80, 0x80, 0], false));
        out
    }

    #[test]
    fn the_tables_name_the_programs_and_their_streams() {
        let data = stream();
        assert_eq!(packet_size(&data), Some((188, 0)));
        let ts = read(&data).expect("reads");
        assert_eq!((ts.packet_size, ts.packets, ts.programs.clone()), (188, 3, vec![(1, 0x100)]));
        let codecs: Vec<(u16, &str, &str)> = ts.streams.iter().map(|s| (s.pid, s.codec.as_str(), s.kind)).collect();
        assert_eq!(codecs, [(0x101, "h264", "video"), (0x102, "ac3", "audio"), (0x103, "hdmv_pgs_subtitle", "subtitle")]);
        let shown: Vec<String> = fields(&data).iter().map(Field::shown).collect();
        assert_eq!(shown, ["packet_size=188", "packets=3", "programs=1", "streams=3", "encoding=h264", "audio_encoding=ac3"]);
        // The 192-byte form carries four bytes before each packet, the
        // 204-byte form sixteen after.
        let mut bdav = Vec::new();
        for k in 0..3 {
            bdav.extend_from_slice(&[0, 0, 0, k]);
            bdav.extend_from_slice(&data[k as usize * 188..(k as usize + 1) * 188]);
        }
        assert_eq!(packet_size(&bdav), Some((192, 4)));
        assert_eq!(read(&bdav).expect("reads").streams.len(), 3);
        let mut dvb = Vec::new();
        for k in 0..3 {
            dvb.extend_from_slice(&data[k * 188..(k + 1) * 188]);
            dvb.extend_from_slice(&[0; 16]);
        }
        assert_eq!(packet_size(&dvb), Some((204, 0)));
        // One whole packet is a stream; a lone sync byte before other bytes is
        // not, and neither is a sync that does not repeat.
        assert_eq!(packet_size(&data[..188]), Some((188, 0)));
        assert_eq!(packet_size(&data[..100]), None);
        let mut broken = data.clone();
        broken[188] = 0x00;
        assert_eq!(packet_size(&broken), None);
        assert!(!is_mpegts(b"Gplain text"));
        // The walk: the video PID's one PES packet, its payload after the
        // start code, the id, the length and a header of no bytes.
        let opened = members(&data).expect("opens");
        assert!(opened.errors.is_empty(), "{:?}", opened.errors);
        assert_eq!(opened.members.iter().map(|m| m.path.as_str()).collect::<Vec<_>>(), ["video", "audio", "subtitle"]);
        assert_eq!(opened.members[0].bytes.len(), 188 - 4 - 9);
        assert!(opened.members[0].bytes.iter().all(|&x| x == 0xFF));
        assert_eq!(opened.members[0].fields.iter().map(Field::shown).collect::<Vec<_>>(), ["encoding=h264", "kind=video", "pid=257", "stream_type=27"]);
        assert_eq!(pes_payload(&[0, 0, 1, 0xBE, 0, 4, 1, 2, 3, 4]), Some(&[1u8, 2, 3, 4][..]));
        assert_eq!(pes_payload(&[0, 0, 1, 0xE0, 0, 0, 0x80, 0x80, 5, 0, 0, 0, 0, 0, 9]), Some(&[9u8][..]));
        assert_eq!(pes_payload(&[0, 1, 0]), None);
        assert_eq!(codec_of(0x06, &[0x6A, 0x01, 0x00]), ("ac3".to_string(), "audio"));
        assert_eq!(codec_of(0x06, &[]), ("private".to_string(), "data"));
        assert_eq!(codec_of(0x7F, &[]), ("0x7f".to_string(), "data"));
    }
}

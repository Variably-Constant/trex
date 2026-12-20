//! Ogg, as RFC 3533 lays it out: pages of the capture pattern `OggS`, a
//! version, header flags, a granule position, a serial number, a sequence
//! number, a CRC and a lacing table of segment lengths, each page's segments
//! the pieces of the packets of one logical stream; a logical stream's first
//! packet names its codec. The walk reassembles each logical stream's
//! packets and hands the stream over as one member: a FLAC stream as a
//! native FLAC file, the mapping header's prefix dropped, and any other as
//! its packets one after another.

use crate::archive::{Member, Opened};
use crate::detect::Field;

/// The CRC-32 of a page as Ogg computes it: polynomial 0x04C11DB7, from
/// zero, no reflection, no final inversion, over the page with its CRC field
/// as zero.
#[must_use]
pub fn crc32(data: &[u8]) -> u32 {
    crate::crc_simd::ogg(data)
}

/// Whether `b` opens an Ogg page of version 0.
#[must_use]
pub fn is_ogg(b: &[u8]) -> bool {
    b.starts_with(b"OggS") && b.get(4) == Some(&0)
}

fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

fn u64_le(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(*b.get(at..)?.first_chunk::<8>()?))
}

/// One page as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    /// Where the page starts and how many bytes it takes.
    pub at: usize,
    pub len: usize,
    /// Bit 1 continues a packet, bit 2 begins a stream, bit 4 ends one.
    pub flags: u8,
    pub granule: u64,
    pub serial: u32,
    pub sequence: u32,
    /// The lacing values: each segment's length.
    pub segments: Vec<usize>,
    /// Where the segments' data starts.
    pub data: usize,
    /// Whether the CRC matches the page's bytes.
    pub crc_ok: bool,
}

/// The page at `at`, where one opens there and the input holds all of it.
#[must_use]
pub fn page(b: &[u8], at: usize) -> Option<Page> {
    if b.get(at..at + 4)? != b"OggS" || *b.get(at + 4)? != 0 {
        return None;
    }
    let count = usize::from(*b.get(at + 26)?);
    let segments: Vec<usize> = b.get(at + 27..at + 27 + count)?.iter().map(|&s| usize::from(s)).collect();
    let data = at + 27 + count;
    let len = 27 + count + segments.iter().sum::<usize>();
    let whole = b.get(at..at + len)?;
    let mut zeroed = whole.to_vec();
    zeroed[22..26].fill(0);
    Some(Page {
        at,
        len,
        flags: whole[5],
        granule: u64_le(whole, 6)?,
        serial: u32_le(whole, 14)?,
        sequence: u32_le(whole, 18)?,
        segments,
        data,
        crc_ok: crc32(&zeroed) == u32_le(whole, 22)?,
    })
}

/// The pages of `b` from its start, in order, ending at the first bytes
/// that are no whole page.
pub fn pages(b: &[u8]) -> impl Iterator<Item = Page> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let found = page(b, at)?;
        at += found.len;
        Some(found)
    })
}

/// One logical stream as read: its packets reassembled, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stream {
    pub serial: u32,
    /// The codec as ffmpeg names it, from the first packet.
    pub codec: String,
    /// `video`, `audio`, `subtitle` or `data`.
    pub kind: &'static str,
    pub packets: Vec<Vec<u8>>,
    pub pages: usize,
    /// The last page's granule position.
    pub granule: u64,
    /// Pages whose CRC did not match, read all the same.
    pub crc_failures: usize,
}

/// The codec a logical stream's first packet names, and its kind.
fn codec_of(first: &[u8]) -> (String, &'static str) {
    let named = if first.starts_with(b"\x01vorbis") {
        ("vorbis", "audio")
    } else if first.starts_with(b"OpusHead") {
        ("opus", "audio")
    } else if first.starts_with(b"\x7FFLAC") {
        ("flac", "audio")
    } else if first.starts_with(b"Speex   ") {
        ("speex", "audio")
    } else if first.starts_with(b"CELT    ") {
        ("celt", "audio")
    } else if first.starts_with(b"\x80theora") {
        ("theora", "video")
    } else if first.starts_with(b"BBCD") {
        ("dirac", "video")
    } else if first.starts_with(b"\x80kate\0\0\0") {
        ("kate", "subtitle")
    } else if first.starts_with(b"fishead\0") {
        ("skeleton", "data")
    } else if first.starts_with(b"\x01video\0\0\0") {
        // An OGM video stream names its codec by the AVI four-character code.
        let codec = match first.get(9..13) {
            Some(f) => crate::avi::video_codec(&[f[0], f[1], f[2], f[3]]),
            None => String::new(),
        };
        return (codec, "video");
    } else if first.starts_with(b"\x01audio\0\0\0") {
        // An OGM audio stream names its codec by the WAVE format tag, written
        // as four hex digits.
        let codec = match first.get(9..13).map(|t| u16::from_str_radix(String::from_utf8_lossy(t).trim(), 16)) {
            Some(Ok(tag)) => crate::avi::audio_codec(tag, 16),
            Some(Err(_not_hex)) => "ogm_audio".to_string(),
            None => "ogm_audio".to_string(),
        };
        return (codec, "audio");
    } else if first.starts_with(b"\x01text\0\0\0\0") {
        ("ogm_text", "subtitle")
    } else {
        return (String::new(), "data");
    };
    (named.0.to_string(), named.1)
}

/// The logical streams of `b`, in the order their first pages come, and
/// the pages that did not read.
#[must_use]
pub fn streams(b: &[u8]) -> (Vec<Stream>, Vec<String>) {
    let mut streams: Vec<Stream> = Vec::new();
    let mut partials: Vec<Vec<u8>> = Vec::new();
    let mut errors = Vec::new();
    let mut read = 0usize;
    for found in pages(b) {
        read = found.at + found.len;
        let index = match streams.iter().position(|s| s.serial == found.serial) {
            Some(i) => i,
            None => {
                streams.push(Stream { serial: found.serial, codec: String::new(), kind: "data", packets: Vec::new(), pages: 0, granule: 0, crc_failures: 0 });
                partials.push(Vec::new());
                streams.len() - 1
            }
        };
        let stream = &mut streams[index];
        stream.pages += 1;
        stream.granule = found.granule;
        if !found.crc_ok {
            stream.crc_failures += 1;
            errors.push(format!("page {} of stream {} at byte {}: a CRC the bytes do not match", found.sequence, found.serial, found.at));
        }
        // A page that continues a packet the stream never began is read from
        // its first packet end.
        let mut skipping = found.flags & 1 != 0 && partials[index].is_empty() && stream.packets.is_empty();
        let mut at = found.data;
        for &len in &found.segments {
            let piece = &b[at..at + len];
            at += len;
            if skipping {
                if len < 255 {
                    skipping = false;
                }
                continue;
            }
            partials[index].extend_from_slice(piece);
            if len < 255 {
                let packet = std::mem::take(&mut partials[index]);
                if stream.packets.is_empty() {
                    let (codec, kind) = codec_of(&packet);
                    stream.codec = codec;
                    stream.kind = kind;
                }
                stream.packets.push(packet);
            }
        }
    }
    if read < b.len() {
        errors.push(if b[read..].starts_with(b"OggS") {
            format!("a page at byte {read} that the input cuts short")
        } else {
            format!("{} bytes at byte {read} that are no page", b.len() - read)
        });
    }
    (streams, errors)
}

/// The fields a stream's member carries: `encoding`, `kind`, `serial`,
/// `pages`, `packets`, and what the codec's own header says: the sample
/// rate and channels of Vorbis, Opus, FLAC and Speex, the picture size and
/// frame rate of Theora, and both of an OGM stream.
fn member_fields(stream: &Stream) -> Vec<Field> {
    let mut out = vec![
        Field::text("encoding", stream.codec.clone()),
        Field::text("kind", stream.kind),
        Field::int("serial", u64::from(stream.serial)),
        Field::int("pages", stream.pages as u64),
        Field::int("packets", stream.packets.len() as u64),
    ];
    let Some(first) = stream.packets.first() else { return out };
    let u16_le = |at: usize| first.get(at..at + 2).map(|v| u64::from(u16::from_le_bytes([v[0], v[1]])));
    let u24_be = |at: usize| first.get(at..at + 3).map(|v| u64::from(u32::from_be_bytes([0, v[0], v[1], v[2]])));
    let u32_be = |at: usize| first.get(at..at + 4).map(|v| u64::from(u32::from_be_bytes([v[0], v[1], v[2], v[3]])));
    match stream.codec.as_str() {
        "vorbis" => {
            if let (Some(&channels), Some(rate)) = (first.get(11), u32_le(first, 12)) {
                out.extend([Field::int("sample_rate", rate), Field::int("channels", channels)]);
            }
        }
        "opus" => {
            if let (Some(&channels), Some(rate)) = (first.get(9), u32_le(first, 12)) {
                out.extend([Field::int("sample_rate", rate), Field::int("channels", channels)]);
            }
        }
        "flac" => {
            // The STREAMINFO block starts at 17; its packed rate, channels
            // and depth are the eight bytes at 27.
            if let Some(v) = first.get(27..35).map(|v| u64::from_be_bytes([v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7]])) {
                out.extend([Field::int("sample_rate", v >> 44), Field::int("channels", ((v >> 41) & 7) + 1), Field::int("bits_per_sample", ((v >> 36) & 0x1F) + 1)]);
            }
        }
        "speex" => {
            if let (Some(rate), Some(channels)) = (u32_le(first, 36), u32_le(first, 48)) {
                out.extend([Field::int("sample_rate", rate), Field::int("channels", channels)]);
            }
        }
        "theora" => {
            if let (Some(width), Some(height)) = (u24_be(14), u24_be(17)) {
                out.extend([Field::int("width", width), Field::int("height", height)]);
            }
            if let (Some(n), Some(d)) = (u32_be(22), u32_be(26))
                && d > 0
            {
                out.push(Field::num("frame_rate", n as f64 / d as f64, 3));
            }
        }
        _ if first.starts_with(b"\x01video\0\0\0") => {
            if let (Some(width), Some(height)) = (u32_le(first, 45), u32_le(first, 49)) {
                out.extend([Field::int("width", width), Field::int("height", height)]);
            }
            if let Some(unit) = u64_le(first, 17).filter(|&u| u > 0) {
                out.push(Field::num("frame_rate", 10_000_000.0 / unit as f64, 3));
            }
        }
        _ if first.starts_with(b"\x01audio\0\0\0") => {
            if let (Some(rate), Some(channels)) = (u64_le(first, 25), u16_le(45)) {
                out.extend([Field::int("sample_rate", rate), Field::int("channels", channels)]);
            }
        }
        _ => {}
    }
    out
}

/// The fields of the Ogg file `b` for detection: `streams`, the logical
/// streams; the first video stream's `encoding`, `width`, `height` and
/// `frame_rate`; the first audio stream's `audio_encoding`, `sample_rate`,
/// `channels` and, for FLAC, `bits_per_sample`, its codec as `encoding`
/// where there is no video stream; none where no whole page reads.
#[must_use]
pub fn fields(b: &[u8]) -> Vec<Field> {
    let (found, _pages_that_did_not_read) = streams(b);
    if found.is_empty() {
        return Vec::new();
    }
    let mut out = vec![Field::int("streams", found.len() as u64)];
    let video = found.iter().find(|s| s.kind == "video");
    let audio = found.iter().find(|s| s.kind == "audio");
    if let Some(stream) = video {
        out.push(Field::text("encoding", stream.codec.clone()));
        out.extend(member_fields(stream).into_iter().filter(|f| matches!(f.name, "width" | "height" | "frame_rate")));
    } else if let Some(stream) = audio {
        out.push(Field::text("encoding", stream.codec.clone()));
    }
    if let Some(stream) = audio {
        if video.is_some() {
            out.push(Field::text("audio_encoding", stream.codec.clone()));
        }
        out.extend(member_fields(stream).into_iter().filter(|f| matches!(f.name, "sample_rate" | "channels" | "bits_per_sample")));
    }
    out
}

/// Whether a logical stream's first packet is an OGM stream header, whose
/// data packets carry a header of their own.
fn is_ogm(first: &[u8]) -> bool {
    first.starts_with(b"\x01video\0\0\0") || first.starts_with(b"\x01audio\0\0\0") || first.starts_with(b"\x01text\0\0\0\0")
}

/// A stream's packets as the member's bytes: a FLAC stream as the native
/// file its mapping header wraps, from the `fLaC` marker on; an OGM stream
/// as its codec's frames, the header and comment packets dropped and each
/// data packet's own header taken off, a flags byte whose bits 1, 6 and 7
/// count the bytes of the sample count after it; and any other as its
/// packets one after another.
fn member_bytes(stream: &Stream) -> Vec<u8> {
    let ogm = stream.packets.first().is_some_and(|p| is_ogm(p));
    let mut out = Vec::new();
    for (k, packet) in stream.packets.iter().enumerate() {
        if k == 0 && stream.codec == "flac" && packet.len() >= 13 {
            out.extend_from_slice(&packet[9..]);
        } else if ogm {
            let Some(&flags) = packet.first() else { continue };
            if flags & 1 != 0 {
                continue;
            }
            let count_bytes = usize::from(((flags & 2) << 1) | ((flags >> 6) & 3));
            if let Some(data) = packet.get(1 + count_bytes..) {
                out.extend_from_slice(data);
            }
        } else {
            out.extend_from_slice(packet);
        }
    }
    out
}

/// The logical streams of the Ogg file `b` as members, one a stream, named
/// by kind in the order the streams begin: `video`, `audio`, `audio-2`,
/// `subtitle`, `skeleton`, else `stream-SERIAL`; each holds its packets as
/// `member_bytes` writes them, with `member_fields`.
///
/// # Errors
///
/// No page at the start, or no whole page, so no stream; a page whose CRC
/// does not match, or bytes after the last page that are no page, are
/// errors beside the members.
pub fn members(b: &[u8]) -> Result<Opened, String> {
    if !is_ogg(b) {
        return Err("no Ogg page at the start".to_string());
    }
    let (streams, errors) = streams(b);
    if streams.is_empty() {
        return Err(match errors.first() {
            Some(why) => why.clone(),
            None => "no logical stream".to_string(),
        });
    }
    let mut members = Vec::new();
    let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for stream in &streams {
        let base = match (stream.kind, stream.codec.as_str()) {
            (_, "skeleton") => "skeleton",
            ("video" | "audio" | "subtitle", _) => stream.kind,
            _ => "stream",
        };
        let count = counts.entry(base).or_insert(0);
        let path = match (base, *count) {
            ("stream", _) => format!("stream-{}", stream.serial),
            (_, 0) => base.to_string(),
            (_, n) => format!("{base}-{}", n + 1),
        };
        *count += 1;
        members.push(Member { path, bytes: member_bytes(stream).into(), fields: member_fields(stream) });
    }
    Ok(Opened { kind: "ogg", members, errors })
}

/// Pages built for tests: `segments` of one stream, with a correct CRC.
#[cfg(test)]
pub(crate) fn build_page(serial: u32, sequence: u32, flags: u8, segments: &[&[u8]]) -> Vec<u8> {
    let mut out = b"OggS\0".to_vec();
    out.push(flags);
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&serial.to_le_bytes());
    out.extend_from_slice(&sequence.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.push(segments.len() as u8);
    for s in segments {
        out.push(s.len() as u8);
    }
    for s in segments {
        out.extend_from_slice(s);
    }
    let crc = crc32(&out).to_le_bytes();
    out[22..26].copy_from_slice(&crc);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_read_with_their_crc_and_packets_reassemble_across_pages() {
        assert_eq!(crc32(b"123456789"), 0x89A1_897F);
        // A Vorbis identification header as one packet, then a packet of
        // 300 bytes over two segments, the second on the next page.
        let mut vorbis = b"\x01vorbis".to_vec();
        vorbis.extend_from_slice(&[0, 0, 0, 0, 2]);
        vorbis.extend_from_slice(&44_100u32.to_le_bytes());
        vorbis.resize(30, 0);
        let long = vec![7u8; 300];
        let first = build_page(99, 0, 2, &[&vorbis, &long[..255]]);
        let second = build_page(99, 1, 1, &[&long[255..]]);
        let data = [first.clone(), second].concat();
        assert!(is_ogg(&data));
        let read: Vec<Page> = pages(&data).collect();
        assert_eq!(read.len(), 2);
        assert!(read.iter().all(|p| p.crc_ok));
        assert_eq!((read[0].serial, read[0].flags, read[0].segments.clone()), (99, 2, vec![30, 255]));
        let (found, errors) = streams(&data);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].codec.as_str(), found[0].kind, found[0].packets.len(), found[0].pages), ("vorbis", "audio", 2, 2));
        assert_eq!(found[0].packets[1], long);
        let opened = members(&data).expect("opens");
        assert_eq!(opened.members[0].path, "audio");
        assert_eq!(opened.members[0].bytes.len(), 330);
        let shown: Vec<String> = opened.members[0].fields.iter().map(Field::shown).collect();
        assert_eq!(shown, ["encoding=vorbis", "kind=audio", "serial=99", "pages=2", "packets=2", "sample_rate=44100", "channels=2"]);
        // A second page cut short is reported as such; alone, it leaves no
        // stream to open.
        let cut = [first.clone(), b"OggS\0\x04".to_vec()].concat();
        assert_eq!(streams(&cut).1, [format!("a page at byte {} that the input cuts short", first.len())]);
        assert_eq!(members(b"OggS\0\x02tail").expect_err("no whole page"), "a page at byte 0 that the input cuts short");
        // A turned byte fails the CRC and is reported, the page still read.
        let mut turned = data.clone();
        turned[first.len() + 40] ^= 1;
        let (_turned_streams, errors) = streams(&turned);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("a CRC the bytes do not match"));
        let mut trailing = data.clone();
        trailing.extend_from_slice(b"tail");
        assert!(streams(&trailing).1[0].contains("4 bytes at byte"));
        assert!(members(b"plain text").is_err());
    }

    #[test]
    fn a_flac_stream_comes_out_as_a_native_flac_file() {
        let mut mapping = b"\x7FFLAC\x01\x00\x00\x01fLaC".to_vec();
        mapping.push(0x80);
        mapping.extend_from_slice(&[0, 0, 34]);
        let mut info = vec![0u8; 34];
        info[10..18].copy_from_slice(&0x0ac4_42f0_0000_0001u64.to_be_bytes());
        mapping.extend_from_slice(&info);
        let frame = [0xFFu8, 0xF8, 0x69, 0x18, 0x00, 0x00, 0xBF, 0x03, 0x58, 0xFD, 0x03, 0x12, 0x8B, 0xAA, 0x9A];
        let data = [build_page(7, 0, 2, &[&mapping]), build_page(7, 1, 4, &[&frame])].concat();
        let opened = members(&data).expect("opens");
        assert_eq!(opened.members[0].path, "audio");
        assert!(opened.members[0].bytes.starts_with(b"fLaC\x80\0\0\x22"));
        assert_eq!(opened.members[0].bytes.len(), 4 + 4 + 34 + frame.len());
        let shown: Vec<String> = opened.members[0].fields.iter().map(Field::shown).collect();
        assert_eq!(shown[5..], ["sample_rate=44100", "channels=2", "bits_per_sample=16"]);
        // Two streams: a Theora video and the FLAC, named by kind.
        let mut theora = b"\x80theora\x03\x02\x01".to_vec();
        theora.extend_from_slice(&[0, 20, 0, 15]);
        theora.extend_from_slice(&[0, 1, 64, 0, 0, 240]);
        theora.extend_from_slice(&[0, 0]);
        theora.extend_from_slice(&30u32.to_be_bytes());
        theora.extend_from_slice(&1u32.to_be_bytes());
        theora.resize(42, 0);
        let both = [build_page(1, 0, 2, &[&theora]), build_page(7, 0, 2, &[&mapping]), build_page(7, 1, 4, &[&frame])].concat();
        let opened = members(&both).expect("opens");
        assert_eq!(opened.members.iter().map(|m| m.path.as_str()).collect::<Vec<_>>(), ["video", "audio"]);
        let shown: Vec<String> = opened.members[0].fields.iter().map(Field::shown).collect();
        assert_eq!(shown[5..], ["width=320", "height=240", "frame_rate=30"]);
        // The file's own fields: the streams, the video first, the audio after.
        let shown: Vec<String> = fields(&both).iter().map(Field::shown).collect();
        assert_eq!(shown, ["streams=2", "encoding=theora", "width=320", "height=240", "frame_rate=30", "audio_encoding=flac", "sample_rate=44100", "channels=2", "bits_per_sample=16"]);
        let shown: Vec<String> = fields(&data).iter().map(Field::shown).collect();
        assert_eq!(shown, ["streams=1", "encoding=flac", "sample_rate=44100", "channels=2", "bits_per_sample=16"]);
        assert!(fields(b"OggS\0\x02").is_empty());
    }

    #[test]
    fn an_ogm_stream_comes_out_as_its_codecs_frames() {
        // An OGM video stream header: the type, the four-character code, the
        // structure size, a time unit of 400000 (25 frames a second), then
        // the size fields and the picture size at 45 and 49.
        let mut header = b"\x01video\0\0\0XVID".to_vec();
        header.extend_from_slice(&56u32.to_le_bytes());
        header.extend_from_slice(&400_000u64.to_le_bytes());
        header.extend_from_slice(&1u64.to_le_bytes());
        header.extend_from_slice(&[0u8; 12]);
        header.extend_from_slice(&320u32.to_le_bytes());
        header.extend_from_slice(&240u32.to_le_bytes());
        header.resize(57, 0);
        let comment = b"\x03vorbis\0\0\0\0\0\0\0\0".to_vec();
        // Two data packets: one with a one-byte sample count, one with a
        // two-byte count whose keyframe bit is set.
        let one = [&[0x40u8, 1][..], &[0xAAu8, 0xBB, 0xCC][..]].concat();
        let two = [&[0x88u8, 2, 0][..], &[0xDDu8, 0xEE][..]].concat();
        let data = [build_page(5, 0, 2, &[&header]), build_page(5, 1, 0, &[&comment, &one]), build_page(5, 2, 4, &[&two])].concat();
        let opened = members(&data).expect("opens");
        assert_eq!(opened.members[0].path, "video");
        assert_eq!(opened.members[0].bytes, [0xAA, 0xBB, 0xCC, 0xDD, 0xEE]);
        let shown: Vec<String> = opened.members[0].fields.iter().map(Field::shown).collect();
        assert_eq!(shown, ["encoding=mpeg4", "kind=video", "serial=5", "pages=3", "packets=4", "width=320", "height=240", "frame_rate=25"]);
    }
}

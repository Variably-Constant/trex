//! MPEG audio streams, the MP3 and its layer I and II kin, as ISO/IEC
//! 11172-3 and 13818-3 lay a frame header out: eleven sync bits, the
//! version, the layer, the protection bit, the bitrate and sample rate
//! indexes, the padding bit, the channel mode and the rest; a frame's length
//! follows from the layer, the bitrate, the rate and the padding. A stream
//! may open with an ID3v2 tag, whose syncsafe size says where the frames
//! begin. The first frame is the first valid header within 2 KiB after the
//! tag, since a tag's size is sometimes off, or the header at the very
//! start where there is no tag; its frame must be followed by another
//! agreeing header, end where the input ends, or be cut short by the input's
//! end while carrying a Xing, Info or VBRI frame, so a header alone, with no
//! frame behind it, names nothing. The samples of a layer I frame fit into
//! it, and no frame has its own header inside it again. A Xing, Info or VBRI
//! frame carries the frame count the duration is read from.

use crate::detect::Field;

/// How far an ID3v2 tag at the start of `data` runs: ten header bytes, the
/// syncsafe size, and a footer where the flags say so; zero where there is
/// none.
#[must_use]
pub fn id3v2_len(data: &[u8]) -> usize {
    if !data.starts_with(b"ID3") || data.len() < 10 || data[3] > 4 || data[3] < 2 || data[6..10].iter().any(|&b| b & 0x80 != 0) {
        return 0;
    }
    let size = data[6..10].iter().fold(0usize, |n, &b| (n << 7) | usize::from(b));
    10 + size + if data[5] & 0x10 != 0 { 10 } else { 0 }
}

/// The ID3v2 tag's version, `2.3`, where `data` opens with one.
#[must_use]
pub fn id3v2_version(data: &[u8]) -> Option<String> {
    (id3v2_len(data) > 0).then(|| format!("2.{}", data[3]))
}

/// The MPEG version a header names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    One,
    Two,
    TwoPointFive,
}

impl Version {
    /// The version as the fields write it.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Version::One => "1",
            Version::Two => "2",
            Version::TwoPointFive => "2.5",
        }
    }
}

/// One frame header, read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub version: Version,
    /// 1, 2 or 3.
    pub layer: u8,
    /// Kilobits a second.
    pub bitrate: u32,
    pub rate: u32,
    pub padding: bool,
    pub channels: u8,
    /// `stereo`, `joint_stereo`, `dual_channel` or `mono`.
    pub mode: &'static str,
    /// The frame's bytes, header included.
    pub frame_len: usize,
    /// The samples a channel of the frame decodes to.
    pub samples: u32,
}

/// The bitrates in kilobits a second by index 1 to 14, for version 1's
/// three layers, then version 2's layer I and its layers II and III.
const BITRATES: [[u32; 14]; 5] = [
    [32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
    [32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
    [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
    [32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
    [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
];

/// The frame header at `at`, where its four bytes are a valid one.
#[must_use]
pub fn header(b: &[u8], at: usize) -> Option<Header> {
    let h = b.get(at..at + 4)?;
    if h[0] != 0xFF || h[1] & 0xE0 != 0xE0 {
        return None;
    }
    let version = match (h[1] >> 3) & 3 {
        0 => Version::TwoPointFive,
        2 => Version::Two,
        3 => Version::One,
        _ => return None,
    };
    let layer = match (h[1] >> 1) & 3 {
        1 => 3,
        2 => 2,
        3 => 1,
        _ => return None,
    };
    let bitrate_index = usize::from(h[2] >> 4);
    if bitrate_index == 0 || bitrate_index == 15 {
        return None;
    }
    let table = match (version, layer) {
        (Version::One, 1) => 0,
        (Version::One, 2) => 1,
        (Version::One, _) => 2,
        (_, 1) => 3,
        _ => 4,
    };
    let bitrate = BITRATES[table][bitrate_index - 1];
    let rate = match ((h[2] >> 2) & 3, version) {
        (3, _) => return None,
        (i, Version::One) => [44_100, 48_000, 32_000][usize::from(i)],
        (i, Version::Two) => [22_050, 24_000, 16_000][usize::from(i)],
        (i, Version::TwoPointFive) => [11_025, 12_000, 8000][usize::from(i)],
    };
    let padding = (h[2] >> 1) & 1 == 1;
    let (channels, mode) = match h[3] >> 6 {
        0 => (2, "stereo"),
        1 => (2, "joint_stereo"),
        2 => (2, "dual_channel"),
        _ => (1, "mono"),
    };
    let bits = u64::from(bitrate) * 1000;
    let pad = u64::from(padding);
    let (frame_len, samples) = match layer {
        1 => ((12 * bits / u64::from(rate) + pad) * 4, 384),
        2 => (144 * bits / u64::from(rate) + pad, 1152),
        _ if version == Version::One => (144 * bits / u64::from(rate) + pad, 1152),
        _ => (72 * bits / u64::from(rate) + pad, 576),
    };
    Some(Header { version, layer, bitrate, rate, padding, channels, mode, frame_len: frame_len as usize, samples })
}

/// How far past the tag the first frame is looked for.
const SEARCH: usize = 2048;

/// A stream as read: its tag, where its frames start, the first frame, and
/// the frame count a Xing, Info or VBRI frame gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stream {
    /// The ID3v2 tag's bytes, zero where there is none.
    pub tag_len: usize,
    /// Where the first frame starts.
    pub first: usize,
    pub header: Header,
    /// The frames the stream's own header frame counts, where it has one,
    /// with the frame's name: `xing`, `info` or `vbri`.
    pub frames: Option<(u32, &'static str)>,
}

impl Stream {
    /// The seconds the counted frames play for.
    #[must_use]
    pub fn duration(&self) -> Option<f64> {
        self.frames.map(|(n, _)| f64::from(n) * f64::from(self.header.samples) / f64::from(self.header.rate))
    }
}

/// The frame header at `at`, where it can be in one stream with the frame at
/// `first` that has the header `found`. A stream keeps the version, the layer,
/// the sample rate and the emphasis, which is the last two bits.
fn agreeing(b: &[u8], at: usize, first: usize, found: &Header) -> Option<Header> {
    header(b, at).filter(|h| (h.version, h.layer, h.rate) == (found.version, found.layer, found.rate) && b[at + 3] & 3 == b[first + 3] & 3)
}

/// Whether the samples of the layer I frame with the header `h` at `at` fit
/// into it. After the header and its CRC, each band of each channel has four
/// bits for the size of its samples, and a band with samples has a scale
/// factor of 6 bits and 12 samples. No band has the size 15.
fn bands_fit(b: &[u8], at: usize, h: &Header) -> bool {
    const BANDS: usize = 32;
    let crc = usize::from(b[at + 1] & 1 == 0);
    let channels = usize::from(h.channels);
    // From this band on, joint stereo has one size for both channels.
    let joined = if h.mode == "joint_stereo" { 4 * (1 + usize::from((b[at + 3] >> 4) & 3)) } else { BANDS };
    let sizes = joined * channels + (BANDS - joined);
    let mut bits = 32 + 16 * crc + 4 * sizes;
    for k in 0..sizes {
        let Some(&two) = b.get(at + 4 + 2 * crc + k / 2) else { return true };
        let size = usize::from(if k % 2 == 0 { two >> 4 } else { two & 15 });
        if size == 15 {
            return false;
        }
        if size > 0 {
            let factors = if k < joined * channels { 1 } else { channels };
            bits += 6 * factors + 12 * (size + 1);
        }
    }
    bits <= 8 * h.frame_len
}

/// Whether the bytes after the header `h` at `at` can be the rest of its
/// frame: the samples of a layer I frame fit into it, and the header does not
/// come again inside the frame, as it does in a table of equal records.
fn can_be_a_frame(b: &[u8], at: usize, h: &Header) -> bool {
    let end = (at + h.frame_len).min(b.len());
    (h.layer != 1 || bands_fit(b, at, h)) && crate::byte_simd::find(&b[at + 1..end], &b[at..at + 4]).is_none()
}

/// The Xing, Info or VBRI frame count in the first frame at `at`.
fn counted(b: &[u8], at: usize, h: &Header) -> Option<(u32, &'static str)> {
    let u32_be = |p: usize| b.get(p..p + 4).map(|v| u32::from_be_bytes([v[0], v[1], v[2], v[3]]));
    let side = match (h.version, h.channels) {
        (Version::One, 1) => 17,
        (Version::One, _) => 32,
        (_, 1) => 9,
        _ => 17,
    };
    let xing = at + 4 + side;
    match b.get(xing..xing + 4) {
        Some(b"Xing") | Some(b"Info") if u32_be(xing + 4)? & 1 == 1 => {
            let name = if &b[xing..xing + 4] == b"Xing" { "xing" } else { "info" };
            return Some((u32_be(xing + 8)?, name));
        }
        _ => {}
    }
    let vbri = at + 4 + 32;
    if b.get(vbri..vbri + 4) == Some(b"VBRI") {
        return Some((u32_be(vbri + 14)?, "vbri"));
    }
    None
}

/// The stream `b` opens with: the first frame within `SEARCH` bytes after
/// the ID3v2 tag, or at the start where there is no tag, whose frame is
/// followed by an agreeing header, ends where the input ends, or is cut
/// short by the input's end while carrying a Xing, Info or VBRI frame.
#[must_use]
pub fn stream(b: &[u8]) -> Option<Stream> {
    let tag_len = id3v2_len(b);
    let end = if tag_len > 0 { b.len().min(tag_len.saturating_add(SEARCH)) } else { b.len().min(1) };
    for at in tag_len..end {
        let Some(h) = header(b, at) else { continue };
        let next = at + h.frame_len;
        let frames = counted(b, at, &h);
        let found = match next.cmp(&b.len()) {
            std::cmp::Ordering::Less => agreeing(b, next, at, &h).is_some(),
            std::cmp::Ordering::Equal => true,
            std::cmp::Ordering::Greater => frames.is_some(),
        };
        if found && can_be_a_frame(b, at, &h) {
            return Some(Stream { tag_len, first: at, header: h, frames });
        }
    }
    None
}

/// How many frames follow each other from the first frame of the stream
/// `found` in `b`, and where the last one ends, an ID3v1 tag after it
/// included. A last frame that the input cuts short ends with the input.
pub(crate) fn run(b: &[u8], found: &Stream) -> (usize, usize) {
    const TAG: usize = 128;
    let (mut frames, mut at) = (0, found.first);
    while let Some(h) = agreeing(b, at, found.first, &found.header).filter(|h| can_be_a_frame(b, at, h)) {
        frames += 1;
        at += h.frame_len;
    }
    if b.get(at..).is_some_and(|rest| rest.starts_with(b"TAG")) {
        at += TAG;
    }
    (frames, at.min(b.len()))
}

/// The fields of the stream: `encoding` by the layer, `version`, `layer`,
/// `bitrate` in kilobits a second, `sample_rate`, `channels`, `mode`,
/// `duration` where a frame counts the frames, and `id3` where a tag opens
/// the file.
#[must_use]
pub fn fields(found: &Stream, b: &[u8]) -> Vec<Field> {
    let h = &found.header;
    let mut out = vec![
        Field::text("encoding", encoding(h.layer)),
        Field::text("version", h.version.label()),
        Field::int("layer", u64::from(h.layer)),
        Field::int("bitrate", u64::from(h.bitrate)),
        Field::int("sample_rate", u64::from(h.rate)),
        Field::int("channels", u64::from(h.channels)),
        Field::text("mode", h.mode),
    ];
    if let Some(seconds) = found.duration() {
        out.push(Field::num("duration", seconds, 3));
    }
    if let Some(version) = id3v2_version(b) {
        out.push(Field::text("id3", version));
    }
    out
}

/// The type a layer is: `mp3`, `mp2` or `mp1`.
#[must_use]
pub fn encoding(layer: u8) -> &'static str {
    match layer {
        1 => "mp1",
        2 => "mp2",
        _ => "mp3",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A layer III, version 1, 128 kbit/s, 44.1 kHz, joint stereo header.
    const V1L3: [u8; 4] = [0xFF, 0xFB, 0x90, 0x64];

    fn frame(head: [u8; 4]) -> Vec<u8> {
        let h = header(&head, 0).expect("a header");
        let mut out = head.to_vec();
        out.resize(h.frame_len, 0);
        out
    }

    #[test]
    fn a_header_reads_its_version_layer_bitrate_rate_and_length() {
        let h = header(&V1L3, 0).expect("reads");
        assert_eq!((h.version, h.layer, h.bitrate, h.rate, h.padding, h.channels, h.mode), (Version::One, 3, 128, 44_100, false, 2, "joint_stereo"));
        assert_eq!((h.frame_len, h.samples), (417, 1152));
        // The 72-byte MPEG 2.5 layer III frame of the small corpus: 8 kbit/s
        // at 8 kHz.
        let small = header(&[0xFF, 0xE3, 0x18, 0xC4], 0).expect("reads");
        assert_eq!((small.version, small.layer, small.bitrate, small.rate, small.frame_len, small.samples), (Version::TwoPointFive, 3, 8, 8000, 72, 576));
        // A layer I frame is counted in slots of four bytes.
        let one = header(&[0xFF, 0xFF, 0x90, 0xC0], 0).expect("reads");
        assert_eq!((one.layer, one.bitrate, one.frame_len, one.samples, one.channels), (1, 288, 312, 384, 1));
        // Layer II under version 2 uses the shared table.
        let two = header(&[0xFF, 0xF5, 0x80, 0x00], 0).expect("reads");
        assert_eq!((two.version, two.layer, two.bitrate, two.rate, two.frame_len), (Version::Two, 2, 64, 22_050, 417));
        for bad in [[0xFF, 0xEB, 0x90, 0x64], [0xFF, 0xF9, 0x90, 0x64], [0xFF, 0xFB, 0xF0, 0x64], [0xFF, 0xFB, 0x00, 0x64], [0xFF, 0xFB, 0x9C, 0x64], [0xFE, 0xFB, 0x90, 0x64]] {
            assert!(header(&bad, 0).is_none(), "{bad:02x?}: a reserved version, layer, bitrate or rate");
        }
    }

    #[test]
    fn a_stream_is_found_behind_its_tag_and_counted_by_its_xing_frame() {
        let mut data = b"ID3\x03\x00\x00\x00\x00\x00\x0ATIT2\x00\x00\x00\x00\x00\x00".to_vec();
        assert_eq!(id3v2_len(&data), 20);
        let mut first = frame(V1L3);
        first[4 + 32..4 + 36].copy_from_slice(b"Xing");
        first[4 + 36..4 + 40].copy_from_slice(&1u32.to_be_bytes());
        first[4 + 40..4 + 44].copy_from_slice(&100u32.to_be_bytes());
        data.extend_from_slice(&first);
        data.extend_from_slice(&frame(V1L3));
        let found = stream(&data).expect("a stream");
        assert_eq!((found.tag_len, found.first, found.frames), (20, 20, Some((100, "xing"))));
        assert_eq!(found.duration(), Some(100.0 * 1152.0 / 44_100.0));
        let shown: Vec<String> = fields(&found, &data).iter().map(Field::shown).collect();
        assert_eq!(shown, ["encoding=mp3", "version=1", "layer=3", "bitrate=128", "sample_rate=44100", "channels=2", "mode=joint_stereo", "duration=2.612", "id3=2.3"]);
        // A tag whose size is ten bytes short: the frame is found by the
        // search after it.
        let mut short = data.clone();
        short[9] = 0x00;
        assert_eq!(stream(&short).map(|s| (s.tag_len, s.first)), Some((10, 20)));
        // One frame that ends where the input ends counts; one cut short
        // counts where it carries a Xing frame, and not otherwise, so a
        // header alone names nothing.
        assert!(stream(&frame(V1L3)).is_some());
        assert!(stream(&first[..100]).is_some());
        assert!(stream(&frame(V1L3)[..100]).is_none());
        assert!(stream(&[0xFF, 0xFF, 0x18, 0x00, 0x65, 0x00, 0x02, 0x00]).is_none(), "eight bytes opening like a layer I header");
        // A frame followed by bytes that are no header is no stream, and
        // neither is a header whose frame disagrees with the next; with no
        // tag there is no search past the start, so the second frame does
        // not count on its own.
        let mut broken = frame(V1L3);
        broken.extend_from_slice(b"plain text after the frame");
        assert!(stream(&broken).is_none());
        let mut other = frame(V1L3);
        other.extend_from_slice(&frame([0xFF, 0xF5, 0x80, 0x00]));
        assert!(stream(&other).is_none());
        assert!(stream(&[&[0u8][..], &frame(V1L3)].concat()).is_none(), "a byte before the frame, with no tag to search past");
        assert!(stream(b"plain text").is_none());
        assert_eq!(encoding(1), "mp1");
    }

    /// A layer I frame of 312 bytes with the header `head`, whose sizes of the
    /// bands start with `sizes`.
    fn layer_one(head: [u8; 4], sizes: &[u8]) -> Vec<u8> {
        let mut out = frame(head);
        assert_eq!(out.len(), 312);
        let start = if head[1] & 1 == 0 { 6 } else { 4 };
        out[start..start + sizes.len()].copy_from_slice(sizes);
        out
    }

    /// Two equal headers at the distance of a frame are frequent in the
    /// instructions and the tables of a program. The bytes between them are
    /// not a frame.
    #[test]
    fn a_header_that_comes_again_is_not_enough_for_a_stream() {
        const MONO: [u8; 4] = [0xFF, 0xFF, 0x90, 0xC0];
        const JOINT: [u8; 4] = [0xFF, 0xFF, 0x90, 0x50];
        let opens = |one: Vec<u8>| stream(&one.repeat(2)).is_some();
        assert!(opens(layer_one(MONO, &[0x99; 4])));
        assert!(opens(layer_one([0xFF, 0xFE, 0x90, 0xC0], &[0x99; 4])), "with a CRC before the sizes");
        assert!(!opens(layer_one(MONO, &[0x9F])), "no band has the size 15");
        assert!(!opens(layer_one(MONO, &[0xDD; 16])), "more samples than the frame has bits for");
        // Joint stereo with eight bands for each channel and 24 for both:
        // the size 3 in all 40 fills the frame's 2496 bits.
        assert!(opens(layer_one(JOINT, &[0x33; 20])));
        assert!(!opens(layer_one(JOINT, &[&[0x34][..], &[0x33; 19]].concat())));
        // Records of eight bytes, 48 of them as long as the layer III frame
        // that each one's first four bytes name.
        let records = [0xFF, 0xFB, 0x94, 0x64, 1, 2, 3, 4].repeat(200);
        assert_eq!(header(&records, 0).map(|h| h.frame_len), Some(384));
        assert!(stream(&records).is_none());
    }

    #[test]
    fn a_run_of_frames_ends_where_the_next_one_does_not_agree() {
        let frames = layer_one([0xFF, 0xFF, 0x90, 0xC0], &[0x99; 4]).repeat(5);
        let found = stream(&frames).expect("a stream");
        assert_eq!(run(&frames, &found), (5, 5 * 312));
        assert_eq!(run(&[&frames[..], &[0; 50]].concat(), &found), (5, 5 * 312));
        assert_eq!(run(&frames[..1400], &found), (5, 1400), "the last frame is cut short");
        let tagged = [&frames[..], b"TAG", &[b' '; 125], b"other bytes"].concat();
        assert_eq!(run(&tagged, &found), (5, 5 * 312 + 128));
        assert_eq!(run(&[&frames[..], &frame(V1L3)].concat(), &found), (5, 5 * 312), "a frame of another layer");
        let emphasized = layer_one([0xFF, 0xFF, 0x90, 0xC1], &[0x99; 4]);
        assert_eq!(run(&[&frames[..], &emphasized].concat(), &found), (5, 5 * 312), "a frame with another emphasis");
    }
}

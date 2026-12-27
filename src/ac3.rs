//! AC-3 and E-AC-3 streams, as ATSC A/52 lays a frame out: the sync word
//! 0x0B77; in AC-3 a CRC, the code of the sample rate and the code of the
//! frame's size; in E-AC-3 the frame's type, its substream, its size, the
//! code of the sample rate and how many blocks it has; then the version of the
//! format and the channels. The header gives the frame's length, so the next
//! frame begins where the frame ends.

use crate::detect::Field;

/// A frame's header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Header {
    /// `ac3` or `eac3`.
    pub encoding: &'static str,
    /// The version of the format: 10 at most for AC-3, 11 to 16 for E-AC-3.
    pub version: u8,
    /// Samples a second.
    pub rate: u32,
    /// Kilobits a second.
    pub bitrate: u32,
    /// The channels, the one for low frequencies among them.
    pub channels: u8,
    /// The code of the frame's size, which only AC-3 has.
    pub size_code: Option<u8>,
    /// The frame's bytes, its header included.
    pub frame_len: usize,
}

/// The bitrates of AC-3 in kilobits a second. The code of the frame's size
/// without its lowest bit is the index.
const BITRATES: [u32; 19] = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640];

const RATES: [u32; 3] = [48_000, 44_100, 32_000];

/// The channels of each channel mode, without the one for low frequencies.
const CHANNELS: [u8; 8] = [2, 1, 2, 3, 3, 4, 4, 5];

impl Header {
    /// Whether this frame can follow a frame with the header `first` in one
    /// stream: both have the same encoding, version and sample rate.
    fn agrees(&self, first: &Header) -> bool {
        (self.encoding, self.version, self.rate) == (first.encoding, first.version, first.rate)
    }
}

/// The frame header at `at`, where the bytes there are a valid one.
pub(crate) fn header(b: &[u8], at: usize) -> Option<Header> {
    let h = b.get(at..at.checked_add(8)?)?;
    if h[..2] != [0x0B, 0x77] {
        return None;
    }
    match h[5] >> 3 {
        version @ 0..=10 => ac3(h, version),
        version @ 11..=16 => eac3(h, version),
        _ => None,
    }
}

fn ac3(h: &[u8], version: u8) -> Option<Header> {
    let (rate_code, size_code) = (h[4] >> 6, h[4] & 0x3F);
    let rate = *RATES.get(usize::from(rate_code))?;
    let bitrate = *BITRATES.get(usize::from(size_code >> 1))?;
    // The frame's size is counted in words of 16 bits.
    let words = match rate_code {
        0 => 2 * bitrate,
        1 => 320 * bitrate / 147 + u32::from(size_code & 1),
        _ => 3 * bitrate,
    };
    // Levels for mixing down come between the channel mode and the bit that
    // says whether there is a channel for low frequencies.
    let mode = h[6] >> 5;
    let levels = 2 * (u32::from(mode & 1 != 0 && mode != 1) + u32::from(mode & 4 != 0) + u32::from(mode == 2));
    let low = (u16::from_be_bytes([h[6], h[7]]) >> (12 - levels)) & 1;
    // Versions 9 and 10 have a half and a quarter of the rates.
    let part = u32::from(version.saturating_sub(8));
    Some(Header {
        encoding: "ac3",
        version,
        rate: rate >> part,
        bitrate: bitrate >> part,
        channels: CHANNELS[usize::from(mode)] + low as u8,
        size_code: Some(size_code),
        frame_len: 2 * words as usize,
    })
}

fn eac3(h: &[u8], version: u8) -> Option<Header> {
    const RESERVED: u8 = 3;
    if h[2] >> 6 == RESERVED {
        return None;
    }
    let frame_len = 2 * (usize::from(u16::from_be_bytes([h[2] & 7, h[3]])) + 1);
    let second = (h[4] >> 4) & 3;
    // The three rates have a code for the blocks after them, and half of them
    // always comes with six blocks.
    let (rate, blocks) = match RATES.get(usize::from(h[4] >> 6)) {
        Some(&rate) => (rate, [1, 2, 3, 6][usize::from(second)]),
        None => (RATES.get(usize::from(second))? / 2, 6),
    };
    Some(Header {
        encoding: "eac3",
        version,
        rate,
        bitrate: (frame_len as u64 * 8 * u64::from(rate) / (blocks * 256) / 1000) as u32,
        channels: CHANNELS[usize::from((h[4] >> 1) & 7)] + (h[4] & 1),
        size_code: None,
        frame_len,
    })
    .filter(|found| found.frame_len >= h.len())
}

/// The first frame's header of the stream that `b` begins with: the next
/// frame's header agrees with it, or `b` ends with the first frame.
pub(crate) fn stream(b: &[u8]) -> Option<Header> {
    let first = header(b, 0)?;
    let follows = header(b, first.frame_len).is_some_and(|next| next.agrees(&first));
    (follows || b.len() == first.frame_len).then_some(first)
}

/// How many frames follow each other from the start of `b`, each with a
/// header that agrees with `first`, and where the last one ends. A last frame
/// that the input cuts short ends with the input.
pub(crate) fn run(b: &[u8], first: &Header) -> (usize, usize) {
    let (mut frames, mut at) = (0, 0);
    while let Some(found) = header(b, at).filter(|found| found.agrees(first)) {
        frames += 1;
        at += found.frame_len;
    }
    (frames, at.min(b.len()))
}

/// The fields of the stream with this header: `encoding`, `sample_rate`,
/// `bitrate` in kilobits a second, `channels`, for AC-3 `frame_size_code`, and
/// `bitstream_id`, the version.
pub(crate) fn fields(h: &Header) -> Vec<Field> {
    let mut out = vec![
        Field::text("encoding", h.encoding),
        Field::int("sample_rate", h.rate),
        Field::int("bitrate", h.bitrate),
        Field::int("channels", h.channels),
    ];
    out.extend(h.size_code.map(|code| Field::int("frame_size_code", code)));
    out.push(Field::int("bitstream_id", h.version));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame with these header bytes after the sync word, filled with 0x55.
    fn frame(head: [u8; 6]) -> Vec<u8> {
        let mut out = [&[0x0B, 0x77][..], &head].concat();
        let len = header(&out, 0).expect("a header").frame_len;
        out.resize(len, 0x55);
        out
    }

    /// 192 kbit/s, 48 kHz, stereo.
    const STEREO: [u8; 6] = [0x12, 0x34, 0x14, 0x40, 0x43, 0x80];

    #[test]
    fn a_header_gives_the_rate_the_channels_and_the_length_of_its_frame() {
        let shown = |head: [u8; 6]| {
            let h = header(&frame(head), 0).expect("a header");
            let fields: Vec<String> = fields(&h).iter().map(Field::shown).collect();
            format!("{} bytes: {}", h.frame_len, fields.join(" "))
        };
        // The bytes that open two files which ffmpeg reads the same way.
        assert_eq!(shown([0xCC, 0x04, 0x40, 0x40, 0x2F, 0x84]), "138 bytes: encoding=ac3 sample_rate=44100 bitrate=32 channels=1 frame_size_code=0 bitstream_id=8");
        assert_eq!(shown(STEREO), "768 bytes: encoding=ac3 sample_rate=48000 bitrate=192 channels=2 frame_size_code=20 bitstream_id=8");
        // Three channels in front and two behind, with one for low
        // frequencies after the two levels.
        assert_eq!(shown([0, 0, 0x1C, 0x40, 0b1110_0001, 0]), "1536 bytes: encoding=ac3 sample_rate=48000 bitrate=384 channels=6 frame_size_code=28 bitstream_id=8");
        assert_eq!(shown([0, 0, 0x81, 0x48, 0x40, 0]), "192 bytes: encoding=ac3 sample_rate=16000 bitrate=16 channels=2 frame_size_code=1 bitstream_id=9");
        // E-AC-3: a frame of 768 bytes with six blocks, then half of 48 kHz.
        assert_eq!(shown([0x01, 0x7F, 0x3F, 0x80, 0, 0]), "768 bytes: encoding=eac3 sample_rate=48000 bitrate=192 channels=6 bitstream_id=16");
        assert_eq!(shown([0x00, 0xFF, 0xC4, 0x80, 0, 0]), "512 bytes: encoding=eac3 sample_rate=24000 bitrate=64 channels=2 bitstream_id=16");
        for (head, what) in [
            ([0, 0, 0xD4, 0x40, 0x40, 0], "a reserved sample rate"),
            ([0, 0, 0x26, 0x40, 0x40, 0], "a size code past the last one"),
            ([0, 0, 0x14, 0x88, 0x40, 0], "a version past the last one"),
            ([0xC1, 0x7F, 0x3F, 0x80, 0, 0], "a reserved type of E-AC-3"),
            ([0x01, 0x7F, 0xFF, 0x80, 0, 0], "a reserved half rate"),
            ([0x00, 0x02, 0x3F, 0x80, 0, 0], "a frame shorter than its header"),
        ] {
            assert_eq!(header(&[&[0x0B, 0x77][..], &head].concat(), 0), None, "{what}");
        }
    }

    #[test]
    fn a_stream_is_frames_that_follow_each_other() {
        let one = frame(STEREO);
        assert!(stream(&one).is_some(), "one frame that ends with the input");
        assert!(stream(&one[..700]).is_none(), "a frame cut short, with nothing after it");
        assert!(stream(&[&one[..], b"other bytes"].concat()).is_none());
        assert!(stream(&[one.clone(), frame([0, 0, 0x54, 0x40, 0x40, 0])].concat()).is_none(), "another sample rate");
        let three = [&one.repeat(3)[..], &[0; 40]].concat();
        let first = stream(&three).expect("a stream");
        assert_eq!(run(&three, &first), (3, 3 * 768));
        assert_eq!(run(&three[..2000], &first), (3, 2000), "the last frame is cut short");
        assert_eq!(run(&three, &header(&frame([0, 0, 0x54, 0x40, 0x40, 0]), 0).expect("a header")), (0, 0));
    }
}

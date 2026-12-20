//! AVI, as Microsoft's RIFF AVI file format lays it out: a RIFF form of type
//! `AVI ` whose `hdrl` list holds the `avih` main header and one `strl` list
//! a stream, each with its `strh` stream header and `strf` format chunk, a
//! `BITMAPINFOHEADER` for a video stream and a `WAVEFORMATEX` for an audio
//! one; the `movi` list holds the data. The main header gives the frame time,
//! the frame count and the picture size, the stream headers the codecs. The
//! walk hands each stream over as one member: the data chunks of its number,
//! `00dc`, `01wb` and the rest, one after another, from the `movi` list and
//! its `rec ` sublists and from the `AVIX` forms OpenDML files add.

use crate::archive::{Member, Opened};
use crate::detect::Field;

/// Whether `b` opens a RIFF form of type `AVI `.
#[must_use]
pub fn is_avi(b: &[u8]) -> bool {
    b.starts_with(b"RIFF") && b.get(8..12) == Some(&b"AVI "[..])
}

fn u16_le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*b.get(at..)?.first_chunk::<2>()?))
}

fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

/// The chunks in `start..end`: each one's id, where its bytes start and how
/// many the header says, in order, ending at the first header the input
/// cuts short.
fn chunks(b: &[u8], start: usize, end: usize) -> impl Iterator<Item = (&[u8], usize, usize)> {
    let mut p = start;
    std::iter::from_fn(move || {
        if p + 8 > end {
            return None;
        }
        let (id, size) = (b.get(p..p + 4)?, u32_le(b, p + 4)?);
        let (data, size) = (p + 8, size as usize);
        p = data.checked_add(size).and_then(|n| n.checked_add(size & 1)).unwrap_or(usize::MAX);
        Some((id, data, size))
    })
}

/// One stream of the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stream {
    /// `vids`, `auds`, `txts` or `mids`.
    pub kind: String,
    /// The handler four-character code as written.
    pub handler: String,
    pub scale: u32,
    pub rate: u32,
    pub length: u32,
    /// The codec as ffmpeg names it, from the format chunk.
    pub codec: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub channels: Option<u16>,
    pub sample_rate: Option<u32>,
    pub bits: Option<u16>,
}

impl Stream {
    /// Frames or samples a second, from the rate and the scale.
    #[must_use]
    pub fn per_second(&self) -> Option<f64> {
        (self.scale > 0 && self.rate > 0).then(|| f64::from(self.rate) / f64::from(self.scale))
    }
}

/// The file as its headers describe it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Avi {
    pub micro_sec_per_frame: u32,
    pub flags: u32,
    pub total_frames: u32,
    /// The stream count the main header gives.
    pub streams: u32,
    pub width: u32,
    pub height: u32,
    pub stream_list: Vec<Stream>,
}

impl Avi {
    /// Frames a second from the main header's frame time.
    #[must_use]
    pub fn frame_rate(&self) -> Option<f64> {
        (self.micro_sec_per_frame > 0).then(|| 1e6 / f64::from(self.micro_sec_per_frame))
    }

    /// The seconds the frames play for.
    #[must_use]
    pub fn duration(&self) -> Option<f64> {
        (self.micro_sec_per_frame > 0).then(|| f64::from(self.total_frames) * f64::from(self.micro_sec_per_frame) / 1e6)
    }
}

/// A video four-character code, or the biCompression field, as ffmpeg names
/// the codec; zero is uncompressed.
#[must_use]
pub fn video_codec(fourcc: &[u8; 4]) -> String {
    let lower: String = fourcc.iter().map(|&c| c.to_ascii_lowercase() as char).collect();
    let trimmed = lower.trim_end_matches(['\0', ' ']);
    let name = match trimmed {
        "" | "dib" | "raw" => "rawvideo",
        "mp42" => "msmpeg4v2",
        "mp43" | "div3" | "div4" | "mpg3" => "msmpeg4v3",
        "mp4v" | "divx" | "dx50" | "xvid" | "fmp4" | "dvx3" | "mp4s" => "mpeg4",
        "h264" | "x264" | "avc1" | "davc" => "h264",
        "hevc" | "h265" | "hvc1" | "x265" => "hevc",
        "mjpg" | "ljpg" => "mjpeg",
        "vp80" => "vp8",
        "vp90" => "vp9",
        "av01" => "av1",
        "cvid" => "cinepak",
        "wmv1" => "wmv1",
        "wmv2" => "wmv2",
        "wmv3" | "wvc1" => "wmv3",
        "dvsd" | "dvhd" | "dvsl" => "dvvideo",
        "iv50" => "indeo5",
        "iv41" => "indeo4",
        "iv32" => "indeo3",
        "mpg2" | "mpeg" => "mpeg2video",
        "mpg1" | "pim1" => "mpeg1video",
        "ffv1" => "ffv1",
        "hfyu" | "huff" => "huffyuv",
        "theo" => "theora",
        "flv1" => "flv1",
        "h263" | "u263" => "h263",
        "svq3" => "svq3",
        "i420" | "iyuv" | "yv12" | "yuy2" | "uyvy" => "rawvideo",
        _ => return trimmed.to_string(),
    };
    name.to_string()
}

/// A WAVE format tag, with the bits a sample for PCM, as ffmpeg names the
/// codec.
#[must_use]
pub fn audio_codec(tag: u16, bits: u16) -> String {
    let name = match tag {
        1 => match bits {
            8 => "pcm_u8",
            24 => "pcm_s24le",
            32 => "pcm_s32le",
            _ => "pcm_s16le",
        },
        2 => "adpcm_ms",
        3 => {
            if bits == 64 {
                "pcm_f64le"
            } else {
                "pcm_f32le"
            }
        }
        6 => "pcm_alaw",
        7 => "pcm_mulaw",
        0x11 => "adpcm_ima_wav",
        0x50 => "mp2",
        0x55 => "mp3",
        0x160 => "wmav1",
        0x161 => "wmav2",
        0x162 => "wmapro",
        0x2000 => "ac3",
        0x2001 => "dts",
        0xFF => "aac",
        0x566F => "vorbis",
        0xF1AC => "flac",
        _ => return format!("0x{tag:x}"),
    };
    name.to_string()
}

/// The `hdrl` list of the file `b`: the main header and the streams.
#[must_use]
pub fn read(b: &[u8]) -> Option<Avi> {
    if !is_avi(b) {
        return None;
    }
    let (_, hdrl_at, hdrl_size) = chunks(b, 12, b.len()).find(|(id, at, _)| *id == b"LIST" && b.get(*at..*at + 4) == Some(&b"hdrl"[..]))?;
    let hdrl_end = hdrl_at.saturating_add(hdrl_size).min(b.len());
    let mut found = Avi::default();
    let mut main = false;
    for (id, at, size) in chunks(b, hdrl_at + 4, hdrl_end) {
        match id {
            b"avih" if size >= 40 => {
                found.micro_sec_per_frame = u32_le(b, at)?;
                found.flags = u32_le(b, at + 12)?;
                found.total_frames = u32_le(b, at + 16)?;
                found.streams = u32_le(b, at + 24)?;
                found.width = u32_le(b, at + 32)?;
                found.height = u32_le(b, at + 36)?;
                main = true;
            }
            b"LIST" if b.get(at..at + 4) == Some(&b"strl"[..]) => {
                found.stream_list.push(stream(b, at + 4, at.saturating_add(size).min(b.len())));
            }
            _ => {}
        }
    }
    main.then_some(found)
}

/// One `strl` list's stream header and format chunk.
fn stream(b: &[u8], start: usize, end: usize) -> Stream {
    let mut found = Stream::default();
    for (id, at, size) in chunks(b, start, end) {
        match id {
            b"strh" if size >= 36 => {
                found.kind = String::from_utf8_lossy(&b[at..at + 4]).to_string();
                found.handler = String::from_utf8_lossy(&b[at + 4..at + 8]).trim_end_matches('\0').to_string();
                found.scale = u32_le(b, at + 20).unwrap_or(0);
                found.rate = u32_le(b, at + 24).unwrap_or(0);
                found.length = u32_le(b, at + 32).unwrap_or(0);
            }
            b"strf" => match found.kind.as_str() {
                "vids" if size >= 20 => {
                    found.width = u32_le(b, at + 4).map(|w| w.cast_signed().unsigned_abs());
                    found.height = u32_le(b, at + 8).map(|h| h.cast_signed().unsigned_abs());
                    if let Some(compression) = b.get(at + 16..at + 20) {
                        found.codec = video_codec(&[compression[0], compression[1], compression[2], compression[3]]);
                    }
                }
                "auds" if size >= 16 => {
                    let tag = u16_le(b, at).unwrap_or(0);
                    found.channels = u16_le(b, at + 2);
                    found.sample_rate = u32_le(b, at + 4);
                    found.bits = u16_le(b, at + 14);
                    found.codec = audio_codec(tag, found.bits.unwrap_or(0));
                }
                _ => {}
            },
            _ => {}
        }
    }
    found
}

/// The data chunks in `start..end` appended to the stream buffers they
/// belong to, by the stream number the chunk id opens with; a `movi` or
/// `rec ` list is walked into.
fn collect(b: &[u8], start: usize, end: usize, buffers: &mut [Vec<u8>], errors: &mut Vec<String>) {
    for (id, at, size) in chunks(b, start, end) {
        let data_end = at.saturating_add(size).min(b.len());
        if id == b"LIST" {
            if matches!(b.get(at..at + 4), Some(b"movi" | b"rec ")) {
                collect(b, at + 4, data_end, buffers, errors);
            }
            continue;
        }
        let hex = |c: u8| (c as char).to_digit(16);
        let (Some(high), Some(low)) = (hex(id[0]), hex(id[1])) else { continue };
        if !matches!(&id[2..4], b"dc" | b"db" | b"wb" | b"tx" | b"pc") {
            continue;
        }
        let stream = (high * 16 + low) as usize;
        match buffers.get_mut(stream) {
            Some(buffer) => buffer.extend_from_slice(&b[at.min(data_end)..data_end]),
            None => errors.push(format!("a data chunk of stream {stream} at byte {at}, which the headers do not list")),
        }
    }
}

/// The kind of stream a stream header's type makes it: `video`, `audio`,
/// `subtitle`, else `data`.
fn kind_of(stream: &Stream) -> &'static str {
    match stream.kind.as_str() {
        "vids" => "video",
        "auds" => "audio",
        "txts" => "subtitle",
        _ => "data",
    }
}

/// The fields a stream's member carries: `encoding`, `kind`, `stream`, the
/// picture size and frame rate of a video stream, the sample rate, channels
/// and bits of an audio stream, with a PCM stream's layout written as the
/// samples cut reads it.
fn member_fields(stream: &Stream, index: usize) -> Vec<Field> {
    let mut out = Vec::new();
    match stream.codec.as_str() {
        "pcm_u8" | "pcm_s16le" | "pcm_s24le" | "pcm_s32le" => {
            out.push(Field::text("encoding", "pcm"));
            out.push(Field::text("kind", kind_of(stream)));
            out.push(Field::text("byte_order", "little"));
            out.push(Field::flag("signed", stream.codec != "pcm_u8"));
        }
        "pcm_f32le" | "pcm_f64le" => {
            out.push(Field::text("encoding", "float"));
            out.push(Field::text("kind", kind_of(stream)));
            out.push(Field::text("byte_order", "little"));
        }
        _ => {
            out.push(Field::text("encoding", stream.codec.clone()));
            out.push(Field::text("kind", kind_of(stream)));
        }
    }
    out.push(Field::int("stream", index as u64));
    if stream.kind == "vids" {
        if let Some(width) = stream.width {
            out.push(Field::int("width", u64::from(width)));
        }
        if let Some(height) = stream.height {
            out.push(Field::int("height", u64::from(height)));
        }
        if let Some(rate) = stream.per_second() {
            out.push(Field::num("frame_rate", rate, 3));
        }
    }
    if stream.kind == "auds" {
        if let Some(rate) = stream.sample_rate {
            out.push(Field::int("sample_rate", u64::from(rate)));
        }
        if let Some(channels) = stream.channels {
            out.push(Field::int("channels", u64::from(channels)));
        }
        if let Some(bits) = stream.bits.filter(|&bits| bits > 0) {
            out.push(Field::int("bits_per_sample", u64::from(bits)));
        }
    }
    out
}

/// The streams of the AVI `b` as members, one a stream, named by kind:
/// `video`, `audio`, `audio-2`, `subtitle`, else `stream-N`; each holds its
/// data chunks one after another, with the fields its headers give.
///
/// # Errors
///
/// No AVI headers list, or one that lists no stream; a data chunk of a
/// stream the headers do not list is an error beside the members.
pub fn members(b: &[u8]) -> Result<Opened, String> {
    let avi = read(b).ok_or("no AVI headers list with a main header")?;
    if avi.stream_list.is_empty() {
        return Err("an AVI headers list with no stream".to_string());
    }
    let mut buffers: Vec<Vec<u8>> = vec![Vec::new(); avi.stream_list.len()];
    let mut errors = Vec::new();
    // The first RIFF form, then the AVIX forms after it.
    let mut form = 0usize;
    while form + 12 <= b.len() && b.get(form..form + 4) == Some(b"RIFF") {
        let size = u32_le(b, form + 4).unwrap_or(0) as usize;
        let end = form.saturating_add(8).saturating_add(size).min(b.len());
        collect(b, form + 12, end, &mut buffers, &mut errors);
        form = end + (size & 1);
    }
    let mut members = Vec::new();
    let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for (index, (stream, bytes)) in avi.stream_list.iter().zip(buffers).enumerate() {
        let base = match kind_of(stream) {
            "data" => "stream",
            kind => kind,
        };
        let count = counts.entry(base).or_insert(0);
        let path = match (base, *count) {
            ("stream", _) => format!("stream-{index}"),
            (_, 0) => base.to_string(),
            (_, n) => format!("{base}-{}", n + 1),
        };
        *count += 1;
        members.push(Member { path, bytes: bytes.into(), fields: member_fields(stream, index) });
    }
    Ok(Opened { kind: "avi", members, errors })
}

/// The fields of an AVI: `streams`, `frames`, `duration`, `frame_rate`,
/// `encoding`, `width` and `height` from the main header and the first video
/// stream, and `audio_encoding`, `sample_rate` and `channels` from the first
/// audio stream.
#[must_use]
pub fn fields(b: &[u8]) -> Vec<Field> {
    let Some(avi) = read(b) else { return Vec::new() };
    let mut out = vec![Field::int("streams", u64::from(avi.streams)), Field::int("frames", u64::from(avi.total_frames))];
    if let Some(seconds) = avi.duration() {
        out.push(Field::num("duration", seconds, 3));
    }
    let video = avi.stream_list.iter().find(|s| s.kind == "vids");
    if let Some(v) = video {
        out.push(Field::text("encoding", v.codec.clone()));
    }
    out.push(Field::int("width", u64::from(avi.width)));
    out.push(Field::int("height", u64::from(avi.height)));
    if let Some(rate) = video.and_then(Stream::per_second).or_else(|| avi.frame_rate()) {
        out.push(Field::num("frame_rate", rate, 3));
    }
    if let Some(a) = avi.stream_list.iter().find(|s| s.kind == "auds") {
        out.push(Field::text("audio_encoding", a.codec.clone()));
        if let Some(rate) = a.sample_rate {
            out.push(Field::int("sample_rate", u64::from(rate)));
        }
        if let Some(channels) = a.channels {
            out.push(Field::int("channels", u64::from(channels)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = id.to_vec();
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
        out
    }

    fn list(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        chunk(b"LIST", &body)
    }

    fn file() -> Vec<u8> {
        let mut avih = Vec::new();
        for v in [40_000u32, 1_000_000, 0, 0x910, 250, 0, 2, 0, 320, 240, 0, 0, 0, 0] {
            avih.extend_from_slice(&v.to_le_bytes());
        }
        let mut strh_v = b"vidsMP42".to_vec();
        for v in [0u32, 0, 0, 1, 25, 0, 250, 0, 10_000, 0, 0] {
            strh_v.extend_from_slice(&v.to_le_bytes());
        }
        let mut strf_v = Vec::new();
        for v in [40u32, 320, 240] {
            strf_v.extend_from_slice(&v.to_le_bytes());
        }
        strf_v.extend_from_slice(&[1, 0, 24, 0]);
        strf_v.extend_from_slice(b"MP42");
        strf_v.extend_from_slice(&[0; 20]);
        let mut strh_a = b"auds\0\0\0\0".to_vec();
        for v in [0u32, 0, 0, 1, 44_100, 0, 441_000, 0, 0, 0, 0] {
            strh_a.extend_from_slice(&v.to_le_bytes());
        }
        let mut strf_a = Vec::new();
        strf_a.extend_from_slice(&0x55u16.to_le_bytes());
        strf_a.extend_from_slice(&2u16.to_le_bytes());
        strf_a.extend_from_slice(&44_100u32.to_le_bytes());
        strf_a.extend_from_slice(&16_000u32.to_le_bytes());
        strf_a.extend_from_slice(&1u16.to_le_bytes());
        strf_a.extend_from_slice(&0u16.to_le_bytes());
        strf_a.extend_from_slice(&12u16.to_le_bytes());
        strf_a.extend_from_slice(&[0; 12]);
        let mut hdrl = chunk(b"avih", &avih);
        hdrl.extend(list(b"strl", &[chunk(b"strh", &strh_v), chunk(b"strf", &strf_v)].concat()));
        hdrl.extend(list(b"strl", &[chunk(b"strh", &strh_a), chunk(b"strf", &strf_a)].concat()));
        let mut body = b"AVI ".to_vec();
        body.extend(list(b"hdrl", &hdrl));
        body.extend(list(b"movi", &chunk(b"00dc", &[0; 6])));
        chunk(b"RIFF", &body)
    }

    #[test]
    fn the_headers_read_and_give_the_fields() {
        let data = file();
        assert!(is_avi(&data) && !is_avi(b"RIFF....WAVE"));
        let avi = read(&data).expect("reads");
        assert_eq!((avi.micro_sec_per_frame, avi.total_frames, avi.streams, avi.width, avi.height), (40_000, 250, 2, 320, 240));
        assert_eq!(avi.stream_list.len(), 2);
        assert_eq!((avi.stream_list[0].kind.as_str(), avi.stream_list[0].handler.as_str(), avi.stream_list[0].codec.as_str()), ("vids", "MP42", "msmpeg4v2"));
        assert_eq!((avi.stream_list[0].per_second(), avi.stream_list[0].width, avi.stream_list[0].height), (Some(25.0), Some(320), Some(240)));
        assert_eq!((avi.stream_list[1].codec.as_str(), avi.stream_list[1].channels, avi.stream_list[1].sample_rate, avi.stream_list[1].bits), ("mp3", Some(2), Some(44_100), Some(0)));
        let shown: Vec<String> = fields(&data).iter().map(Field::shown).collect();
        assert_eq!(
            shown,
            ["streams=2", "frames=250", "duration=10", "encoding=msmpeg4v2", "width=320", "height=240", "frame_rate=25", "audio_encoding=mp3", "sample_rate=44100", "channels=2"]
        );
        assert!(read(&data[..40]).is_none(), "no hdrl list");
        assert!(fields(b"RIFF\x00\x00\x00\x00AVI ").is_empty());
        // The walk: one member a stream, its chunks one after another.
        let opened = members(&data).expect("opens");
        assert_eq!(opened.kind, "avi");
        assert!(opened.errors.is_empty(), "{:?}", opened.errors);
        assert_eq!(opened.members.len(), 2);
        assert_eq!((opened.members[0].path.as_str(), &opened.members[0].bytes[..]), ("video", &[0u8; 6][..]));
        assert_eq!((opened.members[1].path.as_str(), opened.members[1].bytes.len()), ("audio", 0));
        let shown: Vec<String> = opened.members[0].fields.iter().map(Field::shown).collect();
        assert_eq!(shown, ["encoding=msmpeg4v2", "kind=video", "stream=0", "width=320", "height=240", "frame_rate=25"]);
        let shown: Vec<String> = opened.members[1].fields.iter().map(Field::shown).collect();
        assert_eq!(shown, ["encoding=mp3", "kind=audio", "stream=1", "sample_rate=44100", "channels=2"]);
    }

    #[test]
    fn codecs_are_named_as_ffmpeg_names_them() {
        assert_eq!(video_codec(b"XVID"), "mpeg4");
        assert_eq!(video_codec(b"H264"), "h264");
        assert_eq!(video_codec(b"\0\0\0\0"), "rawvideo");
        assert_eq!(video_codec(b"ZZ99"), "zz99");
        assert_eq!(audio_codec(1, 8), "pcm_u8");
        assert_eq!(audio_codec(1, 16), "pcm_s16le");
        assert_eq!(audio_codec(2, 4), "adpcm_ms");
        assert_eq!(audio_codec(0xFF, 16), "aac");
        assert_eq!(audio_codec(0x1234, 16), "0x1234");
    }
}

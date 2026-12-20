//! The ISO base media file format, MP4, QuickTime, M4A and 3GP, as ISO/IEC
//! 14496-12 lays it out: boxes of a size and a type, the movie box holding
//! one track box a stream with its media header, handler, sample description
//! and sample tables, and the media data boxes holding the samples the
//! tables point at. The fields come from the movie header and the first
//! video and audio tracks. The walk hands each track over as one member: an
//! H.264 or HEVC track as an Annex B byte stream from its `avcC` or `hvcC`
//! record, an AAC track as ADTS frames from the AudioSpecificConfig in its
//! `esds` descriptor, and any other as its samples one after another.

use crate::archive::{Member, Opened};
use crate::detect::Field;
use crate::elementary;

fn u16_be(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(*b.get(at..)?.first_chunk::<2>()?))
}

fn u32_be(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

fn u64_be(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(*b.get(at..)?.first_chunk::<8>()?))
}

/// The box types a file may open with: the file type box, or a QuickTime
/// movie's first box where it has none.
const OPENERS: [&[u8; 4]; 9] = [b"ftyp", b"moov", b"mdat", b"free", b"skip", b"wide", b"pnot", b"styp", b"uuid"];

/// Whether `b` opens with a box of a type a file opens with, of a size the
/// input holds the header of.
#[must_use]
pub fn is_isobmff(b: &[u8]) -> bool {
    let Some(size) = u32_be(b, 0) else { return false };
    (size == 0 || size == 1 || size >= 8) && b.get(4..8).is_some_and(|t| OPENERS.iter().any(|o| &o[..] == t))
}
/// One box: its type, where its header starts, and where its data starts
/// and ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BoxAt {
    kind: [u8; 4],
    at: usize,
    start: usize,
    end: usize,
}

/// The boxes in `start..end`, in order, ending at the first whose header
/// the input cuts short or whose size is nonsense.
fn boxes(b: &[u8], start: usize, end: usize) -> impl Iterator<Item = BoxAt> + '_ {
    let mut at = start;
    let end = end.min(b.len());
    std::iter::from_fn(move || {
        if at + 8 > end {
            return None;
        }
        let size = u32_be(b, at)?;
        let kind = [b[at + 4], b[at + 5], b[at + 6], b[at + 7]];
        let (data, box_end) = match size {
            0 => (at + 8, end),
            1 => (at + 16, usize::try_from(u64_be(b, at + 8)?).map_or(end, |n| at.saturating_add(n))),
            _ => (at + 8, at + size as usize),
        };
        let box_end = box_end.min(end);
        if box_end < data {
            return None;
        }
        let header = at;
        at = box_end;
        Some(BoxAt { kind, at: header, start: data, end: box_end })
    })
}

fn child(b: &[u8], start: usize, end: usize, kind: &[u8; 4]) -> Option<BoxAt> {
    boxes(b, start, end).find(|x| &x.kind == kind)
}

/// The sample description of a track: the codec and what the entry says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Description {
    /// The entry's four-character format.
    pub format: String,
    /// The codec as ffmpeg names it.
    pub codec: String,
    pub width: Option<u16>,
    pub height: Option<u16>,
    pub channels: Option<u32>,
    pub sample_size: Option<u32>,
    pub sample_rate: Option<u32>,
    /// A PCM track's layout: bits, big-endian, signed, float.
    pub pcm: Option<(u32, bool, bool, bool)>,
    /// The `avcC` or `hvcC` record, or the AudioSpecificConfig of an `esds`.
    pub config: Vec<u8>,
}

/// The object type indication of an `esds` descriptor's decoder config, and
/// its decoder specific info.
fn esds(data: &[u8]) -> Option<(u8, Vec<u8>)> {
    // A descriptor's size is one to four bytes, each with a continuation bit.
    fn descriptor(b: &[u8], at: usize) -> Option<(u8, usize, usize)> {
        let tag = *b.get(at)?;
        let mut size = 0usize;
        let mut p = at + 1;
        for _ in 0..4 {
            let byte = *b.get(p)?;
            p += 1;
            size = (size << 7) | usize::from(byte & 0x7F);
            if byte & 0x80 == 0 {
                break;
            }
        }
        Some((tag, p, p + size))
    }
    let (tag, mut p, end) = descriptor(data, 4)?;
    if tag != 3 {
        return None;
    }
    let flags = *data.get(p + 2)?;
    p += 3;
    if flags & 0x80 != 0 {
        p += 2;
    }
    if flags & 0x40 != 0 {
        p += 1 + usize::from(*data.get(p)?);
    }
    if flags & 0x20 != 0 {
        p += 2;
    }
    let (tag, q, config_end) = descriptor(data, p.min(end))?;
    if tag != 4 {
        return None;
    }
    let object_type = *data.get(q)?;
    let mut info = Vec::new();
    if q + 13 < config_end
        && let Some((5, s, e)) = descriptor(data, q + 13)
    {
        info = data.get(s..e)?.to_vec();
    }
    Some((object_type, info))
}

/// A four-character code of a video sample entry as ffmpeg names the codec.
fn video_codec(format: &str) -> &'static str {
    match format {
        "avc1" | "avc2" | "avc3" | "avc4" => "h264",
        "hvc1" | "hev1" | "hvc2" | "hev2" => "hevc",
        "mp4v" => "mpeg4",
        "jpeg" | "mjpa" | "mjpb" => "mjpeg",
        "png " => "png",
        "apcn" | "apch" | "apcs" | "apco" | "ap4h" | "ap4x" => "prores",
        "vp08" => "vp8",
        "vp09" => "vp9",
        "av01" => "av1",
        "s263" | "h263" => "h263",
        "SVQ3" => "svq3",
        "SVQ1" => "svq1",
        "cvid" => "cinepak",
        "rle " => "qtrle",
        "raw " => "rawvideo",
        "dvc " | "dvcp" | "dvpp" | "dvhp" | "dvh5" | "dvh6" | "dvhq" => "dvvideo",
        "mp2v" | "m2v1" => "mpeg2video",
        "vc-1" => "vc1",
        _ => "",
    }
}

/// A four-character code of an audio sample entry as ffmpeg names the
/// codec, with the PCM layouts.
fn audio_codec(format: &str, sample_size: u32) -> (&'static str, Option<(u32, bool, bool, bool)>) {
    match format {
        "mp4a" => ("aac", None),
        "Opus" => ("opus", None),
        "fLaC" => ("flac", None),
        ".mp3" => ("mp3", None),
        "ac-3" => ("ac3", None),
        "ec-3" => ("eac3", None),
        "alac" => ("alac", None),
        "samr" => ("amr_nb", None),
        "sawb" => ("amr_wb", None),
        "ulaw" => ("pcm_mulaw", None),
        "alaw" => ("pcm_alaw", None),
        "ima4" => ("adpcm_ima_qt", None),
        "sowt" => ("pcm_s16le", Some((16, false, true, false))),
        "twos" => ("pcm_s16be", Some((16, true, true, false))),
        "in24" => ("pcm_s24be", Some((24, true, true, false))),
        "in32" => ("pcm_s32be", Some((32, true, true, false))),
        "fl32" => ("pcm_f32be", Some((32, true, true, true))),
        "fl64" => ("pcm_f64be", Some((64, true, true, true))),
        "raw " if sample_size <= 8 => ("pcm_u8", Some((8, false, false, false))),
        "raw " | "NONE" => ("pcm_s16be", Some((16, true, true, false))),
        _ => ("", None),
    }
}

/// The first entry of the sample description box whose data is `data`,
/// for a track of `handler`.
fn description(b: &[u8], data: usize, end: usize, handler: &[u8; 4]) -> Option<Description> {
    let entry = data + 8;
    let entry_size = u32_be(b, entry)? as usize;
    let entry_end = entry.saturating_add(entry_size).min(end);
    let format_bytes = b.get(entry + 4..entry + 8)?;
    let format = String::from_utf8_lossy(format_bytes).to_string();
    let mut found = Description { format: format.clone(), ..Description::default() };
    let children_at;
    if handler == b"vide" {
        found.width = u16_be(b, entry + 32);
        found.height = u16_be(b, entry + 34);
        found.codec = video_codec(&format).to_string();
        children_at = entry + 86;
    } else if handler == b"soun" {
        let version = u16_be(b, entry + 16)?;
        if version == 2 {
            let rate = u64_be(b, entry + 40).map(f64::from_bits);
            found.sample_rate = rate.map(|r| r.round().max(0.0) as u32);
            found.channels = u32_be(b, entry + 48);
            found.sample_size = u32_be(b, entry + 56);
            let flags = u32_be(b, entry + 60)?;
            if format == "lpcm" {
                let bits = found.sample_size.unwrap_or(16);
                found.pcm = Some((bits, flags & 2 != 0, flags & 4 != 0, flags & 1 != 0));
            }
            children_at = entry + 72;
        } else {
            found.channels = u16_be(b, entry + 24).map(u32::from);
            found.sample_size = u16_be(b, entry + 26).map(u32::from);
            found.sample_rate = u32_be(b, entry + 32).map(|r| r >> 16);
            children_at = if version == 1 { entry + 52 } else { entry + 36 };
        }
        let (codec, pcm) = audio_codec(&format, found.sample_size.unwrap_or(16));
        found.codec = codec.to_string();
        if found.pcm.is_none() {
            found.pcm = pcm;
        }
        // An AMR entry's counts are the template's; the codec is mono at a
        // fixed rate, as ffmpeg reads it.
        match found.codec.as_str() {
            "amr_nb" => {
                found.channels = Some(1);
                found.sample_rate = Some(8000);
            }
            "amr_wb" => {
                found.channels = Some(1);
                found.sample_rate = Some(16_000);
            }
            _ => {}
        }
    } else {
        found.codec = match format.as_str() {
            "tx3g" => "mov_text".to_string(),
            "text" => "text".to_string(),
            "c608" => "eia_608".to_string(),
            _ => String::new(),
        };
        children_at = entry + 16;
    }
    for sub in boxes(b, children_at.min(entry_end), entry_end) {
        match &sub.kind {
            b"avcC" | b"hvcC" => found.config = b[sub.start..sub.end].to_vec(),
            b"esds" => {
                if let Some((object_type, info)) = esds(&b[sub.start..sub.end]) {
                    found.codec = match object_type {
                        0x40 | 0x66 | 0x67 | 0x68 => "aac",
                        0x69 | 0x6B => "mp3",
                        0x20 => "mpeg4",
                        0x60..=0x65 => "mpeg2video",
                        0x6A => "mpeg1video",
                        0x6C => "mjpeg",
                        0xA5 => "ac3",
                        0xA6 => "eac3",
                        0xA9..=0xAC => "dts",
                        0xDD => "vorbis",
                        _ => found.codec.as_str(),
                    }
                    .to_string();
                    found.config = info;
                    // An AAC entry's channel count and rate are conventions;
                    // the AudioSpecificConfig says what the stream has, as
                    // ffmpeg reads it.
                    if found.codec == "aac"
                        && let Some(asc) = elementary::audio_specific_config(&found.config)
                    {
                        if asc.channel_config != 0 {
                            found.channels = Some(if asc.channel_config == 7 { 8 } else { u32::from(asc.channel_config) });
                        }
                        if asc.sample_rate > 0 {
                            found.sample_rate = Some(asc.sample_rate);
                        }
                    }
                }
            }
            b"wave" => {
                if let Some(inner) = child(b, sub.start, sub.end, b"esds")
                    && let Some((_object_type, info)) = esds(&b[inner.start..inner.end])
                {
                    found.config = info;
                }
            }
            _ => {}
        }
    }
    if found.codec.is_empty() {
        found.codec = format.trim().to_ascii_lowercase();
    }
    Some(found)
}

/// One track as its boxes describe it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub id: u32,
    /// `vide`, `soun`, `text`, `subt` and the rest.
    pub handler: String,
    pub timescale: u32,
    /// In the track's timescale.
    pub duration: u64,
    /// The track header's picture size.
    pub width: u32,
    pub height: u32,
    pub description: Description,
    /// Each sample's offset in the file and its size, in order.
    pub samples: Samples,
    /// The sum of the sample durations, in the track's timescale.
    pub sample_time: u64,
    /// The samples' durations in decode order, as the time-to-sample table
    /// gives them: runs of a count of samples and the duration of each, in
    /// the track's timescale.
    pub durations: Vec<(u32, u32)>,
    /// How far each sample is presented after it is decoded, as the
    /// composition offset table gives them: runs of a count of samples and
    /// the offset of each, in the track's timescale. Empty where every sample
    /// is presented at its decode time.
    pub offsets: Vec<(u32, i32)>,
    /// The track's edit list, in order.
    pub edits: Vec<Edit>,
}

/// One entry of a track's edit list: how long it plays in the movie's
/// timescale, where in the track's media it starts, in the track's
/// timescale and `None` for an empty edit, and its rate as a 16.16 fixed
/// point number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edit {
    pub duration: u64,
    pub media_time: Option<i64>,
    pub rate: i32,
}

/// One sample's times in its track's timescale: when it is decoded, when it
/// is presented, and how long it lasts, as the tables give them before any
/// edit list is applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampleTime {
    pub decode: i64,
    pub presented: i64,
    pub duration: u64,
}

impl Track {
    #[must_use]
    pub fn is_video(&self) -> bool {
        self.handler == "vide"
    }

    #[must_use]
    pub fn is_audio(&self) -> bool {
        self.handler == "soun"
    }

    /// The seconds the track plays for.
    #[must_use]
    pub fn seconds(&self) -> Option<f64> {
        (self.timescale > 0).then(|| self.duration as f64 / f64::from(self.timescale))
    }

    /// Frames a second: the samples over the time they take.
    #[must_use]
    pub fn frame_rate(&self) -> Option<f64> {
        (self.timescale > 0 && self.sample_time > 0 && !self.samples.is_empty()).then(|| self.samples.len() as f64 * f64::from(self.timescale) / self.sample_time as f64)
    }

    /// Each sample's times, in decode order: the decode time is the sum of
    /// the durations before it, and the presentation time adds its
    /// composition offset. The list ends at the last sample the
    /// time-to-sample table gives a duration, and a last sample the table
    /// gives no time lasts to the end of the track's duration.
    #[must_use]
    pub fn sample_times(&self) -> Vec<SampleTime> {
        let mut out: Vec<SampleTime> = Vec::with_capacity(self.samples.len());
        let mut offsets = self.offsets.iter().flat_map(|&(count, offset)| std::iter::repeat_n(offset, count as usize));
        let mut decode = 0i64;
        'runs: for &(count, duration) in &self.durations {
            for _sample in 0..count {
                if out.len() == self.samples.len() {
                    break 'runs;
                }
                let offset = match offsets.next() {
                    Some(offset) => i64::from(offset),
                    None => 0,
                };
                out.push(SampleTime { decode, presented: decode.saturating_add(offset), duration: u64::from(duration) });
                decode = decode.saturating_add(i64::from(duration));
            }
        }
        if let Some(last) = out.last_mut()
            && last.duration == 0
            && self.duration > last.decode as u64
        {
            last.duration = self.duration - last.decode as u64;
        }
        out
    }

    /// How far the edit list moves the track's times, in its timescale, for
    /// a movie of `movie_timescale`: the empty edits before the first edit
    /// that plays media delay the track by their durations, and that edit
    /// starts at its media time, so the shift is the delay less the media
    /// time; zero with no edit list.
    ///
    /// # Errors
    ///
    /// An empty edit whose duration in the movie's timescale is no whole
    /// number of the track's ticks, a movie or track with no timescale, or a
    /// list of empty edits alone.
    pub fn edit_shift(&self, movie_timescale: u32) -> Result<i64, String> {
        let mut delay = 0i128;
        for edit in &self.edits {
            match edit.media_time {
                None => {
                    if movie_timescale == 0 || self.timescale == 0 {
                        return Err("an empty edit in a movie or track with no timescale".to_string());
                    }
                    let ticks = i128::from(edit.duration) * i128::from(self.timescale);
                    if ticks % i128::from(movie_timescale) != 0 {
                        return Err(format!("an empty edit of {} ticks of 1/{movie_timescale} s, which is no whole number of the track's ticks of 1/{} s", edit.duration, self.timescale));
                    }
                    delay += ticks / i128::from(movie_timescale);
                }
                Some(media_time) => {
                    return i64::try_from(delay - i128::from(media_time)).map_err(|e| format!("an edit list that moves the track past 64 bits of ticks ({e})"));
                }
            }
        }
        if self.edits.is_empty() { Ok(0) } else { Err("an edit list whose edits are all empty, which plays none of the track".to_string()) }
    }
}

/// The sizes of a track's samples: one for each, or one for every sample.
#[derive(Clone, Debug, PartialEq)]
enum Sizes {
    Each(Vec<u32>),
    Fixed(u32),
}

impl Default for Sizes {
    fn default() -> Sizes {
        Sizes::Each(Vec::new())
    }
}

/// A track's samples as its tables give them: their sizes, and the chunks
/// they fill in order. A sample starts where its chunk does, past the
/// samples before it in the chunk, so a table that gives one size for every
/// sample is kept as that size and the count.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Samples {
    sizes: Sizes,
    /// Each chunk's offset in the file and the samples it holds.
    chunks: Vec<(u64, u32)>,
    /// The samples of every chunk together.
    len: usize,
}

impl Samples {
    /// How many samples the chunks hold.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Each sample's offset in the file and its size, in order.
    pub fn iter(&self) -> impl Iterator<Item = (u64, u32)> + '_ {
        let mut first = 0usize;
        self.chunks.iter().flat_map(move |&(offset, n)| {
            let from = first;
            first += n as usize;
            let mut at = offset;
            (from..from + n as usize).map(move |k| {
                let size = match &self.sizes {
                    Sizes::Each(sizes) => sizes[k],
                    Sizes::Fixed(size) => *size,
                };
                let here = at;
                at = at.saturating_add(u64::from(size));
                (here, size)
            })
        })
    }
}

/// What a track's sample tables say: each sample's offset and size, the sum
/// of the durations, the durations as runs, and the composition offsets as
/// runs.
struct Tables {
    samples: Samples,
    sample_time: u64,
    durations: Vec<(u32, u32)>,
    offsets: Vec<(u32, i32)>,
}

/// The runs of a time-to-sample or composition offset box whose data is
/// `data`: each run's count, and its second word as `second` reads it. A
/// table whose stated entries run past its box is cut short, and gives
/// `None`.
fn table_runs<T>(b: &[u8], data: BoxAt, second: impl Fn(u32) -> T) -> Option<Vec<(u32, T)>> {
    let count = u32_be(b, data.start + 4)? as usize;
    let room = data.end.saturating_sub(data.start + 8) / 8;
    if count > room {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for k in 0..count {
        out.push((u32_be(b, data.start + 8 + 8 * k)?, second(u32_be(b, data.start + 12 + 8 * k)?)));
    }
    Some(out)
}

/// The sample tables of the `stbl` box whose data is `start..end`.
fn samples(b: &[u8], start: usize, end: usize) -> Option<Tables> {
    let mut sizes = Sizes::default();
    let mut count = 0usize;
    if let Some(stsz) = child(b, start, end, b"stsz") {
        let fixed = u32_be(b, stsz.start + 4)?;
        let stated = u32_be(b, stsz.start + 8)? as usize;
        if fixed != 0 {
            sizes = Sizes::Fixed(fixed);
            count = stated;
        } else {
            let mut each = Vec::new();
            for k in 0..stated {
                each.push(u32_be(b, stsz.start + 12 + 4 * k)?);
            }
            count = each.len();
            sizes = Sizes::Each(each);
        }
    } else if let Some(stz2) = child(b, start, end, b"stz2") {
        let field = u32::from(*b.get(stz2.start + 7)?);
        let stated = u32_be(b, stz2.start + 8)? as usize;
        let mut each = Vec::new();
        for k in 0..stated {
            let size = match field {
                4 => u32::from((*b.get(stz2.start + 12 + k / 2)? >> (4 * (1 - (k & 1) as u32))) & 0x0F),
                8 => u32::from(*b.get(stz2.start + 12 + k)?),
                _ => u32::from(u16_be(b, stz2.start + 12 + 2 * k)?),
            };
            each.push(size);
        }
        count = each.len();
        sizes = Sizes::Each(each);
    }
    let mut offsets: Vec<u64> = Vec::new();
    if let Some(stco) = child(b, start, end, b"stco") {
        let count = u32_be(b, stco.start + 4)? as usize;
        for k in 0..count {
            offsets.push(u64::from(u32_be(b, stco.start + 8 + 4 * k)?));
        }
    } else if let Some(co64) = child(b, start, end, b"co64") {
        let count = u32_be(b, co64.start + 4)? as usize;
        for k in 0..count {
            offsets.push(u64_be(b, co64.start + 8 + 8 * k)?);
        }
    }
    let mut runs: Vec<(u32, u32)> = Vec::new();
    if let Some(stsc) = child(b, start, end, b"stsc") {
        let count = u32_be(b, stsc.start + 4)? as usize;
        for k in 0..count {
            runs.push((u32_be(b, stsc.start + 8 + 12 * k)?, u32_be(b, stsc.start + 12 + 12 * k)?));
        }
    }
    let mut chunks = Vec::with_capacity(offsets.len());
    let mut sample = 0usize;
    for (k, &offset) in offsets.iter().enumerate() {
        let chunk = k as u32 + 1;
        let per_chunk = runs.iter().rev().find(|(first, _)| *first <= chunk).map_or(0, |(_, n)| *n) as usize;
        let n = per_chunk.min(count - sample);
        if n > 0 {
            chunks.push((offset, n as u32));
            sample += n;
        }
    }
    let durations = match child(b, start, end, b"stts") {
        Some(stts) => table_runs(b, stts, |duration| duration)?,
        None => Vec::new(),
    };
    let sample_time = durations.iter().fold(0u64, |sum, &(count, duration)| sum.saturating_add(u64::from(count) * u64::from(duration)));
    // A composition offset is signed in either version of the box, as ffmpeg
    // reads it.
    let offsets = match child(b, start, end, b"ctts") {
        Some(ctts) => table_runs(b, ctts, |offset| offset as i32)?,
        None => Vec::new(),
    };
    Some(Tables { samples: Samples { sizes, chunks, len: sample }, sample_time, durations, offsets })
}

/// The edit list of the `trak` box whose data is `start..end`, in the
/// movie's timescale for durations and the track's for media times: empty
/// where the track has none, and `None` for a list whose entries run past
/// its box, which cuts the track short as its other tables do.
fn edits(b: &[u8], start: usize, end: usize) -> Option<Vec<Edit>> {
    let Some(elst) = child(b, start, end, b"edts").and_then(|edts| child(b, edts.start, edts.end, b"elst")) else {
        return Some(Vec::new());
    };
    let version = *b.get(elst.start)?;
    let count = u32_be(b, elst.start + 4)? as usize;
    let entry = if version == 1 { 20 } else { 12 };
    if count > elst.end.saturating_sub(elst.start + 8) / entry {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for k in 0..count {
        let at = elst.start + 8 + entry * k;
        let (duration, media, rate) = if version == 1 {
            (u64_be(b, at)?, u64_be(b, at + 8)? as i64, u32_be(b, at + 16)? as i32)
        } else {
            (u64::from(u32_be(b, at)?), i64::from(u32_be(b, at + 4)? as i32), u32_be(b, at + 8)? as i32)
        };
        out.push(Edit { duration, media_time: (media >= 0).then_some(media), rate });
    }
    Some(out)
}

/// The track box whose data is `start..end`.
fn track(b: &[u8], start: usize, end: usize) -> Option<Track> {
    let mut found = Track::default();
    if let Some(tkhd) = child(b, start, end, b"tkhd") {
        let version = *b.get(tkhd.start)?;
        found.id = u32_be(b, tkhd.start + if version == 1 { 20 } else { 12 })?;
        found.width = u32_be(b, tkhd.end.checked_sub(8)?)? >> 16;
        found.height = u32_be(b, tkhd.end.checked_sub(4)?)? >> 16;
    }
    let mdia = child(b, start, end, b"mdia")?;
    if let Some(mdhd) = child(b, mdia.start, mdia.end, b"mdhd") {
        let version = *b.get(mdhd.start)?;
        if version == 1 {
            found.timescale = u32_be(b, mdhd.start + 20)?;
            found.duration = u64_be(b, mdhd.start + 24)?;
        } else {
            found.timescale = u32_be(b, mdhd.start + 12)?;
            found.duration = u64::from(u32_be(b, mdhd.start + 16)?);
        }
    }
    let handler = child(b, mdia.start, mdia.end, b"hdlr").and_then(|h| b.get(h.start + 8..h.start + 12)).map_or([0u8; 4], |h| [h[0], h[1], h[2], h[3]]);
    found.handler = String::from_utf8_lossy(&handler).to_string();
    let minf = child(b, mdia.start, mdia.end, b"minf")?;
    let stbl = child(b, minf.start, minf.end, b"stbl")?;
    if let Some(stsd) = child(b, stbl.start, stbl.end, b"stsd")
        && let Some(description) = description(b, stsd.start, stsd.end, &handler)
    {
        found.description = description;
    }
    let tables = samples(b, stbl.start, stbl.end)?;
    found.samples = tables.samples;
    found.sample_time = tables.sample_time;
    found.durations = tables.durations;
    found.offsets = tables.offsets;
    found.edits = edits(b, start, end)?;
    Some(found)
}

/// The movie as its boxes describe it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Movie {
    /// Where the movie box starts.
    pub at: usize,
    pub timescale: u32,
    pub duration: u64,
    pub tracks: Vec<Track>,
    /// Whether the file holds movie fragments, whose samples the tables do
    /// not list.
    pub fragmented: bool,
}

impl Movie {
    /// The seconds the movie plays for.
    #[must_use]
    pub fn seconds(&self) -> Option<f64> {
        (self.timescale > 0).then(|| self.duration as f64 / f64::from(self.timescale))
    }
}

/// The movie box of `b`, read with every track's tables.
#[must_use]
pub fn movie(b: &[u8]) -> Option<Movie> {
    let moov = child(b, 0, b.len(), b"moov")?;
    let mut found = Movie { at: moov.at, fragmented: boxes(b, 0, b.len()).any(|x| &x.kind == b"moof"), ..Movie::default() };
    if let Some(mvhd) = child(b, moov.start, moov.end, b"mvhd") {
        let version = *b.get(mvhd.start)?;
        if version == 1 {
            found.timescale = u32_be(b, mvhd.start + 20)?;
            found.duration = u64_be(b, mvhd.start + 24)?;
        } else {
            found.timescale = u32_be(b, mvhd.start + 12)?;
            found.duration = u64::from(u32_be(b, mvhd.start + 16)?);
        }
    }
    for trak in boxes(b, moov.start, moov.end).filter(|x| &x.kind == b"trak") {
        if let Some(t) = track(b, trak.start, trak.end) {
            found.tracks.push(t);
        }
    }
    Some(found)
}

/// The fields of the movie: `streams`, `duration`, the first video track's
/// `encoding`, `width`, `height` and `frame_rate`, and the first audio
/// track's `audio_encoding`, `sample_rate` and `channels`; none where the
/// input holds no movie box.
#[must_use]
pub fn fields(b: &[u8]) -> Vec<Field> {
    let Some(found) = movie(b) else { return Vec::new() };
    let mut out = vec![Field::int("streams", found.tracks.len() as u64)];
    if let Some(seconds) = found.seconds() {
        out.push(Field::num("duration", seconds, 3));
    }
    if let Some(video) = found.tracks.iter().find(|t| t.is_video()) {
        out.push(Field::text("encoding", video.description.codec.clone()));
        let (width, height) = (video.description.width.map_or(video.width, u32::from), video.description.height.map_or(video.height, u32::from));
        if width > 0 {
            out.push(Field::int("width", width));
        }
        if height > 0 {
            out.push(Field::int("height", height));
        }
        if let Some(rate) = video.frame_rate() {
            out.push(Field::num("frame_rate", rate, 3));
        }
    } else if let Some(audio) = found.tracks.iter().find(|t| t.is_audio()) {
        out.push(Field::text("encoding", audio.description.codec.clone()));
    }
    if let Some(audio) = found.tracks.iter().find(|t| t.is_audio()) {
        out.push(Field::text("audio_encoding", audio.description.codec.clone()));
        if let Some(rate) = audio.description.sample_rate.filter(|&r| r > 0) {
            out.push(Field::int("sample_rate", rate));
        }
        if let Some(channels) = audio.description.channels.filter(|&c| c > 0) {
            out.push(Field::int("channels", channels));
        }
    }
    out
}

/// The kind of stream a track's handler makes it: `video`, `audio`,
/// `subtitle`, else `data`.
fn kind_of(handler: &str) -> &'static str {
    match handler {
        "vide" => "video",
        "soun" => "audio",
        "text" | "subt" | "sbtl" | "clcp" => "subtitle",
        _ => "data",
    }
}

/// The fields a track's member carries: `encoding`, `kind`, `track`, the
/// picture size and frame rate of a video track, the sample rate, channels
/// and bits of an audio track, with a PCM track's layout written as the
/// samples cut reads it, and `duration`.
fn member_fields(track: &Track) -> Vec<Field> {
    let d = &track.description;
    let mut out = Vec::new();
    match d.pcm {
        Some((bits, big, signed, float)) => {
            out.push(Field::text("encoding", if float { "float" } else { "pcm" }));
            out.push(Field::text("kind", kind_of(&track.handler)));
            out.push(Field::text("byte_order", if big { "big" } else { "little" }));
            if !float {
                out.push(Field::flag("signed", signed));
            }
            out.push(Field::int("bits_per_sample", bits));
        }
        None => {
            out.push(Field::text("encoding", d.codec.clone()));
            out.push(Field::text("kind", kind_of(&track.handler)));
        }
    }
    out.push(Field::int("track", track.id));
    if track.is_video() {
        let (width, height) = (d.width.map_or(track.width, u32::from), d.height.map_or(track.height, u32::from));
        if width > 0 {
            out.push(Field::int("width", width));
        }
        if height > 0 {
            out.push(Field::int("height", height));
        }
        if let Some(rate) = track.frame_rate() {
            out.push(Field::num("frame_rate", rate, 3));
        }
    }
    if track.is_audio() {
        if let Some(rate) = d.sample_rate.filter(|&r| r > 0) {
            out.push(Field::int("sample_rate", rate));
        }
        if let Some(channels) = d.channels.filter(|&c| c > 0) {
            out.push(Field::int("channels", channels));
        }
        if d.pcm.is_none()
            && let Some(bits) = d.sample_size.filter(|&s| s > 0)
        {
            out.push(Field::int("bits_per_sample", bits));
        }
    }
    if let Some(seconds) = track.seconds() {
        out.push(Field::num("duration", seconds, 3));
    }
    out.push(Field::int("samples", track.samples.len() as u64));
    out
}

/// A track's samples as the member's bytes: an Annex B stream for H.264 and
/// HEVC, ADTS frames for AAC, the samples one after another otherwise, with
/// what is wrong where the whole track does not read so: a codec record that
/// does not read leaves the samples as stored, and the member ends before
/// the first sample the input cuts short or that does not convert.
fn member_bytes(b: &[u8], track: &Track) -> (Vec<u8>, Option<String>) {
    let d = &track.description;
    let mut out = Vec::new();
    let mut annex_b = elementary::AnnexBState::default();
    let mut problem = None;
    let (mut h264, mut hevc, mut aac) = (None, None, None);
    match d.codec.as_str() {
        "h264" => match elementary::avcc(&d.config) {
            Some(sets) => h264 = Some(sets),
            None => problem = Some("an H.264 track whose sample entry holds no avcC record; the samples are as stored".to_string()),
        },
        "hevc" => match elementary::hvcc(&d.config) {
            Some(sets) => hevc = Some(sets),
            None => problem = Some("an HEVC track whose sample entry holds no hvcC record; the samples are as stored".to_string()),
        },
        "aac" => match elementary::audio_specific_config(&d.config) {
            Some(config) => aac = Some(config),
            None => problem = Some("an AAC track whose esds holds no AudioSpecificConfig; the samples are as stored".to_string()),
        },
        _ => {}
    }
    for (k, (offset, size)) in track.samples.iter().enumerate() {
        let start = match usize::try_from(offset) {
            Ok(start) => start,
            Err(past_usize) => {
                problem = Some(format!("sample {} at byte {offset}, past the address space ({past_usize}); the member ends before it", k + 1));
                break;
            }
        };
        let Some(sample) = b.get(start..start.saturating_add(size as usize)) else {
            problem = Some(format!("sample {} of {size} bytes at byte {offset}, which the input cuts short; the member ends before it", k + 1));
            break;
        };
        let converted = if let Some(sets) = &h264 {
            elementary::h264_annex_b(sample, sets, &mut annex_b, &mut out)
        } else if let Some(sets) = &hevc {
            elementary::hevc_annex_b(sample, sets, &mut out)
        } else if let Some(config) = &aac {
            elementary::adts(sample, config, &mut out)
        } else {
            out.extend_from_slice(sample);
            Some(())
        };
        if converted.is_none() {
            problem = Some(format!("sample {} does not convert to the stream form, a NAL unit length past its end or a frame no ADTS header fits; the member ends before it", k + 1));
            break;
        }
    }
    (out, problem)
}

/// The tracks of the movie `b` as members, one a track, named by handler:
/// `video`, `audio`, `audio-2`, `subtitle`, else `track-N` by id; each holds
/// its samples as `member_bytes` writes them, with `member_fields`.
///
/// # Errors
///
/// No movie box, or one with no tracks; a track whose samples the input
/// cuts short, or whose codec record does not read, is an error beside its
/// member, as is a file of movie fragments, whose samples the tables do not
/// list.
pub fn members(b: &[u8]) -> Result<Opened, String> {
    let found = movie(b).ok_or("no movie box")?;
    if found.tracks.is_empty() {
        return Err("a movie box with no tracks".to_string());
    }
    let mut members = Vec::new();
    let mut errors = Vec::new();
    if found.fragmented {
        errors.push("movie fragments (moof), whose samples are not read".to_string());
    }
    let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for track in &found.tracks {
        let base = match kind_of(&track.handler) {
            "data" => "track",
            kind => kind,
        };
        let count = counts.entry(base).or_insert(0);
        let path = match (base, *count) {
            ("track", _) => format!("track-{}", track.id),
            (_, 0) => base.to_string(),
            (_, n) => format!("{base}-{}", n + 1),
        };
        *count += 1;
        let (bytes, problem) = member_bytes(b, track);
        if let Some(why) = problem {
            errors.push(format!("{path}: {why}"));
        }
        members.push(Member { path, bytes: bytes.into(), fields: member_fields(track) });
    }
    Ok(Opened { kind: "mp4", members, errors })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = ((data.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out
    }

    fn full(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        boxed(kind, &[&[0, 0, 0, 0][..], data].concat())
    }

    /// A movie of one H.264 video track of two samples and one AAC audio
    /// track of two, the media data after the movie box.
    fn file() -> Vec<u8> {
        let video_samples: Vec<u8> = [&[0u8, 0, 0, 2, 0x65, 0x11][..], &[0, 0, 0, 2, 0x41, 0x22][..]].concat();
        let audio_samples: Vec<u8> = [&[0xDEu8, 0xAD][..], &[0xBEu8, 0xEF, 0x01][..]].concat();
        let avcc = [1u8, 0x64, 0, 0x1F, 0xFF, 0xE1, 0, 3, 0x67, 0xAA, 0xBB, 1, 0, 2, 0x68, 0xCC];
        // The moov is built with the sample offsets left for the second pass.
        let build = |video_at: u32, audio_at: u32| -> Vec<u8> {
            let mut mvhd = vec![0u8; 100];
            mvhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
            mvhd[16..20].copy_from_slice(&2000u32.to_be_bytes());
            let tkhd = |id: u32, width: u32, height: u32| {
                let mut d = vec![0u8; 84];
                d[12..16].copy_from_slice(&id.to_be_bytes());
                d[76..80].copy_from_slice(&(width << 16).to_be_bytes());
                d[80..84].copy_from_slice(&(height << 16).to_be_bytes());
                boxed(b"tkhd", &d)
            };
            let mdhd = |timescale: u32, duration: u32| {
                let mut d = vec![0u8; 24];
                d[12..16].copy_from_slice(&timescale.to_be_bytes());
                d[16..20].copy_from_slice(&duration.to_be_bytes());
                boxed(b"mdhd", &d)
            };
            let hdlr = |handler: &[u8; 4]| {
                let mut d = vec![0u8; 24];
                d[8..12].copy_from_slice(handler);
                boxed(b"hdlr", &d)
            };
            let stbl = |stsd_entry: &[u8], sizes: &[u32], offset: u32, delta: u32| {
                let mut stsd = 1u32.to_be_bytes().to_vec();
                stsd.extend_from_slice(stsd_entry);
                let mut stts = 1u32.to_be_bytes().to_vec();
                stts.extend_from_slice(&(sizes.len() as u32).to_be_bytes());
                stts.extend_from_slice(&delta.to_be_bytes());
                let mut stsc = 1u32.to_be_bytes().to_vec();
                stsc.extend_from_slice(&1u32.to_be_bytes());
                stsc.extend_from_slice(&(sizes.len() as u32).to_be_bytes());
                stsc.extend_from_slice(&1u32.to_be_bytes());
                let mut stsz = 0u32.to_be_bytes().to_vec();
                stsz.extend_from_slice(&(sizes.len() as u32).to_be_bytes());
                for s in sizes {
                    stsz.extend_from_slice(&s.to_be_bytes());
                }
                let mut stco = 1u32.to_be_bytes().to_vec();
                stco.extend_from_slice(&offset.to_be_bytes());
                boxed(b"stbl", &[full(b"stsd", &stsd), full(b"stts", &stts), full(b"stsc", &stsc), full(b"stsz", &stsz), full(b"stco", &stco)].concat())
            };
            // avc1 entry: 86 bytes then the avcC box.
            let mut avc1 = vec![0u8; 78];
            avc1[24..26].copy_from_slice(&320u16.to_be_bytes());
            avc1[26..28].copy_from_slice(&240u16.to_be_bytes());
            avc1.extend(boxed(b"avcC", &avcc));
            let avc1 = boxed(b"avc1", &avc1);
            // mp4a entry, version 0: 28 bytes then the esds with an
            // AudioSpecificConfig of AAC LC, 44.1 kHz, stereo.
            let mut mp4a = vec![0u8; 28];
            mp4a[16..18].copy_from_slice(&2u16.to_be_bytes());
            mp4a[18..20].copy_from_slice(&16u16.to_be_bytes());
            mp4a[24..28].copy_from_slice(&(44_100u32 << 16).to_be_bytes());
            let esds_body: Vec<u8> = vec![3, 0x19, 0, 1, 0, 4, 0x11, 0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 2, 0x12, 0x10, 6, 1, 2];
            mp4a.extend(full(b"esds", &esds_body));
            let mp4a = boxed(b"mp4a", &mp4a);
            let video_trak = boxed(b"trak", &[tkhd(1, 320, 240), boxed(b"mdia", &[mdhd(25, 50), hdlr(b"vide"), boxed(b"minf", &stbl(&avc1, &[6, 6], video_at, 25))].concat())].concat());
            let audio_trak = boxed(b"trak", &[tkhd(2, 0, 0), boxed(b"mdia", &[mdhd(44_100, 2048), hdlr(b"soun"), boxed(b"minf", &stbl(&mp4a, &[2, 3], audio_at, 1024))].concat())].concat());
            boxed(b"moov", &[boxed(b"mvhd", &mvhd), video_trak, audio_trak].concat())
        };
        let ftyp = boxed(b"ftyp", b"isom\0\0\x02\0isommp41");
        let moov_len = build(0, 0).len();
        let mdat_at = ftyp.len() + moov_len;
        let video_at = (mdat_at + 8) as u32;
        let audio_at = video_at + video_samples.len() as u32;
        let mut out = ftyp;
        out.extend(build(video_at, audio_at));
        out.extend(boxed(b"mdat", &[video_samples, audio_samples].concat()));
        out
    }

    #[test]
    fn the_movie_box_gives_the_tracks_their_tables_and_the_fields() {
        let data = file();
        assert!(is_isobmff(&data) && !is_isobmff(b"RIFF....WAVE"));
        let found = movie(&data).expect("a movie");
        assert_eq!((found.at, found.timescale, found.duration, found.tracks.len(), found.fragmented), (24, 1000, 2000, 2, false));
        let video = &found.tracks[0];
        assert_eq!((video.id, video.handler.as_str(), video.timescale, video.duration, video.width, video.height), (1, "vide", 25, 50, 320, 240));
        assert_eq!((video.description.codec.as_str(), video.description.width, video.description.height), ("h264", Some(320), Some(240)));
        assert_eq!(video.samples.iter().map(|s| s.1).collect::<Vec<_>>(), [6, 6]);
        assert_eq!(video.frame_rate(), Some(1.0));
        let audio = &found.tracks[1];
        assert_eq!((audio.description.codec.as_str(), audio.description.channels, audio.description.sample_rate, audio.description.config.as_slice()), ("aac", Some(2), Some(44_100), &[0x12u8, 0x10][..]));
        let shown: Vec<String> = fields(&data).iter().map(Field::shown).collect();
        assert_eq!(shown, ["streams=2", "duration=2", "encoding=h264", "width=320", "height=240", "frame_rate=1", "audio_encoding=aac", "sample_rate=44100", "channels=2"]);
    }

    #[test]
    fn the_walk_gives_annex_b_video_and_adts_audio() {
        let data = file();
        let opened = members(&data).expect("opens");
        assert!(opened.errors.is_empty(), "{:?}", opened.errors);
        assert_eq!(opened.members.iter().map(|m| m.path.as_str()).collect::<Vec<_>>(), ["video", "audio"]);
        assert_eq!(opened.members[0].bytes, [0, 0, 0, 1, 0x67, 0xAA, 0xBB, 0, 0, 0, 1, 0x68, 0xCC, 0, 0, 1, 0x65, 0x11, 0, 0, 0, 1, 0x41, 0x22]);
        assert_eq!(opened.members[1].bytes, [0xFF, 0xF1, 0x50, 0x80, 0x01, 0x3F, 0xFC, 0xDE, 0xAD, 0xFF, 0xF1, 0x50, 0x80, 0x01, 0x5F, 0xFC, 0xBE, 0xEF, 0x01]);
        let shown: Vec<String> = opened.members[0].fields.iter().map(Field::shown).collect();
        assert_eq!(shown, ["encoding=h264", "kind=video", "track=1", "width=320", "height=240", "frame_rate=1", "duration=2", "samples=2"]);
        let shown: Vec<String> = opened.members[1].fields.iter().map(Field::shown).collect();
        assert_eq!(shown, ["encoding=aac", "kind=audio", "track=2", "sample_rate=44100", "channels=2", "bits_per_sample=16", "duration=0.046", "samples=2"]);
        // A file cut short inside the media data names the sample, and the
        // member ends before it.
        let cut = members(&data[..data.len() - 2]).expect("opens");
        assert_eq!(cut.members.len(), 2);
        assert_eq!(cut.members[1].bytes, [0xFF, 0xF1, 0x50, 0x80, 0x01, 0x3F, 0xFC, 0xDE, 0xAD]);
        assert!(cut.errors[0].starts_with("audio: sample 2 of 3 bytes at byte"), "{:?}", cut.errors);
        assert_eq!(members(b"\0\0\0\x08free").expect_err("no movie"), "no movie box");
        let empty = [&boxed(b"ftyp", b"qt  \0\0\0\0qt  ")[..], &boxed(b"moov", &boxed(b"mvhd", &[0u8; 100]))[..]].concat();
        assert_eq!(members(&empty).expect_err("no tracks"), "a movie box with no tracks");
        // A file holding no movie box has no streams and opens as no
        // container: a JSON text whose first key is `uuid`, a box type at 4,
        // and a HEIF still image; one with a movie box walks and says what
        // it lacks.
        let json = br#"[ {"uuid": "Move_Clock@rmy.pobox.com"} ]"#;
        assert!(is_isobmff(json) && crate::archive::open(json).is_none());
        let still = [&boxed(b"ftyp", b"heic\0\0\0\0mif1heic")[..], &boxed(b"meta", &[0u8; 12])[..]].concat();
        assert!(is_isobmff(&still) && crate::archive::open(&still).is_none());
        assert_eq!(crate::archive::open(&empty).map(|opened| opened.map(|o| o.members.len())), Some(Err("a movie box with no tracks".to_string())));
    }

    #[test]
    fn descriptors_and_codes_read() {
        assert_eq!(esds(&[0, 0, 0, 0, 3, 0x19, 0, 1, 0, 4, 0x11, 0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 2, 0x12, 0x10, 6, 1, 2]), Some((0x40, vec![0x12, 0x10])));
        assert_eq!(esds(&[0, 0, 0, 0, 3, 0x80, 0x80, 0x80, 0x19, 0, 1, 0, 4, 0x80, 0x80, 0x80, 0x11, 0x6B, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 0x80, 0x80, 0x80, 0]), Some((0x6B, vec![])), "sizes in four bytes");
        assert_eq!(video_codec("hev1"), "hevc");
        assert_eq!(audio_codec("sowt", 16), ("pcm_s16le", Some((16, false, true, false))));
        assert_eq!(audio_codec("raw ", 8), ("pcm_u8", Some((8, false, false, false))));
        assert_eq!(audio_codec("zzzz", 16), ("", None));
    }

    /// A sample size table that gives one size for every sample is kept as
    /// that size and the count: a file of a few hundred bytes stating
    /// 4,294,967,295 samples of a byte, all in one chunk, lists them without
    /// a copy a sample, and its member ends at the first sample the input
    /// cuts short.
    #[test]
    fn one_size_for_every_sample_is_kept_once() {
        let build = |chunk_at: u32| -> Vec<u8> {
            let mut tkhd = vec![0u8; 84];
            tkhd[12..16].copy_from_slice(&1u32.to_be_bytes());
            let mut hdlr = vec![0u8; 24];
            hdlr[8..12].copy_from_slice(b"vide");
            let stsc = full(b"stsc", &[1u32, 1, u32::MAX, 1].map(u32::to_be_bytes).concat());
            let stsz = full(b"stsz", &[1u32, u32::MAX].map(u32::to_be_bytes).concat());
            let stco = full(b"stco", &[1u32, chunk_at].map(u32::to_be_bytes).concat());
            let stbl = boxed(b"stbl", &[stsc, stsz, stco].concat());
            let mdia = boxed(b"mdia", &[boxed(b"hdlr", &hdlr), boxed(b"minf", &stbl)].concat());
            boxed(b"moov", &boxed(b"trak", &[boxed(b"tkhd", &tkhd), mdia].concat()))
        };
        let chunk_at = build(0).len() as u32 + 8;
        let data = [build(chunk_at), boxed(b"mdat", b"abcd")].concat();
        let found = movie(&data).expect("a movie");
        let samples = &found.tracks[0].samples;
        assert_eq!(samples.len(), 4_294_967_295);
        let first: Vec<(u64, u32)> = samples.iter().take(3).map(|s| (s.0, s.1)).collect();
        let at = u64::from(chunk_at);
        assert_eq!(first, [(at, 1), (at + 1, 1), (at + 2, 1)]);
        let opened = members(&data).expect("opens");
        assert_eq!(opened.members[0].bytes, b"abcd");
        assert_eq!(opened.errors, [format!("video: sample 5 of 1 bytes at byte {}, which the input cuts short; the member ends before it", at + 4)]);
        assert!(opened.members[0].fields.iter().any(|f| f.shown() == "samples=4294967295"), "{:?}", opened.members[0].fields);
    }
}

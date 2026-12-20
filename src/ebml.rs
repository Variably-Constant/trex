//! EBML, and Matroska and WebM on it, as RFC 8794 and the Matroska
//! specification lay them out: elements of a variable-length id, a
//! variable-length size and data, the EBML header first with its DocType,
//! then the Segment holding the Info, the Tracks and the Clusters. The
//! header's DocType names the file, and the Segment's Info and Tracks give
//! the duration, the codecs and the picture and sound shapes, read as far as
//! the first Cluster. The walk reads on through the Clusters, undoing the
//! lacing of each block, and hands each track over as one member: an H.264
//! or HEVC track as an Annex B byte stream with its parameter sets written
//! in, an AAC track as ADTS frames, and any other as its frames one after
//! another.

use crate::archive::{Member, Opened};
use crate::detect::Field;
use crate::elementary;

pub const EBML: u32 = 0x1A45_DFA3;
pub const SEGMENT: u32 = 0x1853_8067;
const EBML_VERSION: u32 = 0x4286;
const EBML_READ_VERSION: u32 = 0x42F7;
const DOC_TYPE: u32 = 0x4282;
const DOC_TYPE_VERSION: u32 = 0x4287;
const DOC_TYPE_READ_VERSION: u32 = 0x4285;
const INFO: u32 = 0x1549_A966;
const TIMECODE_SCALE: u32 = 0x2A_D7B1;
const DURATION: u32 = 0x4489;
const TITLE: u32 = 0x7BA9;
const MUXING_APP: u32 = 0x4D80;
const WRITING_APP: u32 = 0x5741;
const TRACKS: u32 = 0x1654_AE6B;
const TRACK_ENTRY: u32 = 0xAE;
const TRACK_NUMBER: u32 = 0xD7;
const TRACK_TYPE: u32 = 0x83;
const CODEC_ID: u32 = 0x86;
const CODEC_PRIVATE: u32 = 0x63A2;
const CODEC_DELAY: u32 = 0x56AA;
const DEFAULT_DURATION: u32 = 0x23_E383;
const LANGUAGE: u32 = 0x22_B59C;
const NAME: u32 = 0x536E;
const VIDEO: u32 = 0xE0;
const PIXEL_WIDTH: u32 = 0xB0;
const PIXEL_HEIGHT: u32 = 0xBA;
const AUDIO: u32 = 0xE1;
const SAMPLING_FREQUENCY: u32 = 0xB5;
const CHANNELS: u32 = 0x9F;
const BIT_DEPTH: u32 = 0x6264;
const CLUSTER: u32 = 0x1F43_B675;
const SIMPLE_BLOCK: u32 = 0xA3;
const BLOCK_GROUP: u32 = 0xA0;
const BLOCK: u32 = 0xA1;
const CLUSTER_TIMESTAMP: u32 = 0xE7;
const BLOCK_DURATION: u32 = 0x9B;
const SEEK_HEAD: u32 = 0x114D_9B74;
const CUES: u32 = 0x1C53_BB6B;
const TAGS: u32 = 0x1254_C367;
const ATTACHMENTS: u32 = 0x1941_A469;
const CHAPTERS: u32 = 0x1043_A770;

/// The ids an element of unknown size ends at: the Segment's own children.
const TOP_LEVEL: [u32; 8] = [CLUSTER, SEEK_HEAD, INFO, TRACKS, CUES, TAGS, ATTACHMENTS, CHAPTERS];

/// Whether `b` opens with the EBML header element's id.
#[must_use]
pub fn is_ebml(b: &[u8]) -> bool {
    b.starts_with(&EBML.to_be_bytes())
}

/// The element id at `at`, its marker bit kept, and its length in bytes:
/// one to four.
fn read_id(b: &[u8], at: usize) -> Option<(u32, usize)> {
    let first = *b.get(at)?;
    let len = first.leading_zeros() as usize + 1;
    if len > 4 {
        return None;
    }
    let bytes = b.get(at..at + len)?;
    Some((bytes.iter().fold(0u32, |n, &x| (n << 8) | u32::from(x)), len))
}

/// The element size at `at`, `None` for an unknown size, and its length in
/// bytes: one to eight.
fn read_size(b: &[u8], at: usize) -> Option<(Option<u64>, usize)> {
    let first = *b.get(at)?;
    let len = first.leading_zeros() as usize + 1;
    if len > 8 {
        return None;
    }
    let bytes = b.get(at..at + len)?;
    let mask = if len == 8 { 0 } else { 0xFFu8 >> len };
    let value = bytes.iter().enumerate().fold(0u64, |n, (i, &x)| (n << 8) | u64::from(if i == 0 { x & mask } else { x }));
    let unknown = (1u64 << (7 * len)) - 1;
    Some((if value == unknown { None } else { Some(value) }, len))
}

/// One element: its id, where its data starts, and where it ends within the
/// input, `None` for an unknown size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Element {
    pub id: u32,
    pub start: usize,
    pub end: Option<usize>,
}

impl Element {
    /// The element's data, as far as the input holds it.
    fn data<'a>(&self, b: &'a [u8]) -> &'a [u8] {
        let end = self.end.unwrap_or(b.len()).min(b.len());
        &b[self.start.min(end)..end]
    }
}

/// The element at `at`.
fn element(b: &[u8], at: usize) -> Option<Element> {
    let (id, id_len) = read_id(b, at)?;
    let (size, size_len) = read_size(b, at + id_len)?;
    let start = at + id_len + size_len;
    let end = match size {
        Some(n) => {
            let n = match usize::try_from(n) {
                Ok(n) => n,
                Err(_past_usize) => return None,
            };
            Some(start.checked_add(n)?)
        }
        None => None,
    };
    Some(Element { id, start, end })
}

/// The children of the element whose data is `start..end`, in order, ending
/// at the first that does not read; a child of unknown size is the last.
fn children(b: &[u8], start: usize, end: usize) -> impl Iterator<Item = Element> + '_ {
    let mut at = start;
    std::iter::from_fn(move || {
        if at >= end.min(b.len()) {
            return None;
        }
        let found = element(b, at)?;
        at = found.end.unwrap_or(end);
        Some(found)
    })
}

fn uint(b: &[u8], e: &Element) -> Option<u64> {
    let data = e.data(b);
    (1..=8).contains(&data.len()).then(|| data.iter().fold(0u64, |n, &x| (n << 8) | u64::from(x)))
}

fn float(b: &[u8], e: &Element) -> Option<f64> {
    let data = e.data(b);
    match data.len() {
        4 => Some(f64::from(f32::from_be_bytes([data[0], data[1], data[2], data[3]]))),
        8 => Some(f64::from_be_bytes(data.try_into().expect("eight bytes"))),
        _ => None,
    }
}

fn string(b: &[u8], e: &Element) -> String {
    String::from_utf8_lossy(e.data(b)).trim_end_matches('\0').to_string()
}

/// The EBML header as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub doc_type: String,
    pub version: u64,
    pub read_version: u64,
    pub doc_type_version: u64,
    pub doc_type_read_version: u64,
    /// Where the DocType element starts.
    pub doc_type_at: usize,
    /// Where the header element ends.
    pub end: usize,
}

/// The EBML header `b` opens with. Where a child of the header does not
/// read, as in a file whose header is damaged, the DocType is taken from the
/// first DocType element the header's bytes hold.
#[must_use]
pub fn header(b: &[u8]) -> Option<Header> {
    if !is_ebml(b) {
        return None;
    }
    let head = element(b, 0)?;
    let end = head.end?;
    let mut found = Header { doc_type: String::new(), version: 1, read_version: 1, doc_type_version: 1, doc_type_read_version: 1, doc_type_at: head.start, end };
    let mut read = head.start;
    for child in children(b, head.start, end) {
        match child.id {
            EBML_VERSION => found.version = uint(b, &child)?,
            EBML_READ_VERSION => found.read_version = uint(b, &child)?,
            DOC_TYPE => {
                found.doc_type = string(b, &child);
                found.doc_type_at = read;
            }
            DOC_TYPE_VERSION => found.doc_type_version = uint(b, &child)?,
            DOC_TYPE_READ_VERSION => found.doc_type_read_version = uint(b, &child)?,
            _ => {}
        }
        read = child.end.unwrap_or(end);
    }
    if found.doc_type.is_empty() && read < end {
        let body = &b[head.start..end.min(b.len())];
        let at = body.windows(2).position(|w| *w == DOC_TYPE.to_be_bytes()[2..])?;
        let doc = element(b, head.start + at)?;
        if doc.id == DOC_TYPE {
            found.doc_type = string(b, &doc);
            found.doc_type_at = head.start + at;
        }
    }
    (!found.doc_type.is_empty()).then_some(found)
}

/// One track of the Segment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub number: u64,
    /// 1 video, 2 audio, 17 subtitle, and the rest as the specification
    /// numbers them.
    pub kind: u64,
    pub codec_id: String,
    /// The codec's private data: an `avcC` or `hvcC` record, an
    /// AudioSpecificConfig, or the codec's own headers.
    pub codec_private: Vec<u8>,
    pub name: String,
    pub language: String,
    /// Nanoseconds a frame, where given.
    pub default_duration: Option<u64>,
    /// The delay the codec builds in, in nanoseconds, where given: every
    /// block time of the track is read that much earlier.
    pub codec_delay: Option<u64>,
    pub width: Option<u64>,
    pub height: Option<u64>,
    pub sampling: Option<f64>,
    pub channels: Option<u64>,
    pub bit_depth: Option<u64>,
}

impl Track {
    #[must_use]
    pub fn is_video(&self) -> bool {
        self.kind == 1
    }

    #[must_use]
    pub fn is_audio(&self) -> bool {
        self.kind == 2
    }

    /// Frames a second, from the default duration.
    #[must_use]
    pub fn frame_rate(&self) -> Option<f64> {
        self.default_duration.filter(|&d| d > 0).map(|d| 1e9 / d as f64)
    }
}

/// The Segment's Info element.
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    /// Nanoseconds a timecode tick; a million by default.
    pub timecode_scale: u64,
    /// In ticks, where given.
    pub duration: Option<f64>,
    pub title: String,
    pub muxing_app: String,
    pub writing_app: String,
}

impl Info {
    /// The duration in seconds.
    #[must_use]
    pub fn seconds(&self) -> Option<f64> {
        self.duration.map(|d| d * self.timecode_scale as f64 / 1e9)
    }
}

/// The Segment as read to its first Cluster.
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub start: usize,
    /// Where the Segment ends, `None` where its size is unknown.
    pub end: Option<usize>,
    pub info: Option<Info>,
    pub tracks: Vec<Track>,
    /// Whether a Cluster was reached.
    pub clusters: bool,
}

fn read_track(b: &[u8], entry: &Element) -> Track {
    let mut track = Track::default();
    let end = entry.end.unwrap_or(b.len());
    for child in children(b, entry.start, end) {
        match child.id {
            TRACK_NUMBER => track.number = uint(b, &child).unwrap_or(0),
            TRACK_TYPE => track.kind = uint(b, &child).unwrap_or(0),
            CODEC_ID => track.codec_id = string(b, &child),
            CODEC_PRIVATE => track.codec_private = child.data(b).to_vec(),
            NAME => track.name = string(b, &child),
            LANGUAGE => track.language = string(b, &child),
            DEFAULT_DURATION => track.default_duration = uint(b, &child),
            CODEC_DELAY => track.codec_delay = uint(b, &child),
            VIDEO => {
                for v in children(b, child.start, child.end.unwrap_or(end)) {
                    match v.id {
                        PIXEL_WIDTH => track.width = uint(b, &v),
                        PIXEL_HEIGHT => track.height = uint(b, &v),
                        _ => {}
                    }
                }
            }
            AUDIO => {
                for a in children(b, child.start, child.end.unwrap_or(end)) {
                    match a.id {
                        SAMPLING_FREQUENCY => track.sampling = float(b, &a),
                        CHANNELS => track.channels = uint(b, &a),
                        BIT_DEPTH => track.bit_depth = uint(b, &a),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    track
}

fn read_info(b: &[u8], info: &Element) -> Info {
    let mut found = Info { timecode_scale: 1_000_000, duration: None, title: String::new(), muxing_app: String::new(), writing_app: String::new() };
    for child in children(b, info.start, info.end.unwrap_or(b.len())) {
        match child.id {
            TIMECODE_SCALE => found.timecode_scale = uint(b, &child).unwrap_or(1_000_000),
            DURATION => found.duration = float(b, &child),
            TITLE => found.title = string(b, &child),
            MUXING_APP => found.muxing_app = string(b, &child),
            WRITING_APP => found.writing_app = string(b, &child),
            _ => {}
        }
    }
    found
}

/// The Segment after the header at `header_end`, read to its first Cluster.
#[must_use]
pub fn segment(b: &[u8], header_end: usize) -> Option<Segment> {
    let seg = element(b, header_end)?;
    if seg.id != SEGMENT {
        return None;
    }
    let mut found = Segment { start: seg.start, end: seg.end, info: None, tracks: Vec::new(), clusters: false };
    let end = seg.end.unwrap_or(b.len());
    for child in children(b, seg.start, end) {
        match child.id {
            INFO => found.info = Some(read_info(b, &child)),
            TRACKS => {
                for entry in children(b, child.start, child.end.unwrap_or(end)) {
                    if entry.id == TRACK_ENTRY {
                        found.tracks.push(read_track(b, &entry));
                    }
                }
            }
            CLUSTER => {
                found.clusters = true;
                break;
            }
            _ => {}
        }
        if child.end.is_none() {
            break;
        }
    }
    Some(found)
}

/// The frames of the block whose data is `data`: the track number, then the
/// frames, the lacing undone.
fn block_frames(data: &[u8]) -> Result<(u64, Vec<&[u8]>), String> {
    let (track, len) = read_size(data, 0).ok_or("a block whose track number does not read")?;
    let track = track.ok_or("a block whose track number is the unknown size")?;
    let flags = *data.get(len + 2).ok_or("a block cut short before its flags")?;
    let body = &data[len + 3..];
    let lacing = (flags >> 1) & 3;
    if lacing == 0 {
        return Ok((track, vec![body]));
    }
    let count = usize::from(*body.first().ok_or("a laced block with no frame count")?) + 1;
    let mut at = 1;
    let mut sizes: Vec<usize> = Vec::with_capacity(count);
    match lacing {
        1 => {
            for _ in 0..count - 1 {
                let mut size = 0usize;
                loop {
                    let byte = *body.get(at).ok_or("a Xiph lacing cut short")?;
                    at += 1;
                    size += usize::from(byte);
                    if byte != 255 {
                        break;
                    }
                }
                sizes.push(size);
            }
        }
        3 => {
            let (first, first_len) = read_size(body, at).ok_or("an EBML lacing whose first size does not read")?;
            let first = first.ok_or("an EBML lacing with an unknown size")?;
            let mut size = match usize::try_from(first) {
                Ok(n) => n,
                Err(past_usize) => return Err(format!("an EBML lacing size past what fits: {past_usize}")),
            };
            at += first_len;
            sizes.push(size);
            for _ in 1..count - 1 {
                let (raw, raw_len) = read_size(body, at).ok_or("an EBML lacing whose size does not read")?;
                let raw = raw.ok_or("an EBML lacing with an unknown size")?;
                // A signed difference: the raw value less half its range.
                let bias = (1i64 << (7 * raw_len - 1)) - 1;
                let next = match i64::try_from(size) {
                    Ok(n) => n + raw as i64 - bias,
                    Err(past_i64) => return Err(format!("an EBML lacing size past what fits: {past_i64}")),
                };
                size = match usize::try_from(next) {
                    Ok(n) => n,
                    Err(negative) => return Err(format!("an EBML lacing that gives a negative size: {negative}")),
                };
                at += raw_len;
                sizes.push(size);
            }
        }
        _ => {
            let total = body.len() - at;
            if !total.is_multiple_of(count) {
                return Err(format!("a fixed lacing of {total} bytes over {count} frames, which does not divide"));
            }
            sizes.extend(std::iter::repeat_n(total / count, count - 1));
        }
    }
    let mut frames = Vec::with_capacity(count);
    for size in sizes {
        let frame = body.get(at..at + size).ok_or("a lacing whose sizes run past the block")?;
        frames.push(frame);
        at += size;
    }
    frames.push(&body[at..]);
    Ok((track, frames))
}

/// The blocks of the Cluster whose data starts at `start`, each one's track
/// and frames appended to `frames`; where the Cluster ends, which for one of
/// unknown size is the next top-level element or the input's end.
fn cluster(b: &[u8], start: usize, end: Option<usize>, frames: &mut Vec<(u64, Vec<u8>)>, errors: &mut Vec<String>) -> usize {
    let limit = end.unwrap_or(b.len()).min(b.len());
    let mut at = start;
    while at < limit {
        let Some(child) = element(b, at) else { break };
        if end.is_none() && TOP_LEVEL.contains(&child.id) {
            return at;
        }
        if child.end.is_some_and(|e| e > b.len()) {
            errors.push(format!("an element at byte {at} that the input cuts short; the walk ends there"));
            return limit;
        }
        let block = match child.id {
            SIMPLE_BLOCK => Some(child),
            BLOCK_GROUP => children(b, child.start, child.end.unwrap_or(limit)).find(|e| e.id == BLOCK),
            _ => None,
        };
        if let Some(block) = block {
            match block_frames(block.data(b)) {
                Ok((track, found)) => {
                    for frame in found {
                        frames.push((track, frame.to_vec()));
                    }
                }
                Err(why) => errors.push(format!("a block at byte {}: {why}", block.start)),
            }
        }
        at = child.end.unwrap_or(limit);
    }
    limit
}

/// The kind of stream a track's type makes it: `video`, `audio`, `subtitle`,
/// else `data`.
fn kind_of(track: &Track) -> &'static str {
    match track.kind {
        1 => "video",
        2 => "audio",
        17 => "subtitle",
        _ => "data",
    }
}

/// The name a member takes from its track's kind, the second of a kind
/// numbered: `video`, `audio`, `audio-2`, `subtitle`, or `track-N` by number
/// for any other kind.
fn member_name(track: &Track, count_of_kind: usize) -> String {
    let base = match kind_of(track) {
        "data" => return format!("track-{}", track.number),
        kind => kind,
    };
    if count_of_kind == 0 { base.to_string() } else { format!("{base}-{}", count_of_kind + 1) }
}

/// The fields a track's member carries: `encoding`, `kind`, `track`, the
/// picture size and frame rate of a video track, the sample rate, channels
/// and bit depth of an audio track, with a PCM track's layout written as the
/// samples cut reads it.
fn member_fields(track: &Track) -> Vec<Field> {
    let codec = codec_name(&track.codec_id);
    let mut out = Vec::new();
    match codec.as_str() {
        "pcm_s16le" | "pcm_s16be" | "pcm_f32le" => {
            out.push(Field::text("encoding", if codec == "pcm_f32le" { "float" } else { "pcm" }));
            out.push(Field::text("kind", kind_of(track)));
            out.push(Field::text("byte_order", if codec == "pcm_s16be" { "big" } else { "little" }));
            if codec != "pcm_f32le" {
                out.push(Field::flag("signed", true));
            }
        }
        _ => {
            out.push(Field::text("encoding", codec));
            out.push(Field::text("kind", kind_of(track)));
        }
    }
    out.push(Field::int("track", track.number));
    if track.is_video() {
        if let Some(width) = track.width {
            out.push(Field::int("width", width));
        }
        if let Some(height) = track.height {
            out.push(Field::int("height", height));
        }
        if let Some(rate) = track.frame_rate() {
            out.push(Field::num("frame_rate", rate, 3));
        }
    }
    if track.is_audio() {
        if let Some(rate) = track.sampling {
            out.push(Field::int("sample_rate", rate.round().max(0.0) as u64));
        }
        if let Some(channels) = track.channels {
            out.push(Field::int("channels", channels));
        }
        if let Some(bits) = track.bit_depth {
            out.push(Field::int("bits_per_sample", bits));
        }
    }
    if !track.language.is_empty() {
        out.push(Field::text("language", track.language.clone()));
    }
    out
}

/// A track's frames as the member's bytes: an Annex B stream for H.264 and
/// HEVC, ADTS frames for AAC, the frames one after another otherwise, with
/// what is wrong where the whole track does not read so: codec private data
/// that does not read leaves the frames as stored, and the member ends
/// before the first frame that does not convert.
fn member_bytes(track: &Track, frames: &[&[u8]]) -> (Vec<u8>, Option<String>) {
    let codec = codec_name(&track.codec_id);
    let mut out = Vec::new();
    let mut problem = None;
    let (mut h264, mut hevc, mut aac) = (None, None, None);
    match codec.as_str() {
        "h264" => match elementary::avcc(&track.codec_private) {
            Some(sets) => h264 = Some(sets),
            None => problem = Some("an H.264 track whose codec private data is no avcC record; the frames are as stored".to_string()),
        },
        "hevc" => match elementary::hvcc(&track.codec_private) {
            Some(sets) => hevc = Some(sets),
            None => problem = Some("an HEVC track whose codec private data is no hvcC record; the frames are as stored".to_string()),
        },
        "aac" => match elementary::audio_specific_config(&track.codec_private) {
            Some(config) => aac = Some(config),
            None => problem = Some("an AAC track whose codec private data is no AudioSpecificConfig; the frames are as stored".to_string()),
        },
        _ => {}
    }
    let mut state = elementary::AnnexBState::default();
    for (k, frame) in frames.iter().enumerate() {
        let converted = if let Some(sets) = &h264 {
            elementary::h264_annex_b(frame, sets, &mut state, &mut out)
        } else if let Some(sets) = &hevc {
            elementary::hevc_annex_b(frame, sets, &mut out)
        } else if let Some(config) = &aac {
            elementary::adts(frame, config, &mut out)
        } else {
            out.extend_from_slice(frame);
            Some(())
        };
        if converted.is_none() {
            problem = Some(format!("frame {} does not convert to the stream form, a NAL unit length past its end or a frame no ADTS header fits; the member ends before it", k + 1));
            break;
        }
    }
    (out, problem)
}

/// The tracks of the Matroska or WebM file `b` as members, one a track,
/// named by kind: `video`, `audio`, `audio-2`, `subtitle`; the frames of
/// every Cluster's blocks, the lacing undone, as `member_bytes` writes
/// them, with `member_fields` from the track entry.
///
/// # Errors
///
/// No EBML header, no Segment, or a Segment that lists no track; a block, a
/// frame or a codec record that does not read is an error beside the
/// members.
pub fn members(b: &[u8]) -> Result<Opened, String> {
    let head = header(b).ok_or("no EBML header with a DocType")?;
    let seg = element(b, head.end).filter(|e| e.id == SEGMENT).ok_or("no Segment after the EBML header")?;
    let kind: &'static str = if head.doc_type == "webm" { "webm" } else { "mkv" };
    let end = seg.end.unwrap_or(b.len()).min(b.len());
    let mut tracks: Vec<Track> = Vec::new();
    let mut frames: Vec<(u64, Vec<u8>)> = Vec::new();
    let mut errors = Vec::new();
    let mut at = seg.start;
    while at < end {
        let Some(child) = element(b, at) else {
            errors.push(format!("an element at byte {at} that does not read; the walk ends there"));
            break;
        };
        match child.id {
            TRACKS => {
                for entry in children(b, child.start, child.end.unwrap_or(end)) {
                    if entry.id == TRACK_ENTRY {
                        tracks.push(read_track(b, &entry));
                    }
                }
            }
            CLUSTER => {
                at = cluster(b, child.start, child.end, &mut frames, &mut errors);
                continue;
            }
            _ => {}
        }
        at = child.end.unwrap_or(end);
    }
    if tracks.is_empty() {
        return Err("a Segment that lists no track".to_string());
    }
    let mut members = Vec::new();
    let mut counts: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
    for track in &tracks {
        let own: Vec<&[u8]> = frames.iter().filter(|(number, _)| *number == track.number).map(|(_, f)| f.as_slice()).collect();
        let count = counts.entry(track.kind).or_insert(0);
        let path = member_name(track, *count);
        *count += 1;
        let (bytes, problem) = member_bytes(track, &own);
        if let Some(why) = problem {
            errors.push(format!("{path}: {why}"));
        }
        members.push(Member { path, bytes: bytes.into(), fields: member_fields(track) });
    }
    let known: Vec<u64> = tracks.iter().map(|t| t.number).collect();
    let mut strays: Vec<u64> = frames.iter().map(|(n, _)| *n).filter(|n| !known.contains(n)).collect();
    strays.sort_unstable();
    strays.dedup();
    for number in strays {
        errors.push(format!("blocks of track {number}, which the Tracks element does not list"));
    }
    Ok(Opened { kind, members, errors })
}

/// One frame's time as a Matroska or WebM file gives it: its track, when it
/// is presented, in the Segment's timestamp ticks (its Cluster's timestamp
/// and its block's own offset), how long its block lasts where the block
/// says, and its place among the frames its block laces. A laced frame after
/// the first carries its block's time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameTime {
    pub track: u64,
    pub at: i64,
    pub duration: Option<u64>,
    pub lace: u32,
}

/// The offset of the block whose data is `data` from its Cluster's
/// timestamp, in ticks.
fn block_offset(data: &[u8]) -> Option<i16> {
    let (_track, len) = read_size(data, 0)?;
    let raw = data.get(len..len + 2)?;
    Some(i16::from_be_bytes([raw[0], raw[1]]))
}

/// The frames of the Cluster whose data starts at `start`, each with its
/// time, appended to `frames`; where the Cluster ends, as [`cluster`] finds
/// it. A block that does not read, that comes before its Cluster's
/// timestamp, or whose time passes 64 bits of ticks, is named in `errors`
/// and left out.
fn cluster_times(b: &[u8], start: usize, end: Option<usize>, frames: &mut Vec<FrameTime>, errors: &mut Vec<String>) -> usize {
    let limit = end.unwrap_or(b.len()).min(b.len());
    let mut base: Option<u64> = None;
    let mut at = start;
    while at < limit {
        let Some(child) = element(b, at) else { break };
        if end.is_none() && TOP_LEVEL.contains(&child.id) {
            return at;
        }
        if child.end.is_some_and(|e| e > b.len()) {
            errors.push(format!("an element at byte {at} that the input cuts short; the walk ends there"));
            return limit;
        }
        let child_end = child.end.unwrap_or(limit);
        let (block, duration) = match child.id {
            CLUSTER_TIMESTAMP => {
                match uint(b, &child) {
                    Some(timestamp) => base = Some(timestamp),
                    None => errors.push(format!("a Cluster timestamp at byte {at} that does not read")),
                }
                (None, None)
            }
            SIMPLE_BLOCK => (Some(child), None),
            BLOCK_GROUP => {
                let (mut block, mut duration) = (None, None);
                for e in children(b, child.start, child_end) {
                    match e.id {
                        BLOCK => block = Some(e),
                        BLOCK_DURATION => match uint(b, &e) {
                            Some(ticks) => duration = Some(ticks),
                            None => errors.push(format!("a BlockDuration at byte {} that does not read", e.start)),
                        },
                        _ => {}
                    }
                }
                (block, duration)
            }
            _ => (None, None),
        };
        if let Some(block) = block {
            match (base, block_offset(block.data(b)), block_frames(block.data(b))) {
                (Some(base), Some(offset), Ok((track, laced))) => match i64::try_from(base) {
                    Ok(base) => match base.checked_add(i64::from(offset)) {
                        Some(time) => {
                            for lace in 0..laced.len() {
                                frames.push(FrameTime { track, at: time, duration, lace: lace as u32 });
                            }
                        }
                        None => errors.push(format!("a block at byte {} whose time passes 64 bits", block.start)),
                    },
                    Err(why) => errors.push(format!("a block at byte {} under a Cluster timestamp past 63 bits ({why})", block.start)),
                },
                (None, _, _) => errors.push(format!("a block at byte {} before its Cluster's timestamp", block.start)),
                (Some(_), None, _) => errors.push(format!("a block at byte {} whose offset does not read", block.start)),
                (Some(_), Some(_), Err(why)) => errors.push(format!("a block at byte {}: {why}", block.start)),
            }
        }
        at = child_end;
    }
    limit
}

/// Every frame the Clusters of the Matroska or WebM file `b` hold, in the
/// order the file writes them, each with its time; the Segment's timestamp
/// scale, the nanoseconds a tick; and the blocks that did not read, each
/// named.
///
/// # Errors
///
/// No EBML header, or no Segment after it.
pub fn frame_times(b: &[u8]) -> Result<(u64, Vec<FrameTime>, Vec<String>), String> {
    let head = header(b).ok_or("no EBML header with a DocType")?;
    let seg = element(b, head.end).filter(|e| e.id == SEGMENT).ok_or("no Segment after the EBML header")?;
    let end = seg.end.unwrap_or(b.len()).min(b.len());
    let mut scale = 1_000_000u64;
    let mut frames = Vec::new();
    let mut errors = Vec::new();
    let mut at = seg.start;
    while at < end {
        let Some(child) = element(b, at) else {
            errors.push(format!("an element at byte {at} that does not read; the walk ends there"));
            break;
        };
        match child.id {
            INFO => scale = read_info(b, &child).timecode_scale,
            CLUSTER => {
                at = cluster_times(b, child.start, child.end, &mut frames, &mut errors);
                continue;
            }
            _ => {}
        }
        at = child.end.unwrap_or(end);
    }
    Ok((scale, frames, errors))
}

/// How far the file runs: the Segment's end where its size is known.
#[must_use]
pub fn extent(b: &[u8]) -> Option<usize> {
    let head = header(b)?;
    let seg = element(b, head.end)?;
    let end = seg.end?;
    (seg.id == SEGMENT && end <= b.len()).then_some(end)
}

/// A Matroska codec id as ffmpeg names the codec.
#[must_use]
pub fn codec_name(id: &str) -> String {
    let name = match id {
        "V_MPEG4/ISO/AVC" => "h264",
        "V_MPEGH/ISO/HEVC" => "hevc",
        "V_MPEG4/ISO/ASP" | "V_MPEG4/ISO/SP" | "V_MPEG4/ISO/AP" | "V_MPEG4/MS/V3" => "mpeg4",
        "V_VP8" => "vp8",
        "V_VP9" => "vp9",
        "V_AV1" => "av1",
        "V_THEORA" => "theora",
        "V_MPEG1" => "mpeg1video",
        "V_MPEG2" => "mpeg2video",
        "V_MJPEG" => "mjpeg",
        "V_FFV1" => "ffv1",
        "V_PRORES" => "prores",
        "V_REAL/RV40" => "rv40",
        "V_MS/VFW/FOURCC" => "vfw",
        "A_AAC" | "A_AAC/MPEG2/LC" | "A_AAC/MPEG4/LC" | "A_AAC/MPEG4/LC/SBR" | "A_AAC/MPEG2/MAIN" | "A_AAC/MPEG4/MAIN" => "aac",
        "A_VORBIS" => "vorbis",
        "A_OPUS" => "opus",
        "A_FLAC" => "flac",
        "A_MPEG/L3" => "mp3",
        "A_MPEG/L2" => "mp2",
        "A_MPEG/L1" => "mp1",
        "A_AC3" => "ac3",
        "A_EAC3" => "eac3",
        "A_DTS" => "dts",
        "A_TRUEHD" => "truehd",
        "A_MLP" => "mlp",
        "A_ALAC" => "alac",
        "A_WAVPACK4" => "wavpack",
        "A_TTA1" => "tta",
        "A_PCM/INT/LIT" => "pcm_s16le",
        "A_PCM/INT/BIG" => "pcm_s16be",
        "A_PCM/FLOAT/IEEE" => "pcm_f32le",
        "A_MS/ACM" => "acm",
        "S_TEXT/UTF8" => "subrip",
        "S_TEXT/ASS" | "S_TEXT/SSA" => "ass",
        "S_TEXT/WEBVTT" => "webvtt",
        "S_HDMV/PGS" => "hdmv_pgs_subtitle",
        "S_VOBSUB" => "dvd_subtitle",
        _ => return id.to_ascii_lowercase(),
    };
    name.to_string()
}

/// The fields of a Matroska or WebM file: `version` (the DocType version),
/// `streams`, `duration` in seconds, `encoding`, `width`, `height` and
/// `frame_rate` from the first video track, `audio_encoding`, `sample_rate`
/// and `channels` from the first audio track.
#[must_use]
pub fn fields(b: &[u8]) -> Vec<Field> {
    let Some(head) = header(b) else { return Vec::new() };
    let mut out = vec![Field::int("version", head.doc_type_version)];
    let Some(seg) = segment(b, head.end) else { return out };
    out.push(Field::int("streams", seg.tracks.len() as u64));
    if let Some(seconds) = seg.info.as_ref().and_then(Info::seconds) {
        out.push(Field::num("duration", seconds, 3));
    }
    if let Some(video) = seg.tracks.iter().find(|t| t.is_video()) {
        out.push(Field::text("encoding", codec_name(&video.codec_id)));
        if let Some(width) = video.width {
            out.push(Field::int("width", width));
        }
        if let Some(height) = video.height {
            out.push(Field::int("height", height));
        }
        if let Some(rate) = video.frame_rate() {
            out.push(Field::num("frame_rate", rate, 3));
        }
    } else if let Some(audio) = seg.tracks.iter().find(|t| t.is_audio()) {
        out.push(Field::text("encoding", codec_name(&audio.codec_id)));
    }
    if let Some(audio) = seg.tracks.iter().find(|t| t.is_audio()) {
        out.push(Field::text("audio_encoding", codec_name(&audio.codec_id)));
        if let Some(rate) = audio.sampling {
            out.push(Field::int("sample_rate", rate.round().max(0.0) as u64));
        }
        if let Some(channels) = audio.channels {
            out.push(Field::int("channels", channels));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An element of `id` holding `data`, its size in one byte.
    fn el(id: u32, data: &[u8]) -> Vec<u8> {
        let mut out: Vec<u8> = id.to_be_bytes().iter().copied().skip_while(|&x| x == 0).collect();
        assert!(data.len() < 127);
        out.push(0x80 | data.len() as u8);
        out.extend_from_slice(data);
        out
    }

    fn file() -> Vec<u8> {
        file_with_cluster(&[0xE7, 0x81, 0x00])
    }

    /// A WebM file of a VP8 track and an Opus track whose one Cluster holds
    /// `cluster`.
    fn file_with_cluster(cluster: &[u8]) -> Vec<u8> {
        let mut head = Vec::new();
        head.extend(el(EBML_VERSION, &[1]));
        head.extend(el(EBML_READ_VERSION, &[1]));
        head.extend(el(DOC_TYPE, b"webm"));
        head.extend(el(DOC_TYPE_VERSION, &[4]));
        head.extend(el(DOC_TYPE_READ_VERSION, &[2]));
        let mut info = Vec::new();
        info.extend(el(TIMECODE_SCALE, &1_000_000u32.to_be_bytes()[1..]));
        info.extend(el(DURATION, &1500.0f32.to_be_bytes()));
        info.extend(el(MUXING_APP, b"test"));
        let mut video = Vec::new();
        video.extend(el(PIXEL_WIDTH, &640u16.to_be_bytes()));
        video.extend(el(PIXEL_HEIGHT, &[0x01, 0x64]));
        let mut track1 = Vec::new();
        track1.extend(el(TRACK_NUMBER, &[1]));
        track1.extend(el(TRACK_TYPE, &[1]));
        track1.extend(el(CODEC_ID, b"V_VP8"));
        track1.extend(el(DEFAULT_DURATION, &40_000_000u32.to_be_bytes()));
        track1.extend(el(VIDEO, &video));
        let mut audio = Vec::new();
        audio.extend(el(SAMPLING_FREQUENCY, &48_000.0f64.to_be_bytes()));
        audio.extend(el(CHANNELS, &[2]));
        let mut track2 = Vec::new();
        track2.extend(el(TRACK_NUMBER, &[2]));
        track2.extend(el(TRACK_TYPE, &[2]));
        track2.extend(el(CODEC_ID, b"A_OPUS"));
        track2.extend(el(AUDIO, &audio));
        let mut tracks = Vec::new();
        tracks.extend(el(TRACK_ENTRY, &track1));
        tracks.extend(el(TRACK_ENTRY, &track2));
        let mut segment = Vec::new();
        segment.extend(el(INFO, &info));
        segment.extend(el(TRACKS, &tracks));
        segment.extend(el(CLUSTER, cluster));
        let mut out = el(EBML, &head);
        out.extend_from_slice(&SEGMENT.to_be_bytes());
        // The Segment's size in one byte where it fits, else two.
        if segment.len() < 127 {
            out.push(0x80 | segment.len() as u8);
        } else {
            out.push(0x40 | (segment.len() >> 8) as u8);
            out.push(segment.len() as u8);
        }
        out.extend(segment);
        out
    }

    #[test]
    fn the_clusters_blocks_walk_to_each_tracks_member_with_the_lacing_undone() {
        // A SimpleBlock of track 1, a Xiph-laced SimpleBlock of two frames
        // of track 2, a BlockGroup holding a Block of track 1, an
        // EBML-laced SimpleBlock of track 2, a fixed-laced one of track 2,
        // and a SimpleBlock of a track the Tracks element does not list.
        let mut cluster = el(0xE7, &[0]);
        cluster.extend(el(SIMPLE_BLOCK, &[0x81, 0, 0, 0x80, 0xAA, 0xBB]));
        cluster.extend(el(SIMPLE_BLOCK, &[0x82, 0, 0, 0x82, 1, 3, 1, 2, 3, 4]));
        cluster.extend(el(BLOCK_GROUP, &el(BLOCK, &[0x81, 0, 0, 0, 0xCC])));
        cluster.extend(el(SIMPLE_BLOCK, &[0x82, 0, 0, 0x86, 1, 0x82, 5, 6, 7]));
        cluster.extend(el(SIMPLE_BLOCK, &[0x82, 0, 0, 0x84, 1, 8, 9, 10, 11]));
        cluster.extend(el(SIMPLE_BLOCK, &[0x83, 0, 0, 0x80, 0xEE]));
        let data = file_with_cluster(&cluster);
        let opened = members(&data).expect("opens");
        assert_eq!(opened.kind, "webm");
        assert_eq!(opened.errors, ["blocks of track 3, which the Tracks element does not list"]);
        assert_eq!(opened.members.iter().map(|m| m.path.as_str()).collect::<Vec<_>>(), ["video", "audio"]);
        assert_eq!(opened.members[0].bytes, [0xAA, 0xBB, 0xCC]);
        assert_eq!(opened.members[1].bytes, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
        let shown: Vec<String> = opened.members[0].fields.iter().map(Field::shown).collect();
        assert_eq!(shown, ["encoding=vp8", "kind=video", "track=1", "width=640", "height=356", "frame_rate=25"]);
        let shown: Vec<String> = opened.members[1].fields.iter().map(Field::shown).collect();
        assert_eq!(shown, ["encoding=opus", "kind=audio", "track=2", "sample_rate=48000", "channels=2"]);
        // A block whose lacing runs past its end is reported by its place.
        let mut cut = el(0xE7, &[0]);
        cut.extend(el(SIMPLE_BLOCK, &[0x81, 0, 0, 0x82, 1, 9, 1]));
        let opened = members(&file_with_cluster(&cut)).expect("opens");
        assert_eq!(opened.errors.len(), 1, "{:?}", opened.errors);
        assert!(opened.errors[0].starts_with("a block at byte "), "{:?}", opened.errors);
        // A file whose Segment lists no track is no container.
        let mut no_tracks = file();
        let tracks_at = no_tracks.windows(4).position(|w| w == TRACKS.to_be_bytes()).expect("the Tracks element");
        no_tracks[tracks_at..tracks_at + 4].copy_from_slice(&TAGS.to_be_bytes());
        assert_eq!(members(&no_tracks).expect_err("no tracks"), "a Segment that lists no track");
    }

    #[test]
    fn the_header_segment_and_tracks_read_and_give_the_fields() {
        let data = file();
        let head = header(&data).expect("a header");
        assert_eq!((head.doc_type.as_str(), head.version, head.doc_type_version, head.doc_type_read_version), ("webm", 1, 4, 2));
        let seg = segment(&data, head.end).expect("a segment");
        assert_eq!((seg.tracks.len(), seg.clusters), (2, true));
        assert_eq!(seg.info.as_ref().and_then(Info::seconds), Some(1.5));
        assert_eq!((seg.tracks[0].width, seg.tracks[0].height, seg.tracks[0].frame_rate()), (Some(640), Some(356), Some(25.0)));
        assert_eq!((seg.tracks[1].sampling, seg.tracks[1].channels, seg.tracks[1].codec_id.as_str()), (Some(48_000.0), Some(2), "A_OPUS"));
        let shown: Vec<String> = fields(&data).iter().map(Field::shown).collect();
        assert_eq!(
            shown,
            ["version=4", "streams=2", "duration=1.5", "encoding=vp8", "width=640", "height=356", "frame_rate=25", "audio_encoding=opus", "sample_rate=48000", "channels=2"]
        );
        assert_eq!(extent(&data), Some(data.len()));
        assert!(is_ebml(&data) && !is_ebml(b"RIFF"));
        // An unknown-size Segment, as a live stream writes it, has no extent
        // and still reads to its Cluster.
        let mut live = data.clone();
        let seg_size_at = head.end + 4;
        live[seg_size_at] = 0xFF;
        assert_eq!(extent(&live), None);
        assert_eq!(segment(&live, head.end).expect("reads").tracks.len(), 2);
    }

    #[test]
    fn a_damaged_header_still_gives_its_doc_type_and_sizes_read_in_every_width() {
        let mut data = file();
        // The first child's id turned into a byte that is no id.
        let head = element(&data, 0).expect("the header element");
        data[head.start] = 0x00;
        assert_eq!(header(&data).map(|h| h.doc_type), Some("webm".to_string()));
        assert_eq!(read_size(&[0x40, 0x20], 0), Some((Some(32), 2)));
        assert_eq!(read_size(&[0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x94], 0), Some((Some(0x94), 8)));
        assert_eq!(read_size(&[0xFF], 0), Some((None, 1)));
        assert_eq!(read_size(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF], 0), Some((None, 8)));
        assert_eq!(read_id(&[0x1A, 0x45, 0xDF, 0xA3], 0), Some((EBML, 4)));
        assert_eq!(read_id(&[0x00, 0x86], 0), None);
        assert_eq!(codec_name("V_MPEG4/ISO/AVC"), "h264");
        assert_eq!(codec_name("A_SOMETHING/NEW"), "a_something/new");
        assert!(header(b"plain text").is_none());
    }
}

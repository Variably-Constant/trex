//! FLV, as Adobe's Video File Format Specification lays it out: a header of
//! the `FLV` signature, a version, flags for audio and video, and the
//! header's size; then tags, each a type, a size, a timestamp and a stream
//! id, with a previous tag size between them. The first tag is often a
//! script tag holding `onMetaData` in AMF0, whose properties give the
//! duration, the picture size, the frame rate and the codecs; where it is
//! missing, the first audio and video tags name the codecs by their first
//! byte. The walk hands the tags over as members by type: the video tags'
//! payloads, an H.264 stream as Annex B from its sequence header, the audio
//! tags' payloads, an AAC stream as ADTS frames from its sequence header, and
//! the script tags' AMF bytes.

use crate::archive::{Member, Opened};
use crate::detect::Field;
use crate::elementary;

/// Whether `b` opens an FLV: the signature, version 1 and a header of at
/// least nine bytes.
#[must_use]
pub fn is_flv(b: &[u8]) -> bool {
    b.starts_with(b"FLV") && b.get(3) == Some(&1) && u32_be(b, 5).is_some_and(|size| size >= 9)
}

fn u32_be(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

fn u24_be(b: &[u8], at: usize) -> Option<usize> {
    let v = b.get(at..at + 3)?;
    Some((usize::from(v[0]) << 16) | (usize::from(v[1]) << 8) | usize::from(v[2]))
}

/// An AMF0 value, as far as the detector reads one.
#[derive(Clone, Debug, PartialEq)]
enum Amf {
    Number(f64),
    Boolean(bool),
    Text(String),
    /// An object, ECMA array or typed object: its properties.
    Object(Vec<(String, Amf)>),
    Other,
}

/// The AMF0 value at `at`, and where it ends.
fn amf(b: &[u8], at: usize, depth: usize) -> Option<(Amf, usize)> {
    if depth > 16 {
        return None;
    }
    let kind = *b.get(at)?;
    let p = at + 1;
    match kind {
        0 => Some((Amf::Number(f64::from_be_bytes(*b.get(p..)?.first_chunk::<8>()?)), p + 8)),
        1 => Some((Amf::Boolean(*b.get(p)? != 0), p + 1)),
        2 => {
            let len = usize::from(u16::from_be_bytes(*b.get(p..)?.first_chunk::<2>()?));
            let text = b.get(p + 2..p + 2 + len)?;
            Some((Amf::Text(String::from_utf8_lossy(text).to_string()), p + 2 + len))
        }
        3 | 8 | 16 => {
            let mut q = p;
            if kind == 8 {
                q += 4;
            }
            if kind == 16 {
                let len = usize::from(u16::from_be_bytes(*b.get(q..)?.first_chunk::<2>()?));
                q += 2 + len;
            }
            let mut properties = Vec::new();
            loop {
                let len = usize::from(u16::from_be_bytes(*b.get(q..)?.first_chunk::<2>()?));
                if len == 0 && b.get(q + 2) == Some(&9) {
                    return Some((Amf::Object(properties), q + 3));
                }
                let name = String::from_utf8_lossy(b.get(q + 2..q + 2 + len)?).to_string();
                let (value, end) = amf(b, q + 2 + len, depth + 1)?;
                properties.push((name, value));
                q = end;
            }
        }
        5 | 6 => Some((Amf::Other, p)),
        7 => Some((Amf::Other, p + 2)),
        10 => {
            let count = u32_be(b, p)? as usize;
            let mut q = p + 4;
            for _ in 0..count {
                q = amf(b, q, depth + 1)?.1;
            }
            Some((Amf::Other, q))
        }
        11 => Some((Amf::Other, p + 10)),
        12 | 15 => {
            let len = u32_be(b, p)? as usize;
            Some((Amf::Other, p.checked_add(4)?.checked_add(len)?))
        }
        _ => None,
    }
}

/// An FLV as its header and first tags describe it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flv {
    pub version: u8,
    pub has_audio: bool,
    pub has_video: bool,
    pub header_size: u32,
    pub duration: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub frame_rate: Option<f64>,
    /// The video codec as ffmpeg names it.
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub sample_rate: Option<u32>,
    pub channels: Option<u32>,
    /// Whether an `onMetaData` script tag was read.
    pub metadata: bool,
}

/// A video codec id as ffmpeg names the codec.
#[must_use]
pub fn video_codec(id: u32) -> String {
    match id {
        1 => "mjpeg",
        2 => "flv1",
        3 => "flashsv",
        4 => "vp6f",
        5 => "vp6a",
        6 => "flashsv2",
        7 => "h264",
        12 => "hevc",
        _ => return format!("video_{id}"),
    }
    .to_string()
}

/// An audio codec id as ffmpeg names the codec.
#[must_use]
pub fn audio_codec(id: u32) -> String {
    match id {
        0 => "pcm_s16be",
        1 => "adpcm_swf",
        2 | 14 => "mp3",
        3 => "pcm_s16le",
        4..=6 => "nellymoser",
        7 => "pcm_alaw",
        8 => "pcm_mulaw",
        10 => "aac",
        11 => "speex",
        _ => return format!("audio_{id}"),
    }
    .to_string()
}

/// The file `b` as its header and first tags describe it: the `onMetaData`
/// script tag where the first tags hold one, and the first audio and video
/// tags' codecs where they do not say.
#[must_use]
pub fn read(b: &[u8]) -> Option<Flv> {
    if !is_flv(b) {
        return None;
    }
    let flags = b[4];
    let mut found = Flv { version: b[3], has_audio: flags & 4 != 0, has_video: flags & 1 != 0, header_size: u32_be(b, 5)?, ..Flv::default() };
    // The previous tag size, then each tag: type, size, timestamp and its
    // extension, stream id, data; the next tag is past the previous tag size.
    let mut p = found.header_size as usize + 4;
    let mut seen = 0;
    while let (Some(&kind), Some(size)) = (b.get(p), u24_be(b, p + 1)) {
        let data = p + 11;
        match kind & 0x1F {
            18 if !found.metadata => {
                if let Some((Amf::Text(name), next)) = amf(b, data, 0)
                    && name == "onMetaData"
                    && let Some((Amf::Object(properties), _)) = amf(b, next, 0)
                {
                    found.metadata = true;
                    for (key, value) in properties {
                        match (key.as_str(), value) {
                            ("duration", Amf::Number(n)) => found.duration = Some(n),
                            ("width", Amf::Number(n)) => found.width = Some(n),
                            ("height", Amf::Number(n)) => found.height = Some(n),
                            ("framerate" | "videoframerate", Amf::Number(n)) if n > 0.0 => found.frame_rate = Some(n),
                            ("videocodecid", Amf::Number(n)) => found.video_codec = Some(video_codec(n as u32)),
                            ("audiocodecid", Amf::Number(n)) => found.audio_codec = Some(audio_codec(n as u32)),
                            ("audiosamplerate", Amf::Number(n)) if n > 0.0 => found.sample_rate = Some(n as u32),
                            ("stereo", Amf::Boolean(stereo)) => found.channels = Some(if stereo { 2 } else { 1 }),
                            _ => {}
                        }
                    }
                }
            }
            8 if found.audio_codec.is_none() => {
                let first = *b.get(data)?;
                found.audio_codec = Some(audio_codec(u32::from(first >> 4)));
                found.sample_rate = Some([5512, 11_025, 22_050, 44_100][usize::from((first >> 2) & 3)]);
                found.channels = Some(u32::from(first & 1) + 1);
            }
            9 if found.video_codec.is_none() => {
                let first = *b.get(data)?;
                found.video_codec = Some(video_codec(u32::from(first & 0x0F)));
            }
            _ => {}
        }
        seen += 1;
        let all_named = found.metadata || ((found.audio_codec.is_some() || !found.has_audio) && (found.video_codec.is_some() || !found.has_video));
        if all_named || seen >= 64 {
            break;
        }
        p = data.checked_add(size)?.checked_add(4)?;
    }
    Some(found)
}

/// The tags of the FLV `b` as members: `video`, the video tags' payloads
/// after their codec byte, an H.264 stream written as Annex B from the
/// sequence header's `avcC` record; `audio`, the audio tags' payloads after
/// their format byte, an AAC stream written as ADTS frames from the sequence
/// header's AudioSpecificConfig; and `script`, the script tags' AMF bytes.
/// Each carries the fields [`fields`] gives its kind.
///
/// # Errors
///
/// No FLV header; a tag cut short, or an H.264 or AAC tag before its
/// sequence header, is an error beside the members.
pub fn members(b: &[u8]) -> Result<Opened, String> {
    let flv = read(b).ok_or("no FLV header")?;
    let mut video: Vec<u8> = Vec::new();
    let mut audio: Vec<u8> = Vec::new();
    let mut script: Vec<u8> = Vec::new();
    let mut errors = Vec::new();
    let mut avc: Option<elementary::ParameterSets> = None;
    let mut aac: Option<elementary::AudioConfig> = None;
    let mut annex_b = elementary::AnnexBState::default();
    let (mut video_tags, mut audio_tags) = (0usize, 0usize);
    let mut p = flv.header_size as usize + 4;
    while let (Some(&kind), Some(size)) = (b.get(p), u24_be(b, p + 1)) {
        let data = p + 11;
        let Some(payload) = b.get(data..data + size) else {
            errors.push(format!("a tag at byte {p} of {size} bytes that the input cuts short; the walk ends there"));
            break;
        };
        match kind & 0x1F {
            8 => {
                audio_tags += 1;
                if let Some((&first, rest)) = payload.split_first() {
                    if first >> 4 == 10 {
                        match rest.split_first() {
                            Some((0, config)) => match elementary::audio_specific_config(config) {
                                Some(found) => aac = Some(found),
                                None => errors.push(format!("audio: the AAC sequence header at byte {p} is no AudioSpecificConfig")),
                            },
                            Some((_raw, frame)) => match &aac {
                                Some(config) => {
                                    if elementary::adts(frame, config, &mut audio).is_none() {
                                        errors.push(format!("audio: the AAC frame at byte {p} does not fit an ADTS header"));
                                    }
                                }
                                None => errors.push(format!("audio: an AAC frame at byte {p} before any sequence header")),
                            },
                            None => {}
                        }
                    } else {
                        audio.extend_from_slice(rest);
                    }
                }
            }
            9 => {
                video_tags += 1;
                if let Some((&first, rest)) = payload.split_first() {
                    if first & 0x0F == 7 {
                        match rest.split_first() {
                            Some((0, record)) => match elementary::avcc(record.get(3..).unwrap_or(&[])) {
                                Some(found) => avc = Some(found),
                                None => errors.push(format!("video: the H.264 sequence header at byte {p} is no avcC record")),
                            },
                            Some((1, units)) => match &avc {
                                Some(sets) => {
                                    if elementary::h264_annex_b(units.get(3..).unwrap_or(&[]), sets, &mut annex_b, &mut video).is_none() {
                                        errors.push(format!("video: the H.264 tag at byte {p} has a NAL unit length past its end"));
                                    }
                                }
                                None => errors.push(format!("video: an H.264 tag at byte {p} before any sequence header")),
                            },
                            _ => {}
                        }
                    } else {
                        video.extend_from_slice(rest);
                    }
                }
            }
            18 => script.extend_from_slice(payload),
            other => errors.push(format!("a tag of type {other} at byte {p}, which FLV does not define")),
        }
        match data.checked_add(size).and_then(|n| n.checked_add(4)) {
            Some(next) => p = next,
            None => break,
        }
    }
    let all = fields(b);
    let pick = |names: &[&str]| -> Vec<Field> { all.iter().filter(|f| names.contains(&f.name)).cloned().collect() };
    let mut members = Vec::new();
    if video_tags > 0 || flv.has_video {
        let mut fields = pick(&["encoding"]);
        fields.push(Field::text("kind", "video"));
        fields.extend(pick(&["width", "height", "frame_rate", "duration"]));
        members.push(Member { path: "video".to_string(), bytes: video.into(), fields });
    }
    if audio_tags > 0 || flv.has_audio {
        let mut fields = Vec::new();
        if let Some(codec) = all.iter().find(|f| f.name == "audio_encoding") {
            // A PCM stream's layout is written as the samples cut reads it.
            let codec = codec.shown().split_once('=').map_or(String::new(), |(_, v)| v.to_string());
            match codec.as_str() {
                "pcm_s16le" | "pcm_s16be" => {
                    fields.push(Field::text("encoding", "pcm"));
                    fields.push(Field::text("kind", "audio"));
                    fields.push(Field::text("byte_order", if codec == "pcm_s16be" { "big" } else { "little" }));
                    fields.push(Field::flag("signed", true));
                    fields.push(Field::int("bits_per_sample", 16u64));
                }
                _ => {
                    fields.push(Field::text("encoding", codec));
                    fields.push(Field::text("kind", "audio"));
                }
            }
        } else {
            fields.push(Field::text("kind", "audio"));
        }
        fields.extend(pick(&["sample_rate", "channels", "duration"]));
        members.push(Member { path: "audio".to_string(), bytes: audio.into(), fields });
    }
    if !script.is_empty() {
        members.push(Member { path: "script".to_string(), bytes: script.into(), fields: vec![Field::text("kind", "data")] });
    }
    if members.is_empty() {
        return Err(match errors.first() {
            Some(why) => why.clone(),
            None => "an FLV with no tags".to_string(),
        });
    }
    Ok(Opened { kind: "flv", members, errors })
}

/// The fields of an FLV: `version`, `duration`, `encoding`, `width`,
/// `height` and `frame_rate` where the file gives them, `audio_encoding`,
/// `sample_rate` and `channels` where it has sound.
#[must_use]
pub fn fields(b: &[u8]) -> Vec<Field> {
    let Some(flv) = read(b) else { return Vec::new() };
    let mut out = vec![Field::int("version", u64::from(flv.version))];
    if let Some(seconds) = flv.duration {
        out.push(Field::num("duration", seconds, 3));
    }
    if let Some(codec) = flv.video_codec {
        out.push(Field::text("encoding", codec));
    }
    if let Some(width) = flv.width {
        out.push(Field::int("width", width.max(0.0) as u64));
    }
    if let Some(height) = flv.height {
        out.push(Field::int("height", height.max(0.0) as u64));
    }
    if let Some(rate) = flv.frame_rate {
        out.push(Field::num("frame_rate", rate, 3));
    }
    if let Some(codec) = flv.audio_codec {
        out.push(Field::text("audio_encoding", codec));
    }
    if let Some(rate) = flv.sample_rate {
        out.push(Field::int("sample_rate", u64::from(rate)));
    }
    if let Some(channels) = flv.channels {
        out.push(Field::int("channels", u64::from(channels)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amf_string(s: &str) -> Vec<u8> {
        let mut out = vec![2];
        out.extend_from_slice(&(s.len() as u16).to_be_bytes());
        out.extend_from_slice(s.as_bytes());
        out
    }

    fn property(name: &str, value: &[u8]) -> Vec<u8> {
        let mut out = (name.len() as u16).to_be_bytes().to_vec();
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(value);
        out
    }

    fn number(n: f64) -> Vec<u8> {
        let mut out = vec![0];
        out.extend_from_slice(&n.to_be_bytes());
        out
    }

    fn tag(kind: u8, data: &[u8]) -> Vec<u8> {
        let mut out = vec![kind];
        out.extend_from_slice(&(data.len() as u32).to_be_bytes()[1..]);
        out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0]);
        out.extend_from_slice(data);
        out.extend_from_slice(&((data.len() + 11) as u32).to_be_bytes());
        out
    }

    fn file(with_metadata: bool) -> Vec<u8> {
        let mut out = b"FLV\x01\x05\x00\x00\x00\x09\x00\x00\x00\x00".to_vec();
        if with_metadata {
            let mut script = amf_string("onMetaData");
            script.push(8);
            script.extend_from_slice(&6u32.to_be_bytes());
            script.extend(property("duration", &number(12.5)));
            script.extend(property("width", &number(320.0)));
            script.extend(property("height", &number(240.0)));
            script.extend(property("framerate", &number(30.0)));
            script.extend(property("videocodecid", &number(7.0)));
            script.extend(property("audiocodecid", &number(10.0)));
            script.extend(property("audiosamplerate", &number(44_100.0)));
            script.extend(property("stereo", &[1, 1]));
            script.extend(property("creator", &amf_string("test")));
            script.extend_from_slice(&[0, 0, 9]);
            out.extend(tag(18, &script));
        }
        out.extend(tag(8, &[0x2F, 0xFF, 0xF1]));
        out.extend(tag(9, &[0x12, 0x00, 0x00, 0x00]));
        out
    }

    #[test]
    fn the_header_and_the_metadata_give_the_fields() {
        let data = file(true);
        assert!(is_flv(&data) && !is_flv(b"FLV\x02\x05\x00\x00\x00\x09"));
        let flv = read(&data).expect("reads");
        assert!(flv.metadata && flv.has_audio && flv.has_video);
        assert_eq!((flv.duration, flv.width, flv.height, flv.frame_rate), (Some(12.5), Some(320.0), Some(240.0), Some(30.0)));
        let shown: Vec<String> = fields(&data).iter().map(Field::shown).collect();
        assert_eq!(shown, ["version=1", "duration=12.5", "encoding=h264", "width=320", "height=240", "frame_rate=30", "audio_encoding=aac", "sample_rate=44100", "channels=2"]);
    }

    #[test]
    fn without_metadata_the_first_tags_name_the_codecs() {
        let data = file(false);
        let flv = read(&data).expect("reads");
        assert!(!flv.metadata);
        assert_eq!((flv.audio_codec.as_deref(), flv.sample_rate, flv.channels), (Some("mp3"), Some(44_100), Some(2)));
        assert_eq!(flv.video_codec.as_deref(), Some("flv1"));
        let shown: Vec<String> = fields(&data).iter().map(Field::shown).collect();
        assert_eq!(shown, ["version=1", "encoding=flv1", "audio_encoding=mp3", "sample_rate=44100", "channels=2"]);
        assert_eq!(fields(&data[..13]), [Field::int("version", 1u64)]);
        // The walk: the audio and video payloads after their codec bytes.
        let opened = members(&data).expect("opens");
        assert!(opened.errors.is_empty(), "{:?}", opened.errors);
        let paths: Vec<&str> = opened.members.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(paths, ["video", "audio"]);
        assert_eq!((&opened.members[0].bytes[..], &opened.members[1].bytes[..]), (&[0u8, 0, 0][..], &[0xFFu8, 0xF1][..]));
        assert_eq!(opened.members[1].fields[0].shown(), "encoding=mp3");
        let with = members(&file(true)).expect("opens");
        assert_eq!(with.members.iter().map(|m| m.path.as_str()).collect::<Vec<_>>(), ["video", "audio", "script"]);
        assert_eq!(video_codec(4), "vp6f");
        assert_eq!(audio_codec(11), "speex");
        assert_eq!(audio_codec(13), "audio_13");
    }
}

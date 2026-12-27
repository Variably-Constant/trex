//! What an input is: the types its bytes read as, each with the evidence for
//! it, strongest first, for the whole input and for regions inside it.
//!
//! Each reading TREX takes is evidence. A format that opens with a fixed run
//! of bytes is named by that signature, and a header field the format also
//! fixes confirms it: the PE header the MZ header points at, the size a BMP
//! header gives. A format with no signature of its own is taken only where a
//! full read confirms it: JSON by a whole parse, a table of separated values
//! by one count of separators on every record, base64 by a whole decode
//! whose bytes read as a format or as text, or that the lexer keeps whole
//! as a run too long and too varied to cut into words. The spectral reading
//! gives what remains a texture, an entropy and a period, so an input of no
//! format still reads as text or as binary data.
//!
//! Every type is of a [`Category`], what its bytes are for whatever format
//! holds them, and carries [`Field`]s, what its header or its structure
//! says about the bytes under the names its category documents, so WAV and
//! FLAC both give a `sample_rate` and PNG and JPEG both give a `width`.
//!
//! The regions partition the input: every byte is in one, in order. A
//! region is a format as far as its header says, text behind a byte order
//! mark as far as it decodes, or, in text, a base64 run, a brace pair the
//! lexer mates that holds a JSON object, or an svg element; between them the
//! bytes read as their structure says, text or binary data, and a region
//! found inside another, a payload inside an object, is inside it. In
//! binary data a format's signature with a header field that agrees is
//! found by [`crate::byte_simd::find_all`]. A base64 run is
//! a token the lexer reads as base64, a quoted string of that shape, or the
//! base64 inside a run the lexer keeps whole, confirmed as a whole payload
//! is; and where its decode is of no type, it is random base64, a key or a
//! hash, where nothing explains it better than random base64 does: not
//! its own byte differences, not the typography of the rest of the input,
//! not the rest's n-gram model. A list of words between slashes, and a run
//! of hex digits alone, are names. A signature inside an input or a region
//! of its own format is part of it, since every member of a ZIP archive
//! opens with the ZIP signature.
//!
//! ```
//! use trex::detect::{Category, Strength, detect};
//!
//! let found = detect(b"TTEuNSAtLjU=");
//! assert_eq!(found.types[0].name, "base64");
//! assert_eq!(found.types[0].category, Category::Encoded);
//! assert_eq!(found.types[0].strength, Strength::Read);
//! assert_eq!(found.types[0].fields[0].shown(), "decoded_bytes=8");
//! // What the payload decodes to is detected in turn.
//! let inner = found.types[0].inner.as_deref().expect("decoded");
//! assert_eq!(inner.types[0].name, "text");
//! ```

use crate::encoding::{self, Encoding};
use crate::spill::ReadError;
use crate::token::{BracketKind, Token, TokenKind};

/// How strongly the evidence supports a type, strongest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Strength {
    /// A full read of the bytes as the type.
    Read,
    /// The type's signature, and a header field that agrees with it.
    Confirmed,
    /// The type's signature, with nothing further to check it against.
    Signature,
    /// A rule measured on real data, read from the bytes' structure alone: a
    /// PCM stream by the smoothness of its samples, pixel rows by their
    /// period, machine code by its byte model, a log by its templates,
    /// random bytes by an entropy nothing predicts.
    Measured,
    /// What the bytes are when they are not in a format: text, or binary data.
    Structure,
}

impl Strength {
    /// A short, stable label.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Strength::Read => "read",
            Strength::Confirmed => "confirmed",
            Strength::Signature => "signature",
            Strength::Measured => "measured",
            Strength::Structure => "structure",
        }
    }
}

/// The category of data a type is: what its bytes are for, whatever format
/// holds them, so audio is audio whether it is WAV, FLAC or an Ogg stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    /// Prose, source, markup, logs, tables, JSON, and text in another
    /// encoding.
    Text,
    /// Sound: WAV, FLAC, an Ogg audio stream.
    Audio,
    /// Notation that plays: MIDI.
    Music,
    /// Pixels: PNG, GIF, JPEG, BMP, WebP, and an svg drawing.
    Image,
    /// Moving pictures: an Ogg video stream.
    Video,
    /// Shapes in three dimensions, as vertices and the faces between them:
    /// STL, PLY, glTF.
    Model,
    /// Instructions for a machine: WebAssembly, a Java class.
    Code,
    /// A program the system loads: PE, ELF, Mach-O.
    Executable,
    /// A document to read: PDF.
    Document,
    /// A database file: SQLite.
    Database,
    /// Files held together: ZIP, tar.
    Archive,
    /// Bytes made smaller: gzip, bzip2, xz, Zstandard.
    Compressed,
    /// Bytes written as text: base64.
    Encoded,
    /// Bytes no model predicts: keys, ciphertext.
    Random,
    /// Glyphs to draw text with: TrueType, OpenType, WOFF, EOT.
    Font,
    /// Binary data of no category found, and no bytes at all.
    Data,
}

impl Category {
    /// A short, stable label.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Category::Text => "text",
            Category::Audio => "audio",
            Category::Music => "music",
            Category::Image => "image",
            Category::Video => "video",
            Category::Model => "model",
            Category::Code => "code",
            Category::Executable => "executable",
            Category::Document => "document",
            Category::Database => "database",
            Category::Archive => "archive",
            Category::Compressed => "compressed",
            Category::Encoded => "encoded",
            Category::Random => "random",
            Category::Font => "font",
            Category::Data => "data",
        }
    }
}

/// A field's value.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldValue {
    /// A count, a size, a rate.
    Integer(u64),
    /// A measure with a fraction: seconds, bits per byte.
    Number(f64),
    /// A name: an encoding, a method, an architecture.
    Text(String),
    /// Whether something is so.
    Flag(bool),
}

/// One thing a type's header or structure says about its bytes, under the
/// name its category documents: `sample_rate`, `width`, `entries`.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// The field's name.
    pub name: &'static str,
    /// Its value.
    pub value: FieldValue,
}

impl Field {
    pub(crate) fn int(name: &'static str, n: impl Into<u64>) -> Field {
        Field { name, value: FieldValue::Integer(n.into()) }
    }

    /// A number rounded to `decimals` places, so every surface shows the
    /// same one.
    pub(crate) fn num(name: &'static str, v: f64, decimals: i32) -> Field {
        let scale = 10f64.powi(decimals);
        Field { name, value: FieldValue::Number((v * scale).round() / scale) }
    }

    pub(crate) fn text(name: &'static str, s: impl Into<String>) -> Field {
        Field { name, value: FieldValue::Text(s.into()) }
    }

    pub(crate) fn flag(name: &'static str, b: bool) -> Field {
        Field { name, value: FieldValue::Flag(b) }
    }

    /// The field as `name=value`; a text value holding a space, a quote, a
    /// backslash or a control character is quoted and escaped as JSON is.
    #[must_use]
    pub fn shown(&self) -> String {
        match &self.value {
            FieldValue::Integer(n) => format!("{}={n}", self.name),
            FieldValue::Number(v) => format!("{}={v}", self.name),
            FieldValue::Flag(b) => format!("{}={b}", self.name),
            FieldValue::Text(s) if !s.is_empty() && s.chars().all(|c| !c.is_whitespace() && !c.is_control() && c != '"' && c != '\\') => {
                format!("{}={s}", self.name)
            }
            FieldValue::Text(s) => format!("{}=\"{}\"", self.name, crate::report::json_escape(s)),
        }
    }

    fn json(&self) -> String {
        let value = match &self.value {
            FieldValue::Integer(n) => n.to_string(),
            FieldValue::Number(v) => v.to_string(),
            FieldValue::Flag(b) => b.to_string(),
            FieldValue::Text(s) => format!("\"{}\"", crate::report::json_escape(s)),
        };
        format!("\"{}\":{value}", self.name)
    }
}

/// A type the bytes read as, with the evidence for it.
#[derive(Clone, Debug, PartialEq)]
pub struct DetectedType {
    /// The type's name: `png`, `json`, `text` and the rest.
    pub name: &'static str,
    /// What the type is, in a few words.
    pub what: &'static str,
    /// The category of data it is.
    pub category: Category,
    /// How strongly the evidence supports it.
    pub strength: Strength,
    /// What its header or its structure says about the bytes, under the
    /// names its category documents.
    pub fields: Vec<Field>,
    /// The readings that point to it, each a short phrase whose offsets
    /// count from the start of the bytes this type was read in.
    pub evidence: Vec<String>,
    /// The lens that reads the type, where TREX has one.
    pub lens: Option<&'static str>,
    /// What the lens unwraps the bytes into, detected in turn.
    pub inner: Option<Box<Detection>>,
}

/// A region of an input that reads as a type of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct DetectedRegion {
    /// Where it starts, in bytes.
    pub start: usize,
    /// Where it ends, exclusive.
    pub end: usize,
    /// The types it reads as, strongest first.
    pub types: Vec<DetectedType>,
    /// The regions found inside it that read as a type of their own, in the
    /// order they start: a base64 payload inside a JSON object, an archive
    /// inside an executable.
    pub regions: Vec<DetectedRegion>,
}

impl DetectedRegion {
    /// The lines of the region's types after `indent`, then of the regions
    /// inside it, indented two spaces further.
    fn lines_into(&self, indent: &str, out: &mut Vec<String>) {
        for c in &self.types {
            c.lines_into(indent, self.start, self.end, out);
        }
        let deeper = format!("{indent}  ");
        for r in &self.regions {
            r.lines_into(&deeper, out);
        }
    }

    fn json(&self) -> String {
        let types: Vec<String> = self.types.iter().map(DetectedType::json).collect();
        let regions: Vec<String> = self.regions.iter().map(DetectedRegion::json).collect();
        format!("{{\"start\":{},\"end\":{},\"types\":[{}],\"regions\":[{}]}}", self.start, self.end, types.join(","), regions.join(","))
    }
}

/// What an input is.
#[derive(Clone, Debug, PartialEq)]
pub struct Detection {
    /// How many bytes were read.
    pub len: usize,
    /// The types the whole input reads as, strongest first; the last says
    /// whether it is text or binary data.
    pub types: Vec<DetectedType>,
    /// The regions of the input in order, every byte in one: a format as far
    /// as its header says, text behind a byte order mark as far as it
    /// decodes, a JSON object, a base64 payload or an svg element in text,
    /// and between them the bytes as their structure says, text or binary
    /// data. Empty where the whole input is one region holding no other.
    pub regions: Vec<DetectedRegion>,
}

/// What `input` is: the types the whole of it reads as, strongest first,
/// and its regions, every byte in one. The bytes a lens unwraps inside it
/// are detected once each, as [`keeping_detections`] keeps them.
///
/// # Panics
///
/// On an input past 4 GiB, which a detection's lex cannot place.
#[must_use]
pub fn detect(input: &[u8]) -> Detection {
    within_detection_reach(input.len(), "detect");
    keeping_detections(|| detection_made(input, true, &[], true))
}

/// [`detect`] with no regions read inside the input: its types alone, each
/// as [`detect`] names it.
///
/// # Panics
///
/// On an input past 4 GiB, which a detection's lex cannot place.
#[doc(hidden)]
#[must_use]
pub fn detect_types(input: &[u8]) -> Detection {
    within_detection_reach(input.len(), "detect_types");
    keeping_detections(|| detection_made(input, false, &[], true))
}

/// The types [`detect`] names for text `input` before its structure, in
/// its order, with no regions read inside it and no log test made, for a
/// caller that has read the text's texture and made the log test itself.
///
/// # Panics
///
/// On an input past 4 GiB, which a detection's lex cannot place.
#[must_use]
pub(crate) fn types_before_structure(input: &[u8]) -> Vec<DetectedType> {
    within_detection_reach(input.len(), "types_before_structure");
    keeping_detections(|| named_types(input, &Readings::Bytes, false, &[], true, Vec::new(), false).types)
}

/// Refuse an input past the 4 GiB a detection reads: the lex a detection
/// reads gives each token 32-bit offsets, which cannot place a byte past
/// them.
fn within_detection_reach(len: usize, call: &str) {
    assert!(len <= u32::MAX as usize, "trex::detect::{call}: the input is {len} bytes, past the 4 GiB a detection reads");
}

/// The types the measured and structural readings name with the category
/// each is of, so a registry format of the same name keeps that category.
const STRUCTURE_NAMES: &[(&str, Category)] =
    &[("log", Category::Text), ("json", Category::Text), ("jsonl", Category::Text), ("csv", Category::Text), ("tsv", Category::Text), ("svg", Category::Image), ("code", Category::Code)];

/// [`detect`] for a member of a container, with `inherited` what the
/// container's header says about it: a section an executable's header marks
/// code is code of the header's architecture at any size, with what the
/// measured detector makes of the same bytes noted beside it.
///
/// # Panics
///
/// On an input past 4 GiB, which a detection's lex cannot place.
#[must_use]
pub fn detect_member(input: &[u8], inherited: &[Field]) -> Detection {
    within_detection_reach(input.len(), "detect_member");
    keeping_detections(|| detection_made(input, true, inherited, true))
}

/// The code type `inherited` gives a member: where an executable's section
/// header marks the member code and names the architecture, with the
/// measured detector's reading of the same bytes as its second line of
/// evidence; `None` where the header says no such thing.
fn header_code(input: &[u8], inherited: &[Field], types: &[DetectedType]) -> Option<DetectedType> {
    let executable = inherited.iter().any(|f| f.name == "executable" && f.value == FieldValue::Flag(true));
    let architecture = inherited.iter().find(|f| f.name == "architecture").and_then(|f| match &f.value {
        FieldValue::Text(s) => Some(s.clone()),
        _ => None,
    })?;
    if !executable {
        return None;
    }
    let fields: Vec<Field> =
        inherited.iter().filter(|f| matches!(f.name, "architecture" | "bits" | "byte_order" | "executable")).cloned().collect();
    let measured = match types.iter().find(|t| t.name == "code" && t.strength == Strength::Measured) {
        Some(found) => Some(found.clone()),
        None => crate::measured::binary(input).into_iter().find(|t| t.name == "code"),
    };
    let agreement = match measured.as_ref().and_then(|t| t.fields.iter().find(|f| f.name == "architecture")) {
        Some(Field { value: FieldValue::Text(read), .. }) if *read == architecture => {
            "the measured detector reads the same architecture".to_string()
        }
        Some(Field { value: FieldValue::Text(read), .. }) => format!("the measured detector reads it as {read}"),
        Some(_) => "the measured detector reads it as code".to_string(),
        None => format!("the measured detector names no code in its {} bytes", input.len()),
    };
    Some(DetectedType {
        name: "code",
        what: "machine code",
        category: Category::Code,
        strength: Strength::Structure,
        fields,
        evidence: vec!["the executable's section header marks it code".to_string(), agreement],
        lens: None,
        inner: None,
    })
}

/// The codecs the container walks name their streams by, as ffmpeg names
/// them, so a stream's type can carry the name; a stream of any other codec
/// is typed `stream`, its codec in the `encoding` field. `text` is left out,
/// since `text` names text itself.
const STREAM_CODECS: &[&str] = &[
    "rawvideo", "msmpeg4v2", "msmpeg4v3", "mpeg4", "h264", "hevc", "vvc", "cavs", "mjpeg", "vp8", "vp9", "av1", "cinepak", "wmv1", "wmv2", "wmv3", "dvvideo", "indeo3", "indeo4", "indeo5",
    "mpeg1video", "mpeg2video", "ffv1", "huffyuv", "theora", "flv1", "h263", "svq1", "svq3", "flashsv", "flashsv2", "vp6f", "vp6a", "png", "prores", "qtrle", "vc1", "rv40", "vfw", "dirac",
    "pcm", "float", "pcm_u8", "pcm_s16le", "pcm_s16be", "pcm_s24le", "pcm_s24be", "pcm_s32le", "pcm_s32be", "pcm_f32le", "pcm_f32be", "pcm_f64le", "pcm_f64be", "pcm_alaw", "pcm_mulaw",
    "pcm_bluray", "pcm_s302m", "adpcm_ms", "adpcm_ima_wav", "adpcm_ima_qt", "adpcm_swf", "mp1", "mp2", "mp3", "aac", "aac_latm", "ac3", "eac3", "dts", "truehd", "mlp", "alac", "wavpack",
    "tta", "acm", "vorbis", "opus", "flac", "speex", "celt", "nellymoser", "wmav1", "wmav2", "wmapro", "amr_nb", "amr_wb", "ogm_audio", "subrip", "ass", "webvtt", "hdmv_pgs_subtitle",
    "hdmv_text_subtitle", "dvb_subtitle", "dvb_teletext", "dvd_subtitle", "mov_text", "eia_608", "kate", "ogm_text", "skeleton", "private",
];

/// The stream type `inherited` gives a member of a media container: the
/// codec the container's header names, under the kind the header gives the
/// stream, with every field the header carries, at the structure strength;
/// `None` where the header names no stream.
fn header_stream(inherited: &[Field]) -> Option<DetectedType> {
    let text = |name: &str| {
        inherited.iter().find(|f| f.name == name).and_then(|f| match &f.value {
            FieldValue::Text(s) => Some(s.as_str()),
            _ => None,
        })
    };
    let encoding = text("encoding")?;
    let kind = text("kind")?;
    let (category, what) = match kind {
        "video" => (Category::Video, "a video stream a container carries"),
        "audio" => (Category::Audio, "an audio stream a container carries"),
        "subtitle" => (Category::Text, "a subtitle stream a container carries"),
        _ => (Category::Data, "a data stream a container carries"),
    };
    let name = match STREAM_CODECS.iter().find(|c| **c == encoding) {
        Some(codec) => *codec,
        None => "stream",
    };
    Some(DetectedType {
        name,
        what,
        category,
        strength: Strength::Structure,
        fields: inherited.to_vec(),
        evidence: vec![format!("the container's header names the stream {encoding}")],
        lens: None,
        inner: None,
    })
}

/// What bytes are where a decoder or a header says it, so detection does not
/// guess another kind for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LaidOut {
    /// The pixels of a picture.
    Pixels,
    /// The samples of a sound.
    Samples,
}

/// The field with which detection notes what a lens decoded a picture or a
/// sound to: `pixels` or `samples`.
const LAID_OUT_AS: &str = "laid_out_as";

/// What `inherited` says the bytes of a member are: what detection decoded
/// them to, or the raw stream that a media container's header names.
fn laid_out(inherited: &[Field]) -> Option<LaidOut> {
    let text = |name: &str| {
        inherited.iter().find(|f| f.name == name).and_then(|f| match &f.value {
            FieldValue::Text(s) => Some(s.as_str()),
            _ => None,
        })
    };
    match (text(LAID_OUT_AS), text("kind"), text("encoding")) {
        (Some("pixels"), ..) | (_, Some("video"), Some("rawvideo")) => Some(LaidOut::Pixels),
        (Some("samples"), ..) => Some(LaidOut::Samples),
        (_, Some("audio"), Some(encoding)) if encoding.starts_with("pcm") || encoding == "float" => Some(LaidOut::Samples),
        _ => None,
    }
}

/// The type of a database member: the record stream TREX lays a table, an
/// index or the recovered records out as ([`crate::rows`]), which names
/// itself by its magic and its header; the member's fields from the
/// container are carried, and the stream's header is the evidence. Nothing
/// for bytes that are not a record stream, and for a stream whose header does
/// not read, the trace saying why; a note where the system refused the store
/// of the header's pages.
fn record_stream(input: &[u8], inherited: &[Field]) -> Result<DetectedType, Unnamed> {
    if !input.starts_with(crate::rows::MAGIC) {
        return Err(Unnamed::Other);
    }
    let header = match crate::rows::RowsLayout::header_kept_separate(input) {
        Ok(Ok(header)) => header,
        Err(ReadError::Refused { refused, .. }) => return Err(Unnamed::Refused(format!("a record stream's header for which {refused}"))),
        Err(ReadError::Invalid(failed)) => return Err(Unnamed::Refused(format!("a record stream's header the spill store stopped: {failed}"))),
        Ok(Err(why)) => {
            crate::trace::event(format_args!("detect: a record stream's header refused: {why}"));
            return Err(Unnamed::Other);
        }
    };
    let mut fields: Vec<Field> = inherited.to_vec();
    if fields.is_empty() {
        fields.push(Field::text("table", header.table.clone()));
        fields.push(Field::int("rows", header.rows));
    }
    let (what, evidence) = match header.kind {
        crate::rows::StreamKind::Table => ("a database table's rows", format!("the database's schema names it a table of {} columns, and the stream holds {} rows", header.columns.len(), header.rows)),
        crate::rows::StreamKind::Index => ("a database index's entries", format!("the database's schema names it an index, and the stream holds {} entries", header.rows)),
        crate::rows::StreamKind::Free => ("records recovered from a database's free space", format!("the stream has {} records, each with the columns of several tables", header.rows)),
    };
    Ok(DetectedType {
        name: "rows",
        what,
        category: Category::Database,
        strength: Strength::Structure,
        fields,
        evidence: vec![evidence],
        lens: Some("rows"),
        inner: None,
    })
}

/// The type of a MIDI file's events: the event stream TREX lays the file, or
/// one of its tracks, out as ([`crate::events`]), which names itself by its
/// magic and its header; the fields the midi lens or the container carried
/// are kept, and the stream's header is the evidence. `None` for bytes that
/// are not an event stream.
fn event_stream(input: &[u8], inherited: &[Field]) -> Option<DetectedType> {
    if !input.starts_with(crate::events::MAGIC) {
        return None;
    }
    let header = match crate::events::EventsLayout::header(input) {
        Ok(header) => header,
        Err(_bytes_opening_like_a_stream_that_do_not_read) => return None,
    };
    let mut fields: Vec<Field> = inherited.to_vec();
    if fields.is_empty() {
        fields.push(Field::int("format", u64::from(header.format)));
        fields.push(Field::int("tracks", header.tracks.len() as u64));
        fields.push(Field::int("events", header.events));
        if header.track > 0 {
            fields.push(Field::int("track", u64::from(header.track)));
        }
    }
    let what = if header.track > 0 { "the events of one track of a MIDI file" } else { "the events of a MIDI file, its tracks merged by tick" };
    let evidence = format!("an event stream of format {} with {} events over {} tracks", header.format, header.events, header.tracks.len());
    Some(DetectedType {
        name: "events",
        what,
        category: Category::Music,
        strength: Strength::Structure,
        fields,
        evidence: vec![evidence],
        lens: Some("events"),
        inner: None,
    })
}

/// The type of a mesh member, a GLB's primitive or an STL's weld: the
/// vertices and triangles the container's `vertices` and `faces` fields lay
/// out ([`crate::mesh::primitive`]), which the mesh cut reads; the fields are
/// carried, and their layout's agreement with the bytes is the evidence.
/// `None` where the bytes the fields lay out are not a mesh member.
fn mesh_member(input: &[u8], inherited: &[Field]) -> Option<DetectedType> {
    let layout = crate::mesh::member_layout(input, inherited)?;
    Some(DetectedType {
        name: "mesh",
        what: "a mesh's vertices and triangles",
        category: Category::Model,
        strength: Strength::Structure,
        fields: inherited.to_vec(),
        evidence: vec![format!("{} vertices and {} triangles, as the container's fields lay them out, fill the bytes", layout.vertices, layout.faces)],
        lens: Some("mesh"),
        inner: None,
    })
}

/// The unwrap lens detection names for the whole of `input`, where it names
/// one: `text` for text in another encoding or behind a byte order mark,
/// `base64` for a base64 payload, the stronger as [`detect`] ranks them.
/// Every other type names no lens, or names a cut.
#[must_use]
pub fn unwrap_lens(input: &[u8]) -> Option<&'static str> {
    let mut types: Vec<DetectedType> = match declared_type(input) {
        Some(Ok((declared, _))) => vec![declared],
        // The text lens refuses what the declaration names where the bytes
        // do not read as it, as detection notes.
        Some(Err(_the_text_lens_refuses_these_bytes_too)) => Vec::new(),
        None => encoded(input).filter(|(_, extent)| *extent == input.len()).map(|(c, _)| c).into_iter().collect(),
    };
    if is_text(input) {
        types.extend(base64(input, false));
    } else {
        // A gzip header, or a zlib header whose check passes, names its lens
        // from the header alone; the lens reads the stream, or says why not.
        if let Some(gzip) = FORMATS.iter().find(|f| f.name == "gzip")
            && input.starts_with(gzip.magic)
            && matches!((gzip.check)(input), Check::Agrees(..))
        {
            return Some("gzip");
        }
        // Every other format with a lens names it the same way, from a header
        // that agrees.
        for f in FORMATS.iter().filter(|f| f.lens.is_some() && f.at == 0) {
            if input.starts_with(f.magic) && matches!((f.check)(input), Check::Agrees(..)) {
                return f.lens;
            }
        }
        if let (Some(&cmf), Some(&flg)) = (input.first(), input.get(1))
            && cmf & 0x0F == 8
            && cmf >> 4 <= 7
            && (u32::from(cmf) * 256 + u32::from(flg)) % 31 == 0
            && flg & 0x20 == 0
        {
            return Some("zlib");
        }
        // A raw deflate stream has no header: it is named where a whole
        // inflate reads every byte of the input.
        // The question here is yes or no: a whole stream names the lens; a
        // stream that ends before the input does, or none, names nothing,
        // and detection carries the first case as a note.
        if deflate_type(input, false).is_ok_and(|found| found.lens.is_some()) {
            return Some("deflate");
        }
        // A brotli stream has no header either: a whole decode names it.
        if brotli_type(input, false).is_ok_and(|found| found.lens.is_some()) {
            return Some("brotli");
        }
    }
    types.sort_by_key(|c| c.strength);
    types.first().and_then(|c| c.lens)
}

/// A brotli stream that is the whole of `input`, read by a whole decode, the
/// bytes it decodes to detected inside it; `Err` with why where a stream
/// reads but ends before the input does, or where the system refused the
/// reading memory or a spill store, which says nothing about the bytes'
/// type; and with nothing where no stream reads, since what a decode stops
/// on in bytes of another kind is not evidence of their type.
fn brotli_type(input: &[u8], regions: bool) -> Result<DetectedType, Option<String>> {
    if input.is_empty() {
        return Err(None);
    }
    let decoded = match crate::brotli::decode(input) {
        Ok(decoded) => decoded,
        Err(ReadError::Refused { refused, .. }) => return Err(Some(format!("a brotli stream for which {refused}"))),
        Err(ReadError::Invalid(_no_stream)) => return Err(None),
    };
    // A stream of no bytes is not evidence: one byte of many values is the
    // header of an empty last meta-block.
    if decoded.out.bytes.is_empty() {
        return Err(None);
    }
    if decoded.out.consumed != input.len() {
        return Err(Some(format!("a brotli stream at 0 that ends at {}, before the input does", decoded.out.consumed)));
    }
    Ok(DetectedType {
        name: "brotli",
        what: "a brotli stream",
        category: Category::Compressed,
        strength: Strength::Read,
        fields: vec![
            Field::text("method", "brotli"),
            Field::int("window_bits", u64::from(decoded.window_bits)),
            Field::int("meta_blocks", decoded.meta_blocks as u64),
            Field::int("decoded_bytes", decoded.out.bytes.len() as u64),
        ],
        evidence: vec![format!("a whole decode of every byte to {} bytes", decoded.out.bytes.len())],
        lens: Some("brotli"),
        inner: Some(Box::new(detection(&decoded.out.bytes, regions))),
    })
}

/// A raw deflate stream that is the whole of `input`, read by a whole
/// inflate that makes its bytes alone, with no record of the symbols that
/// made them, and the bytes it makes detected inside it; `Err` with why where
/// a stream reads but ends before the input does, or where the system
/// refused the reading memory, which says nothing about the bytes' type;
/// and with nothing where no stream reads, since what an inflate stops on
/// in bytes of another kind is not evidence of their type.
fn deflate_type(input: &[u8], regions: bool) -> Result<DetectedType, Option<String>> {
    if input.is_empty() {
        return Err(None);
    }
    let packed = match crate::inflate::inflate_bytes(input) {
        Ok(packed) => packed,
        Err(crate::inflate::InflateError { at, refused: Some(refused), .. }) => return Err(Some(format!("a deflate stream for which {refused} at byte {at}"))),
        Err(crate::inflate::InflateError { refused: None, .. }) => return Err(None),
    };
    if packed.consumed != input.len() {
        return Err(Some(format!("a deflate stream at 0 that ends at {}, before the input does", packed.consumed)));
    }
    if packed.bytes.is_empty() {
        return Err(None);
    }
    Ok(DetectedType {
        name: "deflate",
        what: "a deflate stream",
        category: Category::Compressed,
        strength: Strength::Read,
        fields: vec![Field::text("method", "deflate"), Field::int("decoded_bytes", packed.bytes.len() as u64)],
        evidence: vec![format!("a whole inflate of every byte to {} bytes", packed.bytes.len())],
        lens: Some("deflate"),
        inner: Some(Box::new(detection(&packed.bytes, regions))),
    })
}

/// What `input` is, with its regions, and inside what each lens unwraps,
/// where `regions` asks for them.
fn detection(input: &[u8], regions: bool) -> Detection {
    detection_with(input, regions, &[])
}

/// [`detection`] with `inherited`, what a container's header says about
/// `input` where it is a member of one.
fn detection_with(input: &[u8], regions: bool, inherited: &[Field]) -> Detection {
    detection_of(input, regions, inherited, true)
}

/// Text whose XML declaration names an encoding beside UTF-8, UTF-16 and
/// UTF-32, and the text its bytes make read as the claim measures them;
/// `Err` with why where the encoding is not one TREX decodes or the bytes do
/// not read as it; none where no such declaration opens the input, or the
/// text is the bytes themselves.
fn declared_type(input: &[u8]) -> Option<Result<(DetectedType, Vec<u8>), String>> {
    let (declaration, reading) = match encoding::declared::read(input)? {
        Ok(read) => read,
        Err(why) => return Some(Err(format!("an XML declaration, and the bytes do not read as it says: {why}"))),
    };
    if reading.decoded.text.as_bytes() == input {
        return None;
    }
    let name = encoding::declared::type_name(reading.encoding);
    let mut evidence = vec![format!("an XML declaration naming {}", declaration.encoding)];
    evidence.extend(reading.evidence);
    let found = DetectedType {
        name,
        what: "text in the encoding its XML declaration claims, where its bytes are valid in it",
        category: Category::Text,
        strength: Strength::Read,
        fields: vec![Field::text("encoding", name), Field::text("declared", declaration.encoding), Field::flag("byte_order_mark", false)],
        evidence,
        lens: Some("text"),
        inner: None,
    };
    Some(Ok((found, reading.decoded.text.into_bytes())))
}

/// [`detection_with`], weighing what an XML declaration at the start of
/// `input` says about its encoding where `weigh_declared`: the text a declared
/// encoding's reading made is UTF-8, and its declaration is not weighed
/// again. While [`keeping_detections`] runs, an input at least [`KEEP_FROM`]
/// long is detected once: when the same bytes come again under the same
/// settings, the detection kept the first time is the answer.
fn detection_of(input: &[u8], regions: bool, inherited: &[Field], weigh_declared: bool) -> Detection {
    if input.len() < KEEP_FROM || !keeps_detections() {
        return detection_made(input, regions, inherited, weigh_declared);
    }
    let made = Made { key: crate::lattice::ContentKey::of(input), regions, inherited: inherited.to_vec(), weigh_declared };
    if let Some(kept) = kept_detection(&made) {
        return kept;
    }
    let found = detection_made(input, regions, inherited, weigh_declared);
    keep_detection(made, found.clone());
    found
}

/// What `input` is, made from its bytes: its spectral field and every reading
/// [`detection_over`] takes, as [`detection_of`] describes. Where the system
/// refuses the memory for the spectral field, detection reads on without it
/// and notes the reading not made, as it notes a reading the spill store
/// stopped: the structure then carries no texture and no period.
fn detection_made(input: &[u8], regions: bool, inherited: &[Field], weigh_declared: bool) -> Detection {
    match crate::spectral::analyze_refusing(input) {
        Ok(field) => detection_over(input, &field, &Readings::Bytes, regions, inherited, weigh_declared, Vec::new()),
        Err(refused) => detection_over(input, &field_not_read(input.len()), &Readings::Bytes, regions, inherited, weigh_declared, field_refused(&refused)),
    }
}

/// The spectral field detection reads where the system refuses the room for
/// one over `len` bytes: no frames, so the structure carries no texture and
/// no period.
fn field_not_read(len: usize) -> crate::spectral::SpectralField {
    let hop = crate::spectral::SpectralConfig::default().hop;
    crate::spectral::SpectralField { len, hop, ..crate::spectral::SpectralField::default() }
}

/// The note detection makes where the system refuses the spectral field.
fn field_refused(refused: &crate::spill::Refused) -> Vec<String> {
    vec![format!("the texture and period reading was not made: {refused}")]
}

/// An input at least this long is detected once while [`keeping_detections`]
/// runs; a shorter one costs less to detect again than its key costs to make.
const KEEP_FROM: usize = LONG_SPAN;

/// How many detections are kept at once, the oldest let go first: enough for
/// a file and the members a walk hands over after it, which can decode the
/// same bytes again.
const KEPT_DETECTIONS: usize = 8;

/// What a kept detection was made of: its input, by the key of its bytes, and
/// what else the detection read.
#[derive(PartialEq)]
struct Made {
    key: crate::lattice::ContentKey,
    regions: bool,
    inherited: Vec<Field>,
    weigh_declared: bool,
}

thread_local! {
    /// The detections kept on this thread while [`keeping_detections`] runs,
    /// the oldest first; `None` outside a run.
    static KEPT: std::cell::RefCell<Option<std::collections::VecDeque<(Made, Detection)>>> = const { std::cell::RefCell::new(None) };
}

/// Runs `walk`, keeping on this thread the detections it makes of inputs of
/// 64 KiB or more, so the same bytes coming again under the same
/// settings are detected once: a preview that a file's region, a container
/// member of the file and that member's region each decode. A run inside
/// another keeps what the outer run keeps, and the outermost run lets every
/// detection go when it ends, so what one call or one walk keeps never
/// answers another.
pub fn keeping_detections<R>(walk: impl FnOnce() -> R) -> R {
    /// Lets the kept detections go when dropped, at the end of the outermost
    /// run or as a panic leaves it.
    struct LetGo;
    impl Drop for LetGo {
        fn drop(&mut self) {
            KEPT.with(|kept| *kept.borrow_mut() = None);
        }
    }
    let outermost = KEPT.with(|kept| {
        let mut kept = kept.borrow_mut();
        let starts = kept.is_none();
        if starts {
            *kept = Some(std::collections::VecDeque::new());
        }
        starts
    });
    // Made only for the outermost run: a guard made in an inner run would be
    // dropped there and let the outer run's detections go.
    let let_go = if outermost { Some(LetGo) } else { None };
    let answer = walk();
    drop(let_go);
    answer
}

/// Whether a run of [`keeping_detections`] is under way on this thread.
fn keeps_detections() -> bool {
    KEPT.with(|kept| kept.borrow().is_some())
}

/// The detection kept for `made`, where one is.
fn kept_detection(made: &Made) -> Option<Detection> {
    KEPT.with(|kept| kept.borrow().as_ref()?.iter().find(|(had, _found)| had == made).map(|(_had, found)| found.clone()))
}

/// Keeps `found` as the detection of `made`, letting the oldest go once
/// [`KEPT_DETECTIONS`] are kept.
fn keep_detection(made: Made, found: Detection) {
    KEPT.with(|kept| {
        if let Some(kept) = kept.borrow_mut().as_mut() {
            if kept.len() == KEPT_DETECTIONS {
                drop(kept.pop_front());
            }
            kept.push_back((made, found));
        }
    });
}

/// A span of the input at least this long reads whether its bytes are UTF-8
/// and its lines from the pyramids of the input's lattice, each made across
/// the cores on the first ask and read in a few joins after it, and its byte
/// counts from the detection's [`BlockCounts`].
const LONG_SPAN: usize = 1 << 16;

/// The bytes each reading of [`BlockCounts`] counts: [`LONG_SPAN`], so a span
/// long enough to read from it covers a whole block or reaches into two.
const COUNTS_BLOCK: usize = LONG_SPAN;

/// What counting the bytes of one block of [`COUNTS_BLOCK`] takes, in
/// nanoseconds: 18 to 34 thousand as measured across the cores over code, logs,
/// prose and packed files of 1 MB to 16 MB.
const COUNTS_BLOCK_NS: usize = 25_000;

/// The count of each byte value in each whole block of [`COUNTS_BLOCK`]
/// bytes, as a pyramid, so a span's counts are its whole blocks' joined
/// between the counts of the bytes at its two ends.
struct BlockCounts {
    pyramid: crate::lattice::Pyramid<crate::lattice::ByteCounts>,
}

impl BlockCounts {
    /// The counts of `bytes`, its blocks counted across the cores.
    fn of(bytes: &[u8]) -> BlockCounts {
        use crate::lattice::{Cut, Monoid};
        let mut first = vec![crate::lattice::ByteCounts::identity(); bytes.len() / COUNTS_BLOCK];
        let plan = crate::filled::plan_taking(first.len(), COUNTS_BLOCK_NS);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut first, 1, |base, readings| {
            for (k, reading) in readings.iter_mut().enumerate() {
                let at = (base + k) * COUNTS_BLOCK;
                *reading = crate::lattice::ByteCounts::of(&bytes[at..at + COUNTS_BLOCK]);
            }
        });
        BlockCounts { pyramid: crate::lattice::Pyramid::over(first) }
    }

    /// The counts of `span`, the bytes that start `at` bytes into the input.
    fn span(&self, span: &[u8], at: usize) -> crate::lattice::ByteCounts {
        use crate::lattice::{Cut, Monoid};
        let end = at + span.len();
        let lo = at.div_ceil(COUNTS_BLOCK);
        let hi = (end / COUNTS_BLOCK).min(self.pyramid.chunks());
        if lo >= hi {
            return crate::lattice::ByteCounts::of(span);
        }
        let head = crate::lattice::ByteCounts::of(&span[..lo * COUNTS_BLOCK - at]);
        let tail = crate::lattice::ByteCounts::of(&span[hi * COUNTS_BLOCK - at..]);
        head.join(&self.pyramid.run(lo, hi)).join(&tail)
    }
}

/// What a detection reads its input's spans and its lex from.
enum Readings<'r, 'i, 'b> {
    /// The bytes alone.
    Bytes,
    /// An input's lattice, which keeps what is read, and the block counts this
    /// detection makes of the input on its first long span.
    Kept(&'r crate::lattice::Read<'i, 'b>, &'r crate::set_once::SetOnce<BlockCounts>),
}

impl Readings<'_, '_, '_> {
    /// The read of the input's lattice, where `span` is long enough to read from
    /// its pyramids.
    fn for_span(&self, span: &[u8]) -> Option<&crate::lattice::Read<'_, '_>> {
        match self {
            Readings::Kept(read, _) if span.len() >= LONG_SPAN => Some(*read),
            _ => None,
        }
    }

    /// The byte counts of `span`, which starts at `start`, from the block
    /// counts, where `span` is long enough to read from them.
    fn counts(&self, span: &[u8], start: usize) -> Option<crate::lattice::ByteCounts> {
        match self {
            Readings::Kept(read, blocks) if span.len() >= LONG_SPAN => Some(blocks.get_or_build(|| BlockCounts::of(read.bytes())).span(span, start)),
            _ => None,
        }
    }

    /// Whether `span`, which starts at `start`, is text, as [`is_text`] reads it.
    fn is_text(&self, span: &[u8], start: usize) -> bool {
        match self.for_span(span) {
            Some(read) => read.utf8().span(span, start).whole() && self.counts(span, start).is_some_and(|counts| counts.text_by_controls()),
            None => is_text(span),
        }
    }

    /// The fields of `span`'s lines, which starts at `start`, as [`line_fields`]
    /// reads them.
    fn line_fields(&self, span: &[u8], start: usize) -> [Field; 2] {
        match self.for_span(span) {
            Some(read) => {
                let ends = read.line_ends().span(span, start);
                [Field::int("lines", ends.lines()), Field::text("line_ending", ends.ending())]
            }
            None => line_fields(span),
        }
    }

    /// The entropy of `span`, which starts at `start`, as
    /// [`crate::decoded::entropy`] reads it.
    fn entropy(&self, span: &[u8], start: usize) -> f64 {
        match self.counts(span, start) {
            Some(counts) => counts.entropy(),
            None => crate::decoded::entropy(span),
        }
    }

    /// The regions inside text, over the input's lex. Through a lattice, the
    /// lex it keeps; else, where a token a byte fits the memory the process
    /// can take now, the lattice's lex, made and kept as a read keeps it.
    /// Otherwise, and over bytes, the lex written to a store, in memory or
    /// spilled as its size decides.
    ///
    /// # Errors
    ///
    /// A store the system would not make, write or read, or a `TREX_SPILL`
    /// value it does not take.
    fn text_regions(&self, input: &[u8], types: &[DetectedType]) -> Result<Vec<DetectedRegion>, String> {
        let place = crate::spill::Placement::Measured;
        if let Readings::Kept(read, _) = self {
            if let Some(kept) = read.kept_tokens() {
                return Ok(text_regions(input, kept, types));
            }
            let most = (input.len() as u64).saturating_mul(size_of::<Token>() as u64);
            if place.holds(most)? {
                return Ok(text_regions(input, read.tokens(), types));
            }
        }
        let tokens = crate::lexer::lex_stored_as::<crate::lexer::Standard>(input, &crate::custom::ShapeSet::new(), &place)?;
        Ok(text_regions(input, tokens.as_slice(), types))
    }
}

/// What `input` is, as [`detect`] reads it: the same detection. Through an
/// [`Input`](crate::lattice::Input) its spectral field, its lex, and whether
/// each long span's bytes are UTF-8 with its lines, are read through the
/// input's lattice and kept there, so a second detection of the input spends
/// nothing on them; the byte counts a long span's text and entropy read are
/// made once a detection, a count of each byte value for each 64 KiB block.
/// Where the system refuses the memory for the spectral field, nothing of it
/// is kept, and detection reads on without it and notes the reading not
/// made, as it does over bytes. Where no lex is kept and a token a byte of
/// the input does not fit the memory the process can take now, the lex the
/// regions are read over is written to a store for this detection alone, in
/// memory or spilled.
///
/// # Panics
///
/// On an input past 4 GiB, which a detection's lex cannot place.
#[must_use]
pub fn detect_in(input: &(impl crate::lattice::AsInput + ?Sized)) -> Detection {
    use crate::lattice::input::sealed::{Given, Token};

    match crate::lattice::AsInput::given(input, Token(())) {
        Given::Bytes(bytes) => {
            within_detection_reach(bytes.len(), "detect_in");
            detect(bytes)
        }
        Given::Input(input) => keeping_detections(|| {
            let read = input.read();
            within_detection_reach(read.bytes().len(), "detect_in");
            let blocks = crate::set_once::SetOnce::new();
            match read.spectral_field_refusing() {
                Ok(field) => detection_over(read.bytes(), field, &Readings::Kept(&read, &blocks), true, &[], true, Vec::new()),
                Err(refused) => {
                    let field = field_not_read(read.bytes().len());
                    detection_over(read.bytes(), &field, &Readings::Kept(&read, &blocks), true, &[], true, field_refused(&refused))
                }
            }
        }),
    }
}

/// What a detector of a stream or a text says where it names no type.
enum Unnamed {
    /// The bytes are of another kind, which is nothing to note.
    Other,
    /// The bytes look like the type and do not read as it, with why.
    Note(String),
    /// The reading could not be made, with why: what the system refused it,
    /// or a setting or a count of the spill store; this says nothing about
    /// the bytes' type.
    Refused(String),
}

/// Puts what a detector `found` among `types`, or its note among `notes`;
/// whether its reading could not be made.
fn weighed(found: Result<DetectedType, Unnamed>, types: &mut Vec<DetectedType>, notes: &mut Vec<String>) -> bool {
    match found {
        Ok(found) => types.push(found),
        Err(Unnamed::Other) => {}
        Err(Unnamed::Note(note)) => notes.push(note),
        Err(Unnamed::Refused(note)) => {
            notes.push(note);
            return true;
        }
    }
    false
}

/// [`detection_of`], over `field`, the spectral field of `input`, reading its
/// spans and its lex from `readings`, `noted` the readings the caller could
/// not make, which the structure's evidence names first.
fn detection_over(input: &[u8], field: &crate::spectral::SpectralField, readings: &Readings<'_, '_, '_>, regions: bool, inherited: &[Field], weigh_declared: bool, noted: Vec<String>) -> Detection {
    let BeforeStructure { mut types, openings, mut found, text, mut notes } = named_types(input, readings, regions, inherited, weigh_declared, noted, true);
    // A format that opens the input and says how far it runs is the first
    // region where the input runs on past it.
    if regions
        && let Some(first) = types.first()
        && let Some((_, Some(extent))) = openings.iter().find(|(t, _)| t.name == first.name && t.what == first.what)
        && *extent < input.len()
    {
        found.push(DetectedRegion { start: 0, end: *extent, types: vec![first.clone()], regions: Vec::new() });
    }
    let inside = match (regions && text).then(|| readings.text_regions(input, &types)) {
        Some(Ok(inside)) => inside,
        Some(Err(why)) => {
            notes.push(format!("the regions inside the text were not read: {why}"));
            Vec::new()
        }
        None => Vec::new(),
    };
    types.push(structure(input, field, readings, 0, input.len(), text, notes));
    let regions = if regions {
        found.extend(if text { inside } else { binary_regions(input, &types) });
        partition(found, input, field, readings)
    } else {
        Vec::new()
    };
    Detection { len: input.len(), types, regions }
}

/// What [`detection_over`] reads of an input before its structure.
struct BeforeStructure {
    /// The types it names, in the order it gives them.
    types: Vec<DetectedType>,
    /// The formats that open the input, each with how far it says it runs.
    openings: Vec<(DetectedType, Option<usize>)>,
    /// The regions found so far.
    found: Vec<DetectedRegion>,
    /// Whether the input is text.
    text: bool,
    /// The readings that pointed to a format and did not hold, and the
    /// readings not made.
    notes: Vec<String>,
}

/// The types [`detection_over`] names for `input` before its structure,
/// and what else it reads on the way, as [`BeforeStructure`] says, with
/// `noted` the notes it starts from; `log_test` says whether a text no
/// format claims is read for a log, as [`crate::measured::text`] reads one,
/// which a caller that has made that test itself leaves out.
fn named_types(input: &[u8], readings: &Readings<'_, '_, '_>, regions: bool, inherited: &[Field], weigh_declared: bool, noted: Vec<String>, log_test: bool) -> BeforeStructure {
    let laid_out = laid_out(inherited);
    let text = laid_out.is_none() && readings.is_text(input, 0);
    let openings: Vec<(DetectedType, Option<usize>)> = FORMATS.iter().filter_map(|f| opening(f, input, text, regions)).collect();
    let mut types: Vec<DetectedType> = openings.iter().map(|(t, _)| t.clone()).collect();
    let mut notes: Vec<String> = noted;
    if !text {
        match zlib_type(input, regions) {
            Ok(found) => types.push(found),
            Err(Some(note)) => notes.push(note),
            Err(None) => {}
        }
        types.extend(binary_stl(input));
    }
    // A deflate and a brotli stream have no header, and a few pixels or
    // samples can read as a whole one.
    if !text && laid_out.is_none() {
        match deflate_type(input, regions) {
            Ok(found) => types.push(found),
            Err(Some(note)) => notes.push(note),
            Err(None) => {}
        }
        match brotli_type(input, regions) {
            Ok(found) => types.push(found),
            Err(Some(note)) => notes.push(note),
            Err(None) => {}
        }
    }
    let mut found: Vec<DetectedRegion> = Vec::new();
    match weigh_declared.then(|| declared_type(input)).flatten() {
        Some(Ok((declared, made))) => {
            let inner = Some(Box::new(detection_of(&made, regions, &[], false)));
            types.push(DetectedType { inner, ..declared });
        }
        Some(Err(note)) => notes.push(note),
        None => {
            if let Some((mut marked, extent)) = encoded(input) {
                let text = encoding::text_of(&input[..extent]);
                // A declaration naming another kind of encoding is read
                // against, and the evidence says so.
                let (read_as, mark) = encoding::read_as(input);
                marked.evidence.extend(encoding::declared::against(&text, read_as, mark > 0));
                let inner = Some(Box::new(detection_of(&text, regions, &[], false)));
                let marked = DetectedType { inner, ..marked };
                if extent == input.len() {
                    types.push(marked);
                } else if regions {
                    found.push(DetectedRegion { start: 0, end: extent, types: vec![marked], regions: Vec::new() });
                }
            }
        }
    }
    if text {
        types.extend(svg(input));
        // A glTF document leads the JSON it is written as.
        types.extend(gltf_type(input));
        types.extend(json(input));
        let lines_refused = weighed(json_lines(input), &mut types, &mut notes);
        let xml_refused = weighed(xml_type(input, weigh_declared), &mut types, &mut notes);
        // Text a JSON or an XML reading takes is theirs, and a refusal by the
        // system of either says nothing about the text, which is not weighed;
        // any other is weighed as YAML.
        if !lines_refused && !xml_refused && !types.iter().any(|t| matches!(t.name, "json" | "jsonl" | "xml")) {
            weighed(yaml_type(input), &mut types, &mut notes);
        }
        match table(input) {
            Ok(found) => types.extend(found),
            Err(why) => notes.push(format!("the bytes were not read as a table: {why}")),
        }
        types.extend(base64(input, regions));
    }
    // The registry's formats, under TREX's own detectors: a format one of
    // them read gains the registry's PUID and MIME type and the evidence of
    // the registry's match, the detector's own `name` and `version` fields
    // keeping their meanings; a format whose header one of them refuted is
    // not brought back by the registry's signature for it, unless every
    // byte outside the signature is zero, a header that says nothing and so
    // refutes nothing; a format only the registry names is a type of its
    // own, before a type the registry gives it priority over, a Word
    // document before the ZIP archive it is packed as.
    let refuted: Vec<&'static str> = FORMATS.iter().filter(|f| refutes(f, input, text)).map(|f| f.name).collect();
    let (named, registry_notes) = crate::pronom::types(input);
    notes.extend(registry_notes);
    // The formats an XML document is written as, which lead the document:
    // the svg drawing, and every format the registry names for bytes that
    // read as XML, the registry's own XML formats aside.
    let mut in_xml: Vec<&'static str> = vec!["svg"];
    in_xml.extend(named.iter().map(|n| n.kind.name).filter(|&name| name != "xml"));
    // The formats the registry names for bytes that read as YAML, which lead
    // the stream as a format written in XML leads its document.
    let in_yaml: Vec<&'static str> = named.iter().map(|n| n.kind.name).filter(|&name| name != "yaml").collect();
    for crate::pronom::Named { kind: mut found, over, runs } in named {
        if let Some(own) = types.iter_mut().find(|t| t.name == found.name && t.fields.iter().all(|f| f.name != "puid")) {
            own.fields.extend(found.fields.into_iter().filter(|f| matches!(f.name, "puid" | "mime")));
            own.evidence.extend(found.evidence);
            continue;
        }
        if refuted.contains(&found.name) {
            if !crate::pronom::bare(input, &runs) {
                notes.push(format!("a PRONOM signature for {}, which the header refutes", found.name));
                continue;
            }
            found.evidence.push("every byte outside the signature is zero".to_string());
        }
        // A type TREX's own detector names keeps that detector's category
        // whichever detector read it, so `xz` is compressed whether the
        // detector or the registry read the file; a name the detectors give
        // two categories, `ogg` and `mp4`, keeps the registry's.
        let mut categories = FORMATS.iter().filter(|f| f.name == found.name).map(|f| f.category);
        if let Some(first) = categories.next()
            && categories.all(|c| c == first)
        {
            found.category = first;
        }
        if let Some((_, category)) = STRUCTURE_NAMES.iter().find(|(name, _)| *name == found.name) {
            found.category = *category;
        }
        // An ISO base media file is audio or video by its brand, as TREX's
        // own detector reads one; a QuickTime movie with no brand is video.
        if found.name == "mp4" {
            found.category = if matches!(mp4_audio_check(input), Check::Agrees(..)) { Category::Audio } else { Category::Video };
        }
        if let Some(at) = types.iter().position(|t| over.contains(&t.name)) {
            types.insert(at, found);
        } else {
            types.push(found);
        }
    }
    // A category is found by signature where there is one, and by
    // measurement where there is none. Pixels and samples are measured as
    // what they are.
    if types.is_empty() {
        if !text {
            match laid_out {
                Some(LaidOut::Pixels) => types.extend(crate::measured::pixels(input)),
                Some(LaidOut::Samples) => types.extend(crate::measured::pcm(input)),
                None => types.extend(crate::measured::binary(input)),
            }
        } else if log_test {
            match crate::measured::text(input) {
                Ok(found) => types.extend(found),
                Err(why) => notes.push(format!("the lines were not read as a log: {why}")),
            }
        }
    }
    if let Some(code) = header_code(input, inherited, &types) {
        types.push(code);
    }
    weighed(record_stream(input, inherited), &mut types, &mut notes);
    if let Some(events) = event_stream(input, inherited) {
        types.push(events);
    }
    types.extend(mesh_member(input, inherited));
    types.sort_by_key(|c| c.strength);
    // A format written in XML, an svg drawing or a page of XHTML, leads the
    // XML document it is written as, however fully the document reads, as a
    // format the registry gives priority over another leads it.
    if let Some(at) = types.iter().position(|t| t.name == "xml")
        && let Some(last) = types.iter().rposition(|t| in_xml.contains(&t.name))
        && last > at
    {
        let document = types.remove(at);
        types.insert(last, document);
    }
    if let Some(at) = types.iter().position(|t| t.name == "yaml")
        && let Some(last) = types.iter().rposition(|t| in_yaml.contains(&t.name))
        && last > at
    {
        let stream = types.remove(at);
        types.insert(last, stream);
    }
    // A stream a media container's header names leads its member's types,
    // whatever the signatures found in its bytes say after it: the header
    // is the authority on what the stream is.
    if let Some(stream) = header_stream(inherited) {
        types.insert(0, stream);
    }
    BeforeStructure { types, openings, found, text, notes }
}

/// `found` as a partition of `input`: the regions in order, each inside the
/// earlier one that holds it, and between them the bytes as their structure
/// says; empty where the whole input is one region holding no other.
fn partition(mut found: Vec<DetectedRegion>, input: &[u8], field: &crate::spectral::SpectralField, readings: &Readings<'_, '_, '_>) -> Vec<DetectedRegion> {
    found.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
    let mut top: Vec<DetectedRegion> = Vec::new();
    for region in found {
        match top.last_mut() {
            // A region that starts inside the last one is inside it, or runs
            // past its end; a region is in one place, so that one is left.
            Some(last) if region.start < last.end => {
                if region.end <= last.end {
                    nest(last, region);
                }
            }
            _ => top.push(region),
        }
    }
    let mut out = Vec::with_capacity(top.len() * 2 + 1);
    let mut at = 0;
    for region in top {
        if region.start > at {
            out.push(gap(input, field, readings, at, region.start));
        }
        at = region.end;
        out.push(region);
    }
    if at < input.len() {
        out.push(gap(input, field, readings, at, input.len()));
    }
    if out.len() == 1 && out[0].regions.is_empty() {
        return Vec::new();
    }
    out
}

/// `region` goes inside `holder`, inside the last of its regions where that
/// one holds it.
fn nest(holder: &mut DetectedRegion, region: DetectedRegion) {
    match holder.regions.last_mut() {
        Some(last) if region.start < last.end => {
            if region.end <= last.end {
                nest(last, region);
            }
        }
        _ => holder.regions.push(region),
    }
}

/// The bytes between two regions, as their structure says: text or binary
/// data.
fn gap(input: &[u8], field: &crate::spectral::SpectralField, readings: &Readings<'_, '_, '_>, start: usize, end: usize) -> DetectedRegion {
    let text = readings.is_text(&input[start..end], start);
    DetectedRegion { start, end, types: vec![structure(input, field, readings, start, end, text, Vec::new())], regions: Vec::new() }
}

impl Detection {
    /// The lines `trex detect` prints: one per type of the whole input, as
    /// `[0..len] category/name (strength) field=value ...: evidence, ...;
    /// lens L`, then one per type of each region in order, the regions
    /// inside a region indented two spaces under it, and under a type a
    /// lens unwraps, the lines of what it unwraps into, indented four
    /// spaces.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        for c in &self.types {
            c.lines_into("", 0, self.len, &mut out);
        }
        for r in &self.regions {
            r.lines_into("", &mut out);
        }
        out
    }

    /// The detection as one JSON object: `len`, `types` and `regions`. A type
    /// carries `name`, `what`, `category`, `strength`, `fields`, an object of
    /// its fields, `evidence`, `lens` and `inner`, the detection of what its
    /// lens unwraps into, `null` where there is none, and a region carries
    /// `start`, `end`, `types` and `regions`, the regions inside it.
    #[must_use]
    pub fn json(&self) -> String {
        let types: Vec<String> = self.types.iter().map(DetectedType::json).collect();
        let regions: Vec<String> = self.regions.iter().map(DetectedRegion::json).collect();
        format!("{{\"len\":{},\"types\":[{}],\"regions\":[{}]}}", self.len, types.join(","), regions.join(","))
    }
}

impl DetectedType {
    fn lines_into(&self, indent: &str, start: usize, end: usize, out: &mut Vec<String>) {
        let mut line = format!("{indent}[{start}..{end}] {}/{} ({})", self.category.label(), self.name, self.strength.label());
        for field in &self.fields {
            line.push(' ');
            line.push_str(&field.shown());
        }
        if !self.evidence.is_empty() {
            line.push_str(": ");
            line.push_str(&self.evidence.join(", "));
        }
        if let Some(lens) = self.lens {
            line.push_str("; lens ");
            line.push_str(lens);
        }
        out.push(line);
        if let Some(inner) = &self.inner {
            out.extend(inner.lines().into_iter().map(|l| format!("{indent}    {l}")));
        }
    }

    fn json(&self) -> String {
        let evidence: Vec<String> =
            self.evidence.iter().map(|e| format!("\"{}\"", crate::report::json_escape(e))).collect();
        let fields: Vec<String> = self.fields.iter().map(Field::json).collect();
        let lens = self.lens.map_or_else(|| "null".to_string(), |l| format!("\"{l}\""));
        let inner = self.inner.as_ref().map_or_else(|| "null".to_string(), |d| d.json());
        format!(
            "{{\"name\":\"{}\",\"what\":\"{}\",\"category\":\"{}\",\"strength\":\"{}\",\"fields\":{{{}}},\"evidence\":[{}],\"lens\":{lens},\"inner\":{inner}}}",
            self.name,
            crate::report::json_escape(self.what),
            self.category.label(),
            self.strength.label(),
            fields.join(","),
            evidence.join(",")
        )
    }
}

/// Whether `bytes` are text: well-formed UTF-8 that reads as text by the
/// foreign control bytes in it, as [`crate::measured::text_by_controls`]
/// weighs them.
pub(crate) fn is_text(bytes: &[u8]) -> bool {
    crate::utf8_simd::is_utf8(bytes) && crate::measured::text_by_controls(bytes)
}

/// What a header field says about a signature, read from the format's start.
enum Check {
    /// A field agrees: its name, and its offset from the format's start.
    Agrees(&'static str, usize),
    /// A field disagrees, so the signature is a coincidence.
    Refutes,
}

/// A format a fixed run of bytes opens.
struct Format {
    name: &'static str,
    what: &'static str,
    category: Category,
    /// The signature's offset from the format's start.
    at: usize,
    magic: &'static [u8],
    /// Whether the format's bytes are never text, so a text input is not
    /// read for it.
    binary: bool,
    /// What the header fields say, given the bytes from the format's start.
    check: fn(&[u8]) -> Check,
    /// How many bytes the format runs to, where its header or its structure
    /// says, given the bytes from the format's start.
    extent: fn(&[u8]) -> Option<usize>,
    /// What the header says about the bytes, given the bytes from the
    /// format's start.
    fields: fn(&[u8]) -> Vec<Field>,
    /// The unwrap lens that decodes the format's bytes, where TREX has one;
    /// detection reads through it for what they decode to and how far the
    /// format runs.
    lens: Option<&'static str>,
}

/// The formats a signature opens, in the order a detection lists them.
const FORMATS: &[Format] = &[
    Format { name: "png", what: "a PNG image", category: Category::Image, at: 0, magic: b"\x89PNG\r\n\x1a\n", binary: true, check: png_check, extent: png_extent, fields: png_fields, lens: Some("png") },
    Format { name: "gif", what: "a GIF image", category: Category::Image, at: 0, magic: b"GIF8", binary: true, check: gif_check, extent: crate::gif::extent, fields: gif_fields, lens: Some("gif") },
    Format { name: "jpeg", what: "a JPEG image", category: Category::Image, at: 0, magic: b"\xFF\xD8\xFF", binary: true, check: jpeg_check, extent: crate::jpeg::extent, fields: jpeg_fields, lens: Some("jpeg") },
    Format { name: "bmp", what: "a BMP image", category: Category::Image, at: 0, magic: b"BM", binary: true, check: bmp_check, extent: bmp_extent, fields: bmp_fields, lens: Some("bmp") },
    Format { name: "webp", what: "a WebP image", category: Category::Image, at: 0, magic: b"RIFF", binary: true, check: webp_check, extent: riff_extent, fields: webp_fields, lens: None },
    Format { name: "wav", what: "WAV audio", category: Category::Audio, at: 0, magic: b"RIFF", binary: true, check: wav_check, extent: riff_extent, fields: wav_fields, lens: Some("wav") },
    Format { name: "flac", what: "FLAC audio", category: Category::Audio, at: 0, magic: b"fLaC", binary: true, check: flac_check, extent: unstated, fields: flac_fields, lens: Some("flac") },
    Format { name: "flac", what: "FLAC audio", category: Category::Audio, at: 0, magic: b"ID3", binary: true, check: tagged_flac_check, extent: unstated, fields: tagged_flac_fields, lens: Some("flac") },
    Format { name: "mp3", what: "an MPEG audio stream", category: Category::Audio, at: 0, magic: b"ID3", binary: true, check: mp3_check, extent: unstated, fields: mpeg_audio_fields, lens: None },
    Format { name: "mp3", what: "an MPEG audio stream", category: Category::Audio, at: 0, magic: b"\xFF", binary: true, check: mp3_check, extent: unstated, fields: mpeg_audio_fields, lens: None },
    Format { name: "mp2", what: "an MPEG audio stream, layer II", category: Category::Audio, at: 0, magic: b"ID3", binary: true, check: mp2_check, extent: unstated, fields: mpeg_audio_fields, lens: None },
    Format { name: "mp2", what: "an MPEG audio stream, layer II", category: Category::Audio, at: 0, magic: b"\xFF", binary: true, check: mp2_check, extent: unstated, fields: mpeg_audio_fields, lens: None },
    Format { name: "mp1", what: "an MPEG audio stream, layer I", category: Category::Audio, at: 0, magic: b"ID3", binary: true, check: mp1_check, extent: unstated, fields: mpeg_audio_fields, lens: None },
    Format { name: "mp1", what: "an MPEG audio stream, layer I", category: Category::Audio, at: 0, magic: b"\xFF", binary: true, check: mp1_check, extent: unstated, fields: mpeg_audio_fields, lens: None },
    Format { name: "mkv", what: "a Matroska file", category: Category::Video, at: 0, magic: b"\x1A\x45\xDF\xA3", binary: true, check: mkv_check, extent: crate::ebml::extent, fields: crate::ebml::fields, lens: None },
    Format { name: "webm", what: "a WebM file", category: Category::Video, at: 0, magic: b"\x1A\x45\xDF\xA3", binary: true, check: webm_check, extent: crate::ebml::extent, fields: crate::ebml::fields, lens: None },
    Format { name: "avi", what: "an AVI movie", category: Category::Video, at: 0, magic: b"RIFF", binary: true, check: avi_check, extent: riff_extent, fields: crate::avi::fields, lens: None },
    Format { name: "flv", what: "a Flash Video file", category: Category::Video, at: 0, magic: b"FLV", binary: true, check: flv_check, extent: unstated, fields: crate::flv::fields, lens: None },
    Format { name: "mpegts", what: "an MPEG transport stream", category: Category::Video, at: 0, magic: b"\x47", binary: true, check: mpegts_check, extent: unstated, fields: crate::mpegts::fields, lens: None },
    Format { name: "mpegts", what: "an MPEG transport stream", category: Category::Video, at: 4, magic: b"\x47", binary: true, check: mpegts_timed_check, extent: unstated, fields: crate::mpegts::fields, lens: None },
    Format { name: "ogg", what: "an Ogg video stream", category: Category::Video, at: 0, magic: b"OggS", binary: true, check: ogg_video_check, extent: unstated, fields: crate::ogg::fields, lens: None },
    Format { name: "ogg", what: "an Ogg stream", category: Category::Audio, at: 0, magic: b"OggS", binary: true, check: ogg_check, extent: unstated, fields: crate::ogg::fields, lens: None },
    Format { name: "midi", what: "a MIDI file", category: Category::Music, at: 0, magic: b"MThd", binary: true, check: midi_check, extent: midi_extent, fields: midi_fields, lens: Some("midi") },
    Format { name: "rmi", what: "a RIFF MIDI file", category: Category::Music, at: 0, magic: b"RIFF", binary: true, check: rmi_check, extent: riff_extent, fields: rmi_fields, lens: Some("rmi") },
    Format { name: "pdf", what: "a PDF document", category: Category::Document, at: 0, magic: b"%PDF-", binary: false, check: pdf_check, extent: pdf_extent, fields: pdf_fields, lens: None },
    Format { name: "zip", what: "a ZIP archive", category: Category::Archive, at: 0, magic: b"PK\x03\x04", binary: true, check: zip_check, extent: zip_extent, fields: zip_fields, lens: None },
    Format { name: "zip", what: "a ZIP archive", category: Category::Archive, at: 0, magic: b"PK\x05\x06", binary: true, check: zip_empty_check, extent: zip_extent, fields: zip_empty_fields, lens: None },
    Format { name: "zip", what: "a ZIP archive", category: Category::Archive, at: 0, magic: b"PK\x07\x08", binary: true, check: zip_spanned_check, extent: zip_extent, fields: zip_spanned_fields, lens: None },
    Format { name: "cfb", what: "a Compound File", category: Category::Archive, at: 0, magic: b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1", binary: true, check: cfb_check, extent: cfb_extent, fields: cfb_fields, lens: None },
    Format { name: "gzip", what: "a gzip stream", category: Category::Compressed, at: 0, magic: b"\x1F\x8B", binary: true, check: gzip_check, extent: unstated, fields: gzip_fields, lens: Some("gzip") },
    Format { name: "bzip2", what: "a bzip2 stream", category: Category::Compressed, at: 0, magic: b"BZh", binary: true, check: bzip2_check, extent: unstated, fields: bzip2_fields, lens: Some("bzip2") },
    Format { name: "xz", what: "an xz stream", category: Category::Compressed, at: 0, magic: b"\xFD7zXZ\x00", binary: true, check: xz_check, extent: unstated, fields: xz_fields, lens: Some("xz") },
    Format { name: "7z", what: "a 7z archive", category: Category::Archive, at: 0, magic: b"7z\xBC\xAF\x27\x1C", binary: true, check: sevenzip_check, extent: crate::sevenzip::extent, fields: sevenzip_fields, lens: None },
    Format { name: "zstd", what: "a Zstandard frame", category: Category::Compressed, at: 0, magic: b"\x28\xB5\x2F\xFD", binary: true, check: zstd_check, extent: unstated, fields: zstd_fields, lens: Some("zstd") },
    Format { name: "tar", what: "a tar archive", category: Category::Archive, at: 257, magic: b"ustar", binary: true, check: tar_check, extent: tar_extent, fields: tar_fields, lens: None },
    Format { name: "pe", what: "a Windows executable", category: Category::Executable, at: 0, magic: b"MZ", binary: true, check: pe_check, extent: pe_extent, fields: pe_fields, lens: None },
    Format { name: "elf", what: "an ELF executable", category: Category::Executable, at: 0, magic: b"\x7FELF", binary: true, check: elf_check, extent: elf_extent, fields: elf_fields, lens: None },
    Format { name: "macho", what: "a Mach-O executable", category: Category::Executable, at: 0, magic: b"\xFE\xED\xFA\xCE", binary: true, check: macho_be_check, extent: unstated, fields: macho_fields, lens: None },
    Format { name: "macho", what: "a Mach-O executable", category: Category::Executable, at: 0, magic: b"\xFE\xED\xFA\xCF", binary: true, check: macho_be_check, extent: unstated, fields: macho_fields, lens: None },
    Format { name: "macho", what: "a Mach-O executable", category: Category::Executable, at: 0, magic: b"\xCE\xFA\xED\xFE", binary: true, check: macho_le_check, extent: unstated, fields: macho_fields, lens: None },
    Format { name: "macho", what: "a Mach-O executable", category: Category::Executable, at: 0, magic: b"\xCF\xFA\xED\xFE", binary: true, check: macho_le_check, extent: unstated, fields: macho_fields, lens: None },
    Format { name: "macho", what: "a Mach-O universal executable", category: Category::Executable, at: 0, magic: b"\xCA\xFE\xBA\xBE", binary: true, check: fat_check, extent: unstated, fields: fat_fields, lens: None },
    Format { name: "class", what: "a Java class file", category: Category::Code, at: 0, magic: b"\xCA\xFE\xBA\xBE", binary: true, check: class_check, extent: unstated, fields: class_fields, lens: None },
    Format { name: "wasm", what: "a WebAssembly module", category: Category::Code, at: 0, magic: b"\0asm", binary: true, check: wasm_check, extent: wasm_extent, fields: wasm_fields, lens: None },
    Format { name: "sqlite", what: "an SQLite database", category: Category::Database, at: 0, magic: b"SQLite format 3\0", binary: true, check: sqlite_check, extent: sqlite_extent, fields: sqlite_fields, lens: None },
    Format { name: "heif", what: "a HEIF image", category: Category::Image, at: 4, magic: b"ftyp", binary: true, check: heif_check, extent: isobmff_extent, fields: isobmff_fields, lens: None },
    Format { name: "avif", what: "an AVIF image", category: Category::Image, at: 4, magic: b"ftyp", binary: true, check: avif_check, extent: isobmff_extent, fields: isobmff_fields, lens: None },
    Format { name: "cr3", what: "a Canon raw photo", category: Category::Image, at: 4, magic: b"ftyp", binary: true, check: cr3_check, extent: isobmff_extent, fields: isobmff_fields, lens: None },
    Format { name: "mp4", what: "an MPEG-4 audio file", category: Category::Audio, at: 4, magic: b"ftyp", binary: true, check: mp4_audio_check, extent: isobmff_extent, fields: mp4_fields, lens: None },
    Format { name: "mp4", what: "an MPEG-4 or QuickTime movie", category: Category::Video, at: 4, magic: b"ftyp", binary: true, check: mp4_video_check, extent: isobmff_extent, fields: mp4_fields, lens: None },
    Format { name: "mp4", what: "a QuickTime movie", category: Category::Video, at: 4, magic: b"moov", binary: true, check: quicktime_video_check, extent: isobmff_extent, fields: crate::mp4::fields, lens: None },
    Format { name: "mp4", what: "a QuickTime sound file", category: Category::Audio, at: 4, magic: b"moov", binary: true, check: quicktime_audio_check, extent: isobmff_extent, fields: crate::mp4::fields, lens: None },
    Format { name: "mp4", what: "a QuickTime movie", category: Category::Video, at: 4, magic: b"mdat", binary: true, check: quicktime_video_check, extent: isobmff_extent, fields: crate::mp4::fields, lens: None },
    Format { name: "mp4", what: "a QuickTime sound file", category: Category::Audio, at: 4, magic: b"mdat", binary: true, check: quicktime_audio_check, extent: isobmff_extent, fields: crate::mp4::fields, lens: None },
    Format { name: "mp4", what: "a QuickTime movie", category: Category::Video, at: 4, magic: b"free", binary: true, check: quicktime_video_check, extent: isobmff_extent, fields: crate::mp4::fields, lens: None },
    Format { name: "mp4", what: "a QuickTime sound file", category: Category::Audio, at: 4, magic: b"free", binary: true, check: quicktime_audio_check, extent: isobmff_extent, fields: crate::mp4::fields, lens: None },
    Format { name: "mp4", what: "a QuickTime movie", category: Category::Video, at: 4, magic: b"skip", binary: true, check: quicktime_video_check, extent: isobmff_extent, fields: crate::mp4::fields, lens: None },
    Format { name: "mp4", what: "a QuickTime sound file", category: Category::Audio, at: 4, magic: b"skip", binary: true, check: quicktime_audio_check, extent: isobmff_extent, fields: crate::mp4::fields, lens: None },
    Format { name: "mp4", what: "a QuickTime movie", category: Category::Video, at: 4, magic: b"wide", binary: true, check: quicktime_video_check, extent: isobmff_extent, fields: crate::mp4::fields, lens: None },
    Format { name: "mp4", what: "a QuickTime sound file", category: Category::Audio, at: 4, magic: b"wide", binary: true, check: quicktime_audio_check, extent: isobmff_extent, fields: crate::mp4::fields, lens: None },
    Format { name: "jp2", what: "a JPEG 2000 image", category: Category::Image, at: 4, magic: b"jP  ", binary: true, check: jp2_check, extent: isobmff_extent, fields: jp2_fields, lens: None },
    Format { name: "mj2", what: "a Motion JPEG 2000 movie", category: Category::Video, at: 4, magic: b"jP  ", binary: true, check: mj2_check, extent: isobmff_extent, fields: jp2_fields, lens: None },
    Format { name: "ttf", what: "a TrueType font", category: Category::Font, at: 0, magic: b"\0\x01\0\0", binary: true, check: sfnt_check, extent: sfnt_extent, fields: sfnt_fields, lens: None },
    Format { name: "ttf", what: "a TrueType font", category: Category::Font, at: 0, magic: b"true", binary: true, check: sfnt_check, extent: sfnt_extent, fields: sfnt_fields, lens: None },
    Format { name: "otf", what: "an OpenType font", category: Category::Font, at: 0, magic: b"OTTO", binary: true, check: sfnt_check, extent: sfnt_extent, fields: sfnt_fields, lens: None },
    Format { name: "ttc", what: "a TrueType collection", category: Category::Font, at: 0, magic: b"ttcf", binary: true, check: ttc_check, extent: ttc_extent, fields: ttc_fields, lens: None },
    Format { name: "woff", what: "a WOFF font", category: Category::Font, at: 0, magic: b"wOFF", binary: true, check: woff_check, extent: woff_extent, fields: woff_fields, lens: None },
    Format { name: "woff2", what: "a WOFF2 font", category: Category::Font, at: 0, magic: b"wOF2", binary: true, check: woff_check, extent: woff_extent, fields: woff_fields, lens: None },
    Format { name: "eot", what: "an Embedded OpenType font", category: Category::Font, at: 34, magic: b"LP", binary: true, check: eot_check, extent: eot_extent, fields: eot_fields, lens: None },
    Format { name: "bpg", what: "a BPG image", category: Category::Image, at: 0, magic: b"BPG\xFB", binary: true, check: bpg_check, extent: bpg_extent, fields: bpg_fields, lens: None },
    Format { name: "flif", what: "a FLIF image", category: Category::Image, at: 0, magic: b"FLIF", binary: true, check: flif_check, extent: unstated, fields: flif_fields, lens: None },
    Format { name: "tiff", what: "a TIFF image", category: Category::Image, at: 0, magic: b"II*\0", binary: true, check: tiff_check, extent: crate::tiff::extent, fields: tiff_fields, lens: Some("tiff") },
    Format { name: "tiff", what: "a TIFF image", category: Category::Image, at: 0, magic: b"MM\0*", binary: true, check: tiff_check, extent: crate::tiff::extent, fields: tiff_fields, lens: Some("tiff") },
    Format { name: "dicom", what: "a DICOM image", category: Category::Image, at: 128, magic: b"DICM", binary: true, check: dicom_check, extent: dicom_extent, fields: dicom_fields, lens: Some("dicom") },
    Format { name: "icc", what: "an ICC color profile", category: Category::Image, at: 36, magic: b"acsp", binary: true, check: icc_check, extent: icc_extent, fields: icc_fields, lens: None },
    Format { name: "ar", what: "an ar archive", category: Category::Archive, at: 0, magic: b"!<arch>\n", binary: true, check: ar_check, extent: ar_extent, fields: ar_fields, lens: None },
    Format { name: "rar", what: "a RAR archive", category: Category::Archive, at: 0, magic: b"Rar!\x1A\x07", binary: true, check: rar_check, extent: unstated, fields: rar_fields, lens: None },
    Format { name: "lzip", what: "an lzip stream", category: Category::Compressed, at: 0, magic: b"LZIP", binary: true, check: lzip_check, extent: unstated, fields: lzip_fields, lens: Some("lzip") },
    Format { name: "compress", what: "a compress stream", category: Category::Compressed, at: 0, magic: b"\x1F\x9D", binary: true, check: compress_check, extent: unstated, fields: compress_fields, lens: Some("lzw") },
    Format { name: "ac3", what: "an AC-3 audio stream", category: Category::Audio, at: 0, magic: b"\x0B\x77", binary: true, check: ac3_check, extent: unstated, fields: ac3_fields, lens: None },
    Format { name: "aiff", what: "an AIFF audio file", category: Category::Audio, at: 0, magic: b"FORM", binary: true, check: aiff_check, extent: crate::aiff::extent, fields: crate::aiff::fields, lens: Some("aiff") },
    Format { name: "dwg", what: "an AutoCAD drawing", category: Category::Image, at: 0, magic: b"AC10", binary: true, check: dwg_check, extent: unstated, fields: dwg_fields, lens: None },
    Format { name: "stl", what: "an STL model", category: Category::Model, at: 0, magic: b"solid", binary: false, check: stl_check, extent: stl_extent, fields: stl_fields, lens: Some("stl") },
    Format { name: "ply", what: "a PLY model", category: Category::Model, at: 0, magic: b"ply", binary: false, check: ply_check, extent: ply_extent, fields: ply_fields, lens: Some("ply") },
    Format { name: "glb", what: "a GLB model", category: Category::Model, at: 0, magic: b"glTF", binary: true, check: glb_check, extent: glb_extent, fields: glb_fields, lens: Some("gltf") },
];

fn u16_le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*b.get(at..)?.first_chunk::<2>()?))
}

fn u16_be(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(*b.get(at..)?.first_chunk::<2>()?))
}

fn u24_le(b: &[u8], at: usize) -> Option<u32> {
    let [x, y, z] = *b.get(at..)?.first_chunk::<3>()?;
    Some(u32::from(x) | u32::from(y) << 8 | u32::from(z) << 16)
}

fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

fn u32_be(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

fn u64_le(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(*b.get(at..)?.first_chunk::<8>()?))
}

fn u64_be(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(*b.get(at..)?.first_chunk::<8>()?))
}

/// `Agrees` with the field `name` at `at` where `holds`, else `Refutes`.
fn agrees(holds: bool, name: &'static str, at: usize) -> Check {
    if holds { Check::Agrees(name, at) } else { Check::Refutes }
}

/// The extent of a format whose header gives no length.
fn unstated(_: &[u8]) -> Option<usize> {
    None
}

/// `end` where the bytes reach it, the end of a format they contain whole.
fn within(b: &[u8], end: u64) -> Option<usize> {
    (end <= b.len() as u64).then_some(end as usize)
}

/// The four bytes at `at` as text, where each is printable ASCII.
fn tag(b: &[u8], at: usize) -> Option<&str> {
    let four = b.get(at..at + 4)?;
    four.iter().all(|&c| (0x20..0x7F).contains(&c)).then(|| std::str::from_utf8(four).expect("printable ASCII is UTF-8"))
}

/// The decimal number in a field of ASCII digits, trimmed of spaces; none
/// where the field has anything else.
fn decimal(field: &[u8]) -> Option<usize> {
    let text = String::from_utf8_lossy(field);
    let digits = text.trim();
    if digits.is_empty() {
        return None;
    }
    digits.bytes().try_fold(0usize, |acc, c| acc.checked_mul(10)?.checked_add(usize::from(c.checked_sub(b'0').filter(|d| *d <= 9)?)))
}

const HEIF_BRANDS: [&str; 6] = ["heic", "heix", "hevc", "hevx", "mif1", "msf1"];
const AVIF_BRANDS: [&str; 2] = ["avif", "avis"];
const MP4_AUDIO_BRANDS: [&str; 7] = ["M4A", "M4B", "M4P", "f4a", "f4b", "F4A", "F4B"];
const JP2_BRANDS: [&str; 3] = ["jp2", "jpx", "jpm"];

/// The brand at `at`: four bytes of printable ASCII, NUL or space padded,
/// with the padding trimmed.
fn brand(b: &[u8], at: usize) -> Option<&str> {
    let four = b.get(at..at + 4)?;
    four.iter().all(|&c| c == 0 || (0x20..0x7F).contains(&c)).then(|| std::str::from_utf8(four).expect("printable ASCII is UTF-8").trim_end_matches([' ', '\0']))
}

/// Whether the first box's size, at 0, fits a file type box: twelve bytes
/// or more, or zero, which runs to the end of the input.
fn ftyp_sized(b: &[u8]) -> bool {
    u32_be(b, 0).is_some_and(|size| size == 0 || size >= 12)
}

/// Whether the ISO base media header's major brand, at 8, is one of
/// `brands`; the first box's size, at 0, must cover the brand.
fn brand_among(b: &[u8], brands: &[&str]) -> Check {
    agrees(ftyp_sized(b) && brand(b, 8).is_some_and(|brand| brands.contains(&brand)), "major brand", 8)
}

fn heif_check(b: &[u8]) -> Check {
    brand_among(b, &HEIF_BRANDS)
}

fn avif_check(b: &[u8]) -> Check {
    brand_among(b, &AVIF_BRANDS)
}

fn cr3_check(b: &[u8]) -> Check {
    brand_among(b, &["crx"])
}

fn mp4_audio_check(b: &[u8]) -> Check {
    brand_among(b, &MP4_AUDIO_BRANDS)
}

/// Any other brand the header spells is a movie: isom, mp42, qt, 3gp5, M4V
/// and the rest.
fn mp4_video_check(b: &[u8]) -> Check {
    let other = brand(b, 8).is_some_and(|brand| {
        !brand.is_empty() && !HEIF_BRANDS.contains(&brand) && !AVIF_BRANDS.contains(&brand) && !MP4_AUDIO_BRANDS.contains(&brand) && brand != "crx"
    });
    agrees(ftyp_sized(b) && other, "major brand", 8)
}

/// Whether a movie's tracks are audio alone: an audio track and no video
/// track.
fn quicktime_audio_only(movie: &crate::mp4::Movie) -> bool {
    movie.tracks.iter().any(crate::mp4::Track::is_audio) && !movie.tracks.iter().any(crate::mp4::Track::is_video)
}

/// A QuickTime movie with no file type box, its first box `moov`, `mdat`,
/// `free`, `skip` or `wide`: the box walk from the start finds a movie box
/// whose tracks are not audio alone.
fn quicktime_video_check(b: &[u8]) -> Check {
    match crate::mp4::movie(b) {
        Some(movie) if !quicktime_audio_only(&movie) => Check::Agrees("movie box", movie.at),
        _ => Check::Refutes,
    }
}

/// A QuickTime sound file with no file type box: the box walk from the
/// start finds a movie box whose tracks are audio alone.
fn quicktime_audio_check(b: &[u8]) -> Check {
    match crate::mp4::movie(b) {
        Some(movie) if quicktime_audio_only(&movie) => Check::Agrees("movie box", movie.at),
        _ => Check::Refutes,
    }
}

/// The file type box's brands, then what the movie box says about the
/// streams.
fn mp4_fields(b: &[u8]) -> Vec<Field> {
    let mut out = isobmff_fields(b);
    out.extend(crate::mp4::fields(b));
    out
}

/// The JPEG 2000 signature box, twelve bytes, then a file type box whose
/// brand is one of `brands`.
fn jp2_among(b: &[u8], brands: &[&str]) -> Check {
    let signed = b.get(8..12) == Some(&b"\r\n\x87\n"[..]) && b.get(16..20) == Some(&b"ftyp"[..]);
    agrees(signed && brand(b, 20).is_some_and(|brand| brands.contains(&brand)), "brand", 20)
}

fn jp2_check(b: &[u8]) -> Check {
    jp2_among(b, &JP2_BRANDS)
}

fn mj2_check(b: &[u8]) -> Check {
    jp2_among(b, &["mjp2"])
}

/// The file type box after the signature box: its brand and minor version.
fn jp2_fields(b: &[u8]) -> Vec<Field> {
    let mut out = Vec::new();
    if let Some(brand) = brand(b, 20) {
        out.push(Field::text("brand", brand));
    }
    if let Some(minor) = u32_be(b, 24) {
        out.push(Field::int("minor_version", minor));
    }
    out
}

/// The boxes, each its size then its type, to the end of the last; a box of
/// size zero runs to the end of the input, and one of size one carries a
/// 64-bit size after its type.
fn isobmff_extent(b: &[u8]) -> Option<usize> {
    let mut p = 0usize;
    while p < b.len() {
        let size = u32_be(b, p)?;
        let next = match size {
            0 => return Some(b.len()),
            1 => {
                let wide = u64_be(b, p + 8)?;
                if wide > b.len() as u64 {
                    return None;
                }
                p.checked_add(wide as usize)?
            }
            _ => p.checked_add(size as usize)?,
        };
        if next <= p {
            return None;
        }
        p = next;
    }
    within(b, p as u64)
}

/// The file type box: the major brand, the minor version, and the
/// compatible brands.
fn isobmff_fields(b: &[u8]) -> Vec<Field> {
    let Some(size) = u32_be(b, 0) else { return Vec::new() };
    let mut out = Vec::new();
    if let Some(brand) = brand(b, 8) {
        out.push(Field::text("brand", brand));
    }
    if let Some(minor) = u32_be(b, 12) {
        out.push(Field::int("minor_version", minor));
    }
    let compatible: Vec<&str> = (16..(size as usize).min(b.len())).step_by(4).filter_map(|at| brand(b, at)).filter(|t| !t.is_empty()).collect();
    if !compatible.is_empty() {
        out.push(Field::text("compatible_brands", compatible.join(",")));
    }
    out
}

/// The table directory: one to 512 records of 16 bytes, each with a tag in
/// ASCII and the offset of a table after the directory. At least one table
/// begins in the input, unless the input ends inside the directory.
fn sfnt_check(b: &[u8]) -> Check {
    let is_directory = |count: usize| {
        let after = 12 + 16 * count;
        let mut begins = false;
        for record in (12..after).step_by(16) {
            let Some(offset) = u32_be(b, record + 8) else { return tag(b, 12).is_some() };
            if tag(b, record).is_none() || (offset as usize) < after {
                return false;
            }
            begins |= (offset as usize) < b.len();
        }
        begins
    };
    agrees(u16_be(b, 4).is_some_and(|count| (1..=512).contains(&count) && is_directory(usize::from(count))), "table directory", 4)
}

/// The tables, and their tags.
fn sfnt_fields(b: &[u8]) -> Vec<Field> {
    let Some(count) = u16_be(b, 4) else { return Vec::new() };
    let tags: Vec<&str> = (0..usize::from(count)).filter_map(|k| tag(b, 12 + 16 * k)).map(str::trim_end).collect();
    let mut out = vec![Field::int("tables", count)];
    if !tags.is_empty() {
        out.push(Field::text("tags", tags.join(",")));
    }
    out
}

fn sfnt_extent(b: &[u8]) -> Option<usize> {
    tables_filled(b, tables_end(b)?)
}

/// Where the last table of `font` ends, counted from the start of the file
/// that has it, as the font's table directory gives each table's offset and
/// length.
fn tables_end(font: &[u8]) -> Option<u64> {
    let count = usize::from(u16_be(font, 4)?);
    (0..count).map(|k| 12 + 16 * k).try_fold(0, |end: u64, record| {
        let (place, len) = (u32_be(font, record + 8)?, u32_be(font, record + 12)?);
        Some(end.max(u64::from(place) + u64::from(len)))
    })
}

/// `end`, where the tables end, with the zero bytes after it that fill the
/// last one up to a multiple of four bytes.
fn tables_filled(b: &[u8], end: u64) -> Option<usize> {
    let end = within(b, end)?;
    let zeros = b[end..].iter().take(end.next_multiple_of(4) - end).take_while(|&&c| c == 0).count();
    Some(end + zeros)
}

fn ttc_check(b: &[u8]) -> Check {
    agrees(matches!(u32_be(b, 4), Some(0x0001_0000 | 0x0002_0000)) && u32_be(b, 8).is_some_and(|n| (1..=1024).contains(&n)), "font count", 8)
}

/// The last table of all the fonts, or the digital signature, whose length
/// and offset version 2 gives after the offsets of the fonts.
fn ttc_extent(b: &[u8]) -> Option<usize> {
    let fonts = u32_be(b, 8)? as usize;
    let signature = 12 + 4 * fonts;
    let signed = match tag(b, signature) {
        Some("DSIG") if u32_be(b, 4) == Some(0x0002_0000) => u64::from(u32_be(b, signature + 4)?) + u64::from(u32_be(b, signature + 8)?),
        _ => 0,
    };
    let end = (0..fonts).try_fold(signed, |end, k| Some(end.max(tables_end(b.get(u32_be(b, 12 + 4 * k)? as usize..)?)?)))?;
    tables_filled(b, end)
}

fn ttc_fields(b: &[u8]) -> Vec<Field> {
    u32_be(b, 8).map_or_else(Vec::new, |n| vec![Field::int("fonts", n)])
}

/// The flavor of the font inside: OpenType, TrueType, or TrueType under
/// the `true` tag.
fn woff_check(b: &[u8]) -> Check {
    agrees(matches!(b.get(4..8), Some(b"OTTO" | b"\0\x01\0\0" | b"true")), "flavor", 4)
}

fn woff_extent(b: &[u8]) -> Option<usize> {
    within(b, u64::from(u32_be(b, 8)?))
}

/// The header: the flavor, the tables, the font's size when unpacked, and
/// for WOFF2 the packed size of its tables.
fn woff_fields(b: &[u8]) -> Vec<Field> {
    let mut out = Vec::new();
    match b.get(4..8) {
        Some(b"OTTO") => out.push(Field::text("flavor", "opentype")),
        Some(_) => out.push(Field::text("flavor", "truetype")),
        None => {}
    }
    if let Some(tables) = u16_be(b, 12) {
        out.push(Field::int("tables", tables));
    }
    if let Some(size) = u32_be(b, 16) {
        out.push(Field::int("unpacked_bytes", size));
    }
    if b.starts_with(b"wOF2")
        && let Some(packed) = u32_be(b, 20)
    {
        out.push(Field::int("packed_bytes", packed));
    }
    out
}

/// The version at 8, one EOT writes: 0x00010000, 0x00020001 or 0x00020002.
fn eot_check(b: &[u8]) -> Check {
    agrees(matches!(u32_le(b, 8), Some(0x0001_0000 | 0x0002_0001 | 0x0002_0002)), "version", 8)
}

fn eot_extent(b: &[u8]) -> Option<usize> {
    within(b, u64::from(u32_le(b, 0)?))
}

fn eot_fields(b: &[u8]) -> Vec<Field> {
    let mut out = Vec::new();
    if let Some(version) = u32_le(b, 8) {
        out.push(Field::text("version", format!("{}.{}", version >> 16, version & 0xFFFF)));
    }
    if let Some(size) = u32_le(b, 4) {
        out.push(Field::int("font_bytes", size));
    }
    out
}

/// A varint of seven bits a byte, the high bit continuing, as BPG and FLIF
/// write one: the value and where it ends.
fn varint7(b: &[u8], mut at: usize) -> Option<(u64, usize)> {
    let mut value = 0u64;
    for _ in 0..9 {
        let &c = b.get(at)?;
        at += 1;
        value = (value << 7) | u64::from(c & 0x7F);
        if c & 0x80 == 0 {
            return Some((value, at));
        }
    }
    None
}

/// The pixel format, in the top three bits of the byte after the signature,
/// is one of the six BPG defines.
fn bpg_check(b: &[u8]) -> Check {
    agrees(b.get(4).is_some_and(|&c| c >> 5 <= 5), "pixel format", 4)
}

/// How long the picture data are, 0 where they go to the end of the file, and
/// where they begin: after the width, the height, their length and, where a
/// flag says that there is one, an extension. None where the width or the
/// height is 0.
fn bpg_data(b: &[u8]) -> Option<(u64, u64)> {
    let (_, at) = varint7(b, 6).filter(|&(width, _)| width > 0)?;
    let (_, at) = varint7(b, at).filter(|&(height, _)| height > 0)?;
    let (len, at) = varint7(b, at)?;
    let (extension, at) = if b.get(5)? & 0x08 != 0 { varint7(b, at)? } else { (0, at) };
    Some((len, (at as u64).checked_add(extension)?))
}

fn bpg_extent(b: &[u8]) -> Option<usize> {
    let (len, at) = bpg_data(b).filter(|&(len, _)| len > 0)?;
    within(b, at.checked_add(len)?)
}

/// The header: the width and the height, the bits a channel, the color
/// layout, whether there is an alpha plane, and whether it animates.
fn bpg_fields(b: &[u8]) -> Vec<Field> {
    let (Some(&layout), Some(&flags)) = (b.get(4), b.get(5)) else { return Vec::new() };
    let mut out = Vec::new();
    if let Some((width, next)) = varint7(b, 6)
        && let Some((height, _)) = varint7(b, next)
    {
        out.push(Field::int("width", width));
        out.push(Field::int("height", height));
    }
    out.push(Field::int("bits_per_channel", u64::from(layout & 0xF) + 8));
    let color = match layout >> 5 {
        0 => "gray",
        1 | 4 => "ycbcr_420",
        2 | 5 => "ycbcr_422",
        _ => "ycbcr_444",
    };
    out.push(Field::text("color", color));
    out.push(Field::flag("alpha", layout & 0x10 != 0 || flags & 0x04 != 0));
    out.push(Field::flag("animated", flags & 0x01 != 0));
    out
}

/// The byte after the signature holds the channels in its low four bits,
/// one to four, and the next names the bytes a channel, `1` or `2`.
fn flif_check(b: &[u8]) -> Check {
    agrees(b.get(4).is_some_and(|&c| (1..=4).contains(&(c & 0xF))) && matches!(b.get(5), Some(b'1' | b'2')), "channels", 4)
}

/// The header: the width and the height, the channels, the bits a channel,
/// and whether the image animates.
fn flif_fields(b: &[u8]) -> Vec<Field> {
    let (Some(&layout), Some(&depth)) = (b.get(4), b.get(5)) else { return Vec::new() };
    let mut out = Vec::new();
    if let Some((width, next)) = varint7(b, 6)
        && let Some((height, _)) = varint7(b, next)
    {
        out.push(Field::int("width", width + 1));
        out.push(Field::int("height", height + 1));
    }
    out.push(Field::int("channels", layout & 0xF));
    out.push(Field::int("bits_per_channel", if depth == b'2' { 16u8 } else { 8 }));
    out.push(Field::flag("animated", layout >> 4 >= 5));
    out
}

/// The offset of the first image directory, at 4, is eight or more.
fn tiff_check(b: &[u8]) -> Check {
    let little = b.starts_with(b"II");
    let offset = if little { u32_le(b, 4) } else { u32_be(b, 4) };
    agrees(offset.is_some_and(|o| o >= 8), "first directory", 4)
}

/// The first image directory: the width, the height, the samples a pixel,
/// the bits a sample, the compression and the color layout, each where the
/// directory has the tag; then, from a walk of the directories, how many
/// the file has where there are two or more, the SubIFDs counted.
fn tiff_fields(b: &[u8]) -> Vec<Field> {
    let little = b.starts_with(b"II");
    let u16_at = |at| if little { u16_le(b, at) } else { u16_be(b, at) };
    let u32_at = |at| if little { u32_le(b, at) } else { u32_be(b, at) };
    let Some(first) = u32_at(4) else { return Vec::new() };
    let first = first as usize;
    let Some(entries) = u16_at(first) else { return Vec::new() };
    let mut out = vec![Field::text("byte_order", if little { "little" } else { "big" })];
    let mut found: Vec<(u16, u32)> = Vec::new();
    for k in 0..usize::from(entries) {
        let at = first + 2 + 12 * k;
        let (Some(tag), Some(kind), Some(count)) = (u16_at(at), u16_at(at + 2), u32_at(at + 4)) else { break };
        // A short or a long value of count one is inline at 8; a short
        // array's first value is at the offset in the entry.
        let value = match (kind, count) {
            (3, 1) => u16_at(at + 8).map(u32::from),
            (4, 1) => u32_at(at + 8),
            (3, _) => u32_at(at + 8).and_then(|offset| u16_at(offset as usize)).map(u32::from),
            _ => None,
        };
        if let Some(value) = value {
            found.push((tag, value));
        }
    }
    let value = |tag: u16| found.iter().find(|(t, _)| *t == tag).map(|(_, v)| *v);
    if let Some(width) = value(256) {
        out.push(Field::int("width", width));
    }
    if let Some(height) = value(257) {
        out.push(Field::int("height", height));
    }
    if let Some(samples) = value(277) {
        out.push(Field::int("channels", samples));
    }
    if let Some(bits) = value(258) {
        out.push(Field::int("bits_per_channel", bits));
    }
    if let Some(compression) = value(259) {
        let name = match compression {
            1 => "none",
            2..=4 => "ccitt",
            5 => "lzw",
            6 | 7 => "jpeg",
            8 | 32946 => "deflate",
            32773 => "packbits",
            34712 => "jpeg2000",
            34892 => "lossy_jpeg",
            _ => "",
        };
        if name.is_empty() {
            out.push(Field::int("compression", compression));
        } else {
            out.push(Field::text("compression", name));
        }
    }
    if let Some(photometric) = value(262) {
        let color = match photometric {
            0 | 1 => "gray",
            2 => "rgb",
            3 => "palette",
            5 => "cmyk",
            6 => "ycbcr",
            32803 => "cfa",
            34892 => "linear_raw",
            _ => "",
        };
        if !color.is_empty() {
            out.push(Field::text("color", color));
        }
    }
    match crate::tiff::walk(b) {
        Ok(parsed) if parsed.directories.len() >= 2 => out.push(Field::int("directories", parsed.directories.len() as u64)),
        Ok(_one_directory) => {}
        Err(_header_the_lens_reports) => {}
    }
    out
}

/// The meta information group, group 0002, opens the data set after the
/// preamble and the signature.
fn dicom_check(b: &[u8]) -> Check {
    agrees(u16_le(b, 132) == Some(2), "meta group", 132)
}

/// How far a DICOM file's read gets: its data set's end where it reads whole.
fn dicom_extent(b: &[u8]) -> Option<usize> {
    Some(crate::dicom::extent(b))
}

/// What a DICOM file says about its image, as a series of one file reads it
/// ([`crate::dicom::Series::fields`]), its transfer syntax among them; for a
/// file that has no image or whose image does not read, the meta
/// information's transfer syntax, where the group has it.
fn dicom_fields(b: &[u8]) -> Vec<Field> {
    if let Some(series) = crate::dicom::series(&[b]).series.first() {
        return series.fields();
    }
    let mut at = 132usize;
    while let (Some(group), Some(element), Some(vr)) = (u16_le(b, at), u16_le(b, at + 2), b.get(at + 4..at + 6)) {
        if group != 2 {
            break;
        }
        let (header, length) = if matches!(vr, b"OB" | b"OW" | b"OF" | b"SQ" | b"UT" | b"UN") {
            (12usize, u32_le(b, at + 8).map(|n| n as usize))
        } else {
            (8usize, u16_le(b, at + 6).map(usize::from))
        };
        let Some(length) = length else { break };
        if element == 0x10
            && let Some(value) = b.get(at + header..at + header + length)
        {
            let text = String::from_utf8_lossy(value).trim_end_matches(['\0', ' ']).to_string();
            return vec![Field::text("transfer_syntax", text)];
        }
        at += header + length;
    }
    Vec::new()
}

/// The profile size, at 0, is at least the 128-byte header.
fn icc_check(b: &[u8]) -> Check {
    agrees(u32_be(b, 0).is_some_and(|size| size >= 128), "profile size", 0)
}

fn icc_extent(b: &[u8]) -> Option<usize> {
    within(b, u64::from(u32_be(b, 0)?))
}

/// The header: the profile class, the color space, the connection space
/// and the version.
fn icc_fields(b: &[u8]) -> Vec<Field> {
    let mut out = Vec::new();
    if let Some(class) = tag(b, 12) {
        let name = match class {
            "scnr" => "input",
            "mntr" => "display",
            "prtr" => "output",
            "link" => "link",
            "spac" => "color_space",
            "abst" => "abstract",
            "nmcl" => "named_color",
            other => other,
        };
        out.push(Field::text("class", name.trim_end()));
    }
    if let Some(space) = tag(b, 16) {
        out.push(Field::text("color_space", space.trim_end()));
    }
    if let Some(connection) = tag(b, 20) {
        out.push(Field::text("connection_space", connection.trim_end()));
    }
    if let (Some(&major), Some(&minor)) = (b.get(8), b.get(9)) {
        out.push(Field::text("version", format!("{major}.{}", minor >> 4)));
    }
    out
}

/// The first member header, at 8, ends with the member magic.
fn ar_check(b: &[u8]) -> Check {
    agrees(b.get(66..68) == Some(&b"`\n"[..]), "first member", 8)
}

/// The members of an ar archive: each header's name and size, the next
/// header at the size rounded up to even; the list ends at a header that
/// is not one.
fn ar_members(b: &[u8]) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    let mut at = 8usize;
    while let Some(header) = b.get(at..at + 60) {
        if &header[58..60] != b"`\n" {
            break;
        }
        let Some(size) = decimal(&header[48..58]) else { break };
        out.push((String::from_utf8_lossy(&header[..16]).trim_end_matches([' ', '/']).to_string(), size));
        let Some(next) = at.checked_add(60).and_then(|n| n.checked_add(size)) else { break };
        at = next + (next & 1);
    }
    out
}

fn ar_extent(b: &[u8]) -> Option<usize> {
    let members = ar_members(b);
    let end = members.iter().try_fold(8usize, |at, (_, size)| {
        let next = at.checked_add(60)?.checked_add(*size)?;
        Some(next + (next & 1))
    })?;
    within(b, end.min(b.len()) as u64)
}

/// The entries, the first entry's name, and `format=deb` where the first
/// member is `debian-binary`.
fn ar_fields(b: &[u8]) -> Vec<Field> {
    let members = ar_members(b);
    let mut out = vec![Field::int("entries", members.len() as u64)];
    if let Some((first, _)) = members.first() {
        out.push(Field::text("first_entry", first.clone()));
        if first == "debian-binary" {
            out.push(Field::text("format", "deb"));
        }
    }
    out
}

/// The byte after the signature: zero for versions 1.5 to 4, one with a
/// zero after it for version 5.
fn rar_check(b: &[u8]) -> Check {
    agrees(matches!((b.get(6), b.get(7)), (Some(0), _) | (Some(1), Some(0))), "version", 6)
}

fn rar_fields(b: &[u8]) -> Vec<Field> {
    vec![Field::int("version", if b.get(6) == Some(&1) { 5u8 } else { 4 })]
}

/// The version byte is zero or one, and the dictionary size code's low five
/// bits name a size from 4 KiB to 512 MiB.
fn lzip_check(b: &[u8]) -> Check {
    agrees(b.get(4).is_some_and(|&v| v <= 1) && b.get(5).is_some_and(|&c| (12..=29).contains(&(c & 0x1F))), "dictionary size", 5)
}

/// The method, the version, and the dictionary size: two to the power of
/// the low five bits, less the high three bits' sixteenths of that.
fn lzip_fields(b: &[u8]) -> Vec<Field> {
    let (Some(&version), Some(&code)) = (b.get(4), b.get(5)) else { return Vec::new() };
    let base = 1u64 << (code & 0x1F);
    let dictionary = base - u64::from(code >> 5) * (base / 16);
    vec![Field::text("method", "lzma"), Field::int("version", version), Field::int("dictionary", dictionary)]
}

/// The byte after the signature: the bit flags, whose low five bits name
/// the largest code width, 9 to 16.
fn compress_check(b: &[u8]) -> Check {
    agrees(b.get(2).is_some_and(|&c| (9..=16).contains(&(c & 0x1F))), "code width", 2)
}

fn compress_fields(b: &[u8]) -> Vec<Field> {
    let Some(&flags) = b.get(2) else { return Vec::new() };
    vec![Field::text("method", "lzw"), Field::int("max_bits", flags & 0x1F), Field::flag("block_mode", flags & 0x80 != 0)]
}

/// The header of the first frame agrees with the one after the frame, or the
/// input ends with the frame.
fn ac3_check(b: &[u8]) -> Check {
    agrees(crate::ac3::stream(b).is_some(), "frame header", 0)
}

fn ac3_fields(b: &[u8]) -> Vec<Field> {
    crate::ac3::header(b, 0).map_or_else(Vec::new, |h| crate::ac3::fields(&h))
}

/// The form type at 8: `AIFF`, or `AIFC` for the compressed variant.
fn aiff_check(b: &[u8]) -> Check {
    agrees(matches!(b.get(8..12), Some(b"AIFF" | b"AIFC")), "form type", 8)
}

/// The version after `AC10`: two digits.
fn dwg_check(b: &[u8]) -> Check {
    agrees(b.get(4..6).is_some_and(|d| d.iter().all(u8::is_ascii_digit)), "version", 4)
}

fn dwg_fields(b: &[u8]) -> Vec<Field> {
    b.get(0..6).map_or_else(Vec::new, |v| vec![Field::text("version", String::from_utf8_lossy(v))])
}

/// The whole file reads as an STL: a binary one, its header opening with
/// `solid`, as long as its count of facets makes it, else ASCII facets to the
/// end.
fn stl_check(b: &[u8]) -> Check {
    match crate::stl::read(b) {
        Ok(stl) if stl.encoding == crate::stl::Encoding::Binary => Check::Agrees("facet count", 80),
        Ok(stl) => Check::Agrees("facets", if stl.facets > 0 { stl.record(0).0 } else { 0 }),
        Err(why) => {
            crate::trace::event(format_args!("detect: `solid` opens bytes that do not read as an STL: {why}"));
            Check::Refutes
        }
    }
}

fn stl_extent(b: &[u8]) -> Option<usize> {
    Some(crate::stl::extent(b))
}

fn stl_fields(b: &[u8]) -> Vec<Field> {
    match crate::stl::fields(b) {
        Ok(fields) => fields,
        Err(why) => {
            crate::trace::event(format_args!("detect: an STL's fields not read: {why}"));
            Vec::new()
        }
    }
}

/// The whole file reads as a PLY file: its header to `end_header`, then the
/// records the header counts.
fn ply_check(b: &[u8]) -> Check {
    match crate::ply::read(b) {
        Ok(ply) => Check::Agrees("end_header", ply.body),
        Err(why) => {
            crate::trace::event(format_args!("detect: `ply` opens bytes that do not read as a PLY file: {why}"));
            Check::Refutes
        }
    }
}

fn ply_extent(b: &[u8]) -> Option<usize> {
    Some(crate::ply::extent(b))
}

fn ply_fields(b: &[u8]) -> Vec<Field> {
    match crate::ply::fields(b) {
        Ok(fields) => fields,
        Err(why) => {
            crate::trace::event(format_args!("detect: a PLY file's fields not read: {why}"));
            Vec::new()
        }
    }
}

/// The header gives version 2 and the file's length, and the JSON chunk that
/// opens the chunks reads as a glTF document.
fn glb_check(b: &[u8]) -> Check {
    match crate::gltf::document_of(b) {
        Ok(_) => Check::Agrees("JSON chunk", 12),
        Err(why) => {
            crate::trace::event(format_args!("detect: `glTF` opens bytes that do not read as a GLB file: {why}"));
            Check::Refutes
        }
    }
}

/// The length the header gives at 8.
fn glb_extent(b: &[u8]) -> Option<usize> {
    within(b, u64::from(u32_le(b, 8)?))
}

fn glb_fields(b: &[u8]) -> Vec<Field> {
    match crate::gltf::fields(b) {
        Ok(fields) => fields,
        Err(why) => {
            crate::trace::event(format_args!("detect: a GLB file's fields not read: {why}"));
            Vec::new()
        }
    }
}

/// A binary STL no `solid` opens, which no signature names: as long as its
/// count of one facet or more makes it, every corner finite
/// ([`crate::stl::reads_as_binary`]); the stl lens reads it.
fn binary_stl(input: &[u8]) -> Option<DetectedType> {
    if input.starts_with(b"solid") || !crate::stl::reads_as_binary(input) {
        return None;
    }
    let facets = (input.len() - crate::stl::HEAD) / crate::stl::FACET;
    if facets == 0 {
        return None;
    }
    Some(DetectedType {
        name: "stl",
        what: "an STL model",
        category: Category::Model,
        strength: Strength::Read,
        fields: vec![Field::text("encoding", "binary"), Field::int("facets", facets as u64), Field::int("solids", 1u64)],
        evidence: vec![format!("an 80-byte header, a facet count of {facets} and 50 bytes a facet to the end, every corner finite")],
        lens: Some("stl"),
        inner: None,
    })
}

/// A glTF 2.0 document's JSON: a JSON object whose `asset` names glTF 2
/// ([`crate::gltf::document_of`]); the gltf lens reads it.
fn gltf_type(input: &[u8]) -> Option<DetectedType> {
    if !input.windows(7).any(|w| w == b"\"asset\"") {
        return None;
    }
    let doc = match crate::gltf::document_of(input) {
        Ok(doc) => doc,
        Err(why) => {
            crate::trace::event(format_args!("detect: JSON naming an `asset` that does not read as glTF 2: {why}"));
            return None;
        }
    };
    let (meshes, accessors) = (doc.meshes.len(), doc.accessors.len());
    let evidence = match &doc.version {
        Some(version) => format!("a whole parse as a glTF {version} document of {meshes} meshes and {accessors} accessors"),
        None => format!("a whole parse as a glTF document of {meshes} meshes and {accessors} accessors"),
    };
    Some(DetectedType { name: "gltf", what: "a glTF model", category: Category::Model, strength: Strength::Read, fields: doc.fields(), evidence: vec![evidence], lens: Some("gltf"), inner: None })
}

fn png_check(b: &[u8]) -> Check {
    agrees(u32_be(b, 8) == Some(13) && b.get(12..16) == Some(&b"IHDR"[..]), "IHDR chunk", 8)
}

/// The end of the IEND chunk, walking the chunks by their lengths.
fn png_extent(b: &[u8]) -> Option<usize> {
    let mut p = 8usize;
    loop {
        let next = p.checked_add(12)?.checked_add(u32_be(b, p)? as usize)?;
        if b.get(p + 4..p + 8)? == b"IEND" {
            return (next <= b.len()).then_some(next);
        }
        p = next;
    }
}

/// The IHDR chunk: the width, the height, the channels and the color model
/// of the color type, the bit depth of a channel, and whether the image is
/// interlaced.
fn png_fields(b: &[u8]) -> Vec<Field> {
    let (Some(width), Some(height), Some(&depth), Some(&color)) = (u32_be(b, 16), u32_be(b, 20), b.get(24), b.get(25)) else {
        return Vec::new();
    };
    let mut out = vec![Field::int("width", width), Field::int("height", height)];
    let (channels, model) = match color {
        0 => (1u8, "gray"),
        2 => (3, "rgb"),
        3 => (1, "palette"),
        4 => (2, "gray_alpha"),
        6 => (4, "rgba"),
        _ => (0, ""),
    };
    if channels > 0 {
        out.push(Field::int("channels", channels));
        out.push(Field::int("bits_per_channel", depth));
        out.push(Field::text("color", model));
    }
    out.push(Field::flag("interlaced", b.get(28) == Some(&1)));
    // An animated image announces its frames in an acTL chunk before the
    // image data.
    let mut p = 8usize;
    while let (Some(len), Some(kind)) = (u32_be(b, p), b.get(p + 4..p + 8)) {
        match kind {
            b"acTL" => {
                if let Some(frames) = u32_be(b, p + 8) {
                    out.push(Field::int("frames", frames));
                }
                break;
            }
            b"IDAT" | b"IEND" => break,
            _ => p += 12 + len as usize,
        }
    }
    out
}

fn gif_check(b: &[u8]) -> Check {
    agrees(matches!(b.get(4..6), Some(b"7a" | b"9a")), "version", 3)
}

/// The logical screen: the width, the height, the colors of the global
/// color table where there is one, and the version; then, from a walk of the
/// blocks, whether the first image is interlaced, the frames where the file
/// has more than one image, and how many times a NETSCAPE extension says
/// the animation loops.
fn gif_fields(b: &[u8]) -> Vec<Field> {
    let (Some(width), Some(height), Some(&packed)) = (u16_le(b, 6), u16_le(b, 8), b.get(10)) else {
        return Vec::new();
    };
    let mut out = vec![Field::int("width", width), Field::int("height", height), Field::int("channels", 1u8), Field::text("color", "palette")];
    if packed & 0x80 != 0 {
        out.push(Field::int("colors", 2u64 << (packed & 7)));
    }
    if let Some(version) = b.get(3..6) {
        out.push(Field::text("version", String::from_utf8_lossy(version)));
    }
    match crate::gif::walk(b) {
        Ok(parsed) => {
            if let Some(first) = parsed.images.first() {
                out.push(Field::flag("interlaced", first.interlaced));
            }
            if parsed.images.len() >= 2 {
                out.push(Field::int("frames", parsed.images.len() as u64));
            }
            if let Some(loops) = parsed.loops {
                out.push(Field::int("loops", loops));
            }
        }
        Err(_no_screen) => {}
    }
    out
}

/// The segments after the start of image, each passed by its length, reach a
/// start of scan after a frame header, and every marker on the way is one a
/// JPEG writes before its scan. A frame header has a sample precision of
/// 8, 12 or 16 bits and is 8 bytes and 3 a component long, a scan header 6
/// bytes and 2 a component, for one to four components.
fn jpeg_check(b: &[u8]) -> Check {
    let (mut p, mut framed) = (2usize, false);
    loop {
        let (Some(0xFF), Some(&marker), Some(len)) = (b.get(p), b.get(p + 1), u16_be(b, p + 2)) else {
            return Check::Refutes;
        };
        let len = usize::from(len);
        let components = |at: usize| b.get(at).map(|&n| usize::from(n)).filter(|n| (1..=4).contains(n));
        match marker {
            0xDA => {
                let scan = components(p + 4).is_some_and(|n| len == 6 + 2 * n);
                return agrees(framed && scan, "start of scan", p);
            }
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xF7 => {
                // A JPEG-LS frame (SOF55) allows any precision from 2 to 16
                // bits; the other processes allow 8, 12 or 16.
                let precision = b.get(p + 4).is_some_and(|&bits| if marker == 0xF7 { (2..=16).contains(&bits) } else { matches!(bits, 8 | 12 | 16) });
                let frame = precision && components(p + 9).is_some_and(|n| len == 8 + 3 * n);
                if !frame {
                    return Check::Refutes;
                }
                framed = true;
                p += 2 + len;
            }
            0xC4 | 0xC8 | 0xCC | 0xDB..=0xDF | 0xE0..=0xEF | 0xF8 | 0xFE if len >= 2 => p += 2 + len,
            _ => return Check::Refutes,
        }
    }
}

/// The frame header: the width, the height, the components and the sample
/// precision, the coding process and whether the scan is progressive; and
/// whether an APP1 segment before it holds Exif metadata.
fn jpeg_fields(b: &[u8]) -> Vec<Field> {
    let mut out = Vec::new();
    let mut exif = false;
    let mut p = 2usize;
    while let (Some(0xFF), Some(&marker), Some(len)) = (b.get(p), b.get(p + 1), u16_be(b, p + 2)) {
        match marker {
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xF7 => {
                let (Some(&precision), Some(height), Some(width), Some(&components)) =
                    (b.get(p + 4), u16_be(b, p + 5), u16_be(b, p + 7), b.get(p + 9))
                else {
                    break;
                };
                out.extend([
                    Field::int("width", width),
                    Field::int("height", height),
                    Field::int("channels", components),
                    Field::int("bits_per_channel", precision),
                ]);
                // A JPEG-LS frame has no color transform, so three
                // components are the image's own, red, green and blue.
                let color = match components {
                    1 => "gray",
                    3 if marker == 0xF7 => "rgb",
                    3 => "ycbcr",
                    4 => "cmyk",
                    _ => "",
                };
                if !color.is_empty() {
                    out.push(Field::text("color", color));
                }
                let process = match marker {
                    0xC0 => "baseline",
                    0xC1 => "extended",
                    0xC2 => "progressive",
                    0xC3 => "lossless",
                    0xC9 => "arithmetic",
                    0xCA => "arithmetic_progressive",
                    0xCB => "arithmetic_lossless",
                    0xF7 => "jpeg_ls",
                    _ => "hierarchical",
                };
                out.push(Field::text("process", process));
                out.push(Field::flag("progressive", matches!(marker, 0xC2 | 0xC6 | 0xCA | 0xCE)));
                out.push(Field::flag("exif", exif));
                break;
            }
            0xDA => break,
            0xE1 if b.get(p + 4..p + 10) == Some(&b"Exif\0\0"[..]) => exif = true,
            _ => {}
        }
        if len < 2 {
            break;
        }
        p += 2 + usize::from(len);
    }
    out
}

fn bmp_check(b: &[u8]) -> Check {
    let size = u32_le(b, 2).map(u64::from);
    let header = u32_le(b, 14);
    let holds = u32_le(b, 6) == Some(0)
        && matches!(header, Some(12 | 40 | 52 | 56 | 64 | 108 | 124))
        && size.is_some_and(|s| s >= 14 + u64::from(header.unwrap_or(0)) && within(b, s).is_some());
    agrees(holds, "file size", 2)
}

fn bmp_extent(b: &[u8]) -> Option<usize> {
    within(b, u64::from(u32_le(b, 2)?))
}

/// The info header: the width, the height, the bits of a pixel and the
/// channels in them, the compression, and whether the rows run top down.
fn bmp_fields(b: &[u8]) -> Vec<Field> {
    let Some(header) = u32_le(b, 14) else { return Vec::new() };
    let (width, height, bits, compression) = if header == 12 {
        (u16_le(b, 18).map(i64::from), u16_le(b, 20).map(i64::from), u16_le(b, 24), Some(0))
    } else {
        (u32_le(b, 18).map(|w| i64::from(w as i32)), u32_le(b, 22).map(|h| i64::from(h as i32)), u16_le(b, 28), u32_le(b, 30))
    };
    let (Some(width), Some(height), Some(bits)) = (width, height, bits) else { return Vec::new() };
    let mut out = vec![Field::int("width", width.unsigned_abs()), Field::int("height", height.unsigned_abs())];
    let alpha = compression == Some(6) || (header >= 108 && u32_le(b, 66).is_some_and(|mask| mask != 0));
    let (channels, model) = match bits {
        1 | 2 | 4 | 8 => (1u8, "palette"),
        16 | 24 => (3, "rgb"),
        32 if alpha => (4, "rgba"),
        32 => (4, "rgb"),
        _ => (0, ""),
    };
    if channels > 0 {
        out.push(Field::int("channels", channels));
        if bits != 16 {
            out.push(Field::int("bits_per_channel", if channels == 1 { bits } else { 8 }));
        }
        out.push(Field::text("color", model));
    }
    out.push(Field::int("bits_per_pixel", bits));
    let method = match compression {
        Some(0) => "none",
        Some(1) => "rle8",
        Some(2) => "rle4",
        Some(3) => "bitfields",
        Some(4) => "jpeg",
        Some(5) => "png",
        Some(6) => "alpha_bitfields",
        _ => "",
    };
    if !method.is_empty() {
        out.push(Field::text("compression", method));
    }
    out.push(Field::flag("top_down", height < 0));
    out
}

fn webp_check(b: &[u8]) -> Check {
    agrees(b.get(8..12) == Some(&b"WEBP"[..]), "form type", 8)
}

/// The first chunk: a VP8 frame's width and height, a VP8L image's with
/// whether it has alpha, or a VP8X header's canvas with its flags.
fn webp_fields(b: &[u8]) -> Vec<Field> {
    let mut out = Vec::new();
    match b.get(12..16) {
        Some(b"VP8 ") if b.get(23..26) == Some(&[0x9D, 0x01, 0x2A][..]) => {
            if let (Some(w), Some(h)) = (u16_le(b, 26), u16_le(b, 28)) {
                out.extend([
                    Field::int("width", w & 0x3FFF),
                    Field::int("height", h & 0x3FFF),
                    Field::int("channels", 3u8),
                    Field::int("bits_per_channel", 8u8),
                    Field::text("color", "ycbcr"),
                    Field::flag("lossless", false),
                    Field::flag("alpha", false),
                ]);
            }
        }
        Some(b"VP8L") if b.get(20) == Some(&0x2F) => {
            if let Some(bits) = u32_le(b, 21) {
                let alpha = (bits >> 28) & 1 == 1;
                out.extend([
                    Field::int("width", (bits & 0x3FFF) + 1),
                    Field::int("height", ((bits >> 14) & 0x3FFF) + 1),
                    Field::int("channels", if alpha { 4u8 } else { 3 }),
                    Field::int("bits_per_channel", 8u8),
                    Field::text("color", if alpha { "rgba" } else { "rgb" }),
                    Field::flag("lossless", true),
                    Field::flag("alpha", alpha),
                ]);
            }
        }
        Some(b"VP8X") => {
            if let (Some(&flags), Some(w), Some(h)) = (b.get(20), u24_le(b, 24), u24_le(b, 27)) {
                out.extend([
                    Field::int("width", w + 1),
                    Field::int("height", h + 1),
                    Field::flag("alpha", flags & 0x10 != 0),
                    Field::flag("animated", flags & 0x02 != 0),
                    Field::flag("exif", flags & 0x08 != 0),
                ]);
            }
        }
        _ => {}
    }
    out
}

fn wav_check(b: &[u8]) -> Check {
    agrees(b.get(8..12) == Some(&b"WAVE"[..]), "form type", 8)
}

/// The chunks of the RIFF form `b` after its form type: each one's id, where
/// its bytes start and how many the header says, in order, ending at the
/// first header the input cuts short.
fn riff_chunks(b: &[u8]) -> impl Iterator<Item = (&[u8], usize, usize)> {
    let mut p = 12usize;
    std::iter::from_fn(move || {
        let (id, size) = (b.get(p..p.checked_add(4)?)?, u32_le(b, p + 4)?);
        let (start, size) = (p + 8, size as usize);
        // The next header is past the bytes and the pad byte of an odd size;
        // past what a usize counts there is none.
        p = start.checked_add(size).and_then(|n| n.checked_add(size & 1)).unwrap_or(usize::MAX);
        Some((id, start, size))
    })
}

/// What the wav lens reads of a WAV file.
pub(crate) struct WavData {
    /// Where the data chunk's bytes start, and how many of them the input
    /// has.
    pub(crate) start: usize,
    pub(crate) len: usize,
    /// How far the RIFF form runs; the input's end where it says further.
    pub(crate) read: usize,
    /// The fmt chunk's fields, as [`wav_fields`] reads them.
    pub(crate) fields: Vec<Field>,
}

/// The data chunk of the WAV file `b`, for the wav lens.
///
/// # Errors
///
/// No RIFF form of type WAVE opens `b`, no data chunk comes before the input
/// ends, or no fmt chunk before the data says how the samples are laid out.
pub(crate) fn wav_data(b: &[u8]) -> Result<WavData, String> {
    if !(b.starts_with(b"RIFF") && b.get(8..12) == Some(&b"WAVE"[..])) {
        return Err("no RIFF form of type WAVE".to_string());
    }
    let Some((start, size)) = riff_chunks(b).find(|(id, _, _)| *id == b"data").map(|(_, start, size)| (start, size)) else {
        return Err("no data chunk".to_string());
    };
    let fields = wav_fields(b);
    if fields.is_empty() {
        return Err("no fmt chunk before the data".to_string());
    }
    let len = size.min(b.len().saturating_sub(start));
    Ok(WavData { start, len, read: riff_extent(b).unwrap_or(b.len()), fields })
}

/// The fmt chunk: the encoding, the sample rate, the channels and the bits
/// of a sample; and from the data chunk's size, the samples and the seconds
/// they play for.
fn wav_fields(b: &[u8]) -> Vec<Field> {
    let (mut format, mut data) = (None, None);
    for (id, start, size) in riff_chunks(b) {
        match id {
            b"fmt " => format = Some(start),
            b"data" => {
                data = Some(size as u64);
                break;
            }
            _ => {}
        }
    }
    let Some(f) = format else { return Vec::new() };
    let (Some(mut tag), Some(channels), Some(rate), Some(align), Some(bits)) =
        (u16_le(b, f), u16_le(b, f + 2), u32_le(b, f + 4), u16_le(b, f + 12), u16_le(b, f + 14))
    else {
        return Vec::new();
    };
    if tag == 0xFFFE && let Some(sub) = u16_le(b, f + 24) {
        tag = sub;
    }
    let encoding = match tag {
        1 => "pcm",
        2 => "adpcm",
        3 => "float",
        6 => "alaw",
        7 => "mulaw",
        0x11 => "ima_adpcm",
        0x55 => "mp3",
        _ => "",
    };
    let encoding = if encoding.is_empty() { format!("0x{tag:x}") } else { encoding.to_string() };
    let mut out = vec![
        Field::text("encoding", encoding),
        Field::int("sample_rate", rate),
        Field::int("channels", channels),
        Field::int("bits_per_sample", bits),
    ];
    if let Some(size) = data && align > 0 {
        let samples = size / u64::from(align);
        out.push(Field::int("samples", samples));
        if rate > 0 {
            out.push(Field::num("duration", samples as f64 / f64::from(rate), 3));
        }
    }
    out
}

fn riff_extent(b: &[u8]) -> Option<usize> {
    within(b, 8 + u64::from(u32_le(b, 4)?))
}

fn flac_check(b: &[u8]) -> Check {
    agrees(b.get(4).is_some_and(|&t| t & 0x7F == 0), "stream info block", 4)
}

/// An ID3v2 tag with the `fLaC` marker and the stream info block after it.
fn tagged_flac_check(b: &[u8]) -> Check {
    let tag = crate::mp3::id3v2_len(b);
    agrees(tag > 0 && b.get(tag..tag + 4) == Some(&b"fLaC"[..]) && b.get(tag + 4).is_some_and(|&t| t & 0x7F == 0), "fLaC marker after the tag", tag)
}

/// The stream info block after the ID3v2 tag.
fn tagged_flac_fields(b: &[u8]) -> Vec<Field> {
    let tag = crate::mp3::id3v2_len(b);
    b.get(tag..).map_or_else(Vec::new, flac_fields)
}

/// The first MPEG audio frame of `layer`, behind an ID3v2 tag or at the
/// start, as [`crate::mp3::stream`] finds it.
fn mpeg_audio_check(b: &[u8], layer: u8) -> Check {
    match crate::mp3::stream(b) {
        Some(found) if found.header.layer == layer => Check::Agrees("frame header", found.first),
        _ => Check::Refutes,
    }
}

fn mp3_check(b: &[u8]) -> Check {
    mpeg_audio_check(b, 3)
}

fn mp2_check(b: &[u8]) -> Check {
    mpeg_audio_check(b, 2)
}

fn mp1_check(b: &[u8]) -> Check {
    mpeg_audio_check(b, 1)
}

/// The first frame's header and the tag, as [`crate::mp3::fields`] reads
/// them.
fn mpeg_audio_fields(b: &[u8]) -> Vec<Field> {
    match crate::mp3::stream(b) {
        Some(found) => crate::mp3::fields(&found, b),
        None => Vec::new(),
    }
}

/// The EBML header's DocType is `doc_type`.
fn ebml_check(b: &[u8], doc_type: &str) -> Check {
    match crate::ebml::header(b) {
        Some(head) if head.doc_type == doc_type => Check::Agrees("doc type", head.doc_type_at),
        _ => Check::Refutes,
    }
}

fn mkv_check(b: &[u8]) -> Check {
    ebml_check(b, "matroska")
}

fn webm_check(b: &[u8]) -> Check {
    ebml_check(b, "webm")
}

/// The form type at 8 is `AVI `.
fn avi_check(b: &[u8]) -> Check {
    agrees(b.get(8..12) == Some(&b"AVI "[..]), "form type", 8)
}

/// Version 1 and a header of at least nine bytes.
fn flv_check(b: &[u8]) -> Check {
    agrees(crate::flv::is_flv(b), "version and header size", 3)
}

/// The packets of a transport stream, the first with its sync byte at
/// `offset`. Fewer than eight packets agree by chance near the end of some
/// binary data, so they must be the whole of `b` or have the table that names
/// the programs.
fn mpegts_at(b: &[u8], offset: usize) -> Check {
    let named = || crate::mpegts::read(b).is_some_and(|stream| !stream.programs.is_empty());
    match crate::mpegts::packet_size(b) {
        Some((size, at)) if at == offset && (b.len() >= 8 * size || b.len().is_multiple_of(size) || named()) => Check::Agrees("sync bytes", if b.len() > size { size + at } else { at }),
        _ => Check::Refutes,
    }
}

fn mpegts_check(b: &[u8]) -> Check {
    mpegts_at(b, 0)
}

fn mpegts_timed_check(b: &[u8]) -> Check {
    mpegts_at(b, 4)
}

/// The stream info block: the sample rate, the channels, the bits of a
/// sample, and the samples with the seconds they play for.
fn flac_fields(b: &[u8]) -> Vec<Field> {
    let Some(v) = u64_be(b, 18) else { return Vec::new() };
    let (rate, channels, bits, samples) = (v >> 44, ((v >> 41) & 7) + 1, ((v >> 36) & 0x1F) + 1, v & 0xF_FFFF_FFFF);
    let mut out = vec![
        Field::text("encoding", "flac"),
        Field::int("sample_rate", rate),
        Field::int("channels", channels),
        Field::int("bits_per_sample", bits),
    ];
    if samples > 0 {
        out.push(Field::int("samples", samples));
        if rate > 0 {
            out.push(Field::num("duration", samples as f64 / rate as f64, 3));
        }
    }
    out
}

/// The first packet of the first page, where a stream's codec header is,
/// and its offset.
fn ogg_packet(b: &[u8]) -> Option<(usize, &[u8])> {
    let at = 27 + usize::from(*b.get(26)?);
    Some((at, b.get(at..)?))
}

/// Whether the first packet opens a Theora, a Dirac or an OGM video stream.
fn ogg_video(b: &[u8]) -> bool {
    ogg_packet(b).is_some_and(|(_, p)| p.starts_with(b"\x80theora") || p.starts_with(b"BBCD") || p.starts_with(b"\x01video"))
}

/// Whether the page is version 0 with no reserved flag set.
fn ogg_page(b: &[u8]) -> bool {
    b.get(4) == Some(&0) && b.get(5).is_some_and(|&f| f & 0xF8 == 0)
}

/// The page, and the first packet where it opens an audio codec's header;
/// a video codec's header refutes this entry for the video one.
fn ogg_check(b: &[u8]) -> Check {
    if !ogg_page(b) || ogg_video(b) {
        return Check::Refutes;
    }
    let headers: [(&'static [u8], &'static str); 4] = [
        (b"\x01vorbis", "vorbis identification header"),
        (b"OpusHead", "opus head"),
        (b"\x7FFLAC", "flac mapping header"),
        (b"Speex   ", "speex header"),
    ];
    if let Some((at, p)) = ogg_packet(b)
        && let Some(&(_, name)) = headers.iter().find(|(magic, _)| p.starts_with(magic))
    {
        return Check::Agrees(name, at);
    }
    Check::Agrees("page version and flags", 4)
}

fn ogg_video_check(b: &[u8]) -> Check {
    match ogg_packet(b) {
        Some((at, p)) if ogg_page(b) && p.starts_with(b"\x80theora") => Check::Agrees("theora identification header", at),
        Some((at, p)) if ogg_page(b) && p.starts_with(b"BBCD") => Check::Agrees("dirac sequence header", at),
        Some((at, p)) if ogg_page(b) && p.starts_with(b"\x01video") => Check::Agrees("ogm video stream header", at),
        _ => Check::Refutes,
    }
}

fn midi_check(b: &[u8]) -> Check {
    agrees(u32_be(b, 4) == Some(6), "header length", 4)
}

/// The header chunk: the format, the tracks, and the division of time, in
/// ticks of a beat or in frames of a second and ticks of a frame.
fn midi_fields(b: &[u8]) -> Vec<Field> {
    let (Some(format), Some(tracks), Some(division)) = (u16_be(b, 8), u16_be(b, 10), u16_be(b, 12)) else {
        return Vec::new();
    };
    let mut out = vec![Field::int("format", format), Field::int("tracks", tracks)];
    if division & 0x8000 == 0 {
        out.push(Field::int("ticks_per_beat", division));
    } else {
        out.push(Field::int("frames_per_second", 256 - (division >> 8)));
        out.push(Field::int("ticks_per_frame", division & 0xFF));
    }
    out
}

fn rmi_check(b: &[u8]) -> Check {
    agrees(b.get(8..12) == Some(&b"RMID"[..]), "form type", 8)
}

/// The header chunk of the MIDI file in the data chunk.
fn rmi_fields(b: &[u8]) -> Vec<Field> {
    match crate::midi::rmi_data(b) {
        Ok((start, len, _)) => midi_fields(&b[start..start + len]),
        Err(_no_data_chunk) => Vec::new(),
    }
}

/// The end of the last chunk, walking the chunks by their lengths.
fn midi_extent(b: &[u8]) -> Option<usize> {
    let mut p = 0usize;
    loop {
        let named = b.get(p..p.checked_add(4)?).is_some_and(|t| t.iter().all(u8::is_ascii_alphabetic));
        match u32_be(b, p + 4) {
            Some(len) if named => p = p.checked_add(8)?.checked_add(len as usize)?,
            _ => return (p <= b.len()).then_some(p),
        }
    }
}

fn pdf_check(b: &[u8]) -> Check {
    let holds = b.get(5).is_some_and(u8::is_ascii_digit)
        && b.get(6) == Some(&b'.')
        && b.get(7).is_some_and(u8::is_ascii_digit);
    agrees(holds, "version", 5)
}

/// The end of the last end-of-file marker and the line break after it.
fn pdf_extent(b: &[u8]) -> Option<usize> {
    let mut end = crate::byte_simd::find_all(b, b"%%EOF").last()? + 5;
    if b.get(end) == Some(&b'\r') {
        end += 1;
    }
    if b.get(end) == Some(&b'\n') {
        end += 1;
    }
    Some(end)
}

/// The version after `%PDF-`, whether the document is linearized for
/// reading a page at a time, and whether it is encrypted.
fn pdf_fields(b: &[u8]) -> Vec<Field> {
    let mut out = Vec::new();
    if let Some(version) = b.get(5..8) {
        out.push(Field::text("version", String::from_utf8_lossy(version)));
    }
    let head = &b[..b.len().min(1024)];
    out.push(Field::flag("linearized", crate::byte_simd::find(head, b"/Linearized").is_some()));
    out.push(Field::flag("encrypted", crate::byte_simd::find(b, b"/Encrypt").is_some()));
    out
}

fn zip_check(b: &[u8]) -> Check {
    let methods = [0u16, 1, 2, 3, 4, 5, 6, 8, 9, 10, 12, 14, 18, 19, 20, 93, 94, 95, 96, 97, 98, 99];
    let holds = u16_le(b, 4).is_some_and(|v| v <= 63) && u16_le(b, 8).is_some_and(|m| methods.contains(&m));
    agrees(holds, "compression method", 8)
}

fn zip_empty_check(b: &[u8]) -> Check {
    let holds = u16_le(b, 10) == Some(0) && u16_le(b, 20).is_some_and(|c| within(b, 22 + u64::from(c)).is_some());
    agrees(holds, "entry count", 10)
}

fn zip_spanned_check(b: &[u8]) -> Check {
    agrees(b.get(4..8) == Some(&b"PK\x03\x04"[..]), "local file header", 4)
}

/// The first end-of-central-directory record whose comment the bytes
/// contain, and its end.
fn zip_end(b: &[u8]) -> Option<(usize, usize)> {
    crate::byte_simd::find_all(b, b"PK\x05\x06")
        .into_iter()
        .find_map(|at| Some((at, within(b, at as u64 + 22 + u64::from(u16_le(b, at + 20)?))?)))
}

fn zip_extent(b: &[u8]) -> Option<usize> {
    zip_end(b).map(|(_, end)| end)
}

/// The name of a compression method.
fn zip_method(method: u16) -> String {
    let name = match method {
        0 => "store",
        1 => "shrink",
        2..=5 => "reduce",
        6 => "implode",
        8 => "deflate",
        9 => "deflate64",
        12 => "bzip2",
        14 => "lzma",
        93 => "zstd",
        95 => "xz",
        96 => "jpeg",
        97 => "wavpack",
        98 => "ppmd",
        99 => "aes",
        other => return other.to_string(),
    };
    name.to_string()
}

/// The entries the end record counts, and from the first local header its
/// method, whether it is encrypted, and its name.
fn zip_fields(b: &[u8]) -> Vec<Field> {
    let mut out = Vec::new();
    if let Some((at, _)) = zip_end(b)
        && let Some(entries) = u16_le(b, at + 10)
    {
        out.push(Field::int("entries", entries));
    }
    if let (Some(flags), Some(method), Some(len)) = (u16_le(b, 6), u16_le(b, 8), u16_le(b, 26)) {
        out.push(Field::text("method", zip_method(method)));
        out.push(Field::flag("encrypted", flags & 1 == 1));
        if len > 0 && let Some(name) = b.get(30..30 + usize::from(len)) {
            out.push(Field::text("first_entry", String::from_utf8_lossy(name)));
        }
    }
    out
}

fn zip_empty_fields(b: &[u8]) -> Vec<Field> {
    match u16_le(b, 10) {
        Some(entries) => vec![Field::int("entries", entries)],
        None => Vec::new(),
    }
}

fn zip_spanned_fields(b: &[u8]) -> Vec<Field> {
    match b.get(4..) {
        Some(rest) => zip_fields(rest),
        None => Vec::new(),
    }
}

/// The header's byte order, version and sector shifts, as
/// [`crate::cfb::header`] reads them.
fn cfb_check(b: &[u8]) -> Check {
    agrees(crate::cfb::header(b).is_ok(), "version and sector shift", 26)
}

fn cfb_extent(b: &[u8]) -> Option<usize> {
    crate::cfb::extent(b)
}

/// The version, the sector size, how many streams and storages the directory
/// has, and the root entry's class identifier.
fn cfb_fields(b: &[u8]) -> Vec<Field> {
    crate::cfb::fields(b)
}

/// The deflate method, flags with no reserved bit set, an extra-flags byte
/// gzip writes (0, 2 or 4) and an operating system it names: 0 to 13, 19,
/// which zlib writes on macOS, or 255 for unknown.
fn gzip_check(b: &[u8]) -> Check {
    let holds = b.get(2) == Some(&8)
        && b.get(3).is_some_and(|&f| f & 0xE0 == 0)
        && matches!(b.get(8), Some(0 | 2 | 4))
        && matches!(b.get(9), Some(0..=13 | 19 | 255));
    agrees(holds, "header fields", 2)
}

/// The header: the deflate method, the operating system, the time of the
/// original file where one is given, in seconds since 1970, and its name
/// where the flags say there is one.
fn gzip_fields(b: &[u8]) -> Vec<Field> {
    let mut out = vec![Field::text("method", "deflate")];
    let (Some(&flags), Some(modified), Some(&os)) = (b.get(3), u32_le(b, 4), b.get(9)) else { return out };
    let system = match os {
        0 => "fat",
        1 => "amiga",
        2 => "vms",
        3 => "unix",
        4 => "vm/cms",
        5 => "atari",
        6 => "hpfs",
        7 => "macintosh",
        8 => "z-system",
        9 => "cp/m",
        10 => "tops-20",
        11 => "ntfs",
        12 => "qdos",
        13 => "riscos",
        19 => "macos",
        _ => "unknown",
    };
    out.push(Field::text("operating_system", system));
    if modified > 0 {
        out.push(Field::int("modified", modified));
    }
    if flags & 0x08 != 0 {
        let mut p = 10;
        if flags & 0x04 != 0 {
            p += 2 + u16_le(b, 10).map_or(0, usize::from);
        }
        if let Some(rest) = b.get(p..)
            && let Some(end) = rest.iter().position(|&c| c == 0)
        {
            out.push(Field::text("name", String::from_utf8_lossy(&rest[..end])));
        }
    }
    out
}

fn bzip2_check(b: &[u8]) -> Check {
    let block = matches!(b.get(4..10), Some([0x31, 0x41, 0x59, 0x26, 0x53, 0x59] | [0x17, 0x72, 0x45, 0x38, 0x50, 0x90]));
    agrees(b.get(3).is_some_and(|c| (b'1'..=b'9').contains(c)) && block, "block magic", 4)
}

/// The block size the level digit gives, in bytes.
fn bzip2_fields(b: &[u8]) -> Vec<Field> {
    let mut out = vec![Field::text("method", "bzip2")];
    if let Some(&level) = b.get(3)
        && level.is_ascii_digit()
    {
        out.push(Field::int("block_size", u64::from(level - b'0') * 100_000));
    }
    out
}

fn xz_check(b: &[u8]) -> Check {
    agrees(b.get(6) == Some(&0) && b.get(7).is_some_and(|&f| f & 0xF0 == 0), "stream flags", 6)
}

/// The major version is 0 and the signature header's CRC-32 matches its
/// fields, which place the header inside the data.
fn sevenzip_check(b: &[u8]) -> Check {
    agrees(crate::sevenzip::is_7z(b) && crate::sevenzip::extent(b).is_some(), "signature header", 6)
}

/// What the archive's header says: the format version, the files it lists,
/// the first folder's coders as 7-Zip names them, and whether the header or
/// a member is encrypted.
fn sevenzip_fields(b: &[u8]) -> Vec<Field> {
    match crate::sevenzip::info(b) {
        Ok(info) => vec![
            Field::text("version", format!("0.{}", info.version)),
            Field::int("entries", info.files as u64),
            Field::text("method", info.methods),
            Field::flag("encrypted", info.encrypted),
        ],
        Err(_header_the_walk_reports) => Vec::new(),
    }
}

/// The integrity check the stream flags name.
fn xz_fields(b: &[u8]) -> Vec<Field> {
    let check = match b.get(7).map(|f| f & 0x0F) {
        Some(0) => "none",
        Some(1) => "crc32",
        Some(4) => "crc64",
        Some(10) => "sha256",
        _ => return Vec::new(),
    };
    vec![Field::text("check", check)]
}

fn zstd_check(b: &[u8]) -> Check {
    agrees(b.get(4).is_some_and(|&d| d & 0x08 == 0), "frame header", 4)
}

/// The frame header: the content size where it is given, whether a
/// checksum ends the frame, and whether a dictionary is named.
fn zstd_fields(b: &[u8]) -> Vec<Field> {
    let Some(&d) = b.get(4) else { return Vec::new() };
    let single = d & 0x20 != 0;
    let mut out = vec![Field::text("method", "zstd")];
    let p = 5 + usize::from(!single) + [0, 1, 2, 4][usize::from(d & 3)];
    let size = match (d >> 6, single) {
        (0, false) => None,
        (0, true) => b.get(p).map(|&s| u64::from(s)),
        (1, _) => u16_le(b, p).map(|s| u64::from(s) + 256),
        (2, _) => u32_le(b, p).map(u64::from),
        _ => u64_le(b, p),
    };
    if let Some(size) = size {
        out.push(Field::int("content_size", size));
    }
    out.push(Field::flag("checksum", d & 0x04 != 0));
    out.push(Field::flag("dictionary", d & 3 != 0));
    out
}

/// An octal field of a tar header: digits after any leading spaces, ended
/// by a space or a NUL.
fn octal(field: &[u8]) -> Option<u64> {
    let digits = field.trim_ascii_start();
    let digits = digits.iter().position(|&c| c == b' ' || c == 0).map_or(digits, |end| &digits[..end]);
    if digits.is_empty() || !digits.iter().all(|c| (b'0'..=b'7').contains(c)) {
        return None;
    }
    digits.iter().try_fold(0u64, |n, &c| n.checked_mul(8)?.checked_add(u64::from(c - b'0')))
}

fn tar_check(b: &[u8]) -> Check {
    agrees(crate::archive::checksum_matches(b), "header checksum", 148)
}

/// The end of the two zero blocks after the last entry, walking the entries
/// by the sizes their headers give; the end of the last entry where the
/// bytes end there.
fn tar_extent(b: &[u8]) -> Option<usize> {
    let mut p = 0usize;
    loop {
        let Some(header) = b.get(p..p.checked_add(512)?) else {
            return (p == b.len()).then_some(p);
        };
        if header.iter().all(|&c| c == 0) {
            return Some((p + 1024).min(b.len()));
        }
        let blocks = octal(&header[124..136])?.div_ceil(512).checked_mul(512)?;
        p = within(b, (p as u64 + 512).checked_add(blocks)?)?;
    }
}

/// The format the magic, the version and the first entry's type name, the
/// entries the headers count, and the first entry's name.
fn tar_fields(b: &[u8]) -> Vec<Field> {
    let format = match (b.get(257..263), b.get(263..265)) {
        (Some(b"ustar\0"), Some(b"00")) if matches!(b.get(156), Some(b'x' | b'g')) => "pax",
        (Some(b"ustar\0"), _) => "posix",
        (Some(b"ustar "), _) => "gnu",
        _ => "ustar",
    };
    let mut out = vec![Field::text("format", format)];
    let (mut p, mut entries) = (0usize, 0u64);
    while let Some(header) = b.get(p..p + 512) {
        if header.iter().all(|&c| c == 0) {
            break;
        }
        entries += 1;
        let Some(blocks) = octal(&header[124..136]).and_then(|size| size.div_ceil(512).checked_mul(512)) else { break };
        let Some(next) = (p as u64 + 512).checked_add(blocks).and_then(|n| within(b, n)) else { break };
        p = next;
    }
    out.push(Field::int("entries", entries));
    if let Some(name) = b.get(..100) {
        let end = name.iter().position(|&c| c == 0).unwrap_or(100);
        if end > 0 {
            out.push(Field::text("first_entry", String::from_utf8_lossy(&name[..end])));
        }
    }
    out
}

fn pe_check(b: &[u8]) -> Check {
    let header = u32_le(b, 0x3C).map(|h| h as usize);
    agrees(header.is_some_and(|h| b.get(h..h + 4) == Some(&b"PE\0\0"[..])), "PE header", header.unwrap_or(0x3C))
}

/// The end of the last section's data, of the headers, and of an
/// Authenticode signature, whichever is furthest.
fn pe_extent(b: &[u8]) -> Option<usize> {
    let coff = u32_le(b, 0x3C)? as usize + 4;
    let sections = usize::from(u16_le(b, coff + 2)?);
    let optional = coff + 20;
    let table = optional + usize::from(u16_le(b, coff + 16)?);
    let mut end = u64::from(u32_le(b, optional + 60)?);
    for k in 0..sections {
        let at = table + 40 * k;
        end = end.max(u64::from(u32_le(b, at + 20)?) + u64::from(u32_le(b, at + 16)?));
    }
    // The certificate table, the fifth data directory, is a file offset.
    let directories = match u16_le(b, optional)? {
        0x10B => optional + 96,
        0x20B => optional + 112,
        _ => return within(b, end),
    };
    if let (Some(offset), Some(size)) = (u32_le(b, directories + 32), u32_le(b, directories + 36)) {
        end = end.max(u64::from(offset) + u64::from(size));
    }
    within(b, end)
}

/// The name of a machine a COFF header names.
pub(crate) fn pe_machine(machine: u16) -> &'static str {
    match machine {
        0x14C => "x86",
        0x8664 => "x86-64",
        0x1C0 | 0x1C4 => "arm",
        0xAA64 => "arm64",
        0x200 => "ia64",
        0x5032 => "riscv32",
        0x5064 => "riscv64",
        0x6264 => "loongarch64",
        0x1F0 => "powerpc",
        0x166 => "mips",
        _ => "unknown",
    }
}

/// The COFF header the MZ header points at: the machine, the bits the
/// optional header's magic gives, the kind, the sections and the subsystem.
fn pe_fields(b: &[u8]) -> Vec<Field> {
    let Some(coff) = u32_le(b, 0x3C).map(|h| h as usize + 4) else { return Vec::new() };
    let (Some(machine), Some(sections), Some(characteristics)) = (u16_le(b, coff), u16_le(b, coff + 2), u16_le(b, coff + 18)) else {
        return Vec::new();
    };
    let mut out = vec![Field::text("architecture", pe_machine(machine))];
    let optional = coff + 20;
    match u16_le(b, optional) {
        Some(0x10B) => out.push(Field::int("bits", 32u8)),
        Some(0x20B) => out.push(Field::int("bits", 64u8)),
        _ => {}
    }
    out.push(Field::text("byte_order", "little"));
    out.push(Field::text("kind", if characteristics & 0x2000 != 0 { "library" } else { "executable" }));
    out.push(Field::int("sections", sections));
    let subsystem = match u16_le(b, optional + 68) {
        Some(1) => "native",
        Some(2) => "gui",
        Some(3) => "console",
        Some(5) => "os2",
        Some(7) => "posix",
        Some(9) => "ce",
        Some(10) => "efi_application",
        Some(11) => "efi_boot_driver",
        Some(12) => "efi_runtime_driver",
        Some(13) => "efi_rom",
        Some(14) => "xbox",
        Some(16) => "boot_application",
        _ => "",
    };
    if !subsystem.is_empty() {
        out.push(Field::text("subsystem", subsystem));
    }
    out
}

fn elf_check(b: &[u8]) -> Check {
    let holds = matches!(b.get(4), Some(1 | 2)) && matches!(b.get(5), Some(1 | 2)) && b.get(6) == Some(&1);
    agrees(holds, "class, byte order and version", 4)
}

/// The end of the section header table or of the program header table,
/// whichever is further.
fn elf_extent(b: &[u8]) -> Option<usize> {
    let little = *b.get(5)? == 1;
    let half = |at| if little { u16_le(b, at) } else { u16_be(b, at) }.map(u64::from);
    let word = |at| if little { u32_le(b, at) } else { u32_be(b, at) }.map(u64::from);
    let wide = |at| if little { u64_le(b, at) } else { u64_be(b, at) };
    let (ph, sh, ph_size, ph_count, sh_size, sh_count) = match *b.get(4)? {
        1 => (word(0x1C)?, word(0x20)?, half(0x2A)?, half(0x2C)?, half(0x2E)?, half(0x30)?),
        _ => (wide(0x20)?, wide(0x28)?, half(0x36)?, half(0x38)?, half(0x3A)?, half(0x3C)?),
    };
    let end = (ph.checked_add(ph_size * ph_count)?).max(sh.checked_add(sh_size * sh_count)?);
    within(b, end)
}

/// The name of a machine an ELF header names, `class` telling 32-bit RISC-V
/// from 64-bit.
pub(crate) fn elf_machine(machine: u16, class: u8) -> &'static str {
    match machine {
        3 => "x86",
        62 => "x86-64",
        40 => "arm",
        183 => "arm64",
        243 if class == 1 => "riscv32",
        243 => "riscv64",
        20 => "powerpc",
        21 => "powerpc64",
        8 => "mips",
        22 => "s390",
        2 => "sparc",
        43 => "sparc64",
        258 => "loongarch64",
        _ => "unknown",
    }
}

/// The identification and the header: the machine, the bits of the class,
/// the byte order, the type and the section count.
fn elf_fields(b: &[u8]) -> Vec<Field> {
    let (Some(&class), Some(&data)) = (b.get(4), b.get(5)) else { return Vec::new() };
    let little = data == 1;
    let half = |at| if little { u16_le(b, at) } else { u16_be(b, at) };
    let architecture = match half(18) {
        Some(machine) => elf_machine(machine, class),
        None => "unknown",
    };
    let kind = match half(16) {
        Some(1) => "object",
        Some(2) => "executable",
        Some(3) => "shared",
        Some(4) => "core",
        _ => "",
    };
    let mut out = vec![
        Field::text("architecture", architecture),
        Field::int("bits", if class == 2 { 64u8 } else { 32 }),
        Field::text("byte_order", if little { "little" } else { "big" }),
    ];
    if !kind.is_empty() {
        out.push(Field::text("kind", kind));
    }
    if let Some(sections) = half(if class == 2 { 0x3C } else { 0x30 }) {
        out.push(Field::int("sections", sections));
    }
    out
}

/// The name of a CPU type Mach-O names.
pub(crate) fn macho_cpu(cpu: u32) -> &'static str {
    match cpu {
        7 => "x86",
        0x0100_0007 => "x86-64",
        12 => "arm",
        0x0100_000C => "arm64",
        0x0200_000C => "arm64_32",
        18 => "powerpc",
        0x0100_0012 => "powerpc64",
        _ => "unknown",
    }
}

/// The header: the CPU type, the bits and the byte order the magic gives,
/// the file type and the load commands.
fn macho_fields(b: &[u8]) -> Vec<Field> {
    let little = matches!(b.first(), Some(0xCE | 0xCF));
    let bits = if b.first() == Some(&0xCF) || b.get(3) == Some(&0xCF) { 64u8 } else { 32 };
    let word = |at| if little { u32_le(b, at) } else { u32_be(b, at) };
    let (Some(cpu), Some(filetype)) = (word(4), word(12)) else { return Vec::new() };
    let kind = match filetype {
        1 => "object",
        2 => "executable",
        3 => "fvmlib",
        4 => "core",
        5 => "preload",
        6 => "library",
        7 => "dylinker",
        8 => "bundle",
        9 => "dsym",
        10 => "kext",
        11 => "fileset",
        _ => "",
    };
    let mut out = vec![
        Field::text("architecture", macho_cpu(cpu)),
        Field::int("bits", bits),
        Field::text("byte_order", if little { "little" } else { "big" }),
    ];
    if !kind.is_empty() {
        out.push(Field::text("kind", kind));
    }
    if let Some(commands) = word(16) {
        out.push(Field::int("load_commands", commands));
    }
    out
}

/// The architectures of a universal binary: how many, and their names.
fn fat_fields(b: &[u8]) -> Vec<Field> {
    let Some(count) = u32_be(b, 4) else { return Vec::new() };
    let names: Vec<&str> = (0..count as usize).map_while(|k| u32_be(b, 8 + 20 * k).map(macho_cpu)).collect();
    vec![Field::int("architectures", count), Field::text("architecture", names.join(","))]
}

fn macho_be_check(b: &[u8]) -> Check {
    agrees(u32_be(b, 12).is_some_and(|t| (1..=12).contains(&t)), "file type", 12)
}

fn macho_le_check(b: &[u8]) -> Check {
    agrees(u32_le(b, 12).is_some_and(|t| (1..=12).contains(&t)), "file type", 12)
}

/// A universal binary's architecture count, which is under 45, since a Java
/// class file opens with the same four bytes and its version there is 45 or
/// more, and the first architecture's CPU type: x86, x86-64, ARM, ARM64,
/// PowerPC or PowerPC 64.
fn fat_check(b: &[u8]) -> Check {
    let cpus = [7u32, 0x0100_0007, 12, 0x0100_000C, 18, 0x0100_0012];
    let holds = u32_be(b, 4).is_some_and(|n| (1..45).contains(&n)) && u32_be(b, 8).is_some_and(|cpu| cpus.contains(&cpu));
    agrees(holds, "first architecture's CPU type", 8)
}

/// A major version of 45 or more, with a minor version of 0 or 0xFFFF for
/// a preview from major 56 (Java 12) on and any minor before it, a constant
/// pool of one entry at least, and a first entry with a tag a constant pool
/// can have.
fn class_check(b: &[u8]) -> Check {
    let holds = u16_be(b, 6).is_some_and(|major| major >= 45)
        && (u16_be(b, 6).is_some_and(|major| major < 56) || matches!(u16_be(b, 4), Some(0 | 0xFFFF)))
        && u16_be(b, 8).is_some_and(|count| count >= 2)
        && matches!(b.get(10), Some(1 | 3..=12 | 15..=20));
    agrees(holds, "class file version", 6)
}

/// The version, the Java release it belongs to, and the constants.
fn class_fields(b: &[u8]) -> Vec<Field> {
    let (Some(minor), Some(major), Some(count)) = (u16_be(b, 4), u16_be(b, 6), u16_be(b, 8)) else { return Vec::new() };
    let java = if major >= 49 { (major - 44).to_string() } else { format!("1.{}", major.saturating_sub(44)) };
    vec![
        Field::text("architecture", "jvm"),
        Field::text("version", format!("{major}.{minor}")),
        Field::text("java", java),
        Field::int("constants", count.saturating_sub(1)),
    ]
}

fn wasm_check(b: &[u8]) -> Check {
    agrees(u32_le(b, 4) == Some(1), "version", 4)
}

/// Where the section at `at` ends: its number, 0 to 13, the length of its
/// contents, which is never 0, and the contents.
fn wasm_section(b: &[u8], at: usize) -> Option<u64> {
    let (len, contents) = b.get(at).filter(|&&number| number <= 13).and_then(|_| leb128(b, at + 1)).filter(|&(len, _)| len > 0)?;
    len.checked_add(contents as u64)
}

/// The end of the last section; none where the input ends inside it.
fn wasm_extent(b: &[u8]) -> Option<usize> {
    let mut at = 8;
    while let Some(end) = wasm_section(b, at) {
        at = within(b, end)?;
    }
    Some(at)
}

fn wasm_fields(b: &[u8]) -> Vec<Field> {
    let mut out = vec![Field::text("architecture", "wasm")];
    if let Some(version) = u32_le(b, 4) {
        out.push(Field::int("version", version));
    }
    out
}

/// The page size, which is a power of two from 512 to 32768, or 1 for 65536.
fn sqlite_page(b: &[u8]) -> Option<u64> {
    match u16_be(b, 16)? {
        1 => Some(65536),
        size if size >= 512 && size.is_power_of_two() => Some(u64::from(size)),
        _ => None,
    }
}

fn sqlite_check(b: &[u8]) -> Check {
    agrees(sqlite_page(b).is_some(), "page size", 16)
}

fn sqlite_extent(b: &[u8]) -> Option<usize> {
    let pages = u64::from(u32_be(b, 28)?);
    if pages == 0 {
        return None;
    }
    within(b, sqlite_page(b)?.checked_mul(pages)?)
}

/// The header: the page size, the pages where the header's count is
/// current, the text encoding, the journal mode and the library version.
fn sqlite_fields(b: &[u8]) -> Vec<Field> {
    let mut out = Vec::new();
    if let Some(page) = sqlite_page(b) {
        out.push(Field::int("page_size", page));
    }
    if let (Some(pages), Some(changes), Some(valid)) = (u32_be(b, 28), u32_be(b, 24), u32_be(b, 92))
        && pages > 0
        && changes == valid
    {
        out.push(Field::int("pages", pages));
    }
    // A database with no text written yet carries 0, which the engine reads
    // as UTF-8.
    let encoding = match u32_be(b, 56) {
        Some(0 | 1) => "utf-8",
        Some(2) => "utf-16le",
        Some(3) => "utf-16be",
        _ => "",
    };
    if !encoding.is_empty() {
        out.push(Field::text("encoding", encoding));
    }
    match b.get(18) {
        Some(1) => out.push(Field::text("journal", "rollback")),
        Some(2) => out.push(Field::text("journal", "wal")),
        _ => {}
    }
    if let Some(v) = u32_be(b, 96)
        && v > 0
    {
        out.push(Field::text("version", format!("{}.{}.{}", v / 1_000_000, v / 1000 % 1000, v % 1000)));
    }
    out
}

/// `f`'s type for `bytes`, where its signature opens them and its header
/// agrees, and how far it runs: what its header says, or, where the format
/// has an unwrap lens, what the lens read, the bytes it decodes to detected
/// inside it, with regions where `regions` asks for them. None where the
/// signature is absent or the header disagrees.
fn format_type(f: &Format, bytes: &[u8], regions: bool) -> Option<(DetectedType, Option<usize>)> {
    if !bytes.get(f.at..)?.starts_with(f.magic) {
        return None;
    }
    let Check::Agrees(field, at) = (f.check)(bytes) else {
        return None;
    };
    let mut fields = (f.fields)(bytes);
    let mut evidence = vec![format!("signature at {}", f.at), format!("{field} at {at}")];
    let mut extent = (f.extent)(bytes);
    let mut inner = None;
    if let Some(name) = f.lens
        && let Some(l) = crate::lens::lens(name)
        && let crate::lens::Op::Unwrap(unwrap) = l.op
    {
        match unwrap(bytes) {
            // A lens that hands the bytes on as they are leaves nothing in
            // them to detect, and the format runs as far as it says.
            Ok(crate::lens::Unwrapped { map, .. }) if map.is_identity() => {}
            Ok(crate::lens::Unwrapped { bytes: held, map, .. }) => {
                fields.push(Field::int("decoded_bytes", held.len() as u64));
                extent = Some(map.bytes_read());
                let made: &[Field] = match f.category {
                    Category::Image => &[Field::text(LAID_OUT_AS, "pixels")],
                    Category::Audio => &[Field::text(LAID_OUT_AS, "samples")],
                    _ => &[],
                };
                inner = Some(Box::new(detection_with(&held, regions, made)));
            }
            Err(why) => evidence.push(format!("the {name} lens cannot read it: {why}")),
        }
    }
    let found = DetectedType { name: f.name, what: f.what, category: f.category, strength: Strength::Confirmed, fields, evidence, lens: f.lens, inner };
    Some((found, extent))
}

/// `f` where its signature opens `input` and its header agrees, with how far
/// it runs; never where the format is binary and the input is text.
fn opening(f: &Format, input: &[u8], text: bool, regions: bool) -> Option<(DetectedType, Option<usize>)> {
    if f.binary && text {
        return None;
    }
    format_type(f, input, regions)
}

/// Whether `f`'s signature opens `input` and its header disagrees, so the
/// signature is a coincidence; never where the format is binary and the
/// input is text, which is not read for it.
fn refutes(f: &Format, input: &[u8], text: bool) -> bool {
    !(f.binary && text) && input.get(f.at..).is_some_and(|b| b.starts_with(f.magic)) && matches!((f.check)(input), Check::Refutes)
}

/// A zlib stream that is the whole of `input`, confirmed by a full inflate
/// whose Adler-32 matches, the bytes it decodes to detected inside it; `Err`
/// with why where a header checks but the stream does not read, and with
/// nothing where no zlib header opens the input.
fn zlib_type(input: &[u8], regions: bool) -> Result<DetectedType, Option<String>> {
    let (Some(&cmf), Some(&flg)) = (input.first(), input.get(1)) else {
        return Err(None);
    };
    if cmf & 0x0F != 8 || cmf >> 4 > 7 || (u32::from(cmf) * 256 + u32::from(flg)) % 31 != 0 || flg & 0x20 != 0 {
        return Err(None);
    }
    let Some(crate::lens::Op::Unwrap(unwrap)) = crate::lens::lens("zlib").map(|l| l.op) else {
        return Err(None);
    };
    let crate::lens::Unwrapped { bytes: held, map, .. } = match unwrap(input) {
        Ok(made) => made,
        Err(why) => return Err(Some(format!("a zlib header at 0 whose stream does not read: {why}"))),
    };
    if map.bytes_read() != input.len() {
        return Err(Some(format!("a zlib stream at 0 that ends at {}, before the input does", map.bytes_read())));
    }
    let level = match flg >> 6 {
        0 => "fastest",
        1 => "fast",
        2 => "default",
        _ => "best",
    };
    Ok(DetectedType {
        name: "zlib",
        what: "a zlib stream",
        category: Category::Compressed,
        strength: Strength::Read,
        fields: vec![
            Field::text("method", "deflate"),
            Field::int("window", 1u32 << (u32::from(cmf >> 4) + 8)),
            Field::text("level", level),
            Field::int("decoded_bytes", held.len() as u64),
        ],
        evidence: vec!["a header whose check passes".to_string(), format!("a whole inflate to {} bytes whose Adler-32 matches", held.len())],
        lens: Some("zlib"),
        inner: Some(Box::new(detection(&held, regions))),
    })
}

/// Text in an encoding other than UTF-8, or behind a byte order mark, and
/// how far it runs: the whole input, or, behind a mark, as far as the text
/// decodes. Its `inner` is left to [`detection`], which detects what the
/// text reads as.
fn encoded(input: &[u8]) -> Option<(DetectedType, usize)> {
    let (encoding, mark) = encoding::read_as(input);
    let extent = match encoding::marked_extent(input) {
        Some(extent) => extent,
        None => input.len(),
    };
    let (name, what) = match encoding {
        Encoding::Utf8 if mark == 0 => return None,
        Encoding::Utf8 => ("utf-8", "UTF-8 text behind a byte order mark"),
        Encoding::Utf16Le => ("utf-16le", "UTF-16 text, little-endian"),
        Encoding::Utf16Be => ("utf-16be", "UTF-16 text, big-endian"),
        Encoding::Utf32Le => ("utf-32le", "UTF-32 text, little-endian"),
        Encoding::Utf32Be => ("utf-32be", "UTF-32 text, big-endian"),
    };
    let (strength, evidence) = if mark > 0 {
        (Strength::Signature, "byte order mark at 0".to_string())
    } else {
        (Strength::Read, format!("a strict decode as {name}"))
    };
    let marked = DetectedType {
        name,
        what,
        category: Category::Text,
        strength,
        fields: vec![Field::text("encoding", name), Field::flag("byte_order_mark", mark > 0)],
        evidence: vec![evidence],
        lens: Some("text"),
        inner: None,
    };
    Some((marked, extent))
}

/// Where the svg root element opens, after an optional XML declaration,
/// processing instructions, comments and a doctype.
fn svg_root(b: &[u8]) -> Option<usize> {
    let mut i = 0;
    loop {
        i += b.get(i..)?.len() - b.get(i..)?.trim_ascii_start().len();
        let rest = b.get(i..)?;
        if rest.starts_with(b"<?") {
            i += crate::byte_simd::find(rest, b"?>")? + 2;
        } else if rest.starts_with(b"<!--") {
            i += crate::byte_simd::find(rest, b"-->")? + 3;
        } else if rest.starts_with(b"<!DOCTYPE") || rest.starts_with(b"<!doctype") {
            i += crate::byte_simd::find(rest, b">")? + 1;
        } else {
            break;
        }
    }
    svg_opens(b, i).then_some(i)
}

/// Whether an svg element opens at `i`.
fn svg_opens(b: &[u8], i: usize) -> bool {
    b.get(i..).is_some_and(|rest| rest.starts_with(b"<svg"))
        && matches!(b.get(i + 4), Some(b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/'))
}

/// The value of the attribute `attr`, given with its equals sign, in the
/// start tag `tag`: the name whole, after whitespace, and the value quoted.
fn attribute(tag: &[u8], attr: &[u8]) -> Option<String> {
    let mut from = 0;
    loop {
        let at = from + crate::byte_simd::find(&tag[from..], attr)?;
        from = at + 1;
        let whole = at > 0 && tag[at - 1].is_ascii_whitespace();
        let Some(&quote) = tag.get(at + attr.len()).filter(|&&q| whole && (q == b'"' || q == b'\'')) else { continue };
        let start = at + attr.len() + 1;
        let end = start + tag[start..].iter().position(|&c| c == quote)?;
        return Some(String::from_utf8_lossy(&tag[start..end]).into_owned());
    }
}

/// The width, the height and the viewBox the root element at `root`
/// gives, each as written.
fn svg_fields(b: &[u8], root: usize) -> Vec<Field> {
    let end = crate::byte_simd::find(&b[root..], b">").map_or(b.len(), |e| root + e);
    let tag = &b[root..end];
    let mut out = Vec::new();
    for (name, attr) in [("width", &b"width="[..]), ("height", b"height="), ("view_box", b"viewBox=")] {
        if let Some(value) = attribute(tag, attr) {
            out.push(Field::text(name, value));
        }
    }
    out
}

fn svg(input: &[u8]) -> Option<DetectedType> {
    let root = svg_root(input)?;
    let mut evidence = vec![format!("svg root element at {root}")];
    let body = input.trim_ascii_end();
    let closes = body.ends_with(b"</svg>");
    if closes {
        evidence.push(format!("closing tag at {}", body.len() - 6));
    }
    Some(DetectedType {
        name: "svg",
        what: "an SVG drawing",
        category: Category::Image,
        strength: if closes { Strength::Confirmed } else { Strength::Signature },
        fields: svg_fields(input, root),
        evidence,
        lens: None,
        inner: None,
    })
}

/// The offset past the JSON whitespace from `i`.
fn json_space(b: &[u8], mut i: usize) -> usize {
    while matches!(b.get(i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
        i += 1;
    }
    i
}

/// The offset past the JSON string that opens at `i`.
fn json_string_end(b: &[u8], i: usize) -> Option<usize> {
    if b.get(i) != Some(&b'"') {
        return None;
    }
    let mut j = i + 1;
    loop {
        match *b.get(j)? {
            b'"' => return Some(j + 1),
            b'\\' => match *b.get(j + 1)? {
                b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => j += 2,
                b'u' if b.get(j + 2..j + 6)?.iter().all(u8::is_ascii_hexdigit) => j += 6,
                _ => return None,
            },
            c if c < 0x20 => return None,
            _ => j += 1,
        }
    }
}

/// The offset past the digits from `j`.
fn digits_end(b: &[u8], mut j: usize) -> usize {
    while b.get(j).is_some_and(u8::is_ascii_digit) {
        j += 1;
    }
    j
}

/// The offset past the JSON number that opens at `i`.
fn json_number_end(b: &[u8], i: usize) -> Option<usize> {
    let mut j = i + usize::from(b.get(i) == Some(&b'-'));
    j = match *b.get(j)? {
        b'0' => j + 1,
        b'1'..=b'9' => digits_end(b, j),
        _ => return None,
    };
    if b.get(j) == Some(&b'.') {
        let k = digits_end(b, j + 1);
        if k == j + 1 {
            return None;
        }
        j = k;
    }
    if matches!(b.get(j), Some(b'e' | b'E')) {
        j += 1 + usize::from(matches!(b.get(j + 1), Some(b'+' | b'-')));
        let k = digits_end(b, j);
        if k == j {
            return None;
        }
        j = k;
    }
    Some(j)
}

/// The offset past an object member's name and its colon, the name opening
/// at `i`.
fn json_key_end(b: &[u8], i: usize) -> Option<usize> {
    let i = json_space(b, json_string_end(b, i)?);
    (b.get(i) == Some(&b':')).then_some(i + 1)
}

/// The offset past the JSON value that opens at `i`, where a whole one is
/// written there, and the depth of its deepest container, counting the
/// value itself where it is one. Containers are tracked on a stack rather
/// than by recursion, so nesting of any depth reads.
fn json_value(b: &[u8], i: usize) -> Option<(usize, usize)> {
    let mut closers: Vec<u8> = Vec::new();
    let mut depth = 0;
    let mut i = i;
    loop {
        i = json_space(b, i);
        match *b.get(i)? {
            b'{' => {
                depth = depth.max(closers.len() + 1);
                i = json_space(b, i + 1);
                if b.get(i) == Some(&b'}') {
                    i += 1;
                } else {
                    closers.push(b'}');
                    i = json_key_end(b, i)?;
                    continue;
                }
            }
            b'[' => {
                depth = depth.max(closers.len() + 1);
                i = json_space(b, i + 1);
                if b.get(i) == Some(&b']') {
                    i += 1;
                } else {
                    closers.push(b']');
                    continue;
                }
            }
            b'"' => i = json_string_end(b, i)?,
            b't' if b[i..].starts_with(b"true") => i += 4,
            b'f' if b[i..].starts_with(b"false") => i += 5,
            b'n' if b[i..].starts_with(b"null") => i += 4,
            b'-' | b'0'..=b'9' => i = json_number_end(b, i)?,
            _ => return None,
        }
        // A value ended: a comma takes the next one, and a closer ends the
        // container it closes.
        loop {
            let Some(&closer) = closers.last() else {
                return Some((i, depth));
            };
            i = json_space(b, i);
            match *b.get(i)? {
                b',' if closer == b'}' => {
                    i = json_key_end(b, json_space(b, i + 1))?;
                    break;
                }
                b',' => {
                    i += 1;
                    break;
                }
                c if c == closer => {
                    closers.pop();
                    i += 1;
                }
                _ => return None,
            }
        }
    }
}

/// An XML document, which the xml cut reads whole: its root element's name
/// as written, the version it is read by and its depth, with the encoding
/// and the standalone its declaration gives and the namespace its root
/// element is in, where it has them; the evidence names the entities whose
/// references the reader keeps as written. The document is read with its
/// entities summed, never replaced ([`crate::xml::summarize`]). Bytes an XML
/// declaration opens that do not read whole give the note saying why, and
/// markup whose reading the system refused the note saying what it refused;
/// other bytes give nothing. Over the input as it came, where `raw`, a
/// declaration of UTF-16 or UTF-32 over bytes one a character is said in the
/// evidence; text a decoding made reads as UTF-8 whatever its declaration
/// names.
fn xml_type(input: &[u8], raw: bool) -> Result<DetectedType, Unnamed> {
    // Text behind a byte order mark is detected as the text the mark
    // declares, the document inside it.
    if input.trim_ascii_start().first() != Some(&b'<') {
        return Err(Unnamed::Other);
    }
    let doc = match crate::xml::summarized(input) {
        Ok(Ok(doc)) => doc,
        Err(ReadError::Refused { refused, .. }) => return Err(Unnamed::Refused(format!("an XML reading for which {refused}"))),
        Err(ReadError::Invalid(failed)) => return Err(Unnamed::Refused(format!("an XML reading the spill store stopped: {failed}"))),
        Ok(Err(why)) if input.starts_with(b"<?xml") => return Err(Unnamed::Note(format!("an XML declaration at the start, and the document does not read: {why}"))),
        Ok(Err(why)) => {
            crate::trace::event(format_args!("detect: markup refused as an XML document: {why}"));
            return Err(Unnamed::Other);
        }
    };
    let name = doc.root.as_str();
    let version = match doc.version {
        crate::xml::Version::Xml10 => "1.0",
        crate::xml::Version::Xml11 => "1.1",
    };
    let mut fields = vec![Field::text("root", name), Field::text("version", version), Field::int("depth", doc.depth)];
    if let Some(encoding) = &doc.encoding {
        fields.push(Field::text("encoding", encoding.as_str()));
    }
    if let Some(standalone) = doc.standalone {
        fields.push(Field::flag("standalone", standalone));
    }
    if let Some(namespace) = &doc.namespace {
        fields.push(Field::text("namespace", namespace.as_str()));
    }
    let elements = doc.elements;
    let plural = if elements == 1 { "" } else { "s" };
    let mut evidence = vec![format!("a whole parse as XML {version}: {elements} element{plural} under the root {name}")];
    evidence.extend(doc.notes());
    if raw {
        evidence.extend(encoding::declared::against(input, Encoding::Utf8, false));
    }
    Ok(DetectedType {
        name: "xml",
        what: "an XML document",
        category: Category::Text,
        strength: Strength::Read,
        fields,
        evidence,
        lens: Some("xml"),
        inner: None,
    })
}

/// The YAML type of text detection names YAML ([`crate::yaml::detected`]):
/// its first document's root kind, its documents and how deep its
/// collections nest; the yaml cut reads it. Text whose reading the system
/// refused gives the note saying what it refused.
fn yaml_type(input: &[u8]) -> Result<DetectedType, Unnamed> {
    let (stream, shown) = match crate::yaml::detected(input) {
        Ok(Some(found)) => found,
        Ok(None) => return Err(Unnamed::Other),
        Err(ReadError::Refused { refused, .. }) => return Err(Unnamed::Refused(format!("a YAML reading for which {refused}"))),
        Err(ReadError::Invalid(failed)) => return Err(Unnamed::Refused(format!("a YAML reading the spill store stopped: {failed}"))),
    };
    let root = match stream.documents().next() {
        Some(doc) => stream.node(doc.root, input).kind(),
        None => crate::yaml::Kind::Null,
    };
    let documents = stream.documents().len() as u32;
    let fields = vec![Field::text("root", root.name()), Field::int("documents", documents), Field::int("depth", stream.depth)];
    let plural = if documents == 1 { "" } else { "s" };
    let evidence = match shown {
        crate::yaml::Shown::Structure(at) => {
            let node = stream.node(at, input);
            let (form, unit) = if node.kind() == crate::yaml::Kind::Object { ("mapping", "entries") } else { ("sequence", "items") };
            format!("a whole parse as YAML 1.2.2: {documents} document{plural}, a root a block {form} of {} {unit}, every mapping's keys unique", node.len())
        }
        crate::yaml::Shown::Directive => format!("a whole parse as YAML 1.2.2 of {documents} document{plural}, and a %YAML directive"),
        crate::yaml::Shown::Comment(k) => {
            let (start, end) = stream.comments().nth(k).expect("the comment that names YAML");
            format!("a whole parse as YAML 1.2.2 of {documents} document{plural}, and a comment naming YAML: {}", String::from_utf8_lossy(&input[start..end]).trim())
        }
    };
    Ok(DetectedType {
        name: "yaml",
        what: "a YAML stream",
        category: Category::Text,
        strength: Strength::Read,
        fields,
        evidence: vec![evidence],
        lens: Some("yaml"),
        inner: None,
    })
}

/// The JSON type of a document whose root is an object or an array, nested
/// `depth` containers deep; the json cut reads it.
fn json_type(root: &'static str, depth: usize) -> DetectedType {
    DetectedType {
        name: "json",
        what: "JSON",
        category: Category::Text,
        strength: Strength::Read,
        fields: vec![Field::text("root", root), Field::int("depth", depth as u64)],
        evidence: vec![format!("a whole parse of an {root}")],
        lens: Some("json"),
        inner: None,
    }
}

fn json(input: &[u8]) -> Option<DetectedType> {
    let start = json_space(input, 0);
    let root = match input.get(start)? {
        b'{' => "object",
        b'[' => "array",
        _ => return None,
    };
    let (end, depth) = json_value(input, start)?;
    if json_space(input, end) != input.len() {
        return None;
    }
    Some(json_type(root, depth))
}

/// JSON Lines: lines of which two or more, and nine in ten of the non-blank
/// ones, are JSON texts with a key of the template, the keys that more than
/// half of the JSON records have ([`crate::json::lines_reading`]), where the
/// whole is not one JSON text; the jsonl cut reads it, a line that is not a
/// JSON text as a record of kind text. The fields are `records`, every record
/// the cut makes, `root` (the kind every JSON record is, else `mixed`) and
/// `depth`; the evidence names the lines that are not JSON texts and the
/// records with none of the template's keys. Lines whose reading the system
/// refused give the note saying what it refused.
fn json_lines(input: &[u8]) -> Result<DetectedType, Unnamed> {
    if json(input).is_some() {
        return Err(Unnamed::Other);
    }
    let (doc, template) = match crate::json::lines_reading(input) {
        Ok(Some(read)) => read,
        Ok(None) => return Err(Unnamed::Other),
        Err(ReadError::Refused { refused, .. }) => return Err(Unnamed::Refused(format!("a JSON Lines reading for which {refused}"))),
        Err(ReadError::Invalid(failed)) => return Err(Unnamed::Refused(format!("a JSON Lines reading the spill store stopped: {failed}"))),
    };
    let mut root: Option<&'static str> = None;
    for kind in doc.roots().map(|r| doc.node(r, input).kind()).filter(|&k| k != crate::json::Kind::Text) {
        root = Some(match root {
            None => kind.name(),
            Some(seen) if seen == kind.name() => seen,
            Some(_) => "mixed",
        });
    }
    let keys: Vec<String> = template.keys.iter().map(crate::json::Key::shown).collect();
    let mut evidence = vec![format!(
        "a parse of each line: {} of {} lines are JSON records with a key of the template {}",
        template.on,
        template.lines,
        keys.join(", ")
    )];
    let bad = doc.roots().filter(|&r| doc.node(r, input).kind() == crate::json::Kind::Text).count();
    if let Some(first) = doc.bad(input).next() {
        evidence.push(match bad {
            1 => format!("line {} is not a JSON text: {}", first.line, first.why),
            _ => format!("{bad} lines are not JSON texts, the first line {}: {}", first.line, first.why),
        });
    }
    if let Some(first) = template.first_off {
        evidence.push(match template.off {
            1 => format!("line {first} is a JSON record with none of the template's keys"),
            off => format!("{off} JSON records have none of the template's keys, the first on line {first}"),
        });
    }
    Ok(DetectedType {
        name: "jsonl",
        what: "JSON Lines",
        category: Category::Text,
        strength: Strength::Read,
        fields: vec![Field::int("records", doc.roots().len() as u64), Field::text("root", root.unwrap_or("mixed")), Field::int("depth", u64::from(doc.depth))],
        evidence,
        lens: Some("jsonl"),
        inner: None,
    })
}

/// A table of separated values, as the csv reader reads one by TREX's
/// signals over its columns ([`crate::csv::read_table`]): the separator, the
/// columns, the records and whether the first row names the columns, with
/// the evidence; the csv or the tsv cut reads it.
///
/// # Errors
///
/// A store the reading makes could not be made, written or read.
fn table(input: &[u8]) -> Result<Option<DetectedType>, String> {
    let Some(table) = crate::csv::read_table(input)? else {
        return Ok(None);
    };
    let layout = table.layout;
    let (name, what) = match layout.separator {
        b'\t' => ("tsv", "a table of tab-separated values"),
        b',' => ("csv", "a table of comma-separated values"),
        b';' => ("csv", "a table of semicolon-separated values"),
        _ => ("csv", "a table of bar-separated values"),
    };
    Ok(Some(DetectedType {
        name,
        what,
        category: Category::Text,
        strength: Strength::Read,
        fields: vec![
            Field::text("separator", layout.separator_name()),
            Field::int("columns", u64::from(layout.columns)),
            Field::int("records", u64::from(layout.records)),
            Field::flag("header", layout.header),
        ],
        evidence: table.evidence,
        lens: Some(name),
        inner: None,
    }))
}

/// The type a detection gives its bytes first, unless that is binary data
/// or no bytes at all.
fn reads_as(found: &Detection) -> Option<&'static str> {
    found.types.first().map(|c| c.name).filter(|&name| name != "data" && name != "empty")
}

/// Whether the lexer keeps the span `start..end` of `runs`' input whole, as
/// a run too long and too varied to cut into words: whether it is inside the
/// last of `runs`, which ascend and do not overlap, to start at or before it.
fn kept_whole(runs: &[(usize, usize)], start: usize, end: usize) -> bool {
    let after = runs.partition_point(|&(s, _)| s <= start);
    runs[..after].last().is_some_and(|&(_, e)| end <= e)
}

/// The class of a byte a base64 run can have: upper case, lower case, a
/// digit, or another byte.
fn class(b: u8) -> usize {
    if b.is_ascii_uppercase() {
        0
    } else if b.is_ascii_lowercase() {
        1
    } else if b.is_ascii_digit() {
        2
    } else {
        3
    }
}

/// Whether `body` is a list of words: two parts or more between slashes,
/// each changing class at most once, as `INT8/BF16/FP16` and
/// `add/sub/mul/div` do.
fn word_list(body: &[u8]) -> bool {
    let parts: Vec<&[u8]> = body.split(|&c| c == b'/').filter(|p| !p.is_empty()).collect();
    parts.len() >= 2 && parts.iter().all(|p| p.windows(2).filter(|w| class(w[0]) != class(w[1])).count() <= 1)
}

/// An input's typography: how its whitespace-free runs move between the
/// four classes, and how often each byte occurs in each class.
struct Typography {
    starts: [f64; 4],
    moves: [[f64; 4]; 4],
    within: [[f64; 256]; 4],
}

impl Typography {
    fn of(input: &[u8]) -> Typography {
        let mut t = Typography { starts: [0.0; 4], moves: [[0.0; 4]; 4], within: [[0.0; 256]; 4] };
        for run in input.split(u8::is_ascii_whitespace).filter(|r| !r.is_empty()) {
            t.count(run, 1.0);
        }
        t
    }

    /// Counts `run`, or with `-1.0` takes it away again.
    fn count(&mut self, run: &[u8], by: f64) {
        for (i, &b) in run.iter().enumerate() {
            let c = class(b);
            if i == 0 {
                self.starts[c] += by;
            } else {
                self.moves[class(run[i - 1])][c] += by;
            }
            self.within[c][usize::from(b)] += by;
        }
    }

    /// The code length of `s` in bits, every count smoothed by one: the
    /// class each byte moves to, then the byte within its class, over the 26
    /// letters of a case, the 10 digits, or the 194 other bytes.
    fn bits(&self, s: &[u8]) -> f64 {
        let starts = self.starts.iter().sum::<f64>() + 4.0;
        let moves = self.moves.map(|row| row.iter().sum::<f64>() + 4.0);
        let within: [f64; 4] = std::array::from_fn(|c| self.within[c].iter().sum::<f64>() + [26.0, 26.0, 10.0, 194.0][c]);
        let mut bits = 0.0;
        for (i, &b) in s.iter().enumerate() {
            let c = class(b);
            let (row, all) = if i == 0 {
                (&self.starts, starts)
            } else {
                let from = class(s[i - 1]);
                (&self.moves[from], moves[from])
            };
            bits -= ((row[c] + 1.0) / all).log2();
            bits -= ((self.within[c][usize::from(b)] + 1.0) / within[c]).log2();
        }
        bits
    }
}

/// The highest context order the n-gram model reads.
const ORDER: usize = 3;

/// The row an index of the n-gram model gives a context no counted span has.
const NO_ROW: usize = usize::MAX;

/// The bytes just before a position, the context under which the n-gram
/// model counts the byte at that position: none, or one to [`ORDER`] of them
/// read as one number.
#[derive(Clone, Copy)]
enum Context {
    Empty,
    One(u8),
    Two(u16),
    Three(u32),
}

impl Context {
    /// The `k` bytes before `t` in `input`, `k` at most [`ORDER`] and `t`.
    #[inline]
    fn before(input: &[u8], t: usize, k: usize) -> Context {
        match k {
            0 => Context::Empty,
            1 => Context::One(input[t - 1]),
            2 => Context::Two(u16::from_be_bytes([input[t - 2], input[t - 1]])),
            _ => Context::Three(u32::from_be_bytes([0, input[t - 3], input[t - 2], input[t - 1]])),
        }
    }
}

/// The counts of the bytes after one three-byte context: in place for up to
/// four bytes, and in a row of [`Ngrams::rows`] once a fifth is seen. A run of
/// random base64 has about as many three-byte contexts as characters, and one
/// byte after most.
#[derive(Clone, Copy)]
struct Few {
    bytes: [u8; 4],
    /// The count of each of `bytes`; none where its slot is free.
    counts: [u32; 4],
    /// The row, [`Few::IN_PLACE`] where the counts are in place.
    row: u32,
}

impl Few {
    /// The row of counts in place.
    const IN_PLACE: u32 = u32::MAX;

    /// No byte seen.
    const NONE: Few = Few { bytes: [0; 4], counts: [0; 4], row: Few::IN_PLACE };

    /// The slot of `byte`, where it has a count.
    fn place(&self, byte: u8) -> Option<usize> {
        (0..4).find(|&i| self.bytes[i] == byte && self.counts[i] > 0)
    }

    /// Counts `byte` `times` more.
    fn add(&mut self, byte: u8, times: u32, rows: &mut Vec<[u32; 256]>) {
        if self.row == Few::IN_PLACE {
            if let Some(i) = self.place(byte).or_else(|| self.counts.iter().position(|&count| count == 0)) {
                self.bytes[i] = byte;
                self.counts[i] += times;
                return;
            }
            self.row = u32::try_from(rows.len()).expect("fewer rows than 2^32");
            let mut row = [0; 256];
            for (b, count) in self.bytes.into_iter().zip(self.counts) {
                row[usize::from(b)] = count;
            }
            rows.push(row);
        }
        rows[self.row as usize][usize::from(byte)] += times;
    }

    /// Takes `byte` away `times`, to none at the least; whether its count was
    /// as many.
    fn take(&mut self, byte: u8, times: u32, rows: &mut [[u32; 256]]) -> bool {
        let count = if self.row != Few::IN_PLACE {
            &mut rows[self.row as usize][usize::from(byte)]
        } else if let Some(i) = self.place(byte) {
            &mut self.counts[i]
        } else {
            return false;
        };
        let there = *count >= times;
        *count = count.saturating_sub(times);
        there
    }
}

/// What a context of the n-gram model has seen after it.
enum After<'a> {
    Row(&'a [u32; 256]),
    Few(&'a Few),
}

/// An order-3 model of an input's bytes, counting only the bytes after the
/// contexts in the runs it scores, so a long input costs one pass.
///
/// Each counted context is found by its own bytes: the empty context, the 256
/// one-byte contexts and the 65,536 two-byte contexts by their position in
/// a table, each with a row, the count of each byte after it; and the three-byte
/// contexts through a map keyed by the three bytes as one number, each with
/// the few bytes seen after it.
struct Ngrams {
    rows: Vec<[u32; 256]>,
    empty: usize,
    ones: [usize; 256],
    twos: Vec<usize>,
    threes: std::collections::HashMap<u32, Few, crate::fxhash::FxFinalBuild>,
}

impl Ngrams {
    /// The contexts, of every order to [`ORDER`], that the bytes of
    /// `start..end` follow in `input`.
    fn contexts(input: &[u8], start: usize, end: usize) -> impl Iterator<Item = Context> {
        (start..end).flat_map(move |t| (0..=ORDER.min(t)).map(move |k| Context::before(input, t, k)))
    }

    /// What has been seen after `context`, where a counted span has it.
    #[inline]
    fn after(&self, context: Context) -> Option<After<'_>> {
        let at = match context {
            Context::Empty => self.empty,
            Context::One(a) => self.ones[usize::from(a)],
            Context::Two(ab) => self.twos[usize::from(ab)],
            Context::Three(abc) => {
                let few = self.threes.get(&abc)?;
                if few.row == Few::IN_PLACE {
                    return Some(After::Few(few));
                }
                few.row as usize
            }
        };
        (at != NO_ROW).then(|| After::Row(&self.rows[at]))
    }

    /// Gives `context` a row of zeros, or no byte seen after it, where it has
    /// none.
    fn count(&mut self, context: Context) {
        let at = match context {
            Context::Empty => &mut self.empty,
            Context::One(a) => &mut self.ones[usize::from(a)],
            Context::Two(ab) => &mut self.twos[usize::from(ab)],
            Context::Three(abc) => {
                self.threes.entry(abc).or_insert(Few::NONE);
                return;
            }
        };
        if *at == NO_ROW {
            *at = self.rows.len();
            self.rows.push([0; 256]);
        }
    }

    /// Takes away, or puts back, `times` times the count of `byte` after
    /// `context`, where a counted span has it; whether a count taken away was
    /// there to take.
    #[inline]
    fn change(&mut self, context: Context, byte: u8, times: u32, remove: bool) -> bool {
        let at = match context {
            Context::Empty => self.empty,
            Context::One(a) => self.ones[usize::from(a)],
            Context::Two(ab) => self.twos[usize::from(ab)],
            Context::Three(abc) => {
                let Some(few) = self.threes.get_mut(&abc) else { return true };
                if remove {
                    return few.take(byte, times, &mut self.rows);
                }
                few.add(byte, times, &mut self.rows);
                return true;
            }
        };
        if at == NO_ROW {
            return true;
        }
        let count = &mut self.rows[at][usize::from(byte)];
        let there = !remove || *count >= times;
        *count = if remove { count.saturating_sub(times) } else { *count + times };
        there
    }

    fn of(input: &[u8], spans: &[(usize, usize)]) -> Ngrams {
        let mut model = Ngrams {
            rows: Vec::new(),
            empty: NO_ROW,
            ones: [NO_ROW; 256],
            twos: vec![NO_ROW; 1 << 16],
            threes: std::collections::HashMap::with_hasher(crate::fxhash::FxFinalBuild::default()),
        };
        // A context is looked up only where the bytes before it end in a
        // byte some counted context ends in, the byte before each position of
        // a span past the input's first.
        let mut last = [false; 256];
        for &(start, end) in spans {
            for context in Self::contexts(input, start, end) {
                model.count(context);
            }
            for &b in &input[start.saturating_sub(1)..end.saturating_sub(1)] {
                last[usize::from(b)] = true;
            }
        }
        for (t, &next) in input.iter().enumerate() {
            model.change(Context::Empty, next, 1, false);
            if t > 0 && last[usize::from(input[t - 1])] {
                for k in 1..=ORDER.min(t) {
                    model.change(Context::before(input, t, k), next, 1, false);
                }
            }
        }
        model
    }

    /// Takes away, or puts back, `times` times the counts of the bytes at
    /// `at..at + len`; whether every count taken away was there to take.
    fn adjust(&mut self, input: &[u8], at: usize, len: usize, times: u32, remove: bool) -> bool {
        let mut there = true;
        for t in at..at + len {
            for k in 0..=ORDER.min(t) {
                there &= self.change(Context::before(input, t, k), input[t], times, remove);
            }
        }
        there
    }

    /// Takes away, or puts back, the counts of the bytes of `copies`, the
    /// positions in `input` to which a run of `len` bytes is copied; whether every count
    /// taken away was there to take. The first [`ORDER`] bytes of a copy follow
    /// bytes outside it, different ones from copy to copy; the bytes after them
    /// follow bytes of the copy, the same in every one, and are counted at once.
    fn adjust_copies(&mut self, input: &[u8], copies: &[usize], len: usize, remove: bool) -> bool {
        let mut there = true;
        for &at in copies {
            there &= self.adjust(input, at, len.min(ORDER), 1, remove);
        }
        if len > ORDER {
            for part in copies.chunks(u32::MAX as usize) {
                there &= self.adjust(input, part[0] + ORDER, len - ORDER, part.len() as u32, remove);
            }
        }
        there
    }

    /// The code length of `input[start..end]` in bits, each byte counted
    /// once it is coded, as a compressor reads a run, and the counts put
    /// back as they were after.
    fn bits_learning(&mut self, input: &[u8], start: usize, end: usize) -> f64 {
        let mut bits = 0.0;
        for t in start..end {
            bits += self.bits_at(input, t);
            self.adjust(input, t, 1, 1, false);
        }
        self.adjust(input, start, end - start, 1, true);
        bits
    }

    /// The code length of `input[t]` in bits, read by PPM with exclusions:
    /// coded from the longest context that has seen it, an escape coded at
    /// each longer one that has not, and a uniform choice among the bytes
    /// left where none has.
    fn bits_at(&self, input: &[u8], t: usize) -> f64 {
        let mut bits = 0.0;
        let actual = usize::from(input[t]);
        // Every bit set for a byte no longer context has seen, none for one
        // it has, so a row is read with no branch on what is in it.
        let mut left = [u32::MAX; 256];
        for k in (0..=ORDER.min(t)).rev() {
            let Some(after) = self.after(Context::before(input, t, k)) else { continue };
            let (mut total, mut distinct, mut seen) = (0u32, 0u32, 0u32);
            match after {
                After::Row(row) => {
                    for (&count, &kept) in row.iter().zip(&left) {
                        let count = count & kept;
                        total += count;
                        distinct += u32::from(count > 0);
                    }
                    seen = row[actual] & left[actual];
                }
                After::Few(few) => {
                    for (&b, &count) in few.bytes.iter().zip(&few.counts) {
                        let b = usize::from(b);
                        let count = count & left[b];
                        total += count;
                        distinct += u32::from(count > 0);
                        if b == actual {
                            seen = seen.max(count);
                        }
                    }
                }
            }
            if total == 0 {
                continue;
            }
            if seen > 0 {
                return bits - (f64::from(seen) / f64::from(total + distinct)).log2();
            }
            bits -= (f64::from(distinct) / f64::from(total + distinct)).log2();
            match after {
                After::Row(row) => {
                    for (&count, kept) in row.iter().zip(&mut left) {
                        *kept &= u32::from(count > 0).wrapping_sub(1);
                    }
                }
                After::Few(few) => {
                    for (&b, &count) in few.bytes.iter().zip(&few.counts) {
                        left[usize::from(b)] &= u32::from(count > 0).wrapping_sub(1);
                    }
                }
            }
        }
        bits + f64::from(left.iter().map(|&kept| kept & 1).sum::<u32>()).log2()
    }
}

/// The code length of `b` in bits under an order-0 model of the differences
/// between neighboring bytes, learned as `b` is read: the first byte at the
/// six bits random base64 costs, each later difference at its count so far,
/// smoothed by a half over the 256 differences. A run counting through the
/// alphabet costs almost nothing here.
fn delta_bits(b: &[u8]) -> f64 {
    let mut counts = [0.0f64; 256];
    let mut bits = 6.0;
    for (seen, w) in b.windows(2).enumerate() {
        let d = usize::from(w[1].wrapping_sub(w[0]));
        bits -= ((counts[d] + 0.5) / (seen as f64 + 128.0)).log2();
        counts[d] += 1.0;
    }
    bits
}

/// Whether a base64 body has none of the structure a name has: no list of
/// words between slashes, not hex digits alone, and byte differences that
/// cost more than random base64 does.
fn unstructured(body: &[u8]) -> bool {
    !word_list(body) && !body.iter().all(u8::is_ascii_hexdigit) && delta_bits(body) > 6.0 * body.len() as f64
}

/// How many runs' copies are searched for one run at a time, before every
/// run's are found in one pass: a pass over the input takes some sixteen
/// searches of it.
const SEARCHED_ALONE: usize = 16;

/// How long a run's first bytes are, by which [`places_of`] finds it; the
/// shortest base64 run the lexer reads.
const HEAD: usize = 16;

/// Where each of `runs` occurs in `input`, as
/// [`find_all`](crate::byte_simd::find_all) finds each, every one of them in
/// one pass by its first [`HEAD`] bytes: ascending, overlapping occurrences
/// included.
fn places_of<'a>(input: &'a [u8], runs: &[(usize, usize)]) -> std::collections::HashMap<&'a [u8], Vec<usize>, crate::fxhash::FxFinalBuild> {
    let mut places: std::collections::HashMap<&'a [u8], Vec<usize>, crate::fxhash::FxFinalBuild> = std::collections::HashMap::default();
    let mut by_head: std::collections::HashMap<[u8; HEAD], Vec<&'a [u8]>, crate::fxhash::FxFinalBuild> = std::collections::HashMap::default();
    for &(start, end) in runs {
        let run = &input[start..end];
        if places.contains_key(run) {
            continue;
        }
        let found = match run.first_chunk::<HEAD>() {
            Some(head) => {
                by_head.entry(*head).or_default().push(run);
                Vec::new()
            }
            None => crate::byte_simd::find_all(input, run),
        };
        places.insert(run, found);
    }
    // A bit for each head's hash, so a position is looked up only where its
    // bytes can be a run's first ones.
    let slot = |head: &[u8; HEAD]| {
        let word = |at: usize| u64::from_le_bytes(std::array::from_fn(|i| head[at + i]));
        (word(0).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ word(8).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)) >> 48
    };
    let mut held = vec![0u64; 1 << 10];
    for head in by_head.keys() {
        let bit = slot(head);
        held[(bit >> 6) as usize] |= 1 << (bit & 63);
    }
    for (at, head) in input.array_windows::<HEAD>().enumerate() {
        let bit = slot(head);
        if held[(bit >> 6) as usize] >> (bit & 63) & 1 == 0 {
            continue;
        }
        for &run in by_head.get(head).into_iter().flatten() {
            if input[at..].starts_with(run) {
                places.get_mut(run).expect("every run has its places").push(at);
            }
        }
    }
    places
}

/// The rest of an input that the base64 runs inside it are read against: its
/// typography and its n-gram model, each made when a run first needs it, and
/// the answer given for each run.
struct Rest<'a> {
    input: &'a [u8],
    /// The runs whose contexts the model counts.
    runs: Vec<(usize, usize)>,
    typography: Option<Typography>,
    model: Option<Ngrams>,
    /// How many runs' copies have been searched for, and where every run is
    /// copied to, found once [`SEARCHED_ALONE`] have been.
    searched: usize,
    places: Option<std::collections::HashMap<&'a [u8], Vec<usize>, crate::fxhash::FxFinalBuild>>,
    /// The answer for a run, by the count of the bytes before it the model
    /// reads, up to [`ORDER`] of them, and those bytes with the run's after
    /// them.
    answers: std::collections::HashMap<(usize, &'a [u8]), bool, crate::fxhash::FxFinalBuild>,
}

impl<'a> Rest<'a> {
    /// The rest of `input` for each of `runs`, its base64 runs.
    fn of(input: &'a [u8], runs: Vec<(usize, usize)>) -> Rest<'a> {
        Rest { input, runs, typography: None, model: None, searched: 0, places: None, answers: std::collections::HashMap::default() }
    }

    /// Whether nothing explains the run `start..end`, which decodes to bytes
    /// of no type, better than random base64 does: its own byte differences,
    /// the typography of the rest of the input and the rest's n-gram model,
    /// every copy of the run left out of both, each price it above the six
    /// bits a character random base64 costs. A list of words, or a run of hex
    /// digits alone, is not random base64.
    fn finds_random(&mut self, start: usize, end: usize) -> bool {
        let input = self.input;
        let run = &input[start..end];
        let body_len = run.iter().position(|&c| c == b'=').unwrap_or(run.len());
        let body = &run[..body_len];
        let uniform = 6.0 * body_len as f64;
        if !unstructured(body) {
            return false;
        }
        // The same bytes with the same bytes before them are priced the same.
        let before = ORDER.min(start);
        let key = (before, &input[start - before..end]);
        if let Some(&random) = self.answers.get(&key) {
            return random;
        }
        let alone;
        self.searched += 1;
        let copies = if self.searched > SEARCHED_ALONE {
            self.places.get_or_insert_with(|| places_of(input, &self.runs)).get(run).expect("a run of the rest has its places")
        } else {
            alone = crate::byte_simd::find_all(input, run);
            &alone
        };
        let typography = self.typography.get_or_insert_with(|| Typography::of(input));
        typography.count(run, -(copies.len() as f64));
        let atypical = typography.bits(body) > uniform;
        typography.count(run, copies.len() as f64);
        // Overlapping copies take the counts of the bytes they share away once
        // each, and a count taken past none comes back as more than there was,
        // which the model keeps for every run after.
        let overlap = copies.windows(2).any(|pair| pair[1] - pair[0] < run.len());
        let mut random = false;
        if atypical || overlap {
            let model = self.model.get_or_insert_with(|| Ngrams::of(input, &self.runs));
            let there = model.adjust_copies(input, copies, run.len(), true);
            random = atypical && model.bits_learning(input, start, start + body_len) > uniform;
            model.adjust_copies(input, copies, run.len(), false);
            if !there {
                self.answers.clear();
            }
        }
        self.answers.insert(key, random);
        random
    }
}

/// The base64 type of a payload that decodes to `decoded`, its evidence
/// opening with `first` and noting where the lexer keeps it `whole`:
/// confirmed where its decoded bytes read as a format or as text, or,
/// asked only when they are of no type, where `random` finds nothing
/// explains it better than random base64. Its decoded bytes are detected
/// with their regions where `regions` asks for them.
fn payload(
    first: String,
    decoded: Vec<u8>,
    whole: bool,
    regions: bool,
    random: impl FnOnce() -> bool,
) -> Option<DetectedType> {
    if decoded.is_empty() {
        return None;
    }
    payload_of(first, decoded.len(), detection(&decoded, regions), || whole, random)
}

/// [`payload`] of a payload that decodes to `len` bytes, detected as `inner`.
/// `whole` is called only where the payload is confirmed.
fn payload_of(first: String, len: usize, inner: Detection, whole: impl FnOnce() -> bool, random: impl FnOnce() -> bool) -> Option<DetectedType> {
    let holds = reads_as(&inner);
    let random = holds.is_none() && random();
    if holds.is_none() && !random {
        return None;
    }
    let mut evidence = vec![first, format!("a whole decode to {len} bytes")];
    if whole() {
        evidence.push("the lexer keeps it whole as a high-entropy run".to_string());
    }
    if let Some(name) = holds {
        evidence.push(format!("its decoded bytes read as {name}"));
    }
    if random {
        evidence.push("nothing predicts it better than random base64".to_string());
    }
    Some(DetectedType {
        name: "base64",
        what: "a base64 payload",
        category: Category::Encoded,
        strength: Strength::Read,
        fields: vec![Field::int("decoded_bytes", len as u64)],
        evidence,
        lens: Some("base64"),
        inner: Some(Box::new(inner)),
    })
}

/// A whole base64 payload, its line breaks aside: a length a multiple of
/// four and a whole decode, confirmed as [`payload`] confirms one.
fn base64(input: &[u8], regions: bool) -> Option<DetectedType> {
    let trimmed = input.trim_ascii();
    let mut joined = Vec::with_capacity(trimmed.len());
    for (start, end) in crate::base64_simd::unbroken_runs(trimmed) {
        joined.extend_from_slice(&trimmed[start..end]);
    }
    if joined.is_empty() || !joined.len().is_multiple_of(4) {
        return None;
    }
    let decoded = crate::decoded::base64(&joined)?;
    let whole = kept_whole(&crate::lexer::blob_runs(&joined), 0, joined.len());
    // A whole input has no rest to read it against, so its own bytes are
    // what is read: a run the lexer keeps whole that has no structure.
    let random = || whole && unstructured(&joined[..joined.iter().position(|&c| c == b'=').unwrap_or(joined.len())]);
    payload(format!("{} characters of the base64 alphabet", joined.len()), decoded, whole, regions, random)
}

/// The lines of text and how they end: `lf`, `crlf`, `cr`, `mixed`, or
/// `none` for one line with no break.
pub(crate) fn line_fields(input: &[u8]) -> [Field; 2] {
    let (mut lf, mut crlf, mut cr) = (0u64, 0u64, 0u64);
    for (i, &c) in input.iter().enumerate() {
        match c {
            b'\n' if i > 0 && input[i - 1] == b'\r' => crlf += 1,
            b'\n' => lf += 1,
            b'\r' if input.get(i + 1) != Some(&b'\n') => cr += 1,
            _ => {}
        }
    }
    let ends_in_break = matches!(input.last(), Some(b'\n' | b'\r'));
    let lines = lf + crlf + cr + u64::from(!ends_in_break);
    let ending = match (lf > 0, crlf > 0, cr > 0) {
        (false, false, false) => "none",
        (true, false, false) => "lf",
        (false, true, false) => "crlf",
        (false, false, true) => "cr",
        _ => "mixed",
    };
    [Field::int("lines", lines), Field::text("line_ending", ending)]
}

/// What the bytes `start..end` of `input` are where they are not a format:
/// text, with its lines, or binary data, either with its texture, its
/// entropy and its byte period where the spectral reading `field` finds
/// one, and with `notes`, the readings that pointed to a format and did not
/// hold, as its evidence; an input of no bytes is `empty`.
fn structure(input: &[u8], field: &crate::spectral::SpectralField, readings: &Readings<'_, '_, '_>, start: usize, end: usize, text: bool, notes: Vec<String>) -> DetectedType {
    if input.is_empty() {
        return DetectedType {
            name: "empty",
            what: "no bytes",
            category: Category::Data,
            strength: Strength::Structure,
            fields: Vec::new(),
            evidence: notes,
            lens: Some("standard"),
            inner: None,
        };
    }
    let bytes = &input[start..end];
    let frame = field.signature(start, end);
    let mut fields = Vec::new();
    if text {
        fields.push(Field::text("encoding", "utf-8"));
        fields.extend(readings.line_fields(bytes, start));
    }
    // A field of no frames over bytes is one for which the system refused the
    // memory, which has no texture to give.
    if !field.frames.is_empty() {
        fields.push(Field::text("texture", crate::spectral::texture_of(&frame).label()));
    }
    fields.push(Field::num("entropy", readings.entropy(bytes, start), 2));
    if frame.period > 0 {
        fields.push(Field::int("period", frame.period));
        fields.push(Field::num("period_strength", f64::from(frame.period_strength), 2));
    }
    let (name, what, category) = if text { ("text", "text", Category::Text) } else { ("data", "binary data", Category::Data) };
    DetectedType { name, what, category, strength: Strength::Structure, fields, evidence: notes, lens: Some("standard"), inner: None }
}

/// What a base64 run in text decodes to, kept for the copies of it after.
enum Payload {
    /// No bytes: the run is not base64, or decodes to none.
    Empty,
    /// Bytes of no type, in a run that so far is not a region.
    Untyped,
    /// So many bytes, as they are detected, in a run that is a region.
    Detected(usize, Detection),
}

/// The regions found inside text: each token the lexer reads as base64,
/// each brace pair the lexer mates that holds a JSON object, and each svg
/// element, where the whole input is not that type itself.
fn text_regions(input: &[u8], tokens: &[Token], types: &[DetectedType]) -> Vec<DetectedRegion> {
    let whole = |name: &str| types.iter().any(|c| c.name == name);
    let mut out = Vec::new();
    if !whole("base64") {
        // The tokens the lexer reads as base64, then the base64 inside each
        // run it keeps whole, as a data URI's payload is inside its quotes.
        let runs = crate::lexer::blob_runs(input);
        let mut spans: Vec<(usize, usize, &str)> = Vec::new();
        for t in tokens {
            match t.kind {
                TokenKind::Base64 => spans.push((t.start(), t.end(), "a token the lexer reads as base64")),
                // A key in a string literal or a JSON value is inside quotes.
                TokenKind::Quoted if t.end() - t.start() > 2 && input[t.start()] == input[t.end() - 1] => {
                    let (start, end) = (t.start() + 1, t.end() - 1);
                    if crate::lexer::try_base64(&input[start..end], 0) == Some(end - start) {
                        spans.push((start, end, "a quoted string with the shape of base64"));
                    }
                }
                _ => {}
            }
        }
        let kept = crate::lexer::payloads(input, &runs);
        if !kept.is_empty() {
            let mut read: std::collections::HashSet<(usize, usize), crate::fxhash::FxFinalBuild> = spans.iter().map(|&(s, e, _)| (s, e)).collect();
            for (start, end) in kept {
                if read.insert((start, end)) {
                    spans.push((start, end, "the base64 inside a run the lexer keeps whole"));
                }
            }
        }
        // What a run decodes to is detected once for all its copies. The rest
        // of the input is modelled once, and only when a run that neither its
        // decode nor the lexer confirms needs reading against it.
        let mut copies: std::collections::HashMap<&[u8], usize, crate::fxhash::FxFinalBuild> = std::collections::HashMap::default();
        for &(start, end, _) in &spans {
            *copies.entry(&input[start..end]).or_default() += 1;
        }
        let mut read: std::collections::HashMap<&[u8], Payload, crate::fxhash::FxFinalBuild> = std::collections::HashMap::default();
        let mut rest = Rest::of(input, spans.iter().map(|&(s, e, _)| (s, e)).collect());
        for (start, end, first) in spans {
            let run = &input[start..end];
            let again = copies.get(run).is_some_and(|&times| times > 1);
            let (len, inner) = match read.get(run) {
                Some(Payload::Empty) => continue,
                Some(Payload::Untyped) if !rest.finds_random(start, end) => continue,
                Some(Payload::Detected(len, inner)) => (*len, inner.clone()),
                Some(Payload::Untyped) | None => match crate::decoded::base64(run) {
                    Some(decoded) if !decoded.is_empty() => (decoded.len(), detection(&decoded, true)),
                    Some(_) | None => {
                        if again {
                            read.insert(run, Payload::Empty);
                        }
                        continue;
                    }
                },
            };
            let candidate = payload_of(first.to_string(), len, inner, || kept_whole(&runs, start, end), || rest.finds_random(start, end));
            if again && !matches!(read.get(run), Some(Payload::Detected(..))) {
                let inner = candidate.as_ref().and_then(|c| c.inner.as_deref());
                read.insert(run, inner.map_or(Payload::Untyped, |inner| Payload::Detected(len, inner.clone())));
            }
            if let Some(candidate) = candidate {
                out.push(DetectedRegion { start, end, types: vec![candidate], regions: Vec::new() });
            }
        }
    }
    if !whole("json") {
        let mut covered = 0;
        for t in tokens {
            if t.kind != TokenKind::Open(BracketKind::Brace) || t.start() < covered {
                continue;
            }
            let Some(close) = t.mate() else { continue };
            let (start, end) = (t.start(), tokens[close].end());
            let holds_a_member = input.get(json_space(input, start + 1)) == Some(&b'"');
            if holds_a_member
                && let Some((parsed, depth)) = json_value(input, start)
                && parsed == end
            {
                out.push(DetectedRegion { start, end, types: vec![json_type("object", depth)], regions: Vec::new() });
                covered = end;
            }
        }
    }
    if !whole("svg") {
        let mut covered = 0;
        for start in crate::byte_simd::find_all(input, b"<svg") {
            if start < covered || !svg_opens(input, start) {
                continue;
            }
            let Some(close) = crate::byte_simd::find(&input[start..], b"</svg>") else { continue };
            let end = start + close + 6;
            let candidate = DetectedType {
                name: "svg",
                what: "an SVG drawing",
                category: Category::Image,
                strength: Strength::Confirmed,
                fields: svg_fields(&input[start..end], 0),
                evidence: vec!["svg element at 0".to_string(), format!("closing tag at {close}")],
                lens: None,
                inner: None,
            };
            out.push(DetectedRegion { start, end, types: vec![candidate], regions: Vec::new() });
            covered = end;
        }
    }
    out.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
    out
}

/// The literals [`binary_regions`] searches for a format's signature by:
/// the signature itself, or, for an MPEG audio stream whose signature is a
/// frame sync's first byte, the pairs a frame header of the format's own
/// layer opens with, 0xFF and each second byte with which a header reads as
/// that layer. The format's check reads a frame header at the start of the
/// bytes and refuses one of another layer, and a header's second byte alone
/// decides whether its sync, version and layer are valid, so the pairs find
/// every position the byte would at which the check can agree.
fn signature_keys(f: &Format) -> Vec<Vec<u8>> {
    match (1..=3u8).find(|&layer| crate::mp3::encoding(layer) == f.name) {
        Some(layer) if f.magic == b"\xFF" => (0xE0..=0xFFu8)
            // A third byte of bitrate index 1 and sample rate index 0, which
            // every version and layer takes, so the second byte decides.
            .filter(|&second| crate::mp3::header(&[0xFF, second, 0x10, 0x00], 0).is_some_and(|h| h.layer == layer))
            .map(|second| vec![0xFF, second])
            .collect(),
        _ => vec![f.magic.to_vec()],
    }
}

/// What comes after the header of a format whose signature is inside other
/// data.
enum Following {
    /// What the format has there.
    Body,
    /// Parts of a stream that follow each other: the evidence that counts
    /// them, and where the last one ends.
    Run(String, usize),
    /// Bytes that are not the format's.
    Other,
}

/// What comes after the header of `f`, which begins at the start of `b` and
/// is inside other data. A program has the signatures of the formats that it
/// reads as constants, and a short signature is in most data by chance, so a
/// region needs more than its header: parts that follow each other, the first
/// bytes that a compressed stream makes, or what the header leads to.
fn after_header(f: &Format, b: &[u8]) -> Following {
    /// How many bytes of a compressed stream are made to test it.
    const MADE: usize = 512;
    let run = |what: &str, least: usize, found: Option<(usize, usize)>| match found {
        Some((count, end)) if count >= least => Following::Run(format!("{count} {what} in a row"), end),
        _ => Following::Other,
    };
    let body = match f.name {
        // In programs, two frames agree by chance about once in 17 MB, and
        // three did not in 700 MB.
        "mp1" | "mp2" | "mp3" => return run("frames", 3, crate::mp3::stream(b).map(|found| crate::mp3::run(b, &found))),
        "ac3" => return run("frames", 3, crate::ac3::stream(b).map(|first| crate::ac3::run(b, &first))),
        // Eight packets, in which four counters go on, or two where a table of
        // the stream names a program.
        "mpegts" => {
            let named = |end: usize| crate::mpegts::read(&b[..end]).is_some_and(|stream| !stream.programs.is_empty());
            let found = crate::mpegts::run(b).filter(|found| (found.packets >= 8 && found.counted >= 4) || named(found.end));
            return run("packets", 2, found.map(|found| (found.packets, found.end)));
        }
        // A page has a CRC-32 over all of its bytes, so one is enough.
        "ogg" => {
            return match crate::ogg::pages(b).take_while(|page| page.crc_ok).enumerate().last() {
                Some((k, page)) => Following::Run(format!("{} {} with the right CRC-32", k + 1, if k == 0 { "page" } else { "pages" }), page.at + page.len),
                None => Following::Other,
            };
        }
        "gzip" => crate::inflate::gunzip_head(b, MADE).is_ok(),
        "xz" => crate::xz::head(b, MADE).is_ok(),
        "lzip" => crate::lzip::head(b, MADE).is_ok(),
        "compress" => crate::compress_z::decode_head(b, MADE).is_ok(),
        "zstd" => crate::zstd::head_reads(b, MADE),
        "gif" => crate::gif::walk(b).is_ok_and(|parsed| !parsed.images.is_empty()),
        // The types of a directory's values have the numbers 1 to 13.
        "tiff" => crate::tiff::walk(b)
            .is_ok_and(|parsed| parsed.directories.first().and_then(|(_, first)| first.entries.first()).is_some_and(|entry| (1..=13).contains(&entry.kind))),
        // The stream info block has 34 bytes.
        "flac" => {
            let at = crate::mp3::id3v2_len(b) + 5;
            b.get(at..at + 3) == Some(&[0, 0, 34][..])
        }
        "heif" | "avif" | "cr3" | "mp4" => isobmff_body(b),
        "ttf" | "otf" => font_header(b, 0),
        "ttc" => u32_be(b, 12).is_some_and(|first| font_header(b, first as usize)),
        // The tag table: a count, and 12 bytes for each tag.
        "icc" => u32_be(b, 128).is_some_and(|tags| tags > 0 && icc_extent(b).is_some_and(|size| 132 + 12 * u64::from(tags) <= size as u64)),
        "bpg" => bpg_body(b),
        "rar" => rar_body(b),
        // The parts of a page that a cell may take are the same in every
        // database.
        "sqlite" => b.get(21..24) == Some(&[64, 32, 32][..]),
        "wasm" => wasm_section(b, 8).and_then(|end| within(b, end)).is_some(),
        "macho" => {
            let cpu = if matches!(b.first(), Some(0xCE | 0xCF)) { u32_le(b, 4) } else { u32_be(b, 4) };
            b.starts_with(b"\xCA\xFE\xBA\xBE") || cpu.is_some_and(|cpu| macho_cpu(cpu) != "unknown")
        }
        "pdf" => pdf_body(b),
        _ => true,
    };
    if body { Following::Body } else { Following::Other }
}

/// Whether the font whose table directory is at `at` in `b` has a header
/// table, with the number that the header of every font has. The directory
/// gives the offsets of the tables from the start of `b`.
fn font_header(b: &[u8], at: usize) -> bool {
    const NUMBER: u32 = 0x5F0F_3CF5;
    let Some(font) = b.get(at..) else { return false };
    (0..u16_be(font, 4).map_or(0, usize::from))
        .map(|k| 12 + 16 * k)
        .filter(|&record| matches!(tag(font, record), Some("head" | "bhed")))
        .filter_map(|record| b.get(u32_be(font, record + 8)? as usize..))
        .any(|table| u32_be(table, 12) == Some(NUMBER))
}

/// A number written in groups of seven bits, the lowest first, as RAR 5 and
/// WebAssembly write one, and where it ends.
fn leb128(b: &[u8], at: usize) -> Option<(u64, usize)> {
    let bytes = b.get(at..)?;
    let len = bytes.iter().take(9).position(|&c| c & 0x80 == 0)? + 1;
    Some((bytes[..len].iter().rev().fold(0, |n, &c| (n << 7) | u64::from(c & 0x7F)), at + len))
}

/// Whether a whole box is after the file type box, or the media data, which
/// can be cut short; or, where there is no file type box, the movie box has a
/// movie header.
fn isobmff_body(b: &[u8]) -> bool {
    if b.get(4..8) != Some(&b"ftyp"[..]) {
        return crate::mp4::movie(b).is_some_and(|movie| movie.timescale > 0);
    }
    let Some(next) = u32_be(b, 0).and_then(|size| b.get(size as usize..)) else { return false };
    let whole = || u32_be(next, 0).is_some_and(|size| size >= 8 && within(next, u64::from(size)).is_some());
    tag(next, 4).is_some_and(|kind| kind == "mdat" || whole())
}

/// Whether the bits of a channel, the color space, the width, the height and
/// the length of the picture data are ones that a BPG image can have.
fn bpg_body(b: &[u8]) -> bool {
    let (Some(&layout), Some(&flags)) = (b.get(4), b.get(5)) else { return false };
    let data = bpg_data(b).and_then(|(len, at)| within(b, at.checked_add(len)?));
    layout & 0xF <= 6 && flags >> 4 <= 5 && data.is_some()
}

/// Whether the first header after the signature has the CRC-32 that is
/// stored before it. RAR 4 stores the lower half of it.
fn rar_body(b: &[u8]) -> bool {
    let crc = crate::inflate::crc32;
    if b.get(6) == Some(&0) {
        return b.get(9..20).is_some_and(|header| header[0] == 0x73 && u16_le(b, 7) == Some(crc(header) as u16));
    }
    let end = leb128(b, 12).and_then(|(size, at)| within(b, size.checked_add(at as u64)?));
    end.is_some_and(|end| u32_le(b, 8) == Some(crc(&b[12..end])))
}

/// Whether an object such as `1 0 obj` begins in the first 1024 bytes of a
/// PDF document.
fn pdf_body(b: &[u8]) -> bool {
    let head = &b[..b.len().min(1024)];
    let digits = |before: &[u8]| before.iter().rev().take_while(|c| c.is_ascii_digit()).count();
    crate::byte_simd::find_all(head, b" obj").into_iter().any(|at| {
        let generation = digits(&head[..at]);
        let before = &head[..at - generation];
        generation > 0 && before.last() == Some(&b' ') && digits(&before[..before.len() - 1]) > 0
    })
}

/// The region of `f` at `start` in binary data, where the signature of `f` is
/// found, the header agrees and the format goes on after it
/// ([`after_header`]). It runs as far as the format says, or to the end of the
/// input where the format says nothing.
fn region_at(f: &Format, input: &[u8], start: usize) -> Option<DetectedRegion> {
    let mut bytes = &input[start..];
    if f.name == "stl" {
        // The words of an STL's text say where it ends, and its reader takes
        // no other bytes after them.
        bytes = &bytes[..crate::stl::solids_end(bytes)];
    }
    if matches!((f.check)(bytes), Check::Refutes) {
        return None;
    }
    let following = after_header(f, bytes);
    if matches!(following, Following::Other) {
        return None;
    }
    let (mut candidate, mut extent) = format_type(f, bytes, true)?;
    if let Following::Run(parts, end) = following {
        candidate.evidence.push(parts);
        extent = Some(end);
    }
    let end = match extent {
        Some(len) => start + len,
        None => {
            candidate.evidence.push("its end is not known, so the region goes to the end of the input".to_string());
            input.len()
        }
    };
    Some(DetectedRegion { start, end, types: vec![candidate], regions: Vec::new() })
}

/// The regions found inside binary data: each format whose signature is
/// found past the start, where [`region_at`] finds a region of it. A
/// signature inside an input or a region of its own format is part of it.
fn binary_regions(input: &[u8], types: &[DetectedType]) -> Vec<DetectedRegion> {
    /// Every format's search keys as one search, a group for each set of keys
    /// some format has, and each format's group, in the order of [`FORMATS`].
    /// Made on first use; callers that come first together each make it, the
    /// same search, and one is kept.
    type Search = (crate::byte_simd::Literals, Vec<usize>);
    static SEARCH: crate::set_once::SetOnce<Search> = crate::set_once::SetOnce::new();
    let (literals, group_of) = SEARCH.get_or_build(|| {
        let mut groups: Vec<Vec<Vec<u8>>> = Vec::new();
        let mut group_of = Vec::new();
        for f in FORMATS {
            let keys = signature_keys(f);
            let group = match groups.iter().position(|g| *g == keys) {
                Some(group) => group,
                None => {
                    groups.push(keys);
                    groups.len() - 1
                }
            };
            group_of.push(group);
        }
        let keys: Vec<Vec<&[u8]>> = groups.iter().map(|g| g.iter().map(Vec::as_slice).collect()).collect();
        let refs: Vec<&[&[u8]]> = keys.iter().map(Vec::as_slice).collect();
        (crate::byte_simd::Literals::new(&refs), group_of)
    });
    // Every format's signature found in one pass over the input.
    let hits = literals.find_all(input);
    let mut out = Vec::new();
    for (f, &group) in FORMATS.iter().zip(group_of) {
        if types.iter().any(|c| c.name == f.name) {
            continue;
        }
        let mut covered = 0;
        for &found in &hits[group] {
            let Some(start) = found.checked_sub(f.at).filter(|&start| start > 0 && start >= covered) else { continue };
            if let Some(region) = region_at(f, input, start) {
                covered = region.end;
                out.push(region);
            }
        }
    }
    out.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
    out
}

#[cfg(test)]
mod tests {
    use super::{DetectedRegion, Field, LONG_SPAN, Strength, detect, detect_in, unwrap_lens};

    fn names(input: &[u8]) -> Vec<&'static str> {
        detect(input).types.iter().map(|c| c.name).collect()
    }

    /// A detection through an input's lattice is the detection of its bytes, the
    /// first time and with everything kept, for spans short and long: whole
    /// inputs either side of the length the pyramids are read from, text with
    /// regions and long gaps between them, line endings of every kind, control
    /// bytes, and binary data with a format inside it.
    #[test]
    fn a_detection_through_a_lattice_is_the_detection_of_the_bytes() {
        let prose = "the quiet meadow held its breath for the first time in years\n";
        let long = |text: &str, len: usize| text.repeat(len / text.len() + 1);
        let base64 = "QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVphYmNkZWZnaGlqa2xtbm9wcXJzdHV2d3h5eg==".repeat(8);
        let mut inputs: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"short".to_vec(),
            long(prose, LONG_SPAN - 100).into_bytes(),
            long(prose, LONG_SPAN + 100).into_bytes(),
            long("one\r\ntwo\rthree\nfour\n\r", 3 * LONG_SPAN).into_bytes(),
            format!("{}\n{{\"a\": 1, \"b\": [2, 3]}}\n{base64}\n{}", long(prose, 2 * LONG_SPAN), long(prose, 2 * LONG_SPAN)).into_bytes(),
            format!("{}<svg xmlns=\"http://www.w3.org/2000/svg\"><path d=\"M0 0\"/></svg>{}", long(prose, LONG_SPAN), long(prose, 100)).into_bytes(),
            long("field one\u{1}\u{2} and\u{7} more\n", 2 * LONG_SPAN).into_bytes(),
        ];
        let mut state = 7u64;
        let mut binary: Vec<u8> = (0..2 * LONG_SPAN)
            .map(|_| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (state >> 56) as u8
            })
            .collect();
        inputs.push(binary.clone());
        binary.splice(0..0, png());
        inputs.push(binary);
        for bytes in &inputs {
            let want = (detect(bytes).lines(), detect(bytes).json());
            let input = crate::lattice::Input::new(bytes);
            let first = detect_in(&input);
            assert_eq!((first.lines(), first.json()), want, "{} bytes, the first read", bytes.len());
            let again = detect_in(&input);
            assert_eq!((again.lines(), again.json()), want, "{} bytes, read again", bytes.len());
            let plain = detect_in(bytes.as_slice());
            assert_eq!((plain.lines(), plain.json()), want, "{} bytes, as bytes", bytes.len());
        }
    }

    /// The first type's name and the span of each region, in order.
    fn spans(input: &[u8]) -> Vec<(&'static str, usize, usize)> {
        detect(input).regions.iter().map(|r| (r.types[0].name, r.start, r.end)).collect()
    }

    /// Every region, the ones inside a region after it.
    fn flatten(regions: &[DetectedRegion]) -> Vec<&DetectedRegion> {
        regions.iter().flat_map(|r| std::iter::once(r).chain(flatten(&r.regions))).collect()
    }

    /// The category of the first type `input` reads as, and its fields as a
    /// detect line shows them.
    fn fields(input: &[u8]) -> String {
        let found = detect(input);
        let shown: Vec<String> = found.types[0].fields.iter().map(Field::shown).collect();
        format!("{}: {}", found.types[0].category.label(), shown.join(" "))
    }

    /// A PNG of one pixel: the signature, an IHDR chunk, an IDAT chunk and
    /// the IEND chunk.
    fn png() -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
        b.extend_from_slice(&[0, 0, 0, 13]);
        b.extend_from_slice(b"IHDR");
        b.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
        b.extend_from_slice(&[0x90, 0x77, 0x53, 0xDE]);
        b.extend_from_slice(&[0, 0, 0, 12]);
        b.extend_from_slice(b"IDAT");
        b.extend_from_slice(&[0x08, 0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00]);
        b.extend_from_slice(&[0x18, 0xDD, 0x8D, 0xB0]);
        b.extend_from_slice(&[0, 0, 0, 0]);
        b.extend_from_slice(b"IEND");
        b.extend_from_slice(&[0xAE, 0x42, 0x60, 0x82]);
        b
    }

    #[test]
    fn a_signature_with_a_header_that_agrees_is_confirmed() {
        let found = detect(&png());
        assert_eq!(found.types[0].name, "png");
        assert_eq!(found.types[0].strength, Strength::Confirmed);
        assert_eq!(
            found.types[0].evidence,
            ["signature at 0", "IHDR chunk at 8", "PRONOM signature 58 at 0, anchored at the start", "PRONOM signature 58 at 57, anchored at the end"]
        );
        assert_eq!(found.types.last().map(|c| c.name), Some("data"));
        // The signature alone, with a header that disagrees, is not a PNG.
        let mut broken = png();
        broken[12] = b'X';
        assert_eq!(names(&broken), ["data"]);
    }

    #[test]
    fn each_signature_in_the_table_is_read_with_its_header() {
        let mut pe = vec![0u8; 0x80];
        pe[..2].copy_from_slice(b"MZ");
        pe[0x3C] = 0x40;
        pe[0x40..0x44].copy_from_slice(b"PE\0\0");
        let mut elf = vec![0u8; 64];
        elf[..7].copy_from_slice(b"\x7FELF\x02\x01\x01");
        let mut tar = vec![0u8; 1024];
        tar[..5].copy_from_slice(b"a.txt");
        tar[124..136].copy_from_slice(b"00000000000\0");
        tar[257..263].copy_from_slice(b"ustar\0");
        let sum: u32 = tar[..512].iter().enumerate().map(|(i, &c)| if (148..156).contains(&i) { 32 } else { u32::from(c) }).sum();
        tar[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        let mut sqlite = b"SQLite format 3\0".to_vec();
        sqlite.extend_from_slice(&[0x10, 0x00, 1, 1, 0, 64, 32, 32]);
        sqlite.resize(100, 0);
        let mut bmp = b"BM".to_vec();
        bmp.extend_from_slice(&58u32.to_le_bytes());
        bmp.extend_from_slice(&[0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0]);
        bmp.resize(58, 0);
        for (input, name) in [
            (b"GIF89a\x01\x00\x01\x00\x00\x00\x00;".to_vec(), "gif"),
            (
                b"\xFF\xD8\xFF\xE0\x00\x10JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00\xFF\xC0\x00\x0B\x08\x00\x01\x00\x01\x01\x01\x11\x00\xFF\xDA\x00\x08\x01\x01\x00\x00\x3F\x00\x12\x34\xFF\xD9"
                    .to_vec(),
                "jpeg",
            ),
            (bmp, "bmp"),
            (b"RIFF\x04\x00\x00\x00WEBP".to_vec(), "webp"),
            (b"RIFF\x04\x00\x00\x00WAVE".to_vec(), "wav"),
            (b"fLaC\x00\x00\x00\x22".to_vec(), "flac"),
            (b"OggS\x00\x02\x00\x00".to_vec(), "ogg"),
            (b"MThd\x00\x00\x00\x06\x00\x00\x00\x01\x00\x60".to_vec(), "midi"),
            (b"%PDF-1.7\n%%EOF\n".to_vec(), "pdf"),
            (b"PK\x03\x04\x14\x00\x00\x00\x08\x00".to_vec(), "zip"),
            (b"PK\x05\x06\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00".to_vec(), "zip"),
            (b"\x1F\x8B\x08\x00\x00\x00\x00\x00\x00\x03".to_vec(), "gzip"),
            (b"\x1F\x8B\x08\x00\x00\x00\x00\x00\x00\x13".to_vec(), "gzip"),
            (b"BZh91AY&SY\x00".to_vec(), "bzip2"),
            (b"\xFD7zXZ\x00\x00\x04".to_vec(), "xz"),
            (b"\x28\xB5\x2F\xFD\x20\x00".to_vec(), "zstd"),
            (tar, "tar"),
            (pe, "pe"),
            (elf, "elf"),
            (b"\xCF\xFA\xED\xFE\x07\x00\x00\x01\x03\x00\x00\x00\x02\x00\x00\x00".to_vec(), "macho"),
            (b"\xCA\xFE\xBA\xBE\x00\x00\x00\x02\x01\x00\x00\x07".to_vec(), "macho"),
            (b"\xCA\xFE\xBA\xBE\x00\x00\x00\x41\x00\x10\x0A".to_vec(), "class"),
            (b"\0asm\x01\x00\x00\x00".to_vec(), "wasm"),
            (sqlite, "sqlite"),
        ] {
            let found = detect(&input);
            assert_eq!(found.types[0].name, name, "{:?}", found.types);
            assert_eq!(found.types[0].strength, Strength::Confirmed, "{name}");
        }
    }

    #[test]
    fn each_type_gives_its_category_and_the_fields_in_its_header() {
        // A format the registry also names carries its PUID and MIME type
        // after the header's own fields; the registry's name and version
        // stay off a type TREX reads itself, whose `version` is its own.
        assert_eq!(fields(&png()), "image: width=1 height=1 channels=3 bits_per_channel=8 color=rgb interlaced=false decoded_bytes=3 puid=fmt/11 mime=image/png");
        assert_eq!(fields(b"GIF89a\x01\x00\x01\x00\x80\x00\x00;"), "image: width=1 height=1 channels=1 color=palette colors=2 version=89a puid=fmt/4 mime=image/gif");
        let jpeg = b"\xFF\xD8\xFF\xE1\x00\x08Exif\x00\x00\xFF\xC2\x00\x0B\x08\x00\x02\x00\x03\x01\x01\x11\x00\xFF\xDA\x00\x08\x01\x01\x00\x00\x3F\x00\x12\x34\xFF\xD9";
        assert_eq!(fields(jpeg), "image: width=3 height=2 channels=1 bits_per_channel=8 color=gray process=progressive progressive=true exif=true puid=fmt/41 mime=image/jpeg");
        let mut wav = b"RIFF\x00\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x02\x00".to_vec();
        wav.extend_from_slice(&44100u32.to_le_bytes());
        wav.extend_from_slice(&176_400u32.to_le_bytes());
        wav.extend_from_slice(b"\x04\x00\x10\x00data");
        wav.extend_from_slice(&176_400u32.to_le_bytes());
        assert_eq!(
            fields(&wav),
            "audio: encoding=pcm sample_rate=44100 channels=2 bits_per_sample=16 samples=44100 duration=1 decoded_bytes=0 puid=fmt/141 mime=audio/x-wav"
        );
        // An Ogg page of one segment, whose packet is the codec header.
        let page = |packet: &[u8]| [&b"OggS\x00\x02"[..], &[0; 20], &[1, packet.len() as u8], packet].concat();
        let mut vorbis = b"\x01vorbis\x00\x00\x00\x00\x02".to_vec();
        vorbis.extend_from_slice(&44100u32.to_le_bytes());
        vorbis.extend_from_slice(&[0; 14]);
        let found = detect(&page(&vorbis));
        assert_eq!(found.types[0].evidence, ["signature at 0", "vorbis identification header at 28", "PRONOM signature 1287 at 0, anchored at the start"]);
        assert_eq!(fields(&page(&vorbis)), "audio: streams=1 encoding=vorbis sample_rate=44100 channels=2 puid=fmt/944 mime=application/ogg");
        let mut theora = b"\x80theora\x03\x02\x01\x00\x14\x00\x0F\x00\x01\x40\x00\x00\xF0\x00\x00".to_vec();
        theora.extend_from_slice(&30u32.to_be_bytes());
        theora.extend_from_slice(&1u32.to_be_bytes());
        assert_eq!(detect(&page(&theora)).types[0].what, "an Ogg video stream");
        assert_eq!(fields(&page(&theora)), "video: streams=1 encoding=theora width=320 height=240 frame_rate=30 puid=fmt/944 mime=application/ogg");
        assert_eq!(fields(b"MThd\x00\x00\x00\x06\x00\x00\x00\x01\x00\x60"), "music: format=0 tracks=1 ticks_per_beat=96 decoded_bytes=23");
        assert_eq!(fields(b"%PDF-1.7\n%%EOF\n"), "document: version=1.7 linearized=false encrypted=false puid=fmt/276 mime=application/pdf");
        let mut zip = b"PK\x03\x04\x14\x00\x00\x00\x08\x00".to_vec();
        zip.extend_from_slice(&[0; 16]);
        zip.extend_from_slice(b"\x05\x00\x00\x00a.txt");
        assert_eq!(fields(&zip), "archive: method=deflate encrypted=false first_entry=a.txt");
        assert_eq!(fields(b"\x1F\x8B\x08\x00\x00\x00\x00\x00\x00\x03"), "compressed: method=deflate operating_system=unix puid=x-fmt/266 mime=application/gzip");
        assert_eq!(fields(b"BZh91AY&SY\x00"), "compressed: method=bzip2 block_size=900000 puid=x-fmt/268 mime=application/x-bzip2");
        assert_eq!(fields(b"\xFD7zXZ\x00\x00\x04"), "compressed: check=crc64");
        assert_eq!(fields(b"\x28\xB5\x2F\xFD\x20\x00"), "compressed: method=zstd content_size=0 checksum=false dictionary=false");
        let mut tar = vec![0u8; 1024];
        tar[..5].copy_from_slice(b"a.txt");
        tar[124..136].copy_from_slice(b"00000000000\0");
        tar[257..263].copy_from_slice(b"ustar\0");
        let sum: u32 = tar[..512].iter().enumerate().map(|(i, &c)| if (148..156).contains(&i) { 32 } else { u32::from(c) }).sum();
        tar[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        assert_eq!(fields(&tar), "archive: format=posix entries=1 first_entry=a.txt");
        let mut pe = vec![0u8; 0xA0];
        pe[..2].copy_from_slice(b"MZ");
        pe[0x3C] = 0x40;
        pe[0x40..0x44].copy_from_slice(b"PE\0\0");
        pe[0x44..0x46].copy_from_slice(&0x8664u16.to_le_bytes());
        pe[0x46] = 3;
        pe[0x56..0x58].copy_from_slice(&0x2022u16.to_le_bytes());
        pe[0x58..0x5A].copy_from_slice(&0x20Bu16.to_le_bytes());
        pe[0x9C] = 3;
        assert_eq!(
            fields(&pe),
            "executable: architecture=x86-64 bits=64 byte_order=little kind=library sections=3 subsystem=console puid=x-fmt/411 mime=application/vnd.microsoft.portable-executable"
        );
        let mut elf = vec![0u8; 64];
        elf[..7].copy_from_slice(b"\x7FELF\x02\x01\x01");
        elf[16] = 2;
        elf[18] = 62;
        elf[0x3C] = 5;
        assert_eq!(fields(&elf), "executable: architecture=x86-64 bits=64 byte_order=little kind=executable sections=5 puid=fmt/690");
        let macho = b"\xCF\xFA\xED\xFE\x07\x00\x00\x01\x03\x00\x00\x00\x02\x00\x00\x00";
        assert_eq!(fields(macho), "executable: architecture=x86-64 bits=64 byte_order=little kind=executable");
        assert_eq!(fields(b"\xCA\xFE\xBA\xBE\x00\x00\x00\x02\x01\x00\x00\x07"), "executable: architectures=2 architecture=x86-64");
        assert_eq!(fields(b"\xCA\xFE\xBA\xBE\x00\x00\x00\x41\x00\x10\x0A"), "code: architecture=jvm version=65.0 java=21 constants=15 puid=x-fmt/415");
        assert_eq!(fields(b"\0asm\x01\x00\x00\x00"), "code: architecture=wasm version=1");
        let mut sqlite = b"SQLite format 3\0".to_vec();
        sqlite.extend_from_slice(&[0x10, 0x00, 1, 1, 0, 64, 32, 32]);
        sqlite.resize(100, 0);
        assert_eq!(fields(&sqlite), "database: page_size=4096 encoding=utf-8 journal=rollback");
        let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("{}".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(fields(&utf16), "text: encoding=utf-16le byte_order_mark=true");
        assert_eq!(fields(b"{\"a\": [1]}"), "text: root=object depth=2");
        assert_eq!(fields(b"[[[[]]]]"), "text: root=array depth=4");
        assert_eq!(fields(b"id,name\n1,a\n"), "text: separator=comma columns=2 records=2 header=true");
        // A text value holding a space is quoted.
        assert_eq!(fields(b"<svg width=\"10\" height=\"2em\" viewBox=\"0 0 1 1\"></svg>"), "image: width=10 height=2em view_box=\"0 0 1 1\"");
        assert_eq!(fields(b"TTEuNSAtLjU="), "encoded: decoded_bytes=8");
        assert!(fields(b"a\r\nb").starts_with("text: encoding=utf-8 lines=2 line_ending=crlf texture="), "{}", fields(b"a\r\nb"));
        assert!(fields(b"\x00\x00\x01\x02").contains(" entropy=1.5"), "{}", fields(b"\x00\x00\x01\x02"));
        assert_eq!(fields(b""), "data: ");
    }

    #[test]
    fn a_compressed_stream_is_read_through_its_lens_for_what_it_contains() {
        use crate::inflate::vectors::{GZIP, TEXT, ZLIB};
        let found = detect(GZIP);
        let gz = &found.types[0];
        assert_eq!((gz.name, gz.category.label(), gz.lens), ("gzip", "compressed", Some("gzip")));
        assert_eq!(fields(GZIP), "compressed: method=deflate operating_system=unknown name=notes.txt decoded_bytes=24 puid=x-fmt/266 mime=application/gzip");
        assert_eq!(gz.inner.as_deref().map(|d| d.types[0].name), Some("text"));
        assert_eq!(unwrap_lens(GZIP), Some("gzip"));
        assert!(found.regions.is_empty());
        // The member's true extent: what follows it is a region of its own.
        let mut trailed = GZIP.to_vec();
        trailed.extend_from_slice(b"after the member\n");
        assert_eq!(spans(&trailed), [("gzip", 0, GZIP.len()), ("text", GZIP.len(), trailed.len())]);
        // A stream the lens cannot read is still the format its header says,
        // and the evidence says why it is not read.
        let mut broken = GZIP.to_vec();
        broken[31] ^= 1;
        let bad = detect(&broken);
        assert_eq!(bad.types[0].name, "gzip");
        assert!(bad.types[0].inner.is_none());
        assert_eq!(bad.types[0].evidence[2], "the gzip lens cannot read it: a CRC-32 the bytes do not match at byte 31");
        // A zlib stream is the whole input, confirmed by its inflate.
        let found = detect(ZLIB);
        assert_eq!((found.types[0].name, found.types[0].strength), ("zlib", Strength::Read));
        assert_eq!(fields(ZLIB), "compressed: method=deflate window=32768 level=default decoded_bytes=24");
        assert_eq!(found.types[0].inner.as_deref().map(|d| d.len), Some(TEXT.len()));
        assert_eq!(unwrap_lens(ZLIB), Some("zlib"));
        // A header that checks over bytes that are not a stream is noted on the data.
        let not = detect(b"\x78\x9c\x00\x00\x00\x00\x00\x00\x00\x00");
        assert_eq!(not.types[0].name, "data");
        assert!(not.types[0].evidence[0].starts_with("a zlib header at 0 whose stream does not read: "), "{:?}", not.types[0].evidence);
        // A raw deflate stream, the zlib stream without its header and its
        // check, is read whole and names the deflate lens.
        let raw = &ZLIB[2..ZLIB.len() - 4];
        let found = detect(raw);
        assert_eq!((found.types[0].name, found.types[0].strength), ("deflate", Strength::Read));
        assert_eq!(fields(raw), "compressed: method=deflate decoded_bytes=24");
        assert_eq!(found.types[0].inner.as_deref().map(|d| d.len), Some(TEXT.len()));
        assert_eq!(unwrap_lens(raw), Some("deflate"));
        // A stream that ends before the input does is noted on the data.
        let mut longer = raw.to_vec();
        longer.extend_from_slice(&[0; 8]);
        let cut = detect(&longer);
        assert_eq!(cut.types.last().map(|c| c.name), Some("data"));
        assert!(
            cut.types.last().is_some_and(|c| c.evidence.iter().any(|e| e.starts_with("a deflate stream at 0 that ends at "))),
            "{:?}",
            cut.types.last().map(|c| &c.evidence)
        );
        assert_eq!(unwrap_lens(&longer), None);
    }

    /// A raw deflate stream for which the system refuses the memory is noted
    /// on the data with what was refused and where, not passed over as bytes
    /// that are not a stream; once the system gives the memory it is read whole.
    /// The refusal is of address space reserved ahead, which a 32-bit target
    /// cannot reserve for an input this size.
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn a_deflate_stream_the_system_refuses_memory_is_noted_as_refused() {
        use super::deflate_type;
        use crate::spill::{Ceiling, REGION_STEP};
        let made: Vec<u8> = (0..2 * REGION_STEP).map(|k| (k % 251) as u8).collect();
        let stream = crate::inflate::vectors::stored_blocks(&made);
        let ceiling = Ceiling::at(REGION_STEP);
        // Sixteen whole blocks fit the megabyte, and the seventeenth's bytes
        // start five bytes into it.
        let note = format!("a deflate stream for which the system refused {REGION_STEP} bytes of memory at byte {}", 16 * (5 + 65535) + 5);
        match deflate_type(&stream, false) {
            Ok(found) => panic!("read as {} where the system refused the memory", found.name),
            Err(why) => assert_eq!(why.as_deref(), Some(note.as_str())),
        }
        let found = detect(&stream);
        assert!(found.types.last().is_some_and(|c| c.evidence.contains(&note)), "{:?}", found.types.last().map(|c| &c.evidence));
        drop(ceiling);
        match deflate_type(&stream, false) {
            Ok(found) => assert_eq!(found.name, "deflate"),
            Err(why) => panic!("the stream does not read whole once the memory is given: {why:?}"),
        }
    }

    #[test]
    fn a_brotli_stream_the_system_refuses_memory_is_noted_as_refused() {
        use super::brotli_type;
        use crate::spill::Ceiling;
        // A brotli stream of one uncompressed meta-block of 300 bytes, then
        // the last meta-block, empty: its header is three bytes, its bytes
        // follow, and one byte ends it. Under a ceiling over vectors of 100
        // bytes, the meta-block's room is the first vector to ask past it.
        let made: Vec<u8> = (0..300u32).map(|k| (k * 7 + 1) as u8).collect();
        let mut stream = vec![0xB0, 0x12, 0x10];
        stream.extend_from_slice(&made);
        stream.push(0x03);
        let ceiling = Ceiling::vectors(100);
        let refused = brotli_type(&stream, false);
        drop(ceiling);
        match refused {
            Ok(found) => panic!("read as {} where the system refused the memory", found.name),
            Err(why) => assert_eq!(why.as_deref(), Some("a brotli stream for which the system refused 300 bytes of memory")),
        }
        match brotli_type(&stream, false) {
            Ok(found) => assert_eq!(found.name, "brotli"),
            Err(why) => panic!("the stream does not read whole once the memory is given: {why:?}"),
        }
    }

    /// Where the system refuses the memory for the spectral field's frames,
    /// detection reads on and its structure notes the texture and period
    /// reading not made, with no texture; once the memory is given the same
    /// bytes read with their texture and no such note.
    #[test]
    fn a_spectral_field_the_system_refuses_is_noted_and_detection_reads_on() {
        let bytes: Vec<u8> = (0u32..16_384).map(|k| (k * 31 % 251) as u8).collect();
        let ceiling = crate::spill::Ceiling::vectors(64 << 10);
        let refused = super::detect(&bytes);
        drop(ceiling);
        let structure = refused.types.last().expect("detection ends with the bytes' structure");
        assert!(
            structure.evidence.iter().any(|note| note.starts_with("the texture and period reading was not made: the system refused ")),
            "{:?}",
            structure.evidence
        );
        assert!(!structure.fields.iter().any(|f| f.name == "texture"), "{:?}", structure.fields);
        let read = super::detect(&bytes);
        let whole = read.types.last().expect("detection ends with the bytes' structure");
        assert!(whole.fields.iter().any(|f| f.name == "texture"), "{:?}", whole.fields);
        assert!(!whole.evidence.iter().any(|note| note.contains("texture and period")), "{:?}", whole.evidence);
        // Through an input's lattice the same, and the refused field is not
        // kept: the same input read again with the memory given reads its
        // texture.
        let input = crate::lattice::Input::new(&bytes);
        let ceiling = crate::spill::Ceiling::vectors(64 << 10);
        let refused = super::detect_in(&input);
        drop(ceiling);
        let structure = refused.types.last().expect("detection ends with the input's structure");
        assert!(
            structure.evidence.iter().any(|note| note.starts_with("the texture and period reading was not made: the system refused ")),
            "{:?}",
            structure.evidence
        );
        assert!(!structure.fields.iter().any(|f| f.name == "texture"), "{:?}", structure.fields);
        let read = super::detect_in(&input);
        let whole = read.types.last().expect("detection ends with the input's structure");
        assert!(whole.fields.iter().any(|f| f.name == "texture"), "{:?}", whole.fields);
        assert!(!whole.evidence.iter().any(|note| note.contains("texture and period")), "{:?}", whole.evidence);
    }

    /// Where the system refuses the room for the byte-count pyramid, detection
    /// through an input's lattice counts each long span's own bytes and reads
    /// as detection over the bytes under the same refusal; once the room is
    /// given the two read alike again.
    #[test]
    fn byte_counts_the_system_refuses_are_counted_from_each_span() {
        let bytes: Vec<u8> = (0..6_000).flat_map(|k| format!("line {k} of the text, read as words\n").into_bytes()).collect();
        assert!(bytes.len() >= 2 * super::LONG_SPAN, "spans long enough to read the counts");
        let ceiling = crate::spill::Ceiling::vectors(64 << 10);
        let over_bytes = super::detect(&bytes);
        let through_input = super::detect_in(&crate::lattice::Input::new(&bytes));
        drop(ceiling);
        assert_eq!(through_input, over_bytes);
        assert_eq!(super::detect_in(&crate::lattice::Input::new(&bytes)), super::detect(&bytes));
    }

    /// Each text and stream arm whose reading the system refuses a store
    /// says so in a note naming the store, never that the bytes are of
    /// another kind; once the store is given, each reads its bytes.
    #[test]
    fn an_arm_whose_reading_the_system_refuses_notes_the_refusal() {
        use super::{DetectedType, Unnamed, json_lines, record_stream, xml_type, yaml_type};
        let missing = std::env::temp_dir().join(format!("trex-detect-refused-{}", std::process::id())).join("missing");
        let at = format!("the system refused the spill store at {}", missing.display());
        let markup: &[u8] = b"<r xmlns=\"urn:x\"><c/></r>";
        let lines: &[u8] = b"{\"a\": 1}\n{\"a\": 2}\n{\"a\": 3}\n";
        let yaml: &[u8] = b"a: 1\nb: [2, 3]\n";
        let header = crate::rows::Header {
            kind: crate::rows::StreamKind::Free,
            table: String::new(),
            rowids: false,
            columns: Vec::new(),
            indexes: Vec::new(),
            pages: vec![crate::rows::Page { number: 2, parent: 0, interior: false, free: 100, freeblocks: 0, fragmented: 0, cells: 0 }].into(),
            rows: 0,
        };
        let stream = crate::rows::Writer::new(&header).finish();
        let refused = |found: Result<DetectedType, Unnamed>, opening: &str| match found {
            Ok(found) => panic!("{opening}: read as {}", found.name),
            Err(Unnamed::Refused(note)) => assert!(note.starts_with(&format!("{opening}{at}")), "{note}"),
            Err(Unnamed::Note(note)) => panic!("{opening}: noted as bytes that do not read: {note}"),
            Err(Unnamed::Other) => panic!("{opening}: passed over as bytes of another kind"),
        };
        let forced = crate::spill::Forced::to(missing.clone());
        refused(xml_type(markup, false), "an XML reading for which ");
        refused(json_lines(lines), "a JSON Lines reading for which ");
        refused(yaml_type(yaml), "a YAML reading for which ");
        refused(record_stream(&stream, &[]), "a record stream's header for which ");
        drop(forced);
        assert!(!missing.exists(), "the refused stores make no folder");
        let read = |found: Result<DetectedType, Unnamed>, name: &str| match found {
            Ok(found) => assert_eq!(found.name, name),
            Err(Unnamed::Refused(note) | Unnamed::Note(note)) => panic!("{name}: {note}"),
            Err(Unnamed::Other) => panic!("{name}: passed over as bytes of another kind"),
        };
        read(xml_type(markup, false), "xml");
        read(json_lines(lines), "jsonl");
        read(yaml_type(yaml), "yaml");
        read(record_stream(&stream, &[]), "rows");
    }

    /// Markup whose XML reading the system refused is not weighed as YAML in
    /// its place: the note says what was refused, and no YAML reading is
    /// tried, so none is noted either.
    #[test]
    fn markup_whose_xml_reading_the_system_refused_is_not_weighed_as_yaml() {
        let missing = std::env::temp_dir().join(format!("trex-detect-xml-refused-{}", std::process::id())).join("missing");
        let forced = crate::spill::Forced::to(missing.clone());
        let found = detect(b"<r xmlns=\"urn:x\"><c/></r>");
        drop(forced);
        assert!(found.types.iter().all(|t| t.name != "xml" && t.name != "yaml"), "{:?}", found.types.iter().map(|t| t.name).collect::<Vec<_>>());
        let evidence = &found.types.last().expect("the structure").evidence;
        assert!(evidence.iter().any(|e| e.starts_with("an XML reading for which the system refused the spill store at ")), "{evidence:?}");
        assert!(!evidence.iter().any(|e| e.contains("YAML")), "{evidence:?}");
    }

    #[test]
    fn a_short_signature_in_text_is_not_a_format() {
        assert_eq!(names(b"BM is a bitmap; MZ opens an executable"), ["text"]);
        assert_eq!(names(b"GIF89a is the later GIF version"), ["text"]);
    }

    #[test]
    fn text_in_another_encoding_reads_through_the_text_lens() {
        let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("{\"a\": 1}".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let found = detect(&utf16);
        assert_eq!(found.types[0].name, "utf-16le");
        assert_eq!(found.types[0].lens, Some("text"));
        let inner = found.types[0].inner.as_deref().expect("decoded");
        assert_eq!(inner.types[0].name, "json");
    }

    #[test]
    fn the_unwrap_lens_is_the_first_lens_the_full_detection_names() {
        let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("TTEuNSAtLjU=".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let png = png();
        // A table behind a byte order mark: the table ranks first and names
        // its cut, and the mark's `text` is the first unwrap lens named.
        let inputs: [&[u8]; 6] = [&utf16, b"TTEuNSAtLjU=", b"\xEF\xBB\xBFid,name\n1,a\n", b"plain text", b"", &png];
        assert_eq!(inputs.map(unwrap_lens), [Some("text"), Some("base64"), Some("text"), None, None, Some("png")]);
        let unwraps = |l: &&str| crate::lens::kind(&crate::lens::parse(l).expect("a shipped lens")) == Some(crate::lens::Kind::Unwrap);
        for input in inputs {
            let full = detect(input).types.iter().filter_map(|c| c.lens).find(unwraps);
            assert_eq!(unwrap_lens(input), full, "{input:?}");
        }
    }

    #[test]
    fn json_and_tables_are_taken_only_on_a_whole_read() {
        assert_eq!(names(b" {\"a\": [1, 2.5e3, true, null, \"x\\n\"]}\n"), ["json", "text"]);
        assert_eq!(names(b"[[[[]]]]"), ["json", "text"]);
        assert_eq!(names(b"{\"a\": 1,}"), ["text"], "a trailing comma is not JSON");
        assert_eq!(names(b"{\"a\": 1} and more"), ["text"]);
        assert_eq!(names(b"42"), ["text"], "a scalar is not a document");
        let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
        assert_eq!(names(deep.as_bytes()), ["json", "text"], "nesting of any depth reads");
        assert_eq!(names(b"id,name\n1,\"a, b\"\n2,c\n"), ["csv", "text"]);
        assert_eq!(names(b"id\tname\n1\ta\n"), ["tsv", "text"]);
        assert_eq!(names(b"a,b\nc\n"), ["text"], "the counts differ");
        assert_eq!(names(b"a,b\n"), ["text"], "one record compares with nothing");
    }

    #[test]
    fn base64_is_taken_where_the_lexer_or_its_decoded_bytes_confirm_it() {
        let found = detect(b"TTEuNSAtLjU=");
        assert_eq!(found.types[0].name, "base64");
        assert_eq!(
            found.types[0].evidence,
            ["12 characters of the base64 alphabet", "a whole decode to 8 bytes", "its decoded bytes read as text"]
        );
        // A word, or a path the lexer types as base64, that decodes to bytes
        // of no type is what it reads as: TREX's own source holds both.
        assert_eq!(names(b"test"), ["text"]);
        assert_eq!(names(b"kernels/compress"), ["text"]);
        assert!(detect(b"see content/docs/reference/axes/flow and INT8/BF16/FP16").regions.is_empty());
        // Base64 of binary data is taken by the lexer's recognizer, its line
        // breaks aside, and what it decodes to is detected in turn.
        let lines = [&b"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVQI12P4z8AAAAMB\nAQAYH"[..], b"Y2wAAAAAElFTkSuQmCC\n"].concat();
        let found = detect(&lines);
        assert_eq!(found.types[0].name, "base64");
        let inner = found.types[0].inner.as_deref().expect("decoded");
        assert_eq!(inner.types[0].name, "png");
    }

    #[test]
    fn regions_partition_text_into_payloads_objects_svg_elements_and_the_text_between() {
        let input = b"GET /a 200 {\"user\": \"bob\", \"ms\": 12} token=aGVsbG8gd29ybGQhIQ== <svg width=\"1\"></svg>\n";
        let found = detect(input);
        assert_eq!(found.types[0].name, "text");
        let regions: Vec<(&str, &[u8])> =
            found.regions.iter().map(|r| (r.types[0].name, &input[r.start..r.end])).collect();
        assert_eq!(
            regions,
            [
                ("text", &b"GET /a 200 "[..]),
                ("json", &b"{\"user\": \"bob\", \"ms\": 12}"[..]),
                ("text", &b" token="[..]),
                ("base64", &b"aGVsbG8gd29ybGQhIQ=="[..]),
                ("text", &b" "[..]),
                ("svg", &b"<svg width=\"1\"></svg>"[..]),
                ("text", &b"\n"[..]),
            ]
        );
        let payload = found.regions[3].types[0].inner.as_deref().expect("decoded");
        assert_eq!(payload.types[0].name, "text");
        // Every byte is in one region, in order.
        assert_eq!(found.regions[0].start, 0);
        assert!(found.regions.windows(2).all(|w| w[0].end == w[1].start));
        assert_eq!(found.regions.last().map(|r| r.end), Some(input.len()));
        // Text with nothing of its own inside is one region, the whole, and is
        // not listed; code's braces hold no JSON.
        assert!(detect(b"fn main() { let x = 1; }").regions.is_empty());
        // A payload inside an object is inside the object's region.
        let nested = b"x {\"k\": \"aGVsbG8gd29ybGQhIQ==\"} y";
        let found = detect(nested);
        assert_eq!(found.regions.iter().map(|r| r.types[0].name).collect::<Vec<_>>(), ["text", "json", "text"]);
        assert_eq!(found.regions[1].regions.len(), 1);
        assert_eq!(found.regions[1].regions[0].types[0].name, "base64");
        let lines = found.lines();
        assert!(lines.iter().any(|l| l.starts_with("  [9..29] encoded/base64 (read)")), "{lines:?}");
        assert!(found.json().contains("\"regions\":[{\"start\":9,\"end\":29,"), "{}", found.json());
    }

    /// The regions inside text read over a lex the measured placement writes
    /// to the spill folder are the regions read over one in memory, through
    /// the bytes and through an input's lattice; where the system refuses the
    /// lex's store, the text is detected with no regions, and its structure
    /// says what was not read.
    #[test]
    fn text_regions_read_over_a_spilled_lex_are_those_read_in_memory() {
        let input: &[u8] = b"GET /a 200 {\"user\": \"bob\", \"ms\": 12} token=aGVsbG8gd29ybGQhIQ== <svg width=\"1\"></svg>\n";
        let in_memory = detect(input);
        assert_eq!(in_memory.regions.len(), 7, "{:?}", in_memory.regions);
        assert_eq!(detect_in(&crate::lattice::Input::new(input)).regions, in_memory.regions, "through an input, in memory");
        let folder = std::env::temp_dir().join(format!("trex-detect-regions-spilled-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("the spill folder is made");
        let forced = crate::spill::Forced::to(folder.clone());
        let over_bytes = detect(input);
        let through_input = detect_in(&crate::lattice::Input::new(input));
        drop(forced);
        assert_eq!(over_bytes.regions, in_memory.regions, "over the bytes, spilled");
        assert_eq!(through_input.regions, in_memory.regions, "through an input, spilled");
        let missing = folder.join("missing");
        let forced = crate::spill::Forced::to(missing.clone());
        let refused = detect(input);
        drop(forced);
        assert!(!missing.exists(), "the refused store makes no folder");
        std::fs::remove_dir_all(&folder).expect("the spill folder is removed");
        assert!(refused.regions.is_empty(), "{:?}", refused.regions);
        let evidence = &refused.types.last().expect("the structure").evidence;
        assert!(evidence.iter().any(|e| e.starts_with("the regions inside the text were not read: the system refused the spill store at ")), "{evidence:?}");
    }

    #[test]
    fn regions_partition_binary_data_into_formats_whose_headers_agree_and_the_data_between() {
        let mut input = vec![0u8; 100];
        input.extend_from_slice(&png());
        let png_end = input.len();
        input.extend_from_slice(&[0xAB; 50]);
        let found = detect(&input);
        assert_eq!(found.types.iter().map(|c| c.name).collect::<Vec<_>>(), ["data"]);
        assert_eq!(spans(&input), [("data", 0, 100), ("png", 100, png_end), ("data", png_end, input.len())]);
        // A format that opens the input runs as far as its header says, and
        // what follows is a region of its own.
        let mut trailed = png();
        let end = trailed.len();
        trailed.extend_from_slice(&[0xAB; 50]);
        assert_eq!(detect(&trailed).types[0].name, "png");
        assert_eq!(spans(&trailed), [("png", 0, end), ("data", end, end + 50)]);
        assert!(detect(&png()).regions.is_empty(), "one region, the whole");
        // A two-byte signature whose header disagrees is not a region.
        let mut noise = vec![0xAAu8; 200];
        noise[40..42].copy_from_slice(b"MZ");
        noise[90..92].copy_from_slice(b"BM");
        assert!(detect(&noise).regions.is_empty());
    }

    #[test]
    fn a_byte_order_mark_runs_as_far_as_its_text_decodes() {
        let mut input = vec![0xFF, 0xFE];
        input.extend("hi".encode_utf16().flat_map(u16::to_le_bytes));
        input.extend_from_slice(&[0x00, 0x00, 0x01, 0x02, 0x03, 0x80, 0xFF, 0x10]);
        let found = detect(&input);
        assert_eq!(found.types.iter().map(|c| c.name).collect::<Vec<_>>(), ["data"]);
        assert_eq!(spans(&input), [("utf-16le", 0, 6), ("data", 6, input.len())]);
        let inner = found.regions[0].types[0].inner.as_deref().expect("decoded");
        assert_eq!((inner.len, inner.types[0].name), (2, "text"));
        assert_eq!(unwrap_lens(&input), None, "a mark over part of the input unwraps none of it");
        // Marked text that decodes whole is the whole input's type.
        let whole: Vec<u8> = [0xFF, 0xFE].into_iter().chain("hi".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(detect(&whole).types[0].name, "utf-16le");
        assert!(detect(&whole).regions.is_empty());
    }

    #[test]
    fn signatures_that_occur_by_chance_in_real_files_are_refuted() {
        // From Alarm01.wav at 28733, where audio samples spell a JPEG's start
        // of image followed by 0x0C, which is not a marker.
        let audio = b"\xFF\xD8\xFF\x0C\x05\x0C\x05\x81\x04\x81\x04\x81\x00\x81\x00\x1D\xFF\x1D\xFF\x4B\xFF\x4B\xFF\xFA";
        // From the same file at 30389, where a start of scan follows the
        // start of image with no frame header before it.
        let scan = b"\xFF\xD8\xFF\xDA\xFF\xDA\xFF\x03\x00\x03\x00\x1E\x00\x1E\x00\x12\x00\x12\x00\x08\x00\x08\x00\x09";
        // From Windows Proximity Connection.wav at 89611, where a frame
        // header gives itself 65,520 bytes, which no component count makes.
        let frame = b"\xFF\xD8\xFF\xC1\xFF\xF0\xFF\xDC\xFF\xE2\xFF\xDC\xFF\xC9";
        // From a PDF's compressed stream at 630969, where the gzip opening
        // is followed by an extra-flags byte and an operating system gzip
        // never writes.
        let stream = b"\x1F\x8B\x08\x08\x08\x98\x3F\x7F\x3E\x56\x65\xBA\x51\x70\xBB\x69\x4B\xA5\x25\xDF\x4D\xDB\xE3\xED";
        for (bytes, name) in [(&audio[..], "jpeg"), (&scan[..], "jpeg"), (&frame[..], "jpeg"), (&stream[..], "gzip")] {
            let mut input = vec![0xAAu8; 64];
            input.extend_from_slice(bytes);
            input.extend_from_slice(&[0xAA; 64]);
            assert!(detect(&input).regions.is_empty(), "{name}: {:?}", detect(&input).regions);
            assert!(!names(bytes).contains(&name), "{name}");
        }
        // The registry's gzip signature matches the stream too, and the
        // header that refutes it keeps the registry from naming it; the
        // input's structure notes the signature.
        let found = detect(stream);
        let data = found.types.last().expect("the structure type");
        assert!(data.evidence.iter().any(|e| e == "a PRONOM signature for gzip, which the header refutes"), "{:?}", data.evidence);
    }

    fn documented(name: &str) -> Vec<u8> {
        std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/documented").join(name)).expect("a file of the documentation's examples")
    }

    /// What detection decodes from a picture or a sound is listed as its
    /// pixels or samples and as data, and as nothing else. A file inside the
    /// pixels is a region of them.
    #[test]
    fn decoded_pixels_and_samples_are_not_listed_as_another_kind() {
        use crate::png::build;
        for (width, height) in [(48u32, 32u32), (32, 16), (64, 64), (100, 40)] {
            let mut rows = Vec::new();
            for y in 0..height {
                rows.push(0);
                rows.extend((0..width).flat_map(|x| [(x * 255 / width) as u8, (y * 255 / height) as u8, 160]));
            }
            let found = detect(&build::png(build::ihdr(width, height, 8, 2, false), &[], &rows, usize::MAX));
            assert_eq!(found.types[0].name, "png");
            let inner = found.types[0].inner.as_deref().expect("the pixels are detected");
            assert_eq!(inner.len, (3 * width * height) as usize);
            let others: Vec<&str> = inner.types.iter().map(|t| t.name).filter(|&name| name != "pixels").collect();
            assert_eq!(others, ["data"], "{width} by {height}");
            assert!(inner.regions.is_empty(), "{width} by {height}: {:?}", inner.regions);
        }
        let found = detect(&documented("talk.wav"));
        let inner = found.types[0].inner.as_deref().expect("the samples are detected");
        assert_eq!(inner.types.iter().map(|t| t.name).collect::<Vec<_>>(), ["data"]);
        let hidden = png();
        let row: Vec<u8> = std::iter::repeat_n(0, 11).chain(hidden.iter().copied()).chain([0; 9]).collect();
        let found = detect(&build::png(build::ihdr(row.len() as u32 - 1, 1, 8, 0, false), &[], &row, usize::MAX));
        let inner = found.types[0].inner.as_deref().expect("the pixels are detected");
        assert!(inner.regions.iter().any(|r| r.types[0].name == "png" && (r.start, r.end) == (10, 10 + hidden.len())), "{:?}", inner.regions);
    }

    /// A font's table directory is read whole: each tag is ASCII and each
    /// table is after the directory. The events of a MIDI file have the bytes
    /// of the signature and a count, and nothing else of a font.
    #[test]
    fn a_font_needs_a_whole_table_directory() {
        let font = |tags: [&[u8; 4]; 2], offsets: [u32; 2]| {
            let mut out = b"\0\x01\0\0\0\x02\0\x20\0\x01\0\0".to_vec();
            for (tag, offset) in tags.into_iter().zip(offsets) {
                out.extend_from_slice(tag);
                out.extend_from_slice(&[0; 4]);
                out.extend_from_slice(&offset.to_be_bytes());
                out.extend_from_slice(&4u32.to_be_bytes());
            }
            out.extend_from_slice(&[7; 8]);
            out
        };
        let whole = font([b"cmap", b"glyf"], [44, 48]);
        assert_eq!(names(&whole)[0], "ttf");
        assert_eq!(names(&whole[..30])[0], "ttf", "a font cut inside its directory");
        for (bytes, what) in [
            (font([b"cmap", b"gl\0f"], [44, 48]), "a tag that is not text"),
            (font([b"cmap", b"glyf"], [44, 40]), "a table inside the directory"),
            (font([b"cmap", b"glyf"], [900, 904]), "no table in the input"),
        ] {
            assert!(!names(&bytes).contains(&"ttf"), "{what}");
        }
        let found = detect(&documented("song.mid"));
        let events = found.types[0].inner.as_deref().expect("the events are detected");
        assert!(events.regions.is_empty(), "{:?}", events.regions);
    }

    /// A format whose headers give the offsets and the lengths of its parts
    /// ends with the last one, whatever comes after it. The fonts of a
    /// collection are no regions of their own.
    #[test]
    fn a_font_a_module_and_a_bpg_image_end_with_their_last_part() {
        let directory = |tables: &[(&[u8; 4], u32, u32)]| {
            let mut out = [&b"\0\x01\0\0"[..], &(tables.len() as u16).to_be_bytes(), &[0; 6]].concat();
            for (tag, place, len) in tables {
                out.extend_from_slice(&[&tag[..], &[0; 4], &place.to_be_bytes(), &len.to_be_bytes()].concat());
            }
            out
        };
        let header = b"\0\x01\0\0\0\x01\0\0\x11\x22\x33\x44\x5F\x0F\x3C\xF5";
        let font = [&directory(&[(b"glyf", 60, 5), (b"head", 44, 16)])[..], header, b"glyph\0\0\0"].concat();
        let places = [32u32, 60].map(u32::to_be_bytes).concat();
        let signature = [&b"DSIG"[..], &6u32.to_be_bytes(), &104u32.to_be_bytes()].concat();
        let one = directory(&[(b"head", 88, 16)]);
        let collection = [&b"ttcf\0\x02\0\0\0\0\0\x02"[..], &places, &signature, &one, &one, header, b"signed\0\0"].concat();
        let module = b"\0asm\x01\0\0\0\x01\x07\x01\x60\x02\x7F\x7F\x01\x7F\0\x05\x04name".to_vec();
        let image = b"BPG\xFB\x20\x08\x81\x00\x40\x05\x03ext12345".to_vec();
        let around = b"\x48\x8B\x05\x11\x22\x33\x44\xE8".repeat(8);
        for (name, bytes) in [("ttf", font), ("ttc", collection), ("wasm", module), ("bpg", image)] {
            let found = super::binary_regions(&[&around[..], &bytes, &around].concat(), &[]);
            let shown: Vec<(&str, usize, usize)> = found.iter().map(|r| (r.types[0].name, r.start, r.end)).collect();
            assert_eq!(shown, [(name, 64, 64 + bytes.len())]);
        }
    }

    #[test]
    fn a_signature_over_zero_bytes_is_named_by_the_registry_alone() {
        // The registry's skeleton of a Windows executable: the signature's
        // bytes and nothing else, so the PE header check finds no header to
        // read, and a header that says nothing refutes nothing.
        let mut stub = vec![0u8; 26];
        stub[..2].copy_from_slice(b"MZ");
        stub[22..26].copy_from_slice(b"PE\0\0");
        let found = detect(&stub);
        let pe = &found.types[0];
        assert_eq!((pe.name, pe.category.label(), pe.strength), ("pe", "executable", Strength::Signature));
        assert!(pe.fields.iter().any(|f| f.shown() == "puid=x-fmt/411"), "{:?}", pe.fields);
        assert_eq!(pe.evidence.last().map(String::as_str), Some("every byte outside the signature is zero"));
        // A byte set outside the signature is a header, and this one refutes.
        stub[10] = 0x42;
        assert_eq!(names(&stub), ["data"]);
    }

    #[test]
    fn a_jpeg_ls_frame_is_read_as_a_jpeg() {
        // A JPEG-LS frame header (SOF55), 225 by 225 pixels in three
        // components, then its start of scan, two bytes of scan and the end
        // of image.
        let mut jls = b"\xFF\xD8\xFF\xF7\x00\x11\x08\x00\xE1\x00\xE1\x03\x01\x11\x00\x02\x11\x00\x03\x11\x00".to_vec();
        jls.extend_from_slice(b"\xFF\xDA\x00\x0C\x03\x01\x00\x02\x00\x03\x00\x00\x01\x00\x12\x34\xFF\xD9");
        let found = detect(&jls);
        assert_eq!((found.types[0].name, found.types[0].strength), ("jpeg", Strength::Confirmed));
        assert_eq!(fields(&jls), "image: width=225 height=225 channels=3 bits_per_channel=8 color=rgb process=jpeg_ls progressive=false exif=false puid=fmt/41 mime=image/jpeg");
    }

    #[test]
    fn a_random_key_in_text_reads_as_base64_against_the_rest_of_the_input() {
        // Keys the system's generator made, in lines added to TREX's own
        // source, which is the rest of the input they are read against.
        let keys = [
            "884R3nbI/BTYUjCb",
            "ri5b6gX6t+CPJVxPq+6F4w==",
            "LDi6aKdS82krVvrJqzRrq9ovYL27pYen",
            "vMiXXJR4xLMfw/asvpwKmeuRPw9dozgMBM3uJVLOthA=",
            "P5df6CBYyz2hfR8jDHVPcwb30lKUqtfO1jjrI2e8KcgC/+QiENRvvLgt3YX8O5bo",
        ];
        let mut input = include_str!("lens.rs").to_string();
        for key in keys {
            input.push_str(&format!("let secret = \"{key}\";\n"));
        }
        let found = detect(input.as_bytes());
        for key in keys {
            let at = input.find(key).expect("the key is in the input");
            let region = found.regions.iter().find(|r| r.start == at && r.end == at + key.len());
            let region = region.unwrap_or_else(|| panic!("{key} is not a region: {:?}", found.regions));
            assert_eq!(region.types[0].name, "base64", "{key}");
        }
    }

    /// The counts of the bytes `model` has seen after `context`, where it has
    /// the context.
    fn counts_after(model: &super::Ngrams, context: super::Context) -> Option<[u32; 256]> {
        model.after(context).map(|after| match after {
            super::After::Row(row) => *row,
            super::After::Few(few) => {
                let mut row = [0; 256];
                for (b, count) in few.bytes.into_iter().zip(few.counts).filter(|&(_, count)| count > 0) {
                    row[usize::from(b)] = count;
                }
                row
            }
        })
    }

    #[test]
    fn the_ngram_model_counts_what_a_map_of_its_contexts_counts() {
        // The map the model's rows are read against: each context's bytes as
        // its key, counted by the same rule, so the row the model gives a
        // context must be the map's for those bytes, and a context the map
        // does not have must have no row.
        fn counted(input: &[u8], spans: &[(usize, usize)]) -> std::collections::HashMap<Vec<u8>, [u32; 256]> {
            let mut counts = std::collections::HashMap::new();
            for &(start, end) in spans {
                for t in start..end {
                    for k in 0..=super::ORDER.min(t) {
                        counts.entry(input[t - k..t].to_vec()).or_insert([0u32; 256]);
                    }
                }
            }
            let mut last = [false; 256];
            for ctx in counts.keys() {
                if let Some(&b) = ctx.last() {
                    last[usize::from(b)] = true;
                }
            }
            for t in 0..input.len() {
                let next = usize::from(input[t]);
                if let Some(row) = counts.get_mut(&input[t..t]) {
                    row[next] += 1;
                }
                if t > 0 && last[usize::from(input[t - 1])] {
                    for k in 1..=super::ORDER.min(t) {
                        if let Some(row) = counts.get_mut(&input[t - k..t]) {
                            row[next] += 1;
                        }
                    }
                }
            }
            counts
        }
        /// The code length of `input[t]` over the map: the longest context
        /// first, one whose bytes are all excluded passed over, an escape at
        /// each that has not seen the byte, whose bytes are then excluded.
        fn bits_over(map: &std::collections::HashMap<Vec<u8>, [u32; 256]>, input: &[u8], t: usize) -> f64 {
            let actual = usize::from(input[t]);
            let mut excluded = [false; 256];
            let mut bits = 0.0;
            for k in (0..=super::ORDER.min(t)).rev() {
                let Some(row) = map.get(&input[t - k..t]) else { continue };
                let kept: Vec<(usize, u32)> = row.iter().copied().enumerate().filter(|&(b, count)| count > 0 && !excluded[b]).collect();
                let total: u32 = kept.iter().map(|&(_, count)| count).sum();
                if total == 0 {
                    continue;
                }
                let all = f64::from(total + kept.len() as u32);
                if let Some(&(_, seen)) = kept.iter().find(|&&(b, _)| b == actual) {
                    return bits - (f64::from(seen) / all).log2();
                }
                bits -= (kept.len() as f64 / all).log2();
                for (b, _) in kept {
                    excluded[b] = true;
                }
            }
            bits + (excluded.iter().filter(|&&e| !e).count() as f64).log2()
        }
        let same = |model: &super::Ngrams, map: &std::collections::HashMap<Vec<u8>, [u32; 256]>, input: &[u8], spans: &[(usize, usize)]| {
            let tables = model.ones.iter().chain(&model.twos).chain([&model.empty]).filter(|&&row| row != super::NO_ROW).count();
            assert_eq!(tables + model.threes.len(), map.len(), "the contexts the map has");
            for t in 0..=input.len() {
                for k in 0..=super::ORDER.min(t) {
                    let counts = counts_after(model, super::Context::before(input, t, k));
                    assert_eq!(counts.as_ref(), map.get(&input[t - k..t]), "the context {:?} before {t}", &input[t - k..t]);
                }
            }
            for t in spans.iter().flat_map(|&(start, end)| start..end) {
                assert!(model.bits_at(input, t).total_cmp(&bits_over(map, input, t)).is_eq(), "the byte at {t}");
            }
        };
        let mut noise = Vec::with_capacity(4096);
        let mut state = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..4096 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            noise.push(b"ABab01+/=\n "[(state % 11) as usize]);
        }
        let text = b"key=aGVsbG8gd29ybGQ= and aGVsbG8gd29ybGQ= again, QUJDREVGRw== last".to_vec();
        for (input, spans) in [
            (text.clone(), vec![(4, 20), (25, 41), (49, 61)]),
            (text, vec![(0, 3), (0, 3)]),
            (noise.clone(), vec![(0, 64), (100, 900), (2000, 2100), (4000, 4096)]),
            (noise, vec![]),
        ] {
            let mut model = super::Ngrams::of(&input, &spans);
            let mut map = counted(&input, &spans);
            same(&model, &map, &input, &spans);
            // A run's counts taken away, as a copy of it is before it is read.
            if let Some(&(start, end)) = spans.last() {
                assert!(model.adjust(&input, start, end - start, 1, true), "a counted span's counts are there to take");
                for t in start..end {
                    for k in 0..=super::ORDER.min(t) {
                        if let Some(row) = map.get_mut(&input[t - k..t]) {
                            let cell = &mut row[usize::from(input[t])];
                            *cell = cell.saturating_sub(1);
                        }
                    }
                }
                same(&model, &map, &input, &spans);
            }
        }
    }

    #[test]
    fn the_rest_of_an_input_answers_each_run_as_every_copy_taken_out_for_it_answers() {
        /// The answer for the run `start..end` over models of the whole input:
        /// each copy of the run taken out of both, one at a time, the run
        /// priced, and each copy put back.
        fn every_copy_taken_out(input: &[u8], model: &mut super::Ngrams, typography: &mut super::Typography, start: usize, end: usize) -> bool {
            let run = &input[start..end];
            let body_len = run.iter().position(|&c| c == b'=').unwrap_or(run.len());
            let body = &run[..body_len];
            if !super::unstructured(body) {
                return false;
            }
            let copies = crate::byte_simd::find_all(input, run);
            for &at in &copies {
                model.adjust(input, at, run.len(), 1, true);
                typography.count(run, -1.0);
            }
            let uniform = 6.0 * body_len as f64;
            let random = typography.bits(body) > uniform && model.bits_learning(input, start, start + body_len) > uniform;
            for &at in &copies {
                model.adjust(input, at, run.len(), 1, false);
                typography.count(run, 1.0);
            }
            random
        }
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut key = |len: usize| -> String {
            (0..len)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    char::from(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"[(state >> 58) as usize])
                })
                .collect()
        };
        // Runs that come many times, after different bytes: two names, and two
        // keys, one with padding.
        let (name, other) = ("GeneratedMethodAccessor8".to_string(), "/InternalSignatureID".to_string());
        let (short, padded) = (key(24), format!("{}=", key(43)));
        let mut log = String::new();
        for line in 0..60 {
            let (called, token) = if line % 3 == 0 { (&other, &padded) } else { (&name, &short) };
            log.push_str(&format!("2015-10-18 18:01:{line:02} INFO [main] at {called}.invoke(line {}) token{}{token}\n", line * 7, ["=", ": ", " \""][line % 3]));
        }
        // A run whose ends are the same bytes, with copies that share them,
        // beside copies of it alone, in the text and at its start.
        let (ends, middle) = (key(8), key(16));
        let folded = format!("{ends}{middle}{ends}");
        let shared = format!("{ends}{middle}{ends}{middle}{ends}");
        let overlapping = format!("{folded} opens {log}id={shared} then \"{folded}\" and {shared} and {short}.\n");
        let source = include_str!("fxhash.rs");
        let mut answers = [0usize; 2];
        for (input, runs, folds) in [
            (format!("{source}{log}"), vec![&name, &other, &short, &padded], false),
            (format!("{short}{log}"), vec![&name, &other, &short, &padded], false),
            (format!(" {short}{log}"), vec![&name, &short, &padded], false),
            (format!("{source}{overlapping}"), vec![&name, &folded, &shared, &short, &padded], true),
            (overlapping, vec![&folded, &short, &shared, &other, &padded], true),
        ] {
            let input = input.as_bytes();
            let mut spans: Vec<(usize, usize)> = Vec::new();
            for run in runs {
                for at in crate::byte_simd::find_all(input, run.as_bytes()) {
                    spans.push((at, at + run.len()));
                }
            }
            spans.sort_unstable();
            // Each run's copies searched for alone, and every run's found at
            // once.
            for searched in [0, super::SEARCHED_ALONE] {
                let mut model = super::Ngrams::of(input, &spans);
                let mut typography = super::Typography::of(input);
                let mut rest = super::Rest::of(input, spans.clone());
                rest.searched = searched;
                // Every run, in order and then from the last.
                for &(start, end) in spans.iter().chain(spans.iter().rev()) {
                    let random = every_copy_taken_out(input, &mut model, &mut typography, start, end);
                    let run = String::from_utf8_lossy(&input[start..end]);
                    assert_eq!(rest.finds_random(start, end), random, "{run:?} at {start} of {} bytes", input.len());
                    answers[usize::from(random)] += 1;
                }
                let kept = rest.model.as_ref().expect("a run needed the model");
                let same_counts = |other: &super::Ngrams| {
                    let contexts = || (0..=input.len()).flat_map(|t| (0..=super::ORDER.min(t)).map(move |k| super::Context::before(input, t, k)));
                    contexts().all(|context| counts_after(&model, context) == counts_after(other, context))
                };
                assert!(same_counts(kept), "the model keeps the counts every copy taken out and put back leaves");
                assert_eq!(!same_counts(&super::Ngrams::of(input, &spans)), folds, "copies that share bytes leave other counts");
                assert_eq!(rest.places.is_some(), searched > 0, "the runs are found at once past {} searches", super::SEARCHED_ALONE);
            }
            // A span shorter than the bytes a run is found by is searched for.
            spans.push((3, 9));
            for (run, places) in super::places_of(input, &spans) {
                assert_eq!(places, crate::byte_simd::find_all(input, run), "{:?}", String::from_utf8_lossy(run));
            }
        }
        assert!(answers.iter().all(|&count| count > 0), "both answers are given: {answers:?}");
    }

    /// Times the two ways the copies of a text's base64 runs are found over
    /// the file `TREX_DETECT_FIXTURE` names: a search for each of the first
    /// 1, 2, 4 and so on of its distinct base64 tokens, and one pass for
    /// every one. Each prints its microseconds, the pass first in an even round
    /// and last in an odd one, the round `TREX_ROUND` names.
    #[test]
    #[ignore = "a timing round over the file TREX_DETECT_FIXTURE names, by TREX_ROUND"]
    fn where_finding_the_copies_of_a_texts_base64_runs_spends_its_time() {
        let path = std::env::var("TREX_DETECT_FIXTURE").expect("TREX_DETECT_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let input = std::fs::read(&path).expect("the file reads");
        let spans: Vec<(usize, usize)> = crate::lexer::lex(&input).iter().filter(|t| t.kind == crate::token::TokenKind::Base64).map(|t| (t.start(), t.end())).collect();
        let mut runs: Vec<&[u8]> = Vec::new();
        for &(start, end) in &spans {
            if !runs.contains(&&input[start..end]) {
                runs.push(&input[start..end]);
            }
        }
        let name = std::path::Path::new(&path).file_name().and_then(|n| n.to_str()).expect("a file name");
        let pass = || {
            let began = std::time::Instant::now();
            let places = std::hint::black_box(super::places_of(&input, &spans));
            println!("{name} round {round}: {} bytes, {} runs, {} distinct, one pass {:.1} us", input.len(), spans.len(), places.len(), began.elapsed().as_secs_f64() * 1e6);
        };
        if round.is_multiple_of(2) {
            pass();
        }
        let mut searched = 1;
        while searched <= runs.len() && searched <= 1 << 10 {
            let began = std::time::Instant::now();
            for run in &runs[..searched] {
                std::hint::black_box(crate::byte_simd::find_all(&input, run));
            }
            println!("{name} round {round}: {searched} searches {:.1} us", began.elapsed().as_secs_f64() * 1e6);
            searched *= 2;
        }
        if !round.is_multiple_of(2) {
            pass();
        }
    }

    #[test]
    fn a_payload_that_comes_again_is_read_as_one_that_comes_once() {
        let payloads = [
            // A line of text, and a key read against the rest of the input.
            "VGhlIHF1aWNrIGJyb3duIGZveCBqdW1wcyBvdmVyIHRoZSBsYXp5IGRvZywgYW5kIHNvIG9u",
            "vMiXXJR4xLMfw/asvpwKmeuRPw9dozgMBM3uJVLOthA=",
        ];
        let name = "GeneratedMethodAccessor8";
        let regions = |times: usize| {
            let mut input = include_str!("lens.rs").to_string();
            for time in 0..times {
                input.push_str(&format!("let a{time} = \"{}\"; let b{time} = \"{}\"; {name}.call();\n", payloads[0], payloads[1]));
            }
            let found = detect(input.as_bytes());
            let of = |run: &str| -> Vec<String> {
                found.regions.iter().filter(|r| &input[r.start..r.end] == run).map(|r| format!("{:?}", r.types)).collect()
            };
            (payloads.map(of), of(name))
        };
        let (once, no_region) = regions(1);
        assert!(no_region.is_empty(), "a name is not a payload: {no_region:?}");
        for (again, alone) in regions(3).0.iter().zip(&once) {
            assert_eq!(alone.len(), 1, "the payload is a region: {alone:?}");
            assert_eq!(again, &vec![alone[0].clone(); 3]);
        }
    }

    #[test]
    fn no_name_in_trexs_own_source_reads_as_a_random_payload() {
        // TREX's source contains base64-shaped paths, names, lists of words,
        // hex and the base64 alphabet itself, and none reads as a random
        // payload. The keys in the test above are in this file, and
        // observation.rs has one string written to look like a key.
        let keys = ["f8KZ3pQ9wX7mB2nL5vR1tY6uA4cE0dG8hJ3kP9sW7xZ2"];
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut read = 0;
        for entry in std::fs::read_dir(&dir).expect("src") {
            let path = entry.expect("an entry").path();
            if path.extension().is_none_or(|e| e != "rs") || path.ends_with("detect.rs") {
                continue;
            }
            let input = std::fs::read(&path).expect("a source file");
            read += 1;
            let found = detect(&input);
            for region in flatten(&found.regions) {
                let payload = region.types.iter().find(|t| t.name == "base64");
                let random = payload.and_then(|t| t.inner.as_deref()).is_some_and(|d| d.types[0].name == "data");
                let text = String::from_utf8_lossy(&input[region.start..region.end]);
                assert!(!random || keys.contains(&text.as_ref()), "{}: {text:?}", path.display());
            }
        }
        assert!(read > 50, "{read} source files read");
    }

    /// The corpus's directory: `TREX_CORPUS`, or target/corpus under the
    /// crate, where tools/fetch_corpus.py puts it.
    fn corpus_dir() -> std::path::PathBuf {
        match std::env::var_os("TREX_CORPUS") {
            Some(dir) => std::path::PathBuf::from(dir),
            None => std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"),
        }
    }

    /// The directory of the corpus source `source`, as tools/corpus.tsv names
    /// it in its `#dir` lines.
    fn corpus_source_dir(source: &str) -> std::path::PathBuf {
        let dir = include_str!("../tools/corpus.tsv")
            .lines()
            .filter_map(|line| line.strip_prefix("#dir\t"))
            .find_map(|rest| rest.split_once('\t').filter(|(name, _)| *name == source).map(|(_, dir)| dir))
            .expect("the manifest names the source's directory");
        corpus_dir().join(dir)
    }

    /// The wav lens reads every WAV of the corpus that holds a data chunk:
    /// file-type's fixture.wav to its 27012 stereo 16-bit samples, small's
    /// wav.wav to its empty data chunk, and each skeleton WAV either to its
    /// data chunk's bytes or to a refusal naming what its header lacks.
    #[test]
    fn the_wav_lens_reads_the_corpus_wavs() {
        let root = corpus_dir();
        assert!(
            root.is_dir(),
            "{} is absent: run `python tools/fetch_corpus.py` to fetch the corpus, or name its directory in TREX_CORPUS",
            root.display()
        );
        let wav = crate::lens::parse("wav").expect("parses");
        let fixture = std::fs::read(corpus_source_dir("file-type").join("fixture").join("fixture.wav")).expect("fixture.wav");
        let pcm = crate::lens::read(&fixture, &wav).expect("fixture.wav reads");
        assert_eq!(pcm.bytes.len(), 27012 * 2 * 2);
        let shown: Vec<String> = pcm.fields.iter().map(Field::shown).collect();
        for field in ["encoding=pcm", "sample_rate=22050", "channels=2", "bits_per_sample=16", "samples=27012"] {
            assert!(shown.iter().any(|f| f == field), "{field} among {shown:?}");
        }
        let (s, e) = pcm.source_span(0, pcm.bytes.len());
        assert_eq!(&fixture[s..e], &pcm.bytes[..], "each sample byte maps to its own byte of the file");
        let small = std::fs::read(corpus_source_dir("small").join("wav.wav")).expect("wav.wav");
        assert!(crate::lens::read(&small, &wav).expect("wav.wav reads").bytes.is_empty());
        let skeletons = corpus_source_dir("skeleton").join("skeleton-suite-pronom-export-2017-09-20-sig-file-v92").join("fmt");
        let mut seen = 0;
        for entry in std::fs::read_dir(&skeletons).expect("the skeleton fmt directory") {
            let path = entry.expect("a directory entry").path();
            if path.extension().is_none_or(|ext| ext != "wav") {
                continue;
            }
            seen += 1;
            let bytes = std::fs::read(&path).expect("a skeleton WAV");
            match crate::lens::read(&bytes, &wav) {
                Ok(read) => assert!(read.bytes.len() <= bytes.len(), "{}", path.display()),
                Err(crate::spill::ReadError::Invalid(why)) => assert!(
                    why.contains("no data chunk") || why.contains("no fmt chunk") || why.contains("no RIFF form"),
                    "{}: {why}",
                    path.display()
                ),
                Err(refused @ crate::spill::ReadError::Refused { .. }) => panic!("{}: {refused}", path.display()),
            }
        }
        assert!(seen > 0, "no skeleton WAV under {}", skeletons.display());
    }

    /// The bmp lens reads the corpus's BMPs to their pixels: file-type's
    /// fixture.bmp, 200 by 133 at 24 bits, and small's bmp.bmp, one pixel,
    /// each pixel mapped to the bytes that stored it.
    #[test]
    fn the_bmp_lens_reads_the_corpus_bmps() {
        let root = corpus_dir();
        assert!(
            root.is_dir(),
            "{} is absent: run `python tools/fetch_corpus.py` to fetch the corpus, or name its directory in TREX_CORPUS",
            root.display()
        );
        let bmp = crate::lens::parse("bmp").expect("parses");
        let fixture = std::fs::read(corpus_source_dir("file-type").join("fixture").join("fixture.bmp")).expect("fixture.bmp");
        let pixels = crate::lens::read(&fixture, &bmp).expect("fixture.bmp reads");
        assert_eq!(pixels.bytes.len(), 200 * 133 * 3);
        let shown: Vec<String> = pixels.fields.iter().map(Field::shown).collect();
        assert_eq!(shown, ["width=200", "height=133", "channels=3", "bits_per_channel=8"]);
        // The top row's first pixel is stored last among the rows, blue first.
        let (s, e) = pixels.source_span(0, 3);
        assert_eq!(e - s, 3);
        assert_eq!(&fixture[s..e], &[pixels.bytes[2], pixels.bytes[1], pixels.bytes[0]]);
        assert!(s > fixture.len() - 200 * 3 - 4, "the top row is the last stored: {s} of {}", fixture.len());
        let small = std::fs::read(corpus_source_dir("small").join("bmp.bmp")).expect("bmp.bmp");
        assert_eq!(crate::lens::read(&small, &bmp).expect("bmp.bmp reads").bytes.len(), 3);
    }

    /// The corpus's executables open into their sections: each Mach-O
    /// fixture a __TEXT/__text, the universal one under the name of each
    /// architecture, file-type's fixture.exe the two sections of a UPX-packed
    /// file, small's elf.o, a 76-byte executable with no section table, the
    /// one segment that is the whole file, and file-type's fixture.elf, a
    /// header whose two segments reach past its 142 bytes, an error for each.
    #[test]
    fn the_corpus_executables_open_into_their_sections() {
        let root = corpus_dir();
        assert!(
            root.is_dir(),
            "{} is absent: run `python tools/fetch_corpus.py` to fetch the corpus, or name its directory in TREX_CORPUS",
            root.display()
        );
        let opened = |bytes: &[u8]| crate::archive::open(bytes).expect("an executable opens").expect("its headers read");
        let names = |bytes: &[u8]| -> Vec<String> {
            let found = opened(bytes);
            assert!(found.errors.is_empty(), "{:?}", found.errors);
            found.members.iter().map(|m| m.path.clone()).collect()
        };
        let fixtures = corpus_source_dir("file-type").join("fixture");
        let macho = names(&std::fs::read(fixtures.join("fixture-x86_64.macho")).expect("fixture-x86_64.macho"));
        assert!(macho.iter().any(|n| n == "__TEXT/__text"), "{macho:?}");
        // The ELF fixture is a header alone, 142 bytes, so each loaded segment
        // is reported as cut short and none is a member.
        let cut = opened(&std::fs::read(fixtures.join("fixture.elf")).expect("fixture.elf"));
        assert!(cut.members.is_empty() && cut.errors.iter().all(|e| e.contains("past the input's 142 bytes")), "{cut:?}");
        // The Windows fixture is packed by UPX, whose sections are UPX1 and UPX2.
        let packed = names(&std::fs::read(fixtures.join("fixture.exe")).expect("fixture.exe"));
        assert_eq!(packed, ["UPX1", "UPX2"]);
        let fat = names(&std::fs::read(fixtures.join("fixture-fat-binary.macho")).expect("the universal binary"));
        assert!(fat.iter().any(|n| n.ends_with("/__TEXT/__text") && n.contains('/')), "{fat:?}");
        // small's elf.o is a 76-byte executable with no section table, whose
        // one loaded segment is the whole file.
        let tiny = std::fs::read(corpus_source_dir("small").join("elf.o")).expect("elf.o");
        let segments = opened(&tiny);
        assert!(segments.errors.is_empty(), "{:?}", segments.errors);
        assert_eq!(segments.members.len(), 1, "{:?}", segments.members.iter().map(|m| &m.path).collect::<Vec<_>>());
        assert!(segments.members[0].path == "segment-0" && segments.members[0].bytes == tiny, "{}", segments.members[0].path);
    }

    /// Every MP3, Matroska, WebM, AVI, FLV and transport stream in the corpus
    /// detects with the fields ffmpeg's demuxers read, as
    /// tools/container_oracle.py dumps them: the duration, the stream count,
    /// the codecs, the picture size, the frame rate, the sample rate and the
    /// channels, each compared where both sides give it. A file ffmpeg
    /// refuses, a lone frame or a damaged header, is compared on nothing.
    #[test]
    fn every_corpus_container_detects_with_the_fields_ffmpeg_reads() {
        const FORMATS_DUMPED: [&str; 9] = ["mp3", "mp2", "mkv", "webm", "avi", "flv", "mpegts", "mp4", "ogg"];
        // Whether two numbers written as text are within a hundredth; text
        // that is not a number agrees with nothing.
        let close = |ours: &str, theirs: &str| -> bool {
            match ours.parse::<f64>() {
                Ok(a) => match theirs.parse::<f64>() {
                    Ok(b) => (a - b).abs() <= 0.011,
                    Err(_not_a_number) => false,
                },
                Err(_not_a_number) => false,
            }
        };
        let mut checked = 0;
        let mut problems = Vec::new();
        for source in ["file-type", "small"] {
            for dump in crate::oracle::dumps_of(source, |format| FORMATS_DUMPED.contains(&format)) {
                let name = format!("{source}/{}", dump.name);
                let data = dump.data();
                checked += 1;
                let found = detect(&data);
                if dump.error.is_some() {
                    continue;
                }
                let Some(own) = found.types.iter().find(|t| t.name == dump.format) else {
                    problems.push(format!("{name}: no {} type where ffmpeg reads one: {}", dump.format, found.types.iter().map(|t| t.name).collect::<Vec<_>>().join(", ")));
                    continue;
                };
                // A duration or a frame rate is read from different headers
                // on the two sides, so they agree within a hundredth; an MP3's
                // duration is an estimate on both sides and is not compared.
                for field in &own.fields {
                    let Some(theirs) = dump.field(field.name) else { continue };
                    let ours = field.shown().split_once('=').map_or(String::new(), |(_, v)| v.to_string());
                    let estimated = field.name == "duration" && (dump.format == "mp3" || dump.format == "mp2");
                    let agree = if estimated {
                        true
                    } else if matches!(field.name, "duration" | "frame_rate") {
                        close(&ours, theirs)
                    } else {
                        ours == theirs
                    };
                    if !agree {
                        problems.push(format!("{name}: {}={ours} where ffmpeg gives {theirs}", field.name));
                    }
                }
            }
        }
        assert!(problems.is_empty(), "{} of {checked} files:\n{}", problems.len(), problems.join("\n"));
        assert!(checked >= 20, "{checked} files checked");
    }

    /// Every file of the real-file corpus reads as its source says, per
    /// tools/corpus.tsv: its type and category, the fields the manifest
    /// names, and, for a file of no format TREX knows, no format TREX knows.
    #[test]
    fn every_corpus_file_detects_as_its_source_says() {
        let root = corpus_dir();
        assert!(
            root.is_dir(),
            "{} is absent: run `python tools/fetch_corpus.py` to fetch the corpus, or name its directory in TREX_CORPUS",
            root.display()
        );
        // The formats TREX knows: its signatures' and the structures its
        // readers take whole.
        let formats: Vec<&str> = super::FORMATS.iter().map(|f| f.name).chain(["svg", "json", "jsonl", "xml", "yaml", "csv", "tsv"]).collect();
        let mut dirs: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
        let (mut rows, mut failures) = (0usize, Vec::new());
        for line in include_str!("../tools/corpus.tsv").lines() {
            if let Some(rest) = line.strip_prefix("#dir\t") {
                let mut parts = rest.split('\t');
                if let (Some(source), Some(dir)) = (parts.next(), parts.next()) {
                    dirs.insert(source, dir);
                }
                continue;
            }
            if line.starts_with('#') || line.is_empty() {
                continue;
            }
            let [source, path, kind, category, fields] = line.split('\t').collect::<Vec<_>>()[..] else {
                panic!("{line:?}: a manifest row has five columns");
            };
            let file = root.join(dirs[source]).join(path);
            let bytes = match std::fs::read(&file) {
                Ok(bytes) => bytes,
                Err(e) => panic!("{}: {e}; run `python tools/fetch_corpus.py`", file.display()),
            };
            let found = detect(&bytes);
            let first = &found.types[0];
            let shown: Vec<String> = first.fields.iter().map(Field::shown).collect();
            let mut problems = Vec::new();
            if kind == "-" {
                if formats.contains(&first.name) {
                    problems.push(format!("reads as {}/{}, a format TREX knows", first.name, first.category.label()));
                } else if category == "data" && first.name != "data" {
                    problems.push(format!("reads as {}/{}, not data", first.name, first.category.label()));
                } else if category == "text" && first.category != super::Category::Text {
                    problems.push(format!("reads as {}/{}, not text", first.name, first.category.label()));
                }
            } else {
                if first.name != kind {
                    problems.push(format!("reads as {}/{}, not {kind}/{category}", first.name, first.category.label()));
                } else if category != "*" && first.category.label() != category {
                    problems.push(format!("category {}, not {category}", first.category.label()));
                }
                for want in fields.split(' ').filter(|w| !w.is_empty()) {
                    if !shown.iter().any(|s| s == want) {
                        problems.push(format!("no field {want} among {}", shown.join(" ")));
                    }
                }
            }
            if !problems.is_empty() {
                failures.push(format!("{source}/{path}: {}", problems.join("; ")));
            }
            rows += 1;
        }
        assert!(rows > 1900, "{rows} manifest rows read");
        assert!(
            failures.is_empty(),
            "{} of {rows} corpus files read otherwise than their sources say:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    #[test]
    fn the_structure_names_text_and_data_with_their_readings() {
        let text = detect(b"the quick brown fox jumps over the lazy dog");
        assert_eq!(text.types.len(), 1);
        assert_eq!(text.types[0].name, "text");
        assert_eq!(text.types[0].strength, Strength::Structure);
        assert!(text.types[0].evidence.is_empty());
        let shown: Vec<String> = text.types[0].fields.iter().map(Field::shown).collect();
        assert_eq!(shown[..3], ["encoding=utf-8", "lines=1", "line_ending=none"]);
        assert!(shown[3].starts_with("texture="), "{shown:?}");
        assert!(shown[4].starts_with("entropy="), "{shown:?}");
        assert_eq!(names(b"\x00\x00\x01\x02"), ["data"]);
        assert_eq!(names(b""), ["empty"]);
    }

    #[test]
    fn the_report_lines_and_json_carry_every_type_and_region() {
        let found = detect(b"TTEuNSAtLjU=");
        let lines = found.lines();
        assert_eq!(
            lines[0],
            "[0..12] encoded/base64 (read) decoded_bytes=8: 12 characters of the base64 alphabet, a whole decode to 8 bytes, its decoded bytes read as text; lens base64"
        );
        assert!(lines[1].starts_with("    [0..8] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture="), "{lines:?}");
        assert!(lines[2].starts_with("[0..12] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture="), "{lines:?}");
        let json = found.json();
        assert!(
            json.starts_with("{\"len\":12,\"types\":[{\"name\":\"base64\",\"what\":\"a base64 payload\",\"category\":\"encoded\",\"strength\":\"read\",\"fields\":{\"decoded_bytes\":8},\"evidence\":["),
            "{json}"
        );
        assert!(json.ends_with("\"regions\":[]}"), "{json}");
    }

    /// The regions in binary data, found by a search for each format's
    /// signature alone.
    fn regions_one_signature_at_a_time(input: &[u8]) -> Vec<DetectedRegion> {
        let mut out: Vec<DetectedRegion> = Vec::new();
        for f in super::FORMATS {
            let mut covered = 0;
            for found in crate::byte_simd::find_all(input, f.magic) {
                let Some(start) = found.checked_sub(f.at).filter(|&start| start > 0 && start >= covered) else { continue };
                if let Some(region) = super::region_at(f, input, start) {
                    covered = region.end;
                    out.push(region);
                }
            }
        }
        out.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
        out
    }

    /// Searching every signature in one pass, the MPEG audio streams by the
    /// pairs a frame header opens with, finds the regions each signature's
    /// own search finds: over seeded random bytes, whose 0xFF bytes are
    /// followed by every second byte, holding a run of MPEG-1 layer III frames
    /// and other formats' signatures.
    #[test]
    fn one_pass_over_every_signature_finds_what_each_ones_search_finds() {
        let mut x = 0x2545_F491_4F6C_DD1Du64;
        let mut input: Vec<u8> = (0..1 << 20)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 32) as u8
            })
            .collect();
        // Twelve frames of 128 kbit/s at 44.1 kHz, 417 bytes each.
        let mut frames = Vec::new();
        for _ in 0..12 {
            frames.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x64]);
            frames.extend(std::iter::repeat_n(0x55u8, 413));
        }
        input[300_000..300_000 + frames.len()].copy_from_slice(&frames);
        input[700_000..700_004].copy_from_slice(b"GIF8");
        input[800_000..800_008].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        let ff = input.iter().filter(|&&b| b == 0xFF).count();
        assert!(ff > 3000, "the input holds {ff} 0xFF bytes, every second byte among them");
        let found = super::binary_regions(&input, &[]);
        assert_eq!(found, regions_one_signature_at_a_time(&input));
        let shown: Vec<(&str, usize, usize)> = found.iter().map(|r| (r.types[0].name, r.start, r.end)).collect();
        assert_eq!(shown, [("mp3", 300_000, 300_000 + frames.len())], "the frames alone, from the first to the last");
        assert_eq!(found[0].types[0].evidence, ["signature at 0", "frame header at 0", "12 frames in a row"]);
    }

    /// A program that reads a format has its signature as a constant, often
    /// with the first fields of its header, and other bytes after them. That
    /// is no region of the format, whatever the bytes are.
    #[test]
    fn a_signature_with_other_bytes_after_it_is_no_region() {
        let code: Vec<u8> = b"\x48\x8B\x05\x11\x22\x33\x44\xE8\x10\x00\x00\x00\x74\x0A\xFF\xFF\x90\x48\x83\xC4\x28\xC3\xCC\xCC".repeat(40);
        let words = b"an image, a movie or a sound that this program can read and write; ".repeat(16);
        let constants: [(&str, &[u8]); 30] = [
            ("mp1", b"\xFF\xFF\x90\xC0"),
            ("mp2", b"\xFF\xFD\x90\x44"),
            ("mp3", b"\xFF\xFB\x90\x64"),
            ("mp3", b"ID3\x03\x00\x00\x00\x00\x00\x0A"),
            ("ac3", b"\x0B\x77\x12\x34\x14\x40\x43\x80"),
            ("mpegts", b"\x47\x40\x00\x10"),
            ("ogg", b"OggS\0\x02"),
            ("gzip", b"\x1F\x8B\x08\0\0\0\0\0\0\x03"),
            ("xz", b"\xFD7zXZ\0\0\x04"),
            ("lzip", b"LZIP\x01"),
            ("compress", b"\x1F\x9D"),
            ("zstd", b"\x28\xB5\x2F\xFD"),
            ("gif", b"GIF89a"),
            ("tiff", b"II*\0\x08\0\0\0"),
            ("tiff", b"MM\0*\0\0\0\x08"),
            ("flac", b"fLaC\0"),
            ("mp4", b"\0\0\0\x18ftypisom\0\0\x02\0isommp42"),
            ("heif", b"\0\0\0\x18ftypheic\0\0\0\0mif1heic"),
            ("avif", b"\0\0\0\x18ftypavif\0\0\0\0mif1avif"),
            ("mp4", b"\0\0\0\x40moov"),
            ("ttf", b"\0\x01\0\0\0\x01\0\x10\0\0\0\0"),
            ("icc", b"\0\0\x02\x00lcms\x02\x10\0\0mntrRGB XYZ \x07\xCE\0\x02\0\x09\0\x06\0\x31\0\0acsp"),
            ("bpg", b"BPG\xFB"),
            ("rar", b"Rar!\x1A\x07\0"),
            ("rar", b"Rar!\x1A\x07\x01\0"),
            ("sqlite", b"SQLite format 3\0\x10\0"),
            ("wasm", b"\0asm\x01\0\0\0"),
            ("macho", b"\xCF\xFA\xED\xFE\0\0\0\0\0\0\0\0\x02\0\0\0"),
            ("pdf", b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n"),
            ("elf", b"\x7FELF"),
        ];
        for (name, constant) in constants {
            for after in [&code[..], &words, &[0; 900]] {
                let input = [&code[..], constant, after, &code].concat();
                let found = super::binary_regions(&input, &[]);
                assert!(found.is_empty(), "{name}: {found:?}");
            }
        }
    }

    /// Every file of the corpus of file types whose format is found by a
    /// signature is a region where it is inside other bytes, from its first
    /// byte to its last one where the format says how long it is. The files
    /// with too little after their header are named here.
    #[test]
    fn a_file_inside_other_bytes_is_a_region() {
        /// Ten movies cut inside or after their first box, a sound cut inside
        /// its first frame, a sound of one frame, a picture cut before its
        /// first directory, a page whose CRC-32 is wrong, and a stream that
        /// makes 304 bytes and has no mark at its end.
        const TOO_LITTLE: [&str; 15] = [
            "fixture-dash.mp4",
            "fixture-isomv2.mp4",
            "fixture-mp2l3.mp3",
            "fixture-mp4v2.mp4",
            "fixture-unknown-ogg.ogx",
            "fixture.3g2",
            "fixture.ac3",
            "fixture.f4a",
            "fixture.f4b",
            "fixture.f4p",
            "fixture.f4v",
            "fixture.m4b",
            "fixture.m4p",
            "fixture.nef",
            "fixture.tar.Z",
        ];
        let around = b"\x48\x8B\x05\x11\x22\x33\x44\xE8\x10\x00\x00\x00\x74\x0A\xC3\xCC".repeat(30);
        let folder = corpus_source_dir("file-type").join("fixture");
        let (mut searched, mut lost, mut elsewhere, mut names) = (0, Vec::new(), Vec::new(), std::collections::BTreeSet::new());
        for entry in std::fs::read_dir(&folder).expect("the corpus's folder") {
            let entry = entry.expect("an entry");
            let name = entry.file_name().into_string().expect("a name in ASCII");
            let bytes = std::fs::read(entry.path()).expect("a file of the corpus");
            if bytes.len() > 2_000_000 {
                continue;
            }
            let whole = detect(&bytes);
            let Some(first) = whole.types.iter().find(|t| t.strength == Strength::Confirmed && super::FORMATS.iter().any(|f| f.name == t.name)) else { continue };
            searched += 1;
            names.insert(first.name);
            let input = [&around[..], &bytes, &around].concat();
            let found = super::binary_regions(&input, &[]);
            let Some(region) = found.iter().find(|r| r.start == around.len() && r.types[0].name == first.name) else {
                lost.push(name);
                continue;
            };
            let end = around.len() + bytes.len();
            if region.end != end && region.end != input.len() {
                elsewhere.push(format!("{name} ({}) ends {} bytes after its last one", first.name, region.end as i64 - end as i64));
            }
        }
        lost.sort();
        println!("{searched} files of {} formats: {names:?}", names.len());
        println!("{} regions end at another offset:\n{}", elsewhere.len(), elsewhere.join("\n"));
        assert!(searched > 100, "{searched} files");
        assert_eq!(lost, TOO_LITTLE);
    }

    /// Each MPEG audio format whose signature is the sync's first byte
    /// searches the six pairs a frame header of its own layer opens with: 0xFF
    /// and a second byte holding the sync's last three bits, a version other
    /// than the reserved 01, and the layer's two bits, 01 for layer III, 10
    /// for II and 11 for I, as ISO/IEC 11172-3 and 13818-3 lay a header out;
    /// with either protection bit.
    #[test]
    fn each_mpeg_audio_format_searches_the_sync_pairs_of_its_own_layer() {
        let mut searched = 0;
        for f in super::FORMATS.iter().filter(|f| f.magic == b"\xFF") {
            let bits = match f.name {
                "mp3" => 0b01,
                "mp2" => 0b10,
                "mp1" => 0b11,
                other => panic!("{other} opens with the sync's first byte and is not an MPEG audio layer"),
            };
            let want: Vec<Vec<u8>> = (0xE0..=0xFFu8).filter(|s| (s >> 3) & 3 != 0b01 && (s >> 1) & 3 == bits).map(|s| vec![0xFF, s]).collect();
            assert_eq!(want.len(), 6, "{}", f.name);
            assert_eq!(super::signature_keys(f), want, "{}", f.name);
            searched += 1;
        }
        assert_eq!(searched, 3, "mp3, mp2 and mp1 each open with the sync's first byte");
        let id3 = super::FORMATS.iter().find(|f| f.name == "mp3" && f.magic == b"ID3").expect("an mp3 opening with its tag");
        assert_eq!(super::signature_keys(id3), vec![b"ID3".to_vec()], "a tagged stream is searched by its tag");
    }
}

#[cfg(test)]
mod kept_detections {
    use super::{Detection, KEEP_FROM, KEPT, KEPT_DETECTIONS, detection_made, detection_of, keeping_detections, keeps_detections};

    /// How many detections are kept on this thread now.
    fn kept() -> usize {
        KEPT.with(|kept| kept.borrow().as_ref().map_or(0, std::collections::VecDeque::len))
    }

    /// Text just longer than [`KEEP_FROM`], each line naming its number and
    /// `seed`, so two seeds make two different texts.
    fn text(seed: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let mut line = 0;
        while out.len() <= KEEP_FROM {
            out.extend_from_slice(format!("line {line} of text {seed}, the quick brown fox\n").as_bytes());
            line += 1;
        }
        out
    }

    /// While detections are kept, the same bytes under the same settings are
    /// detected once, and the detection kept is the one made; other settings
    /// are another detection, and outside a run nothing is kept.
    #[test]
    fn bytes_that_come_again_while_detections_are_kept_are_detected_once() {
        let bytes = text(1);
        let fresh = detection_made(&bytes, true, &[], true);
        assert!(!keeps_detections(), "nothing is kept outside a run");
        let (first, second, held) = keeping_detections(|| {
            let first = detection_of(&bytes, true, &[], true);
            let second = detection_of(&bytes, true, &[], true);
            (first, second, kept())
        });
        assert_eq!(first, fresh, "the detection kept is the one made");
        assert_eq!(second, fresh, "the second ask is answered by it");
        assert_eq!(held, 1, "the bytes read twice are kept once");
        assert!(!keeps_detections(), "the run let them go when it ended");
        keeping_detections(|| {
            let with_regions: Detection = detection_of(&bytes, true, &[], true);
            let without: Detection = detection_of(&bytes, false, &[], true);
            assert_eq!(with_regions, fresh);
            assert_eq!(without, detection_made(&bytes, false, &[], true));
            assert_eq!(kept(), 2, "a detection under other settings is kept separately");
        });
    }

    /// A short input is never kept; a run inside another reads and keeps what
    /// the outer run keeps, and only the outermost lets them go; past the
    /// bound the oldest goes first.
    #[test]
    fn kept_detections_are_bounded_shared_by_inner_runs_and_let_go_by_the_outermost() {
        keeping_detections(|| {
            drop(detection_of(b"a short text", true, &[], true));
            assert_eq!(kept(), 0, "a short input is not kept");
            drop(detection_of(&text(0), true, &[], true));
            keeping_detections(|| assert_eq!(kept(), 1, "an inner run reads the outer run's detections"));
            assert_eq!(kept(), 1, "the inner run let nothing go");
            for seed in 1..=KEPT_DETECTIONS {
                drop(detection_of(&text(seed), true, &[], true));
            }
            assert_eq!(kept(), KEPT_DETECTIONS, "no more are kept than the bound");
        });
        assert_eq!(kept(), 0);
        assert!(!keeps_detections());
    }
}

#[cfg(test)]
mod reader_costs {
    use super::{
        FORMATS, base64, declared_type, detect, detect_types, encoded, event_stream, gltf_type, header_code, is_text, json, json_lines, mesh_member, opening, record_stream,
        refutes, svg, table, xml_type, yaml_type,
    };

    /// What each reader detection runs over text costs on the files
    /// `TREX_DETECT_FIXTURE` names, `;` apart: each reader's best of three
    /// timings in milliseconds, then detection's types alone and the whole
    /// detection.
    ///
    /// Ignored: it reads files and prints, and asserts nothing.
    #[test]
    #[ignore = "a timing over files named by TREX_DETECT_FIXTURE"]
    fn where_detection_spends_its_time() {
        let paths = std::env::var("TREX_DETECT_FIXTURE").expect("TREX_DETECT_FIXTURE names the files to time");
        for path in paths.split(';').filter(|p| !p.is_empty()) {
            let input = std::fs::read(path).expect("the file reads");
            println!("{path}\t{} bytes", input.len());
            let time = |label: &str, f: &mut dyn FnMut()| {
                let mut best = f64::MAX;
                for _ in 0..3 {
                    let clock = std::time::Instant::now();
                    f();
                    best = best.min(clock.elapsed().as_secs_f64() * 1e3);
                }
                println!("  {label:<24}{best:>10.3} ms");
            };
            time("is_text", &mut || {
                std::hint::black_box(is_text(&input));
            });
            time("encoded", &mut || {
                std::hint::black_box(encoded(&input));
            });
            time("declared_type", &mut || {
                std::hint::black_box(declared_type(&input));
            });
            time("openings", &mut || {
                std::hint::black_box(FORMATS.iter().filter_map(|f| opening(f, &input, true, false)).count());
            });
            time("svg", &mut || {
                std::hint::black_box(svg(&input));
            });
            time("gltf_type", &mut || {
                std::hint::black_box(gltf_type(&input));
            });
            time("json", &mut || {
                std::hint::black_box(json(&input));
            });
            time("json_lines", &mut || {
                std::hint::black_box(json_lines(&input).is_ok());
            });
            time("xml_type", &mut || {
                std::hint::black_box(xml_type(&input, true).is_ok());
            });
            time("yaml_type", &mut || {
                std::hint::black_box(yaml_type(&input).is_ok());
            });
            time("table", &mut || {
                std::hint::black_box(table(&input).is_ok());
            });
            time("base64", &mut || {
                std::hint::black_box(base64(&input, false));
            });
            time("refutes", &mut || {
                std::hint::black_box(FORMATS.iter().filter(|f| refutes(f, &input, true)).count());
            });
            time("pronom::types", &mut || {
                std::hint::black_box(crate::pronom::types(&input));
            });
            time("measured::text", &mut || {
                std::hint::black_box(crate::measured::text(&input).is_ok());
            });
            time("header_code", &mut || {
                std::hint::black_box(header_code(&input, &[], &[]));
            });
            time("record_stream", &mut || {
                std::hint::black_box(record_stream(&input, &[]).is_ok());
            });
            time("event_stream", &mut || {
                std::hint::black_box(event_stream(&input, &[]));
            });
            time("mesh_member", &mut || {
                std::hint::black_box(mesh_member(&input, &[]));
            });
            time("spectral field", &mut || {
                std::hint::black_box(crate::spectral::analyze_refusing(&input).is_ok());
            });
            time("detect_types", &mut || {
                std::hint::black_box(detect_types(&input));
            });
            time("detect", &mut || {
                std::hint::black_box(detect(&input));
            });
        }
    }
}

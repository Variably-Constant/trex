//! The samples cut: PCM bytes as sample tokens, frames and runs.
//!
//! A sample token is one sample's bytes under a [`SampleForm`], which says
//! how they read: the width, the sign, the byte order and whether the bytes
//! are a float. The form rides in the token's kind, so any reader decodes a
//! sample from the token and its bytes alone. A frame is one sample a
//! channel at one instant; `@frame` anchors its first sample. The
//! [`SampleLayout`] of a reading carries the channel count and the sample
//! rate, which place a token in time.
//!
//! The runs over the samples are supertokens with the audio roles:
//!
//! | Role | Every frame of the run | At least |
//! |---|---|---|
//! | `silence` | every sample within [`SILENCE_FLOOR_DB`] of zero | [`SILENCE_MIN_SECONDS`] |
//! | `clip` | every sample at the form's extreme | [`CLIP_MIN_FRAMES`] frames |
//! | `steady` | the same bytes as the run's first frame | [`STEADY_MIN_FRAMES`] frames |
//! | `moving` | the rest | one frame |
//!
//! A frame that opens a clip run opens it before a silence run, and a
//! silence run before a steady run. Over the runs the cut adds the `waves`
//! layer: one unit a cycle of the frame mean ([`waves`]), each with its
//! [`WaveFold`].

use std::num::NonZeroU32;

use crate::detect::{Field, FieldValue};
use crate::lens::{CutInput, Cutting, Layout};
use crate::spill::{Placement, ReadError, Store, Writer};
use crate::supertoken::{Folds, Layer, Role, SuperToken, UnitsWriter};
use crate::token::{Token, TokenKind};

/// The level under which a sample is silent, in decibels against full
/// scale: one thousandth of full scale, the noise level ffmpeg's
/// silencedetect filter takes unless told another.
pub const SILENCE_FLOOR_DB: f64 = -60.0;

/// The shortest silence, in seconds: half the period of 20 Hz, the lowest
/// audible frequency, so no zero crossing of an audible tone is a silence
/// whatever its amplitude.
pub const SILENCE_MIN_SECONDS: f64 = 0.025;

/// The shortest silence in frames where the reading has no sample rate:
/// [`SILENCE_MIN_SECONDS`] at 44.1 kHz.
pub const SILENCE_MIN_FRAMES_WITHOUT_RATE: u64 = 1103;

/// The fewest frames a clip run has, so one sample at the extreme is a
/// peak and not a clip.
pub const CLIP_MIN_FRAMES: u64 = 2;

/// The fewest frames a steady run has.
pub const STEADY_MIN_FRAMES: u64 = 2;

/// The most channels a layout reads, which is what a WAV header can write.
const MAX_CHANNELS: u64 = 65535;

/// How one sample's bytes read: the width, the sign, the byte order and
/// whether they are a float. Six bits, so it rides in a token's kind.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SampleForm(u8);

const WIDTH_MASK: u8 = 0b111;
const SIGNED_BIT: u8 = 1 << 3;
const BIG_BIT: u8 = 1 << 4;
const FLOAT_BIT: u8 = 1 << 5;

impl SampleForm {
    /// Sixteen-bit signed little-endian samples, the form a CD and most WAV
    /// files use.
    pub const S16LE: SampleForm = SampleForm(1 | SIGNED_BIT);

    /// Every form the cut makes: eight-bit samples of either sign, sixteen-,
    /// twenty-four- and thirty-two-bit integers of either sign and either
    /// byte order, and floats of thirty-two and sixty-four bits of either
    /// byte order.
    pub const ALL: [SampleForm; 18] = [
        SampleForm(0),
        SampleForm(SIGNED_BIT),
        SampleForm(1),
        SampleForm(1 | BIG_BIT),
        SampleForm(1 | SIGNED_BIT),
        SampleForm(1 | SIGNED_BIT | BIG_BIT),
        SampleForm(2),
        SampleForm(2 | BIG_BIT),
        SampleForm(2 | SIGNED_BIT),
        SampleForm(2 | SIGNED_BIT | BIG_BIT),
        SampleForm(3),
        SampleForm(3 | BIG_BIT),
        SampleForm(3 | SIGNED_BIT),
        SampleForm(3 | SIGNED_BIT | BIG_BIT),
        SampleForm(3 | SIGNED_BIT | FLOAT_BIT),
        SampleForm(3 | SIGNED_BIT | FLOAT_BIT | BIG_BIT),
        SampleForm(4 | SIGNED_BIT | FLOAT_BIT),
        SampleForm(4 | SIGNED_BIT | FLOAT_BIT | BIG_BIT),
    ];

    /// The form of `bits` a sample, signed or not, big-endian or little, a
    /// float or an integer; `None` for a width no form has: integers are 8,
    /// 16, 24 or 32 bits, floats 32 or 64. An eight-bit sample has one byte
    /// order and a float one sign, so those flags read as the form's own.
    #[must_use]
    pub fn new(bits: u32, signed: bool, big: bool, float: bool) -> Option<SampleForm> {
        let width = match (float, bits) {
            (false, 8) => 0,
            (false, 16) => 1,
            (false, 24) => 2,
            (false, 32) | (true, 32) => 3,
            (true, 64) => 4,
            _ => return None,
        };
        let mut code = width;
        if signed || float {
            code |= SIGNED_BIT;
        }
        if big && bits > 8 {
            code |= BIG_BIT;
        }
        if float {
            code |= FLOAT_BIT;
        }
        Some(SampleForm(code))
    }

    /// The form's six-bit code, distinct for every form.
    #[must_use]
    pub fn code(self) -> u8 {
        self.0
    }

    /// The form of a code [`Self::code`] gave, or `None` for a code no form
    /// has.
    #[must_use]
    pub fn from_code(code: u8) -> Option<SampleForm> {
        SampleForm::ALL.into_iter().find(|f| f.0 == code)
    }

    /// The bytes one sample takes.
    #[must_use]
    pub fn bytes(self) -> usize {
        match self.0 & WIDTH_MASK {
            0 => 1,
            1 => 2,
            2 => 3,
            3 => 4,
            _ => 8,
        }
    }

    /// The bits one sample takes.
    #[must_use]
    pub fn bits(self) -> u32 {
        8 * self.bytes() as u32
    }

    /// Whether an integer sample is signed; a float always is.
    #[must_use]
    pub fn signed(self) -> bool {
        self.0 & SIGNED_BIT != 0
    }

    /// Whether the bytes are big-endian.
    #[must_use]
    pub fn big(self) -> bool {
        self.0 & BIG_BIT != 0
    }

    /// Whether the bytes are a float.
    #[must_use]
    pub fn float(self) -> bool {
        self.0 & FLOAT_BIT != 0
    }

    /// The form as a layout names it: `s16le`, `u8`, `f32be`.
    #[must_use]
    pub fn label(self) -> String {
        let letter = if self.float() {
            'f'
        } else if self.signed() {
            's'
        } else {
            'u'
        };
        let order = match self.bytes() {
            1 => "",
            _ if self.big() => "be",
            _ => "le",
        };
        format!("{letter}{}{order}", self.bits())
    }

    /// The amplitude a sample at full scale has: the value one past the
    /// largest magnitude an integer form writes, and one for a float.
    #[must_use]
    pub fn full_scale(self) -> f64 {
        if self.float() { 1.0 } else { 2f64.powi(self.bits() as i32 - 1) }
    }

    /// The value of `bytes` under this form, or `None` where they are not
    /// one sample's worth.
    #[must_use]
    pub fn value(self, bytes: &[u8]) -> Option<SampleValue> {
        if bytes.len() != self.bytes() {
            return None;
        }
        if self.float() {
            let v = match *bytes {
                [a, b, c, d] => {
                    let raw = [a, b, c, d];
                    f64::from(if self.big() { f32::from_be_bytes(raw) } else { f32::from_le_bytes(raw) })
                }
                [a, b, c, d, e, f, g, h] => {
                    let raw = [a, b, c, d, e, f, g, h];
                    if self.big() { f64::from_be_bytes(raw) } else { f64::from_le_bytes(raw) }
                }
                _ => return None,
            };
            return Some(SampleValue::Float(v));
        }
        let mut magnitude: u64 = 0;
        if self.big() {
            for &b in bytes {
                magnitude = (magnitude << 8) | u64::from(b);
            }
        } else {
            for &b in bytes.iter().rev() {
                magnitude = (magnitude << 8) | u64::from(b);
            }
        }
        let value = if self.signed() {
            let shift = 64 - self.bits();
            ((magnitude << shift) as i64) >> shift
        } else {
            magnitude as i64
        };
        Some(SampleValue::Int(value))
    }

    /// The sample's amplitude: its value centered on zero, so an unsigned
    /// sample reads with the form's midpoint subtracted.
    #[must_use]
    pub fn amplitude(self, bytes: &[u8]) -> Option<f64> {
        Some(match self.value(bytes)? {
            SampleValue::Float(v) => v,
            SampleValue::Int(v) if self.signed() => v as f64,
            SampleValue::Int(v) => v as f64 - self.full_scale(),
        })
    }

    /// Whether the sample is at the form's extreme: the largest or the
    /// smallest value an integer form writes, or a float of magnitude one or
    /// more.
    #[must_use]
    pub fn extreme(self, bytes: &[u8]) -> bool {
        match self.value(bytes) {
            Some(SampleValue::Float(v)) => v.abs() >= 1.0,
            Some(SampleValue::Int(v)) if self.signed() => {
                let top = (1i64 << (self.bits() - 1)) - 1;
                v == top || v == -top - 1
            }
            Some(SampleValue::Int(v)) => v == 0 || v == (1i64 << self.bits()) - 1,
            None => false,
        }
    }

    /// The amplitude under which a sample of this form is silent:
    /// [`SILENCE_FLOOR_DB`] against full scale.
    #[must_use]
    pub fn silence_floor(self) -> f64 {
        self.full_scale() * 10f64.powf(SILENCE_FLOOR_DB / 20.0)
    }

    /// Whether the sample is within the silence floor of zero.
    #[must_use]
    pub fn silent(self, bytes: &[u8]) -> bool {
        self.amplitude(bytes).is_some_and(|a| a.abs() <= self.silence_floor())
    }

    /// An amplitude in decibels against this form's full scale; `None` for
    /// an amplitude of zero, which no decibel figure writes.
    #[must_use]
    pub fn decibels(self, amplitude: f64) -> Option<f64> {
        let ratio = amplitude.abs() / self.full_scale();
        (ratio > 0.0).then(|| 20.0 * ratio.log10())
    }
}

/// One sample's value as its bytes write it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SampleValue {
    Int(i64),
    Float(f64),
}

impl SampleValue {
    /// The value as a float.
    #[must_use]
    pub fn as_f64(self) -> f64 {
        match self {
            SampleValue::Int(v) => v as f64,
            SampleValue::Float(v) => v,
        }
    }

    /// The value as a report prints it: an integer plain, a float as Rust
    /// writes it.
    #[must_use]
    pub fn text(self) -> String {
        match self {
            SampleValue::Int(v) => v.to_string(),
            SampleValue::Float(v) => format!("{v}"),
        }
    }
}

/// Where a sample token is in its stream: which frame, and which channel of
/// it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SamplePlace {
    pub frame: u64,
    pub channel: u32,
}

/// A sample token's layout and its position in the stream, for the clauses
/// that read its channel or its time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampleAt {
    pub layout: SampleLayout,
    pub place: SamplePlace,
}

/// The unit a sample level is written in: `1000`, `-6dB`, `0.5fs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LevelUnit {
    /// The value as the bytes write it.
    Raw,
    /// Decibels against full scale, read from the amplitude's magnitude.
    Decibels,
    /// A fraction of full scale.
    FullScale,
}

/// The unit a sample's time or a run's length is written in: `1.5s`,
/// `500ms`, `1103f`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TimeUnit {
    Seconds,
    Millis,
    Frames,
}

impl TimeUnit {
    /// The unit a value's suffix names, and the number before it.
    #[must_use]
    pub fn split(raw: &str) -> Option<(&str, TimeUnit)> {
        let raw = raw.trim();
        if let Some(n) = raw.strip_suffix("ms") {
            return Some((n.trim(), TimeUnit::Millis));
        }
        if let Some(n) = raw.strip_suffix('s') {
            return Some((n.trim(), TimeUnit::Seconds));
        }
        if let Some(n) = raw.strip_suffix('f') {
            return Some((n.trim(), TimeUnit::Frames));
        }
        None
    }

    /// The suffix that names the unit.
    #[must_use]
    pub fn suffix(self) -> &'static str {
        match self {
            TimeUnit::Seconds => "s",
            TimeUnit::Millis => "ms",
            TimeUnit::Frames => "f",
        }
    }
}

impl LevelUnit {
    /// The unit a value's suffix names, and the number before it; a bare
    /// number is raw.
    #[must_use]
    pub fn split(raw: &str) -> (&str, LevelUnit) {
        let raw = raw.trim();
        let lower = raw.to_ascii_lowercase();
        if lower.ends_with("db") {
            return (raw[..raw.len() - 2].trim(), LevelUnit::Decibels);
        }
        if lower.ends_with("fs") {
            return (raw[..raw.len() - 2].trim(), LevelUnit::FullScale);
        }
        (raw, LevelUnit::Raw)
    }
}

/// The layout of a sample stream: the form of each sample, how many
/// channels a frame has, one or more, the sample rate where the reading
/// has one, the bits a sample's stored value takes, and the first sample in
/// a view of the stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampleLayout {
    pub form: SampleForm,
    pub channels: NonZeroU32,
    pub rate: Option<u32>,
    /// The bits a sample's stored value takes, at most the form's: twelve
    /// for a 12-bit stream's samples, each held in sixteen.
    pub depth: u8,
    /// The first sample in a view of a stream; zero for the stream.
    pub origin: u64,
}

impl SampleLayout {
    /// The layout of a stream of `form`'s samples at the form's own depth,
    /// `channels` a frame, from the first sample.
    #[must_use]
    pub fn of(form: SampleForm, channels: NonZeroU32, rate: Option<u32>) -> SampleLayout {
        SampleLayout { form, channels, rate, depth: form.bits() as u8, origin: 0 }
    }

    /// The bytes one frame takes, never zero.
    #[must_use]
    pub fn frame_bytes(self) -> usize {
        self.form.bytes() * self.channels.get() as usize
    }

    /// Where the sample starting at byte `offset` of the stream, or of a
    /// view of it, is.
    #[must_use]
    pub fn place(self, offset: usize) -> SamplePlace {
        let index = self.origin + (offset / self.form.bytes()) as u64;
        let channels = u64::from(self.channels.get());
        SamplePlace { frame: index / channels, channel: (index % channels) as u32 }
    }

    /// The amplitude a sample at full scale has at the stored depth: one past
    /// the largest magnitude a value of the depth writes, and one for a
    /// float.
    #[must_use]
    pub fn full_scale(self) -> f64 {
        if self.form.float() { 1.0 } else { 2f64.powi(i32::from(self.depth) - 1) }
    }

    /// The sample's amplitude: its value centered on zero, an unsigned
    /// sample's midpoint at the stored depth subtracted.
    #[must_use]
    pub fn amplitude(self, bytes: &[u8]) -> Option<f64> {
        Some(match self.form.value(bytes)? {
            SampleValue::Float(v) => v,
            SampleValue::Int(v) if self.form.signed() => v as f64,
            SampleValue::Int(v) => v as f64 - self.full_scale(),
        })
    }

    /// Whether the sample is at the stored depth's extreme: the largest or
    /// the smallest value of the depth, or a float of magnitude one or more.
    #[must_use]
    pub fn extreme(self, bytes: &[u8]) -> bool {
        let depth = u32::from(self.depth);
        match self.form.value(bytes) {
            Some(SampleValue::Float(v)) => v.abs() >= 1.0,
            Some(SampleValue::Int(v)) if self.form.signed() => {
                let top = (1i64 << (depth - 1)) - 1;
                v == top || v == -top - 1
            }
            Some(SampleValue::Int(v)) => v == 0 || v == (1i64 << depth) - 1,
            None => false,
        }
    }

    /// The amplitude under which a sample is silent: [`SILENCE_FLOOR_DB`]
    /// against full scale at the stored depth.
    #[must_use]
    pub fn silence_floor(self) -> f64 {
        self.full_scale() * 10f64.powf(SILENCE_FLOOR_DB / 20.0)
    }

    /// Whether the sample is within the silence floor of zero.
    #[must_use]
    pub fn silent(self, bytes: &[u8]) -> bool {
        self.amplitude(bytes).is_some_and(|a| a.abs() <= self.silence_floor())
    }

    /// An amplitude in decibels against full scale at the stored depth;
    /// `None` for an amplitude of zero, which no decibel figure writes.
    #[must_use]
    pub fn decibels(self, amplitude: f64) -> Option<f64> {
        let ratio = amplitude.abs() / self.full_scale();
        (ratio > 0.0).then(|| 20.0 * ratio.log10())
    }

    /// The seconds `frames` frames play for, where the layout has a rate.
    #[must_use]
    pub fn seconds(self, frames: u64) -> Option<f64> {
        self.rate.filter(|&r| r > 0).map(|r| frames as f64 / f64::from(r))
    }

    /// The frames in `seconds` seconds, rounded up, where the layout has
    /// a rate.
    #[must_use]
    pub fn frames_in(self, seconds: f64) -> Option<u64> {
        self.rate.filter(|&r| r > 0).map(|r| (seconds * f64::from(r)).ceil() as u64)
    }

    /// The fewest frames a silence run has under this layout:
    /// [`SILENCE_MIN_SECONDS`] at the rate, or
    /// [`SILENCE_MIN_FRAMES_WITHOUT_RATE`] with none.
    #[must_use]
    pub fn silence_min_frames(self) -> u64 {
        self.frames_in(SILENCE_MIN_SECONDS).unwrap_or(SILENCE_MIN_FRAMES_WITHOUT_RATE).max(1)
    }

    /// The layout as the fields its lens or detection gave: `encoding` of
    /// `pcm` or `float`, `bits_per_sample`, `channels`, and where present
    /// `sample_rate`, `byte_order` and `signed`. An eight-bit integer
    /// sample is unsigned and a wider one signed unless `signed` says
    /// otherwise, and the bytes are little-endian unless `byte_order` says
    /// `big`. An integer sample of 1 to 32 bits is held in the fewest of 8,
    /// 16, 24 and 32 that hold it, at its own depth.
    ///
    /// # Errors
    ///
    /// The fields name a PCM stream of a width no form reads, a channel count
    /// outside 1 to 65535, or a sample rate past what a layout carries.
    pub fn from_fields(fields: &[Field]) -> Result<Option<SampleLayout>, String> {
        let text = |name: &str| {
            fields.iter().find(|f| f.name == name).and_then(|f| match &f.value {
                FieldValue::Text(s) => Some(s.as_str()),
                _ => None,
            })
        };
        let int = |name: &str| {
            fields.iter().find(|f| f.name == name).and_then(|f| match &f.value {
                FieldValue::Integer(n) => Some(*n),
                _ => None,
            })
        };
        let flag = |name: &str| {
            fields.iter().find(|f| f.name == name).and_then(|f| match &f.value {
                FieldValue::Flag(b) => Some(*b),
                _ => None,
            })
        };
        let float = match text("encoding") {
            Some("pcm") => false,
            Some("float") => true,
            _ => return Ok(None),
        };
        let (Some(bits), Some(count)) = (int("bits_per_sample"), int("channels")) else {
            return Ok(None);
        };
        let channels = match u32::try_from(count) {
            Ok(c) => NonZeroU32::new(c).filter(|c| u64::from(c.get()) <= MAX_CHANNELS),
            Err(e) => return Err(format!("the fields give {count} channels, and a frame has 1 to {MAX_CHANNELS} ({e})")),
        };
        let Some(channels) = channels else {
            return Err(format!("the fields give {count} channels, and a frame has 1 to {MAX_CHANNELS}"));
        };
        let signed = flag("signed").unwrap_or(bits > 8);
        let big = text("byte_order") == Some("big");
        let depth = match u32::try_from(bits) {
            Ok(bits) => bits,
            Err(e) => return Err(format!("the fields give {bits} bits a sample, which no sample form reads ({e})")),
        };
        // The container an integer sample of the depth is held in.
        let bits = match (float, depth) {
            (false, 1..=8) => 8,
            (false, 9..=16) => 16,
            (false, 17..=24) => 24,
            (false, 25..=32) => 32,
            (_, other) => other,
        };
        let Some(form) = SampleForm::new(bits, signed, big, float) else {
            return Err(format!(
                "the fields give {bits}-bit {} samples, and the forms are 8, 16, 24 and 32-bit integers and 32 and 64-bit floats",
                if float { "float" } else { "integer" }
            ));
        };
        let rate = match int("sample_rate") {
            None => None,
            Some(r) => match u32::try_from(r) {
                Ok(0) => None,
                Ok(r) => Some(r),
                Err(e) => return Err(format!("the fields give a sample rate of {r}, which no layout carries ({e})")),
            },
        };
        Ok(Some(SampleLayout { depth: depth as u8, ..SampleLayout::of(form, channels, rate) }))
    }

    /// The layout the measured PCM detector names for headerless bytes, as
    /// [`crate::measured::pcm_layout`] names it; `None` where the bytes do
    /// not read as PCM. Detection gives no sample rate.
    #[must_use]
    pub fn detected(bytes: &[u8]) -> Option<SampleLayout> {
        let read = crate::measured::pcm_layout(bytes)?;
        let form = SampleForm::new(read.bits_per_sample, read.signed, !read.little, false)?;
        Some(SampleLayout::of(form, NonZeroU32::new(read.channels)?, None))
    }

    /// `base` with the keys of a lens body applied over it: `bits=N`,
    /// `channels=N`, `rate=N`, `little`, `big`, `signed`, `unsigned`,
    /// `float` and `int`. With no base, `bits` and `channels` are required.
    ///
    /// # Errors
    ///
    /// A key the body does not have, a value that does not read, a width no
    /// form has, or a layout the keys leave incomplete.
    pub fn with_params(base: Option<SampleLayout>, params: &[(String, String)]) -> Result<Option<SampleLayout>, String> {
        if params.is_empty() {
            return Ok(base);
        }
        let mut bits = base.map(|b| b.form.bits());
        let mut channels = base.map(|b| b.channels.get());
        let mut rate = base.and_then(|b| b.rate);
        let mut signed = base.map(|b| b.form.signed());
        let mut big = base.map(|b| b.form.big());
        let mut float = base.map(|b| b.form.float());
        let number = |key: &str, value: &str| {
            value.parse::<u32>().map_err(|e| format!("{key}={value}: a whole number is expected ({e})"))
        };
        for (key, value) in params {
            match (key.as_str(), value.as_str()) {
                ("bits", v) => bits = Some(number("bits", v)?),
                ("channels", v) => channels = Some(number("channels", v)?),
                ("rate", v) => rate = Some(number("rate", v)?),
                ("little", "") => big = Some(false),
                ("big", "") => big = Some(true),
                ("signed", "") => signed = Some(true),
                ("unsigned", "") => signed = Some(false),
                ("float", "") => float = Some(true),
                ("int", "") => float = Some(false),
                ("little" | "big" | "signed" | "unsigned" | "float" | "int", v) => {
                    return Err(format!("{key} takes no value, and {v:?} was given"));
                }
                (k, _) => {
                    return Err(format!(
                        "{k} is not a key of the samples lens; the keys are bits, channels, rate, little, big, signed, unsigned, float and int"
                    ));
                }
            }
        }
        let (Some(bits), Some(channels)) = (bits, channels) else {
            let mut missing = Vec::new();
            if bits.is_none() {
                missing.push("bits");
            }
            if channels.is_none() {
                missing.push("channels");
            }
            return Err(format!("the body leaves the layout incomplete: it needs {}", missing.join(" and ")));
        };
        let Some(channels) = NonZeroU32::new(channels).filter(|c| u64::from(c.get()) <= MAX_CHANNELS) else {
            return Err(format!("channels={channels}: a frame has 1 to {MAX_CHANNELS} channels"));
        };
        let float = float.unwrap_or(false);
        let Some(form) = SampleForm::new(bits, signed.unwrap_or(bits > 8), big.unwrap_or(false), float) else {
            return Err(format!(
                "bits={bits}: the forms are 8, 16, 24 and 32-bit integers and 32 and 64-bit floats{}",
                if float { "" } else { "; float names a float" }
            ));
        };
        // The depth the fields gave stays where the body keeps the width.
        let depth = match base {
            Some(b) if b.form.bits() == form.bits() && !float => b.depth,
            _ => form.bits() as u8,
        };
        Ok(Some(SampleLayout { depth, ..SampleLayout::of(form, channels, rate.filter(|&r| r > 0)) }))
    }

    /// The layout as fields, under the names the audio category documents.
    #[must_use]
    pub fn fields(self) -> Vec<Field> {
        let mut out = vec![
            Field::text("encoding", if self.form.float() { "float" } else { "pcm" }),
            Field::int("bits_per_sample", u64::from(self.depth)),
            Field::int("channels", u64::from(self.channels.get())),
            Field::text("byte_order", if self.form.big() { "big" } else { "little" }),
            Field::flag("signed", self.form.signed()),
        ];
        if let Some(rate) = self.rate {
            out.push(Field::int("sample_rate", u64::from(rate)));
        }
        out
    }
}

/// The samples cut: `input`'s bytes as a stream of samples under the layout
/// the reading's fields give, or the one the measured PCM detector names
/// where they give none, with the lens body's keys applied over either. The
/// cut keeps the layout and no token for a sample: a position over it counts
/// samples, and a scan's tokens, one a sample, its runs over the frames with
/// the audio roles and its waves are made from the layout over a view of the
/// samples, as [`crate::bits::Atoms::view`] makes them. Bytes past the last
/// whole frame are not a position.
///
/// # Errors
///
/// No layout: the fields name no PCM stream, the bytes do not read as PCM,
/// and the body gives none; or a body that does not read; or what
/// [`cut_as`] refuses.
pub fn cut(input: &CutInput<'_>) -> Result<Cutting, ReadError> {
    let from_fields = SampleLayout::from_fields(input.fields)?;
    let base = match from_fields {
        Some(layout) => Some(layout),
        None => SampleLayout::detected(input.bytes),
    };
    let Some(layout) = SampleLayout::with_params(base, input.params)? else {
        return Err(ReadError::Invalid(if input.fields.is_empty() {
            "no layout: the bytes do not read as PCM, and no {bits=...,channels=...} body gives one".to_string()
        } else {
            "no layout: the reading's fields name no PCM stream, the bytes do not read as PCM, and no {bits=...,channels=...} body gives one".to_string()
        }));
    };
    cut_as(input.bytes, layout)
}

/// [`cut`] under a layout already decided: the layout, and no token.
///
/// # Errors
///
/// None; the result is a `Result` for the cuts' one signature.
pub fn cut_as(_bytes: &[u8], layout: SampleLayout) -> Result<Cutting, ReadError> {
    Ok(Cutting {
        tokens: crate::repeats::Grammar::flat(Store::from(Vec::new())),
        supertokens: Store::from(Vec::new()),
        folds: Folds::None,
        layers: Vec::new(),
        layout: Some(Layout::Samples(layout)),
        axes: None,
        notes: Vec::new(),
    })
}

/// The tokens, runs and waves of a view of a stream: `bytes` holding its
/// samples under `layout`, one token a sample, the runs over the frames with
/// the audio roles and the waves as a layer, with `place` deciding where each
/// structure is kept. The tokens go into a store made at their count, and the
/// runs and the waves are counted first, then written into stores made at
/// their counts.
///
/// # Errors
///
/// `TREX_SPILL` holding a value it does not take, as [`ReadError::Invalid`];
/// a store the system would not make or write, as [`ReadError::Refused`].
pub(crate) fn cut_with(bytes: &[u8], layout: SampleLayout, place: &Placement) -> Result<Cutting, ReadError> {
    let width = layout.form.bytes();
    let samples = bytes.len() / layout.frame_bytes() * layout.channels.get() as usize;
    // Bytes past the last whole frame are one token of no kind.
    let tail = samples * width < bytes.len();
    let mut tokens: Writer<Token> = Writer::placed(samples + usize::from(tail), place)?;
    let kind = TokenKind::Sample(layout.form);
    for k in 0..samples {
        tokens.push(Token::new(kind, k * width, (k + 1) * width));
    }
    if tail {
        tokens.push(Token::new(TokenKind::Other, samples * width, bytes.len()));
    }
    let mut count = 0usize;
    runs(bytes, layout, |_| count += 1);
    let mut units: Writer<SuperToken> = Writer::placed(count, place)?;
    runs(bytes, layout, |unit| {
        units.push(unit);
    });
    let layers = vec![waves(bytes, layout, place)?];
    Ok(Cutting {
        tokens: crate::repeats::Grammar::flat(tokens.finish()?),
        supertokens: units.finish()?,
        folds: Folds::None,
        layers,
        layout: Some(Layout::Samples(layout)),
        axes: None,
        notes: Vec::new(),
    })
}

/// One cycle of a sample stream's frame mean: its length in frames, its
/// largest amplitude, its root mean square, and how well a sine of its own
/// period fits it, 0 to 1. Its fields have fixed offsets in memory, so a
/// reading can keep its folds in a store.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaveFold {
    pub period: u64,
    pub peak: f64,
    pub rms: f64,
    pub fit: f64,
}

/// The waves layer over `bytes` under `layout`: one unit a cycle of the
/// frame mean, the mean of a frame's channel amplitudes, from one upward
/// crossing of zero to the next. A crossing ends a cycle only after the mean
/// has been above the silence floor and below its negative since the cycle
/// began; a crossing before the mean has left the floor at all moves the
/// cycle's start to itself, and one after it has left the floor on one side
/// only is a wiggle inside the cycle. So noise about zero makes no cycles,
/// and the frames before the first crossing and after the last are in no
/// wave. The waves are counted first, then written with their folds into
/// stores placed by `place`.
///
/// # Errors
///
/// `TREX_SPILL` holding a value it does not take, as [`ReadError::Invalid`];
/// a store the system would not make or write, as [`ReadError::Refused`].
pub fn waves(bytes: &[u8], layout: SampleLayout, place: &Placement) -> Result<Layer, ReadError> {
    let frame_bytes = layout.frame_bytes();
    let mut count = 0usize;
    wave_cycles(bytes, layout, |_, _| count += 1);
    let mut units: UnitsWriter<WaveFold> = UnitsWriter::new(count, place)?;
    wave_cycles(bytes, layout, |from, to| {
        let fold = wave_fold(to - from, (from..to).map(|f| frame_mean(bytes, layout, f)));
        units.push(SuperToken { start: from * frame_bytes, end: to * frame_bytes, depth: 0, role: Role::Wave }, fold);
    });
    let (units, folds) = units.finish()?;
    Ok(Layer::new("waves", units, Folds::Wave(folds)))
}

/// The mean of the channel amplitudes of frame `f` of `bytes` under
/// `layout`.
fn frame_mean(bytes: &[u8], layout: SampleLayout, f: usize) -> f64 {
    let frame_bytes = layout.frame_bytes();
    let frame = &bytes[f * frame_bytes..(f + 1) * frame_bytes];
    let sum: f64 = frame.chunks_exact(layout.form.bytes()).filter_map(|s| layout.amplitude(s)).sum();
    sum / f64::from(layout.channels.get())
}

/// Gives `cycle` the first frame of each wave [`waves`] reads over `bytes`
/// under `layout`, and the frame after its last, in order.
fn wave_cycles(bytes: &[u8], layout: SampleLayout, mut cycle: impl FnMut(usize, usize)) {
    let frames = bytes.len() / layout.frame_bytes();
    let floor = layout.silence_floor();
    let mut start: Option<usize> = None;
    let (mut above, mut below) = (false, false);
    let mut prev = if frames > 0 { frame_mean(bytes, layout, 0) } else { 0.0 };
    for f in 1..frames {
        let m = frame_mean(bytes, layout, f);
        if m > floor {
            above = true;
        }
        if m < -floor {
            below = true;
        }
        if prev < 0.0 && m >= 0.0 {
            match start {
                None => {
                    start = Some(f);
                    above = false;
                    below = false;
                }
                Some(from) if above && below => {
                    cycle(from, f);
                    start = Some(f);
                    above = false;
                    below = false;
                }
                Some(_) if !above && !below => start = Some(f),
                Some(_) => {}
            }
        }
        prev = m;
    }
}

/// The fold of one cycle of `period` frames whose frame means are `samples`:
/// its period, its peak, its root mean square and the normalized correlation
/// of the cycle with a sine of its own period, clamped to 0 where it is
/// negative. The samples are read once, in order.
fn wave_fold(period: usize, samples: impl Iterator<Item = f64>) -> WaveFold {
    let (mut peak, mut energy, mut dot, mut sine_energy) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for (k, v) in samples.enumerate() {
        peak = peak.max(v.abs());
        energy += v * v;
        let s = (2.0 * std::f64::consts::PI * k as f64 / period as f64).sin();
        dot += v * s;
        sine_energy += s * s;
    }
    let rms = (energy / period.max(1) as f64).sqrt();
    let norm = (energy * sine_energy).sqrt();
    let fit = if norm > 0.0 { (dot / norm).clamp(0.0, 1.0) } else { 0.0 };
    WaveFold { period: period as u64, peak, rms, fit }
}

/// Gives `put` each maximal run over the frames of `bytes`, in order, as a
/// supertoken with its audio role.
pub fn runs(bytes: &[u8], layout: SampleLayout, mut put: impl FnMut(SuperToken)) {
    let form = layout.form;
    let frame_bytes = layout.frame_bytes();
    let frames = (bytes.len() / frame_bytes) as u64;
    let silence_min = layout.silence_min_frames();
    let frame = |i: u64| &bytes[i as usize * frame_bytes..(i as usize + 1) * frame_bytes];
    let clipped = |i: u64| frame(i).chunks_exact(form.bytes()).all(|s| layout.extreme(s));
    let silent = |i: u64| frame(i).chunks_exact(form.bytes()).all(|s| layout.silent(s));
    // The first frame past a run of frames for which `test` holds, from `i` on.
    let run_end = |i: u64, test: &dyn Fn(u64) -> bool| {
        let mut j = i;
        while j < frames && test(j) {
            j += 1;
        }
        j
    };
    let steady_end = |i: u64| {
        let mut j = i + 1;
        while j < frames && frame(j) == frame(i) {
            j += 1;
        }
        j
    };
    let mut emit = |role: Role, from: u64, to: u64| {
        if to > from {
            put(SuperToken { start: from as usize * frame_bytes, end: to as usize * frame_bytes, depth: 0, role });
        }
    };
    // A run that fails its minimum has been read to its end, and every run of
    // the same role opening inside it ends there too, so the role is not asked
    // again before that end.
    let (mut clip_until, mut silence_until, mut steady_until) = (0u64, 0u64, 0u64);
    let mut moving_from = 0u64;
    let mut i = 0u64;
    while i < frames {
        let mut opened = None;
        if i >= clip_until && clipped(i) {
            let end = run_end(i, &clipped);
            if end - i >= CLIP_MIN_FRAMES {
                opened = Some((Role::Clip, end));
            }
            clip_until = end;
        }
        if opened.is_none() && i >= silence_until && silent(i) {
            let end = run_end(i, &silent);
            if end - i >= silence_min {
                opened = Some((Role::Silence, end));
            }
            silence_until = end;
        }
        if opened.is_none() && i >= steady_until {
            let end = steady_end(i);
            if end - i >= STEADY_MIN_FRAMES {
                opened = Some((Role::Steady, end));
            }
            steady_until = end;
        }
        match opened {
            Some((role, end)) => {
                emit(Role::Moving, moving_from, i);
                emit(role, i, end);
                i = end;
                moving_from = end;
            }
            None => i += 1,
        }
    }
    emit(Role::Moving, moving_from, frames);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lens::{parse, read};
    use crate::supertoken::UnitFold;

    fn corpus_dir() -> std::path::PathBuf {
        match std::env::var_os("TREX_CORPUS") {
            Some(dir) => std::path::PathBuf::from(dir),
            None => std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"),
        }
    }

    /// The file at `path` under the corpus source `source`, whose directory
    /// tools/corpus.tsv names in its `#dir` lines.
    fn corpus_file(source: &str, path: &str) -> Vec<u8> {
        let dir = include_str!("../tools/corpus.tsv")
            .lines()
            .filter_map(|line| line.strip_prefix("#dir\t"))
            .find_map(|rest| rest.split_once('\t').filter(|(name, _)| *name == source).map(|(_, dir)| dir))
            .expect("the manifest names the source's directory");
        let file = corpus_dir().join(dir).join(path);
        std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", file.display()))
    }

    /// A WAV holding `data` as its sample bytes under a 44-byte header: PCM,
    /// `channels` channels, `rate` Hz, 16 bits a sample.
    pub(crate) fn wav_of(channels: u16, rate: u32, data: &[u8]) -> Vec<u8> {
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt \x10\x00\x00\x00");
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2 * u32::from(channels)).to_le_bytes());
        out.extend_from_slice(&(2 * channels).to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    /// Sixteen-bit little-endian samples of `values`.
    pub(crate) fn s16(values: &[i16]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// The cut made in the spill folder is the cut made in memory: the
    /// samples, the runs and the waves with their folds.
    #[test]
    fn the_cut_in_the_spill_folder_is_the_cut_in_memory() {
        let form = SampleForm::new(16, true, false, false).expect("16-bit little-endian signed samples");
        let layout = SampleLayout::of(form, NonZeroU32::new(2).expect("two channels"), Some(8000));
        // A tone, a silence and a clipped stretch over two channels, with a
        // byte past the last frame.
        let mut values: Vec<i16> = Vec::new();
        for k in 0..2000 {
            let v = ((f64::from(k) * 2.0 * std::f64::consts::PI / 40.0).sin() * 12000.0) as i16;
            values.extend([v, v / 2]);
        }
        values.extend(std::iter::repeat_n(0i16, 1600));
        values.extend(std::iter::repeat_n(i16::MAX, 400));
        let mut bytes = s16(&values);
        bytes.push(7);
        let folder = std::env::temp_dir().join(format!("trex-samples-cut-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let spilled = cut_with(&bytes, layout, &Placement::Spill(folder.clone())).expect("cuts spilled");
        let in_memory = cut_with(&bytes, layout, &Placement::Measured).expect("cuts in memory");
        assert!(spilled.tokens.is_spilled() && spilled.supertokens.is_spilled(), "the samples and the runs are spilled");
        assert_eq!(spilled.tokens.as_flat(), in_memory.tokens.as_flat());
        assert_eq!(spilled.supertokens, in_memory.supertokens);
        assert_eq!(spilled.layers[0].units, in_memory.layers[0].units);
        let folds = |cut: &Cutting| -> Vec<String> { (0..cut.layers[0].units.len()).map(|k| format!("{:?}", cut.layers[0].folds.get(k, &bytes))).collect() };
        assert_eq!(folds(&spilled), folds(&in_memory));
        assert!(!in_memory.layers[0].units.is_empty(), "the tone makes waves");
        assert_eq!(in_memory.flat_tokens().last().map(|t| t.kind), Some(TokenKind::Other), "the byte past the last frame");
        drop((spilled, in_memory));
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn every_form_reads_its_bytes_and_its_own_code() {
        for form in SampleForm::ALL {
            assert_eq!(SampleForm::from_code(form.code()), Some(form), "{}", form.label());
            assert_eq!(SampleForm::new(form.bits(), form.signed(), form.big(), form.float()), Some(form), "{}", form.label());
        }
        let labels: Vec<String> = SampleForm::ALL.iter().map(|f| f.label()).collect();
        assert_eq!(labels[..6], ["u8", "s8", "u16le", "u16be", "s16le", "s16be"]);
        assert_eq!(labels[14..], ["f32le", "f32be", "f64le", "f64be"]);
        assert_eq!(SampleForm::S16LE.value(&[0x00, 0x80]), Some(SampleValue::Int(-32768)));
        assert_eq!(SampleForm::S16LE.value(&[0xFF, 0x7F]), Some(SampleValue::Int(32767)));
        assert_eq!(SampleForm::new(16, true, true, false).expect("s16be").value(&[0xFF, 0xFE]), Some(SampleValue::Int(-2)));
        assert_eq!(SampleForm::new(24, true, false, false).expect("s24le").value(&[0x00, 0x00, 0x80]), Some(SampleValue::Int(-8_388_608)));
        assert_eq!(SampleForm::new(8, false, false, false).expect("u8").amplitude(&[128]), Some(0.0));
        assert_eq!(SampleForm::new(8, false, false, false).expect("u8").amplitude(&[0]), Some(-128.0));
        let f32le = SampleForm::new(32, true, false, true).expect("f32le");
        assert_eq!(f32le.value(&0.5f32.to_le_bytes()), Some(SampleValue::Float(0.5)));
        assert!(f32le.extreme(&1.0f32.to_le_bytes()) && !f32le.extreme(&0.99f32.to_le_bytes()));
        assert!(SampleForm::S16LE.extreme(&[0xFF, 0x7F]) && SampleForm::S16LE.extreme(&[0x00, 0x80]));
        assert!(!SampleForm::S16LE.extreme(&[0xFE, 0x7F]));
        // -60 dBFS of 32768 is 32.768: 32 is silent and 33 is not.
        assert!(SampleForm::S16LE.silent(&32i16.to_le_bytes()) && !SampleForm::S16LE.silent(&33i16.to_le_bytes()));
        assert!(SampleForm::S16LE.silent(&(-32i16).to_le_bytes()));
        assert_eq!(SampleForm::S16LE.decibels(32768.0), Some(0.0));
        assert!((SampleForm::S16LE.decibels(16384.0).expect("a level") + 6.0206).abs() < 1e-3);
        assert_eq!(SampleForm::S16LE.value(&[1]), None, "one byte is not a sixteen-bit sample");
    }

    #[test]
    fn a_layout_places_a_byte_and_reads_the_fields_a_wav_gives() {
        let stereo = SampleLayout::of(SampleForm::S16LE, NonZeroU32::new(2).expect("two channels"), Some(8000));
        assert_eq!(stereo.frame_bytes(), 4);
        // A view from sample 3 places its first sample in the second frame,
        // on the right.
        assert_eq!(SampleLayout { origin: 3, ..stereo }.place(0), SamplePlace { frame: 1, channel: 1 });
        assert_eq!(stereo.place(0), SamplePlace { frame: 0, channel: 0 });
        assert_eq!(stereo.place(6), SamplePlace { frame: 1, channel: 1 });
        assert_eq!(stereo.seconds(8000), Some(1.0));
        assert_eq!(stereo.silence_min_frames(), 200);
        assert_eq!(SampleLayout { rate: None, ..stereo }.silence_min_frames(), SILENCE_MIN_FRAMES_WITHOUT_RATE);
        let fields = vec![
            Field::text("encoding", "pcm"),
            Field::int("sample_rate", 44100u32),
            Field::int("channels", 2u32),
            Field::int("bits_per_sample", 16u32),
        ];
        assert_eq!(
            SampleLayout::from_fields(&fields).expect("reads"),
            Some(SampleLayout::of(SampleForm::S16LE, NonZeroU32::new(2).expect("two channels"), Some(44100)))
        );
        // Twelve bits a sample are held in sixteen at their own depth, full
        // scale 2048 and the extremes 2047 and -2048.
        let twelve = [&fields[..3], &[Field::int("bits_per_sample", 12u32)]].concat();
        let layout = SampleLayout::from_fields(&twelve).expect("reads").expect("a layout");
        assert_eq!((layout.form, layout.depth, layout.full_scale()), (SampleForm::S16LE, 12, 2048.0));
        assert!(layout.extreme(&2047i16.to_le_bytes()) && layout.extreme(&(-2048i16).to_le_bytes()) && !layout.extreme(&2046i16.to_le_bytes()));
        assert_eq!(layout.decibels(1024.0).map(|db| (db * 100.0).round()), Some(-602.0));
        let eight = vec![Field::text("encoding", "pcm"), Field::int("channels", 1u32), Field::int("bits_per_sample", 8u32)];
        let layout = SampleLayout::from_fields(&eight).expect("reads").expect("a layout");
        assert_eq!((layout.form.label(), layout.rate), ("u8".to_string(), None));
        let float = vec![Field::text("encoding", "float"), Field::int("channels", 1u32), Field::int("bits_per_sample", 32u32)];
        assert_eq!(SampleLayout::from_fields(&float).expect("reads").expect("a layout").form.label(), "f32le");
        let big = vec![
            Field::text("encoding", "pcm"),
            Field::int("channels", 1u32),
            Field::int("bits_per_sample", 16u32),
            Field::text("byte_order", "big"),
            Field::flag("signed", false),
        ];
        assert_eq!(SampleLayout::from_fields(&big).expect("reads").expect("a layout").form.label(), "u16be");
        assert!(SampleLayout::from_fields(&[Field::text("encoding", "mp3")]).expect("reads").is_none(), "a compressed stream has no layout");
        assert!(SampleLayout::from_fields(&[]).expect("reads").is_none());
        // A sample of more than 32 bits has no integer form.
        let wide = vec![Field::text("encoding", "pcm"), Field::int("channels", 1u32), Field::int("bits_per_sample", 33u32)];
        assert!(SampleLayout::from_fields(&wide).expect_err("no 33-bit form").contains("33-bit"));
        // A count of no channels is refused, and so is one past a u32.
        let none = vec![Field::text("encoding", "pcm"), Field::int("channels", 0u32), Field::int("bits_per_sample", 16u32)];
        assert!(SampleLayout::from_fields(&none).expect_err("no channels").contains("0 channels"));
        let many = vec![Field::text("encoding", "pcm"), Field::int("channels", 1u64 << 32), Field::int("bits_per_sample", 16u32)];
        assert!(SampleLayout::from_fields(&many).expect_err("too many channels").contains("4294967296 channels"));
    }

    #[test]
    fn a_body_overrides_any_key_and_names_what_it_leaves_out() {
        let params = |src: &str| -> Vec<(String, String)> {
            src.split(',')
                .map(|kv| match kv.split_once('=') {
                    Some((k, v)) => (k.to_string(), v.to_string()),
                    None => (kv.to_string(), String::new()),
                })
                .collect()
        };
        let layout = SampleLayout::with_params(None, &params("bits=8,channels=1,unsigned")).expect("reads").expect("a layout");
        assert_eq!((layout.form.label(), layout.channels.get(), layout.rate), ("u8".to_string(), 1, None));
        let base = SampleLayout::of(SampleForm::S16LE, NonZeroU32::new(2).expect("two channels"), Some(8000));
        let over = SampleLayout::with_params(Some(base), &params("big,rate=44100")).expect("reads").expect("a layout");
        assert_eq!((over.form.label(), over.channels.get(), over.rate), ("s16be".to_string(), 2, Some(44100)));
        assert_eq!(SampleLayout::with_params(Some(base), &[]).expect("reads"), Some(base));
        let float = SampleLayout::with_params(None, &params("bits=32,channels=1,float")).expect("reads").expect("a layout");
        assert_eq!(float.form.label(), "f32le");
        assert!(SampleLayout::with_params(None, &params("bits=16")).expect_err("no channels").contains("needs channels"));
        assert!(SampleLayout::with_params(None, &params("channels=2")).expect_err("no bits").contains("needs bits"));
        assert!(SampleLayout::with_params(None, &params("depth=16")).expect_err("no such key").contains("depth is not a key"));
        assert!(SampleLayout::with_params(None, &params("bits=x,channels=1")).expect_err("not a number").contains("bits=x"));
        assert!(SampleLayout::with_params(None, &params("bits=16,channels=0")).expect_err("no channels").contains("channels=0"));
        assert!(SampleLayout::with_params(None, &params("signed=yes,bits=16,channels=1")).expect_err("a flag").contains("takes no value"));
    }

    /// A view of every sample of `reading`, the reading a scan over it reads.
    fn whole(reading: &crate::lens::Reading) -> crate::lens::Reading {
        let atoms = reading.atoms().expect("the samples cut keeps its layout");
        atoms.view(0, atoms.len()).expect("a view of every sample")
    }

    #[test]
    fn the_corpus_wav_reads_its_samples_through_the_wav_lens() {
        let wav = corpus_file("file-type", "fixture/fixture.wav");
        let reading = read(&wav, &parse("wav samples").expect("parses")).expect("reads");
        assert_eq!(reading.path, ["wav", "samples"]);
        let layout = reading.samples().expect("the cut carries its layout");
        assert_eq!((layout.form, layout.channels.get(), layout.rate), (SampleForm::S16LE, 2, Some(22050)));
        // The cut keeps no token: its positions count samples.
        assert!(reading.tokens.is_empty() && reading.supertokens.is_empty());
        assert_eq!(reading.atoms().map(|atoms| atoms.len()), Some(27012 * 2));
        let view = whole(&reading);
        // The corpus WAV is a recording: its cycles are waves, most of them
        // shorter than a hundredth of a second at 22050 Hz, and each a sine
        // only in part.
        let waves = view.layers.iter().find(|l| l.name == "waves").expect("a waves layer");
        assert!(waves.units.len() > 100, "{} waves", waves.units.len());
        assert!(waves.units.iter().all(|u| u.role == Role::Wave));
        let in_waves: usize = waves.units.iter().map(|u| (u.end - u.start) / 2).sum();
        assert_eq!(spans(r"@super:wave \{sample}", &reading).len(), in_waves);
        assert!(spans(r"@super:wave{period<10ms} \{sample}", &reading).len() > in_waves / 2);
        assert!(spans(r"@super:wave{fit>=0.9} \{sample}", &reading).len() < in_waves);
        let samples: Vec<&Token> = view.flat_tokens().iter().filter(|t| matches!(t.kind, TokenKind::Sample(_))).collect();
        assert_eq!(samples.len(), 27012 * 2);
        assert!(view.flat_tokens().iter().all(|t| matches!(t.kind, TokenKind::Sample(_))), "the data chunk is whole frames");
        assert_eq!(reading.source_span(0, 2), (44, 48), "the first frame's two samples come from the bytes after the header");
        assert!(view.supertokens.iter().any(|u| u.role == Role::Moving));
        let covered: usize = view.supertokens.iter().map(|u| u.end - u.start).sum();
        assert_eq!(covered, view.bytes.len(), "the runs tile the stream");
        // Detection reads a WAV through the wav lens and the samples cut.
        let auto = read(&wav, &parse("detect").expect("parses")).expect("reads");
        assert_eq!(auto.path, ["wav", "samples"]);
        assert_eq!(auto.detected, ["wav"]);
        assert_eq!(auto.atoms().map(|atoms| atoms.len()), Some(27012 * 2));
    }

    #[test]
    fn the_runs_take_the_audio_roles_at_their_floors() {
        // At 8000 Hz a silence is 200 frames or more. Two hundred zeros, a
        // ramp, three frames at full scale, a held value of four frames, a
        // dip of ten zeros inside the moving part, and a tail.
        let mut values: Vec<i16> = vec![0; 200];
        values.extend((1..=100).map(|i| i * 300));
        values.extend([32767, 32767, 32767]);
        values.extend([1234, 1234, 1234, 1234]);
        values.extend([5000, -5000]);
        values.extend([0; 10]);
        values.extend([5000, -5000, 7]);
        let wav = wav_of(1, 8000, &s16(&values));
        let reading = read(&wav, &parse("wav samples").expect("parses")).expect("reads");
        let roles: Vec<(Role, usize, usize)> = whole(&reading).supertokens.iter().map(|u| (u.role, u.start / 2, u.end / 2)).collect();
        assert_eq!(
            roles,
            [
                (Role::Silence, 0, 200),
                (Role::Moving, 200, 300),
                (Role::Clip, 300, 303),
                (Role::Steady, 303, 307),
                (Role::Moving, 307, 309),
                (Role::Steady, 309, 319),
                (Role::Moving, 319, 322),
            ]
        );
        // One frame at full scale is a peak inside the moving run, and 199
        // zeros are too short for a silence: as a held value they are steady.
        let short: Vec<i16> = [vec![100, 32767, 100], vec![0; 199], vec![100]].concat();
        let reading = read(&wav_of(1, 8000, &s16(&short)), &parse("wav samples").expect("parses")).expect("reads");
        let roles: Vec<(Role, usize, usize)> = whole(&reading).supertokens.iter().map(|u| (u.role, u.start / 2, u.end / 2)).collect();
        assert_eq!(roles, [(Role::Moving, 0, 3), (Role::Steady, 3, 202), (Role::Moving, 202, 203)]);
        // Stereo: a frame is silent only when both channels are.
        let mut stereo: Vec<i16> = Vec::new();
        for i in 0..400 {
            stereo.push(0);
            stereo.push(if i < 200 { 0 } else { 1000 });
        }
        let reading = read(&wav_of(2, 8000, &s16(&stereo)), &parse("wav samples").expect("parses")).expect("reads");
        let roles: Vec<(Role, usize, usize)> = whole(&reading).supertokens.iter().map(|u| (u.role, u.start / 4, u.end / 4)).collect();
        assert_eq!(roles, [(Role::Silence, 0, 200), (Role::Steady, 200, 400)]);
    }

    #[test]
    fn headerless_pcm_is_laid_out_by_detection_and_a_body_overrides_it() {
        // A 440 Hz tone at 8000 Hz, sixteen bits, two channels, 4000 frames:
        // enough bytes for the measured detector.
        let mut tone: Vec<i16> = Vec::with_capacity(8000);
        for i in 0..4000 {
            let v = (20000.0 * (f64::from(i) * 2.0 * std::f64::consts::PI * 440.0 / 8000.0).sin()) as i16;
            tone.push(v);
            tone.push(v / 2);
        }
        let bytes = s16(&tone);
        let reading = read(&bytes, &parse("samples").expect("parses")).expect("reads");
        let layout = reading.samples().expect("a layout");
        assert_eq!((layout.form, layout.channels.get(), layout.rate), (SampleForm::S16LE, 2, None));
        let held = |reading: &crate::lens::Reading| reading.atoms().map(|atoms| atoms.len());
        assert_eq!(held(&reading), Some(8000));
        // A 440 Hz tone at 8000 Hz: a cycle every 18.18 frames, so 4000
        // frames contain 219 whole cycles after the first crossing, each a sine.
        let view = whole(&reading);
        let waves = view.layers.iter().find(|l| l.name == "waves").expect("a waves layer");
        assert!((218..=220).contains(&waves.units.len()), "{} waves", waves.units.len());
        // The frame mean of 20000 and 10000 sines peaks at 15000.
        assert!(waves.folds.iter(&view.bytes).all(|f| matches!(f, UnitFold::Wave(w) if w.fit > 0.95 && (18..=19).contains(&w.period) && w.peak > 14000.0 && w.peak <= 15000.0)));
        assert_eq!(spans(r"@super @super:wave{period>=18f,period<=19f,fit>0.95} \{sample}", &reading).len(), waves.units.len());
        assert_eq!(spans(r"@super @super:wave{peak>-1dB} \{sample}", &reading).len(), 0, "the mix of 20000 and 10000 peaks at 15000");
        assert_eq!(spans(r"@super @super:wave{peak>=0.45fs,rms>0.3fs} \{sample}", &reading).len(), waves.units.len());
        let over = read(&bytes, &parse("samples{channels=1,rate=8000}").expect("parses")).expect("reads");
        let layout = over.samples().expect("a layout");
        assert_eq!((layout.form, layout.channels.get(), layout.rate), (SampleForm::S16LE, 1, Some(8000)));
        // Read as mono, the two channels interleave into one stream of twice
        // the frames, so a cycle is 36 or 37 frames: 220 Hz at 8000 Hz.
        // The interleaved stream has equal frames here and there, each a
        // steady run of its own that `@super` opens inside a wave, so the
        // waves are counted by their tokens.
        let in_waves: usize = whole(&over).layers[0].units.iter().map(|u| (u.end - u.start) / 2).sum();
        assert_eq!(spans(r"@super:wave{period>=200Hz,period<=240Hz} \{sample}", &over).len(), in_waves);
        assert_eq!(spans(r"@super:wave{len<5ms,len>=4ms} \{sample}", &over).len(), in_waves);
        assert_eq!(spans(r"@super:wave{period<200Hz} \{sample}", &over).len(), 0);
        let explicit = read(&bytes[..100], &parse("samples{bits=8,channels=2,unsigned}").expect("parses")).expect("reads");
        assert_eq!(explicit.samples().expect("a layout").form.label(), "u8");
        assert_eq!(held(&explicit), Some(100));
        // Three bytes past the last frame are not a position.
        let ragged = read(&bytes[..103], &parse("samples{bits=16,channels=2}").expect("parses")).expect("reads");
        assert_eq!(held(&ragged), Some(50));
        let text = read(b"plain text of no layout", &parse("samples").expect("parses")).expect_err("no layout");
        assert_eq!(text.kind(), crate::spill::ReadErrorKind::Invalid);
        assert!(text.to_string().contains("samples: no layout: the bytes do not read as PCM"), "{text}");
        let bad = read(&bytes, &parse("samples{bits=12,channels=1}").expect("parses")).expect_err("no form");
        assert_eq!(bad.kind(), crate::spill::ReadErrorKind::Invalid);
        assert!(bad.to_string().contains("bits=12"), "{bad}");
    }

    /// The byte spans `pattern` matches over `reading`.
    fn spans(pattern: &str, reading: &crate::lens::Reading) -> Vec<(usize, usize)> {
        let p = crate::parse(pattern).unwrap_or_else(|e| panic!("{pattern}: {}", e.msg));
        crate::engine::scan_reading(&p, reading)
            .unwrap_or_else(|e| panic!("{pattern}: {e}"))
            .iter()
            .map(|s| (s.start(), s.end()))
            .collect()
    }

    #[test]
    fn a_pattern_reads_samples_by_value_channel_time_and_run() {
        // At 8000 Hz, stereo: 300 silent frames, 100 frames climbing from
        // +1000 on the left and -1000 on the right by ten a frame, 300 silent
        // frames. A frame is four bytes.
        let mut v: Vec<i16> = Vec::new();
        v.extend(std::iter::repeat_n([0, 0], 300).flatten());
        v.extend((0..100i16).flat_map(|i| [1000 + 10 * i, -1000 - 10 * i]));
        v.extend(std::iter::repeat_n([0, 0], 300).flatten());
        let wav = wav_of(2, 8000, &s16(&v));
        let reading = read(&wav, &parse("wav samples").expect("parses")).expect("reads");
        assert_eq!(spans(r"\{sample}{>500}", &reading).len(), 100);
        assert_eq!(spans(r"\{sample}{<-500}", &reading).len(), 100, "a signed value, not a relative magnitude");
        assert_eq!(spans(r"\{sample}{ch=1,abs>500}", &reading).len(), 100);
        assert_eq!(spans(r"\{sample}{ch=0,<0}", &reading).len(), 0);
        // A span counts samples: the climb is samples 600 to 800.
        assert_eq!(spans(r"\{sample}{abs>500}+", &reading), [(600, 800)]);
        // 1000 of 32768 is -30.3 dB and 0.0305 of full scale; -25 dB is 1843,
        // which the last fifteen frames clear; a zero amplitude is below
        // every level.
        assert_eq!(spans(r"\{sample}{abs>-32dB}", &reading).len(), 200);
        assert_eq!(spans(r"\{sample}{abs>-25dB}", &reading).len(), 30);
        assert_eq!(spans(r"\{sample}{abs<-32dB}", &reading).len(), 1200);
        assert_eq!(spans(r"\{sample}{abs>0.02fs}+", &reading), [(600, 800)]);
        assert_eq!(spans(r"\{sample}{<-0.02fs}", &reading).len(), 100);
        // A frame opens on the left channel.
        let frames = spans(r"@frame \{sample}{>0} \{sample}{<0}", &reading);
        assert_eq!((frames.len(), frames[0]), (100, (600, 602)));
        assert_eq!(spans(r"@frame \{sample}{<0} \{sample}{>0}", &reading).len(), 0);
        // Time: frame 300 is 0.0375 s.
        assert_eq!(spans(r"\{sample}{t<0.0375s}", &reading).len(), 600);
        assert_eq!(spans(r"\{sample}{t>=37.5ms,t<50ms}", &reading).len(), 200);
        assert_eq!(spans(r"\{sample}{t>=300f,t<400f}", &reading).len(), 200);
        // Runs: both silences are 300 frames, 0.0375 s.
        assert_eq!(spans(r"@super:silence \{sample}", &reading).len(), 1200);
        assert_eq!(spans(r"@super @super:silence{>=300f} \{sample}", &reading).len(), 2);
        assert_eq!(spans(r"@super @super:silence{>=37.5ms,<40ms} \{sample}", &reading).len(), 2);
        assert_eq!(spans(r"@super:silence{>0.04s} \{sample}", &reading).len(), 0);
        assert_eq!(spans(r"(@super:moving \{sample})+", &reading), [(600, 800)]);
        assert_eq!(spans(r"(@super:moving{=100f} \{sample})+", &reading), [(600, 800)]);
        // Registers bind samples as any other token, their spans counting
        // samples.
        let p = crate::parse(r"@frame \{sample}{>0}:l \{sample}{<0}:r").expect("parses");
        let found = crate::engine::scan_reading(&p, &reading).expect("scans");
        let matches = crate::engine::captures_reading(&p, &reading, &found).expect("captures");
        assert_eq!(matches.len(), 100);
        let bound = |name: &str| matches[0].group_span(name).map(|s| (s.start(), s.end()));
        assert_eq!((bound("l"), bound("r")), (Some((600, 601)), Some((601, 602))));
        let atoms = reading.atoms().expect("the samples cut keeps its layout");
        assert_eq!((atoms.value(600), atoms.value(601)), (1000, -1000));
        assert_eq!(reading.source_span(600, 601), (44 + 1200, 44 + 1202), "a sample's own two bytes after the header");
        // A reading that is not a sample stream refuses what reads a layout, and
        // one with no rate refuses seconds.
        let text = read(b"plain words here", &parse("standard").expect("parses")).expect("reads");
        let frame = crate::parse(r"@frame \{sample}").expect("parses");
        assert_eq!(
            crate::engine::scan_reading(&frame, &text).expect_err("no layout"),
            "the pattern is for sound, and the input was read as text; to read such a file, use the lens samples"
        );
        assert_eq!(spans(r"\{sample}", &text), [] as [(usize, usize); 0], "a sample atom matches nowhere over text");
        let headerless = read(&s16(&v), &parse("samples{bits=16,channels=2}").expect("parses")).expect("reads");
        assert_eq!(spans(r"\{sample}{t>=300f,abs>500}", &headerless).len(), 200);
        let seconds = crate::parse(r"\{sample}{t>1s}").expect("parses");
        assert!(crate::engine::scan_reading(&seconds, &headerless).expect_err("no rate").contains("no sample rate"));
        let run = crate::parse(r"@super:silence{>1s} \{sample}").expect("parses");
        assert!(crate::engine::scan_reading(&run, &headerless).expect_err("no rate").contains("no sample rate"));
        // The headerless layout has no rate, so a silence is 1103 frames and
        // 300 silent frames read as steady.
        assert_eq!(spans(r"@super @super:steady \{sample}", &headerless).len(), 2);
    }

    #[test]
    fn the_sample_predicates_and_anchors_parse_and_refuse_as_written() {
        for (pattern, says) in [
            (r"\{sample}{t>1}", "write the unit"),
            (r"\{sample}{t>-1s}", "is not a time"),
            (r"\{sample}{>1x}", "is not a level"),
            (r"\{sample}{in:@levels.txt}", "no field `in` on this kind; its fields are value, abs, ch, t"),
            (r"@super:silence{1s}", "a field, an ordering and a value"),
            (r"@super:silence{>1px}", "takes no pixels"),
            (r"@super:silence{period>1}", "no field `period` on a silence"),
            (r"@super:call{>1s}", "takes no condition"),
            (r"@super:tone", "unknown supertoken role"),
        ] {
            let err = crate::parse(pattern).expect_err(pattern).msg;
            assert!(err.contains(says), "{pattern}: {err}");
        }
        assert!(crate::parse(r"\{sample}{mag>3}").is_ok(), "mag names the magnitude axis");
        assert!(crate::parse(r"@frame \{sample}{abs>=-6dB,ch=0,t<2.5s}").is_ok());
        assert!(crate::parse(r"@super:clip{>=2f,<1s} \{sample}").is_ok());
        assert!(crate::parse(r"@super:silence{>1103} \{sample}").is_ok(), "a bare number is frames");
        assert!(crate::parse(r"@super:wave{period>=100f,period<=1s,peak>-6dB,rms>0.1fs,fit>0.9,len>2} \{sample}").is_ok());
    }

    #[test]
    fn a_wav_of_another_encoding_is_not_cut_as_samples_by_detection() {
        // The format tag 0x55 is MP3 inside a WAV: the wav lens reads the
        // data chunk, and no samples cut follows it.
        let mut wav = wav_of(1, 8000, &[1, 2, 3, 4, 5, 6, 7, 8]);
        wav[20] = 0x55;
        let reading = read(&wav, &parse("detect").expect("parses")).expect("reads");
        assert_eq!(reading.path, ["wav", "standard"]);
        assert!(reading.layout.is_none());
    }

    #[test]
    fn waves_are_cycles_of_the_frame_mean_gated_by_the_silence_floor() {
        // At 8000 Hz: 100 frames of noise within the floor, a 400 Hz sine
        // of 20 frames a cycle for 10 cycles, then 100 silent frames; the
        // noise crosses zero at every frame and makes no wave.
        let mut v: Vec<i16> = (0..100).map(|i| if i % 2 == 0 { 10 } else { -10 }).collect();
        for k in 0..200 {
            v.push((12000.0 * (f64::from(k) * 2.0 * std::f64::consts::PI / 20.0).sin()).round() as i16);
        }
        v.extend(std::iter::repeat_n(0, 100));
        let reading = read(&wav_of(1, 8000, &s16(&v)), &parse("wav samples").expect("parses")).expect("reads");
        let view = whole(&reading);
        let waves = view.layers.iter().find(|l| l.name == "waves").expect("a waves layer");
        assert_eq!(waves.units.len(), 10, "the noise moves the first cycle's start to the sine's first crossing");
        for (u, f) in waves.units.iter().zip(waves.folds.iter(&view.bytes)) {
            assert_eq!(u.end - u.start, 40, "20 frames of 2 bytes");
            let UnitFold::Wave(w) = f else { panic!("a wave fold") };
            assert_eq!(w.period, 20);
            assert!((w.peak - 12000.0).abs() < 1.0, "{}", w.peak);
            assert!((w.rms - 12000.0 / 2f64.sqrt()).abs() < 50.0, "{}", w.rms);
            assert!(w.fit > 0.999, "{}", w.fit);
        }
        assert_eq!(spans(r"@super @super:wave{period=20f} \{sample}", &reading).len(), 10);
        assert_eq!(spans(r"@super @super:wave{period=400Hz} \{sample}", &reading).len(), 10);
        assert_eq!(spans(r"@super @super:wave{period=2.5ms,fit>0.99} \{sample}", &reading).len(), 10);
        assert_eq!(spans(r"@super @super:wave{peak>-9dB,peak<-8dB} \{sample}", &reading).len(), 10, "12000 of 32768 is -8.7 dB");
        assert_eq!(spans(r"@super:wave{rms<0.25fs} \{sample}", &reading).len(), 0, "the rms is 0.259 of full scale");
        assert_eq!(spans(r"(@super:wave \{sample})+", &reading), [(100, 300)], "the waves cover the sine from its first crossing to its last");
        // The runs partition is unchanged beneath the waves: one moving run
        // contains the noise and the sine, and `@super` opens at each wave too.
        assert_eq!(spans(r"(@super:moving \{sample})+", &reading).len(), 1);
        assert_eq!(spans(r"@super \{sample}", &reading).len(), 12, "the moving run, ten waves and the silence");
    }
}

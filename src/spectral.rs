//! The spectral axis: TREX's temporal substrate.
//!
//! The byte grain (`crate::lexer`) and the token grain (`crate::engine`)
//! are both *segmentation* scales - they answer "where are the
//! boundaries?" and differ only in how finely the stream is cut. This
//! module adds a third, perpendicular scale that answers a different
//! question: "what is the temporal character of the stream *at this
//! position*, independent of any cut?"
//!
//! A spectral frame is one vector per position, read four ways at once:
//!
//! - **texture / time** - a bank of leaky integrators
//!   `x[t] = a*x[t-1] + (1-a)*u[t]` over byte-class indicators. Each
//!   decay `a` is one pole of a low-pass filter (a frequency band) and,
//!   equivalently, a clock with time-constant `tau = -1/ln a` (recency).
//!   Texture and time are the same numbers read two ways.
//! - **information density** - a rolling Shannon entropy band that
//!   separates compressed / packed / random regions from plain text.
//! - **periodicity** - a bounded autocorrelation that finds the dominant
//!   byte-period of the neighborhood (CSV row width, fixed-width
//!   records, base64 phase) with no delimiter knowledge.
//! - **novelty** - a rolling k-gram surprise band that flags repeated
//!   template / boilerplate against genuinely new content.
//!
//! On top of the per-position frame is an online **change-point**
//! detector: it records the byte offsets where the temporal signature
//! jumps. Those boundaries are "BPE with time" - a dictionary-free,
//! one-pass, scale-free segmentation that cuts where the stream's own
//! dynamics change rather than where a learned merge table says.
//!
//! Everything is what a single causal forward pass reads, so the reader
//! composes with streaming and carries an honest arrow of time (the state at
//! position `t` is exactly the decayed past available at `t`). A long input is
//! walked in runs across the cores, and the field is that pass's bit for bit.
//!
//! Documented in `wiki/content/docs/reference/axes/spectral.md`.

use crate::profile::UnitSum;

/// Number of byte classes in the filterbank one-hot input.
pub const N_CLASSES: usize = 5;
/// Number of decay clocks in the filterbank.
pub const N_DECAYS: usize = 5;
/// Filterbank dimension: one EMA per (decay, class).
pub const N_BANDS: usize = N_CLASSES * N_DECAYS;

/// Time-constants of the filterbank clocks, in bytes, pow2-spaced from
/// byte-local to block scale. `a_d = exp(-1/tau_d)`.
pub const TAUS: [f32; N_DECAYS] = [2.0, 8.0, 32.0, 128.0, 512.0];

/// The class a byte contributes to the filterbank's `u[t]` read on its own:
/// digit 0, letter or underscore 1, whitespace 2, other printable ASCII 3,
/// and 4 for a control byte or any byte at or above `0x80`.
///
/// Exactly one class per byte, so the one-hot input keeps each band a
/// bounded leaky average in `[0, 1]`. The filterbank reads its input as
/// UTF-8: a byte of a well-formed multi-byte character takes the class of
/// the character ([`char_class`]) rather than 4.
#[must_use]
pub const fn classify(b: u8) -> usize {
    if b.is_ascii_digit() {
        0
    } else if b == b'_' || b.is_ascii_alphabetic() {
        1
    } else if b.is_ascii_whitespace() {
        2
    } else if b.is_ascii_graphic() {
        3
    } else {
        4
    }
}

/// The class every byte of a character outside ASCII contributes: a letter
/// or a combining mark 1, a numeral 0, whitespace 2, anything else 3.
#[must_use]
pub fn char_class(ch: char) -> usize {
    let combining = matches!(ch as u32, 0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F);
    if ch.is_alphabetic() || combining {
        1
    } else if ch.is_numeric() {
        0
    } else if ch.is_whitespace() {
        2
    } else {
        3
    }
}

/// Each byte of `input` as a symbol over the classes, for a reader that
/// counts symbols rather than injecting them: an ASCII byte its class by
/// `ascii`, every byte of a letter outside ASCII the letter class, the first
/// byte of any other character outside ASCII its [`char_class`] and its other
/// bytes [`N_CLASSES`], a code past the alphabet the readers skip, so such a
/// character counts once; a byte not part of a well-formed character is
/// class 4.
pub(crate) fn class_symbols(input: &[u8], ascii: impl Fn(u8) -> usize) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::with_capacity(input.len());
    for chunk in input.utf8_chunks() {
        for ch in chunk.valid().chars() {
            let k = ch.len_utf8();
            if k == 1 {
                out.push(ascii(ch as u8) as u32);
                continue;
            }
            let c = char_class(ch) as u32;
            if c == 1 {
                out.extend(std::iter::repeat_n(1, k));
            } else {
                out.push(c);
                out.extend(std::iter::repeat_n(N_CLASSES as u32, k - 1));
            }
        }
        out.extend(std::iter::repeat_n(4, chunk.invalid().len()));
    }
    out
}

/// `count` bytes of one class, the newest of which arrived `age` bytes
/// before the current byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Release {
    class: usize,
    count: usize,
    age: usize,
}

/// A byte stream's classes read as UTF-8 and released in arrival order: the
/// bytes of a multi-byte character are held until it completes and then take
/// its class together, and bytes that cannot complete a well-formed
/// character are class 4. Nothing is released before it has arrived.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Utf8Classes {
    held: [u8; 4],
    len: u8,
    need: u8,
}

impl Utf8Classes {
    /// Whether no character is part-way through.
    fn idle(&self) -> bool {
        self.len == 0
    }

    /// The held bytes, as class 4, aged from the byte before this one.
    fn abandon(&mut self) -> Option<Release> {
        let count = usize::from(self.len);
        self.len = 0;
        self.need = 0;
        (count > 0).then_some(Release { class: 4, count, age: 1 })
    }

    /// What byte `b` releases: first any held bytes it shows cannot complete
    /// a character, then itself or the character it completes.
    fn push(&mut self, b: u8) -> [Option<Release>; 2] {
        match b {
            0x80..=0xBF if self.len > 0 => {
                self.held[usize::from(self.len)] = b;
                self.len += 1;
                if self.len < self.need {
                    return [None, None];
                }
                let count = usize::from(self.len);
                let class = std::str::from_utf8(&self.held[..count])
                    .ok()
                    .and_then(|s| s.chars().next())
                    .map_or(4, char_class);
                self.len = 0;
                self.need = 0;
                [Some(Release { class, count, age: 0 }), None]
            }
            0xC2..=0xF4 => {
                let abandoned = self.abandon();
                self.held[0] = b;
                self.len = 1;
                self.need = match b {
                    0xC2..=0xDF => 2,
                    0xE0..=0xEF => 3,
                    _ => 4,
                };
                [abandoned, None]
            }
            _ => {
                let abandoned = self.abandon();
                let class = if b < 0x80 { classify(b) } else { 4 };
                [abandoned, Some(Release { class, count: 1, age: 0 })]
            }
        }
    }

    /// The held bytes of a character the input ends inside, as class 4, the
    /// newest being the last byte: what the walk's own reader releases at the
    /// input's end, read here by the tests that hold the walk to it.
    #[cfg(test)]
    fn finish(&mut self) -> Option<Release> {
        self.abandon().map(|r| Release { age: 0, ..r })
    }
}

/// A coarse texture class read from a frame's band mixture and entropy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Texture {
    /// Alphabetic-dominated, low punctuation - natural-language prose.
    Prose,
    /// High punctuation / symbol energy alongside identifiers - code.
    Code,
    /// Mixed single-character symbols and digits - mathematics.
    Math,
    /// High entropy for the share of multi-byte characters it holds, or many
    /// bytes not part of a well-formed character - compressed / packed / binary.
    Data,
    /// No class dominates.
    Mixed,
}

impl Texture {
    /// A short, stable label.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Texture::Prose => "prose",
            Texture::Code => "code",
            Texture::Math => "math",
            Texture::Data => "data",
            Texture::Mixed => "mixed",
        }
    }
}

/// One position's spectral reading.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpectralFrame {
    /// Filterbank EMA: `bands[d * N_CLASSES + c]` is decay `d` x class `c`,
    /// each in `[0, 1]` (fraction of recent bytes in class `c` at
    /// timescale `tau_d`).
    pub bands: [f32; N_BANDS],
    /// Rolling Shannon entropy of the local window, normalized to `[0, 1]`.
    pub entropy: f32,
    /// Dominant byte-period of the neighborhood (`0` = none detected).
    pub period: u16,
    /// Normalized autocorrelation peak height `[0, 1]`.
    pub period_strength: f32,
    /// k-gram surprise `[0, 1]` (`1` = first sighting in window).
    pub novelty: f32,
    /// The share of recent bytes inside well-formed multi-byte UTF-8
    /// characters, at the medium clock `[0, 1]`, which the texture readings'
    /// entropy gates rise with.
    pub(crate) wide: f32,
}

impl SpectralFrame {
    /// The class mixture at the medium clock (decay index 2), the band
    /// most representative of word / line-scale texture.
    #[must_use]
    pub fn texture_mix(&self) -> [f32; N_CLASSES] {
        let base = 2 * N_CLASSES;
        let mut out = [0.0f32; N_CLASSES];
        out.copy_from_slice(&self.bands[base..base + N_CLASSES]);
        out
    }
}

/// Knobs for the reader. `Default` is tuned for general text + binary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpectralConfig {
    /// Frame sampling stride: `frames[j]` summarizes bytes up to
    /// `(j + 1) * hop - 1`.
    pub hop: usize,
    /// Rolling entropy window, in bytes.
    pub entropy_window: usize,
    /// Autocorrelation window, in bytes.
    pub period_window: usize,
    /// Largest lag (period) the autocorrelation searches.
    pub max_lag: usize,
    /// Baseline stride between autocorrelation evaluations (raised
    /// adaptively for large inputs to bound total periodicity work).
    pub period_hop: usize,
    /// k-gram size for the novelty band.
    pub ngram: usize,
    /// Sliding window for novelty, in k-grams.
    pub novelty_window: usize,
    /// Change-point sensitivity: a boundary needs `dist > mean + k*mad`.
    pub cp_threshold: f32,
    /// How close to the mean the change-point threshold may be, as a fraction
    /// of the mean. The spread is the reader's own estimate of how noisy the
    /// divergence is, and a divergence that is constant rather than noisy
    /// drives it to zero, which puts the threshold on the signal. A floor is a
    /// share of the mean, so it holds at any scale and carries no constant
    /// tied to the data. At zero the threshold is `mean + k*mad` whatever the
    /// spread.
    pub cp_floor: f32,
    /// Minimum bytes between two recorded change-points.
    pub cp_min_gap: usize,
}

impl Default for SpectralConfig {
    fn default() -> Self {
        Self {
            hop: 16,
            entropy_window: 64,
            period_window: 512,
            max_lag: 128,
            period_hop: 64,
            ngram: 4,
            novelty_window: 4096,
            cp_threshold: 4.0,
            cp_floor: 0.05,
            cp_min_gap: 4,
        }
    }
}

/// The spectral side table: a byte-offset-keyed reading of the whole
/// input. Orthogonal to the token stream - bytes, subtokens, and tokens
/// all query it the same way via [`SpectralField::signature`].
#[derive(Clone, Debug, Default)]
pub struct SpectralField {
    /// Input byte length.
    pub len: usize,
    /// Frame sampling stride (see [`SpectralConfig::hop`]).
    pub hop: usize,
    /// Downsampled frames; `frames[j]` summarizes bytes up to
    /// `min((j + 1) * hop - 1, len - 1)`.
    pub frames: Vec<SpectralFrame>,
    /// Change-point byte offsets, ascending (the spectral subtoken cuts).
    pub boundaries: Vec<usize>,
    /// Which readings this field carries. One it does not carry holds the zero
    /// its frame started at, which is indistinguishable from a genuine zero,
    /// so a reader asserts against this rather than trusting that the field it
    /// was handed is a whole one.
    pub needs: Needs,
}

impl Default for Needs {
    /// Every reading, so a field built from a default carries all of them.
    fn default() -> Needs {
        Needs::all()
    }
}

impl SpectralField {
    /// Panic in a debug build where this field lacks a reading the caller is
    /// about to take.
    ///
    /// A field answers a reading it does not carry with zero, and zero is a
    /// value every reading can genuinely have, so nothing downstream can tell
    /// the two apart. This is what makes that a test failure rather than a
    /// wrong answer.
    pub fn assert_carries(&self, want: Needs, who: &str) {
        debug_assert!(
            !(want.entropy && !self.needs.entropy)
                && !(want.period && !self.needs.period)
                && !(want.bands && !self.needs.bands)
                && !(want.onset && !self.needs.onset)
                && !(want.novelty && !self.needs.novelty),
            "{who} reads {want:?} from a field built for {:?}",
            self.needs
        );
    }

    /// The frame index covering byte offset `byte`.
    fn idx_of(&self, byte: usize) -> usize {
        if self.frames.is_empty() {
            return 0;
        }
        (byte / self.hop.max(1)).min(self.frames.len() - 1)
    }

    /// The frame whose window covers `byte` (nearest sampled frame).
    #[must_use]
    pub fn frame_at(&self, byte: usize) -> SpectralFrame {
        if self.frames.is_empty() {
            return SpectralFrame::default();
        }
        self.frames[self.idx_of(byte)]
    }

    /// The pooled spectral signature of the span `[start, end)`: the mean
    /// of the covered frames' bands / entropy / novelty, with the period
    /// taken from the strongest-periodicity frame in the span.
    ///
    /// The entropy and the novelty run from 0 to 1 and are summed in fixed point
    /// at [`UNIT_PLACES`](crate::profile::UNIT_PLACES), so their means are the
    /// same however the frames are grouped. The bands and the share of wide
    /// characters are `f32` sums in frame order, which no reading joins. A span
    /// inside one frame reads that frame: a frame's entropy and novelty are held
    /// exactly.
    #[must_use]
    pub fn signature(&self, start: usize, end: usize) -> SpectralFrame {
        if self.frames.is_empty() || end <= start {
            return SpectralFrame::default();
        }
        let lo = self.idx_of(start);
        let hi = self.idx_of(end.saturating_sub(1));
        if lo == hi {
            return self.frames[lo];
        }
        let (mut entropy, mut novelty) = (UnitSum::default(), UnitSum::default());
        let mut acc = SpectralFrame::default();
        let mut best_strength = -1.0f32;
        for f in &self.frames[lo..=hi] {
            for (a, b) in acc.bands.iter_mut().zip(f.bands.iter()) {
                *a += *b;
            }
            entropy.add(f.entropy);
            novelty.add(f.novelty);
            acc.wide += f.wide;
            if f.period_strength > best_strength {
                best_strength = f.period_strength;
                acc.period = f.period;
                acc.period_strength = f.period_strength;
            }
        }
        let frames = (hi - lo + 1) as f32;
        for a in &mut acc.bands {
            *a /= frames;
        }
        acc.wide /= frames;
        acc.entropy = (entropy.value() / f64::from(frames)) as f32;
        acc.novelty = (novelty.value() / f64::from(frames)) as f32;
        acc
    }

    /// The mean entropy of the span `[start, end)` and the period of its
    /// strongest-periodicity frame with that frame's strength: the readings of
    /// [`SpectralField::signature`] a span's spectral profile carries, without
    /// pooling the bands.
    #[must_use]
    pub fn entropy_and_period(&self, start: usize, end: usize) -> (f32, u16, f32) {
        if self.frames.is_empty() || end <= start {
            return (0.0, 0, 0.0);
        }
        let lo = self.idx_of(start);
        let hi = self.idx_of(end.saturating_sub(1));
        if lo == hi {
            let f = &self.frames[lo];
            return (f.entropy, f.period, f.period_strength);
        }
        let mut entropy = UnitSum::default();
        let (mut period, mut period_strength) = (0u16, 0.0f32);
        let mut best_strength = -1.0f32;
        for f in &self.frames[lo..=hi] {
            entropy.add(f.entropy);
            if f.period_strength > best_strength {
                best_strength = f.period_strength;
                period = f.period;
                period_strength = f.period_strength;
            }
        }
        ((entropy.value() / (hi - lo + 1) as f64) as f32, period, period_strength)
    }

    /// Whether a change-point is within `tol` bytes of `byte`: the first
    /// change-point at or past `byte - tol`, found by binary search over the
    /// ascending offsets, is the only one that can.
    #[must_use]
    pub fn boundary_near(&self, byte: usize, tol: usize) -> bool {
        let i = self.boundaries.partition_point(|&b| b.saturating_add(tol) < byte);
        self.boundaries.get(i).is_some_and(|&b| b <= byte.saturating_add(tol))
    }

    /// Whether any change-point is inside the half-open span `[start, end)`:
    /// the first change-point at or past `start`, found by binary search over
    /// the ascending offsets, is the only one that can.
    #[must_use]
    pub fn boundary_in(&self, start: usize, end: usize) -> bool {
        let i = self.boundaries.partition_point(|&b| b < start);
        self.boundaries.get(i).is_some_and(|&b| b < end)
    }
}

/// Whether `f`'s entropy clears `gate` raised toward one by the frame's
/// share of bytes inside well-formed multi-byte characters, whose bytes
/// carry more entropy than the text they spell.
fn over_entropy_gate(f: &SpectralFrame, gate: f32) -> bool {
    f.entropy > gate + (1.0 - gate) * f.wide
}

/// The texture class of a frame, from its band mixture and entropy.
#[must_use]
pub fn texture_of(f: &SpectralFrame) -> Texture {
    let m = f.texture_mix();
    let (digit, alpha, _space, punct, high) = (m[0], m[1], m[2], m[3], m[4]);
    if over_entropy_gate(f, 0.85) || high > 0.30 {
        return Texture::Data;
    }
    let total = digit + alpha + punct + high + m[2] + 1e-6;
    let punct_frac = punct / total;
    let alpha_frac = alpha / total;
    let digit_frac = digit / total;
    if alpha_frac > 0.55 && punct_frac < 0.12 {
        Texture::Prose
    } else if punct_frac > 0.20 && alpha_frac > 0.12 {
        Texture::Code
    } else if punct_frac > 0.12 && digit_frac > 0.10 {
        Texture::Math
    } else {
        Texture::Mixed
    }
}

/// Code-tuned texture - a fork of [`texture_of`] for the construct/POS layer.
/// The generic classifier is built for the {prose, code, math, data} split and
/// reads alpha-heavy base64 as `Prose`; the code layer needs {code, blob,
/// prose, numeric}, where a packed / base64 / hex run is `Blob` (a lower 0.78
/// entropy gate, raised like the generic one by the share of multi-byte
/// characters) and a digit-dense span is `Numeric`.
/// This is the byte-region signal the grammar-free construct tagger folds into
/// its context-key so the same surface shape resolves differently inside a
/// comment / string / blob than it does in live code.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CodeTexture {
    /// Punctuation-bearing live code.
    Code,
    /// Packed / base64 / hex / binary run (an opaque literal body).
    Blob,
    /// Alpha-dominant, low-punctuation prose - a comment or a natural-language
    /// string literal.
    Prose,
    /// Digit-dominant - a numeric literal run.
    Numeric,
    /// None of the above decisively.
    Mixed,
}

impl CodeTexture {
    /// A one-char context-key suffix for the decisively non-code textures, or
    /// `None` for `Code` / `Mixed` so the bulk of code keys stay byte-identical
    /// and the corpus does not re-key (only comment / string / blob / numeric
    /// regions earn a distinct key). `b` blob, `p` prose, `n` numeric.
    #[must_use]
    pub fn key_suffix(self) -> Option<char> {
        match self {
            CodeTexture::Code | CodeTexture::Mixed => None,
            CodeTexture::Blob => Some('b'),
            CodeTexture::Prose => Some('p'),
            CodeTexture::Numeric => Some('n'),
        }
    }
}

/// Classify a frame into a code-relevant texture (see [`CodeTexture`]).
#[must_use]
pub fn code_texture(f: &SpectralFrame) -> CodeTexture {
    let m = f.texture_mix();
    let (digit, alpha, _space, punct, high) = (m[0], m[1], m[2], m[3], m[4]);
    // Blob first: a packed / base64 / hex / binary run. The generic 0.85 gate
    // misses base64 (~0.83, alpha-heavy); the code gate is 0.78 plus the path
    // for bytes not part of a well-formed character, which is true binary.
    if over_entropy_gate(f, 0.78) || high > 0.30 {
        return CodeTexture::Blob;
    }
    let total = digit + alpha + punct + high + m[2] + 1e-6;
    let punct_frac = punct / total;
    let alpha_frac = alpha / total;
    let digit_frac = digit / total;
    if digit_frac > 0.45 && alpha_frac < 0.30 {
        CodeTexture::Numeric
    } else if alpha_frac > 0.60 && punct_frac < 0.08 {
        CodeTexture::Prose
    } else if punct_frac > 0.15 {
        CodeTexture::Code
    } else {
        CodeTexture::Mixed
    }
}

/// The `c * log2(c)` table, resolved once: the per-bin term of a windowed
/// entropy sum for every count up to the table's length, each entry computed
/// by the same formula [`log_term`] falls back to past it. Counts are bounded
/// by the entropy window (64 by default; the period windows are hundreds),
/// so the table covers the whole working domain. A caller inside a per-byte
/// loop takes this before the loop instead of running [`log_term`]'s cell
/// check on every lookup.
pub(crate) fn log_table() -> &'static [f64] {
    const N: usize = 4096;
    static LUT: crate::set_once::SetOnce<Vec<f64>> = crate::set_once::SetOnce::new();
    LUT.get_or_build(|| {
        (0..N as u32).map(|c| if c > 1 { f64::from(c) * f64::from(c).log2() } else { 0.0 }).collect()
    })
}

/// The scale of the fixed-point `c * log2(c)` table: one unit is `2^-32`.
///
/// A sliding entropy sum is four of these terms in and out per position, and
/// as floating-point adds they are one dependency chain - each add waits on
/// the last, so the position's cost is four add latencies whatever else the
/// core could overlap. As integers the two in-terms and the two out-terms
/// fold to one delta off the chain, the chain is a single integer add, and
/// the sum is exact at every position rather than drifting with the order the
/// terms happened to arrive in. The scale keeps sixteen bits of headroom
/// above the largest window sum the readers use (`4096 * 12 * 2^32 < 2^48`).
pub(crate) const FIXED_LOG_SCALE: f64 = 4_294_967_296.0;

/// `c * log2(c)` in units of [`FIXED_LOG_SCALE`], one table for every sliding
/// entropy reader.
pub(crate) fn fixed_log_table() -> &'static [i64] {
    const N: usize = 4096;
    static LUT: crate::set_once::SetOnce<Vec<i64>> = crate::set_once::SetOnce::new();
    LUT.get_or_build(|| (0..N as u32).map(fixed_term_computed).collect())
}

/// `term(c + 1) - term(c)` in units of [`FIXED_LOG_SCALE`]: what a count
/// going from `c` to `c + 1` adds to a window's sum, one lookup where the
/// difference of two terms is two.
pub(crate) fn fixed_log_delta_table() -> &'static [i64] {
    const N: usize = 4096;
    static LUT: crate::set_once::SetOnce<Vec<i64>> = crate::set_once::SetOnce::new();
    LUT.get_or_build(|| (0..N as u32).map(|c| fixed_term_computed(c + 1) - fixed_term_computed(c)).collect())
}

/// One fixed-point term from an already-resolved table, computed past its
/// end.
///
/// The table holds a few thousand entries, so it serves a count that a window
/// bounds by sliding, and not one that only ever rises. `observation`'s
/// vantages add and remove over a window of 32 and never leave it; `seam`'s
/// follower counts accumulate over the whole input, and over 7.34 MB of
/// source they reach about 48000, so 95.1% of such calls would be past the
/// end and compute a `log2`, nineteen million of them. A caller whose counts
/// are unbounded is asking this for a logarithm, whatever the table suggests.
#[inline]
pub(crate) fn fixed_term(lut: &[i64], c: u32) -> i64 {
    if let Some(&v) = lut.get(c as usize) {
        return v;
    }
    fixed_term_computed(c)
}

fn fixed_term_computed(c: u32) -> i64 {
    if c > 1 {
        let cf = f64::from(c);
        (cf * cf.log2() * FIXED_LOG_SCALE).round() as i64
    } else {
        0
    }
}

/// `c * log2(c)`, the term a count of `c` adds to an entropy sum: read from a
/// table for the counts it covers and computed past them, and zero for a
/// count of zero or one.
#[inline]
pub fn log_term(c: u32) -> f64 {
    let lut = log_table();
    if let Some(&v) = lut.get(c as usize) {
        return v;
    }
    if c > 1 {
        let cf = f64::from(c);
        cf * cf.log2()
    } else {
        0.0
    }
}

/// A sliding centered autocorrelation over a fixed-width window.
///
/// The frame loop advances the window by a fixed hop, so consecutive
/// evaluations share all but the hop: at the production settings a 512-byte
/// window moving 64 bytes repeats seven eighths of its work. This keeps the
/// raw cross-sums between calls and slides them, costing the hop rather than
/// the window.
///
/// The cross-sums are exact. A byte times a byte summed over a bounded window
/// is at most `255 * 255 * 512`, under `2^25`, so an `i32` holds it with
/// room to spare and adding the entering terms and subtracting the leaving
/// ones is exact arithmetic: no drift accumulates however long the stream
/// runs. A floating accumulator slid the same way would drift, which is what
/// makes the integer form the one worth having rather than merely the fast
/// one. The narrow lane is also what makes the slide vector work: sixteen
/// lags per 512-bit register.
///
/// The slide runs with the lag as the inner index. For one byte leaving or
/// entering, its products with every lag's partner are a contiguous run of
/// the input against a contiguous run of the sums, which is a vector
/// multiply-add; the other nesting made each lag a serial chain of scalar
/// products.
///
/// Centering does not block the slide once the sum is expanded. Writing
/// `sum (x[t+L] - m)(x[t] - m)` as `cross - m*(A + B) + (n - L)*m^2` leaves
/// only `cross` position-dependent; `A`, `B` and the mean come from prefix
/// sums in constant time, and `m` may move freely between windows.
struct PeriodScanner {
    win: usize,
    /// `cross[L - 2]` is `sum x[t] * x[t + L]` over the current window, for
    /// each lag `L` this scans.
    cross: Vec<i32>,
    /// `prefix[i]` is the sum of the `i` bytes from `base`, over the block of
    /// the input the windows read now; `prefix_sq` their squares. A window's
    /// sums are differences of two of them, the same integers whatever the
    /// block starts at, so the block holds `block` bytes' sums and not the
    /// whole input's.
    prefix: Vec<i64>,
    prefix_sq: Vec<i64>,
    /// Where in the input the block's sums start.
    base: usize,
    /// The bytes a block covers, a window at least.
    block: usize,
    /// Exclusive end of the window `cross` currently describes.
    at: Option<usize>,
}

/// The bytes the period scanner's sums cover at once: 64 KiB, whose sums are
/// 1 MiB, refilled from a window's start when a window passes the block's
/// end, so the windows' sums cost one pass over the input as a whole input's
/// sums did.
const PERIOD_BLOCK: usize = 1 << 16;

impl PeriodScanner {
    fn new(win: usize, max_lag: usize) -> Self {
        Self::with_block(win, max_lag, PERIOD_BLOCK)
    }

    fn with_block(win: usize, max_lag: usize, block: usize) -> Self {
        // The lags this scans, 2 to `hi`, matching [`dominant_period`].
        let hi = max_lag.min(win / 2);
        PeriodScanner {
            win,
            cross: vec![0; hi.saturating_sub(1)],
            prefix: Vec::new(),
            prefix_sq: Vec::new(),
            base: 0,
            block: block.max(win),
            at: None,
        }
    }

    /// The block's sums over `start..end` and on past `end` as far as the
    /// block reaches, made from `start` where the block held does not cover
    /// that window.
    fn cover(&mut self, input: &[u8], start: usize, end: usize) {
        if start >= self.base && end - self.base < self.prefix.len() {
            return;
        }
        let to = input.len().min(start.saturating_add(self.block)).max(end);
        self.base = start;
        self.prefix.clear();
        self.prefix_sq.clear();
        let (mut s, mut q) = (0i64, 0i64);
        self.prefix.push(0);
        self.prefix_sq.push(0);
        for &b in &input[start..to] {
            let v = i64::from(b);
            s += v;
            q += v * v;
            self.prefix.push(s);
            self.prefix_sq.push(q);
        }
    }

    /// Rebuild the cross-sums for the window ending at `end` from scratch:
    /// every left index of the window against its partners at every lag that
    /// stays inside the window, on registers.
    fn seed(&mut self, input: &[u8], end: usize) {
        crate::period_simd::seed_lagged(&mut self.cross, input, end - self.win, end);
        self.at = Some(end);
    }

    /// Slide the cross-sums forward to the window ending at `end`.
    fn advance(&mut self, input: &[u8], end: usize) {
        let Some(prev) = self.at else {
            self.seed(input, end);
            return;
        };
        let step = end - prev;
        // Past a whole window there is nothing left to reuse, and the two
        // correction ranges would overlap; seeding is then both cheaper and
        // simpler than a special case.
        if step >= self.win {
            self.seed(input, end);
            return;
        }
        // Terms whose left index leaves the window: the leaving byte against
        // its partner at every lag, a contiguous run to its right. Terms
        // whose right index enters at the far end: the entering byte against
        // its partner at every lag, a contiguous run to its left read
        // backward. Both on registers.
        crate::period_simd::slide_lagged(&mut self.cross, input, prev - self.win..end - self.win, prev..end);
        self.at = Some(end);
    }

    /// The dominant period of the window ending at `end`, and its strength.
    fn eval(&mut self, input: &[u8], end: usize) -> (u16, f32) {
        if self.win < 4 || end < self.win {
            return (0, 0.0);
        }
        self.advance(input, end);
        let start = end - self.win;
        self.cover(input, start, end);
        let (from, to) = (start - self.base, end - self.base);
        let n = self.win as f64;
        let total = (self.prefix[to] - self.prefix[from]) as f64;
        let m = total / n;
        let sumsq = (self.prefix_sq[to] - self.prefix_sq[from]) as f64;
        let denom = sumsq - n * m * m;
        if denom <= f64::EPSILON {
            return (0, 0.0);
        }
        // Each lag's sum over t of (x[t+lag] - m)(x[t] - m), expanded so only
        // the cross term depends on where the window is, over the variance:
        // the first lag of the greatest, searched on registers.
        let (best_lag, best) = crate::period_simd::strongest_lag(&self.cross, &self.prefix[from..=to], m, denom);
        let best = best as f32;
        if best < PERIOD_FLOOR { (0, best.max(0.0)) } else { (best_lag as u16, best) }
    }
}

/// Correlation a lag must reach to count as a period at all.
pub(crate) const PERIOD_FLOOR: f32 = 0.20;

/// Independent lane accumulators in the autocorrelation's inner loop.
///
/// Sixteen `f32` is one AVX-512 register and two AVX2 ones, so the wider
/// setting costs nothing where only AVX2 is available and uses the whole
/// register where 512 is. The count is a lane count rather than a tuning
/// constant: it is what the register holds.
const LANES: usize = 16;

/// The dominant period of a window by centered autocorrelation, and its
/// normalized strength. Returns `(0, _)` when no lag clears the floor.
pub fn dominant_period(win: &[u8], max_lag: usize) -> (u16, f32) {
    let n = win.len();
    if n < 4 {
        return (0, 0.0);
    }
    let mean = win.iter().map(|&b| f32::from(b)).sum::<f32>() / n as f32;
    // The window is centered once, so the autocorrelation below multiplies
    // precomputed deviations rather than converting and subtracting the mean
    // twice per (lag, t). Bit-exact: c[t] == f32(win[t]) - mean.
    let c: Vec<f32> = win.iter().map(|&b| f32::from(b) - mean).collect();
    let denom: f32 = c.iter().map(|&x| x * x).sum();
    if denom <= f32::EPSILON {
        return (0, 0.0);
    }
    let hi = max_lag.min(n / 2);
    let mut best_lag = 0usize;
    let mut best = 0.0f32;
    for lag in 2..=hi {
        // Autocorrelation at `lag` = dot(c[lag..], c[..n-lag]). Eight independent lane accumulators
        // break the serial add-chain so LLVM vectorizes the multiply-add (one AVX2 YMM step per
        // 8-wide chunk); a horizontal sum + scalar tail finish it. This reorders the f32 sum vs a
        // strictly serial accumulation - a ~1 ULP shift in the autocorrelation, immaterial to a
        // heuristic period detector whose output is the argmax over lags.
        let a = &c[lag..];
        let b = &c[..n - lag];
        let (a_ch, a_rest) = a.as_chunks::<LANES>();
        let (b_ch, b_rest) = b.as_chunks::<LANES>();
        let mut acc = [0.0f32; LANES];
        for (ca, cb) in a_ch.iter().zip(b_ch) {
            for ((acck, &x), &y) in acc.iter_mut().zip(ca).zip(cb) {
                *acck += x * y;
            }
        }
        let mut sum: f32 = acc.iter().sum();
        for (&x, &y) in a_rest.iter().zip(b_rest) {
            sum += x * y;
        }
        let r = sum / denom;
        if r > best {
            best = r;
            best_lag = lag;
        }
    }
    if best < PERIOD_FLOOR {
        (0, best.max(0.0))
    } else {
        (best_lag as u16, best)
    }
}

/// Which readings of the field a caller will take.
///
/// The pass is a step a byte, so a reading nobody asks for would cost a step
/// at every byte of the input. A `\F{entropy>0.7}` scan reads the entropy and nothing
/// else, and without this it would also decay a filterbank, hash and count a
/// k-gram through a map, and take a square root for a change-point, at each of
/// the input's bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Needs {
    /// The rolling-entropy reading.
    pub entropy: bool,
    /// The dominant byte-period and its strength.
    pub period: bool,
    /// The class mix, which the texture is read off and the change-point
    /// measures its divergence over.
    pub bands: bool,
    /// The change-point boundaries.
    pub onset: bool,
    /// The k-gram surprise. No pattern atom reads it: [`SpectralPred`] names
    /// entropy, period, texture and onset, and nothing else reaches a frame's
    /// novelty. The `spectral` command reports it, and that is the whole of
    /// what asks for it.
    ///
    /// [`SpectralPred`]: crate::ast::SpectralPred
    pub novelty: bool,
}

impl Needs {
    /// Every reading, which is what the `spectral` command reports.
    #[must_use]
    pub fn all() -> Needs {
        Needs { entropy: true, period: true, bands: true, onset: true, novelty: true }
    }

    /// No reading at all.
    #[must_use]
    pub fn none() -> Needs {
        Needs { entropy: false, period: false, bands: false, onset: false, novelty: false }
    }

    /// The readings one atom takes, with what each rests on: a texture is read
    /// off the class mix and the entropy together, and a change-point measures
    /// how far the two have diverged, so naming either takes both.
    #[must_use]
    pub fn of(pred: &crate::ast::SpectralPred) -> Needs {
        use crate::ast::SpectralPred as P;
        match pred {
            P::EntropyGe(_) | P::EntropyLe(_) => Needs { entropy: true, ..Needs::none() },
            P::PeriodEq(_) | P::PeriodAny => Needs { period: true, ..Needs::none() },
            P::Texture(_) => Needs::texture(),
            P::Onset => Needs::boundaries(),
        }
    }

    /// What a texture is read off: the class mix and the entropy.
    #[must_use]
    pub(crate) fn texture() -> Needs {
        Needs { entropy: true, bands: true, ..Needs::none() }
    }

    /// The change-points, and what they rest on: the class mix and the entropy,
    /// which a texture is read off too.
    #[must_use]
    pub(crate) fn boundaries() -> Needs {
        Needs { onset: true, ..Needs::texture() }
    }

    /// Everything either takes, for a pattern naming several atoms.
    #[must_use]
    pub fn and(self, other: Needs) -> Needs {
        Needs {
            entropy: self.entropy || other.entropy,
            period: self.period || other.period,
            bands: self.bands || other.bands,
            onset: self.onset || other.onset,
            novelty: self.novelty || other.novelty,
        }
    }

    /// Whether any reading is asked for.
    #[must_use]
    pub fn any(self) -> bool {
        self != Needs::none()
    }
}

/// Analyze `input` with the default configuration, computing every reading.
#[must_use]
pub fn analyze(input: &[u8]) -> SpectralField {
    analyze_with(input, &SpectralConfig::default())
}

/// The spectral field of `input`'s bytes under `cfg`, each frame carrying a
/// decaying state of every byte before it, handed back to keep as long as the
/// caller likes. Through an [`Input`](crate::lattice::Input) under
/// the default settings it is the field the input's lattice keeps, made on the
/// first ask; under other settings it is made for this call. A kept field the
/// memory limit drops stops counting against the limit, and a caller still holding
/// it keeps its memory until letting go.
#[must_use]
pub fn analyze_in(input: &(impl crate::lattice::AsInput + ?Sized), cfg: &SpectralConfig) -> std::sync::Arc<SpectralField> {
    use crate::lattice::input::sealed::{Given, Token};
    match crate::lattice::AsInput::given(input, Token(())) {
        Given::Bytes(bytes) => std::sync::Arc::new(analyze_with(bytes, cfg)),
        Given::Input(input) if *cfg == SpectralConfig::default() => std::sync::Arc::clone(input.read().spectral_field()),
        Given::Input(input) => std::sync::Arc::new(analyze_with(input.bytes(), cfg)),
    }
}

/// Analyze `input` into the [`SpectralField`] one causal forward pass reads,
/// computing every reading.
#[must_use]
pub fn analyze_with(input: &[u8], cfg: &SpectralConfig) -> SpectralField {
    analyze_needing(input, cfg, Needs::all())
}

/// [`analyze_with`] computing only the readings `needs` names.
///
/// A reading left out is absent from every frame rather than wrong: it holds
/// the zero its frame was built with, so a caller that did not ask for one
/// must not read it. The guards are loop-invariant, so the branch a byte costs
/// what a predicted branch costs and saves the block it skips.
///
/// The field is the one [`analyze_needing_walked`] reads, bit for bit. A field
/// of the entropy alone is read in runs across the cores. Every other field
/// carries readings made from every byte before them, and is walked; a long
/// input is walked in runs across the cores, each from a guess of what the walk
/// carries there, and a run whose guess the walk does not bear out is walked
/// again from where the walk is.
#[must_use]
pub fn analyze_needing(input: &[u8], cfg: &SpectralConfig, needs: Needs) -> SpectralField {
    if needs == (Needs { entropy: true, ..Needs::none() }) {
        return entropy_in_runs(input, cfg, ENTROPY_RUN);
    }
    walked_into(input, cfg, needs, Vec::with_capacity(frame_count(input.len(), cfg)))
}

/// The bytes each run of a field of the entropy alone reads. A run first
/// counts the window before its first byte, 64 bytes at the default window,
/// a 256th of a run.
const ENTROPY_RUN: usize = 1 << 14;

/// A field of the entropy alone under `cfg`, its frames read in runs of about
/// `run` bytes across the cores: the field [`analyze_needing_walked`] reads,
/// bit for bit.
///
/// A frame's entropy reads the `entropy_window` bytes up to the byte it is
/// sampled at, and the sum of `c * log2(c)` over the window's counts is an
/// integer, the same in whatever order its bytes were counted. So a run that
/// first counts the window before its first byte holds the counts and the sum
/// the walk holds there, and reads the frames the walk reads. Each run starts
/// at a frame's first byte, so a frame is read whole by one run. The frames
/// are written by the cores that read them, and whether the runs go to the
/// pool or run in turn on the calling thread is the scheduler's measured
/// routing.
fn entropy_in_runs(input: &[u8], cfg: &SpectralConfig, run: usize) -> SpectralField {
    let n = input.len();
    let hop = cfg.hop.max(1);
    let needs = Needs { entropy: true, ..Needs::none() };
    if n == 0 {
        return SpectralField { len: 0, hop, frames: Vec::new(), boundaries: Vec::new(), needs };
    }
    let w = cfg.entropy_window.max(1);
    let entropy_norm = (w.min(256) as f32).max(2.0).log2();
    let ent_lut = fixed_log_table();
    let ent_full_log2 = (w as f64).log2();
    let ent_full_recip = 1.0 / (w as f64 * FIXED_LOG_SCALE);
    let reading = crate::trace::phase("the spectral field: the entropy, in runs across the cores");
    let (frames, _ran) = crate::filled::filled_in_runs(n.div_ceil(hop), (run / hop).max(1), |first, slots| {
        let start = first * hop;
        let end = ((first + slots.len()) * hop).min(n);
        let mut hist = [0u32; 256];
        let mut s = 0i64;
        for &b in &input[start.saturating_sub(w)..start] {
            let nb = hist[b as usize];
            hist[b as usize] = nb + 1;
            s += fixed_term(ent_lut, nb + 1) - fixed_term(ent_lut, nb);
        }
        for i in start..end {
            let b = input[i];
            let nb = hist[b as usize];
            hist[b as usize] = nb + 1;
            let mut delta = fixed_term(ent_lut, nb + 1) - fixed_term(ent_lut, nb);
            if i >= w {
                let ob = input[i - w] as usize;
                let oc = hist[ob];
                hist[ob] = oc - 1;
                delta -= fixed_term(ent_lut, oc) - fixed_term(ent_lut, oc - 1);
            }
            s += delta;
            if (i + 1) % hop == 0 || i + 1 == n {
                let (log_nwin, recip) = if i + 1 >= w {
                    (ent_full_log2, ent_full_recip)
                } else {
                    let nwin = f64::from((i + 1) as u32);
                    (nwin.log2(), 1.0 / (nwin * FIXED_LOG_SCALE))
                };
                let hbits = (log_nwin - s as f64 * recip) as f32;
                slots.push(SpectralFrame {
                    entropy: (hbits / entropy_norm).clamp(0.0, 1.0),
                    ..SpectralFrame::default()
                });
            }
        }
    });
    drop(reading);
    crate::trace::counted("the spectral field: period evaluations", 0);
    SpectralField { len: n, hop, frames, boundaries: Vec::new(), needs }
}

/// [`analyze_needing`] in one walk over the input whatever it needs: what a
/// field read in runs is measured against.
#[doc(hidden)]
#[must_use]
pub fn analyze_needing_walked(input: &[u8], cfg: &SpectralConfig, needs: Needs) -> SpectralField {
    walk(input, cfg, needs, Vec::with_capacity(frame_count(input.len(), cfg)), true).0
}

/// The frames a field of `n` bytes under `cfg` holds at the most: one a hop,
/// and one for the hop the input ends inside.
fn frame_count(n: usize, cfg: &SpectralConfig) -> usize {
    n / cfg.hop.max(1) + 1
}

/// [`analyze`], with the room for its frames requested from the system through
/// the spill store's reservation, where the frames are a field's one store
/// that grows with its input: detection's field, whose refusal is an error to
/// report and not a process to end.
///
/// # Errors
///
/// [`crate::spill::Refused::Memory`] where the system refuses the frames'
/// room, with the bytes it was asked.
pub(crate) fn analyze_refusing(input: &[u8]) -> Result<SpectralField, crate::spill::Refused> {
    let cfg = SpectralConfig::default();
    let mut frames = Vec::new();
    crate::spill::grow(&mut frames, frame_count(input.len(), &cfg), true)?;
    Ok(walked_into(input, &cfg, Needs::all(), frames))
}

/// The walk of `input` into `frames`, a vector with room for [`frame_count`]
/// of them, so a caller decides how that room is asked for: in runs across the
/// cores where the input is long enough to share, the walk bit for bit.
fn walked_into(input: &[u8], cfg: &SpectralConfig, needs: Needs, frames: Vec<SpectralFrame>) -> SpectralField {
    if input.len() < WALK_IN_RUNS_FROM || crate::cores::count() < 2 {
        return walk(input, cfg, needs, frames, true).0;
    }
    walk_in_runs(input, cfg, needs, frames, run_for(input.len(), cfg), WALK_BEFORE, false).0
}

/// The bytes a run of a walk of `n` bytes has: a core's share of them within
/// [`WALK_RUN`], in whole hops.
fn run_for(n: usize, cfg: &SpectralConfig) -> usize {
    let cores = crate::cores::count();
    let [least, most] = WALK_RUN;
    (n / cores).clamp(least, most).next_multiple_of(cfg.hop.max(1))
}

/// What a byte is to the walk's reader of a byte stream's classes as UTF-8: 0 to
/// 3 an ASCII byte of that class, 4 a byte of class 4 that is no part of a
/// character, 5 a byte that continues one, and 6, 7 and 8 the first byte of a
/// character of two, three and four bytes.
const KINDS: [u8; 256] = {
    let mut kinds = [4u8; 256];
    let mut b = 0usize;
    while b < 256 {
        kinds[b] = match b as u8 {
            0x00..=0x7F => classify(b as u8) as u8,
            0x80..=0xBF => 5,
            0xC2..=0xDF => 6,
            0xE0..=0xEF => 7,
            0xF0..=0xF4 => 8,
            0xC0 | 0xC1 | 0xF5..=0xFF => 4,
        };
        b += 1;
    }
    kinds
};

/// The reader's states, each the bytes the character it is inside needs and those
/// it holds: none, and each place inside a character of two, three and four bytes.
const STATES: [(usize, usize); 7] = [(0, 0), (2, 1), (3, 1), (3, 2), (4, 1), (4, 2), (4, 3)];

/// What a byte of one kind does to the reader in one state: the state after it,
/// the row ([`row_of`]) the bank's step adds, and the row added after that one,
/// 0 for none; [`COMPLETES`] and the bytes of the character it completes where
/// it completes one.
#[derive(Clone, Copy)]
struct Took {
    to: u8,
    first: u8,
    more: u8,
}

/// What [`Took::more`] adds the bytes of a completed character to.
const COMPLETES: u8 = 0x80;

/// The row of the bank's additions that `count` bytes of one class released
/// together take, the newest `age` bytes old. Row 0 adds nothing.
const fn row_of(class: usize, count: usize, age: usize) -> u8 {
    (1 + ((count - 1) * 2 + age) * N_CLASSES + class) as u8
}

/// What each kind of byte does in each state. A byte that cannot continue the
/// character the reader is inside first releases the bytes held as class 4.
const UTF8: [[Took; 9]; STATES.len()] = {
    let mut table = [[Took { to: 0, first: 0, more: 0 }; 9]; STATES.len()];
    let mut state = 0;
    while state < STATES.len() {
        let (need, held) = STATES[state];
        let released = if held > 0 { row_of(4, held, 1) } else { 0 };
        let mut kind = 0;
        while kind < 9 {
            table[state][kind] = match kind {
                5 if held > 0 && held + 1 < need => Took { to: state as u8 + 1, first: 0, more: 0 },
                5 if held > 0 => Took { to: 0, first: 0, more: COMPLETES + need as u8 },
                6 => Took { to: 1, first: released, more: 0 },
                7 => Took { to: 2, first: released, more: 0 },
                8 => Took { to: 4, first: released, more: 0 },
                _ => {
                    let own = row_of(if kind < 5 { kind } else { 4 }, 1, 0);
                    if held > 0 { Took { to: 0, first: released, more: own } } else { Took { to: 0, first: own, more: 0 } }
                }
            };
            kind += 1;
        }
        state += 1;
    }
    table
};

/// The lanes the walk steps its bank in: the bands, the medium clock's share of
/// bytes inside well-formed characters of more than one byte, and lanes nothing
/// reads, so that they fill registers of four.
const LANES_OF_BANK: usize = (N_BANDS + 1).next_multiple_of(4);

/// The lane after the bands: the medium clock's share of bytes inside well-formed
/// characters of more than one byte.
const WIDE: usize = N_BANDS;

/// What the walk steps its bank by.
struct Filterbank {
    /// What each lane decays by at each byte: `a_d = exp(-1/tau_d)`.
    decay: [f32; LANES_OF_BANK],
    /// What each row of releases ([`row_of`]) adds to each lane.
    rows: [[f32; LANES_OF_BANK]; 1 + 8 * N_CLASSES],
    /// `a_d^k` for the `k <= 4` bytes of one UTF-8 character: `count` bytes of
    /// a class released together, the newest `age` bytes old, carry the
    /// `a^age * (1 - a^count)` the same bytes would have accrued one at a time.
    held_pow: [[f32; 5]; N_DECAYS],
}

impl Filterbank {
    fn new() -> Filterbank {
        let mut held_pow = [[1.0f32; 5]; N_DECAYS];
        for (powers, &tau) in held_pow.iter_mut().zip(TAUS.iter()) {
            let decay = (-1.0 / tau).exp();
            for k in 1..powers.len() {
                powers[k] = powers[k - 1] * decay;
            }
        }
        let mut decay = [0.0f32; LANES_OF_BANK];
        for (d, powers) in held_pow.iter().enumerate() {
            decay[d * N_CLASSES..(d + 1) * N_CLASSES].fill(powers[1]);
        }
        decay[WIDE] = held_pow[2][1];
        let mut rows = [[0.0f32; LANES_OF_BANK]; 1 + 8 * N_CLASSES];
        for class in 0..N_CLASSES {
            for count in 1..=4 {
                for age in 0..2 {
                    let row = &mut rows[usize::from(row_of(class, count, age))];
                    for (d, powers) in held_pow.iter().enumerate() {
                        row[d * N_CLASSES + class] = powers[age] * (1.0 - powers[count]);
                    }
                    if count > 1 && class != 4 {
                        row[WIDE] = held_pow[2][age] * (1.0 - held_pow[2][count]);
                    }
                }
            }
        }
        Filterbank { decay, rows, held_pow }
    }

    /// One byte's step: every lane decays, then takes what the row adds.
    #[inline(always)]
    fn step(&self, bank: &mut [f32; LANES_OF_BANK], row: u8) {
        for ((lane, &decay), &add) in bank.iter_mut().zip(&self.decay).zip(&self.rows[usize::from(row)]) {
            *lane = *lane * decay + add;
        }
    }

    /// What a row adds, alone.
    #[inline(always)]
    fn add(&self, bank: &mut [f32; LANES_OF_BANK], row: u8) {
        for (lane, &add) in bank.iter_mut().zip(&self.rows[usize::from(row)]) {
            *lane += add;
        }
    }

    /// What the character `held` is the bytes of adds, completing on this byte:
    /// its class's row where it is a letter or no well-formed character, and as a
    /// mark where it is another.
    fn complete(&self, bank: &mut [f32; LANES_OF_BANK], held: &[u8]) {
        let class = match std::str::from_utf8(held) {
            Ok(text) => text.chars().next().map_or(4, char_class),
            Err(_malformed) => 4,
        };
        let count = held.len();
        if class == 1 || class == 4 {
            self.add(bank, row_of(class, count, 0));
            return;
        }
        // A mark: a character of more than one byte that is no letter. Its first
        // byte adds one unit of its class and its other bytes each add the current
        // mix, which leaves the composition where that unit put it; the band's
        // total grows by the `1 - a^k` any `k` bytes add.
        for (d, p) in self.held_pow.iter().enumerate() {
            let row = &mut bank[d * N_CLASSES..(d + 1) * N_CLASSES];
            let target = row.iter().sum::<f32>() + (1.0 - p[count]);
            let mut mix = [0.0f32; N_CLASSES];
            for (c, v) in mix.iter_mut().enumerate() {
                *v = row[c] / p[count - 1] + if c == class { 1.0 - p[1] } else { 0.0 };
            }
            let scale = target / mix.iter().sum::<f32>();
            for (v, m) in row.iter_mut().zip(mix.iter()) {
                *v = m * scale;
            }
        }
        bank[WIDE] += self.held_pow[2][0] * (1.0 - self.held_pow[2][count]);
    }
}

/// The bit of the lane after the bands among the bits of the classes.
const WIDE_BIT: u8 = 1 << N_CLASSES;

/// The lanes each row of releases ([`row_of`]) adds to: a bit for its class, and
/// [`WIDE_BIT`] where it adds to that lane.
const ROW_ADDS: [u8; 1 + 8 * N_CLASSES] = {
    let mut adds = [0u8; 1 + 8 * N_CLASSES];
    let mut class = 0;
    while class < N_CLASSES {
        let mut count = 1;
        while count <= 4 {
            let wide = if count > 1 && class != 4 { WIDE_BIT } else { 0 };
            adds[row_of(class, count, 0) as usize] = (1 << class) | wide;
            adds[row_of(class, count, 1) as usize] = (1 << class) | wide;
            count += 1;
        }
        class += 1;
    }
    adds
};

/// How often the walk looks for lanes at rest, in bytes.
const REST_EVERY: usize = 32;

/// The floats a lane can rest at, counted from the least one: a lane `k` least
/// floats high steps to itself where `k * (1 - decay)` rounds to none of them, and
/// the slowest decay leaves at most 256 so.
const REST_FLOATS: u32 = 512;

/// Whether a lane is so small that its decay can round back to it.
#[inline(always)]
fn can_rest(lane: f32) -> bool {
    lane.to_bits().wrapping_sub(1) < REST_FLOATS
}

/// The lanes at rest. A lane no byte adds to falls to a float so small that its
/// decay rounds back to it, and stays there; it is a denormal, whose step takes
/// many times a normal float's. Such a lane's value is kept here, and the bank
/// holds zero for it, until a byte adds to it. What a row adds is larger than
/// the value by more than a float's precision, so the lane takes it from zero as
/// it would from the value. Nothing the walk computes of a lane but a frame's reading
/// differs by the value either: a difference with it rounds to the other operand,
/// or squares to zero with or without it.
struct Rest {
    lanes: [f32; LANES_OF_BANK],
    /// The classes with a lane here, a bit each, and [`WIDE_BIT`].
    held: u8,
}

impl Rest {
    fn new() -> Rest {
        Rest { lanes: [0.0; LANES_OF_BANK], held: 0 }
    }

    /// Let go of the lanes the row adds to.
    #[inline(always)]
    fn leave(&mut self, row: u8) {
        let adds = ROW_ADDS[usize::from(row)] & self.held;
        if adds != 0 {
            self.leave_classes(adds);
        }
    }

    #[cold]
    #[inline(never)]
    fn leave_classes(&mut self, adds: u8) {
        for (lane, value) in self.lanes.iter_mut().enumerate() {
            if lane_bit(lane) & adds != 0 {
                *value = 0.0;
            }
        }
        self.held &= !adds;
    }

    /// Put every lane back in the bank.
    fn give_back(&mut self, bank: &mut [f32; LANES_OF_BANK]) {
        if self.held != 0 {
            *bank = self.whole(bank);
            *self = Rest::new();
        }
    }

    /// The bank with the lanes at rest in it.
    #[inline(always)]
    fn whole(&self, bank: &[f32; LANES_OF_BANK]) -> [f32; LANES_OF_BANK] {
        std::array::from_fn(|lane| bank[lane] + self.lanes[lane])
    }

    /// Take the bank's lanes that step to themselves.
    #[inline(always)]
    fn take(&mut self, bank: &mut [f32; LANES_OF_BANK], decay: &[f32; LANES_OF_BANK]) {
        if bank.iter().fold(false, |any, &value| any | can_rest(value)) {
            for (lane, value) in bank.iter_mut().enumerate() {
                if can_rest(*value) && *value * decay[lane] == *value {
                    self.lanes[lane] = *value;
                    self.held |= lane_bit(lane);
                    *value = 0.0;
                }
            }
        }
    }
}

/// The bit of the lane's class, or [`WIDE_BIT`] for the lane after the bands.
const fn lane_bit(lane: usize) -> u8 {
    if lane < N_BANDS { 1 << (lane % N_CLASSES) } else { WIDE_BIT }
}

/// The share of the change-point threshold's floor over the threshold.
#[derive(Clone, Copy)]
enum FloorShare {
    /// The threshold is a power of two: its inverse, which multiplies exactly as
    /// the threshold divides.
    Times(f32),
    /// The threshold.
    Over(f32),
}

impl FloorShare {
    fn of(cfg: &SpectralConfig) -> FloorShare {
        let inverse = 1.0 / cfg.cp_threshold;
        let power_of_two = cfg.cp_threshold.is_normal() && inverse.is_normal() && cfg.cp_threshold.to_bits() & 0x007F_FFFF == 0;
        if power_of_two { FloorShare::Times(inverse) } else { FloorShare::Over(cfg.cp_threshold) }
    }
}

/// What a count going from `c` to `c + 1` adds to a window's sum, from an
/// already-resolved table, computed past its end.
#[inline]
fn fixed_delta(lut: &[i64], c: u32) -> i64 {
    match lut.get(c as usize) {
        Some(&delta) => delta,
        None => fixed_term_computed(c + 1) - fixed_term_computed(c),
    }
}

/// A gram as a number: its bytes where they fit, a mixed hash of them where they
/// do not.
#[inline(always)]
fn gram_of(gram: &[u8]) -> u64 {
    match <[u8; 4]>::try_from(gram) {
        Ok(four) => u64::from(u32::from_le_bytes(four)),
        Err(_another_length) => {
            let mut h = 1_469_598_103_934_665_603u64;
            for &x in gram {
                h ^= u64::from(x);
                h = h.wrapping_mul(1_099_511_628_211);
            }
            h
        }
    }
}

/// The novelty of a gram the window holds `count` times before it, 0 before the
/// first gram.
fn novelty_of(count: Option<u32>) -> f32 {
    match count {
        Some(count) => 1.0 / (1.0 + count as f32),
        None => 0.0,
    }
}

/// How often each gram is among the last of a stream: each gram in the window
/// has one place, in the chain of the bucket its number goes to.
struct Grams {
    /// The place of each bucket's first gram, one past it, and 0 where it has
    /// none.
    first: Vec<u32>,
    /// What a mixed gram is shifted by to its bucket.
    shift: u32,
    kept: Vec<Gram>,
    /// The places no gram has, one past each.
    free: Vec<u32>,
    /// The place of each gram of the window, in the stream's order around it, one
    /// past it, and 0 before the window is full.
    ring: Vec<u32>,
    at: usize,
}

/// A gram of the window: its number, how often the window holds it, and the next
/// of its bucket, one past its place, and 0 where it is the last.
#[derive(Clone, Copy, Default)]
struct Gram {
    key: u64,
    count: u32,
    next: u32,
}

impl Grams {
    /// No gram yet, for a window of `window` of them, 0 where none is asked for.
    fn new(window: usize) -> Grams {
        let buckets = (2 * window).next_power_of_two().max(2);
        Grams {
            first: vec![0; buckets],
            shift: 64 - buckets.trailing_zeros(),
            kept: vec![Gram::default(); window + 1],
            free: (1..=u32::try_from(window + 1).expect("a window of grams within 32 bits")).rev().collect(),
            ring: vec![0; window],
            at: 0,
        }
    }

    fn bucket(&self, key: u64) -> usize {
        (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> self.shift) as usize
    }

    /// How often `key` is among the window's grams, which then take it in, the
    /// oldest let go where the window is full.
    #[inline]
    fn take(&mut self, key: u64) -> u32 {
        let bucket = self.bucket(key);
        let mut place = self.first[bucket];
        while place != 0 && self.kept[place as usize - 1].key != key {
            place = self.kept[place as usize - 1].next;
        }
        let count = if place == 0 {
            place = self.free.pop().expect("a window of grams has a place for one more");
            self.kept[place as usize - 1] = Gram { key, count: 1, next: self.first[bucket] };
            self.first[bucket] = place;
            0
        } else {
            let gram = &mut self.kept[place as usize - 1];
            gram.count += 1;
            gram.count - 1
        };
        let old = std::mem::replace(&mut self.ring[self.at], place);
        self.at = if self.at + 1 == self.ring.len() { 0 } else { self.at + 1 };
        if old != 0 {
            let gram = &mut self.kept[old as usize - 1];
            gram.count -= 1;
            if gram.count == 0 {
                let (key, next) = (gram.key, gram.next);
                let bucket = self.bucket(key);
                if self.first[bucket] == old {
                    self.first[bucket] = next;
                } else {
                    let mut before = self.first[bucket];
                    while self.kept[before as usize - 1].next != old {
                        before = self.kept[before as usize - 1].next;
                    }
                    self.kept[before as usize - 1].next = next;
                }
                self.free.push(old);
            }
        }
        count
    }
}

/// The longest period of a fill the walk passes over: a run of bytes each
/// the byte this many or fewer before it, as a run of one byte, of one
/// two-byte sample or of one three-byte pixel is.
const FILL_PERIOD_MAX: usize = 8;

/// How many of a fill's periods a probe steps through for what the walk
/// carries to come back to the bits it carried at the probe's start: one
/// where its readings settle on the fill's period, more where a rounding
/// alternates between two values.
const FILL_CYCLES_MAX: usize = 8;

/// The walk looks for a fill at every multiple of this many bytes.
const FILL_CHECK_EVERY: usize = 256;

/// What one step of the walk carries to the next beside its windows, as bits,
/// so that two steps compare exactly: the bands, the entropy and novelty
/// readings, the entropy's window sum and the change-point detector's state.
/// Of an open regime it holds the texture the regime's onset left, and not
/// the sums of its return distance, which grow with every step.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Carried {
    bank: [u32; LANES_OF_BANK],
    entropy: u32,
    count: Option<u32>,
    sum: i64,
    ent_slow: u32,
    cp: [u32; 2],
    powers: [u32; 3],
    settled: bool,
    armed: bool,
    left: Option<[u32; N_CLASSES]>,
    utf8: u8,
    boundaries: usize,
}

/// A fill being probed: the step it starts at, the fill's period, and what
/// the walk carried after that step, with the entropy window's counts.
#[derive(Clone, Copy)]
struct Probe {
    at: usize,
    period: usize,
    carried: Carried,
    hist: [u32; 256],
}

/// The readings a frame takes from the step it is sampled at, and the step's
/// return distance where a regime is open; a frame's period and strength are
/// the latest evaluation's, held between evaluations.
#[derive(Clone, Copy)]
struct Seen {
    bands: [f32; N_BANDS],
    entropy: f32,
    novelty: f32,
    wide: f32,
    back: f32,
}

/// The smallest period up to [`FILL_PERIOD_MAX`] with which the `depth` bytes
/// up to and including byte `i` each equal the byte that period before them;
/// `None` where no period that short holds. `i + 1` is at least
/// `depth + FILL_PERIOD_MAX`.
fn fill_period(input: &[u8], i: usize, depth: usize) -> Option<usize> {
    let eight = |end: usize| <[u8; 8]>::try_from(&input[end - 7..=end]).expect("eight bytes end at a byte past the seventh");
    let here = eight(i);
    (1..=FILL_PERIOD_MAX).find(|&p| eight(i - p) == here && input[i + 1 - depth..=i] == input[i + 1 - depth - p..=i - p])
}

/// The first byte from `from` that is not the byte `period` before it, or the
/// input's length where every byte from `from` is.
fn fill_end(input: &[u8], from: usize, period: usize) -> usize {
    const BLOCK: usize = 1 << 12;
    let mut at = from;
    while at < input.len() {
        let end = (at + BLOCK).min(input.len());
        if input[at..end] != input[at - period..end - period] {
            let differs = input[at..end].iter().zip(&input[at - period..end - period]).position(|(x, y)| x != y);
            return at + differs.expect("blocks that differ hold a byte that differs");
        }
        at = end;
    }
    input.len()
}

/// [`walked_into`], with how many bytes it passed over.
///
/// Where `skip_fills`, the walk passes over the rest of a fill. Once every
/// window a step reads is inside bytes that repeat every few bytes, what a
/// step carries to the next settles into bits that repeat with them. A probe
/// keeps those bits at one step and the readings of each step after it. Where
/// the walk carries the same bits again a whole number of the fill's periods
/// later, every step from there to the fill's end repeats the steps the probe
/// kept: their frames are written from those readings, their period
/// evaluations read windows of the same bytes as the evaluations of the same
/// phase, and the walk goes on from the last step that comes back to the
/// probe's start, carrying what it carried there.
fn walk(input: &[u8], cfg: &SpectralConfig, needs: Needs, mut frames: Vec<SpectralFrame>, skip_fills: bool) -> (SpectralField, usize) {
    let n = input.len();
    let hop = cfg.hop.max(1);
    frames.clear();
    if n == 0 {
        return (SpectralField { len: 0, hop, frames, boundaries: Vec::new(), needs }, 0);
    }
    let walked = walk_part(input, cfg, needs, &Part::whole(n, cfg), skip_fills, |frame| frames.push(frame));
    // Handed over once rather than once an evaluation: `counted` takes a lock,
    // and a lock inside the byte loop would price the watch above the work it
    // watches.
    crate::trace::counted("the spectral field: period evaluations", walked.evals);
    crate::trace::counted("the spectral field: bytes of fills passed over", u64::try_from(walked.passed).expect("a byte count within the counter's width"));
    (SpectralField { len: n, hop, frames, boundaries: walked.boundaries, needs }, walked.passed)
}

/// What the walk carries from one byte to the next beside the windows of bytes
/// it reads, which a part of the walk reads again from the input.
#[derive(Clone, Copy)]
struct Carry {
    bank: [f32; LANES_OF_BANK],
    utf8: u8,
    ent_slow: f32,
    cp_mean: f32,
    cp_mad: f32,
    /// What the bias corrections subtract, until they are `settled`.
    powers: [f32; 3],
    settled: bool,
    armed: bool,
    regime: Option<([f32; N_CLASSES], f32, u32, u32)>,
    last_boundary: isize,
    period: u16,
    strength: f32,
}

impl Carry {
    /// What the walk starts from.
    fn start(cfg: &SpectralConfig) -> Carry {
        Carry {
            bank: [0.0; LANES_OF_BANK],
            utf8: 0,
            ent_slow: 0.0,
            cp_mean: 0.0,
            cp_mad: 0.0,
            powers: [1.0; 3],
            settled: false,
            armed: true,
            regime: None,
            last_boundary: -(cfg.cp_min_gap as isize),
            period: 0,
            strength: 0.0,
        }
    }

    /// What the walk has seen by the byte it carries this at, as [`seen_in`]
    /// says it.
    fn seen(&self) -> u8 {
        self.bank.iter().enumerate().filter(|&(_lane, &value)| value > 0.0).fold(0, |seen, (lane, _value)| seen | lane_bit(lane))
    }

    /// A guess at what the walk carries where it has seen `seen`, for a part
    /// that reads enough bytes for what they leave to settle what it carries,
    /// whatever it starts from, and that sees `sees` in them. A band of a class
    /// the part sees starts at zero, and so rises to what its bytes bring it to
    /// as the walk's own does; one of a class the walk has seen and the part
    /// does not starts at one, above anything a band reaches, and so decays to
    /// the least a band decays to as the walk's own does; one of a class neither
    /// sees is at zero, where the walk's own is. The entropy's slow average
    /// starts above anything it reaches, where the entropy is read, and the
    /// change-point detector has settled its bias corrections, where it runs.
    fn guessed(seen: u8, sees: u8, cfg: &SpectralConfig, needs: Needs) -> Carry {
        let above = seen & !sees;
        Carry {
            bank: std::array::from_fn(|lane| if lane <= WIDE && lane_bit(lane) & above != 0 { 1.0 } else { 0.0 }),
            ent_slow: if needs.onset && needs.entropy { 1.0 } else { 0.0 },
            settled: needs.onset,
            ..Carry::start(cfg)
        }
    }

    /// Whether the walk goes on from byte `at` the same from `self` as from
    /// `other`, for the readings `needs` names: every float by its bits, and
    /// the last boundary where a step from there on can read it, with a regime
    /// open or before the least gap after it is over.
    fn goes_on_as(&self, other: &Carry, at: usize, cfg: &SpectralConfig) -> bool {
        let bits = |c: &Carry| (c.bank.map(f32::to_bits), c.utf8, c.ent_slow.to_bits(), c.cp_mean.to_bits(), c.cp_mad.to_bits(), c.period, c.strength.to_bits());
        let regime = |c: &Carry| c.regime.map(|(left, sum, count, under)| (left.map(f32::to_bits), sum.to_bits(), count, under));
        let gap_over = |c: &Carry| at as isize - c.last_boundary >= cfg.cp_min_gap as isize;
        bits(self) == bits(other)
            && self.settled == other.settled
            && (self.settled || self.powers.map(f32::to_bits) == other.powers.map(f32::to_bits))
            && self.armed == other.armed
            && regime(self) == regime(other)
            && (self.last_boundary == other.last_boundary || (self.regime.is_none() && gap_over(self) && gap_over(other)))
    }
}

/// What a part of the walk carried at one of its own bytes.
#[derive(Clone, Copy)]
struct Mark {
    /// The byte, before its step.
    at: usize,
    carry: Carry,
    /// How many boundaries the part's own steps had placed by then.
    placed: usize,
}

/// A part keeps a mark at every multiple of this many bytes from its own first
/// byte that it does not pass over in a fill.
const MARK_EVERY: usize = 1 << 14;

/// A part of the walk: the bytes it steps over and what it carries at the first.
struct Part<'a> {
    /// The first byte the part steps over.
    from: usize,
    /// The first byte whose frames and boundaries are the part's own; the
    /// bytes from `from` to it are stepped over for what they leave.
    own: usize,
    /// The byte after the last it steps over.
    to: usize,
    /// The byte the change-point detector starts at, which takes its first
    /// readings whole.
    begin: usize,
    /// What the part carries at `from`.
    carry: Carry,
    /// The marks of another walk of the part's own bytes: the part ends at the
    /// first of them at which it carries the same.
    against: &'a [Mark],
    /// Whether the lanes at rest are held aside ([`Rest`]).
    rests: bool,
}

impl Part<'_> {
    /// The walk of every byte of an input of `n`.
    fn whole(n: usize, cfg: &SpectralConfig) -> Part<'static> {
        Part { from: 0, own: 0, to: n, begin: 0, carry: Carry::start(cfg), against: &[], rests: true }
    }
}

/// What a part of the walk made beside its frames.
struct Walked {
    /// The boundaries its own steps placed.
    boundaries: Vec<usize>,
    /// What it carried at its own first byte, and after its last.
    at_own: Carry,
    after: Carry,
    /// Its marks, and the one of [`Part::against`] it ended at.
    marks: Vec<Mark>,
    met: Option<usize>,
    /// The period evaluations it made and the bytes of fills it passed over.
    evals: u64,
    passed: usize,
}

/// One part of the walk, each of its own frames handed to `emit` in order.
fn walk_part(input: &[u8], cfg: &SpectralConfig, needs: Needs, part: &Part<'_>, skip_fills: bool, mut emit: impl FnMut(SpectralFrame)) -> Walked {
    let n = input.len();
    let hop = cfg.hop.max(1);
    let from = part.from;

    let filterbank = Filterbank::new();
    let Carry { mut bank, mut utf8, mut ent_slow, mut cp_mean, mut cp_mad, .. } = part.carry;
    let mut rest = Rest::new();

    // Entropy: 256-bin sliding-window histogram with an incremental
    // `sum c*log2(c)`, the window before the part counted first. The sum is an
    // integer, the same in whatever order its bytes were counted.
    let w = cfg.entropy_window.max(1);
    let ent_lut = fixed_log_delta_table();
    let mut hist = [0u32; 256];
    // The window's `sum c*log2(c)`, in fixed point (see `FIXED_LOG_SCALE`).
    let mut s = 0i64;
    if needs.entropy {
        for &b in &input[from.saturating_sub(w)..from] {
            let nb = hist[b as usize];
            hist[b as usize] = nb + 1;
            s += fixed_delta(ent_lut, nb);
        }
    }
    let entropy_norm = (w.min(256) as f32).max(2.0).log2();

    // Novelty: how often the gram ending at a byte is among the window's, the
    // window before the part taken first.
    let k = cfg.ngram.max(1);
    let nov_win = cfg.novelty_window.max(1);
    let mut grams = Grams::new(if needs.novelty { nov_win } else { 0 });
    if needs.novelty {
        for end in from.saturating_sub(nov_win).max(k - 1)..from {
            grams.take(gram_of(&input[end + 1 - k..=end]));
        }
    }
    let mut cur_count: Option<u32> = None;

    // Periodicity.
    let (pwin, max_lag, period_hop) = period_steps(n, cfg);
    let mut period_evals = 0u64;
    let Carry { period: mut cur_period, strength: mut cur_strength, .. } = part.carry;
    let mut period_scanner = PeriodScanner::new(pwin, max_lag);
    // Constants of the rolling-entropy window, hoisted out of the per-byte
    // loop; the reciprocal carries the fixed-point scale of the sum.
    let ent_full_log2 = (w as f64).log2();
    let ent_full_recip = 1.0 / (w as f64 * FIXED_LOG_SCALE);

    // Change-point: how far the recent texture (fast clock) has diverged
    // from the established baseline (slow clock), with an adaptive EWMA
    // threshold and rising-edge hysteresis (one boundary per regime onset,
    // not a cluster while the slow clock catches up). The threshold's mean
    // and spread take each byte's deviation clipped at `CP_CLIP` spreads,
    // Huber's robust update, so a divergence rising over many bytes cannot
    // carry the threshold up ahead of itself. An onset also records the slow
    // clock's mix as the texture it left, and the regime ends where the fast
    // clock comes back to that texture: within `CP_RETURN_SHARE` of its mean
    // distance from it since the onset for `CP_RETURN_SUSTAIN` bytes in a
    // row, the boundary at the first of them.
    const CP_ALPHA: f32 = 0.02;
    const CP_CLIP: f32 = 3.0;
    // The rounding noise of a reading of order one in f32, about eight steps
    // of 2^-23: no spread the clip is computed from is taken as smaller.
    const CP_NOISE: f32 = 1e-6;
    const CP_WARMUP: usize = 32;
    const CP_RETURN_SHARE: f32 = 0.5;
    const CP_RETURN_SUSTAIN: u32 = 12;
    const ENT_SLOW_A: f32 = 0.992;
    const ENT_WEIGHT: f32 = 2.0;
    let [mut pow_f, mut pow_s, mut pow_e] = part.carry.powers;
    // Whether every bias correction has reached exactly one, past which the
    // powers above are no longer read and the divisions they feed are skipped.
    let mut settled = part.carry.settled;
    let mut cp_armed = part.carry.armed;
    // The open regime: the mix its onset left, the summed distance of the
    // fast clock from it and the bytes summed, and how many bytes in a row
    // the distance has been under the return share of its mean.
    let mut regime = part.carry.regime;
    let mut last_boundary = part.carry.last_boundary;
    let mut boundaries: Vec<usize> = Vec::new();
    let mut at_own = part.carry;
    // What the walk carries before a step.
    macro_rules! carry {
        () => {
            Carry {
                bank: rest.whole(&bank),
                utf8,
                ent_slow,
                cp_mean,
                cp_mad,
                powers: [pow_f, pow_s, pow_e],
                settled,
                armed: cp_armed,
                regime,
                last_boundary,
                period: cur_period,
                strength: cur_strength,
            }
        };
    }
    // What the spread's floor is of the mean: the floor's share of it over
    // the threshold. A threshold that is a power of two divides exactly, so the
    // share is multiplied by once.
    let floor_share = if cfg.cp_floor > 0.0 && cfg.cp_threshold > 0.0 { Some(FloorShare::of(cfg)) } else { None };
    // The next byte of the part's own a frame is sampled at and the next the
    // period is read at.
    let mut next_frame = (part.own + 1).next_multiple_of(hop) - 1;
    let mut next_eval = if needs.period { (pwin - 1).max(from).next_multiple_of(period_hop) } else { usize::MAX };

    // The bytes up to a step that the windows it reads take; the fill a probe
    // reads, the readings of the steps since its start and each phase's period
    // evaluation over the fill; and the bytes the walk has passed over.
    let depth = (w + 1).max(nov_win + k).max(pwin);
    let mut probe: Option<Probe> = None;
    let mut seen: Vec<Seen> = Vec::with_capacity(FILL_PERIOD_MAX * FILL_CYCLES_MAX);
    let mut phases: [Option<(u16, f32)>; FILL_PERIOD_MAX] = [None; FILL_PERIOD_MAX];
    let mut passed = 0usize;
    // What the walk carries after a step whose entropy reading is `$entropy`.
    macro_rules! carried {
        ($entropy:expr) => {
            Carried {
                bank: rest.whole(&bank).map(f32::to_bits),
                entropy: $entropy.to_bits(),
                count: cur_count,
                sum: s,
                ent_slow: ent_slow.to_bits(),
                cp: [cp_mean.to_bits(), cp_mad.to_bits()],
                powers: [pow_f.to_bits(), pow_s.to_bits(), pow_e.to_bits()],
                settled,
                armed: cp_armed,
                left: regime.map(|(left, ..)| left.map(f32::to_bits)),
                utf8,
                boundaries: boundaries.len(),
            }
        };
    }

    let mut marks: Vec<Mark> = Vec::new();
    let mut met = None;
    let mut next_mark = part.own + MARK_EVERY;

    let mut i = from;
    while i < part.to {
        if i == part.own {
            at_own = carry!();
            boundaries.clear();
        }
        if i >= next_mark {
            if i == next_mark {
                let carry = carry!();
                met = part.against.iter().position(|mark| mark.at == i && carry.goes_on_as(&mark.carry, i, cfg));
                if met.is_some() {
                    break;
                }
                marks.push(Mark { at: i, carry, placed: boundaries.len() });
            }
            next_mark = part.own + (i - part.own + 1).next_multiple_of(MARK_EVERY);
        }
        let b = input[i];
        // The fast clock's distance from an open regime's left texture.
        let mut step_back = 0.0f32;

        // Filterbank: decay every band, then add what this byte releases.
        if needs.bands {
            let took = UTF8[usize::from(utf8)][usize::from(KINDS[usize::from(b)])];
            utf8 = took.to;
            rest.leave(took.first);
            filterbank.step(&mut bank, took.first);
            if took.more != 0 {
                if took.more < COMPLETES {
                    rest.leave(took.more);
                    filterbank.add(&mut bank, took.more);
                } else {
                    rest.give_back(&mut bank);
                    filterbank.complete(&mut bank, &input[i + 1 - usize::from(took.more - COMPLETES)..=i]);
                }
            }
            if i + 1 == n && utf8 != 0 {
                let row = row_of(4, STATES[usize::from(utf8)].1, 0);
                rest.leave(row);
                filterbank.add(&mut bank, row);
            }
            if part.rests && i % REST_EVERY == REST_EVERY - 1 {
                rest.take(&mut bank, &filterbank.decay);
            }
        }

        // Entropy: add the new byte, evict the one leaving the window. The
        // window is full after `w` bytes and stays full, so its logarithm and
        // reciprocal are constants rather than a libm call per byte, and the
        // count table is resolved once above rather than per lookup.
        let cur_entropy = if needs.entropy {
            let nb = hist[b as usize];
            hist[b as usize] = nb + 1;
            let mut delta = fixed_delta(ent_lut, nb);
            if i >= w {
                let ob = input[i - w] as usize;
                let oc = hist[ob] - 1;
                hist[ob] = oc;
                delta -= fixed_delta(ent_lut, oc);
            }
            s += delta;
            let (log_nwin, recip) = if i + 1 >= w {
                (ent_full_log2, ent_full_recip)
            } else {
                let nwin = f64::from((i + 1) as u32);
                (nwin.log2(), 1.0 / (nwin * FIXED_LOG_SCALE))
            };
            let hbits = (log_nwin - s as f64 * recip) as f32;
            (hbits / entropy_norm).clamp(0.0, 1.0)
        } else {
            0.0
        };

        // Novelty: surprise of the k-gram ending at this byte.
        if needs.novelty && i + 1 >= k {
            cur_count = Some(grams.take(gram_of(&input[i + 1 - k..=i])));
        }

        // Periodicity: recompute on the adaptive hop, hold between. The
        // scanner slides its cross-sums from the previous evaluation instead
        // of rebuilding them, so each one costs the hop rather than the window.
        if i == next_eval {
            next_eval += period_hop;
            // What the pass actually spends, carried in a register and handed
            // over once at the end. The cost of this block is the count of
            // these times what one costs, and a count is the same on a busy box
            // as on a quiet one where a clock is not: two identical
            // configurations of this scan timed 161.338 ms and 83.775 ms in one
            // run while another crate was building beside it.
            period_evals += 1;
            let (p, st) = period_scanner.eval(input, i + 1);
            cur_period = p;
            cur_strength = st;
        }

        // Change-point: divergence of the fast clock (tau=8, recent) from
        // the slow clock (tau=128, baseline) over the class mix, plus the
        // gap between the windowed entropy and its slow average. A regime
        // switch (prose -> packed data, code -> blob) drives both terms;
        // uniform text leaves them near zero.
        // Bias-correct each clock (x / (1 - a^(t+1))) so it reads its true
        // class fraction from byte 0 - no warmup transient inflating the
        // divergence while the slow clock is still filling.
        if needs.onset {
            // Each correction is `1 / (1 - a^(t+1))` over a decay below one, so
            // the power it subtracts shrinks geometrically until it falls under
            // the last bit of an f32 beside one. From that byte on the
            // subtraction is exactly one, the correction is exactly one, and
            // multiplying or dividing by it returns its operand unchanged - so
            // the settled reading is the same bits as the divided one, and the
            // longer the input the larger the share of it taken this way.
            let (corr_f, corr_s, corr_e);
            if settled {
                corr_f = 1.0;
                corr_s = 1.0;
                corr_e = 1.0;
            } else {
                pow_f *= filterbank.held_pow[1][1];
                pow_s *= filterbank.held_pow[3][1];
                pow_e *= ENT_SLOW_A;
                // The corrections divide every class, so they are inverted once
                // per byte and applied as multiplies rather than divided out per
                // class.
                corr_f = 1.0 / (1.0 - pow_f).max(1e-4);
                corr_s = 1.0 / (1.0 - pow_s).max(1e-4);
                corr_e = (1.0 - pow_e).max(1e-4);
                settled = corr_f == 1.0 && corr_s == 1.0 && corr_e == 1.0;
            }
            ent_slow += (1.0 - ENT_SLOW_A) * (cur_entropy - ent_slow);
            let ent_slow_c = if corr_e == 1.0 { ent_slow } else { ent_slow / corr_e };
            let fast_mix = &bank[N_CLASSES..2 * N_CLASSES];
            let slow_mix = &bank[3 * N_CLASSES..4 * N_CLASSES];
            let pairs = fast_mix.iter().zip(slow_mix.iter());
            let class_div: f32 = if settled {
                pairs.map(|(x, y)| (x - y).powi(2)).sum()
            } else {
                pairs.map(|(x, y)| (x * corr_f - y * corr_s).powi(2)).sum()
            };
            let dist = class_div.sqrt() + ENT_WEIGHT * (cur_entropy - ent_slow_c).abs();
            if i == part.begin {
                cp_mean = dist;
                cp_mad = dist * 0.5 + 0.01;
            } else {
                // The spread the threshold is computed from, in the deviation's own
                // units: `cp_mad`, or the floor's share of the mean over
                // `cp_threshold` where that is larger, and never under
                // `CP_NOISE`. A uniform run's reading is rounding noise whose
                // spread falls toward nothing, and a clip at nothing would
                // cut the noise's own steps, settle the threshold a few of
                // them above the mean, and let the next step cross it.
                let floored = match floor_share {
                    Some(FloorShare::Times(share)) => cp_mad.max(cfg.cp_floor * cp_mean * share),
                    Some(FloorShare::Over(threshold)) => cp_mad.max(cfg.cp_floor * cp_mean / threshold),
                    None => cp_mad,
                };
                let unit = floored.max(CP_NOISE);
                // Before `CP_WARMUP` no boundary is placed and the clocks are
                // still filling, so the statistics take each deviation whole
                // and the threshold has caught up by the first byte it is
                // read at.
                let dev = if i < part.begin + CP_WARMUP { dist - cp_mean } else { (dist - cp_mean).clamp(-CP_CLIP * unit, CP_CLIP * unit) };
                cp_mean += CP_ALPHA * dev;
                cp_mad += CP_ALPHA * (dev.abs() - cp_mad);
            }
            // `cp_mad` is the reader's estimate of how far `dist` usually
            // moves, so `k*mad` is a spread that goes to zero where `dist`
            // stops moving at all - and a threshold at the mean is one an ULP
            // of noise clears. The floor is a share of the mean rather than a
            // quantity in the signal's units, so it holds wherever the mean
            // is; at zero the branch is not taken and the threshold is the
            // spread's alone.
            let spread = cfg.cp_threshold * cp_mad;
            let thresh = cp_mean
                + if cfg.cp_floor > 0.0 { spread.max(cfg.cp_floor * cp_mean) } else { spread };
            if i >= part.begin + CP_WARMUP {
                let spaced = i as isize - last_boundary >= cfg.cp_min_gap as isize;
                if cp_armed && dist > thresh && spaced {
                    boundaries.push(i);
                    last_boundary = i as isize;
                    cp_armed = false;
                    let whole = rest.whole(&bank);
                    let left = std::array::from_fn(|c| whole[3 * N_CLASSES + c] * corr_s);
                    regime = Some((left, 0.0, 0, 0));
                } else {
                    if !cp_armed && dist < thresh * 0.5 {
                        cp_armed = true;
                    }
                    if let Some((left, sum, count, under)) = regime.as_mut() {
                        let back: f32 =
                            fast_mix.iter().zip(left.iter()).map(|(x, y)| (x * corr_f - y).powi(2)).sum::<f32>().sqrt();
                        step_back = back;
                        *sum += back;
                        *count += 1;
                        *under = if back < CP_RETURN_SHARE * (*sum / *count as f32) { *under + 1 } else { 0 };
                        if *under >= CP_RETURN_SUSTAIN && spaced {
                            // The run began `CP_RETURN_SUSTAIN - 1` bytes back,
                            // where the reading came back; the boundary is
                            // there unless that is inside the minimum gap.
                            let at = (i + 1 - CP_RETURN_SUSTAIN as usize)
                                .max((last_boundary + cfg.cp_min_gap as isize) as usize);
                            boundaries.push(at);
                            last_boundary = at as isize;
                            cp_armed = true;
                            regime = None;
                        }
                    }
                }
            }
        }

        // Sample a frame at the end of each hop window and at the input end.
        if i == next_frame || i + 1 == n {
            next_frame = i + hop;
            let whole = rest.whole(&bank);
            emit(SpectralFrame {
                bands: std::array::from_fn(|band| whole[band]),
                entropy: cur_entropy,
                period: cur_period,
                period_strength: cur_strength,
                novelty: novelty_of(cur_count),
                wide: whole[WIDE],
            });
        }

        // A probe's steps, and the steps it shows repeat. The probe starts at
        // a step whose windows are inside a fill and no sooner than the minimum
        // gap after a boundary, so a step inside the fill places a boundary
        // only where the probe's steps did.
        if skip_fills {
            match probe {
                Some(started) => {
                    let whole = rest.whole(&bank);
                    seen.push(Seen { bands: std::array::from_fn(|band| whole[band]), entropy: cur_entropy, novelty: novelty_of(cur_count), wide: whole[WIDE], back: step_back });
                    let steps = i - started.at;
                    if steps.is_multiple_of(started.period) {
                        if carried!(cur_entropy) == started.carried && hist == started.hist {
                            // The last step the fill's bytes alone make, read
                            // from the probe's start on: none past the part's
                            // own first byte before it is reached, none past
                            // the part's end, and never the input's last, which
                            // finishes a held character and is sampled whatever
                            // the hop.
                            let end = if i < part.own { part.own } else { part.to };
                            let last = fill_end(&input[..end], started.at + 1, started.period).min(n - 1).saturating_sub(1);
                            let mut to = if last >= i + steps { i + (last - i) / steps * steps } else { i };
                            // An open regime's sums go on with the steps passed
                            // over, a step at a time; where they would close it,
                            // the walk is taken up again at the last step before
                            // that which comes back to the probe's start.
                            if let Some((left, sum, count, under)) = regime
                                && to > i
                            {
                                let follow = |until: usize| {
                                    let (mut sum, mut count, mut under) = (sum, count, under);
                                    for j in i + 1..=until {
                                        let back = seen[(j - started.at - 1) % steps].back;
                                        sum += back;
                                        count += 1;
                                        under = if back < CP_RETURN_SHARE * (sum / count as f32) { under + 1 } else { 0 };
                                        if under >= CP_RETURN_SUSTAIN {
                                            return (sum, count, under, Some(j));
                                        }
                                    }
                                    (sum, count, under, None)
                                };
                                if let (.., Some(closes)) = follow(to) {
                                    to = i + (closes - 1 - i) / steps * steps;
                                }
                                if to > i {
                                    let (sum, count, under, closes) = follow(to);
                                    assert!(closes.is_none(), "the steps passed over end before the regime closes");
                                    regime = Some((left, sum, count, under));
                                }
                            }
                            if to > i {
                                let mut eval = if needs.period { (i / period_hop + 1) * period_hop } else { usize::MAX };
                                let mut frame = ((i + 1) / hop + 1) * hop - 1;
                                while eval.min(frame) <= to {
                                    if eval <= frame {
                                        period_evals += 1;
                                        let phase = (eval + 1) % started.period;
                                        let (period, strength) = match phases[phase] {
                                            Some(evaluated) => evaluated,
                                            None => {
                                                let evaluated = period_scanner.eval(input, eval + 1);
                                                phases[phase] = Some(evaluated);
                                                evaluated
                                            }
                                        };
                                        cur_period = period;
                                        cur_strength = strength;
                                        eval += period_hop;
                                    } else {
                                        let step = seen[(frame - started.at - 1) % steps];
                                        if frame >= part.own {
                                            emit(SpectralFrame {
                                                bands: step.bands,
                                                entropy: step.entropy,
                                                period: cur_period,
                                                period_strength: cur_strength,
                                                novelty: step.novelty,
                                                wide: step.wide,
                                            });
                                        }
                                        frame += hop;
                                    }
                                }
                                next_frame = next_frame.max(frame);
                                next_eval = eval;
                                passed += to - i;
                                i = to;
                            }
                            probe = None;
                        } else if steps >= started.period * FILL_CYCLES_MAX {
                            probe = None;
                        }
                    }
                }
                None => {
                    if i.is_multiple_of(FILL_CHECK_EVERY)
                        && i + 1 >= depth + FILL_PERIOD_MAX
                        && i as isize - last_boundary >= cfg.cp_min_gap as isize
                        && let Some(period) = fill_period(input, i, depth)
                    {
                        seen.clear();
                        phases = [None; FILL_PERIOD_MAX];
                        probe = Some(Probe { at: i, period, carried: carried!(cur_entropy), hist });
                    }
                }
            }
        }
        i += 1;
    }
    Walked { boundaries, at_own, after: carry!(), marks, met, evals: period_evals, passed }
}

/// The bytes an input has at the least to be walked in runs.
const WALK_IN_RUNS_FROM: usize = 1 << 19;

/// The bytes a run of a walk in runs has, at the least and at the most.
const WALK_RUN: [usize; 2] = [1 << 17, 1 << 20];

/// The bytes a run of a walk steps over before its own: past these, what a
/// walk carries is what its bytes leave, whatever it started from. The slowest
/// clock decays by half in 355 bytes, so a difference of one at the start is
/// under the least float after some 53,000.
const WALK_BEFORE: usize = 1 << 16;

/// How many runs are walked one after the other once a batch of guesses has
/// met none, before guesses are tried again.
const WALK_ALONE: usize = 8;

/// What a byte of a run is said to cost the dispatch, in ns, so that it starts
/// every run at once and not the first alone to say what one costs.
const WALK_BYTE_NS: usize = 16;

/// The same of a byte whose class alone is read. The first run of a batch reads
/// none, so a dispatch that took the first's time for every run's would leave the
/// others to the calling thread.
const SEEN_BYTE_NS: usize = 1;

/// [`walk`] in runs of `run` bytes, a multiple of the hop, across the cores,
/// with how many runs were walked from a guess and how many of those met.
///
/// The runs go a batch at a time, one for each core at the most. The first of
/// a batch is walked from what the walk carries, and each after it from what
/// the run before it carried after its last byte, where that run is walked by
/// then, and from a guess where it is not: so a guess is made, and the bytes
/// before it walked again, only where a core takes a run up ahead of the one
/// before it. A guessed run is walked from the first byte that starts a
/// character, from `before` bytes before its own first byte on, so its reader
/// starts between characters as the guess does. With `guess_each` every run
/// but a batch's first is walked from a guess. Where a run carried at its own
/// first byte what the run before it carried after its last, bit for bit, its
/// frames and boundaries are the walk's; a run that did not is walked again from
/// there until it carries at a mark what the run carried there. So the field is
/// the walk's whatever the guesses, and guesses that miss make the batches
/// shorter.
fn walk_in_runs(
    input: &[u8],
    cfg: &SpectralConfig,
    needs: Needs,
    mut frames: Vec<SpectralFrame>,
    run: usize,
    before: usize,
    guess_each: bool,
) -> (SpectralField, usize, usize) {
    let n = input.len();
    let hop = cfg.hop.max(1);
    debug_assert!(run.is_multiple_of(hop), "a run holds whole hops");
    frames.clear();
    let mut boundaries = Vec::new();
    let mut carry = Carry::start(cfg);
    let (mut evals, mut passed) = (0u64, 0usize);
    let (mut guesses, mut met) = (0usize, 0usize);
    let most = crate::cores::count();
    let mut batch = most.max(2);
    let mut alone = 0usize;
    let mut at = 0;
    while at < n {
        let runs = (n - at).div_ceil(run).min(if alone > 0 { 1 } else { batch });
        let end = (at + runs * run).min(n);
        let base = frames.len();
        let known = carry;
        // Where each run of the batch starts to step, and what the walk has
        // seen by then.
        let start = |k: usize| if k == 0 { at } else { between_characters(input, (at + k * run).saturating_sub(before).max(1), at + k * run) };
        let mut seen = crate::filled::filled_taking(runs, 1, run.saturating_mul(SEEN_BYTE_NS), |first, slots| {
            for k in first..first + slots.len() {
                slots.push(if k == 0 { known.seen() } else { seen_in(&input[start(k - 1).min(start(k))..start(k)]) });
            }
        });
        for k in 1..runs {
            seen[k] |= seen[k - 1];
        }
        let afters: Vec<crate::set_once::SetOnce<Carry>> = (0..runs).map(|_run| crate::set_once::SetOnce::new()).collect();
        let walked = crate::filled::extended_in_runs_taking(&mut frames, (end - at).div_ceil(hop), run / hop, hop * WALK_BYTE_NS, |first, slots| {
            let own = at + first * hop;
            let k = first * hop / run;
            let to = (own + run).min(n);
            let before_it = match k {
                0 => Some(known),
                _ if guess_each => None,
                _ => afters[k - 1].get().copied(),
            };
            let part = match before_it {
                Some(carry) => Part { from: own, own, to, begin: 0, carry, against: &[], rests: true },
                None => {
                    let from = start(k);
                    Part { from, own, to, begin: from, carry: guessed_at(input, cfg, needs, seen[k], from..own), against: &[], rests: true }
                }
            };
            let walked = walk_part(input, cfg, needs, &part, true, |frame| slots.push(frame));
            assert!(afters[k].set(walked.after).is_ok(), "a run is walked once");
            (walked, before_it.is_none())
        });
        let (mut guessed_here, mut met_here) = (0, 0);
        for (k, (walked, guessed)) in walked.into_iter().enumerate() {
            let own = at + k * run;
            evals += walked.evals;
            passed += walked.passed;
            guessed_here += usize::from(guessed);
            if k == 0 || walked.at_own.goes_on_as(&carry, own, cfg) {
                met_here += usize::from(guessed);
                boundaries.extend(walked.boundaries);
                carry = walked.after;
                continue;
            }
            // Walked again from what the walk carries here, until it carries what
            // the run carried, from where the run's own bytes are the walk's.
            let part = Part { from: own, own, to: (own + run).min(n), begin: 0, carry, against: &walked.marks, rests: true };
            let mut slot = base + k * (run / hop);
            let again = walk_part(input, cfg, needs, &part, true, |frame| {
                frames[slot] = frame;
                slot += 1;
            });
            evals += again.evals;
            passed += again.passed;
            boundaries.extend(again.boundaries);
            carry = match again.met {
                Some(mark) => {
                    met_here += usize::from(guessed);
                    boundaries.extend_from_slice(&walked.boundaries[walked.marks[mark].placed..]);
                    walked.after
                }
                None => again.after,
            };
        }
        guesses += guessed_here;
        met += met_here;
        if runs == 1 {
            alone = alone.saturating_sub(1);
        } else if guessed_here > 0 && met_here == 0 {
            (batch, alone) = (2, WALK_ALONE);
        } else if met_here < guessed_here {
            batch = met_here + 1;
        } else {
            batch = (batch * 2).min(most.max(2));
        }
        at = end;
    }
    crate::trace::counted("the spectral field: period evaluations", evals);
    crate::trace::counted("the spectral field: bytes of fills passed over", u64::try_from(passed).expect("a byte count within the counter's width"));
    crate::trace::counted("the spectral field: runs walked from a guess", u64::try_from(guesses).expect("a run count within the counter's width"));
    crate::trace::counted("the spectral field: runs whose guess met the walk", u64::try_from(met).expect("a run count within the counter's width"));
    (SpectralField { len: n, hop, frames, boundaries, needs }, guesses, met)
}

/// The first of the bytes from `at` up to `end` that is no UTF-8
/// continuation byte, or `end`: where a reader taken up at `at` starts
/// between characters.
fn between_characters(input: &[u8], at: usize, end: usize) -> usize {
    let mut i = at;
    while i < end && (0x80..=0xBF).contains(&input[i]) {
        i += 1;
    }
    i
}

/// The classes a walk of `bytes` sees, a bit each, and a bit after them where
/// it sees a character of more than one byte that is no class 4: a reading
/// for a guess, from a reader that starts between characters. The
/// continuation bytes `bytes` opens with finish a character that starts
/// before them, and are passed over.
fn seen_in(bytes: &[u8]) -> u8 {
    const ALL: u8 = (1 << (N_CLASSES + 1)) - 1;
    let mut seen = 0u8;
    let mut utf8 = Utf8Classes::default();
    for block in bytes[between_characters(bytes, 0, bytes.len())..].chunks(1 << 9) {
        if utf8.idle() && block.is_ascii() {
            seen |= block.iter().fold(0, |seen, &b| seen | 1 << classify(b));
        } else {
            for &b in block {
                if b < 0x80 && utf8.idle() {
                    seen |= 1 << classify(b);
                } else {
                    for r in utf8.push(b).into_iter().flatten() {
                        seen |= 1 << r.class | u8::from(r.count > 1 && r.class != 4) << N_CLASSES;
                    }
                }
            }
        }
        if seen == ALL {
            break;
        }
    }
    seen
}

/// What a walk is guessed to carry at the first of the bytes `before` a run's
/// own, where it has seen `seen`: [`Carry::guessed`], and the period reading held
/// there, which is the last evaluation's before it, read again.
fn guessed_at(input: &[u8], cfg: &SpectralConfig, needs: Needs, seen: u8, before: std::ops::Range<usize>) -> Carry {
    let mut guess = Carry::guessed(seen, seen_in(&input[before.clone()]), cfg, needs);
    let (pwin, max_lag, period_hop) = period_steps(input.len(), cfg);
    let last = (before.start - 1) / period_hop * period_hop;
    if needs.period && last + 1 >= pwin {
        (guess.period, guess.strength) = PeriodScanner::new(pwin, max_lag).eval(input, last + 1);
    }
    guess
}

/// The window, the lags and the hop the walk reads an input of `n` bytes'
/// periods with: an adaptive hop keeps the autocorrelation's work bounded.
fn period_steps(n: usize, cfg: &SpectralConfig) -> (usize, usize, usize) {
    const PERIOD_OP_BUDGET: usize = 1_000_000_000;
    let pwin = cfg.period_window.max(8);
    let max_lag = cfg.max_lag.clamp(2, pwin / 2);
    let per_eval = pwin.saturating_mul(max_lag).max(1);
    let max_evals = (PERIOD_OP_BUDGET / per_eval).max(1);
    (pwin, max_lag, (n / max_evals).max(cfg.period_hop).max(1))
}

/// Default entropy threshold (x100) above which the lexer treats a
/// sustained run as an opaque blob rather than shredding it into tokens.
pub const BLOB_ENTROPY_PCT: u8 = 85;
/// Minimum length, in bytes, of a high-entropy run before it collapses.
pub const BLOB_MIN_LEN: usize = 48;

/// Whitespace-bounded byte ranges of sustained high-entropy content - the
/// blobs (base64 / hex / packed data) the lexer collapses to one opaque
/// token instead of shredding into garbage word and number tokens.
///
/// A run qualifies when the rolling entropy stays at or above
/// `threshold_pct/100` for at least `min_len` bytes, the threshold raised
/// toward one by the share of the window's bytes inside well-formed
/// multi-byte UTF-8 characters; each qualifying run is then expanded outward
/// to the enclosing whitespace-free span (so the whole blob is one token, not
/// just its high-entropy core), and overlapping spans are merged. Returns
/// ascending, non-overlapping ranges.
///
/// A whitespace byte is never in a run, so a run is inside one
/// whitespace-free span, and a span shorter than `min_len` holds no run that
/// qualifies: the flag pass reads the spans at least `min_len` long and
/// nothing else, and the runs are the ones a pass over every byte finds.
#[must_use]
pub fn high_entropy_runs(input: &[u8], threshold_pct: u8, min_len: usize) -> Vec<(usize, usize)> {
    let n = input.len();
    if n < min_len {
        return Vec::new();
    }
    runs_over_spans(input, &long_spans(input, 0, n, min_len), threshold_pct, min_len)
}

/// [`high_entropy_runs`] inside one whitespace-free span `a..b` of `input`:
/// the runs the whole-input pass finds there, since the flag pass seeds its
/// window from the bytes before `a` and a run never crosses whitespace. A
/// span shorter than `min_len` holds none.
#[must_use]
pub fn high_entropy_runs_in_span(
    input: &[u8],
    a: usize,
    b: usize,
    threshold_pct: u8,
    min_len: usize,
) -> Vec<(usize, usize)> {
    if b - a < min_len {
        return Vec::new();
    }
    runs_over_spans(input, &[(a, b)], threshold_pct, min_len)
}

/// [`high_entropy_runs`] inside `input[from..to]`, a stretch that may hold
/// whitespace: the runs the whole-input pass finds there, read over the
/// whitespace-free spans inside the stretch one by one as that pass reads
/// them, each seeded from the bytes before it. A stretch shorter than
/// `min_len` holds none.
#[must_use]
pub fn high_entropy_runs_within(
    input: &[u8],
    from: usize,
    to: usize,
    threshold_pct: u8,
    min_len: usize,
) -> Vec<(usize, usize)> {
    if to - from < min_len {
        return Vec::new();
    }
    runs_over_spans(input, &long_spans(input, from, to, min_len), threshold_pct, min_len)
}

/// The bytes a stretch of [`BlobRuns`] reads before it ends at the next
/// whitespace.
const BLOB_STRETCH: usize = 1 << 20;

/// [`high_entropy_runs`] a stretch at a time, in order, each run found as it
/// is asked for. A stretch reads about a megabyte and on to the next
/// whitespace byte, which no run crosses, so its runs are the runs the
/// whole-input pass finds inside it, and the spans of one stretch are all
/// that is held.
pub struct BlobRuns<'a> {
    input: &'a [u8],
    threshold_pct: u8,
    min_len: usize,
    stretch: usize,
    /// Where the next stretch starts: the input's start, or a whitespace byte.
    at: usize,
    runs: std::vec::IntoIter<(usize, usize)>,
}

impl<'a> BlobRuns<'a> {
    /// The runs [`high_entropy_runs`] gives for `input`, `threshold_pct` and
    /// `min_len`.
    #[must_use]
    pub fn new(input: &'a [u8], threshold_pct: u8, min_len: usize) -> BlobRuns<'a> {
        BlobRuns::with_stretch(input, threshold_pct, min_len, BLOB_STRETCH)
    }

    fn with_stretch(input: &'a [u8], threshold_pct: u8, min_len: usize, stretch: usize) -> BlobRuns<'a> {
        BlobRuns { input, threshold_pct, min_len, stretch: stretch.max(1), at: 0, runs: Vec::new().into_iter() }
    }
}

impl Iterator for BlobRuns<'_> {
    type Item = (usize, usize);

    fn next(&mut self) -> Option<(usize, usize)> {
        loop {
            if let Some(run) = self.runs.next() {
                return Some(run);
            }
            let n = self.input.len();
            if self.at >= n || n < self.min_len {
                return None;
            }
            let mut to = self.at.saturating_add(self.stretch).min(n);
            to += crate::byte_simd::nonspace_run(&self.input[to..]);
            let spans = long_spans(self.input, self.at, to, self.min_len);
            self.runs = runs_over_spans(self.input, &spans, self.threshold_pct, self.min_len).into_iter();
            self.at = to;
        }
    }
}

/// The qualifying runs inside `spans`, the long spans of `input` in order,
/// from the flag pass over each: maximal high-entropy runs of at least
/// `min_len`, closed as the scan leaves them rather than marked per byte and
/// collected in a second pass. A span's end closes the run reaching it, as
/// the whitespace byte there would.
fn runs_over_spans(
    input: &[u8],
    spans: &[(usize, usize)],
    threshold_pct: u8,
    min_len: usize,
) -> Vec<(usize, usize)> {
    let mut raw: Vec<(usize, usize)> = Vec::new();
    for &(a, b) in spans {
        // Every run inside this span expands to the same enclosing
        // whitespace-free span, because the span holds no whitespace to stop
        // the expansion anywhere inside it. Reading it once a span rather than
        // once a run is what keeps this linear: the walk is a byte at a time
        // to the nearest whitespace either side, so on an input that has none
        // it reaches the input's own ends, and doing that per run makes the
        // pass quadratic in the number of runs.
        if holds_a_run(input, a, b, threshold_pct, min_len) {
            raw.push(whitespace_free_span(input, a, b));
        }
    }
    merge_spans(raw)
}

/// Whether the flag pass over `input[from..to]`, seeded from the bytes
/// before `from`, meets a high-entropy run at least `min_len` long; a run
/// still open at `to` counts by the length it has reached there.
fn holds_a_run(input: &[u8], from: usize, to: usize, threshold_pct: u8, min_len: usize) -> bool {
    let mut qualifies = false;
    let mut run_start: Option<usize> = None;
    entropy_flags(input, from, to, threshold_pct, |i, hi| match (hi, run_start) {
        (true, None) => run_start = Some(i),
        (false, Some(rs)) => {
            qualifies |= i - rs >= min_len;
            run_start = None;
        }
        _ => {}
    });
    if let Some(rs) = run_start {
        qualifies |= to - rs >= min_len;
    }
    qualifies
}

/// [`runs_over_spans`] across the cores. The spans are cut into pieces of at
/// most `leaf_bytes` and consecutive pieces gathered into leaves of about that
/// many bytes between them; a piece reads its bytes and `min_len` past its
/// cut, so a run crossing a cut is seen at least `min_len` long by the piece
/// it starts in, and a span qualifies where any piece of it does. Every run
/// starts in some piece, so the spans found are the spans the pass over
/// whole spans finds. A single leaf runs that pass itself.
fn runs_over_spans_across(
    input: &[u8],
    spans: &[(usize, usize)],
    threshold_pct: u8,
    min_len: usize,
    least_a_leaf: usize,
) -> Vec<(usize, usize)> {
    use flynnel::JobPlan;
    use flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf;

    let span_bytes: usize = spans.iter().map(|&(a, b)| b - a).sum();
    let cores = crate::cores::count();
    let leaf_bytes = span_bytes.div_ceil(cores * 4).max(least_a_leaf).max(1);
    // A piece is a span's index and the part of it the piece reads before
    // its reach past the cut.
    let mut pieces: Vec<(usize, usize, usize)> = Vec::new();
    for (k, &(a, b)) in spans.iter().enumerate() {
        let mut p = a;
        while p < b {
            let q = (p + leaf_bytes).min(b);
            pieces.push((k, p, q));
            p = q;
        }
    }
    // A leaf is a range of consecutive pieces closed once it holds
    // `leaf_bytes`.
    let mut leaves: Vec<(usize, usize)> = Vec::new();
    let mut held = 0usize;
    let mut first = 0usize;
    for (i, &(_, p, q)) in pieces.iter().enumerate() {
        held += q - p;
        if held >= leaf_bytes {
            leaves.push((first, i + 1));
            first = i + 1;
            held = 0;
        }
    }
    if first < pieces.len() {
        leaves.push((first, pieces.len()));
    }
    if leaves.len() <= 1 {
        return runs_over_spans(input, spans, threshold_pct, min_len);
    }
    let mut found: Vec<Vec<usize>> = vec![Vec::new(); leaves.len()];
    // What a leaf costs, for the pool's own choice between the cores and
    // inline: the pass over whole spans read 0.315 ms over the 72,972 span
    // bytes of this crate's own src, 4.32 ns a byte.
    let per_leaf_ns = (leaf_bytes as u64 * 4320 / 1000).min(u64::from(u32::MAX)) as u32;
    let plan = JobPlan::new(0, leaves.len() as u32)
        .with_leaf_shape(flynnel::LeafShape::Streaming)
        .with_estimated_per_item_ns(per_leaf_ns);
    for_each_chunk_indexed_min_leaf(&plan, &mut found, 1, |start, slots| {
        for (i, slot) in slots.iter_mut().enumerate() {
            let (lo, hi) = leaves[start + i];
            for &(k, p, q) in &pieces[lo..hi] {
                let reach = (q + min_len).min(spans[k].1);
                if slot.last() != Some(&k) && holds_a_run(input, p, reach, threshold_pct, min_len) {
                    slot.push(k);
                }
            }
        }
    });
    let mut qualifies = vec![false; spans.len()];
    for k in found.into_iter().flatten() {
        qualifies[k] = true;
    }
    let raw = spans
        .iter()
        .zip(qualifies)
        .filter(|&(_, q)| q)
        .map(|(&(a, b), _)| whitespace_free_span(input, a, b))
        .collect();
    merge_spans(raw)
}

/// Bytes a leaf of the span finder across the cores holds, at the least. The
/// per-byte work is a fraction of a nanosecond, so a leaf below this is
/// dispatch rather than work.
const ENTROPY_FLAGS_MIN_LEAF: usize = 64 * 1024;

/// Bytes a leaf of the runs over the spans across the cores holds, at the
/// least. Measured by `where_the_time_goes` on a 24-thread box, 64 kB
/// against 16 kB and 8 kB: over the 72,972 span bytes of this crate's own
/// src the runs over the spans read 0.400, 0.146 and 0.089 ms a scan, over
/// the 107,637 of real_code.txt 0.288, 0.120 and 0.103, and over the 400,754
/// of train_corpus.txt 0.488 and 0.226 at 64 kB and 16 kB; the walls of the
/// scans around them did not tell 16 kB from 8 kB.
const ENTROPY_RUNS_MIN_LEAF: usize = 8 * 1024;

/// [`high_entropy_runs`] across cores: the long spans found across the
/// cores, then the flag pass over them across the cores, reading only the
/// spans' bytes. A byte's flag depends on the sixty-four bytes up to it, the
/// three before those and the rest of the character it ends in, and nothing
/// else, so a piece seeded from the bytes before its start reads exactly what
/// the whole-stream pass reads there. Byte-identical to the serial form.
#[must_use]
pub fn high_entropy_runs_parallel(input: &[u8], threshold_pct: u8, min_len: usize) -> Vec<(usize, usize)> {
    let n = input.len();
    if n < min_len {
        return Vec::new();
    }
    // Each part is a phase entered once a call, so the table's cost reads by
    // part.
    let spanning = crate::trace::phase("the blob table: the long spans");
    let spans = long_spans_across(input, min_len, ENTROPY_FLAGS_MIN_LEAF);
    let span_bytes: usize = spans.iter().map(|&(a, b)| b - a).sum();
    drop(spanning);
    crate::trace::counted("the blob table: bytes in the long spans", span_bytes as u64);
    let _running = crate::trace::phase("the blob table: the runs over the spans");
    runs_over_spans_across(input, &spans, threshold_pct, min_len, ENTROPY_RUNS_MIN_LEAF)
}

/// [`high_entropy_runs`] inside the `stretches` of `input`, ascending and apart,
/// each beginning the input or right after a whitespace byte: the runs the
/// whole-input pass finds there, each stretch read on to the end of the
/// whitespace-free span it ends inside. The long spans are found one stretch
/// after another, and the flag pass over them runs across the cores.
pub(crate) fn high_entropy_runs_in_stretches(
    input: &[u8],
    stretches: &[(usize, usize)],
    threshold_pct: u8,
    min_len: usize,
) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    for &(from, to) in stretches {
        let inside = to > from && !input[to - 1].is_ascii_whitespace();
        let to = if inside { to + crate::byte_simd::nonspace_run(&input[to..]) } else { to };
        spans.extend(long_spans(input, from, to, min_len));
    }
    runs_over_spans_across(input, &spans, threshold_pct, min_len, ENTROPY_RUNS_MIN_LEAF)
}

/// The high-entropy flag of each byte of `input[from..to]`, in order, to
/// `emit`.
///
/// The rolling window is the sixty-four bytes up to and including the byte,
/// so the pass seeds it from the bytes before `from` and a range starting
/// mid-stream reads exactly what a whole-stream pass reads there; whether a
/// window byte is inside a multi-byte character is read from the bytes
/// around it, never from where the pass began.
///
/// The flag pass, compiled for whatever instruction set this CPU reports.
///
/// The body is a serial recurrence - a 256-bin histogram updated in place
/// and a running sum carried across bytes - so there is no vector loop here
/// to write by hand. What a wider target gains it is scalar: the newer
/// addressing and bit-manipulation forms, and a better lowering of the
/// float work per byte. `#[target_feature]` grants the whole instruction
/// set to the function it marks, so the same source compiled behind each
/// gate is enough to collect that, with no intrinsics.
///
/// Every rung runs the identical body and must agree flag for flag; the
/// gate is the only thing that differs between them, which is what
/// `entropy_flags_ladder_agrees` checks.
///
/// The ladder descends AVX-512, AVX2, SSE2, scalar, and every rung is
/// present in every binary: the build stays portable and the CPU decides.
/// SSE2 is architectural on x86-64 so that rung always applies there, and
/// the scalar body is what runs on every other architecture.
///
/// Calling a `#[target_feature]` function on a CPU without the feature is
/// undefined behavior. [`crate::isa::tier`] discharges that precondition,
/// reporting the rungs this CPU can run from a probe resolved once for the
/// process.
#[allow(unsafe_code)]
fn entropy_flags(
    input: &[u8],
    from: usize,
    to: usize,
    threshold_pct: u8,
    emit: impl FnMut(usize, bool),
) {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY on each arm: `crate::isa::tier` reports the rungs this CPU
        // can run, and a rung implies every rung below it, so reaching an
        // arm is the guarantee that its features are present.
        match crate::isa::tier() {
            crate::isa::Tier::V4 => {
                return unsafe { entropy_flags_avx512(input, from, to, threshold_pct, emit) };
            }
            crate::isa::Tier::V3 => {
                return unsafe { entropy_flags_avx2(input, from, to, threshold_pct, emit) };
            }
            crate::isa::Tier::V2 | crate::isa::Tier::V1 => {
                return unsafe { entropy_flags_sse2(input, from, to, threshold_pct, emit) };
            }
            crate::isa::Tier::Neon | crate::isa::Tier::Scalar => {}
        }
    }
    entropy_flags_impl(input, from, to, threshold_pct, emit);
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
#[target_feature(enable = "avx512f", enable = "avx512bw")]
unsafe fn entropy_flags_avx512(
    input: &[u8],
    from: usize,
    to: usize,
    threshold_pct: u8,
    emit: impl FnMut(usize, bool),
) {
    entropy_flags_impl(input, from, to, threshold_pct, emit);
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
#[target_feature(enable = "avx2", enable = "bmi2")]
unsafe fn entropy_flags_avx2(
    input: &[u8],
    from: usize,
    to: usize,
    threshold_pct: u8,
    emit: impl FnMut(usize, bool),
) {
    entropy_flags_impl(input, from, to, threshold_pct, emit);
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
#[target_feature(enable = "sse2")]
unsafe fn entropy_flags_sse2(
    input: &[u8],
    from: usize,
    to: usize,
    threshold_pct: u8,
    emit: impl FnMut(usize, bool),
) {
    entropy_flags_impl(input, from, to, threshold_pct, emit);
}

// Inlined into each gated wrapper so the body is compiled once per target,
// rather than called across a boundary that would keep it at baseline.
#[inline(always)]
fn entropy_flags_impl(input: &[u8], from: usize, to: usize, threshold_pct: u8, mut emit: impl FnMut(usize, bool)) {
    let w = 64usize;
    let mut hist = [0u32; 256];
    // The window's `sum c*log2(c)`, in fixed point (see `FIXED_LOG_SCALE`).
    let mut s = 0i64;
    let entropy_norm = (w.min(256) as f32).max(2.0).log2();
    let thr = f32::from(threshold_pct) / 100.0;
    // The window is full after `w` bytes and stays full, so `log2(nwin)` is
    // one constant for all but the first `w` positions - it was a libm call
    // per byte computing the same number. The reciprocal goes with it, since
    // dividing by the window is the other per-byte constant; it carries the
    // fixed-point scale so the sum converts in the same multiply.
    let full_log2 = (w as f64).log2();
    let full_recip = 1.0 / (w as f64 * FIXED_LOG_SCALE);
    // The entropy of a full window is a function of `s` alone, and every
    // step of it - the product, the subtraction, the narrowing to f32, the
    // division - is monotone in `s`, so the positions where it clears the
    // threshold are exactly the `s` at or below one boundary. That boundary
    // is found once from the same expression the partial window evaluates,
    // and a full-window byte then compares `s` to it: no float work per byte,
    // and the same flag the expression would give.
    let full_high = |s: i64| (full_log2 - s as f64 * full_recip) as f32 / entropy_norm >= thr;
    let s_high_max: i64 = {
        // Sixty-four bytes give at most `64 * log2(64)` in sum, and no
        // count table sum is negative, so the boundary is in this range or
        // below it entirely.
        let (mut lo, mut hi) = (-1i64, (w as i64) * 6 * FIXED_LOG_SCALE as i64 + 1);
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if full_high(mid) { lo = mid } else { hi = mid }
        }
        lo
    };
    // The tables resolve their locks once here rather than on each lookup
    // every byte makes.
    let lut = fixed_log_table();
    let dlut = fixed_log_delta_table();
    // Which window slots hold a byte inside a well-formed multi-byte
    // character, one bit a slot, and how many do. Text in a script written in
    // such characters spreads each one over continuation bytes that cycle
    // through sixty-four values, so the threshold rises toward one with their
    // share: `thr + (1 - thr) * share`. A window holding none compares as
    // the threshold alone does.
    let mut wide_bits = 0u64;
    let mut wide_count = 0u32;
    let mut wide_until = 0usize;
    let mut is_wide = |j: usize| -> bool {
        if j < wide_until {
            return true;
        }
        match multibyte_char_at(input, j) {
            Some((_, end)) => {
                wide_until = end;
                true
            }
            None => false,
        }
    };
    for (j, &b) in input.iter().enumerate().take(from).skip(from.saturating_sub(w)) {
        let nb = hist[b as usize];
        hist[b as usize] = nb + 1;
        s += fixed_term(lut, nb + 1) - fixed_term(lut, nb);
        if is_wide(j) {
            wide_bits |= 1 << (j % w);
            wide_count += 1;
        }
    }
    for i in from..to {
        let b = input[i] as usize;
        let nb = hist[b];
        hist[b] = nb + 1;
        // Counts stay within the window, so both deltas are in the table.
        let mut delta = dlut[nb as usize];
        let slot = 1u64 << (i % w);
        if i >= w {
            let ob = input[i - w] as usize;
            let oc = hist[ob];
            hist[ob] = oc - 1;
            delta -= dlut[(oc - 1) as usize];
            if wide_bits & slot != 0 {
                wide_bits &= !slot;
                wide_count -= 1;
            }
        }
        s += delta;
        if is_wide(i) {
            wide_bits |= slot;
            wide_count += 1;
        }
        let high = if wide_count == 0 {
            if i + 1 >= w {
                s <= s_high_max
            } else {
                let nwin = f64::from((i + 1) as u32);
                (nwin.log2() - s as f64 * (1.0 / (nwin * FIXED_LOG_SCALE))) as f32 / entropy_norm >= thr
            }
        } else {
            let nwin = (i + 1).min(w);
            let (log_nwin, recip) = if nwin == w {
                (full_log2, full_recip)
            } else {
                let nw = f64::from(nwin as u32);
                (nw.log2(), 1.0 / (nw * FIXED_LOG_SCALE))
            };
            let share = wide_count as f32 / nwin as f32;
            (log_nwin - s as f64 * recip) as f32 / entropy_norm >= thr + (1.0 - thr) * share
        };
        // A whitespace byte is never part of a run. The window trails the
        // cursor, so it stays blob-dominated for up to `w` bytes past a blob's
        // end; without this the run continues over the separator into the text
        // after it, and the returned span is neither whitespace-free nor
        // confined to one line.
        emit(i, high && !input[i].is_ascii_whitespace());
    }
}

/// The well-formed multi-byte UTF-8 character holding byte `j` of `input`,
/// as `[start, end)`, or `None` for an ASCII byte or a byte not part of a
/// well-formed character. Read from the at most three bytes before `j` and the
/// character's own bytes, so every pass over `input` reads the same answer
/// whatever byte it starts from.
fn multibyte_char_at(input: &[u8], j: usize) -> Option<(usize, usize)> {
    if input[j] < 0x80 {
        return None;
    }
    let mut start = j;
    while (0x80..=0xBF).contains(&input[start]) {
        if start == 0 || j - start == 3 {
            return None;
        }
        start -= 1;
    }
    let len = match input[start] {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return None,
    };
    let end = start + len;
    (j < end && end <= input.len() && std::str::from_utf8(&input[start..end]).is_ok()).then_some((start, end))
}

/// The run `[rs, re)` expanded outward to the enclosing whitespace-free
/// span, so the whole blob is one token rather than just its high-entropy
/// core.
fn whitespace_free_span(input: &[u8], rs: usize, re: usize) -> (usize, usize) {
    let mut a = rs;
    while a > 0 && !input[a - 1].is_ascii_whitespace() {
        a -= 1;
    }
    let mut b = re;
    while b < input.len() && !input[b].is_ascii_whitespace() {
        b += 1;
    }
    (a, b)
}

/// The parts inside `[from, to)` of the whitespace-free spans of `input` at
/// least `min_len` bytes long, ascending. The span scan runs over the range
/// widened by `min_len` on each side, so a span crossing the range's edge is
/// measured to at least `min_len` before it is cut to the range, which
/// decides "at least `min_len`" exactly while reading a bounded distance
/// outside it.
fn long_spans(input: &[u8], from: usize, to: usize, min_len: usize) -> Vec<(usize, usize)> {
    let lo = from.saturating_sub(min_len);
    let hi = (to + min_len).min(input.len());
    crate::byte_simd::nonspace_spans_at_least(&input[lo..hi], min_len)
        .into_iter()
        .filter_map(|(a, b)| {
            let (a, b) = ((lo + a).max(from), (lo + b).min(to));
            (a < b).then_some((a, b))
        })
        .collect()
}

/// [`long_spans`] over the whole input across the cores: each leaf reads its
/// range as `long_spans` reads one - widened by `min_len` each side and cut
/// to the range - so a span crossing a cut arrives from both sides as two
/// pieces that touch, and the merge joins them back into the one span the
/// pass over the whole input reports. Every piece is a part of a span that
/// pass reports and every such span is covered, so the two agree exactly.
///
/// Each leaf takes at least `least_a_leaf` bytes; the input is read once
/// plus `min_len` twice a cut.
fn long_spans_across(input: &[u8], min_len: usize, least_a_leaf: usize) -> Vec<(usize, usize)> {
    use flynnel::JobPlan;
    use flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf;

    let n = input.len();
    let cores = crate::cores::count();
    let leaf_bytes = n.div_ceil(cores * 4).max(least_a_leaf).max(1);
    let leaves = n.div_ceil(leaf_bytes);
    if leaves <= 1 {
        return long_spans(input, 0, n, min_len);
    }
    let mut found: Vec<Vec<(usize, usize)>> = vec![Vec::new(); leaves];
    // What a leaf costs, for the pool's own choice between running the
    // leaves across the cores and inline: the pass over the whole input read
    // 539.74 us over 3,688,563 bytes of this crate's own src, 0.146 ns a byte.
    let per_leaf_ns = (leaf_bytes as u64 * 146 / 1000).min(u64::from(u32::MAX)) as u32;
    let plan = JobPlan::new(0, leaves as u32)
        .with_leaf_shape(flynnel::LeafShape::Streaming)
        .with_estimated_per_item_ns(per_leaf_ns);
    for_each_chunk_indexed_min_leaf(&plan, &mut found, 1, |start, slots| {
        for (i, slot) in slots.iter_mut().enumerate() {
            let from = (start + i) * leaf_bytes;
            let to = (from + leaf_bytes).min(n);
            *slot = long_spans(input, from, to, min_len);
        }
    });
    merge_spans(found.into_iter().flatten().collect())
}

/// Merge ascending spans that touch or overlap.
fn merge_spans(raw: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (a, b) in raw {
        if let Some(last) = runs.last_mut()
            && a <= last.1
        {
            last.1 = last.1.max(b);
        } else {
            runs.push((a, b));
        }
    }
    runs
}

/// The intrinsic region split of an analyzed field: the input segmented at
/// change-point boundaries, each segment classified by its pooled texture,
/// with adjacent same-texture segments merged. This is the dictionary-free,
/// fence-free alternative to marker-based region detection - the
/// prose/code/math/data split a literate-document consumer (`trimodal`,
/// `bundle`, `binpos`) needs, derived from the bytes alone.
#[must_use]
pub fn regions(field: &SpectralField) -> Vec<(usize, usize, Texture)> {
    if field.len == 0 {
        return Vec::new();
    }
    let mut cuts: Vec<usize> = Vec::with_capacity(field.boundaries.len() + 2);
    cuts.push(0);
    cuts.extend(field.boundaries.iter().copied());
    cuts.push(field.len);
    cuts.dedup();
    let mut out: Vec<(usize, usize, Texture)> = Vec::new();
    for w in cuts.windows(2) {
        let (s, e) = (w[0], w[1]);
        if e <= s {
            continue;
        }
        let tex = texture_of(&field.signature(s, e));
        if let Some(last) = out.last_mut()
            && last.2 == tex
        {
            last.1 = e;
        } else {
            out.push((s, e, tex));
        }
    }
    out
}

/// Code-tuned region classification - the code analog of [`regions`]. Splits
/// `input` at its spectral change-points and labels each span by its
/// [`CodeTexture`] (code / blob / prose / numeric), computed from a FRESH
/// spectral pass over only that span so a region's label cannot bleed across
/// its boundary the way the causal per-byte reader does. For consumers that
/// need the code {code, blob, prose, numeric} split rather than the generic
/// {prose, code, math, data} one - disassembly code-vs-data, packed-region
/// detection, and the construct layer's region texture. Adjacent same-texture
/// spans are merged.
#[must_use]
pub fn code_regions(input: &[u8]) -> Vec<(usize, usize, CodeTexture)> {
    code_regions_with(input, &SpectralConfig::default())
}

/// From this many bytes the spans of a code-texture map are read across the
/// cores: fewer are read in less time than a process takes to start the pool.
const SPANS_ACROSS_FROM: usize = 1 << 18;

/// [`code_regions`] split at the change-points `cfg` places. Each span's
/// texture is still read by a fresh default pass over its own bytes.
#[must_use]
pub fn code_regions_with(input: &[u8], cfg: &SpectralConfig) -> Vec<(usize, usize, CodeTexture)> {
    let field = analyze_needing(input, cfg, Needs::boundaries());
    if field.len == 0 {
        return Vec::new();
    }
    let mut cuts: Vec<usize> = Vec::with_capacity(field.boundaries.len() + 4);
    cuts.push(0);
    cuts.extend(field.boundaries.iter().copied());
    // Isolate packed / base64 / hex runs as their own regions: the change-point
    // detector alone gives a coarse span that absorbs the surrounding code into
    // a blob-dominated region, so add the sharp `high_entropy_runs` bounds.
    for (s, e) in high_entropy_runs(input, BLOB_ENTROPY_PCT, BLOB_MIN_LEN) {
        cuts.push(s);
        cuts.push(e);
    }
    cuts.push(field.len);
    cuts.sort_unstable();
    cuts.dedup();
    let mut spans: Vec<(usize, usize, CodeTexture)> = cuts.windows(2).map(|w| (w[0], w[1], CodeTexture::Mixed)).collect();
    // Each span's texture is of its own bytes, so the spans of a long input are
    // read across the cores. A byte's reading takes about ten nanoseconds.
    let read = |(s, e, texture): &mut (usize, usize, CodeTexture)| {
        let field = analyze_needing(&input[*s..*e], &SpectralConfig::default(), Needs::texture());
        *texture = code_texture(&field.signature(0, *e - *s));
    };
    if input.len() < SPANS_ACROSS_FROM || spans.len() < 2 {
        spans.iter_mut().for_each(read);
    } else {
        let plan = crate::filled::plan_taking(spans.len(), (input.len() / spans.len()).saturating_mul(10));
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut spans, 1, |_, part| part.iter_mut().for_each(read));
    }
    let mut out: Vec<(usize, usize, CodeTexture)> = Vec::new();
    for (s, e, texture) in spans {
        if let Some(last) = out.last_mut()
            && last.2 == texture
        {
            last.1 = e;
        } else {
            out.push((s, e, texture));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A generator of bits from `seed`, the same at every run.
    fn bits_from(seed: u64) -> impl FnMut() -> u64 {
        let mut state = seed;
        move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        }
    }

    /// Base64 runs of every length around the least a blob takes, between words
    /// and newlines; the same bytes with every whitespace byte taken out; and
    /// bytes from a generator, whitespace wherever it puts some.
    fn blob_inputs() -> [Vec<u8>; 3] {
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut next = bits_from(0x2545_F491_4F6C_DD1D);
        let mut lines = Vec::new();
        for line in 0..300usize {
            lines.extend_from_slice(format!("line {line}: ").as_bytes());
            for _ in 0..(20 + line % 120) {
                lines.push(alphabet[(next() % 64) as usize]);
            }
            lines.extend_from_slice(if line % 7 == 0 { b"\n\n" } else { b" end\n" });
        }
        let unbroken: Vec<u8> = lines.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
        let noise: Vec<u8> = (0..100_000).map(|_| (next() >> 24) as u8).collect();
        [lines, unbroken, noise]
    }

    #[test]
    fn the_blob_table_read_a_stretch_at_a_time_is_the_table_read_whole() {
        let [lines, unbroken, noise] = blob_inputs();
        let inputs: [&[u8]; 6] = [&lines, &unbroken, &noise, include_bytes!("spectral.rs"), b"", b"short"];
        assert!(!high_entropy_runs(&lines, BLOB_ENTROPY_PCT, BLOB_MIN_LEN).is_empty(), "the base64 lines hold blobs");
        for input in inputs {
            let whole = high_entropy_runs(input, BLOB_ENTROPY_PCT, BLOB_MIN_LEN);
            for stretch in [1, 2, 7, 48, 100, 4096, BLOB_STRETCH] {
                let streamed: Vec<(usize, usize)> = BlobRuns::with_stretch(input, BLOB_ENTROPY_PCT, BLOB_MIN_LEN, stretch).collect();
                assert_eq!(streamed, whole, "{} bytes in stretches of {stretch}", input.len());
            }
            assert_eq!(BlobRuns::new(input, BLOB_ENTROPY_PCT, BLOB_MIN_LEN).collect::<Vec<_>>(), whole);
        }
    }

    /// The runs read in stretches, each from the input's start or a byte after
    /// whitespace to anywhere, are the whole table's that start in one.
    #[test]
    fn the_blob_runs_in_stretches_are_the_tables_there() {
        let [lines, unbroken, noise] = blob_inputs();
        let inputs: [&[u8]; 6] = [&lines, &unbroken, &noise, include_bytes!("spectral.rs"), b"", b"short"];
        let mut next = bits_from(0x9E37_79B9_7F4A_7C15);
        let mut found = 0;
        for input in inputs {
            let n = input.len();
            let whole = high_entropy_runs(input, BLOB_ENTROPY_PCT, BLOB_MIN_LEN);
            for longest in [40u64, 300, 5_000, 200_000] {
                let mut stretches: Vec<(usize, usize)> = Vec::new();
                let mut from = 0;
                while from < n {
                    let to = (from + (next() % longest) as usize).min(n);
                    if !next().is_multiple_of(3) {
                        stretches.push((from, to));
                    }
                    from = match input[to..].iter().position(u8::is_ascii_whitespace) {
                        Some(k) => to + k + 1,
                        None => n,
                    };
                }
                let want: Vec<(usize, usize)> = whole
                    .iter()
                    .copied()
                    .filter(|&(start, _)| stretches.iter().any(|&(from, to)| from <= start && start < to))
                    .collect();
                let got = high_entropy_runs_in_stretches(input, &stretches, BLOB_ENTROPY_PCT, BLOB_MIN_LEN);
                assert_eq!(got, want, "{n} bytes, {} stretches of up to {longest}", stretches.len());
                found += got.len();
            }
        }
        assert!(found > 100, "{found} runs in the stretches");
    }

    #[test]
    fn the_sliding_scanner_agrees_with_the_one_shot_reading() {
        // Two implementations of one reading, so they are held against each
        // other rather than each against itself. The scanner slides exact
        // integer cross-sums; dominant_period rebuilds a centered f32 dot
        // product. They must pick the same lag.
        let csv: Vec<u8> = (0..300)
            .flat_map(|i| format!("{:03},{:03},{:03}\n", i % 1000, (i * 7) % 1000, (i * 13) % 1000).into_bytes())
            .collect();
        let prose: Vec<u8> = "it was the best of times it was the worst of times it was the age of wisdom "
            .bytes().cycle().take(9000).collect();
        let mut x = 0x1234_5678u32;
        let noise: Vec<u8> = (0..9000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x & 0xff) as u8
            })
            .collect();

        for (tag, data) in [("csv", csv), ("prose", prose), ("noise", noise)] {
            let (win, lag, hop) = (512usize, 128usize, 64usize);
            let mut scan = PeriodScanner::new(win, lag);
            // A block of 700 bytes, refilled every few windows, reads each
            // window bit for bit as the block of 64 KiB does.
            let mut refilled = PeriodScanner::with_block(win, lag, 700);
            let mut end = win;
            let mut checked = 0u32;
            while end <= data.len() {
                let (want, want_st) = dominant_period(&data[end - win..end], lag);
                let (got, got_st) = scan.eval(&data, end);
                assert_eq!(refilled.eval(&data, end), (got, got_st), "{tag} at {end}: a refilled block reads the same");
                assert_eq!(got, want, "{tag} at {end}: lag disagrees");
                assert!(
                    (got_st - want_st).abs() < 1e-3,
                    "{tag} at {end}: strength {got_st} vs {want_st}"
                );
                checked += 1;
                end += hop;
            }
            assert!(checked > 10, "{tag}: the sweep must actually compare windows");
        }
    }

    #[test]
    fn the_scanner_reseeds_rather_than_sliding_past_a_whole_window() {
        // A jump wider than the window leaves nothing to reuse, and the two
        // correction ranges would overlap; it must rebuild instead.
        let data: Vec<u8> =
            (0..4000).map(|i: usize| b"abcd12"[i % 6]).collect();
        let win = 256usize;
        let mut scan = PeriodScanner::new(win, 64);
        // Evaluate, then jump far past the window, then evaluate again.
        let a = scan.eval(&data, win);
        let far = scan.eval(&data, 3000);
        let fresh = dominant_period(&data[3000 - win..3000], 64);
        assert_eq!(far.0, fresh.0, "a reseeded window reads as a fresh one");
        assert_eq!(a.0, 6, "the six-byte cycle is found either way");
    }

    #[test]
    fn csv_rows_have_a_dominant_period() {
        // "a,b,c\n" is a 6-byte period; autocorrelation must recover it.
        let mut input = Vec::new();
        for _ in 0..200 {
            input.extend_from_slice(b"a,b,c\n");
        }
        let field = analyze(&input);
        assert!(
            field.frames.iter().any(|f| f.period == 6 && f.period_strength > 0.3),
            "expected a frame with period 6; got periods {:?}",
            field.frames.iter().map(|f| f.period).collect::<Vec<_>>()
        );
    }

    #[test]
    fn base64_blob_reads_high_entropy() {
        let alpha = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let blob: Vec<u8> = (0..800).map(|i| alpha[(i * 7 + i * i * 13) % 64]).collect();
        let field = analyze(&blob);
        let max_e = field.frames.iter().map(|f| f.entropy).fold(0.0f32, f32::max);
        assert!(max_e > 0.7, "base64 blob should read high entropy; max was {max_e}");
    }

    #[test]
    fn prose_and_code_classify_distinctly() {
        let prose = b"the quick brown fox jumps over the lazy dog and then the dog sleeps well into the warm afternoon while the fox wanders off across the wide green field again";
        let code = b"fn f(x){let y=x+1;return y*2;} fn g(a,b){if(a>b){a-=b;}else{b-=a;} return a;} struct P{x:i32,y:i32}";
        let pf = analyze(prose);
        let cf = analyze(code);
        let pt = texture_of(&pf.signature(0, prose.len()));
        let ct = texture_of(&cf.signature(0, code.len()));
        assert_eq!(pt, Texture::Prose, "prose misclassified as {}", pt.label());
        assert_eq!(ct, Texture::Code, "code misclassified as {}", ct.label());
    }

    #[test]
    fn repeated_template_drops_in_novelty() {
        let mut input = Vec::new();
        for _ in 0..200 {
            input.extend_from_slice(b"INFO: request handled ok\n");
        }
        let field = analyze(&input);
        let n = field.frames.len();
        assert!(n >= 4, "need several frames");
        let first: f32 = field.frames[..n / 4].iter().map(|f| f.novelty).sum::<f32>()
            / (n / 4).max(1) as f32;
        let last: f32 = field.frames[3 * n / 4..].iter().map(|f| f.novelty).sum::<f32>()
            / (n - 3 * n / 4).max(1) as f32;
        assert!(last < first, "novelty should drop on repetition: first {first}, last {last}");
    }

    #[test]
    fn regime_switch_records_a_change_point() {
        // Three 300-byte regimes: letters, digits, punctuation. The reader
        // should mark a boundary near each switch (300 and 600).
        let mut input = Vec::new();
        input.extend(std::iter::repeat_n(b'a', 300));
        input.extend(std::iter::repeat_n(b'7', 300));
        input.extend(std::iter::repeat_n(b'#', 300));
        let field = analyze(&input);
        assert!(field.boundary_near(300, 24), "no change-point near 300: {:?}", field.boundaries);
        assert!(field.boundary_near(600, 24), "no change-point near 600: {:?}", field.boundaries);
    }

    #[test]
    fn a_regime_switch_is_found_past_the_settling_of_the_bias_corrections() {
        // Each clock's bias correction is `1 / (1 - a^(t+1))`, and the power it
        // subtracts falls under the last bit of an f32 beside one a couple of
        // thousand bytes in; from there the correction is exactly one and the
        // reading takes the settled path. Five 4000-byte regimes put every
        // switch but the first past that point, which is where the longer part
        // of any real input is read.
        let mut input = Vec::new();
        for b in *b"a7#a7" {
            input.extend(std::iter::repeat_n(b, 4000));
        }
        let field = analyze(&input);
        for at in [4000usize, 8000, 12000, 16000] {
            assert!(
                field.boundary_near(at, 64),
                "no change-point near {at}: {:?}",
                field.boundaries
            );
        }
        // Every boundary is a switch, and the first switch is what this
        // covers. A regime is uniform, so the divergence inside it is
        // constant and the spread `cp_mad` estimates goes to zero;
        // `cp_floor` is what keeps the threshold off the signal there, and a
        // boundary inside a run would also hold the hysteresis closed
        // through the switch after it. Over six real corpora read in both
        // line-ending conventions, 69,118 boundaries as CRLF and 74,841 as
        // LF, the floor at its default moves none of them.
        for &b in &field.boundaries {
            assert!(
                [4000usize, 8000, 12000, 16000].iter().any(|&s| b.abs_diff(s) <= 64),
                "a change-point at {b} is inside a regime: {:?}",
                field.boundaries
            );
        }
    }

    #[test]
    fn boundary_lookups_answer_as_a_scan_over_every_change_point_does() {
        // The binary searches are held against the definitions they stand
        // in for, over every span and every byte of a field whose
        // change-points are at both ends and unevenly in between.
        let boundaries = vec![0usize, 3, 4, 10, 27, 28, 64, 100];
        let field = SpectralField {
            len: 101,
            hop: 1,
            frames: Vec::new(),
            boundaries: boundaries.clone(),
            needs: Needs::all(),
        };
        for start in 0..=104 {
            for end in 0..=104 {
                let scan = boundaries.iter().any(|&b| b >= start && b < end);
                assert_eq!(field.boundary_in(start, end), scan, "boundary_in({start}, {end})");
            }
        }
        for byte in 0..=104 {
            for tol in 0..8 {
                let scan = boundaries.iter().any(|&b| b.abs_diff(byte) <= tol);
                assert_eq!(field.boundary_near(byte, tol), scan, "boundary_near({byte}, {tol})");
            }
        }
        let none = SpectralField {
            len: 0,
            hop: 1,
            frames: Vec::new(),
            boundaries: Vec::new(),
            needs: Needs::all(),
        };
        assert!(!none.boundary_in(0, 10));
        assert!(!none.boundary_near(5, 5));
    }

    #[test]
    fn empty_input_is_safe() {
        let field = analyze(b"");
        assert_eq!(field.len, 0);
        assert!(field.frames.is_empty());
        assert_eq!(field.signature(0, 0), SpectralFrame::default());
    }

    /// A deterministic high-entropy base64-alphabet blob of `n` bytes (a
    /// fixed-seed PCG-style LCG, so no RNG and fully reproducible).
    fn hi_entropy_blob(n: usize) -> Vec<u8> {
        const ALPHA: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut x = 0x2545_f491_4f6c_dd1du64;
        (0..n)
            .map(|_| {
                x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                ALPHA[((x >> 58) % 64) as usize]
            })
            .collect()
    }

    #[test]
    fn blob_runs_never_hold_whitespace() {
        // The entropy window trails the cursor, so it stays blob-dominated for
        // up to 64 bytes past a blob's end. A run must still stop at the
        // separator rather than continuing into the text that follows.
        //
        // The blob is 300 bytes: the window is 64 wide and a run must reach
        // BLOB_MIN_LEN, so a run only forms once the window holds mostly blob.
        // A blob shorter than roughly 112 bytes never sustains one, and is
        // classified by the base64 recognizer instead.
        let mut input = Vec::new();
        for i in 0..40 {
            input.extend_from_slice(format!("line {i} the quick brown fox jumps over\n").as_bytes());
            input.extend(hi_entropy_blob(300));
            input.push(b'\n');
        }
        let runs = high_entropy_runs(&input, BLOB_ENTROPY_PCT, BLOB_MIN_LEN);
        assert!(!runs.is_empty(), "blobs should be detected at all");
        for &(a, b) in &runs {
            assert!(
                !input[a..b].iter().any(u8::is_ascii_whitespace),
                "run [{a}..{b}] holds whitespace: {:?}",
                String::from_utf8_lossy(&input[a..b])
            );
        }
        // The prose after a blob still lexes into its own word tokens.
        let toks = crate::lexer::lex(&input);
        let words = toks
            .iter()
            .filter(|t| t.kind == crate::token::TokenKind::Word)
            .filter(|t| &input[t.span()] == b"quick")
            .count();
        assert_eq!(words, 40, "every line's prose survives the blob gate");
    }

    #[test]
    fn high_entropy_runs_find_a_base64_blob_not_prose() {
        let mut input = Vec::new();
        input.extend_from_slice(b"the quick brown fox jumps over the lazy dog near the old bridge today ");
        let blob_start = input.len();
        input.extend(hi_entropy_blob(300));
        let runs = high_entropy_runs(&input, BLOB_ENTROPY_PCT, BLOB_MIN_LEN);
        assert!(!runs.is_empty(), "a 300-byte base64 blob should be detected");
        let (a, b) = runs[0];
        assert!(b - a >= BLOB_MIN_LEN, "blob run too short: {:?}", runs[0]);
        assert!(a >= blob_start.saturating_sub(2), "blob should start at/after the prose: {a} vs {blob_start}");
    }

    /// The runs read from every byte's flag: what the span-gated pass must
    /// return.
    fn runs_from_every_flag(input: &[u8], threshold_pct: u8, min_len: usize) -> Vec<(usize, usize)> {
        let n = input.len();
        if n < min_len {
            return Vec::new();
        }
        let mut raw: Vec<(usize, usize)> = Vec::new();
        let mut run_start: Option<usize> = None;
        entropy_flags(input, 0, n, threshold_pct, |i, hi| match (hi, run_start) {
            (true, None) => run_start = Some(i),
            (false, Some(rs)) => {
                if i - rs >= min_len {
                    raw.push(whitespace_free_span(input, rs, i));
                }
                run_start = None;
            }
            _ => {}
        });
        if let Some(rs) = run_start
            && n - rs >= min_len
        {
            raw.push(whitespace_free_span(input, rs, n));
        }
        merge_spans(raw)
    }

    /// The spans found across leaves are the spans the pass over the whole
    /// input finds, with leaves small enough that spans cross the cuts many
    /// times over and at every length that decides a span.
    #[test]
    fn long_spans_across_leaves_are_the_one_pass_spans() {
        // This file's own bytes: real code, whitespace every few bytes, a few
        // runs long enough to be spans at the blob length.
        let text: &[u8] = include_bytes!("spectral.rs");
        let n = text.len();
        for min_len in [1usize, 3, 8, BLOB_MIN_LEN, 200] {
            let want = long_spans(text, 0, n, min_len);
            assert!(!want.is_empty() || min_len == 200, "min_len {min_len}: the file holds spans that long");
            for least in [1usize, 5, 64, 1000, 4096, ENTROPY_FLAGS_MIN_LEAF] {
                assert_eq!(long_spans_across(text, min_len, least), want, "min_len {min_len}, {least} bytes a leaf");
            }
        }
    }

    /// The runs found across leaves are the runs the pass over whole spans
    /// finds, with leaves small enough that a span is cut many times and a
    /// piece's reach ends inside runs, over this file's bytes and over blobs
    /// up to far longer than a leaf.
    #[test]
    fn runs_over_spans_across_leaves_are_the_whole_span_runs() {
        let text: &[u8] = include_bytes!("spectral.rs");
        let mut blobbed = Vec::new();
        for i in 0..12 {
            blobbed.extend_from_slice(b"the quick brown fox jumps over the lazy dog ");
            blobbed.extend(hi_entropy_blob(3000 + 700 * i));
            blobbed.push(b' ');
        }
        blobbed.extend(hi_entropy_blob(200_000));
        blobbed.push(b'\n');
        blobbed.extend_from_slice(text);
        for (name, input) in [("this file", text), ("blobs then this file", blobbed.as_slice())] {
            for min_len in [16usize, BLOB_MIN_LEN, 200] {
                let spans = long_spans(input, 0, input.len(), min_len);
                let want = runs_over_spans(input, &spans, BLOB_ENTROPY_PCT, min_len);
                assert!(
                    !want.is_empty() || name == "this file",
                    "{name}, min_len {min_len}: the blobs are runs to find"
                );
                for least in [1usize, 7, 100, 4096, ENTROPY_RUNS_MIN_LEAF] {
                    assert_eq!(
                        runs_over_spans_across(input, &spans, BLOB_ENTROPY_PCT, min_len, least),
                        want,
                        "{name}, min_len {min_len}, {least} bytes a leaf"
                    );
                }
            }
        }
    }

    #[test]
    fn long_spans_are_the_bytes_whose_span_reaches_min_len() {
        // Every byte of the range is in a reported part exactly when the
        // whitespace-free span holding it is at least min_len long, whether
        // that span begins before the range or ends past it.
        let mut input = Vec::new();
        for len in [1usize, 7, 47, 48, 49, 60, 100, 47, 48, 3] {
            input.extend(std::iter::repeat_n(b'x', len));
            input.push(if len % 2 == 0 { b' ' } else { b'\n' });
        }
        input.extend(std::iter::repeat_n(b'y', 130));
        let n = input.len();
        let in_long = |p: usize| {
            let mut a = p;
            while a > 0 && !input[a - 1].is_ascii_whitespace() {
                a -= 1;
            }
            let mut b = p;
            while b < n && !input[b].is_ascii_whitespace() {
                b += 1;
            }
            !input[p].is_ascii_whitespace() && b - a >= 48
        };
        for (from, to) in
            [(0, n), (0, 10), (5, 70), (60, 61), (100, 150), (120, n), (n - 20, n), (n - 1, n), (200, 200)]
        {
            let parts = long_spans(&input, from, to, 48);
            let mut covered = vec![false; n];
            for &(a, b) in &parts {
                assert!(from <= a && a < b && b <= to, "part [{a}, {b}) outside [{from}, {to})");
                for c in &mut covered[a..b] {
                    *c = true;
                }
            }
            for (p, &c) in covered.iter().enumerate().take(to).skip(from) {
                assert_eq!(c, in_long(p), "byte {p} of [{from}, {to})");
            }
        }
    }

    #[test]
    fn runs_over_long_spans_alone_equal_runs_over_every_byte() {
        // Blobs at both sides of min_len, at the input's ends, split by one
        // space, and buried in prose: the gated pass and a pass over every
        // byte must return the same runs, serially and across cores.
        let mut input = Vec::new();
        input.extend(hi_entropy_blob(300));
        for (i, len) in [40usize, 47, 48, 49, 60, 111, 112, 113, 200, 300].into_iter().enumerate() {
            input.extend_from_slice(b" the quick brown fox jumps over the lazy dog ");
            input.extend(hi_entropy_blob(len));
            if i % 3 == 1 {
                input.push(b' ');
                input.extend(hi_entropy_blob(len));
            }
            input.push(if i % 2 == 0 { b'\n' } else { b'\t' });
        }
        input.extend_from_slice(b"tail text");
        input.extend(hi_entropy_blob(300));
        for min_len in [16usize, 48, 64, 200] {
            assert_eq!(
                high_entropy_runs(&input, BLOB_ENTROPY_PCT, min_len),
                runs_from_every_flag(&input, BLOB_ENTROPY_PCT, min_len),
                "min_len {min_len}"
            );
        }

        // An input with no whitespace anywhere is one span, and every run
        // inside it expands to the same bounds. The expansion walks a byte at
        // a time to the nearest whitespace either side, so here it reaches the
        // input's own ends: reading it once a run rather than once a span made
        // the pass quadratic in the number of runs, and 19 MB of this shape
        // took minutes where the same bytes carrying newlines took
        // milliseconds.
        let mut unbroken = Vec::new();
        while unbroken.len() < 64 * 1024 {
            unbroken.extend(hi_entropy_blob(64));
            unbroken.extend_from_slice(b"plain.text.between.the.blobs");
        }
        assert!(
            !unbroken.iter().any(u8::is_ascii_whitespace),
            "the corpus must hold no whitespace, or it does not read this case"
        );
        for min_len in [16usize, 48, 200] {
            assert_eq!(
                high_entropy_runs(&unbroken, BLOB_ENTROPY_PCT, min_len),
                runs_from_every_flag(&unbroken, BLOB_ENTROPY_PCT, min_len),
                "no whitespace anywhere, min_len {min_len}"
            );
        }
        let mut big = Vec::new();
        while big.len() < 4 * ENTROPY_FLAGS_MIN_LEAF {
            big.extend_from_slice(&input);
        }
        assert_eq!(
            high_entropy_runs_parallel(&big, BLOB_ENTROPY_PCT, BLOB_MIN_LEN),
            runs_from_every_flag(&big, BLOB_ENTROPY_PCT, BLOB_MIN_LEN)
        );
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    #[allow(unsafe_code)]
    fn entropy_flags_ladder_agrees() {
        // Four rungs compiled from one body, so a divergence would mean the
        // instruction set changed the answer rather than the speed. Each is
        // run only where this CPU supports it; a rung the host cannot run
        // is reported as skipped rather than counted as agreeing, because a
        // ladder that silently tests one rung is a ladder nobody checked.
        let mut input = Vec::new();
        for i in 0..60 {
            input.extend_from_slice(b"the quick brown fox jumps over the lazy dog ");
            if i % 5 == 2 {
                input.extend(hi_entropy_blob(48 + i));
                input.push(b' ');
            }
        }
        /// One entropy-flag implementation: the input, the span, the
        /// threshold, and the sink each flagged position goes to.
        type FlagPass = dyn Fn(&[u8], usize, usize, u8, &mut dyn FnMut(usize, bool));
        let flags = |f: &FlagPass| {
            let mut v = Vec::new();
            f(&input, 0, input.len(), BLOB_ENTROPY_PCT, &mut |i, h| v.push((i, h)));
            v
        };
        let scalar = flags(&|inp, a, b, t, e| entropy_flags_impl(inp, a, b, t, e));
        assert!(!scalar.is_empty(), "the corpus must produce flags, or this asserts nothing");
        assert!(scalar.iter().any(|&(_, h)| h), "some byte must flag high, or this is vacuous");

        let mut ran = vec!["scalar"];
        if std::is_x86_feature_detected!("sse2") {
            // SAFETY: probed immediately above.
            let got = flags(&|inp, a, b, t, e| unsafe { entropy_flags_sse2(inp, a, b, t, e) });
            assert_eq!(got, scalar, "sse2 rung disagrees with the scalar body");
            ran.push("sse2");
        }
        if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("bmi2") {
            let got = flags(&|inp, a, b, t, e| unsafe { entropy_flags_avx2(inp, a, b, t, e) });
            assert_eq!(got, scalar, "avx2 rung disagrees with the scalar body");
            ran.push("avx2");
        }
        if std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw") {
            let got = flags(&|inp, a, b, t, e| unsafe { entropy_flags_avx512(inp, a, b, t, e) });
            assert_eq!(got, scalar, "avx512 rung disagrees with the scalar body");
            ran.push("avx512");
        }
        eprintln!("entropy_flags ladder rungs exercised on this host: {}", ran.join(", "));
    }

    /// The flag pass written as the entropy expression per byte: the same
    /// window sum, converted through the same float steps at every position.
    /// The production pass compares a full window's sum to a boundary found
    /// once from this expression, and must agree with it flag for flag.
    /// The window's threshold rises with the share of its bytes inside
    /// well-formed multi-byte characters; `wide` false reads the threshold
    /// alone, which is what a pass blind to UTF-8 would flag.
    fn entropy_flags_by_expression(input: &[u8], threshold_pct: u8, wide: bool) -> Vec<(usize, bool)> {
        let w = 64usize;
        let mut hist = [0u32; 256];
        let mut s = 0i64;
        let entropy_norm = (w.min(256) as f32).max(2.0).log2();
        let thr = f32::from(threshold_pct) / 100.0;
        let lut = fixed_log_table();
        let inside = bytes_inside_characters(input);
        let mut out = Vec::with_capacity(input.len());
        for i in 0..input.len() {
            let b = input[i] as usize;
            let nb = hist[b];
            hist[b] = nb + 1;
            s += fixed_term(lut, nb + 1) - fixed_term(lut, nb);
            if i >= w {
                let ob = input[i - w] as usize;
                let oc = hist[ob];
                hist[ob] = oc - 1;
                s -= fixed_term(lut, oc) - fixed_term(lut, oc - 1);
            }
            let nwin = (i + 1).min(w);
            let share = if wide { inside[i + 1 - nwin..=i].iter().filter(|&&x| x).count() as f32 / nwin as f32 } else { 0.0 };
            let nw = f64::from(nwin as u32);
            let h = (nw.log2() - s as f64 * (1.0 / (nw * FIXED_LOG_SCALE))) as f32 / entropy_norm;
            let gate = if share == 0.0 { thr } else { thr + (1.0 - thr) * share };
            out.push((i, h >= gate && !input[i].is_ascii_whitespace()));
        }
        out
    }

    /// Which bytes of `input` are inside a well-formed multi-byte character,
    /// read by the standard library's own UTF-8 decoder.
    fn bytes_inside_characters(input: &[u8]) -> Vec<bool> {
        let mut out = vec![false; input.len()];
        let mut at = 0;
        for chunk in input.utf8_chunks() {
            for (o, ch) in chunk.valid().char_indices() {
                if ch.len_utf8() > 1 {
                    out[at + o..at + o + ch.len_utf8()].fill(true);
                }
            }
            at += chunk.valid().len() + chunk.invalid().len();
        }
        out
    }

    /// Text in scripts written in multi-byte characters, with the ways UTF-8
    /// breaks: a character cut short, an overlong form, a surrogate, a stray
    /// continuation byte, and a four-byte character.
    fn multibyte_text() -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(CHINESE.as_bytes());
        v.extend_from_slice(b" \xE4\xB8 \xC0\x80 \xED\xA0\x80 \x80\xBF ");
        v.extend_from_slice(BULGARIAN.as_bytes());
        v.extend_from_slice(" \u{1F600}\u{1F680} ".as_bytes());
        v.extend_from_slice(JAPANESE.as_bytes());
        v
    }

    const BULGARIAN: &str = "Правителството обяви нови мерки за подкрепа на малкия бизнес и домакинствата, като министърът на финансите увери, че средствата ще бъдат изплатени до края на месеца. Опозицията поиска повече подробности за разходите.";
    const GREEK: &str = "Η κυβέρνηση ανακοίνωσε νέα μέτρα στήριξης για τις μικρές επιχειρήσεις και τα νοικοκυριά, ενώ ο υπουργός Οικονομικών διαβεβαίωσε ότι τα χρήματα θα καταβληθούν μέχρι το τέλος του μήνα. Η αντιπολίτευση ζήτησε περισσότερες λεπτομέρειες.";
    const CHINESE: &str = "政府宣布了支持小企业和家庭的新措施，财政部长表示，相关资金将在本月底之前发放到位。反对派要求公布更多关于支出的细节，并呼吁议会尽快展开辩论。专家认为，这些措施能够缓解物价上涨带来的压力，但长期效果仍有待观察。";
    const JAPANESE: &str = "政府は中小企業と家庭を支援する新たな対策を発表し、財務大臣は資金が今月末までに支給されると述べた。野党は支出についてさらに詳しい説明を求め、議会での早期の審議を呼びかけた。";

    #[test]
    fn the_full_window_boundary_flags_exactly_as_the_expression_does() {
        // Prose, blobs of every length around the window, runs of one byte,
        // and every byte value in order, so the window sum crosses the
        // threshold from both sides many times and equals it where it can.
        let mut input = Vec::new();
        for i in 0..80 {
            input.extend_from_slice(b"the quick brown fox jumps over the lazy dog ");
            match i % 4 {
                0 => input.extend(hi_entropy_blob(40 + i)),
                1 => input.extend(std::iter::repeat_n(b'x', i)),
                2 => input.extend((0..=255u8).skip(i % 7)),
                _ => input.extend(hi_entropy_blob(16).iter().chain(b"aaaa").copied()),
            }
            input.push(b' ');
            if i % 9 == 4 {
                input.extend(multibyte_text());
                input.push(b' ');
            }
        }
        for pct in [50u8, 70, BLOB_ENTROPY_PCT, 95, 100] {
            let want = entropy_flags_by_expression(&input, pct, true);
            let mut got = Vec::new();
            entropy_flags(&input, 0, input.len(), pct, |i, h| got.push((i, h)));
            assert_eq!(got, want, "threshold {pct}: the pass disagrees with the expression");
            let highs = want.iter().filter(|(_, h)| *h).count();
            assert!(pct == 100 || (highs > 0 && highs < want.len()), "threshold {pct} flags {highs} of {}, so the comparison asserts little", want.len());
        }
    }

    #[test]
    fn entropy_flags_from_mid_stream_read_what_the_whole_stream_reads() {
        // Prose with blobs dropped in, so the window crosses every kind of
        // edge; a pass started at any offset must flag each byte exactly as
        // the pass from the start does, which is the fact the parallel form
        // rests on.
        let mut input = Vec::new();
        for i in 0..40 {
            input.extend_from_slice(b"the quick brown fox jumps over the lazy dog ");
            if i % 7 == 3 {
                input.extend(hi_entropy_blob(60 + i));
                input.push(b' ');
            }
            if i % 11 == 5 {
                input.extend(multibyte_text());
                input.push(b' ');
            }
        }
        let n = input.len();
        let mut whole = vec![false; n];
        entropy_flags(&input, 0, n, BLOB_ENTROPY_PCT, |i, h| whole[i] = h);
        // Starts inside a multi-byte character, one per byte of the
        // character, besides the fixed offsets.
        let first_wide = input.iter().position(|&b| b >= 0xE0).expect("the text holds three-byte characters");
        for from in [1, 17, 63, 64, 65, 200, 777, n / 2, n - 70, n - 1, first_wide + 1, first_wide + 2, first_wide + 64, first_wide + 66] {
            let mut part = vec![false; n];
            entropy_flags(&input, from, n, BLOB_ENTROPY_PCT, |i, h| part[i] = h);
            assert_eq!(&part[from..], &whole[from..], "flags from {from}");
        }
        // The parallel runs over an input long enough to split are the
        // serial runs.
        let mut big = Vec::new();
        while big.len() < 4 * ENTROPY_FLAGS_MIN_LEAF {
            big.extend_from_slice(&input);
        }
        assert_eq!(
            high_entropy_runs_parallel(&big, BLOB_ENTROPY_PCT, BLOB_MIN_LEN),
            high_entropy_runs(&big, BLOB_ENTROPY_PCT, BLOB_MIN_LEN),
        );
    }

    #[test]
    fn well_formed_multibyte_text_is_never_a_blob_run() {
        // Lines of a real code of conduct in Chinese. The threshold alone
        // flags its middle sentence: a run past BLOB_MIN_LEN clears it, or the
        // test tests nothing.
        let zh = "份。\n可以通过 community@hasura.io 联系项目团队来报告辱骂、骚扰或其他不可接受的行为。\n所有投诉都将得到审查和调查".as_bytes();
        let blind = entropy_flags_by_expression(zh, BLOB_ENTROPY_PCT, false);
        let longest = blind.split(|&(_, h)| !h).map(<[(usize, bool)]>::len).max().unwrap_or(0);
        assert!(longest >= BLOB_MIN_LEN, "a run of {longest} bytes clears the bare threshold, so this asserts nothing");
        assert_eq!(high_entropy_runs(zh, BLOB_ENTROPY_PCT, BLOB_MIN_LEN), Vec::new(), "the paragraph is text");
        assert!(crate::lexer::lex(zh).iter().all(|t| t.kind != crate::token::TokenKind::Other), "no opaque token");
        eprintln!("longest run the bare threshold flags in the paragraph: {longest} bytes");
        // Bytes not part of a well-formed character stay a blob, and so does
        // base64.
        let packed = random_bytes(300);
        assert_eq!(high_entropy_runs(&packed, BLOB_ENTROPY_PCT, BLOB_MIN_LEN), vec![(0, packed.len())]);
        let b64 = hi_entropy_blob(300);
        assert_eq!(high_entropy_runs(&b64, BLOB_ENTROPY_PCT, BLOB_MIN_LEN), vec![(0, b64.len())]);
    }

    /// `n` pseudo-random bytes over the whole byte range but ASCII
    /// whitespace, so they make one run: packed or compressed data.
    fn random_bytes(n: usize) -> Vec<u8> {
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut v = Vec::with_capacity(n);
        while v.len() < n {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let b = (x >> 56) as u8;
            if !b.is_ascii_whitespace() {
                v.push(b);
            }
        }
        v
    }

    #[test]
    fn prose_in_cyrillic_greek_and_cjk_reads_as_prose() {
        for (name, text) in [("bulgarian", BULGARIAN), ("greek", GREEK), ("chinese", CHINESE), ("japanese", JAPANESE)] {
            let sig = analyze(text.as_bytes()).signature(0, text.len());
            assert_eq!(texture_of(&sig), Texture::Prose, "{name}: {sig:?}");
            assert_eq!(code_texture(&sig), CodeTexture::Prose, "{name}: {sig:?}");
        }
        // The Chinese bytes carry more entropy than the code gate allows a
        // text of single bytes, so the share of characters is what passes it.
        let zh = analyze(CHINESE.as_bytes()).signature(0, CHINESE.len());
        assert!(zh.entropy > 0.78, "entropy {} is under the gate, so this asserts nothing", zh.entropy);
        // Packed bytes stay data.
        let bin = random_bytes(400);
        let sig = analyze(&bin).signature(0, bin.len());
        assert_eq!(texture_of(&sig), Texture::Data);
        assert_eq!(code_texture(&sig), CodeTexture::Blob);
    }

    #[test]
    fn a_mark_of_several_bytes_weighs_like_its_ascii_counterpart() {
        let typographic = "\u{201C}We\u{2019}ll ship it,\u{201D} she said \u{2014} and they did, though the report\u{2019}s authors \u{201C}doubted\u{201D} it would last the winter.";
        let ascii = "\"We'll ship it,\" she said - and they did, though the report's authors \"doubted\" it would last the winter.";
        let punct = |s: &str| {
            let m = analyze(s.as_bytes()).signature(0, s.len()).texture_mix();
            m[3] / m.iter().sum::<f32>()
        };
        // Each mark spelled as three ASCII marks: what counting a mark a unit a
        // byte would read.
        let tripled = "\"\"\"We'''ll ship it,\"\"\" she said --- and they did, though the report'''s authors \"\"\"doubted\"\"\" it would last the winter.";
        let (t, a, x) = (punct(typographic), punct(ascii), punct(tripled));
        eprintln!("punctuation share: typographic {t}, ascii {a}, tripled {x}");
        assert!((t - a).abs() * 3.0 < (x - a).abs(), "punctuation share {t} against {a}, where a unit a byte reads {x}");
    }

    #[test]
    fn the_utf8_reader_releases_each_character_whole_and_broken_bytes_as_class_4() {
        let mut r = Utf8Classes::default();
        let mut got = Vec::new();
        for &b in b"a\xC3\xA9\xE2\x82\xAC\xF0\x9F\x98\x80\xFF\xE4\xB8x" {
            got.extend(r.push(b).into_iter().flatten());
        }
        let rel = |class, count, age| Release { class, count, age };
        assert_eq!(
            got,
            [
                rel(1, 1, 0),
                rel(1, 2, 0),
                rel(3, 3, 0),
                rel(3, 4, 0),
                rel(4, 1, 0),
                rel(4, 2, 1),
                rel(1, 1, 0),
            ],
            "a, e-acute, euro sign, emoji, 0xFF, a character cut short by x"
        );
        r.push(0xE4);
        assert_eq!(r.finish(), Some(rel(4, 1, 0)), "a character the input ends inside");
        assert_eq!(char_class('\u{3002}'), 3, "an ideographic full stop is punctuation");
        assert_eq!(char_class('\u{00A0}'), 2, "a no-break space is a space");
        assert_eq!(char_class('\u{0301}'), 1, "a combining accent belongs to its letter");
    }

    #[test]
    fn a_short_span_of_code_mid_sentence_gets_an_entry_and_an_exit() {
        let text = "The nightly report lists every host that answered within the window and the latency it measured for each one. For every reply it runs a[i]=(b[j]*c[k]+d[i-1])>>2;if(a[i]>m){m=a[i];k=i;} on the payload, and it sends the totals back to the collector before the next window opens, so the morning shift starts with fresh numbers.";
        let entry = text.find("a[i]=").expect("the span");
        let exit = text.find(" on the payload").expect("the span's end");
        let cuts = analyze(text.as_bytes()).boundaries;
        assert!(cuts.iter().any(|&c| (entry..entry + 16).contains(&c)), "an entry near {entry}: {cuts:?}");
        // The exit is at the first of the twelve bytes the reading has
        // stayed back, so it is within twelve bytes of the span's end.
        assert!(cuts.iter().any(|&c| (exit..exit + 12).contains(&c)), "an exit near {exit}: {cuts:?}");
    }

    #[test]
    fn a_plain_sentence_holds_no_change_point() {
        // No boundary is placed before the clocks fill, and the threshold's
        // statistics take every deviation whole until then, so the first
        // byte a boundary may be at finds the threshold caught up.
        for text in [
            "The nightly report lists every host that answered within the window and the latency it measured for each one.",
            "The walk reports what it found rather than what it was asked for, and a filter that silently drops a file reads the same as a directory that never held one.",
        ] {
            assert_eq!(analyze(text.as_bytes()).boundaries, Vec::<usize>::new(), "{text}");
        }
    }

    #[test]
    fn regions_surface_distinct_textures() {
        // Prose then a high-bit binary blob: the class flip (alpha prose ->
        // high-byte data) plus the entropy rise reliably separates them into
        // distinct regions, the blob reading as Data.
        let mut doc = Vec::new();
        for _ in 0..3 {
            doc.extend_from_slice(b"the quick brown fox jumps over the lazy dog near the old stone bridge today ");
        }
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        for _ in 0..300 {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            doc.push(0x80 | ((x >> 56) as u8 & 0x7f)); // 0x80..=0xFF, always high-bit
        }
        let field = analyze(&doc);
        let regs = regions(&field);
        let textures: std::collections::HashSet<Texture> = regs.iter().map(|r| r.2).collect();
        assert!(regs.len() >= 2, "expected multiple regions, got {regs:?}");
        assert!(textures.contains(&Texture::Data), "the blob region should read Data: {regs:?}");
    }

    /// A field of some of the readings has them as the field of every reading
    /// does: the change points with the textures, the textures alone, the
    /// entropy with the period, and all but the novelty; over text, a byte
    /// repeated, bytes at random and stretches of each. The code regions are the
    /// ones each span's own field of every reading gives.
    #[test]
    fn a_field_of_some_readings_has_them_as_the_whole_field_does() {
        let mut x = 0x2545_f491_4f6c_dd1du64;
        let random: Vec<u8> = (0..20_000)
            .map(|_| {
                x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (x >> 56) as u8
            })
            .collect();
        let text = "let x = f(1, 2); the quiet meadow, 2026-11-11T17:45:00Z\n".repeat(300);
        let turns: Vec<u8> = (0..12).flat_map(|k| [&text.as_bytes()[k * 900..k * 900 + 800], &random[k * 700..k * 700 + 600], &[b'a'; 500]].concat()).collect();
        let cfg = SpectralConfig::default();
        let entropy_and_period = Needs { entropy: true, period: true, ..Needs::none() };
        let no_novelty = Needs { novelty: false, ..Needs::all() };
        for input in [&b""[..], b"one", text.as_bytes(), &[b'a'; 9_000], &random, &turns] {
            let whole = analyze(input);
            for needs in [Needs::boundaries(), Needs::texture(), entropy_and_period, no_novelty] {
                let some = analyze_needing(input, &cfg, needs);
                let what = format!("{} bytes, {needs:?}", input.len());
                assert_eq!(some.frames.len(), whole.frames.len(), "{what}");
                for (s, w) in some.frames.iter().zip(&whole.frames) {
                    assert!(!needs.entropy || s.entropy.to_bits() == w.entropy.to_bits(), "{what}");
                    assert!(!needs.period || (s.period, s.period_strength.to_bits()) == (w.period, w.period_strength.to_bits()), "{what}");
                    assert!(!needs.bands || (s.bands.map(f32::to_bits), s.wide.to_bits()) == (w.bands.map(f32::to_bits), w.wide.to_bits()), "{what}");
                }
                assert!(!needs.onset || some.boundaries == whole.boundaries, "{what}");
                if needs.bands {
                    assert_eq!(texture_of(&some.signature(0, input.len())), texture_of(&whole.signature(0, input.len())), "{what}");
                }
                if needs.onset {
                    assert_eq!(regions(&some), regions(&whole), "{what}");
                }
            }
            let blobs = high_entropy_runs(input, BLOB_ENTROPY_PCT, BLOB_MIN_LEN);
            let mut cuts: Vec<usize> = [0, input.len()].into_iter().chain(whole.boundaries.iter().copied()).chain(blobs.into_iter().flat_map(|(s, e)| [s, e])).collect();
            cuts.sort_unstable();
            cuts.dedup();
            let mut plain: Vec<(usize, usize, CodeTexture)> = Vec::new();
            for w in cuts.windows(2) {
                let texture = code_texture(&analyze(&input[w[0]..w[1]]).signature(0, w[1] - w[0]));
                match plain.last_mut() {
                    Some(last) if last.2 == texture => last.1 = w[1],
                    Some(_) | None => plain.push((w[0], w[1], texture)),
                }
            }
            assert_eq!(code_regions(input), plain, "{} bytes", input.len());
        }
    }

    /// A field of the entropy alone read in runs is the walk's field, bit for
    /// bit: at lengths around a hop, a window and a run, for windows shorter
    /// and longer than a run, hops that divide a run and hops that do not,
    /// over text, a byte repeated and bytes at random.
    #[test]
    fn a_field_of_the_entropy_alone_read_in_runs_is_the_walks() {
        let alone = Needs { entropy: true, ..Needs::none() };
        let mut x = 0x2545_f491_4f6c_dd1du64;
        let random: Vec<u8> = (0..20_000)
            .map(|_| {
                x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (x >> 56) as u8
            })
            .collect();
        let text = "let x = f(1, 2); the quiet meadow, 2026-11-11T17:45:00Z\n".repeat(400);
        let inputs: [&[u8]; 3] = [text.as_bytes(), &[b'a'; 20_000], &random];
        for input in inputs {
            for (hop, window) in [(16, 64), (1, 64), (7, 64), (16, 1), (16, 300), (5, 1000)] {
                let cfg = SpectralConfig { hop, entropy_window: window, ..SpectralConfig::default() };
                for run in [1usize, 48, 64, 333, 1 << 14] {
                    for len in [0usize, 1, 6, 7, 15, 16, 17, 63, 64, 65, 299, 300, 301, 1000, 4097, 19_999] {
                        let part = &input[..len.min(input.len())];
                        let walked = analyze_needing_walked(part, &cfg, alone);
                        let runs = entropy_in_runs(part, &cfg, run);
                        let what = format!("{len} bytes, hop {hop}, window {window}, runs of {run}");
                        assert_eq!((runs.len, runs.hop, runs.needs), (walked.len, walked.hop, walked.needs), "{what}");
                        assert_eq!(runs.boundaries, walked.boundaries, "{what}");
                        assert_eq!(runs.frames.len(), walked.frames.len(), "{what}");
                        for (k, (r, w)) in runs.frames.iter().zip(&walked.frames).enumerate() {
                            assert_eq!(r.entropy.to_bits(), w.entropy.to_bits(), "frame {k}, {what}");
                            assert_eq!(r, w, "frame {k}, {what}");
                        }
                    }
                }
            }
        }
        let big = text.as_bytes().repeat(3);
        assert_eq!(
            analyze_needing(&big, &SpectralConfig::default(), alone).frames,
            analyze_needing_walked(&big, &SpectralConfig::default(), alone).frames
        );
    }

    /// A walk that passes over the rest of a fill makes the field a walk of
    /// every byte makes, frame for frame and bit for bit, with its boundaries:
    /// over fills of one byte and of every period up to the longest the walk
    /// passes over, of letters, spaces, control bytes, bytes above ASCII and a
    /// two-byte character, after text and after bytes at random, ending before
    /// the input does and at its end, with every reading and with a few alone.
    /// It passes over each of those fills, and over none of a longer period.
    #[test]
    fn a_walk_passing_over_fills_makes_the_field_a_walk_of_every_byte_makes() {
        let bits = |f: &SpectralFrame| {
            (f.bands.map(f32::to_bits), f.entropy.to_bits(), f.period, f.period_strength.to_bits(), f.novelty.to_bits(), f.wide.to_bits())
        };
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = |len: usize| -> Vec<u8> {
            (0..len)
                .map(|_| {
                    x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    (x >> 56) as u8
                })
                .collect()
        };
        let text = "let x = f(1, 2); the quiet meadow, 2026-11-11T17:45:00Z\n".repeat(110).into_bytes();
        let units: [&[u8]; 13] = [
            b"a",
            b" ",
            &[0],
            &[0xFF],
            "\u{e9}".as_bytes(),
            b"ab",
            &[10, 20, 30],
            &[200, 120, 40],
            b"abcd",
            &[1, 2, 3, 4, 5, 6, 7],
            &[0, 1, 2, 3, 4, 5, 6, 7],
            b"a ab ",
            &[1, 2, 3, 4, 5, 6, 7, 8, 9],
        ];
        let cfg = SpectralConfig::default();
        let alone = [Needs::all(), Needs { bands: true, onset: true, ..Needs::none() }, Needs { period: true, novelty: true, ..Needs::none() }];
        for (u, unit) in units.iter().enumerate() {
            let before = if u % 2 == 0 { random(6_000) } else { text.clone() };
            let fill: Vec<u8> = unit.iter().copied().cycle().take(150_000).collect();
            for after in [random(5_000), Vec::new()] {
                let input = [before.as_slice(), &fill, &after].concat();
                for needs in if u < 3 { &alone[..] } else { &alone[..1] } {
                    let what = format!("a fill of {unit:?}, {} bytes after it, {needs:?}", after.len());
                    let (walked, none) = walk(&input, &cfg, *needs, Vec::new(), false);
                    let (passing, passed) = walk(&input, &cfg, *needs, Vec::new(), true);
                    assert_eq!(none, 0, "{what}");
                    assert_eq!(passed > 0, unit.len() <= FILL_PERIOD_MAX, "{passed} bytes passed over, {what}");
                    assert_eq!((passing.len, passing.hop, passing.needs), (walked.len, walked.hop, walked.needs), "{what}");
                    assert_eq!(passing.boundaries, walked.boundaries, "{what}");
                    assert_eq!(passing.frames.len(), walked.frames.len(), "{what}");
                    for (k, (p, w)) in passing.frames.iter().zip(&walked.frames).enumerate() {
                        assert_eq!(bits(p), bits(w), "frame {k}, {what}");
                    }
                }
            }
        }
    }

    /// The bits of the bands and the wide share at each place `input` is sampled,
    /// every lane stepped at every byte.
    fn lanes_stepped_at_every_byte(input: &[u8], cfg: &SpectralConfig) -> Vec<([u32; N_BANDS], u32)> {
        let decays = TAUS.map(|tau| (-1.0 / tau).exp());
        let powers: [[f32; 5]; N_DECAYS] = decays.map(|a: f32| {
            let mut powers = [1.0f32; 5];
            for k in 1..5 {
                powers[k] = powers[k - 1] * a;
            }
            powers
        });
        let mut bands = [0.0f32; N_BANDS];
        let mut wide = 0.0f32;
        let mut utf8 = Utf8Classes::default();
        let mut sampled = Vec::new();
        for (i, &b) in input.iter().enumerate() {
            for (d, &a) in decays.iter().enumerate() {
                for band in &mut bands[d * N_CLASSES..(d + 1) * N_CLASSES] {
                    *band *= a;
                }
            }
            wide *= decays[2];
            if b < 0x80 && utf8.idle() {
                for (d, &a) in decays.iter().enumerate() {
                    bands[d * N_CLASSES + classify(b)] += 1.0 - a;
                }
            } else {
                let [first, second] = utf8.push(b);
                let last = if i + 1 == input.len() { utf8.finish() } else { None };
                for r in [first, second, last].into_iter().flatten() {
                    for (d, p) in powers.iter().enumerate() {
                        let row = &mut bands[d * N_CLASSES..(d + 1) * N_CLASSES];
                        if r.count > 1 && r.class != 1 && r.class != 4 {
                            let target = row.iter().sum::<f32>() + (1.0 - p[r.count]);
                            let mix: [f32; N_CLASSES] =
                                std::array::from_fn(|c| row[c] / p[r.count - 1] + if c == r.class { 1.0 - p[1] } else { 0.0 });
                            let scale = target / mix.iter().sum::<f32>();
                            for (band, m) in row.iter_mut().zip(mix) {
                                *band = m * scale;
                            }
                        } else {
                            row[r.class] += p[r.age] * (1.0 - p[r.count]);
                        }
                    }
                    if r.count > 1 && r.class != 4 {
                        wide += powers[2][r.age] * (1.0 - powers[2][r.count]);
                    }
                }
            }
            if (i + 1).is_multiple_of(cfg.hop) || i + 1 == input.len() {
                sampled.push((bands.map(f32::to_bits), wide.to_bits()));
            }
        }
        sampled
    }

    /// The lanes a walk samples are those of every lane stepped at every byte, over
    /// bytes whose classes are seen once and again after every length of gap, so
    /// lanes come to rest and are added to again: letters alone after one byte of
    /// each class, and bytes of one class with others' bytes and characters of two
    /// to four bytes, letters, marks and broken ones, put in at random. A walk that
    /// holds no lane aside makes the same field, boundaries and all, and so does a
    /// walk in runs.
    #[test]
    fn a_walk_samples_the_lanes_stepped_at_every_byte() {
        let cfg = SpectralConfig::default();
        let mut x = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (x >> 33) as usize
        };
        let pieces: [&[u8]; 12] =
            [b"a", b"7", b" ", b".", &[0x01], &[0xFF], "\u{e9}".as_bytes(), "\u{2014}".as_bytes(), "\u{1F600}".as_bytes(), "\u{4e2d}".as_bytes(), &[0xE2, 0x80], &[0xC3]];
        let mut inputs: Vec<Vec<u8>> = vec![[b"a1 .\x01\xC3\xA9".as_slice(), &[b'a'; 120_000]].concat()];
        for longest in [300, 3_000, 30_000] {
            for common in [b"e".as_slice(), b" ", b"0", &[0x80], "\u{4e2d}".as_bytes()] {
                let mut input = Vec::new();
                while input.len() < 150_000 {
                    input.extend_from_slice(pieces[next() % pieces.len()]);
                    for _ in 0..next() % longest {
                        input.extend_from_slice(common);
                    }
                }
                inputs.push(input);
            }
        }
        for (_name, input) in inputs_for_runs() {
            inputs.push(input);
        }
        let mut rested = 0;
        for (k, input) in inputs.iter().enumerate() {
            let stepped = lanes_stepped_at_every_byte(input, &cfg);
            let (one, _passed) = walk(input, &cfg, Needs::all(), Vec::new(), k % 2 == 0);
            assert_eq!(one.frames.len(), stepped.len(), "input {k}");
            for (j, (frame, lanes)) in one.frames.iter().zip(&stepped).enumerate() {
                assert_eq!(&(frame.bands.map(f32::to_bits), frame.wide.to_bits()), lanes, "input {k}, frame {j}");
                rested += lanes.0.iter().filter(|&&lane| can_rest(f32::from_bits(lane))).count();
            }
            same_field(&walk_of_every_lane(input, &cfg, k % 2 == 1), &one, &format!("input {k}, every lane stepped"));
            runs_make(&one, input, &cfg, 1 << 13, 1 << 12, &format!("input {k}"));
        }
        assert!(rested > 10_000, "{rested} lanes at rest at a frame");
    }

    /// The field of a walk that steps every lane at every byte, none held aside,
    /// passing over fills where `skip_fills`.
    fn walk_of_every_lane(input: &[u8], cfg: &SpectralConfig, skip_fills: bool) -> SpectralField {
        let mut frames = Vec::new();
        let part = Part { rests: false, ..Part::whole(input.len(), cfg) };
        let walked = walk_part(input, cfg, Needs::all(), &part, skip_fills, |frame| frames.push(frame));
        SpectralField { len: input.len(), hop: cfg.hop, frames, boundaries: walked.boundaries, needs: Needs::all() }
    }

    /// That two fields are the same, frame for frame and bit for bit, with their
    /// boundaries.
    fn same_field(made: &SpectralField, one: &SpectralField, what: &str) {
        let bits = |f: &SpectralFrame| {
            (f.bands.map(f32::to_bits), f.entropy.to_bits(), f.period, f.period_strength.to_bits(), f.novelty.to_bits(), f.wide.to_bits())
        };
        assert_eq!((made.len, made.hop, made.needs), (one.len, one.hop, one.needs), "{what}");
        assert_eq!(made.boundaries, one.boundaries, "{what}");
        assert_eq!(made.frames.len(), one.frames.len(), "{what}");
        for (k, (m, o)) in made.frames.iter().zip(&one.frames).enumerate() {
            assert_eq!(bits(m), bits(o), "frame {k}, {what}");
        }
    }

    /// That a walk of `input` in runs of `run` bytes, `before` bytes before each,
    /// makes the field `one`, the field one walk made of it, frame for frame and
    /// bit for bit, with its boundaries, as it is walked and with every run but a
    /// batch's first walked from a guess. Gives how many runs that is, and how many
    /// of those guesses met.
    fn runs_make(one: &SpectralField, input: &[u8], cfg: &SpectralConfig, run: usize, before: usize, name: &str) -> (usize, usize) {
        let mut guessed = (0, 0);
        for guess_each in [false, true] {
            let (runs, tried, met) = walk_in_runs(input, cfg, one.needs, Vec::new(), run, before, guess_each);
            let what = format!("{name}, {} bytes, runs of {run}, {before} before, {:?}, each guessed {guess_each}", input.len(), one.needs);
            same_field(&runs, one, &what);
            guessed = (tried, met);
        }
        guessed
    }

    /// Inputs of the kinds a walk in runs is held to one walk over: bytes at
    /// random, words, words with a character above ASCII here and there, a
    /// table, stretches of several of these and of fills in turn, pixels and
    /// one line over and over.
    fn inputs_for_runs() -> [(&'static str, Vec<u8>); 7] {
        let mut x = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (x >> 33) as usize
        };
        const LEN: usize = 400_000;
        let random: Vec<u8> = (0..LEN).map(|_| next() as u8).collect();
        let words = ["let", "the", "quiet", "meadow", "x", "=", "f(1, 2);", "2026-11-11T17:45:00Z", "\n", "ERROR", "id=77", "SECTION", "{", "}"];
        let mut text = String::new();
        while text.len() < LEN {
            text.push_str(words[next() % words.len()]);
            text.push(if next() % 9 == 0 { '\n' } else { ' ' });
        }
        let mut accented = String::new();
        for (k, part) in text.as_bytes().chunks(37_001).enumerate() {
            accented.push_str(&String::from_utf8_lossy(part));
            accented.push_str(["\u{e9}", "\u{4e2d}\u{6587}", "\u{2014}"][k % 3]);
        }
        let mut table = String::new();
        while table.len() < LEN {
            table.push_str(&format!("{},{:.3},{}\n", next() % 100_000, next() as f64 / 1e6, ["a", "bb", ""][next() % 3]));
        }
        let pixels: Vec<u8> = (0..LEN).map(|i| ((i / 3) % 251 + next() % 5) as u8).collect();
        let mut turns = Vec::new();
        for k in 0..60 {
            let at = k * 5_000;
            match k % 5 {
                0 => turns.extend_from_slice(&random[at..at + 4_000]),
                1 => turns.extend_from_slice(&text.as_bytes()[at..at + 9_000]),
                2 => turns.extend_from_slice(&table.as_bytes()[at..at + 3_000]),
                3 => turns.extend(std::iter::repeat_n(0u8, 7_000)),
                _ => turns.extend_from_slice(&pixels[at..at + 12_000]),
            }
        }
        let again = "the quiet meadow, f(1, 2)\n".repeat(LEN / 26).into_bytes();
        [
            ("bytes at random", random),
            ("words", text.into_bytes()),
            ("words and accents", accented.into_bytes()),
            ("a table", table.into_bytes()),
            ("turns", turns),
            ("pixels", pixels),
            ("one line", again),
        ]
    }

    /// A walk in runs makes the field one walk makes, whichever of its guesses
    /// meet: in runs of a few lengths, with more bytes before a run than settle
    /// what a walk carries and with far fewer; with every reading and with a few
    /// alone. Some guesses meet and some do not.
    #[test]
    fn a_walk_in_runs_makes_the_field_one_walk_makes() {
        let cfg = SpectralConfig::default();
        let alone = Needs { bands: true, onset: true, ..Needs::none() };
        let (mut guesses, mut met) = (0, 0);
        for (name, input) in inputs_for_runs() {
            for needs in [Needs::all(), alone] {
                let (one, _passed) = walk(&input, &cfg, needs, Vec::new(), true);
                for (run, before) in [(1 << 10, 1 << 6), (1 << 14, 1 << 11), (1 << 15, 1 << 16), (1 << 16, 1 << 15), (3 << 14, 1 << 17)] {
                    let (tried, meeting) = runs_make(&one, &input, &cfg, run, before, name);
                    guesses += tried;
                    met += meeting;
                }
            }
        }
        assert!(met > 0 && met < guesses, "{met} of {guesses} guesses meet");
    }

    /// A walk in runs makes the field one walk makes where no guess meets at any
    /// cut: one byte before a run settles nothing of what a walk carries, and
    /// the runs are shorter than the bytes from a mark to the next, so none is
    /// taken up part-way.
    #[test]
    fn a_walk_in_runs_whose_guesses_all_miss_makes_the_field_one_walk_makes() {
        let cfg = SpectralConfig::default();
        for (name, input) in inputs_for_runs() {
            for (run, before, head) in [(cfg.hop, 1, 40_000), (3 * cfg.hop, 1, 100_000), (1 << 10, 1, input.len()), (1 << 12, 7, input.len())] {
                let input = &input[..head];
                let (one, _passed) = walk(input, &cfg, Needs::all(), Vec::new(), true);
                let (tried, met) = runs_make(&one, input, &cfg, run, before, name);
                assert!(tried > 0 && met == 0, "{name}, runs of {run}, {before} before: {met} of {tried} guesses meet");
            }
        }
    }

    /// A walk in runs over letters and marks of two and three bytes back to
    /// back meets every guess, though the bytes its guessed runs are taken up
    /// at are inside characters: each such run's reader starts between
    /// characters.
    #[test]
    fn a_walk_in_runs_over_multibyte_letters_meets_its_guesses() {
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (x >> 33) as usize
        };
        let words = [
            "\u{43c}\u{438}\u{440}",
            "\u{43f}\u{440}\u{43e}\u{437}\u{430}",
            "\u{ab}\u{441}\u{43b}\u{43e}\u{432}\u{43e}\u{bb}",
            "\u{4e2d}\u{6587}",
            "\u{8a00}\u{8449}\u{3002}",
            "\u{3b1}\u{3bb}\u{3c6}\u{3b1}",
            "\u{2014}",
        ];
        let mut text = String::new();
        while text.len() < 600_000 {
            text.push_str(words[next() % words.len()]);
            text.push(if next() % 11 == 0 { '\n' } else { ' ' });
        }
        let input = text.into_bytes();
        let cfg = SpectralConfig::default();
        let (run, before) = (1 << 16, WALK_BEFORE + 1);
        let inside = (2..input.len() / run).filter(|m| (0x80..=0xBF).contains(&input[m * run - before])).count();
        assert!(inside > 0, "no guessed run is taken up inside a character");
        for needs in [Needs::texture(), Needs::all()] {
            let (one, _passed) = walk(&input, &cfg, needs, Vec::new(), true);
            let (tried, met) = runs_make(&one, &input, &cfg, run, before, "letters and marks of several bytes");
            assert!(tried > 0 && met == tried, "{needs:?}: {met} of {tried} guesses meet");
        }
    }

    /// How long a dispatch of a few pieces of 20 ms each takes, under the Streaming
    /// profile as it is, with a cost stated, and under the LatencyBound profile:
    /// the least of seven, after one not timed.
    #[test]
    #[ignore = "a measurement of the scheduler's dispatches"]
    fn how_long_a_dispatch_of_a_few_pieces_takes() {
        use flynnel::{DispatchProfile, JobPlan};
        let piece = std::time::Duration::from_millis(20);
        for pieces in [2u32, 3, 4, 6, 8, 12, 24, 48, 96] {
            let plans = [
                ("Streaming", JobPlan::set_profile(0, pieces, DispatchProfile::Streaming)),
                ("Streaming, 20 ms stated", JobPlan::set_profile(0, pieces, DispatchProfile::Streaming).with_cost_ns_per_elem(20_000_000)),
                ("LatencyBound", JobPlan::set_profile(0, pieces, DispatchProfile::LatencyBound)),
            ];
            for (what, plan) in plans {
                let mut least = f64::INFINITY;
                for round in 0..8 {
                    let mut slots = vec![0u8; pieces as usize];
                    let began = std::time::Instant::now();
                    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut slots, 1, |_base, part| {
                        for slot in part {
                            let until = std::time::Instant::now() + piece;
                            while std::time::Instant::now() < until {
                                std::hint::spin_loop();
                            }
                            *slot = 1;
                        }
                    });
                    let took = began.elapsed().as_secs_f64() * 1e3;
                    assert!(slots.iter().all(|&slot| slot == 1));
                    if round > 0 {
                        least = least.min(took);
                    }
                }
                println!("{pieces} pieces of 20 ms, {what}: {least:.1} ms");
            }
        }
    }

    /// A walk in runs makes the field one walk makes over every file
    /// `TREX_WALK_FILES` names, or of the folders it names, separated by `;`, and
    /// over the pixels of each JPEG among them: in the runs a long input is walked
    /// in, in short ones, and in runs no guess of which meets. A walk that holds no
    /// lane aside makes it too. A line at least once a minute says how many of
    /// the files and of their bytes are read.
    #[test]
    #[ignore = "a check over the files and folders TREX_WALK_FILES names, separated by ;"]
    fn a_walk_in_runs_makes_the_field_one_walk_makes_over_files() {
        let named = std::env::var("TREX_WALK_FILES").expect("TREX_WALK_FILES names files and folders");
        let cfg = SpectralConfig::default();
        let mut left: Vec<std::path::PathBuf> = named.split(';').map(std::path::PathBuf::from).collect();
        let mut paths = Vec::new();
        while let Some(path) = left.pop() {
            if path.is_dir() {
                for entry in std::fs::read_dir(&path).expect("the folder reads") {
                    left.push(entry.expect("an entry").path());
                }
            } else {
                paths.push(path);
            }
        }
        let all: u64 = paths.iter().map(|path| std::fs::metadata(path).expect("the file's size reads").len()).sum();
        let (mut files, mut bytes, mut guesses, mut met) = (0usize, 0u64, 0usize, 0usize);
        let (mut read, mut said) = (0u64, std::time::Instant::now());
        for (k, path) in paths.iter().enumerate() {
            if said.elapsed().as_secs() >= 60 {
                println!("{k} of {} files, {read} of {all} bytes read, {met} of {guesses} guesses meet", paths.len());
                said = std::time::Instant::now();
            }
            let raw = std::fs::read(path).expect("the file reads");
            read += raw.len() as u64;
            let what = path.display().to_string();
            let mut inputs = Vec::new();
            if raw.starts_with(&[0xFF, 0xD8, 0xFF]) {
                match crate::jpeg::decode(&raw) {
                    Ok(image) => inputs.push(image.pixels),
                    Err(why) => println!("{what}: no pixels to walk, {why}"),
                }
            }
            inputs.push(raw);
            for input in inputs {
                let (one, _passed) = walk(&input, &cfg, Needs::all(), Vec::new(), true);
                same_field(&walk_of_every_lane(&input, &cfg, true), &one, &format!("{what}, every lane stepped"));
                for (run, before) in [(WALK_RUN[0], WALK_BEFORE), (1 << 14, 1 << 13), (1 << 12, 1)] {
                    let (tried, meeting) = runs_make(&one, &input, &cfg, run, before, &what);
                    guesses += tried;
                    met += meeting;
                }
                files += 1;
                bytes += input.len() as u64;
            }
        }
        println!("{files} files, {bytes} bytes, {met} of {guesses} guesses meet");
    }

    /// How long a walk in runs takes beside one walk, and how many of its guesses
    /// meet, over the files `TREX_WALK_FILES` names separated by `;`, a JPEG by
    /// its pixels, whole and to each of the lengths `TREX_WALK_HEADS` names: in runs
    /// of the length the walk picks and of each `TREX_WALK_RUNS` names, with each
    /// count of bytes before a run `TREX_WALK_BEFORES` names, each the least of
    /// `TREX_ROUND` times taken in turn with the others, one walk a second time
    /// among them as the copy.
    ///
    /// With `TREX_WALK_MARKS` set each walk is between two marks, each a line
    /// written and a line waited for, so a runner that holds the process reads
    /// what it has used at each: `mark`, then `begin`, or `end` with the round, the
    /// walk's place in it, its name, what it walks and its milliseconds.
    #[test]
    #[ignore = "a measurement over the files TREX_WALK_FILES names, separated by ;"]
    fn how_long_a_walk_in_runs_takes_over_files() {
        let files = std::env::var("TREX_WALK_FILES").expect("TREX_WALK_FILES names the files");
        let rounds: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND says how many rounds").parse().expect("TREX_ROUND is a count");
        let counts = |name: &str| -> Vec<usize> {
            match std::env::var(name) {
                Ok(list) => list.split(';').filter(|count| !count.is_empty()).map(|count| count.parse().expect("a count of bytes")).collect(),
                Err(std::env::VarError::NotPresent) => Vec::new(),
                Err(why) => panic!("{name}: {why}"),
            }
        };
        let (heads, lengths, befores) = (counts("TREX_WALK_HEADS"), counts("TREX_WALK_RUNS"), counts("TREX_WALK_BEFORES"));
        let marked = std::env::var_os("TREX_WALK_MARKS").is_some();
        let mark = |what: std::fmt::Arguments<'_>| {
            if marked {
                println!("mark\t{what}");
                let mut back = String::new();
                std::io::stdin().read_line(&mut back).expect("a line is read back");
                assert!(!back.is_empty(), "the runner writes a line back at each mark");
            }
        };
        let cfg = SpectralConfig::default();
        for path in files.split(';') {
            let raw = std::fs::read(path).expect("the file reads");
            let name = std::path::Path::new(path).file_name().and_then(|n| n.to_str()).expect("a file name").to_string();
            let whole = if name.ends_with(".jpg") || name.ends_with(".jpeg") { crate::jpeg::decode(&raw).expect("the JPEG reads").pixels } else { raw };
            let sizes: Vec<usize> = heads.iter().copied().filter(|&head| head < whole.len()).chain([whole.len()]).collect();
            for size in sizes {
                let input = &whole[..size];
                let mut ways: Vec<(usize, usize)> = Vec::new();
                for run in lengths.iter().copied().chain([run_for(size, &cfg)]) {
                    let run = run.next_multiple_of(cfg.hop.max(1));
                    ways.extend(befores.iter().copied().chain([WALK_BEFORE]).map(|before| (run, before)));
                }
                ways.sort_unstable();
                ways.dedup();
                // One walk, the same again as the copy, and the ways in runs.
                let arms: Vec<(String, Option<(usize, usize)>)> = [("one walk".to_string(), None), ("copy".to_string(), None)]
                    .into_iter()
                    .chain(ways.iter().map(|&way| (format!("runs of {} with {} before", way.0, way.1), Some(way))))
                    .collect();
                let (field, _passed) = walk(input, &cfg, Needs::all(), Vec::new(), true);
                let mut took = vec![(f64::INFINITY, 0usize, 0usize); arms.len()];
                for round in 0..rounds {
                    for place in 0..arms.len() {
                        let arm = (round + place) % arms.len();
                        mark(format_args!("begin"));
                        let began = std::time::Instant::now();
                        let (made, tried, met) = match arms[arm].1 {
                            None => (walk(input, &cfg, Needs::all(), Vec::new(), true).0, 0, 0),
                            Some((run, before)) => walk_in_runs(input, &cfg, Needs::all(), Vec::new(), run, before, false),
                        };
                        let ms = began.elapsed().as_secs_f64() * 1e3;
                        mark(format_args!("end\t{round}\t{place}\t{}\t{name} {size}\t{ms:.4}", arms[arm].0));
                        assert!(made.frames == field.frames && made.boundaries == field.boundaries, "{name}, {}", arms[arm].0);
                        took[arm] = (took[arm].0.min(ms), tried, met);
                    }
                }
                for ((arm, _), (least, tried, met)) in arms.iter().zip(&took) {
                    println!("walk\t{name}\t{size}\t{arm}\t{met} of {tried} meet\t{least:.3}\t{:.3}", least / took[0].0);
                }
            }
        }
    }

    /// Where the guesses of a walk in runs miss, over the files
    /// `TREX_WALK_FILES` names separated by `;`. One walk of each file's texture
    /// readings, and one of every reading, is made a run at a time; then each run
    /// after the first is walked from a guess made `before` bytes ahead of it, for
    /// each count `TREX_WALK_BEFORES` names and [`WALK_BEFORE`]. For a guess that
    /// does not carry at the run's first byte what the walk carries there, a line
    /// gives the lanes whose bits differ, each the guess's value over the walk's,
    /// and the first mark of the run at which the guessed walk carries what the
    /// walk carries, if one does; a line for each count tallies the lanes, each
    /// with the most floats it differed by.
    #[test]
    #[ignore = "a measurement over the files TREX_WALK_FILES names, separated by ;"]
    fn where_the_guesses_of_a_walk_in_runs_miss_over_files() {
        let files = std::env::var("TREX_WALK_FILES").expect("TREX_WALK_FILES names the files");
        let named: Vec<usize> = match std::env::var("TREX_WALK_BEFORES") {
            Ok(list) => list.split(';').filter(|count| !count.is_empty()).map(|count| count.parse().expect("a count of bytes")).collect(),
            Err(std::env::VarError::NotPresent) => Vec::new(),
            Err(why) => panic!("TREX_WALK_BEFORES: {why}"),
        };
        let befores: Vec<usize> = named.into_iter().chain([WALK_BEFORE]).collect();
        let cfg = SpectralConfig::default();
        let lane = |k: usize| {
            if k < N_BANDS {
                format!("band {}:{}", k / N_CLASSES, k % N_CLASSES)
            } else if k == WIDE {
                "wide".to_string()
            } else {
                format!("unread lane {k}")
            }
        };
        for path in files.split(';') {
            let input = std::fs::read(path).expect("the file reads");
            let name = std::path::Path::new(path).file_name().and_then(|n| n.to_str()).expect("a file name").to_string();
            let n = input.len();
            let run = run_for(n, &cfg);
            for needs in [Needs::texture(), Needs::all()] {
                let mut ones: Vec<Walked> = Vec::new();
                let mut carry = Carry::start(&cfg);
                for own in (0..n).step_by(run) {
                    let part = Part { from: own, own, to: (own + run).min(n), begin: 0, carry, against: &[], rests: true };
                    let walked = walk_part(&input, &cfg, needs, &part, false, |_frame| {});
                    carry = walked.after;
                    ones.push(walked);
                }
                for &before in &befores {
                    let (mut first, mut later, mut beyond) = (0usize, 0usize, 0usize);
                    let mut lanes = [(0usize, 0u32); LANES_OF_BANK];
                    for (k, one) in ones.iter().enumerate().skip(1) {
                        let own = k * run;
                        let from = between_characters(&input, own.saturating_sub(before).max(1), own);
                        let guess = guessed_at(&input, &cfg, needs, seen_in(&input[..from]), from..own);
                        let part = Part { from, own, to: (own + run).min(n), begin: from, carry: guess, against: &[], rests: true };
                        let walked = walk_part(&input, &cfg, needs, &part, false, |_frame| {});
                        if walked.at_own.goes_on_as(&one.at_own, own, &cfg) {
                            first += 1;
                            continue;
                        }
                        let (g, t) = (&walked.at_own, &one.at_own);
                        let mut differ = Vec::new();
                        for (j, (a, b)) in g.bank.iter().zip(t.bank.iter()).enumerate() {
                            if a.to_bits() != b.to_bits() {
                                lanes[j].0 += 1;
                                lanes[j].1 = lanes[j].1.max(a.to_bits().abs_diff(b.to_bits()));
                                differ.push(format!("{} {a:e} over {b:e}", lane(j)));
                            }
                        }
                        beyond += usize::from(differ.is_empty());
                        let met = walked.marks.iter().find(|mark| one.marks.iter().any(|m| m.at == mark.at && mark.carry.goes_on_as(&m.carry, mark.at, &cfg)));
                        later += usize::from(met.is_some());
                        let after = match met {
                            Some(mark) => format!("met {} bytes in", mark.at - own),
                            None => "met at no mark of its run".to_string(),
                        };
                        println!("miss\t{name}\t{needs:?}\t{before}\t{own}\t{after}\t{}", differ.join(", "));
                    }
                    let tally: Vec<String> = (0..LANES_OF_BANK).filter(|&j| lanes[j].0 > 0).map(|j| format!("{} {} up to {} floats", lane(j), lanes[j].0, lanes[j].1)).collect();
                    println!(
                        "runs\t{name}\t{n} bytes\truns of {run}\t{needs:?}\t{before} before\t{} guessed, {first} met at the first byte, {later} at a later mark, {beyond} differ in no lane\t{}",
                        ones.len().saturating_sub(1),
                        tally.join(", ")
                    );
                }
            }
        }
    }

    /// How long a walk takes over the files `TREX_WALK_FILES` names separated by
    /// `;`, a JPEG by its pixels, and what it makes: the least of `TREX_ROUND` times,
    /// and a hash of every frame's bits and of the boundaries, to compare between
    /// builds.
    #[test]
    #[ignore = "a measurement over the files TREX_WALK_FILES names, separated by ;"]
    fn how_long_a_walk_takes_over_files() {
        let files = std::env::var("TREX_WALK_FILES").expect("TREX_WALK_FILES names the files");
        let rounds: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND says how many rounds").parse().expect("TREX_ROUND is a count");
        let cfg = SpectralConfig::default();
        for path in files.split(';') {
            let raw = std::fs::read(path).expect("the file reads");
            let name = std::path::Path::new(path).file_name().and_then(|n| n.to_str()).expect("a file name").to_string();
            let input = if name.ends_with(".jpg") || name.ends_with(".jpeg") { crate::jpeg::decode(&raw).expect("the JPEG reads").pixels } else { raw };
            let mut room = Vec::with_capacity(frame_count(input.len(), &cfg));
            let (mut least, mut made, mut fills) = (f64::INFINITY, 0u64, 0);
            for _ in 0..rounds {
                room.clear();
                let began = std::time::Instant::now();
                let (field, passed) = walk(&input, &cfg, Needs::all(), room, true);
                least = least.min(began.elapsed().as_secs_f64());
                fills = passed;
                let mut hash = 0xCBF2_9CE4_8422_2325u64;
                let mut take = |bits: u64| hash = (hash ^ bits).wrapping_mul(0x0100_0000_01B3).rotate_left(23);
                for frame in &field.frames {
                    frame.bands.iter().for_each(|band| take(u64::from(band.to_bits())));
                    take(u64::from(frame.entropy.to_bits()));
                    take(u64::from(frame.period));
                    take(u64::from(frame.period_strength.to_bits()));
                    take(u64::from(frame.novelty.to_bits()));
                    take(u64::from(frame.wide.to_bits()));
                }
                field.boundaries.iter().for_each(|&at| take(at as u64));
                made = hash;
                room = field.frames;
            }
            let walked = input.len() - fills;
            println!("{name}: {} bytes, {fills} in fills, {:.1} ms, {:.2} ns a byte walked, made {made:016x}", input.len(), least * 1e3, least * 1e9 / walked as f64);
            let none = Needs::none();
            let parts = [
                ("none", none),
                ("bands", Needs { bands: true, ..none }),
                ("entropy", Needs { entropy: true, ..none }),
                ("bands, entropy", Needs { bands: true, entropy: true, ..none }),
                ("bands, entropy, onset", Needs { bands: true, entropy: true, onset: true, ..none }),
                ("novelty", Needs { novelty: true, ..none }),
                ("period", Needs { period: true, ..none }),
            ];
            if std::env::var_os("TREX_WALK_PARTS").is_some() {
                for (what, needs) in parts {
                    let mut least = f64::INFINITY;
                    for _ in 0..rounds {
                        room.clear();
                        let began = std::time::Instant::now();
                        let (field, _passed) = walk(&input, &cfg, needs, room, false);
                        least = least.min(began.elapsed().as_secs_f64());
                        room = field.frames;
                    }
                    println!("{name}: {what}: {:.2} ns a byte", least * 1e9 / input.len() as f64);
                }
            }
        }
    }
}

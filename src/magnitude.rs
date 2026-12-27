//! The magnitude axis: each token's order of magnitude, with its energy and
//! gradient.
//!
//! Every other axis discards the scale of a value. A `Number` token is just a
//! span (`src/token.rs` carries no parsed value), so `5` and `5000000000` are
//! identical to the lexer, to `shape` (both `Number`, same silhouette), to
//! `spectral` (both made of digits), and to `orbit` (each its own orbit).
//! The magnitude axis reads the one thing they all drop: how big a value is.
//!
//! Each token's magnitude `m(t)` is `log10` of the value of a number and of a
//! value with a unit (a duration, a size, a percentage, an amount of money or
//! a quantity), and `log2` of any other token's length in bytes. Two readings
//! are computed from it:
//!
//! - **energy**, the sum of `m^2` over a trailing window, which is high where
//!   large values cluster (and `total_energy`, the sum over the whole stream);
//! - **gradient**, `m[i] - m[i-1]`, the change from one token to the next (a
//!   steady ramp, a settling, a jump).
//!
//! A **jump** is a token whose gradient is at least a threshold in size: a
//! change of scale (a `5` next to a `5000000000`) no other axis can see.
//! Documented in `wiki/content/docs/reference/axes/magnitude.md`.

use crate::exact::ExactSum;
use crate::token::{Token, TokenKind};

/// Settings for the magnitude reader. `Default` suits general token input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MagnitudeConfig {
    /// How many trailing tokens the local energy `sum(m^2)` adds up.
    pub energy_window: usize,
    /// `|gradient|` at or past this (in orders of magnitude) is a scale
    /// discontinuity.
    pub jump_threshold: f32,
    /// A token whose magnitude is this many standard deviations from the stream
    /// mean is a scale outlier.
    pub outlier_sigma: f32,
}

impl Default for MagnitudeConfig {
    fn default() -> Self {
        Self {
            energy_window: 16,
            jump_threshold: 3.0,
            outlier_sigma: 2.5,
        }
    }
}

/// One token's magnitude, gradient and energy.
#[derive(Clone, Copy, Debug, Default)]
pub struct MagnitudeFrame {
    /// `m(t)`, as [`token_magnitude`] gives it.
    pub magnitude: f32,
    /// `dm/dt`: the change from the previous token's magnitude.
    pub gradient: f32,
    /// Local energy: `sum(m^2)` over the trailing `energy_window` tokens.
    pub energy: f32,
}

/// The scale side table: one frame for each token it was read from. It keeps
/// no copy of their spans, so its queries by byte offset take those tokens.
#[derive(Clone, Debug, Default)]
pub struct MagnitudeField {
    /// Token count.
    pub n_tokens: usize,
    /// One frame per token.
    pub frames: Vec<MagnitudeFrame>,
    /// The byte offsets of the jumps (`|gradient|` at or past the threshold).
    pub jumps: Vec<usize>,
    /// The energy `sum(m^2)` over the whole stream, summed exactly, so it is
    /// the same in any order of the tokens.
    pub total_energy: f32,
    /// Stream magnitude mean and standard deviation (for outlier queries).
    mean: f32,
    std: f32,
    outlier_sigma: f32,
}

impl MagnitudeField {
    /// The magnitude `m(t)` of the token covering `byte` (`0.0` if empty).
    /// `tokens` are the ones the field was read from.
    ///
    /// # Panics
    ///
    /// `tokens` are not as many as the field's frames.
    #[must_use]
    pub fn magnitude_at(&self, tokens: &[Token], byte: usize) -> f32 {
        crate::token::covering(self.n_tokens, tokens, byte)
            .and_then(|i| self.frames.get(i))
            .map_or(0.0, |f| f.magnitude)
    }

    /// The gradient `dm/dt` at `byte`. `tokens` are the ones the field was
    /// read from.
    ///
    /// # Panics
    ///
    /// `tokens` are not as many as the field's frames.
    #[must_use]
    pub fn gradient_at(&self, tokens: &[Token], byte: usize) -> f32 {
        crate::token::covering(self.n_tokens, tokens, byte)
            .and_then(|i| self.frames.get(i))
            .map_or(0.0, |f| f.gradient)
    }

    /// The energy `sum(m^2)` of the tokens that overlap `[start, end)`, summed
    /// exactly, so it is the same in any order of the tokens. `tokens` are
    /// the ones the field was read from.
    ///
    /// # Panics
    ///
    /// `tokens` are not as many as the field's frames.
    #[must_use]
    pub fn energy_of(&self, tokens: &[Token], start: usize, end: usize) -> f32 {
        crate::token::read_from(self.n_tokens, tokens);
        tokens
            .iter()
            .zip(&self.frames)
            .filter(|(t, _)| t.start() < end && t.end() > start)
            .fold(ExactSum::default(), |mut energy, (_, f)| {
                energy.add_square(f.magnitude);
                energy
            })
            .value() as f32
    }

    /// The scale outliers: token indices whose magnitude is at least
    /// `outlier_sigma` standard deviations from the stream mean. The anomalies
    /// no other axis can see - a huge value among small ones.
    #[must_use]
    pub fn outliers(&self) -> Vec<usize> {
        if self.std <= f32::EPSILON {
            return Vec::new();
        }
        self.frames
            .iter()
            .enumerate()
            .filter(|(_, f)| ((f.magnitude - self.mean) / self.std).abs() >= self.outlier_sigma)
            .map(|(i, _)| i)
            .collect()
    }
}

/// The base-ten order of a Number token's value: the logarithm of its
/// magnitude, read from any form the lexer reads as one number (underscores,
/// a radix prefix, an exponent) at any size. `None` for zero and for text
/// that is not a number.
///
/// Most numbers are plain decimal digits, which parse as an integer in place,
/// and digits with a point parse as a float. Every other form, and a value
/// past a float's range, is read by [`crate::typed::number_value`], whose
/// logarithm stays finite at any power of ten, so `1e999999` is 999999 and
/// never infinity.
fn number_order(s: &str) -> Option<f64> {
    let s = s.trim();
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
        match s.parse::<u64>() {
            Ok(0) => return None,
            Ok(v) => return Some((v as f64).log10()),
            Err(too_long) => {
                debug_assert_eq!(*too_long.kind(), std::num::IntErrorKind::PosOverflow, "{s:?}");
            }
        }
    }
    if s.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        match s.parse::<f64>() {
            Ok(v) if v.is_finite() && v > 0.0 => return Some(v.log10()),
            Ok(_zero_or_past_a_float) => {}
            Err(_not_a_float) => {}
        }
    }
    crate::typed::number_value(s)?.log10()
}

/// `log2` of every byte length from 0 to 256, filled once from the same
/// expression a longer length computes, so a length in the table gets the
/// value the call would give. The table covers 99.9% of the tokens of every
/// corpus measured for it: tokens average three to five bytes, and the ones
/// past 256 are 0.003% of a 3.7 MB code corpus's and 0.056% of a 12 MB text
/// corpus's. A longer token calls `log2`.
fn log2_of_length() -> &'static [f32; 257] {
    static TABLE: crate::set_once::SetOnce<[f32; 257]> = crate::set_once::SetOnce::new();
    TABLE.get_or_build(|| std::array::from_fn(|n| (n.max(1) as f32).log2()))
}

/// `m(t)` for one token: the decimal order of magnitude of a number, and of a
/// value with a unit in one unit for each kind (a duration in milliseconds, a
/// size in bytes, a percentage and an amount of money as the number, a quantity
/// in one unit of its family). Any other token has its binary order of
/// magnitude, which is `log2` of its length in bytes.
#[must_use]
pub fn token_magnitude(kind: TokenKind, tok_bytes: &[u8]) -> f32 {
    match kind {
        TokenKind::Number => {
            let s = String::from_utf8_lossy(tok_bytes);
            match number_order(&s) {
                Some(order) => order as f32,
                None => 0.0,
            }
        }
        // One unit for each kind, so 1900ms and 1.9s have the same size.
        TokenKind::Duration | TokenKind::ByteSize | TokenKind::Percent | TokenKind::Money | TokenKind::Quantity => {
            crate::typed::unit_order(kind, &String::from_utf8_lossy(tok_bytes)).map_or(0.0, |order| order as f32)
        }
        // A sample's order of magnitude is its amplitude's, the value
        // centered on zero, so a silent sample reads as zero like a zero.
        TokenKind::Sample(form) => match form.amplitude(tok_bytes) {
            Some(a) if a.abs() >= 1.0 => a.abs().log10() as f32,
            _ => 0.0,
        },
        // A mesh file's binary value's order of magnitude is its number's
        // decimal order, as a written number's is; a value under one in size,
        // and one that is not a number, read as zero.
        TokenKind::Value(form) => match form.value(tok_bytes).map(crate::samples::SampleValue::as_f64) {
            Some(v) if v.abs() >= 1.0 && v.is_finite() => v.abs().log10() as f32,
            _ => 0.0,
        },
        // A pixel's magnitude is the change around it, which its own bytes
        // do not carry: the engine reads it from the pixel axes of the
        // reading, and a pixel on its own reads as flat ground.
        TokenKind::Pixel(_) | TokenKind::Instruction(_) => 0.0,
        // A cell's magnitude is its number's decimal order, read from its
        // bytes; a text cell's head, a blob and a `NULL` read as zero.
        TokenKind::Cell(_) => match crate::rows::cell_at(tok_bytes, 0) {
            Some((crate::rows::Value::Int(i), _)) if i != 0 => (i.unsigned_abs() as f64).log10() as f32,
            Some((crate::rows::Value::Real(r), _)) if r.abs() >= 1.0 => r.abs().log10() as f32,
            _ => 0.0,
        },
        TokenKind::Rowid => match crate::rows::rowid_at(tok_bytes, 0) {
            Some(i) if i != 0 => (i.unsigned_abs() as f64).log10() as f32,
            _ => 0.0,
        },
        // An atom's magnitude is its value's decimal order, as a number's is.
        TokenKind::Atom(form) => match form.value(tok_bytes) {
            Some(v) if v != 0 => (v.unsigned_abs() as f64).log10() as f32,
            _ => 0.0,
        },
        // An event's magnitude is a note's octave, or the decimal order of a
        // control, pressure, bend or program value, or of a tempo's beats a
        // minute.
        TokenKind::Event(_) => crate::events::magnitude(tok_bytes),
        _ => {
            let n = tok_bytes.len();
            match log2_of_length().get(n) {
                Some(&m) => m,
                None => (n as f32).log2(),
            }
        }
    }
}

/// Analyze a token stream with the default configuration.
#[must_use]
pub fn analyze(tokens: &[Token], bytes: &[u8]) -> MagnitudeField {
    analyze_with(tokens, bytes, &MagnitudeConfig::default())
}

/// Tokenize `bytes` (the significant-token lexer) and analyze - the convenience
/// path for consumers that have only bytes.
#[must_use]
pub fn analyze_bytes(bytes: &[u8]) -> MagnitudeField {
    let toks = crate::tokutil::lex_sig(bytes);
    analyze(&toks, bytes)
}

/// The full one-pass reader: magnitude, its derivative (gradient), and its
/// windowed integral (energy), plus jumps and outlier statistics.
#[must_use]
pub fn analyze_with(tokens: &[Token], bytes: &[u8], cfg: &MagnitudeConfig) -> MagnitudeField {
    let n = tokens.len();
    let mut field = MagnitudeField {
        n_tokens: n,
        frames: Vec::with_capacity(n),
        jumps: Vec::new(),
        total_energy: 0.0,
        mean: 0.0,
        std: 0.0,
        outlier_sigma: cfg.outlier_sigma,
    };
    if n == 0 {
        return field;
    }

    // m(t): the magnitude scalar field.
    let mags: Vec<f32> = tokens
        .iter()
        .map(|t| token_magnitude(t.kind, &bytes[t.span()]))
        .collect();

    // mean / std of the field (for outlier queries) + the total energy integral.
    let sum: f32 = mags.iter().copied().sum();
    let mean = sum / n as f32;
    let var: f32 = mags.iter().map(|&m| (m - mean) * (m - mean)).sum::<f32>() / n as f32;
    field.mean = mean;
    field.std = var.sqrt();
    field.total_energy = mags
        .iter()
        .fold(ExactSum::default(), |mut energy, &m| {
            energy.add_square(m);
            energy
        })
        .value() as f32;

    let mut frames: Vec<MagnitudeFrame> = Vec::with_capacity(n);
    for i in 0..n {
        // gradient dm/dt: change from the previous token.
        let gradient = if i > 0 { mags[i] - mags[i - 1] } else { 0.0 };

        // a jump: |gradient| past the threshold is a scale discontinuity.
        if i > 0 && gradient.abs() >= cfg.jump_threshold {
            field.jumps.push(tokens[i].start());
        }

        // local energy: sum(m^2) over the trailing window.
        let lo = i.saturating_sub(cfg.energy_window.saturating_sub(1));
        let energy: f32 = mags[lo..=i].iter().map(|&m| m * m).sum();

        frames.push(MagnitudeFrame {
            magnitude: mags[i],
            gradient,
            energy,
        });
    }
    field.frames = frames;
    field
}

/// The magnitude field of `input`'s significant tokens under `cfg`, read across
/// the cores from the size at which that is faster, handed back to keep as long
/// as the caller likes. Through an [`Input`](crate::lattice::Input) under the
/// default settings it is the field the input's lattice keeps, made on the first
/// ask; under other settings it is made for this call over the kept lex. A kept
/// field the memory limit drops stops counting against the limit, and a caller
/// that still has it keeps its memory until letting it go.
#[must_use]
pub fn analyze_in(input: &(impl crate::lattice::AsInput + ?Sized), cfg: &MagnitudeConfig) -> std::sync::Arc<MagnitudeField> {
    use crate::lattice::input::sealed::{Given, Token as Asked};
    match crate::lattice::AsInput::given(input, Asked(())) {
        Given::Bytes(bytes) => std::sync::Arc::new(analyze_across_cores_with(&crate::lattice::input::significant_lex(bytes), bytes, cfg)),
        Given::Input(input) => {
            let read = input.read();
            if *cfg == MagnitudeConfig::default() {
                std::sync::Arc::clone(read.magnitude_field())
            } else {
                std::sync::Arc::new(analyze_across_cores_with(read.significant_tokens(), read.bytes(), cfg))
            }
        }
    }
}

/// Below this many tokens [`analyze_across_cores`] reads the field in one
/// walk. Timed with the arms taking turns in one process, the runs took 1.0 of
/// the walk's time at 12,000 tokens, 0.44 at 48,000 and 0.25 to 0.38 from
/// 190,000 up.
const ACROSS_FROM: usize = 1 << 14;

/// The tokens each run of [`analyze_across_cores`] reads.
const RUN: usize = 1 << 12;

/// About how many nanoseconds a token takes to read, which only says how the runs
/// are shared.
const TOKEN_NS: usize = 20;

/// [`analyze`] read in runs across the cores: the same field, bit for bit.
#[must_use]
pub fn analyze_across_cores(tokens: &[Token], bytes: &[u8]) -> MagnitudeField {
    analyze_across_cores_with(tokens, bytes, &MagnitudeConfig::default())
}

/// [`analyze_with`] read in runs across the cores: the same field, bit for
/// bit.
///
/// A token's magnitude is read from its own bytes, its gradient from the
/// token before it and its local energy from the `energy_window` tokens ending
/// at it, so a run reads its frames from its own tokens and those just before
/// them. The total energy is an exact sum, so each run sums its own and the
/// runs' sums join. The stream's mean and spread, which the outliers are
/// measured against, are its `f32` sums in token order, read in one walk over
/// the magnitudes.
#[must_use]
pub fn analyze_across_cores_with(tokens: &[Token], bytes: &[u8], cfg: &MagnitudeConfig) -> MagnitudeField {
    if tokens.len() < ACROSS_FROM {
        return analyze_with(tokens, bytes, cfg);
    }
    analyze_in_runs(tokens, bytes, cfg, RUN)
}

/// [`analyze_across_cores_with`] in runs of `run_len` tokens.
fn analyze_in_runs(tokens: &[Token], bytes: &[u8], cfg: &MagnitudeConfig, run_len: usize) -> MagnitudeField {
    let n = tokens.len();
    // A frame reads the tokens before it as far back as its energy window and
    // at least the one its gradient takes.
    let before = cfg.energy_window.saturating_sub(1).max(1);
    let reading = crate::trace::phase("the magnitude field: the frames, in runs across the cores");
    let (frames, runs) = crate::filled::filled_in_runs_taking(n, run_len, TOKEN_NS, |from, slots| {
        let first = from.saturating_sub(before);
        let mags: Vec<f32> = tokens[first..from + slots.len()].iter().map(|t| token_magnitude(t.kind, &bytes[t.span()])).collect();
        let (mut jumps, mut energy) = (Vec::new(), ExactSum::default());
        for i in from..from + slots.len() {
            let m = mags[i - first];
            let gradient = if i > 0 { m - mags[i - 1 - first] } else { 0.0 };
            let lo = i.saturating_sub(cfg.energy_window.saturating_sub(1));
            slots.push(MagnitudeFrame { magnitude: m, gradient, energy: mags[lo - first..=i - first].iter().map(|&m| m * m).sum() });
            if i > 0 && gradient.abs() >= cfg.jump_threshold {
                jumps.push(tokens[i].start());
            }
            energy.add_square(m);
        }
        (jumps, energy)
    });
    drop(reading);
    let _reading = crate::trace::phase("the magnitude field: the mean and spread, in one walk");
    let jumps = runs.iter().flat_map(|(jumps, _)| jumps.iter().copied()).collect();
    let total_energy = runs.iter().fold(ExactSum::default(), |total, (_, energy)| total.join(energy)).value() as f32;
    let sum: f32 = frames.iter().map(|f| f.magnitude).sum();
    let mean = sum / n as f32;
    let var: f32 = frames.iter().map(|f| (f.magnitude - mean) * (f.magnitude - mean)).sum::<f32>() / n as f32;
    MagnitudeField { n_tokens: n, frames, jumps, total_energy, mean, std: var.sqrt(), outlier_sigma: cfg.outlier_sigma }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text of the kinds the magnitude axis reads: numbers from tiny to past a
    /// float's range, words, brackets and characters of several bytes.
    fn mixed(len: usize) -> Vec<u8> {
        let mut out = String::new();
        let mut i = 0u64;
        while out.len() < len {
            i += 1;
            out.push_str(&match i % 5 {
                0 => format!("x_{i} = {} ;\n", i * 7919 % 100_003),
                1 => format!("{}e{} 0.000{i} 1_000_{i:03}\n", i % 9 + 1, i % 400),
                2 => "the quiet meadow held its breath\n".to_string(),
                3 => format!("f({}, [{}]) caf\u{e9} \u{65e5}\u{672c}\n", i * i, 10u64.pow((i % 19) as u32)),
                _ => format!("0x{:x} -{} +{}.{}\n", i * 31, i, i % 97, i % 13),
            });
        }
        out.into_bytes()
    }

    /// The field read in runs is the field read in one walk, bit for bit, at
    /// runs that cut it anywhere: every frame, every jump, the total energy
    /// and the outliers.
    #[test]
    fn the_field_read_in_runs_is_the_field_read_in_one_walk() {
        let bytes = mixed(400_000);
        let sig: Vec<Token> = crate::lexer::lex(&bytes).into_iter().filter(Token::is_significant).collect();
        let walk = analyze(&sig, &bytes);
        assert!(!walk.jumps.is_empty() && !walk.outliers().is_empty(), "the text exercises the axis");
        let bits = |f: &MagnitudeField| -> Vec<[u32; 3]> {
            f.frames.iter().map(|fr| [fr.magnitude.to_bits(), fr.gradient.to_bits(), fr.energy.to_bits()]).collect()
        };
        for run_len in [1, 7, 100, 4096, RUN] {
            let runs = analyze_in_runs(&sig, &bytes, &MagnitudeConfig::default(), run_len);
            assert_eq!(bits(&runs), bits(&walk), "frames, runs of {run_len}");
            assert_eq!(runs.n_tokens, walk.n_tokens, "tokens, runs of {run_len}");
            assert_eq!(runs.jumps, walk.jumps, "jumps, runs of {run_len}");
            assert_eq!(runs.total_energy.to_bits(), walk.total_energy.to_bits(), "total energy, runs of {run_len}");
            assert_eq!(runs.outliers(), walk.outliers(), "outliers, runs of {run_len}");
        }
        // Settings a command's flags give: a window of one token, a wide one,
        // and other cuts for a jump and an outlier.
        for cfg in [
            MagnitudeConfig { energy_window: 1, jump_threshold: 1.0, outlier_sigma: 1.5 },
            MagnitudeConfig { energy_window: 0, jump_threshold: 3.0, outlier_sigma: 2.5 },
            MagnitudeConfig { energy_window: 300, jump_threshold: 0.5, outlier_sigma: 3.0 },
        ] {
            let walk = analyze_with(&sig, &bytes, &cfg);
            let runs = analyze_in_runs(&sig, &bytes, &cfg, 64);
            assert_eq!(bits(&runs), bits(&walk), "frames under {cfg:?}");
            assert_eq!(runs.jumps, walk.jumps, "jumps under {cfg:?}");
            assert_eq!(runs.outliers(), walk.outliers(), "outliers under {cfg:?}");
        }
        let small = &sig[..100];
        assert_eq!(bits(&analyze_across_cores(small, &bytes)), bits(&analyze(small, &bytes)), "a short stream is read in one walk");
        assert_eq!(bits(&analyze_across_cores(&sig, &bytes)), bits(&walk));
    }

    fn field(s: &str) -> MagnitudeField {
        analyze_bytes(s.as_bytes())
    }

    #[test]
    fn scale_outlier_is_detected() {
        // A huge value among small ones: every other axis sees only `Number`
        // tokens, and here it is a magnitude outlier and a jump.
        let f = field("x = 5 ; y = 6 ; z = 5000000000 ; w = 7");
        assert!(!f.jumps.is_empty(), "the 5 -> 5e9 jump should register");
        assert!(
            !f.outliers().is_empty(),
            "the huge value should be a scale outlier"
        );
    }

    #[test]
    fn magnitude_ramp_has_steady_positive_gradient() {
        // Orders of magnitude climbing: 1 10 100 1000 10000 - the gradient is
        // steadily positive (a ramp in log space).
        let f = field("1 10 100 1000 10000 100000");
        let num_grads: Vec<f32> = f
            .frames
            .iter()
            .filter(|fr| fr.gradient.abs() > 0.01)
            .map(|fr| fr.gradient)
            .collect();
        assert!(
            !num_grads.is_empty() && num_grads.iter().all(|&g| g > 0.0),
            "a magnitude ramp should show positive gradient, got {num_grads:?}"
        );
    }

    #[test]
    fn energy_is_higher_in_the_heavy_region() {
        // A region of large numbers carries more energy than small ones.
        let text = b"1 2 3 4 999999999 888888888 777777777 666666666";
        let toks = crate::tokutil::lex_sig(text);
        let f = analyze(&toks, text);
        let light = f.energy_of(&toks, 0, 7); // "1 2 3 4" region (small)
        let heavy = f.energy_of(&toks, 8, 50); // the big-number region
        assert!(
            heavy > light,
            "the large-number region should carry more energy ({heavy}) than the small ({light})"
        );
    }

    /// Every length gets the magnitude `log2` gives it, inside the table's
    /// range and past its end.
    #[test]
    fn a_length_s_magnitude_is_its_log2_whether_the_table_holds_it_or_not() {
        let bytes = vec![b'x'; 2048];
        for n in 0..=2048usize {
            let got = token_magnitude(TokenKind::Word, &bytes[..n]);
            let want = (n.max(1) as f32).log2();
            assert_eq!(got.to_bits(), want.to_bits(), "length {n}");
        }
    }

    /// A number's order whichever path reads it: plain digits, digits past
    /// 2^53 and past a u64, a fraction, and every form the lexer reads as one
    /// number - underscores, a radix prefix in either case, an exponent - at
    /// sizes past a float's range, and text that is not a number.
    #[test]
    fn a_number_s_order_is_the_same_whichever_path_reads_it() {
        let close = |text: &str, want: f64| {
            let got = number_order(text).unwrap_or_else(|| panic!("{text:?} reads"));
            assert!((got - want).abs() < 1e-9, "{text:?}: {got} against {want}");
        };
        close("7", 7f64.log10());
        close("007", 7f64.log10());
        close(" 42 ", 42f64.log10());
        close("1000", 3.0);
        close("9007199254740993", 9_007_199_254_740_992f64.log10());
        close("18446744073709551616", 18_446_744_073_709_551_616f64.log10());
        close("99999999999999999999999", 23.0);
        close("3.25", 3.25f64.log10());
        close("1_000_000", 6.0);
        close("1e5", 5.0);
        close("2.5E-3", 2.5e-3f64.log10());
        close("6.02e23", 6.02e23f64.log10());
        close("0x1F", 31f64.log10());
        close("0X1f", 31f64.log10());
        close("0xffff_ffff", 4_294_967_295f64.log10());
        close("0b1010", 1.0);
        close("0o17", 15f64.log10());
        close("1e999999", 999_999.0);
        close("1e-999999", -999_999.0);
        close(&"9".repeat(400), 400.0);
        for none in ["0", "0.0", "0x0", "", "abc", "1..2", "١٢", "0x", "inf", "nan"] {
            assert_eq!(number_order(none), None, "{none:?}");
        }
    }

    #[test]
    fn number_value_drives_magnitude_not_length() {
        // `1000000` (1e6) outranks `9` though both are short: the value sets
        // the magnitude, not the length.
        let f = field("9 1000000");
        assert!(
            f.frames[1].magnitude > f.frames[0].magnitude + 4.0,
            "1e6 should be ~6 orders, 9 ~0.95"
        );
    }

    /// A value with a unit has the order of its value in one unit for each
    /// kind, whatever unit it is written in. A level is ten times its order.
    #[test]
    fn a_value_with_a_unit_has_the_order_of_its_value() {
        let order = |text: &str| -> f64 {
            let toks = crate::tokutil::lex_sig(text.as_bytes());
            assert_eq!(toks.len(), 1, "{text:?} is one token");
            f64::from(token_magnitude(toks[0].kind, text.as_bytes()))
        };
        for (value, spelled) in [
            (1900.0_f64, &["1900ms", "1.9s", "1900 ms", "1900000us"][..]),
            (0.25, &["250us", "0.25ms"]),
            (12_000_000.0, &["3h20m", "200 min"]),
            (5000.0, &["5KB", "5 KB", "5000B", "5 kg", "5000g"]),
            (1_572_864.0, &["1.5MiB", "1536KiB"]),
            (50.0, &["50%", "50 %"]),
            (1234.56, &["$1,234.56"]),
            (3e9, &["3 GHz", "3000 MHz"]),
            (10.0, &["10 m/s", "36 km/h"]),
            (10_000.0, &["10 kPa", "100 mbar"]),
            (20.0, &["20 \u{b0}C", "68 \u{b0}F"]),
            (40.0, &["-40 \u{b0}C"]),
        ] {
            for text in spelled {
                assert!((order(text) - value.log10()).abs() < 1e-5, "{text:?}: {} against {}", order(text), value.log10());
            }
        }
        assert_eq!((order("20 dB"), order("-30 dBm")), (2.0, -3.0));
        for zero in ["0ms", "0B", "0%", "0 kg", "0 \u{b0}C", "$0.00", "0 dB"] {
            assert_eq!(order(zero), 0.0, "{zero:?}");
        }
        // A kind with no number in it is as large as its text is long.
        assert_eq!(order("10.0.0.7"), 3.0);
    }

    #[test]
    fn empty_is_safe() {
        let f = field("");
        assert_eq!(f.n_tokens, 0);
        assert!(f.frames.is_empty());
        assert!(f.jumps.is_empty());
        assert!(f.outliers().is_empty());
        assert_eq!(f.magnitude_at(&[], 0), 0.0);
    }

    /// A byte reads the frame of the token covering it, and a query given
    /// other tokens than the field was read from is refused: the whole lex
    /// has the spaces the significant tokens leave out.
    #[test]
    fn a_byte_reads_the_frame_of_the_token_covering_it() {
        let text = b"x = 5 ; y = 5000000000";
        let toks = crate::tokutil::lex_sig(text);
        let f = analyze(&toks, text);
        let big = toks.iter().position(|t| &text[t.span()] == b"5000000000").expect("the number is a token");
        for byte in toks[big].span() {
            assert_eq!(f.magnitude_at(&toks, byte).to_bits(), f.frames[big].magnitude.to_bits(), "byte {byte}");
            assert_eq!(f.gradient_at(&toks, byte).to_bits(), f.frames[big].gradient.to_bits(), "byte {byte}");
        }
        assert_eq!(f.magnitude_at(&toks, text.len() + 10).to_bits(), f.frames[big].magnitude.to_bits(), "past the end reads the last token");
        let whole = crate::lexer::lex(text);
        assert_ne!(whole.len(), toks.len(), "the whole lex has the spaces");
        let refused = std::panic::catch_unwind(|| f.magnitude_at(&whole, 0));
        assert!(refused.is_err(), "the whole lex is not the tokens the field was read from");
    }
}

//! The observation axis - TREX's vantage substrate.
//!
//! Every reader has a vantage in time. `spectral` reads the stream from one
//! fixed vantage - a single causal forward pass, where the state at `t` is the
//! decayed past. `seam` reads bidirectionally. Neither makes the vantage itself
//! a parameter, nor measures how much the reading depends on it. The observation
//! axis does both: it reads the same temporal signal (local byte-class entropy)
//! from the causal (past-only), anti-causal (future-only), and centered windows,
//! and the disagreement between the past and future readings is the
//! observer-dependence - how much the future disambiguates the past.
//!
//! That disagreement is exactly the bleed / transition / garden-path signal. A
//! causal reader is committed to the past and cannot yet see a change a centered
//! reader would; where the two vantages disagree most is where observation
//! matters - the boundary the causal vantage smears forward. The observation
//! axis locates those contested points directly. Documented in
//! `wiki/content/docs/reference/axes/observation.md`.

/// The window over which each vantage reads (bytes).
const WINDOW: usize = 32;

/// Knobs for the observation reader.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObservationConfig {
    /// Bytes each vantage's window spans.
    pub window: usize,
    /// A contested point's disagreement must reach this (normalized `[0,1]`).
    pub contested_threshold: f32,
    /// Minimum bytes between two contested points at the byte grain; of two
    /// closer maxima the stronger is kept.
    pub contested_min_gap: usize,
}

impl Default for ObservationConfig {
    fn default() -> Self {
        Self {
            window: WINDOW,
            contested_threshold: 0.2,
            contested_min_gap: 8,
        }
    }
}

/// One position's reading across the three vantages.
#[derive(Clone, Copy, Debug, Default)]
pub struct ObservationFrame {
    /// Local byte-class entropy of the past window (the causal vantage).
    pub causal: f32,
    /// ... of the future window (the anti-causal vantage).
    pub anticausal: f32,
    /// ... of the symmetric window (the centered, offline vantage).
    pub centered: f32,
    /// `|causal - anticausal|`: the observer-dependence at this position.
    pub disagreement: f32,
}

/// The vantage side table, keyed by byte offset.
#[derive(Clone, Debug, Default)]
pub struct ObservationField {
    /// Input length in bytes.
    pub len: usize,
    /// One frame per byte.
    pub frames: Vec<ObservationFrame>,
    /// Contested byte offsets: local disagreement maxima past the threshold -
    /// where past and future disagree most (the points the causal vantage
    /// smears).
    pub contested: Vec<usize>,
}

impl ObservationField {
    /// The causal (past-only) reading at `byte`.
    #[must_use]
    pub fn causal_at(&self, byte: usize) -> f32 {
        self.frames.get(byte).map_or(0.0, |f| f.causal)
    }

    /// The anti-causal (future-only) reading at `byte`.
    #[must_use]
    pub fn anticausal_at(&self, byte: usize) -> f32 {
        self.frames.get(byte).map_or(0.0, |f| f.anticausal)
    }

    /// The centered (symmetric, offline) reading at `byte`.
    #[must_use]
    pub fn centered_at(&self, byte: usize) -> f32 {
        self.frames.get(byte).map_or(0.0, |f| f.centered)
    }

    /// The observer-dependence at `byte`.
    #[must_use]
    pub fn disagreement_at(&self, byte: usize) -> f32 {
        self.frames.get(byte).map_or(0.0, |f| f.disagreement)
    }

    /// Is `byte` a contested point (high observer-dependence)?
    #[must_use]
    pub fn is_contested(&self, byte: usize) -> bool {
        self.contested.binary_search(&byte).is_ok()
    }

    /// Is any contested point in the half-open byte range `[lo, hi)`? The
    /// `contested` list is sorted, so this is a binary-search range probe - the
    /// query a dispatch gate uses to ask "does this function overlap a code/data
    /// bleed zone?" before editing it.
    #[must_use]
    pub fn any_contested_in(&self, lo: usize, hi: usize) -> bool {
        if lo >= hi {
            return false;
        }
        let i = self.contested.partition_point(|&c| c < lo);
        self.contested.get(i).is_some_and(|&c| c < hi)
    }
}

/// The byte-class of an ASCII byte: digit / alpha / space / punct. The byte
/// reader reads its input as UTF-8 (`spectral::class_symbols`): a letter
/// outside ASCII is alpha every byte, any other character counts once by its
/// class, and a byte not part of a well-formed character is class 4.
fn class(b: u8) -> usize {
    if b.is_ascii_digit() {
        0
    } else if b.is_ascii_alphabetic() {
        1
    } else if b.is_ascii_whitespace() {
        2
    } else if b < 128 {
        3
    } else {
        4
    }
}

/// The number of byte classes, the byte reader's alphabet.
const N_CLASSES: usize = 5;

/// One vantage's window over a symbol stream, slid a symbol at a time.
///
/// Every vantage is read at every position, and each window is the previous
/// position's window with one symbol added and one dropped, so it keeps its
/// counts and its `sum c*log2(c)` and updates both per symbol rather than
/// recounting the window. The sum is held in fixed point (see
/// [`crate::spectral::FIXED_LOG_SCALE`]) so it is exact however far it slides.
struct Vantage<'a> {
    counts: Vec<u32>,
    /// Symbols in the window, counted or not.
    len: u32,
    /// Symbols in the window that are inside the alphabet. A symbol past
    /// the alphabet was not counted in sizing it, so it is skipped rather than
    /// folded onto a real one, and it still takes its share of the window.
    counted: u32,
    sum_clog: i64,
    lut: &'a [i64],
    /// `log2(len)` for every window length the reader can reach.
    log2_len: &'a [f64],
}

impl<'a> Vantage<'a> {
    fn new(alphabet: usize, lut: &'a [i64], log2_len: &'a [f64]) -> Self {
        Self { counts: vec![0; alphabet], len: 0, counted: 0, sum_clog: 0, lut, log2_len }
    }

    #[inline]
    fn add(&mut self, sym: u32) {
        self.len += 1;
        if let Some(c) = self.counts.get_mut(sym as usize) {
            let old = *c;
            *c = old + 1;
            self.counted += 1;
            self.sum_clog +=
                crate::spectral::fixed_term(self.lut, old + 1) - crate::spectral::fixed_term(self.lut, old);
        }
    }

    #[inline]
    fn remove(&mut self, sym: u32) {
        self.len -= 1;
        if let Some(c) = self.counts.get_mut(sym as usize) {
            let old = *c;
            *c = old - 1;
            self.counted -= 1;
            self.sum_clog -=
                crate::spectral::fixed_term(self.lut, old) - crate::spectral::fixed_term(self.lut, old - 1);
        }
    }

    /// Shannon entropy of the window normalized by `log2(alphabet)`, given
    /// as `norm`; zero for an empty window or a one-symbol alphabet.
    ///
    /// By the count identity, `-sum p*log2(p)` over `p = c / len` is
    /// `(counted / len) * log2(len) - sum_clog / len`; with every symbol
    /// counted the first factor is one.
    #[inline]
    fn entropy(&self, norm: f64) -> f32 {
        if self.len == 0 || norm == 0.0 {
            return 0.0;
        }
        let len = f64::from(self.len);
        let log2_len = self.log2_len.get(self.len as usize).copied().unwrap_or_else(|| len.log2());
        let h = f64::from(self.counted) / len * log2_len
            - self.sum_clog as f64 / (crate::spectral::FIXED_LOG_SCALE * len);
        (h / norm).max(0.0) as f32
    }
}

/// The three vantages at every position of a stream of `n` symbols drawn
/// from `alphabet`, read through `sym`.
///
/// The causal window is the `w` symbols up to and including the position,
/// the anticausal window the `w` after it, and the centered window the
/// `w / 2` on either side of it; each is clipped by the ends of the stream.
fn read_vantages(n: usize, alphabet: usize, w: usize, sym: impl Fn(usize) -> u32) -> Vec<ObservationFrame> {
    let mut frames = Vec::with_capacity(n);
    if n == 0 {
        return frames;
    }
    let half = (w / 2).max(1);
    let norm = if alphabet > 1 { (alphabet as f64).log2() } else { 0.0 };
    let lut = crate::spectral::fixed_log_table();
    let log2_len: Vec<f64> = (0..=(w + 2).min(n + 1)).map(|l| (l as f64).log2()).collect();
    let mut causal = Vantage::new(alphabet, lut, &log2_len);
    let mut anticausal = Vantage::new(alphabet, lut, &log2_len);
    let mut centered = Vantage::new(alphabet, lut, &log2_len);
    // The two forward-looking windows have their first position's symbols
    // before the walk; the causal window takes its first symbol in the walk.
    for j in 1..(1 + w).min(n) {
        anticausal.add(sym(j));
    }
    for j in 0..(1 + half).min(n) {
        centered.add(sym(j));
    }
    for t in 0..n {
        causal.add(sym(t));
        if t > w {
            causal.remove(sym(t - w - 1));
        }
        let c = causal.entropy(norm);
        let a = anticausal.entropy(norm);
        frames.push(ObservationFrame {
            causal: c,
            anticausal: a,
            centered: centered.entropy(norm),
            disagreement: (c - a).abs(),
        });
        // Slide the two forward-looking windows on to the next position.
        if t + 1 < n {
            anticausal.remove(sym(t + 1));
            if t + 1 + w < n {
                anticausal.add(sym(t + 1 + w));
            }
            if t + 1 + half < n {
                centered.add(sym(t + 1 + half));
            }
            if t >= half {
                centered.remove(sym(t - half));
            }
        }
    }
    frames
}

/// How many bytes or positions a leaf of each part of a field read across the
/// cores takes at the least.
#[derive(Clone, Copy, Debug)]
struct Leaves {
    /// Bytes a leaf reads the symbols of.
    symbols: usize,
    /// Positions a run reads the frames of: enough that filling its three
    /// windows, a few dozen symbols, is a small part of its work.
    frames: usize,
    /// Positions a leaf searches for peaks.
    peaks: usize,
}

/// The leaves [`analyze_across_cores`] reads with: the fastest of five sizes
/// timed over 16 KB to 16 MB of code, prose, logs, data and wiki text, with the
/// sizes taking turns in one process, or within one hundredth of the serial
/// walk's time of the fastest. At 64 KB these leaves read the field in 0.39 of
/// the walk's time where leaves four times as large read it in 0.92 to 1.0.
const LEAVES: Leaves = Leaves { symbols: 1 << 14, frames: 1 << 12, peaks: 1 << 12 };

/// About how many nanoseconds a position's frame takes to read, which only says how
/// the runs are shared.
const FRAME_NS: usize = 15;

/// The positions each run of `n` of them reads the frames of: an eighth of a core's
/// share, and `least` at the least.
fn frames_run(n: usize, least: usize) -> usize {
    let cores = crate::cores::count();
    least.max(n.div_ceil(cores * 8))
}

/// [`read_vantages`] over the whole of `symbols`, its positions read in runs of
/// `run` across the cores.
///
/// A window's entropy is a function of the counts in it alone, kept as integers
/// and a fixed-point log sum, whatever order its symbols came in. So a run
/// starting at `from` fills each window with the symbols it has there in the walk
/// from the stream's start, and every frame it reads is the one that walk reads,
/// bit for bit.
fn read_vantages_across_cores(symbols: &[u32], alphabet: usize, w: usize, run: usize) -> Vec<ObservationFrame> {
    let (frames, _) = crate::filled::filled_in_runs_taking(symbols.len(), run, FRAME_NS, |from, slots| read_vantages_over(symbols, alphabet, w, from, slots));
    frames
}

/// The frames of positions `from..from + out.len()` of `symbols` into `out`,
/// each the frame [`read_vantages`] reads there.
fn read_vantages_over(symbols: &[u32], alphabet: usize, w: usize, from: usize, out: &mut crate::filled::Slots<'_, ObservationFrame>) {
    let n = symbols.len();
    let half = (w / 2).max(1);
    let norm = if alphabet > 1 { (alphabet as f64).log2() } else { 0.0 };
    let lut = crate::spectral::fixed_log_table();
    let log2_len: Vec<f64> = (0..=(w + 2).min(n + 1)).map(|l| (l as f64).log2()).collect();
    let mut causal = Vantage::new(alphabet, lut, &log2_len);
    let mut anticausal = Vantage::new(alphabet, lut, &log2_len);
    let mut centered = Vantage::new(alphabet, lut, &log2_len);
    // The causal window as the walk leaves it after the position before
    // `from`; the two forward-looking ones as they are at `from`.
    for &s in &symbols[from.saturating_sub(w + 1)..from] {
        causal.add(s);
    }
    for &s in &symbols[(from + 1).min(n)..(from + 1 + w).min(n)] {
        anticausal.add(s);
    }
    for &s in &symbols[from.saturating_sub(half)..(from + 1 + half).min(n)] {
        centered.add(s);
    }
    for t in from..from + out.len() {
        causal.add(symbols[t]);
        if t > w {
            causal.remove(symbols[t - w - 1]);
        }
        let c = causal.entropy(norm);
        let a = anticausal.entropy(norm);
        out.push(ObservationFrame { causal: c, anticausal: a, centered: centered.entropy(norm), disagreement: (c - a).abs() });
        if t + 1 < n {
            anticausal.remove(symbols[t + 1]);
            if t + 1 + w < n {
                anticausal.add(symbols[t + 1 + w]);
            }
            if t + 1 + half < n {
                centered.add(symbols[t + 1 + half]);
            }
            if t >= half {
                centered.remove(symbols[t - half]);
            }
        }
    }
}

/// From this many symbols [`analyze_symbols`] reads the frames across the cores:
/// fewer are read in less time than a process takes to start the pool.
const SYMBOLS_ACROSS_FROM: usize = 1 << 18;

/// Read the three vantages over a stream of symbols, across the cores where it
/// is long.
///
/// The reading is that a position is contested when what the past says about
/// it and what the future says about it disagree. That is a property of a
/// sequence, so it lifts to the token and supertoken streams by running over
/// their symbols. Positions are in symbol space; a caller maps them through
/// the spans the symbols came from.
///
/// The lift changes what a disagreement means, not how it is measured. Over
/// bytes it finds the point where a word's reading is ambiguous; over tokens
/// it finds the point where the structure read forward and the structure read
/// backward do not agree, which is the garden-path reading at the grain at
/// which structure actually lives.
#[must_use]
pub fn analyze_symbols(
    symbols: &[u32],
    alphabet: usize,
    cfg: &ObservationConfig,
) -> ObservationField {
    let n = symbols.len();
    let w = cfg.window.max(1);
    let frames = if n < SYMBOLS_ACROSS_FROM {
        read_vantages(n, alphabet, w, |j| symbols[j])
    } else {
        // A leaf sets up three windows of counts, one an entry of the alphabet,
        // and fills them a window of symbols long.
        read_vantages_across_cores(symbols, alphabet, w, frames_run(n, LEAVES.frames.max(alphabet).max(w)))
    };
    let mut field = ObservationField { len: n, frames, contested: Vec::new() };
    if n == 0 {
        return field;
    }
    for t in 1..n.saturating_sub(1) {
        let d = field.frames[t].disagreement;
        if d >= cfg.contested_threshold
            && d >= field.frames[t - 1].disagreement
            && d >= field.frames[t + 1].disagreement
        {
            field.contested.push(t);
        }
    }
    field
}

/// Read the observation axis over the token stream, by token kind.
#[must_use]
pub fn analyze_tokens(toks: &[crate::token::Token], cfg: &ObservationConfig) -> ObservationField {
    let symbols: Vec<u32> =
        toks.iter().filter(|t| t.is_significant()).map(|t| t.kind.code()).collect();
    let alphabet = symbols.iter().copied().max().map_or(1, |m| m as usize + 1);
    analyze_symbols(&symbols, alphabet, cfg)
}

/// Read the observation axis over the supertoken stream, by unit role.
#[must_use]
pub fn analyze_supertokens(
    units: &[crate::supertoken::SuperToken],
    cfg: &ObservationConfig,
) -> ObservationField {
    let symbols: Vec<u32> = units.iter().map(|u| u.role.code()).collect();
    let alphabet = symbols.iter().copied().max().map_or(1, |m| m as usize + 1);
    analyze_symbols(&symbols, alphabet, cfg)
}

/// Contested points over the token stream, as byte offsets.
///
/// A contested point here is where the structure read forward and the
/// structure read backward disagree, which is the garden-path reading at the
/// grain of structure rather than the grain of characters.
#[must_use]
pub fn contested_tokens(toks: &[crate::token::Token], cfg: &ObservationConfig) -> Vec<usize> {
    let sig: Vec<&crate::token::Token> = toks.iter().filter(|t| t.is_significant()).collect();
    let symbols: Vec<u32> = sig.iter().map(|t| t.kind.code()).collect();
    let alphabet = symbols.iter().copied().max().map_or(1, |m| m as usize + 1);
    let mut out: Vec<usize> = analyze_symbols(&symbols, alphabet, cfg)
        .contested
        .into_iter()
        .filter_map(|i| sig.get(i).map(|t| t.start()))
        .collect();
    out.sort_unstable();
    out
}

/// Contested points over the supertoken stream, as byte offsets.
#[must_use]
pub fn contested_supertokens(
    units: &[crate::supertoken::SuperToken],
    cfg: &ObservationConfig,
) -> Vec<usize> {
    let symbols: Vec<u32> = units.iter().map(|u| u.role.code()).collect();
    let alphabet = symbols.iter().copied().max().map_or(1, |m| m as usize + 1);
    let mut out: Vec<usize> = analyze_symbols(&symbols, alphabet, cfg)
        .contested
        .into_iter()
        .filter_map(|i| units.get(i).map(|u| u.start))
        .collect();
    out.sort_unstable();
    out
}

/// Analyze `input` with the default configuration.
#[must_use]
pub fn analyze(input: &[u8]) -> ObservationField {
    analyze_with(input, &ObservationConfig::default())
}

/// The full reader: the three vantages and their disagreement per byte, plus the
/// contested points.
#[must_use]
pub fn analyze_with(input: &[u8], cfg: &ObservationConfig) -> ObservationField {
    let n = input.len();
    let w = cfg.window.max(1);
    let symbols = crate::spectral::class_symbols(input, class);
    let frames = read_vantages(n, N_CLASSES, w, |j| symbols[j]);
    let contested = contested_bytes(&frames, cfg);
    ObservationField { len: n, frames, contested }
}

/// The observation field of `input`'s bytes under `cfg`, read across the cores
/// from the size at which that is faster, handed back to keep as long as the
/// caller likes. Through an [`Input`](crate::lattice::Input) under the default
/// settings it is the field the input's lattice keeps, made on the first ask;
/// under other settings it is made for this call. A kept field the memory limit
/// drops stops counting against the limit, and a caller that still has it keeps
/// its memory until letting it go.
#[must_use]
pub fn analyze_in(input: &(impl crate::lattice::AsInput + ?Sized), cfg: &ObservationConfig) -> std::sync::Arc<ObservationField> {
    use crate::lattice::input::sealed::{Given, Token};
    match crate::lattice::AsInput::given(input, Token(())) {
        Given::Bytes(bytes) => std::sync::Arc::new(analyze_across_cores_with(bytes, cfg)),
        Given::Input(input) if *cfg == ObservationConfig::default() => std::sync::Arc::clone(input.read().observation_field()),
        Given::Input(input) => std::sync::Arc::new(analyze_across_cores_with(input.bytes(), cfg)),
    }
}

/// Below this many bytes [`analyze_across_cores`] reads the field in one
/// walk. Timed through a lattice with the arms taking turns in one process, the
/// field read across the cores took 1.0 to 1.15 of the walk's time at 4 and
/// 8 KB of code and prose, where it has a leaf or two, and 0.61 to 0.64 at
/// 24 KB.
const ACROSS_FROM: usize = 16 << 10;

/// [`analyze`], its parts read in runs across the cores: the same field, bit
/// for bit.
#[must_use]
pub fn analyze_across_cores(input: &[u8]) -> ObservationField {
    analyze_across_cores_with(input, &ObservationConfig::default())
}

/// [`analyze_with`], its parts read in runs across the cores: the same field,
/// bit for bit.
#[must_use]
pub fn analyze_across_cores_with(input: &[u8], cfg: &ObservationConfig) -> ObservationField {
    if input.len() < ACROSS_FROM {
        return analyze_with(input, cfg);
    }
    // A run fills three windows before its first frame.
    analyze_in_leaves(input, cfg, Leaves { frames: frames_run(input.len(), LEAVES.frames.max(cfg.window)), ..LEAVES })
}

/// [`analyze_across_cores_with`] with each part read in leaves of `leaves`.
fn analyze_in_leaves(input: &[u8], cfg: &ObservationConfig, leaves: Leaves) -> ObservationField {
    let reading = crate::trace::phase("the observation field: each byte's symbol, in runs across the cores");
    let symbols = symbols_across_cores(input, leaves.symbols);
    drop(reading);
    let reading = crate::trace::phase("the observation field: the frames, in runs across the cores");
    let frames = read_vantages_across_cores(&symbols, N_CLASSES, cfg.window.max(1), leaves.frames);
    drop(reading);
    let _reading = crate::trace::phase("the observation field: the contested points, in runs across the cores");
    let contested = contested_across_cores(&frames, cfg, leaves.peaks);
    ObservationField { len: input.len(), frames, contested }
}

/// Each byte's symbol, as [`crate::spectral::class_symbols`] reads the whole
/// input, read in runs of about `leaf` bytes across the cores.
///
/// A run is cut only before a byte that is not a continuation byte. A character
/// that starts before the cut is then broken by that byte whether or not the
/// input is cut there, and its bytes read as bytes of no character either way,
/// one symbol each; and the reading after the cut starts where the whole
/// reading starts again. So the runs' symbols, put end to end, are the whole
/// input's.
fn symbols_across_cores(input: &[u8], leaf: usize) -> Vec<u32> {
    let n = input.len();
    let mut symbols = vec![0u32; n];
    let mut cuts = vec![0];
    let mut at = leaf;
    while at < n {
        while at < n && input[at] & 0xC0 == 0x80 {
            at += 1;
        }
        if at < n {
            cuts.push(at);
        }
        at += leaf;
    }
    cuts.push(n);
    let mut work: Vec<(&[u8], &mut [u32])> = Vec::with_capacity(cuts.len());
    let mut rest: &mut [u32] = &mut symbols;
    for pair in cuts.windows(2) {
        let (head, tail) = rest.split_at_mut(pair[1] - pair[0]);
        work.push((&input[pair[0]..pair[1]], head));
        rest = tail;
    }
    let plan = crate::filled::plan_taking(work.len(), leaf.saturating_mul(SYMBOL_NS_A_BYTE));
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut work, 1, |_, runs| {
        for (bytes, out) in runs.iter_mut() {
            out.copy_from_slice(&crate::spectral::class_symbols(bytes, class));
        }
    });
    symbols
}

/// What reading a byte's symbol takes, in nanoseconds: 4 to 8 as measured in runs
/// across the cores over code, logs and prose of 256 KB to 16 MB.
const SYMBOL_NS_A_BYTE: usize = 6;

/// Peaks of the disagreement, each position with its disagreement, in order.
type Peaks = Vec<(usize, f32)>;

/// [`contested_bytes`], its peaks found in runs of `leaf` positions across
/// the cores.
///
/// Two peaks bear on each other only through a chain of peaks each closer than
/// the gap to the next: a kept point crowds out only a peak closer than the
/// gap. So the peaks form clusters, each a maximal run in which every
/// peak is closer than the gap to the one before it, and each cluster is
/// thinned alone, strongest first as the whole is, keeping the points the
/// whole input's thinning keeps.
fn contested_across_cores(frames: &[ObservationFrame], cfg: &ObservationConfig, leaf: usize) -> Vec<usize> {
    let n = frames.len();
    if n == 0 {
        return Vec::new();
    }
    let w = cfg.window.max(1);
    let half = (w / 2).max(1);
    let margin = if n > 2 * w { half } else { 0 };
    let (lo, hi) = (margin, n.saturating_sub(margin));
    let mut runs: Vec<(usize, Peaks)> = (lo..hi).step_by(leaf).map(|start| (start, Vec::new())).collect();
    let batch = runs.len().min(u32::MAX as usize) as u32;
    let plan = flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming);
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut runs, 1, |_, slots| {
        for (start, peaks) in slots.iter_mut() {
            for t in *start..(*start + leaf).min(hi) {
                let d = frames[t].disagreement;
                if d < cfg.contested_threshold {
                    continue;
                }
                let left = t.checked_sub(1).map_or(0.0, |j| frames[j].disagreement);
                let right = frames.get(t + 1).map_or(0.0, |f| f.disagreement);
                if d >= left && d >= right && (d > left || d > right) {
                    peaks.push((t, d));
                }
            }
        }
    });
    // Runs a cluster crosses are thinned together, every other run alone.
    let gap = cfg.contested_min_gap;
    let mut groups: Vec<(Peaks, Vec<usize>)> = Vec::new();
    let mut last_peak: Option<usize> = None;
    for (_, peaks) in runs {
        let Some(&(first, _)) = peaks.first() else { continue };
        let crossed = last_peak.is_some_and(|last| gap > 0 && first - last < gap);
        last_peak = peaks.last().map(|&(t, _)| t);
        match groups.last_mut() {
            Some((joined, _)) if crossed => joined.extend(peaks),
            _ => groups.push((peaks, Vec::new())),
        }
    }
    let batch = groups.len().min(u32::MAX as usize) as u32;
    let plan = flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming);
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut groups, 1, |_, slots| {
        for (peaks, kept) in slots.iter_mut() {
            let mut cluster: Vec<(usize, f32)> = Vec::new();
            for &peak in peaks.iter() {
                if let Some(&(last, _)) = cluster.last()
                    && (gap == 0 || peak.0 - last >= gap)
                {
                    thin(&mut cluster, gap, kept);
                }
                cluster.push(peak);
            }
            thin(&mut cluster, gap, kept);
        }
    });
    groups.into_iter().flat_map(|(_, kept)| kept).collect()
}

/// The points of one cluster of peaks the thinning keeps, onto `kept` in
/// order: strongest first, a tie the earlier, each kept unless a kept point
/// is closer than `gap`. The cluster is left empty.
fn thin(cluster: &mut Vec<(usize, f32)>, gap: usize, kept: &mut Vec<usize>) {
    if let [(only, _)] = cluster[..] {
        kept.push(only);
        cluster.clear();
        return;
    }
    cluster.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut chosen = std::collections::BTreeSet::new();
    for &(t, _) in cluster.iter() {
        let crowded = gap > 0 && chosen.range(t.saturating_sub(gap - 1)..=t.saturating_add(gap - 1)).next().is_some();
        if !crowded {
            chosen.insert(t);
        }
    }
    kept.extend(chosen);
    cluster.clear();
}

/// The contested points of the byte grain's `frames`: local maxima of the
/// disagreement at or above the threshold, spaced apart.
pub(crate) fn contested_bytes(frames: &[ObservationFrame], cfg: &ObservationConfig) -> Vec<usize> {
    let n = frames.len();
    if n == 0 {
        return Vec::new();
    }
    let w = cfg.window.max(1);
    let half = (w / 2).max(1);
    // Skip the incomplete-window edges (where a vantage's window runs off the
    // data and disagreement is an artifact of the missing past / future) when
    // the input is long enough to have a clean interior.
    let margin = if n > 2 * w { half } else { 0 };
    let mut peaks: Vec<(usize, f32)> = Vec::new();
    for t in margin..n.saturating_sub(margin) {
        let d = frames[t].disagreement;
        if d < cfg.contested_threshold {
            continue;
        }
        let left = t.checked_sub(1).map_or(0.0, |j| frames[j].disagreement);
        let right = frames.get(t + 1).map_or(0.0, |f| f.disagreement);
        if d >= left && d >= right && (d > left || d > right) {
            peaks.push((t, d));
        }
    }
    // Of two maxima closer than the gap the stronger is kept, a tie keeping
    // the earlier, so the strongest point is always kept and a higher
    // threshold removes only points below it.
    peaks.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let gap = cfg.contested_min_gap;
    let mut kept = std::collections::BTreeSet::new();
    for (t, _) in peaks {
        let crowded = gap > 0 && kept.range(t.saturating_sub(gap - 1)..=t.saturating_add(gap - 1)).next().is_some();
        if !crowded {
            kept.insert(t);
        }
    }
    kept.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diacritics_inside_words_contest_no_more_than_their_ascii_folding() {
        // Letters outside ASCII are letters, so a word's accents are not
        // foreign bytes to disagree over.
        let accented = "Příliš žluťoučký kůň úpěl ďábelské ódy, když večer přicházel a v údolí se rozsvěcela světla nad řekou.";
        let folded = "Prilis zlutoucky kun upel dabelske ody, kdyz vecer prichazel a v udoli se rozsvecela svetla nad rekou.";
        let (a, f) = (analyze(accented.as_bytes()).contested.len(), analyze(folded.as_bytes()).contested.len());
        assert!(a <= f + 1, "{a} contested in the accented line against {f} in its folding");
    }

    #[test]
    fn any_contested_in_range_probe() {
        // a field with contested points at 10, 50, 90.
        let f = ObservationField { len: 100, frames: Vec::new(), contested: vec![10, 50, 90] };
        assert!(f.any_contested_in(0, 20), "10 is in [0,20)");
        assert!(f.any_contested_in(40, 60), "50 is in [40,60)");
        assert!(!f.any_contested_in(20, 50), "[20,50) excludes 10 and the exclusive 50");
        assert!(!f.any_contested_in(91, 100), "[91,100) is past 90");
        assert!(!f.any_contested_in(30, 30), "an empty range never matches");
        assert!(f.any_contested_in(90, 91), "90 is in [90,91) (inclusive lo)");
    }

    #[test]
    fn transition_is_contested() {
        // Code then a high-entropy blob: at the boundary the causal (past=code)
        // and anti-causal (future=blob) vantages disagree - a contested point.
        let mut input = b"let x = 5; let y = 6; let z = 7; ".to_vec();
        input.extend_from_slice(b"f8KZ3pQ9wX7mB2nL5vR1tY6uA4cE0dG8hJ3kP9sW7xZ2");
        let f = analyze(&input);
        assert!(
            !f.contested.is_empty(),
            "the code -> blob transition should be contested"
        );
        // the contested point is near the boundary, not at the very start.
        assert!(f.contested.iter().any(|&c| c > 20));
    }

    #[test]
    fn homogeneous_stream_has_low_disagreement() {
        // Uniform prose: in the interior (complete windows) past and future
        // agree, so nothing is contested - the contrast with a transition. The
        // edges legitimately disagree (a causal observer has no past at byte 0).
        let f = analyze(
            b"the quick brown fox jumps over the lazy dog again and again now and forever more",
        );
        assert!(f.contested.is_empty(), "homogeneous text has no contested point");
        let n = f.frames.len();
        let interior = if n > 32 { &f.frames[16..n - 16] } else { &f.frames[..] };
        let maxd = interior.iter().map(|fr| fr.disagreement).fold(0.0f32, f32::max);
        assert!(maxd < 0.4, "homogeneous interior should barely disagree, got {maxd}");
    }

    #[test]
    fn causal_lags_the_centered_reading_at_a_change() {
        // At a sharp change the causal reading (past only) differs from the
        // centered one - the observer-dependence the bleed exploited.
        let mut input = vec![b'a'; 40];
        input.extend(std::iter::repeat_n(b'9', 40));
        let f = analyze(&input);
        let at = 40; // the boundary
        assert!(
            (f.causal_at(at) - f.frames[at].centered).abs() > 0.0,
            "causal and centered should differ at a change"
        );
    }

    /// Bytes of text and bytes that are not text: words, digits, punctuation,
    /// letters and marks outside ASCII, and bytes no character is made of,
    /// `len` of them.
    fn mixed(len: usize, seed: u64) -> Vec<u8> {
        let units: [&[u8]; 10] = [b"word ", b"12345", b"{ x: y };\n", "caf\u{e9} ".as_bytes(), "\u{20ac}\u{301}".as_bytes(), "\u{65e5}\u{672c}".as_bytes(), b"\xff\xfe", b"\x80", b"\t\t", b"ZZZZZZZZ"];
        let mut state = seed;
        let mut out = Vec::with_capacity(len + 16);
        while out.len() < len {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            out.extend_from_slice(units[(state >> 59) as usize % units.len()]);
        }
        out.truncate(len);
        out
    }

    fn same_frames(a: &[ObservationFrame], b: &[ObservationFrame]) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|(x, y)| {
                x.causal.to_bits() == y.causal.to_bits()
                    && x.anticausal.to_bits() == y.anticausal.to_bits()
                    && x.centered.to_bits() == y.centered.to_bits()
                    && x.disagreement.to_bits() == y.disagreement.to_bits()
            })
    }

    /// A run of positions read from any starting position reads the frames the
    /// walk from the stream's start reads there, bit for bit: at the start,
    /// inside the first windows, at each window's edge, and at the end.
    #[test]
    fn a_run_read_from_any_position_reads_what_the_whole_walk_reads() {
        let bytes = mixed(5_000, 3);
        let symbols = crate::spectral::class_symbols(&bytes, class);
        let w = ObservationConfig::default().window;
        let whole = read_vantages(symbols.len(), N_CLASSES, w, |j| symbols[j]);
        let n = symbols.len();
        for from in [0, 1, 2, w / 2 - 1, w / 2, w / 2 + 1, w - 1, w, w + 1, w + 2, 777, n - w - 1, n - w, n - 2, n - 1] {
            for len in [1, 2, w, 3 * w + 1, n - from] {
                let len = len.min(n - from);
                let (run, _) = crate::filled::filled_in_runs(len, len, |_, slots| read_vantages_over(&symbols, N_CLASSES, w, from, slots));
                assert!(same_frames(&run, &whole[from..from + len]), "from {from}, {len} positions");
            }
        }
    }

    /// A stream of symbols read across the cores reads the frames one walk
    /// reads: of one symbol, of a few, of more than a leaf has positions, and
    /// with symbols outside the alphabet.
    #[test]
    fn symbols_read_across_the_cores_are_the_ones_one_walk_reads() {
        let bytes = mixed(SYMBOLS_ACROSS_FROM + 5_001, 11);
        for (alphabet, stray) in [(1u32, false), (5, false), (40, true), (9_000, false)] {
            let symbols: Vec<u32> =
                bytes.iter().enumerate().map(|(i, &b)| if stray && i % 97 == 0 { alphabet + 3 } else { u32::from(b) * 31 % alphabet }).collect();
            for window in [1, 9, 300] {
                let cfg = ObservationConfig { window, ..ObservationConfig::default() };
                let field = analyze_symbols(&symbols, alphabet as usize, &cfg);
                let walk = read_vantages(symbols.len(), alphabet as usize, window, |j| symbols[j]);
                assert!(same_frames(&field.frames, &walk), "{alphabet} symbols in windows of {window}");
            }
        }
    }

    /// The field read in runs across the cores is the field read in one walk,
    /// frames and contested points, at lengths around a run's size and across
    /// many runs.
    #[test]
    fn the_field_read_across_the_cores_is_the_field_read_in_one_walk() {
        let leaf = LEAVES.frames;
        for len in [0, 1, 31, 32, 33, 65, leaf - 1, leaf, leaf + 1, 5 * leaf + 333] {
            let bytes = mixed(len, len as u64 + 7);
            let serial = analyze(&bytes);
            for leaves in [LEAVES, Leaves { symbols: 100, frames: 37, peaks: 41 }] {
                let across = analyze_in_leaves(&bytes, &ObservationConfig::default(), leaves);
                assert_eq!(across.len, serial.len, "{len}");
                assert!(same_frames(&across.frames, &serial.frames), "{len} in {leaves:?}: frames");
                assert_eq!(across.contested, serial.contested, "{len} in {leaves:?}: contested points");
            }
        }
        // Settings a command's flags give.
        let bytes = mixed(20_000, 91);
        let base = ObservationConfig::default();
        for cfg in [
            ObservationConfig { window: 1, ..base },
            ObservationConfig { window: 0, ..base },
            ObservationConfig { window: 9, ..base },
            ObservationConfig { window: 300, ..base },
            ObservationConfig { contested_threshold: 0.0, ..base },
            ObservationConfig { contested_threshold: 0.6, ..base },
            ObservationConfig { contested_min_gap: 0, ..base },
            ObservationConfig { contested_min_gap: 1, ..base },
            ObservationConfig { contested_min_gap: 90, ..base },
        ] {
            let walk = analyze_with(&bytes, &cfg);
            let across = analyze_in_leaves(&bytes, &cfg, Leaves { symbols: 100, frames: 37, peaks: 41 });
            assert!(same_frames(&across.frames, &walk.frames), "frames under {cfg:?}");
            assert_eq!(across.contested, walk.contested, "contested points under {cfg:?}");
        }
    }

    /// The symbols read in runs are the whole input's, where a run's natural
    /// end is inside a character, inside a long run of continuation bytes,
    /// inside a broken character and at the input's end.
    #[test]
    fn the_symbols_read_in_runs_are_the_symbols_of_the_whole_input() {
        let leaf = LEAVES.symbols;
        let mut bytes = mixed(3 * leaf + 100, 21);
        // A character across the first run's natural end, a run of bare
        // continuation bytes across the second's, and a broken character
        // across the third's.
        bytes.splice(leaf - 1..leaf + 2, "\u{20ac}".bytes());
        bytes.splice(2 * leaf - 3..2 * leaf + 40, std::iter::repeat_n(0x80, 43));
        bytes.splice(3 * leaf - 1..3 * leaf + 1, [0xF0, 0x9F]);
        for len in [0, 1, 7, leaf, leaf + 1, 2 * leaf + 20, bytes.len()] {
            let input = &bytes[..len];
            let whole = crate::spectral::class_symbols(input, class);
            assert_eq!(symbols_across_cores(input, leaf), whole, "{len}");
            assert_eq!(symbols_across_cores(input, 5), whole, "{len} in runs of 5");
        }
        let continuations = vec![0x80u8; 2 * leaf + 5];
        assert_eq!(symbols_across_cores(&continuations, leaf), crate::spectral::class_symbols(&continuations, class));
    }

    /// The contested points thinned cluster by cluster are the points the
    /// thinning of the whole input keeps, over peaks dense and sparse, ties
    /// among them, and every gap from none to wide.
    #[test]
    fn the_contested_points_thinned_by_cluster_are_the_points_the_whole_thinning_keeps() {
        let mut state = 5u64;
        let frames: Vec<ObservationFrame> = (0..3 * LEAVES.peaks + 77)
            .map(|t| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                // A few levels, so equal maxima and plateaus are common.
                let level = ((state >> 60) as f32) / 15.0;
                let disagreement = if t % 97 < 40 { level } else { level * 0.1 };
                ObservationFrame { causal: 0.0, anticausal: 0.0, centered: 0.0, disagreement }
            })
            .collect();
        for gap in [0, 1, 2, 3, 8, 50, 400] {
            for threshold in [0.0, 0.2, 0.7] {
                let cfg = ObservationConfig { contested_min_gap: gap, contested_threshold: threshold, ..ObservationConfig::default() };
                let whole = contested_bytes(&frames, &cfg);
                for leaf in [LEAVES.peaks, 1_000, 7] {
                    assert_eq!(contested_across_cores(&frames, &cfg, leaf), whole, "gap {gap}, threshold {threshold}, runs of {leaf}");
                }
                assert!(gap > 0 || threshold > 0.5 || whole.len() > 1000, "the frames have peaks to thin");
            }
        }
    }

    #[test]
    fn empty_is_safe() {
        let f = analyze(b"");
        assert_eq!(f.len, 0);
        assert!(f.frames.is_empty());
        assert!(f.contested.is_empty());
        assert_eq!(f.causal_at(0), 0.0);
        assert!(!f.is_contested(0));
    }
}

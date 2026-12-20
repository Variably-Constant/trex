//! The stress axis - TREX's structural-load substrate.
//!
//! Material science reads a body by the internal forces it carries under load:
//! stress (force concentration), strain (deformation), fracture (sudden
//! release). A token stream carries an analogous load - the unresolved context
//! at each point: how deeply nested it is, how long its open structures have
//! been held, how much total tension is outstanding. The stress axis reads it.
//!
//! Distinct from every other axis: `magnitude` reads a value's scale, `shape`
//! reads the structural form, `spectral` the temporal texture, `orbit` the
//! symmetry. Stress reads the structural load - the depth of nesting, the strain
//! of held-open spans, and the fracture points where a deep structure suddenly
//! closes. A flat stream carries zero stress; a deeply nested one carries a lot,
//! and the deepest / most-strained points are where the structure is most
//! loaded.
//!
//! Built on the lexer's bracket pairing (`TokenKind::Open` / `Close`): the open
//! stack at each token is its load. Documented in
//! `wiki/content/docs/reference/axes/stress.md`.

use crate::token::{Token, TokenKind};

/// Knobs for the stress reader.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StressConfig {
    /// A stress peak (local depth maximum) must reach at least this depth.
    pub peak_min_depth: u16,
    /// A fracture releases from a level at least this deep (the cascade start).
    pub fracture_min_depth: u16,
}

impl Default for StressConfig {
    fn default() -> Self {
        Self {
            peak_min_depth: 2,
            fracture_min_depth: 2,
        }
    }
}

/// One token's reading on the stress axis.
#[derive(Clone, Copy, Debug, Default)]
pub struct StressFrame {
    /// Nesting depth: the number of brackets enclosing this token.
    pub depth: u16,
    /// Strain: how many tokens the innermost open bracket has been held open
    /// (its stretch at this point).
    pub strain: f32,
    /// Load: the total stretch of every currently-open bracket - the
    /// outstanding structural tension.
    pub load: f32,
}

/// The structural-load side table: one frame for each token it was read from.
/// It keeps no copy of their spans, so its queries by byte offset take those
/// tokens.
#[derive(Clone, Debug, Default)]
pub struct StressField {
    /// Token count.
    pub n_tokens: usize,
    /// One frame per token.
    pub frames: Vec<StressFrame>,
    /// Stress-peak byte offsets: local depth maxima at or above
    /// `peak_min_depth` (the most loaded points).
    pub peaks: Vec<usize>,
    /// Fracture byte offsets: where the depth starts to fall from a level at
    /// least `fracture_min_depth` deep - a deep structure beginning to close.
    pub fractures: Vec<usize>,
    /// The deepest nesting reached anywhere in the stream.
    pub max_depth: u16,
}

impl StressField {
    /// The nesting depth at `byte`. `tokens` are the ones the field was read
    /// from.
    ///
    /// # Panics
    ///
    /// `tokens` are not as many as the field's frames.
    #[must_use]
    pub fn depth_at(&self, tokens: &[Token], byte: usize) -> u16 {
        crate::token::covering(self.n_tokens, tokens, byte)
            .and_then(|i| self.frames.get(i))
            .map_or(0, |f| f.depth)
    }

    /// The outstanding structural load at `byte`. `tokens` are the ones the
    /// field was read from.
    ///
    /// # Panics
    ///
    /// `tokens` are not as many as the field's frames.
    #[must_use]
    pub fn load_at(&self, tokens: &[Token], byte: usize) -> f32 {
        crate::token::covering(self.n_tokens, tokens, byte)
            .and_then(|i| self.frames.get(i))
            .map_or(0.0, |f| f.load)
    }
}

/// The nesting depth of every token, in token order.
///
/// This is the one reading the structural anchors take. It carries none of the
/// strain, load, peak and fracture readings of a [`StressField`], so a caller
/// that has a token index and wants only its depth reads a `u16` per token
/// instead of a frame per token.
#[must_use]
pub fn depths(tokens: &[Token]) -> Vec<u16> {
    let mut out: Vec<u16> = Vec::with_capacity(tokens.len());
    // The count of open brackets is the depth, so the stack of indices that
    // `analyze_with` keeps for strain and load reduces to a counter here. A
    // close resolves its own level first, and only a bracket the lexer paired
    // carries structure.
    let mut open: usize = 0;
    for t in tokens {
        if matches!(t.kind, TokenKind::Close(_)) && t.mate().is_some() && open > 0 {
            open -= 1;
        }
        out.push(open as u16);
        if matches!(t.kind, TokenKind::Open(_)) && t.mate().is_some() {
            open += 1;
        }
    }
    out
}

/// Analyze a token stream with the default configuration.
#[must_use]
pub fn analyze(tokens: &[Token], bytes: &[u8]) -> StressField {
    analyze_with(tokens, bytes, &StressConfig::default())
}

/// Tokenize `bytes` and analyze - the convenience path for byte-only consumers.
#[must_use]
pub fn analyze_bytes(bytes: &[u8]) -> StressField {
    let toks = crate::tokutil::lex_sig(bytes);
    analyze(&toks, bytes)
}

/// The full one-pass reader: depth, strain, and load from the bracket stack,
/// plus stress peaks and fracture points.
#[must_use]
pub fn analyze_with(tokens: &[Token], _bytes: &[u8], cfg: &StressConfig) -> StressField {
    let n = tokens.len();
    let mut field = StressField {
        n_tokens: n,
        frames: Vec::with_capacity(n),
        peaks: Vec::new(),
        fractures: Vec::new(),
        max_depth: 0,
    };
    if n == 0 {
        return field;
    }

    // The open-bracket stack (token indices) is the load held at each point,
    // and `stack_sum` is the sum of those indices, so the load is an identity
    // rather than a walk: `sum over open of (i - open) == depth * i -
    // stack_sum`. Every index on the stack is below `i`, so the difference is
    // non-negative and the u64 never underflows.
    let mut stack: Vec<usize> = Vec::new();
    let mut stack_sum: u64 = 0;
    let mut frames: Vec<StressFrame> = Vec::with_capacity(n);
    let mut prev_depth: u16 = 0;
    let mut was_decreasing = false;
    for (i, t) in tokens.iter().enumerate() {
        // A close bracket resolves its own level first, so it reads the outer
        // depth (and is the release point).
        // Only a bracket the lexer paired carries structure. An unpaired one is
        // a character in the text, and treating it as an open would hold every
        // later token under a level that never resolves.
        if matches!(t.kind, TokenKind::Close(_))
            && t.mate().is_some()
            && let Some(open) = stack.pop()
        {
            stack_sum -= open as u64;
        }
        let depth = stack.len() as u16;
        let strain = stack.last().map_or(0.0, |&open| (i - open) as f32);
        // Integer throughout: an f32 running sum is exact only below 2^24, and
        // a deep stream reaches loads two orders past that. The count comes
        // from the stack and not from `depth`, which is a `u16` and wraps at
        // 65536 where the stack and the load carry on.
        let load = (stack.len() as u64 * i as u64 - stack_sum) as f32;
        field.max_depth = field.max_depth.max(depth);

        // fracture: the start of a release cascade from a deep level - a depth
        // decrease whose prior depth was deep, not one already mid-cascade.
        let decreasing = depth < prev_depth;
        if decreasing && !was_decreasing && prev_depth >= cfg.fracture_min_depth {
            field.fractures.push(t.start());
        }
        was_decreasing = decreasing;
        prev_depth = depth;

        frames.push(StressFrame {
            depth,
            strain,
            load,
        });
        if matches!(t.kind, TokenKind::Open(_)) && t.mate().is_some() {
            stack.push(i);
            stack_sum += i as u64;
        }
    }

    // peaks: local depth maxima at or above the threshold.
    for i in 0..n {
        let d = frames[i].depth;
        if d < cfg.peak_min_depth {
            continue;
        }
        let left = i.checked_sub(1).map_or(0, |j| frames[j].depth);
        let right = frames.get(i + 1).map_or(0, |f| f.depth);
        if d >= left && d >= right && (d > left || d > right) {
            field.peaks.push(tokens[i].start());
        }
    }

    field.frames = frames;
    field
}

/// The stress field of `input`'s significant tokens under `cfg`, read across the
/// cores from the size at which that is faster, handed back to keep as long as
/// the caller likes. Through an [`Input`](crate::lattice::Input) under the
/// default settings it is the field the input's lattice keeps, made on the first
/// ask; under other settings it is made for this call over the kept lex. A kept
/// field the memory limit drops stops counting against the limit, and a caller
/// that still has it keeps its memory until letting it go.
#[must_use]
pub fn analyze_in(input: &(impl crate::lattice::AsInput + ?Sized), cfg: &StressConfig) -> std::sync::Arc<StressField> {
    use crate::lattice::input::sealed::{Given, Token as Asked};
    match crate::lattice::AsInput::given(input, Asked(())) {
        Given::Bytes(bytes) => std::sync::Arc::new(analyze_across_cores_with(&crate::lattice::input::significant_lex(bytes), bytes, cfg)),
        Given::Input(input) => {
            let read = input.read();
            if *cfg == StressConfig::default() {
                std::sync::Arc::clone(read.stress_field())
            } else {
                std::sync::Arc::new(analyze_across_cores_with(read.significant_tokens(), read.bytes(), cfg))
            }
        }
    }
}

/// Below this many tokens [`analyze_across_cores`] reads the field in one
/// walk, which is cheap against the three dispatches the runs take. Timed with
/// the arms taking turns in one process, the runs took 2.1 to 2.5 of the walk's
/// time up to 48,000 tokens, 0.92 at 190,000 and 0.53 to 0.64 from 800,000 up.
const ACROSS_FROM: usize = 1 << 18;

/// The tokens each run of [`analyze_across_cores`] reads.
const LEAF: usize = 1 << 13;

/// About how many nanoseconds a token takes in each of the three passes over the
/// runs, which only says how they are shared: what it does to the stack, its frame,
/// and whether it is a peak or a fracture.
const STACK_TOKEN_NS: usize = 3;
const FRAME_TOKEN_NS: usize = 10;
const MARK_TOKEN_NS: usize = 5;

/// Whether `t` opens a level: an open bracket the lexer paired.
fn opens(t: &Token) -> bool {
    matches!(t.kind, TokenKind::Open(_)) && t.mate().is_some()
}

/// Whether `t` closes a level: a close bracket the lexer paired.
fn closes(t: &Token) -> bool {
    matches!(t.kind, TokenKind::Close(_)) && t.mate().is_some()
}

/// What a run of tokens does to the stack of open brackets it is read on:
/// how many brackets it closes that it did not open, each closing the
/// innermost one open before it, and the brackets it opens and leaves open,
/// by token index.
#[derive(Clone, Default)]
struct StackEffect {
    closes: usize,
    opens: Vec<usize>,
}

/// The stack of open brackets a run is read on, as much of it as the run
/// reads: how many brackets are open, the sum of their token indices, and the
/// innermost of them, outermost first, as many as the run closes and one more.
#[derive(Clone, Default)]
struct StackBelow {
    len: usize,
    sum: u64,
    innermost: Vec<usize>,
}

/// [`analyze`] read in runs across the cores: the same field, bit for bit.
#[must_use]
pub fn analyze_across_cores(tokens: &[Token], bytes: &[u8]) -> StressField {
    analyze_across_cores_with(tokens, bytes, &StressConfig::default())
}

/// [`analyze_with`] read in runs across the cores: the same field, bit for
/// bit.
///
/// A token's depth, strain and load are read from the stack of brackets open
/// at it. A run's tokens change that stack in one way whatever is under them:
/// they close some of the brackets open before the run, innermost first, and
/// leave some of their own open. Each run's change is read across the cores,
/// then one walk over the runs gives the stack each run starts on, and each
/// run reads its frames from that stack. A peak is read from a frame and its
/// two neighbors and a fracture from a frame and the two before it.
#[must_use]
pub fn analyze_across_cores_with(tokens: &[Token], bytes: &[u8], cfg: &StressConfig) -> StressField {
    if tokens.len() < ACROSS_FROM {
        return analyze_with(tokens, bytes, cfg);
    }
    analyze_in_runs(tokens, cfg, LEAF)
}

/// [`analyze_across_cores_with`] in runs of `leaf` tokens.
fn analyze_in_runs(tokens: &[Token], cfg: &StressConfig, leaf: usize) -> StressField {
    use crate::filled::{filled_in_runs_taking, made_taking};

    let n = tokens.len();
    let runs = n.div_ceil(leaf);
    let stacks = crate::trace::phase("the stress field: what each run does to the stack");
    let effects = made_taking(runs, leaf.saturating_mul(STACK_TOKEN_NS), |r| {
        let from = r * leaf;
        let mut effect = StackEffect::default();
        for (i, t) in tokens.iter().enumerate().take((from + leaf).min(n)).skip(from) {
            if closes(t) && effect.opens.pop().is_none() {
                effect.closes += 1;
            }
            if opens(t) {
                effect.opens.push(i);
            }
        }
        effect
    });
    drop(stacks);
    let walking = crate::trace::phase("the stress field: the stack under each run");
    let mut below = Vec::with_capacity(runs);
    let (mut stack, mut sum) = (Vec::<usize>::new(), 0u64);
    for effect in &effects {
        let reads = (effect.closes + 1).min(stack.len());
        below.push(StackBelow { len: stack.len(), sum, innermost: stack[stack.len() - reads..].to_vec() });
        for _ in 0..effect.closes {
            if let Some(open) = stack.pop() {
                sum -= open as u64;
            }
        }
        for &open in &effect.opens {
            stack.push(open);
            sum += open as u64;
        }
    }
    drop(effects);
    drop(walking);
    let reading = crate::trace::phase("the stress field: the frames");
    let (frames, deepest) = filled_in_runs_taking(n, leaf, FRAME_TOKEN_NS, |from, slots| frames_on(tokens, from, &below[from / leaf], slots));
    drop(reading);
    let marking = crate::trace::phase("the stress field: the peaks and fractures");
    let depth = |i: usize| frames[i].depth;
    // Each run's peaks and fractures, the runs in token order.
    let marks: Vec<(Vec<usize>, Vec<usize>)> = made_taking(runs, leaf.saturating_mul(MARK_TOKEN_NS), |r| {
        let from = r * leaf;
        let (mut peaks, mut fractures) = (Vec::new(), Vec::new());
        for (i, t) in tokens.iter().enumerate().take((from + leaf).min(n)).skip(from) {
            let d = depth(i);
            let before = i.checked_sub(1).map_or(0, depth);
            let earlier = i.checked_sub(2).map_or(0, depth);
            if d < before && !(i >= 1 && before < earlier) && before >= cfg.fracture_min_depth {
                fractures.push(t.start());
            }
            let after = if i + 1 < n { depth(i + 1) } else { 0 };
            if d >= cfg.peak_min_depth && d >= before && d >= after && (d > before || d > after) {
                peaks.push(t.start());
            }
        }
        (peaks, fractures)
    });
    drop(marking);
    StressField {
        n_tokens: n,
        max_depth: deepest.into_iter().max().unwrap_or(0),
        frames,
        peaks: marks.iter().flat_map(|(peaks, _)| peaks.iter().copied()).collect(),
        fractures: marks.iter().flat_map(|(_, fractures)| fractures.iter().copied()).collect(),
    }
}

/// The frames of tokens `from..from + out.len()` into `out`, read on the stack
/// `below` that the brackets before `from` leave open, and the greatest depth among
/// them.
fn frames_on(tokens: &[Token], from: usize, below: &StackBelow, out: &mut crate::filled::Slots<'_, StressFrame>) -> u16 {
    let mut deepest = 0u16;
    let (mut closed, mut closed_sum) = (0usize, 0u64);
    let (mut own, mut own_sum) = (Vec::<usize>::new(), 0u64);
    for (i, t) in tokens.iter().enumerate().take(from + out.len()).skip(from) {
        if closes(t) {
            if let Some(open) = own.pop() {
                own_sum -= open as u64;
            } else if closed < below.len {
                closed_sum += below.innermost[below.innermost.len() - 1 - closed] as u64;
                closed += 1;
            }
        }
        let len = below.len - closed + own.len();
        let innermost = own.last().copied().or_else(|| (below.len > closed).then(|| below.innermost[below.innermost.len() - 1 - closed]));
        let sum = below.sum - closed_sum + own_sum;
        deepest = deepest.max(len as u16);
        out.push(StressFrame {
            depth: len as u16,
            strain: innermost.map_or(0.0, |open| (i - open) as f32),
            load: (len as u64 * i as u64 - sum) as f32,
        });
        if opens(t) {
            own.push(i);
            own_sum += i as u64;
        }
    }
    deepest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(s: &str) -> StressField {
        analyze_bytes(s.as_bytes())
    }

    /// The load at each token, summed over the open-bracket stack the slow way.
    fn summed_stack(toks: &[Token]) -> Vec<u64> {
        let mut stack: Vec<usize> = Vec::new();
        let mut out = Vec::with_capacity(toks.len());
        for (i, t) in toks.iter().enumerate() {
            if matches!(t.kind, TokenKind::Close(_)) && t.mate().is_some() {
                stack.pop();
            }
            out.push(stack.iter().map(|&open| (i - open) as u64).sum());
            if matches!(t.kind, TokenKind::Open(_)) && t.mate().is_some() {
                stack.push(i);
            }
        }
        out
    }

    /// Brackets of every kind the stress axis reads: nesting that rises and
    /// falls across thousands of tokens, pairs of two kinds that cross, brackets
    /// the lexer leaves unpaired, and one level held open to the end.
    fn brackets(len: usize) -> Vec<u8> {
        let mut out = String::from("{ start ");
        let mut i = 0u64;
        while out.len() < len {
            i += 1;
            let depth = (i % 40) as usize;
            match i % 6 {
                0 => out.push_str(&format!("{}x_{i}{}\n", "(".repeat(depth), ")".repeat(depth))),
                1 => out.push_str(&"[ a ".repeat(depth)),
                2 => out.push_str(&" b ]".repeat(depth)),
                3 => out.push_str("( [ ) ] ( ] [ )\n"),
                4 => out.push_str(&format!("f(g({i}), h[{}]) ) ) ]\n", i * 3)),
                _ => out.push_str("the quiet { meadow ( held } its ) breath\n"),
            }
        }
        out.into_bytes()
    }

    /// The field read in runs is the field read in one walk, bit for bit, at
    /// runs that cut it anywhere: every frame, the peaks, the fractures and
    /// the deepest level.
    #[test]
    fn the_field_read_in_runs_is_the_field_read_in_one_walk() {
        let bytes = brackets(300_000);
        let sig = crate::tokutil::lex_sig(&bytes);
        let walk = analyze(&sig, &bytes);
        assert!(walk.max_depth >= 30 && !walk.peaks.is_empty() && !walk.fractures.is_empty(), "the text exercises the axis");
        let bits = |f: &StressField| -> Vec<(u16, u32, u32)> { f.frames.iter().map(|fr| (fr.depth, fr.strain.to_bits(), fr.load.to_bits())).collect() };
        for leaf in [1, 2, 3, 17, 640, 4096, LEAF] {
            let runs = analyze_in_runs(&sig, &StressConfig::default(), leaf);
            assert_eq!(bits(&runs), bits(&walk), "frames, runs of {leaf}");
            assert_eq!(runs.n_tokens, walk.n_tokens, "tokens, runs of {leaf}");
            assert_eq!(runs.peaks, walk.peaks, "peaks, runs of {leaf}");
            assert_eq!(runs.fractures, walk.fractures, "fractures, runs of {leaf}");
            assert_eq!(runs.max_depth, walk.max_depth, "deepest level, runs of {leaf}");
        }
        // Settings a command's flags give.
        for cfg in [StressConfig { peak_min_depth: 0, fracture_min_depth: 0 }, StressConfig { peak_min_depth: 7, fracture_min_depth: 11 }] {
            let walk = analyze_with(&sig, &bytes, &cfg);
            let runs = analyze_in_runs(&sig, &cfg, 64);
            assert_eq!(bits(&runs), bits(&walk), "frames under {cfg:?}");
            assert_eq!(runs.peaks, walk.peaks, "peaks under {cfg:?}");
            assert_eq!(runs.fractures, walk.fractures, "fractures under {cfg:?}");
        }
        // A stream cut out of a longer one: closes whose opens come before its
        // start pop nothing.
        let cut = &sig[sig.len() / 3..sig.len() / 2];
        let cut_walk = analyze(cut, &bytes);
        for leaf in [1, 5, 300] {
            let runs = analyze_in_runs(cut, &StressConfig::default(), leaf);
            assert_eq!(bits(&runs), bits(&cut_walk), "frames of the cut, runs of {leaf}");
            assert_eq!(runs.peaks, cut_walk.peaks);
            assert_eq!(runs.fractures, cut_walk.fractures);
        }
        let small = &sig[..100];
        assert_eq!(bits(&analyze_across_cores(small, &bytes)), bits(&analyze(small, &bytes)), "a short stream is read in one walk");
        assert_eq!(bits(&analyze_across_cores(&sig, &bytes)), bits(&walk));
    }

    #[test]
    fn the_load_identity_equals_the_summed_stack() {
        let src = b"a(b(c(d(e f) g) h) i) j (k (l m)) n";
        let toks = crate::tokutil::lex_sig(src);
        let f = analyze(&toks, src);
        for (i, want) in summed_stack(&toks).iter().enumerate() {
            assert_eq!(f.frames[i].load.to_bits(), (*want as f32).to_bits(), "token {i}");
        }
    }

    #[test]
    fn a_deep_stream_loads_past_what_an_f32_sum_can_represent() {
        // Six thousand nested pairs put the load an order past 2^24, where an
        // f32 running sum stops representing integers exactly. The identity is
        // integer, so the reading is the exact sum rounded once.
        let mut src = Vec::new();
        for _ in 0..6000 {
            src.extend_from_slice(b"( a ");
        }
        src.extend_from_slice(&b")".repeat(6000));
        let toks = crate::tokutil::lex_sig(&src);
        let f = analyze(&toks, &src);
        let want = summed_stack(&toks);
        let peak = want.iter().copied().max().expect("the fixture has tokens");
        assert!(peak > (1 << 24), "the fixture must reach past 2^24, got {peak}");
        for (i, w) in want.iter().enumerate() {
            assert_eq!(f.frames[i].load.to_bits(), (*w as f32).to_bits(), "token {i}");
        }
    }

    #[test]
    fn the_load_survives_a_stack_deeper_than_a_u16() {
        // `depth` is a u16 and wraps past 65535; the stack and the load do not.
        // A run of `n` openers puts `i` of them on the stack at token `i`, so
        // the load there is the sum of `i - k` over `k` below `i`, and the last
        // token's is `(n-1)n/2`. Real input reaches this: a JSONTestSuite
        // fixture opens 100000 arrays in 250 kB.
        const N: usize = 70_000;
        // Paired throughout, since an unpaired bracket carries no structure and
        // never reaches the stack.
        let mut src = b"[".repeat(N);
        src.extend_from_slice(&b"]".repeat(N));
        let toks = crate::tokutil::lex_sig(&src);
        assert_eq!(toks.len(), 2 * N, "one token per bracket");
        let f = analyze(&toks, &src);
        let want = ((N - 1) as u64 * N as u64 / 2) as f32;
        assert_eq!(
            f.frames[N - 1].load.to_bits(),
            want.to_bits(),
            "the deepest load reads {} against {want}",
            f.frames[N - 1].load
        );
        assert!(f.frames.iter().all(|fr| fr.load >= 0.0), "no frame's load may wrap negative");
    }

    #[test]
    fn an_unpaired_bracket_keeps_nothing_open() {
        // Free-text data carries brackets that never close. Pushing one holds
        // every later token at a level that never resolves, so the depth never
        // returns and the load climbs to the end of the stream.
        let f = field("alpha [BETA,GAMMA, delta epsilon zeta eta");
        assert_eq!(f.max_depth, 0, "an unpaired opener is text, not a level");
        assert!(f.frames.iter().all(|fr| fr.load == 0.0), "so it keeps nothing open");
        assert!(f.frames.iter().all(|fr| fr.depth == 0), "and nothing is under it");

        // A pair beside one still carries its contents.
        let g = field("alpha (beta gamma) delta [EPSILON, zeta");
        assert!(g.max_depth >= 1, "the pair still nests its contents");
    }

    #[test]
    fn nesting_builds_stress() {
        // Deep nesting carries load that climbs to a peak then fractures.
        let f = field("a(b(c(d(e))))");
        assert!(f.max_depth >= 4, "should reach depth 4, got {}", f.max_depth);
        assert!(!f.peaks.is_empty(), "the deepest point is a stress peak");
        assert!(!f.fractures.is_empty(), "the cascade of closes is a fracture");
    }

    #[test]
    fn flat_stream_carries_no_stress() {
        let f = field("a b c d e f g");
        assert_eq!(f.max_depth, 0);
        assert!(f.peaks.is_empty());
        assert!(f.fractures.is_empty());
        assert!(f.frames.iter().all(|fr| fr.load == 0.0));
    }

    #[test]
    fn long_open_span_has_high_strain() {
        // A bracket held open across many tokens strains more than a short one.
        let long = field("( a b c d e f g h i j )");
        let short = field("( a )");
        let long_max = long.frames.iter().map(|f| f.strain).fold(0.0f32, f32::max);
        let short_max = short.frames.iter().map(|f| f.strain).fold(0.0f32, f32::max);
        assert!(
            long_max > short_max,
            "the long-held bracket should strain more ({long_max}) than the short ({short_max})"
        );
    }

    #[test]
    fn depth_at_byte_tracks_nesting() {
        let text = b"a(b(c)d)e";
        let toks = crate::tokutil::lex_sig(text);
        let f = analyze(&toks, text);
        // Inside the inner bracket `c` is deeper than the trailing `e`.
        let c_pos = 4; // 'c'
        let e_pos = 8; // 'e'
        assert!(f.depth_at(&toks, c_pos) > f.depth_at(&toks, e_pos));
        assert_eq!(f.load_at(&toks, c_pos).to_bits(), f.frames[4].load.to_bits(), "the load of the token covering the byte");
    }

    #[test]
    fn empty_is_safe() {
        let f = field("");
        assert_eq!(f.n_tokens, 0);
        assert!(f.frames.is_empty());
        assert!(f.peaks.is_empty());
        assert_eq!(f.max_depth, 0);
        assert_eq!(f.depth_at(&[], 0), 0);
    }
}

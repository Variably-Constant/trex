//! The echo axis - TREX's recurrence substrate, the connection on the bundle.
//!
//! Every other axis is a one-point function: `magnitude` reads a value's
//! scale, `stress` its structural load, `spectral` its temporal texture,
//! `flow` its dynamics, `shape` its form, `orbit` its symmetry class, `seam`
//! its predictability boundary, `observation` its vantage-dependence - each a
//! local functional of a window around one position. Echo is the two-point
//! function: for each token, does this content occur ELSEWHERE, how often, how
//! far away, and how regularly? It is content-addressed and unbounded-range,
//! where `spectral` autocorrelates a bounded window; a log template recurring
//! every 2 KB, an identifier bound 40 times across a file, and a phrase that
//! returns 400 KB later are all echo and nothing else.
//!
//! Per token the axis reads four fields:
//!
//! - **count** - how many times this token's key occurs in the document;
//! - **back / forward lag** - the byte distance to the previous / next
//!   occurrence (no previous = **novel**, the first appearance);
//! - **period** - when a key recurs at least three times with regular
//!   spacing, the mean lag: the document-scale pitch of a repeating template;
//! - **strength** - the recurrence mass, `count - 1` (0 = unique).
//!
//! The key is the token's text quotiented by an [`OrbitGroup`], so recurrence
//! composes with the symmetry axis: under `Case`, `Foo` and `foo` are one
//! echo; under `Shape`, `1,22,3` and `4,55,6` are. Recurrence also lifts to
//! the supertoken tower ([`analyze_super`]): the same structural unit (role
//! plus silhouette) returning across a document is structural rhyme - a
//! repeated config block, a log template, a stanza.

use std::collections::HashMap;
use std::num::NonZeroU32;

use crate::orbit::{OrbitGroup, canonical};
use crate::token::{Token, TokenKind};

/// Tuning for the echo analysis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EchoConfig {
    /// The symmetry group the key is quotiented by: recurrence up to this
    /// equivalence. `Identity` (the default) is exact-text recurrence.
    pub orbit: OrbitGroup,
    /// Minimum byte length for a token to be keyed; shorter tokens get an
    /// unkeyed (zero-echo) frame.
    pub min_len: usize,
    /// Maximum coefficient of variation of a key's successive lags for the
    /// recurrence to count as periodic (the mean lag is then its period).
    pub max_period_cv: f32,
}

impl Default for EchoConfig {
    fn default() -> Self {
        EchoConfig { orbit: OrbitGroup::Identity, min_len: 1, max_period_cv: 0.3 }
    }
}

/// One token's echo reading.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EchoFrame {
    /// Byte offset where the token begins, at the width [`Token`] stores it.
    pub start: u32,
    /// Byte offset just past the token, at the same width.
    pub end: u32,
    /// Whether the token participates in the recurrence field (word / number /
    /// quoted / typed-literal kinds at or above the length floor). Unkeyed
    /// tokens (whitespace, punctuation, brackets) carry a zero frame.
    pub keyed: bool,
    /// Occurrences of this token's key in the document (1 = unique).
    pub count: u32,
    /// Byte distance back to the previous occurrence of the key, or `None`
    /// when this is the first (a novel token).
    ///
    /// Non-zero because two occurrences of one key begin at different bytes,
    /// which is the niche that keeps the `Option` free: a plain `Option<u32>`
    /// is eight bytes where this is four, over one frame a token.
    pub back_lag: Option<NonZeroU32>,
    /// Byte distance forward to the next occurrence, or `None` at the last,
    /// non-zero for the same reason as [`EchoFrame::back_lag`].
    pub fwd_lag: Option<NonZeroU32>,
    /// The key's recurrence period in bytes when its lags are regular, and zero
    /// where it has none.
    ///
    /// Zero rather than `None`, which saves the four bytes an `Option<f32>`
    /// spends on a discriminant over one frame a token. A period is only ever
    /// set from a mean lag the writer requires to be above zero, so zero was
    /// never a reading this could carry and reads as the absence it is.
    ///
    /// Zero rather than a NaN, which would be the other way to mark it and is
    /// wrong twice here: `Default` gives an unkeyed token a zero frame and
    /// `f32::default()` is zero, not NaN, so absence would have two spellings;
    /// and NaN is unequal to itself, so the derived `PartialEq` would report two
    /// frames with no period as different.
    pub period: f32,
    /// One plus the coefficient of variation of the gaps between the key's
    /// occurrences in thousandths, from their exact sums ([`KeyGaps`]) rounded
    /// once, held at most `u16::MAX`, and zero where the key has fewer than two
    /// gaps. [`EchoFrame::dispersion`] reads it.
    ///
    /// One plus, so that zero is free to mean the absence, as it does for
    /// [`EchoFrame::period`]: a coefficient of zero is a reading, the beat of
    /// a key whose gaps are all equal. Two bytes, which the frame's padding
    /// beside `keyed` holds, so the frame stays the width its table is
    /// counted at.
    pub spread: u16,
    /// This occurrence's place among the key's, counting from one; zero for
    /// an unkeyed token.
    pub nth: u32,
}

impl EchoFrame {
    /// The coefficient of variation of the gaps between the key's occurrences:
    /// near zero for a beat, near one where they come at random, above one in
    /// bursts. `None` where the key has fewer than two gaps.
    #[must_use]
    pub fn dispersion(&self) -> Option<f32> {
        (self.spread > 0).then(|| f32::from(self.spread - 1) / 1000.0)
    }

    /// What the key's gaps read as ([`Recurrence::of`]), where it has two or
    /// more.
    #[must_use]
    pub fn recurrence(&self) -> Option<Recurrence> {
        self.dispersion().map(Recurrence::of)
    }
    /// The first appearance of a keyed token: no prior occurrence.
    #[must_use]
    pub fn novel(&self) -> bool {
        self.keyed && self.back_lag.is_none()
    }

    /// A keyed token whose key occurs more than once in the document.
    #[must_use]
    pub fn echoed(&self) -> bool {
        self.keyed && self.count >= 2
    }

    /// The recurrence mass: occurrences beyond this one (0 = unique).
    #[must_use]
    pub fn strength(&self) -> f32 {
        self.count.saturating_sub(1) as f32
    }
}

/// The echo field over a token stream: one frame per token, aligned with the
/// input token slice, plus document-level summary readings.
#[derive(Clone, Debug)]
pub struct EchoField {
    /// One frame per input token (index-aligned with the lexed stream).
    pub frames: Vec<EchoFrame>,
    /// Keyed tokens in the stream.
    pub keyed: usize,
    /// Distinct keys among them.
    pub distinct: usize,
    /// Keyed tokens that are first appearances.
    pub novel: usize,
    /// Keyed tokens whose key recurs.
    pub echoed: usize,
}

impl EchoField {
    /// The fraction of keyed tokens that are first appearances - the
    /// document's novelty rate (1.0 = nothing ever repeats).
    #[must_use]
    pub fn novelty(&self) -> f32 {
        if self.keyed == 0 { 0.0 } else { self.novel as f32 / self.keyed as f32 }
    }

    /// The fraction of keyed tokens that recur - the document's echo rate.
    #[must_use]
    pub fn echo_rate(&self) -> f32 {
        if self.keyed == 0 { 0.0 } else { self.echoed as f32 / self.keyed as f32 }
    }
}

/// What a key's gaps read as, by their coefficient of variation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Recurrence {
    /// At most [`Recurrence::BEAT_AT_MOST`]: the gaps are near equal, the key
    /// keeps a beat. The period gate takes these.
    Beat,
    /// Above that and at most one: the gaps spread as far as random gaps do.
    Random,
    /// Above one: the gaps spread further than at random, the key comes in
    /// bursts.
    Bursts,
}

impl Recurrence {
    /// The largest coefficient a beat has, the period gate's default.
    pub const BEAT_AT_MOST: f32 = 0.3;

    /// The name the reading goes by on every surface: `beat`, `random` or
    /// `bursts`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Recurrence::Beat => "beat",
            Recurrence::Random => "random",
            Recurrence::Bursts => "bursts",
        }
    }

    /// What a coefficient of variation `cv` reads as.
    #[must_use]
    pub fn of(cv: f32) -> Recurrence {
        if cv <= Self::BEAT_AT_MOST {
            Recurrence::Beat
        } else if cv <= 1.0 {
            Recurrence::Random
        } else {
            Recurrence::Bursts
        }
    }
}

/// The gaps between one key's occurrences, as a monoid in stream order: the
/// first and last occurrence's byte, how many there are, and the sums of the
/// gaps between successive ones and of their squares, held exactly. Two runs
/// of one key, the second after the first, join with the gap across the join
/// counted, so the reading of a key's occurrences split anywhere and joined is
/// the reading of them whole.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyGaps {
    /// The byte the first occurrence begins at.
    pub first: u32,
    /// The byte the last occurrence begins at.
    pub last: u32,
    /// Occurrences.
    pub n: u32,
    /// The sum of the gaps between successive occurrences, in bytes.
    pub gaps: u64,
    /// The sum of the gaps' squares.
    pub squares: u128,
}

impl KeyGaps {
    /// The reading of no occurrence, the unit of [`KeyGaps::join`] on both
    /// sides.
    #[must_use]
    pub fn none() -> KeyGaps {
        KeyGaps::default()
    }

    /// The reading of one occurrence that begins at byte `at`.
    #[must_use]
    pub fn at(at: u32) -> KeyGaps {
        KeyGaps { first: at, last: at, n: 1, gaps: 0, squares: 0 }
    }

    /// These occurrences followed by `later`'s, all of whose begin after these
    /// do, with the gap from this run's last to `later`'s first counted.
    #[must_use]
    pub fn join(&self, later: &KeyGaps) -> KeyGaps {
        if self.n == 0 {
            return *later;
        }
        if later.n == 0 {
            return *self;
        }
        let across = u64::from(later.first - self.last);
        KeyGaps {
            first: self.first,
            last: later.last,
            n: self.n + later.n,
            gaps: self.gaps + across + later.gaps,
            squares: self.squares + u128::from(across) * u128::from(across) + later.squares,
        }
    }

    /// The mean gap in bytes, where there is a gap.
    #[must_use]
    pub fn mean(&self) -> Option<f64> {
        let lags = self.n.checked_sub(1).filter(|&lags| lags > 0)?;
        Some(self.gaps as f64 / f64::from(lags))
    }

    /// The gaps' coefficient of variation, their standard deviation over their
    /// mean, from the exact sums rounded once: `sqrt(lags * squares - gaps^2)
    /// / gaps`. `None` with fewer than two gaps, with a zero mean, or where the
    /// product passes 128 bits, which no input under 4 GiB reaches.
    #[must_use]
    pub fn cv(&self) -> Option<f64> {
        let lags = u128::from(self.n.checked_sub(1).filter(|&lags| lags >= 2)?);
        if self.gaps == 0 {
            return None;
        }
        let sum = u128::from(self.gaps);
        let spread = lags.checked_mul(self.squares)?.checked_sub(sum * sum)?;
        Some((spread as f64).sqrt() / sum as f64)
    }
}

/// Whether a token kind participates in the recurrence field. Structure
/// (whitespace, punctuation, brackets) and unclassified spans recur by
/// grammar, not by content, so they are not keyed.
pub(crate) fn keyed_kind(kind: TokenKind) -> bool {
    !matches!(
        kind,
        TokenKind::Whitespace
            | TokenKind::Punct
            | TokenKind::Open(_)
            | TokenKind::Close(_)
            | TokenKind::Other
    )
}

/// The group number standing for a token that belongs to no group, so the
/// layout skips it. A stream long enough to reach it could not be indexed by
/// the `u32` that layout uses either.
const UNKEYED: u32 = u32::MAX;

/// Number the keyed tokens' keys in first-occurrence order, answering each
/// token's group and how many tokens each group holds. Marks the keyed
/// tokens on their frames on the way.
///
/// The key type is the caller's, so a rung whose representative is the token's
/// own bytes hands back a borrow of the input and one whose representative is
/// rewritten text hands back the text it made. The map holds a group number
/// rather than that group's occurrences, so a value is four bytes here instead
/// of a `Vec` whose buffer is a second allocation per distinct key - and text
/// where nearly every token is unique, identifiers carrying a serial number
/// being the usual shape of real source, reaches one distinct key per token.
fn group_tokens<K: Eq + std::hash::Hash>(
    tokens: &[Token],
    cfg: &EchoConfig,
    frames: &mut [EchoFrame],
    mut key_of: impl FnMut(usize) -> K,
) -> (Vec<u32>, Vec<u32>) {
    let n = tokens.len();
    let keyed = |t: &Token| keyed_kind(t.kind) && t.len() >= cfg.min_len;

    // Which keys can possibly occur twice, read before any of them is put in a
    // map. A key that occurs once wants a group holding only itself, and a map
    // large enough to hold one per distinct key misses cache on every probe -
    // which on text where nearly every token is unique is nearly every token.
    //
    // The counters saturate at two, and the reading is one-sided: a key
    // occurring twice increments the same counter twice and cannot read one, so
    // a counter reading one PROVES its key unique. Two different keys sharing a
    // counter both read two and both go on to the map, which costs work and
    // answers the same.
    // The hash a token's key carries, kept so the pass below need not build a
    // key it will not use. Under a rung that rewrites the text a key is a fresh
    // String, and a key proved unique is never looked up, so building it twice
    // would cost the rung the very work the skip saves.
    let counting = crate::trace::phase("echo: keying, counting the keys");
    let mut hashes: Vec<u32> = vec![0; n];
    // How many tokens this pass builds a key for. The grouping pass below
    // builds one only for the tokens its skip does not answer, so the two
    // counts divide the key's own cost out of the difference between them.
    let mut keyed_count = 0u64;
    let seen = Repeats::over(n, |table| {
        for (i, t) in tokens.iter().enumerate() {
            if keyed(t) {
                keyed_count += 1;
                let h = Repeats::index_of(&key_of(i));
                hashes[i] = h;
                table.saw(h);
            }
        }
    });
    crate::trace::counted("echo: tokens keyed", keyed_count);
    drop(counting);

    let _grouping = crate::trace::phase("echo: keying, grouping what repeats");
    // The crate's own hash with an avalanche over what it finishes with. Plain
    // fxhash measured 19% worse than SipHash here, on keys differing only in a
    // trailing serial number: hashbrown reads a bucket from one end of the hash
    // and a control byte from the other, and fxhash distributes one end and not
    // the other. The repeat table above already carries its index through the
    // same five steps for the same reason.
    let mut ids: HashMap<K, u32, crate::fxhash::FxFinalBuild> = HashMap::default();
    let mut group_of: Vec<u32> = vec![UNKEYED; n];
    let mut counts: Vec<u32> = Vec::new();
    // How far down this loop a token gets, carried locally and handed over
    // once. The loop walks every token whether or not its key can echo, so
    // what the map costs and what the walk costs are different questions and
    // the phase around them answers neither on its own.
    //
    // `inserted` divides the probes again: an entry that is written is a
    // different cost from one that is found, and a probe count alone reads them
    // as the same operation.
    let (mut walked, mut probed, mut inserted) = (0u64, 0u64, 0u64);
    for (i, t) in tokens.iter().enumerate() {
        walked += 1;
        if !keyed(t) {
            continue;
        }
        frames[i].keyed = true;
        if seen.once(hashes[i]) {
            // Its own group, and nothing to look up: the map never learns of a
            // key that cannot echo.
            group_of[i] = u32::try_from(counts.len()).expect("a group index within the stored width");
            counts.push(1);
            continue;
        }
        probed += 1;
        let fresh = u32::try_from(counts.len()).expect("a group index within the stored width");
        let g = *ids.entry(key_of(i)).or_insert(fresh);
        if g == fresh {
            inserted += 1;
            counts.push(0);
        }
        counts[g as usize] += 1;
        group_of[i] = g;
    }
    crate::trace::counted("echo: tokens the grouping loop walks", walked);
    crate::trace::counted("echo: tokens that reach the map", probed);
    // What the probe does, and over which key. Writing an entry and finding one
    // are different costs, and a probe count alone reads them as one operation.
    // The key's type is the other half: this is generic over `K`, and a rung
    // that rewrites the text hands it an owned key where an identity rung hands
    // it a borrow, so the row is named by the type each instantiation carries.
    crate::trace::counted("echo: map probes that write an entry", inserted);
    crate::trace::counted("echo: map probes that find one", probed - inserted);
    crate::trace::counted(std::any::type_name::<K>(), probed);
    (group_of, counts)
}

/// Saturating two-bit counters over the hashes of the keys, answering whether a
/// key was seen once or more than once.
///
/// Sized from the token count rather than to a figure of its own, and two bits
/// wide because "once, or more than once" is the whole question.
pub(crate) struct Repeats {
    /// Four counters a byte.
    slots: Vec<u8>,
    /// One less than the counter count, which is a power of two.
    mask: u64,
}

impl Repeats {
    /// Count every key `fill` names, over a table sized for `tokens` of them.
    pub(crate) fn over(tokens: usize, fill: impl FnOnce(&mut Self)) -> Self {
        let counters = tokens.saturating_mul(2).next_power_of_two().max(64);
        let mut table = Repeats {
            slots: vec![0u8; counters / 4],
            mask: (counters - 1) as u64,
        };
        fill(&mut table);
        table
    }

    /// The number this table counts a key under, which a caller keeps rather
    /// than rebuilding the key to ask twice.
    ///
    /// Carried through [`crate::fxhash::avalanche`], because the crate's hash is
    /// built for a map that takes its bucket from the high bits and leaves the
    /// low ones poorly mixed - and a counter is chosen by the low ones. It is
    /// kept to four bytes: a counter is chosen by twenty-two bits on the largest
    /// input this crate's token indices admit, so the other half of a word is
    /// memory traffic spent and never read.
    ///
    /// The named function is the one place those five steps live, so this table
    /// and the key map in `group_tokens` mix alike rather than by two copies
    /// that can drift apart.
    pub(crate) fn index_of<K: std::hash::Hash>(key: &K) -> u32 {
        use std::hash::BuildHasher;
        let mixed = crate::fxhash::avalanche(crate::fxhash::FxBuild::process().hash_one(key));
        (mixed & 0xffff_ffff) as u32
    }

    /// Where an index's counter is: the byte holding it, and its shift in it.
    fn at(&self, index: u32) -> (usize, u32) {
        let at = (u64::from(index) & self.mask) as usize;
        (at / 4, ((at % 4) * 2) as u32)
    }

    /// Record one appearance of a key counted under `index`, saturating at two.
    pub(crate) fn saw(&mut self, index: u32) {
        let (byte, shift) = self.at(index);
        let held = (self.slots[byte] >> shift) & 0b11;
        if held < 2 {
            self.slots[byte] += 1 << shift;
        }
    }

    /// Whether a key counted under `index` was seen exactly once, which is
    /// proof that it occurs once.
    pub(crate) fn once(&self, index: u32) -> bool {
        let (byte, shift) = self.at(index);
        (self.slots[byte] >> shift) & 0b11 == 1
    }
}

/// Analyze the echo field with the default configuration.
#[must_use]
pub fn analyze(tokens: &[Token], bytes: &[u8]) -> EchoField {
    analyze_with(tokens, bytes, &EchoConfig::default())
}

/// Lex `bytes` and analyze its echo field with the default configuration.
#[must_use]
pub fn analyze_bytes(bytes: &[u8]) -> EchoField {
    analyze(&crate::lexer::lex(bytes), bytes)
}

/// The echo field of `input`'s lex under `cfg`, handed back to keep as long as
/// the caller likes. Through an [`Input`](crate::lattice::Input) under the
/// default settings it is the field the input's lattice keeps, made on the
/// first ask over the lex the lattice keeps; under other settings it is made
/// for this call over that lex. Over bytes it is made for this call over a lex
/// of them. A kept field the memory limit drops stops counting against the
/// limit, and a caller still holding it keeps its memory until letting go.
#[must_use]
pub fn analyze_in(input: &(impl crate::lattice::AsInput + ?Sized), cfg: &EchoConfig) -> std::sync::Arc<EchoField> {
    use crate::lattice::input::sealed::{Given, Token as Asked};
    match crate::lattice::AsInput::given(input, Asked(())) {
        Given::Bytes(bytes) => std::sync::Arc::new(analyze_across_cores_with(&crate::lattice::whole_lex(bytes), bytes, cfg)),
        Given::Input(input) => {
            let read = input.read();
            if *cfg == EchoConfig::default() {
                std::sync::Arc::clone(read.echo_field())
            } else {
                std::sync::Arc::new(analyze_across_cores_with(read.tokens(), read.bytes(), cfg))
            }
        }
    }
}

/// Analyze the echo field: key each participating token by its orbit-canonical
/// text, collect per-key occurrence lists, and read count / lags / period back
/// onto every token's frame.
#[must_use]
pub fn analyze_with(tokens: &[Token], bytes: &[u8], cfg: &EchoConfig) -> EchoField {
    // The parts this divides into, named so a share of the field is read rather
    // than reasoned about. It is the largest of the axis fields the set engine
    // builds, so which part carries the time decides where work on it goes.
    let framing = crate::trace::phase("echo: a frame a token");
    let mut frames: Vec<EchoFrame> =
        tokens
            .iter()
            .map(|t| EchoFrame { start: t.start, end: t.end, ..Default::default() })
            .collect();
    drop(framing);
    // The group each token's key belongs to, and how many tokens each group
    // holds. The identity rung's representative is the token's own literal
    // bytes, so its key is borrowed from the input: a rung that genuinely
    // rewrites the text owns its key, and only that rung allocates one.
    let keying = crate::trace::phase("echo: keying the tokens");
    // An event token's bytes carry its tick and its time, which differ at
    // every recurrence, so an event keys by what it says instead: a note by
    // its pitch and duration, or under the shape rung by its interval from
    // the note before it ([`crate::events::echo_keys`]).
    let event_keys = crate::events::echo_keys(tokens, bytes, cfg.orbit);
    let (group_of, counts) = match (cfg.orbit, event_keys) {
        (g, Some(keys)) => group_tokens(tokens, cfg, &mut frames, |i| match &keys[i] {
            Some(key) => key.clone(),
            None if g == OrbitGroup::Identity => bytes[tokens[i].span()].to_vec(),
            None => canonical(&bytes[tokens[i].span()], g).into_bytes(),
        }),
        (OrbitGroup::Identity, None) => {
            group_tokens(tokens, cfg, &mut frames, |i| &bytes[tokens[i].span()])
        }
        (g, None) => group_tokens(tokens, cfg, &mut frames, |i| {
            canonical(&bytes[tokens[i].span()], g).into_bytes()
        }),
    };

    drop(keying);
    read_back(tokens, frames, &group_of, &counts, cfg)
}

/// The field over `tokens` once each is in its group: every group's
/// occurrences laid out in stream order, and each frame read back from its
/// group's run.
fn read_back(tokens: &[Token], mut frames: Vec<EchoFrame>, group_of: &[u32], counts: &[u32], cfg: &EchoConfig) -> EchoField {
    // Every group's occurrences, contiguous and in stream order: the counts
    // prefix-summed give each group its run, and one pass over the tokens
    // scatters each index into the run its group owns. Walking the tokens in
    // order is what leaves each run ascending.
    let laying = crate::trace::phase("echo: laying out the occurrences");
    let distinct = counts.len();
    let mut starts: Vec<u32> = Vec::with_capacity(distinct + 1);
    let mut acc = 0u32;
    for &c in counts {
        starts.push(acc);
        acc += c;
    }
    starts.push(acc);
    let mut cursor: Vec<u32> = starts[..distinct].to_vec();
    let mut flat: Vec<u32> = vec![0; acc as usize];
    for (i, &g) in group_of.iter().enumerate() {
        if g == UNKEYED {
            continue;
        }
        let slot = &mut cursor[g as usize];
        flat[*slot as usize] = i as u32;
        *slot += 1;
    }

    drop(laying);

    let _reading = crate::trace::phase("echo: reading the runs back onto the frames");
    let mut keyed = 0usize;
    let mut novel = 0usize;
    let mut echoed = 0usize;
    for g in 0..distinct {
        let list = &flat[starts[g] as usize..starts[g + 1] as usize];
        let count = list.len() as u32;
        // The gaps between the key's occurrences, summed exactly, for the
        // period test and the key's dispersion.
        let gaps = list.iter().fold(KeyGaps::none(), |run, &slot| run.join(&KeyGaps::at(tokens[slot as usize].start)));
        let (period, spread) = period_and_spread(&gaps, cfg);
        for (j, &slot) in list.iter().enumerate() {
            let i = slot as usize;
            let f = &mut frames[i];
            f.count = count;
            f.back_lag = (j > 0).then(|| {
                let lag = tokens[i].start - tokens[list[j - 1] as usize].start;
                NonZeroU32::new(lag).expect("two occurrences of a key begin at different bytes")
            });
            f.fwd_lag = (j + 1 < list.len()).then(|| {
                let lag = tokens[list[j + 1] as usize].start - tokens[i].start;
                NonZeroU32::new(lag).expect("two occurrences of a key begin at different bytes")
            });
            f.period = period;
            f.spread = spread;
            f.nth = j as u32 + 1;
            keyed += 1;
            if j == 0 {
                novel += 1;
            }
            if count >= 2 {
                echoed += 1;
            }
        }
    }
    EchoField { frames, keyed, distinct, novel, echoed }
}

/// The period of a key whose gaps are `gaps`, zero where it has none, and its
/// [`EchoFrame::spread`].
fn period_and_spread(gaps: &KeyGaps, cfg: &EchoConfig) -> (f32, u16) {
    let cv = gaps.cv();
    let period = match (gaps.mean(), cv) {
        (Some(mean), Some(cv)) if mean > 0.0 && cv <= f64::from(cfg.max_period_cv) => mean as f32,
        (Some(_), _) | (None, _) => 0.0,
    };
    let spread = cv.map_or(0, |cv| (1.0 + (cv * 1000.0).round()).min(f64::from(u16::MAX)) as u16);
    (period, spread)
}

/// [`analyze_with`] with every token keyed by `keys[i]` in place of its
/// bytes: the recurrence field of a reading whose tokens recur by something
/// other than their text, as a pixel recurs by its neighborhood's content
/// address.
#[must_use]
pub fn analyze_keyed(tokens: &[Token], keys: &[u64], cfg: &EchoConfig) -> EchoField {
    let mut frames: Vec<EchoFrame> =
        tokens.iter().map(|t| EchoFrame { start: t.start, end: t.end, ..Default::default() }).collect();
    let (group_of, counts) = group_tokens(tokens, cfg, &mut frames, |i| keys.get(i).copied().unwrap_or(0));
    read_back(tokens, frames, &group_of, &counts, cfg)
}

/// From this many tokens the field is read across the cores: fewer are read in
/// less time than a process takes to start the pool.
const ACROSS_FROM: usize = 1 << 17;

/// The tokens of one run of the reading across the cores.
const LEAF: usize = 1 << 14;

/// About how many nanoseconds a pass takes a token, which only says how the work
/// is shared: one that looks its key up, and one that copies what a partition
/// read of it.
const KEY_NS: usize = 60;
const FRAME_NS: usize = 10;

/// [`analyze`] read across the cores: the same field, bit for bit.
#[must_use]
pub fn analyze_across_cores(tokens: &[Token], bytes: &[u8]) -> EchoField {
    analyze_across_cores_with(tokens, bytes, &EchoConfig::default())
}

/// [`analyze_with`] read across the cores: the same field, bit for bit.
///
/// The keyed tokens are split into partitions by their keys' hashes, so every
/// occurrence of a key is in one partition, and each partition's tokens are in
/// stream order. The tokens are keyed and split in runs across the cores, the
/// partitions are grouped and read across them, and each run takes its frames'
/// readings from the partitions.
#[must_use]
pub fn analyze_across_cores_with(tokens: &[Token], bytes: &[u8], cfg: &EchoConfig) -> EchoField {
    if tokens.len() < ACROSS_FROM {
        return analyze_with(tokens, bytes, cfg);
    }
    analyze_in_partitions(tokens, bytes, cfg, LEAF, partitions_for(tokens.len()))
}

/// [`analyze_keyed`] read across the cores: the same field, bit for bit.
#[must_use]
pub fn analyze_keyed_across_cores(tokens: &[Token], keys: &[u64], cfg: &EchoConfig) -> EchoField {
    if tokens.len() < ACROSS_FROM {
        return analyze_keyed(tokens, keys, cfg);
    }
    in_partitions(tokens, cfg, LEAF, partitions_for(tokens.len()), |i| keys.get(i).copied().unwrap_or(0))
}

/// How many partitions `n` tokens are read in: about a partition a run.
pub(crate) fn partitions_for(n: usize) -> usize {
    (n / LEAF).next_power_of_two().clamp(16, 1024)
}

/// [`analyze_across_cores_with`] in runs of `leaf` tokens and in `partitions`
/// partitions, a power of two.
pub(crate) fn analyze_in_partitions(tokens: &[Token], bytes: &[u8], cfg: &EchoConfig, leaf: usize, partitions: usize) -> EchoField {
    let event_keys = crate::events::echo_keys(tokens, bytes, cfg.orbit);
    match (cfg.orbit, event_keys) {
        (g, Some(keys)) => in_partitions(tokens, cfg, leaf, partitions, |i| match &keys[i] {
            Some(key) => key.clone(),
            None if g == OrbitGroup::Identity => bytes[tokens[i].span()].to_vec(),
            None => canonical(&bytes[tokens[i].span()], g).into_bytes(),
        }),
        (OrbitGroup::Identity, None) => in_partitions(tokens, cfg, leaf, partitions, |i| &bytes[tokens[i].span()]),
        (g, None) => in_partitions(tokens, cfg, leaf, partitions, |i| canonical(&bytes[tokens[i].span()], g).into_bytes()),
    }
}

/// The keyed tokens of one run, split by partition.
pub(crate) struct RunKeys {
    /// Each keyed token's index and its key's hash, those of one partition
    /// together and in stream order.
    at: Vec<(u32, u32)>,
    /// Where each partition's tokens start in `at`, and last the end of them
    /// all.
    from: Vec<u32>,
}

impl RunKeys {
    /// `keyed`, the keyed tokens of a run in stream order with their keys'
    /// hashes, laid out a partition after another, `partitions` of them, a
    /// power of two. A partition is a hash's high bits, as a counter of
    /// [`Repeats`] is its low ones.
    pub(crate) fn split(keyed: &[(u32, u32)], partitions: usize) -> RunKeys {
        assert!(partitions.is_power_of_two(), "a partition is named by a hash's high bits");
        let shift = 32 - partitions.trailing_zeros();
        let partition_of = |hash: u32| (u64::from(hash) >> shift) as usize;
        let mut from = vec![0u32; partitions + 1];
        for &(_, hash) in keyed {
            from[partition_of(hash) + 1] += 1;
        }
        let mut before = 0;
        for start in &mut from {
            before += *start;
            *start = before;
        }
        let mut next = from[..partitions].to_vec();
        let mut at = vec![(0, 0); keyed.len()];
        for &(i, hash) in keyed {
            let slot = &mut next[partition_of(hash)];
            at[*slot as usize] = (i, hash);
            *slot += 1;
        }
        RunKeys { at, from }
    }

    /// The tokens of partition `p`, in stream order.
    pub(crate) fn of(&self, p: usize) -> &[(u32, u32)] {
        &self.at[self.from[p] as usize..self.from[p + 1] as usize]
    }
}

/// What a partition reads for one of its tokens, which the token's frame takes.
#[derive(Clone, Copy)]
struct Body {
    count: u32,
    back_lag: Option<NonZeroU32>,
    fwd_lag: Option<NonZeroU32>,
    period: f32,
    nth: u32,
    spread: u16,
}

/// One partition's reading.
struct Partition {
    /// What it reads for each of its tokens, in stream order.
    bodies: Vec<Body>,
    /// Where each run's tokens start in `bodies`.
    from: Vec<u32>,
    /// Its distinct keys.
    distinct: usize,
    /// Its tokens whose key recurs.
    echoed: usize,
}

/// The field over `tokens` keyed by `key_of`, read in runs of `leaf` tokens and
/// in `partitions` partitions, a power of two.
fn in_partitions<K: Eq + std::hash::Hash>(
    tokens: &[Token],
    cfg: &EchoConfig,
    leaf: usize,
    partitions: usize,
    key_of: impl Fn(usize) -> K + Sync,
) -> EchoField {
    use crate::filled::{filled_in_runs_taking, plan_taking};
    use flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf;

    // Each run keys its tokens, makes their frames, and lays its keyed tokens
    // out a partition after another.
    let keying = crate::trace::phase("echo: keying the tokens");
    let (mut frames, runs) = filled_in_runs_taking(tokens.len(), leaf, KEY_NS, |first, slots| {
        let of_run = &tokens[first..first + slots.len()];
        let mut found: Vec<(u32, u32)> = Vec::with_capacity(of_run.len());
        for (k, t) in of_run.iter().enumerate() {
            let keyed = keyed_kind(t.kind) && t.len() >= cfg.min_len;
            if keyed {
                let i = first + k;
                found.push((u32::try_from(i).expect("a token index within the stored width"), Repeats::index_of(&key_of(i))));
            }
            slots.push(EchoFrame { start: t.start, end: t.end, keyed, ..Default::default() });
        }
        RunKeys::split(&found, partitions)
    });
    drop(keying);

    let grouping = crate::trace::phase("echo: reading the partitions");
    let mut read: Vec<Option<Partition>> = (0..partitions).map(|_| None).collect();
    let plan = plan_taking(partitions, tokens.len() / partitions * KEY_NS);
    for_each_chunk_indexed_min_leaf(&plan, &mut read, 1, |first, out| {
        for (k, slot) in out.iter_mut().enumerate() {
            *slot = Some(read_partition(tokens, cfg, first + k, &runs, &key_of));
        }
    });
    let read: Vec<Partition> = read.into_iter().map(|partition| partition.expect("every partition is read")).collect();
    drop(grouping);

    let _reading = crate::trace::phase("echo: reading the partitions back onto the frames");
    let mut of_runs: Vec<&mut [EchoFrame]> = frames.chunks_mut(leaf).collect();
    let plan = plan_taking(of_runs.len(), leaf.saturating_mul(FRAME_NS));
    for_each_chunk_indexed_min_leaf(&plan, &mut of_runs, 1, |first, out| {
        for (k, frames) in out.iter_mut().enumerate() {
            let r = first + k;
            for (p, partition) in read.iter().enumerate() {
                let members = runs[r].of(p);
                let bodies = &partition.bodies[partition.from[r] as usize..][..members.len()];
                for (&(i, _hash), body) in members.iter().zip(bodies) {
                    let f = &mut frames[i as usize - r * leaf];
                    f.count = body.count;
                    f.back_lag = body.back_lag;
                    f.fwd_lag = body.fwd_lag;
                    f.period = body.period;
                    f.spread = body.spread;
                    f.nth = body.nth;
                }
            }
        }
    });
    let sum = |of: fn(&Partition) -> usize| read.iter().map(of).sum::<usize>();
    let distinct = sum(|partition| partition.distinct);
    EchoField { frames, keyed: sum(|partition| partition.bodies.len()), distinct, novel: distinct, echoed: sum(|partition| partition.echoed) }
}

/// The reading of partition `p` of `runs`: its tokens grouped by key, and each
/// group's count, gaps, period and spread read onto its tokens.
fn read_partition<K: Eq + std::hash::Hash>(
    tokens: &[Token],
    cfg: &EchoConfig,
    p: usize,
    runs: &[RunKeys],
    key_of: &(impl Fn(usize) -> K + Sync),
) -> Partition {
    /// A key that may occur more than once.
    struct Group {
        /// Its occurrences so far.
        gaps: KeyGaps,
        /// The last occurrence's index among the partition's tokens.
        last: u32,
    }
    let mut from = Vec::with_capacity(runs.len());
    let mut members = 0u32;
    for run in runs {
        from.push(members);
        members += run.of(p).len() as u32;
    }
    // A key counted once is in no other token, so its token is read with no map
    // lookup, as the serial reading's is.
    let seen = Repeats::over(members as usize, |table| {
        for run in runs {
            for &(_, hash) in run.of(p) {
                table.saw(hash);
            }
        }
    });
    let mut ids: HashMap<K, u32, crate::fxhash::FxFinalBuild> = HashMap::default();
    let mut groups: Vec<Group> = Vec::new();
    let mut bodies: Vec<Body> = Vec::with_capacity(members as usize);
    let mut group_of: Vec<u32> = Vec::with_capacity(members as usize);
    let mut once = 0usize;
    for run in runs {
        for &(i, hash) in run.of(p) {
            let index = bodies.len() as u32;
            let mut body = Body { count: 1, back_lag: None, fwd_lag: None, period: 0.0, nth: 1, spread: 0 };
            if seen.once(hash) {
                once += 1;
                group_of.push(UNKEYED);
                bodies.push(body);
                continue;
            }
            let start = tokens[i as usize].start;
            let fresh = u32::try_from(groups.len()).expect("a group index within the stored width");
            let g = *ids.entry(key_of(i as usize)).or_insert(fresh);
            if g == fresh {
                groups.push(Group { gaps: KeyGaps::none(), last: index });
            }
            let group = &mut groups[g as usize];
            if group.gaps.n > 0 {
                let lag = NonZeroU32::new(start - group.gaps.last).expect("two occurrences of a key begin at different bytes");
                bodies[group.last as usize].fwd_lag = Some(lag);
                body.back_lag = Some(lag);
            }
            group.gaps = group.gaps.join(&KeyGaps::at(start));
            group.last = index;
            body.nth = group.gaps.n;
            group_of.push(g);
            bodies.push(body);
        }
    }
    let of_group: Vec<(u32, f32, u16)> = groups
        .iter()
        .map(|group| {
            let (period, spread) = period_and_spread(&group.gaps, cfg);
            (group.gaps.n, period, spread)
        })
        .collect();
    for (body, &g) in bodies.iter_mut().zip(&group_of) {
        if g != UNKEYED {
            (body.count, body.period, body.spread) = of_group[g as usize];
        }
    }
    let echoed = groups.iter().filter(|group| group.gaps.n >= 2).map(|group| group.gaps.n as usize).sum();
    Partition { bodies, from, distinct: groups.len() + once, echoed }
}

/// From this many tokens [`novel_and_echoed`] counts the keys across the cores.
const COUNTED_ACROSS_FROM: usize = 1 << 16;

/// How many of `tokens` are novel and how many are echoed, as the field of
/// [`analyze`] counts them ([`EchoField::novel`] and [`EchoField::echoed`]), with
/// no frame made. A long stream is counted across the cores, in the partitions its
/// field is read in.
#[must_use]
pub(crate) fn novel_and_echoed(tokens: &[Token], bytes: &[u8]) -> (usize, usize) {
    // An event's key is no bytes of its own.
    if tokens.len() < COUNTED_ACROSS_FROM || tokens.iter().any(|t| matches!(t.kind, TokenKind::Event(_))) {
        let field = analyze_across_cores(tokens, bytes);
        return (field.novel, field.echoed);
    }
    counted_in_partitions(tokens, bytes, LEAF, partitions_for(tokens.len()))
}

/// [`novel_and_echoed`] of a stream with no event in it, in runs of `leaf` tokens
/// and in `partitions` partitions, a power of two.
fn counted_in_partitions(tokens: &[Token], bytes: &[u8], leaf: usize, partitions: usize) -> (usize, usize) {
    use crate::filled::plan_taking;
    use flynnel::sched::par_iter::collect_indexed;

    let min_len = EchoConfig::default().min_len;
    let keying = crate::trace::phase("echo: keying the tokens to count them");
    let runs = tokens.len().div_ceil(leaf);
    let runs: Vec<RunKeys> = collect_indexed(&plan_taking(runs, leaf.saturating_mul(KEY_NS)), runs, 1, |r| {
        let first = r * leaf;
        let of_run = &tokens[first..(first + leaf).min(tokens.len())];
        let mut keyed: Vec<(u32, u32)> = Vec::with_capacity(of_run.len());
        for (k, t) in of_run.iter().enumerate() {
            if keyed_kind(t.kind) && t.len() >= min_len {
                let i = u32::try_from(first + k).expect("a token index within the stored width");
                keyed.push((i, Repeats::index_of(&&bytes[t.span()])));
            }
        }
        RunKeys::split(&keyed, partitions)
    });
    drop(keying);
    let _counting = crate::trace::phase("echo: counting the partitions' keys");
    let counts: Vec<(usize, usize)> = collect_indexed(&plan_taking(partitions, tokens.len() / partitions * KEY_NS), partitions, 1, |p| {
        let members = runs.iter().map(|run| run.of(p).len()).sum();
        let seen = Repeats::over(members, |table| {
            for &(_, hash) in runs.iter().flat_map(|run| run.of(p)) {
                table.saw(hash);
            }
        });
        let mut once = 0usize;
        let mut counts: HashMap<&[u8], usize, crate::fxhash::FxFinalBuild> = HashMap::default();
        for &(i, hash) in runs.iter().flat_map(|run| run.of(p)) {
            if seen.once(hash) {
                once += 1;
            } else {
                *counts.entry(&bytes[tokens[i as usize].span()]).or_insert(0) += 1;
            }
        }
        (once + counts.len(), counts.values().filter(|&&count| count >= 2).sum())
    });
    counts.into_iter().fold((0, 0), |(novel, echoed), (n, e)| (novel + n, echoed + e))
}

/// One recurring structural unit in the supertoken tower: echo lifted to the
/// layer above tokens. The key is the unit's role plus the shape-class
/// silhouette of its span, so two units that differ only in their identifiers
/// and values are the same structure - structural rhyme.
#[derive(Clone, Debug)]
pub struct SuperEcho {
    /// The unit's role label plus silhouette (the structural key).
    pub key: String,
    /// How many units in the document share it.
    pub count: u32,
    /// The recurrence period in bytes, when the spacing is regular.
    pub period: Option<f32>,
    /// Byte offset of the first occurrence.
    pub first: usize,
}

/// The letter one silhouette code spells in a structural-rhyme key.
///
/// The kind half of [`crate::shape::shape_class`] read back: its high sixteen
/// bits are a [`TokenKind`] code, and for punctuation its low sixteen bits are
/// the glyph's code point. A word is `W`, a number `N`, a quoted run `Q`,
/// punctuation and a bracket the glyph itself, and every other kind `T`; a
/// glyph whose low sixteen bits name no character is spelled U+FFFD, the
/// replacement character.
///
/// The key is read by a person - `kv:W:W` is a key beside a value, twice, the
/// middle colon being the punctuation's own glyph - so it spells the kinds
/// rather than printing the codes it compares on.
fn silhouette_letter(code: u32) -> char {
    let kind = code >> 16;
    if kind == TokenKind::Word.code() {
        return 'W';
    }
    if kind == TokenKind::Number.code() {
        return 'N';
    }
    if kind == TokenKind::Quoted.code() {
        return 'Q';
    }
    if kind == TokenKind::Punct.code() {
        return match char::from_u32(code & 0xFFFF) {
            Some(glyph) => glyph,
            None => char::REPLACEMENT_CHARACTER,
        };
    }
    // A bracket carries no glyph in its code, so it is spelled from the pair
    // the code names rather than read out of the low bits.
    match TokenKind::bracket_of_code(kind) {
        Some((true, crate::token::BracketKind::Paren)) => '(',
        Some((true, crate::token::BracketKind::Square)) => '[',
        Some((true, crate::token::BracketKind::Brace)) => '{',
        Some((false, crate::token::BracketKind::Paren)) => ')',
        Some((false, crate::token::BracketKind::Square)) => ']',
        Some((false, crate::token::BracketKind::Brace)) => '}',
        None => 'T',
    }
}

/// Recurring supertoken structures, most frequent first. Only structures that
/// actually recur are reported (a unique unit is not rhyme).
///
/// The structural key is the unit's role plus its token-kind silhouette (words
/// as `W`, numbers as `N`, quoted as `Q`, typed literals as `T`, punctuation
/// and brackets as themselves) - coarse enough that `alpha: one` and
/// `bravo: two` are the same structure, which byte-level shape classes are
/// not.
#[must_use]
pub fn analyze_super(bytes: &[u8]) -> Vec<SuperEcho> {
    analyze_super_with(bytes, &EchoConfig::default())
}

/// [`analyze_super`] with a period read under `cfg.max_period_cv`.
#[must_use]
pub fn analyze_super_with(bytes: &[u8], cfg: &EchoConfig) -> Vec<SuperEcho> {
    analyze_super_tokens(&crate::lexer::lex(bytes), bytes, cfg)
}

/// [`analyze_super_with`] over every token of `bytes` already lexed, as a
/// lex under declarations reads them.
#[must_use]
pub fn analyze_super_tokens(toks: &[Token], bytes: &[u8], cfg: &EchoConfig) -> Vec<SuperEcho> {
    let units = crate::supertoken::supertokens_from(toks, bytes);
    // The unit's silhouette comes from the shape axis, which is what computes
    // silhouettes. Folding it through the profile monoid also means the key
    // tracks that axis rather than a second, private idea of token shape.
    let ctx = crate::profile::AxisCtx::new(bytes);
    let mut occ: HashMap<String, Vec<usize>> = HashMap::new();
    // The units are in stream order and so are the tokens, so one cursor walks
    // both instead of rescanning the token stream per unit.
    let mut cursor = 0usize;
    for u in &units {
        while cursor < toks.len() && toks[cursor].start() < u.start {
            cursor += 1;
        }
        let lo = cursor;
        let mut hi = cursor;
        while hi < toks.len() && toks[hi].end() <= u.end {
            hi += 1;
        }
        let shape: crate::profile::ShapeProfile = crate::profile::fold_tokens(
            lo,
            toks[lo..hi].iter().filter(|t| t.is_significant()).copied().collect::<Vec<_>>().as_slice(),
            &ctx,
        );
        let mut key = String::from(u.role.label());
        key.push(':');
        for &code in &shape.silhouette {
            key.push(silhouette_letter(code));
        }
        occ.entry(key).or_default().push(u.start);
    }
    let mut out: Vec<SuperEcho> = occ
        .into_iter()
        .filter(|(_, starts)| starts.len() >= 2)
        .map(|(key, starts)| {
            let lags: Vec<f32> = starts.windows(2).map(|w| (w[1] - w[0]) as f32).collect();
            let period = (lags.len() >= 2)
                .then(|| {
                    let mean = lags.iter().sum::<f32>() / lags.len() as f32;
                    let var = lags.iter().map(|l| (l - mean) * (l - mean)).sum::<f32>()
                        / lags.len() as f32;
                    (mean > 0.0 && var.sqrt() / mean <= cfg.max_period_cv).then_some(mean)
                })
                .flatten();
            SuperEcho { key, count: starts.len() as u32, period, first: starts[0] }
        })
        .collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then(a.first.cmp(&b.first)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One frame a token of the input, so this width multiplies by the token
    /// count: 2,650,000 of them on the comparison corpus. Pinned the way the
    /// lexer pins a token's and the engine pins a match's, because a field
    /// added here is written that many times and the phase that writes the table
    /// runs at memory bandwidth.
    #[test]
    fn a_frame_is_the_width_the_table_is_counted_at() {
        assert_eq!(size_of::<EchoFrame>(), 32, "a frame is {} bytes", size_of::<EchoFrame>());
    }

    /// Checks that `across` is `serial`, every frame and every total.
    fn same(across: &EchoField, serial: &EchoField, what: &str) {
        assert_eq!(across.frames.len(), serial.frames.len(), "{what}");
        for (i, (a, s)) in across.frames.iter().zip(&serial.frames).enumerate() {
            assert_eq!(a, s, "{what}: frame {i}");
        }
        let totals = |f: &EchoField| (f.keyed, f.distinct, f.novel, f.echoed);
        assert_eq!(totals(across), totals(serial), "{what}");
    }

    /// The field read across the cores is the serial one at any run length and
    /// any count of partitions, under each group tried and whatever the tokens
    /// are: none, one, only spaces or brackets, each its own key, lines of one
    /// form, and prose whose words recur in several cases.
    #[test]
    fn the_field_across_the_cores_is_the_serial_field() {
        let unique: String = (0..2000).map(|k| format!("name_{k} = value_{}\n", k * 7)).collect();
        let lines: String = (0..1500).map(|k| format!("2015-10-18 18:01:{:02},{:03} INFO task_{} took {} ms\n", k % 60, k % 1000, k % 17, k * 3)).collect();
        let prose = "The whale sailed on, and the Whale sang; THE sea said nothing. ".repeat(60);
        for text in ["", "x", "  \n\t ", "( ) [ ] , ;", "ab ab", unique.as_str(), lines.as_str(), prose.as_str()] {
            let (bytes, toks) = (text.as_bytes(), crate::lexer::lex(text.as_bytes()));
            for name in ["identity", "case", "shape", "numeric"] {
                let orbit = OrbitGroup::parse(name).expect("a group");
                for min_len in [1, 4] {
                    let cfg = EchoConfig { orbit, min_len, ..Default::default() };
                    let serial = analyze_with(&toks, bytes, &cfg);
                    for leaf in [1, 7, 500, LEAF] {
                        for partitions in [1, 2, 16, 256] {
                            if toks.len() > 100 && leaf == 1 {
                                continue;
                            }
                            let across = analyze_in_partitions(&toks, bytes, &cfg, leaf, partitions);
                            same(&across, &serial, &format!("{:?} in runs of {leaf} and {partitions} partitions under {name} from {min_len} bytes", &text[..text.len().min(20)]));
                        }
                    }
                }
            }
        }
        // Above the size the reading goes across the cores from.
        let large = lines.repeat(12);
        let toks = crate::lexer::lex(large.as_bytes());
        assert!(toks.len() > ACROSS_FROM, "{} tokens", toks.len());
        same(&analyze_across_cores(&toks, large.as_bytes()), &analyze(&toks, large.as_bytes()), "repeated lines");
    }

    /// A field keyed by the caller's numbers reads the same across the cores,
    /// a token past the last key among them.
    #[test]
    fn a_keyed_field_across_the_cores_is_the_serial_field() {
        let text = "a b c d e f g h ".repeat(9000);
        let toks = crate::lexer::lex(text.as_bytes());
        assert!(toks.len() > ACROSS_FROM, "{} tokens", toks.len());
        for distinct in [1, 5, 1000, u64::MAX] {
            let keys: Vec<u64> = (0..toks.len() as u64 - 3).map(|i| i.wrapping_mul(0x9E37_79B9_7F4A_7C15) % distinct).collect();
            let cfg = EchoConfig::default();
            same(&analyze_keyed_across_cores(&toks, &keys, &cfg), &analyze_keyed(&toks, &keys, &cfg), &format!("{distinct} keys"));
        }
    }

    /// The novel and the echoed tokens counted in partitions are the ones the field
    /// counts, at any run length and any count of partitions: over no token, short
    /// streams and one of many runs, whose words recur and whose numbers do not.
    #[test]
    fn the_keys_counted_in_partitions_are_the_fields() {
        let text: String = (0..120_000u32).map(|i| format!("w{} {} ", i % 50_021, i.wrapping_mul(2_654_435_761))).collect();
        for end in [0, 1, 900, 40_000, text.len()] {
            let bytes = &text.as_bytes()[..end];
            let tokens = crate::lexer::lex(bytes);
            let field = analyze(&tokens, bytes);
            let counts = (field.novel, field.echoed);
            assert_eq!(novel_and_echoed(&tokens, bytes), counts, "{end} bytes, {} tokens", tokens.len());
            for leaf in [7, 500, LEAF] {
                for partitions in [1, 16, 256] {
                    if tokens.len() > 20_000 && leaf == 7 {
                        continue;
                    }
                    assert_eq!(counted_in_partitions(&tokens, bytes, leaf, partitions), counts, "{end} bytes in runs of {leaf} and {partitions} partitions");
                }
            }
        }
        assert!(crate::lexer::lex(text.as_bytes()).len() > COUNTED_ACROSS_FROM, "the whole text is counted across the cores");
    }

    /// A key's gaps read the same however its occurrences are split and
    /// joined: at every point of every run, and with the identity on either
    /// side.
    #[test]
    fn a_keys_gaps_split_at_every_point_join_to_the_whole() {
        let runs: [&[u32]; 4] = [&[7], &[0, 10, 20, 30, 40], &[3, 4, 100, 101, 102, 5000, 5001], &[1, 2, 3, 900, 901, 902, 903, 4_000_000_000]];
        for run in runs {
            let fold = |at: &[u32]| at.iter().fold(KeyGaps::none(), |acc, &byte| acc.join(&KeyGaps::at(byte)));
            let whole = fold(run);
            for split in 0..=run.len() {
                let (left, right) = run.split_at(split);
                assert_eq!(fold(left).join(&fold(right)), whole, "{run:?} split at {split}");
            }
            assert_eq!(KeyGaps::none().join(&whole), whole, "{run:?}: the identity on the left");
            assert_eq!(whole.join(&KeyGaps::none()), whole, "{run:?}: the identity on the right");
            let gaps: Vec<u64> = run.windows(2).map(|pair| u64::from(pair[1] - pair[0])).collect();
            assert_eq!(whole.gaps, gaps.iter().sum::<u64>(), "{run:?}: the gaps' sum");
            assert_eq!(whole.squares, gaps.iter().map(|&gap| u128::from(gap) * u128::from(gap)).sum::<u128>(), "{run:?}: the squares' sum");
        }
    }

    /// Equal gaps are a beat, gaps that run long and short in bursts read past
    /// one, and fewer than two gaps give no reading.
    #[test]
    fn a_keys_gaps_read_as_a_beat_at_random_or_in_bursts() {
        let fold = |at: &[u32]| at.iter().fold(KeyGaps::none(), |acc, &byte| acc.join(&KeyGaps::at(byte)));
        let beat = fold(&[0, 10, 20, 30, 40]);
        assert_eq!(beat.cv(), Some(0.0));
        assert_eq!(beat.mean(), Some(10.0));
        assert_eq!(Recurrence::of(0.0), Recurrence::Beat);
        let bursts = fold(&[0, 1, 2, 3, 1000, 1001, 1002, 1003, 2000]);
        let cv = bursts.cv().expect("eight gaps");
        assert!(cv > 1.0, "bursts read past one: {cv}");
        assert_eq!(Recurrence::of(cv as f32), Recurrence::Bursts);
        assert_eq!(Recurrence::of(0.8), Recurrence::Random);
        assert_eq!(fold(&[5, 9]).cv(), None, "one gap");
        assert_eq!(fold(&[5]).mean(), None, "no gap");
    }

    /// A frame carries its key's dispersion, and the period gate reads the
    /// same exact sums.
    #[test]
    fn a_frame_reads_its_keys_dispersion() {
        let bytes = b"ab x ab x ab x ab x ab";
        let field = analyze_bytes(bytes);
        let toks = crate::lexer::lex(bytes);
        let ab: Vec<EchoFrame> = (0..toks.len()).filter(|&i| &bytes[toks[i].span()] == b"ab").map(|i| field.frames[i]).collect();
        assert_eq!(ab.len(), 5);
        for frame in &ab {
            assert_eq!(frame.dispersion(), Some(0.0), "{frame:?}");
            assert_eq!(frame.recurrence(), Some(Recurrence::Beat), "{frame:?}");
            assert_eq!(frame.period, 5.0, "{frame:?}");
        }
        let unkeyed = field.frames.iter().find(|frame| !frame.keyed).expect("the spaces are unkeyed");
        assert_eq!(unkeyed.dispersion(), None);
    }

    #[test]
    fn novel_then_echoed() {
        // First "whale" is novel; the second echoes it with the right lag.
        let bytes = b"the whale swam and the whale sang";
        let field = analyze_bytes(bytes);
        let toks = crate::lexer::lex(bytes);
        let whales: Vec<usize> = (0..toks.len())
            .filter(|&i| &bytes[toks[i].span()] == b"whale")
            .collect();
        assert_eq!(whales.len(), 2);
        let (a, b) = (field.frames[whales[0]], field.frames[whales[1]]);
        assert!(a.novel() && a.echoed(), "first whale is novel and echoed: {a:?}");
        assert!(!b.novel() && b.echoed(), "second whale echoes: {b:?}");
        assert_eq!(a.count, 2);
        assert_eq!(b.back_lag, NonZeroU32::new(toks[whales[1]].start - toks[whales[0]].start));
        assert_eq!(a.fwd_lag, b.back_lag);
    }

    #[test]
    fn unique_token_is_novel_never_echoed() {
        let field = analyze_bytes(b"one two three");
        for f in field.frames.iter().filter(|f| f.keyed) {
            assert!(f.novel() && !f.echoed(), "{f:?}");
            assert_eq!(f.strength(), 0.0);
        }
        assert_eq!(field.novelty(), 1.0);
        assert_eq!(field.echo_rate(), 0.0);
    }

    #[test]
    fn orbit_quotient_folds_case() {
        // Exact keying sees two distinct keys; the case quotient sees one echo.
        let bytes = b"Whale and whale";
        let exact = analyze_bytes(bytes);
        assert_eq!(exact.echoed, 0);
        let folded = analyze_with(
            &crate::lexer::lex(bytes),
            bytes,
            &EchoConfig { orbit: OrbitGroup::Case(crate::orbit::CaseFold::Simple), ..Default::default() },
        );
        assert_eq!(folded.echoed, 2, "Whale/whale are one key under Case");
    }

    #[test]
    fn regular_recurrence_has_a_period() {
        // "tick" every 20 bytes: a periodic echo; the filler words are not.
        let line = "tick aa bb cc dd ee ".repeat(6);
        let field = analyze_bytes(line.as_bytes());
        let toks = crate::lexer::lex(line.as_bytes());
        let tick = (0..toks.len())
            .find(|&i| &line.as_bytes()[toks[i].span()] == b"tick")
            .expect("tick present");
        let p = field.frames[tick].period;
        assert!(p > 0.0, "tick recurs regularly, so it carries a period");
        assert!((p - 20.0).abs() < 1.0, "period ~20 bytes, got {p}");
    }

    #[test]
    fn punctuation_is_not_keyed() {
        let field = analyze_bytes(b"a , b , c , d");
        let toks = crate::lexer::lex(b"a , b , c , d");
        for (i, t) in toks.iter().enumerate() {
            if t.kind == TokenKind::Punct {
                assert!(!field.frames[i].keyed);
                assert!(!field.frames[i].echoed());
            }
        }
    }

    #[test]
    fn super_echo_finds_structural_rhyme() {
        // Three key: value lines with different words: one recurring structure.
        // The key is asserted whole rather than by its prefix, because the
        // silhouette is the half that carries the structure and a prefix test
        // passes whatever the silhouette is spelled as.
        let bytes = b"alpha: one\nbravo: two\ndelta: six\n";
        let rhymes = analyze_super(bytes);
        assert!(
            rhymes.iter().any(|r| r.count == 3 && r.key == "kv:W:W"),
            "three kv units rhyme structurally as kv:W:W: {rhymes:?}"
        );
    }

    /// Every branch of the spelling, since the key is what a reader reads.
    #[test]
    fn a_silhouette_spells_its_kinds() {
        let letter = |kind: TokenKind, text: &[u8]| {
            silhouette_letter(crate::shape::shape_class(kind, text))
        };
        assert_eq!(letter(TokenKind::Word, b"alpha"), 'W');
        assert_eq!(letter(TokenKind::Number, b"42"), 'N');
        assert_eq!(letter(TokenKind::Quoted, b"\"bob\""), 'Q');
        // Punctuation keeps its own glyph, which is what puts the colon in
        // the middle of `kv:W:W` rather than a separator doing it.
        assert_eq!(letter(TokenKind::Punct, b":"), ':');
        assert_eq!(letter(TokenKind::Punct, b","), ',');
        // Outside ASCII too: the glyph is the character, not its first byte.
        assert_eq!(letter(TokenKind::Punct, "、".as_bytes()), '、');
        assert_eq!(letter(TokenKind::Punct, "│".as_bytes()), '│');
        // A bracket carries no glyph in its code and is spelled from the pair.
        assert_eq!(letter(TokenKind::Open(crate::token::BracketKind::Brace), b"{"), '{');
        assert_eq!(letter(TokenKind::Close(crate::token::BracketKind::Square), b"]"), ']');
        // Everything else is one letter, so two typed kinds share it.
        assert_eq!(letter(TokenKind::Ip, b"10.0.0.1"), 'T');
        assert_eq!(letter(TokenKind::Email, b"bob@x.com"), 'T');
    }

    #[test]
    fn empty_is_safe() {
        let field = analyze_bytes(b"");
        assert!(field.frames.is_empty());
        assert_eq!(field.novelty(), 0.0);
        assert!(analyze_super(b"").is_empty());
    }

    /// A key seen more than once never reads as seen once.
    ///
    /// The whole of the unique skip rests on this one direction: a key that
    /// reads as seen once is given its own group and never reaches the map, so
    /// a key that echoed and read as unique would be reported novel. The other
    /// direction is allowed to be wrong - two keys sharing a counter both read
    /// twice and both go to the map, which answers the same and only costs the
    /// lookup.
    #[test]
    fn a_key_seen_twice_never_reads_as_seen_once() {
        // Serial-numbered identifiers, the shape that fills this table in real
        // source and the shape whose hashes are closest together.
        let keys: Vec<String> = (0..20_000).map(|i| format!("value_{i}")).collect();
        let table = Repeats::over(keys.len(), |t| {
            for k in &keys {
                t.saw(Repeats::index_of(k));
                t.saw(Repeats::index_of(k));
            }
        });
        for k in &keys {
            assert!(
                !table.once(Repeats::index_of(k)),
                "{k} was seen twice and must not read as once"
            );
        }
    }

    /// Counted once reads as once, counted twice does not, and counted not at
    /// all does not either.
    ///
    /// Read over hashes chosen here rather than over keys, so it says what the
    /// counters do and nothing about how well any hash spreads. How much of a
    /// real text reaches the skip is a property of that text and is measured
    /// rather than asserted: on the engine-surface corpus it took the keying of
    /// the echo field from 89.2 ms to 63.8.
    #[test]
    fn a_counter_tells_once_from_more_than_once() {
        let table = Repeats::over(64, |t| {
            t.saw(11);
            t.saw(11);
            t.saw(22);
        });
        assert!(!table.once(11), "counted twice");
        assert!(table.once(22), "counted once");
        assert!(!table.once(33), "never counted");
    }

    /// A counter saturates rather than carrying into the counter beside it.
    ///
    /// Nine appearances must read the same as two, and a neighbor must be
    /// untouched - a carry out of one counter would put a key that echoed into
    /// a slot reading one, which is the reading that skips the map.
    #[test]
    fn a_counter_saturates_and_leaves_its_neighbors_alone() {
        let table = Repeats::over(64, |t| {
            for _ in 0..9 {
                t.saw(7);
            }
            t.saw(8);
        });
        assert!(!table.once(7), "nine appearances read as more than once");
        assert!(table.once(8), "its neighbor is untouched");
    }
}

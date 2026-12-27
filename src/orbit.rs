//! Orbit-based tokenization: the symmetry axis, orthogonal to frequency (BPE)
//! and predictability (seam).
//!
//! BPE asks *where to merge* (co-occurrence frequency); seam asks *where to
//! cut* (predictability). This module asks a third, orthogonal question:
//! *what is the same?* A token is the canonical representative of its **orbit**
//! under a symmetry group `G`, and tokenization is the quotient map
//! `bytes -> bytes / G`. Two spans that differ only by a symmetry of `G` are
//! one token.
//!
//! The principle is already in `crate::canon` (a checkable zero is an
//! invariant under a group; the zero is the canonical orbit representative):
//! the notation orbit (`theta` / `\theta` / the glyph), the commutative orbit
//! (`a+b` / `b+a`), and the register-renaming orbit (code blocks up to
//! register permutation). This module lifts that into a tokenization axis with
//! a ladder of groups.
//!
//! The ladder: identity, case, notation (reusing `crate::canon`), within-class
//! **shape** (a word's consonant/vowel/digit pattern, the orbit under
//! substituting one symbol for another of the same class), and the deepest rung
//! **E8** - a span's 8-channel profile snapped onto the self-dual E8 root lattice
//! and quotiented by the reflection group `W(E8)` (`crate::e8`).
//!
//! E8 is the only rung whose equivalence is not a string rewrite: it folds spans
//! whose channel profiles are related by a lattice symmetry, so spans with the
//! same distributional structure collapse regardless of which channel carried it.
//!
//! Three uses, all from one `canonical` function:
//! - **collapse** (identity): symmetry-equivalent spans become one token;
//! - **boundary** (orbit-change): cut where the symmetry class shifts;
//! - **match** (equivariance): a query matches every span in its orbit.

use std::collections::{BTreeMap, BTreeSet};

use crate::filled::{filled_by_lengths, filled_taking};
use crate::token::Token;

mod reading;

pub use reading::{OrbitClasses, OrbitReading};

/// The tokens of one run of a reading across the cores, and the bytes of one.
const TOKENS_A_RUN: usize = 1 << 14;
const BYTES_A_RUN: usize = 1 << 16;

/// About how many nanoseconds an orbit token takes to make, which only says how the
/// work is shared.
const TOKEN_NS: usize = 150;

/// An orbit-collapse table: each orbit representative mapped to the distinct
/// raw forms that fold onto it.
pub type CollapseTable = BTreeMap<String, Vec<String>>;

/// How far the case rung folds. A group's name gives it after a slash: `case`
/// is [`CaseFold::Simple`], and `case/ascii`, `case/full` and `case/lower`
/// are the others.
///
/// The first three are maps of characters and nest: every two texts ASCII
/// folding reads as one, simple folding does, and every two simple folding
/// reads as one, full folding does. Lowercase is none of them, since what a
/// letter lowercases to can turn on where it is in its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaseFold {
    /// ASCII letters alone: `A` to `Z` fold to `a` to `z`, and every other
    /// character is itself.
    Ascii,
    /// Unicode simple case folding, one character to one: `S`, `s` and the
    /// long s are one letter, and so are a capital sigma, a small one and a
    /// final one.
    Simple,
    /// Unicode full case folding, one character to one, two or three: the
    /// sharp s folds to `ss`, so `STRASSE` and its spelling with a sharp s
    /// are one.
    Full,
    /// The text lowercased whole, as [`str::to_lowercase`] gives it: a
    /// capital sigma at a word's end lowercases to a final sigma, so two
    /// capital sigmas are not two small ones.
    Lower,
}

impl CaseFold {
    /// The fold a group's name gives after `case/`: `ascii`, `full` or
    /// `lower`. Simple folding is `case` with nothing after it.
    #[must_use]
    pub(crate) fn parse(width: &str) -> Option<CaseFold> {
        match width {
            "ascii" => Some(CaseFold::Ascii),
            "full" => Some(CaseFold::Full),
            "lower" => Some(CaseFold::Lower),
            _no_fold_of_that_name => None,
        }
    }

    /// `text` under this fold.
    #[inline]
    #[must_use]
    pub(crate) fn fold(self, text: &str) -> String {
        match self {
            CaseFold::Ascii => text.to_ascii_lowercase(),
            CaseFold::Simple => crate::casefold::simple_text(text),
            CaseFold::Full => crate::casefold::full_text(text),
            CaseFold::Lower => text.to_lowercase(),
        }
    }
}

/// A symmetry group whose orbits define token identity. The E8 Weyl orbit is
/// the next rung and slots in here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OrbitGroup {
    /// No symmetry: the token is its literal bytes (standard tokenization).
    Identity,
    /// Case folding at a width: `Cat` = `cat` = `CAT` at every one, and under
    /// [`CaseFold::Simple`], which `case` names, a letter in any of its forms.
    Case(CaseFold),
    /// Notation: `theta` = `\theta` = the Greek glyph (via `crate::canon`),
    /// which also folds case.
    Notation,
    /// Within-class substitution: a span's consonant/vowel/digit/other shape,
    /// so `cat` = `dog` = `bat` (all `CVC`). The phonotactic-shape orbit.
    Shape,
    /// The E8 WEYL orbit: the span's 8-channel profile snapped onto the E8 root
    /// lattice and quotiented by the reflection group `W(E8)`.
    ///
    /// The deepest rung, and the only one whose equivalence is not a string
    /// rewrite. Where `Shape` folds spans that differ by substituting one symbol
    /// for another of the same class, this folds spans whose channel profiles are
    /// related by a symmetry of the lattice - a coordinate permutation, an even
    /// sign change, or any reflection in a root. So it identifies spans with the
    /// same distributional structure regardless of which channel carried it,
    /// which is a generalization no byte-level rewrite can express.
    E8,
    /// An address in any written form: `::1` = `0:0:0:0:0:0:0:1`,
    /// `2001:DB8::1` = `2001:db8:0:0:0:0:0:1`.
    Ip,
    /// A URL under RFC 3986 syntax-based normalization: the scheme and host
    /// case, a default port, an empty path, percent-encoding case and
    /// unreserved characters fold; the query, fragment and a trailing slash
    /// are kept as written.
    Url,
    /// A timestamp as the instant it names, so one moment in two forms or two
    /// zones is one token.
    Time,
    /// A filesystem path under either separator: `C:\a\b` = `C:/a/b`.
    Path,
    /// Text with compatibility forms decomposed, combining marks removed and
    /// case folded by Unicode full case folding: `Café` = `cafe` = the
    /// fullwidth form, and `STRASSE` = its spelling with a sharp s.
    Fold,
    /// A number in any notation: `1,000` = `1000` = `1e3` = `0x3e8`.
    Numeric,
    /// A typed relation as a rung: the orbit is the set of texts one
    /// projection reads alike, so `subnet/24` folds every address of a
    /// network onto that network, `domain` every address at a mail domain
    /// onto the domain, and `day` every timestamp of one calendar day.
    ///
    /// The relation the same name spells after `=` is the pairwise form of
    /// this: `=domain e` asks whether one token relates to a bound one, and
    /// `(?orbit:domain ...)` names the projection both sides go through. They
    /// answer alike everywhere except the calendar relations, where the
    /// pairwise reading does not hold an absent year against a written one
    /// and so is no equivalence; the rung keeps the year and is finer.
    Typed(crate::typed::Relation),
}

impl OrbitGroup {
    /// Parse a group name from the CLI, a `(?orbit:G ...)` scope or an
    /// `=case x` reference: one of the rungs above, or the name of a typed
    /// relation, which is a rung of its own, with the width after a slash
    /// where the rung takes one (`case/ascii`, `subnet/24`).
    #[must_use]
    pub fn parse(name: &str) -> Option<OrbitGroup> {
        if let Some(width) = name.strip_prefix("case/") {
            return CaseFold::parse(width).map(OrbitGroup::Case);
        }
        if let Some((base, width)) = name.split_once('/') {
            // Read digit by digit rather than through a parse that would hand
            // back an error this function has no way to carry: a name that is
            // not a group is `None`, and that is all a caller here can use.
            if width.is_empty() || width.len() > 3 || !width.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let bits = width.bytes().fold(0u32, |a, b| a * 10 + u32::from(b - b'0'));
            if bits > 128 {
                return None;
            }
            return OrbitGroup::parse(base)?.with_prefix(bits as u8);
        }
        match name {
            "identity" => Some(OrbitGroup::Identity),
            "case" => Some(OrbitGroup::Case(CaseFold::Simple)),
            "notation" => Some(OrbitGroup::Notation),
            "shape" => Some(OrbitGroup::Shape),
            "e8" => Some(OrbitGroup::E8),
            "ip" => Some(OrbitGroup::Ip),
            "url" => Some(OrbitGroup::Url),
            "time" => Some(OrbitGroup::Time),
            "path" => Some(OrbitGroup::Path),
            "fold" => Some(OrbitGroup::Fold),
            "numeric" => Some(OrbitGroup::Numeric),
            other => crate::typed::Relation::parse(other).map(OrbitGroup::Typed),
        }
    }

    /// The rung with a prefix length, for the one relation that takes one:
    /// `(?orbit:subnet/24 ...)`.
    #[must_use]
    pub fn with_prefix(self, bits: u8) -> Option<OrbitGroup> {
        match self {
            OrbitGroup::Typed(rel) => rel.with_prefix(bits).map(OrbitGroup::Typed),
            _ => None,
        }
    }

    /// A short, stable label. The case rung carries its width, as its name
    /// does. A typed rung carries its relation's name, so `subnet/24` and a
    /// bare `subnet` label alike, as the relation does.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            OrbitGroup::Identity => "identity",
            OrbitGroup::Case(CaseFold::Simple) => "case",
            OrbitGroup::Case(CaseFold::Ascii) => "case/ascii",
            OrbitGroup::Case(CaseFold::Full) => "case/full",
            OrbitGroup::Case(CaseFold::Lower) => "case/lower",
            OrbitGroup::Notation => "notation",
            OrbitGroup::Shape => "shape",
            OrbitGroup::E8 => "e8",
            OrbitGroup::Ip => "ip",
            OrbitGroup::Url => "url",
            OrbitGroup::Time => "time",
            OrbitGroup::Path => "path",
            OrbitGroup::Fold => "fold",
            OrbitGroup::Numeric => "numeric",
            OrbitGroup::Typed(rel) => rel.label(),
        }
    }
}

/// The coarse symbol kind of a byte (alpha / digit / space / other), one level
/// above the vowel/consonant shape. The orbit-change boundary stratifies the
/// stream by this kind: a cut is where the kind of symbol changes.
fn kind_char(b: u8) -> char {
    if b.is_ascii_alphabetic() {
        'A'
    } else if b.is_ascii_digit() {
        'D'
    } else if b.is_ascii_whitespace() {
        'S'
    } else {
        '.'
    }
}

/// The character shape class of a byte: vowel, consonant, digit, or other -
/// the alphabet the within-class substitution group permutes within.
#[must_use]
pub fn shape_char(b: u8) -> char {
    if b.is_ascii_digit() {
        'D'
    } else if matches!(b, b'a' | b'e' | b'i' | b'o' | b'u' | b'A' | b'E' | b'I' | b'O' | b'U') {
        'V'
    } else if b.is_ascii_alphabetic() {
        'C'
    } else {
        '.'
    }
}

/// The canonical representative of `span`'s orbit under `group`. Two spans are
/// the same token under `group` exactly when their canonical forms are equal.
#[must_use]
pub fn canonical(span: &[u8], group: OrbitGroup) -> String {
    // An ASCII span under any width of the case rung is its ASCII lowercase,
    // and ASCII bytes are UTF-8.
    if matches!(group, OrbitGroup::Case(_)) && span.is_ascii() {
        return String::from_utf8(span.to_ascii_lowercase()).expect("ASCII bytes are UTF-8");
    }
    let text = String::from_utf8_lossy(span);
    match group {
        OrbitGroup::Identity => text.into_owned(),
        OrbitGroup::Case(fold) => fold.fold(&text),
        OrbitGroup::Notation => crate::canon::canon_symbol(&text),
        OrbitGroup::Shape => span.iter().map(|&b| shape_char(b)).collect(),
        OrbitGroup::E8 => {
            let c = crate::e8::canonicalize(&embed_e8(span));
            // Rendered from the doubled integer coordinates, so the representative is an exact
            // string: two spans produce the same token exactly when their canonical vectors are
            // equal, with no formatting-precision question in between.
            let mut s = String::with_capacity(40);
            s.push_str("E8[");
            for (i, x) in c.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                s.push_str(&x.to_string());
            }
            s.push(']');
            s
        }
        // The typed rungs fold a representation onto the value it names; text
        // that is not of the type is its own representative.
        OrbitGroup::Ip => match crate::typed::parse_ip(&text) {
            // An IPv4 address in its IPv6 form is that IPv4 address.
            Some(ip) => ip.to_canonical().to_string(),
            None => text.into_owned(),
        },
        OrbitGroup::Url => crate::typed::canonical_url(&text),
        OrbitGroup::Time => crate::typed::canonical_time(&text),
        OrbitGroup::Path => text.replace('\\', "/"),
        OrbitGroup::Fold => crate::typed::fold_text(&text),
        OrbitGroup::Numeric => crate::typed::canonical_number(&text),
        // The projection's value under the relation's name, and for text the
        // relation cannot read, that text behind a `?`. The two cannot
        // collide: a token spelled `domain:example.com` keys as
        // `?domain:example.com`, so a bare word never folds onto the domain
        // read out of an address - which across two inputs would be a join
        // reported where there is none.
        OrbitGroup::Typed(rel) => match rel.key(&text) {
            Some(key) => format!("{}:{key}", rel.label()),
            None => format!("?{text}"),
        },
    }
}

/// The eight channels a span is measured on before it meets the lattice.
///
/// Chosen to be a profile rather than a sequence: the E8 orbit quotients by coordinate
/// permutation among other symmetries, so what survives is the span's distributional shape, not
/// which channel held which count. Sequence information is the other rungs' job.
pub const E8_CHANNELS: usize = 8;

/// Embed a span as a doubled E8 lattice point.
///
/// Counts per channel (vowel, consonant, digit, space, punctuation, uppercase, high-bit, length
/// band), doubled so the value is exact in the lattice's integer coordinates, then snapped onto
/// E8. Counts are capped so one long span cannot dominate the profile - the orbit is meant to
/// describe shape, and an uncapped length term would make it describe size instead.
#[must_use]
pub fn embed_e8(span: &[u8]) -> crate::e8::E8Vec {
    const CAP: i64 = 12;
    let mut ch = [0i64; E8_CHANNELS];
    for &b in span {
        let i = match shape_char(b) {
            'V' => 0,
            'C' => 1,
            'D' => 2,
            _ if b == b' ' || b == b'\t' || b == b'\n' => 3,
            _ if b.is_ascii_punctuation() => 4,
            _ => 6,
        };
        ch[i] += 1;
        if b.is_ascii_uppercase() {
            ch[5] += 1;
        }
    }
    // Channel 7 is a LOG length band rather than the raw length, for the same reason the counts
    // are capped: a linear length term would swamp every other channel on long spans.
    ch[7] = (span.len() as f64 + 1.0).log2() as i64;
    let mut v = [0i64; 8];
    for i in 0..8 {
        v[i] = ch[i].min(CAP) * 2;
    }
    // Sorted descending before snapping, which is neither cosmetic nor an optimization.
    //
    // `snap` repairs the even-sum condition by moving the coordinate it rounded hardest, and
    // when several coordinates tie it breaks the tie by position. That makes snap
    // position-dependent, so two profiles that are coordinate permutations of each other (three
    // vowels vs three consonants - the same shape on a different channel) would snap to
    // different lattice points and never fold, which defeats the purpose of quotienting by a
    // group that contains those permutations.
    //
    // Sorting applies the permutation part of the quotient first, so snap sees one canonical
    // input per permutation class and its tie-break cannot split an orbit. `canonicalize` then
    // handles the rest of the group - sign changes and root reflections.
    v.sort_unstable_by(|a, b| b.cmp(a));
    crate::e8::snap(&v)
}

/// Whether two spans are in the same orbit under `group` (the equivariance
/// test - the basis of orbit-aware matching).
#[must_use]
pub fn same_orbit(a: &[u8], b: &[u8], group: OrbitGroup) -> bool {
    canonical(a, group) == canonical(b, group)
}

/// One orbit token: the source span, its raw text, and its orbit
/// representative under the active group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrbitToken {
    /// Inclusive start byte offset.
    pub start: usize,
    /// Exclusive end byte offset.
    pub end: usize,
    /// The literal span text.
    pub raw: String,
    /// The canonical orbit representative (the token's identity).
    pub orbit: String,
}

/// Tokenize `input` into orbit tokens: the base lexer's significant tokens,
/// each mapped to its orbit representative under `group`.
#[must_use]
pub fn tokenize(input: &[u8], group: OrbitGroup) -> Vec<OrbitToken> {
    tokenize_tokens(&crate::lexer::lex(input), input, group)
}

/// [`tokenize`] of `input` over its whole default lex: through an
/// [`Input`](crate::lattice::Input), the lex the input's lattice keeps, made on
/// the first ask, so a lex kept earlier is not made again; over bytes, a lex of
/// them made for this call.
#[must_use]
pub fn tokenize_in(input: &(impl crate::lattice::AsInput + ?Sized), group: OrbitGroup) -> Vec<OrbitToken> {
    use crate::lattice::input::sealed::{Given, Token as Asked};
    match crate::lattice::AsInput::given(input, Asked(())) {
        Given::Bytes(bytes) => tokenize_tokens(&crate::lattice::whole_lex(bytes), bytes, group),
        Given::Input(input) => {
            let read = input.read();
            tokenize_tokens(read.tokens(), read.bytes(), group)
        }
    }
}

/// [`tokenize`] over tokens already lexed, as a lex under declarations reads
/// them; whitespace is left out. A long stream is read across the cores.
#[must_use]
pub fn tokenize_tokens(toks: &[Token], input: &[u8], group: OrbitGroup) -> Vec<OrbitToken> {
    let run = |r: usize| toks[r * TOKENS_A_RUN..toks.len().min((r + 1) * TOKENS_A_RUN)].iter().filter(|t| t.is_significant());
    let counts = filled_taking(toks.len().div_ceil(TOKENS_A_RUN), 1, TOKENS_A_RUN, |first, slots| {
        for r in first..first + slots.len() {
            slots.push(run(r).count());
        }
    });
    filled_by_lengths(&counts, TOKENS_A_RUN * TOKEN_NS, |r, slots| {
        for t in run(r) {
            let span = &input[t.span()];
            slots.push(OrbitToken {
                start: t.start(),
                end: t.end(),
                raw: String::from_utf8_lossy(span).into_owned(),
                orbit: canonical(span, group),
            });
        }
    })
}

/// The orbit-collapse table: each orbit representative to the distinct raw
/// forms that fold onto it (sorted), under `group`. The keys are the token
/// vocabulary; an entry with more than one value is a genuine collapse.
#[must_use]
pub fn collapse(input: &[u8], group: OrbitGroup) -> CollapseTable {
    let reading = OrbitReading::of(&crate::lattice::significant_lex(input), input, group);
    let classes = reading.classes(input);
    (0..classes.len())
        .map(|k| {
            let (orbit, texts) = classes.class(k);
            (orbit.to_string(), reading.forms(input, texts))
        })
        .collect()
}

/// [`collapse`] over orbit tokens already read.
#[must_use]
pub fn collapse_of(tokens: impl IntoIterator<Item = OrbitToken>) -> CollapseTable {
    let mut table: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for t in tokens {
        table.entry(t.orbit).or_default().insert(t.raw);
    }
    table.into_iter().map(|(orbit, forms)| (orbit, forms.into_iter().collect())).collect()
}

/// `(distinct raw forms, distinct orbits)` - the vocabulary reduction the
/// quotient achieves under `group`.
#[must_use]
pub fn collapse_stats(input: &[u8], group: OrbitGroup) -> (usize, usize) {
    let reading = OrbitReading::of(&crate::lattice::significant_lex(input), input, group);
    (reading.distinct_forms(input), reading.classes(input).len())
}

/// [`collapse_stats`] over orbit tokens already read.
#[must_use]
pub fn collapse_stats_of(toks: &[OrbitToken]) -> (usize, usize) {
    let mut raw: Vec<&str> = toks.iter().map(|t| t.raw.as_str()).collect();
    raw.sort_unstable();
    raw.dedup();
    let mut orb: Vec<&str> = toks.iter().map(|t| t.orbit.as_str()).collect();
    orb.sort_unstable();
    orb.dedup();
    (raw.len(), orb.len())
}

/// Orbit-change boundaries: the byte offsets where the per-byte shape class
/// changes - the stratification of the stream into maximal same-class runs.
/// This is the symmetry-axis boundary signal, orthogonal to frequency and
/// predictability: it cuts where the *kind* of symbol changes, not where the
/// statistics do.
///
/// A long input is read in runs across the cores, each from the byte before it.
#[must_use]
pub fn shape_boundaries(input: &[u8]) -> Vec<usize> {
    let runs = filled_taking(input.len().div_ceil(BYTES_A_RUN), 1, BYTES_A_RUN, |first, slots| {
        for r in first..first + slots.len() {
            let from = r * BYTES_A_RUN;
            let mut cuts = Vec::new();
            let mut prev = from.checked_sub(1).map(|at| kind_char(input[at]));
            for (k, &b) in input[from..input.len().min(from + BYTES_A_RUN)].iter().enumerate() {
                let c = kind_char(b);
                if prev.is_some_and(|p| p != c) {
                    cuts.push(from + k);
                }
                prev = Some(c);
            }
            slots.push(cuts);
        }
    });
    runs.concat()
}

/// Every span (start, end, raw) in `input` whose orbit equals `query`'s orbit
/// under `group` - an equivariant match: the query matches up to the group,
/// not byte-for-byte.
#[must_use]
pub fn matches(input: &[u8], query: &[u8], group: OrbitGroup) -> Vec<OrbitToken> {
    let key = canonical(query, group);
    let tokens = crate::lattice::significant_lex(input);
    let reading = OrbitReading::of(&tokens, input, group);
    reading
        .in_orbit(&key)
        .into_iter()
        .map(|k| {
            let t = &tokens[k];
            OrbitToken { start: t.start(), end: t.end(), raw: String::from_utf8_lossy(&input[t.span()]).into_owned(), orbit: key.clone() }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The E8 rung is a genuine quotient map at the token level: equal spans agree, the
    /// representative is stable under repetition, and the output is a dominant lattice point.
    #[test]
    fn e8_orbit_is_a_stable_quotient_over_spans() {
        for s in [&b"hello"[..], b"WORLD", b"a1b2c3", b"   ", b"!!!", b""] {
            let a = canonical(s, OrbitGroup::E8);
            assert_eq!(a, canonical(s, OrbitGroup::E8), "canonical form is deterministic for {s:?}");
            assert!(a.starts_with("E8["), "the representative is rendered from lattice coordinates: {a}");
            let v = embed_e8(s);
            assert!(crate::e8::in_e8(&v), "the embedding lands on the lattice for {s:?}: {v:?}");
            assert!(crate::e8::is_dominant(&crate::e8::canonicalize(&v)), "the representative is dominant for {s:?}");
        }
    }

    /// What the rung gains, stated as a discrimination rather than a claim: spans whose channel
    /// profiles are lattice-symmetric fold together, while a span with a genuinely different
    /// profile does not. Without the second half this test would pass on a function that folds
    /// everything, which is the failure mode a quotient map is most prone to.
    #[test]
    fn e8_folds_symmetry_related_profiles_and_separates_unrelated_ones() {
        // Same profile with the counts on different channels: three vowels vs three consonants.
        // A coordinate permutation is in W(E8), so these are one orbit - and no other rung folds
        // them, which is exactly what makes this rung worth having.
        let vowels = b"aei";
        let consonants = b"bcd";
        assert_eq!(
            canonical(vowels, OrbitGroup::E8),
            canonical(consonants, OrbitGroup::E8),
            "channel-permuted profiles are one E8 orbit"
        );
        assert_ne!(
            canonical(vowels, OrbitGroup::Shape),
            canonical(consonants, OrbitGroup::Shape),
            "the SHAPE rung keeps them apart - so E8 is adding a fold, not duplicating one"
        );
        // A structurally different span must not fold in: a long mixed run has a different
        // profile shape, not a permuted one.
        assert_ne!(
            canonical(vowels, OrbitGroup::E8),
            canonical(b"a1! bcdefgh", OrbitGroup::E8),
            "an unrelated profile stays a different token - the quotient is not collapsing everything"
        );
    }

    /// The group round-trips through its own CLI vocabulary, so `--orbit e8` reaches the rung.
    #[test]
    fn e8_parses_and_labels() {
        assert_eq!(OrbitGroup::parse("e8"), Some(OrbitGroup::E8));
        assert_eq!(OrbitGroup::E8.label(), "e8");
        assert_eq!(OrbitGroup::parse(OrbitGroup::E8.label()), Some(OrbitGroup::E8), "label and parse are inverses");
    }

    #[test]
    fn notation_orbit_collapses_encodings() {
        // The shipped notation orbit, lifted to tokens: glyph, command, and
        // bare name are one token; case folds too.
        assert!(same_orbit("\u{03B8}".as_bytes(), b"theta", OrbitGroup::Notation));
        assert!(same_orbit(b"\\theta", b"Theta", OrbitGroup::Notation));
        assert!(!same_orbit(b"theta", b"phi", OrbitGroup::Notation));
    }

    #[test]
    fn shape_orbit_unifies_words_of_one_pattern() {
        // The phonotactic-shape orbit: distinct words, one orbit.
        assert_eq!(canonical(b"cat", OrbitGroup::Shape), "CVC");
        assert!(same_orbit(b"cat", b"dog", OrbitGroup::Shape));
        assert!(same_orbit(b"cat", b"bat", OrbitGroup::Shape));
        assert!(!same_orbit(b"cat", b"the", OrbitGroup::Shape)); // CVC vs CCV
    }

    #[test]
    fn typed_rungs_fold_representations_of_one_value() {
        assert!(same_orbit(b"::1", b"0:0:0:0:0:0:0:1", OrbitGroup::Ip));
        assert!(same_orbit(b"2001:DB8::1", b"2001:db8:0:0:0:0:0:1", OrbitGroup::Ip));
        assert!(!same_orbit(b"10.0.0.1", b"10.0.0.2", OrbitGroup::Ip));
        assert!(same_orbit(b"HTTP://Example.COM:80/a", b"http://example.com/a", OrbitGroup::Url));
        assert!(!same_orbit(b"http://example.com/a/", b"http://example.com/a", OrbitGroup::Url));
        assert!(same_orbit(b"2026-09-15T02:00:00+02:00", b"2026-09-15 00:00:00", OrbitGroup::Time));
        assert!(same_orbit(b"C:\\a\\b", b"C:/a/b", OrbitGroup::Path));
        assert!(same_orbit("Caf\u{E9}".as_bytes(), b"cafe", OrbitGroup::Fold));
        assert!(same_orbit(b"1,000", b"1e3", OrbitGroup::Numeric));
        assert!(!same_orbit(b"1,000", b"1001", OrbitGroup::Numeric));
        for name in ["ip", "url", "time", "path", "fold", "numeric"] {
            let g = OrbitGroup::parse(name).unwrap_or_else(|| panic!("{name} is a rung"));
            assert_eq!(g.label(), name);
        }
    }

    /// Each typed relation is a rung of the same name: the orbit is the set
    /// of texts one projection reads alike, and a text the projection cannot
    /// read is its own representative behind a `?`.
    #[test]
    fn a_typed_relation_is_a_rung_that_folds_what_its_projection_reads_alike() {
        let rung = |name: &str| OrbitGroup::parse(name).unwrap_or_else(|| panic!("{name} is a rung"));
        let subnet24 = rung("subnet").with_prefix(24).unwrap_or_else(|| panic!("subnet takes one"));
        assert!(same_orbit(b"10.0.0.7", b"10.0.0.201", subnet24));
        assert!(!same_orbit(b"10.0.0.7", b"10.0.1.201", subnet24));
        assert_eq!(canonical(b"10.0.0.7", subnet24), "subnet:10.0.0.0/24");
        assert!(rung("domain").with_prefix(24).is_none());
        assert!(same_orbit(b"bob@corp.example", b"amy@corp.example", rung("domain")));
        assert!(!same_orbit(b"bob@corp.example", b"amy@other.example", rung("domain")));
        assert!(same_orbit(b"2026-09-15T01:00:00", b"2026-09-15T23:00:00", rung("day")));
        // The rung keeps the year, so two days a year apart never fold - a
        // join across two logs must not report a match across years.
        assert!(!same_orbit(b"2026-09-15T01:00:00", b"2025-09-15T23:00:00", rung("day")));
        // A text the projection cannot read stands for itself, and cannot
        // collide with a projected key however it is spelled.
        assert_eq!(canonical(b"plainword", rung("domain")), "?plainword");
        assert_eq!(canonical(b"domain:corp.example", rung("domain")), "?domain:corp.example");
        assert!(!same_orbit(b"domain:corp.example", b"bob@corp.example", rung("domain")));
        assert!(same_orbit(b"alpha", b"alpha", rung("domain")));
        assert!(!same_orbit(b"alpha", b"bravo", rung("domain")));
        for name in ["subnet", "domain", "day", "host", "len", "magnitude"] {
            assert_eq!(rung(name).label(), name, "a rung labels as the relation it is");
            assert_eq!(OrbitGroup::parse(rung(name).label()), Some(rung(name)));
        }
        // The width is written after a slash wherever a rung is named, so a
        // CLI flag and a `(?orbit:...)` scope take one spelling.
        assert_eq!(OrbitGroup::parse("subnet/24"), Some(subnet24));
        assert_eq!(OrbitGroup::parse("subnet/129"), None);
        assert_eq!(OrbitGroup::parse("subnet/"), None);
        assert_eq!(OrbitGroup::parse("subnet/x"), None);
        assert_eq!(OrbitGroup::parse("domain/24"), None);
        assert_eq!(OrbitGroup::parse("case/24"), None);
    }

    #[test]
    fn case_orbit_folds_case_only() {
        for fold in [CaseFold::Ascii, CaseFold::Simple, CaseFold::Full, CaseFold::Lower] {
            assert!(same_orbit(b"Cat", b"CAT", OrbitGroup::Case(fold)), "{fold:?}");
            assert!(!same_orbit(b"cat", b"dog", OrbitGroup::Case(fold)), "{fold:?}");
            // An ASCII span is its ASCII lowercase at every width: each prefix
            // of a text of every capital, every digit and two marks.
            let letters = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-";
            for length in 0..=letters.len() {
                let span = &letters[..length];
                assert_eq!(canonical(span, OrbitGroup::Case(fold)).as_bytes(), span.to_ascii_lowercase(), "{fold:?} at {length} bytes");
            }
        }
    }

    /// The case rung is named with its width after a slash, and each width
    /// labels as it is named: `case` is simple folding, and a width that is
    /// no fold names no group.
    #[test]
    fn the_case_rung_is_named_with_its_width_after_a_slash() {
        let named = [
            ("case", CaseFold::Simple),
            ("case/ascii", CaseFold::Ascii),
            ("case/full", CaseFold::Full),
            ("case/lower", CaseFold::Lower),
        ];
        for (name, fold) in named {
            assert_eq!(OrbitGroup::parse(name), Some(OrbitGroup::Case(fold)), "{name}");
            assert_eq!(OrbitGroup::Case(fold).label(), name);
        }
        for name in ["case/", "case/simple", "case/24", "case/Full", "case/full/2", "Case", "fold/full", "identity/ascii"] {
            assert_eq!(OrbitGroup::parse(name), None, "{name}");
        }
    }

    /// Two texts are one token under a width of the case rung, and under the
    /// fold rung, exactly where the oracle finds them equal under that
    /// reading. Simple folding is read from the Unicode Consortium's
    /// CaseFolding.txt, each character through its C or S line. The others
    /// are Python's answers in python_texts.tsv, written by
    /// `python tools/case_folding_oracle.py`: A to Z written as a to z,
    /// `str.lower`, `str.casefold`, and for the fold rung NFKD with marks
    /// dropped and then `str.casefold`.
    #[test]
    fn each_fold_reads_two_texts_as_one_where_the_oracle_does() {
        let file = crate::oracle::case_foldings();
        let pairs = crate::oracle::python_text_pairs();
        assert_eq!(pairs.len(), 80);
        let same = |a: &str, b: &str, group: OrbitGroup| same_orbit(a.as_bytes(), b.as_bytes(), group);
        for pair in &pairs {
            let (a, b) = (pair.a.as_str(), pair.b.as_str());
            assert_eq!(same(a, b, OrbitGroup::Identity), pair.equal, "{a:?} and {b:?} as written");
            assert_eq!(same(a, b, OrbitGroup::Case(CaseFold::Ascii)), pair.ascii, "{a:?} and {b:?} under case/ascii");
            assert_eq!(same(a, b, OrbitGroup::Case(CaseFold::Simple)), file.simply(a) == file.simply(b), "{a:?} and {b:?} under case");
            assert_eq!(same(a, b, OrbitGroup::Case(CaseFold::Full)), pair.casefold, "{a:?} and {b:?} under case/full");
            assert_eq!(same(a, b, OrbitGroup::Case(CaseFold::Lower)), pair.lower, "{a:?} and {b:?} under case/lower");
            assert_eq!(same(a, b, OrbitGroup::Fold), pair.folded, "{a:?} and {b:?} under fold");
            assert_eq!(file.fully(a) == file.fully(b), pair.casefold, "{a:?} and {b:?}: the file's full folding and Python's");
        }
        // The first 47 rows are pairs of single letters that lowercase apart,
        // each one letter under simple folding.
        let case = OrbitGroup::Case(CaseFold::Simple);
        for pair in &pairs[..47] {
            assert!(same(&pair.a, &pair.b, case), "{:?} and {:?} are one letter", pair.a, pair.b);
            assert!(!pair.lower, "{:?} and {:?} lowercase apart", pair.a, pair.b);
        }
        let (capitals, smalls) = ("\u{3a3}\u{3a3}", "\u{3c3}\u{3c3}");
        assert!(same(capitals, smalls, case), "two capital sigmas are two small ones");
        assert!(!same(capitals, smalls, OrbitGroup::Case(CaseFold::Lower)));
        let (dotted, with_a_dot) = ("\u{130}", "i\u{307}");
        assert!(!same(dotted, with_a_dot, case), "a dotted capital I is not i and a combining dot under case");
        assert!(same(dotted, with_a_dot, OrbitGroup::Fold), "and is under fold");
        let (sharp, doubled) = ("stra\u{df}e", "STRASSE");
        assert!(same(sharp, doubled, OrbitGroup::Fold), "STRASSE is its spelling with a sharp s under fold");
        assert!(same(sharp, doubled, OrbitGroup::Case(CaseFold::Full)));
        assert!(!same(sharp, doubled, case));
    }

    /// A literal under each width matches a token, and a back-reference under
    /// each width a second token, exactly where the oracle reads the two
    /// texts as one, by the route a scan takes, by the set engine and by the
    /// single-pass engine alike. The pairs are those of python_texts.tsv
    /// whose two texts are one token each; the oracles are those of
    /// `each_fold_reads_two_texts_as_one_where_the_oracle_does`.
    #[test]
    fn a_literal_and_a_reference_fold_as_the_oracle_does() {
        let file = crate::oracle::case_foldings();
        let one_token = |text: &str| crate::lexer::lex(text.as_bytes()).len() == 1;
        let parsed = |source: &str| match crate::parser::parse(source) {
            Ok(pattern) => pattern,
            Err(why) => panic!("{source}: {}", why.msg),
        };
        let mut read = 0;
        for pair in crate::oracle::python_text_pairs() {
            if !(one_token(&pair.a) && one_token(&pair.b)) {
                continue;
            }
            read += 1;
            let folds = [
                ("identity", pair.equal),
                ("case/ascii", pair.ascii),
                ("case", file.simply(&pair.a) == file.simply(&pair.b)),
                ("case/full", pair.casefold),
                ("case/lower", pair.lower),
                ("fold", pair.folded),
            ];
            for (group, alike) in folds {
                let found = usize::from(alike);
                let literal = parsed(&format!("(?orbit:{group} \"{}\")", pair.a));
                let token = pair.b.as_bytes();
                assert_eq!(crate::scan(&literal, token).len(), found, "{:?} under {group} over {:?}", pair.a, pair.b);
                assert_eq!(crate::engine::scan(&literal, token).len(), found, "{:?} under {group} over {:?}, the set engine", pair.a, pair.b);
                let single = crate::nfa::scan_nfa(&literal, token).expect("the single-pass engine takes a literal");
                assert_eq!(single.len(), found, "{:?} under {group} over {:?}, the single-pass engine", pair.a, pair.b);
                let reference = parsed(&format!(".:x ={group} x"));
                let two = format!("{} {}", pair.a, pair.b);
                assert_eq!(crate::scan(&reference, two.as_bytes()).len(), found, "={group} over {two:?}");
                assert_eq!(crate::engine::scan(&reference, two.as_bytes()).len(), found, "={group} over {two:?}, the set engine");
            }
        }
        assert_eq!(read, 76, "the pairs of the 80 whose two texts are one token each");
    }

    #[test]
    fn collapse_reduces_vocabulary() {
        // Five CVC words plus a CCV word: shape collapses six raw forms to two
        // orbits.
        let (raw, orb) = collapse_stats(b"cat dog bat sat mat the", OrbitGroup::Shape);
        assert_eq!(raw, 6, "six distinct raw words");
        assert_eq!(orb, 2, "two shape orbits: CVC and CCV");
        // Identity collapses nothing.
        let (raw_i, orb_i) = collapse_stats(b"cat dog bat sat mat the", OrbitGroup::Identity);
        assert_eq!(raw_i, orb_i, "identity is the trivial quotient");
    }

    #[test]
    fn generalizes_to_unseen_strings() {
        // An unseen word maps to a KNOWN orbit (generalization, not a lookup):
        // `vat` was never in the text yet shares the CVC orbit of `cat`.
        let table = collapse(b"cat dog", OrbitGroup::Shape);
        assert!(table.contains_key("CVC"));
        assert_eq!(canonical(b"vat", OrbitGroup::Shape), "CVC");
    }

    #[test]
    fn shape_boundaries_cut_at_class_changes() {
        // `cat123dog`: letters | digits | letters - boundaries at the class
        // transitions (3 and 6).
        let cuts = shape_boundaries(b"cat123dog");
        assert_eq!(cuts, vec![3, 6]);
    }

    #[test]
    fn equivariant_match_finds_the_whole_orbit() {
        // A case query matches every case variant in the text.
        let hits = matches(b"the Cat and the CAT and a cat", b"cat", OrbitGroup::Case(CaseFold::Simple));
        assert_eq!(hits.len(), 3, "Cat, CAT, cat all match up to case: {hits:?}");
    }

    /// Where the folds spend their time over real files, for rounds of timing:
    /// the files `TREX_FOLD_FIXTURES` names, separated by `;`. For each file it
    /// prints the milliseconds of one pass of each reader of a fold: the case
    /// orbit's canonical form of every significant token, the fold orbit's, a
    /// scan by the engine alone for a literal under the case orbit in ASCII and
    /// in Cyrillic, a raw search for the same ASCII word under `(?i)`, and the
    /// scan's token reading, which keeps each token's folded text.
    #[test]
    #[ignore = "a timing, run by name with TREX_FOLD_FIXTURES naming the files"]
    fn where_a_fold_spends_its_time() {
        let fixtures = match std::env::var("TREX_FOLD_FIXTURES") {
            Ok(fixtures) => fixtures,
            Err(why) => panic!("TREX_FOLD_FIXTURES names the files to time: {why}"),
        };
        let token_pattern = |source: &str| match crate::parser::parse(source) {
            Ok(pattern) => pattern,
            Err(why) => panic!("{source}: {}", why.msg),
        };
        let raw = match crate::parser::parse_bytes(r"(?i)\bthe\b") {
            Ok(pattern) => pattern,
            Err(why) => panic!("the raw search: {}", why.msg),
        };
        let ascii = token_pattern("(?orbit:case \"THE\")");
        let cyrillic = token_pattern("(?orbit:case \"\u{41d}\u{410}\")");
        for path in fixtures.split(';').filter(|path| !path.is_empty()) {
            let bytes = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(why) => panic!("{path}: {why}"),
            };
            let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
            let tokens = crate::lexer::lex(&bytes);
            let timed = |label: &str, run: &mut dyn FnMut() -> usize| {
                let clock = std::time::Instant::now();
                let found = std::hint::black_box(run());
                println!("arm\t{label} {name}\t{:.3}", clock.elapsed().as_secs_f64() * 1000.0);
                found
            };
            let folded = |group: OrbitGroup| tokens.iter().filter(|t| t.is_significant()).map(|t| canonical(&bytes[t.span()], group).len()).sum::<usize>();
            let engine = |pattern: &crate::ast::Pattern| crate::nfa::scan_nfa(pattern, &bytes).expect("the single-pass engine takes a literal").len();
            timed("the case orbit's canonical forms", &mut || folded(OrbitGroup::Case(CaseFold::Simple)));
            timed("the fold orbit's canonical forms", &mut || folded(OrbitGroup::Fold));
            timed("a case orbit literal, ASCII", &mut || engine(&ascii));
            timed("a case orbit literal, Cyrillic", &mut || engine(&cyrillic));
            timed("a raw search under (?i)", &mut || crate::scan(&raw, &bytes).len());
            timed("the scan's token reading", &mut || crate::lattice::tokens::scan_reading(&bytes).chunks());
        }
    }

    /// The lowercase of `span`'s lossy text: what the lowercase width reads,
    /// and the case rung's form of an ASCII span.
    #[inline(never)]
    fn lowercase_of_lossy_text(span: &[u8]) -> String {
        String::from_utf8_lossy(span).to_lowercase()
    }

    /// `span`'s lossy text under simple case folding, which lowercases an
    /// ASCII text.
    #[inline(never)]
    fn lossy_text_folded(span: &[u8]) -> String {
        CaseFold::Simple.fold(&String::from_utf8_lossy(span))
    }

    /// `span`'s lossy text, copied and lowered in place where it is ASCII and
    /// under simple case folding where it is not.
    #[inline(never)]
    fn lossy_text_lowered_in_place(span: &[u8]) -> String {
        let text = String::from_utf8_lossy(span);
        if text.is_ascii() { text.to_ascii_lowercase() } else { CaseFold::Simple.fold(&text) }
    }

    /// `span` lowercased a byte at a time where it is ASCII, and its lossy
    /// text under simple case folding where it is not.
    #[inline(never)]
    fn ascii_lowered_a_byte_at_a_time(span: &[u8]) -> String {
        if span.is_ascii() {
            return span.iter().map(|&byte| char::from(byte.to_ascii_lowercase())).collect();
        }
        CaseFold::Simple.fold(&String::from_utf8_lossy(span))
    }

    /// `span`'s lowercased bytes, checked to be text, where it is ASCII, and
    /// its lossy text under simple case folding where it is not.
    #[inline(never)]
    fn ascii_lowered_and_checked(span: &[u8]) -> String {
        if span.is_ascii() {
            return String::from_utf8(span.to_ascii_lowercase()).expect("ASCII bytes are UTF-8");
        }
        CaseFold::Simple.fold(&String::from_utf8_lossy(span))
    }

    /// `span` checked to be text and lowercased where it is ASCII, and its
    /// lossy text under simple case folding where it is not.
    #[inline(never)]
    fn ascii_checked_and_lowercased(span: &[u8]) -> String {
        if span.is_ascii() {
            return std::str::from_utf8(span).expect("ASCII bytes are UTF-8").to_lowercase();
        }
        CaseFold::Simple.fold(&String::from_utf8_lossy(span))
    }

    /// The bytes in the forms `form` gives of `spans`.
    fn forms(spans: &[&[u8]], form: impl Fn(&[u8]) -> String) -> usize {
        spans.iter().map(|span| form(span).len()).sum()
    }

    /// Each reader the timing below compares gives [`canonical`]'s form under
    /// the case rung: of every prefix of an ASCII text and, but for the
    /// lowercase, of text past ASCII and of bytes that are no text.
    #[test]
    fn each_reader_of_the_case_rung_gives_its_form() {
        let ascii = b"The Quick Brown Fox Jumps Over 0123456789 the_lazy_dog. The Quick Brown Fox";
        let mut spans: Vec<&[u8]> = (0..=ascii.len()).map(|length| &ascii[..length]).collect();
        spans.extend(["\u{3a3}\u{3a3} and \u{212a}".as_bytes(), "stra\u{df}e".as_bytes(), b"A\xFFb".as_slice(), b"\xC3".as_slice()]);
        for span in spans {
            let form = canonical(span, OrbitGroup::Case(CaseFold::Simple));
            assert_eq!(lossy_text_folded(span), form, "{span:?}, its lossy text folded");
            assert_eq!(lossy_text_lowered_in_place(span), form, "{span:?}, its lossy text lowered in place");
            assert_eq!(ascii_lowered_a_byte_at_a_time(span), form, "{span:?}, lowered a byte at a time");
            assert_eq!(ascii_lowered_and_checked(span), form, "{span:?}, lowered and checked");
            assert_eq!(ascii_checked_and_lowercased(span), form, "{span:?}, checked and lowercased");
            if span.is_ascii() {
                assert_eq!(lowercase_of_lossy_text(span), form, "{span:?}, the lowercase of its lossy text");
            }
        }
    }

    /// What reads an ASCII span under the case rung in the least time, for
    /// rounds of timing. Each reader is a function of its own, as
    /// [`canonical`] is to its callers: the lowercase of the span's lossy
    /// text; its lossy text under simple case folding, which lowercases an
    /// ASCII text; its lossy text copied and lowered in place; its bytes
    /// lowered one at a time; its lowered bytes checked to be text; its bytes
    /// checked to be text and lowercased; and `canonical` itself. Each takes
    /// every significant token of each file `TREX_FOLD_FIXTURES` names,
    /// separated by `;`, and then four mebibytes of ASCII text cut into spans
    /// of each power of two of bytes from one byte to a mebibyte. The readers
    /// run in an order the round `TREX_ROUND` names rotates, and each prints
    /// its milliseconds.
    #[test]
    #[ignore = "a timing round, run by name with TREX_FOLD_FIXTURES naming the files and TREX_ROUND the round"]
    fn what_reads_an_ascii_span_under_the_case_rung() {
        let fixtures = std::env::var("TREX_FOLD_FIXTURES").expect("TREX_FOLD_FIXTURES names the files to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        // A reader: its label, and the bytes in its forms of the spans.
        type Reader = (&'static str, fn(&[&[u8]]) -> usize);
        let readers: [Reader; 7] = [
            ("the lowercase of the lossy text", |spans| forms(spans, lowercase_of_lossy_text)),
            ("the lossy text folded", |spans| forms(spans, lossy_text_folded)),
            ("the lossy text lowered in place", |spans| forms(spans, lossy_text_lowered_in_place)),
            ("ASCII lowered a byte at a time", |spans| forms(spans, ascii_lowered_a_byte_at_a_time)),
            ("ASCII lowered and checked as text", |spans| forms(spans, ascii_lowered_and_checked)),
            ("ASCII checked as text and lowercased", |spans| forms(spans, ascii_checked_and_lowercased)),
            ("canonical", |spans| forms(spans, |span| canonical(span, OrbitGroup::Case(CaseFold::Simple)))),
        ];
        let time = |input: &str, spans: &[&[u8]]| {
            for k in 0..readers.len() {
                let (label, reader) = readers[(round + k) % readers.len()];
                let clock = std::time::Instant::now();
                let read = reader(spans);
                println!("arm\t{label}: {input}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
                std::hint::black_box(read);
            }
        };
        for path in fixtures.split(';').filter(|path| !path.is_empty()) {
            let bytes = std::fs::read(path).expect("the fixture reads");
            let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
            let tokens = crate::lexer::lex(&bytes);
            let spans: Vec<&[u8]> = tokens.iter().filter(|t| t.is_significant()).map(|t| &bytes[t.span()]).collect();
            time(&name, &spans);
        }
        let text: Vec<u8> = b"The Quick Brown Fox Jumps Over 0123456789 the_lazy_dog. ".iter().copied().cycle().take(4 << 20).collect();
        for bits in 0..=20 {
            let spans: Vec<&[u8]> = text.chunks_exact(1 << bits).collect();
            time(&format!("ASCII spans of {} bytes", 1u32 << bits), &spans);
        }
    }
}

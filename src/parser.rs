//! The surface parser: a TREX pattern string to a [`Pattern`] AST.
//!
//! The grammar's precedence: ordered choice (loosest), concatenation,
//! binding, quantifier, atom (tightest). An assertion or content guard
//! (`~"lit"`, `~(P)`, `~<(P)`, `!~...`) is an atom: a zero-width item of a
//! concatenation, so a quantifier or binding after one applies to it.
//! Spaces in the pattern are
//! insignificant separators, matching token-mode authoring; to
//! match a literal space token, use `\S` or a quoted literal.

use crate::ast::{AltMode, AnchorKind, Atom, ByteClass, EmptyLoop, Greed, Look, Pattern};
use crate::token::{BracketKind, Token, TokenKind};

/// A parse failure: the byte offset into the pattern and a reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    /// Byte offset into the pattern string where parsing stopped.
    pub pos: usize,
    /// Human-readable reason.
    pub msg: String,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "pattern error at byte {}: {}", self.pos, self.msg)
    }
}

impl std::error::Error for ParseError {}

/// How a `\{bytes:...}` atom reads its own pattern, which is what the whole
/// pattern's reading says. The atom keeps this from its parse, as a raw search
/// does, since its program is compiled there.
#[derive(Clone, Copy, Default)]
pub(crate) struct SpanReading {
    /// Whether `(?U)` is in force from the atom's start.
    pub(crate) swap_greed: bool,
    /// How its loops that can run empty read.
    pub(crate) empty: EmptyLoop,
}

/// Parse a TREX pattern string into a [`Pattern`].
///
/// # Errors
///
/// Returns a [`ParseError`] with a position and reason when the
/// pattern is malformed, or reads a name that nothing before it in the pattern
/// saves, as `=who` alone does.
pub fn parse(src: &str) -> Result<Pattern, ParseError> {
    let (rest, _) = split_empty_loop(src)?;
    parse_with_shapes(rest, &crate::custom::ShapeSet::new())
}

/// Parse a pattern that may open with `(?empty:perl)` or
/// `(?empty:thompson)`, returning the tree beside the reading it named.
///
/// The directive is zero-width and governs the whole pattern, so it is read
/// off the front rather than compiled into a node: a reading carried in the
/// tree is one every consumer of the tree can forget to look at, and the
/// consequence of forgetting is a wrong match rather than a failure to build.
///
/// [`parse`] accepts the same directive and discards it, so a caller that does
/// not ask for the reading is not silently given a pattern whose reading it is
/// not honoring - it gets [`EmptyLoop::Thompson`], which is what it would
/// have got anyway.
///
/// # Errors
///
/// Returns a [`ParseError`] when the pattern is malformed, and when the
/// directive names a reading that does not exist.
pub fn parse_with_empty_loop(src: &str) -> Result<(Pattern, EmptyLoop), ParseError> {
    let (rest, mode) = split_empty_loop(src)?;
    let reading = SpanReading { swap_greed: false, empty: mode };
    Ok((parse_reading(rest, &crate::custom::ShapeSet::new(), NEST_LIMIT, reading)?, mode))
}

/// Split a leading `(?empty:...)` directive off the front of a pattern.
pub(crate) fn split_empty_loop(src: &str) -> Result<(&str, EmptyLoop), ParseError> {
    const OPEN: &str = "(?empty:";
    let head = src.trim_start();
    let Some(rest) = head.strip_prefix(OPEN) else {
        return Ok((src, EmptyLoop::Thompson));
    };
    let Some(close) = rest.find(')') else {
        return Err(ParseError { pos: src.len(), msg: "unterminated (?empty:...) directive".into() });
    };
    let name = rest[..close].trim();
    let mode = match name {
        "thompson" => EmptyLoop::Thompson,
        "perl" => EmptyLoop::Perl,
        other => {
            return Err(ParseError {
                pos: src.len() - rest.len(),
                msg: format!(
                    "unknown empty-loop reading (?empty:{other}); the readings are `thompson` and `perl`"
                ),
            });
        }
    };
    Ok((&rest[close + 1..], mode))
}

/// Parse a pattern in which `\{name}` may also name a user-declared shape.
///
/// A built-in atom name resolves first, so a shape cannot shadow one; the
/// shape set refuses such a name at declaration anyway, and this ordering
/// keeps that true even for a set built another way. Against a
/// [`crate::custom::ShapeSet::raw`] set, `src` is a raw search, read as
/// [`parse_bytes`] reads one.
///
/// # Errors
///
/// Returns a [`ParseError`] with a position and reason when the pattern is
/// malformed, including a `\{name}` matching neither a built-in atom nor a
/// declared shape.
pub fn parse_with_shapes(
    src: &str,
    shapes: &crate::custom::ShapeSet,
) -> Result<Pattern, ParseError> {
    parse_with_shapes_to_depth(src, shapes, NEST_LIMIT)
}

/// Parse a raw search: a byte-pattern, as [`crate::bytepat::parse_raw`] reads
/// one, matched anywhere in the input's bytes rather than over tokens, and
/// returned as the [`Pattern`] every scan takes.
///
/// [`crate::PatternBuilder::bytes`] is the same reading with the builder's
/// knobs; this is it with every knob at its default.
///
/// # Examples
///
/// A raw search matches anywhere in the bytes and takes what a token pattern
/// refuses, a lookbehind and a back-reference among them:
///
/// ```
/// let found = |pat: &str, text: &str| -> Vec<String> {
///     let p = trex::parse_bytes(pat).expect("valid pattern");
///     trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
/// };
/// assert_eq!(found(r"(?<=\$)\d+", "cost $42, then 7"), ["42"]);
/// assert_eq!(found(r"\b(\w+) \1\b", "the the cat sat sat on"), ["the the", "sat sat"]);
/// ```
///
/// # Errors
///
/// The first construct the reading refuses, or a pattern nesting deeper than
/// [`NEST_LIMIT`], at the byte where the reading stopped.
pub fn parse_bytes(src: &str) -> Result<Pattern, ParseError> {
    crate::byte_search::RawSearch::parse(src, NEST_LIMIT, false, false).map(Pattern::Raw)
}

/// [`parse_with_shapes`] refusing a pattern that nests deeper than `limit`
/// groups.
///
/// The depth a caller can afford is a property of the stack it parses on, not
/// of the pattern language, which is why it is a parameter and not only a
/// constant.
pub fn parse_with_shapes_to_depth(
    src: &str,
    shapes: &crate::custom::ShapeSet,
    limit: u32,
) -> Result<Pattern, ParseError> {
    parse_reading(src, shapes, limit, SpanReading::default())
}

/// [`parse_with_shapes_to_depth`] with a `\{bytes:...}` atom reading its
/// pattern as `reading` says.
pub(crate) fn parse_reading(
    src: &str,
    shapes: &crate::custom::ShapeSet,
    limit: u32,
    reading: SpanReading,
) -> Result<Pattern, ParseError> {
    parse_full(src, shapes, &[], limit, reading)
}

/// [`parse_with_shapes`] with the second inputs a join anchor may name
/// (`@echoed:@name`) supplied as bytes under their names, for a caller that
/// has them in memory rather than in files; a name not in `inputs` is read as
/// a path.
///
/// # Errors
///
/// As [`parse_with_shapes`].
pub fn parse_with_inputs(
    src: &str,
    shapes: &crate::custom::ShapeSet,
    inputs: &[(&str, &[u8])],
) -> Result<Pattern, ParseError> {
    parse_full(src, shapes, inputs, NEST_LIMIT, SpanReading::default())
}

fn parse_full(
    src: &str,
    shapes: &crate::custom::ShapeSet,
    inputs: &[(&str, &[u8])],
    limit: u32,
    reading: SpanReading,
) -> Result<Pattern, ParseError> {
    parse_counted(src, shapes, inputs, limit, reading, false).map(|(pattern, _bare_words)| pattern)
}

/// [`parse_with_shapes`], and how many words the pattern has without quotes:
/// runs of two or more letters, digits or underscores, and dots between two
/// letters or digits.
pub(crate) fn parse_with_bare_words(
    src: &str,
    shapes: &crate::custom::ShapeSet,
) -> Result<(Pattern, usize), ParseError> {
    parse_counted(src, shapes, &[], NEST_LIMIT, SpanReading::default(), false)
}

/// [`parse_with_shapes`] for a part of a pattern, as a `let` is one. It can read
/// a name that the pattern around it saves.
pub(crate) fn parse_part(src: &str, shapes: &crate::custom::ShapeSet) -> Result<Pattern, ParseError> {
    parse_counted(src, shapes, &[], NEST_LIMIT, SpanReading::default(), true).map(|(pattern, _bare_words)| pattern)
}

/// The pattern and its number of words without quotes. `part` says that the
/// pattern is a part of another one.
fn parse_counted(
    src: &str,
    shapes: &crate::custom::ShapeSet,
    inputs: &[(&str, &[u8])],
    limit: u32,
    reading: SpanReading,
    part: bool,
) -> Result<(Pattern, usize), ParseError> {
    if shapes.is_raw() {
        return crate::byte_search::RawSearch::parse(src, limit, false, false).map(|raw| (Pattern::Raw(raw), 0));
    }
    let mut p = Parser {
        s: src.as_bytes(),
        i: 0,
        shapes,
        inputs,
        others: std::collections::HashMap::new(),
        depth: 0,
        limit,
        orbit: None,
        reading,
        bare_words: 0,
        reads: Vec::new(),
    };
    let pat = p.parse_alt()?;
    p.skip_spaces();
    // Only a `)`, a `]` or a `}` that nothing opened ends the reading early.
    if let Some(&end) = p.s.get(p.i) {
        let end = char::from(end);
        return Err(p.err(&format!("the '{end}' here closes nothing; for the character, write \"{end}\"")));
    }
    if !part
        && !p.reads.is_empty()
        && let Some(read) = pat.unbound_read()
    {
        return Err(p.unsaved_name(&pat, &read));
    }
    if pat.resume_is_misplaced() {
        return Err(p.err("\\G may only begin a pattern, where it says a match abuts the previous one"));
    }
    // `\K` moves the reported start, which the single-pass engine does by
    // writing the match-start slot again. The set-reachability engine carries
    // no such slot - its start is the position the attempt was anchored at -
    // so a pattern needing that engine cannot also move the start, and saying
    // so is better than reporting a start the `\K` did not move.
    if pat.mentions_reset_start() && crate::nfa::needs_set_engine(&pat) {
        return Err(p.err(
            "\\K cannot be combined with a balanced group, a field anchor, a property anchor, \
             a sub-pattern assertion, a whitespace atom, a regular expression with named groups \
             or a \\{bytes:...} atom",
        ));
    }
    // Collapse nested quantifiers (Kleene identities) so a pattern like
    // `(.*)*` matches as `.*` rather than forcing the nested-quantifier
    // recompute. Capture-bearing nesting is left intact.
    Ok((crate::ast::normalize(pat), p.bare_words))
}

/// How deep a pattern may nest groups before the parser refuses it.
///
/// The parser descends recursively, so nesting depth is stack depth and an
/// unbounded one is a crash rather than an error: a generated or hostile
/// pattern of a few thousand open brackets would overflow the stack with no
/// diagnostic and no way for a caller to recover. A refusal at a stated depth
/// is a `ParseError` a caller can handle.
///
/// The regex crate's `nest_limit` defaults to 250 for the same reason. A limit
/// only keeps its promise if the stack actually has room for that depth, and
/// the room is a property of the build as much as of the parser: an unoptimized
/// frame is several times an optimized one, so one number cannot serve both.
///
/// A byte-pattern between backticks nests on the same stack, so its groups
/// count toward this limit with the groups around it, and a byte-pattern read
/// alone ([`crate::bytepat::parse_in`], a shape's definition, a raw search)
/// takes the same limit.
///
/// Measured by `examples/nest_ceiling`, which reads each kind of pattern at
/// rising depths in a child process with the guard raised past anything under
/// test, so what it reads is the stack rather than the guard. The deepest
/// nesting that did not overflow:
///
/// | reading | build | first thread, 1 MB | spawned thread, 2 MB |
/// |---|---|---|---|
/// | a token pattern, parsed | release | 541 | 1101 |
/// | | debug | 77 | 159 |
/// | a byte-pattern between backticks, parsed and scanned | release | 591 | 1203 |
/// | | debug | 133 | 273 |
/// | a raw search, parsed, compiled and run | release | 592 | 1203 |
/// | | debug | 135 | 275 |
/// | a raw search of nested lookaheads, parsed, compiled and run | release | 736 | 1498 |
/// | | debug | 153 | 313 |
///
/// So 250 is safe in release with room to spare, and 32 in debug, the build
/// every plain `cargo test` runs, where 250 would not be. A token level takes
/// the most stack, so a pattern mixing token and byte-pattern groups is safe
/// wherever a token pattern is. The debug figures are also measured on the cheapest
/// shape there is, `((("a")))`, and a level carrying an alternation or a
/// repetition costs more than a bare group, so the limit is well under even
/// the 77 rather than just beneath it. Neither number constrains a pattern
/// anyone writes; nesting past a handful of groups is already unreadable.
#[cfg(debug_assertions)]
pub const NEST_LIMIT: u32 = 32;

/// As above.
#[cfg(not(debug_assertions))]
pub const NEST_LIMIT: u32 = 250;

/// The names a token pattern reads after `@`: the lenses, each a shape of
/// tokens, then the anchors, each a condition on a place.
pub(crate) const LENS_NAMES: [&str; 27] = [
    "call", "block", "nesting", "string", "number", "ident", "assignment", "kv", "flag", "list", "range", "seam", "strain",
    "bound", "kin", "nested", "ambiguous", "novel", "echoed", "echo", "shape", "order", "phase", "super", "frame", "row", "edge",
];

/// Whether `name` is written as a saved name is: letters, digits and
/// underscores with no digit first, and a dot after the name of a group around
/// it, as in `pair.key`.
fn is_saved_name(name: &str) -> bool {
    name.split('.').all(|part| {
        part.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic()) && part.chars().all(|c| c == '_' || c.is_ascii_alphanumeric())
    })
}

/// Whether `written` is `known` with one letter too many, one missing, one
/// wrong, or two neighbors swapped. A name under four letters has no near one.
pub(crate) fn one_slip(written: &[u8], known: &[u8]) -> bool {
    if known.len() < 4 {
        return false;
    }
    let same = written.iter().zip(known).take_while(|(w, k)| w == k).count();
    match (&written[same..], &known[same..]) {
        ([_, w @ ..], [_, k @ ..]) if w == k => true,
        ([_, w @ ..], k) if w == k => true,
        (w, [_, k @ ..]) if w == k => true,
        ([a, b, w @ ..], [c, d, k @ ..]) => (a, b) == (d, c) && w == k,
        _ => false,
    }
}

/// The built-in names of the classes of kinds, as in `\{qty}`.
const BUILT_IN_CLASSES: [&str; 7] = ["qty", "sample", "value", "pixel", "atom", "instruction", "event"];

/// Whether `\{name}` is read before any declaration is looked up, so a
/// declaration of that name could never be found.
pub(crate) fn is_built_in_name(name: &str) -> bool {
    kind_by_name(name).is_some() || BUILT_IN_CLASSES.contains(&name)
}

/// The built-in names of the kinds of token, as in `\{ip}`.
const KIND_NAMES: &[(&str, TokenKind)] = &[
    ("number", TokenKind::Number),
    ("word", TokenKind::Word),
    ("quoted", TokenKind::Quoted),
    ("ip", TokenKind::Ip),
    ("url", TokenKind::Url),
    ("email", TokenKind::Email),
    ("timestamp", TokenKind::Timestamp),
    ("punct", TokenKind::Punct),
    ("whitespace", TokenKind::Whitespace),
    ("version", TokenKind::Version),
    ("uuid", TokenKind::Uuid),
    ("mac", TokenKind::Mac),
    ("hexcolor", TokenKind::HexColor),
    ("cidr", TokenKind::Cidr),
    ("bytesize", TokenKind::ByteSize),
    ("percent", TokenKind::Percent),
    ("money", TokenKind::Money),
    ("hash", TokenKind::HashDigest),
    ("hashdigest", TokenKind::HashDigest),
    ("duration", TokenKind::Duration),
    ("path", TokenKind::Path),
    ("jwt", TokenKind::Jwt),
    ("creditcard", TokenKind::CreditCard),
    ("card", TokenKind::CreditCard),
    ("base64", TokenKind::Base64),
    ("b64", TokenKind::Base64),
    ("hex", TokenKind::Hex),
    ("geo", TokenKind::Geo),
    ("coord", TokenKind::Geo),
    ("phone", TokenKind::Phone),
    ("tel", TokenKind::Phone),
    ("quantity", TokenKind::Quantity),
    ("name", TokenKind::Json(crate::json::ValueKind::Name)),
    ("string", TokenKind::Json(crate::json::ValueKind::Str)),
    ("boolean", TokenKind::Json(crate::json::ValueKind::Bool)),
    ("comment", TokenKind::Json(crate::json::ValueKind::Comment)),
    ("endtag", TokenKind::Json(crate::json::ValueKind::Endtag)),
    ("anchor", TokenKind::Json(crate::json::ValueKind::Anchor)),
    ("alias", TokenKind::Json(crate::json::ValueKind::Alias)),
    ("tag", TokenKind::Json(crate::json::ValueKind::Tag)),
    ("reference", TokenKind::Json(crate::json::ValueKind::Reference)),
];

/// The kind of token that has this built-in name.
fn kind_by_name(name: &str) -> Option<TokenKind> {
    KIND_NAMES.iter().find(|(known, _kind)| *known == name).map(|(_known, kind)| *kind)
}

/// The words by which a body's error names a unit.
fn unit_word(unit: crate::ast::UnitUnit) -> &'static str {
    use crate::ast::UnitUnit;
    match unit {
        UnitUnit::None => "a plain number",
        UnitUnit::Frames => "frames (f)",
        UnitUnit::Micros => "time (s, ms)",
        UnitUnit::Hertz => "hertz (Hz)",
        UnitUnit::Pixels => "pixels (px)",
        UnitUnit::Decibels => "decibels (dB)",
        UnitUnit::FullScale => "a fraction of full scale (fs)",
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    shapes: &'a crate::custom::ShapeSet,
    /// Second inputs the caller supplied by name, read before any file.
    inputs: &'a [(&'a str, &'a [u8])],
    /// The second inputs this parse has read and lexed, by name, so a name
    /// two anchors write is lexed once.
    others: std::collections::HashMap<String, std::sync::Arc<crate::ast::OtherInput>>,
    /// Groups currently open. Every recursive descent passes through
    /// [`Parser::parse_alt`], so counting there counts all of them.
    depth: u32,
    limit: u32,
    /// The rung of the `(?orbit:G ...)` scope being parsed, where one is
    /// open. A back-reference whose own spelling names no rung takes it, and
    /// one that names a rung keeps what it names, which is a distinction only
    /// the parser can make - by the time [`set_orbit`] walks the tree the two
    /// spellings have become the same atom.
    orbit: Option<crate::orbit::OrbitGroup>,
    /// How a `\{bytes:...}` atom in this pattern reads its own pattern.
    reading: SpanReading,
    /// How many words of two or more characters were read without quotes, and
    /// how many dots between two letters or digits, as in `10.0.0.7`.
    bare_words: usize,
    /// The start and the end of each atom that reads a saved name, in the order
    /// of the pattern. An atom that reads several names is in it once for each.
    reads: Vec<(usize, usize)>,
}

/// Rewrite every literal in `pat` to compare under `group`.
///
/// A register-equality atom keeps whichever group its own `=shape x` spelling
/// gave it: that is a comparison the author already named, and a surrounding
/// scope silently widening it would make the pattern mean something other than
/// what was written.
pub(crate) fn set_orbit(pat: &mut Pattern, group: crate::orbit::OrbitGroup) {
    match pat {
        Pattern::Atom(a) => a.set_orbit(group),
        Pattern::Within(v, _) => {
            for e in v {
                e.atom.set_orbit(group);
            }
        }
        // An echo anchor counts recurrence at the rung the scope names, and
        // a join anchor keys the second input at it.
        Pattern::Anchor(crate::ast::AnchorKind::Echo(_, g)) => *g = group,
        Pattern::Anchor(crate::ast::AnchorKind::Joined { group: g, .. }) => *g = group,
        // A raw search folds case from its own `(?i)`, which a builder sets
        // when it reads the search, and a span atom from the `(?i)` it writes,
        // as a byte-pattern between backticks does.
        Pattern::Empty | Pattern::Guard(..) | Pattern::Anchor(_) | Pattern::Raw(_) | Pattern::ByteSpan(_) => {}
        Pattern::Star(p, _) | Pattern::Plus(p, _) | Pattern::Opt(p, _) | Pattern::Bind(_, _, p) => {
            set_orbit(p, group);
        }
        Pattern::Repeat(p, _, _, _)
        | Pattern::Balanced(_, p)
        | Pattern::Field(_, p)
        | Pattern::Atomic(p)
        | Pattern::Assert(p, _, _) => set_orbit(p, group),
        Pattern::Concat(v) | Pattern::Alt(v, _) => {
            for p in v {
                set_orbit(p, group);
            }
        }
    }
}

impl Parser<'_> {
    fn err(&self, msg: &str) -> ParseError {
        ParseError { pos: self.i, msg: msg.to_string() }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek();
        if b.is_some() {
            self.i += 1;
        }
        b
    }

    /// The character at the cursor, taken whole however many bytes it takes.
    /// `None` at the end, and where no character starts at the cursor.
    fn bump_char(&mut self) -> Option<char> {
        let (c, width) = crate::bytepat::next_char(self.s, self.i)?;
        self.i += width;
        Some(c)
    }

    fn skip_spaces(&mut self) {
        while self.peek() == Some(b' ') {
            self.i += 1;
        }
    }

    fn parse_alt(&mut self) -> Result<Pattern, ParseError> {
        // Every recursion into a nested group arrives here, so the depth is
        // counted once rather than at each of the nine places that descend.
        self.depth += 1;
        if self.depth > self.limit {
            let limit = self.limit;
            // Unwound before returning, so a caller that recovers from this
            // error and parses again starts from a depth of zero.
            self.depth -= 1;
            return Err(self.err(&format!("pattern nests deeper than {limit} groups")));
        }
        let out = self.parse_alt_inner();
        self.depth -= 1;
        out
    }

    fn parse_alt_inner(&mut self) -> Result<Pattern, ParseError> {
        let mut alts = vec![self.parse_concat()?];
        let mut mode: Option<AltMode> = None;
        loop {
            self.skip_spaces();
            let Some(m) = self.peek_alt_op() else { break };
            let at = self.i;
            self.bump();
            if m != AltMode::First {
                self.bump();
            }
            // Two kinds at one level would have to resolve by precedence, and
            // any precedence chosen here is a rule the reader has to know to
            // predict the match. Parentheses say it instead.
            if let Some(prev) = mode
                && prev != m
            {
                return Err(ParseError {
                    pos: at,
                    msg: format!(
                        "mixed alternation kinds ({} then {}) at one level; parenthesize to say which binds tighter",
                        prev.glyph(),
                        m.glyph()
                    ),
                });
            }
            mode = Some(m);
            alts.push(self.parse_concat()?);
        }
        if alts.len() == 1 {
            Ok(alts.pop().expect("one alternative"))
        } else {
            Ok(Pattern::Alt(alts, mode.unwrap_or(AltMode::First)))
        }
    }

    /// The alternation operator at the cursor, without consuming it. All three
    /// start with `|`, so a bare `/` stays a literal -
    /// `</=t>` in a close-tag pattern must keep parsing as punctuation.
    fn peek_alt_op(&self) -> Option<AltMode> {
        if self.peek() != Some(b'|') {
            return None;
        }
        match self.s.get(self.i + 1) {
            Some(b'|') => Some(AltMode::Longest),
            Some(b'>') => Some(AltMode::Committed),
            _ => Some(AltMode::First),
        }
    }

    fn parse_concat(&mut self) -> Result<Pattern, ParseError> {
        let mut items: Vec<Pattern> = Vec::new();
        loop {
            self.skip_spaces();
            match self.peek() {
                None | Some(b'|') | Some(b')') | Some(b']') | Some(b'}') => break,
                _ => items.push(self.parse_postfix()?),
            }
        }
        if items.is_empty() {
            Ok(Pattern::Empty)
        } else if items.len() == 1 {
            Ok(items.pop().unwrap())
        } else {
            Ok(Pattern::Concat(items))
        }
    }

    fn parse_postfix(&mut self) -> Result<Pattern, ParseError> {
        let (start, listed) = (self.i, self.reads.len());
        let mut atom = self.parse_atom()?;
        // A predicate body is part of the atom, so a quantifier after it
        // applies to the predicated atom: `\N{>500}+` is one or more numbers
        // over five hundred. `{...}` holding only digits and a comma is a
        // repeat count and falls through to the quantifiers below.
        let kind = match &atom {
            Pattern::Atom(Atom::Kind(k)) => Some(*k),
            _ => None,
        };
        if let Some(k) = kind
            && self.peek() == Some(b'{')
            && self.peek_is_kind_predicate()
        {
            atom = self.parse_kind_predicate(k)?;
        } else if let Pattern::Atom(Atom::Class(c)) = &atom
            && let Some(read_as) = Self::class_predicate_kind(c)
            && self.peek() == Some(b'{')
            && self.peek_is_kind_predicate()
        {
            // `\{qty}{>5kg}`, `\{sample}{>1000}`: the predicate is read once
            // as the class's kind and applied to every member kind, each
            // read in its own units.
            let class = c.clone();
            atom = self.parse_class_predicate(class, read_as)?;
        }
        // The items of a group have listed their own reads.
        let unlisted = (listed + atom.register_reads()).saturating_sub(self.reads.len());
        self.reads.extend(std::iter::repeat_n((start, self.i), unlisted));
        // Quantifier binds tighter than binding.
        let mut possessive = false;
        match self.peek() {
            Some(b'*') => {
                self.bump();
                let g = self.lean();
                possessive = self.possessive();
                atom = Pattern::Star(atom.boxed(), g);
            }
            Some(b'+') => {
                self.bump();
                let g = self.lean();
                possessive = self.possessive();
                atom = Pattern::Plus(atom.boxed(), g);
            }
            Some(b'?') => {
                self.bump();
                let g = self.lean();
                possessive = self.possessive();
                atom = Pattern::Opt(atom.boxed(), g);
            }
            Some(b'{') => {
                atom = self.parse_repeat(atom)?;
                possessive = self.possessive();
            }
            _ => {}
        }
        if possessive {
            atom = Pattern::Atomic(atom.boxed());
        }
        // Binding suffix. `:name` binds for the rest of the match; `::name`
        // is scoped to the enclosing balanced group (dropped when it closes).
        if self.peek() == Some(b':') {
            self.bump();
            let scoped = self.peek() == Some(b':');
            if scoped {
                self.bump();
            }
            let name = self.parse_name()?;
            // A register bound inside a bound pattern nests under it, as
            // `pair.k`, whether the inner bindings were written in place or
            // inlined from a let.
            if atom.binds_anything() {
                atom.nest_registers(&name);
            }
            atom = Pattern::Bind(name, scoped, atom.boxed());
        }
        Ok(atom)
    }

    /// The error for a read in `pat` of a name that nothing before it saves.
    fn unsaved_name(&self, pat: &Pattern, read: &crate::ast::UnboundRead<'_>) -> ParseError {
        let (start, end) = match self.reads.get(read.before) {
            Some(&listed) => listed,
            None => (0, self.s.len()),
        };
        let written = String::from_utf8_lossy(&self.s[start..end]);
        let name = read.name;
        let (what, kind) = if matches!(read.atom, Atom::Since(..)) { ("time", 'T') } else { ("text", 'W') };
        let (names, inner) = (pat.capture_names(), format!(".{name}"));
        let how = if let Some(group) = names.iter().find_map(|saved| saved.strip_suffix(inner.as_str())) {
            format!("the name saved inside {group} is {group}.{name}")
        } else if pat.saves_in_group(name) {
            format!("::{name} keeps a name only until its bracket group ends, and :{name} for the rest of the match")
        } else {
            let or = match read.atom {
                Atom::Magnitude(_) | Atom::KindMag(..) => ", or name a context: window, phase, regime, echo or enclosing",
                _ if written.starts_with('=') => "; for the character, write \"=\"",
                _ => "",
            };
            format!("save one with :{name}, as in \\{kind}:{name}{or}")
        };
        ParseError { pos: start, msg: format!("no {what} is saved as {name} before {written}; {how}") }
    }

    /// Consume a trailing `?` marking the quantifier just read as lazy.
    ///
    /// `??` is therefore an optional that prefers to match nothing, which is
    /// what the same spelling means in every regex dialect.
    fn lean(&mut self) -> Greed {
        if self.peek() == Some(b'?') {
            self.bump();
            Greed::Lazy
        } else {
            Greed::Greedy
        }
    }

    /// Whether a trailing `+` marks the quantifier just read as possessive.
    ///
    /// A possessive quantifier is its greedy form with the other lengths
    /// discarded, so it is read here and wrapped in [`Pattern::Atomic`]
    /// rather than carried as a third [`Greed`]. Nothing skips whitespace
    /// first, so `\W+ +` is a plus followed by a punctuation literal, not a
    /// possessive one.
    fn possessive(&mut self) -> bool {
        if self.peek() == Some(b'+') {
            self.bump();
            true
        } else {
            false
        }
    }

    /// Whether the `{...}` at the cursor is a predicate rather than a repeat
    /// count: a repeat holds only digits, a comma and spaces. Does not consume
    /// input.
    fn peek_is_kind_predicate(&self) -> bool {
        let mut j = self.i + 1;
        while j < self.s.len() && self.s[j] != b'}' {
            if !(self.s[j].is_ascii_digit() || self.s[j] == b',' || self.s[j] == b' ') {
                return true;
            }
            j += 1;
        }
        false
    }

    /// Moves from the start of a condition to the `}` that closes it. A `}` in a
    /// text in quotes, as in `{text:"a}"}`, does not close it.
    fn skip_condition(&mut self) -> Result<(), ParseError> {
        let mut quoted = crate::typed::QuotedText::default();
        while let Some(b) = self.peek() {
            if !quoted.takes(b) && b == b'}' {
                return Ok(());
            }
            self.bump();
        }
        Err(self.err(if quoted.open {
            "expected '\"' to close the text in the condition; for a text of one quote, write \"\\\"\""
        } else {
            "expected '}' to close the condition"
        }))
    }

    /// Consume a `{...}` predicate body on a kind atom (the cursor is at `{`).
    ///
    /// `mag` names the magnitude axis (`\N{mag>3}`), as does a signed
    /// threshold, which is relative to a context (`\N{>+1}`, `\N{<-1:k}`); a
    /// Number token is never negative, so a sign after the operator can mean
    /// nothing else. Every other body is a typed value predicate, read in the
    /// kind's own units by [`crate::typed::TypedPred::parse`].
    fn parse_kind_predicate(&mut self, kind: TokenKind) -> Result<Pattern, ParseError> {
        self.expect(b'{')?;
        let start = self.i;
        self.skip_condition()?;
        let raw = &self.s[start..self.i];
        self.bump();
        let body = String::from_utf8_lossy(raw).into_owned();
        let trimmed = body.trim();
        let after_op = trimmed.trim_start_matches(['>', '<', '=']).trim_start();
        // A sample's value and an atom's are signed, so a sign after the
        // operator is a value (`\{sample}{<-2000}`, `\{atom}{>-8}`) and only
        // `mag` names the magnitude.
        let signed_is_relative = !matches!(kind, TokenKind::Sample(_) | TokenKind::Atom(_));
        let magnitude = trimmed.starts_with("mag")
            || (signed_is_relative && trimmed.starts_with(['>', '<']) && after_op.starts_with(['+', '-']));
        // `\T{>+1h:t}`: this instant read against the one in the register,
        // which is the last instant bound to it. A written instant carries
        // colons of its own, so only a signed duration reads this way.
        if kind == TokenKind::Timestamp
            && trimmed.starts_with(['>', '<'])
            && after_op.starts_with(['+', '-'])
            && let Some((body, reg)) = trimmed.rsplit_once(':')
        {
            return Self::since_atom(body, reg).map_err(|m| ParseError { pos: start, msg: m });
        }
        if magnitude {
            let pred = Self::magnitude_pred(raw).map_err(|m| self.err(&m))?;
            return Ok(Pattern::Atom(Atom::KindMag(kind, pred)));
        }
        match crate::typed::TypedPred::parse_in(kind, trimmed, self.shapes) {
            Ok(pred) => Ok(Pattern::Atom(Atom::KindPred(kind, pred))),
            // The reference kind shares its name with the xml cut's reference
            // role, whose fold is read on the role's anchor.
            Err(msg) if kind == TokenKind::Json(crate::json::ValueKind::Reference) && crate::typed::TypedPred::parse_unit(crate::supertoken::Role::Reference, trimmed, self.shapes).is_ok() => Err(ParseError {
                pos: start,
                msg: format!("{msg}; \\{{reference}} is the reference token, and a reference unit's fold is read on its anchor, @super:reference{{{trimmed}}}"),
            }),
            Err(msg) => Err(ParseError { pos: start, msg }),
        }
    }

    /// The kind a `{...}` body after a class is read as, where the class is
    /// one that takes a body: the quantity kind for a class holding only
    /// kinds a quantity predicate reads (the quantity, byte-size, duration
    /// and percentage kinds and declared or library kinds), a sample kind
    /// for a class holding only sample forms and a value kind for one
    /// holding only a mesh file's value forms; each with no intersection,
    /// subtraction or negation.
    fn class_predicate_kind(c: &crate::ast::TokenClass) -> Option<TokenKind> {
        if c.negated || !c.all.is_empty() || !c.none.is_empty() || c.any.is_empty() {
            return None;
        }
        let quantity = c.any.iter().all(|m| {
            matches!(
                m,
                Atom::Kind(
                    TokenKind::Quantity | TokenKind::ByteSize | TokenKind::Duration | TokenKind::Percent | TokenKind::Custom(_)
                )
            )
        });
        if quantity {
            return Some(TokenKind::Quantity);
        }
        let sample = c.any.iter().all(|m| matches!(m, Atom::Kind(TokenKind::Sample(_))));
        if sample {
            return Some(TokenKind::Sample(crate::samples::SampleForm::S16LE));
        }
        let value = c.any.iter().all(|m| matches!(m, Atom::Kind(TokenKind::Value(_))));
        if value {
            return Some(TokenKind::Value(crate::samples::SampleForm::S16LE));
        }
        let pixel = c.any.iter().all(|m| matches!(m, Atom::Kind(TokenKind::Pixel(_))));
        if pixel {
            return Some(TokenKind::Pixel(crate::pixels::PixelForm::RGB8));
        }
        let atom = c.any.iter().all(|m| matches!(m, Atom::Kind(TokenKind::Atom(_))));
        if atom {
            return Some(TokenKind::Atom(crate::bits::AtomForm::of(32, true)));
        }
        let instruction = c.any.iter().all(|m| matches!(m, Atom::Kind(TokenKind::Instruction(_))));
        if instruction {
            return Some(TokenKind::Instruction(crate::instructions::Class::Call));
        }
        // A predicate on `\{event}` is read as a note's, whose fields are
        // the ones every event shares and a note's own.
        let event = c.any.iter().all(|m| matches!(m, Atom::Kind(TokenKind::Event(_))));
        if event {
            return Some(TokenKind::Event(crate::events::Class::NoteOn));
        }
        let numeric_cell = c.any.iter().all(|m| matches!(m, Atom::Kind(TokenKind::Cell(crate::rows::Storage::Integer | crate::rows::Storage::Real))));
        numeric_cell.then_some(TokenKind::Cell(crate::rows::Storage::Integer))
    }

    /// The `{...}` after a class that takes one: parsed as a predicate on
    /// `read_as`, then placed on every member kind of the class.
    fn parse_class_predicate(
        &mut self,
        mut class: Box<crate::ast::TokenClass>,
        read_as: TokenKind,
    ) -> Result<Pattern, ParseError> {
        let on_kind = self.parse_kind_predicate(read_as)?;
        for member in &mut class.any {
            let Atom::Kind(k) = *member else {
                continue;
            };
            *member = match &on_kind {
                Pattern::Atom(Atom::KindPred(_, pred)) => Atom::KindPred(k, pred.clone()),
                Pattern::Atom(Atom::KindMag(_, mag)) => Atom::KindMag(k, mag.clone()),
                _ => continue,
            };
        }
        Ok(Pattern::Atom(Atom::Class(class)))
    }

    /// The class `\{sample}` names: a sample of every form the samples cut
    /// makes.
    fn sample_class() -> crate::ast::TokenClass {
        let any = crate::samples::SampleForm::ALL.iter().map(|&form| Atom::Kind(TokenKind::Sample(form))).collect();
        crate::ast::TokenClass { any, all: Vec::new(), none: Vec::new(), negated: false }
    }

    /// The class `\{value}` names: a value a mesh file writes as a binary
    /// number, of every form the mesh cut makes.
    fn value_class() -> crate::ast::TokenClass {
        let any = crate::samples::SampleForm::ALL.iter().map(|&form| Atom::Kind(TokenKind::Value(form))).collect();
        crate::ast::TokenClass { any, all: Vec::new(), none: Vec::new(), negated: false }
    }

    /// The class `\{pixel}` names: a pixel of every form the pixels cut
    /// makes.
    fn pixel_class() -> crate::ast::TokenClass {
        let any = crate::pixels::PixelForm::ALL.iter().map(|&form| Atom::Kind(TokenKind::Pixel(form))).collect();
        crate::ast::TokenClass { any, all: Vec::new(), none: Vec::new(), negated: false }
    }

    /// The class `\{atom}` names: an atom of every form the bits cut makes.
    fn atom_class() -> crate::ast::TokenClass {
        let any = crate::bits::AtomForm::ALL.iter().map(|&form| Atom::Kind(TokenKind::Atom(form))).collect();
        crate::ast::TokenClass { any, all: Vec::new(), none: Vec::new(), negated: false }
    }

    /// The class `\{instruction}` names: an instruction of every class the
    /// instructions cut makes.
    fn instruction_class() -> crate::ast::TokenClass {
        let any = crate::instructions::Class::ALL.iter().map(|&class| Atom::Kind(TokenKind::Instruction(class))).collect();
        crate::ast::TokenClass { any, all: Vec::new(), none: Vec::new(), negated: false }
    }

    /// The class `\{event}` names: an event of every class the events cut
    /// makes.
    fn event_class() -> crate::ast::TokenClass {
        let any = crate::events::Class::ALL.iter().map(|&class| Atom::Kind(TokenKind::Event(class))).collect();
        crate::ast::TokenClass { any, all: Vec::new(), none: Vec::new(), negated: false }
    }

    /// The class `\{null}` names: a database row's `NULL` cell, and a JSON
    /// text's `null`.
    fn null_class() -> crate::ast::TokenClass {
        let any = vec![
            Atom::Kind(TokenKind::Cell(crate::rows::Storage::Null)),
            Atom::Kind(TokenKind::Json(crate::json::ValueKind::Null)),
        ];
        crate::ast::TokenClass { any, all: Vec::new(), none: Vec::new(), negated: false }
    }

    /// The class `\{invalid}` names: bytes that do not decode as an
    /// instruction of a code section, and bytes that do not decode as an event
    /// of a MIDI stream.
    fn invalid_class() -> crate::ast::TokenClass {
        let any = vec![
            Atom::Kind(TokenKind::Instruction(crate::instructions::Class::Invalid)),
            Atom::Kind(TokenKind::Event(crate::events::Class::Invalid)),
        ];
        crate::ast::TokenClass { any, all: Vec::new(), none: Vec::new(), negated: false }
    }

    /// The class `\{qty}` names: every kind a quantity predicate reads - the
    /// quantity, byte-size, duration and percentage kinds, and each unit kind
    /// the library reads from the context, or the declaration shadowing it.
    fn quantity_class(&self) -> crate::ast::TokenClass {
        let mut any = vec![
            Atom::Kind(TokenKind::Quantity),
            Atom::Kind(TokenKind::ByteSize),
            Atom::Kind(TokenKind::Duration),
            Atom::Kind(TokenKind::Percent),
        ];
        for name in crate::library::context_kind_names() {
            let id = match self.shapes.id_of(name) {
                Some(id) => Some(id),
                None if self.shapes.consults_library() => crate::library::id_of(name),
                None => None,
            };
            if let Some(id) = id {
                any.push(Atom::Kind(TokenKind::Custom(id)));
            }
        }
        crate::ast::TokenClass { any, all: Vec::new(), none: Vec::new(), negated: false }
    }

    /// The atom `\T{>+1h:t}` writes: an ordering, a signed duration and the
    /// register from whose instant it is measured.
    fn since_atom(body: &str, reg: &str) -> Result<Pattern, String> {
        use crate::ast::{Cmp, Signed};
        let body = body.trim();
        let (op, rest) = if let Some(r) = body.strip_prefix(">=") {
            (Cmp::Ge, r)
        } else if let Some(r) = body.strip_prefix("<=") {
            (Cmp::Le, r)
        } else if let Some(r) = body.strip_prefix('>') {
            (Cmp::Gt, r)
        } else if let Some(r) = body.strip_prefix('<') {
            (Cmp::Lt, r)
        } else {
            return Err("a stream-relative instant needs an ordering: \\T{>+1h:t}".to_string());
        };
        let rest = rest.trim();
        let (negative, mag) = match rest.strip_prefix('-') {
            Some(m) => (true, m),
            None => (false, rest.strip_prefix('+').unwrap_or(rest)),
        };
        let Some(nanos) = crate::typed::parse_duration(mag) else {
            return Err(format!("{mag:?} is not a duration; write the unit: 500ms, 2s, 1h30m"));
        };
        if !is_saved_name(reg) {
            return Err(format!("'{reg}' is no saved name; a name has only letters, digits and underscores"));
        }
        Ok(Pattern::Atom(Atom::Since(op, Signed { negative, nanos }, reg.to_string())))
    }

    fn parse_repeat(&mut self, inner: Pattern) -> Result<Pattern, ParseError> {
        // Consumes `{m}`, `{m,}`, or `{m,n}`.
        let open = self.i;
        self.bump(); // '{'
        if !self.peek().is_some_and(|c| c.is_ascii_digit()) {
            return Err(self.err("expected a number after '{', as in {2} or {2,5}; for the character, write \"{\""));
        }
        let m = self.parse_number()?;
        let n = if self.peek() == Some(b',') {
            self.bump();
            if self.peek() == Some(b'}') {
                None
            } else {
                Some(self.parse_number()?)
            }
        } else {
            Some(m)
        };
        if self.peek() != Some(b'}') {
            return Err(self.err("expected '}' after a count, as in {2} or {2,5}"));
        }
        if let Some(n) = n.filter(|&n| n < m) {
            self.i = open;
            return Err(self.err(&crate::bytepat::count_out_of_order(m, n)));
        }
        self.bump();
        let g = self.lean();
        Ok(Pattern::Repeat(inner.boxed(), m, n, g))
    }

    fn parse_atom(&mut self) -> Result<Pattern, ParseError> {
        self.skip_spaces();
        match self.peek() {
            Some(b'\\') => {
                self.bump();
                let c = self.bump_char().ok_or_else(|| self.err(crate::bytepat::LONE_BACKSLASH))?;
                self.atom_from_escape(c)
            }
            Some(b'.') => {
                let before = self.i.checked_sub(1).and_then(|k| self.s.get(k));
                let after = self.s.get(self.i + 1);
                if [before, after].iter().all(|b| b.is_some_and(u8::is_ascii_alphanumeric)) {
                    self.bare_words += 1;
                }
                self.bump();
                Ok(Pattern::Atom(Atom::Any))
            }
            Some(b'(') => {
                self.bump();
                // `(?orbit:G P)` scopes a symmetry group over P; a bare `(P)`
                // is a logical group.
                if self.peek() == Some(b'?') {
                    return self.parse_modifier_group();
                }
                let inner = self.parse_alt()?;
                self.expect(b')')?;
                // `(A B C)~k`: a run of tokens within `k` token edits of the
                // group's atoms. The count is always written, as it is after
                // a literal, and a `~` before anything but a digit opens the
                // assertion that follows the group.
                if self.peek() == Some(b'~') && self.s.get(self.i + 1).is_some_and(u8::is_ascii_digit) {
                    self.bump();
                    let k = self.parse_number()?;
                    let k = u8::try_from(k)
                        .map_err(|e| self.err(&format!("an edit count fits one byte: {e}")))?;
                    return self.edit_group(inner, k);
                }
                Ok(inner)
            }
            Some(b'"') => {
                let at = self.i;
                let lit = self.read_quoted()?;
                self.literal_atom(&lit, at)
            }
            Some(b'=') => {
                self.bump();
                let first = self.parse_name()?;
                // `=editk x`: a later token within `k` edits of the bound
                // one. Read as a rung only when a register name follows, as
                // the groups and relations below are.
                if let Some(digits) = first.strip_prefix("edit")
                    && !digits.is_empty()
                    && digits.bytes().all(|b| b.is_ascii_digit())
                {
                    let save = self.i;
                    self.skip_spaces();
                    if matches!(self.peek(), Some(c) if c == b'_' || c.is_ascii_alphabetic()) {
                        let name = self.parse_name()?;
                        let k = digits
                            .parse::<u8>()
                            .map_err(|e| self.err(&format!("an edit count fits one byte: {e}")))?;
                        return Ok(Pattern::Atom(Atom::RegisterWithin(
                            name,
                            k,
                            crate::orbit::OrbitGroup::Identity,
                        )));
                    }
                    self.i = save;
                }
                // `=kin x` / `=kin:byte x` / `=kin:super x`: the token and the
                // bound span's unit share a type or a placed gravity class in
                // the input's pair field. As with the relations below, only a
                // register name after it makes it one, so `=kin` alone is a
                // register named kin.
                if first == "kin" {
                    let save = self.i;
                    let grain = self.gravity_grain()?;
                    self.skip_spaces();
                    if matches!(self.peek(), Some(c) if c == b'_' || c.is_ascii_alphabetic()) {
                        let name = self.parse_name()?;
                        return Ok(Pattern::Atom(Atom::RegisterKin(name, grain)));
                    }
                    self.i = save;
                }
                // `=subnet/24 x` / `=domain x` / `=day x`: the bound span and
                // the token compared through a typed relation. Only a
                // register name after the keyword makes it one, so a register
                // literally named `domain` still works as `=domain` on its
                // own.
                //
                // Read before the orbit groups because every relation is also
                // a rung of the same name, and the two differ over a
                // timestamp that writes no year: the relation does not count
                // the missing year as a difference from a written one, and the
                // rung, which is a key, cannot do that and stay an
                // equivalence. What the
                // author wrote after `=` is a relation, so it is read as one.
                if let Some(mut relation) = crate::typed::Relation::parse(&first) {
                    let save = self.i;
                    if self.peek() == Some(b'/') {
                        self.bump();
                        let bits = self.parse_number()?;
                        if bits > 128 {
                            return Err(self.err("a prefix length is at most 128"));
                        }
                        relation = relation.with_prefix(bits as u8).ok_or_else(|| {
                            self.err("only =subnet takes a prefix length after a slash")
                        })?;
                    }
                    self.skip_spaces();
                    if matches!(self.peek(), Some(c) if c == b'_' || c.is_ascii_alphabetic()) {
                        let name = self.parse_name()?;
                        return Ok(Pattern::Atom(Atom::RegisterRelated(name, relation)));
                    }
                    self.i = save;
                }
                // `=shape x` / `=case x` / `=notation x`: compare the bound
                // span under an orbit group instead of byte-for-byte, so the
                // reference matches every token in the bound token's orbit.
                // Plain `=x` is exact equality (the Identity orbit), or the
                // rung of the scope it is in. `=case/ascii x` names, after a
                // slash, the width at which the case rung folds.
                if let Some(mut group) = crate::orbit::OrbitGroup::parse(&first) {
                    let save = self.i;
                    if first == "case" && self.peek() == Some(b'/') {
                        self.bump();
                        group = self.case_width()?;
                    }
                    self.skip_spaces();
                    if matches!(self.peek(), Some(c) if c == b'_' || c.is_ascii_alphabetic()) {
                        let name = self.parse_name()?;
                        return Ok(Pattern::Atom(Atom::RegisterEq(name, group)));
                    }
                    self.i = save;
                }
                // A plain `=x` inside a scope compares at the scope's rung:
                // the author named no comparison of their own, so the one the
                // scope names is the one they wrote.
                Ok(Pattern::Atom(Atom::RegisterEq(
                    first,
                    self.orbit.unwrap_or(crate::orbit::OrbitGroup::Identity),
                )))
            }
            Some(b'~') => {
                self.bump();
                self.parse_assertion(false)
            }
            Some(b'!') => {
                // `!~"lit"`: a negative content guard - the forward window
                // must not contain `lit`. The `!` requires a `~` after it.
                self.bump();
                if self.peek() != Some(b'~') {
                    return Err(self.err("expected '~' after '!' for a negative assertion"));
                }
                self.bump();
                self.parse_assertion(true)
            }
            Some(b'`') => {
                self.bump();
                let start = self.i;
                while !matches!(self.peek(), None | Some(b'`')) {
                    self.bump();
                }
                if self.peek() != Some(b'`') {
                    return Err(self.err("expected '`' to close the regular expression"));
                }
                let raw = &self.s[start..self.i];
                self.bump();
                // The byte-pattern's groups nest on the stack the groups
                // around it already take, so they count toward one limit.
                match crate::bytepat::parse_within(raw, crate::bytepat::Mode::Token, self.depth, self.limit) {
                    Ok(bp) if bp.binds() => Ok(Pattern::Atom(Atom::BoundBytes(Box::new(crate::byte_search::BoundBytes::new(bp, self.reading.empty))))),
                    Ok(bp) => Ok(Pattern::Atom(Atom::BytePattern(bp))),
                    Err(msg) => Err(self.err(&msg)),
                }
            }
            Some(b'[') => {
                self.bump();
                self.parse_class()
            }
            Some(b'#') => {
                // `#"W(W,W)"` is a silhouette: match by structural form
                // regardless of content. Each template letter is a token
                // class (`W` word, `N` number, `Q` quoted, `.` any, plus the
                // typed-atom letters), each other character a literal. A bare
                // `#` not followed by a quote is a literal `#`.
                self.bump();
                if self.peek() == Some(b'"') {
                    let tmpl = self.read_quoted()?;
                    self.expand_silhouette(&tmpl)
                } else {
                    Ok(Pattern::Atom(Atom::literal("#")))
                }
            }
            Some(b'@') => {
                self.bump();
                // `@` then a digit is a field anchor; `@` then a letter
                // is a cross-language structural lens.
                if matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                    let k = self.parse_number()?;
                    // `@k` anchors the following atom or group to the k-th
                    // comma-delimited field. Use a group for multi-atom
                    // fields: `@3 (\W \W)`.
                    let inner = self.parse_atom()?;
                    Ok(Pattern::Field(k, inner.boxed()))
                } else {
                    self.parse_lens()
                }
            }
            // Positional anchors, spelled as regex spells them. They
            // constrain where a token is rather than what it is, which is
            // the axis the `@` property anchors do not cover.
            Some(b'^') => {
                self.bump();
                Ok(Pattern::Anchor(AnchorKind::LineStart))
            }
            Some(b'$') => {
                self.bump();
                Ok(Pattern::Anchor(AnchorKind::LineEnd))
            }
            // A word without quotes is the same text in quotes.
            Some(_) => {
                let at = self.i;
                let word = self.read_word();
                if !word.is_empty() {
                    return self.literal_atom(&word, at);
                }
                match self.bump_char() {
                    Some(c) => Ok(Pattern::Atom(Atom::literal(&c.to_string()))),
                    None => Err(self.err("expected a pattern atom; no character starts at this byte")),
                }
            }
            None => Err(self.err("expected a pattern atom")),
        }
    }

    /// The atom of a literal, which starts at `at` and whose text is already
    /// read: the token equal to it, or the tokens that it is where it is
    /// several; and for `"lit"~k` a token within `k` edits of it. The count is
    /// always written; a `~` before anything but a digit opens the assertion
    /// that follows the literal.
    ///
    /// Spaces at the start or the end of the text are a part of the match, as
    /// the spaces inside it are.
    fn literal_atom(&mut self, text: &str, at: usize) -> Result<Pattern, ParseError> {
        use crate::orbit::OrbitGroup;
        let refused = |msg: &str| Err(ParseError { pos: at, msg: msg.to_string() });
        if text.is_empty() {
            return refused("a text in quotes needs a character; write \"\\\"\\\"\" for two quotation marks");
        }
        // A declared shape can cut a text into more tokens. The shipped library
        // is read with its own set, and its texts are words and symbols.
        let lexed = |shapes: &crate::custom::ShapeSet| crate::lexer::lex_with_shapes_as::<crate::lexer::Standard>(text.as_bytes(), shapes);
        let declares = self.shapes.consults_library();
        let tokens = if declares && !self.shapes.shapes().is_empty() {
            lexed(&self.shapes.without_kinds())
        } else {
            crate::lexer::lex(text.as_bytes())
        };
        let ends = tokens.iter().position(Token::is_significant).zip(tokens.iter().rposition(Token::is_significant));
        let Some((first, last)) = ends else { return self.exact_spaces(text, at) };
        let (start, stop) = (tokens[first].start(), tokens[last].end());
        let one = first == last;
        if self.peek() == Some(b'~') && self.s.get(self.i + 1).is_some_and(u8::is_ascii_digit) {
            // A declared kind can join the tokens of the text into one.
            let joined = || declares && !self.shapes.pattern_kinds().is_empty() && lexed(self.shapes).len() == 1;
            if (!one || stop - start < text.len()) && !joined() {
                return refused(
                    "a text with a space or of several tokens takes no ~ with a number; put its tokens in a group, as in (\"disk\" \"full\")~1",
                );
            }
            self.bump();
            let k = self.parse_number()?;
            let k = u8::try_from(k).map_err(|e| self.err(&format!("an edit count fits one byte: {e}")))?;
            return Ok(Pattern::Atom(Atom::LiteralWithin(text.to_string(), k, OrbitGroup::Identity)));
        }
        let words = text[start..stop].to_string();
        // A text in single quotes is several tokens after a letter, as in
        // `b'abc'`. A double quote starts a string after any character.
        let words = Pattern::Atom(if one && !(tokens[first].kind == TokenKind::Quoted && words.starts_with('\'')) {
            Atom::Literal(words, OrbitGroup::Identity)
        } else {
            Atom::Text(words, OrbitGroup::Identity)
        });
        if stop - start == text.len() {
            return Ok(words);
        }
        let mut parts = Vec::with_capacity(3);
        if start > 0 {
            parts.push(self.exact_spaces(&text[..start], at)?);
        }
        parts.push(words);
        if stop < text.len() {
            parts.push(self.exact_spaces(&text[stop..], at)?);
        }
        Ok(Pattern::Concat(parts))
    }

    /// The atom of the spaces in a literal that starts at `at`: whole tokens of
    /// spaces that are `spaces`, so two spaces are not one.
    fn exact_spaces(&self, spaces: &str, at: usize) -> Result<Pattern, ParseError> {
        crate::byte_search::ByteSpan::parse(spaces, self.depth, self.limit, self.reading.swap_greed, self.reading.empty, false)
            .map(Pattern::ByteSpan)
            .map_err(|(_in_the_spaces, msg)| ParseError { pos: at, msg })
    }

    /// The word at the cursor, as the lexer reads one: letters of any script,
    /// digits and underscores. Empty where another character is there.
    fn read_word(&mut self) -> String {
        let mut word = String::new();
        while let Some((c, width)) = crate::bytepat::next_char(self.s, self.i)
            && (c == '_' || c.is_ascii_alphanumeric() || (!c.is_ascii() && c.is_alphabetic()))
        {
            word.push(c);
            self.i += width;
        }
        if word.chars().nth(1).is_some() {
            self.bare_words += 1;
        }
        word
    }

    /// Expand a silhouette template (`#"W(W,W)"`) into a token sequence.
    /// A template letter that names a token class becomes that kind atom, `.`
    /// becomes any-token, and every other character becomes a literal of that
    /// character (so `(`, `,`, `)` match the punctuation they draw). Spaces in
    /// the template are insignificant separators. The result matches a span by
    /// its structural silhouette, whatever the identifiers or values are.
    fn expand_silhouette(&self, tmpl: &str) -> Result<Pattern, ParseError> {
        let mut items: Vec<Pattern> = Vec::new();
        for c in tmpl.chars() {
            if c == ' ' {
                continue;
            }
            let atom = match c {
                'W' => Atom::Kind(TokenKind::Word),
                'N' => Atom::Kind(TokenKind::Number),
                'Q' => Atom::Kind(TokenKind::Quoted),
                'I' => Atom::Kind(TokenKind::Ip),
                'U' => Atom::Kind(TokenKind::Url),
                'E' => Atom::Kind(TokenKind::Email),
                'T' => Atom::Kind(TokenKind::Timestamp),
                'P' => Atom::Kind(TokenKind::Punct),
                'V' => Atom::Kind(TokenKind::Version),
                'A' => Atom::Kind(TokenKind::Mac),
                'H' => Atom::Kind(TokenKind::HexColor),
                'C' => Atom::Kind(TokenKind::Cidr),
                '.' => Atom::Any,
                other => Atom::literal(&other.to_string()),
            };
            items.push(Pattern::Atom(atom));
        }
        match items.len() {
            0 => Err(self.err("empty silhouette template")),
            1 => Ok(items.pop().unwrap()),
            _ => Ok(Pattern::Concat(items)),
        }
    }

    /// The atom a backslash and the character `c` after it spell.
    fn atom_from_escape(&mut self, c: char) -> Result<Pattern, ParseError> {
        let kind = match c {
            'N' => Some(TokenKind::Number),
            'W' => Some(TokenKind::Word),
            'Q' => Some(TokenKind::Quoted),
            'I' => Some(TokenKind::Ip),
            'U' => Some(TokenKind::Url),
            'E' => Some(TokenKind::Email),
            'T' => Some(TokenKind::Timestamp),
            'P' => Some(TokenKind::Punct),
            'S' => Some(TokenKind::Whitespace),
            'V' => Some(TokenKind::Version),
            'H' => Some(TokenKind::HexColor),
            'C' => Some(TokenKind::Cidr),
            'Z' => Some(TokenKind::ByteSize),
            '%' => Some(TokenKind::Percent),
            '$' => Some(TokenKind::Money),
            'D' => Some(TokenKind::HashDigest),
            'R' => Some(TokenKind::Duration),
            'L' => Some(TokenKind::Path),
            _ => None,
        };
        if let Some(k) = kind {
            return Ok(Pattern::Atom(Atom::Kind(k)));
        }
        match c {
            'B' => self.parse_balanced(),
            // The input anchors, spelled as regex spells them. `\A` names the
            // start of the stream; `^` stays the start of a line, which is the
            // reading line-oriented input wants and so keeps the plain glyph.
            // A MAC address is `\{mac}`.
            'A' => Ok(Pattern::Anchor(AnchorKind::InputStart)),
            'z' => Ok(Pattern::Anchor(AnchorKind::InputEnd)),
            // `\G` says where a match may begin, which is decided when the
            // scan picks its non-overlapping run rather than while matching
            // one. Anywhere but the head of the pattern it would be asking
            // whether an interior token is where the previous match ended,
            // and for a non-overlapping run that is never true, so the parser
            // refuses it there rather than accepting a construct that can
            // only fail.
            'G' => Ok(Pattern::Anchor(AnchorKind::Resume)),
            'K' => Ok(Pattern::Anchor(AnchorKind::ResetStart)),
            'd' => Ok(Pattern::Atom(Atom::Byte(ByteClass::Digit))),
            'w' => Ok(Pattern::Atom(Atom::Byte(ByteClass::Word))),
            's' => Ok(Pattern::Atom(Atom::Byte(ByteClass::Space))),
            'h' => Ok(Pattern::Atom(Atom::Byte(ByteClass::Hex))),
            'a' => Ok(Pattern::Atom(Atom::Byte(ByteClass::Alpha))),
            'u' => Ok(Pattern::Atom(Atom::Byte(ByteClass::Upper))),
            'l' => Ok(Pattern::Atom(Atom::Byte(ByteClass::Lower))),
            'F' => self.parse_spectral(),
            'M' => self.parse_magnitude(),
            '{' => self.parse_named_atom(),
            // Any other escaped character is a literal of that character.
            other => Ok(Pattern::Atom(Atom::literal(&other.to_string()))),
        }
    }

    /// Parse a `\{name}` named atom - the brace-delimited kind name (the opening
    /// brace is already consumed) mapped to its token kind. The named form is
    /// how atoms scale past the single-letter escapes: `\{jwt}`, `\{creditcard}`,
    /// and the letter atoms are also reachable by their full names (`\{ip}`).
    fn parse_named_atom(&mut self) -> Result<Pattern, ParseError> {
        if self.s[self.i..].starts_with(b"bytes:") {
            return self.parse_byte_span();
        }
        let start = self.i;
        let mut name = String::new();
        while self.peek().is_some_and(|b| b != b'}') {
            match self.bump_char() {
                Some(c) => name.push(c),
                None => return Err(self.err("a \\{name} holds a byte that starts no character")),
            }
        }
        if self.peek() != Some(b'}') {
            return Err(self.err("expected '}' to close the name, as in \\{ip}"));
        }
        self.bump();
        if let Some(k) = kind_by_name(&name) {
            return Ok(Pattern::Atom(Atom::Kind(k)));
        }
        if BUILT_IN_CLASSES.contains(&name.as_str()) {
            let class = match name.as_str() {
                "qty" => self.quantity_class(),
                "sample" => Self::sample_class(),
                "value" => Self::value_class(),
                "pixel" => Self::pixel_class(),
                "atom" => Self::atom_class(),
                "instruction" => Self::instruction_class(),
                "event" => Self::event_class(),
                listed => unreachable!("{listed} is in BUILT_IN_CLASSES and names no class"),
            };
            return Ok(Pattern::Atom(Atom::Class(Box::new(class))));
        }
        // A declaration first, then the shipped library, so a declaration
        // shadows an entry of its name; the library itself is parsed with a
        // set that does not consult it.
        if let Some(id) = self.shapes.id_of(&name) {
            return Ok(Pattern::Atom(Atom::Kind(TokenKind::Custom(id))));
        }
        if let Some(p) = self.shapes.let_of(&name) {
            return Ok(p.clone());
        }
        if self.shapes.consults_library() {
            if let Some(p) = crate::library::let_of(&name) {
                return Ok(p.clone());
            }
            if let Some(id) = crate::library::id_of(&name) {
                return Ok(Pattern::Atom(Atom::Kind(TokenKind::Custom(id))));
            }
        }
        // Bytes that do not decode, in a code section or an event stream.
        if name == "invalid" {
            return Ok(Pattern::Atom(Atom::Class(Box::new(Self::invalid_class()))));
        }
        // An instruction class by its name, `\{call}`, `\{ret}`, `\{jump}`,
        // `\{branch}`, `\{syscall}`, `\{nop}` and the rest, after the
        // declarations and the library so a declared name of its own keeps
        // its meaning.
        if let Some(class) = crate::instructions::Class::parse(&name) {
            return Ok(Pattern::Atom(Atom::Kind(TokenKind::Instruction(class))));
        }
        // An event class by its name, `\{note_on}`, `\{controller}`,
        // `\{tempo}`, `\{lyric}` and the rest.
        if let Some(class) = crate::events::Class::parse(&name) {
            return Ok(Pattern::Atom(Atom::Kind(TokenKind::Event(class))));
        }
        // `\{null}` is a class: a database row's NULL cell, and a JSON null.
        if name == "null" {
            return Ok(Pattern::Atom(Atom::Class(Box::new(Self::null_class()))));
        }
        // The cells of a database row by their storage class, `\{text}`,
        // `\{integer}`, `\{real}`, `\{blob}`, and the rowid that opens a
        // row, `\{rowid}`, after the declarations for the same reason.
        if let Some(storage) = crate::rows::Storage::parse(&name) {
            return Ok(Pattern::Atom(Atom::Kind(TokenKind::Cell(storage))));
        }
        if name == "rowid" {
            return Ok(Pattern::Atom(Atom::Kind(TokenKind::Rowid)));
        }
        // A supertoken role as a unit atom: `\{cell}`, `\{row}`, `\{wave}`,
        // `\{function}`, the whole unit as one step, with a body on its
        // fold and its value. The instruction class `call` is named first,
        // so the text role call is reached by `@super:call`.
        if let Some(role) = crate::supertoken::Role::parse(&name) {
            if role == crate::supertoken::Role::Patch {
                return Err(ParseError { pos: start, msg: "\\{patch} matches no token; a patch is read at a pixel, as @super:patch{...}".to_string() });
            }
            if self.peek() != Some(b'{') {
                return Ok(Pattern::Atom(Atom::Unit(role, crate::typed::TypedPred::unit_only(role))));
            }
            self.bump();
            let body_start = self.i;
            self.skip_condition()?;
            let body = String::from_utf8_lossy(&self.s[body_start..self.i]).into_owned();
            self.bump();
            return match crate::typed::TypedPred::parse_unit(role, body.trim(), self.shapes) {
                Ok(pred) => Ok(Pattern::Atom(Atom::Unit(role, pred))),
                Err(msg) => Err(ParseError { pos: body_start, msg: format!("\\{{{name}}}{{{}}}: {msg}", body.trim()) }),
            };
        }
        let end = match name.find(|c: char| !c.is_alphanumeric() && c != '_') {
            Some(end) => end,
            None => name.len(),
        };
        let why = match name.split_at(end) {
            (head, condition) if !head.is_empty() && condition.starts_with(['<', '>', '=', '!', '{']) => {
                format!("a condition has its own braces, as in \\{{{head}}}{{{}}}", condition.trim_start_matches('{'))
            }
            _ => match self.near_name(&name) {
                Some(near) => format!("did you mean \\{{{near}}}?"),
                None => "TREX has no kind or unit of this name, and nothing declares one".to_string(),
            },
        };
        Err(ParseError { pos: start, msg: format!("unknown name \\{{{name}}}; {why}") })
    }

    /// The first name a `\{name}` can have in this pattern that is one slip of
    /// the hand away from `written`.
    fn near_name(&self, written: &str) -> Option<&str> {
        let library = if self.shapes.consults_library() { crate::library::entries() } else { &[] };
        KIND_NAMES
            .iter()
            .map(|(known, _kind)| *known)
            .chain(BUILT_IN_CLASSES)
            .chain(self.shapes.shapes().iter().map(|shape| shape.name.as_str()))
            .chain(self.shapes.pattern_kinds().iter().map(|kind| kind.name.as_str()))
            .chain(self.shapes.lets().iter().map(|(known, _pattern)| known.as_str()))
            .chain(library.iter().map(|entry| entry.name))
            .chain(crate::instructions::Class::ALL.iter().map(|class| class.name()))
            .chain(crate::events::Class::ALL.iter().map(|class| class.name()))
            .chain(crate::supertoken::Role::ALL.iter().map(|role| role.label()))
            .find(|known| one_slip(written.as_bytes(), known.as_bytes()))
    }

    /// Parse a `\{bytes:PATTERN}` atom, the `\{` already consumed: a `}` in the
    /// pattern closes a `{` opened in it or is written `\}`, so the atom ends
    /// at the first `}` that does neither.
    fn parse_byte_span(&mut self) -> Result<Pattern, ParseError> {
        self.i += b"bytes:".len();
        let start = self.i;
        let mut open = 0usize;
        loop {
            match self.peek() {
                None => {
                    return Err(ParseError {
                        pos: start,
                        msg: "unterminated \\{bytes:...}; a } in the pattern closes a { opened in it or is written \\}".to_string(),
                    });
                }
                Some(b'}') if open == 0 => break,
                Some(b'\\') => {
                    self.bump();
                    self.bump();
                }
                Some(b'{') => {
                    open += 1;
                    self.bump();
                }
                Some(b'}') => {
                    open -= 1;
                    self.bump();
                }
                Some(_other) => {
                    self.bump();
                }
            }
        }
        if self.i == start {
            return Err(ParseError { pos: start, msg: "\\{bytes:} names no pattern; a span takes one between the colon and the }".to_string() });
        }
        let src = String::from_utf8_lossy(&self.s[start..self.i]).into_owned();
        self.bump();
        crate::byte_search::ByteSpan::parse(&src, self.depth, self.limit, self.reading.swap_greed, self.reading.empty, false)
            .map(Pattern::ByteSpan)
            .map_err(|(pos, msg)| ParseError { pos: start + pos, msg })
    }

    /// Parse `(?bytes:PATTERN)`, the `(?bytes` consumed: a byte leaf whose
    /// readings begin and end at any byte, inside a token as at its edges.
    ///
    /// The leaf ends at the first `)` before which its pattern parses. A `)`
    /// closing a group the pattern opened, or inside one of its
    /// classes, leaves the pattern before it unparsed, so it is read as the
    /// pattern's own; `\)` is a literal `)`.
    fn parse_byte_leaf(&mut self) -> Result<Pattern, ParseError> {
        self.expect(b':')?;
        let start = self.i;
        let mut refused = None;
        let mut at = start;
        while at < self.s.len() {
            match self.s[at] {
                b'\\' => at += 2,
                b')' if at == start => {
                    return Err(ParseError { pos: start, msg: "(?bytes:) names no pattern; a leaf takes one between the colon and the )".to_string() });
                }
                b')' => {
                    let src = String::from_utf8_lossy(&self.s[start..at]).into_owned();
                    match crate::byte_search::ByteSpan::parse(&src, self.depth, self.limit, self.reading.swap_greed, self.reading.empty, true) {
                        Ok(span) => {
                            self.i = at + 1;
                            return Ok(Pattern::ByteSpan(span));
                        }
                        Err((pos, msg)) => refused = Some(ParseError { pos: start + pos, msg }),
                    }
                    at += 1;
                }
                _byte => at += 1,
            }
        }
        match refused {
            Some(refusal) => Err(refusal),
            None => Err(ParseError { pos: start, msg: "unterminated (?bytes:...); the leaf ends at the first ) before which its pattern parses".to_string() }),
        }
    }

    /// Parse a spectral atom `\F{ <pred> }`: the token's pooled spectral
    /// signature read as a match condition.
    fn parse_spectral(&mut self) -> Result<Pattern, ParseError> {
        self.expect(b'{')?;
        let start = self.i;
        while !matches!(self.peek(), None | Some(b'}')) {
            self.bump();
        }
        if self.peek() != Some(b'}') {
            return Err(self.err("expected '}' to close \\F{"));
        }
        let raw = &self.s[start..self.i];
        self.bump(); // consume '}'
        let pred = Self::spectral_pred(raw).map_err(|m| self.err(&m))?;
        Ok(Pattern::Atom(Atom::Spectral(pred)))
    }

    /// Parse the body of a `\F{...}` predicate.
    fn spectral_pred(raw: &[u8]) -> Result<crate::ast::SpectralPred, String> {
        use crate::ast::{SpecTexture, SpectralPred};
        let s = std::str::from_utf8(raw)
            .map_err(|_| "spectral predicate is not UTF-8".to_string())?
            .trim();
        if let Some(rest) = s.strip_prefix("entropy") {
            let rest = rest.trim();
            let (ge, num) = if let Some(n) = rest.strip_prefix(">=").or_else(|| rest.strip_prefix('>')) {
                (true, n)
            } else if let Some(n) = rest.strip_prefix("<=").or_else(|| rest.strip_prefix('<')) {
                (false, n)
            } else {
                return Err("entropy needs a > or < threshold, e.g. entropy>0.8".to_string());
            };
            let v: f32 = num.trim().parse().map_err(|_| format!("bad entropy threshold {num:?}"))?;
            let pct = (v * 100.0).round().clamp(0.0, 100.0) as u8;
            return Ok(if ge { SpectralPred::EntropyGe(pct) } else { SpectralPred::EntropyLe(pct) });
        }
        if let Some(rest) = s.strip_prefix("period") {
            let n = rest.trim().trim_start_matches([':', '=']).trim();
            // Empty, `any`, or the named `line` period all match any strong
            // detected periodicity; a number requires that exact period.
            if n.is_empty() || n == "any" || n == "line" {
                return Ok(SpectralPred::PeriodAny);
            }
            let p: u16 = n.parse().map_err(|_| format!("bad period {n:?}"))?;
            return Ok(SpectralPred::PeriodEq(p));
        }
        if let Some(rest) = s.strip_prefix("texture:").or_else(|| s.strip_prefix("texture=")) {
            return match rest.trim() {
                "prose" => Ok(SpectralPred::Texture(SpecTexture::Prose)),
                "code" => Ok(SpectralPred::Texture(SpecTexture::Code)),
                "math" => Ok(SpectralPred::Texture(SpecTexture::Math)),
                "data" => Ok(SpectralPred::Texture(SpecTexture::Data)),
                other => Err(format!("unknown texture {other:?} (prose|code|math|data)")),
            };
        }
        if s == "onset" {
            return Ok(SpectralPred::Onset);
        }
        Err(format!("unknown spectral predicate {s:?} (entropy|period|texture|onset)"))
    }

    /// Parse a magnitude atom `\M{ <pred> }`: the token's order of magnitude
    /// read as a match condition. `\M{>6}` matches a token whose magnitude
    /// exceeds 6 (for a Number, a value over ~1e6; for any other token, a
    /// byte length over ~64). `mag` is an optional readability prefix, so
    /// `\M{mag>6}` is the same predicate.
    fn parse_magnitude(&mut self) -> Result<Pattern, ParseError> {
        self.expect(b'{')?;
        let start = self.i;
        while !matches!(self.peek(), None | Some(b'}')) {
            self.bump();
        }
        if self.peek() != Some(b'}') {
            return Err(self.err("expected '}' to close \\M{"));
        }
        let raw = &self.s[start..self.i];
        self.bump(); // consume '}'
        let pred = Self::magnitude_pred(raw).map_err(|m| self.err(&m))?;
        Ok(Pattern::Atom(Atom::Magnitude(pred)))
    }

    /// Parse the body of a `\M{...}` predicate.
    ///
    /// A signed threshold is relative: `>+1` is at least an order of magnitude
    /// above the context's mean, `>+2s` at least two standard deviations above
    /// it, `<-1` at least an order below, and `>=` and `<=` mean the same
    /// there. `:name` after it names the context - `window` (the
    /// default), `phase`, `regime`, `echo`, `enclosing`, or a register whose
    /// key's value history is the baseline.
    fn magnitude_pred(raw: &[u8]) -> Result<crate::ast::MagPred, String> {
        use crate::ast::{Delta, MagPred, Scope};
        let s = std::str::from_utf8(raw)
            .map_err(|e| format!("magnitude predicate is not UTF-8: {e}"))?
            .trim();
        // Optional `mag` readability prefix: `\M{mag>6}` == `\M{>6}`.
        let s = s.strip_prefix("mag").map_or(s, str::trim_start).trim();
        let (over, with_equal, num) = if let Some(n) = s.strip_prefix(">=") {
            (true, true, n)
        } else if let Some(n) = s.strip_prefix('>') {
            (true, false, n)
        } else if let Some(n) = s.strip_prefix("<=") {
            (false, true, n)
        } else if let Some(n) = s.strip_prefix('<') {
            (false, false, n)
        } else {
            return Err("magnitude needs a > or < threshold, e.g. \\M{>6}".to_string());
        };
        let num = num.trim();
        if num.starts_with('+') || num.starts_with('-') {
            let (body, scope) = match num.split_once(':') {
                Some((b, name)) => {
                    let name = name.trim();
                    if !is_saved_name(name) {
                        return Err(format!(
                            "'{name}' is no saved name and no context; the contexts are window, phase, regime, echo and enclosing"
                        ));
                    }
                    (b.trim(), Scope::parse(name))
                }
                None => (num, Scope::Window),
            };
            let (value, sigmas) = match body.strip_suffix('s') {
                Some(v) => (v.trim(), true),
                None => (body, false),
            };
            let v: f32 = value
                .parse()
                .map_err(|e| format!("bad relative magnitude threshold {body:?}: {e}"))?;
            let centi = (v * 100.0).round() as i32;
            let delta = if sigmas { Delta::Sigmas(centi) } else { Delta::Orders(centi) };
            return Ok(if over { MagPred::Above(scope, delta) } else { MagPred::Below(scope, delta) });
        }
        let v: f32 = num.parse().map_err(|e| format!("bad magnitude threshold {num:?}: {e}"))?;
        let centi = (v * 100.0).round() as i32;
        Ok(match (over, with_equal) {
            (true, false) => MagPred::Gt(centi),
            (true, true) => MagPred::Ge(centi),
            (false, false) => MagPred::Lt(centi),
            (false, true) => MagPred::Le(centi),
        })
    }

    /// `(A B C)~k` from the group already parsed: the elements as the atoms
    /// the walk aligns, each with the register it binds.
    ///
    /// The walk pairs one atom with one token, so every element has to be a
    /// single-token matcher; anything else is refused here, naming what the
    /// group takes, rather than read as something it is not. The count is
    /// less than the number of atoms, because at the atom count every atom can
    /// be deleted and the group would match a run that resembles none of them.
    fn edit_group(&mut self, inner: Pattern, k: u8) -> Result<Pattern, ParseError> {
        let parts: Vec<&Pattern> = match &inner {
            Pattern::Concat(v) => v.iter().collect(),
            one => vec![one],
        };
        let mut atoms = Vec::with_capacity(parts.len());
        for part in parts {
            let (bind, body) = match part {
                Pattern::Bind(name, scoped, p) => (Some((name.clone(), *scoped)), p.as_ref()),
                p => (None, p),
            };
            let atom = match body {
                Pattern::Atom(atom) if atom.max_tokens() == Some(1) => atom,
                _several_or_none => {
                    return Err(self.err(
                        "a group with ~k holds single-token atoms: a kind, a text of one token, a set, a \
                         condition or a regular expression between backticks, with or without a name; \
                         this one has an atom that can match several tokens or none",
                    ));
                }
            };
            atoms.push(crate::ast::EditAtom { atom: atom.clone(), bind });
        }
        if usize::from(k) >= atoms.len() {
            return Err(self.err(&format!(
                "~{k} over {} atom(s) matches a run that resembles none of them; the count \
                 must be less than the number of atoms",
                atoms.len()
            )));
        }
        Ok(Pattern::Within(atoms, k))
    }

    /// The case rung at the width named at the cursor, the slash of `case/`
    /// consumed: `ascii`, `full` or `lower`.
    fn case_width(&mut self) -> Result<crate::orbit::OrbitGroup, ParseError> {
        let start = self.i;
        while self.peek().is_some_and(|c| c == b'_' || c.is_ascii_alphanumeric()) {
            self.bump();
        }
        let width = String::from_utf8_lossy(&self.s[start..self.i]);
        match crate::orbit::CaseFold::parse(&width) {
            Some(fold) => Ok(crate::orbit::OrbitGroup::Case(fold)),
            None => Err(self.err(&format!(
                "the case rung folds at ascii, full or lower after a slash, and by simple case folding with no slash; {width:?} is none of them"
            ))),
        }
    }

    /// Parse `(?orbit:G P)`, the `(` consumed and the cursor on `?`.
    ///
    /// Every literal inside `P` is rewritten to compare under `G`, so the
    /// scope resolves entirely at parse time and neither engine carries a
    /// modifier stack. `(?orbit:case ...)` is what regex spells `(?i)`; the
    /// other rungs have no regex counterpart, which is the point of naming the
    /// axis rather than adding a flag per equivalence.
    fn parse_modifier_group(&mut self) -> Result<Pattern, ParseError> {
        self.bump();
        // `(?>P)` is the atomic group. It takes no name, so it is read before
        // the named modifiers.
        if self.peek() == Some(b'>') {
            self.bump();
            let inner = self.parse_alt()?;
            self.expect(b')')?;
            return Ok(Pattern::Atomic(inner.boxed()));
        }
        let name = self.parse_name()?;
        if name == "bytes" {
            return self.parse_byte_leaf();
        }
        if name != "orbit" {
            return Err(self.err(&format!(
                "unknown group modifier (?{name}...); the modifiers are `orbit` and `bytes`"
            )));
        }
        self.expect(b':')?;
        let group_name = self.parse_name()?;
        let Some(mut group) = crate::orbit::OrbitGroup::parse(&group_name) else {
            return Err(self.err(&format!("unknown orbit group {group_name:?}")));
        };
        // `case/ascii`: the width at which the case rung folds. `subnet/24`:
        // the prefix length at which the rung folds. Each is written as the
        // `=case/ascii x` and `=subnet/24 x` references write it.
        if self.peek() == Some(b'/') {
            self.bump();
            if group_name == "case" {
                group = self.case_width()?;
            } else {
                let bits = self.parse_number()?;
                if bits > 128 {
                    return Err(self.err("a prefix length is at most 128"));
                }
                group = group.with_prefix(bits as u8).ok_or_else(|| {
                    self.err("only the subnet rung takes a prefix length after a slash, and the case rung a width")
                })?;
            }
        }
        // One scope at a time. Nested, the outer one would rewrite the inner
        // one's literals on its way past and the inner rung would reach
        // nothing but the back-references, which is a pattern meaning neither
        // of the two things it is written to mean.
        if self.orbit.is_some() {
            return Err(self.err("an orbit scope cannot be nested inside another"));
        }
        self.orbit = Some(group);
        let inner = self.parse_alt();
        self.orbit = None;
        let mut inner = inner?;
        self.expect(b')')?;
        // These groups compare a text part by part, and the others read one
        // token as a value.
        use crate::orbit::OrbitGroup;
        let by_parts = matches!(group, OrbitGroup::Identity | OrbitGroup::Case(_) | OrbitGroup::Fold | OrbitGroup::Shape | OrbitGroup::Path);
        if !by_parts && inner.any_atom(&|a| matches!(a, Atom::Text(..))) {
            return Err(self.err(&format!(
                "(?orbit:{group_name} ...) compares one token with a text, and a text of several tokens is in it; write its tokens one by one"
            )));
        }
        set_orbit(&mut inner, group);
        Ok(inner)
    }

    /// Parse the comparison at the cursor, or `None` where no operator is
    /// there.
    fn parse_cmp(&mut self) -> Option<crate::ast::Cmp> {
        use crate::ast::Cmp;
        let two = |p: &mut Self, c| {
            p.bump();
            p.bump();
            Some(c)
        };
        match (self.peek(), self.s.get(self.i + 1)) {
            (Some(b'>'), Some(b'=')) => two(self, Cmp::Ge),
            (Some(b'<'), Some(b'=')) => two(self, Cmp::Le),
            (Some(b'!'), Some(b'=')) => two(self, Cmp::Ne),
            (Some(b'>'), _) => {
                self.bump();
                Some(Cmp::Gt)
            }
            (Some(b'<'), _) => {
                self.bump();
                Some(Cmp::Lt)
            }
            (Some(b'='), _) => {
                self.bump();
                Some(Cmp::Eq)
            }
            _ => None,
        }
    }

    /// Parse the body of `@echo`: a bare anchor is content that recurs at
    /// all, an operator and a number compare the occurrence count, and
    /// `:nth` and `:period` read the other two fields.
    /// `@novel` / `@echoed`, and with `:@name` after them the same reading
    /// against a second input: the token's content nowhere in it, or
    /// somewhere in it. A bare name ends at whitespace or a closing bracket;
    /// a quoted one may contain either.
    fn echo_anchor(&mut self, recurs: bool) -> Result<Pattern, ParseError> {
        if self.peek() != Some(b':') {
            return Ok(Pattern::Anchor(if recurs { AnchorKind::Echoed } else { AnchorKind::Novel }));
        }
        let at = self.i;
        self.bump();
        if self.peek() != Some(b'@') {
            return Err(ParseError {
                pos: at,
                msg: "a second input is named after the colon: @echoed:@other.log".to_string(),
            });
        }
        self.bump();
        let name = if self.peek() == Some(b'"') {
            self.read_quoted()?
        } else {
            let start = self.i;
            while matches!(self.peek(), Some(c) if !c.is_ascii_whitespace() && c != b')') {
                self.bump();
            }
            String::from_utf8_lossy(&self.s[start..self.i]).into_owned()
        };
        if name.is_empty() {
            return Err(self.err("a second input needs a name: @echoed:@other.log"));
        }
        let other = self.other_input(&name).map_err(|m| ParseError { pos: at, msg: m })?;
        Ok(Pattern::Anchor(AnchorKind::Joined {
            other,
            recurs,
            group: crate::orbit::OrbitGroup::Identity,
        }))
    }

    /// The second input `name` denotes: bytes the caller supplied under that
    /// name, else the file at that path, relative to the pattern file's
    /// directory when there is one; lexed once per parse however many
    /// anchors name it.
    fn other_input(
        &mut self,
        name: &str,
    ) -> Result<std::sync::Arc<crate::ast::OtherInput>, String> {
        use std::sync::Arc;
        if let Some(found) = self.others.get(name) {
            return Ok(Arc::clone(found));
        }
        let bytes: Vec<u8> = match self.inputs.iter().find(|(n, _)| *n == name) {
            Some((_, bytes)) => bytes.to_vec(),
            None => {
                let path = match self.shapes.base_dir() {
                    Some(dir) if std::path::Path::new(name).is_relative() => dir.join(name),
                    _ => std::path::PathBuf::from(name),
                };
                match std::fs::read(&path) {
                    Ok(b) => b,
                    Err(e) => {
                        return Err(format!(
                            "cannot read the second input {}: {e}",
                            path.display()
                        ));
                    }
                }
            }
        };
        let tokens = crate::lexer::lex(&bytes);
        let other = Arc::new(crate::ast::OtherInput { name: name.to_string(), bytes, tokens });
        self.others.insert(name.to_string(), Arc::clone(&other));
        Ok(other)
    }

    fn parse_echo_anchor(&mut self) -> Result<Pattern, ParseError> {
        use crate::ast::{AnchorKind, Cmp, EchoPred};
        use crate::orbit::OrbitGroup;
        let pred = if self.peek() == Some(b':') {
            self.bump();
            let name = self.parse_name()?;
            match name.as_str() {
                "nth" => {
                    let Some(op) = self.parse_cmp() else {
                        return Err(self.err("@echo:nth needs an operator, e.g. @echo:nth=3"));
                    };
                    let negative = self.peek() == Some(b'-');
                    if negative {
                        self.bump();
                    }
                    let k = self.parse_number()?;
                    if k == 0 {
                        return Err(self.err(
                            "@echo:nth counts from one, or from the last backward as -1; there is no zeroth occurrence",
                        ));
                    }
                    let k = i32::try_from(k)
                        .map_err(|e| self.err(&format!("an occurrence index fits four bytes: {e}")))?;
                    EchoPred::Nth(op, if negative { -k } else { k })
                }
                "period" => match self.parse_cmp() {
                    Some(op) => EchoPred::PeriodAt(op, self.parse_number()? as u32),
                    None => EchoPred::Period,
                },
                other => {
                    return Err(self.err(&format!(
                        "unknown echo reading {other:?} (use @echo, @echo>k, @echo:nth=k, @echo:period)"
                    )));
                }
            }
        } else {
            match self.parse_cmp() {
                Some(op) => EchoPred::Count(op, self.parse_number()? as u32),
                // A bare `@echo` is content that recurs at all, which is what
                // `@echoed` says.
                None => EchoPred::Count(Cmp::Ge, 2),
            }
        };
        Ok(Pattern::Anchor(AnchorKind::Echo(pred, OrbitGroup::Identity)))
    }

    /// Parse the body of an assertion, the leading `~` already consumed and
    /// `neg` saying whether a `!` preceded it.
    ///
    /// `~"lit"` stays the content guard: a presence question over the forward
    /// window that a prefilter can answer without a positional scan. `~(P)`,
    /// `~<(P)`, `~>k(P)` and `~#(P)` are the sub-pattern forms, positional and
    /// zero-width - `<` selecting the backward direction, `>k` a forward window
    /// of `k` significant tokens, `#` the balanced group opening at the
    /// position, whose extent the input decides rather than the pattern.
    fn parse_assertion(&mut self, neg: bool) -> Result<Pattern, ParseError> {
        if self.peek().is_some_and(|byte| byte.is_ascii_lowercase()) {
            return self.parse_time_assertion(neg);
        }
        let look = if self.peek() == Some(b'<') {
            self.bump();
            Look::Behind
        } else if self.peek() == Some(b'>') {
            self.bump();
            let window = self.parse_number()?;
            if window == 0 {
                return Err(self.err("a proximity window of zero tokens can never hold a match"));
            }
            let (at_least, at_most) = self.parse_count_range()?;
            if at_least > window {
                return Err(
                    self.err("a window cannot hold more occurrences than it holds tokens")
                );
            }
            Look::Within { window, at_least, at_most }
        } else if self.peek() == Some(b'#') {
            self.bump();
            let (at_least, at_most) = self.parse_count_range()?;
            Look::InGroup { at_least, at_most }
        } else {
            Look::Ahead
        };
        if self.peek() == Some(b'"') {
            match look {
                Look::Ahead => {
                    let lit = self.read_quoted()?;
                    return Ok(Pattern::Guard(lit, neg));
                }
                Look::Behind => {
                    return Err(self.err(
                        "a literal guard reads the forward window; use ~<(\"lit\") for a backward assertion",
                    ));
                }
                // A guard asks only whether the literal is anywhere ahead,
                // which is the question the window and the group were written
                // to narrow, so taking one here would answer a wider one under
                // the narrower spelling.
                Look::Within { .. } | Look::InGroup { .. } => {
                    return Err(self.err(
                        "a counted assertion takes a parenthesised sub-pattern; write ~>3{2}(\"lit\"), not ~>3{2}\"lit\"",
                    ));
                }
                Look::Time(_) => {
                    return Err(self.err("a time assertion takes a stream and a sub-pattern; write ~during(@talk.wav: P)"));
                }
            }
        }
        self.expect(b'(')?;
        let inner = self.parse_alt()?;
        self.expect(b')')?;
        // Looking behind tries each start in a window sized by the
        // sub-pattern's longest match, so an unbounded one has no window and
        // would scan the whole prefix at every position.
        if look == Look::Behind && crate::nfa::bounded_steps(&inner).is_none() {
            return Err(self.err(
                "a backward assertion needs a bounded sub-pattern; `*`, `+` and `{m,}` have no fixed length",
            ));
        }
        Ok(Pattern::Assert(inner.boxed(), neg, look))
    }

    /// Parse a time assertion after its `~`: a relation's name, an optional
    /// reach in braces (`{2s}` at most two seconds, `{<2s}` under two), and
    /// in parentheses the stream after `@`, a colon and the sub-pattern
    /// matched over that stream: `~during(@talk.wav: @super:silence)`. The
    /// stream is read now, as a join's second input is, and takes an offset
    /// and a zone in braces after its name: `@talk.vtt{offset=-1300ms}`,
    /// `@job.log{zone=+02:00}`.
    fn parse_time_assertion(&mut self, neg: bool) -> Result<Pattern, ParseError> {
        let mut name = String::new();
        while let Some(byte) = self.peek().filter(u8::is_ascii_lowercase) {
            name.push(char::from(byte));
            self.bump();
        }
        let Some(relation) = crate::timeline::TimeRelation::named(&name) else {
            let known: Vec<&str> = crate::timeline::TIME_RELATIONS.iter().map(|(_relation, written)| *written).collect();
            return Err(self.err(&format!("~{name} names no time relation; the relations are {}", known.join(", "))));
        };
        let (mut reach, mut strict) = (None, false);
        if self.peek() == Some(b'{') {
            self.bump();
            if self.peek() == Some(b'<') {
                self.bump();
                strict = true;
            }
            let mut written = String::new();
            while let Some(byte) = self.peek().filter(|&byte| byte != b'}') {
                written.push(char::from(byte));
                self.bump();
            }
            self.expect(b'}')?;
            reach = Some(crate::timeline::duration(&written).map_err(|why| self.err(&why))?);
        }
        if reach.is_some() && !matches!(relation, crate::timeline::TimeRelation::Before | crate::timeline::TimeRelation::After | crate::timeline::TimeRelation::Within) {
            return Err(self.err(&format!("~{name} takes no reach; before, after and within do")));
        }
        if relation == crate::timeline::TimeRelation::Within && reach.is_none() {
            return Err(self.err("~within needs its reach: ~within{1s}(@NAME: P)"));
        }
        self.expect(b'(')?;
        self.skip_spaces();
        if self.peek() != Some(b'@') {
            return Err(self.err("a time assertion names its stream after `@`: ~during(@talk.wav: P)"));
        }
        self.bump();
        let name = if self.peek() == Some(b'"') {
            self.read_quoted()?
        } else {
            let start = self.i;
            while matches!(self.peek(), Some(c) if !c.is_ascii_whitespace() && !matches!(c, b'{' | b':' | b')')) {
                self.bump();
            }
            String::from_utf8_lossy(&self.s[start..self.i]).into_owned()
        };
        if name.is_empty() {
            return Err(self.err("a stream needs a name: ~during(@talk.wav: P)"));
        }
        let (mut offset, mut tz_offset) = (None, None);
        if self.peek() == Some(b'{') {
            self.bump();
            loop {
                self.skip_spaces();
                let key = self.parse_name()?;
                self.expect(b'=')?;
                self.skip_spaces();
                let start = self.i;
                while matches!(self.peek(), Some(c) if c != b',' && c != b'}') {
                    self.bump();
                }
                let value = String::from_utf8_lossy(&self.s[start..self.i]).trim().to_string();
                match key.as_str() {
                    "offset" => offset = Some(crate::timeline::offset(&value).map_err(|why| self.err(&why))?),
                    "zone" => {
                        let Some(zone) = crate::typed::parse_tz_arg(&value) else {
                            return Err(self.err(&format!("a zone offset such as +02:00, -0530 or Z, not {value:?}")));
                        };
                        tz_offset = Some(zone);
                    }
                    other => return Err(self.err(&format!("a stream takes offset= and zone=, not {other}="))),
                }
                if self.peek() == Some(b',') {
                    self.bump();
                    continue;
                }
                self.expect(b'}')?;
                break;
            }
        }
        self.skip_spaces();
        self.expect(b':')?;
        self.skip_spaces();
        let inner = self.parse_alt()?;
        self.expect(b')')?;
        let bytes = self.stream_bytes(&name).map_err(|why| self.err(&why))?;
        let stream = std::sync::Arc::new(crate::timeline::TimeStream { name, bytes, offset, tz_offset });
        let look = crate::timeline::TimeLook::new(relation, stream, reach, strict);
        Ok(Pattern::Assert(inner.boxed(), neg, Look::Time(look)))
    }

    /// The bytes of the stream a time assertion names: bytes the caller
    /// supplied under that name, else the file at that path, relative to the
    /// pattern file's directory when there is one, as a join's second input
    /// is found; read whole and not lexed, since the assertion reads its own
    /// units from them.
    fn stream_bytes(&self, name: &str) -> Result<Vec<u8>, String> {
        if let Some((_name, bytes)) = self.inputs.iter().find(|(supplied, _bytes)| *supplied == name) {
            return Ok(bytes.to_vec());
        }
        let path = match self.shapes.base_dir() {
            Some(dir) if std::path::Path::new(name).is_relative() => dir.join(name),
            _ => std::path::PathBuf::from(name),
        };
        std::fs::read(&path).map_err(|e| format!("cannot read the stream {}: {e}", path.display()))
    }

    /// Read the `{m}`, `{m,}` or `{m,n}` that follows a counting assertion's
    /// selector: how many occurrences the region must hold. `{m}` is an exact
    /// count, `{m,}` a floor with no ceiling, `{m,n}` both ends.
    ///
    /// With no brace the assertion asks only whether there is any, which is one
    /// occurrence and no ceiling.
    fn parse_count_range(&mut self) -> Result<(usize, Option<usize>), ParseError> {
        if self.peek() != Some(b'{') {
            return Ok((1, None));
        }
        let open = self.i;
        self.bump();
        let lo = self.parse_number()?;
        let hi = if self.peek() == Some(b',') {
            self.bump();
            if self.peek() == Some(b'}') { None } else { Some(self.parse_number()?) }
        } else {
            Some(lo)
        };
        self.expect(b'}')?;
        if let Some(hi) = hi.filter(|&hi| hi < lo) {
            self.i = open;
            return Err(self.err(&crate::bytepat::count_out_of_order(lo, hi)));
        }
        Ok((lo, hi))
    }

    /// Parse a token class, the opening `[` already consumed.
    ///
    /// `[a b c]` unions, `[^a b]` complements, `[a && b]` intersects and
    /// `[a -- b]` subtracts. Members are ordinary single-token atoms, so a
    /// class composes with every atom the language already has. A union can
    /// also have texts of several tokens and units (`["->" ";"]`), which makes
    /// it a choice that takes the longest side. A literal hyphen or ampersand must
    /// be quoted (`["-"]`), since bare ones read as the operators. Union
    /// applies first, then the operators from left to right: `[a b && c]` is
    /// (a or b) and c, and `[a && b && c]` is read as `[[a && b] && c]`.
    fn parse_class(&mut self) -> Result<Pattern, ParseError> {
        let mut cls = crate::ast::TokenClass {
            any: Vec::new(),
            all: Vec::new(),
            none: Vec::new(),
            negated: false,
        };
        self.skip_spaces();
        if self.peek() == Some(b'^') {
            self.bump();
            cls.negated = true;
        }
        // The list to which the members being read belong; `&&` and `--`
        // move it.
        let mut target = 0u8;
        // The members that can be more than one token, and where the first of
        // them is.
        let mut longer: Vec<Pattern> = Vec::new();
        let mut first_longer = self.i;
        loop {
            self.skip_spaces();
            match self.peek() {
                None => return Err(self.err(crate::bytepat::OPEN_CLASS)),
                Some(b']') => {
                    self.bump();
                    break;
                }
                Some(b'&') if self.s.get(self.i + 1) == Some(&b'&') => {
                    self.bump();
                    self.bump();
                    Self::fold_class(&mut cls);
                    target = 1;
                    continue;
                }
                Some(b'-') if self.s.get(self.i + 1) == Some(&b'-') => {
                    self.bump();
                    self.bump();
                    Self::fold_class(&mut cls);
                    target = 2;
                    continue;
                }
                _ => {}
            }
            let at = self.i;
            let quoted = self.peek() == Some(b'"');
            let member = match self.parse_atom()? {
                Pattern::Atom(Atom::BoundBytes(_)) => {
                    return Err(ParseError {
                        pos: at,
                        msg: "a set of tokens binds nothing, so a regular expression in it takes no named group; name the whole set with :name after it".to_string(),
                    });
                }
                // A unit, a text of several tokens, or a quoted text with
                // spaces at an end.
                long if matches!(long, Pattern::Atom(Atom::Unit(..) | Atom::Text(..))) || (quoted && !matches!(long, Pattern::Atom(_))) => {
                    if longer.is_empty() {
                        first_longer = at;
                    }
                    longer.push(long);
                    continue;
                }
                Pattern::Atom(a) => a,
                _several => {
                    return Err(ParseError {
                        pos: at,
                        msg: "a set takes single tokens, units and quoted texts, and this part can match several tokens or none; write a choice outside of the set, as in (\\W \\N | \\I)"
                            .to_string(),
                    });
                }
            };
            match target {
                1 => cls.all.push(member),
                2 => cls.none.push(member),
                _ => cls.any.push(member),
            }
        }
        if !longer.is_empty() {
            if cls.negated || target != 0 {
                return Err(ParseError {
                    pos: first_longer,
                    msg: "a set with ^, && or -- compares single tokens, and this part can be more than one; write a choice outside of the set, as in (\"->\" | \"=>\")"
                        .to_string(),
                });
            }
            if !cls.any.is_empty() {
                longer.push(Pattern::Atom(Atom::Class(Box::new(cls))));
            }
            return Ok(match longer.len() {
                1 => longer.remove(0),
                _several => Pattern::Alt(longer, AltMode::Longest),
            });
        }
        if cls.any.is_empty() {
            return Err(self.err("a token class needs at least one member before && or --"));
        }
        Ok(Pattern::Atom(Atom::Class(Box::new(cls))))
    }

    /// Before a class's `&&` or `--`: when an earlier operator already has
    /// members, the class read so far becomes the single member of `cls`, so
    /// the next operator applies to all of it. The negation stays on `cls`,
    /// the whole class. A class with no member before its first operator is
    /// left for `parse_class` to reject.
    fn fold_class(cls: &mut crate::ast::TokenClass) {
        if cls.any.is_empty() || (cls.all.is_empty() && cls.none.is_empty()) {
            return;
        }
        let read = crate::ast::TokenClass {
            any: std::mem::take(&mut cls.any),
            all: std::mem::take(&mut cls.all),
            none: std::mem::take(&mut cls.none),
            negated: false,
        };
        cls.any.push(Atom::Class(Box::new(read)));
    }

    fn parse_balanced(&mut self) -> Result<Pattern, ParseError> {
        match self.peek() {
            Some(b'(') => {
                self.bump();
                let inner = self.parse_alt()?;
                self.expect(b')')?;
                Ok(Pattern::Balanced(Some(BracketKind::Paren), inner.boxed()))
            }
            Some(b'[') => {
                self.bump();
                let inner = self.parse_alt()?;
                self.expect(b']')?;
                Ok(Pattern::Balanced(Some(BracketKind::Square), inner.boxed()))
            }
            Some(b'{') => {
                self.bump();
                let inner = self.parse_alt()?;
                self.expect(b'}')?;
                Ok(Pattern::Balanced(Some(BracketKind::Brace), inner.boxed()))
            }
            // Bare \B: any bracket kind, any interior.
            _ => Ok(Pattern::Balanced(
                None,
                Pattern::Star(Pattern::Atom(Atom::Any).boxed(), Greed::Greedy).boxed(),
            )),
        }
    }

    /// Expand a cross-language structural lens (`@call`, `@block`, ...)
    /// into a token pattern. Each lens is a convergent shape that holds
    /// across most languages because lexical structure (identifiers,
    /// balanced delimiters, string and number literals) is near-universal
    /// even where grammar and semantics differ.
    fn parse_lens(&mut self) -> Result<Pattern, ParseError> {
        let any_interior = || Pattern::Star(Pattern::Atom(Atom::Any).boxed(), Greed::Greedy).boxed();
        let pos = self.i;
        let name = self.parse_name()?;
        // A name is read below only where [`LENS_NAMES`] has it.
        if !LENS_NAMES.contains(&name.as_str()) {
            let names = LENS_NAMES.join(", ");
            let msg = match LENS_NAMES.iter().find(|known| one_slip(name.as_bytes(), known.as_bytes())) {
                Some(known) => format!("@{name} is no name in a TREX pattern; did you mean @{known}? The names are {names}"),
                None => format!("@{name} is no name in a TREX pattern; the names are {names}"),
            };
            return Err(ParseError { pos, msg });
        }
        match name.as_str() {
            // identifier followed by a balanced paren group: a call.
            "call" => Ok(Pattern::Concat(vec![
                Pattern::Atom(Atom::Kind(TokenKind::Word)),
                Pattern::Balanced(Some(BracketKind::Paren), any_interior()),
            ])),
            // a balanced brace group: a block.
            "block" => Ok(Pattern::Balanced(Some(BracketKind::Brace), any_interior())),
            // a balanced bracket group of any kind.
            "nesting" => Ok(Pattern::Balanced(None, any_interior())),
            // a quoted string token.
            "string" => Ok(Pattern::Atom(Atom::Kind(TokenKind::Quoted))),
            // a number token.
            "number" => Ok(Pattern::Atom(Atom::Kind(TokenKind::Number))),
            // a word or identifier token.
            "ident" => Ok(Pattern::Atom(Atom::Kind(TokenKind::Word))),
            // an identifier immediately followed by `=`: an assignment
            // left-hand side (a heuristic that holds across C-family,
            // scripting, and config languages).
            "assignment" => Ok(Pattern::Concat(vec![
                Pattern::Atom(Atom::Kind(TokenKind::Word)),
                Pattern::Atom(Atom::literal("=")),
            ])),
            // an identifier bound to a value by `:` or `=`: the assignment
            // generalized to the two key/value separators that span config,
            // scripting, and data formats (`name: value`, `key=value`).
            "kv" => Ok(Pattern::Concat(vec![
                Pattern::Atom(Atom::Kind(TokenKind::Word)),
                Pattern::Alt(
                    vec![
                        Pattern::Atom(Atom::literal(":")),
                        Pattern::Atom(Atom::literal("=")),
                    ],
                    AltMode::First,
                ),
            ])),
            // a command-line flag: `-` or `--` and a word, with more words after
            // a `-`, as in `--no-pager`. It has no space in it, and no letter,
            // digit or `-` before it.
            "flag" => crate::byte_search::ByteSpan::parse(
                r"(?<![\w-])--?[A-Za-z]\w*(?:-\w+)*",
                self.depth,
                self.limit,
                false,
                self.reading.empty,
                false,
            )
            .map(Pattern::ByteSpan)
            .map_err(|(_, msg)| self.err(&msg)),
            // a comma-separated list: an element then one or more `, element`
            // groups (so a bare single item is not a list, a comma is).
            "list" => Ok(Pattern::Concat(vec![
                Pattern::Atom(Atom::Any),
                Pattern::Plus(
                    Pattern::Concat(vec![
                        Pattern::Atom(Atom::literal(",")),
                        Pattern::Atom(Atom::Any),
                    ])
                    .boxed(),
                    Greed::Greedy,
                ),
            ])),
            // a numeric range: two numbers joined by `..`, `-`, or `:` (the
            // separators that span slice, interval, and duration notations).
            // A `HH:MM` clock lexes as one timestamp token, so `:` here joins
            // only numbers that did not already fuse into a time.
            "range" => Ok(Pattern::Concat(vec![
                Pattern::Atom(Atom::Kind(TokenKind::Number)),
                Pattern::Alt(
                    vec![
                        Pattern::Concat(vec![
                            Pattern::Atom(Atom::literal(".")),
                            Pattern::Atom(Atom::literal(".")),
                        ]),
                        Pattern::Atom(Atom::literal("-")),
                        Pattern::Atom(Atom::literal(":")),
                    ],
                    AltMode::First,
                ),
                Pattern::Atom(Atom::Kind(TokenKind::Number)),
            ])),
            // a zero-width statistical anchor (not a token-consuming lens): the
            // current position must be at a predictive-segmentation cut.
            "seam" => {
                // `@seam` reads the token sequence; `@seam:byte` reads the
                // bytes under it and `@seam:super` the supertokens over it.
                //
                // The segmentation counts a context per symbol at every order
                // in both directions, so what it costs follows the length of
                // the sequence it reads: over 7.34 MB of source the byte grain
                // spends 1090.222 ms, of which 889.826 is that count, where
                // everything else in the field together is 138.7. The token
                // sequence is shorter than the bytes from which it was cut,
                // and the count falls with it.
                //
                // The two do not answer one question, and `@seam:byte` is how
                // the byte reading is asked for.
                //
                // A cut written after the grain, `@seam:byte>1.5`, is in
                // standard deviations above the input's mean seam strength.
                let grain = self.anchor_grain(crate::ast::Grain::Token)?;
                let cut = self.anchor_cut("seam")?;
                Ok(Pattern::Anchor(AnchorKind::Seam(grain, cut)))
            }
            // zero-width anchors on the input's pair field: the strain of the
            // unit here against what came before it, or the binding of the cut
            // before it, compared with a percentile of the input's own readings
            // or, with `b` after the number, a value in bits.
            "strain" | "bound" => {
                use crate::ast::{GravityReading, Level, Real};
                let reading = if name == "strain" { GravityReading::Strain } else { GravityReading::Bound };
                let grain = self.gravity_grain()?;
                let cmp = self.parse_cmp().ok_or_else(|| {
                    self.err(&format!(
                        "@{name} needs a comparison: a percentile of the input, e.g. @{name}>90, or bits, e.g. @{name}<1.5b"
                    ))
                })?;
                let v = self.read_real()?;
                let level = if self.peek() == Some(b'b') {
                    self.bump();
                    Level::Bits(Real::new(v))
                } else if (0.0..=100.0).contains(&v) {
                    Level::Percentile(Real::new(v))
                } else {
                    return Err(self.err(&format!(
                        "{v} is not a percentile, which runs 0 to 100; write b after a value in bits, e.g. @{name}>{v}b"
                    )));
                };
                Ok(Pattern::Anchor(AnchorKind::Gravity(reading, grain, cmp, level)))
            }
            // a zero-width anchor on the pair field's geometry: the unit here
            // is the example's type or shares its gravity class.
            "kin" => {
                let grain = self.gravity_grain()?;
                self.expect(b'(')?;
                let example = self.read_quoted()?;
                self.expect(b')')?;
                if crate::gravity::example_key(grain, example.as_bytes()).is_none() {
                    return Err(self.err(&format!(
                        "@kin example {example:?} names no type at this grain: one byte at :byte, a token otherwise"
                    )));
                }
                Ok(Pattern::Anchor(AnchorKind::Kin(grain, example)))
            }
            // a zero-width structural-load anchor: the current token must be at
            // least (or more than) k brackets deep. `@nested>2` -> depth > 2;
            // `@nested>=2` -> depth >= 2. This is the counted-nesting predicate.
            "nested" => {
                if self.peek() != Some(b'>') {
                    return Err(self.err("@nested needs a > threshold, e.g. @nested>2"));
                }
                self.bump();
                let ge = self.peek() == Some(b'=');
                if ge {
                    self.bump();
                }
                let k = self.parse_number()? as u16;
                let min = if ge { k } else { k.saturating_add(1) };
                Ok(Pattern::Anchor(AnchorKind::Nested(min)))
            }
            // a zero-width observation-axis anchor: the current token's reading
            // depends on the observer's vantage (a contested / garden-path point).
            //
            // A cut written after the grain, `@ambiguous>0.3`, is the
            // disagreement a contested point must pass, which runs 0 to 1.
            "ambiguous" => {
                let grain = self.anchor_grain(crate::ast::Grain::Byte)?;
                let cut = self.anchor_cut("ambiguous")?;
                if let Some(c) = cut
                    && !(0.0..=1.0).contains(&c.value.get())
                {
                    return Err(self.err(&format!(
                        "@ambiguous{}{} names no disagreement: a disagreement runs 0 to 1",
                        c.cmp.glyph(),
                        c.value.get()
                    )));
                }
                Ok(Pattern::Anchor(AnchorKind::Ambiguous(grain, cut)))
            }
            // zero-width echo-axis (recurrence) anchors: the current token is
            // the first occurrence of its content (@novel), or its content
            // recurs elsewhere in the input (@echoed).
            "novel" => self.echo_anchor(false),
            "echoed" => self.echo_anchor(true),
            // the echo axis read as a number: how often the token's content
            // recurs, which occurrence this is, and whether the recurrence is
            // regularly spaced. The rung it counts at comes from an
            // `(?orbit:G ...)` scope around it.
            "echo" => self.parse_echo_anchor(),
            // a zero-width anchor on the rarity of the template of the token's
            // line, under the mean cut or a written one.
            "shape" => {
                if self.peek() != Some(b':') {
                    return Err(self.err("@shape needs a reading, e.g. @shape:rare"));
                }
                self.bump();
                let name = self.parse_name()?;
                if name != "rare" {
                    return Err(self.err(&format!("unknown shape reading {name:?} (use rare)")));
                }
                let cut = if self.peek() == Some(b'<') {
                    self.bump();
                    let start = self.i;
                    while matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == b'.' || c == b'%')
                    {
                        self.bump();
                    }
                    let written = String::from_utf8_lossy(&self.s[start..self.i]).into_owned();
                    crate::templates::Rarity::parse(&written).map_err(|m| self.err(&m))?
                } else {
                    crate::templates::Rarity::Mean
                };
                Ok(Pattern::Anchor(AnchorKind::Rare(cut)))
            }
            // a zero-width anchor on how this timestamp compares with the
            // timestamp token before it in the stream.
            "order" => {
                if self.peek() != Some(b':') {
                    return Err(self.err("@order needs a direction, e.g. @order:desc"));
                }
                self.bump();
                let name = self.parse_name()?;
                match crate::ast::TimeOrder::parse(&name) {
                    Some(o) => Ok(Pattern::Anchor(AnchorKind::Order(o))),
                    None => {
                        Err(self.err(&format!("unknown order {name:?} (use asc, desc)")))
                    }
                }
            }
            // a zero-width phase anchor: the current token is at column `k` of
            // the dominant token-kind period, counted in significant tokens.
            "phase" => {
                if self.peek() != Some(b':') {
                    return Err(self.err("@phase needs a column, e.g. @phase:2"));
                }
                self.bump();
                let max = crate::context::PHASE_MAX_PERIOD;
                let column = self.parse_number()?;
                let k = match u16::try_from(column) {
                    Ok(k) if k < max => k,
                    Ok(_) => {
                        return Err(self.err(&format!("@phase:{column} names no column: a period is at most {max} tokens")));
                    }
                    Err(e) => return Err(self.err(&format!("@phase:{column} names no column ({e})"))),
                };
                // `/p` names the period by its length, `#n` by its rank among
                // the stream's live periods; bare `@phase:k` is the strongest.
                let named = match self.peek() {
                    Some(b'/') => {
                        self.bump();
                        let p = self.parse_number()?;
                        match u16::try_from(p) {
                            Ok(p) if (2..=max).contains(&p) && k < p => Some(crate::ast::PeriodRef::Length(p)),
                            Ok(_) => {
                                return Err(self.err(&format!(
                                    "@phase:{k}/{p} names no column: a period runs 2 to {max} tokens and its columns 0 to one less"
                                )));
                            }
                            Err(e) => return Err(self.err(&format!("@phase:{k}/{p} names no period ({e})"))),
                        }
                    }
                    Some(b'#') => {
                        self.bump();
                        let n = self.parse_number()?;
                        match u16::try_from(n) {
                            Ok(n) if n >= 1 => Some(crate::ast::PeriodRef::Rank(n)),
                            Ok(_) => return Err(self.err(&format!("@phase:{k}#{n} names no period: the strongest is #1"))),
                            Err(e) => return Err(self.err(&format!("@phase:{k}#{n} names no period ({e})"))),
                        }
                    }
                    Some(_) | None => None,
                };
                Ok(Pattern::Anchor(match named {
                    Some(period) => AnchorKind::PhaseIn(k, period),
                    None => AnchorKind::Phase(k),
                }))
            }
            // zero-width supertoken anchors: the current token begins a
            // construct (`@super`), or the construct containing it has a role
            // (`@super:call`). The second is the containment test - what
            // encloses this token, rather than what it is.
            "super" => {
                if self.peek() != Some(b':') {
                    return Ok(Pattern::Anchor(AnchorKind::SuperStart));
                }
                self.bump();
                let name = self.parse_name()?;
                let Some(role) = crate::supertoken::Role::parse(&name) else {
                    let roles: Vec<&str> = crate::supertoken::Role::ALL.iter().map(|r| r.label()).collect();
                    return Err(self.err(&format!("unknown supertoken role {name:?} (use {})", roles.join(", "))));
                };
                if self.peek() != Some(b'{') {
                    return Ok(Pattern::Anchor(AnchorKind::SuperRole(role)));
                }
                if role.fields().is_empty() {
                    return Err(self.err(&format!(
                        "@super:{name} takes no condition: a supertoken of text has no fields to compare"
                    )));
                }
                let body = self.parse_unit_predicate(role)?;
                Ok(Pattern::Anchor(AnchorKind::SuperRun(role, body)))
            }
            // the first sample of a frame of the sample stream the reading's
            // cut laid out.
            "frame" => Ok(Pattern::Anchor(AnchorKind::FrameStart)),
            // the first pixel of a row of the image the reading's cut laid
            // out.
            "row" => Ok(Pattern::Anchor(AnchorKind::RowStart)),
            // a pixel whose largest channel step from the pixel before it in
            // its row passes the step written.
            "edge" => {
                let cmp = match (self.peek(), self.s.get(self.i + 1)) {
                    (Some(b'>'), Some(b'=')) => {
                        self.bump();
                        self.bump();
                        crate::ast::Cmp::Ge
                    }
                    (Some(b'>'), _) => {
                        self.bump();
                        crate::ast::Cmp::Gt
                    }
                    _ => return Err(self.err("@edge needs a step, e.g. @edge>32 or @edge>=16, 0 to 65535")),
                };
                let step = self.parse_number()?;
                match u32::try_from(step) {
                    Ok(k) if k <= 65535 => Ok(Pattern::Anchor(AnchorKind::Edge(cmp, k))),
                    _ => Err(self.err(&format!("@edge{}{step}: a step is 0 to 65535, the largest a channel takes", cmp.glyph()))),
                }
            }
            listed => unreachable!("@{listed} is in LENS_NAMES and has no reading"),
        }
    }

    /// The `{...}` body after `@super:ROLE`: clauses on the unit's fold,
    /// each a field of the role, an ordering and a value in the field's
    /// unit, `>1s`, `period>=100f`, `fit>0.9`, `flatness>=6`, `range<16`,
    /// joined by commas; a clause with no field reads the role's first.
    fn parse_unit_predicate(&mut self, role: crate::supertoken::Role) -> Result<crate::ast::UnitPred, ParseError> {
        use crate::ast::{Cmp, Real, UnitClause, UnitField, UnitUnit};
        let name = role.label();
        self.expect(b'{')?;
        let start = self.i;
        while !matches!(self.peek(), None | Some(b'}')) {
            self.bump();
        }
        if self.peek() != Some(b'}') {
            return Err(self.err("expected '}' to close the condition"));
        }
        let body = String::from_utf8_lossy(&self.s[start..self.i]).into_owned();
        self.bump();
        let fields = role.fields();
        let field_list = || fields.iter().map(|f| f.name()).collect::<Vec<_>>().join(", ");
        let mut clauses = Vec::new();
        for raw in body.split(',') {
            let c = raw.trim();
            let err = |msg: String| ParseError { pos: start, msg: format!("@super:{name}{{{c}}}: {msg}") };
            let ident_end = c.find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_')).unwrap_or(c.len());
            // A field name opens with a letter; a value opens with a digit.
            let named = ident_end > 0 && c.starts_with(|ch: char| ch.is_ascii_alphabetic());
            let (field, rest) = if named {
                let ident = &c[..ident_end];
                // A database row takes the name of an index on its table, its
                // rank in that index, which only the reading can check; a
                // name that is a field of another role is refused as one.
                let ranked = matches!(role, crate::supertoken::Role::Row | crate::supertoken::Role::Deleted | crate::supertoken::Role::Orphan);
                let field = match UnitField::parse(ident) {
                    Some(field) if fields.contains(&field) => field,
                    None if ranked => UnitField::Named(ident.to_string()),
                    // A mesh unit's fields are named by its file, a vertex's
                    // `x` and a PLY record's own properties, which only the
                    // reading can check.
                    Some(_) | None if role.is_mesh() => UnitField::Property(ident.to_string()),
                    Some(_a_field_of_another_role) => return Err(err(format!("no field `{ident}` on a {name}; its fields are {}", field_list()))),
                    None => return Err(err(format!("no field `{ident}` on a {name}; its fields are {}", field_list()))),
                };
                (field, &c[ident_end..])
            } else {
                let first = fields[0].clone();
                if role == crate::supertoken::Role::Patch {
                    return Err(err(format!("name a field of the patch: {}", field_list())));
                }
                (first, c)
            };
            let (cmp, rest) = if let Some(r) = rest.strip_prefix(">=") {
                (Cmp::Ge, r)
            } else if let Some(r) = rest.strip_prefix("<=") {
                (Cmp::Le, r)
            } else if let Some(r) = rest.strip_prefix("!=") {
                (Cmp::Ne, r)
            } else if let Some(r) = rest.strip_prefix('>') {
                (Cmp::Gt, r)
            } else if let Some(r) = rest.strip_prefix('<') {
                (Cmp::Lt, r)
            } else if let Some(r) = rest.strip_prefix('=') {
                (Cmp::Eq, r)
            } else {
                return Err(err("a clause is a field, an ordering and a value, such as >1s, period>=100f or range<16".to_string()));
            };
            let (number, unit) = UnitUnit::split(rest);
            if !field.units().contains(&unit) {
                return Err(err(format!(
                    "`{}` takes no {}; its units are {}",
                    field.name(),
                    unit_word(unit),
                    field.units().iter().map(|u| unit_word(*u)).collect::<Vec<_>>().join(", ")
                )));
            }
            if role.is_image() && matches!(unit, UnitUnit::Micros | UnitUnit::Hertz | UnitUnit::Frames) {
                return Err(err(format!("a {name} takes no time or frames; a length of pixels is written in px")));
            }
            if role.is_audio() && unit == UnitUnit::Pixels {
                return Err(err(format!("a {name} takes no pixels; a length of a sample stream is written in frames (f) or time")));
            }
            if role.is_code() && unit != UnitUnit::None {
                return Err(err(format!(
                    "a {name} takes no units; its fields are counts: len (instructions), bytes, calls, branches, frame"
                )));
            }
            let Some(value) = crate::typed::Decimal::parse(number).and_then(|d| d.as_f64()) else {
                return Err(err(format!("{number:?} is not a value")));
            };
            // A time is stored in microseconds, whether s or ms wrote it.
            let value = match unit {
                UnitUnit::Micros if rest.trim().to_ascii_lowercase().ends_with("ms") => value * 1_000.0,
                UnitUnit::Micros => value * 1_000_000.0,
                _ => value,
            };
            clauses.push(UnitClause { field, cmp, value: Real::new(value), unit });
        }
        if clauses.is_empty() {
            return Err(ParseError { pos: start, msg: format!("@super:{name}{{}}: an empty body") });
        }
        Ok(crate::ast::UnitPred { clauses })
    }

    fn expect(&mut self, b: u8) -> Result<(), ParseError> {
        self.skip_spaces();
        if self.peek() == Some(b) {
            self.bump();
            Ok(())
        } else {
            Err(self.err(&format!("expected '{}'", b as char)))
        }
    }

    /// A register name: a letter or underscore, then letters, digits and
    /// underscores, and a `.` joining another such part, as a nested
    /// register is named (`pair.k`); a `.` not followed by a name part is
    /// the any-token atom after the name.
    fn parse_name(&mut self) -> Result<String, ParseError> {
        let start = self.i;
        if !matches!(self.peek(), Some(c) if c == b'_' || c.is_ascii_alphabetic()) {
            return Err(match self.i.checked_sub(1).and_then(|before| self.s.get(before)) {
                Some(&sign @ (b'=' | b':' | b'@')) => {
                    let sign = char::from(sign);
                    self.err(&format!("expected a name after '{sign}'; for the character, write \"{sign}\""))
                }
                _ => self.err("expected a name"),
            });
        }
        loop {
            while matches!(self.peek(), Some(c) if c == b'_' || c.is_ascii_alphanumeric()) {
                self.bump();
            }
            let joins = self.peek() == Some(b'.')
                && matches!(self.s.get(self.i + 1), Some(&c) if c == b'_' || c.is_ascii_alphabetic());
            if !joins {
                break;
            }
            self.bump();
        }
        Ok(String::from_utf8_lossy(&self.s[start..self.i]).into_owned())
    }

    fn parse_number(&mut self) -> Result<usize, ParseError> {
        let start = self.i;
        while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
            self.bump();
        }
        if self.i == start {
            return Err(self.err("expected a number"));
        }
        String::from_utf8_lossy(&self.s[start..self.i])
            .parse::<usize>()
            .map_err(|_| self.err("invalid number"))
    }

    /// A decimal number, optionally negative: `90`, `2.5`, `-3.25`.
    fn read_real(&mut self) -> Result<f64, ParseError> {
        let start = self.i;
        if self.peek() == Some(b'-') {
            self.bump();
        }
        while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
            self.bump();
        }
        if self.peek() == Some(b'.') {
            self.bump();
            while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                self.bump();
            }
        }
        let text = String::from_utf8_lossy(&self.s[start..self.i]).into_owned();
        text.parse::<f64>().map_err(|e| self.err(&format!("expected a number, read {text:?} ({e})")))
    }

    /// The grain after `@strain`, `@bound` or `@kin`: `:byte`, `:token` or
    /// `:super`, and the token grain where none is written, as `@seam` reads.
    fn gravity_grain(&mut self) -> Result<crate::ast::Grain, ParseError> {
        self.anchor_grain(crate::ast::Grain::Token)
    }

    /// The grain after an anchor's name, `:byte`, `:token` or `:super`, or
    /// `default` where none is written.
    fn anchor_grain(&mut self, default: crate::ast::Grain) -> Result<crate::ast::Grain, ParseError> {
        if self.peek() != Some(b':') {
            return Ok(default);
        }
        self.bump();
        let name = self.parse_name()?;
        crate::ast::Grain::parse(&name)
            .ok_or_else(|| self.err(&format!("unknown grain {name:?} (use byte, token, super)")))
    }

    /// The `>k` or `>=k` written after `@seam` or `@ambiguous` and its grain,
    /// or `None` where no `>` is at the cursor.
    fn anchor_cut(&mut self, anchor: &str) -> Result<Option<crate::ast::AnchorCut>, ParseError> {
        use crate::ast::{AnchorCut, Cmp, Real};
        if self.peek() != Some(b'>') {
            return Ok(None);
        }
        let cmp = if self.s.get(self.i + 1) == Some(&b'=') { Cmp::Ge } else { Cmp::Gt };
        self.bump();
        if cmp == Cmp::Ge {
            self.bump();
        }
        if !matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == b'-' || c == b'.') {
            return Err(self.err(&format!("@{anchor}{} needs a number, e.g. @{anchor}{}0.5", cmp.glyph(), cmp.glyph())));
        }
        let v = self.read_real()?;
        Ok(Some(AnchorCut { cmp, value: Real::new(v) }))
    }

    fn read_quoted(&mut self) -> Result<String, ParseError> {
        if self.peek() != Some(b'"') {
            return Err(self.err("expected a quoted literal"));
        }
        self.bump();
        let mut out = String::new();
        loop {
            match self.bump_char() {
                Some('\\') => match self.bump_char() {
                    Some(c) => out.push(c),
                    None => return Err(self.err(crate::bytepat::LONE_BACKSLASH)),
                },
                Some('"') => break,
                Some(c) => out.push(c),
                None => return Err(self.err("expected '\"' to close the text")),
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `src` as a part of a pattern, which can read a name it does not save.
    fn part(src: &str) -> Pattern {
        parse_part(src, &crate::custom::ShapeSet::new()).unwrap_or_else(|e| panic!("{src}: {e:?}"))
    }

    #[test]
    fn parses_number_atom() {
        assert_eq!(parse("\\N").unwrap(), Pattern::Atom(Atom::Kind(TokenKind::Number)));
    }

    #[test]
    fn a_name_is_read_after_it_is_saved() {
        for src in [
            r"\W:a =a",
            r"(\W:a =a)",
            r"\B(\W:a) =a",
            r"\B(\W::a =a)",
            r"\B(\W::a \B(=a))",
            r"\W::a =a",
            r"\W:a \B(\W::a) =a",
            r"(\W:a | \N) =a",
            r"\W:a? =a",
            r"(?>\W:a) =a",
            r"\W:a ~(=a)",
            r"~(\W:a =a) \W",
            r"(=a? \W:a)+",
            r"([\W -- =last] \W:last)*",
            r"\W:a (\N | [=a \N])",
            r"(\W:a =a)~1",
            r"(\W:k =k):pair =pair.k",
            r"`(?<p>[a-z]+)\d` =p",
            r"\{bytes:(?<w>a+) } =w",
            r"@2 \W:a =a",
            r"\T:start .* \T{>+10m:start}",
            r"(\T:start \W):job \T{>+10m:job.start}",
            r#"\W:k "=" \N{>+1:k}"#,
            r#"(\W:k "="):p \N{>+1:p.k}"#,
            r"\N{>+1:phase}",
        ] {
            if let Err(e) = parse(src) {
                panic!("{src}: {e}");
            }
        }
        for (src, pos, why) in [
            ("=a", 0, "no text is saved as a before =a; save one with :a, as in \\W:a; for the character, write \"=\""),
            (r"=a \W:a", 0, "no text is saved as a before =a; "),
            (r"\W:a =a =b", 8, "no text is saved as b before =b; "),
            (r"(\W:a =a | =a)", 11, "no text is saved as a before =a; "),
            (r"~(\W:a) =a", 8, "no text is saved as a before =a; "),
            (r"[\W -- =a]", 0, r"no text is saved as a before [\W -- =a]; save one with :a, as in \W:a"),
            (r"(\W =b)~1", 4, "no text is saved as b before =b; "),
            (r#"\W =ip b"#, 3, "no text is saved as b before =ip b; "),
            (r"(\W:k \W):pair =k", 15, "no text is saved as k before =k; the name saved inside pair is pair.k"),
            (
                r"\B(\W::x) =x",
                10,
                "no text is saved as x before =x; ::x keeps a name only until its bracket group ends, and :x for the rest of the match",
            ),
            (
                r"\W \T{>+10m:start}",
                3,
                r"no time is saved as start before \T{>+10m:start}; save one with :start, as in \T:start",
            ),
            (
                r"\N{>+1:unit}+",
                0,
                r"no text is saved as unit before \N{>+1:unit}; save one with :unit, as in \W:unit, or name a context: window, phase, regime, echo or enclosing",
            ),
            (r"\N{>+1:a b}", 11, "'a b' is no saved name and no context; the contexts are window, phase, regime, echo and enclosing"),
            (r"\T \T{>+1m:1st}", 6, "'1st' is no saved name; a name has only letters, digits and underscores"),
        ] {
            let refused = parse(src).expect_err(src);
            assert!(refused.msg.starts_with(why), "{src}: {}", refused.msg);
            assert_eq!(refused.pos, pos, "{src}");
        }
        assert!(matches!(part("=a"), Pattern::Atom(Atom::RegisterEq(..))), "a part can read a name of the pattern around it");
    }

    #[test]
    fn a_let_reads_a_name_of_the_pattern_around_it() {
        let mut shapes = crate::custom::ShapeSet::new();
        shapes.declare_let("again = =who").expect("a let can read a name it does not save");
        assert!(parse_with_shapes(r"\W:who \{again}", &shapes).is_ok());
        let refused = parse_with_shapes(r"\W \{again}", &shapes).expect_err("nothing saves who");
        assert_eq!(refused.msg, r"no text is saved as who before \{again}; save one with :who, as in \W:who");
        assert_eq!(refused.pos, 3);
    }

    #[test]
    fn a_count_with_its_numbers_in_the_wrong_order_is_refused() {
        for (src, pos, why) in [
            (r"\N{2,1}", 2, "the count {2,1} has its numbers in the wrong order; write {1,2}"),
            (r"(\W \N){3,0}?", 7, "the count {3,0} has its numbers in the wrong order; write {0,3}"),
            (r"\W ~>2{3,1}(\N)", 6, "the count {3,1} has its numbers in the wrong order; write {1,3}"),
        ] {
            let refused = parse(src).expect_err(src);
            assert_eq!((refused.pos, refused.msg.as_str()), (pos, why), "{src}");
        }
        assert!(parse(r"\N{2,2}").is_ok());
    }

    #[test]
    fn parses_named_atom() {
        assert_eq!(parse("\\{jwt}").unwrap(), Pattern::Atom(Atom::Kind(TokenKind::Jwt)));
        assert_eq!(parse("\\{creditcard}").unwrap(), Pattern::Atom(Atom::Kind(TokenKind::CreditCard)));
        // A letter atom is also reachable by its full name.
        assert_eq!(parse("\\{ip}").unwrap(), Pattern::Atom(Atom::Kind(TokenKind::Ip)));
        assert!(parse("\\{bogus}").is_err());
        assert!(parse("\\{jwt").is_err());
    }

    /// Every built-in name parses, and an unknown one is refused with the name
    /// one slip away, where there is one: a built-in kind, a class, a shipped
    /// pattern, a unit or a declared name.
    #[test]
    fn an_unknown_name_is_refused_with_the_near_one() {
        for (name, kind) in KIND_NAMES {
            assert_eq!(parse(&format!("\\{{{name}}}")).unwrap(), Pattern::Atom(Atom::Kind(*kind)), "{name}");
        }
        let mut shapes = crate::custom::ShapeSet::new();
        shapes.declare_let("ticket = \"T\" \"-\" \\N").expect("the declaration parses");
        let refusal = |src: &str| parse_with_shapes(src, &shapes).expect_err("the name is unknown").msg;
        for (written, near) in [("emial", "email"), ("quantiy", "quantity"), ("smaple", "sample"), ("wat", "watt"), ("funtion", "function"), ("tikcet", "ticket"), ("server", "")] {
            let why = match near {
                "" => "TREX has no kind or unit of this name, and nothing declares one".to_string(),
                near => format!("did you mean \\{{{near}}}?"),
            };
            assert_eq!(refusal(&format!("\\{{{written}}}")), format!("unknown name \\{{{written}}}; {why}"));
        }
        assert_eq!(refusal("\\{qty>1min}"), "unknown name \\{qty>1min}; a condition has its own braces, as in \\{qty}{>1min}");
    }

    #[test]
    fn every_listed_name_has_a_reading_and_a_misspelled_one_names_the_near_one() {
        let refusal = |src: &str| parse(src).err().map(|why| why.msg);
        for name in LENS_NAMES {
            let why = refusal(&format!("@{name}"));
            assert!(why.as_ref().is_none_or(|msg| !msg.contains("is no name")), "@{name}: {why:?}");
        }
        let shape = refusal("@shpe:rare").expect("a misspelled name is refused");
        assert!(shape.starts_with("@shpe is no name in a TREX pattern; did you mean @shape? The names are call, block,"), "{shape}");
        let other = refusal("@staticmethod").expect("a name of none is refused");
        assert!(other.starts_with("@staticmethod is no name in a TREX pattern; the names are call, block,"), "{other}");
        for (written, near) in [("nestd", true), ("nesteed", true), ("nestad", true), ("netsed", true), ("nested", false), ("nest", false), ("kw", false)] {
            assert_eq!(LENS_NAMES.iter().any(|known| one_slip(written.as_bytes(), known.as_bytes())), near, "{written}");
        }
    }

    #[test]
    fn a_word_without_quotes_is_the_same_word_in_quotes() {
        for (bare, quoted) in [
            ("ERROR", "\"ERROR\""),
            ("x", "\"x\""),
            ("404", "\"404\""),
            ("order \\N", "\"order\" \\N"),
            ("disk full", "\"disk\" \"full\""),
            ("user_id \"=\" \\N", "\"user_id\" \"=\" \\N"),
            ("retry-after", "\"retry\" \"-\" \"after\""),
            ("ab+", "\"ab\"+"),
            ("ab{2,3} \\N", "\"ab\"{2,3} \\N"),
            ("ERROR:level", "\"ERROR\":level"),
            ("(GET | POST):verb \\U", "(\"GET\" | \"POST\"):verb \\U"),
            ("[get put]", "[\"get\" \"put\"]"),
            ("vector~1", "\"vector\"~1"),
            ("gr\u{f6}\u{df}e \u{4e2d}\u{6587}", "\"gr\u{f6}\u{df}e\" \"\u{4e2d}\u{6587}\""),
        ] {
            assert_eq!(parse(bare).expect(bare), parse(quoted).expect(quoted), "{bare}");
        }
        let found = |src: &str, text: &str| !crate::scan(&parse(src).expect(src), text.as_bytes()).is_empty();
        assert!(found("ERROR", "10:00 ERROR disk"));
        assert!(!found("ERROR", "10:00 ERRORS disk"));
        assert!(found("order \\N", "the order 42 is paid"));
    }

    #[test]
    fn the_words_without_quotes_are_counted() {
        for (src, words) in [
            ("disk full", 2),
            ("\"disk\" full", 1),
            ("a b", 0),
            ("os.environ", 3),
            ("1.5", 1),
            ("\\W:who =who", 0),
            ("#\"W(W,W)\" @super .", 0),
            ("(?orbit:case \"cat\") \\{bytes:cat} `cat`", 0),
            ("\\R{>10ms} \\N{2,3}", 0),
        ] {
            let (_pattern, counted) = parse_with_bare_words(src, &crate::custom::ShapeSet::new()).expect(src);
            assert_eq!(counted, words, "{src}");
        }
    }

    #[test]
    fn parses_lowercase_byte_classes() {
        for (src, bc) in [
            ("\\h", ByteClass::Hex),
            ("\\a", ByteClass::Alpha),
            ("\\u", ByteClass::Upper),
            ("\\l", ByteClass::Lower),
        ] {
            assert_eq!(parse(src).unwrap(), Pattern::Atom(Atom::Byte(bc)));
        }
    }

    #[test]
    fn parses_matched_tag_pattern() {
        // <\W:t>.*</=t>
        let p = parse("<\\W:t>.*</=t>").unwrap();
        let Pattern::Concat(items) = p else {
            panic!("expected a concatenation, got {p:?}");
        };
        // < \W:t > .* < / =t >
        assert_eq!(items.len(), 8);
        assert_eq!(items[0], Pattern::Atom(Atom::literal("<")));
        assert_eq!(
            items[1],
            Pattern::Bind("t".to_string(), false, Pattern::Atom(Atom::Kind(TokenKind::Word)).boxed())
        );
        assert_eq!(items[3], Pattern::Star(Pattern::Atom(Atom::Any).boxed(), Greed::Greedy));
        assert_eq!(
            items[6],
            Pattern::Atom(Atom::RegisterEq("t".to_string(), crate::orbit::OrbitGroup::Identity))
        );
    }

    #[test]
    fn parses_balanced_with_interior() {
        // \W\B(.*)
        let p = parse("\\W\\B(.*)").unwrap();
        let Pattern::Concat(items) = p else {
            panic!("expected a concatenation, got {p:?}");
        };
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[1],
            Pattern::Balanced(
                Some(BracketKind::Paren),
                Pattern::Star(Pattern::Atom(Atom::Any).boxed(), Greed::Greedy).boxed()
            )
        );
    }

    #[test]
    fn reports_position_on_dangling_backslash() {
        let e = parse("\\").unwrap_err();
        assert_eq!(e.pos, 1);
    }

    #[test]
    fn a_brace_body_on_a_kind_atom_is_a_repeat_a_magnitude_or_a_typed_predicate() {
        // Digits and a comma are a repeat count.
        assert!(matches!(parse("\\W{2,3}").unwrap(), Pattern::Repeat(_, 2, Some(3), _)));
        assert!(matches!(parse("\\N{2}").unwrap(), Pattern::Repeat(_, 2, Some(2), _)));
        // A plain comparison compares the value.
        assert!(matches!(parse("\\N{>500}").unwrap(), Pattern::Atom(Atom::KindPred(TokenKind::Number, _))));
        assert!(matches!(parse("\\N{500..599}").unwrap(), Pattern::Atom(Atom::KindPred(TokenKind::Number, _))));
        assert!(matches!(parse("\\I{in:10.0.0.0/8}").unwrap(), Pattern::Atom(Atom::KindPred(TokenKind::Ip, _))));
        assert!(matches!(parse("\\{creditcard}{issuer:visa}").unwrap(), Pattern::Atom(Atom::KindPred(TokenKind::CreditCard, _))));
        // `mag` and a signed threshold are the magnitude axis.
        assert!(matches!(parse("\\N{mag>3}").unwrap(), Pattern::Atom(Atom::KindMag(TokenKind::Number, _))));
        assert!(matches!(parse("\\N{>+1}").unwrap(), Pattern::Atom(Atom::KindMag(TokenKind::Number, _))));
        assert!(matches!(part("\\N{<-1:k}"), Pattern::Atom(Atom::KindMag(TokenKind::Number, _))));
        assert!(matches!(parse("\\N{>+2s}").unwrap(), Pattern::Atom(Atom::KindMag(TokenKind::Number, _))));
        // A field the kind lacks, a unitless duration and a bare word
        // comparison are errors that name the problem.
        let e = parse("\\I{host:x}").unwrap_err();
        assert!(e.msg.contains("no field `host`"), "{}", e.msg);
        let e = parse("\\R{>500}").unwrap_err();
        assert!(e.msg.contains("unit"), "{}", e.msg);
        let e = parse("\\W{>5}").unwrap_err();
        assert!(e.msg.contains("name a field"), "{}", e.msg);
        assert!(parse("\\N{>500").is_err());
        // A predicate takes a quantifier and a binding like any atom.
        assert!(matches!(parse("\\N{>500}+").unwrap(), Pattern::Plus(..)));
        assert!(matches!(parse("\\N{>500}:big").unwrap(), Pattern::Bind(..)));
    }

    #[test]
    fn a_back_reference_reads_under_a_group_a_relation_or_neither() {
        use crate::orbit::OrbitGroup;
        use crate::typed::Relation;
        let atom = |src: &str| match part(src) {
            Pattern::Atom(a) => a,
            other => panic!("{src}: {other:?}"),
        };
        assert_eq!(atom("=ip a"), Atom::RegisterEq("a".to_string(), OrbitGroup::Ip));
        assert_eq!(atom("=fold w"), Atom::RegisterEq("w".to_string(), OrbitGroup::Fold));
        assert_eq!(atom("=subnet a"), Atom::RegisterRelated("a".to_string(), Relation::Subnet(None)));
        assert_eq!(atom("=subnet/16 a"), Atom::RegisterRelated("a".to_string(), Relation::Subnet(Some(16))));
        assert_eq!(atom("=domain e"), Atom::RegisterRelated("e".to_string(), Relation::Domain));
        assert_eq!(atom("=day t"), Atom::RegisterRelated("t".to_string(), Relation::Day));
        // A keyword with no register after it is a register of that name.
        assert_eq!(atom("=domain"), Atom::RegisterEq("domain".to_string(), OrbitGroup::Identity));
        assert_eq!(atom("=ip"), Atom::RegisterEq("ip".to_string(), OrbitGroup::Identity));
        assert!(parse("=domain/8 e").is_err());
        assert!(parse("=subnet/200 a").is_err());
        // The typed rungs scope over a group like the older ones.
        assert_eq!(atom("(?orbit:numeric \"1000\")"), Atom::Literal("1000".to_string(), OrbitGroup::Numeric));
    }

    #[test]
    fn an_orbit_scope_names_a_typed_rung_and_reaches_a_plain_back_reference() {
        use crate::orbit::OrbitGroup;
        use crate::typed::Relation;
        let atoms = |src: &str| match part(src) {
            Pattern::Concat(v) => v,
            other => panic!("{src}: {other:?}"),
        };
        let subnet = OrbitGroup::Typed(Relation::Subnet(Some(24)));
        assert_eq!(
            atoms("(?orbit:subnet/24 \"10.0.0.1\" =a)"),
            vec![
                Pattern::Atom(Atom::Literal("10.0.0.1".to_string(), subnet)),
                Pattern::Atom(Atom::RegisterEq("a".to_string(), subnet)),
            ]
        );
        // A bare rung takes the relation's own default width, and a
        // back-reference whose spelling names a comparison keeps it.
        assert_eq!(
            atoms("(?orbit:domain =a =case b =subnet c)"),
            vec![
                Pattern::Atom(Atom::RegisterEq(
                    "a".to_string(),
                    OrbitGroup::Typed(Relation::Domain)
                )),
                Pattern::Atom(Atom::RegisterEq("b".to_string(), OrbitGroup::Case(crate::orbit::CaseFold::Simple))),
                Pattern::Atom(Atom::RegisterRelated("c".to_string(), Relation::Subnet(None))),
            ]
        );
        // The case rung takes its width after a slash, in a scope and in a
        // back-reference alike, and a scope's width reaches a plain reference.
        use crate::orbit::CaseFold;
        for (width, fold) in [("case", CaseFold::Simple), ("case/ascii", CaseFold::Ascii), ("case/full", CaseFold::Full), ("case/lower", CaseFold::Lower)] {
            assert_eq!(
                atoms(&format!("(?orbit:{width} \"Cat\" =a)")),
                vec![
                    Pattern::Atom(Atom::Literal("Cat".to_string(), OrbitGroup::Case(fold))),
                    Pattern::Atom(Atom::RegisterEq("a".to_string(), OrbitGroup::Case(fold))),
                ],
                "{width}"
            );
            let reference = atoms(&format!("\\W:a ={width} a")).into_iter().find_map(|part| match part {
                Pattern::Atom(Atom::RegisterEq(name, group)) => Some((name, group)),
                _another_part => None,
            });
            assert_eq!(reference, Some(("a".to_string(), OrbitGroup::Case(fold))), "{width}");
        }
        for src in ["(?orbit:case/simple \"a\")", "(?orbit:case/ \"a\")", "(?orbit:case/24 \"a\")", "\\W:a =case/simple a", "\\W:a =case/ a", "\\W:a =case/8 a"] {
            let refused = parse(src).expect_err(src);
            assert!(refused.msg.contains("the case rung folds at ascii, full or lower after a slash"), "{src}: {}", refused.msg);
        }
        let refused = parse("(?orbit:fold/full \"a\")").expect_err("a width on a rung that takes a number");
        assert!(refused.msg.contains("expected a number"), "{}", refused.msg);
        let refused = parse("(?orbit:fold/8 \"a\")").expect_err("a prefix length on a rung that takes none");
        assert!(refused.msg.contains("only the subnet rung takes a prefix length after a slash, and the case rung a width"), "{}", refused.msg);
        // Outside a scope a plain reference is exact.
        assert_eq!(part("=a"), Pattern::Atom(Atom::RegisterEq("a".to_string(), OrbitGroup::Identity)));
        let e = parse("(?orbit:case (?orbit:numeric \"1\"))").unwrap_err();
        assert!(e.msg.contains("cannot be nested inside another"), "{}", e.msg);
        let e = parse("(?orbit:domain/24 \\E)").unwrap_err();
        assert!(e.msg.contains("only the subnet rung"), "{}", e.msg);
        let e = parse("(?orbit:nosuch \\W)").unwrap_err();
        assert!(e.msg.contains("unknown orbit group"), "{}", e.msg);
    }

    #[test]
    fn an_edit_group_holds_single_token_atoms_and_a_count_under_their_number() {
        use crate::ast::EditAtom;
        use crate::token::TokenKind;
        let plain = |a: Atom| EditAtom { atom: a, bind: None };
        assert_eq!(
            parse("(\\W \\N)~1").unwrap_or_else(|e| panic!("{e:?}")),
            Pattern::Within(
                vec![plain(Atom::Kind(TokenKind::Word)), plain(Atom::Kind(TokenKind::Number))],
                1
            )
        );
        // A binding rides on its atom rather than wrapping it, because the
        // walk aligns atoms and binds what each one took.
        assert_eq!(
            parse("(\\W:who \\N)~1").unwrap_or_else(|e| panic!("{e:?}")),
            Pattern::Within(
                vec![
                    EditAtom {
                        atom: Atom::Kind(TokenKind::Word),
                        bind: Some(("who".to_string(), false)),
                    },
                    plain(Atom::Kind(TokenKind::Number)),
                ],
                1
            )
        );
        assert_eq!(parse("(\\W \\N)~1").unwrap_or_else(|e| panic!("{e:?}")).capture_names(), Vec::<String>::new());
        assert_eq!(
            parse("(\\W:who \\N)~1").unwrap_or_else(|e| panic!("{e:?}")).capture_names(),
            vec!["who".to_string()]
        );
        // A `~` before anything but a digit is the assertion that follows the
        // group, as it is after a literal.
        assert!(matches!(
            parse("(\\W \\N) ~\"end\"").unwrap_or_else(|e| panic!("{e:?}")),
            Pattern::Concat(_)
        ));
        for (src, said) in [
            ("(\\W \\N*)~1", "holds single-token atoms"),
            ("(\\W (\\N \\W))~1", "holds single-token atoms"),
            ("(\\W \\N \\W)~3", "the count must be less than the number of atoms"),
            ("(\\W)~1", "the count must be less than the number of atoms"),
        ] {
            let e = parse(src).unwrap_err();
            assert!(e.msg.contains(said), "{src}: {}", e.msg);
        }
    }

    /// A character past ASCII is one character wherever a pattern writes a
    /// literal: in quotes, after a backslash, bare, in a guard, in a silhouette
    /// and in a class. An unknown name is reported as it is written.
    #[test]
    fn a_literal_holds_each_character_past_ascii_whole() {
        use crate::orbit::OrbitGroup;
        let atom = |src: &str| match parse(src).unwrap_or_else(|e| panic!("{src}: {e:?}")) {
            Pattern::Atom(a) => a,
            other => panic!("{src}: {other:?}"),
        };
        let parts = |src: &str| match parse(src).unwrap_or_else(|e| panic!("{src}: {e:?}")) {
            Pattern::Concat(parts) => parts,
            other => panic!("{src}: {other:?}"),
        };
        // Two Cyrillic letters, three CJK characters and a four-byte letter.
        assert_eq!(atom("\"\u{43d}\u{430}\""), Atom::literal("\u{43d}\u{430}"));
        assert_eq!(atom("\"\u{65e5}\u{672c}\u{8a9e}\""), Atom::literal("\u{65e5}\u{672c}\u{8a9e}"));
        assert_eq!(atom("\"\u{10428}\""), Atom::literal("\u{10428}"));
        // A backslash in quotes takes the character after it, however wide.
        assert_eq!(atom("\"a\\\u{e9}\""), Atom::literal("a\u{e9}"));
        assert_eq!(atom("\"a\\\u{e9}\\\"b\""), Atom::Text("a\u{e9}\"b".to_string(), OrbitGroup::Identity));
        assert_eq!(atom("\u{e9}"), Atom::literal("\u{e9}"));
        assert_eq!(atom("\\\u{e9}"), Atom::literal("\u{e9}"));
        assert_eq!(atom("\"caf\u{e9}\"~1"), Atom::LiteralWithin("caf\u{e9}".to_string(), 1, OrbitGroup::Identity));
        assert_eq!(atom("(?orbit:case \"CAF\u{c9}\")"), Atom::Literal("CAF\u{c9}".to_string(), OrbitGroup::Case(crate::orbit::CaseFold::Simple)));
        assert_eq!(parts("~\"\u{e9}\" \\W")[0], Pattern::Guard("\u{e9}".to_string(), false));
        assert_eq!(
            parts("#\"W\u{2192}W\""),
            vec![
                Pattern::Atom(Atom::Kind(TokenKind::Word)),
                Pattern::Atom(Atom::literal("\u{2192}")),
                Pattern::Atom(Atom::Kind(TokenKind::Word)),
            ]
        );
        let Atom::Class(class) = atom("[\"\u{e9}\" \\N]") else { panic!("a class") };
        assert_eq!(class.any, vec![Atom::literal("\u{e9}"), Atom::Kind(TokenKind::Number)]);
        let e = parse("\\{caf\u{e9}}").unwrap_err();
        assert!(e.msg.contains("\\{caf\u{e9}}"), "{}", e.msg);
    }

    /// A literal past ASCII matches the token whose text equals it, and under
    /// the case orbit the token whose text is the same letters in either case.
    /// The pattern `escape` writes for a text matches that text.
    ///
    /// Each row is a literal, a token's text, whether the two are equal, whether
    /// they are equal with case folded, and the text's length in UTF-8.
    #[test]
    fn a_literal_past_ascii_matches_the_token_with_its_text() {
        // expected via Python 3.13, for a row's literal `a` and text `b`:
        //   print(a == b, a.lower() == b.lower(), len(b.encode("utf-8")))
        // `a.casefold() == b.casefold()` gives the second answer on every row too.
        let rows: [(&str, &str, bool, bool, usize); 13] = [
            // Cyrillic: a word against itself, its capitals and another word.
            ("\u{43d}\u{430}", "\u{43d}\u{430}", true, true, 4),
            ("\u{43d}\u{430}", "\u{41d}\u{410}", false, true, 4),
            ("\u{43d}\u{430}", "\u{43d}\u{43e}", false, false, 4),
            // An accented word against itself, its capitals and its bare letters.
            ("caf\u{e9}", "caf\u{e9}", true, true, 5),
            ("caf\u{e9}", "CAF\u{c9}", false, true, 5),
            ("caf\u{e9}", "cafe", false, false, 4),
            // Greek, ending in a final sigma, against itself and its capitals.
            ("\u{3c3}\u{3bf}\u{3c6}\u{3cc}\u{3c2}", "\u{3c3}\u{3bf}\u{3c6}\u{3cc}\u{3c2}", true, true, 10),
            ("\u{3c3}\u{3bf}\u{3c6}\u{3cc}\u{3c2}", "\u{3a3}\u{39f}\u{3a6}\u{38c}\u{3a3}", false, true, 10),
            // CJK, which has no case, against itself and a shorter word.
            ("\u{65e5}\u{672c}\u{8a9e}", "\u{65e5}\u{672c}\u{8a9e}", true, true, 9),
            ("\u{65e5}\u{672c}\u{8a9e}", "\u{65e5}\u{672c}", false, false, 6),
            ("na\u{ef}ve", "NA\u{cf}VE", false, true, 6),
            // A Deseret letter, four bytes, against its capital and itself.
            ("\u{10428}", "\u{10400}", false, true, 4),
            ("\u{10428}", "\u{10428}", true, true, 4),
        ];
        let found = |pattern: &Pattern, input: &str| -> Vec<(usize, usize)> {
            crate::scan(pattern, input.as_bytes()).iter().map(|s| (s.start(), s.end())).collect()
        };
        for (literal, text, exact, folded, utf8) in rows {
            let input = format!("x {text} y");
            let span = vec![(2, 2 + utf8)];
            for (source, expected) in [(format!("\"{literal}\""), exact), (format!("(?orbit:case \"{literal}\")"), folded)] {
                let pattern = parse(&source).unwrap_or_else(|e| panic!("{source}: {e:?}"));
                let want = if expected { span.clone() } else { Vec::new() };
                assert_eq!(found(&pattern, &input), want, "{source} over {input:?}");
                let by_engine: Vec<(usize, usize)> = crate::nfa::scan_nfa(&pattern, input.as_bytes())
                    .expect("the single-pass engine takes a literal")
                    .iter()
                    .map(|s| (s.start(), s.end()))
                    .collect();
                assert_eq!(by_engine, want, "{source} over {input:?}, by the engine alone");
            }
            let escaped = crate::escape(text);
            let pattern = parse(&escaped).unwrap_or_else(|e| panic!("{escaped}: {e:?}"));
            assert_eq!(found(&pattern, &input), span, "{escaped} over {input:?}");
        }
    }
}

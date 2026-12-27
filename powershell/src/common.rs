//! What the cmdlets share: the error records for failures, the warning for a
//! binary file, match offsets in UTF-16 code units, and parsed values as the
//! .NET types that hold them.

use pwrs::prelude::*;
pub(crate) use trex::encoding::{OffsetUnit, Offsets};

/// A failure the caller can fix by changing an argument: a pattern that does
/// not parse, a declaration refused, a name nothing declares. It reaches a
/// script as a System.ArgumentException, and a cmdlet that returns it ends
/// the command, as a parameter PowerShell refuses does.
pub(crate) fn arg_err(id: &str, message: impl Into<String>) -> PsError {
    PsError::new(ErrorCategory::InvalidArgument, id, message.into()).with_exception("System.ArgumentException").terminating()
}

/// `e` as an error about one item among many: written, and the command goes
/// on with the next.
pub(crate) fn going_on(mut e: PsError) -> PsError {
    e.terminating = false;
    e
}

/// What stopped a reading of an input, by its kind: bytes that break the
/// format, or a setting the reading does not take, as a
/// System.ArgumentException; memory the system refused as a
/// System.InsufficientMemoryException; and a spill store the system refused
/// as a System.IO.IOException. Each has the reading's words, and the two
/// refusals the category ResourceUnavailable.
pub(crate) fn reading_err(id: &str, e: trex::spill::ReadError) -> PsError {
    use trex::spill::ReadErrorKind;
    match e.kind() {
        ReadErrorKind::Invalid => PsError::new(ErrorCategory::InvalidArgument, id, String::from(e)).with_exception("System.ArgumentException"),
        ReadErrorKind::Memory => PsError::new(ErrorCategory::ResourceUnavailable, id, String::from(e)).with_exception("System.InsufficientMemoryException"),
        ReadErrorKind::Store => PsError::new(ErrorCategory::ResourceUnavailable, id, String::from(e)).with_exception("System.IO.IOException"),
    }
}

/// [`reading_err`] of the file at `path`, whose words the path leads.
pub(crate) fn file_reading_err(id: &str, path: &str, e: trex::spill::ReadError) -> PsError {
    use trex::spill::ReadError;
    let named = match e {
        ReadError::Invalid(words) => ReadError::Invalid(format!("{path}: {words}")),
        ReadError::Refused { refused, words } => ReadError::Refused { refused, words: format!("{path}: {words}") },
    };
    reading_err(id, named)
}

/// The .NET exception an io error reaches a script as, the type .NET's own
/// file calls throw for it: System.IO.FileNotFoundException where the file
/// is not there, System.UnauthorizedAccessException where the system refused
/// access, and System.IO.IOException for anything else.
pub(crate) fn io_exception(e: &std::io::Error) -> &'static str {
    match e.kind() {
        std::io::ErrorKind::NotFound => "System.IO.FileNotFoundException",
        std::io::ErrorKind::PermissionDenied => "System.UnauthorizedAccessException",
        _ => "System.IO.IOException",
    }
}

/// A file the module could not write, reported against `shown`, its path, as
/// the exception [`io_exception`] names for `e`.
pub(crate) fn write_err(id: &str, shown: &str, e: &std::io::Error) -> PsError {
    PsError::new(ErrorCategory::WriteError, id, format!("{shown}: {e}")).with_exception(io_exception(e))
}

/// A record unit that could not read an input's records: the entry unit's
/// log reading reports a store it could not make, write or read. It reaches a
/// script as a System.IO.IOException.
pub(crate) fn records_err(message: String) -> PsError {
    PsError::new(ErrorCategory::ReadError, "TrexRecords", message).with_exception("System.IO.IOException")
}

/// A pattern that did not parse, naming the byte the parser stopped at.
pub(crate) fn parse_err(source: &str, e: &trex::ParseError) -> PsError {
    arg_err("TrexPatternError", format!("pattern error at byte {} of '{source}': {}", e.pos, e.msg))
}

/// The error for a pattern that cannot match in text, which is how a search
/// here reads its input: it names the file that the pattern is for and what
/// lists such a file. `None` for a pattern of text.
pub(crate) fn refusal_over_text(pattern: &trex::ast::Pattern) -> Option<PsError> {
    let why = trex::engine::refusal_over_text(pattern)?;
    Some(arg_err("TrexPatternReadsALayout", format!("{why}; Get-TrexToken lists the contents of such a file")))
}

/// `pattern`, where it can match in text; else [`refusal_over_text`]'s error.
pub(crate) fn over_text(pattern: trex::ast::Pattern) -> PsResult<trex::ast::Pattern> {
    match refusal_over_text(&pattern) {
        Some(why) => Err(why),
        None => Ok(pattern),
    }
}

/// A declaration the atom set refused, with TREX's own account of why.
pub(crate) fn shape_err(e: &trex::ShapeError) -> PsError {
    arg_err("TrexDeclarationError", e.msg.clone())
}

/// A file the scan could not read, reported against its path. It reaches a
/// script as a System.IO.IOException; [`read_io_err`] types an io error by
/// what the system said.
pub(crate) fn read_err(path: &str, e: impl std::fmt::Display) -> PsError {
    PsError::new(ErrorCategory::ReadError, "TrexRead", format!("{path}: {e}")).with_exception("System.IO.IOException")
}

/// [`read_err`] for an io error, as the exception [`io_exception`] names
/// for it.
pub(crate) fn read_io_err(path: &str, e: &std::io::Error) -> PsError {
    read_err(path, e).with_exception(io_exception(e))
}

/// The warning a cmdlet writes when a file it was given holds a NUL byte and
/// so is not read.
pub(crate) fn binary_notice(path: &str) -> String {
    format!("{path} holds a NUL byte and is binary; -Binary reads it")
}

/// [`binary_notice`] of a cmdlet without -Binary, which reads the bytes of
/// such a file through an input that maps it.
pub(crate) fn binary_file_notice(path: &str) -> String {
    format!("{path} holds a NUL byte and is binary; -Input (New-TrexInput -Path FILE -Map) reads its bytes")
}

/// [`binary_notice`] of the array given to -InputBytes, of a cmdlet without
/// -Binary.
pub(crate) const BINARY_ARRAY_NOTICE: &str =
    "-InputBytes holds a NUL byte and is binary; -Bytes reads it, with the pattern read as a regular expression";

/// What a walk opens: `opts`, or under a raw search, whose every other file is
/// one input, file archives alone, as `--bytes` reads them. `binary` says that
/// the cmdlet reads binary files too, as every raw search does.
pub(crate) fn walk_under(
    mut opts: trex::files::WalkOptions,
    raw: Option<trex::files::ReadAs>,
    binary: bool,
) -> trex::files::WalkOptions {
    opts.archives_only = raw.is_some();
    opts.contents = trex::files::Contents::for_search(binary || raw.is_some());
    opts
}

/// What -First, -Skip and -IncludeTotalCount leave of the records one call of
/// a cmdlet makes, counted across every input it reads, so -First 10 over a
/// directory is ten records and not ten a file.
#[derive(Default)]
pub(crate) struct Pager {
    skip: u64,
    first: u64,
    total: bool,
    seen: u64,
}

impl Pager {
    /// The page this call asks for, of a cmdlet declaring `supports_paging`.
    pub(crate) fn of(ps: &Pipeline<'_>) -> PsResult<Pager> {
        let paging = ps.paging()?;
        Ok(Pager { skip: paging.skip, first: paging.first, total: paging.include_total_count, seen: 0 })
    }

    /// Counts the next record, and says whether it is on the page.
    pub(crate) fn admits(&mut self) -> bool {
        let at = self.seen;
        self.seen += 1;
        at >= self.skip && at - self.skip < self.first
    }

    /// Of `records`, the next ones made, those on the page.
    pub(crate) fn page<T>(&mut self, records: Vec<T>) -> Vec<T> {
        records.into_iter().filter(|_| self.admits()).collect()
    }

    /// Whether the page is complete and no total is asked for, so nothing
    /// later needs reading.
    pub(crate) fn is_full(&self) -> bool {
        !self.total && self.seen >= self.skip.saturating_add(self.first)
    }

    /// Writes the total -IncludeTotalCount asks for, every record counted.
    pub(crate) fn finish(&self, ps: &Pipeline<'_>) -> PsResult<()> {
        if self.total {
            ps.write_total_count(self.seen, 1.0)?;
        }
        Ok(())
    }
}

/// Byte offsets of a text read as UTF-16 code-unit offsets, the unit .NET
/// indexes a string by, so `$text.Substring($m.Start, $m.Length)` is the
/// match. Bytes that are no UTF-8 count as the U+FFFD that shows them.
pub(crate) fn units_of(text: &[u8]) -> Offsets<'_> {
    Offsets::new(text, OffsetUnit::Utf16)
}

/// What a record's Bytes holds: `bytes` where a raw search read them, and
/// `$null` otherwise.
pub(crate) fn exact_bytes(raw: bool, bytes: &[u8]) -> PsResult<PsObject> {
    if raw { PsObject::from_slice(bytes) } else { Ok(PsObject::default()) }
}

/// Whether byte offset `at` of `text` is inside a character, a run of bytes
/// that one U+FFFD shows being a character too.
pub(crate) fn inside_character(text: &[u8], at: usize) -> bool {
    trex::encoding::char_start(text, at) != at
}

/// What a search over a string raises where a span starts or ends inside a
/// character, since a string has no offset there. It reaches a script as a
/// System.IO.InvalidDataException and ends the command, as a refused argument
/// does: the call needs the bytes or the file in place of the string.
pub(crate) fn split_character() -> PsError {
    PsError::new(
        ErrorCategory::InvalidData,
        "TrexSplitCharacter",
        "a span starts or ends inside a character, and a string has no offset there; read the bytes with -InputBytes, or the file with -Path",
    )
    .with_exception("System.IO.InvalidDataException")
    .terminating()
}

/// Refuse `m`, a match of `text`, a string's bytes, where it or a register it
/// bound starts or ends inside a character.
pub(crate) fn whole_characters(text: &[u8], m: &trex::Match) -> PsResult<()> {
    let captures = m.captures();
    let bound = captures.iter().chain(m.lists().flat_map(|(_, spans)| spans)).flat_map(|s| [s.start(), s.end()]);
    if [m.start, m.end].into_iter().chain(bound).any(|at| inside_character(text, at)) {
        return Err(split_character());
    }
    Ok(())
}

/// A decimal written out in digits: its sign, every digit as one integer,
/// and how many of the digits follow the point.
struct Digits {
    negative: bool,
    mantissa: u128,
    scale: u32,
}

/// The largest scale a `decimal` carries.
const DECIMAL_MAX_SCALE: usize = 28;

/// `text` read as an optionally signed decimal of up to 28 places whose
/// digits fit 128 bits, or none when it is another shape.
fn digits_of(text: &str) -> Option<Digits> {
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }
    if fraction.len() > DECIMAL_MAX_SCALE {
        return None;
    }
    let mut mantissa: u128 = 0;
    for b in whole.bytes().chain(fraction.bytes()) {
        if !b.is_ascii_digit() {
            return None;
        }
        mantissa = mantissa.checked_mul(10)?.checked_add(u128::from(b - b'0'))?;
    }
    Some(Digits { negative, mantissa, scale: fraction.len() as u32 })
}

/// `d` as a `long`, where it has no places and fits one.
fn whole_i64(d: &Digits) -> Option<i64> {
    if d.scale != 0 {
        return None;
    }
    if d.negative {
        if d.mantissa <= 1u128 << 63 { Some((d.mantissa as i128).wrapping_neg() as i64) } else { None }
    } else if d.mantissa <= i64::MAX as u128 {
        Some(d.mantissa as i64)
    } else {
        None
    }
}

/// `d` as a `decimal`, where its digits fit the 96 bits one carries.
fn decimal_of(d: &Digits) -> Option<PsDecimal> {
    if d.mantissa >> 96 != 0 {
        return None;
    }
    let lo = d.mantissa as u32 as i32;
    let mid = (d.mantissa >> 32) as u32 as i32;
    let hi = (d.mantissa >> 64) as u32 as i32;
    let sign = if d.negative && d.mantissa != 0 { 1u32 << 31 } else { 0 };
    Some(PsDecimal::from_bits(lo, mid, hi, (sign | (d.scale << 16)) as i32))
}

/// The longest text a `long` or a `decimal` is read from. A `decimal` holds
/// 29 digits and 28 places, so a number whose digits are written out longer
/// than this fits neither.
const PLAIN_LONGEST: usize = 64;

/// `text`, a number as TREX writes one, in digits or as digits and a power
/// of ten, as the .NET value that holds it exactly: a `long` when it is a
/// whole number that fits one, a `decimal` when its digits fit one, and the
/// nearest `double` past both, the only one of the three that rounds.
pub(crate) fn number(text: &str) -> PsResult<PsObject> {
    let Some(value) = trex::typed::number_value(text) else {
        return Err(arg_err("TrexValue", format!("{text:?} is not a number")));
    };
    if let Some(d) = value.plain_text(PLAIN_LONGEST).as_deref().and_then(digits_of) {
        if let Some(n) = whole_i64(&d) {
            return n.into_ps();
        }
        if let Some(dec) = decimal_of(&d) {
            return dec.into_ps();
        }
    }
    value.nearest_f64().into_ps()
}

/// The ticks between 0001-01-01 and the Unix epoch, which .NET counts a
/// `DateTime` from.
const EPOCH_TICKS: i128 = 621_355_968_000_000_000;

/// The last tick a `DateTimeOffset` holds, 9999-12-31 23:59:59.9999999.
const MAX_TICKS: i128 = 3_155_378_975_999_999_999;

/// A decimal written with its repeating digits bracketed, `2.(3)` or
/// `0.1(6)`, as the `decimal` nearest it: as many places as a `decimal`
/// holds at its magnitude, the last one rounded, and a `double` where the
/// whole part alone is past what a `decimal` holds.
pub(crate) fn repeating(text: &str) -> PsResult<PsObject> {
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let Some((head, cycle)) = unsigned.strip_suffix(')').and_then(|t| t.split_once('(')) else {
        return number(text);
    };
    let (whole, fixed) = head.split_once('.').unwrap_or((head, ""));
    if cycle.is_empty() || !whole.bytes().chain(fixed.bytes()).chain(cycle.bytes()).all(|b| b.is_ascii_digit()) {
        return Err(arg_err("TrexValue", format!("{text:?} is not a repeating decimal")));
    }
    // One digit past the most places a decimal carries, so the last place
    // kept is rounded by the digit after it. A repeating tail is never
    // exactly half, so that one digit decides.
    let fraction: String = fixed.chars().chain(cycle.chars().cycle()).take(DECIMAL_MAX_SCALE + 1).collect();
    for scale in (0..=DECIMAL_MAX_SCALE).rev() {
        let Some(mut d) = digits_of(&format!("{whole}.{}", &fraction[..scale])) else {
            continue;
        };
        let Some(mantissa) = d.mantissa.checked_add(u128::from(fraction.as_bytes()[scale] >= b'5')) else {
            continue;
        };
        d.mantissa = mantissa;
        d.negative = negative;
        if let Some(dec) = decimal_of(&d) {
            return dec.into_ps();
        }
    }
    number(&format!("{}{whole}.{fraction}", if negative { "-" } else { "" }))
}

/// A duration of `ns` nanoseconds, written in digits with or without a
/// fraction, as a `TimeSpan`, which counts in units of 100 nanoseconds and
/// drops the remainder; a duration past a `TimeSpan`'s range is returned as
/// its number of nanoseconds.
pub(crate) fn duration(ns: &str) -> PsResult<PsObject> {
    let whole = match ns.split_once('.') {
        Some((w, _)) => w,
        None => ns,
    };
    let Some(d) = digits_of(whole) else {
        return number(ns);
    };
    let ticks = (d.mantissa / 100) as i128;
    let ticks = if d.negative { -ticks } else { ticks };
    if (i128::from(i64::MIN)..=i128::from(i64::MAX)).contains(&ticks) {
        PsTimeSpan::from_ticks(ticks as i64).into_ps()
    } else {
        number(ns)
    }
}

/// The value a register of `kind` bound, parsed as TREX's own predicates read
/// it, as the .NET type [`typed_value`] gives it; `$null` where the text does
/// not parse as the kind or the kind carries no value.
pub(crate) fn value_of(kind: trex::token::TokenKind, text: &str) -> PsResult<PsObject> {
    match trex::typed::value_of(kind, text) {
        Some(v) => typed_value(kind, &v),
        None => Ok(PsObject::default()),
    }
}

/// [`value_of`] for a token's bytes at a place in its stream: a sample's
/// value is read from its bytes under its form, a pixel's as its hex color, an
/// instruction's as its listing text decoded under its section's layout, and
/// any other kind's from its bytes as text.
pub(crate) fn value_of_token(
    kind: trex::token::TokenKind,
    bytes: &[u8],
    at: Option<trex::typed::TokenAt<'_>>,
) -> PsResult<PsObject> {
    match trex::typed::value_of_token(kind, bytes, at) {
        Some(v) => typed_value(kind, &v),
        None => Ok(PsObject::default()),
    }
}


/// A value TREX parsed from a token of `kind`, as the .NET type that holds
/// it: a whole number as `long`, any other number, a size, a percentage, an
/// amount of money or a quantity in its family's base unit as `decimal`, a
/// duration as `TimeSpan`, an instant as a UTC `DateTimeOffset`, an address,
/// a block or a text as the canonical text TREX compares, and a version as
/// its numbers joined by dots, with any pre-release after a dash. `$null`
/// where a time names no date.
pub(crate) fn typed_value(kind: trex::token::TokenKind, v: &trex::typed::TypedValue) -> PsResult<PsObject> {
    use trex::typed::TypedValue as V;
    match v {
        V::Num(d) if kind == trex::token::TokenKind::Duration => duration(&d.to_text()),
        V::Num(d) => number(&d.to_text()),
        V::Quantity(_, base) => number(&base.to_text()),
        V::Instant(civil) => match civil.epoch(trex::Clock::current()) {
            Some((secs, nanos)) => {
                let ticks = i128::from(secs) * 10_000_000 + i128::from(nanos / 100) + EPOCH_TICKS;
                if (0..=MAX_TICKS).contains(&ticks) {
                    PsDateTimeOffset::new(ticks as i64, 0).into_ps()
                } else {
                    Ok(PsObject::default())
                }
            }
            None => Ok(PsObject::default()),
        },
        V::Ip(ip) => ip.to_string().into_ps(),
        V::Cidr(ip, bits) => format!("{ip}/{bits}").into_ps(),
        V::Version(version) => version.to_text().into_ps(),
        V::Text(s) => s.clone().into_ps(),
        V::Family(v6) => (if *v6 { "v6" } else { "v4" }).to_string().into_ps(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each byte's UTF-16 offset is the same whether the bytes are asked for
    /// in descending or in ascending order, over characters of one, two,
    /// three and four bytes, the last a surrogate pair in UTF-16.
    #[test]
    fn utf16_offsets_read_alike_in_either_direction() {
        let text = "a\u{e9}\u{20ac}\u{1f600}b";
        let at = [(0, 0), (1, 1), (3, 2), (6, 3), (10, 5), (11, 6)];
        let mut units = units_of(text.as_bytes());
        for &(byte, unit) in at.iter().rev() {
            assert_eq!(units.at(byte), unit, "backward to byte {byte}");
        }
        for &(byte, unit) in &at {
            assert_eq!(units.at(byte), unit, "forward to byte {byte}");
        }
        assert_eq!(text.encode_utf16().count(), 6);
    }
}

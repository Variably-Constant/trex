//! The fine structure of the numbers a span writes: the finest place any of
//! them writes a digit at, the step every value is a whole multiple of, and
//! how often each digit leads, read against the leading-digit law (Benford's
//! law).
//!
//! Each of the three is a monoid, so [`NumberProfile`] folds over any span at
//! every grain and joins across the cores in any grouping. The finest place is
//! a minimum, and the leading digits are nine counts that add. The step is a
//! greatest common divisor. Every value a decimal number writes is a whole
//! number times a power of ten, so a step is held as its part prime to ten,
//! with its powers of two and five apart, and two steps join by the divisor of
//! those parts and the lower of each power: `1e999999` and `0.001` join in a
//! few operations, and no zero between them is written.
//!
//! A number is read as the lexer writes one: an optional sign, decimal digits
//! with one `_` between two of them, a fraction and an exponent of at most
//! eighteen digits. A value written with a `0x`, `0b` or `0o` prefix is read
//! through [`crate::typed::number_value`], and its finest place is the units,
//! or the last digit of the fraction its value has. A number whose text reads
//! neither way is counted as unread.
//!
//! A number is also the value a unit of a cut carries: a PCM sample, a pixel's
//! channel, a binary value of a mesh file or a DICOM data set, an integer or
//! real cell of a database row, a rowid, a field of the bits cut or a MIDI
//! event's value, read by [`NumberProfile::of_unit`]. An integer reads its value as written, and a
//! float reads the shortest decimal that reads back to it, as the value of a
//! float token does everywhere else, so a float writes and steps as the text
//! of it. The integers of these units also keep the OR of their magnitudes,
//! whose lowest and highest bits set are the bits their values use.

use std::cmp::Ordering;

use crate::ast::Grain;
use crate::bits::Atoms;
use crate::lattice::{CHUNK, Leaves, Pyramid, number_pyramid, numbers_bytes};
use crate::lens::Reading;
use crate::profile::{AxisCtx, AxisProfile};
use crate::set_once::SetOnce;
use crate::spill::ReadError;
use crate::token::{Token, TokenKind};

/// The share of numbers the leading-digit law gives the leading digit
/// `digit`, from 1 to 9: `log10(1 + 1/digit)`.
#[must_use]
pub fn leading_law_share(digit: u8) -> f64 {
    debug_assert!((1..=9).contains(&digit), "a leading digit is 1 to 9");
    (1.0 + 1.0 / f64::from(digit)).log10()
}

/// The kinds of unit a number is read from, in the order
/// [`UnitNumbers::kinds`] counts them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NumberKind {
    /// A number of text, as the lexer writes one.
    Text,
    /// A PCM sample.
    Sample,
    /// One channel of a pixel, alpha among them.
    Pixel,
    /// A binary value of a mesh file or a DICOM data set.
    Value,
    /// An integer cell of a database row.
    Integer,
    /// A real cell of a database row.
    Real,
    /// The rowid of a database row, or of an index entry.
    Rowid,
    /// A field of the bits cut.
    Atom,
    /// A MIDI event's value.
    Event,
}

impl NumberKind {
    /// Every kind, in the order of its count.
    pub const ALL: [NumberKind; 9] = [
        NumberKind::Text,
        NumberKind::Sample,
        NumberKind::Pixel,
        NumberKind::Value,
        NumberKind::Integer,
        NumberKind::Real,
        NumberKind::Rowid,
        NumberKind::Atom,
        NumberKind::Event,
    ];

    /// The kind's name, as a report writes it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            NumberKind::Text => "text",
            NumberKind::Sample => "sample",
            NumberKind::Pixel => "pixel",
            NumberKind::Value => "value",
            NumberKind::Integer => "integer",
            NumberKind::Real => "real",
            NumberKind::Rowid => "rowid",
            NumberKind::Atom => "atom",
            NumberKind::Event => "event",
        }
    }
}

/// What the numbers of a span share below their values. A number is a text
/// number token, or a value a cut's unit carries: a PCM sample, a pixel's
/// channel, a binary value of a mesh file or a DICOM data set, an integer or
/// real cell of a database row, a rowid, a field of the bits cut or a MIDI
/// event's value, read by [`NumberProfile::of_unit`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NumberProfile {
    /// Numbers read, the unread ones among them.
    pub count: u64,
    /// Numbers whose text does not read as a number, or that are floats of
    /// no finite value.
    pub unread: u64,
    /// The power of ten of the finest digit a number writes, its trailing
    /// zeros among its digits: `-2` for `12.50` and `2` for `1.5e3`. `None`
    /// where no number reads.
    pub finest: Option<i64>,
    /// The largest value every number is a whole multiple of. `None` where
    /// every number that reads is zero, or none reads.
    pub step: Option<Step>,
    /// How many nonzero numbers lead with each digit, 1 to 9 in order.
    pub leading: [u64; 9],
    /// What the numbers read from units that are not text add, `None` where
    /// every number is of text.
    pub units: Option<Box<UnitNumbers>>,
}

/// What the numbers a span reads from units that are not text add to its
/// reading.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnitNumbers {
    /// How many numbers were read from each kind of unit, in the order of
    /// [`NumberKind::ALL`], text's among them always zero.
    pub kinds: [u64; NumberKind::ALL.len()],
    /// The OR of the magnitudes of the integers among them, `0` where none was
    /// read or every one is zero.
    pub or_bits: u64,
}

impl NumberProfile {
    /// The reading of one number token's text.
    #[must_use]
    pub fn of_number(text: &[u8]) -> NumberProfile {
        text_number(text)
    }

    /// The reading of every number the unit of `kind` whose bytes are `bytes`
    /// carries: a text number token's text, and the value or the values of a
    /// unit a cut reads, a pixel's one for each of its channels. A unit that
    /// carries no number, or whose bytes do not read as one, reads as none.
    #[must_use]
    pub fn of_unit(kind: TokenKind, bytes: &[u8]) -> NumberProfile {
        let mut profile = NumberProfile::default();
        profile.add_unit(kind, bytes);
        profile
    }

    /// Joins the numbers the unit of `kind` whose bytes are `bytes` carries, as
    /// [`NumberProfile::of_unit`] reads them, onto this reading.
    pub fn add_unit(&mut self, kind: TokenKind, bytes: &[u8]) {
        match kind {
            TokenKind::Number => match whole_text(bytes) {
                Some(value) => self.add_value(value),
                None => self.absorb(&NumberProfile::of_number(bytes)),
            },
            TokenKind::Sample(form) => {
                if let Some(value) = form.value(bytes) {
                    self.add_sample(value, NumberKind::Sample);
                }
            }
            TokenKind::Value(form) => {
                if let Some(value) = form.value(bytes) {
                    self.add_sample(value, NumberKind::Value);
                }
            }
            TokenKind::Pixel(form) => {
                for channel in 0..form.channels() as usize {
                    if let Some(value) = form.channel(bytes, channel) {
                        self.add_whole(u64::from(value), NumberKind::Pixel);
                    }
                }
            }
            TokenKind::Cell(crate::rows::Storage::Integer | crate::rows::Storage::Real) => match crate::rows::cell_at(bytes, 0) {
                Some((crate::rows::Value::Int(value), _)) => self.add_whole(value.unsigned_abs(), NumberKind::Integer),
                Some((crate::rows::Value::Real(value), _)) => self.add_float(value, NumberKind::Real),
                _ => {}
            },
            TokenKind::Rowid => {
                if let Some(value) = crate::rows::rowid_at(bytes, 0) {
                    self.add_whole(value.unsigned_abs(), NumberKind::Rowid);
                }
            }
            TokenKind::Atom(form) => {
                if let Some(value) = form.value(bytes) {
                    self.add_whole(value.unsigned_abs() as u64, NumberKind::Atom);
                }
            }
            TokenKind::Event(_) => {
                if let Some(crate::typed::TypedValue::Num(value)) = crate::events::event_at(bytes, 0).and_then(|event| event.value_of(bytes)) {
                    self.absorb(&text_number(value.to_text().as_bytes()).counted_as(NumberKind::Event));
                }
            }
            _ => {}
        }
    }

    /// Joins one whole number of magnitude `v` from a unit of `kind`: its finest
    /// digit is its last, its step is its own value and the OR of its magnitude
    /// is itself. Zero writes a place, no step and no leading digit.
    fn add_whole(&mut self, v: u64, kind: NumberKind) {
        let units = self.units.get_or_insert_with(Box::default);
        units.kinds[kind as usize] += 1;
        units.or_bits |= v;
        self.add_value(v);
    }

    /// Joins one whole number of magnitude `v`: its finest digit is its last and
    /// its step is its own value. Zero writes a place, no step and no leading
    /// digit.
    fn add_value(&mut self, v: u64) {
        self.count += 1;
        self.finest = Some(self.finest.map_or(0, |place| place.min(0)));
        let Some(digits) = v.checked_ilog10() else { return };
        self.leading[(v / 10u64.pow(digits) - 1) as usize] += 1;
        match &mut self.step {
            // Every whole number is a multiple of a step with no prime part, no
            // power of two above none and no power of five above none.
            Some(Step { prime_part: Whole::Small(1), twos: i64::MIN..=0, fives: i64::MIN..=0 }) => {}
            Some(step) => *step = step.join(&Step::of_whole(v)),
            none => *none = Some(Step::of_whole(v)),
        }
    }

    /// Joins one float from a unit of `kind`, read in the form every float is.
    fn add_float(&mut self, value: f64, kind: NumberKind) {
        self.absorb(&NumberProfile::of_float(value, FLOAT_FORM).counted_as(kind));
    }

    /// Joins one sample's value from a unit of `kind`: a whole number for an
    /// integer, a float otherwise.
    fn add_sample(&mut self, value: crate::samples::SampleValue, kind: NumberKind) {
        match value {
            crate::samples::SampleValue::Int(value) => self.add_whole(value.unsigned_abs(), kind),
            crate::samples::SampleValue::Float(value) => self.add_float(value, kind),
        }
    }

    /// The reading of numbers that are no text's, every one of them counted as
    /// one of `kind`'s.
    fn counted_as(mut self, kind: NumberKind) -> NumberProfile {
        let mut units = UnitNumbers::default();
        units.kinds[kind as usize] = self.count;
        self.units = Some(Box::new(units));
        self
    }

    /// How many numbers were read from units of `kind`.
    #[must_use]
    pub fn of_kind(&self, kind: NumberKind) -> u64 {
        match (&self.units, kind) {
            (None, NumberKind::Text) => self.count,
            (None, _) => 0,
            (Some(units), NumberKind::Text) => self.count - units.kinds.iter().sum::<u64>(),
            (Some(units), _) => units.kinds[kind as usize],
        }
    }

    /// The OR of the magnitudes of the integers read from units that are not
    /// text, `0` where none was read or every one is zero.
    #[must_use]
    pub fn or_bits(&self) -> u64 {
        self.units.as_ref().map_or(0, |units| units.or_bits)
    }

    /// How many numbers read as numbers.
    #[must_use]
    pub fn read(&self) -> u64 {
        self.count - self.unread
    }

    /// How many numbers read as zero.
    #[must_use]
    pub fn zeros(&self) -> u64 {
        self.read() - self.leading.iter().sum::<u64>()
    }

    /// The most decimal places a number writes: the digits after the point of
    /// the finest one, `2` for `12.50`, and `0` where the finest digit is a
    /// whole one.
    #[must_use]
    pub fn decimals(&self) -> u64 {
        match self.finest {
            Some(place) if place < 0 => place.unsigned_abs(),
            Some(_) | None => 0,
        }
    }

    /// The mean distance between each leading digit's share of the nonzero
    /// numbers and the share the leading-digit law gives it: `0` where they
    /// agree, and `None` where no number is nonzero.
    #[must_use]
    pub fn leading_law_distance(&self) -> Option<f64> {
        let total: u64 = self.leading.iter().sum();
        if total == 0 {
            return None;
        }
        let total = total as f64;
        let distance: f64 = (1..=9u8)
            .map(|digit| (self.leading[usize::from(digit - 1)] as f64 / total - leading_law_share(digit)).abs())
            .sum();
        Some(distance / 9.0)
    }

    /// How many low bits are zero in every nonzero integer read from a unit
    /// that is not text, `None` where none was read. A sample of a wide form
    /// that uses few of its bits leaves the rest of them zero.
    #[must_use]
    pub fn low_zero_bits(&self) -> Option<u32> {
        (self.or_bits() != 0).then(|| self.or_bits().trailing_zeros())
    }

    /// How many bits the largest of the nonzero integers read from a unit
    /// that is not text takes, its magnitude's: a sample that stays under
    /// half its range leaves the top bit of its form unset. `None` where none
    /// was read.
    #[must_use]
    pub fn high_bits(&self) -> Option<u32> {
        (self.or_bits() != 0).then(|| u64::BITS - self.or_bits().leading_zeros())
    }

    /// The line a report gives the integers read from units that are not
    /// text, out of `width` bits where the cut declares one: the lowest and
    /// the highest bit any of their magnitudes sets. `None` where none was
    /// read.
    #[must_use]
    pub fn integer_line(&self, width: Option<u32>) -> Option<String> {
        let (low, high) = (self.low_zero_bits()?, self.high_bits()?);
        let of = width.map_or(String::new(), |width| format!(" of {width}"));
        Some(format!("integers: bits {low} to {}{of} used", high - 1))
    }

    /// The line a report gives the units the numbers were read from, each kind
    /// with how many numbers: `None` where every number was of text.
    #[must_use]
    pub fn kind_line(&self) -> Option<String> {
        let kinds: Vec<String> = NumberKind::ALL
            .into_iter()
            .filter(|kind| *kind != NumberKind::Text && self.of_kind(*kind) > 0)
            .map(|kind| format!("{} {}", kind.name(), self.of_kind(kind)))
            .collect();
        (!kinds.is_empty()).then(|| format!("by kind: {}", kinds.join(", ")))
    }

    /// How many bytes the reading holds past its own size: the digits of a
    /// step past two to the 64th, and what its numbers of other units than
    /// text add.
    #[must_use]
    pub(crate) fn held(&self) -> usize {
        let digits = match &self.step {
            Some(Step { prime_part: Whole::Big(limbs), .. }) => limbs.capacity() * std::mem::size_of::<u32>(),
            Some(_) | None => 0,
        };
        digits + if self.units.is_some() { std::mem::size_of::<UnitNumbers>() } else { 0 }
    }
}

impl AxisProfile for NumberProfile {
    fn identity() -> Self {
        NumberProfile::default()
    }

    fn combine(&self, other: &Self) -> Self {
        let mut both = self.clone();
        both.absorb(other);
        both
    }

    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        NumberProfile::of_unit(tok.kind, &ctx.bytes[tok.span()])
    }

    fn absorb(&mut self, other: &Self) {
        // A reading of no number adds nothing, as the identity does.
        if other.count == 0 {
            return;
        }
        self.count += other.count;
        self.unread += other.unread;
        self.finest = match (self.finest, other.finest) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (one, None) | (None, one) => one,
        };
        match (&mut self.step, &other.step) {
            (Some(a), Some(b)) => *a = a.join(b),
            (none @ None, Some(one)) => *none = Some(one.clone()),
            (_, None) => {}
        }
        for (all, more) in self.leading.iter_mut().zip(&other.leading) {
            *all += more;
        }
        if let Some(theirs) = &other.units {
            let ours = self.units.get_or_insert_with(Box::default);
            for (all, more) in ours.kinds.iter_mut().zip(&theirs.kinds) {
                *all += more;
            }
            ours.or_bits |= theirs.or_bits;
        }
    }

    fn of_run(_base: usize, toks: &[Token], ctx: &AxisCtx<'_>) -> Self {
        let mut all = NumberProfile::default();
        for tok in toks {
            all.add_unit(tok.kind, &ctx.bytes[tok.span()]);
        }
        all
    }
}

/// The magnitude of a whole number of text, its sign set aside: decimal digits
/// alone, nineteen at the most, or a `0x`, `0o` or `0b` prefix and digits of its
/// radix with one `_` between two of them, the number below two to the 64th.
/// `None` for any other text.
fn whole_text(text: &[u8]) -> Option<u64> {
    let unsigned = match text {
        [b'-' | b'+', rest @ ..] => rest,
        all => all,
    };
    let (bits, digits) = match unsigned {
        [b'0', b'x' | b'X', digits @ ..] => (4, digits),
        [b'0', b'o' | b'O', digits @ ..] => (3, digits),
        [b'0', b'b' | b'B', digits @ ..] => (1, digits),
        // Nineteen decimal digits are below two to the 64th.
        decimal if (1..=19).contains(&decimal.len()) => {
            return decimal.iter().try_fold(0u64, |value, &b| b.is_ascii_digit().then(|| value * 10 + u64::from(b - b'0')));
        }
        _ => return None,
    };
    let mut value = 0u64;
    let mut after_digit = false;
    for &b in digits {
        if b == b'_' {
            if !after_digit {
                return None;
            }
            after_digit = false;
            continue;
        }
        let digit = char::from(b).to_digit(1 << bits)?;
        if value >> (u64::BITS - bits) != 0 {
            return None;
        }
        value = (value << bits) | u64::from(digit);
        after_digit = true;
    }
    after_digit.then_some(value)
}

/// The reading of text as a decimal, a radix-prefixed or an exponent number,
/// the sign set aside; a text that does not read as one is one number unread.
fn text_number(text: &[u8]) -> NumberProfile {
    if let Some(value) = whole_text(text) {
        let mut profile = NumberProfile::default();
        profile.add_value(value);
        return profile;
    }
    let unsigned = match text {
        [b'-' | b'+', rest @ ..] => rest,
        all => all,
    };
    let profile = match unsigned {
        [b'0', b'x' | b'X' | b'b' | b'B' | b'o' | b'O', ..] => radix_profile(text),
        decimal => Notation::of(decimal).and_then(|notation| notation.profile()),
    };
    match profile {
        Some(profile) => profile,
        None => NumberProfile { count: 1, unread: 1, ..NumberProfile::default() },
    }
}

/// How a float's decimal is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FloatForm {
    /// The shortest decimal that reads back to it, as
    /// [`crate::typed::value_of_token`] reads a float.
    Shortest,
    /// Its exact value, a whole number times a power of two.
    Dyadic,
}

/// The form [`NumberProfile::of_unit`] reads a float in.
const FLOAT_FORM: FloatForm = FloatForm::Shortest;

impl NumberProfile {
    /// The reading of one float in `form`, as the text of one; a float of no
    /// finite value is one number unread.
    #[must_use]
    pub fn of_float(value: f64, form: FloatForm) -> NumberProfile {
        if !value.is_finite() {
            return NumberProfile { count: 1, unread: 1, ..NumberProfile::default() };
        }
        match form {
            FloatForm::Shortest => text_number(format!("{value}").as_bytes()),
            FloatForm::Dyadic => dyadic(value),
        }
    }
}

/// The reading of a finite float at its exact value, a whole number times a
/// power of two: the step is that value's own, its finest digit the place of
/// its last decimal digit, and its leading digit that of its exact decimal.
fn dyadic(value: f64) -> NumberProfile {
    let bits = value.abs().to_bits();
    let exponent = (bits >> 52) as i64;
    let fraction = bits & ((1u64 << 52) - 1);
    let (mantissa, power) = if exponent == 0 { (fraction, -1074) } else { (fraction | (1u64 << 52), exponent - 1075) };
    let zero = NumberProfile { count: 1, finest: Some(0), ..NumberProfile::default() };
    if mantissa == 0 {
        return zero;
    }
    let drop = mantissa.trailing_zeros();
    let (odd, power) = (mantissa >> drop, power + i64::from(drop));
    let mut profile = zero;
    profile.finest = Some(power.min(0));
    profile.leading[usize::from(leading_digit(odd, power, value) - 1)] = 1;
    let step = Step::of_whole(odd);
    profile.step = Some(Step { twos: step.twos + power, ..step });
    profile
}

/// The leading decimal digit of `odd` times two to `power`, where `value`
/// rounds to it.
fn leading_digit(odd: u64, power: i64, value: f64) -> u8 {
    // Where the number fits 128 bits it is written out exactly: a whole
    // number as it is, and a fraction as its numerator over a power of ten,
    // whose decimal digits are the numerator's.
    let exact = if (0..=74).contains(&power) {
        Some(u128::from(odd) << power)
    } else if (-30..0).contains(&power) {
        Some(u128::from(odd) * 5u128.pow((-power) as u32))
    } else {
        None
    };
    if let Some(n) = exact {
        return (n / 10u128.pow(n.ilog10())) as u8;
    }
    let shown = format!("{value:e}");
    match shown.bytes().find(u8::is_ascii_digit) {
        Some(digit) => digit - b'0',
        None => unreachable!("a nonzero float writes a digit"),
    }
}

/// How many tokens or positions one core reads at a time in [`of_tokens`] and
/// [`of_reading`].
const RUN: usize = 1 << 14;

/// Fills each place of `out` with what `read` reads for its index, across the
/// cores.
fn across_cores<T: Send + Sync>(out: &mut [T], read: impl Fn(usize) -> T + Send + Sync) {
    // A plan counts its items in a u32, and past that the count only sizes how
    // the work is shared, so it stops there.
    let batch = out.len().min(u32::MAX as usize) as u32;
    let plan = flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming);
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, out, 1, |base, places| {
        for (k, place) in places.iter_mut().enumerate() {
            *place = read(base + k);
        }
    });
}

/// From this many tokens [`of_tokens`] reads its runs across the cores while
/// the process's pool of workers is not up. A process starts the pool at its
/// first dispatch, and the start and what the pool then takes from the process
/// came to 1.46 ms on Zen3 and about 4 ms on pc2 under load. On pc2, read
/// across the cores, the numbers of the campaign heads took 0.07 to 1.7 ms less
/// than on one thread at 1 MB, 0.5 to 4.6 ms less at 4 MB and 6.8 to 28 ms less
/// at 16 MB: more than pc2's start from a log's 1.2 million tokens, and less at
/// every head of fewer than this many.
const COLD_ACROSS_FROM: usize = 1 << 20;

/// The number profile of `toks`, a lex of `bytes` or a cut's tokens over
/// them: each token's numbers read from its own bytes, in runs of tokens read
/// across the cores whose readings join in order, where the pool of workers is
/// up or the tokens are enough to repay starting it.
#[must_use]
pub fn of_tokens(bytes: &[u8], toks: &[Token]) -> NumberProfile {
    let ctx = AxisCtx::new(bytes);
    if toks.len() <= RUN || (toks.len() < COLD_ACROSS_FROM && !flynnel::sched::arena::global_local_arena_started()) {
        return crate::profile::fold_tokens(0, toks, &ctx);
    }
    tokens_in_runs(toks, &ctx)
}

/// [`of_tokens`] in runs of tokens across the cores, whatever their count.
fn tokens_in_runs(toks: &[Token], ctx: &AxisCtx<'_>) -> NumberProfile {
    let mut runs = vec![NumberProfile::default(); toks.len().div_ceil(RUN)];
    across_cores(&mut runs, |k| crate::profile::fold_tokens(k * RUN, &toks[k * RUN..((k + 1) * RUN).min(toks.len())], ctx));
    crate::profile::fold_profiles(&runs)
}

/// The lens the numbers of an input are read through where no lens is named:
/// `None` reads the input's default lex.
pub const NUMBERS_LENS: Option<&str> = None;

/// The numbers a lens's reading of an input carries.
pub struct LensNumbers {
    /// The numbers.
    pub profile: NumberProfile,
    /// The bits an integer of the cut's units is stored in, where the cut
    /// declares one width for all of them: a sample stream's depth, an image's
    /// channel depth, or the width of the bits cut's fields.
    pub width: Option<u32>,
    /// The lenses applied, in order, the cut last.
    pub path: Vec<&'static str>,
    /// The tiles of the reading's supertokens, where they were asked for and
    /// the cut has any.
    pub tiles: Option<Vec<LensTile>>,
}

/// The numbers of `bytes` read through `expr`, its cut lexing under `shapes`
/// with what `fields` says of the bytes; with `tiles`, those of each
/// supertoken's tile beside the whole's, where the cut has supertokens.
///
/// # Errors
///
/// Bytes no lens of `expr` reads, and a window of a reading that would not be
/// made.
pub fn of_lens(
    bytes: &crate::spill::Bytes,
    expr: &crate::lens::Expr,
    shapes: &crate::custom::ShapeSet,
    fields: &[crate::detect::Field],
    tiles: bool,
) -> Result<LensNumbers, ReadError> {
    let reading = crate::lens::read_bytes(bytes, expr, shapes, fields)?;
    LensNumbers::of(&reading, of_reading(&reading)?, tiles)
}

/// [`of_lens`] of `x`, which is bytes or a [`crate::lattice::Input`]. Through an
/// `Input` the reading and its numbers are the ones its lattice keeps, made on
/// the first ask; over bytes they are made for the call.
///
/// # Errors
///
/// As [`of_lens`].
pub fn of_lens_in(
    x: &(impl crate::lattice::AsInput + ?Sized),
    expr: &crate::lens::Expr,
    shapes: &crate::custom::ShapeSet,
    fields: &[crate::detect::Field],
    tiles: bool,
) -> Result<LensNumbers, ReadError> {
    let reading = crate::lens::read_in(x, expr, shapes, fields)?;
    LensNumbers::of(&reading, reading.numbers()?, tiles)
}

impl LensNumbers {
    /// The numbers of `reading`, whose whole's are `profile`, with its tiles'
    /// where `tiles` asks for them.
    fn of(reading: &Reading, profile: NumberProfile, tiles: bool) -> Result<LensNumbers, ReadError> {
        let tiles = if tiles { tiles_of_reading(reading)? } else { None };
        Ok(LensNumbers { profile, width: integer_width(reading), path: reading.path.clone(), tiles })
    }
}

/// The bits an integer of `reading`'s units is stored in, where the cut
/// declares one width for all of them. A palette image's pixels read as its
/// palette's colors, so theirs is the colors' width.
fn integer_width(reading: &Reading) -> Option<u32> {
    match reading.layout? {
        crate::lens::Layout::Samples(layout) => (!layout.form.float()).then_some(u32::from(layout.depth)),
        crate::lens::Layout::Pixels(layout) => Some(match layout.palette {
            Some(palette) => palette.form(reading.bytes.as_slice()).bits(),
            None => u32::from(layout.depth),
        }),
        crate::lens::Layout::Bits(layout) => Some(layout.grid.width),
        _ => None,
    }
}

/// The numbers of the positions `lo..hi` of `atoms`, each read from the bytes a
/// view holds of it.
fn of_positions(atoms: &Atoms<'_>, lo: u64, hi: u64) -> Result<NumberProfile, ReadError> {
    let mut all = NumberProfile::default();
    if lo >= hi {
        return Ok(all);
    }
    let (held, kind) = atoms.held(lo, hi)?;
    for unit in held.chunks_exact(atoms.per_atom()) {
        all.add_unit(kind, unit);
    }
    Ok(all)
}

/// The number profile of a lens's reading: the numbers of its tokens, or,
/// where the reading keeps no token for a position (a samples, pixels or bits
/// layout), the numbers of its positions, in runs read across the cores.
///
/// # Errors
///
/// A palette index past the palette of an image.
pub fn of_reading(reading: &Reading) -> Result<NumberProfile, ReadError> {
    let Some(atoms) = reading.atoms() else {
        return Ok(of_tokens(reading.bytes.as_slice(), reading.flat_tokens()));
    };
    let len = atoms.len();
    let mut runs = vec![Ok(NumberProfile::default()); len.div_ceil(RUN as u64) as usize];
    across_cores(&mut runs, |k| of_positions(&atoms, (k * RUN) as u64, (((k + 1) * RUN) as u64).min(len)));
    let mut all = NumberProfile::default();
    for run in runs {
        all.absorb(&run?);
    }
    Ok(all)
}

impl Reading {
    /// The number profile of each whole [`CHUNK`] of the reading's bytes, each
    /// unit read into the chunk it starts in, or of each supertoken's tile at
    /// [`Grain::Super`], none where the cut makes no supertokens: made across
    /// the cores on the reading's first need, and kept.
    ///
    /// # Errors
    ///
    /// A palette index past the palette of an image, and at [`Grain::Super`] a
    /// view of every position that would not be made.
    pub fn number_profiles(&self, grain: Grain) -> Result<&Pyramid<NumberProfile>, ReadError> {
        let kept = &self.kept_numbers()[usize::from(grain == Grain::Super)];
        if let Some(pyramid) = kept.get() {
            return Ok(pyramid);
        }
        let made = match (self.atoms(), grain) {
            (Some(atoms), Grain::Super) => {
                let whole = atoms.whole().map_err(ReadError::Invalid)?;
                number_pyramid(whole.bytes.as_slice(), whole.flat_tokens(), Leaves::Units(whole.supertokens.as_slice()))
            }
            (Some(atoms), Grain::Byte | Grain::Token) => {
                let mut first = vec![Ok(NumberProfile::default()); self.bytes.len() / CHUNK];
                across_cores(&mut first, |chunk| of_positions(&atoms, atoms.first_at(chunk * CHUNK), atoms.first_at((chunk + 1) * CHUNK)));
                Pyramid::over(first.into_iter().collect::<Result<Vec<_>, _>>()?)
            }
            (None, Grain::Super) => number_pyramid(self.bytes.as_slice(), self.flat_tokens(), Leaves::Units(self.supertokens.as_slice())),
            (None, Grain::Byte | Grain::Token) => number_pyramid(self.bytes.as_slice(), self.flat_tokens(), Leaves::Chunks),
        };
        // A pyramid another caller made first is the one kept, and this one goes.
        if let Err(raced) = kept.set(made) {
            drop(raced);
        }
        Ok(kept.get().expect("a pyramid is kept, by this call or one before it"))
    }

    /// The numbers of the whole reading: those of its whole chunks, from
    /// [`Reading::number_profiles`], joined to those of the units that start past
    /// the last of them.
    ///
    /// # Errors
    ///
    /// As [`Reading::number_profiles`].
    pub fn numbers(&self) -> Result<NumberProfile, ReadError> {
        let pyramid = self.number_profiles(Grain::Byte)?;
        let past = pyramid.chunks() * CHUNK;
        let mut all = pyramid.run(0, pyramid.chunks());
        all.absorb(&match self.atoms() {
            Some(atoms) => of_positions(&atoms, atoms.first_at(past), atoms.len())?,
            None => {
                let toks = self.flat_tokens();
                let from = toks.partition_point(|t| t.start() < past);
                crate::profile::fold_tokens(from, &toks[from..], &AxisCtx::new(self.bytes.as_slice()))
            }
        });
        Ok(all)
    }

    /// How many bytes the numbers the reading keeps take.
    #[must_use]
    pub(crate) fn numbers_size(&self) -> usize {
        self.kept_numbers().iter().filter_map(SetOnce::get).map(numbers_bytes).sum()
    }
}

/// One supertoken of a lens's reading with the numbers of its tile, the
/// supertoken and the units back to the one before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LensTile {
    /// Where the tile starts, in the cut's positions: samples, pixels or
    /// atoms where the cut counts them, else bytes of what the cut read.
    pub start: usize,
    /// Where the tile ends.
    pub end: usize,
    /// The numbers of the tile.
    pub numbers: NumberProfile,
}

/// The tiles of a lens's reading, its supertokens with their numbers, in
/// order; the first tile reads from the reading's start. `None` where the cut
/// read units and made no supertokens of them, as the bits cut does; a reading
/// of no unit has no tile.
///
/// # Errors
///
/// A view of the whole reading that would not be made.
pub fn tiles_of_reading(reading: &Reading) -> Result<Option<Vec<LensTile>>, ReadError> {
    // A palette image's view holds its indexes past its pixels, which the
    // tiles end at.
    let (whole, per_position, len) = match reading.atoms() {
        Some(atoms) => {
            let per_position = atoms.per_atom();
            (atoms.whole().map_err(ReadError::Invalid)?, per_position, atoms.len() as usize * per_position)
        }
        None => (reading, 1, reading.bytes.len()),
    };
    let units = whole.supertokens.as_slice();
    if units.is_empty() {
        let reads_units = whole.flat_tokens().iter().any(Token::is_significant);
        return Ok((!reads_units).then(Vec::new));
    }
    let profiles = reading.number_profiles(Grain::Super)?;
    let tiles = crate::supertoken::tile_spans(units, len)
        .enumerate()
        .map(|(k, (start, end))| LensTile {
            start: start / per_position,
            end: end / per_position,
            numbers: profiles.chunk(k).expect("a leaf a supertoken").clone(),
        })
        .collect();
    Ok(Some(tiles))
}

/// The positions [`fold_reading`] views at a time.
const VIEW_POSITIONS: u64 = 1 << 16;

/// The numbers of a reading folded as `P`, position by position as
/// [`of_reading`] takes them, on one thread.
///
/// # Errors
///
/// A view the reading would not make, as [`crate::bits::Atoms::view`] refuses
/// it.
pub fn fold_reading<P: AxisProfile>(reading: &Reading) -> Result<P, ReadError> {
    let Some(atoms) = reading.atoms() else {
        return Ok(crate::profile::fold_tokens(0, reading.flat_tokens(), &AxisCtx::new(reading.bytes.as_slice())));
    };
    let (mut all, mut lo) = (P::identity(), 0);
    while lo < atoms.len() {
        let hi = (lo + VIEW_POSITIONS).min(atoms.len());
        let view = atoms.view(lo, hi)?;
        all = all.combine(&crate::profile::fold_tokens(0, view.flat_tokens(), &AxisCtx::new(view.bytes.as_slice())));
        lo = hi;
    }
    Ok(all)
}

/// The numbers of a pixel's channels read apart: the profile of each channel,
/// in the order a pixel stores them, as many as the widest pixel read holds.
/// A unit that is no pixel reads into the first channel's place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChannelNumbers {
    /// The profile of each channel.
    pub channels: [NumberProfile; 4],
}

impl AxisProfile for ChannelNumbers {
    fn identity() -> Self {
        ChannelNumbers::default()
    }

    fn combine(&self, other: &Self) -> Self {
        ChannelNumbers { channels: std::array::from_fn(|c| self.channels[c].combine(&other.channels[c])) }
    }

    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        let bytes = &ctx.bytes[tok.span()];
        match tok.kind {
            TokenKind::Pixel(form) => ChannelNumbers {
                channels: std::array::from_fn(|c| {
                    let mut channel = NumberProfile::default();
                    if let Some(value) = form.channel(bytes, c) {
                        channel.add_whole(u64::from(value), NumberKind::Pixel);
                    }
                    channel
                }),
            },
            kind => {
                let mut channels: [NumberProfile; 4] = Default::default();
                channels[0] = NumberProfile::of_unit(kind, bytes);
                ChannelNumbers { channels }
            }
        }
    }
}

/// The reading of a number written with a radix prefix, from its value: the
/// value's text read as a decimal number's, its finest place the units where
/// the value is whole. A number's text is ASCII, so text with any other byte
/// is no number. A hexadecimal floating literal [`hex_float_profile`] reads
/// is read from its digits, which gives the same reading.
fn radix_profile(text: &[u8]) -> Option<NumberProfile> {
    if let Some(profile) = hex_float_profile(text) {
        return Some(profile);
    }
    radix_text_profile(text)
}

/// The most hexadecimal digits, from the first nonzero one to the last digit,
/// whose value [`hex_float_profile`] reads: thirty-two make a whole number below
/// two to the 128th, and a binary128 value is written in twenty-nine.
const HEX_FLOAT_DIGITS: usize = 32;

/// The largest power of two, either way, that [`hex_float_profile`] reads a
/// value at. A binary128 value's least is two to the -16494th; past this power
/// a value's text runs to tens of thousands of digits.
const HEX_FLOAT_POWER: u64 = 1 << 15;

/// A hexadecimal floating literal, a sign allowed before it, as the whole
/// number its digits write, from the first nonzero one, and the power of two
/// it is scaled by: what [`crate::typed::number_value`] reads of it. `None` for
/// any other text, for a zero value, for more than [`HEX_FLOAT_DIGITS`] digits
/// and for a power past [`HEX_FLOAT_POWER`] either way.
fn hex_float_parts(text: &[u8]) -> Option<(u128, i64)> {
    let unsigned = match text {
        [b'-' | b'+', rest @ ..] => rest,
        all => all,
    };
    let [b'0', b'x' | b'X', body @ ..] = unsigned else { return None };
    let at = body.iter().position(|&b| matches!(b, b'p' | b'P'))?;
    let (mantissa, exponent) = (&body[..at], &body[at + 1..]);
    let (whole, fraction) = match mantissa.iter().position(|&b| b == b'.') {
        Some(dot) => (&mantissa[..dot], &mantissa[dot + 1..]),
        None => (mantissa, &mantissa[mantissa.len()..]),
    };
    let (mut value, mut written, mut fraction_digits) = (0u128, 0usize, 0i64);
    for (part, in_fraction) in [(whole, false), (fraction, true)] {
        // Hex digits with one `_` between two of them, or none at all.
        let mut after_digit = false;
        for &b in part {
            if b == b'_' {
                if !after_digit {
                    return None;
                }
                after_digit = false;
                continue;
            }
            let digit = char::from(b).to_digit(16)?;
            after_digit = true;
            fraction_digits += i64::from(in_fraction);
            if written > 0 || digit != 0 {
                written += 1;
                if written > HEX_FLOAT_DIGITS {
                    return None;
                }
                value = (value << 4) | u128::from(digit);
            }
        }
        if !part.is_empty() && !after_digit {
            return None;
        }
    }
    if value == 0 {
        return None;
    }
    let shift = exponent_of(exponent)?.checked_sub(4 * fraction_digits)?;
    (shift.unsigned_abs() <= HEX_FLOAT_POWER).then_some((value, shift))
}

/// [`radix_profile`] of a hexadecimal floating literal, read from the whole
/// number `m` its digits write and the power of two `shift` it is scaled by,
/// with no decimal text made of its value. Its step is `m`'s part prime to ten,
/// times its powers of five, and of two with `shift` added, its finest place the
/// lower of that power of two and the units, and its leading digit the one the
/// value's logarithm gives. `None` where [`hex_float_parts`] reads no value, and
/// where the value is so near a digit's edge that its text decides it.
fn hex_float_profile(text: &[u8]) -> Option<NumberProfile> {
    let (m, shift) = hex_float_parts(text)?;
    let lead = binary_leading_digit(m, shift)?;
    let twos = m.trailing_zeros();
    let (mut odd, power) = (m >> twos, shift + i64::from(twos));
    let mut fives = 0i64;
    while odd % 5 == 0 {
        odd /= 5;
        fives += 1;
    }
    // A value below two to the 64th is held in one word, as every whole is.
    let prime_part = if odd >> 64 == 0 {
        Whole::Small(odd as u64)
    } else {
        Whole::of_limbs(vec![odd as u32, (odd >> 32) as u32, (odd >> 64) as u32, (odd >> 96) as u32])
    };
    let mut profile =
        NumberProfile { count: 1, finest: Some(power.min(0)), step: Some(Step { prime_part, twos: power, fives }), ..NumberProfile::default() };
    profile.leading[usize::from(lead - 1)] = 1;
    Some(profile)
}

/// The leading decimal digit of `m` times two to `power`, read from the value's
/// logarithm: `None` where the value is within a billionth of a digit's edge,
/// which the logarithm's rounding could put on either side. Over the powers
/// [`hex_float_profile`] reads, that rounding moves the value by less than a
/// hundred-billionth.
fn binary_leading_digit(m: u128, power: i64) -> Option<u8> {
    let log = (m as f64).log10() + power as f64 * std::f64::consts::LOG10_2;
    let scaled = 10f64.powf(log - log.floor());
    let digit = scaled.floor();
    let margin = scaled * 1e-9;
    (scaled - digit > margin && digit + 1.0 - scaled > margin && (1.0..=9.0).contains(&digit)).then_some(digit as u8)
}

/// [`radix_profile`] read from the text of the value, which
/// [`crate::typed::number_value`] writes exactly: as many digits as the value
/// has, hundreds of them for `0x1p-1000`.
fn radix_text_profile(text: &[u8]) -> Option<NumberProfile> {
    if !text.is_ascii() {
        return None;
    }
    let ascii: String = text.iter().map(|&b| char::from(b)).collect();
    let shown = crate::typed::number_value(&ascii)?.to_text();
    let unsigned = match shown.as_bytes() {
        [b'-', rest @ ..] => rest,
        all => all,
    };
    let mut profile = Notation::of(unsigned)?.profile()?;
    profile.finest = profile.finest.map(|place| place.min(0));
    Some(profile)
}

/// A decimal number's text, its sign set aside: its whole digits and its
/// fraction's digits, each with any `_` between two digits still in it, and
/// its exponent.
struct Notation<'a> {
    whole: &'a [u8],
    fraction: &'a [u8],
    exponent: i64,
}

impl<'a> Notation<'a> {
    /// The parts of `text`, or `None` where it is no decimal number.
    fn of(text: &'a [u8]) -> Option<Notation<'a>> {
        let (mantissa, exponent) = match text.iter().position(|&b| b == b'e' || b == b'E') {
            Some(at) => (&text[..at], exponent_of(&text[at + 1..])?),
            None => (text, 0),
        };
        let (whole, fraction) = match mantissa.iter().position(|&b| b == b'.') {
            Some(at) => (&mantissa[..at], &mantissa[at + 1..]),
            None => (mantissa, &mantissa[mantissa.len()..]),
        };
        let written = (!whole.is_empty() || !fraction.is_empty()) && joined(whole) && joined(fraction);
        written.then_some(Notation { whole, fraction, exponent })
    }

    /// Each digit's value, the whole digits first, `_` set aside.
    fn digits(&self) -> impl Iterator<Item = u8> + '_ {
        self.whole.iter().chain(self.fraction).filter(|&&b| b != b'_').map(|&b| b - b'0')
    }

    /// The reading of the number, or `None` where a power of ten it is read
    /// at passes an `i64`.
    fn profile(&self) -> Option<NumberProfile> {
        let fraction_digits = self.fraction.iter().filter(|&&b| b != b'_').count() as i64;
        let place = self.exponent.checked_sub(fraction_digits)?;
        // The first nonzero digit, how many digits run from it to the last
        // nonzero one, and how many zeros follow that one.
        let (mut lead, mut len, mut zeros) = (0u8, 0usize, 0usize);
        for d in self.digits() {
            if lead == 0 && d == 0 {
                continue;
            }
            if lead == 0 {
                lead = d;
            }
            if d == 0 {
                zeros += 1;
            } else {
                len += zeros + 1;
                zeros = 0;
            }
        }
        let mut profile = NumberProfile { count: 1, finest: Some(place), ..NumberProfile::default() };
        if lead == 0 {
            return Some(profile);
        }
        profile.leading[usize::from(lead - 1)] = 1;
        let whole = Whole::of_digits(self.digits().skip_while(|&d| d == 0).take(len), len);
        profile.step = Some(Step::of(whole, place.checked_add(zeros as i64)?)?);
        Some(profile)
    }
}

/// An exponent's text: an optional sign, then decimal digits, at most
/// eighteen once leading zeros are set aside, as
/// [`crate::typed::number_value`] reads one.
fn exponent_of(text: &[u8]) -> Option<i64> {
    let (negative, digits) = match text {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        all => (false, all),
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let first = match digits.iter().position(|&b| b != b'0') {
        Some(at) => at,
        None => digits.len(),
    };
    let significant = &digits[first..];
    if significant.len() > 18 {
        return None;
    }
    let value = significant.iter().fold(0i64, |v, &b| v * 10 + i64::from(b - b'0'));
    Some(if negative { -value } else { value })
}

/// Whether `part` is empty, or decimal digits with one `_` between two of
/// them.
fn joined(part: &[u8]) -> bool {
    let mut after_digit = false;
    for &b in part {
        match b {
            b'0'..=b'9' => after_digit = true,
            b'_' if after_digit => after_digit = false,
            _ => return false,
        }
    }
    part.is_empty() || after_digit
}

/// The largest value every number of a span is a whole multiple of: a whole
/// number prime to ten, times two to the power `twos` and five to the power
/// `fives`, either power below zero for a fraction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    prime_part: Whole,
    twos: i64,
    fives: i64,
}

impl Step {
    /// The step of a nonzero `whole` times ten to `exp`, or `None` where a
    /// power passes an `i64`.
    fn of(whole: Whole, exp: i64) -> Option<Step> {
        let (prime_part, twos, fives) = whole.prime_to_ten();
        Some(Step { prime_part, twos: exp.checked_add(twos)?, fives: exp.checked_add(fives)? })
    }

    /// The step of the nonzero whole number `v`, itself.
    fn of_whole(v: u64) -> Step {
        let (prime_part, twos, fives) = Whole::Small(v).prime_to_ten();
        Step { prime_part, twos, fives }
    }

    /// The step of two spans together: the largest value both steps are
    /// whole multiples of.
    #[must_use]
    pub fn join(&self, other: &Step) -> Step {
        Step {
            prime_part: self.prime_part.gcd(&other.prime_part),
            twos: self.twos.min(other.twos),
            fives: self.fives.min(other.fives),
        }
    }

    /// Whether the step is a whole number, so every value it steps is too.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.twos >= 0 && self.fives >= 0
    }

    /// The step written as a decimal, `0.05`, `1500` or `1e-1000`, as
    /// [`crate::typed::Decimal`] writes a value.
    #[must_use]
    pub fn to_text(&self) -> String {
        let low = self.twos.min(self.fives);
        let above = |power: i64| (i128::from(power) - i128::from(low)) as u64;
        let mut limbs = self.prime_part.limbs();
        shift_left(&mut limbs, above(self.twos));
        times_power_of_five(&mut limbs, above(self.fives));
        crate::typed::Decimal::scaled(false, &decimal_digits(limbs), low).to_text()
    }
}

/// A whole number of any size.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Whole {
    /// A value below two to the 64th.
    Small(u64),
    /// A value of two to the 64th or more: base 2^32 digits, the least
    /// significant first, with no zero digit at the top.
    Big(Vec<u32>),
}

impl Whole {
    /// The whole number `digits` write, `len` decimal digits, the most
    /// significant first.
    fn of_digits(digits: impl Iterator<Item = u8>, len: usize) -> Whole {
        // Nineteen decimal digits are below two to the 64th.
        if len <= 19 {
            return Whole::Small(digits.fold(0u64, |v, d| v * 10 + u64::from(d)));
        }
        let mut limbs = Vec::with_capacity(len / 9 + 1);
        let (mut chunk, mut in_chunk) = (0u32, 0u32);
        for d in digits {
            chunk = chunk * 10 + u32::from(d);
            in_chunk += 1;
            if in_chunk == 9 {
                mul_add(&mut limbs, 1_000_000_000, chunk);
                (chunk, in_chunk) = (0, 0);
            }
        }
        if in_chunk > 0 {
            mul_add(&mut limbs, 10u32.pow(in_chunk), chunk);
        }
        Whole::of_limbs(limbs)
    }

    /// The whole number the base 2^32 digits `limbs` write, the least
    /// significant first.
    fn of_limbs(mut limbs: Vec<u32>) -> Whole {
        trim(&mut limbs);
        match limbs.as_slice() {
            [] => Whole::Small(0),
            [low] => Whole::Small(u64::from(*low)),
            [low, high] => Whole::Small(u64::from(*low) | (u64::from(*high) << 32)),
            _ => Whole::Big(limbs),
        }
    }

    /// The number's base 2^32 digits, the least significant first.
    fn limbs(&self) -> Vec<u32> {
        match self {
            Whole::Small(v) => {
                let mut limbs = vec![*v as u32, (*v >> 32) as u32];
                trim(&mut limbs);
                limbs
            }
            Whole::Big(limbs) => limbs.clone(),
        }
    }

    /// The number's part prime to ten, and the powers of two and of five it
    /// holds besides. Zero is its own part, with no power.
    fn prime_to_ten(self) -> (Whole, i64, i64) {
        match self {
            Whole::Small(0) => (Whole::Small(0), 0, 0),
            Whole::Small(mut v) => {
                let twos = v.trailing_zeros();
                v >>= twos;
                let mut fives = 0i64;
                while v % 5 == 0 {
                    v /= 5;
                    fives += 1;
                }
                (Whole::Small(v), i64::from(twos), fives)
            }
            Whole::Big(mut limbs) => {
                let twos = trailing_bits(&limbs);
                shift_right(&mut limbs, twos);
                let mut fives = 0i64;
                while rem_u64(&limbs, 5) == 0 {
                    div_small(&mut limbs, 5);
                    trim(&mut limbs);
                    fives += 1;
                }
                (Whole::of_limbs(limbs), twos as i64, fives)
            }
        }
    }

    /// The greatest common divisor of the two numbers, zero dividing nothing
    /// and so leaving the other.
    fn gcd(&self, other: &Whole) -> Whole {
        match (self, other) {
            (Whole::Small(0), any) | (any, Whole::Small(0)) => any.clone(),
            (Whole::Small(1), _) | (_, Whole::Small(1)) => Whole::Small(1),
            (Whole::Small(a), Whole::Small(b)) => Whole::Small(gcd_u64(*a, *b)),
            (Whole::Small(small), Whole::Big(big)) | (Whole::Big(big), Whole::Small(small)) => {
                Whole::Small(gcd_u64(*small, rem_u64(big, *small)))
            }
            (Whole::Big(a), Whole::Big(b)) => gcd_big(a.clone(), b.clone()),
        }
    }
}

/// `limbs` times `mul`, plus `add`.
fn mul_add(limbs: &mut Vec<u32>, mul: u32, add: u32) {
    let mut carry = u64::from(add);
    for limb in limbs.iter_mut() {
        let v = u64::from(*limb) * u64::from(mul) + carry;
        *limb = v as u32;
        carry = v >> 32;
    }
    if carry > 0 {
        limbs.push(carry as u32);
    }
}

/// `limbs` with no zero digit at the top.
fn trim(limbs: &mut Vec<u32>) {
    while limbs.last() == Some(&0) {
        limbs.pop();
    }
}

/// How many zero bits end the nonzero number `limbs`.
fn trailing_bits(limbs: &[u32]) -> u64 {
    let mut bits = 0u64;
    for &limb in limbs {
        if limb != 0 {
            return bits + u64::from(limb.trailing_zeros());
        }
        bits += 32;
    }
    bits
}

/// `limbs` shifted right by `bits` places.
fn shift_right(limbs: &mut Vec<u32>, bits: u64) {
    let whole = ((bits / 32) as usize).min(limbs.len());
    limbs.drain(..whole);
    let part = (bits % 32) as u32;
    if part > 0 {
        let mut above = 0u32;
        for limb in limbs.iter_mut().rev() {
            let v = *limb;
            *limb = (v >> part) | above;
            above = v << (32 - part);
        }
    }
    trim(limbs);
}

/// `limbs` shifted left by `bits` places.
fn shift_left(limbs: &mut Vec<u32>, bits: u64) {
    let part = (bits % 32) as u32;
    if part > 0 {
        let mut below = 0u32;
        for limb in limbs.iter_mut() {
            let v = *limb;
            *limb = (v << part) | below;
            below = v >> (32 - part);
        }
        if below > 0 {
            limbs.push(below);
        }
    }
    limbs.splice(0..0, std::iter::repeat_n(0, (bits / 32) as usize));
}

/// `limbs` times five to the power `power`.
fn times_power_of_five(limbs: &mut Vec<u32>, power: u64) {
    // Five to the 13th is the largest power of five one digit holds.
    let mut left = power;
    while left > 0 {
        let step = left.min(13) as u32;
        mul_add(limbs, 5u32.pow(step), 0);
        left -= u64::from(step);
    }
}

/// The remainder of `limbs` over `by`, which is not zero.
fn rem_u64(limbs: &[u32], by: u64) -> u64 {
    let by = u128::from(by);
    let mut rem = 0u128;
    for &limb in limbs.iter().rev() {
        rem = ((rem << 32) | u128::from(limb)) % by;
    }
    rem as u64
}

/// `limbs` divided by `by`, which is not zero, in place; the remainder.
fn div_small(limbs: &mut [u32], by: u32) -> u32 {
    let by = u64::from(by);
    let mut rem = 0u64;
    for limb in limbs.iter_mut().rev() {
        let v = (rem << 32) | u64::from(*limb);
        *limb = (v / by) as u32;
        rem = v % by;
    }
    rem as u32
}

/// The decimal digits of `limbs`, the most significant first, `0` for zero.
fn decimal_digits(mut limbs: Vec<u32>) -> String {
    trim(&mut limbs);
    let mut chunks = Vec::new();
    while !limbs.is_empty() {
        chunks.push(div_small(&mut limbs, 1_000_000_000));
        trim(&mut limbs);
    }
    match chunks.split_last() {
        None => "0".to_string(),
        Some((top, rest)) => {
            let mut out = top.to_string();
            for chunk in rest.iter().rev() {
                out.push_str(&format!("{chunk:09}"));
            }
            out
        }
    }
}

/// The greatest common divisor of two numbers below two to the 64th.
fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// The order of two numbers with no zero digit at the top.
fn compare(a: &[u32], b: &[u32]) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.iter().rev().cmp(b.iter().rev()))
}

/// `a` less `b`, which is not larger.
fn subtract(a: &mut Vec<u32>, b: &[u32]) {
    let mut borrow = 0u64;
    for (i, limb) in a.iter_mut().enumerate() {
        let take = b.get(i).map_or(0, |&d| u64::from(d)) + borrow;
        let have = u64::from(*limb);
        (*limb, borrow) = if have >= take { ((have - take) as u32, 0) } else { ((have + (1 << 32) - take) as u32, 1) };
    }
    debug_assert_eq!(borrow, 0, "the number taken from is the larger");
    trim(a);
}

/// The value of a number of at most two base 2^32 digits.
fn small_value(limbs: &[u32]) -> u64 {
    limbs.iter().rev().fold(0u64, |v, &limb| (v << 32) | u64::from(limb))
}

/// The greatest common divisor of two odd numbers of three base 2^32 digits
/// or more, by subtraction: the difference of two odd numbers is even, and
/// its powers of two divide neither, so they are shifted off.
fn gcd_big(mut a: Vec<u32>, mut b: Vec<u32>) -> Whole {
    loop {
        if a.len() <= 2 || b.len() <= 2 {
            let (small, big) = if a.len() <= 2 { (&a, &b) } else { (&b, &a) };
            let small = small_value(small);
            return Whole::Small(gcd_u64(small, rem_u64(big, small)));
        }
        match compare(&a, &b) {
            Ordering::Equal => return Whole::Big(a),
            Ordering::Greater => {
                subtract(&mut a, &b);
                let bits = trailing_bits(&a);
                shift_right(&mut a, bits);
            }
            Ordering::Less => {
                subtract(&mut b, &a);
                let bits = trailing_bits(&b);
                shift_right(&mut b, bits);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::fold_tokens;

    fn one(text: &str) -> NumberProfile {
        NumberProfile::of_number(text.as_bytes())
    }

    fn fold(text: &str) -> NumberProfile {
        let toks = crate::lexer::lex(text.as_bytes());
        fold_tokens(0, &toks, &AxisCtx::new(text.as_bytes()))
    }

    fn step(p: &NumberProfile) -> Option<String> {
        p.step.as_ref().map(Step::to_text)
    }

    #[test]
    fn a_number_reads_its_finest_place_its_step_and_its_leading_digit() {
        let p = one("12.50");
        assert_eq!((p.count, p.unread, p.finest, p.decimals()), (1, 0, Some(-2), 2));
        assert_eq!(step(&p).as_deref(), Some("12.5"));
        assert_eq!(p.leading, [1, 0, 0, 0, 0, 0, 0, 0, 0]);
        let p = one("0.0300");
        assert_eq!((p.finest, p.decimals(), p.leading[2]), (Some(-4), 4, 1));
        assert_eq!(step(&p).as_deref(), Some("0.03"));
        let p = one("1.5e3");
        assert_eq!((p.finest, p.decimals()), (Some(2), 0));
        assert_eq!(step(&p).as_deref(), Some("1500"));
        let p = one("1_000");
        assert_eq!((p.finest, step(&p).as_deref()), (Some(0), Some("1000")));
        let p = one("-7");
        assert_eq!((p.leading[6], step(&p).as_deref()), (1, Some("7")));
        let p = one(".5");
        assert_eq!((p.finest, step(&p).as_deref()), (Some(-1), Some("0.5")));
    }

    #[test]
    fn a_number_written_in_a_radix_reads_its_value() {
        let p = one("0x10");
        assert_eq!((p.finest, step(&p).as_deref(), p.leading[0]), (Some(0), Some("16"), 1));
        let p = one("0b1010");
        assert_eq!((p.finest, step(&p).as_deref()), (Some(0), Some("10")));
        let p = one("0x1.8p-1");
        assert_eq!((p.finest, step(&p).as_deref(), p.leading[6]), (Some(-2), Some("0.75"), 1));
    }

    /// A whole number read from its digits is the one its decimal text reads:
    /// in decimal and in each radix, with a sign, with zeros before it and with
    /// `_` between its digits, at the largest each way takes and past it, and
    /// the texts that are no number are unread both ways.
    #[test]
    fn a_whole_number_reads_as_its_decimal_text_does() {
        let plain = |text: &str| {
            let unsigned = text.trim_start_matches(['-', '+']);
            let profile = match unsigned.as_bytes() {
                [b'0', b'x' | b'X' | b'b' | b'B' | b'o' | b'O', ..] => radix_profile(text.as_bytes()),
                decimal => Notation::of(decimal).and_then(|notation| notation.profile()),
            };
            match profile {
                Some(profile) => profile,
                None => NumberProfile { count: 1, unread: 1, ..NumberProfile::default() },
            }
        };
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut values = vec![0u64, 1, 7, 9, 10, 16, 100, 1500, 4096, 999_999_999, u64::from(u32::MAX), 10u64.pow(18), 10u64.pow(19) - 1, 10u64.pow(19), u64::MAX];
        for bits in 1..=64 {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            values.push(state >> (64 - bits));
        }
        let mut texts: Vec<String> = ["", "-", "0x", "0b", "0o", "0x_1", "0x1_", "0x1__2", "0xG", "0b2", "0o8", "1_000", "1_", "00", "0007", "12.5", "1e3"].map(String::from).to_vec();
        texts.extend(["0x1.8p-1", "0x10000000000000000", "0x1_0000_0000_0000_0000", "18446744073709551616", "99999999999999999999"].map(String::from));
        for v in values {
            texts.extend([format!("{v}"), format!("-{v}"), format!("+{v}"), format!("00{v}"), format!("0x{v:x}"), format!("-0X{v:X}"), format!("0o{v:o}"), format!("0b{v:b}")]);
            texts.push(format!("0x{}", format!("{v:08x}").as_bytes().chunks(4).map(|part| part.iter().map(|&b| char::from(b)).collect::<String>()).collect::<Vec<_>>().join("_")));
        }
        for text in &texts {
            assert_eq!(one(text), plain(text), "{text:?}");
            assert_eq!(NumberProfile::of_unit(TokenKind::Number, text.as_bytes()), plain(text), "{text:?}");
        }
    }

    #[test]
    fn zero_writes_a_place_and_no_step() {
        let p = one("0.000");
        assert_eq!((p.count, p.finest, p.step.clone(), p.zeros(), p.decimals()), (1, Some(-3), None, 1, 3));
        assert_eq!(p.leading_law_distance(), None);
    }

    #[test]
    fn text_that_is_no_number_is_counted_unread() {
        for text in ["", "abc", "1..2", "1e", "1e1234567890123456789", "0x", "1__0", "_1", "1_", "."] {
            let p = one(text);
            assert_eq!((p.count, p.unread, p.finest, p.step.clone()), (1, 1, None, None), "{text:?}");
        }
        let p = NumberProfile::of_number(b"0x1\xff");
        assert_eq!((p.count, p.unread), (1, 1));
    }

    /// A hexadecimal floating literal read from its digits reads as the
    /// decimal text of its value does, each literal held to that reading:
    /// mantissas of one set bit, of every bit set, with ending zero bits and
    /// drawn, from one bit to 128, at small powers and at powers drawn across
    /// the range either way, to its bound; the binary64 values nearest a digit
    /// times a power of ten, the values one step either side and those a
    /// hundred-millionth and a millionth away, which lead with the digit on
    /// either side of the edge, written both ways, and 128-bit mantissas at
    /// and beside such an edge; and literals with a point, a sign, `_`,
    /// capitals and zeros before and after their digits. The digits are read
    /// for most of them, and text that is no such literal reads none.
    #[test]
    fn a_hex_float_reads_as_its_decimal_text_does() {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut draw = move || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            state
        };
        let mut texts: Vec<String> = Vec::new();
        for bits in 1..=128u32 {
            let top = 1u128 << (bits - 1);
            let drawn = (((u128::from(draw()) << 64) | u128::from(draw())) >> (128 - bits)) | top;
            for m in [top, top | (top - 1), drawn, ((drawn >> (bits / 2)) << (bits / 2)) | top] {
                for power in [0, 1, -1, 4, -4, 52, -52, 127, -128] {
                    texts.push(format!("0x{m:x}p{power}"));
                }
                // A power drawn up to two to the 13th either way, its size spread
                // over the powers of two below that.
                let power = (draw() % (1 << (draw() % 14))) as i64;
                texts.push(format!("0x{m:x}p{}", if draw() % 2 == 0 { power } else { -power }));
            }
        }
        for _ in 0..4 {
            let power = (1 << 14) + (draw() % (1 << 14)) as i64;
            let m = draw() >> 11;
            texts.extend([format!("0x{m:x}p{power}"), format!("0x{m:x}p-{power}")]);
        }
        let point = |x: f64| {
            let bits = x.to_bits();
            let (exponent, fraction) = ((bits >> 52) as i64, bits & ((1 << 52) - 1));
            match exponent {
                0 => format!("0x0.{fraction:013x}p-1022"),
                _ => format!("0x1.{fraction:013x}p{}", exponent - 1023),
            }
        };
        let whole = |x: f64| {
            let bits = x.to_bits();
            let (exponent, fraction) = ((bits >> 52) as i64, bits & ((1 << 52) - 1));
            match exponent {
                0 => format!("0x{fraction:x}p-1074"),
                _ => format!("0x{:x}p{}", fraction | (1 << 52), exponent - 1075),
            }
        };
        for k in [-323, -308, -300, -200, -100, -30, -22, -10, -5, -1, 0, 1, 5, 10, 15, 16, 17, 22, 23, 30, 100, 200, 300, 308] {
            for d in 1..=9 {
                let near: f64 = format!("{d}e{k}").parse().expect("a float's text reads");
                let bits = near.to_bits();
                for x in [near, f64::from_bits(bits - 1), f64::from_bits(bits + 1), near * (1.0 + 1e-8), near * (1.0 - 1e-8), near * (1.0 + 1e-6), near * (1.0 - 1e-6)] {
                    if x.is_finite() && x > 0.0 {
                        texts.extend([point(x), whole(x)]);
                    }
                }
            }
        }
        for k in 0..=38u32 {
            for d in 1..=9u128 {
                let Some(edge) = 10u128.pow(k).checked_mul(d) else { continue };
                let off = edge / 100_000_000;
                for m in [edge, edge - 1, edge + 1, edge - off, edge + off] {
                    texts.push(format!("0x{m:x}p0"));
                }
            }
        }
        texts.extend(
            [
                "0x1.8p-1",
                "-0x1.8p-1",
                "+0x1.8p-1",
                "0X1.8P+3",
                "0x.8p1",
                "0x1.p1",
                "0x0001.8000p0",
                "0x1_0p-2",
                "0x1.0ed2_98ab_66e97p-620",
                "0xA.BCDEFp-30",
                "0xabc.defp+30",
                "0x0.0000000000001p-1022",
                "0x1.fffffffffffffp1023",
                "0x1p-1074",
                "0x1p-1022",
                "0x1p-16494",
                "0x1.ffffffffffffffffffffffffffffp16383",
                "0x1p32768",
                "0x1p-32768",
                "0xffffffffffffffffffffffffffffffffp32768",
                "0xffffffffffffffffffffffffffffffffp-32768",
            ]
            .map(String::from),
        );
        let mut read = 0usize;
        for text in &texts {
            let slow = radix_text_profile(text.as_bytes());
            if let Some(fast) = hex_float_profile(text.as_bytes()) {
                assert_eq!(Some(fast), slow, "{text:?}");
                read += 1;
            }
            assert_eq!(one(text), slow.unwrap_or(NumberProfile { count: 1, unread: 1, ..NumberProfile::default() }), "{text:?}");
        }
        assert!(2 * read > texts.len(), "the digits are read for {read} of {} literals", texts.len());
        assert_eq!(hex_float_parts(b"0x1p32768"), Some((1, 32768)));
        assert_eq!(hex_float_parts(b"-0x1p-32768"), Some((1, -32768)));
        assert_eq!(hex_float_parts(b"0x1.8p-1"), Some((0x18, -5)));
        assert_eq!(hex_float_parts(b"0x0001.8000p0"), Some((0x1_8000, -16)));
        for none in [
            "0x1p",
            "0x.p1",
            "0xp1",
            "0x1.8p1_0",
            "0x1.8p-1f",
            "0x1_.8p1",
            "0x1._8p1",
            "0x_1p1",
            "0x1__0p1",
            "0x1.8.8p1",
            "0x1p3 ",
            "0x0p5",
            "0x0.000p-3",
            "0x1p32769",
            "0x1p-32769",
            "0x123456789abcdef0123456789abcdef01p0",
            "0x1p999999999999999999",
            "0x1p1000000000000000000",
            "0x10",
            "0b1p1",
            "1.5e3",
        ] {
            assert_eq!(hex_float_parts(none.as_bytes()), None, "{none:?}");
        }
    }

    #[test]
    fn a_span_steps_by_the_largest_value_its_numbers_are_multiples_of() {
        let p = fold("0.05 1.00 2.35");
        assert_eq!((p.count, p.decimals(), step(&p).as_deref()), (3, 2, Some("0.05")));
        assert_eq!(step(&fold("1.5 2")).as_deref(), Some("0.5"));
        assert_eq!(step(&fold("12 18 30")).as_deref(), Some("6"));
        assert!(fold("12 18 30").step.is_some_and(|s| s.is_whole()));
        assert!(!fold("1.5 2").step.is_some_and(|s| s.is_whole()));
        // Values far apart in scale join with no zero between them written.
        assert_eq!(step(&fold("1e999999 0.001")).as_deref(), Some("0.001"));
        assert_eq!(step(&fold("1e999999 3e999999")).as_deref(), Some("1e999999"));
    }

    #[test]
    fn numbers_past_two_to_the_64th_join_to_their_exact_divisor() {
        // 1234567890123456789012345678901 times 3, and times 7.
        let p = fold("3703703670370370367037037036703 8641975230864197523086419752307");
        assert_eq!(step(&p).as_deref(), Some("1234567890123456789012345678901"));
        let p = fold("3703703670370370367037037036703 3");
        assert_eq!(step(&p).as_deref(), Some("3"));
        // Two to the 70th has no part prime to ten beyond one.
        assert_eq!(step(&one("1180591620717411303424")).as_deref(), Some("1180591620717411303424"));
        assert_eq!(step(&fold("1180591620717411303424 6")).as_deref(), Some("2"));
    }

    #[test]
    fn the_leading_digits_read_against_the_law() {
        // Each digit leading once: every share is a ninth.
        let uniform = fold("1 2 3 4 5 6 7 8 9");
        assert_eq!(uniform.leading, [1; 9]);
        let distance = uniform.leading_law_distance().expect("nonzero numbers");
        assert!((distance - 0.059_717).abs() < 1e-5, "{distance}");
        // Every number leading with 1: the law's 0.301 short of all, and every
        // other digit's share over.
        let ones = fold("1 10 12 100 1.5");
        let distance = ones.leading_law_distance().expect("nonzero numbers");
        assert!((distance - 0.155_327).abs() < 1e-5, "{distance}");
    }

    #[test]
    fn a_fold_split_at_every_point_equals_the_whole_fold() {
        let text = "price 12.50 qty 3 rate 0.075 total 1_000.25 hex 0x1F big 123456789012345678901234567890 \
                    tiny 1e-30 zero 0.00 other 3703703670370370367037037036703 bad 1e1234567890123456789 7e5";
        let bytes = text.as_bytes();
        let toks = crate::lexer::lex(bytes);
        let ctx = AxisCtx::new(bytes);
        let whole: NumberProfile = fold_tokens(0, &toks, &ctx);
        assert!(whole.count >= 10, "{whole:?}");
        for cut in 0..=toks.len() {
            let left: NumberProfile = fold_tokens(0, &toks[..cut], &ctx);
            let right: NumberProfile = fold_tokens(cut, &toks[cut..], &ctx);
            assert_eq!(left.combine(&right), whole, "split at token {cut}");
        }
    }

    #[test]
    fn the_runs_read_across_the_cores_join_to_the_fold_of_every_token() {
        let text = "12.50 0.05 3 7e5 0.0300 123456789012345678901234567890 ".repeat(6_000);
        let bytes = text.as_bytes();
        let toks = crate::lexer::lex(bytes);
        assert!(toks.len() > 4 * RUN, "{} tokens make several runs", toks.len());
        let whole: NumberProfile = fold_tokens(0, &toks, &AxisCtx::new(bytes));
        assert_eq!(tokens_in_runs(&toks, &AxisCtx::new(bytes)), whole);
        assert_eq!(of_tokens(bytes, &toks), whole);
        assert_eq!(whole.count, 36_000);
        assert_eq!(step(&whole).as_deref(), Some("0.01"));
    }

    #[test]
    fn readings_join_associatively_with_the_identity_on_both_sides() {
        let readings: Vec<NumberProfile> = [
            "123456789012345678901234567890",
            "246913578024691357802469135780",
            "3703703670370370367037037036703",
            "0.5",
            "3e40",
            "0",
            "abc",
        ]
        .iter()
        .map(|t| one(t))
        .collect();
        for a in &readings {
            assert_eq!(NumberProfile::identity().combine(a), *a);
            assert_eq!(a.combine(&NumberProfile::identity()), *a);
            for b in &readings {
                for c in &readings {
                    assert_eq!(a.combine(b).combine(c), a.combine(&b.combine(c)));
                }
            }
        }
    }

    /// The reading of the unit of `kind` whose bytes are `bytes`.
    fn unit(kind: TokenKind, bytes: &[u8]) -> NumberProfile {
        NumberProfile::of_unit(kind, bytes)
    }

    fn sample(bits: u32, signed: bool, float: bool) -> TokenKind {
        TokenKind::Sample(crate::samples::SampleForm::new(bits, signed, false, float).expect("a form"))
    }

    /// The numbers the reading read, its zeros, its step and its leading
    /// digits, for holding one unit's reading against another's.
    fn shape(p: &NumberProfile) -> (u64, u64, u64, Option<String>, [u64; 9], Option<i64>) {
        (p.count, p.unread, p.zeros(), step(p), p.leading, p.finest)
    }

    #[test]
    fn a_sample_reads_its_whole_value_and_the_bits_it_sets() {
        let p = unit(sample(16, true, false), &5i16.to_le_bytes());
        assert_eq!(shape(&p), shape(&one("5")));
        assert_eq!((p.count, p.of_kind(NumberKind::Sample), p.of_kind(NumberKind::Text), p.or_bits()), (1, 1, 0, 5));
        // A negative value reads as its magnitude, and its low bits zero as
        // the same as the positive one's: two's complement keeps every bit
        // below and including the lowest set one.
        let p = unit(sample(16, true, false), &(-20i16).to_le_bytes());
        assert_eq!((shape(&p), p.or_bits(), p.low_zero_bits(), p.high_bits()), (shape(&one("20")), 20, Some(2), Some(5)));
        // A value of fourteen bits leaves the top two of sixteen unset.
        let p = unit(sample(16, true, false), &(0x2F01i16).to_le_bytes());
        assert_eq!((p.low_zero_bits(), p.high_bits()), (Some(0), Some(14)));
        // A value past 16 bits, a zero, and an unsigned one.
        let p = unit(sample(24, true, false), &[0x9C, 0xFF, 0xFF]);
        assert_eq!((shape(&p), p.or_bits()), (shape(&one("100")), 100));
        let p = unit(sample(16, true, false), &0i16.to_le_bytes());
        assert_eq!((p.zeros(), p.or_bits(), p.low_zero_bits()), (1, 0, None));
        let p = unit(sample(8, false, false), &[200]);
        assert_eq!((shape(&p), p.or_bits()), (shape(&one("200")), 200));
        // Bytes that are not one sample's worth read as none.
        assert_eq!(unit(sample(16, true, false), &[1]), NumberProfile::default());
        // A text's number is no unit's, and keeps nothing for one.
        let text = one("20");
        assert_eq!((text.of_kind(NumberKind::Text), text.or_bits(), text.units.is_none(), text.kind_line()), (1, 0, true, None));
    }

    #[test]
    fn a_float_unit_reads_as_the_decimal_a_predicate_reads() {
        for value in [0.5f32, 1.5, -0.25, 0.1, 100.0, 1e20, -0.0] {
            let p = unit(sample(32, true, true), &value.to_le_bytes());
            let decimal = NumberProfile::of_number(format!("{}", f64::from(value)).as_bytes());
            assert_eq!(shape(&p), shape(&decimal), "{value}");
            assert_eq!(p.of_kind(NumberKind::Sample), 1, "{value}");
        }
        // No integer bits are read of a float; not a number and an infinity
        // read as unread numbers.
        let p = unit(sample(32, true, true), &1.0f32.to_le_bytes());
        assert_eq!((p.or_bits(), p.low_zero_bits()), (0, None));
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let p = unit(sample(32, true, true), &value.to_le_bytes());
            assert_eq!((p.count, p.unread, p.zeros()), (1, 1, 0), "{value}");
        }
    }

    #[test]
    fn a_float_reads_its_shortest_decimal_or_its_exact_value() {
        // Where a float's exact value is its shortest decimal, the two
        // readings are the same.
        for value in [0.5f64, 0.25, 0.75, 1.25, -2.5, 3.0, 1024.0, 1e20, -0.0] {
            let shortest = NumberProfile::of_float(value, FloatForm::Shortest);
            let exact = NumberProfile::of_float(value, FloatForm::Dyadic);
            assert_eq!(shape(&shortest), shape(&exact), "{value}");
        }
        // 0.1 is written in one decimal place, and is the 55 digits the
        // double nearest it holds.
        let shortest = NumberProfile::of_float(0.1, FloatForm::Shortest);
        assert_eq!((shortest.finest, step(&shortest).as_deref()), (Some(-1), Some("0.1")));
        let exact = NumberProfile::of_float(0.1, FloatForm::Dyadic);
        assert_eq!((exact.finest, exact.leading[0], step(&exact).as_deref()), (Some(-55), 1, Some(format!("{:.55}", 0.1).as_str())));
        // Past a power of ten the nearest double, the exact value leads with
        // another digit than the decimal that reads back to it.
        let (shortest, exact) = (NumberProfile::of_float(1e23, FloatForm::Shortest), NumberProfile::of_float(1e23, FloatForm::Dyadic));
        assert_eq!((shortest.leading[0], exact.leading[8]), (1, 1));
        // An exact value past 128 bits of digits leads as its shortest
        // decimal does.
        let value = 1.5e300;
        let exact = NumberProfile::of_float(value, FloatForm::Dyadic);
        assert_eq!((exact.leading[0], exact.zeros(), exact.finest), (1, 0, Some(0)));
        for form in [FloatForm::Shortest, FloatForm::Dyadic] {
            for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                let p = NumberProfile::of_float(value, form);
                assert_eq!((p.count, p.unread), (1, 1), "{value} as {form:?}");
            }
        }
    }

    #[test]
    fn every_unit_a_cut_reads_gives_its_number() {
        // A pixel's channels are three numbers, alpha among them.
        let form = crate::pixels::PixelForm::new(4, 8, false).expect("a form");
        let p = unit(TokenKind::Pixel(form), &[0, 128, 255, 255]);
        assert_eq!((p.count, p.zeros(), p.of_kind(NumberKind::Pixel), p.or_bits()), (4, 1, 4, 255));
        let gray = crate::pixels::PixelForm::new(1, 16, false).expect("a form");
        let p = unit(TokenKind::Pixel(gray), &300u16.to_le_bytes());
        assert_eq!((shape(&p), p.or_bits()), (shape(&one("300")), 300));
        // A binary value, as a mesh or a DICOM data set holds one, and a bits
        // cut's field.
        let form = crate::samples::SampleForm::new(16, false, true, false).expect("a form");
        let p = unit(TokenKind::Value(form), &300u16.to_be_bytes());
        assert_eq!((shape(&p), p.of_kind(NumberKind::Value)), (shape(&one("300")), 1));
        let form = crate::bits::AtomForm::of(8, true);
        let p = unit(TokenKind::Atom(form), &(-3i8).to_le_bytes());
        assert_eq!((shape(&p), p.of_kind(NumberKind::Atom), p.or_bits()), (shape(&one("3")), 1, 3));
        // An integer cell of one byte, a real cell, and a rowid.
        let p = unit(TokenKind::Cell(crate::rows::Storage::Integer), &[1, 0xD6]);
        assert_eq!((shape(&p), p.of_kind(NumberKind::Integer)), (shape(&one("42")), 1));
        let mut real = vec![7u8];
        real.extend_from_slice(&0.25f64.to_be_bytes());
        let p = unit(TokenKind::Cell(crate::rows::Storage::Real), &real);
        assert_eq!((shape(&p), p.of_kind(NumberKind::Real)), (shape(&one("0.25")), 1));
        let p = unit(TokenKind::Rowid, &[0x2A]);
        assert_eq!((shape(&p), p.of_kind(NumberKind::Rowid)), (shape(&one("42")), 1));
        // A unit of no number reads as none, and a text cell's own tokens
        // carry its numbers.
        for kind in [TokenKind::Word, TokenKind::Cell(crate::rows::Storage::Text), TokenKind::Cell(crate::rows::Storage::Null)] {
            assert_eq!(unit(kind, &[7]), NumberProfile::default(), "{kind:?}");
        }
    }

    #[test]
    fn the_low_bits_zero_are_the_fewest_the_nonzero_integers_leave() {
        // Of two integers the OR keeps every low bit either sets, so the low
        // bits zero are the fewest of them.
        let of = |v: i16| unit(sample(16, true, false), &v.to_le_bytes());
        for (a, b, want) in [(8, 24, 3), (-8, 24, 3), (12, 0, 2), (1, 64, 0), (0, 40, 3)] {
            let both = of(a).combine(&of(b));
            assert_eq!(both.low_zero_bits(), Some(want), "{a} and {b}");
            // And, the integers read as both of them do, the negation reads
            // the same low bits.
            assert_eq!(of(-a).combine(&of(-b)).low_zero_bits(), Some(want), "-{a} and -{b}");
        }
        assert_eq!(of(0).combine(&of(0)).low_zero_bits(), None);
    }

    /// A stream of one number of each kind, each unit's bytes and its token.
    fn stream() -> (Vec<u8>, Vec<Token>) {
        let mut bytes = Vec::new();
        let mut toks = Vec::new();
        let mut push = |kind: TokenKind, unit: &[u8]| {
            let start = bytes.len();
            bytes.extend_from_slice(unit);
            toks.push(Token::new(kind, start, bytes.len()));
        };
        for v in [3i16, -700, 0, 12_000] {
            push(sample(16, true, false), &v.to_le_bytes());
        }
        push(sample(32, true, true), &0.75f32.to_le_bytes());
        let pixel = crate::pixels::PixelForm::new(3, 8, false).expect("a form");
        push(TokenKind::Pixel(pixel), &[10, 20, 250]);
        push(TokenKind::Value(crate::samples::SampleForm::new(32, true, false, false).expect("a form")), &(-40i32).to_le_bytes());
        push(TokenKind::Cell(crate::rows::Storage::Integer), &[1, 0x10]);
        push(TokenKind::Rowid, &[0x05]);
        push(TokenKind::Atom(crate::bits::AtomForm::of(16, false)), &900u16.to_le_bytes());
        push(TokenKind::Number, b"0.75");
        push(TokenKind::Word, b"rate");
        push(TokenKind::Number, b"16");
        (bytes, toks)
    }

    #[test]
    fn units_of_every_kind_fold_equal_at_every_split() {
        let (bytes, toks) = stream();
        let ctx = AxisCtx::new(&bytes);
        let whole: NumberProfile = fold_tokens(0, &toks, &ctx);
        // Four samples, a float sample, three pixel channels, a mesh value, an
        // integer cell, a rowid, an atom and two numbers of text.
        assert_eq!((whole.count, NumberKind::ALL.map(|kind| whole.of_kind(kind))), (14, [2, 5, 3, 1, 1, 0, 1, 1, 0]));
        assert_eq!(whole.count, NumberKind::ALL.iter().map(|&kind| whole.of_kind(kind)).sum::<u64>());
        for cut in 0..=toks.len() {
            let left: NumberProfile = fold_tokens(0, &toks[..cut], &ctx);
            let right: NumberProfile = fold_tokens(cut, &toks[cut..], &ctx);
            assert_eq!(left.combine(&right), whole, "split at token {cut}");
        }
        // The readings join in any grouping, with the identity on each side.
        let readings: Vec<NumberProfile> = toks.iter().enumerate().map(|(i, t)| NumberProfile::of_token(i, t, &ctx)).collect();
        for a in &readings {
            assert_eq!(NumberProfile::identity().combine(a), *a);
            assert_eq!(a.combine(&NumberProfile::identity()), *a);
            for b in &readings {
                for c in &readings {
                    assert_eq!(a.combine(b).combine(c), a.combine(&b.combine(c)));
                }
            }
        }
    }

    #[test]
    fn a_pixels_channels_read_apart_join_at_every_split() {
        let (bytes, toks) = stream();
        let ctx = AxisCtx::new(&bytes);
        let whole: ChannelNumbers = fold_tokens(0, &toks, &ctx);
        // The stream's pixel holds three channels: 10, 20 and 250.
        let pixel = toks.iter().position(|t| matches!(t.kind, TokenKind::Pixel(_))).expect("a pixel");
        let one = ChannelNumbers::of_token(pixel, &toks[pixel], &ctx);
        assert_eq!(one.channels.each_ref().map(|c| (c.count, c.or_bits())), [(1, 10), (1, 20), (1, 250), (0, 0)]);
        // The channels of the stream read the pixel's numbers among the rest,
        // and only a pixel's values are read in the second channel and past it.
        assert_eq!(whole.channels[1], one.channels[1]);
        assert_eq!(whole.channels[2], one.channels[2]);
        assert_eq!(whole.channels[3], NumberProfile::default(), "the fourth channel has no value");
        // Every other unit of the stream reads into the first channel's
        // place, so the channels together count every number.
        let total: u64 = whole.channels.iter().map(|c| c.count).sum();
        assert_eq!(total, fold_tokens::<NumberProfile>(0, &toks, &ctx).count);
        for cut in 0..=toks.len() {
            let left: ChannelNumbers = fold_tokens(0, &toks[..cut], &ctx);
            let right: ChannelNumbers = fold_tokens(cut, &toks[cut..], &ctx);
            assert_eq!(left.combine(&right), whole, "split at token {cut}");
        }
        assert_eq!(ChannelNumbers::identity().combine(&whole), whole);
        assert_eq!(whole.combine(&ChannelNumbers::identity()), whole);
    }

    /// The reading of `bytes` through the lens `expr`.
    fn lens_reading(expr: &str, bytes: Vec<u8>) -> crate::lens::Reading {
        let expr = crate::lens::parse(expr).expect("the expression parses");
        crate::lens::read_bytes(&bytes.into(), &expr, &crate::custom::ShapeSet::new(), &[]).expect("the bytes read")
    }

    /// The bytes and the tokens a reading's units are read from: its own, or
    /// a view of its positions where it keeps no token for one.
    fn units_of(reading: &crate::lens::Reading) -> (Vec<u8>, Vec<Token>) {
        match reading.atoms() {
            Some(atoms) => {
                let view = atoms.view(0, atoms.len()).expect("a view of them all");
                (view.bytes.as_slice().to_vec(), view.flat_tokens().to_vec())
            }
            None => (reading.bytes.as_slice().to_vec(), reading.flat_tokens().to_vec()),
        }
    }

    /// A little-endian PLY of `vertices` vertices and a face, so a mesh cut
    /// reads its coordinates and its indices as binary values.
    fn ply(vertices: usize) -> Vec<u8> {
        let mut bytes = format!(
            "ply\nformat binary_little_endian 1.0\nelement vertex {vertices}\nproperty float x\nproperty float y\n\
             property float z\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n"
        )
        .into_bytes();
        for k in 0..vertices {
            for value in [0.5f32 * k as f32, 1.0 + k as f32, -2.0 * k as f32] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes.push(3);
        for index in [0i32, 1, 0] {
            bytes.extend_from_slice(&index.to_le_bytes());
        }
        bytes
    }

    /// A database member's record stream of `rows` rows: integers, text and
    /// reals.
    fn rows(rows: i64) -> Vec<u8> {
        use crate::rows::{Column, Header, Origin, Page, StreamKind, Value, Writer};
        let column = |name: &str| Column { name: name.to_string(), declared: String::new(), pk: 0 };
        let mut writer = Writer::new(&Header {
            kind: StreamKind::Table,
            table: "t".to_string(),
            rowids: true,
            columns: vec![column("a"), column("b"), column("c")],
            indexes: Vec::new(),
            pages: vec![Page { number: 2, parent: 0, interior: false, free: 3000, freeblocks: 0, fragmented: 0, cells: rows as u32 }].into(),
            rows: 0,
        });
        for k in 0..rows {
            writer.row(Origin::Live, true, 2, &[], Some(k), &[Value::Int(k * 40), Value::Text(format!("n {k}.5")), Value::Real(0.25 * k as f64)]);
        }
        writer.finish()
    }

    /// An 8-bit BMP of `width` by `height` pixels whose palette's entry `k` is
    /// the color `[k, 2k, 255]` in blue, green and red, each row's indexes
    /// counting on from the row before.
    fn palette_bmp(width: u32, height: u32) -> Vec<u8> {
        let entries = 64u32;
        let row = width.next_multiple_of(4);
        let at = 14 + 40 + 4 * entries;
        let mut bytes = b"BM".to_vec();
        for word in [at + row * height, 0, at, 40, width, height, 1 | (8 << 16), 0, row * height, 2835, 2835, entries, entries] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.extend((0..entries).flat_map(|k| [k as u8, (2 * k) as u8, 255, 0]));
        for y in 0..height {
            bytes.extend((0..row).map(|x| if x < width { ((y * width + x) % entries) as u8 } else { 0 }));
        }
        bytes
    }

    /// `len` bytes no short run of which repeats.
    fn noise(len: usize) -> Vec<u8> {
        let mut state = 0x9E37_79B9_u32;
        std::iter::repeat_with(|| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .take(len)
        .collect()
    }

    #[test]
    fn a_lens_reading_adds_up_at_the_unit_byte_and_supertoken_rungs() {
        let pcm: Vec<u8> = std::iter::repeat_n(0i16, 40)
            .chain(std::iter::repeat_n(500, 40))
            .chain((0..40i16).map(|k| k * 37 - 700))
            .flat_map(i16::to_le_bytes)
            .collect();
        let rgb: Vec<u8> = (0..24u32).flat_map(|k| [(k * 11) as u8, (k * 7) as u8, 255]).collect();
        let cases = [
            ("samples{bits=16,channels=1,rate=8000}", pcm),
            ("pixels{width=4,channels=3}", rgb),
            ("mesh", ply(2)),
            ("rows", rows(6)),
        ];
        for (expr, bytes) in cases {
            let reading = lens_reading(expr, bytes);
            let whole = of_reading(&reading).expect("reads");
            assert!(whole.count > 0, "{expr}: {whole:?}");
            let (view, toks) = units_of(&reading);
            let ctx = AxisCtx::new(&view);
            assert_eq!(fold_tokens::<NumberProfile>(0, &toks, &ctx), whole, "{expr}: the units");
            // At every unit and at every byte, the two sides of the split
            // join to the whole.
            for cut in 0..=toks.len() {
                let (left, right): (NumberProfile, NumberProfile) = (fold_tokens(0, &toks[..cut], &ctx), fold_tokens(cut, &toks[cut..], &ctx));
                assert_eq!(left.combine(&right), whole, "{expr}: split at unit {cut}");
            }
            for at in 0..=view.len() {
                let split = toks.partition_point(|t| t.start() < at);
                let (left, right): (NumberProfile, NumberProfile) = (fold_tokens(0, &toks[..split], &ctx), fold_tokens(split, &toks[split..], &ctx));
                assert_eq!(left.combine(&right), whole, "{expr}: split at byte {at}");
            }
            // The tiles of the supertokens add up to the whole, and at every
            // supertoken their two sides do.
            let tiles = tiles_of_reading(&reading).expect("reads").unwrap_or_else(|| panic!("{expr} has supertokens"));
            assert!(tiles.iter().all(|t| t.start <= t.end), "{expr}: the tiles run forward");
            assert!(tiles.windows(2).all(|pair| pair[0].end == pair[1].start), "{expr}: the tiles cover the reading end to end");
            let tiles: Vec<NumberProfile> = tiles.into_iter().map(|tile| tile.numbers).collect();
            for cut in 0..=tiles.len() {
                let (left, right) = (crate::profile::fold_profiles(&tiles[..cut]), crate::profile::fold_profiles(&tiles[cut..]));
                assert_eq!(left.combine(&right), whole, "{expr}: split at supertoken {cut}");
            }
        }
    }

    /// Where each unit of `reading` starts among its bytes: the byte the first
    /// bit of each position is in, or where each token starts.
    fn unit_starts(reading: &crate::lens::Reading) -> Vec<usize> {
        match reading.atoms() {
            Some(atoms) => (0..atoms.len()).map(|index| atoms.byte_span(index, index + 1).0).collect(),
            None => reading.flat_tokens().iter().map(Token::start).collect(),
        }
    }

    #[test]
    fn the_numbers_a_reading_keeps_add_up_at_every_chunk_and_tile() {
        let cases = [
            ("samples{bits=16,channels=2,rate=8000}", noise(3 * CHUNK + 700)),
            ("samples{bits=24,channels=1,rate=8000}", noise(3 * CHUNK + 1)),
            ("pixels{width=31,channels=3}", noise(4 * CHUNK + 17)),
            ("pixels{width=17,channels=1,bits=4}", noise(3 * CHUNK + 9)),
            ("pixels{width=9,channels=3,bits=16,big}", noise(3 * CHUNK + 40)),
            ("bmp pixels", palette_bmp(39, 130)),
            ("bits{width=5}", noise(2 * CHUNK + 333)),
            ("bits{width=12,signed,low}", noise(2 * CHUNK + 90)),
            ("mesh", ply(400)),
            ("rows", rows(300)),
        ];
        for (expr, bytes) in cases {
            let reading = lens_reading(expr, bytes);
            let whole = of_reading(&reading).expect("reads");
            assert!(whole.count > 0, "{expr}: {whole:?}");
            assert_eq!(reading.numbers_size(), 0, "{expr}: no numbers are kept before they are asked for");
            assert_eq!(reading.numbers().expect("reads"), whole, "{expr}: the kept numbers are the units'");
            let chunks = reading.number_profiles(Grain::Byte).expect("reads");
            assert!(std::ptr::eq(chunks, reading.number_profiles(Grain::Token).expect("reads")), "{expr}: made once and kept");
            assert_eq!(chunks.chunks(), reading.bytes.len() / CHUNK, "{expr}: a reading for each whole chunk");
            assert!(chunks.chunks() >= 2, "{expr}: more than one chunk");
            // Each chunk's numbers are those of the units that start in it, and
            // the two sides of a cut at any chunk join to the whole.
            let (view, toks) = units_of(&reading);
            let mut read = vec![NumberProfile::default(); chunks.chunks() + 1];
            for (tok, start) in toks.iter().zip(unit_starts(&reading)) {
                read[(start / CHUNK).min(chunks.chunks())].add_unit(tok.kind, &view[tok.span()]);
            }
            for (k, want) in read[..chunks.chunks()].iter().enumerate() {
                assert_eq!(chunks.chunk(k), Some(want), "{expr}: chunk {k}");
            }
            for cut in 0..=chunks.chunks() {
                let right = chunks.run(cut, chunks.chunks()).combine(&read[chunks.chunks()]);
                assert_eq!(chunks.run(0, cut).combine(&right), whole, "{expr}: split at chunk {cut}");
            }
            // So are each supertoken's tile's, where the cut makes supertokens.
            let tiles = reading.number_profiles(Grain::Super).expect("reads");
            match tiles_of_reading(&reading).expect("reads") {
                Some(listed) => {
                    let past = reading.atoms().map_or(reading.bytes.len(), |atoms| atoms.len() as usize);
                    assert_eq!((listed[0].start, listed[listed.len() - 1].end), (0, past), "{expr}: the tiles cover the reading");
                    assert_eq!(tiles.chunks(), listed.len(), "{expr}: a leaf a supertoken");
                    for (k, tile) in listed.iter().enumerate() {
                        assert_eq!(tiles.chunk(k), Some(&tile.numbers), "{expr}: supertoken {k}");
                    }
                    for cut in 0..=tiles.chunks() {
                        assert_eq!(tiles.run(0, cut).combine(&tiles.run(cut, tiles.chunks())), whole, "{expr}: split at supertoken {cut}");
                    }
                }
                None => assert_eq!(tiles.chunks(), 0, "{expr}: no supertoken, no tile"),
            }
            assert_eq!(reading.numbers_size(), numbers_bytes(chunks) + numbers_bytes(tiles), "{expr}: the kept numbers are counted");
        }
    }

    #[test]
    fn a_palette_images_pixels_read_as_its_colors() {
        let reading = lens_reading("bmp pixels", palette_bmp(39, 130));
        let layout = reading.pixels().expect("an image");
        assert!(layout.palette.is_some(), "its indexes stay with its palette");
        let p = of_reading(&reading).expect("reads");
        // Sixty-four entries of a blue to 63, a green to 126 in twos, and a red
        // of 255: an image's width is its colors', not its indexes'.
        assert_eq!((p.count, p.of_kind(NumberKind::Pixel), p.or_bits()), (39 * 130 * 3, 39 * 130 * 3, 255));
        assert_eq!(integer_width(&reading), Some(8));
        let channels: ChannelNumbers = fold_reading(&reading).expect("reads");
        assert_eq!(channels.channels.each_ref().map(|c| c.or_bits()), [255, 126, 63, 0], "red, green, blue");
        assert_eq!(channels.channels[1].low_zero_bits(), Some(1));
    }

    #[test]
    fn a_reading_joined_in_place_is_the_reading_combined() {
        let (bytes, toks) = stream();
        let ctx = AxisCtx::new(&bytes);
        let readings: Vec<NumberProfile> = toks.iter().enumerate().map(|(i, t)| NumberProfile::of_token(i, t, &ctx)).collect();
        for a in &readings {
            for b in &readings {
                let mut joined = a.clone();
                joined.absorb(b);
                assert_eq!(joined, a.combine(b));
            }
        }
        let folded = readings.iter().fold(NumberProfile::identity(), |all, one| all.combine(one));
        assert_eq!(fold_tokens::<NumberProfile>(0, &toks, &ctx), folded, "a run read in place is the fold of its tokens");
    }

    #[test]
    fn chunks_of_a_stream_read_the_units_that_start_in_them() {
        let (bytes, toks) = stream();
        let ctx = AxisCtx::new(&bytes);
        let whole: NumberProfile = fold_tokens(0, &toks, &ctx);
        // Cut the tokens by where they start, at every byte, as a chunk of
        // the input reads them, and join the chunks' readings.
        for at in 0..=bytes.len() {
            let split = toks.partition_point(|t| t.start() < at);
            let left: NumberProfile = fold_tokens(0, &toks[..split], &ctx);
            let right: NumberProfile = fold_tokens(split, &toks[split..], &ctx);
            assert_eq!(left.combine(&right), whole, "split at byte {at}");
        }
    }
}

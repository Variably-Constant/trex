//! `trex.axes`: readings of an input's structure that need no pattern, one
//! function an axis, each giving a report with the fields PowerShell's
//! Measure-Trex cmdlets write. An axis reads the text positionally, a str or
//! bytes, or `path=`, a file decoded as a scan reads one. Offsets are in the
//! input's units, characters of a str or a file's text and bytes of bytes,
//! and a point inside a character is reported at the character's offset; a text
//! taken from the input comes back in the input's type. The token axes take
//! `lib=`, the declarations that decide the lex, and observation and gravity
//! take it at their token and super grains; spectral, seam and the byte grain
//! of observation and gravity read bytes and take none.

use std::path::PathBuf;

use pyo3::IntoPyObjectExt;
use pyo3::exceptions::{PyOSError, PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList, PyString};

use trex::encoding::{OffsetUnit, Offsets};

/// A frozen result class of `trex.axes`: a getter for each field, a
/// `__repr__` showing the fields `repr(...)` names, and `to_dict()` giving
/// every field by name.
macro_rules! axis_class {
    (
        $(#[$meta:meta])*
        $name:ident repr($($shown:ident),+) {
            $($(#[$fmeta:meta])* $field:ident: $ty:ty,)+
        }
    ) => {
        $(#[$meta])*
        #[pyclass(frozen, module = "trex.axes")]
        pub(crate) struct $name {
            $($(#[$fmeta])* #[pyo3(get)] $field: $ty,)+
        }

        #[pymethods]
        impl $name {
            /// The object as a plain dict of its fields, each object among
            /// them as a dict of its own.
            fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
                let d = PyDict::new(py);
                $(d.set_item(stringify!($field), plain((&self.$field).into_bound_py_any(py)?)?)?;)+
                Ok(d)
            }

            fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
                let shown = [$(format!(
                    concat!(stringify!($shown), "={}"),
                    (&self.$shown).into_bound_py_any(py)?.repr()?
                )),+];
                Ok(format!(concat!(stringify!($name), "({})"), shown.join(", ")))
            }
        }
    };
}

/// `value` with each object among it as its `to_dict()`, a list item by
/// item.
fn plain(value: Bound<'_, PyAny>) -> PyResult<Bound<'_, PyAny>> {
    let py = value.py();
    if value.is_instance_of::<PyList>() {
        let items = value.cast::<PyList>()?.iter().map(plain).collect::<PyResult<Vec<_>>>()?;
        return Ok(PyList::new(py, items)?.into_any());
    }
    if value.hasattr("to_dict")? {
        return value.call_method0("to_dict");
    }
    Ok(value)
}

/// What holds the bytes an axis reads: a copy made for this call, what a
/// `trex.Input` keeps, held until the call ends, with one copy of its bytes
/// where it holds a buffer or a map, which an axis reads in many passes, or a
/// file's own bytes where a lens reads them too.
enum AxisBytes {
    Own(Vec<u8>),
    Kept(std::sync::Arc<crate::input::Kept>, Option<Vec<u8>>),
    File(trex::spill::Bytes),
}

impl std::ops::Deref for AxisBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            AxisBytes::File(bytes) => bytes,
            AxisBytes::Own(bytes) | AxisBytes::Kept(_, Some(bytes)) => bytes,
            AxisBytes::Kept(kept, None) => kept.fixed().expect("a trex.Input held with no copy is a str, bytes or a file's text").bytes(),
        }
    }
}

/// One input an axis reads: its bytes, the file's name where it is one, and
/// whether it was bytes, which its offsets then count.
struct AxisInput {
    bytes: AxisBytes,
    path: Option<String>,
    as_bytes: bool,
}

impl AxisInput {
    /// The text positionally, a str, bytes or a `trex.Input`, or the file at
    /// `path`, its bytes decoded as the `trex` command decodes them. A byte
    /// of the file that is no part of a UTF-8 character stays as it is, and a
    /// report shows it as U+FFFD and counts it as that one character.
    fn read(py: Python<'_>, text: Option<&Bound<'_, PyAny>>, path: Option<PathBuf>) -> PyResult<AxisInput> {
        if let (Some(obj), None) = (text, &path)
            && let Some(kept) = crate::input::kept_of(obj)?
        {
            let as_bytes = !kept.is_text();
            let copy = match kept.held(py) {
                crate::input::Held::Copy(bytes) => Some(bytes),
                crate::input::Held::Fixed(_) => None,
            };
            return Ok(AxisInput { bytes: AxisBytes::Kept(kept, copy), path: None, as_bytes });
        }
        let as_bytes = text.is_some_and(|t| t.is_instance_of::<PyBytes>());
        let (bytes, path) = crate::tools::one_input(py, text, path)?;
        Ok(AxisInput { bytes: AxisBytes::Own(bytes), path, as_bytes })
    }

    /// The file at `path` and its own bytes, which a lens reads: read as
    /// [`AxisInput::read`] reads a file, or as its bytes where they hold a NUL
    /// byte.
    fn read_file(py: Python<'_>, path: PathBuf) -> PyResult<(AxisInput, trex::spill::Bytes)> {
        let name = path.display().to_string();
        let source = trex::files::Source::File(path);
        let raw = py.detach(|| trex::files::read_bytes(&source)).map_err(|e| PyOSError::new_err(format!("{name}: {e}")))?;
        let as_bytes = trex::files::is_binary(&raw);
        let bytes = if as_bytes {
            AxisBytes::File(raw.clone())
        } else {
            AxisBytes::Own(trex::encoding::text_of(&raw).into_owned())
        };
        Ok((AxisInput { bytes, path: Some(name), as_bytes }, raw))
    }

    /// The whole input as the library reads one through the readings a
    /// `trex.Input` keeps, where the axis was handed one: over its own bytes,
    /// or over the copy of a buffer's or a map's, checked against the
    /// readings' key.
    fn kept(&self) -> Option<trex::lattice::Input<'_>> {
        match &self.bytes {
            AxisBytes::Own(_) | AxisBytes::File(_) => None,
            AxisBytes::Kept(kept, copy) => Some(kept.whole(&self.bytes, copy.is_some())),
        }
    }

    /// The text of byte `b`'s frame: of bytes, the byte itself; of a text, the
    /// character that begins at `b`, or an empty str inside a character.
    fn byte_text(&self, py: Python<'_>, b: usize) -> Py<PyAny> {
        let end = if self.as_bytes {
            b + 1
        } else if self.snapped(b) == b {
            trex::encoding::char_end(&self.bytes, b)
        } else {
            b
        };
        self.piece(py, (b, end))
    }

    /// The unit the input's offsets count: bytes of bytes, characters of a
    /// str or a file's text.
    fn unit(&self) -> OffsetUnit {
        if self.as_bytes { OffsetUnit::Bytes } else { OffsetUnit::CodePoints }
    }

    /// The offsets of the input's bytes in its own units, from its start.
    fn units(&self) -> Offsets<'_> {
        Offsets::new(&self.bytes, self.unit())
    }

    /// The input's length in its own units.
    fn length(&self) -> usize {
        self.unit().count_lossy(&self.bytes)
    }

    /// Byte `b`, or where the character holding it starts when the input is
    /// text and `b` is inside one.
    fn snapped(&self, b: usize) -> usize {
        if self.as_bytes { b } else { trex::encoding::char_start(&self.bytes, b) }
    }

    /// The offsets in the input's units of byte offsets given in any order,
    /// found in one pass over the text; a byte inside a character takes the
    /// character's offset.
    fn offsets(&self, at: &[usize]) -> Vec<usize> {
        let starts: Vec<usize> = at.iter().map(|&b| self.snapped(b)).collect();
        let mut order: Vec<usize> = (0..starts.len()).collect();
        order.sort_by_key(|&i| starts[i]);
        let mut units = self.units();
        let mut out = vec![0usize; starts.len()];
        for i in order {
            out[i] = units.at(starts[i]);
        }
        out
    }

    /// `piece` of the input, in the input's type.
    fn text(&self, py: Python<'_>, piece: &[u8]) -> Py<PyAny> {
        if self.as_bytes {
            PyBytes::new(py, piece).into_any().unbind()
        } else {
            PyString::new(py, &String::from_utf8_lossy(piece)).into_any().unbind()
        }
    }

    /// The text of a byte span, in the input's type.
    fn piece(&self, py: Python<'_>, (s, e): (usize, usize)) -> Py<PyAny> {
        self.text(py, &self.bytes[s..e])
    }

    /// How long a byte span is in the input's units.
    fn span_length(&self, (s, e): (usize, usize)) -> usize {
        self.unit().count_lossy(&self.bytes[s..e])
    }

    /// The frames of the tokens at `indices`, each built by `frame` from the
    /// token's index, its offset in the input's units and its text.
    fn frames_at<T, S: ByteSpan>(
        &self,
        py: Python<'_>,
        spans: &[S],
        indices: &[usize],
        frame: impl Fn(usize, usize, Py<PyAny>) -> PyResult<T>,
    ) -> PyResult<Vec<T>> {
        let starts: Vec<usize> = indices.iter().map(|i| spans[*i].range().0).collect();
        let offsets = self.offsets(&starts);
        indices.iter().zip(offsets).map(|(&i, offset)| frame(i, offset, self.piece(py, spans[i].range()))).collect()
    }

    /// The byte offsets of offsets in the input's units, given in any order,
    /// found in one pass over the text.
    ///
    /// # Errors
    ///
    /// An offset past the input's length, as `ValueError`.
    fn bytes_at(&self, at: &[usize]) -> PyResult<Vec<usize>> {
        let length = self.length();
        if let Some(&past) = at.iter().find(|&&offset| offset > length) {
            return Err(PyValueError::new_err(format!("offset {past} is past the input's end, at {length}")));
        }
        if self.as_bytes {
            return Ok(at.to_vec());
        }
        let mut order: Vec<usize> = (0..at.len()).collect();
        order.sort_by_key(|&i| at[i]);
        let (mut counted, mut byte) = (0usize, 0usize);
        let mut out = vec![0usize; at.len()];
        for i in order {
            while counted < at[i] {
                byte = trex::encoding::char_end(&self.bytes, byte);
                counted += 1;
            }
            out[i] = byte;
        }
        Ok(out)
    }
}

/// The units the supertoken grain reads, from the keywords an axis takes:
/// `layer=` names the layer, one of `"role"`, `"line"`, `"sentence"`,
/// `"clause"`, `"paragraph"`, `"document"` and `"record"`, the records of
/// the cut detection reads the input through; `sentence_marks=`,
/// `line_ends=` and `clause_marks=` name the rules a sentence's and a
/// clause's ends are read by; and `partition=` gives the caller's own units,
/// a sequence of `(start, end)` spans in the input's units, in order. At the
/// supertoken grain with none of them given, the layer is the one
/// `UnitLayer::by_what_is_read` reads the input at; at another grain, the
/// role cut.
///
/// # Errors
///
/// Any of them at a grain other than `"super"`, a name that is no layer's
/// or rule's, a rule given for a layer that reads no unit by it, a partition
/// beside a layer other than `"partition"`, spans out of order or past the
/// input, or the record layer for an input a lens decodes, as `ValueError`.
#[allow(clippy::too_many_arguments)]
fn layer_of(
    unit: trex::ast::Grain,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
    input: &AxisInput,
) -> PyResult<trex::supertoken::UnitLayer> {
    let given = layer.is_some() || sentence_marks.is_some() || line_ends.is_some() || clause_marks.is_some() || partition.is_some();
    if given && unit != trex::ast::Grain::Super {
        return Err(PyValueError::new_err("layer=, partition= and the layers' rules read the supertoken grain: give grain=\"super\""));
    }
    if unit != trex::ast::Grain::Super {
        return Ok(trex::supertoken::UnitLayer::Role);
    }
    match partition {
        Some(spans) => {
            if layer.is_some_and(|name| name != "partition") {
                return Err(PyValueError::new_err("partition= gives the caller's own units: give layer=\"partition\" or no layer"));
            }
            if sentence_marks.is_some() || line_ends.is_some() || clause_marks.is_some() {
                return Err(PyValueError::new_err("a partition's units are the caller's own: the layers' rules read none of them"));
            }
            let ends: Vec<usize> = spans.iter().flat_map(|&(start, end)| [start, end]).collect();
            let at = input.bytes_at(&ends)?;
            let spans = at.chunks(2).map(|pair| (pair[0], pair[1])).collect();
            trex::supertoken::UnitLayer::partition(spans, input.bytes.len()).map_err(PyValueError::new_err)
        }
        None => trex::supertoken::UnitLayer::named_over(layer, sentence_marks, line_ends, clause_marks, &input.bytes).map_err(PyValueError::new_err),
    }
}

/// The name of the layer `layer` read where the grain `unit` is the
/// supertoken grain, none at another.
fn layer_name(unit: trex::ast::Grain, layer: &trex::supertoken::UnitLayer) -> Option<String> {
    (unit == trex::ast::Grain::Super).then(|| layer.name().to_string())
}

/// What a frame is read for, by where it begins and ends: a byte span as a
/// field keeps it, a token, or a supertoken.
trait ByteSpan {
    /// Where the unit begins and ends.
    fn range(&self) -> (usize, usize);
}

impl ByteSpan for (usize, usize) {
    fn range(&self) -> (usize, usize) {
        *self
    }
}

impl ByteSpan for trex::token::Token {
    fn range(&self) -> (usize, usize) {
        (self.start(), self.end())
    }
}

impl ByteSpan for trex::supertoken::SuperToken {
    fn range(&self) -> (usize, usize) {
        (self.start, self.end)
    }
}

/// The units a flow was read over: the significant tokens, or the
/// supertokens.
enum FlowUnits {
    Tokens(std::sync::Arc<Vec<trex::token::Token>>),
    Supers(Vec<trex::supertoken::SuperToken>),
}

impl FlowUnits {
    /// The frames of the units at `indices`, as [`AxisInput::frames_at`]
    /// builds them.
    fn frames<T>(
        &self,
        input: &AxisInput,
        py: Python<'_>,
        indices: &[usize],
        frame: impl Fn(usize, usize, Py<PyAny>) -> PyResult<T>,
    ) -> PyResult<Vec<T>> {
        match self {
            FlowUnits::Tokens(toks) => input.frames_at(py, toks.as_slice(), indices, frame),
            FlowUnits::Supers(units) => input.frames_at(py, units.as_slice(), indices, frame),
        }
    }

    /// The indices of the units `points` mark, as [`tokens_at`] finds them.
    fn at(&self, points: &[usize]) -> PyResult<Vec<usize>> {
        match self {
            FlowUnits::Tokens(toks) => tokens_at(toks.as_slice(), points),
            FlowUnits::Supers(units) => tokens_at(units.as_slice(), points),
        }
    }
}

/// From this many bytes an axis lexes its input across the cores, as the
/// commands do.
const LEX_ACROSS_FROM: usize = 1 << 20;

/// The tokens of `bytes` as the declarations in `shapes` lex them: every
/// token, or only the significant ones, which leaves out whitespace.
pub(crate) fn lexed(bytes: &[u8], shapes: &trex::ShapeSet, significant: bool) -> Vec<trex::token::Token> {
    let toks = if shapes.is_empty() && bytes.len() < LEX_ACROSS_FROM {
        trex::lexer::lex(bytes)
    } else if shapes.is_empty() {
        trex::lattice::whole_lex(bytes)
    } else {
        trex::lexer::lex_with_shapes(bytes, &trex::lexer::blob_runs(bytes), shapes, 0)
    };
    if significant { toks.into_iter().filter(trex::token::Token::is_significant).collect() } else { toks }
}

/// The index of the token that begins at byte `at`, among spans sorted by
/// where they begin. A point an axis marks is where a token begins, so a
/// byte that begins none is a reading this cannot place, raised rather than
/// dropped.
fn token_at<S: ByteSpan>(spans: &[S], at: usize) -> PyResult<usize> {
    let i = spans.partition_point(|span| span.range().0 < at);
    match spans.get(i).map(|span| span.range()) {
        Some((s, _)) if s == at => Ok(i),
        _ => Err(PyRuntimeError::new_err(format!("trex marked byte {at}, which begins no token the axis read"))),
    }
}

/// The indices of the tokens `points` mark, in the order given.
fn tokens_at<S: ByteSpan>(spans: &[S], points: &[usize]) -> PyResult<Vec<usize>> {
    points.iter().map(|&b| token_at(spans, b)).collect()
}

/// Every index below `n` where `detail` asks for every frame, and none
/// otherwise.
fn all(detail: bool, n: usize) -> Vec<usize> {
    if detail { (0..n).collect() } else { Vec::new() }
}

/// A cut given to a keyword, or `default` where none is: a cut must be a
/// finite number, since `nan` passes no point and an infinite cut every
/// point or none.
fn cut(keyword: &str, given: Option<f32>, default: f32) -> PyResult<f32> {
    match given {
        Some(v) if !v.is_finite() => Err(PyValueError::new_err(format!("{keyword}= takes a finite number, not {v}"))),
        Some(v) => Ok(v),
        None => Ok(default),
    }
}

/// A symmetry group named as the `trex` command names one, with the name as
/// given.
fn group_of(name: &str) -> PyResult<(String, trex::orbit::OrbitGroup)> {
    let name = name.trim();
    match trex::orbit::OrbitGroup::parse(name) {
        Some(g) => Ok((name.to_string(), g)),
        None => Err(PyValueError::new_err(format!(
            "group={name:?} names no group: use identity, case, case/ascii, case/full, case/lower, notation, shape, \
             e8, ip, url, time, path, fold, numeric, or a typed relation such as subnet/24, domain or day"
        ))),
    }
}

axis_class! {
    /// One token's magnitude reading.
    MagnitudeFrame repr(offset, text, magnitude) {
        /// Where the token starts, in the input's units.
        offset: usize,
        /// The token's text, in the input's type.
        text: Py<PyAny>,
        /// The token's order of magnitude: log10 of the absolute value of a
        /// number or of a value with a unit, log2 of any other token's length
        /// in bytes. A duration counts in milliseconds, a size in bytes.
        magnitude: f32,
        /// The change in magnitude from the token before.
        gradient: f32,
        /// The sum of squared magnitudes over the 16 tokens ending at this
        /// one.
        energy: f32,
    }
}

axis_class! {
    /// One supertoken's magnitude, read over its tile: the supertoken and the
    /// bytes back to the one before it.
    MagnitudeSupertoken repr(offset, text, mean) {
        /// Where the supertoken starts, in the input's units.
        offset: usize,
        /// The supertoken's text, in the input's type.
        text: Py<PyAny>,
        /// The tile's tokens, whitespace left out.
        tokens: u32,
        /// The tile's mean magnitude, 0 for no tokens.
        mean: f32,
        /// The tile's largest magnitude; `None` for no tokens.
        max: Option<f32>,
        /// The tile's energy, the sum of its squared magnitudes.
        energy: f32,
        /// How many of the tile's number tokens read as a number, with
        /// `numbers=True`; `None` otherwise.
        numbers: Option<u64>,
    }
}

axis_class! {
    /// The magnitude axis over one input: the order of magnitude each token
    /// carries, where it jumps, and the tokens far from the input's mean.
    MagnitudeReport repr(path, tokens, total_energy) {
        /// The file read; `None` for a text.
        path: Option<String>,
        /// The input's length in its units.
        length: usize,
        /// How many tokens the axis read, whitespace left out.
        tokens: usize,
        /// The sum of squared magnitudes over the whole input.
        total_energy: f32,
        /// The token of greatest magnitude; `None` for an input with no
        /// tokens.
        peak: Option<Py<MagnitudeFrame>>,
        /// The tokens whose magnitude differs from the one before by at least
        /// `jump_threshold` orders, three by default.
        jumps: Vec<Py<MagnitudeFrame>>,
        /// The tokens whose magnitude is at least `outlier_sigma` standard
        /// deviations from the input's mean, two and a half by default.
        outliers: Vec<Py<MagnitudeFrame>>,
        /// Every token's frame, with `detail=True`.
        frames: Vec<Py<MagnitudeFrame>>,
        /// What the numbers share below their values, with `numbers=True`;
        /// `None` otherwise.
        numbers: Option<Py<NumberReport>>,
        /// The numbers of each supertoken of the lens's reading, over its
        /// tile, with `lens=` and `grain="super"`; empty otherwise.
        number_tiles: Vec<Py<NumberTile>>,
        /// The grain read: `"token"`, `"byte"` or `"super"` for the
        /// supertokens.
        grain: String,
        /// The layer the supertokens are, with `grain="super"`: `"role"`,
        /// `"line"`, `"sentence"`, `"clause"`, `"paragraph"`, `"document"`,
        /// `"partition"` or `"record"`.
        layer: Option<String>,
        /// Each supertoken's reading over its tile, with `grain="super"`.
        supertokens: Vec<Py<MagnitudeSupertoken>>,
    }
}

axis_class! {
    /// What the numbers of an input share below their values: the finest
    /// place a digit is written at, the step every value is a whole multiple
    /// of, and how often each digit leads one, against the leading-digit law.
    NumberReport repr(count, decimals, step) {
        /// How many number tokens were read, the unread ones among them.
        count: u64,
        /// How many number tokens do not read as a number.
        unread: u64,
        /// How many numbers read as zero.
        zeros: u64,
        /// The most decimal places a number writes.
        decimals: u64,
        /// The power of ten of the finest digit a number writes, its trailing
        /// zeros among its digits; `None` where no number reads.
        finest: Option<i64>,
        /// The largest value every number is a whole multiple of, a
        /// `decimal.Decimal` exact at any size; `None` where every number
        /// that reads is zero, or none reads.
        step: Option<Py<PyAny>>,
        /// How many nonzero numbers lead with each digit, 1 to 9 in order.
        leading: Vec<u64>,
        /// The mean distance between each leading digit's share of the
        /// nonzero numbers and the share the leading-digit law gives it;
        /// `None` where no number is nonzero.
        law_distance: Option<f64>,
        /// How many numbers were read from each kind of unit that is not
        /// text, as `{"sample": 54024}`; empty where every number was of
        /// text.
        kinds: std::collections::BTreeMap<String, u64>,
        /// The OR of the magnitudes of the integers read from units that are
        /// not text; `None` where no such integer is nonzero.
        or_bits: Option<u64>,
        /// The low bits zero in every nonzero integer of those units; `None`
        /// where none was read.
        low_zero_bits: Option<u32>,
        /// The bits the largest magnitude of those integers takes; `None`
        /// where none was read.
        high_bits: Option<u32>,
        /// The bits an integer of the cut's units is stored in, where the cut
        /// declares one width for all of them; `None` otherwise.
        width: Option<u32>,
    }
}

axis_class! {
    /// The numbers of one supertoken of a lens's reading, over its tile, the
    /// supertoken and the units back to the one before it.
    NumberTile repr(start, end, count) {
        /// Where the tile starts, in the cut's positions: samples, pixels or
        /// atoms where the cut counts them, else bytes of what it read.
        start: usize,
        /// Where the tile ends.
        end: usize,
        /// How many numbers the tile reads.
        count: u64,
        /// How many of them read as zero.
        zeros: u64,
    }
}

/// The Python reading of a number profile, its step a `decimal.Decimal`,
/// `width` the bits the integers of its units are stored in where the cut
/// declares one.
fn number_report(py: Python<'_>, n: &trex::numbers::NumberProfile, width: Option<u32>) -> PyResult<NumberReport> {
    let step = match &n.step {
        Some(step) => Some(py.import("decimal")?.getattr("Decimal")?.call1((step.to_text(),))?.unbind()),
        None => None,
    };
    let kinds = trex::numbers::NumberKind::ALL
        .into_iter()
        .filter(|kind| *kind != trex::numbers::NumberKind::Text && n.of_kind(*kind) > 0)
        .map(|kind| (kind.name().to_string(), n.of_kind(kind)))
        .collect();
    Ok(NumberReport {
        count: n.count,
        unread: n.unread,
        zeros: n.zeros(),
        decimals: n.decimals(),
        finest: n.finest,
        step,
        leading: n.leading.to_vec(),
        law_distance: n.leading_law_distance(),
        kinds,
        or_bits: (n.or_bits() != 0).then(|| n.or_bits()),
        low_zero_bits: n.low_zero_bits(),
        high_bits: n.high_bits(),
        width,
    })
}

/// The magnitude axis: each token's order of magnitude, its change from the
/// token before, and the energy of the window behind it. The magnitude of a
/// number is log10 of its value, and so is that of a duration in
/// milliseconds, a size in bytes, a percentage, an amount of money and a
/// quantity; any other token's is log2 of its length. Jumps are the tokens
/// where it changes by at least
/// `jump_threshold` orders from the token before, three by default;
/// outliers the tokens at least `outlier_sigma` standard deviations from
/// the input's mean, two and a half by default. `lib=` lexes under a
/// library's declarations; `detail=True` adds every token's frame;
/// `numbers=True` adds what the numbers share below their values, and
/// `lens=` reads them through a lens instead of the input's default lex, such
/// as `samples` or `rows`: the values of its cut's units, of a file's own
/// bytes, which may be binary. With `grain="super"` it adds each supertoken of
/// the lens's reading with the numbers of its tile. The whole input reads the
/// same at every grain; `grain="super"` adds each supertoken's reading over
/// its tile, the supertoken and the bytes back to the one before it.
/// `layer=` names the supertokens read, by default `"line"` for a log,
/// `"sentence"` for prose and `"role"` otherwise, as detection reads the
/// input; or `"role"`,`"line"`,
/// `"sentence"`, `"clause"`, `"paragraph"` or `"document"`, read by the rules
/// `sentence_marks=`, `line_ends=` and `clause_marks=` name; `partition=`
/// gives the caller's own.
#[pyfunction]
#[pyo3(signature = (text = None, *, path = None, lib = None, grain = "token", detail = false, jump_threshold = None, outlier_sigma = None, numbers = false, lens = None, layer = None, sentence_marks = None, line_ends = None, clause_marks = None, partition = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn magnitude(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
    lib: Option<&Bound<'_, PyAny>>,
    grain: &str,
    detail: bool,
    jump_threshold: Option<f32>,
    outlier_sigma: Option<f32>,
    numbers: bool,
    lens: Option<&str>,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
) -> PyResult<MagnitudeReport> {
    use trex::ast::Grain;
    let Some(unit) = Grain::parse(grain) else {
        return Err(PyValueError::new_err(format!("grain takes 'byte', 'token' or 'super', not {grain:?}")));
    };
    if lens.is_some() && !numbers {
        return Err(PyValueError::new_err("lens= reads the numbers, which numbers=True asks for"));
    }
    let defaults = trex::magnitude::MagnitudeConfig::default();
    let cfg = trex::magnitude::MagnitudeConfig {
        jump_threshold: cut("jump_threshold", jump_threshold, defaults.jump_threshold)?,
        outlier_sigma: cut("outlier_sigma", outlier_sigma, defaults.outlier_sigma)?,
        ..defaults
    };
    let shapes = crate::shapes_of(lib)?;
    let lens = lens.or(trex::numbers::NUMBERS_LENS).filter(|_| numbers);
    let expr = lens.map(|src| trex::lens::parse_with(src, &shapes)).transpose().map_err(PyValueError::new_err)?;
    // A lens reads a file's own bytes, beside the text the axis reads of them.
    let (input, file) = match (&expr, text, path) {
        (Some(_), None, Some(path)) => {
            let (input, file) = AxisInput::read_file(py, path)?;
            (input, Some(file))
        }
        (_, text, path) => (AxisInput::read(py, text, path)?, None),
    };
    let layered = layer_of(unit, layer, sentence_marks, line_ends, clause_marks, partition, &input)?;
    let bytes = &input.bytes[..];
    let tiles = unit == Grain::Super;
    let lensed = expr
        .as_ref()
        .map(|expr| {
            py.detach(|| match (&file, input.kept()) {
                (Some(file), _) => trex::numbers::of_lens(file, expr, &shapes, &[], tiles),
                (None, Some(whole)) => trex::numbers::of_lens_in(&whole, expr, &shapes, &[], tiles),
                (None, None) => trex::numbers::of_lens_in(bytes, expr, &shapes, &[], tiles),
            })
        })
        .transpose()
        .map_err(|e| match &input.path {
            Some(path) => crate::library::read_error_saying(&e, format!("{path}: {e}")),
            None => crate::library::read_error(&e),
        })?;
    if let Some(read) = &lensed
        && tiles
        && read.tiles.is_none()
    {
        let cut = read.path.last().copied().unwrap_or("cut");
        return Err(PyValueError::new_err(format!(
            "the {cut} cut makes no supertokens, so grain='super' has none to read; grain='byte' or 'token' reads it"
        )));
    }
    let text_numbers = numbers && lensed.is_none();
    let (toks, f, counted) = py.detach(|| match (input.kept(), shapes.is_empty()) {
        (Some(whole), true) => {
            let read = whole.read();
            let toks = std::sync::Arc::clone(read.significant_tokens());
            let counted = text_numbers.then(|| read.numbers());
            drop(read);
            (toks, trex::magnitude::analyze_in(&whole, &cfg), counted)
        }
        (None, true) => {
            let toks = trex::lattice::significant_lex(bytes);
            let f = trex::magnitude::analyze_across_cores_with(&toks, bytes, &cfg);
            let counted = text_numbers.then(|| trex::numbers::of_tokens(bytes, &toks));
            (std::sync::Arc::new(toks), std::sync::Arc::new(f), counted)
        }
        (_, false) => {
            let toks = lexed(bytes, &shapes, true);
            let f = trex::magnitude::analyze_with(&toks, bytes, &cfg);
            let counted = text_numbers.then(|| trex::numbers::of_tokens(bytes, &toks));
            (std::sync::Arc::new(toks), std::sync::Arc::new(f), counted)
        }
    });
    let mut supertokens = Vec::new();
    if unit == Grain::Super {
        // Each supertoken of the layer with its magnitudes and its numbers
        // over its tile: the kept ones of a `trex.Input` for the role cut or
        // a text layer, else folded here.
        let (units, readings) = py.detach(|| match (input.kept(), shapes.is_empty(), trex::lattice::Rung::of_layer(&layered)) {
            (Some(whole), true, Some(rung)) => {
                let read = whole.read();
                let units = std::sync::Arc::clone(match rung {
                    trex::lattice::Rung::Text(layer) => read.text_units(layer),
                    _ => read.supertokens(),
                });
                let magnitudes = read.magnitude_profiles(rung);
                let counts = text_numbers.then(|| read.number_profiles(rung));
                let readings: Vec<_> = (0..units.len()).map(|k| (magnitudes.run(k, k + 1), counts.map(|p| p.run(k, k + 1)))).collect();
                (units, readings)
            }
            _ => {
                let full = lexed(bytes, &shapes, false);
                let units = std::sync::Arc::new(layered.units(&full, bytes));
                let ctx = trex::profile::AxisCtx::new(bytes);
                let magnitudes: Vec<trex::profile::MagnitudeProfile> = trex::profile::fold_tiles_across_cores(&units, &full, bytes.len(), &ctx);
                let mut counts: Option<Vec<trex::numbers::NumberProfile>> = text_numbers.then(|| trex::profile::fold_tiles_across_cores(&units, &full, bytes.len(), &ctx));
                let readings: Vec<_> =
                    magnitudes.into_iter().enumerate().map(|(k, m)| (m, counts.as_mut().map(|c| std::mem::take(&mut c[k])))).collect();
                (units, readings)
            }
        });
        let starts: Vec<usize> = units.iter().map(|u| u.start).collect();
        for ((u, offset), (m, n)) in units.iter().zip(input.offsets(&starts)).zip(readings) {
            supertokens.push(Py::new(
                py,
                MagnitudeSupertoken {
                    offset,
                    text: input.piece(py, (u.start, u.end)),
                    tokens: m.count,
                    mean: m.mean(),
                    max: (m.count > 0).then_some(m.max),
                    energy: m.energy(),
                    numbers: n.map(|n| n.read()),
                },
            )?);
        }
    }
    let mut number_tiles = Vec::new();
    if let Some(tiles) = lensed.as_ref().and_then(|read| read.tiles.as_ref()) {
        for tile in tiles {
            let tile = NumberTile { start: tile.start, end: tile.end, count: tile.numbers.count, zeros: tile.numbers.zeros() };
            number_tiles.push(Py::new(py, tile)?);
        }
    }
    let numbers = match (&lensed, counted) {
        (Some(read), _) => Some(Py::new(py, number_report(py, &read.profile, read.width)?)?),
        (None, Some(n)) => Some(Py::new(py, number_report(py, &n, None)?)?),
        (None, None) => None,
    };
    let frame = |i: usize, offset: usize, text: Py<PyAny>| {
        let r = &f.frames[i];
        Py::new(py, MagnitudeFrame { offset, text, magnitude: r.magnitude, gradient: r.gradient, energy: r.energy })
    };
    let peak = f.frames.iter().enumerate().max_by(|a, b| a.1.magnitude.total_cmp(&b.1.magnitude)).map(|(i, _)| i);
    Ok(MagnitudeReport {
        length: input.length(),
        tokens: f.n_tokens,
        total_energy: f.total_energy,
        peak: input.frames_at(py, toks.as_slice(), &Vec::from_iter(peak), frame)?.pop(),
        jumps: input.frames_at(py, toks.as_slice(), &tokens_at(toks.as_slice(), &f.jumps)?, frame)?,
        outliers: input.frames_at(py, toks.as_slice(), &f.outliers(), frame)?,
        frames: input.frames_at(py, toks.as_slice(), &all(detail, f.frames.len()), frame)?,
        numbers,
        number_tiles,
        grain: unit.name().to_string(),
        layer: layer_name(unit, &layered),
        supertokens,
        path: input.path,
    })
}

axis_class! {
    /// One token's stress reading.
    StressFrame repr(offset, text, depth) {
        /// Where the token starts, in the input's units.
        offset: usize,
        /// The token's text, in the input's type.
        text: Py<PyAny>,
        /// How many paired brackets enclose the token.
        depth: i32,
        /// How many tokens the innermost open bracket has been held open.
        strain: f32,
        /// How many tokens every open bracket has been held open, summed.
        load: f32,
    }
}

axis_class! {
    /// The stress axis over one input: how deeply the brackets nest at each
    /// token, the peaks of that nesting, and where it releases.
    StressReport repr(path, tokens, max_depth) {
        /// The file read; `None` for a text.
        path: Option<String>,
        /// The input's length in its units.
        length: usize,
        /// How many tokens the axis read, whitespace left out.
        tokens: usize,
        /// The deepest nesting reached.
        max_depth: i32,
        /// The token carrying the greatest load; `None` for an input with no
        /// tokens.
        peak_load: Option<Py<StressFrame>>,
        /// The tokens at a local maximum of depth, at least
        /// `peak_min_depth` deep, two by default.
        peaks: Vec<Py<StressFrame>>,
        /// The tokens where the depth starts to fall from a level at least
        /// `fracture_min_depth` deep, two by default: where a nested
        /// structure begins to close.
        fractures: Vec<Py<StressFrame>>,
        /// Every token's frame, with `detail=True`.
        frames: Vec<Py<StressFrame>>,
        /// The nesting the lines' indentation writes, with `indentation=True`.
        indentation: Option<Py<Indentation>>,
        /// The brackets the lexer left unpaired, with `unpaired=True`.
        unpaired: Option<Py<Unpaired>>,
        /// The grain read: `"token"`, `"byte"` or `"super"` for the
        /// supertokens.
        grain: String,
        /// The layer the supertokens are, with `grain="super"`: `"role"`,
        /// `"line"`, `"sentence"`, `"clause"`, `"paragraph"`, `"document"`,
        /// `"partition"` or `"record"`.
        layer: Option<String>,
        /// Each supertoken's reading over its tile, with `grain="super"`.
        supertokens: Vec<Py<StressSupertoken>>,
    }
}

axis_class! {
    /// One supertoken's stress, read over its tile: the supertoken and the
    /// bytes back to the one before it.
    StressSupertoken repr(offset, text, max_depth) {
        /// Where the supertoken starts, in the input's units.
        offset: usize,
        /// The supertoken's text, in the input's type.
        text: Py<PyAny>,
        /// The tile's tokens, whitespace left out.
        tokens: u32,
        /// How many paired brackets enclose the tile's deepest token.
        max_depth: u32,
        /// The tile's tokens' mean depth, 0 for no tokens.
        mean_depth: f32,
        /// The lines that start in the tile, with `indentation=True`.
        lines: Option<u64>,
        /// Of them, the ones that are not blank and are indented, with
        /// `indentation=True`.
        indented: Option<u64>,
        /// The widest indentation of those lines, in bytes, with
        /// `indentation=True`.
        widest: Option<u64>,
        /// The brackets in the tile the lexer left unpaired, with
        /// `unpaired=True`.
        unpaired: Option<u64>,
    }
}

axis_class! {
    /// How an input's lines are indented: a line's indentation is the spaces
    /// and tabs it starts with, in bytes, and a line with nothing after them
    /// is blank.
    Indentation repr(lines, indented, step) {
        /// The input's lines.
        lines: u64,
        /// Of them, the blank lines.
        blank: u64,
        /// The lines that are not blank and are indented.
        indented: u64,
        /// The lines that are not blank whose indentation holds a tab.
        tabbed: u64,
        /// The lines that are not blank whose indentation holds both a tab and
        /// a space.
        mixed: u64,
        /// The largest width every indented line's width is a whole multiple
        /// of, in bytes: 0 where no line is indented.
        step: u64,
        /// The widest indentation of a line that is not blank, in bytes.
        widest: u64,
        /// How many steps deep the widest line is: 0 where no line is indented.
        deepest: u64,
        /// The sum of the widths of the lines that are not blank.
        width_sum: u64,
        /// How far the indentation rises from one line that is not blank to
        /// the next, in bytes: the levels it opens.
        rise: u64,
        /// How far it falls: the levels it closes.
        fall: u64,
    }
}

axis_class! {
    /// One kind of bracket in an input.
    Brackets repr(kind, unpaired_opens, unpaired_closes) {
        /// The kind as its open and its close: `"()"`, `"[]"` or `"{}"`.
        kind: String,
        /// The opens.
        opens: u64,
        /// The closes.
        closes: u64,
        /// The opens the lexer paired with no close.
        unpaired_opens: u64,
        /// The closes the lexer paired with no open.
        unpaired_closes: u64,
        /// The closes no open of the kind meets, the kind read on its own.
        unmet_closes: u64,
        /// The opens no close of the kind meets, the kind read on its own.
        unmet_opens: u64,
    }
}

axis_class! {
    /// The brackets of an input the lexer left unpaired, which the stress
    /// axis reads no level from. The lexer pairs a close only with the
    /// nearest open, and only where that open is of its kind, so a kind read
    /// on its own may meet what the lexer leaves unpaired.
    Unpaired repr(count, brackets) {
        /// How many brackets the lexer left unpaired.
        count: u64,
        /// How many brackets the input has.
        brackets: u64,
        /// Each kind's brackets: parentheses, square brackets and braces.
        kinds: Vec<Py<Brackets>>,
        /// Each unpaired bracket's frame, in the order of the input.
        at: Vec<Py<StressFrame>>,
    }
}

/// The Python reading of an input's indentation.
fn indentation_report(p: &trex::nesting::IndentProfile) -> Indentation {
    Indentation {
        lines: p.lines,
        blank: p.blank,
        indented: p.indented,
        tabbed: p.tabbed,
        mixed: p.mixed,
        step: p.step,
        widest: p.widest,
        deepest: p.depth_of(p.widest),
        width_sum: p.width_sum,
        rise: p.rise,
        fall: p.fall,
    }
}

/// The stress axis: how deeply the paired brackets nest at each token, how
/// long the innermost has been held open, and how long all of them
/// together. Peaks are the local maxima of depth at least `peak_min_depth`
/// deep, and fractures the tokens where the depth starts to fall from a
/// level at least `fracture_min_depth` deep, both two by default; an
/// unpaired bracket opens no level. `indentation=True` adds the nesting the
/// lines' indentation writes, and `unpaired=True` the brackets the lexer left
/// unpaired, each kind's counts and where each unpaired bracket is. The whole
/// input reads the same at every grain; `grain="super"` adds each
/// supertoken's reading over its tile, the supertoken and the bytes back to
/// the one before it. `layer=` names the supertokens read, `"role"` by
/// default, `"line"`, `"sentence"`, `"clause"`, `"paragraph"` or
/// `"document"`, read by the rules `sentence_marks=`, `line_ends=` and
/// `clause_marks=` name; `partition=` gives the caller's own.
#[pyfunction]
#[pyo3(signature = (text = None, *, path = None, lib = None, grain = "token", detail = false, peak_min_depth = None, fracture_min_depth = None, indentation = false, unpaired = false, layer = None, sentence_marks = None, line_ends = None, clause_marks = None, partition = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn stress(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
    lib: Option<&Bound<'_, PyAny>>,
    grain: &str,
    detail: bool,
    peak_min_depth: Option<u16>,
    fracture_min_depth: Option<u16>,
    indentation: bool,
    unpaired: bool,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
) -> PyResult<StressReport> {
    use trex::ast::Grain;
    let Some(unit) = Grain::parse(grain) else {
        return Err(PyValueError::new_err(format!("grain takes 'byte', 'token' or 'super', not {grain:?}")));
    };
    let defaults = trex::stress::StressConfig::default();
    let cfg = trex::stress::StressConfig {
        peak_min_depth: peak_min_depth.unwrap_or(defaults.peak_min_depth),
        fracture_min_depth: fracture_min_depth.unwrap_or(defaults.fracture_min_depth),
    };
    let shapes = crate::shapes_of(lib)?;
    let input = AxisInput::read(py, text, path)?;
    let layered = layer_of(unit, layer, sentence_marks, line_ends, clause_marks, partition, &input)?;
    let bytes = &input.bytes[..];
    // A trex.Input keeps the indentation and the brackets it reads, unless
    // declared atoms decide the lex.
    let folded = |toks: &[trex::token::Token]| -> trex::nesting::BracketProfile {
        trex::profile::fold_tokens(0, toks, &trex::profile::AxisCtx::new(bytes))
    };
    let (toks, f, indent, brackets) = py.detach(|| match (input.kept(), shapes.is_empty()) {
        (Some(whole), true) => {
            let read = whole.read();
            let toks = std::sync::Arc::clone(read.significant_tokens());
            let indent = indentation.then(|| read.indentation());
            let brackets = unpaired.then(|| read.brackets());
            drop(read);
            (toks, trex::stress::analyze_in(&whole, &cfg), indent, brackets)
        }
        (None, true) => {
            let toks = trex::lattice::significant_lex(bytes);
            let f = trex::stress::analyze_across_cores_with(&toks, bytes, &cfg);
            let indent = indentation.then(|| trex::nesting::IndentProfile::of_lines(bytes, 0, bytes.len()));
            let brackets = unpaired.then(|| folded(&toks));
            (std::sync::Arc::new(toks), std::sync::Arc::new(f), indent, brackets)
        }
        (_, false) => {
            let toks = lexed(bytes, &shapes, true);
            let f = trex::stress::analyze_with(&toks, bytes, &cfg);
            let indent = indentation.then(|| trex::nesting::IndentProfile::of_lines(bytes, 0, bytes.len()));
            let brackets = unpaired.then(|| folded(&toks));
            (std::sync::Arc::new(toks), std::sync::Arc::new(f), indent, brackets)
        }
    });
    let mut supertokens = Vec::new();
    if unit == Grain::Super {
        // Each supertoken of the layer with its depths, its lines and its
        // brackets over its tile: the kept ones of a `trex.Input` for the role
        // cut or a text layer, else folded here.
        let (units, readings) = py.detach(|| match (input.kept(), shapes.is_empty(), trex::lattice::Rung::of_layer(&layered)) {
            (Some(whole), true, Some(rung)) => {
                let read = whole.read();
                let units = std::sync::Arc::clone(match rung {
                    trex::lattice::Rung::Text(layer) => read.text_units(layer),
                    _ => read.supertokens(),
                });
                let depths = read.stress_profiles(rung);
                let lines = indentation.then(|| read.indent_profiles(rung));
                let brackets = unpaired.then(|| read.bracket_profiles(rung));
                let readings: Vec<_> =
                    (0..units.len()).map(|k| (depths.run(k, k + 1), lines.map(|p| p.run(k, k + 1)), brackets.map(|p| p.run(k, k + 1)))).collect();
                (units, readings)
            }
            _ => {
                let full = lexed(bytes, &shapes, false);
                let units = std::sync::Arc::new(layered.units(&full, bytes));
                let ctx = trex::profile::AxisCtx { stress: Some((&*f, toks.as_slice())), ..trex::profile::AxisCtx::new(bytes) };
                let depths: Vec<trex::profile::StressProfile> = trex::profile::fold_tiles_across_cores(&units, &full, bytes.len(), &ctx);
                let mut brackets: Option<Vec<trex::nesting::BracketProfile>> =
                    unpaired.then(|| trex::profile::fold_tiles_across_cores(&units, &full, bytes.len(), &trex::profile::AxisCtx::new(bytes)));
                let spans: Vec<(usize, usize)> = trex::supertoken::tile_spans(&units, bytes.len()).collect();
                let readings: Vec<_> = depths
                    .into_iter()
                    .enumerate()
                    .map(|(k, d)| {
                        let lines = indentation.then(|| trex::nesting::IndentProfile::of_lines(bytes, spans[k].0, spans[k].1));
                        (d, lines, brackets.as_mut().map(|b| std::mem::take(&mut b[k])))
                    })
                    .collect();
                (units, readings)
            }
        });
        let starts: Vec<usize> = units.iter().map(|u| u.start).collect();
        for ((u, offset), (d, lines, brackets)) in units.iter().zip(input.offsets(&starts)).zip(readings) {
            supertokens.push(Py::new(
                py,
                StressSupertoken {
                    offset,
                    text: input.piece(py, (u.start, u.end)),
                    tokens: d.count,
                    max_depth: u32::from(d.max_depth),
                    mean_depth: d.mean_depth(),
                    lines: lines.map(|l| l.lines),
                    indented: lines.map(|l| l.indented),
                    widest: lines.map(|l| l.widest),
                    unpaired: brackets.map(|b| b.unpaired()),
                },
            )?);
        }
    }
    let frame = |i: usize, offset: usize, text: Py<PyAny>| {
        let r = &f.frames[i];
        Py::new(py, StressFrame { offset, text, depth: i32::from(r.depth), strain: r.strain, load: r.load })
    };
    let indentation = match indent {
        Some(p) => Some(Py::new(py, indentation_report(&p))?),
        None => None,
    };
    let unpaired = match brackets {
        Some(p) => {
            let kinds = ["()", "[]", "{}"]
                .iter()
                .enumerate()
                .map(|(k, kind)| {
                    let (opens, closes) = (p.opens[k], p.closes[k]);
                    let (unpaired_opens, unpaired_closes) = (p.unpaired_opens[k], p.unpaired_closes[k]);
                    let (unmet_closes, unmet_opens) = (p.balance[k].closes, p.balance[k].opens);
                    Py::new(py, Brackets { kind: (*kind).to_string(), opens, closes, unpaired_opens, unpaired_closes, unmet_closes, unmet_opens })
                })
                .collect::<PyResult<Vec<_>>>()?;
            let places: Vec<usize> = trex::nesting::unpaired(toks.as_slice()).collect();
            let at = input.frames_at(py, toks.as_slice(), &places, frame)?;
            let brackets = p.opens.iter().chain(&p.closes).sum();
            Some(Py::new(py, Unpaired { count: p.unpaired(), brackets, kinds, at })?)
        }
        None => None,
    };
    let peak = f.frames.iter().enumerate().max_by(|a, b| a.1.load.total_cmp(&b.1.load)).map(|(i, _)| i);
    Ok(StressReport {
        indentation,
        unpaired,
        length: input.length(),
        tokens: f.n_tokens,
        max_depth: i32::from(f.max_depth),
        peak_load: input.frames_at(py, toks.as_slice(), &Vec::from_iter(peak), frame)?.pop(),
        peaks: input.frames_at(py, toks.as_slice(), &tokens_at(toks.as_slice(), &f.peaks)?, frame)?,
        fractures: input.frames_at(py, toks.as_slice(), &tokens_at(toks.as_slice(), &f.fractures)?, frame)?,
        frames: input.frames_at(py, toks.as_slice(), &all(detail, f.frames.len()), frame)?,
        grain: unit.name().to_string(),
        layer: layer_name(unit, &layered),
        supertokens,
        path: input.path,
    })
}

axis_class! {
    /// One unit's flow reading.
    FlowFrame repr(offset, text, direction) {
        /// Where the unit starts, in the input's units.
        offset: usize,
        /// The unit's text, in the input's type.
        text: Py<PyAny>,
        /// The signal's change per unit, averaged over the `window` units
        /// ending at this one, four by default.
        slope: f32,
        /// Which way the trend runs: `"rising"`, `"falling"`, or `"steady"`
        /// where the slope is within `steady_band` of zero, 0.05 by default.
        direction: String,
        /// How many consecutive units have held the same direction, rising
        /// or falling.
        momentum: i32,
    }
}

axis_class! {
    /// One unit's analytic reading: the signal's position in its swing.
    AnalyticFrame repr(offset, text, amplitude) {
        /// Where the unit starts, in the input's units.
        offset: usize,
        /// The unit's text, in the input's type.
        text: Py<PyAny>,
        /// The envelope of the signal's swing around its running mean.
        amplitude: f32,
        /// The unit's position in the swing, in radians from -pi to pi.
        phase: f32,
        /// How fast the swing runs, in radians a unit: the phase's advance
        /// from the unit before.
        frequency: f32,
    }
}

axis_class! {
    /// The flow axis over one input: the trend of a per-unit signal, how
    /// long each run of it lasts, and where it turns.
    FlowReport repr(path, tokens, signal) {
        /// The file read; `None` for a text.
        path: Option<String>,
        /// The input's length in its units.
        length: usize,
        /// How many tokens the input has, whitespace left out.
        tokens: usize,
        /// The stream the trend was read over: `"token"`, or `"super"` for
        /// the supertokens.
        grain: String,
        /// The layer the supertokens are, with `grain="super"`: `"role"`,
        /// `"line"`, `"sentence"`, `"clause"`, `"paragraph"`, `"document"`,
        /// `"partition"` or `"record"`.
        layer: Option<String>,
        /// How many units the axis read at that grain.
        units: usize,
        /// The signal whose trend was read: `"magnitude"`, `"stress"` or
        /// `"length"`.
        signal: String,
        /// The unit holding the longest run; `None` for an input with no
        /// units.
        peak_momentum: Option<Py<FlowFrame>>,
        /// The units where the trend turns between rising and falling.
        reversals: Vec<Py<FlowFrame>>,
        /// Every unit's frame, with `detail=True`.
        frames: Vec<Py<FlowFrame>>,
        /// How many units past a unit its analytic reading uses, with
        /// `analytic=True`; `None` without it. The last `latency` units
        /// have no reading.
        latency: Option<usize>,
        /// Every unit's analytic reading that has one, with
        /// `analytic=True`.
        analytic: Vec<Py<AnalyticFrame>>,
    }
}

/// The flow axis: the trend of a per-token signal, how long it has run one
/// way, and where it reverses. `signal` is `"magnitude"`, each token's order
/// of magnitude as the magnitude axis reads it; `"stress"`, its nesting
/// depth as the stress axis reads it; or `"length"`, its length in bytes.
/// `grain="super"` reads it from supertoken to supertoken. `window` sets how
/// many units the slope is averaged over, four by default, and
/// `steady_band` how far from zero a slope reads as steady, 0.05 by
/// default. `analytic=True` adds the signal's position in its swing:
/// its envelope, its phase and how fast the swing runs. `layer=` names the
/// supertokens the super grain reads, by default `"line"` for a log,
/// `"sentence"` for prose and `"role"` otherwise, as detection reads the
/// input; or `"role"`,`"line"`,
/// `"sentence"`, `"clause"`, `"paragraph"`, `"document"` or `"record"`, read by the rules
/// `sentence_marks=`, `line_ends=` and `clause_marks=` name; `partition=`
/// gives the caller's own.
#[pyfunction]
#[pyo3(signature = (text = None, *, path = None, lib = None, signal = "magnitude", grain = "token", detail = false, analytic = false, window = None, steady_band = None, layer = None, sentence_marks = None, line_ends = None, clause_marks = None, partition = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn flow(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
    lib: Option<&Bound<'_, PyAny>>,
    signal: &str,
    grain: &str,
    detail: bool,
    analytic: bool,
    window: Option<usize>,
    steady_band: Option<f32>,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
) -> PyResult<FlowReport> {
    let read = match signal {
        "magnitude" => trex::flow::Signal::Magnitude,
        "stress" => trex::flow::Signal::StressDepth,
        "length" => trex::flow::Signal::Length,
        other => {
            return Err(PyValueError::new_err(format!(
                "signal takes 'magnitude', 'stress' or 'length', not {other:?}"
            )));
        }
    };
    let by_super = match grain {
        "token" => false,
        "super" => true,
        other => {
            return Err(PyValueError::new_err(format!(
                "grain takes 'token' or 'super', not {other:?}: the flow axis reads tokens or supertokens"
            )));
        }
    };
    let defaults = trex::flow::FlowConfig::default();
    let cfg = trex::flow::FlowConfig {
        window: window.unwrap_or(defaults.window),
        steady_band: cut("steady_band", steady_band, defaults.steady_band)?,
    };
    let shapes = crate::shapes_of(lib)?;
    let input = AxisInput::read(py, text, path)?;
    let unit = if by_super { trex::ast::Grain::Super } else { trex::ast::Grain::Token };
    let layered = layer_of(unit, layer, sentence_marks, line_ends, clause_marks, partition, &input)?;
    let bytes = &input.bytes[..];
    let (tokens, units, f, reading) = py.detach(|| {
        // The token grain's flow with no analytic reading and no declared
        // shape is the reading the library makes of an input, kept by a
        // `trex.Input`; at that grain the units are the tokens.
        if !by_super && !analytic && shapes.is_empty() {
            let (toks, f) = match input.kept() {
                Some(whole) => {
                    let toks = std::sync::Arc::clone(whole.read().significant_tokens());
                    (toks, trex::flow::analyze_in(&whole, read, &cfg))
                }
                None => {
                    let toks = trex::lattice::significant_lex(bytes);
                    let f = match read {
                        trex::flow::Signal::Magnitude => trex::flow::analyze_across_cores_with(&toks, bytes, &cfg),
                        trex::flow::Signal::StressDepth | trex::flow::Signal::Length => trex::flow::analyze_with(&toks, bytes, read, &cfg),
                    };
                    (std::sync::Arc::new(toks), std::sync::Arc::new(f))
                }
            };
            return (f.n_tokens, FlowUnits::Tokens(toks), f, None);
        }
        let sig = lexed(bytes, &shapes, true);
        if by_super {
            let toks = lexed(bytes, &shapes, false);
            let units = layered.units(&toks, bytes);
            let f = trex::flow::analyze_supertokens_with(&toks, &units, bytes, read, &cfg);
            let reading = analytic.then(|| trex::flow::analytic_supertokens(&toks, &units, bytes, read));
            (sig.len(), FlowUnits::Supers(units), std::sync::Arc::new(f), reading)
        } else {
            let f = trex::flow::analyze_with(&sig, bytes, read, &cfg);
            let reading = analytic.then(|| trex::flow::analytic(&sig, bytes, read));
            (sig.len(), FlowUnits::Tokens(std::sync::Arc::new(sig)), std::sync::Arc::new(f), reading)
        }
    });
    let frame = |i: usize, offset: usize, text: Py<PyAny>| {
        let r = &f.frames[i];
        let direction = match r.direction {
            1 => "rising",
            -1 => "falling",
            _ => "steady",
        };
        Py::new(
            py,
            FlowFrame { offset, text, slope: r.slope, direction: direction.to_string(), momentum: i32::from(r.momentum) },
        )
    };
    let peak = f.frames.iter().enumerate().max_by_key(|(_, r)| r.momentum).map(|(i, _)| i);
    // A unit's reading uses the signal `latency` units past it, so the last
    // `latency` units have none and carry no frame.
    let analytic_frames = match &reading {
        Some(a) => {
            let read: Vec<usize> = (0..f.n_tokens.saturating_sub(a.latency)).collect();
            units.frames(&input, py, &read, |i, offset, text| {
                Py::new(
                    py,
                    AnalyticFrame { offset, text, amplitude: a.amplitude[i], phase: a.phase[i], frequency: a.frequency[i] },
                )
            })?
        }
        None => Vec::new(),
    };
    Ok(FlowReport {
        length: input.length(),
        tokens,
        grain: grain.to_string(),
        layer: layer_name(unit, &layered),
        units: f.n_tokens,
        signal: signal.to_string(),
        peak_momentum: units.frames(&input, py, &Vec::from_iter(peak), frame)?.pop(),
        reversals: units.frames(&input, py, &units.at(&f.reversals)?, frame)?,
        frames: units.frames(&input, py, &all(detail, f.frames.len()), frame)?,
        latency: reading.as_ref().map(|a| a.latency),
        analytic: analytic_frames,
        path: input.path,
    })
}

axis_class! {
    /// One unit's observation reading: the entropy of the classes around
    /// it, seen from behind, from ahead and from both sides.
    ObservationFrame repr(offset, disagreement) {
        /// The unit's offset, in the input's units; each byte of a
        /// character written in several has a frame at the character's
        /// offset.
        offset: usize,
        /// The unit's text, in the input's type: at the byte grain the
        /// character the byte begins, `""` for a byte inside a character
        /// written in several, and of bytes the byte itself; the token or
        /// the supertoken otherwise.
        text: Py<PyAny>,
        /// The class entropy of the window before the unit, from 0 to 1.
        causal: f32,
        /// The class entropy of the window after the unit, from 0 to 1.
        anticausal: f32,
        /// The class entropy of the window centered on the unit, from 0 to 1.
        centered: f32,
        /// How far the two sides differ: causal less anticausal, unsigned.
        disagreement: f32,
    }
}

axis_class! {
    /// The observation axis over one input: where the text behind a point
    /// and the text ahead of it read differently.
    ObservationReport repr(path, length) {
        /// The file read; `None` for a text.
        path: Option<String>,
        /// The input's length in its units.
        length: usize,
        /// The stream read: `"byte"`, `"token"` or `"super"` for the
        /// supertokens.
        grain: String,
        /// The layer the supertokens are, with `grain="super"`: `"role"`,
        /// `"line"`, `"sentence"`, `"clause"`, `"paragraph"`, `"document"`,
        /// `"partition"` or `"record"`.
        layer: Option<String>,
        /// How many units the axis read at that grain.
        units: usize,
        /// The contested unit where the two sides differ most; `None` where
        /// none is contested.
        peak: Option<Py<ObservationFrame>>,
        /// The units where the two sides differ most: local maxima of
        /// disagreement at least `contested_threshold`, 0.2 by default; at
        /// the byte grain at least `contested_min_gap` bytes apart, 8 by
        /// default, the stronger of two closer maxima kept.
        contested: Vec<Py<ObservationFrame>>,
        /// Every unit's frame, with `detail=True`.
        frames: Vec<Py<ObservationFrame>>,
    }
}

/// The observation axis: the entropy of the classes behind each unit, ahead
/// of it and around it, and the points where behind and ahead differ most.
/// At the byte grain the classes are digits, letters, whitespace, other
/// characters and bytes that are not part of a well-formed UTF-8 character,
/// so the axis reads the texture of the text and not its words; a letter
/// outside ASCII is a letter, and any other character outside ASCII counts
/// once. `grain="token"` reads the sequence of token kinds
/// instead, and `grain="super"` the sequence of supertoken roles, each
/// lexed under `lib=`'s declarations where it is given; the byte grain reads
/// bytes and takes no library. `layer=` names the supertokens the super grain
/// reads, by default `"line"` for a log,
/// `"sentence"` for prose and `"role"` otherwise, as detection reads the
/// input; or `"role"`,`"line"`, `"sentence"`, `"clause"`,
/// `"paragraph"`, `"document"` or `"record"`, read by the rules `sentence_marks=`,
/// `line_ends=` and `clause_marks=` name; `partition=` gives the caller's
/// own.
#[pyfunction]
#[pyo3(signature = (text = None, *, path = None, lib = None, grain = "byte", detail = false, contested_threshold = None, contested_min_gap = None, layer = None, sentence_marks = None, line_ends = None, clause_marks = None, partition = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn observation(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
    lib: Option<&Bound<'_, PyAny>>,
    grain: &str,
    detail: bool,
    contested_threshold: Option<f32>,
    contested_min_gap: Option<usize>,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
) -> PyResult<ObservationReport> {
    use trex::ast::Grain;
    let Some(unit) = Grain::parse(grain) else {
        return Err(PyValueError::new_err(format!("grain takes 'byte', 'token' or 'super', not {grain:?}")));
    };
    if unit == Grain::Byte && lib.is_some() {
        return Err(PyValueError::new_err(
            "lib= decides how tokens are read, and the byte grain reads bytes; grain='token' or 'super' reads them",
        ));
    }
    let shapes = crate::shapes_of(lib)?;
    let defaults = trex::observation::ObservationConfig::default();
    let threshold = cut("contested_threshold", contested_threshold, defaults.contested_threshold)?;
    if !(0.0..=1.0).contains(&threshold) {
        return Err(PyValueError::new_err(format!(
            "contested_threshold={threshold} names no disagreement: a disagreement runs 0 to 1"
        )));
    }
    if contested_min_gap.is_some() && unit != Grain::Byte {
        return Err(PyValueError::new_err(
            "contested_min_gap= spaces the byte grain's contested points; the token and super grains keep every local maximum",
        ));
    }
    let cfg = trex::observation::ObservationConfig {
        contested_threshold: threshold,
        contested_min_gap: contested_min_gap.unwrap_or(defaults.contested_min_gap),
        ..defaults
    };
    let input = AxisInput::read(py, text, path)?;
    let layered = layer_of(unit, layer, sentence_marks, line_ends, clause_marks, partition, &input)?;
    let bytes = &input.bytes[..];
    // The units' spans at the token and super grains; at the byte grain a
    // unit is the byte at its own index.
    let (f, spans) = py.detach(|| match unit {
        // The byte grain is the reading the library makes of an input, kept
        // by a `trex.Input`.
        Grain::Byte => {
            let f = match input.kept() {
                Some(whole) => trex::observation::analyze_in(&whole, &cfg),
                None => trex::observation::analyze_in(bytes, &cfg),
            };
            (f, None)
        }
        Grain::Token => {
            let sig = lexed(bytes, &shapes, true);
            let spans: Vec<(usize, usize)> = sig.iter().map(|t| (t.start(), t.end())).collect();
            (std::sync::Arc::new(trex::observation::analyze_tokens(&sig, &cfg)), Some(spans))
        }
        Grain::Super => {
            let units = layered.units(&lexed(bytes, &shapes, false), bytes);
            let spans: Vec<(usize, usize)> = units.iter().map(|u| (u.start, u.end)).collect();
            (std::sync::Arc::new(trex::observation::analyze_supertokens(&units, &cfg)), Some(spans))
        }
    });
    let frames_of = |at: &[usize]| -> PyResult<Vec<Py<ObservationFrame>>> {
        let starts: Vec<usize> = match &spans {
            Some(s) => at.iter().map(|&i| s[i].0).collect(),
            None => at.to_vec(),
        };
        input
            .offsets(&starts)
            .into_iter()
            .zip(at)
            .map(|(offset, &i)| {
                let r = &f.frames[i];
                let text = match &spans {
                    Some(s) => input.piece(py, s[i]),
                    None => input.byte_text(py, i),
                };
                Py::new(
                    py,
                    ObservationFrame {
                        offset,
                        text,
                        causal: r.causal,
                        anticausal: r.anticausal,
                        centered: r.centered,
                        disagreement: r.disagreement,
                    },
                )
            })
            .collect()
    };
    let contested = frames_of(&f.contested)?;
    let peak = contested
        .iter()
        .max_by(|a, b| a.get().disagreement.total_cmp(&b.get().disagreement))
        .map(|p| p.clone_ref(py));
    Ok(ObservationReport {
        length: input.length(),
        grain: grain.to_string(),
        layer: layer_name(unit, &layered),
        units: spans.as_ref().map_or(bytes.len(), Vec::len),
        peak,
        frames: frames_of(&all(detail, f.frames.len()))?,
        contested,
        path: input.path,
    })
}

axis_class! {
    /// One token's place in the enclosure tree.
    RelationFrame repr(offset, text, depth) {
        /// Where the token starts, in the input's units.
        offset: usize,
        /// The token's text, in the input's type.
        text: Py<PyAny>,
        /// How many brackets enclose it.
        depth: i32,
        /// The heads of the bracket groups enclosing it, outermost first, in
        /// the input's type.
        enclosure: Vec<Py<PyAny>>,
    }
}

axis_class! {
    /// One directed relation between two tokens.
    RelationEdge repr(kind, from_, to) {
        /// The relation the edge carries: `"encloses"`, from the word heading
        /// a bracket group to a token inside it; `"operator"`, from one
        /// operand of a binding punctuation to the other, in order; or
        /// `"adjacent"`, from a significant token to the next.
        kind: String,
        /// The text of the token it runs from, in the input's type.
        from_: Py<PyAny>,
        /// The text of the token it runs to, in the input's type.
        to: Py<PyAny>,
        /// Where the token it runs from starts, in the input's units.
        from_offset: usize,
        /// Where the token it runs to starts, in the input's units.
        to_offset: usize,
    }
}

axis_class! {
    /// One reuse: a later occurrence of repeated content joined to the
    /// earlier.
    RelationChord repr(from_, to, residual) {
        /// The earlier occurrence's text, in the input's type.
        from_: Py<PyAny>,
        /// The later occurrence's text, in the input's type.
        to: Py<PyAny>,
        /// The later occurrence's depth less the earlier's: positive where
        /// the reuse is deeper.
        residual: i32,
        /// Where the earlier occurrence starts, in the input's units.
        from_offset: usize,
        /// Where the later occurrence starts, in the input's units.
        to_offset: usize,
    }
}

axis_class! {
    /// The relation axis over one input: the graph its brackets, operators,
    /// adjacency and reuse make, read as a tree with loops.
    RelationReport repr(path, tokens, max_depth, holonomy, cycle_rank) {
        /// The file read; `None` for a text.
        path: Option<String>,
        /// The input's length in its units.
        length: usize,
        /// How many tokens the lexer read, whitespace included.
        tokens: usize,
        /// The deepest nesting of brackets.
        max_depth: i32,
        /// How many tokens are inside at least one bracket group.
        nesting_load: usize,
        /// The edges from a bracket group's head to the tokens inside it.
        encloses: usize,
        /// The edges between the operands of a binding punctuation.
        operators: usize,
        /// The edges from each significant token to the next.
        adjacencies: usize,
        /// The reuses: later occurrences of repeated content joined to the
        /// earlier.
        reuse_chords: usize,
        /// The reuses whose two occurrences are at different depths.
        scope_crossing_chords: usize,
        /// The reuses' depth differences summed without sign: 0 for a tree,
        /// and positive once a reuse crosses a scope.
        holonomy: u32,
        /// The same sum with its sign: positive where reuse flows inward,
        /// negative outward, 0 where the two cancel.
        net_holonomy: i32,
        /// The brackets in the input, opens and closes, as the boundary reading
        /// counts them.
        boundary_events: usize,
        /// The balanced bracket groups.
        bulk_nodes: usize,
        /// What the brackets alone do not determine: the reuses.
        holographic_defect: usize,
        /// Whether every bracket is balanced, so that the brackets alone
        /// determine the nesting.
        boundary_closed: bool,
        /// The enclosure edges rebuilt from the brackets alone.
        rebuilt_edges: usize,
        /// The most negative edge curvature: the sharpest bottleneck, 0 for
        /// a graph with no edges.
        min_ricci: i32,
        /// The mean edge curvature.
        mean_ricci: f32,
        /// The edges of negative curvature: the bottlenecks.
        bridges: usize,
        /// The tokens that take part in at least one relation.
        nodes: usize,
        /// The relation graph's undirected edges.
        graph_edges: usize,
        /// Its connected components.
        components: usize,
        /// Its independent loops: edges less nodes plus components.
        cycle_rank: usize,
        /// Its Euler characteristic: nodes less edges.
        euler: i64,
        /// The longest run of tokens a single reuse joins in one step; 0
        /// where nothing is reused.
        max_shortcut: usize,
        /// The most relation edges crossing any boundary between two tokens.
        peak_entanglement: usize,
        /// The fewest relation edges crossing a boundary between two tokens;
        /// `None` where the input has no boundary inside it.
        minimal_cut: Option<usize>,
        /// That boundary's offset, in the input's units: the start of the
        /// token after it; `None` with `minimal_cut`.
        minimal_cut_offset: Option<usize>,
        /// The input's alpha-equivalence form, with `canonical=True`: the
        /// first word inside each `[` is a binder written `#`, a later use
        /// of it `^k` for the binder k scopes out, a name bound nowhere is
        /// kept, and the tokens are joined by spaces; `None` otherwise.
        canonical: Option<String>,
        /// Every relation edge, with `detail=True`.
        edges: Vec<Py<RelationEdge>>,
        /// Every reuse, with `detail=True`.
        chords: Vec<Py<RelationChord>>,
        /// The frame of every token inside a bracket group, with
        /// `detail=True`.
        frames: Vec<Py<RelationFrame>>,
        /// The numbers that name a length, an offset or a count elsewhere in
        /// the input, with `references=True`; `None` otherwise.
        references: Option<Py<ReferenceReport>>,
        /// The grain read: `"token"`, `"byte"` or `"super"` for the
        /// supertokens.
        grain: String,
        /// The layer the supertokens are, with `grain="super"`: `"role"`,
        /// `"line"`, `"sentence"`, `"clause"`, `"paragraph"`, `"document"`,
        /// `"partition"` or `"record"`.
        layer: Option<String>,
        /// Each supertoken's references over its tile, with `grain="super"`.
        supertokens: Vec<Py<ReferenceSupertoken>>,
    }
}

axis_class! {
    /// One supertoken's references, read over its tile: the supertoken and
    /// the bytes back to the one before it.
    ReferenceSupertoken repr(offset, text, numbers) {
        /// Where the supertoken starts, in the input's units.
        offset: usize,
        /// The supertoken's text, in the input's type.
        text: Py<PyAny>,
        /// The tile's runs of digits read as whole numbers: the length
        /// claims made.
        numbers: u64,
        /// The length claims matched.
        lengths: u64,
        /// The offset claims matched.
        offsets: u64,
        /// The count claims matched.
        counts: u64,
        /// The length claims whose end is where the next record's digits
        /// start.
        links: u64,
    }
}

axis_class! {
    /// The numbers of an input that name a length, an offset or a count
    /// elsewhere in it, each kind beside what chance alone matches, and the
    /// chains of records their lengths make.
    ReferenceReport repr(numbers, lengths, links, longest) {
        /// Runs of digits read as whole numbers: the length claims made.
        numbers: u64,
        /// Length claims matched: a token starts or ends at the byte the
        /// length names, or the input ends there.
        lengths: u64,
        /// The length claims chance alone would match.
        lengths_by_chance: f64,
        /// Offset claims made: values that name a byte inside the input.
        offsets_made: u64,
        /// Offset claims matched: a token starts at the byte the value names.
        offsets: u64,
        /// The offset claims chance alone would match.
        offsets_by_chance: f64,
        /// Length claims whose end is where the next record's digits start.
        links: u64,
        /// Count claims matched: the chain after the number has as many
        /// records as its value.
        counts: u64,
        /// The records of the longest chain a number starts.
        longest: u64,
        /// Each chain of two records or more, in order: the offset its first
        /// record starts at, in the input's units, and its records.
        chains: Vec<(usize, u64)>,
    }
}

/// The Python reading of an input's references, its offsets in the input's
/// units.
fn reference_report(input: &AxisInput, refs: &trex::selfref::SelfRefField) -> ReferenceReport {
    let p = refs.profile();
    let chains = refs.chains();
    let starts: Vec<usize> = chains.iter().map(|&(start, _)| start).collect();
    let offsets = input.offsets(&starts);
    ReferenceReport {
        numbers: p.numbers,
        lengths: p.lengths,
        lengths_by_chance: p.numbers as f64 * refs.boundary_share(),
        offsets_made: p.offsets_made,
        offsets: p.offsets,
        offsets_by_chance: p.offsets_made as f64 * refs.start_share(),
        links: p.links,
        counts: p.counts,
        longest: p.longest,
        chains: offsets.into_iter().zip(chains.iter().map(|&(_, records)| records)).collect(),
    }
}

/// The relation axis: the graph an input's brackets, binding punctuation,
/// adjacency and repeated content make, and what that graph's tree and its
/// loops measure. A reuse joins a later occurrence of repeated content to
/// the earlier, and its depth difference is its holonomy: a tree has none,
/// and a name bound outside and used deeper has some. The curvature,
/// topology, geodesic and entanglement readings are of the same graph.
/// `canonical=True` adds the input's alpha-equivalence form, which reads
/// alike for two texts that differ only in the names their brackets bind.
/// `references=True` adds the numbers that name a length, an offset or a
/// count elsewhere in the input, and with `grain="super"` each supertoken's
/// references over its tile, the supertoken and the bytes back to the one
/// before it. `layer=` names the supertokens read, by default `"line"` for a log,
/// `"sentence"` for prose and `"role"` otherwise, as detection reads the
/// input; or `"role"`, `"line"`,`"sentence"`, `"clause"`, `"paragraph"`, `"document"` or `"record"`, read
/// by the rules `sentence_marks=`, `line_ends=` and `clause_marks=` name;
/// `partition=` gives the caller's own.
#[pyfunction]
#[pyo3(signature = (text = None, *, path = None, lib = None, grain = "token", canonical = false, detail = false, references = false, layer = None, sentence_marks = None, line_ends = None, clause_marks = None, partition = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn relation(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
    lib: Option<&Bound<'_, PyAny>>,
    grain: &str,
    canonical: bool,
    detail: bool,
    references: bool,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
) -> PyResult<RelationReport> {
    use trex::ast::Grain;
    use trex::relation::RelationKind as K;
    let Some(unit) = Grain::parse(grain) else {
        return Err(PyValueError::new_err(format!("grain takes 'byte', 'token' or 'super', not {grain:?}")));
    };
    if unit == Grain::Super && !references {
        return Err(PyValueError::new_err("grain='super' reads each supertoken's references; add references=True"));
    }
    let shapes = crate::shapes_of(lib)?;
    let input = AxisInput::read(py, text, path)?;
    let layered = layer_of(unit, layer, sentence_marks, line_ends, clause_marks, partition, &input)?;
    let bytes = &input.bytes[..];
    let (report, field, form, refs, supers) = py.detach(|| {
        // A kept input keeps its lex and what is read from it, unless declared
        // atoms decide the lex.
        let kept = input.kept().filter(|_| shapes.is_empty());
        let read = kept.as_ref().map(|whole| whole.read());
        let own = if read.is_some() { Vec::new() } else { lexed(bytes, &shapes, false) };
        let toks = || match &read {
            Some(read) => read.tokens(),
            None => own.as_slice(),
        };
        let report = match &read {
            Some(read) => *read.relation_report(),
            None => trex::relation::report(toks(), bytes),
        };
        // The edges, reuses and frames are read from the field.
        let field = detail.then(|| match &read {
            Some(read) => std::sync::Arc::clone(read.relation_field()),
            None => std::sync::Arc::new(trex::relation::analyze_across_cores(toks(), bytes)),
        });
        let refs = references.then(|| match &read {
            Some(read) => std::sync::Arc::clone(read.references_field()),
            None => std::sync::Arc::new(trex::selfref::analyze(toks(), bytes)),
        });
        // Each supertoken of the layer with its references over its tile, at
        // the supertoken grain.
        let supers = match (&refs, unit) {
            (Some(refs), Grain::Super) => {
                let units = layered.units(toks(), bytes);
                let ctx = trex::profile::AxisCtx { selfref: Some(&**refs), ..trex::profile::AxisCtx::new(bytes) };
                let tiles: Vec<trex::selfref::SelfRefProfile> = trex::profile::fold_tiles_across_cores(&units, toks(), bytes.len(), &ctx);
                Some((units, tiles))
            }
            _ => None,
        };
        let form = canonical.then(|| trex::gauge::canonicalize(toks(), bytes));
        (report, field, form, refs, supers)
    });
    let mut supertokens = Vec::new();
    if let Some((units, tiles)) = &supers {
        let starts: Vec<usize> = units.iter().map(|u| u.start).collect();
        for ((u, offset), p) in units.iter().zip(input.offsets(&starts)).zip(tiles) {
            supertokens.push(Py::new(
                py,
                ReferenceSupertoken {
                    offset,
                    text: input.piece(py, (u.start, u.end)),
                    numbers: p.numbers,
                    lengths: p.lengths,
                    offsets: p.offsets,
                    counts: p.counts,
                    links: p.links,
                },
            )?);
        }
    }
    let references = match refs {
        Some(refs) => Some(Py::new(py, reference_report(&input, &refs))?),
        None => None,
    };
    let (minimal_cut, minimal_cut_offset) = match report.minimal_cut {
        Some(cut) => (Some(cut.crossings), Some(input.offsets(&[cut.start])[0])),
        None => (None, None),
    };

    let (mut edges, mut chords, mut frames) = (Vec::new(), Vec::new(), Vec::new());
    if let Some(f) = &field {
        let starts: Vec<usize> = f.spans.iter().map(|&(s, _)| s).collect();
        let offsets = input.offsets(&starts);
        let word = |i: usize| input.piece(py, f.spans[i]);
        for e in &f.edges {
            let kind = match e.kind {
                K::Encloses => "encloses",
                K::Operator => "operator",
                K::Adjacent => "adjacent",
            };
            edges.push(Py::new(
                py,
                RelationEdge {
                    kind: kind.to_string(),
                    from_: word(e.from),
                    to: word(e.to),
                    from_offset: offsets[e.from],
                    to_offset: offsets[e.to],
                },
            )?);
        }
        for c in &f.chords {
            chords.push(Py::new(
                py,
                RelationChord {
                    from_: word(c.from),
                    to: word(c.to),
                    residual: c.residual,
                    from_offset: offsets[c.from],
                    to_offset: offsets[c.to],
                },
            )?);
        }
        let nested: Vec<usize> = (0..f.frames.len()).filter(|&i| f.frames[i].depth > 0).collect();
        frames = input.frames_at(py, &f.spans, &nested, |i, offset, text| {
            Py::new(
                py,
                RelationFrame {
                    offset,
                    text,
                    depth: i32::from(f.frames[i].depth),
                    enclosure: f.frames[i].enclosure.iter().map(|&head| word(head)).collect(),
                },
            )
        })?;
    }

    Ok(RelationReport {
        length: input.length(),
        tokens: report.tokens,
        max_depth: i32::from(report.max_depth),
        nesting_load: report.nesting_load,
        encloses: report.encloses,
        operators: report.operators,
        adjacencies: report.adjacencies,
        reuse_chords: report.reuse_chords,
        scope_crossing_chords: report.scope_crossing_chords,
        holonomy: report.holonomy,
        net_holonomy: report.net_holonomy,
        boundary_events: report.boundary_events,
        bulk_nodes: report.bulk_nodes,
        holographic_defect: report.reuse_chords,
        boundary_closed: report.boundary_closed,
        rebuilt_edges: report.rebuilt_edges,
        min_ricci: report.min_ricci,
        mean_ricci: report.mean_ricci,
        bridges: report.bridges,
        nodes: report.topology.nodes,
        graph_edges: report.topology.edges,
        components: report.topology.components,
        cycle_rank: report.topology.cycle_rank,
        euler: report.topology.euler(),
        max_shortcut: report.max_shortcut,
        peak_entanglement: report.peak_entanglement,
        minimal_cut,
        minimal_cut_offset,
        canonical: form,
        edges,
        chords,
        frames,
        references,
        grain: unit.name().to_string(),
        layer: layer_name(unit, &layered),
        supertokens,
        path: input.path,
    })
}

/// The name a texture goes by.
fn texture_name(t: trex::spectral::Texture) -> &'static str {
    match t {
        trex::spectral::Texture::Prose => "prose",
        trex::spectral::Texture::Code => "code",
        trex::spectral::Texture::Math => "math",
        trex::spectral::Texture::Data => "data",
        trex::spectral::Texture::Mixed => "mixed",
    }
}

axis_class! {
    /// One frame of the spectral reading: the byte statistics of a window.
    SpectralFrame repr(offset, texture, entropy) {
        /// The last byte the frame reads, in the input's units.
        offset: usize,
        /// The window's texture: `"prose"`, `"code"`, `"math"`, `"data"` or
        /// `"mixed"`.
        texture: String,
        /// The window's byte entropy, from 0 to 1.
        entropy: f32,
        /// The period at which its bytes repeat, in bytes; 0 where none.
        period: i32,
        /// How new its runs of bytes are, from 0 to 1, 1 for a first
        /// sighting.
        novelty: f32,
        /// The shares of digits, letters, whitespace, punctuation, and control
        /// bytes or bytes not part of a well-formed UTF-8 character, among its
        /// recent bytes, in that order.
        mix: Vec<f32>,
    }
}

axis_class! {
    /// A byte period the spectral reading found, and how strongly it holds.
    SpectralPeriod repr(period, strength) {
        /// The period, in bytes.
        period: i32,
        /// Its strongest showing, from 0 to 1.
        strength: f32,
    }
}

axis_class! {
    /// A stretch of an input between two change points, with its texture.
    TextureRegion repr(offset, length, texture) {
        /// Where the stretch starts, in the input's units.
        offset: usize,
        /// How many of the input's units it spans.
        length: usize,
        /// Its texture: `"prose"`, letters dominating and punctuation low;
        /// `"code"`, punctuation and symbols high beside identifiers;
        /// `"math"`, single symbols and digits mixed; `"data"`, high entropy,
        /// allowing for the multi-byte characters it contains, or many bytes not
        /// part of a well-formed UTF-8 character; or `"mixed"`, no class
        /// dominating.
        texture: String,
        /// Its byte entropy, from 0 to 1.
        entropy: f32,
        /// The period at which its bytes repeat, in bytes; 0 where none.
        period: i32,
        /// How new its runs of bytes are, from 0 to 1.
        novelty: f32,
    }
}

axis_class! {
    /// A region of an input classified by its texture and its token shapes.
    ClassifiedRegion repr(offset, length, kind) {
        /// Where the region starts, in the input's units.
        offset: usize,
        /// How many of the input's units it spans.
        length: usize,
        /// What the region is: `"table"`, token shapes repeating at a strong
        /// period whatever its bytes look like; `"blob"`, a high-entropy run
        /// of packed, encoded or encrypted bytes; `"prose"`; `"numeric"`;
        /// `"code"` whose shapes do not repeat strongly; or `"mixed"`.
        kind: String,
        /// A table's period in tokens; 0 for every other kind.
        period: i32,
    }
}

axis_class! {
    /// The spectral axis over one input: its byte statistics along its
    /// length, where they change, and the texture of each stretch between.
    SpectralReport repr(path, length, hop) {
        /// The file read; `None` for a text.
        path: Option<String>,
        /// The input's length in its units.
        length: usize,
        /// How many bytes each frame advances.
        hop: usize,
        /// Where the byte statistics change, in the input's units.
        change_points: Vec<usize>,
        /// The least byte entropy of any frame, from 0 to 1; `None` for an
        /// input with no frames.
        entropy_minimum: Option<f32>,
        /// The mean byte entropy over the frames; `None` for an input with
        /// no frames.
        entropy_mean: Option<f32>,
        /// The greatest byte entropy of any frame; `None` for an input with
        /// no frames.
        entropy_maximum: Option<f32>,
        /// The distinct byte periods the frames found, strongest first.
        periods: Vec<Py<SpectralPeriod>>,
        /// The input cut at its change points, each stretch with its
        /// texture.
        timeline: Vec<Py<TextureRegion>>,
        /// The input's regions classified by texture and token shape, with
        /// `classify=True`.
        regions: Vec<Py<ClassifiedRegion>>,
        /// Every frame, with `detail=True`.
        frames: Vec<Py<SpectralFrame>>,
        /// The grain read: `"byte"`, `"token"` or `"super"` for the
        /// supertokens.
        grain: String,
        /// The layer the supertokens are, with `grain="super"`: `"role"`,
        /// `"line"`, `"sentence"`, `"clause"`, `"paragraph"`, `"document"`,
        /// `"partition"` or `"record"`.
        layer: Option<String>,
        /// Each supertoken's reading over its tile, with `grain="super"`.
        supertokens: Vec<Py<SpectralSupertoken>>,
    }
}

axis_class! {
    /// One supertoken's texture, read over its tile: the supertoken and the
    /// bytes back to the one before it.
    SpectralSupertoken repr(offset, text, mean_entropy) {
        /// Where the supertoken starts, in the input's units.
        offset: usize,
        /// The supertoken's text, in the input's type.
        text: Py<PyAny>,
        /// The tile's tokens, whitespace left out.
        tokens: u32,
        /// The tile's tokens' mean byte entropy, from 0 to 1.
        mean_entropy: f32,
        /// The byte period of the tile's token with the strongest one, 0 where
        /// none has one.
        period: i32,
        /// That token's period strength.
        period_strength: f32,
    }
}

/// The spectral axis: the entropy, byte period, novelty and class mix of an
/// input's bytes along its length, where they change, and the texture of
/// each stretch between, prose, code, mathematics, data or mixed.
/// `classify=True` adds the regions read by texture and by token shape
/// together, so a table whose columns do not line up still reads as a
/// table. A change point is where the byte statistics move past their
/// running mean by more than `cp_threshold` mean deviations, 4 by default,
/// or `cp_floor` of the mean, 0.05 by default, at least `cp_min_gap` bytes
/// after the last, 4 by default. The whole input reads the same at every
/// grain; `grain="super"` adds each supertoken's reading over its tile, the
/// supertoken and the bytes back to the one before it. `layer=` names the
/// supertokens read, by default `"line"` for a log,
/// `"sentence"` for prose and `"role"` otherwise, as detection reads the
/// input; or `"role"`,`"line"`, `"sentence"`,
/// `"clause"`, `"paragraph"`, `"document"` or `"record"`, read by the rules
/// `sentence_marks=`, `line_ends=` and `clause_marks=` name; `partition=`
/// gives the caller's own. The axis reads bytes, so it takes no library.
#[pyfunction]
#[pyo3(signature = (text = None, *, path = None, grain = "byte", classify = false, detail = false, cp_threshold = None, cp_floor = None, cp_min_gap = None, layer = None, sentence_marks = None, line_ends = None, clause_marks = None, partition = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn spectral(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
    grain: &str,
    classify: bool,
    detail: bool,
    cp_threshold: Option<f32>,
    cp_floor: Option<f32>,
    cp_min_gap: Option<usize>,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
) -> PyResult<SpectralReport> {
    use trex::ast::Grain;
    let Some(unit) = Grain::parse(grain) else {
        return Err(PyValueError::new_err(format!("grain takes 'byte', 'token' or 'super', not {grain:?}")));
    };
    let defaults = trex::spectral::SpectralConfig::default();
    let cfg = trex::spectral::SpectralConfig {
        cp_threshold: cut("cp_threshold", cp_threshold, defaults.cp_threshold)?,
        cp_floor: cut("cp_floor", cp_floor, defaults.cp_floor)?,
        cp_min_gap: cp_min_gap.unwrap_or(defaults.cp_min_gap),
        ..defaults
    };
    let input = AxisInput::read(py, text, path)?;
    let layered = layer_of(unit, layer, sentence_marks, line_ends, clause_marks, partition, &input)?;
    let bytes = &input.bytes[..];
    let (f, stretches, classified) = py.detach(|| {
        let f = match input.kept() {
            Some(whole) => trex::spectral::analyze_in(&whole, &cfg),
            None => trex::spectral::analyze_in(bytes, &cfg),
        };
        let stretches = trex::spectral::regions(&f);
        let classified = if classify { trex::shape::classified_regions_with(bytes, &cfg) } else { Vec::new() };
        (f, stretches, classified)
    });
    let mut supertokens = Vec::new();
    if unit == Grain::Super {
        // Each supertoken of the layer with its texture over its tile: the
        // kept ones of a `trex.Input` for the role cut or a text layer, else
        // folded here over the field above.
        let (units, readings) = py.detach(|| match (input.kept(), trex::lattice::Rung::of_layer(&layered)) {
            (Some(whole), Some(rung)) => {
                let read = whole.read();
                let units = std::sync::Arc::clone(match rung {
                    trex::lattice::Rung::Text(layer) => read.text_units(layer),
                    _ => read.supertokens(),
                });
                let tiles = read.spectral_profiles(rung);
                let readings: Vec<_> = (0..units.len()).map(|k| tiles.run(k, k + 1)).collect();
                (units, readings)
            }
            _ => {
                let full = lexed(bytes, &trex::ShapeSet::new(), false);
                let units = std::sync::Arc::new(layered.units(&full, bytes));
                let ctx = trex::profile::AxisCtx { spectral: Some(&*f), ..trex::profile::AxisCtx::new(bytes) };
                let readings: Vec<trex::profile::SpectralProfile> = trex::profile::fold_tiles_across_cores(&units, &full, bytes.len(), &ctx);
                (units, readings)
            }
        });
        let starts: Vec<usize> = units.iter().map(|u| u.start).collect();
        for ((u, offset), p) in units.iter().zip(input.offsets(&starts)).zip(readings) {
            supertokens.push(Py::new(
                py,
                SpectralSupertoken {
                    offset,
                    text: input.piece(py, (u.start, u.end)),
                    tokens: p.count,
                    mean_entropy: p.mean_entropy(),
                    period: i32::from(p.period),
                    period_strength: p.period_strength,
                },
            )?);
        }
    }

    let (mut entropy_minimum, mut entropy_mean, mut entropy_maximum) = (None, None, None);
    if !f.frames.is_empty() {
        let (mut lo, mut hi, mut sum) = (f32::INFINITY, f32::NEG_INFINITY, 0.0f32);
        for r in &f.frames {
            lo = lo.min(r.entropy);
            hi = hi.max(r.entropy);
            sum += r.entropy;
        }
        entropy_minimum = Some(lo);
        entropy_mean = Some(sum / f.frames.len() as f32);
        entropy_maximum = Some(hi);
    }

    let mut found: Vec<(i32, f32)> = Vec::new();
    for r in f.frames.iter().filter(|r| r.period != 0) {
        let period = i32::from(r.period);
        match found.iter_mut().find(|p| p.0 == period) {
            Some(p) => p.1 = p.1.max(r.period_strength),
            None => found.push((period, r.period_strength)),
        }
    }
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    let periods = found
        .into_iter()
        .map(|(period, strength)| Py::new(py, SpectralPeriod { period, strength }))
        .collect::<PyResult<Vec<_>>>()?;

    let ends: Vec<usize> = stretches.iter().flat_map(|&(s, e, _)| [s, e]).collect();
    let at = input.offsets(&ends);
    let timeline = stretches
        .iter()
        .enumerate()
        .map(|(k, &(s, e, texture))| {
            let sig = f.signature(s, e);
            Py::new(
                py,
                TextureRegion {
                    offset: at[2 * k],
                    length: at[2 * k + 1] - at[2 * k],
                    texture: texture_name(texture).to_string(),
                    entropy: sig.entropy,
                    period: i32::from(sig.period),
                    novelty: sig.novelty,
                },
            )
        })
        .collect::<PyResult<Vec<_>>>()?;

    let ends: Vec<usize> = classified.iter().flat_map(|&(s, e, _)| [s, e]).collect();
    let at = input.offsets(&ends);
    let regions = classified
        .iter()
        .enumerate()
        .map(|(k, &(_, _, kind))| {
            use trex::shape::RegionKind as R;
            let (kind, period) = match kind {
                R::Table(p) => ("table", i32::from(p)),
                R::Blob => ("blob", 0),
                R::Prose => ("prose", 0),
                R::Numeric => ("numeric", 0),
                R::Code => ("code", 0),
                R::Mixed => ("mixed", 0),
            };
            Py::new(
                py,
                ClassifiedRegion { offset: at[2 * k], length: at[2 * k + 1] - at[2 * k], kind: kind.to_string(), period },
            )
        })
        .collect::<PyResult<Vec<_>>>()?;

    let mut frames = Vec::new();
    if detail && !bytes.is_empty() {
        let last: Vec<usize> = (0..f.frames.len()).map(|j| ((j + 1) * f.hop).min(f.len).saturating_sub(1)).collect();
        for (r, offset) in f.frames.iter().zip(input.offsets(&last)) {
            frames.push(Py::new(
                py,
                SpectralFrame {
                    offset,
                    texture: texture_name(trex::spectral::texture_of(r)).to_string(),
                    entropy: r.entropy,
                    period: i32::from(r.period),
                    novelty: r.novelty,
                    mix: r.texture_mix().to_vec(),
                },
            )?);
        }
    }

    Ok(SpectralReport {
        length: input.length(),
        hop: f.hop,
        change_points: input.offsets(&f.boundaries),
        entropy_minimum,
        entropy_mean,
        entropy_maximum,
        periods,
        timeline,
        regions,
        frames,
        grain: unit.name().to_string(),
        layer: layer_name(unit, &layered),
        supertokens,
        path: input.path,
    })
}

axis_class! {
    /// A run of an input: where it starts, how long it is, and its text.
    Segment repr(offset, length, text) {
        /// Where the run starts, in the input's units.
        offset: usize,
        /// How many of the input's units it spans.
        length: usize,
        /// The run's text, in the input's type.
        text: Py<PyAny>,
    }
}

/// The runs of `input` at byte spans given in order, each end inside a
/// character moved to the character's start.
fn segments_of(py: Python<'_>, input: &AxisInput, spans: &[(usize, usize)]) -> PyResult<Vec<Py<Segment>>> {
    let ends: Vec<usize> = spans.iter().flat_map(|&(s, e)| [s, e]).collect();
    let at = input.offsets(&ends);
    spans
        .iter()
        .enumerate()
        .map(|(k, &(s, e))| {
            let text = input.piece(py, (input.snapped(s), input.snapped(e)));
            Py::new(py, Segment { offset: at[2 * k], length: at[2 * k + 1] - at[2 * k], text })
        })
        .collect()
}

/// The runs of `input` between cuts, in order: from the start to the first
/// cut, between each pair, and from the last to the end.
fn segments_between(py: Python<'_>, input: &AxisInput, cuts: &[usize]) -> PyResult<Vec<Py<Segment>>> {
    let mut spans: Vec<(usize, usize)> = Vec::with_capacity(cuts.len() + 1);
    let mut from = 0usize;
    for &c in cuts {
        spans.push((from, c));
        from = c;
    }
    spans.push((from, input.bytes.len()));
    segments_of(py, input, &spans)
}

axis_class! {
    /// One byte's seam reading: how uncertain the text is on either side of
    /// it.
    SeamFrame repr(offset, text, boundary) {
        /// The byte's offset, in the input's units.
        offset: usize,
        /// The character the byte begins, `""` for a byte inside a
        /// character written in several; of bytes, the byte itself.
        text: Py<PyAny>,
        /// The forward branching entropy at the byte: how uncertain what
        /// follows is, given what precedes.
        forward: f32,
        /// The backward branching entropy at the byte: how uncertain what
        /// precedes is, given what follows.
        backward: f32,
        /// The seam strength of a cut before the byte, from both readings
        /// together.
        boundary: f32,
    }
}

axis_class! {
    /// One rung's lean: how many of its units lean ahead, where what follows
    /// is the harder to predict, behind, where what precedes is, or neither
    /// way, how often the lean turns from one unit to the next, and its
    /// persistence.
    Lean repr(units, persistence) {
        /// The units read: bytes, or significant tokens.
        units: u64,
        /// Units whose forward branching entropy is above the backward one.
        ahead: u64,
        /// Units whose backward branching entropy is above the forward one.
        behind: u64,
        /// Units whose two entropies are equal.
        even: u64,
        /// Adjacent units whose leans differ.
        turns: u64,
        /// The turns over what leans drawn on their own with the same shares
        /// would give: under 1 the lean holds for runs, over 1 it alternates.
        /// `None` with fewer than two units, or where they lean one way only.
        persistence: Option<f64>,
    }
}

axis_class! {
    /// The lean over an input's bytes and over its significant tokens.
    SeamLean repr(bytes, tokens) {
        /// The lean over the bytes, each read at itself.
        bytes: Py<Lean>,
        /// The lean over the significant tokens, each read at its first byte.
        tokens: Py<Lean>,
    }
}

/// `lean` as the object Python reads.
fn lean_of(lean: trex::profile::LeanProfile) -> Lean {
    Lean {
        units: lean.units(),
        ahead: lean.ahead,
        behind: lean.behind,
        even: lean.even,
        turns: lean.turns,
        persistence: lean.persistence(),
    }
}

axis_class! {
    /// The seam axis over one input: the units it divides into where the
    /// text before stops predicting the text after.
    SeamReport repr(path, length, order) {
        /// The file read; `None` for a text.
        path: Option<String>,
        /// The input's length in its units.
        length: usize,
        /// The longest context over which the entropy was read, in bytes.
        order: usize,
        /// The units, in order.
        segments: Vec<Py<Segment>>,
        /// The lean over the bytes and over the significant tokens, with
        /// `lean=True`; `None` without it.
        lean: Option<Py<SeamLean>>,
        /// Every byte's frame, with `detail=True`.
        frames: Vec<Py<SeamFrame>>,
        /// The grain read: `"byte"`, `"token"` or `"super"` for the
        /// supertokens.
        grain: String,
        /// The layer the supertokens are, with `grain="super"`: `"role"`,
        /// `"line"`, `"sentence"`, `"clause"`, `"paragraph"`, `"document"`,
        /// `"partition"` or `"record"`.
        layer: Option<String>,
        /// Each supertoken's reading over its tile, with `grain="super"`.
        supertokens: Vec<Py<SeamSupertoken>>,
    }
}

axis_class! {
    /// One supertoken's seams, read over its tile: the supertoken and the
    /// bytes back to the one before it.
    SeamSupertoken repr(offset, text, cuts) {
        /// Where the supertoken starts, in the input's units.
        offset: usize,
        /// The supertoken's text, in the input's type.
        text: Py<PyAny>,
        /// The tile's tokens, whitespace left out.
        tokens: u32,
        /// The tile's tokens' mean forward branching entropy.
        forward: f32,
        /// The tile's tokens' mean backward branching entropy.
        backward: f32,
        /// The tile's tokens that start a segment.
        cuts: u32,
        /// The strongest seam before one of the tile's tokens; `None` for no
        /// tokens.
        strongest: Option<f32>,
    }
}

/// The seam axis: where an input divides into units, found where the text
/// before a point stops predicting the text after it, read in both
/// directions, with no dictionary. `order` is the longest context read, in
/// bytes, 3 by default; `passes` how many confidence passes to run, one by
/// default. `english=True` reads with a model of English letter
/// sequences, so even a short string divides where English does not join
/// its letters, and a unit may be cut inside a token the lexer read. A cut
/// needs a seam strength at least `cut_threshold` standard deviations above
/// the input's mean, 0.6 by default. `lean=True` adds the lean over the bytes
/// and over the significant tokens: which side of each unit is the harder to
/// predict, and how often that side turns. The whole input reads the same at
/// every grain; `grain="super"` adds each supertoken's reading over its tile,
/// the supertoken and the bytes back to the one before it, from the seams this
/// call reads. `layer=` names the supertokens read, by default `"line"` for a log,
/// `"sentence"` for prose and `"role"` otherwise, as detection reads the
/// input; or `"role"`, `"line"`,`"sentence"`, `"clause"`, `"paragraph"`, `"document"` or
/// `"record"`, read by the rules `sentence_marks=`, `line_ends=` and
/// `clause_marks=` name; `partition=` gives the caller's own. The axis reads
/// bytes, so it takes no library.
#[pyfunction]
#[pyo3(signature = (text = None, *, path = None, grain = "byte", order = None, passes = None, english = false, detail = false, cut_threshold = None, lean = false, layer = None, sentence_marks = None, line_ends = None, clause_marks = None, partition = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn seam(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
    grain: &str,
    order: Option<usize>,
    passes: Option<usize>,
    english: bool,
    detail: bool,
    cut_threshold: Option<f32>,
    lean: bool,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
) -> PyResult<SeamReport> {
    use trex::ast::Grain;
    let Some(unit) = Grain::parse(grain) else {
        return Err(PyValueError::new_err(format!("grain takes 'byte', 'token' or 'super', not {grain:?}")));
    };
    let order = match order {
        Some(0) => return Err(PyValueError::new_err("order= is a context length in bytes, 1 or more")),
        Some(k) => k,
        None => 3,
    };
    let defaults = trex::seam::SeamConfig::default();
    // No passes given is 0, which `auto_passes` reads as one pass.
    let cfg = trex::seam::SeamConfig {
        order,
        passes: passes.unwrap_or_default(),
        cut_threshold: cut("cut_threshold", cut_threshold, defaults.cut_threshold)?,
        ..defaults
    };
    let input = AxisInput::read(py, text, path)?;
    let layered = layer_of(unit, layer, sentence_marks, line_ends, clause_marks, partition, &input)?;
    let bytes = &input.bytes[..];
    // Without the model of English the seams are the reading the library
    // makes of an input, kept by a `trex.Input`. With `lean=True` the lean is
    // read from the same field, over the bytes and over the significant tokens,
    // as `trex seam` reads it: the tokens are those the field was read over,
    // and the model of English, which reads a lex of its own, has one made for
    // the lean. The lex of a text or a file is handed on for its supertokens.
    let supers = unit == Grain::Super;
    let (f, leaned, lexed) = py.detach(|| {
        use trex::profile::{LEAN_ACROSS_FROM, LeanProfile};
        match (english, input.kept()) {
            (true, _) => {
                let f = trex::seam::analyze_with_model(bytes, &trex::seam::english_model(), &cfg);
                let tokens = (lean || supers).then(|| if bytes.len() < LEAN_ACROSS_FROM { trex::lexer::lex(bytes) } else { trex::lattice::whole_lex(bytes) });
                let leaned = match (&tokens, lean) {
                    (Some(tokens), true) => Some(LeanProfile::of_seam(bytes, tokens, &f)),
                    _ => None,
                };
                (std::sync::Arc::new(f), leaned, tokens.filter(|_| supers))
            }
            (false, Some(whole)) => {
                let read = whole.read();
                let f = trex::seam::analyze_read(&read, &cfg);
                let leaned = lean.then(|| LeanProfile::of_seam(bytes, read.tokens(), &f));
                (f, leaned, None)
            }
            (false, None) if lean => {
                let (f, tokens, leaned) = trex::seam::analyze_leaned(bytes, &cfg);
                (std::sync::Arc::new(f), Some(leaned), supers.then_some(tokens))
            }
            (false, None) => {
                let (f, tokens) = trex::seam::analyze_lexed(bytes, &cfg);
                (std::sync::Arc::new(f), None, supers.then_some(tokens))
            }
        }
    });
    let lean = match leaned {
        Some((byte_lean, token_lean)) => Some(Py::new(
            py,
            SeamLean { bytes: Py::new(py, lean_of(byte_lean))?, tokens: Py::new(py, lean_of(token_lean))? },
        )?),
        None => None,
    };
    let mut frames = Vec::new();
    if detail {
        let all: Vec<usize> = (0..bytes.len()).collect();
        for (b, offset) in input.offsets(&all).into_iter().enumerate() {
            let text = input.byte_text(py, b);
            frames.push(Py::new(
                py,
                SeamFrame { offset, text, forward: f.fwd_entropy[b], backward: f.bwd_entropy[b], boundary: f.boundary[b] },
            )?);
        }
    }
    let mut supertokens = Vec::new();
    if supers {
        // Each supertoken of the layer with its seams over its tile, folded
        // over the field above: the lex a `trex.Input` keeps, with its role
        // cut or a text layer's units, else the lex over which the lean was
        // read.
        let (units, readings) = py.detach(|| {
            let (full, units) = match input.kept() {
                Some(whole) => {
                    let read = whole.read();
                    let full = read.tokens().to_vec();
                    let units = match &layered {
                        trex::supertoken::UnitLayer::Role => std::sync::Arc::clone(read.supertokens()),
                        trex::supertoken::UnitLayer::Text(layer) => std::sync::Arc::clone(read.text_units(*layer)),
                        other => std::sync::Arc::new(other.units(&full, bytes)),
                    };
                    (full, units)
                }
                None => {
                    let full = lexed.unwrap_or_else(|| trex::lexer::lex(bytes));
                    let units = std::sync::Arc::new(layered.units(&full, bytes));
                    (full, units)
                }
            };
            let ctx = trex::profile::AxisCtx { seam: Some(&*f), ..trex::profile::AxisCtx::new(bytes) };
            let readings: Vec<trex::profile::SeamProfile> = trex::profile::fold_tiles_across_cores(&units, &full, bytes.len(), &ctx);
            (units, readings)
        });
        let starts: Vec<usize> = units.iter().map(|u| u.start).collect();
        for ((u, offset), p) in units.iter().zip(input.offsets(&starts)).zip(readings) {
            supertokens.push(Py::new(
                py,
                SeamSupertoken {
                    offset,
                    text: input.piece(py, (u.start, u.end)),
                    tokens: p.count,
                    forward: p.mean_fwd(),
                    backward: p.mean_bwd(),
                    cuts: p.cuts,
                    strongest: (p.count > 0).then_some(p.strength_max),
                },
            )?);
        }
    }
    Ok(SeamReport {
        length: input.length(),
        order,
        segments: segments_of(py, &input, &f.segments())?,
        lean,
        frames,
        grain: unit.name().to_string(),
        layer: layer_name(unit, &layered),
        supertokens,
        path: input.path,
    })
}

axis_class! {
    /// I(d) at one distance: the bits a unit tells of the unit that many
    /// places on.
    Information repr(distance, bits) {
        /// The distance, in units.
        distance: u64,
        /// I(d), in bits.
        bits: f64,
    }
}

axis_class! {
    /// What one kind of unit of an input remembers.
    Dependence repr(units, remembers, hurst) {
        /// The units read: bytes, or significant tokens.
        units: u64,
        /// I(d) at d = 1, 2, 4, ... up to a quarter of the units.
        information: Vec<Py<Information>>,
        /// I(1) of the units in a shuffled order: what chance leaves of I(d).
        chance: f64,
        /// The farthest distance at which I(d) is more than twice chance;
        /// `None` where it is at no distance.
        remembers: Option<u64>,
        /// The distance from which the decay of I(d) is fitted.
        decay_from: u64,
        /// The slope of log2 I(d) against log2 d from `decay_from` on: the
        /// power by which I(d) decays; `None` where fewer than two distances read
        /// above zero.
        power_slope: Option<f64>,
        /// The share of log2 I(d)'s spread that power's line explains.
        power_share: Option<f64>,
        /// The slope of log2 I(d) against d from `decay_from` on.
        exponential_slope: Option<f64>,
        /// The share of log2 I(d)'s spread that exponential's line explains.
        exponential_share: Option<f64>,
        /// The Hurst exponent of the units' values by detrended fluctuation;
        /// `None` where the units fill fewer than two window sizes four times.
        hurst: Option<f64>,
        /// The share of the log fluctuation's spread the exponent's line
        /// explains.
        hurst_share: Option<f64>,
        /// The smallest window fitted, in units.
        hurst_smallest: Option<u64>,
        /// The largest window fitted, in units.
        hurst_largest: Option<u64>,
    }
}

axis_class! {
    /// The memory axis over one input: how far its bytes and its tokens
    /// depend on the ones before them.
    MemoryReport repr(path, length) {
        /// The file read; `None` for a text.
        path: Option<String>,
        /// The input's length in its units.
        length: usize,
        /// What the bytes remember, a byte's value its value for the Hurst
        /// exponent.
        bytes: Py<Dependence>,
        /// What the significant tokens remember, a token's kind its unit and
        /// its magnitude its value.
        tokens: Py<Dependence>,
        /// The grain read: `"byte"`, `"token"` or `"super"` for the
        /// supertokens.
        grain: String,
        /// The layer the supertokens are, with `grain="super"`: `"role"`,
        /// `"line"`, `"sentence"`, `"clause"`, `"paragraph"`, `"document"`,
        /// `"partition"` or `"record"`.
        layer: Option<String>,
        /// Each supertoken's reading over its tile, with `grain="super"`.
        supertokens: Vec<Py<MemorySupertoken>>,
    }
}

axis_class! {
    /// One supertoken's memory, read over its tile: the supertoken and the
    /// bytes back to the one before it.
    MemorySupertoken repr(offset, text) {
        /// Where the supertoken starts, in the input's units.
        offset: usize,
        /// The supertoken's text, in the input's type.
        text: Py<PyAny>,
        /// What the tile's bytes remember.
        bytes: Py<Dependence>,
        /// What the significant tokens that start in the tile remember.
        tokens: Py<Dependence>,
    }
}

/// `reading`, whose decay is fitted from `decay_from`, as the class Python
/// reads.
fn dependence_of(py: Python<'_>, reading: &trex::dependence::Dependence, decay_from: u64) -> PyResult<Py<Dependence>> {
    let information = reading.information.iter().map(|&(distance, bits)| Py::new(py, Information { distance, bits })).collect::<PyResult<Vec<_>>>()?;
    Py::new(
        py,
        Dependence {
            units: reading.units,
            information,
            chance: reading.chance,
            remembers: reading.remembers,
            decay_from,
            power_slope: reading.decay.map(|decay| decay.power.slope),
            power_share: reading.decay.map(|decay| decay.power.share),
            exponential_slope: reading.decay.map(|decay| decay.exponential.slope),
            exponential_share: reading.decay.map(|decay| decay.exponential.share),
            hurst: reading.hurst.map(|hurst| hurst.exponent),
            hurst_share: reading.hurst.map(|hurst| hurst.share),
            hurst_smallest: reading.hurst.map(|hurst| hurst.smallest),
            hurst_largest: reading.hurst.map(|hurst| hurst.largest),
        },
    )
}

/// The memory axis: how far an input's bytes and its significant tokens
/// depend on the ones before them. I(d), the bits a unit tells of the unit d
/// places on, is read at d = 1, 2, 4, ... up to a quarter of the units, beside
/// chance, the farthest d it stays above twice chance, and its decay fitted as
/// a power of d and as an exponential; the Hurst exponent reads the units'
/// values, a byte's value and a token's magnitude, by detrended fluctuation.
/// The whole input reads the same at every grain; `grain="super"` adds each
/// supertoken's reading over its tile, the supertoken and the bytes back to
/// the one before it. The supertokens are the units of the layer named by
/// `layer=`, cut by the rules `sentence_marks=`, `line_ends=` and
/// `clause_marks=` name, or the spans `partition=` gives; with none of them
/// given, they are the default layer's: lines for a log, sentences for
/// prose and the role cut otherwise. A `trex.Input` keeps the
/// reading, the role cut's and the text layers' units, and their
/// fluctuations.
#[pyfunction]
#[pyo3(signature = (text = None, *, path = None, grain = "byte", lib = None, layer = None, sentence_marks = None, line_ends = None, clause_marks = None, partition = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn memory(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
    grain: &str,
    lib: Option<&Bound<'_, PyAny>>,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
) -> PyResult<MemoryReport> {
    use std::sync::Arc;
    use trex::ast::Grain;
    use trex::lattice::Rung;
    let Some(unit) = Grain::parse(grain) else {
        return Err(PyValueError::new_err(format!("grain takes 'byte', 'token' or 'super', not {grain:?}")));
    };
    let shapes = crate::shapes_of(lib)?;
    let input = AxisInput::read(py, text, path)?;
    let layered = layer_of(unit, layer, sentence_marks, line_ends, clause_marks, partition, &input)?;
    let bytes = &input.bytes[..];
    // Each unit of the layer over the lex `toks`, with its tile's reading.
    let tiles_over = |toks: &[trex::token::Token]| {
        let units = Arc::new(layered.units(toks, bytes));
        let spans: Vec<(usize, usize)> = trex::supertoken::tile_spans(&units, bytes.len()).collect();
        let readings = trex::dependence::read_spans(bytes, &trex::dependence::TokenUnits::read(toks, bytes), &spans);
        (units, readings)
    };
    // The reading, and at the supertoken grain each unit of the layer with
    // its tile's reading: a `trex.Input`'s where the lex is the default one,
    // the role cut's kept and a text layer's joined from the kept chunks;
    // else read from a lex of the bytes.
    let (reading, tiles) = py.detach(|| match input.kept().filter(|_| shapes.is_empty()) {
        Some(whole) => {
            let read = whole.read();
            let tiles = (unit == Grain::Super).then(|| match Rung::of_layer(&layered) {
                Some(Rung::Text(text_layer)) => {
                    let units = Arc::clone(read.text_units(text_layer));
                    let readings = trex::supertoken::tile_spans(&units, bytes.len()).map(|(start, end)| read.memory_of(start, end)).collect();
                    (units, readings)
                }
                Some(_) => (Arc::clone(read.supertokens()), read.supertoken_memory()),
                None => tiles_over(&lexed(bytes, &shapes, false)),
            });
            (Arc::clone(read.memory()), tiles)
        }
        None => {
            let toks = lexed(bytes, &shapes, false);
            let tiles = (unit == Grain::Super).then(|| tiles_over(&toks));
            (Arc::new(trex::dependence::read(bytes, &toks)), tiles)
        }
    });
    let mut supertokens = Vec::new();
    if let Some((units, readings)) = tiles {
        let starts: Vec<usize> = units.iter().map(|u| u.start).collect();
        for ((u, offset), tile) in units.iter().zip(input.offsets(&starts)).zip(&readings) {
            supertokens.push(Py::new(
                py,
                MemorySupertoken {
                    offset,
                    text: input.piece(py, (u.start, u.end)),
                    bytes: dependence_of(py, &tile.bytes, trex::dependence::BYTE_DECAY_FROM)?,
                    tokens: dependence_of(py, &tile.tokens, trex::dependence::TOKEN_DECAY_FROM)?,
                },
            )?);
        }
    }
    Ok(MemoryReport {
        length: input.length(),
        bytes: dependence_of(py, &reading.bytes, trex::dependence::BYTE_DECAY_FROM)?,
        tokens: dependence_of(py, &reading.tokens, trex::dependence::TOKEN_DECAY_FROM)?,
        grain: unit.name().to_string(),
        layer: layer_name(unit, &layered),
        supertokens,
        path: input.path,
    })
}

axis_class! {
    /// One copy of the greedy parse: a run that repeats an earlier one.
    Repeat repr(offset, length, source) {
        /// Where the copy starts, in the input's units.
        offset: usize,
        /// How many of the input's units it spans.
        length: usize,
        /// Where the earlier run it repeats starts, in the input's units.
        source: usize,
    }
}

axis_class! {
    /// One supertoken's redundancy, read over its tile: the supertoken and
    /// the bytes back to the one before it.
    RedundancySupertoken repr(offset, text, copied) {
        /// Where the supertoken starts, in the input's units.
        offset: usize,
        /// The supertoken's text, in the input's type.
        text: Py<PyAny>,
        /// The tile's bytes.
        bytes: u64,
        /// The tile's bytes the greedy parse copies from earlier bytes.
        copied: u64,
        /// The parse's copies that start in the tile.
        copies: u64,
        /// The parse's phrases that start in the tile.
        phrases: u64,
        /// What a byte of the tile costs on average, in bits, with
        /// `surprisal=True`; `None` for no bytes.
        surprisal_bits_a_byte: Option<f64>,
    }
}

axis_class! {
    /// The redundancy axis over one input: how much of it repeats bytes
    /// before it.
    RedundancyReport repr(path, length, copied) {
        /// The file read; `None` for a text.
        path: Option<String>,
        /// The input's length in its units.
        length: usize,
        /// The input's bytes.
        bytes: u64,
        /// The bytes the greedy parse copies from earlier bytes.
        copied: u64,
        /// The parse's phrases: its copies and its literal bytes.
        phrases: u64,
        /// The parse's copies.
        copies: u64,
        /// The bits the copies' distances take, each distance's length in
        /// binary digits.
        distance_bits: u64,
        /// The longest earlier copy of any byte, in bytes.
        longest: u32,
        /// Every copy of the parse, with `detail=True`.
        repeats: Vec<Py<Repeat>>,
        /// What the bytes cost in bits, with `surprisal=True`: each byte
        /// predicted from the two bytes before it, by the whole input's counts
        /// less that byte.
        surprisal_bits: Option<f64>,
        /// What a byte costs on average under that model, in bits, with
        /// `surprisal=True`; `None` for no bytes.
        surprisal_bits_a_byte: Option<f64>,
        /// The grain read: `"byte"`, `"token"` or `"super"` for the
        /// supertokens.
        grain: String,
        /// The layer the supertokens are, with `grain="super"`: `"role"`,
        /// `"line"`, `"sentence"`, `"clause"`, `"paragraph"`, `"document"`,
        /// `"partition"` or `"record"`.
        layer: Option<String>,
        /// Each supertoken's reading over its tile, with `grain="super"`.
        supertokens: Vec<Py<RedundancySupertoken>>,
    }
}

/// The redundancy axis: how much of an input repeats bytes before it. Each
/// byte's longest earlier copy is the longest run starting there that also
/// starts at an earlier byte, and the greedy parse copies every such run of 4
/// bytes or more and writes the other bytes as they are. `detail=True` adds
/// every copy of the parse, and `surprisal=True` what the bytes cost in bits,
/// each byte predicted from the two bytes before it. The whole input reads
/// the same at every grain; `grain="super"` adds each supertoken's reading
/// over its tile, the supertoken and the bytes back to the one before it.
/// `layer=` names the supertokens read, by default `"line"` for a log,
/// `"sentence"` for prose and `"role"` otherwise, as detection reads the
/// input; or `"role"`,`"line"`,
/// `"sentence"`, `"clause"`, `"paragraph"`, `"document"` or `"record"`, read by the rules
/// `sentence_marks=`, `line_ends=` and `clause_marks=` name; `partition=`
/// gives the caller's own. A `trex.Input` keeps the copies, the costs and the
/// role cut's readings it reads. The axis reads bytes, so it takes no
/// library.
#[pyfunction]
#[pyo3(signature = (text = None, *, path = None, grain = "byte", detail = false, surprisal = false, layer = None, sentence_marks = None, line_ends = None, clause_marks = None, partition = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn redundancy(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
    grain: &str,
    detail: bool,
    surprisal: bool,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
) -> PyResult<RedundancyReport> {
    use trex::ast::Grain;
    let Some(unit) = Grain::parse(grain) else {
        return Err(PyValueError::new_err(format!("grain takes 'byte', 'token' or 'super', not {grain:?}")));
    };
    let input = AxisInput::read(py, text, path)?;
    let layered = layer_of(unit, layer, sentence_marks, line_ends, clause_marks, partition, &input)?;
    let bytes = &input.bytes[..];
    let field = py.detach(|| match input.kept() {
        Some(whole) => whole.read().copy_field().map(std::sync::Arc::clone),
        None => trex::redundancy::copies(bytes).map(std::sync::Arc::new),
    });
    let Some(field) = field else {
        return Err(PyValueError::new_err("the input is 4 GiB or more, which a suffix array of 32-bit entries cannot index"));
    };
    // The costs this call reads where no `trex.Input` keeps them, for the
    // supertokens' frames.
    let mut costs = None;
    let cost = if surprisal {
        py.detach(|| match input.kept() {
            Some(whole) => whole.read().surprisal(0, bytes.len()),
            None => {
                costs = trex::surprisal::surprisal(bytes);
                costs.as_ref().map(|costs| costs.profile(0, bytes.len()))
            }
        })
    } else {
        None
    };
    let mut supertokens = Vec::new();
    if unit == Grain::Super {
        // Each supertoken of the layer with its copies and its costs over its
        // tile: the kept ones of a `trex.Input` for the role cut or a text
        // layer, else read from the fields above, the kept ones where an
        // input keeps them.
        let (units, readings) = py.detach(|| match (input.kept(), trex::lattice::Rung::of_layer(&layered)) {
            (Some(whole), Some(rung)) => {
                let read = whole.read();
                let units = std::sync::Arc::clone(match rung {
                    trex::lattice::Rung::Text(layer) => read.text_units(layer),
                    _ => read.supertokens(),
                });
                let copies = read.copy_profiles(rung);
                let tile_costs = if surprisal { read.surprisal_profiles(rung) } else { None };
                let readings: Vec<_> = (0..units.len())
                    .filter_map(|k| Some((copies?.run(k, k + 1), tile_costs.map(|p| p.run(k, k + 1)))))
                    .collect();
                (units, readings)
            }
            (kept, _) => {
                let units = std::sync::Arc::new(layered.units(&lexed(bytes, &trex::ShapeSet::new(), false), bytes));
                let read = kept.as_ref().map(|whole| whole.read());
                let readings: Vec<_> = trex::supertoken::tile_spans(&units, bytes.len())
                    .map(|(start, end)| {
                        let cost = match &read {
                            Some(read) if surprisal => read.surprisal(start, end),
                            Some(_) => None,
                            None => costs.as_ref().map(|costs| costs.profile(start, end)),
                        };
                        (field.profile(start, end), cost)
                    })
                    .collect();
                (units, readings)
            }
        });
        let starts: Vec<usize> = units.iter().map(|u| u.start).collect();
        for ((u, offset), (copy, cost)) in units.iter().zip(input.offsets(&starts)).zip(readings) {
            supertokens.push(Py::new(
                py,
                RedundancySupertoken {
                    offset,
                    text: input.piece(py, (u.start, u.end)),
                    bytes: copy.bytes,
                    copied: copy.copied,
                    copies: copy.copies,
                    phrases: copy.phrases,
                    surprisal_bits_a_byte: cost.and_then(|cost| cost.bits_a_byte()),
                },
            )?);
        }
    }
    let p = field.profile(0, bytes.len());
    let mut repeats = Vec::new();
    if detail {
        let copies = field.phrases.iter().map(|&at| at as usize);
        let starts: Vec<usize> = copies.filter(|&at| field.lengths[at] >= trex::redundancy::COPY_FROM).collect();
        // Each copy's start, end and source, read into the input's units at once.
        let places: Vec<usize> =
            starts.iter().flat_map(|&at| [at, at + field.lengths[at] as usize, field.sources[at] as usize]).collect();
        let at = input.offsets(&places);
        for k in 0..starts.len() {
            let (offset, end, source) = (at[3 * k], at[3 * k + 1], at[3 * k + 2]);
            repeats.push(Py::new(py, Repeat { offset, length: end - offset, source })?);
        }
    }
    Ok(RedundancyReport {
        length: input.length(),
        bytes: p.bytes,
        copied: p.copied,
        phrases: p.phrases,
        copies: p.copies,
        distance_bits: p.distance_bits,
        longest: p.longest,
        repeats,
        surprisal_bits: cost.map(|cost| cost.bits()),
        surprisal_bits_a_byte: cost.and_then(|cost| cost.bits_a_byte()),
        grain: unit.name().to_string(),
        layer: layer_name(unit, &layered),
        supertokens,
        path: input.path,
    })
}

axis_class! {
    /// One token's echo reading.
    EchoFrame repr(offset, text, nth) {
        /// Where the token starts, in the input's units.
        offset: usize,
        /// The token's text, in the input's type.
        text: Py<PyAny>,
        /// How many times the token's key occurs in the input.
        count: u32,
        /// Which occurrence of its key this is, counting from 1.
        nth: u32,
        /// Where the key's previous occurrence starts, in the input's units;
        /// `None` at its first.
        previous: Option<usize>,
    }
}

axis_class! {
    /// A key that recurs: a token's text, or the structure of a run of
    /// tokens.
    Echo repr(key, count, offset) {
        /// The key: the text of its first occurrence, in the input's type,
        /// or a structure's role and the kinds of its tokens, a str.
        key: Py<PyAny>,
        /// How many times it occurs.
        count: u32,
        /// The mean distance between occurrences in bytes, where the
        /// distances are regular; `None` where they are not.
        period: Option<f32>,
        /// The spread of the distances between occurrences, their standard
        /// deviation over their mean: near 0 for a beat, near 1 where they
        /// come at random, above 1 in bursts. `None` with fewer than two
        /// distances, and for a structure.
        dispersion: Option<f32>,
        /// What the distances read as: `"beat"` up to 0.3, `"random"` up to
        /// 1, `"bursts"` above; `None` where `dispersion` is.
        recurrence: Option<String>,
        /// Where its first occurrence starts, in the input's units.
        offset: usize,
    }
}

axis_class! {
    /// The echo axis over one input: which tokens recur, how often, and how
    /// regularly.
    EchoReport repr(path, group, keyed, distinct, echo_rate) {
        /// The file read; `None` for a text.
        path: Option<String>,
        /// The input's length in its units.
        length: usize,
        /// The group the keys were read under.
        group: String,
        /// How many tokens the lexer read.
        tokens: usize,
        /// The tokens that take part: words, numbers, quoted runs and typed
        /// literals.
        keyed: usize,
        /// How many distinct keys they have.
        distinct: usize,
        /// The keyed tokens that are the first occurrence of their key.
        novel: usize,
        /// The keyed tokens whose key occurs more than once.
        echoed: usize,
        /// The share of keyed tokens that are first occurrences, from 0 to 1.
        novelty: f32,
        /// The share of keyed tokens whose key recurs, from 0 to 1.
        echo_rate: f32,
        /// Every key that recurs, most occurrences first.
        echoes: Vec<Py<Echo>>,
        /// The structures that recur among runs of tokens, most occurrences
        /// first, with `structure=True`.
        structures: Vec<Py<Echo>>,
        /// Every keyed token's frame, with `detail=True`.
        frames: Vec<Py<EchoFrame>>,
        /// The grain read: `"token"`, `"byte"` or `"super"` for the
        /// supertokens.
        grain: String,
        /// The layer the supertokens are, with `grain="super"`: `"role"`,
        /// `"line"`, `"sentence"`, `"clause"`, `"paragraph"`, `"document"`,
        /// `"partition"` or `"record"`.
        layer: Option<String>,
        /// Each supertoken's reading over its tile, with `grain="super"`.
        supertokens: Vec<Py<EchoSupertoken>>,
    }
}

axis_class! {
    /// One supertoken's echoes, read over its tile: the supertoken and the
    /// bytes back to the one before it.
    EchoSupertoken repr(offset, text, novel, echoed) {
        /// Where the supertoken starts, in the input's units.
        offset: usize,
        /// The supertoken's text, in the input's type.
        text: Py<PyAny>,
        /// The tile's tokens, whitespace left out.
        tokens: u32,
        /// The tile's tokens that are the first occurrence of their key.
        novel: u32,
        /// The tile's tokens whose key occurs more than once.
        echoed: u32,
    }
}

/// The echo axis: which words, numbers and literals recur, how many times,
/// and whether they recur at a regular distance. `group` reads the keys
/// under a symmetry, `"identity"`, the exact text, by default: under
/// `"case"` `Error` and `ERROR` are one key, and under `"subnet/24"` so are
/// all the addresses of one network. `structure=True` adds the structures
/// that recur among supertokens, so `alpha: one` and `bravo: two` are one
/// structure, a key beside a value. A key recurring three or more times has a period
/// where the spread of its distances is at most `max_period_cv` of their
/// mean, 0.3 by default. The whole input reads the same at every grain;
/// `grain="super"` adds each supertoken's reading over its tile, the
/// supertoken and the bytes back to the one before it, under the same group.
/// `layer=` names the supertokens read: the role cut's units (`"role"`, the
/// default), or the input's lines, sentences, clauses, paragraphs or whole
/// document, a sentence's and a clause's ends read by the rules
/// `sentence_marks=` (`"marks"`, `"no_lowercase"`, `"not_abbreviated"`),
/// `line_ends=` (`"never"`, `"no_lowercase"`) and `clause_marks=`
/// (`"every"`, `"strong"`) name; `partition=` gives the caller's own units as
/// `(start, end)` spans in the input's units.
#[pyfunction]
#[pyo3(signature = (text = None, *, path = None, lib = None, grain = "token", group = "identity", structure = false, detail = false, max_period_cv = None, layer = None, sentence_marks = None, line_ends = None, clause_marks = None, partition = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn echo(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
    lib: Option<&Bound<'_, PyAny>>,
    grain: &str,
    group: &str,
    structure: bool,
    detail: bool,
    max_period_cv: Option<f32>,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
) -> PyResult<EchoReport> {
    use trex::ast::Grain;
    let Some(unit) = Grain::parse(grain) else {
        return Err(PyValueError::new_err(format!("grain takes 'byte', 'token' or 'super', not {grain:?}")));
    };
    let (group, orbit) = group_of(group)?;
    let defaults = trex::echo::EchoConfig::default();
    let cfg = trex::echo::EchoConfig {
        orbit,
        max_period_cv: cut("max_period_cv", max_period_cv, defaults.max_period_cv)?,
        ..defaults
    };
    let shapes = crate::shapes_of(lib)?;
    let input = AxisInput::read(py, text, path)?;
    let layered = layer_of(unit, layer, sentence_marks, line_ends, clause_marks, partition, &input)?;
    let bytes = &input.bytes[..];
    let (tokens, f, rhymes, supers) = py.detach(|| {
        let toks = lexed(bytes, &shapes, false);
        let f = trex::echo::analyze_across_cores_with(&toks, bytes, &cfg);
        let rhymes = if structure { trex::echo::analyze_super_tokens(&toks, bytes, &cfg) } else { Vec::new() };
        // Each supertoken of the layer with its echoes over its tile, at the
        // supertoken grain.
        let supers = (unit == Grain::Super).then(|| {
            let units = layered.units(&toks, bytes);
            let ctx = trex::profile::AxisCtx { echo: Some(&f), ..trex::profile::AxisCtx::new(bytes) };
            let tiles: Vec<trex::profile::EchoProfile> = trex::profile::fold_tiles_across_cores(&units, &toks, bytes.len(), &ctx);
            (units, tiles)
        });
        (toks.len(), f, rhymes, supers)
    });
    let mut supertokens = Vec::new();
    if let Some((units, tiles)) = &supers {
        let starts: Vec<usize> = units.iter().map(|u| u.start).collect();
        for ((u, offset), p) in units.iter().zip(input.offsets(&starts)).zip(tiles) {
            supertokens.push(Py::new(
                py,
                EchoSupertoken { offset, text: input.piece(py, (u.start, u.end)), tokens: p.count, novel: p.novel, echoed: p.echoed },
            )?);
        }
    }
    let span = |r: &trex::echo::EchoFrame| (r.start as usize, r.end as usize);

    // A recurring key's first occurrence carries the key's count and period.
    let mut firsts: Vec<&trex::echo::EchoFrame> =
        f.frames.iter().filter(|r| r.echoed() && r.back_lag.is_none()).collect();
    firsts.sort_by(|a, b| b.count.cmp(&a.count).then(a.start.cmp(&b.start)));
    let starts: Vec<usize> = firsts.iter().map(|r| r.start as usize).collect();
    let echoes = firsts
        .iter()
        .zip(input.offsets(&starts))
        .map(|(r, offset)| {
            let period = if r.period > 0.0 { Some(r.period) } else { None };
            let recurrence = r.recurrence().map(|recurrence| recurrence.name().to_string());
            Py::new(py, Echo { key: input.piece(py, span(r)), count: r.count, period, dispersion: r.dispersion(), recurrence, offset })
        })
        .collect::<PyResult<Vec<_>>>()?;

    let firsts: Vec<usize> = rhymes.iter().map(|r| r.first).collect();
    let structures = rhymes
        .iter()
        .zip(input.offsets(&firsts))
        .map(|(r, offset)| {
            let key = PyString::new(py, &r.key).into_any().unbind();
            Py::new(py, Echo { key, count: r.count, period: r.period, dispersion: None, recurrence: None, offset })
        })
        .collect::<PyResult<Vec<_>>>()?;

    let mut frames = Vec::new();
    if detail {
        let keyed: Vec<&trex::echo::EchoFrame> = f.frames.iter().filter(|r| r.keyed).collect();
        let starts: Vec<usize> = keyed.iter().map(|r| r.start as usize).collect();
        let offsets = input.offsets(&starts);
        for (r, &offset) in keyed.iter().zip(&offsets) {
            // The previous occurrence is an earlier keyed token, so its
            // offset is among those just found.
            let previous = match r.back_lag {
                Some(lag) => {
                    let at = r.start as usize - lag.get() as usize;
                    match starts.binary_search(&at) {
                        Ok(k) => Some(offsets[k]),
                        Err(_) => {
                            return Err(PyRuntimeError::new_err(format!(
                                "trex placed the occurrence before byte {} at byte {at}, which begins no keyed token",
                                r.start
                            )));
                        }
                    }
                }
                None => None,
            };
            frames.push(Py::new(
                py,
                EchoFrame { offset, text: input.piece(py, span(r)), count: r.count, nth: r.nth, previous },
            )?);
        }
    }

    Ok(EchoReport {
        length: input.length(),
        group,
        tokens,
        keyed: f.keyed,
        distinct: f.distinct,
        novel: f.novel,
        echoed: f.echoed,
        novelty: f.novelty(),
        echo_rate: f.echo_rate(),
        echoes,
        structures,
        frames,
        grain: unit.name().to_string(),
        layer: layer_name(unit, &layered),
        supertokens,
        path: input.path,
    })
}

axis_class! {
    /// One token under a symmetry: its text and the orbit it belongs to.
    OrbitToken repr(offset, text, orbit) {
        /// Where the token starts, in the input's units.
        offset: usize,
        /// How many of the input's units it spans.
        length: usize,
        /// The token's text, in the input's type.
        text: Py<PyAny>,
        /// The orbit's representative: the form every token of the orbit
        /// takes under the group.
        orbit: String,
    }
}

axis_class! {
    /// One orbit and the distinct texts that fold onto it.
    OrbitClass repr(orbit, forms) {
        /// The orbit's representative.
        orbit: String,
        /// The distinct texts in the input that fold onto it, sorted, in the
        /// input's type.
        forms: Vec<Py<PyAny>>,
    }
}

axis_class! {
    /// An input's lines read as records of fields under the report's group,
    /// with `fields=True`.
    FieldReading repr(records, order_only) {
        /// The records: the lines with a significant token.
        records: u64,
        /// The records with two fields or more, the ones whose order can
        /// differ.
        multi_field: u64,
        /// The records distinct as written.
        distinct_written: usize,
        /// The records distinct by their fields in order.
        distinct_in_order: usize,
        /// The records distinct by their fields in any order.
        distinct_any_order: usize,
        /// The records that are the same as another except for the order of
        /// their fields.
        order_only: usize,
    }
}

axis_class! {
    /// One supertoken's records, read over its tile: the records whose line
    /// starts in the supertoken and the bytes back to the one before it.
    OrbitSupertoken repr(offset, text, records) {
        /// Where the supertoken starts, in the input's units.
        offset: usize,
        /// The supertoken's text, in the input's type.
        text: Py<PyAny>,
        /// The records whose line starts in the tile.
        records: u64,
        /// Of those, the records with two fields or more.
        multi_field: u64,
        /// Of those, the records distinct as written.
        distinct_written: usize,
        /// Of those, the records distinct by their fields in order.
        distinct_in_order: usize,
        /// Of those, the records distinct by their fields in any order.
        distinct_any_order: usize,
    }
}

axis_class! {
    /// The orbit axis over one input: its tokens read under a symmetry, and
    /// the distinct texts each orbit folds together.
    OrbitReport repr(path, group, tokens, forms, orbits) {
        /// The file read; `None` for a text.
        path: Option<String>,
        /// The input's length in its units.
        length: usize,
        /// The group the tokens were read under.
        group: String,
        /// How many tokens were read, whitespace left out.
        tokens: usize,
        /// How many distinct texts the tokens have.
        forms: usize,
        /// How many distinct orbits they fold onto.
        orbits: usize,
        /// Every orbit with the texts that fold onto it, by representative.
        classes: Vec<Py<OrbitClass>>,
        /// The tokens in the same orbit as `same_as`, with `same_as=`.
        matches: Vec<Py<OrbitToken>>,
        /// The runs of one kind of character, letters, digits, whitespace or
        /// the rest, with `detail=True`.
        segments: Vec<Py<Segment>>,
        /// Every token with its orbit, with `detail=True`.
        frames: Vec<Py<OrbitToken>>,
        /// The input's lines read as records of fields, with `fields=True`.
        fields: Option<Py<FieldReading>>,
        /// The grain the records were read at: "byte", "token" or "super".
        grain: String,
        /// The layer the supertokens are, with `grain="super"`: `"role"`,
        /// `"line"`, `"sentence"`, `"clause"`, `"paragraph"`, `"document"`,
        /// `"partition"` or `"record"`.
        layer: Option<String>,
        /// With `fields=True` at the supertoken grain, each supertoken's
        /// records over its tile, in order; empty otherwise.
        supertokens: Vec<Py<OrbitSupertoken>>,
    }
}

/// The orbit axis: each token as the representative of its orbit under a
/// symmetry, and how far the symmetry folds the input's vocabulary. Under
/// `"shape"`, the default, `cat`, `dog` and `bat` are one orbit, a
/// consonant, a vowel and a consonant; under `"case"`, so are `Error` and
/// `ERROR`, and under `"numeric"`, `1e3`, `0x3e8` and `1_000`. `same_as=`, a
/// str or bytes, lists the tokens in the same orbit as it: every token that
/// equals it up to the group. `fields=True` adds the input's lines read as
/// records of fields under the group: how many are distinct as written, by
/// their fields in order and by their fields in any order. A `trex.Input`
/// keeps that reading. With `fields=True`, the whole input reads the same at
/// every grain; `grain="super"` adds each supertoken's records over its tile,
/// the supertoken and the bytes back to the one before it: the records whose
/// line starts in it. `layer=` names the supertokens read, `"role"` by
/// default, `"line"`, `"sentence"`, `"clause"`, `"paragraph"` or
/// `"document"`, read by the rules `sentence_marks=`, `line_ends=` and
/// `clause_marks=` name; `partition=` gives the caller's own.
#[pyfunction]
#[pyo3(signature = (text = None, *, path = None, lib = None, group = "shape", same_as = None, detail = false, fields = false, grain = "byte", layer = None, sentence_marks = None, line_ends = None, clause_marks = None, partition = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn orbit(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
    lib: Option<&Bound<'_, PyAny>>,
    group: &str,
    same_as: Option<&Bound<'_, PyAny>>,
    detail: bool,
    fields: bool,
    grain: &str,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
) -> PyResult<OrbitReport> {
    let Some(unit) = trex::ast::Grain::parse(grain) else {
        return Err(PyValueError::new_err(format!("grain takes 'byte', 'token' or 'super', not {grain:?}")));
    };
    if unit == trex::ast::Grain::Super && !fields {
        return Err(PyValueError::new_err("grain='super' lists each supertoken's records, which fields=True reads"));
    }
    let (group, g) = group_of(group)?;
    let key = match same_as {
        Some(q) => Some(trex::orbit::canonical(crate::Input::of(q)?.bytes(), g)),
        None => None,
    };
    let shapes = crate::shapes_of(lib)?;
    let input = AxisInput::read(py, text, path)?;
    let layered = layer_of(unit, layer, sentence_marks, line_ends, clause_marks, partition, &input)?;
    let bytes = &input.bytes[..];
    let field_reading = if fields {
        // The reading a trex.Input keeps where the lex is the default one, or
        // one read from the bytes.
        let read = py.detach(|| match input.kept().filter(|_| shapes.is_empty()) {
            Some(whole) => whole.read().record_orbits(g),
            None => std::sync::Arc::new(trex::record_orbit::GroupedRecords {
                group: g,
                orbits: trex::record_orbit::read_lines_with(bytes, g, &shapes),
            }),
        });
        let o = &read.orbits;
        Some(Py::new(
            py,
            FieldReading {
                records: o.records,
                multi_field: o.multi_field,
                distinct_written: o.distinct_written(),
                distinct_in_order: o.distinct_in_order(),
                distinct_any_order: o.distinct_in_any_order(),
                order_only: o.order_only(),
            },
        )?)
    } else {
        None
    };
    let (spans, reading, cuts) = py.detach(|| {
        let toks = lexed(bytes, &shapes, true);
        let spans: Vec<(usize, usize)> = toks.iter().map(|t| (t.start(), t.end())).collect();
        let reading = trex::orbit::OrbitReading::of(&toks, bytes, g);
        let cuts = if detail { trex::orbit::shape_boundaries(bytes) } else { Vec::new() };
        (spans, reading, cuts)
    });
    // Each orbit with the texts that fold onto it, and the tokens in the one
    // asked for.
    let (by_orbit, hits) = py.detach(|| {
        let hits = match &key {
            Some(key) => reading.in_orbit(key),
            None => Vec::new(),
        };
        (reading.classes(bytes), hits)
    });
    let classes = (0..by_orbit.len())
        .map(|k| {
            let (orbit, texts) = by_orbit.class(k);
            let text = |&text: &u32| {
                let (s, e) = reading.text_at(text);
                input.text(py, &bytes[s..e])
            };
            Py::new(py, OrbitClass { orbit: orbit.to_string(), forms: texts.iter().map(text).collect() })
        })
        .collect::<PyResult<Vec<_>>>()?;

    let token = |k: usize, offset: usize, text: Py<PyAny>| {
        Py::new(py, OrbitToken { offset, length: input.span_length(spans[k]), text, orbit: reading.orbit_of(k).to_string() })
    };
    let mut supertokens = Vec::new();
    if unit == trex::ast::Grain::Super {
        // Each supertoken of the layer with the records whose line starts in
        // its tile, read over the input's lex as the declarations make it.
        let (units, tiles) = py.detach(|| {
            let toks = lexed(bytes, &shapes, false);
            let units = layered.units(&toks, bytes);
            let field = trex::record_orbit::RecordField::new(bytes, &toks, g, &shapes);
            let ctx = trex::profile::AxisCtx { records: Some(&field), ..trex::profile::AxisCtx::new(bytes) };
            let tiles: Vec<trex::record_orbit::RecordOrbits> = trex::profile::fold_tiles_across_cores(&units, &toks, bytes.len(), &ctx);
            (units, tiles)
        });
        let starts: Vec<usize> = units.iter().map(|u| u.start).collect();
        for ((u, offset), r) in units.iter().zip(input.offsets(&starts)).zip(&tiles) {
            supertokens.push(Py::new(
                py,
                OrbitSupertoken {
                    offset,
                    text: input.piece(py, (u.start, u.end)),
                    records: r.records,
                    multi_field: r.multi_field,
                    distinct_written: r.distinct_written(),
                    distinct_in_order: r.distinct_in_order(),
                    distinct_any_order: r.distinct_in_any_order(),
                },
            )?);
        }
    }
    Ok(OrbitReport {
        length: input.length(),
        group,
        tokens: spans.len(),
        forms: reading.texts(),
        orbits: classes.len(),
        classes,
        matches: input.frames_at(py, &spans, &hits, token)?,
        segments: if detail { segments_between(py, &input, &cuts)? } else { Vec::new() },
        frames: input.frames_at(py, &spans, &all(detail, spans.len()), token)?,
        fields: field_reading,
        grain: unit.name().to_string(),
        layer: layer_name(unit, &layered),
        supertokens,
        path: input.path,
    })
}

axis_class! {
    /// One token's shape reading.
    ShapeFrame repr(offset, text, class_) {
        /// Where the token starts, in the input's units.
        offset: usize,
        /// The token's text, in the input's type.
        text: Py<PyAny>,
        /// The token's shape class: its kind and silhouette as one number,
        /// equal for tokens of one shape.
        class_: u32,
        /// The period, in tokens, at which the shapes around the token
        /// repeat; 0 where they do not.
        period: i32,
        /// How strongly the shapes repeat at that period, from 0 to 1: the
        /// share of the tokens in the window behind the token whose shape
        /// equals the shape one period before. A run whose strength reaches
        /// `template_strength` is a region.
        period_strength: f32,
        /// How new the run of shapes ending here is, from 0 to 1, 1 for its
        /// first sighting.
        novelty: f32,
    }
}

axis_class! {
    /// A run of tokens whose shapes repeat at one period: a table, a list of
    /// records, a template filled in again and again.
    ShapeRegion repr(offset, length, period) {
        /// Where the run starts, in the input's units.
        offset: usize,
        /// How many of the input's units it spans.
        length: usize,
        /// The period at which its shapes repeat, in tokens.
        period: i32,
    }
}

axis_class! {
    /// The shape axis over one input: the template its tokens repeat, where
    /// that repetition holds, and where it breaks.
    ShapeReport repr(path, tokens, dominant_period, dominant_strength) {
        /// The file read; `None` for a text.
        path: Option<String>,
        /// The input's length in its units.
        length: usize,
        /// The group the token shapes were read under; `None` for the
        /// lexer's own.
        group: Option<String>,
        /// How many tokens the axis read, whitespace left out.
        tokens: usize,
        /// The period of the strongest repetition, in tokens; 0 where
        /// nothing repeats.
        dominant_period: i32,
        /// How strongly the dominant period repeats, from 0 to 1.
        dominant_strength: f32,
        /// The runs whose shapes repeat with a strength of at least
        /// `template_strength`, 0.6 by default, each ending at the last
        /// token that repeats the kind one period before it.
        regions: Vec<Py<ShapeRegion>>,
        /// Where the silhouette breaks, in the input's units.
        change_points: Vec<usize>,
        /// Every token's frame, with `detail=True`.
        frames: Vec<Py<ShapeFrame>>,
        /// The grain read: `"token"`, `"byte"` or `"super"` for the
        /// supertokens.
        grain: String,
        /// The layer the supertokens are, with `grain="super"`: `"role"`,
        /// `"line"`, `"sentence"`, `"clause"`, `"paragraph"`, `"document"`,
        /// `"partition"` or `"record"`.
        layer: Option<String>,
        /// Each supertoken's shape classes over its tile, with
        /// `grain="super"`.
        supertokens: Vec<Py<ShapeSupertoken>>,
    }
}

axis_class! {
    /// One supertoken's shape, read over its tile: the supertoken and the
    /// bytes back to the one before it.
    ShapeSupertoken repr(offset, text) {
        /// Where the supertoken starts, in the input's units.
        offset: usize,
        /// The supertoken's text, in the input's type.
        text: Py<PyAny>,
        /// The shape class of each of the tile's tokens, whitespace left out,
        /// in order: the lexer's own shapes, as `ShapeFrame.class_` gives a
        /// token's.
        classes: Vec<u32>,
    }
}

/// The shape axis: each token's shape, the period at which the shapes
/// repeat, and the regions that repeat like a table or a list of records. A
/// table reads as a region whether or not its columns line up, since the
/// period is of token shapes and not of bytes. `group=` reads each token's
/// shape under a symmetry, the lexer's own by default. A region is a run
/// whose period repeats with a strength of at least `template_strength`,
/// 0.6 by default. The whole input reads the same at every grain;
/// `grain="super"` adds each supertoken's shape classes over its tile, the
/// supertoken and the bytes back to the one before it. `layer=` names the
/// supertokens read, by default `"line"` for a log,
/// `"sentence"` for prose and `"role"` otherwise, as detection reads the
/// input; or `"role"`,`"line"`, `"sentence"`,
/// `"clause"`, `"paragraph"`, `"document"` or `"record"`, read by the rules
/// `sentence_marks=`, `line_ends=` and `clause_marks=` name; `partition=`
/// gives the caller's own.
#[pyfunction]
#[pyo3(signature = (text = None, *, path = None, lib = None, grain = "token", group = None, detail = false, template_strength = None, layer = None, sentence_marks = None, line_ends = None, clause_marks = None, partition = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn shape(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
    lib: Option<&Bound<'_, PyAny>>,
    grain: &str,
    group: Option<&str>,
    detail: bool,
    template_strength: Option<f32>,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
) -> PyResult<ShapeReport> {
    use trex::ast::Grain;
    let Some(unit) = Grain::parse(grain) else {
        return Err(PyValueError::new_err(format!("grain takes 'byte', 'token' or 'super', not {grain:?}")));
    };
    let group = match group {
        Some(g) => Some(group_of(g)?),
        None => None,
    };
    let defaults = trex::shape::ShapeConfig::default();
    let cfg = trex::shape::ShapeConfig {
        template_strength: cut("template_strength", template_strength, defaults.template_strength)?,
        ..defaults
    };
    let shapes = crate::shapes_of(lib)?;
    let input = AxisInput::read(py, text, path)?;
    let layered = layer_of(unit, layer, sentence_marks, line_ends, clause_marks, partition, &input)?;
    let bytes = &input.bytes[..];
    let (toks, f) = py.detach(|| {
        // Under the lexer's own shapes, with no group and no declared shape,
        // the field is the reading the library makes of an input, kept by a
        // `trex.Input`.
        if group.is_none() && shapes.is_empty() {
            return match input.kept() {
                Some(whole) => {
                    let toks = std::sync::Arc::clone(whole.read().significant_tokens());
                    (toks, trex::shape::analyze_in(&whole, &cfg))
                }
                None => {
                    let toks = trex::lattice::significant_lex(bytes);
                    let f = trex::shape::analyze_across_cores_with(&toks, bytes, &cfg);
                    (std::sync::Arc::new(toks), std::sync::Arc::new(f))
                }
            };
        }
        let toks = lexed(bytes, &shapes, true);
        let f = match &group {
            Some((_, g)) => trex::shape::analyze_over_with(&toks, bytes, *g, &cfg),
            None => trex::shape::analyze_with(&toks, bytes, &cfg),
        };
        (std::sync::Arc::new(toks), std::sync::Arc::new(f))
    });
    let mut supertokens = Vec::new();
    if unit == Grain::Super {
        // Each supertoken of the layer with its tokens' shape classes over its
        // tile.
        let (units, tiles) = py.detach(|| {
            let full = lexed(bytes, &shapes, false);
            let units = layered.units(&full, bytes);
            let tiles: Vec<trex::profile::ShapeProfile> = trex::profile::fold_tiles_across_cores(&units, &full, bytes.len(), &trex::profile::AxisCtx::new(bytes));
            (units, tiles)
        });
        let starts: Vec<usize> = units.iter().map(|u| u.start).collect();
        for ((u, offset), p) in units.iter().zip(input.offsets(&starts)).zip(tiles) {
            supertokens.push(Py::new(py, ShapeSupertoken { offset, text: input.piece(py, (u.start, u.end)), classes: p.silhouette })?);
        }
    }
    let dominant = f
        .frames
        .iter()
        .filter(|r| r.period > 0)
        .max_by(|a, b| a.period_strength.total_cmp(&b.period_strength))
        .map(|r| (i32::from(r.period), r.period_strength));
    let (dominant_period, dominant_strength) = dominant.unwrap_or((0, 0.0));
    let found = f.shape_regions(&toks);
    let ends: Vec<usize> = found.iter().flat_map(|&(s, e, _)| [s, e]).collect();
    let at = input.offsets(&ends);
    let regions = found
        .iter()
        .enumerate()
        .map(|(k, &(_, _, period))| {
            Py::new(
                py,
                ShapeRegion { offset: at[2 * k], length: at[2 * k + 1] - at[2 * k], period: i32::from(period) },
            )
        })
        .collect::<PyResult<Vec<_>>>()?;
    let frame = |i: usize, offset: usize, text: Py<PyAny>| {
        let r = &f.frames[i];
        Py::new(
            py,
            ShapeFrame {
                offset,
                text,
                class_: r.class,
                period: i32::from(r.period),
                period_strength: r.period_strength,
                novelty: r.novelty,
            },
        )
    };
    Ok(ShapeReport {
        length: input.length(),
        group: group.map(|(name, _)| name),
        tokens: f.n_tokens,
        dominant_period,
        dominant_strength,
        regions,
        change_points: input.offsets(&f.boundaries),
        frames: input.frames_at(py, toks.as_slice(), &all(detail, f.frames.len()), frame)?,
        grain: unit.name().to_string(),
        layer: layer_name(unit, &layered),
        supertokens,
        path: input.path,
    })
}

axis_class! {
    /// One unit's gravity reading: how its past pushes it away, how strongly
    /// the input holds together across the cut before it, and its type's
    /// class.
    GravityFrame repr(offset, text, strain, bound) {
        /// The unit's offset, in the input's units; each byte of a
        /// character written in several has a frame at the character's
        /// offset.
        offset: usize,
        /// The unit's text, in the input's type: at the byte grain the
        /// character the byte begins, `""` for a byte inside a character
        /// written in several, and of bytes the byte itself; the token or
        /// the supertoken otherwise.
        text: Py<PyAny>,
        /// The unit's mean potential against each unit before it within the
        /// field's reach, in bits: high where what came before pushes it away.
        /// `None` at the first unit, which has nothing before it.
        strain: Option<f32>,
        /// The share of the input's strain readings below this one, in
        /// percent.
        strain_percentile: Option<f64>,
        /// The attraction across the cut before the unit, the mean `log2 g`
        /// over the pairs straddling it within 8 units, in bits per pair: low
        /// where the two sides hold together least. `None` at the first unit,
        /// which has no cut before it.
        bound: Option<f32>,
        /// The share of the input's bound readings below this one, in percent.
        bound_percentile: Option<f64>,
        /// The gravity class of the unit's type; `None` where no significant
        /// cell places it, so it is kin to nothing but itself.
        class_: Option<u16>,
    }
}

axis_class! {
    /// One gravity class: types the pair field places together, kin to one
    /// another under `@kin`.
    GravityClass repr(class_, units) {
        /// The class's number, from 0 to 15.
        class_: u16,
        /// Its types, most frequent first: at the byte grain each byte, as
        /// itself where it is printable ASCII, `' '` for a space and an escape
        /// otherwise; a token's kind with a punctuation mark's text, or under
        /// `group=` its text up to the group's symmetry; a supertoken's role
        /// and kinds.
        types: Vec<String>,
        /// How many of the grain's units are of its types.
        units: usize,
    }
}

axis_class! {
    /// The pair field over one input: where each unit's past pushes it away,
    /// where the input holds together least, and which types it treats alike.
    GravityReport repr(path, grain, units, types) {
        /// The file read; `None` for a text.
        path: Option<String>,
        /// The input's length in its units.
        length: usize,
        /// The stream read: `"token"`, `"byte"` or `"super"` for the
        /// supertokens.
        grain: String,
        /// The layer the supertokens are, with `grain="super"`: `"role"`,
        /// `"line"`, `"sentence"`, `"clause"`, `"paragraph"`, `"document"`,
        /// `"partition"` or `"record"`.
        layer: Option<String>,
        /// How many units the field read at that grain.
        units: usize,
        /// How many distinct types those units are of.
        types: usize,
        /// The units under the most strain, most first, `top` of them.
        strained: Vec<Py<GravityFrame>>,
        /// The units before the cuts held together least, least first, `top`
        /// of them.
        weakest: Vec<Py<GravityFrame>>,
        /// The classes the field places types in, ascending.
        classes: Vec<Py<GravityClass>>,
        /// Every unit's frame, with `detail=True`.
        frames: Vec<Py<GravityFrame>>,
    }
}

/// The pair field: how much more or less often each type of unit follows
/// another at each gap than chance alone would, and three readings taken
/// from it.
/// A unit's strain is its mean potential against the units before it, high
/// where its past pushes it away; the bound of the cut before it is the
/// attraction across that cut, low where the input holds together least; and
/// its class groups the types the field treats alike. `grain="token"` reads
/// the significant tokens, `"byte"` the bytes and `"super"` the supertokens,
/// the token and super grains lexed under `lib=`'s declarations where it is
/// given; the byte grain reads bytes and takes no library. `group=` types each
/// significant token by its text up to a symmetry in place of its kind, a
/// group as `echo` and `orbit` take one, the 255 commonest kept and every
/// other one type more, at the token grain. `top=` sizes the lists of the most
/// strained units and the weakest cuts. `layer=` names the supertokens the
/// super grain reads, by default `"line"` for a log,
/// `"sentence"` for prose and `"role"` otherwise, as detection reads the
/// input; or `"role"`,`"line"`, `"sentence"`,
/// `"clause"`, `"paragraph"`, `"document"` or `"record"`, read by the rules
/// `sentence_marks=`, `line_ends=` and `clause_marks=` name; `partition=`
/// gives the caller's own. A `trex.Input` keeps the readings at each grain,
/// and those over the role cut's and each text layer's units, where neither
/// `group=` nor `lib=` is given.
#[pyfunction]
#[pyo3(signature = (text = None, *, path = None, lib = None, grain = "token", group = None, top = 8, detail = false, layer = None, sentence_marks = None, line_ends = None, clause_marks = None, partition = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn gravity(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
    lib: Option<&Bound<'_, PyAny>>,
    grain: &str,
    group: Option<&str>,
    top: usize,
    detail: bool,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
) -> PyResult<GravityReport> {
    use trex::ast::Grain;
    let Some(unit) = Grain::parse(grain) else {
        return Err(PyValueError::new_err(format!("grain takes 'byte', 'token' or 'super', not {grain:?}")));
    };
    if unit == Grain::Byte && lib.is_some() {
        return Err(PyValueError::new_err(
            "lib= decides how tokens are read, and the byte grain reads bytes; grain='token' or 'super' reads them",
        ));
    }
    let orbit = match group {
        Some(name) => Some(group_of(name)?.1),
        None => None,
    };
    if orbit.is_some() && unit != Grain::Token {
        return Err(PyValueError::new_err(
            "group= types tokens by their text, which the token grain reads; grain='token' reads them",
        ));
    }
    let shapes = crate::shapes_of(lib)?;
    let input = AxisInput::read(py, text, path)?;
    let layered = layer_of(unit, layer, sentence_marks, line_ends, clause_marks, partition, &input)?;
    let bytes = &input.bytes[..];
    // The readings a `trex.Input` keeps where the lex is the default one and
    // no group types the tokens: at the byte and token grains, and at the
    // supertoken grain over the role cut's units or a text layer's; a
    // partition's or a lens's units are read over the lex it keeps. Else read
    // from a lex of the bytes.
    let r = py.detach(|| {
        let read_over = |toks: &[trex::token::Token]| match (orbit, unit) {
            (Some(g), _) => trex::gravity::Readings::read_orbits(g, bytes, toks),
            (None, Grain::Super) => trex::gravity::Readings::read_units(&layered.units(toks, bytes), toks),
            (None, _) => trex::gravity::Readings::read(unit, bytes, toks),
        };
        match input.kept().filter(|_| shapes.is_empty() && orbit.is_none()) {
            Some(whole) => {
                let read = whole.read();
                match (unit, trex::lattice::Rung::of_layer(&layered)) {
                    (Grain::Super, Some(trex::lattice::Rung::Text(text_layer))) => std::sync::Arc::clone(read.text_gravity(text_layer)),
                    (Grain::Super, None) => std::sync::Arc::new(read_over(read.tokens())),
                    _ => std::sync::Arc::clone(read.gravity(unit)),
                }
            }
            None => {
                let toks = if unit == Grain::Byte { Vec::new() } else { lexed(bytes, &shapes, false) };
                std::sync::Arc::new(read_over(&toks))
            }
        }
    });
    let frames_of = |at: &[usize]| -> PyResult<Vec<Py<GravityFrame>>> {
        let starts: Vec<usize> = at.iter().map(|&u| r.start_of(u)).collect();
        input
            .offsets(&starts)
            .into_iter()
            .zip(at)
            .map(|(offset, &u)| {
                let text = match unit {
                    Grain::Token | Grain::Super => input.piece(py, r.span_of(u)),
                    Grain::Byte => input.byte_text(py, u),
                };
                let reading = r.reading_of(u);
                Py::new(
                    py,
                    GravityFrame {
                        offset,
                        text,
                        strain: reading.strain,
                        strain_percentile: reading.strain_percentile,
                        bound: reading.bound,
                        bound_percentile: reading.bound_percentile,
                        class_: r.class_of(r.type_of(u)),
                    },
                )
            })
            .collect()
    };
    let classes = r
        .classes()
        .into_iter()
        .map(|g| {
            Py::new(
                py,
                GravityClass { class_: g.class, types: g.types.iter().map(|&t| r.type_label(t)).collect(), units: g.units },
            )
        })
        .collect::<PyResult<Vec<_>>>()?;
    let every: Vec<usize> = if detail { (0..r.len()).collect() } else { Vec::new() };
    Ok(GravityReport {
        length: input.length(),
        grain: grain.to_string(),
        layer: layer_name(unit, &layered),
        units: r.len(),
        types: r.types(),
        strained: frames_of(&r.most_strained(top))?,
        weakest: frames_of(&r.weakest_cuts(top))?,
        classes,
        frames: frames_of(&every)?,
        path: input.path,
    })
}

axis_class! {
    /// A context's scale: the orders of magnitude of the tokens it folds.
    ContextMagnitude repr(mean, spread, max) {
        /// Their mean.
        mean: f32,
        /// Their standard deviation, the spread an `s` predicate counts in.
        spread: f32,
        /// The largest.
        max: f32,
    }
}

axis_class! {
    /// A context's load: the bracket depth of the tokens it folds.
    ContextStress repr(mean, max) {
        /// The mean depth.
        mean: f32,
        /// The deepest.
        max: u16,
    }
}

axis_class! {
    /// A context's texture: the spectral reading of the tokens it folds.
    ContextSpectral repr(entropy, period) {
        /// The mean pooled byte-class entropy, from 0 to 1.
        entropy: f32,
        /// The byte period of the token whose period repeats most strongly;
        /// 0 for none.
        period: u16,
        /// How strongly that period repeats, from 0 to 1.
        strength: f32,
    }
}

axis_class! {
    /// A context's recurrence: how many of the tokens it folds are first
    /// sightings and how many recur.
    ContextEcho repr(novel, echoed) {
        /// Tokens whose content occurs here for the first time.
        novel: u32,
        /// Tokens whose content recurs elsewhere in the input.
        echoed: u32,
    }
}

axis_class! {
    /// A context's vantage: what the bytes before, after and around the
    /// tokens it folds read, and how far before and after disagree.
    ContextObservation repr(disagreement, contested) {
        /// The mean reading of the window before each token, from 0 to 1.
        causal: f32,
        /// The mean reading of the window after each token, from 0 to 1.
        anticausal: f32,
        /// The mean reading of the window centered on each token, from 0 to 1.
        centered: f32,
        /// The mean disagreement between before and after.
        disagreement: f32,
        /// The largest disagreement.
        disagreement_max: f32,
        /// Tokens spanning a contested point.
        contested: u32,
    }
}

axis_class! {
    /// A context's segmentation: how strongly the tokens it folds align with
    /// seams, read in both directions.
    ContextSeam repr(strength, cuts) {
        /// The mean forward branching entropy.
        forward: f32,
        /// The mean backward branching entropy.
        backward: f32,
        /// The mean seam strength.
        strength: f32,
        /// The strongest seam.
        strength_max: f32,
        /// Tokens starting a segment.
        cuts: u32,
    }
}

axis_class! {
    /// A context's dynamics: the trend of magnitude over the tokens it folds.
    ContextFlow repr(slope, reversals) {
        /// The mean windowed slope.
        slope: f32,
        /// Tokens whose trend rises.
        rising: u32,
        /// Tokens whose trend falls.
        falling: u32,
        /// Tokens whose trend is steady.
        steady: u32,
        /// The longest run any token's trend has kept its direction.
        momentum: u16,
        /// Changes of direction between adjacent tokens.
        reversals: u32,
    }
}

axis_class! {
    /// One token's context: how many tokens it folds and each axis's reading
    /// over them.
    ContextFrame repr(offset, text, over) {
        /// Where the token starts, in the input's units.
        offset: usize,
        /// The token's text, in the input's type.
        text: Py<PyAny>,
        /// The token's column of the record period; `None` in a stream with no
        /// period.
        phase: Option<u16>,
        /// How many tokens the context folds; 0 where it folds none, and then
        /// every axis below is `None`.
        over: u32,
        /// Their scale.
        magnitude: Option<Py<ContextMagnitude>>,
        /// Their bracket depth.
        stress: Option<Py<ContextStress>>,
        /// Their texture.
        spectral: Option<Py<ContextSpectral>>,
        /// Their recurrence.
        echo: Option<Py<ContextEcho>>,
        /// Their vantage.
        observation: Option<Py<ContextObservation>>,
        /// Their segmentation.
        seam: Option<Py<ContextSeam>>,
        /// Their dynamics.
        flow: Option<Py<ContextFlow>>,
    }
}

axis_class! {
    /// How consistently each lower grain's boundaries are at one offset from
    /// the starts of supertokens of one role: the share at their role's most
    /// common offset, from 0 to 1.
    ContextAlignment repr(regime, shape, seam) {
        /// The spectral change points.
        regime: f32,
        /// The shape change points.
        shape: f32,
        /// The seam cuts.
        seam: f32,
    }
}

axis_class! {
    /// One supertoken's role and how far from its start, in significant
    /// tokens, each lower grain's nearest boundary is: negative before it.
    ContextAgreement repr(offset, role) {
        /// Where the supertoken starts, in the input's units.
        offset: usize,
        /// Its text, in the input's type.
        text: Py<PyAny>,
        /// Its role: `"call"`, `"assign"`, `"kv"`, `"list"`, `"numeric"` or
        /// `"plain"`.
        role: String,
        /// The nearest spectral change point; `None` where there is none.
        regime: Option<i32>,
        /// The nearest shape change point; `None` where there is none.
        shape: Option<i32>,
        /// The nearest seam cut; `None` where there is none.
        seam: Option<i32>,
    }
}

axis_class! {
    /// The context axis over one input: what each token is read against.
    ContextReport repr(path, fold, tokens, units, period) {
        /// The file read; `None` for a text.
        path: Option<String>,
        /// The input's length in its units.
        length: usize,
        /// The context read: `"window"`, `"unit"`, `"units"`, `"enclosing"`,
        /// `"echo"`, `"regime"`, `"phase"` or `"key"`.
        fold: String,
        /// How many tokens the axis read, whitespace left out.
        tokens: usize,
        /// How many supertokens they form.
        units: usize,
        /// The layer the supertokens are: `"role"`, `"line"`, `"sentence"`,
        /// `"clause"`, `"paragraph"`, `"document"`, `"partition"` or
        /// `"record"`.
        layer: String,
        /// The record period in tokens, the lag at which the stream's token
        /// shapes repeat most; `None` where none clears chance.
        period: Option<u16>,
        /// Every lag that clears chance as the period does, strongest first.
        live_periods: Vec<u16>,
        /// How consistently the lower grains' boundaries align with the
        /// supertokens.
        alignment: Py<ContextAlignment>,
        /// Every supertoken's role and nearest boundaries, with `detail=True`.
        agreement: Vec<Py<ContextAgreement>>,
        /// Every token's context, with `detail=True`.
        frames: Vec<Py<ContextFrame>>,
    }
}

/// The context axis: each token read against what surrounds it. `fold=` names
/// the context as `\N{>+1:F}` names it: `"window"`, the tokens before it;
/// `"unit"`, the supertoken holding it; `"units"`, the window of supertokens
/// ending there; `"enclosing"`, the heads of the brackets around it; `"echo"`,
/// its key's earlier occurrences; `"regime"`, the tokens since the texture
/// last changed; `"phase"`, the earlier tokens at its column of the record
/// period; `"key"`, the values its key was bound to before. Every frame
/// carries each axis's reading over the tokens its context folds.
/// `token_window=` and `unit_window=` set the windows, 32 tokens and 8
/// supertokens by default, and `lib=` the declarations the lex reads.
/// `layer=` names the supertokens, by default `"line"` for a log,
/// `"sentence"` for prose and `"role"` otherwise, as detection reads the
/// input; or `"role"`,`"line"`,
/// `"sentence"`, `"clause"`, `"paragraph"`, `"document"` or `"record"`, read by the rules
/// `sentence_marks=`, `line_ends=` and `clause_marks=` name; `partition=`
/// gives the caller's own.
#[pyfunction]
#[pyo3(signature = (text = None, *, path = None, lib = None, fold = "window", token_window = None, unit_window = None, detail = false, layer = None, sentence_marks = None, line_ends = None, clause_marks = None, partition = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn context(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
    lib: Option<&Bound<'_, PyAny>>,
    fold: &str,
    token_window: Option<usize>,
    unit_window: Option<usize>,
    detail: bool,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
) -> PyResult<ContextReport> {
    let Some(which) = trex::context::Fold::parse(fold) else {
        return Err(PyValueError::new_err(format!(
            "fold takes {}, not {fold:?}",
            trex::context::Fold::NAMES.map(|n| format!("'{n}'")).join(", ")
        )));
    };
    let defaults = trex::context::ContextConfig::default();
    let cfg = trex::context::ContextConfig {
        token_window: token_window.unwrap_or(defaults.token_window),
        unit_window: unit_window.unwrap_or(defaults.unit_window),
    };
    if cfg.token_window == 0 || cfg.unit_window == 0 {
        return Err(PyValueError::new_err(
            "a window folds at least one unit: token_window= and unit_window= take 1 or more",
        ));
    }
    let shapes = crate::shapes_of(lib)?;
    let input = AxisInput::read(py, text, path)?;
    // The context always reads the supertoken grain: its unit folds.
    let layered = layer_of(trex::ast::Grain::Super, layer, sentence_marks, line_ends, clause_marks, partition, &input)?;
    let bytes = &input.bytes[..];
    let (toks, c) = py.detach(|| {
        let toks = lexed(bytes, &shapes, false);
        // The folds are read only for the frames, which `detail=True` adds.
        let c = if detail {
            trex::context::Contexts::read_layered(&toks, bytes, &cfg, &layered)
        } else {
            trex::context::Contexts::read_layered_without_folds(&toks, bytes, &layered)
        };
        (toks, c)
    });
    let sig: Vec<usize> = (0..toks.len()).filter(|&i| toks[i].is_significant()).collect();
    let frames = if detail {
        let starts: Vec<usize> = sig.iter().map(|&t| toks[t].start()).collect();
        let at = input.offsets(&starts);
        sig.iter()
            .zip(at)
            .map(|(&t, offset)| {
                let p = c.at(which, t);
                let over = p.magnitude.count;
                let some = over > 0;
                Py::new(
                    py,
                    ContextFrame {
                        offset,
                        text: input.piece(py, (toks[t].start(), toks[t].end())),
                        phase: c.phase_of(t),
                        over,
                        magnitude: some
                            .then(|| {
                                Py::new(
                                    py,
                                    ContextMagnitude {
                                        mean: p.magnitude.mean(),
                                        spread: p.magnitude.std_dev(),
                                        max: p.magnitude.max,
                                    },
                                )
                            })
                            .transpose()?,
                        stress: some
                            .then(|| Py::new(py, ContextStress { mean: p.stress.mean_depth(), max: p.stress.max_depth }))
                            .transpose()?,
                        spectral: some
                            .then(|| {
                                Py::new(
                                    py,
                                    ContextSpectral {
                                        entropy: p.spectral.mean_entropy(),
                                        period: p.spectral.period,
                                        strength: p.spectral.period_strength,
                                    },
                                )
                            })
                            .transpose()?,
                        echo: some
                            .then(|| Py::new(py, ContextEcho { novel: p.echo.novel, echoed: p.echo.echoed }))
                            .transpose()?,
                        observation: some
                            .then(|| {
                                Py::new(
                                    py,
                                    ContextObservation {
                                        causal: p.observation.mean_causal(),
                                        anticausal: p.observation.mean_anticausal(),
                                        centered: p.observation.mean_centered(),
                                        disagreement: p.observation.mean_disagreement(),
                                        disagreement_max: p.observation.disagreement_max,
                                        contested: p.observation.contested,
                                    },
                                )
                            })
                            .transpose()?,
                        seam: some
                            .then(|| {
                                Py::new(
                                    py,
                                    ContextSeam {
                                        forward: p.seam.mean_fwd(),
                                        backward: p.seam.mean_bwd(),
                                        strength: p.seam.mean_strength(),
                                        strength_max: p.seam.strength_max,
                                        cuts: p.seam.cuts,
                                    },
                                )
                            })
                            .transpose()?,
                        flow: some
                            .then(|| {
                                Py::new(
                                    py,
                                    ContextFlow {
                                        slope: p.flow.mean_slope(),
                                        rising: p.flow.rising,
                                        falling: p.flow.falling,
                                        steady: p.flow.steady,
                                        momentum: p.flow.momentum_max,
                                        reversals: p.flow.reversals,
                                    },
                                )
                            })
                            .transpose()?,
                    },
                )
            })
            .collect::<PyResult<Vec<_>>>()?
    } else {
        Vec::new()
    };
    let agreement = if detail {
        let units = &c.supers.units;
        let starts: Vec<usize> = units.iter().map(|u| u.start).collect();
        let at = input.offsets(&starts);
        units
            .iter()
            .zip(&c.field.agreement)
            .zip(at)
            .map(|((u, a), offset)| {
                Py::new(
                    py,
                    ContextAgreement {
                        offset,
                        text: input.piece(py, (u.start, u.end)),
                        role: a.role.label().to_string(),
                        regime: a.regime,
                        shape: a.shape,
                        seam: a.seam,
                    },
                )
            })
            .collect::<PyResult<Vec<_>>>()?
    } else {
        Vec::new()
    };
    let (regime, shape, seam) = c.field.alignment();
    Ok(ContextReport {
        length: input.length(),
        fold: which.name().to_string(),
        tokens: sig.len(),
        units: c.supers.units.len(),
        layer: layered.name().to_string(),
        period: c.related.period,
        live_periods: c.live_periods.clone(),
        alignment: Py::new(py, ContextAlignment { regime, shape, seam })?,
        agreement,
        frames,
        path: input.path,
    })
}

axis_class! {
    /// How the timestamps of the lines that start in one span of an input
    /// move.
    ClockSpan repr(start, end, stamps) {
        /// Where the span starts, in the input's units.
        start: usize,
        /// Where the span ends, in the input's units.
        end: usize,
        /// The lines with a dated timestamp that start in the span.
        stamps: u64,
        /// The steps from one timestamp to the next that go forward.
        forward: u64,
        /// The steps that go to the same time.
        same_time: u64,
        /// The steps back: a timestamp earlier than the one before it.
        back: u64,
        /// The average of the steps forward in milliseconds; `None` where no
        /// step goes forward.
        mean_gap_ms: Option<f64>,
        /// The coefficient of variation of the steps forward: near 0 for a steady
        /// beat, near 1 for gaps at random, above 1 for bursts.
        gap_variation: Option<f64>,
        /// The longest step forward in milliseconds.
        longest_gap_ms: Option<f64>,
        /// The line, from 1, where the longest step forward ends; the first
        /// such line where two steps are as long.
        longest_gap_line: Option<usize>,
        /// The largest step back in milliseconds; `None` where no step goes
        /// back.
        largest_back_ms: Option<f64>,
        /// The line, from 1, that the largest step back goes back to.
        largest_back_line: Option<usize>,
        /// The time from the earliest timestamp to the latest, in seconds;
        /// `None` where the span has no dated timestamp.
        span_seconds: Option<f64>,
        /// The timestamps a second over that time; `None` where it is zero.
        per_second: Option<f64>,
    }
}

axis_class! {
    /// The clock axis over one input: how the timestamps of its lines move.
    ClockReport repr(path, length, stamps) {
        /// The file read; `None` for a text.
        path: Option<String>,
        /// The input's length in its units.
        length: usize,
        /// The lines with a dated timestamp.
        stamps: u64,
        /// The lines whose timestamp has no date, such as a time of day
        /// alone.
        undated: usize,
        /// The reading of every stamp.
        whole: Py<ClockSpan>,
        /// The reading of each of the equal spans of the input's bytes
        /// `spans=` asks for.
        spans: Vec<Py<ClockSpan>>,
        /// The grain read: `"byte"`, `"token"` or `"super"` for the
        /// supertokens.
        grain: String,
        /// The layer the supertokens are, with `grain="super"`: `"role"`,
        /// `"line"`, `"sentence"`, `"clause"`, `"paragraph"`, `"document"`,
        /// `"partition"` or `"record"`.
        layer: Option<String>,
        /// Each supertoken's reading over its tile, with `grain="super"`.
        supertokens: Vec<Py<ClockSupertoken>>,
    }
}

axis_class! {
    /// One supertoken's timestamps, read over its tile: the supertoken and the
    /// bytes back to the one before it.
    ClockSupertoken repr(offset, text, stamps) {
        /// Where the supertoken starts, in the input's units.
        offset: usize,
        /// The supertoken's text, in the input's type.
        text: Py<PyAny>,
        /// The lines with a dated timestamp that start in the tile.
        stamps: u64,
        /// The steps from one of those timestamps to the next that go
        /// forward.
        forward: u64,
        /// The steps that go to the same time.
        same_time: u64,
        /// The steps back: a timestamp earlier than the one before it.
        back: u64,
        /// The average of the steps forward in milliseconds; `None` where no
        /// step goes forward.
        mean_gap_ms: Option<f64>,
    }
}

/// `run`, the reading of the stamps of the lines of `input` that start in its
/// bytes `start..end`, as the class Python reads.
fn clock_span(
    py: Python<'_>,
    input: &AxisInput,
    times: &trex::event_time::EventTimes,
    (start, end): (usize, usize),
    run: &trex::event_time::EventTime,
) -> PyResult<Py<ClockSpan>> {
    // The line, from 1, of the run's stamp numbered `k` from its first, 0.
    let first = times.starts.partition_point(|&s| s < start);
    let line_of = |k: u64| trex::byte_simd::count_byte(&input.bytes[..times.starts[first + k as usize]], b'\n') + 1;
    let ms = |ns: u64| ns as f64 / 1e6;
    let bounds = input.offsets(&[start, end]);
    Py::new(
        py,
        ClockSpan {
            start: bounds[0],
            end: bounds[1],
            stamps: run.stamps,
            forward: run.forward,
            same_time: run.same_time,
            back: run.back,
            mean_gap_ms: run.mean_gap().map(|ns| ns / 1e6),
            gap_variation: run.gap_variation(),
            longest_gap_ms: (run.forward > 0).then(|| ms(run.longest_gap.0)),
            longest_gap_line: (run.forward > 0).then(|| line_of(run.longest_gap.1)),
            largest_back_ms: (run.back > 0).then(|| ms(run.largest_back.0)),
            largest_back_line: (run.back > 0).then(|| line_of(run.largest_back.1)),
            span_seconds: run.span_seconds(),
            per_second: run.per_second(),
        },
    )
}

/// The clock axis: how the timestamps of an input's lines move, in the order
/// in which the input writes them. It counts the steps from one timestamp to
/// the next that go forward, to the same time and back, and gives the average
/// of the steps forward, their variation and the longest, the largest step
/// back, and the timestamps per second from the earliest to the latest. A
/// line's first timestamp counts, and one with no date is counted separately.
/// `spans=N` adds the same counts over each of N equal spans of the input's
/// bytes. The whole
/// input reads the same at every grain; `grain="super"` adds each
/// supertoken's reading over its tile, the supertoken and the bytes back to
/// the one before it. `layer=` names the supertokens read, `"role"` by
/// default, `"line"`, `"sentence"`, `"clause"`, `"paragraph"` or
/// `"document"`, read by the rules `sentence_marks=`, `line_ends=` and
/// `clause_marks=` name; `partition=` gives the caller's own. A `trex.Input`
/// keeps the reading and the role cut's supertokens.
#[pyfunction]
#[pyo3(signature = (text = None, *, path = None, grain = "byte", spans = 0, layer = None, sentence_marks = None, line_ends = None, clause_marks = None, partition = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn clock(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
    grain: &str,
    spans: usize,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
) -> PyResult<ClockReport> {
    use trex::ast::Grain;
    let Some(unit) = Grain::parse(grain) else {
        return Err(PyValueError::new_err(format!("grain takes 'byte', 'token' or 'super', not {grain:?}")));
    };
    let input = AxisInput::read(py, text, path)?;
    let layered = layer_of(unit, layer, sentence_marks, line_ends, clause_marks, partition, &input)?;
    let bytes = &input.bytes[..];
    let now = trex::typed::Clock::current();
    let times = py
        .detach(|| match input.kept() {
            Some(whole) => whole.read().event_times(now),
            None => trex::event_time::EventTimes::read(bytes, now).map(std::sync::Arc::new),
        })
        .map_err(PyValueError::new_err)?;
    let whole = clock_span(py, &input, &times, (0, bytes.len()), &times.whole())?;
    let len = bytes.len() as u128;
    let parts = (0..spans as u128)
        .map(|k| {
            let (start, end) = ((len * k / spans as u128) as usize, (len * (k + 1) / spans as u128) as usize);
            clock_span(py, &input, &times, (start, end), &times.span(start, end))
        })
        .collect::<PyResult<Vec<_>>>()?;
    let mut supertokens = Vec::new();
    if unit == Grain::Super {
        // Each supertoken of the layer with the timestamps of the lines that
        // start in its tile: the role cut or the text layer a `trex.Input`
        // keeps, else read here.
        let units = py.detach(|| match (input.kept(), &layered) {
            (Some(whole), trex::supertoken::UnitLayer::Role) => std::sync::Arc::clone(whole.read().supertokens()),
            (Some(whole), trex::supertoken::UnitLayer::Text(layer)) => std::sync::Arc::clone(whole.read().text_units(*layer)),
            _ => std::sync::Arc::new(layered.units(&lexed(bytes, &trex::ShapeSet::new(), false), bytes)),
        });
        let starts: Vec<usize> = units.iter().map(|u| u.start).collect();
        let tiles = trex::supertoken::tile_spans(&units, bytes.len());
        for ((u, offset), (start, end)) in units.iter().zip(input.offsets(&starts)).zip(tiles) {
            let run = times.span(start, end);
            supertokens.push(Py::new(
                py,
                ClockSupertoken {
                    offset,
                    text: input.piece(py, (u.start, u.end)),
                    stamps: run.stamps,
                    forward: run.forward,
                    same_time: run.same_time,
                    back: run.back,
                    mean_gap_ms: run.mean_gap().map(|ns| ns / 1e6),
                },
            )?);
        }
    }
    Ok(ClockReport {
        length: input.length(),
        stamps: times.instants.len() as u64,
        undated: times.undated,
        whole,
        spans: parts,
        grain: unit.name().to_string(),
        layer: layer_name(unit, &layered),
        supertokens,
        path: input.path,
    })
}

axis_class! {
    /// How a run of positions compares across a set of files.
    SiblingAgreement repr(positions, matching, differing) {
        /// The positions, up to the longest file's.
        positions: u64,
        /// The positions in two files or more.
        in_two_or_more: u64,
        /// Of those, the positions where every file with the position has
        /// the same value.
        matching: u64,
        /// Of those, the positions where the values differ.
        differing: u64,
        /// `matching` as a share of `in_two_or_more`; `None` where no
        /// position is in two files.
        matching_share: Option<f64>,
        /// The positions from the start where every file has the same
        /// value.
        matching_from_start: u64,
        /// The longest run of matching positions.
        longest_run: u64,
    }
}

axis_class! {
    /// One supertoken of the first file of a set, read over its tile: the
    /// supertoken and the bytes back to the one before it.
    SiblingsSupertoken repr(offset, text) {
        /// Where the supertoken starts in the first file, in characters.
        offset: usize,
        /// The supertoken's text.
        text: Py<PyAny>,
        /// The set compared at the significant token positions in the tile,
        /// each token's text its value; the last tile also reads the
        /// positions past the first file's last token.
        tokens: Py<SiblingAgreement>,
        /// The same positions, each token's kind its value.
        kinds: Py<SiblingAgreement>,
    }
}

axis_class! {
    /// The siblings axis over a set of files of one kind: where they match
    /// and where they differ, position by position.
    SiblingsReport repr(siblings) {
        /// The files read, in the order given.
        paths: Vec<String>,
        /// How many files were read.
        siblings: usize,
        /// By byte offset.
        bytes: Py<SiblingAgreement>,
        /// By line number.
        lines: Py<SiblingAgreement>,
        /// By significant token number, each token's text its value.
        tokens: Py<SiblingAgreement>,
        /// By significant token number, each token's kind its value.
        kinds: Py<SiblingAgreement>,
        /// The grain the set was read at: "byte", "token" or "super".
        grain: String,
        /// The layer the supertokens are, with `grain="super"`: `"role"`,
        /// `"line"`, `"sentence"`, `"clause"`, `"paragraph"`, `"document"`,
        /// `"partition"` or `"record"`.
        layer: Option<String>,
        /// At the supertoken grain, each supertoken of the first file over
        /// its tile, in order; empty at the other grains.
        supertokens: Vec<Py<SiblingsSupertoken>>,
    }
}

axis_class! {
    /// One supertoken of the first file of a set read by content, read over
    /// its tile: the supertoken and the bytes back to the one before it.
    PairedSiblingsSupertoken repr(offset, text) {
        /// Where the supertoken starts in the first file, in characters.
        offset: usize,
        /// The supertoken's text.
        text: Py<PyAny>,
        /// The set compared at the lines that start in the tile, each with
        /// the other files' unpaired lines before it; the last tile also
        /// reads the other files' unpaired lines after every pair.
        lines: Py<SiblingAgreement>,
        /// The same at the significant tokens in the tile.
        tokens: Py<SiblingAgreement>,
    }
}

axis_class! {
    /// The siblings axis over a set of files read by content: each file's
    /// lines, significant tokens and supertokens paired with the first
    /// file's, in order and as many as possible, and the set compared at
    /// each kind of unit.
    PairedSiblingsReport repr(siblings, pairing) {
        /// The files read, in the order given.
        paths: Vec<String>,
        /// How many files were read.
        siblings: usize,
        /// How the significant tokens were paired: "top-down", the
        /// supertokens first and the tokens then within each paired piece,
        /// or "exact", over the whole token streams.
        pairing: String,
        /// By line.
        lines: Py<SiblingAgreement>,
        /// By significant token.
        tokens: Py<SiblingAgreement>,
        /// By supertoken.
        supertokens: Py<SiblingAgreement>,
        /// The grain the set was read at: "byte", "token" or "super".
        grain: String,
        /// The layer the supertokens are, with `grain="super"`: `"role"` or
        /// a text layer, `"line"`, `"sentence"`, `"clause"`, `"paragraph"` or
        /// `"document"`, cut from each file alone.
        layer: Option<String>,
        /// At the supertoken grain, each supertoken of the first file over
        /// its tile, in order; empty at the other grains.
        tiles: Vec<Py<PairedSiblingsSupertoken>>,
    }
}

/// `agreement` as the class Python reads.
fn sibling_agreement(py: Python<'_>, agreement: &trex::siblings::Agreement) -> PyResult<Py<SiblingAgreement>> {
    Py::new(
        py,
        SiblingAgreement {
            positions: agreement.positions,
            in_two_or_more: agreement.in_two_or_more,
            matching: agreement.matching,
            differing: agreement.differing,
            matching_share: agreement.matching_share(),
            matching_from_start: agreement.matching_from_start,
            longest_run: agreement.longest_run,
        },
    )
}

/// The siblings axis: compares a set of files of one kind, where they match
/// and where they differ. Each file of `paths` is decoded the way a scan
/// decodes a file, and a file with a NUL byte is refused as binary.
///
/// By position, the default, at each byte offset, line number and significant
/// token number, and by each token's kind, the report counts the positions in
/// two files or more, how many of those match in every file with the position
/// and how many differ, the positions from the start where every file
/// matches, and the longest run of matching positions. The whole set reads
/// the same at every grain; `grain="super"` adds each supertoken of the first
/// file read over its tile, the supertoken and the bytes back to the one
/// before it: its token positions compared by text and by kind, the last tile
/// also reading the positions past the first file's last token.
///
/// With `by="content"`, each file's lines, significant tokens and supertokens
/// are paired with the first file's, in order and as many as possible, two
/// units pairing where their text is the same apart from digits, and a
/// `PairedSiblingsReport` compares the set at each kind of unit: a unit of
/// the first file is a position in every file with a unit paired with it, and
/// an unpaired unit of another file a position of that file alone. The
/// supertokens pair first, and the tokens then within each run of paired
/// supertokens and each stretch between two; `exact=True` pairs the tokens
/// over the whole streams instead, as many as any pairing in order gives.
/// `grain="super"` adds each supertoken of the first file over its tile, its
/// lines and its tokens compared.
///
/// `layer=` names the supertokens read, by default `"line"` for a log,
/// `"sentence"` for prose and `"role"` otherwise, as detection reads the
/// input; or `"role"`,`"line"`,
/// `"sentence"`, `"clause"`, `"paragraph"`, `"document"` or `"record"`, read
/// by the rules `sentence_marks=`, `line_ends=` and `clause_marks=` name;
/// `partition=` gives the caller's own, spans of the first file in
/// characters. By content each file is cut into the layer's units alone, so
/// the layer is the role cut or a text layer there: a partition and the
/// records are units of the first file, compared by position.
#[pyfunction]
#[pyo3(signature = (paths, *, grain = "byte", by = "position", exact = false, layer = None, sentence_marks = None, line_ends = None, clause_marks = None, partition = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn siblings(
    py: Python<'_>,
    paths: Vec<PathBuf>,
    grain: &str,
    by: &str,
    exact: bool,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
) -> PyResult<Py<PyAny>> {
    let Some(unit) = trex::ast::Grain::parse(grain) else {
        return Err(PyValueError::new_err(format!("grain takes 'byte', 'token' or 'super', not {grain:?}")));
    };
    let by_content = match by {
        "position" => false,
        "content" => true,
        _ => return Err(PyValueError::new_err(format!("by takes 'position' or 'content', not {by:?}"))),
    };
    if exact && !by_content {
        return Err(PyValueError::new_err("exact=True pairs by content: give by=\"content\""));
    }
    if paths.len() < 2 {
        return Err(PyValueError::new_err(format!("siblings() compares two files or more; it was given {}", paths.len())));
    }
    let mut texts = Vec::with_capacity(paths.len());
    let mut names = Vec::with_capacity(paths.len());
    for path in paths {
        texts.push(crate::tools::text_at(py, &path, "siblings compares text files")?);
        names.push(path.display().to_string());
    }
    if by_content {
        // Pairing reads each file's own units, so the layer is one cut from
        // each file's bytes: the role cut or a text layer.
        let first = AxisInput { bytes: AxisBytes::Own(texts[0].clone()), path: names.first().cloned(), as_bytes: false };
        let layer = match layer_of(unit, layer, sentence_marks, line_ends, clause_marks, partition, &first)? {
            trex::supertoken::UnitLayer::Role => None,
            trex::supertoken::UnitLayer::Text(layer) => Some(layer),
            _ => {
                return Err(PyValueError::new_err(
                    "by=\"content\" pairs each file's own units, and a partition or a lens's records are units of the first file alone; name a text layer, or compare them by position",
                ));
            }
        };
        let pairing = if exact { trex::siblings::TokenPairing::Exact } else { trex::siblings::TokenPairing::TopDown };
        return Ok(Py::new(py, paired_siblings(py, texts, names, unit, pairing, layer)?)?.into_any());
    }
    // The first file as a file's text: its offsets count characters.
    let first = AxisInput { bytes: AxisBytes::Own(texts.remove(0)), path: names.first().cloned(), as_bytes: false };
    let layered = layer_of(unit, layer, sentence_marks, line_ends, clause_marks, partition, &first)?;
    let read = py.detach(|| {
        let views: Vec<&[u8]> = std::iter::once(&first.bytes[..]).chain(texts.iter().map(Vec::as_slice)).collect();
        trex::siblings::read_layered(&views, unit, &layered)
    });
    let mut supertokens = Vec::with_capacity(read.supertokens.len());
    if !read.supertokens.is_empty() {
        let starts: Vec<usize> = read.supertokens.iter().map(|s| s.unit.start).collect();
        for (s, offset) in read.supertokens.iter().zip(first.offsets(&starts)) {
            supertokens.push(Py::new(
                py,
                SiblingsSupertoken {
                    offset,
                    text: first.piece(py, (s.unit.start, s.unit.end)),
                    tokens: sibling_agreement(py, &s.tokens)?,
                    kinds: sibling_agreement(py, &s.kinds)?,
                },
            )?);
        }
    }
    let report = SiblingsReport {
        paths: names,
        siblings: read.siblings,
        bytes: sibling_agreement(py, &read.bytes)?,
        lines: sibling_agreement(py, &read.lines)?,
        tokens: sibling_agreement(py, &read.tokens)?,
        kinds: sibling_agreement(py, &read.kinds)?,
        grain: unit.name().to_string(),
        layer: layer_name(unit, &layered),
        supertokens,
    };
    Ok(Py::new(py, report)?.into_any())
}

/// The siblings axis by content over `texts`, the files named `names`, read at
/// `unit`, the tokens paired as `pairing` says, each file's supertokens the
/// units of the text layer `layer`, or the role cut's where it is `None`.
fn paired_siblings(
    py: Python<'_>,
    texts: Vec<Vec<u8>>,
    names: Vec<String>,
    unit: trex::ast::Grain,
    pairing: trex::siblings::TokenPairing,
    layer: Option<trex::supertoken::TextLayer>,
) -> PyResult<PairedSiblingsReport> {
    let read = py.detach(|| {
        let views: Vec<&[u8]> = texts.iter().map(Vec::as_slice).collect();
        trex::siblings::read_paired_layered(&views, unit, pairing, layer)
    });
    let mut tiles = Vec::with_capacity(read.tiles.len());
    if let Some(first) = texts.into_iter().next()
        && !read.tiles.is_empty()
    {
        // The first file as a file's text: its offsets count characters.
        let first = AxisInput { bytes: AxisBytes::Own(first), path: names.first().cloned(), as_bytes: false };
        let starts: Vec<usize> = read.tiles.iter().map(|tile| tile.unit.start).collect();
        for (tile, offset) in read.tiles.iter().zip(first.offsets(&starts)) {
            tiles.push(Py::new(
                py,
                PairedSiblingsSupertoken {
                    offset,
                    text: first.piece(py, (tile.unit.start, tile.unit.end)),
                    lines: sibling_agreement(py, &tile.lines)?,
                    tokens: sibling_agreement(py, &tile.tokens)?,
                },
            )?);
        }
    }
    Ok(PairedSiblingsReport {
        paths: names,
        siblings: read.siblings,
        pairing: read.pairing.name().to_string(),
        lines: sibling_agreement(py, &read.lines)?,
        tokens: sibling_agreement(py, &read.tokens)?,
        supertokens: sibling_agreement(py, &read.supertokens)?,
        grain: unit.name().to_string(),
        layer: layer_name(unit, &layer.map_or(trex::supertoken::UnitLayer::Role, trex::supertoken::UnitLayer::Text)),
        tiles,
    })
}

axis_class! {
    /// What a unit holds of the layer below it.
    UnitHolds repr(units, crossing) {
        /// The units of the layer below inside the unit, each starting at or
        /// after its start and ending at or before its end.
        units: usize,
        /// The units of the layer below that start inside the unit and end
        /// past it; a layer that nests in the unit's has none.
        crossing: usize,
        /// The fewest significant tokens one of the units inside holds;
        /// `None` where none is inside.
        fewest: Option<usize>,
        /// The most significant tokens one of them holds; `None` where none
        /// is inside.
        most: Option<usize>,
        /// How many significant tokens one of them holds on average; `None`
        /// where none is inside.
        mean: Option<f64>,
    }
}

axis_class! {
    /// One unit of a layer read against the others: the earlier units it
    /// repeats, the cuts on either side of it, and what it holds of the layer
    /// below.
    UnitRelations repr(index, offset, text, echo, shape) {
        /// The unit's place among the layer's units, from 0.
        index: usize,
        /// Where the unit starts, in the input's units.
        offset: usize,
        /// How many of the input's units it spans.
        length: usize,
        /// The unit's text, in the input's type.
        text: Py<PyAny>,
        /// The nearest earlier unit of its key, by its index; `None` for the
        /// first unit of its key.
        echo: Option<usize>,
        /// How many earlier units are of its key.
        echoes: usize,
        /// The nearest earlier unit whose significant tokens have the shape
        /// classes its own have, in order, by its index; `None` for the first
        /// unit of its shape.
        shape: Option<usize>,
        /// How many earlier units are of its shape.
        shapes: usize,
        /// The seam strength of the cut before it, as `seam` reads it; `None`
        /// for a unit at the input's start, or an empty one at its end.
        seam: Option<f32>,
        /// The binding of the cut after it, in bits, in the pair field over
        /// the layer's units, as `gravity` reads it at the supertoken grain;
        /// `None` at the last unit.
        bound: Option<f32>,
        /// What it holds of the layer below, with `below=`; `None` without.
        holds: Option<Py<UnitHolds>>,
    }
}

axis_class! {
    /// The units reading over one input: each unit of a layer read against
    /// the others.
    UnitsReport repr(path, layer, below, key, echoed, shaped) {
        /// The file read; `None` for a text.
        path: Option<String>,
        /// The input's length in its units.
        length: usize,
        /// The layer read: `"role"`, `"line"`, `"sentence"`, `"clause"`,
        /// `"paragraph"`, `"document"`, `"partition"` or `"record"`.
        layer: String,
        /// The layer whose units each unit holds, with `below=`; `None`
        /// without.
        below: Option<String>,
        /// What two units of one key share: `"text"`, `"folded"` or
        /// `"orbit"`.
        key: String,
        /// The group each token is read under, with `key="orbit"`; `None`
        /// with another key.
        group: Option<String>,
        /// How many units have an earlier unit of their key.
        echoed: usize,
        /// How many units have an earlier unit of their shape.
        shaped: usize,
        /// Every unit, in order.
        units: Vec<Py<UnitRelations>>,
    }
}

/// The units reading: each unit of a layer read against the others. A
/// unit's echo is the nearest earlier unit of its key and how many earlier
/// units are of it: under `key="text"`, the default, its bytes as written;
/// `"folded"`, its bytes case folded; or `"orbit"`, its significant tokens in
/// order, each under `group=`, `"identity"` by default, a group as `echo`
/// takes one. Its shape is the same over its tokens' shape classes. Each unit
/// also carries the seam strength of the cut before it, as `seam` reads it,
/// and the binding of the cut after it in the pair field over the layer's
/// units. `below=` names a layer whose units each unit holds, as `layer=`
/// names one but `"partition"`: the units inside it, those crossing its end,
/// and the fewest, most and mean significant tokens of those inside.
/// `layer=` names the units read, by default `"line"` for a log,
/// `"sentence"` for prose and `"role"` otherwise, as detection reads the
/// input; or `"role"`,`"line"`,
/// `"sentence"`, `"clause"`, `"paragraph"`, `"document"` or `"record"`, read
/// by the rules `sentence_marks=`, `line_ends=` and `clause_marks=` name, each
/// rule given to whichever of the two layers reads by it; `partition=` gives
/// the caller's own units as `(start, end)` spans in the input's units, and
/// `lib=` the declarations the lex reads.
#[pyfunction]
#[pyo3(signature = (text = None, *, path = None, lib = None, layer = None, below = None, key = "text", group = None, sentence_marks = None, line_ends = None, clause_marks = None, partition = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn units(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
    lib: Option<&Bound<'_, PyAny>>,
    layer: Option<&str>,
    below: Option<&str>,
    key: &str,
    group: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    partition: Option<Vec<(usize, usize)>>,
) -> PyResult<UnitsReport> {
    use trex::supertoken::UnitKey;
    let (unit_key, group_name) = match (key, group) {
        ("text", None) => (UnitKey::Text, None),
        ("folded", None) => (UnitKey::Folded, None),
        ("orbit", given) => {
            let (name, g) = group_of(match given {
                Some(name) => name,
                None => "identity",
            })?;
            (UnitKey::Orbit(g), Some(name))
        }
        ("text" | "folded", Some(_)) => {
            return Err(PyValueError::new_err("group= names the group key=\"orbit\" reads each token under; give key=\"orbit\""));
        }
        (other, _) => return Err(PyValueError::new_err(format!("key takes 'text', 'folded' or 'orbit', not {other:?}"))),
    };
    let shapes = crate::shapes_of(lib)?;
    let input = AxisInput::read(py, text, path)?;
    let spans = match partition {
        Some(spans) => {
            let ends: Vec<usize> = spans.iter().flat_map(|&(start, end)| [start, end]).collect();
            let at = input.bytes_at(&ends)?;
            Some(at.chunks(2).map(|pair| (pair[0], pair[1])).collect())
        }
        None => None,
    };
    let (layered, under) = trex::supertoken::UnitLayer::named_with_below(layer, below, sentence_marks, line_ends, clause_marks, spans, &input.bytes)
        .map_err(PyValueError::new_err)?;
    let bytes = &input.bytes[..];
    let (units, relations) = py.detach(|| {
        let toks = lexed(bytes, &shapes, false);
        let units = layered.units(&toks, bytes);
        let lower = under.as_ref().map(|l| l.units(&toks, bytes));
        // The seam field a `trex.Input` keeps, where it keeps one; the
        // strengths are otherwise read at the units' starts alone.
        let kept = input.kept().and_then(|whole| whole.read().kept_seam_field().cloned());
        let relations = trex::supertoken::unit_relations(&units, &toks, bytes, kept.as_deref(), unit_key, lower.as_deref());
        (units, relations)
    });
    let relations = relations.map_err(|refused| match refused {
        trex::spill::Refused::Memory { .. } => pyo3::exceptions::PyMemoryError::new_err(refused.to_string()),
        trex::spill::Refused::Store { .. } => pyo3::exceptions::PyOSError::new_err(refused.to_string()),
    })?;
    let starts: Vec<usize> = units.iter().map(|u| u.start).collect();
    let ends: Vec<usize> = units.iter().map(|u| u.end).collect();
    let (at, to) = (input.offsets(&starts), input.offsets(&ends));
    let mut listed = Vec::with_capacity(units.len());
    for (k, (u, r)) in units.iter().zip(&relations).enumerate() {
        let holds = match r.holds {
            Some(c) => Some(Py::new(
                py,
                UnitHolds {
                    units: c.units,
                    crossing: c.crossing,
                    fewest: c.sizes.map(|s| s.fewest),
                    most: c.sizes.map(|s| s.most),
                    mean: c.sizes.map(|s| s.mean),
                },
            )?),
            None => None,
        };
        listed.push(Py::new(
            py,
            UnitRelations {
                index: k,
                offset: at[k],
                length: to[k] - at[k],
                text: input.piece(py, (u.start, u.end)),
                echo: r.echo.nearest,
                echoes: r.echo.count,
                shape: r.shape.nearest,
                shapes: r.shape.count,
                seam: r.seam,
                bound: r.bound,
                holds,
            },
        )?);
    }
    Ok(UnitsReport {
        length: input.length(),
        layer: layered.name().to_string(),
        below: under.as_ref().map(|l| l.name().to_string()),
        key: key.to_string(),
        group: group_name,
        echoed: relations.iter().filter(|r| r.echo.nearest.is_some()).count(),
        shaped: relations.iter().filter(|r| r.shape.nearest.is_some()).count(),
        units: listed,
        path: input.path,
    })
}

/// Adds the axis functions and their result classes to `m`, the `trex.axes`
/// module.
pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(units, m)?)?;
    m.add_class::<UnitHolds>()?;
    m.add_class::<UnitRelations>()?;
    m.add_class::<UnitsReport>()?;
    m.add_function(wrap_pyfunction!(siblings, m)?)?;
    m.add_class::<SiblingAgreement>()?;
    m.add_class::<SiblingsSupertoken>()?;
    m.add_class::<SiblingsReport>()?;
    m.add_class::<PairedSiblingsSupertoken>()?;
    m.add_class::<PairedSiblingsReport>()?;
    m.add_function(wrap_pyfunction!(clock, m)?)?;
    m.add_class::<ClockSpan>()?;
    m.add_class::<ClockReport>()?;
    m.add_class::<ClockSupertoken>()?;
    m.add_function(wrap_pyfunction!(magnitude, m)?)?;
    m.add_function(wrap_pyfunction!(stress, m)?)?;
    m.add_function(wrap_pyfunction!(flow, m)?)?;
    m.add_function(wrap_pyfunction!(observation, m)?)?;
    m.add_function(wrap_pyfunction!(relation, m)?)?;
    m.add_function(wrap_pyfunction!(spectral, m)?)?;
    m.add_function(wrap_pyfunction!(seam, m)?)?;
    m.add_function(wrap_pyfunction!(memory, m)?)?;
    m.add_function(wrap_pyfunction!(redundancy, m)?)?;
    m.add_function(wrap_pyfunction!(echo, m)?)?;
    m.add_function(wrap_pyfunction!(orbit, m)?)?;
    m.add_function(wrap_pyfunction!(shape, m)?)?;
    m.add_function(wrap_pyfunction!(gravity, m)?)?;
    m.add_function(wrap_pyfunction!(context, m)?)?;
    m.add_class::<MagnitudeFrame>()?;
    m.add_class::<MagnitudeSupertoken>()?;
    m.add_class::<MagnitudeReport>()?;
    m.add_class::<NumberReport>()?;
    m.add_class::<NumberTile>()?;
    m.add_class::<StressFrame>()?;
    m.add_class::<StressReport>()?;
    m.add_class::<StressSupertoken>()?;
    m.add_class::<Indentation>()?;
    m.add_class::<Brackets>()?;
    m.add_class::<Unpaired>()?;
    m.add_class::<FlowFrame>()?;
    m.add_class::<AnalyticFrame>()?;
    m.add_class::<FlowReport>()?;
    m.add_class::<ObservationFrame>()?;
    m.add_class::<ObservationReport>()?;
    m.add_class::<RelationFrame>()?;
    m.add_class::<RelationEdge>()?;
    m.add_class::<RelationChord>()?;
    m.add_class::<RelationReport>()?;
    m.add_class::<ReferenceSupertoken>()?;
    m.add_class::<ReferenceReport>()?;
    m.add_class::<SpectralFrame>()?;
    m.add_class::<SpectralPeriod>()?;
    m.add_class::<TextureRegion>()?;
    m.add_class::<ClassifiedRegion>()?;
    m.add_class::<SpectralReport>()?;
    m.add_class::<SpectralSupertoken>()?;
    m.add_class::<Segment>()?;
    m.add_class::<SeamFrame>()?;
    m.add_class::<Lean>()?;
    m.add_class::<SeamLean>()?;
    m.add_class::<SeamReport>()?;
    m.add_class::<SeamSupertoken>()?;
    m.add_class::<Information>()?;
    m.add_class::<Dependence>()?;
    m.add_class::<MemoryReport>()?;
    m.add_class::<MemorySupertoken>()?;
    m.add_class::<Repeat>()?;
    m.add_class::<RedundancySupertoken>()?;
    m.add_class::<RedundancyReport>()?;
    m.add_class::<EchoFrame>()?;
    m.add_class::<Echo>()?;
    m.add_class::<EchoReport>()?;
    m.add_class::<EchoSupertoken>()?;
    m.add_class::<OrbitToken>()?;
    m.add_class::<OrbitClass>()?;
    m.add_class::<FieldReading>()?;
    m.add_class::<OrbitSupertoken>()?;
    m.add_class::<OrbitReport>()?;
    m.add_class::<ShapeFrame>()?;
    m.add_class::<ShapeRegion>()?;
    m.add_class::<ShapeReport>()?;
    m.add_class::<ShapeSupertoken>()?;
    m.add_class::<GravityFrame>()?;
    m.add_class::<GravityClass>()?;
    m.add_class::<GravityReport>()?;
    m.add_class::<ContextMagnitude>()?;
    m.add_class::<ContextStress>()?;
    m.add_class::<ContextSpectral>()?;
    m.add_class::<ContextEcho>()?;
    m.add_class::<ContextObservation>()?;
    m.add_class::<ContextSeam>()?;
    m.add_class::<ContextFlow>()?;
    m.add_class::<ContextFrame>()?;
    m.add_class::<ContextAlignment>()?;
    m.add_class::<ContextAgreement>()?;
    m.add_class::<ContextReport>()?;
    Ok(())
}

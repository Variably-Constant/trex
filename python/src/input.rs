//! `trex.Input`: a str, bytes, a buffer of bytes or a file, and the readings
//! TREX keeps of it.
//!
//! An operation handed a str or bytes reads it for that one call. A
//! `trex.Input` holds the str or bytes and a lattice, which keeps each reading
//! of them the first operation to need it makes: the lex a scan read, the line
//! feeds by which a window of lines is found. A later operation through the same
//! `Input` reads what is kept. Through an `Input` an operation gives what it
//! gives over the str or bytes the `Input` was made from.
//!
//! `trex.Input.from_file` reads a file once and holds its text, so what the
//! `Input` reads cannot change under the readings kept of it, whatever is
//! written to the file afterwards.
//!
//! A buffer, such as a bytearray, a memoryview or an mmap, and a file mapped
//! by `Input.from_file(path, map=True)` can change between calls, so each
//! call reads their bytes as they are then and drops the readings kept of
//! other bytes, found by the bytes' key. A call reads them with the
//! interpreter's lock kept for the whole read and makes no Python object while
//! it reads, so no Python thread runs and none writes the bytes under it: the
//! scan family reads them in place and copies only what it hands out, and a
//! call that reads its input in many passes, an axis or a detection, takes
//! one copy of them first and reads that with the lock let go.

use std::path::PathBuf;
use std::sync::Arc;

use pyo3::buffer::PyBuffer;
use pyo3::exceptions::{PyOSError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::pybacked::{PyBackedBytes, PyBackedStr};
use pyo3::types::{PyBytes, PyString, PyTuple};

use crate::Input;

/// What lends a kept input its bytes, held for as long as the input is: the
/// str or the bytes it was made from, the text read from a file, a buffer
/// whose bytes can change, or a file mapped in place.
enum Lender {
    Text(PyBackedStr),
    Bytes(PyBackedBytes),
    Read(String),
    /// A buffer of one byte per item, contiguous and in one dimension, such as
    /// a bytearray, a memoryview or an mmap. The view pins the exporter's
    /// memory and length for as long as it is held; what is written to it is
    /// not pinned, so every call reads it through [`Kept::read`].
    Buffer(PyBuffer<u8>),
    /// A file mapped in place by `Input.from_file(path, map=True)`, the map
    /// held by the library's input; read through [`Kept::read`] as a buffer
    /// is, since the file can change under the map.
    Map(trex::lattice::Input<'static>),
}

/// What a `trex.Input` keeps: what lends its bytes, the lattice of the
/// readings made of them, and for an input read from a file the path as it
/// was given.
pub(crate) struct Kept {
    lender: Lender,
    lattice: Arc<trex::lattice::Lattice>,
    path: Option<String>,
}

impl Kept {
    /// Whether every call reads the input as text, a str's or a file's text;
    /// bytes, a buffer and a map are read as bytes.
    pub(crate) fn is_text(&self) -> bool {
        matches!(self.lender, Lender::Text(_) | Lender::Read(_))
    }

    /// The input as every operation reads it, where its bytes cannot change: a
    /// str's or a file's text, or bytes. `None` for a buffer or a map, whose
    /// bytes a call reads through [`Kept::read`] alone.
    pub(crate) fn fixed(&self) -> Option<Input<'_>> {
        match &self.lender {
            Lender::Text(text) => Some(Input::Text(text)),
            Lender::Bytes(bytes) => Some(Input::Bytes(bytes)),
            Lender::Read(text) => Some(Input::Text(text)),
            Lender::Buffer(_) | Lender::Map(_) => None,
        }
    }

    /// `read` over the input as every operation reads it and over the whole
    /// input as the library reads one through the readings kept of it.
    ///
    /// Where the bytes cannot change, `read` runs with the interpreter's lock
    /// let go, as a call over a str or bytes runs. Over a buffer or a map the
    /// lock is kept for the whole of `read`, so no Python thread runs while
    /// the bytes are read, and the readings kept are checked against the
    /// bytes' key first and dropped where the bytes changed since they were
    /// made. `read` cannot hold the interpreter, since nothing that does is
    /// `Send`, and what it hands back borrows nothing from the bytes, so no
    /// Python object is made while they are read.
    pub(crate) fn read<R: Send>(
        &self,
        py: Python<'_>,
        read: impl Send + for<'b> FnOnce(Input<'b>, trex::lattice::Input<'b>) -> R,
    ) -> R {
        let lattice = Arc::clone(&self.lattice);
        match &self.lender {
            Lender::Buffer(view) => lent(view, |bytes| read(Input::Bytes(bytes), trex::lattice::Input::with_checked(bytes, lattice))),
            Lender::Map(map) => {
                let bytes = map.bytes();
                read(Input::Bytes(bytes), trex::lattice::Input::with_checked(bytes, lattice))
            }
            Lender::Text(text) => py.detach(|| read(Input::Text(text), trex::lattice::Input::with(text.as_bytes(), lattice))),
            Lender::Bytes(bytes) => py.detach(|| read(Input::Bytes(bytes), trex::lattice::Input::with(bytes, lattice))),
            Lender::Read(text) => py.detach(|| read(Input::Text(text), trex::lattice::Input::with(text.as_bytes(), lattice))),
        }
    }

    /// `read` as [`Kept::read`] runs it, with the interpreter's lock kept for
    /// the whole of `read` whatever the input: for a call that reads the input
    /// briefly, where letting the lock go would cost more than the read.
    pub(crate) fn lend<R>(
        &self,
        _py: Python<'_>,
        read: impl Send + for<'b> FnOnce(Input<'b>, trex::lattice::Input<'b>) -> R,
    ) -> R {
        let lattice = Arc::clone(&self.lattice);
        match &self.lender {
            Lender::Buffer(view) => lent(view, |bytes| read(Input::Bytes(bytes), trex::lattice::Input::with_checked(bytes, lattice))),
            Lender::Map(map) => {
                let bytes = map.bytes();
                read(Input::Bytes(bytes), trex::lattice::Input::with_checked(bytes, lattice))
            }
            Lender::Text(text) => read(Input::Text(text), trex::lattice::Input::with(text.as_bytes(), lattice)),
            Lender::Bytes(bytes) => read(Input::Bytes(bytes), trex::lattice::Input::with(bytes, lattice)),
            Lender::Read(text) => read(Input::Text(text), trex::lattice::Input::with(text.as_bytes(), lattice)),
        }
    }

    /// How many bytes the input has, as the library reads it: a buffer's
    /// length is pinned while the input keeps it, and a map's is the file's
    /// when it was mapped. Nothing is read, and no reading is kept.
    pub(crate) fn len(&self) -> usize {
        match &self.lender {
            Lender::Text(text) => text.len(),
            Lender::Bytes(bytes) => bytes.len(),
            Lender::Read(text) => text.len(),
            Lender::Buffer(view) => view.len_bytes(),
            Lender::Map(map) => map.bytes().len(),
        }
    }

    /// The input's bytes for a call that reads them in many passes: as held
    /// where they cannot change, else one copy of a buffer's or a map's bytes,
    /// made while `_py` shows the interpreter's lock is held, which the call
    /// then reads as it reads bytes, with the lock let go.
    pub(crate) fn held(&self, _py: Python<'_>) -> Held<'_> {
        match &self.lender {
            Lender::Text(text) => Held::Fixed(Input::Text(text)),
            Lender::Bytes(bytes) => Held::Fixed(Input::Bytes(bytes)),
            Lender::Read(text) => Held::Fixed(Input::Text(text)),
            Lender::Buffer(view) => Held::Copy(lent(view, <[u8]>::to_vec)),
            Lender::Map(map) => Held::Copy(map.bytes().to_vec()),
        }
    }

    /// The whole input as the library reads one through the readings kept of
    /// it, over `bytes`, the bytes [`Kept::held`] gave: checked against the
    /// readings' key where they are a copy, since a buffer or a map may have
    /// changed since the readings were made.
    pub(crate) fn whole<'b>(&self, bytes: &'b [u8], copied: bool) -> trex::lattice::Input<'b> {
        if copied {
            trex::lattice::Input::with_checked(bytes, Arc::clone(&self.lattice))
        } else {
            trex::lattice::Input::with(bytes, Arc::clone(&self.lattice))
        }
    }
}

/// The bytes a call that reads its input in many passes reads: the input's own
/// where they cannot change, or one copy of a buffer's or a map's.
pub(crate) enum Held<'k> {
    /// A str's, bytes' or a file's text, as the input keeps it.
    Fixed(Input<'k>),
    /// One copy of a buffer's or a map's bytes, read as bytes.
    Copy(Vec<u8>),
}

impl Held<'_> {
    /// The bytes as every operation reads them.
    pub(crate) fn input(&self) -> Input<'_> {
        match self {
            Held::Fixed(input) => *input,
            Held::Copy(bytes) => Input::Bytes(bytes),
        }
    }

    /// Whether the bytes are a copy of a buffer's or a map's.
    pub(crate) fn copied(&self) -> bool {
        matches!(self, Held::Copy(_))
    }

    /// The bytes as a vector of their own, for a call that takes one: the
    /// copy itself, or a copy of the input's own.
    pub(crate) fn into_vec(self) -> Vec<u8> {
        match self {
            Held::Fixed(input) => input.bytes().to_vec(),
            Held::Copy(bytes) => bytes,
        }
    }
}

/// `read` over the bytes `view` lends: the one place in the package that makes
/// a slice of a buffer's memory.
///
/// What holds while `read` runs: the view pins the exporter's memory and its
/// length, since an exporter neither frees nor resizes its memory while a view
/// of it is held (a bytearray refuses with `BufferError`); the caller holds the
/// interpreter's lock for the whole of `read`, and `read` takes no Python token
/// and makes no Python object, so no Python thread runs and none writes the
/// bytes; and the readings kept of the bytes are checked against their key on
/// every call. What does not hold: a writer outside Python, native code on
/// another thread or another process writing a shared map, can change the bytes
/// while `read` runs.
fn lent<R>(view: &PyBuffer<u8>, read: impl for<'b> FnOnce(&'b [u8]) -> R) -> R {
    if view.len_bytes() == 0 {
        return read(&[]);
    }
    // SAFETY: the view is a buffer of one byte per item, contiguous and in one
    // dimension (checked when the input was made), so its memory is
    // `len_bytes()` bytes from `buf_ptr()`. The view pins that memory and its
    // length while it is held, which outlives `read`, and no Python thread can
    // write it while `read` runs, as the comment above says.
    let bytes = unsafe { std::slice::from_raw_parts(view.buf_ptr().cast::<u8>().cast_const(), view.len_bytes()) };
    read(bytes)
}

/// A str, bytes, a buffer of bytes or a file's text, and the readings TREX
/// keeps of it.
///
/// `trex.Input(text)` holds `text`, a str or bytes, and copies nothing. Pass
/// it wherever an operation takes a str or bytes: `pattern.scan(held)`,
/// `pattern.group_by(key, held)`, `trex.lines("10..20", held)`. The first
/// operation to need a reading of the input makes it and the `Input` keeps
/// it, so a second scan lexes nothing again and a second window of lines
/// counts none again. Every result is the one the same call gives over the
/// str or bytes the `Input` was made from.
///
/// `trex.Input(buffer)` holds a buffer of one byte per item, contiguous and
/// in one dimension, such as a bytearray, a memoryview of one or an mmap, and
/// copies nothing: every operation reads it as bytes. The buffer stays
/// exported while the `Input` holds it, so a bytearray cannot be resized
/// until the `Input` is closed. What is written to it shows in the next call,
/// which drops the readings kept of the bytes as they were. A call reads it
/// with the interpreter's lock held: the scan family in place, copying what
/// it hands out, and the axes, `detect`, `query`, `templates`, `texture`,
/// `Library.check` and `tokens` from one copy of its bytes, a copy of its
/// length, which they read with the lock let go. A writer outside Python,
/// native code on another thread or another process writing a shared map,
/// is not held off.
///
/// `trex.Input.from_file(path)` reads the file at `path` once and holds its
/// text, which every operation reads as it reads a str. `map=True` maps the
/// file instead, read as a buffer is.
///
/// What is kept counts against the memory limit `trex.set_lattice_memory`
/// sets, shared by every `Input`. A reading dropped to make room is made
/// again by the next operation that needs it.
///
/// `close()` lets go of the str or bytes and of every reading kept; an
/// operation through a closed `Input` raises `ValueError`. An `Input` is a
/// context manager, closed where its `with` block ends.
///
/// A type hint names what the `Input` was made from: `trex.Input[str]` or
/// `trex.Input[bytes]`.
#[pyclass(name = "Input", module = "trex", generic)]
pub(crate) struct KeptInput {
    /// What is kept, until `close` lets it go.
    kept: Option<Arc<Kept>>,
}

#[pymethods]
impl KeptInput {
    #[new]
    fn new(input: &Bound<'_, PyAny>) -> PyResult<KeptInput> {
        let lender = if input.is_instance_of::<PyString>() {
            let text: &Bound<'_, PyString> = input.cast()?;
            Lender::Text(PyBackedStr::try_from(text.clone())?)
        } else if input.is_instance_of::<PyBytes>() {
            let bytes: &Bound<'_, PyBytes> = input.cast()?;
            Lender::Bytes(PyBackedBytes::from(bytes.clone()))
        } else {
            match PyBuffer::<u8>::get(input) {
                Ok(view) => Lender::Buffer(lendable(view)?),
                Err(why) => {
                    return Err(PyTypeError::new_err(format!(
                        "an Input is made from a str, bytes or a buffer of bytes, or read from a file by Input.from_file(path), and was handed {}: {why}",
                        input.get_type().name()?
                    )));
                }
            }
        };
        Ok(KeptInput::holding(lender, None))
    }

    /// The file at `path`, read once: its text, decoded as a scan reads a
    /// file, from the UTF encoding its byte order mark names or from UTF-16
    /// with no mark where it is that, which every operation reads as it reads
    /// a str, in characters. What is written to the file afterwards changes
    /// nothing the input reads.
    ///
    /// Raises `OSError` where the file cannot be read, and `ValueError` where
    /// its text is not UTF-8 once decoded, since a str cannot hold it:
    /// `trex.Input(bytes)` holds a file's bytes as they are.
    ///
    /// `map=True` maps the file in place of reading it, and every operation
    /// reads it as bytes, as it reads `bytes`: positions count bytes. The file
    /// can change under the map, so each call reads the bytes as they are then
    /// and drops the readings kept of other bytes, as over a bytearray. What
    /// another process writes to the file while a call reads it is not held
    /// still.
    #[staticmethod]
    #[pyo3(signature = (path, *, map = false))]
    fn from_file(py: Python<'_>, path: PathBuf, map: bool) -> PyResult<KeptInput> {
        let name = path.display().to_string();
        if map {
            let mapped = py.detach(|| trex::lattice::Input::from_file(&path)).map_err(|e| PyOSError::new_err(format!("{name}: {e}")))?;
            return Ok(KeptInput::holding(Lender::Map(mapped), Some(name)));
        }
        let raw = py.detach(|| std::fs::read(&path)).map_err(|e| PyOSError::new_err(format!("{name}: {e}")))?;
        let text = py.detach(|| String::from_utf8(trex::encoding::decode(raw))).map_err(|e| {
            PyValueError::new_err(format!(
                "{name}: its text is not UTF-8: {e}; trex.Input(bytes) holds a file's bytes as they are"
            ))
        })?;
        Ok(KeptInput::holding(Lender::Read(text), Some(name)))
    }

    /// Let go of the str or bytes and of every reading kept of them. An
    /// operation running through the input on another thread ends with the
    /// bytes it already has; every later one raises `ValueError`. Closing twice is one
    /// close.
    fn close(&mut self) {
        self.kept = None;
    }

    /// Whether `close` has let the input go.
    #[getter]
    fn closed(&self) -> bool {
        self.kept.is_none()
    }

    /// How many bytes the input has as the library reads it: bytes as they
    /// are, and a str's or a file's text as UTF-8. Raises `ValueError` once
    /// the input is closed.
    #[getter]
    fn nbytes(&self) -> PyResult<usize> {
        match self.kept.as_deref() {
            Some(kept) => Ok(kept.len()),
            None => Err(PyValueError::new_err("the Input is closed")),
        }
    }

    /// How many bytes the readings kept of the input take now: 0 until an
    /// operation keeps one, more as operations keep more, and less again
    /// where the memory limit drops some. Raises `ValueError` once the input
    /// is closed.
    #[getter]
    fn kept_nbytes(&self) -> PyResult<usize> {
        match self.kept.as_deref() {
            Some(kept) => Ok(kept.lattice.size()),
            None => Err(PyValueError::new_err("the Input is closed")),
        }
    }

    fn __enter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    #[pyo3(signature = (*_exc))]
    fn __exit__(&mut self, _exc: &Bound<'_, PyTuple>) {
        self.close();
    }

    fn __repr__(&self) -> String {
        let Some(kept) = self.kept.as_deref() else {
            return "Input(closed)".to_string();
        };
        let len = kept.len();
        match (&kept.lender, &kept.path) {
            (Lender::Read(_), Some(path)) => format!("Input(text of {path}, {len} bytes as UTF-8)"),
            (Lender::Text(_) | Lender::Read(_), _) => format!("Input(str of {len} bytes as UTF-8)"),
            (Lender::Bytes(_), _) => format!("Input(bytes of {len} bytes)"),
            (Lender::Buffer(_), _) => format!("Input(buffer of {len} bytes)"),
            (Lender::Map(_), Some(path)) => format!("Input(map of {path}, {len} bytes)"),
            (Lender::Map(_), None) => format!("Input(map of {len} bytes)"),
        }
    }
}

/// `view` where it lends bytes a call can read in place: one byte per item,
/// contiguous and in one dimension. Every other shape is refused before any of
/// its memory is read.
fn lendable(view: PyBuffer<u8>) -> PyResult<PyBuffer<u8>> {
    if view.item_size() != 1 {
        return Err(PyTypeError::new_err(format!(
            "an Input reads a buffer of one byte per item, and this one has {} bytes per item",
            view.item_size()
        )));
    }
    if view.dimensions() != 1 {
        return Err(PyTypeError::new_err(format!(
            "an Input reads a buffer of one dimension, and this one has {}",
            view.dimensions()
        )));
    }
    if !view.is_c_contiguous() {
        return Err(PyTypeError::new_err("an Input reads a contiguous buffer, and this one is strided"));
    }
    Ok(view)
}

impl KeptInput {
    /// An input holding what `lender` lends, with no reading kept yet, read
    /// from the file at `path` where it names one.
    fn holding(lender: Lender, path: Option<String>) -> KeptInput {
        let lattice = Arc::new(trex::lattice::Lattice::new());
        KeptInput { kept: Some(Arc::new(Kept { lender, lattice, path })) }
    }
}

/// What a call was handed to read: a str or bytes, or a `trex.Input`, what it
/// keeps held for the call.
pub(crate) enum Given<'a> {
    Plain(Input<'a>),
    Kept(Arc<Kept>),
}

impl<'a> Given<'a> {
    /// `obj` as an operation's input: a str or bytes read where they are, or
    /// what a `trex.Input` keeps, held until the call ends, so that a `close`
    /// on another thread leaves the call its bytes.
    pub(crate) fn of(obj: &'a Bound<'_, PyAny>) -> PyResult<Self> {
        if obj.is_instance_of::<KeptInput>() {
            let held: &Bound<'_, KeptInput> = obj.cast()?;
            return match &held.try_borrow()?.kept {
                Some(kept) => Ok(Given::Kept(Arc::clone(kept))),
                None => Err(PyValueError::new_err("the Input is closed")),
            };
        }
        if obj.is_instance_of::<PyString>() || obj.is_instance_of::<PyBytes>() {
            return Input::of(obj).map(Given::Plain);
        }
        Err(PyTypeError::new_err("the input must be a str, bytes or a trex.Input"))
    }

    /// The input as every operation reads it, where its bytes cannot change:
    /// a str or bytes handed in, or a `trex.Input` holding one or a file's
    /// text. `None` for a `trex.Input` over a buffer or a map, whose bytes a
    /// call reads through [`Given::read`] alone.
    pub(crate) fn fixed(&self) -> Option<Input<'_>> {
        match self {
            Given::Plain(input) => Some(*input),
            Given::Kept(kept) => kept.fixed(),
        }
    }

    /// The input's bytes for a call that reads them in many passes, as
    /// [`Kept::held`] gives them; a str or bytes handed in as they are.
    pub(crate) fn held(&self, py: Python<'_>) -> Held<'_> {
        match self {
            Given::Plain(input) => Held::Fixed(*input),
            Given::Kept(kept) => kept.held(py),
        }
    }

    /// Whether the input is read as text: a str, or a `trex.Input` holding one
    /// or a file's text.
    pub(crate) fn is_text(&self) -> bool {
        match self {
            Given::Plain(input) => matches!(input, Input::Text(_)),
            Given::Kept(kept) => kept.is_text(),
        }
    }

    /// `read` over the input as every operation reads it, and, for a
    /// `trex.Input`, over the whole input as the library reads one through the
    /// readings kept of it, as [`Kept::read`] runs it. A str or bytes handed
    /// in is read with the interpreter's lock let go.
    pub(crate) fn read<R: Send>(
        &self,
        py: Python<'_>,
        read: impl Send + for<'b> FnOnce(Input<'b>, Option<trex::lattice::Input<'b>>) -> R,
    ) -> R {
        match self {
            Given::Plain(input) => {
                let input = *input;
                py.detach(|| read(input, None))
            }
            Given::Kept(kept) => kept.read(py, |input, whole| read(input, Some(whole))),
        }
    }

    /// `read` as [`Given::read`] runs it, with the interpreter's lock kept for
    /// the whole of `read` whatever the input, as [`Kept::lend`] keeps it.
    pub(crate) fn lend<R>(
        &self,
        py: Python<'_>,
        read: impl Send + for<'b> FnOnce(Input<'b>, Option<trex::lattice::Input<'b>>) -> R,
    ) -> R {
        match self {
            Given::Plain(input) => read(*input, None),
            Given::Kept(kept) => kept.lend(py, |input, whole| read(input, Some(whole))),
        }
    }

    /// What a `trex.Input` keeps, where the call was handed one.
    pub(crate) fn kept(&self) -> Option<&Kept> {
        match self {
            Given::Plain(_) => None,
            Given::Kept(kept) => Some(kept),
        }
    }

}

/// What `obj` keeps where it is a `trex.Input`, held for the call; `None` for
/// anything else.
pub(crate) fn kept_of(obj: &Bound<'_, PyAny>) -> PyResult<Option<Arc<Kept>>> {
    if !obj.is_instance_of::<KeptInput>() {
        return Ok(None);
    }
    match Given::of(obj)? {
        Given::Kept(kept) => Ok(Some(kept)),
        Given::Plain(_) => Ok(None),
    }
}

/// Whether `obj`, an operation's input, is read as text: a str, or a
/// `trex.Input` made from one.
pub(crate) fn reads_as_text(obj: &Bound<'_, PyAny>) -> PyResult<bool> {
    if obj.is_instance_of::<PyString>() {
        return Ok(true);
    }
    if obj.is_instance_of::<KeptInput>() {
        return Ok(Given::of(obj)?.is_text());
    }
    Ok(false)
}

/// Whether `obj` is something an operation reads as its input: a str, bytes
/// or a `trex.Input`.
pub(crate) fn is_an_input(obj: &Bound<'_, PyAny>) -> bool {
    obj.is_instance_of::<PyString>() || obj.is_instance_of::<PyBytes>() || obj.is_instance_of::<KeptInput>()
}

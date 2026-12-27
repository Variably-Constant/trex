//! `Trex.Input`: a text and the readings TREX keeps of it.
//!
//! A cmdlet or a method handed a string reads it for that one call, and a
//! string handed to them again is read through an input of the module's own,
//! as [`crate::remembered`] says. A `Trex.Input` holds the text beside a
//! lattice that keeps each reading of it the first operation to need it makes:
//! the lex a scan read, the line feeds a window of lines is found by. A later
//! operation through the same `Trex.Input` copies nothing and reads what is
//! kept, and it writes what it writes over the string the input was made from.
//!
//! An input made from a string holds the caller's own string object. The
//! first operation that reads the input makes the text as UTF-8, and the input
//! keeps it from then on, so making one copies nothing. An input read from a
//! file, or made of the lines piped in, holds the text it read. An input that
//! maps a file, `New-TrexInput -Map`, holds the map, and every operation reads
//! the file's bytes as they are then, as bytes, its readings checked against
//! the key of those bytes.
//!
//! Where a string is asked for, a `Trex.Input` reads as `Trex.Input of N
//! bytes`. A cmdlet's parameter that reads a string refuses that text: it is
//! the input's name and no text anyone gave, and an input handed to
//! -InputObject by name would otherwise be scanned as its name.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use pwrs::prelude::*;

/// What a `Trex.Input` keeps once an operation reads it: its bytes, and the
/// lattice of the readings made of them.
pub(crate) struct Kept {
    holds: Holds,
    lattice: Arc<trex::lattice::Lattice>,
}

/// The bytes a kept input reads: its text as UTF-8, or a file mapped in place
/// by `New-TrexInput -Map`, which every operation reads as bytes.
enum Holds {
    Text(String),
    Map(trex::lattice::Input<'static>),
}

impl Kept {
    /// What keeps `text`, with no reading kept yet.
    fn of(text: String) -> Arc<Kept> {
        Arc::new(Kept { holds: Holds::Text(text), lattice: Arc::new(trex::lattice::Lattice::new()) })
    }

    /// What keeps the file `map` maps, with no reading kept yet.
    fn of_map(map: trex::lattice::Input<'static>) -> Arc<Kept> {
        Arc::new(Kept { holds: Holds::Map(map), lattice: Arc::new(trex::lattice::Lattice::new()) })
    }

    /// The text, where the input has one; `None` for a map, which every
    /// operation reads as bytes.
    pub(crate) fn text(&self) -> Option<&str> {
        match &self.holds {
            Holds::Text(text) => Some(text),
            Holds::Map(_) => None,
        }
    }

    /// The bytes every operation reads: the text as UTF-8, or the bytes of the
    /// mapped file as they are now.
    pub(crate) fn bytes(&self) -> &[u8] {
        match &self.holds {
            Holds::Text(text) => text.as_bytes(),
            Holds::Map(map) => map.bytes(),
        }
    }

    /// Whether every operation reads the input as bytes, its offsets counting
    /// bytes: a mapped file.
    pub(crate) fn as_bytes(&self) -> bool {
        matches!(self.holds, Holds::Map(_))
    }

    /// The whole input as the library reads one through the readings kept of
    /// it. A mapped file can change under the map, so its readings are checked
    /// against the key of its bytes as they are now, and those of other bytes
    /// dropped.
    pub(crate) fn whole(&self) -> trex::lattice::Input<'_> {
        match &self.holds {
            Holds::Text(text) => trex::lattice::Input::with(text.as_bytes(), Arc::clone(&self.lattice)),
            Holds::Map(map) => trex::lattice::Input::with_checked(map.bytes(), Arc::clone(&self.lattice)),
        }
    }
}

/// What [`Held`] stores as its text's UTF-8 length before the length is counted
/// or the text made: no text takes this many bytes.
const NOT_COUNTED: usize = usize::MAX;

/// The contents of a `Trex.Input`: where its text comes from, and what it keeps
/// once an operation has read it.
pub(crate) struct Held {
    /// The caller's string, for an input made from one; `None` for an input
    /// whose text was made with it.
    string: Option<PsString>,
    /// The caller's string's length in UTF-16 units, the fewest bytes its
    /// text takes as UTF-8, which the bytes reported to the collector count
    /// until the text is made.
    units: usize,
    /// How many bytes the text takes as UTF-8, once counted or made, and
    /// [`NOT_COUNTED`] before.
    utf8: AtomicUsize,
    /// The text and the readings kept of it, made by the first operation that
    /// reads the input; nothing before that, and once the module forgets an
    /// input it made. Two first reads at once may each make the text, and one
    /// of the two is kept.
    kept: trex::lattice::Shared<Arc<Kept>>,
    /// The number the module's table of strings knows this input by, where
    /// the module made it for a string a script handed it again.
    remembered: Option<u64>,
}

impl Held {
    /// What holds `text`, made with it.
    fn of_text(text: String, remembered: Option<u64>) -> Held {
        let utf8 = AtomicUsize::new(text.len());
        let kept = trex::lattice::Shared::new();
        drop(kept.get_or_put(Kept::of(text)));
        Held { string: None, units: 0, utf8, kept, remembered }
    }

    /// What holds the file `map` maps, its length the file's when it was
    /// mapped.
    fn of_map(map: trex::lattice::Input<'static>) -> Held {
        let utf8 = AtomicUsize::new(map.bytes().len());
        let kept = trex::lattice::Shared::new();
        drop(kept.get_or_put(Kept::of_map(map)));
        Held { string: None, units: 0, utf8, kept, remembered: None }
    }

    /// What the input keeps, its text made from the caller's string where no
    /// operation has read the input before.
    ///
    /// # Errors
    ///
    /// The string could not be read, or the module let go of the input it
    /// made.
    pub(crate) fn kept(&self) -> PsResult<Arc<Kept>> {
        if let Some(made) = self.kept.get() {
            return Ok(made);
        }
        let Some(string) = &self.string else {
            return Err(PsError::new(
                ErrorCategory::InvalidOperation,
                "TrexInputForgotten",
                "the module let go of this input to make room, and it has no string from which to make its text",
            )
            .with_exception("System.InvalidOperationException"));
        };
        let made = Kept::of(utf8_of(&string.units()?)?);
        self.count_utf8(made.bytes().len());
        Ok(self.kept.get_or_put(made))
    }

    /// What the input keeps now, where it keeps it: nothing before the first
    /// operation reads it, and nothing once the module forgets it.
    pub(crate) fn kept_now(&self) -> Option<Arc<Kept>> {
        self.kept.get()
    }

    /// Lets go of the text and of every reading kept, for an input the module
    /// made and forgets to make room.
    pub(crate) fn forget(&self) {
        self.kept.put_out();
    }

    /// The number the module's table of strings knows this input by.
    pub(crate) fn remembered(&self) -> Option<u64> {
        self.remembered
    }

    /// How many bytes the input's text takes now: 0 until it is made, and for
    /// a map, whose bytes are the file's pages and not a text the module
    /// keeps.
    pub(crate) fn text_bytes(&self) -> usize {
        self.kept.get().map_or(0, |made| made.text().map_or(0, str::len))
    }

    /// How many bytes the text takes as UTF-8: as counted or made, else
    /// counted once from the caller's string's units.
    ///
    /// # Errors
    ///
    /// The string's units could not be read.
    fn utf8_len(&self) -> PsResult<usize> {
        let counted = self.utf8.load(Ordering::Acquire);
        if counted != NOT_COUNTED {
            return Ok(counted);
        }
        let counted = match &self.string {
            Some(string) => utf8_len_of(&string.units()?),
            None => self.text_bytes(),
        };
        Ok(self.count_utf8(counted))
    }

    /// Notes `len` as the text's UTF-8 length where no length is noted yet:
    /// the length noted, this one or the one a call before it noted.
    fn count_utf8(&self, len: usize) -> usize {
        match self.utf8.compare_exchange(NOT_COUNTED, len, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_not_counted) => len,
            Err(counted) => counted,
        }
    }

    /// How many bytes the text and the readings kept of it take now; until
    /// the text is made, the caller's string's units.
    fn held_bytes(&self) -> usize {
        match self.kept.get() {
            Some(made) => made.text().map_or(0, str::len) + made.lattice.size(),
            None => self.units,
        }
    }

    /// How many bytes the readings kept take now.
    fn readings(&self) -> usize {
        self.kept.get().map_or(0, |made| made.lattice.size())
    }
}

/// How many UTF-16 units are in a run read at once: a run of units all below
/// 0x80 is counted and copied whole, which the compiler does a vector at a
/// time, and any other run a unit at a time.
const RUN: usize = 16;

/// Whether every unit of `run` is below 0x80.
fn ascii_run(run: &[u16]) -> bool {
    run.iter().fold(0u16, |seen, &unit| seen | unit) < 0x80
}

/// The character of the units at `at`, and how many units it takes: a
/// surrogate pair as one character, and an unpaired surrogate as U+FFFD.
fn character_at(units: &[u16], at: usize) -> (char, usize) {
    let unit = units[at];
    let (code, taken) = match unit {
        0xD800..=0xDBFF => match units.get(at + 1) {
            Some(&low) if (0xDC00..=0xDFFF).contains(&low) => {
                (0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00), 2)
            }
            _ => (0xFFFD, 1),
        },
        0xDC00..=0xDFFF => (0xFFFD, 1),
        other => (u32::from(other), 1),
    };
    match char::from_u32(code) {
        Some(character) => (character, taken),
        None => (char::REPLACEMENT_CHARACTER, taken),
    }
}

/// How many bytes `units` take as UTF-8, an unpaired surrogate as the U+FFFD
/// that replaces it in the text made of them.
fn utf8_len_of(units: &[u16]) -> usize {
    let mut bytes = 0;
    let mut at = 0;
    while at < units.len() {
        if let Some(run) = units.get(at..at + RUN)
            && ascii_run(run)
        {
            bytes += RUN;
            at += RUN;
            continue;
        }
        let (character, taken) = character_at(units, at);
        bytes += character.len_utf8();
        at += taken;
    }
    bytes
}

/// Writes the text of `units` after the bytes in `out`, as UTF-8, an
/// unpaired surrogate as U+FFFD, a run of units below 0x80 taken whole. Every
/// byte it writes belongs to a whole character's UTF-8: a byte below 0x80 for
/// a unit below 0x80, and `encode_utf8`'s bytes for the rest.
fn write_utf8(out: &mut Vec<u8>, units: &[u16]) {
    let mut at = 0;
    while at < units.len() {
        if let Some(run) = units.get(at..at + RUN)
            && ascii_run(run)
        {
            out.extend(run.iter().map(|&unit| unit as u8));
            at += RUN;
            continue;
        }
        let (character, taken) = character_at(units, at);
        let mut encoded = [0u8; 4];
        out.extend_from_slice(character.encode_utf8(&mut encoded).as_bytes());
        at += taken;
    }
}

/// The text of `units`, as UTF-8, an unpaired surrogate as U+FFFD, in one
/// allocation of exactly its length: the length is counted first and the
/// text written after, each pass taking a run of units below 0x80 whole.
///
/// # Errors
///
/// The allocator refused the text's room.
pub(crate) fn utf8_of(units: &[u16]) -> PsResult<String> {
    let mut text: Vec<u8> = Vec::new();
    text.try_reserve_exact(utf8_len_of(units))?;
    write_utf8(&mut text, units);
    // SAFETY: write_utf8 writes whole characters' UTF-8 and nothing else.
    Ok(unsafe { String::from_utf8_unchecked(text) })
}

/// A text and the readings TREX keeps of it.
///
/// A pattern's methods and the cmdlets that take -Input read it as the string
/// it was made from, and copy nothing. The first operation to need a reading
/// of the text makes it and the input keeps it, so a second scan lexes
/// nothing again. What is kept counts against the limit
/// Set-TrexLatticeMemory sets, and a reading dropped to make room is made
/// again by the next operation that needs it. `Dispose()` lets go of the text
/// and of every reading kept.
#[psclass(name = "Trex.Input", mode = proxy, native_bytes = TrexInput::held_bytes, implements = ["System.IFormattable"])]
pub struct TrexInput {
    /// How many bytes of text the input has, as UTF-8.
    pub bytes: BytesNow,
    /// How many bytes the readings kept of the text take now: 0 until an
    /// operation keeps one, more as operations keep more, and less again
    /// where the memory limit drops some.
    pub kept: KeptNow,
    #[psfield(skip)]
    held: Arc<Held>,
}

/// How many bytes of text an input has, as UTF-8, counted when the property
/// is read: an input made from a string makes its text when an operation
/// first reads it, and until then the count comes from the string's units.
#[derive(Clone)]
pub struct BytesNow(Arc<Held>);

impl PsTyped for BytesNow {
    const CLR_NAME: &'static str = "long";
    const VALUE_TYPE: bool = true;
}

impl IntoPs for BytesNow {
    fn into_ps(self) -> PsResult<PsObject> {
        (self.0.utf8_len()? as i64).into_ps()
    }
}

/// How many bytes the readings kept of an input take, counted when the
/// property is read and not when the input is made: a property of a proxy
/// class is read from its field each time, and this field is the count's
/// source.
#[derive(Clone)]
pub struct KeptNow(Arc<Held>);

impl PsTyped for KeptNow {
    const CLR_NAME: &'static str = "long";
    const VALUE_TYPE: bool = true;
}

impl IntoPs for KeptNow {
    fn into_ps(self) -> PsResult<PsObject> {
        (self.0.readings() as i64).into_ps()
    }
}

impl TrexInput {
    /// An input holding `held`.
    fn holding(held: Held) -> TrexInput {
        let held = Arc::new(held);
        TrexInput { bytes: BytesNow(Arc::clone(&held)), kept: KeptNow(Arc::clone(&held)), held }
    }

    /// An input holding `text`, read from a file or made of the lines piped
    /// in, with no reading kept yet.
    pub(crate) fn of(text: String) -> TrexInput {
        TrexInput::holding(Held::of_text(text, None))
    }

    /// An input holding the file `map` maps, which every operation reads as
    /// bytes, with no reading kept yet.
    pub(crate) fn of_map(map: trex::lattice::Input<'static>) -> TrexInput {
        TrexInput::holding(Held::of_map(map))
    }

    /// An input holding the caller's own string, whose text the first
    /// operation that reads the input makes.
    ///
    /// # Errors
    ///
    /// The string's units could not be read.
    pub(crate) fn of_string(string: PsString) -> PsResult<TrexInput> {
        let units = string.units()?.len();
        Ok(TrexInput::holding(Held {
            string: Some(string),
            units,
            utf8: AtomicUsize::new(NOT_COUNTED),
            kept: trex::lattice::Shared::new(),
            remembered: None,
        }))
    }

    /// The input the module makes for a string a script handed it again:
    /// it holds `text`, the string's text, and not the string, and the
    /// module's table of strings knows it as `number`.
    pub(crate) fn remembered(text: String, number: u64) -> TrexInput {
        TrexInput::holding(Held::of_text(text, Some(number)))
    }

    /// The input's contents, for the module's table of strings.
    pub(crate) fn held(&self) -> Arc<Held> {
        Arc::clone(&self.held)
    }

    /// What the input keeps, held by the caller for as long as its call
    /// reads it, so that a `Dispose()` on another thread leaves the call its
    /// text.
    ///
    /// # Errors
    ///
    /// The caller's string could not be read.
    pub(crate) fn kept(&self) -> PsResult<Arc<Kept>> {
        self.held.kept()
    }

    /// How many bytes the text and the readings kept of it take, which the
    /// object reports to the garbage collector.
    fn held_bytes(&self) -> usize {
        self.held.held_bytes()
    }

    /// The input as a string names it.
    fn named(&self) -> PsResult<String> {
        Ok(format!("{NAMED_AS}{} bytes", self.held.utf8_len()?))
    }
}

/// How the text a `Trex.Input` reads as begins, before its count of bytes.
const NAMED_AS: &str = "Trex.Input of ";

/// The most UTF-16 units a `Trex.Input`'s name takes: [`NAMED_AS`], a count
/// of twenty digits and ` bytes`.
const NAMED_UNITS: usize = NAMED_AS.len() + 20 + " bytes".len();

#[psmethods]
impl TrexInput {
    /// Holds `text` with the readings TREX keeps of it, as New-TrexInput
    /// does: the caller's own string, its text made by the first operation
    /// that reads the input.
    pub fn new(text: PsString) -> PsResult<Self> {
        TrexInput::of_string(text)
    }

    /// The input as text where a format is asked for: `Trex.Input of N
    /// bytes`, whatever the format.
    #[member = "ToString"]
    pub fn format(&self, _format: Option<String>, _provider: Option<PsObject>) -> PsResult<String> {
        self.named()
    }

    /// The input as text: `Trex.Input of N bytes`.
    #[member = "System.Object.ToString"]
    pub fn show(&self) -> PsResult<String> {
        self.named()
    }
}

/// What `obj` keeps where it is a `Trex.Input`, held for the call; `None`
/// for anything else.
///
/// # Errors
///
/// The input was disposed, or its string could not be read.
pub(crate) fn kept_of(obj: &PsObject) -> PsResult<Option<Arc<Kept>>> {
    if obj.is_null() || obj.type_name()? != "Trex.Input" {
        return Ok(None);
    }
    PsProxy::<TrexInput>::from_ps(obj)?.with(TrexInput::kept)?.map(Some)
}

/// What the `Trex.Input` handed to a cmdlet's -Input keeps, held for the
/// call; `None` where -Input was not given.
///
/// # Errors
///
/// The input was disposed, or its string could not be read.
pub(crate) fn given(input: &Option<PsProxy<TrexInput>>) -> PsResult<Option<Arc<Kept>>> {
    match input {
        Some(held) => held.with(TrexInput::kept)?.map(Some),
        None => Ok(None),
    }
}

/// Refuse `text`, what the string parameter `parameter` was handed, where it
/// is exactly what a `Trex.Input` reads as: the input was handed to a
/// parameter that reads a string, and reading its name would answer for a
/// text nobody gave.
pub(crate) fn refuse_named(parameter: &str, text: &str) -> PsResult<()> {
    if names_an_input(text) {
        return Err(named_refusal(parameter));
    }
    Ok(())
}

/// [`refuse_named`] for a string read as its UTF-16 units, where the caller
/// has them already.
///
/// # Errors
///
/// The units are an input's name.
pub(crate) fn refuse_named_units(parameter: &str, units: &[u16]) -> PsResult<()> {
    if names_an_input_units(units) {
        return Err(named_refusal(parameter));
    }
    Ok(())
}

/// [`refuse_named`] for a string held as the caller's object, read from its
/// units where the runtime keeps them.
///
/// # Errors
///
/// The string is an input's name, or its units could not be read.
pub(crate) fn refuse_named_string(parameter: &str, string: &PsString) -> PsResult<()> {
    if string.is_null() {
        return Ok(());
    }
    refuse_named_units(parameter, &string.units()?)
}

/// The refusal of a `Trex.Input` handed to `parameter`, which reads a string.
fn named_refusal(parameter: &str) -> PsError {
    crate::common::arg_err(
        "TrexInput",
        format!(
            "-{parameter} reads a string and was handed a Trex.Input, which reads there as its name; hand the input to -Input, or pipe it in"
        ),
    )
}

/// Whether `text` is exactly what a `Trex.Input` reads as where a string is
/// asked for.
fn names_an_input(text: &str) -> bool {
    let count = text.strip_prefix(NAMED_AS).and_then(|rest| rest.strip_suffix(" bytes"));
    count.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// [`names_an_input`] read from UTF-16 units, with no text made: [`NAMED_AS`],
/// a count of one to twenty ASCII digits and ` bytes`, each unit the value of
/// the ASCII byte it stands for.
fn names_an_input_units(units: &[u16]) -> bool {
    let (named, ending) = (NAMED_AS.as_bytes(), " bytes".as_bytes());
    if units.len() <= named.len() + ending.len() || units.len() > NAMED_UNITS {
        return false;
    }
    let (head, rest) = units.split_at(named.len());
    let (count, tail) = rest.split_at(rest.len() - ending.len());
    let spells = |got: &[u16], want: &[u8]| got.iter().zip(want).all(|(&unit, &byte)| unit == u16::from(byte));
    spells(head, named) && spells(tail, ending) && count.iter().all(|&unit| (0x30..=0x39).contains(&unit))
}

/// Whether `string` is exactly what a `Trex.Input` reads as, read from its
/// units where the runtime keeps them.
///
/// # Errors
///
/// The string's units could not be read.
fn names_an_input_string(string: &PsString) -> PsResult<bool> {
    if string.is_null() {
        return Ok(false);
    }
    Ok(names_an_input_units(&string.units()?))
}

/// New-TrexInput's refusal of a `Trex.Input` handed where it reads a string,
/// where the input reads as its name.
fn made_once() -> PsError {
    crate::common::arg_err(
        "TrexInput",
        "New-TrexInput reads a string and was handed a Trex.Input, which reads there as its name; an input is made once: hand it to -Input or to a pattern's method as it is",
    )
}

/// Holds a text with the readings TREX keeps of it, for a script that reads
/// one text more than once.
///
/// A cmdlet handed a string reads it anew on the first call, and through an
/// input of the module's own from the second call over the same string. A
/// `Trex.Input` holds the text from the start: the first operation to need a
/// reading of it, such as the lex a scan reads, makes it, and every later
/// operation through the same input reads what is kept. Each writes what it
/// writes over the string. What is kept counts against the limit
/// Set-TrexLatticeMemory sets. `Dispose()` lets go of the text and of every
/// reading kept.
///
/// A string given by position or by -InputObject is held as the caller's own
/// string, and the first operation that reads the input makes its text, so
/// making the input copies nothing.
///
/// -Path and -LiteralPath read one file once and hold its text, decoded as a
/// scan reads a file. Every call through that input reads it as the string
/// the file's text is, also with a regular expression, and a match found
/// through it names no file. What is written to the file afterwards changes
/// nothing the input reads.
///
/// -Map maps the file in place of reading it, and every call through the
/// input reads the file's bytes as they are at that call, as -InputBytes
/// reads an array under -Bytes: Start and Length count bytes, each
/// match's Bytes has the bytes it matched, and text written out reads a
/// byte that is not text as U+FFFD. Edit-TrexText and Protect-TrexText write
/// a map's edited bytes as a byte[], exactly, and a line Get-TrexLine writes
/// has its Bytes; ConvertFrom-TrexText reads the bytes as text for its
/// field values. The readings the input keeps carry the key of the bytes they
/// were made from, so a call after the file changed drops them and makes them
/// again. Nothing holds off what is written to the file while a call reads
/// it, from this process or another.
///
/// Strings piped in are the lines of one input, as Select-TrexMatch reads
/// strings piped to it: each string ends a line, and the one input is written
/// when the pipeline ends. Piping a file's lines in is much slower than
/// `New-TrexInput -Path ./app.log` or `New-TrexInput (Get-Content ./app.log
/// -Raw)`, which take the text whole, because PowerShell hands the lines
/// over one at a time. The joined lines end in a line feed alone, so
/// where the file's lines end in CR LF a match's position is its position in
/// the joined text and not in the file. A file piped in, as Get-Item writes one,
/// is read as -LiteralPath reads it and makes an input of its own. An empty
/// pipe makes no input.
///
/// # Examples
/// $log = New-TrexInput -Path ./app.log
/// (New-TrexPattern '\W \N').FindAll($log).Count
/// (New-TrexPattern '\E:e').FindAll($log) | ForEach-Object { $_.Captures.e }
/// $log.Dispose()
/// $mapped = New-TrexInput -Path ./app.log -Map
/// Select-TrexMatch '\I:ip' -Input $mapped | Select-Object Start, Length, Bytes
#[cmdlet(verb = "New", noun = "TrexInput", alias = "New-TxInput", default_parameter_set = "Piped", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/matching/#new-trexinput", output = ["Trex.Input"])]
#[derive(Default)]
pub struct NewTrexInput {
    /// The text to hold; strings piped in are the lines of one input.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in: a line of the one input the strings piped in make.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// The file whose text is read once and held; wildcards expand, and the
    /// path names one file.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: String,
    /// The file whose text is read once and held, its path as written, as
    /// Get-Item pipes one.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: String,
    /// Maps the file in place of reading it. Every operation then reads the
    /// file's bytes as they are at that call, as -InputBytes reads an array
    /// under -Bytes: Start and Length count bytes, and each match's Bytes has
    /// the bytes it matched.
    #[param(set = ["Path", "LiteralPath"])]
    pub map: bool,
    /// Whether the pipeline feeds the cmdlet, so that a string arriving is a
    /// line of the one input the strings piped in make.
    piped: bool,
    /// The one text the strings piped in make, `None` until the first.
    lines: Option<String>,
}

impl Cmdlet for NewTrexInput {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        self.piped = bool::from_ps(&ps.invocation()?.get("ExpectingInput")?)?;
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        if !self.path.is_empty() {
            return ps.write(self.of_file(ps, &self.path, false)?);
        }
        if !self.literal_path.is_empty() {
            return ps.write(self.of_file(ps, &self.literal_path, true)?);
        }
        if !self.piped {
            if names_an_input_string(&self.input_object)? {
                return Err(made_once());
            }
            return ps.write(TrexInput::of_string(std::mem::take(&mut self.input_object))?);
        }
        // Each string ends a line, where it does not end with a newline of
        // its own. It arrives bound into the cmdlet's one reused buffer.
        if names_an_input(&self.piped_line) {
            // Among the lines of a pipe the refusal ends the pipeline, so
            // that no input is made of the lines without this one.
            return Err(made_once().terminating());
        }
        let lines = self.lines.get_or_insert_default();
        lines.push_str(&self.piped_line);
        if !self.piped_line.ends_with('\n') {
            lines.push('\n');
        }
        Ok(())
    }

    fn end(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        match self.lines.take() {
            Some(text) => ps.write(TrexInput::of(text)),
            None => Ok(()),
        }
    }
}

impl NewTrexInput {
    /// The input of the one file `named` names: its text, or the file mapped
    /// where -Map asks for that.
    ///
    /// # Errors
    ///
    /// As [`text_of_one_file`] and [`map_of_one_file`].
    fn of_file(&self, ps: &Pipeline<'_>, named: &str, literal: bool) -> PsResult<TrexInput> {
        if self.map {
            return Ok(TrexInput::of_map(map_of_one_file(ps, named, literal)?));
        }
        Ok(TrexInput::of(text_of_one_file(ps, named, literal)?))
    }
}

/// New-TrexInput's refusal of the file -Path or -LiteralPath names.
fn path_refused(said: String) -> PsError {
    crate::common::arg_err("TrexInputPath", said)
}

/// The one file `named` names, as a walk with `contents` hands it over.
///
/// # Errors
///
/// `named` names no file, or more than one, as a directory and a wildcard
/// can.
fn one_file(ps: &Pipeline<'_>, named: &str, literal: bool, contents: trex::files::Contents) -> PsResult<trex::files::Source> {
    let paths = [named.to_string()];
    let opts = trex::files::WalkOptions { contents, ..trex::files::WalkOptions::default() };
    let mut walk = crate::matching::files_of(ps, &paths, literal, &opts)?;
    let Some(source) = crate::matching::next_file(ps, &mut walk)? else {
        return Err(path_refused(format!("{named} names no file to read")));
    };
    if crate::matching::next_file(ps, &mut walk)?.is_some() {
        return Err(path_refused(format!(
            "{named} names more than one file, and an input holds one file's text; name one file, or make an input of each"
        )));
    }
    Ok(source)
}

/// The text of the one file `named` names, read once and decoded as a scan
/// reads a file.
///
/// # Errors
///
/// `named` names no file, or more than one, as a directory and a wildcard
/// can, or its file holds a NUL byte and is not text.
fn text_of_one_file(ps: &Pipeline<'_>, named: &str, literal: bool) -> PsResult<String> {
    let source = one_file(ps, named, literal, trex::files::Contents::Text)?;
    match crate::matching::read_text(&source)? {
        Some(text) => Ok(text),
        None => Err(path_refused(format!("{} holds a NUL byte and is binary; -Map reads its bytes", source.name()))),
    }
}

/// The one file `named` names, mapped in place: every operation reads its
/// bytes as they are at that call.
///
/// # Errors
///
/// `named` names no file, or more than one, or a member of an archive or the
/// standard input, neither of which has a file of its own to map; or the file
/// cannot be mapped.
fn map_of_one_file(ps: &Pipeline<'_>, named: &str, literal: bool) -> PsResult<trex::lattice::Input<'static>> {
    let source = one_file(ps, named, literal, trex::files::Contents::Stored)?;
    let path = match &source {
        trex::files::Source::File(path) => path,
        trex::files::Source::Member { .. } => {
            return Err(path_refused(format!(
                "{} is a member of an archive, and -Map maps a file of its own; read it without -Map",
                source.name()
            )));
        }
        trex::files::Source::Stdin => {
            return Err(path_refused(
                "- is the standard input, and -Map maps a file of its own; read it without -Map".to_string(),
            ));
        }
    };
    trex::lattice::Input::from_file(path).map_err(|e| crate::common::read_io_err(&source.name(), &e))
}

#[cfg(test)]
mod tests {
    use super::{NAMED_UNITS, RUN, names_an_input, names_an_input_units, utf8_len_of, utf8_of};

    /// UTF-16 texts around the runs the text is read in: ASCII shorter and
    /// longer than a run, two- and three-byte characters, a surrogate pair at
    /// each position across a run's edge, and unpaired surrogates first, last
    /// and alone.
    fn cases() -> Vec<Vec<u16>> {
        let mut cases: Vec<Vec<u16>> = vec![
            Vec::new(),
            "a".encode_utf16().collect(),
            "plain text longer than one run of units, and then some".encode_utf16().collect(),
            "caf\u{e9} \u{2014} na\u{ef}ve r\u{e9}sum\u{e9}".encode_utf16().collect(),
            "clef \u{1D11E} ok".encode_utf16().collect(),
            vec![0xD800],
            vec![0xDC00, 0x61],
            vec![0x61, 0xD800, 0x62],
        ];
        for place in 0..(3 * RUN) {
            let mut units = vec![0x61u16; 3 * RUN];
            units.splice(place..place, [0xD834, 0xDD1E]);
            cases.push(units);
        }
        cases.push(std::iter::repeat_n(0x61u16, RUN - 1).chain([0xD834]).collect());
        cases.push(std::iter::repeat_n(0x61u16, RUN).chain([0xDD1E]).chain(std::iter::repeat_n(0x61u16, RUN)).collect());
        cases
    }

    #[test]
    fn the_text_made_of_units_is_their_lossy_decoding_and_its_length_is_counted_first() {
        for units in cases() {
            let want = String::from_utf16_lossy(&units);
            match utf8_of(&units) {
                Ok(got) => assert_eq!(got, want, "{units:x?}"),
                Err(e) => panic!("{units:x?}: {e}"),
            }
            assert_eq!(utf8_len_of(&units), want.len(), "{units:x?}");
        }
    }

    #[test]
    fn an_input_s_name_read_from_units_is_the_name_read_from_text() {
        let twenty = "9".repeat(20);
        let texts = [
            "Trex.Input of 0 bytes".to_string(),
            "Trex.Input of 1048576 bytes".to_string(),
            format!("Trex.Input of {twenty} bytes"),
            "Trex.Input of  bytes".to_string(),
            "Trex.Input of 12 byte".to_string(),
            "Trex.Input of 12 bytes ".to_string(),
            " Trex.Input of 12 bytes".to_string(),
            "trex.Input of 12 bytes".to_string(),
            "Trex.Input of 1x2 bytes".to_string(),
            "Trex.Input of \u{0661}\u{0662} bytes".to_string(),
            "Trex.Input of ".to_string(),
            String::new(),
            "a line of a log, not a name".to_string(),
        ];
        for text in &texts {
            let units: Vec<u16> = text.encode_utf16().collect();
            assert_eq!(names_an_input_units(&units), names_an_input(text), "{text:?}");
        }
        let too_long: Vec<u16> = format!("Trex.Input of 9{twenty} bytes").encode_utf16().collect();
        assert!(too_long.len() > NAMED_UNITS);
        assert!(!names_an_input_units(&too_long), "a count of more than twenty digits names no input");
    }
}

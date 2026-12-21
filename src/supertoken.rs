//! The supertoken tower: a grammar-free unit one level above the token.
//!
//! A supertoken collapses a run of tokens - a clause, a statement, a line -
//! into a single unit tagged by a structural [`Role`]. The role is read from
//! punctuation, bracket shape, and token classes, never from a language's
//! keywords, so `x = 1`, `let x = 1`, and `x: 1` all read as bindings and
//! `foo(a)` reads as a call whatever the language. It is the layer above
//! [`crate::token`] and below a grammar, built from the same signals the
//! property axes use (the bracket stack for depth, the call / assignment /
//! key-value / list shapes for role), so one pass reads code, config, prose,
//! and logs with no per-format parser.
//!
//! `meaning carries, surface does not`: two lines that differ only in their
//! identifiers but share a role and a depth are the same supertoken.

use std::borrow::Cow;

use crate::custom::ShapeSet;
use crate::filled::Slots;
use crate::lexer::{LexScratch, Profile, Standard, lex};
use crate::spill::{Bytes, Placement, Refused, SpillError, Store, Writer};
use crate::token::{Token, TokenKind};

/// The grammar-free structural role of a supertoken.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    /// A word run ending just before an opening bracket: a call or application.
    Call,
    /// Contains a lone `=` (not `==`, `<=`, `=>`): a binding.
    Assign,
    /// A word at the head followed by `:`: a key/value entry.
    KeyValue,
    /// Two or more commas: a comma-separated list.
    List,
    /// Dominated by number tokens.
    Numeric,
    /// Anything else - a plain word/text run, such as a prose clause.
    Plain,
    /// A run of sample frames every one of which is within the silence floor
    /// of zero, for at least the shortest silence ([`crate::samples`]).
    Silence,
    /// A run of sample frames every one of which is at the form's extreme,
    /// two frames or more.
    Clip,
    /// A run of sample frames all holding the same bytes, two frames or
    /// more.
    Steady,
    /// A run of sample frames that is none of the three.
    Moving,
    /// One cycle of a sample stream's frame mean, from one upward crossing
    /// of zero to the next, in the waves layer ([`crate::samples::waves`]).
    Wave,
    /// A row of pixels of one color, in the pixel partition
    /// ([`crate::pixels`]).
    Blank,
    /// A run of two or more pixels of one color inside a row.
    Flat,
    /// A run of pixels inside a row that is neither.
    Textured,
    /// One row of pixels, in the rows layer.
    Row,
    /// The 3x3 superpixel around a pixel: a unit computed at the pixel,
    /// never stored, whose fold a body on `@super:patch` reads.
    Patch,
    /// A basic block that opens a function: a call target, a prologue, or
    /// the first instruction after fill, in the instruction partition
    /// ([`crate::instructions`]).
    Entry,
    /// A basic block inside a function that neither opens it nor returns.
    Body,
    /// A basic block ending in a return.
    Exit,
    /// A block of fill between functions: no-ops and traps.
    Pad,
    /// A block of bytes that decode as no instruction.
    Data,
    /// A function, from one entry to the next, in the functions layer.
    Function,
    /// A frame-pointer prologue, in the prologues layer.
    Prologue,
    /// One cell of a database row, in the cells layer of the rows cut
    /// ([`crate::rows`]): its head token and, for a text cell, the text's
    /// tokens after it.
    Cell,
    /// One leaf page of a table's b-tree, in the pages layer: the rows read
    /// from it, or the rows recovered from it.
    Page,
    /// One interior page of a table's b-tree with every page below it, in
    /// the subtrees layer.
    Subtree,
    /// The entries of an index sharing one key, in the keys layer of an index
    /// member.
    Key,
    /// A row recovered from free space, in the rows partition.
    Deleted,
    /// An index entry whose row the table does not hold, in the rows
    /// partition.
    Orphan,
    /// One measure of an event stream, a bar under the time signature in
    /// force, in the events partition ([`crate::events`]); named `measure`
    /// since the library's `bar` is the unit of pressure.
    Measure,
    /// One beat of a measure, in the beats layer.
    Beat,
    /// The notes struck at one tick, two or more, in the chords layer.
    Chord,
    /// A note struck, folding to its release, in the notes layer.
    Note,
    /// A member of a JSON object, its name with its value, in the members
    /// layer of the json cut ([`crate::json`]).
    Member,
    /// A JSON object: the root of a JSON text in the partition, any other in
    /// the objects layer.
    Object,
    /// A JSON array: the root of a JSON text in the partition, any other in
    /// the arrays layer.
    Array,
    /// One record of a JSON Lines file, a line's value, in the partition.
    Record,
    /// A reference to an entity kept as written, in the references layer of
    /// the xml cut ([`crate::xml`]).
    Reference,
    /// A vertex record of a mesh: an STL's corner, a PLY `vertex` record, a
    /// GLB's `POSITION` element, in the mesh cut ([`crate::mesh`]).
    Vertex,
    /// A face record of a mesh: an STL's facet, a PLY `face` record, a GLB's
    /// triangle.
    Face,
    /// A record of a PLY element that is neither `vertex` nor `face`.
    Element,
}

impl Role {
    /// A small dense code, for hashing the role into a context key.
    #[must_use]
    pub fn code(self) -> u32 {
        match self {
            Role::Call => 1,
            Role::Assign => 2,
            Role::KeyValue => 3,
            Role::List => 4,
            Role::Numeric => 5,
            Role::Plain => 6,
            Role::Silence => 7,
            Role::Clip => 8,
            Role::Steady => 9,
            Role::Moving => 10,
            Role::Wave => 11,
            Role::Blank => 12,
            Role::Flat => 13,
            Role::Textured => 14,
            Role::Row => 15,
            Role::Patch => 16,
            Role::Entry => 17,
            Role::Body => 18,
            Role::Exit => 19,
            Role::Pad => 20,
            Role::Data => 21,
            Role::Function => 22,
            Role::Prologue => 23,
            Role::Cell => 24,
            Role::Page => 25,
            Role::Subtree => 26,
            Role::Key => 27,
            Role::Deleted => 28,
            Role::Orphan => 29,
            Role::Measure => 30,
            Role::Beat => 31,
            Role::Chord => 32,
            Role::Note => 33,
            Role::Member => 34,
            Role::Object => 35,
            Role::Array => 36,
            Role::Record => 37,
            Role::Reference => 38,
            Role::Vertex => 39,
            Role::Face => 40,
            Role::Element => 41,
        }
    }

    /// Every role, in the order a listing gives them.
    pub const ALL: [Role; 41] = [
        Role::Call,
        Role::Assign,
        Role::KeyValue,
        Role::List,
        Role::Numeric,
        Role::Plain,
        Role::Silence,
        Role::Clip,
        Role::Steady,
        Role::Moving,
        Role::Wave,
        Role::Blank,
        Role::Flat,
        Role::Textured,
        Role::Row,
        Role::Patch,
        Role::Entry,
        Role::Body,
        Role::Exit,
        Role::Pad,
        Role::Data,
        Role::Function,
        Role::Prologue,
        Role::Cell,
        Role::Page,
        Role::Subtree,
        Role::Key,
        Role::Deleted,
        Role::Orphan,
        Role::Measure,
        Role::Beat,
        Role::Chord,
        Role::Note,
        Role::Member,
        Role::Object,
        Role::Array,
        Role::Record,
        Role::Reference,
        Role::Vertex,
        Role::Face,
        Role::Element,
    ];

    /// Whether the role is one of the samples cut's: a run of sample frames
    /// or a wave, rather than a unit of text tokens.
    #[must_use]
    pub fn is_audio(self) -> bool {
        matches!(self, Role::Silence | Role::Clip | Role::Steady | Role::Moving | Role::Wave)
    }

    /// Whether the role is one of the pixels cut's: a run or a row of pixels,
    /// or the superpixel around one.
    #[must_use]
    pub fn is_image(self) -> bool {
        matches!(self, Role::Blank | Role::Flat | Role::Textured | Role::Row | Role::Patch)
    }

    /// Whether the role is one of the instructions cut's: a basic block, a
    /// function or a prologue.
    #[must_use]
    pub fn is_code(self) -> bool {
        matches!(self, Role::Entry | Role::Body | Role::Exit | Role::Pad | Role::Data | Role::Function | Role::Prologue)
    }

    /// Whether the role is one the rows cut alone makes: a cell, a page, a
    /// subtree, a key, a deleted row or an orphan. A row is the rows cut's
    /// and the pixels cut's both.
    #[must_use]
    pub fn is_rows(self) -> bool {
        matches!(self, Role::Cell | Role::Page | Role::Subtree | Role::Key | Role::Deleted | Role::Orphan)
    }

    /// Whether the role is one of the events cut's: a measure, a beat, a
    /// chord or a note.
    #[must_use]
    pub fn is_music(self) -> bool {
        matches!(self, Role::Measure | Role::Beat | Role::Chord | Role::Note)
    }

    /// Whether the role is one of the json cut's: a member, an object, an
    /// array or a record.
    #[must_use]
    pub fn is_json(self) -> bool {
        matches!(self, Role::Member | Role::Object | Role::Array | Role::Record)
    }

    /// Whether the role is one of the mesh cut's: a vertex, a face or a PLY
    /// element's record, whose fields a body names by the file's own names.
    #[must_use]
    pub fn is_mesh(self) -> bool {
        matches!(self, Role::Vertex | Role::Face | Role::Element)
    }

    /// The fields a body on `@super:ROLE{...}` reads of a unit of this role,
    /// the first being what a clause with no field name reads; empty for a
    /// text role, whose units carry no fold. A row's fields are an image
    /// row's and a database row's together, the reading saying which it is;
    /// a database row also takes the name of any index on its table, its
    /// rank in that index.
    #[must_use]
    pub fn fields(self) -> &'static [crate::ast::UnitField] {
        use crate::ast::UnitField as F;
        match self {
            Role::Silence | Role::Clip | Role::Steady | Role::Moving => &[F::Len],
            Role::Wave => &[F::Period, F::Len, F::Peak, F::Rms, F::Fit],
            Role::Blank | Role::Flat | Role::Textured => &[F::Len, F::Flatness, F::Activity, F::Current],
            Role::Row => &[F::Len, F::Flatness, F::Activity, F::Current, F::Rowid, F::Cells, F::Bytes, F::Page],
            Role::Patch => &[F::Range, F::Mean, F::Min, F::Max, F::Grad, F::Dir, F::Flat],
            Role::Entry | Role::Body | Role::Exit | Role::Pad | Role::Data | Role::Function | Role::Prologue => {
                &[F::Len, F::Bytes, F::Calls, F::Branches, F::Frame]
            }
            Role::Cell => &[F::Len, F::Rowid, F::Bytes],
            Role::Deleted | Role::Orphan => &[F::Len, F::Rowid, F::Cells, F::Bytes, F::Page],
            Role::Page => &[F::Len, F::Rows, F::Cells, F::Bytes, F::Free, F::Freeblocks, F::Fragmented, F::Page],
            Role::Subtree => &[F::Len, F::Rows, F::Pages, F::Depth, F::Cells, F::Bytes, F::Page],
            Role::Key => &[F::Len, F::Entries, F::Bytes],
            Role::Measure => &[F::Events, F::Number, F::Numerator, F::Denominator, F::Tempo, F::Bpm, F::Notes, F::Ticks, F::Seconds, F::Tick, F::Time, F::Track, F::Len],
            Role::Beat => &[F::Events, F::Number, F::Measure, F::Notes, F::Ticks, F::Seconds, F::Tick, F::Time, F::Len],
            Role::Chord => &[F::Notes, F::Low, F::High, F::Span, F::Tick, F::Time, F::Track, F::Len],
            Role::Note => &[F::Pitch, F::Velocity, F::Duration, F::Seconds, F::Channel, F::Track, F::Tick, F::Time, F::Len],
            Role::Object => &[F::Len, F::Keys, F::Depth, F::Bytes, F::Tail],
            Role::Array => &[F::Len, F::Depth, F::Bytes, F::Tail],
            Role::Member => &[F::Len, F::Depth, F::Bytes, F::Tail],
            Role::Record => &[F::Len, F::Line, F::Keys, F::Depth, F::Bytes, F::Tail],
            Role::Reference => &[F::Replaced, F::Depth, F::Bytes, F::Tail],
            // A mesh unit's own fields, `x`, `nz`, `index`, `corners` and a
            // PLY record's property names, are named by the file, so a body
            // names them as written; its bytes are a field of every unit.
            Role::Vertex | Role::Face | Role::Element => &[F::Bytes],
            Role::Call | Role::Assign | Role::KeyValue | Role::List | Role::Numeric | Role::Plain => &[],
        }
    }

    /// The role a name denotes, or `None` when it names none.
    ///
    /// The inverse of [`Role::label`], so a pattern spells a role the same way
    /// a readout prints it.
    #[must_use]
    pub fn parse(name: &str) -> Option<Role> {
        Some(match name {
            "call" => Role::Call,
            "assign" => Role::Assign,
            "kv" => Role::KeyValue,
            "list" => Role::List,
            "numeric" => Role::Numeric,
            "plain" => Role::Plain,
            "silence" => Role::Silence,
            "clip" => Role::Clip,
            "steady" => Role::Steady,
            "moving" => Role::Moving,
            "wave" => Role::Wave,
            "blank" => Role::Blank,
            "flat" => Role::Flat,
            "textured" => Role::Textured,
            "row" => Role::Row,
            "patch" => Role::Patch,
            "entry" => Role::Entry,
            "body" => Role::Body,
            "exit" => Role::Exit,
            "pad" => Role::Pad,
            "data" => Role::Data,
            "function" => Role::Function,
            "prologue" => Role::Prologue,
            "cell" => Role::Cell,
            "page" => Role::Page,
            "subtree" => Role::Subtree,
            "key" => Role::Key,
            "deleted" => Role::Deleted,
            "orphan" => Role::Orphan,
            "measure" => Role::Measure,
            "beat" => Role::Beat,
            "chord" => Role::Chord,
            "note" => Role::Note,
            "member" => Role::Member,
            "object" => Role::Object,
            "array" => Role::Array,
            "record" => Role::Record,
            "reference" => Role::Reference,
            "vertex" => Role::Vertex,
            "face" => Role::Face,
            "element" => Role::Element,
            _ => return None,
        })
    }

    /// The short name a readout prints for this role.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Role::Call => "call",
            Role::Assign => "assign",
            Role::KeyValue => "kv",
            Role::List => "list",
            Role::Numeric => "numeric",
            Role::Plain => "plain",
            Role::Silence => "silence",
            Role::Clip => "clip",
            Role::Steady => "steady",
            Role::Moving => "moving",
            Role::Wave => "wave",
            Role::Blank => "blank",
            Role::Flat => "flat",
            Role::Textured => "textured",
            Role::Row => "row",
            Role::Patch => "patch",
            Role::Entry => "entry",
            Role::Body => "body",
            Role::Exit => "exit",
            Role::Pad => "pad",
            Role::Data => "data",
            Role::Function => "function",
            Role::Prologue => "prologue",
            Role::Cell => "cell",
            Role::Page => "page",
            Role::Subtree => "subtree",
            Role::Key => "key",
            Role::Deleted => "deleted",
            Role::Orphan => "orphan",
            Role::Measure => "measure",
            Role::Beat => "beat",
            Role::Chord => "chord",
            Role::Note => "note",
            Role::Member => "member",
            Role::Object => "object",
            Role::Array => "array",
            Role::Record => "record",
            Role::Reference => "reference",
            Role::Vertex => "vertex",
            Role::Face => "face",
            Role::Element => "element",
        }
    }
}

/// What a unit's tokens fold to, by the cut that made the unit: the monoid
/// over its tokens, read one grain up. It is a view of one fold record: it
/// borrows the record and the texts and the path the record names, and
/// copies none of them. [`Folds::get`] makes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UnitFold<'a> {
    /// A unit of text tokens, which carries nothing beyond its span.
    None,
    /// A run or a row of pixels: how many, how many repeat their west, their
    /// magnitudes summed, their flow votes ([`crate::raster::Fold`]).
    Pixels(&'a crate::raster::Fold),
    /// One cycle of a sample stream ([`crate::samples::WaveFold`]).
    Wave(&'a crate::samples::WaveFold),
    /// A basic block, a function or a prologue: its instructions, bytes,
    /// calls, branches and stack bytes ([`crate::instructions::CodeFold`]).
    Code(&'a crate::instructions::CodeFold),
    /// A cell, a row, a page, a subtree or a key of a database member
    /// ([`crate::rows::Fold`]).
    Rows(crate::rows::Fold<'a>),
    /// A measure, a beat, a chord or a note of an event stream
    /// ([`crate::events::Fold`]).
    Events(crate::events::Fold),
    /// An object, an array, a member or a record of a JSON text
    /// ([`crate::json::Fold`]).
    Json(crate::json::Fold<'a>),
    /// An element or an attribute of an XML document ([`crate::xml::Fold`]).
    Xml(crate::xml::Fold<'a>),
    /// A mapping, a sequence, an entry or a document of a YAML stream
    /// ([`crate::yaml::Fold`]).
    Yaml(crate::yaml::Fold<'a>),
    /// A vertex, a face or a PLY element's record of a mesh
    /// ([`crate::mesh::Fold`]).
    Mesh(crate::mesh::Fold<'a>),
    /// The data set, an element, a sequence or an item of a DICOM file
    /// ([`crate::dicom::Fold`]).
    Dicom(crate::dicom::Fold<'a>),
}

/// The folds of a partition or of a layer, one for each unit. Each cut keeps
/// them as records whose fields have fixed places in memory, so a store can
/// keep them in memory or in a spill file. The texts and the paths the
/// records name come with them.
#[derive(Clone, Debug, Default)]
pub enum Folds {
    /// No fold: each unit carries nothing beyond its span.
    #[default]
    None,
    Pixels(Store<crate::raster::Fold>),
    Wave(Store<crate::samples::WaveFold>),
    Code(Store<crate::instructions::CodeFold>),
    Rows(crate::rows::Folds),
    Events(crate::events::Folds),
    Json(crate::json::Folds),
    Xml(crate::xml::Folds),
    Yaml(crate::yaml::Folds),
    Mesh(crate::mesh::Folds),
    Dicom(crate::dicom::Folds),
}

impl Folds {
    /// How many folds there are: one for each unit, or none.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Folds::None => 0,
            Folds::Pixels(store) => store.len(),
            Folds::Wave(store) => store.len(),
            Folds::Code(store) => store.len(),
            Folds::Rows(folds) => folds.len(),
            Folds::Events(folds) => folds.len(),
            Folds::Json(folds) => folds.len(),
            Folds::Xml(folds) => folds.len(),
            Folds::Yaml(folds) => folds.len(),
            Folds::Mesh(folds) => folds.len(),
            Folds::Dicom(folds) => folds.len(),
        }
    }

    /// Whether there is no fold.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The fold of unit `k`, with its texts read from `bytes`, which must be
    /// the bytes the cut read. `None` past the last fold.
    #[must_use]
    pub fn get<'a>(&'a self, k: usize, bytes: &'a [u8]) -> Option<UnitFold<'a>> {
        Some(match self {
            Folds::None => return None,
            Folds::Pixels(store) => UnitFold::Pixels(store.get(k)?),
            Folds::Wave(store) => UnitFold::Wave(store.get(k)?),
            Folds::Code(store) => UnitFold::Code(store.get(k)?),
            Folds::Rows(folds) => UnitFold::Rows(folds.get(k)?),
            Folds::Events(folds) => UnitFold::Events(folds.get(k)?),
            Folds::Json(folds) => UnitFold::Json(folds.get(k, bytes)?),
            Folds::Xml(folds) => UnitFold::Xml(folds.get(k, bytes)?),
            Folds::Yaml(folds) => UnitFold::Yaml(folds.get(k, bytes)?),
            Folds::Mesh(folds) => UnitFold::Mesh(folds.get(k, bytes)?),
            Folds::Dicom(folds) => UnitFold::Dicom(folds.get(k)?),
        })
    }

    /// Every fold in order, with its texts read from `bytes`.
    pub fn iter<'a>(&'a self, bytes: &'a [u8]) -> impl Iterator<Item = UnitFold<'a>> + 'a {
        (0..self.len()).map(move |k| self.get(k, bytes).expect("a fold for each index below the count"))
    }
}

/// Where a text that a fold names is kept. A text the input holds byte for
/// byte is a span of the bytes the cut read. Any other text, such as a name
/// with its escapes undone, is a span of the cut's text table. Its fields
/// have fixed places in memory, so a fold record can hold it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Text {
    /// Where the text starts, in the bytes or in the table.
    pub(crate) start: u64,
    /// How many bytes it takes.
    pub(crate) len: u64,
    /// Where it is: [`Text::NONE`], [`Text::BYTES`] or [`Text::TABLE`].
    pub(crate) from: u8,
}

impl Default for Text {
    /// No text.
    fn default() -> Text {
        Text { start: 0, len: 0, from: Text::NONE }
    }
}

impl Text {
    /// No text.
    pub(crate) const NONE: u8 = 0;
    /// A span of the bytes the cut read.
    pub(crate) const BYTES: u8 = 1;
    /// A span of the text table.
    pub(crate) const TABLE: u8 = 2;

    /// The text, read from `bytes`, which must be the bytes the cut read, or
    /// from `table`, the cut's text table. `None` where there is no text.
    ///
    /// # Panics
    ///
    /// `bytes` or `table` are not the ones the cut kept the text in, so the
    /// span does not hold it.
    pub(crate) fn read<'a>(&self, table: &'a [u8], bytes: &'a [u8]) -> Option<&'a str> {
        let from: &'a [u8] = match self.from {
            Text::BYTES => bytes,
            Text::TABLE => table,
            _ => return None,
        };
        let start = usize::try_from(self.start).expect("a text starts inside the address space");
        let len = usize::try_from(self.len).expect("a text fits the address space");
        Some(std::str::from_utf8(&from[start..start + len]).expect("a fold's text is the text it was made from"))
    }
}

/// A cut's text table: the texts its folds name that differ from the bytes
/// the cut read, one after another. A text the bytes hold byte for byte is
/// read from the bytes instead.
#[derive(Clone, Debug, Default)]
pub struct Texts {
    table: crate::spill::Bytes,
}

impl Texts {
    /// The text that `text` points to, read from `bytes`, which must be the
    /// bytes the cut read, or from the table. `None` where there is no text.
    ///
    /// # Panics
    ///
    /// `bytes` are not the bytes the cut read, so the span does not hold the
    /// text the cut kept there.
    #[must_use]
    pub fn get<'a>(&'a self, text: &Text, bytes: &'a [u8]) -> Option<&'a str> {
        text.read(&self.table, bytes)
    }

    /// The table's bytes.
    pub(crate) fn table(&self) -> &[u8] {
        &self.table
    }
}

/// Makes a cut's text table while the cut makes its folds.
#[derive(Default)]
pub(crate) struct TextsBuilder {
    table: Vec<u8>,
    /// Where each text copied into the table is, so a text is copied once.
    copies: std::collections::HashMap<String, Text>,
}

impl TextsBuilder {
    /// Where `text` is kept: the span of `bytes` that starts at `at` when
    /// those bytes hold the text byte for byte, else its copy in the table.
    pub(crate) fn text(&mut self, bytes: &[u8], at: usize, text: &str) -> Text {
        if at.checked_add(text.len()).and_then(|end| bytes.get(at..end)) == Some(text.as_bytes()) {
            return Text { start: at as u64, len: text.len() as u64, from: Text::BYTES };
        }
        self.copy(text)
    }

    /// Where `text` is kept, as [`Self::text`] keeps it, for a text that may
    /// be missing or whose place may be unknown. A missing text is kept as
    /// no text, and a text whose place is unknown is kept as its copy in the
    /// table.
    pub(crate) fn optional(&mut self, bytes: &[u8], at: Option<usize>, text: Option<&str>) -> Text {
        match (text, at) {
            (Some(text), Some(at)) => self.text(bytes, at, text),
            (Some(text), None) => self.copy(text),
            (None, _) => Text::default(),
        }
    }

    /// The copy of `text` in the table. The copy is made the first time the
    /// text is kept, so a text that many folds name, such as a namespace or
    /// a tag, is in the table once.
    pub(crate) fn copy(&mut self, text: &str) -> Text {
        if let Some(&kept) = self.copies.get(text) {
            return kept;
        }
        let kept = Text { start: self.table.len() as u64, len: text.len() as u64, from: Text::TABLE };
        self.table.extend_from_slice(text.as_bytes());
        self.copies.insert(text.to_string(), kept);
        kept
    }

    /// The text table made.
    pub(crate) fn finish(self) -> Texts {
        Texts { table: self.table.into() }
    }
}

/// A grouping of tokens a cut adds over its partition: units with a role,
/// each with its fold, in stream order. Units may nest, each inside the one
/// around it or apart from it, as a JSON text's objects do; a token is then
/// in the innermost unit holding it and in every unit around that one.
#[derive(Clone, Debug)]
pub struct Layer {
    /// What the layer groups: `rows`, `waves`, `subtrees 3`.
    pub name: Cow<'static, str>,
    /// The units, in memory or spilled.
    pub units: Store<SuperToken>,
    /// One fold for each unit, or none.
    pub folds: Folds,
}

impl Layer {
    /// The layer `name` of `units`, with their `folds`.
    #[must_use]
    pub fn new(name: impl Into<Cow<'static, str>>, units: impl Into<Store<SuperToken>>, folds: Folds) -> Layer {
        Layer { name: name.into(), units: units.into(), folds }
    }
}

/// The units of a layer or of a partition while a cut writes them, each
/// with its fold, into stores made at a count the cut made first.
pub(crate) struct UnitsWriter<F> {
    units: Writer<SuperToken>,
    folds: Writer<F>,
}

impl<F: crate::spill::Record + Copy> UnitsWriter<F> {
    /// Writers of `count` units and folds, each in memory or in the spill
    /// folder as `place` decides for its size.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` holds a value it does not take, or a spill file could not
    /// be made.
    pub(crate) fn new(count: usize, place: &Placement) -> Result<UnitsWriter<F>, SpillError> {
        Ok(UnitsWriter { units: Writer::placed(count, place)?, folds: Writer::placed(count, place)? })
    }

    /// Adds `unit` with its `fold`, and returns their index.
    pub(crate) fn push(&mut self, unit: SuperToken, fold: F) -> usize {
        self.units.push(unit);
        self.folds.push(fold)
    }

    /// Changes the fold at `index`.
    pub(crate) fn change(&mut self, index: usize, change: impl FnOnce(&mut F)) {
        self.folds.update(index, change);
    }

    /// Puts `unit` and `fold` at `index`, in place of the unit and fold
    /// written there.
    pub(crate) fn set(&mut self, index: usize, unit: SuperToken, fold: F) {
        self.units.set(index, unit);
        self.folds.set(index, fold);
    }

    /// The stores of the units and of their folds.
    ///
    /// # Errors
    ///
    /// More or fewer units were added than the count.
    pub(crate) fn finish(self) -> Result<(Store<SuperToken>, Store<F>), SpillError> {
        Ok((self.units.finish()?, self.folds.finish()?))
    }
}

/// One supertoken: a run of tokens collapsed to a single unit. A plain
/// record of fixed layout, so units spilled to a mapped file read back as a
/// slice.
#[repr(C)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuperToken {
    /// Byte offset where the unit's first token begins.
    pub start: usize,
    /// Byte offset just past the unit's last token.
    pub end: usize,
    /// The unit's bracket-nesting depth.
    pub depth: u64,
    /// The unit's grammar-free structural role.
    pub role: Role,
}

/// The upper-grain window a scan reads while it walks tokens.
///
/// A scan moving over tokens can see the token behind and the token ahead
/// because both are in the slice it holds. What it cannot see is the construct
/// behind or ahead, because a construct is a run of tokens and nothing in the
/// token slice says where one begins. This is that view: indexed by token
/// position, it answers which unit a token is inside, where it is within it,
/// and which units are on either side.
///
/// Built once per scan and only when a pattern asks for it, in the shape the
/// other axis fields already use.
///
/// The units are the cut's partition, a token in at most one; a cut may add
/// layers over it, rows of pixels or waves of samples, each another grouping
/// of the same tokens with its own role and fold, whose units may nest.
/// `@super:ROLE` reads the partition and every layer; the readers of a single
/// unit a token ([`Self::unit_of`], the seam and gravity grains, the context
/// folds) read the partition.
#[derive(Clone, Debug, Default)]
pub struct SuperContext {
    /// The units themselves, in stream order.
    pub units: Store<SuperToken>,
    /// Unit index holding each token, or `None` for a token in no unit - a
    /// bracket, a separator, whitespace.
    of_token: Vec<Option<usize>>,
    /// The partition's folds, one for each unit, where the cut gave them;
    /// none for a cut whose units carry none.
    folds: Folds,
    /// The bytes the cut read, which hold the texts the folds name.
    bytes: Bytes,
    /// The layers a cut added, each with the units of it holding each token.
    layers: Vec<Indexed>,
}

/// A layer as the window reads it: the unit of it holding each token, the
/// innermost where its units nest, and for a layer whose units nest, the unit
/// around each one and the first token each holds.
#[derive(Clone, Debug)]
struct Indexed {
    layer: Layer,
    /// The unit holding each token, the innermost where units nest.
    of_token: Vec<Option<usize>>,
    /// The unit around each unit; empty for a layer whose units do not nest.
    parents: Vec<Option<usize>>,
    /// The first token each unit holds; empty for a layer whose units do not
    /// nest.
    firsts: Vec<Option<usize>>,
}

impl Indexed {
    /// `layer` indexed over `toks`.
    fn of(layer: Layer, toks: &[Token]) -> Indexed {
        if !layer.units.windows(2).any(|w| w[1].start < w[0].end) {
            let of_token = of_token_map(&layer.units, toks);
            return Indexed { layer, of_token, parents: Vec::new(), firsts: Vec::new() };
        }
        let units: &[SuperToken] = &layer.units;
        // Each unit's parent is the innermost unit before it still open where
        // it starts.
        let mut parents: Vec<Option<usize>> = vec![None; units.len()];
        let mut open: Vec<usize> = Vec::new();
        for (u, unit) in units.iter().enumerate() {
            while open.last().is_some_and(|&o| units[o].end <= unit.start) {
                open.pop();
            }
            parents[u] = open.last().copied();
            open.push(u);
        }
        // Every unit open at a token is around the last unit opened before
        // it, so the innermost one holding the token is found by climbing
        // from that unit.
        let mut of_token: Vec<Option<usize>> = vec![None; toks.len()];
        let mut next = 0usize;
        let mut last: Option<usize> = None;
        for (i, t) in toks.iter().enumerate() {
            while next < units.len() && units[next].start <= t.start() {
                last = Some(next);
                next += 1;
            }
            let mut holder = last;
            loop {
                match holder {
                    Some(o) if units[o].end <= t.start() || t.end() > units[o].end => holder = parents[o],
                    _ => break,
                }
            }
            of_token[i] = holder;
        }
        let firsts = units
            .iter()
            .map(|unit| {
                let i = toks.partition_point(|t| t.start() < unit.start);
                toks.get(i).and_then(|t| (t.start() < unit.end && t.end() <= unit.end).then_some(i))
            })
            .collect();
        Indexed { layer, of_token, parents, firsts }
    }

    /// The units holding token `i`, the innermost first.
    fn holding(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.of_token.get(i).copied().flatten(), move |&u| self.parents.get(u).copied().flatten())
    }

    /// Whether token `i` is the first token the unit `u` holds.
    fn opens(&self, u: usize, i: usize) -> bool {
        if self.firsts.is_empty() {
            SuperContext::starts_in(&self.of_token, i)
        } else {
            self.firsts.get(u).copied().flatten() == Some(i)
        }
    }
}

/// A unit a token is in, with its fold: one of the partition's, or one of a
/// layer's.
#[derive(Clone, Copy, Debug)]
pub struct Holding<'a> {
    pub unit: &'a SuperToken,
    pub fold: UnitFold<'a>,
    /// Whether the token is the unit's first.
    pub opens: bool,
}

/// The unit of `units` holding each of `toks`, by stream order.
fn of_token_map(units: &[SuperToken], toks: &[Token]) -> Vec<Option<usize>> {
    let mut of_token = vec![None; toks.len()];
    // Units and tokens are both in stream order, so one cursor walks both.
    let mut u = 0usize;
    for (i, t) in toks.iter().enumerate() {
        while u < units.len() && units[u].end <= t.start() {
            u += 1;
        }
        if u < units.len() && t.start() >= units[u].start && t.end() <= units[u].end {
            of_token[i] = Some(u);
        }
    }
    of_token
}

/// Counts the significant tokens each unit of a reading holds: the tokens
/// that start at or after the unit's start and end at or before its end,
/// whitespace left out. A counter is made once for a reading's tokens, and
/// then gives the counts of one layer at a time.
pub struct TokenCounter<'a> {
    toks: &'a [Token],
    /// Whether every token starts at or after the one before it, which a
    /// walk over the tokens needs.
    in_order: bool,
    /// Whether a significant token has no bytes. Such a token at the end of
    /// one unit and the start of the next is inside both, and a walk that
    /// gives each token to one unit cannot count it twice.
    empty: bool,
}

impl<'a> TokenCounter<'a> {
    /// A counter over `toks`. It reads the tokens once, to check their order.
    #[must_use]
    pub fn new(toks: &'a [Token]) -> TokenCounter<'a> {
        let in_order = toks.windows(2).all(|w| w[0].start() <= w[1].start());
        let empty = toks.iter().any(|t| t.is_significant() && t.start() == t.end());
        TokenCounter { toks, in_order, empty }
    }

    /// Whether the tokens come in order of their starts.
    #[must_use]
    pub fn in_order(&self) -> bool {
        self.in_order
    }

    /// The counts of `units`, one layer's units in order of their starts.
    ///
    /// Units that do not overlap are counted by one walk that keeps its
    /// place in the tokens, and nothing is stored. Units that nest are
    /// counted first, into a store that `place` puts in memory or in the
    /// spill folder: each token adds one to the innermost unit holding it,
    /// and each unit adds its total to the unit around it when it ends.
    /// Each unit's tokens are counted by checking every token when the
    /// tokens are out of order, when a unit starts before the one before it
    /// or overlaps another without one holding the other, or when units nest
    /// and a significant token has no bytes. That gives the same numbers.
    ///
    /// # Errors
    ///
    /// The store for units that nest could not be made: the memory could
    /// not be measured, `TREX_SPILL` holds a value it does not take, or a
    /// spill file could not be made.
    pub fn counts<'u>(&'u self, units: &'u [SuperToken], place: &Placement) -> Result<UnitCounts<'u>, String> {
        let toks = self.toks;
        let counting = if !self.in_order {
            Counting::Scanning
        } else if !units.windows(2).any(|w| w[1].start < w[0].end) {
            Counting::Walking { at: 0 }
        } else if self.empty {
            Counting::Scanning
        } else {
            match nested_counts(units, toks, place)? {
                Some(store) => Counting::Stored(store),
                None => Counting::Scanning,
            }
        };
        Ok(UnitCounts { units, toks, counting })
    }
}

/// The counts of one layer's units, which [`TokenCounter::counts`] makes.
pub struct UnitCounts<'u> {
    units: &'u [SuperToken],
    toks: &'u [Token],
    counting: Counting,
}

/// How a layer's counts are made.
enum Counting {
    /// A walk over the tokens. `at` is the first token the next unit's
    /// tokens can start from.
    Walking { at: usize },
    /// The counts, made before the first one was read.
    Stored(Store<u64>),
    /// Every token checked against each unit.
    Scanning,
}

impl UnitCounts<'_> {
    /// How many significant tokens unit `k` of the layer holds. Calls in
    /// increasing order of `k` keep the walk to one pass over the tokens. A
    /// call for an earlier unit finds its place again with a binary search.
    ///
    /// # Panics
    ///
    /// `k` is not the index of one of the layer's units.
    #[must_use]
    pub fn count(&mut self, k: usize) -> usize {
        let (units, toks) = (self.units, self.toks);
        let unit = &units[k];
        match &mut self.counting {
            Counting::Walking { at } => {
                // A token before `at` that starts at or after the unit's
                // start means the walk is already past this unit's place.
                if *at > 0 && toks[*at - 1].start() >= unit.start {
                    *at = toks.partition_point(|t| t.start() < unit.start);
                }
                while *at < toks.len() && toks[*at].start() < unit.start {
                    *at += 1;
                }
                let (mut count, mut i, mut resume) = (0, *at, None);
                // Every token that starts inside the unit or at its end,
                // where a token with no bytes can be.
                while i < toks.len() && toks[i].start() <= unit.end {
                    let t = &toks[i];
                    if resume.is_none() && t.start() >= unit.end {
                        resume = Some(i);
                    }
                    if t.end() <= unit.end && t.is_significant() {
                        count += 1;
                    }
                    i += 1;
                }
                // The units after this one start at or after its end, so
                // their tokens begin no earlier than the first token that
                // starts there.
                *at = resume.unwrap_or(i);
                count
            }
            Counting::Stored(store) => usize::try_from(store[k]).expect("a count of tokens fits a usize"),
            Counting::Scanning => toks.iter().filter(|t| t.start() >= unit.start && t.end() <= unit.end && t.is_significant()).count(),
        }
    }

    /// Whether the counts are made by checking every token, the way taken
    /// when a walk cannot make them.
    #[cfg(test)]
    fn checks_every_token(&self) -> bool {
        matches!(self.counting, Counting::Scanning)
    }
}

/// Counts the significant tokens of units that nest, in one walk with the
/// tokens: each token adds one to the innermost unit holding it, and each
/// unit adds its total to the unit around it when it ends. A token that ends
/// past the end of the innermost unit open, as a string's head token ends
/// past the units inside the string, counts for a unit around that one.
/// `None` when a unit starts before the one before it, or overlaps the unit
/// around it without being inside it.
fn nested_counts(units: &[SuperToken], toks: &[Token], place: &Placement) -> Result<Option<Store<u64>>, String> {
    // Each unit has a count and a parent, and the two stores are placed
    // together.
    let folder = place.folder_for(units.len(), 2 * size_of::<u64>())?;
    let made = || Writer::<u64>::new(units.len(), folder.as_deref()).map_err(|e| e.to_string());
    let mut nesting = Nesting { counts: made()?, parents: made()?, inner: None, next: 0 };
    for t in toks {
        if !nesting.open_to(units, Some(t.start())) {
            return Ok(None);
        }
        // No token from here on is inside a unit that ends at or before
        // this token's start.
        while nesting.inner.is_some_and(|o| units[o].end <= t.start()) {
            nesting.close();
        }
        if t.is_significant() {
            let mut holder = nesting.inner;
            while let Some(o) = holder
                && t.end() > units[o].end
            {
                holder = nesting.parent(o);
            }
            if let Some(o) = holder {
                nesting.counts.update(o, |count| *count += 1);
            }
        }
    }
    if !nesting.open_to(units, None) {
        return Ok(None);
    }
    while nesting.inner.is_some() {
        nesting.close();
    }
    nesting.counts.finish().map(Some).map_err(|e| e.to_string())
}

/// A walk over units that nest. It holds each unit's count and the unit
/// around it, both written when the unit opens, the innermost unit open, and
/// the next unit to open.
struct Nesting {
    counts: Writer<u64>,
    parents: Writer<u64>,
    inner: Option<usize>,
    next: usize,
}

impl Nesting {
    /// What `parents` holds for a unit with no unit around it.
    const NO_PARENT: u64 = u64::MAX;

    /// The unit around unit `u`.
    fn parent(&self, u: usize) -> Option<usize> {
        let parent = *self.parents.get(u).expect("an opened unit has its parent written");
        (parent != Self::NO_PARENT).then(|| usize::try_from(parent).expect("a unit's index fits a usize"))
    }

    /// Opens every unit not yet opened that starts at or before `at`, or
    /// every one left when `at` is `None`, each inside the innermost unit
    /// still open at its start. False when a unit starts before the one
    /// before it, or overlaps the unit around it without being inside it.
    fn open_to(&mut self, units: &[SuperToken], at: Option<usize>) -> bool {
        while let Some(unit) = units.get(self.next)
            && at.is_none_or(|at| unit.start <= at)
        {
            if self.next > 0 && unit.start < units[self.next - 1].start {
                return false;
            }
            while self.inner.is_some_and(|o| units[o].end <= unit.start) {
                self.close();
            }
            if self.inner.is_some_and(|o| unit.end > units[o].end) {
                return false;
            }
            self.counts.push(0);
            self.parents.push(self.inner.map_or(Self::NO_PARENT, |p| p as u64));
            self.inner = Some(self.next);
            self.next += 1;
        }
        true
    }

    /// Closes the innermost unit open, adding its total to the unit around
    /// it.
    fn close(&mut self) {
        let Some(u) = self.inner else {
            return;
        };
        let parent = self.parent(u);
        if let Some(p) = parent {
            let total = *self.counts.get(u).expect("an opened unit has its count written");
            self.counts.update(p, |count| *count += total);
        }
        self.inner = parent;
    }
}

impl SuperContext {
    /// Build the window over an already-lexed stream.
    #[must_use]
    pub fn build(toks: &[Token], bytes: &[u8]) -> Self {
        Self::from_units(supertokens_from(toks, bytes), toks)
    }

    /// The window over `toks` with `units` as its supertokens: the units a
    /// cut made over them, in stream order.
    #[must_use]
    pub fn from_units(units: impl Into<Store<SuperToken>>, toks: &[Token]) -> Self {
        let units = units.into();
        let of_token = of_token_map(&units, toks);
        SuperContext { units, of_token, folds: Folds::None, bytes: Bytes::default(), layers: Vec::new() }
    }

    /// The window with the partition's folds, one for each unit, and the
    /// bytes the cut read. The folds of the partition and of every layer
    /// read their texts from those bytes.
    #[must_use]
    pub fn with_folds(mut self, folds: Folds, bytes: Bytes) -> Self {
        self.folds = folds;
        self.bytes = bytes;
        self
    }

    /// The window with `layers` added over the partition.
    #[must_use]
    pub fn with_layers(mut self, layers: Vec<Layer>, toks: &[Token]) -> Self {
        self.layers = layers.into_iter().map(|layer| Indexed::of(layer, toks)).collect();
        self
    }

    /// The unit holding token `i`, if it is in one.
    #[must_use]
    pub fn unit_of(&self, i: usize) -> Option<&SuperToken> {
        self.index_of(i).and_then(|u| self.units.get(u))
    }

    /// The index of the unit holding token `i`.
    #[must_use]
    pub fn index_of(&self, i: usize) -> Option<usize> {
        self.of_token.get(i).copied().flatten()
    }

    /// Whether token `i` is the first token of its unit - the unit boundary a
    /// pattern anchors to.
    #[must_use]
    pub fn starts_unit(&self, i: usize) -> bool {
        Self::starts_in(&self.of_token, i)
    }

    /// Whether token `i` opens a unit of the partition or of any layer.
    #[must_use]
    pub fn starts_any(&self, i: usize) -> bool {
        self.starts_unit(i) || self.layers.iter().any(|indexed| indexed.holding(i).any(|u| indexed.opens(u, i)))
    }

    fn starts_in(map: &[Option<usize>], i: usize) -> bool {
        match (map.get(i).copied().flatten(), i.checked_sub(1)) {
            (Some(u), Some(prev)) => map.get(prev).copied().flatten() != Some(u),
            (Some(_), None) => true,
            (None, _) => false,
        }
    }

    /// Every unit holding token `i`, the partition's first and then each
    /// layer's, the innermost of a layer's nested units first, with its fold.
    pub fn holding(&self, i: usize) -> impl Iterator<Item = Holding<'_>> {
        let own = self.index_of(i).and_then(|u| {
            Some(Holding { unit: self.units.get(u)?, fold: self.folds.get(u, &self.bytes).unwrap_or(UnitFold::None), opens: self.starts_unit(i) })
        });
        let layered = self.layers.iter().flat_map(move |indexed| {
            indexed.holding(i).filter_map(move |u| {
                Some(Holding {
                    unit: indexed.layer.units.get(u)?,
                    fold: indexed.layer.folds.get(u, &self.bytes).unwrap_or(UnitFold::None),
                    opens: indexed.opens(u, i),
                })
            })
        });
        own.into_iter().chain(layered)
    }

    /// The layers over the partition.
    pub fn layers(&self) -> impl Iterator<Item = &Layer> {
        self.layers.iter().map(|indexed| &indexed.layer)
    }

    /// The unit before the one holding token `i`.
    #[must_use]
    pub fn unit_before(&self, i: usize) -> Option<&SuperToken> {
        self.index_of(i).and_then(|u| u.checked_sub(1)).and_then(|u| self.units.get(u))
    }

    /// The unit after the one holding token `i`.
    #[must_use]
    pub fn unit_after(&self, i: usize) -> Option<&SuperToken> {
        self.index_of(i).and_then(|u| self.units.get(u + 1))
    }
}

/// Build the supertoken tower over `bytes` (lexes internally).
#[must_use]
pub fn supertokens(bytes: &[u8]) -> Vec<SuperToken> {
    supertokens_from(&lex(bytes), bytes)
}

/// Build the supertoken tower over an already-lexed token slice.
///
/// A unit is a maximal run of non-whitespace, non-bracket tokens. It ends at a
/// statement terminator (`;`), a newline, or a bracket boundary; the bracket
/// stack gives each unit its depth. Empty runs (only punctuation or space)
/// emit nothing.
///
/// A stream of `UNITS_A_PIECE` tokens or more is read across the cores, as
/// `units_across_cores` reads it; the units are the same either way.
#[must_use]
pub fn supertokens_from(toks: &[Token], bytes: &[u8]) -> Vec<SuperToken> {
    units_across_cores(toks, bytes, UNITS_A_PIECE)
}

/// The span of each of `units`' tiles, supertokens in stream order over an
/// input of `len` bytes: the unit and the bytes back to the end of the unit
/// before it, the first from byte 0 and the last to `len`. The tiles cover the
/// input end to end, so every byte and token is in exactly one, and a run of
/// units reads as the bytes its tiles cover. A reading at the supertoken grain
/// reads each unit over its tile.
pub fn tile_spans(units: &[SuperToken], len: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
    let last = units.len().saturating_sub(1);
    units.iter().enumerate().scan(0usize, move |start, (k, u)| {
        let end = if k == last { len.max(u.end) } else { u.end };
        let span = (*start, end);
        *start = end;
        Some(span)
    })
}

/// [`supertokens_from`] on one thread, written to `out`.
fn units_from<S: UnitSink>(toks: &[Token], bytes: &[u8], out: &mut S) {
    units_between(toks, bytes, 0..toks.len(), 0, out);
}

/// The units of the tokens `range` of `toks`, written to `out`, read as
/// [`units_from`] reads the whole stream from the range's first token on, at
/// bracket depth `depth`, and the depth the range ends at. No unit is open
/// where the range starts, so the units of a stream cut into ranges at such
/// places are the units of the whole, placed end to end; [`cuts_a_unit`]
/// finds them.
fn units_between<S: UnitSink>(toks: &[Token], bytes: &[u8], range: std::ops::Range<usize>, mut depth: u32, out: &mut S) -> u32 {
    // The current unit, read from its members (non-whitespace, non-bracket
    // tokens); the token that ends the unit is not a member.
    let mut unit = Unit::new(false);

    let text = |t: &Token| &bytes[t.span()];
    let is_newline = |t: &Token| bytes[t.span()].contains(&b'\n');

    // The end of the last token seen, so a newline can be found in the bytes
    // between two tokens as well as inside one. A stream filtered to
    // significant tokens carries no whitespace, and the newline that ends a
    // unit is then in the gap rather than in a token; over the full stream the
    // tokens are adjacent, the gap is empty, and the whitespace arm below is
    // what fires.
    let mut prev_end = range.start.checked_sub(1).map_or(0, |k| toks[k].end());
    for i in range {
        let t = &toks[i];
        if prev_end < t.start() && bytes[prev_end..t.start()].contains(&b'\n') {
            flush(out, toks, &mut unit, depth, false);
        }
        prev_end = t.end();
        match &t.kind {
            TokenKind::Whitespace => {
                if is_newline(t) {
                    flush(out, toks, &mut unit, depth, false);
                }
            }
            TokenKind::Punct if text(t) == b";" => flush(out, toks, &mut unit, depth, false),
            // Only a bracket the lexer paired divides anything. An unpaired one
            // is a character in the text - a truncated field, a byte in a
            // binary blob - and the arm below takes it as a member of whatever
            // unit it is in.
            TokenKind::Open(_) if t.mate().is_some() => {
                flush(out, toks, &mut unit, depth, true);
                depth += 1;
            }
            TokenKind::Close(_) if t.mate().is_some() => {
                flush(out, toks, &mut unit, depth, false);
                depth = depth.saturating_sub(1);
            }
            _ => unit.push(i, t, text(t)),
        }
    }
    flush(out, toks, &mut unit, depth, false);
    depth
}

/// Tokens one piece of [`units_across_cores`] holds, at the least: a stream
/// with fewer than three pieces of this many is read on one thread.
///
/// Measured by `supertoken::tests::where_the_units_pass_spends_its_time` over
/// 16 MB of prose on 24 threads: its 4.14 million tokens took 13.5 ms on one
/// thread, and across the cores 2.6 in pieces of 4,096 or 16,384 tokens, 3.1
/// in pieces of 65,536 and 4.2 in pieces of 262,144. Over its first tokens,
/// two pieces of 16,384 took 1.04 of one thread's time, three 0.89, four 0.67
/// and eight 0.46, each the best of 41 rounds.
const UNITS_A_PIECE: usize = 16 * 1024;

/// About how many nanoseconds a token takes on one thread, by the same rows, which
/// only says how the pieces are shared.
const UNITS_TOKEN_NS: usize = 3;

/// The depth a piece of [`units_across_cores`] is read from before the
/// depth the pieces before it leave is known: far above any depth a piece
/// can close down to, since a piece holds fewer tokens than this, so the
/// depth never reaches naught inside a piece and each unit's depth less this
/// is how far it is from the piece's start.
const PIECE_DEPTH: u32 = 1 << 31;

/// Whether the units of `toks` read the same cut before token `k` as read
/// whole: the token before it ends a unit and starts none - a line end, a
/// `;`, a paired bracket - or the bytes between the two hold a line end,
/// which ends the unit before token `k` as the piece before ends it.
fn cuts_a_unit(toks: &[Token], bytes: &[u8], k: usize) -> bool {
    let before = &toks[k - 1];
    let ends = match before.kind {
        TokenKind::Whitespace => bytes[before.span()].contains(&b'\n'),
        TokenKind::Punct => &bytes[before.span()] == b";",
        TokenKind::Open(_) | TokenKind::Close(_) => before.mate().is_some(),
        _ => false,
    };
    ends || (before.end() < toks[k].start() && bytes[before.end()..toks[k].start()].contains(&b'\n'))
}

/// The units [`units_from`] reads over `toks`, read across the cores: the
/// tokens cut into pieces of about `piece` tokens where [`cuts_a_unit`] says
/// a cut changes nothing, each piece read on its own core from
/// [`PIECE_DEPTH`], and the pieces' units placed end to end, each unit's
/// depth moved to the depth the pieces before it leave. The lexer pairs
/// brackets as a stack does, so a paired bracket closes only one opened
/// before it and the depth in the whole stream never goes below naught: the
/// depth a piece starts at is how far the pieces before it moved it, summed.
/// A stream cut into fewer than three pieces is read on one thread.
fn units_across_cores(toks: &[Token], bytes: &[u8], piece: usize) -> Vec<SuperToken> {
    let wanted = toks.len() / piece.max(1);
    let mut cuts = vec![0usize];
    for j in 1..wanted {
        // Worked in 64 bits: the count of tokens times `j` passes a 32-bit
        // `usize` long before the count does.
        let share = (toks.len() as u64 * j as u64 / wanted as u64) as usize;
        let from = share.max(cuts[cuts.len() - 1] + 1);
        let to = (from + piece).min(toks.len());
        if let Some(k) = (from..to).find(|&k| cuts_a_unit(toks, bytes, k)) {
            cuts.push(k);
        }
    }
    cuts.push(toks.len());
    if cuts.len() < 4 {
        let mut out = Vec::new();
        units_from(toks, bytes, &mut out);
        return out;
    }
    let ranges: Vec<std::ops::Range<usize>> = cuts.windows(2).map(|w| w[0]..w[1]).collect();
    debug_assert!(ranges.iter().all(|r| r.len() < PIECE_DEPTH as usize), "a piece holds fewer tokens than its starting depth");
    let plan = crate::filled::plan_taking(ranges.len(), toks.len() / ranges.len() * UNITS_TOKEN_NS);
    // Each piece's units, read from the starting depth, and the depth it
    // ends at.
    let mut pieces: Vec<(Vec<SuperToken>, u32)> = vec![(Vec::new(), PIECE_DEPTH); ranges.len()];
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut pieces, 1, |base, slots| {
        for (k, (units, end)) in slots.iter_mut().enumerate() {
            *end = units_between(toks, bytes, ranges[base + k].clone(), PIECE_DEPTH, units);
        }
    });
    let mut out = Vec::with_capacity(pieces.iter().map(|(units, _)| units.len()).sum());
    // The depth the whole stream is at where the piece starts. A depth in a
    // piece is the starting depth moved, and the whole stream's depth there
    // is never below naught, so a depth plus this less the starting depth is
    // never below naught either.
    let mut start = 0u64;
    let moved = |depth: u64, start: u64| depth + start - u64::from(PIECE_DEPTH);
    for (units, end) in pieces {
        out.extend(units.into_iter().map(|unit| SuperToken { depth: moved(unit.depth, start), ..unit }));
        start = moved(u64::from(end), start);
    }
    out
}

/// Build the supertoken tower over a token slice lexed under profile `P`,
/// cutting units as `P` says: trex's cut, or under a profile with
/// [`Profile::MARKUP_UNITS`] that cut patched for markup and vector data.
///
/// ```
/// use trex::lexer::{Compress, lex_as};
/// use trex::supertoken::supertokens_as;
///
/// let svg = b"<path d=\"M1 2L3 4\"/>";
/// let units: Vec<&[u8]> = supertokens_as::<Compress>(&lex_as::<Compress>(svg), svg)
///     .iter()
///     .map(|u| &svg[u.start..u.end])
///     .collect();
/// // The tag's name, the attribute, and a unit starting at each path command.
/// assert_eq!(units, [&b"path"[..], b"d=\"", b"M1 2", b"L3 4\"/"]);
/// ```
#[must_use]
pub fn supertokens_as<P: Profile>(toks: &[Token], bytes: &[u8]) -> Vec<SuperToken> {
    if P::MARKUP_UNITS {
        let mut out = Vec::new();
        markup_units(toks, bytes, &mut out);
        out
    } else {
        supertokens_from(toks, bytes)
    }
}

/// [`supertokens_as`], written to `out`.
pub(crate) fn units_as<P: Profile, S: UnitSink>(toks: &[Token], bytes: &[u8], out: &mut S) {
    if P::MARKUP_UNITS { markup_units(toks, bytes, out) } else { units_from(toks, bytes, out) }
}

/// The supertokens [`supertokens_as`] reads over `toks`, in a store made at
/// their exact count: as [`supertokens_as`] reads them, across the cores for
/// trex's cut of a long stream, where they are sure to fit in memory;
/// otherwise a counting pass first, then the pass that writes them, in
/// memory or spilled as `place` decides for their size.
///
/// # Errors
///
/// What the placement or the store reports: `TREX_SPILL` holds a value it
/// does not take, the system refused a spill file, or the count disagrees
/// with what was written.
pub(crate) fn units_stored_as<P: Profile>(toks: &[Token], bytes: &[u8], place: &Placement) -> Result<Store<SuperToken>, SpillError> {
    // There is a unit a token at most, so that many fitting is the units
    // being sure to fit.
    let most = (toks.len() as u64).saturating_mul(size_of::<SuperToken>() as u64);
    if place.holds(most)? {
        return Ok(Store::from(supertokens_as::<P>(toks, bytes)));
    }
    let mut count = UnitCount::default();
    units_as::<P, _>(toks, bytes, &mut count);
    let folder = place.folder_for(count.0, size_of::<SuperToken>())?;
    let mut writer = Writer::new(count.0, folder.as_deref())?;
    units_as::<P, _>(toks, bytes, &mut writer);
    writer.finish()
}

/// Where the supertoken cut writes the units it reads: a vector, a count, or
/// a store's writer.
pub(crate) trait UnitSink {
    /// Record the next unit.
    fn unit(&mut self, unit: SuperToken);
}

impl UnitSink for Vec<SuperToken> {
    fn unit(&mut self, unit: SuperToken) {
        self.push(unit);
    }
}

/// The units a cut reads, counted and not kept: the counting pass that sizes
/// the store the cut then writes.
#[derive(Default)]
pub(crate) struct UnitCount(pub(crate) usize);

impl UnitSink for UnitCount {
    fn unit(&mut self, _unit: SuperToken) {
        self.0 += 1;
    }
}

impl UnitSink for Writer<SuperToken> {
    fn unit(&mut self, unit: SuperToken) {
        self.push(unit);
    }
}

impl UnitSink for Slots<'_, SuperToken> {
    fn unit(&mut self, unit: SuperToken) {
        self.push(unit);
    }
}

/// How many tokens and groupings the standard cut makes of `raw`, as
/// [`words_written`] writes them. The tokens are lexed into `scratch`, in
/// memory or in the spill folder as `place` decides.
///
/// # Errors
///
/// `TREX_SPILL` holds a value it does not take, or a spill file could not be
/// made.
pub(crate) fn word_counts(raw: &[u8], shapes: &ShapeSet, place: &Placement, scratch: &mut LexScratch) -> Result<(usize, usize), SpillError> {
    let sub = scratch.lex::<Standard>(raw, shapes, place)?;
    let mut units = UnitCount::default();
    units_as::<Standard, _>(sub, raw, &mut units);
    Ok((sub.len(), units.0))
}

/// The standard cut's tokens over `raw` and its groupings, written to
/// `tokens` and `text`. The tokens of `raw` are lexed into `scratch`, in
/// memory or in the spill folder as `place` decides. `at` takes a span of
/// `raw` to the bytes of the file that spell it, and is asked for the
/// tokens' spans in order.
///
/// # Errors
///
/// `TREX_SPILL` holds a value it does not take, or a spill file could not be
/// made.
pub(crate) fn words_written(tokens: &mut Writer<Token>, text: &mut Writer<SuperToken>, raw: &[u8], shapes: &ShapeSet, place: &Placement, scratch: &mut LexScratch, mut at: impl FnMut(usize, usize) -> (usize, usize)) -> Result<(), SpillError> {
    let base = tokens.len();
    let sub = scratch.lex::<Standard>(raw, shapes, place)?;
    for t in sub {
        tokens.push(placed_token(t, base, &mut at));
    }
    units_written(text, tokens, sub, raw, base);
    Ok(())
}

/// Writes the groupings the standard cut makes of `raw` to `text`, each
/// placed where its first and last tokens were placed. `sub` holds the
/// tokens as they were lexed from `raw`, and `tokens` holds them, placed,
/// from `base` on.
pub(crate) fn units_written<T: TokenSink, U: UnitSink>(text: &mut U, tokens: &T, sub: &[Token], raw: &[u8], base: usize) {
    units_as::<Standard, _>(sub, raw, &mut Placed { text, tokens, sub, base });
}

/// Where a cut writes the tokens it makes, in order: a store's writer, a run of
/// them written into its part of the store, or a run of them written apart.
pub(crate) trait TokenSink {
    /// How many tokens of the whole cut are written before the next.
    fn written(&self) -> usize;
    /// Write the next token.
    fn token(&mut self, token: Token);
    /// The token at `index` of the whole cut, which this wrote.
    fn at(&self, index: usize) -> Token;
}

impl TokenSink for Writer<Token> {
    fn written(&self) -> usize {
        self.len()
    }

    fn token(&mut self, token: Token) {
        self.push(token);
    }

    fn at(&self, index: usize) -> Token {
        *self.get(index).expect("a unit's tokens are written before it")
    }
}

/// A run of a cut's tokens written into its part of the store, with how many of the
/// cut's are before it.
struct TokenSlots<'s, 'v> {
    before: usize,
    slots: &'s mut Slots<'v, Token>,
}

impl TokenSink for TokenSlots<'_, '_> {
    fn written(&self) -> usize {
        self.before + self.slots.written()
    }

    fn token(&mut self, token: Token) {
        self.slots.push(token);
    }

    fn at(&self, index: usize) -> Token {
        self.slots.at(index - self.before)
    }
}

/// A run of a cut's tokens written apart, with how many of the cut's are before
/// it.
struct TokenRun {
    before: usize,
    tokens: Vec<Token>,
}

impl TokenSink for TokenRun {
    fn written(&self) -> usize {
        self.before + self.tokens.len()
    }

    fn token(&mut self, token: Token) {
        self.tokens.push(token);
    }

    fn at(&self, index: usize) -> Token {
        self.tokens[index - self.before]
    }
}

/// What a cut writes of each of its values, in order: its tokens and its text's
/// units.
pub(crate) trait CutValues: Sync {
    /// How many values there are.
    fn len(&self) -> usize;
    /// How many tokens and how many units value `k` makes.
    fn count(&self, k: usize) -> (usize, usize);
    /// Write value `k`'s tokens and units.
    fn write<T: TokenSink, U: UnitSink>(&self, k: usize, tokens: &mut T, text: &mut U);
}

/// How many values one run of [`cut_across_cores`] has.
pub(crate) const VALUES_A_RUN: usize = 1 << 11;

/// The most tokens a run of [`cut_across_cores`] is written apart with, where a store
/// is spilled: a run of more is written straight into the stores.
const TOKENS_A_RUN: usize = 1 << 18;

/// The bytes of tokens and units a batch of runs is written apart with, where a
/// store is spilled, past its first two runs.
const BYTES_A_BATCH: usize = 32 << 20;

/// What a value is said to cost the dispatch, in ns, to count or to write, so
/// that the runs all start at once and not the first alone to say what one
/// costs.
const VALUE_NS: usize = 100;

/// A cut's tokens and its text's units: the values counted first, then written
/// into stores made at those counts and placed by `place`. The values are read in
/// runs, counted across the cores. Where both stores are in memory each run is
/// written by the core that takes it straight into its part of them, and where one
/// is spilled a batch of runs at a time, four a core and [`BYTES_A_BATCH`] at the
/// most, is written apart across the cores and then moved into the stores in order.
/// A cut of one run is counted and written here.
///
/// # Panics
///
/// A value of a run written into its part of the stores writes other than it counts.
///
/// # Errors
///
/// `TREX_SPILL` holds a value it does not take, or the system refused the memory
/// for a store or for a run, or a spill file.
pub(crate) fn cut_across_cores<V: CutValues>(values: &V, place: &Placement) -> Result<(Store<Token>, Store<SuperToken>), SpillError> {
    use flynnel::sched::par_iter::collect_indexed;

    let runs = values.len().div_ceil(VALUES_A_RUN);
    let of_run = |r: usize| r * VALUES_A_RUN..((r + 1) * VALUES_A_RUN).min(values.len());
    let plan = |items: usize| crate::filled::plan_taking(items, VALUES_A_RUN * VALUE_NS);
    let sum = |(t, u): (usize, usize), (a, b): (usize, usize)| (t + a, u + b);
    let counted = |r: usize| of_run(r).map(|k| values.count(k)).fold((0, 0), sum);
    let counts: Vec<(usize, usize)> = if runs < 2 { (0..runs).map(counted).collect() } else { collect_indexed(&plan(runs), runs, 1, counted) };
    let (tokens, units) = counts.iter().copied().fold((0, 0), sum);
    let mut written: Writer<Token> = Writer::placed(tokens, place)?;
    let mut text: Writer<SuperToken> = Writer::placed(units, place)?;
    // How many tokens of the cut are before each run.
    let mut before = Vec::with_capacity(runs);
    let mut at = 0;
    for &(tokens, _) in &counts {
        before.push(at);
        at += tokens;
    }
    if runs > 1
        && let (Some(tokens), Some(units)) = (written.room(), text.room())
    {
        crate::filled::fill_by_lengths(tokens, units, &counts, VALUES_A_RUN * VALUE_NS, |r, slots, units| {
            let mut tokens = TokenSlots { before: before[r], slots };
            for k in of_run(r) {
                values.write(k, &mut tokens, units);
            }
        });
        return Ok((written.finish()?, text.finish()?));
    }
    let batch = 4 * crate::cores::count();
    let mut first = 0;
    while first < runs {
        let mut bytes = 0;
        let held = counts[first..]
            .iter()
            .take(batch)
            .enumerate()
            .take_while(|&(r, &(tokens, units))| {
                bytes += tokens * size_of::<Token>() + units * size_of::<SuperToken>();
                tokens <= TOKENS_A_RUN && (r < 2 || bytes <= BYTES_A_BATCH)
            })
            .count();
        if runs < 2 || held < 2 {
            for k in of_run(first) {
                values.write(k, &mut written, &mut text);
            }
            first += 1;
            continue;
        }
        let made: Vec<Result<(TokenRun, Vec<SuperToken>), SpillError>> = collect_indexed(&plan(held), held, 1, |r| {
            let (tokens, units) = counts[first + r];
            let mut run = TokenRun { before: before[first + r], tokens: Vec::new() };
            let mut text = Vec::new();
            crate::spill::grow(&mut run.tokens, tokens, true).map_err(SpillError::Refused)?;
            crate::spill::grow(&mut text, units, true).map_err(SpillError::Refused)?;
            for k in of_run(first + r) {
                values.write(k, &mut run, &mut text);
            }
            Ok((run, text))
        });
        for run in made {
            let (run, units) = run?;
            for token in run.tokens {
                written.push(token);
            }
            for unit in units {
                text.push(unit);
            }
        }
        first += held;
    }
    Ok((written.finish()?, text.finish()?))
}

/// The writer of the text layer's units. A unit starts at its first token's
/// start and ends at its last token's end, so it is placed where those two
/// tokens were placed: `tokens` holds them past the `base` tokens before
/// the ones `sub` holds as they were lexed.
struct Placed<'w, T, U> {
    text: &'w mut U,
    tokens: &'w T,
    sub: &'w [Token],
    base: usize,
}

impl<T: TokenSink, U: UnitSink> UnitSink for Placed<'_, T, U> {
    fn unit(&mut self, unit: SuperToken) {
        let first = self.sub.partition_point(|t| t.start() < unit.start);
        // The last token ending at the unit's end that holds a byte.
        let mut last = self.sub.partition_point(|t| t.end() <= unit.end).saturating_sub(1);
        while last > first && self.sub[last].start() == self.sub[last].end() {
            last -= 1;
        }
        let placed = |k: usize| self.tokens.at(self.base + k);
        let (start, end) = (placed(first).start(), placed(last).end());
        self.text.unit(SuperToken { start, end, depth: unit.depth, role: unit.role });
    }
}

/// `token` with its bytes placed by `at`, and its mate counted past the
/// `base` tokens before the ones it was lexed with.
pub(crate) fn placed_token(token: &Token, base: usize, at: &mut impl FnMut(usize, usize) -> (usize, usize)) -> Token {
    let (start, end) = at(token.start(), token.end());
    let mut placed = Token::new(token.kind, start, end);
    if let Some(mate) = token.mate() {
        placed.set_mate(Some(mate + base));
    }
    placed
}

/// Where in the file each byte of a value came from, found by reading the
/// value's characters forward as their offsets are asked for. An offset
/// asked for may be at most one character before the one asked for last,
/// as an empty token's end is.
pub(crate) struct Placer<I> {
    chars: I,
    /// Where in the value the character found last starts, and where the
    /// one after it starts.
    start: usize,
    next: usize,
    /// The bytes of the file that the character found last came from, and
    /// those the one before it came from.
    current: Option<(usize, usize)>,
    previous: Option<(usize, usize)>,
}

impl<I: Iterator<Item = ((usize, usize), char)>> Placer<I> {
    /// A placer that reads the value's characters, each with the bytes of
    /// the file it came from, from `chars`.
    pub(crate) fn new(chars: I) -> Placer<I> {
        Placer { chars, start: 0, next: 0, current: None, previous: None }
    }

    /// The bytes of the file that the byte at offset `x` of the value came
    /// from; `None` past the value's end.
    pub(crate) fn span(&mut self, x: usize) -> Option<(usize, usize)> {
        while self.next <= x {
            let (span, c) = self.chars.next()?;
            (self.previous, self.current) = (self.current, Some(span));
            self.start = self.next;
            self.next += c.len_utf8();
        }
        if x >= self.start { self.current } else { self.previous }
    }

    /// The bytes of the file that the value's bytes `s..e` came from: from
    /// the start of the first byte's span to the end of the last byte's
    /// span, never ending before they start. Where there is no such byte,
    /// `value_start` or `value_end` is given instead.
    pub(crate) fn place(&mut self, s: usize, e: usize, value_start: usize, value_end: usize) -> (usize, usize) {
        let from = self.span(s).map_or(value_start, |span| span.0);
        let to = self.span(e.saturating_sub(1)).map_or(value_end, |span| span.1);
        (from, to.max(from))
    }
}

/// What a tag is, read from the token after its `<`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tag {
    /// `<name`: an element opens, unless its tag ends `/>`.
    Opening,
    /// `</name`: an element closes.
    Closing,
    /// `<!` or `<?`: a declaration, a comment or an instruction.
    Declaration,
}

/// The tag a `<` at token `i` opens, if it opens one: a `/`, `!` or `?`
/// right after it, or a word right after it that the `<` is not hard
/// against. A word or a number ending where the `<` begins reads as a
/// generic or a comparison in code, `Vec<u8>` or `a<b`.
fn tag_at(toks: &[Token], bytes: &[u8], i: usize) -> Option<Tag> {
    let lt = &toks[i];
    let next = toks.get(i + 1).filter(|n| n.start() == lt.end())?;
    let glued = i
        .checked_sub(1)
        .map(|j| &toks[j])
        .is_some_and(|p| p.end() == lt.start() && matches!(p.kind, TokenKind::Word | TokenKind::Number));
    match (&next.kind, &bytes[next.span()]) {
        (TokenKind::Punct, b"/") => Some(Tag::Closing),
        (TokenKind::Punct, b"!" | b"?") => Some(Tag::Declaration),
        (TokenKind::Word, _) if !glued => Some(Tag::Opening),
        _ => None,
    }
}

/// Whether a token is a path command letter: a one-letter word naming one of
/// the twenty commands SVG path data is written in.
fn is_path_command(kind: &TokenKind, text: &[u8]) -> bool {
    matches!(kind, TokenKind::Word)
        && matches!(text, [b'M' | b'm' | b'L' | b'l' | b'H' | b'h' | b'V' | b'v' | b'C' | b'c' | b'S' | b's' | b'Q' | b'q' | b'T' | b't' | b'A' | b'a' | b'Z' | b'z'])
}

/// trex's cut with the markup and vector patches. On top of what ends a unit
/// in [`supertokens_from`]:
///
/// - a tag's `<` and `>` end units, and an opening tag's element nests what
///   follows it until its closing tag, as a paired bracket nests its
///   contents; a tag ending `/>` closes the element it opens;
/// - inside a tag, whitespace outside a quote ends a unit, so an attribute is
///   a unit and reads as the binding it is;
/// - inside a quoted value, a path command letter starts a unit, so a path is
///   a unit a segment, the command heading its arguments.
///
/// The role reads a key through the quotes around it, so `"name": value` is
/// a key/value entry as `name: value` is.
fn markup_units<S: UnitSink>(toks: &[Token], bytes: &[u8], out: &mut S) {
    let mut depth: u32 = 0;
    let mut unit = Unit::new(true);
    let text = |t: &Token| &bytes[t.span()];
    // Inside a tag, inside a quote within it, what the tag is, and whether the
    // token before was its `/`.
    let mut tag: Option<Tag> = None;
    let mut quote = false;
    let mut slash = false;
    let mut prev_end = 0usize;
    for (i, t) in toks.iter().enumerate() {
        if prev_end < t.start() && bytes[prev_end..t.start()].contains(&b'\n') {
            flush(out, toks, &mut unit, depth, false);
        }
        // Whitespace in a gap ends an attribute as a whitespace token does.
        if tag.is_some() && !quote && prev_end < t.start() {
            flush(out, toks, &mut unit, depth, false);
        }
        prev_end = t.end();
        let b = text(t);
        match &t.kind {
            TokenKind::Whitespace => {
                if b.contains(&b'\n') || (tag.is_some() && !quote) {
                    flush(out, toks, &mut unit, depth, false);
                }
            }
            TokenKind::Punct if b == b";" && tag.is_none() => flush(out, toks, &mut unit, depth, false),
            TokenKind::Open(_) if t.mate().is_some() => {
                flush(out, toks, &mut unit, depth, true);
                depth += 1;
            }
            TokenKind::Close(_) if t.mate().is_some() => {
                flush(out, toks, &mut unit, depth, false);
                depth = depth.saturating_sub(1);
            }
            TokenKind::Punct if b == b"<" && tag.is_none() => match tag_at(toks, bytes, i) {
                Some(kind) => {
                    flush(out, toks, &mut unit, depth, false);
                    tag = Some(kind);
                    quote = false;
                }
                // A comparison or a generic: a member like any punctuation.
                None => unit.push(i, t, b),
            },
            TokenKind::Punct if b == b">" && !quote && tag.is_some() => {
                flush(out, toks, &mut unit, depth, false);
                match tag {
                    // `/>` closes the element it opens: it encloses nothing.
                    Some(Tag::Opening) if slash => {}
                    Some(Tag::Opening) => depth += 1,
                    Some(Tag::Closing) => depth = depth.saturating_sub(1),
                    Some(Tag::Declaration) | None => {}
                }
                tag = None;
            }
            TokenKind::Punct if tag.is_some() && (b == b"\"" || b == b"'") => {
                quote = !quote;
                unit.push(i, t, b);
            }
            kind if tag.is_some() && quote && is_path_command(kind, b) => {
                flush(out, toks, &mut unit, depth, false);
                unit.push(i, t, b);
            }
            _ => unit.push(i, t, b),
        }
        slash = matches!(t.kind, TokenKind::Punct) && b == b"/";
    }
    flush(out, toks, &mut unit, depth, false);
}

/// Emit one supertoken for `unit` and start the next, or only start the next
/// where it has no member. `next_open` is true when the unit was ended by an
/// opening bracket, which turns a trailing word into a call.
fn flush<S: UnitSink>(out: &mut S, toks: &[Token], unit: &mut Unit, depth: u32, next_open: bool) {
    if let Some(first) = unit.first {
        out.unit(SuperToken { start: toks[first].start(), end: toks[unit.last].end(), depth: u64::from(depth), role: unit.role(next_open) });
    }
    *unit = Unit::new(unit.quoted_keys);
}

/// Whether `b` is an operator that makes a `=` beside it part of `<=`,
/// `>=`, `!=`, `=>` or the like.
fn is_op(b: &[u8]) -> bool {
    matches!(b, b"=" | b"<" | b">" | b"!" | b"+" | b"-" | b"*" | b"/" | b"%" | b"&" | b"|" | b"^" | b":")
}

/// How far a unit's head reads as a key: at its word, past its word at its
/// `:`, read as a key, or read as none.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Head {
    Word,
    Colon,
    Key,
    NoKey,
}

/// The unit being read: its first and last members and what its role is read
/// from, gathered as each member arrives, so a unit of any length is held in
/// a fixed size. The role is read from the unit's shape, grammar-free.
struct Unit {
    /// Whether a quote around the head word is passed over, so `"key": value`
    /// reads as a key/value entry: a cut that lexes a quote as punctuation
    /// sees the key's quotes as tokens of their own.
    quoted_keys: bool,
    /// The first member and the last, by token index.
    first: Option<usize>,
    last: usize,
    /// Whether the last member is a word, which an opening bracket after the
    /// unit makes a call.
    last_is_word: bool,
    /// Whether a lone `=` was met: no `=` beside it, and no operator before
    /// it.
    assign: bool,
    /// Whether the last member is a `=` after no operator, which is lone
    /// unless the member after it is a `=` too.
    open_eq: bool,
    /// Whether the last member is an operator.
    after_op: bool,
    /// How far the head reads as a key, through the key's quotes where they
    /// are tokens of their own.
    head: Head,
    commas: usize,
    numbers: usize,
    words: usize,
}

impl Unit {
    fn new(quoted_keys: bool) -> Unit {
        Unit { quoted_keys, first: None, last: 0, last_is_word: false, assign: false, open_eq: false, after_op: false, head: Head::Word, commas: 0, numbers: 0, words: 0 }
    }

    /// Takes the token at `index` as the unit's next member, `text` its bytes.
    fn push(&mut self, index: usize, t: &Token, text: &[u8]) {
        let punct = matches!(t.kind, TokenKind::Punct);
        let word = matches!(t.kind, TokenKind::Word);
        if self.open_eq && text != b"=" {
            self.assign = true;
        }
        self.open_eq = punct && text == b"=" && (self.first.is_none() || !self.after_op);
        self.after_op = is_op(text);
        let quote = self.quoted_keys && punct && matches!(text, b"\"" | b"'");
        self.head = match self.head {
            Head::Word | Head::Colon if quote => self.head,
            Head::Word if word => Head::Colon,
            Head::Colon if punct && text == b":" => Head::Key,
            Head::Word | Head::Colon => Head::NoKey,
            done => done,
        };
        if punct && text == b"," {
            self.commas += 1;
        }
        if matches!(t.kind, TokenKind::Number) {
            self.numbers += 1;
        }
        if word {
            self.words += 1;
        }
        self.last_is_word = word;
        if self.first.is_none() {
            self.first = Some(index);
        }
        self.last = index;
    }

    /// The unit's role: a call where it ends in a word and an opening bracket
    /// follows, `next_open`; an assignment where it holds a lone `=`; a
    /// key/value where a word at its head is followed by a `:`; a list where
    /// it holds two commas or more; numeric where its numbers are at least as
    /// many as its words, and one at least; plain otherwise.
    fn role(&self, next_open: bool) -> Role {
        if next_open && self.last_is_word {
            Role::Call
        } else if self.assign || self.open_eq {
            Role::Assign
        } else if self.head == Head::Key {
            Role::KeyValue
        } else if self.commas >= 2 {
            Role::List
        } else if self.numbers > 0 && self.numbers >= self.words {
            Role::Numeric
        } else {
            Role::Plain
        }
    }
}

/// How a text layer finds where a sentence ends, grammar-free: from the
/// marks a sentence closes with and the token after them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SentenceEnd {
    /// After a run of `.`, `!`, `?` or `…` (or `。`, `！`, `？`) and the closing
    /// quotes and brackets right after it, where space follows; and after a
    /// quoted text whose last character inside its quotes is one of the marks.
    Marks,
    /// As [`Self::Marks`], where the token after the space does not begin
    /// with a lowercase letter, so `e.g. the` and `U.S. law` hold one
    /// sentence.
    MarksThenNoLowercase,
    /// As [`Self::MarksThenNoLowercase`], where the mark is not a `.` right
    /// after a single capital letter or a word of [`ABBREVIATIONS`], so
    /// `Dr. Smith` and `J. R. Smith` hold one sentence.
    MarksNotAbbreviated,
}

/// Whether a line end ends a sentence where no mark does. A blank line ends
/// one under either.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnd {
    /// A line end ends no sentence, so a sentence wrapped over lines holds
    /// one sentence.
    Never,
    /// A line end ends a sentence where the line after it does not begin
    /// with a lowercase letter, so a heading, a list item and a log line each
    /// end one, and a line wrapped before a lowercase word does not.
    BeforeNoLowercase,
}

/// How a text layer finds where a sentence ends: the rule its marks are
/// read by, and whether a line end ends one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SentenceRule {
    /// The rule a sentence's marks are read by.
    pub marks: SentenceEnd,
    /// Whether a line end ends a sentence where no mark does.
    pub line_ends: LineEnd,
}

/// How a text layer finds where a clause ends, beside where its sentence
/// ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClauseEnd {
    /// After a `,`, `;`, `:`, or a dash that does not open a line, where
    /// space follows.
    EveryMark,
    /// As [`Self::EveryMark`], but a comma ends none.
    StrongMarks,
}

/// A layer of units over text. Each unit is a run of significant tokens,
/// from its first token's start to its last token's end; every significant
/// token is in one unit, and the units are in stream order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextLayer {
    /// The lines: a line end ends a unit.
    Lines,
    /// The sentences, each ended as the rule finds; a blank line ends one
    /// too.
    Sentences(SentenceRule),
    /// The clauses: each ends where its sentence ends, as the first rule
    /// finds, or where the second finds a clause's mark; a blank line ends
    /// one too.
    Clauses(SentenceRule, ClauseEnd),
    /// The paragraphs: a blank line, two line ends with only space between
    /// them, ends a unit.
    Paragraphs,
    /// The whole input as one unit.
    Document,
}

/// The words a `.` right after which ends no sentence under
/// [`SentenceEnd::MarksNotAbbreviated`]: titles, and the abbreviations of
/// English text that a capital letter or a number often follows.
pub const ABBREVIATIONS: [&str; 39] = [
    "Mr", "Mrs", "Ms", "Dr", "Prof", "Sr", "Jr", "St", "Mt", "Gen", "Col", "Lt", "Capt", "Sgt", "Rev", "Hon", "Gov", "Sen", "Rep", "vs", "cf", "al", "approx", "Fig",
    "Figs", "Vol", "Ch", "Jan", "Feb", "Mar", "Apr", "Jun", "Jul", "Aug", "Sep", "Sept", "Oct", "Nov", "Dec",
];

/// The marks a sentence closes with, as their UTF-8 bytes.
const SENTENCE_MARKS: [&[u8]; 7] = [b".", b"!", b"?", "\u{2026}".as_bytes(), "\u{3002}".as_bytes(), "\u{ff01}".as_bytes(), "\u{ff1f}".as_bytes()];

/// The closing quotes that may follow a sentence's mark, as their UTF-8
/// bytes.
const CLOSING_QUOTES: [&[u8]; 8] =
    [b"\"", b"'", "\u{201d}".as_bytes(), "\u{2019}".as_bytes(), "\u{bb}".as_bytes(), "\u{203a}".as_bytes(), "\u{300d}".as_bytes(), "\u{300f}".as_bytes()];

/// The commas, as their UTF-8 bytes: a comma ends a clause under
/// [`ClauseEnd::EveryMark`] alone.
const COMMAS: [&[u8]; 3] = [b",", "\u{ff0c}".as_bytes(), "\u{3001}".as_bytes()];

/// The semicolons and colons a clause ends after, as their UTF-8 bytes.
const STRONG_MARKS: [&[u8]; 4] = [b";", b":", "\u{ff1b}".as_bytes(), "\u{ff1a}".as_bytes()];

/// The dashes a clause ends after where they do not open a line, as their
/// UTF-8 bytes; a `-` reads as one only with space before it.
const DASHES: [&[u8]; 3] = [b"--", "\u{2014}".as_bytes(), "\u{2013}".as_bytes()];

/// The units a reading at the supertoken grain reads over a lex: the role
/// cut's, a text layer's, or the caller's own spans.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnitLayer {
    /// The role cut's units, as [`supertokens_from`] reads them.
    Role,
    /// A text layer's units, as [`text_units`] reads them.
    Text(TextLayer),
    /// The caller's own units, each a byte span, in stream order, none
    /// starting before the one before it ends.
    Partition(Vec<(usize, usize)>),
    /// The records of the cut a lens reads the input through, as
    /// [`UnitLayer::records`] reads them: the cut's partition, each unit with
    /// the role the cut gave it.
    Records(Vec<SuperToken>),
}

/// The names the surfaces give the layers.
pub const LAYER_NAMES: [&str; 8] = ["role", "line", "sentence", "clause", "paragraph", "document", "partition", "record"];

/// The names the surfaces give the rules a sentence's marks are read by.
pub const SENTENCE_MARK_RULES: [(&str, SentenceEnd); 3] =
    [("marks", SentenceEnd::Marks), ("no_lowercase", SentenceEnd::MarksThenNoLowercase), ("not_abbreviated", SentenceEnd::MarksNotAbbreviated)];

/// The names the surfaces give the rules a sentence's line ends are read
/// by.
pub const LINE_END_RULES: [(&str, LineEnd); 2] = [("never", LineEnd::Never), ("no_lowercase", LineEnd::BeforeNoLowercase)];

/// The names the surfaces give the rules a clause's marks are read by.
pub const CLAUSE_MARK_RULES: [(&str, ClauseEnd); 2] = [("every", ClauseEnd::EveryMark), ("strong", ClauseEnd::StrongMarks)];

/// The rule a sentence's end is read by where its caller names no part of
/// it: a mark ends one before a word that does not begin in lowercase, and
/// so does a line end before a line that does not.
pub const SENTENCE_RULE: SentenceRule = SentenceRule { marks: SentenceEnd::MarksThenNoLowercase, line_ends: LineEnd::BeforeNoLowercase };

/// The rule a clause's marks are read by where its caller names none.
pub const CLAUSE_RULE: ClauseEnd = ClauseEnd::EveryMark;

impl UnitLayer {
    /// The layer named `layer`, one of [`LAYER_NAMES`] but `partition` and
    /// `record`, which read the caller's spans and the input, the role cut
    /// where none is named: its sentences' ends read by the rules
    /// `sentence_marks` and `line_ends` name, its clauses' by the rule
    /// `clause_marks` names, each where given, and by [`SENTENCE_RULE`] and
    /// [`CLAUSE_RULE`] where not.
    ///
    /// # Errors
    ///
    /// A name that is no layer's or no rule's, `partition` or `record`, or a
    /// rule given for a layer that reads no unit by it: the sentences' rules
    /// read the sentence and clause layers alone, and the clauses' rule the
    /// clause layer alone.
    pub fn named(layer: Option<&str>, sentence_marks: Option<&str>, line_ends: Option<&str>, clause_marks: Option<&str>) -> Result<UnitLayer, String> {
        let marks = rule_named(&SENTENCE_MARK_RULES, sentence_marks, "sentence marks", SENTENCE_RULE.marks)?;
        let lines = rule_named(&LINE_END_RULES, line_ends, "line ends", SENTENCE_RULE.line_ends)?;
        let clauses = rule_named(&CLAUSE_MARK_RULES, clause_marks, "clause marks", CLAUSE_RULE)?;
        let sentence = SentenceRule { marks, line_ends: lines };
        let unit = match layer.unwrap_or("role") {
            "role" => UnitLayer::Role,
            "line" => UnitLayer::Text(TextLayer::Lines),
            "sentence" => UnitLayer::Text(TextLayer::Sentences(sentence)),
            "clause" => UnitLayer::Text(TextLayer::Clauses(sentence, clauses)),
            "paragraph" => UnitLayer::Text(TextLayer::Paragraphs),
            "document" => UnitLayer::Text(TextLayer::Document),
            "partition" => return Err("the partition layer is the caller's own units: give them as a partition".to_string()),
            "record" => return Err("the record layer reads the records of the input's cut: name it over the input".to_string()),
            other => return Err(format!("the layer is one of {}, not {other:?}", LAYER_NAMES.join(", "))),
        };
        let name = unit.name();
        if (sentence_marks.is_some() || line_ends.is_some()) && !matches!(unit, UnitLayer::Text(TextLayer::Sentences(_) | TextLayer::Clauses(..))) {
            return Err(format!("the sentences' rules read the sentence and clause layers; the {name} layer reads none"));
        }
        if clause_marks.is_some() && !matches!(unit, UnitLayer::Text(TextLayer::Clauses(..))) {
            return Err(format!("the clauses' rule reads the clause layer; the {name} layer reads none"));
        }
        Ok(unit)
    }

    /// The layer named `layer` over `bytes`, the input it reads: a layer
    /// [`UnitLayer::named`] names, by the rules named, or `record`, the
    /// records of the cut detection reads `bytes` through, as
    /// [`UnitLayer::records`] reads them. Where neither a layer nor a rule
    /// is named, the layer is the one [`UnitLayer::by_what_is_read`] reads
    /// `bytes` at.
    ///
    /// # Errors
    ///
    /// As [`UnitLayer::named`], a rule given beside the record layer, as
    /// [`UnitLayer::records`], and as [`UnitLayer::by_what_is_read`].
    pub fn named_over(
        layer: Option<&str>,
        sentence_marks: Option<&str>,
        line_ends: Option<&str>,
        clause_marks: Option<&str>,
        bytes: &[u8],
    ) -> Result<UnitLayer, String> {
        if layer.is_none() && sentence_marks.is_none() && line_ends.is_none() && clause_marks.is_none() {
            return UnitLayer::by_what_is_read(bytes);
        }
        if layer != Some("record") {
            return UnitLayer::named(layer, sentence_marks, line_ends, clause_marks);
        }
        if sentence_marks.is_some() || line_ends.is_some() || clause_marks.is_some() {
            return Err("the sentences' and clauses' rules read the sentence and clause layers; the record layer reads none".to_string());
        }
        UnitLayer::records(bytes)
    }

    /// The layer the units of `bytes` are read at where no layer is named,
    /// as detection picks it, from readings of the whole input made for this
    /// alone: its lines where it reads as a log by the log test detection
    /// makes, [`crate::measured::text`]; where it does not, the texture
    /// [`crate::spectral::texture_of`] reads off the class mix and the entropy
    /// of its spectral field; and where that texture is prose, the types
    /// detection names before the text's structure, with no regions read and
    /// no second log test made: its sentences, under [`SENTENCE_RULE`], where
    /// it names none, or a UTF-8 byte order mark alone, so the structure of
    /// prose texture comes first or second, as detection orders them; its
    /// lines where the first is a log; and the role cut's units otherwise,
    /// code and data among them, a format that claims prose among them. The log test and the texture read text alone:
    /// well-formed UTF-8 that reads as text by its control bytes. A UTF-8 byte
    /// order mark before the text leaves the log test out, as in detection.
    /// An empty input, and one past 4 GiB, take the role cut's.
    ///
    /// # Errors
    ///
    /// What the log test reports where it cannot read a run of lead lines as
    /// a table's rows or not: a `TREX_SPILL` value it does not take, or a
    /// store the system would not make.
    pub fn by_what_is_read(bytes: &[u8]) -> Result<UnitLayer, String> {
        UnitLayer::read_by(bytes, || crate::measured::text(bytes))
    }

    /// [`UnitLayer::by_what_is_read`] with its log test read from `toks`, the
    /// tokens the default lex of `bytes` makes, as
    /// [`crate::measured::text_over`] reads a scan's own: the same layer, for
    /// a caller that has lexed `bytes` and lexes them no second time.
    ///
    /// # Errors
    ///
    /// As [`UnitLayer::by_what_is_read`].
    pub fn by_what_is_read_over(bytes: &[u8], toks: &[Token]) -> Result<UnitLayer, String> {
        UnitLayer::read_by(bytes, || crate::measured::text_over(bytes, toks))
    }

    /// [`UnitLayer::by_what_is_read`], with `log_test` making the log test.
    fn read_by(bytes: &[u8], log_test: impl FnOnce() -> Result<Option<crate::detect::DetectedType>, String>) -> Result<UnitLayer, String> {
        if bytes.is_empty() || bytes.len() > u32::MAX as usize || !crate::detect::is_text(bytes) {
            return Ok(UnitLayer::Role);
        }
        if !bytes.starts_with(b"\xEF\xBB\xBF") && log_test().map_err(|why| format!("the lines were not read as a log: {why}"))?.is_some() {
            return Ok(UnitLayer::Text(TextLayer::Lines));
        }
        let field = crate::spectral::analyze_needing(bytes, &crate::spectral::SpectralConfig::default(), crate::spectral::Needs::texture());
        if !matches!(crate::spectral::texture_of(&field.signature(0, bytes.len())), crate::spectral::Texture::Prose) {
            return Ok(UnitLayer::Role);
        }
        Ok(match crate::detect::types_before_structure(bytes).as_slice() {
            [] => UnitLayer::Text(TextLayer::Sentences(SENTENCE_RULE)),
            [first, ..] if first.name == "log" => UnitLayer::Text(TextLayer::Lines),
            [first] if first.name == "utf-8" => UnitLayer::Text(TextLayer::Sentences(SENTENCE_RULE)),
            _ => UnitLayer::Role,
        })
    }

    /// The two layers a reading of units and what they hold reads over
    /// `bytes`: `layer`, named as [`UnitLayer::named_over`] names one, or the
    /// caller's own units where `partition`, spans of `bytes`, is given; and
    /// `below`, the layer whose units each of its units holds, named the same
    /// way. Each of the two reads by the rules named that it reads its units
    /// by.
    ///
    /// # Errors
    ///
    /// As [`UnitLayer::named_over`] and [`UnitLayer::partition`]; a rule
    /// neither layer reads its units by; a partition beside a layer other
    /// than `partition`; and `partition` named below, since the caller's own
    /// units are the layer read.
    pub fn named_with_below(
        layer: Option<&str>,
        below: Option<&str>,
        sentence_marks: Option<&str>,
        line_ends: Option<&str>,
        clause_marks: Option<&str>,
        partition: Option<Vec<(usize, usize)>>,
        bytes: &[u8],
    ) -> Result<(UnitLayer, Option<UnitLayer>), String> {
        let sentences = |name: Option<&str>| matches!(name, Some("sentence" | "clause"));
        let clauses = |name: Option<&str>| name == Some("clause");
        let upper = if partition.is_some() { Some("partition") } else { layer };
        if (sentence_marks.is_some() || line_ends.is_some()) && !sentences(upper) && !sentences(below) {
            return Err("the sentences' rules read the sentence and clause layers, and neither layer read is one".to_string());
        }
        if clause_marks.is_some() && !clauses(upper) && !clauses(below) {
            return Err("the clauses' rule reads the clause layer, and neither layer read is one".to_string());
        }
        let named = |name: Option<&str>| {
            let (marks, lines) = if sentences(name) { (sentence_marks, line_ends) } else { (None, None) };
            UnitLayer::named_over(name, marks, lines, if clauses(name) { clause_marks } else { None }, bytes)
        };
        let read = match partition {
            Some(spans) => {
                if layer.is_some_and(|name| name != "partition") {
                    return Err("a partition gives the caller's own units as the layer read: name the partition layer or none".to_string());
                }
                UnitLayer::partition(spans, bytes.len())?
            }
            None => named(layer)?,
        };
        let held = match below {
            Some("partition") => return Err("the caller's own units are the layer read, not the layer below it".to_string()),
            Some(name) => Some(named(Some(name))?),
            None => None,
        };
        Ok((read, held))
    }

    /// The records of the cut detection reads `bytes` through: the cut's
    /// partition, each unit with the role the cut gave it, a row of a table,
    /// a record of JSON Lines, a unit of the role cut over plain text.
    ///
    /// # Errors
    ///
    /// Bytes no lens reads, and bytes a lens detection applies decodes, as a
    /// UTF-16 text, a base64 payload or a compressed stream: the records of
    /// what it decodes to are no spans of `bytes`.
    pub fn records(bytes: &[u8]) -> Result<UnitLayer, String> {
        let detect = crate::lens::parse("detect")?;
        let reading = crate::lens::read(bytes, &detect).map_err(|e| e.to_string())?;
        if reading.bytes[..] != *bytes {
            return Err(format!(
                "the input reads through {}, which decodes its bytes, so the records it holds are no spans of the input",
                reading.path.join(", then ")
            ));
        }
        Ok(UnitLayer::Records(reading.supertokens.as_slice().to_vec()))
    }

    /// The caller's own units over an input of `len` bytes, each a byte span
    /// of `spans`.
    ///
    /// # Errors
    ///
    /// A span that ends before it starts, starts before the one before it
    /// ends, or ends past the input.
    pub fn partition(spans: Vec<(usize, usize)>, len: usize) -> Result<UnitLayer, String> {
        let mut after = 0;
        for (k, &(start, end)) in spans.iter().enumerate() {
            if start > end {
                return Err(format!("the partition's unit {k} ends at {end}, before it starts at {start}"));
            }
            if start < after {
                return Err(format!("the partition's unit {k} starts at {start}, before the one before it ends at {after}"));
            }
            if end > len {
                return Err(format!("the partition's unit {k} ends at {end}, past the input's {len}"));
            }
            after = end;
        }
        Ok(UnitLayer::Partition(spans))
    }

    /// The layer's units over `toks`, a lex of `bytes`. A partition's units
    /// are its spans as given, each with depth 0 and the role
    /// [`Role::Plain`].
    #[must_use]
    pub fn units(&self, toks: &[Token], bytes: &[u8]) -> Vec<SuperToken> {
        match self {
            UnitLayer::Role => supertokens_from(toks, bytes),
            UnitLayer::Text(layer) => text_units(toks, bytes, *layer),
            UnitLayer::Partition(spans) => spans.iter().map(|&(start, end)| SuperToken { start, end, depth: 0, role: Role::Plain }).collect(),
            UnitLayer::Records(units) => units.clone(),
        }
    }

    /// The layer's name, one of [`LAYER_NAMES`].
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            UnitLayer::Role => "role",
            UnitLayer::Text(TextLayer::Lines) => "line",
            UnitLayer::Text(TextLayer::Sentences(_)) => "sentence",
            UnitLayer::Text(TextLayer::Clauses(..)) => "clause",
            UnitLayer::Text(TextLayer::Paragraphs) => "paragraph",
            UnitLayer::Text(TextLayer::Document) => "document",
            UnitLayer::Partition(_) => "partition",
            UnitLayer::Records(_) => "record",
        }
    }
}

/// The rule of `rules` named `given`, or `default` where none is given;
/// `what` names the rules in an error.
fn rule_named<T: Copy>(rules: &[(&str, T)], given: Option<&str>, what: &str, default: T) -> Result<T, String> {
    match given {
        None => Ok(default),
        Some(name) => match rules.iter().find(|(n, _)| *n == name) {
            Some(&(_, rule)) => Ok(rule),
            None => Err(format!("the {what}' rule is one of {}, not {name:?}", rules.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", "))),
        },
    }
}

/// The units of the text layer `layer` over `toks`, a lex of `bytes` with
/// its whitespace tokens or without them: the units are the same either
/// way, since a unit's end is read from the bytes between two significant
/// tokens. A unit's depth is the bracket depth its first token is at, and
/// its role [`Role::Plain`].
///
/// A stream of `TEXT_UNITS_A_PIECE` tokens or more is cut across the
/// cores, as `text_units_across_cores` cuts it; the units are the same
/// either way.
///
/// Where a token starts before the token before it ends, as a lens's cut
/// lists the words of a value after the value, the stream is cut over the
/// tokens that no earlier token contains, `outer_tokens`, so each unit
/// contains a nested token's outer token whole. The cut's own walk meets such a token
/// as it reads each token, `Nested`, and the stream is then cut again over
/// its outer tokens, so a lex, which nests none, is read once. The document
/// layer, which no walk reads, asks `nests`, across the cores for a long
/// stream.
#[must_use]
pub fn text_units(toks: &[Token], bytes: &[u8], layer: TextLayer) -> Vec<SuperToken> {
    if layer == TextLayer::Document {
        return if nests(toks) { one_unit(&outer_tokens(toks)) } else { one_unit(toks) };
    }
    match text_units_across_cores(toks, bytes, layer, TEXT_UNITS_A_PIECE) {
        Ok(units) => units,
        Err(Nested) => text_units(&outer_tokens(toks), bytes, layer),
    }
}

/// The units [`text_units`] cuts, read in one walk on one thread, which the
/// cut across the cores is held to.
#[doc(hidden)]
#[must_use]
pub fn text_units_walked(toks: &[Token], bytes: &[u8], layer: TextLayer) -> Vec<SuperToken> {
    if toks.windows(2).any(|w| w[1].start() < w[0].end()) {
        return text_units_walked(&outer_tokens(toks), bytes, layer);
    }
    text_units_between(toks, bytes, layer, 0..toks.len(), 0).expect("a stream that nests no token is walked through").0
}

/// What a walk of the cut meets where the stream nests: a token that starts
/// before the token before it ends, or before the significant token before
/// the walk's first token ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Nested;

/// Tokens one piece of `nests` reads, at the least: a stream with fewer than
/// three pieces of this many is read on one thread.
const NESTS_A_PIECE: usize = 1 << 16;

/// Whether a token of `toks` starts before the token before it ends, which a
/// lex never holds and a lens's cut that lists a value's words after the
/// value does; read across the cores for a stream of three pieces or more.
fn nests(toks: &[Token]) -> bool {
    let pieces = toks.len() / NESTS_A_PIECE;
    if pieces < 3 {
        return toks.windows(2).any(|w| w[1].start() < w[0].end());
    }
    let mut found = vec![false; pieces];
    let plan = crate::filled::plan_taking(pieces, NESTS_A_PIECE);
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut found, 1, |base, slots| {
        for (k, slot) in slots.iter_mut().enumerate() {
            let j = base + k;
            let (lo, hi) = ((toks.len() * j / pieces).max(1), toks.len() * (j + 1) / pieces);
            *slot = (lo..hi).any(|i| toks[i].start() < toks[i - 1].end());
        }
    });
    found.contains(&true)
}

/// The tokens of `toks` that no token before them holds: a token that starts
/// before an earlier token ends is left out, as the words a lens's cut lists
/// inside a value after the value are.
fn outer_tokens(toks: &[Token]) -> Vec<Token> {
    let mut end = 0;
    toks.iter()
        .filter(|t| {
            let outer = t.start() >= end;
            end = end.max(t.end());
            outer
        })
        .cloned()
        .collect()
}

/// Tokens one piece of `text_units_across_cores` holds, at the least: a
/// stream with fewer than three pieces of this many is cut on one thread.
const TEXT_UNITS_A_PIECE: usize = 16 * 1024;

/// About how many nanoseconds a token takes a text layer's cut on one
/// thread, which only says how the pieces are shared.
const TEXT_UNITS_TOKEN_NS: usize = 8;

/// The units of `layer` over the tokens `range` of `toks`, cut as
/// [`text_units`] cuts the whole stream, the range's first token starting a
/// unit, from bracket depth `depth`; and the depth the range ends at; or
/// [`Nested`] where the walk meets a token that nests. The space before the
/// range's first token is read back to the significant token before it, so
/// a range starting where a unit of the whole stream starts cuts the units
/// of the whole there.
fn text_units_between(toks: &[Token], bytes: &[u8], layer: TextLayer, range: std::ops::Range<usize>, mut depth: u64) -> Result<(Vec<SuperToken>, u64), Nested> {
    let mut out = Vec::new();
    let mut first: Option<usize> = None;
    let mut last = 0usize;
    let mut unit_depth = depth;
    let mut prev: Option<usize> = (0..range.start).rev().find(|&k| toks[k].is_significant());
    let mut open = Opened::Nothing;
    for i in range {
        let t = &toks[i];
        if i > 0 && t.start() < toks[i - 1].end() {
            return Err(Nested);
        }
        if !t.is_significant() {
            continue;
        }
        let text = &bytes[t.span()];
        let gap = match prev {
            Some(p) if toks[p].end() > t.start() => return Err(Nested),
            Some(p) => &bytes[toks[p].end()..t.start()],
            None => &bytes[..0],
        };
        if let Some(f) = first
            && ends_before(layer, open, gap, text)
        {
            out.push(SuperToken { start: toks[f].start(), end: toks[last].end(), depth: unit_depth, role: Role::Plain });
            first = None;
        }
        if matches!(t.kind, TokenKind::Close(_)) && t.mate().is_some() {
            depth = depth.saturating_sub(1);
        }
        if first.is_none() {
            first = Some(i);
            unit_depth = depth;
        }
        last = i;
        if matches!(t.kind, TokenKind::Open(_)) && t.mate().is_some() {
            depth += 1;
        }
        open = opened_by(open, t, text, gap, prev.map(|p| (&toks[p], &bytes[toks[p].span()])));
        prev = Some(i);
    }
    if let Some(f) = first {
        out.push(SuperToken { start: toks[f].start(), end: toks[last].end(), depth: unit_depth, role: Role::Plain });
    }
    Ok((out, depth))
}

/// The first token of `range` before which a unit of `layer` ends, read as
/// [`text_units`] reads the whole stream, or [`Nested`] where the walk meets
/// a token that nests first. What the tokens before a token leave open
/// depends on them only back to the last token that is no punctuation,
/// quoted text or closing bracket, which leaves nothing open, so the walk
/// starts at the last such token before the range, or at the stream's start
/// where there is none. A walk that finds no end has read every token of the
/// range.
fn text_cut_in(toks: &[Token], bytes: &[u8], layer: TextLayer, range: std::ops::Range<usize>) -> Result<Option<usize>, Nested> {
    let leaves_nothing = |t: &Token| t.is_significant() && !matches!(t.kind, TokenKind::Punct | TokenKind::Quoted | TokenKind::Close(_));
    let mut prev = (0..range.start).rev().find(|&k| leaves_nothing(&toks[k]));
    let mut open = Opened::Nothing;
    for k in prev.map_or(0, |b| b + 1)..range.end {
        let t = &toks[k];
        if k > 0 && t.start() < toks[k - 1].end() {
            return Err(Nested);
        }
        if !t.is_significant() {
            continue;
        }
        let text = &bytes[t.span()];
        let gap = match prev {
            Some(p) if toks[p].end() > t.start() => return Err(Nested),
            Some(p) => &bytes[toks[p].end()..t.start()],
            None => &bytes[..0],
        };
        if prev.is_some() && k >= range.start && ends_before(layer, open, gap, text) {
            return Ok(Some(k));
        }
        open = opened_by(open, t, text, gap, prev.map(|p| (&toks[p], &bytes[toks[p].span()])));
        prev = Some(k);
    }
    Ok(None)
}

/// The one unit of `toks` that a layer with no unit ending anywhere in them
/// reads: from the first significant token to the last, at depth 0, or none
/// where no token is significant.
fn one_unit(toks: &[Token]) -> Vec<SuperToken> {
    let mut significant = toks.iter().filter(|t| t.is_significant());
    match (significant.next(), significant.next_back()) {
        (Some(first), last) => vec![SuperToken { start: first.start(), end: last.unwrap_or(first).end(), depth: 0, role: Role::Plain }],
        (None, _) => Vec::new(),
    }
}

/// The units [`text_units`] cuts over `toks`, cut across the cores: the
/// tokens cut into windows of about `piece` tokens end to end, each window's
/// first place where a unit of the whole stream starts found by
/// `text_cut_in` on a core of its own; the stream cut into pieces at those
/// places, each piece cut on its own core from [`PIECE_DEPTH`], and the
/// pieces' units placed end to end, each unit's depth moved to the depth the
/// pieces before it leave, as `units_across_cores` moves them. The windows
/// cover the stream, so where none holds such a place no unit ends anywhere,
/// and the stream is one unit, `one_unit`'s. A stream of fewer than three
/// windows, or cut into fewer than three pieces, is cut on one thread.
///
/// The pieces cover the stream, and a window that finds no place has read
/// every token of it, so every token is read by some walk: where any walk
/// meets a token that nests, the cut is [`Nested`].
fn text_units_across_cores(toks: &[Token], bytes: &[u8], layer: TextLayer, piece: usize) -> Result<Vec<SuperToken>, Nested> {
    let piece = piece.max(1);
    let wanted = toks.len() / piece;
    if wanted < 3 {
        return text_units_between(toks, bytes, layer, 0..toks.len(), 0).map(|(units, _depth)| units);
    }
    let windows: Vec<std::ops::Range<usize>> = (0..wanted).map(|j| toks.len() * j / wanted..toks.len() * (j + 1) / wanted).collect();
    let mut found: Vec<Result<Option<usize>, Nested>> = vec![Ok(None); windows.len()];
    let plan = crate::filled::plan_taking(windows.len(), piece * TEXT_UNITS_TOKEN_NS);
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut found, 1, |base, slots| {
        for (k, slot) in slots.iter_mut().enumerate() {
            *slot = text_cut_in(toks, bytes, layer, windows[base + k].clone());
        }
    });
    let found: Vec<Option<usize>> = found.into_iter().collect::<Result<_, _>>()?;
    if found.iter().all(Option::is_none) {
        return Ok(one_unit(toks));
    }
    let mut cuts = vec![0usize];
    cuts.extend(found.into_iter().flatten());
    cuts.push(toks.len());
    if cuts.len() < 4 {
        return text_units_between(toks, bytes, layer, 0..toks.len(), 0).map(|(units, _depth)| units);
    }
    let ranges: Vec<std::ops::Range<usize>> = cuts.windows(2).map(|w| w[0]..w[1]).collect();
    debug_assert!(ranges.iter().all(|r| r.len() < PIECE_DEPTH as usize), "a piece holds fewer tokens than its starting depth");
    let plan = crate::filled::plan_taking(ranges.len(), toks.len() / ranges.len() * TEXT_UNITS_TOKEN_NS);
    let mut pieces: Vec<Result<(Vec<SuperToken>, u64), Nested>> = vec![Ok((Vec::new(), u64::from(PIECE_DEPTH))); ranges.len()];
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut pieces, 1, |base, slots| {
        for (k, slot) in slots.iter_mut().enumerate() {
            *slot = text_units_between(toks, bytes, layer, ranges[base + k].clone(), u64::from(PIECE_DEPTH));
        }
    });
    let pieces: Vec<(Vec<SuperToken>, u64)> = pieces.into_iter().collect::<Result<_, _>>()?;
    let mut out = Vec::with_capacity(pieces.iter().map(|(units, _)| units.len()).sum());
    let mut start = 0u64;
    let moved = |depth: u64, start: u64| depth + start - u64::from(PIECE_DEPTH);
    for (units, end) in pieces {
        out.extend(units.into_iter().map(|unit| SuperToken { depth: moved(unit.depth, start), ..unit }));
        start = moved(end, start);
    }
    Ok(out)
}

/// What the tokens read so far leave open for the next token to end a unit
/// before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opened {
    /// Nothing ends a unit before the next token but a line end or a blank
    /// line.
    Nothing,
    /// A sentence's mark, with any closing quotes and brackets right after
    /// it; `abbreviated` where the mark is a `.` right after a single capital
    /// letter or a word of [`ABBREVIATIONS`].
    Sentence { abbreviated: bool },
    /// A clause's mark: `strong` for a `;`, `:` or dash, not for a comma.
    Clause { strong: bool },
}

/// Whether a unit of `layer` ends before a token whose bytes are `next`,
/// `gap` the bytes between it and the significant token before it, and
/// `open` what the tokens before it leave open.
fn ends_before(layer: TextLayer, open: Opened, gap: &[u8], next: &[u8]) -> bool {
    let line_ends = || gap.iter().filter(|&&b| b == b'\n').count();
    match layer {
        TextLayer::Lines => gap.contains(&b'\n'),
        TextLayer::Paragraphs => line_ends() >= 2,
        TextLayer::Document => false,
        TextLayer::Sentences(rule) => !gap.is_empty() && (sentence_ends(rule, open, gap, next) || line_ends() >= 2),
        TextLayer::Clauses(rule, clause) => {
            !gap.is_empty() && (sentence_ends(rule, open, gap, next) || clause_ends(clause, open) || line_ends() >= 2)
        }
    }
}

/// Whether a sentence ends under `rule` before a token whose bytes are
/// `next`: by `open`, what the tokens before it leave open, or by a line end
/// in `gap`, the space before it.
fn sentence_ends(rule: SentenceRule, open: Opened, gap: &[u8], next: &[u8]) -> bool {
    let by_line = rule.line_ends == LineEnd::BeforeNoLowercase && gap.contains(&b'\n') && !begins_lowercase(next);
    let by_mark = match open {
        Opened::Sentence { abbreviated } => match rule.marks {
            SentenceEnd::Marks => true,
            SentenceEnd::MarksThenNoLowercase => !begins_lowercase(next),
            SentenceEnd::MarksNotAbbreviated => !abbreviated && !begins_lowercase(next),
        },
        Opened::Nothing | Opened::Clause { .. } => false,
    };
    by_mark || by_line
}

/// Whether `open` ends a clause under `rule` before a token space comes
/// before.
fn clause_ends(rule: ClauseEnd, open: Opened) -> bool {
    match open {
        Opened::Clause { strong } => strong || rule == ClauseEnd::EveryMark,
        Opened::Nothing | Opened::Sentence { .. } => false,
    }
}

/// What a token leaves open after the tokens before it left `open`: `t`
/// the token, `text` its bytes, `gap` the bytes between it and `before`, the
/// significant token before it with its bytes.
fn opened_by(open: Opened, t: &Token, text: &[u8], gap: &[u8], before: Option<(&Token, &[u8])>) -> Opened {
    let spaced = !gap.is_empty();
    let opens_a_line = before.is_none() || gap.contains(&b'\n');
    let after_mark = matches!(open, Opened::Sentence { .. }) && !spaced;
    if after_mark && closes_around_a_mark(t, text) {
        return open;
    }
    match t.kind {
        TokenKind::Punct if closes_a_sentence(text) => {
            let abbreviated = !after_mark && !spaced && text == b"." && before.is_some_and(|(b, word)| matches!(b.kind, TokenKind::Word) && is_abbreviation(word));
            Opened::Sentence { abbreviated }
        }
        TokenKind::Quoted if quote_closes_a_sentence(text) => Opened::Sentence { abbreviated: false },
        TokenKind::Punct if COMMAS.contains(&text) => Opened::Clause { strong: false },
        TokenKind::Punct if STRONG_MARKS.contains(&text) => Opened::Clause { strong: true },
        TokenKind::Punct if !opens_a_line && (DASHES.contains(&text) || (spaced && text == b"-")) => Opened::Clause { strong: true },
        _ => Opened::Nothing,
    }
}

/// Whether `text` is a run of the marks a sentence closes with.
fn closes_a_sentence(mut text: &[u8]) -> bool {
    if text.is_empty() {
        return false;
    }
    while !text.is_empty() {
        match SENTENCE_MARKS.iter().find(|mark| text.starts_with(mark)) {
            Some(mark) => text = &text[mark.len()..],
            None => return false,
        }
    }
    true
}

/// Whether the token `t`, its bytes `text`, closes what a sentence's mark is
/// inside: a closing bracket, or a closing quote.
fn closes_around_a_mark(t: &Token, text: &[u8]) -> bool {
    matches!(t.kind, TokenKind::Close(_)) || (matches!(t.kind, TokenKind::Punct) && CLOSING_QUOTES.contains(&text))
}

/// Whether the quoted text `text`, its quotes with it, closes on a
/// sentence's mark: the bytes before its closing quote's character end with
/// one.
fn quote_closes_a_sentence(text: &[u8]) -> bool {
    match text.iter().rposition(|&b| b & 0xC0 != 0x80) {
        Some(closing) => SENTENCE_MARKS.iter().any(|mark| text[..closing].ends_with(mark)),
        None => false,
    }
}

/// Whether `word` is a single capital letter or a word of
/// [`ABBREVIATIONS`].
fn is_abbreviation(word: &[u8]) -> bool {
    (word.len() == 1 && word[0].is_ascii_uppercase()) || ABBREVIATIONS.iter().any(|a| a.as_bytes() == word)
}

/// Whether `text` begins with a lowercase letter: a first byte that is not
/// UTF-8 begins no letter.
fn begins_lowercase(text: &[u8]) -> bool {
    match text.first() {
        Some(b) if b.is_ascii() => b.is_ascii_lowercase(),
        Some(_) => {
            let head = &text[..text.len().min(4)];
            let read = match std::str::from_utf8(head) {
                Ok(s) => s,
                Err(e) => std::str::from_utf8(&head[..e.valid_up_to()]).expect("the bytes before valid_up_to are UTF-8"),
            };
            read.chars().next().is_some_and(char::is_lowercase)
        }
        None => false,
    }
}

/// What a block of a prose text is, as [`prose_blocks`] reads it from what
/// its lines open with.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    /// Lines of text: a line no other block takes, and the lines after it
    /// up to a blank line or a line that opens another block.
    Paragraph,
    /// A list item: a line opening with `-`, `*` or `+`, or with digits and
    /// `.` or `)`, before a space, and the lines after it up to a blank line
    /// or a line that opens another block.
    Item,
    /// A heading of the level given, 1 to 6: a line opening with that many
    /// `#` before a space, or a paragraph underlined by a line of `=` (level
    /// 1) or of `-` (level 2) right after it.
    Heading(u8),
    /// A line of three or more `-`, `*` or `_` alone, with or without spaces
    /// between them, that underlines no paragraph.
    Rule,
    /// Fenced code: a line opening with a fence, a run of three or more `` ` ``
    /// or `~` with no space between them, and the lines after it up to a
    /// line of only a run of the same mark at least as long, or to the
    /// text's end. A run of backticks with a backtick after it on its line
    /// is no fence. No line inside is read as another block.
    Code,
}

/// A block of a prose text: its unit and what it is.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    /// The block's unit, from its first significant token to its last, at
    /// depth 0 with the role [`Role::Plain`].
    pub unit: SuperToken,
    /// What the block is.
    pub kind: BlockKind,
}

/// What a line of a prose text opens with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LineOpens {
    /// A heading's run of one to six `#` before a space or the line's end.
    Heading(u8),
    /// A list item's marker before a space or the line's end.
    Item,
    /// A run of one mark, `=`, `-`, `*` or `_`, alone on the line: the mark,
    /// how many there are, and whether no space is between them.
    Rule { mark: u8, run: usize, joined: bool },
    /// A fence, a run of three or more `` ` `` or `~` with no space between
    /// them and, for backticks, no backtick after them on the line: the mark,
    /// how many there are, and whether the run is the whole line.
    Fence { mark: u8, run: usize, alone: bool },
    /// Anything else.
    Text,
}

/// What `line`, a line's significant tokens over `bytes`, opens with.
fn line_opens(line: &[&Token], bytes: &[u8]) -> LineOpens {
    let text = |t: &Token| &bytes[t.span()];
    let joined = |a: &Token, b: &Token| a.end() == b.start();
    // Whether a space or the line's end follows the line's token `i`.
    let spaced_after = |i: usize| i + 1 >= line.len() || !joined(line[i], line[i + 1]);
    let first = text(line[0]);
    if let &[mark @ (b'`' | b'~')] = first {
        let run = 1 + line.windows(2).take_while(|w| text(w[1]) == first && joined(w[0], w[1])).count();
        let ticked = mark == b'`' && line[run..].iter().any(|t| text(t).contains(&b'`'));
        if run >= 3 && !ticked {
            return LineOpens::Fence { mark, run, alone: run == line.len() };
        }
    }
    if let &[mark @ (b'=' | b'-' | b'*' | b'_')] = first
        && line.iter().all(|t| text(t) == first)
    {
        return LineOpens::Rule { mark, run: line.len(), joined: line.windows(2).all(|w| joined(w[0], w[1])) };
    }
    let hashes = line.iter().take_while(|t| text(t) == b"#").count();
    if (1..=6).contains(&hashes) && line[..hashes].windows(2).all(|w| joined(w[0], w[1])) && spaced_after(hashes - 1) {
        return LineOpens::Heading(hashes as u8);
    }
    let bullet = matches!(first, b"-" | b"*" | b"+") && spaced_after(0);
    let numbered = line.len() >= 2
        && matches!(line[0].kind, TokenKind::Number)
        && first.len() <= 9
        && first.iter().all(u8::is_ascii_digit)
        && joined(line[0], line[1])
        && matches!(text(line[1]), b"." | b")")
        && spaced_after(1);
    if bullet || numbered { LineOpens::Item } else { LineOpens::Text }
}

/// The blocks of a prose text, the significant tokens of `toks`, a lex of
/// `bytes`, read grammar-free from what each line opens with, in one walk:
/// each paragraph, list item, heading, rule and fenced code block, as
/// [`BlockKind`] says them. A blank line, a list item's marker, a heading's
/// `#`, a rule and a fence end a block; a heading of `#` is its one line; a
/// line of `=` or `-` right after a paragraph's line makes the paragraph a
/// heading, the line with it; a line right after a paragraph's or an item's
/// line, with no blank line between them, goes on in that block; and every
/// line after a fence goes on in its code block up to the closing fence.
/// Every significant token is in one block. A stream whose tokens nest is
/// read over its outer tokens.
#[doc(hidden)]
#[must_use]
pub fn prose_blocks(toks: &[Token], bytes: &[u8]) -> Vec<Block> {
    let outer;
    let toks = if nests(toks) {
        outer = outer_tokens(toks);
        &outer[..]
    } else {
        toks
    };
    let sig: Vec<&Token> = toks.iter().filter(|t| t.is_significant()).collect();
    let unit = |first: usize, last: usize| SuperToken { start: sig[first].start(), end: sig[last].end(), depth: 0, role: Role::Plain };
    // The bytes between the significant token `k` and the one before it.
    let gap = |k: usize| if k == 0 { &bytes[..0] } else { &bytes[sig[k - 1].end()..sig[k].start()] };
    // Puts out the block `open` holds, where it holds one.
    let close = |out: &mut Vec<Block>, open: &mut Option<(usize, usize, BlockKind)>| {
        if let Some((first, last, kind)) = open.take() {
            out.push(Block { unit: unit(first, last), kind });
        }
    };
    let mut out = Vec::new();
    // The block the lines so far leave open: its first and its last token,
    // and what it is.
    let mut open: Option<(usize, usize, BlockKind)> = None;
    // The fence of the code block open, its mark and its run, where one is.
    let mut fence: Option<(u8, usize)> = None;
    let mut k = 0;
    while k < sig.len() {
        let blank = gap(k).iter().filter(|&&b| b == b'\n').count() >= 2;
        let mut next = k + 1;
        while next < sig.len() && !gap(next).contains(&b'\n') {
            next += 1;
        }
        let last = next - 1;
        let opens = line_opens(&sig[k..next], bytes);
        if let Some((mark, run)) = fence {
            if let Some((_, end, _)) = open.as_mut() {
                *end = last;
            }
            if matches!(opens, LineOpens::Fence { mark: closing, run: length, alone: true } if closing == mark && length >= run) {
                close(&mut out, &mut open);
                fence = None;
            }
            k = next;
            continue;
        }
        let paragraph_open = matches!(open, Some((_, _, BlockKind::Paragraph)));
        let underlined = |mark: u8, joined: bool| !blank && joined && matches!(mark, b'=' | b'-') && paragraph_open;
        match opens {
            LineOpens::Fence { mark, run, .. } => {
                close(&mut out, &mut open);
                open = Some((k, last, BlockKind::Code));
                fence = Some((mark, run));
            }
            LineOpens::Heading(level) => {
                close(&mut out, &mut open);
                out.push(Block { unit: unit(k, last), kind: BlockKind::Heading(level) });
            }
            LineOpens::Item => {
                close(&mut out, &mut open);
                open = Some((k, last, BlockKind::Item));
            }
            LineOpens::Rule { mark, joined, .. } if underlined(mark, joined) => {
                if let Some((first, _, _)) = open.take() {
                    out.push(Block { unit: unit(first, last), kind: BlockKind::Heading(if mark == b'=' { 1 } else { 2 }) });
                }
            }
            LineOpens::Rule { mark, run, .. } if run >= 3 && mark != b'=' => {
                close(&mut out, &mut open);
                out.push(Block { unit: unit(k, last), kind: BlockKind::Rule });
            }
            LineOpens::Rule { .. } | LineOpens::Text => {
                let goes_on = !blank && matches!(open, Some((_, _, BlockKind::Paragraph | BlockKind::Item)));
                match open.as_mut() {
                    Some((_, end, _)) if goes_on => *end = last,
                    _ => {
                        close(&mut out, &mut open);
                        open = Some((k, last, BlockKind::Paragraph));
                    }
                }
            }
        }
        k = next;
    }
    close(&mut out, &mut open);
    out
}

/// The lists of `blocks`, blocks [`prose_blocks`] reads, in order: each run
/// of list items with no other block between them one unit, from the first
/// item's start to the last one's end, and every other block a unit of its
/// own.
#[doc(hidden)]
#[must_use]
pub fn prose_lists(blocks: &[Block]) -> Vec<SuperToken> {
    let mut out: Vec<SuperToken> = Vec::new();
    let mut listing = false;
    for block in blocks {
        let item = block.kind == BlockKind::Item;
        match out.last_mut() {
            Some(list) if item && listing => list.end = block.unit.end,
            _ => out.push(block.unit.clone()),
        }
        listing = item;
    }
    out
}

/// The sections of `blocks`, blocks [`prose_blocks`] reads, in order: each
/// heading with the blocks after it up to the next heading of any level one
/// unit, its depth the heading's level, and the blocks before the first
/// heading one unit at depth 0. A section of a coarser level is a run of
/// these units, from one at its level to the next at its level or a lower
/// number.
#[doc(hidden)]
#[must_use]
pub fn prose_sections(blocks: &[Block]) -> Vec<SuperToken> {
    let mut out: Vec<SuperToken> = Vec::new();
    for block in blocks {
        match (block.kind, out.last_mut()) {
            (BlockKind::Heading(level), _) => out.push(SuperToken { depth: u64::from(level), ..block.unit.clone() }),
            (_, Some(section)) => section.end = block.unit.end,
            (_, None) => out.push(block.unit.clone()),
        }
    }
    out
}

/// What an item of code is, as [`code_items`] reads it from its head and
/// the braces around it.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    /// A head with a parameter group before a braced body, outside any
    /// function's or macro's body: a function, or a method inside a
    /// container.
    Function,
    /// A head with a braced body and no parameter group, outside any
    /// function's or macro's body: a type, an impl, a class, a module.
    Container,
    /// Any other item: a statement, a declaration with no body or with a
    /// macro's body, or any item inside a function's or a macro's body or
    /// inside a brace group that is part of an item.
    Statement,
    /// A run of comments where an item may start, with no blank line between
    /// them: a comment opening with `//`, or with `#` before a space or its
    /// line's end, runs to its line's end, and one opening with `/*` to the
    /// next `*/` or the text's end. The run right before an item is its doc
    /// comment.
    Comment,
    /// An attribute where an item may start: a `#` joined to a square group,
    /// or to a `!` joined to one, as Rust writes an attribute, or an `@`
    /// joined to a word, with the dots and words joined after it and a paren
    /// group joined to them, as Python writes a decorator and Java an
    /// annotation.
    Attribute,
}

/// An item of code: its unit, its depth the braces around it, and what it
/// is.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// The item's unit, from its first significant token to its last, its
    /// depth the paired braces around it, with the role [`Role::Plain`].
    pub unit: SuperToken,
    /// What the item is.
    pub kind: ItemKind,
}

/// An item [`code_items`] has open at one brace depth.
struct OpenItem {
    /// Its first significant token.
    first: usize,
    /// Whether its head, before any body, has a parameter group: a paren
    /// group right after a word, or right after the `>` that closes an angle
    /// group of the head, inside no other paren, square or angle group of the
    /// head; and not one right after the item's first token, a word, with a
    /// word right after its close, as `pub(crate)` is before `struct`.
    params: bool,
    /// How many paren and square groups of its head are open.
    groups: u32,
    /// How many angle groups of its head are open: a `<` joined to the word
    /// before it, up to its `>`, a `>` after `-` or `=` closing none.
    angles: u32,
    /// The `>` that last closed the head's angle groups.
    generic_end: Option<usize>,
    /// Whether its head has a `=` joined to no mark, outside its paren,
    /// square and angle groups: what follows it is a value, whose braces open
    /// no body.
    valued: bool,
    /// Whether it has a braced body.
    body: bool,
    /// Whether its body opens right after a `!` joined to a word, or after a
    /// word after one, as a macro's does.
    macro_body: bool,
    /// Whether it is inside a function's or a macro's body, or inside a brace
    /// group that is part of an item.
    in_function: bool,
}

/// The last token of the run of comments that starts at the significant
/// token `i` of `sig`, a lex of `bytes`, as [`ItemKind::Comment`] says a
/// run; `None` where no comment starts there.
fn comment_run(sig: &[&Token], bytes: &[u8], i: usize) -> Option<usize> {
    let text = |k: usize| &bytes[sig[k].span()];
    // Whether the token after `k` is joined to it, with no space between.
    let joined = |k: usize| k + 1 < sig.len() && sig[k].end() == sig[k + 1].start();
    // The line ends between the token `k` and the one after it.
    let breaks = |k: usize| bytes[sig[k].end()..sig[k + 1].start()].iter().filter(|&&b| b == b'\n').count();
    // The last token of the comment that opens at `k`, where one opens there.
    let comment = |k: usize| {
        let line_end = || {
            let mut end = k;
            while end + 1 < sig.len() && breaks(end) == 0 {
                end += 1;
            }
            end
        };
        match text(k) {
            b"/" if joined(k) && text(k + 1) == b"/" => Some(line_end()),
            b"/" if joined(k) && text(k + 1) == b"*" => Some(match (k + 2..sig.len() - 1).find(|&m| text(m) == b"*" && joined(m) && text(m + 1) == b"/") {
                Some(star) => star + 1,
                None => sig.len() - 1,
            }),
            b"#" if !joined(k) => Some(line_end()),
            _ => None,
        }
    };
    let mut end = comment(i)?;
    while end + 1 < sig.len() && breaks(end) < 2 {
        match comment(end + 1) {
            Some(more) => end = more,
            None => break,
        }
    }
    Some(end)
}

/// The run of comments or the attribute that starts at the significant
/// token `i` of `sig`, a lex of `bytes`, where an item may start, as
/// [`ItemKind::Comment`] and [`ItemKind::Attribute`] say them: its last
/// token and its kind; `None` where neither starts there.
fn comment_or_attribute(sig: &[&Token], bytes: &[u8], i: usize) -> Option<(usize, ItemKind)> {
    use crate::token::BracketKind;
    if let Some(end) = comment_run(sig, bytes, i) {
        return Some((end, ItemKind::Comment));
    }
    let text = |k: usize| &bytes[sig[k].span()];
    // Whether the token after `k` is joined to it, with no space between.
    let joined = |k: usize| k + 1 < sig.len() && sig[k].end() == sig[k + 1].start();
    let opens = |k: usize, bracket: BracketKind| k < sig.len() && sig[k].kind == TokenKind::Open(bracket) && sig[k].mate().is_some();
    match text(i) {
        b"#" if joined(i) => {
            let square = if text(i + 1) == b"!" && joined(i + 1) { i + 2 } else { i + 1 };
            opens(square, BracketKind::Square).then(|| (group_end(sig, square, BracketKind::Square), ItemKind::Attribute))
        }
        b"@" if joined(i) && sig[i + 1].kind == TokenKind::Word => {
            let mut end = i + 1;
            while joined(end) && text(end + 1) == b"." && joined(end + 1) && sig[end + 2].kind == TokenKind::Word {
                end += 2;
            }
            if joined(end) && opens(end + 1, BracketKind::Paren) {
                end = group_end(sig, end + 1, BracketKind::Paren);
            }
            Some((end, ItemKind::Attribute))
        }
        _ => None,
    }
}

/// The significant token of `sig` that closes the group of `bracket` that
/// opens at `open`: the first close of its kind the lexer pairs once every
/// group opened after it has closed, or the last token where none does.
fn group_end(sig: &[&Token], open: usize, bracket: crate::token::BracketKind) -> usize {
    let mut depth = 0usize;
    for (k, t) in sig.iter().enumerate().skip(open) {
        if t.mate().is_none() {
            continue;
        }
        if t.kind == TokenKind::Open(bracket) {
            depth += 1;
        } else if t.kind == TokenKind::Close(bracket) {
            depth -= 1;
            if depth == 0 {
                return k;
            }
        }
    }
    sig.len() - 1
}

/// The items of code over `toks`, a lex of `bytes`, read grammar-free from
/// the braces the lexer pairs, in one walk, each depth's items in order of
/// their starts and an item before the items inside it. Where an item may
/// start, at a depth's first significant token and right after an item at
/// that depth ends, a run of comments or an attribute is an item of its own,
/// as [`ItemKind::Comment`] and [`ItemKind::Attribute`] say them, and its
/// brackets open and close no depth; a comment inside an item is part of the
/// item, and its marks and brackets shape nothing; any other item starts at
/// its own first token and ends at a `;` at its depth outside its head's
/// paren and square
/// groups, at the close of the braced body it opened, or right before the
/// close of the braces around it. A brace opens the item's body where it is
/// outside the head's paren and square groups, after no `=` at the head's
/// own level, and not right after `::`; any other brace group is part of the
/// item, the items inside it a depth below and read as a function body's
/// are. Its kind is [`ItemKind`]'s, read
/// from its head's parameter group and its body; keywords are not read. A
/// stream whose tokens nest is read over its outer tokens.
#[doc(hidden)]
#[must_use]
pub fn code_items(toks: &[Token], bytes: &[u8]) -> Vec<Item> {
    use crate::token::BracketKind;
    let outer;
    let toks = if nests(toks) {
        outer = outer_tokens(toks);
        &outer[..]
    } else {
        toks
    };
    let sig: Vec<&Token> = toks.iter().filter(|t| t.is_significant()).collect();
    let unit = |first: usize, last: usize, depth: usize| SuperToken { start: sig[first].start(), end: sig[last].end(), depth: depth as u64, role: Role::Plain };
    let close = |open: OpenItem, last: usize, depth: usize| {
        let kind = match (open.in_function || open.macro_body, open.body, open.params) {
            (false, true, true) => ItemKind::Function,
            (false, true, false) => ItemKind::Container,
            _ => ItemKind::Statement,
        };
        Item { unit: unit(open.first, last, depth), kind }
    };
    let text = |k: usize| &bytes[sig[k].span()];
    // Whether the token after `k` is joined to it, with no space between.
    let joined = |k: usize| k + 1 < sig.len() && sig[k].end() == sig[k + 1].start();
    // Whether the paren group that opens at `i`, right after the item's first
    // token at `first`, has a word right after its close: a qualifier of the
    // head, as `pub(crate)` is before `struct`, and no parameter group.
    let qualifier = |first: usize, i: usize| {
        first + 1 == i && {
            let end = group_end(&sig, i, BracketKind::Paren);
            end + 1 < sig.len() && sig[end + 1].kind == TokenKind::Word
        }
    };
    let mut out = Vec::new();
    // The item open at each depth, whether that depth is inside a function's
    // or a macro's body, and whether its braces opened the body of the item
    // around them.
    let mut levels: Vec<Option<OpenItem>> = vec![None];
    let mut function_body = vec![false];
    let mut bodies = vec![false];
    let mut i = 0;
    while i < sig.len() {
        let t = sig[i];
        if matches!(t.kind, TokenKind::Close(BracketKind::Brace)) && t.mate().is_some() && levels.len() > 1 {
            let inner = levels.len() - 1;
            if let Some(open) = levels.pop().flatten() {
                out.push(close(open, i - 1, inner));
            }
            function_body.pop();
            let depth = levels.len() - 1;
            if bodies.pop() == Some(true)
                && let Some(open) = levels[depth].take()
            {
                out.push(close(open, i, depth));
            }
            i += 1;
            continue;
        }
        let depth = levels.len() - 1;
        if levels[depth].is_none() {
            if let Some((last, kind)) = comment_or_attribute(&sig, bytes, i) {
                out.push(Item { unit: unit(i, last, depth), kind });
                i = last + 1;
                continue;
            }
            levels[depth] = Some(OpenItem {
                first: i,
                params: false,
                groups: 0,
                angles: 0,
                generic_end: None,
                valued: false,
                body: false,
                macro_body: false,
                in_function: function_body[depth],
            });
        } else if let Some(last) = comment_run(&sig, bytes, i) {
            i = last + 1;
            continue;
        }
        let after_word = i > 0 && sig[i - 1].kind == TokenKind::Word;
        // Whether the token before is a mark joined to this one.
        let mark_before = i > 0 && joined(i - 1) && sig[i - 1].kind == TokenKind::Punct;
        match t.kind {
            TokenKind::Open(BracketKind::Brace) if t.mate().is_some() => {
                let path = i > 0 && (text(i - 1).ends_with(b"::") || (i > 1 && text(i - 1) == b":" && joined(i - 2) && text(i - 2) == b":"));
                let opens_body = !path && levels[depth].as_ref().is_some_and(|open| !open.body && open.groups == 0 && !open.valued);
                let macro_body = (i > 1 && text(i - 1) == b"!" && joined(i - 2) && sig[i - 2].kind == TokenKind::Word)
                    || (i > 2 && after_word && text(i - 2) == b"!" && joined(i - 3) && sig[i - 3].kind == TokenKind::Word);
                let params = levels[depth].as_ref().is_some_and(|open| open.params);
                if opens_body && let Some(open) = levels[depth].as_mut() {
                    open.body = true;
                    open.macro_body = macro_body;
                }
                levels.push(None);
                bodies.push(opens_body);
                function_body.push(function_body[depth] || !opens_body || params || macro_body);
            }
            TokenKind::Open(kind @ (BracketKind::Paren | BracketKind::Square)) => {
                if let Some(open) = levels[depth].as_mut().filter(|open| !open.body) {
                    let named = after_word || (i > 0 && open.generic_end == Some(i - 1));
                    open.params |= kind == BracketKind::Paren && open.groups == 0 && open.angles == 0 && named && !qualifier(open.first, i);
                    open.groups += 1;
                }
            }
            TokenKind::Close(BracketKind::Paren | BracketKind::Square) => {
                if let Some(open) = levels[depth].as_mut().filter(|open| !open.body) {
                    open.groups = open.groups.saturating_sub(1);
                }
            }
            TokenKind::Punct if text(i) == b";" => {
                if levels[depth].as_ref().is_some_and(|open| open.groups == 0)
                    && let Some(open) = levels[depth].take()
                {
                    out.push(close(open, i, depth));
                }
            }
            TokenKind::Punct => {
                if let Some(open) = levels[depth].as_mut().filter(|open| !open.body && open.groups == 0) {
                    match text(i) {
                        b"<" if after_word && joined(i - 1) => open.angles += 1,
                        b">" if open.angles > 0 && !(joined(i - 1) && matches!(text(i - 1), b"-" | b"=")) => {
                            open.angles -= 1;
                            if open.angles == 0 {
                                open.generic_end = Some(i);
                            }
                        }
                        b"=" if open.angles == 0 && !mark_before && !(joined(i) && sig[i + 1].kind == TokenKind::Punct) => open.valued = true,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    if let Some(last) = sig.len().checked_sub(1) {
        for depth in (0..levels.len()).rev() {
            if let Some(open) = levels[depth].take() {
                out.push(close(open, last, depth));
            }
        }
    }
    out.sort_by_key(|item| (item.unit.start, item.unit.depth));
    out
}

/// What a unit's echo is keyed by: two units of one key are one unit
/// returning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitKey {
    /// The unit's bytes as written.
    Text,
    /// The unit's bytes case folded, as the case group folds a text, so
    /// `Stop here.` and `STOP HERE.` are one key.
    Folded,
    /// The unit's significant tokens in order, each as its orbit under the
    /// group, as [`crate::orbit::canonical`] reads a token, the space between
    /// them left out: under the numeric group `size 0x10 here` and `size 16
    /// here` are one key.
    Orbit(crate::orbit::OrbitGroup),
}

/// Where the units before a unit hold its key, or its shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Earlier {
    /// The nearest earlier unit of the same key, by its index among the
    /// layer's units; `None` for the first unit of the key.
    pub nearest: Option<usize>,
    /// How many earlier units are of the same key.
    pub count: usize,
}

/// A unit's relations: to the earlier units it repeats, by its key and by
/// its shape; to the cuts on either side of it; and to the units of a layer
/// below it that it holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnitRelation {
    /// The earlier units of the unit's key.
    pub echo: Earlier,
    /// The earlier units whose significant tokens have the shape classes the
    /// unit's have, in order, as [`crate::shape::shape_class`] reads a
    /// token's.
    pub shape: Earlier,
    /// The seam strength of a cut before the unit's first byte, as
    /// [`crate::seam::SeamField::strength_at`] reads it; `None` for a unit at
    /// the input's first byte, which has no cut before it, and for an empty
    /// unit at its end, past the bytes the field reads.
    pub seam: Option<f32>,
    /// The binding of the cut between the unit and the next, in bits, in the
    /// pair field over the layer's units that
    /// [`crate::gravity::Readings::read_units`] reads; `None` at the last
    /// unit.
    pub bound: Option<f32>,
    /// What the unit holds of the layer below; `None` where no layer below
    /// is given.
    pub holds: Option<Composition>,
}

/// What a unit holds of a layer below it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Composition {
    /// The units of the layer below inside the unit, each starting at or
    /// after its start and ending at or before its end.
    pub units: usize,
    /// The units of the layer below that start inside the unit and end past
    /// it; a layer that nests in the unit's layer has none.
    pub crossing: usize,
    /// How many significant tokens the units inside hold, each unit's
    /// counted as [`TokenCounter`] counts them; `None` where no unit is
    /// inside.
    pub sizes: Option<Sizes>,
}

/// How many significant tokens the units a unit holds of a layer below hold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sizes {
    /// The fewest one holds.
    pub fewest: usize,
    /// The most one holds.
    pub most: usize,
    /// How many one holds on average.
    pub mean: f64,
}

/// The relations of `units`, one layer's units over `toks`, a lex of
/// `bytes`, in order of their starts: each unit's echo under `key` and its
/// shape among the units before it, as [`unit_echoes`] and [`unit_shapes`]
/// read them; the strength of the cut before it in the seam field of `bytes`
/// under the default settings; the binding of the cut after it in the pair
/// field over `units`; and, with `below`, another layer's units over the same
/// lex in order of their starts, what it holds of them, as
/// [`unit_composition`] reads it.
///
/// The strengths are read from `seam` where the caller holds that field, and
/// otherwise at the units' starts alone, as [`crate::seam::boundaries_at`]
/// reads them: the field's values there either way.
///
/// # Errors
///
/// [`Refused::Memory`] where the system refuses the room the keys, their
/// hashes, their table, the strengths or the relations take, each sized
/// before it fills.
pub fn unit_relations(
    units: &[SuperToken],
    toks: &[Token],
    bytes: &[u8],
    seam: Option<&crate::seam::SeamField>,
    key: UnitKey,
    below: Option<&[SuperToken]>,
) -> Result<Vec<UnitRelation>, Refused> {
    let echoes = unit_echoes(units, toks, bytes, key)?;
    let shapes = unit_shapes(units, toks, bytes)?;
    let binding = crate::gravity::unit_bindings(units, toks);
    let holds = match below {
        Some(below) => Some(unit_composition(units, below, toks)?),
        None => None,
    };
    let seams = match seam {
        Some(field) => {
            let mut seams = Vec::new();
            crate::spill::grow(&mut seams, units.len(), true)?;
            seams.extend(units.iter().map(|u| if u.start > 0 { field.boundary.get(u.start).copied() } else { None }));
            seams
        }
        None => {
            let mut starts = Vec::new();
            crate::spill::grow(&mut starts, units.len(), true)?;
            starts.extend(units.iter().map(|u| u.start));
            crate::seam::boundaries_at(bytes, &crate::seam::SeamConfig::default(), &starts)?
        }
    };
    let mut out = Vec::new();
    crate::spill::grow(&mut out, units.len(), true)?;
    out.extend((0..units.len()).map(|k| UnitRelation {
        echo: echoes[k],
        shape: shapes[k],
        seam: seams[k],
        bound: binding.get(k + 1).copied().flatten(),
        holds: holds.as_ref().map(|holds| holds[k]),
    }));
    Ok(out)
}

/// Each of `units`' place among the earlier units of its key under `key`:
/// the units over `toks`, a lex of `bytes`, in order of their starts. A
/// unit's tokens, which the key under an orbit reads, are the significant
/// tokens starting at or after its start and ending at or before its end, as
/// [`TokenCounter`] counts them. The keys are written and hashed across the
/// cores, and walked in the units' order on one.
///
/// # Errors
///
/// [`Refused::Memory`] where the system refuses the room the keys, their
/// hashes or their table take, each sized before it fills.
pub fn unit_echoes(units: &[SuperToken], toks: &[Token], bytes: &[u8], key: UnitKey) -> Result<Vec<Earlier>, Refused> {
    match key {
        UnitKey::Text => {
            let mut keys = Vec::new();
            crate::spill::grow(&mut keys, units.len(), true)?;
            keys.extend(units.iter().map(|u| &bytes[u.start..u.end]));
            earlier_of(&keys)
        }
        UnitKey::Folded => {
            let (folded, spans) = written_by_unit(units, |u, out: &mut Vec<u8>| fold_into(&bytes[u.start..u.end], out))?;
            earlier_of(&slices(&folded, &spans)?)
        }
        UnitKey::Orbit(group) => {
            let in_order = in_start_order(toks);
            let (forms, spans) = written_by_unit(units, |u, out: &mut Vec<u8>| {
                for t in held(toks, in_order, u) {
                    form_into(&bytes[t.span()], group, out)?;
                }
                Ok(())
            })?;
            earlier_of(&slices(&forms, &spans)?)
        }
    }
}

/// Each of `units`' place among the earlier units of its shape, the shape
/// classes of its significant tokens in order: the units over `toks`, a lex
/// of `bytes`, in order of their starts, each holding its tokens as
/// [`unit_echoes`] reads them, the classes written and hashed across the
/// cores.
///
/// # Errors
///
/// [`Refused::Memory`] where the system refuses the room the classes, their
/// hashes or their table take, each sized before it fills.
pub fn unit_shapes(units: &[SuperToken], toks: &[Token], bytes: &[u8]) -> Result<Vec<Earlier>, Refused> {
    let in_order = in_start_order(toks);
    let (classes, spans) = written_by_unit(units, |u, out: &mut Vec<u32>| {
        for t in held(toks, in_order, u) {
            crate::spill::grow(out, 1, false)?;
            out.push(crate::shape::shape_class(t.kind, &bytes[t.span()]));
        }
        Ok(())
    })?;
    earlier_of(&slices(&classes, &spans)?)
}

/// The run of `written` each of `spans` names, in order.
///
/// # Errors
///
/// [`Refused::Memory`] where the system refuses the room for one run a span.
fn slices<'w, T>(written: &'w [T], spans: &[std::ops::Range<usize>]) -> Result<Vec<&'w [T]>, Refused> {
    let mut out = Vec::new();
    crate::spill::grow(&mut out, spans.len(), true)?;
    out.extend(spans.iter().map(|r| &written[r.clone()]));
    Ok(out)
}

/// Units one leaf of [`unit_composition`] reads, at the least: fewer are
/// read on one thread.
const COMPOSITION_LEAF: usize = 1 << 11;

/// About how many nanoseconds one unit of [`unit_composition`] takes, which
/// only says how the leaves are shared.
const COMPOSITION_UNIT_NS: usize = 200;

/// What each of `units` holds of `below`, another layer's units over `toks`,
/// both in order of their starts: the units of `below` inside it, those that
/// start inside it and end past it, and the significant tokens those inside
/// hold, counted as [`TokenCounter`] counts them. The units are read in
/// leaves across the cores, and a unit below is counted where a unit holds
/// it, so nothing is kept but the result, sized before it fills.
///
/// # Errors
///
/// [`Refused::Memory`] where the system refuses the room the result takes.
pub fn unit_composition(units: &[SuperToken], below: &[SuperToken], toks: &[Token]) -> Result<Vec<Composition>, Refused> {
    let toks_in_order = in_start_order(toks);
    let below_in_order = below.windows(2).all(|w| w[0].start <= w[1].start);
    let mut out = Vec::new();
    crate::spill::grow(&mut out, units.len(), true)?;
    out.resize(units.len(), Composition { units: 0, crossing: 0, sizes: None });
    let read = |first: usize, slots: &mut [Composition]| {
        for (unit, slot) in units[first..].iter().zip(slots.iter_mut()) {
            *slot = composition_of(unit, below, toks, toks_in_order, below_in_order);
        }
    };
    if units.len() <= COMPOSITION_LEAF {
        read(0, &mut out);
    } else {
        let plan = crate::filled::plan_taking(units.len(), COMPOSITION_UNIT_NS);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut out, COMPOSITION_LEAF, read);
    }
    Ok(out)
}

/// What `unit` holds of `below`, units over `toks`: over units `in_order` of
/// their starts, read from the first starting at the unit's start, and
/// otherwise among every unit, each one inside counted by the significant
/// tokens it holds, read as [`held`] reads them.
fn composition_of(unit: &SuperToken, below: &[SuperToken], toks: &[Token], toks_in_order: bool, in_order: bool) -> Composition {
    // Over units in order of their starts, those after the first one starting
    // past the unit's end start past it too.
    let from = if in_order { below.partition_point(|b| b.start < unit.start) } else { 0 };
    let (mut inside, mut crossing, mut sum) = (0, 0, 0);
    let mut sizes: Option<Sizes> = None;
    for b in below[from..].iter().take_while(|b| !in_order || b.start <= unit.end) {
        if b.start < unit.start || b.start > unit.end {
            continue;
        }
        if b.end <= unit.end {
            let size = held(toks, toks_in_order, b).count();
            inside += 1;
            sum += size;
            sizes = Some(match sizes {
                Some(s) => Sizes { fewest: s.fewest.min(size), most: s.most.max(size), mean: 0.0 },
                None => Sizes { fewest: size, most: size, mean: 0.0 },
            });
        } else if b.start < unit.end {
            crossing += 1;
        }
    }
    Composition { units: inside, crossing, sizes: sizes.map(|s| Sizes { mean: sum as f64 / inside as f64, ..s }) }
}

/// Units one piece of [`written_by_unit`] writes, at the least: fewer than
/// three pieces of this many are written on one thread.
const KEYS_A_PIECE: usize = 1 << 11;

/// About how many nanoseconds one unit's key takes to write, which only says
/// how the pieces are shared.
const KEY_UNIT_NS: usize = 400;

/// Keys one leaf of the hashes [`earlier_of`] reads holds, at the least.
const HASHES_A_LEAF: usize = 1 << 12;

/// About how many nanoseconds one key takes to hash, which only says how the
/// leaves are shared.
const HASH_NS: usize = 50;

/// One piece's writing: what it wrote and where each unit's ends, or the
/// room the system refused it.
type Written<T> = Result<(Vec<T>, Vec<usize>), Refused>;

/// What `each` writes for each of `units`, every unit's writing end to end,
/// and the range of it each unit's is, written across the cores in pieces of
/// [`KEYS_A_PIECE`] units or more, each piece's writing placed after the one
/// before it. `each` reserves the room it writes in, and the pieces are
/// joined into room sized to them before it fills.
///
/// # Errors
///
/// [`Refused::Memory`] where `each` gives it, or where the system refuses the
/// room the pieces are joined in.
fn written_by_unit<T: Send>(
    units: &[SuperToken],
    each: impl Fn(&SuperToken, &mut Vec<T>) -> Result<(), Refused> + Sync,
) -> Result<(Vec<T>, Vec<std::ops::Range<usize>>), Refused> {
    let write = |range: std::ops::Range<usize>| -> Written<T> {
        let mut out = Vec::new();
        let mut ends = Vec::new();
        crate::spill::grow(&mut ends, range.len(), true)?;
        for unit in &units[range] {
            each(unit, &mut out)?;
            ends.push(out.len());
        }
        Ok((out, ends))
    };
    let pieces = units.len() / KEYS_A_PIECE;
    let mut parts: Vec<Written<T>> = Vec::new();
    if pieces < 3 {
        parts.push(write(0..units.len()));
    } else {
        crate::spill::grow(&mut parts, pieces, true)?;
        parts.extend((0..pieces).map(|_| Ok((Vec::new(), Vec::new()))));
        let plan = crate::filled::plan_taking(pieces, units.len() / pieces * KEY_UNIT_NS);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut parts, 1, |base, slots| {
            for (k, slot) in slots.iter_mut().enumerate() {
                let j = base + k;
                *slot = write(units.len() * j / pieces..units.len() * (j + 1) / pieces);
            }
        });
    }
    let mut joined = Vec::new();
    crate::spill::grow(&mut joined, parts.len(), true)?;
    for part in parts {
        joined.push(part?);
    }
    let mut out = Vec::new();
    crate::spill::grow(&mut out, joined.iter().map(|(part, _)| part.len()).sum(), true)?;
    let mut spans = Vec::new();
    crate::spill::grow(&mut spans, units.len(), true)?;
    for (part, ends) in joined {
        let base = out.len();
        let mut from = base;
        for end in ends {
            spans.push(from..base + end);
            from = base + end;
        }
        out.extend(part);
    }
    Ok((out, spans))
}

/// Whether every token of `toks` starts at or after the one before it, as a
/// lex and a lens's cut do.
fn in_start_order(toks: &[Token]) -> bool {
    toks.windows(2).all(|w| w[0].start() <= w[1].start())
}

/// The significant tokens of `toks` that `unit` holds, those starting at or
/// after its start and ending at or before its end, in their order: over
/// tokens `in_order` of their starts, read from the first starting at the
/// unit's start, and otherwise found among every token.
fn held<'t>(toks: &'t [Token], in_order: bool, unit: &SuperToken) -> impl Iterator<Item = &'t Token> + 't {
    let (start, end) = (unit.start, unit.end);
    let first = if in_order { toks.partition_point(|t| t.start() < start) } else { 0 };
    toks[first..]
        .iter()
        .take_while(move |t| !in_order || t.start() <= end)
        .filter(move |t| t.start() >= start && t.end() <= end && t.is_significant())
}

/// Writes `span` case folded, as the case group folds a text, in room
/// reserved first: an ASCII span as its ASCII lowercase, written in place.
///
/// # Errors
///
/// [`Refused::Memory`] where the system refuses the room.
fn fold_into(span: &[u8], out: &mut Vec<u8>) -> Result<(), Refused> {
    if span.is_ascii() {
        crate::spill::grow(out, span.len(), false)?;
        out.extend(span.iter().map(u8::to_ascii_lowercase));
    } else {
        let folded = crate::orbit::canonical(span, crate::orbit::OrbitGroup::Case(crate::orbit::CaseFold::Simple));
        crate::spill::grow(out, folded.len(), false)?;
        out.extend_from_slice(folded.as_bytes());
    }
    Ok(())
}

/// Writes the form of `span` under `group`, as [`crate::orbit::canonical`]
/// reads it, behind its length in bytes, so no two runs of forms spell one
/// key, in room reserved first: under the identity group the span as UTF-8
/// reads it, and under the case group an ASCII span as its ASCII lowercase,
/// each written in place.
///
/// # Errors
///
/// [`Refused::Memory`] where the system refuses the room.
fn form_into(span: &[u8], group: crate::orbit::OrbitGroup, out: &mut Vec<u8>) -> Result<(), Refused> {
    use crate::orbit::OrbitGroup;
    let write = |form: &[u8], out: &mut Vec<u8>| -> Result<(), Refused> {
        crate::spill::grow(out, 8 + form.len(), false)?;
        out.extend_from_slice(&(form.len() as u64).to_le_bytes());
        out.extend_from_slice(form);
        Ok(())
    };
    match group {
        OrbitGroup::Identity => write(String::from_utf8_lossy(span).as_bytes(), out),
        OrbitGroup::Case(_) if span.is_ascii() => {
            crate::spill::grow(out, 8 + span.len(), false)?;
            out.extend_from_slice(&(span.len() as u64).to_le_bytes());
            out.extend(span.iter().map(u8::to_ascii_lowercase));
            Ok(())
        }
        _ => write(crate::orbit::canonical(span, group).as_bytes(), out),
    }
}

/// Each key's place among the keys before it, the keys in the units' order:
/// each key hashed across the cores, then the hashes walked in order, a key
/// held to repeat an earlier one only where the two are equal. Where two keys
/// of one hash differ, every key is read by itself. The hashes, the table and
/// the places are each sized before they fill.
///
/// # Errors
///
/// [`Refused::Memory`] where the system refuses the room for the hashes, the
/// table or the places.
fn earlier_of<T: std::hash::Hash + Eq + Sync>(keys: &[&[T]]) -> Result<Vec<Earlier>, Refused> {
    use std::collections::hash_map::Entry;
    use std::hash::BuildHasher;
    let build = crate::fxhash::FxFinalBuild::default();
    let mut hashes = Vec::new();
    crate::spill::grow(&mut hashes, keys.len(), true)?;
    hashes.resize(keys.len(), 0u64);
    let hash = |first: usize, slots: &mut [u64]| {
        for (key, slot) in keys[first..].iter().zip(slots.iter_mut()) {
            *slot = build.hash_one(key);
        }
    };
    if keys.len() <= HASHES_A_LEAF {
        hash(0, &mut hashes);
    } else {
        let plan = crate::filled::plan_taking(keys.len(), HASH_NS);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut hashes, HASHES_A_LEAF, hash);
    }
    let mut seen: std::collections::HashMap<u64, (usize, usize), crate::fxhash::FxFinalBuild> = std::collections::HashMap::with_hasher(build);
    reserve_table(&mut seen, keys.len())?;
    let mut out = Vec::new();
    crate::spill::grow(&mut out, keys.len(), true)?;
    for (k, &hash) in hashes.iter().enumerate() {
        match seen.entry(hash) {
            Entry::Occupied(mut held) => {
                let (nearest, count) = *held.get();
                if keys[nearest] != keys[k] {
                    return earlier_by_key(keys);
                }
                *held.get_mut() = (k, count + 1);
                out.push(Earlier { nearest: Some(nearest), count });
            }
            Entry::Vacant(free) => {
                free.insert((k, 1));
                out.push(Earlier { nearest: None, count: 0 });
            }
        }
    }
    Ok(out)
}

/// [`earlier_of`], each key held in the table by itself, as two keys of one
/// hash need, the table and the places sized before they fill.
///
/// # Errors
///
/// [`Refused::Memory`] where the system refuses the room for the table or the
/// places.
fn earlier_by_key<T: std::hash::Hash + Eq>(keys: &[&[T]]) -> Result<Vec<Earlier>, Refused> {
    use std::collections::hash_map::Entry;
    let mut seen: std::collections::HashMap<&[T], (usize, usize), crate::fxhash::FxFinalBuild> = std::collections::HashMap::default();
    reserve_table(&mut seen, keys.len())?;
    let mut out = Vec::new();
    crate::spill::grow(&mut out, keys.len(), true)?;
    out.extend(keys.iter().enumerate().map(|(k, &key)| match seen.entry(key) {
        Entry::Occupied(mut held) => {
            let (nearest, count) = *held.get();
            *held.get_mut() = (k, count + 1);
            Earlier { nearest: Some(nearest), count }
        }
        Entry::Vacant(free) => {
            free.insert((k, 1));
            Earlier { nearest: None, count: 0 }
        }
    }));
    Ok(out)
}

/// Room in `table` for `entries` more, the most it takes: one a key.
///
/// # Errors
///
/// [`Refused::Memory`] where the system refuses it, with the bytes of the
/// entries asked for.
fn reserve_table<K, V, S>(table: &mut std::collections::HashMap<K, V, S>, entries: usize) -> Result<(), Refused>
where
    K: std::hash::Hash + Eq,
    S: std::hash::BuildHasher,
{
    if table.try_reserve(entries).is_err() {
        return Err(Refused::Memory { bytes: entries.saturating_mul(size_of::<(K, V)>()) });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_held_by_every_nested_unit_around_it_each_opening_at_its_own_first_token() {
        // `[[1,2],3]`: the inner array opens at 1 and so does the outer; 3 is
        // in the outer alone, and opens nothing though the token before it is
        // in another unit.
        let toks = [Token::new(TokenKind::Number, 2, 3), Token::new(TokenKind::Number, 4, 5), Token::new(TokenKind::Number, 7, 8)];
        let unit = |start, end| SuperToken { start, end, depth: 0, role: Role::Array };
        let nested = Layer::new("arrays", vec![unit(0, 9), unit(1, 6)], Folds::None);
        let ctx = SuperContext::from_units(Store::default(), &toks).with_layers(vec![nested], &toks);
        let held = |i: usize| -> Vec<(usize, usize, bool)> { ctx.holding(i).map(|h| (h.unit.start, h.unit.end, h.opens)).collect() };
        assert_eq!(held(0), [(1, 6, true), (0, 9, true)], "the innermost first");
        assert_eq!(held(1), [(1, 6, false), (0, 9, false)]);
        assert_eq!(held(2), [(0, 9, false)]);
        assert_eq!((ctx.starts_any(0), ctx.starts_any(1), ctx.starts_any(2)), (true, false, false));
        // Units that do not nest read as before: a token opens its unit where
        // the token before it is in another.
        let flat = Layer::new("arrays", vec![unit(0, 4), unit(4, 9)], Folds::None);
        let ctx = SuperContext::from_units(Store::default(), &toks).with_layers(vec![flat], &toks);
        let held = |i: usize| -> Vec<(usize, usize, bool)> { ctx.holding(i).map(|h| (h.unit.start, h.unit.end, h.opens)).collect() };
        assert_eq!((held(0), held(1), held(2)), (vec![(0, 4, true)], vec![(4, 9, true)], vec![(4, 9, false)]));
    }

    #[test]
    fn a_text_the_bytes_hold_is_kept_as_their_span_and_any_other_as_a_copy() {
        let bytes = br#"{"name": "a\"b"}"#;
        let mut builder = TextsBuilder::default();
        let name = builder.text(bytes, 2, "name");
        // The name with its escape undone differs from the bytes at 10.
        let escaped = builder.text(bytes, 10, "a\"b");
        let (copy, again) = (builder.copy("urn:x"), builder.copy("urn:x"));
        let missing = builder.optional(bytes, Some(2), None);
        let unplaced = builder.optional(bytes, None, Some("name"));
        let empty = builder.text(bytes, 7, "");
        let escaped_again = builder.text(bytes, 10, "a\"b");
        let texts = builder.finish();
        assert_eq!((name.from, name.start, escaped.from, unplaced.from, empty.from), (Text::BYTES, 2, Text::TABLE, Text::TABLE, Text::BYTES));
        assert_eq!((copy, escaped_again, missing.from), (again, escaped, Text::NONE), "a text is copied once");
        assert_eq!([&name, &escaped, &copy, &unplaced, &empty].map(|text| texts.get(text, bytes)), [Some("name"), Some("a\"b"), Some("urn:x"), Some("name"), Some("")]);
        assert_eq!((texts.get(&missing, bytes), texts.table()), (None, &b"a\"burn:xname"[..]));
    }

    #[test]
    fn the_division_does_not_depend_on_which_stream_it_is_given() {
        // A newline ends a unit. It arrives as a whitespace token on the full
        // stream and as a gap on the significant one, where whitespace is the
        // single kind filtered out. Comma-separated rows have no other
        // boundary, so a stream-dependent rule divides them into one unit.
        let src = b"alpha,1,x\nbeta,2,y\ngamma,3,z\ndelta,4,w\nepsilon,5,v\n";
        let full = supertokens_from(&crate::lexer::lex(src), src);
        let sig = supertokens_from(&crate::tokutil::lex_sig(src), src);
        assert!(full.len() >= 5, "a unit per row, got {}", full.len());
        let spans = |u: &[SuperToken]| u.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>();
        assert_eq!(spans(&sig), spans(&full), "both streams divide the file the same way");
    }

    #[test]
    fn an_unpaired_bracket_does_not_divide_a_unit() {
        // The shape a truncated data field takes: a name, an opening bracket,
        // and no close anywhere. Dividing there cuts a row in half at a
        // character, and the level it opens never closes again.
        let src = b"PROBIOTICS [BIFIDOBACTERIUM,LACTOBACILLUS\nnext row here\n";
        let u = supertokens_from(&crate::tokutil::lex_sig(src), src);
        assert_eq!(u.len(), 2, "a unit per row, got {}", u.len());
        assert!(u.iter().all(|s| s.depth == 0), "and no row is inside the bracket");

        // A pair still divides, and still nests what it holds.
        let paired = b"call(alpha, beta)\nnext row here\n";
        let p = supertokens_from(&crate::tokutil::lex_sig(paired), paired);
        assert!(p.iter().any(|s| s.depth == 1), "the pair still nests its contents");
    }

    #[test]
    fn a_file_whose_only_boundary_is_the_newline_still_divides() {
        // The shape that read as one unit: a million tokens of comma-separated
        // data with no bracket and no semicolon anywhere.
        let mut src = Vec::new();
        for i in 0..400 {
            src.extend_from_slice(format!("row{i},{i},value{i}\n").as_bytes());
        }
        let sig = supertokens_from(&crate::tokutil::lex_sig(&src), &src);
        assert_eq!(sig.len(), 400, "one unit per row on the significant stream");
        assert!(
            sig.iter().all(|u| !src[u.start..u.end].contains(&b'\n')),
            "no unit may span a newline"
        );
    }

    /// The units read across the cores are the units read on one thread, over
    /// the full stream and the significant one, with pieces of a few tokens so
    /// every kind of cut is met: after a line end, a `;`, an opening bracket
    /// and a closing one, a line end in the gap between two tokens, brackets
    /// opened in one piece and closed pieces later, and a stretch with no
    /// place to cut, which a piece runs on through.
    #[test]
    fn units_read_across_the_cores_are_the_units_read_on_one_thread() {
        let mut src = String::new();
        for i in 0..300 {
            src.push_str(&format!("let x{i} = f(a, [b, {{c: {i}}}]); g(x{i});\n"));
            if i % 7 == 0 {
                src.push_str("call(one,\n  two(\n    three; four)\n  , five)\n");
            }
            if i % 50 == 0 {
                src.push_str(&"word ".repeat(400));
                src.push('\n');
            }
        }
        src.push_str("PROBIOTICS [BIFIDOBACTERIUM,LACTOBACILLUS\ntail (open\n");
        let b = src.as_bytes();
        for toks in [crate::lexer::lex(b), crate::tokutil::lex_sig(b)] {
            let mut serial = Vec::new();
            units_from(&toks, b, &mut serial);
            assert!(serial.iter().any(|u| u.depth >= 3), "brackets nest three deep somewhere");
            for piece in [2, 3, 5, 16, 97, 1024, toks.len()] {
                assert_eq!(units_across_cores(&toks, b, piece), serial, "pieces of {piece} tokens over {} tokens", toks.len());
            }
        }
    }

    /// Where the supertoken pass over the file `TREX_UNITS_FIXTURE` names, as
    /// [`crate::encoding::decode`] reads it, spends its time: on one thread,
    /// and across the cores at several piece sizes. Ignored: it reads a file
    /// and prints, asserting only that every way reads the same units.
    #[test]
    #[ignore = "a timing over a fixture named by TREX_UNITS_FIXTURE"]
    fn where_the_units_pass_spends_its_time() {
        let path = std::env::var("TREX_UNITS_FIXTURE").expect("TREX_UNITS_FIXTURE names the file to time");
        let decoded = crate::encoding::decode(std::fs::read(&path).expect("the fixture reads"));
        let lexed = crate::lattice::whole_lex(&decoded);
        // References the timed closures copy.
        let (bytes, toks) = (&decoded[..], &lexed[..]);
        let time = |label: &str, mut f: Box<dyn FnMut()>| {
            let mut best = f64::MAX;
            for _ in 0..7 {
                let clock = std::time::Instant::now();
                f();
                best = best.min(clock.elapsed().as_secs_f64() * 1e3);
            }
            println!("{label}\t{best:.3} ms");
        };
        let mut serial = Vec::new();
        units_from(toks, bytes, &mut serial);
        time("one thread", Box::new(|| {
            let mut out = Vec::new();
            units_from(toks, bytes, &mut out);
            std::hint::black_box(out);
        }));
        for piece in [4 * 1024, 16 * 1024, 64 * 1024, 256 * 1024] {
            assert_eq!(units_across_cores(toks, bytes, piece), serial, "pieces of {piece} tokens");
            time(&format!("across the cores, pieces of {piece} tokens"), Box::new(move || {
                std::hint::black_box(units_across_cores(toks, bytes, piece));
            }));
        }
        // Short streams, the first tokens of the file, where the dispatch is a
        // larger share: one thread against the cores at the shipped piece size,
        // each the best of many rounds.
        let best = |mut f: Box<dyn FnMut() + '_>| {
            let mut best = f64::MAX;
            for _ in 0..41 {
                let clock = std::time::Instant::now();
                f();
                best = best.min(clock.elapsed().as_secs_f64() * 1e6);
            }
            best
        };
        for n in [24 * 1024, 32 * 1024, 48 * 1024, 64 * 1024, 128 * 1024, 256 * 1024, 1024 * 1024] {
            let head = &toks[..n.min(toks.len())];
            let one = best(Box::new(move || {
                let mut out = Vec::new();
                units_from(head, bytes, &mut out);
                std::hint::black_box(out);
            }));
            let cores = best(Box::new(move || {
                std::hint::black_box(units_across_cores(head, bytes, UNITS_A_PIECE));
            }));
            println!("first {n} tokens\tone thread {one:.1} us\tacross the cores {cores:.1} us\t{:.2} of one thread", cores / one);
        }
        println!("{} bytes, {} tokens, {} units, {} threads", bytes.len(), toks.len(), serial.len(), std::thread::available_parallelism().map_or(1, std::num::NonZero::get));
    }

    fn markup(s: &str) -> Vec<(String, u64, Role)> {
        let toks = crate::lexer::lex_as::<crate::lexer::Compress>(s.as_bytes());
        supertokens_as::<crate::lexer::Compress>(&toks, s.as_bytes())
            .into_iter()
            .map(|u| (s[u.start..u.end].to_string(), u.depth, u.role))
            .collect()
    }

    #[test]
    fn a_minified_svg_divides_into_attributes_segments_and_nested_elements() {
        let src = "<svg viewBox=\"0 0 9 9\"><g fill=\"#fff\"><path d=\"M1 2l3 4z\"/></g><circle r=\"2\"/></svg>";
        let units = markup(src);
        let find = |text: &str| units.iter().find(|u| u.0 == text).unwrap_or_else(|| panic!("no unit {text:?} in {units:?}"));
        // Attributes are units, at the depth of their element's parent, and
        // read as bindings.
        assert_eq!(find("viewBox=\"0 0 9 9\"").1, 0);
        assert_eq!(find("viewBox=\"0 0 9 9\"").2, Role::Assign);
        assert_eq!(find("fill=\"#fff\"").1, 1);
        // A path is a unit a segment, nested in svg and g.
        assert_eq!(find("M1 2").1, 2);
        assert_eq!(find("M1 2").2, Role::Numeric);
        assert_eq!(find("l3 4").1, 2);
        // The self-closed path nests nothing; the circle after </g> is back
        // inside svg alone.
        assert_eq!(find("circle").1, 1);
        // The standard cut reads the whole line as one unit.
        let whole = supertokens(src.as_bytes());
        assert!(whole.len() < units.len() / 3, "standard {} units, markup {}", whole.len(), units.len());
    }

    #[test]
    fn quoted_keys_read_as_key_values_and_code_opens_no_tag() {
        let units = markup("{\n  \"code\": \"AD-02\",\n  \"name\": \"Canillo\"\n}\n");
        assert!(units.iter().filter(|u| u.2 == Role::KeyValue).count() == 2, "{units:?}");
        // A comparison and a generic open no tag: the units nest by the
        // brackets alone, as the standard cut nests them.
        let code = markup("if a < b && c > d { Vec<u8>::new(x) }\n");
        let depths: Vec<(&str, u64)> = code.iter().map(|u| (u.0.as_str(), u.1)).collect();
        assert_eq!(depths, [("if a < b && c > d", 0), ("Vec<u8>::new", 1), ("x", 2)]);
    }

    fn roles(s: &str) -> Vec<Role> {
        supertokens(s.as_bytes()).iter().map(|s| s.role).collect()
    }

    #[test]
    fn code_assignment_and_call() {
        // `let x = 1` is a binding; `foo(2)` is a call.
        let st = supertokens(b"let x = 1;\nfoo(2)\n");
        let got: Vec<(Role, u64)> = st.iter().map(|s| (s.role, s.depth)).collect();
        assert!(got.contains(&(Role::Assign, 0)), "assign at depth 0: {got:?}");
        assert!(got.contains(&(Role::Call, 0)), "call at depth 0: {got:?}");
    }

    #[test]
    fn prose_is_plain() {
        // Two lines of prose, both plain word runs.
        let r = roles("the cat sat on the mat\nthe dog ran to the park\n");
        assert_eq!(r, vec![Role::Plain, Role::Plain]);
    }

    #[test]
    fn key_value_and_list() {
        assert_eq!(roles("name: bob\n"), vec![Role::KeyValue]);
        // A comma list inside brackets: the interior run has the commas.
        let r = roles("[1, 2, 3]\n");
        assert!(r.contains(&Role::List), "list: {r:?}");
    }

    #[test]
    fn the_roles_read_as_each_member_arrives() {
        // A `=` is lone at either end of its unit; beside another `=`, or
        // after an operator, it is part of a comparison.
        assert_eq!(roles("x =\n= x\na == b\na <= b\nf(x)\n"), [Role::Assign, Role::Assign, Role::Plain, Role::Plain, Role::Call, Role::Plain]);
        assert_eq!(roles("1, 2, 3\n12 34 abc\nname: value\n"), [Role::List, Role::Numeric, Role::KeyValue]);
        // The markup cut reads a key through its quotes, and quotes alone are
        // no key.
        let quoted = markup("\"key\": 1\n\"\"\n");
        assert_eq!(quoted.iter().map(|u| u.2).collect::<Vec<_>>(), [Role::KeyValue, Role::Plain]);
    }

    #[test]
    fn units_counted_and_stored_are_the_units_read() {
        use crate::lexer::{Compress, Standard, lex_as};
        let folder = std::env::temp_dir();
        let svg = b"<svg><path d=\"M1 2L3 4\"/><g id=\"a\">text</g></svg>\n".to_vec();
        let inputs: [&[u8]; 4] = [include_bytes!("supertoken.rs"), include_bytes!("lens.rs"), &svg, b""];
        for input in inputs {
            let standard = lex_as::<Standard>(input);
            let compress = lex_as::<Compress>(input);
            for place in [Placement::Measured, Placement::Spill(folder.clone())] {
                let stored = units_stored_as::<Standard>(&standard, input, &place).expect("stores");
                assert_eq!(stored.as_slice(), &supertokens_as::<Standard>(&standard, input)[..], "{} bytes under the standard profile", input.len());
                let stored = units_stored_as::<Compress>(&compress, input, &place).expect("stores");
                assert_eq!(stored.as_slice(), &supertokens_as::<Compress>(&compress, input)[..], "{} bytes under the compress profile", input.len());
            }
        }
    }

    #[test]
    fn depth_tracks_nesting() {
        // `f(g(x))`: the innermost `x` is deeper than the outer `f`.
        let st = supertokens(b"f(g(x))\n");
        let max = st.iter().map(|s| s.depth).max().unwrap_or(0);
        assert!(max >= 2, "nesting reaches depth 2: {st:?}");
    }

    #[test]
    fn empty_is_safe() {
        assert!(supertokens(b"").is_empty());
        assert!(supertokens(b"   \n  \n").is_empty());
    }

    #[test]
    fn the_compress_cut_tiles_a_drawing_and_a_supertoken_starts_at_each_path_command() {
        use crate::lexer::{Compress, lex_as};

        let drawing = br#"<svg><path d="M10 20L30 40z"/><path d="m-5.5.5c1 2 3 4 5 6"/></svg>"#;
        let toks = lex_as::<Compress>(drawing);
        let mut at = 0;
        for t in &toks {
            assert_eq!(t.start(), at, "the tokens cover the input in order");
            at = t.end();
        }
        assert_eq!(at, drawing.len());

        let starts: std::collections::BTreeSet<usize> =
            supertokens_as::<Compress>(&toks, drawing).iter().map(|u| u.start).collect();
        let commands: Vec<usize> = toks
            .iter()
            .filter(|t| matches!(&drawing[t.span()], b"M" | b"L" | b"m" | b"c"))
            .map(|t| t.start())
            .collect();
        assert_eq!(commands.len(), 4);
        for c in commands {
            assert!(starts.contains(&c), "a supertoken starts at the command at byte {c}");
        }
    }

    /// Each unit's significant tokens, counted by checking every token.
    fn checked(units: &[SuperToken], toks: &[Token]) -> Vec<usize> {
        units.iter().map(|u| toks.iter().filter(|t| t.start() >= u.start && t.end() <= u.end && t.is_significant()).count()).collect()
    }

    /// The counts `counter` gives for `units`, unit by unit, and whether it
    /// made them by checking every token.
    fn walked(counter: &TokenCounter<'_>, units: &[SuperToken], place: &Placement) -> (Vec<usize>, bool) {
        let mut counts = counter.counts(units, place).expect("the counts are made");
        ((0..units.len()).map(|k| counts.count(k)).collect(), counts.checks_every_token())
    }

    /// A small table as a record stream: four rows over two leaf pages, one
    /// of them deleted, with text cells of several words.
    fn table() -> Vec<u8> {
        use crate::rows::{Column, Header, Origin, Page, StreamKind, Value, Writer as Rows};
        let header = Header {
            kind: StreamKind::Table,
            table: "notes".to_string(),
            rowids: true,
            columns: vec![
                Column { name: "id".to_string(), declared: "INTEGER".to_string(), pk: 1 },
                Column { name: "body".to_string(), declared: "TEXT".to_string(), pk: 0 },
            ],
            indexes: Vec::new(),
            pages: vec![
                Page { number: 2, parent: 0, interior: true, free: 4000, freeblocks: 0, fragmented: 0, cells: 1 },
                Page { number: 3, parent: 2, interior: false, free: 3000, freeblocks: 0, fragmented: 0, cells: 2 },
                Page { number: 4, parent: 2, interior: false, free: 3500, freeblocks: 0, fragmented: 0, cells: 1 },
            ]
            .into(),
            rows: 0,
        };
        let mut rows = Rows::new(&header);
        rows.row(Origin::Live, true, 3, &[], Some(1), &[Value::Int(1), Value::Text("f(x) = 1; g(y)".to_string())]);
        rows.row(Origin::Live, true, 3, &[], Some(2), &[Value::Int(2), Value::Text("two words".to_string())]);
        rows.row(Origin::Live, true, 4, &[], Some(3), &[Value::Int(3), Value::Text("a [nested (list)]".to_string())]);
        rows.row(Origin::Deleted, true, 9, &[], Some(0), &[Value::Int(0), Value::Text("old".to_string())]);
        rows.finish()
    }

    /// A walk counts every unit's significant tokens as checking every token
    /// does. It is checked over a reading of each cut, for the partition and
    /// every layer, nested or not, with the counts of nested units stored in
    /// memory and in the spill folder. Every cut makes its tokens in order of
    /// their starts and its units in order, nested or apart, so no layer
    /// needs the check of every token.
    #[test]
    fn a_walk_counts_every_units_tokens_as_checking_every_token_does() {
        use crate::lens::{parse, read, read_member};
        let corpus = |path: &str| -> Vec<u8> {
            let file = crate::oracle::source_dir("file-type").join(path);
            std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", file.display()))
        };
        // Nine JSON records and one line that is not JSON, which the cut
        // reads as text.
        let mut lines: Vec<u8> = (0..9).flat_map(|k| format!("{{\"a\": {k}, \"b\": \"two words\", \"c\": [1, [{k}]]}}\n").into_bytes()).collect();
        lines.extend_from_slice(b"not json (at all)\n");
        let inputs: Vec<(&str, Vec<u8>)> = vec![
            ("standard", include_bytes!("supertoken.rs").to_vec()),
            ("compress", br#"<svg><path d="M10 20L30 40z"/><g id="a b"><text>f(x) = [1, 2]</text></g></svg>"#.to_vec()),
            ("json", br#"{"a": "f(x) = 1; g(y)", "b": [1, {"c": "it's (nested [deep])"}, "x\ny"], "d": {"e": {"f": "two words"}}}"#.to_vec()),
            ("jsonl", lines),
            ("xml", br#"<a x="1"><b>some (text) here</b><c><d k="f(x)">deep [list]</d></c></a>"#.to_vec()),
            ("yaml", b"a: 1\nb:\n  - two words\n  - f(x)\nc:\n  d:\n    e: deep (one)\n".to_vec()),
            ("csv", b"name,note\nalice,\"f(x), g\"\nbob,plain words\n".to_vec()),
            ("tsv", b"name\tnote\nalice\tf(x) = 1\nbob\ttwo words\n".to_vec()),
            ("rows", table()),
            ("detect", corpus("fixture/fixture.mid")),
            ("detect", corpus("fixture/fixture.bmp")),
            ("detect", corpus("fixture/fixture.wav")),
        ];
        let mut readings: Vec<crate::lens::Reading> =
            inputs.iter().map(|(expr, input)| read(input, &parse(expr).expect(expr)).unwrap_or_else(|e| panic!("{expr}: {e}"))).collect();
        let macho = corpus("fixture/fixture-x86_64.macho");
        let opened = crate::archive::open(&macho).expect("a container").expect("it opens");
        let code = opened.members.iter().find(|m| m.path == "__TEXT/__text").expect("a code section");
        let detect = parse("detect").expect("a lens");
        readings.push(read_member(&code.bytes, &detect, &crate::custom::ShapeSet::new(), &code.fields).expect("the code reads"));
        let spill = Placement::Spill(std::env::temp_dir());
        let mut nested = 0;
        for reading in &readings {
            let toks = reading.flat_tokens();
            let counter = TokenCounter::new(toks);
            assert!(counter.in_order(), "{:?}: the tokens come in order of their starts", reading.path);
            let layers = std::iter::once(("partition", reading.supertokens.as_slice())).chain(reading.layers.iter().map(|l| (l.name.as_ref(), l.units.as_slice())));
            for (layer, units) in layers {
                nested += usize::from(units.windows(2).any(|w| w[1].start < w[0].end));
                let want = checked(units, toks);
                for place in [&Placement::Measured, &spill] {
                    assert_eq!(walked(&counter, units, place), (want.clone(), false), "{:?}, the {layer} layer", reading.path);
                }
            }
        }
        assert!(nested > 0, "some of the layers nest");
    }

    /// Counts a walk cannot make are made by checking every token, with the
    /// same numbers: tokens out of order of their starts, units out of order,
    /// units that overlap without one holding the other, and a token with no
    /// bytes where two nested units meet. A walk called for an earlier unit
    /// finds its place again, and a token that ends past a nested unit's end
    /// counts for the unit around it.
    #[test]
    fn counts_a_walk_cannot_make_are_made_by_checking_every_token() {
        let unit = |start, end| SuperToken { start, end, depth: 0, role: Role::Plain };
        let word = |start, end| Token::new(TokenKind::Word, start, end);
        let space = |start, end| Token::new(TokenKind::Whitespace, start, end);
        // The tokens of "ab cd ef gh".
        let toks = [word(0, 2), space(2, 3), word(3, 5), space(5, 6), word(6, 8), space(8, 9), word(9, 11)];
        let place = Placement::Measured;
        let counter = TokenCounter::new(&toks);
        let apart = [unit(0, 5), unit(6, 11)];
        let mut counts = counter.counts(&apart, &place).expect("the counts are made");
        assert_eq!((counts.count(1), counts.count(0), counts.count(1)), (2, 2, 2), "a walk finds its place again");
        for units in [vec![unit(0, 5), unit(3, 8)], vec![unit(6, 11), unit(0, 5)], vec![unit(0, 11), unit(0, 5), unit(3, 11)]] {
            assert_eq!(walked(&counter, &units, &place), (checked(&units, &toks), true), "{units:?}");
        }
        // A token that ends past the end of the unit inside, as a string's
        // head token ends past the units inside the string.
        let head = [word(2, 10), word(3, 4), word(12, 14)];
        let inside = [unit(0, 20), unit(2, 6)];
        assert_eq!(walked(&TokenCounter::new(&head), &inside, &place), (vec![3, 1], false));
        let swapped = [word(3, 5), word(0, 2), word(6, 8)];
        let counter = TokenCounter::new(&swapped);
        assert!(!counter.in_order());
        assert_eq!(walked(&counter, &apart, &place), (checked(&apart, &swapped), true));
        // A token with no bytes where two nested units meet is inside both.
        let empty = [word(0, 2), word(5, 5), word(6, 8)];
        let meeting = [unit(0, 11), unit(0, 5), unit(5, 11)];
        assert_eq!(checked(&meeting, &empty), [3, 2, 2]);
        assert_eq!(walked(&TokenCounter::new(&empty), &meeting, &place), (vec![3, 2, 2], true));
        // The same units without that token are walked.
        let apart_tokens = [word(0, 2), word(6, 8)];
        assert_eq!(walked(&TokenCounter::new(&apart_tokens), &meeting, &place), (vec![2, 1, 1], false));
    }

    /// The text of each unit of `layer` over `text`.
    fn layer_texts(text: &str, layer: TextLayer) -> Vec<&str> {
        text_units(&lex(text.as_bytes()), text.as_bytes(), layer).iter().map(|u| &text[u.start..u.end]).collect()
    }

    /// The prose floor reads each paragraph, list item, heading and rule from
    /// what its lines open with: ATX and Setext headings, bullets and numbers
    /// before a space, an item's line that goes on with no blank line, marks
    /// with no space after them read as text, and fenced code, whose lines
    /// are read as no other block. The lists join each run of items, and the
    /// sections each heading with what follows it.
    #[test]
    fn the_prose_floor_reads_blocks_lists_and_sections_from_what_the_lines_open_with() {
        let text = "# Title\n\nOne para\nwraps here.\n\n- an item\n- Another item\n  continued\n\n## Sub\n\n1. first\n2) second\n\nSetext head\n-----------\n\nTail text.\n\n---\n\n#tag word and -5 apples\n";
        let toks = lex(text.as_bytes());
        let blocks = prose_blocks(&toks, text.as_bytes());
        let read: Vec<(&str, BlockKind)> = blocks.iter().map(|b| (&text[b.unit.start..b.unit.end], b.kind)).collect();
        assert_eq!(
            read,
            [
                ("# Title", BlockKind::Heading(1)),
                ("One para\nwraps here.", BlockKind::Paragraph),
                ("- an item", BlockKind::Item),
                ("- Another item\n  continued", BlockKind::Item),
                ("## Sub", BlockKind::Heading(2)),
                ("1. first", BlockKind::Item),
                ("2) second", BlockKind::Item),
                ("Setext head\n-----------", BlockKind::Heading(2)),
                ("Tail text.", BlockKind::Paragraph),
                ("---", BlockKind::Rule),
                ("#tag word and -5 apples", BlockKind::Paragraph),
            ]
        );
        let lists: Vec<&str> = prose_lists(&blocks).iter().map(|u| &text[u.start..u.end]).collect();
        assert_eq!(
            lists,
            [
                "# Title",
                "One para\nwraps here.",
                "- an item\n- Another item\n  continued",
                "## Sub",
                "1. first\n2) second",
                "Setext head\n-----------",
                "Tail text.",
                "---",
                "#tag word and -5 apples"
            ]
        );
        let sections: Vec<(&str, u64)> = prose_sections(&blocks).iter().map(|u| (&text[u.start..u.end], u.depth)).collect();
        assert_eq!(
            sections,
            [
                ("# Title\n\nOne para\nwraps here.\n\n- an item\n- Another item\n  continued", 1),
                ("## Sub\n\n1. first\n2) second", 2),
                ("Setext head\n-----------\n\nTail text.\n\n---\n\n#tag word and -5 apples", 2),
            ]
        );
        let underlined = "Foo\n= =\nBar\n==\n- item\n---\n";
        let read: Vec<(&str, BlockKind)> =
            prose_blocks(&lex(underlined.as_bytes()), underlined.as_bytes()).iter().map(|b| (&underlined[b.unit.start..b.unit.end], b.kind)).collect();
        assert_eq!(read, [("Foo\n= =\nBar\n==", BlockKind::Heading(1)), ("- item", BlockKind::Item), ("---", BlockKind::Rule)], "a spaced = goes on in the paragraph, and --- after an item is a rule");
        let fenced = "Intro line\n````md\n# not a heading\n\n```\n~~~~\n````\n```a``` is inline\n~~~\nruns to the end\n";
        let read: Vec<(&str, BlockKind)> = prose_blocks(&lex(fenced.as_bytes()), fenced.as_bytes()).iter().map(|b| (&fenced[b.unit.start..b.unit.end], b.kind)).collect();
        assert_eq!(
            read,
            [
                ("Intro line", BlockKind::Paragraph),
                ("````md\n# not a heading\n\n```\n~~~~\n````", BlockKind::Code),
                ("```a``` is inline", BlockKind::Paragraph),
                ("~~~\nruns to the end", BlockKind::Code),
            ],
            "a fence ends a paragraph, a shorter run or the other mark closes no fence, a run with a backtick after it on its line is no fence, and a fence nothing closes runs to the end"
        );
    }

    /// The code floor reads each item from the braces the lexer pairs: a
    /// head with a parameter group before its body is a function, a method
    /// inside a container; a body with none is a container; every item
    /// inside a function's body is a statement, braces or not; a run of
    /// comments or an attribute where an item may start is an item of its
    /// own, so every other item starts at its own first token; a comment
    /// inside an item shapes nothing; a paren group inside a generic list, or
    /// a qualifier's, is no parameter group; a `;` inside a group ends no
    /// item; and the braces of a path group, a value or a macro open no
    /// container.
    #[test]
    fn the_code_floor_reads_functions_containers_and_statements_from_the_braces() {
        let text = "use std::fmt;\n\nstruct Point {\n    x: i32,\n}\n\nimpl Point {\n    fn new(x: i32) -> Self {\n        if x > 0 { Point { x } } else { Point { x: 0 } }\n    }\n}\n\nfn main() {\n    let p = Point::new(3);\n    println!(\"{}\", p.x);\n}\n";
        let items = code_items(&lex(text.as_bytes()), text.as_bytes());
        let read: Vec<(&str, u64, ItemKind)> = items.iter().filter(|i| i.unit.depth <= 1).map(|i| (&text[i.unit.start..i.unit.end], i.unit.depth, i.kind)).collect();
        assert_eq!(
            read,
            [
                ("use std::fmt;", 0, ItemKind::Statement),
                ("struct Point {\n    x: i32,\n}", 0, ItemKind::Container),
                ("x: i32,", 1, ItemKind::Statement),
                ("impl Point {\n    fn new(x: i32) -> Self {\n        if x > 0 { Point { x } } else { Point { x: 0 } }\n    }\n}", 0, ItemKind::Container),
                ("fn new(x: i32) -> Self {\n        if x > 0 { Point { x } } else { Point { x: 0 } }\n    }", 1, ItemKind::Function),
                ("fn main() {\n    let p = Point::new(3);\n    println!(\"{}\", p.x);\n}", 0, ItemKind::Function),
                ("let p = Point::new(3);", 1, ItemKind::Statement),
                ("println!(\"{}\", p.x);", 1, ItemKind::Statement),
            ]
        );
        let inside: Vec<(&str, u64, ItemKind)> = items.iter().filter(|i| i.unit.depth == 2).map(|i| (&text[i.unit.start..i.unit.end], i.unit.depth, i.kind)).collect();
        assert_eq!(inside, [("if x > 0 { Point { x } }", 2, ItemKind::Statement), ("else { Point { x: 0 } }", 2, ItemKind::Statement)], "the branches inside a function are statements");
        let documented = "//! The module.\n#![allow(dead_code)]\n\n/// A point;\n/// two lines.\n#[derive(Debug)] // why\npub struct S {\n    a: u8,\n}\n\n/* a block; comment */ @decorator(a.b)\nfn f() {}\n# a hash comment\n";
        let read: Vec<(&str, ItemKind)> =
            code_items(&lex(documented.as_bytes()), documented.as_bytes()).iter().filter(|i| i.unit.depth == 0).map(|i| (&documented[i.unit.start..i.unit.end], i.kind)).collect();
        assert_eq!(
            read,
            [
                ("//! The module.", ItemKind::Comment),
                ("#![allow(dead_code)]", ItemKind::Attribute),
                ("/// A point;\n/// two lines.", ItemKind::Comment),
                ("#[derive(Debug)]", ItemKind::Attribute),
                ("// why", ItemKind::Comment),
                ("pub struct S {\n    a: u8,\n}", ItemKind::Container),
                ("/* a block; comment */", ItemKind::Comment),
                ("@decorator(a.b)", ItemKind::Attribute),
                ("fn f() {}", ItemKind::Function),
                ("# a hash comment", ItemKind::Comment),
            ],
            "comments and attributes are items of their own, and every other item starts at its own first token"
        );
        let heads = "pub(crate) struct S { a: [u8; 4] }\nfn g<'a, T: Fn(u8)>(x: &'a [T; 2]) -> Vec<T> where T: Into<u8> {\n    let y = Point { x: 1 };\n}\nuse a::{b, c};\nuse std::fmt::{Debug, Display};\nstatic X: P = P { x: 1 };\nmacro_rules! m { () => {} }\nimpl<F: Fn(u8)> Tr for Y {}\nfn h() {\n    for (i = 0; i < n; i++) { }\n}\n";
        let items = code_items(&lex(heads.as_bytes()), heads.as_bytes());
        let at = |depth: u64| -> Vec<(&str, ItemKind)> { items.iter().filter(|i| i.unit.depth == depth).map(|i| (&heads[i.unit.start..i.unit.end], i.kind)).collect() };
        assert_eq!(
            at(0),
            [
                ("pub(crate) struct S { a: [u8; 4] }", ItemKind::Container),
                ("fn g<'a, T: Fn(u8)>(x: &'a [T; 2]) -> Vec<T> where T: Into<u8> {\n    let y = Point { x: 1 };\n}", ItemKind::Function),
                ("use a::{b, c};", ItemKind::Statement),
                ("use std::fmt::{Debug, Display};", ItemKind::Statement),
                ("static X: P = P { x: 1 };", ItemKind::Statement),
                ("macro_rules! m { () => {} }", ItemKind::Statement),
                ("impl<F: Fn(u8)> Tr for Y {}", ItemKind::Container),
                ("fn h() {\n    for (i = 0; i < n; i++) { }\n}", ItemKind::Function),
            ],
            "a qualifier's paren group, a generic list's paren group and a ; inside a group read no parameter group and end no item; a path group, a value and a macro's braces open no container"
        );
        assert_eq!(
            at(1),
            [
                ("a: [u8; 4]", ItemKind::Statement),
                ("let y = Point { x: 1 };", ItemKind::Statement),
                ("b, c", ItemKind::Statement),
                ("Debug, Display", ItemKind::Statement),
                ("x: 1", ItemKind::Statement),
                ("() => {}", ItemKind::Statement),
                ("for (i = 0; i < n; i++) { }", ItemKind::Statement),
            ],
            "the braces of a path group or a value are part of their item, the items inside them a depth below"
        );
        let commented = "let a = f( // a ( in a comment\n    1);\nlet b = 2;\n";
        let read: Vec<(&str, ItemKind)> =
            code_items(&lex(commented.as_bytes()), commented.as_bytes()).iter().filter(|i| i.unit.depth == 0).map(|i| (&commented[i.unit.start..i.unit.end], i.kind)).collect();
        assert_eq!(
            read,
            [("let a = f( // a ( in a comment\n    1);", ItemKind::Statement), ("let b = 2;", ItemKind::Statement)],
            "a comment's marks and brackets inside an item shape nothing"
        );
    }

    /// The sentence rule of `marks` under which a line end ends no sentence.
    fn by(marks: SentenceEnd) -> SentenceRule {
        SentenceRule { marks, line_ends: LineEnd::Never }
    }

    #[test]
    fn a_layer_is_named_with_its_rules_and_refuses_a_rule_it_reads_no_unit_by() {
        assert_eq!(UnitLayer::named(None, None, None, None), Ok(UnitLayer::Role));
        assert_eq!(UnitLayer::named(Some("sentence"), None, None, None), Ok(UnitLayer::Text(TextLayer::Sentences(SENTENCE_RULE))));
        let rule = SentenceRule { marks: SentenceEnd::Marks, line_ends: LineEnd::BeforeNoLowercase };
        assert_eq!(
            UnitLayer::named(Some("clause"), Some("marks"), Some("no_lowercase"), Some("strong")),
            Ok(UnitLayer::Text(TextLayer::Clauses(rule, ClauseEnd::StrongMarks)))
        );
        for name in LAYER_NAMES.iter().filter(|name| !matches!(**name, "partition" | "record")) {
            assert_eq!(UnitLayer::named(Some(name), None, None, None).map(|layer| layer.name()), Ok(*name));
        }
        for (layer, marks, lines, clauses) in [
            (Some("word"), None, None, None),
            (Some("partition"), None, None, None),
            (Some("record"), None, None, None),
            (Some("line"), Some("marks"), None, None),
            (Some("paragraph"), None, Some("never"), None),
            (Some("sentence"), None, None, Some("every")),
            (Some("sentence"), Some("all"), None, None),
            (Some("clause"), None, None, Some("commas")),
        ] {
            assert!(UnitLayer::named(layer, marks, lines, clauses).is_err(), "{layer:?} {marks:?} {lines:?} {clauses:?}");
        }
    }

    #[test]
    fn a_partition_is_the_callers_spans_in_order_inside_the_input() {
        let text = "ab cd ef";
        let given = UnitLayer::partition(vec![(0, 2), (3, 3), (3, 8)], text.len()).expect("in order");
        let units: Vec<(usize, usize)> = given.units(&lex(text.as_bytes()), text.as_bytes()).iter().map(|u| (u.start, u.end)).collect();
        assert_eq!(units, [(0, 2), (3, 3), (3, 8)]);
        assert_eq!(given.name(), "partition");
        assert!(UnitLayer::partition(vec![(3, 2)], 8).is_err(), "a span ending before it starts");
        assert!(UnitLayer::partition(vec![(0, 4), (3, 6)], 8).is_err(), "a span starting inside the one before it");
        assert!(UnitLayer::partition(vec![(0, 9)], 8).is_err(), "a span past the input");
    }

    #[test]
    fn the_record_layer_reads_the_records_of_the_cut_detection_reads_the_input_through() {
        let spans = |layer: &UnitLayer, text: &[u8]| -> Vec<(usize, usize, &'static str)> {
            layer.units(&lex(text), text).iter().map(|u| (u.start, u.end, u.role.label())).collect()
        };
        // A table's rows past its header, and a JSON Lines file's records.
        let table = b"name,age\nann,31\nbob,42\n";
        let rows = UnitLayer::named_over(Some("record"), None, None, None, table).expect("a table reads");
        assert_eq!(rows.name(), "record");
        assert_eq!(spans(&rows, table), [(9, 15, "record"), (16, 22, "record")]);
        let lines = b"{\"a\": 1}\n{\"a\": 2}\n";
        let records = UnitLayer::named_over(Some("record"), None, None, None, lines).expect("JSON Lines read");
        assert_eq!(spans(&records, lines), [(0, 8, "record"), (9, 17, "record")]);
        // Every other layer named is named as named() names it, over any
        // bytes.
        assert_eq!(UnitLayer::named_over(Some("sentence"), None, None, None, table), UnitLayer::named(Some("sentence"), None, None, None));
        // A UTF-16 text decodes to bytes of its own, whose records are no
        // spans of the input; and the record layer reads no sentence rule.
        let wide: Vec<u8> = [0xFF, 0xFE].into_iter().chain("one two\nthree four\n".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let refused = UnitLayer::named_over(Some("record"), None, None, None, &wide).expect_err("a decoded text");
        assert!(refused.contains("decodes its bytes"), "{refused}");
        assert!(UnitLayer::named_over(Some("record"), Some("marks"), None, None, table).is_err());
    }

    #[test]
    fn with_no_layer_named_a_log_reads_its_lines_prose_its_sentences_and_the_rest_the_role_cut() {
        let mut log = String::new();
        for n in 1..=20 {
            log.push_str(&format!("2026-12-10 08:{n:02}:01 INFO server listening on port 80{n:02}\n"));
            log.push_str(&format!("2026-12-10 08:{n:02}:30 WARN request from 10.0.0.{n:02} took 1{n:02} ms\n"));
        }
        let prose = "The model writes clearly. It hedges often. Then it answers, and it stops.\n";
        let marked = [b"\xEF\xBB\xBF".as_slice(), prose.as_bytes()].concat();
        let read = |bytes: &[u8]| UnitLayer::named_over(None, None, None, None, bytes);
        assert_eq!(read(log.as_bytes()), Ok(UnitLayer::Text(TextLayer::Lines)));
        assert_eq!(read(prose.as_bytes()), Ok(UnitLayer::Text(TextLayer::Sentences(SENTENCE_RULE))));
        assert_eq!(read(&marked), Ok(UnitLayer::Text(TextLayer::Sentences(SENTENCE_RULE))));
        assert_eq!(read(b"fn main() { let x = 1; }\n"), Ok(UnitLayer::Role));
        assert_eq!(read(b"name,age\nann,31\nbob,42\n"), Ok(UnitLayer::Role));
        assert_eq!(read(b""), Ok(UnitLayer::Role));
        // Read over the caller's own lex, the log test picks the same layer.
        for bytes in [log.as_bytes(), prose.as_bytes(), marked.as_slice(), b"name,age\nann,31\nbob,42\n".as_slice()] {
            assert_eq!(UnitLayer::by_what_is_read_over(bytes, &lex(bytes)), UnitLayer::by_what_is_read(bytes));
        }
        // A layer named, or a rule, is read as named whatever the bytes read
        // as.
        assert_eq!(UnitLayer::named_over(Some("role"), None, None, None, prose.as_bytes()), Ok(UnitLayer::Role));
        assert_eq!(UnitLayer::named_over(Some("line"), None, None, None, prose.as_bytes()), Ok(UnitLayer::Text(TextLayer::Lines)));
        assert!(UnitLayer::named_over(None, Some("marks"), None, None, prose.as_bytes()).is_err());
    }

    #[test]
    fn a_text_layer_reads_a_lens_cut_whose_values_hold_their_words_by_its_outer_tokens() {
        // A YAML mapping, a JSON document and a JSON Lines file of prose
        // values: each cut lists a value, then the words inside it.
        let inputs: [&[u8]; 3] = [
            b"title: The model writes clearly. It hedges often.\nnote: Then it answers, and it stops.\n",
            b"{\"title\": \"The model writes clearly. It hedges often.\", \"note\": \"Then it answers; it stops.\"}\n",
            b"{\"text\": \"One is here. Two is there.\"}\n{\"text\": \"Three is apart, and four.\"}\n",
        ];
        let layers = [
            TextLayer::Lines,
            TextLayer::Paragraphs,
            TextLayer::Document,
            TextLayer::Sentences(SENTENCE_RULE),
            TextLayer::Sentences(SentenceRule { marks: SentenceEnd::Marks, line_ends: LineEnd::BeforeNoLowercase }),
            TextLayer::Clauses(SENTENCE_RULE, ClauseEnd::EveryMark),
            TextLayer::Clauses(SENTENCE_RULE, ClauseEnd::StrongMarks),
        ];
        let detect = crate::lens::parse("detect").expect("detect parses");
        for input in inputs {
            let shown = String::from_utf8_lossy(input);
            let reading = crate::lens::read(input, &detect).expect("the input reads");
            let (toks, bytes) = (reading.flat_tokens(), &reading.bytes[..]);
            assert!(toks.windows(2).any(|w| w[1].start() < w[0].end()), "{shown:?}: the cut lists a value's words inside it");
            let outer = outer_tokens(toks);
            for layer in layers {
                let units = text_units(toks, bytes, layer);
                assert!(!units.is_empty(), "{layer:?} over {shown:?}");
                let in_order = units.windows(2).all(|w| w[0].end <= w[1].start);
                let inside = units.iter().all(|u| u.start <= u.end && u.end <= bytes.len());
                assert!(in_order && inside, "{layer:?} over {shown:?}: the units are in order and inside the input");
                assert_eq!(units, text_units(&outer, bytes, layer), "{layer:?} over {shown:?}: the outer tokens' units");
                assert_eq!(units, text_units_walked(toks, bytes, layer), "{layer:?} over {shown:?}: one walk's units");
                assert!(nests(toks) && !nests(&outer), "{shown:?}: the cut nests, and its outer tokens do not");
                for piece in [1, 2, 3, 5] {
                    if layer != TextLayer::Document {
                        assert_eq!(text_units_across_cores(&outer, bytes, layer, piece), Ok(units.clone()), "{layer:?} over {shown:?} in pieces of {piece}");
                        assert_eq!(text_units_across_cores(toks, bytes, layer, piece), Err(Nested), "{layer:?} over {shown:?} in pieces of {piece}: the walk meets the nesting");
                    }
                }
            }
        }
    }

    #[test]
    fn whether_a_long_stream_nests_is_read_across_the_cores_as_on_one_thread() {
        // A JSON Lines file of prose values long enough for several pieces:
        // its lex nests no token, and detection's cut lists each value's
        // words inside the value.
        let text = "{\"text\": \"One is here. Two is there.\"}\n{\"text\": \"Three is apart, and four.\"}\n".repeat(20_000);
        let bytes = text.as_bytes();
        let lexed = lex(bytes);
        let reading = crate::lens::read(bytes, &crate::lens::parse("detect").expect("detect parses")).expect("the file reads");
        let cut = reading.flat_tokens();
        assert!(lexed.len() / NESTS_A_PIECE >= 3 && cut.len() / NESTS_A_PIECE >= 3, "both read across the cores");
        let serial = |toks: &[Token]| toks.windows(2).any(|w| w[1].start() < w[0].end());
        assert_eq!((nests(&lexed), nests(cut)), (serial(&lexed), serial(cut)));
        assert_eq!((nests(&lexed), nests(cut)), (false, true));
        assert!(!nests(&outer_tokens(cut)), "the outer tokens nest none");
    }

    /// The pieces a drawn text is made of: words, numbers, marks,
    /// abbreviations, quoted speech, a YAML pair, a JSON object, brackets,
    /// line ends, blank lines and characters past ASCII.
    const PIECES: [&str; 30] = [
        "word", "The", "it", "and", "Room 1", "12,345", "3.14", "e.g.", "Dr.", "P.", "--",
        "\"Would the guest kindly move? Yes, now.\"", "'one, two; three'", "key: value text here.",
        "{\"a\": \"one two. Three four\"}", "[1, 2, 3]", "(x, y)", ".", "!", "?", ",", ";", ":",
        "\n", "\n\n", "  ", "\t", "\u{e9}t\u{e9}", "\u{65e5}\u{672c}", "\u{1f600}",
    ];

    /// A drawn text and a drawn partition of it in bytes at character
    /// bounds: one span over the whole input, or spans from cuts drawn
    /// anywhere, so some are empty, some one character long and adjacent,
    /// some cut tokens, and some are inside a quoted text.
    fn drawn_partition(next: &mut impl FnMut(usize) -> usize) -> (String, Vec<(usize, usize)>) {
        let mut text = String::new();
        for _ in 0..3 + next(38) {
            text.push_str(PIECES[next(PIECES.len())]);
            text.push_str([" ", " ", "", "\n"][next(4)]);
        }
        let bounds: Vec<usize> = text.char_indices().map(|(i, _)| i).chain([text.len()]).collect();
        if next(7) == 0 {
            let whole = vec![(0, text.len())];
            return (text, whole);
        }
        let mut cuts: Vec<usize> = (0..1 + next(16)).map(|_| bounds[next(bounds.len())]).collect();
        cuts.sort_unstable();
        cuts.dedup();
        let (mut spans, mut after) = (Vec::new(), 0);
        for cut in cuts {
            if cut < after {
                continue;
            }
            let start = if next(5) < 2 {
                after
            } else {
                let (lo, hi) = (bounds.partition_point(|&b| b < after), bounds.partition_point(|&b| b <= cut));
                bounds[lo + next(hi - lo)]
            };
            spans.push((start, cut));
            after = cut;
            if next(5) == 0
                && let Some(&one) = bounds.iter().find(|&&b| b > cut)
            {
                spans.push((cut, one));
                after = one;
            }
        }
        (text, spans)
    }

    #[test]
    fn every_unit_of_a_drawn_partition_has_one_reading_in_every_fold() {
        let mut seed = 578u64;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 33) as usize) % n.max(1)
        };
        let layers = [
            TextLayer::Lines,
            TextLayer::Paragraphs,
            TextLayer::Document,
            TextLayer::Sentences(SENTENCE_RULE),
            TextLayer::Sentences(SentenceRule { marks: SentenceEnd::Marks, line_ends: LineEnd::BeforeNoLowercase }),
            TextLayer::Sentences(SentenceRule { marks: SentenceEnd::MarksNotAbbreviated, line_ends: LineEnd::Never }),
            TextLayer::Clauses(SENTENCE_RULE, ClauseEnd::EveryMark),
            TextLayer::Clauses(SENTENCE_RULE, ClauseEnd::StrongMarks),
        ];
        let detect = crate::lens::parse("detect").expect("detect parses");
        for draw in 0..200 {
            let (text, spans) = drawn_partition(&mut next);
            let bytes = text.as_bytes();
            let layer = UnitLayer::partition(spans.clone(), bytes.len()).expect("in order");
            let toks = lex(bytes);
            let units = layer.units(&toks, bytes);
            let starts: Vec<usize> = spans.iter().map(|&(start, _)| start).collect();
            assert_eq!(units.iter().map(|u| u.start).collect::<Vec<_>>(), starts, "draw {draw} over {text:?}");
            let ctx = crate::profile::AxisCtx::new(bytes);
            let magnitudes: Vec<crate::profile::MagnitudeProfile> = crate::profile::fold_tiles_across_cores(&units, &toks, bytes.len(), &ctx);
            assert_eq!(magnitudes.len(), units.len(), "draw {draw}: the magnitude tiles");
            let gravity = crate::gravity::Readings::read_units(&units, &toks);
            assert_eq!(gravity.len(), units.len(), "draw {draw}: the gravity units");
            let observed = crate::observation::analyze_supertokens(&units, &crate::observation::ObservationConfig::default());
            assert_eq!(observed.frames.len(), units.len(), "draw {draw}: the observation units");
            let c = crate::context::Contexts::read_layered(&toks, bytes, &crate::context::ContextConfig::default(), &layer);
            assert_eq!(
                (c.field.of_unit.len(), c.field.at_unit.len(), c.field.agreement.len()),
                (units.len(), units.len(), units.len()),
                "draw {draw}: the context's units"
            );
            for i in 0..toks.len() {
                if let Some(u) = c.supers.index_of(i) {
                    let read = (c.at(crate::context::Fold::Unit, i), c.at(crate::context::Fold::Units, i));
                    assert_eq!(read, (c.field.of_unit[u], c.field.at_unit[u]), "draw {draw}: token {i} reads its unit {u}");
                }
            }
            // The same draw through every text layer and rule, over the lex
            // and over detection's cut, which nests a value's words.
            let reading = crate::lens::read(bytes, &detect).expect("the text reads");
            for (over, of) in [(&toks[..], bytes), (reading.flat_tokens(), &reading.bytes[..])] {
                for tl in layers {
                    let read = text_units(over, of, tl);
                    let in_order = read.windows(2).all(|w| w[0].end <= w[1].start);
                    let inside = read.iter().all(|u| u.start <= u.end && u.end <= of.len());
                    assert!(in_order && inside, "draw {draw}: {tl:?} over {text:?}");
                    assert_eq!(read, text_units_walked(over, of, tl), "draw {draw}: {tl:?} is one walk's");
                }
            }
        }
    }

    #[test]
    fn a_layer_with_no_unit_ending_anywhere_reads_one_unit_across_the_cores_as_in_one_walk() {
        let wrapped = "one two three\nfour five six\nseven, eight; nine\n  ten eleven twelve\n".repeat(20);
        let bytes = wrapped.as_bytes();
        let all = lex(bytes);
        for layer in [TextLayer::Paragraphs, TextLayer::Sentences(SENTENCE_RULE)] {
            let walked = text_units_walked(&all, bytes, layer);
            assert_eq!(walked.len(), 1, "{layer:?}: no unit ends in the text");
            for piece in [3, 5, 8, 64] {
                assert_eq!(text_units_across_cores(&all, bytes, layer, piece), Ok(walked.clone()), "{layer:?} in pieces of {piece}");
            }
        }
    }

    #[test]
    fn a_line_end_ends_a_sentence_before_a_line_that_begins_with_no_lowercase_letter() {
        let text = "## Heading\nThe text goes on\nover a wrapped line.\n- an item\n- Another item";
        let marks = SentenceEnd::MarksThenNoLowercase;
        assert_eq!(layer_texts(text, TextLayer::Sentences(by(marks))), ["## Heading\nThe text goes on\nover a wrapped line.", "- an item\n- Another item"]);
        let lines = SentenceRule { marks, line_ends: LineEnd::BeforeNoLowercase };
        assert_eq!(
            layer_texts(text, TextLayer::Sentences(lines)),
            ["## Heading", "The text goes on\nover a wrapped line.", "- an item", "- Another item"]
        );
        assert_eq!(
            layer_texts(text, TextLayer::Clauses(lines, ClauseEnd::EveryMark)),
            ["## Heading", "The text goes on\nover a wrapped line.", "- an item", "- Another item"]
        );
    }

    #[test]
    fn each_sentence_rule_ends_the_sentences_its_marks_close() {
        let text = "He said \"Stop.\" Then Dr. Smith left, e.g. at 3.5 p.m. (See U.S. law.) Was it? Yes!";
        assert_eq!(
            layer_texts(text, TextLayer::Sentences(by(SentenceEnd::Marks))),
            ["He said \"Stop.\"", "Then Dr.", "Smith left, e.g.", "at 3.5 p.m.", "(See U.S.", "law.)", "Was it?", "Yes!"]
        );
        assert_eq!(
            layer_texts(text, TextLayer::Sentences(by(SentenceEnd::MarksThenNoLowercase))),
            ["He said \"Stop.\"", "Then Dr.", "Smith left, e.g. at 3.5 p.m.", "(See U.S. law.)", "Was it?", "Yes!"]
        );
        assert_eq!(
            layer_texts(text, TextLayer::Sentences(by(SentenceEnd::MarksNotAbbreviated))),
            ["He said \"Stop.\"", "Then Dr. Smith left, e.g. at 3.5 p.m.", "(See U.S. law.)", "Was it?", "Yes!"]
        );
        // A mark with no space after it ends nothing, and a run of marks ends
        // one sentence.
        assert_eq!(layer_texts("a.b c?! D... e", TextLayer::Sentences(by(SentenceEnd::Marks))), ["a.b c?!", "D...", "e"]);
        assert_eq!(layer_texts("a.b c?! D... e", TextLayer::Sentences(by(SentenceEnd::MarksThenNoLowercase))), ["a.b c?!", "D... e"]);
    }

    #[test]
    fn each_clause_rule_ends_the_clauses_its_marks_close() {
        let text = "First, we read; then we wait: done - or not \u{2014} fine. Next, well-known.";
        let rule = by(SentenceEnd::MarksThenNoLowercase);
        assert_eq!(
            layer_texts(text, TextLayer::Clauses(rule, ClauseEnd::EveryMark)),
            ["First,", "we read;", "then we wait:", "done -", "or not \u{2014}", "fine.", "Next,", "well-known."]
        );
        assert_eq!(
            layer_texts(text, TextLayer::Clauses(rule, ClauseEnd::StrongMarks)),
            ["First, we read;", "then we wait:", "done -", "or not \u{2014}", "fine.", "Next, well-known."]
        );
    }

    #[test]
    fn lines_paragraphs_and_the_document_end_at_line_ends_and_blank_lines() {
        let text = "one two\nthree\n\nfour five\n  \n six";
        assert_eq!(layer_texts(text, TextLayer::Lines), ["one two", "three", "four five", "six"]);
        assert_eq!(layer_texts(text, TextLayer::Paragraphs), ["one two\nthree", "four five", "six"]);
        assert_eq!(layer_texts(text, TextLayer::Document), [text.trim()]);
        // A blank line ends a sentence and a clause where no mark does.
        let rule = by(SentenceEnd::MarksThenNoLowercase);
        assert_eq!(layer_texts("a b\n\nc d", TextLayer::Sentences(rule)), ["a b", "c d"]);
        assert_eq!(layer_texts("a b\nc d", TextLayer::Sentences(rule)), ["a b\nc d"]);
        assert_eq!(layer_texts("a b\n\nc d", TextLayer::Clauses(rule, ClauseEnd::EveryMark)), ["a b", "c d"]);
        assert!(layer_texts("  \n ", TextLayer::Document).is_empty());
    }

    #[test]
    fn every_text_layer_holds_each_significant_token_once_in_order() {
        const PIECES: [&str; 18] = ["cat", "Dog", " ", "\n", "\n\n", ". ", "? ", "!", ",", "; ", " - ", "(", ")", "\"Hi.\"", "e.g.", "Dr.", "3.5", "\u{2014}"];
        let layers = [
            TextLayer::Lines,
            TextLayer::Paragraphs,
            TextLayer::Document,
            TextLayer::Sentences(by(SentenceEnd::Marks)),
            TextLayer::Sentences(by(SentenceEnd::MarksThenNoLowercase)),
            TextLayer::Sentences(by(SentenceEnd::MarksNotAbbreviated)),
            TextLayer::Sentences(SentenceRule { marks: SentenceEnd::MarksThenNoLowercase, line_ends: LineEnd::BeforeNoLowercase }),
            TextLayer::Clauses(by(SentenceEnd::Marks), ClauseEnd::EveryMark),
            TextLayer::Clauses(by(SentenceEnd::MarksNotAbbreviated), ClauseEnd::StrongMarks),
            TextLayer::Clauses(SentenceRule { marks: SentenceEnd::Marks, line_ends: LineEnd::BeforeNoLowercase }, ClauseEnd::EveryMark),
        ];
        let mut state = 7u64;
        for round in 0..300 {
            let mut text = String::new();
            for _ in 0..(round % 40) {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                text.push_str(PIECES[(state >> 33) as usize % PIECES.len()]);
                text.push(' ');
            }
            let bytes = text.as_bytes();
            let all = lex(bytes);
            let significant: Vec<Token> = all.iter().filter(|t| t.is_significant()).cloned().collect();
            for layer in layers {
                let units = text_units(&all, bytes, layer);
                assert_eq!(units, text_units(&significant, bytes, layer), "{layer:?} over {text:?}: the whitespace tokens change no unit");
                let walked = text_units_between(&all, bytes, layer, 0..all.len(), 0).expect("a lex nests no token").0;
                assert_eq!(units, walked, "{layer:?} over {text:?}: the units are one walk's");
                for piece in [1, 2, 3, 5, 8] {
                    for toks in [&all, &significant] {
                        assert_eq!(text_units_across_cores(toks, bytes, layer, piece), Ok(walked.clone()), "{layer:?} over {text:?} in pieces of {piece}: the units are one walk's");
                    }
                }
                let mut held = 0;
                for (k, unit) in units.iter().enumerate() {
                    let inside: Vec<&Token> = significant.iter().filter(|t| t.start() >= unit.start && t.end() <= unit.end).collect();
                    assert!(!inside.is_empty(), "{layer:?} over {text:?}: unit {k} holds a token");
                    assert_eq!((inside[0].start(), inside[inside.len() - 1].end()), (unit.start, unit.end), "{layer:?} over {text:?}: unit {k} spans its tokens");
                    if k > 0 {
                        assert!(units[k - 1].end <= unit.start, "{layer:?} over {text:?}: units {k} and the one before it are in order and apart");
                    }
                    held += inside.len();
                }
                assert_eq!(held, significant.len(), "{layer:?} over {text:?}: every significant token is in a unit");
            }
        }
    }

    /// The significant tokens of `toks` inside `unit`, found by checking
    /// every token.
    fn inside_by_checking<'t>(unit: &SuperToken, toks: &'t [Token]) -> Vec<&'t Token> {
        toks.iter().filter(|t| t.start() >= unit.start && t.end() <= unit.end && t.is_significant()).collect()
    }

    /// Each key's place among the keys before it, found by checking every
    /// key before it.
    fn earlier_by_checking<K: PartialEq>(keys: &[K]) -> Vec<Earlier> {
        (0..keys.len())
            .map(|k| Earlier { nearest: (0..k).rev().find(|&j| keys[j] == keys[k]), count: (0..k).filter(|&j| keys[j] == keys[k]).count() })
            .collect()
    }

    /// What each of `units` holds of `below`, found by checking every unit
    /// of `below` against each and every token against each unit of `below`.
    fn composition_by_checking(units: &[SuperToken], below: &[SuperToken], toks: &[Token]) -> Vec<Composition> {
        units
            .iter()
            .map(|u| {
                let inside: Vec<usize> = below.iter().filter(|b| b.start >= u.start && b.end <= u.end).map(|b| inside_by_checking(b, toks).len()).collect();
                let crossing = below.iter().filter(|b| b.start >= u.start && b.start < u.end && b.end > u.end).count();
                let sizes = match (inside.iter().min(), inside.iter().max()) {
                    (Some(&fewest), Some(&most)) => Some(Sizes { fewest, most, mean: inside.iter().sum::<usize>() as f64 / inside.len() as f64 }),
                    _ => None,
                };
                Composition { units: inside.len(), crossing, sizes }
            })
            .collect()
    }

    #[test]
    fn a_unit_echoes_the_nearest_earlier_unit_of_its_key_and_of_its_shape() {
        use crate::orbit::{CaseFold, OrbitGroup};
        let text = "Stop here.\nGo on.\nSTOP HERE.\nStop here.\nGo  on.";
        let bytes = text.as_bytes();
        let toks = lex(bytes);
        let units = text_units(&toks, bytes, TextLayer::Lines);
        assert_eq!(units.len(), 5);
        let read = |key| unit_echoes(&units, &toks, bytes, key).expect("room for the keys").iter().map(|e| (e.nearest, e.count)).collect::<Vec<_>>();
        // As written, the fourth line is the first's again, and the fifth,
        // with two spaces, is no line's.
        assert_eq!(read(UnitKey::Text), [(None, 0), (None, 0), (None, 0), (Some(0), 1), (None, 0)]);
        // Folded, the third is the first's and the fourth the third's.
        assert_eq!(read(UnitKey::Folded), [(None, 0), (None, 0), (Some(0), 1), (Some(2), 2), (None, 0)]);
        // By its tokens, the space between them left out, the fifth is the
        // second's.
        assert_eq!(read(UnitKey::Orbit(OrbitGroup::Identity)), [(None, 0), (None, 0), (None, 0), (Some(0), 1), (Some(1), 1)]);
        assert_eq!(read(UnitKey::Orbit(OrbitGroup::Case(CaseFold::Simple))), [(None, 0), (None, 0), (Some(0), 1), (Some(2), 2), (Some(1), 1)]);
        // A capitalized word, a short word and a period: every line but the
        // shouted one has that shape.
        let shapes: Vec<(Option<usize>, usize)> = unit_shapes(&units, &toks, bytes).expect("room for the classes").iter().map(|e| (e.nearest, e.count)).collect();
        assert_eq!(shapes, [(None, 0), (Some(0), 1), (None, 0), (Some(1), 2), (Some(3), 3)]);
        let seam = crate::seam::analyze_with(bytes, &crate::seam::SeamConfig::default());
        let relations = unit_relations(&units, &toks, bytes, Some(&seam), UnitKey::Text, None).expect("room for the relations");
        let at_starts = unit_relations(&units, &toks, bytes, None, UnitKey::Text, None).expect("room for the relations");
        assert_eq!(at_starts, relations, "the strengths read at the starts are the field's");
        assert_eq!(relations[0].seam, None, "the first line has no cut before it");
        assert!(relations[1..].iter().all(|r| r.seam.is_some()), "every other line has one");
        assert_eq!(relations[4].bound, None, "the last line has no cut after it");
        assert!(relations[..4].iter().all(|r| r.bound.is_some()), "every other line has one");
        assert!(relations.iter().all(|r| r.holds.is_none()), "no layer below is given");
    }

    #[test]
    fn a_unit_holds_the_units_below_inside_it_and_counts_those_crossing_its_end() {
        let text = "One, two. Three.\n\nFour, five six.";
        let bytes = text.as_bytes();
        let toks = lex(bytes);
        let paragraphs = text_units(&toks, bytes, TextLayer::Paragraphs);
        let clauses = text_units(&toks, bytes, TextLayer::Clauses(SENTENCE_RULE, CLAUSE_RULE));
        assert_eq!((paragraphs.len(), clauses.len()), (2, 5));
        let held = unit_composition(&paragraphs, &clauses, &toks).expect("room for the result");
        assert_eq!(held[0], Composition { units: 3, crossing: 0, sizes: Some(Sizes { fewest: 2, most: 2, mean: 2.0 }) });
        assert_eq!(held[1], Composition { units: 2, crossing: 0, sizes: Some(Sizes { fewest: 2, most: 3, mean: 2.5 }) });
        // Spans cut inside "two": the clause "two." starts inside the first
        // and ends past it, so neither span holds it.
        let spans = UnitLayer::partition(vec![(0, 6), (6, bytes.len())], bytes.len()).expect("in order").units(&toks, bytes);
        let crossed = unit_composition(&spans, &clauses, &toks).expect("room for the result");
        assert_eq!(crossed[0], Composition { units: 1, crossing: 1, sizes: Some(Sizes { fewest: 2, most: 2, mean: 2.0 }) });
        assert_eq!((crossed[1].units, crossed[1].crossing), (3, 0));
        // A clause holds no paragraph, and the first one's end crosses it.
        let none = unit_composition(&clauses[..1], &paragraphs, &toks).expect("room for the result");
        assert_eq!(none[0], Composition { units: 0, crossing: 1, sizes: None });
    }

    #[test]
    fn the_relations_are_refused_where_the_system_refuses_their_room() {
        let text = "Stop here.\nGo on.\nSTOP HERE.\nStop here.\nGo  on.";
        let bytes = text.as_bytes();
        let toks = lex(bytes);
        let units = text_units(&toks, bytes, TextLayer::Lines);
        let seam = crate::seam::analyze_with(bytes, &crate::seam::SeamConfig::default());
        let tokens = UnitKey::Orbit(crate::orbit::OrbitGroup::Identity);
        let ceiling = crate::spill::Ceiling::vectors(16);
        let refused = unit_relations(&units, &toks, bytes, Some(&seam), tokens, Some(&units));
        let composition = unit_composition(&units, &units, &toks);
        let strengths = crate::seam::boundaries_at(bytes, &crate::seam::SeamConfig::default(), &[1; 17]);
        drop(ceiling);
        assert!(matches!(refused, Err(Refused::Memory { .. })), "{refused:?}");
        assert!(matches!(composition, Err(Refused::Memory { .. })), "{composition:?}");
        assert!(matches!(strengths, Err(Refused::Memory { .. })), "{strengths:?}");
        assert!(unit_relations(&units, &toks, bytes, Some(&seam), tokens, Some(&units)).is_ok(), "the room is given past the ceiling");
        assert!(unit_relations(&units, &toks, bytes, None, tokens, Some(&units)).is_ok(), "and with the strengths read at the starts");
    }

    #[test]
    fn a_reading_of_units_names_its_layer_and_the_layer_below_each_by_the_rules_it_reads() {
        let bytes = b"red, green; blue. Next one.";
        let named = |layer, below, marks, clauses, partition| UnitLayer::named_with_below(layer, below, marks, None, clauses, partition, bytes);
        let (read, held) = named(Some("sentence"), Some("clause"), None, Some("strong"), None).expect("both are named");
        assert_eq!(read, UnitLayer::Text(TextLayer::Sentences(SENTENCE_RULE)));
        assert_eq!(held, Some(UnitLayer::Text(TextLayer::Clauses(SENTENCE_RULE, ClauseEnd::StrongMarks))));
        // A rule the layer below reads alone is given to it alone.
        let (read, held) = named(Some("paragraph"), Some("sentence"), Some("marks"), None, None).expect("the layer below reads the rule");
        assert_eq!(read, UnitLayer::Text(TextLayer::Paragraphs));
        assert_eq!(held, Some(UnitLayer::Text(TextLayer::Sentences(SentenceRule { marks: SentenceEnd::Marks, line_ends: SENTENCE_RULE.line_ends }))));
        assert_eq!(named(None, None, None, None, None), Ok((UnitLayer::Role, None)));
        let (read, _) = named(None, Some("clause"), None, None, Some(vec![(0, 4), (5, 27)])).expect("a partition is the layer read");
        assert_eq!(read, UnitLayer::Partition(vec![(0, 4), (5, 27)]));
        for (layer, below, marks, clauses, partition, said) in [
            (Some("line"), Some("paragraph"), Some("marks"), None, None, "neither layer read is one"),
            (Some("sentence"), Some("line"), None, Some("strong"), None, "neither layer read is one"),
            (Some("line"), None, None, None, Some(vec![(0, 3)]), "name the partition layer or none"),
            (None, Some("partition"), None, None, None, "not the layer below it"),
            (Some("verse"), None, None, None, None, "the layer is one of"),
        ] {
            let refused = named(layer, below, marks, clauses, partition).expect_err("refused");
            assert!(refused.contains(said), "{refused}");
        }
    }

    #[test]
    fn every_relation_of_a_drawn_layer_is_what_checking_every_unit_reads() {
        use crate::orbit::{CaseFold, OrbitGroup};
        let mut seed = 5_780u64;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 33) as usize) % n.max(1)
        };
        let keys = [
            UnitKey::Text,
            UnitKey::Folded,
            UnitKey::Orbit(OrbitGroup::Identity),
            UnitKey::Orbit(OrbitGroup::Case(CaseFold::Simple)),
            UnitKey::Orbit(OrbitGroup::Shape),
            UnitKey::Orbit(OrbitGroup::Numeric),
        ];
        let detect = crate::lens::parse("detect").expect("detect parses");
        let (mut echoed, mut shaped, mut inside, mut crossing) = (0, 0, 0, 0);
        for draw in 0..150 {
            let (text, spans) = drawn_partition(&mut next);
            let reading = crate::lens::read(text.as_bytes(), &detect).expect("the text reads");
            assert_eq!(reading.bytes[..], *text.as_bytes(), "draw {draw}: detection decodes none of a drawn text");
            let lexed = lex(text.as_bytes());
            // The lex with the role cut's units, and detection's cut, which
            // nests a value's words, with its records.
            let records = UnitLayer::Records(reading.supertokens.as_slice().to_vec());
            for (toks, first) in [(&lexed[..], UnitLayer::Role), (reading.flat_tokens(), records)] {
                let bytes = text.as_bytes();
                let layers = [
                    first,
                    UnitLayer::Text(TextLayer::Lines),
                    UnitLayer::Text(TextLayer::Sentences(SENTENCE_RULE)),
                    UnitLayer::Text(TextLayer::Clauses(SENTENCE_RULE, CLAUSE_RULE)),
                    UnitLayer::Text(TextLayer::Paragraphs),
                    UnitLayer::Text(TextLayer::Document),
                    UnitLayer::partition(spans.clone(), bytes.len()).expect("the drawn spans are in order and inside the text"),
                ];
                let seam = crate::seam::analyze_with(bytes, &crate::seam::SeamConfig::default());
                let cut: Vec<Vec<SuperToken>> = layers.iter().map(|layer| layer.units(toks, bytes)).collect();
                for (l, units) in cut.iter().enumerate() {
                    let below = &cut[(l + 1) % cut.len()];
                    let what = format!("draw {draw}, the {} layer over {text:?}", layers[l].name());
                    for key in keys {
                        let checked = match key {
                            UnitKey::Text => earlier_by_checking(&units.iter().map(|u| bytes[u.start..u.end].to_vec()).collect::<Vec<_>>()),
                            UnitKey::Folded => {
                                let fold = OrbitGroup::Case(CaseFold::Simple);
                                earlier_by_checking(&units.iter().map(|u| crate::orbit::canonical(&bytes[u.start..u.end], fold)).collect::<Vec<_>>())
                            }
                            UnitKey::Orbit(group) => earlier_by_checking(
                                &units
                                    .iter()
                                    .map(|u| inside_by_checking(u, toks).iter().map(|t| crate::orbit::canonical(&bytes[t.span()], group)).collect::<Vec<_>>())
                                    .collect::<Vec<_>>(),
                            ),
                        };
                        let read = unit_echoes(units, toks, bytes, key).expect("room for the keys");
                        assert_eq!(read, checked, "{what}: the echoes under {key:?}");
                        echoed += read.iter().filter(|e| e.nearest.is_some()).count();
                    }
                    let shapes = earlier_by_checking(
                        &units
                            .iter()
                            .map(|u| inside_by_checking(u, toks).iter().map(|t| crate::shape::shape_class(t.kind, &bytes[t.span()])).collect::<Vec<_>>())
                            .collect::<Vec<_>>(),
                    );
                    let gravity = crate::gravity::Readings::read_units(units, toks);
                    let held = composition_by_checking(units, below, toks);
                    let relations = unit_relations(units, toks, bytes, None, UnitKey::Text, Some(below)).expect("room for the relations");
                    assert_eq!(relations.len(), units.len(), "{what}");
                    for (k, (r, u)) in relations.iter().zip(units).enumerate() {
                        assert_eq!(r.shape, shapes[k], "{what}: unit {k}'s shape");
                        let before = (u.start > 0 && u.start < seam.boundary.len()).then(|| seam.boundary[u.start]);
                        assert_eq!(r.seam.map(f32::to_bits), before.map(f32::to_bits), "{what}: the seam before unit {k}");
                        let after = if k + 1 < units.len() { gravity.reading_of(k + 1).bound } else { None };
                        assert_eq!(r.bound.map(f32::to_bits), after.map(f32::to_bits), "{what}: the bound after unit {k}");
                        assert_eq!(r.holds, Some(held[k]), "{what}: what unit {k} holds");
                        shaped += usize::from(r.shape.nearest.is_some());
                        inside += held[k].units;
                        crossing += held[k].crossing;
                    }
                }
            }
        }
        assert!(echoed > 0 && shaped > 0 && inside > 0 && crossing > 0, "the draws find echoes {echoed}, shapes {shaped}, units inside {inside} and crossing {crossing}");
    }
}

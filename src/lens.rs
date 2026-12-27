//! Lenses: what turns data at one grain into the next.
//!
//! TREX reads data in three grains: bytes; tokens, which are data about
//! bytes; and supertokens, which group tokens. A lens turns one grain into
//! the next. An unwrap lens turns encoded bytes, such as text in another
//! encoding or a base64 payload, into the bytes they decode to. A cut lens
//! turns bytes into tokens and the supertokens over them: `standard` is the
//! cut that patterns read, `compress` is the cut whose tokens a compressor
//! codes, and `samples` cuts PCM bytes into one token a sample
//! ([`crate::samples`]).
//!
//! A lens expression names lenses and combines them with TREX's pattern
//! algebra, each operator meaning what it means in a pattern:
//!
//! | Form | Meaning |
//! |---|---|
//! | `A B` | a chain: `B` reads what `A` produced |
//! | `A \| B` | the first that reads, tried again when a later step cannot read |
//! | `A \|\| B` | the reading that covers the most input, the leftmost on a tie |
//! | `A \|> B` | the first whose own reading succeeds, never tried again |
//! | `A?` `A+` `A*` | optional, one or more times, any number of times |
//! | `(A)` | a group |
//! | `A{key=value,flag}` | a lens with a body: the keys a cut with parameters takes, `samples{bits=16,channels=2,little,signed,rate=44100}` |
//!
//! A reading has one cut, and every lens reads bytes, so an unwrap after the
//! cut or a second cut cannot read. A reading whose lenses end at bytes is
//! cut by `standard`, unless `detect` ended it and the bytes are a PCM
//! stream, by the fields an unwrap lens carried or by the measured
//! detector, which `samples` cuts.
//!
//! `detect` applies the unwrap lenses detection names for the bytes, one
//! after another, as [`crate::detect::unwrap_lens`] names them, and none
//! where it names none, so it always reads. A token listing given no lens
//! reads through it.
//!
//! A pattern file declares a lens of its own as `lens NAME = EXPR`, over the
//! lenses TREX ships and the ones declared above it, and tests it with
//! `test lens NAME accepts "input" as "bytes" rejects "input"`;
//! [`parse_with`] reads an expression that names one.
//!
//! ```
//! use trex::lens::{parse, read};
//!
//! // A base64 payload holding path data, cut as a compressor reads it.
//! let expr = parse("base64? compress").expect("a lens expression");
//! let reading = read(b"TTEuNSAtLjU=", &expr).expect("a reading");
//! assert_eq!(reading.path, ["base64", "compress"]);
//! assert_eq!(reading.bytes, b"M1.5 -.5");
//! let cut: Vec<&[u8]> = reading.tokens.walk().map(|placed| placed.record).filter(|t| t.is_significant()).map(|t| &reading.bytes[t.span()]).collect();
//! assert_eq!(cut, [&b"M"[..], b"1.5", b"-.5"]);
//! ```

use crate::custom::{DeclaredLens, ShapeSet};
use crate::encoding::{self, Encoding};
use crate::events::EventsLayout;
use crate::lexer::{Compress, Profile, Standard};
use crate::pixels::{PixelAxes, PixelLayout};
use crate::csv::TableLayout;
use crate::instructions::CodeLayout;
use crate::json::JsonLayout;
use crate::repeats::Grammar;
use crate::rows::RowsLayout;
use crate::samples::SampleLayout;
use crate::spill::{Bytes, Placement, ReadError, Refused, Store};
use crate::supertoken::{Folds, Layer, SuperToken};
use crate::token::Token;
use crate::xml::XmlLayout;
use crate::yaml::YamlLayout;

/// The layout of the stream a cut read: a sample stream's, an image's, a
/// bit cut's atoms', a code section's, a database member's, an event
/// stream's, a JSON text's, a table's, an XML document's, a YAML stream's, a
/// mesh's or a DICOM data set's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Samples(SampleLayout),
    Pixels(PixelLayout),
    Bits(crate::bits::BitLayout),
    Instructions(CodeLayout),
    Rows(RowsLayout),
    Events(EventsLayout),
    Json(JsonLayout),
    Table(TableLayout),
    Xml(XmlLayout),
    Yaml(YamlLayout),
    Mesh(crate::mesh::MeshLayout),
    Dicom(crate::dicom::DicomLayout),
}

impl Layout {
    /// The sample stream's layout, where the cut read one.
    #[must_use]
    pub fn samples(self) -> Option<SampleLayout> {
        match self {
            Layout::Samples(layout) => Some(layout),
            Layout::Pixels(_) | Layout::Bits(_) | Layout::Instructions(_) | Layout::Rows(_) | Layout::Events(_) | Layout::Json(_) | Layout::Table(_) | Layout::Xml(_) | Layout::Yaml(_) | Layout::Mesh(_) | Layout::Dicom(_) => None,
        }
    }

    /// The image's layout, where the cut read one.
    #[must_use]
    pub fn pixels(self) -> Option<PixelLayout> {
        match self {
            Layout::Pixels(layout) => Some(layout),
            Layout::Samples(_) | Layout::Bits(_) | Layout::Instructions(_) | Layout::Rows(_) | Layout::Events(_) | Layout::Json(_) | Layout::Table(_) | Layout::Xml(_) | Layout::Yaml(_) | Layout::Mesh(_) | Layout::Dicom(_) => None,
        }
    }

    /// The bit cut's layout, where the cut read atoms.
    #[must_use]
    pub fn bits(self) -> Option<crate::bits::BitLayout> {
        match self {
            Layout::Bits(layout) => Some(layout),
            Layout::Samples(_) | Layout::Pixels(_) | Layout::Instructions(_) | Layout::Rows(_) | Layout::Events(_) | Layout::Json(_) | Layout::Table(_) | Layout::Xml(_) | Layout::Yaml(_) | Layout::Mesh(_) | Layout::Dicom(_) => None,
        }
    }

    /// The code section's layout, where the cut read one.
    #[must_use]
    pub fn instructions(self) -> Option<CodeLayout> {
        match self {
            Layout::Instructions(layout) => Some(layout),
            Layout::Samples(_) | Layout::Pixels(_) | Layout::Bits(_) | Layout::Rows(_) | Layout::Events(_) | Layout::Json(_) | Layout::Table(_) | Layout::Xml(_) | Layout::Yaml(_) | Layout::Mesh(_) | Layout::Dicom(_) => None,
        }
    }

    /// The database member's layout, where the cut read one.
    #[must_use]
    pub fn rows(self) -> Option<RowsLayout> {
        match self {
            Layout::Rows(layout) => Some(layout),
            Layout::Samples(_) | Layout::Pixels(_) | Layout::Bits(_) | Layout::Instructions(_) | Layout::Events(_) | Layout::Json(_) | Layout::Table(_) | Layout::Xml(_) | Layout::Yaml(_) | Layout::Mesh(_) | Layout::Dicom(_) => None,
        }
    }

    /// The event stream's layout, where the cut read one.
    #[must_use]
    pub fn events(self) -> Option<EventsLayout> {
        match self {
            Layout::Events(layout) => Some(layout),
            Layout::Samples(_) | Layout::Pixels(_) | Layout::Bits(_) | Layout::Instructions(_) | Layout::Rows(_) | Layout::Json(_) | Layout::Table(_) | Layout::Xml(_) | Layout::Yaml(_) | Layout::Mesh(_) | Layout::Dicom(_) => None,
        }
    }

    /// The JSON text's layout, where the cut read one.
    #[must_use]
    pub fn json(self) -> Option<JsonLayout> {
        match self {
            Layout::Json(layout) => Some(layout),
            Layout::Samples(_) | Layout::Pixels(_) | Layout::Bits(_) | Layout::Instructions(_) | Layout::Rows(_) | Layout::Events(_) | Layout::Table(_) | Layout::Xml(_) | Layout::Yaml(_) | Layout::Mesh(_) | Layout::Dicom(_) => None,
        }
    }

    /// The table's layout, where the cut read one.
    #[must_use]
    pub fn table(self) -> Option<TableLayout> {
        match self {
            Layout::Table(layout) => Some(layout),
            Layout::Samples(_) | Layout::Pixels(_) | Layout::Bits(_) | Layout::Instructions(_) | Layout::Rows(_) | Layout::Events(_) | Layout::Json(_) | Layout::Xml(_) | Layout::Yaml(_) | Layout::Mesh(_) | Layout::Dicom(_) => None,
        }
    }

    /// The XML document's layout, where the cut read one.
    #[must_use]
    pub fn xml(self) -> Option<XmlLayout> {
        match self {
            Layout::Xml(layout) => Some(layout),
            Layout::Samples(_) | Layout::Pixels(_) | Layout::Bits(_) | Layout::Instructions(_) | Layout::Rows(_) | Layout::Events(_) | Layout::Json(_) | Layout::Table(_) | Layout::Yaml(_) | Layout::Mesh(_) | Layout::Dicom(_) => None,
        }
    }

    /// The YAML stream's layout, where the cut read one.
    #[must_use]
    pub fn yaml(self) -> Option<YamlLayout> {
        match self {
            Layout::Yaml(layout) => Some(layout),
            Layout::Samples(_) | Layout::Pixels(_) | Layout::Bits(_) | Layout::Instructions(_) | Layout::Rows(_) | Layout::Events(_) | Layout::Json(_) | Layout::Table(_) | Layout::Xml(_) | Layout::Mesh(_) | Layout::Dicom(_) => None,
        }
    }

    /// The mesh's layout, where the cut read one.
    #[must_use]
    pub fn mesh(self) -> Option<crate::mesh::MeshLayout> {
        match self {
            Layout::Mesh(layout) => Some(layout),
            Layout::Samples(_) | Layout::Pixels(_) | Layout::Bits(_) | Layout::Instructions(_) | Layout::Rows(_) | Layout::Events(_) | Layout::Json(_) | Layout::Table(_) | Layout::Xml(_) | Layout::Yaml(_) | Layout::Dicom(_) => None,
        }
    }

    /// The DICOM data set's layout, where the cut read one.
    #[must_use]
    pub fn dicom(self) -> Option<crate::dicom::DicomLayout> {
        match self {
            Layout::Dicom(layout) => Some(layout),
            Layout::Samples(_) | Layout::Pixels(_) | Layout::Bits(_) | Layout::Instructions(_) | Layout::Rows(_) | Layout::Events(_) | Layout::Json(_) | Layout::Table(_) | Layout::Xml(_) | Layout::Yaml(_) | Layout::Mesh(_) => None,
        }
    }

    /// Whether the layout is structured data, a JSON text's, a table's, an
    /// XML document's, a YAML stream's or a DICOM data set's, which the
    /// patterns reading names, members and records read.
    #[must_use]
    pub fn is_structured(self) -> bool {
        matches!(self, Layout::Json(_) | Layout::Table(_) | Layout::Xml(_) | Layout::Yaml(_) | Layout::Dicom(_))
    }
}

/// What a cut made: the tokens, the supertokens over them with their folds,
/// the layers the cut added, the layout of the stream where the cut read one,
/// and the pixel axes where it read an image.
#[derive(Clone, Debug)]
pub struct Cutting {
    /// The tokens, whitespace included, as a grammar of what repeats; they
    /// cover the bytes in order.
    pub tokens: Grammar<Token>,
    /// The supertokens over the tokens, the cut's partition, in memory or
    /// spilled.
    pub supertokens: Store<SuperToken>,
    /// One fold for each supertoken where the cut gave them, else none.
    pub folds: Folds,
    /// The groupings the cut added over its partition.
    pub layers: Vec<Layer>,
    /// The layout of the stream the cut read, for the samples and pixels
    /// cuts.
    pub layout: Option<Layout>,
    /// The axes over every pixel, for the pixels cut.
    pub axes: Option<PixelAxes>,
    /// What the cut read past without reading, one sentence each: an XML
    /// entity whose text is outside the file, its references kept as written.
    pub notes: Vec<String>,
}

impl Cutting {
    /// The tokens as one slice, for code that reads no grammar yet.
    ///
    /// # Panics
    ///
    /// Tokens that hold rules. No cut makes rules until every reader of a
    /// cutting reads a grammar.
    #[must_use]
    pub fn flat_tokens(&self) -> &[Token] {
        self.tokens.as_flat().expect("no cut makes rules until every reader of a cutting reads a grammar")
    }
}

/// What a cut with parameters reads: the bytes, the declared shapes, the
/// fields the unwrap lenses before it carried, and the keys of the body
/// written on the lens, each `(key, value)` with an empty value for a bare
/// flag.
pub struct CutInput<'a> {
    pub bytes: &'a [u8],
    pub shapes: &'a ShapeSet,
    pub fields: &'a [crate::detect::Field],
    pub params: &'a [(String, String)],
}

/// The keys of a lens body, in the order written, a bare flag with an empty
/// value.
pub type Params = Vec<(String, String)>;

/// What an unwrap lens made: the decoded bytes, where each came from among
/// the bytes it read, and what the header it opened says about them, for a cut
/// of the bytes that needs their layout; a WAV's `encoding`, `sample_rate`,
/// `channels` and `bits_per_sample` are such fields.
#[derive(Clone, Debug)]
pub struct Unwrapped {
    pub bytes: Bytes,
    pub map: StepMap,
    pub fields: Vec<crate::detect::Field>,
}

/// An unwrap lens that reads the keys of its body: what it makes from the
/// bytes it reads under the keys, in the order written.
pub type UnwrapWithBody = fn(&[u8], &[(String, String)]) -> Result<Unwrapped, ReadError>;

/// What a lens does to what it reads. Where it cannot read them, it says
/// why, and a refusal by the system stays a refusal.
#[derive(Clone, Copy)]
pub enum Op {
    /// Bytes into the bytes they decode to, with where each came from among
    /// the bytes read.
    Unwrap(fn(&[u8]) -> Result<Unwrapped, ReadError>),
    /// Bytes into the bytes they decode to under the keys of the lens body,
    /// with where each came from among the bytes read.
    UnwrapWith(UnwrapWithBody),
    /// Bytes into tokens and the supertokens over them, under the declared
    /// shapes, each structure made where the placement says.
    Cut(fn(&[u8], &ShapeSet, &Placement) -> Result<Cutting, ReadError>),
    /// Bytes into tokens and the supertokens over them, under the fields the
    /// reading carries and the keys of the lens body.
    CutWith(fn(&CutInput<'_>) -> Result<Cutting, ReadError>),
    /// Bytes through the unwrap lenses detection names for them, one after
    /// another; the bytes as they are where it names none.
    Detect,
}

/// A lens TREX ships.
#[derive(Clone, Copy)]
pub struct Lens {
    /// The name an expression writes.
    pub name: &'static str,
    /// What it reads, in a line.
    pub what: &'static str,
    /// What it does to what it reads.
    pub op: Op,
    /// Whether the cut reads the bytes as a binary layout, so a NUL byte
    /// among them is what the cut expects and no reason to refuse a listing.
    pub binary: bool,
}

impl Lens {
    /// Whether the lens cuts bytes into tokens, rather than unwrapping them.
    #[must_use]
    pub fn is_cut(&self) -> bool {
        matches!(self.op, Op::Cut(_) | Op::CutWith(_))
    }

    /// Whether the lens takes a `{key=value,...}` body.
    #[must_use]
    pub fn takes_body(&self) -> bool {
        matches!(self.op, Op::CutWith(_) | Op::UnwrapWith(_))
    }

    /// What the lens leaves: a cut, or bytes.
    #[must_use]
    pub fn kind(&self) -> Kind {
        if self.is_cut() { Kind::Cut } else { Kind::Unwrap }
    }
}

/// What a lens, or a lens expression, leaves where it reads: a cut, or
/// bytes for a cut after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Every way through ends in a cut.
    Cut,
    /// No way through ends in a cut.
    Unwrap,
    /// Some ways through end in a cut and some do not.
    Mixed,
}

impl Kind {
    /// A short, stable label: `cut`, `unwrap` or `mixed`.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Kind::Cut => "cut",
            Kind::Unwrap => "unwrap",
            Kind::Mixed => "mixed",
        }
    }
}

impl std::fmt::Debug for Lens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lens").field("name", &self.name).field("cut", &self.is_cut()).finish_non_exhaustive()
    }
}

/// The lenses TREX ships, in the order a listing gives them.
pub const LENSES: &[Lens] = &[
    Lens { name: "standard", what: "the cut that patterns read", op: Op::Cut(cut::<Standard>), binary: false },
    Lens {
        name: "compress",
        what: "the cut whose tokens a compressor codes: path commands apart from their numbers, signed numbers whole, the typed recognizers off except hex colors",
        op: Op::Cut(cut::<Compress>),
        binary: false,
    },
    Lens {
        name: "text",
        what: "text in UTF-16 or UTF-32, UTF-8 behind a byte order mark, or the encoding an XML declaration names where the bytes are valid in it, read as UTF-8",
        op: Op::Unwrap(text),
        binary: false,
    },
    Lens { name: "base64", what: "a base64 payload, its line breaks aside, read as the bytes it decodes to", op: Op::Unwrap(base64), binary: false },
    Lens { name: "gzip", what: "a gzip file, every member inflated and checked, read as the bytes it decodes to", op: Op::Unwrap(gzip), binary: false },
    Lens { name: "zlib", what: "a zlib stream, inflated and checked, read as the bytes it decodes to", op: Op::Unwrap(zlib), binary: false },
    Lens { name: "deflate", what: "a raw deflate stream, inflated, read as the bytes it decodes to", op: Op::Unwrap(deflate), binary: false },
    Lens { name: "xz", what: "an xz file, every block decoded and checked, read as the bytes it decodes to", op: Op::Unwrap(xz), binary: false },
    Lens { name: "lzip", what: "a lzip file, every member decoded and checked, read as the bytes it decodes to", op: Op::Unwrap(lzip), binary: false },
    Lens { name: "bzip2", what: "a bzip2 file, every block decoded and checked, read as the bytes it decodes to", op: Op::Unwrap(bzip2), binary: false },
    Lens { name: "zstd", what: "a Zstandard file, every frame decoded and checked, read as the bytes it decodes to", op: Op::Unwrap(zstd), binary: false },
    Lens { name: "lzw", what: "a compress file, its LZW codes decoded, read as the bytes it decodes to", op: Op::Unwrap(lzw), binary: false },
    Lens { name: "brotli", what: "a brotli stream, decoded with the static dictionary, read as the bytes it decodes to", op: Op::Unwrap(brotli), binary: false },
    Lens {
        name: "wav",
        what: "a WAV file, read as the sample bytes of its data chunk, the fmt chunk's layout carried as fields",
        op: Op::Unwrap(wav),
        binary: false,
    },
    Lens {
        name: "aiff",
        what: "an AIFF or AIFF-C file, read as the sample bytes of its SSND chunk, the COMM chunk's layout carried as fields",
        op: Op::Unwrap(aiff),
        binary: false,
    },
    Lens {
        name: "flac",
        what: "a FLAC stream, every frame decoded and checked, read as its samples interleaved, little-endian and signed, each in as many whole bytes as the stream's depth needs, the layout carried as fields",
        op: Op::Unwrap(flac),
        binary: false,
    },
    Lens {
        name: "dsf",
        what: "a DSF file, read as the DSD samples of its data chunk as stored, a bit each in the order its header gives, a block of each channel after another, the layout carried as fields, from which the bits cut reads a channel",
        op: Op::Unwrap(dsf),
        binary: false,
    },
    Lens {
        name: "bmp",
        what: "a BMP image, read as its pixels, rows top first, red, green, blue and alpha where it has one, eight bits a channel, or as its stored indexes, a byte each, with the palette after them where it has one to eight bits a pixel, the layout carried as fields",
        op: Op::Unwrap(bmp),
        binary: false,
    },
    Lens {
        name: "png",
        what: "a PNG image, read as its stored samples, rows top first, the filters undone and the passes woven, a sample at the file's own depth, sixteen bits big-endian, a palette image's indexes with the palette after them, a gray or color image a tRNS chunk makes transparent as its colors, the layout carried as fields",
        op: Op::Unwrap(png),
        binary: false,
    },
    Lens {
        name: "gif",
        what: "a GIF image, read as the stored indexes of its first frame, rows top first, the LZW codes decoded and the passes woven, a byte an index, with the color table after them, alpha zero for a transparent index, the layout carried as fields",
        op: Op::Unwrap(gif),
        binary: false,
    },
    Lens {
        name: "jpeg",
        what: "a JPEG image, read as its pixels, rows top first, every coding process decoded and the colors converted as the markers say, eight bits a channel or sixteen big-endian for wider samples, the layout carried as fields",
        op: Op::Unwrap(jpeg),
        binary: false,
    },
    Lens {
        name: "tiff",
        what: "a TIFF image, read as the stored samples of its first directory, rows top first, every strip or tile decompressed and the tiles put together, a sample at the file's own depth and byte order, the planes one after another, a palette image's indexes with the colormap after them, YCbCr and JPEG as their colors, the layout carried as fields",
        op: Op::Unwrap(tiff),
        binary: false,
    },
    Lens {
        name: "midi",
        what: "a MIDI file, read as its event stream, the tracks merged by tick with each event's track, tick, delta and time under the tempo map, the header's format, division, events, notes and duration carried as fields",
        op: Op::Unwrap(midi),
        binary: false,
    },
    Lens { name: "rmi", what: "a RIFF file of form RMID, read as the MIDI file in its data chunk", op: Op::Unwrap(rmi), binary: false },
    Lens {
        name: "candump",
        what: "a CAN bus trace as candump -l writes it, read with {id=N} as that ID's payloads, each in a slot as wide as the longest, or with no id as every data frame's struct can_frame record, the layout carried as fields",
        op: Op::UnwrapWith(candump),
        binary: false,
    },
    Lens {
        name: "stl",
        what: "an STL file, binary or ASCII, read as it is, its encoding and its counts of facets and solids carried as fields",
        op: Op::Unwrap(stl),
        binary: false,
    },
    Lens {
        name: "ply",
        what: "a PLY file, read as it is, its encoding, its counts of vertices and faces and how many elements its header declares carried as fields",
        op: Op::Unwrap(ply),
        binary: false,
    },
    Lens {
        name: "gltf",
        what: "a GLB file or a glTF 2.0 document's JSON, read as it is, its counts of meshes, primitives, accessors, nodes and images and its asset's version and generator carried as fields",
        op: Op::Unwrap(gltf),
        binary: false,
    },
    Lens {
        name: "samples",
        what: "PCM bytes cut as one token a sample, under the layout the reading's fields give, the measured detector names or a {bits=16,channels=2,little,signed,rate=44100} body sets, with the runs of silence, clip, steady and moving as supertokens and the waves as a layer",
        op: Op::CutWith(crate::samples::cut),
        binary: true,
    },
    Lens {
        name: "pixels",
        what: "pixel rows read as the stored values of their channels, 1 to 32 bits each, under the layout the reading's fields give, the measured detector names or a {width=640,channels=3,bits=8} body sets, with no token kept for a pixel: a position counts pixels, and a scan's pixels, the runs of blank, flat and textured pixels as supertokens and the rows as a layer are made from the layout",
        op: Op::CutWith(crate::pixels::cut),
        binary: true,
    },
    Lens {
        name: "bits",
        what: "bit-packed bytes read as atoms of 1 to 64 bits on a grid a {width=12,high,first=0,stride=880,across=73,signed} body sets, low for low bit first, with no token kept for an atom: a scan's tokens are made from the layout, a position counts atoms, and the readings of each chunk are kept on first need",
        op: Op::CutWith(crate::bits::cut),
        binary: true,
    },
    Lens {
        name: "mesh",
        what: "an STL, a PLY or a GLB file, or a mesh member its vertices and faces fields lay out, cut in place as one token a value it writes as a binary number, of kind value with its form, its text by the standard cut, with each face record and each vertex record a unit of role face or vertex, a PLY element's record that is neither of role element, an STL's facets as supertokens with their corners as a layer, a PLY's records and a mesh member's vertices and triangles as supertokens, and a GLB's vertices and triangles as layers",
        op: Op::CutWith(crate::mesh::cut),
        binary: true,
    },
    Lens {
        name: "rows",
        what: "a database member's record stream cut as one token a cell, a text cell's words after its head and a rowid before a row, with the rows as supertokens and the cells, the text's own groupings, the pages, the subtrees and an index's keys as layers",
        op: Op::CutWith(crate::rows::cut),
        binary: true,
    },
    Lens {
        name: "instructions",
        what: "machine code cut as one token an instruction, under the architecture the reading's fields give, the measured detector names or an {arch=x86-64} body sets, with the basic blocks of entry, body, exit, pad and data as supertokens and the functions and prologues as layers",
        op: Op::CutWith(crate::instructions::cut),
        binary: true,
    },
    Lens {
        name: "events",
        what: "a MIDI event stream cut as one token an event, a text event's words after its head, with the measures as supertokens and the beats, the chords, the notes and the text's own groupings as layers",
        op: Op::CutWith(crate::events::cut),
        binary: true,
    },
    Lens {
        name: "json",
        what: "a JSON text cut as one token a value or a member's name, a string's words after its head, with the root container as the supertoken and the objects, the arrays, the members and the text's own groupings as layers, every token at its JSON Pointer path",
        op: Op::CutWith(crate::json::cut),
        binary: false,
    },
    Lens {
        name: "jsonl",
        what: "a JSON Lines file cut as the json cut cuts each line, a line that is not a JSON text a record of type text, with the records as supertokens and each path led by its line",
        op: Op::CutWith(crate::json::cut_lines),
        binary: false,
    },
    Lens {
        name: "csv",
        what: "a table of comma-, semicolon- or bar-separated values cut as one token a field, its words after its head, the header told from the data by each column's signals, with the rows below the header as records of members and every token at its /row/column path",
        op: Op::CutWith(crate::csv::cut),
        binary: false,
    },
    Lens {
        name: "tsv",
        what: "a table of tab-separated values cut as the csv cut cuts one",
        op: Op::CutWith(crate::csv::cut_tsv),
        binary: false,
    },
    Lens {
        name: "xml",
        what: "an XML document cut as one token a name or a value, an end tag's name paired with its start tag's, a string's and a comment's words after its head, the declarations by the standard cut, with the root element as the supertoken and the other elements as records, the attributes as members and the text's own groupings as layers, every token at its XPath",
        op: Op::CutWith(crate::xml::cut),
        binary: false,
    },
    Lens {
        name: "yaml",
        what: "a YAML stream cut as one token a key, a value, an anchor, an alias, a tag or a comment, a key a name, a string's and a comment's words after its head, the directives and markers by the standard cut, with each document a record, the mappings as objects, the sequences as arrays, the entries as members and the text's own groupings as layers, every token at its JSON Pointer led by its document's number",
        op: Op::CutWith(crate::yaml::cut),
        binary: false,
    },
    Lens {
        name: "dicom",
        what: "a DICOM file's data set cut in place as each element's header one token, a text value by the standard cut, each value of a binary VR one token of kind value with its form, every other value one token, with the data set as the record, each element a member, each sequence an array and each item an object, every token at its path of PS3.6 keywords and item numbers, a tag the registry lacks written as its eight hex digits",
        op: Op::CutWith(crate::dicom::cut),
        binary: true,
    },
    Lens {
        name: "detect",
        what: "the unwrap lenses detection names for the bytes, in turn; none where it names none; the samples cut where the bytes are PCM, the pixels cut where they are pixel rows, the instructions cut where they are code, the rows cut where they are a database member, the events cut where they are a MIDI event stream, the json or jsonl cut where they are a JSON text or JSON Lines, the xml cut where they are an XML document, the yaml cut where they are a YAML stream, the csv or tsv cut where they are a table, the mesh cut where they are an STL, a PLY or a GLB file or a mesh member, the dicom cut where they are a DICOM file",
        op: Op::Detect,
        binary: false,
    },
];

/// The cut of `bytes` under profile `P` and the declared `shapes`: its tokens
/// and the supertokens over them, each counted first and made at that count
/// where `place` says.
fn cut<P: Profile>(bytes: &[u8], shapes: &ShapeSet, place: &Placement) -> Result<Cutting, ReadError> {
    let tokens = crate::lexer::lex_stored_as::<P>(bytes, shapes, place)?;
    let supertokens = crate::supertoken::units_stored_as::<P>(&tokens, bytes, place)?;
    Ok(Cutting { tokens: Grammar::flat(tokens), supertokens, folds: Folds::None, layers: Vec::new(), layout: None, axes: None, notes: Vec::new() })
}

/// The text of `bytes` in another encoding, read as [`encoding::decode`] reads
/// it, with where each of its bytes came from. UTF-16 is decoded as a lattice
/// reading, its chunks across the cores, and mapped back a chunk at a time;
/// UTF-8 behind its mark and UTF-32 are mapped by their stretches of equal
/// units.
fn text(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    // An XML declaration naming its encoding is weighed before any guess at
    // UTF-16 without a mark, which a page of single bytes can pass.
    if Encoding::declared(bytes).1 == 0 {
        match encoding::declared::read(bytes) {
            Some(Ok((_, reading))) => return Ok(declared_text(bytes, reading)),
            Some(Err(why)) => return Err(why.into()),
            None => {}
        }
    }
    let (encoding, mark, made) = match encoding::recognized(bytes) {
        encoding::Recognized::Utf16(_, _, decoded) => {
            let encoding::utf16::Decoded { text, map, .. } = *decoded;
            let map = StepMap { steps: Steps::Utf16(map), made: text.len(), read: bytes.len() };
            return Ok(Unwrapped { bytes: text.into(), map, fields: Vec::new() });
        }
        encoding::Recognized::Marked(encoding, mark) => (encoding, mark, encoding::decode_units(&bytes[mark..], encoding)),
        encoding::Recognized::Bytes => {
            return Err("no byte order mark, not UTF-16 or UTF-32, and no XML declaration naming another encoding".into());
        }
    };
    let mut units: Vec<Units> = Vec::new();
    let (mut at_made, mut at_read) = (0, mark);
    for (read_len, made_len, same) in encoding::stretches(&bytes[mark..], encoding) {
        // A stretch that is its own text is that many one-byte units; a unit
        // that decodes to nothing makes no byte to map.
        let (count, made_unit, read_unit) = if same { (made_len, 1, 1) } else { (1, made_len, read_len) };
        if made_len > 0 {
            match units.last_mut() {
                Some(u)
                    if (u.made_len, u.read_len) == (made_unit, read_unit)
                        && u.made + u.count * u.made_len == at_made
                        && u.read + u.count * u.read_len == at_read =>
                {
                    u.count += count;
                }
                _ => units.push(Units { made: at_made, read: at_read, count, made_len: made_unit, read_len: read_unit }),
            }
        }
        at_made += made_len;
        at_read += read_len;
    }
    let map = StepMap { steps: Steps::Units(units), made: made.len(), read: bytes.len() };
    Ok(Unwrapped { bytes: made.into(), map, fields: Vec::new() })
}

/// The text the reading of a declared encoding made from `bytes`, with where
/// each of its bytes came from: each character's bytes the bytes it was
/// read from, an escape sequence, which makes none, mapping nothing.
fn declared_text(bytes: &[u8], reading: encoding::legacy::Reading) -> Unwrapped {
    let mut units: Vec<Units> = Vec::new();
    let (mut at_made, mut at_read) = (0, 0);
    for &(read, made) in &reading.decoded.units {
        let (read_len, made_len) = (usize::from(read), usize::from(made));
        if made_len > 0 {
            match units.last_mut() {
                Some(u)
                    if (u.made_len, u.read_len) == (made_len, read_len)
                        && u.made + u.count * u.made_len == at_made
                        && u.read + u.count * u.read_len == at_read =>
                {
                    u.count += 1;
                }
                _ => units.push(Units { made: at_made, read: at_read, count: 1, made_len, read_len }),
            }
        }
        at_made += made_len;
        at_read += read_len;
    }
    let made = reading.decoded.text.into_bytes();
    let map = StepMap { steps: Steps::Units(units), made: made.len(), read: bytes.len() };
    Unwrapped { bytes: made.into(), map, fields: Vec::new() }
}

fn base64(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let lead = bytes.len() - bytes.trim_ascii_start().len();
    let trimmed = bytes.trim_ascii();
    let mut payload = Vec::with_capacity(bytes.len());
    let mut kept: Vec<(usize, usize)> = Vec::new();
    // Each run between line breaks follows on in the payload and in the input,
    // so it is one entry of the map.
    for (start, end) in crate::base64_simd::unbroken_runs(trimmed) {
        kept.push((payload.len(), lead + start));
        payload.extend_from_slice(&trimmed[start..end]);
    }
    if payload.is_empty() {
        return Err("no characters to decode".into());
    }
    let Some(made) = crate::decoded::base64(&payload) else {
        return Err("not a base64 payload: a character outside the alphabet, or a length no payload has".into());
    };
    let map = StepMap { steps: Steps::Base64(kept), made: made.len(), read: bytes.len() };
    Ok(Unwrapped { bytes: made.into(), map, fields: Vec::new() })
}

/// The map of a deflate stream's symbols, `symbols` as
/// [`crate::inflate::Inflated::symbols`] records them, making `made` bytes
/// from `read` bytes.
fn symbols_map(symbols: Vec<u32>, made: usize, read: usize) -> StepMap {
    let mut totals = Vec::with_capacity(symbols.len() / SYMBOLS_A_TOTAL + 1);
    let (mut made_so_far, mut bits_so_far) = (0usize, 0usize);
    for (i, &s) in symbols.iter().enumerate() {
        if i % SYMBOLS_A_TOTAL == 0 {
            totals.push((made_so_far, bits_so_far));
        }
        made_so_far += (s & 0xFFFF) as usize;
        bits_so_far += (s >> 16) as usize;
    }
    StepMap { steps: Steps::Symbols { deltas: symbols, totals }, made, read }
}

/// An inflate's error as a reading's: what the system refused, with the
/// error's words beside it, or the words alone.
fn inflate_error(error: crate::inflate::InflateError) -> ReadError {
    let words = error.to_string();
    match error.refused {
        Some(refused) => ReadError::Refused { refused, words },
        None => ReadError::Invalid(words),
    }
}

fn gzip(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let packed = crate::inflate::gunzip(bytes).map_err(inflate_error)?;
    let made = packed.bytes.len();
    Ok(Unwrapped { map: symbols_map(packed.symbols, made, packed.consumed), bytes: packed.bytes.into(), fields: Vec::new() })
}

fn zlib(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let packed = crate::inflate::zlib(bytes).map_err(inflate_error)?;
    let made = packed.bytes.len();
    Ok(Unwrapped { map: symbols_map(packed.symbols, made, packed.consumed), bytes: packed.bytes.into(), fields: Vec::new() })
}

/// A raw deflate stream, with no framing to check it against: the bytes it
/// decodes to, as far as the stream runs.
fn deflate(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let packed = crate::inflate::inflate(bytes).map_err(inflate_error)?;
    let made = packed.bytes.len();
    Ok(Unwrapped { map: symbols_map(packed.symbols, made, packed.consumed), bytes: packed.bytes.into(), fields: Vec::new() })
}

/// What a decoder made, mapped through its symbols, with the fields its
/// framing gives.
fn unwrapped(out: crate::inflate::Inflated, fields: Vec<crate::detect::Field>) -> Unwrapped {
    let made = out.bytes.len();
    Unwrapped { map: symbols_map(out.symbols, made, out.consumed), bytes: out.bytes.into(), fields }
}

/// An xz file: the bytes its streams decode to, every block checked, with
/// the streams, the blocks and the first block's filters as fields.
fn xz(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let decoded = crate::xz::decode(bytes)?;
    let fields = vec![
        crate::detect::Field::int("streams", decoded.streams as u64),
        crate::detect::Field::int("blocks", decoded.blocks.len() as u64),
        crate::detect::Field::text("filters", decoded.filter_names().join(",")),
    ];
    Ok(unwrapped(decoded.out, fields))
}

/// A lzip file: the bytes its members decode to, each checked, with the
/// members counted as a field.
fn lzip(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let decoded = crate::lzip::decode(bytes)?;
    let fields = vec![crate::detect::Field::int("members", decoded.members.len() as u64)];
    Ok(unwrapped(decoded.out, fields))
}

/// A bzip2 file: the bytes its streams decode to, every block checked, with
/// the streams and the blocks counted as fields.
fn bzip2(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let decoded = crate::bzip2::decode(bytes)?;
    let fields = vec![crate::detect::Field::int("streams", decoded.streams as u64), crate::detect::Field::int("blocks", decoded.blocks.len() as u64)];
    Ok(unwrapped(decoded.out, fields))
}

/// A Zstandard file: the bytes its frames decode to, every checksum
/// verified, with the frames and the blocks counted as fields.
fn zstd(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let decoded = crate::zstd::decode(bytes)?;
    let blocks: usize = decoded.frames.iter().map(|f| f.blocks).sum();
    let fields = vec![crate::detect::Field::int("frames", decoded.frames.len() as u64), crate::detect::Field::int("blocks", blocks as u64)];
    Ok(unwrapped(decoded.out, fields))
}

/// A compress file: the bytes its LZW codes make, with the header's width
/// and mode and the codes counted as fields.
fn lzw(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let decoded = crate::compress_z::decode(bytes)?;
    let fields = vec![
        crate::detect::Field::int("max_bits", u64::from(decoded.max_bits)),
        crate::detect::Field::flag("block_mode", decoded.block_mode),
        crate::detect::Field::int("codes", decoded.codes as u64),
    ];
    Ok(unwrapped(decoded.out, fields))
}

/// A brotli stream: the bytes its meta-blocks make, with the window size and
/// the meta-blocks counted as fields.
fn brotli(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let decoded = crate::brotli::decode(bytes)?;
    let fields = vec![
        crate::detect::Field::int("window_bits", u64::from(decoded.window_bits)),
        crate::detect::Field::int("meta_blocks", decoded.meta_blocks as u64),
    ];
    Ok(unwrapped(decoded.out, fields))
}

/// A WAV file's data chunk: its sample bytes as they are, each byte made
/// from its own byte of the input, as many as the input has of what the
/// chunk header says; the fmt chunk's fields ride with them.
fn wav(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let data = crate::detect::wav_data(bytes)?;
    let units = vec![Units { made: 0, read: data.start, count: data.len, made_len: 1, read_len: 1 }];
    let map = StepMap { steps: Steps::Units(units), made: data.len, read: data.read };
    Ok(Unwrapped { bytes: bytes[data.start..data.start + data.len].into(), map, fields: data.fields })
}

/// An AIFF or AIFF-C file's SSND chunk: its sample bytes as they are, each
/// byte made from its own byte of the input, as many as the input has of
/// what the chunk header says past its offset; the COMM chunk's layout rides
/// with them as fields.
fn aiff(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let data = crate::aiff::data(bytes)?;
    let units = vec![Units { made: 0, read: data.start, count: data.len, made_len: 1, read_len: 1 }];
    let map = StepMap { steps: Steps::Units(units), made: data.len, read: data.read };
    Ok(Unwrapped { bytes: bytes[data.start..data.start + data.len].into(), map, fields: data.fields })
}

/// A DSF file's DSD samples as its data chunk stores them: each channel's
/// samples a bit each, in blocks of `block_bytes`, a block of each channel
/// after another; each byte made from its own byte of the file.
/// `encoding=dsd`, `sample_rate`, `channels`, `bits_per_sample=1`,
/// `bit_order`, `low` where a byte's lowest bit is its first sample and
/// `high` where its highest is, `samples`, a channel's count, and
/// `block_bytes` ride as fields, which the bits cut reads a channel from:
/// `dsf bits{channel=1}`.
fn dsf(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let dsd = crate::bits::dsd(bytes)?;
    let units = vec![Units { made: 0, read: dsd.start, count: dsd.len, made_len: 1, read_len: 1 }];
    let order = match dsd.order {
        crate::bits::BitOrder::Low => "low",
        crate::bits::BitOrder::High => "high",
    };
    let fields = vec![
        crate::detect::Field::text("encoding", "dsd"),
        crate::detect::Field::int("sample_rate", u64::from(dsd.rate)),
        crate::detect::Field::int("channels", u64::from(dsd.channels)),
        crate::detect::Field::int("bits_per_sample", 1u64),
        crate::detect::Field::text("bit_order", order),
        crate::detect::Field::int("samples", dsd.samples),
        crate::detect::Field::int("block_bytes", u64::from(dsd.block)),
    ];
    let map = StepMap { steps: Steps::Units(units), made: dsd.len, read: dsd.start + dsd.len };
    Ok(Unwrapped { bytes: bytes[dsd.start..dsd.start + dsd.len].into(), map, fields })
}

/// A FLAC stream's samples, interleaved, little-endian and signed, each at
/// the stream's depth in the fewest whole bytes that hold it, as the stream
/// stores them; each frame's samples made from the frame's bytes; the layout
/// rides as fields, `bits_per_sample` the stored depth, with the frames
/// counted.
fn flac(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let decoded = crate::flac::decode(bytes)?;
    let mut units = Vec::with_capacity(decoded.frames.len());
    let mut offset = 0;
    for frame in decoded.frames.iter().filter(|f| f.made > 0) {
        units.push(Units { made: offset, read: frame.at, count: 1, made_len: frame.made, read_len: frame.len });
        offset += frame.made;
    }
    let mut fields = vec![
        crate::detect::Field::text("encoding", "pcm"),
        crate::detect::Field::int("sample_rate", u64::from(decoded.rate)),
        crate::detect::Field::int("channels", u64::from(decoded.channels)),
        crate::detect::Field::int("bits_per_sample", u64::from(decoded.depth)),
        crate::detect::Field::text("byte_order", "little"),
        crate::detect::Field::flag("signed", true),
        crate::detect::Field::int("samples", decoded.samples),
    ];
    if decoded.rate > 0 {
        fields.push(crate::detect::Field::num("duration", decoded.samples as f64 / f64::from(decoded.rate), 3));
    }
    fields.push(crate::detect::Field::int("frames", decoded.frames.len() as u64));
    let map = StepMap { steps: Steps::Units(units), made: decoded.out.len(), read: decoded.read };
    Ok(Unwrapped { bytes: decoded.out.into(), map, fields })
}

/// A BMP image's pixels, rows top first, each pixel red, green, blue and
/// alpha where the file has one, at eight bits a channel, each pixel made from
/// the bytes that stored it; the image's layout rides as fields. An image of
/// one to eight bits a pixel is its stored indexes instead, a byte each, with
/// the palette after them, each entry red, green, blue and an opaque alpha
/// made from its bytes in the file.
fn bmp(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    if let Some(image) = crate::bmp::indexed(bytes)? {
        let units = image
            .stretches
            .iter()
            .map(|s| Units { made: s.made, read: s.read, count: s.count, made_len: s.made_len, read_len: s.read_len })
            .collect();
        let mut made = image.indexes;
        let at = made.len();
        for &[r, g, b] in &image.palette {
            made.extend_from_slice(&[r, g, b, 255]);
        }
        let entries = image.palette.len();
        let palette = Steps::Units(vec![Units { made: 0, read: image.palette_at, count: entries, made_len: 4, read_len: image.entry }]);
        let steps = Steps::Split { at, before: Box::new(Steps::Units(units)), after: Box::new(palette) };
        let fields = vec![
            crate::detect::Field::int("width", u64::from(image.width)),
            crate::detect::Field::int("height", u64::from(image.height)),
            crate::detect::Field::int("channels", 1u64),
            crate::detect::Field::int("bits_per_channel", 8u64),
            crate::detect::Field::int("row_bytes", u64::from(image.width)),
            crate::detect::Field::text("color", "palette"),
            crate::detect::Field::int("palette_at", at as u64),
            crate::detect::Field::int("palette_entries", entries as u64),
        ];
        let map = StepMap { steps, made: made.len(), read: image.read };
        return Ok(Unwrapped { bytes: made.into(), map, fields });
    }
    let image = crate::bmp::decode(bytes)?;
    let units = image
        .stretches
        .iter()
        .map(|s| Units { made: s.made, read: s.read, count: s.count, made_len: s.made_len, read_len: s.read_len })
        .collect();
    let fields = vec![
        crate::detect::Field::int("width", u64::from(image.width)),
        crate::detect::Field::int("height", u64::from(image.height)),
        crate::detect::Field::int("channels", u64::from(image.channels)),
        crate::detect::Field::int("bits_per_channel", 8u64),
    ];
    let map = StepMap { steps: Steps::Units(units), made: image.pixels.len(), read: image.read };
    Ok(Unwrapped { bytes: image.pixels.into(), map, fields })
}

/// A PNG image's stored samples as the file packs them, rows top first: the
/// filters undone and the filter bytes dropped, an interlaced image's passes
/// woven into rows, each row the fewest bytes its samples fill, a sample at
/// the file's own depth, sixteen bits big-endian; each row made from its row
/// of the filtered stream through the inflate's own map, or, woven, each byte
/// from the bytes of its first pixel's pass row; the image's layout rides as
/// fields. A palette image, and one a tRNS chunk makes partly transparent,
/// read as their colors, as [`png_colors`] reads them.
fn png(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let Some(packed) = crate::png::stored_rows(bytes)? else {
        return png_colors(bytes);
    };
    let crate::png::PackedRows { header, passes, trace, read, palette, .. } = packed;
    let mut rows = crate::png::PackedRows::woven(&header, passes)?;
    let h = &header;
    let (width, height) = (h.width as usize, h.height as usize);
    let row_bytes = h.row_bytes(width);
    let inner = if h.interlaced {
        let passes = trace.passes.iter().map(|p| PngPass { x0: p.x0, y0: p.y0, dx: p.dx, dy: p.dy, start: p.start, row_bytes: h.row_bytes(p.width) }).collect();
        Steps::PngWoven { width, bits: h.bits_per_pixel(), passes }
    } else {
        let start = trace.passes.first().map_or(0, |p| p.start);
        Steps::Units((0..height).map(|r| Units { made: r * row_bytes, read: start + r * (1 + row_bytes) + 1, count: row_bytes, made_len: 1, read_len: 1 }).collect())
    };
    let mut chunks = Vec::with_capacity(trace.idat.len());
    let mut offset = 0;
    for &(at, len) in trace.idat.iter().filter(|&&(_, len)| len > 0) {
        chunks.push(Units { made: offset, read: at, count: len, made_len: 1, read_len: 1 });
        offset += len;
    }
    let stream = symbols_map(trace.symbols, 0, trace.consumed).steps;
    let steps = Steps::Through { inner: Box::new(Steps::Through { inner: Box::new(inner), outer: Box::new(stream) }), outer: Box::new(Steps::Units(chunks)) };
    let mut fields = vec![
        crate::detect::Field::int("width", u64::from(h.width)),
        crate::detect::Field::int("height", u64::from(h.height)),
        crate::detect::Field::int("channels", h.channels() as u64),
        crate::detect::Field::int("bits_per_channel", u64::from(h.depth)),
        crate::detect::Field::int("row_bytes", row_bytes as u64),
    ];
    if h.depth == 16 {
        fields.push(crate::detect::Field::text("byte_order", "big"));
    }
    // A palette image's indexes, with its palette after them, each entry
    // made from its three bytes of the PLTE chunk.
    let steps = match palette {
        Some((entries, plte)) => {
            let at = rows.len();
            fields.push(crate::detect::Field::text("color", "palette"));
            fields.push(crate::detect::Field::int("palette_at", at as u64));
            fields.push(crate::detect::Field::int("palette_entries", entries.len() as u64));
            for entry in &entries {
                rows.extend_from_slice(entry);
            }
            let after = Steps::Units(vec![Units { made: 0, read: plte, count: entries.len(), made_len: 4, read_len: 3 }]);
            Steps::Split { at, before: Box::new(steps), after: Box::new(after) }
        }
        None => steps,
    };
    let map = StepMap { steps, made: rows.len(), read };
    Ok(Unwrapped { bytes: rows.into(), map, fields })
}

/// A PNG image's pixels given their colors, rows top first, each pixel its
/// channels at eight bits, or sixteen big-endian where the file stores them, a
/// palette image as its colors; each pixel made from the bytes of the image
/// data that hold its row, through the inflate's own map of the stream; the
/// image's layout rides as fields.
fn png_colors(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let image = crate::png::decode(bytes)?;
    let trace = &image.trace;
    let h = &trace.header;
    let passes = trace.passes.iter().map(|p| PngPass { x0: p.x0, y0: p.y0, dx: p.dx, dy: p.dy, start: p.start, row_bytes: h.row_bytes(p.width) }).collect();
    let rows = Steps::PngRows { width: h.width as usize, bits: h.bits_per_pixel(), out_bpp: usize::from(image.channels) * usize::from(image.bits / 8), passes };
    let stream = symbols_map(trace.symbols.clone(), 0, trace.consumed).steps;
    let mut chunks = Vec::with_capacity(trace.idat.len());
    let mut offset = 0;
    for &(at, len) in trace.idat.iter().filter(|&&(_, len)| len > 0) {
        chunks.push(Units { made: offset, read: at, count: len, made_len: 1, read_len: 1 });
        offset += len;
    }
    let steps = Steps::Through { inner: Box::new(Steps::Through { inner: Box::new(rows), outer: Box::new(stream) }), outer: Box::new(Steps::Units(chunks)) };
    let mut fields = vec![
        crate::detect::Field::int("width", u64::from(image.width)),
        crate::detect::Field::int("height", u64::from(image.height)),
        crate::detect::Field::int("channels", u64::from(image.channels)),
        crate::detect::Field::int("bits_per_channel", u64::from(image.bits)),
    ];
    if image.bits == 16 {
        fields.push(crate::detect::Field::text("byte_order", "big"));
    }
    let map = StepMap { steps, made: image.pixels.len(), read: image.read };
    Ok(Unwrapped { bytes: image.pixels.into(), map, fields })
}

/// A GIF image's stored indexes, those of its first frame, rows top first, a
/// byte a pixel, with the color table after them, each entry red, green,
/// blue and an alpha of zero for the transparent index and 255 for the
/// rest; each index made from the bytes of the image data holding the LZW
/// code that made it, through the sub-blocks, and each entry from its three
/// bytes of the table; the frame's layout rides as fields.
fn gif(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let image = crate::gif::indexed(bytes)?;
    let trace = image.trace;
    let width = usize::from(image.width);
    let rows = Steps::GifRows { width, out_bpp: 1, stored: trace.order };
    let codes = symbols_map(trace.codes, 0, trace.consumed).steps;
    let mut blocks = Vec::with_capacity(trace.blocks.len());
    let mut offset = 0;
    for &(at, len) in &trace.blocks {
        blocks.push(Units { made: offset, read: at, count: len, made_len: 1, read_len: 1 });
        offset += len;
    }
    let indexes = Steps::Through { inner: Box::new(Steps::Through { inner: Box::new(rows), outer: Box::new(codes) }), outer: Box::new(Steps::Units(blocks)) };
    let mut made = image.indexes;
    let at = made.len();
    let entries = image.table.len();
    for entry in &image.table {
        made.extend_from_slice(entry);
    }
    let table = Steps::Units(vec![Units { made: 0, read: image.table_at, count: entries, made_len: 4, read_len: 3 }]);
    let steps = Steps::Split { at, before: Box::new(indexes), after: Box::new(table) };
    let fields = vec![
        crate::detect::Field::int("width", u64::from(image.width)),
        crate::detect::Field::int("height", u64::from(image.height)),
        crate::detect::Field::int("channels", 1u64),
        crate::detect::Field::int("bits_per_channel", 8u64),
        crate::detect::Field::int("row_bytes", width as u64),
        crate::detect::Field::text("color", "palette"),
        crate::detect::Field::int("palette_at", at as u64),
        crate::detect::Field::int("palette_entries", entries as u64),
    ];
    let map = StepMap { steps, made: made.len(), read: image.read };
    Ok(Unwrapped { bytes: made.into(), map, fields })
}

/// A TIFF image's stored samples as its first directory packs them, rows top
/// first: every strip or tile decompressed, its fill order and differencing
/// undone, a tiled image's tiles put together into rows, a sample at the
/// file's own depth, one of whole bytes in the file's byte order, a row the
/// fewest bytes its samples fill, and a planar image's planes one after
/// another; each byte made from the strip or tile holding it, and from its
/// own byte where the strip stores its samples as they are; the image's
/// layout rides as fields, with `white_is_zero` where the samples count up
/// toward black and `color=cmyk` where they are inks; a palette image's
/// indexes with its colormap after them, each entry its red, green, blue
/// and an opaque alpha at sixteen bits, little-endian, made from its red's
/// two bytes in the file. A YCbCr and a JPEG-coded image read as their
/// colors, as [`tiff_colors`] reads them.
fn tiff(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let (photometric, compression) = crate::tiff::stored_as(bytes)?;
    if photometric == 6 || matches!(compression, 6 | 7) {
        return tiff_colors(bytes);
    }
    let packed = crate::tiff::packed(bytes)?;
    let (row_bytes, plane_bytes) = (packed.row_bytes(), packed.plane_bytes());
    let bits = if packed.planar { packed.bps } else { packed.spp * packed.bps };
    let per_plane = packed.width.div_ceil(packed.tile_width) * packed.height.div_ceil(packed.tile_height);
    let mut fields = vec![
        crate::detect::Field::int("width", packed.width as u64),
        crate::detect::Field::int("height", packed.height as u64),
        crate::detect::Field::int("channels", packed.spp as u64),
        crate::detect::Field::int("bits_per_channel", packed.bps as u64),
        crate::detect::Field::text("color", crate::tiff::color_name(packed.photometric)),
        crate::detect::Field::text("compression", crate::tiff::compression_name(packed.compression)),
        crate::detect::Field::int("row_bytes", row_bytes as u64),
    ];
    if packed.bps > 8 && packed.bps.is_multiple_of(8) {
        fields.push(crate::detect::Field::text("byte_order", if packed.little { "little" } else { "big" }));
    }
    if packed.planar && packed.spp > 1 {
        fields.push(crate::detect::Field::int("plane_bytes", plane_bytes as u64));
    }
    if packed.photometric == 0 {
        fields.push(crate::detect::Field::flag("white_is_zero", true));
    }
    if packed.directories > 1 {
        fields.push(crate::detect::Field::int("directories", u64::from(packed.directories)));
    }
    let (trace, read, colormap) = (packed.trace(), packed.read, packed.colormap.clone());
    let mut rows = packed.rows()?;
    let mut steps = Steps::TiffPacked { row_bytes, plane_bytes, bits, per_plane, trace };
    if let Some((map, at)) = colormap {
        let entries = map.len() / 3;
        let start = rows.len();
        fields.push(crate::detect::Field::int("palette_at", start as u64));
        fields.push(crate::detect::Field::int("palette_entries", entries as u64));
        fields.push(crate::detect::Field::int("palette_bits", 16u64));
        rows.try_reserve_exact(entries * 8).map_err(|refused| ReadError::Refused { words: format!("a colormap of {entries} entries: {refused}"), refused })?;
        for k in 0..entries {
            for value in [map[k], map[entries + k], map[2 * entries + k], u16::MAX] {
                rows.extend_from_slice(&value.to_le_bytes());
            }
        }
        let after = Steps::Units(vec![Units { made: 0, read: at, count: entries, made_len: 8, read_len: 2 }]);
        steps = Steps::Split { at: start, before: Box::new(steps), after: Box::new(after) };
    }
    let map = StepMap { steps, made: rows.len(), read };
    Ok(Unwrapped { bytes: rows.into(), map, fields })
}

/// A TIFF image's pixels, those of its first directory, rows top first, the
/// samples brought to eight bits or to sixteen big-endian, a palette and
/// YCbCr as red, green and blue; each pixel made from the strip or tile that
/// holds it, and from its own bytes where the strip stores the samples as
/// they are; the image's layout rides as fields.
fn tiff_colors(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let image = crate::tiff::decode(bytes)?;
    let (channels, bytes_each) = (usize::from(image.channels), usize::from(image.bits / 8));
    let steps = Steps::TiffTiles { width: image.width as usize, out_bpp: channels * bytes_each, trace: image.trace };
    let mut fields = vec![
        crate::detect::Field::int("width", u64::from(image.width)),
        crate::detect::Field::int("height", u64::from(image.height)),
        crate::detect::Field::int("channels", u64::from(image.channels)),
        crate::detect::Field::int("bits_per_channel", u64::from(image.bits)),
        crate::detect::Field::text("color", image.color),
        crate::detect::Field::text("compression", crate::tiff::compression_name(image.compression)),
    ];
    if image.bits == 16 {
        fields.push(crate::detect::Field::text("byte_order", "big"));
    }
    if image.directories > 1 {
        fields.push(crate::detect::Field::int("directories", u64::from(image.directories)));
    }
    let map = StepMap { steps, made: image.pixels.len(), read: image.read };
    Ok(Unwrapped { bytes: image.pixels.into(), map, fields })
}

/// A JPEG image's pixels, rows top first, the colors converted as the markers
/// say, eight bits a channel or sixteen big-endian for wider samples, and of a
/// file whose scan data ends before its last row the rows the data reached; each
/// pixel of a DCT process made from the scan bytes holding the codes of its
/// block in the first component, and each sample of a lossless or JPEG-LS
/// process from the bytes holding its own code; the image's layout rides as
/// fields.
fn jpeg(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let mut image = crate::jpeg::decode(bytes)?;
    // A file whose scan data ends before its last row holds the rows the data
    // reached, and not the gray ones a decoder writes after them.
    if let Some(rows) = image.held_rows {
        let row = image.width as usize * usize::from(image.channels) * usize::from(image.bits / 8);
        image.pixels.truncate(rows as usize * row);
        image.height = rows;
    }
    let (width, height) = (image.width as usize, image.height as usize);
    let (channels, bytes_each) = (usize::from(image.channels), usize::from(image.bits / 8));
    let steps = match &image.trace {
        crate::jpeg::Trace::Blocks { cols, h_scale, v_scale, spans } => {
            Steps::JpegBlocks { width, out_bpp: channels * bytes_each, cols: *cols, h_scale: *h_scale, v_scale: *v_scale, spans: spans.clone() }
        }
        crate::jpeg::Trace::Codes { codes, segments, order } => {
            let lines = Steps::JpegLines { width, height, channels, bytes: bytes_each, order: *order };
            let code_map = symbols_map(codes.clone(), 0, 0).steps;
            let mut units = Vec::with_capacity(segments.len());
            let mut offset = 0;
            for &(start, end) in segments.iter().filter(|(s, e)| e > s) {
                units.push(Units { made: offset, read: start, count: end - start, made_len: 1, read_len: 1 });
                offset += end - start;
            }
            Steps::Through { inner: Box::new(Steps::Through { inner: Box::new(lines), outer: Box::new(code_map) }), outer: Box::new(Steps::Units(units)) }
        }
    };
    let mut fields = vec![
        crate::detect::Field::int("width", u64::from(image.width)),
        crate::detect::Field::int("height", u64::from(image.height)),
        crate::detect::Field::int("channels", u64::from(image.channels)),
        crate::detect::Field::int("bits_per_channel", u64::from(image.bits)),
    ];
    if image.bits == 16 {
        fields.push(crate::detect::Field::text("byte_order", "big"));
    }
    let map = StepMap { steps, made: image.pixels.len(), read: image.read };
    Ok(Unwrapped { bytes: image.pixels.into(), map, fields })
}

/// A MIDI file's event stream, the tracks merged by tick, each stretch of the
/// stream made from the bytes of the file it came from: the header from the
/// header chunk, each event's record from its delta time and its bytes in its
/// track; what the file says about itself rides as fields.
fn midi(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let streamed = crate::midi::streamed(bytes)?;
    let units = streamed
        .stretches
        .iter()
        .filter(|s| s.made_len > 0)
        .map(|s| Units { made: s.made, read: s.read, count: 1, made_len: s.made_len, read_len: s.read_len })
        .collect();
    let map = StepMap { steps: Steps::Units(units), made: streamed.bytes.len(), read: streamed.read };
    Ok(Unwrapped { bytes: streamed.bytes.into(), map, fields: streamed.fields })
}

/// The MIDI file in the data chunk of a RIFF file of form RMID, each byte
/// made from its own byte of the input.
fn rmi(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    let (start, len, read) = crate::midi::rmi_data(bytes)?;
    let units = vec![Units { made: 0, read: start, count: len, made_len: 1, read_len: 1 }];
    let map = StepMap { steps: Steps::Units(units), made: len, read };
    Ok(Unwrapped { bytes: bytes[start..start + len].into(), map, fields: Vec::new() })
}

/// A candump trace read under the lens body's keys: `id=N` for one ID's
/// payloads, none for every frame's record; each byte made from the hex
/// digits that write it, a slot's padding from the end of its frame's
/// digits, and a record from its frame's line.
fn candump(bytes: &[u8], params: &[(String, String)]) -> Result<Unwrapped, ReadError> {
    let mut id = None;
    for (key, value) in params {
        match key.as_str() {
            "id" => id = Some(crate::candump::parse_id(value)?),
            other => return Err(format!("{other} is not a key of the candump lens; its key is id").into()),
        }
    }
    let read = crate::candump::read(bytes, id)?;
    let units = read
        .units
        .iter()
        .map(|&[made, read, count, made_len, read_len]| Units { made, read, count, made_len, read_len })
        .collect();
    let map = StepMap { steps: Steps::Units(units), made: read.bytes.len(), read: bytes.len() };
    Ok(Unwrapped { bytes: read.bytes.into(), map, fields: read.fields })
}

/// An STL file as it is, each byte made from its own byte; its encoding and
/// its counts of facets and solids ride as fields.
fn stl(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    Ok(as_they_are(bytes, crate::stl::fields(bytes)?))
}

/// A PLY file as it is, each byte made from its own byte; its encoding, its
/// counts of vertices and faces and how many elements it declares ride as
/// fields.
fn ply(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    Ok(as_they_are(bytes, crate::ply::fields(bytes)?))
}

/// A GLB file or a glTF 2.0 document's JSON as it is, each byte made from its
/// own byte; its document's counts and its asset's version and generator ride
/// as fields.
fn gltf(bytes: &[u8]) -> Result<Unwrapped, ReadError> {
    Ok(as_they_are(bytes, crate::gltf::fields(bytes)?))
}

/// `bytes` as they are, each byte made from its own byte, with `fields`.
fn as_they_are(bytes: &[u8], fields: Vec<crate::detect::Field>) -> Unwrapped {
    let units = vec![Units { made: 0, read: 0, count: bytes.len(), made_len: 1, read_len: 1 }];
    let map = StepMap { steps: Steps::Units(units), made: bytes.len(), read: bytes.len() };
    Unwrapped { bytes: bytes.into(), map, fields }
}

/// How many symbols a running total of a symbol map covers.
const SYMBOLS_A_TOTAL: usize = 64;

/// Where each byte an unwrap lens made came from among the bytes it read.
#[derive(Clone, Debug)]
pub struct StepMap {
    steps: Steps,
    /// How many bytes the lens made, and how many it read.
    made: usize,
    read: usize,
}

/// How the bytes made map to the bytes read.
#[derive(Clone, Debug)]
enum Steps {
    /// Stretches of units, each unit of bytes made from its own unit of the
    /// bytes read.
    Units(Vec<Units>),
    /// UTF-16 code units decoded: each byte made comes from the unit, or the
    /// surrogate pair, that made it, placed as [`encoding::utf16::Map`]
    /// places it.
    Utf16(encoding::utf16::Map),
    /// A base64 payload: byte `k` comes from the characters holding its bits,
    /// `4 * (k / 3) + k % 3` and the one after it, each found among the bytes
    /// read by the runs of characters kept between line breaks, as where a
    /// run starts among the characters and where among the bytes read.
    Base64(Vec<(usize, usize)>),
    /// A deflate stream: byte `k` comes from the bytes holding the bits of
    /// the literal or the match that made it. `deltas` has an entry a symbol,
    /// the bytes it made in the low sixteen bits and the bits it took in the
    /// high; `totals` has, for every [`SYMBOLS_A_TOTAL`]th symbol, the bytes
    /// made and the bits taken before it.
    Symbols { deltas: Vec<u32>, totals: Vec<(usize, usize)> },
    /// One map through another: byte `k` comes from where `inner` says, and
    /// those bytes come from where `outer` says.
    Through { inner: Box<Steps>, outer: Box<Steps> },
    /// A PNG's pixels back to the rows of the filtered stream: pixel bytes
    /// of `out_bpp` a pixel over an image `width` wide, each pixel from the
    /// byte or bytes holding its `bits` in its pass's row, after that row's
    /// filter byte.
    PngRows { width: usize, bits: usize, out_bpp: usize, passes: Vec<PngPass> },
    /// An interlaced PNG's rows as the file packs them, its passes woven,
    /// back to the rows of the filtered stream: a byte of a row of an image
    /// `width` pixels of `bits` bits wide comes from the byte holding its
    /// first pixel's bits in that pixel's pass row, after its filter byte.
    PngWoven { width: usize, bits: usize, passes: Vec<PngPass> },
    /// A GIF's pixels back to the indexes the LZW codes made: pixel bytes of
    /// `out_bpp` a pixel over an image `width` wide, each pixel from the one
    /// index byte in its stored row, `stored` giving the stored row of each
    /// display row.
    GifRows { width: usize, out_bpp: usize, stored: Vec<usize> },
    /// A JPEG's pixels back to the scan bytes of their blocks: pixel bytes of
    /// `out_bpp` a pixel over an image `width` wide, each pixel in the block
    /// of the first component its coordinates scale to, `spans` holding each
    /// block's bytes over a grid `cols` blocks wide.
    JpegBlocks { width: usize, out_bpp: usize, cols: usize, h_scale: (usize, usize), v_scale: (usize, usize), spans: Vec<(usize, usize)> },
    /// A lossless JPEG's pixels back to the samples in coding order: pixel
    /// bytes of `channels` samples of `bytes` each over an image `width` by
    /// `height`, the samples coded in `order`.
    JpegLines { width: usize, height: usize, channels: usize, bytes: usize, order: crate::jpeg::Order },
    /// A TIFF's pixels back to the strip or tile holding them: pixel bytes of
    /// `out_bpp` a pixel over an image `width` wide, each pixel in the tile
    /// of `trace` that holds its coordinates, and in the bytes of its own
    /// samples where the tile stores them as they are.
    TiffTiles { width: usize, out_bpp: usize, trace: crate::tiff::Trace },
    /// A TIFF's samples as the file packs them back to the strip or tile
    /// holding them: rows of `row_bytes` bytes, a plane `plane_bytes` long,
    /// a pixel `bits` bits of a row, each byte from the tile of `trace` that
    /// holds its first pixel, the tiles of a plane `per_plane` after those
    /// of the plane before it, and from its own byte where the tile stores
    /// its samples as they are.
    TiffPacked { row_bytes: usize, plane_bytes: usize, bits: usize, per_plane: usize, trace: crate::tiff::Trace },
    /// Bytes made in two parts: a byte before `at` comes from where `before`
    /// says, and byte `k` from `at` on from where `after` says of `k - at`,
    /// as an image's palette follows its rows.
    Split { at: usize, before: Box<Steps>, after: Box<Steps> },
}

/// One pass of a PNG's rows, for [`Steps::PngRows`]: where it starts and how
/// far it steps across and down, where its rows start in the filtered
/// stream, and the bytes a row takes after its filter byte.
#[derive(Clone, Copy, Debug)]
struct PngPass {
    x0: usize,
    y0: usize,
    dx: usize,
    dy: usize,
    start: usize,
    row_bytes: usize,
}

/// A stretch of equal units.
#[derive(Clone, Copy, Debug)]
struct Units {
    /// Where the stretch starts among the bytes made, and among the bytes
    /// read.
    made: usize,
    read: usize,
    /// How many units it has, and each one's length made and read.
    count: usize,
    made_len: usize,
    read_len: usize,
}

impl Steps {
    /// The bytes read that the bytes made at `start..end` come from.
    fn span(&self, start: usize, end: usize) -> (usize, usize) {
        if end > start { (self.span_of(start).0, self.span_of(end - 1).1) } else { self.span_of(start) }
    }

    /// The bytes read that the byte made at `k` comes from.
    fn span_of(&self, k: usize) -> (usize, usize) {
        match self {
            Steps::Through { inner, outer } => {
                let (start, end) = inner.span_of(k);
                outer.span(start, end)
            }
            Steps::PngRows { width, bits, out_bpp, passes } => {
                let pixel = k / out_bpp;
                let (x, y) = (pixel % width, pixel / width);
                let pass = passes
                    .iter()
                    .find(|p| x >= p.x0 && (x - p.x0).is_multiple_of(p.dx) && y >= p.y0 && (y - p.y0).is_multiple_of(p.dy))
                    .expect("the passes cover every pixel of the image");
                let (xi, r) = ((x - pass.x0) / pass.dx, (y - pass.y0) / pass.dy);
                let at = pass.start + r * (1 + pass.row_bytes) + 1 + (xi * bits) / 8;
                (at, at + (bits / 8).max(1))
            }
            Steps::PngWoven { width, bits, passes } => {
                let row_bytes = (width * bits).div_ceil(8);
                let (y, x) = (k / row_bytes, ((k % row_bytes) * 8 / bits).min(width - 1));
                let pass = passes
                    .iter()
                    .find(|p| x >= p.x0 && (x - p.x0).is_multiple_of(p.dx) && y >= p.y0 && (y - p.y0).is_multiple_of(p.dy))
                    .expect("the passes cover every pixel of the image");
                let (xi, r) = ((x - pass.x0) / pass.dx, (y - pass.y0) / pass.dy);
                let at = pass.start + r * (1 + pass.row_bytes) + 1 + (xi * bits) / 8;
                (at, at + 1)
            }
            Steps::GifRows { width, out_bpp, stored } => {
                let pixel = k / out_bpp;
                let at = stored[pixel / width] * width + pixel % width;
                (at, at + 1)
            }
            Steps::JpegBlocks { width, out_bpp, cols, h_scale, v_scale, spans } => {
                let pixel = k / out_bpp;
                let (x, y) = (pixel % width, pixel / width);
                let (bx, by) = (x * h_scale.0 / h_scale.1 / 8, y * v_scale.0 / v_scale.1 / 8);
                match spans.get(by * cols + bx) {
                    Some(&(start, end)) => (start, end),
                    None => (0, 0),
                }
            }
            Steps::JpegLines { width, height, channels, bytes, order } => {
                let each = channels * bytes;
                let (pixel, c, b) = (k / each, (k % each) / bytes, k % bytes);
                let (x, y) = (pixel % width, pixel / width);
                let at = match order {
                    crate::jpeg::Order::Pixel => k,
                    crate::jpeg::Order::Line => ((y * channels + c) * width + x) * bytes + b,
                    crate::jpeg::Order::Plane => ((c * height + y) * width + x) * bytes + b,
                };
                (at, at + 1)
            }
            Steps::TiffTiles { width, out_bpp, trace } => {
                let pixel = k / out_bpp;
                let (x, y) = (pixel % width, pixel / width);
                let index = (y / trace.tile_height) * trace.across + x / trace.tile_width;
                match trace.tiles.get(index) {
                    Some(tile) => match tile.exact {
                        Some((row_bytes, bits)) => {
                            let (dx, dy) = (x - tile.x, y - tile.y);
                            let row = tile.start + dy * row_bytes;
                            let end = (row + ((dx + 1) * bits).div_ceil(8)).min(tile.end);
                            ((row + dx * bits / 8).min(end), end)
                        }
                        None => (tile.start, tile.end),
                    },
                    None => (0, 0),
                }
            }
            Steps::Split { at, before, after } => {
                if k < *at {
                    before.span_of(k)
                } else {
                    after.span_of(k - at)
                }
            }
            Steps::TiffPacked { row_bytes, plane_bytes, bits, per_plane, trace } => {
                let (plane, at) = (k / plane_bytes, k % plane_bytes);
                let (y, first) = (at / row_bytes, (at % row_bytes) * 8);
                let x = first / bits;
                let index = plane * per_plane + (y / trace.tile_height) * trace.across + x / trace.tile_width;
                match trace.tiles.get(index) {
                    Some(tile) => match tile.exact {
                        Some((tile_row, _)) => {
                            let at = tile.start + (y - tile.y) * tile_row + (first - tile.x * bits) / 8;
                            (at.min(tile.end), (at + 1).min(tile.end))
                        }
                        None => (tile.start, tile.end),
                    },
                    None => (0, 0),
                }
            }
            Steps::Units(units) => {
                let u = units[units.partition_point(|u| u.made <= k) - 1];
                let start = u.read + (k - u.made) / u.made_len * u.read_len;
                (start, start + u.read_len)
            }
            Steps::Utf16(map) => map.span_of(k),
            Steps::Base64(kept) => {
                let at = |c: usize| {
                    let (joined, read) = kept[kept.partition_point(|&(joined, _)| joined <= c) - 1];
                    read + (c - joined)
                };
                let first = 4 * (k / 3) + k % 3;
                (at(first), at(first + 1) + 1)
            }
            Steps::Symbols { deltas, totals } => {
                let block = totals.partition_point(|&(made, _)| made <= k) - 1;
                let (mut made, mut bits) = totals[block];
                for &s in &deltas[block * SYMBOLS_A_TOTAL..] {
                    let (m, b) = ((s & 0xFFFF) as usize, (s >> 16) as usize);
                    if made + m > k {
                        return (bits / 8, (bits + b).div_ceil(8));
                    }
                    made += m;
                    bits += b;
                }
                (bits / 8, bits.div_ceil(8))
            }
        }
    }

    /// How many bytes the steps take in memory.
    fn size(&self) -> usize {
        match self {
            Steps::Units(units) => std::mem::size_of_val(units.as_slice()),
            Steps::Utf16(map) => map.size(),
            Steps::Base64(kept) => std::mem::size_of_val(kept.as_slice()),
            Steps::Symbols { deltas, totals } => std::mem::size_of_val(deltas.as_slice()) + std::mem::size_of_val(totals.as_slice()),
            Steps::Through { inner, outer } => inner.size() + outer.size(),
            Steps::Split { before, after, .. } => before.size() + after.size(),
            Steps::PngRows { passes, .. } | Steps::PngWoven { passes, .. } => std::mem::size_of_val(passes.as_slice()),
            Steps::GifRows { stored, .. } => std::mem::size_of_val(stored.as_slice()),
            Steps::JpegBlocks { spans, .. } => std::mem::size_of_val(spans.as_slice()),
            Steps::JpegLines { .. } => 0,
            Steps::TiffTiles { trace, .. } | Steps::TiffPacked { trace, .. } => std::mem::size_of_val(trace.tiles.as_slice()),
        }
    }
}

impl StepMap {
    /// How many bytes the lens read.
    #[must_use]
    pub fn bytes_read(&self) -> usize {
        self.read
    }

    /// How many bytes the map takes in memory.
    #[must_use]
    pub fn size(&self) -> usize {
        self.steps.size()
    }

    /// Whether the lens handed on the bytes it read as they are: as many
    /// made as read, each byte made from its own.
    #[must_use]
    pub fn is_identity(&self) -> bool {
        self.made == self.read && matches!(&self.steps, Steps::Units(units) if units.iter().all(|u| u.made == u.read && u.made_len == 1 && u.read_len == 1))
    }

    /// The bytes read that the bytes made at `start..end` come from; for an
    /// empty span, where byte `start` comes from.
    fn span(&self, start: usize, end: usize) -> (usize, usize) {
        if end > start {
            self.steps.span(start, end)
        } else if start < self.made {
            let at = self.steps.span_of(start).0;
            (at, at)
        } else {
            (self.read, self.read)
        }
    }
}

/// The lens named `name`.
#[must_use]
pub fn lens(name: &str) -> Option<&'static Lens> {
    LENSES.iter().find(|l| l.name == name)
}

/// The kind of `expr`, read from the expression alone: whether its ways
/// through end in a cut; none where no way through reads any input, as
/// where every way puts a lens after a cut.
#[must_use]
pub fn kind(expr: &Expr) -> Option<Kind> {
    match ends(expr, Ends { bytes: true, cut: false }) {
        Ends { bytes: false, cut: true } => Some(Kind::Cut),
        Ends { bytes: true, cut: false } => Some(Kind::Unwrap),
        Ends { bytes: true, cut: true } => Some(Kind::Mixed),
        Ends { bytes: false, cut: false } => None,
    }
}

/// The states a reading can be in: holding bytes, or cut.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Ends {
    bytes: bool,
    cut: bool,
}

impl Ends {
    const NONE: Ends = Ends { bytes: false, cut: false };

    fn or(self, other: Ends) -> Ends {
        Ends { bytes: self.bytes || other.bytes, cut: self.cut || other.cut }
    }
}

/// The states in which the ways through `expr` can end, begun in the states
/// `from`.
fn ends(expr: &Expr, from: Ends) -> Ends {
    match expr {
        // Every lens reads bytes, so none reads what a cut left.
        Expr::Lens(l, _) if from.bytes => match l.op {
            Op::Cut(_) | Op::CutWith(_) => Ends { bytes: false, cut: true },
            Op::Unwrap(_) | Op::UnwrapWith(_) | Op::Detect => Ends { bytes: true, cut: false },
        },
        Expr::Lens(..) => Ends::NONE,
        Expr::Chain(items) => items.iter().fold(from, |at, item| ends(item, at)),
        Expr::First(alts) | Expr::Longest(alts) | Expr::Committed(alts) => {
            alts.iter().fold(Ends::NONE, |all, alt| all.or(ends(alt, from)))
        }
        Expr::Repeat(inner, min, max) => {
            // The states after any number of applications are one of four
            // sets, so those after `min` through `min + 4` are all there are.
            let last = max.map_or(min + 4, |max| max.min(min + 4));
            let mut at = from;
            let mut all = if *min == 0 { from } else { Ends::NONE };
            for applied in 1..=last {
                at = ends(inner, at);
                if applied >= *min {
                    all = all.or(at);
                }
            }
            all
        }
    }
}

/// Where a listed lens comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin<'a> {
    /// TREX ships it.
    Shipped,
    /// A `lens` line declares it, in the pattern file named, or on its own
    /// where none is.
    Declared(Option<&'a std::path::Path>),
}

/// A lens as a listing gives it.
#[derive(Clone, Copy, Debug)]
pub struct Listed<'a> {
    /// The name an expression uses for it.
    pub name: &'a str,
    /// Whether its ways through end in a cut.
    pub kind: Kind,
    /// Where it comes from.
    pub origin: Origin<'a>,
    /// What it reads: a shipped lens's description, or a declared lens's
    /// expression as its line writes it.
    pub what: &'a str,
}

/// Every lens an expression read under `shapes` can name: the ones TREX
/// ships, in [`LENSES`] order, then the ones `shapes` declares, in
/// declaration order.
#[must_use]
pub fn listing(shapes: &ShapeSet) -> Vec<Listed<'_>> {
    let shipped = LENSES.iter().map(|l| Listed { name: l.name, kind: l.kind(), origin: Origin::Shipped, what: l.what });
    let declared = shapes.lenses().iter().map(|l| Listed {
        name: &l.name,
        kind: l.kind,
        origin: Origin::Declared(l.file.as_deref()),
        what: &l.source,
    });
    shipped.chain(declared).collect()
}

/// A lens expression: lens names combined with TREX's pattern algebra.
#[derive(Clone, Debug)]
pub enum Expr {
    /// One lens, with the keys of the body written on it, none where none
    /// was.
    Lens(&'static Lens, Params),
    /// A chain: each reads what the one before it produced.
    Chain(Vec<Expr>),
    /// `|`: the first that reads, tried again when a later step cannot read.
    First(Vec<Expr>),
    /// `||`: the reading that covers the most input, the leftmost on a tie.
    Longest(Vec<Expr>),
    /// `|>`: the first whose own reading succeeds, never tried again.
    Committed(Vec<Expr>),
    /// `?`, `+` and `*`: at least `min` times, and at most `max` when it is
    /// given.
    Repeat(Box<Expr>, usize, Option<usize>),
}

/// Parse a lens expression.
///
/// # Errors
///
/// A message naming what is wrong: an unknown lens, an unclosed or
/// unopened group, a quantifier with nothing before it, two kinds of choice
/// at one level without a group between them, a body on a lens that takes
/// none or one left open, or nothing at all.
pub fn parse(src: &str) -> Result<Expr, String> {
    parse_in(src, &[])
}

/// Parse a lens expression whose names are the lenses TREX ships and the
/// ones `shapes` declares, each declared one read as its own expression.
///
/// # Errors
///
/// As [`parse`], a name being unknown where neither TREX ships it nor
/// `shapes` declares it.
pub fn parse_with(src: &str, shapes: &ShapeSet) -> Result<Expr, String> {
    parse_in(src, shapes.lenses())
}

fn parse_in(src: &str, declared: &[DeclaredLens]) -> Result<Expr, String> {
    let mut p = Parser { s: src.as_bytes(), i: 0, declared };
    let expr = p.choice()?;
    p.space();
    match p.s.get(p.i) {
        None => Ok(expr),
        Some(b')') => Err(format!("`)` at byte {} closes no group", p.i)),
        Some(&c) => Err(format!("`{}` at byte {} is not lens syntax", char::from(c), p.i)),
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    /// The lenses declared where the expression is read.
    declared: &'a [DeclaredLens],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    First,
    Longest,
    Committed,
}

impl Parser<'_> {
    fn space(&mut self) {
        while self.s.get(self.i).is_some_and(u8::is_ascii_whitespace) {
            self.i += 1;
        }
    }

    fn choice_op(&mut self) -> Option<Choice> {
        self.space();
        match (self.s.get(self.i), self.s.get(self.i + 1)) {
            (Some(b'|'), Some(b'|')) => {
                self.i += 2;
                Some(Choice::Longest)
            }
            (Some(b'|'), Some(b'>')) => {
                self.i += 2;
                Some(Choice::Committed)
            }
            (Some(b'|'), _) => {
                self.i += 1;
                Some(Choice::First)
            }
            _ => None,
        }
    }

    fn choice(&mut self) -> Result<Expr, String> {
        let mut alts = vec![self.chain()?];
        let mut kind = None;
        while let Some(op) = self.choice_op() {
            if kind.is_some_and(|k| k != op) {
                return Err(format!(
                    "two kinds of choice at byte {} with no group between them; write parentheses around one",
                    self.i
                ));
            }
            kind = Some(op);
            alts.push(self.chain()?);
        }
        Ok(match kind {
            None => alts.remove(0),
            Some(Choice::First) => Expr::First(alts),
            Some(Choice::Longest) => Expr::Longest(alts),
            Some(Choice::Committed) => Expr::Committed(alts),
        })
    }

    fn chain(&mut self) -> Result<Expr, String> {
        let mut items = Vec::new();
        loop {
            self.space();
            match self.s.get(self.i) {
                None | Some(b'|' | b')') => break,
                Some(_) => items.push(self.postfix()?),
            }
        }
        match items.len() {
            0 => Err(format!("a lens expression needs a lens at byte {}", self.i)),
            1 => Ok(items.remove(0)),
            _ => Ok(Expr::Chain(items)),
        }
    }

    fn postfix(&mut self) -> Result<Expr, String> {
        let mut expr = self.atom()?;
        loop {
            let (min, max) = match self.s.get(self.i) {
                Some(b'?') => (0, Some(1)),
                Some(b'+') => (1, None),
                Some(b'*') => (0, None),
                _ => return Ok(expr),
            };
            self.i += 1;
            expr = Expr::Repeat(Box::new(expr), min, max);
        }
    }

    fn atom(&mut self) -> Result<Expr, String> {
        match self.s.get(self.i) {
            Some(b'(') => {
                self.i += 1;
                let inner = self.choice()?;
                self.space();
                if self.s.get(self.i) != Some(&b')') {
                    return Err(format!("the group opened before byte {} is not closed", self.i));
                }
                self.i += 1;
                Ok(inner)
            }
            Some(c) if c.is_ascii_alphanumeric() => {
                let start = self.i;
                while self.s.get(self.i).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')) {
                    self.i += 1;
                }
                let name: String = self.s[start..self.i].iter().map(|&b| char::from(b)).collect();
                if let Some(l) = lens(&name) {
                    let params = if self.s.get(self.i) == Some(&b'{') { self.body(l)? } else { Vec::new() };
                    return Ok(Expr::Lens(l, params));
                }
                if self.s.get(self.i) == Some(&b'{') {
                    return Err(format!("{name} at byte {start} takes no {{...}} body; a declared lens is its own expression"));
                }
                match self.declared.iter().find(|declared| declared.name == name) {
                    Some(declared) => Ok(declared.expr.clone()),
                    None => {
                        let known: Vec<&str> =
                            LENSES.iter().map(|l| l.name).chain(self.declared.iter().map(|l| l.name.as_str())).collect();
                        Err(format!("there is no lens named {name}; the lenses are {}", known.join(", ")))
                    }
                }
            }
            Some(&c @ (b'?' | b'+' | b'*')) => Err(format!("`{}` at byte {} has nothing before it to repeat", char::from(c), self.i)),
            Some(&c) => Err(format!("`{}` at byte {} is not lens syntax", char::from(c), self.i)),
            None => Err("a lens expression needs a lens at its end".to_string()),
        }
    }

    /// The `{key=value,flag,...}` body at the cursor, written on `lens`:
    /// keys of alphanumerics and underscores, a value after `=` of
    /// alphanumerics, points, signs and underscores.
    fn body(&mut self, lens: &Lens) -> Result<Params, String> {
        let open = self.i;
        if !lens.takes_body() {
            let with_one: Vec<&str> = LENSES.iter().filter(|l| l.takes_body()).map(|l| l.name).collect();
            return Err(format!("the {} lens takes no {{...}} body; the lenses with one are {}", lens.name, with_one.join(", ")));
        }
        self.i += 1;
        let mut params = Vec::new();
        loop {
            self.space();
            let start = self.i;
            while self.s.get(self.i).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
                self.i += 1;
            }
            let key: String = self.s[start..self.i].iter().map(|&b| char::from(b)).collect();
            self.space();
            let value = match self.s.get(self.i) {
                Some(b'=') => {
                    self.i += 1;
                    self.space();
                    let from = self.i;
                    while self.s.get(self.i).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'+' | b'_')) {
                        self.i += 1;
                    }
                    self.s[from..self.i].iter().map(|&b| char::from(b)).collect()
                }
                _ => String::new(),
            };
            if key.is_empty() {
                return Err(format!("the body opened at byte {open} needs a key at byte {start}: {{bits=16,channels=2}}"));
            }
            params.push((key, value));
            self.space();
            match self.s.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    return Ok(params);
                }
                Some(&c) => return Err(format!("`{}` at byte {} is not a body's syntax; a comma or `}}` is expected", char::from(c), self.i)),
                None => return Err(format!("the body opened at byte {open} is not closed")),
            }
        }
    }
}

/// What a lens expression read: the bytes its cut read, the tokens and
/// supertokens over them, and the lenses applied, in order.
#[derive(Clone, Debug)]
pub struct Reading {
    /// The bytes the cut read: the input, or what the unwrap lenses made of
    /// it, in memory or spilled.
    pub bytes: Bytes,
    /// The tokens the cut made, whitespace included, as a grammar of what
    /// repeats; they cover `bytes` in order.
    pub tokens: Grammar<Token>,
    /// The supertokens over the tokens, in memory or spilled.
    pub supertokens: Store<SuperToken>,
    /// The names of the lenses applied, in order, the cut last.
    pub path: Vec<&'static str>,
    /// The lenses of `path` that `detect` applied, in order.
    pub detected: Vec<&'static str>,
    /// What the headers the unwrap lenses opened say about the bytes they made,
    /// in the order the lenses applied: a WAV's `encoding`, `sample_rate`,
    /// `channels` and `bits_per_sample`, for a cut that needs the layout of
    /// `bytes`.
    pub fields: Vec<crate::detect::Field>,
    /// One fold for each supertoken where the cut gave them, else none. A
    /// fold's texts are read from `bytes`.
    pub folds: Folds,
    /// The groupings the cut added over its supertokens: rows of an image,
    /// waves of a sample stream.
    pub layers: Vec<Layer>,
    /// The layout of the stream the cut read, where the cut was the samples
    /// or the pixels cut.
    pub layout: Option<Layout>,
    /// The axes over every pixel, where the cut was the pixels cut.
    pub axes: Option<PixelAxes>,
    /// Whether the cut read `bytes` as a binary layout, so a NUL byte among
    /// them is what the cut expects.
    pub binary: bool,
    /// What the cut read past without reading, one sentence each, which a
    /// token listing gives as a warning: an XML entity whose text is outside
    /// the file, its references kept as written.
    pub notes: Vec<String>,
    /// Where the bytes of each unwrap lens applied came from, in order.
    maps: Vec<StepMap>,
    /// What the reading keeps once a command first needs it: the way an atom
    /// grid's rows read fastest, its readings a chunk at a time, and its
    /// numbers.
    kept: crate::bits::Kept,
}

impl Reading {
    /// The numbers the reading keeps, at each whole chunk of its bytes and at
    /// each of its supertokens' tiles, each where a command has needed them.
    pub(crate) fn kept_numbers(&self) -> &[crate::set_once::SetOnce<crate::lattice::Pyramid<crate::numbers::NumberProfile>>; 2] {
        &self.kept.numbers
    }


    /// The atoms the reading's layout places, where its cut was the bits cut
    /// or the pixels cut. Such a reading keeps no token for an atom: its
    /// positions count atoms, or pixels, and the tokens a command reads are
    /// made from the layout. A view that a scan made of some atoms keeps their
    /// tokens, and gives `None`.
    #[must_use]
    pub fn atoms(&self) -> Option<crate::bits::Atoms<'_>> {
        if self.kept.is_view() {
            return None;
        }
        let of = match self.layout? {
            Layout::Bits(layout) => crate::bits::Of::Bits(layout),
            Layout::Pixels(layout) if layout.packed.is_some() => crate::bits::Of::Pixels(layout),
            Layout::Samples(layout) => crate::bits::Of::Samples(layout),
            _ => return None,
        };
        Some(crate::bits::Atoms::new(self, of, &self.kept))
    }

    /// A reading of `bytes` and what a cut made from them, that a scan over
    /// atoms reads: the values of some atoms of another reading, made for the
    /// scan, with no unwrap lens behind them.
    pub(crate) fn view(bytes: Bytes, cutting: Cutting, path: Vec<&'static str>) -> Reading {
        let Cutting { tokens, supertokens, folds, layers, layout, axes, notes } = cutting;
        Reading {
            bytes,
            tokens,
            supertokens,
            path,
            detected: Vec::new(),
            fields: Vec::new(),
            folds,
            layers,
            layout,
            axes,
            binary: true,
            notes,
            maps: Vec::new(),
            kept: crate::bits::Kept::view(),
        }
    }
    /// The tokens as one slice, for code that reads no grammar yet.
    ///
    /// # Panics
    ///
    /// Tokens that hold rules. No cut makes rules until every reader of a
    /// reading reads a grammar.
    #[must_use]
    pub fn flat_tokens(&self) -> &[Token] {
        self.tokens.as_flat().expect("no cut makes rules until every reader of a reading reads a grammar")
    }

    /// The sample stream's layout, where the cut was the samples cut.
    #[must_use]
    pub fn samples(&self) -> Option<SampleLayout> {
        self.layout.and_then(Layout::samples)
    }

    /// The image's layout, where the cut was the pixels cut.
    #[must_use]
    pub fn pixels(&self) -> Option<PixelLayout> {
        self.layout.and_then(Layout::pixels)
    }

    /// The code section's layout, where the cut was the instructions cut.
    #[must_use]
    pub fn instructions(&self) -> Option<CodeLayout> {
        self.layout.and_then(Layout::instructions)
    }

    /// The database member's layout, where the cut was the rows cut.
    #[must_use]
    pub fn rows(&self) -> Option<RowsLayout> {
        self.layout.and_then(Layout::rows)
    }

    /// The event stream's layout, where the cut was the events cut.
    #[must_use]
    pub fn events(&self) -> Option<EventsLayout> {
        self.layout.and_then(Layout::events)
    }

    /// The JSON text's layout, where the cut was the json or the jsonl cut.
    #[must_use]
    pub fn json(&self) -> Option<JsonLayout> {
        self.layout.and_then(Layout::json)
    }

    /// The table's layout, where the cut was the csv cut or the tsv cut.
    #[must_use]
    pub fn table(&self) -> Option<TableLayout> {
        self.layout.and_then(Layout::table)
    }

    /// The XML document's layout, where the cut was the xml cut.
    #[must_use]
    pub fn xml(&self) -> Option<XmlLayout> {
        self.layout.and_then(Layout::xml)
    }

    /// The YAML stream's layout, where the cut was the yaml cut.
    #[must_use]
    pub fn yaml(&self) -> Option<YamlLayout> {
        self.layout.and_then(Layout::yaml)
    }

    /// The mesh's layout, where the cut was the mesh cut.
    #[must_use]
    pub fn mesh(&self) -> Option<crate::mesh::MeshLayout> {
        self.layout.and_then(Layout::mesh)
    }

    /// The DICOM data set's layout, where the cut was the dicom cut.
    #[must_use]
    pub fn dicom(&self) -> Option<crate::dicom::DicomLayout> {
        self.layout.and_then(Layout::dicom)
    }

    /// How many bytes the maps back to the input, one for each unwrap lens
    /// applied, take in memory.
    #[must_use]
    pub fn maps_size(&self) -> usize {
        self.maps.iter().map(StepMap::size).sum()
    }

    /// Where `start..end`, a span of the reading's positions, comes from in
    /// the input the reading read: back through each unwrap lens it applied,
    /// the bytes of the input that hold it, and the span itself where none
    /// was applied. Over the bits cut a position counts atoms, so a span of
    /// atoms is first the bytes of [`Self::bytes`] their bits are in.
    #[must_use]
    pub fn source_span(&self, start: usize, end: usize) -> (usize, usize) {
        let bytes = match self.atoms() {
            Some(atoms) => atoms.byte_span(start as u64, end as u64),
            None => (start, end),
        };
        self.maps.iter().rev().fold(bytes, |(s, e), map| map.span(s, e))
    }
}

/// The state of a reading part way through an expression, its bytes shared
/// by every alternative that reads them.
#[derive(Clone)]
struct State {
    bytes: Bytes,
    path: Vec<&'static str>,
    detected: Vec<&'static str>,
    fields: Vec<crate::detect::Field>,
    maps: Vec<StepMap>,
    cut: Option<Cutting>,
    /// Whether the cut applied reads the bytes as a binary layout.
    binary: bool,
    /// The layout detection found for the bytes where `detect` was the last
    /// lens applied and the bytes read as PCM or as pixel rows, for the cut
    /// a reading ending at bytes takes.
    detected_layout: Option<Layout>,
    /// Bytes of the input the reading covers.
    covered: usize,
}

/// Read `input` through `expr`.
///
/// # Errors
///
/// As [`read_with`].
pub fn read(input: &[u8], expr: &Expr) -> Result<Reading, ReadError> {
    read_with(input, expr, &ShapeSet::new())
}

/// Read `input` through `expr`, its cut lexing under the declared `shapes`.
///
/// # Errors
///
/// No way through the expression reads the input. The words say so, with why
/// each lens that was asked could not read, where one was. Where the system
/// refused a way through, the error is [`ReadError::Refused`] with the first
/// such refusal in the expression's order; else [`ReadError::Invalid`].
pub fn read_with(input: &[u8], expr: &Expr, shapes: &ShapeSet) -> Result<Reading, ReadError> {
    first_reading(input, expr, shapes)
}

/// Read `input`, a member of a container, through `expr`, with `fields`, what
/// the container's header says about the member, carried as the fields an
/// unwrap lens before the cut would carry: a code section's architecture
/// reaches the instructions cut through them.
///
/// # Errors
///
/// As [`read_with`].
pub fn read_member(input: &[u8], expr: &Expr, shapes: &ShapeSet, fields: &[crate::detect::Field]) -> Result<Reading, ReadError> {
    first_reading_with(input.into(), expr, shapes, fields.to_vec())
}

/// Read `input`, bytes already held, through `expr`, its cut lexing under the
/// declared `shapes`, with `fields` carried as [`read_member`] carries them,
/// none for an input that is not a member: the reading shares the bytes rather
/// than copying them, and keeps them spilled where they are.
///
/// # Errors
///
/// As [`read_with`].
pub fn read_bytes(input: &Bytes, expr: &Expr, shapes: &ShapeSet, fields: &[crate::detect::Field]) -> Result<Reading, ReadError> {
    first_reading_with(input.clone(), expr, shapes, fields.to_vec())
}

/// [`read_member`] of `x`, which is bytes or a [`crate::lattice::Input`]. Through
/// an `Input` the reading is the one its lattice keeps for `expr`, `shapes` and
/// `fields`, made on the first ask and kept whole where it fits the memory
/// limit, so a later read through the same lens over the same input costs an
/// `Arc` clone; over bytes it is made for the call.
///
/// # Errors
///
/// What the lens expression could not read, as [`read_member`] says it.
pub fn read_in(x: &(impl crate::lattice::AsInput + ?Sized), expr: &Expr, shapes: &ShapeSet, fields: &[crate::detect::Field]) -> Result<std::sync::Arc<Reading>, ReadError> {
    use crate::lattice::input::sealed::{Given, Token};
    match crate::lattice::AsInput::given(x, Token(())) {
        Given::Bytes(bytes) => read_member(bytes, expr, shapes, fields).map(std::sync::Arc::new),
        Given::Input(input) => input.read().lens_reading(expr, shapes, fields),
    }
}

/// The first way through `expr` that reads `input`, its cut lexing under the
/// declared `shapes`.
///
/// # Errors
///
/// As [`read_with`].
pub(crate) fn first_reading(input: &[u8], expr: &Expr, shapes: &ShapeSet) -> Result<Reading, ReadError> {
    first_reading_with(input.into(), expr, shapes, Vec::new())
}

/// [`first_reading`] with `fields` carried from the start: what a container's
/// header says about the member that `input` is.
fn first_reading_with(input: Bytes, expr: &Expr, shapes: &ShapeSet, fields: Vec<crate::detect::Field>) -> Result<Reading, ReadError> {
    let covered = input.len();
    let start = State {
        bytes: input,
        path: Vec::new(),
        detected: Vec::new(),
        fields,
        maps: Vec::new(),
        cut: None,
        binary: false,
        detected_layout: None,
        covered,
    };
    let mut refusals = Refusals::default();
    let Some(State { bytes, mut path, detected, fields, maps, cut, mut binary, detected_layout, .. }) =
        outcomes(expr, start, shapes, &mut refusals).into_iter().next()
    else {
        return Err(refusals.failure());
    };
    // A reading `detect` ended at PCM bytes takes the samples cut, one it
    // ended at pixel rows the pixels cut; any other reading ending at bytes
    // takes the standard cut.
    let Cutting { tokens, supertokens, folds, layers, layout, axes, notes } = match (cut, detected_layout) {
        (Some(done), _) => done,
        (None, Some(Layout::Samples(layout))) => {
            path.push("samples");
            binary = true;
            crate::samples::cut_as(&bytes, layout).map_err(|e| named("samples", e))?
        }
        (None, Some(Layout::Pixels(layout))) => {
            path.push("pixels");
            binary = true;
            crate::pixels::cut_as(&bytes, layout).map_err(|e| named("pixels", e))?
        }
        (None, Some(Layout::Bits(layout))) => {
            path.push("bits");
            binary = true;
            crate::bits::cut_as(&bytes, layout).map_err(|e| named("bits", e))?
        }
        (None, Some(Layout::Instructions(layout))) => {
            path.push("instructions");
            binary = true;
            crate::instructions::cut_as(&bytes, layout).map_err(|e| named("instructions", e))?
        }
        (None, Some(Layout::Rows(_))) => {
            path.push("rows");
            binary = true;
            crate::rows::cut_as(&bytes, shapes).map_err(|e| named("rows", e))?
        }
        (None, Some(Layout::Events(_))) => {
            path.push("events");
            binary = true;
            crate::events::cut_as(&bytes, shapes).map_err(|e| named("events", e))?
        }
        (None, Some(Layout::Json(layout))) => {
            path.push(if layout.lines { "jsonl" } else { "json" });
            crate::json::cut_as(&bytes, shapes, layout.lines).map_err(|e| named("json", e))?
        }
        (None, Some(Layout::Table(layout))) => {
            let name = if layout.separator == b'\t' { "tsv" } else { "csv" };
            path.push(name);
            crate::csv::cut_as(&bytes, shapes, layout).map_err(|e| named(name, e))?
        }
        (None, Some(Layout::Xml(_))) => {
            path.push("xml");
            crate::xml::cut_as(&bytes, shapes).map_err(|e| named("xml", e))?
        }
        (None, Some(Layout::Yaml(_))) => {
            path.push("yaml");
            crate::yaml::cut_as(&bytes, shapes).map_err(|e| named("yaml", e))?
        }
        (None, Some(Layout::Mesh(_))) => {
            path.push("mesh");
            binary = true;
            crate::mesh::cut_as(&bytes, &fields, shapes).map_err(|e| named("mesh", e))?
        }
        (None, Some(Layout::Dicom(_))) => {
            path.push("dicom");
            binary = true;
            crate::dicom::cut_as(&bytes, shapes).map_err(|e| named("dicom", e))?
        }
        (None, None) => {
            path.push("standard");
            self::cut::<Standard>(&bytes, shapes, &Placement::Measured).map_err(|e| named("standard", e))?
        }
    };
    Ok(Reading { bytes, tokens, supertokens, path, detected, fields, folds, layers, layout, axes, binary, notes, maps, kept: crate::bits::Kept::default() })
}

/// `error`, from the lens or the cut `name`, its words led by the name.
fn named(name: &str, error: ReadError) -> ReadError {
    match error {
        ReadError::Invalid(why) => ReadError::Invalid(format!("{name}: {why}")),
        ReadError::Refused { refused, words } => ReadError::Refused { refused, words: format!("{name}: {words}") },
    }
}

/// Why each lens that was asked could not read, each said once, and the
/// first thing the system refused a way through, in the expression's order.
#[derive(Default)]
struct Refusals {
    notes: Vec<String>,
    first: Option<Refused>,
}

impl Refusals {
    /// Notes that `name` could not read, and `why`, once; a refusal of the
    /// system is kept where it is the first.
    fn note(&mut self, name: &str, why: &ReadError) {
        let note = format!("{name}: {why}");
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
        if let ReadError::Refused { refused, .. } = why
            && self.first.is_none()
        {
            self.first = Some(refused.clone());
        }
    }

    /// The failure of an expression no way through read: the words naming
    /// every lens that could not read and why, and the first refusal of the
    /// system where there was one.
    fn failure(self) -> ReadError {
        let mut words = "no way through the lens expression reads this input".to_string();
        if !self.notes.is_empty() {
            words.push_str(": ");
            words.push_str(&self.notes.join("; "));
        }
        match self.first {
            Some(refused) => ReadError::Refused { refused, words },
            None => ReadError::Invalid(words),
        }
    }
}

/// Every way `expr` reads `state`, in the order the expression prefers them;
/// none where no way reads it, each lens that could not read saying why in
/// `refusals`, once.
fn outcomes(expr: &Expr, state: State, shapes: &ShapeSet, refusals: &mut Refusals) -> Vec<State> {
    match expr {
        Expr::Lens(l, params) => apply(l, params, &state, shapes, refusals).into_iter().collect(),
        Expr::Chain(items) => items.iter().fold(vec![state], |states, item| {
            states.into_iter().flat_map(|s| outcomes(item, s, shapes, refusals)).collect()
        }),
        Expr::First(alts) => alts.iter().flat_map(|a| outcomes(a, state.clone(), shapes, refusals)).collect(),
        Expr::Longest(alts) => {
            let mut all: Vec<State> = alts.iter().flat_map(|a| outcomes(a, state.clone(), shapes, refusals)).collect();
            all.sort_by_key(|s| std::cmp::Reverse(s.covered));
            all
        }
        Expr::Committed(alts) => {
            // The first alternative that reads is kept whatever follows it;
            // when none reads, there is no way through.
            for alt in alts {
                let outs = outcomes(alt, state.clone(), shapes, refusals);
                if !outs.is_empty() {
                    return outs;
                }
            }
            Vec::new()
        }
        Expr::Repeat(inner, min, max) => repeat(inner, state, *min, *max, shapes, refusals),
    }
}

/// The readings of `inner` applied `min` to `max` times, the most
/// applications first. An application that leaves the bytes as they were
/// ends the repetition, since another would read them the same way.
fn repeat(inner: &Expr, state: State, min: usize, max: Option<usize>, shapes: &ShapeSet, refusals: &mut Refusals) -> Vec<State> {
    let mut deeper = Vec::new();
    if max != Some(0) {
        for next in outcomes(inner, state.clone(), shapes, refusals) {
            if next.bytes == state.bytes && next.cut.is_none() {
                continue;
            }
            deeper.extend(repeat(inner, next, min.saturating_sub(1), max.map(|m| m - 1), shapes, refusals));
        }
    }
    if min == 0 {
        deeper.push(state);
    }
    deeper
}

fn apply(lens: &'static Lens, params: &Params, state: &State, shapes: &ShapeSet, refusals: &mut Refusals) -> Option<State> {
    if state.cut.is_some() {
        refusals.note(lens.name, &"nothing reads after the cut".into());
        return None;
    }
    let mut next = state.clone();
    // An unwrap after `detect` reads bytes detection did not lay out, so the
    // layout it found no longer names the cut.
    next.detected_layout = None;
    match lens.op {
        Op::Unwrap(f) => match f(&state.bytes) {
            Ok(Unwrapped { bytes, map, fields }) => {
                next.bytes = bytes;
                next.maps.push(map);
                next.fields.extend(fields);
                next.path.push(lens.name);
            }
            Err(why) => {
                refusals.note(lens.name, &why);
                return None;
            }
        },
        Op::UnwrapWith(f) => match f(&state.bytes, params) {
            Ok(Unwrapped { bytes, map, fields }) => {
                next.bytes = bytes;
                next.maps.push(map);
                next.fields.extend(fields);
                next.path.push(lens.name);
            }
            Err(why) => {
                refusals.note(lens.name, &why);
                return None;
            }
        },
        Op::Cut(f) => match f(&state.bytes, shapes, &Placement::Measured) {
            Ok(cutting) => {
                next.cut = Some(cutting);
                next.binary = lens.binary;
                next.path.push(lens.name);
            }
            Err(why) => {
                refusals.note(lens.name, &why);
                return None;
            }
        },
        Op::CutWith(f) => {
            let input = CutInput { bytes: &state.bytes, shapes, fields: &state.fields, params };
            match f(&input) {
                Ok(cutting) => {
                    next.cut = Some(cutting);
                    next.binary = lens.binary;
                    next.path.push(lens.name);
                }
                Err(why) => {
                    refusals.note(lens.name, &why);
                    return None;
                }
            }
        }
        Op::Detect => {
            if !detected(&mut next, refusals) {
                return None;
            }
        }
    }
    Some(next)
}

/// Applies to `state` the unwrap lenses detection names for its bytes, one
/// after another, until it names none or names one that cannot read, which
/// says why in `refusals`; then records the layout of the bytes it ends at,
/// for the cut a reading ending there takes. Whether the way goes on: not
/// where the system refused an unwrap or a layout's detection, which is said
/// in `refusals`, since what those bytes decode to, or their layout, is then
/// not known.
fn detected(state: &mut State, refusals: &mut Refusals) -> bool {
    while let Some(found) = crate::detect::unwrap_lens(&state.bytes).and_then(lens) {
        // The text the text lens made is UTF-8, which it reads as it is,
        // whatever encoding the declaration inside it still names.
        if found.name == "text" && state.path.last() == Some(&"text") {
            break;
        }
        let Op::Unwrap(unwrap) = found.op else { break };
        let Unwrapped { bytes, map, fields } = match unwrap(&state.bytes) {
            Ok(made) => made,
            Err(why) => {
                refusals.note(found.name, &why);
                return !matches!(why, ReadError::Refused { .. });
            }
        };
        // A lens that leaves the bytes as they were ends the walk, as it
        // ends a repetition.
        if bytes == state.bytes {
            break;
        }
        state.bytes = bytes;
        state.maps.push(map);
        state.fields.extend(fields);
        state.path.push(found.name);
        state.detected.push(found.name);
    }
    match stream_layout(&state.bytes, &state.fields) {
        Ok(layout) => {
            state.detected_layout = layout;
            true
        }
        Err((detection, why)) => {
            refusals.note(detection, &why);
            false
        }
    }
}

/// The layout of `bytes` as a sample stream, an image, a mesh file, a DICOM
/// file, a JSON text, an XML document or a table: the one `fields` give where
/// they name a PCM stream or an image, the mesh file, the DICOM file, the
/// JSON text or JSON Lines file, the XML document or the table the bytes read
/// as, else the one the measured detector names where it reads the bytes as
/// PCM or as pixel rows and nothing names them otherwise.
///
/// # Errors
///
/// The detection the system refused a store, the record stream's, the mesh
/// file's, the DICOM file's, the JSON, XML or YAML detection or the table's,
/// and what it refused; the
/// table's detection also where it could not read a setting. The layouts
/// after it are not tried, since a detection that stopped has not said the
/// bytes are not of its kind.
fn stream_layout(bytes: &[u8], fields: &[crate::detect::Field]) -> Result<Option<Layout>, (&'static str, ReadError)> {
    // A database member is its record stream, which names itself, and a MIDI
    // file's events are its event stream, which does the same.
    if bytes.starts_with(crate::rows::MAGIC) {
        return match RowsLayout::header_kept_separate(bytes) {
            Ok(Ok(header)) => Ok(Some(Layout::Rows(RowsLayout::of(&header)))),
            Err(failed) => Err(("record stream detection", failed)),
            Ok(Err(why)) => {
                crate::trace::event(format_args!("lens: a record stream's header refused: {why}"));
                Ok(None)
            }
        };
    }
    if bytes.starts_with(crate::events::MAGIC) {
        return match EventsLayout::header(bytes) {
            Ok(header) => Ok(Some(Layout::Events(EventsLayout::of(&header)))),
            Err(_a_stream_that_does_not_read) => Ok(None),
        };
    }
    // An STL, a PLY or a GLB file, or a primitive member its fields lay out,
    // names the mesh cut before any reading of text an ASCII file's lines
    // might also take.
    match crate::mesh::layout(bytes, fields) {
        Ok(Some(layout)) => return Ok(Some(Layout::Mesh(layout))),
        Ok(None) => {}
        Err(refused @ ReadError::Refused { .. }) => return Err(("mesh detection", refused)),
        Err(ReadError::Invalid(why)) => crate::trace::event(format_args!("lens: bytes that open as a mesh file and do not read as one: {why}")),
    }
    // A DICOM file that reads whole names the dicom cut; one that does not
    // read is cut as bytes.
    match crate::dicom::layout(bytes) {
        Ok(Some(layout)) => return Ok(Some(Layout::Dicom(layout))),
        Ok(None) => {}
        Err(refused @ ReadError::Refused { .. }) => return Err(("DICOM detection", refused)),
        Err(ReadError::Invalid(why)) => crate::trace::event(format_args!("lens: bytes that open as a DICOM file and do not read as one: {why}")),
    }
    // A JSON text whose root is an object or an array, or a JSON Lines file
    // of two values or more, names the json cut, as detection names the
    // type.
    match crate::json::layout(bytes) {
        Ok(Some(layout)) => return Ok(Some(Layout::Json(layout))),
        Ok(None) => {}
        Err(why) => return Err(("JSON detection", why)),
    }
    // An XML document, which reads whole, names the xml cut before any
    // table its lines might also read as.
    match crate::xml::layout(bytes) {
        Ok(Some(layout)) => return Ok(Some(Layout::Xml(layout))),
        Ok(None) => {}
        Err(why) => return Err(("XML detection", why)),
    }
    // A YAML stream detection names reads whole, and names the yaml cut
    // before any table its lines might also read as.
    match crate::yaml::layout(bytes) {
        Ok(Some(layout)) => return Ok(Some(Layout::Yaml(layout))),
        Ok(None) => {}
        Err(why) => return Err(("YAML detection", why)),
    }
    if crate::detect::is_text(bytes) {
        match crate::csv::layout(bytes) {
            Ok(Some(layout)) => return Ok(Some(Layout::Table(layout))),
            Ok(None) => {}
            Err(why) => return Err(("table detection", why)),
        }
    }
    match SampleLayout::from_fields(fields) {
        Ok(Some(layout)) => return Ok(Some(Layout::Samples(layout))),
        Ok(None) => {}
        // Fields naming a PCM stream of a width no form reads lay out
        // nothing, and the measured detector is asked as for any bytes.
        Err(_no_form_for_the_fields) => {}
    }
    match PixelLayout::from_fields(fields) {
        Ok(Some(layout)) => return Ok(Some(Layout::Pixels(layout))),
        Ok(None) => {}
        Err(_no_form_for_the_fields) => {}
    }
    // A member's fields name its executable's architecture whether or not the
    // member is code; the section header's executable flag says which.
    let executable = fields.iter().any(|f| f.name == "executable" && f.value == crate::detect::FieldValue::Flag(true));
    if executable {
        match CodeLayout::from_fields(fields) {
            Ok(Some(layout)) => return Ok(Some(Layout::Instructions(layout))),
            Ok(None) => {}
            // Fields naming an architecture, or a bit width, the cut does not
            // decode lay out nothing, and the measured detector is asked as
            // for any bytes.
            Err(_an_architecture_or_a_bit_width_the_cut_does_not_decode) => {}
        }
    }
    let found = crate::detect::detect(bytes);
    let Some(top) = found.types.first() else { return Ok(None) };
    Ok(match top.name {
        "pcm" => match SampleLayout::from_fields(&top.fields) {
            Ok(Some(layout)) => Some(Layout::Samples(layout)),
            Ok(None) => None,
            // The detected fields name a width no form reads: no cut lays
            // the bytes out, and the reading takes the standard cut.
            Err(_no_form_for_the_detected_fields) => None,
        },
        "pixels" => match PixelLayout::from_fields(&top.fields) {
            Ok(Some(layout)) => Some(Layout::Pixels(layout)),
            Ok(None) => None,
            Err(_no_form_for_the_detected_fields) => None,
        },
        "code" => match CodeLayout::from_fields(&top.fields) {
            Ok(Some(layout)) => Some(Layout::Instructions(layout)),
            Ok(None) => None,
            Err(_an_architecture_or_a_bit_width_the_cut_does_not_decode) => None,
        },
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::{Kind, Origin, parse, read};

    fn path(expr: &str, input: &[u8]) -> Vec<&'static str> {
        read(input, &parse(expr).expect(expr)).expect(expr).path
    }

    fn unread(expr: &str, input: &[u8]) -> String {
        read(input, &parse(expr).expect(expr)).expect_err(expr).to_string()
    }

    #[test]
    fn the_standard_cut_reads_the_same_spilled_as_in_memory() {
        use crate::lexer::Standard;
        use crate::spill::Placement;
        let shapes = crate::custom::ShapeSet::new();
        let inputs: [&[u8]; 3] = [include_bytes!("lens.rs"), b"{\"a\": [1, 2, {\"b\": null}]} (x = 1", b""];
        for input in inputs {
            let in_memory = super::cut::<Standard>(input, &shapes, &Placement::Measured).expect("cuts");
            let spilled = super::cut::<Standard>(input, &shapes, &Placement::Spill(std::env::temp_dir())).expect("cuts");
            assert!(!in_memory.tokens.is_spilled() && !in_memory.supertokens.is_spilled(), "{} bytes fit in memory", input.len());
            assert_eq!((spilled.tokens.is_spilled(), spilled.supertokens.is_spilled()), (!input.is_empty(), !input.is_empty()));
            let tokens = crate::lexer::lex_with_shapes_as::<Standard>(input, &shapes);
            let units = crate::supertoken::supertokens_as::<Standard>(&tokens, input);
            for cutting in [&in_memory, &spilled] {
                assert_eq!(cutting.flat_tokens(), &tokens[..], "the tokens of {} bytes", input.len());
                assert_eq!(cutting.supertokens.as_slice(), &units[..], "the supertokens of {} bytes", input.len());
            }
        }
    }

    #[test]
    fn a_reading_of_bytes_spilled_to_disk_is_the_reading_of_them_in_memory() {
        use crate::spill::{Bytes, Placement};
        let shapes = crate::custom::ShapeSet::new();
        let detect = parse("detect").expect("a lens");
        let input: &[u8] = include_bytes!("lens.rs");
        let in_memory = read(input, &detect).expect("reads");
        let spilled = Bytes::read(input, Some(input.len() as u64), &Placement::Spill(std::env::temp_dir())).expect("spills");
        assert!(spilled.is_spilled() && !in_memory.bytes.is_spilled());
        let reading = super::read_bytes(&spilled, &detect, &shapes, &[]).expect("reads");
        assert!(reading.bytes.is_spilled(), "the reading holds the spilled bytes it was given");
        assert_eq!((&reading.bytes, &reading.path), (&in_memory.bytes, &in_memory.path));
        assert_eq!(reading.flat_tokens(), in_memory.flat_tokens());
        assert_eq!(reading.supertokens.as_slice(), in_memory.supertokens.as_slice());
        // An unwrap lens reads the spilled bytes and makes bytes of its own.
        let encoded = Bytes::read(&b"aGk="[..], Some(4), &Placement::Spill(std::env::temp_dir())).expect("spills");
        let decoded = super::read_bytes(&encoded, &parse("base64").expect("a lens"), &shapes, &[]).expect("reads");
        assert_eq!((decoded.bytes.is_spilled(), &decoded.bytes), (false, &Bytes::from(b"hi".to_vec())));
    }

    /// A layout detection the system refuses a store ends the detect lens's
    /// way through, the failure naming the detection and, in the words its
    /// reading gives, the folder refused, and no layout after it and no
    /// standard cut reads the bytes in its place: the JSON, XML and YAML
    /// detections and the table's.
    #[test]
    fn a_layout_detection_the_system_refuses_ends_the_way_through() {
        let missing = std::env::temp_dir().join(format!("trex-lens-refused-{}", std::process::id())).join("missing");
        let inputs: [(&[u8], &str); 4] = [
            (b"{\"a\": [1, 2], \"b\": \"x\"}", "JSON detection"),
            (b"<r xmlns=\"urn:x\"><c/></r>", "XML detection"),
            (b"a: 1\nb: [2, 3]\n", "YAML detection"),
            (b"@a,b\n1,2\n3,4\n", "table detection"),
        ];
        let forced = crate::spill::Forced::to(missing.clone());
        for (input, detection) in inputs {
            let why = unread("detect", input);
            let Some(words) = why.strip_prefix(&format!("no way through the lens expression reads this input: {detection}: ")) else {
                panic!("{detection}: {why}");
            };
            assert!(words.contains(&missing.display().to_string()), "{detection} names the folder refused: {why}");
            assert_eq!(why.matches(" detection: ").count(), 1, "{detection}: no detection after it is tried: {why}");
        }
        drop(forced);
        assert!(!missing.exists(), "the refused stores make no folder");
        let read_as = |input: &[u8]| read(input, &parse("detect").expect("a lens")).expect("reads").path;
        assert_eq!(inputs.map(|(input, _)| read_as(input)), [["json"], ["xml"], ["yaml"], ["csv"]]);
    }

    /// Where several ways through are refused by the system, the reading's
    /// error is the first refusal in the expression's order, and its words
    /// name every way and what each was refused: json's spill file is the
    /// refusal, and yaml's other file is in the words beside it.
    #[test]
    fn the_first_refusal_in_the_expression_is_the_error_and_the_words_keep_every_one() {
        use crate::spill::{Forced, ReadError, Refused};
        let missing = std::env::temp_dir().join(format!("trex-lens-two-refusals-{}", std::process::id())).join("missing");
        let either = parse("json | yaml").expect("an expression");
        let forced = Forced::to(missing.clone());
        let found = read(b"{\"a\": [1, 2], \"b\": \"x\"}", &either);
        drop(forced);
        match found {
            Ok(reading) => panic!("read through {:?} where the system refused every store", reading.path),
            Err(ReadError::Refused { refused: Refused::Store { path, .. }, words }) => {
                assert!(path.starts_with(&missing), "{}", path.display());
                let json = format!("json: the system refused the spill store at {}: ", path.display());
                assert!(words.starts_with(&format!("no way through the lens expression reads this input: {json}")), "{words}");
                let Some((_, yaml)) = words.split_once("; yaml: the system refused the spill store at ") else {
                    panic!("no refusal of yaml in {words}");
                };
                assert!(yaml.starts_with(&missing.display().to_string()) && !yaml.starts_with(&path.display().to_string()), "yaml's file is another: {words}");
            }
            Err(other) => panic!("not refused by the system: {other}"),
        }
        assert!(!missing.exists(), "the refused stores make no folder");
    }

    /// A gzip for which the system refuses the memory ends the detect lens's
    /// way through, the error the memory refused with the gzip lens's words, and
    /// the compressed bytes are not cut in its place; once the memory is
    /// given, detection reads the gzip through. The refusal is of address
    /// space reserved ahead, which a 32-bit target cannot reserve for an input
    /// this size.
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn a_gzip_the_system_refuses_memory_ends_the_way_through() {
        use crate::spill::{Ceiling, REGION_STEP, ReadError, Refused};
        // Two megabytes of prose, which no layout detection names, in
        // stored blocks.
        let made: Vec<u8> = b"the quick brown fox jumps over the lazy dog\n".iter().copied().cycle().take(2 * REGION_STEP).collect();
        let mut gz = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
        gz.extend_from_slice(&crate::inflate::vectors::stored_blocks(&made));
        gz.extend_from_slice(&crate::inflate::crc32(&made).to_le_bytes());
        gz.extend_from_slice(&(made.len() as u32).to_le_bytes());
        let detect = parse("detect").expect("a lens");
        let ceiling = Ceiling::at(REGION_STEP);
        let found = read(&gz, &detect);
        drop(ceiling);
        match found {
            Ok(reading) => panic!("read through {:?} where the system refused the memory", reading.path),
            Err(ReadError::Refused { refused: Refused::Memory { bytes }, words }) => {
                assert_eq!(bytes, REGION_STEP);
                assert!(words.starts_with(&format!("no way through the lens expression reads this input: gzip: the system refused {REGION_STEP} bytes of memory at byte ")), "{words}");
            }
            Err(other) => panic!("not refused by the system: {other}"),
        }
        let reading = read(&gz, &detect).expect("reads once the memory is given");
        assert_eq!((reading.path.as_slice(), reading.bytes == made[..]), (&["gzip", "standard"][..], true));
    }

    /// A layout detection for which the system refuses the memory ends the
    /// detect lens's way through, the failure naming the detection and, in the words
    /// its reading gives, the memory refused, and no layout after it reads
    /// the bytes in its place: the JSON, XML and YAML detections and the
    /// table's. The table's ceiling is past what the YAML detection before it
    /// takes to see that the bytes are not YAML, and below the table's own
    /// store. Once the memory is given each reads as its kind.
    #[test]
    fn a_layout_detection_the_system_refuses_memory_ends_the_way_through() {
        use crate::spill::Ceiling;
        let table: Vec<u8> = b"@a,b\n".iter().copied().chain(std::iter::repeat_n(*b"1,2\n", 100).flatten()).collect();
        let inputs: [(&[u8], &str, usize); 4] = [
            (b"{\"a\": [1, 2], \"b\": \"x\"}", "JSON detection", 16),
            (b"<r xmlns=\"urn:x\"><c/></r>", "XML detection", 16),
            (b"a: 1\nb: [2, 3]\n", "YAML detection", 16),
            (&table, "table detection", 200),
        ];
        for (input, detection, most) in inputs {
            let ceiling = Ceiling::vectors(most);
            let why = unread("detect", input);
            drop(ceiling);
            let Some(words) = why.strip_prefix(&format!("no way through the lens expression reads this input: {detection}: ")) else {
                panic!("{detection}: {why}");
            };
            assert!(words.contains("the system refused ") && words.contains(" bytes of memory"), "{detection} names the memory refused: {why}");
            assert_eq!(why.matches(" detection: ").count(), 1, "{detection}: no detection after it is tried: {why}");
        }
        let read_as = |input: &[u8]| read(input, &parse("detect").expect("a lens")).expect("reads").path;
        assert_eq!(inputs.map(|(input, _, _)| read_as(input)), [["json"], ["xml"], ["yaml"], ["csv"]]);
    }

    /// The text lens decodes UTF-16 across the cores and places every token
    /// back among the input's bytes, at the unit or the surrogate pair that
    /// made it, with a pair cut at a chunk's edge, behind a mark and without
    /// one; and the map counts in the reading's size.
    #[test]
    fn the_text_lens_places_its_tokens_back_among_the_units() {
        let units_a_chunk = crate::lattice::CHUNK / 2;
        // Prose of every width over four chunks and more, with a surrogate
        // pair planted where its high surrogate is the last unit of the
        // first and of the third chunk.
        let prose = [
            "It was the best of times, it was the worst of times, it was the age of wisdom, it was the age of foolishness.\n",
            "吾輩は猫である。名前はまだ無い。どこで生れたかとんと見当がつかぬ。\u{A0}何でも薄暗いじめじめした所でニャーニャー泣いていた事だけは記憶している。\n",
            "道可道，非常道。名可名，非常名。無名天地之始；有名萬物之母。\n",
        ];
        let mut text = String::new();
        let mut units = 0;
        'fill: loop {
            for sentence in prose {
                for c in sentence.chars() {
                    if units == units_a_chunk - 1 || units == units_a_chunk * 3 - 1 {
                        text.push('\u{1F600}');
                        units += 2;
                    }
                    text.push(c);
                    units += c.len_utf16();
                    if units > units_a_chunk * 4 + 5 {
                        break 'fill;
                    }
                }
            }
        }
        let units: Vec<u16> = text.encode_utf16().collect();
        // Each text byte's unit among the input's bytes past the mark: where
        // it starts and ends.
        let mut places: Vec<(usize, usize)> = Vec::with_capacity(text.len());
        let mut at = 0;
        for c in text.chars() {
            let width = c.len_utf16() * 2;
            places.extend(std::iter::repeat_n((at, at + width), c.len_utf8()));
            at += width;
        }
        let le: Vec<u8> = units.iter().flat_map(|&u| u.to_le_bytes()).collect();
        let marked = [&[0xFF, 0xFE][..], &le].concat();
        let text_lens = parse("text").expect("a lens");
        for (mark, bytes) in [(0, &le), (2, &marked)] {
            let reading = read(bytes, &text_lens).expect("the text lens reads");
            assert_eq!(&*reading.bytes, text.as_bytes(), "mark {mark}");
            assert_eq!(reading.path, ["text", "standard"]);
            for token in reading.flat_tokens() {
                let (start, end) = (token.start(), token.end());
                let want = (mark + places[start].0, mark + places[end - 1].1);
                assert_eq!(reading.source_span(start, end), want, "mark {mark}: the token at {start}..{end}");
            }
            assert_eq!(reading.source_span(text.len(), text.len()), (bytes.len(), bytes.len()), "past the text, the end");
            let pieces = units.len() * 2 / crate::lattice::CHUNK + 1;
            let runs_a_chunk = crate::lattice::CHUNK / 2 / 64;
            let map = units.len().div_ceil(2) + (pieces + 1) * size_of::<usize>() + pieces * runs_a_chunk * size_of::<u16>();
            assert_eq!(reading.maps_size(), map, "a nibble a unit, a word a piece and one a run");
        }
    }

    #[test]
    fn the_standard_and_compress_cuts_are_the_lexer_profiles() {
        let input = b"M628.24 5.68c-.6 at 10.0.0.1";
        let standard = read(input, &parse("standard").expect("parses")).expect("reads");
        assert_eq!(standard.flat_tokens(), crate::lexer::lex(input));
        let compress = read(input, &parse("compress").expect("parses")).expect("reads");
        assert_eq!(compress.flat_tokens(), crate::lexer::lex_as::<crate::lexer::Compress>(input));
        assert_eq!(path("text?", input), ["standard"], "a reading ending at bytes is cut by standard");
    }

    #[test]
    fn an_unwrap_reads_what_it_can_and_a_choice_tries_its_next_arm() {
        assert_eq!(path("base64", b"aGk="), ["base64", "standard"]);
        // A payload written across lines, as PEM and MIME write one.
        let lines = read(b"aGVs\r\nbG8=\n", &parse("base64").expect("parses")).expect("reads");
        assert_eq!(lines.bytes, b"hello");
        assert!(unread("base64", b"a-b c").contains("no way through"));
        assert_eq!(path("base64? standard", b"a-b c"), ["standard"]);
        assert_eq!(path("base64 | standard", b"a-b c"), ["standard"]);
        let utf16: Vec<u8> = [0xFF, 0xFE, b'h', 0, b'i', 0].to_vec();
        let reading = read(&utf16, &parse("text").expect("parses")).expect("reads");
        assert_eq!(reading.bytes, b"hi");
        assert_eq!(reading.path, ["text", "standard"]);
    }

    #[test]
    fn a_repeat_opens_every_layer_and_stops_when_nothing_changes() {
        // "aGkh" is base64 for "hi!", "YUdraA==" is base64 for "aGkh", and the
        // `!` is in neither base64 alphabet, so the third layer does not read.
        let reading = read(b"YUdraA==", &parse("base64+").expect("parses")).expect("reads");
        assert_eq!(reading.bytes, b"hi!");
        assert_eq!(reading.path, ["base64", "base64", "standard"]);
        let once = read(b"YUdraA==", &parse("base64").expect("parses")).expect("reads");
        assert_eq!(once.bytes, b"aGkh");
    }

    #[test]
    fn detect_applies_the_unwraps_detection_names_and_always_reads() {
        // Base64 of "M1.5 -.5" in UTF-16 behind a byte order mark: the mark
        // names `text`, and the text it unwraps names `base64`.
        let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("TTEuNSAtLjU=".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let reading = read(&utf16, &parse("detect").expect("parses")).expect("reads");
        assert_eq!(reading.bytes, b"M1.5 -.5");
        assert_eq!(reading.path, ["text", "base64", "standard"]);
        assert_eq!(reading.detected, ["text", "base64"]);
        // Where detection names no unwrap, the bytes are read as they are.
        let plain = read(b"plain text", &parse("detect").expect("parses")).expect("reads");
        assert_eq!(plain.path, ["standard"]);
        assert!(plain.detected.is_empty());
        assert_eq!(path("detect compress", b"plain text"), ["compress"]);
        assert_eq!(path("detect*", b"TTEuNSAtLjU="), ["base64", "standard"]);
        // A lens named before `detect` is applied as named, and only what
        // `detect` applied is listed as detected.
        let mixed = read(b"YUdraA==", &parse("base64 detect").expect("parses")).expect("reads");
        assert_eq!(mixed.bytes, b"hi!");
        assert_eq!(mixed.path, ["base64", "base64", "standard"]);
        assert_eq!(mixed.detected, ["base64"]);
        assert!(unread("standard detect", b"plain text").contains("no way through"));
    }

    #[test]
    fn a_first_choice_is_tried_again_and_a_committed_one_is_not() {
        // The cut reads, then base64 cannot read after a cut: `|` tries base64
        // instead, and `|>` keeps the cut, so no way through reads the input.
        assert_eq!(path("(standard | base64) base64", b"YUdrPQ=="), ["base64", "base64", "standard"]);
        assert!(unread("(standard |> base64) base64", b"YUdrPQ==").contains("no way through"));
        assert_eq!(path("standard || compress", b"x"), ["standard"], "a tie goes to the leftmost");
    }

    #[test]
    fn a_reading_maps_its_bytes_back_to_the_input() {
        // "aGVsbG8=" is base64 for "hello", here after a space and across a
        // line break. A byte comes from the two characters holding its bits.
        let b64 = read(b" aGVs\r\nbG8=\n", &parse("base64").expect("parses")).expect("reads");
        assert_eq!(b64.bytes, b"hello");
        assert_eq!(b64.source_span(0, 1), (1, 3), "h from aG");
        assert_eq!(b64.source_span(2, 3), (3, 5), "the first l from Vs");
        assert_eq!(b64.source_span(3, 4), (7, 9), "the second l from bG, past the line break");
        assert_eq!(b64.source_span(0, 5), (1, 10));
        // UTF-16 behind a byte order mark: each character comes from its code
        // units, one beyond the basic plane from two.
        let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("aé😀b".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let text = read(&utf16, &parse("text").expect("parses")).expect("reads");
        assert_eq!(text.bytes, "aé😀b".as_bytes());
        assert_eq!(text.source_span(0, 1), (2, 4));
        assert_eq!(text.source_span(1, 3), (4, 6));
        assert_eq!(text.source_span(3, 7), (6, 10));
        assert_eq!(text.source_span(7, 8), (10, 12));
        assert_eq!(text.source_span(2, 3), (4, 6), "a byte inside a character maps to the whole character");
        // Base64 in UTF-16, read through detection: "M1" comes from the first
        // three characters of "TTEuNSAtLjU=", six bytes past the mark.
        let nested: Vec<u8> = [0xFF, 0xFE].into_iter().chain("TTEuNSAtLjU=".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let detected = read(&nested, &parse("detect").expect("parses")).expect("reads");
        assert_eq!(detected.bytes, b"M1.5 -.5");
        assert_eq!(detected.source_span(0, 2), (2, 8));
        // Where no lens unwrapped, a span is its own.
        let plain = read(b"plain words", &parse("standard").expect("parses")).expect("reads");
        assert_eq!(plain.source_span(6, 11), (6, 11));
    }

    #[test]
    fn a_kind_is_read_from_where_the_ways_through_end() {
        let kind = |src: &str| super::kind(&parse(src).expect(src));
        assert_eq!(kind("base64"), Some(Kind::Unwrap));
        assert_eq!(kind("detect"), Some(Kind::Unwrap));
        assert_eq!(kind("compress"), Some(Kind::Cut));
        assert_eq!(kind("base64? compress"), Some(Kind::Cut));
        assert_eq!(kind("text* standard"), Some(Kind::Cut));
        assert_eq!(kind("compress+"), Some(Kind::Cut), "a second cut cannot read, so the first is the end");
        assert_eq!(kind("standard | text"), Some(Kind::Mixed));
        assert_eq!(kind("(base64 standard)?"), Some(Kind::Mixed));
        assert_eq!(kind("compress base64"), None, "no input reads through an unwrap after a cut");
        assert_eq!(kind("standard (compress | text)"), None);
    }

    /// A WAV holding `data` as its sample bytes: a 44-byte header of the
    /// format `tag`, one channel, 8000 Hz, 16 bits a sample, the data chunk
    /// last.
    fn wav_of(tag: u16, data: &[u8]) -> Vec<u8> {
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt \x10\x00\x00\x00");
        out.extend_from_slice(&tag.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&8000u32.to_le_bytes());
        out.extend_from_slice(&16000u32.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    #[test]
    fn the_wav_lens_reads_the_data_chunk_and_carries_the_layout() {
        let samples = [1u8, 0, 255, 127, 0, 128, 7, 7];
        let wav = wav_of(1, &samples);
        let pcm = read(&wav, &parse("wav").expect("parses")).expect("reads");
        assert_eq!(pcm.bytes, samples);
        assert_eq!(pcm.path, ["wav", "standard"]);
        assert_eq!(pcm.source_span(0, 2), (44, 46), "each sample byte comes from its own byte of the file");
        assert_eq!(pcm.source_span(0, samples.len()), (44, 52));
        let shown: Vec<String> = pcm.fields.iter().map(crate::detect::Field::shown).collect();
        assert_eq!(&shown[..5], ["encoding=pcm", "sample_rate=8000", "channels=1", "bits_per_sample=16", "samples=4"]);
        // detect names the lens from the header, and the samples cut from
        // the layout the lens carries.
        let auto = read(&wav, &parse("detect").expect("parses")).expect("reads");
        assert_eq!((auto.path.as_slice(), auto.detected.as_slice()), (&["wav", "samples"][..], &["wav"][..]));
        assert_eq!(auto.atoms().map(|atoms| atoms.len()), Some(4), "one position a sample");
        assert!(auto.binary);
        // A data chunk the input cuts short reads as the bytes before the cut.
        let cut = read(&wav[..48], &parse("wav").expect("parses")).expect("reads");
        assert_eq!(cut.bytes, samples[..4]);
        // A float stream passes through with its encoding named.
        let float = read(&wav_of(3, &samples), &parse("wav").expect("parses")).expect("reads");
        assert_eq!(float.fields[0].shown(), "encoding=float");
        assert!(unread("wav", b"plain text").contains("wav: no RIFF form of type WAVE"), "{}", unread("wav", b"plain text"));
        let mut no_data = wav_of(1, &[]);
        no_data.truncate(36);
        assert!(unread("wav", &no_data).contains("wav: no data chunk"), "{}", unread("wav", &no_data));
    }

    #[test]
    fn the_bmp_lens_reads_the_pixels_and_carries_the_layout() {
        // One blue pixel, stored blue first under a 40-byte info header.
        let mut file = b"BM".to_vec();
        file.extend_from_slice(&58u32.to_le_bytes());
        file.extend_from_slice(&[0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 24, 0]);
        file.extend_from_slice(&[0; 24]);
        file.extend_from_slice(&[255, 0, 0, 0]);
        let pixels = read(&file, &parse("bmp").expect("parses")).expect("reads");
        assert_eq!(pixels.bytes, [0, 0, 255]);
        assert_eq!(pixels.path, ["bmp", "standard"]);
        assert_eq!(pixels.source_span(0, 1), (54, 57), "a byte of a pixel maps to the pixel's stored bytes");
        let shown: Vec<String> = pixels.fields.iter().map(crate::detect::Field::shown).collect();
        assert_eq!(shown, ["width=1", "height=1", "channels=3", "bits_per_channel=8"]);
        // detect names the lens from the header, and the pixels cut from the
        // layout the lens carries.
        let auto = read(&file, &parse("detect").expect("parses")).expect("reads");
        assert_eq!((auto.path.as_slice(), auto.detected.as_slice()), (&["bmp", "pixels"][..], &["bmp"][..]));
        assert_eq!(auto.atoms().map(|atoms| atoms.len()), Some(1), "one position a pixel");
        assert!(unread("bmp", b"plain text").contains("bmp: no BM signature"), "{}", unread("bmp", b"plain text"));
    }

    #[test]
    fn the_png_lens_reads_the_pixels_and_maps_each_to_the_image_data_that_contains_it() {
        use crate::png::build::{ihdr, png};
        // Two rows of two RGB pixels, the second row under the sub filter,
        // the stream split into two IDAT chunks.
        let filtered = [0u8, 10, 20, 30, 40, 50, 60, 1, 1, 2, 3, 1, 1, 1];
        let file = png(ihdr(2, 2, 8, 2, false), &[], &filtered, 12);
        let pixels = read(&file, &parse("png").expect("parses")).expect("reads");
        assert_eq!(pixels.bytes, [10, 20, 30, 40, 50, 60, 1, 2, 3, 2, 3, 4]);
        assert_eq!(pixels.path, ["png", "standard"]);
        let shown: Vec<String> = pixels.fields.iter().map(crate::detect::Field::shown).collect();
        assert_eq!(shown, ["width=2", "height=2", "channels=3", "bits_per_channel=8", "row_bytes=6"]);
        // A pixel's bytes come from the image data: inside an IDAT chunk's
        // data, after the header and before the end chunk.
        let (start, end) = pixels.source_span(0, 3);
        let first_idat = 8 + 25 + 8;
        assert!(start >= first_idat && end <= file.len() - 12, "{start}..{end} within the image data of {} bytes", file.len());
        let (later, _) = pixels.source_span(6, 9);
        assert!(later >= start, "the second row's bytes come no earlier in the stream");
        // detect names the lens from the header, and the pixels cut from the
        // layout the lens carries: one position a pixel.
        let auto = read(&file, &parse("detect").expect("parses")).expect("reads");
        assert_eq!((auto.path.as_slice(), auto.detected.as_slice()), (&["png", "pixels"][..], &["png"][..]));
        assert_eq!(auto.atoms().map(|atoms| atoms.len()), Some(4));
        assert!(unread("png", b"plain text").contains("png: no PNG signature"), "{}", unread("png", b"plain text"));
    }

    #[test]
    fn the_gif_lens_reads_the_pixels_and_maps_each_to_the_code_that_made_its_index() {
        use crate::gif::build::{Frame, gif, table};
        // Two rows of two pixels under a four-color table, index 3
        // transparent.
        let colors = table(4);
        let frame = Frame { left: 0, top: 0, width: 2, height: 2, interlaced: false, table: None, control: Some([1, 0, 0, 3]), min_code_size: 2, pixels: &[0, 1, 2, 3] };
        let file = gif(b"89a", 2, 2, Some(&colors), &[], &[frame]);
        let pixels = read(&file, &parse("gif").expect("parses")).expect("reads");
        // The four stored indexes, then the table: each entry's color, with
        // an alpha of zero for the transparent index.
        assert_eq!(pixels.bytes, [0, 1, 2, 3, 0, 0, 0, 255, 1, 2, 3, 255, 2, 4, 6, 255, 3, 6, 9, 0]);
        assert_eq!(pixels.path, ["gif", "standard"]);
        let shown: Vec<String> = pixels.fields.iter().map(crate::detect::Field::shown).collect();
        assert_eq!(shown, ["width=2", "height=2", "channels=1", "bits_per_channel=8", "row_bytes=2", "color=palette", "palette_at=4", "palette_entries=4"]);
        // An index's byte comes from the image data: after the screen, the
        // table, the control extension and the descriptor, before the
        // trailer; an entry's from its three bytes of the table.
        let data_start = 13 + 12 + 8 + 10 + 1;
        let (start, end) = pixels.source_span(0, 1);
        assert!(start > data_start && end <= file.len() - 2, "{start}..{end} within the image data of {} bytes", file.len());
        let (later, _) = pixels.source_span(3, 4);
        assert!(later >= start, "the last pixel's code comes no earlier in the data");
        assert_eq!(pixels.source_span(8, 12), (16, 19), "the second entry's three bytes of the table");
        // detect names the lens from the header, and the pixels cut from the
        // layout the lens carries: one position a pixel.
        let auto = read(&file, &parse("detect").expect("parses")).expect("reads");
        assert_eq!((auto.path.as_slice(), auto.detected.as_slice()), (&["gif", "pixels"][..], &["gif"][..]));
        assert_eq!(auto.atoms().map(|atoms| atoms.len()), Some(4));
        assert!(unread("gif", b"plain text").contains("gif: no GIF signature"), "{}", unread("gif", b"plain text"));
        let empty = unread("gif", b"GIF89a\x01\x00\x01\x00\x00\x00\x00;");
        assert!(empty.contains("gif: no image"), "{empty}");
    }

    /// The directory of the corpus source `source`, as tools/corpus.tsv names
    /// it in its `#dir` lines, under the corpus directory.
    fn corpus_source_dir(source: &str) -> std::path::PathBuf {
        let root = match std::env::var_os("TREX_CORPUS") {
            Some(dir) => std::path::PathBuf::from(dir),
            None => std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"),
        };
        let dir = include_str!("../tools/corpus.tsv")
            .lines()
            .filter_map(|line| line.strip_prefix("#dir\t"))
            .find_map(|rest| rest.split_once('\t').filter(|(name, _)| *name == source).map(|(_, dir)| dir))
            .expect("the manifest names the source's directory");
        root.join(dir)
    }

    #[test]
    fn the_tiff_lens_reads_the_pixels_and_maps_each_to_its_strip() {
        let path = corpus_source_dir("file-type").join("fixture").join("fixture-little-endian.tif");
        let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", path.display()));
        let pixels = read(&file, &parse("tiff").expect("parses")).expect("reads");
        assert_eq!(pixels.bytes.len(), 200 * 133 * 3);
        assert_eq!(pixels.path, ["tiff", "standard"]);
        let shown: Vec<String> = pixels.fields.iter().map(crate::detect::Field::shown).collect();
        assert_eq!(shown, ["width=200", "height=133", "channels=3", "bits_per_channel=8", "color=rgb", "compression=none", "row_bytes=600"]);
        // The one strip stores the samples as they are, so a pixel's bytes
        // are its own: the first pixel's three at the strip's start, byte
        // 23832, the next pixel's right after, and the second row's 600 on.
        assert_eq!(pixels.source_span(0, 3), (23832, 23835));
        assert_eq!(pixels.source_span(3, 6), (23835, 23838));
        assert_eq!(pixels.source_span(600, 603), (24432, 24435));
        // detect names the lens from the header, and the pixels cut from the
        // layout the lens carries: one position a pixel.
        let auto = read(&file, &parse("detect").expect("parses")).expect("reads");
        assert_eq!((auto.path.as_slice(), auto.detected.as_slice()), (&["tiff", "pixels"][..], &["tiff"][..]));
        assert_eq!(auto.atoms().map(|atoms| atoms.len()), Some(200 * 133));
        assert!(unread("tiff", b"plain text").contains("tiff: no TIFF header"), "{}", unread("tiff", b"plain text"));
    }

    #[test]
    fn the_jpeg_lens_reads_the_pixels_and_maps_each_to_the_codes_of_its_block() {
        let path = corpus_source_dir("file-type").join("fixture").join("fixture.jpg");
        let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", path.display()));
        let pixels = read(&file, &parse("jpeg").expect("parses")).expect("reads");
        assert_eq!(pixels.bytes.len(), 200 * 133 * 3);
        assert_eq!(pixels.path, ["jpeg", "standard"]);
        let shown: Vec<String> = pixels.fields.iter().map(crate::detect::Field::shown).collect();
        assert_eq!(shown, ["width=200", "height=133", "channels=3", "bits_per_channel=8"]);
        // A pixel's bytes come from the scan data, after the start of scan
        // at byte 23351 and before the end of image marker; the pixels of
        // one block share a span, and a later block's codes come later.
        let (start, end) = pixels.source_span(0, 3);
        assert!(start > 23351 && end <= file.len() - 2 && start < end, "{start}..{end} within the scan of {} bytes", file.len());
        assert_eq!(pixels.source_span(3, 6), (start, end), "the second pixel is in the first block");
        let (later, _) = pixels.source_span(8 * 3, 8 * 3 + 3);
        assert!(later >= end, "the second block's codes come after the first's");
        // detect names the lens from the header, and the pixels cut from the
        // layout the lens carries: one position a pixel.
        let auto = read(&file, &parse("detect").expect("parses")).expect("reads");
        assert_eq!((auto.path.as_slice(), auto.detected.as_slice()), (&["jpeg", "pixels"][..], &["jpeg"][..]));
        assert_eq!(auto.atoms().map(|atoms| atoms.len()), Some(200 * 133));
        assert!(unread("jpeg", b"plain text").contains("jpeg: no start of image marker"), "{}", unread("jpeg", b"plain text"));
    }

    #[test]
    fn the_inflate_lenses_read_a_stream_and_map_each_byte_to_the_code_that_made_it() {
        use crate::inflate::vectors::{GZIP, TEXT, ZLIB};
        let gz = read(GZIP, &parse("gzip").expect("parses")).expect("reads");
        assert_eq!(gz.bytes, TEXT);
        assert_eq!(gz.path, ["gzip", "standard"]);
        // The header is 20 bytes and the block header 3 bits, so the first
        // literal's 8-bit code takes part of each of the first two deflate
        // bytes.
        assert_eq!(gz.source_span(0, 1), (20, 22));
        // Every byte comes from the deflate bytes, which end at the trailer.
        for k in 0..TEXT.len() {
            let (s, e) = gz.source_span(k, k + 1);
            assert!(s >= 20 && e <= 31 && s < e, "byte {k} from {s}..{e}");
        }
        assert_eq!(gz.source_span(0, TEXT.len()).0, 20);
        let z = read(ZLIB, &parse("zlib").expect("parses")).expect("reads");
        assert_eq!(z.bytes, TEXT);
        assert_eq!(z.source_span(0, 1), (2, 4));
        // detect names the lens from the header.
        let auto = read(GZIP, &parse("detect").expect("parses")).expect("reads");
        assert_eq!((auto.path.as_slice(), auto.detected.as_slice()), (&["gzip", "standard"][..], &["gzip"][..]));
        // A lens that cannot read says why, each lens asked once.
        let why = read(b"plain", &parse("gzip").expect("parses")).expect_err("no stream");
        assert_eq!(why, "no way through the lens expression reads this input: gzip: no gzip header at byte 0".into());
        let why = unread("base64 | gzip", b"a-b c");
        assert!(why.contains("base64: not a base64 payload") && why.contains("gzip: no gzip header at byte 0"), "{why}");
    }

    #[test]
    fn a_listing_names_the_shipped_lenses_then_the_declared_ones() {
        let mut set = crate::ShapeSet::new();
        set.declare_text("lens b64text = base64 text\nlens maybe = standard | text\n").expect("declares");
        let listed = super::listing(&set);
        let names: Vec<&str> = listed.iter().map(|l| l.name).collect();
        assert_eq!(
            names,
            [
                "standard", "compress", "text", "base64", "gzip", "zlib", "deflate", "xz", "lzip", "bzip2", "zstd", "lzw", "brotli", "wav", "aiff", "flac", "dsf",
                "bmp", "png", "gif", "jpeg", "tiff", "midi", "rmi", "candump", "stl", "ply", "gltf", "samples", "pixels", "bits", "mesh", "rows", "instructions",
                "events", "json", "jsonl", "csv", "tsv", "xml", "yaml", "dicom", "detect", "b64text", "maybe"
            ]
        );
        assert_eq!((listed[0].kind, listed[0].origin), (Kind::Cut, Origin::Shipped));
        assert!(listed[2..28].iter().all(|l| l.kind == Kind::Unwrap && l.origin == Origin::Shipped), "the unwrap lenses from text to gltf");
        assert!(listed[28..42].iter().all(|l| l.kind == Kind::Cut), "the cuts from samples to dicom");
        assert_eq!((listed[43].kind, listed[43].origin, listed[43].what), (Kind::Unwrap, Origin::Declared(None), "base64 text"));
        assert_eq!(listed[44].kind, Kind::Mixed);
    }

    #[test]
    fn the_compressed_lenses_read_a_stream_and_map_each_byte_to_the_code_that_made_it() {
        let text = b"the quick brown fox jumps over the lazy dog; the quick brown fox jumps over the lazy dog".repeat(20);
        let packed = crate::compress_z::build::compress(&text, 16, true);
        let read_z = read(&packed, &parse("lzw").expect("parses")).expect("reads");
        assert_eq!(read_z.bytes, text);
        assert_eq!(read_z.path, ["lzw", "standard"]);
        let shown: Vec<String> = read_z.fields.iter().map(crate::detect::Field::shown).collect();
        assert_eq!(shown[..2], ["max_bits=16", "block_mode=true"]);
        // The first byte comes from the first nine-bit code, after the
        // three-byte header; every byte comes from the codes, in order.
        assert_eq!(read_z.source_span(0, 1), (3, 5));
        let mut last = 0;
        for k in 0..text.len() {
            let (s, e) = read_z.source_span(k, k + 1);
            assert!(s >= 3 && s >= last && e <= packed.len() && s < e, "byte {k} from {s}..{e}");
            last = s;
        }
        // Detection names the lens from the header, and the lens says why it
        // cannot read what is not a stream.
        let auto = read(&packed, &parse("detect").expect("parses")).expect("reads");
        assert_eq!((auto.path.as_slice(), auto.detected.as_slice()), (&["lzw", "standard"][..], &["lzw"][..]));
        for (lens, says) in [
            ("xz", "xz: a stream header cut short at byte 0"),
            ("lzip", "lzip: no lzip magic at byte 0"),
            ("bzip2", "bzip2: no bzip2 header at byte 0"),
            ("zstd", "zstd: no Zstandard frame at byte 0"),
            ("lzw", "lzw: no compress magic at byte 0"),
        ] {
            let why = read(b"plain text", &parse(lens).expect("parses")).expect_err("no stream");
            assert_eq!(why, format!("no way through the lens expression reads this input: {says}").into());
        }
        assert!(read(b"plain text", &parse("brotli").expect("parses")).is_err());
    }

    #[test]
    fn what_is_not_a_lens_expression_is_refused_with_a_message() {
        for (src, says) in [
            ("", "needs a lens"),
            ("gzipped", "no lens named gzipped"),
            ("(base64", "not closed"),
            ("base64)", "closes no group"),
            ("?base64", "nothing before it to repeat"),
            ("base64 | text || standard", "two kinds of choice"),
            ("base64 && text", "not lens syntax"),
            ("standard{bits=16}", "the standard lens takes no {...} body; the lenses with one are "),
            ("base64{bits=16}", "samples, pixels, "),
            ("bmp{width=16}", "the bmp lens takes no {...} body"),
            ("samples{bits=16", "is not closed"),
            ("samples{=16}", "needs a key"),
            ("samples{bits=16;channels=2}", "not a body's syntax"),
            ("samples {bits=16}", "not lens syntax"),
        ] {
            let err = parse(src).expect_err(src);
            assert!(err.contains(says), "{src:?}: {err}");
        }
    }

    #[test]
    fn a_body_on_a_lens_is_read_as_its_keys() {
        let expr = parse("wav samples{bits=16, channels=2,little,rate=44100}").expect("parses");
        let super::Expr::Chain(items) = expr else { panic!("a chain") };
        let super::Expr::Lens(l, params) = &items[1] else { panic!("a lens") };
        assert_eq!(l.name, "samples");
        let shown: Vec<String> = params.iter().map(|(k, v)| format!("{k}={v}")).collect();
        assert_eq!(shown, ["bits=16", "channels=2", "little=", "rate=44100"]);
        assert_eq!(super::kind(&parse("samples{bits=8,channels=1}").expect("parses")), Some(Kind::Cut));
        let mut set = crate::ShapeSet::new();
        set.declare_text("lens pcm8 = samples{bits=8,channels=1,unsigned}\n").expect("declares");
        let reading = super::read_with(&[0u8, 128, 255, 128], &super::parse_with("pcm8", &set).expect("parses"), &set).expect("reads");
        assert_eq!(reading.path, ["samples"]);
        assert_eq!(reading.atoms().map(|atoms| atoms.len()), Some(4), "a position a sample");
        assert!(reading.binary);
        assert!(super::parse_with("pcm8{bits=16}", &set).expect_err("no body on a declared lens").contains("takes no {...} body"));
    }

    /// One round of what reading a gzip file through its lens costs over the
    /// file `TREX_GZIP_FIXTURE` names, for a runner that calls it once a
    /// round: the read through the `gzip` lens, which decodes the file, maps
    /// its bytes back to the file's and cuts them into tokens; the decode
    /// alone; and a copy of the decoded bytes as the control, in an order the
    /// round `TREX_ROUND` names rotates. Each arm prints its milliseconds.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_GZIP_FIXTURE and TREX_ROUND"]
    fn where_a_gzip_lens_spends_its_time() {
        let path = std::env::var("TREX_GZIP_FIXTURE").expect("TREX_GZIP_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let data = std::fs::read(&path).expect("the fixture reads");
        let lens = parse("gzip").expect("parses");
        let made = crate::inflate::gunzip(&data).expect("decodes");
        assert!(read(&data, &lens).expect("reads").bytes == made.bytes[..], "the lens's bytes are the decoder's");
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 3] = [
            ("lens", Box::new(|| drop(std::hint::black_box(read(&data, &lens).expect("reads"))))),
            ("gunzip", Box::new(|| drop(std::hint::black_box(crate::inflate::gunzip(&data).expect("decodes"))))),
            ("copy", Box::new(|| drop(std::hint::black_box(made.bytes.to_vec())))),
        ];
        for k in 0..arms.len() {
            let (label, arm) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            arm();
            println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// One round of what a reading through a cut lens and the matches over
    /// it cost, for a runner that calls it once a round: the file
    /// `TREX_READ_FIXTURE` names, or its member `TREX_READ_MEMBER` names where
    /// the file is a database, read through the lens `TREX_READ_LENS` names;
    /// the scan of the pattern `TREX_READ_PATTERN` names over that reading;
    /// the registers of its matches, as a listing reads them; and a copy of
    /// the bytes read as the control, in an order the round `TREX_ROUND`
    /// names rotates. Each arm prints its milliseconds.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_READ_FIXTURE, TREX_READ_LENS, TREX_READ_PATTERN and TREX_ROUND"]
    fn where_a_cut_lens_spends_its_time() {
        let setting = |name: &str| match std::env::var(name) {
            Ok(value) => value,
            Err(e) => panic!("{name}: {e}"),
        };
        let round: usize = setting("TREX_ROUND").parse().expect("TREX_ROUND is a count");
        let file = std::fs::read(setting("TREX_READ_FIXTURE")).expect("the fixture reads");
        let data = match std::env::var("TREX_READ_MEMBER") {
            Ok(member) => crate::sqlite::members(&file).expect("the database opens").members.into_iter().find(|m| m.path == member).expect("TREX_READ_MEMBER names a member").bytes.to_vec(),
            Err(std::env::VarError::NotPresent) => file,
            Err(e) => panic!("TREX_READ_MEMBER: {e}"),
        };
        let lens = parse(&setting("TREX_READ_LENS")).expect("the lens parses");
        let pattern = crate::parse(&setting("TREX_READ_PATTERN")).expect("the pattern parses");
        let reading = read(&data, &lens).expect("reads");
        let spans = crate::engine::scan_reading(&pattern, &reading).expect("scans");
        assert!(!spans.is_empty(), "the pattern matches over the reading");
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 4] = [
            ("read", Box::new(|| drop(std::hint::black_box(read(&data, &lens).expect("reads"))))),
            ("scan", Box::new(|| drop(std::hint::black_box(crate::engine::scan_reading(&pattern, &reading).expect("scans"))))),
            ("registers", Box::new(|| drop(std::hint::black_box(crate::engine::captures_reading(&pattern, &reading, &spans).expect("captures"))))),
            ("copy", Box::new(|| drop(std::hint::black_box(data.clone())))),
        ];
        for k in 0..arms.len() {
            let (label, arm) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            arm();
            println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }
}

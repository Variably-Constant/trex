//! PRONOM's signature table: the formats the National Archives' registry
//! names by their bytes, read under TREX's own detectors.
//!
//! PRONOM publishes two files DROID reads: the signature file, which names
//! every format it knows (its PUID, name, version, MIME type and extensions)
//! and gives the byte sequences that identify it, and the container
//! signature file, which identifies the ZIP and OLE2 formats by the files
//! inside them. tools/pronom_table.py compiles both into the three tables
//! this module embeds from `src/pronom`: `formats.tsv`, `signatures.tsv`
//! and `containers.tsv`, whose first lines name the versions they came from.
//! `tools/pronom_table.py --fetch` writes them again from the newest files.
//!
//! A byte sequence is written in PRONOM's own syntax: hex bytes, `??` for
//! any byte, `{n}`, `{n-m}` and `{n-*}` for a gap of n, n to m, or n or more
//! bytes, `[xx:yy]` for a byte in a range (`[xxxx:yyyy]` two bytes read as
//! one number), `[!xx]` for anything but, `[&xx]` for a byte with every bit
//! of a mask set, and `(aa|bb)` for alternatives. It is anchored at the
//! start of the input (`BOF`), at its end (`EOF`) or nowhere (`VAR`). A
//! signature holds one or more sequences, all of which must match; a format
//! holds one or more signatures, any of which names it. Where two formats
//! match and the registry gives one priority over the other, the other is
//! dropped, as DROID drops it. Matching follows the signature file's own
//! offsets, which DROID reads, where they differ from the registry's text.
//!
//! A format TREX also reads itself (a PNG, a WAV) adds the registry's PUID,
//! name, version and MIME type to that detector's type; a format only PRONOM
//! names becomes a type of its own at the `signature` strength, named by its
//! first extension (through the names TREX gives the formats it reads, so a
//! `jpg` is `jpeg`) or by its PUID where it has none, in the category
//! PRONOM's format type maps to (a Word Processor format is a document, an
//! Image (Raster) an image), then its MIME type's top level, then `data`.
//!
//! The tables are Crown copyright, licensed under the Open Government
//! Licence v3.0.

use std::collections::{HashMap, HashSet};
use crate::set_once::SetOnce;

use crate::detect::{Category, DetectedType, Field, Strength};

const FORMATS: &str = include_str!("pronom/formats.tsv");
const SIGNATURES: &str = include_str!("pronom/signatures.tsv");
const CONTAINERS: &str = include_str!("pronom/containers.tsv");

/// Where a byte sequence is anchored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// At the start of the input, after the gap it opens with.
    Start,
    /// At the end of the input, before the gap it ends with.
    End,
    /// Anywhere in the input.
    Anywhere,
}

impl Anchor {
    fn parse(label: &str) -> Result<Anchor, String> {
        match label {
            "BOF" => Ok(Anchor::Start),
            "EOF" => Ok(Anchor::End),
            "VAR" => Ok(Anchor::Anywhere),
            other => Err(format!("{other:?} is no anchor; BOF, EOF and VAR are")),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Anchor::Start => "the start",
            Anchor::End => "the end",
            Anchor::Anywhere => "anywhere",
        }
    }
}

/// What one or more bytes at a position must be.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Unit {
    /// One byte, this one.
    Byte(u8),
    /// One byte, any.
    Any,
    /// As many bytes as the bounds hold, read as one big-endian number
    /// between them.
    Range(Vec<u8>, Vec<u8>),
    /// The same bytes outside the bounds.
    NotRange(Vec<u8>, Vec<u8>),
    /// One byte with every bit of the mask set.
    Mask(u8),
    /// One byte with some bit of the mask clear.
    NotMask(u8),
}

impl Unit {
    fn len(&self) -> usize {
        match self {
            Unit::Byte(_) | Unit::Any | Unit::Mask(_) | Unit::NotMask(_) => 1,
            Unit::Range(low, _) | Unit::NotRange(low, _) => low.len(),
        }
    }

    fn holds(&self, bytes: &[u8]) -> bool {
        match self {
            Unit::Byte(b) => bytes.first() == Some(b),
            Unit::Any => !bytes.is_empty(),
            Unit::Range(low, high) => bytes.len() >= low.len() && &bytes[..low.len()] >= low.as_slice() && &bytes[..low.len()] <= high.as_slice(),
            Unit::NotRange(low, high) => bytes.len() >= low.len() && (&bytes[..low.len()] < low.as_slice() || &bytes[..low.len()] > high.as_slice()),
            Unit::Mask(mask) => bytes.first().is_some_and(|b| b & mask == *mask),
            Unit::NotMask(mask) => bytes.first().is_some_and(|b| b & mask != *mask),
        }
    }
}

/// One piece of a sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Piece {
    /// Bytes in order, each unit one after the other.
    Units(Vec<Unit>),
    /// A gap of `min` to `max` bytes, `max` absent for any number.
    Gap { min: usize, max: Option<usize> },
    /// One of several runs of units.
    Alternatives(Vec<Vec<Unit>>),
}

/// One byte sequence of a signature.
#[derive(Clone, Debug)]
pub struct Sequence {
    pub anchor: Anchor,
    /// The sequence as the table spells it.
    pub spelling: &'static str,
    pieces: Vec<Piece>,
    /// What a sequence anchored at the end or anywhere is looked for by, and
    /// nothing for one anchored at the start.
    lead: Lead,
    /// For a byte signature's sequence looked for by a literal in the whole
    /// input: the number the table gives that literal among the distinct ones
    /// such sequences are looked for by.
    number: Option<u32>,
}

/// What a sequence anchored at the end or anywhere is looked for by.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Lead {
    /// Literal bytes every match of the sequence has, none where it has none
    /// near its start, and every place is tried.
    literal: Vec<u8>,
    /// The least and the most bytes between the start of the sequence's first
    /// fixed piece and the literal.
    low: usize,
    high: usize,
    /// How far in the sequence can start: a leading gap only says this.
    least: usize,
    /// The most bytes the sequence takes from its first fixed piece on, none
    /// where one of its gaps is unbounded.
    most: Option<usize>,
}

/// A literal at least this long is looked for; a shorter one occurs so often,
/// as the `0` a DXF file's sequences open with does, that a longer one near it
/// is looked for where there is one.
const LITERAL_ENOUGH: usize = 4;

/// The most places one occurrence of a literal can put a sequence's start at,
/// less one.
const LITERAL_SPREAD: usize = 8;

impl Lead {
    /// What `pieces` are looked for by: the first literal of
    /// [`LITERAL_ENOUGH`] bytes or more before any unbounded gap whose place
    /// differs by at most [`LITERAL_SPREAD`] bytes from the start, else the
    /// longest such literal.
    fn of(pieces: &[Piece]) -> Lead {
        let (first, least) = match pieces.first() {
            Some(Piece::Gap { min, .. }) => (1, *min),
            Some(Piece::Units(_) | Piece::Alternatives(_)) | None => (0, 0),
        };
        let mut lead = Lead { least, ..Lead::default() };
        // The least and the most bytes before the piece, none of the most
        // past an unbounded gap.
        let (mut low, mut high) = (0, Some(0));
        for piece in &pieces[first..] {
            match piece {
                Piece::Units(units) => {
                    let mut into = 0;
                    for run in units.chunk_by(|a, b| matches!((a, b), (Unit::Byte(_), Unit::Byte(_)))) {
                        let literal = leading_bytes(run);
                        if let Some(most) = high
                            && most - low <= LITERAL_SPREAD
                            && lead.literal.len() < LITERAL_ENOUGH
                            && literal.len() > lead.literal.len()
                        {
                            lead = Lead { literal, low: low + into, high: most + into, ..lead };
                        }
                        into += run.iter().map(Unit::len).sum::<usize>();
                    }
                    (low, high) = (low + into, high.map(|most| most + into));
                }
                Piece::Alternatives(alternatives) => {
                    let lens = || alternatives.iter().map(|units| units.iter().map(Unit::len).sum::<usize>());
                    let short = lens().min().expect("alternatives are one run or more");
                    let long = lens().max().expect("alternatives are one run or more");
                    (low, high) = (low + short, high.map(|most| most + long));
                }
                Piece::Gap { min, max } => {
                    (low, high) = (low + min, high.zip(*max).map(|(most, gap)| most + gap));
                }
            }
        }
        Lead { most: high, ..lead }
    }

    /// The places the sequence can start at where its literal occurs at
    /// `found`, ascending.
    fn starts(&self, found: impl Iterator<Item = usize>) -> Vec<usize> {
        let mut starts: Vec<usize> = found.flat_map(|at| (self.low..=self.high).filter_map(move |before| at.checked_sub(before))).filter(|&start| start >= self.least).collect();
        if self.low < self.high {
            starts.sort_unstable();
            starts.dedup();
        }
        starts
    }
}

/// One internal signature: every sequence of it must match.
#[derive(Clone, Debug)]
pub struct Signature {
    pub id: &'static str,
    pub sequences: Vec<Sequence>,
}

/// One format the registry names.
#[derive(Clone, Debug)]
pub struct Format {
    /// The registry's identifier, `fmt/40`.
    pub puid: &'static str,
    /// TREX's type for it, its first extension through TREX's own names, or
    /// its PUID with a hyphen where it has no extension.
    pub name: &'static str,
    pub category: Category,
    /// The registry's name for it, `Microsoft Word Document`.
    pub what: &'static str,
    pub version: &'static str,
    pub mime: &'static str,
    pub extensions: Vec<&'static str>,
    /// The ids of the signatures that name it, any one of them.
    pub signatures: Vec<&'static str>,
    /// The PUIDs of the formats this one is taken over when both match.
    pub priority_over: Vec<&'static str>,
    /// The registry's format type, `Word Processor`.
    pub format_type: &'static str,
}

/// The bytes an input a signature matches opens with, up to four of them: the
/// literal its first sequence anchored at the start opens with, where it has
/// one and no gap comes before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Opening {
    /// The bytes, the first the lowest, and zeros after them.
    bytes: u32,
    /// The bits of `bytes` the literal gives.
    given: u32,
}

impl Opening {
    /// What `signature` needs an input to open with.
    fn of(signature: &Signature) -> Opening {
        let opens = signature.sequences.iter().filter(|s| s.anchor == Anchor::Start).find_map(|s| match s.pieces.first() {
            Some(Piece::Units(units)) => Some(units),
            Some(Piece::Gap { .. } | Piece::Alternatives(_)) | None => None,
        });
        let mut opening = Opening::default();
        for (at, unit) in opens.into_iter().flatten().take(4).enumerate() {
            let Unit::Byte(b) = unit else { break };
            opening.bytes |= u32::from(*b) << (8 * at);
            opening.given |= 0xFF << (8 * at);
        }
        opening
    }

    /// The first four bytes of `input`, the first the lowest, zeros past its
    /// end.
    fn head(input: &[u8]) -> u32 {
        input.iter().take(4).enumerate().map(|(at, &b)| u32::from(b) << (8 * at)).sum()
    }

    /// Whether an input whose [`Opening::head`] is `head` can open with the
    /// bytes: one that does always can.
    fn can_open(self, head: u32) -> bool {
        head & self.given == self.bytes
    }
}

/// The kind of container a container signature looks inside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContainerKind {
    Zip,
    Ole2,
}

/// A container signature: every file it names must be a member of the
/// container, holding every signature given for it.
#[derive(Clone, Debug)]
pub struct ContainerSignature {
    pub id: &'static str,
    pub kind: ContainerKind,
    pub puids: Vec<&'static str>,
    pub description: &'static str,
    pub files: Vec<(&'static str, Vec<&'static str>)>,
}

/// The whole table.
#[derive(Debug)]
pub struct Table {
    pub formats: Vec<Format>,
    by_puid: HashMap<&'static str, usize>,
    /// The byte signatures, in the order of their ids.
    signatures: Vec<Signature>,
    /// The places in `signatures` of each format's signatures, in the order of
    /// `formats`.
    signatures_of: Vec<Vec<usize>>,
    /// The bytes an input each signature matches opens with, in the order of
    /// `signatures`.
    openings: Vec<Opening>,
    /// How many distinct literals the byte signatures' sequences are looked
    /// for by in the whole input. A reading searches for each at most once,
    /// when a sequence first needs it: 36 signatures open with a sequence
    /// anchored at the end or anywhere, which every reading reaches, and the
    /// rest follow a sequence anchored at the start, which seldom matches.
    literals: usize,
    pub containers: Vec<ContainerSignature>,
    container_signatures: HashMap<&'static str, Signature>,
    /// The formats whose files are opened for the container signatures of
    /// each kind: the ZIP archive for the ZIP ones, the Compound File for
    /// the OLE2 ones. A container signature that matches names the file
    /// over the container format it opened.
    pub triggers: Vec<(ContainerKind, &'static str)>,
    /// The signature file version the table came from, as its header says.
    pub version: String,
}

/// A run of input bytes a signature's fixed piece matched, as `start..end`.
pub type Run = (usize, usize);

/// One format a reading matched, with the readings that name it.
#[derive(Clone, Debug)]
pub struct Hit<'t> {
    pub format: &'t Format,
    pub evidence: Vec<String>,
    /// Whether the format was named by a container signature, whose member
    /// files agree with it, rather than by a byte signature alone.
    pub confirmed: bool,
    /// The kind of container whose signature confirmed the format, where
    /// one did.
    pub container: Option<ContainerKind>,
    /// How many member files the container signature checked; a format
    /// whose signature checked more of the file comes before one whose
    /// signature checked less, an Android package before the Java archive
    /// it also is.
    pub members: usize,
    /// The runs of input bytes the byte signature's fixed pieces matched,
    /// as `start..end` pairs in no order; empty for a format a container
    /// signature named.
    pub runs: Vec<Run>,
}

/// A type the registry names an input, with the names of the types TREX
/// reads itself that the registry gives this format priority over: a Word
/// document over the ZIP archive it is packed as.
#[derive(Clone, Debug)]
pub struct Named {
    pub kind: DetectedType,
    pub over: Vec<&'static str>,
    /// The runs of input bytes the byte signature's fixed pieces matched,
    /// for reading what the input holds besides them.
    pub runs: Vec<Run>,
}

/// What a reading of an input through the table found: the formats, after
/// the registry's priorities, and the notes on what could not be read, a
/// ZIP archive that did not open for its container signatures.
#[derive(Clone, Debug, Default)]
pub struct Identified<'t> {
    pub hits: Vec<Hit<'t>>,
    pub notes: Vec<String>,
}

static TABLE: SetOnce<Table> = SetOnce::new();

/// The table TREX ships.
pub fn table() -> &'static Table {
    TABLE.get_or_build(|| Table::parse(FORMATS, SIGNATURES, CONTAINERS).expect("the embedded PRONOM table parses"))
}

/// The types PRONOM names `input`: one a format whose signature matches,
/// after the registry's priorities, at the `signature` strength, or at
/// `confirmed` where a container signature's member files agree, with the
/// PUID, name, version and MIME type as fields; and the notes on what could
/// not be read.
#[must_use]
pub fn types(input: &[u8]) -> (Vec<Named>, Vec<String>) {
    let t = table();
    let found = identify(t, input);
    let named = found
        .hits
        .iter()
        .map(|hit| {
            let mut over: Vec<&'static str> = hit.format.priority_over.iter().filter_map(|p| t.format(p)).map(|f| f.name).collect();
            if let Some(kind) = hit.container {
                over.extend(t.triggers.iter().filter(|(k, _)| *k == kind).filter_map(|(_, p)| t.format(p)).map(|f| f.name));
            }
            over.sort_unstable();
            over.dedup();
            Named { kind: detected(hit), over, runs: hit.runs.clone() }
        })
        .collect();
    (named, found.notes)
}

/// A hit as a detected type.
fn detected(hit: &Hit<'_>) -> DetectedType {
    let f = hit.format;
    let mut fields = vec![Field::text("puid", f.puid), Field::text("name", f.what)];
    if !f.version.is_empty() {
        fields.push(Field::text("version", f.version));
    }
    if !f.mime.is_empty() {
        fields.push(Field::text("mime", f.mime));
    }
    DetectedType {
        name: f.name,
        what: f.what,
        category: f.category,
        strength: if hit.confirmed { Strength::Confirmed } else { Strength::Signature },
        fields,
        evidence: hit.evidence.clone(),
        lens: None,
        inner: None,
    }
}

/// Every format of `table` whose signature matches `input`, with the
/// container signatures where `input` is a ZIP archive or a Compound File,
/// after the registry's priorities, in the table's order.
#[must_use]
pub fn identify<'t>(table: &'t Table, input: &[u8]) -> Identified<'t> {
    let mut hits: Vec<Hit<'t>> = Vec::new();
    let mut notes = Vec::new();
    // Where each literal the byte signatures' sequences are looked for by
    // occurs, searched for when a sequence first needs it.
    let mut places: Vec<Option<Vec<usize>>> = vec![None; table.literals];
    let head = Opening::head(input);
    for (format, of_format) in table.formats.iter().zip(&table.signatures_of) {
        // Every signature of the format that matches names it, so the bytes
        // any of them took are the format's own.
        let mut evidence = Vec::new();
        let mut runs = Vec::new();
        for &at in of_format {
            if table.openings[at].can_open(head)
                && let Some((found, matched)) = signature_matches(&table.signatures[at], input, Some(&mut places))
            {
                evidence.extend(found);
                runs.extend(matched);
            }
        }
        if !evidence.is_empty() {
            hits.push(Hit { format, evidence, confirmed: false, container: None, members: 0, runs });
        }
    }
    // The container signatures read the members of a ZIP archive or of a
    // Compound File.
    let container = if crate::archive::is_zip(input) {
        Some((ContainerKind::Zip, "ZIP archive", crate::archive::zip(input)))
    } else if crate::cfb::is_cfb(input) {
        Some((ContainerKind::Ole2, "Compound File", crate::cfb::members(input)))
    } else {
        None
    };
    if let Some((kind, what, opened)) = container {
        match opened {
            Ok(opened) => {
                let members: Vec<(&str, &[u8])> = opened.members.iter().map(|m| (m.path.as_str(), m.bytes.as_slice())).collect();
                let mut named_by_members = false;
                for (format, evidence, checked) in table.container_hits(kind, &members) {
                    named_by_members = true;
                    // A format a byte signature already named is confirmed
                    // by its members, so the one hit carries both readings.
                    match hits.iter_mut().find(|h| h.format.puid == format.puid) {
                        Some(hit) => {
                            hit.confirmed = true;
                            hit.container = Some(kind);
                            hit.members = checked;
                            hit.evidence.extend(evidence);
                        }
                        None => hits.push(Hit { format, evidence, confirmed: true, container: Some(kind), members: checked, runs: Vec::new() }),
                    }
                }
                // A format the members name is the file; the container it is
                // packed as is no longer listed beside it, as DROID leaves it
                // out.
                if named_by_members {
                    hits.retain(|h| !table.triggers.iter().any(|(k, p)| *k == kind && *p == h.format.puid));
                }
                notes.extend(opened.errors.into_iter().map(|e| format!("a member the container signatures could not read: {e}")));
            }
            Err(why) => notes.push(format!("the {what} did not open for the container signatures: {why}")),
        }
    }
    hits.sort_by_key(|h| (std::cmp::Reverse(h.confirmed), std::cmp::Reverse(h.members)));
    Identified { hits: table.by_priority(hits), notes }
}

/// The evidence a signature gives where every one of its sequences matches
/// `input`, with the runs of bytes their fixed pieces matched; `None` where
/// one does not. `places` holds where each of the table's literals occurs in
/// `input` once searched for, given where the signature is one of the table's
/// byte signatures.
fn signature_matches(signature: &Signature, input: &[u8], mut places: Option<&mut [Option<Vec<usize>>]>) -> Option<(Vec<String>, Vec<Run>)> {
    let mut evidence = Vec::with_capacity(signature.sequences.len());
    let mut runs = Vec::new();
    for sequence in &signature.sequences {
        let (at, matched) = sequence.covering_among(input, places.as_deref_mut())?;
        evidence.push(format!("PRONOM signature {} at {at}, anchored at {}", signature.id, sequence.anchor.label()));
        runs.extend(matched);
    }
    Some((evidence, runs))
}

/// Whether every byte of `input` outside `runs` is zero: an input that holds
/// a signature's bytes and nothing else.
#[must_use]
pub fn bare(input: &[u8], runs: &[Run]) -> bool {
    let mut sorted = runs.to_vec();
    sorted.sort_unstable();
    let mut at = 0;
    for (start, end) in sorted {
        if start > at && input[at..start].iter().any(|&b| b != 0) {
            return false;
        }
        at = at.max(end);
    }
    input[at.min(input.len())..].iter().all(|&b| b == 0)
}

impl Table {
    /// The table the three TSV texts hold.
    ///
    /// # Errors
    ///
    /// A message naming the line that does not read.
    pub fn parse(formats: &'static str, signatures: &'static str, containers: &'static str) -> Result<Table, String> {
        let mut version = String::new();
        for line in formats.lines() {
            if let Some(rest) = line.strip_prefix("# Source: ")
                && let Some((_, after)) = rest.split_once("(version ")
                && let Some((v, _)) = after.split_once(',')
            {
                version = v.to_string();
            }
        }
        let mut found_signatures: HashMap<&'static str, Signature> = HashMap::new();
        for (number, line) in signatures.lines().enumerate() {
            if line.starts_with('#') || line.is_empty() {
                continue;
            }
            let mut parts = line.split('\t');
            let (Some(id), Some(anchor), Some(spelling)) = (parts.next(), parts.next(), parts.next()) else {
                return Err(format!("signatures.tsv line {}: three columns are needed", number + 1));
            };
            let sequence = Sequence::compile(Anchor::parse(anchor)?, spelling).map_err(|e| format!("signatures.tsv line {}: {e}", number + 1))?;
            found_signatures.entry(id).or_insert_with(|| Signature { id, sequences: Vec::new() }).sequences.push(sequence);
        }
        // Every distinct literal a sequence is looked for by in the whole
        // input, numbered in the signatures' id order.
        let mut numbered: Vec<Signature> = found_signatures.into_values().collect();
        numbered.sort_unstable_by_key(|s| s.id);
        let mut number_of: HashMap<Vec<u8>, u32> = HashMap::new();
        for sequence in numbered.iter_mut().flat_map(|s| &mut s.sequences).filter(|s| s.over_the_whole() && !s.lead.literal.is_empty()) {
            let next = u32::try_from(number_of.len()).expect("fewer than 2^32 literals");
            sequence.number = Some(*number_of.entry(sequence.lead.literal.clone()).or_insert(next));
        }
        let literals = number_of.len();
        let place_of: HashMap<&'static str, usize> = numbered.iter().enumerate().map(|(at, s)| (s.id, at)).collect();
        let mut found_formats: Vec<Format> = Vec::new();
        let mut by_puid = HashMap::new();
        for (number, line) in formats.lines().enumerate() {
            if line.starts_with('#') || line.is_empty() {
                continue;
            }
            let columns: Vec<&'static str> = line.split('\t').collect();
            let [puid, name, category, what, fversion, mime, extensions, sig_ids, over, format_type] = columns[..] else {
                return Err(format!("formats.tsv line {}: ten columns are needed, {} read", number + 1, columns.len()));
            };
            let category = category_of(category).map_err(|e| format!("formats.tsv line {}: {e}", number + 1))?;
            by_puid.insert(puid, found_formats.len());
            found_formats.push(Format {
                puid,
                name,
                category,
                what,
                version: fversion,
                mime,
                extensions: listed(extensions),
                signatures: listed(sig_ids),
                priority_over: listed(over),
                format_type,
            });
        }
        let mut found_containers: Vec<ContainerSignature> = Vec::new();
        let mut container_signatures: HashMap<&'static str, Signature> = HashMap::new();
        let mut triggers: Vec<(ContainerKind, &'static str)> = Vec::new();
        for (number, line) in containers.lines().enumerate() {
            if line.starts_with('#') || line.is_empty() {
                continue;
            }
            let columns: Vec<&'static str> = line.split('\t').collect();
            match columns[..] {
                ["container", id, kind, puids, description] => {
                    let kind = match kind {
                        "ZIP" => ContainerKind::Zip,
                        "OLE2" => ContainerKind::Ole2,
                        other => return Err(format!("containers.tsv line {}: {other:?} is no container kind", number + 1)),
                    };
                    found_containers.push(ContainerSignature { id, kind, puids: listed(puids), description, files: Vec::new() });
                }
                ["file", id, path, sig_ids] => {
                    let Some(container) = found_containers.iter_mut().rev().find(|c| c.id == id) else {
                        return Err(format!("containers.tsv line {}: file of a container {id} not listed before it", number + 1));
                    };
                    container.files.push((path, listed(sig_ids)));
                }
                ["signature", id, anchor, spelling] => {
                    let sequence = Sequence::compile(Anchor::parse(anchor)?, spelling).map_err(|e| format!("containers.tsv line {}: {e}", number + 1))?;
                    container_signatures.entry(id).or_insert_with(|| Signature { id, sequences: Vec::new() }).sequences.push(sequence);
                }
                ["trigger", kind, puid] => {
                    let kind = match kind {
                        "ZIP" => ContainerKind::Zip,
                        "OLE2" => ContainerKind::Ole2,
                        other => return Err(format!("containers.tsv line {}: {other:?} is no container kind", number + 1)),
                    };
                    triggers.push((kind, puid));
                }
                _ => return Err(format!("containers.tsv line {}: {line:?} is no container, file, signature or trigger line", number + 1)),
            }
        }
        let signatures_of = found_formats.iter().map(|f| f.signatures.iter().filter_map(|id| place_of.get(id).copied()).collect()).collect();
        Ok(Table {
            formats: found_formats,
            by_puid,
            signatures_of,
            openings: numbered.iter().map(Opening::of).collect(),
            signatures: numbered,
            literals,
            containers: found_containers,
            container_signatures,
            triggers,
            version,
        })
    }

    /// The format of `puid`, where the table names it.
    #[must_use]
    pub fn format(&self, puid: &str) -> Option<&Format> {
        self.by_puid.get(puid).map(|&i| &self.formats[i])
    }

    /// How many signatures the table holds.
    #[must_use]
    pub fn signature_count(&self) -> usize {
        self.signatures.len()
    }

    /// The formats the container signatures of `kind` name over `members`,
    /// each a path and its bytes, with the evidence and how many member
    /// files the signature checked.
    #[must_use]
    pub fn container_hits(&self, kind: ContainerKind, members: &[(&str, &[u8])]) -> Vec<(&Format, Vec<String>, usize)> {
        let mut out = Vec::new();
        for container in self.containers.iter().filter(|c| c.kind == kind) {
            let mut evidence = vec![format!("PRONOM container signature {}, {}", container.id, container.description)];
            let mut all = true;
            for (path, sig_ids) in &container.files {
                let Some((_, bytes)) = members.iter().find(|(p, _)| p == path) else {
                    all = false;
                    break;
                };
                evidence.push(format!("the member {path}"));
                for id in sig_ids {
                    let Some(signature) = self.container_signatures.get(id) else {
                        all = false;
                        break;
                    };
                    match signature_matches(signature, bytes, None) {
                        Some((found, _)) => evidence.extend(found.into_iter().map(|e| format!("{e} in {path}"))),
                        None => {
                            all = false;
                            break;
                        }
                    }
                }
                if !all {
                    break;
                }
            }
            if !all {
                continue;
            }
            for puid in &container.puids {
                if let Some(format) = self.format(puid) {
                    out.push((format, evidence.clone(), container.files.len()));
                }
            }
        }
        out
    }

    /// `hits` without every format another hit has priority over.
    fn by_priority<'t>(&self, hits: Vec<Hit<'t>>) -> Vec<Hit<'t>> {
        let mut taken: HashSet<&str> = HashSet::new();
        for hit in &hits {
            taken.extend(hit.format.priority_over.iter().copied());
        }
        hits.into_iter().filter(|h| !taken.contains(h.format.puid)).collect()
    }
}

/// A comma-separated column as its items, none for an empty column.
fn listed(column: &'static str) -> Vec<&'static str> {
    if column.is_empty() { Vec::new() } else { column.split(',').collect() }
}

/// The category a table label names.
fn category_of(label: &str) -> Result<Category, String> {
    Ok(match label {
        "text" => Category::Text,
        "audio" => Category::Audio,
        "music" => Category::Music,
        "image" => Category::Image,
        "video" => Category::Video,
        "model" => Category::Model,
        "code" => Category::Code,
        "executable" => Category::Executable,
        "document" => Category::Document,
        "database" => Category::Database,
        "archive" => Category::Archive,
        "compressed" => Category::Compressed,
        "encoded" => Category::Encoded,
        "random" => Category::Random,
        "font" => Category::Font,
        "data" => Category::Data,
        other => return Err(format!("{other:?} is no category")),
    })
}

impl Sequence {
    /// `spelling` compiled under `anchor`.
    fn compile(anchor: Anchor, spelling: &'static str) -> Result<Sequence, String> {
        let pieces = parse_pieces(spelling)?;
        if pieces.is_empty() {
            return Err("an empty sequence".to_string());
        }
        let lead = if anchor == Anchor::Start { Lead::default() } else { Lead::of(&pieces) };
        Ok(Sequence { anchor, spelling, pieces, lead, number: None })
    }

    /// Whether the sequence is looked for over the whole input: anchored
    /// anywhere, or at the end with an unbounded gap. One anchored at the
    /// start is at the start, and one at the end whose gaps are all bounded is
    /// in the bytes it can take before the end.
    fn over_the_whole(&self) -> bool {
        match self.anchor {
            Anchor::Start => false,
            Anchor::End => self.lead.most.is_none(),
            Anchor::Anywhere => true,
        }
    }

    /// Where the sequence matches `input`: the position its first piece
    /// matches at, or `None`.
    #[must_use]
    pub fn find(&self, input: &[u8]) -> Option<usize> {
        self.covering(input).map(|(at, _)| at)
    }

    /// Where the sequence matches `input`, with the runs of bytes its fixed
    /// pieces matched there as `start..end` pairs, in no order.
    #[must_use]
    pub fn covering(&self, input: &[u8]) -> Option<(usize, Vec<Run>)> {
        self.covering_among(input, None)
    }

    /// [`Sequence::covering`], where the sequence's literal occurs taken from
    /// `places` for a sequence the table numbered, and searched for and kept
    /// there the first time a sequence needs it.
    fn covering_among(&self, input: &[u8], places: Option<&mut [Option<Vec<usize>>]>) -> Option<(usize, Vec<Run>)> {
        // A sequence anchored at the end or anywhere that opens with a gap
        // starts at a candidate past the gap, so the match begins at the
        // piece after it.
        let first = usize::from(self.anchor != Anchor::Start && matches!(self.pieces.first(), Some(Piece::Gap { .. })));
        let gap = self.pieces.iter().skip(first).position(|p| matches!(p, Piece::Gap { .. })).map_or(self.pieces.len(), |at| first + at);
        let mut search = Search { pieces: &self.pieces, gap, input, anchor: self.anchor, failed: HashSet::default(), runs: Vec::new() };
        let at = match self.anchor {
            Anchor::Start => search.from(0, 0).map(|_| 0),
            Anchor::End | Anchor::Anywhere => {
                let mut starts = match (places, self.number) {
                    (Some(places), Some(number)) => {
                        let places = places[number as usize].get_or_insert_with(|| crate::byte_simd::find_all(input, &self.lead.literal));
                        self.lead.starts(places.iter().copied())
                    }
                    (Some(_) | None, Some(_) | None) => self.starts(input),
                };
                // A sequence anchored at the end ends at the end of the
                // input, so its start is tried from the last candidate back.
                if self.anchor == Anchor::End {
                    starts.reverse();
                }
                starts.into_iter().find(|&start| search.from(first, start).is_some())
            }
        }?;
        Some((at, search.runs))
    }

    /// Where the sequence's first fixed piece can start: where an occurrence
    /// of its literal puts it, or every position where it has none, and for a
    /// sequence anchored at the end whose gaps are all bounded, in the bytes it
    /// can take before the end.
    fn starts(&self, input: &[u8]) -> Vec<usize> {
        let from = match (self.anchor, self.lead.most) {
            (Anchor::End, Some(most)) => input.len().saturating_sub(most),
            (Anchor::End, None) | (Anchor::Start | Anchor::Anywhere, _) => 0,
        };
        if self.lead.literal.is_empty() {
            return (self.lead.least.max(from)..=input.len()).collect();
        }
        self.lead.starts(crate::byte_simd::find_all(&input[from..], &self.lead.literal).into_iter().map(|at| from + at))
    }
}

/// The literal bytes a run of units opens with.
fn leading_bytes(units: &[Unit]) -> Vec<u8> {
    units
        .iter()
        .map_while(|u| match u {
            Unit::Byte(b) => Some(*b),
            _ => None,
        })
        .collect()
}

/// Whether `units` match `input` at `pos`, and where they end.
fn match_units(units: &[Unit], input: &[u8], pos: usize) -> Option<usize> {
    let mut at = pos;
    for unit in units {
        let bytes = input.get(at..)?;
        if !unit.holds(bytes) {
            return None;
        }
        at += unit.len();
    }
    Some(at)
}

/// One search of a sequence over an input, remembering the piece and
/// position pairs past its first gap that led nowhere, so no pair a gap leads
/// to from many places is walked twice, and the runs of bytes the fixed pieces
/// matched on the way that succeeded.
struct Search<'a> {
    pieces: &'a [Piece],
    /// The first gap among the pieces it walks, or their end.
    gap: usize,
    input: &'a [u8],
    anchor: Anchor,
    failed: HashSet<(usize, usize), crate::fxhash::FxFinalBuild>,
    runs: Vec<Run>,
}

impl Search<'_> {
    /// Where the pieces from `i` on match starting at `pos`: the position
    /// after the last, or `None`.
    fn from(&mut self, i: usize, pos: usize) -> Option<usize> {
        let len = self.input.len();
        if i == self.pieces.len() {
            return match self.anchor {
                Anchor::End => (pos == len).then_some(pos),
                Anchor::Start | Anchor::Anywhere => Some(pos),
            };
        }
        let remembered = i > self.gap;
        if remembered && self.failed.contains(&(i, pos)) {
            return None;
        }
        // A fixed piece's run is recorded once the pieces after it match,
        // so only the way that succeeded leaves runs.
        let found = match &self.pieces[i] {
            Piece::Units(units) => match_units(units, self.input, pos).and_then(|end| {
                let done = self.from(i + 1, end)?;
                self.runs.push((pos, end));
                Some(done)
            }),
            Piece::Alternatives(alternatives) => {
                let mut out = None;
                for units in alternatives {
                    if let Some(end) = match_units(units, self.input, pos)
                        && let Some(done) = self.from(i + 1, end)
                    {
                        self.runs.push((pos, end));
                        out = Some(done);
                        break;
                    }
                }
                out
            }
            Piece::Gap { min, max } => {
                let low = pos + min;
                if low > len {
                    None
                } else {
                    let high = max.map_or(len, |m| (pos + m).min(len));
                    if i + 1 == self.pieces.len() {
                        // A gap that ends the sequence: at the end of the
                        // input it must reach the end exactly, elsewhere it
                        // needs its room and no more.
                        match self.anchor {
                            Anchor::End => (len >= low && len <= high).then_some(len),
                            Anchor::Start | Anchor::Anywhere => Some(low),
                        }
                    } else {
                        self.after_gap(i + 1, low, high)
                    }
                }
            }
        };
        if found.is_none() && remembered {
            self.failed.insert((i, pos));
        }
        found
    }

    /// The pieces from `i` on, starting somewhere in `low..=high`: at each
    /// occurrence of the next piece's leading bytes where it has them, else
    /// at every position.
    fn after_gap(&mut self, i: usize, low: usize, high: usize) -> Option<usize> {
        let literal = match &self.pieces[i] {
            Piece::Units(units) => leading_bytes(units),
            _ => Vec::new(),
        };
        if literal.is_empty() {
            for start in low..=high {
                if let Some(end) = self.from(i, start) {
                    return Some(end);
                }
            }
            return None;
        }
        let window_end = (high + literal.len()).min(self.input.len());
        if low >= window_end {
            return None;
        }
        for at in crate::byte_simd::find_all(&self.input[low..window_end], &literal) {
            let start = low + at;
            if start > high {
                break;
            }
            if let Some(end) = self.from(i, start) {
                return Some(end);
            }
        }
        None
    }
}

/// The pieces of a sequence's spelling.
fn parse_pieces(spelling: &str) -> Result<Vec<Piece>, String> {
    let bytes = spelling.as_bytes();
    let mut pieces: Vec<Piece> = Vec::new();
    let mut units: Vec<Unit> = Vec::new();
    let mut i = 0;
    let flush = |units: &mut Vec<Unit>, pieces: &mut Vec<Piece>| {
        if !units.is_empty() {
            pieces.push(Piece::Units(std::mem::take(units)));
        }
    };
    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                let end = spelling[i..].find('}').ok_or_else(|| format!("{spelling}: a gap left open at {i}"))? + i;
                let inner = &spelling[i + 1..end];
                let (min, max) = match inner.split_once('-') {
                    Some((low, "*")) => (number(low, spelling)?, None),
                    Some((low, high)) => (number(low, spelling)?, Some(number(high, spelling)?)),
                    None => {
                        let n = number(inner, spelling)?;
                        (n, Some(n))
                    }
                };
                flush(&mut units, &mut pieces);
                pieces.push(Piece::Gap { min, max });
                i = end + 1;
            }
            b'(' => {
                let end = spelling[i..].find(')').ok_or_else(|| format!("{spelling}: alternatives left open at {i}"))? + i;
                let mut alternatives = Vec::new();
                for alternative in spelling[i + 1..end].split('|') {
                    let parsed = parse_pieces(alternative)?;
                    match parsed.as_slice() {
                        [Piece::Units(run)] => alternatives.push(run.clone()),
                        _ => return Err(format!("{spelling}: an alternative holds a gap or further alternatives")),
                    }
                }
                flush(&mut units, &mut pieces);
                pieces.push(Piece::Alternatives(alternatives));
                i = end + 1;
            }
            b'[' => {
                let end = spelling[i..].find(']').ok_or_else(|| format!("{spelling}: a class left open at {i}"))? + i;
                units.push(parse_class(&spelling[i + 1..end], spelling)?);
                i = end + 1;
            }
            b'?' => {
                if bytes.get(i + 1) != Some(&b'?') {
                    return Err(format!("{spelling}: a lone ? at {i}"));
                }
                units.push(Unit::Any);
                i += 2;
            }
            _ => {
                let pair = spelling.get(i..i + 2).ok_or_else(|| format!("{spelling}: a half byte at {i}"))?;
                let b = u8::from_str_radix(pair, 16).map_err(|e| format!("{spelling}: {pair:?} at {i} is no hex byte: {e}"))?;
                units.push(Unit::Byte(b));
                i += 2;
            }
        }
    }
    flush(&mut units, &mut pieces);
    Ok(pieces)
}

fn number(text: &str, spelling: &str) -> Result<usize, String> {
    text.parse().map_err(|e| format!("{spelling}: {text:?} is no count: {e}"))
}

/// The bytes a run of hex digits spells.
fn hex_bytes(text: &str, spelling: &str) -> Result<Vec<u8>, String> {
    if text.is_empty() || !text.len().is_multiple_of(2) {
        return Err(format!("{spelling}: {text:?} is no run of hex bytes"));
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|e| format!("{spelling}: {:?} is no hex byte: {e}", &text[i..i + 2]))).collect()
}

/// A class, the text between its brackets.
fn parse_class(inner: &str, spelling: &str) -> Result<Unit, String> {
    let (negated, body) = match inner.strip_prefix('!') {
        Some(rest) => (true, rest),
        None => (false, inner),
    };
    if let Some(mask) = body.strip_prefix('&') {
        let mask = hex_bytes(mask, spelling)?;
        let [mask] = mask[..] else {
            return Err(format!("{spelling}: a mask of one byte is needed, {body:?} given"));
        };
        return Ok(if negated { Unit::NotMask(mask) } else { Unit::Mask(mask) });
    }
    let (low, high) = match body.split_once(':') {
        Some((low, high)) => (hex_bytes(low, spelling)?, hex_bytes(high, spelling)?),
        None => {
            let value = hex_bytes(body, spelling)?;
            (value.clone(), value)
        }
    };
    if low.len() != high.len() {
        return Err(format!("{spelling}: the bounds of {body:?} differ in length"));
    }
    Ok(if negated { Unit::NotRange(low, high) } else { Unit::Range(low, high) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sequence(anchor: Anchor, spelling: &'static str) -> Sequence {
        Sequence::compile(anchor, spelling).expect("the spelling compiles")
    }

    #[test]
    fn the_spelling_reads_as_bytes_gaps_classes_and_alternatives() {
        let s = sequence(Anchor::Start, "{4}6D6F6F76{0-4096}(636D6F76|6D766864|726D7261)");
        let mut input = vec![0u8; 4];
        input.extend_from_slice(b"moov");
        input.extend(std::iter::repeat_n(0u8, 100));
        input.extend_from_slice(b"mvhd");
        assert_eq!(s.find(&input), Some(0));
        let mut wrong = input.clone();
        wrong[0] = b'x';
        assert_eq!(s.find(&wrong), Some(0), "the leading gap takes any bytes");
        wrong[4] = b'x';
        assert_eq!(s.find(&wrong), None);
        let far = [&input[..108], &[0u8; 3900], b"rmra"].concat();
        assert_eq!(s.find(&far), Some(0), "a gap of 4000 is within 4096");
        let too_far = [&input[..108], &[0u8; 4000], b"rmra"].concat();
        assert_eq!(s.find(&too_far), None, "a gap of 4100 is past 4096");
    }

    #[test]
    fn a_match_reports_the_bytes_its_fixed_pieces_took_and_what_is_outside_them() {
        let pe = sequence(Anchor::Start, "4D5A{0-*}50450000");
        let mut stub = vec![0u8; 26];
        stub[..2].copy_from_slice(b"MZ");
        stub[22..26].copy_from_slice(b"PE\0\0");
        let (at, mut runs) = pe.covering(&stub).expect("the stub matches");
        runs.sort_unstable();
        assert_eq!((at, runs.as_slice()), (0, &[(0, 2), (22, 26)][..]));
        assert!(super::bare(&stub, &runs));
        stub[10] = 0x42;
        assert!(!super::bare(&stub, &runs));
        // An alternative's run and an end-anchored sequence's run count too.
        let either = sequence(Anchor::Start, "(4D5A|5A4D)00");
        let (_, mut runs) = either.covering(b"ZM\0").expect("the second alternative matches");
        runs.sort_unstable();
        assert_eq!(runs, [(0, 2), (2, 3)]);
        let gif = sequence(Anchor::End, "3B{0-4}");
        let (at, runs) = gif.covering(b"GIF;\0\0").expect("the end matches");
        assert_eq!((at, runs.as_slice()), (3, &[(3, 4)][..]));
        assert!(super::bare(b"\0\0\0;\0\0", &runs) && !super::bare(b"G\0\0;\0\0", &runs));
    }

    #[test]
    fn classes_hold_ranges_negations_masks_and_two_byte_values() {
        assert!(parse_class("30:39", "").expect("a range").holds(b"5"));
        assert!(!parse_class("30:39", "").expect("a range").holds(b"a"));
        assert!(parse_class("!00", "").expect("a negation").holds(b"\x01"));
        assert!(!parse_class("!00", "").expect("a negation").holds(b"\x00"));
        assert!(parse_class("&01", "").expect("a mask").holds(b"\x03"));
        assert!(!parse_class("&01", "").expect("a mask").holds(b"\x02"));
        assert!(parse_class("!&01", "").expect("a negated mask").holds(b"\x02"));
        let two = parse_class("0000:1000", "").expect("two bytes");
        assert_eq!(two.len(), 2);
        assert!(two.holds(b"\x0F\xFF"));
        assert!(!two.holds(b"\x10\x01"));
        assert!(parse_class("!0000", "").expect("two bytes negated").holds(b"\x00\x01"));
        assert!(parse_class("41:5A", "").is_ok() && parse_class("41:5", "").is_err());
    }

    #[test]
    fn an_end_anchored_sequence_ends_at_the_end_within_its_gap() {
        let gif = sequence(Anchor::End, "3B{0-4}");
        assert_eq!(gif.find(b"GIF89a....;"), Some(10));
        assert_eq!(gif.find(b"GIF89a....;\0\0\0\0"), Some(10));
        assert_eq!(gif.find(b"GIF89a....;\0\0\0\0\0"), None);
        let exact = sequence(Anchor::End, "FFD9");
        assert_eq!(exact.find(b"\xFF\xD8\xFF\xD9"), Some(2));
        assert_eq!(exact.find(b"\xFF\xD8\xFF\xD9\0"), None);
        let mp3 = sequence(Anchor::End, "FFFB[10:EB]{7-500}000000{36-1426}");
        let mut input = vec![0x11u8; 20];
        input.extend_from_slice(b"\xFF\xFB\x90");
        input.extend(std::iter::repeat_n(0x22u8, 10));
        input.extend_from_slice(b"\0\0\0");
        input.extend(std::iter::repeat_n(0x33u8, 40));
        assert_eq!(mp3.find(&input), Some(20));
    }

    #[test]
    fn a_sequence_anchored_anywhere_is_found_past_its_least_offset() {
        let s = sequence(Anchor::Anywhere, "{30-*}9107DCB7");
        let mut input = vec![0u8; 10];
        input.extend_from_slice(b"\x91\x07\xDC\xB7");
        assert_eq!(s.find(&input), None, "found before byte 30");
        input.extend(std::iter::repeat_n(0u8, 40));
        input.extend_from_slice(b"\x91\x07\xDC\xB7");
        assert_eq!(s.find(&input), Some(54));
        let anywhere = sequence(Anchor::Anywhere, "252150532D41646F6265{1-5}2525");
        assert_eq!(anywhere.find(b"xx%!PS-Adobe-3.0 %%Doc"), Some(2));
        assert_eq!(anywhere.find(b"xx%!PS-Adobe-3.0.......%%Doc"), None);
    }

    #[test]
    fn alternatives_and_a_wildcard_byte_match_in_place() {
        let s = sequence(Anchor::Start, "4253444946463430{24}425A68??314159265359");
        let mut input = b"BSDIFF40".to_vec();
        input.extend(std::iter::repeat_n(7u8, 24));
        input.extend_from_slice(b"BZh91AY&SY");
        assert_eq!(s.find(&input), Some(0));
        let alt = sequence(Anchor::Start, "CAFED00D{4}CAFEBABE(0D|0D0A)");
        assert_eq!(alt.find(b"\xCA\xFE\xD0\x0D\0\0\0\0\xCA\xFE\xBA\xBE\x0D\x0A"), Some(0));
        assert_eq!(alt.find(b"\xCA\xFE\xD0\x0D\0\0\0\0\xCA\xFE\xBA\xBE\x0A"), None);
        assert!(Sequence::compile(Anchor::Start, "(0D|{2})").is_err());
        assert!(Sequence::compile(Anchor::Start, "0").is_err());
        assert!(Sequence::compile(Anchor::Start, "ZZ").is_err());
        assert!(Sequence::compile(Anchor::Start, "").is_err());
    }

    #[test]
    fn the_shipped_table_parses_and_names_what_trex_reads() {
        let t = table();
        assert!(t.formats.len() > 2500, "{} formats", t.formats.len());
        assert!(t.signature_count() > 2200, "{} signatures", t.signature_count());
        assert!(t.containers.len() > 300, "{} container signatures", t.containers.len());
        assert_eq!(t.version, "125");
        let word = t.format("fmt/40").expect("Word 97-2003 is in the table");
        assert_eq!((word.name, word.category, word.what, word.version), ("doc", Category::Document, "Microsoft Word Document", "97-2003"));
        assert_eq!(word.extensions, ["doc", "wbk"]);
        let png = t.format("fmt/13").expect("PNG 1.2 is in the table");
        assert_eq!((png.name, png.category), ("png", Category::Image));
        let jpeg = t.format("fmt/42").expect("JFIF 1.00 is in the table");
        assert_eq!(jpeg.name, "jpeg", "jpg reads through TREX's own name");
        let ole2 = t.format("fmt/111").expect("OLE2 is in the table");
        assert_eq!(ole2.name, "cfb", "the Compound File takes TREX's own name, having no extension in the registry");
        assert_eq!(t.format("fmt/7").expect("TIFF 3 is in the table").name, "fmt-7", "a format with no extension is named by its PUID");
        let (found, notes) = types(b"GIF89a\x01\x00\x01\x00\x00\x00\x00;");
        assert!(notes.is_empty(), "{notes:?}");
        assert!(found.iter().any(|n| n.kind.name == "gif" && n.kind.fields.iter().any(|f| f.shown() == "puid=fmt/4")), "{found:?}");
        assert!(found.iter().all(|n| n.kind.strength == Strength::Signature));
    }

    #[test]
    fn priority_drops_the_format_another_takes_over() {
        // Every PDF version's signature also matches the generic PDF
        // signature; each version has priority over x-fmt/453.
        let (found, _) = types(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n1 0 obj\n<< >>\nendobj\n%%EOF\n");
        let puids: Vec<String> = found.iter().filter_map(|n| n.kind.fields.iter().find(|f| f.name == "puid")).map(Field::shown).collect();
        assert!(puids.contains(&"puid=fmt/18".to_string()), "{puids:?}");
        assert!(!puids.contains(&"puid=x-fmt/453".to_string()), "{puids:?}");
        // A Word document names the ZIP archive it is packed as among the
        // formats it has priority over, so detection lists it first.
        let docx = std::fs::read(corpus_source_dir("file-type").join("fixture/fixture.docx")).expect("fixture.docx");
        let (found, _) = types(&docx);
        let word = found.iter().find(|n| n.kind.name == "docx").expect("Word 2007 onwards");
        assert!(word.over.contains(&"zip"), "{:?}", word.over);
        assert_eq!(word.kind.strength, Strength::Confirmed);
    }

    fn corpus_dir() -> std::path::PathBuf {
        match std::env::var_os("TREX_CORPUS") {
            Some(dir) => std::path::PathBuf::from(dir),
            None => std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"),
        }
    }

    /// The directory of the corpus source `source`, as tools/corpus.tsv names
    /// it in its `#dir` lines.
    fn corpus_source_dir(source: &str) -> std::path::PathBuf {
        let dir = include_str!("../tools/corpus.tsv")
            .lines()
            .filter_map(|line| line.strip_prefix("#dir\t"))
            .find_map(|rest| rest.split_once('\t').filter(|(name, _)| *name == source).map(|(_, dir)| dir))
            .expect("the manifest names the source's directory");
        corpus_dir().join(dir)
    }

    /// The table tools/pronom_table.py wrote from the corpus's own signature
    /// files, which name every skeleton the corpus holds.
    fn oracle_table() -> Table {
        let dir = corpus_dir().join("oracle").join("pronom").join("v92");
        let read = |name: &str| -> &'static str {
            let path = dir.join(name);
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", path.display()));
            Box::leak(text.into_boxed_str())
        };
        Table::parse(read("formats.tsv"), read("signatures.tsv"), read("containers.tsv")).expect("the oracle table parses")
    }

    /// Every skeleton file of the suite, with the PUID its name carries,
    /// under the directory `kind`: `fmt` and `x-fmt` for the byte-signature
    /// skeletons, `zip` and `ole2` for the container ones.
    fn skeletons(kind: &str) -> Vec<(std::path::PathBuf, String)> {
        let base = corpus_source_dir("skeleton");
        let dir = if kind == "fmt" || kind == "x-fmt" {
            base.join("skeleton-suite-pronom-export-2017-09-20-sig-file-v92").join(kind)
        } else {
            base.join("skeleton-container-suite-20170920").join(kind)
        };
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", dir.display())) {
            let path = entry.expect("a directory entry").path();
            let name = path.file_name().and_then(|n| n.to_str()).expect("a file name");
            // fmt-40-signature-id-182.doc, fmt-412-container-signature-id-1030.docx
            let Some((prefix, _)) = name.split_once("-signature-id-") else { continue };
            let prefix = prefix.strip_suffix("-container").unwrap_or(prefix);
            let Some((family, number)) = prefix.rsplit_once('-') else { continue };
            let puid = format!("{family}/{number}");
            out.push((path, puid));
        }
        out.sort();
        out
    }

    /// Reads `files` through `table`, counting the ones whose own PUID is
    /// among the formats named, or is taken over by every format named, as
    /// the registry's priorities take the generic Visio document over by the
    /// versions whose container signature is the same; the ones named
    /// otherwise and the ones not named are listed by name.
    fn read_skeletons(table: &Table, files: &[(std::path::PathBuf, String)]) -> (usize, Vec<String>, Vec<String>) {
        let (mut named, mut otherwise, mut unnamed) = (0usize, Vec::new(), Vec::new());
        for (path, puid) in files {
            let bytes = std::fs::read(path).expect("a skeleton reads");
            let found = identify(table, &bytes);
            let puids: Vec<&str> = found.hits.iter().map(|h| h.format.puid).collect();
            let name = path.file_name().and_then(|n| n.to_str()).expect("a file name");
            let taken_over = !puids.is_empty() && found.hits.iter().all(|h| h.format.priority_over.contains(&puid.as_str()));
            if puids.contains(&puid.as_str()) || taken_over {
                named += 1;
            } else if puids.is_empty() {
                unnamed.push(format!("{name}: nothing"));
            } else {
                otherwise.push(format!("{name}: {}", puids.join(", ")));
            }
        }
        (named, otherwise, unnamed)
    }

    /// Every skeleton of the suite names its own PUID through the table
    /// written from the suite's own signature file: the byte-signature
    /// skeletons, the ZIP container ones over the archive's members, and
    /// the OLE2 container ones over the Compound File's streams.
    #[test]
    fn every_skeleton_names_its_puid_through_its_own_signature_file() {
        let table = oracle_table();
        assert_eq!(table.version, "92");
        let mut files = skeletons("fmt");
        files.extend(skeletons("x-fmt"));
        assert!(files.len() > 1300, "{} byte-signature skeletons", files.len());
        let (named, otherwise, unnamed) = read_skeletons(&table, &files);
        println!("byte-signature skeletons: {named} named, {} named otherwise, {} unnamed", otherwise.len(), unnamed.len());
        let mut containers = skeletons("zip");
        containers.extend(skeletons("ole2"));
        assert!(containers.len() > 140, "{} container skeletons", containers.len());
        let (container_named, container_otherwise, container_unnamed) = read_skeletons(&table, &containers);
        println!("container skeletons: {container_named} of {} named, {} otherwise, {} unnamed", containers.len(), container_otherwise.len(), container_unnamed.len());
        assert!(
            otherwise.is_empty() && unnamed.is_empty() && container_otherwise.is_empty() && container_unnamed.is_empty(),
            "byte-signature skeletons named otherwise:\n{}\nunnamed:\n{}\ncontainer skeletons named otherwise:\n{}\nunnamed:\n{}",
            otherwise.join("\n"),
            unnamed.join("\n"),
            container_otherwise.join("\n"),
            container_unnamed.join("\n")
        );
    }

    /// The shipped table, eight years of signatures on, over the same
    /// skeletons: every one read, the ones whose name moved listed.
    #[test]
    fn the_shipped_table_reads_every_skeleton_and_lists_what_moved() {
        let mut files = skeletons("fmt");
        files.extend(skeletons("x-fmt"));
        files.extend(skeletons("zip"));
        let (named, otherwise, unnamed) = read_skeletons(table(), &files);
        println!("shipped table over {} skeletons: {named} named as the suite says, {} named otherwise, {} unnamed", files.len(), otherwise.len(), unnamed.len());
        for line in otherwise.iter().chain(unnamed.iter()) {
            println!("  {line}");
        }
        assert!(named > files.len() * 9 / 10, "{named} of {} named as the suite says", files.len());
    }

    #[test]
    fn a_zip_container_signature_names_an_office_document() {
        let docx = std::fs::read(corpus_source_dir("file-type").join("fixture/fixture.docx")).expect("fixture.docx");
        let found = identify(table(), &docx);
        let puids: Vec<&str> = found.hits.iter().map(|h| h.format.puid).collect();
        assert!(puids.contains(&"fmt/412"), "{puids:?}");
        assert!(!puids.contains(&"x-fmt/263"), "the Word format has priority over the ZIP it is: {puids:?}");
        let word = found.hits.iter().find(|h| h.format.puid == "fmt/412").expect("Word 2007 onwards");
        assert_eq!(word.format.name, "docx");
        assert!(word.evidence.iter().any(|e| e.contains("[Content_Types].xml")), "{:?}", word.evidence);
    }

    /// What [`signature_matches`] answers, read by trying every place each
    /// sequence anchored at the end or anywhere can start at: every occurrence
    /// of the literal bytes its first fixed piece opens with, or every position
    /// where it opens with none.
    fn every_place_tried(signature: &Signature, input: &[u8]) -> Option<(Vec<String>, Vec<Run>)> {
        let mut evidence = Vec::new();
        let mut runs = Vec::new();
        for sequence in &signature.sequences {
            let mut search = Search { pieces: &sequence.pieces, gap: 0, input, anchor: sequence.anchor, failed: HashSet::default(), runs: Vec::new() };
            let (first, least) = match (sequence.anchor, sequence.pieces.first()) {
                (Anchor::End | Anchor::Anywhere, Some(Piece::Gap { min, .. })) => (1, *min),
                _ => (0, 0),
            };
            let literal = match sequence.pieces.get(first) {
                Some(Piece::Units(units)) => leading_bytes(units),
                _ => Vec::new(),
            };
            let mut starts: Vec<usize> = match sequence.anchor {
                Anchor::Start => vec![0],
                Anchor::End | Anchor::Anywhere if literal.is_empty() => (least..=input.len()).collect(),
                Anchor::End | Anchor::Anywhere => crate::byte_simd::find_all_one_pass(input, &literal).into_iter().filter(|&at| at >= least).collect(),
            };
            if sequence.anchor == Anchor::End {
                starts.reverse();
            }
            let at = starts.into_iter().find(|&start| search.from(first, start).is_some())?;
            evidence.push(format!("PRONOM signature {} at {at}, anchored at {}", signature.id, sequence.anchor.label()));
            runs.extend(search.runs);
        }
        Some((evidence, runs))
    }

    /// Checks that `signature` reads `input` the same with its sequences'
    /// literals searched for in `places`, with its own searches and with every
    /// place tried, and that one that matches can open `input`; whether it
    /// matches.
    fn reads_the_same(signature: &Signature, opening: Opening, input: &[u8], places: &mut [Option<Vec<usize>>]) -> bool {
        let every = every_place_tried(signature, input);
        assert_eq!(signature_matches(signature, input, Some(places)), every, "signature {} over {} bytes", signature.id, input.len());
        assert_eq!(signature_matches(signature, input, None), every, "signature {} over {} bytes, searched for alone", signature.id, input.len());
        assert!(every.is_none() || opening.can_open(Opening::head(input)), "signature {} opens {} bytes", signature.id, input.len());
        every.is_some()
    }

    #[test]
    fn a_sequence_is_looked_for_by_a_literal_of_four_bytes_near_its_start() {
        let lead = |anchor, spelling| sequence(anchor, spelling).lead;
        let lead_of = |literal: &[u8], (low, high), least, most| Lead { literal: literal.to_vec(), low, high, least, most };
        assert_eq!(lead(Anchor::Anywhere, "30(0A|0D|0D0A)53454354494F4E(0A|0D|0D0A){0-*}39"), lead_of(b"SECTION", (2, 3), 0, None));
        assert_eq!(lead(Anchor::End, "3B{0-4}"), lead_of(b";", (0, 0), 0, Some(5)));
        assert_eq!(lead(Anchor::Anywhere, "{30-*}9107DCB7"), lead_of(b"\x91\x07\xDC\xB7", (0, 0), 30, Some(4)));
        assert_eq!(lead(Anchor::End, "FFFB[10:EB]{46-1439}FFFB41424344"), lead_of(b"\xFF\xFB", (0, 0), 0, Some(1448)), "too far from the start");
        assert_eq!(lead(Anchor::Anywhere, "(0A|0D)41424344"), lead_of(b"ABCD", (1, 1), 0, Some(5)));
        assert_eq!(lead(Anchor::Anywhere, "4142{0-*}4344454647"), lead_of(b"AB", (0, 0), 0, None), "past an unbounded gap");
        assert_eq!(lead(Anchor::Anywhere, "[0000:1000]??41{2-4}42434445"), lead_of(b"BCDE", (6, 8), 0, Some(12)));
        assert_eq!(lead(Anchor::Anywhere, "4142434445(30|31)46474849505152"), lead_of(b"ABCDE", (0, 0), 0, Some(13)), "the first long enough");
        assert_eq!(lead(Anchor::Anywhere, "[30:39]{0-*}41"), lead_of(b"", (0, 0), 0, None));
    }

    /// Every byte signature reads an input the same with its sequences'
    /// literals searched for once a reading, shared by every signature, as
    /// with each sequence's own search and as with every place tried: over
    /// every byte-signature skeleton of the corpus, four fixture files, the
    /// head of a log, and seeded bytes holding each literal twice, a few
    /// hundred bytes apart.
    #[test]
    fn literals_searched_once_a_reading_read_every_signature_as_its_own_searches_do() {
        let t = table();
        let mut inputs: Vec<Vec<u8>> =
            skeletons("fmt").into_iter().chain(skeletons("x-fmt")).map(|(path, _)| std::fs::read(&path).expect("a skeleton reads")).collect();
        for name in ["fixture/fixture.docx", "fixture/fixture.wav", "fixture/fixture.png", "fixture/fixture.pdf"] {
            inputs.push(std::fs::read(corpus_source_dir("file-type").join(name)).expect("a fixture reads"));
        }
        // Lines of numbers, which hold the one byte a DXF file's sequences open
        // with some thousand times.
        let mut log = String::new();
        for line in 0..2_000 {
            log.push_str(&format!("2015-10-18 18:01:{:02},{:03} 0\r\n{line} SECTION 0\nSECTION 0x{line:08x} id {}\n", line % 60, line % 1_000, line * 1_000));
        }
        inputs.push(log.into_bytes());
        let mut literals: Vec<Vec<u8>> = t.signatures.iter().flat_map(|s| &s.sequences).map(|s| s.lead.literal.clone()).filter(|l| !l.is_empty()).collect();
        literals.sort_unstable();
        literals.dedup();
        assert!(literals.len() > 150, "{} distinct literals", literals.len());
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut planted: Vec<u8> = (0..1usize << 20)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 40) as u8
            })
            .collect();
        let mut at = 7;
        for (k, literal) in literals.iter().chain(&literals).enumerate() {
            planted[at..at + literal.len()].copy_from_slice(literal);
            at += 211 + k % 97;
        }
        inputs.push(planted);
        let mut compared = 0;
        for input in &inputs {
            let mut places: Vec<Option<Vec<usize>>> = vec![None; t.literals];
            for (signature, opening) in t.signatures.iter().zip(&t.openings) {
                reads_the_same(signature, *opening, input, &mut places);
                compared += 1;
            }
        }
        assert!(compared > 1_000_000, "{compared} readings compared");
    }

    /// Every byte signature over inputs made of its own sequences, one for
    /// each way its alternatives are taken in turn and for each gap as short
    /// as it can be and a few bytes longer: the sequences anchored at the
    /// start, text full of the bytes short literals are, the sequences
    /// anchored anywhere and the same text, the sequences anchored at the end.
    #[test]
    fn every_signature_reads_an_input_made_of_its_sequences_as_every_place_tried_does() {
        let spelled = |sequence: &Sequence, turn: usize| -> Vec<u8> {
            let mut out = Vec::new();
            let mut taken = turn;
            for piece in &sequence.pieces {
                let units = match piece {
                    Piece::Units(units) => units,
                    Piece::Alternatives(alternatives) => {
                        taken += 1;
                        &alternatives[taken % alternatives.len()]
                    }
                    Piece::Gap { min, max } => {
                        let more = max.map_or(3, |max| max - min).min(turn);
                        out.extend(b"0\r\n0;\n\0\0".iter().cycle().take(min + more));
                        continue;
                    }
                };
                for unit in units {
                    match unit {
                        Unit::Byte(b) | Unit::Mask(b) => out.push(*b),
                        Unit::Any => out.push(b'0'),
                        Unit::Range(low, _) => out.extend_from_slice(low),
                        Unit::NotRange(low, high) => {
                            let outside: Vec<u8> = if low.iter().all(|&b| b == 0) { high.iter().map(|b| b.wrapping_add(1)).collect() } else { vec![0; low.len()] };
                            out.extend(outside);
                        }
                        Unit::NotMask(_) => out.push(0),
                    }
                }
            }
            out
        };
        let text = b"0\r\n  0\n0\rSECTION\n;0000 </body> 10 20 30\n".repeat(20);
        let t = table();
        let mut matched = 0;
        let mut read = 0;
        for (signature, opening) in t.signatures.iter().zip(&t.openings) {
            for turn in 0..4 {
                let of = |anchor: Anchor| signature.sequences.iter().filter(move |s| s.anchor == anchor).flat_map(|s| spelled(s, turn)).collect::<Vec<u8>>();
                let anywhere = of(Anchor::Anywhere);
                for input in [
                    [of(Anchor::Start), text.clone(), anywhere.clone(), text.clone(), of(Anchor::End)].concat(),
                    [of(Anchor::Start), anywhere, of(Anchor::End)].concat(),
                    [of(Anchor::Start), text.clone(), of(Anchor::End), text.clone()].concat(),
                ] {
                    read += 1;
                    matched += usize::from(reads_the_same(signature, *opening, &input, &mut vec![None; t.literals]));
                }
            }
        }
        assert!(matched * 2 > read, "{matched} of {read} inputs match the signature they are made of");
    }
}

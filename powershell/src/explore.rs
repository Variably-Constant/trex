//! Reading an input's structure without a pattern: its tokens, its records,
//! the record shapes it repeats, the pattern a set of examples share, and a
//! text escaped so a pattern matches it literally.

use pwrs::prelude::*;
use trex::infer::build::Value;

use crate::atoms::{TrexLibrary, atoms_for};
use crate::common::{OffsetUnit, Offsets, Pager, arg_err, reading_err, typed_value, units_of, value_of_token};
use crate::matching::{files_of, next_file, resolved, walk_of};
use crate::query::record_unit;

/// One token as the lexer read it.
#[psclass(name = "Trex.Token", columns = ["Kind", "Text", "Start", "Length", "Value"])]
#[derive(Clone, Default)]
pub struct TrexToken {
    /// The token's kind: `number`, `word`, `quoted`, `ip`, `email`,
    /// `timestamp` and the rest, `open` and `close` for a bracket, or the
    /// name a declared shape or kind gave it.
    pub kind: String,
    /// The token's text.
    pub text: String,
    /// Where the token starts in the text the reading's cut read, in UTF-16
    /// code units.
    pub start: i64,
    /// How many UTF-16 code units the token spans.
    pub length: i64,
    /// Where the token starts in the input itself, past every lens that
    /// unwrapped it: UTF-16 code units of a string, bytes of a file.
    pub source_start: i64,
    /// How many of those units the token spans in the input itself.
    pub source_length: i64,
    /// The text parsed as its kind, as a capture's Value reads it; `$null`
    /// where the kind carries none.
    pub value: PsObject,
    /// The member of a container the token was read from, `.text` for the
    /// code section of an executable, `dir/file` for a member of an archive;
    /// empty for a token of the input or the file itself.
    pub member: String,
    /// Over a database member, the row the token is in: its rowid, or its
    /// number from 1 where the row has none; empty elsewhere.
    pub row: String,
    /// Over a database member, the column of the cell the token is in; empty
    /// for a rowid and elsewhere.
    pub column: String,
    /// Over a JSON text, the token's path as a JSON Pointer, a JSON Lines
    /// record's led by its line; over a table, `/row/column`; over an XML
    /// document, its XPath as lxml writes one; over a YAML stream, a JSON
    /// Pointer whose first step is its document's number; over a DICOM data
    /// set, its element's PS3.6 keywords and item numbers, a tag the registry
    /// has no keyword for as its eight hex digits; empty elsewhere.
    pub path: String,
    /// Over a MIDI event stream, an ordered dictionary of the token's place
    /// and an event's own fields: `track`, `tick` and `time` in seconds for
    /// every token, and for an event its `channel`, `pitch`, `velocity`,
    /// `controller`, `tempo`, `len` and the rest by its class; empty
    /// elsewhere.
    pub fields: PsObject,
}

/// One supertoken of a reading: a unit of the cut's partition or of one of
/// its layers, with what its fold says.
#[psclass(name = "Trex.Unit", columns = ["Layer", "Role", "Start", "Length", "Fields"])]
#[derive(Clone, Default)]
pub struct TrexUnit {
    /// The layer the unit is in: `supertokens` for the partition, else the
    /// layer's name, `cells`, `text`, `pages`, `subtrees`, `keys`, `rows`,
    /// `waves`, `functions`, `prologues`.
    pub layer: String,
    /// The unit's role: `row`, `cell`, `page`, `wave`, `function` and the
    /// rest.
    pub role: String,
    /// Where it starts, in UTF-16 code units of a string and bytes of a file.
    pub start: i64,
    /// How many of those units it spans.
    pub length: i64,
    /// What its fold says, an ordered dictionary of texts: a cell's `column`,
    /// `type` and `value`, a row's `rowid`, `cells`, `bytes`, `page`,
    /// `origin` and each `rank.INDEX`, a page's and a subtree's counts;
    /// `tokens` for a unit of another cut.
    pub fields: PsObject,
    /// The member of a container the unit was read from; empty for a unit of
    /// the input or the file itself.
    pub member: String,
}

/// The supertokens of `reading`, the partition's then each layer's, each
/// with its span in `source`'s units as [`tokens_of`] counts them; over a
/// reading of atoms, those of the view a scan of every position reads, each
/// spanning the positions it covers.
fn units_of_reading(reading: &trex::lens::Reading, source: &[u8], file: bool, member: &str) -> PsResult<Vec<TrexUnit>> {
    if let Some(atoms) = reading.atoms() {
        let whole = atoms.whole().map_err(|e| arg_err("TrexLens", e))?;
        let per = atoms.per_atom() as i64;
        let mut units = units_of_reading(whole, &whole.bytes, true, member)?;
        for unit in &mut units {
            let (start, end) = (unit.start / per, (unit.start + unit.length + per - 1) / per);
            (unit.start, unit.length) = (start, end - start);
        }
        return Ok(units);
    }
    let header = match reading.rows() {
        Some(_) => Some(trex::rows::RowsLayout::header(&reading.bytes).map_err(|e| reading_err("TrexLens", e))?),
        None => None,
    };
    let mut units = if file { None } else { Some(units_of(source)) };
    let mut out = Vec::new();
    let counter = trex::supertoken::TokenCounter::new(reading.flat_tokens());
    let place = trex::spill::Placement::Measured;
    let partition = ("supertokens", reading.supertokens.as_slice(), &reading.folds);
    let layers = reading.layers.iter().map(|l| (l.name.as_ref(), l.units.as_slice(), &l.folds));
    for (layer, items, folds) in std::iter::once(partition).chain(layers) {
        // A layer's counts are made when the first of its units listed by
        // its length in tokens is reached.
        let mut counts = None;
        for (k, unit) in items.iter().enumerate() {
            let fields = PsHashtable(PsType::from_name("System.Collections.Specialized.OrderedDictionary").new(&[])?);
            match (folds.get(k, &reading.bytes), header.as_ref()) {
                (Some(trex::supertoken::UnitFold::Rows(fold)), Some(header)) => {
                    for (name, value) in trex::rows::fold_pairs(&fold, header, &reading.bytes, unit.start) {
                        fields.set(&name, value.as_str().into_ps()?)?;
                    }
                }
                (Some(trex::supertoken::UnitFold::Events(fold)), _) => {
                    for (name, value) in trex::events::fold_pairs(&fold) {
                        fields.set(&name, value.as_str().into_ps()?)?;
                    }
                }
                (Some(trex::supertoken::UnitFold::Json(fold)), _) => {
                    for (name, value) in trex::json::fold_pairs(&fold) {
                        fields.set(&name, value.as_str().into_ps()?)?;
                    }
                }
                (Some(trex::supertoken::UnitFold::Xml(fold)), _) => {
                    for (name, value) in trex::xml::fold_pairs(&fold) {
                        fields.set(&name, value.as_str().into_ps()?)?;
                    }
                }
                (Some(trex::supertoken::UnitFold::Yaml(fold)), _) => {
                    for (name, value) in trex::yaml::fold_pairs(&fold) {
                        fields.set(&name, value.as_str().into_ps()?)?;
                    }
                }
                (Some(trex::supertoken::UnitFold::Mesh(fold)), _) => {
                    for (name, value) in trex::mesh::fold_pairs(&fold) {
                        fields.set(&name, value.as_str().into_ps()?)?;
                    }
                }
                (Some(trex::supertoken::UnitFold::Dicom(fold)), _) => {
                    for (name, value) in trex::dicom::fold_pairs(&fold) {
                        fields.set(&name, value.as_str().into_ps()?)?;
                    }
                }
                _ => {
                    if counts.is_none() {
                        counts = Some(counter.counts(items, &place).map_err(|e| arg_err("TrexLens", e))?);
                    }
                    let tokens = counts.as_mut().expect("the layer's counts are made above").count(k);
                    fields.set("tokens", tokens.to_string().as_str().into_ps()?)?;
                }
            }
            let (start, end) = match &mut units {
                Some(units) => (units.at(unit.start), units.at(unit.end)),
                None => (unit.start, unit.end),
            };
            out.push(TrexUnit {
                layer: layer.to_string(),
                role: unit.role.label().to_string(),
                start: start as i64,
                length: (end - start) as i64,
                fields: fields.into_ps()?,
                member: member.to_string(),
            });
        }
    }
    Ok(out)
}

/// What `source` reads as, lexed with `shapes` where they declare a shape or
/// a kind: through `lens`, the lens expression -Lens gave and its text, or
/// through detection where none was given or the one given cannot read it.
/// That last comes with the warning that names `shown` and the lens, for the
/// caller to write where it lists or names the input.
fn reading_of(
    source: &trex::spill::Bytes,
    shown: &str,
    lens: Option<&(String, trex::lens::Expr)>,
    shapes: &trex::ShapeSet,
    fields: &[trex::detect::Field],
) -> PsResult<(trex::lens::Reading, Option<String>)> {
    // A member of an executable is read with what its header says about it,
    // and every reading shares the bytes it reads.
    let read = |expr: &trex::lens::Expr| trex::lens::read_bytes(source, expr, shapes, fields);
    let warning = match lens {
        Some((src, expr)) => match read(expr) {
            Ok(reading) => return Ok((reading, None)),
            Err(e) => Some(format!("-Lens {src}: {e}, so {shown} is read through detection")),
        },
        None => None,
    };
    let detect = trex::lens::parse("detect").map_err(|e| arg_err("TrexLens", e))?;
    let reading = read(&detect).map_err(|e| reading_err("TrexLens", e))?;
    Ok((reading, warning))
}

/// Writes the warning a reading came with and one for each note of what its
/// cut read past, and to the verbose stream the lenses detection applied to
/// `shown`.
fn report_reading(ps: &Pipeline<'_>, reading: &trex::lens::Reading, warning: Option<&str>, shown: &str) -> PsResult<()> {
    if let Some(warning) = warning {
        ps.warning(warning)?;
    }
    for note in &reading.notes {
        ps.warning(&format!("{shown}: {note}"))?;
    }
    if !reading.detected.is_empty() {
        ps.verbose(&format!("detection read {shown} through {}", reading.detected.join(", then ")))?;
    }
    Ok(())
}

/// The tokens of `reading`, the whitespace among them where `whitespace`
/// asks for it, each with its span in `source`, the input the reading read:
/// UTF-16 code units of a string, or bytes where `file` says the input is a
/// file's or a mapped file's. Its span in the text the cut read counts UTF-16
/// code units, or bytes where `in_bytes` says the input answers as bytes.
// The seven are the reading, the input, and how each is counted and listed.
#[allow(clippy::too_many_arguments)]
fn tokens_of(
    reading: &trex::lens::Reading,
    source: &[u8],
    file: bool,
    in_bytes: bool,
    shapes: &trex::ShapeSet,
    whitespace: bool,
    member: &str,
) -> PsResult<Vec<TrexToken>> {
    // A reading of atoms, the bits cut's or the pixels cut's, keeps no
    // token: a position counts atoms or pixels, each listed with its value.
    if let Some(atoms) = reading.atoms() {
        return atom_tokens(&atoms, source, file, shapes, member);
    }
    let (bytes, toks) = (&reading.bytes[..], reading.flat_tokens());
    let mut units = if in_bytes { Offsets::new(bytes, OffsetUnit::Bytes) } else { units_of(bytes) };
    let mut source_units = (!file).then(|| units_of(source));
    // Over a database member, the row and the column each token is in, with
    // the header that names the columns.
    let places = match reading.rows() {
        Some(_) => {
            let header = trex::rows::RowsLayout::header(bytes).map_err(|e| reading_err("TrexLens", e))?;
            let places = trex::rows::places(toks, &reading.supertokens, &reading.folds, &reading.layers, &reading.bytes, &header).map_err(|e| reading_err("TrexLens", e))?;
            Some((places, header))
        }
        None => None,
    };
    // Over an event stream, the track, tick and time each token is at.
    let event_places = match reading.events() {
        Some(_) => Some(trex::events::places(toks, bytes).map_err(|e| reading_err("TrexLens", e))?),
        None => None,
    };
    // Over a JSON text, a table, an XML document, a YAML stream or a DICOM
    // data set, the path each token is at.
    let json_places = match (reading.json(), reading.table(), reading.xml(), reading.yaml(), reading.dicom()) {
        (Some(layout), _, _, _, _) => Some(trex::json::places(toks, bytes, layout.lines).map_err(|e| reading_err("TrexLens", e))?),
        (None, Some(layout), _, _, _) => Some(trex::csv::places(toks, bytes, layout).map_err(|e| reading_err("TrexLens", e))?),
        (None, None, Some(_), _, _) => Some(trex::xml::places(toks, bytes).map_err(|e| reading_err("TrexLens", e))?),
        (None, None, None, Some(_), _) => Some(trex::yaml::places(toks, bytes).map_err(|e| reading_err("TrexLens", e))?),
        (None, None, None, None, Some(_)) => Some(trex::dicom::places(toks, bytes).map_err(|e| reading_err("TrexLens", e))?),
        (None, None, None, None, None) => None,
    };
    // Over an XML document, the value its document gives each head, its
    // references replaced.
    let xml_values = match reading.xml() {
        Some(_) => Some(trex::xml::values(toks, bytes).map_err(|e| reading_err("TrexLens", e))?),
        None => None,
    };
    // Over a YAML stream, the value its stream gives each head, its lines
    // folded and its escapes undone.
    let yaml_values = match reading.yaml() {
        Some(_) => Some(trex::yaml::values(toks, bytes).map_err(|e| reading_err("TrexLens", e))?),
        None => None,
    };
    let mut out = Vec::with_capacity(toks.len());
    for (i, t) in toks.iter().enumerate() {
        if !whitespace && !t.is_significant() {
            continue;
        }
        let (s, e) = (t.start(), t.end());
        let (from, to) = reading.source_span(s, e);
        let (source_start, source_end) = match &mut source_units {
            Some(source_units) => (source_units.at(from), source_units.at(to)),
            None => (from, to),
        };
        let piece = String::from_utf8_lossy(&bytes[s..e]).into_owned();
        let value = match t.kind {
            trex::token::TokenKind::Custom(_) => PsObject::default(),
            kind => {
                let head = match (xml_values.as_ref(), yaml_values.as_ref()) {
                    (Some(values), _) => values.get(i, bytes),
                    (None, Some(values)) => values.get(i, bytes),
                    (None, None) => None,
                };
                let at = match head.as_deref() {
                    Some(text) => Some(trex::typed::TokenAt::Text(text)),
                    None => trex::engine::token_at(reading.layout.as_ref(), t, bytes),
                };
                value_of_token(kind, &bytes[s..e], at)?
            }
        };
        let (row, column) = match places.as_ref().and_then(|(p, header)| p.get(i).map(|place| (place, header))) {
            Some((place, header)) => (place.row.map_or(String::new(), |row| row.to_string()), place.column_name(header).map_or(String::new(), str::to_string)),
            None => (String::new(), String::new()),
        };
        let path = json_places.as_ref().and_then(|p| p.get(i)).map_or(String::new(), |p| p.path.text());
        let fields = PsHashtable(PsType::from_name("System.Collections.Specialized.OrderedDictionary").new(&[])?);
        match (t.kind, event_places.as_ref().and_then(|p| p.get(i))) {
            (trex::token::TokenKind::Event(_), Some(_)) => {
                if let Some(event) = trex::events::event_at(bytes, s) {
                    for (name, shown) in trex::events::token_pairs(&event, bytes) {
                        fields.set(name, shown_ps(&shown)?)?;
                    }
                }
            }
            (_, Some(at)) => {
                fields.set("track", i64::from(at.track).into_ps()?)?;
                fields.set("tick", (at.tick as i64).into_ps()?)?;
                fields.set("time", (at.time_ns as f64 / 1e9).into_ps()?)?;
            }
            (_, None) => {}
        }
        let us = units.at(s);
        let ue = units.at(e);
        out.push(TrexToken {
            kind: shapes.kind_name(t.kind),
            text: piece,
            start: us as i64,
            length: (ue - us) as i64,
            source_start: source_start as i64,
            source_length: (source_end - source_start) as i64,
            value,
            member: member.to_string(),
            row,
            column,
            path,
            fields: fields.into_ps()?,
        });
    }
    Ok(out)
}

/// The positions of a reading of atoms as tokens, one per position, its start
/// the position's index and its length one, with the keys by which
/// `trex tokens` lists them: the value, and in the fields the place `x` and `y`, the
/// first `bit`, the `width` and, beside a palette index or inks, the
/// `color`; the text is empty, and the source span is in `source`'s units
/// as [`tokens_of`] counts them.
fn atom_tokens(atoms: &trex::bits::Atoms<'_>, source: &[u8], file: bool, shapes: &trex::ShapeSet, member: &str) -> PsResult<Vec<TrexToken>> {
    let mut source_units = (!file).then(|| units_of(source));
    let mut out = Vec::new();
    for atom in atoms.listing() {
        let (from, to) = atom.input;
        let (source_start, source_end) = match &mut source_units {
            Some(source_units) => (source_units.at(from), source_units.at(to)),
            None => (from, to),
        };
        let fields = PsHashtable(PsType::from_name("System.Collections.Specialized.OrderedDictionary").new(&[])?);
        fields.set("x", (atom.place.x as i64).into_ps()?)?;
        fields.set("y", (atom.place.y as i64).into_ps()?)?;
        fields.set("bit", (atom.bit as i64).into_ps()?)?;
        fields.set("width", i64::from(atom.width).into_ps()?)?;
        if let Some(color) = &atom.color {
            fields.set("color", color.as_str().into_ps()?)?;
        }
        out.push(TrexToken {
            kind: shapes.kind_name(atom.kind),
            text: String::new(),
            start: atom.index as i64,
            length: 1,
            source_start: source_start as i64,
            source_length: (source_end - source_start) as i64,
            value: typed_value(atom.kind, &atom.value)?,
            member: member.to_string(),
            row: String::new(),
            column: String::new(),
            path: String::new(),
            fields: fields.into_ps()?,
        });
    }
    Ok(out)
}

/// A field a listing shows beside an event token, as a PowerShell value: an
/// Int64, a String, or seconds as a Double.
fn shown_ps(shown: &trex::events::Shown) -> PsResult<PsObject> {
    match shown {
        trex::events::Shown::Int(i) => i.into_ps(),
        trex::events::Shown::Text(s) => s.as_str().into_ps(),
        trex::events::Shown::Seconds(ns) => (*ns as f64 / 1e9).into_ps(),
    }
}

/// Lists the tokens TREX reads an input as, with each token's kind and its
/// value parsed as that kind.
///
/// The input's bytes are read through detection, or through the lens
/// expression -Lens gives, such as `compress` or `base64? compress`, and the
/// positions are in the text the reading's cut read. A lens that cannot read
/// the input gives a warning, and the input is read through detection; an
/// XML entity whose references the cut keeps as written gives one too.
/// -Verbose names the lenses detection applied. The atoms in force decide
/// the lex: a declared shape or kind is one token of its own name.
/// Whitespace is left out unless -IncludeWhitespace asks for it, since a
/// pattern never matches it. A file named outright whose bytes, as the cut
/// reads them, hold a NUL byte is left unread and named in a warning, unless
/// -Binary asks for it; a walk passes over one. -First and -Skip write a page
/// of the tokens across every input, and -IncludeTotalCount counts them all.
/// A reading the system refused memory raises an InsufficientMemoryException,
/// one it refused a spill store an IOException, and where TREX_SPILL has a
/// value the reading does not take, an ArgumentException, each with the
/// reading's words.
///
/// # Examples
/// Get-TrexToken 'retry 3 times in 1500ms from 10.0.0.1'
/// Get-TrexToken -Path ./app.log | Group-Object Kind
/// Get-TrexToken 'TTEuNSAtLjU=' -Verbose
/// Get-TrexToken 'TTEuNSAtLjU=' -Lens 'base64? compress'
#[cmdlet(verb = "Get", noun = "TrexToken", supports_paging, alias = "Get-TxToken", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/records/#get-trextoken", default_parameter_set = "Piped", output = ["Trex.Token", "Trex.Unit"])]
#[derive(Default)]
pub struct GetTrexToken {
    /// The text to lex; each string piped in is lexed on its own.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to lex, as the string it was made
    /// from; each input piped in is lexed on its own.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files to lex; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Reads files whose bytes, as the reading's cut reads them, hold a NUL
    /// byte, which a walk passes over.
    #[param(set = "Path")]
    pub binary: bool,
    /// Writes the whitespace between tokens too.
    #[param]
    pub include_whitespace: bool,
    /// Writes the supertokens in place of the tokens: each unit of the cut's
    /// partition and of its layers as a Trex.Unit, with what its fold says.
    #[param(alias = ["Super"])]
    pub supertokens: bool,
    /// The lens expression the input is read through in place of detection,
    /// such as `compress` or `base64? compress`.
    #[param]
    pub lens: Option<String>,
    /// The atoms that decide the lex, in place of the session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    shapes: Option<trex::ShapeSet>,
    expr: Option<(String, trex::lens::Expr)>,
    pager: Pager,
}

impl Cmdlet for GetTrexToken {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let shapes = atoms_for(ps, &self.library)?;
        self.expr = self
            .lens
            .as_deref()
            .map(|src| trex::lens::parse_with(src, &shapes).map(|expr| (src.to_string(), expr)))
            .transpose()
            .map_err(|e| arg_err("TrexLens", e))?;
        self.shapes = Some(shapes);
        self.pager = Pager::of(ps)?;
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let Some(shapes) = &self.shapes else {
            return Err(arg_err("TrexNoAtoms", "the atoms were not read"));
        };
        if self.pager.is_full() {
            return Ok(());
        }
        let lens = self.expr.as_ref();
        if self.path.is_empty() {
            let read = crate::remembered::given_or_read(&self.input, "InputObject", crate::remembered::Handed::of(&self.input_object, &self.piped_line))?;
            let text: &[u8] = read.bytes();
            // A mapped file answers as bytes, as a file's spans count them.
            let in_bytes = read.as_bytes();
            let given = trex::spill::Bytes::from(text);
            let (reading, warning) = reading_of(&given, "the input", lens, shapes, &[])?;
            report_reading(ps, &reading, warning.as_deref(), "the input")?;
            if self.supertokens {
                return ps.write(self.pager.page(units_of_reading(&reading, text, in_bytes, "")?));
            }
            return ps.write(self.pager.page(tokens_of(&reading, text, in_bytes, in_bytes, shapes, self.include_whitespace, "")?));
        }
        for path in &self.path {
            crate::input::refuse_named("Path", path)?;
        }
        let named: Vec<std::path::PathBuf> =
            resolved(ps, &self.path, false)?.into_iter().map(std::path::PathBuf::from).collect();
        let stored = trex::files::WalkOptions { contents: trex::files::Contents::Stored, ..trex::files::WalkOptions::default() };
        let mut inputs = files_of(ps, &self.path, false, &stored)?;
        while let Some(source) = next_file(ps, &mut inputs)? {
            if self.pager.is_full() {
                break;
            }
            if source == trex::files::Source::Stdin {
                continue;
            }
            let shown = source.name();
            let raw = match trex::files::read_bytes(&source) {
                Ok(raw) => raw,
                Err(e) => {
                    ps.write_error(&crate::common::read_err(&shown, e))?;
                    continue;
                }
            };
            let (member, fields): (&str, &[trex::detect::Field]) = match &source {
                trex::files::Source::Member { path, fields, .. } => (path, fields),
                trex::files::Source::File(_) | trex::files::Source::Stdin => ("", &[]),
            };
            let (reading, warning) = reading_of(&raw, &shown, lens, shapes, fields)?;
            let refused = !self.binary && !reading.binary && trex::files::is_binary(&reading.bytes);
            // A walk passes over a file it refuses without a word; a file
            // named outright is named in a warning, as Select-TrexMatch
            // names one. A member of an archive is one the walk found.
            if refused && !matches!(&source, trex::files::Source::File(path) if named.contains(path)) {
                continue;
            }
            report_reading(ps, &reading, warning.as_deref(), &shown)?;
            if refused {
                let what = trex::detect::detect(&reading.bytes).types[0].what;
                ps.warning(&format!("{shown} reads as {what}, which holds a NUL byte; -Binary reads it"))?;
                continue;
            }
            if self.supertokens {
                ps.write(self.pager.page(units_of_reading(&reading, &raw, true, member)?))?;
                continue;
            }
            ps.write(self.pager.page(tokens_of(&reading, &raw, true, false, shapes, self.include_whitespace, member)?))?;
        }
        Ok(())
    }

    fn end(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        self.pager.finish(ps)
    }
}

/// One type the bytes read as, with the evidence for it.
#[psclass(name = "Trex.DetectedType", show = "{Name}")]
#[derive(Clone, Default)]
pub struct TrexDetectedType {
    /// The type's name: `png`, `json`, `text` and the rest.
    pub name: String,
    /// What the type is, in a few words.
    pub what: String,
    /// The category of data it is: `text`, `audio`, `music`, `image`,
    /// `video`, `model`, `code`, `executable`, `document`, `database`,
    /// `archive`, `compressed`, `encoded`, `random`, `font` or `data`.
    pub category: String,
    /// How strongly the evidence supports it, strongest first: `read`,
    /// `confirmed`, `signature`, `measured` or `structure`.
    pub strength: String,
    /// What its header or its structure says about the bytes, under the names
    /// its category documents: an ordered dictionary of integers, numbers,
    /// strings and booleans.
    pub fields: PsObject,
    /// The readings that point to it, each a short phrase whose offsets count
    /// bytes from the start of the bytes the type was read in.
    pub evidence: Vec<String>,
    /// The lens that reads the type; `$null` where TREX has none.
    pub lens: PsObject,
    /// What the lens unwraps the bytes into, a Trex.Detection counted in
    /// bytes; `$null` where the lens unwraps nothing.
    pub inner: PsObject,
}

/// A region of an input that reads as a type of its own.
#[psclass(name = "Trex.DetectedRegion", show = "{Start}+{Length}")]
#[derive(Clone, Default)]
pub struct TrexDetectedRegion {
    /// Where it starts, in UTF-16 code units of a string and bytes of a file.
    pub start: i64,
    /// How long it is, in the same units.
    pub length: i64,
    /// The types it reads as, strongest first.
    pub types: Vec<TrexDetectedType>,
    /// The regions found inside it that read as a type of their own, in the
    /// order they start.
    pub regions: Vec<TrexDetectedRegion>,
}

/// What an input is.
#[psclass(name = "Trex.Detection")]
#[derive(Clone, Default)]
pub struct TrexDetection {
    /// The file read; `$null` for a string.
    pub path: PsObject,
    /// How long the input is, in UTF-16 code units of a string and bytes of a
    /// file.
    pub length: i64,
    /// The types the whole input reads as, strongest first; the last says
    /// whether it is text or binary data.
    pub types: Vec<TrexDetectedType>,
    /// The regions of the input in order, every unit in one; empty where the
    /// whole input is one region with no other inside it.
    pub regions: Vec<TrexDetectedRegion>,
    /// The lines `trex detect` prints for the input, its offsets counting
    /// bytes.
    pub lines: Vec<String>,
}

/// `t` as a Trex.DetectedType; what its lens unwraps is counted in bytes.
fn detected_type(t: &trex::detect::DetectedType) -> PsResult<TrexDetectedType> {
    let inner = match &t.inner {
        Some(found) => detection_of(found, &mut Offsets::new(&[], OffsetUnit::Bytes), None)?.into_ps()?,
        None => PsObject::default(),
    };
    let lens = match t.lens {
        Some(lens) => lens.into_ps()?,
        None => PsObject::default(),
    };
    let fields = PsHashtable(PsType::from_name("System.Collections.Specialized.OrderedDictionary").new(&[])?);
    for f in &t.fields {
        let value = match &f.value {
            trex::detect::FieldValue::Integer(n) if *n <= i64::MAX as u64 => (*n as i64).into_ps()?,
            trex::detect::FieldValue::Integer(n) => (*n).into_ps()?,
            trex::detect::FieldValue::Number(v) => (*v).into_ps()?,
            trex::detect::FieldValue::Text(s) => s.as_str().into_ps()?,
            trex::detect::FieldValue::Flag(b) => (*b).into_ps()?,
        };
        fields.set(f.name, value)?;
    }
    Ok(TrexDetectedType {
        name: t.name.to_string(),
        what: t.what.to_string(),
        category: t.category.label().to_string(),
        strength: t.strength.label().to_string(),
        fields: fields.into_ps()?,
        evidence: t.evidence.clone(),
        lens,
        inner,
    })
}

/// `found` as a Trex.Detection of the file at `path`, or of a string where
/// that is `None`, the length and each region read through `units`.
/// `r` as a Trex.DetectedRegion, its span and the spans of the regions
/// inside it read through `units`.
fn region_of(r: &trex::detect::DetectedRegion, units: &mut Offsets<'_>) -> PsResult<TrexDetectedRegion> {
    let (start, end) = (units.at(r.start), units.at(r.end));
    let types = r.types.iter().map(detected_type).collect::<PsResult<Vec<_>>>()?;
    let regions = r.regions.iter().map(|inner| region_of(inner, units)).collect::<PsResult<Vec<_>>>()?;
    Ok(TrexDetectedRegion { start: start as i64, length: (end - start) as i64, types, regions })
}

fn detection_of(found: &trex::detect::Detection, units: &mut Offsets<'_>, path: Option<String>) -> PsResult<TrexDetection> {
    let types = found.types.iter().map(detected_type).collect::<PsResult<Vec<_>>>()?;
    let regions = found.regions.iter().map(|r| region_of(r, units)).collect::<PsResult<Vec<_>>>()?;
    Ok(TrexDetection {
        path: match path {
            Some(path) => path.into_ps()?,
            None => PsObject::default(),
        },
        length: units.at(found.len) as i64,
        types,
        regions,
        lines: found.lines(),
    })
}

/// Reports what an input is: the types its bytes read as, strongest first,
/// each with its evidence and the lens that reads it, and the regions inside
/// it that read as a type of their own.
///
/// A string is read as its UTF-8 bytes. A file is read as its bytes are,
/// binary included, and a directory is walked as Select-TrexMatch walks one;
/// -Hidden and -NoIgnore read what the walk skips. A container the walk
/// opens, an archive, an executable, a database or a media file, is
/// detected as itself and then as each of its members, unless -NoOpen reads
/// it as one input. Start and Length count UTF-16 code units of a string and
/// bytes of a file; the evidence, and what a lens unwraps, count bytes.
///
/// -AsJob takes every input first and then detects them all in one job that
/// Get-Job, Wait-Job, Receive-Job and Stop-Job work on, and the command
/// returns the job when its input ends.
///
/// # Examples
/// Get-TrexDetection 'TTEuNSAtLjU='
/// Get-TrexDetection -Path ./downloads | Select-Object Path, @{ n = 'Type'; e = { $_.Types[0].Name } }
/// Get-TrexDetection -Path ./downloads -AsJob | Wait-Job | Receive-Job
#[cmdlet(verb = "Get", noun = "TrexDetection", alias = "Get-TxDetection", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/records/#get-trexdetection", default_parameter_set = "Piped", as_job, output = ["Trex.Detection"])]
#[derive(Default)]
pub struct GetTrexDetection {
    /// The text to read; each string piped in is read on its own.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to read, as the string it was made
    /// from: its text is not copied, and the detection reads what the input
    /// keeps and keeps what it makes. Each input piped in is read on its own.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to read; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Reads hidden files and directories a walk would skip.
    #[param(set = "Path")]
    pub hidden: bool,
    /// Reads files an ignore rule excludes.
    #[param(set = "Path")]
    pub no_ignore: bool,
    /// Reads an archive, an executable or another container as one input,
    /// without its members. Otherwise a container is one input and then each
    /// of its members another, named a.zip/dir/file or app.exe/.text.
    #[param(set = "Path")]
    pub no_open: bool,
    /// Whether -AsJob was given, read once before input arrives.
    in_job: bool,
    /// The inputs taken for the job -AsJob starts once input ends.
    gathered: Vec<Detecting>,
}

/// One input Get-TrexDetection -AsJob takes for its job.
enum Detecting {
    /// A string, or a Trex.Input, as the module remembers it.
    Given(crate::remembered::Remembered),
    /// The files and directories -Path names, wildcards expanded.
    Paths(Vec<String>),
}

impl GetTrexDetection {
    /// The walk -Path reads: a container opened unless -NoOpen, and read
    /// whole before its members.
    fn walk(&self) -> trex::files::WalkOptions {
        trex::files::WalkOptions {
            hidden: self.hidden,
            no_ignore: self.no_ignore,
            no_open: self.no_open,
            whole_first: true,
            contents: trex::files::Contents::Stored,
            ..trex::files::WalkOptions::default()
        }
    }
}

/// Writes to `out` the detection of a string or a Trex.Input: the work of
/// Get-TrexDetection for one input, which runs on the pipeline's thread or on
/// a job's.
fn detect_given(out: &impl Streams, given: &crate::remembered::Remembered) -> PsResult<()> {
    match given {
        crate::remembered::Remembered::Kept(kept) => {
            let found = trex::detect::detect_in(&kept.whole());
            // A mapped file answers as bytes, as a file read by path does.
            let mut units = if kept.as_bytes() {
                Offsets::new(kept.bytes(), OffsetUnit::Bytes)
            } else {
                units_of(kept.bytes())
            };
            out.write(detection_of(&found, &mut units, None)?)
        }
        crate::remembered::Remembered::Plain(own) => {
            let bytes = own.as_bytes();
            out.write(detection_of(&trex::detect::detect(bytes), &mut units_of(bytes), None)?)
        }
    }
}

/// Walks `paths` and writes to `out` the detection of each file and member
/// the walk reads: the work of Get-TrexDetection -Path, which runs on the
/// pipeline's thread or on a job's. The bytes are kept as
/// [`trex::files::read_bytes`] keeps them: in memory where they fit, else
/// copied once into a spill file, and a member's bytes are the ones it was
/// read with, shared.
fn detect_paths(out: &impl Streams, paths: &[String], walk: &trex::files::WalkOptions) -> PsResult<()> {
    let mut inputs = walk_of(out, paths, walk)?;
    while let Some(source) = next_file(out, &mut inputs)? {
        if out.stopping() {
            return Ok(());
        }
        if source == trex::files::Source::Stdin {
            continue;
        }
        let shown = source.name();
        match trex::files::read_bytes(&source) {
            Ok(bytes) => {
                let found = match &source {
                    trex::files::Source::Member { fields, .. } => trex::detect::detect_member(&bytes, fields),
                    _ => trex::detect::detect(&bytes),
                };
                out.write(detection_of(&found, &mut Offsets::new(&bytes, OffsetUnit::Bytes), Some(shown))?)?;
            }
            Err(e) => out.write_error(&crate::common::read_err(&shown, e))?,
        }
    }
    Ok(())
}

impl Cmdlet for GetTrexDetection {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        self.in_job = ps.as_job()?;
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        if self.input.is_some() || self.path.is_empty() {
            let given = crate::remembered::given_or_read(&self.input, "InputObject", crate::remembered::Handed::of(&self.input_object, &self.piped_line))?;
            if self.in_job {
                self.gathered.push(Detecting::Given(given));
                return Ok(());
            }
            return detect_given(ps, &given);
        }
        // Wildcards expand here: only the pipeline's thread reads the
        // provider, and a job's cannot.
        let paths = resolved(ps, &self.path, false)?;
        if self.in_job {
            self.gathered.push(Detecting::Paths(paths));
            return Ok(());
        }
        detect_paths(ps, &paths, &self.walk())
    }

    fn end(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        if !self.in_job || self.gathered.is_empty() {
            return Ok(());
        }
        let (gathered, walk) = (std::mem::take(&mut self.gathered), self.walk());
        let job = ps.start_job(Some("TrexDetection"), move |job| {
            for given in &gathered {
                if job.stopping() {
                    return Ok(());
                }
                match given {
                    Detecting::Given(given) => detect_given(job, given)?,
                    Detecting::Paths(paths) => detect_paths(job, paths, &walk)?,
                }
            }
            Ok(())
        })?;
        ps.write_object(&job)
    }
}

/// One record of an input.
#[psclass(name = "Trex.Record")]
#[derive(Clone, Default)]
pub struct TrexRecord {
    /// The record's text.
    pub text: String,
    /// Where it starts in the input, in UTF-16 code units.
    pub start: i64,
    /// How many UTF-16 code units it spans.
    pub length: i64,
}

/// Splits an input into records: lines, paragraphs, blocks, or the other
/// units TREX reads a record as.
///
/// -Record takes `line`, `paragraph`, `file`, `period`, `seam`, `bind`,
/// `auto`, `texture`, `shape`, `block` or `unit`, as the `trex` command's
/// --record does.
///
/// # Examples
/// Get-TrexRecord (Get-Content ./notes.txt -Raw) -Record paragraph
/// Get-TrexRecord $log -Record auto | Select-Object -First 3
#[cmdlet(verb = "Get", noun = "TrexRecord", alias = "Get-TxRecord", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/records/#get-trexrecord", default_parameter_set = "Piped", output = ["Trex.Record"])]
#[derive(Default)]
pub struct GetTrexRecord {
    /// The text to split.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to split, as the string it was made
    /// from, its text not copied; each input piped in is split on its own.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// What a record is; `line` when absent.
    #[param(position = 1)]
    pub record: Option<String>,
}

impl Cmdlet for GetTrexRecord {
    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let name = match &self.record {
            Some(u) => u.clone(),
            None => "line".to_string(),
        };
        let unit = trex::records::RecordUnit::parse(&name).map_err(|e| arg_err("TrexRecordUnit", e))?;
        let read = crate::remembered::given_or_read(&self.input, "InputObject", crate::remembered::Handed::of(&self.input_object, &self.piped_line))?;
        let bytes: &[u8] = read.bytes();
        let mut units = if read.as_bytes() { Offsets::new(bytes, OffsetUnit::Bytes) } else { units_of(bytes) };
        let mut out = Vec::new();
        for (s, e) in unit.records(bytes).map_err(crate::common::records_err)? {
            let us = units.at(s);
            let ue = units.at(e);
            out.push(TrexRecord {
                text: String::from_utf8_lossy(&bytes[s..e]).into_owned(),
                start: us as i64,
                length: (ue - us) as i64,
            });
        }
        ps.write(out)
    }
}

/// One record shape: the records that share a sequence of token kinds, with
/// the positions that differ written as their kind.
#[psclass(name = "Trex.RecordShape")]
#[derive(Clone, Default)]
pub struct TrexRecordShape {
    /// How many records have this shape.
    pub count: i64,
    /// The shape with its differing positions written as `<kind>`.
    pub readable: String,
    /// The shape as a TREX pattern that matches its records.
    pub pattern: String,
    /// Whether the shape covers fewer records than the cut.
    pub rare: bool,
    /// With -Against, whether no template of the other input would accept
    /// these records; `$null` where nothing was compared.
    pub novel: PsObject,
    /// The records of this shape, counted from 0.
    pub records: Vec<i64>,
    /// How many records of the input had a shape at all, the total a share
    /// such as `-Cut 1%` is taken of.
    pub covered: i64,
}

/// Adds `text` to one stream of inputs, a newline between two where the
/// first does not end in one, so the records of one never run into the
/// next's.
fn append_input(stream: &mut Vec<u8>, text: &[u8]) {
    if !stream.is_empty() && !stream.ends_with(b"\n") {
        stream.push(b'\n');
    }
    stream.extend_from_slice(text);
}

/// Lists the record shapes an input repeats, most frequent first: each
/// distinct sequence of token kinds once, with how many records have it.
///
/// A position whose text differs across the records is written as its kind, or
/// as its name for a token that the session or -Library declares.
/// A record is a line unless -Record, -RecordStart or -RecordSpan says what
/// it is, and every string piped in, or every file named, is read as one
/// stream. -Rare keeps only the shapes that cover fewer records than the
/// cut: the mean when -Cut is absent, a count such as `5`, or a share such
/// as `1%`. -Against reads other inputs the same way and marks each shape
/// novel where no shape of theirs would accept its records, and -Novel
/// keeps only those.
///
/// -Head, -Tail and -Lines read only the first records of each input, its
/// last, or a range of them, counted in the unit a record is; -First and
/// -Last are -Head and -Tail. -Against reads its inputs whole. A file named
/// outright that holds a NUL byte is left unread and named in a warning,
/// unless -Binary asks for it; a walk passes over one.
///
/// # Examples
/// Get-TrexRecordShape -Path ./app.log | Select-Object -First 5
/// Get-TrexRecordShape -Path ./app.log -Rare -Cut 1%
/// Get-TrexRecordShape -Path ./today.log -Against ./yesterday.log -Novel
/// Get-TrexRecordShape -Path ./server.log -RecordStart '\T'
/// Get-TrexRecordShape -Path ./app.log -Tail 10000 -Against ./app.log.1 -Novel
#[cmdlet(verb = "Get", noun = "TrexRecordShape", alias = "Get-TxRecordShape", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/records/#get-trexrecordshape", default_parameter_set = "Piped", output = ["Trex.RecordShape"])]
#[derive(Default)]
pub struct GetTrexRecordShape {
    /// The text to read; every string piped in is read into one stream.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput, read as the string it was made from
    /// into the one stream, as every input piped in is.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to read as one stream; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to read as one stream, read as written, as
    /// Get-ChildItem pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// What a record is: a line when absent, or a unit Find-TrexRecord
    /// reads, such as `paragraph`, `file` or `block`.
    #[param]
    pub record: Option<String>,
    /// A pattern whose every match starts a record that runs to the next.
    #[param]
    pub record_start: Option<PsObject>,
    /// A pattern whose every match is a record.
    #[param]
    pub record_span: Option<PsObject>,
    /// Files or directories whose records each shape is compared with, read
    /// as one stream as the input is.
    #[param]
    pub against: Vec<String>,
    /// Writes only the shapes no shape of -Against would accept.
    #[param]
    pub novel: bool,
    /// Writes only the rare shapes.
    #[param]
    pub rare: bool,
    /// The cut below which a shape is rare: a count, a share such as `1%`,
    /// or `mean`.
    #[param]
    pub cut: Option<String>,
    /// Reads hidden files and directories a walk would skip.
    #[param]
    pub hidden: bool,
    /// Reads files an ignore rule excludes.
    #[param]
    pub no_ignore: bool,
    /// Reads an archive, a compressed file or an executable as the bytes that
    /// it is. Otherwise a compressed file is the text inside it, and each
    /// member of the others is an input of its own, named a.zip/dir/file or
    /// app.exe/.text.
    #[param]
    pub no_open: bool,
    /// Reads files that hold a NUL byte, which a walk treats as binary.
    #[param]
    pub binary: bool,
    /// The declared tokens of the text, each of which has its name in Readable
    /// and Pattern, in place of the session's. A record pattern can use them too.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    /// Reads the first this many records of each input, reading a file no
    /// further.
    #[param(alias = ["First"])]
    pub head: Option<u32>,
    /// Reads the last this many records of each input, reading a file
    /// backward from its end.
    #[param(alias = ["Last"])]
    pub tail: Option<u32>,
    /// Reads a range of records of each input, counted from one:
    /// `"100..200"`, `"100.."`, `"..200"`, `"7"`, or PowerShell's `100..200`.
    #[param]
    pub lines: Option<PsObject>,
    records: Option<trex::records::RecordUnit>,
    rarity: Option<trex::templates::Rarity>,
    window: Option<trex::window::Select>,
    stream: Vec<u8>,
}

impl GetTrexRecordShape {
    fn walk(&self) -> trex::files::WalkOptions {
        trex::files::WalkOptions {
            hidden: self.hidden,
            no_ignore: self.no_ignore,
            no_open: self.no_open,
            contents: trex::files::Contents::for_search(self.binary),
            ..trex::files::WalkOptions::default()
        }
    }

    /// The unit a record is.
    fn unit(&self) -> PsResult<&trex::records::RecordUnit> {
        self.records.as_ref().ok_or_else(|| arg_err("TrexRecordUnit", "the record unit was not read"))
    }

    /// The files `paths` name read into `stream`, each after the last, each
    /// cut to the records `select` names where it names some.
    fn read_into(
        &self,
        ps: &Pipeline<'_>,
        paths: &[String],
        literal: bool,
        select: Option<trex::window::Select>,
        stream: &mut Vec<u8>,
    ) -> PsResult<()> {
        let unit = self.unit()?;
        let named: Vec<std::path::PathBuf> =
            resolved(ps, paths, literal)?.into_iter().map(std::path::PathBuf::from).collect();
        let mut inputs = files_of(ps, paths, literal, &self.walk())?;
        while let Some(source) = next_file(ps, &mut inputs)? {
            if ps.stopping() {
                break;
            }
            if source == trex::files::Source::Stdin {
                continue;
            }
            match crate::window::read_source(&source, select, unit, self.binary, false, None) {
                Ok(Some(read)) => append_input(stream, &read.bytes),
                // A file named outright that holds a NUL byte is named in a
                // warning, as Select-TrexMatch names one; a walk passes over
                // one, every member of an archive among them.
                Ok(None) => {
                    if source.whole_file().is_some_and(|file| named.iter().any(|name| name == file)) {
                        ps.warning(&crate::common::binary_notice(&source.name()))?;
                    }
                }
                Err(e) => ps.write_error(&crate::common::going_on(e))?,
            }
        }
        Ok(())
    }
}

impl Cmdlet for GetTrexRecordShape {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        if self.novel && self.against.is_empty() {
            return Err(arg_err("TrexNovel", "-Novel keeps the shapes no shape of -Against accepts; give -Against"));
        }
        self.rarity = Some(match &self.cut {
            Some(spec) => trex::templates::Rarity::parse(spec).map_err(|e| arg_err("TrexCut", e))?,
            None => trex::templates::Rarity::Mean,
        });
        self.records = Some(record_unit(ps, &self.record, &self.record_start, &self.record_span, &self.library, None)?);
        self.window = crate::window::select_of(self.head, self.tail, &self.lines)?;
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let mut stream = std::mem::take(&mut self.stream);
        if self.path.is_empty() && self.literal_path.is_empty() {
            let read = match crate::remembered::given_or_read(&self.input, "InputObject", crate::remembered::Handed::of(&self.input_object, &self.piped_line))? {
                crate::remembered::Remembered::Kept(kept) => crate::window::Read::of_kept(kept, self.window, self.unit()?)?,
                crate::remembered::Remembered::Plain(own) => crate::window::Read::of_text(&own, self.window, self.unit()?)?,
            };
            append_input(&mut stream, &read.bytes);
        } else if self.literal_path.is_empty() {
            self.read_into(ps, &self.path, false, self.window, &mut stream)?;
        } else {
            self.read_into(ps, &self.literal_path, true, self.window, &mut stream)?;
        }
        self.stream = stream;
        Ok(())
    }

    fn end(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        crate::notes::write(ps)?;
        let (Some(unit), Some(cut)) = (&self.records, self.rarity) else {
            return Ok(());
        };
        let shapes = atoms_for(ps, &self.library)?;
        let mine = |bytes: &[u8]| -> PsResult<trex::templates::Mining> {
            let records = unit.records(bytes).map_err(crate::common::records_err)?;
            Ok(trex::templates::Mining::mine_parts(bytes, &records, &shapes))
        };
        let mining = mine(&self.stream)?;
        let shared: Option<Vec<bool>> = if self.against.is_empty() {
            None
        } else {
            let mut other = Vec::new();
            self.read_into(ps, &self.against, false, None, &mut other)?;
            Some(mining.shared_with(&mine(&other)?))
        };
        let covered = mining.covered() as i64;
        let mut shapes = Vec::with_capacity(mining.templates.len());
        for (i, t) in mining.templates.iter().enumerate() {
            let rare = mining.is_rare(i, cut);
            let novel = shared.as_ref().map(|s| !s[i]);
            if (self.rare && !rare) || (self.novel && novel != Some(true)) {
                continue;
            }
            shapes.push(TrexRecordShape {
                count: t.count() as i64,
                readable: t.readable(),
                pattern: t.pattern(),
                rare,
                novel: match novel {
                    Some(n) => n.into_ps()?,
                    None => PsObject::default(),
                },
                records: t.records.iter().map(|&r| r as i64).collect(),
                covered,
            });
        }
        shapes.sort_by_key(|s| std::cmp::Reverse(s.count));
        ps.write(shapes)
    }
}

/// One field of a built pattern.
#[psclass(name = "Trex.BuiltField", show = "{Name}")]
#[derive(Clone, Default)]
pub struct TrexBuiltField {
    /// The capture's name.
    pub name: String,
    /// The accessor a template writes after the capture where the field is
    /// part of one token, `host` of a URL; `$null` otherwise.
    pub accessor: PsObject,
    /// The type a mark gave the field as the mark writes it, `int` for
    /// `{[int]age:6}`, which its values are cast to; `$null` where none.
    pub type_name: PsObject,
    /// Whether a mark writes the field `{name*:text}`, so a line with it
    /// begins a record.
    pub starts_record: bool,
    /// Whether a line marks the field more than once, so its value is every
    /// text marked for it, in order, as an array.
    pub list: bool,
    /// Whether the field is inside records a line repeats, so a row has all
    /// its values as an array and each record has one.
    pub repeats: bool,
    /// The name of the field whose mark contains this one's, whose value
    /// then contains this field's under its last name part; `$null` at the
    /// top.
    pub parent: PsObject,
    /// How a report template writes the field.
    pub template: String,
}

/// One shape of the lines a built pattern reads: a branch of the pattern.
#[psclass(name = "Trex.BuiltShape", show = "{Pattern}")]
#[derive(Clone, Default)]
pub struct TrexBuiltShape {
    /// The branch.
    pub pattern: String,
    /// The indexes in Rows of the lines of this shape.
    pub lines: Vec<i64>,
    /// How the shape reaches each field, by name: `marked`, `missing`, or
    /// the index in Shapes of the shape whose literals place it here.
    pub reach: PsObject,
}

/// A pattern built for named fields, with the report on it. Its string form
/// is the pattern.
#[psclass(name = "Trex.BuiltPattern", show = "{Pattern}")]
#[derive(Clone, Default)]
pub struct TrexBuiltPattern {
    /// The pattern, one branch per shape.
    pub pattern: String,
    /// A report template writing every field, tab-separated.
    pub format: String,
    /// The pattern as a file -PatternFile and `trex lib` read, its `fields`
    /// line keeping each field's type, record start, accessor and order, so
    /// `\{extract}` read under it after Import-TrexAtom writes the objects
    /// this pattern writes.
    pub file: String,
    /// The shapes -MintShapes declared, each a line of File, `shape kb =
    /// `KB[0-9]{7}``; the pattern reads only under them, as
    /// ConvertFrom-TrexText reads it.
    pub declarations: Vec<String>,
    /// Each field whose every value is in a value class of the library,
    /// where no counter-example called for one, as `field: \{class} ...`;
    /// a -NotExample one of them refuses prints it in the pattern.
    pub suggestions: Vec<String>,
    /// The fields, in the order first marked or named.
    pub fields: Vec<TrexBuiltField>,
    /// The shapes, in the order of their branches in the pattern.
    pub shapes: Vec<TrexBuiltShape>,
    /// Each line: its Line index, the index of its Shape (`$null` for a
    /// line with no token), its Text, and Values, each field's value by
    /// name (an array of strings for a list field, a hashtable of Text and
    /// the fields inside for a field containing others), `$null` where the
    /// line does not have it.
    pub rows: Vec<PsObject>,
    /// Each record: the indexes in Rows of its Lines, and Values, each
    /// field's first value among them by name, and for a field containing the
    /// one that begins the record, as a mark spanning lines does, its text on
    /// each line joined with a newline. A line with a field that begins a
    /// record begins one and the lines after it join it; with no such field,
    /// each line is one. The records of the marked examples come first; one
    /// that the input has too is listed once, among the records of the input.
    pub records: Vec<PsObject>,
}

impl TrexBuiltPattern {
    fn of(built: &trex::infer::build::Built) -> PsResult<Self> {
        use trex::infer::build::Reach;

        let or_null = |v: Option<&str>| -> PsResult<PsObject> {
            match v {
                Some(v) => v.into_ps(),
                None => Ok(PsObject::default()),
            }
        };
        let mut fields = Vec::with_capacity(built.fields.len());
        for f in &built.fields {
            fields.push(TrexBuiltField {
                name: f.name.clone(),
                accessor: or_null(f.accessor.as_deref())?,
                type_name: or_null(f.type_name.as_deref())?,
                starts_record: f.starts_record,
                list: f.list,
                repeats: f.repeats,
                parent: or_null(f.parent.map(|p| built.fields[p].name.as_str()))?,
                template: f.template.clone(),
            });
        }
        let mut shapes = Vec::with_capacity(built.shapes.len());
        for s in &built.shapes {
            let reach = PsHashtable::new()?;
            for (f, r) in built.fields.iter().zip(&s.reach) {
                let value = match r {
                    Reach::Marked => "marked".into_ps()?,
                    Reach::Anchored(from) => (*from as i64).into_ps()?,
                    Reach::Missing => "missing".into_ps()?,
                };
                reach.set(&f.name, value)?;
            }
            shapes.push(TrexBuiltShape {
                pattern: s.pattern.clone(),
                lines: s.lines.iter().map(|&l| l as i64).collect(),
                reach: reach.into_ps()?,
            });
        }
        let table = |values: &[Option<Value>]| values_table(built, values, None);
        let mut records = Vec::with_capacity(built.records.len());
        for r in &built.records {
            let record = pwrs::object::new_psobject("Trex.BuiltRecord");
            let lines: Vec<i64> = r.lines.iter().map(|&l| l as i64).collect();
            pwrs::object::add_note(&record, "Lines", lines.into_ps()?)?;
            pwrs::object::add_note(&record, "Values", table(&r.values)?)?;
            records.push(record);
        }
        let mut rows = Vec::with_capacity(built.rows.len());
        for (i, r) in built.rows.iter().enumerate() {
            let values = table(&r.values)?;
            let row = pwrs::object::new_psobject("Trex.BuiltRow");
            pwrs::object::add_note(&row, "Line", (i as i64).into_ps()?)?;
            let shape = match r.shape {
                Some(s) => (s as i64).into_ps()?,
                None => PsObject::default(),
            };
            pwrs::object::add_note(&row, "Shape", shape)?;
            pwrs::object::add_note(&row, "Text", r.text.as_str().into_ps()?)?;
            pwrs::object::add_note(&row, "Values", values)?;
            rows.push(row);
        }
        Ok(TrexBuiltPattern {
            pattern: built.pattern.clone(),
            format: built.format(),
            file: built.file(),
            declarations: built.declarations.clone(),
            suggestions: built
                .suggestions
                .iter()
                .map(|(field, classes)| {
                    let atoms: Vec<String> = classes.iter().map(|c| format!("\\{{{c}}}")).collect();
                    format!("{field}: {}", atoms.join(" "))
                })
                .collect(),
            fields,
            shapes,
            rows,
            records,
        })
    }
}

/// `values`, one per field of `built` in order, as a hashtable of the fields
/// inside `parent` (at the top where it is `None`) by their keys: a string,
/// a string array for a list field, `$null` where absent, and for a field
/// containing others a hashtable of its Text and theirs.
fn values_table(built: &trex::infer::build::Built, values: &[Option<Value>], parent: Option<usize>) -> PsResult<PsObject> {
    let table = PsHashtable::new()?;
    for f in built.inside(parent) {
        let one = match &values[f] {
            Some(Value::One(one)) => one.as_str().into_ps()?,
            Some(Value::Many(many)) => many.clone().into_ps()?,
            None => PsObject::default(),
        };
        let value = if values[f].is_some() && !built.inside(Some(f)).is_empty() {
            let inner = PsHashtable::from_ps(&values_table(built, values, Some(f))?)?;
            inner.set("Text", one)?;
            inner.into_ps()?
        } else {
            one
        };
        table.set(built.fields[f].key(), value)?;
    }
    table.into_ps()
}

/// Each field -Field names with the values given for it: a dictionary of a
/// name and a value, or several, each written as its text. An ordered
/// dictionary keeps its order; a hashtable, which has none, is read in the
/// order of its names.
fn hints_of(field: Option<&PsObject>) -> PsResult<Vec<(String, Vec<String>)>> {
    let Some(field) = field else { return Ok(Vec::new()) };
    let text = |v: &PsObject| String::from_ps(&v.call("ToString", &[])?);
    let table = PsHashtable::from_ps(field)?;
    let mut names = table.keys()?;
    if field.type_name()? == "System.Collections.Hashtable" {
        names.sort();
    }
    let mut hints = Vec::with_capacity(names.len());
    for name in names {
        let value = table.get(&name)?;
        let values = if value.type_name()?.ends_with("[]") {
            Vec::<PsObject>::from_ps(&value)?.iter().map(text).collect::<PsResult<Vec<_>>>()?
        } else {
            vec![text(&value)?]
        };
        hints.push((name, values));
    }
    Ok(hints)
}

/// How the builder builds a pattern beside the lines and fields it is
/// given.
#[derive(Clone, Copy, Default)]
struct How {
    /// Whether the lines themselves read in the markup.
    marks_in_lines: bool,
    /// Whether a match may start and end inside a longer line.
    unanchored: bool,
    /// How a shared byte shape is spelled.
    mint: trex::infer::build::Mint,
}

impl How {
    /// The mint -NoMint and -MintShapes ask for; both is refused.
    fn mint_of(no_mint: bool, mint_shapes: bool) -> PsResult<trex::infer::build::Mint> {
        match (no_mint, mint_shapes) {
            (true, true) => Err(arg_err("TrexMint", "-NoMint and -MintShapes ask for opposite spellings; give one")),
            (true, false) => Ok(trex::infer::build::Mint::Off),
            (false, true) => Ok(trex::infer::build::Mint::Shapes),
            (false, false) => Ok(trex::infer::build::Mint::Inline),
        }
    }
}

/// The pattern the builder makes of the lines of `lines`, lexed under
/// `shapes`: `marked` lines with each value written `{name:text}`, fields
/// named by value, and marks read in the lines themselves where `how` says.
/// A text of several lines is read as its lines, as ConvertFrom-String
/// reads one.
fn build_pattern(
    lines: &[String],
    counters: &[String],
    marked: &[String],
    hints: &[(String, Vec<String>)],
    how: How,
    shapes: &trex::ShapeSet,
) -> PsResult<trex::infer::build::Built> {
    let How { marks_in_lines, unanchored, mint } = how;
    let read = |src: &str| {
        trex::infer::marks::parse(src)
            .map_err(|e| arg_err("TrexMark", format!("{src:?}: column {}: {}", e.col, e.msg)))
    };
    let mut marks: Vec<trex::infer::marks::Marked> = Vec::new();
    for template in marked {
        let lines = trex::infer::marks::parse_lines(template).map_err(|(n, e)| {
            arg_err("TrexMark", format!("{template:?}: line {}: column {}: {}", n + 1, e.col, e.msg))
        })?;
        marks.extend(lines);
    }
    let mut data: Vec<String> = Vec::with_capacity(lines.len());
    let split = lines.iter().flat_map(|text| text.split('\n')).map(|l| l.strip_suffix('\r').unwrap_or(l));
    for line in split {
        let line = &line.to_string();
        if !marks_in_lines {
            data.push(line.clone());
            continue;
        }
        let m = read(line)?;
        if m.marks.is_empty() {
            data.push(m.text);
        } else {
            marks.push(m);
        }
    }
    let spec = trex::infer::build::Spec { lines: &data, marked: &marks, hints, counters, shapes, unanchored, mint };
    trex::infer::build::build(&spec).map_err(|e| arg_err("TrexBuild", e.to_string()))
}

/// Infers the most specific TREX pattern every example matches, verified
/// against each.
///
/// Examples piped in are gathered and the pattern is written once, after
/// the last. -NotExample gives texts the pattern must not match, which is
/// what lets a position report a range of values rather than its kind.
///
/// With -Marked, -Field or -MarksInLines it builds the pattern that
/// extracts named fields from every shape of the examples instead, and
/// writes a Trex.BuiltPattern: -Marked gives lines with each value to
/// extract written `{name:text}`, ConvertFrom-String's markup; -Field names
/// a field by a value it takes, or several, found anywhere in the examples;
/// and -MarksInLines reads marks in the examples themselves. The pattern matches
/// whole lines unless -Unanchored, and is verified against every example. A
/// word field whose values share a constant part is spelled as its byte
/// shape, `` `KB[0-9]{7}` `` for KB5031354, unless -NoMint; -MintShapes
/// declares it as a named shape instead, kept in Declarations. The lines are
/// lexed under the session's atoms, or -Library's, so a declared shape is one
/// token the pattern names.
///
/// # Examples
/// 'GET /a 200', 'POST /b 404' | ConvertTo-TrexPattern
/// ConvertTo-TrexPattern -Example 'id=12', 'id=40' -NotExample 'id=x' -Anchored
/// Get-Content titles.txt | ConvertTo-TrexPattern -Marked '{month:2023-10} Cumulative Update ({kb:KB5031354})'
/// ConvertTo-TrexPattern -Example (Get-Content titles.txt) -Field @{ kb = 'KB5031354' }
/// ConvertTo-TrexPattern -Example 'see XYZ-9 now' -Marked 'see {t:AB-12} now' -Library (New-TrexLibrary -Path ./ops.trex)
#[cmdlet(verb = "ConvertTo", noun = "TrexPattern", alias = "ConvertTo-TxPattern", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/records/#convertto-trexpattern", output = ["System.String", "Trex.BuiltPattern"])]
#[derive(Default)]
pub struct ConvertToTrexPattern {
    /// The texts the pattern must match; a blank line among them has no
    /// token and is left out.
    #[param(position = 0, value_from_pipeline)]
    pub example: Vec<String>,
    /// Texts the pattern must not match.
    #[param]
    pub not_example: Vec<String>,
    /// Wraps the pattern so it must match a whole input.
    #[param]
    pub anchored: bool,
    /// Lines with each value to extract written `{name:text}`; given, the
    /// pattern extracts those fields from every shape of the examples.
    #[param]
    pub marked: Vec<String>,
    /// Fields named by value: a dictionary of each field's name and a value
    /// it takes, or several, found anywhere in the examples.
    #[param]
    pub field: Option<PsObject>,
    /// Reads marks inside the examples themselves.
    #[param]
    pub marks_in_lines: bool,
    /// Lets a built pattern's match start and end inside a longer line.
    #[param]
    pub unanchored: bool,
    /// Spells every word field as its kind, with no byte shape.
    #[param]
    pub no_mint: bool,
    /// Declares each word field's byte shape as a named shape the pattern
    /// reads, in place of an inline byte atom.
    #[param]
    pub mint_shapes: bool,
    /// The atoms the lines of a pattern built for fields are lexed under, in
    /// place of the session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    gathered: Vec<String>,
}

impl ConvertToTrexPattern {
    /// Whether a field is named, so a pattern is built for fields.
    fn builds(&self) -> bool {
        !self.marked.is_empty() || self.field.is_some() || self.marks_in_lines
    }
}

impl Cmdlet for ConvertToTrexPattern {
    fn begin(&mut self, _ps: &Pipeline<'_>) -> PsResult<()> {
        if self.library.is_some() && !self.builds() {
            return Err(arg_err(
                "TrexLibrary",
                "-Library lexes the lines of a pattern built for fields; give -Marked, -Field or -MarksInLines",
            ));
        }
        Ok(())
    }

    fn process(&mut self, _ps: &Pipeline<'_>) -> PsResult<()> {
        self.gathered.extend(self.example.iter().cloned());
        Ok(())
    }

    fn end(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        crate::notes::write(ps)?;
        if self.builds() {
            let hints = hints_of(self.field.as_ref())?;
            let shapes = atoms_for(ps, &self.library)?;
            let how = How {
                marks_in_lines: self.marks_in_lines,
                unanchored: self.unanchored,
                mint: How::mint_of(self.no_mint, self.mint_shapes)?,
            };
            let built = build_pattern(&self.gathered, &self.not_example, &self.marked, &hints, how, &shapes)?;
            return ps.write(TrexBuiltPattern::of(&built)?);
        }
        let examples: Vec<&[u8]> = self.gathered.iter().map(String::as_bytes).collect();
        let counters: Vec<&[u8]> = self.not_example.iter().map(String::as_bytes).collect();
        match trex::infer::infer_against(&examples, &counters) {
            Ok(inferred) => ps.write(if self.anchored { inferred.anchored() } else { inferred.pattern().to_string() }),
            Err(e) => Err(arg_err("TrexInfer", e.to_string())),
        }
    }
}

/// What a `Trex.Input` keeps, as the text ConvertFrom-TrexText reads its
/// field values from: its text, or a mapped file's bytes read as text, a
/// byte that is not text read as U+FFFD.
fn read_as_text(kept: &crate::input::Kept) -> std::borrow::Cow<'_, str> {
    match kept.text() {
        Some(text) => std::borrow::Cow::Borrowed(text),
        None => String::from_utf8_lossy(kept.bytes()),
    }
}

/// A pattern and the fields ConvertFrom-TrexText reads from each match, the
/// type each is cast to, and the record the matches read so far make.
struct Reader {
    compiled: crate::pattern::Compiled,
    fields: Vec<trex::infer::build::Field>,
    /// The type each field's values are cast to, resolved once.
    casts: Vec<Option<PsObject>>,
    /// Each field's value in the record still open, while one is.
    record: Option<Vec<Option<Value>>>,
}

impl Reader {
    /// The reader of `compiled` for `fields`, each field's parent the one
    /// its name, up to its last dot, names: `Line` for `Line.n`, as TREX
    /// names a capture inside a capture.
    fn new(compiled: crate::pattern::Compiled, mut fields: Vec<trex::infer::build::Field>) -> PsResult<Reader> {
        for f in 0..fields.len() {
            fields[f].parent = match fields[f].name.rsplit_once('.') {
                Some((outer, _)) => fields.iter().position(|g| g.name == outer),
                None => None,
            };
        }
        let mut casts = Vec::with_capacity(fields.len());
        for field in &fields {
            casts.push(match &field.type_name {
                Some(name) => Some(type_named(name)?),
                None => None,
            });
        }
        Ok(Reader { compiled, fields, casts, record: None })
    }

    /// The reader of a pattern the builder made, compiled against `shapes`
    /// and the shapes it declares.
    fn built(built: &trex::infer::build::Built, shapes: trex::ShapeSet) -> PsResult<Reader> {
        let shapes = declared(shapes, &built.declarations)?;
        Reader::new(crate::pattern::Compiled::new(&built.pattern, shapes)?, built.fields.clone())
    }

    /// The reader of a Trex.BuiltPattern, whose fields keep the accessor
    /// and the type the builder gave them; of `\{name}`, a sub-pattern a
    /// `fields` line gives its fields, which it reads as the builder did; and
    /// of any other Trex.Pattern or source text, whose registers are the
    /// fields as they read.
    fn of(ps: &Pipeline<'_>, given: &PsObject, library: &Option<PsProxy<TrexLibrary>>) -> PsResult<Reader> {
        if given.type_name()? != "Trex.BuiltPattern" {
            let compiled = crate::pattern::pattern_arg(ps, given, library, None)?;
            let fields = trex::infer::build::fields_for(&compiled.source, &compiled.inner, &compiled.shapes);
            return Reader::new(compiled, fields);
        }
        let text_of = |obj: &PsObject, name: &str| -> PsResult<Option<String>> {
            let v = pwrs::object::property(obj, name)?;
            if v.is_null() { Ok(None) } else { Ok(Some(String::from_ps(&v)?)) }
        };
        let pattern = text_of(given, "Pattern")?.ok_or_else(|| arg_err("TrexNoPattern", "the built pattern has none"))?;
        let declarations = Vec::<String>::from_ps(&pwrs::object::property(given, "Declarations")?)?;
        let compiled = crate::pattern::Compiled::new(&pattern, declared(atoms_for(ps, library)?, &declarations)?)?;
        let mut fields = Vec::new();
        for f in Vec::<PsObject>::from_ps(&pwrs::object::property(given, "Fields")?)? {
            let name = text_of(&f, "Name")?.ok_or_else(|| arg_err("TrexField", "a field of the built pattern has no name"))?;
            let type_name = text_of(&f, "TypeName")?;
            fields.push(trex::infer::build::Field {
                accessor: text_of(&f, "Accessor")?,
                template: format!("${{{name}}}"),
                hint: type_name.as_deref().and_then(trex::infer::marks::Hint::parse),
                starts_record: bool::from_ps(&pwrs::object::property(&f, "StartsRecord")?)?,
                list: bool::from_ps(&pwrs::object::property(&f, "List")?)?,
                repeats: bool::from_ps(&pwrs::object::property(&f, "Repeats")?)?,
                parent: None,
                type_name,
                name,
            });
        }
        Reader::new(compiled, fields)
    }

    /// Each field's value in each record of the matches in `text`, as
    /// trex::infer::build::record_parts cuts a match: a match of records a
    /// line repeats gives one per record, each carrying the line's other
    /// fields, and any other match one; `None` where it has none.
    fn values(&self, text: &str) -> PsResult<Vec<Vec<Option<Value>>>> {
        let mut out = Vec::new();
        for m in self.compiled.found(text.as_bytes()) {
            let parts = trex::infer::build::record_parts(&self.fields, &m, text).map_err(|e| arg_err("TrexField", e))?;
            out.extend(parts);
        }
        Ok(out)
    }

    /// The objects the matches in `text` complete, as ConvertFrom-String
    /// reads records: where no field begins a record, one per match; where
    /// one does, a match containing it begins a record, a match after it joins
    /// it as trex::infer::build::join_record joins one, and a match before
    /// the first joins none; records a line repeats are one each. The record
    /// still open is left for the next text.
    fn read(&mut self, text: &str) -> PsResult<Vec<PsObject>> {
        let records = self.fields.iter().any(|f| f.starts_record);
        let mut out = Vec::new();
        for values in self.values(text)? {
            if !records {
                out.push(self.object(&values)?);
                continue;
            }
            let begins = self.fields.iter().zip(&values).any(|(f, v)| f.starts_record && v.is_some());
            if begins {
                if let Some(done) = self.record.replace(values) {
                    out.push(self.object(&done)?);
                }
            } else if let Some(record) = self.record.as_mut() {
                trex::infer::build::join_record(&self.fields, record, &values);
            }
        }
        Ok(out)
    }

    /// The record still open, as its object.
    fn finish(&mut self) -> PsResult<Option<PsObject>> {
        match self.record.take() {
            Some(values) => Ok(Some(self.object(&values)?)),
            None => Ok(None),
        }
    }

    /// An object with a property per field at the top, in order.
    fn object(&self, values: &[Option<Value>]) -> PsResult<PsObject> {
        self.object_of(values, None)
    }

    /// An object with a property per field inside `parent` (at the top where
    /// it is `None`), by its key: its value cast to the type its mark names,
    /// the text where it names none, an array of them for a list field,
    /// `$null` where there is no value, and for a field containing others an
    /// object of its Text and theirs. An object of a field inside another
    /// begins with that field's Text.
    fn object_of(&self, values: &[Option<Value>], parent: Option<usize>) -> PsResult<PsObject> {
        let obj = pwrs::object::new_psobject("Trex.TextObject");
        if let Some(p) = parent {
            pwrs::object::add_note(&obj, "Text", self.cast(p, &values[p])?)?;
        }
        for (f, field) in self.fields.iter().enumerate().filter(|(_, field)| field.parent == parent) {
            let holds = self.fields.iter().any(|g| g.parent == Some(f));
            let value = if holds && values[f].is_some() { self.object_of(values, Some(f))? } else { self.cast(f, &values[f])? };
            pwrs::object::add_note(&obj, field.key(), value)?;
        }
        Ok(obj)
    }

    /// Field `f`'s value cast to the type its mark names, the text where it
    /// names none, an array of them for a list field, `$null` where absent.
    fn cast(&self, f: usize, value: &Option<Value>) -> PsResult<PsObject> {
        let one = |text: &str| -> PsResult<PsObject> {
            match &self.casts[f] {
                Some(to) => cast_to(text, to),
                None => text.into_ps(),
            }
        };
        match value {
            Some(Value::One(text)) => one(text),
            Some(Value::Many(texts)) => texts.iter().map(|t| one(t)).collect::<PsResult<Vec<PsObject>>>()?.into_ps(),
            None => Ok(PsObject::default()),
        }
    }
}

/// `shapes` with the `shape` lines of a built pattern declared in it.
fn declared(mut shapes: trex::ShapeSet, declarations: &[String]) -> PsResult<trex::ShapeSet> {
    shapes
        .declare_text(&declarations.join("\n"))
        .map_err(|e| arg_err("TrexDeclare", format!("the built pattern's shapes: {e}")))?;
    Ok(shapes)
}

/// The .NET type a mark's `[type]` names, resolved as PowerShell resolves
/// the type of a cast: `int` is `System.Int32`.
fn type_named(name: &str) -> PsResult<PsObject> {
    let of_type = PsType::from_name("System.Type").call_static("GetType", &["System.Type".into_ps()?])?;
    PsType::from_name("System.Management.Automation.LanguagePrimitives").call_static("ConvertTo", &[name.into_ps()?, of_type])
}

/// `text` cast to the type `to` as PowerShell casts it, the cast
/// ConvertFrom-String makes: `[bool]` is true for any text but the empty.
fn cast_to(text: &str, to: &PsObject) -> PsResult<PsObject> {
    PsType::from_name("System.Management.Automation.LanguagePrimitives")
        .call_static("ConvertTo", &[text.into_ps()?, to.clone()])
}

/// Converts lines of text to objects, one per line a pattern reads, with a
/// property per field, as ConvertFrom-String does from a template.
///
/// -Pattern is a pattern ConvertTo-TrexPattern built, whose fields are read
/// as it placed them and cast to their marks' [type] as PowerShell casts,
/// or a Trex.Pattern or source text, whose saved names are the fields.
/// -Marked builds the pattern from the marked lines, a template of several
/// lines included, and every line piped in, as ConvertFrom-String
/// -TemplateContent learns from its template, then converts every line
/// piped in. A string of several lines gives an object per line the pattern
/// reads, and a line it does not read gives none. Where a mark writes a
/// field `{name*:text}`, a line with it begins a record, the lines after
/// it join the record across the strings piped in, and one object is
/// written per record, as ConvertFrom-String reads one; a field a record
/// lacks is `$null`. A field that a line marks more than once, and a
/// name that a repetition saves several times, is an array of all its values,
/// each cast. A field marked inside another, and a name saved inside another,
/// is a property of an object that also has the outer one's Text. Where a template
/// line marks a starred field more than once, each record a line repeats is
/// an object, carrying the line's other fields. A Trex.Input that maps a file
/// is read as text for its field values, a byte that is not text read as
/// U+FFFD.
///
/// # Examples
/// $built = Get-Content titles.txt | ConvertTo-TrexPattern -Marked '{month:2023-10} Update ({kb:KB5031354})'
/// Get-Content new-titles.txt | ConvertFrom-TrexText -Pattern $built
/// Get-Content stock.txt | ConvertFrom-TrexText -Marked '{fruit:apples} {[int]qty:42}'
#[cmdlet(verb = "ConvertFrom", noun = "TrexText", alias = "ConvertFrom-TxText", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/records/#convertfrom-trextext", default_parameter_set = "PatternPiped", output = ["System.Management.Automation.PSObject"])]
#[derive(Default)]
pub struct ConvertFromTrexText {
    /// The pattern: one ConvertTo-TrexPattern built, a Trex.Pattern, or
    /// source text.
    #[param(mandatory, position = 0, set = ["Pattern", "PatternInput", "PatternPiped"])]
    pub pattern: PsObject,
    /// The text to convert; each string piped in is read on its own.
    #[param(mandatory, position = 1, set = ["Pattern", "Marked"], attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = ["PatternPiped", "MarkedPiped"], value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to convert beside -Pattern, as the
    /// string it was made from; each input piped in is read on its own. The
    /// lines -Marked builds a pattern from stay strings.
    #[param(mandatory, position = 1, set = "PatternInput", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Lines with each value to extract written `{name:text}`; the pattern
    /// is built from them and every line piped in.
    #[param(mandatory, set = ["Marked", "MarkedPiped"])]
    pub marked: Vec<String>,
    /// Fields named by value, as ConvertTo-TrexPattern -Field takes them.
    #[param(set = ["Marked", "MarkedPiped"])]
    pub field: Option<PsObject>,
    /// Texts the built pattern must not match.
    #[param(set = ["Marked", "MarkedPiped"])]
    pub not_example: Vec<String>,
    /// Spells every word field of the built pattern as its kind, with no
    /// byte shape.
    #[param(set = ["Marked", "MarkedPiped"])]
    pub no_mint: bool,
    /// Declares each word field's byte shape as a named shape the built
    /// pattern reads, in place of an inline byte atom.
    #[param(set = ["Marked", "MarkedPiped"])]
    pub mint_shapes: bool,
    /// The atoms a pattern is compiled against, in place of the session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    reader: Option<Reader>,
    gathered: Vec<String>,
}

impl Cmdlet for ConvertFromTrexText {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        if self.marked.is_empty() {
            self.reader = Some(Reader::of(ps, &self.pattern, &self.library)?);
        }
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        if let Some(kept) = crate::input::given(&self.input)? {
            return match &mut self.reader {
                Some(reader) => ps.write(reader.read(&read_as_text(&kept))?),
                None => Err(arg_err("TrexNoPattern", "the pattern was not read")),
            };
        }
        let handed = crate::remembered::Handed::of(&self.input_object, &self.piped_line);
        match &mut self.reader {
            Some(reader) => match crate::remembered::given_or_read(&None, "InputObject", handed)? {
                crate::remembered::Remembered::Kept(kept) => ps.write(reader.read(&read_as_text(&kept))?),
                crate::remembered::Remembered::Plain(own) => ps.write(reader.read(&own)?),
            },
            None => {
                let text = match handed {
                    crate::remembered::Handed::Piped(text) => {
                        crate::input::refuse_named("InputObject", text)?;
                        text.to_string()
                    }
                    crate::remembered::Handed::String(string) => {
                        crate::input::refuse_named_string("InputObject", string)?;
                        string.text()?
                    }
                };
                self.gathered.push(text);
                Ok(())
            }
        }
    }

    fn end(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        crate::notes::write(ps)?;
        if !self.marked.is_empty() {
            let hints = hints_of(self.field.as_ref())?;
            let shapes = atoms_for(ps, &self.library)?;
            let how = How { mint: How::mint_of(self.no_mint, self.mint_shapes)?, ..How::default() };
            let built = build_pattern(&self.gathered, &self.not_example, &self.marked, &hints, how, &shapes)?;
            let mut reader = Reader::built(&built, shapes)?;
            for line in &self.gathered {
                ps.write(reader.read(line)?)?;
            }
            self.reader = Some(reader);
        }
        if let Some(reader) = &mut self.reader
            && let Some(last) = reader.finish()?
        {
            ps.write(last)?;
        }
        Ok(())
    }
}

/// Escapes a text so a TREX pattern matches it literally.
///
/// # Examples
/// ConvertTo-TrexLiteral 'price: $5 (net)'
#[cmdlet(verb = "ConvertTo", noun = "TrexLiteral", alias = "ConvertTo-TxLiteral", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/records/#convertto-trexliteral", output = ["System.String"])]
#[derive(Default)]
pub struct ConvertToTrexLiteral {
    /// The text to escape.
    #[param(mandatory, position = 0, value_from_pipeline, allow_empty_string)]
    pub input_object: String,
}

impl Cmdlet for ConvertToTrexLiteral {
    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        ps.write(trex::escape(&self.input_object))
    }
}

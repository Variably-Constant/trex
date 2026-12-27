//! `trex tokens` and `trex escape`: the tokens TREX reads an input as, and a
//! text written as the pattern that matches it literally.

use std::process::ExitCode;

use trex::token::TokenKind;

use crate::out::append as put;

/// `trex tokens (FILE | --text S) [--whitespace] [--lens EXPR] [--verbose]
/// [--lib F] [--shape D] [--shape-after D] [--kind D] [--let D] [--declare L]
/// [--json] [--super] [--binary]`: each token of the input as `[start..end]
/// kind "text"`, or with `--json` as an array of objects carrying the value
/// each token parses to; with `--super` the supertokens in place of the
/// tokens, each unit of the cut's partition and of its layers with what its
/// fold says. Over a database member each token's line and object carry the
/// row and the column it is in. The input's bytes are read through detection, or through
/// the lens expression `--lens` gives, and the offsets are bytes of what the
/// reading's cut read, followed by `(input S..E)`, the token's bytes in the
/// input, where a lens moved it; `--json` carries `source_start` and
/// `source_end` on every token. A lens that cannot read the input is named in a
/// warning, and the input is read through detection. `--verbose` names the
/// lenses detection applied. A file that is a container, an archive or an
/// executable, lists every member's tokens, each line prefixed by the member's
/// path and each `--json` object carrying `source`, and a member holding a NUL
/// byte is passed over; a path naming one member, `app.exe/.text`, lists that
/// member alone, read with what the container's header says of it.
/// Whitespace is left out unless `--whitespace`
/// asks for it, since a pattern never matches it, and a file whose bytes, as
/// the cut reads them, hold a NUL byte is refused unless `--binary` asks for
/// it.
pub(crate) fn run_tokens(args: &[String]) -> ExitCode {
    let mut text: Option<Vec<u8>> = None;
    let mut file: Option<String> = None;
    let mut lens: Option<&str> = None;
    let mut whitespace = false;
    let mut json = false;
    let mut binary = false;
    let mut verbose = false;
    let mut supers = false;
    let mut decls = trex::Declarations::new();
    let mut layers = crate::LayerFlags::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        if !paths_only {
            match layers.take(args, &mut i) {
                Some(Ok(())) => {
                    i += 1;
                    continue;
                }
                Some(Err(e)) => {
                    crate::out::say!("trex tokens: {e}");
                    return ExitCode::FAILURE;
                }
                None => {}
            }
        }
        match args[i].as_str() {
            given if paths_only || !crate::is_flag(given) => {
                if let Some(first) = &file {
                    crate::out::say!("trex tokens: lists one FILE, and {first} and {given} were given");
                    return ExitCode::FAILURE;
                }
                file = Some(given.to_string());
            }
            "--" => paths_only = true,
            "-h" | "--help" => {
                println!("{TOKENS_USAGE}");
                println!("  each token of the input as [start..end] kind \"text\", the input read through");
                println!("  detection; offsets are in the bytes the reading's cut read, and (input S..E)");
                println!("  follows where a lens moved a token, its bytes in the input");
                println!("  a FILE that is a container lists every member's tokens, each line prefixed by");
                println!("  the member's path; a FILE naming one member, app.exe/.text, lists it alone");
                println!("  --whitespace           the whitespace tokens too");
                println!("  --lens EXPR            read the input through a lens expression in place of");
                println!("                         detection, such as compress, base64? compress or a lens");
                println!("                         the declarations declare");
                println!("  --verbose              name the lenses detection applied, on stderr");
                println!("  --json                 each token as an object with its parsed value");
                println!("  --super                the supertokens in place of the tokens: each unit of the cut's");
                println!("                         partition and of its layers, with what its fold says");
                println!("  --layer NAME           with --super, each unit of one layer in their place, with its");
                println!("                         length in tokens: role, line, sentence, clause, paragraph or");
                println!("                         document");
                println!("  --sentence-marks RULE, --line-ends RULE, --clause-marks RULE");
                println!("                         the rules the sentence and clause layers end their units by");
                println!("  --binary               lex a file whose bytes, as the cut reads them, hold a NUL");
                println!("  --lib, --shape, --shape-after, --kind, --let, --declare");
                println!("                         lex under declarations, read in order, as a scan does");
                println!("  a FILE that begins with a dash goes after --");
                return ExitCode::SUCCESS;
            }
            "--text" => {
                i += 1;
                text = match crate::text_arg("tokens", args.get(i), text.is_some()) {
                    Ok(given) => Some(given),
                    Err(failed) => return failed,
                };
            }
            "--shape" | "--shape-after" | "--kind" | "--let" | "--declare" => {
                i += 1;
                if let Err(e) = crate::cli_files::declare_flag(&mut decls, &args[i - 1], args.get(i)) {
                    crate::out::say!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            }
            "--lib" => {
                i += 1;
                let Some(path) = args.get(i) else {
                    crate::out::say!("trex: --lib needs a pattern file, or a directory of .trex files");
                    return ExitCode::FAILURE;
                };
                if let Err(e) = crate::cli_files::declare_file(&mut decls, path) {
                    crate::out::say!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            }
            "--whitespace" => whitespace = true,
            "--lens" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    crate::out::say!("trex: --lens needs a lens expression");
                    return ExitCode::FAILURE;
                };
                lens = Some(v.as_str());
            }
            "--json" => json = true,
            "--binary" => binary = true,
            "--verbose" => verbose = true,
            "--super" => supers = true,
            flag => return crate::unknown_flag("tokens", flag),
        }
        i += 1;
    }
    let layer = if layers.given() {
        if !supers {
            crate::out::say!("trex tokens: --layer and the layers' rules name the units --super lists: give --super");
            return ExitCode::FAILURE;
        }
        if layers.partitioned() {
            crate::out::say!("trex tokens: --partition gives the caller's own units, which an axis reads; --super lists a layer's");
            return ExitCode::FAILURE;
        }
        if layers.names_layer("record") {
            crate::out::say!("trex tokens: --super with no --layer lists the records of the reading's cut, its partition; --layer names a layer in their place");
            return ExitCode::FAILURE;
        }
        match layers.layer(trex::ast::Grain::Super, &[]) {
            Ok(layer) => Some(layer),
            Err(e) => {
                crate::out::say!("trex tokens: {e}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };
    let shapes = decls.set();
    // Parsed after the declarations, so the expression may name a lens they
    // declare, whichever flag came first.
    let lens = match lens.map(|src| trex::lens::parse_with(src, shapes).map(|expr| (src, expr))).transpose() {
        Ok(lens) => lens,
        Err(e) => {
            crate::out::say!("trex tokens: {e}");
            return ExitCode::FAILURE;
        }
    };
    // The input is either the text given with --text, read as the standard
    // input's bytes, or a walk over the file. A walk lists every member of a
    // container the path names, or the one member a path like app.exe/.text
    // names. Each input is read when it is listed, and a container's members
    // are dropped before the next container is opened.
    // A compressed file and a database are read through a lens, from their own
    // bytes.
    let mut errored = false;
    let options = trex::files::WalkOptions { contents: trex::files::Contents::Stored, ..trex::files::WalkOptions::default() };
    let (mut inputs, inline): (trex::files::Walk, Option<trex::spill::Bytes>) = match (text, file) {
        (Some(bytes), None) => (trex::files::Walk::new(&["-".to_string()], &options), Some(bytes.into())),
        (None, Some(path)) => {
            let mut walk = trex::files::Walk::new(std::slice::from_ref(&path), &options);
            for e in walk.errors_found() {
                crate::out::say!("trex: {e}");
                errored = true;
            }
            (walk, None)
        }
        (Some(_), Some(_)) => return crate::text_and_path("tokens"),
        (None, None) => {
            crate::out::say!("{TOKENS_USAGE}");
            return ExitCode::FAILURE;
        }
    };
    let several = inputs.several();
    let clock = trex::Clock::current();
    let mut objects = JsonArray::new(crate::out::write);
    let mut listed = false;
    for found in inputs {
        let source = match found {
            Ok(source) => source,
            // A container's own error, met when the walk opens it.
            Err(e) => {
                crate::out::say!("trex: {e}");
                errored = true;
                continue;
            }
        };
        listed = true;
        let source = &source;
        let shown = match source {
            trex::files::Source::Stdin => "the input".to_string(),
            other => other.name(),
        };
        // A read that fails partway through a listing ends it there, after
        // what came before it was listed.
        let raw = match &inline {
            Some(bytes) => bytes.clone(),
            None => match trex::files::read_bytes(source) {
                Ok(raw) => raw,
                Err(e) => {
                    crate::out::say!("trex: cannot read {}: {e}", source.name());
                    return objects.fail();
                }
            },
        };
        // A member of an executable is read with what its header says of it.
        let fields: &[trex::detect::Field] = match source {
            trex::files::Source::Member { fields, .. } => fields,
            trex::files::Source::File(_) | trex::files::Source::Stdin => &[],
        };
        let read = |expr: &trex::lens::Expr| trex::lens::read_bytes(&raw, expr, shapes, fields);
        let given = lens.as_ref().and_then(|(src, expr)| match read(expr) {
            Ok(reading) => Some(reading),
            Err(e) => {
                crate::out::say!("trex tokens: warning: --lens {src}: {e}, so {shown} is read through detection");
                None
            }
        });
        // Detection reads any bytes, so a reading through it is refused only
        // where the system refuses it memory or a spill store, or where
        // TREX_SPILL holds a value it does not take.
        let reading = match given {
            Some(reading) => reading,
            None => {
                let detect = trex::lens::parse("detect").expect("detect is a lens");
                match read(&detect) {
                    Ok(reading) => reading,
                    Err(e) => {
                        crate::out::say!("trex tokens: {shown}: {e}");
                        return objects.fail();
                    }
                }
            }
        };
        if verbose && !reading.detected.is_empty() {
            crate::out::say!("trex tokens: detection read {shown} through {}", reading.detected.join(", then "));
        }
        // A cut that reads the bytes as a binary layout, the samples, pixels
        // or instructions cut, expects NUL bytes among them. A file named
        // outright is refused aloud; a member a walk found is passed over.
        if !matches!(source, trex::files::Source::Stdin) && !binary && !reading.binary && trex::files::is_binary(&reading.bytes) {
            if several {
                continue;
            }
            let what = trex::detect::detect(&reading.bytes).types[0].what;
            crate::out::say!("trex: {shown} reads as {what}, which holds a NUL byte; --binary lexes it");
            return objects.fail();
        }
        // What the cut read past without reading: an XML entity whose
        // references are kept as written.
        for note in &reading.notes {
            crate::out::say!("trex tokens: warning: {shown}: {note}");
        }
        let prefix = if several { format!("{shown}: ") } else { String::new() };
        let member = if several { format!("\"source\":\"{}\",", crate::json_escape(&shown)) } else { String::new() };
        // Over the bits cut and the pixels cut a position counts atoms or
        // pixels, each listed with its value, its place, its first bit and
        // its width beside it; the units are those of the view a scan of
        // every position reads, each spanning the positions it holds.
        if let Some(atoms) = reading.atoms() {
            if supers {
                let listed =
                    atoms.whole().and_then(|whole| list_units(whole, None, layer.as_ref(), &decls, &prefix, &member, json, &mut objects, atoms.per_atom()));
                if let Err(e) = listed {
                    crate::out::say!("trex tokens: {shown}: {e}");
                    return objects.fail();
                }
            } else {
                list_atoms(&atoms, &prefix, &member, json, &mut objects);
            }
            continue;
        }
        let (input, toks) = (&reading.bytes, reading.flat_tokens());
        // A database member's header names its columns and indexes, for the
        // row and column each token is in and the units' folds.
        let header = match reading.rows() {
            Some(_) => match trex::rows::RowsLayout::header(input) {
                Ok(header) => Some(header),
                Err(e) => {
                    crate::out::say!("trex tokens: {shown}: {e}");
                    return objects.fail();
                }
            },
            None => None,
        };
        if supers {
            if let Err(e) = list_units(&reading, header.as_ref(), layer.as_ref(), &decls, &prefix, &member, json, &mut objects, 1) {
                crate::out::say!("trex tokens: {shown}: {e}");
                return objects.fail();
            }
            continue;
        }
        let places = match header.as_ref() {
            Some(h) => match trex::rows::places(toks, &reading.supertokens, &reading.folds, &reading.layers, &reading.bytes, h) {
                Ok(places) => Some(places),
                Err(e) => {
                    crate::out::say!("trex tokens: {shown}: {e}");
                    return objects.fail();
                }
            },
            None => None,
        };
        // Over an event stream, the track, tick and time each token is at.
        let event_places = match reading.events() {
            Some(_) => match trex::events::places(toks, input) {
                Ok(places) => Some(places),
                Err(e) => {
                    crate::out::say!("trex tokens: {shown}: {e}");
                    return objects.fail();
                }
            },
            None => None,
        };
        // Over a document the json cut, a table the csv cut, a document the
        // xml cut, a stream the yaml cut or a data set the dicom cut read, the
        // path each token is at.
        let structured = match (reading.json(), reading.table(), reading.xml(), reading.yaml(), reading.dicom()) {
            (Some(layout), _, _, _, _) => Some(trex::json::places(toks, input, layout.lines)),
            (None, Some(layout), _, _, _) => Some(trex::csv::places(toks, input, layout)),
            (None, None, Some(_), _, _) => Some(trex::xml::places(toks, input)),
            (None, None, None, Some(_), _) => Some(trex::yaml::places(toks, input)),
            (None, None, None, None, Some(_)) => Some(trex::dicom::places(toks, input)),
            (None, None, None, None, None) => None,
        };
        let json_places = match structured {
            Some(Ok(places)) => Some(places),
            Some(Err(e)) => {
                crate::out::say!("trex tokens: {shown}: {e}");
                return objects.fail();
            }
            None => None,
        };
        // Over an XML document, the value its document gives each head, its
        // references replaced.
        let xml_values = match reading.xml() {
            Some(_) => match trex::xml::values(toks, input) {
                Ok(values) => Some(values),
                Err(e) => {
                    crate::out::say!("trex tokens: {shown}: {e}");
                    return objects.fail();
                }
            },
            None => None,
        };
        // Over a YAML stream, the value its stream gives each head, its lines
        // folded and its escapes undone.
        let yaml_values = match reading.yaml() {
            Some(_) => match trex::yaml::values(toks, input) {
                Ok(values) => Some(values),
                Err(e) => {
                    crate::out::say!("trex tokens: {shown}: {e}");
                    return objects.fail();
                }
            },
            None => None,
        };
        // The listing of token `i` written to the end of `out`: its line, or its
        // object after a comma; nothing for whitespace left out.
        let write_token = |i: usize, out: &mut String| {
            let t = &toks[i];
            if !whitespace && !t.is_significant() {
                return;
            }
            let (start, end) = (t.start(), t.end());
            let (from, to) = reading.source_span(start, end);
            let piece = String::from_utf8_lossy(&input[start..end]);
            let kind = shapes.kind_str(t.kind);
            // A declared shape or kind carries no value of its own to parse,
            // and a line reads a value only where it shows one.
            let value = match t.kind {
                TokenKind::Custom(_) => None,
                known if json || shows_value(known) => {
                    let head = match (xml_values.as_ref(), yaml_values.as_ref()) {
                        (Some(values), _) => values.get(i, input),
                        (None, Some(values)) => values.get(i, input),
                        (None, None) => None,
                    };
                    let at = match head.as_deref() {
                        Some(text) => Some(trex::typed::TokenAt::Text(text)),
                        None => trex::engine::token_at(reading.layout.as_ref(), t, input),
                    };
                    trex::typed::value_of_token(known, &input[start..end], at)
                }
                _ => None,
            };
            let place = places.as_ref().and_then(|p| p.get(i));
            let path = json_places.as_ref().and_then(|p| p.path(i));
            // Over an event stream, an event token's own fields after its
            // value, and a token inside a text event its event's place.
            let music: Option<Vec<(&str, trex::events::Shown)>> = match (t.kind, event_places.as_ref().and_then(|p| p.get(i))) {
                (TokenKind::Event(_), Some(_)) => trex::events::event_at(input, start).map(|e| trex::events::token_pairs(&e, input)),
                (_, Some(at)) => Some(vec![
                    ("track", trex::events::Shown::Int(i64::from(at.track))),
                    ("tick", trex::events::Shown::Int(at.tick as i64)),
                    ("time", trex::events::Shown::Seconds(at.time_ns)),
                ]),
                (_, None) => None,
            };
            if !json {
                // `[start..end] kind`, what the line shows of the token, its
                // place, and its bytes in the input where a lens moved it.
                put(out, format_args!("{prefix}[{start}..{end}] {kind}"));
                push_shown(out, t.kind, value.as_ref(), &piece, clock);
                if let Some(p) = place {
                    if let Some(row) = p.row {
                        put(out, format_args!(" row={row}"));
                    }
                    if let Some(column) = header.as_ref().and_then(|h| p.column_name(h)) {
                        put(out, format_args!(" column={column}"));
                    }
                }
                if let Some(path) = path {
                    put(out, format_args!(" path={path}"));
                }
                if let Some(pairs) = &music {
                    for (name, value) in pairs {
                        put(out, format_args!(" {name}={}", value.line()));
                    }
                }
                if (from, to) != (start, end) {
                    put(out, format_args!(" (input {from}..{to})"));
                }
                out.push('\n');
                return;
            }
            put(out, format_args!(",{{{member}\"kind\":\""));
            trex::report::push_json_escaped(out, kind);
            put(out, format_args!("\",\"start\":{start},\"end\":{end},\"source_start\":{from},\"source_end\":{to},\"text\":\""));
            trex::report::push_json_escaped(out, &piece);
            out.push_str("\",\"value\":");
            match value {
                Some(v) => out.push_str(&v.json(t.kind, trex::typed::ValueStyle::new(), clock)),
                None => out.push_str("null"),
            }
            if let Some(p) = place {
                if let Some(row) = p.row {
                    put(out, format_args!(",\"row\":\"{row}\""));
                }
                if let Some(column) = header.as_ref().and_then(|h| p.column_name(h)) {
                    out.push_str(",\"column\":\"");
                    trex::report::push_json_escaped(out, column);
                    out.push('"');
                }
                if let Some(storage) = p.storage {
                    put(out, format_args!(",\"type\":\"{}\"", storage.name()));
                }
            }
            if let Some(pairs) = &music {
                let fields: Vec<String> = pairs.iter().map(|(name, value)| format!("\"{name}\":{}", value.json())).collect();
                put(out, format_args!(",\"fields\":{{{}}}", fields.join(",")));
            }
            if let Some(path) = path {
                out.push_str(",\"path\":\"");
                trex::report::push_json_escaped(out, &path.text());
                out.push('"');
            }
            out.push('}');
        };
        crate::out::listed_to(toks.len(), TOKEN_NS, write_token, |text| if json { objects.push_all(text) } else { crate::out::write(text) });
    }
    // When the walk found no input, or only containers with no members,
    // nothing is listed and nothing is printed. Whatever was listed, a walk or
    // a container that reported an error ends the listing with status 1, as a
    // scan and a detection end.
    if listed && json {
        objects.close();
    }
    if errored { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

/// Lists each position of a reading the bits cut or the pixels cut made:
/// `[i..i+1] KIND VALUE x=X y=Y bit=B width=W (input A..B)`, its position
/// counting atoms or pixels, its value an atom's stored number or a pixel's
/// stored channels in hex, or as a JSON object with the same keys.
fn list_atoms(atoms: &trex::bits::Atoms<'_>, prefix: &str, member: &str, json: bool, objects: &mut JsonArray<impl FnMut(&str)>) {
    let clock = trex::Clock::current();
    let mut line = String::new();
    for atom in atoms.listing() {
        let (i, (from, to), kind) = (atom.index, atom.input, atom.kind);
        let (x, y, bit, width) = (atom.place.x, atom.place.y, atom.bit, atom.width);
        if json {
            let value = atom.value.json(kind, trex::typed::ValueStyle::new(), clock);
            let color = match &atom.color {
                Some(hex) => format!(",\"color\":\"{hex}\""),
                None => String::new(),
            };
            objects.push(&format!(
                "{{{member}\"kind\":\"{}\",\"start\":{i},\"end\":{},\"source_start\":{from},\"source_end\":{to},\"text\":\"\",\"value\":{value}{color},\"x\":{x},\"y\":{y},\"bit\":{bit},\"width\":{width}}}",
                kind.name(),
                i + 1
            ));
            continue;
        }
        line.clear();
        put(&mut line, format_args!("{prefix}[{i}..{}] {}", i + 1, kind.name()));
        push_shown(&mut line, kind, Some(&atom.value), "", clock);
        if let Some(hex) = &atom.color {
            put(&mut line, format_args!(" color={hex}"));
        }
        put(&mut line, format_args!(" x={x} y={y} bit={bit} width={width} (input {from}..{to})"));
        crate::out::line(&line);
    }
}

/// The `--json` listing's array, written to `write` an object at a time:
/// `[` before the first, a comma before each after it, and `]` when it is
/// closed, so a listing that fails partway leaves a whole array of what it
/// listed before the failure.
struct JsonArray<W: FnMut(&str)> {
    write: W,
    open: bool,
}

impl<W: FnMut(&str)> JsonArray<W> {
    fn new(write: W) -> JsonArray<W> {
        JsonArray { write, open: false }
    }

    /// Writes `object`, opening the array at the first.
    fn push(&mut self, object: &str) {
        (self.write)(if self.open { "," } else { "[" });
        (self.write)(object);
        self.open = true;
    }

    /// Writes `objects`, each after a comma, opening the array at the first.
    fn push_all(&mut self, objects: &str) {
        if objects.is_empty() {
            return;
        }
        if self.open {
            (self.write)(objects);
        } else {
            (self.write)("[");
            (self.write)(&objects[1..]);
        }
        self.open = true;
    }

    /// Ends the array and its line: `[]` where no object was written.
    fn close(mut self) {
        (self.write)(if self.open { "]\n" } else { "[]\n" });
    }

    /// Closes the array where an object was written, and nothing otherwise,
    /// before a failure is reported; the failure's exit status.
    fn fail(mut self) -> ExitCode {
        if self.open {
            (self.write)("]\n");
        }
        ExitCode::FAILURE
    }
}

/// About how many nanoseconds a token's part of a listing takes to write, which only
/// says how the tokens are shared.
const TOKEN_NS: usize = 250;

/// Whether a line of the listing shows a token of `kind` by its value, which
/// must then be read: a sample's, a mesh file's binary value's, a row id's, a
/// pixel's, an instruction's or an event's, and a cell's or a JSON value's
/// other than a null's. A line shows a token of any other kind by its text.
fn shows_value(kind: TokenKind) -> bool {
    match kind {
        TokenKind::Sample(_) | TokenKind::Atom(_) | TokenKind::Rowid | TokenKind::Pixel(_) | TokenKind::Instruction(_) | TokenKind::Event(_) => true,
        TokenKind::Value(_) => true,
        TokenKind::Cell(storage) => !matches!(storage, trex::rows::Storage::Null),
        TokenKind::Json(value) => !matches!(value, trex::json::ValueKind::Null),
        _ => false,
    }
}

/// Writes to the end of `line` what a line of the listing shows of a token
/// of `kind` after the kind's name: a space and the token's value, or its
/// text `piece` as Rust quotes a string where the line shows no value. A
/// sample's, a binary value's, a pixel's, an instruction's, a cell's or an
/// event's bytes are no text: its value is what the line shows, a sample and
/// a binary value as its number, a
/// pixel as its hex color, an instruction as its mnemonic and numbers, a cell
/// as its number, its text in quotes, its blob's length or `null`, an event
/// as its note's name, its number or its text in quotes, and nothing for an
/// event with no value. A member's name or a string shows as its text in
/// quotes, a boolean as written, a null as `null`. A value whose text is
/// empty shows nothing.
fn push_shown(line: &mut String, kind: TokenKind, value: Option<&trex::typed::TypedValue>, piece: &str, clock: trex::Clock) {
    use trex::typed::TypedValue;
    match (kind, value) {
        (TokenKind::Sample(_) | TokenKind::Atom(_) | TokenKind::Rowid, Some(v)) => push_part(line, &v.json(kind, trex::typed::ValueStyle::new(), clock)),
        (TokenKind::Value(_), Some(v)) => push_part(line, &v.json(kind, trex::typed::ValueStyle::new(), clock)),
        (TokenKind::Pixel(_) | TokenKind::Instruction(_), Some(TypedValue::Text(text))) => push_part(line, text),
        (TokenKind::Cell(trex::rows::Storage::Text), Some(TypedValue::Text(text))) => push_quoted(line, text),
        (TokenKind::Cell(trex::rows::Storage::Blob), Some(TypedValue::Text(text))) => push_part(line, text),
        (TokenKind::Cell(trex::rows::Storage::Null), _) => push_part(line, "null"),
        (TokenKind::Cell(_), Some(v)) => push_part(line, &v.json(kind, trex::typed::ValueStyle::new(), clock)),
        (TokenKind::Event(class), Some(TypedValue::Text(text))) if class.has_text() => push_quoted(line, text),
        (TokenKind::Event(_), Some(TypedValue::Text(text))) => push_part(line, text),
        (TokenKind::Event(_), Some(v)) => push_part(line, &v.json(kind, trex::typed::ValueStyle::new(), clock)),
        (TokenKind::Event(_), None) => {}
        (TokenKind::Json(trex::json::ValueKind::Null), _) => push_part(line, "null"),
        (TokenKind::Json(trex::json::ValueKind::Bool), Some(TypedValue::Text(text))) => push_part(line, text),
        (TokenKind::Json(_), Some(TypedValue::Text(text))) => push_quoted(line, text),
        _ => put(line, format_args!(" {piece:?}")),
    }
}

/// Writes a space and `part` to the end of `line`, and nothing where `part`
/// is empty.
fn push_part(line: &mut String, part: &str) {
    if !part.is_empty() {
        line.push(' ');
        line.push_str(part);
    }
}

/// Writes a space and `text` in quotes, escaped as a JSON string, to the end
/// of `line`.
fn push_quoted(line: &mut String, text: &str) {
    line.push_str(" \"");
    trex::report::push_json_escaped(line, text);
    line.push('"');
}

/// Lists the supertokens of a reading, the partition's and then each layer's,
/// or the units `named` reads over the reading's bytes in their place, cut
/// and counted over the lex an axis reads, the declarations `decls` lexing
/// it; each as `[start..end] role` with its fold's fields, or with its
/// length in tokens where the listing shows no fields for its fold; `start`
/// and `end` count the reading's bytes, or, over a view of atoms whose tokens
/// take `per` bytes each, the atoms.
///
/// # Errors
///
/// The counts of a layer whose units nest could not be stored.
#[allow(clippy::too_many_arguments)]
fn list_units(
    reading: &trex::lens::Reading,
    header: Option<&trex::rows::Header>,
    named: Option<&trex::supertoken::UnitLayer>,
    decls: &trex::Declarations,
    prefix: &str,
    member: &str,
    json: bool,
    objects: &mut JsonArray<impl FnMut(&str)>,
    per: usize,
) -> Result<(), String> {
    let lexed = named.map(|_| crate::lex_declared(&reading.bytes, decls, false));
    let counter = trex::supertoken::TokenCounter::new(lexed.as_deref().unwrap_or(reading.flat_tokens()));
    let place = trex::spill::Placement::Measured;
    // A named layer's units, which no fold reads.
    let unfolded = trex::supertoken::Folds::None;
    let read = named.zip(lexed.as_deref()).map(|(layer, toks)| (layer.name(), layer.units(toks, &reading.bytes)));
    let listed: Vec<(&str, &[trex::supertoken::SuperToken], &trex::supertoken::Folds)> = match &read {
        Some((name, units)) => vec![(*name, units.as_slice(), &unfolded)],
        None => std::iter::once(("supertokens", reading.supertokens.as_slice(), &reading.folds))
            .chain(reading.layers.iter().map(|l| (l.name.as_ref(), l.units.as_slice(), &l.folds)))
            .collect(),
    };
    // The unit's line as it is written, and one value's text.
    let (mut line, mut text) = (String::new(), String::new());
    for (layer, units, folds) in listed {
        // A layer's counts are made when the first of its units listed by
        // its length in tokens is reached.
        let mut counts = None;
        for (k, unit) in units.iter().enumerate() {
            let (start, end) = (unit.start / per, unit.end.div_ceil(per));
            line.clear();
            if json {
                put(&mut line, format_args!("{{{member}\"layer\":\"{layer}\",\"role\":\"{}\",\"start\":{start},\"end\":{end}", unit.role.label()));
            } else {
                put(&mut line, format_args!("{prefix}[{start}..{end}] {}", unit.role.label()));
            }
            let mut pair = |name: &str, value: std::fmt::Arguments<'_>| {
                text.clear();
                put(&mut text, value);
                push_pair(&mut line, json, name, &text);
            };
            let pairs: Vec<(String, String)> = match (folds.get(k, &reading.bytes), header) {
                (Some(trex::supertoken::UnitFold::Json(fold)), _) => {
                    trex::json::each_fold_pair(&fold, &mut pair);
                    Vec::new()
                }
                (Some(trex::supertoken::UnitFold::Rows(fold)), Some(header)) => trex::rows::fold_pairs(&fold, header, &reading.bytes, unit.start),
                (Some(trex::supertoken::UnitFold::Events(fold)), _) => trex::events::fold_pairs(&fold),
                (Some(trex::supertoken::UnitFold::Xml(fold)), _) => trex::xml::fold_pairs(&fold),
                (Some(trex::supertoken::UnitFold::Yaml(fold)), _) => trex::yaml::fold_pairs(&fold),
                (Some(trex::supertoken::UnitFold::Mesh(fold)), _) => trex::mesh::fold_pairs(&fold),
                (Some(trex::supertoken::UnitFold::Dicom(fold)), _) => trex::dicom::fold_pairs(&fold),
                _ => {
                    if counts.is_none() {
                        counts = Some(counter.counts(units, &place)?);
                    }
                    let tokens = counts.as_mut().expect("the layer's counts are made above").count(k);
                    pair("tokens", format_args!("{tokens}"));
                    Vec::new()
                }
            };
            for (name, value) in &pairs {
                push_pair(&mut line, json, name, value);
            }
            if json {
                line.push('}');
                objects.push(&line);
            } else {
                crate::out::line(line.trim_end());
            }
        }
    }
    Ok(())
}

/// Writes one of a fold's fields to the end of `line`, the listing's line of a
/// unit: as a member of its JSON object after a comma, or after a space as
/// `name=value`, and as the value alone where the name is `value`.
fn push_pair(line: &mut String, json: bool, name: &str, value: &str) {
    if json {
        line.push_str(",\"");
        trex::report::push_json_escaped(line, name);
        line.push_str("\":\"");
        trex::report::push_json_escaped(line, value);
        line.push('"');
        return;
    }
    line.push(' ');
    if name != "value" {
        line.push_str(name);
        line.push('=');
    }
    line.push_str(value);
}

/// The usage `trex tokens` prints.
const TOKENS_USAGE: &str = "usage: trex tokens (FILE | --text STRING) [--whitespace] [--lens EXPR] [--verbose] [--lib FILE|DIR] [--shape|--shape-after|--kind|--let DECL] [--declare LINE] [--json] [--super [--layer NAME]] [--binary]";

/// `trex escape TEXT`: the pattern that matches `TEXT` literally. A text that
/// begins with a dash goes after `--`.
pub(crate) fn run_escape(args: &[String]) -> ExitCode {
    let args = match args {
        [flag] if flag == "-h" || flag == "--help" => {
            println!("usage: trex escape TEXT");
            println!("  the pattern that matches just TEXT, with its spaces as they are: TEXT in double quotes");
            println!("  a TEXT that begins with a dash goes after --");
            return ExitCode::SUCCESS;
        }
        [dashes, rest @ ..] if dashes == "--" => rest,
        [flag, ..] if crate::is_flag(flag) => return crate::unknown_flag("escape", flag),
        _ => args,
    };
    match args {
        [text] => {
            crate::out::line(&trex::escape(text));
            ExitCode::SUCCESS
        }
        [] => {
            crate::out::say!("usage: trex escape TEXT");
            ExitCode::FAILURE
        }
        [_, rest @ ..] => {
            crate::out::say!(
                "trex escape: takes one TEXT, and {} more were given; quote a text holding spaces",
                rest.len()
            );
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_json_array_is_written_an_object_at_a_time_and_closed_on_a_failure() {
        let mut written = String::new();
        let mut array = JsonArray::new(|s: &str| written.push_str(s));
        array.push("{\"a\":1}");
        array.push("{\"b\":2}");
        array.close();
        assert_eq!(written, "[{\"a\":1},{\"b\":2}]\n");
        let mut written = String::new();
        JsonArray::new(|s: &str| written.push_str(s)).close();
        assert_eq!(written, "[]\n", "a listing of no object is an empty array");
        // A failure after an object closes the array, so what was listed
        // before it reads as one; a failure before any writes nothing.
        let mut written = String::new();
        let mut array = JsonArray::new(|s: &str| written.push_str(s));
        array.push("{\"a\":1}");
        let failed = array.fail();
        assert_eq!((written.as_str(), format!("{failed:?}")), ("[{\"a\":1}]\n", format!("{:?}", ExitCode::FAILURE)));
        let mut written = String::new();
        let failed = JsonArray::new(|s: &str| written.push_str(s)).fail();
        assert_eq!((written.as_str(), format!("{failed:?}")), ("", format!("{:?}", ExitCode::FAILURE)));
        // Objects each after a comma, an array's first among them and not, and
        // none at all.
        let mut written = String::new();
        let mut array = JsonArray::new(|s: &str| written.push_str(s));
        array.push_all("");
        array.push_all(",{\"a\":1},{\"b\":2}");
        array.push_all("");
        array.push("{\"c\":3}");
        array.push_all(",{\"d\":4}");
        array.close();
        assert_eq!(written, "[{\"a\":1},{\"b\":2},{\"c\":3},{\"d\":4}]\n");
    }

    /// What a line of the listing shows of a token after its kind's name,
    /// made as a string of its own and `format!`ed after a space: the bytes
    /// [`push_shown`] is held to.
    fn shown_as_its_own_string(kind: TokenKind, value: Option<&trex::typed::TypedValue>, piece: &str, clock: trex::Clock) -> String {
        use trex::typed::TypedValue;
        let shown = match (kind, value) {
            (TokenKind::Sample(_) | TokenKind::Atom(_) | TokenKind::Rowid, Some(v)) => v.json(kind, trex::typed::ValueStyle::new(), clock),
            (TokenKind::Value(_), Some(v)) => v.json(kind, trex::typed::ValueStyle::new(), clock),
            (TokenKind::Pixel(_) | TokenKind::Instruction(_), Some(TypedValue::Text(text))) => text.clone(),
            (TokenKind::Cell(trex::rows::Storage::Text), Some(TypedValue::Text(text))) => format!("\"{}\"", crate::json_escape(text)),
            (TokenKind::Cell(trex::rows::Storage::Blob), Some(TypedValue::Text(text))) => text.clone(),
            (TokenKind::Cell(trex::rows::Storage::Null), _) => "null".to_string(),
            (TokenKind::Cell(_), Some(v)) => v.json(kind, trex::typed::ValueStyle::new(), clock),
            (TokenKind::Event(class), Some(TypedValue::Text(text))) if class.has_text() => format!("\"{}\"", crate::json_escape(text)),
            (TokenKind::Event(_), Some(TypedValue::Text(text))) => text.clone(),
            (TokenKind::Event(_), Some(v)) => v.json(kind, trex::typed::ValueStyle::new(), clock),
            (TokenKind::Event(_), None) => String::new(),
            (TokenKind::Json(trex::json::ValueKind::Null), _) => "null".to_string(),
            (TokenKind::Json(trex::json::ValueKind::Bool), Some(TypedValue::Text(text))) => text.clone(),
            (TokenKind::Json(_), Some(TypedValue::Text(text))) => format!("\"{}\"", crate::json_escape(text)),
            _ => format!("{piece:?}"),
        };
        if shown.is_empty() { String::new() } else { format!(" {shown}") }
    }

    /// A line made in the listing's one buffer shows after its kind's name
    /// the bytes the same part made as a string of its own shows: for every
    /// kind with a value of its own, a kind with none and a declared one, a
    /// value of text, empty text, a number or none, and text that must be
    /// escaped. A kind whose line shows its text has no value read for it,
    /// and shows the same with a value as without.
    #[test]
    fn a_line_made_in_one_buffer_shows_what_its_parts_made_as_strings_show() {
        use trex::typed::{Decimal, TypedValue};
        let clock = trex::Clock::current();
        let kinds = [
            TokenKind::Word,
            TokenKind::Number,
            TokenKind::Custom(3),
            TokenKind::Sample(trex::samples::SampleForm::S16LE),
            TokenKind::Atom(trex::bits::AtomForm::of(12, true)),
            TokenKind::Value(trex::samples::SampleForm::S16LE),
            TokenKind::Rowid,
            TokenKind::Pixel(trex::pixels::PixelForm::RGB8),
            TokenKind::Instruction(trex::instructions::Class::Call),
            TokenKind::Cell(trex::rows::Storage::Text),
            TokenKind::Cell(trex::rows::Storage::Blob),
            TokenKind::Cell(trex::rows::Storage::Null),
            TokenKind::Cell(trex::rows::Storage::Integer),
            TokenKind::Event(trex::events::Class::Lyric),
            TokenKind::Event(trex::events::Class::NoteOn),
            TokenKind::Json(trex::json::ValueKind::Null),
            TokenKind::Json(trex::json::ValueKind::Bool),
            TokenKind::Json(trex::json::ValueKind::Str),
            TokenKind::Json(trex::json::ValueKind::Name),
        ];
        let values = [
            None,
            Some(TypedValue::Text(String::new())),
            Some(TypedValue::Text("C4 \"x\\y\"\n\u{e9}".to_string())),
            Some(TypedValue::Num(Decimal::from_i64(-42))),
        ];
        let pieces = ["word", "", "q\"uote\\\t\u{e9}\u{1}"];
        for kind in kinds {
            for value in &values {
                for piece in pieces {
                    let mut line = String::from("[3..9] kind");
                    push_shown(&mut line, kind, value.as_ref(), piece, clock);
                    let made = format!("[3..9] kind{}", shown_as_its_own_string(kind, value.as_ref(), piece, clock));
                    assert_eq!(line, made, "{kind:?} {value:?} {piece:?}");
                    if !shows_value(kind) {
                        let mut unread = String::from("[3..9] kind");
                        push_shown(&mut unread, kind, None, piece, clock);
                        assert_eq!(unread, line, "{kind:?} shows its text, value or none");
                    }
                }
            }
        }
    }
}

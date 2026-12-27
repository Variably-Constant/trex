//! What part of each input a command reads: the `--head N`, `--tail N` and
//! `--lines A..B` flags every command that reads its inputs as a scan does
//! takes, and `--follow`; the reads that fetch that part of a file or of the
//! standard input and no more; and the edits a rewrite, a redaction or a
//! rule's fix makes to that part alone, placed in the whole input.

use trex::files::{Edit, LineIndex, Source, is_binary, read_source};
use trex::records::RecordUnit;
use trex::window::{Asked, Select};

/// The window flags a command was given.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Windowing {
    /// `--head N`, `--tail N` or `--lines A..B`: the part of each input read.
    pub(crate) select: Option<Select>,
    /// `--follow`: read on as each file grows.
    pub(crate) follow: bool,
}

impl Windowing {
    /// Take the window flag at `args[*i]`, its value the next argument or
    /// the one after `=`, moving `i` past what it took: `None` where the
    /// argument is not one, and an error naming the flag where its value is
    /// wrong or a second window is named.
    pub(crate) fn take(&mut self, args: &[String], i: &mut usize) -> Option<Result<(), String>> {
        let arg = args[*i].as_str();
        let (flag, attached) = match arg.split_once('=') {
            Some((f, v)) if matches!(f, "--head" | "--tail" | "--lines") => (f, Some(v.to_string())),
            _ => (arg, None),
        };
        if flag == "--follow" {
            self.follow = true;
            return Some(Ok(()));
        }
        if !matches!(flag, "--head" | "--tail" | "--lines") {
            return None;
        }
        let value = match attached {
            Some(v) => v,
            None => {
                *i += 1;
                match args.get(*i) {
                    Some(v) => v.clone(),
                    None => {
                        let wants = if flag == "--lines" { "a range, as in 100..200, 100.. or ..200" } else { "a number" };
                        return Some(Err(format!("{flag} needs {wants}")));
                    }
                }
            }
        };
        Some(self.set(flag, &value))
    }

    /// Name the window `flag` says with `value`.
    fn set(&mut self, flag: &str, value: &str) -> Result<(), String> {
        let select = match flag {
            "--head" => Select::Head(count(flag, value)?),
            "--tail" => Select::Tail(count(flag, value)?),
            _ => Select::parse_range(value).map_err(|e| format!("--lines {e}"))?,
        };
        if self.select.is_some() {
            return Err(format!("{flag} names a second window; --head, --tail and --lines name one between them"));
        }
        self.select = Some(select);
        Ok(())
    }

    /// Why `--follow` cannot run as given, where it cannot: it reads on as
    /// a file grows, past the end of the window, which a head and a range
    /// with a last record stop short of.
    pub(crate) fn follow_refusal(&self) -> Option<&'static str> {
        match self.select {
            Some(s) if self.follow && !s.runs_to_end() => Some(
                "--follow reads on as a file grows, past the end of the window, and --head and --lines A..B end at a record they name; follow a --tail N, a --lines A.. or the whole file",
            ),
            _ => None,
        }
    }
}

/// A count a window flag takes.
fn count(flag: &str, value: &str) -> Result<usize, String> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("{flag} needs a number, not {value:?}"));
    }
    value.parse::<usize>().map_err(|e| format!("{flag} {value}: {e}"))
}

/// An input as a command reads it: its text, the text's offset in the
/// input, whether it was binary, and where a follow of it picks up.
pub(crate) struct Part {
    /// The text read, decoded; empty for a binary input not read as text.
    pub(crate) text: Vec<u8>,
    /// Where `text` begins in the input's text, where that was counted: a
    /// command reading a UTF-16 or UTF-32 file's tail without asking for its
    /// place prints no offset of it.
    pub(crate) byte_base: Option<usize>,
    /// How many lines of the input come before `text`, where they were
    /// counted: a report printing no line number reads a tail without.
    pub(crate) line_base: Option<usize>,
    /// Whether the bytes read hold a NUL byte with no byte order mark
    /// declaring them text.
    pub(crate) binary: bool,
    /// How much of the input was read, in its own bytes, from which a follow of
    /// it goes on.
    pub(crate) input_len: usize,
    /// The encoding the input's opening declared.
    pub(crate) encoding: trex::encoding::Encoding,
    /// Whether the input was read as the bytes it is, as `--bytes` reads it.
    pub(crate) undecoded: bool,
}

impl Part {
    /// The line index a report over this part reads positions from, the
    /// input's own lines and offsets.
    pub(crate) fn index(&self) -> LineIndex {
        LineIndex::new(&self.text).within(self.byte_base, self.line_base)
    }

    /// Where `text` begins in the input's text, for a command that asked for
    /// its place.
    ///
    /// # Panics
    ///
    /// The part was read without asking for its place: a command that
    /// continues or prints its offsets asks for it.
    pub(crate) fn base(&self) -> usize {
        self.byte_base.expect("a part is placed wherever its command continues or prints its offsets")
    }

    /// The decoder for what the input gains after this part, read as the part
    /// was: a part read undecoded is followed by the bytes as they are.
    pub(crate) fn decoder(&self) -> trex::encoding::Incremental {
        if self.undecoded {
            trex::encoding::Incremental::after(self.encoding)
        } else {
            trex::encoding::Incremental::resuming(self.encoding, self.input_len)
        }
    }

    /// `text`, an inline input, cut to what `select` names under `unit`.
    ///
    /// # Errors
    ///
    /// What the unit's records report: see [`RecordUnit::records`].
    pub(crate) fn of_text(text: Vec<u8>, select: Option<Select>, unit: &RecordUnit) -> Result<Part, String> {
        let input_len = text.len();
        Ok(match select {
            None => Part {
                text,
                byte_base: Some(0),
                line_base: Some(0),
                binary: false,
                input_len,
                encoding: trex::encoding::Encoding::Utf8,
                undecoded: false,
            },
            Some(s) => Part::from(trex::window::window_of(&text, s, unit)?),
        })
    }
}

impl From<trex::window::Window> for Part {
    fn from(w: trex::window::Window) -> Part {
        Part {
            text: w.bytes,
            byte_base: w.byte_base,
            line_base: w.line_base,
            binary: w.binary,
            input_len: w.input_len,
            encoding: w.encoding,
            undecoded: false,
        }
    }
}

/// Read `src` as a command reads it: the part `select` names under `unit`,
/// or the whole input where no window is asked for; decoded, or left as the
/// bytes it is where `asked.undecoded` says so, and marked binary where it
/// holds a NUL byte, its text read only where `asked.binary` asks for binary
/// input as text.
///
/// # Errors
///
/// The input cannot be read.
pub(crate) fn read_part(src: &Source, select: Option<Select>, unit: &RecordUnit, asked: Asked) -> std::io::Result<Part> {
    use trex::encoding::Encoding;

    let undecoded = asked.undecoded;
    // A file followed whole is read as a window of it is, which ends before a
    // character that the file's end cuts.
    let (select, unit) = match select {
        None if asked.growing => (Some(Select::WHOLE), &RecordUnit::Line),
        select => (select, unit),
    };
    let Some(select) = select else {
        let raw = read_source(src)?;
        let binary = is_binary(&raw);
        let input_len = raw.len();
        let encoding = if undecoded { Encoding::Utf8 } else { Encoding::declared(&raw).0 };
        let text = match (binary && !asked.binary, undecoded) {
            (true, _) => Vec::new(),
            (false, true) => raw,
            (false, false) => trex::encoding::decode(raw),
        };
        if *src == Source::Stdin {
            crate::cli_grep::watch(&text);
        }
        return Ok(Part { text, byte_base: Some(0), line_base: Some(0), binary, input_len, encoding, undecoded });
    };
    let window = match src {
        Source::File(path) => trex::window::read_file(path, select, unit, asked)?,
        Source::Stdin => trex::window::read_stream(std::io::stdin().lock(), select, unit, asked)?,
        Source::Member { bytes, .. } => trex::window::read_stream(&bytes[..], select, unit, asked)?,
    };
    if *src == Source::Stdin {
        crate::cli_grep::watch(&window.bytes);
    }
    Ok(Part { undecoded, ..Part::from(window) })
}

/// [`read_part`] for a command that searches: a part of a program or a database
/// that was given by name is text, with every NUL byte in it, and is not marked
/// binary.
///
/// # Errors
///
/// As [`read_part`].
pub(crate) fn read_part_to_search(src: &Source, select: Option<Select>, unit: &RecordUnit, asked: Asked) -> std::io::Result<Part> {
    let named = src.is_named_part();
    let part = read_part(src, select, unit, Asked { binary: asked.binary || named, ..asked })?;
    Ok(Part { binary: part.binary && !named, ..part })
}

/// The part of an input an edit is confined to: the window the flags name,
/// counted in the unit a record is.
#[derive(Clone, Copy)]
pub(crate) struct Restrict<'a> {
    pub(crate) select: Select,
    pub(crate) unit: &'a RecordUnit,
}

impl<'a> Restrict<'a> {
    /// The confinement `windowing` asks for, in `unit`, where it asks for
    /// one.
    pub(crate) fn of(windowing: &Windowing, unit: &'a RecordUnit) -> Option<Restrict<'a>> {
        windowing.select.map(|select| Restrict { select, unit })
    }
}

/// The part of an input an edit reads: its bytes, and their offset in the
/// input.
#[derive(Clone, Copy)]
pub(crate) struct Piece<'a> {
    pub(crate) text: &'a [u8],
    pub(crate) byte_base: usize,
    pub(crate) line_base: usize,
}

impl Piece<'_> {
    /// The line index an edit placing what it reports reads, the input's own
    /// lines and offsets.
    pub(crate) fn index(&self) -> LineIndex {
        LineIndex::new(self.text).within(Some(self.byte_base), Some(self.line_base))
    }
}

/// The edits `edits` makes to the part of `input` `restrict` names, as edits
/// of the whole input: `edits` reads the part alone, placed as the input
/// places it, and what it makes is moved to the part's offset. With no
/// confinement the part is the whole input.
///
/// # Errors
///
/// What the confining unit's records report, see [`RecordUnit::records`],
/// and what `edits` reports.
pub(crate) fn edits_within(
    input: &[u8],
    restrict: Option<Restrict<'_>>,
    edits: impl FnOnce(Piece<'_>) -> Result<Vec<Edit>, String>,
) -> Result<Vec<Edit>, String> {
    let Some(r) = restrict else {
        return edits(Piece { text: input, byte_base: 0, line_base: 0 });
    };
    let range = trex::window::range_of(input, r.select, r.unit)?;
    let line_base = trex::byte_simd::count_byte(&input[..range.start], b'\n');
    let mut made = edits(Piece { text: &input[range.clone()], byte_base: range.start, line_base })?;
    for e in &mut made {
        e.start += range.start;
        e.end += range.start;
    }
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn the_window_flags_take_their_values_either_way_and_name_one_window() {
        let a = args(&["--head", "3", "--follow"]);
        let mut w = Windowing::default();
        let mut i = 0;
        assert!(matches!(w.take(&a, &mut i), Some(Ok(()))));
        assert_eq!((i, w.select), (1, Some(Select::Head(3))));
        i += 1;
        assert!(matches!(w.take(&a, &mut i), Some(Ok(()))));
        assert!(w.follow);
        assert!(w.follow_refusal().is_some(), "a head ends before the file does");

        let a = args(&["--lines=5..", "--tail", "2", "--other"]);
        let mut w = Windowing::default();
        let mut i = 0;
        assert!(matches!(w.take(&a, &mut i), Some(Ok(()))));
        assert_eq!(w.select, Some(Select::Range { from: Some(5), to: None }));
        i += 1;
        assert!(matches!(w.take(&a, &mut i), Some(Err(e)) if e.contains("second window")));
        let mut i = 3;
        assert!(w.take(&a, &mut i).is_none());
        let mut i = 0;
        assert!(matches!(Windowing::default().take(&args(&["--tail", "x"]), &mut i), Some(Err(e)) if e.contains("number")));
    }

    #[test]
    fn an_edit_confined_to_a_window_changes_only_that_part() {
        let input = b"a 1\nb 2\nc 3\nd 4\n";
        let unit = RecordUnit::Line;
        let restrict = Some(Restrict { select: Select::Tail(2), unit: &unit });
        let edits = edits_within(input, restrict, |piece| {
            assert_eq!((piece.text, piece.byte_base, piece.line_base), (&b"c 3\nd 4\n"[..], 8, 2));
            Ok(vec![Edit { start: 2, end: 3, replacement: b"X".to_vec() }])
        });
        assert_eq!(edits, Ok(vec![Edit { start: 10, end: 11, replacement: b"X".to_vec() }]));
    }
}

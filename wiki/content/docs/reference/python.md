---
title: Python
linkTitle: Python
weight: 50
---

The module `trex`'s classes and functions, each linking the page its examples are on.

## Installing

The module is packaged as the `trex-re` wheel: one stable-ABI wheel for Python 3.11 and later,
built from the repository's `python/` directory with maturin and the `gpu` feature, so a host
with a CUDA device uses it and any other host runs the CPU engine. PyPI carries a wheel for
Windows (`win_amd64`), Linux (`manylinux_2_28_x86_64`) and macOS (`macosx_11_0_arm64`); on
FreeBSD pip builds one from the source distribution. The Windows wheel's library, `trex.pyd`,
carries an Authenticode signature by Variably Constant.

```console
$ pip install trex-re
```

A checkout builds the wheel with `maturin build --release --out dist` in `python/`. The wheel
ships type stubs beside `py.typed`: `trex/trex.pyi` for the compiled module, `trex/__init__.pyi`
re-exporting it as the package does, and `trex/axes.pyi`, so an editor and a type checker see
every signature.

## Inputs and offsets

Every call takes a `str` or `bytes`, or an [`Input`](#input) made from one, from a buffer of
bytes or from a file. A `str` is scanned as its UTF-8 bytes and reported in characters, so
`s[m.start:m.end] == m.text`; `bytes` are scanned and reported as bytes. Every match also
carries `byte_start` and `byte_end`, its UTF-8 byte offsets, and results come back in the
input's type. A report template's `${start}` and `${end}` count the same units, in
`Match.format`, `Finding.format`, a table's key and a rule's message. Scans release the
interpreter lock while they run, except over an `Input` holding a buffer or a mapped file
([a buffer and a map](#a-buffer-and-a-map)).

The scans, the rewrites, `redact` and the tables take the keywords `head=N`, `tail=N` or
`lines="A..B"`, one of them, counted in lines or in the records `record=` names, and read only
that part of the input ([a window of a scan](../windows/#a-window-of-a-scan)).

## Input

An operation over a `str` or `bytes` reads it for that one call. `Input(text)` holds the text
with the readings TREX keeps of it: the lex through which a scan reads it, the line feeds by
which a window of lines is found, the field an axis reads. The first call to need a reading makes it and the
`Input` keeps it, so a script that scans one text with several patterns, counts a table from it
and reads an axis of it lexes the text once.

| Call | Answer |
|---|---|
| `Input(text)` | The input, holding `text`, a `str` or `bytes`, or a buffer of one byte per item, contiguous and in one dimension, such as a `bytearray`, a `memoryview` of one or an `mmap`, and copying nothing; a buffer of any other shape raises `TypeError`, as anything else does. |
| `Input.from_file(path, map=False)` | The input, holding the text of the file at `path`, read once and decoded as a scan reads a file; every call reads it as it reads a `str`, in characters, and what is written to the file afterwards changes nothing the input reads; a file that cannot be read raises `OSError`, and one whose text is not UTF-8 raises `ValueError`, since `Input(data)` holds a file's bytes as they are. `map=True` maps the file in place of reading it, and every call reads it as bytes, as it is at that call ([a buffer and a map](#a-buffer-and-a-map)). |
| `nbytes`, `kept_nbytes` | How many bytes are in the input as the library reads it, a `str`'s and a file's text as UTF-8; and how many bytes the readings kept of it take now, 0 until a call keeps one, more as calls keep more, and less again where the memory limit drops some. Neither can be set, and `len(held)` is refused, since it would count characters for one input and bytes for another. |
| `close()`, `closed` | `close()` lets go of the text and of every reading kept of it, and `closed` says whether it has; a call through a closed `Input` raises `ValueError`, as reading `nbytes` or `kept_nbytes` of one does, and `with Input(text) as held:` closes it where the block ends. |

An `Input` goes wherever a call takes a `str` or `bytes` as its input: the methods of `Pattern`
and `PatternSet`, `Match.explain` and `Match.format`, `Library.check`, `query`, `lines`, `head`,
`tail`, `records`, `detect`, `texture`, `templates`, `tokens`, the methods of a `Grammar`, a
`Bpe` and a `Prefilter`'s corpus, and every axis. The answer is the one the same call gives over
the text the `Input` was made from, in that text's type and units. A chunk pushed to a
`StreamScanner`, a literal a `Prefilter` is asked for and an example given to `infer` are a
`str` or `bytes`.

An `Input` answers one way, fixed when it is made. Read by `Input.from_file`, it holds the
file's text, and every call through it answers as text, in characters, a raw search among them.
Made from `bytes` or a buffer, or mapped by `map=True`, it answers in bytes. A script that wants
both readings of one file makes two inputs. The two readings can report one match at different
offsets: over a file that starts with the UTF-8 byte order mark and then the lines
`café error 42` and `plain error 7`, the raw search
`Pattern("error", bytes=True)` finds `error` at characters 5 to 10 and 20 to 25 through
`Input.from_file(path)`, and at bytes 9 to 14 and 24 to 29 through `Input(path.read_bytes())`,
as it does by `path=`. The text is the file less its mark, and `é` is one character and two
bytes.

A match found through an `Input` carries no `path`, whether the input was made from a `str` or
read from a file, as a match found over a `str` carries none. A match found by `path=` names
its file.

These calls read what an `Input` keeps, over the whole of it: `scan`, `find_iter`,
`captures_iter`, `count_by`, `group_by` and `distinct` of a pattern with the default `backend`;
a range of `lines`; `detect`; and the axes `magnitude`, `stress`, `shape`, `flow` at its token
grain, `observation` at its byte grain, `spectral`, `seam` and `redundancy`, where no `lib=`, `group=`,
`analytic=` or `english=` asks for another reading. Every other call reads the input's bytes as
it reads a `str`'s, `head` and `tail` among them, which read no further than the lines they give.

A scan through an `Input` takes a route a [resident](../cli/#resident) timed faster for a file
containing the same bytes, which it finds by the key of the text in the `Input`. A UTF-8 file
that opens with a byte order mark finds no such timings through `Input.from_file`, since its
text is the file less the mark, and a UTF-16 file's timings are of its bytes and not of its
text; both scan in the fixed order of routes, as a `str` does.

What every `Input` keeps counts against the one memory limit `set_lattice_memory` sets. A
reading dropped to make room is made again by the next call that needs it, and no answer
changes. A `str` or `bytes` handed to `scan` or to a table a second time is known by its buffer,
and its lex is kept from then on and checked against the bytes on each later call. An `Input`
keeps from its first call, and checks nothing where its bytes cannot change: a `str`, `bytes` or
a file's text.

A type hint names what an `Input` was made from: `Input[str]` or `Input[bytes]`, the second for
a buffer and a map too.

### A buffer and a map

`Input(buffer)` holds a buffer's bytes where they are, and `Input.from_file(path, map=True)`
maps a file, and both answer in bytes: matches are `bytes`, and positions count bytes. Their
bytes can change between two calls, so each call reads them as they are then, and the readings
an `Input` keeps of them carry the key of the bytes from which they were made: a call over bytes
that changed drops them and makes them again. The `Input` keeps the buffer exported, so a
`bytearray` refuses to be resized, with `BufferError`, until the input is closed; writing over
its bytes is allowed.

A call reads such an input with the interpreter lock held for the whole of its read and makes no
Python object while it reads, so no other Python thread runs then: a thread that writes the
buffer waits until the call ends, and the next call reads what it wrote. The scans, the
rewrites, `redact`, `split`, the tables, `lines`, `head`, `tail`, `records`, `Match.explain` and
`Match.format` read the bytes in place, and copy only what they hand out: the text of each match
and of each register, of each line a grep gives, of each piece a split cuts, and for a rewrite
with a callable the text around the matches as well, since the callable runs once the read is
over. The axes, `detect`, `query`, `templates`, `texture`, `tokens`, `Library.check` and the
methods of a `Grammar`, a `Bpe` and a `Prefilter`, which read their input in many passes, take
one copy of its bytes with the lock held, and read the copy with the lock released, as they read
`bytes`. One copy of 4 MB takes about half a millisecond, under 1% of `detect`, `texture`,
`tokens` or the slower axes over it; an axis that answers from a reading the `Input` keeps
answers over bytes in under a millisecond, and over a buffer the copy is most of the call, the
stress axis over 4 MB of prose taking 1.6 ms where it takes 0.6 over `bytes`.

What the lock does not cover: it keeps out Python threads alone. A writer outside Python, native
code on another thread writing the buffer's memory or another process writing a mapped file, can
change the bytes while a call reads them, and what the call answers then is not defined. A
script that shares a buffer or a mapped file with such a writer keeps the two separate, or hands
the calls a copy.

## Pattern

| Call | Answer |
|---|---|
| `Pattern(source, lib=None, *, bytes=False, tokens=False, decode=False)`, `parse(...)` | The compiled pattern, `source` read as `trex PATTERN` reads it ([the one search](../cli/#the-one-search)): a byte search where its signs are a byte search's, a token pattern where they are a token pattern's, read under `lib`: a `Library`, a pattern file's path or a directory's, read as its `.trex` files, or a list of them, which counts toward a token pattern; a bad pattern raises `ValueError` naming the byte ([pattern files](../pattern-files/)). `tokens=True` reads `source` as a token pattern. `bytes=True` reads it as a [raw search](../pattern-syntax/#a-raw-search) over a file's own bytes, or decoded with `decode=True`, and takes no `lib`; over a `str` a match that starts or ends inside a character raises `ValueError`. |
| `source`, `capture_names()` | The source text; the register names it binds. |
| `reading`, `reason` | `"tokens"` or `"bytes"`, the grammar in which `source` was read; why, as `trex --explain` says it, with the keyword for the other reading. |
| `is_match(input, ...)` | `bool`: whether it matches anywhere. |
| `find(input, ...)`, `captures(input, ...)` | The first `Match`, or `None` ([matches](../matching/#matches)). |
| `scan(input, ...)` | `list[Match]`: every leftmost, non-overlapping match. |
| `longest_end=True` | On `find`, `scan`, `find_iter`, `captures`, `captures_iter` and `grep`: fills each match's `longest_end`. |
| `find_iter(input, ...)`, `captures_iter(input, ...)` | The same matches one at a time, an iterator with a length. |
| `grep(input=None, *, path=None, before=0, after=0, context=None, invert=False, whole_line=False, max_count=None, ..., hidden=False, no_ignore=False, no_open=False, binary=False, globs=None, backend="auto")` | An iterator of `Line`: each line on which a match starts, or with `invert=True` each line no match touches, and the context lines around them, a count or a record unit's name on each side; `max_count` takes the first N matches, or N lines under `invert`; `path` is walked as `trex.files` walks it, one file read at a time ([context](../matching/#context), [selecting lines](../matching/#selecting-lines)). |
| `rewrite(repl, input, ...)` | The input with every match replaced: `repl` a template, or a callable taking a `Match` and returning the replacement in the input's type ([templates](../rewriting/#templates), [computed replacements](../rewriting/#computed-replacements)). |
| `rewrite_n(repl, input, n, ...)`, `rewrite_first(repl, input, ...)` | The first `n`, or the first, replaced ([the first matches](../rewriting/#the-first-matches)). |
| `diff(repl, path, *, context=3, max_count=None, backend="auto", head=None, tail=None, lines=None, record="line", hidden=False, no_ignore=False, no_open=False, binary=False)` | `str`: the unified diff a rewrite of the files `path` names would make, each file's in walk order, `""` where nothing matches; `path` a file, a directory or a list of them; a binary file named alone raises `ValueError` ([files](../rewriting/#files)). |
| `rewrite_file(repl, path, *, review=None, show_skipped=False, explain=False, ...)` | `int`: the replacements written into the files, each in the encoding in which its file is read; `review` is handed each change as a `Change` first, as `lib.fix` hands a fix; the rest as `diff` takes them ([files](../rewriting/#files)). |
| `redact(input, *, keep=None, mask="*", ...)` | Every match masked, the fields `keep` names left unmasked ([mask and keep](../redaction/#mask-and-keep)). |
| `redact_file(path, *, keep=None, mask="*", review=None, show_skipped=False, explain=False, ...)`, `redact_diff(path, *, keep=None, mask="*", context=3, ...)` | `int`, `str`: the files redacted in place, or the diff that would make, a pseudonym naming each value the same way in every file; the window and walk keywords as `diff` takes them ([files](../redaction/#files)). |
| `split(input)`, `splitn(input, limit)` | `list`: the pieces between matches, at most `limit` with the last unsplit. |
| `count_by(key, input, order="key", ...)` | `list[tuple[str, int]]`: the matches grouped by a report template, by key or, with `order="count"`, most frequent first ([count by a key](../aggregates/#count-by-a-key)). |
| `group_by(key, text=None, *, path=None, order="key", limit=None, sum=None, avg=None, min=None, max=None, percentiles=None, percentile_method="nearest", duration_unit="ns", binary=False, ...)` | `list[Group]`: the matches of `text`, or of the files `path` names, grouped by a report template, with the aggregates asked for ([aggregates](../aggregates/#aggregates)); `path` is a file, a directory walked as `count-by` walks one, or a list of them; a file holding a NUL byte is passed over unless `binary=True`, and one named alone raises `ValueError`. |
| `distinct(key, text=None, *, path=None, order="key", limit=None, binary=False, ...)` | `list[str]`: the distinct keys, as `trex uniq` prints them. |
| `fields` | `list[dict]`: the fields the pattern reads, from a pattern file's `fields` line or one per register. |
| `records(input)` | `list[dict]`: each record those fields read, its `lines` and `values` ([saving a build](../building-patterns/#saving-and-reusing-a-build)). |

A bad template raises `ValueError`, and a callable returning anything but the input's type
raises `TypeError`.

## Match

| Attribute | Meaning |
|---|---|
| `start`, `end`, `span()` | The span in the input's units. |
| `byte_start`, `byte_end`, `byte_span()` | The span in UTF-8 bytes. |
| `longest_end`, `byte_longest_end` | Where the match's longest reading ends, in the input's units and in bytes, where `longest_end=True` asked for it; `None` otherwise. |
| `line`, `column` | Where it starts, from 1, the column in characters. |
| `path` | The file it is in, `None` for text. |
| `pattern` | The name of the `PatternSet` member that made it, `None` for one pattern. |
| `text` | The matched text, in the input's type. |
| `captures` | `dict`: each register's text, `None` for one that took no part in the match; a register bound under a repetition has a list of every binding. Its names, and a `Finding`'s, are sorted by name, capitals ahead of small letters, as PowerShell's `Captures` and `Groups` list them; `capture_names()` gives the order in which the pattern writes them. |
| `m[ref]`, `group(ref)` | A register (`"e"`), a nested one (`"pair.k"`), one binding by index (`"k[2]"`), every binding joined (`"ip[*]"`), the whole match (`"0"`), a register by position (`"1"`), or any of them through accessors (`"e:domain"`, `"0:last4"`), `None` for a register that took no part; an unknown name raises `KeyError`, a bad accessor `ValueError`. |
| `capture_span(name)`, `capture_byte_span(name)` | Where the register bound, `None` where it took no part. |
| `value(name, unit="ns")` | The register's value parsed in its base unit, or `None`: a byte size in bytes, a duration in nanoseconds or `unit="ms"` or `"s"`, a timestamp as a UTC `datetime`, money and a percentage as `Decimal`, an address as an `int`, a version as its parts ([typed values](../matching/#typed-values)). |
| `kind(name)` | The kind of token the register binds (`"ip"`, `"timestamp"`, a declared shape's name), `None` where it binds more than one. |
| `explain(input)` | `dict` of `tokens`, `guards`, `readings` and `route`, the rung of the scan ladder that answered, for the input the match was found in ([explanations](../matching/#explanations)). |
| `format(template, input)` | `str`: a report template rendered at the match, as `scan --format` renders one, for the input it was found in: registers, `${line}`, `${col}`, `${path}`, `${pattern}`, `${start}` and `${end}`, and the readings `${@axis}` names ([report templates](../matching/#report-templates)). |

## Line

| Attribute | Meaning |
|---|---|
| `path`, `number` | The file the line is in, `None` for text, and its number from 1, as the input numbers it. |
| `text` | The line, in the input's type, without its line ending. |
| `is_match` | Whether the grep selected the line, as ripgrep's JSON marks a line `match`; `False` for a context line. |
| `matches` | The `Match` objects starting on the line, each with its `path`; empty for a context line and for a line selected because no match touches it. |

## Record

| Attribute | Meaning |
|---|---|
| `path`, `line` | The file the record is in, `None` for text, and the line on which it starts, from 1. |
| `start`, `end`, `byte_start`, `byte_end` | Its span in the input's units and in UTF-8 bytes. |
| `text` | The record, in the input's type. |
| `patterns` | The patterns found in it, each as it was given. |
| `to_dict()` | The record as a plain `dict` of these fields. |

## Detection

`detect()` answers a `Detection` ([detection](../detection/)).

| Attribute | Meaning |
|---|---|
| `len` | How long the input is, in its units. |
| `types` | `list[DetectedType]`: the types the whole input reads as, strongest first; the last says whether it is text or binary data. |
| `regions` | `list[DetectedRegion]`: the regions of the input in order, every unit in one, each with its `start` and `end` in the input's units, its `types` and the `regions` found inside it; empty where the whole input is one region containing no other. |
| `lines()` | The lines `trex detect` prints for the input, their offsets counting bytes. |
| `to_dict()` | The detection as a plain `dict`, its types and regions as `dict`s. |

A `DetectedType` has the type's `name` (`"png"`, `"json"`, `"text"` and the rest), `what` it
is, its `category` (`"audio"`, `"image"`, `"text"` and the rest,
[categories](../detection/#categories)), its `strength` (`"read"`, `"confirmed"`, `"signature"`,
`"measured"` or `"structure"`), its `fields`, a `dict` of what its header or its structure says
about the bytes under the names its category documents ([fields](../detection/#fields)), each
an `int`, a `float`, a `str` or a `bool`, its `evidence` as a list of phrases whose offsets
count bytes, the `lens` that reads it or `None`, and `inner`, the `Detection` of what that lens
unwraps, counted in bytes, or `None`.

## Group

| Attribute | Meaning |
|---|---|
| `key`, `count` | The key the group's matches rendered, and how many there are. |
| `sum`, `avg`, `min`, `max` | `dict`: each register the keyword named, to its aggregate; `None` where the group's matches bound no value. A sum is an `int` or a `Decimal`, an average an exact `fractions.Fraction`, a least or greatest value the type `Match.value` gives, a duration in `duration_unit` ([averages and percentiles](../aggregates/#averages-and-percentiles)). |
| `percentiles` | `dict`: each register `percentiles` named, to a `dict` of each percent asked for to its value. |
| `to_dict()` | The group as a plain `dict` of these fields. |

## PatternSet and StreamScanner

| Call | Answer |
|---|---|
| `PatternSet(patterns, *, bytes=False, tokens=False, decode=False)` | A set over patterns or their sources, each source read as `Pattern(source)` reads it: by inference, a raw search under `bytes=True`, a token pattern under `tokens=True` ([pattern sets](../matching/#pattern-sets)). |
| `PatternSet.from_file(path, *, bytes=False, decode=False)` | The set a pattern file declares, its patterns raw searches under `bytes=True`. |
| `names`, `len(s)` | Each member's name, or its index as text; the member count. |
| `is_match(input)` | Whether any member matches. |
| `matches(input)`, `matches_at(input, at)` | The indices of the members that match, or match at or after `at`. |
| `matches_with_spans(input)` | Each matching index with its first `Match`. |
| `scan(input, *, longest_end=False)` | `list[tuple[int, Match]]`: every match of every member, in position order. |
| `group_by(key, ...)`, `distinct(key, ...)` | `Pattern.group_by` and `distinct` over every member, `${pattern}` naming the member that made each match ([keys by place and by member](../aggregates/#keys-by-place-and-by-member)). |
| `StreamScanner(pattern)`, `StreamScanner(set)` | A scan of input fed in chunks ([streams](../tools/#streams)). |
| `push(chunk)`, `finish()` | The `(start, end)` byte spans, or `(member, start, end)` over a set, that can no longer change, and the rest at the end. |

## Library

| Call | Answer |
|---|---|
| `Library()`, `Library.load(*paths)`, `Library.shipped()` | An empty set of declarations; one declaring what the pattern files say, a directory read as its `.trex` files in path order; the shipped library ([libraries](../pattern-files/#libraries)). `Library(bytes=True)` and `Library.load(*paths, bytes=True)` read every `let` line and rule as a raw search, refusing a shape, a kind or a lens, and with `decode=True` its rules read a file decoded. |
| `shape(name, bytepat, *, after=False, accepts=(), rejects=(), replace=False)`, `kind(name, pattern, ...)`, `let(name, pattern, ...)` | Declares a shape, a `shape-after` with `after=True`, a kind or a sub-pattern, `accepts` and `rejects` its `test` line; a name already declared raises `ValueError` unless `replace=True` ([shapes](../pattern-files/#shapes)). |
| `declare(line)` | Declares one line as a pattern file writes it, a rule's lines among them. |
| `lens(name, expr, *, replace=False)` | Declares a lens a lens expression reads by `name`, as a `lens` line does; a lens declared here under `name` raises `ValueError` unless `replace=True` ([lenses](../pattern-files/#lenses)). |
| `include(*paths)`, `remove(*items)`, `clear()` | Declares what more files or directories say; takes names, included files or directories back out as one change, refusing with `ValueError` what an atom left would still read; takes everything out. |
| `names`, `files`, `len(lib)`, `name in lib`, `iter(lib)` | The names declared, in order; the files included; how many names; whether one is declared; each `Atom`. |
| `test()` | `list[AtomTest \| LensTest]`: each `test` line's outcome, in order, a `test lens` line's as a `LensTest` ([tests](../pattern-files/#tests), [lenses](../pattern-files/#lenses)). |
| `rules` | `list[Rule]`: the rules declared, in order. |
| `check(text=None, *, path=None, max_count=None, head=None, tail=None, lines=None, record="line", hidden=False, no_ignore=False, no_open=False, globs=None, binary=False)` | `list[Finding]`: the rules' findings over a text, or the files `path` names, walked as a scan walks them ([rules](../pattern-files/#rules)). |
| `fix(path, *, dry_run=False, context=3, review=None, show_skipped=False, ...)` | `int`: the fixes written, or with `dry_run=True` the `str` diff they make; `review` is a callable handed each `Change`, answering `True`, `False`, a replacement `str`, `"template"`, `"skip template"`, `"all"` or `"quit"` ([lint with rules](../../how-to/lint-with-rules/)). |
| `follow(path, *, max_count=None, keep_count=False, tail=None, lines=None, record="line", ...)` | `Follow`: an iterator yielding each finding once nothing arriving later can change it, as the files grow; a truncated or replaced file starts its `max_count` again unless `keep_count=True` ([following a file](../windows/#following-a-file)). |

| Class | Attributes |
|---|---|
| `Atom` | `name`, `form` (`"shape"`, `"shape-after"`, `"kind"`, `"let"` or `"rule"`), `definition`, `source` (`"library"`, the pattern file's path, or `"shipped"`), `description` |
| `AtomTest` | `name`, `passed`, `accepts`, `rejects`, `failures`, `file` |
| `LensTest` | `name`, `passed`, `accepts` and `rejects` (`bytes`), `failures`, `file` |
| `Lens` | `name`, `kind` (`"cut"`, `"unwrap"` or `"mixed"`), `source` (`"shipped"`, `"library"`, or the pattern file's path), `what` (a shipped lens's description, or a declared lens's expression) |
| `Rule` | `name`, `severity`, `message`, `pattern`, `fix`, `files`, `meta`, `tags`, `file`, `line` |
| `Finding` | `rule`, `severity`, `message`, `path`, `line`, `column`, `end_line`, `end_column`, `start` and `end` in the input's units, `byte_start`, `byte_end`, `text`, `fix`, `fix_span`, `captures`, `definition` (its `Rule`); `github()` the GitHub annotation, `format(template)` a report template rendered at it. |
| `Change` | `path`, `start`, `end`, `text`, `replacement`, `diff`, `template`, `later`, `index`, `total`, and `explanation`, `Match.explain`'s dict where `explain=True` asked for it and `None` otherwise: one fix, rewrite or masking put to a review. |
| `Token` | `kind`, `start`, `end`, `source_start`, `source_end` (its span in the input itself, past every lens that unwrapped it: characters of a str, bytes of bytes or a file), `text`, `value`, `member` (the member of a container from which the token was read, `None` for a token of the input or the file itself), `row` and `column` (over a database member, the row containing the token, by rowid or by its number from 1, and the column of its cell; `None` elsewhere), `path` (over a JSON text, the token's path as a JSON Pointer, a JSON Lines record's led by its line; over a table, `/row/column`; over an XML document, its XPath as lxml writes one, `/c/b[1]/@id`; over a YAML stream, a JSON Pointer whose first step is its document's number, `/0/jobs/build`; over a DICOM data set, its element's PS3.6 keywords and item numbers, `/ReferencedImageSequence/0/ReferencedSOPInstanceUID`, a tag for which the registry has no keyword as its eight hex digits, `/00091002`; `None` elsewhere), `fields` (over a MIDI event stream, a `dict` of the token's `track`, `tick` and `time` in seconds and, for an event, its own fields by its class, `channel`, `pitch`, `velocity`, `controller`, `tempo`, `len` and the rest, an `int`, a `str` or a `float`; empty elsewhere) ([tokens](../records/#tokens), [tokens through a lens](../records/#tokens-through-a-lens), [music](../pattern-syntax/#music), [structured data](../pattern-syntax/#structured-data)) |
| `Unit` | One supertoken, from `tokens(..., super=True)`: `layer` (`"supertokens"` for the cut's partition, else the layer's name, `"cells"`, `"text"`, `"pages"`, `"subtrees"`, `"keys"`, `"rows"`, `"waves"`, `"functions"`, `"prologues"`, `"beats"`, `"chords"`, `"notes"`, `"objects"`, `"arrays"`, `"members"`, `"records"`, `"vertices"`, `"faces"`), `role`, `start`, `end`, `fields` (what its fold says, each value as text: a cell's `column`, `type` and `value`, a row's `rowid`, `cells`, `bytes`, `page`, `origin` and each `rank.INDEX`, a page's and a subtree's counts, a measure's `number`, `meter`, `tempo`, `notes`, `events`, `ticks`, `tick`, `seconds` and `time`, a beat's, a chord's and a note's, an object's or an array's `path`, `len`, `keys`, `depth` and `bytes`, a member's `path`, `name`, `type`, `depth` and `bytes`, a record's `line`, `path`, `type`, `len` and `bytes`, an XML element's `path`, `name`, `namespace`, `line`, `len`, `keys`, `defaulted`, `depth` and `bytes`, and an attribute's `path`, `name`, `namespace`, `type`, `depth` and `bytes`, `namespace` and `defaulted` where it has them, a YAML mapping's `path`, `len`, `keys`, `depth` and `bytes`, a sequence's the same without `keys`, an entry's `path`, `name`, `type`, `depth` and `bytes`, each with `tag` and `anchor` where its node has them, an entry whose value is an alias with the anchor the alias names, and a document's `line`, `path`, `type`, `len`, `keys` and `bytes`, each with `tail`, the rest of its last line, where it is not 0, a mesh's face's `index` and `corners`, with an STL facet's `nx`, `ny`, `nz` and, binary, `attribute`, a vertex's `index`, `x`, `y` and `z`, and a PLY record's own scalar properties by their names, an `element` record led by its element's name, a DICOM element's `path`, `name` (its keyword, else its tag's eight hex digits), `type` (its VR), `depth` and `bytes`, a sequence's `path`, `name`, `len`, `depth` and `bytes`, and an item's and the data set's `path`, `len`, `depth` and `bytes`, `tokens` for a unit of another cut), `member` ([databases](../pattern-syntax/#databases), [music](../pattern-syntax/#music), [structured data](../pattern-syntax/#structured-data), [meshes](../pattern-syntax/#meshes)). |

Each has `to_dict()`. A fix skipped for overlapping an earlier one, the changes a template answer
passed over, a review that quits and a followed file truncated, replaced or removed are reported
through `warnings` as `trex.TrexWarning`, a `UserWarning`.

## Grammars, encoders, indexes and filters

| Call | Answer |
|---|---|
| `Grammar(source, *, start=None)` | A token grammar; `start` and `rules` name its rules ([grammars](../tools/#grammars)). |
| `parse(text=None, *, path=None)`, `accepts(...)`, `count(...)`, `best(...)`, `probability(...)` | The `ParseNode` tree or `None`; whether it parses in full; its derivations; the most probable one's probability and all of them together. |
| `segment(text, dictionary)`, `count_segmentations(...)`, `best_segmentation_probability(...)` | `list[Tiling]`: each tiling of a run-together string the grammar accepts, most probable first, with its `words`, `probability` and `parses`; every parse of every tiling counted; the first tiling's probability ([segmentation](../tools/#segmentation)). |
| `Bpe.train(text=None, *, path=None, merges=1000, max_bytes=None)`, `Bpe(model)`, `Bpe.load(path)` | An encoder learned from a corpus, read from model text, or read from a model file ([byte-pair encoders](../tools/#byte-pair-encoders)). |
| `encode(text=None, *, path=None)`, `save(path)`, `merges`, `model`, `len(bpe)` | `list[str]`: the subwords; the model written; how many merges and their text. |
| `Index.build(path, *, hidden=False, no_ignore=False, globs=None)`, `Index.load(path)` | Writes the tree's `.trex-index` and returns it; reads one, raising `FileNotFoundError` where none is ([indexes](../tools/#indexes)). |
| `candidates(pattern, ...)`, `root`, `path`, `files` | `list[str]`: the files a scan of `pattern` must read; the tree, the index file and how many files it covers. |
| `Prefilter(text=None, *, path=None, kind="bloom")` | A presence filter over a corpus's n-grams, `"bloom"`, `"cuckoo"` or `"xor"` ([prefilters](../tools/#prefilters)). |
| `might_contain(literal)`, `test(*literals)`, `verify()` | `False` means absent; `list[LiteralTest]`, each answer beside an exact search; `list[FilterCheck]`, each filter's contract probed over the corpus. |

## Axes

The submodule `trex.axes` reads the [axes](../axes/), one function per axis, each over the text
positionally or the file at `path=` and giving one report with the fields of PowerShell's
`Measure-Trex` report in snake case. Offsets are in the input's units, a point inside a
character reported at the character's offset, and a text taken from the input comes back in its
type. `detail=True` adds every frame; every report and frame has `to_dict()`.

| Function | Options | Report |
|---|---|---|
| `magnitude(...)` | `lib=`, `grain="token"`, `"byte"` or `"super"`, `jump_threshold=`, `outlier_sigma=`, `numbers=True`, `lens=` (the numbers read through a lens, with `numbers=True`; a `path=` may be binary) | `MagnitudeReport`: `tokens`, `total_energy`, `peak`, `jumps`, `outliers`, `frames`, `grain`, `numbers`, a `NumberReport` with `numbers=True`: `count`, `unread`, `zeros`, `decimals`, `finest`, `step` (a `decimal.Decimal`), `leading`, `law_distance`, `kinds`, `or_bits`, `low_zero_bits`, `high_bits`, `width`; with `lens=` and `grain="super"` `number_tiles`, each supertoken's `NumberTile` of the lens's reading: `start`, `end`, `count`, `zeros`; and with `grain="super"` `supertokens`, each supertoken's `MagnitudeSupertoken` over its tile: `offset`, `text`, `tokens`, `mean`, `max`, `energy`, `numbers`. |
| `stress(...)` | `lib=`, `grain="token"`, `"byte"` or `"super"`, `peak_min_depth=`, `fracture_min_depth=`, `indentation=True`, `unpaired=True` | `StressReport`: `tokens`, `max_depth`, `peak_load`, `peaks`, `fractures`, `frames`, `indentation` (an `Indentation`), `unpaired` (an `Unpaired`, with each kind's `Brackets`), `grain`, and with `grain="super"` `supertokens`, each supertoken's `StressSupertoken` over its tile: `offset`, `text`, `tokens`, `max_depth`, `mean_depth`, with `indentation=True` `lines`, `indented`, `widest`, and with `unpaired=True` `unpaired`. |
| `flow(...)` | `lib=`, `signal="magnitude"`, `"stress"` or `"length"`, `grain="token"` or `"super"`, `analytic=True`, `window=`, `steady_band=` | `FlowReport`: `tokens`, `grain`, `units`, `signal`, `peak_momentum`, `reversals`, `latency`, `analytic`, `frames` |
| `clock(...)` | `spans=0` | `ClockReport`: `stamps`, `undated`, `whole` and `spans`, each a `ClockSpan`: `start`, `end`, `stamps`, `forward`, `same_time`, `back`, `mean_gap_ms`, `gap_variation`, `longest_gap_ms`, `longest_gap_line`, `largest_back_ms`, `largest_back_line`, `span_seconds`, `per_second`. |
| `observation(...)` | `lib=` at the token and super grains, `grain="byte"`, `"token"` or `"super"`, `contested_threshold=`, `contested_min_gap=` | `ObservationReport`: `grain`, `units`, `peak`, `contested`, `frames` |
| `gravity(...)` | `lib=` at the token and super grains, `grain="token"`, `"byte"` or `"super"`, `group=` at the token grain, `top=8` | `GravityReport`: `grain`, `units`, `types`, `strained`, `weakest`, `classes`, `frames` |
| `siblings(paths)` | `grain="byte"`, `"token"` or `"super"`, `by="position"` or `"content"`, `exact=True` with `by="content"`, and the layer keywords as the other axes take them, `by="content"` cutting each file into a text layer's units alone: `paths` names the two files or more to compare, and no text is taken | `SiblingsReport`: `paths`, `siblings`, and `bytes`, `lines`, `tokens` and `kinds`, each a `SiblingAgreement`: `positions`, `in_two_or_more`, `matching`, `differing`, `matching_share`, `matching_from_start`, `longest_run`; `grain`, `layer`, and with `grain="super"` `supertokens`, each supertoken's `SiblingsSupertoken` over its tile: `offset`, `text`, `tokens`, `kinds`. With `by="content"`, a `PairedSiblingsReport`: `paths`, `siblings`, `pairing` (`"top-down"`, or `"exact"` with `exact=True`), and `lines`, `tokens` and `supertokens`, each a `SiblingAgreement`; `grain`, `layer`, and with `grain="super"` `tiles`, each a `PairedSiblingsSupertoken`: `offset`, `text`, `lines`, `tokens`. |
| `context(...)` | `lib=`, `fold="window"`, `"unit"`, `"units"`, `"enclosing"`, `"echo"`, `"regime"`, `"phase"` or `"key"`, `token_window=`, `unit_window=` | `ContextReport`: `fold`, `tokens`, `units`, `period`, `live_periods`, `alignment`, `agreement`, `frames` |
| `units(...)` | `lib=`, `layer=`, `below=` (a layer whose units each unit holds), `key="text"`, `"folded"` or `"orbit"`, `group=` with `key="orbit"` (`"identity"` by default) | `UnitsReport`: `layer`, `below`, `key`, `group`, `echoed`, `shaped`, `units`, each a `UnitRelations`: `index`, `offset`, `length`, `text`, `echo`, `echoes`, `shape`, `shapes`, `seam`, `bound`, and `holds`, a `UnitHolds` with `below=`: `units`, `crossing`, `fewest`, `most`, `mean`. |
| `relation(...)` | `lib=`, `grain="token"`, `"byte"` or `"super"` (with `references=True`), `canonical=True`, `references=True` | `RelationReport`: the graph's counts, holonomy, holography, curvature, topology, geodesic and entanglement readings, `canonical`, `edges`, `chords`, `frames`, `references`, a `ReferenceReport` with `references=True`: `numbers`, `lengths`, `lengths_by_chance`, `offsets_made`, `offsets`, `offsets_by_chance`, `links`, `counts`, `longest`, `chains`, `grain`, and with `grain="super"` `supertokens`, each supertoken's `ReferenceSupertoken` over its tile: `offset`, `text`, `numbers`, `lengths`, `offsets`, `counts`, `links`. |
| `spectral(...)` | `grain="byte"`, `"token"` or `"super"`, `classify=True`, `cp_threshold=`, `cp_floor=`, `cp_min_gap=` | `SpectralReport`: `hop`, `change_points`, `entropy_minimum`, `entropy_mean`, `entropy_maximum`, `periods`, `timeline`, `regions`, `frames`, `grain`, and with `grain="super"` `supertokens`, each supertoken's `SpectralSupertoken` over its tile: `offset`, `text`, `tokens`, `mean_entropy`, `period`, `period_strength`. |
| `seam(...)` | `grain="byte"`, `"token"` or `"super"`, `order=`, `passes=`, `english=True`, `cut_threshold=`, `lean=True` | `SeamReport`: `order`, `segments`, `lean` with `lean=True` (its `bytes` and `tokens`, each a `Lean`; `None` without it), `frames`, `grain`, and with `grain="super"` `supertokens`, each supertoken's `SeamSupertoken` over its tile: `offset`, `text`, `tokens`, `forward`, `backward`, `cuts`, `strongest`. |
| `memory(...)` | `lib=`, `grain="byte"`, `"token"` or `"super"` | `MemoryReport`: `bytes` and `tokens`, each a `Dependence`: `units`, `information` (each an `Information` of `distance` and `bits`), `chance`, `remembers`, `decay_from`, `power_slope`, `power_share`, `exponential_slope`, `exponential_share`, `hurst`, `hurst_share`, `hurst_smallest`, `hurst_largest`; `grain`, and with `grain="super"` `supertokens`, each supertoken's `MemorySupertoken` over its tile: `offset`, `text`, `bytes`, `tokens`. |
| `redundancy(...)` | `grain="byte"`, `"token"` or `"super"`, `detail=False`, `surprisal=False` | `RedundancyReport`: `bytes`, `copied`, `phrases`, `copies`, `distance_bits`, `longest`, `repeats`, `grain`, with `surprisal=True` `surprisal_bits` and `surprisal_bits_a_byte`, and with `grain="super"` `supertokens`, each supertoken's `RedundancySupertoken` over its tile: `offset`, `text`, `bytes`, `copied`, `copies`, `phrases`, `surprisal_bits_a_byte`. |
| `echo(...)` | `lib=`, `grain="token"`, `"byte"` or `"super"`, `group="identity"`, `structure=True`, `max_period_cv=` | `EchoReport`: `group`, `tokens`, `keyed`, `distinct`, `novel`, `echoed`, `novelty`, `echo_rate`, `echoes`, `structures`, `frames`, `grain`, and with `grain="super"` `supertokens`, each supertoken's `EchoSupertoken` over its tile: `offset`, `text`, `tokens`, `novel`, `echoed`. |
| `orbit(...)` | `lib=`, `group="shape"`, `same_as=`, `fields=False` | `OrbitReport`: `group`, `tokens`, `forms`, `orbits`, `classes`, `matches`, `segments`, `frames`, and `fields`, a `FieldReading` with `fields=True`: `records`, `multi_field`, `distinct_written`, `distinct_in_order`, `distinct_any_order`, `order_only`. |
| `shape(...)` | `lib=`, `grain="token"`, `"byte"` or `"super"`, `group=`, `template_strength=` | `ShapeReport`: `group`, `tokens`, `dominant_period`, `dominant_strength`, `regions`, `change_points`, `frames`, `grain`, and with `grain="super"` `supertokens`, each supertoken's `ShapeSupertoken` over its tile: `offset`, `text`, `classes`. |

Every report also carries `path` and `length`. Spectral, seam and redundancy read bytes and
take no `lib=`, and observation and gravity take none at the byte grain. `detail=True` adds the
frames, and for context each [supertoken](../../explanation/architecture/#supertokens)'s
`agreement` too. A context frame has one object per axis, `magnitude` through `flow`, each
`None` where the context folds no token. Two fields are renamed from
PowerShell's because their names are Python keywords: the `class` of a shape frame, a gravity
frame and a gravity class is `class_`, and a relation edge's or chord's first token `from_`.

At `grain="super"` every axis but memory takes `layer=`, the units read: `"role"`, the role cut's;
`"line"`, `"sentence"`, `"clause"`, `"paragraph"` or `"document"`, the text's;
`"record"`, the records of the cut detection reads the input through, refused where a lens
decodes the input's bytes; or `"partition"`, the caller's own, which `partition=` gives as a
sequence of `(start, end)` tuples in the input's units. With no layer, rule or partition given,
the layer is the one detection reads the input at: `"line"` where it reads as a log,
`"sentence"` where it reads as prose, and `"role"` otherwise. `sentence_marks=` (`"marks"`, `"no_lowercase"` by default or
`"not_abbreviated"`), `line_ends=` (`"no_lowercase"` by default or `"never"`) and `clause_marks=`
(`"every"` by default or `"strong"`) name the rules a sentence's and a clause's ends are read by,
as the [command line's](../cli/#axis-commands) flags of the same names do. `context` and `units`
always read supertokens and take them with no grain, and `siblings` reads the first file's units, its
partition in the first file's characters. `units` reads `below=` as `layer=` names a layer, but not
`"partition"`, and gives each rule to whichever of its two layers reads by it. A report's `layer` names the layer read, `None` at
another grain. A `trex.Input` reads its kept readings for the role cut and for each text layer,
the second reading at a layer from what the first kept, and folds a partition or a lens's
records over its text. The keywords at another grain, a rule for a layer that reads no unit by it, a
partition beside another layer, and spans out of order or past the input raise `ValueError`.

## Functions

| Call | Answer |
|---|---|
| `head(n, input=None, *, path=None, record="line")`, `tail(n, ...)`, `lines(range, ...)` | The first `n`, last `n`, or range `"A..B"` of an input or of the file at `path`, read from the end nearest the part ([first, last and a range](../windows/#first-last-and-a-range)). |
| `follow(pattern, *paths, from_end=True, max_count=None, keep_count=False, lib=None)` | An iterator of `Match`: each match of `pattern`, a `Pattern` or its source read under `lib`, as the files grow, from each file's end or with `from_end=False` its start, its file in `path`; a file truncated, replaced or removed is a `TrexWarning` and is read again from its start ([following a file](../windows/#following-a-file)). |
| `follow_lines(*paths, tail=None, lines=None, record="line")` | An iterator of `Line`: each line the files gain, after each file's last `tail` lines or its open `lines` range, one of them given, as `trex tail -f` prints them ([following a file](../windows/#following-a-file)). |
| `follow_rewrite(pattern, repl, path, *, tail=None, lines=None, record="line", max_count=None, keep_count=False, lib=None)`, `follow_redact(pattern, path, *, keep=None, mask="*", tail=None, lines=None, record="line", lib=None)` | An iterator of `str`: each line of the file rewritten or redacted, without its ending, the window or the whole file first, then what it gains, as `rewrite --follow` and `redact --follow` write it ([following a file](../windows/#following-a-file)). |
| `scan_stats()` | `ScanStats`: what the last scan or grep on this thread read and found, every field `--stats` prints, or `None` before any ([statistics](../matching/#statistics)). |
| `query(patterns, input=None, *, path=None, require="any", at_least=None, exclude=(), record="line", record_start=None, record_span=None, max_count=None, lib=None, bytes=False, decode=False)` | `list[Record]`: the records containing any, all or none of the patterns, or `at_least` of them, and none of `exclude`, a record being a line, another unit, or one made by `record_start` or `record_span` ([record queries](../records/#record-queries)); `bytes=True` reads every pattern as a raw search and each record as bytes at the file's offsets. |
| `set_date_order(order)` | `"dmy"` or `"mdy"`: which field of an all-numeric slash date is the day, as `--date-order` sets it. |
| `set_lattice_memory(memory)` | Sets how much memory this process may use for kept readings, which a later scan of the same input reuses: a str in the form `TREX_LATTICE_MEMORY` takes (`'4GiB'`, `'512MiB'`, `'1/16'` for one sixteenth of the memory the process may use, or `'0'` to keep nothing) or an int of bytes; a reading that does not fit is made for its scan and then dropped, and a str in any other form raises `ValueError` saying what is wrong with it. |
| `files(paths='.', *, hidden=False, no_ignore=False, no_open=False, binary=False, globs=None, types=None, types_not=None, texture=None, texture_not=None, sort=None, reverse=False)` | `list[str]`: the files a scan of `paths` reads, as `trex scan --files` lists them; an error the walk or a read meets raises `OSError` ([files and directory trees](../matching/#files-and-directory-trees)). |
| `read(path)` | `str`: the file's text decoded as a scan decodes it ([files and directory trees](../matching/#files-and-directory-trees)). |
| `texture(input=None, *, path=None)` | `tuple[str, int]`: the texture most of the text has and, for a table, its period; `None` for text with no region ([texture](../matching/#texture)). |
| `records(text, unit)` | `list[tuple[int, int]]`: the records of a unit `--record` names ([record units](../records/#record-units)). |
| `templates(text=None, cut=None, *, path=None, against=None, novel=False, rare=False, record="line", record_start=None, record_span=None, head=None, tail=None, lines=None, hidden=False, no_ignore=False, no_open=False, binary=False, lib=None)` | `list[dict]` of `count`, `records`, `readable`, `pattern`, `rare`, `novel` (`None` without `against`) and `covered`, most records first, of a text or the files `path` names read as one stream; `against` is the other input's text, or a path or a list of them; `cut` is `--cut` ([templates](../building-patterns/#templates), [against another input](../building-patterns/#against-another-input)). |
| `detect(text=None, *, path=None)` | `Detection`: what the input is, the types its bytes read as with their evidence and the regions inside it; a file is read as its bytes are, binary included ([detection](../detection/)). |
| `tokens(text=None, *, path=None, whitespace=False, lib=None, binary=False, lens=None, verbose=False, super=False, layer=None, sentence_marks=None, line_ends=None, clause_marks=None)` | `list[Token]`: the tokens the input reads as through detection, or through the lens expression `lens` gives, the spans in the bytes the reading's cut read, whitespace left out unless asked for; a lens that cannot read the input is a `TrexWarning`, and the input is read through detection, and an XML entity whose references the cut keeps as written is one too; `verbose=True` names the lenses detection applied on `sys.stderr`; a file whose bytes, as the cut reads them, hold a NUL byte raises `ValueError` unless `binary=True`; a reading the system refused memory raises `MemoryError`, one it refused a spill store raises `OSError`, and where `TREX_SPILL` has a value the reading does not take, `ValueError`, each with the reading's words; a path naming a container lists every member's tokens, each naming its `member`, and a path naming one member lists that member alone; `super=True` gives `list[Unit]`, the supertokens in place of the tokens, or with `layer=` each unit of the layer it names, its length in tokens its one field, read by the rules the axes' keywords of the same names name ([tokens](../records/#tokens), [tokens through a lens](../records/#tokens-through-a-lens), [detection as the default reading](../detection/#detection-as-the-default-reading)). |
| `lenses(lib=None)` | `list[Lens]`: the lenses a lens expression can name, the ones TREX ships and then the ones `lib` declares, each with its kind, its source and what it reads ([listing lenses](../records/#listing-lenses)). |
| `sarif(findings, *, lib=None)`, `findings_json(findings)` | `str`: one SARIF 2.1.0 document, listing `lib`'s rules; one JSON array, as `scan --rules --json` writes ([lint with rules](../../how-to/lint-with-rules/)). |
| `infer(examples, anchored=False, against=[], ...)` | `str`: the pattern every example matches, missing each of `against` ([a pattern from examples](../building-patterns/#a-pattern-from-examples)). |
| `infer(examples, marked=[...] \| fields={...} \| marks_in_lines=True, unanchored=False, no_mint=False, mint_shapes=False, lib=None)` | `Built`: the pattern extracting the fields ([a pattern that extracts fields](../building-patterns/#a-pattern-that-extracts-fields)). |
| `escape(text)` | `text` as a pattern matching it literally. |
| `set_now(secs)`, `set_tz_offset(secs)` | The instant `now` reads, `None` for the wall clock; the zone offset, in seconds east of UTC, given to a timestamp with no zone ([typed value predicates](../pattern-syntax/#typed-value-predicates)). |
| `version()`, `__version__` | The engine's version. |
| `device_available()` | Whether a CUDA device is present. |

## Built

| Attribute | Meaning |
|---|---|
| `pattern`, `str(built)` | The pattern, one branch per shape. |
| `format` | The `--format` template writing every field. |
| `file` | The pattern as a file `lib=` and `PatternSet.from_file` read. |
| `declarations` | The `shape` lines `mint_shapes` declared. |
| `suggestions` | `list[tuple[str, list[str]]]`: the library value classes containing every value of a field. |
| `fields`, `shapes`, `rows`, `records` | The report as lists of dicts. |

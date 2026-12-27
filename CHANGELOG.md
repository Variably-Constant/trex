# Changelog

All notable changes to TREX are recorded here. The Rust crate (`trex-re` on
crates.io), the Python package (`trex-re` on PyPI) and the PowerShell module
(`Trex` on the PowerShell Gallery) share one version number and release
together. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). A version heading
links to the GitHub release that published it, where there is one. The
repository ships as a single commit that is rewritten on every release, so
this file, not the commit log, is the record of what came before.

Each version after 0.2.0 groups its changes by where they show. Every
surface lists a change in the shared core that the command line, Rust,
Python and PowerShell all see. Command line, Rust, Python and PowerShell
each list what changed for that surface, even when the cause is in the
core, so a reader of one surface finds everything that touches it in one
place. Documentation lists changes to the documentation alone. Within
each, changes are listed as Breaking, Added, Changed, Removed and Fixed.
0.2.0 and earlier list their changes by kind alone.

## [0.5.0] - 2026-12-27

### Every surface

#### Breaking

- With no layer named, the memory axis at the supertoken grain reads the
  units of the default layer, as every other axis does: lines for a log,
  sentences for prose and the role cut otherwise. It read the role cut's
  units; `--layer role`, `layer="role"` and `-Layer Role` still do.
- In a TREX pattern, a word without quotes is that whole word: `ERROR` is
  the same as `"ERROR"`. It was read letter by letter, so
  `trex.Pattern("ERROR")`, `Select-TrexMatch ERROR` and a pattern file with
  such a word found nothing. A quantifier after a word repeats the word.
- These patterns are errors now: one that uses a name that nothing saves, as
  `\W =who`, and one with a count in the wrong order, as `\N{3,1}`. The
  message gives the correct form.
- A grammar with a reference to a rule that it does not have, with a rule
  declared twice, or with an empty literal is an error.
- A declared shape matches whole words only: ``code = `[A-Z]{3}` `` does not
  match `ABC` in `ABCD`. The word `prefix` after the regular expression lets
  the shape be the start of a longer word. Python has `prefix=True` for it, and
  PowerShell `-Prefix`.
- The magnitude of a duration, a size, a percentage, an amount of money or a
  quantity is that of its value, whatever its unit: `1.9s` and `1900ms` are
  equal. It was that of its length as a text.
- `\M{>3}` leaves out a magnitude of exactly 3, and `\M{<3}` too. `\M{>=3}` and
  `\M{<=3}` take it.
- `trex escape`, `trex.escape`, `ConvertTo-TrexLiteral` and `trex::escape` give
  the text as one quoted text, `"a = b"`, and not a quoted text for each token.

#### Added

- A quoted text of several tokens, such as `"->"` or `"disk full"`, matches
  exactly that text, with its spaces. It found nothing.
- Every command reads a compressed file, such as `app.log.gz`, as the text in it,
  also in a folder. The formats are gzip, xz, bzip2, Zstandard, lzip and
  compress. `--no-open`, `no_open=True` and `-NoOpen` turn this off for a search,
  and the standard input is always read as it is.
- A search of a program or a database that you name reads its parts without
  `--binary`. Each row of a table is one line, with a tab between two cells, and
  a match gives the table: `shop.db/orders:2:12`. For the default command and
  `grep` in Python, each text of a program is a line. In a folder the rule for
  binary files is as before.
- A path can name a folder or an archive inside an archive, as
  `release.zip/config`, and every file in it is read. The commands that measure a
  text, such as `trex context`, take a path into an archive, too.
- `TREX_LATTICE_MEMORY` takes a size such as `2GB`.
- The memory axis takes the layer a caller names at the supertoken grain,
  on every surface: `trex memory --layer NAME` with `--sentence-marks`,
  `--line-ends`, `--clause-marks` and `--partition`;
  `trex.axes.memory(layer=..., sentence_marks=..., line_ends=...,
  clause_marks=..., partition=...)`, whose report gains `layer`; and
  `Measure-TrexMemory -Layer` with `-SentenceMarks`, `-LineEnds`,
  `-ClauseMarks` and `-Partition`, whose report gains `Layer`. A
  `trex.Input` or a `Trex.Input` reads a text layer's units, and each unit's
  reading joined from its kept readings.

#### Changed

- A message about a mistake in a pattern gives the position, the reason and
  the correct form: ``unknown name \{emial}; did you mean \{email}?``. Where
  the text is also a regular expression, a second line says how to search for
  it as one. Where it is neither, that line has the pattern in quotes for the
  text itself.
- A search that follows a file refuses a pattern that needs the whole input, and
  names the part that does: a unit such as `\{assign}`, or a condition such as
  `~"text"`. A pattern with a unit was accepted.
- A redaction also searches the text inside quotes, as in
  `{"email":"ann@example.com"}`, so one pattern can mask more than a scan finds.
  Where a condition compares with the rest of the input, that text is not
  searched, and a message says so.
- Two times without a date are compared by the nearest step, also at midnight:
  `00:01` is two minutes after `23:59`.
- An IPv4 address in its IPv6 form is the same address for a condition on its
  value or its network, and for `=ip` and `=subnet`: `::ffff:10.0.0.7` is in
  `10.0.0.0/8`. `{v4}` and `{v6}` compare the form in which it is written.
- Messages and help texts say "saved name", as the documentation does, where
  they said "register" or "capture".
- A sum or an average of values of different kinds, such as a mass and a
  frequency, is empty. It was one number without a unit. A message gives the
  reason, also for a minimum, a maximum and a percentile without a value.
- `trex infer` and its functions read several records in one line, also where
  the same separator is between the fields and between the records, and give
  each record once. Three new errors name what is missing in a marked line.
- `trex templates` and its functions read the lines with the declared names, so
  the form of a line has `<ticket>` where it had `OPS-<number>`. The names were
  only used for the pattern of a record.

#### Fixed

- Redaction: a part to keep that the kind of the value never has, as the host
  of an email address, is an error. A value of another kind is masked
  completely, with a message. Both left the whole value readable. The mask
  `shape` covers the letters and digits of every script.
- `\E` finds an email address with letters of every script, such as
  `jürgen@müller.de`, and one that starts with `_`. A text in another script
  directly beside an address is not a part of it, so `\E` finds
  `ann@example.com` in `联系ann@example.com谢谢`.
- A search in an indexed folder reads every file that can match. It left out
  files for conditions on a duration, money, a percentage, a quantity or a
  time in another time zone, for a quoted text such as `"10.0.0.5"`, for files
  in UTF-16 and for texts inside archives.
- A template writes its own text as it was given, also with letters such as
  `ü`.
- `\{jwt}` reads a token without a signature, so `\{jwt}{alg:none}` finds
  unsigned tokens.
- `bytes=5120 ms=48` is two numbers with two names, and not a quantity with
  the next field's name. `10MB/s` is one quantity.
- `::ffff:10.0.0.7` is one address, the last pairs of a certificate's
  fingerprint are no address, and a URL ends at a control character.
- `A || B` takes the longer side also where that side has a choice, an
  optional part or a repetition. An atomic group and a lazy repetition work
  for more than 255 rounds.
- A unit of several tokens, such as `\{assign}`, is read whole: a saved name has
  its whole text, and a condition on the text before a match sees all of it. A
  unit can be in a set, as in `[\{assign} "->"]`.
- `\{money}` has the parts `value` and `unit`, as a quantity does.
- `${path:name}` gives the file's name also for a path with both `/` and `\`.
- A declaration cannot take the name of a built-in kind, such as `string` or
  `tag`.
- A long run without spaces takes time in proportion to its length. A
  streamed line gives the same tokens as the whole file.
- A grammar gives a tree for every text that it accepts, in any order of its
  alternatives. Long lists do not overflow the stack, and nested parentheses
  do not take exponential time.
- `trex detect` and its functions list no formats that are not there: no MPEG
  audio, AC-3, compressed data, transport stream or font by chance in the code
  and tables of a program, and no pixels in sound. A region of frames, pages
  or packets ends with the last one, and a font, a WebAssembly module or a BPG
  image inside other data ends where it ends. AC-3 streams show their bitrate
  and channels, and E-AC-3 is read.
- The deleted rows of a SQLite database: rows of small tables, several rows in
  one free block, and rows on pages that another table uses now are found. A
  row that the table still has is not listed as deleted.
- Files with bytes that are not text: a rewrite keeps these bytes, positions
  are right on every surface, and a followed file reads a character whole that
  its end cuts.
- A diff shows the lines between two changes as unchanged and marks a last
  line without a line end, so `git apply` takes it. Where the new text is the
  same as the old one, a message says so.
- Pattern, grammar, word and model files can be in UTF-16.
- A wrong value of an environment variable of TREX is one plain error.
  `TREX_TRACE=0` turns the trace off.

### Command line

#### Added

- The default command searches for the text as you typed it where the text is no
  valid pattern, such as `{{ user }}`, or where its pattern finds nothing. A
  message says so, and `-F` searches for the text without it.
- The default command opens archives, as `trex scan` does, and gives the name of
  the file in the archive: `logs/old.zip/app.log:2:...`. `--no-open` turns this
  off. `--first`, `--last` and `--lines` without a pattern print the lines of
  such a file: `trex --first 5 old.zip/app.log`.
- `-F` works with `--spans`, `--top`, `--count-by` and `--uniq`.
- The default command and `trex grep -t` take `--lib`, `--kind`, `--shape`,
  `--shape-after`, `--let` and `--declare`, as `trex scan` does.
- `trex -t`, `trex grep -t` and `trex scan` print a message where the TREX
  pattern is empty, since it matches nothing.
- A search of single lines prints a message where the pattern has a condition
  on other lines, or where a match can cover several lines.
- `trex rewrite` and `trex redact` print a message where nothing matches, and
  `--require-match` gives exit status 1.

#### Changed

- The default command finds a text of several words, and one such as
  `os.environ`, in a folder and in piped input as it does in a file. It finds
  `@staticmethod`, which was an error.
- The default command and `trex grep` read a pipe line by line, so the matches
  of a running program appear at once.
- `--top`, `--count-by` and `--uniq` of the default command count the matches
  that its lines show.
- A list of units that has every one of them says `all 9`. It said `every 1 of 9`.
- `NO_COLOR` turns off the colors of a terminal.

#### Fixed

- A table prints its totals as plain values, such as `155.75` and `2000 g`, and
  not as JSON with quotation marks.
- `trex PATTERN --last N` works for piped input and for the working folder.
- Two inputs for a command that reads one input are an error. Eighteen
  commands read only the last one. A second `--text` is an error in every
  command, and so is a path beside `--text` in `trex templates`, `trex top`,
  `trex count-by` and `trex uniq`, which did not read the path.
- Five lists of the axis commands follow `--limit`, and each list that a limit
  cuts says how much it left out.
- `trex scan logs/old` prints `logs/old/a.log` on Windows, and not
  `logs/old\a.log`.
- A record query such as `trex scan --any` prints the text of a record that is a
  part of a line, and not the whole line.
- `trex grammar` refuses two result options together, and `--start`, `--prob`
  and `--dict` where they do nothing. `trex prefilter` with nothing to check
  is an error.
- `trex.exe` of a release has the C runtime inside, so it starts on a computer
  without the Visual C++ runtime. The one of 0.4.0 needed it.
- The Linux program of a release needs glibc 2.28 or later, as in Debian 10,
  Ubuntu 20.04 and RHEL 8. The one of 0.4.0 needed glibc 2.39.

### Rust

#### Breaking

- `trex::window::Asked` has the new field `growing`,
  `trex::infer::build::BuildError` the variants `Between`, `Adjacent` and
  `Inside`, and `trex::pattern_reading::Why` the variant `NoToken`.
- `trex::ast::Atom` has the new variant `Text`, a quoted text of several tokens,
  and `trex::ast::MagPred` the variants `Gt` and `Lt`. `trex::custom::TokenShape`
  and `trex::declarations::AtomDecl` have the new field `prefix`.
- `trex::files::WalkOptions` has the new field `contents`, and
  `trex::files::Source::Member` the field `named`. With the default options a
  walk gives a compressed file as its text, and a table of a database that was
  given by name as lines of text; `Contents::Stored` gives the stored bytes.
- A pattern cannot move the parts out of a `trex::grammar::Node`, which frees
  its children without recursion. `Node::fold` computes a value from the
  whole tree, and a pattern can still borrow the parts.

#### Added

- Every error type of the library is a `std::error::Error`, so `?` converts it.
  `ParseError`, `TemplateError`, `GrammarError`, `aggregate::ColumnError` and
  `pattern_reading::ReadError` print what is wrong and where.
- `trex::environment::check` reads every variable of TREX and gives the first
  wrong one. `trex::encoding::read_text` reads a text file in any Unicode
  encoding.
- `Pattern::reads_other_lines` and `Pattern::can_cover_lines` give the reason
  why a search of single lines can find less than a search of the whole text.
  `ReadError::only_one_refused` gives the kind of pattern that refused a text
  where the other kind accepts it.
- `Template::parse_of_kinds`, `Template::parse_report_of_kinds` and
  `Keep::parse_list_of_kinds` refuse a part that the kind of a saved value
  does not have. `Keep::misfits` counts the values without the part, and
  `Keep::written` gives the part as it was written.
- `Collected::report_text` writes an aggregate as the plain text of a table.
  `Collected::mixed_families`, `Collected::why_none`, `aggregate::no_value`,
  `aggregate::kinds_admitted` and `aggregate::SEVERAL_KINDS` give the reason
  for a missing value. `TypedValue::text`, and `to_text` of `Decimal`, `Civil`
  and `Version`, write a value as text.
- The module `trex::quoted` finds the matches of a pattern inside the quoted
  strings of an input. `EditStream::push_with_strings`,
  `EditStream::finish_with_strings` and `streaming::MatchEdits` edit them in a
  stream, and `streaming::waits_for_the_end` names the part of a pattern that
  needs the whole input.
- `files::Contents` says how a walk gives a compressed file and a table.
  `files::open_file` opens one file, and `files::input_at` gives the one input at
  a path, also at a path into an archive. `Source::is_named_part`,
  `Source::is_binary`, `Source::whole_file` and `Source::written_to` say what an
  input is, and `Source::by_texts` gives a part of a program with each text on a
  line. `files::names_an_input`, `files::head_admits` and
  `archive::is_compressed` test a path and the start of a file.
- `BytePat::never_matches` gives the reason why a regular expression can never
  match, and `ReadError::refused_by_both` says that a text is no pattern of
  either kind.
- `Incremental::resuming`, `Incremental::decode_whole`, `Select::WHOLE`,
  `Source::is_at`, `encoding::char_end`, `OffsetUnit::count_lossy`,
  `Change::shown`, `Mining::mine_parts` and `report::painted_part_bytes`.

### Python

#### Changed

- `import trex` raises `ValueError` for a wrong value of a TREX variable.
- The nodes of a parse tree are made when they are read, and two of them are
  equal where they are the same node.
- `trex.files` raises for one named binary file, and a group without a value
  for an aggregate gives a `TrexWarning`.
- `trex.read`, `trex.texture`, `trex.Input.from_file` and the axis functions read
  a compressed file as the text in it. `trex.detect`, `trex.tokens` and
  `from_file(path, map=True)` read its own bytes.
- A `trex.Input` keeps the readings of `trex.axes.gravity`, so a second call with
  the same input is about ten times faster, or more.

#### Fixed

- `trex.read`, `trex.detect` and `trex.head` take the paths that `trex.files`
  gives for files inside an archive or a program.
- `grep`, `query` and the file edits find in a file with bytes that are not
  text what the command finds.

### PowerShell

#### Changed

- `Import-Module Trex` fails for a wrong value of a TREX variable.
- The cmdlets write a warning for a named binary file, and for a pattern that
  does not compile the same second line as the command.
- `New-TrexInput` and the axis cmdlets read a compressed file as the text in it.
  `New-TrexInput -Map`, `Get-TrexToken` and `Get-TrexDetection` read its own
  bytes.
- The download of the module is about 15 MB smaller. Its library for Linux does
  not contain debug information any more.

#### Fixed

- `Select-TrexMatch -Binary` and the edits find in a file with bytes that are
  not text what the command finds, and the axis cmdlets read the file's own
  bytes.
- `Get-TrexLine -Follow` writes a last line without a line end once and whole.
- The module loads on a Windows computer without the Visual C++ runtime. The
  modules of 0.4.0 and 0.4.1 needed it.
- The module's script files open in Windows PowerShell 5.1 with the right
  characters.

### Documentation

#### Added

- Seven guides: the default command, how to identify an unknown file, searches
  in archives and programs, in structured data and in binary files, the
  comparison of two files, and repeated passages.

#### Changed

- The guides are in eight groups by task. Each guide starts with a realistic
  file, explains every part of its pattern and how to choose its numbers, and
  has a second example and the common mistakes.
- Each long reference page is a group of short pages, one for each topic. The
  old address of a page opens the first page of its group.
- The default command, `trex PATTERN FILE`, comes first on the front page, in
  the tutorial, in the guides, in the command reference and in the READMEs.
- Every example that several languages have is in tabs for the command line,
  Rust, Python and PowerShell.
- The paragraphs, list items and table cells are short, and use plain words.

## 0.4.1 - 2026-12-21

The Python package and the PowerShell module are signed at this version,
and the Rust crate compiles for 32-bit targets. The command's archives stay
at 0.4.0, since nothing in a 64-bit build of the command changes; the Windows
`trex.exe` in them is now signed.

### Command line

#### Changed

- The Windows `trex.exe` in the 0.4.0 release's archive carries an
  Authenticode signature by Variably Constant, timestamped; the archive and
  `SHA256SUMS` were replaced on that release.

#### Fixed

- `cargo install trex-re` builds the command for 32-bit targets, such as
  armv7 and i686, where 0.4.0 did not compile.

### Rust

#### Fixed

- The crate compiles for 32-bit targets, such as armv7 and i686. A constant
  in the engine multiplied to 2^32 before dividing, which a 32-bit `usize`
  does not fit, and a check of a supertoken's layout assumed that a `u64`
  aligns to 8 bytes.
- On a 32-bit target, the parallel lexer and the role cut place their
  divisions right in an input of a few hundred megabytes, and the text check
  reads an input past a gigabyte. A SQLite page, or a spill store too large
  for the address space, is refused rather than read at a wrapped offset.
  Each had worked out a product that a 32-bit `usize` does not fit.

### Python

#### Changed

- The Windows wheel's library, `trex.pyd`, carries an Authenticode signature
  by Variably Constant, timestamped. What the package does is 0.4.0's.
- PyPI's summary counts 25 token kinds, where it gave 26, and the package's
  page lists every part of the module, `trex.axes` among them, each linked to
  the Python reference.

### PowerShell

#### Changed

- The module is signed: its manifest, scripts and Windows libraries carry an
  Authenticode signature by Variably Constant, timestamped, and `Trex.cat`,
  signed the same way, covers every file of the module, the Linux and macOS
  libraries among them. What the module does is 0.4.0's.
- The module is built with `cargo pwrs` 1.2.0 on PWRS 1.1.0, on every
  platform.
- The Gallery's description counts 25 token kinds and seventeen property
  axes, where it gave 26 and twelve, and its release notes describe this
  version, where they repeated 0.3.0's.

### Documentation

#### Changed

- The getting-started page, the command reference and the Rust reference name
  0.4.1, the version `cargo install trex-re` installs.
- The README and the Python and PowerShell references say which binaries
  carry a signature.
- `README.crates.md` counts 25 token kinds, where it gave 26; crates.io shows
  it from the next version of the crate.

## [0.4.0] - 2026-12-20

### Every surface

#### Breaking

- In a byte-pattern between backticks, `^` and `$` outside a class, a
  quantifier with nothing before it, a `+` after a quantifier and a
  backslash before a digit are refused with a message saying what to
  write. Each was read as a literal character, so `` `^[a-z]+$` `` matched
  nothing in `abc` and `` `(ab)\1` `` matched `ab1`. Write `\^`, `\$`,
  `\*`, `\+` or `\?` for the character.
- A `?` after a byte-pattern quantifier, as in `` `[a-z]+?` ``, prefers
  the shortest match, so it matches the same tokens as the quantifier
  alone. It was read as a literal `?`; write `\?` for a question mark.
- In a byte-pattern between backticks, a `:name` right after a group, as
  in `` `(ab):c` ``, binds the part of the token the group took; it was read
  as a colon and the letters of the name. Write `\:` for a colon.
- A token listing given no lens reads its input through detection:
  `trex tokens`, `trex.tokens()` and `Get-TrexToken` list text in another
  encoding as its text and a base64 payload as the bytes it holds, with
  the offsets in those bytes. `--lens standard`, `lens="standard"` and
  `-Lens standard` read the bytes as they are. A file whose bytes, as the
  cut reads them, hold a NUL byte is refused with the format detection
  names unless `--binary`, `binary=True` or `-Binary` asks for it, so
  UTF-16 with no byte order mark is listed and a base64 payload that holds
  an image is refused. In Python a token of a file whose bytes the cut
  read are not UTF-8 is `bytes`, as it is under a lens.
- A scan reads each entry of a log whose entries run several lines, such
  as a Java stack trace under a stamped line, as one record where no flag
  says what a record is. An entry opens at a line holding the log's lead,
  a timestamp within its first eight tokens where the log's lines lead
  with one, a number within its first two where they lead with numbers,
  and every other line, blank ones included, continues the entry above
  it; each line before the first entry is a record of its own. In the
  reports that read records an entry plays every part a line plays: a
  match selects its whole entry, every line of it printed as selected;
  `-A`, `-B` and `-C` count entries; `-v` selects the entries no match
  touches, and `-m` under `-v` counts them; `--passthru` selects the
  entries a match touches; `--count` counts the entries holding a match.
  Python's `Pattern.grep` marks every line of a selected entry
  `is_match`. Select-TrexMatch's `-NotMatch` writes every line of each
  entry no match touches, `-Context` counts entries into `PreContext` and
  `PostContext`, the match's own entry among them, and `-Count` counts
  entries. The report of each match's span and text is the same, and
  `--head`, `--tail` and `--lines` keep counting lines. `--record line`,
  `unit="line"` and `-Unit line` keep the lines. Of Loghub's 856 full
  Hadoop logs that read as logs, 135 hold entries of several lines:
  128,797 entries over 342,193 lines, 121,475 of them one line long, and
  36 lines at the 99th percentile.
- The `case` group folds by Unicode simple case folding, one character to
  one, where it lowercased the text whole. `(?orbit:case ...)`, `=case x`,
  a `case:@file` set, `trex grep -t -i`, and `--group case`,
  `group="case"` and `-Group case` on the orbit, echo and shape readings
  read a letter in each of its forms as one letter: `s` and the long s
  `ſ`, a sigma and a final sigma, the micro sign and mu, and the rest of
  the 50 pairs of characters that lowercase apart and fold together. Two
  capital sigmas are two small ones, which lowercase kept apart as `σς`
  and `σσ`, and a token's representative under `case` is its folded text,
  so a word ending in a final sigma prints ending in a sigma. A dotted
  capital `İ` is no longer `i` followed by a combining dot under `case`,
  since lowercase alone writes it as those two characters; the two are
  still one under `fold` and under `case/lower`, which names the reading
  `case` had. Added says what each width of the group is.
- The `notation` group folds case by simple case folding as `case` does,
  so the final sigma `ς` is `sigma`, the symbol `ϑ` is `theta` and the
  micro sign `µ` is `mu`, each of which was a token of its own.
- Inferring a pattern from examples reads two literal words as one where
  they differ by a letter's form, such as a long s for an `s`, as the
  `case` group now does; it read them as one where they lowercase alike.
- `(?i)` in a byte-pattern or a raw search, and `trex grep -i`, read three
  more pairs as one letter, the pairs Unicode's CaseFolding.txt folds
  together with no single-character case map between them: `ΐ` (U+0390)
  and `ΐ` (U+1FD3), `ΰ` (U+03B0) and `ΰ` (U+1FE3), and the ligatures `ﬅ`
  (U+FB05) and `ﬆ` (U+FB06).
- A slash right after `=case` names a width of the group, so
  `=case/ascii x` is a reference under ASCII folding, and `=case/` before
  a word that names no width is refused. It read as a register named
  `case` followed by a `/`.
- The `fold` group and `=fold x` fold case by Unicode full case folding,
  once compatibility forms are decomposed and marks dropped, where they
  lowercased. The sharp s folds to `ss`, so `STRASSE` is `straße` there,
  and a sigma is one letter in its three forms, so `ΣΣ` is `σσ`, which
  lowercase kept apart as `σς` and `σσ`.
- An image's pixels are its stored values. The `png` and `tiff` lenses
  hand over the samples as the file stores them, at their own depth of one
  to thirty-two bits, each row the fewest bytes its samples fill, a TIFF's
  tiles put together into rows and its planes one after another. The
  `pixels` cut reads them where it read eight or sixteen bits, so a 1-bit
  image's pixels are 0 and 1 and a 12-bit one's 0 to 4095. A white-is-zero
  TIFF and a CMYK one are as stored; a CMYK pixel is listed with the red,
  green and blue its inks leave beside it, and a scan reads those. A palette
  image's pixels, from the `png`, `tiff`, `gif` and `bmp` lenses, are its
  indexes with the palette after them, and are listed with the color beside
  each index. A color literal is scaled to the stored depth, so `#ffffff` is
  a 1-bit image's 1. `\{pixel}{=3}` and `\{pixel}{>100}` read a gray pixel's
  level or a palette index. The `jpeg` lens is unchanged, and so is the
  `tiff` lens over a JPEG-coded or YCbCr image and the `png` lens over a
  gray or color image a tRNS chunk makes partly transparent. Every value is
  checked against tifffile's and Pillow's readings of the PngSuite's images
  and libtiff's depth series.
- The `pixels` cut keeps no token for a pixel. A position over its reading
  counts pixels: a scan's spans are `[k..k+1]` for pixel `k`, where they
  were byte spans. A listing shows each pixel's stored value with its
  place, its first bit and its width. The tokens, runs, rows and axes a scan
  reads are made from the layout on the first scan that needs them and are
  kept for the scans after it. Reading a 4096 by 3072 12-bit TIFF through
  `tiff pixels` takes 9.4 to 10.0 ms, where decoding it to sixteen bits
  and cutting a token a pixel took 1.11 to 1.14 s; with a scan of every
  pixel after it, the reading takes 0.89 to 0.93 of the time the decode,
  the tokens and the same scan took (median of 11 rounds, the one-unit
  native build).
- The `samples` cut keeps no token for a sample. A position over its
  reading counts samples: a scan's spans are `[k..k+1]` for sample `k`,
  where they were byte spans. A listing shows each sample's value with its
  channel `x`, its frame `y`, its first bit and its width. The tokens, runs
  and waves a scan reads are made from the layout on the first scan that
  needs them and are kept.
- The `flac` lens hands over the samples as the stream stores them, each
  at its own depth in the fewest whole bytes that hold it, so a 12-bit
  stream's samples are -2048 to 2047 where they were shifted to fill
  sixteen bits, and `bits_per_sample` is the stream's depth. Full scale, a
  clip and a level in decibels are read at the depth, so `-6dB` is half of
  2048 in a 12-bit stream.
- The `gif` lens hands over the indexes with the color table after them, so
  its `decoded_bytes` is the pixels and four bytes an entry: 27112 for a
  200 by 133 image of 128 colors, where its colors took 79800.
- The option that names the record unit is named `record` on every surface,
  as the command's `--record` names it, beside `record_start` and
  `record_span`. Python's `unit=` is `record=`: on `Pattern.grep`, `scan`,
  `find`, `find_iter`, `is_match`, `captures`, `captures_iter`, the
  rewrites, redactions and diffs, `count_by`, `group_by` and `distinct`, the
  `Library` calls, `trex.head`, `trex.tail`, `trex.lines`, `trex.query`,
  `trex.templates`, `trex.records` and the follow functions. PowerShell's
  `-Unit` is `-Record` on Select-TrexMatch, Test-TrexMatch, Get-TrexLine,
  Group-TrexMatch, Find-TrexRecord, Get-TrexRecord, Get-TrexRecordShape,
  Invoke-TrexRule, Edit-TrexText and Protect-TrexText. No alias keeps the
  old name. A duration's unit, `Match.value(name, unit=)`, is unchanged.
- At the supertoken grain with no layer named, every axis and `trex
  context`, on the command line, in Python and in PowerShell, read the
  units of the layer detection reads the input at: its lines where the
  input reads as a log, its sentences where it reads as prose text, and
  the role cut's units otherwise, code and data among them. In 0.3.0 each
  read the role cut's units over every input. `--layer role`,
  `layer="role"` and `-Layer Role` read those units over any input.

#### Added

- A token pattern takes `(?bytes:PATTERN)`, a raw search from any byte to any
  byte, inside a token as well as at its edges. Where the leaf's edge is
  inside a token, the token is cut there and the atom beside the leaf takes
  the part on its side: the part keeps the token's kind, and a literal, a
  byte-pattern between backticks or a value reads the part's own bytes, so
  `\W (?bytes:_) \W` finds `foo_bar` and `\N (?bytes:\.) \N` finds nothing in
  the version `10.0.1`. A token is cut only at a leaf's edge, and a match
  begins inside a token only with a leaf; `\{bytes:...}` keeps its span to
  token edges as before. A pattern that is one leaf, where every reading
  takes a byte, finds what the raw search of its pattern finds. A followed
  file and a stream report each match of a pattern with a leaf once no later
  byte can change it, a match that begins or ends inside a token as well.
- The `csv` and `tsv` lenses take `columns=NAME` or `columns=NUMBER`, the key
  given again for more columns, as in `csv{columns=price}`: the fields of the
  named columns alone carry the tokens of their text, and every other field
  keeps its head token, its member and its path with no tokens after them, so
  a question about the named columns alone finds what it finds over the whole
  cut. A column is named
  by its header's text or its number from one, and a name two columns share
  names both; a column the table does not have, and any other key, are
  refused by name.
- Every axis whose reading is a profile reads each supertoken over its
  tile, the supertoken and the bytes back to the one before it, the first
  from the input's start and the last to its end: `trex magnitude`,
  `stress`, `spectral`, `echo`, `seam`, `relation --references`, `shape`
  and `redundancy` take `--grain byte|token|super`, the Python functions
  `grain=`, and the cmdlets `-Grain Byte|Token|Super`, each keeping its
  own default. The whole input reads the same at every grain. At `super`
  the command lists each supertoken's reading in observe's layout, about
  24 spread evenly or the first `N` with `--limit N`, and the Python and
  PowerShell reports add `grain` and `supertokens`, each supertoken's
  offset in the input's own units, its text and its tile's reading: a
  `MagnitudeSupertoken`, `StressSupertoken`, `SpectralSupertoken`,
  `EchoSupertoken`, `SeamSupertoken`, `ReferenceSupertoken`,
  `ShapeSupertoken` or `RedundancySupertoken` (`Trex.` before each in
  PowerShell). The tiles cover the input end to end, so every byte and
  token is read by exactly one supertoken. A `trex.Input` or a
  `Trex.Input` reads the magnitude, stress, spectral and redundancy tiles
  from the profiles its lattice keeps.
- The clock, siblings and orbit records read each supertoken over its tile
  too: `trex clock`, `trex siblings` and `trex orbit --fields` take
  `--grain byte|token|super`, `trex.axes.clock`, `trex.axes.siblings` and
  `trex.axes.orbit(fields=True)` take `grain=`, and `Measure-TrexClock`,
  `Measure-TrexSiblings` and `Measure-TrexOrbit -Fields` take `-Grain`,
  each `byte` by default, the whole input reading the same at every grain.
  At `super` the clock lists each supertoken's dated timestamps and its
  steps forward, at the same time and back; siblings lists each supertoken
  of the first file, the files compared at the token positions in its tile
  by text and by kind, the last tile also reading the positions past the
  first file's last token, so the tiles add up to the tokens and token
  kinds rows; orbit lists each supertoken's records, those whose line starts
  in its tile. The reports add `grain` and `supertokens` of
  `ClockSupertoken`, `SiblingsSupertoken` and `OrbitSupertoken` (`Trex.`
  before each in PowerShell). `trex orbit --grain super` without `--fields`,
  `grain="super"` without `fields=True` and `-Grain Super` without
  `-Fields` are refused.
- The memory axis reads each supertoken over its tile too: `trex memory`
  takes `--grain byte|token|super`, `trex.axes.memory` takes `grain=` and
  `Measure-TrexMemory` takes `-Grain`, each `byte` by default, the whole
  input reading the same at every grain. At `super` the command lists each
  supertoken's bytes and significant tokens with their I(1) and their Hurst
  exponent, and the reports add `grain` and `supertokens` of
  `MemorySupertoken` (`Trex.MemorySupertoken` in PowerShell), each holding
  what the tile's bytes and its significant tokens remember. A part's pairs
  are counted again each time the part is read, below 2^19 units in a table
  of only the values its units take, and no table of pairs is kept: over
  heads of code, data, logs, prose and wiki text, every distance's I(d) and
  the chance of the bytes of the 1,262 to 5,356 supertoken tiles in each
  head's first 128 KiB took 17 to 32 ms in all, 48 to 100 times less than
  in a table of every pair of values. A `trex.Input` or a `Trex.Input` keeps
  each supertoken's fluctuation.
- The relation axis reads the numbers that name a length, an offset or a
  count elsewhere in the same input, made only when asked: `trex relation
  --references`, `trex.axes.relation(references=True)` and
  `Measure-TrexRelation -References`. A number's length claim matches where
  a token starts or ends at the byte its value names past it and the
  delimiters after it (`5:hello`, `$5\r\nhello`, a `Content-Length` and its
  body); its offset claim where a token starts at the byte its value names;
  its count claim where the chain after it holds that many records. A
  length that ends where the next record's digits start links the two, and
  the links make chains of records, read from the bytes, so `4:spam4:eggs`
  is two records though `spam4` is one word. Each kind of claim is counted
  beside the matches chance alone gives. An input's lattice keeps the claims
  and each 2 KB chunk's reference profile, so a `trex.Input` or a
  `Trex.Input` reads them once, and `Read::references()` joins the chunks'
  profiles to the same counts as the whole input's.
- The magnitude axis reads what an input's numbers share below their
  values, made only when asked: `trex magnitude --numbers`,
  `trex.axes.magnitude(numbers=True)` and `Measure-TrexMagnitude -Numbers`.
  It gives the finest place any number writes a digit at, its trailing
  zeros counted, and so the most decimal places; the step, the largest value
  every number is a whole multiple of, exact at any size, so `0.05 1.00
  2.35` steps by `0.05` and `1e999999 0.001` by `0.001`; and how many
  nonzero numbers lead with each digit from 1 to 9, with their distance
  from the leading-digit law (Benford's law). A number with a `0x`, `0b` or
  `0o` prefix reads its value, and a number whose text does not read as one
  is counted as unread.
- The magnitude axis reads the numbers of a lens: `trex magnitude --numbers
  --lens EXPR`, `trex.axes.magnitude(numbers=True, lens=EXPR)` and
  `Measure-TrexMagnitude -Numbers -Lens EXPR` read the numbers the units of
  the lens's cut carry in place of the text's: PCM samples, each channel of a
  pixel, the binary values of a mesh file or a DICOM data set, the integer and
  real cells of a database's rows and their rowids, the fields of the bits cut
  and MIDI events' values. A lens reads a file's own bytes, which may be
  binary. The reading is the one a text gets, a float read as the shortest
  decimal that reads back to it, and it adds how many numbers each kind of
  unit gave and the lowest and the highest bit the integers' magnitudes set,
  out of the bits the cut stores one in where it declares one width. At the
  super grain each supertoken of the lens's reading is listed with the numbers
  of its tile.
- The stress axis reads the nesting the brackets do not write, each made
  only when asked: `trex stress --indentation`, `indentation=True` and
  `-Indentation` read the lines' indentation, the step every indented
  line's width is a whole multiple of, the widest, and how far it rises
  and falls from line to line; `trex stress --unpaired`, `unpaired=True`
  and `-Unpaired` read the brackets the lexer left unpaired, each kind's
  opens and closes and the ones each kind leaves unmet read on its own, and
  where each unpaired bracket is. Both are folds that join exactly at any
  line or token, and an input's lattice keeps them for each 2 KB chunk, so
  a `trex.Input` or a `Trex.Input` reads them once.
- The memory axis reads how far an input's bytes and its significant tokens
  depend on the ones before them: I(d), the bits a unit tells of the unit d
  places on, at d = 1, 2, 4, ... up to a quarter of the units, beside
  chance (I(1) of the units in a shuffled order), the farthest d it stays
  above twice chance, its decay fitted as a power of d and as an
  exponential from gravity's reach on, and the Hurst exponent of the units'
  values by detrended fluctuation. `trex memory`, `trex.axes.memory()` and
  `Measure-TrexMemory` read it, a token reading taking the declarations that
  decide the lex, and an input's lattice keeps it. Over the campaign's 4 MB
  heads a code file's bytes still tell the byte 262,144 places on fifty
  times what chance does, and the Hurst exponent reads 0.51 for random
  bytes against 0.75 to 0.85 for code and data.
- The siblings axis compares a set of files of one kind position by
  position: `trex siblings FILE FILE...`, `trex.axes.siblings(paths)` and
  `Measure-TrexSiblings -Path` count, at each byte offset, line number and
  significant token number, and by each token's kind, the positions in two
  files or more, how many of those match in every file with the position
  and how many differ, the positions from the start where every file
  matches, and the longest run of matching positions. The command prints
  them as a table, one row for each kind of position. Folding the files at
  one position and folding a run of positions are both monoids, so reading
  a set in parts and joining them gives the same result as reading it whole.
  A binary file is refused by name.
- The siblings axis pairs a set's files by content on request: `trex
  siblings --by content`, `trex.axes.siblings(paths, by="content")` and
  `Measure-TrexSiblings -By Content` pair each file's lines, significant
  tokens and supertokens with the first file's, in order and as many as
  possible, two units pairing where their text is the same apart from
  digits, so a line put into one file does not shift the lines after it,
  and a unit that pairs with none is a position of its own file alone. The
  supertokens are paired first and the tokens then within each run of
  paired supertokens and each stretch between two; `--exact`, `exact=True`
  and `-Exact` pair the tokens over the whole streams instead, as many as
  any pairing in order gives, and are refused without pairing by content.
  The command's header names how the tokens were paired, and the reports'
  `pairing` says it, `top-down` or `exact`. Over
  58 sets of real files the tokens paired top down took 73.2 ms in all
  against 262.9 ms over the whole streams, and over 3 large sets 49.8 ms
  against 3,279 ms; top down put 0.46% fewer token positions in two files
  or more (101,987 against 102,457, of 972,264), and its pairs matched in
  text slightly more often (88.49% against 88.31%).
- The redundancy axis reads how much of an input repeats bytes before it:
  `trex redundancy`, `trex.axes.redundancy()` and `Measure-TrexRedundancy`.
  Each byte's longest earlier copy is read exactly from the input's suffix
  array, made by induced sorting in time linear in the input, or sorted
  across the cores from 256 KB, and the
  greedy parse copies every run of 4 bytes or more seen before. The report
  counts the bytes copied, the phrases, the copies and the bits of their
  distances, and the longest earlier copy; `--copies`, `detail=True` and
  `-Detail` add every copy. A span's reading folds exactly at any byte, and
  an input's lattice keeps the copies and each 2 KB chunk's reading, so a
  `trex.Input` or a `Trex.Input` reads them once.
- The clock axis shows how the timestamps of a log's lines move, in the
  order the file writes them: `trex clock`, `trex.axes.clock()` and
  `Measure-TrexClock` count the steps from one timestamp to the next that
  go forward, to the same time and back, and give the steps forward's
  average and coefficient of variation (near 0 for a steady beat, near 1
  for gaps at random, above 1 for bursts), the longest step forward, the
  largest step back, where writers interleave or a clock was set back, and
  the timestamps a second. Each timestamp is turned into a date and time
  with the session's clock, and one with no date is counted apart. The
  reading of a run of timestamps is a monoid, so `--spans N`, `spans=` and
  `-Spans` give the counts over equal spans of the input's bytes in a few
  joins, and a `trex.Input` or `Trex.Input` keeps the reading.
- The redundancy axis can also give what each byte costs in bits:
  `trex redundancy --surprisal`, `redundancy(surprisal=True)` and
  `Measure-TrexRedundancy -Surprisal`. Each byte is predicted from the two
  bytes before it by the counts of the whole input less that byte, with
  half a count added to each of the 256 bytes that can follow two bytes. Of
  the byte models measured, this one came closest to xz's own bits a byte.
  Each cost is kept to the nearest 2^-10 bit, so a span's code length is an
  exact sum at any cut, and an input's lattice keeps the costs and each 2 KB
  chunk's sum.
- The orbit axis reads each line as a record of fields under its group:
  `trex orbit --fields`, `trex.axes.orbit(fields=True)` and
  `Measure-TrexOrbit -Fields` count the records as written, by their fields
  in order and by their fields in any order, and how many are the same as
  another except for the order of their fields, as a JSON object written
  with its keys in another order is. The fields of a line are the spans
  between its most frequent separator outside brackets, inside the bracket
  pair where a line starts with a bracket and ends with its mate. The fold
  of a record's fields and the count of a set of records are monoids, so a
  record or a set cut anywhere and joined again gives the same counts as
  the whole, and a `trex.Input` or `Trex.Input` keeps the reading under one
  group.
- The seam axis reads its lean over bytes and over tokens: which side of each
  unit is the harder to predict, ahead where the forward branching entropy is
  above the backward and behind where it is below, how often that side turns
  from one unit to the next, and the turns over what chance gives, under 1
  where the lean holds for runs and over 1 where it alternates. Over the five
  kinds of text at 1, 4 and 16 MB a log's tokens turn at 0.63 to 0.65 of
  chance, data's and wiki's above it, and prose's and code's at it.
- The gravity axis types each significant token by its text under a group,
  in place of its kind, at the token grain: `trex gravity --group G`,
  `trex.axes.gravity(group=)` and `Measure-TrexGravity -Group` take the
  groups the echo, orbit and shape readings take, so under `case` `Error` and
  `ERROR` are one type. The 255 commonest texts up to the group's symmetry
  are types, and every other one is one type more. Where a line's words are
  one kind, typed by their text the pair field reads which words follow
  which.
- The echo axis reads how far a content's spacings vary: their spread, the
  standard deviation over the mean, from exact sums of the spacings and of
  their squares, where a content has two spacings or more, and what it reads
  as, a beat up to 0.3, random up to 1 and bursts above 1. The period gate
  reads the same exact sums; over the five kinds of text at 1, 4 and 16 MB it
  gave every period it gave before, and took the time it took before.
- The `bits` cut reads bit-packed bytes as atoms of 1 to 64 bits on a grid
  a body sets: `bits{width=12,high,first=0,stride=880,across=73,signed}`.
  The cut keeps no token, so a position counts atoms. A listing shows each
  atom's value, its place, its first bit and its width. `\{atom}` matches an
  atom; `\{atom}{>4000}`, `{=410}` and `{!=0}` read its stored value, signed
  where the body says so, and `{x=0}`, `{y>2}` and `@row` its place. A
  pattern whose matches are bounded and hold an atom of a bounded value
  reads only the windows around the 2 KB chunks whose kept range of values
  may hold one; every other pattern reads a view of every atom, made on the
  first such scan and kept.
- The `dsf` lens reads a DSF file's DSD samples as its data chunk stores
  them, a bit each in blocks, a block of each channel after another, in the
  bit order its header gives, and the `bits` cut reads one channel of them
  as atoms, a block a row: `dsf bits{channel=1}`. Every sample of the
  corpus fixture's two channels equals PyAV's reading of them.
- The `candump` lens reads a CAN trace as `candump -l` writes it.
  `candump{id=0x3D2}` gives one ID's payloads, each in a slot as wide as the
  longest. With no body it gives every data frame's `struct can_frame`
  record. So `candump{id=0x3D2} bits{width=16,low,first=8}` reads a signal
  from each frame. Every integer signal of the two Tesla traces of
  eclipse-kuksa's CAN provider, 1 to 64 bits, Intel and Motorola,
  multiplexed and not, reads as cantools 45.1.2 reads it.

- `\{bytes:PATTERN}` runs a raw search inside a token pattern, from a token's
  first byte to a token's last, over any number of tokens and the whitespace
  between, so `\I \{bytes:\s+-\s+} \T` finds an address and a timestamp with a
  spaced dash between them. The language inside it is a raw search's, and its
  assertions read the input around the span. Every token edge its readings
  reach is offered in the order the pattern prefers them, and what follows
  picks among them, so `\{bytes:.*} "x"` finds the last `x`. An empty reading
  takes no token, so `"a" \{bytes:,?} "b"` finds both `a,b` and `a b`. A named
  group binds among the pattern's registers, and a plain group only groups,
  though `\1` reads it. A `}` in the pattern closes a `{` opened in it or is
  written `\}`. A pattern that can open with the atom can open on a whitespace
  token through it, which no other match does. A followed file reports a match
  once no later byte can change it: a span that keeps to a line settles when the
  next line starts, and a lazy one at its first end, while one that can still run
  on holds its match, and those after it, until the input ends. A pattern that
  also holds a token assertion refuses to follow.
- A followed set or rule file can hold a raw search or a `\{bytes:...}` atom,
  which `--follow`, Python's `follow=` and PowerShell's -Follow refused or waited
  on. Each member keeps its own selection and says how far it is final, and a
  match leaves once every member has passed its start, in the order a whole scan
  gives.
- A named group between backticks, `(?<name>...)`, `(?P<name>...)` or
  `(...):name`, binds the part of the token it took as a register, counted among
  the token pattern's bindings in written order, so `${1}` goes on meaning the
  first binding: `` `(?<word>[a-z]+)(?<num>\d+)` `` over `abc123` binds `abc` and
  `123`. A plain group still only groups. Where several readings take the whole
  token, the one the pattern prefers binds. A `:name` around it nests the group's
  register, as it nests any register. A token class refuses one, since it binds
  nothing, and so does a shape's definition. Over a Python str or a PowerShell
  string, a group of either kind that starts or ends inside a character raises,
  as a raw match does.
- `${0:longest}` in a template writes a match from its start to its longest
  end, the furthest end among the readings of the attempt that found it, so
  `"a" | "a" "b"` over `a b` writes `a b` where `${0}` writes `a`. An accessor
  after it reads those bytes, as `${0:longest:upper}` does. It works in a
  rewrite's template and in a rule's message and fix on every surface, and a
  rule's message also takes `${longest_end}`, the offset of that end. Writing
  one asks for the end, which a scan otherwise never finds. A followed file
  refuses both, since a match's longest end can reach past what has arrived.
  Python's `Match.format` reads them from a scan with `longest_end=True` and
  raises otherwise. PowerShell's `-Format` and a table's `-Key` ask for the end
  by themselves.
- The `samples` cut reads a PCM stream as one token a sample, of kind
  `sample`, with the form its bytes read under, 8, 16, 24 or 32-bit
  integers of either sign and byte order or 32 or 64-bit floats, in the
  kind, so a sample's value is read from the token and its bytes wherever
  a token's value is read. The layout comes from the fields the lenses
  before it carried, as `wav` carries them, else from the measured PCM
  detector, and a body on the lens overrides any key:
  `samples{bits=16,channels=2,little,signed,rate=44100}`. A lens
  expression takes a `{key=value,flag}` body on a lens that has
  parameters and refuses one on a lens that has none. `detect` ends a
  reading of PCM bytes in the samples cut, so `trex tokens take.wav`,
  `trex.tokens(path="take.wav")` and `Get-TrexToken -Path take.wav` list
  samples, and a listing of this cut is not refused for the NUL bytes
  among them.
- The runs over a sample stream's frames are supertokens with four
  roles: `silence`, every sample within -60 dBFS of zero (one thousandth
  of full scale, ffmpeg silencedetect's default noise level) for at least
  25 ms (half the period of 20 Hz, the lowest audible frequency, so no
  zero crossing of an audible tone is a silence; 1103 frames where the
  stream has no rate); `clip`, every sample at the form's extreme for at
  least two frames; `steady`, the same bytes in every frame for at least
  two frames; and `moving`, the rest. `@super:silence` and the others
  anchor a run, and `@super:silence{>1s}`, `@super:clip{>=2f,<500ms}`
  read its length in seconds, milliseconds or frames.
- `\{sample}` matches a sample of any form, and its predicates read the
  value as the bytes write it (`\{sample}{<-2000}`), the amplitude's
  magnitude (`abs>500`), a level in decibels against full scale
  (`abs>-6dB`) or as a fraction of it (`<-0.5fs`), the channel (`ch=1`)
  and the time from the stream's start in seconds, milliseconds or frames
  (`t>1.5s`, `t<500ms`, `t>=66150f`). `@frame` anchors the first sample
  of a frame, so `@frame \{sample}{>0} \{sample}{<0}` is a stereo
  instant. A pattern reading seconds over a stream with no sample rate is
  refused naming the frames unit and `samples{rate=N}`; one reading a
  layout over a reading that is no sample stream is refused outright.
- The `pixels` cut reads an image as one token a pixel, of kind `pixel`,
  with the form its bytes read under, one to four channels at eight or
  sixteen bits a channel and a sixteen-bit channel's byte order, in the
  kind. The layout comes from the fields the lenses before it carried, as
  `bmp` carries them, else from the measured pixel detector, and a body on
  the lens overrides any key: `pixels{width=640,channels=3,bits=16,big}`.
  `detect` ends a reading of pixel rows in the pixels cut, so a token
  listing of a BMP on every surface lists its pixels as hex colors.
- The runs inside each row of an image are supertokens with three roles:
  `blank`, one color across a whole row; `flat`, one color held for two or
  more pixels inside a row; `textured`, the rest. The rows are a layer over
  the runs, one unit a row, and a run or a row folds to how many pixels,
  how many repeat their west, their magnitudes summed and their flow votes.
- `\{pixel}` matches a pixel of any form, and its predicates read the color
  as hex (`\{pixel}{=#ff0000}`, `{!=#000000}`, with an eight-bit and a
  sixteen-bit value compared at sixteen bits), the channels (`r>200`,
  `g<10`, `b=0`, `a<255`), the luma (`lum>128`), the column and row
  (`x=0`, `y>10`) and the 3x3 superpixel around the pixel on luma: `mean`,
  `min`, `max`, `range`, `grad` (the gradient's size) `dir` (its octant
  through the plane's reflection group) and `flat` (how many of the eight
  neighbors equal the center). `@row` anchors a row's first pixel and
  `@edge>k` a pixel whose largest channel step from the pixel before it
  passes `k`, written every time.
- Supertokens are no longer only the cut's partition: a cut adds layers,
  other groupings of the same tokens, each with a role and a fold, and
  `@super:ROLE` reads the partition and every layer while `@super` opens at
  any unit's first token. The samples cut adds the `waves` layer, one unit
  a cycle of the frame mean from one upward crossing of zero to the next,
  gated by the silence floor so noise about zero makes no cycles, folding
  to its period, peak, root mean square and fit, the correlation of the
  cycle with a sine of its own period. The pixels cut adds the `rows`
  layer.
- A body on a unit anchor reads a unit's fold, one grammar for every
  unit: `@super:silence{>1s}` and `@super:flat{>=100px}` a run's length,
  `@super:wave{period>=100f,period<=1s,peak>-6dB,rms>0.1fs,fit>0.9}` a
  wave's fields in frames, time, hertz, decibels and fractions of full
  scale, `@super:row{flatness>=6,activity<2,current=0}` a row's fold,
  `@super:patch{range<16,grad<4}` the superpixel's; a clause with no field
  reads the role's first, and a field or a unit the role does not have is
  refused naming the ones it does.
- Over an image the axes read what the raster module reads over a pixel's
  causal neighborhood on luma: `\M{>=3}` the order of magnitude of the
  change around the pixel, `@seam` a pixel an edge runs through, `@nested>=k`
  a pixel ending a run of `k` or more pixels equal to their west, `@echo`,
  `@echoed`, `@novel` and `@echo:period` the neighborhood's content
  address, so a repeated tile is content recurring at a regular spacing,
  `\F{entropy>k}` the leaky level of the prediction error along the scan
  and `\F{onset}` an edge. A pattern reading an image over a sample stream,
  or a stream over an image, is refused naming the reading.
- `instructions`: the instructions cut reads machine code as one token an
  instruction, each of kind `instruction` with its class in the kind:
  `call`, `ret`, `jump`, `branch`, `mov`, `stack`, `arith`, `logic`,
  `compare`, `string_op`, `syscall`, `system`, `nop`, `vector` and
  `invalid`.
  x86 is decoded in its 16, 32 and 64-bit modes and arm64 at its fixed
  width; the layout comes from the fields an executable's section carries
  (`architecture` and `bits`), else from the measured code detector, and
  a body on the lens overrides either: `instructions{arch=x86-64}`,
  `instructions{arch=x86,bits=16}`, `instructions{arch=arm64}`. Detection
  reads code through it.
- Over code the basic blocks are the supertokens, with the roles `entry`,
  `body`, `exit`, `pad` and `data`, and the functions and the frame-pointer
  prologues are layers over them: `@super:entry`, `@super:function`,
  `@super:prologue`, with the folds `len` (instructions), `bytes`,
  `calls`, `branches` and `frame` in a body,
  `@super:function{calls>=2,frame>=64}`; a code unit's fields take no
  unit.
- `\{instruction}` is one instruction of any class, and `\{call}`,
  `\{ret}`, `\{jump}`, `\{branch}`, `\{mov}`, `\{stack}`, `\{arith}`,
  `\{logic}`, `\{compare}`, `\{string_op}`, `\{syscall}`, `\{system}`,
  `\{nop}`, `\{vector}` and `\{invalid}` one of that class, where a
  pattern file declares no name of its own; a body reads the
  instruction's fields, `mnemonic`, `opcode`, `imm`, `disp`, `target`,
  `len`, `size` and the prefixes `lock`, `rep`, `rex`, `vex` and `evex`,
  the numbers decimal or hex after `0x`, signed. `\M` over code is the
  bit length of the instruction's largest immediate or displacement, and
  `@echo`, `@echoed`, `@novel` and `@echo:period` key an instruction by
  its shape, its encoding with the immediate and the displacement zeroed.
  A pattern reading code over text, a sample stream or an image, or one
  of those over code, is refused naming the reading.
- Every member of an executable carries what its header says of the
  executable, `architecture`, `bits` and `byte_order`, and a section the
  header marks code carries `executable=true` and is detected as
  `code/code` at the `structure` strength whatever its size, with a note
  of what the measured code detector makes of the same bytes.
- A token listing of a container, an archive or an executable, lists
  every member's tokens naming the member, and a path naming one member,
  `app.exe/.text` or `bundle.zip/docs/a.txt`, lists that member alone,
  read with what the container's header says of it, so a code section
  lists as instructions.
- `rows`: a SQLite database is a container, and the rows cut reads its
  members. Each table is a member, `app.db/users`, holding its rows as
  TREX lays them out from the file's b-tree pages, overflow joined and
  UTF-16 written as UTF-8; `sqlite_schema` is a member; each index is a
  member of references, one rowid an entry in index order; `sqlite_free`
  holds the records recovered from free space that fit no one table. A row
  opens with a `rowid` token; each cell is one token of its storage class,
  `null`, `integer`, `real` or `blob`, and a text cell a head token of
  kind `text` valued the whole string with the standard cut's tokens over
  the text after it, so a pattern written for text matches inside a cell.
  Units at every scale: the standard cut's groupings inside each text
  cell, the cells (`@super:cell`), the rows (`@super:row`, `:deleted`,
  `:orphan`), the leaf pages (`@super:page`), the b-tree's interior pages
  as subtrees (`@super:subtree`), and an index's keys (`@super:key`); each
  fold the monoid over the folds below it, a row carrying its rank in every
  index on its table, `@super:row{idx_users_email=1}`. Rows recovered from
  free pages, freeblocks and unallocated tails join the one table they fit
  with the role `deleted`.
- `\{null}`, `\{integer}`, `\{real}`, `\{text}`, `\{blob}` and `\{rowid}`
  are the cell and rowid atoms, with `value` (`\{text}{:*@corp*}`,
  `\{integer}{>30}`), `len` and `type` as fields.
- Unit atoms: `\{cell}`, `\{row}`, `\{page}`, `\{subtree}`, `\{key}`,
  `\{deleted}`, `\{orphan}`, and every other supertoken role but `patch`
  and the text roles, `\{wave}`, `\{block}`, `\{function}`, take the whole
  unit as one step with a body on its fold and its value:
  `\{cell}{column=email,text:*@corp*}`, `\{row}{rank.idx_users_email<10}`,
  `\{page}{free>2000}`, `\{function}{calls>=2}`. `\{call}` stays the
  instruction class.
- Every member of a database carries its header's `page_size`, `encoding`,
  `journal`, `pages` and `freelist`, a table its `table`, `columns`,
  `declared`, `rows`, `deleted`, `orphans`, `indexes`, `without_rowid`,
  `rootpage`, `tree_pages` and `depth`, an index its `index`, `table`,
  `columns`, `entries`, `unique` and `partial`; a member is detected as
  `database/rows` at the `structure` strength, and detection reads it
  through the rows cut.
- A token listing over a database member shows each token's row and column
  and, with `--super`, `-Supertokens` (`-Super`) or `super=True`, the
  supertokens in place of the tokens, each unit with what its fold says.
- The corpus gains SQLite's own sample databases (sqlite.org/test-dbs:
  `WITHOUT ROWID` tables, FTS shadow tables, UTF-16BE text, 512-byte pages
  with overflow chains, two databases in WAL mode) and the Chinook
  database, pinned by sha256, with a dump of what Python's sqlite3 reads
  from each written by `tools/sqlite_oracle.py`; the tests compare TREX's
  reading cell for cell, entry for entry and rank for rank.
- `midi` and `events`: a MIDI file reads as its events. The `midi` lens
  lays the file out as TREX's event stream, a format 1 file's tracks
  merged by tick so the notes that sound together are next to each other,
  each event carrying its track from 1, its tick, its delta, its time
  under every tempo event whatever track holds it and, where a tempo event
  is outside the first track, the specification's time too, with
  running status restored and continued across meta and system exclusive
  events as players read it; a format 2 file's tracks read one after
  another, each from tick 0. Each track is also a member, `song.mid/2` by
  number or `song.mid/Soprano` by name, timed by the whole file's tempo
  map, though a walk reads the file whole; the `rmi` lens unwraps a RIFF
  file of form `RMID` to the file inside. The `events` cut reads the
  stream as one token an event of its class, `note_on`, `controller`,
  `tempo`, `lyric` and the rest, a text-bearing event a head token valued
  the whole text with the standard cut's tokens over the text after it,
  so a pattern written for text matches inside a lyric. Units at every
  scale: the standard cut's groupings inside each text event, the notes
  (`@super:note`, a note on folding to its release), the chords
  (`@super:chord`, the notes struck at one tick), the beats
  (`@super:beat`) and the measures (`@super:measure`), which are the
  partition under the time signature in force; each fold the monoid over
  the folds below it.
- `\{event}` is every event, and `\{note_on}`, `\{note_off}`,
  `\{aftertouch}`, `\{controller}`, `\{program}`, `\{pressure}`, `\{bend}`,
  `\{sysex}`, `\{system_message}`, `\{sequence}`, `\{text_event}`,
  `\{copyright}`, `\{track_name}`, `\{instrument}`, `\{lyric}`, `\{marker}`,
  `\{cue}`, `\{program_name}`, `\{device_name}`, `\{channel_prefix}`,
  `\{port}`, `\{end_of_track}`, `\{tempo}`, `\{smpte_offset}`,
  `\{time_signature}`, `\{key_signature}`, `\{sequencer}` and `\{meta}`
  name one class, `\{invalid}` the bytes that decode as no event of a
  stream or no instruction of a section. A note's value is its name
  (`\{note_on}{=C4}`) and `pitch` its number, with `velocity` and
  `channel`; a tempo's value its `bpm`, `tempo` its microseconds a beat; a
  time signature's `numerator` and `denominator`, a key signature's `key`,
  `sharps` and `minor`; every event's `track`, `tick`, `time` in seconds,
  `delta` and `spec_time`. Unit atoms `\{measure}`, `\{beat}`, `\{chord}`
  and `\{note}` take a whole unit with a body on its fold,
  `\{note}{note=G4,seconds>=1s}`, `\{chord}{span=7}`,
  `\{measure}{numerator=3,notes>=3}`; a measure is spelled `measure`, since
  `bar` is the library's unit of pressure.
- The axes over a stream: `\M` of a note is its octave, of a controller,
  a pressure, a bend or a program the order of its value, of a tempo that
  of its beats a minute; `@echo` keys a note by its pitch and duration
  class and, under `(?orbit:shape ...)`, by its interval from the note
  before it in its track, so a phrase recurs at any transposition.
- Detection names a MIDI file `music/midi` with the lens `midi`, a RIFF
  MIDI file `music/rmi` with the lens `rmi`, and an event stream
  `music/events` at the `structure` strength with the lens `events`; the
  reading carries `format`, `tracks`, `ticks_per_beat` or
  `frames_per_second` and `ticks_per_frame`, `events`, `notes`,
  `duration`, `tempo` and, where the two readings of time differ,
  `tempo_tracks`.
- A token listing over a MIDI file shows each token's track, tick and time
  and an event's own fields, and with `--super`, `-Supertokens` (`-Super`)
  or `super=True` the measures, beats, chords and notes with their folds.
- The corpus gains jazz-soft/test-midi-files at a pinned commit (77 files:
  formats 0, 1 and 2, running status, delta times of two to four bytes,
  an SMPTE offset, system exclusive and registered parameter messages,
  karaoke text, tempo tracks, corrupt and illegal files) and three public
  domain pieces from the Mutopia Project, pinned by sha256, with a dump of
  what the mido library reads from each written by `tools/midi_oracle.py`
  through the Python binding's venv; the tests compare TREX's reading
  event for event in track, tick, time, class and bytes, and every file
  mido refuses is one TREX finds a fault in.
- The `wav` lens reads a WAV file as the sample bytes of its data chunk,
  each byte mapped to its own byte of the file, and carries the fmt
  chunk's `encoding`, `sample_rate`, `channels` and `bits_per_sample`
  with the reading, so a cut of the samples knows their layout. A
  WAVE_FORMAT_EXTENSIBLE header resolves to its subformat; a float or a
  mu-law stream passes through with its encoding named. Detection names
  `wav` as the lens of a WAV file and detects what the data chunk holds
  inside it, `decoded_bytes` saying how many sample bytes it read; a
  token listing given no lens reads a WAV through it.
- Detection reads what no signature names by rules measured on real data,
  under a new strength, `measured`: a headerless PCM stream (`audio/pcm`),
  with the bits per sample, channels, byte order and sign of the layout
  whose samples change least; raw pixel rows (`image/pixels`), with the
  row length, channels and width of the row period an adaptive search
  finds; machine code (`code/code`), with the architecture whose byte
  model explains the bytes best over binary data's; random bytes
  (`random/random`), with the entropy and the chi-square of a histogram
  as flat as random bytes give; and in text a log (`text/log`), with its
  lines, its templates and the share of its unindented lines a timestamp
  leads, which the stack traces in a log do not dilute. A log's lead, the
  timestamp or the number its lines open with, is read as the value
  TREX's typed atoms give it and must move as a clock: read on twenty
  lines or more, going back on at most 2% of its steps for a timestamp or
  0.5% for a number, rising at least once, and a number rising by exactly
  1 on fewer than half its rises. Nine in ten of the lines it leads hold a
  word after it, and fewer than half of them are a table's rows, lines in
  a run of twenty that TREX's table reading reads as a table whose lead is
  the value of its cell. So a code listing's offsets, a counter, sorted
  numbers and a database dump's stamped rows read as no log. Each
  threshold is the number `examples/measure_detectors.rs` measured over
  the corpus and this host's real data; the Detection page carries them.
- A raw deflate stream that a whole inflate reads is `compressed/deflate`
  at `read` strength, what it holds detected inside it, and the `deflate`
  lens reads one; a stream that ends before the input does is noted on
  the structure type.
- The corpus gains three sources: Loghub's sixteen real log samples of
  2000 lines each with their template tables, Loghub's 978 full Hadoop
  container logs, 129 of them with Java stack traces, and the Internet
  Archive's megabyte of random bytes drawn from atmospheric noise.
- Detection knows twenty-five more formats by their signatures, each with
  the fields its header gives: TIFF and the raw photos on it, HEIF, AVIF,
  Canon CR3, the MPEG-4, QuickTime and 3GPP family by its major brand
  (`mp4`, audio or video), JPEG 2000 and Motion JPEG 2000, BPG, FLIF,
  DICOM, ICC color profiles, AutoCAD drawings, AIFF and AC-3 audio, the ar
  archive and the Debian package on it, RAR, lzip, compress, and the fonts. Fonts are a fifteenth category, `font`:
  TrueType, OpenType, TrueType collections, WOFF, WOFF2 and Embedded
  OpenType.
- An executable is walked as its sections, as an archive is walked as its
  members: a Windows executable by its section table, an ELF by its
  section headers or its loaded segments, a Mach-O by the segments and
  sections of its load commands, each an input named under the file,
  `app.exe/.text`, `lib.so/.rodata`, `tool/__TEXT/__text`, and each
  architecture of a universal binary under its CPU's name. `--no-open`,
  `no_open=True` and `-NoOpen` keep an executable whole.
- The `bmp` lens reads a BMP image as its pixels: rows top first with the
  padding dropped, each pixel red, green, blue and alpha where the file
  has one at eight bits a channel, whatever the file stored, 24- or
  32-bit rows, 16-bit words, palette indexes of one, two, four or eight
  bits, or RLE8 and RLE4 runs; a byte of a pixel maps back to the bytes
  that stored the pixel, and `width`, `height`, `channels` and
  `bits_per_channel` ride with the reading. A JPEG- or PNG-compressed BMP
  is refused with the reason. Detection names `bmp` as the lens of a BMP
  and detects the pixels inside it, `decoded_bytes` saying how many.
- An archive is walked as a directory is: a ZIP or tar file, or a gzip
  file holding one, is read as its members, each an input of its own
  named under the file, `bundle.zip/docs/a.txt`, as deep as archives
  nest, every report naming the member and the line and column inside
  it. The one member not opened is one whose bytes equal an archive
  above it. A member the archive cannot give, an encrypted ZIP member
  or one whose checksum its bytes do not match, is reported by name and
  the rest are read. `--no-open`, `no_open=True` and `-NoOpen` keep
  every archive whole, as one input. A member is read, never written:
  an in-place rewrite or a fix of one is refused by name, a dry run
  shows its diff, and a follow scans it once and does not follow it.
  The index of a tree covers its files, so an archive stays one file to
  `trex index`, `Index.build` and New-TrexIndex. The members of a ZIP
  are inflated in parallel, one a core.
- Every type detection names is of a category, what its bytes are for
  whatever format holds them: `text`, `audio`, `music`, `image`, `video`,
  `code`, `executable`, `document`, `database`, `archive`, `compressed`,
  `encoded`, `random` or `data`; and carries fields, what its header or
  its structure says of the bytes under the names its category documents,
  so WAV and FLAC both give `sample_rate`, `channels` and
  `bits_per_sample`, and PNG, GIF, JPEG, BMP and WebP all give `width` and
  `height`. The texture, the entropy and the byte period of text and of
  binary data are fields, with the lines of text and how they end. An Ogg
  stream whose first packet opens a Theora or a Dirac header is video;
  one whose packet opens a Vorbis, Opus, FLAC or Speex header names its
  encoding.
- Detection's regions partition the input: every byte is in one region,
  in order, a format as far as its header says, text behind a byte order
  mark as far as it decodes, a JSON object, a base64 payload or an svg
  element in text, and between them the bytes as their structure says. A
  region found inside another, a payload inside an object, is inside it,
  in the holder's own `regions`. An input that is one region holding no
  other lists none.
- Two lenses inflate: `gzip` reads a gzip file, every member inflated and
  checked against its trailer's CRC-32 and size, as the bytes it holds,
  and `zlib` reads a zlib stream, checked against its Adler-32. Each byte
  made maps back to the compressed bytes whose code made it, so a token
  listed through them reports its span in the input. Detection inflates a
  gzip stream fully: what it holds is detected inside it, its extent is
  the member's true end so trailing bytes are their own region, and a
  stream that does not read keeps its type with the reason in its
  evidence; `zlib` is a type of its own where a whole input is one stream,
  confirmed by its inflate. TREX owns the decoder, RFC 1951 inflate under
  the RFC 1952 and RFC 1950 framings, with no dependency.
- A lens that cannot read says why, and a reading no way through reads
  fails naming each lens asked and its reason, as `no way through the lens
  expression reads this input: gzip: a CRC-32 the bytes do not match at
  byte 31`; the warning a token listing gives for a lens that cannot read
  carries it on every surface, and a `test lens ... accepts` line that
  fails reports it.
- A byte-pattern takes `\a`, `\l`, `\u` and `\h`: an ASCII letter,
  lowercase letter, uppercase letter and hex digit, as at the token level.
  A class takes `\d`, `\w`, `\s`, `\a`, `\l`, `\u` and `\h` and the POSIX
  names `[:alnum:]`, `[:alpha:]` and the rest, and a backslash before
  punctuation is that punctuation, so `` `npm_[\a\d]{36}` `` is `npm_` and
  36 letters or digits. A regex's `\u0041`, and `\u{` inside a class, are
  refused with a message saying to write the character itself. An escape
  or a POSIX name at either end of a range, such as `[\w-.]`, is refused
  with a message saying to write the hyphen last or as `\-`.
- A byte-pattern reads more of a regex's syntax: the control escapes `\n`,
  `\t`, `\r`, `\f` and `\v`; `\xHH`, the one byte HH, and `\x{...}`, the
  character of that code point, a class reading `\x80` to `\xFF` as bytes;
  and `\b` and `\B`, where a letter or a digit of any script, or `_`, meets
  a character that is none, the token's edges counting as its text's
  edges. The flags `(?i)`, which folds letters of any script by Unicode's
  simple case folding, `(?x)`, which ignores whitespace outside a class
  and reads `#` to the line's end as a comment, and `(?U)`, which makes a
  quantifier prefer the shortest match unless a `?` follows it, each hold
  for the rest of their group; `(?i:...)` sets one for the group it opens,
  `(?-i)` turns it off, and `(?:...)` groups. `\a` stays an ASCII letter
  rather than the bell character. Lookaround and the other group
  extensions, `(?m)` and `(?s)`, which mean nothing in a token, a named
  group, a range from a character to a byte past ASCII, and `\e` are
  refused, each with a message.
- `detect` is a lens: it applies the unwrap lenses detection names for the
  bytes, one after another, and none where it names none, so it always
  reads; `detect compress` cuts what detection unwrapped as a compressor
  reads it. `--verbose`, `verbose=True` and `-Verbose` name the lenses
  detection applied to a token listing, on standard error, on
  `sys.stderr` and on the verbose stream.
- A pattern file declares a lens as `lens NAME = EXPR`, a lens expression
  over the lenses TREX ships and the ones declared above it, and tests it
  with `test lens NAME accepts "input" as "bytes" rejects "input"`:
  accepts takes inputs the lens reads, each with the bytes its cut reads
  where an `as` gives them, rejects takes inputs no way through it reads,
  and the texts read `\xNN` for a byte. Lens names are apart from atom
  names, and no declared lens takes the name of a lens TREX ships.
  `--lens`, `lens=` and `-Lens` name a declared lens, and `trex lib
  --test`, `Library.test()` and `Test-TrexAtom` run a file's lens tests
  with its other test lines, in line order.
- `trex lenses`, `trex.lenses()` and `Get-TrexLens` list the lenses a
  lens expression can name, the ones TREX ships and then the declared
  ones, each with its kind, its source and what it reads. A declared
  lens's kind is read from its expression: `cut` when every way through
  it ends in a cut, `unwrap` when none does, `mixed` otherwise; its what
  is its expression as written. Python's `Library.lens()` and
  PowerShell's `Register-TrexLens` declare a lens by name, and a lens no
  input can be read through, as where every way puts a lens after a cut,
  is refused.
- A token listing gives each token's span in the input, back through
  every lens that unwrapped it: a byte a base64 payload holds comes from
  the two characters holding its bits, and a character decoded from
  UTF-16 or UTF-32 from its code units. `trex tokens` adds
  `(input S..E)` where a lens moved a token, and `--json` carries
  `source_start` and `source_end` on every token; Python's `Token` has
  `source_start` and `source_end`, characters of a str and bytes of bytes
  or a file; PowerShell's Trex.Token has SourceStart and SourceLength,
  UTF-16 code units of a string and bytes of a file.
- Detection names every format in PRONOM, the National Archives' format
  registry, by the byte signatures DROID reads: the 2571 formats of
  signature file V125, 1930 of them with a byte signature, and the 310
  container signatures of the file of 19 January 2026 that name the ZIP
  formats by the files inside them and the Compound File formats by their
  streams. `tools/pronom_table.py` compiles both files into the tables
  `src/pronom` embeds, writes them again from the newest files with
  `--fetch`, and checks every compiled sequence against the registry's own
  text. A format TREX reads itself gains the registry's `puid` and `mime`
  as fields and the registry's match as evidence; a format whose header
  TREX's detector refutes is not named by the registry's signature unless
  every byte outside the signature is zero, a header that refutes
  nothing; a format only the registry names is a type of its own at the
  `signature` strength, named by its first
  extension through TREX's own names (`document/doc`, `audio/mp3`,
  `video/mk3d`) or by its PUID where it has none (`fmt-111`), in the
  category the registry's format type maps to, then its MIME type's top
  level, then `data`. Where two formats match, the one the registry gives
  priority is kept, as DROID keeps it. On the skeleton test suite the
  registry publishes with its signatures, every one of the 1312
  byte-signature skeletons and the 147 container skeletons names its
  own PUID through the table built from the suite's signature file, and
  the shipped table lists the ones whose name moved since. The tables are
  Crown copyright under the Open Government Licence v3.0.
- Detection reads a JPEG-LS frame header (SOF55) as a JPEG, with its
  width, height and components, red, green and blue where it has three.
- A Compound File, Microsoft's OLE2 structured storage (Word 97 and Excel
  97 documents, PowerPoint presentations, Visio drawings, Outlook messages,
  Windows installers), is read as its streams. `trex detect` names it
  `archive/cfb` with `version`, `sector_size`, `streams`, `storages` and
  `root_clsid`; every walk lists each stream as a member by its storage
  path (`report.doc/WordDocument`), the path dropping the control
  character a directory name may open with and the member's `name` field
  keeping it, beside its `size`; `--no-open`, `no_open=True` and `-NoOpen`
  keep the file whole. The registry's OLE2 container signatures name the
  document the streams make before the Compound File it is packed as.
  Every corpus Compound File reads stream for stream as olefile reads it,
  which `tools/cfb_oracle.py` dumps.
- A PNG image is read as its pixels through the `png` lens: the chunks
  checked by their CRCs, the image data inflated through TREX's inflate,
  each row's filter undone, the seven passes of an interlaced image woven
  into rows, a palette's indexes as their colors with the transparency's
  alpha, samples under eight bits scaled to eight, sixteen-bit samples kept
  big-endian, and each pixel mapped back to the image data whose code made
  its row; detection applies the lens, so `image/png` carries
  `decoded_bytes` and the pixels cut reads a PNG on every surface. A file
  whose chunk CRC fails, whose stream does not inflate or whose rows are
  cut short is refused by chunk and byte. An animated PNG is a container:
  its frames are members (`anim.png/1`), each a PNG of its own with the
  frame's place, size, delay, disposal and blending as fields, and the
  file itself is its default image with `frames` among its fields.
  Willem van Schaik's PngSuite joins the corpus, and every corpus PNG
  decodes row for row as Pillow decodes it, which `tools/png_oracle.py`
  dumps; every file Pillow or the checksums refuse is refused.
- A GIF image is read as its pixels through the `gif` lens: the blocks
  walked, the image data's sub-blocks gathered and their LZW codes decoded
  by TREX's own decoder, the four passes of an interlaced image woven into
  rows, each index its color from the table the image uses with alpha where
  a graphic control extension names a transparent index, and each pixel
  mapped back to the bytes holding the code that made its index; detection
  applies the lens, so `image/gif` carries `decoded_bytes`, `interlaced`,
  `frames` where the file holds more than one image and `loops` where a
  NETSCAPE extension gives the count, and the pixels cut reads a GIF on
  every surface. A file cut inside a block, a block introducer GIF does not
  have, codes that do not decode or that end before the pixels are
  complete, and a color index past the table are refused by block and byte;
  a GIF with no image is named by detection and refused by the lens with
  `no image`. A GIF of several images is a container: its frames are
  members (`anim.gif/1`), each a GIF of its own with the frame's place,
  size, `delay` in seconds, `dispose` and `transparency` as fields, and the
  file itself is its first frame. giflib's sample pictures join the corpus,
  and every corpus GIF decodes frame for frame and row for row as Pillow
  decodes it, which `tools/gif_oracle.py` dumps; every file Pillow refuses
  is refused.
- A JPEG image is read as its pixels through the `jpeg` lens, by TREX's own
  decoder for every coding process the standard has in use: baseline and
  extended Huffman coding at eight and twelve bits, progressive coding with
  spectral selection and successive approximation, lossless coding with its
  seven predictors, the arithmetic coder of Annex D in sequential and
  progressive frames, and JPEG-LS with its presets, near-lossless mode, the
  three interleave modes, run mode and the HP color transformations. The
  coefficients run through libjpeg's integer inverse DCT, chroma is
  upsampled with its triangle filter and the colors are converted as the
  JFIF and Adobe markers say, so the rows equal libjpeg-turbo's byte for
  byte; CMYK comes out inverted as Pillow gives it, a lossless image's
  components as stored, and samples wider than eight bits at sixteen bits
  big-endian. Each pixel maps back to the scan bytes holding the codes of
  its block, in a progressive image those of the first scan, and each
  lossless sample to its own code. Detection applies the lens, so
  `image/jpeg` carries `process` and `decoded_bytes` and the pixels cut
  reads a JPEG on every surface; a stream without its tables reads through
  the tables stream given before it, as a TIFF stores them. Restart markers
  are honored; a file cut inside a segment, a marker JPEG does not have, a
  hierarchical frame, a define number of lines marker or a JPEG-LS mapping
  table is refused by marker and byte. libjpeg-turbo's test images join
  the corpus, with imagecodecs beside Pillow in the test venv; every corpus
  JPEG, the files Pillow writes from the fixture and the lossless stream of
  the Canon raw fixture decode row for row as Pillow or imagecodecs decode
  them, which `tools/jpeg_oracle.py` dumps. A scan cut short reads as
  libjpeg reads it: the blocks after the cut stay gray, and a restart
  marker that is missing or out of turn ends its interval instead of
  refusing the file.
- The `tiff` lens reads a TIFF image as the pixels of its first directory,
  rows top first: strips or tiles stored as they are, PackBits, LZW in
  either of its code orders, Deflate, CCITT Group 3 and Group 4 fax coding,
  JPEG strips with the tables the JPEGTables tag gives, and old-style JPEG
  strips, tiles and interchange streams rebuilt as libtiff rebuilds them;
  horizontal differencing undone, either fill order, either byte order,
  chunky or planar samples of one to thirty-two bits, brought to eight bits
  or to sixteen bits big-endian over the full range; white-is-zero
  inverted, a palette expanded from its colormap, YCbCr converted to RGB
  with libtiff's tables from the file's coefficients and reference black
  and white, CMYK and extra samples as stored, so every directory decodes
  as libtiff and tifffile decode it. Each pixel maps back to the strip or
  tile holding it, and to its own bytes where the samples are stored as
  they are. Detection applies the lens, so `image/tiff` carries
  `decoded_bytes`, and `directories` where the file holds two or more; a
  TIFF of several directories, the SubIFDs counted, is read as its
  directories, `scan.tif/1` and `scan.tif/1/2`, each a TIFF of its own with
  `directory`, `width`, `height`, `channels`, `bits_per_channel`,
  `compression`, `color` and `subfile` as fields, and a raw photo's JPEG
  directories read as the JPEGs they hold. Floating point, signed and
  complex samples, ThunderScan, SGILog, NeXT, JBIG, LZMA, Zstd, WebP and
  the other compressions outside the baseline, BigTIFF, and a strip running
  past the file are refused by name. libtiff's sample pictures join the
  corpus, with tifffile beside Pillow and imagecodecs in the test venv;
  every corpus TIFF and the files Pillow writes from the fixture decode
  directory for directory and row for row as Pillow, tifffile or
  imagecodecs decode them, which `tools/tiff_oracle.py` dumps.
- The `xz`, `lzip`, `bzip2`, `zstd`, `lzw` and `brotli` lenses read a
  compressed stream as the bytes it holds, each through TREX's own decoder
  written from the format's specification: LZMA1 and LZMA2 with their
  range coder and the BCJ x86 and delta filters, under xz's stream, block
  and index framing with its CRC-32, CRC-64 and SHA-256 checks and under
  lzip's members with their CRC-32 and sizes; bzip2's Huffman,
  move-to-front and run-length stages with the inverse Burrows-Wheeler
  transform, each block and the stream checked; Zstandard's literals,
  sequences and repeat offsets with each frame's xxHash64 checksum,
  skippable frames stepped over and a frame naming a dictionary refused by
  its id; compress's LZW codes with its clear code and its padding, each
  code's string copied from the bytes made before it, under the name `lzw`
  since `compress` names the cut; and brotli's meta-blocks, prefix codes,
  context maps and static dictionary with its 121 transforms, the
  dictionary shipped in the crate. Each byte maps back to the symbol,
  chunk, block or command that made it. Detection applies the lens, so
  `compressed/xz`, `bzip2`, `zstd`, `lzip` and `compress` carry
  `decoded_bytes` and the lens's fields, with what the stream holds
  detected inside it, and a stream that does not read says why in the
  evidence; a brotli stream, which has no signature, is named where a
  whole decode reads every byte of the input, as a raw deflate stream is.
  xz's, lzip's, bzip2's, zstd's and brotli's own test files join the
  corpus, and the `zstandard`, `brotli`, `unlzw3` and `py7zr` packages the
  test venv; every corpus stream and the variants the oracle writes decode
  byte for byte as Python's `lzma` and `bz2` modules and those packages
  decode them, which `tools/compressed_oracle.py` dumps, and every file of
  xz's and lzip's suites reads or is refused as its name says.
- A 7z archive is read as its members, `box.7z/docs/a.txt`, through the
  LZMA, LZMA2, BCJ x86, delta and copy coders, each member checked against
  its CRC-32; a member under any other coder, PPMd, BZip2, Deflate, the ARM
  filters or 7zAES among them, is reported by the coder's name, and an
  archive whose header is encrypted is reported whole. `archive/7z` carries
  `version`, `entries`, `method` and `encrypted`. An xz, bzip2, Zstandard,
  lzip or compress file holding a ZIP, a tar or a SQLite database is read
  as its members, as a gzip one is.
- The `aiff` lens reads an AIFF or AIFF-C file as the sample bytes of its
  SSND chunk, past the chunk's offset, each byte mapped to its own byte of
  the file, and carries the COMM chunk's layout as fields: `encoding` from
  the compression type (`pcm` for an AIFF and for `NONE`, `twos`, `sowt`,
  `in24`, `in32` and `raw `; `float` for `fl32` and `fl64`; `alaw`,
  `mulaw` and `ima_adpcm`; else the type's own characters), `sample_rate`
  from the chunk's 80-bit extended float, `channels`, `bits_per_sample` as
  the width of the container a sample is stored in, `byte_order` and
  `signed` for PCM and floats, `samples` and `duration`. Detection names
  `aiff` as the lens of an AIFF file, gives the same fields with the
  chunk's own sample size, and detects what the SSND chunk holds inside
  it, `decoded_bytes` saying how many sample bytes it read; a token listing
  given no lens reads an AIFF's PCM through it to samples. libsndfile's
  AIFF and AIFF-C writings of every PCM width, floats, both byte orders,
  A-law, mu-law, IMA ADPCM and GSM join the oracle, which
  `tools/audio_oracle.py` dumps with the `soundfile` package in the test
  venv, and every corpus AIFF reads as libsndfile reads it.
- The `flac` lens decodes a FLAC stream as RFC 9639 lays it out, with
  TREX's own decoder: the metadata blocks walked with the stream info first
  and a Vorbis comment block held to its lengths; each frame header's sync
  code, block size, sample rate, channel assignment, bit depth, coded
  number and CRC-8; the constant, verbatim, fixed-predictor and
  linear-predictor subframes with their Rice-coded residuals, escaped
  partitions and wasted bits; left-side, side-right and mid-side stereo
  restored; the frame's CRC-16; and the stream info's MD5 verified over the
  samples. The samples come out interleaved, little-endian and signed, each
  in the whole bytes that hold the stream's depth and shifted left to fill
  them, so a 12-bit stream reads as 16-bit samples at full scale, and each
  sample maps back to the frame that made it; `encoding`, `sample_rate`,
  `channels`, `bits_per_sample`, `byte_order`, `signed`, `samples`,
  `duration` and `frames` ride with the reading. Every frame must agree
  with the stream info in its channels, depth, rate, block size and length,
  and the frames together must hold the samples it counts; a frame that
  disagrees refuses the stream naming the frame and the field. A stream
  that starts at a frame header reads by that header, and an ID3v2 tag
  before the marker is skipped. Detection names `flac` as the lens, carries
  `decoded_bytes`, and detects the samples inside it, so a token listing of
  a FLAC on every surface lists one token a sample. The IETF FLAC decoder
  test bench is the test: every subset file decodes with its MD5 verified
  and, where libsndfile reads its depth, sample for sample as libsndfile
  reads it; the uncommon files decode or refuse by the feature named; the
  faulty files refuse naming what is wrong.
- Detection reads the audio and video containers it named by the registry
  alone, with TREX's own readers and their fields: `mp3`, `mp2` and `mp1`
  (an ID3v2 tag skipped by its size, then the first valid frame header
  within 2 KiB, or the header at the start where there is no tag, whose
  frame is followed by another agreeing header, ends where the input ends,
  or is cut short while carrying a Xing, Info or VBRI frame; `version`,
  `layer`, `bitrate`,
  `sample_rate`, `channels`, `mode`, `duration` from a Xing, Info or VBRI
  frame count, and `id3`), `mkv` and `webm` (the EBML header's DocType,
  then the Segment's Info and Tracks to the first Cluster: `version`,
  `streams`, `duration`, the first video track's codec as `encoding` with
  `width`, `height` and `frame_rate`, the first audio track's as
  `audio_encoding` with `sample_rate` and `channels`), `avi` (the `hdrl`
  list's main header and stream headers: `streams`, `frames`, `duration`,
  `encoding`, `width`, `height`, `frame_rate`, `audio_encoding`,
  `sample_rate`, `channels`), `flv` (the header and the `onMetaData` tag,
  else the first audio and video tags: `version`, `duration`, `encoding`,
  `width`, `height`, `frame_rate`, `audio_encoding`, `sample_rate`,
  `channels`) and `mpegts` (188-, 192- and 204-byte packets, the
  association table and the program maps: `packet_size`, `packets`,
  `programs`, `streams`, `encoding`, `audio_encoding`). Codecs are named as
  ffmpeg names them. A FLAC behind an ID3v2 tag is detected and read
  through the `flac` lens. The PRONOM table names Matroska `mkv` and the
  transport streams `mpegts`, so the registry's PUID rides on TREX's type,
  and an AVI is video, as TREX's detector says, where the registry's format
  type said audio. The `av` package (PyAV, ffmpeg's demuxers) joins the
  test venv; `tools/container_oracle.py` dumps what it reads from every
  corpus container, and detection's fields agree with it on every file.
- A media container walks to its streams, each a member named by its kind,
  `clip.mkv/video`, `clip.mkv/audio`, `clip.mkv/audio-2`, `clip.mkv/subtitle`:
  a Matroska or WebM file by its Clusters' blocks with the lacing undone, an
  AVI by its data chunks, an FLV by its tags, a transport stream by the PES
  packets of each PID its program maps name, an MP4, M4A, QuickTime or 3GP
  file by its sample tables, and an Ogg file by the packets of each logical
  stream. A stream is handed over in its codec's standalone form where it
  has one, an H.264 or HEVC stream as Annex B with its parameter sets
  written in and an AAC stream as ADTS frames, as ffmpeg's filters write
  them, a FLAC stream in an Ogg as a native FLAC file, an OGM stream as its
  codec's frames, and any other as stored, the container's framing taken
  off. Each member is typed from the container's header at the `structure`
  strength, `video/h264`, `audio/aac`, `audio/pcm` with the layout the
  samples cut reads, with the header's fields, `encoding`, `kind`, the
  track, stream, PID or serial, the picture size and frame rate, the sample
  rate, channels and bits, `duration` and `language` where the header gives
  them, and the signatures found in its bytes after it. A stream the input
  cuts short ends at the cut, with the cut reported; a file whose header
  names no stream is read whole, and the walk says why. The `mp4` type
  carries the movie's fields beside its brands, `streams`, `duration`,
  `encoding`, `width`, `height`, `frame_rate`, `audio_encoding`,
  `sample_rate` and `channels`, an AAC track's rate and channels from its
  AudioSpecificConfig, and a QuickTime movie with no file type box, its
  first box `moov`, `mdat`, `free`, `skip` or `wide`, is detected as `mp4`
  by the box walk, the registry's QuickTime PUID riding on it. A file of
  the ISO media family holding no movie box, a HEIF or AVIF still image or
  a JSON text opening `[ {"uuid"`, a box type at byte 4, has no streams and
  reads whole with no walk. The `ogg`
  type counts its `streams` and names an OGM video stream's codec as ffmpeg
  does. `tools/container_oracle.py` writes each stream ffmpeg demuxes
  beside its dump, and every member of every corpus container holds the
  same bytes.
- The `json` cut reads a JSON text as RFC 8259 lays it out, one token a
  value or a member's name: a name of kind `name`, a string's head of kind
  `string` whose value is its text with the escapes undone and a lone
  surrogate as U+FFFD, the standard cut's tokens over that text after it,
  a number of kind `number`, `true` and `false` of kind `boolean`, and
  `null` of kind `null`. The root object or array is the supertoken, and
  the objects, the arrays, the members and the strings' own groupings are
  layers that nest as the text does, to any depth; every token has its
  path, a JSON Pointer (RFC 6901). The `jsonl` cut reads a JSON Lines file, each line
  one text, with the records as the supertokens and each path led by its
  line, and a line that is no JSON text, as the last line of a log cut
  short is, as a record of its own of type `text`, the standard cut's
  tokens over it, which `\{record}{type=text}` finds. Detection names
  `jsonl` where nine in ten non-blank lines, and two or more, are JSON
  records with a key of the template, the keys more than half of the
  records hold, with `records`, `root` and `depth`, the evidence naming
  each line that is no JSON text, and `detect` ends a reading of a JSON
  text whose root is an object or an array, or of JSON Lines, in these
  cuts. `\{name}`, `\{string}` and
  `\{boolean}` read a value by its text and its length, `\{null}` names a
  JSON `null` as well as a `NULL` cell, and `\{member}`, `\{object}`,
  `\{array}` and `\{record}` take a unit whole by its `name`, `type`,
  `path`, `len`, `keys`, `depth`, `bytes` and `line`, as
  `@super:object{depth=1}` anchors on one. The JSON parsing test suite
  joins the corpus, and `tools/json_oracle.py` dumps what Python's json
  module reads from its 340 files, the corpus's own JSON and 194 JSON
  Lines files written from the suite, logs cut short and logs with broken
  lines among them: TREX refuses what Python refuses, a line Python's
  reading of it refuses is a text record, and over the rest every value
  agrees in its path, its kind, its text and its counts.
- A layer's units may nest, each inside the one around it, as a JSON
  text's objects do: a token is in every unit around it, `@super:ROLE`
  reads each, and where units of one role open at one token a unit atom
  takes the outermost whose body holds.
- The `csv` cut reads a table of separated values, and the `tsv` cut one
  with tabs between its fields, as Python's `csv` module reads them in its
  strict mode: each row below the header is a record of members, as a
  JSON Lines line is, a header field a token of kind `name` and any other
  field a head token of kind `string`, its text with the doubled quotes
  undone, the standard cut's tokens after it, so `\{member}{name=email}`
  reads a column and `\{record}{line=3}` a row. Every token has its path,
  `/row/column`, counted from one as RFC 7111 counts them, a header as
  row 1. Whether the first row is a header is read from each column, the
  first cell against the cells below it by what TREX's lexer finds in
  each: a word over numbers or addresses names its column, as a year over
  amounts does, and a first cell written as the cells below it is one of
  them, a header being unlike the data it heads.
- Detection reads a table by TREX's signals over its columns: a strict
  read at the separator giving the most fields, nine in ten records
  holding that many, so a stray short or long row is a table still, the
  lexer reading the separator at every split as a mark of its own outside
  a bracket pair, so a timestamp's colons and a call's commas split
  nothing, half the columns or more holding one kind of value, two
  columns or more holding a value below the first row, so a separator
  ending every line makes no column, two of them on half the rows or more
  where the first row reads as no header, and no more than half the
  records opening with a space or a tab, since lines of code open
  indented and a table's rows start at the margin. Prose and code laid
  out in columns read as text: of 7,146 code files and 1,521 test
  fixtures from public repositories whose lines split steadily at a
  separator, 120 and 605 read as tables, and brotli's `asyoulik.txt` and
  libjpeg-turbo's `test.scan` read as text.
  The `csv` and `tsv` types carry `header` beside `separator`, `columns`
  and `records`, and `detect` ends a reading of a table in its cut.
  csv-spectrum joins the corpus, and `tools/csv_oracle.py` dumps what
  Python's `csv` module reads from its files, the Loghub tables and the
  skeleton TSV files, each written again without its first row and
  csv-spectrum's with tabs: every record agrees in its line and fields,
  and detection reads a header exactly where the source says one opens
  the table. Loghub's HealthApp log, four fields split at a bar on every
  line but one, reads as a table.
- The `xml` cut reads an XML document by XML 1.0's fifth edition, or by
  XML 1.1 where it declares version 1.1, with Namespaces in XML: each
  element is a record and each attribute a member, as a JSON Lines line
  and its members are. A start tag's element name, an attribute's name
  and an instruction's target are tokens of kind `name`, an end tag's name
  a token of kind `endtag` paired with its start tag's name, an attribute's
  value, a text and an instruction's data head tokens of kind `string`
  worth the text the document gives, a character reference or a
  predefined entity read as its character, and a comment a head token of
  kind `comment`, the standard cut's tokens after each; the XML
  declaration and the document type declaration are read by the standard
  cut, and a text of whitespace alone makes no token. Every token has its
  path, an XPath as lxml writes one with the names as written,
  `/catalog/book[2]/@id`. The document's internal subset applies,
  internal parameter entities included: it declares the entities, its
  attribute defaults are an element's, and a parameter entity read to its
  end with nothing declared since is not read again, the first
  declaration winning, so a chain of them each referencing the one before
  ten times reads one text a level. A reference to an entity is kept as
  written, as the DOM's EntityReference node and a YAML alias are: a node
  of its own and a token of kind `reference` whose value is the entity's
  name, at a path ending `reference()` in content and among an attribute
  value's tokens at the attribute's path. An internal entity's text is
  checked where it is referenced and never takes the reference's place.
  The reading sums the bytes the text would take with every reference in
  it replaced, as a `u128`, without building it, and carries a note naming
  each such entity with that length, `the entity &lol9; is kept as
  written; replaced, it would take 3000000000 bytes`, which the token
  listings give as a warning; each reference is a unit of the
  `references` layer whose fold gives its `name`, `path`, `depth`, `bytes`
  and `replaced`. A namespace declaration's value is read with its
  references replaced, since the namespace it binds is that text, and one
  that would take more than the memory and the spill folder's free space
  hold is refused, naming its length. Nothing outside the file is read: a
  reference to an entity whose text is outside it, an external entity or
  one declared only in an external subset, is a reference token with no
  length, and the reading carries a note naming the entity, which the
  token listings give as a warning and detection's evidence gives; where
  XML requires every entity to be declared in the file, an undeclared
  reference is refused, as is an external entity inside an attribute
  value. Elements, entity references, parameter entity references and a
  content model's groups nest to any depth, each read from a stack the
  reader keeps; glibc's charmaps, thousands of start tags no end tag
  closes, are refused by message and detected as text. `\{endtag}`,
  `\{comment}` and `\{reference}` name the new kinds, `\{record}` and
  `\{member}` read an element's `name`, `namespace`, `path`, `defaulted`,
  `line`, `len`, `keys`, `depth` and `bytes` and an attribute's
  `namespace`, and `@super:reference{replaced>1000000}` reads a
  reference's fold, `\{reference}{replaced>1000000}` being refused with a
  message naming the anchor. The W3C XML conformance suite joins the
  corpus, and `tools/xml_oracle.py` dumps what Python's `xml.etree` reads
  over expat from its 2585 tests and from the corpus's own 1575 XML
  documents, xml.etree's own reading giving the refusal and expat with a
  default handler set giving the nodes, each entity reference a node: 1733
  tests read as their catalog says and as expat reads them, each of the
  other 852 is counted by its cause, and every corpus document reads as
  expat reads it but one whose declaration names another encoding than its
  byte order mark.
- Detection names `xml` for a document that reads whole, with `root`,
  `version` and `depth`, and `encoding`, `standalone` and `namespace`
  where the document has them, listed after an svg drawing or a format the
  registry names that the document is written as, and `detect` ends a
  reading of an XML document in the `xml` cut; an input that opens with an
  XML declaration and does not read is noted with why. Detection reads each
  internal entity's text once in content and once in attribute values and
  counts what it adds at every reference, never replacing it, so billion
  laughs, ten entities each referencing the one before ten times and three
  billion bytes of text replaced, detects in the time its 909 bytes take,
  as do 10^20 elements. A namespace declaration's value is read with its
  references replaced.
- Text whose XML declaration names an encoding, Shift_JIS, windows-1252,
  the EBCDIC page IBM037 and the rest, is read in it through the `text`
  lens, and detection names it by the encoding, `shift_jis`, with
  `encoding`, `declared` and `byte_order_mark`, the text it decodes to
  detected inside it. The declaration is found as XML's Appendix F finds
  one. TREX decodes the WHATWG Encoding Standard's encodings, UTF-32 and
  four EBCDIC pages, whose tables `tools/encoding_tables.py` writes into
  the crate from the standard's files and the Unicode Consortium's
  mappings, which join the corpus. The name is a claim the bytes are
  measured against: the encoding it names by its own definition,
  ISO-8859-1 for `latin1`, and the encodings files so labelled are written
  in, windows-1252 and UTF-8 among them, the reading kept with the fewest
  control characters, then words of more than one writing system, then
  characters from bytes above 0x7F, the declared one taking a tie and
  another named in the evidence with both readings' counts. A declaration
  naming another kind of encoding than a byte order mark or the units is
  said in the evidence.
- The `yaml` cut reads a YAML stream by YAML 1.2.2 with its core schema:
  each document is a record, each mapping an object and each sequence an
  array, as a JSON text's are, and each entry of a mapping a member;
  mappings and sequences nest to any depth. A key, and every scalar inside
  a key, is a token of kind `name`; a scalar is a head token of kind
  `string`, `number`, `boolean` or `null`, of the type its tag names or,
  with no such tag, a string where it is quoted or a block scalar and by
  the core schema where it is plain; a string and a comment are head
  tokens followed by the standard cut's tokens over their
  text, a string's lines folded and its escapes undone; and an anchor, an
  alias and a tag are tokens of the new kinds `anchor`, `alias` and `tag`,
  an alias one token where it is written, not a copy of the node its anchor
  marks. The directives and the document markers are read by the standard
  cut, and an empty value, which has no bytes, makes no token. Every token
  has its path, a JSON Pointer whose first step is its document's number
  from 0, `/0/jobs/build/steps/1/run`, a key at its entry's path, a
  collection key by its flow text on one line, written in one pass however
  deep the key nests, and a comment at the mapping or sequence around it,
  or else at its document's root. A block
  mapping or sequence and a document end at their last node, and the rest
  of that node's line, its spaces and a comment, is their tail, which their
  unit reaches, so a comment after a mapping's last entry is in it.
  `\{anchor}`, `\{alias}` and `\{tag}` name the new kinds, and `\{object}`,
  `\{array}` and `\{member}` read the `tag` and the `anchor` of a mapping, a
  sequence or an entry's value, an entry whose value is an alias having the
  anchor the alias names. A body reads a unit's own `bytes` and its new
  `tail`, `\{object}{tail>0}`, which a listing shows where it is not 0; a
  JSON, a table's or an XML unit's tail is 0. The YAML test suite and
  SchemaStore's 932 YAML test files join
  the corpus, and `tools/yaml_oracle.py` dumps what PyYAML reads from the
  corpus's YAML and the suite's own JSON of each test: each of the suite's
  308 valid tests gives the events it lists and each of its 94 error tests
  is refused, the 279 valid tests with a JSON each load as it says, and
  the corpus's 935 streams read as PyYAML reads them but in 91 keys and
  values where PyYAML follows YAML 1.1's rules and types a scalar
  differently from the core schema, each counted by its cause.
- Detection names `yaml` for text no JSON or XML reading takes that reads
  whole with a block mapping or sequence at a document's root, every
  mapping's keys unique and some value written, or that declares itself
  YAML by a `%YAML` directive or a comment naming it, the YAML language
  server's `yaml-language-server:` modeline among them; with `root`,
  `documents` and `depth`, listed after a format the registry names for the
  bytes, and `detect` ends a reading of a YAML stream in the `yaml` cut.
  Over the corpus's 3864 files, `yaml` comes first for each of the 934
  YAML files and for no other file.
- Meshes read through the `stl`, `ply` and `gltf` lenses and the `mesh`
  cut. Each lens hands an STL, a PLY or a GLB file, or a glTF 2.0
  document's JSON, on as it is, each byte mapped to itself, with what the
  file says of itself as fields: an STL's `encoding` (`binary` or
  `ascii`), `facets` and `solids`; a PLY's `encoding` in its header's own
  word, `vertices`, `faces` and `elements`; a glTF document's `meshes`,
  `primitives`, `accessors`, `nodes` and `images`, and the `version` and
  `generator` its asset names. The `mesh` cut reads each file in place:
  a value the file writes as a binary number is one token of the new kind
  `value`, its form beside it as a sample's is, `\{value}{>100}`; text, an
  ASCII file's, a PLY header's and a GLB's JSON chunk's, is read by the
  standard cut; and bytes holding no value the mesh reads, an STL's header,
  a GLB's chunk types and the bytes outside every accessor a primitive
  reads, are one token each of kind `other`. Each face record is a unit of
  the new role `face`, each vertex record one of `vertex`, and a record of
  a PLY element that is neither one of `element`: an STL's facets are the
  partition with their corners as the layer `vertices`, a PLY's records
  are the partition, and a GLB's vertices and triangles are the layers
  `vertices` and `faces`. An ASCII PLY's record is its line, the values a
  line writes past the record's properties, as MeshLab writes a face line,
  the record's. A body reads a unit's fields by name, each a
  number read from the bytes where the file writes it: `index`, a face's
  `corners`, a vertex's `x`, `y` and `z`, an STL facet's normal `nx`, `ny`
  and `nz` and its `attribute`, and a PLY record's own properties by their
  names, `\{face}{nz>0.9}`, `\{vertex}{red=255}`. A GLB is a container of
  its parts, `model.glb/json`, each encoded image once as
  `model.glb/images/0`, each buffer view neither an image nor a primitive
  reads as `model.glb/views/0`, and each primitive `model.glb/meshes/0/0`.
  By the owner's choice (E, 2026-11-15) a view a primitive reads is no
  member of its own, so the bytes of an attribute other than `POSITION`, a
  normal, a texture coordinate, a color or a skin weight, are in no member
  that detect, scan or grep reads, though the JSON chunk still names them:
  with every image and view a member, detect read a textured GLB in up to
  2.66 times its time before the lens, every texture decoded once for each
  image naming it and again as its view, and now in 0.98 to 1.07 of it;
  `boolean.glb` reads in 1.65 of it, the cost of its 28 primitives each a
  member. An STL's corners welded
  into vertices are members a path names, `part.stl/mesh` by equal value and
  `part.stl/mesh/writing` by equal writing, though a walk reads the file
  whole as its facets; each such mesh member holds the vertices'
  coordinates and the triangles' indices with `vertices` and `faces` as
  the fields that lay it out for the mesh cut, and is `model/mesh`. A
  pattern reading a mesh over another reading, or another reading's units
  over a mesh, is refused naming the reading. Over the corpus's 75 mesh
  files, 18.6 MB, the cut makes 3.4 million tokens and 0.7 million units in
  75 ms, 4.05 ns a byte (the release-test build, the median of five rounds),
  and the lens prices them at 0.82 bits a byte.
- Detection has a `model` category: `stl` for an STL whose whole file
  reads, `solid` opening it, or a binary one no signature names, at the
  `read` strength, exactly as long as its count of one facet or more makes
  it with every corner finite; `ply` for a PLY file that reads whole;
  `glb` for a GLB file whose JSON chunk reads as a glTF document; `gltf`
  for a JSON object whose asset names glTF 2, listed before the `json` it
  is written as; each with its lens's fields, and `detect` ends a reading
  of any of them in the `mesh` cut, or a glTF document's in the `json` cut.
  The registry's formats of type Model, and of a `model/` MIME type with no
  type, are in it too, 139 of them, so 70 of the corpus's files move from
  `data` to `model`: 63 of the registry's skeletons and the file-type
  fixtures of STL, GLB, Draco, 3MF, Blender, SketchUp and binary FBX. The
  fixture shapefile stays `data`, the GIS format the registry types it as,
  though the 3D Studio shape file sharing its extension is a model.
- DICOM files read through the `dicom` cut, which `detect` ends a reading
  of a DICOM file in where the file reads whole: its meta information and
  its data set as PS3.10 and PS3.5 lay them out, implicit or explicit VR,
  little- or big-endian, deflated, or with its pixel data encapsulated.
  Each element's header is a token of kind `other`; a text value is read
  by the standard cut; each value of a binary VR, `US`, `SS`, `UL`, `SL`,
  `FL`, `FD` or `AT`, is a token of kind `value` with its form, read as the
  number it writes; and every other value, each fragment of encapsulated
  pixel data, each item's header and each delimiter is one token of kind
  `other`. The data set is a record, each element a member, each sequence
  an array and each item an object, an element's `name` its keyword in the
  PS3.6 data dictionary and its `type` its VR, and every token has its
  path, the keywords and the item numbers that reach its element,
  `/ReferencedImageSequence/0/ReferencedSOPInstanceUID`, a tag the
  dictionary has no keyword for written as its eight hex digits, as
  PS3.18's JSON model writes a tag, `/00091002`. A path a pattern writes
  may give a tag step as its eight hex digits or as `(gggg,eeee)`, in
  either case, and it names the element its keyword names:
  `\{member}{path=/PatientName}`, `\{member}{path=/00100010}` and
  `\{member}{path=/(0010,0010)}` are one element. Detection's `dicom` type
  carries, for a file holding an image, what a series of that one file
  says: `rows`, `columns`, `slices`, `times`, `echoes`, `mosaic` for a
  Siemens mosaic, `spacing`, `orientation`, `position`, `gaps` and `tilt`,
  `stored_bits`, `high_bit`, `rescale_slope`, `rescale_intercept` and
  `transfer_syntax`; for a file holding none, its `transfer_syntax`.
- A reading too large for the physical memory available is made on disk.
  The `standard` and `compress` cuts count their tokens and supertokens
  before they make them, and a structure that does not fit is written to a
  file in `TREX_SPILL_DIR`, or the system temp folder when it is unset, and
  read in place as the system pages it in. The file's disk is reserved
  before a record is written, so a full disk is an error naming the folder
  and the bytes needed, and the file is removed when the reading is done or
  the process ends. `TREX_SPILL=always` spills every structure whatever its
  size, and every structure is spilled on a platform with no memory probe.
  The blob table the cuts read is found a stretch at a time, and a unit or
  a nesting of brackets of any length takes no memory past its records.
- An XML document nested so deep that its open elements do not fit the
  memory available is read. The XML reader, which detection and the `xml`
  cut both use, keeps its open elements, and the namespace bindings their
  start tags make, on stacks. Once the memory available has no room for
  more, their older entries go to a file in the spill folder a block at a
  time and come back as the elements close. The file is removed when the
  reading is done.
- An XML document whose nodes do not fit the memory available is read.
  The XML reader reads a document three times. The first reading checks
  it, each internal entity's text read where it is referenced, and keeps
  nothing. The second counts the nodes, the stretches of bytes their
  values are read from and the texts the document keeps once, and keeps
  none of them. The third writes each into a store made at its count, in
  memory when it fits and in the spill folder otherwise. Neither of the
  last two reads an entity's text or builds a value's text. A value's length,
  whether it is blank, and the length a collapse of its spaces leaves are
  counted as each character is read, and its stretches of bytes go to
  their store as they come, so the reader holds one stretch at a time
  however long the value is. A namespace declaration's name goes onto the
  stack of bindings as it is read. The starts of the lines are counted and
  stored the same way. A start tag keeps its attributes in memory while the memory
  available has room. After that, the tag is read a second time to write
  its attributes, and each new name is kept as its hash on a stack that
  goes to the spill folder a block at a time. A name repeated past memory
  is refused at its first repeat, before any refusal after it.
  Detection reads a document with the first reading alone, so it
  keeps no node. The `xml` cut counts its tokens, its supertokens and
  their folds the same way before it writes them, and keeps the elements
  it is reading on stacks that spill. Its paths are counted and written the
  same way. Each node's step holds its parent, its label and its number
  among the siblings with that label. A label is kept once while the memory
  available has room for the table of labels. After that, a new label is
  written each time it occurs. The open elements, with how many of their
  children have each label, go to the spill folder a block at a time when
  the memory available has no room. An element keeps its children's
  labels in memory while the memory available has room. After that, each
  new label is kept as its hash on a stack that spills the same way, and
  the children with those labels are numbered when the element closes.
  The cut finds where each token of a
  value comes from in the file by reading the value's stretches of bytes
  in order, with nothing kept for each byte. It lexes every value into one
  scratch store, made again only when a value needs more room than the
  store has.
- A JSON text or a JSON Lines file whose values do not fit the memory
  available is read. The JSON reader reads the bytes twice. The first pass
  counts the values and the records and keeps none of them. The second
  writes each into a store made at its count, in memory when it fits and in
  the spill folder otherwise. The reader keeps no copy of a string's text
  or a member's name. Each is read back from its literal when it is needed.
  The open containers, each object with its names, go to the spill folder a
  block at a time when the memory available has no room, and come back as
  they close. An object keeps its names in memory while the memory
  available has room. After that, each new name is kept as its hash and
  its member, on a stack that goes to the spill folder a block at a time.
  When the object closes, those names are sorted and the different names
  counted. A line of a JSON Lines file that is no JSON text is read
  again to say why. The `json` and `jsonl` cuts count their tokens, their
  supertokens and their folds the same way before they write them. A
  string's tokens are placed by walking its literal forward, with nothing
  kept for each byte, and every string is lexed into one scratch store.
- A YAML stream whose nodes do not fit the memory available is read. The
  YAML reader reads the bytes twice. The first pass counts the nodes, the
  documents, the comments, the directives and markers, and the tags whose
  resolved text the bytes do not hold, and keeps none of them. The second
  writes each into a store made at its count, in memory when it fits and in
  the spill folder otherwise. A tag whose resolved text the bytes do not
  hold is kept once while the memory available has room for the table of
  tags. After that, a new tag is written each time it is used. A
  document's TAG directives go to a store that spills, sorted by their
  handles, and a tag's handle is found there by a binary search. A handle
  declared twice is refused at its first repeat. The reader keeps no copy
  of a scalar's text.
  A scalar keeps where it starts and what its reading needs. Its text is
  read again from its bytes each time it is needed, by YAML's own rules for
  folding lines, escapes and indentation. The reader holds no more than a
  few positions while it reads a scalar, whatever its length. The open
  collections, each mapping with its keys, go to the spill folder a block at
  a time when the memory available has no room, and come back as they
  close. A mapping keeps its keys in memory while the memory available has
  room. After that, each new key is kept as its hash and its node, on a
  stack that goes to the spill folder a block at a time. When the mapping
  closes, those keys are sorted and the different keys counted. The
  scanner's tokens read ahead, its levels of indentation and
  flow with the keys they may begin, and the parser's states go the same
  way. A token keeps no text. An anchor's or an alias's name and a tag are
  read again from the bytes. The paths of the `yaml` cut's nodes are
  counted and written the same way, each label kept once while the memory
  available has room. The `yaml` cut counts its tokens, its supertokens and
  their folds the same way before it writes them. An entry whose key is a
  mapping or a sequence waits for its value on a stack that spills the same
  way. It places a scalar's tokens by reading the scalar again, with nothing
  kept for each byte. Every scalar, comment, directive and marker it cuts is
  lexed into one scratch store.
- A CSV or TSV table whose records do not fit the memory available is read.
  The table reader reads the bytes twice. The first pass counts the records
  and the fields, and the second writes each into a store made at its
  count, in memory when it fits and in the spill folder otherwise. A field
  keeps no copy of its text. Its text is read back from its bytes, its
  doubled quotes undone, each time it is needed. Detection lexes the input
  into a store and reads each column one cell at a time, keeping counts
  and no cell. A first row's names stay in memory while the memory
  available has room. After that, they are kept as their hashes, sorted
  and compared when the row ends. The `csv` and `tsv` cuts count their
  tokens, their supertokens, their folds and their paths before they write
  them, and lex every field into one scratch store. Where detection cannot
  make a store it needs, `trex detect` says so in a note instead of reading
  the bytes as no table.
- A database table whose rows do not fit the memory available is cut. The
  rows cut reads the record stream twice. The first reading counts the
  tokens and the units, and the second writes each into a store made at its
  count, in memory when it fits and in the spill folder otherwise. No
  cell's value is copied while the cut reads it. The pages of the b-tree are
  a store sorted by page number. The cut lays out a subtree layer for every
  depth of the page tree, `subtrees`, then `subtrees 2` and on; it made
  eight and left deeper subtrees out. Where the pages' parents lead round in
  a cycle, each walk up through them ends where it comes round, and the cut
  notes the cycle once, by its page of the lowest number.
- A MIDI file whose events do not fit the memory available is cut. The
  events cut reads the event stream to count its tokens and units, then
  again to write each into a store made at its count, and lexes every text
  event into one scratch store. A note's length comes from sorting the notes
  struck and released by their track, channel and pitch in a store that
  spills, in place of a table of the notes held.
- An audio stream, an image or a section of code whose samples, pixels or
  instructions do not fit the memory available is cut. The `samples` and
  `pixels` cuts write a token for each sample or pixel into a store made at
  their count, in memory when it fits and in the spill folder otherwise,
  and count their runs, rows and waves before they write them with their
  folds into stores made the same way. The `pixels` cut keeps each of its
  axes in a store of one entry a token, and the luma of the row it reads
  and the two above it in stores made at the row's width. The
  `instructions` cut decodes the code twice, once to count the instructions
  and once to write each into a store, keeps where each block, function
  and prologue opens in stores made at the instructions' count, and counts
  the blocks and the functions before it writes them.
- A token listing over a structured reading whose places and values do
  not fit the memory available is listed. `trex tokens`, Python's
  `trex.tokens` and `Get-TrexToken` keep each token's place, its path and
  line, its row and column, or its track, tick and time, in a store of one
  entry a token, in memory when it fits and in the spill folder otherwise,
  and write a path out when they list its token. An XML or YAML head's
  value is read back from the document when its token is listed, and a
  scan reads it the same way, so no head's value is copied.
- An input a token listing reads (`trex tokens`, Python's `trex.tokens`,
  `Get-TrexToken`) that is larger than the physical memory available is
  copied once, front to back, into a spill file, and its reading maps the
  copy, never the input's own file, so a file another process changes or
  cuts short while it is read cannot change the bytes under a token. The
  standard input is copied once it passes the memory available, and
  `TREX_SPILL=always` copies every input a listing reads. A reading holds
  its bytes once, shared by every way through a lens expression, and the
  three listings read each input as they list it, so one input's bytes are
  held at a time.
- A walk opens one container at a time on every surface. An archive, an
  executable or a media container is opened when the walk reaches it, and
  its members are read and dropped before the next one is opened. So a tree
  of archives holds the members of one archive at a time. A scan, a rules
  scan and a file edit each read and report what the walk hands over before
  it opens the next container. They still run across the cores, and they
  keep nothing of a batch once it is reported. The errors met while finding
  the inputs still come first: a directory or a file's first bytes that
  cannot be read, a member path that names no member, and a time a sort
  cannot read. An error a container gives, such as a member it cannot give
  or an archive it cannot read, now comes when the walk opens the
  container. On the command line and in PowerShell it comes after the
  inputs ahead of the container; in Python it is the exception raised at
  that point. Every sort gives the same order as before.
- The record unit `entry` (`--record entry`, `unit="entry"`, `-Unit
  entry`) is a log's entries where the input reads as a log whose entries
  run several lines, each line before the first entry a record of its
  own, and its lines elsewhere, wherever a record unit is named: the
  windows, a record query, `-C entry`, and the `head`, `tail` and `lines`
  commands.
- `TREX_CPU_MAX` caps the instruction-set rung the SIMD kernels run at for
  the whole process: `scalar`, `x86-64`, `x86-64-v2`, `x86-64-v3` or
  `x86-64-v4` on x86-64, `scalar` or `neon` on arm64, and `native` or an
  empty value for no cap, the names rustc's `target-cpu` gives the x86-64
  levels. A cap above the CPU's own rung runs at the CPU's; any other value
  is an error at the first call that reads the rung, naming the values it
  takes. `TREX_CPU_EXTRAS=none` turns off the extensions no rung includes
  (carry-less multiply, AVX-512 VNNI, GFNI and AVX-512 VBMI2 on x86-64; the
  CRC, polynomial multiply and dot product instructions on arm64), which
  otherwise run where the CPU has them and the cap allows the rung under
  them. Every rung finds the same matches.
- TREX keeps the readings it works out about an input, such as its lexed
  tokens, so a later operation on the same input can reuse them. All the
  readings a process keeps share one memory limit: a sixteenth of the
  computer's memory, or a quarter of a smaller limit set on the process,
  unless `TREX_LATTICE_MEMORY` sets another. It takes a
  size such as `4GiB` or `512MiB`, a fraction such as `1/16`, or `0`, which
  keeps nothing once an operation ends. Any other value is an error at the
  first reading kept, saying what is wrong with it and what the variable
  takes. A reading that does not fit is made for its operation and then
  dropped. To make room, the readings of the inputs used least recently are
  dropped first. Results are the same whether or not a reading was kept.
- The `case` group takes a width after a slash wherever a group is named:
  in `(?orbit:G ...)`, after `=`, before `:@file`, and as `--group`,
  `group=` and `-Group`. `case` alone folds by Unicode simple case
  folding, one character to one. `case/ascii` folds the ASCII letters
  alone, `A` to `Z` with `a` to `z`. `case/full` folds by Unicode full
  case folding, one character to one, two or three, so the sharp s is
  `ss` and `STRASSE` is `straße`. `case/lower` lowercases the text whole,
  where a capital sigma at a word's end is a final sigma. ASCII, simple
  and full folding nest in that order: two texts one of them reads as
  one, the next reads as one too. A width that is none of these names no
  group. The foldings are those of
  Unicode 18.0.0's CaseFolding.txt, read from one table, and the Turkic
  foldings of the dotted and the dotless i are not read.
- In a byte-pattern and a raw search `(?ia)` folds the ASCII letters
  alone, where `(?i)` folds by simple case folding: under `(?ia)` a `k`
  is `K` and `k` and not the Kelvin sign, an `s` is not the long s, and a
  letter past ASCII is itself, in a class, a range and a reference alike.
  `(?-a)` widens the fold again, and `a` is refused with a message where
  `i` is not in force, since it would fold nothing.
- A time assertion joins the scanned input to a second input, a stream,
  by when things happen in each: `~during(@talk.wav: @super:silence
  \{sample}) \W` matches the caption words shown while the audio is
  silent. The stream is named after `@`, as a join's second input is,
  and read once when the pattern is parsed, from the path written or from
  bytes a Rust caller supplies under that name; its offset and its zone
  are written in braces after the name, `@talk.vtt{offset=-1300ms}`,
  `@db.log{zone=+02:00}`, and what the assertion reads of it is kept in
  the pattern, for as long as the pattern is. The relations are Allen's
  thirteen, each strict as he defines it, `before`, `after`, `meets`,
  `metby`, `overlaps`, `overlappedby`, `starts`, `startedby`, `during`,
  `contains`, `finishes`, `finishedby` and `equals`, and `within`;
  `before`, `after` and `within` take a reach, `{2s}` at most and `{<2s}`
  under, in `ns`, `us`, `ms`, `s`, `min` or `h`. The unit the next token
  is in is what is joined: a WebVTT or SubRip cue, a log entry at the
  instant its stamp writes, or a WAV's sample frame. A WAV named as the
  stream is read through the samples cut, and its units are the stretches
  of frames the sub-pattern's matches cover, the matches that meet or
  overlap joined, so one silent sample a match reads as the silent runs.
  The two inputs meet on one
  time line by the layered rule. A WAV and a cue file count from the
  media's start; a log's stamps are instants, a stamp with no zone read at
  the zone written for its stream; an offset written for a stream moves
  it by a duration or puts a cue file's or a WAV's zero at an instant,
  `{offset=2026-09-15T08:00:00Z}`. A dated input and an undated one
  are refused, with a message, only when neither has an offset: an
  offset on either one places it. Times compare exactly, on the narrowest
  key the two streams allow with no two times sharing one: a grid of
  64-bit integers, then of 128-bit integers, then binary128 numbers past
  128 bits, made from the exact fraction with one rounding, two keys
  found equal checked exactly. Measured on one host, judged build, 15 rounds: a million spans
  of an hour on a 1/23809 s tick during 20,000 runs on a 1/44100 s tick
  take 10.7 ms of keys and 98.7 ms of join on the 64-bit grid the ladder
  chooses, against 124.1 and 124.7 ms with binary128 keys throughout and
  4.4 and 217.7 ms comparing by cross multiplication; a dated join 70
  bits wide, past the 64-bit grid, takes 0.136 and 0.098 ms on the
  128-bit grid against 0.967 and 0.100 ms with binary128 keys. Over the
  corpus, 50 joins of 38 streams in 20 files find 67,835 pairs, the same
  pairs exact comparison finds, on every form. A join keeps a time index
  of its spans where the measured costs favor one: 20,000 silences in a
  million frames take 9.8 ms through it against 58.9 ms by a plane sweep,
  and the choice was the faster in 10 of 10 joins measured. The assertion
  reads its stream once a pattern, however many threads ask, places the
  stream's units once on the grid, and finds by binary search whether the
  relation holds from a unit of the input to any of them: a day's log of
  50,000 lines joined to 5,000 events takes 0.140 us a line, where
  checking every event for each line takes 47.8 us. A later pattern that
  names the same bytes with the same sub-pattern, offset and zone reads
  what the first read again, from a lattice of the stream's bytes that
  the plain-slice cache finds by their key, under the process's memory
  limit: 1,000 PowerShell calls that each name a 155 KB log in their
  pattern take 855 ms, against 2,982 ms reading it anew each call
  (medians over 31 rounds).
  `tools/time_oracle.py` writes WAV, WebVTT, SubRip, ASS, MP4, Matroska
  and log fixtures and dumps what PyAV, soundfile and Python read of them
  and of the corpus's media and Hadoop logs, and TREX's times agree with
  every dump: ffmpeg's presented times with edit lists and codec delays
  applied, the delayed audio of an MP4 starting at 21,026/44,100 s, 0.5
  s less its encoder's 1,024 samples of priming, and the stamps of a log
  written with no zone, read at +02:00, at the instants of the same log
  written with one, 400 of 400. Not yet: a video's or a container's
  tracks as a stream, and a WAV as the scanned input.

#### Changed

- Table detection reads each cell below a table's first row once, for its
  column's kind and for the header's votes together, and borrows the cell's
  text rather than copying it; counts a column's kinds of value without
  hashing them; finds the token at each split between two fields by one walk
  over the input's tokens; and reads bytes that are UTF-8 as UTF-8 once. The
  `csv` and `tsv` lenses take the records detection read, and the tokens it
  lexed in every field where no declared shape changes the lexing, a
  `columns` key showing the tokens of its own columns alone, where they read
  and lexed the table again. Every reading is as it was. Timed in one process on a Ryzen 9 7900X, the `csv`
  lens's cut of a 2.8 MB table of 539,410 fields takes 101 ms where it took
  242, of a 1.3 MB table of 270,127 fields 55 ms where it took 128, and the
  `tsv` lens's cut of a 130 MB table of 15.9 million fields 4.3 s where it
  took 11.4.
- The command line, the Python package and the PowerShell module are built
  with Rust 1.100.0, which rust-toolchain.toml names, so what they take from
  Rust's standard library about a character, whether it is a letter, a digit
  or a space and what its upper and lower case are, follows Unicode 18.0.0.
  A Rust program takes these from the compiler that builds it, 1.96 or later.
- A pattern written as a token pattern that the token grammar refuses is
  refused with the token grammar's words: a named atom that names nothing
  declared, as `\{ticket}` with no `ticket` declared, or a byte atom between
  backticks that the token grammar refuses. `trex PATTERN` read such a
  pattern as the byte search the other grammar made of it and searched for
  its text, which found nothing. This holds where more of the pattern's
  signs belong to a token pattern than to a byte search; a pattern that only
  the byte grammar parses, with no such signs, is still a byte search, and
  `-P` or `/PATTERN/` read any pattern as one.
- The words that say why a pattern was read as a token pattern or a byte
  search come from the library, `pattern_reading::Reading::reason` and
  `Grammar::described`, so `trex --explain`, Python's `Pattern.reason` and
  PowerShell's `Reason` say it alike, each with its own switch for the other
  reading.
- A raw search keeps the buffers its threads run in on each thread, from one
  search to the next, where every search made its own and freed them at its
  end. A search that tries many places made them anew at each one: counting
  the lines of a 16 MB file of source code that `[A-Z][a-z]+ed\b` matches spent
  about 40% of its time allocating and freeing them, and more where the
  process had allocated and freed memory of its own first, as `trex PATTERN`'s
  reading of the pattern does. `trex grep -c -P` with that pattern takes 24 ms
  over that file, where it took 46, and `trex -c` with it takes the same; over
  a 16 MB file of prose it takes 23 ms, where it took 41. A pattern tried at
  few places, as `(\d+)\.(\d+)` is there, takes what it took. A thread keeps
  at most 1 MiB of them.
- A Unix path opens at a slash after a form feed as it does after a space, a
  tab or a line break, so a token listing gives a path there. The lexer counts
  a form feed in a run of whitespace, and the rule for where a path opens left
  it out. Of the corpus's files, the listings of 86 change, at 273 places, and
  every one of the 86 is binary.
- A process reads the count of cores it may run on once, where every site that
  sizes its work by the count read it again, several in one command. On Linux
  each reading opens the cgroup files, some tens of microseconds.
- A process whose pool of workers has not started reads its scan, its lex and
  its byte routes on one thread up to sizes set from what starting the pool
  costs, about 1.3 ms: a scan of under 16,384 tokens, where it was 24,576, a
  lex of under 1 MB and a route over under 7 MB. Small scans start the pool
  once 70,000 tokens have been swept between them, where it was 350,000. Once
  the pool is up, from whatever started it, the bounds are the warm ones: 1,024
  tokens, 64 KB and 160 KB.
- The echo field of an input of 131,072 tokens or more is read across the
  cores, a leaf of 16,384 tokens, and its counts of keys from 65,536 tokens,
  the same field bit for bit: `trex echo` and every reading of an input's
  echo field. Built for the machine it runs on, `trex echo` over 16 MB of
  code takes about 0.22 s against 0.39 s. (The times in these entries are
  medians over three rounds against the build before them, on 16 MB of code,
  logs and prose, in the release build for any machine unless they say
  otherwise.)
- The relation axis reads its numbers with no list of edges made, and reads
  the relation field across the cores from 32,768 tokens, its runs cut by the
  work in them, 512 tokens a run at the least. The readings over the
  relation field, its curvature, geodesics, entanglement, holography and
  topology, read one field between them, where each made its own. Over code,
  logs and prose `trex relation` takes about 0.38, 0.48 and 0.52 s against
  10.2, 6.4 and 11.1 s, `trex relation --references` 0.40, 0.20 and 0.37 s
  against 10.1, 6.5 and 9.1 s, and `trex relation --field --limit 20` 0.69,
  0.42 and 0.47 s against 14.4, 7.0 and 7.9 s; its peak memory is about 220
  to 230 MB, where it was 2.2 to 2.4 GB.
- Gravity's readings of a long input, the potentials, the strains and the
  bindings, are made across the cores. Over code, logs and prose `trex
  gravity` takes about 0.29, 0.46 and 0.25 s against 1.85, 2.01 and 1.07 s.
- A fold of an axis's readings adds each reading in place, and the tiles of
  the supertoken grain are folded across the cores from 131,072 tokens, on
  every axis that reads at that grain. Over logs `trex stress --grain super`
  takes about 0.22 s against 0.42 s.
- Each caller of the spectral field makes only the readings it reads, the
  texture or the change points, where every reading was made for each. Over
  code, logs and prose `trex spectral --classify` takes about 1.32, 1.42 and
  1.73 s against 2.88, 2.52 and 3.64 s.
- The lines of an input are read as records across the cores. Over code,
  logs and prose `trex orbit --fields` takes about 0.33, 0.47 and 0.13 s
  against 0.99, 1.41 and 0.84 s.
- The observation field of a stream of symbols, as `trex observe --grain
  token` reads it, is filled across the cores from 262,144 symbols, each leaf
  a window of frames at the least. Over logs it takes about 0.25 s against
  0.33 s.
- The seam field of a stream of symbols, as `trex seam --grain token` reads
  it, is read across the cores from 65,536 symbols, in runs of 16,384. Over
  code, logs and prose it takes about 0.68, 0.35 and 0.40 s against 1.59,
  1.62 and 1.68 s.
- The copies of an input of 256 KB or more, as `trex redundancy` reads them,
  are found across the cores: the keys of the suffix sort, kept sorted across
  the cores, its parts, and the greedy parse in runs of 8,192 bytes, each core
  taking one run of the copies' lengths. The copies are the same. Over code,
  logs and prose `trex redundancy` takes about 0.78, 0.74 and 0.42 s against
  2.98, 2.42 and 3.69 s.
- `trex redundancy --surprisal` reads the costs of an input of 256 KB or more
  from its counts across the cores. Over code, logs and prose it takes about
  0.91, 0.66 and 0.50 s against 3.29, 2.65 and 3.87 s.
- `trex clock` reads a log's stamps in runs of lines across the cores where
  reading them whole is modelled to take as long as one run and the start of
  the pool or longer, at 0.3 microseconds a line and 5.3 nanoseconds a byte:
  prose from about 300 KB and a log of short lines from about 200 KB. Built for
  the machine it runs on, over a 16 MB log of stamped lines it takes about
  70 ms against 269 ms.
- `trex memory` reads its parts across the cores: the shuffle's draws from
  131,072 units, the fluctuation in chunks of 65,536 values from 262,144, the
  information from 262,144 units, and the token units in runs of 4,096 tokens
  from 32,768. Over code, logs and prose it takes about 0.28, 0.29 and 0.40 s
  against 0.62, 0.77 and 0.62 s.
- A scan, a rules run or an edit of one file runs on the thread that asked for
  it, and starts no pool of workers for it: the pool was started before the
  count of files was looked at. Work that the one file shares out across the
  cores starts the pool as it did. Over 256 KB to 16 MB of code, logs and
  prose, `trex scan`, `trex grep` and `trex rewrite` read within the spread,
  `trex grep` over 16 MB of prose in a retake of thirty-one rounds.
  (The times in this entry and the twelve
  after it are medians over eleven rounds against the build before them, with
  a copy of that build timed beside it, on the inputs they name, in the release
  build for any machine unless they say otherwise. A time within the spread of
  that build timed against itself is named as that, with no figure.)
- The work trex shares across the cores in a few long pieces says about what a
  piece takes: a command's files, grep's pieces of a large buffer, the
  supertokens' pieces, detection's line blocks, the byte routes' chunks, the
  rolling context's chunks, the leaves of a search for many literals, the
  blocks of bzip2 and xz, a scan's token readings and its regions' lex, the
  stress, seam, magnitude, flow and observation fields' runs, the observation
  field's runs of symbols, detection's blocks of byte counts, gravity's
  readings, the runs of a count-by, the blocks ahead of a tail, the lean's
  runs and a CRC's pieces. Told nothing, the scheduler ran the first piece
  alone to find what one takes, so a dispatch of a piece for each core took
  the time of two pieces in place of one. Every piece now starts at once, and
  a dispatch whose pieces come to little runs on the calling thread with no
  pool started. Over 16 MB of code, logs and prose `trex tokens --super` takes
  about 1.20, 2.29 and 1.02 s against 3.12, 5.50 and 1.85 s, and `trex seam`
  0.49, 0.42 and 0.36 s against 1.57, 1.59 and 1.72 s.
- Detection reads a text's lines in blocks of an eighth of a core's share of
  them, 256 lines at the least and 4,096 at the most. A block was 4,096 lines,
  so a text of 256 KB, some 7,000 lines, was read by two cores however many
  there were. A text of no more than 4,096 lines is read on one core, as it
  was. Built for the machine it runs on, `trex detect` over a folder of eight
  256 KB texts takes about 0.24 s against 0.39 s; the build for any machine
  reads within the spread.
- Detection prices a text's base64 runs with less memory and finds their
  places in one pass. The model a run is read against kept a row of 256
  counts, 1 KB, for each three-byte context it counted, and a run of random
  base64 has about as many such contexts as characters: a 275 KB bundle of
  certificates has 4,052 runs. The counts after a context are now kept in
  place for up to four bytes, and in a row once a fifth is seen. Past sixteen
  runs, every run's places are found in one pass over the text by their first
  sixteen bytes, where each run was searched for by itself. Every price is the
  same number to the bit. `trex detect` over that bundle takes about 0.54 s
  against 2.18 s, and over a 216 KB file of certificates 0.55 s against 1.64 s.
- Detection looks for a PRONOM sequence that is anchored anywhere or at the
  end by its first literal of four bytes or more near its start. Such a
  sequence was tried at every place its first literal occurs, and twenty
  signatures, DXF's, open with the one byte 0, so each 0 of an input was tried
  twenty times: 111,892 tries in the corpus's 8.5 MB Hadoop log, 176,052 in 4
  MB of code and 18.3 million in a 125.6 MB csv. A sequence anchored at the
  end whose gaps are all bounded is looked for in the bytes it can take before
  the end, and a signature whose sequence at the start opens with literal bytes
  is read only where the input opens with them. What a reading names is what it
  named, checked against every place tried over every skeleton of the corpus.
  `trex detect` over the Hadoop log takes about 0.61 s against 9.06 s, over the
  4 MB of code 0.28 s against 1.03 s, and over the csv, three rounds, about
  8.9 s against 270 s.
- The spectral field passes over the rest of a fill once its readings repeat.
  In a run of bytes that repeats every eight bytes or fewer, as a run of one
  byte, one two-byte sample or one three-byte pixel does, the walk's steps
  settle into steps that repeat with it; the steps from where the walk carries
  the same bits again a whole number of periods later are written from the
  ones kept, up to the run's end. The field is the one a walk of every byte
  makes, bit for bit. `trex spectral` over a 6.2 MB DICOM image takes about
  0.32 s against 0.71 s; over an STL mesh, a JPEG, a gzipped tar and a csv of
  numbers it reads within the spread.
- The spectral field of an input of 512 KiB or more is walked in runs across
  the cores. A run begins some bytes before its own from a guess of what the
  walk carries there, and by its own first byte carries what those bytes
  left, whatever it began from; a run whose guess did not meet the run before
  it is walked again from there. The field is the one walk's, bit for bit.
  `trex spectral` over 4 MB of prose and of code takes about 0.32 and 0.26 s
  against 0.75 and 0.59 s; over 4 MB of a log it reads within the spread.
- The spectral walk keeps a band at rest aside until a byte adds to its
  class. A band whose class is not read for some hundreds of bytes decays to a
  float so small that its factor rounds back to it, and the walk multiplied
  that float at every byte, which takes many times a normal float's multiply;
  some band is at rest over most bytes of prose, code, logs and tables. The
  field is the same bits. Over 256 KB of code, logs and prose, below the size
  the walk is cut in runs from, `trex spectral` reads within the spread; over
  16 MB of each, with the runs, it takes about 0.34, 0.23 and 0.72 s against
  1.09, 0.83 and 1.26 s.
- `trex relation --references` and the references field a lattice keeps read
  a long input's self-references across the cores: its runs of digits in
  leaves of its bytes, the bytes a claim can match at in leaves of blocks, and
  each run's link and claims in leaves of runs. They were read on one core, the
  runs of digits a byte at a time. Over 1 MB of code and of a log `trex
  relation --references` takes about 95 and 90 ms against 0.55 and 0.45 s, and
  over 4 MB of each 0.13 and 0.17 s against 2.20 and 1.84 s; over 1 MB of data
  it reads within the spread.
- Detection weighs a text decoded from UTF-16 by readings made across the
  cores: the stress, echo, observation, seam and flow fields, the seam's lex,
  and a fold of every token for each axis, which were each made in one walk.
  Every reading is the bits one walk gives. `trex detect` over 4 MB of prose
  written as UTF-16, 8.3 MB, takes about 0.37 s against 1.22 s; over 1 MB of
  it the time reads within the spread.
- The JSON and csv cuts write their values in runs of 2,048 across the cores,
  where both counted and wrote every value on one core. Where both stores are
  in memory each run is written by the core that takes it straight into its
  part of the stores, so nothing is copied. With the cuts' stretches of the
  entry after this one, `trex tokens` over a 3.5 MB csv takes about 0.53 s
  against 0.76 s, and built for the machine it runs on, over a 3.0 MB csv, 0.67
  s against 0.97 s; over a 5.2 MB JSON file and a 1.4 MB csv it reads within
  the spread.
- The JSON and csv cuts place a string's or a field's tokens a stretch at a
  time, a run of bytes taken as they are or one escape, where a literal was
  read a character at a time and its text checked as UTF-8 three more times.
  A text is escaped for a listing by the runs between the characters escaped,
  and a unit's line is written in one buffer. Its times are read with the
  cuts' runs, in the entry before this one.
- `trex tokens` writes its listing a batch of chunks of 1,024 tokens at a time
  across the cores, four chunks a core, and prints the chunks in order, where
  every line was made on one core. A listing of under 16,384 tokens is written
  on the calling thread, a chunk at a time. Over 16 MB of code, logs and prose
  it takes about 1.21, 2.43 and 1.11 s against 3.20, 3.55 and 2.15 s; at 256
  KB and 1 MB it reads within the spread.
- `trex detect` and `Get-TrexDetection` list a container the walk opens as
  itself and then as each of its members: an archive, an executable, a
  database, a media file, an animated image, a TIFF of several directories or
  a GLB file prints its own lines, as `--no-open` gives them, before its
  members' lines. A media file of one stream, which detected as that stream
  alone with no member path, prints its own lines and then the stream's,
  named as its member. A container none of whose members prints a line, an
  archive of only links, directories or sparse files, or of no entries,
  printed nothing at all: `trex detect` over Go's test archive
  `gnu-multi-hdrs.tar`, which holds one symbolic link, now names it.
- After a scan keeps the significant parts of an input's lex, a reading that
  asks for the lex has it made from those parts, with no second lex: every
  token, which the set engine, the split and most axes read, and the
  significant tokens, which the magnitude, stress, flow and shape fields read.
  The parts of a lex made across the cores are made into tokens across the
  cores. The significant tokens are made with no stream of every token beside
  them, so a scan and those four fields keep 18.8 times 4 MB of prose where
  they kept 24.3. Over about 50 KB and 1, 4 and 16 MB of prose, code, data,
  logs and wiki, every token took 0.30 to 0.76 of the time of the second lex
  on a release-layout build and 0.22 to 0.91 on a native one, and the
  significant tokens 0.19 to 0.45 and 0.15 to 0.36 of the time of lexing every
  token and taking the significant ones out.
- The plain-slice cache, the lens readings an input's lattice keeps, and the
  answers the set engine holds between its scans take no lock, so threads
  that scan plain bytes, read through a lens or sweep at once never wait on
  one another. The cache's noted buffers are a table of slots each read and
  changed by one compare-and-swap, the lens readings' cells a list that only
  grows, and the held answers a box moved whole by one atomic swap; what each
  keeps and lets go is as before. Timed against the code before in 101
  rounds on a release-layout build and a native one, beside a second run of
  the code before, no row read past that second run's spread.
- The `jpeg` lens, and the JPEG frames of a DICOM file, read a sequential
  scan whose header writes a spectral range or a successive approximation
  other than T.81 fixes for the process, Ss 0, Se 63, Ah and Al 0, as the
  process fixes them, every coefficient of each block, as libjpeg-turbo
  reads it after its warning; such a file was refused. The owner chose
  this reading over the refusal, built and measured: pydicom's
  JPEG-lossy.dcm, whose scan writes Se 0, decodes to libjpeg-turbo's values,
  and every JPEG of the corpus still decodes as its oracle does.
- The first match of a quoted word followed by more atoms looks for a quote
  once. Such a search reads the lines around each place the word occurs, and
  declines at the first place with a quote byte before it; it looked at the
  bytes between one place and the next a byte at a time. It now finds the
  first quote byte of either kind in one pass over the bytes not yet looked
  at, and reads on past the place it is asked about by as much as it has
  read, at most 4 KiB, so a first place that matches costs no byte past it.
  On a one-unit build made as the release is made, over 101 rounds, the
  first match of a rare or a month word over seven of Loghub's 2,000-line
  logs takes 0.07 to 0.28 of the time it took, and 0.11 to 0.39 on a build
  for the host's own processor; a common word over the campaign log files of
  1 and 4 MB takes 1.02 of it, and 0.98 to 0.99 on the host's build. By the
  middle row of each kind of word it takes 0.93 to 1.00. Nine rows of 3 to
  69 us take 1.02 to 1.06; three of them search for a word the input does
  not hold, which never reaches the quote search.
- An input that keeps its magnitude, stress, flow and shape fields keeps one
  list of its significant tokens, which the four answer for a byte with, in
  place of a copy of every token's span in each field: 48 bytes a significant
  token less with all four kept, and as much as before with one. Through the
  script of `examples/what_an_input_keeps.rs`, two scans, a table, ten lines,
  the seven axes that keep a field and detection, an input of the 4 MB heads
  of prose, logs, code, data and wiki text keeps 55.99 to 71.26 times its
  text where it kept 60.00 to 85.27. Every field reads the same, frame for
  frame, and every surface prints what it printed. Timed as the commands
  over 4 MB of prose and of logs on a machine loaded by other builds, where
  a build timed against itself read 0.38 to 10.55 times its own time from
  round to round, the four read as before within that noise but for flow
  over prose, which leaned slower: 1.241 times the earlier build's time over
  21 rounds of the shipped build against 1.019 for the copy, 1.190 against
  1.116 built for this machine, and 0.998 at 256 codegen units, its fastest
  call 46.6 ms against 51.8.
- A scan through an input that keeps the whole lex it read keeps the lexer's
  own buffers, taken with no copy made, and the memory limit counts the
  memory those buffers take. A copy into buffers of the keep's own is gone.
  Over the 16 MB input the router test builds, a first scan that kept its lex
  took 1.28 to 1.39 times as long as a plain scan that keeps nothing, the
  median over 16 patterns in four runs; it now reads at the plain scan's time
  within the noise in 62 of 64 rows, and two and four scans through the input
  read as fast as before or faster. The kept significant parts are the
  lexer's buffers at the capacity it reserved: 96.0 MB counted for 45.7 MB of
  tokens, where the copy took and counted 45.7 MB. When the input lets the
  lex go, its buffers go back to the thread that lets them go, so that
  thread's next lex writes into pages it has written before, and the count of
  the kept tokens' significant ones, which the chunk route's prices read, is
  made by the first scan that reads it rather than when the lex is kept. A
  first scan of a set-engine pattern through a new input, `(\W \N \W)~1` or
  `\W:a \W:b \W:c \W:d =a`, reads at 0.83 to 0.94 of its time before over
  4 MB of prose, code, logs, data and wiki text, the median of two pairs on
  the judged build, where a plain scan of the bytes had been faster in each
  round in 19 of those 20 runs; with the lex kept the same rows read at 0.94
  to 1.05 of their time before, inside the runs' own spread.
- The set engine holds its answers for each start on the thread between its
  scans and writes the next scan's answers over them, where it made them anew
  on every scan, sixteen bytes a token of fresh pages each time. The memory
  limit counts the held answers like a kept reading and gives them back when
  it needs room, by when a scan last held them, and a scan that finds them
  given back makes them anew. Over the 16 MB input the router test builds,
  scans through the set engine read at 0.71 to 0.91 of their time before in
  the rows faster than the noise, 7 of 18 judged and 5 of 18 native, no row
  slower, with about 29,660 fewer page faults a scan. The answers held after
  a scan of that input take 115.6 MB.
- The sums the axes read are exact: each is held in integers, so it is the same
  in any order its values are added in, and a lattice can keep one for each
  2 KB chunk and join any run of them. `total_energy`, which `trex magnitude`
  prints, is the exact sum of the squared magnitudes: 124000976.0 over 16 MB of
  code, where adding them in order gave 123474192.0, and on each of ten corpus
  files of 1 and 16 MB it moves in the first decimal or further. `trex
  spectral`'s mean entropy and each region's entropy and novelty in its texture
  timeline are the means of their exact sums: over those ten files 67 of 75,753
  regions print another `H` or `nov` in the second decimal, and no region,
  texture or mean entropy moves. The UTF-16 reading gives the verdict it gave on
  all 52,858 rows of `measure_utf16 --encode --verdict` over the corpus.
  `yaml::RANGE` holds the least and greatest of the exact readings, and nine of
  its bounds moved in the seventh significant digit.
- `trex context` and the relative `magnitude` predicates read the means and the
  spreads of exact sums, the squares among them, so a spread is zero exactly
  where a context's values are equal. Over whole `context --field` outputs of 1 MB
  of code, prose, data, logs and wiki text, a reading moves in its last printed
  digit or a zero changes sign, and magnitude's spread moves furthest, from up to
  0.15 to 0.00 where a key's values are equal: on the echo fold 4,628 lines of code
  move, 11,188 of prose and 55,076 of logs, of about a million each, and on the
  window fold 782 of code and 23 of prose, of about two million.
- A relative predicate's matches move where a token's value equals its threshold
  or a context holds equal values. An `f32` sum rounded a mean of equal values to either
  side of them, so a token could fail to reach the mean of its own earlier
  occurrences, and it rounded a spread of equal values above zero, so a sigma form
  matched where a context of equal values matches nothing. Forms at a positive
  offset in orders do not move, and on these files neither do `\N{>+2s}`,
  `\N{<-1s}`, the other `\N` window and regime forms, or the `\F` and anchor forms
  compared. The same forms move over every other size compared. In matches, before
  and now, over 4 MB of code, 4 MB of data, 1 MB of prose and 1 MB of logs:
  - `\N{>+0:echo}`: 41,548 to 49,712; 6,344 to 6,527; 2,210 to 2,894; 51,196 to
    70,951. `\N{<+0:echo}`: 38,988 to 49,712; 6,264 to 6,527; 2,289 to 2,894; 44,964
    to 70,951. `\M{>+0:echo}`: 351,021 to 409,358; 106,924 to 131,616; 125,691 to
    139,707; 78,661 to 141,760.
  - To no match, each a context of equal values: `\N{>+0s:echo}` from 10,552, 330,
    713 and 20,927; `\N{<+0s:echo}` from 2,656, 110, 177 and 2,146; `\N{<+1s:echo}`
    from 11,696, 372, 760 and 23,008; `\M{>+0s:echo}` from 92,578, 36,457, 29,210
    and 41,360.
  - Over 1 MB of logs, whose columns hold equal values: `\N{>+0:phase}` 56,899 to
    72,457, `\N{<+0:phase}` 61,151 to 70,495, `\N{>+0s:phase}` 31,997 to 23,917,
    `\N{<+1s:phase}` 43,100 to 34,224, `\M{<+1s:phase}` 66,574 to 34,224.
  - Over 4 MB of code: `\W:k"="\N{>+0:k}` 670 to 671, `\W:k"="\N{>+1s:k}` 139 to
    141, `\W:k"="\N{<+1s:k}` 1,944 to 1,943, `\M{>+1s}` 183,053 to 183,055 with 13
    new and 11 gone, `\M{>+0:regime}` 367,249 to 367,252, `\M{<+1s:phase}` 853,535 to
    853,538. Over 4 MB of data `\M{>+1s}` goes from 74,843 to 74,926 and
    `\M{<+1s:phase}` from 300,516 to 300,519. Over 1 MB of wiki text
    `\W:k"="\N{>+0s:k}` goes from 47 to 50, `\W:k"="\N{>+1s:k}` from 10 to 11, and
    `\W:k"="\N{<+1s:k}` from 89 to 95.
- A scan's relative `magnitude` predicates fold magnitude alone, 20 bytes a token
  where a fold of every axis takes 140, and match what they matched: over the whole
  outputs of every relative form and every axis atom a sum reaches, on 4 MB of code
  and data and 1 MB of prose, logs and wiki text, no line moves, nor in
  `trex context`. On the Zen3 box (Ryzen 7 5700G, 5 rounds) over 16 MB of code and
  of data, the window and relation forms run in 0.30 to 0.65 of the time they took
  before the exact sums and hold 0.18 to 0.35 of the memory at their peak, where that
  binary against itself read 0.96 to 1.17. `trex context` still folds every axis:
  over 4 MB of code and of prose it reads 0.74 and 0.70 of the time before the exact
  sums, level with the tree before this change at 0.74 and 0.69 over 21 rounds, and
  0.97 to 0.98 of that tree on PC2.
- A scan of a pattern that opens with an open run of one token kind reads each
  run once instead of once for every token in it. Where the run is greedy and
  what follows it is a fixed sequence of kinds that does not open with the run's
  kind, or nothing, as in `\W+ \N`, `\W{2,} \N` and `\W+`, the scan needs no
  engine: it tests each run once. Through an input whose tokens average at least
  three for every two runs of one kind, as prose and wiki text do, the scan keeps
  those runs with the lex and walks them; every other scan walks the kinds a token
  at a time. Any other pattern that opens with an open run of one kind, where
  what follows cannot begin with that kind, as in `\W+? \N`, `\W* \N` and
  `\W+ (\N | \P)`, makes one attempt a run instead of one a token wherever its
  runs hold more than one token on average. Matches do not move: on 1 MB of prose
  and 16 MB each of prose, code, wiki text, logs and data, ten such patterns find
  by every route what the scan on one thread finds. On PC2 (Ryzen 9 7900X, 11
  rounds, other builds running), `\W+ \N` over 16 MB of prose takes 2.3 ms through
  an input that keeps its lex, where it took 38.4, and 21 ms over the bytes, where
  it took 57; over 16 MB of logs, 2.7 ms where it took 16.1. The other patterns
  take 0.28 to 0.51 of their time over prose and wiki text, 0.74 to 0.92 over code
  and data, and the same time over logs, whose runs hold one token.
- `trex flow --grain super` reads each unit's mean magnitude from an exact sum, the
  profile's mean, so a slope on the steady band's edge can fall the other way, and a
  unit's direction and momentum and the reversals with it move: 17,322 reversals to
  17,320 over 1 MB of code, 13,023 to 13,007 over 1 MB of data, 64,112 to 64,108 over
  4 MB of code and 31,830 to 31,738 over 4 MB of data. Each direction that moved has
  a slope within 7e-9 of the band's edge. `--analytic` at this grain moves its
  amplitude, phase and frequency, mostly in the last printed digit and up to 0.04: 22
  lines of 24,502 over 1 MB of prose and 2,133 of 47,214 over 1 MB of logs, where a
  phase on either side of the wrap also reads as a move of 6.28. The token grain does
  not move.
- UTF-16 input is decoded as a lattice reading: its code units are cut into 2 KB
  chunks read across the cores and joined, a surrogate pair cut at a chunk's edge
  settled by the join, and the rules that tell UTF-16 text with no byte order mark
  from binary (an even length, no surrogate without a partner, no control
  character beyond tab, line feed and carriage return, a letter, script coherence)
  are read from that same pass, where the decode read the whole input strictly
  in both byte orders and then once more. The parity of the zero bytes names the
  byte order tried first, and the other is tried only where the first refuses,
  which picks the order the two-order rule picked; a text behind a mark is weighed
  as far as it decodes, as before. The text is the same byte for byte. Over 24 MB
  of UTF-16 prose on 24 threads, `encoding::read_as` took 24 ms where it took 111,
  and 16 behind a mark where it took 42.
- The supertokens of a token stream of three pieces of 16,384 tokens or more
  are read across the cores. The tokens are cut into pieces of about that many
  where no unit is open, after a line end, a `;` or a paired bracket. A stream
  of two pieces read across the cores took 1.04 of one thread's time, three
  0.89, so a shorter stream is read on one thread. Each piece is read on its own core, and the
  pieces' units are placed end to end with the bracket depth each piece starts
  at, so the units are the ones read on one thread. Every lens cut, token
  listing and axis that reads units reads them this way. Over the 4.14 million
  tokens of 16 MB of prose on 24 threads, the units took 2.6 ms where they took
  13.5; the `standard` lens over those 16 MB took 29 ms where it took 37, and
  the `text` lens over the 24 MB of UTF-16 they were decoded from 59 where it
  took 67, 45 behind a byte order mark where it took 57.
- A bzip2 file of two blocks or more has its blocks decoded across the cores.
  A block carries its own Huffman tables, its own transform and its own
  CRC-32, and opens with a 48-bit magic, so the file is searched across the
  cores for that magic at every bit and each block is read ahead from it.
  The streams are then read in order, and each block is taken from those
  reads where it starts at the bit the block before it ended and its
  transform fits the block size its stream's header names. A magic that is
  only bits inside a block is read ahead and never taken, and a block not
  taken is read in its turn, so the bytes, the map back and the first error
  are the ones read block after block. A file of many one-block streams, as
  pbzip2 writes them, splits the same way. Over 16 MB of prose in 19 blocks
  of 900,000 bytes on 24 threads, with both reads in one process and their
  order rotated each round, the decode took 72 ms where block after block
  took 386, a median of 5.1 times faster over 15 rounds (4.6 to 6.3), while
  other work held a median of 3.4 cores. The `bzip2` lens over that file now
  takes 101 ms.
- An xz file whose streams hold two blocks or more has its blocks decoded
  across the cores. Each block starts its LZMA2 dictionary afresh and holds
  its own check, and each stream's index lists its blocks' sizes, so the
  blocks are placed by walking back from the end of the file, footer to
  index to stream header, without decoding one. Every block is read ahead
  across the cores, then the streams are read in order, each block taken
  from those reads where it starts at the byte the block before it ended,
  under the check its stream's header names. The walk reads no size from a
  block's header, so the blocks `xz -T` writes split, and so do those xz
  writes on one thread with `--block-size`, whose headers leave the sizes
  out. Over 16 MB of prose in 16 blocks of 1 MiB on 24 threads, timed the
  same way, the decode took 44 ms where block after block took 208, a median
  of 4.7 times faster (4.5 to 5.1), and 45 ms where it took 209 with the
  sizes left out of the headers, 4.6 times faster (2.2 to 5.4), while other
  work held a median of 3.9 and 4.5 cores. The `xz` lens over the first file
  now takes 77 ms. A file of one block takes the time it took before: the
  two reads' ratio has a median of 0.99 (0.95 to 1.10).
- The CRC a decoder checks what it decoded against is read in pieces of
  256 KB across the cores and the pieces' CRCs joined, where the bytes hold
  four pieces or more: a gzip, ZIP or lzip member's CRC-32, a 7z stream's,
  and an xz block's CRC-32 or CRC-64. Each piece's CRC is moved past the
  bytes after it, by multiplying it by x to the power of eight times their
  count modulo the CRC's polynomial, and the next piece's is added, which
  gives the CRC of the whole. Over 16 MB of prose on 24 threads, read round
  by round against a copy of the bytes, the CRC-32 took 0.51 ms where one
  thread took 5.77, and the CRC-64 2.18 where it took 25.87, a median of 12.1
  times faster (10.6 to 13.3). Two pieces took the time one thread took and
  four 0.61 of it, so fewer than four are read on one thread. An xz file of
  one block over those 16 MB decodes in 158 ms where it took 185, a median of
  0.85 of the time over 9 rounds against the build before (0.81 to 0.90),
  where a second copy of that build ran at 1.01 of it; in 16 blocks, each
  block's check read in pieces inside the blocks' own split, in 42 ms where
  it took 44, 0.94 of the time (0.90 to 0.98).
- The CRC-64 of xz and the CRC-32 of bzip2 read eight bytes a step through
  eight tables, as gzip's CRC-32 already did, where they read one. Built as it
  ships, in one codegen unit, over the same 16 MB, the CRC-64 took 5.9 ms
  where it took 26.0, a median of 4.4 times faster (4.3 to 4.6), and bzip2's
  CRC-32 6.0 where it took 29.0, 4.9 times faster (4.6 to 5.0); read in
  pieces across the cores, the CRC-64 takes 0.70 ms. bzip2 checks every block
  with its CRC-32, so the decode over those 16 MB in 19 blocks took 312 ms
  where it took 341 block after block, a median of 0.92 of the time over 9
  rounds against the build before (0.90 to 0.95), and 60 where it took 66
  read ahead across the cores, 0.90 of it (0.86 to 1.02), where a second copy
  of the build before ran at 1.00 and 0.97. The test profile's build, in 256
  codegen units, gave 0.94 and 0.94.
- A bzip2 block's symbols are read through a table of each Huffman code's
  first ten bits, so a code of ten bits or fewer is found by one look-up
  where it was read a bit at a time, and a move to the front of the list
  from its first 16 places shifts those places as one word where it called
  memmove each time. Every refusal names the bit it named before. Built as it
  ships, over 16 MB of prose in 19 blocks, the decode took 235 ms where it
  took 309 block after block, a median of 0.76 of the time over 9 rounds
  against the build before (0.75 to 0.79), and 48 where it took 58 read ahead
  across the cores, 0.81 of it (0.77 to 0.88), where a second copy of the
  build before ran at 0.99 and 0.98. The test profile's build gave 0.80 and
  0.88.
- The LZMA decoder that reads xz, lzip, 7z and LZMA files calls its range
  decoder's steps for each bit inline, where each bit went through a call.
  Built as it ships, an xz file of one block over 16 MB of prose decodes in
  135 ms where it took 164, a median of 0.82 of the time over 9 rounds
  against the build before (0.80 to 0.85), and in 16 blocks read ahead
  across the cores in 38 ms where it took 44, 0.86 of it (0.68 to 0.94), where
  a second copy of the build before ran at 1.00 and 1.02. The test profile's
  build gave 0.88 and 0.87.
- The LZMA2 decoder, used for xz files and for LZMA2 inside 7z archives,
  now makes room for a block's output before decoding it. Each chunk of a
  block states its size in its header, so the decoder adds the sizes up
  first and reserves that much where the free memory holds it; before, the
  output grew by doubling as it was made. Sizes the chunks state falsely
  are reserved before the decode fails, up to 256 bytes for each byte the
  chunks take, and room for the map back is an entry for each of those
  bytes, whatever follows the block in its file. An xz block of 1 MB whose
  chunks state 1 GiB is refused in a process that commits 261 MiB more
  than one that reads no file. A block whose header disagrees with its
  chunks' sizes is refused before any of its data is decoded, with the same
  message as before. Built as it ships, an xz file of one block over 16 MB
  of prose decodes in 122 ms where it took 129, a median of 0.95 of the
  time over 9 rounds against the build before (0.92 to 0.96), and in 16
  blocks read ahead across the cores in 34 ms where it took 36, 0.96 of the
  time (0.92 to 0.99), where a second copy of the build before ran at 1.00
  and 0.99. The test profile's build gave 0.96 and 0.97.
- A bzip2 block decoded on one core is faster. Undoing its transform now
  follows two chains at once, one from each end of the block, instead of
  one, and the runs it writes out are found eight bytes at a time. This is
  the path for a file of one block and for blocks read one after another;
  blocks read ahead across the cores still follow one chain, which measured
  faster there. Every block, a damaged one too, makes the same bytes as
  before. Built as it ships, in one codegen unit, 16 MB of prose decodes
  block after block in 228 ms where it took 268, a median of 0.86 of the
  time over 15 rounds (0.64 to 1.14), where a second copy of the build
  before ran at 1.03; read ahead across the cores, its time is unchanged.
  The test profile's build gave 0.84.
- A Zstandard stream decodes in less time. Each read of a sequence's bits
  now refills the bit reader with one load of eight bytes, where it loaded a
  byte a step. The literals' Huffman codes still refill a byte at a time: one
  load there joins the path from one code's length to the next, and measured
  1.06 to 1.15 of the time on files that are mostly literals. The bytes, the
  map back and every refusal are the same. Built as it ships, in one codegen
  unit for the baseline x86-64 CPU, against the build before, over 31
  rounds, or 101 where a row read near level: 16 MB of prose packed at level
  3 decodes in 74.7 ms where it took 77.8, a median of 0.950 of the time;
  prose, code, wiki text, a log and data at levels 3 and 19, random DNA
  letters at level 3 and files of many small frames take 0.868 to 0.977, and
  random hex letters at level 3 0.974. Random hex and DNA letters at level
  19, which are nearly all literals, take 1.008 and 1.003, where a second
  copy of the build before read 0.990 and 1.005. Built for this machine's
  own CPU, the one-unit build gave 0.870 to 1.004 and the test profile's
  build 0.871 to 1.011.
- A Zstandard stream decodes in less time. Each state of the code that a
  sequence's literals length, match length or offset is read with is now one
  record: the value its symbol starts from, how many more bits the value
  takes, where the next state starts and how many bits pick it. Before, a
  sequence read its symbol, its bit count and its next state from three
  tables and then looked up the symbol's value. A field whose block repeats
  one symbol is a code of one state that takes no bits. The bytes, the map
  back and every refusal are the same. Built as it ships, in one codegen
  unit for the baseline x86-64 CPU, against the build before, over 31
  rounds: 16 MB of prose packed at level 3 decodes in 101.5 ms where it took
  107.0, a median of 0.949 of the time; prose, code, wiki text, a log and
  data at levels 3 and 19, random hex and DNA letters at level 3, and files
  of many small frames take 0.897 to 0.991. Over 101 rounds random hex and
  DNA letters at level 19, which are nearly all literals, take 1.015 and
  1.010, where a second copy of the build before read 1.012 and 1.005. A log
  packed as frames of 4,096 bytes takes more time under this change alone,
  1.051 and 1.070 of it at levels 3 and 19 over 101 rounds, where a second
  copy of one build read 1.002 and 1.008; with the changes that follow it in
  this list, the same file decodes in 0.715 and 0.739 of the time it took
  before the first of this list's changes to the Zstandard decoder. Each of
  its small blocks builds its codes anew, and a code of one record a state
  is more to build than the three tables were.
  Built for this machine's own CPU, the one-unit build gave 0.889 to 0.998
  and the test profile's build 0.895 to 1.008.
- A Zstandard stream decodes in less time. A sequence's three values and
  the three states after them are now read under one load of the bit reader,
  with no check between them, while sixteen bytes or more of the block's
  sequence bits are still to load. The last few sequences of a block are
  read as before, each read checked. Before, each of a sequence's six reads
  refilled the reader and checked that the stream held its bits. The bytes,
  the map back and every refusal are the same: a stream that ends inside a
  sequence is refused with the same words at the same sequence. Built as it
  ships, in one codegen unit for the baseline x86-64 CPU, against the build
  before, over 31 rounds: 16 MB of prose packed at level 3 decodes in 83.8
  ms where it took 107.5, a median of 0.790 of the time; prose, code, wiki
  text, a log and data at levels 3 and 19, random hex and DNA letters at
  level 3, and files of many small frames take 0.717 to 0.894. Over 101
  rounds random hex and DNA letters at level 19, which are nearly all
  literals, take 0.984 and 0.987, where a second copy of the build before
  read 0.980 and 0.978. Built for this machine's own CPU, the one-unit build
  gave 0.678 to 0.995 and the test profile's build 0.706 to 0.972.
- A Zstandard stream decodes in less time. A match is now copied sixteen
  bytes a step where its source starts sixteen bytes back or more, eight a
  step from eight to fifteen back, as one byte repeated from one back, and
  in steps that double from two to seven back. Before, every match was
  copied a byte at a time. The bytes, the map back and every refusal are the
  same. Built as it ships, in one codegen unit for the baseline x86-64 CPU,
  against the build before, over 31 rounds: 16 MB of prose packed at level 3
  decodes in 58.5 ms where it took 72.8, a median of 0.793 of the time;
  prose, code, wiki text, a log and data at levels 3 and 19, random DNA
  letters at level 3, and files of many small frames take 0.727 to 0.911.
  Over 101 rounds random hex letters at level 3 take 0.987, and random hex
  and DNA letters at level 19, which are nearly all literals, 1.003 and
  0.993, where a second copy of the build before read 0.991, 1.004 and
  0.990. Built for this machine's own CPU, the one-unit build gave 0.736 to
  1.030, its two highest rows 1.024 and 1.030 where a second copy read 0.970
  and 1.019, and the test profile's build 0.619 to 0.960.
- A Zstandard stream decodes in less time. A block's literals are now read
  through one table that the next twelve bits of the stream index, four
  codes for each load of eight bytes, and the four streams of a literals
  section are read side by side. The last bytes of each stream are read one
  code at a time, each read checked, as every code was before. The literals
  are made in a buffer kept from block to block, and literals stored as they
  are, are read from the block's own bytes. The bytes, the map back and
  every refusal are the same. Built as it ships, in one codegen unit for the
  baseline x86-64 CPU, against the build before, over 31 rounds: 16 MB of
  random hex letters packed at level 19, which are nearly all literals,
  decode in 27.8 ms where they took 48.4, a median of 0.582 of the time, and
  random DNA letters at level 19 in 0.630; random hex letters at level 3
  take 0.764; code, wiki text, a log and data at levels 3 and 19 and files
  of many small frames take 0.858 to 0.959. Over 101 rounds prose takes
  0.973 at level 3 and 0.958 at level 19 and random DNA letters at level 3
  0.987, where a second copy of the build before read 1.016, 0.991 and
  1.033. Built for this machine's own CPU, the one-unit build gave 0.510 to
  1.068 over 31 rounds, and over 101 rounds 0.937 to 1.023 on the six rows
  nearest level, where a second copy read 0.975 to 1.022.
- A Zstandard stream decodes in less time where a match repeats what it
  appends. A match longer than the distance it starts behind is now copied
  in steps that double, each a plain copy of bytes already in place, at
  every distance. Before, such a match from eight bytes back or more went
  eight or sixteen bytes a step, each step reading bytes the step before had
  just written. A match no longer than its distance, and one of sixteen
  bytes or fewer from eight to fifteen back, is copied in fixed steps as
  before. The bytes, the map back and every refusal are the same. Built as
  it ships, in one codegen unit for the baseline x86-64 CPU, against the
  build before: 4 MiB of runs of a pattern 8 to 15 bytes long, each run 64
  to 4,096 bytes, decode in 0.422 and 0.384 of the time at levels 3 and 19,
  and runs of a pattern 16 to 63 bytes long in 0.719 and 0.721. Runs of a
  pattern 2 to 7 bytes long, which were copied this way already, read 0.952
  and 1.039 over 101 rounds, where a second copy of the build before read
  1.001 and 0.973, and short runs 0.995 and 0.993, where two copies read
  0.992 to 1.029. Prose, code, wiki text, a log, data, random hex and DNA
  letters at levels 3 and 19 and files of many small frames take 0.977 to
  1.015 over 101 rounds, where a second copy read 0.981 to 1.032. Built for
  this machine's own CPU, the one-unit build gave 0.382 and 0.400 and 0.696
  and 0.698 on those runs, and 0.942 to 1.063 on the files, where a second
  copy read 0.924 to 1.085.
- A brotli stream decodes in less time. Its bits are now read through a
  64-bit buffer filled eight bytes at a time. Before, every bit was read
  from its byte on its own. The bytes and the map back are the same, and a
  stream that is cut short or has a byte changed is refused with the same
  words at the same bit. Built as it ships, in one codegen unit for the
  baseline x86-64 CPU, over 31 rounds against the build before: 16 MB of
  prose packed at quality 5 decodes in 151 ms where it took 185, a median
  of 0.81 of the time; prose, wiki text, code, data, a log, random hex and
  random DNA letters at quality 5 and 11 take 0.80 to 0.98, and prose and
  wiki text in 4,096 streams of 4 KiB and the log in 256 streams of 64 KiB
  take 0.89 to 0.95, where a second copy of the build before read 0.97 to
  1.04. The four files nearest level, over 101 rounds, take 0.94 to 0.99
  where the copy read 0.99 to 1.03. This machine's native build gave 0.81
  to 0.99, and the test profile's build 0.79 to 0.98.
- A brotli stream decodes in less time. A prefix code of ten bits or fewer
  is now read through a table of 1,024 entries indexed by the stream's next
  ten bits, one lookup a symbol. Before, every symbol's code was walked a
  bit at a time. A longer code, and a code the stream ends inside, is still
  walked that way, so a stream that is cut short or has a byte changed is
  refused with the same words at the same bit. The bytes and the map back
  are the same. Built as it ships, in one codegen unit for the baseline
  x86-64 CPU, over 31 rounds against the build before: 16 MB of prose
  packed at quality 5 decodes in 122 ms where it took 160, a median of 0.79
  of the time; prose, wiki text, code, data, a log, random hex and random
  DNA letters at quality 5 and 11 take 0.57 to 0.83, and prose and wiki
  text in 4,096 streams of 4 KiB and the log in 256 streams of 64 KiB take
  0.70 to 0.82, where a second copy of the build before read 0.97 to 1.04.
  This machine's native build gave 0.61 to 0.85, and the test profile's
  build 0.60 to 0.86.
- A brotli stream decodes in less time. While a meta-block's commands are
  read, the bit reader and each block's count of symbols left now stay in
  registers: the count is checked where it is used, and a new block's type
  and count, which are read seldom, are read by a step that takes the
  reader and the count and gives them back. Before, every literal called a
  step that held the reader, so the reader and the counts went to memory
  and back for each one. The bytes and the map back are the same, and a
  stream that is cut short or has a byte changed is refused with the same
  words at the same bit. Built as it ships, in one codegen unit for the
  baseline x86-64 CPU, over 31 rounds against the build before: 16 MB of
  prose packed at quality 5 decodes in 91 ms where it took 98, a median of
  0.93 of the time; the twenty files, seven inputs of 16 MB at quality 5
  and 11 and three sets of small streams, take 0.88 to 0.96, where a second
  copy of the build before read 0.98 to 1.01. This machine's native build
  gave 0.84 to 0.96, and the test profile's build 0.84 to 0.97.
- A compress (`.Z`) file decodes in less time. Each code is now read from
  its place with one load of four bytes. Before, a code of nine to sixteen
  bits was put together a bit at a time. The bytes and the map back are the
  same, and a file that is cut short or has a byte changed is refused with
  the same words at the same bit. Built as it ships, in one codegen unit
  for the baseline x86-64 CPU, over 31 rounds against the build before:
  16 MB of prose in a `.Z` file decodes in 96 ms where it took 138, a
  median of 0.69 of the time; prose, code, wiki text, a log, data, random
  hex and random DNA letters of 16 MB take 0.62 to 0.83, and prose and the
  log cut to 1 MB and to 64 KiB take 0.70 to 0.84, where a second copy of
  the build before read 0.96 to 1.05. This machine's native build gave
  0.61 to 0.86, and the test profile's build 0.65 to 0.89.
- A compress (`.Z`) file decodes in less time. A code's string is now
  copied in one step from its place among the bytes already made. Before,
  each string was written back to front, a byte a step, through a table of
  the codes. The bytes and the map back are the same, and a file that is cut
  short or has a byte changed is refused with the same words at the same
  bit. Built as it ships, in one codegen unit for the baseline x86-64 CPU,
  over 31 rounds against the build before: 16 MB of prose in a `.Z` file
  decodes in 65 ms where it took 97, a median of 0.66 of the time; the
  seven files of 16 MB take 0.49 to 0.70, and prose and the log cut to
  1 MB and to 64 KiB take 0.37 to 0.73, where a second copy of the build
  before read 0.95 to 1.03. This machine's native build gave 0.46 to 0.68,
  and the test profile's build 0.48 to 0.68.
- A GIF image's and a TIFF's LZW data decode in less time. A code's string
  is now copied in one step from its place among the bytes already made,
  as a compress file's is, and the table of the codes, through which each
  string was written back to front, a byte a step, is gone. The pixels and
  the map back are the same, and a file that is cut short or has a byte
  changed is refused with the same words. Built as it ships, in one codegen
  unit for the baseline x86-64 CPU, over 31 rounds against the build before,
  the first image of six GIF files decodes in 0.69 to 0.78 of the time and
  of nine LZW TIFF files in 0.71 to 0.81, where a second copy of the build
  before read 0.95 to 1.06. This machine's native build gave 0.71 to 0.78
  and 0.71 to 0.85.
- A compress (`.Z`) file's map back is written once. The header's entry
  and the entries of the codes go into one vector as the codes are read;
  before, the codes' entries were made in a vector of their own and copied
  behind the header's. The bytes and the map back are the same. Built as it
  ships, in one codegen unit for the baseline x86-64 CPU, over 101 rounds
  against the build before, the eleven files decode in 0.883 to 0.992 of
  the time, where a second copy of the build before read 0.985 to 1.068.
  This machine's native build gave 0.852 to 1.025 over 31 rounds, where the
  copy read 0.936 to 1.036.
- A compress (`.Z`) file, a GIF image's LZW data and a TIFF's LZW strips
  decode in less time, their bytes now made through the decoders' writer: a
  code's string is copied sixteen or eight bytes a step, and the string of
  a code given its string as it is read is one copy that repeats the first
  byte of the string before it. Where the room ahead of a GIF's or a TIFF
  strip's bytes is a megabyte or more, it is address space reserved for all
  the header states, so the bytes never move as they grow. Where the system
  refuses the memory for the bytes or their entries, the decode says so,
  `the system refused N bytes of memory`, where a compress file ended the
  process and a GIF or a TIFF strip said `room for N bytes:` and the
  allocator's error; a GIF's refusal counts bytes of memory, not pixels.
  The bytes, the pixels, the map back and every error of the corpus's files
  are the same. Built as it ships, in one codegen unit for the baseline
  x86-64 CPU, over 31 rounds against the build before with a second copy
  of it in the same rounds: the eleven compress files decode in 0.546 to
  0.903 of the time, 16 MB of prose in 23 ms where it took 40, where the
  copy read 0.974 to 1.036; the corpus's 13 GIF images in a median of
  0.903 where the copy read 0.989, and its 87 TIFF images in 1.000 where
  it read 1.002, eight images faster past the copy's spread and none
  slower. An image whose data makes more than 256 times itself no longer
  moves its bytes as its room doubles: 4,000 by 4,000 pixels of one color
  decode in 0.932 of the time in an 11 KB GIF and in 0.941 in a 13 KB LZW
  TIFF. This machine's native build gave 0.536 to 1.001 for the compress
  files, 0.896 for the GIFs and 0.984 for the TIFFs, and 0.914 and 0.856
  for the two images.
- A brotli stream decodes in less time. A meta-block's bytes are now written
  into room made once, when its header has been read, and a match is copied
  sixteen or eight bytes a step; before, each literal and each byte of a
  match was appended to a growing vector, one at a time. The room is made
  for the length the meta-block states and for no more than 256 times the
  bytes handed to the decode, since a meta-block states its length whatever
  its stream holds; where the room is short of the meta-block, or the system
  refuses it, the bytes are lengthened as they are written. The bytes and
  the map back are the same, and a stream cut short is refused with the same
  words: 20 files cut at 74 places each gave 1,480 listings, none differing.
  Built as it ships, in one codegen unit for the baseline x86-64 CPU, over 31
  rounds against the build before, with a second copy of the build before in
  the same rounds. Each row below: the file (16 MB of each text at the
  reference coder's quality 5 and 11; the same texts cut into streams of
  4 KB and 64 KB, end to end; five compressed logs of 23 to 51 KB), the
  build before's and this build's median milliseconds, the median of this
  build's ratio round by round, and the copy's in brackets. On the nineteen
  rows marked `apart` the middle half of this build's ratios is clear of the
  middle half of the copy's. The six marked `inside` read under 1 and inside
  the copy's spread. Taken again over 101 rounds they read 0.889 to 0.982,
  under the build before in 60 to 85 rounds of the 101 where the copy was
  under in 44 to 56, and still inside the copy's spread.

  ```text
  prose q5                   85.30   57.91  0.704  (0.993)  apart
  prose q11                  85.07   60.09  0.711  (1.008)  apart
  code q5                    51.68   33.40  0.660  (1.019)  apart
  code q11                   55.14   39.35  0.701  (1.021)  apart
  wiki q5                    91.73   70.08  0.764  (1.030)  apart
  wiki q11                  115.05   88.84  0.777  (0.993)  apart
  log q5                     54.53   35.53  0.645  (0.997)  apart
  log q11                    41.23   25.39  0.634  (0.977)  apart
  data q5                    50.46   33.37  0.651  (0.996)  apart
  data q11                   50.50   38.14  0.695  (1.003)  apart
  hex q5                    120.91  107.29  0.889  (0.977)  inside
  hex q11                   118.84  115.71  0.973  (1.003)  inside
  dna q5                     82.46   69.11  0.811  (1.036)  apart
  dna q11                   117.39  116.77  0.976  (1.013)  inside
  prose, 4 KB streams, q5   159.11  138.95  0.885  (0.991)  apart
  prose, 4 KB streams, q11  169.14  162.40  0.942  (0.991)  inside
  wiki, 4 KB streams, q5    185.88  173.30  0.917  (0.992)  inside
  wiki, 4 KB streams, q11   218.01  214.61  0.959  (1.003)  inside
  log, 64 KB streams, q5     45.86   35.87  0.773  (0.999)  apart
  log, 64 KB streams, q11    42.27   32.92  0.773  (1.037)  apart
  a log of 38 KB, q11        11.40    4.08  0.342  (0.923)  apart
  a log of 23 KB, q11         6.39    1.49  0.223  (0.982)  apart
  a log of 27 KB, q11         6.10    1.49  0.231  (1.049)  apart
  a log of 41 KB, q11         2.35    1.17  0.477  (1.009)  apart
  a log of 51 KB, q5          2.24    1.07  0.446  (1.079)  apart
  ```

  A second stream of each of prose, code and log at quality 11, the same
  text in a few thousand bytes more, read 0.733, 0.736 and 0.700 beside a
  copy at 0.976, 1.044 and 0.995, apart as well. This machine's native build
  gave 0.219 to 0.980 over all 28, where the copy read 0.950 to 1.058, with
  the same rows apart and the same six inside. One decode's peak commit is
  level on a file that holds what it states: 109.4 MB before and after for
  16 MB of prose. Where a stream states more than it holds the room is
  inside the rule: a stream of 1 MB went from 13.0 to 25.0 MB, and one of
  64 KiB from 2.9 to 18.5 MB. The room and the writes apart, from this
  build's decode beside the same decode with every room refused, both in
  one process, over 31 rounds: with the room made the decode takes 0.784 to
  0.889 of the time on 16 MB of prose, code, wiki, log and data, 0.925 to
  0.961 on hex and dna, 0.918 to 0.942 on the 4 KB streams, 0.862 to 0.867
  on the 64 KB streams and 0.467 to 0.771 on the five logs. What is left of
  a row's figure is the writes by index and the copies in steps: for prose
  at quality 5, 0.704 is 0.849 for the room times 0.83 for the writes.
- A brotli stream's bytes are now made through the decoders' writer, as the
  LZW decoders' are, and each byte is written once: a meta-block's room is
  reserved and no longer filled with zeros first, a match is copied by the
  writer, sixteen or eight bytes a step, and a literal's context, the two
  bytes before it, is kept as the literals are written rather than read
  back from the output for each one. Where the system refuses the memory
  for the bytes, the decode says so, `the system refused N bytes of
  memory`, where it said `room for N bytes of the stream's output:` before
  those words. The bytes and the map back are the same. Built as it ships,
  in one codegen unit for the baseline x86-64 CPU, over 31 rounds against
  the build before with a second copy of it in the same rounds: random hex
  letters at quality 11 decode in 0.903 of the time, where the copy read
  1.012, and the other 24 files read 0.912 to 1.110, inside the copy's
  spread, where the copy read 0.927 to 1.045; among them the five texts at
  quality 5 take 1.000 to 1.110. This machine's native build gave 0.891 and
  0.914 for random hex and random DNA letters at quality 11, where the copy
  read 0.991 and 1.000, and 0.939 to 1.055 for the other 23 files, where it
  read 0.931 to 1.054.
- A brotli stream of random letters packed at quality 11 decodes in about
  half the time. A command's literals are now read in runs, as many as the
  command and the literals' current block both hold: under the one code
  the block type reads in every context, where its part of the context map
  names one, with no context to look up, and otherwise under one table of
  contexts for the block type's mode. Before, every literal took its block,
  its context and its code on its own. The bytes and the map back are the
  same, and every brotli stream of the corpus decodes as the reference
  decoder does. Built as it ships, in one codegen unit for the baseline
  x86-64 CPU, over 31 rounds against the build before with a second copy
  of it in the same rounds: random hex and random DNA letters at quality 11
  decode in 0.527 and 0.512 of the time, where the copy read 0.997 and
  0.971, and the other 23 files, among them prose, code, wiki text, a log
  and data at quality 5 and 11, read 0.908 to 1.066, inside the copy's
  spread. This machine's native build gave 0.470 and 0.451, where the copy
  read 1.007 and 0.966, and 0.954 to 1.062 for the other 23.
- A Zstandard file of many small frames decodes in a little less time. A
  block's three sequence codes now go to its frame by a move when the block
  ends, and a block that repeats a code of the block before takes it back
  out. Before, each code was copied to the frame when the block read it, and
  copied out again by a block that repeated it. The bytes, the map back and
  every refusal are the same. Built as it ships, in one codegen unit for the
  baseline x86-64 CPU, against the build before, over 101 rounds: a log
  packed as frames of 4,096 bytes decodes in 0.971 and 0.979 of the time at
  levels 3 and 19, and prose in such frames in 0.994 and 0.975, where a
  second copy of one build read 0.974 to 1.031. That is a gain of 1 to 3
  percent, at the low edge of what two copies of one build read. Over 31
  rounds the same four files read 0.908 to 0.979 and all 31 files 0.847 to
  1.022, where a second copy read 0.940 to 1.042. Built for this machine's
  own CPU, the one-unit build gave 0.923 and 0.937 on the log in small
  frames and 0.890 to 1.048 over all the files, where a second copy read
  0.895 to 1.048.
- A Zstandard stream whose Huffman tree names weights that no tree can have
  is refused, where some such streams were read. A tree's weights were
  summed in 32 bits: two weights of 32 summed to nothing, so the tree was
  built from the weights that were left, and a weight over 32 was taken by
  its low five bits. The weights are now summed in 64 bits, and a weight
  over 32 is refused by name. No encoder writes such a stream, and every
  other stream is read as before.
- A Zstandard file of many small frames decodes as fast as it did before
  the change just above. Its 64-bit sum took from the loop that sums a
  Huffman tree's weights the form the compiler gave it, eight weights a
  step, and every frame of 4,096 bytes reads a tree, so a log and prose
  packed as such frames took 1.015 to 1.046 of the time of the build before
  it, on the build made as it ships. The largest weight is now taken
  first: where it is twelve or under, as in every tree, the weights are
  summed eight a step in 32 bits again, and weights with one over twelve
  are refused as before, by the 64-bit sum in a function of their own.
  What is refused and what is made are the same. Over 101 rounds those four
  files read 0.989 to 1.014 of the build before the 64-bit sum, where a
  second copy of that build read 0.991 to 1.011, so the log in such frames
  takes again the time the build before took, 0.715 and 0.739 of its time
  before this list's first change to the Zstandard decoder; all 31 files
  read 0.947 to 1.029, where the copy read 0.955 to 1.033. Built for this
  machine's own CPU, the one-unit build gave 0.972 to 1.035, where the copy
  read 0.950 to 1.034.
- A Zstandard file of many small frames decodes in less time. Each code a
  block describes for its literals lengths, offsets and match lengths is now
  built straight from the probabilities its description gives, into the
  code's table, where it was first built as a table of three lists and then
  copied into the code state by state; the predefined codes are built by the
  same builder when the crate is compiled. What is refused and what is made
  are the same. Built as it ships, in one codegen unit for the baseline
  x86-64 CPU, against the build before, over 101 rounds with two copies of
  that build in every round: a log packed as frames of 4,096 bytes decodes
  in 0.858 and 0.840 of the time at levels 3 and 19, and prose in such
  frames in 0.895 and 0.890; all 31 files read 0.840 to 1.006, where the
  copies read 0.975 to 1.062. Built for this machine's own CPU, the
  one-unit build gave 0.835 to 1.060, where the copies read 0.952 to 1.035;
  its one cell past them is a file of short runs at level 19 that decodes in
  6 ms, at 1.060, which the baseline build reads at 1.006.
- A Zstandard file decodes in less time. A compressed block's literals and
  matches are now written in place into the decode's `spill::Buffer`
  through the writer the deflate decoder uses, and each frame's room is made
  in the buffer before its blocks are read. A frame whose stated size its
  input can make is given room ahead for that size, no more than 256 times
  the frame's input and only where the memory free holds it. A room of a
  megabyte or more is address space reserved for the whole size, or for 256
  times the input where that is more, backed a megabyte at a time as the
  bytes are written, so they never move; a smaller room is a vector, whose
  bytes move once into such space where they would grow to a megabyte. A
  frame that states no size, or a size past what its input can
  make, is given no room ahead: its bytes grow as they come, and where they
  would grow to a megabyte they move once into address space reserved for
  all its input can make: a block of the frame's largest size for every
  four bytes of input. The owner chose this form of five, each built and
  timed. The bytes, the map back and every refusal are the same. Built as it
  ships, in one codegen unit for the baseline x86-64 CPU, against the
  decoder before over the same writer, with a second copy of that build in
  every round:
  - Over 31 rounds the 31 files, every one stating its size, read 0.438 to
    0.845 of the time, where the copy read 0.946 to 1.052: files of runs of
    a short period 0.438 to 0.828, 16 MB of prose, code, wiki, log, data,
    hex and DNA 0.603 to 0.845, and files of frames of 4 KB, 64 KB and 1 MB
    0.712 to 0.811.
  - Over 101 rounds, files whose frames state no size: one frame making 4
    MiB at a ratio of 2.7 reads 0.733, one making 16 MiB of runs at a ratio
    of 9,020 reads 0.645, one frame of 64 KiB 0.864, and 4,096 frames of 4
    KiB 0.784; the same 16 MiB of runs in a frame that states its size, at a
    ratio of 9,001, reads 0.635. The copy read 0.979 to 1.043.
  - Built for this machine's own CPU, the one-unit build gave 0.449 to 0.879
    on the 31 files and 0.596 to 0.884 on the five, where the copy read
    0.956 to 1.033.
  - In the same rounds on those five files, room ahead of 256 times the
    input took 1.353 and 1.393 of the time on the two frames past 256 to 1,
    unstated and stated, where its vector of 476 KB never moved and doubled
    to 30.5 MB for 16.8 MB of bytes, and no room at all read 0.858 to 1.003
    on the four unstated files, its room ending at up to twice the bytes. In
    rounds of their own, beside those two, the move at a megabyte into 256
    times the input read 0.998 on the frame of runs, where no room read
    0.972, and address space for all the input can make, reserved up front,
    read 0.609 on the frame of runs but 1.005 on the frame of 64 KiB, where
    no room read 0.870.
  - The room each form ends with for the frame of runs that states no size,
    16,777,216 bytes made: no room 16,779,264; 256 times the input
    30,474,240; the move into 256 times the input 16,779,264; address space
    reserved up front, and this form, 16,777,216 in reserved space.
- A match copied from one to seven bytes back takes less time once it is
  long. The decoders' writer, through which the deflate, Zstandard, brotli,
  LZMA and LZW decoders copy their matches, still copies the first 64 bytes
  of such a match in steps of eight and sixteen; past them each step now
  copies twice as many bytes as the one before, read from the largest
  multiple of the match's distance that is sixteen or under back, so a long
  run of a short pattern is made in a few large copies where it was made
  sixteen bytes at a time. A copy from eight bytes back or more is made as
  before. The bytes, the map back and every refusal are the same. Built as
  it ships, in one codegen unit for the baseline x86-64 CPU, with a second
  copy of the build before in every round, no row of any set read slower
  than the build before past the copy's spread, in that build or in the
  one-unit build for this machine's own CPU:
  - Against main at b43854e8, over 31 rounds: Zstandard files of runs of a
    pattern of two to seven bytes, and 16 MiB of runs in a frame that states
    its size or not, read 0.599 to 0.643 of the time of the decoder main
    had then, where the same decoder without this change read 1.057 to
    1.181 and the copy 0.985 to 1.006; built for this machine's CPU 0.587 to
    0.624, where without it they read 0.922 to 1.141. gzip files of runs of
    a pattern of three to seven bytes read 0.641 to 0.679 of the time, and
    of one and two bytes 0.882 and 0.880, where the copy read 0.977 to
    1.012; built for this machine's CPU, three to seven bytes, 0.647 to
    0.752. brotli's 25 files, compress's 11 and the corpus's 265 images read
    inside the copy's spread.
  - Against main at 711d707b, which holds the LZMA decoders' move onto the
    writer, over 101 or 31 rounds: 300 rows over the xz, lzip and 7z files
    and brotli's 25, in each build. 16 MiB of zeros as an xz file decodes in
    0.944 of the time block after block and 0.929 read ahead, and 0.957 and
    0.947 built for this machine's CPU, where the copy read 1.000 to 1.006;
    every other row reads inside the copy's spread. Across the rows the
    change's median was under the copy's in 138 of the 257 that differ (a
    sign test's p of 0.26), and built for this machine's CPU in 156 of 257
    (p of 0.0007): a little faster across them in that build. brotli's 25
    read a median of 1.012 against the copy's 0.997, and 0.995 against
    1.004 built for this machine's CPU. Other work ran on the machine
    through these rounds, a median of 5 to 20 cores of it.
- A gzip file decodes in less time: every member's bytes are now made into
  one buffer, where each was made into a buffer of its own and then copied
  onto the output. Built as it ships, in one codegen unit, 16 MB of prose
  in a 5.3 MB gzip decodes in 39.4 ms where it took 44.2, a median of 0.89
  of the time over 9 rounds (0.86 to 0.92), where a second copy of the
  build before ran at 0.99. The test profile's build gave 0.92.
- A deflate stream inflates in less time. Each literal and each match now
  writes its entry in the map back directly. Before, every entry went
  through a step that splits an entry too long for one record, and a
  literal's or a match's entry is never that long. The bytes and the map
  back are the same. Built as it ships, in one codegen unit, 16 MB of prose
  in a 5.3 MB gzip inflates in 36.4 ms where it took 38.0, a median of 0.96
  of the time over 9 rounds (0.92 to 1.02), and decodes as a gzip file in
  37.1 ms where it took 39.0, 0.96 of the time (0.93 to 1.07). A second copy
  of the build before ran at 1.00 and 0.99. The test profile's build gave
  0.92 and 0.93.
- A deflate stream inflates in less time. The bit reader now stays in
  registers through each block. Before, its buffer and counts went to
  memory and back for every symbol, since the step that reads a long code
  took the reader itself. That step now reads a copy. The bytes and the map
  back are the same. Built as it ships, in one codegen unit, 16 MB of prose
  in a 5.3 MB gzip inflates in 35.7 ms where it took 37.5, a median of 0.95
  of the time over 9 rounds (0.93 to 0.99), and decodes as a gzip file in
  36.4 ms where it took 37.9, 0.96 of the time (0.91 to 1.02). A second copy
  of the build before ran at 1.02 and 1.01. The test profile's build gave
  0.99 and 0.98.
- A deflate stream inflates in less time. Each byte and each entry of the
  map back is now written straight into room the output already has, and the
  output's length is set once at the end of a block. Before, every byte and
  entry was pushed onto the output one at a time, which checked and updated
  its length each time. The bytes and the map back are the same. Built as it
  ships, in one codegen unit, over 9 rounds against the build before: 16 MB
  of prose in a 5.3 MB gzip inflates in 32.6 ms where it took 36.9, a median
  of 0.88 of the time (0.87 to 0.96), and decodes as a gzip file in 33.5 ms
  where it took 38.7, 0.87 of the time (0.79 to 0.99). A 16 MB log in a
  2.0 MB gzip takes 0.95 of the time both ways. The same log in 256 members
  takes 0.95 with each member inflated alone and 0.92 as one gzip file. A
  second copy of the build before ran at 0.98 to 1.06. The test profile's
  build gave 0.88 and 0.84 for the prose, 0.87 and 0.88 for the log, and
  0.84 and 0.90 for the members.
- A deflate stream inflates in less time. A match whose source starts eight
  bytes back or more is now copied eight bytes a step. Before, each such copy
  called the system's copy routine, which costs more than the copy itself for
  the short matches text is full of. The bytes and the map back are the same.
  Built as it ships, in one codegen unit, over 9 rounds against the build
  before: 16 MB of prose in a 5.3 MB gzip inflates in 29.6 ms where it took
  35.4, a median of 0.81 of the time (0.75 to 0.95), and decodes as a gzip
  file in 31.1 ms where it took 36.1, 0.78 of the time (0.64 to 0.94). A
  16 MB log in a 2.0 MB gzip takes 0.96 and 0.88 of the time. The same log
  in 256 members takes 0.94 with each member inflated alone and 0.95 as one
  gzip file. A second copy of the build before ran at 0.98 to 1.10. The test
  profile's build gave 0.78 and 0.80 for the prose, 0.88 and 0.88 for the
  log, and 0.94 and 0.93 for the members.
- A deflate stream that makes more than four bytes for each byte it reads
  inflates in less time. Room for its bytes is now made early, at the end of
  a block, from how much the stream has made for each byte read so far. What
  it has made is copied to a larger allocation once, while little is
  written, where it was copied each time the room ran out. A gzip file of
  several members keeps one room for all of them. The bytes and the map back
  are the same. Room can be larger than the bytes need: a megabyte of log
  before 16 MB of prose holds 2.8 times its bytes in room, where it held 1.2.
  Built as it ships, in one codegen unit, against the build before, over 31
  rounds: a 16 MB log in a 2.0 MB gzip inflates in 0.78 of the time and
  decodes as a gzip file in 0.78; 16 MB of code and of data take 0.92 to
  0.95; the log in 256 members takes 0.86 as one gzip file. Over 101 rounds,
  prose, wiki text, random hex and random DNA letters, which never outgrow
  the room, took 1.00 to 1.02 of the time, where a second copy of the build
  before took 0.99 to 1.00. An earlier form of this change, which did more
  work, took 1.00 on the prose and the wiki text and 1.01 to 1.02 on the hex.
  The test profile's build gave 0.75 to 0.94 where the room grows and 1.00
  to 1.03 where it does not.
- A zip entry, a PNG image's data, a TIFF strip and a gzip file of one member
  inflate into room of the size their container states, made once. A size
  larger than deflate can make from the input, 1,032 bytes for each byte, is
  not believed, and the room is made as before. A gzip file states only its
  last member's size, so a file of several members takes that size only
  where it is more than four bytes for each byte of the file. The bytes and
  the map back are the same, and each size is still checked after. A size a
  file states falsely is reserved before the decode fails, up to 256 bytes
  for each byte of input. Built as it ships, in one codegen unit, against
  the build before: a gzip file of 16 MB of prose, log, code and data in
  turn, whose need for room showed too late to be made early, decodes in
  0.89 of the time over 101 rounds; the 256 members of 64 KiB of a log, each
  inflated with the size its trailer states, take 0.94 of the time they take
  with none; the other files read 0.97 to 1.01, where a second copy of the
  build before read 0.98 to 1.02. The test profile's build gave 0.92 for the
  mixed file and 0.97 to 0.99 for the others.
- A deflate stream inflates in a little less time. A Huffman code of ten
  bits or fewer is read through a table of 1,024 entries indexed by the
  stream's next ten bits; the table is now an array of that fixed size where
  it was a vector, so a lookup no longer checks that its index is inside the
  table. The bytes and the map back are the same. Built as it ships, in one
  codegen unit, over 101 rounds against the build before: 16 MB of prose, a
  16 MB log and the same log in 256 members, each inflated, inflated with the
  size its container states and decoded as a gzip file, take a median of
  0.979 to 0.996 of the time, and 16 MB of random hex 0.995 to 0.999, where a
  second copy of the build before read 0.983 to 1.007. The test profile's
  build gave 0.978 to 1.015 over 31 rounds, and its second copy 0.979 to
  1.011.
- A deflate stream inflates in less time. A length's or a distance's code
  and the extra bits after it are now read together: each entry of the table
  a code is read through holds the code's length and the count of its extra
  bits, so one shift of the bit buffer takes off both, and the extra bits'
  value is read from the bits before the shift. Before, the code was taken
  off first and its extra bits read after it. The bytes and the map back are
  the same, and a stream that ends inside a code's extra bits fails at the
  same byte with the same words. Built as it ships, in one codegen unit, over
  31 rounds against the build before: 16 MB of prose in a 5.3 MB gzip
  inflates in 23.8 ms where it took 26.0, a median of 0.920 of the time;
  prose, wiki text, code, data, a log, the log in 256 members, random hex and
  random DNA letters, each inflated, inflated with the size its container
  states and decoded as a gzip file, take 0.899 to 0.972 of the time, where a
  second copy of the build before read 0.961 to 1.031. The test profile's
  build gave 0.877 to 0.994, and its second copy 0.938 to 1.026.
- A deflate stream whose matches reach sixteen bytes back or more inflates
  in less time: such a match is now copied sixteen bytes a step, where it was
  eight, so a match of up to sixteen bytes is one step. Every rule that makes
  room for the output leaves room for the fifteen bytes a copy's last step
  may now write past it. The bytes and the map back are the same. Built as
  it ships, in one codegen unit, against the build before, over 31 rounds:
  16 MB of prose inflates in 0.894 of the time and decodes as a gzip file in
  0.909, code in 0.913 and 0.913, wiki text in 0.953 and 0.949, and a log,
  data and the log in 256 members in 0.971 to 0.997, where a second copy of
  the build before read 0.94 to 1.01. Random hex letters are slower, 1.010 to
  1.014 of the time over 101 rounds where the copy read 0.998 to 1.002: their
  matches are three to eight bytes long and each is copied in a sixteen-byte
  step. The owner took this form with that cost. The test profile's build
  gave prose 0.903 to 0.909, code 0.918 to 0.928 and random hex 1.000 to
  1.032.
- A deflate stream inflates in a little less time. The table entry of a
  literal or length code is now read as soon as the bits of the symbol
  before it are taken off, before that symbol's bytes and its record in the
  map back are written; it was read after them, behind a match's copy. The
  bytes and the map back are the same, and a stream cut short or damaged
  fails at the same byte with the same words: eleven gzip files, cut short
  at 4,451 places and with one bit flipped at 2,816, decode or fail alike in
  both builds. Built as it ships, in one codegen unit, over 101 rounds
  against the build before: prose, wiki text, code, data, a log, random hex
  and random DNA letters, each inflated, inflated with the size its
  container states and decoded as a gzip file, take 0.965 to 0.991 of the
  time, where a second copy of the build before read 0.983 to 1.015. The log
  in 256 members takes 0.985 as a gzip file and 0.981 inflated with the
  sizes its trailers state. Its members inflated alone with no size stated,
  a pass that is mostly a process's first allocations, read 1.019 over 101
  rounds and 1.027 over 301, where the copy read 0.993 and 1.020; run 100
  times in one process they take 0.982 of the time, the copy 0.999. The test
  profile's build gave 0.914 to 1.010 over 31 rounds, and its second copy
  0.934 to 1.045.
- A deflate stream inflates in less time. While eight bytes of the input
  are unread, a literal or a match now starts with one refill of the bit
  buffer from them, to 56 bits or more, and is read with no further count of
  the bits held; before, every code checked the bits held and refilled where
  they ran short, at places no processor could predict. A code of more than
  ten bits, the end of a block, a length or a distance that is refused and
  the last bytes of the input are still read by the code that checks every
  bit, so the bytes and the map back are the same and a stream cut short or
  damaged fails at the same byte with the same words: eleven gzip files, cut
  short at 4,451 places and with one bit flipped at 2,816, decode or fail
  alike in both builds. Built as it ships, in one codegen unit, over 31
  rounds against the build before, with 13 to 20 of the machine's cores
  busy: 16 MB of prose in a 5.3 MB gzip inflates in 23.8 ms where it took
  27.1, a median of 0.843 of the time; prose, wiki text, code, data, a log,
  the log in 256 members, random hex and random DNA letters, each inflated,
  inflated with the size its container states and decoded as a gzip file,
  take 0.829 to 0.921 of the time, where a second copy of the build before
  read 0.963 to 1.057. The test profile's build gave 0.821 to 0.950, and its
  second copy 0.949 to 1.036.
- A decoder makes room ahead of its output for at most 256 times the bytes
  of input it is given. A gzip file, a zlib stream, a ZIP entry, a PNG
  image's data and a TIFF strip inflate into room made from the size their
  container states or from how much the stream has made so far, and room
  that is reserved and never written still counts against the memory the
  system can commit. That room is now the smaller of the room the decoder
  wants and 256 times its input, and a stream that makes more is made in
  room that doubles as it fills. The bytes, the map back and every error are
  the same. A 1.2 MB gzip file that makes 3 MB and whose trailer states
  1,000,000,000 bytes is refused as before, and the process that reads it
  commits 317 MiB more than one that decodes nothing, where it committed
  967 MiB. Built as it ships, in one codegen unit, against the build before:
  ten gzip files that make 24 to 92 times their size decode in 0.934 to
  1.014 of the time over 101 rounds, where a second copy of the build before
  read 0.932 to 1.023; sixteen files of 16 MB decode in 0.975 to 1.019 of
  the time, where the copy read 0.986 to 1.011, over 31 rounds and over 101
  for the five that read past 1.02 at 31. A stream that makes more than 256
  times its input takes longer, since its bytes move each time the room
  doubles: 16 MiB of zeros in a 16 KB gzip file, 1,028 to one, decode in
  8.5 ms where they took 4.4, and 16 MiB of one 24-byte stretch repeated,
  412 to one, in 1.13 of the time. Seven of the 1,903 deflate streams of the
  test corpus make more than 256 times their input, each under 61 KB. The
  native build gave 0.978 to 1.018 for the ten, 0.951 to 1.020 for the
  sixteen, and 2.07 and 1.23 of the time for the two above 256 to one.
- A GIF image's pixels, and a TIFF strip under LZW, PackBits or fax
  compression, are made into room ahead of at most 256 times the bytes of
  their data, as a deflate stream's are. A GIF or a strip states how many
  bytes it makes whatever its data holds, and room for all of them was made
  before a code was read. A GIF of 35 bytes that states 20,000 by 20,000
  pixels and holds four committed 384 MB while it was read and commits
  1.4 MB; a TIFF of 127 bytes whose LZW or PackBits strip states
  400,000,000 bytes committed 1,148 MB and commits 766 MB, which is the
  TIFF's own grid of samples, still made from its tags. A GIF of 35 bytes
  that states 65,535 by 65,535 pixels is refused as `the image data of the
  image at byte 19: the data ends after 4 of 4294836225 pixels`, where it
  was refused for room. Data that makes more than its room lengthens it as
  it is made, and is refused with words where the system gives no more; a
  fax strip whose data ends early is white to its stated rows, as libtiff
  reads it, and those rows are made when it ends. The pixels and every
  error of the corpus's TIFF and GIF images are the same. Built as it
  ships, in one codegen unit, over 31 rounds against the build before with
  a second copy of it in the same rounds: the 100 TIFF and GIF images of
  the corpus that trex reads decode in a median of 0.990 of the time, every
  one inside the copy's spread, the GIFs at 0.993 where the copy read 0.994
  and the 21 LZW, PackBits and fax TIFFs at 1.006 where it read 0.992. An
  image whose data makes more than 256 times itself takes longer, since its
  bytes move each time the room doubles: 4,000 by 4,000 pixels of one color
  in an 11 KB GIF, 1,456 pixels a byte, decode in 1.12 of the time, the
  same in a 13 KB LZW TIFF in 1.06, and a blank fax page of 397 bytes in
  0.96. The native build gave a median of 0.982 over the hundred, and
  1.13, 1.02 and 1.09 for the three.
- A TIFF image's grid of samples is made from room ahead of at most 256
  times the file's bytes; it was made whole from the tags, and filled with
  zeros, before any strip was read. A TIFF of 126 bytes that states 20,000
  by 20,000 gray pixels committed and wrote 766 MB before it was refused for
  its strip, and commits 1.5 MB; so do one stored in a tile of that size and
  one stored plane by plane, and a TIFF that states 46,000 by 46,000
  pixels, refused for room before, is refused for its strip, `strip 1: 4
  bytes where 2116000000 are due`. Where the room holds the whole image the
  grid is made whole at once, as before; past it, each strip or tile
  lengthens the grid to the rows it covers once its samples are made, and
  rows no strip covers stay zero. The pixels and every error of the
  corpus's TIFF images are the same. Built as it ships, in one codegen
  unit, over 101 rounds against the build before with a second copy of it
  in the same rounds: the 87 TIFF images of the corpus that trex reads
  decode in a median of 1.007 of the time where the copy read 0.998, every
  one inside the copy's spread; the native build gave 0.990 where its copy
  read 0.995. A TIFF whose samples take more than 256 times its bytes moves
  them each time the room doubles: 4,000 by 4,000 gray pixels in a 13 KB
  LZW TIFF decode in 1.02 of the time, 1.01 on the native build, over 31
  rounds.
- A ZIP archive's members and a TIFF image's deflate strips are read in
  less time. A deflate decode records, for every symbol, how many bytes it
  made from how many bits, so that a byte can be traced back to the bits
  that made it. The readers that take a member's or a strip's bytes alone,
  and the one that opens a gzip file to look for an archive inside it, kept
  none of that record; they now run the same decode compiled without it,
  and no room is made for it. The bytes and every error are the same: a
  deflate stream, a zlib stream and a gzip file, each whole, cut short at
  every byte and with each of its bits flipped in turn, give the same bytes
  both ways or fail with the same words at the same byte. Built as it ships,
  in one codegen unit, over 31 rounds against the build before, with 16 to
  20 of the machine's cores busy: an Android package's members are read in
  0.86 of the time, twenty reads in 119 ms where they took 138, an EPUB
  book's in 0.69 and a small archive's in 0.73, where a second copy of the
  build before read 0.99 to 1.01; four TIFF images decode in 0.66, 0.80,
  0.83 and 0.92 of the time, where the copy read 0.99 to 1.06. A gzip file,
  a zlib stream and a PNG image keep the record and decode as before. Ten
  gzip files read 0.98 to 1.05 of the time over 101 rounds, where the copy
  read 0.99 to 1.03; with every function of both builds placed at the start
  of a 64-byte line they read 0.98 to 1.02 by the mean of each build's
  fastest quarter of rounds, where the copy read 0.97 to 1.01, so what the
  first rows showed past the copy was where the compiler put the decode
  function, and not what the function does.
- A gzip file, a zlib stream and a deflate stream are made in address space
  reserved ahead of them once their room ahead reaches a megabyte, backed by
  memory a megabyte at a time as their bytes are written: from the start
  where the size their container states, or four bytes for each byte of
  input, comes to a megabyte, and otherwise from the end of the block whose
  ratio asks for that much room. They were made in a vector, whose room the
  system commits whole as soon as it is made, and which moved every byte
  each time it grew. The memory a decode commits now follows the bytes it
  has made, the bytes never move, and a reading through the gzip, zlib or
  deflate lens keeps them where the decoder made them. The 1.2 MB gzip file
  that makes 3 MB and whose trailer states 1,000,000,000 bytes is refused as
  before, and the process that reads it commits 16 MiB more than one that
  decodes nothing, where it committed 317 MiB more; 16 MB of prose decodes
  in a process that commits 85 MiB where it committed 93. A gzip file, or a
  stream given its size, that makes more than 256 times its input no longer
  moves its bytes as its room doubles. Built as it ships, in one codegen
  unit, against the build before over 101 rounds: 16 MiB of zeros in a 16 KB
  gzip file decode in 0.53 of the time, and inflate with the size the file
  states in 0.40, where a second copy of the build before read 1.04 and
  1.01. Measured in one process, with the same stream inflated into a vector
  and into reserved address space in an order shuffled each round, 16 MiB of
  one 24-byte stretch repeated inflates in 0.78 and 0.81 of a vector's time
  where the vector again took 1.00. A ZIP member and a TIFF strip, which
  their readers take as a vector, decode into a vector as before. The bytes,
  the map back and every error are the same. The other rows did not resolve
  on a machine with 10 to 26 of its cores busy: ten gzip files that make 1.5
  to 8.5 MB, sixteen of 16 MB, reads through the gzip lens, three ZIP
  archives and four TIFF images read 0.87 to 1.27 of the time by the median,
  where a second copy of the build before read 0.94 to 1.23. In one process,
  with the order shuffled each round, the ten small files inflate into
  reserved address space in 0.995 to 1.026 of a vector's time, and 0.988 to
  1.039 a second time, where the vector again took 0.992 to 1.023.
- A deflate or zlib stream given no size whose first block outgrows a
  megabyte inflates in less time. The vector its bytes start in now moves
  them into address space reserved ahead, once, when it would grow to a
  megabyte; it grew to the end of the block, copying its bytes each time
  its room doubled. The bytes, the map back and every error are the same.
  Built as it ships, in one codegen unit, against the build before over 101
  rounds, the deflate streams of eight of ten gzip files that make 1.5 to
  8.5 MB, inflated with no size, take 0.52 to 0.82 of the time, where a
  second copy of the build before read 0.99 to 1.04; 16 MiB of zeros from
  16 KB take 0.45 of the time and 16 MiB of one 24-byte stretch 0.71. The
  other two small files, sixteen files of 16 MB, and every gzip file and
  stream given its size read 0.95 to 1.05 of the time, where the copy read
  0.92 to 1.04. The native build gave 0.52 to 0.82 for the eight, 0.46 and
  0.71 for the two, and 0.93 to 1.06 for the rest, where its copy read 0.94
  to 1.06.
- A deflate stream whose matches repeat a stretch of eight bytes or more
  inflates in less time. A match longer than its distance, which repeats
  the bytes it starts from, is copied in steps that double: the stretch
  once, then each step as many bytes as are made already. It was copied
  eight or sixteen bytes a step, each step reading bytes a step just before
  it had written, which the processor makes wait. A match no longer than
  its distance is copied as before, and is asked whether it is longer than
  its distance only past its first step, so a match no longer than one
  step runs no more than it did. Every rule that makes room for the output
  leaves room for the sixteen bytes a copy's steps may write past it, where
  it left fifteen. The bytes and the map back are the same. Built as it
  ships, in one codegen unit, with every function of both builds placed at
  the start of a 64-byte line, over 101 rounds against the build before
  with a second copy of it in the same rounds: 16 MiB of one 24-byte
  stretch repeated decodes as a gzip file in 0.575 of the time, reads as a
  zlib stream in 0.603, inflates in 0.569 and inflates with the size the
  file states in 0.545, where the copy read 0.989 to 1.016. Ten gzip files
  that make 1.5 to 8.5 MB, sixteen that make 16 MB and 16 MiB of zeros,
  each decoded as a gzip file, read as a zlib stream, inflated and inflated
  with its stated size, read 0.926 to 1.044 of the time by the median, a
  mean of 0.997, where the copy read 0.955 to 1.035, a mean of 0.999. The
  native build gave 0.555 to 0.600 for the stretch and 0.952 to 1.068 for
  the others, a mean of 0.993, where its copy read 0.938 to 1.047, a mean
  of 0.995. A form that asked whether a match is longer than its distance
  before its first step read the same on the stretch and a mean of 1.014 on
  the others, 1.011 in the native build.
- The XML reader reads a document's plain ASCII bytes as bytes, decoding a
  character only past ASCII; takes an element's and an attribute's name as
  the stretch of text that spells it, telling up to 16 attributes apart
  without a map; keeps the text of the namespace an element is in by the
  binding that gives it; decodes UTF-8 by hand; and finds line starts eight
  bytes at a time and each node's line with a cursor. Every document and
  summary reads as before: the hash of every corpus document's reading, each
  node's line among its fields, is the same. Built as it ships, in one
  codegen unit, the 2.3 MB DROID signature file parses in 43 ms where it took
  155, a median of 0.28 of the time over 9 rounds (0.27 to 0.32), and the
  4,647 XML documents of the corpus read in 184 ms where they took 685, 0.28
  of the time (0.25 to 0.46), where a second copy of the build before ran at
  1.01 and 1.00 of it. The test profile's build gave 0.27 and 0.29.
- The YAML scanner takes the printable ASCII bytes of a plain scalar, a
  comment or a block scalar's line in one step, where it read a character at
  a time. Every stream reads as before. Built as it ships, a 490 KB YAML file
  parses in 18.9 ms where it took 19.9, a median of 0.95 of the time, and the
  corpus's 1,641 YAML streams in 0.90 of it, none slower by 5%.
- The YAML reader's queue of scanned tokens keeps both of its buffers when
  its oldest tokens run out, where it made a new buffer each time it
  emptied. Every stream reads as before. Built as it ships, in one codegen
  unit, a 490 KB YAML file's tokens are scanned in 4.5 ms where they took
  5.8, a median of 0.77 of the time over 9 rounds (0.66 to 0.83), and the
  file parses in 18.2 ms where it took 20.9, 0.88 of it (0.81 to 0.93), where
  a second copy of the build before ran at 0.99 and 1.01. The test profile's
  build gave 0.84 and 0.89.
- A small document parses in less than half the time. TREX no longer asks
  the system how much memory is free before it makes a structure under
  64 KiB, such as the next block of a growing list or the tokens of a small
  document; that question took most of a small document's parse time. Larger
  structures still ask, and `TREX_SPILL=always` still spills every structure
  to disk. Every document and stream reads as before. Built as it ships, in
  one codegen unit, `<r/>` parses in 1.3 us where it took 2.8, a median of
  0.45 of the time over 9 rounds (0.44 to 0.46), and an element with one
  namespace declaration in 0.42 of the time (0.41 to 0.43), where a second
  copy of the build before ran at 0.99 of both. The test profile's build gave
  0.51 and 0.46.
- A literal under the `case` group is compared with a token folded a
  character at a time, as a reference under `case` is, where each made a
  folded copy of both texts. Built as it ships, in one codegen unit,
  `(?orbit:case "THE")` is found over 16 MB of log text in 23.9 ms where it
  took 60.5, a median of 0.38 of the time over 11 rounds (0.25 to 0.44), and
  over 16 MB each of prose, code, wiki text and data in 0.49 to 0.58 of it,
  where a second copy of the build before ran at 0.94 to 1.11. The test
  profile's build gave 0.38 to 0.59. A token's representative under `case`
  is made over prose, code, logs and data in 0.79 to 0.95 of the time, where
  the second copy ran at 1.00 to 1.03, and over wiki text in 0.945 of it over
  101 rounds (0.905 to 0.986 between the quartiles), where the second copy
  ran at 1.011 (0.966 to 1.059). The test profile's build, which inlines
  nothing across its 256 units, made them in 0.88 to 1.09 of the time, where
  its second copy ran at 0.95 to 1.01.
- A raw search jumps by the runs of bytes every match holds, beside the bytes
  every match opens with. `\bdie\s+AAA\b` looked for each `die` and tried a
  match at each; it now also looks for `AAA` ahead and passes every place no
  match can start from, as far as the bytes between a start and the run allow.
  Among several runs it looks first for one it has not looked for and then for
  the one that lay furthest off, so a run the input seldom holds is found
  first wherever the search writes it, and a run that does not occur again in
  the input ends the search. A run any distance off behind a dot, a negated class or
  escape, a property, a mixed class or a reference is not jumped by, since the
  bytes before it can hold a start anywhere. Every search finds what it found:
  the 81,480 searches made from the words of the corpus's 2,539 text files
  find the same 982,555 matches. Built as it ships, in one codegen unit,
  `\bdie\s+AAA\b` over 16 MB of prose, `die` its commonest word and `AAA` seen
  once, is found in 0.615 ms where it took 26.7, a median of 0.022 of the time
  over 5 rounds (0.019 to 0.055), where a second copy ran at 0.976 (0.883 to
  1.139); with up to 20 characters between the two words, in 0.573 ms where
  it took 422. An input made against a run reads slower: the opening word,
  16 MB of the letter it ends with, a blank and the second word, searched as
  two words, takes 11.8 ms where it took 0.42, 30 times as long (24 to 35),
  since the search reads the input once more for the run and then back over
  every byte between. No file of the corpus holds 4 KiB of lowercase letters
  and blanks in a row, nor more than 65 KB of blanks. The native build gave
  0.023 and 39 times.
- A scan of a balanced group through an input that keeps the whole lex
  reads the bracket pairs the lexer recorded there and lexes nothing; it
  lexed the input again. Built as it ships, in one codegen unit, over 16 MB
  each of prose, code, wiki text, logs and data and five rounds, it takes a
  median of 0.073 to 0.192 of the time, where a second copy of the scan
  before ran at 1.005 to 1.486; the native build gave 0.064 to 0.194.
- A scan through an input of a raw search of a whole word under `(?i)`, in
  any script, or of one of several whole words of ASCII reads by a column
  that marks each token of the input's lex with two bytes, and each run of
  word characters or of other bytes inside a token it cannot mark whole with
  six more and that token with eight, so the scan reads only the tokens and
  runs that may hold one of the search's words. It does so whatever the input
  keeps: it reads the lex and the column where they are kept, and makes what
  is not for the read, keeping it where it fits the memory limit; it ran the
  raw search. Built as it ships, in one codegen unit,
  over five rounds and the first 1 KiB, 64 KiB and 1 MiB and the whole of
  16 MB of prose, code, wiki text, logs and data, for a common, a rare and an
  absent word each way and café, straße and λόγος alone and as one of three,
  the scan took a median of 0.12 to 0.47 of the raw search's time with
  nothing kept, 0.12 to 0.50 with readings kept and 0.08 to 0.30 with the lex
  kept, what was not kept made inside its time, faster than a second copy of
  the raw search in each of the 600 rows; the native build gave 0.10 to 0.44,
  0.10 to 0.48 and 0.08 to 0.29.
- A spill store the system refuses is said so in one set of words wherever a
  reading stops on it, "the system refused the spill store at …: …", the
  path a spill file or the spill folder; a file the system would not write
  or read was said as one it could not make. Detection notes a store the
  system refused an XML document's, a YAML stream's, JSON Lines' or a
  database member's reading, "an XML reading for which the system refused
  the spill store at …: …", where it passed the bytes over as not of that
  kind, and text whose XML or JSON Lines reading the system refused is not
  weighed as YAML in its place. The `detect` lens reads no such bytes by a
  layout after the refused detection, the table's included, or by the
  standard cut: its way through fails naming what was refused, as
  `XML detection: the system refused the spill store at …: …`. Where the
  system refuses an unwrap the `detect` lens applies, as it refuses a gzip
  file the memory for the bytes it holds, the way through ends there as
  well, where it read the bytes still packed by the standard cut, and
  fails naming the refusal, as `gzip: the system refused 1048576 bytes of
  memory at byte …`. A reading through a lens takes the time it took.
  Built as it ships, in one codegen unit, with every function of both
  builds placed at the start of a 64-byte line, over 101 rounds against
  the build before with a second copy of it in the same rounds, twelve
  files, JSON, JSON Lines, a JSON of numbers, YAML, two XML documents, a
  database's rows, a CSV table, a WAV, a BMP, an executable's code and a
  MIDI file, each read through its lens, scanned for a pattern and its
  matches' registers read, take 0.955 to 1.026 of the time by the median,
  where the copy read 0.937 to 1.067, and none is told apart from it. The
  native build gave 0.976 to 1.036, where its copy read 0.940 to 1.066, and
  1.065 for the JSON's read, which, taken again over 101 rounds, read 1.000
  where the copy read 0.989.
- Detection notes a brotli stream the system refuses the memory for as
  refused, "a brotli stream for which the system refused N bytes of
  memory", where it read those bytes as no stream.
- A text a UTF-16 decode made is weighed by its spectral entropy first, read
  over its tokens lexed across the cores from a spectral field of the
  entropy alone, the tokens folded in runs across the cores, and the other
  23 readings of its profile are made only where the entropy is under
  0.559. Every text reads as it read: over every text a decode weighs in
  the corpus and three runs of pixels behind a mark, the lex, the entropy,
  the 24 readings and the answer are the ones the serial lex and a field of
  every reading give, bit for bit. Built as it ships, the first decode of
  16 MB each of prose, code, wiki text, logs and data written as UTF-16
  behind a mark, 24 to 34 MB, takes 54 to 77 ms where it took 4.0 to 6.3 s,
  2.6 to 4.2 times the second decode, which finds the answer kept, at 18 to
  21 ms; at 1 and 4 MB of text it takes 8.0 to 26.8 ms where it took 308 to
  2,088 (`examples/what_the_first_utf16_read_costs.rs`, 3 rounds a process,
  two processes of each build in turn). The build for this machine's CPU,
  timed while other work loaded the machine, gave 80 to 154 ms where it
  took 6.4 to 8.4 s. Reading a part of the text in place of the whole is
  not done: over the corpus, 11 of 1,248 parts of 64 KiB, 256 KiB and 1 MiB
  answer otherwise than their whole.
- A spectral field that asks for the entropy alone, as the first read of a
  decoded text and the `\F{entropy}` atoms do, is read in runs of 16 KiB
  across the cores, the field one walk reads, bit for bit: a frame's
  entropy reads the 64 bytes behind it, counted again at the start of each
  run, and the frames are written by the cores that read them. Whether the
  runs go to the pool or run in turn on one thread is the scheduler's
  measured routing. Built as it ships, over prose, code, wiki text, logs
  and data from 1 KiB to 32 MB, the field takes 0.04 to 0.11 of one walk's
  time at 32 MB and 0.40 to 0.56 at 1 to 64 KiB, where the runs read the
  entropy at each frame and the walk at every byte; the build for this
  machine's CPU gave 0.036 to 0.044 and 0.33 to 0.59; no row read slower
  than the walk run again, the copy arm
  (`examples/what_the_entropy_pass_across_the_cores_saves.rs`, 5 rounds).
- A walk tells whether a gzip file holds an archive or a database from the
  first 512 bytes the file holds, and inflates the rest, on from there, only
  where those bytes name a ZIP, a tar or a SQLite database; it inflated
  every gzip file whole to ask. Any other gzip file is inflated once, where
  its bytes are read, so one broken past its first 512 bytes, or one whose
  bytes the system refuses the memory for, is said there and by kind, where
  the walk said it in words. A gzip file whose first 512 bytes do not
  decode is named by the walk as before, and every archive opens to the
  same members. Built as it ships, in one codegen unit, with every function
  of both builds placed at the start of a 64-byte line, against the build
  before with a second copy of it in the same rounds: over 28 gzip files of
  text, ten that make 1.5 to 8.5 MB, sixteen that make 16 MB and 16 MiB each
  of zeros and of one 24-byte stretch, asking whether a file holds a
  container takes 0.001 to 0.029 of the time, and the walk and the reading
  of a file together take 0.744 to 0.864 of it over the sixteen, where the
  copy read 0.978 to 1.073, 0.821 to 0.972 over the ten, where it read 0.952
  to 1.035, and 0.974 to 1.032 over the zeros and the stretch, where it read
  0.987 to 1.026. The corpus's four tar.gz files and gzip files of a ZIP, an
  Android package and a SQLite database open in 0.981 to 1.028 of the time,
  where the copy read 0.973 to 1.009, and none is told apart from it. The
  gzip lens reads 20 of the files in 0.980 to 1.022 of the time, where the
  copy read 0.984 to 1.019. No row is slower, and none of those that leaned
  slower is slower taken again over 101 rounds. The native build gave 0.001
  to 0.031; 0.728 to 0.845, 0.883 to 0.974 and 0.951 to 0.991, where its
  copy read 0.973 to 1.022, 0.982 to 1.017 and 0.994 to 1.006; 0.983 to
  1.024, where it read 0.987 to 1.053; and 0.970 to 1.014 over 24 files,
  where it read 0.973 to 1.023.
- An xz, lzip or LZMA-alone file, and a 7z member packed with LZMA or
  LZMA2, decodes into room the system may refuse: where the system refuses
  the memory for its bytes or for their map back, the reading says so by
  kind, as `lzip: member 1: the system refused … bytes of memory`, where
  the process ended. A match is copied from its distance in steps of
  sixteen or eight bytes, doubling where it repeats the bytes it starts
  from, where it was copied a byte at a time. The bytes and the map back
  are the same. Built as it ships, in one codegen unit, with every function
  of both builds placed at the start of a 64-byte line, against the build
  before with a second copy of it in the same rounds: over 38 lzip files
  (16 MiB of zeros and of one 24-byte stretch, the campaign's texts at
  presets 0, 6 and 9 extreme, two cut in members of 64 and 4 KiB, ripgrep's
  three tar files, an Android package, a ZIP, a SQLite database and lzip's
  own test files) a decode takes 0.351 to 1.009 of the time by the median,
  a mean of 0.844, where the copy read 0.880 to 1.036; over 48 xz files
  (those texts and containers, the campaign's 16 MB of prose in its four
  forms and as several streams, and the corpus's xz files of text, of
  patterns and of a JPEG behind the BCJ filter) decoding block after block
  takes 0.363 to 1.009, a mean of 0.827, and reading the blocks ahead 0.359
  to 1.018, a mean of 0.835, where the copy read 0.958 to 1.086; and the
  corpus's five 7z files whose members are LZMA or LZMA2, behind BCJ or
  delta where they are, read in 0.849 to 1.012, a mean of 0.902, where the
  copy read 0.994 to 1.004. No row is slower, and none of those that leaned
  slower is slower taken again over 101 rounds. The native build gave 0.383
  to 1.030, a mean of 0.836; 0.436 to 1.018 and 0.441 to 1.043, means of
  0.833 and 0.842; and 0.856 to 1.048, a mean of 0.920, where its copy read
  0.958 to 1.069, 0.952 to 1.075 and 0.988 to 1.000.
- A walk tells whether a lzip file holds an archive or a database from the
  first 512 bytes the file holds, and decodes the rest, on from there, only
  where those bytes name a ZIP, a tar or a SQLite database; it decoded every
  lzip file whole to ask. Any other lzip file is decoded once, where its
  bytes are read, so one broken past its first 512 bytes, or one whose
  bytes the system refuses the memory for, is said there and by kind, where
  the walk said it in words. A lzip file whose first 512 bytes do not
  decode is named by the walk as before, and every archive opens to the
  same members. A file's members are read on one model, reset in place for
  each, and an LZMA2 chunk that resets the state resets its model in place,
  where each allocated its probabilities again. Built as it ships, in one
  codegen unit, with every function of both builds placed at the start of a
  64-byte line, against the build before with a second copy of it in the
  same rounds, under a floor of 2 GB of free memory, over 101 rounds: over
  17 tiny lzip files, lzip's and xz's test files and a fox sentence written
  as 1, 3, 6 and 11 members, asking whether a file holds a container takes
  0.032 to 1.333 of the time by the median, 0.25 to 0.40 over 3 to 11
  members, where the copy read 0.900 to 1.043, and, where nothing else in
  the process has decoded the file, 0.029 to 0.900 over those files and a
  lzip of a tar, where the copy read 0.900 to 1.091. The walk and the
  reading of a file together take 0.601 to 1.273,
  where the copy read 0.944 to 1.059, and the lzip of a tar opens in 0.953.
  Over 28 larger files, 16 MiB of zeros and of one 24-byte stretch and texts
  that make 1.5 to 16.8 MB, some cut in 256 and 4,096 members, over 31
  rounds for the sixteen largest, asking takes 0.000 to 0.008 and the walk
  and the reading together 0.530 to 0.997, a mean of 0.673, where the copy
  read 0.977 to 1.032 and 0.966 to 1.021, and three tar files, an Android
  package, a ZIP and a SQLite database open in 0.915 to 0.956 over 31
  rounds, where it read 0.994 to 1.005. Decoding an xz file block after
  block takes 0.987 to 1.062 of the time over 20 small xz files and 0.963
  to 1.046 over 28 large ones over 31 rounds, where the copy read 0.962 to
  1.091 and 0.967 to 1.015, and reading the corpus's five 7z files whose
  members are LZMA or LZMA2 0.992 to 1.059, where it read 0.987 to 1.003.
  No row is slower, and none of those that leaned slower is slower taken
  again over 101 rounds. The native build gave 0.032 to 1.000 and 0.028 to
  0.933, where its copy read 0.833 to 1.100 and 0.875 to 1.071, 0.623 to
  1.250, and 0.981; over the larger files 0.000 to 0.009 and 0.522 to
  0.974, where its copy read 0.987 to 1.030 and 0.981 to 1.031, and the
  containers open in 0.932 to 0.987, where it read 0.997 to 1.035; and over
  the xz and 7z files 0.963 to 1.110, 0.971 to 1.047 and 0.983 to 0.998,
  where its copy read 0.978 to 1.042, 0.953 to 1.021 and 0.996 to 1.004.
- A walk tells whether an xz file holds an archive or a database from the
  first 512 bytes the file holds, and decodes the rest, on from there, only
  where those bytes name a ZIP, a tar or a SQLite database; it decoded every
  xz file whole to ask. Any other xz file is decoded once, where its bytes
  are read, so one broken past its first 512 bytes, or one whose bytes the
  system refuses the memory for, is said there and by kind, where the walk
  said it in words. An xz file whose first 512 bytes do not decode is named
  by the walk as before, and every archive opens to the same members. A
  file that is one block of no more than 32 KiB is decoded whole to ask, as
  before, since a container that small opens faster whole than through its
  first bytes and the rest. The rest reads the first block on from where
  its first bytes stopped, LZMA2's chunks read a stretch at a time, with no
  record of how its bytes were made. Built as it ships, in one codegen
  unit, with every function of both builds placed at the start of a 64-byte
  line, against the build before with a second copy of it in the same
  rounds, under a floor of 2 GB of free memory: over 33 xz files of 1.5 MB
  to 16 MiB, the campaign's texts at presets 0, 6 and 9 extreme, the 16 MB
  prose in its four forms and as several streams, files cut in streams of
  64 and 4 KiB and 16 MiB of zeros and of one 24-byte stretch, asking
  whether a file holds a container takes 0.000 to 0.010 of the time by the
  median, where the copy read 0.993 to 1.013, and the walk and the reading
  of a file together 0.524 to 0.975, a mean of 0.679, where the copy read
  0.994 to 1.007; over the corpus's six xz files of text, of patterns and
  of a JPEG behind the x86 filter, 0.001 to 0.081 and 0.606 to 0.842, where
  the copy read 0.965 to 1.009. Over xz's own test files and a file of
  three blocks, 20 files of a few bytes to a few kilobytes, asking takes
  0.007 to 1.125, a mean of 0.980, and the walk and the reading together
  0.755 to 1.286, a mean of 1.081, a microsecond on six to ten for the
  smallest, where the copy read 0.923 to 1.037. Ripgrep's three tar files,
  one of them again in streams, an Android package, a ZIP and a SQLite
  database open in 0.937 to 1.005 of the time, a mean of 0.959, and the
  corpus's tar of 10 KB and tar files of log text of 10 to 266 KB in 0.842
  to 1.069, a mean of 0.965, where the copy read 0.954 to 1.033; the tar of
  40 KB, past 32 KiB, is the one that leans, at 1.008 to 1.048. The xz lens
  reads all 73 files in 0.836 to 1.111 of the time, a mean of 1.005, where
  the copy read 0.979 to 1.164. Decoding an xz file block after block takes
  0.917 to 1.020 of the time over 48 files and reading its blocks ahead
  0.944 to 1.027, means of 1.002 and 1.003, where the copy read 0.971 to
  1.012; decoding a lzip file 0.946 to 1.200 over 30 files, a mean of
  1.012, and reading the corpus's five 7z files whose members are LZMA or
  LZMA2 0.987 to 1.015, where the copy read 0.943 to 1.089 and 0.999 to
  1.021. Over 45 lzip files the walk asks in 0.913 to 1.100 and the walk
  and the reading take 0.917 to 1.100, where the copy read 0.905 to 1.133,
  and six containers and a lzip of a tar open in 0.994 to 1.017. No row is
  slower, and none of those that leaned slower is slower taken again over
  101 rounds, 89 in the native build and 135 in the judged one, nor the 30
  judged ones that leaned while 16 or more of the machine's 24 cores were
  busy, taken a third time. The native build gave 0.000 to 0.011 and 0.512
  to 0.979, a mean of 0.671, where its copy read 0.983 to 1.013; 0.002 to
  0.084 and 0.601 to 0.865; over the test files 0.007 to 1.150 and 0.777 to
  1.143, where it read 0.923 to 1.100; containers in 0.934 to 0.993 and
  0.831 to 1.043; the lens 0.750 to 1.036; decoding 0.955 to 1.158 and 0.857
  to 1.031, means of 0.991 and 0.985, lzip 0.804 to 1.164 and 7z 1.001 to
  1.013; and the lzip walk 0.950 to 1.200 and 0.945 to 1.133, its containers
  0.969 to 1.000.
- A walk tells whether a compress (.Z) file holds an archive or a database
  from the first 512 bytes the file holds, and decodes the rest, on from
  there, only where those bytes name a ZIP, a tar or a SQLite database; it
  decoded every compress file whole to ask. Any other compress file is
  decoded once, where its bytes are read, so one broken past its first 512
  bytes, or one whose bytes the system refuses the memory for, is said there
  and by kind, where the walk said it in words. A compress file whose first
  512 bytes do not decode is named by the walk as before, and every archive
  opens to the same members. Built as it ships, in one codegen unit, against
  the build before with a second copy of it in the same rounds, over 44
  compress files: eleven of text that make 64 KB to 16 MB, the 22 the
  oracle writes, the corpus's tar, and ten containers written with the
  oracle's coder, three small tars, a 6.8 MB tar of a ripgrep release, two
  ZIPs, an Android package and three SQLite databases. Asking whether a file
  holds a container takes 0.001 to 0.040 of the time for each that holds
  none and makes more than a byte; the walk and the reading of a file
  together take 0.79 to 0.96 of it, and 0.20 to 0.22 over zeros, where the
  copy read 0.98 to 1.04; the compress lens reads every file in 0.92 to 1.04
  of the time, where the copy read 0.96 to 1.03, and the decode alone the
  text in 0.93 to 1.02, where it read 0.97 to 1.01. The containers open in
  0.95 to 1.00 of the time, but for the five of a few kilobytes or less, four
  tars and a ZIP, which open in microseconds and lean slower, 1.10 to 1.75 of
  the time, inside the copy's spread: the corpus's tar of 242 bytes opens in
  some six microseconds where it took four. The native build gave the same,
  and its two rows past the copy's spread, that tar opened and the 16 MB wiki
  dump read through the lens, read inside it taken again over 101 rounds.
- A brotli stream whose bytes run to megabytes over many meta-blocks decodes
  in less time. Its bytes now move into address space reserved for them once
  they reach a megabyte, as an LZW decode's do, so each meta-block's room is
  backed where the bytes already are. Before, each meta-block's room was made
  by growing the bytes' vector to fit, which copied every byte made before
  it. The bytes and the map back are the same. Built as it ships, in one
  codegen unit for the baseline x86-64 CPU, over 31 rounds against the build
  before with a second copy of it in the same rounds: random hex and random
  DNA letters at quality 11 decode in 0.758 and 0.801 of the time, and a
  hadoop log of 8.5 MB at quality 11 in 0.631, where the copy read 1.014,
  0.992 and 0.989; the other nine, hadoop logs of 1.5 to 5 MB and five
  texts of 16 MB at quality 5, read 0.955 to 1.035, inside the copy's
  spread. This machine's native build gave 0.754, 0.712 and 0.590 for the
  three, and 0.967 to 1.057 for the other nine, inside the copy's spread.
  The four rows whose median read over 1 in either build, taken again over
  101 rounds, read 0.972 to 1.027 where the copy read 0.977 to 1.024, and
  1.007 to 1.050 in the native build where the copy read 0.995 to 1.028,
  each inside the copy's spread.
- A brotli stream decodes in less time. Each record of the map back, one
  for a command's literals and one for its copy among them, is now written
  where it is made, into room made ahead for each meta-block's records;
  before, each went through a call that pushed it onto a vector grown as it
  filled. And each run of literals is written through the writer into room
  made for the whole run, one place moving on, with no check of the room
  for each literal. The bytes and the map back are the same. Built as it
  ships, in one codegen unit for the baseline x86-64 CPU, over 31 rounds
  against the build before with a second copy of it in the same rounds:
  16 MB of prose, code, wiki text, a log, data, random hex and random DNA
  letters, each at quality 5 and 11, decode in 0.737 to 0.869 of the time,
  where the copy read 0.974 to 1.063; on five of the fourteen the middle
  half of this build's ratios is clear of the copy's. This machine's native
  build gave 0.783 to 0.915 on twelve, and 1.028 and 1.034 on random hex
  and DNA letters at quality 11, inside the copy's spread, where the copy
  read 0.983 to 1.060; those two, taken again over 101 rounds, read 0.978
  and 0.995 where the copy read 1.013 and 1.009, and 0.888 and 0.897 in the
  baseline build where it read 0.993 and 0.986.
- A palette image decodes in less time: a GIF, and a PNG of eight-bit
  palette indexes whose rows are not interlaced. Each index now takes its
  color from a table of the palette's entries, four bytes each, in one load
  and one store; before, each pixel's three bytes were copied through a
  slice of the palette checked for its bounds. An index past the palette is
  refused with the same words at the same pixel. Built as it ships, in one
  codegen unit for the baseline x86-64 CPU, over 31 rounds against the
  build before with a second copy of it in the same rounds: a palette PNG
  of 2,400 by 2,400 pixels decodes in 0.395 of the time, 0.354 with a tRNS
  chunk, and the same image as a GIF in 0.657, where the copy read 1.008,
  0.953 and 0.916; the corpus's GIFs and the PNG suite's eight-bit palette
  images take 0.577 to 0.966, and a GIF of noise of 3,000 by 2,000 pixels
  0.804, eleven of the nineteen files apart from the copy's spread. The
  four-bit palette PNGs, whose rows are still made a pixel at a time, read
  1.006 and 1.013, and a one-pixel GIF with a transparent index 1.038,
  inside the copy's spread; taken again over 101 rounds those three read
  0.964 to 1.029 where the copy read 0.992 to 1.018. This machine's native
  build gave 0.369 to 0.987 for all but the one-pixel GIF, which read
  1.031, and 1.027 over 101 rounds where its copy read 1.004.
- Lexing text whose letters run beyond ASCII takes less time. The lexer
  reads its input 16 KiB at a time and counts each piece's bytes beyond
  ASCII before lexing it: a piece with an eighth of its bytes or more
  beyond ASCII, as in Cyrillic or Chinese text, is lexed by a form that
  takes a run of such letters through SIMD steps of its own, and every
  other piece by the lexer's loop as before. The tokens are the same: the
  tokens of 21,884 files of the test corpus and of three inputs beyond
  ASCII match the build before's. Built as it ships, in one codegen unit
  for the baseline x86-64 CPU, over 61 rounds against the build before
  with a second copy of it in the same rounds, the first megabyte of a
  Cyrillic text lexes in 0.534 of the time with x86-64-v4, 0.738 with
  x86-64 and 0.719 with no SIMD, and of a text of three-byte letters in
  0.650, 0.802 and 0.758; prose, code, a log, built text and two mixed
  inputs take 0.952 to 1.002, the rows that leaned taken again over 121
  rounds, each inside the copy's spread. This machine's native build gave
  0.539 for the Cyrillic text and 0.721 for the three-byte letters, and
  0.964 to 1.020 for the rest, inside the copy's spread but for built
  text: 1.000, 1.013 and 1.009 over 121, 121 and 241 rounds where the copy
  read 1.007, 1.002 and 0.997, the last inside the copy's quartiles. The
  owner took this form with that cost.
- On arm64 the byte searches of the line commands take sixteen bytes a step
  on Advanced SIMD, the floor of every arm64 CPU, where they took one:
  counting a byte, finding its nth place from either end, and the first
  digit, each on an input of sixteen bytes or more. The lexer's runs of
  word, space, other and digit bytes and its checks for bytes beyond ASCII
  read a byte at a time there, as the runs do on x86-64 below v3. Each body
  gives what its scalar form gives, tested against it over every class's
  edges at every length and start, and under qemu-aarch64 the lib suite
  gives the same results at the Neon rung as capped at scalar and with the
  extras off. Builds for x86-64 are unchanged.
- The tables trex builds once and the device's start take no lock. A caller
  that comes while another builds a table builds its own and one is kept. A
  caller that comes while another starts the device does not wait: it runs
  on the cores, and `device_available()` answers `false` to it until the
  start has finished.
- A scan for one literal word lexes a line of 64 KiB or more to settle a
  match on it where the line is under a 32nd of its input, where it handed
  the whole input to the token walk. The line's lex runs on one core while
  the walk reads the whole input across the cores, so the line's share of
  the input decides which costs less. Over files of 4 and 16 MB of code,
  logs, prose and wiki text, each holding one line of a 42nd or a 34th of
  the file with a card number and a unit after it, a scan of the unit takes
  0.26 to 0.47 of the time it took, built in one codegen unit for the
  baseline x86-64 CPU, and 0.27 to 0.47 built for this machine's CPU, timed
  against the 64 KiB rule in the same binary and the same rounds. Where both
  rules hand the input back, with the line at a 30th or a 25th of the file,
  where both settle the scan without that line, as over data files, and on
  files of 1 MB, where a 32nd is under 64 KiB, it takes the time it took.
  Every scan finds the same matches.
- A process that a limit holds below the computer's memory, a job object's
  on Windows or a cgroup's on Linux, keeps its readings in a quarter of that
  limit where `TREX_LATTICE_MEMORY` sets none, where it kept them in a
  sixteenth: 1 GiB of a 4 GiB limit, where it kept 256 MiB. A process under
  no such limit keeps a sixteenth of the computer's memory, as before.
  `lattice::memory::CAPPED` is the quarter, beside `lattice::memory::DEFAULT`,
  the sixteenth, and under `TREX_TRACE` the process names the limit and the
  share it takes. The owner chose the quarter from one run of 31 rounds under
  a 4 GiB limit, each of 20 s from a fresh resident asked a count over a 4 MB
  file every 50 ms, a scan for a case-folded word over a 296 MB file every
  20th ask and the same scan over a 98.8 MB file halfway between, the build
  kept to a quarter of the limit, 1 GiB, and the same build kept to a
  sixteenth, 256 MiB, in the same rounds. Built as it ships, in one codegen
  unit for the baseline x86-64 CPU, the scans over the 296 MB file take 0.996
  of the time they took at a sixteenth, those over the 98.8 MB file, whose
  whole lex fits a quarter and is kept, 0.908, and the counts 1.009, where a
  second run of one build against itself in the same rounds took 1.015, 1.007
  and 1.007; built for this machine's CPU, 0.989, 0.913 and 0.999. Each ask
  prints the same.
- When a walk opens a container, a member that the container stores unchanged
  shares the container's bytes, where they were copied: a tar's file, a ZIP's
  stored member, an executable's section, and a 7z folder's files, which share
  the folder's decoded bytes. The members of a container inside a compressed
  file share the decoded bytes the same way. The container's bytes are kept
  until the last of those members is dropped, where they were dropped once the
  container was opened, so opening a tar takes its size in memory once and not
  twice.
- A scan through an input whose lattice keeps its lex prices the word-literal
  route before it reads the whole input by it. Over an input of 128 KB or
  more, the route reads a first stretch, a thirty-second of the input and at
  least 64 KB, counts what it did there, the occurrences its search found,
  probed and lexed and the bytes and strings its quote scan read, and prices
  the rest of the input from those counts at prices fitted on one host with
  `examples/what_the_word_route_costs.rs`. It goes on where the rest is priced
  at no more than twice what the walk of the kept lex or the windows around
  the literal cost, whichever is less; otherwise it stops, and the scan takes
  that way. With only the chunk route's readings kept, the route reads the
  whole input unpriced, as before. Timed with the lex kept, six rounds
  against the earlier build and a copy of it, built as it ships, in one
  codegen unit for the baseline x86-64 CPU, `"the"` over 1 MB of data takes
  0.20 of the time it took and over 4 MB 0.52, and no row of 1 to 16 MB of
  prose, code, data, logs and wiki text is slower than the earlier build
  past the spread of its rounds and its copy's; built for this machine's
  CPU, 0.17 and 0.54. The
  matches are those of `scan` over the bytes.
- The word-literal route cuts an input across the cores at every line, after
  an indented line's indent as well as right after a newline, where it cut
  only right after a newline. Text whose lines are indented, as most data and
  code are, reads in chunks as even as other text's. Timed by
  `examples/what_the_word_route_costs.rs` over prose, code, logs, data and
  wiki text of 1, 4 and 16 MB, 24 words each, six rounds in one process
  against the earlier build and a copy of it: data of 4 MB is read in 91
  chunks where it was read in 5, and the route over data of 1 and 4 MB takes
  0.06 and 0.07 of the time it took, over 16 MB 0.23, and over code of 4 and
  16 MB 0.65 and 0.51, the medians over the words; prose and logs, whose
  chunks are as before, take 0.98 to 1.04. A scan for `"the"`, six rounds
  against the earlier build and a copy of it, built as it ships, takes 0.04
  and 0.05 of the time it took over data of 1 and 4 MB (0.19 and 0.09 with
  the lex kept), 0.25 over 16 MB and 0.37 to 0.42 over code of 4 and 16 MB,
  and no row of those files is slower than the earlier build past the
  spread of its rounds and its copy's; built for this machine's CPU, 0.03
  and 0.05
  over data of 1 and 4 MB. A chunk starts where the lexer starts a line's
  first token, so the matches are those of `scan` over the bytes.
- Error messages and help text use plainer words: has, contains or is in
  where they said holds, and "is not a" where they said "is no". A marked
  example's `{x:}` is refused with "the mark {x:} has no text, so nothing
  places the field", a fields line with anything but marks with "a fields
  line contains only marks: {name}, {[type]name}, {name*} or
  {name:accessor}", and a pattern that reads an image, a sample stream or
  code over another kind of reading with "this reading is code, not an
  image" and the like. A script that matches a message's words may need
  the new ones.

#### Fixed

- A pattern whose matches run long from many starts in a row reads in about
  the time of one pass: over a 4 s WAV whose middle half is silent,
  `(@super:silence \{sample})+` reads in 23 ms, where it took 4.3 s, and in
  43 ms over 8 s, where it took 17.5 s. The set engine tried a match from
  every start and kept the leftmost, and every start inside the silence
  matched to its end; it now goes on from the end of a match it found, and
  tries a start inside one only where the selection reaches it.
- Detection reads a text whose lines open with a hexadecimal floating
  literal of a large exponent in about the time of any other text: 20 lines
  led by `0x1p+3321000` took 168 s and take 0.026 s, and glibc's
  `math/auto-libm-test-in`, 280 KB, is detected in 0.41 of its time before,
  the median over ten alternated pairs. A line's leading number was read as a
  float through the literal's exact value, written out in up to a million
  decimal digits; it is now rounded from the literal's own digits and binary
  exponent, to the same float bit for bit.
- A pattern that reads a layout is refused, naming the reading as the library
  refuses it, wherever a surface reads text through no cut: a unit atom of
  structured data such as `\{member}{name=age}`, `@frame`, `@row`, a body on a
  supertoken role, or a sample's, a pixel's, an instruction's, a cell's or an
  event's fields. On the command line the one search, `trex grep -t`, `trex
  scan` with its query and record patterns, `top`, `count-by`, `uniq`,
  `redact` and `rewrite` refuse it; Python's `Pattern` and `PatternSet` raise
  a `ValueError`, and PowerShell gives an `ArgumentException` with the id
  `TrexPatternReadsALayout`. Each had answered no match for such a pattern,
  which text never matches.
- A pattern naming a time assertion's stream reads the lattice an earlier
  pattern kept of the same bytes for as long as that pattern holds it. The
  plain-slice cache, full at 64 places, put out the place whose lattice was
  read least recently even where a pattern still held that lattice, which
  freed none of its memory and left the next pattern to read the stream
  anew; it now puts out a place whose lattice only the cache holds first.
- Detection reads a line of prose with a colon in it, and a list of
  sentences, as text, where it named them YAML: `The answer is simple: we
  keep the old rules.` reads whole as a YAML mapping of one entry, and a
  mapping or a sequence of words was taken as YAML's structure. The structure
  shows YAML now where a key with no space in it has a value that is a
  collection, a quoted or block scalar, or a scalar with no space in it;
  where two keys have no space in them; or where a sequence has such an
  item. A stream that declares itself YAML by a `%YAML` directive or a
  comment naming it is YAML as before.
- The mean edge curvature of the relation axis is the mean at any size. Its
  sum was 32 bits wide and wrapped once the curvatures passed 2^31, as the
  edges of a word heading a group of 60,000 others do: `trex relation` printed
  a mean of 5794.30 for them beside a least of -59997, where the mean is
  -29996.50. `mean_ricci` in Python, `MeanRicci` in PowerShell and
  `Curvature::mean_ricci` in Rust read the same.
- UTF-16 text whose last unit is a high surrogate alone, after a whole number
  of 2 KB chunks, decodes as any other text: the replacement character for it
  was written where there was no room, so `trex detect`, `trex grep` and the
  text lens stopped with a panic, and no file after it in the same run was
  read.
- Detection of a large input takes a small part of the memory it took.
  `trex detect` over 512 MiB of zeros under a 2 GB limit ends with its
  detection, at most 656 to 670 MB committed in three runs, where every run
  ended out of memory. The period scanner keeps the sums of a 64 KiB block
  at a time, where it kept sixteen bytes for every byte of input. A
  detection counts each byte value once for each 64 KiB block of its input,
  for its long spans' text and entropy, where the input's lattice kept a
  count for each 2 KiB. The deflate check inflates a stream's bytes alone,
  with no record of the symbols that made them, where it asked for four
  bytes for each byte of input. The pixel-row reading adds its blocks'
  spectra in at most 64 runs of consecutive blocks, fixed by the input's
  length: over 512 MiB it keeps 64 spectra, 32 MiB, where it kept one for
  each piece the cores divided the blocks into, 1.2 to 1.5 GiB and a
  different amount each run, and it adds them in the same order on any
  machine. Where the system refuses the memory for the spectral field,
  7.5 bytes for each byte of input, detection reads on without it and notes
  `the texture and period reading was not made: the system refused N bytes
  of memory`, its structure with no texture or period, where the process
  ended.
- Detection of a large text reads the regions inside it within the memory
  the process can take. `trex detect` over a 141.8 MB table of hex text ends
  with its detection under a 2 GB limit, at most 1,313 MB committed, and
  under a 1 GB limit at 289 MB, its structure noting that the 1.06 GB its
  texture and period need was refused; both had ended out of memory. Under
  4 GB and more it commits 2,272 MB, as before. The regions inside text,
  each base64 payload, JSON object and svg element, are read over the
  input's lex, which detection made whole in memory, about 1.1 GB for this
  file, whatever memory was left. Where the most that lex can take, a token
  for each byte, does not fit the memory the process can take, the lex is
  now written to a store, in memory or spilled as its size decides. Where
  the system refuses the store, detection reads on and notes `the regions
  inside the text were not read: <why>`, with no regions, where the process
  ended.
- The context summary reads no fold. `trex context` without `--field` or
  `--period`, `trex.axes.context()` without `detail=True` and
  `Measure-TrexContext` without `-Detail` print the counts, the record
  period, the live periods and the alignment, which come from no fold, so
  they read none, and of the axis fields they read the spectral one alone,
  for its change points. Over the 16 MB code campaign head the command
  commits at most 481 MB where it committed 6,381 MB, and under a 4 GB limit
  on its process it ends with its summary, the same in every run, where it
  ended out of memory asking for 2.86 GB for the related folds' readings;
  over the data, log, prose and wiki heads it commits 432 to 504 MB where it
  committed 3,307 to 7,732 MB. `--field`, `--period`, `detail=True` and
  `-Detail` read every fold as before.
- A process whose memory is limited, by a job object's limit on Windows or a
  cgroup's on Linux, keeps its readings and structures within that limit. The
  default lattice memory is now a share of the memory the process may use,
  and a structure is kept in memory only where the memory the process can
  still take has room for it; both had read the host's physical memory alone.
  A resident in a job of 4 GB a process kept a 296 MB file's 2.8 GB lex under
  a sixteenth of the 63 GB host, and ended when its scan's own memory passed
  the 4 GB. Under that limit the default is now 1 GiB, a quarter of it.
- A raw search's lazy span costs its own bytes a match: `trex scan --bytes
  'a.*?b' --count` over "a1b " repeated takes 57 ms at 80 KB, where it took
  128 s, and 23 ms at 8 KB, where it took 1.04 s. Each match had read on to
  the input's end to find its longest end, which a scan's spans, a pattern
  set's members and a stream's matches never read; the calls that do read
  it, `longest_end=True`, `-LongestEnd` and grep's longest syntaxes, read it
  as before.
- Detection checks a base64 run against the rest of its input in half the
  time or less: the order-3 model of the input's bytes finds each context by
  the context's own bytes, the empty, one-byte and two-byte contexts by
  their place in a table, where each byte of the input took up to four
  lookups in a map keyed by those bytes and hashed with SipHash. `trex
  detect` over DROID's 2.3 MB signature file takes 6.1 s where it took
  12.7 s, over an 8.5 MB Hadoop container log 5.6 s where it took 12.6 s,
  and over the prose and data 16 MB heads 0.82 and 0.85 of the time, every
  detection the same.
- Detection keeps the pieces and places PRONOM's signature search has tried
  in a set hashed with FxHash, where SipHash hashed each pair: `trex detect`
  over the data 16 MB head takes 0.79 of the time, over an 8.5 MB Hadoop
  container log 0.94 and over DROID's 2.3 MB signature file 0.98, every
  detection the same.
- Detection notes a JSON Lines, XML, YAML or record stream reading that the
  spill store stopped by a `TREX_SPILL` value it does not take, or by a count
  it did not meet, and names no type by it, as it already did for what the
  system refused the store. Such a reading had read as bytes of another kind:
  under `TREX_SPILL=sometimes`, `trex detect` over a JSON Lines file printed
  no `text/jsonl` and over a YAML file no `text/yaml`, and said nothing of
  why. It now notes, for one, "a JSON Lines reading the spill store stopped:"
  and the setting's words. Where the system refuses an XML detection the
  memory or a store, the detect lens's failure gives the XML reader's words,
  as `parse` gives them, naming what it was keeping, where it gave the
  system's refusal alone.
- A tar's sparse file is read through its map with its holes as zeros, in the
  old GNU form and the pax 0.0, 0.1 and 1.0 forms, where it was no member; an
  old GNU sparse entry whose map runs on into extension blocks no longer stops
  the archive, which read the first block as a header with a size that is no
  number. A tar entry's size in GNU's base-256 form or in a pax size record
  reads; a GNU header's times and sparse map are no longer read as a prefix
  of the name, save where its times are no numbers and the field is text, a
  prefix as Go's writer before 1.8 put it there and Go's reader takes it; and
  a pax path or a long name before a directory or a link is that entry's,
  where it named the next file. A tar header whose checksum does not hold
  stops the reading with an error naming its byte, as Go's and Python's
  readers stop: `trex detect` listed a member of Erlang's `bad_checksum.tar`
  beside detection's word that the header refutes a tar. A checksum summed
  over the bytes signed, as some old tars summed it, holds for detection and
  for the walk.
- A tar's sparse file that memory has no room for is read from a spill file,
  where it was an error naming the memory the system refused, or took the
  memory the rest of the reading needs. A copied member the system refuses
  the memory for goes to a spill file too, where the process ended.
- Table detection reads a comma table with a URL column, or with the two
  halves of a coordinate pair as two columns, as a table. A URL's path takes
  the commas after it, and two decimals with a comma between them lex as one
  coordinate pair, so each split after such a field was inside a token and
  no row counted as steady. A split may now be inside a URL or a coordinate
  pair, and still not inside a timestamp, an address, a number or a word, nor
  between a call's arguments. Over 1,570 `.csv`, `.tsv` and `.psv` files of
  public code, 220 read as tables where 212 did, and over 9,100 text files of
  no format no more read as one.
- Table detection reads a table some of whose records hold one field more
  than the commonest count, where every split of such a record is between
  tokens: a column only some rows fill, such as a plural one row of a file of
  abbreviations adds, or a value that holds the separator with no quote, such
  as a company named `Pavlova, Ltd.`. Such a table read as none, since nine
  in ten of its records had to hold the commonest count alone. Its columns
  are still that count, and the evidence counts the longer records
  separately, as `4 fields on 8 and 5 on 3 of 11 records`. Over the 1,570
  `.csv`, `.tsv` and `.psv` files of public code, 8 more read as tables and
  PRONOM's `containers.tsv` reads as one; of the 9,100 text files of no
  format, 2 SQL files read as tables too.
- `~/a/b` and `\\server\share` lex as one path token each, as the lexer's
  path rule says, where they had read as punctuation and words: `~` and `\`
  never reached the path rule. A UNC path takes two backslashes, a server
  name, a backslash and a share, so an escaped backslash in a string such as
  `"a\\nb"` still reads as it did, and so do a lone `~`, `~user` and a lone `\`.
- A count a container's header states is held to the bytes after it
  before a store is made for it, and a count those bytes cannot hold is
  refused as cut short: the packed streams, folders, substreams and files
  of a 7z header, the columns, indexes and cells of a record stream, the
  tracks of an event stream, the entries of an index file and the headers
  of a ZIP central directory. `trex detect` over a 7z file of 43 bytes
  stating 2^64 - 1 files ended on a capacity overflow and now says the
  header is cut short at the file count; over a record or an event stream
  of about 20 bytes stating as many columns or tracks it ended the same way
  and now reads the bytes as data. A ZIP file of 22 bytes stating 65535
  headers made room for them before it was refused. A record or event
  stream stating more rows or events than its bytes can hold reads the ones
  it has, with room made for no more than its bytes can hold.
- An MP4 or QuickTime track whose sample size table gives one size for
  every sample keeps that size once, with the count, where it kept a copy
  for every sample: `trex detect` over a file of 244 bytes stating
  4,294,967,295 samples of a byte asked for 17,179,869,180 bytes and
  ended, and now reads the samples the file has, the track's member ending
  at the first one the file cuts short.
- A FLAC frame's samples are made as its subframes are read: a constant
  subframe's once its value is read, and a verbatim subframe's or a
  residual partition's once the bits left are seen to hold them. A frame
  header stating eight channels of 65535 samples with nothing after it
  made 512 KiB for its first channel before it was refused as cut short,
  and now makes none.
- A reading whose store the system refuses the memory for says so, as a
  refusal of memory, where the process ended. The records a JSON text, a
  YAML stream, an XML document, a record stream or a table is read into, and
  their readers' working stacks, are reserved as a vector that may be
  refused grows, so the room refused comes back as `the system refused N
  bytes of memory` through detection and every reading: `trex tokens` over
  a JSON array of 32 Mi zeros under a bound of 593 MB says
  `JSON detection: the system refused 2684354720 bytes of memory` where it
  ended with `memory allocation of 2684354720 bytes failed`. The Python
  binding raises it as a MemoryError and Get-TrexToken as an
  InsufficientMemoryException.
- Through a structured reading (`csv`, `tsv`, `json`, `jsonl`, `xml` and
  `yaml`) a pattern reads a value either whole, by its head token, or by the
  words inside it, and never as its head followed by its own words. A value
  of one word has a head and a word with one span, so the case orbit, a
  quoted word within edits, a byte pattern, a byte class such as `\d` and `.`
  each gave such a value twice: through the table `level,host,n` /
  `TRACE,worker-22,5` / `trace,x,1`, `(?orbit:case "TRACE")` gave four spans
  for its two one-word fields and now gives two, and `.` gives one span a
  field, nine where it gave seventeen. Two atoms read one value as two for
  the same reason: `(?orbit:case "TRACE") (?orbit:case "TRACE")` matched the
  field `TRACE`, `"worker-22" "worker"` matched the field `worker-22` by its
  head and then its first word, and `\{string}:x =x` matched each one-word
  value; none of them matches now, as none matches the bytes. A literal
  equal to a whole value still finds its head, as `"worker-22"` finds that
  field, and a match that starts inside a value reads the words inside it,
  as `"worker" "-"` does. Over the test corpus the case orbit's repeated
  spans are gone: 25,659 in its 47 tables, 3,070 in its 934 YAML streams and
  2 in its 3 TSV files.
- An exact literal finds a header field, a key, an element's or an
  attribute's name, an end tag and a whole value through a structured
  reading, as its case orbit did: `"level"` found nothing in a table headed
  `level`. A scan tried an exact literal only on a token of the kind the
  literal's own bytes lex to, and a name, a head and an end tag are of no
  such kind. Over the test corpus it now finds 133 header fields, 13,033 YAML
  keys and 70 XML names and end tags it missed, and 912 more whole YAML
  values, each written as one token where the reading cuts it into several.
  A name or a head is tried only where its bytes are the literal, so a scan
  for one does no more work than it did.
- A GIF image, or a TIFF strip under LZW, PackBits or fax compression, whose
  header states more bytes than the system gives room for is refused with
  words. The room for the stated size was asked in a way that ends the
  process where it is refused: a GIF of 35 bytes stating 65,535 by 65,535
  pixels ended it with `memory allocation of 4294836225 bytes failed` where
  no more than 2 GB could be committed. That file is now refused for its
  data, `the image data of the image at byte 19: the data ends after 4 of
  4294836225 pixels`, since the room made ahead of the pixels is bounded by
  the data's bytes; memory the system refuses for the bytes is said in
  words, and a fax strip whose rows take more bytes than can be counted is
  refused in words as well.
- A PNG whose header states more pixels than can be counted is refused with
  words that say so. The bytes its rows take and the bytes of its pixels were
  multiplied from the width and the height with no check, and a count past
  what 64 bits hold wrapped. An image of 2,147,483,647 by 2,147,483,647
  pixels at 64 bits a pixel was refused as `the rows take
  18446744041497296903 bytes and the image data holds 1`, a figure that is
  not the image's; and a width and a height chosen so that the wrapped count
  came to the length of the file's own image data, 1,078,857,907 by
  2,137,300,004 over 1,412 bytes of rows, ended in a panic. Both are now
  refused as `an image of` the width `by` the height `pixels at 64 bits a
  pixel, which takes more bytes than can be counted`.
- A lone quoted word matches only a span that is a token. `"Jul"` over the
  line `Jul  1 09:00:55 calvisitor` matched `[0..3]`, where the line's tokens
  are the timestamp `Jul  1 09:00:55` and the word `calvisitor`, and
  `"Jul" .` over the same line rightly found nothing: over Loghub's
  Mac_2k.log `trex scan '"Jul"' --count-matches` gave 2,000 where there are
  none. A scan for one word reads the bytes around each place the word
  occurs and lexes no more than it must, and that reading took for a word
  what a longer token holds: a month before a day and a clock, the month of
  `10/Oct/2000:13:55:36`, the `h` of `100 km/h`, the `C` of
  `x, 12.3456,45.6789°C`. It also missed words that are tokens: a unit after
  a card number, a phone number or a coordinate pair, a word after a char
  literal that holds a space, `_x` after `512KB`, `ms` in `'x y''ms'`. It now
  asks the lexer wherever a longer token could hold the word or reach it,
  over the word's own run of bytes or over its line. The readings that share
  it are right in the same places: `\W` no longer steps over a word right
  after a number or one written in letters past ASCII, `\N` no longer gives
  a timestamp's day or digits inside a URL, a path, an email or a char
  literal, and `"let" \W "="` no longer takes a number for the word. A scan
  cut across the cores read a high-entropy run at a chunk's start without
  the bytes before the chunk, so letters inside it matched as words, and
  reads it with them now. Over 2,539 files, every text file of the corpus
  and the campaign files, 65,367 lone words find the 2,658,205 spans the
  token walk finds, and over 432 million generated lines 1,532,118,499 do.
  On a one-unit build made as the release is made, over 101 rounds and 31
  files, the scan of a common, a rare, an absent word and a month name takes
  0.95 to 0.97 of the time it took over files of 1 to 16 MB and 0.93 to
  0.99 over Loghub's 2,000-line logs, by the middle file of each, where a
  second copy of the old build read 1.00 to 1.01 and 0.99 to 1.00. A month
  name over the six logs whose lines open with a timestamp takes 0.70 to
  1.00 of it, and finds nothing where it found up to 2,143 spans.
- A quoted word followed by more atoms finds what the token walk finds.
  Such a scan lexes only around each place the word occurs, and it lexed a
  few bytes from the word, which cut a token that reads on and read its
  pieces as tokens: `"match" \T` over `match Jul  1 09:00:55 x` found
  nothing where the line holds the word and a timestamp; `\N:n` over the
  line `#define TwoOverSqrtPiMinusOne 0x1.06eba8214db69p-3` repeated eight
  times bound `0x1`; the first `"a9e" .` in Loghub's OpenStack_2k.log was
  found at the end of the id `54fadb412c4e40cdbaed9335e4c35a9e`, which the
  lexer reads as one token; the first `"_1e" .` in `a@b.co_1e-52026/11/10`
  was passed over; and a split settled matches from a prefix cut inside a
  token. The scan now lexes whole lines, from the start of the word's line
  to the end of the line that holds the tokens the pattern can reach, and
  a prefix ends at a line's end. Over 2,539 files, every text file of the
  corpus and the campaign files, 330,694 such patterns find the 10,074,534
  spans the token walk finds, where the scan before this change gave
  36,984 different answers, and over 9,600,000 generated lines 142,809,480
  do. Where the lines a word needs reach 64 KiB the scan is left to the
  token walk, which answers right and slower: over the campaign files that
  leaves to the walk 123 of 408 such patterns in the code file of 4 MB and
  133 of 548 in the one of 16 MB, whose longest line is 107,688 bytes, and
  108 of 458 in the data file of 16 MB, whose four long lines reach
  294,356 bytes, where the scan before left 0, 0 and 76. On a one-unit
  build made as the release is made, over 31 rounds, every match of a
  rare word and the token after it takes 0.18 of the time it took, a
  bound match of a rare, an absent or a month word 0.08 to 0.18, and a
  common word 1.00 to 1.02, up to 1.8 over Loghub's BGL log, where a
  second copy of the old build read 0.99 to 1.01. The registers of a
  bound number at a scan's spans take 1.05 of the time by the middle file,
  0.26 over a data file of 1 MB, and up to 2.9 over the code file of 1 MB,
  whose line of over 64 KiB leaves its scan to the token walk.
- A scan left to place itself, which is every scan on every surface unless
  told otherwise, stops running twice. A pattern that reads only token kinds
  started the device and ran both the CPU engine and the device in every
  process, because what a race measured ended with its process: a 12-byte file
  took 141 ms against 42 ms under `--cpu`. Now the race is stored for the host.
  The first two runs at a size race, later runs read the answer, and a scan
  the CPU engine is measured to win never starts the device. A process that
  has to start the device counts the start in the device's time, measured
  apart from a process whose device is already running. Over a fresh store of
  the host's races, the fifth run, which reads the stored answer, took 68 ms
  over 12 bytes where `--cpu` took 59, 98 against 101 over 9.4 MB and 498
  against 489 over 94 MB; the first two, which race, took 239 and 251, 326 and
  391, and 939 and 942 ms. Each of those is one run, with no rounds, spread or
  second copy, and the 141 and 42 ms were taken at another time, so each pair
  is against `--cpu` at its own time and the two pairs are not against each
  other.
- A stream, and so a followed file, keeps two matches a chunk's edge could lose.
  A pattern that can end on a line anchor, which reads the token after it,
  commits once that token has arrived, so `"a" $` over `a` and then `b` finds what
  the whole input holds. An attempt of a pattern with no bounded length that a cut
  word stopped is not over, so `"a" "END" \W*` finds its match however the bytes
  arrive.
- An email, an IPv4 address, a CIDR block and a time with a zone read whole
  before the dot ending a sentence, so `\E`, `\I`, `\C` and `\T` find them and
  `trex redact` masks them. `write to bob@x.com.` read as five tokens with no
  email among them, `10.1.2.3.` as two numbers, `10.0.0.0/8.` as an address, a
  slash and a number, and `2026-11-04T01:02:03Z.` as a time without its zone. A
  MAC address reads whole before a colon or hyphen with no letter or digit
  after it. `1.2.3.4.5` is still no address, and `12:30:45-13:00:00` is still
  two times.
- A URL leaves out the punctuation closing the text around it: a run of `.`
  `,` `;` `:` `!` `?` and backticks at its end, and closing brackets more than
  it opens. So
  `(https://a.com/x).` holds `https://a.com/x`, and `https://a.com/x_(y)` keeps
  its bracket. A path leaves out a final dot unless its last component is dots
  alone, as in `../..`, and a version's pre-release or build leaves one out too.
  So a match of `\U`, `\L` or `\V` there no longer holds that punctuation.
- A token class with two or more `&&` matched a token that matched the
  first part and any one of the others: ``[\W && \h && `.*f.*`]`` matched
  `dead`. Union applies first and the operators apply left to right, so
  `[A && B && C]` matches only a token that matches all three.
- A run of 13 to 19 digits is a payment card only when it opens with a
  prefix a card network issues, at a length that network issues, and
  passes the Luhn check. Luhn alone passes about a tenth of digit runs, so
  about one epoch time in milliseconds in ten, and long ids such as
  snowflake ids, lexed as cards: `\N` skipped them and a card redaction
  masked them. The `issuer` field also names Mir.
- A report template naming `${path}`, `${line}`, `${col}`, `${start}`,
  `${end}`, `${pattern}`, `${rule}`, `${severity}`, `${message}` or
  `${fix}` is refused when the pattern also binds a register of that name,
  with an error saying to rename the register. It wrote the report field
  in the register's place: `"at" \N:line` with `--format '${line}'`
  printed the match's line, not the number.
- A POSIX name in a byte-pattern class, such as `[[:alnum:]]`, was read as
  a class of `[`, `:` and the letters of the name followed by a literal
  `]`, so `` `[[:alnum:]]+` `` did not match `ab12`. It is the POSIX set,
  and an unknown name such as `[:alphanum:]` is refused.
- A character written in a byte-pattern is one atom, so `` `é+` `` repeats
  `é`. The pattern was read a byte at a time, so the `+` repeated the last
  byte of `é` and `` `é+` `` matched only a lone `é`.
- Inside a token, `.`, a class and `\p{...}` read an overlong UTF-8 form,
  such as E0 80 80 for U+0000 or F0 8F BF BF for U+FFFF, as malformed
  bytes, as Rust's and Python's UTF-8 decoders do. Each was read as the
  character it spells, so `` `.` `` matched the three bytes E0 80 80.
- A byte-pattern nesting groups deeper than the pattern parser's limit, 250
  in a release build, is refused with a message naming it, the groups of a
  byte-pattern between backticks counting with the token pattern's around
  them. Ten thousand nested groups overflowed the stack and ended the
  process.
- A rewrite and a rule's fix keep the bytes their template references:
  `${0}`, `${N}`, `${name}`, `${name[i]}` and `${name[*]}` with no
  accessor give the matched bytes as they are. A byte that is no part of a
  UTF-8 character came out as U+FFFD, the three bytes EF BF BD, so
  rewriting a file that holds such bytes changed bytes the template kept.
  An accessor still reads the bytes as text, each such byte as U+FFFD.
- A JSON report gives bytes that are not UTF-8. A match, a capture, a record
  or a table's key holding such bytes carries `bytes` beside its text, in
  base64, as ripgrep's JSON writes them; such a capture is an object, the
  form a nested capture has. `text` stays, each byte that is no part of a
  character U+FFFD, and text that is UTF-8 gains no member.

- A strict decode of bytes with no byte order mark as UTF-16 needs text
  that is four in five ASCII or holds eight letters of one script, over
  bytes that are not themselves four in five printable ASCII: an 8-byte
  binary header whose byte pairs land on CJK letters, and 8-bit text with
  a stray high byte, read as data and text, as they are.
- Bytes are read as UTF-16, behind a byte order mark or with none, only
  where the text they decode to reads as text: its spectral entropy is
  0.559 or more, or a fused reading of 24 readings of its profile scores
  it as text. A binary a strict decode read, such as brotli's
  empty.compressed.18 (`01 0B`, then `00 58 16` over and over), a text a
  strict decode read in the byte order it was not written in, and the
  pixels of a picture that open `FF FE` or `FE FF`, up to 8 MB of them
  behind the mark, read as UTF-16 text. Behind a mark, a text of fewer
  than 16 code units is too short to read and is UTF-16 as the mark says,
  so a file that is only the mark is an empty text. The fused reading is
  a logistic regression fitted on texts of the corpus and of 38 languages
  written as UTF-16, each in its own byte order against the other; on the
  texts held out of the fit, 16,059 of 16,093 that a strict decode reads
  in their own byte order read as text and none of the 26 it reads in the
  other order, and behind a mark 11 real UTF-16 files did and none of 23
  picture regions. The line windows decode by the mark alone, as they
  read part of an input.
- Bytes that are well-formed UTF-8 read as text when fewer than 2% of
  them are control bytes other than tab, line feed, vertical tab, form
  feed, carriage return and escape, and, where they hold any, their
  entropy is 1 bit a byte or more. One such byte made them binary data: a
  text that ends in a DOS Ctrl-Z, an autoconf configure script with a bell
  character, a terminal capture. Detection named such text binary data or
  misread it as audio, pixels or machine code, and a stretch of text
  between the regions found in a file read as data the same way. The share
  and the floor are measured: 598 of 827,564 files were well-formed UTF-8
  that read as data for such a byte, 404 of them text and 191 binary when
  read by hand, and the rule reads 253 of the texts and none of the
  binaries as text.
- A timestamp written with a comma before its fraction of a second, as
  ISO 8601 allows and log4j and Python's logging write it
  (`2015-10-17 16:52:25,635 INFO`), is one token, fraction and all, where
  a date and a clock with seconds come before the comma and a space or a
  tab follows the digits, and its value carries the fraction. It lexed as
  a timestamp, a comma and a number.
  A clock with no date before it, or digits followed by a comma, a
  semicolon or a line end, as in a table's cells, lex as before. Over
  827,562 files of the corpora, the dated form with a space after it
  occurs 4,007 times, in two logs and two test sources, and never in a
  table.
- A hexadecimal floating literal, as C, Java and Go write one
  (`0x1.8p-1`, `0x1p10`, `0x.8p1`), is one number on every surface, and
  its value is exact: `0x1.921fb54442d18p+1` is
  3.141592653589793115997963468544185161590576171875. It lexed as up to
  six tokens, `0x1`, `.`, `8`, `p`, `-` and `1`, and a long fraction as
  base64. A literal with a letter after its exponent, as C's `f` suffix
  is, lexes as before, as `1e3f` does. A literal whose value takes more
  than a million digits reads no value, as a sum or an average past a
  million places reports none: binary128's extremes are about 4,900 and
  11,500 digits. An index an older TREX wrote is refused and must be
  built again, since the numbers it records for a file holding such a
  literal differ.
- A tar header whose octal fields open with spaces, as GNU tar writes
  them, is read; it was refused as having no checksum.
- A Java class file of a version before 56 (Java 12) is taken with any
  minor version, 45.3 among them; only later versions pin the minor to 0
  or 65535.
- An Ogg stream whose first packet is an OGM video stream header is
  video, with its codec, width and height as fields.
- A units listing (`trex tokens --super`, Python's
  `trex.tokens(super=True)` and `Get-TrexToken -Supertokens`) counts each
  unit's tokens in one walk over the reading's tokens. It checked every
  token of the reading for every unit shown by its length in tokens, so
  its time grew with the units times the tokens. The listing of
  fuzzdata2.db's xsql member, 587,986 units over 6,778,522 tokens, took
  1,884 s and now takes 3.6 s. The listing of largeFile.graphml read as
  XML, 5,391,015 units over 10.9 million tokens, ran past 1,157 CPU
  seconds without finishing and now takes 63 s. Every count is the same
  as before. Units that nest are counted before the listing starts, into
  a store that spills when it is large, and a reading whose tokens or
  units are out of order is counted by checking every token, as before.
- A lossless or JPEG-LS scan whose data runs out before its last samples
  now maps those samples back to the end of its data. The zero bits read
  past the end were taken off the count of bits read, so in a release build
  each such sample's map entry held about 65,530 bits and every later
  sample's source lay past the end of the file; a debug build stopped there
  on the subtraction.
- A literal in a token pattern matches text past ASCII: `"café"` finds
  `café`, `"日本語"` finds `日本語`, and `(?orbit:case "CAFÉ")` finds `café`.
  This covers a quoted literal, a guard's literal, a silhouette's
  characters, and a character written bare or after a backslash. A
  backslash before such a character is that character, as it is before an
  ASCII one, so `"a\éb"` finds `aéb`. Each byte of such a character was
  read as a character of its own, so a literal with one matched nothing,
  the bare pattern `é` matched the two tokens `Ã ©`, and the pattern
  `trex escape` wrote for such a text did not match it. An unknown
  `\{name}` is reported as it is written.
- A scan over a database member whose header's store the system refuses as
  the scan starts ends with that refusal as its error; it panicked. An XML
  namespace declaration too long for the memory, read where the system will
  not say the spill folder's free space, is refused as the system's refusal
  of the spill store; it was refused as a document that does not read.
- A PNG whose image data does not inflate is refused at the byte of the
  file where the data breaks, read through the chunks that hold it, and a
  TIFF strip or tile that does not inflate at the file's byte, from the
  strip's offset; each was refused at the byte inside the data joined from
  the chunks, or inside the strip.
- Memory the system refuses for a GIF's or a PNG's pixels or a PNG's rows
  is said in words, as the system's refusal of that many bytes beside what
  they were for; the process ended there.
- A brotli stream's room for its first meta-block is made in one call,
  which the system gives or refuses whole. It was asked for in one call and
  made in a second, and another thread could take the memory between the
  two, which ended the process.
- A gzip file, a zlib stream and a ZIP member name the byte of the input
  where their deflate data breaks or the system refuses the memory for its
  bytes. Inside the data they named the byte counted from the data's
  start: a zlib stream's two short, a gzip member's short by its header and
  every member before it, so a fault in a file's third member named a byte
  near the file's start, and a ZIP member's a byte of its own data where
  the archive's other errors name the archive's. A stored block whose
  length and its complement disagree as the third member of a gzip file
  after two of 27 bytes is `gzip: a stored block whose length and its
  complement disagree at byte 65`, where it was `at byte 1`. Built as it
  ships, in one codegen unit, with every function of both builds placed at
  the start of a 64-byte line, against the build before with a second copy
  of it in the same rounds: 28 gzip files decode as gzip files and as zlib
  streams in a median of 0.916 to 1.081 of the time over 31 rounds, where
  the copy read 0.905 to 1.094, and the 15 whose median read over 1 and
  over the copy's read 0.951 to 1.029 over 101 rounds, where the copy read
  0.940 to 1.020; no file is told apart from the copy. The native build
  gave 0.928 to 1.090 over 31 rounds, where its copy read 0.901 to 1.284,
  and 0.963 to 1.043 over 101 rounds for its 13 such files, where its copy
  read 0.963 to 1.058.
- A followed raw search whose match ends a lazy span, as
  `trex scan --bytes 'a.*?b' FILE --follow` reads, reports each match once
  the bytes that decide it have arrived, on every surface that follows a
  file or a stream. The span's own reading, ranked below the match, goes on
  past it, and the search waited for that reading to end, which with `.`
  taking every byte it never did: nothing was reported until the stream
  ended, and the whole stream was held. A stream of such matches is now held
  about a chunk at a time, and a greedy span still waits, since a later byte
  can carry it further.
- An input of 64 KB or more, whose lex is cut across the cores, gives the
  tokens a lex of it in one piece gives, whatever quotes are in it. The cuts were
  kept out of quoted strings by a scan of the input's quotes that read a quote
  inside a high-entropy blob, or a single quote inside a URL, as opening a
  string. Past such a quote the scan lost the strings the lexer reads, so in
  binary data a cut could be made inside one, and the tokens after it differed: of
  the corpus's file-type fixtures, fixture.psd gave 10,486 tokens where one
  piece gives 10,289, fixture.woff 14,912 for 14,814 and
  fixture-sony-zv-e10.arw 35,492 for 35,339, and `trex scan --binary '\W'` found
  1,113 words in fixture.psd where there are 1,105, and 2,578 in fixture.woff
  where there are 2,562. The restart points a lattice keeps and the windows lexed
  around a literal were placed by the same scan. A cut is now taken after a
  newline that no string crosses, which the bytes beside it show, and a stretch
  with no such newline is cut at whitespace outside the strings of its line, read
  as the lexer takes them.

### Command line

#### Added

- `trex resident off` keeps every run of every trex build of the user from
  asking or starting a resident, whatever the run's environment, through a
  file each run looks for: `trex\resident.off` in the local application data
  folder on Windows and `trex/resident.off` in the configuration folder
  elsewhere. It asks a running resident to stop, `trex resident on` takes it
  back, and `trex resident status` says what keeps runs from a resident.
  `TREX_RESIDENT=off` still does the same for one process.
- `trex PATTERN [FILE]...`, the one search, prints the lines a pattern finds
  as `trex grep` prints them, each pattern read by inference as a token
  pattern or a byte search where no switch names the grammar, and an even
  count settled over the first file named, read in pieces of 64 KiB, the
  first piece where the two readings differ deciding. A tie or a close call
  is named on the standard error with the switch for the other reading. It
  takes `trex grep`'s letters, `-h` being help as in every command; a switch
  only one grammar takes, beside patterns that all read the other way, is
  refused by name; and patterns of two readings in one command select a line
  where either finds a match. `--explain` names how each pattern was read and
  why; `--first N` and `--last N` keep a file's first or last N matching
  lines, or with no pattern print `trex head`'s or `trex tail`'s lines;
  `--lines A..B` is the window searched, or with no pattern `trex lines`'
  window; `--spans` reports the matches as `trex scan` does; and `--top KEY`,
  `--count-by KEY` and `--uniq KEY` group them as the tables do. Where `trex
  grep`'s run would ask a live resident, over 1 MiB or more of named files or
  a walk, the one search asks it as well, unless one of its own switches is
  given: with a resident alive, a search of a 16 MB file takes 0.64 to 0.84 of
  the time alone as tokens and 0.73 to 0.87 as bytes, printing the same lines.
- A resident holds the reading a tie settled, by the pattern and the input's
  content key, and the one search asks it before reading the tie again: about
  0.34 ms an ask, against 7.5 ms for a typical tie read over 1 MB and 0.33 s
  for the slowest. With `TREX_RESIDENT=off`, or no resident running, the tie
  is read each time.
- At `--grain super`, every axis command, and `context`, which always
  reads supertokens, takes `--layer NAME`: `role`, the role cut's units;
  `line`, `sentence`, `clause`, `paragraph` or `document`, the text's;
  `record`, the records of the cut detection reads the input through; or
  `partition`, the units `--partition FILE` gives, one a line, its start
  and end in bytes. With no layer, rule or partition given, the layer is
  the one detection reads the input at: `line` for a log, `sentence` for
  prose and `role` otherwise. `--sentence-marks`, `--line-ends` and
  `--clause-marks` name the rules a sentence's and a clause's ends are read
  by: by default a mark, or a line end, before a word that does not begin
  in lowercase ends a sentence, and every comma, `;`, `:` and dash ends a
  clause. The first line names a layer other than the role cut's. `trex
  tokens --super --layer
  NAME` lists the layer's units with their lengths in tokens. `trex siblings
  --by content` cuts each file into a text layer's units alone and pairs
  those; a partition and the records, units of the first file, are refused
  there by name.
- `trex units` reads each unit of a layer against the others: the nearest
  earlier unit of its key and how many earlier units have it, the same of
  its tokens' shape classes, the seam strength of the cut before it and the
  binding of the cut after it. `--key` names the key, `text` (the default),
  `folded` or `orbit`, its tokens each under `--group`, and `--below NAME`
  the layer whose units each unit contains: the units inside it, those
  crossing its end, and the fewest, most and mean tokens of those inside.
- `trex relation --references` prints how many numbers were read; the
  length claims matched, beside the matches chance gives; the offset claims
  matched of those made, beside chance; the links and the counts matched;
  and the longest chain of records with the byte it starts at.
- `trex magnitude --numbers` prints what the numbers share below their
  values: how many read, how many did not and how many are zero; the
  finest digit as a power of ten with the decimal places it gives; the
  step; the counts of each leading digit from 1 to 9; and their distance
  from the leading-digit law.
- `trex seam` prints the lean over bytes and over tokens: the units read, the
  shares leaning ahead, behind and neither way, the turns, and the
  persistence.
- `trex magnitude --numbers --lens EXPR` prints the lenses the numbers were
  read through, the kinds of unit with how many numbers each gave, and over
  the integers the bits they use, as in `integers: bits 2 to 8 of 16 used`.
  With `--grain super` it lists each supertoken of the lens's reading with
  the numbers of its tile.
- `trex echo` gives each of the strongest echoes its gaps beside its period:
  `beat`, `random` or `bursts` and the spread, as in `disk x3 period ~16 B
  beat (spread 0.273)`.
- `trex tokens` over the `bits` cut and the `pixels` cut lists a position a
  line, `[k..k+1] atom 410 x=1 y=0 bit=12 width=12 (input 1..3)`, with
  `color=#rrggbb` beside a palette index or CMYK inks. `--json` gives the
  same keys, and `--super` lists the units of the view a scan reads, each
  spanning the positions it holds.
- `trex grep PATTERN [FILE]...` prints the lines a pattern finds as GNU grep
  prints them, and exits 0 for a selected line, 1 for none and 2 for an error.
  A pattern is a basic regular expression, `-E` extended, `-F` plain text, `-P`
  a raw search, and `-t` a token pattern, each line lexed alone with a quoted
  string's inside lexed too, so `-t '\E'` finds the address in `"amy@x.com"`.
  It takes grep's flags and is held byte for byte over 1233 command lines: 875
  to grep 3.0, and to grep 3.12 the 358 whose input is binary, holding a NUL
  outside `-z` or a byte that is not UTF-8. It follows 3.12 there: a NUL turns
  a file binary at the read it comes in, 96 KiB rounded up to whole pages of
  the host's memory, the lines that end before that read print, and
  `trex grep: NAME: binary file matches` goes to the standard error. `-G` and
  `-E` read as grep under a UTF-8 locale. A
  directory walks with or without a flag, skipping hidden and ignored files,
  `--hidden` and `--no-ignore` widen that, and `-r` reads everything. With no
  path, what is piped or redirected in is read, and with neither the current
  folder walks. A file with a UTF-16 or UTF-32 mark is decoded, every other
  file is its own bytes, `-U` reads every file as its bytes, and `--decode`
  decodes what a token pattern would. Under `-z` a line ends at a NUL, a line
  feed is a byte like any other, no NUL makes a file binary, and a NUL follows
  each line and each match it prints, as `sort -z` and `find -print0` read.
- `trex grep` reads few of a large file's bytes one at a time. A pattern's
  places are found across a buffer by a byte search, for a class, an
  alternation or a word in either case as much as for plain text, the state
  table reads only around them, a printed match's end comes from a table of its
  own, and `-w` asks about a word's edges without a table of every word
  character. Over text, code and log files of 8 to 94 MB, a walk of a source
  tree and an empty file, 117 of 150 jobs from a plain word to `-o -i` and `-w`
  over a class take less time than ripgrep 15.2.0, as little as 0.202 times its
  time, and through a resident 122 of 150, as little as 0.165. The empty file,
  where a run is the process starting, takes 0.97 to 1.09 of ripgrep's time.
- `trex grep` streams a large file across the cores: each core reads a piece of
  about 1 MiB through a buffer of its own and searches it there, and the lines
  the pieces hold print in order, so the file is read once and never held whole.
  A 94 MB file takes 0.31 to 0.48 of the time of ripgrep 15.2.0 for a word, a
  word in either case and `-o`, where reading it whole took 0.58 to 0.82, and a
  walk of 330 MB in eleven files of up to 94 MB takes 0.77 of it, where it took
  1.49. Where each line is read alone, as for a token pattern, and for context
  lines, `-v`, `-m`, `-l`, `-L` and `-q`, a file is read whole as before, and so
  is one whose head holds a byte order mark or a NUL; a NUL further in has the
  file read again whole.
- `trex grep -c -v` counts the lines between two lines holding a match by
  their line feeds, where it read each of them, and through a resident it
  takes that count from the line feeds kept for a file the resident holds.
  What it prints is unchanged. On Windows 11 Pro on an AMD Ryzen 9 7900X,
  built as it ships, in one codegen unit, over 31 rounds with ripgrep 15.2.0,
  the build before and a second copy of the build before taking turns and 10
  to 21 cores of other work running: through a resident, `-c -v the` over a
  10 MB log takes 0.93 of ripgrep's time where it took 1.12, and 0.81 of the
  build before (0.77 to 0.91 between the quartiles, the second copy 0.98);
  `-c -v -E '[0-9]'` over 10 MB of prose takes 0.86 of ripgrep's time where it
  took 1.03 (0.82 of the build before), and `-c -v the` over 8 MB of code 0.86
  where it took 0.97 (0.90). Alone the same three take 0.93, 0.81 and 0.91 of
  ripgrep's time where they took 1.00, 0.88 and 1.02, and over a 94 MB file
  the count of the lines with no digit takes 0.57 where it took 0.80 (0.69 of
  the build before, the second copy 0.99). The 69 other jobs on the 8 to 10 MB
  files take 0.94 to 1.07 of the build before alone and 0.85 to 1.16 through a
  resident, where the second copy reads 0.91 to 1.09 and 0.90 to 1.48.
  Two lines holding a match, one right after the other, have no line between
  them, and the count is not called for that stretch of no bytes. Over a 10 MB
  log whose every line holds a digit, `-c -v -E '[0-9]'` alone then takes 0.907
  of ripgrep's time over 401 rounds, where the build before this entry takes
  0.910 and this entry without that step 0.921: by wall time 1.005 of the build
  before (0.926 to 1.084 between the quartiles), where two more copies of the
  build before read 1.003 and 1.004 of it, and by processor cycles 1.004, where
  the copies read 1.002 and 1.010.
- `trex grep` over one file writes the lines it prints as it finds them, where
  it wrote them when the file was done. On a terminal and under
  `--line-buffered` each line shows as it is found inside the file as well as
  between files, to a pipe the output leaves 64 KiB at a time while the search
  runs, and a pipe closed by its reader ends the search at its next write. A
  walk and a run through a resident keep each file's lines until the file is
  searched, as before. What is printed is unchanged. Measured as the entry
  before this one, alone, over 31 rounds with 11 to 21 threads of other work
  running, by processor cycles: `-C 2 whale` over a 10 MB log takes 0.91 of
  the build before (0.85 to 0.99 between the quartiles, a second copy of the
  base build 1.01) and 0.72 of ripgrep's wall time where it took 0.77; over
  10 MB of prose it takes 0.94 of the build before (0.91 to 0.99, the copy
  0.99), and `-o -i whale` over the log 0.94 (0.92 to 0.97, the copy 0.98).
  The 57 other jobs take 0.92 to 1.05 of the build before, where the copy
  reads 0.96 to 1.04.
- `trex grep -A`, `-B` and `-C` keep the lines before a match in buffers they
  use again, and count the lines between two groups only where `-n` numbers
  them. What is printed is unchanged. Measured as the entries before this one,
  by processor cycles: `-C 2 whale` over 10 MB of prose takes 0.94 of the
  build before alone (0.88 to 1.00 between the quartiles, the copy 0.99) and
  0.95 through a resident (0.86 to 1.04, the copy 0.99); over 8 MB of code
  0.97 alone (0.91 to 1.02, the copy 1.01) and 0.98 through a resident (0.89
  to 1.08, the copy 1.05); over a 10 MB log 1.00 alone and 0.95 through a
  resident (0.93 to 1.00, the copy 1.00). The 72 other jobs take 0.94 to 1.07
  of the build before alone, where the copy reads 0.96 to 1.04, and 0.95 to
  1.07 through a resident, where the copy reads 0.91 to 1.31.
- `trex grep -c` for a plain string, with `-w` or without, counts a line at
  its first occurrence and goes on at the next line feed, with no search for
  where the line began. The count printed is unchanged. Measured as the
  entries before this one, by processor cycles, alone: `-c the` over 10 MB of
  prose takes 0.87 of the build before (0.85 to 0.92 between the quartiles,
  the copy 0.99); `-c e` takes 0.86 over the prose (0.84 to 0.91), 0.86 over
  8 MB of code (0.83 to 0.89) and 0.87 over a 10 MB log (0.84 to 0.96);
  `-c -w the` over the prose 0.90 and `-c whale` over the log 0.91. Through a
  resident `-c e` takes 0.93 over the prose and 0.94 over the log, and
  `-c whale` 0.94 over the prose and 0.93 over the code. The other jobs take
  0.96 to 1.12 of the build before alone, where the copy reads 0.96 to 1.04.
  Eight read above the copy, five of them searches of the log, whose lines
  nearly all hold a match (the highest `-c -i -w whale` at 1.12): this build
  puts a loop of the line search, the walk back to a line's start, across a
  64-byte line, which the build before it did not.
- `trex grep` finds the start of a line holding a match with the vector
  search, where it walked back from the match a byte at a time. Where nearly
  every line of an input holds a match that walk was a large part of the
  search, and a build that put its loop across a 64-byte line read 2 to 6
  percent slower by processor cycles on such an input than a build that did
  not, as the entry before this one tells. What is printed is unchanged.
  Measured as the entries before this one, alone, by processor cycles: over a
  10 MB log in which 53,048 of 60,841 lines hold the word, `-c -i whale` takes
  0.89 of the build before (0.87 to 0.95 between the quartiles, the copy
  0.99), `-c -E 'whale|ship|ocean'` 0.89 (0.86 to 0.98, the copy 1.00),
  `-c -i -w whale` 0.90, a search for twelve words 0.89 and `-o -i whale`
  0.94; a second pass reads the five at 0.92 to 0.99. The 70 other jobs take
  0.93 to 1.06 of the build before, where the copy reads 0.95 to 1.06, and at
  101 rounds the searches of short lines, `-C 2 whale` over prose and code and
  `-n whale` over code among them, read 0.98 to 1.01. Through a resident the
  five read as before: 1.00 to 1.06 of the build before, where the copy reads
  1.00 to 1.05. Where lines are long the walk was longer: over a 48 MB text
  dump of 104,555 lines, 481 bytes at the median, whose matches are about 460
  bytes into their lines, `-c -i NAME=` takes 0.70 of the build before by
  processor cycles (0.55 to 0.92 between the quartiles, the copy 0.99) and
  `-c -E 'name=|text='` 0.78 (0.59 to 0.84, the copy 0.97); by wall time,
  which the reading of such a file across the cores sets, the two read 0.99
  and 0.94, where the copy reads 0.96 and 1.09.
- A `trex tail -n` or a range of lines, `trex lines A..B` or `--lines A..B`,
  whose every input is a file of 8 MiB or more, the size a resident holds, goes
  to a running resident a grep started, which cuts the window through the line
  feeds it keeps of the file rather than reading the lines ahead of it, as a run
  alone counts them. Every other listing runs alone: a head, a plain tail, and a
  listing of a smaller file, a folder or the standard input, one that follows
  its file, and one whose output is a terminal. A listing that may ask reads its
  words and the sizes of its files, looks for a running resident by one open,
  and asks it. The resident holds each file of 8 MiB or more
  a listing names, as it holds a search's, and reads a window of a file that
  opens with a byte order mark, or one holding a NUL byte, from the disk as a
  listing alone does, so what prints is the same. Over 31 rounds after 3 warm
  on a computer busy with other work, with a resident holding the files, a
  numbered tail of 10 lines and the 10 lines in the middle took 0.76 to 0.87 of
  the build before's time over 9.9 MB of prose, 0.76 over a copy the resident
  first held for a listing, and 0.26 over 94 MB; the same jobs over 55 KB to 5
  MB, and every head and plain tail, ran alone at 0.92 to 1.15 of it where the
  build itself listing alone took 0.91 to 1.11. With no resident running every
  listing took 0.97 to 1.11 of the build before's time and the build alone 0.95
  to 1.12.
- `trex grep` has two more routes through a file a resident holds, the split's
  `walk` and `column`, for a search of whole words under `-w` or between two
  `\b`, one of several, or a run of them, each also under `-i`: `walk` reads
  every token of the file, and `column` a column of marks beside the tokens, for
  a search of one word or one of several. Each finds where the matches start,
  and the search reads each line holding one whole, as it reads a line by any
  route, so what prints is unchanged. `--route walk` and `--route column` send a
  search down one, making the file's tokens where the resident keeps none and
  keeping them. The fixed order takes neither, since neither was faster than
  grep's own search: through a resident holding the files, with the tokens kept,
  over 31 rounds after 3 warm on a computer busy with other work, a count of a
  word under `-i` (common, rare and dense), of either of two words, and of
  either of two words under `-i` took 1.40 to 2.77 times grep's own time by the
  column and 9.2 to 10.1 by the walk over 9.9 MB of prose, 3.36 to 9.71 and 43
  to 52 over 94 MB, and 1.55 to 2.66 and 44 to 72 over a 10 MB log. A run of
  words, which the column does not read, went by grep's own search at 0.99 to
  1.07 when sent down the column, and took 9.3 to 49.7 times by the walk. The
  split reads the tokens on one core where grep's own search runs across the
  cores. Making the tokens took 1.26 s over the 94 MB, where a count by the
  column took 88 ms once they were kept.
- A large `trex grep` leaves a resident behind it, which the runs after it ask,
  so they start no worker pool of their own. `trex resident status` says
  whether one is running and where its messages go, `trex resident stop` asks it
  to exit, and it exits by itself after ten minutes with nothing asked. It runs
  detached and holds none of the run's handles, so a pipeline never waits on it,
  and on Windows it runs from a copy of the binary, so a rebuild or an install
  over the binary never waits on it either. It answers one run at a time, and a run
  that finds it busy searches for itself. A run gets its whole answer however long
  whatever reads its output stops reading, as a pager does; an answer of more than a
  few megabytes then keeps the resident waiting for as long as that run lasts, with
  other runs searching for themselves, no idle work done and the ten minutes not
  counting, until `trex resident stop` ends the wait. For each file of 8 MiB or more its
  searches read, a walk's files among them, the resident keeps a sketch of the
  three-byte runs in each 2 KiB slot, made below the usual priority while no
  search is answered, kept within the memory limit `TREX_LATTICE_MEMORY` sets
  (a sixteenth of the host's memory unless it names another, shared by
  everything the resident keeps of the files it reads) and checked by the
  file's length and write time; a later search whose every match holds three
  bytes or more, or one of a few such runs as several words or a word under `-i`
  do, reads only the lines through the slots the sketch leaves, where those are
  one in twelve or fewer. Over a 330 MB tree with no device that took
  0.56 to 0.76 of the time the same resident took with its sketches off for
  rare words, and 0.98 to 1.01 of it for common ones: the same binary with
  sketches on and off in turn each round, 21 rounds on a quiet computer.
  With a device, the resident also keeps those files in device memory, up to half
  of it, and finds there where a pattern can start, counting the lines too, while
  the cores stream the file: a piece read after the places arrive skips itself
  where it holds none and is otherwise read by its places alone. A file named
  alone whose pattern's places were rare in it last time waits for them instead,
  ahead of its sketch where the search keeps case, as the device answered two
  words there in 11.2 ms against the sketch's 12.2; under `-i` the sketch goes
  first, 12.3 ms against the device's 14.3.
  Over a held 94 MB file named alone that took 0.60 to 0.87 of the time a
  resident with no device took for rare words and 1.00 of it for common ones,
  and over the tree, beside the sketches, 0.57 to 0.81 for rare words of the
  time a resident with neither a device nor sketches took, where the device
  alone took 0.90 to 0.99 of it. A file is taken onto the device or
  sketched only while no ask is answered, once for each file an ask read, and
  the resident does no other work between asks. A search takes the fixed
  order's route, and `trex grep --route NAME` makes it take one route.
  Through a resident, a held 94 MB file
  takes 0.34 to 0.51 of the time of ripgrep 15.2.0 for a common word, the word in
  either case and `-o`, and a walk of a 330 MB tree of large files 0.82.
  `TREX_RESIDENT=off` keeps a run from asking a resident or starting one.
- A `trex scan` goes to a resident a grep started where its output goes to no
  terminal, it reads no standard input and its files come to a megabyte or
  more, and the resident holds each file of 8 MiB or more that a scan reads,
  with the file's token reading and its lattice. A scan of one pattern with no
  declared shapes reads a held file through its lattice by fixed prices,
  keeping the lex the scan makes.
- A resident turns on Flynnel's adaptive idle spin at its start. Its pool's
  workers find no work after each ask and spun through a fixed window of 500
  rounds; now the window shortens while their parks outnumber the spins that
  found work. A run of one command sets a short window of its own, and every
  other caller of Flynnel keeps the fixed window. Through residents over the
  seven rows of 8 to 10 MB and an inverted class, 101 rounds against the
  build before with a copy of it beside, an ask's cycles with its resident's
  read 0.65 to 0.83 of before, and the resident's alone 0.44 to 0.76, at the
  same wall time, where the copy reads 0.98 to 1.03. With `TREX_TRACE` set,
  the resident's log says the setting took.
- A run of one command parks its pool's idle workers after 8 rounds of
  spinning, where Flynnel's fixed window is 500, unless
  `FLYNNEL_SPIN_WINDOW_ROUNDS` sets the window; a run through a resident
  takes the resident's window, and the Python and PowerShell modules keep the
  fixed one. Against the build with the fixed window, 31 rounds with a copy
  of it beside, judged and native, a run at 256 KB takes 0.35 to 0.51 of the
  cycles relation, its references and its fields took, 0.32 to 0.41 of
  redundancy's and its surprisal's over code and prose, and 0.73 to 0.75 of
  `spectral --grain super`'s, and `seam --grain token` takes 0.59 to 0.84 at
  64 and 256 KB; no cell takes more wall time than the copy's range.
- `trex scan --longest-end` reports where each match's longest reading ends,
  for every pattern, raw or token: `[0..1] "a" longest_end=3` on the plain
  report and on a line under the context flags, a `longest_end` member in
  `--json`, and with `--rules`, `longest_end=3` after a finding's line and a
  `longest_end` member in its JSON. In `--format` and a table's KEY,
  `${longest_end}` writes that offset and `${0:longest}` the bytes up to it,
  and either one asks for the end with no flag. The flag is refused beside
  `--count`, `--count-matches`, `-l`, `-L`, `-v`, `--passthru`, a record query
  and `--fields`, and with `--rules` beside `--fix`, `--sarif` and `--github`,
  none of which writes a match. `--follow` refuses the flag and both
  references.
- `--format` and a table's KEY copy a reference with no accessor as the bytes
  it names, UTF-8 or not, as a rewrite template does, and an accessor stays
  text. The lines `-v`, `--passthru`, the context flags and a record query
  print are the input's own bytes. The plain report quotes a byte that is no
  part of a character as `\xFF`, where it wrote U+FFFD, so `"ab\xFFcd"` shows
  which byte it is. All of it holds for every pattern, and two table keys
  that differ only in such bytes stay two rows. A Windows console takes
  UTF-8 alone, so there such bytes print as U+FFFD; a file or a pipe takes
  them as they are.
- `trex scan`, `rewrite`, `redact`, `top`, `count-by` and `uniq` take
  `--bytes`, which reads every pattern as a raw search, a byte-pattern
  matched anywhere in the input's bytes: `trex scan --bytes rror FILE` finds
  the `rror` inside `error`. PATTERN, `-e`, `-f`, `--not`, `--record-start`,
  `--record-span`, the `let` lines and bare lines of `--patterns` and the
  rules of `--rules` are all raw searches, and `-e` patterns join as
  `(?:a)|(?:b)` once each has been read alone. An input is read as its own
  bytes: a byte order mark stays among them, nothing is decoded, every
  offset is the file's, and an edit writes back the same bytes around its
  change. `--decode`, beside `--bytes`, reads the input decoded, as a scan
  does. A walk under `--bytes` reads binary files and opens only a file
  archive, a ZIP, tar or 7z file or a compressed file holding a ZIP or a
  tar, so an executable, a database, an image or a media file is one input;
  a path naming a part, `app.exe/.text`, still reads that part, and
  `--no-open` keeps an archive whole too. `--bytes` beside `--lib`,
  `--shape`, `--shape-after`, `--kind`, `--let`, `--declare`, `--fields` or
  `--index` is refused, naming why, and so is a `kind`, `shape`,
  `shape-after` or `lens` line in a file read under it, naming the line.
- `trex tokens` shows a sample token's value in place of its bytes, as
  `[0..2] sample -1234`, and a pixel token's hex color, as `[0..3] pixel
  #ff0000`; `--json` carries the value; a listing read through the samples
  or the pixels cut is not refused for the NUL bytes among the samples or
  the pixels, since the cut expects them.
- `trex tokens` lists an instruction token as its mnemonic with its
  numbers, `[1..5] instruction sub imm=0x30` and `[10..18] instruction mov
  imm=-0x2 disp=-0x8`, a call or a branch with where it lands, and `--json`
  carries that text as the value; a listing read through the instructions
  cut is not refused for the NUL bytes among the instructions. A FILE that
  is a container, an archive or an executable, lists every member's
  tokens, each line prefixed by the member's path and each `--json` object
  carrying `source`, and a member holding a NUL byte is passed over; a
  FILE naming one member, `app.exe/.text` or `bundle.zip/docs/a.txt`,
  lists that member alone, read with what the container's header says of
  it; a container of no members lists nothing and succeeds.
- `trex tokens` over a database member, `app.db/users`, lists a cell token
  as its value, `[155..156] integer 1`, `[156..157] text "AC/DC"`,
  `[7..8] null`, a blob as its length and first bytes, and appends the row
  and the column each token is in, `row=1 column=Name`; `--json` carries
  `row`, `column` and `type`. `--super` lists the supertokens in place of
  the tokens, each unit of the cut's partition and of its layers as
  `[153..162] row rowid=1 cells=2 bytes=12 page=434 origin=live`, with
  `--json` an object a unit carrying `layer`, `role` and its fold's pairs.
- `trex tokens` over a MIDI file, `song.mid`, lists an event token as its
  value with its fields after it, `[12..15] note_on C4 track=2 channel=0
  pitch=60 velocity=64 tick=480 time=0.500s`, `[..] tempo 120 track=1
  tempo=500000 tick=0 time=0.000s`, `[..] lyric "Gloria" track=1 len=6
  tick=0 time=0.000s`, a word inside a lyric with the lyric's track, tick
  and time, and `--json` carries them as a `fields` object; `--super`
  lists the measures, beats, chords and notes, `[60..118] measure
  number=1 meter=4/4 tempo=120.000 notes=4 events=11 ticks=1920 tick=0
  seconds=2.000s time=0.000s`. `song.mid/2` and `song.mid/Soprano` list
  one track, by its number or its name; `trex detect song.mid` names the
  file `music/midi` with the stream `music/events` inside it.
- `trex tokens` over a JSON text, `data.json`, lists a name as `[1..7] name
  "user"`, a string as its text, a number, `true`, `false` and `null` as
  written, and appends each token's path, `[18..31] string "alice smith"
  path=/user/name`, a word inside a string carrying the string's path;
  `--json` carries `path`, and `--super` lists the objects, arrays,
  members and records, `[10..31] member path=/user/name name=name
  type=string depth=2 bytes=21`. `trex detect` names a JSON Lines file
  `text/jsonl`, and the JSON types name their lens.
- `trex tokens` over a table lists a header field as a name and any other
  field as a string with its text, and appends its `/row/column` path,
  `path=/2/email`; `--super` lists the records and their members, and
  `trex detect` gives a table's `header` and names its lens, `csv` or
  `tsv`.
- `trex tokens` over an XML document lists an element's and an
  attribute's name as a name, an end tag's name as an endtag, a value and
  a text as strings with their text, a comment as a comment and an entity
  reference as a reference with the entity's name, and appends each
  token's XPath, `[9..12] string "1" path=/c/b[1]/@id`; `--super` lists
  the elements as records, the attributes as members and the references
  with their `replaced` length, `[3..20] record path=/c/b[1] name=b
  line=1 len=0 keys=1 depth=1 bytes=17`. `trex detect` names a document
  `text/xml` with its lens, and text in the encoding its declaration
  names by that encoding, `text/shift_jis`, with the document inside it;
  `trex lenses` lists `xml`. An entity whose references the cut keeps as
  written is named on standard error, `trex tokens: warning: page.xml:
  the entity &nbsp; is declared nowhere TREX reads, so its references are
  kept as written`, an internal one with its length, `the entity &e; is
  kept as written; replaced, it would take 5 bytes`.
- `trex tokens` over a mesh lists a value the file writes as a binary
  number as that number, `[84..88] value 0.5`, its text as the standard
  cut lists text; `--super` lists its faces and vertices with their
  fields, `[84..134] face index=0 corners=3 nx=0 ny=0 nz=1 attribute=0`.
  `trex detect` names an STL, a PLY, a GLB and a glTF document in the
  `model` category with their lens, `model/stl` and the rest, walks a GLB
  to its parts, `model.glb/meshes/0/0` a `model/mesh`, and reads
  `part.stl/mesh` and `part.stl/mesh/writing` where a path names them;
  `trex lenses` lists `stl`, `ply`, `gltf` and `mesh`.
- `trex tokens` over a DICOM file lists each token at its element's path,
  `[930..947] word "CompressedSamples" path=/PatientName`, a tag no keyword
  names as its eight hex digits, `path=/00091002`, and a binary VR's value
  as the number it writes; `--super` lists the data set, the elements, the
  sequences and the items with their folds, `[922..952] member
  path=/PatientName name=PatientName type=PN depth=0 bytes=30`. `trex
  detect` names a DICOM image with its lens, `dicom`, and what a series of
  the one file says of its image; `trex lenses` lists `dicom`.
- `--no-open` on `scan`, `rewrite`, `redact`, `templates`, `top`,
  `count-by`, `uniq`, `head`, `tail`, `lines` and `detect` reads an
  archive as one input rather than each of its members as an input of
  its own; without it a scan of a tree names a match inside an archive
  as `bundle.zip/docs/a.txt:2:6`, `--files` lists the members, and an
  in-place `rewrite` or `redact` of a member says it is read, not
  written. `trex index` keeps every archive one file.
- `trex tokens --lens EXPR` reads the input through a lens expression
  before listing its tokens: `--lens compress` lists the cut a compressor
  codes against, and `--lens "base64? compress"` opens a base64 payload
  first. The offsets are in the bytes the cut read, and `--lib` and the
  inline declarations apply under a lens as without one. A lens that
  cannot read the input gives a warning naming the lens and the input,
  and the input is read through detection.
- `trex detect [INPUT]...` reports what each input is: the types its
  bytes read as, strongest first, each with its evidence and the lens
  that reads it, then the regions inside it that read as a type of their
  own, and beneath a type a lens unwraps, what it unwraps into. It names
  22 formats by 28 signatures and the header fields that confirm
  them, text in UTF-8 behind a byte order mark, UTF-16 and UTF-32, svg,
  JSON, tables of separated values and base64, and reads files as their
  bytes, binary included. `--json` writes each input as one object.

#### Changed

- No FreeBSD x64 archive of the command comes with this release. On
  FreeBSD, `cargo install trex-re` builds it from crates.io.
- The listings of the axis commands are written across the cores, 1,024
  lines a chunk, and printed in blocks, where each line was made and printed
  on one core: `--field`, `--edges` and `--json` of magnitude, stress, seam,
  spectral, context, shape, flow, gravity, observe, echo and relation, and the
  default listings of `seam` and `orbit`, a line a segment and a line a token.
  They print the same bytes. `trex orbit` reads its classes with each distinct
  text folded once, and makes a token's orbit only where it is listed. Over 1
  MB of code, logs and prose, medians over three rounds of the release build
  for any machine against the build before, `trex context --field` takes
  about 1.13, 0.59 and 0.40 s against 3.33, 4.63 and 2.94 s, `trex relation
  --edges` over code about 94 ms against 1.25 s, and `trex orbit --collapse`
  over logs about 66 ms against 0.97 s.
- `trex detect` keeps an input's bytes as the readings keep a file's, as
  `Get-TrexDetection -Path` and `trex.detect(path=...)` do: in memory where
  they fit, else copied once into a spill file, never the file itself, and a
  member of an archive or another container is detected over the bytes it
  was read with, shared, where each was copied.
  Over Go's `gnu-incremental.tar`, whose sparse member reads as 512 MiB of
  zeros, detection under a 2 GB limit ends with at most 616 to 624 MB
  committed in three runs, where every run ended out of memory. A
  `TREX_SPILL` value the spill store does not take refuses the file, as it
  refuses a file `trex tokens` reads, where detection noted each reading the
  setting stopped.
- The commands that print through trex's own output, `trex scan` with its
  tables and its fields, `count-by`, `top`, `uniq`, `index`, `tokens`,
  `escape`, `detect`, `lenses`, the rules, and `head`, `tail` and `lines`,
  hold what a thread prints in a block of 64 KiB where the standard output
  is a file or a pipe, and write the block whole, as GNU grep and ripgrep
  write theirs; on a console each line is written as it is printed. A
  message on the standard error comes after the lines printed before it,
  so where both streams go to one file a refused input still comes between
  the inputs around it. A followed file's output is written before each
  wait for more, a streamed standard input's before each read, and a
  command a resident answers before its answer ends. Built as it ships, in
  one codegen unit for the baseline x86-64 CPU, over 21 rounds against the
  build before with a second copy of it in the same rounds, each run's
  output read through a pipe: `trex tokens` over 8 to 10 MB of prose and
  code, 61 to 65 MB printed, takes 0.276 and 0.282 of the time it took;
  `trex scan` of a word over 10 and 94 MB of prose 0.256 and 0.213, and of
  numbers over 10 MB of logs 0.334, each printing the same bytes; `trex
  grep`, which writes through its own writer, takes the time it took.
  Built for this machine's CPU, 0.285, 0.290, 0.250, 0.210 and 0.331.
- `trex seam` and `trex orbit` print through trex's own output, so where the
  standard output is a file or a pipe their listings, seam's field and its
  JSON among them, are written in blocks of 64 KiB, where they wrote each
  line, and each of the JSON's values, apart; their messages on the standard
  error come after the lines printed before them. Built as it ships, in one
  codegen unit for the baseline x86-64 CPU, over 21 rounds against the build
  before with a second copy of it in the same rounds, over 16 MB of code:
  `trex seam`, 168 MB printed, takes 0.115 of the time it took, `--field`,
  710 MB, 0.110, and `--json`, 349 MB, 0.353; `trex orbit`, 138 MB, 0.167,
  and over 16 MB of prose, 102 MB, 0.210, each printing the same bytes;
  `seam --segment --limit 1` and `orbit --limit 1`, which print little, take
  the time they took. Built for this machine's CPU, 0.114, 0.112, 0.343,
  0.139 and 0.169.
- `trex scan`, `trex rewrite` and the commands built on the scan run a scan
  on the CPU engine unless `--gpu` forces the device, as the library's plain
  scan of bytes does. Under the automatic backend a command raced the cores
  against the device on its first two runs at a size and every 32nd, and on
  a host with no device looked for one in every run; a command now starts no
  device, looks for none and keeps no placement. A command a resident
  answers scans a file it holds through the file's lattice. Over 35 jobs of `trex scan` and `trex rewrite` on prose of 1
  to 94 MiB, each run a process of its own, against the commands before:
  with the device present every row is level, judged and native; with the
  device hidden, judged, 33 of 105 rows, each a pattern of token kinds
  alone, take 0.25 to 0.80 of the time they took, and no row takes longer.
- `trex scan` of a file a resident holds, where its report reads the records
  of an input that holds a match, as `--count` and context do, asks the
  file's kept scan reading whether the input holds a match, where such a
  scan read the whole file as a scan alone does: the windows around the
  chunks that may hold a token every match needs are lexed and searched up
  to the first match, and an input in which they find none has its answer
  with no record read. An input that holds a match, one the reading cannot
  answer, and a report that reads every record, as `-v` does, are scanned
  as before. Built as it ships, in one codegen unit for the baseline x86-64
  CPU, over 31 rounds against the build before with a second copy of it in
  the same rounds, through a resident: a count of a word in no line takes
  0.728 of the time it took over 10 MB of prose and 0.747 over 10 MB of
  logs, a count of two words in a row the prose never holds together 0.192
  of the cycles in the time it took, and every other job takes the time it
  took, each printing the same bytes; built for this machine's CPU, 0.703
  and 0.748.
- `trex tokens --json` writes its array an object at a time, where it held
  every token's object until the end. An input that fails partway closes
  the array before the error, so the standard output holds a whole array of
  what was listed before the failure, with the exit status 1.
- `trex tokens` reads each input when it lists it, so an input that cannot
  be read is reported after the inputs before it are listed, the `--json`
  array closed, where it was reported before any input was listed.
- `trex detect` lists every region of the input in order, every byte in
  one, and the regions inside a region indented two spaces under it.
- A `trex detect` line leads with the category and the type as
  `category/name`, and the fields follow the strength as `name=value`, a
  string that holds a space quoted: `[0..12] encoded/base64 (read)
  decoded_bytes=8: 12 characters of the base64 alphabet, ...`. The
  texture, the entropy and the byte period of text and of binary data are
  fields, with the lines of text and how they end, so a structure line has
  no evidence after a colon. `--json` adds `category` and `fields`, an
  object, to each type.
- `trex count-by`, `top` and `uniq` count an input's matches across the cores
  from 24,000 of them and in order under 1,000, between those whichever way has
  been faster on this computer, and a key that writes `${line}` or `${col}` finds
  them from the input's line feeds, in place of an index of every line. What they
  print is unchanged. On Windows 11 Pro on an AMD Ryzen 9 7900X, `uniq` of the
  words of 16 MB of code took 427 ms where it took 648, and a `count-by` with
  `--sum` over 16 MB of prose took 138 ms where it took 153.
- `trex magnitude`, `stress` and `flow` over its default signal and grain read
  their fields across the cores from 1 MB, `trex shape` and `seam` and `observe`
  at its byte grain from 256 KB, and `trex echo`, `relation`, `gravity`, `context`
  and `orbit` read their lex across the cores from 1 MB. What they print moves
  only by the exact sums above. On Windows 11
  Pro on an AMD Ryzen 9 7900X, with two binaries taking turns over code, prose
  and logs at 16 MB, these took the following share of the time they took on
  one walk: `magnitude` 0.33 to 0.52, `stress` 0.36 to 0.63, `flow` 0.33 to 0.47,
  `shape` 0.16 to 0.18, `observe` 0.22 to 0.33, `seam --segment --limit 1` 0.13
  to 0.26 and `echo` 0.57 to 0.80. At 1 MB `magnitude` took 1.11 to 1.12 and
  `stress` 1.00 to 1.02, since a command's process starts the pool of workers at
  its first dispatch, and `shape`, `observe` and `seam` took 0.31 to 0.72.
- On Windows a `trex` run maps five fewer libraries before `main`: the
  binary delay-loads advapi32.dll and userenv.dll, so neither, nor what they
  import (msvcrt.dll, sechost.dll and rpcrt4.dll), is mapped until a call
  into one. trex never calls into advapi32.dll, and into userenv.dll only for
  the home folder where USERPROFILE is unset. Over 61 rounds against ripgrep
  15.2.0, `trex --version` takes 0.990 of its time, where it took 1.056, and
  `trex grep -c` over an empty file and files of 12 B to 312 KB takes 0.974
  to 0.991 of it alone and 0.960 to 0.988 through a resident, where it took
  1.024 to 1.041.
- On Windows the `trex` binary carries the C runtime in itself, as
  ripgrep's does, so it needs no Visual C++ redistributable and a start maps
  neither vcruntime140.dll nor ucrtbase.dll: 6 modules, where ripgrep
  15.2.0's start maps 9. Over 61 rounds against ripgrep, `trex --version` and
  `trex grep -c` over an empty file and files of 12 B to 312 KB take 0.924 to
  0.957 of its time.
- On Windows a `trex` run ends through `ExitProcess` once its command is done,
  not through the C runtime's `exit()`, which maps kernel.appcore.dll and
  msvcrt.dll to ask how a packaged app ends. Over 101 rounds of one binary a
  run takes 0.953 to 0.966 of the time it took, and `trex --version` and
  `trex grep -c` over an empty file and files of 12 B to 312 KB take 0.876 to
  0.904 of ripgrep 15.2.0's time.
- `trex tokens` makes each line of its listing in one buffer it keeps, the
  kind's name borrowed, and reads a token's value only where its line shows
  one, so a line makes no string of its own. Over two 16 MB texts read
  through `--lens gzip`, prose and a log, a listing takes 0.64 and 0.61 of
  the time it took at Flynnel's default spin, 0.71 and 0.67 at a spin window
  of 8 rounds, and 0.67 and 0.63 with other builds running beside it (the
  judged build, 31 rounds each; the native build 0.64 and 0.63, 0.68 and
  0.65, and 0.66 and 0.62), and prints the same bytes. A line made four to
  six short strings, and where the small blocks the decode and the lex left
  live put one size on a boundary of the Windows heap's low-fragmentation
  subsegments, every line set a subsegment up again: about 10% more
  instructions, all in ntdll's heap.
- A capture group that took no part in a match is `null` in `--json`, where
  it read `""`, and is left out of the plain report's `captures:`, where it
  printed `=""`; a group that took part and matched nothing still reads
  `""`. `trex scan --bytes '(a)|(b)' --text b` prints `captures: 2="b"` and
  `"captures":{"1":null,"2":"b"}`, while `(a*)b` over `b` prints `1=""`. A
  token pattern's register on a branch the match did not take reads the
  same, and so do a rule's findings. Every register still has its key in
  the JSON. A template still writes such a group as `""`, as it writes one
  that matched nothing: `${1}` in `--format`, in `trex rewrite`'s
  replacement and in the key `trex count-by` renders, so there the two read
  the same.
- On Windows the `trex` binary carries a manifest that asks for the caller's
  rights and names the versions of Windows it supports, Windows 10 and 11
  among them, so a start maps no apphelp.dll, the compatibility layer Windows
  maps for a binary that names none. Over 101 rounds of one binary, `trex
  --version` and `trex grep -c` over an empty file and files of 12 B to 312 KB
  take 0.948 to 0.987 of the time the same binary takes with its manifest taken
  out, where two copies of it differ by 0.986 to 1.004.
- A resident and the command that asks it wait for each other's ring in the
  kernel's park at once, where a wait paused through rounds and watched the
  line before it parked: each side runs a process's worth of work between
  rings, so the wake's tens of microseconds are lost in it, and a waiter
  that spun meanwhile took a core the other side could use. Built as it
  ships, in one codegen unit for the baseline x86-64 CPU, over 31 rounds
  against the build before with a second copy of it in the same rounds,
  twelve jobs of `trex grep` over prose, code and logs of 8 to 10 MB, each
  through its resident and alone, take the time they took, judged and built
  for this machine's CPU, and an ask through the resident costs 0.915 to
  0.990 of the cycles it cost, judged.
- A `trex grep -t` search through a resident places the literal texts of
  three bytes or more its pattern requires by the trigram sketch the
  resident keeps of a file, within the chunks the file's token reading
  keeps. Where both show that no match can start in a file, the file is not
  read. Two routes read the
  slots they leave, `sketch-texts-whole` and `sketch-texts-ahead`, which
  `--route` names; the fixed order takes neither. Timed through one resident
  on a Ryzen 9 7900X, built
  as it ships, a count of a word the files do not hold takes 0.86 of the
  time it took over 94 MB of prose and 0.88 over a 330 MB tree.
- A `trex grep -w` search through a resident whose every match is a whole
  word of letters, digits and `_`, under `-i` too, reads only the chunks of a
  file its words can start in, by a word reading the resident keeps of the
  file: which runs of letters, digits and `_` start in each 2 KiB chunk, made
  once a search under `-w` reads the file, while no search is answered and
  within the memory limit. Two routes read the chunks the word reading leaves,
  and in them only the slots the trigram sketch leaves where it places every
  spelling of the words, `sketch-words-whole` and `sketch-words-ahead`, which
  `--route` names; the fixed order takes neither. Where the word
  reading leaves no chunk, the file is not read. Each count prints the same.
- A token search through a resident finds that a file has no match by
  reading the file's token reading from the top down and stopping at the
  first chunk a match can start in, as a search under `-w` reads its word
  reading, and meets the sketch's places for its literal texts only where a
  chunk is left; it found every chunk the token reading admits first.
- `trex grep -t` goes from line to line by the text its pattern requires,
  where it requires one, and reads only the lines that hold it: a literal
  compared as written by its bytes, and one under `-i` by the places a
  search of it folded by Unicode simple case folding finds. So the lines of
  a large file are found across the cores, as a search for bytes finds
  them, and a file a resident keeps a token reading of is read by that
  reading as before. A token search that requires no text reads each line
  alone across the cores from 4 MiB. A line with no quote in it is lexed
  once, and a line's reading ends at its first match unless its matches are
  printed. What it prints is the same. Built as it ships, in one codegen
  unit for the baseline x86-64 CPU, over 21 rounds against the build before
  with a second copy of it in the same rounds, a count of a rare word over
  94 MB of prose takes 0.048 of the time it took, the same word under `-i`
  0.021, the word `the` 0.083, the numbered lines of a word 0.092, a count
  of numbers, which requires no text, 0.092, an inverted count 0.109 and two
  lines of context 0.155; over prose, code and logs of 8 to 10 MB every job
  takes 0.088 to 0.648 of the time it took. Built for this machine's CPU,
  every job takes 0.015 to 0.750 of the time it took.
- A resident takes a sketch pass an ask put off on from the parts the pass
  read whole, where it began the pass again from the file's first part at the
  next pause, so a file whose whole pass is longer than the gaps steady asks
  leave is sketched over several of them. With a count over a 4 MB file asked
  every 50 ms, a resident began the pass of a 1.6 GB file 300 to 340 times
  in 20 s and never finished it, and each count over that file read it whole;
  now the pass finishes within the first second. A put-off pass's parts are
  kept with the file's length and write time, the words of its sketch, its
  slots' line feeds and each part's first NUL, and a pass of the file as
  written since begins again. Built as it ships, in one codegen unit for the
  baseline x86-64 CPU, against the build before with a second copy of it in
  the same rounds, over three repetitions of those 20 s from a fresh resident:
  the counts over the large file take 0.367 of the time they took and the
  counts over the small one 0.789, where the copy took 1.010 and 1.009, each
  printing the same; built for this machine's CPU, 0.367 and 0.779. Asked
  every 450 ms, where each pass fits between two asks, the counts take the
  time they took.
- A resident counts a sketch pass's parts against the memory limit,
  `TREX_LATTICE_MEMORY`, from before the pass reads any part until they are
  made the file's sketch, as it counts the readings it keeps. Where they do
  not fit, the pass does not begin, and the file is sketched once an ask
  notes it again and they fit; a resident no longer holds a put-off pass's
  parts past the limit. Built as it ships, in one codegen unit for the
  baseline x86-64 CPU, against the build before with a second copy of it in
  the same rounds, over three repetitions of 20 s from a fresh resident asked
  a count over a 4 MB file every 50 ms, a count over a 1.6 GB file every 20th
  ask and one over a 98.8 MB file between: under a limit of 190 MiB, where
  the 1.6 GB file's parts do not fit, the counts over the small file take
  0.913 of the time they took, over the 98.8 MB file 0.760 and over the 1.6
  GB file 0.981, where the copy took 0.984, 1.002 and 1.003; built for this
  machine's CPU, 0.923, 0.743 and 0.988. Under 210 and 256 MiB, where the
  parts fit, the counts take the time they took. Each count prints the same.
- A resident takes a token reading's pass an ask put off on from the parts the
  pass read whole, as it takes a sketch pass on, where it began the pass again
  at the next pause, and counts the pass's parts against the memory limit from
  before it reads any part: where they do not fit, the pass does not begin,
  and the reading is made once a search or a scan notes the file again and
  they fit. A file's scan's token reading is made only where a scan cannot
  read a whole lex the file's lattice keeps: once a whole lex of the file did
  not fit the limit, where one of the file's length cannot fit it, and once a
  scan read the file with no whole lex offered, as a raw search reads it.
  From a fresh resident allowed 4 GB and asked a count over a 4 MB file every
  50 ms and a scan for a case-folded word over a 296 MB file every 20th ask,
  under a limit of 256 MiB, the build before began the reading's pass up to 60
  times in 20 s and in one of nine runs never made the reading, each scan then
  lexing the file whole in about 500 ms where a scan by the reading takes
  about 280; now the reading is made within the first four passes. Built as
  it ships, in one codegen unit for the baseline x86-64 CPU, against the build
  before with a second copy of it in the same rounds, over three repetitions
  of those 20 s: the scans over the 296 MB file take 0.994 of the time they
  took and the counts 0.989, where the copy took 1.005 and 0.993. Over a 98.8
  MB file the scans take 0.995 under 256 MiB, where both builds read it by the
  reading, and 0.896, 0.930 and 0.990 under 1 GiB, 2 GiB and, allowed 8 GB,
  4031 MiB, where its whole lex fits and is kept, where the copy took 1.016,
  1.026, 0.986 and 1.017; the counts take 1.003, 1.008, 1.005 and 0.998,
  where the copy took 1.006, 1.004, 1.000 and 1.003. With a raw search over
  the 98.8 MB file every 20th ask under 256 MiB, the searches take 1.011 and
  the counts 0.991, where the copy took 1.026 and 0.989. Built for this
  machine's CPU, the scans over the 296 MB file take 0.960 and the counts
  0.923; over the 98.8 MB file the scans 1.006, 0.889, 0.944 and 0.933 and
  the counts 1.004, 0.996, 1.003 and 1.001; the raw searches 0.992 and their
  counts 0.998. With the change above, against the build before both, under
  a limit of 190 MiB, where the build before began the 296 MB file's reading
  pass up to 28 times in 20 s and this build two or three times, the scans
  take 0.998 and the counts 0.993, where the copy took 1.014 and 1.002; built
  for this machine's CPU, 0.992 and 0.986. Each ask prints the same.

#### Fixed

- `trex grep` with no file named reads a pipe or a redirected file on its
  standard input even when it is empty, as grep does: no match and exit
  status 1. An empty pipe had been taken for no input and the working folder
  searched in its place, so `command | trex grep X` with nothing from the
  command printed the matches of every file under the folder. A terminal, a
  device such as NUL or `/dev/null`, and a closed standard input are still no
  input, so a run from a tool call, which has NUL, searches the folder as
  before.
- `trex count-by` and `trex top` print a table whose cell is longer than
  65,535 characters, as an exact average's repeating decimal can be: `--avg`
  over values whose average repeats that many digits ended the run with
  "Formatting argument out of range" and printed no table.
- `trex grep` reads a text file's lines as GNU grep reads them on Windows: a
  line's text ends before a carriage return that ends it, so `$`, `-x` and
  `-w` under `-E`, `-G`, `-F` and `-P`, and a token pattern's `$`, hold before
  the `\r` of a `\r\n` on every route. `grep -c -E "=[0-9-]+$"` over a log
  written with CRLF line ends had counted 0 lines. A printed line keeps its
  bytes, a match printed alone under `-o` holds no carriage return, and `-U`
  reads every byte as it is, as it already read a byte order mark. A last line
  that ends in a lone carriage return ends before it too, where GNU grep keeps
  that carriage return in the line.
- `trex grep -f` reads a pattern file's lines as it reads a text file's: each
  pattern ends before a carriage return that ends its line, so a pattern file
  with CRLF line ends, as Notepad, PowerShell's `Out-File` and Python's `print`
  on Windows write one, finds what its copy with plain line feeds finds under
  `-F`, `-G`, `-E`, `-P` and `-t`. Each pattern had kept its `\r`, so such a
  file matched nothing and the run exited 1, as a search with no hits does.
  `-U`, before `-f` or after it, keeps every byte of a pattern line.
- `trex scan --format` over a `--tail` window no longer panics where the
  template writes no line or column, with `--follow` or without it. The report
  numbered a line nothing wrote, and a tail's lines ahead of it are counted
  only for a report that writes one.
- `trex scan --record`, `--rule` and `--not` refuse `--gpu`, `--dual-grain` and
  `--chunk-size`, as `--rules` and `--patterns` do. A record query reads its
  records on the CPU engines, and it dropped those three flags and said
  nothing.
- A run whose output cannot be written, onto a full disk or a handle that
  takes no writes, exits 1 and says why on the standard error:
  `trex: the output could not be written: ` and the system's reason. It
  exited 0 with its output cut short, so a script reading the exit status
  took a cut report for a whole one. A run whose reader closes the pipe
  early, as `trex ... | head` does, still exits 0 and says nothing.
- A file that cannot be read is reported where its texture is asked for.
  `trex scan --files --texture --binary DIR` printed such a file as
  `FILE: no region` and exited 0, and a scan that keeps a texture, as
  `trex scan PATTERN DIR --texture prose` does, passed over it without a
  word. Both now print `trex: cannot read FILE: ` and the system's reason,
  as a scan does for any file it cannot read, go on with the other files,
  and exit 1.
- A resident started by hand, as `trex resident` or `trex resident --folder
  FOLDER`, records the binary it runs from in its folder, as one a `trex grep`
  starts does.
- `trex grep -t` under `TREX_TRACE` prints no route for the scan it makes of
  each line, or of a quoted string inside one, so its trace names the
  search's own routes alone. Each line printed six route lines, and a
  resident started under `TREX_TRACE` that answered token searches of a
  94 MB file of 1.6 million lines wrote 987 MB to its log in five minutes,
  one search taking 62.8 s.
- `trex tokens`, and `trex redact` and `trex rewrite` writing one input to
  the standard output, end with status 1 when the walk or a container
  reports an error, as `trex scan` and `trex detect` end. They printed the
  error and ended with 0 once anything was listed or written: a file that
  opens as a ZIP and cannot be read as one was reported, read as the file it
  is, and passed.
- A scan of a file past 4 GiB reports each match at its true offset, line
  and column: a raw search, as `--bytes` gives, by the regex's own
  offsets, and a token pattern by reading the file as a stream cut after
  line breaks, lexed under the shapes `--shape` or a pattern file declares
  and keeping every binding under a repetition a report reads. A set of
  patterns, from `-e` or a pattern file, reads it the same way;
  `trex rewrite` and `trex redact` replace each match of such a file where
  it is, and `count-by`, `top` and `uniq` count its matches. Offsets
  wrapped at 4 GiB, so `trex scan --bytes needle` over a 4.5 GB file
  reported its match at byte 4,500,000,000 at 205,032,704 with the text
  found there, and a token pattern's scan of such a file ended asking for
  16 GiB. The log entries of such a file are not read, with a notice, and
  its lines are its records.
- A rewrite or a redaction to the standard output writes the input's bytes
  between its replacements as it goes, a piece at a time, so the result is
  never built whole beside the input, and `--count` walks a file's lines
  without listing them. Redacting a 4.5 GB file peaks at 4,754 MB, where
  it ran out of an 8 GB limit allocating the result; `trex scan --count`
  over the same file fits that limit, where it ran out allocating a list of
  its 81.8 million lines; and one write of more than 4 GiB to the standard
  output failed.
- A token pattern over a file past 4 GiB with no line break streams in
  bounded memory, one anchored to a line's start or end too, under a
  declared `--shape` and under a `--kind` whose pattern spans a bounded
  number of tokens: the stream reads the file's blob runs a stretch ahead
  and cuts inside a line at the end of each token no later byte can change,
  where it kept the whole line. `trex scan '"needle"' --binary --json` over
  4.5 GB of zero bytes finds the match at byte 4,500,000,000 in 2 min 36 s
  at a peak of 5,399 MB, where it ended asking for 2 GiB under an 8 GB
  limit, and `'\W:w $'` and `'^ .'` read the same file at peaks of 5,528 MB
  and 5,399 MB, each finding what a scan of the same bytes whole finds.
- A scan with `--patterns`, of a whole file or a followed one, finds every
  match a scan of the whole input finds where one member's match is inside
  another's: the stream committed the outer match and went on from its
  end, so `\W "="` lost `x =` inside the `let x =` of `"let" \W "="` when a
  chunk ended at the line's end. A member read under the file's
  declarations, or naming a library kind, now waits for the tokens of its
  own lex, where it could commit a match before an optional token on the
  next line arrived. Over a file past 4 GiB with no line break the set
  streams in bounded memory, cutting inside the line as one pattern does: a
  file of `"needle"` and `\W:w $` over the same 4.5 GB of zero bytes finds
  both members at byte 4,500,000,000 at a peak of 5,272 MB.
- `trex detect` refuses an input past 4 GiB by name, with status 1, and
  goes on to the next input, where an assertion in the lexer ended it
  naming neither detect nor the 4 GiB a detection reads.

### Rust

#### Breaking

- `Read::magnitude_profiles`, `stress_profiles`, `spectral_profiles`,
  `echo_profiles`, `observation_profiles`, `seam_profiles`,
  `flow_profiles`, `number_profiles`, `reference_profiles`,
  `indent_profiles`, `bracket_profiles`, `copy_profiles` and
  `surprisal_profiles`, and the same on `KeptReadings`, take a `Grain`:
  `Grain::Byte` and `Grain::Token` give each 2 KB chunk's profile as
  before, and `Grain::Super` gives each supertoken's, read over its tile,
  the supertoken and the bytes back to the one before it, the first from
  the input's start and the last to its end. Every byte and token is read
  by exactly one supertoken, so a run of supertokens reads as the bytes its
  tiles cover. Each grain's profiles are kept in a cell of their own.
- `event_time::EventTime`, `siblings::Agreement` and
  `record_orbit::RecordOrbits` are `AxisProfile`s in place of monoids of
  their own, so the profile tower folds them at every rung: a token reads
  the stamps of the lines that start in it, the set's comparison at its
  position, or the records whose first byte other than a space is in it,
  through `AxisCtx`'s new `clock`, `siblings` and `records` fields
  (`siblings::SiblingField`, `record_orbit::RecordField`). `siblings::read`
  takes a `Grain`, and `SiblingReading` gains `grain` and `supertokens`,
  each a `siblings::SupertokenReading`. `Seen` and `FieldFold` stay the
  monoids of a position's inputs and of a record's fields.
- `dependence::Pairs` and `dependence::Fluctuation` are `AxisProfile`s, so
  the profile tower folds the memory reading at every rung: a significant
  token reads its unit and its value from the input's
  `dependence::TokenUnits` through `AxisCtx`'s new `memory` field, a
  `dependence::MemoryCtx` that also names the distance `Pairs` counts at.
  `Fluctuation::of_values` takes the place of its first value in the input,
  and `Fluctuation::of_byte_span(bytes, start, end)` reads any span of bytes
  at its places, in place of `of_bytes`.
- `archive::Member`'s `bytes` are `spill::Bytes`, where they were a
  `Vec<u8>`: read as a slice as before, shared by every clone, and
  `bytes.to_vec()` copies them out.
- Depth is a `u64` wherever the XML reader and the supertoken units carry
  it: `supertoken::SuperToken::depth`, `xml::Node::depth()`, and the `depth`
  of `xml::Document`, `xml::Summary`, `xml::XmlLayout`,
  `xml::ElementFold`, `xml::AttributeFold` and `xml::ReferenceFold`. A
  document nested past 4,294,967,295 levels reads its depth and its paths
  exactly; the `u32` wrapped there. A supertoken unit takes 8 bytes more,
  32 on a 64-bit target.
- A line number is a `u64` wherever the CSV, JSON, XML and YAML cuts carry
  one: `csv::Record::line`, `json::BadLine::line`,
  `json::LinesTemplate::first_off`, `json::RecordFold::line`,
  `json::Place::line`, `xml::ElementFold::line`, `yaml::Document::line` and
  `yaml::RecordFold::line`. A file of more than 4,294,967,295 lines numbers
  every line exactly; the `u32` wrapped there. Where a reading is of lines,
  its places keep each token's line in 8 bytes, where they took 4.
- `xml::layout`, `json::layout`, `json::lines_reading`, `yaml::layout` and
  `yaml::detected` give a `spill::ReadError` where they gave a
  `spill::Refused`, as `csv::layout` does. A reading the spill store stopped,
  by a `TREX_SPILL` value it does not take or a count it did not meet, is now
  an error, where it read as bytes of another kind; what the system refused
  is an error as before, and bytes of another kind are `Ok(None)` as before.
  A caller matching `Err(refused)` matches
  `Err(ReadError::Refused { refused, .. })` for what the system refused and
  `Err(ReadError::Invalid(why))` for a setting or a count.
- `files::WalkOptions` has the field `whole_first`, so a struct literal of it
  names it.
- `pixels::PixelLayout` has the fields `depth`, `origin`, `packed`,
  `palette`, `indexes` and `cmyk`; `PixelLayout::of(form, width, height)`
  makes a view's layout, `PixelLayout::packed` an image's, and `offset`
  answers `None` for a pixel before a view's first. `PixelForm::ALL` holds
  the 32-bit forms too. A reading the `pixels` cut makes keeps no token, and
  `Reading::atoms` gives its positions; `pixels::cut_as` makes such a
  reading, and the cut that makes tokens over values already unpacked is
  the one a scan's view takes. `lens::Layout` has the variant `Bits`.
- `magnitude::MagnitudeField`, `stress::StressField`, `flow::FlowField` and
  `shape::ShapeField` have no field `spans`: each keeps one frame a token,
  frame `i` the reading of token `i`, and no copy of the tokens' spans, which
  an input reading all four kept four times. A caller reading
  `field.spans[i]` reads `tokens[i].span()` of the tokens the field was read
  from; for a field `analyze_bytes(bytes)` made, those are
  `tokutil::lex_sig(bytes)`.
- The queries by byte offset of those four fields take the tokens the field
  was read from as their first argument: a caller of `field.depth_at(byte)`
  writes `field.depth_at(&tokens, byte)`, and so for `magnitude_at`,
  `gradient_at`, `energy_of`, `load_at`, `slope_at`, `direction_at`,
  `momentum_at`, `class_at`, `period_at` and `in_template`; `shape_regions()`
  and `template_spans()` become `shape_regions(&tokens)` and
  `template_spans(&tokens)`, and `table_spans(input)` becomes
  `table_spans(&tokens, input)`. A query given another count of tokens than
  the field has frames panics.
- `flow::analyze_supertokens`, `analyze_supertokens_with` and
  `analytic_supertokens` take the supertokens the caller made, as
  `observation::analyze_supertokens` and `seam::analyze_supertokens` take
  them: a caller of `analyze_supertokens(&tokens, bytes, signal)` writes
  `analyze_supertokens(&tokens, &units, bytes, signal)` with `units` from
  `supertoken::supertokens_from(&tokens, bytes)`, and frame `i` is the reading
  of `units[i]`.
- `profile::AxisCtx`'s `stress` and `flow` hold the field with the tokens it
  was read from: a caller writing `stress: Some(&field)` writes
  `stress: Some((&field, &tokens))`, and `flow` the same.
- `files::WalkOptions` has the field `follow`, so a struct literal of it with
  no `..` names it. It follows a symbolic link met in a walked directory.
- `ReportAt` and `rule_scan::Finding` have the field `longest_end`, so a
  struct literal of either names it, and `ReportField` has the variant
  `LongestEnd`, so a `match` on it needs an arm for it. Added says what each
  is. `LongestEnd` comes before `Pattern`, so an `as` cast of `Pattern`,
  `Rule`, `Severity`, `Message` or `Fix` gives a number one higher than in
  0.3.0.
- `bytepat::ByteClassKind` has four more variants, `Alpha`, `Lower`,
  `Upper` and `Hex`, so a `match` on it needs arms for them.
- `bytepat::BytePat` has the variants `AnyButLineFeed`, `Mixed`, `Look`,
  `Group`, `Lazy`, `LookAhead`, `LookBehind`, `BackRef` and `Atomic`, so a
  `match` on it needs arms for them.
- `ast::Pattern` has the variants `Raw`, a raw search, and `ByteSpan`, a
  `\{bytes:...}` atom, so a `match` on it needs arms for them. Added says what
  each is.
- `token::TokenKind`, `supertoken::Role`, `typed::Field`,
  `ast::AnchorKind`, `ast::Atom` and `files::Source` have more variants,
  so a `match` on any of them needs arms for the new ones: 9 kinds of
  token, for a sample, a pixel, an instruction, a database cell, a rowid,
  an event, a structured value, an atom of the bits cut and a mesh's
  binary value; 35 roles, for the units of samples, pixels, code,
  databases, music, structured data and meshes; 92 fields those tokens
  and units have; the anchors `SuperRun`, `FrameStart`, `RowStart`
  and `Edge`; the unit atom `Atom::Unit` and `Atom::BoundBytes`, a
  byte-pattern with named groups; and `Source::Member`, a member
  of a container a walk opened. Added says what each one is. The
  `typed::Field` variants from `In` to `Match` come after the new fields,
  so an `as` cast of one gives a number 27 higher than in 0.3.0.
- `files::Source` no longer implements `Eq`, since a member's `fields` can
  hold a number with a fraction.
- The sums in the axis profiles are held in integers, in place of `f32`:
  `MagnitudeProfile::sum` and `sumsq` and `FlowProfile::slope_sum` are
  `exact::ExactSum`s; `SpectralProfile::entropy_sum` and
  `ObservationProfile`'s `causal_sum`, `anticausal_sum`, `centered_sum` and
  `disagreement_sum` are `profile::UnitSum`s; and `SeamProfile`'s `fwd_sum`,
  `bwd_sum` and `strength_sum` are `profile::SeamSum`s. A sum reads with
  `value()`, an `f64`, and `MagnitudeProfile::energy()` is the energy as an
  `f32`. The means read as before.
- `context::ContextField`'s `at_token`, `of_unit` and `at_unit`,
  `RelationReading`'s four folds, `RelationContext::value_history` and
  `Contexts::at` hold a `WindowReading` in place of a `WindowProfile`, and
  `ast::MagPred::matches` takes a `MagnitudeReading`. A reading has its profile's
  methods and no sums: `WindowProfile::finish` makes one, and a fold to join stays a
  `WindowProfile`. `lattice::Read`'s and `KeptReadings`' axis fields are `Arc`s.
- `context::ContextField`, `RelationReading` and `RelationContext` take the reading
  they keep as a type parameter, `WindowReading` unless one is named, so a struct
  literal of one whose vectors are all empty names its type:
  `let field: ContextField = ContextField { .. }`. `fold_windows`,
  `fold_windows_parallel` and `relate` fold every axis as before.
- `files::WalkOptions` has the fields `no_open` and `archives_only`, and
  `profile::AxisCtx` the fields `pixel`, `code`, `selfref`, `copies` and
  `surprisal`, so a struct literal of either names them.
- `window::Asked` has the field `undecoded`, so a struct literal of it
  names it, and `files::ReadAs` has the variant `Bytes`, so a `match` on it
  needs an arm for it. Added says what each is.
- `aggregate::Row::key` is `&[u8]` in place of `&str`, so two keys that differ
  only in bytes that are no characters stay two rows, and `Table::add` takes
  any `Into<Vec<u8>>`, a `String` among them.
- `supertoken::SuperContext::units` is a `spill::Store<SuperToken>`, which
  derefs to a slice, in place of a `Vec<SuperToken>`.
- `records::RecordUnit` has the variant `Entry`, so a `match` on it needs
  an arm for it.
- `RecordUnit::records`, `Query::hits`, `window::range_of`,
  `window::window_of`, `report::grep_lines`, `report::lines_report`,
  `report::context_report`, `RuleScan::findings` and `RuleScan::fix_edits`
  return a `Result`, so a caller takes the value with `?` or `expect`:
  the entry unit's records come from the log reading, whose table check
  reports a store it could not make, write or read.
- `report::Context` has an `entries` field, the records that play the part
  of lines, so a struct literal of it names it; `None` keeps each line its
  own record.
- `isa::Tier`'s rungs are the x86-64 psABI levels and arm64's NEON:
  `Scalar`, `Neon`, `V1`, `V2`, `V3` and `V4` in place of `Scalar`, `Sse2`,
  `Avx2` and `Avx512`, so a `match` on it names the new variants. `V3`
  promises the whole x86-64-v3 set (`avx`, `avx2`, `bmi1`, `bmi2`, `f16c`,
  `fma`, `lzcnt`, `movbe`) where `Avx2` promised `avx2` and `bmi2`, and
  `V4` the whole x86-64-v4 set (`avx512f`, `avx512bw`, `avx512cd`,
  `avx512dq`, `avx512vl`) where `Avx512` promised `avx512f` and
  `avx512bw`. `Tier::name` gives the names `TREX_CPU_MAX` takes (`x86-64`
  for `V1` through `x86-64-v4` for `V4`, and `neon`), and `isa::tier` is
  the rung under that cap.
- `OrbitGroup::Case` holds a `CaseFold`, the width the group folds at, so
  code that wrote `OrbitGroup::Case` names one:
  `OrbitGroup::Case(CaseFold::Simple)` is the group `case` names, and
  `CaseFold::Ascii`, `Full` and `Lower` are `case/ascii`, `case/full` and
  `case/lower`. `CaseFold` is at the crate root beside `OrbitGroup`.
  `PatternBuilder::case_insensitive` gives the simple width, over tokens
  and over bytes.
- `mp4::Track::samples` is an `mp4::Samples` in place of a
  `Vec<(u64, u32)>`. Its `len`, `is_empty` and `iter` read as the vector's
  did, `iter` giving each sample's offset and size as a pair, and a sample
  size table that gives one size for every sample is kept as that size and
  the count.
- `profile::EchoProfile`, `profile::StressProfile` and
  `context::RelationReading` implement `Copy`, so a closure that is not
  `move` captures one by reference where it moved it in 0.3.0.
- `echo::EchoFrame` has the field `spread`, so a struct literal of it names
  it. Added says what it is.
- `ast::Look` has the variant `Time`, the assertion of a time relation such
  as `~during(@talk.wav: P)`, so a `match` on it needs an arm for it, and it
  no longer implements `Copy`: a `Time` look keeps the stream its assertion
  names, so a caller that copied a `Look` clones it.
- A match's offsets past 4 GiB of input are kept, so the accessors that
  give a match's or a register's span give a `WideSpan`, whose offsets are
  `usize`, in place of a `Span`, whose offsets are `u32`: `Match::span`,
  `Match::group_span`, `MatchRef::span`, `CaptureSlots::get`,
  `CaptureSlots::by_name`, `CaptureSlots::matched`, `captures_read`,
  `captures_read_at` and `SlotCursor::next_into`. `Match::list` and
  `Match::lists` give `&[WideSpan]`, and `Match::captures` and
  `MatchRef::captures` a `Vec<WideSpan>` in place of `&[Span]`. A
  `WideSpan` has the methods a `Span` has, so code that reads a span
  through `start()`, `end()`, `len()`, `is_empty()` or `range()` builds as
  it did, and `WideSpan::from` widens a `Span`.
- `Spanned` gives a match's registers one at a time: `register(i)` gives
  register `i`'s span as a `WideSpan` in place of `captures()`, which gave
  every register as `&[Span]`, and `history(name)` gives `&[WideSpan]`. An
  implementation of the trait writes `register` in place of `captures`.
- A function that finds matches as spans, or splits an input on them,
  panics on an input longer than 4 GiB, past what a `Span` can address,
  with a message naming `captures_iter`, where it gave offsets that
  wrapped at 4 GiB: `scan`, `scan_with_empty_loop`, `scan_with_shapes`,
  `find`, `find_at`, `find_iter`, `split`, `splitn`, `split_at_depth`,
  `scan_dual_grain`, `scan_gpu`, `scan_with_backend` and `scan_engine`. A
  `StreamScanner` panics once a match ends past 4 GiB of its input,
  naming `HeldStream`, which gives offsets at any length. `captures_at`,
  `is_match_at`, `shortest_match` and `shortest_match_at` panic on a token
  pattern over such an input, and `Match::captures_mut` on a match whose
  registers end past 4 GiB, naming `shifted` and `remapped`.
  `PatternSet::scan`, `scan_from` and `matches_with_spans` panic on such an
  input as well, naming `scan_matches`, and `PatternSet::matches_at` and
  `is_match_at` where a member is a token pattern.

#### Added

- The `calibration` feature, on by default, takes Flynnel's per-host
  calibration table: a process's first dispatch reads the dispatch profile a
  process on the host stored and stores its own where there is none, in
  `FLYNNEL_CALIBRATION_DIR` or else a cache folder, saying on the standard
  error what it found unless `trex::notice` has a sink. A library built with
  `default-features = false` and without it measures its profile at the first
  dispatch, keeps nothing and prints nothing.
- `pattern_reading` reads a pattern string by inference as a token pattern or
  a raw byte search, as the one search does: `read`, `read_over` and
  `read_against`, the last parsing the token reading against the declarations
  in force, counting a command's `SwitchSigns` beside the pattern's own signs,
  and settling a tie over an input as its `TieOver` says, whole or in pieces
  of `TIE_PIECE` (64 KiB), the first piece where the readings differ
  deciding. Each `Reading` names its `Grammar` and `Why`. `source_of` gives
  the text a reading runs as, a bare word as the quoted token equal to it,
  and `sigil_source` the raw search a byte sigil `/PATTERN/FLAGS` reads as,
  its inside after its flags as an inline group.
- `supertoken::text_units(toks, bytes, layer)` cuts a text's lines,
  sentences, clauses, paragraphs or whole document as units, each a run of
  significant tokens, across the cores, by the rules a `TextLayer` names;
  `supertoken::UnitLayer` names the units a reading at the supertoken grain
  reads, the role cut's, a text layer's, the records of the cut detection
  reads the input through, or the caller's own spans, by the names the
  surfaces give them (`UnitLayer::named`, `UnitLayer::named_over`,
  `UnitLayer::records`, `UnitLayer::partition`); `UnitLayer::by_what_is_read`
  names the layer detection reads an input at, its lines for a log, its
  sentences for prose and the role cut's units otherwise, which
  `named_over` gives where no layer or rule is named.
  `siblings::read_layered`, `context::Contexts::read_layered` and
  `gravity::Readings::read_units` read the supertoken grain over a layer's
  units, and `siblings::read_paired_layered` pairs each input's units of a
  text layer, cut from that input alone.
- `supertoken::unit_relations(units, toks, bytes, seam, key, below)` reads
  each unit of a layer against the others, a `UnitRelation` a unit: its
  echo and its shape, each an `Earlier` (the nearest earlier unit of its key
  or shape and how many earlier units have it), the key a `UnitKey` (`Text`,
  `Folded` or `Orbit` under a group); the seam strength of the cut before
  it; the binding of the cut after it; and, given another layer's units,
  which of them it contains, a `Composition` with the fewest, most and mean
  tokens of those inside (`Sizes`). `unit_echoes`, `unit_shapes` and
  `unit_composition` read the parts alone, writing and hashing the keys
  across the cores, each buffer sized before it fills and room the system
  refuses given back as `spill::Refused`; `gravity::unit_bindings` reads the
  bindings `Readings::read_units` keeps, with no other reading of the field;
  and `UnitLayer::named_with_below` names a layer and the layer below, each
  by the rules it reads by. The seam strengths are read from `seam`, the
  seam field, where the caller has it, or else at the units' starts alone.
- `seam::boundaries_at(input, cfg, at)` reads the seam strength in the field
  of `input` before each byte offset of `at`, bit for bit, from the counts'
  tables alone where a strength reads only its own position, under one pass
  and no spectral prior, and from the whole field otherwise.
  `Read::kept_seam_field()` gives the seam field an input keeps, making none.
- `context::Contexts::read_without_folds(toks, bytes)` reads the supertokens,
  the grains' agreement, the record period and the live periods as
  `Contexts::read` reads them, and no fold: the fields that keep the folds
  are empty, and `Contexts::at` and `Contexts::phase_of` panic on what it
  returns. `Contexts::read_layered_without_folds(toks, bytes, layer)` reads
  them over the supertoken layer `layer`, as `Contexts::read_layered` does.
- `profile::fold_units(units, tokens, ctx)` folds any `AxisProfile` over
  each unit of a partition or of nested layers in one walk of the tokens:
  a token joins the innermost unit open over it, read once under its own
  index, and a unit joins the one around it as it closes.
  `fold_units_with` takes the reading of a token as a closure, as the
  lattice's supertoken profiles read theirs.
- `Read::supertokens()` and `KeptReadings::supertokens()` give the input's
  supertokens at their own spans, kept with the profiles they are read
  over, and `Keeps::supertokens` says whether they are kept.
  `Read::text_units(layer)` gives a text layer's units the same way, kept
  in cells of their own, and each profile reading takes a `lattice::Rung`,
  the whole chunks, the role cut or a text layer, where a `Grain` names
  the first two: `read.magnitude_profiles(TextLayer::Paragraphs)` reads
  each paragraph over its tile. `Read::units_at(rung)`,
  `Read::text_gravity(layer)` and `Rung::of_layer(&layer)` go with them,
  `KeptReadings` has the kept-only ones, and `Keeps::text_layers` counts
  the text layers whose units are kept.
- `dependence::read_span(bytes, &units, start, end)` reads what a part of
  an input remembers, `units` the input's `TokenUnits`: its pairs counted
  again over the part's units each time the part is read, and the
  fluctuation of the windows the part holds, at their places in the input.
  `read_spans` reads many parts across the cores. `Read::memory_of(start,
  end)` reads a part through an input's lattice, which keeps the input's
  `TokenUnits` (`Read::token_units()`) and the fluctuation of each 2 KB
  chunk and of each supertoken's tile at the token and byte rungs
  (`fluctuation_profiles(grain)` and `byte_fluctuation_profiles(grain)`,
  the same on `KeptReadings`), and `Read::supertoken_memory()` reads each
  supertoken's tile. No table of pairs is kept. `Keeps` gains
  `token_units`, `fluctuation_profiles` and `byte_fluctuation_profiles`.
- `trex::selfref` reads the numbers that name a length, an offset or a
  count elsewhere in the same input. `analyze(tokens, bytes)` gives a
  `SelfRefField` of each run of digits's `Claim` (its value, whether its
  length, offset and count claims match, the record it links to and the
  records of its chain), with `profile()`, `chains()`, `claims_in(start,
  end)`, `start_share()` and `boundary_share()`, the last two how often
  chance matches an offset and a length. `SelfRefProfile` is a monoid in the
  `AxisProfile` shape, read from `AxisCtx::selfref`, with exact counts that
  add and the longest chain a maximum.
- `trex::pairing` pairs two sequences of units by content, each unit a
  64-bit key, equal units in the same order in both and as many as
  possible: `runs(first, other)` gives the pairs as `Run`s of units
  consecutive in both, a longest common subsequence, `runs_and_work` the
  `Work` they took as well, and `runs_within(first, other, pieces)` pairs
  the units of each piece among themselves, many pieces across the cores.
  The pairs are read by Myers' difference in linear space until it has
  taken as many steps as the bit-parallel reading of the same units takes
  words, and then split at the middle of the shorter sequence by two
  bit-parallel readings, one from each end, on two cores from 2^20 words.
  `siblings::read_paired(inputs, grain, pairing)` reads a set by content
  into a `PairedReading`: its lines, significant tokens and supertokens,
  each paired with the first input's and compared, the `pairing` its tokens
  were paired by, and at `Grain::Super` each supertoken of the first input
  over its tile, a `PairedSupertoken` of its lines and tokens.
  `siblings::TokenPairing` is `TopDown`, the default, the supertokens paired
  first and the tokens then within them
  (`siblings::paired_within_supertokens`), or `Exact`, the whole token
  streams at once (`SiblingField::paired`), with `name()`.
  `siblings::Units` is an input's units of one kind, the keys they pair by
  and the values they compare by, read by `Units::lines`, `Units::tokens`
  and `Units::supertokens`.
- `trex::numbers` reads what a span's numbers share below their values.
  `NumberProfile` is a monoid in the `AxisProfile` shape, with `count`,
  `unread`, `finest`, `step` and `leading`, and `decimals()`, `zeros()` and
  `leading_law_distance()`; `Step` has `join`, `is_whole` and `to_text`;
  `of_tokens(bytes, tokens)` reads runs of tokens across the cores and joins
  them; `leading_law_share(digit)` is the law's share of a leading digit. An
  `Input` keeps a number profile for each 2 KB chunk on first need, counted
  against the memory limit, the digits of a step past 2^64 among them:
  `Read::number_profiles()`, `Read::numbers()` for the whole input,
  `KeptReadings::number_profiles()` and `Keeps::number_profiles`.
- `profile::LeanProfile`, the lean as a monoid at any rung: the units leaning
  ahead, behind and neither way, the turns, and the first and last lean carried
  across a join, with `of_field` over the units of a seam field, bytes or any
  cut's units read through `seam::analyze_symbols`, `of_tokens` over the
  significant tokens, and `persistence()`; `profile::lean_of`, one unit's lean;
  `Read::lean_profiles(grain)` and `Read::byte_lean_profiles(grain)`, an input's
  lean over its tokens and over its bytes, for each 2 KB chunk or, at
  `Grain::Super`, for each supertoken over its tile, each kept in a lattice
  cell of its own on the first ask, with `Keeps::lean_profiles` and
  `Keeps::byte_lean_profiles`. `LeanProfile::of_field_across_cores` and
  `of_tokens_across_cores` read the same profiles across the cores, and
  `LeanProfile::of_seam(bytes, toks, field)` reads both rungs as `trex seam`,
  the Python package and the PowerShell module read them, from the lex the
  field was read over: across the cores from `profile::LEAN_ACROSS_FROM`,
  256 KB, and in one walk below. `seam::analyze_lexed(bytes, cfg)` is the seam
  field with that lex, `seam::analyze_over(bytes, toks, cfg)` is
  `seam::analyze_with` over a lex the caller holds, and
  `seam::analyze_read(read, cfg)` is `seam::analyze_in` through a `Read` of an
  `Input`.
- `numbers::NumberProfile` reads the numbers of a cut's units too:
  `of_unit(kind, bytes)` and `add_unit` read one unit's, of the kinds
  `NumberKind` names, and `units`, a `UnitNumbers` with `kinds` and `or_bits`
  that a text's profile leaves empty, is read by `of_kind`, `or_bits()`,
  `low_zero_bits()` and `high_bits()`. `numbers::of_lens` and `of_lens_in`
  read a lens's numbers as a `LensNumbers`, with a `LensTile` for each
  supertoken where they are asked for, and `of_reading` and
  `tiles_of_reading` those of a `lens::Reading`. A `Reading` keeps its
  numbers on first need, a profile for each 2 KB chunk of its bytes and for
  each supertoken's tile, `Reading::number_profiles(grain)`, with
  `Reading::numbers()` for the whole, and `lattice::lenses::size_of` counts
  them.
- `profile::AxisProfile` has `absorb`, which joins a reading onto another in
  place, and `of_run`, the fold of a run of tokens, both with defaults.
- `echo::KeyGaps`, a key's occurrences as a monoid in stream order, its gaps
  and their squares summed exactly and the gap across a join counted, with
  `mean()` and `cv()`; `echo::Recurrence`, what a spread reads as;
  `EchoFrame::spread`, `EchoFrame::dispersion()` and
  `EchoFrame::recurrence()`, the key's spread on each of its frames. The
  frame stays 32 bytes.
- `files::WalkOptions::whole_first` hands each container a walk opens over
  whole, as an input of its own, just before its members, as `trex detect`
  lists them.
- `relation::report(tokens, bytes)` gives the relation axis's numbers as a
  `RelationReport`, what the field `relation::analyze` makes and the graph
  readings over it come to, with neither made; `relation::report_in` takes
  bytes or an `Input`, whose lattice keeps them. `Read::relation_report` and
  `KeptReadings::relation_report` read them there, and
  `Keeps::relation_report` says whether they are kept.
  `relation::analyze_across_cores` gives the field itself, made across the
  cores from 32,768 tokens, as `Read::relation_field` and
  `relation::analyze_in` make it.
- `orbit::OrbitReading::of(tokens, input, group)` reads the orbits of an
  input's tokens with each distinct text folded once, across the cores from
  65,536 tokens: `orbit_of(k)` is a token's orbit, `in_orbit(orbit)` the tokens
  of one, `classes(input)` each orbit with the texts that fold onto it, and
  `forms` those texts as strings. `orbit::collapse`, `collapse_stats` and
  `matches` read by it, and `tokenize_tokens` and `shape_boundaries` read a long
  input across the cores.
- `echo::analyze_in`, `relation::analyze_in` and
  `gravity::Readings::read_in` take bytes or an `Input` and give the echo
  field, the relation field and the gravity readings at a grain as an `Arc`,
  the same ones a read of the bytes makes. Through an `Input` they are read
  over the lex its lattice keeps and are kept in its lattice on the first ask,
  within the memory limit, so a second ask hands back the same one;
  `Read::echo_field`, `relation_field` and `gravity` read them there, and
  `Keeps::echo_field`, `relation_field` and `gravity_readings` say whether
  they are kept. `Readings::size` is the bytes the gravity readings hold, as
  the memory limit counts them. `context::Contexts::read_in` and
  `orbit::tokenize_in` read the contexts and the orbit tokens over the same
  kept lex, so an input whose lex a scan or an axis kept is not lexed again
  for them.
- `gravity::Readings::read_orbits(group, bytes, toks)` reads the pair field
  at the token grain with each significant token typed by its orbit under
  `group`, its text up to the group's symmetry as `orbit::canonical` reads
  it, in place of its kind: the 255 commonest orbits kept by frequency and
  every other orbit one type more.
- `lattice::forms::tokens_of_parts` and `lattice::forms::significant_of_parts`
  give the tokens `lattice::whole_lex` and `lattice::significant_lex` give,
  made from the significant parts of the lex, as `Read::kept_parts()` hands
  them out, and the bytes, with no second lex, across the cores where the
  parts are those of a lex made across them.
- `message`: where the library's own messages go while it runs, among them
  a device call that failed and was answered on the host, a spill file that
  could not be removed and a resident's trouble with its folders. With no
  sink set they print on the standard error as they did;
  `message::set_sink` hands each to a `fn(&str)` of the program's, set
  once.
- `lattice::bricks`, a volume's voxels read by bricks of 8 by 8 by 8. A
  `Grid` is one channel of a volume inside a buffer of samples: the bytes,
  their `SampleForm`, how many channels a voxel holds and which one, and the
  voxels along x, y and z; `Grid::new` refuses a channel past the last and
  bytes that do not hold every voxel the size names. `read_box` reads a box
  from the samples and `count_range` counts the voxels whose samples are in
  a range. `VolumeBricks::of` reads every brick once, across the cores, and
  keeps a level above for each 2 x 2 x 2 group of the level below, up to one
  node for the volume, so the levels are a min-max octree: `reading` reads a
  box from the nodes it covers whole and the samples of the bricks it cuts,
  a box of 512 voxels or fewer from its samples, and `found` counts a
  range's voxels, passing over every node whose least and greatest leave no
  room for the range and reading the samples whole where the bricks it
  keeps hold over a quarter of the volume. A reading (`VoxelReading`) holds
  a box's count, the sums of its samples and of their squares, its least and
  greatest, and how many voxels repeat the one to their west: whole samples
  sum in integers (`WholeVoxels`), `f32` samples in an `ExactSum`
  (`FloatVoxels`) and `f64` samples in an `ExactSum64` (`DoubleVoxels`), so
  a box reads the same however its voxels are grouped. On a CT volume of
  256 x 256 x 256 `u16` samples (32 MiB), timed in five rounds of the test
  binary built as the release is from this change's volume code (sha256
  d852dde1), making the bricks takes 9 ms (median) and keeps 2.4 MB. A thousand boxes 64 voxels a side read in 225 ms from the bricks
  against 440 ms from the samples, a thousand of 128 a side in 871 ms
  against 2,927 ms, and three reads of the whole volume in 0.003 ms against
  68 ms. A range that matches no voxel is found in 0.01 ms against 11.8 ms
  for a read of every sample, and one that 228 of the 32,768 bricks may
  hold in 0.19 ms against 10.1 ms; one that 10,644 bricks may hold, over
  the quarter, reads every sample, in 13.1 ms against 11.8 ms. As `f32`
  values, two hundred boxes of 64 a side read in 197 ms against 674 ms.
- `lattice::Commutative`, the mark of a reading whose join takes no order:
  the readings of any parts, read in any order and joined in any grouping,
  join to the same reading. `Feeds`, `Utf16Units`, `Present`, `ByteCounts`,
  `TokenPresence` and the three voxel readings carry it, and so do pairs and
  triples of readings that carry it.
- `exact::ExactSum64`, a sum of `f64` values held exactly, so it is the
  same in any grouping, read rounded once to the nearest `f64`, a tie to the
  even one: `of`, `add`, `add_square` (the square rounded once, then added
  exactly), `join` and `value`. A sum holding an infinity reads as it, and
  one holding infinities of both signs or a value that is not a number reads
  as not a number.
- `spill::Buffer`, the run of bytes a decoder makes its output in: one
  owner's bytes, in a vector or in address space reserved ahead and backed
  by memory as the bytes are written, which never moves them. It reads as a
  slice and is written in place (`Deref` and `DerefMut` to `[u8]`,
  `as_slice`, `as_mut_slice`, `AsRef<[u8]>`), grows as a `Vec<u8>` does
  (`new`, `with_capacity`, `push`, `extend_from_slice`, `Extend<u8>`,
  `reserve`, `reserve_exact`, `capacity`), is cut (`truncate`, `clear`),
  and is handed over as a vector (`into_vec`, `From<Buffer> for Vec<u8>`)
  or to a `spill::Bytes` with no copy (`From<Buffer> for Bytes`). It is
  made from a vector with no copy and from a slice by one (`From<Vec<u8>>`,
  `From<&[u8]>`), compares with a `Buffer`, a slice, an array and a
  `Vec<u8>`, prints as a byte slice does, and a clone of it is a copy.
  `spill::Bytes` holds the bytes of a `Buffer` where the decoder made them,
  and every clone of it shares them. `try_reserve` and `try_reserve_exact`
  make room as `reserve` and `reserve_exact` do and, where the system
  refuses the memory, give a `spill::Refused` and leave the bytes and the
  room as they were; `reserve` and the others end the process there, as a
  vector does.
- `spill::Refused`, what the system refused a reading, said in words:
  `Memory { bytes }`, the memory the reading asked the system for in the
  call it refused ("the system refused 1048576 bytes of memory"), or
  `Store { path, why }`, the spill store at `path`, a spill file it would
  not make, write or read or the spill folder whose free space it would not
  say ("the system refused the spill store at …: …"). It is an `Error`, and
  an `InflateError` and a `spill::ReadError` carry it.
- `spill::ReadError`, why a reading stopped, of a JSON, YAML, XML, table
  or record-stream text, of a cut, or of an input through a lens
  expression: `Invalid(why)`, what breaks in the bytes and where, or a
  `TREX_SPILL` value the reading does not take, in words; or
  `Refused { refused, words }`, what the system refused it, with the
  reading's words beside it, what it was doing and the byte it had
- `spill::ReadError`, why a JSON, YAML, XML or record-stream reading, or an
  image's or a stream's decode, stopped: `Invalid(why)`, what breaks in the
  bytes and where, or a `TREX_SPILL` value the reading does not take, in
  words; or `Refused { refused, words }`, what the system refused it, with
  the reading's words beside it, what it was doing and the byte it had
  reached. `kind` says which of three it is, a `ReadErrorKind` (`Invalid`,
  `Memory` or `Store`), it is an `Error` that displays its words, and
  `From<ReadError> for String` gives them. The readers'
  functions that make a store give one: `json::parse`, `parse_lines`,
  `cut`, `cut_lines`, `cut_as`, `places` and `Document::steps`;
  `yaml::events`, `parse`, `cut`, `cut_as`, `places`, `values`, `extent`,
  `bits` and `Stream::steps`; `xml::parse`, `summarize`, `cut`, `cut_as`,
  `places`, `values` and `Document::steps`; `rows::Reader::new`, `parse`,
  `RowsLayout::header`, `cut`, `cut_as` and `places`; `csv::parse`,
  `header`, `read_table`, `layout`, `cut`, `cut_tsv`, `cut_as` and
  `places`; `samples::cut`, `cut_as` and `waves`; `pixels::cut`,
  `cut_as`, `runs`, `rows` and `PixelAxes::read`; `instructions::cut` and
  `cut_as`; `events::cut`, `cut_as` and `places`; and the functions a
  `lens::Op` holds, `Unwrap`'s, `Cut`'s and `CutWith`'s. `lens::read`,
  `read_with`, `read_member`, `read_bytes`, `read_in` and
  `lattice::Read::lens_reading` give one where no way through the
  expression reads the input: `Refused` with the first refusal in the
  expression's order where the system refused a way through, else
  `Invalid`, its words naming every lens that could not read and why
  either way. `json::layout`,
  `json::lines_reading`, `xml::layout`, `yaml::layout` and
  `yaml::detected` give a `Result` whose error is what the system refused,
  where a store the reading needed was refused, and `Ok(None)` for bytes
  that are not of their kind.
  `RowsLayout::header`, `cut`, `cut_as` and `places`. The image and stream
  decoders give one too, `Refused::Memory` with what the bytes were for
  where the system refuses the memory for their bytes, rows, pixels or
  entries: `png::decode`, `gif::decode`, `tiff::decode`, `lzw::decode`,
  `lzw::decode_compress`, `ccitt::decode`, `brotli::decode` and
  `compress_z::decode`. `json::layout`, `json::lines_reading`,
  `xml::layout`, `yaml::layout` and `yaml::detected` give a `Result` whose
  error is what the system refused, where a store the reading needed was
  refused, and `Ok(None)` for bytes that are not of their kind.
- `split` answers a raw search for whole words from an input's tokens, and
  finds what the search finds over the bytes on every input. `Split::of` reads
  a search of four shapes and gives `None` for any other: a whole word, as
  `\bword\b` or under `-w`; one of several whole words; a run of whole words
  with only separator bytes between; and each of those with letters folded
  under `(?i)` or `(?ia)`. `Split::spans` reads each token by its bytes, never
  by its kind. A token of word characters that no word character touches is a
  whole word to the search, a token with no word character holds none, and any
  other token can hide one, as a quoted string can, so the search itself reads
  only the stretches that hold such a token. `Split::chunks` names the chunks
  a match of a one-word search can start in, from the readings an input's
  lattice keeps, a reading being a small fact kept for each chunk of an input,
  such as which byte values it holds, and it keeps a chunk whose byte values
  have no reading, as the bytes past an input's last whole chunk have none;
  `Split::spans_in` and `Split::bytes_in` read those chunks alone.
  `Split::whole_words` gives a `-w` search's words at each place of a match,
  each with whether a trigram sketch places every spelling of it.
  `split::Column` keeps a mark of two bytes for each
  token: 0 for a token a search has to read, 1 for a token with no word
  character, and for a whole word a fingerprint of its text under simple case
  folding. `Split::spans_by_column` reads only the tokens whose mark is 0 or
  the fingerprint of one of the search's words. A token slice is a run of word
  characters, or a run of other bytes, inside a token: `"foo bar"` is a quote,
  `foo`, a space, `bar` and a quote, and `1.0.2` is `1`, a dot, `0`, a dot and
  `2`. `Column::with_slices` keeps the same marks and, beside the tokens, a
  mark for each token slice of every token marked 0, and
  `Split::spans_by_column` reads such a token by its slices, so the tokens
  stay as the lexer made them; `Column::slices` counts the slices kept and
  `Column::slice_marks` gives a token's. `split::sliced` gives an input's
  tokens with each token its caller
  names cut into its token slices, and `split::nested` gives them with each
  quoted string cut into the tokens of its inside. `lexer::quoted_inside`
  gives a quoted token's inside, and `lexer::lex_nested` hands its caller
  every token `trex grep -t` reads in a text, each quoted string's inside
  lexed again to every depth. `Split::spans` and a `Column` read either cut as
  they read the tokens. Over 2,524 text files of the corpus and 15 files of
  prose, code, wiki text, logs and data of 1 to 16 MB, 51,787 searches of a
  word or of one of several find the spans the raw search finds, by
  `Split::spans`, by the column and by the column with its slices, and so do
  64,175 searches of a run of words by `Split::spans`. Over 16 MB of prose,
  code and data (`examples/what_a_nested_reading_saves.rs`) a search has to
  read whole 3.3%, 8.2% and 59.5% of the bytes by the tokens' marks and 0.03%,
  0.11% and 0.11% with the slices kept, which add 0.05, 0.20 and 1.73 bytes
  for each byte of input. In a build made as the release is made, on Windows
  11 Pro on an AMD Ryzen 9 7900X, the lex and the column take 1.8 to 1.9, 1.7
  to 1.8 and 1.5 to 1.6 times the lex alone and with the slices 1.9 to 2.0,
  1.8 to 1.9 and 2.9 to 3.4 times; a word under `(?i)` takes 751, 452 and 618
  ms by the raw search, 54, 94 and 636 ms by the column of the tokens alone,
  and 12, 9 and 13 ms by the column with its slices; and one of about 1,000
  words takes 1,498, 5,900 and 63,594 ms by the column of the tokens alone and
  104, 156 and 187 ms by the column with its slices.
- A raw search run by its automaton is measured, and no search path reads it:
  `examples/what_a_token_step_saves.rs` runs it from a module the documentation
  leaves out. The automaton is the pattern's position automaton started afresh
  at every byte, for a pattern whose leaves take ASCII bytes, with `\b`, `^`
  and `$` left out and read by the search where it confirms; under `(?i)` a
  word that holds an s or a k is not such a pattern, since the long s and the
  Kelvin sign fold with them, and under `(?ia)` it is. Run over every byte with
  no tokens, the automaton hands the search itself only the stretches in which
  it says a match ends. Run over an input's tokens, each token is read as its
  idle step, what its text does from a place where no match is under way, made
  once for each distinct text and looked up after, and only a token met with a
  match under way is read by its bytes. Run across the cores, each 2 KiB chunk
  is read as what it does whatever is alive at its start, and the chunks are
  applied in order. Each way finds what the search finds over the bytes. Over
  16 MB of prose, code and data, in a build
  made as the release is made, on Windows 11 Pro on an AMD Ryzen 9 7900X, a
  number with a unit (`\d+(?:ms|MB|KB|GB)`) takes 543, 417 and 577 ms by the
  raw search, 25, 20 and 22 ms by the automaton over every byte, and 16, 11
  and 7.5 ms by the tokens' steps; a word in capitals under `(?ia)` takes
  1,014, 616 and 431 ms, then 112, 62 and 29 ms, then 102, 51 and 17 ms; and
  a word as plain bytes takes 68, 28 and 9 ms by the raw search and 90, 47 and
  14 ms by the tokens' steps. Those figures leave out the making of a
  pattern's idle steps over an input's texts, 6 to 16 ms more. The texts'
  numbers take 1.8, 2.8 and 1.9 times the lex alone to make and keep 1.0, 1.2
  and 0.6 bytes for each byte of input.
- `byte_search::GramSketch` keeps which three-byte runs each 2 KiB slot of a
  buffer holds, 2048 bits a slot folded to ASCII lower case, a row a bit across
  parts of 512 slots: `of` makes one, `fill_until` fills a part at a time and
  stops where asked, and `places_of(literal, most)` gives the `PlaceMap` of the
  slots a literal can start in, `None` for a literal under three bytes or one
  more than `most` of the slots can hold. A slot a literal starts in is never
  left out. `places_within(clauses, within, across, most)` gives the blocks
  where a literal of every clause can start and `within`, another `PlaceMap`
  of the buffer, keeps the block, in one reading that skips the parts `within`
  keeps nothing of and stops once more than `most` of the blocks are kept; a
  clause with a literal under three bytes leaves every slot in.
  `lines_across(feeds)` gives, from how many line feeds each slot has, the
  slots a line runs across with two others or more, and every clause leaves
  the slots `across` marks in, since the literals of a match in such a line
  can be slots apart: a `within` that keeps a line by the slot it starts in
  loses no line.
- `host::total_memory()` gives the bytes of physical memory the host has,
  `host::page_size()` the bytes of a page of its virtual memory, and
  `host::this_thread_in_the_background()` lowers the calling thread below the
  usual priority, each with an error on a platform it has no call for.
  `trace::event(format_args!(..))` prints a line timed in microseconds from the
  process's first event where `TREX_TRACE` is set.
- `ast::Pattern::ByteSpan` holds a `\{bytes:...}` atom as a
  `byte_search::ByteSpan`, and `ast::Atom::BoundBytes` a byte-pattern with
  named groups as a `byte_search::BoundBytes`, each giving its registers by
  `names` and `certain_names`. `Pattern::has_byte_span` and
  `Pattern::opens_with_byte_span` say whether a pattern holds one and whether
  a match can open on it, and `Pattern::can_split_a_character` and
  `PatternSet::can_split_a_character` whether a span can start or end inside a
  character, which a text type with no offset there refuses.
  `bytepat::BytePat::binds` says whether a group has a name, and
  `BytePat::without_names` gives the pattern with nothing bound.
- `Template::reads_longest` says a template writes a longest end, and
  `rewrite::Longest` holds a match with its end for rendering one, through
  `Spanned::longest_end`, with `ReportAt::longest_end` placing it in the
  offsets a report counts. The rewrite functions find the end themselves.
  `PatternSet::longest_ends` answers a set's matches, each under the member
  that made it. `report::human_report_with`, `json_report_with`,
  `json_extras_with` and `match_text_with` write the ends they are given, as
  `context_report_bytes` does. `RuleScan::with_longest_ends` gives every
  finding its end in `Finding::longest_end`, a rule whose message or fix
  writes one gives its own findings theirs, and `Finding::render_report` and
  `render_report_bytes` render a template at a finding. `RuleScan::stream`
  finds no end and panics over a rule that writes one, which
  `RuleScan::reads_longest` says.
- `bytepat::parse_raw` reads a byte-pattern for a search over an input's
  bytes, where a match starts and ends anywhere: the anchors `^`, `$`, `\A`
  and `\z` and the flags `m` and `s` are read, `\D`, `\W` and `\S` are
  negated classes of one character or one stray byte, and a group captures
  by number and by name, `(?<name>...)`, `(?P<name>...)` or `(...):name`.
  It takes lookaround, `(?=...)`, `(?!...)`, `(?<=...)` and `(?<!...)`, a
  positive one keeping its groups, a lookbehind's longest match bounded and
  a group in it captured from the start nearest the position; references to
  a group, `\1` to `\99`, `\g1`, `\g{N}`, `\g{-N}`, counted back among the
  groups opened so far, `\g{name}`, `(?P=name)`, `\k<name>`, `\k{name}` and
  `\k'name'`, which may name a group opened later or still open, fail while
  it is unset, and under `(?i)` match character by character by the fold
  sets, a stray byte as that byte; atomic groups, `(?>...)`; and possessive
  quantifiers, `*+`, `++`, `?+` and `{m,n}+`, the last meaning `(?>x{m,n})`,
  which stay greedy under `(?U)`.
  A colon right after a lookaround or an atomic group is a colon, as it is
  not after `(?:...)`.
  Between backticks the anchors, the flags `m` and `s`, lookaround,
  references, atomic groups and possessive quantifiers stay refused, and a
  plain group only groups. `\g<N>` is refused, since
  it calls a group as a subroutine in PCRE and Ruby, and so are three octal
  digits after a backslash.
  `bytepat::parse_in` reads one in a `bytepat::Mode`, `Token` or `Raw`, and
  `bytepat::parse` stays the reading between backticks, and
  `bytepat::parse_in_to_depth` takes a nesting limit, `parse_in` taking
  `parser::NEST_LIMIT`. `bytepat::Look` is an assertion and
  `bytepat::Capture` how a group captures, its number and its name.
- A report's byte forms keep an input's bytes as they are:
  `Template::render_report_bytes` and `render_explained_bytes`,
  `report::lines_report_bytes`, `context_report_bytes` and
  `painted_line_bytes`, `Painter::paint_kinds_bytes` and `paint_bytes`.
  `report::lines_report`, `context_report` and `painted_line` are those read
  as text. `report::text_members` writes the JSON members of a part of an
  input, `report::quoted` quotes one with a stray byte as `\xFF`, and
  `decoded::base64_text` writes bytes in base64.
- `ShapeSet::raw` is a set against which every pattern is a raw search, in
  `parse_with_shapes` and in a pattern file's `let` lines, bare lines and
  rules alike, and `ShapeSet::is_raw` says whether a set is one. A shape, a
  kind or a lens declared into one is refused, naming why.
  `Declarations::raw` gives declarations built on such a set, which stay raw
  through every rebuild.
- `window::Asked::undecoded` reads an input as the bytes it is, a byte order
  mark among them, so every offset is the input's own; `files::ReadAs::Bytes`
  is the same reading for an edit, `ReadAs::text` gives the text of a file's
  bytes under any `ReadAs`, and `files::written` writes `Bytes` edits as they
  are. `files::WalkOptions::archives_only` opens a file archive and keeps
  every other container whole, by `archive::may_be_archive` and
  `archive::open_archive`.
- `parse_bytes` reads a raw search, a byte-pattern matched anywhere in an
  input's bytes, into the `Pattern` every function takes, and
  `PatternBuilder::bytes(true)` builds one: `case_insensitive` and
  `orbit(OrbitGroup::Case(CaseFold::Simple))` mean `(?i)`,
  `orbit(OrbitGroup::Case(CaseFold::Ascii))` means `(?ia)` and `swap_greed`
  means `(?U)`,
  `empty_loop(EmptyLoop::Perl)` gives the search the backtracking reading of
  a loop that can run empty, which `reading` reports and the search holds at
  every entry point, while `build` refuses the case group's full and
  lowercase widths, which fold no character to one character, and `orbit`
  with another group, each naming why. A raw search is
  `ast::Pattern::Raw`, holding a `byte_search::RawSearch`. Every function
  that takes a `Pattern` answers one from the input's bytes and lexes
  nothing: the scans, `find`, `find_iter` and the other cursors, the
  captures in each form, the splits, `shortest_match`, the backends and
  the engines (the device declines it, and the dual grain runs it as one
  chunk), a rewrite, a `PatternSet` holding one beside token patterns, and
  a `StreamScanner`, which commits every match that starts before the last
  point no match crosses and no reading before it looked past, deciding each
  position once the bytes it reads have arrived, so a line's matches are final
  when the line ends. `StreamScanner::settled` gives that point, and the
  stream keeps the four bytes before it and the longest lookbehind's reach.
  Shapes and an empty-loop reading given to a function change nothing a raw
  search finds. The `_at` functions resume a raw search at their offset. A group
  without a name is the register named by its number, so `${1}` reads
  group 1, and a group a match did not take holds an empty span at the
  input's start in a `Match` and `None` in `CaptureSlots`.
- `longest_end` gives where the longest match from a match's start ends: the
  furthest end among the readings of the attempt that found it which report
  the same start, so past a shorter reading the pattern prefers, as
  `"a" | "a" "b"` over `a b` matches `a` and has the longest end of `a b`.
  `longest_ends` answers all of an input's matches from one lex. Each has
  `_with_shapes` and `_with_empty_loop` forms, and `engine::longest_end_reading`
  and `engine::longest_ends_reading` answer over a lens's reading. A raw
  search's match answers from its own search, and a token match from a search
  anchored at its attempt that keeps every thread, on the engine its scan
  takes. A `\K` pattern takes any of the matches `scan` reports, each once
  and in the order it reports them.
- `rewrite::Template::render_bytes` renders a template for one match as the
  bytes a rewrite splices into its place, each reference with no accessor
  giving the bytes it names as they are, UTF-8 or not; `Template::render`
  stays the text form.
- `byte_search` runs a raw search, a byte-pattern as `bytepat::parse_raw`
  reads it matched anywhere in an input's bytes, as threads kept in
  priority order, so it never backtracks. A pattern with lookaround, a
  reference or an atomic group, and one read the backtracking way whose
  loops can run empty, runs on a set engine behind every method here: each
  state a program step at a byte position with the spans its groups took,
  deduplicated, with a polynomial worst case where the threads' is linear.
  Unless the backtracking reading is named its empty loops read as the
  threads' do. `byte_search::RawRegex::new`
  compiles one and `RawRegex::compile` a parsed `bytepat::BytePat`;
  `find_at` gives the leftmost-first match at a position or after it, and
  `find_iter` every match as a `RawMatches` iterator, an empty match where
  the previous one ended skipped, which `find_iter_from` and `next_match`
  resume where an iteration stopped. `shortest_end` gives where the
  soonest-ending match from a position ends, and `advance` reads a stream's
  bytes into a `StreamState`, whose `cut` is the last point read where no
  match crosses and whose `shift` moves it past dropped bytes. A
  `byte_search::RawMatch` gives its start and end, the end leftmost-longest
  gives from the same start as `longest_end`, and each group's span;
  `groups`, `names`, `capture_names` and `certain_groups` give how many
  groups capture, the named ones, each group's register name and the groups
  every match takes. `byte_search::RawSearch` is a raw search as a
  `Pattern` holds it: `RawSearch::parse` reads one under a nesting limit and
  starting flags, `source` and `regex` give its source and its program, and
  `to_match` a match as a `Match` with its registers. Its tests check the
  matches and the groups against the regex crate's str and bytes APIs and
  against what `tools/raw_regex_oracle.py` dumps from Python's `re` for
  1200 cases, each longest end against regex-automata's longest match from
  the same start, and each soonest end against the earliest end of
  regex-automata's anchored search from every start. The set engine's are
  checked against the same script's 22415 cases of Python's `re`, over text
  and over stray bytes, 12000 of them drawn from a fixed seed: every match and
  group, each longest end and each soonest end, those from a match forced to
  end at each offset; against the threads on every pattern they take; and
  by hand where `re` reads otherwise or refuses, as for a reference to a group
  opened later, a lookbehind whose starts vary, the folds it does not make,
  and a possessive count requiring two runs or more, whose answers are Perl's.
- `samples`: the samples cut. `SampleForm` is how one sample's bytes read
  (width, sign, byte order, float; `value`, `amplitude`, `extreme`,
  `silent`, `decibels`, `full_scale`), `SampleLayout` a stream's form,
  channels, a `NonZeroU32`, and rate, from the reading's fields
  (`from_fields`), the measured detector (`detected`) or a lens body
  (`with_params`), with `place` of a byte and `seconds` of frames; `cut`
  is the lens's cut, `cut_as` the cut under a layout, `runs` the
  supertokens with the audio roles; `SILENCE_FLOOR_DB`,
  `SILENCE_MIN_SECONDS`, `SILENCE_MIN_FRAMES_WITHOUT_RATE`,
  `CLIP_MIN_FRAMES` and `STEADY_MIN_FRAMES` state the floors with their
  provenance.
- `TokenKind::Sample(SampleForm)` is a sample token's kind, named
  `sample`, with codes past the custom block, and
  `TokenKind::Pixel(PixelForm)` a pixel token's, named `pixel`, with codes
  past the sample block; `Role` gains `Silence`, `Clip`, `Steady`,
  `Moving`, `Wave`, `Blank`, `Flat`, `Textured`, `Row` and `Patch`,
  `Role::ALL` lists every role, `Role::is_audio` and `Role::is_image` tell
  the families apart and `Role::fields` lists what a body on the role
  reads; `SuperContext::from_units` builds the window a scan reads from the
  store of units a cut made, `with_folds` adds the folds with the bytes
  their texts are read from, `with_layers` adds the layers, `holding`
  gives every unit holding a token, each a `Holding` whose `fold` is a
  `UnitFold`, and `starts_any` whether it opens one;
  `supertoken::UnitFold` is a unit's fold and `supertoken::Layer` a
  grouping a cut adds.
- `pixels`: the pixels cut. `PixelForm` is how one pixel's bytes read
  (channels, depth, byte order; `channel`, `rgba`, `luma`, `hex`,
  `is_color`, `step`), `PixelLayout` an image's form, width, a `NonZeroU32`,
  and height (`from_fields`, `detected`, `with_params`, `place`, `pixel`,
  `pixel_clamped`), `ColorLiteral` a hex color, `Patch` and `patch` the 3x3
  superpixel, `PixelAxes` the raster axes over every pixel, `cut`, `cut_as`,
  `runs` and `rows` the cut and its units; `measured::pixel_layout` names
  the rows of headerless bytes. `samples::WaveFold` and `samples::waves`
  are the wave layer; `raster::Fold` is a run's and a row's fold.
- `instructions`: the instructions cut. `Class` is what an instruction
  does, one vocabulary over every architecture (`ALL`, `name`, `parse`,
  `ends_block`), `CodeLayout` a section's architecture and mode, from the
  reading's fields (`from_fields`), the measured detector (`detected`) or a
  lens body (`with_params`), with `decode` of the instruction at a byte,
  `decode_token` of a token's bytes at its offset and `decode_all`; `Instr`
  is one decoded instruction (length, class, mnemonic, opcode, immediate,
  displacement, target, operand size, prefixes, shape, frame bytes and
  prologue mark; `magnitude`), `InstrAt` an instruction token's place for
  `TypedPred::matches_at`, `CodeFold` a block's, a function's or a
  prologue's fold (`len`, `bytes`, `calls`, `branches`, `frame`; `field`);
  `cut` is the lens's cut, `cut_as` the cut under a layout, `shown` the
  text a listing shows an instruction as, `shape_keys` the keys `@echo`
  reads over code, and `x86::decode` and `arm64::decode` the decoders, x86
  in its 16, 32 and 64-bit modes and arm64 at its fixed width.
  `TokenKind::Instruction(Class)` is an instruction token's kind, named
  `instruction`, with codes past the pixel block; `Role` gains `Entry`,
  `Body`, `Exit`, `Pad`, `Data`, `Function` and `Prologue` and
  `Role::is_code` names the family; `UnitFold::Code` holds a `CodeFold`
  and `UnitField` gains `Bytes`, `Calls`, `Branches` and `Frame`;
  `typed::Field` gains `Opcode`, `Mnemonic`, `Imm`, `Disp`, `Target`,
  `Size`, `Lock`, `Rep`, `Rex`, `Vex` and `Evex`, `Ty::Hex` reads a number
  decimal or hex after `0x`, signed, and `TokenAt::Instruction` is the
  place; `typed::value_of_token(kind, bytes, at)` reads a token's value
  from its bytes and its place and `engine::token_at` gives the place
  under a reading's layout; `Pattern::reads_instructions` says a pattern
  reads code and `profile::AxisCtx::code` carries the layout to the
  magnitude profile. `lens::read_member(input, &expr, shapes, fields)`
  reads a container's member with the fields its header carried;
  `detect::detect_member(bytes, fields)` detects one, naming a section the
  header marks code `code/code` at `Strength::Structure`;
  `files::member_of(path)` reads the one member a path like
  `app.exe/.text` names and `files::collect` takes such a path where it is
  no file; `sections::members` fills each member's `fields` with the
  executable's `architecture`, `bits` and `byte_order` and with
  `executable=true` on a section the header marks code.
- The `samples`, `pixels` and `instructions` cuts make their stores where
  a `spill::Placement` says. `samples::waves`, `pixels::PixelAxes::read`,
  `pixels::runs` and `pixels::rows` take one, and they and the `cut_as` of
  each cut return a `Result` whose error says why a store could not be
  made or written. `samples::runs` hands each supertoken to a function, a
  `PixelAxes` keeps each axis in a `spill::Store`, and `pixels::Flow` is a
  pixel's flow, its octant and its size.
- `rows`: TREX's record stream for a database member and the rows cut.
  `Storage` is a cell's storage class (`null`, `integer`, `real`, `text`,
  `blob`), `Value` a cell's value, `Header` the stream's header (kind,
  table, columns, indexes, its pages as a `spill::Store` of `Page`s,
  rows), `Writer` what a decoder fills and
  `Reader` what reads each row back with where its rowid and cells are
  (`parse` the whole stream); `RowsLayout` the layout a reading carries,
  `header` reading the names again from the bytes; `Fold` the folds of the
  cells, rows, pages, subtrees and keys (`CellFold`, `RowFold`, `PageFold`,
  `TreeFold`, `KeyFold`), `field` answering a body's clause; `cut` the
  lens's cut and `cut_as` the cut under a shape set; `places` each token's
  `Place` as `Places`, kept in a store that can spill and read by `get`:
  its row's number and its column's index, which
  `Place::row_text` and `Place::column_name` write out when read,
  `fold_pairs` what a listing shows of a unit,
  `shown` a value's listing text, `cell_at` and `rowid_at` the cell or rowid
  at a byte, `CellPlace` a cell token's place for `TypedPred::matches_at`,
  which `typed::TokenAt::Cell` carries.
  `TokenKind::Cell(Storage)` and `TokenKind::Rowid` are the kinds, named by
  the storage class and `rowid`, with codes past the instruction block.
- `sqlite`: a SQLite database read as a container. `is_sqlite`,
  `file_header` (page size, usable bytes, pages, encoding, freelist, WAL),
  `members` giving `sqlite_schema`, each table as its record stream with
  the rows recovered from free pages, freeblocks and unallocated tails,
  each index as references with every row's rank, and `sqlite_free`;
  `parse_create_table` and `parse_create_index` read the schema's
  statements into `TableDef`, `ColumnDef` and `IndexDef` (columns, declared
  types, keys, the rowid alias, `WITHOUT ROWID`, generated columns, the
  automatic indexes' columns). `archive::open` and
  `archive::may_be_container` take databases as containers.
- `Role` gains `Cell`, `Page`, `Subtree`, `Key`, `Deleted` and `Orphan`
  and `Role::is_rows` names the family; `UnitFold::Rows` holds a
  `rows::Fold`; `UnitField` gains `Rowid`, `Cells`, `Rows`, `Page`,
  `Pages`, `Depth`, `Free`, `Freeblocks`, `Fragmented`, `Entries` and
  `Named`, with `is_image` and `is_rows`. `UnitField::Named(String)` ranks
  a row by its index's name, so `ast::UnitField` and `ast::UnitClause`
  are not `Copy`, and `UnitField::name` and `units` take `&self`;
  `UnitPred::reads_image` and
  `reads_rows` say which family a body reads.
- `Atom::Unit(role, pred)` is a unit atom; `TypedPred::parse_unit` parses
  its body over `fields_of_unit`, `TypedPred::unit_only` is the bodiless
  one, `TypedPred::unit` names the role, `matches_unit` holds it of a
  unit's fold and bytes, `reads_image_fields` and `reads_rows_fields` say
  which family it reads; `Pattern::reads_rows` and `Atom::reads_rows` say a
  pattern reads a database member, and `Pattern::has_super` counts a unit
  atom.
- `typed::Field` gains `Column`, `Declared`, `Type`, `Origin`, `Rowid`,
  `Cells`, `Page`, `Rank`, `Rows`, `Pages`, `Depth`, `Free`, `Freeblocks`,
  `Fragmented`, `Deleted`, `Entries`, `Peak`, `Rms`, `Fit`, `Flatness`,
  `Activity`, `Current`, `Bytes`, `Calls`, `Branches` and `Frame`;
  `value_of_token` reads a cell's value, a text cell's from its place.
- `detect` names a member whose bytes are a record stream `rows`
  (`database/rows`, `Strength::Structure`) with the lens `rows`, and
  `sqlite_fields` reads a text encoding of 0 as UTF-8.
- `events`: TREX's event stream for a MIDI file and the events cut.
  `Class` is an event's class (`note_on`, `controller`, `tempo`, `lyric`
  and the rest; `ALL`, `name`, `parse`, `is_channel`, `is_meta`,
  `has_text`, `of_bytes`), `Division` the division of time (`Beat` ticks
  or `Smpte` frames and ticks; `nanos`), `Header` the stream's header
  (format, division, the track it holds alone, each track's `TrackInfo`,
  `spec_differs`, events), `Record` what a stream records of an event,
  `Writer` what the decoder fills and `Reader` what reads each event back
  as an `EventAt` with where its parts are and what it says (`channel`,
  `pitch`, `velocity`, `controller`, `value`, `tempo_us`,
  `time_signature`, `key_signature`, `smpte`, `payload`, `text_of`,
  `strikes`, `releases`, `value_of`; `parse` the whole stream, `event_at`
  one record); `EventsLayout` the layout a reading carries; `Fold` the
  folds of the measures, beats, chords and notes (`BarFold`, `BeatFold`,
  `ChordFold`, `NoteFold`), `field` answering a body's clause; `cut` the
  lens's cut and `cut_as` the cut under a shape set; `places` each token's
  track, tick and time as `Places`, kept in a store that can spill and
  read by `get`, `token_pairs` and `fold_pairs` what a listing
  shows beside an event and of a unit, as `Shown` values; `EventPlace` an
  event token's place for `TypedPred::matches_at`, which
  `typed::TokenAt::Event` carries; `note_name`,
  `key_name`, `bpm`, `magnitude`, `echo_keys`, `read_vlq` and
  `write_vlq`. `TokenKind::Event(Class)` is the kind, named by the class,
  with codes after the rowid.
- `midi`: a Standard MIDI File decoded. `is_midi` and `is_rmi`,
  `file_header`, `parse` into a `File` of `Track`s of `TrackEvent`s with
  what was found wrong in `faults`, `merged` into `Placed` events with
  both readings of time and the `Tempos` found, `streamed` into the event
  stream with each stretch's source bytes and the reading's fields,
  `members` as an `archive::Opened` of tracks, and `rmi_data` for the data
  chunk of an `RMID` file. `archive::open` takes a MIDI file and its RIFF
  wrapper as containers of tracks, and `archive::has_named_members` says
  what a member path can name where `may_be_container` says what a walk
  opens; `files::member_of` resolves a track by its number or its `name`
  field.
- `Role` gains `Measure`, `Beat`, `Chord` and `Note` and `Role::is_music`
  names the family; `UnitFold::Events` holds an `events::Fold`;
  `UnitField` gains `Number`, `Numerator`, `Denominator`, `Tempo`, `Bpm`,
  `Notes`, `Events`, `Ticks`, `Seconds`, `Low`, `High`, `Span`, `Pitch`,
  `Velocity`, `Duration`, `Channel`, `Track`, `Tick`, `Time` and
  `Measure`, with `is_music` and `is_time`; `UnitPred::reads_events`,
  `Atom::reads_events` and `Pattern::reads_events` say a pattern reads an
  event stream; `Pattern::reads_seconds` leaves a music unit's seconds to
  the tempo map rather than a sample rate.
- `typed::Field` gains `Pitch`, `Note`, `Velocity`, `Channel`,
  `Controller`, `Tempo`, `Bpm`, `Numerator`, `Denominator`, `Clocks`,
  `ThirtySeconds`, `Key`, `Sharps`, `Frames`, `Subframes`, `Track`,
  `Tick`, `Time`, `Delta`, `SpecTime`, `Number`, `Notes`, `Events`,
  `Ticks`, `Seconds`, `Low`, `High`, `Span`, `Duration` and `Measure`;
  `value_of_token` reads an event's value, a text event's from its place.
- `detect` names a MIDI file `midi` with the lens `midi`, a RIFF MIDI
  file `rmi` with the lens `rmi`, and an event stream `events`
  (`music/events`, `Strength::Structure`) with the lens `events`;
  `lens::LENSES` gains `midi`, `rmi` and `events`, and `Reading::events`
  reads the layout, a `lens::Layout::Events`; `echo::analyze_with` keys an
  event token by what it says through `events::echo_keys`.
- `paths`: the paths of a structured cut, held as a tree of steps.
  `Steps` keeps each node's parent and its own step; `push` adds a node
  one step below another, and `bare` one with its parent's path. A `Path`
  is one node of a shared `Steps`, written out root first when it is
  read, through `Display` or `text`, as `/catalog/book[2]/@id`, and two
  are equal when their steps are. Keeping a path costs a node number and
  writing it costs its depth, so a cut's places and folds hold no path
  text.
- `repeats`: a reading's records held as a grammar of what repeats, each
  part a decoder declares repeated one rule its uses refer to. A
  `Grammar` is built rule by rule with a `Builder`, each `Piece` a run of
  records or a use of an earlier rule with the shift its positions take
  there; `Grammar::flat` is the grammar of one rule whose body is its
  records, which `as_flat` gives as a slice. `len` counts the records it
  expands to, `walk` gives each in order with its index and the base its
  uses add up to, at any depth, `get` reads one by its index, and
  `fold_rules` folds the expansion once a rule; an expansion past 2^64
  records is refused as `Overflow`. `Grammar::flat` takes a `Vec` or a
  `spill::Store`, and `Grammar::is_spilled` says where the records are.
- `spill`: the records a reading holds, in memory or in a mapped file read
  in place. A `Store` is one structure's records, a slice either way; a
  spilled store's file, in `folder()` (`TREX_SPILL_DIR`, the system temp
  folder when it is unset, `SPILL_DIR`), has its disk reserved before a
  record is written and is removed when the last clone of the store is
  dropped or the process ends, and `Store::path` names it. `Bytes` are the
  bytes a reading reads, in memory or copied once into a spill file, a
  slice either way that every clone shares. `Placement`
  says where a cut makes each structure: `Measured`, in memory where it
  fits the physical memory available, every structure spilled where
  `TREX_SPILL` (`SPILL`) is `always` or the host has no memory probe; or
  `Spill`, into a given folder. `Token` and `SuperToken` are `repr(C)` and
  the enums and forms their kinds and roles hold `repr(u8)` and
  `repr(transparent)`, so a spilled record reads back as itself.
- `spectral::BlobRuns` gives the runs `high_entropy_runs` gives, a
  stretch at a time as they are asked for.
- `json`: a JSON text and a JSON Lines file read and cut. `parse` and
  `parse_lines` read bytes into a `Document`. `Document::node(k, input)`
  and `Document::nodes(input)` view each value in document order as a
  `Node`, where `input` is the bytes the document was read from. A node
  gives its `Kind`, its bytes, its container, the name it is under (`name`,
  `name_span`), its place among its container's values, a string's text
  (`text`), a container's values and different names (`len`, `keys`) and
  its record. A name and a string's text are read back from their
  literals, borrowed where a literal holds no escape. `Document::len`
  counts the values, and `Document::roots` gives each record's root. A line
  that is no JSON text is a node of `Kind::Text`, and `Document::bad(input)`
  gives each such line as a `BadLine`, with why, read again from the bytes.
  `Document::steps(input)` gives every value's JSON Pointer in one
  `paths::Steps`, value `k`'s at node `k + 1`;
  `unescape` reads a quoted literal's text; `layout` gives the
  `JsonLayout` detection names, and `lines_reading` the JSON Lines reading
  whose `template`, a `LinesTemplate` of `Key`s, holds; `Fold`
  is the fold of an object, an array, a member or a record
  (`ContainerFold`, `MemberFold`, `RecordFold`), `field` answering a
  body's clause; `cut`, `cut_lines` and `cut_as` are the cuts; `places`
  gives each token's `Place`, its path and its line, as `Places`, whose
  stores of nodes and lines can spill and whose `get` writes the path out,
  and `fold_pairs` what
  a listing shows of a unit. `TokenKind::Json(ValueKind)` is the kind of a
  name, a string, a boolean and a null, named `name`, `string`, `boolean`
  and `null`, with codes after the events'.
- `Role` gains `Member`, `Object`, `Array` and `Record`, and
  `Role::is_json` names the family; `UnitFold::Json` holds a `json::Fold`;
  `UnitField` and `typed::Field` gain `Keys` and `Line`;
  `lens::Layout::Json` and `Reading::json` carry the layout, and
  `lens::LENSES` gains `json` and `jsonl`; `Atom::reads_json` and
  `Pattern::reads_json` say a pattern reads a JSON text. A
  `supertoken::Layer`'s units may nest, and `SuperContext::holding` gives
  every unit around a token, a layer's innermost first.
- `csv`: a table of separated values read and cut. `parse` reads bytes
  at a separator into `Records`, whose `records` and `fields` are stores
  that can spill: a `Record` holds where its fields start among the
  table's and how many it has, and `Records::fields(&record)` gives them.
  A `Field` holds its bytes and whether it is quoted, and
  `Field::text(bytes)` reads its text back; `field_text` reads a field's
  text from its bytes alone. `header` decides whether the first row names
  the columns, with its `Header` evidence, making its stores where a
  `spill::Placement` says; `read_table` reads the `Table` detection names
  with its `TableLayout`, and `layout` gives that layout alone. All three
  return a `Result` whose error, a `spill::ReadError`, says what the
  system refused where a store could not be made, written or read, which
  `trex detect` shows as a note. `SEPARATORS`
  lists the separators tried, `cut`, `cut_tsv` and `cut_as` are the cuts
  and `places` gives each token's path and line as `json::Places`.
  `lens::Layout::Table` and
  `Reading::table` carry the layout, `Layout::is_structured` says a
  layout is a JSON text's or a table's, `lens::LENSES` gains `csv` and
  `tsv`, `typed::TokenAt::Field` is a field's place, and `json::literal`
  writes a text as a JSON string literal.
- `xml`: an XML document read and cut. `parse` reads bytes into a
  `Document` of its elements, attributes, texts, comments, processing
  instructions and entity references in document order, each reference
  kept as written and one inside an attribute's value right after its
  attribute, with the document's `Version`, encoding, standalone,
  declaration and doctype; `Document::kept` names the internal entities
  whose references it keeps, each with the bytes its text would take with
  every reference in it replaced, a `Replaced`, `Bytes(u128)` or
  `PastU128`; a document is refused naming the byte that breaks the
  grammar or a constraint.
  `Document::node(k, input)` and `Document::nodes(input)` view each node
  as a `Node`, where `input` is the bytes the document was read from, and
  `Document::len` counts them. A node's methods give its `kind`, `start`
  and `end`, its name and its end tag's name with their bytes (`name`,
  `name_span`, `close`, `close_span`), its `line`, `value_start` and
  `value_end`, its `parent`, `depth` and `namespace`, and whether the
  internal subset gives an attribute by default (`defaulted`). A node
  keeps its value as the stretches of bytes it was read from, not as a
  copy: `value` reads it back, as `Document::value(k, input)` does,
  borrowed where one stretch of those bytes, or of a default that the
  document keeps once, holds it unchanged, and `spans`
  gives, for each byte of the value, the bytes of the file it came from,
  as `Document::spans(k, input)` does. `Document::steps(input)` gives each
  node's XPath in one `paths::Steps`, node `k`'s at
  `Steps::path(&steps, k + 1)`, counted first and written to stores that
  can spill, each label kept once while the memory available has room;
  its error, a `spill::ReadError`, says what the system refused where a
  store could not be made, written or read.
  `layout` gives the `XmlLayout` detection names; `Fold` is the
  fold of an element, an attribute or a reference (`ElementFold`,
  `AttributeFold`, `ReferenceFold`), `field` answering a body's clause;
  `cut` and `cut_as` are the cuts; `places` gives each token's path as
  `json::Places`, `values` each head's value as `Values`, which keeps the
  document and what each token reads, and reads a value back from the
  bytes in `get(i, input)`, and `fold_pairs` what a listing shows of a
  unit. `json::ValueKind` gains `Comment`, `Endtag` and `Reference`, named
  `comment`, `endtag` and `reference`, `supertoken::Role` gains
  `Reference`, and an element's name token and its end tag's are each
  other's mate.
- `yaml`: a YAML stream read and cut. `events` gives the YAML test suite's
  event stream, each scalar's text read again from its bytes; `EventKind`
  and `Event` take the type of a scalar's value, `Built` unless it is
  named. `parse` gives a `Stream`. `Stream::node(k, input)` and
  `Stream::nodes(input)` read its nodes in stream order as views, where
  `input` is the bytes the stream was read from, and `Stream::len` counts
  them. A `Node` gives its `Kind`, its `Slot`, its bytes, its anchor, tag or
  alias, and a scalar's style and text. The stream keeps no copy of a
  scalar's text: `Node::text` reads it again from its bytes, borrowed where
  the bytes hold it as they are, and `Node::value` reads it again with the
  bytes each of its bytes came from. `Stream::documents`,
  `Stream::comments` and `Stream::markers` give the stream's `Document`s,
  comments and markers in order, and `Stream::key_text` a key's text.
  `Stream::steps` gives each node's JSON Pointer in one `paths::Steps`, node
  `k`'s path at node `k + 1`, counted first and written to stores that can
  spill. `detected` and `layout`
  give what detection names (`Shown`, `YamlLayout`); `Fold` is the fold of
  a mapping, a sequence, an entry or a document; `cut` and `cut_as` are the
  cuts; `places` gives each token's path as `json::Places`, `values` each
  head's value as `Values`, which keeps the stream and what each token
  reads, and reads a value back from the bytes in `get(i, input)`, and
  `fold_pairs` what a listing shows of a unit. The lens's decoder interface:
  `profile` folds the eight axes over the input's standard-cut tokens,
  `readings` gives its 20 readings (`READINGS`), `in_profile` weighs them
  against `RANGE`, the least and the greatest real YAML gives over the suite
  and the corpus; `extent` is how far a read gets, the end of the last whole
  document before a fault; `bits` is the code length of the decoded stream
  by `seam::ppm_byte_bits` at order 8. `parse`, `steps`, `extent` and
  `bits` say what the system refused, in a `spill::ReadError`, where a
  store could not be made, written or read. `json::ValueKind` gains `Anchor`,
  `Alias` and `Tag`, `lens::Layout::Yaml` and `Reading::yaml` carry the
  layout, `lens::LENSES` gains `yaml`, `UnitFold::Yaml` holds a
  `yaml::Fold`, and `typed::Field` gains `Tag` and `Anchor`. `Node::tail`,
  `Document::tail` and each YAML fold's `tail` give a block unit's tail,
  and `ast::UnitField` and `typed::Field` gain `Tail`, which
  `json::Fold::field` and `xml::Fold::field` answer with 0.
- `stl`, `ply`, `gltf` and `mesh`: the mesh files read and cut. `stl::read`,
  `ply::read`, `gltf::glb` and `gltf::document` read where each value is
  written, each value a `mesh::Written`; `stl::fields`, `ply::fields` and
  `gltf::fields` give what the lenses carry, `Gltf::version` and
  `Gltf::generator` the asset's, and `gltf::document_of` a GLB's document
  or a glTF 2.0 document's own; `stl::reads_as_binary` and `stl::may_open`
  say what detection and a member path test; `stl::members` and
  `gltf::members` give an STL's welds and a GLB's parts as
  `archive::Opened`, `Gltf::view_bytes` a buffer view's bytes and
  `Gltf::primitive_member` a primitive's member. `mesh::layout` gives a
  mesh file's or a mesh member's `MeshLayout`, its `Format`, `mesh::primitive`
  writes a mesh member's bytes and fields, `mesh::cut` and `mesh::cut_as`
  are the cut, and `mesh::Folds` and `mesh::Fold` read a unit's fields
  (`Fold::named`, `Fold::names`, `Fold::element`), `mesh::fold_pairs` what
  a listing shows. The lens's decoder interface: `mesh::profile` folds the
  eight axes over the bytes as `yaml::profile` does, `mesh::extent` is how
  far a read gets, with `gltf::extent` over a GLB's chunks, and `mesh::bits`
  is the code length of the meshes' positions and indices, each the
  cheaper of two readings by `seam::adaptive_byte_bits_arrays` at order 2.
  `token::TokenKind::Value` holds a value's `SampleForm`,
  `supertoken::Role` gains `Vertex`, `Face` and `Element` with
  `Role::is_mesh`, `UnitFold::Mesh` and `Folds::Mesh` hold the mesh folds,
  `ast::UnitField` and `typed::Field` gain `Property`, a field read by its
  name, `lens::Layout::Mesh` and `Reading::mesh` carry the layout,
  `lens::StepMap::is_identity` says a lens handed its bytes on as they are,
  and `detect::Category` gains `Model`.
- `dicom`: a DICOM file read and cut, and a folder's DICOM files read as
  series. `dicom::read` reads a file as PS3.10 and PS3.5 lay it out into a
  `Dicom`: its `Syntax`, its `Element`s in the order written, each with its
  tag, its VR, an implicit VR data set's from the PS3.6 registry
  (`dicom::entry`, an `Entry` of `src/dicom/dictionary.tsv`, which
  `tools/dicom_dictionary.py` writes from pydicom 3.0.2's table of it), its
  header's and its value's bytes and the sequence and item it is inside,
  and each sequence's `Item`s and encapsulated pixel data's fragments;
  `dicom::is_dicom` says bytes open as one, and `dicom::extent` how far a
  read gets, a `Fault` saying why and where it stopped. `Dicom::value`,
  `Dicom::find`, `Dicom::text`, `Dicom::numbers` and `Dicom::unsigned` read
  an element; `Dicom::pixels` gives the image pixel module as `Pixels`,
  `Dicom::frames` each frame decoded, native, RLE Lossless or JPEG through
  the `jpeg` reader, a frame of JPEG 2000 or another encapsulated syntax
  left as its fragments; where no offset table says and the fragments
  outnumber the frames, a frame ends at each fragment whose last ten bytes
  hold the JPEG end-of-image marker, pydicom's rule, read only where that
  makes exactly the frame count, else refused, the owner's choice over
  leaving such frames unread, built and measured on dcm-qa-jpg's dcmtk
  field maps, whose 60 and 58 fragments make 33 frames each that decode to
  pydicom's values; `Dicom::positions`, `Dicom::orientation`,
  `Dicom::spacing` and `Dicom::normal` read the geometry from the data set
  or an enhanced image's functional groups. `dicom::layout` gives a file's
  `DicomLayout`, `dicom::cut` and `dicom::cut_as` are the cut,
  `dicom::places` each token's path, `dicom::Folds`, `dicom::Fold` and
  `dicom::fold_pairs` a unit's fold, `dicom::tag_step` the step a tag is
  written as and `dicom::normalized_path` a pattern's path with its tag
  steps written so. `dicom::series` reads a folder's files as a `Folder` of
  `Series` and the files it refuses: files of one series instance UID, one
  series number and one grid, their orientations' cosines within 1e-4 and
  their pixel spacings within 0.001 mm, are one series, an enhanced
  image's frames apart by their own orientation, echo and pixel spacing
  where the data set writes them for no frame; its slices
  are ordered by position along the normal, positions within 0.001 mm one,
  then by time, then by echo, slices no file places each a position of
  their own, by echo and then by instance number, and a Siemens mosaic is
  unpacked into its tiles, placed as nibabel places them; a series holds
  its counts of positions, times and echoes, its grid, its `gaps` and
  `tilt`, its voxels in one buffer (`Series::voxels`) and what detection
  says of it (`Series::fields`). `lens::Layout::Dicom` and `Reading::dicom`
  carry the layout, and `supertoken::UnitFold::Dicom` and `Folds::Dicom`
  the folds.
- `encoding::declared` finds an XML declaration as Appendix F finds one
  and reads the text its encoding names (`declaration`, `read`), says what
  a declaration names against a byte order mark or the units
  (`against`), and gives detection's name for an encoding (`type_name`);
  `encoding::legacy` holds the decoders (`decode`), what a label claims
  (`claim`) and the reading the bytes bear out, with its evidence
  (`read_claimed`); `encoding::marked_extent` gives how far text behind a
  byte order mark decodes.
- `lens::Layout::Xml` and `Reading::xml` carry the layout,
  `Layout::is_structured` counts an XML document's, `lens::LENSES` gains
  `xml`, `UnitFold::Xml` holds an `xml::Fold`, `typed::Field` gains
  `Namespace`, `Defaulted` and `Replaced`, `ast::UnitField` gains
  `Replaced`, and `typed::TokenAt::Text` is a head's value, the text the
  document gives. `lens::Cutting::notes` and `Reading::notes` carry what a
  cut read past without reading or kept as written, `xml::Document::unread`
  and `xml::Unread` name the entities TREX does not read, and
  `Document::notes` names those and each internal entity the document
  keeps, with its length. `xml::summarize` gives what detection reads of a
  document, every internal entity's references replaced, summed and never
  built, a `Summary` of its root, namespace, version, encoding,
  standalone, depth, element count and the entities TREX does not read,
  with `Summary::notes`. `host::free_disk` gives the bytes free on the disk
  that holds a folder.
- `lens::Layout` is the layout of the stream a cut read, `Samples`,
  `Pixels`, `Instructions` or `Rows`, and `Reading::samples`,
  `Reading::pixels`, `Reading::instructions` and `Reading::rows` read it;
  `Cutting` and `Reading` carry `folds`, `layers` and `axes` beside the
  layout, hold their tokens as a `repeats::Grammar` and their supertokens
  as a `spill::Store`; `ast::AnchorKind`
  gains `RowStart` and `Edge(Cmp, u32)`, and
  `SuperRun` holds an `ast::UnitPred` of `UnitClause`s over `UnitField`s
  in `UnitUnit`s in place of a run length; `Pattern::reads_samples` and
  `Pattern::reads_pixels` say which stream a pattern reads;
  `typed::TokenAt` is a token's place for `TypedPred::matches_at`;
  `echo::analyze_keyed` builds the recurrence field from keys a caller
  gives; `profile::AxisCtx::pixel` carries the pixel axes to the magnitude
  profile.
- `lens::Op::Cut` takes the `spill::Placement` its structures are made by
  and says why where one cannot be made; `lens::Op::CutWith` is a cut that
  takes a `CutInput` of bytes, shapes, the reading's fields and the lens
  body's keys and may refuse;
  `lens::Cutting` is a struct of tokens, supertokens and the layout;
  `lens::Expr::Lens` carries the body's `Params`; `Lens::binary` and
  `Lens::takes_body` say what a lens is; `Reading::layout` and
  `Reading::binary` carry the cut's layout and whether it read binary
  bytes; `measured::pcm_layout` names the PCM layout of headerless bytes.
- `engine::scan_reading` and `engine::captures_reading` run a pattern
  over a reading's tokens, supertokens and layout; `typed::value_of_bytes`
  reads any token's value from its bytes; `TypedPred::matches_at` takes a
  sample's place for its channel and time clauses, `reads_place` and
  `reads_seconds` say whether it has one; `Pattern::reads_layout` and
  `Pattern::reads_seconds` say what a pattern needs of a stream;
  `ast::AnchorKind` gains `SuperRun(Role, RunPred)` and `FrameStart`, and
  `ast::RunPred` and `ast::RunLen` hold a run length's clauses;
  `samples::LevelUnit` and `samples::TimeUnit` are the units a sample
  clause is written in, and `typed::Decimal::is_negative` reads a sign.
- `lens::LENSES` holds `wav`, an unwrap lens over a WAV file's data
  chunk whose `Unwrapped::fields` carry the fmt chunk's layout;
  `detect::wav_data` finds the chunk for it.
- `sections::members` gives the sections of a Windows, ELF or Mach-O
  executable, or of each architecture of a universal binary, as an
  `archive::Opened`, and `sections::is_executable` says when a file's first
  bytes open one; `archive::open` and `archive::may_be_container` take
  executables as containers.
- `measured`: the statistics the measured detectors read, public so the
  measurement harness applies the same code: `Histogram` with its
  entropy, chi-square and share of foreign control bytes,
  `autocorrelation` by FFT over blocks across cores, `row_period`'s
  adaptive search, `pcm_readings` over every PCM layout, `log_reading`,
  `ModelCounts` and `score` for the byte models, `text_by_controls` with
  `foreign_control`, `TEXT_CONTROL_CEILING` and `TEXT_ENTROPY_FLOOR`, the
  rule detection reads text by, and `binary` and `text`, the detectors
  themselves; `text_over`, the log reading over a lex's tokens; and
  `log_entries`, `log_entries_over` and `LogEntries`, a log's entries where
  they run several lines, with the seam, the byte where the first entry
  opens, and `records`, the lines before the seam and then the entries;
  and `decoded_reads_as_text`, whether text a UTF-16 decode made reads as
  text, by `DECODED_ENTROPY_FLOOR` or by `fused_score` over the
  `text_readings` named in `TEXT_READINGS`, the fused reading whose table
  `examples/measure_utf16.rs --fit` writes, and `MARKED_TEXT_WEIGHED_FROM`,
  the code units below which a text behind a mark is not weighed.
  `Strength::Measured` ranks a measured type under a signature and over the
  structure.
- `scan_engine_entries`: a scan through an `Engine` and the input's log
  entries, read where the scan found a match or `always` says, over the
  default lex the scan read the input through where it read a whole one
  (the kind route's and the single-pass engine's significant parts, the
  set engine's tokens), else over one lex of their own. Like `scan_engine`
  it panics on an input longer than 4 GiB, past what a `Span` can address.
- `templates::Mining::mine_stream` mines the templates of a significant
  token stream, an `nfa::SigStream`, as `mine_records` mines a lex's.
- `report::LinesAround`: the lines a report shows around each match of one
  input, the context counted in the records that play the part of lines,
  with the record of the unit a side names, read once for the input.
- `host::caches` reads the host's L2 and last-level cache sizes once from
  the operating system; the row-period search sizes its blocks by them.
  `host::available_memory` reads, at each call, the bytes of physical
  memory the process can take without the host paging: `ullAvailPhys` on
  Windows, `MemAvailable` on Linux and Android, and the free and inactive
  pages on macOS and FreeBSD; `host::MEMORY_PROBE` says whether the
  platform has a probe. `host::reserve` reserves the disk a file is to
  take before a byte of it is written: `posix_fallocate` on Linux, Android
  and FreeBSD, `F_PREALLOCATE` on macOS, and a check of the free space
  where the file system takes no reservation.
- `lens::LENSES` holds `deflate`, an unwrap lens over a raw deflate stream.
- `bmp::decode` reads a BMP image into an `Image` of its pixels, rows top
  first at eight bits a channel, with a `Stretch` for each run of pixels
  saying which file bytes made it; `lens::LENSES` holds `bmp` over it.
- `archive`: `open` gives the members of a ZIP or tar archive, or of a
  gzip file holding one, as `Opened`, each `Member` its path, its bytes
  and the `fields` the container's header gives it, which
  `sections::members` fills for a section, and each member that cannot be
  read an error naming it; `zip`, `tar`, `is_zip`, `is_tar` and
  `may_be_container` are the pieces. A ZIP's members are inflated in
  parallel. `files::Source::Member` carries a member through a walk with
  its container, its path, its bytes, a `spill::Bytes` every clone of the
  source shares, and its `fields`; `Source::name` writes
  `container/path`, `read_source` gives the bytes, `read_bytes` gives them
  as a reading holds them, copied once into a spill file past the memory
  available, and `WalkOptions::no_open` keeps an archive one file.
- `files::Walk` hands over the inputs that some paths name, one at a time,
  as an iterator of `Result<Source, String>`. A container is opened when
  the walk reaches it, and its members are dropped before the next one is
  opened. The inputs come in the same order as `files::collect` gives.
  `Walk::new` plans the walk, and `errors_found` returns the errors met
  while finding the inputs; a container's own errors come among the
  inputs. `several` and `has_stdin` look ahead without handing anything
  over. `next_batch` returns what the walk hands over before it opens
  another container. `keeping` sets a filter that the walk applies to each
  input it reaches. `files::collect` holds all of a walk's inputs at once,
  with the errors met while finding them followed by each container's
  errors. `rule_scan::RuleScan::sarif_results` returns the SARIF result for
  each finding, and `sarif_of` builds the document from results gathered
  one input at a time.
- `inflate`: `inflate`, `gunzip` and `zlib` read a deflate stream back
  into the bytes it holds, made in a `spill::Buffer` (`Inflated::bytes`,
  `Gunzipped::bytes`), with `Inflated::symbols` recording each
  symbol's bytes made and bits taken, `Gunzipped::members` each member's
  name and spans, `crc32` and `adler32` the checks, and `InflateError` the
  byte and what is wrong there. Where the system refuses the memory for the
  bytes or their entries, the decode stops and its `InflateError` says so:
  `refused` holds the `spill::Refused`, and its words are what the system
  refused and the byte the reading had reached. Detection notes such a
  deflate stream as refused, not as bytes that are no stream. Asking the
  system for the memory this way moved no timing past its copy: over 28 gzip
  files against the build before, the small ones at 101 rounds and those of
  16 MB at 31, gunzip's medians ran at 0.886 to 1.088 of before where a
  second copy of the build before ran at 0.910 to 1.049. The other
  decoders give their bytes the same way, in an `Inflated`. A `Buffer`
  reads as a slice and is written in place as one; `into_vec` gives the
  bytes as a vector, the vector itself where they were made in one, and
  `spill::Bytes` takes them with no copy. The decoder reads its bits
  through a 64-bit buffer, decodes a code of ten bits or fewer by one table
  lookup, copies a match in runs and takes the CRC-32 eight bytes a step:
  450 MB/s of output on a 56 MB gzip of this crate's source, against the
  system zlib's 466 on the same machine. `lens::StepMap::bytes_read` says
  how many bytes a lens read.
- `lexer::lex_as::<P>` lexes under a profile. `lexer::Standard` is the
  cut patterns read, the one `lexer::lex` makes. `lexer::Compress` is the
  cut a compressor codes against: path commands apart from their numbers,
  signed numbers and numbers opening with a point whole, words ended by a
  digit, quotes as punctuation, the typed recognizers off except hex
  colors, and a high-entropy run cut down to the base64 payload inside
  it. `supertoken::supertokens_as::<P>` cuts supertokens under a profile;
  under `Compress` a tag's `<` and `>` divide units and each path command
  starts one.
- `planar` reads a displacement in a drawing: its representative under
  the square's reflection group, which is its size and slant, and the
  octant it faces, with `apply` to carry the representative back, `wall`,
  a heading among sixteen sectors, `turn` and `size`.
- `raster` reads trex's axes over pixels: a sample's neighborhood among
  the pixels before it (`Around`), eight predictors, magnitude, flow
  through `planar`'s octants, shape, seam, observation, stress, a leaky
  integral for spectral, echo, a sample's role, and `Fold`, a row's
  readings combined so rows merge into bands.
- `lens` reads an input through a lens expression: lens names combined
  with the pattern algebra, a space chaining one lens to the next, `|`,
  `||` and `|>` choosing, `?`, `+` and `*` repeating. The lenses are
  `standard` and `compress`, which cut bytes into tokens, `text` and
  `base64`, which unwrap bytes into the bytes they hold, a base64
  payload's line breaks aside, and `detect`, which applies the unwrap
  lenses detection names; `Reading::detected` lists the lenses it
  applied. `lens::parse`
  reads an expression and `lens::read` and `lens::read_with` read an
  input through it, the second under declared shapes, their error, a
  `spill::ReadError`, naming each lens's reason where it cannot read,
  which the function an `Op::Unwrap` holds returns as its `Err`, and
  carrying the first thing the system refused a way through, in the
  expression's order; `lens::read_bytes`
  reads bytes already held as a `spill::Bytes`, which the reading shares
  with every way through the expression rather than copying them, and
  `Reading::bytes` is a `spill::Bytes`.
  `lexer::lex_with_shapes_as::<P>` lexes under a profile and declared
  shapes.
- `detect::detect` reports what an input is as a `Detection`: its
  `DetectedType`s, strongest first by `Strength`, each with its
  `category`, a `detect::Category`, the `fields` its header gives, each a
  `detect::Field` that `Field::shown` writes as a detect line does, its
  evidence, the lens that reads it and the detection of what that lens
  unwraps; and its `regions`, which partition the input, each
  `DetectedRegion` holding the regions found inside it in its own
  `regions`. `Detection::lines` and `Detection::json` write it as
  `trex detect` does. A base64 run whose bytes are of no type, a key
  or a hash, is base64 where nothing explains it better than random
  base64: not its own byte differences, not the typography of the rest of
  the input, not the rest's n-gram model. `detect::unwrap_lens` names the
  unwrap lens detection names for a whole input, the one the `detect`
  lens applies, without reading the regions inside it.
- `ShapeSet::declare_lens` declares a lens, `lenses` gives the declared
  ones as `DeclaredLens`es, each with its expression as written and the
  file declaring it, `lens_of` one's expression, `lens_tests` the
  `test lens` lines as `LensTest`s,
  and `test_lines` every test line, an atom's or a lens's, as a
  `TestLine` in declaration order. `lens::parse_with` reads an expression
  that names a lens a `ShapeSet` declares, and `custom::test_text` writes
  bytes as a test text writes them.
- `lens::kind` reads an expression's `Kind`, `Cut`, `Unwrap` or `Mixed`,
  from the expression alone, a `DeclaredLens` holding its own; and
  `lens::listing` gives every lens an expression can name as `Listed`
  rows of name, kind, `Origin` and what. `Declarations::add_lens`
  declares a lens by name, replacing one of the same name where asked.
- `Reading::source_span(start, end)` maps a span of a reading's bytes
  back to the bytes of its input, through the `StepMap` each unwrap lens
  returns beside the bytes it made. An unwrap lens returns a
  `lens::Unwrapped` of its `bytes`, a `spill::Bytes`, that `map`, and the
  `fields` the header it opened says of the bytes, and `Reading::fields`
  holds every unwrap lens's fields in the order they applied.
- `supertoken::TokenCounter` counts the significant tokens each unit of a
  layer holds, in one walk over a reading's tokens. `TokenCounter::new`
  takes the tokens once, `counts(units, place)` gives one layer's counts
  as `UnitCounts`, and `UnitCounts::count(k)` gives unit `k`'s count.
  Units that nest are counted before the first count is read, into a
  store that `place` puts in memory or in the spill folder.
- `supertoken::Folds`, the folds of a partition or of a layer, with
  `len`, `get` and `iter`: `lens::Cutting::folds`, `lens::Reading::folds`
  and `Layer::folds` are `Folds`, and `Layer::units` is a
  `spill::Store<SuperToken>`, so a cut's folds and its layers' units can
  spill. `Layer::new` takes the layer's name as anything that becomes a
  `Cow<'static, str>`, so a layer can be named for any depth of a page
  tree. Each cut's records are kept in its own `Folds`: `events::Folds`,
  `rows::Folds`, `json::Folds` (the CSV and TSV cuts' too), `xml::Folds`
  and `yaml::Folds`. `Folds::get(k, bytes)` gives unit `k`'s fold as a
  `UnitFold` that borrows the fold and reads its texts from `bytes`, the
  reading's bytes, so a structured cut's fold has a lifetime: a name, a
  tag, an anchor or a namespace is a `&str`, a path a `paths::PathRef`,
  an element's defaulted names an `xml::Defaulted`, and a row's ranks a
  `&[u32]`. A text a fold names is a `supertoken::Text`: a span of the
  reading's bytes where they spell the text byte for byte, else a span of
  the cut's text table, a `supertoken::Texts`, which keeps each different
  text once.
- `paths::PathRef`, a path borrowed from the steps it is in
  (`Steps::path_ref`, `Path::borrowed`), written out when it is read as a
  `Path` is.
- `spill::Store` and `spill::Bytes` implement `Default`, and every clone
  of a `Store` shares its records. A `Store` implements `PartialEq` and
  `Eq` when its records do: two stores are equal when they hold equal
  records, in memory or spilled.
- `isa::Extras` and `isa::extras`, the extensions no rung includes that a
  SIMD body may use (`pclmulqdq`, `vpclmulqdq`, `avx512vnni`, `gfni` and
  `avx512vbmi2` on x86-64; `crc`, `pmull` and `dotprod` on arm64), each as
  the CPU reports it, cleared below the lowest rung it runs on and under
  `TREX_CPU_EXTRAS`. `Tier::from_name` reads a rung's name back, and
  `Tier::of_this_arch` lists the rungs the build's architecture has. `Tier`
  implements `Hash`.
- `measured::lag_autocorrelation(bytes, block, max_lag)`, the blocked
  autocorrelation of bytes at a few lags computed directly from their exact
  integer sums, one rounding at the end of each block's sums; the pixel
  reading's lags one to four come from it.
- `lattice`, the readings kept of an input. A reading is what TREX works
  out about an input, such as its lexed tokens. `Input` holds an input's
  bytes and its `Lattice` of kept readings. `Input::read` opens a `Read` for
  one operation. A `Read` gives each byte cut on its own (`feeds`,
  `first_nul`, `present` and `utf8`), each made only when asked for, and
  `cuts` for all four, made in one pass where two or more are missing. It
  also gives the trigram `sketch`, the token readings `line_tokens` and
  `scan_tokens`, the word reading `words`, and the lex a scan kept,
  `kept_parts` and `kept_tokens`. `Lattice::keep_cuts`, `keep_feeds`,
  `keep_sketch`, `keep_line_tokens`, `keep_scan_tokens` and `keep_words` keep
  readings made elsewhere, and `Lattice::kept` reads
  what is kept with no bytes in hand. `Lattice::keeps` says which readings a
  lattice keeps, a yes or no for each in a `Keeps`, and does not count as a
  read, so a program holding many lattices can look at them all without
  changing which gives way first. `trex::scan_in(&pattern,
  x)` finds the matches `trex::scan` finds, in `x`, which is bytes or an
  `Input`, through the sealed trait `lattice::AsInput`. Through an `Input`, a
  scan reads the lex the lattice keeps instead of lexing the whole input
  again. A scan that lexes the whole input keeps the lex it makes. Timed over
  1 to 16 MB of prose, code, logs, data and wiki text
  (`examples/what_a_kept_lex_saves.rs`), a scan of an input whose lex was
  kept ran 3.0 times as fast as a scan of its bytes for a run of kinds such
  as `\W \N` (the geometric mean of 55 cases), 1.42 times for the
  single-pass engine and 1.23 times for the set engine. Through an `Input`
  whose lattice keeps its lex, the routes that lex the windows around a
  literal run only where their search of the bytes would cost less than
  walking the kept lex. Timed over the same corpora with ten literals from
  rare to very common, the scans through an `Input` took 157 ms in all
  instead of 529.
  `lattice::set_memory(Memory::Bytes(n))` or `Memory::Share(n)` sets the
  memory limit, in place of `TREX_LATTICE_MEMORY`. `lattice::memory()` gives
  the limit, and `lattice::kept()` gives the bytes kept now.
  `lexer::Significant` implements `Clone`.
- The lattice keeps the readings the axes and detection take of a span, each
  made on its first need and kept within the memory limit.
  `lattice::ByteCounts` is how many of each byte value a span holds, with
  its `entropy()` and `text_by_controls()` as detection reads them, and
  `lattice::LineEnds` is how its lines end, with `lines()` and `ending()`.
  `Read::byte_counts()` and `Read::line_ends()` keep one of each for every
  2 KB chunk, read across the cores, and a span of any bytes reads from a
  few of them. Each axis's profile of a chunk is the fold of the profiles
  of the significant tokens that start in it, each read against the field
  the axis builds over the whole input: `Read::magnitude_profiles()`,
  `stress_profiles()`, `spectral_profiles()`, `echo_profiles()`,
  `observation_profiles()`, `seam_profiles()` and `flow_profiles()`. Every
  member of a profile joins exactly, the sums among them, so a run of chunks
  reads the same in any grouping. `Read::tokens()` is the input's lex, made
  across the cores on the first ask. `Pyramid::run(lo, hi)` joins whole
  chunks from the kept readings alone. `KeptReadings` reads each of these
  where it is kept. The magnitude, stress, spectral, echo, observation, seam
  and flow profiles implement `lattice::Monoid`.
- `kind_route::KindRuns`, the runs of a significant kind stream, each stretch
  of tokens of one kind in a row one run: `KindRuns::of(parts)` makes them from
  the lexer's parts across the cores, and `KindRuns::if_long_enough(parts)` makes
  them only where the stream averages at least three tokens for every two runs.
  `kind_route::open_run` reads the open run a pattern is, and
  `kind_route::scan_open_run` and `scan_open_run_tokens` find its matches over the
  runs or a token at a time. `lattice::Read::kind_runs(parts)` gives the runs of
  the input's lex where they are long enough, made on first need and kept, and
  `KeptReadings::kind_runs()` reads them with no bytes in hand. `Keeps` has
  `kind_runs`.
- `exact::ExactSum` and `exact::FixedSum<PLACES>` are sums of `f32` values
  held in integers, the same in any order the values are added in: `of`,
  `add`, `join`, and `value`, the sum as the nearest `f64`. `ExactSum` holds
  every `f32` without rounding; `FixedSum` holds each rounded once to
  `PLACES` binary places, and cost 1.5 to 5.2 ns a value against 2.0 to 6.0
  for `ExactSum` and 0.6 to 0.8 for an `f32` sum, over ten files of five
  kinds of text (`examples/what_the_axes_and_detect_spend.rs --sums`).
  `profile::UnitSum`, at
  `UNIT_PLACES` (96), holds the readings from 0 to 1, and `profile::SeamSum`,
  at `SEAM_PLACES` (88), seam's bits. `SpectralField::entropy_and_period`
  reads a span's mean entropy and strongest period without pooling the
  bands.
- `Read::observation_field()`, `shape_field()`, `magnitude_field()`,
  `stress_field()`, `flow_field()`, `seam_field()` and `spectral_field()` keep
  an axis's whole field, the one the module's `analyze` reads, bit for bit, on
  the first ask. All but the spectral field are built across the cores. Timed
  against the path the commands take, the lexer's walk and the axis's walk,
  with the arms taking turns in one process
  (`examples/what_a_field_across_the_cores_saves.rs`), the fields with their
  lex took at 16 MB: seam 0.09 to 0.16, observation 0.10 to 0.15, shape 0.17
  to 0.18, flow 0.48 to 0.54 of a walk that reads its signal directly,
  magnitude 0.25 to 0.45 and stress 0.28 to 0.54. Over a lex already made, the
  magnitude field read across the cores took 0.25 of its walk at 16 MB and the
  stress field 0.54 to 0.64. A short input is read in one walk, which is as
  fast there: under 16 KB of bytes for observation and 64 KB for seam, 4096
  tokens for shape, 16,384 for magnitude and flow, and 262,144 for stress.
  `Read::significant_tokens()` is the significant tokens the shape,
  magnitude, stress and flow fields are read from, behind an `Arc` a caller
  can keep past the read, kept once for the four where they fit the memory
  limit, and `Keeps` has `significant_tokens`. The four fields keep no copy
  of the tokens' spans, so their queries by byte offset take these tokens.
- `lattice::whole_lex(input)` lexes bytes across the cores into the `Vec<Token>`
  `lexer::lex` returns, token for token, and `lattice::significant_lex(input)`
  gives its significant tokens, the ones the shape, magnitude, stress and flow
  fields of the bytes are read from.
- `magnitude::analyze_in`, `stress::analyze_in`, `flow::analyze_in`,
  `shape::analyze_in`, `observation::analyze_in`, `seam::analyze_in` and
  `spectral::analyze_in` take bytes or an `Input` with the settings and hand back
  an `Arc` of the field `analyze_with` reads, bit for bit. Through an `Input` under
  the default settings it is the field the lattice keeps, the same one at each ask;
  otherwise it is made for the call. No copy is made, and a caller can hold the field
  past the input. A field the memory limit drops stops counting against the limit,
  and a caller still holding it keeps its memory until letting go. The settings
  types take `PartialEq`, and `Read`'s and `KeptReadings`' fields are `Arc`s.
- `context::WindowReading`, with `profile::MagnitudeReading`, `SpectralReading`,
  `ObservationReading`, `SeamReading` and `FlowReading`, a profile's readings
  finished by its `finish()`. `exact::ExactSum::of_square`, `add_square` and
  `variance_of`.
- `shape::analyze_across_cores`, `magnitude::analyze_across_cores`,
  `stress::analyze_across_cores` and `flow::analyze_across_cores`, each with an
  `analyze_across_cores_with` that takes the settings, read a field in runs
  across the cores over tokens the caller holds.
  `observation::analyze_across_cores` and `seam::analyze_across_cores`, with
  their `_with` forms, take the bytes; seam's reads in one walk under a context
  of more than three bytes or with `vigilance` set, whose merging takes the
  contexts in the order they were first seen. `context::analyze` and
  `context::Contexts::read` build their fields through these.
- `flow::signal_values` reads a token's magnitude or depth directly in place
  of building the whole field of that axis, so `flow::analyze` takes 0.6 of its
  time at 1 and 16 MB.
- `detect::detect_in(input)` takes bytes or an `Input` and reads the same
  detection. Through an `Input` it keeps the spectral field and the lex in the
  lattice, and reads whether a span of 64 KB or more is text, with its lines and
  entropy, from the lattice's pyramids. At 1 and 4 MB a first read took 0.95 to
  1.03 of `detect`'s time and a second read of the same input 0.47 to 0.85,
  with the arms taking turns in one process. `trex detect` reads through it.
- `lattice::Restarts`, where the lexer can start in each 2 KB chunk of an
  input, kept in the lattice like its other readings. A restart point is the
  first significant byte after a newline outside every quoted string, or, in a
  stretch with no newline, the end of a whitespace run that no token reads
  across. These are the points `parallel_lex::safe_boundaries` cuts at. Lexed
  from one restart point to the next, or to the end, the bytes give the tokens
  a lex of the whole input gives there. `Read::restarts` makes the reading
  across the cores on first need, and `Lattice::kept().restarts()` reads it
  with no bytes in hand. It takes two bytes a chunk.
- `scan_in` through an `Input` scans by chunks. It asks the readings its
  lattice keeps which 2 KB chunks can hold something every match needs: a
  token of a kind, a token's text, or a literal's bytes. Where those readings
  show that no chunk can, the scan matches nothing and reads no more. Otherwise,
  with readings kept, it reads only the regions around the chunks that can, ahead
  of the search of the whole input for what the pattern requires, where fixed
  prices measured on one host say that costs less than the search; after the
  routes that lex nothing it asks again, out of the kept lex or lexed from restart
  points, across the cores, priced against the route it would take. With a lex kept
  and no token reading, a costly scan first
  makes the token reading out of the kept lex. The matches are always those of
  `scan` over the bytes, and like `scan` it panics on an input longer than
  4 GiB. Timed over prose, code, logs, data and wiki text at 1,
  4 and 16 MB with 14 patterns (`examples/what_the_chunk_route_saves.rs`),
  the scans through an `Input` took 185 ms in all instead of 1,153 with the lex
  kept, 441 instead of 1,893 with only the readings kept, and 1,947 instead of
  2,134 on a first scan. `Read::kept_present` and `Read::kept_scan_tokens` give
  those readings where kept and make none, and `Pyramid::first_chunk_where`
  finds the first chunk a question admits, reading the pyramid from the top.
  `lattice::tokens::scan_reading` leaves whitespace out, which no pattern needs.
- `lattice::words` reads which of `grep -w`'s word runs start in each chunk of
  an input: a `WordPresence` for each chunk, a Bloom filter of the runs of
  letters, digits and `_` of any script but the enclosed letters that start in
  it, each read whole however far past the chunk it goes and kept under simple
  case folding as a token's text is. `reading_of_chunk` makes one chunk's
  reading and `words_reading` the whole input's across the cores, `word_runs`
  gives a text's runs, and `word_hash` the hash a word is kept under where
  every character of it is a word character, so a match of it under `-w` is a
  whole run. `WordPresence::may_have_run` and `may_have_any` test a reading
  for words by their hashes.
- `lattice::Input::from_file(path)` opens and maps a file. `Input` can now own
  a mapped file as well as borrow bytes, so `Input::bytes` and `Read::bytes`
  give bytes tied to the input they were asked of. A file rewritten while it
  is mapped is the caller's to avoid, as with any map.
- `route_table::SKETCH_FROM`, 8 MiB, the size from which a resident sketches a
  file it searches and keeps it, is the library's, and the binary reads it
  there.
- `lattice::ContentKey`, the key of an input's bytes: each 2 KB chunk's 128-bit
  XXH3 is a digit of two polynomials modulo 2^61 - 1, the bytes past the last
  whole chunk one more, and the length goes beside them, so equal bytes give
  equal keys and a changed byte another. `ContentKey::of` makes it across the
  cores, and `ByteCuts::with_key` makes it with the byte cuts in one pass, at
  1.12 to 1.28 times the cuts alone over 16 MB
  (`examples/what_a_content_key_costs.rs`). The cuts of an input from no file
  make its key with them, kept like the input's other readings
  (`Read::content_key`, `KeptReadings::content_key`, `Keeps::content_key`,
  `Lattice::keep_key`). A scan through an input from no file goes by the route a
  resident timed for a file that held the same bytes, found by the key, which is
  made only where the table holds an entry of the input's length for the
  pattern; the resident keeps each held file's key with its times.
  `Input::with_checked(bytes, lattice)` checks a lattice against the bytes by
  their key, and drops what it keeps of other bytes, or keeps with no key to say
  whose it is, before anything reads it. The check is made when a reading is
  first read or kept through the input, so an operation that reads none makes
  no key. `ContentKey::of_here` makes the key on the calling thread, as
  `Input::with_checked` does below 8 MB, the cores making it from there. A
  build without AVX-512 hashes each chunk with twox-hash's XXH3, which picks
  AVX2 at run time: one core keys about 40 GB/s, where the hash it replaces
  keyed 22 GB/s, and the cores 37 to 82 GB/s.
- A scan of plain bytes, `scan` and what reaches it, keeps the lex it makes for
  the next scan over the same buffer (`lattice::plain`). A buffer not seen
  before is noted by its address and length, which costs nothing measurable.
  The second scan at that address and length keeps the whole lex it makes,
  where its route makes one, with the key of the bytes. Every scan after makes
  the key of the bytes now and, where it matches, reads the kept lex as a scan
  through an `Input` does; where it does not match, the buffer changed since,
  and what was kept of the old bytes is dropped first. A scan under 2 KB, a raw
  search and a scan whose route lexes nothing go as before. Measured over 1 and
  16 MB of prose, code, wiki text, logs and data
  (`examples/what_a_plain_cache_saves.rs`): a scan that reads a kept lex takes
  0.14 to 0.51 of one that lexes it, keeping a lex costs 1.15 to 1.93 times a
  scan when it happens, which is why the first scan over a buffer only notes
  it, and a scan whose route lexes nothing is unchanged. The cache notes 64
  buffers at most, and what it keeps counts against the memory limit like
  every input's readings.
- `lens::read_in(x, &expr, &shapes, &fields)` reads `x`, bytes or an `Input`,
  through a lens expression as `lens::read_member` does, and through an
  `Input` hands back the reading its lattice keeps: the whole reading, its
  decoded bytes, tokens and supertokens, kept on the first ask for that
  expression, those shapes and those fields, within the memory limit, so a
  later read through the same lens over the same input costs an `Arc` clone
  where the read cost 15 ms for a 530 KB JSON, 253 ms for a 2.3 MB XML, 440 ms
  for 16 MB of prose out of gzip and 926 ms for a 7.7 MB JPEG's pixels
  (`examples/what_a_kept_lens_reading_saves.rs`). A reading holds 2 to 16
  times its source, 16 bytes a token most of it, and counts at what it holds
  in memory. `Read::lens_reading` makes or reads it, `KeptReadings::lens_reading`
  reads it with no bytes in hand, `Keeps::lens_readings` counts them, and
  `lattice::lenses::size_of` gives a reading's size.
- The build script runs again only when one of the library's own files
  changes, so an edit to the command alone compiles only the command (42 s in
  a `--release` build on Windows 11 Pro on an AMD Ryzen 9 7900X, where the
  library takes 176 s), and it bakes a CUDA kernel again only when the
  kernel, `nvcc` or the flags change: a run with the kernels unchanged takes
  137 to 163 ms, where baking them took 3.7 to 8.2 s.
- `window::window_in(x, select, unit)` reads a window of lines through an
  `Input`'s lattice, or from bytes as `window_of` does. The line feeds of each
  chunk say which chunk holds the line a window starts or ends at and how many
  lines come before it, and the UTF-16 code units of each chunk say how many of
  those come before it, so only the chunks at the window's two ends are read.
  Both readings are made on first need and kept (`Read::utf16_units`,
  `lattice::Utf16Units`). Timed over 1 to 16 MB of prose, code, data and wiki
  text (`examples/what_the_line_commands_save.rs`), a numbered tail or a range
  in the middle of a held input took microseconds where reading the file from
  disk took 0.1 to 7.5 ms. `lattice::Lines` places a byte by line and column
  from the kept line feeds.
- `aggregate::Table::tally_in(x, matches, key)` counts a count-by's matches, from
  24,000 of them, in runs across the cores, two runs a core and at least 256
  matches a run, and joins the runs' tables in order (`Table::join`,
  `typed::Collected::append`); under 1,000 it counts them in order. Between those
  it takes whichever way has been faster on this host at about that many matches,
  from times stored between runs: a size not yet timed here is counted both ways,
  one after the other. The table is the same whichever way it is counted. `key` is
  given each match's place in `matches` and the match, and may run twice for a
  match. Over prose and code at 16 MB and wiki text at 4 MB, 24 threads of an AMD
  Ryzen 9 7900X took 125.7 ns a match in order and 0.20 ms and 49.7 ns a match in
  runs, which meet at 2,639 matches; 16 threads of an AMD Ryzen 7 5700G in a
  virtual machine took 146.3 ns, and 1.09 ms and 75.4 ns, which meet at 15,310.
- `orbit::CaseFold` is a width of the case group: `Ascii`, `Simple`, `Full`
  or `Lower`, as `case/ascii`, `case`, `case/full` and `case/lower` name
  them. `bytepat::ByteFold` is the fold in force in a byte-pattern,
  `Simple` under `(?i)` and `Ascii` under `(?ia)`, and `BytePat::BackRef`'s
  `fold` holds the one in force at the reference, `None` where none is.
- `ShapeSet::kind_str(kind)`: the name `kind_name` gives a token kind,
  borrowed from the set, the shipped library or the kind itself, with no
  string made.
- `Match::capture(i)` and `Match::capture_named(name)` tell a register that
  took no part in a match from one that matched nothing: each gives the
  register's span as a `WideSpan`, an empty one where it matched nothing,
  and `None` where it took no part or `i` or `name` names no register, as
  the regex crate's `Captures::get` does. The byte pattern `(a)|(b)` over
  `b` gives `None` for its first group and `(a*)b` over `b` an empty span
  for its one. The calls that were there, `captures`, `group`,
  `group_span`, `group_at` and `extract`, read both as an empty span or
  empty bytes, as before, and say to ask these two.
- `route_table::ScanRoute::Raw`: a raw search by the raw search alone, where
  the fixed order reads it by the split's column first, a whole word under
  `(?i)` or one of several whole words of ASCII. `engine::scan_by_route` gives
  `None` for it for any other search, where it would run the fixed order's own
  route again.
- `timeline` holds exact time. A `Tick` is a fraction of a second in
  lowest terms, an `Exact` a whole number of ticks, and a `Timed` stream
  its units' spans in its tick. `cues`, `stamps`, `silences`,
  `mp4_samples` and `matroska_frames` read a cue file, a log, a WAV's
  silent runs and an MP4's or a Matroska file's track. `line_up` places
  two inputs on one line by the layered rule, `join_keys` keys two
  streams on the narrowest form that holds their times, and
  `measured_offset` finds the offset that lines cues up with the times
  their audio is not silent, a reading that moves nothing until it is
  given as an offset. A time assertion is a `TimeLook` holding the
  `TimeStream` it names, whose `offset` is an `Offset::By` a duration or
  an `Offset::At` an instant; `parser::parse_with_inputs` supplies a
  stream's bytes under its name. `ast::Look` holds the assertion and
  derives `Clone` and no longer `Copy`, and `Look::satisfied_by_absence`
  takes `&self`.
- `fp128` is IEEE binary128 in portable Rust, with no unsafe code:
  conversion from an integer with one rounding, multiplication and
  division with one rounding each, and `cmp::sort_key`, a `u128` that
  orders as the numbers do. A time assertion's binary128 key, made from
  a time's exact fraction of a second, costs 19.2 ns over 35,722 corpus
  ticks on one host.
- `trace::Quiet`: while one lives, the thread that made it prints no trace
  lines, its rungs still kept where a caller keeps them, for a caller that
  makes many calls inside one of its own and names its route once.
- `WideSpan`: a match's or a register's span with `usize` offsets, as the
  accessors of a match give it, with the methods a `Span` has and
  `From<Span>`.

#### Changed

- The crate needs Rust 1.98 and takes Flynnel 0.7.1 and subetha-cxc 0.7.0
  from crates.io, where 0.3.0 needed Rust 1.96 and took Flynnel 0.6 and
  subetha-cxc 0.5.1. Flynnel's calibration table, which every build took,
  is the `calibration` feature's now, so a build with `default-features =
  false` keeps no table.
- The `text` lens decodes UTF-16 as the lattice reads it, across the cores, and
  keeps its map back to the input a chunk at a time: how much text each chunk
  made, how much each run of 64 code units inside it made, and a code a unit
  saying what the unit made, so a span is placed by two searches and a walk of at
  most 64 units (`encoding::utf16`). Over 24 MB of UTF-16 prose the map holds
  6.5 MB where the list of stretches of equal units held 74 MB, and the lens read
  the input in 67 ms where it read it in 711, behind a byte order mark in 57 where
  it read it in 591 (`examples/what_a_split_text_lens_saves.rs`, 9 rounds, 24
  threads). `Reading::maps_size()` counts the bytes a reading's maps hold,
  `StepMap::size()` one map's, and `lattice::lenses::size_of` counts them in a
  kept lens reading's size.
- A lens's cut makes its tokens with the parallel lexer, across the cores, where
  its profile's tokens are the standard ones, no shape is declared and the tokens
  are sure to fit in memory, and its supertokens in one pass where they are sure
  to fit; each counted the structure in one pass and wrote it in a second, both
  on one thread. The `standard` lens over the 16 MB of text took 37 ms where it
  took 425, and the cut alone 29 where the serial cut took 181.
- The `csv`, `tsv`, `json` and `jsonl` lenses lex each cell or string once:
  every field's text, or every string's and every line that is no JSON text,
  is lexed in runs across the cores into one token store (`lexer::TextTokens`)
  that the table detection reads for its column kinds and header votes and
  the cut reads for its tokens and text groupings. The table detection lexed
  every cell twice and the cut four times (a count pass and a write pass,
  each lexing to count and then to write), and the table's column labels were
  made once a row. Over a 451 KB table of 2,001 rows and 20,010 cells on 24
  threads, the `csv` lens took 27 ms where it took 54 (detection 17 where it
  took 30, the cut 10 where it took 24); over 709 KB of JSON Lines holding
  20,000 strings, the `jsonl` cut took 17 ms where it took 30. A JSON text of
  numbers alone makes no string store, and reads as it did. A cut of 64 texts
  or fewer, such as one JSON line, lexes them on the calling thread, so it
  starts no worker pool and Flynnel's calibration says nothing.
- `measured::fft` gives the same bits as before on every instruction-set
  rung, its twiddles and bit-reversal swaps planned once for each size and
  direction and its butterflies on the widest vectors the rung allows.
  Timed in one process on a Ryzen 9 7900X, the form before beside it and a
  copy of that form as the control, 18 rounds: the bit reversal and the
  first three stages in one pass take 0.500, 0.332 and 0.338 of the time
  they took at x86-64-v4 for blocks of 4,096, 65,536 and 131,072 bytes (the
  control 0.996, 0.984 and 0.991), 0.536, 0.335 and 0.361 at x86-64-v3
  (1.055, 0.991 and 1.010) and 0.647, 0.629 and 0.442 at x86-64 (1.019,
  1.077 and 1.011). The packed transform's split loop takes 0.800, 0.943
  and 0.782 at x86-64-v4 (1.017, 0.979 and 0.905).
- `measured::autocorrelation` transforms each block's real values packed
  two a point, half the transform's length, adds the blocks' power spectra
  bin by bin and turns them back with one inverse transform a call, and
  `measured::correlation_at` divides exact integer sums once, so both round
  differently in their last bits: `correlation_at` is now the correctly
  rounded ratio. Timed as the transform is, a call's fold and inverse take
  0.428, 0.434 and 0.450 of the time they took at x86-64-v4 for blocks of
  4,096, 65,536 and 131,072 bytes (the control 1.050, 0.984 and 0.990),
  0.431, 0.530 and 0.479 at x86-64-v3 (0.988, 1.016 and 0.994) and 0.616,
  0.549 and 0.625 at x86-64 (1.073, 0.946 and 0.918).
- `inflate::crc32`, `bzip2::crc32` and `ogg::crc32` give the same values by
  carry-less-multiply folding where the CPU has it, on 128, 256 or 512 bits
  as its rung allows, and slice eight bytes a step where it does not.
  Timed in one process on a Ryzen 9 7900X beside a control taking turns,
  others' builds running: at 64 KB gzip's takes 0.036 of the time it took
  at x86-64-v4, 0.070 at x86-64-v3, 0.163 at x86-64-v2 and 0.98 at x86-64,
  and bzip2's 0.008, 0.017, 0.035 and 0.219; the control's own figure for
  these is not in the record. Detection over 209 compressed files took
  0.966 of the time it took, beside a copy of the old binary at 1.035.
- `inflate::adler32` gives the same values on registers of 16, 32 or 64 bytes
  as the rung allows, with AVX-512 VNNI where the CPU has it. Timed as the
  CRC-32s are, with the control at 0.95 to 1.15: at 64 KB it takes 0.068 of
  the time it took at x86-64-v4, 0.065 at x86-64-v3, 0.127 at x86-64-v2 and
  0.199 at x86-64; at 64 bytes 0.47, 0.46, 0.56 and 0.51. Under 32 bytes it
  runs the loop it ran, 0.98 to 1.08 of its time from 8 to 31 bytes and 1.22
  at one byte.
- `xz::crc64` gives the same values by the same folding as the CRC-32s.
  Timed as they are, with controls at 0.96 to 1.04: at 64 KB it takes 0.008
  of the time it took at x86-64-v4, 0.022 at x86-64-v3, 0.033 at x86-64-v2
  and 0.238 at x86-64; at x86-64-v4 0.349 at 16 bytes, 0.123 at 64 and 1.03
  at 4.
- `png::decode` undoes the row filters on registers, the same pixels: Up at
  the rung's full width, Sub as running sums in a register, Average and Paeth
  a pixel at a time. Timed as the CRC-32s are, rows of 4 KB at x86-64-v4 in
  ns a byte against the old: Sub 0.039 to 0.062 against 1.21 to 1.78 by
  pixel width, Up 0.019 against 0.92, Average 0.24 to 0.96 against 1.36 to
  2.37 and Paeth 0.52 to 2.11 against 2.14 to 3.27; x86-64-v3 and v2 read the
  same. At x86-64 Sub takes 0.070 to 0.174 against 1.16 to 1.42 and Paeth
  0.32 to 2.52 against 1.66 to 3.10. Detection over 209 compressed files and
  187 PNGs took 0.989 of the time it took, beside a copy of the old at 1.037.
- Detection's text check and the whole-input UTF-8 checks of the encodings,
  JSON Lines, XML, YAML, the reports and CSV fields validate on registers by
  Keiser and Lemire's lookups, the same results and errors. Timed as the
  CRC-32s are, a megabyte at x86-64-v4 takes 0.48 of the time it took in
  ASCII, 0.10 in characters of one to four bytes and 0.063 in CJK; at
  x86-64-v3 0.51, 0.09 and 0.054; at x86-64-v2 0.68, 0.17 and 0.10. At 32
  bytes of ASCII it takes 1.10 at x86-64-v3 and 1.15 at x86-64-v2, and under
  32 bytes it runs the standard library's check after a test of the length,
  0.1 to 1.2 ns more a call.
- `encoding::decode_units` and the incremental decoder turn UTF-16 into UTF-8
  on registers, the same text, so a window of an encoded file and a followed
  one decode that way, and the extent of marked text is read on registers
  too. Timed as the CRC-32s are, 64 Ki units take 0.021 of the time they
  took in ASCII at x86-64-v4, 0.084 to 0.386 in Latin, Cyrillic, CJK and
  emoji, the check 0.052 and the extent 0.054; at x86-64-v3 0.024, 0.18 to
  0.28, 0.099 and 0.061; at x86-64-v2 0.033, 0.22 to 0.26, 0.25 and 0.12;
  at x86-64 0.034, 0.30 to 0.67, 0.25 and 0.12.
- `decoded::base64`, the base64 lens and detection's base64 reading decode on
  registers and take a payload's line breaks out a run at a time, the same
  bytes and the same map. Timed as the CRC-32s are, a megabyte decodes in
  0.016 of the time it took at x86-64-v4, 0.019 at x86-64-v3 and 0.024 at
  x86-64-v2, and a kilobyte in 0.057 of it at x86-64-v4; at x86-64 the loop
  runs alone, 1.00 to 1.05. Joining lines of 76 characters takes 0.25 ns a
  character where it took 0.69, at every rung.
- `measured::Histogram::of`, `measured::text_by_controls`,
  `decoded::entropy`, `measured::correlation_at` and
  `measured::lag_autocorrelation` read on registers and give the same
  values, and the period scan slides its sums and searches its lags on
  them. In the build the release is made as (one codegen unit, for the
  x86-64 baseline), 31 rounds against the build before them, over a
  megabyte of prose at x86-64-v3 a histogram takes 0.49 of the time it
  took, the control check 0.26, the entropy 0.82, a correlation at a lag
  0.09, the lag autocorrelation 0.33 and `spectral::analyze` 0.70, where a
  second run of the build before read 0.95 to 1.03 of the first. With no
  registers named they take 0.45, 0.24, 0.80, 0.35, 0.56 and 0.98 (that
  second run 0.91 to 1.02).
- The lattice reads a chunk's feeds, line ends, UTF-16 units, NUL parity,
  byte values and UTF-8 edges on registers where the rung has them, the
  same values. Timed as the readings above are, of 2 KB chunks of prose the
  line ends take 0.05 to 0.08 of the time they took at x86-64 and above and
  the UTF-16 units 0.035 to 0.056. The feeds take 0.53, 0.32 and 0.19 at
  x86-64-v4, x86-64-v3 and x86-64-v2, and the UTF-8 edges 0.52, 0.60 and
  0.73, or 0.05 to 0.11 where every character takes three bytes. A second
  run of the build before read 0.95 to 1.05 of the first.
- A CRC checked across the cores is split from the size at which its
  registers make the split faster than one thread: 256 KB where the tables
  read it, and 1 MB, 2 MB and 4 MB on registers of 16, 32 and 64 bytes.
  Every process split from 1 MB before, where the two wider folds took 1.08
  of one thread's time; from their own sizes they take 0.46 and 0.43. Timed
  in the build the release is made as, 101 rounds on a Ryzen 9 7900X, a
  second run of the one-thread arm reading 0.97 to 1.00 of the first from
  512 KB.
- The lattice's UTF-16 decode reads a piece that opens with a run of plain
  ASCII on registers, the same text and map. In one binary beside the form
  that reads a unit a step, pieces of prose read one after another take 0.43
  to 0.52 of its time on every rung, and of Japanese XML 0.74 to 0.81, where
  a second run of the binary read 1.02 and 1.10 of the first; text with no
  such run is read as before.
- `byte_simd::PairPositions`, and so `QuotePositions`, passes over the
  blocks that hold neither byte inside one call on every rung with
  registers. Each 64-byte block was a call, and at x86-64 and x86-64-v2
  that call read a byte at a step. Over a megabyte of a log the quotes take
  0.47 of the time they took at x86-64-v4, 0.46 at x86-64-v3, 0.056 at
  x86-64-v2, 0.045 at x86-64 and 0.67 with no registers named, where two
  runs of one build read 0.99 to 1.07 of each other. `byte_simd::find_scalar`
  finds a needle of one byte eight bytes a step: with no registers named
  the first NUL of 2 KB chunks takes 0.14 of the time it took (two runs of
  one build 0.91). `byte_simd::find` at x86-64-v4 probes for a needle's
  first byte in a loop of its own: an absent word and an absent phrase take
  0.90 of the time they took (two runs of one build 1.07 and 0.99).
- The kernels' safe entries check what their bodies assume. The base64 and
  the UTF-16 decoders make the room they write into, the transform's four
  entries and the period search's bodies assert the lengths they read, a
  CRC under one register is not folded, a PNG row whose step is not from
  one to eight is left to the plain loop, and a block asked for past the
  end of the bytes is not read. Each was true of its one caller and is now
  true of any.
- `Split::chunks` reads where a run can start by the sketch's density, as
  the owner chose from measured arms: where more than 0.4 of the sketch's
  slots can hold a run it searches the places from each chunk's start, and
  at or under 0.4 it walks them in chunk order, searching again only once a
  chunk's start passes the last place found. It searched from each chunk's
  start always, which reads on to the next place wherever none is near.
  Built as it ships, in one codegen unit, over 48 searches of 16 MB of
  prose, code, data, logs and wiki text and 11 rounds, against that search:
  30 faster, 18 level and 0 slower judged, 32, 16 and 0 native; the
  searches at or under 0.4 take a median of 0.100 of the time judged and
  0.046 native, and those past it 0.956 and 0.916. `PlaceMap::share_set`
  reads the count of blocks set that `GramSketch::places_of_any` keeps as it
  makes its places, with no count of the bits.
- `Split::chunks` sketches a one-word search one of whose words keeps no run
  of three bytes, as under `(?i)` a word such as `test` keeps none, where it
  read such a search with no sketch: each word is asked of the sketch by
  every spelling of its longest stretch of characters with at most 16
  spellings, each three bytes or more, as the owner chose from measured
  arms, and a word with no such stretch can start in any chunk. A search
  whose every word has a run is read as before. Built as it ships, in one
  codegen unit, over 28 such searches of 16 MB of prose, code, data and wiki
  text and 11 rounds, against the same search with no sketch and a second
  copy of it: 12 faster, 16 level and 0 slower judged, a median of 0.812 of
  the time, and 16, 12 and 0 native, 0.819. Over 48 searches whose every
  word has a run, against the build before with a copy of it, 31 rounds,
  every search is level judged and none slower native.
- `CaptureSlots::get` and `by_name` give `None` for a register that took no
  part in the match, and an empty span for one that took part and bound no
  token. A token pattern's register on a branch the match did not take read
  an empty span where a route filled the buffer from a match, and one that
  bound no token read `None` where a cursor's walk filled it; a raw
  search's groups read as they do now.
- A raw search of one word reads its input's first 256 KiB by the raw search
  before it chooses how to read the rest: where 16,384 or more matches a MiB
  start there, the split's column reads the whole input, the tokens and the
  column read where the input keeps them and made where it does not;
  otherwise the raw search goes on past the prefix, the matches found there
  kept. A word under `(?i)` and one of several words, which the split reads
  by its column first, and a run of words read as before, and an input of
  256 KiB or less is read whole by the raw search. Every scan by the fixed
  order takes this, whatever the input keeps, and so does `scan` of plain
  bytes, with the column made for the call. The spans are the raw search's.
  The owner chose the prefix, the cut and the column from arms timed over 24
  searches of five 16 MB files, a word of each file common, from the middle
  of its count, seen once and absent and its most common two words, each
  priced against the raw search alone: at 256 KiB and 16,384 a MiB no search
  read slower, a log's `\bTRACE\b`, 23,664 matches a MiB, took 0.450 of the
  time judged and 0.395 native, and the 24 together 0.671 and 0.642, where
  prose's `\bdie\b`, 13,892 a MiB there, stays on the raw search. A cut of
  4,096 a MiB or less took the column for searches the raw search reads
  faster, and a prefix of 64 KiB took it for prose's `\bdie\b`, denser in its
  first 64 KiB than over its file, at 4.5 times the time. Built as it ships,
  in one codegen unit for the baseline x86-64 CPU, against the build before,
  over 31 rounds of the 24 searches, each read five ways (a first scan, the
  readings kept, the lex kept, the lex and the column kept, and a scan of the
  bytes): the log's `\bTRACE\b` takes 0.119 to 0.443 of the time, and nothing
  reads slower; the other 115 read 0.886 to 1.072, where a second copy of the
  build before read 0.892 to 1.089. Built for this machine's own CPU: 0.120 to
  0.413, and the other 115 0.921 to 1.062 against the copy's 0.867 to 1.076.

#### Fixed

- A first scan through a new `Input` takes about as long as `trex::scan` of
  the same bytes on a thread where a scan through another `Input` kept its lex
  before. The router example's rows over 4 MB of prose with nothing kept had
  `trex::scan_in` of `\N` through a new `Input` at 2.4 times `trex::scan` over
  the bytes (5.202 ms on the x86-64 build) and `\W{2}` at 2.0 times (7.006
  ms), and a second copy of that build read 2.4 and 1.8 times; they now read
  1.00 and 1.03 times (4.023 and 3.731 ms), and the build for this machine's
  own CPU 1.01 and 1.02. A scan that keeps the lex it made in an input's
  lattice took the lexer's buffers on that thread with it, and the lattice
  freed them when it let the lex go, so the next lex there wrote into fresh
  memory; the lattice now gives them back to the thread.
- `dicom::Dicom::frames` reads a big-endian data set's OW pixel data of a
  byte or less a sample a 16-bit word at a time, each word's two bytes
  swapped, as PS3.5 writes it and pydicom reads it; it swapped only samples
  wider than a byte, so such a file read with each pair of samples
  exchanged, pydicom's SC_rgb_small_odd_big_endian.dcm and pydicom-data's
  OBXXXX1A_expb.dcm among them.
- `TokenKind::from_code` decodes code 429, the code `TokenKind::code` gives
  an XML reference's kind, `TokenKind::Json(ValueKind::Reference)`, back to
  that kind. It panicked: the block of JSON value kinds' codes ended at 428,
  while `ValueKind::ALL` holds ten kinds. The block's end now follows
  `ValueKind::ALL`. No command decoded that code, since the token engine
  decodes only the codes the standard cut's lexer writes, and that cut makes
  no JSON value kind. A test holds every kind's code, over every form of
  every family, to decode back to its kind, and no two kinds to share a code.
- `engine::captures_reading`, `engine::longest_ends_reading` and
  `engine::longest_end_reading` no longer panic over a YAML stream, an XML
  document or a table. An unquoted value's head starts at the byte the
  first word inside it starts at, so `\{word}:w` over `a: b` read through
  the yaml cut matched the word `b` while its registers were sought at the
  head; each match is now resolved at the first token at its start whose
  attempt matches, the token its scan took. A pattern that takes a value's
  head and goes on past the words the head holds, as `\{string}:s \{name}:n`
  over `{"a": "x", "b": "y"}` through the json cut does, panicked the same
  way over a JSON text: its registers are now resolved on the engine its
  scan took, and a register over a head holds the value whole, `"x"` there.
  The registers of `\{word}:w` over a JSON text, a JSON Lines file and a
  database table take 0.98 to 1.01 of the time they took over 101 rounds,
  where a second copy of the old build read 0.97 to 1.02.
- `RawRegex::find_starting` reads only where a match's opening bytes can
  start by `last`, as its documentation says it does: it stops reading once
  the readings begun by then have ended. It read on to their next
  occurrence, or to the input's end, so a call about a short stretch of a
  long input could read the rest of the input. Its matches are the same. A
  test that asks it about many short stretches of each of 2,539 files ran
  in 67 s where it took 358 s; `trex grep`, which calls it for one place of
  a line at a time, reads as fast as before, within what two runs of one
  build differ by.
- `Split::chunks` gives no chunks for a one-word search whose word is longer
  than a chunk in its longest spelling, each letter it folds in its longest
  form. Under `(?i)` the Kelvin sign takes three bytes for the one of `k`, so
  a word of 683 `k` and `abc`, 686 bytes as written, is 2,052 in Kelvin
  signs, and its run `abc` can start past the chunk after the one its match
  starts in. It read the word's length as written, so the sketch could leave
  that match's chunk out. A test holds a word of each letter whose forms
  differ in length.
- A match past 4 GiB of input reports its true offsets. `captures_iter`,
  `captures_first` and `is_match` read a raw search by the regex's own
  offsets, and a token pattern as a stream cut after line breaks, a piece
  at a time, each batch of matches resolved over the bytes the stream
  keeps and moved to the input's offsets; a raw search's `captures_at`
  reads the regex's offsets too. `PatternSet::scan_matches`,
  `first_matches`, `is_match` and `matches` read a set's input the same
  way, its members settling together or apart as a stream of the set
  settles them, and `rewrite::edits_by` and `rewrite_with_backend` render
  each match of such an input where it is, `edits_by` lexing under the
  shapes it is given, resolving every binding under a repetition its
  template reads, and reporting a requested device as declined. Offsets
  wrapped at 4 GiB, so a match at byte 4,500,000,000 was reported at
  205,032,704 with the text found there, and a token pattern's scan of
  such an input ended asking for 16 GiB.
- `detect`, `detect_in` and `detect_member` refuse an input past 4 GiB
  with a panic naming the call and the 4 GiB a detection reads, where an
  assertion in the lexer ended them naming neither.
- `captures_iter` over an input past 4 GiB with no line break, and the
  stream every surface reads such an input through, cut inside a line, for
  a pattern anchored to a line's start or end too, under declared shapes
  and kinds whose patterns span a bounded number of tokens: the input's
  blob runs are read a stretch ahead, and the stream cuts at the end of the
  last token no later byte can change that no token reading the byte before
  it follows, so the line is not kept whole. A lex of the bytes from such a
  cut gives the whole input's tokens there, checked at every prefix of
  corpora heavy in quotes, blobs, brackets, NUL bytes and typed tokens. For
  a pattern anchored to a line's start the stream keeps the byte before a
  cut, and cuts only after a byte that is not whitespace, so the token after
  the cut does not lead its line where the whole input's does not; for one
  anchored to a line's end it cuts only before a newline or a byte that is
  not whitespace, so no match commits before the byte that decides whether
  it ends its line.
- `Match::shifted` and `Match::remapped` leave a register that took no part
  in the match as it is, so a match found over part of an input and moved
  to the input's offsets equals the one a scan of the whole input finds,
  `captures()` included. They moved that register's empty span with the
  rest, so a stream's match of `(^ \W:a) | \W:b` gave `a` an empty span at
  the place the stream's bytes began, where the whole input's scan gives
  `0..0`.
- `StreamScanner::over_set` settles each member apart, under its own
  selection over the lex it reads, as a whole scan of the set selects each
  member's matches. A member's match inside another member's committed one
  is no longer dropped, and a member under the set's declared shapes or
  naming a library kind counts the tokens a match can still take in its own
  lex rather than in a lex under no shapes. `PatternSet::scan_matches`,
  `first_matches`, `matches` and `is_match` over an input past 4 GiB with
  no line break cut inside a line too, for members sharing a lex, under
  declared shapes, naming library kinds, anchored to a line's start or
  end, and beside raw searches.

### Python

#### Breaking

- `Pattern(source)`, `trex.parse`, the text members of a `PatternSet`, a
  followed pattern given as text and `Index.candidates` given text read the
  source as `trex PATTERN` reads it: a byte search where its signs are a
  byte search's, a token pattern where they are a token pattern's, a bare
  word as the token equal to it and `/PATTERN/` as a byte search.
  `bytes=True` names a raw search, as before, and the new `tokens=True` a
  token pattern; `lib=` counts toward a token pattern. A source that read as
  a token pattern before and reads as a byte search now, as
  `[A-Z][a-z]+ed\b` does, becomes a raw search: its matches are found inside
  tokens too, and a scan of a file named by `path=` returns bytes.
  `tokens=True` keeps the token reading.

#### Added

- `Pattern.reading`, `"tokens"` or `"bytes"`, and `Pattern.reason`, why the
  source was read that way, with the keyword for the other reading.
- `trex.axes.siblings(paths, by="content")` returns a
  `PairedSiblingsReport`: `paths`, `siblings`, `pairing` (`"top-down"`, or
  `"exact"` with `exact=True`), `lines`, `tokens` and `supertokens`, each a
  `SiblingAgreement`, `grain`, `layer`, and with `grain="super"` `tiles`,
  each a `PairedSiblingsSupertoken` of `offset`, `text`, `lines` and
  `tokens`. The stubs' overloads give a type checker the report each `by`
  returns; `exact=True` without `by="content"` raises `ValueError`, as does a
  `by` other than `"position"` or `"content"`. By content the layer keywords
  cut each file into a text layer's units alone, and a partition or the
  records raise `ValueError`.
- At `grain="super"`, every `trex.axes` function but `memory`, and
  `context`, take `layer=`, `sentence_marks=`, `line_ends=`,
  `clause_marks=` and `partition=`, a sequence of `(start, end)` spans in
  the input's units, and each report's `layer` names the layer read.
  `trex.tokens(super=True, layer=...)` lists the layer's units. Over a
  `trex.Input`, a text layer's units and the profiles over them are read
  from its lattice and kept there, as the role cut's are, so a second
  reading at the layer does not cut or fold the text again.
- `trex.axes.units()` reads each unit of a layer against the others, a
  `UnitsReport` whose `units` are `UnitRelations`: `index`, `offset`,
  `length`, `text`, `echo`, `echoes`, `shape`, `shapes`, `seam`, `bound`
  and, with `below=`, `holds`, a `UnitHolds` (`units`, `crossing`, `fewest`,
  `most`, `mean`). `key=` takes `"text"` (the default), `"folded"` or
  `"orbit"`, its tokens each under `group=`.
- `trex.axes.relation(references=True)` adds `references`, a
  `ReferenceReport` with `numbers`, `lengths`, `lengths_by_chance`,
  `offsets_made`, `offsets`, `offsets_by_chance`, `links`, `counts`,
  `longest` and `chains`, each chain the offset its first record starts at
  and its records; it is `None` without the keyword.
- `trex.axes.magnitude(numbers=True)` adds `numbers`, a `NumberReport` with
  `count`, `unread`, `zeros`, `decimals`, `finest`, `step` (a
  `decimal.Decimal`, exact at any size), `leading` and `law_distance`; it
  is `None` without the keyword.
- `trex.axes.seam(lean=True)` gives its report a `lean`, a `SeamLean` whose
  `bytes` and `tokens` are each a `Lean`: `units`, `ahead`, `behind`, `even`,
  `turns` and `persistence`, `None` with fewer than two units or a lean one way
  only. Without the keyword the report's `lean` is `None` and the lean is not
  read.
- `trex.axes.magnitude(numbers=True, lens=EXPR)` reads the numbers of a lens.
  `NumberReport` has `kinds`, how many numbers each kind of unit gave,
  `or_bits`, `low_zero_bits`, `high_bits` and `width`, and with
  `grain="super"` the report's `number_tiles` holds a `NumberTile` with
  `start`, `end`, `count` and `zeros` for each supertoken. With `lens=` a
  `path=` may name a binary file.
- `trex.axes.echo()` gives each echo its `dispersion`, the spread of its
  spacings, and its `recurrence`, `"beat"`, `"random"` or `"bursts"`; both
  `None` with fewer than two spacings and for a structure.
- `trex.tokens()` over the `bits` cut and the `pixels` cut gives a token a
  position, `start` and `end` counting positions, its `value` the stored
  value and its `fields` the place `x` and `y`, the first `bit`, the `width`
  and, beside a palette index or CMYK inks, the `color`; `super=True` gives
  the units of the view a scan reads, each spanning the positions it holds.
- `Pattern(source, lib=None, *, bytes=False, decode=False)` and `trex.parse`
  read a raw search, a byte-pattern matched anywhere in an input's bytes, as
  `--bytes` does, and every method of a `Pattern` runs it. Over `bytes`, and
  over a file given by `path=`, a `Match` holds `bytes` text and byte offsets.
  A file is read as the bytes it is, a byte order mark among them and a binary
  file included, and a walk opens file archives alone; `decode=True` reads a
  file as a token pattern does. Over a `str` a `Match` holds text and character
  offsets, and a match or a register that starts or ends inside a character
  raises `ValueError`, naming the text's bytes as the way to read it. A table's
  keys are `bytes` as `Match.text` is, `rewrite_file` and `redact_file` write the
  same bytes around each change, and `follow_rewrite` and `follow_redact` give
  each line as `bytes`, a callable returning `bytes`. `lib=` beside `bytes=True`
  raises, naming why.
- `PatternSet(patterns, *, bytes=False, decode=False)`,
  `PatternSet.from_file`, `Library(*, bytes=False, decode=False)`,
  `Library.load` and `trex.query` take the same two keywords. Under
  `bytes=True` every pattern they read is a raw search, and a pattern file's
  kind or shape line is refused, naming the line. A set of `Pattern` objects
  that are all raw reads as they do.
- `longest_end=True` on `find`, `scan`, `find_iter`, `captures`,
  `captures_iter` and `grep`, on a `PatternSet`'s `scan` and
  `matches_with_spans`, and on `Library.check` fills `longest_end` and
  `byte_longest_end` on each `Match` or `Finding`: where the longest match from
  its start ends. Both are `None` otherwise. `Match.format` reads them for
  `${longest_end}` and `${0:longest}`. A table's key or a rewrite writing one
  finds the end by itself, and a followed file refuses it.
- `no_open=` on `Pattern.grep`, `diff`, `rewrite_file`, `redact_file`
  and `redact_diff`, on `trex.files` and `trex.templates`, on
  `Library.check`, `fix` and `follow`, and on `Index.candidates` reads
  an archive as one input rather than each of its members as an input
  of its own; without it `trex.files` lists a member as
  `bundle.zip/docs/a.txt`, a `Line` or a `Finding` names it, a diff shows
  its changes, and `rewrite_file` or `fix` raises `OSError` saying a
  member is read, not written, once the files beside it are written.
  `Index.build` keeps every archive one file.
- A `DetectedType` has `category` and `fields`, a `dict` of its own of
  what the type's header or its structure says, each value an `int`, a
  `float`, a `str` or a `bool`; `to_dict()` carries both, and the `repr`
  names the category.
- A `DetectedRegion` has `regions`, the regions found inside it, and
  `to_dict()` carries them.
- `trex.tokens(lens=)` reads the input through a lens expression before
  listing its tokens, as `trex tokens --lens` does: `lens="compress"`
  lists the cut a compressor codes against, and
  `lens="base64? compress"` opens a base64 payload first. The spans are
  in the bytes the cut read, in characters where the input is text and
  those bytes are UTF-8 and in bytes otherwise, and a file given by
  `path=` goes through the lens as its own bytes. A lens that cannot read
  the input gives a `TrexWarning` naming the lens and the input, and the
  input is read through detection.
- `trex.detect(text=None, *, path=None)` reports what an input is as a
  `Detection` of `DetectedType`s and `DetectedRegion`s, as `trex detect`
  does, a region's span counted in the input's units.
- `LensTest`: `Library.test()` gives one for each `test lens` line, among
  the `AtomTest`s in line order, its inputs as `bytes`.
- `trex.lenses(lib=None)` lists the lenses as `Lens` objects, and
  `Library.lens(name, expr, *, replace=False)` declares one.
- `Token.member` names the member of a container the token was read
  from, `None` for a token of the input or the file itself.
  `trex.tokens(path=...)` on a container, an archive or an executable,
  lists every member's tokens, passing over a member that holds a NUL
  byte, and on a path naming one member, `app.exe/.text`, lists that
  member alone, read with what the container's header says of it, so a
  code section lists as instructions; a path naming a member the
  container does not hold raises `OSError` naming the ones it does.
- `Token.row` and `Token.column` name the row and the column a token is in
  over a database member, `None` elsewhere; `trex.tokens(..., super=True)`
  gives the supertokens in place of the tokens as `Unit` objects, each with
  `layer`, `role`, `start`, `end`, `fields` (what its fold says, as text)
  and `member`; a path naming a database lists every table's tokens.
- `Token.fields` is a `dict` of a token's place in a MIDI event stream,
  `track`, `tick` and `time` in seconds, and of an event's own fields by
  its class, `channel`, `pitch`, `velocity`, `controller`, `tempo`, `len`
  and the rest, an `int`, a `str` or a `float`; empty elsewhere.
  `trex.tokens(path="song.mid")` lists the events of every track merged,
  `path="song.mid/2"` or `"song.mid/Soprano"` one track, and `super=True`
  the measures, beats, chords and notes as `Unit` objects.
- `Token.path` is a token's path over a JSON text, a JSON Pointer, a JSON
  Lines record's led by its line, over a table `/row/column`, over an XML
  document its XPath, and over a YAML stream a JSON Pointer led by its
  document's number, `None` elsewhere;
  `trex.tokens(path="data.json")` lists the values, and `super=True` the
  objects, arrays, members and records as `Unit` objects, an XML
  document's elements as records in the `records` layer, its attributes
  as members and its entity references as units of the `references`
  layer. An XML entity whose references the cut keeps as written gives a
  `TrexWarning` naming the input and the entity, an internal one with the
  bytes its text would take replaced.
- `trex.tokens(path="part.stl")` lists a mesh's values, each a `Token` of
  kind `"value"` whose value is the number it writes, and `super=True` its
  faces and vertices as `Unit` objects of roles `"face"`, `"vertex"` and
  `"element"`, in the `"vertices"` and `"faces"` layers where the file
  puts them, their `fields` the fold's by name: `index`, `corners`, `x`,
  `y`, `z`, `nx`, `ny`, `nz`, `attribute` and a PLY record's own
  properties. `path="model.glb/meshes/0/0"` and `path="part.stl/mesh"` read
  a mesh member. `DetectedType.category` can be `"model"`.
- `trex.tokens(path="scan.dcm")` lists a DICOM file's tokens through the
  `dicom` cut, each `Token` with its `path`, the keywords and the item
  numbers that reach its element, `"/PatientName"`, a tag the dictionary
  has no keyword for as its eight hex digits, `"/00091002"`; a value of a
  binary VR is a token of kind `"value"` whose value is the number it
  writes. `super=True` gives the data set, the elements, the sequences and
  the items as `Unit` objects of roles `"record"`, `"member"`, `"array"`
  and `"object"`, their `fields` the fold's: `path`, `name`, `type`, an
  element's VR, `len`, `depth` and `bytes`. `trex.lenses()` lists `dicom`.
- `trex.set_lattice_memory(memory)` sets how much memory this process may
  use for kept readings: a str in the form `TREX_LATTICE_MEMORY` takes
  (`'4GiB'`, `'1/16'`, `'0'`) or an int of bytes. A str in any other form
  raises `ValueError` saying what is wrong with it.
- `trex.Input(text)` holds a `str` or `bytes` with the readings TREX keeps
  of it, and copies nothing. Every function and method that reads a whole
  input takes one in place of the `str` or `bytes`:
  `pattern.scan(held)`, `pattern.group_by(key, held)`,
  `trex.lines("10..20", held)`, `trex.axes.magnitude(held)`,
  `trex.detect(held)`. The first call to need a reading makes it and the
  `Input` keeps it, the lex a scan read or the line feeds a range of lines
  is found by, so a later call through the same `Input` reads what is
  kept. Each call gives what it gives over the text, in the text's type
  and units. A pattern's `scan`, `find_iter`, `captures_iter`, `count_by`,
  `group_by` and `distinct`, a range of `lines`, `detect`, and the
  magnitude, stress, shape, flow, observation, spectral and seam axes read
  what is kept; every other call reads the `Input`'s text as it reads a
  `str`, `head` and `tail` among them, which read no further than the
  lines they give. What is kept counts against the limit
  `trex.set_lattice_memory` sets. `close()` lets go of the text and the
  readings, `closed` says whether it has, an `Input` is a context manager,
  and `Input[str]` and `Input[bytes]` are its type hints. A chunk pushed
  to a `StreamScanner`, a literal and an example a builder reads stay a
  `str` or `bytes`. An `Input` is made from a `str`, `bytes` or a buffer of
  bytes, or read from a file; anything else raises `TypeError`. A match
  found through one carries no `path`, as a match over a `str` carries
  none. `nbytes` is how many bytes an `Input` holds as the library reads
  it, a `str`'s as UTF-8, and `kept_nbytes` how many the readings kept of
  it take now; neither can be set, and `len()` of an `Input` is refused. On
  PC2 (Ryzen 9 7900X, the package as shipped, 5 rounds over five kinds of 4
  MB file, other builds running), a script
  that scans with two patterns, counts a table, takes ten lines and reads
  the magnitude axis takes 56 to 66 ms a call through one `Input` from its
  second call on, where it took 137 to 288 over the `str`. Of its parts and
  others, each from the second call on: `scan` of `\W \N` takes 1.6 to
  11.1 ms where it took 11.3 to 23.4, the table 1.6 to 7.3 where it took
  7.5 to 14.0, the magnitude axis 21 to 66 where it took 66 to 268, the
  observation axis 2.8 to 36 where it took 187 to 316, the spectral axis
  9.8 to 15 where it took 395 to 480, and lines 900,000 to 900,010 under a
  hundredth of a millisecond where they took 0.16 to 0.26. `detect` takes
  368 to 1,835 ms on four of the kinds, where it took 930 to 2,344; on the
  log, where it took 4,055, its 3,012 is within what two timings of that
  call differ by in these rounds. A scan of `"the" \W`, which reads around
  its literal and keeps no lex, takes 0.06 to 25.3 ms where it took 4.0 to
  30.5. Beside each of these, and of the timings under Changed below, the
  package before ran a second time in the same rounds, and each saving is
  larger than those two runs of one call differ by, on every kind of file
  but where it says otherwise.
  `examples/what_a_held_input_saves_a_script.rs` times the same script
  through the Rust API.
- `trex.Input.from_file(path)` reads the file at `path` once and holds its
  text, decoded as a scan reads a file, which every call reads as it reads
  a `str`. What is written to the file afterwards changes nothing the
  `Input` reads. An `Input` answers one way, fixed when it is made: this
  one as text, in characters, a raw search through it among them, and one
  made from the file's bytes in bytes, so a script that wants both readings
  of a file makes two. Over a file that holds a byte order mark and then
  `café error 42` and `plain error 7` on two lines, `Pattern("error",
  bytes=True)` finds `error` at characters 5 to 10 and 20 to 25 through
  `Input.from_file(path)`, and at bytes 9 to 14 and 24 to 29 through
  `Input(path.read_bytes())`, as it does by `path=`. A file that cannot be
  read raises `OSError`, and one whose text is not UTF-8 raises
  `ValueError`, since `Input(data)` holds a file's bytes as they are. A
  scan through it finds the timings a resident kept of a file holding the
  same bytes by the key of the text. A UTF-8 file that opens with a byte
  order mark finds none, since its text is the file less the mark, and a
  UTF-16 file's timings are of its bytes and not of its text.
- `trex.Input(buffer)` holds a buffer of bytes where it is, copying nothing:
  one byte an item, contiguous and in one dimension, such as a `bytearray`,
  a `memoryview` of one or an `mmap`. `Input.from_file(path, map=True)` maps
  the file. Both answer in bytes, and since their bytes can change between
  two calls, each call reads them as they are then: the readings an `Input`
  keeps carry the key of the bytes they were made from, checked when a call
  first reads or keeps one, and a call over changed bytes makes them again.
  A call reads such an input with the interpreter lock held for the whole of
  its read and makes no Python object while it reads, so a Python thread that
  writes the buffer waits until the call ends, and a `bytearray` an `Input`
  holds refuses to be resized, with `BufferError`, until the input is closed.
  The axes, `detect`, `query` and the other calls that read in many passes
  take one copy of the bytes with the lock held and read it with the lock
  released. Against a scan over `bytes`, for one call on a Ryzen 9 7900X with
  the package as shipped: a raw search takes 0.96 to 1.07 times, `\W \N` 1.14
  to 1.27, and a token pattern that matches nothing 1.41 to 1.66, since such
  a scan answers from kept readings and the key is hashed over every byte on
  each call. A writer outside Python, native code or another process writing
  a mapped file, is not held off.

#### Changed

- The `trex.axes` functions lex a text of 1 MB or more across the cores, as
  the commands do, and so read it as the same tokens.
- The orbit functions read an input's orbits with each distinct text folded
  once, across the cores from 65,536 tokens, the same orbits and classes.
- `trex.detect(path=...)` keeps the file's bytes as `trex detect` and
  `Get-TrexDetection -Path` keep them: in memory where they fit, else copied
  once into a spill file, never the file itself, where the whole file was
  read into memory whatever its size. A `TREX_SPILL` value the spill store
  does not take raises `OSError` naming the file and the setting, where
  detection noted each reading the setting stopped.
- `Pattern.grep`'s `unit=` defaults to `None`, which counts a window in
  lines and lets a log's entries play the part of lines, as `unit="entry"`
  does; `unit="line"` keeps the lines, as 0.3.0 read them.
- A `str` or `bytes` handed to a pattern's `scan`, `find_iter`,
  `captures_iter`, `count_by`, `group_by` or `distinct` with the default
  `backend`, or to the magnitude, stress, shape, flow, observation,
  spectral or seam axis, is read by the library's own form for it: a scan
  keeps the lex of a buffer it is handed a second time and checks it
  against the bytes on each later call, and an axis lexes across the
  cores. No result changes. Such a scan runs on the CPU; `backend="gpu"`
  asks the device as before. Over the 4 MB files of the entry above, from
  the second call on: `scan` of `\W \N` takes 1.7 to 12.0 ms where it took
  11.3 to 23.4, the table 1.9 to 8.2 where it took 7.5 to 14.0, the
  magnitude axis 41 to 102 where it took 66 to 268, the observation axis
  31 to 74 where it took 187 to 316, and the script 77 to 145 on four of
  the kinds, where it took 137 to 288; on the data file, where it took 222,
  its 100 is within what two timings of that call differ by in these
  rounds.
- A scan counts the lines its matches touch, for `scan_stats()`, by reading
  those lines alone. It indexed every line of the input after each scan,
  which cost a scan that finds little more than the scan itself. No count
  changes. Over the 4 MB log of the entry above, where `"the" \W` matches
  on few lines, that scan of a `str` takes 0.18 ms from its second call
  where it took 4.0.
- `trex.tokens` raises by what stopped the reading of an input: a
  `MemoryError` where the system refused it memory, an `OSError` where it
  refused it a spill store, a spill file or the spill folder, and a
  `ValueError` where `TREX_SPILL` holds a value the reading does not take
  or the bytes do not read, each with the reading's words. The paths and
  values it reads for the tokens of a table, a record stream, an event
  stream or a JSON, XML or YAML text raise the same way. Each was a
  `ValueError`.
- A capture group that took no part in a match is `None`: in a match's and
  a finding's `captures`, from `group`, `m[name]` and any accessor on it,
  and from `capture_span`, `capture_byte_span` and `value`, where it read as
  an empty `str` or `bytes` and its span as `(0, 0)`. A group that took part
  and matched nothing still reads empty. `Pattern("(a)|(b)",
  bytes=True).find("b").captures` is `{"1": None, "2": "b"}`; a register
  bound under a repetition that took no turn is still `[]`. A template still
  writes such a group as an empty text, as it writes one that matched
  nothing: `${1}` in `Match.format`, in `rewrite` and in the key `count_by`
  renders, so there the two read the same.
- The calls of a pattern that still scanned a `str` or `bytes` as
  `backend="auto"` scans one, placed between the cores and the device by what
  the host had measured, read it by the library's plain scan, as `scan` and
  `find_iter` do: `rewrite` and its kin, `redact`, `redact_file`,
  `redact_diff`, a scan of a window of an input and a `str`'s check for a
  match that starts or ends inside a character among them. The plain scan
  never starts the device: it reads the lex it kept of a buffer handed to it
  again. No result changes.

#### Fixed

- A pattern over an input past 4 GiB gives each match at its true offset:
  `scan`, `find`, `is_match`, `split`, the tables, the redactions and a
  set's scans read a raw search by the regex's own offsets, and a token
  pattern as a stream cut after line breaks, each batch of matches
  resolved over the bytes the stream keeps. Offsets wrapped at 4 GiB, and
  a token pattern's scan of
  such an input ended asking for 16 GiB. A call that reads the input's log
  entries raises `ValueError` there, naming the 4 GiB they are read
  within.
- A pattern over a `bytes` input past 4 GiB with no line break finds its
  matches in bounded memory, one anchored to a line's start or end too,
  under declared shapes and kinds:
  `scan`, `find` and `is_match` over 4.5 GB of zero bytes give the match at
  4,500,000,000 at a peak of 5,397 MB, where the stream kept the whole
  line.
- A `StreamScanner` over a `PatternSet` finds every match a scan of the
  whole input finds where one member's match is inside another's, and
  where a member is read under the set's declarations or names a library
  kind; a `PatternSet`'s scans over `bytes` past 4 GiB with no line break
  find their matches in bounded memory.

### PowerShell

#### Breaking

- The module carries no FreeBSD x64 library, so on FreeBSD it has none to
  load; `Install-Module Trex -RequiredVersion 0.3.0` keeps the module there
  at 0.3.0.
- `New-TrexPattern`, `[Trex.Pattern]::new` and the `-Pattern` text of every
  cmdlet read the source as `trex PATTERN` reads it: a byte search where
  its signs are a byte search's, a token pattern where they are a token
  pattern's. `-Bytes` names a raw search, as before, and the new `-Tokens`
  a token pattern; `-Library` counts toward a token pattern. A source that
  read as a token pattern before and reads as a byte search now, as
  `[A-Z][a-z]+ed\b` does, becomes a raw search. A `Trex.Pattern` has
  `Reading`, `tokens` or `bytes`, and `Reason`, why the source was read
  that way, with the switch for the other reading.
- `Get-TrexToken` over the `bits` cut and the `pixels` cut gives a token a
  position, its start the position and its length one, its value the
  stored value and its fields the place `x` and `y`, the first `bit`, the
  `width` and, beside a palette index or CMYK inks, the `color`; `-Super`
  gives the units of the view a scan reads, each spanning the positions it
  holds. A pixel's token gave its bytes before.
- Every error the module raises reaches a script as the .NET exception a
  catch would name, where each was a Pwrs.PwrsException: an
  ArgumentException for an argument the caller can fix (a pattern that does
  not parse, a declaration refused, a name nothing declares, a Trex.Input
  handed where a string is read, and the rest of the InvalidArgument
  records); an IOException for a file the module could not read, walk,
  follow or write, with a FileNotFoundException or an
  UnauthorizedAccessException in its place where the system said the file
  is not there or refused access; an InvalidOperationException for an
  operation the object or the input cannot take (a raw scanner fed two kinds
  of chunk, an input the module let go of, an archive member edited, -Follow
  over what cannot be followed); an ObjectDisposedException for a
  Trex.StreamScanner pushed or finished after it finished; an
  InvalidDataException for a span that splits a character, a binary file
  edited, and text a grammar does not parse in full; and a
  NotSupportedException for a filter the module does not know. The record
  -RequireMatch writes when nothing matched, and the one a rule run writes
  when nothing was found, are as they were. Each record keeps its id, its
  category and its message, and the exception's Data holds PwrsErrorId and
  PwrsErrorCategory. What changes for a script, in PowerShell 7 and Windows
  PowerShell 5.1 alike unless named:
  - In Windows PowerShell 5.1 a `catch [Pwrs.PwrsException]` no longer
    catches them, and a clause after it catches in its place. PowerShell 7
    finds no type of that name for a script to catch.
  - Windows PowerShell 5.1's error view names the new type on its
    CategoryInfo line, `InvalidArgument: (:) [Select-TrexMatch],
    ArgumentException`, and `$_.CategoryInfo.Reason` does so on both.
  - A file that is read-only, or that the system refuses access to, raises
    an UnauthorizedAccessException, which is no IOException: a
    `catch [System.IO.IOException]` misses it.
  - A catch of RuntimeException, of Exception, of SystemException or of no
    type catches each error as before. A catch of the new type catches it
    where it escaped: for a terminating error and a method's exception
    whatever place the clause has in the try; for an error under
    -ErrorAction Stop, or
    under `$ErrorActionPreference = 'Stop'`, only where no clause of the try
    names RuntimeException, since PowerShell matches the
    ActionPreferenceStopException first there, and in Windows PowerShell 5.1
    only where no later clause names Exception either.
- The module builds with PWRS 1.1.0, so in Windows PowerShell 5.1 it fails
  to import after a module built against PWRS 1.0.0, with
  `pwrs_module_init failed with status 4 (runtime ABI 1)`: Windows
  PowerShell has one PWRS runtime a process, the first module's, and that
  runtime's host table is shorter than 1.1.0's. A module it bundles fails
  the same way, in a warning, before the import fails. The module imported
  first goes on working, and in the other order both import and run. With a
  module built by PWRS 0.8.0 or earlier it cannot share a session in either
  order: whichever imports second fails with a `TypeLoadException`.
  PowerShell 7, which gives each module a runtime of its own, imports them
  in either order.
- An array other than a byte array handed to a Trex.Pattern's IsMatch, Find,
  FindAll, Replace or Split, or to a Trex.StreamScanner's Push, raises. It was
  read as the text of its items, joined by spaces.
- -Input names another parameter than before. In 0.3.0 it was a short form
  of -InputObject and took whatever turns into a string. It is now a
  parameter of its own, typed Trex.Input, on the 30 cmdlets that read a
  text. A string handed to it is held as a Trex.Input for that call, and so
  is a number, so `-Input 'text'` and `-Input 42` read what they read. A
  bool, a char, a StringBuilder, a FileInfo, a date, a GUID, a URI, a
  version, an enum value, a custom object or a hashtable handed to -Input is
  refused with "Cannot convert ... to type Trex.Input", where 0.3.0 read each
  as the text it turns into, a FileInfo as its path; -InputObject still
  reads them so.
- -Inp and -Inpu, which named -InputObject, are refused as ambiguous on
  those 30 cmdlets: between -Input and -InputObject on 23 of them; among
  -Input, -InputBytes and -InputObject on Select-TrexMatch, Test-TrexMatch,
  Group-TrexMatch, Find-TrexRecord and Invoke-TrexRule; and on Edit-TrexText
  and Protect-TrexText among those three for -Inpu and with -InPlace as a
  fourth for -Inp, which was ambiguous there before.
- Beside the other new parameters a shorter abbreviation can be ambiguous: -B
  for -Binary on Group-TrexMatch, Protect-TrexText and Invoke-TrexRule; and
  -De for -Debug where -Decode arrives.

#### Added

- `Measure-TrexSiblings -By Content` writes a `Trex.PairedSiblingsReport`
  with Paths, Siblings, Pairing (`top-down`, or `exact` with -Exact), Lines,
  Tokens and Supertokens, each a `Trex.SiblingAgreement`, Grain, Layer, and
  with -Grain Super Tiles, each a `Trex.PairedSiblingsSupertoken` of Offset,
  Text, Lines and Tokens. -By takes a `Trex.SiblingComparison`, Position
  when absent or Content, and -Exact without -By Content is an error. By
  content -Layer cuts each file into a text layer's units alone, and
  Partition or Record is an error.
- At -Grain Super, every Measure-Trex cmdlet but Measure-TrexMemory, and
  Measure-TrexContext, take -Layer (a `Trex.Layer`), -SentenceMarks,
  -LineEnds, -ClauseMarks and -Partition, each unit's start and end in
  turn in the input's offsets, and each report's Layer names the layer
  read. Over a `Trex.Input`, a text layer's units and the profiles over
  them are read from its lattice and kept there, as the role cut's are, so
  a second reading at the layer does not cut or fold the text again.
- `Measure-TrexUnits` reads each unit of a layer against the others, a
  `Trex.UnitsReport` whose Units are `Trex.UnitRelations`: Index, Offset,
  Length, Text, Echo, Echoes, Shape, Shapes, Seam, Bound and, with -Below,
  Holds, a `Trex.UnitHolds` (Units, Crossing, Fewest, Most, Mean). -Key
  takes a `Trex.UnitKey`, Text (the default), Folded or Orbit, its tokens
  each under -Group.
- `Measure-TrexRelation -References` adds `References`, a
  `Trex.ReferenceReport` with Numbers, Lengths, LengthsByChance,
  OffsetsMade, Offsets, OffsetsByChance, Links, Counts, Longest and Chains,
  each a `Trex.ReferenceChain` of its Offset and Records; it is `$null`
  without the switch.
- `Measure-TrexMagnitude -Numbers` adds `Numbers`, a `Trex.NumberReport`
  with Count, Unread, Zeros, Decimals, Finest, Step (text, exact at any
  size), Leading and LawDistance; it is `$null` without the switch.
- `Measure-TrexSeam -Lean` gives its Trex.SeamReport a Lean, a Trex.SeamLean
  whose Bytes and Tokens are each a Trex.Lean: Units, Ahead, Behind, Even,
  Turns and Persistence, `$null` with fewer than two units or a lean one way
  only. Without the switch the report's Lean is `$null` and the lean is not
  read.
- `Measure-TrexMagnitude -Numbers -Lens EXPR` reads the numbers of a lens.
  `Trex.NumberReport` has Kinds, how many numbers each kind of unit gave,
  OrBits, LowZeroBits, HighBits and Width, and with -Grain Super the report's
  NumberTiles holds a `Trex.NumberTile` with Start, Length, Count and Zeros
  for each supertoken. A binary file is read, and a file the lens does not
  read is an error record.
- Measure-TrexEcho gives each Trex.Echo its Dispersion, the spread of its
  spacings, and its Recurrence, `beat`, `random` or `bursts`; both `$null`
  with fewer than two spacings and for a structure.
- -AsJob on Select-TrexMatch, Invoke-TrexRule, New-TrexIndex and
  Get-TrexDetection. The cmdlet takes every input, then does its work in one
  job that Get-Job, Wait-Job, Receive-Job and Stop-Job work on, and writes the
  job when its input ends; Receive-Job reads what the cmdlet would have
  written, every stream with it. Wildcards expand and New-TrexIndex asks each
  confirmation before the job starts, since a job's thread reads no provider
  and asks nothing. -Follow is refused beside -AsJob on Select-TrexMatch and
  Invoke-TrexRule, -Index on Select-TrexMatch, and -Fix without -Diff on
  Invoke-TrexRule.
- -Bytes on Select-TrexMatch, Test-TrexMatch, Group-TrexMatch, Edit-TrexText,
  Protect-TrexText, Find-TrexRecord, Invoke-TrexRule, New-TrexPattern,
  New-TrexStreamScanner and New-TrexLibrary reads a raw search, a byte-pattern
  matched anywhere in an input's bytes, as `--bytes` does. A file is read as the
  bytes it is, a byte order mark among them and a binary file included, at byte
  offsets, and a walk opens file archives alone; -Decode reads a file as a token
  pattern does. Over a string, offsets stay in UTF-16 code units, and a match or
  a register starting or ending inside a character raises, naming -Path and
  -InputBytes. -Library beside -Bytes is refused, naming why, and a library made
  with New-TrexLibrary -Bytes holds rules for Invoke-TrexRule.
- Text stays a string under -Bytes, a byte that is no text read as U+FFFD, and
  Trex.Match, Trex.Capture, Trex.RecordHit, Trex.Finding and Trex.StreamMatch
  gain Bytes, a byte[] under -Bytes and `$null` otherwise. A Trex.Group has one
  under -Bytes, and groups stay separate by those bytes, so two groups can show
  the same Key. What is written as a string, -Raw, -Format and a rewrite to the
  output, reads a stray byte the same way, and a file written back keeps every
  byte no edit replaced.
- -InputBytes on the cmdlets that take text reads a byte[] as a file holding
  those bytes is read: its own bytes under -Bytes, and decoded for a token
  pattern. A Trex.Pattern's methods and a Trex.StreamScanner's Push take a string
  or a byte[], so `$p.IsMatch($bytes)` reads the bytes. A byte array piped to a
  cmdlet still reads each byte as the text of a number, since -InputObject is a
  string.
- Under -Bytes a script block given to Edit-TrexText holds the match's Bytes and
  may write bytes: a byte array, whole or enumerated, replaces the match exactly,
  so `{ $_.Bytes }` leaves it as it was.
- New-TrexInput -Map maps the file in place of reading it, and every cmdlet and
  pattern method that takes the Trex.Input reads the file's bytes as they are at
  that call, as -InputBytes reads an array under a raw search: Start and Length
  count bytes, and each match's, record's and finding's Bytes holds the bytes it
  covers. Edit-TrexText and Protect-TrexText write a map's edited bytes as a
  byte[], exactly, and their declared output adds System.Byte[]; Trex.Line gains
  Bytes, each line's bytes exactly, filled through a map; ConvertFrom-TrexText
  reads the bytes as text for its field values, a byte that is no text as
  U+FFFD. The readings the input keeps carry the key of the bytes they were made
  from, so a call over a file that changed makes them again.
- -LongestEnd on Select-TrexMatch and Invoke-TrexRule fills each match's and
  finding's LongestEnd with where its longest reading ends, in the units Start
  counts, and adds it to what -Json and -Color write.
- Get-TrexToken, Get-TrexFile and Find-TrexRecord take -First, -Skip and
  -IncludeTotalCount, counted across every input of a call. A call stops
  reading once its page is full, unless -IncludeTotalCount asks for the count
  of every record. Select-TrexMatch, Invoke-TrexRule and Get-TrexLine keep
  -First and -Last as the aliases of -Head and -Tail they are, the first or
  last lines of each input.
- `Get-Help -Online` opens a cmdlet's section of the wiki's reference, and
  `Get-Help` says which -Path parameters take wildcards.
- -NoOpen on Select-TrexMatch, Get-TrexLine, Get-TrexFile,
  Group-TrexMatch, Edit-TrexText, Protect-TrexText, Invoke-TrexRule,
  Get-TrexDetection and Get-TrexRecordShape reads an archive as one input
  rather than each of its members as an input of its own; without it
  Get-TrexFile lists a member as `bundle.zip/docs/a.txt`, a match or a
  finding names it, -Diff shows its changes, and -InPlace or -Fix writes
  an error saying a member is read, not written. New-TrexIndex keeps
  every archive one file.
- A Trex.DetectedType has Category and Fields, an ordered dictionary of
  what the type's header or its structure says: integers, numbers,
  strings and booleans.
- A Trex.DetectedRegion has Regions, the regions found inside it.
- `Get-TrexToken -Lens` reads the input through a lens expression before
  listing its tokens, as `trex tokens --lens` does, with the positions in
  the text the cut read. A file given by `-Path` goes through the lens as
  its own bytes. A lens that cannot read the input gives a warning naming
  the lens and the input, and the input is read through detection.
- A Trex.Token has Member, the member of a container the token was read
  from, empty for a token of the input or the file itself.
  `Get-TrexToken -Path` on a container, an archive or an executable,
  lists every member's tokens, passing over a member that holds a NUL
  byte, and on a path naming one member, `app.exe/.text`, lists that
  member alone, read with what the container's header says of it, so a
  code section lists as instructions; a path naming a member the
  container does not hold is an error naming the ones it does.
- A Trex.Token has Row and Column, the row and the column a token is in
  over a database member, empty elsewhere; `Get-TrexToken -Supertokens`,
  or `-Super`, writes the supertokens in place of the tokens as Trex.Unit
  objects, each with Layer, Role, Start, Length, Fields (an ordered
  dictionary of what its fold says) and Member; a path naming a database
  lists every table's tokens.
- A Trex.Token has Fields, an ordered dictionary of a token's place in a
  MIDI event stream, `track`, `tick` and `time` in seconds, and of an
  event's own fields by its class, `channel`, `pitch`, `velocity`,
  `controller`, `tempo`, `len` and the rest, each an Int64, a String or a
  Double; empty elsewhere. `Get-TrexToken -Path song.mid` lists the events
  of every track merged, `song.mid/2` or `song.mid/Soprano` one track, and
  `-Supertokens` the measures, beats, chords and notes as Trex.Unit
  objects.
- A Trex.Token has Path, a token's path over a JSON text as a JSON
  Pointer, a JSON Lines record's led by its line, over a table
  `/row/column`, over an XML document its XPath, and over a YAML stream a
  JSON Pointer led by its document's number, empty elsewhere;
  `Get-TrexToken -Path data.json` lists the values, and `-Supertokens` the
  objects, arrays, members and records as Trex.Unit objects, an XML
  document's elements as records in the `records` layer, its attributes
  as members and its entity references as units of the `references`
  layer. An XML entity whose references the cut keeps as written gives a
  warning naming the input and the entity, an internal one with the bytes
  its text would take replaced.
- `Get-TrexToken -Path part.stl` lists a mesh's values, each a Trex.Token
  of Kind `value` whose Value is the number it writes, and `-Supertokens`
  its faces and vertices as Trex.Unit objects of Role `face`, `vertex` and
  `element`, in the `vertices` and `faces` layers where the file puts
  them, their Fields the fold's by name: `index`, `corners`, `x`, `y`,
  `z`, `nx`, `ny`, `nz`, `attribute` and a PLY record's own properties.
  `-Path model.glb/meshes/0/0` and `-Path part.stl/mesh` read a mesh
  member. A Trex.DetectedType's Category can be `model`.
- `Get-TrexToken -Path scan.dcm` lists a DICOM file's tokens through the
  `dicom` cut, each Trex.Token with its Path, the keywords and the item
  numbers that reach its element, `/PatientName`, a tag the dictionary has
  no keyword for as its eight hex digits, `/00091002`; a value of a binary
  VR is a token of Kind `value` whose Value is the number it writes.
  `-Supertokens` gives the data set, the elements, the sequences and the
  items as Trex.Unit objects of Role `record`, `member`, `array` and
  `object`, their Fields the fold's: `path`, `name`, `type`, an element's
  VR, `len`, `depth` and `bytes`. `Get-TrexLens` lists `dicom`.
- `Get-TrexDetection` reports what a string or each file is as a
  Trex.Detection of Trex.DetectedType and Trex.DetectedRegion objects, as
  `trex detect` does, a region's Start and Length counted in UTF-16 code
  units of a string and bytes of a file.
- `Trex.LensTest`: `Test-TrexAtom` writes one for each `test lens` line,
  among the Trex.AtomTest results in line order, its inputs written as the
  test line writes them, and `-Name` matches a lens's name too.
- `Get-TrexLens` lists the lenses as Trex.Lens objects, and
  `Register-TrexLens NAME EXPR` declares one into the session or a
  `-Library`, `-Force` replacing one of the same name.
- `Set-TrexLatticeMemory -Bytes 4GB` or `-Share 16` sets how much memory
  this PowerShell process may use for kept readings, and takes `-WhatIf` and
  `-Confirm`.
- `New-TrexInput` holds a string once, as a Trex.Input, with the readings
  TREX keeps of it, for a script that reads one text more than once. With
  -Path or -LiteralPath it reads one file once and holds its text, decoded
  as a scan reads a file: every call through that input answers as it does
  over the string the text is, a raw search among them, a match found
  through it names no file, and what is written to the file afterwards
  changes nothing it reads. A path that names more than one file, or a file
  that holds a NUL byte, is refused. Strings piped in are the lines of one
  input, joined by line feeds as Select-TrexMatch joins strings piped to it
  and written when the pipeline ends, so `Get-Content ./app.log |
  New-TrexInput` makes one input; a string given by position or by
  -InputObject is held as it is, a file piped in from Get-Item makes an input
  of its own, and an empty pipe makes none. Piping a file's lines in is the
  slow way to make one, since PowerShell hands the lines over one at a time,
  where -Path and `New-TrexInput (Get-Content ./app.log -Raw)` take the text
  whole. Where the file's lines end in CR LF, a match's place through that
  input is its place in the joined text and not in the file. -Input takes
  one by name, from the pipeline, and by position where the cmdlet takes
  its text there, on the 30 cmdlets that read a text: Select-TrexMatch,
  Test-TrexMatch, Group-TrexMatch, Find-TrexRecord, Invoke-TrexRule,
  Edit-TrexText, Protect-TrexText, Get-TrexLine, Get-TrexToken,
  Get-TrexDetection, Get-TrexRecord, Get-TrexRecordShape, Invoke-TrexGrammar,
  New-TrexBpe, ConvertTo-TrexBpe, New-TrexPrefilter, Test-TrexPrefilter, the
  twelve Measure-Trex cmdlets, and ConvertFrom-TrexText beside -Pattern. A
  Trex.Pattern's IsMatch, Find, FindAll, Replace and Split take one too. Each
  reads it in place as the string it was made from and writes what it writes
  over the string, Start and Length in UTF-16 code units. The first call to
  need a reading makes it and the input keeps it: one pattern's scan by
  Select-TrexMatch, Group-TrexMatch or FindAll reads the lex; -Head, -Tail
  and -Lines find their lines from the line feeds; Get-TrexDetection reads
  the detection; and Measure-TrexMagnitude, -Stress, -Shape, -Flow,
  -Observation, -Spectral and -Seam read their fields. Every other call
  reads the input's text as it reads a string. What is kept counts against
  the limit Set-TrexLatticeMemory sets, and `Dispose()` lets go of the text
  and the readings. A Trex.Input shows two counts, at the prompt as a table:
  `Bytes`, the size of its text as UTF-8, and `Kept`, how many bytes the
  readings kept of it take now. Where a string is asked for, a Trex.Input
  reads as its name, `Trex.Input of N bytes`; -InputObject, a -Path an input
  reached by position and a stream scanner's Push refuse that text and name
  -Input, and New-TrexInput refuses an input handed to it, which is made
  once. The module counts 61 cmdlets.
- `tools/baseline_instructions.py` checks that a built library is code for
  the x86-64 baseline, so that it loads on any machine of that architecture:
  no function but the kernels picked at run time may hold an instruction a
  newer CPU adds, what x86-64-v2 adds in its own encoding (POPCNT, SSSE3,
  SSE4.1, SSE4.2), BMI2, one naming a 512-bit register or one in the AVX
  encodings, and it ends with 1 where one does. The kernels are the
  functions the source of the library's crates marks `#[target_feature]`:
  trex's own and those of every crate it takes in, read where cargo
  metadata puts each crate's source, and core's, from the rust-src of the
  toolchain that built the library. Which
  function each instruction is in comes from the PDB the library's link
  wrote, which holds a record of each function where the library is built
  with line tables; a PDB that holds none is refused. The module's release
  profile writes line tables, so the module as it ships can be checked. Its
  code is then not the code of a build without them byte for byte: built
  for the baseline with the gate's flags, the library's code is 2,048 bytes
  smaller, of 18.7 MB, and holds 8 functions fewer. The module's library
  built for the baseline holds 6,416 such instructions, all in kernels:
  4,407 in trex's 163, 1,683 in aho-corasick's, 320 in memchr's and 6 in
  core's; built for a CPU with AVX-512 it holds 298,319 outside them.
  `tools/test_baseline_instructions.py` holds the check against a library:
  it must pass it as built, fail it once an AVX instruction is written into
  a function of trex or of a crate trex takes in that is no kernel, naming
  the function, and pass it with one written into a kernel. A module built
  in `powershell/` with no flags named is baseline code and carries the C
  runtime inside, before this change as after it: the two
  cargo configs in force there name two CPUs, and cargo puts the module's
  last, in an order its documentation does not state. No build was wrong:
  the check was asked for after one build was read as built with no flags
  and past the baseline, and that reading was mistaken, since the build had
  named the machine's own CPU. The check is there so that a module past the
  baseline fails whatever cargo does with the two configs; the README says
  what a build with no flags is and what a build that names its own sets.

#### Changed

- A cmdlet that refuses its arguments ends the command with a terminating
  error, as PowerShell's own parameter validation does, so `try`/`catch` and
  Pester's `Should -Throw` see it with no `-ErrorAction Stop`: an invalid
  pattern, `-Bytes` and `-Share` given together, `-Decode` with no `-Bytes`
  and the rest, and a search over a string whose match starts or ends inside
  a character, which needs `-InputBytes` or `-Path`. In 0.3.0 such a refusal
  was written as a non-terminating
  error and the command went on. An error about one input among many, a file
  that cannot be read or one a lens does not read, is still written and the
  rest are read.
- The axis cmdlets lex a text of 1 MB or more across the cores, as the
  commands do, and so read it as the same tokens.
- The orbit cmdlets read an input's orbits with each distinct text folded
  once, across the cores from 65,536 tokens, the same orbits and classes.
  Over 4 MB of logs `Measure-TrexOrbit` takes about 0.18 s against 16.8 s,
  with `-Fields` 0.17 s against 20.7 s, and with `-Fields -Grain Super` 0.55 s
  against 18.0 s.
- `Get-TrexDetection -Path` keeps an input's bytes as `trex detect` and
  `trex.detect(path=...)` keep them: in memory where they fit, else copied
  once into a spill file, never the file itself, and a member of an archive
  or another container is detected over the bytes it was read with, shared,
  where each was copied. A `TREX_SPILL` value the spill store does not take
  writes a read error for the file, naming the setting, where detection
  noted each reading the setting stopped.
- The module builds with PWRS 1.1.0 and `cargo pwrs` of the same
  release, `cargo install cargo-pwrs --version 1.1.0`. Trex.Token's
  default table names its columns, Kind, Text, Start, Length and Value,
  and `Format-List` shows SourceStart and SourceLength as well.
- From PWRS: a table aligns its columns of numbers to the right, as
  PowerShell's own tables do. -Debug shows verbose records and warnings, and
  -Verbose shows warnings, as a compiled cmdlet's do. An exception coming back
  through a write, as a later command's throw does, ends the command whatever
  -ErrorAction says. A hashtable parameter takes an `[ordered]` table or any
  other dictionary as it is, and `Get-Help` shows it as IDictionary. `$null`
  given to an optional parameter acts as if it were not given. Importing the
  module leaves Microsoft.PowerShell.Utility unloaded, and a copy of the same
  version bundled by another module gives way in place of failing.
- A match's `Captures`, and a finding's, list their registers in one order.
  They were filled in an order that changed from scan to scan, so the names
  of one pattern's matches read back in several orders in one session. On
  PowerShell 7 `Captures` is now the ordered hashtable PowerShell has from
  7.3 on, System.Management.Automation.OrderedHashtable, and its names read
  back sorted by name, as `Groups` lists the registers. It is a Hashtable
  still: `$m.Captures.name`, `.ContainsKey`, `-is [hashtable]` and a
  `[hashtable]` parameter take it as before, and only a script that
  compares its exact type, `$m.Captures.GetType() -eq [hashtable]`, reads
  otherwise there. Windows PowerShell 5.1 has no ordered hashtable, so there
  `Captures` is the PWRS runtime's Pwrs.OrderedHashtable, a Hashtable that
  keeps its names in the order they were set, and its names read back sorted
  by name on both.
- A Trex.Input made from a string, by New-TrexInput, `[Trex.Input]::new()`
  or a string handed to -Input, holds the caller's own string object, and
  the first operation that reads the input makes its text as UTF-8 and keeps
  it from then on, so making an input copies nothing. `Bytes` counts the
  string's UTF-8 bytes from its characters until the text is made, an
  unpaired surrogate as the three bytes of U+FFFD that the text holds.
- A string handed again to a cmdlet's -InputObject, by position or by name,
  or to a pattern's method, the same .NET object, is read through a
  Trex.Input of the module's own, so a script that
  makes no input shares kept readings as one that does. The module follows
  the order of the library's cache of plain buffers: the first call over a
  string of 2048 characters or more notes it and keeps nothing, the second
  call makes the input, holding the string's text, and its readings are
  kept, and every later call reads what is kept. A shorter string is read as
  before. At most 64 strings are noted, a string seen once giving way first,
  and the texts and readings stay under the limit Set-TrexLatticeMemory
  sets, the least recently read going first. The strings are noted in a
  ConditionalWeakTable, which keeps no string alive.
- A string piped to a cmdlet that reads text binds to a parameter of its
  own, `-PipedLine`, in a parameter set of its own and hidden from the syntax
  and from tab completion. PowerShell binds each record into one string the
  cmdlet reuses, as the module built with PWRS 1.0.0 bound `-InputObject`, so
  a pipe costs no more than it did there: over a 1 MB file's lines (data,
  prose and a log), against that build with the same build run again beside
  it, 5 rounds on PowerShell 7.7 and on Windows PowerShell 5.1, every row
  is within the second run's spread. On PowerShell 7.7 shipped and native
  and on 5.1, `$lines | New-TrexInput` takes x1.054, x1.065 and x1.008 of the
  time (the second run x0.945, x1.282 and x0.909), `$lines |
  Select-TrexMatch` x1.072, x1.021 and x0.966 (x0.972, x1.128 and x0.954),
  and `Get-Content | New-TrexInput` x1.025, x0.989 and x1.074 (x1.106, x1.258
  and x1.098). `-InputObject` takes a string by position or by name, held as
  the caller's own string object, and no longer takes the pipe: Get-Help
  shows it with no pipeline input, the first syntax line Get-Help shows is
  the piped set's, and a cmdlet given no input and no pipe asks for
  `-PipedLine`. A string piped in is read as its text and is not remembered
  by its identity.
- Measure-TrexMagnitude, -Stress, -Shape, -Flow, -Observation, -Spectral and
  -Seam over a string or a file, with no atom declared, read the field
  through the library's own form for plain bytes, which lexes across the
  cores where the module lexed on one. No result changes.
- A capture group that took no part in a match is `$null` in a match's and a
  finding's `Captures`, where it read as an empty string, and has no entry in
  `Groups`, which lists the registers that took part; a group that took part
  and matched nothing still reads as an empty string. Over `b`, the byte
  pattern `(a)|(b)` gives `Captures['1']` as `$null` and `Groups` holding `2`
  alone, and `(a*)b` gives `Captures['1']` as an empty string. A template
  still writes such a group as an empty string, as it writes one that
  matched nothing: `${1}` in -Format, in Edit-TrexText's -Template and in
  Group-TrexMatch's -Key, so there the two read the same.
- A scan of a string, a byte array or a file with no -Backend given, other
  than one through a Trex.Input, reads it by the library's plain scan, where
  it placed the scan between the cores and the device by what the host had
  measured. The plain scan never starts the device: it reads the lex it kept
  of a buffer handed to it again. No result changes.
- Get-TrexToken raises by what stopped the reading of an input: an
  InsufficientMemoryException where the system refused it memory and an
  IOException where it refused it a spill store, a spill file or the spill
  folder, both of the category ResourceUnavailable, and an
  ArgumentException, of the category InvalidArgument, where `TREX_SPILL`
  holds a value the reading does not take or the bytes do not read, each
  with the reading's words and the id TrexLens. The paths and values it
  reads for the tokens of a table, a record stream, an event stream or a
  JSON, XML or YAML text raise the same way. Each was a Pwrs.PwrsException
  of the category InvalidArgument, so in Windows PowerShell 5.1 a
  `catch [Pwrs.PwrsException]` no longer catches them; PowerShell 7 finds
  no type of that name for a script to catch. A catch of RuntimeException,
  of Exception or of no type catches them as before.

#### Fixed

- The scheduler's notes stay on the verbose stream of every runspace when one
  runspace removes the module. They were kept through hooks that ran at each
  import and removal, so one removal sent them back to the standard error for
  all. The hooks now run at the first import in a process and when the last
  runspace lets the module go.
- Select-TrexMatch -Follow refuses a pattern no match of which is final before
  its input ends, as the `trex` command does. It waited with no output until the
  file was replaced.
- Edit-TrexText, Protect-TrexText and Invoke-TrexRule -Follow read what a file
  gains that is not UTF-8 as they read the file's start, each ill-formed part one
  U+FFFD. They stopped with an error.
- Select-TrexMatch -Texture writes an error for a walked file it cannot read,
  as it does for any file it cannot read, and scans the other files. It passed
  over such a file without a word, since a file it could not read had no
  texture and so none of the textures asked for.
- Cmdlets in different runspaces read a `Trex.Input`, or a long string a script
  hands them again, at the same time. The input's text and the module's table
  of the strings it notes were each held behind a lock, so one call making the
  text of a long string kept the other runspaces' calls on long strings
  waiting until it finished.
- A pattern over an input past 4 GiB gives each match at its true offset,
  line and column: Select-TrexMatch, Protect-TrexText, a pattern's methods
  and a set of patterns read a raw search by the regex's own offsets, and a
  token pattern as a stream cut after line breaks. Offsets wrapped at
  4 GiB, and a token pattern's scan of such an input ended asking for
  16 GiB. The input's log entries are not read there.
- Select-TrexMatch over a file past 4 GiB with no line break finds its
  matches in bounded memory, a pattern anchored to a line's start or end
  too, under declared shapes and kinds: over 4.5 GB of zero bytes with
  `-Binary` it gives the match at
  4,500,000,000, where the stream kept the whole line.
- Several patterns, from `-Pattern` or `-PatternFile`, followed or read
  through a stream scanner, find every match a scan of the whole input
  finds where one pattern's match is inside another's, and where a pattern
  is read under the file's declarations or names a library kind; over a
  file past 4 GiB with no line break they find their matches in bounded
  memory.

### Documentation

#### Added

- The Units page reads each unit of a layer against the others on every
  surface: its echo under each key and its shape, the cuts on either side of
  it, and what it holds of the layer below, with the data model and the
  algorithm.
- The Relation page has a section on references: the three claims a
  number makes, the links and chains of records, the matches chance alone
  gives, and an example on each surface; its data model lists
  `SelfRefField`, `Claim` and `SelfRefProfile`.
- The magnitude page teaches `--numbers` on every tab: the finest place,
  the step and the leading digits against the law, with the number profile
  in its data model; and the numbers of a lens, with the kinds of unit and
  the bits the integers use.
- A how-to, Join inputs in time: the caption words shown over silence,
  the orders a database deadlock came within a second of, each log read
  in its own zone, and captions placed on a log by an instant. The
  Pattern syntax page has a section on time: the units each input has,
  the relations, the reach, how a stream is named with its offset and
  zone, the layered rule and the keys. The Rust reference lists the
  timeline module.
- The Orbit page has a section on the widths of the case group: what each
  folds by, how they nest, the Unicode version the foldings are of, and an
  example on each surface. The Pattern syntax page says what `(?i)` and
  `(?ia)` fold in a byte-pattern and names the widths wherever it lists the
  groups.
- The Detection page's UTF-16 text section says when bytes are read as
  UTF-16, with a mark or without, and how the fused reading was fitted
  and measured; the Architecture page's module map gains `measured`.
- The crates.io page shows a README of its own, `README.crates.md`: what TREX is,
  the dependency line, a Rust example, the command, the feature flags and
  the requirements, with the GitHub README linked for the rest.
- On the docs site the TREX syntax in every pattern argument, pattern file
  and shape is colored in light and dark: atoms, literals, registers,
  back-references, predicates, anchors and lenses, operators and
  byte-patterns, each in its own color. `wiki/pattern_slots.py` lists the
  strings in each code block that are TREX text in
  `wiki/data/pattern_slots.json`, and the docs build fails when that list
  is out of date.
- A new page, TREX and regex, compares the regex commonly used for
  everyday jobs with the TREX pattern for each, and works through four
  jobs in full for the command line, Rust, Python and PowerShell, each run
  in a test: error lines filtered by network and by duration in any unit,
  one address written two ways, a function call with nested calls, and
  `(a+)+b`, timed in Python's `re` and PowerShell's .NET regex. A table in
  the README's Why TREX section sums up the four.
- A tutorial chapter, Your own atoms, follows one log from an error code
  the lexer splits to a tested, shared library: a shape, a test line, a
  kind, a `let` with captures and a `fields` line, an exception and its
  frames as one record, a folder of pattern files tested in CI, and a
  shape the pattern builder proposes.
- A how-to, Custom atom recipes, declares atoms TREX does not ship for
  what people often search for: ICD-10 codes, US ZIP codes, Social
  Security numbers, UK and Canadian postcodes, GitLab, npm and Hugging
  Face tokens with a rule, AWS ARNs, Python traceback frames, Apache
  access lines and syslog headers ported from Grok, and hashtags, each on
  every surface and run in a test.
- The Rust reference lists `lexer::lex_as` with its two profiles,
  `supertokens_as`, `planar` and `raster`, and says which `Profile` is
  which; docs.rs shows an example of each, run as a test.
- The records reference shows tokens read through a lens on the command
  line, in Rust, Python and PowerShell, with the lenses TREX ships and
  what each form of a lens expression means. The Python and PowerShell
  references list `lens=` and `-Lens`.
- A new reference page, Detection, lists every type `detect` names, what
  confirms each, the regions it finds and how base64 is told from a name,
  with an example on the command line, in Rust, Python and PowerShell,
  each run in a test. Its section on detection as the default reading
  says how a token listing reads through `detect`, what the notes and the
  warnings say, and which files are refused. The README lists detection,
  and the CLI, Rust, Python and PowerShell references list `detect`; the
  PowerShell module counts 52 cmdlets.
- The Detection reference gains a Categories section, the fourteen
  categories with what each holds and the types in it, and a Fields
  section, the field names each category documents and how a field is
  written on each surface; its types table names each type's category,
  its examples show the category and the fields on every surface, and the
  CLI, Rust, Python and PowerShell references list them.
- The Detection reference's Regions section says how the regions
  partition the input, how a region inside another is listed, how far
  text behind a byte order mark runs, and what the bytes between regions
  read as, with an example of a payload inside an object; its examples
  show the partition on every surface, and the types table says what a
  strict decode as UTF-16 needs.
- The Detection reference's types, categories and fields tables carry
  `zlib` and the `gzip` lens with `decoded_bytes`, `window` and `level`;
  the records reference lists the `gzip` and `zlib` lenses and says how a
  reading's error names each lens's reason; the Rust reference lists the
  `inflate` module.
- The README's Building and testing names `tools/fetch_corpus.py`, which
  pulls the real-file corpus the detection test reads into
  `target/corpus`: the file-type fixtures, the smallest valid files, the
  PRONOM skeleton suite and the FLAC test files, each pinned by commit or
  release and checked by its SHA-256; `tools/corpus.tsv` says what each
  of its 1,949 files is by its source's own naming, and the test fails
  naming the script where the corpus is absent.
- The pattern-file reference gains a Lenses section on `lens` and
  `test lens` lines, with an example on the command line, in Rust,
  Python and PowerShell, each run in a test, and the CLI, Rust, Python
  and PowerShell references list what reads and tests a declared lens.
- The records reference gains a section on listing lenses, with an
  example on every surface, each run in a test; the CLI reference
  documents `trex lenses`, and the Python, Rust and PowerShell
  references list the listing and the declaring calls.
- The pattern reference gains a Structured data section: the `json` and
  `jsonl` cuts, the tokens and units of a JSON text, the atoms and anchors
  that read them, how a match spans a unit, and the measurement against
  Python's json module. The records reference lists the two lenses, and
  the Detection, CLI, Rust, Python and PowerShell references list `jsonl`,
  a token's path and the JSON units.
- The Structured data section reads tables too: the `csv` and `tsv` cuts,
  the `/row/column` path, how the header is read from the columns, and
  the measurement against Python's `csv` module; the Detection reference
  says how a table is found and gives its `header` field, and the records,
  CLI, Rust, Python and PowerShell references list the lenses and a
  table's path.
- The Structured data section reads XML too: the `xml` cut, its kinds,
  the XPath a token has, the internal subset, each entity reference kept
  as written with its entity's replaced length summed, an entity outside
  the file named in a warning, XML 1.1 and the forms that
  read elements and attributes, and the measurement against Python's
  `xml.etree` over the W3C XML conformance suite and the corpus. The
  Detection reference gains a Declared encodings section, on how a
  declaration is found, the encodings TREX decodes and how the claim a
  name makes is measured, and gives the `xml` type and its fields; the
  records, CLI, Rust, Python and PowerShell references list the lens, an
  XML token's path and the XML units. The PowerShell Unit reference lists
  the JSON and table fields as the Python one does.
- The Structured data section reads YAML too: the `yaml` cut, its kinds,
  a scalar's type by its tag or the core schema, the JSON Pointer led by a
  document's number, the forms that read anchors, aliases, tags and the
  YAML units, and the measurement against the YAML test suite and PyYAML.
  The Detection reference gives the `yaml` type, how a stream is found to
  be YAML, and its fields; the records, CLI, Rust, Python and PowerShell
  references list the lens, a YAML token's path and the YAML units.
- The pattern syntax reference gains Meshes: the `stl`, `ply` and `gltf`
  lenses and the `mesh` cut, the `value` kind, the `face`, `vertex` and
  `element` units with their fields by name, a GLB's parts and an STL's
  welds as members, and the refusals. The Detection reference gives the
  `model` category, its types and fields, the GLB and STL members under
  Archives, and the registry's Model type in `model`; the records, CLI,
  Rust, Python and PowerShell references list the lenses, a value token
  and the mesh units.
- The pattern syntax reference's Structured data gains DICOM: the `dicom`
  cut, its tokens and units, a token's path of keywords and item numbers,
  a tag step's three forms, and how the reader is measured against pydicom.
  The Detection reference gives the `dicom` type's lens and fields; the
  records, CLI, Python and PowerShell references list the lens, a DICOM
  token's path and the DICOM units, and the Rust reference the `dicom`
  module.
- Choose a backend has a section on capping the CPU's instruction set with
  `TREX_CPU_MAX` and `TREX_CPU_EXTRAS`, and the Architecture page's rows
  for `isa` and `byte_simd` name the rungs.
- The pattern syntax reference gains A raw search: how each surface asks
  for one, what it takes beyond a byte-pattern between backticks (`^` and
  `$` at each line with `(?m)` and `(?s)` on, capturing groups, lookaround
  with a bounded lookbehind, back-references, atomic groups and possessive
  quantifiers), the longest end and the decoded read, with an example on
  the command line, in Rust, Python and PowerShell; the byte-pattern parse
  errors and the regex comparison point to it. The tutorial chapter Beyond
  regex gains When a regex is the job. The CLI reference lists `--bytes`,
  `--decode` and `--longest-end`, and the Python reference `bytes=`,
  `decode=`, `longest_end=` and `Match.longest_end`. The README lists the
  raw search and `trex grep`, and its commands table gains `grep`,
  `resident`, `detect` and `lenses`, 34 commands in all. On the docs site a
  raw search is colored as a byte-pattern, `examples/patterns.rs` runs six
  raw searches against the engine, and docs.rs shows `parse_bytes` with an
  example, run as a test.

#### Changed

- The documentation names the project TREX (Token Regular EXpression):
  the docs site, the READMEs, the CHANGELOG, docs.rs, the PowerShell help
  and Python's help(). The program you type is written `trex`.
- On the docs site a console, PowerShell or Python session shows each
  command highlighted in its language and its output as output, and every
  Rust example is highlighted. The docs build fails on a code block the
  highlighter cannot read.
- The pattern syntax reference lists every byte-pattern escape in a table,
  with what it matches and whether a class takes it, the control escapes,
  `\xHH`, `\x{...}`, `\b` and `\B` among them, gives the flags, the POSIX
  names, what `[A-z]` holds and the parse errors, and its regex comparison
  table says where a regex's `(?i)`, `\b` and `\x41` go; Trex and regex
  says which of a regex's escapes a byte-pattern takes. The custom atom recipes
  write the token, ARN and hashtag shapes with the shorter classes:
  `npm_[\a\d]{36}`, `hf_\a{34}`, `#\a\w{0,138}`.
- The README, the tutorial chapters Beyond regex and Your own atoms, the
  pattern files reference, the how-to Declare your own atoms, Python's
  help for `Library.shape`, PowerShell's help for
  `Register-TrexAtom -Shape` and the `bytepat` module docs on docs.rs say
  what a byte-pattern holds: the escapes, classes with POSIX names, and
  that it always matches the whole token. The README counts six
  tutorials, 40 how-to guides and six explanations.
- The rolling context's reference, the architecture explanation, the
  PowerShell types reference and the docs.rs pages of the context, profile,
  raster and supertoken modules call the levels the axes fold at grains:
  the context folds at the token grain and, one grain up, over the
  supertokens.
- The PowerShell types reference and the module's help say that a match's
  `Groups` lists its registers sorted by name, capitals ahead of small
  letters, which is what the module does and did in 0.3.0. They said it
  lists them in the order the pattern writes them; that order is the
  pattern's `CaptureNames`.
- The Python reference and Python's help say that a match's `captures`,
  and a finding's, list their registers sorted by name, capitals ahead of
  small letters, which is what the module does and the order PowerShell's
  `Captures` and `Groups` give; `capture_names()` gives the order the
  pattern writes them in.
- The docs site and the docs.rs pages use the same plainer words: has,
  contains or is in where they said holds, match where they said agree,
  and separately where they said apart.
- Every table cell and list item on the docs site and in the READMEs starts
  with a capital letter, and each description ends with a period. The type
  names in the PowerShell reference's tables are written as code, `string`,
  `long`, `switch` and the rest, and a column whose header began a sentence
  its cells finished is named for what its cells say, as "What it does" in
  the README's commands table.

## [0.3.0] - 2026-10-05

### Every surface

#### Breaking

- The unit above the token is called a supertoken everywhere: a template's
  `${@construct}` is `${@super}`, an explanation reads `call supertoken at
  depth 0`, and the axes a refused template lists name `super`.
- Bare `@seam` and `@seam:super` do not hold at the input's first unit, as
  `@seam:byte` and every written cut do not; they held there before.
- The pair field's bound of a cut is the mean `log2 g` over the pairs of
  units straddling it, in bits per pair, where it was their sum. A cut near
  either end of the input, which fewer pairs straddle, reads on the scale
  every other cut reads on, so `@bound` and `--record bind:Q` no longer
  favor the input's ends; on a short log the weakest cuts are its odd lines
  where they were its first and last tokens. A cut more than eight units
  from both ends keeps its order, and a bound written in bits
  (`@bound<=-1b`) reads per pair.
- A run of more than 32 hex digits at a length no digest has lexes as one
  `hex` token; it lexed as a word, a number and a word, or base64. `hex` is
  a built-in atom name, so a declaration named `hex` is refused. A declared
  kind's code is 34 and up, and an index an earlier TREX wrote reads as
  absent until `trex index` writes it again.

#### Added

- A `hex` token kind, `\{hex}`: a run of more than 32 hex digits holding a
  hex letter at a length no digest has, as a key, a dump or a digest of
  another size is written; 32, 40 and 64 digits stay `\{hash}`. It is
  painted red and underlined with the other alarm kinds, a scan for
  `\{hex}` over an input with no such run answers without lexing, and the
  GPU matches it as the CPU does.
- A written cut on `@seam` and `@ambiguous`: `@seam>k`, `@seam:byte>=k` and
  `@seam:super>k` keep the cuts whose strength is more than `k`
  standard deviations above the input's mean, or at least `k`;
  `@ambiguous>k` and `@ambiguous:token>=k` the points whose disagreement
  passes `k`, from 0 to 1. An explanation repeats the cut as written (`on
  at a token cut >0.5`) and holds it in a `cut` piece, `${@seam.cut}` and
  `${@ambiguous.cut}`.
- `TREX_REQUIRE_CUDA=1` fails a build for Windows or Linux whose CUDA kernel
  did not compile, naming why; without it such a build warns and runs on the
  CPU. TREX's own release builds set it.

#### Changed

- A number written with an exponent (`6.02e23`, `2.5e-4`), a `0x`, `0b`
  or `0o` prefix (`0x3e8`), or `_` before each further group of three
  digits (`1_000_000`, `0xFFFF_FFFF`) lexes as one number token on every
  surface and the device; it lexed as a number and the word after it.
  Magnitude reads it at its value's scale, so `6.02e23` reads 23.78 where
  it read 0.78, and `\N` predicates, typed values, aggregates, the
  `numeric` orbit group and a tree index read its value. A comma still
  separates, so `1,000` is three tokens, and a form with a letter, digit
  or underscore right after it (`1e3a`, `2024_01_02`) lexes as before.
  Readings of any input holding these forms change.
- A number's exact value is held as its digits and a power of ten, so a
  huge one costs a comparison, a sort or a key what its written digits
  cost, and prints in that form where writing it out would put more than
  21 zeros past its digits: `1e999999` prints as `1e999999` in a `--json`
  value, an aggregate and an orbit or echo key, as does a number written
  out with 22 or more trailing zeros.
- A declaration takes every line a pattern file holds, `fields` and a
  rule's `fix`, `meta`, `files`, `unless`, `record`, `record-start` and
  `record-span` among them, and removing an atom takes the lines declared
  that add to it. A `test` line declared on its own is no longer listed as
  an atom.
- SARIF output declares its columns as `"columnKind": "unicodeCodePoints"`,
  which SARIF 2.1.0 requires of a run holding results.
- Of two contested points closer than the observation's minimum gap, the
  stronger is kept, a tie keeping the earlier; the first was kept before.
  The strongest point is always kept, and a higher threshold removes only
  points below it.
- A shape template region ends at its last token whose kind matches the
  kind one period before.
- Region classification (`trex spectral --classify`, `scan --files
  --texture` and the `--texture` filter, `Measure-TrexSpectral -Classify`
  and `trex.axes.spectral(classify=True)`): a region is a blob where base64,
  hash and hex tokens and high-entropy runs cover more than half of it, and
  otherwise a table only where template runs holding a kind other than a
  word cover more than half of it. A run repeating every one or two tokens
  counts toward a table only where its lines hold about as many tokens as
  each other, so a column of numbers one to a line is a table and a
  paragraph of clauses and commas is not. A paragraph whose words repeat
  reads as prose, and base64 of English text as a blob, on one line or
  wrapped.
- The shape axis reads a word's case and length from its characters, so
  `Επειδή` is Pascal as `Whereas` is and a Korean word of two syllables is
  short, and a punctuation token's glyph is its whole character, so `、` and
  `。` are two classes and echo's structural-rhyme keys print them; it read
  ASCII case, length in bytes and the glyph's first byte. Shape classes,
  periods, templates and change points, the context axis and echo's keys
  change on text outside ASCII; ASCII text reads as it did.
- A spectral change point also marks where a span's texture gives way to
  the texture before it, so a line of code in the middle of a sentence has
  one at each edge (`trex spectral --segment`, `\F{onset}`, the regions of
  `--classify`, `Measure-TrexSpectral` and `trex.axes.spectral`). The exit
  is at the first of twelve bytes in a row on which the recent reading
  stays close to the texture the span interrupted; before, a span shorter
  than the reader's slow clock had an entry and no exit, and the regions
  after it read as one with the span.
- The spectral change-point threshold's running mean and deviation take
  each byte's departure only up to three deviations, so a divergence that
  rises over many bytes, as code inside Chinese, Japanese or Korean prose
  does, no longer lifts the threshold ahead of itself; such a span was
  often given no change point at all. Change points move on most inputs,
  and plain text holds a few more of them.
- The CUDA kernel compiles with an `nvcc` of CUDA 12.0 or later; with an
  older one the build warns, as it does with none, and runs on the CPU.
  TREX's releases are built with CUDA 12.0, and their kernel loads on an
  NVIDIA driver of the 525 series or later.
- Release builds of the `trex` binary and the Python extension use no
  link-time optimization, and the PowerShell module uses thin link-time
  optimization. Measured against fat link-time optimization under Windows
  on an AMD Ryzen 9 7900X, the binary is 3% smaller and scans in the same
  time, and a scan takes 11% less time in the extension and 6% less in the
  module.
- Error messages, help text and `--explain` readings use plain wording.
  Messages a script may match read: a `~k` group's count "must be less than
  the number of atoms"; "an orbit scope cannot be nested inside another"; in
  a `test` line, "`in` goes between the span ... and the text it is read
  from"; an empty mark "holds no text, so nothing places the field"; a
  template field "is one value and takes no .PIECE after it" or "is not a
  reading AXIS gives; it gives ..."; and `@order` on the first timestamp
  "the first timestamp, with nothing to compare with".

#### Fixed

- The pair field's first unit, with nothing before it, reads no strain and
  no bound: `@strain` and `@bound` hold nowhere there at any grain,
  `--explain` says there is nothing before it to strain against, a
  percentile is taken over the units that have a reading, and `--record
  bind:Q` cuts at the weakest Q% of those. Both read zero there before, so
  `@bound<10` held at the first token of most code files.
- A byte-pattern refuses a backslash before a letter other than `d`, `D`,
  `w`, `W`, `s`, `S`, `p` and `P`, `(?` at the start of a group and a
  backslash inside a class, each a parse error naming it, in a shape and
  between backticks. They parsed as other characters before: `\x00` was the
  characters `x00`, `(?s:.)` the characters `?s:` then one more, and
  `[\x00-\xff]` a class of punctuation, digits and capitals.
- Prose in a script written outside ASCII reads as prose: the spectral
  texture readings (`--classify`, the `--texture` filters, `-Classify`,
  `classify=` and `\F{texture:...}`), observation's byte grain and
  `resonator::over_bytes` read their bytes as UTF-8. A letter outside ASCII
  is a letter on each of its bytes, any other character outside ASCII
  counts once by its class, so `’` weighs what `'` does, and only a byte
  that is not part of a well-formed character is read apart. They read
  Cyrillic, Greek, Chinese and Japanese prose as a blob before, and the
  accents inside Latin words as foreign bytes. The texture readings'
  entropy gates rise with the share of bytes inside multi-byte characters,
  whose bytes carry more entropy than the text they spell. Readings of any
  text outside ASCII change; ASCII text reads as it did.
- The lexer's blob gate takes the same share into account, so a Chinese or
  Japanese sentence lexes as words and punctuation; a sentence of a real
  Chinese document collapsed into one opaque `other` token, and no scan
  could find a word inside it.
- The region classification reads Arabic, Chinese, Greek, Japanese, Korean
  and Thai prose as prose; it read the Universal Declaration of Human Rights
  in each as a table, since their words were in one or two shape classes
  that repeat at any period. Base64 wrapped at 76 columns, digests one to a
  line and PEM certificate bundles read as a blob; they read as a table, one
  token kind repeating line after line.
- The Windows and Linux Python wheels, the Linux binary and the PowerShell
  module's Linux native carry the CUDA kernel, as the Windows binary and the
  module's Windows native did; they ran every scan on the CPU. The macOS and
  FreeBSD ones run on the CPU, since NVIDIA ships no CUDA toolkit for either.

### Command line

#### Breaking

- Flags take the name their other surfaces already use: `trex echo --super`
  is `--structure`, `trex echo` and `trex shape --orbit G` are `--group G`,
  `trex orbit --match` is `--same-as`, `trex relation --gauge` is
  `--canonical` and prints its section as `canonical form
  (alpha-equivalence)`, `trex spectral --code-classify` is `--classify` and
  the old `--classify`, the texture timeline, is `--timeline`, and `trex
  seam --grain` is `--grain-separation`.
- `trex flow` takes `--signal magnitude|stress|length` in place of `--over`,
  and its header reads `trex flow (signal magnitude)`, as Python's `signal=`,
  PowerShell's `-Signal` and the report's `signal` field name it.
- A flag a command does not take is refused by name; the commands read it
  as a file name, a pattern or a text before. A path that begins with a
  dash goes after `--`.
- `trex templates --json` writes `readable` in place of `template`, and
  `novel` as `true`, `false` or `null` without `--against` in place of
  `"mark": "shared"` or `"novel"`.
- `--show-skipped` and `--explain` without `--interactive` are refused on
  `trex rewrite`, as `-ShowSkipped` without `-Interactive` is; they did
  nothing before.

#### Added

- `trex tokens` lists each token of a file or `--text` string as
  `[start..end] kind "text"`, or as JSON with each token's value, and
  `trex escape TEXT` prints the pattern that matches TEXT literally.
- Every command answers `-h` and `--help` with its own usage on the
  standard output and exits 0, and `--` ends the flags, so a path, pattern,
  template or text that begins with a dash goes after it.
- `--kind 'NAME = PATTERN'`, `--let 'NAME = PATTERN'` and `--declare LINE`
  beside `--shape` and `--shape-after` on every command that takes
  `--lib`: `scan`, `count-by`, `top`, `uniq`, `redact`, `infer`, `rewrite`
  and `tokens`, the last two gaining `--shape` and `--shape-after` too.
  Each declares the pattern file line it stands for, read in order with
  `--lib`.
- `--lib DIR` and `trex lib --test DIR` read a directory as every `.trex`
  file under it, in path order.
- `--pN` on `count-by`, `top` and `uniq` asks for any percentile, `--p0`
  through `--p100`.
- `--keep-count` on `scan --follow -m`: a followed file truncated, replaced
  or removed keeps its count.
- `-v` takes `-A`, `-B` and `-C`, printing the lines around each line it
  selects as `grep -v` does.
- `trex grammar --segment TEXT --dict FILE --list` prints each tiling the
  grammar accepts with its words, its best parse's probability and its
  parse count, most probable first.
- `trex templates` takes `--lib` and the declaration flags for its
  `--record-start` and `--record-span` patterns, and its `--json` carries
  `covered`, the records that had a template.
- A redaction is reviewed as a rewrite is: `trex redact --interactive`,
  `-U`, `--show-skipped` and `--explain`.
- `trex rewrite -m N` rewrites the first N matches of each input, with
  `--keep-count` under `--follow`.
- Every axis's own threshold is a flag named as its configuration field:
  `magnitude --jump-threshold` and `--outlier-sigma`, `stress
  --peak-min-depth` and `--fracture-min-depth`, `flow --window` and
  `--steady-band`, `observe --contested-threshold` and
  `--contested-min-gap`, `spectral --cp-threshold`, `--cp-floor` and
  `--cp-min-gap`, `shape --template-strength`, `echo --max-period-cv` and
  `seam --cut-threshold`.
- `trex flow --grain token|super` and `--analytic`, every unit's amplitude,
  phase and frequency with the filter's latency, and `trex observe --grain
  byte|token|super`.
- The axis commands that read tokens take declarations: `--lib`,
  `--shape`, `--shape-after`, `--kind`, `--let` and `--declare` on
  `magnitude`, `stress`, `flow`, `observe`, `relation`, `echo`, `orbit` and
  `shape`. `observe` reads them at the token and supertoken grains and
  refuses them at the byte grain.
- `trex gravity` reads the pair field at the token, byte or supertoken
  grain: every unit's strain and the bound of the cut before it in bits,
  each with its percentile among the input's readings, and its type's
  gravity class; the units under the most strain and the cuts held together
  least (`--top K`); and each gravity class with its types. It quotes a
  byte or a type where a summary line or a class list names it (`'a'`,
  `','`, `'\n'`, `'Punct ,'`), and `--field` gives every unit.
- `trex context` reads each token against a context, the fold `\N{>+1:F}`
  names (`--fold window|unit|units|enclosing|echo|regime|phase|key`): how
  many tokens it folds and each axis's reading over them, with the record
  period and its live periods, and each supertoken's role and how far the
  lower grains' nearest boundaries are from its start (`--period`,
  `--agreement`); `--token-window` and `--unit-window` set the windows.
- `trex seam --field` prints the strength of a cut before each byte, `str=`,
  and `--json` carries it as `boundary`, as `Measure-TrexSeam -Detail` and
  `trex.axes.seam(detail=True)` give it.
- `trex shape --classes` prints each token's period strength, which
  `--template-strength` is set against, as `str=` beside the period, and
  `trex shape --json` carries every token's frame (its span, class, period,
  period strength and novelty) with the dominant period and its strength.

#### Changed

- `trex scan`, `head`, `tail`, `lines`, `templates` and `infer` print their
  `--help` on the standard output and exit 0.
- The command line declares `--lib` and the declaration flags through
  `trex::Declarations`, as Python's `trex.Library` and PowerShell's
  `Trex.Library` do: a refused declaration reads as it does there
  (`line 1: ...` in place of `token shape "...": ...`), and a pattern file
  named twice to `--lib` or `trex lib --test` is read once; it was refused
  before.
- `count-by`, `top` and `uniq` pass over a file holding a NUL byte as a
  scan does, refusing one named alone, unless `--binary` asks for it; they
  counted such a file's matches before.
- `trex templates` refuses a file holding a NUL byte named alone, as a scan
  does, failing with its name; it mined nothing from it before.
- A review's notices name the command reviewing: `trex scan --fix -i` and
  `trex redact -i` say `trex scan:` and `trex redact:`, where every review
  said `trex rewrite:`.

#### Fixed

- The Windows binary is built for any x86-64 CPU and picks its wide kernels
  at run time, as the other binaries, the wheels and the module do; the
  0.2.0 one was built for the AVX-512 CPU of the machine that built it.
- `trex rewrite --gpu` with `--in-place`, `--dry-run` or `--interactive`
  found its matches on the CPU and said nothing; it finds them on the
  device, and says what ran once a run, as a rewrite to the standard output
  does.
- `scan --rules` with `--count` or `-l` over `--tail` stopped with a panic
  at the first finding; a rule's message is placed only when it writes its
  match's position, and the lines and offsets before the tail are counted
  only then.
- A context side given a count beside a side naming a record unit keeps
  its count: `-B block -A 1` prints one line after the match, and
  `-B 1 -A block` one line before it; the command line printed the unit's
  side alone, as PowerShell's `-Context block, 1` did not.
- An axis listing `--limit` cuts says how much it cut, `... (+N more
  tokens; raise --limit)`, as the usage and the command reference say:
  `magnitude`, `stress` and `flow --field`, `flow --analytic`, `echo
  --field`, `relation --edges` and `--field`, `shape --classes`,
  `spectral --bands` and every `orbit` listing cut in silence. `trex
  spectral --bands` printed `... (+N more frames)` after every frame of an
  input of more than 256, and `relation --field --limit N` counted against
  N the tokens outside every bracket it does not print.
- `trex echo` refuses `--group` with no group after it, as `trex shape` and
  `trex orbit` do; it read the keys exactly and said nothing.
- The usage of `trex shape`, `trex echo` and `trex orbit` names every group
  `--group` takes, `e8` and the typed relations such as `subnet/24` among
  them; each command took them all while its usage named four, ten or
  eleven.
- A value past a double's range prints exactly in natural-spelling JSON
  (`--values natural`), `1e400` for a 1 and 400 zeros; it printed `inf`,
  which is not JSON.
- `trex spectral --classify` starts a region's preview at the start of the
  character holding the region's first byte and ends it before a character
  the 28-byte cut would split; it printed a split character's bytes as
  U+FFFD.

### Rust

#### Breaking

- `gravity::strain`, `gravity::binding` and `Readings::strain` and
  `binding` give `Option<f32>`, `None` at the first unit, which reads no
  strain and no bound.
- `ReportAt` carries the match's `offsets` in the surface's unit in place of
  a byte `base`, and `RuleScan::stream` and `SharedRuleStream::new` take the
  unit a surface counts in and how many of it come before the stream.

#### Added

- `trex::aggregate`, the table `count-by`, `Group-TrexMatch` and Python's
  `group_by` build: `Table`, `columns`, `Order`, `Row`; and
  `PatternSet::capture_names` and `capture_kinds` across a set's members.
- `trex::declarations` (`Declarations`, `pattern_files`), the declarations
  PowerShell's `Trex.Library` and Python's `trex.Library` hold;
  `trex::review`, the review every `--interactive`, `-Interactive` and
  `review=` runs; `ShapeSet::kind_name`;
  `trex::window::read_file_with_chars`; and
  `trex::rule_scan::SharedRuleStream`.
- `trex::Engine`, `trex::Ran` and `trex::scan_engine`, the one place the
  command line, PowerShell and Python choose how a scan runs: a forced
  device, the dual-grain pipeline, chunks, or the routed backend.
- `trex::stats` (`ScanStats`, `Route`, `Counting`), one count of what scans
  read and found, which the command's `--stats`, PowerShell's `-Stats` and
  Python's `trex.scan_stats()` all read.
- `trex::EditStream`, the edit of a followed file every surface runs, and
  `trex::rewrite::edits_by`, the edits every surface rewrites a file with.
- `trex::encoding::OffsetUnit`, `Offsets` and `char_start`, a UTF-8 text's
  offsets counted in bytes, code points or UTF-16 code units;
  `trex::files::LineCursor`; `LineIndex::counting` and `offsets`; and
  `RuleScan::messages_read_place` and `messages_read_offsets`.
- `trex::encoding::complete_prefix`, how much of a piece of UTF-8 ends on a
  whole character.
- `trex::report::grep_lines` and `GrepLine`, the lines a grep selects and
  carries as context; `Context::lines` and `any`; `untouched_lines`; and
  `covers_its_line`, what `-x` keeps.
- `Grammar::segment` returns each tiling a grammar accepts as a `Tiling`.
- `gravity::Readings::span_of`, `types`, `type_label`, `class_of`,
  `most_strained`, `weakest_cuts`, `classes` and `reading_of`, with
  `GravityClass` and `UnitReading`.
- `context::Contexts` and `context::Fold`, and `SeamProfile::mean_strength`.

#### Changed

- `resonator::analyze_symbols` normalizes its power by the symbols that
  advanced the bank, so a code past the alphabet changes nothing; it
  counted in the stream's length before.

#### Fixed

- `context::relate_bytes` builds every axis field its folds read, so its
  observation, seam and flow readings are no longer empty.

### Python

#### Breaking

- `trex.templates()` takes `cut=` in place of `rare_under=`, takes its text
  as `text=` or `path=`, and gives `novel` in each dict.

#### Added

- `trex.Library` (`shape`, `kind`, `let`, `declare`, `include`, `remove`,
  `clear`, `test`, `rules`, `Library.shipped()`) and `trex.tokens()`; rules
  with `lib.check()`, `lib.fix()` with `review=`, `lib.follow()`,
  `trex.sarif()`, `trex.findings_json()`, `Finding.github()` and
  `Finding.format()`, and `trex.TrexWarning` for the notices beside a
  result.
- `Library.load`, `include` and `lib=` take a directory, read as every
  `.trex` file under it in path order, and `remove(dir)` takes out every
  file imported from under it.
- `trex.axes`, a function an axis - `magnitude`, `stress`, `flow`,
  `observation`, `relation`, `spectral`, `seam`, `echo`, `orbit` and
  `shape` - each giving a report with every field of PowerShell's
  `Measure-Trex` report, its texts in the input's type and its offsets in
  the input's units.
- `trex.axes.gravity()` reads the pair field at the token, byte or
  supertoken grain: every unit's strain and the bound of the cut before it
  in bits, each with its percentile among the input's readings, and its
  type's gravity class; the units under the most strain and the cuts held
  together least (`top=`); and each gravity class with its types.
  `detail=True` gives every unit.
- `trex.axes.context()` reads each token against a context, the fold
  `\N{>+1:F}` names (`fold=`): how many tokens it folds and each axis's
  reading over them, with the record period and its live periods, and each
  supertoken's role and how far the lower grains' nearest boundaries are
  from its start.
- Every axis's own threshold is a keyword named as its configuration field
  in snake case (`jump_threshold=`), as the command line's flags are.
- `grain=` and `analytic=` (`AnalyticFrame`) on the flow reading, and
  `grain=` on the observation reading: a flow report carries `grain`,
  `units`, `latency` and `analytic`, an observation report `grain` and
  `units`, and an observation frame the `text` of its unit.
- `trex.axes.observation(lib=)` joins the other axes' `lib=`; the
  observation reads declarations at the token and supertoken grains and
  refuses them at the byte grain.
- `ShapeFrame.period_strength`, each token's shape period strength, which
  `template_strength=` is set against.
- `Pattern.group_by()` and `distinct()`, and the same on a `PatternSet`,
  over a text or the files `path=` names, with sums, exact averages as a
  `Fraction`, least and greatest values and percentiles by register.
- `Pattern.grep()`, an iterator of `Line` (`path`, `number`, `text`,
  `is_match`, `matches`) over a text or the files `path=` names: the lines
  a match starts on, or with `invert=True` the lines none touches, with
  `before=`, `after=` and `context=` lines around them, a count or a record
  unit's name, `whole_line=`, `max_count=`, windows, the walk's switches and
  `backend=`.
- `trex.follow(pattern, *paths, from_end=True, max_count=None,
  keep_count=False, lib=None)`, each match of a pattern as the files grow,
  its file in `Match.path`, as `scan --follow` prints them.
- `keep_count=` where a follow takes `max_count=`: a followed file
  truncated, replaced or removed keeps its count.
- `trex.query()`, the record query of `scan --all`, `--any`, `--none`,
  `--at-least` and `--not` and `Find-TrexRecord`, over a text or files, with
  `unit=`, `record_start=` and `record_span=`, giving a `Record` (`path`,
  `line`, `start`, `end`, `byte_start`, `byte_end`, `text`, `patterns`) for
  each record kept.
- `trex.templates()` mines the files `path=` names as one stream, marks
  each template against another input's with `against=`, a text or a path,
  keeps the novel ones with `novel=True` and the rare ones with
  `rare=True`, groups records with `unit=`, `record_start=` and
  `record_span=` read under `lib=`, and takes `hidden=`, `no_ignore=` and
  `binary=`.
- `Pattern.redact_file()` and `redact_diff()`, with `review=` on
  `redact_file()`, so a redaction is reviewed as a rewrite is;
  `Pattern.diff()` and `rewrite_file()` take files and directories walked as
  `trex.files` walks them, `max_count=`, `backend=`, `head=`, `tail=`,
  `lines=`, `unit=`, `hidden=`, `no_ignore=` and `binary=`, and
  `rewrite_file()` takes `review=`, `show_skipped=` and `explain=`;
  `trex.Change.explanation`; `trex.follow_lines()`, `trex.follow_rewrite()`
  and `trex.follow_redact()`, what `trex tail -f`, `rewrite --follow` and
  `redact --follow` print.
- `Match.format(template, input)`, a report template rendered at a match as
  `scan --format` renders one, `${@axis}` among its fields; and
  `Match.path`, `line`, `column`, `pattern` and `kind(name)`, the fields
  PowerShell's `Trex.Match` carries.
- `trex.set_date_order("dmy" | "mdy")`; `backend=`, `dual_grain=` and
  `chunk_size=` on `Pattern.scan`, `find_iter` and `rewrite`; and
  `trex.scan_stats()`, a `ScanStats` of the last scan on the calling thread
  with every field PowerShell's `-Stats` writes.
- `trex.Grammar` with `ParseNode` and `Tiling`, `trex.Bpe`, `trex.Index`
  and `trex.Prefilter` with `LiteralTest` and `FilterCheck`.
  `Grammar.segment()` returns each tiling a grammar accepts as a `Tiling`.
- The wheel ships type stubs, `trex/__init__.pyi` and `trex/axes.pyi` beside
  `py.typed`. The extension is `trex.trex` inside the `trex` package, which
  re-exports it.
- The compiled module has its own stub, `trex/trex.pyi`, which
  `trex/__init__.pyi` re-exports as the package re-exports the module.

#### Changed

- `${start}` and `${end}` in a report template count what a Python string
  is indexed by, characters of a `str` and bytes of `bytes`, in
  `Finding.format`, a table's key and a rule's message; they wrote UTF-8
  bytes before.
- `count_by` refuses a key reading an axis, and renders `${line}` and
  `${col}` at each match's place.
- `Match.explain` and `Match.format` refuse a text too short to hold the
  match with `ValueError`.
- `trex.templates()` raises `ValueError` for a file holding a NUL byte
  named alone, as a scan refuses one; it mined nothing from it before.

### PowerShell

#### Added

- `Measure-TrexGravity` reads the pair field at the token, byte or
  supertoken grain: every unit's strain and the bound of the cut before it
  in bits, each with its percentile among the input's readings, and its
  type's gravity class; the units under the most strain and the cuts held
  together least (`-Top`); and each gravity class with its types.
  `-Detail` gives every unit.
- `Measure-TrexContext` reads each token against a context, the fold
  `\N{>+1:F}` names (`-Fold`): how many tokens it folds and each axis's
  reading over them, with the record period and its live periods, and each
  supertoken's role and how far the lower grains' nearest boundaries are
  from its start.
- Every axis's own threshold is a parameter named as its configuration
  field in Pascal case (`-JumpThreshold`), as the command line's flags are.
- `-Grain` (`Trex.Grain`) and `-Analytic` (`Trex.AnalyticFrame`) on the flow
  reading, and `-Grain` on the observation reading: a flow report carries
  `Grain`, `Units`, `Latency` and `Analytic`, an observation report `Grain`
  and `Units`, and an observation frame the `Text` of its unit.
- `Measure-TrexObservation -Library` joins the other axes' `-Library`; the
  observation reads declarations at the token and supertoken grains and
  refuses them at the byte grain.
- `Trex.ShapeFrame` gains `PeriodStrength`, each token's shape period
  strength, which `-TemplateStrength` is set against.
- `Group-TrexMatch` takes several registers for `-Sum`, `-Average`,
  `-Minimum`, `-Maximum` and `-PercentileOf`, writing `Sum_t`, `P95_t` and
  so on, and gains `-Binary`; `Get-TrexToken` gains `-Binary`.
- `Import-TrexAtom` and `New-TrexLibrary` take a directory, read as every
  `.trex` file under it in path order, and `Unregister-TrexAtom -Path DIR`
  takes out every file imported from under it.
- `-KeepCount` on `Select-TrexMatch` and `Invoke-TrexRule -Follow
  -MaxCount`: a followed file truncated, replaced or removed keeps its
  count.
- `Invoke-TrexGrammar -Segment` with neither `-Count` nor `-Best` writes a
  `Trex.Tiling` for each tiling the grammar accepts, as `Grammar.Segment()`
  returns them.
- `ConvertTo-TrexPattern -Library` lexes the lines of a pattern built for
  fields under a library's atoms in place of the session's.
- `-NotMatch -Color` prints the lines around each line it selects for
  `-Context` too, as `grep -v` does.
- `Trex.RecordShape` gains `Covered`, the records that had a template.
- A redaction is reviewed as a rewrite is: `Protect-TrexText -Interactive`,
  `-ShowSkipped` and `-Explain`. `Edit-TrexText` gains `-Explain`, putting a
  scan's explanation under each change it asks about, and `-Backend` and
  `-KeepCount`.

#### Changed

- `${start}` and `${end}` in a report template count UTF-16 code units, as
  a match's `Start` counts, in `-Format`, `Group-TrexMatch -Key` and a
  rule's message; they wrote UTF-8 bytes before.
- A followed file truncated, replaced or removed starts its `-MaxCount`
  count and its `-SingleMatch` members again in `Select-TrexMatch` and
  `Invoke-TrexRule`, as the command line does; they kept counting before.
- `Edit-TrexText -Follow -MaxCount` starts its count again for a file
  truncated, replaced or removed, as every other followed count does, unless
  `-KeepCount` carries it on; it kept counting before.
- `Group-TrexMatch` and `Get-TrexToken` warn of a file holding a NUL byte
  named with `-Path`.
- `Get-TrexRecordShape` warns of a file holding a NUL byte named with
  `-Path` or `-Against`, as a scan does; it mined nothing from it before.

#### Fixed

- The axis reports put a point inside a character written in several bytes
  at that character's offset - observation and seam byte frames, a spectral
  frame's last byte, contested and change points, and the ends of segments
  and regions - as `Trex.ObservationFrame` says; they gave the next
  character's offset.
- `Invoke-TrexRule -Count` over `-Tail` stopped with a panic at the first
  finding; a rule's message is placed only when it writes its match's
  position, and the lines and offsets before the tail are counted only then.

### Documentation

#### Added

- An explanation page,
  [The axes](https://variably-constant.github.io/trex/docs/explanation/axes/),
  on what an axis is, the grain each of the twelve reads, and what each
  reads at every position that nothing else does.
- A reference page for the gravity axis,
  [Gravity](https://variably-constant.github.io/trex/docs/reference/axes/gravity/).
- Six how-to guides, each tabbed for the command line, Rust, Python and
  PowerShell:
  [Find where a trend turns](https://variably-constant.github.io/trex/docs/how-to/find-where-a-trend-turns/),
  [Find where text reads two ways](https://variably-constant.github.io/trex/docs/how-to/find-where-text-reads-two-ways/),
  [Find a name reused across scopes](https://variably-constant.github.io/trex/docs/how-to/find-a-name-reused-across-scopes/),
  [Match balanced groups and what they hold](https://variably-constant.github.io/trex/docs/how-to/match-balanced-groups/),
  [Declare an atom for one command](https://variably-constant.github.io/trex/docs/how-to/declare-an-atom-for-one-command/)
  and
  [Scan, rewrite or mask part of a file](https://variably-constant.github.io/trex/docs/how-to/work-on-part-of-a-file/).
- Every axis reference page has a section on what that axis reads that
  nothing else does, and shows its readings, predicates and anchors worked
  on the command line, in Rust, in Python and in PowerShell, with how to
  choose a threshold from the readings.
- The tutorial's axes chapter meets each of the other eleven axes with one
  example, tabbed for the command line, Rust, Python and PowerShell.

#### Changed

- The documentation uses plain wording. The pattern syntax section on
  position anchors is titled "Position anchors", and a link to its old
  title opens the page at its top.
- A supertoken is defined once, on the architecture page, and the pages
  that use the word link there.

#### Fixed

- The README's table of commands names `gravity` and `context` beside the
  other ten axes.

## [0.2.0] - 2026-10-01

### Added

- The `trex` binary for Windows x64, Linux x64, FreeBSD x64 and macOS arm64
  on the GitHub release.
- A `fields` line in pattern files, which the file `trex infer` saves
  carries: a saved build read again keeps its casts, record starts, nested
  fields and accessors on every surface. `scan --fields` prints its records
  table, and Python's `Pattern.fields` and `Pattern.records(text)` read it.
- Python: `trex.files()` lists the files a scan of some paths reads,
  `trex.read()` gives a file's text decoded as a scan decodes it,
  `trex.texture()` names what a text reads as mostly, and `Pattern.diff()`
  and `Pattern.rewrite_file()` diff a rewrite of a file or write it in the
  file's own encoding.
- PowerShell: `Get-TrexFile -Binary`.

### Changed

- An explanation names the token of a declared shape or kind by its
  declaration (`ticket`), as a token listing does.
- The shape axis reads a region as a table only where template runs cover
  more than half of its bytes.
- `trex seam --recover FILE` leaves the word count out of its header.
- `Select-TrexMatch`, `Edit-TrexText` and `Protect-TrexText` write a warning
  naming a file given by `-Path` or `-LiteralPath` that holds a NUL byte.

### Fixed

- `trex scan --files` and `Get-TrexFile` listed files holding a NUL byte that
  a scan leaves unread; they leave them out unless `--binary` or `-Binary`
  asks for them.
- `rewrite`, `redact` and `scan --rules --fix` passed over one named file
  holding a NUL byte without a word under `--dry-run`, `--in-place` and
  `--interactive`; they refuse it and exit with failure, as they do when
  writing to the standard output.
- Python `Match.explain` reports the rung of the scan ladder that answered,
  as `scan --explain` does.
- The PowerShell module reads a pattern's relative `@file` paths against
  PowerShell's current location.

### Removed

- Python `Match.explain` takes no `route=`.

## 0.1.0 - 2026-09-29

The first release.

### Added

- A pattern language over typed tokens: the lexer reads the input once into
  25 kinds of token (numbers, words, quoted strings, IP addresses, URLs,
  emails, timestamps, versions, payment cards and the rest), and an atom such
  as `\N` or `\E` matches one whole token. Matching runs by derivatives and
  does not backtrack.
- Value predicates in a kind's own units (`\N{500..599}`, `\I{in:10.0.0.0/8}`,
  `\T{age<24h}`), balanced bracket groups, and named registers that a later
  `=name` must equal, exactly or up to case, shape, representation or a typed
  relation.
- Custom atoms declared with `let`, `kind` and `shape` lines checked by `test`
  lines, beside a shipped library of 75 named kinds and patterns.
- The `trex` command: `scan` over files, standard input and directory trees
  walked under `.gitignore` rules; `rewrite` and `redact`, in place behind a
  diff dry run; `head`, `tail`, `lines` and `--follow`; `top`, `count-by` and
  `uniq`; the ten property axes; and `infer`, which builds a pattern from
  examples and from `{name:text}` marks, reading `ConvertFrom-String`
  templates.
- A CUDA backend in the default build for patterns that read only token kinds;
  a machine without a device runs the same binary on the CPU.
- The Python package `trex-re`, imported as `trex`: one stable-ABI wheel per
  platform for Python 3.11 and later.
- The PowerShell module `Trex`: 49 cmdlets writing matches, findings and
  reports as objects, for PowerShell 7 and Windows PowerShell 5.1.
- The MIT license.

[0.5.0]: https://github.com/Variably-Constant/trex/releases/tag/v0.5.0
[0.4.0]: https://github.com/Variably-Constant/trex/releases/tag/v0.4.0
[0.3.0]: https://github.com/Variably-Constant/trex/releases/tag/v0.3.0
[0.2.0]: https://github.com/Variably-Constant/trex/releases/tag/v0.2.0

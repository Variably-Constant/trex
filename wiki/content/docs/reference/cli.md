---
title: Command reference
linkTitle: CLI
weight: 10
---

Each `trex` command's synopsis and flags. The examples are on the pages the rows link.

## Invocation

```console
$ trex --version
trex 0.4.1
```

| Concern | Behavior |
|---|---|
| Help | `trex --help` prints every command's usage, and every command prints its own with `-h` or `--help`, exiting `0`. |
| Flags | A flag a command does not take is refused by name. `--` ends the flags, so a path, pattern, template or text that begins with a dash goes after it (`trex escape -- -x`, `trex tokens -- -notes.txt`). A lone `-` is the standard input. |
| Input | A positional `FILE` or `--text STRING`. `scan`, `rewrite`, `redact`, `templates`, the tables, `head`, `tail` and `lines` take any number of files, directories and `-` for the standard input, and read the standard input when given none ([files and trees](../matching/#files-and-directory-trees)). |
| Encodings | A byte order mark selects UTF-8, UTF-16 or UTF-32, little or big endian. BOM-less UTF-16 is read as such only when the bytes are not valid UTF-8, decode in full and contain no control characters, and UTF-16 with a mark or without only where the text reads as text ([several inputs](../windows/#several-inputs-and-encodings), [UTF-16 text](../detection/#utf-16-text)). |
| Clock | `--now TIMESTAMP`, `--tz OFFSET` and `--date-order dmy\|mdy`, given anywhere on any command, set what a timestamp is read against ([typed value predicates](../pattern-syntax/#typed-value-predicates)). |
| Exit status | `0` on success, non-zero on a missing input and where a command states its own failure ([exit status](../matching/#exit-status)), and `1` where the output cannot be written, as onto a full disk. A reader closing the pipe early, as `head` does, leaves it `0`. |
| Output | Every listing prints in full. `--limit N` bounds a per-token or per-boundary listing and marks what it cut, and a ranked list states its bound and its total. |

## The one search

```text
[OPTION]... PATTERN [FILE|DIR]...
[OPTION]... -e PATTERN... | -f FILE  [FILE|DIR]...
--first N | --last N | --lines A..B  FILE...
```

`trex PATTERN FILE` prints the lines a pattern finds as [`trex grep`](#grep)
prints them, and exits as it does. Where no switch names the grammar, each
pattern is read by inference as a token pattern or a byte search: a byte sigil
`/PATTERN/FLAGS` is a byte search; a string only one grammar parses is read in
that one, but a string written as a token pattern, with more of a token
pattern's signs than a byte search's, that the token grammar refuses (a named
atom that names nothing declared, a byte atom between backticks that the token
grammar refuses) is refused with the token grammar's words, and `-P` or
`/PATTERN/` read it as a byte search; a bare word is the token equal to it; and otherwise the signs only one
grammar gives meaning to are counted, the switches given among them, and the
side with more takes the string. An even count is settled over the first file
named, read in pieces of 64 KiB, each ending at a line's end: the first piece
where the two readings find different matches decides, one finding nothing
there taking the other and both finding taking the token reading, and no piece
differing leaves no choice to make. A tie or a close call is named on the
standard error with the switch for the other reading. A
[resident](#resident) keeps the reading a tie settled, by the pattern and the
content of the file, and a repeat asks it in place of reading the tie again;
with `TREX_RESIDENT=off`, or no resident running, the tie is read each time.

Python's `Pattern(source)` and PowerShell's `New-TrexPattern` read a pattern
the same way, `tokens=True` and `-Tokens` naming a token pattern and
`bytes=True` and `-Bytes` a byte search, and say the reading taken and why in
`reading` and `reason` ([Python](../python/), [PowerShell](../powershell/matching/#new-trexpattern)).

Git for Windows' bash turns an argument that looks like an absolute POSIX path
into a Windows path before trex sees it, so a sigil such as `/ABC/` reaches
trex as `C:/Program Files/Git/ABC/` and finds nothing. Set
`MSYS_NO_PATHCONV=1` there, or give the pattern with `-P`; PowerShell and
`cmd` pass the sigil as written.

It takes `trex grep`'s letters, `-h` being help as in every command. A first
argument naming a command is that command, and a pattern spelled like one is
given with `-e` or after `--`. A switch only one grammar takes, given beside
patterns that all read the other way, is refused by name, and patterns of two
readings in one command select a line where either finds a match.

| Flag | Effect |
|---|---|
| `-t`, `-P`, `-E`, `-F`, `-G` | Name the grammar, so no pattern is read by inference. |
| `--explain` | Names how each pattern was read and why, on the standard error. |
| `--first N`, `--last N` | A file's first or last N matching lines. Where every operand names a path there is no pattern, and the lines are `trex head`'s or `trex tail`'s. |
| `--lines A..B` | The window of each input that is searched. Where every operand names a path, the lines are `trex lines`'. |
| `--spans` | The matches as [`trex scan`](#scan) reports them, with scan's own options by their long names. |
| `--top KEY`, `--count-by KEY`, `--uniq KEY` | The matches grouped by a key template as [the tables](#count-by-top-uniq) group them, with `--first N` the rows. |

## scan

```text
scan PATTERN [FILE|DIR|-]... [--text STRING] [flags]
scan -e PATTERN... | -f FILE | --patterns FILE | --rules FILE|DIR  [FILE|DIR|-]... [flags]
scan --files [DIR]... [--texture [KIND]]
```

| Flag | Effect |
|---|---|
| `--text STRING` | Scans a string. |
| `-e PATTERN`, `--regexp`, `--pattern` | A pattern, repeatable. Several are one alternation ([selecting lines](../matching/#selecting-lines)). |
| `-f FILE`, `--file FILE` | Patterns from a file, one a line. |
| `--patterns FILE` | Scans a pattern file's members as one set and names the member of each match ([pattern sets](../matching/#pattern-sets)). |
| `--single-match` | Each member's first match per input. |
| `--lib FILE\|DIR` | Declarations for `\{name}`, a directory as its `.trex` files. Repeatable, and a file named twice is read once ([pattern files](../pattern-files/)). |
| `--shape 'NAME = `BYTES`'`, `--shape-after ...` | Declares a token shape tried before, or after, the built-in recognizers ([shapes](../pattern-files/#shapes)). |
| `--kind 'NAME = PATTERN'`, `--let 'NAME = PATTERN'` | Declares a kind, each match one token, or a sub-pattern read in place of `\{NAME}` ([kinds and sub-patterns](../pattern-files/#kinds-and-sub-patterns)). |
| `--declare LINE` | Declares any line a pattern file can have. Each declaration reads the ones given before it, `--lib` among them. |
| `--json` | The matches as JSON ([matches](../matching/#matches)). |
| `--format TEMPLATE` | One line a match from a report template ([report templates](../matching/#report-templates)). |
| `--explain` | Under each match, its kinds, guards, axis readings and route ([explanations](../matching/#explanations)). |
| `--bytes` | Reads every pattern as a [raw search](../pattern-syntax/#a-raw-search) over each input's own bytes, a byte order mark among them, at the file's offsets. A walk reads binary files and opens only file archives. Declarations, `--fields` and `--index` are refused beside it. |
| `--decode` | With `--bytes`, reads each input decoded, as a token pattern's scan does. |
| `--longest-end` | After each match, where its longest reading ends: `longest_end=N` on the report, `longest_end` in `--json`. `${longest_end}` and `${0:longest}` ask for it in a `--format`. |
| `--fields` | The records a pattern's `fields` line reads ([saving a build](../building-patterns/#saving-and-reusing-a-build)). |
| `--values exact\|natural\|tagged`, `--duration-unit ns\|ms\|s` | How `--json` spells a typed value ([typed values](../matching/#typed-values)). |
| `-A N`, `-B N`, `-C N` (`--after-context`, `--before-context`, `--context`) | Lines, or a record unit, after, before or around a match ([context](../matching/#context)). |
| `--count`, `--count-matches` | Lines with a match, or matches, per input ([counts](../matching/#counts)). |
| `-l`, `--files-with-matches`; `-L`, `--files-without-match` | The inputs with a match, or without one. |
| `-v`, `--invert-match` | The lines no match touches, with the lines `-A`, `-B` and `-C` ask for around them ([selecting lines](../matching/#selecting-lines)). |
| `-x`, `--line-regexp` | A match covering its line's significant extent. |
| `-o`, `--only-matching` | The matched text alone. |
| `-m N`, `--max-count N` | At most N matches an input. |
| `--passthru` | Every line, the matched ones painted. |
| `-H`, `--with-filename`; `--no-filename` | Prefixes `path:line:col:`, or never. |
| `--require-match` | Exits non-zero when nothing matches ([exit status](../matching/#exit-status)). |
| `--all`, `--any`, `--none`, `--at-least N` | Tests each record against the patterns ([record queries](../records/#record-queries)). |
| `--not PATTERN` | A pattern the record must not contain, repeatable. |
| `--record UNIT`, `--record-start PATTERN`, `--record-span PATTERN` | What a record is ([record units](../records/#record-units)). |
| `--rules FILE\|DIR` | Reports each finding of a file's rules ([rules](../pattern-files/#rules)). |
| `--sarif`, `--github` | The findings as SARIF 2.1.0, or as GitHub annotations. |
| `--fix`, `--dry-run`, `-i`, `--interactive`, `-U`, `--update-all` | Apply the rules' fixes, print their diffs, or review each. |
| `--head N`, `--tail N`, `--lines A..B` | Scan only part of each input ([a window of a scan](../windows/#a-window-of-a-scan)). |
| `--follow` | Then scans what each file gains ([following a file](../windows/#following-a-file)). |
| `--keep-count` | With `--follow` and `-m`, keeps a file's count when it is truncated, replaced or removed. |
| `--hidden`, `--no-ignore`, `--binary` | Read what the walk skips ([files and trees](../matching/#files-and-directory-trees)). |
| `--no-open` | Reads an archive or an executable as one input rather than each of its members as an input of its own ([archives](../matching/#archives)). |
| `-g GLOB`, `--glob GLOB` | Keeps a walked file by a glob, and `!GLOB` drops it. |
| `-t TYPE`, `--type`; `-T TYPE`, `--type-not`; `--type-list` | Keep or drop walked files by type, or list the types. |
| `--sort KEY`, `--sortr KEY` | Order inputs by `path`, `modified`, `accessed` or `created`. |
| `--files` | Prints the files a scan would read, without scanning them. |
| `--texture [KIND]` | Keeps walked files by their dominant region kind, or names each file's ([texture](../matching/#texture)). |
| `--index`, `--no-index` | Build a tree's index during the scan, or read none ([indexes](../tools/#indexes)). |
| `--color WHEN`, `--colors SPEC` | When and how to paint ([color](../matching/#color)). |
| `--stats`, `--stats=line` | The statistics after the report ([statistics](../matching/#statistics)). |
| `--chunk-size N` | Feeds the input in N-byte chunks ([engines](../matching/#engines)). |
| `--dual-grain` | Runs the byte and token grains as a pipeline. |
| `--gpu`; `--cpu`, `--nogpu` | Force the device backend, or the CPU. |

## grep

```text
grep [OPTION]... PATTERN [FILE|DIR]...
grep [OPTION]... -e PATTERN... | -f FILE  [FILE|DIR]...
```

`trex grep` prints the lines a pattern finds as GNU grep prints them, and exits
`0` for a selected line, `1` for none and `2` for an error. It takes grep's
flags, which `trex grep --help` lists, and is held to GNU grep 3.0 byte for
byte, save for a binary file, which it reads as grep 3.12 does: a NUL turns a
file binary at the read it comes in, 96 KiB rounded up to whole pages of the
host's memory, the lines that end before that read print, and once a line past
the NUL is selected `trex grep: NAME: binary file matches` goes to the standard
error. Under `-z` a line ends at a NUL, so no NUL makes a file binary.

| Flag | Effect |
|---|---|
| `-G`, `-E`, `-F`, `-P`, `-t` | A basic regular expression, the default; an extended one; plain text; a raw search with lookaround and references; a token pattern, each line lexed alone. |
| `-e PATTERN`, `-f FILE` | A pattern, given again for more; patterns from a file, one a line, each without the carriage return that ends it. |
| `-i`, `-w`, `-x` | Fold case, by Unicode simple case folding, so a letter matches its every form; a match with no word character beside it; a match that is the whole line. |
| `-v`, `-c`, `-l`, `-L`, `-m N`, `-o`, `-q` | The lines that do not match; a count of lines; the files with a selected line, or with none; at most N lines; each match on a line of its own; nothing printed, stopping at the first selected line. |
| `-n`, `-b`, `-H`, `-h`, `-T`, `-Z`, `--label NAME` | Line numbers; byte offsets; file names, or none; a tab before the text; a NUL after each name; the standard input's name. |
| `-A N`, `-B N`, `-C N`, `--group-separator SEP` | Lines after, before or around each group, and what separates the groups. |
| `--color[=WHEN]`, `--line-buffered` | Color the matches; write each line as it is found. |
| `-a`, `-I`, `--binary-files TYPE`, `-U`, `--decode` | How a binary file is read; every byte as it is, a byte order mark and the carriage return that ends a line among them, in the files searched and in a pattern file, where a line's text otherwise ends before that carriage return as GNU grep reads a text file on Windows; decode every encoding a token pattern reads. |
| `-r`, `-R`, `--hidden`, `--no-ignore`, `--include GLOB`, `--exclude GLOB`, `--exclude-dir GLOB` | What a walk reads. |
| `--route NAME` | Reads each file by the route NAME where it can be, and on the cores where it cannot: `unread`, `sketch-whole`, `sketch-ahead`, `sketch-texts-whole`, `sketch-texts-ahead`, `sketch-words-whole`, `sketch-words-ahead`, `device-first`, `device-ahead`, `streamed`, `whole`, `walk` or `column`. |

A directory walks, skipping hidden and ignored files. With no path, what is
piped or redirected in is read, and with neither the current folder walks. A
pipe that carries nothing counts as neither, as the empty or closed standard
input a tool call often runs with does, so `cmd | trex grep PATTERN` walks
the current folder when `cmd` prints nothing; `-` reads the standard input
whether or not anything comes, so a pipeline ends with it. A
search that reads 16 MiB starts a [resident](#resident), which the searches
after it ask.

## resident

```text
resident [stop | status | off | on]
resident --folder FOLDER [--after PID]
```

| Word | Effect |
|---|---|
| None | Serves this binary's folder until ten minutes pass with nothing asked. |
| `--folder FOLDER` | Serves FOLDER, as a search that starts a resident asks, with the standard error kept in FOLDER's log. |
| `--after PID` | Starts the pool and the device once process PID has exited. |
| `stop` | Asks a running resident to exit. |
| `status` | Says whether one is running, what keeps runs from one, and where its messages go. |
| `off` | Keeps every run of every trex build of this user from asking or starting a resident, whatever its environment, and asks a running one to exit. It writes a file, `trex\resident.off` in the local application data folder on Windows and `trex/resident.off` in the configuration folder elsewhere. |
| `on` | Takes `off` back. |

A `trex grep` that reads 16 MiB starts one on its own, beside its search. After
that a search of a walk, or of files of a megabyte or more, goes to the resident,
which starts no worker pool for it. For each file of 8 MiB or more its searches
read, the resident keeps a sketch of the three-byte runs in each 2 KiB slot,
made while no search is answered, kept within the memory limit
`TREX_LATTICE_MEMORY` sets (a sixteenth of the memory the process may use, or a
quarter of a smaller limit set on the process, unless it names another, shared
by everything the resident keeps of the files it reads), and
checked by the file's length and write time; a later search whose every match
holds three bytes or more, or one of a few such runs as several words or a word
under `-i` do, reads only the slots the sketch leaves. A token search (`-t`)
whose pattern requires literal texts of three bytes or more has two more routes,
`sketch-texts-whole` and `sketch-texts-ahead`, which read only the slots the
sketch leaves for those texts within the chunks the file's token reading keeps;
the fixed order below takes neither, and a search goes by one only where the
rounds find it faster. Where those slots and the token reading leave no place,
the file is not read. A search under `-w` whose matches are whole words of
letters, digits and `_`, under `-i` too, has two more routes,
`sketch-words-whole` and `sketch-words-ahead`. Once such a search reads a file,
the resident keeps a word reading of it, made while no search is answered and
within the same memory limit: which runs of letters, digits and `_` start in
each 2 KiB chunk. The two routes read only the chunks the word reading leaves
for the search's words, and in them only the slots the sketch leaves where it
places the words; the fixed order takes neither. Where the word reading leaves
no chunk, the file is not read. With a device
those files also go into device memory, up to half of it, for the next search
of them.

A resident answers one run at a time, and a run that finds it busy searches for
itself. A run gets its whole answer however long whatever reads its output stops
reading, as a pager does. An answer of more than a few megabytes then keeps the
resident waiting for as long as that run lasts: other runs search for themselves,
no idle work is done, and the ten minutes do not count. `resident stop` ends the
wait, and the run then says the resident stopped before it finished and exits 2.

A search of a file goes by a fixed order of routes, the sketch's and the
device's ahead of the cores' stream and the whole read. The resident runs no
work of its own between asks beyond its one pass over each file an ask read, so
a search takes the fixed order's route, and `--route NAME` makes a search take
one route. `TREX_RESIDENT=off` keeps a run from asking a resident or starting
one, and `trex resident off` does the same for every run of every trex build of
the user, whatever its environment, and asks a running resident to stop, until
`trex resident on`.

A search of whole words, under `-w` or between two `\b`, one of several, or a
run of them, each also under `-i`, has two more routes through a file the
resident keeps, the split's, which read the file's tokens: `walk` reads every
token, and `column` a column of marks beside them, for a search of one word or
one of several. Each finds where the matches start, and the search then reads
each line holding one whole, so what prints is what any route prints. The fixed
order takes neither: over held prose and a log, where grep's own search runs
across the cores and the split reads the tokens on one, `column` took 1.4 to
9.7 times grep's time and `walk` 9 to 72 times. A search sent down one with
`--route` makes the tokens where the resident keeps none, and keeps them.

A grep goes alone or to the resident by the fixed rule: a walk, or files of a
megabyte or more, go to the resident, and every other run searches for itself.

A `trex scan` goes to a resident a grep started where its output goes to no
terminal, it reads no standard input, and the files it names come to a megabyte
or more; a scan starts no resident. The resident keeps each file of 8 MiB or
more that a scan reads as it keeps a grep's, with the file's token reading: the
token kinds and texts that start in each 2 KiB chunk. A scan of one pattern with
no declared shapes reads a held file by one of four routes: the file's lattice,
which reads what the resident keeps of the file by fixed prices and keeps the lex
a scan makes; the windows around the pattern's opening literal; the regions around
the chunks the file's readings keep; or the file's bytes through the automatic
backend, which can reach the device. A byte regex has five more: its search
jumping by every run in its matches, by the runs it waits for, or by the bytes
its matches open with alone; and, for whole words, the walk of every token of the
file's lex and a column of marks beside the tokens, which the scan reads in place
of the bytes. A scan takes the fixed order's route, the lattice, which for a word
under `(?i)` or one of several whole words of ASCII is the column.

A `trex tail -n` or a range of lines, `trex lines A..B` or `--lines A..B`, goes
to a resident a grep started where every input it names is a file of 8 MiB or
more, large enough for the resident to keep, its output goes to no terminal, and it follows
no file; it starts no resident. Those are the windows the line feeds a resident
keeps of a file find without reading the lines ahead of them, which a run alone
counts. A head, a plain tail, a listing of a folder or of the standard input,
and one of a smaller file run alone, having read their own words and, for a
numbered tail or a range, the sizes of their files; one that may ask looks for a
running resident by one open and asks it. The
resident keeps each file of 8 MiB or more a listing names, as it keeps a
search's, and cuts a window of lines of a file it keeps, as it is now, through
the line feeds it keeps of the file, where the file opens with no byte order mark
and the window has no NUL byte; it reads every other window from the disk as a
listing alone does, so what prints is the same.

## head, tail, lines

```text
head N [FILE|DIR|-]... [flags]
tail N [FILE|DIR|-]... [flags]
lines A..B [FILE|DIR|-]... [flags]
```

| Flag | Effect |
|---|---|
| `--lines A..B` | Gives `head` or `tail` a range in place of N ([first, last and a range](../windows/#first-last-and-a-range)). |
| `-n`, `--line-number` | Each line after its number. |
| `-f`, `--follow` | Then prints what each file gains ([following a file](../windows/#following-a-file)). |
| `--record UNIT`, `--record-start PATTERN`, `--record-span PATTERN` | Count records instead of lines ([records](../windows/#records)). |
| `-H`, `--with-filename`; `--no-filename` | Head every input with its name, or none. |
| `--hidden`, `--no-ignore`, `--binary` | Read what the walk skips. |
| `--no-open` | Reads an archive or an executable as one input rather than each of its members as an input of its own ([archives](../matching/#archives)). |
| `--color WHEN`, `--colors SPEC` | When and how to paint. |

## rewrite

```text
rewrite PATTERN TEMPLATE (FILE | --text STRING)
rewrite PATTERN TEMPLATE [FILE|DIR|-]... (--in-place | --dry-run | --interactive) [flags]
```

| Flag | Effect |
|---|---|
| `--text STRING` | Rewrites a string ([templates](../rewriting/#templates)). |
| `--in-place` | Writes each file with a match back ([files](../rewriting/#files)). |
| `--dry-run` | Prints the unified diff instead. |
| `-C N`, `--context N` | Context lines in the diff. |
| `-i`, `--interactive` | Reviews each change ([review](../rewriting/#review)). |
| `-U`, `--update-all` | Applies every change without asking. |
| `--show-skipped` | Under a review, names the places a template-wide skip passed over. |
| `--explain` | Under a review, puts under each diff what `scan --explain` prints. |
| `-m N`, `--max-count N` | Rewrites the first N matches of each input alone. |
| `--lib FILE\|DIR`, `--shape ...`, `--shape-after ...`, `--kind ...`, `--let ...`, `--declare ...` | Declarations for `\{name}` ([declared atoms](../rewriting/#declared-atoms)). |
| `--bytes`, `--decode` | Read PATTERN as a [raw search](../pattern-syntax/#a-raw-search) over each input's own bytes, a file written back keeping every byte no edit replaced, or over each input decoded. |
| `--head N`, `--tail N`, `--lines A..B`, `--follow` | Rewrite part of each input, or what it gains ([a window of a scan](../windows/#a-window-of-a-scan)). |
| `--keep-count` | Keeps a followed file's `-m` count when it is truncated, replaced or removed. |
| `--record UNIT`, `--record-start PATTERN`, `--record-span PATTERN` | The unit a window counts. |
| `--hidden`, `--no-ignore`, `--binary` | Read what the walk skips. |
| `--no-open` | Reads an archive or an executable as one input rather than each of its members as an input of its own ([archives](../matching/#archives)). |
| `--gpu`; `--cpu`, `--nogpu` | Force the engine that finds the matches, for a file written back, diffed or reviewed as for the standard output. `--follow` takes no `--gpu`. |

## redact

```text
redact PATTERN [FILE|DIR|-]... [--text STRING] [flags]
```

| Flag | Effect |
|---|---|
| `--keep 'NAME:ACC, ...'` | Leaves the named fields unmasked ([mask and keep](../redaction/#mask-and-keep)). |
| `--mask C\|TOKEN\|shape\|pseudonym` | Another mask character, a token per run, the run's shape, or a stable name ([other masks](../redaction/#other-masks)). |
| `--text STRING` | Redacts a string. |
| `--in-place`, `--dry-run`, `-C N` | Write back, or print the diff ([files](../redaction/#files)). |
| `-i`, `--interactive`, `-U`, `--update-all`, `--show-skipped`, `--explain` | Review each masking, or apply every one, as `rewrite` does. |
| `--lib FILE\|DIR`, `--shape ...`, `--shape-after ...`, `--kind ...`, `--let ...`, `--declare ...` | Declarations. |
| `--bytes`, `--decode` | Read PATTERN as a [raw search](../pattern-syntax/#a-raw-search) over each input's own bytes, or over each input decoded. |
| `--head N`, `--tail N`, `--lines A..B`, `--follow` | Redact part of each input ([part of a file](../redaction/#part-of-a-file)). |
| `--record UNIT`, `--record-start PATTERN`, `--record-span PATTERN` | The unit a window counts. |
| `--hidden`, `--no-ignore`, `--binary` | Read what the walk skips. |
| `--no-open` | Reads an archive or an executable as one input rather than each of its members as an input of its own ([archives](../matching/#archives)). |

## count-by, top, uniq

```text
count-by PATTERN KEY [FILE|DIR|-]... [--text STRING] [flags]
count-by --patterns FILE KEY [FILE|DIR|-]... [flags]
top PATTERN KEY ...
uniq PATTERN KEY ...
```

`count-by` orders by key, `top` by count, `uniq` prints the keys alone ([count by a key](../aggregates/#count-by-a-key)). Under 1,000 matches in one input are counted in order, from 24,000 across the cores, and between those whichever way has been faster on this computer, timed on first need and stored between runs. The table is the same either way.

| Flag | Effect |
|---|---|
| `--patterns FILE` | Counts a pattern file's members ([keys by place and by member](../aggregates/#keys-by-place-and-by-member)). |
| `--sum ${c}`, `--avg ${c}`, `--min ${c}`, `--max ${c}` | A column over one capture, each repeatable ([aggregates](../aggregates/#aggregates)). |
| `--pN ${c}` | The Nth percentile of a capture, N from 0 to 100: `--p50`, `--p95`, `--p99`. |
| `--percentile nearest\|linear\|lower\|hybrid` | How a percentile is decided when its rank is between two values ([averages and percentiles](../aggregates/#averages-and-percentiles)). |
| `--avg-form repetend\|rational` | How an exact average is written. |
| `-n N` | The first N rows. |
| `--json`, `--values ...`, `--duration-unit ...` | The table as JSON ([JSON, windows and binary files](../aggregates/#json-windows-and-binary-files)). |
| `--lib FILE\|DIR`, `--shape ...`, `--shape-after ...`, `--kind ...`, `--let ...`, `--declare ...` | Declarations. |
| `--bytes`, `--decode` | Read each pattern as a [raw search](../pattern-syntax/#a-raw-search) over each input's own bytes, the keys compared byte for byte, or over each input decoded. |
| `--head N`, `--tail N`, `--lines A..B` | Count part of each input. |
| `--record UNIT`, `--record-start PATTERN`, `--record-span PATTERN` | The unit a window counts. |
| `--hidden`, `--no-ignore`, `--binary` | Read what the walk skips, as a scan does ([binary files](../aggregates/#json-windows-and-binary-files)). |
| `--no-open` | Reads an archive or an executable as one input rather than each of its members as an input of its own ([archives](../matching/#archives)). |

## templates

```text
templates [FILE|DIR|-]... [--text STRING] [flags]
```

| Flag | Effect |
|---|---|
| `--pattern` | Each template as a pattern ([templates](../building-patterns/#templates)). |
| `--rare`, `--cut N\|P%` | The rare templates, and where rare ends ([rare templates](../building-patterns/#rare-templates)). |
| `--record UNIT`, `--record-start PATTERN`, `--record-span PATTERN` | Group records ([records of several lines](../building-patterns/#records-of-several-lines)). |
| `--lib FILE\|DIR`, `--shape ...`, `--shape-after ...`, `--kind ...`, `--let ...`, `--declare ...` | Declarations a `--record-start` or `--record-span` pattern reads. |
| `--against FILE\|DIR`, `--novel` | Mark each template shared or novel, or print the novel ([against another input](../building-patterns/#against-another-input)). |
| `--json` | The templates as JSON: `count`, `records`, `readable`, `pattern`, `rare`, `novel` (`null` without `--against`) and `covered`, the records that had a template. |
| `--head N`, `--tail N`, `--lines A..B` | Mine part of each input, in records. |
| `--hidden`, `--no-ignore`, `--binary` | Read what the walk skips. A binary file named alone is refused, as a scan refuses one. |
| `--no-open` | Reads an archive or an executable as one input rather than each of its members as an input of its own ([archives](../matching/#archives)). |

## infer

```text
infer EXAMPLE EXAMPLE... [--not EXAMPLE]... [-f FILE] [--anchored]
infer --mark LINE... [--marks FILE] [--field NAME=VALUE]... [LINE... | -f FILE] [flags]
```

| Flag | Effect |
|---|---|
| `-f FILE`, `--file FILE` | Examples or lines from a file ([a pattern from examples](../building-patterns/#a-pattern-from-examples)). |
| `--not EXAMPLE` | An example the pattern must miss ([value ranges](../building-patterns/#value-ranges)). |
| `--anchored`; `--unanchored` | Match whole lines, or not, where the form defaults otherwise. |
| `--mark LINE`, `--marks FILE` | Lines with each field marked `{name:text}` ([a pattern that extracts fields](../building-patterns/#a-pattern-that-extracts-fields)). |
| `--field NAME=VALUE` | A field named by one value it takes. |
| `--marked` | Reads marks in the other lines too. |
| `--no-mint`; `--mint-shapes` | Spell a field as its kind, or declare its byte shape ([how a field is spelled](../building-patterns/#how-a-field-is-spelled)). |
| `--lib FILE\|DIR`, `--shape ...`, `--shape-after ...`, `--kind ...`, `--let ...`, `--declare ...` | Lex the lines under declarations ([declared shapes](../building-patterns/#declared-shapes)). |
| `--pattern`, `--json`, `--lib-file` | The pattern alone, the report as JSON, or a pattern file ([saving a build](../building-patterns/#saving-and-reusing-a-build)). |

## index

```text
index DIR... [--list] [-g GLOB]... [--hidden] [--no-ignore]
```

Write each tree's `.trex-index`, which a later scan reads to skip files that cannot match
([indexes](../tools/#indexes)). `--list` reports an index, `-g`/`--glob` keeps files by a glob,
and `--hidden` and `--no-ignore` widen the walk.

## tokens, escape

```text
tokens (FILE | --text STRING) [--whitespace] [--lens EXPR] [--verbose] [--lib FILE|DIR] [--shape|--shape-after|--kind|--let DECL] [--declare LINE] [--json] [--super [--layer NAME]] [--binary]
escape TEXT
```

`tokens` prints each token of the input as `[start..end] kind "text"` ([tokens](../records/#tokens)).
The input's bytes are read through detection, so text in another encoding and a base64 payload
are listed as what they decode to, with the offsets in the bytes the reading's cut read
([detection as the default reading](../detection/#detection-as-the-default-reading)), followed
by `(input S..E)`, the token's bytes in the input, where a lens moved it; `--json` carries
`source_start` and `source_end` on every token
([tokens through a lens](../records/#tokens-through-a-lens)). `--lens`
reads the input through a lens expression in place of detection, such as `standard`, `compress`,
`base64? compress` or a lens the declarations declare ([lenses](../pattern-files/#lenses)); a lens
that cannot read the input gives a warning, and the input is read through detection, as an XML
entity whose references the cut keeps as written gives one
([tokens through a lens](../records/#tokens-through-a-lens)). `--verbose` names the lenses
detection applied, on standard error. `--whitespace` keeps the whitespace tokens,
`--lib` and the declarations `scan` takes lex under what they declare, `--json` writes each token's
value too, and `--binary` reads a file whose bytes, as the cut reads them, hold a NUL byte. A FILE
that is a container, an archive or an executable, lists every member's tokens, each line prefixed
by the member's name, and a member that holds a NUL byte is passed over; a FILE naming one member,
`app.exe/.text` or `bundle.zip/docs/a.txt`, lists that member alone, read with what the
container's header says of it, so an executable's code section lists as instructions and a
database's table as rows ([tokens through a lens](../records/#tokens-through-a-lens)); with `--json`
each token of a walk carries `source`, the member's name. Over a database member each line appends
the row and the column the token is in, `row=3 column=name`, and `--json` carries `row`, `column`
and `type`. Over a MIDI file each line appends the token's track, tick and time, and an event's
own fields, `[12..15] note_on C4 track=2 channel=0 pitch=60 velocity=64 tick=480 time=0.500s`,
a word inside a lyric carrying the lyric's track, tick and time; `--json` carries them as a
`fields` object ([music](../pattern-syntax/#music)). Over a JSON text each line appends the
token's path, a JSON Pointer, `[18..31] string "alice smith" path=/user/name`, a word inside the
string carrying the string's path and a JSON Lines record's led by its line, over a table its
`/row/column`, `path=/2/email`, over an XML document its XPath as lxml writes one,
`[9..12] string "1" path=/c/b[1]/@id`, over a YAML stream a JSON Pointer whose first step is
its document's number, `[3..6] string "x y" path=/0/a`, and over a DICOM data set its element's
keywords and item numbers, `[930..947] word "CompressedSamples" path=/PatientName`, a tag no
keyword names written as its eight hex digits, `path=/00091002`; `--json` carries `path`
([structured data](../pattern-syntax/#structured-data)). Over a mesh a binary value is listed as
the number it writes, `[84..88] value 0.5` ([meshes](../pattern-syntax/#meshes)). `--super` lists the supertokens in place of
the tokens: each unit of the cut's partition and of its layers as `[start..end] role` with what
its fold says, `[153..162] row rowid=1 cells=2 bytes=12 page=434 origin=live`, `[60..118] measure
number=1 meter=4/4 tempo=120.000 notes=4 events=11 ticks=1920 tick=0 seconds=2.000s time=0.000s`,
`[10..31] member path=/user/name name=name type=string depth=2 bytes=21`,
`[3..20] record path=/c/b[1] name=b line=1 len=0 keys=1 depth=1 bytes=17`,
`[0..35] record line=1 path=/0 type=object len=4 keys=4 bytes=31 tail=4`,
`[84..134] face index=0 corners=3 nx=0 ny=0 nz=1 attribute=0`,
`[922..952] member path=/PatientName name=PatientName type=PN depth=0 bytes=30`,
and with `--json` an object a unit carrying `layer`, `role`, `start`, `end` and the fold's pairs
([databases](../pattern-syntax/#databases)). `--super --layer NAME` lists the units of one layer
in their place, `line`, `sentence`, `clause`, `paragraph`, `document` or `role`, each with its
length in tokens, `[0..12] plain tokens=4`, read by the rules `--sentence-marks`, `--line-ends`
and `--clause-marks` name, as the [axis commands](#axis-commands) read them. `--json` writes one array, an object at a time; an
input that fails partway closes the array before its error, so the standard output holds a whole
array of what was listed before the failure.
`escape` prints the pattern that matches TEXT literally
([a text taken literally](../pattern-syntax/#a-text-taken-literally)).

## detect

```text
detect [INPUT]... | --text STRING [--json] [--hidden] [--no-ignore] [--no-open]
```

`detect` prints what each input is ([detection](../detection/)): a line for each type its bytes
read as, strongest first, as `[start..end] category/name (strength) field=value ...: evidence;
lens LENS`, the fields what the type's header or its structure says of the bytes
([fields](../detection/#fields)), then a line for each region of the input in order, every byte
in one ([regions](../detection/#regions)), the regions inside a region indented two spaces under
it, and beneath a type a lens unwraps, the lines of what it unwraps into, indented four. An INPUT
is a file, read as its bytes are, binary included; a directory, walked as `scan` walks one,
`--hidden` and `--no-ignore` reading what the walk skips; or the standard input, named `-` or
read where no INPUT is given. A container the walk opens, an archive, an executable, a database
or a media file, is detected as itself and then as each of its members, and `--no-open` detects
it as itself alone ([archives](../detection/#archives)). Several inputs put each one's path before its lines. `--json` writes each
input as one object of its `len`, `types`, each type with its `category` and its `fields` as an
object, and `regions`, with its `path` where it has one.

## lenses

```text
lenses [--json] [--lib FILE|DIR] [--shape|--shape-after|--kind|--let DECL] [--declare LINE]
```

`lenses` prints each lens a lens expression can name, the ones TREX ships and then the ones the
declarations declare, as the columns name, kind, source and what
([listing lenses](../records/#listing-lenses)). A shipped lens's kind is `cut` or `unwrap` and
its what is its description. A declared lens's kind is read from its expression, `cut` when
every way through it ends in a cut, `unwrap` when none does and `mixed` otherwise; its source is
its pattern file or `--declare`, and its what is the expression as written. `--json` writes an
array of objects.

## lib

```text
lib [--json]
lib --test [FILE|DIR]...
```

The shipped library, or as JSON ([the shipped library](../pattern-files/#the-shipped-library));
`--test` runs the `test` lines of pattern files, a lens's `test lens` lines among them, a
directory read as its `.trex` files, or the library's own where none is named
([tests](../pattern-files/#tests), [lenses](../pattern-files/#lenses)).

## grammar

```text
grammar (GRAMMAR_FILE | --grammar-text SRC) (FILE | --text STRING) [flags]
```

| Flag | Effect |
|---|---|
| `--start RULE` | The start symbol, the first rule otherwise ([grammars](../tools/#grammars)). |
| `--count` | The number of derivations. |
| `--best` | The most probable derivation's probability. |
| `--prob` | The total probability over every derivation. |
| `--segment TEXT --dict FILE` | Parses over the segmentations of run-together text ([segmentation](../tools/#segmentation)). |

## bpe

```text
bpe train CORPUS [--merges K] [--max-bytes N]
bpe encode (FILE | --text STRING) --model MODEL
```

`train` learns `K` merges from the first `N` bytes of a corpus and prints them; `encode`
segments text with a learned model ([byte-pair encoders](../tools/#byte-pair-encoders)).

## prefilter

```text
prefilter (FILE | --text STRING) [--literal L]... [--filter bloom|cuckoo|xor] [--verify]
```

Which literals might occur, from an approximate-membership filter over the input's n-grams;
`--verify` checks the filter reports every literal present ([prefilters](../tools/#prefilters)).

## compress

```text
compress (FILE | --text STRING) [flags]
```

Needs a build with the `compress` feature ([compression](../tools/#compression)).

| Flag | Effect |
|---|---|
| `--compare` | Every coder's bits per byte and speed. |
| `--no-baked` | Codes with no prior. `--baked`, the default, codes with it. |
| `--prior-cache DIR` | Maps the prior from DIR, writing it there on the first run. |
| `--max-bytes N` | Codes the first N bytes. |
| `--chunks N` | Codes N slices across the cores, `0` for every core. |
| `--gpu`, `--hybrid` | Code on the device, or on the device and the CPU at once. |
| `--second-mixer` | A second mixer weighted by the stream's rhythm, on the CPU coder. |

## Axis commands

Each reads one [axis](../axes/) of a `FILE` or `--text STRING`, prints a summary, and adds the
listings its flags ask for.

| Command | Flags |
|---|---|
| [`spectral`](../axes/spectral/) | `--segment`, `--bands`, `--timeline`, `--classify`, `--cp-threshold K`, `--cp-floor F`, `--cp-min-gap N`, `--json`, `--grain G` (`byte`, `token` or `super`, each supertoken over its tile), `--limit N` |
| [`seam`](../axes/seam/) | `--english`, `--order K`, `--passes N`, `--segment`, `--field`, `--cut-threshold K`, `--json`, `--grain G` (`byte`, `token` or `super`, each supertoken over its tile), `--limit N`, `--recover [FILE]`, `--compare-bpe`, `--words N`, `--seed N`, `--max-bytes N`, `--grain-separation` |
| [`redundancy`](../axes/redundancy/) | `--copies`, `--surprisal`, `--grain G` (`byte`, `token` or `super`, each supertoken over its tile), `--limit N` |
| [`shape`](../axes/shape/) | `--classes`, `--period`, `--segment`, `--group G`, `--template-strength S`, `--json`, `--grain G` (`token`, `byte` or `super`, each supertoken over its tile), `--limit N` |
| [`orbit`](../axes/orbit/) | `--group G`, `--collapse`, `--boundary`, `--same-as TEXT`, `--fields`, `--limit N` |
| [`magnitude`](../axes/magnitude/) | `--field`, `--jumps`, `--energy`, `--top K` (the `--energy` list, 3 by default), `--outliers`, `--numbers`, `--lens EXPR` (the numbers read through a lens, with `--numbers`), `--jump-threshold K`, `--outlier-sigma S`, `--grain G` (`token`, `byte` or `super`, each supertoken over its tile), `--limit N` |
| [`stress`](../axes/stress/) | `--field`, `--peaks`, `--fractures`, `--peak-min-depth D`, `--fracture-min-depth D`, `--indentation`, `--unpaired`, `--grain G` (`token`, `byte` or `super`, each supertoken over its tile), `--limit N` |
| [`flow`](../axes/flow/) | `--signal magnitude\|stress\|length`, `--grain token\|super`, `--field`, `--reversals`, `--analytic`, `--window N`, `--steady-band B`, `--limit N` |
| [`clock`](../axes/clock/) | `--spans N` |
| [`observe`](../axes/observation/) | `--grain byte\|token\|super`, `--field`, `--contested`, `--contested-threshold T`, `--contested-min-gap N` |
| [`echo`](../axes/echo/) | `--field`, `--group G`, `--structure`, `--top K` (8 by default), `--max-period-cv C`, `--grain G` (`token`, `byte` or `super`, each supertoken over its tile), `--limit N` |
| [`relation`](../axes/relation/) | `--edges`, `--field`, `--canonical`, `--references`, `--grain G` (`token`, `byte` or `super`, each supertoken's references over its tile, with `--references`), `--limit N` |
| [`gravity`](../axes/gravity/) | `--grain byte\|token\|super`, `--group G` (at the token grain, each token typed by its text under the group), `--field`, `--strain`, `--bound`, `--classes`, `--top K` (8 by default), `--limit N` |
| [`siblings`](../axes/siblings/) | `--by position\|content` (by content, each file's lines, tokens and supertokens paired with the first file's, a text layer's units cut from each file), `--exact` (with `--by content`, the tokens paired over the whole streams), `--grain G` (`byte`, `token` or `super`, each supertoken of the first file over its tile), `--limit N`. `trex siblings FILE FILE...` compares two files or more. |
| [`context`](../axes/context/) | `--fold window\|unit\|units\|enclosing\|echo\|regime\|phase\|key`, `--field`, `--period`, `--agreement`, `--token-window N`, `--unit-window N`, `--limit N` |
| [`units`](../axes/units/) | `--below NAME` (the layer whose units each unit contains), `--key text\|folded\|orbit`, `--group G` (with `--key orbit`, each token under the group), `--limit N` |
| [`memory`](../axes/memory/) | `--grain G` (`byte`, `token` or `super`, each supertoken over its tile), `--limit N` |

The commands that read tokens - every one above but `spectral`, `seam` and `redundancy` - also take the
declarations a scan takes, `--lib FILE|DIR`, `--shape ...`, `--shape-after ...`, `--kind ...`,
`--let ...` and `--declare ...`, and read the input as those declarations lex it. `observe` and
`gravity` take them at the token and [supertoken](../../explanation/architecture/#supertokens) grains; the byte grain reads no tokens and
refuses them.

At the supertoken grain, and in `context` and `units`, which always read supertokens, `--layer
NAME` names the units read: `role`, the role cut's; `line`, `sentence`, `clause`, `paragraph` or
`document`, the text's; `record`, the records of the cut detection reads the input through, a
table's rows past its header or a JSON Lines file's records, refused where a lens decodes the
input's bytes; or `partition`, the units `--partition FILE` gives, one a line, its start
and its end in bytes apart by a space, a tab or a comma, blank lines and lines starting `#` passed
over. With no layer, rule or partition given, the layer is the one detection reads the input
at: `line` where it reads as a log, `sentence` where it reads as prose, and `role` otherwise.
`--sentence-marks RULE` names the marks a sentence or a clause ends at: `marks`, every run
of `.`, `!` or `?` where space follows; `no_lowercase`, the default, such a run before a word that
does not begin in lowercase; or `not_abbreviated`, as `no_lowercase` but no `.` right after a
single capital letter or an abbreviation. `--line-ends RULE` names whether a line end ends one:
`no_lowercase`, the default, before a line that does not begin in lowercase, or `never`.
`--clause-marks RULE` names the marks a clause ends at beside its sentence's end: `every`, the
default, a `,`, `;`, `:` or a dash that does not open a line, or `strong`, every one but a comma.
A blank line ends a sentence, a clause and a paragraph under every rule. The first line names a
layer other than the role cut, `(super grain, sentence layer)`. A layer's flags at another grain,
a rule for a layer that reads no unit by it, and a partition beside another layer are refused;
`siblings` reads the first file's units, and its partition in the first file's bytes. `units`
reads `--below NAME` as `--layer` names a layer, but not `partition`, and gives each rule to
whichever of its two layers reads by it, refusing a rule that neither does.

`seam` takes, in a build with the `compress` feature, the coder's flags:

| Flag | Effect |
|---|---|
| `--compress` | The code length of the input under each coder. |
| `--warm-file FILE`, `--warm-bytes N` | Code after the first `N` bytes of `FILE`. |
| `--bench-coder`, `--chunks N` | Time the shipped coder, over N slices. |
| `--archive-dir DIR` | The code length of a directory's files coded separately and coded as one stream. |
| `--build-model CORPUS OUT` | Trains the byte model on a corpus and writes it. |
| `--model-vigilance RHO`, `--model-topk K` | Drop the rows a trained model's backoff already predicts, then keep the K most counted (600,000 by default). |
| `--merge-model A B WEIGHT OUT` | Adds B's counts, scaled by WEIGHT, to A's. |
| `--prune-model IN OUT RHO` | Drops the rows of a written model that its backoff already predicts. |

---
title: Matching
linkTitle: Matching
weight: 10
---

`Select-TrexMatch` is the module's `trex scan`, `Get-TrexLine` its `head`, `tail` and `lines`,
and `New-TrexIndex` its `index`. The examples are on [matching](../../matching/),
[windows](../../windows/) and [indexes](../../tools/#indexes).

## Select-TrexMatch

Finds every match of a TREX pattern in text, files or directories and writes each as a Trex.Match.

A pattern is TREX source text or a Trex.Pattern from New-TrexPattern; a source text is compiled against the session's atoms, or -Library's. Strings piped in are the lines of one input, as Get-Content writes a file's, each ending a line unless it ends with a newline of its own: a match may run from one string into the next, LineNumber counts across them, and -Context reads the strings around a match. Where the report writes the matches alone, each is written once the text holding it has arrived; a report read over the whole input, such as -Context, -NotMatch or -Count, is written after the last string. -PerString scans each string as an input of its own. -Path reads each file whole and scans it in one call, so a large input crosses into TREX once per file; a directory is walked with .gitignore and .ignore rules, skipping hidden and binary files, as the `trex` command walks one. A file named outright that holds a NUL byte is left unread and named in a warning, unless -Binary asks for it.

-Context adds the lines around each match, or the rest of the paragraph, block or other record a unit names; -NotMatch writes the lines no match touches instead, and -WholeLine keeps a match only where it covers its line. -FileType and -Texture keep the walked files of a type or a texture, and -Sort orders the files read.

Over a log whose entries run several lines, such as a stack trace under a stamped line, each entry plays the part of a line in -Context, -NotMatch, -Passthru and -Count, as it does for the `trex` command: a match brings in its whole entry, -Context counts entries, -NotMatch writes every line of each entry no match touches, and -Count counts entries. Where -Record, -RecordStart or -RecordSpan names a unit other than the entry, the entries play no part.

In place of the matches, -Raw writes their text and -Format a report template rendered at each, which reads `${path}`, `${line}` and `${col}` beside the registers, and `${@axis}` for what -Explain reads. -Count writes how many lines of each file contain a match and -CountMatches how many matches the file has, each as a Trex.MatchCount for a file with any, and over text as one count of every string, after the last. -FilesWithMatches and -FilesWithoutMatch write the path of each file with a match, or with none, and -Quiet one boolean. -Stats adds a Trex.ScanStats after the report.

-Json, -Color and -Passthru write what the `trex` command prints for the same scan, a string a line: -Json its `--json` report, -Color its text report painted as `--color` paints it, and -Passthru every line with the matches painted, as `--passthru` prints it to a console. A report names its inputs as the command's does, over a directory, several paths or paths piped in.

Several patterns scan as one set, each match naming the one that made it in its Pattern property: patterns given one by one are named by their text, and the members of a -PatternFile by the names the file gives, `let name = pattern`, or by their line numbers. -SingleMatch keeps each member's first match. -RequireMatch writes an error when no input had a match, for a script that stops on one.

One pattern's scan runs where -Backend says, the CPU engine or the device, or with -DualGrain as the byte and token grains in a pipeline, or with -ChunkSize over each input fed in chunks; every choice finds the same matches, and how the scan ran is written as verbose output.

-Bytes reads each pattern as a raw search, a byte-pattern matched anywhere in the input, with no token kinds. A file is read as its own bytes, a byte order mark among them, binary or not, and a walk opens file archives alone; -Decode reads it decoded as a token pattern's scan does. Over a file or -InputBytes, Start and Length count bytes, and each match's Bytes holds the bytes it matched. Text, and anything written as a string, reads a byte that is not text as U+FFFD. Over a string, offsets stay in UTF-16 code units and a match starting or ending inside a character raises, naming -Path and -InputBytes. -InputBytes reads a byte[] as a file holding those bytes is read: a token pattern decodes it. Piping an array reads each byte as the text of a number, since -InputObject is a string, so name the parameter. -LongestEnd fills each match's LongestEnd with where its longest reading ends, which -Format reads as `${longest_end}` and `${0:longest}`.

-AsJob takes every input first and then scans them all in one job that Get-Job, Wait-Job, Receive-Job and Stop-Job work on, and the command returns the job when its input ends. -Follow and -Index are refused with it: a followed file never ends, and -Index asks before it writes, which a job cannot.

Alias: `Select-TxMatch`

```powershell
Select-TrexMatch [[-Pattern] <Object[]>] [-InputObject] <string> [-PatternFile <string>] [-PerString] [-Bytes] [-Decode] [-LongestEnd] [-Library <Library>] [-List] [-Raw] [-Quiet] [-Context <string[]>] [-NotMatch] [-WholeLine] [-MaxCount <uint>] [-Format <string>] [-Json] [-ValueSpelling <ValueSpelling>] [-DurationUnit <DurationUnit>] [-Color] [-ColorDepth <ColorDepth>] [-Colors <string[]>] [-Passthru] [-Count] [-CountMatches] [-Record <string>] [-RecordStart <Object>] [-RecordSpan <Object>] [-Stats] [-SingleMatch] [-RequireMatch] [-Backend <Backend>] [-DualGrain] [-ChunkSize <uint>] [-Explain] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-WhatIf] [-Confirm] [<CommonParameters>]
Select-TrexMatch [[-Pattern] <Object[]>] [-Input] <Input> [-PatternFile <string>] [-Bytes] [-Decode] [-LongestEnd] [-Library <Library>] [-List] [-Raw] [-Quiet] [-Context <string[]>] [-NotMatch] [-WholeLine] [-MaxCount <uint>] [-Format <string>] [-Json] [-ValueSpelling <ValueSpelling>] [-DurationUnit <DurationUnit>] [-Color] [-ColorDepth <ColorDepth>] [-Colors <string[]>] [-Passthru] [-Count] [-CountMatches] [-Record <string>] [-RecordStart <Object>] [-RecordSpan <Object>] [-Stats] [-SingleMatch] [-RequireMatch] [-Backend <Backend>] [-DualGrain] [-ChunkSize <uint>] [-Explain] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-WhatIf] [-Confirm] [<CommonParameters>]
Select-TrexMatch [[-Pattern] <Object[]>] -Path <string[]> [-PatternFile <string>] [-Bytes] [-Decode] [-LongestEnd] [-Library <Library>] [-List] [-Raw] [-Quiet] [-Context <string[]>] [-NotMatch] [-WholeLine] [-MaxCount <uint>] [-Format <string>] [-Json] [-ValueSpelling <ValueSpelling>] [-DurationUnit <DurationUnit>] [-Color] [-ColorDepth <ColorDepth>] [-Colors <string[]>] [-Passthru] [-Count] [-CountMatches] [-FilesWithMatches] [-FilesWithoutMatch] [-Record <string>] [-RecordStart <Object>] [-RecordSpan <Object>] [-Stats] [-SingleMatch] [-RequireMatch] [-Backend <Backend>] [-DualGrain] [-ChunkSize <uint>] [-Explain] [-Hidden] [-NoIgnore] [-NoOpen] [-Binary] [-Include <string[]>] [-FileType <string[]>] [-ExcludeFileType <string[]>] [-Sort <SortKey>] [-Descending] [-Texture <RegionKind[]>] [-ExcludeTexture <RegionKind[]>] [-Index] [-NoIndex] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Follow] [-KeepCount] [-WhatIf] [-Confirm] [<CommonParameters>]
Select-TrexMatch [[-Pattern] <Object[]>] -LiteralPath <string[]> [-PatternFile <string>] [-Bytes] [-Decode] [-LongestEnd] [-Library <Library>] [-List] [-Raw] [-Quiet] [-Context <string[]>] [-NotMatch] [-WholeLine] [-MaxCount <uint>] [-Format <string>] [-Json] [-ValueSpelling <ValueSpelling>] [-DurationUnit <DurationUnit>] [-Color] [-ColorDepth <ColorDepth>] [-Colors <string[]>] [-Passthru] [-Count] [-CountMatches] [-FilesWithMatches] [-FilesWithoutMatch] [-Record <string>] [-RecordStart <Object>] [-RecordSpan <Object>] [-Stats] [-SingleMatch] [-RequireMatch] [-Backend <Backend>] [-DualGrain] [-ChunkSize <uint>] [-Explain] [-Hidden] [-NoIgnore] [-NoOpen] [-Binary] [-Include <string[]>] [-FileType <string[]>] [-ExcludeFileType <string[]>] [-Sort <SortKey>] [-Descending] [-Texture <RegionKind[]>] [-ExcludeTexture <RegionKind[]>] [-Index] [-NoIndex] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Follow] [-KeepCount] [-WhatIf] [-Confirm] [<CommonParameters>]
Select-TrexMatch [[-Pattern] <Object[]>] -InputBytes <byte[]> [-PatternFile <string>] [-Bytes] [-Decode] [-LongestEnd] [-Library <Library>] [-List] [-Raw] [-Quiet] [-Context <string[]>] [-NotMatch] [-WholeLine] [-MaxCount <uint>] [-Format <string>] [-Json] [-ValueSpelling <ValueSpelling>] [-DurationUnit <DurationUnit>] [-Color] [-ColorDepth <ColorDepth>] [-Colors <string[]>] [-Passthru] [-Count] [-CountMatches] [-Record <string>] [-RecordStart <Object>] [-RecordSpan <Object>] [-Stats] [-SingleMatch] [-RequireMatch] [-Backend <Backend>] [-DualGrain] [-ChunkSize <uint>] [-Explain] [-Binary] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-WhatIf] [-Confirm] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-AsJob` | `switch` |  | Takes every input, then scans them all in one job and returns the job when the input ends. |
| `-Backend` | [Trex.Backend](../types/#trexbackend) |  | The engine one pattern's scan runs on: Auto when absent, Cpu, or Gpu, which falls back to the CPU with a note where the device cannot take the scan. |
| `-Binary` | `switch` |  | Reads files that hold a NUL byte, which a walk treats as binary. |
| `-Bytes` | `switch` |  | Reads every pattern given as text as a raw search: a byte-pattern matched anywhere in the input, which reads a file as its own bytes, a byte order mark among them, binary or not, at byte offsets. |
| `-ChunkSize` | `uint` |  | Feeds each input to one pattern's scan in chunks of this many bytes, as a stream arrives. |
| `-Color` | `switch` |  | Writes the report as the `trex` command prints it, a line a string, painted: each match's span and text, or with its path, line and column over a directory, several paths or paths piped in; -Context, -Explain and -NotMatch add their lines as the command's flags do. |
| `-ColorDepth` | [Trex.ColorDepth](../types/#trexcolordepth) |  | The color depth at which -Color and -Passthru paint, as the `trex` command's `--color` names it: None, which paints nothing, as `--color never`; Ansi16, Ansi256 or TrueColor. What the environment says when absent, as `--color always` reads it. |
| `-Colors` | `string[]` |  | A role's paint for -Color and -Passthru, as the `trex` command's `--colors` takes it: `match:fg:red`, `path:bg:#202020`, `line:style:bold`, `kind:NAME:...` for a token kind, `capture:NAME:...` for a register. |
| `-Context` | `string[]` |  | The lines to add around each match: one count for both sides, or two, the lines before and the lines after. A record unit in place of a count, such as `paragraph` or `block`, adds the rest of the record holding the match on that side, and `record` names the one -Record, -RecordStart or -RecordSpan defines. |
| `-Count` | `switch` |  | Writes how many records of each file contain a match, or under -NotMatch contain no match, as a Trex.MatchCount for each file with any; over text, one count of every string, after the last. A record is a line unless -Record, -RecordStart or -RecordSpan says otherwise. |
| `-CountMatches` | `switch` |  | Writes how many matches each file has, as -Count writes the records with one; under -NotMatch it counts the records no match touches. |
| `-Decode` | `switch` |  | With -Bytes, reads a file decoded, as a token pattern's scan reads one, in place of its own bytes. |
| `-Descending` | `switch` |  | Reverses the order -Sort names. |
| `-DualGrain` | `switch` |  | Runs one pattern's scan as the byte grain and the token grain in a pipeline, writing their timing as verbose output. |
| `-DurationUnit` | [Trex.DurationUnit](../types/#trexdurationunit) |  | The unit in which -Json writes a duration, as the `trex` command's `--duration-unit` takes it: Nanoseconds when absent, Milliseconds or Seconds. |
| `-ExcludeFileType` | `string[]` |  | Drops a walked file of one of these types. |
| `-ExcludeTexture` | [Trex.RegionKind](../types/#trexregionkind)[] |  | Drops a walked file whose text reads mostly as one of these. |
| `-Explain` | `switch` |  | Adds what each match is made of: its tokens' kinds, the checks its guarded kinds passed, and every axis the pattern read at it. |
| `-FilesWithMatches` | `switch` |  | Writes the path of each file with a match, or under -NotMatch each file with a record no match touches. |
| `-FilesWithoutMatch` | `switch` |  | Writes the path of each file with no match, or under -NotMatch each file in which every record has one. |
| `-FileType` | `string[]` |  | Keeps a walked file only when it is of one of these types, under ripgrep's names: `rust`, `py`, `js`, `log` and the rest. |
| `-Follow` | `switch` |  | After each file's -Tail, its open -Lines range or the whole of it, scans what it gains as it grows, writing each match once nothing that arrives later can change it, until the pipeline is stopped. A file truncated, replaced or removed is a new input, its -MaxCount count started again. |
| `-Format` | `string` |  | A report template to write at each match in place of the match: `${name}` a register, `${path}`, `${line}` and `${col}` its file, line and column, `${start}` and `${end}` its offsets in the units Start counts, `${longest_end}` and `${0:longest}` its longest end, `${@axis}` an axis the pattern read. |
| `-Head` | `uint` |  | Scans the first this many lines of each input, or records of -Record, reading a file no further. |
| `-Hidden` | `switch` |  | Reads hidden files and directories a walk would skip. |
| `-Include` | `string[]` |  | Keeps a walked file only when a glob matches it (`*.log`), or drops it for a glob that starts with `!`. |
| `-Index` | `switch` |  | Writes each directory's index from the files this scan reads, so every later scan of the tree opens only the files that can match. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to scan, read in place as the string it was made from. One pattern's scan of the whole input reads the lex the input keeps and keeps the one it makes, and -Head, -Tail and -Lines find their lines from the line feeds it keeps. Each input piped in is scanned on its own. |
| `-InputBytes` | `byte[]` |  | A byte[] to scan, read as a file holding those bytes is read. Name this parameter: piping an array reads each byte as the text of a number. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to scan. Strings piped in are the lines of one input, as Get-Content writes a file's, unless -PerString is given. |
| `-Json` | `switch` |  | Writes the matches as the `trex` command's `--json` writes them: an array for the text -InputObject gives or a string under -PerString; over strings piped in, each match's object as it settles, as the command writes a stream on its standard input, or one array after the last string where a flag reads the whole input; over a directory, several paths or paths piped in, one array of every match after the last input, each object naming its path, line and column. |
| `-KeepCount` | `switch` |  | With -Follow and -MaxCount, keeps a file's count when it is truncated, replaced or removed, in place of starting it again. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms a source-text pattern is compiled against, in place of the session's. |
| `-Lines` | `object` |  | Scans a range of lines of each input, or records of -Record, counted from one: `"100..200"`, `"100.."`, `"..200"`, `"7"`, or PowerShell's `100..200`. A match counts only if it is wholly inside the part read, and every match reports the input's own line and offset. |
| `-List` | `switch` |  | Writes only the first match of each input. |
| `-LiteralPath` | `string[]` | By name | Files or directories to scan, read as written, as Get-ChildItem pipes them. |
| `-LongestEnd` | `switch` |  | Fills each match's LongestEnd with where its longest reading ends, or adds it to what -Json and -Color write. |
| `-MaxCount` | `uint` |  | Writes or counts at most this many matches, or lines under -NotMatch, of each input. |
| `-NoIgnore` | `switch` |  | Reads files an ignore rule excludes. |
| `-NoOpen` | `switch` |  | Reads an archive or an executable as one input rather than each of its members as an input of its own, named a.zip/dir/file or app.exe/.text. |
| `-NoIndex` | `switch` |  | Reads no index, whatever the trees contain. |
| `-NotMatch` | `switch` |  | Writes the lines no match touches, each as a Trex.Match of the whole line with no registers. |
| `-Passthru` | `switch` |  | Writes every line of each input as the `trex` command's `--passthru` prints it, a line a string, the matches painted: where the report names its inputs, with its path and line number ahead of it, joined by `:` for a line with a match and by `-` for the rest. -ColorDepth None writes the lines unpainted. |
| `-Path` | `string[]` |  | Files or directories to scan; wildcards expand. |
| `-Pattern` | `object[]` |  | The patterns: TREX source text or Trex.Pattern objects; several scan as one set. |
| `-PatternFile` | `string` |  | A pattern file whose members scan as one set: each `let name = pattern` line under its name and each bare pattern line under its line number, with the file's declarations in force. Text to scan beside it is piped in or named with -InputObject, since a first argument by position is read as -Pattern. |
| `-PerString` | `switch` |  | Scans each string piped in as an input of its own, rather than as the next line of one input. |
| `-Quiet` | `switch` |  | Writes only whether any input matched, once, after every input. |
| `-Raw` | `switch` |  | Writes the matched text rather than match objects. |
| `-RecordSpan` | `object` |  | A pattern whose every match is a record, for -Count and -Context record. |
| `-RecordStart` | `object` |  | A pattern whose every match starts a record that runs to the next, for -Count and -Context record. |
| `-RequireMatch` | `switch` |  | Writes an error after the last input when no input had a match, or under -NotMatch when every line of every input had one. |
| `-SingleMatch` | `switch` |  | Keeps the first match of each pattern of a set in each input, where several patterns or -PatternFile give one. |
| `-Sort` | [Trex.SortKey](../types/#trexsortkey) |  | Orders the files read: by path, or by the time each was last written, read or created, oldest first. |
| `-Stats` | `switch` |  | Writes a Trex.ScanStats after the report: the matches, the lines they touch, the inputs scanned and those with a match, the bytes scanned and the time taken. |
| `-Tail` | `uint` |  | Scans the last this many lines of each input, or records of -Record, reading a file backward from its end. |
| `-Texture` | [Trex.RegionKind](../types/#trexregionkind)[] |  | Keeps a walked file only when its text reads mostly as one of these. A walked file that cannot be read is kept, and reading it writes the error. |
| `-Record` | `string` |  | What a record is for -Count and -Context record, and what -Head, -Tail and -Lines count: a line when absent, or a unit Find-TrexRecord reads, such as `paragraph`, `file` or `block`. |
| `-ValueSpelling` | [Trex.ValueSpelling](../types/#trexvaluespelling) |  | How -Json spells a typed register's value, as the `trex` command's `--values` takes it: Exact when absent, a JSON number only where a double holds the value; Natural, a number throughout; or Tagged, its kind and its exact text. |
| `-WholeLine` | `switch` |  | Keeps a match only where it covers its line, from the first character that is not whitespace to the last. |

Writes [Trex.Match](../types/#trexmatch), `string`, `bool`, [Trex.MatchCount](../types/#trexmatchcount), [Trex.ScanStats](../types/#trexscanstats).

## Test-TrexMatch

Tells whether a TREX pattern matches text or the files named.

With several inputs the answer is whether any of them matched, and with several patterns whether any of them did. -Head, -Tail and -Lines test only the first lines of each input, its last, or a range of them, counted in records of -Record where it names one; a match counts only if it is wholly inside. -First and -Last are -Head and -Tail.

-Bytes reads each pattern as a raw search, as Select-TrexMatch's does, and -InputBytes reads a byte[] as a file holding those bytes is read.

Alias: `Test-TxMatch`

```powershell
Test-TrexMatch [[-Pattern] <Object[]>] [-InputObject] <string> [-PatternFile <string>] [-Bytes] [-Decode] [-Library <Library>] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [<CommonParameters>]
Test-TrexMatch [[-Pattern] <Object[]>] [-Input] <Input> [-PatternFile <string>] [-Bytes] [-Decode] [-Library <Library>] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [<CommonParameters>]
Test-TrexMatch [[-Pattern] <Object[]>] -Path <string[]> [-PatternFile <string>] [-Bytes] [-Decode] [-Library <Library>] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [<CommonParameters>]
Test-TrexMatch [[-Pattern] <Object[]>] -InputBytes <byte[]> [-PatternFile <string>] [-Bytes] [-Decode] [-Library <Library>] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Bytes` | `switch` |  | Reads every pattern given as text as a raw search: a byte-pattern matched anywhere in the input, which reads a file as its own bytes, a byte order mark among them, binary or not. |
| `-Decode` | `switch` |  | With -Bytes, reads a file decoded, as a token pattern's scan reads one, in place of its own bytes. |
| `-Head` | `uint` |  | Tests the first this many lines of each input, or records of -Record, reading a file no further. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to test, read in place as the string it was made from; each input piped in is tested on its own. |
| `-InputBytes` | `byte[]` |  | A byte[] to test, read as a file holding those bytes is read. Name this parameter: piping an array reads each byte as the text of a number. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to test; each string piped in is tested on its own. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms a source-text pattern is compiled against, in place of the session's. |
| `-Lines` | `object` |  | Tests a range of lines, or records of -Record, counted from one: `"100..200"`, `"100.."`, `"..200"`, `"7"`, or PowerShell's `100..200`. |
| `-Path` | `string[]` |  | Files to test; wildcards expand. |
| `-Pattern` | `object[]` |  | The patterns: TREX source text or Trex.Pattern objects. |
| `-PatternFile` | `string` |  | A pattern file whose members are tested as one set. Text to test beside it is piped in or named with -InputObject, since a first argument by position is read as -Pattern. |
| `-Tail` | `uint` |  | Tests the last this many lines of each input, or records of -Record, reading a file backward from its end. |
| `-Record` | `string` |  | What -Head, -Tail and -Lines count: a line when absent, or a unit Find-TrexRecord reads, such as `paragraph` or `block`. |

Writes `bool`.

## Get-TrexLine

Writes an input's first lines, its last, or a range of them, as the `trex` command's head, tail and lines print them.

-Head N writes the first N lines, read no further than the Nth newline; -Tail N the last N, read backward from the file's end; -Lines a range, `"100..200"`, `"100.."`, `"..200"`, or PowerShell's own `100..200`. -Record counts paragraphs, blocks or another record unit instead of lines. -First and -Last are -Head and -Tail. Each line is a Trex.Line with its number in the input; -Passthru writes the lines as strings, a `==> path <==` header ahead of each file's where several are read, as the `trex` command prints them. Through a Trex.Input that maps a file, each line's Bytes has its bytes exactly, and its Text reads a byte that is not text as U+FFFD.

-Follow writes the lines each file gains as it grows, after its tail or its open range, through truncation and rotation, which it writes as a warning, until the pipeline is stopped.

Alias: `Get-TxLine`

```powershell
Get-TrexLine [-Path] <string[]> [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Follow] [-Passthru] [-Binary] [-Hidden] [-NoIgnore] [-NoOpen] [<CommonParameters>]
Get-TrexLine -LiteralPath <string[]> [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Follow] [-Passthru] [-Binary] [-Hidden] [-NoIgnore] [-NoOpen] [<CommonParameters>]
Get-TrexLine -InputObject <string> [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Passthru] [<CommonParameters>]
Get-TrexLine -Input <Input> [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Passthru] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Binary` | `switch` |  | Reads files that hold a NUL byte, which a walk treats as binary. |
| `-Follow` | `switch` |  | Writes the lines each file gains as it grows, after its tail or its open range, until the pipeline is stopped. |
| `-Head` | `uint` |  | Writes the first this many lines, or records of -Record. |
| `-Hidden` | `switch` |  | Reads hidden files and directories a walk would skip. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from: its lines are found from the line feeds the input keeps of each part of its text, so a window deep in a long text reads only its two ends. Each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | Text to read; each string piped in is read on its own. |
| `-Lines` | `object` |  | Writes a range of lines, or records of -Record, counted from one: `"100..200"`, `"100.."`, `"..200"`, `"7"`, or PowerShell's `100..200`. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, read as written, as Get-ChildItem pipes them. |
| `-NoIgnore` | `switch` |  | Reads files an ignore rule excludes. |
| `-NoOpen` | `switch` |  | Reads an archive or an executable as one input rather than each of its members as an input of its own, named a.zip/dir/file or app.exe/.text. |
| `-Passthru` | `switch` |  | Writes the lines as strings, as the `trex` command prints them. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |
| `-Tail` | `uint` |  | Writes the last this many lines, or records of -Record. |
| `-Record` | `string` |  | What -Head, -Tail and -Lines count: a line when absent, or a unit Find-TrexRecord reads, such as `paragraph` or `block`. |

Writes [Trex.Line](../types/#trexline), `string`.

## New-TrexPattern

Compiles a TREX pattern against the atoms in force, for reuse across commands and as an object with IsMatch, Find, FindAll, Replace and Split methods.

The source is read as `trex PATTERN` reads it: a raw search where its signs are a byte search's, a token pattern where they are a token pattern's; -Tokens names a token pattern, and the pattern's Reading and Reason say which was read and why. The pattern keeps the atoms it was compiled against, so it matches the same way wherever it is passed later. -Bytes compiles a raw search, a byte-pattern matched anywhere in the input, which keeps how -Bytes and -Decode read a file. Each method takes a string, a byte[] read as a file containing those bytes is read, or a Trex.Input from New-TrexInput, read as the string it was made from.

Alias: `New-TxPattern`

```powershell
New-TrexPattern [-Pattern] <string> [-Library <Library>] [-Bytes] [-Tokens] [-Decode] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Bytes` | `switch` |  | Compiles a raw search: a byte-pattern matched anywhere in the input, which reads a file as its own bytes, a byte order mark among them, binary or not, at byte offsets. |
| `-Decode` | `switch` |  | With -Bytes, reads a file decoded, as a token pattern's scan reads one, in place of its own bytes. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms to compile against, in place of the session's. |
| `-Pattern` | `string` | By value | The pattern's source text. |
| `-Tokens` | `switch` |  | Compiles a token pattern, whatever trex's inference would read in the source. |

Writes [Trex.Pattern](../types/#trexpattern).

## New-TrexInput

Holds a text with the readings TREX keeps of it, for a script that reads one text more than once.

A cmdlet handed a string reads it anew on the first call, and through an input of the module's own from the second call over the same string. A `Trex.Input` holds the text from the start: the first operation to need a reading of it, such as the lex a scan reads, makes it, and every later operation through the same input reads what is kept. Each writes what it writes over the string. What is kept counts against the limit Set-TrexLatticeMemory sets. `Dispose()` lets go of the text and of every reading kept.

A string given by position or by -InputObject is held as the caller's own string, and the first operation that reads the input makes its text, so making the input copies nothing.

-Path and -LiteralPath read one file once and hold its text, decoded as a scan reads a file. Every call through that input reads it as a string of the file's text, a raw search among them, and a match found through it names no file. What is written to the file afterwards changes nothing the input reads.

-Map maps the file in place of reading it, and every call through the input reads the file's bytes as they are at that call, as -InputBytes reads an array under a raw search: Start and Length count bytes, each match's Bytes has the bytes it matched, and text written out reads a byte that is not text as U+FFFD. Edit-TrexText and Protect-TrexText write a map's edited bytes as a byte[], exactly, and a line Get-TrexLine writes has its Bytes; ConvertFrom-TrexText reads the bytes as text for its field values. The readings the input keeps carry a key of their source bytes, so a call after the file changed drops them and makes them again. Nothing stops this process or another from writing to the file while a call reads it.

Strings piped in are the lines of one input, as Select-TrexMatch reads strings piped to it: each string ends a line, and the one input is written when the pipeline ends. Piping a file's lines in is much slower than `New-TrexInput -Path ./app.log` or `New-TrexInput (Get-Content ./app.log -Raw)`, which take the text whole, because PowerShell hands the lines over one at a time. The joined lines end in a line feed alone, so where the file's lines end in CR LF a match's offset is its offset in the joined text and not in the file. A file piped in, as Get-Item writes one, is read as -LiteralPath reads it and makes an input of its own. An empty pipe makes no input.

Alias: `New-TxInput`

```powershell
New-TrexInput [-InputObject] <string> [<CommonParameters>]
New-TrexInput -Path <string> [-Map] [<CommonParameters>]
New-TrexInput -LiteralPath <string> [-Map] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-InputObject` | `string` | Via `-PipedLine` | The text to hold; strings piped in are the lines of one input. |
| `-LiteralPath` | `string` | By name | The file whose text is read once and held, its path as written, as Get-Item pipes one. |
| `-Map` | `switch` |  | Maps the file in place of reading it. Every operation then reads the file's bytes as they are at that call, as -InputBytes reads an array under a raw search: Start and Length count bytes, and each match's Bytes has the bytes it matched. |
| `-Path` | `string` |  | The file whose text is read once and held; wildcards expand, and the path names one file. |

Writes [Trex.Input](../types/#trexinput).

## Get-TrexFile

Lists the files a scan of the paths would read, without scanning them.

The walk is Select-TrexMatch's: .gitignore and .ignore rules applied, hidden files skipped unless -Hidden asks for them, and -Include and -FileType keeping what it finds, while a file named outright is listed whatever they say. A file holding a NUL byte is binary and is left out, named or found, as Select-TrexMatch leaves it unread, unless -Binary asks for it. -Texture and -ExcludeTexture read every file listed, named or found, as the `trex` command's `--files` does, and -Classify reads each file's texture into its Texture without filtering.

Alias: `Get-TxFile`

```powershell
Get-TrexFile [[-Path] <string[]>] [-Hidden] [-NoIgnore] [-NoOpen] [-Binary] [-Include <string[]>] [-FileType <string[]>] [-ExcludeFileType <string[]>] [-Texture <RegionKind[]>] [-ExcludeTexture <RegionKind[]>] [-Sort <SortKey>] [-Descending] [-Classify] [-IncludeTotalCount] [-Skip <ulong>] [-First <ulong>] [<CommonParameters>]
Get-TrexFile -LiteralPath <string[]> [-Hidden] [-NoIgnore] [-NoOpen] [-Binary] [-Include <string[]>] [-FileType <string[]>] [-ExcludeFileType <string[]>] [-Texture <RegionKind[]>] [-ExcludeTexture <RegionKind[]>] [-Sort <SortKey>] [-Descending] [-Classify] [-IncludeTotalCount] [-Skip <ulong>] [-First <ulong>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Binary` | `switch` |  | Lists files that hold a NUL byte, which a scan treats as binary and leaves unread. |
| `-Classify` | `switch` |  | Writes the kind each file's text mostly reads as into its Texture, and a table's period into its Period. |
| `-Descending` | `switch` |  | Reverses the order -Sort names. |
| `-ExcludeFileType` | `string[]` |  | Drops a walked file of one of these types. |
| `-ExcludeTexture` | [Trex.RegionKind](../types/#trexregionkind)[] |  | Drops a file whose text reads mostly as one of these. |
| `-FileType` | `string[]` |  | Keeps a walked file only when it is of one of these types, under ripgrep's names, which Get-TrexFileType lists. |
| `-First` | `ulong` |  | Writes at most this many files. |
| `-Hidden` | `switch` |  | Lists hidden files and directories a walk would skip. |
| `-Include` | `string[]` |  | Keeps a walked file only when a glob matches it (`*.log`), or drops it for a glob that starts with `!`. |
| `-IncludeTotalCount` | `switch` |  | Writes the count of every file after the page, which walks every path. |
| `-LiteralPath` | `string[]` | By name | Files or directories to walk, read as written, as Get-ChildItem pipes them. |
| `-NoIgnore` | `switch` |  | Lists files an ignore rule excludes. |
| `-NoOpen` | `switch` |  | Lists an archive or an executable as one file rather than each of its members as a file of its own, named a.zip/dir/file or app.exe/.text. |
| `-Path` | `string[]` | By value | Files or directories to walk; wildcards expand. The current directory where none is named. |
| `-Skip` | `ulong` |  | Leaves out this many files first. |
| `-Sort` | [Trex.SortKey](../types/#trexsortkey) |  | Orders the files: by path, or by the time each was last written, read or created, oldest first. |
| `-Texture` | [Trex.RegionKind](../types/#trexregionkind)[] |  | Keeps a file only when its text reads mostly as one of these. |

Writes [Trex.File](../types/#trexfile), and with -IncludeTotalCount PowerShell's total count last.

## Get-TrexFileType

Lists the file types -FileType and -ExcludeFileType take, each with the globs that match a file of that type: ripgrep's types, under ripgrep's names.

Alias: `Get-TxFileType`

```powershell
Get-TrexFileType [[-Name] <string>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Name` | `string` |  | Only the types whose name matches; wildcards apply. |

Writes [Trex.FileType](../types/#trexfiletype).

## New-TrexIndex

Writes the index of each tree named at its root, so every later scan of the tree opens only the files that can match.

The tree is walked as a scan walks it, with .gitignore and .ignore rules applied and hidden files skipped unless asked for. Select-TrexMatch reads the index of each directory it scans without being asked, and -Index writes one while it scans. -AsJob confirms each index first and then writes them all in one job that Get-Job, Wait-Job, Receive-Job and Stop-Job work on, and the command returns the job when its input ends.

Alias: `New-TxIndex`

```powershell
New-TrexIndex [-Path] <string[]> [-Hidden] [-NoIgnore] [-Include <string[]>] [-WhatIf] [-Confirm] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-AsJob` | `switch` |  | Confirms each index, then writes them all in one job and returns the job when the input ends. |
| `-Hidden` | `switch` |  | Indexes hidden files and directories a walk would skip. |
| `-Include` | `string[]` |  | Indexes a walked file only when a glob matches it, or drops it for a glob that starts with `!`. |
| `-NoIgnore` | `switch` |  | Indexes files an ignore rule excludes. |
| `-Path` | `string[]` | By value | The trees to index; wildcards expand. |

Writes [Trex.IndexInfo](../types/#trexindexinfo).

## Get-TrexIndex

Writes what is in the index at each tree's root.

Alias: `Get-TxIndex`

```powershell
Get-TrexIndex [-Path] <string[]> [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Path` | `string[]` | By value | The trees whose index to read; wildcards expand. |

Writes [Trex.IndexInfo](../types/#trexindexinfo).

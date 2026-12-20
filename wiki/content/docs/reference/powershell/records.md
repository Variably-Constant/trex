---
title: Records and tokens
linkTitle: Records and tokens
weight: 40
---

`Get-TrexToken` reads an input as tokens, `Get-TrexDetection` reports what it is ([detection](../../detection/)), `Get-TrexRecord` reads it as records, `Get-TrexRecordShape` as
the record shapes it repeats (the module's `trex templates`), and `Find-TrexRecord` as the
records holding a combination of patterns. `ConvertTo-TrexPattern` is the module's `trex infer`,
and `ConvertFrom-TrexText` turns lines into objects with a pattern it built. The examples are on
[records](../../records/) and [building patterns](../../building-patterns/).

## Get-TrexToken

Lists the tokens TREX reads an input as, with each token's kind and its value parsed as that kind.

The input's bytes are read through detection, or through the lens expression -Lens gives, such as `compress` or `base64? compress`, and the positions are in the text the reading's cut read. A lens that cannot read the input gives a warning, and the input is read through detection; an XML entity whose references the cut keeps as written gives one too. -Verbose names the lenses detection applied. The atoms in force decide the lex: a declared shape or kind is one token of its own name. Whitespace is left out unless -IncludeWhitespace asks for it, since a pattern never matches it. A file named outright whose bytes, as the cut reads them, hold a NUL byte is left unread and named in a warning, unless -Binary asks for it; a walk passes over one. A path naming a container, an archive, an executable or a database, lists every member's tokens, each naming its member, and a path naming one member, `app.db/users`, lists that member alone; over a database member each token names the row and the column it is in. -Supertokens, or -Super, writes the supertokens in place of the tokens: each unit of the cut's partition and of its layers as a Trex.Unit, with what its fold says. A reading the system refused memory raises an InsufficientMemoryException, one it refused a spill store an IOException, and where `TREX_SPILL` has a value the reading does not take, an ArgumentException, each with the reading's words.

Alias: `Get-TxToken`

```powershell
Get-TrexToken [-InputObject] <string> [-IncludeWhitespace] [-Supertokens] [-Lens <string>] [-Library <Library>] [-IncludeTotalCount] [-Skip <ulong>] [-First <ulong>] [<CommonParameters>]
Get-TrexToken [-Input] <Input> [-IncludeWhitespace] [-Supertokens] [-Lens <string>] [-Library <Library>] [-IncludeTotalCount] [-Skip <ulong>] [-First <ulong>] [<CommonParameters>]
Get-TrexToken -Path <string[]> [-Binary] [-IncludeWhitespace] [-Supertokens] [-Lens <string>] [-Library <Library>] [-IncludeTotalCount] [-Skip <ulong>] [-First <ulong>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Binary` | `switch` |  | Reads files whose bytes, as the reading's cut reads them, hold a NUL byte, which a walk passes over. |
| `-First` | `ulong` |  | Writes at most this many tokens, counted across every input. |
| `-IncludeTotalCount` | `switch` |  | Writes the count of every token after the page, which reads every input. |
| `-IncludeWhitespace` | `switch` |  | Writes the whitespace between tokens too. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to lex, as the string it was made from; each input piped in is lexed on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to lex; each string piped in is lexed on its own. |
| `-Lens` | `string` |  | The lens expression the input is read through in place of detection, such as `compress` or `base64? compress`. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms that decide the lex, in place of the session's. |
| `-Path` | `string[]` |  | Files to lex; wildcards expand. |
| `-Skip` | `ulong` |  | Leaves out this many tokens first, counted across every input. |
| `-Supertokens` | `switch` |  | Writes the supertokens in place of the tokens: each unit of the cut's partition and of its layers as a Trex.Unit, with what its fold says. Alias `-Super`. |

Writes [Trex.Token](../types/#trextoken), or [Trex.Unit](../types/#trexunit) with -Supertokens.

## Get-TrexDetection

Reports what an input is: the types its bytes read as, strongest first, each with its evidence and the lens that reads it, and the regions inside it that read as a type of their own.

A string is read as its UTF-8 bytes. A file is read as its bytes are, binary included, and a directory is walked as Select-TrexMatch walks one; -Hidden and -NoIgnore read what the walk skips. A container the walk opens, an archive, an executable, a database or a media file, is detected as itself and then as each of its members, unless -NoOpen reads it as one input ([archives](../../detection/#archives)). Start and Length count UTF-16 code units of a string and bytes of a file; the evidence, and what a lens unwraps, count bytes.

-AsJob takes every input first and then detects them all in one job that Get-Job, Wait-Job, Receive-Job and Stop-Job work on, and the command returns the job when its input ends.

Alias: `Get-TxDetection`

```powershell
Get-TrexDetection [-InputObject] <string> [<CommonParameters>]
Get-TrexDetection [-Input] <Input> [<CommonParameters>]
Get-TrexDetection -Path <string[]> [-Hidden] [-NoIgnore] [-NoOpen] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-AsJob` | `switch` |  | Takes every input, then detects them all in one job and returns the job when the input ends. |
| `-Hidden` | `switch` |  | Reads hidden files and directories a walk would skip. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from: its text is not copied, and the detection reads what the input keeps and keeps what it makes. Each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-NoIgnore` | `switch` |  | Reads files an ignore rule excludes. |
| `-NoOpen` | `switch` |  | Reads an archive, an executable or another container as one input, without its members. Otherwise a container is one input and then each of its members another, named a.zip/dir/file or app.exe/.text. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |

Writes [Trex.Detection](../types/#trexdetection).

## Get-TrexRecord

Splits an input into records: lines, paragraphs, blocks, or the other units TREX reads a record as.

-Record takes `line`, `paragraph`, `file`, `period`, `seam`, `bind`, `auto`, `texture`, `shape`, `block` or `unit`, as the `trex` command's --record does.

Alias: `Get-TxRecord`

```powershell
Get-TrexRecord [-InputObject] <string> [[-Record] <string>] [<CommonParameters>]
Get-TrexRecord [-Input] <Input> [[-Record] <string>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to split, as the string it was made from, its text not copied; each input piped in is split on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to split. |
| `-Record` | `string` |  | What a record is; `line` when absent. |

Writes [Trex.Record](../types/#trexrecord).

## Get-TrexRecordShape

Lists the record shapes an input repeats, most frequent first: each distinct sequence of token kinds once, with how many records have it.

A position whose text differs across the records is written as its kind. A record is a line unless -Record, -RecordStart or -RecordSpan says what it is, and every string piped in, or every file named, is read as one stream. -Rare keeps only the shapes that cover fewer records than the cut: the mean when -Cut is absent, a count such as `5`, or a share such as `1%`. -Against reads other inputs the same way and marks each shape novel where no shape of theirs would accept its records, and -Novel keeps only those.

-Head, -Tail and -Lines read only the first records of each input, its last, or a range of them, counted in the unit a record is; -First and -Last are -Head and -Tail. -Against reads its inputs whole. A file named outright that holds a NUL byte is left unread and named in a warning, unless -Binary asks for it; a walk passes over one.

Alias: `Get-TxRecordShape`

```powershell
Get-TrexRecordShape [-InputObject] <string> [-Record <string>] [-RecordStart <Object>] [-RecordSpan <Object>] [-Against <string[]>] [-Novel] [-Rare] [-Cut <string>] [-Hidden] [-NoIgnore] [-NoOpen] [-Binary] [-Library <Library>] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [<CommonParameters>]
Get-TrexRecordShape [-Input] <Input> [-Record <string>] [-RecordStart <Object>] [-RecordSpan <Object>] [-Against <string[]>] [-Novel] [-Rare] [-Cut <string>] [-Hidden] [-NoIgnore] [-NoOpen] [-Binary] [-Library <Library>] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [<CommonParameters>]
Get-TrexRecordShape -Path <string[]> [-Record <string>] [-RecordStart <Object>] [-RecordSpan <Object>] [-Against <string[]>] [-Novel] [-Rare] [-Cut <string>] [-Hidden] [-NoIgnore] [-NoOpen] [-Binary] [-Library <Library>] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [<CommonParameters>]
Get-TrexRecordShape -LiteralPath <string[]> [-Record <string>] [-RecordStart <Object>] [-RecordSpan <Object>] [-Against <string[]>] [-Novel] [-Rare] [-Cut <string>] [-Hidden] [-NoIgnore] [-NoOpen] [-Binary] [-Library <Library>] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Against` | `string[]` |  | Files or directories whose records each shape is compared with, read as one stream as the input is. |
| `-Binary` | `switch` |  | Reads files that hold a NUL byte, which a walk treats as binary. |
| `-Cut` | `string` |  | The cut below which a shape is rare: a count, a share such as `1%`, or `mean`. |
| `-Head` | `uint` |  | Reads the first this many records of each input, reading a file no further. |
| `-Hidden` | `switch` |  | Reads hidden files and directories a walk would skip. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput, read as the string it was made from into the one stream, as every input piped in is. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; every string piped in is read into one stream. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms a record pattern is compiled against, in place of the session's. |
| `-Lines` | `object` |  | Reads a range of records of each input, counted from one: `"100..200"`, `"100.."`, `"..200"`, `"7"`, or PowerShell's `100..200`. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read as one stream, read as written, as Get-ChildItem pipes them. |
| `-NoIgnore` | `switch` |  | Reads files an ignore rule excludes. |
| `-NoOpen` | `switch` |  | Reads an archive or an executable as one input rather than each of its members as an input of its own, named a.zip/dir/file or app.exe/.text. |
| `-Novel` | `switch` |  | Writes only the shapes no shape of -Against would accept. |
| `-Path` | `string[]` |  | Files or directories to read as one stream; wildcards expand. |
| `-Rare` | `switch` |  | Writes only the rare shapes. |
| `-RecordSpan` | `object` |  | A pattern whose every match is a record. |
| `-RecordStart` | `object` |  | A pattern whose every match starts a record that runs to the next. |
| `-Tail` | `uint` |  | Reads the last this many records of each input, reading a file backward from its end. |
| `-Record` | `string` |  | What a record is: a line when absent, or a unit Find-TrexRecord reads, such as `paragraph`, `file` or `block`. |

Writes [Trex.RecordShape](../types/#trexrecordshape).

## Find-TrexRecord

Finds the records of an input that hold all, any, none or at least some number of the patterns given, and none of the patterns -Not gives.

A record is a line unless -Record names another unit: `paragraph`, `file`, `period`, `seam`, `bind`, `auto`, `texture`, `shape`, `block` or `unit`, as Get-TrexRecord reads them. -RecordStart makes a record the run from one match of a pattern to the next, and -RecordSpan each match of one. -Any is the rule when none is named. Every pattern is scanned once over the whole input under the atoms in force.

-Bytes reads each pattern as a raw search, as Select-TrexMatch's does, and -InputBytes reads a byte[] as a file holding those bytes is read; each record's Bytes holds the bytes it spans.

Alias: `Find-TxRecord`

```powershell
Find-TrexRecord [-Pattern] <Object[]> [-InputObject] <string> [-Bytes] [-Decode] [-All] [-Any] [-None] [-AtLeast <uint>] [-Not <Object[]>] [-Record <string>] [-RecordStart <Object>] [-RecordSpan <Object>] [-MaxCount <uint>] [-Library <Library>] [-IncludeTotalCount] [-Skip <ulong>] [-First <ulong>] [<CommonParameters>]
Find-TrexRecord [-Pattern] <Object[]> [-Input] <Input> [-Bytes] [-Decode] [-All] [-Any] [-None] [-AtLeast <uint>] [-Not <Object[]>] [-Record <string>] [-RecordStart <Object>] [-RecordSpan <Object>] [-MaxCount <uint>] [-Library <Library>] [-IncludeTotalCount] [-Skip <ulong>] [-First <ulong>] [<CommonParameters>]
Find-TrexRecord [-Pattern] <Object[]> -Path <string[]> [-Bytes] [-Decode] [-All] [-Any] [-None] [-AtLeast <uint>] [-Not <Object[]>] [-Record <string>] [-RecordStart <Object>] [-RecordSpan <Object>] [-MaxCount <uint>] [-Library <Library>] [-IncludeTotalCount] [-Skip <ulong>] [-First <ulong>] [<CommonParameters>]
Find-TrexRecord [-Pattern] <Object[]> -LiteralPath <string[]> [-Bytes] [-Decode] [-All] [-Any] [-None] [-AtLeast <uint>] [-Not <Object[]>] [-Record <string>] [-RecordStart <Object>] [-RecordSpan <Object>] [-MaxCount <uint>] [-Library <Library>] [-IncludeTotalCount] [-Skip <ulong>] [-First <ulong>] [<CommonParameters>]
Find-TrexRecord [-Pattern] <Object[]> -InputBytes <byte[]> [-Bytes] [-Decode] [-All] [-Any] [-None] [-AtLeast <uint>] [-Not <Object[]>] [-Record <string>] [-RecordStart <Object>] [-RecordSpan <Object>] [-MaxCount <uint>] [-Library <Library>] [-IncludeTotalCount] [-Skip <ulong>] [-First <ulong>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-All` | `switch` |  | Keeps the records holding every pattern. |
| `-Any` | `switch` |  | Keeps the records holding at least one pattern. |
| `-AtLeast` | `uint` |  | Keeps the records holding at least this many of the patterns. |
| `-Bytes` | `switch` |  | Reads every pattern given as text as a raw search: a byte-pattern matched anywhere in the input, which reads a file as its own bytes, a byte order mark among them, binary or not, at byte offsets. |
| `-Decode` | `switch` |  | With -Bytes, reads a file decoded, as a token pattern's scan reads one, in place of its own bytes. |
| `-First` | `ulong` |  | Writes at most this many records, counted across every input; -MaxCount counts each input's. |
| `-IncludeTotalCount` | `switch` |  | Writes the count of every record after the page, which reads every input. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, in place, as the string it was made from; each input piped in is read on its own. |
| `-InputBytes` | `byte[]` |  | A byte[] to read, as a file holding those bytes is read. Name this parameter: piping an array reads each byte as the text of a number. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms the patterns are compiled against and scanned under, in place of the session's. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, as written, as Get-ChildItem pipes them. |
| `-MaxCount` | `uint` |  | Writes at most this many records of each input. |
| `-None` | `switch` |  | Keeps the records holding none of the patterns. |
| `-Not` | `object[]` |  | Patterns a record must not contain. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |
| `-Pattern` | `object[]` |  | The patterns a record is held to: TREX source text or Trex.Pattern objects. |
| `-RecordSpan` | `object` |  | A pattern whose every match is a record. |
| `-RecordStart` | `object` |  | A pattern whose every match starts a record that runs to the next. |
| `-Skip` | `ulong` |  | Leaves out this many records first, counted across every input. |
| `-Record` | `string` |  | What a record is: `line` when absent. |

Writes [Trex.RecordHit](../types/#trexrecordhit).

## ConvertTo-TrexPattern

Infers the most specific TREX pattern every example matches, verified against each.

Examples piped in are gathered and the pattern is written once, after the last. -NotExample gives texts the pattern must not match, which is what lets a position report a range of values rather than its kind.

With -Marked, -Field or -MarksInLines it builds the pattern that extracts named fields from every shape of the examples instead, and writes a Trex.BuiltPattern: -Marked gives lines with each value to extract written `{name:text}`, ConvertFrom-String's markup; -Field names a field by a value it takes, or several, found anywhere in the examples; and -MarksInLines reads marks in the examples themselves. The pattern matches whole lines unless -Unanchored, and is verified against every example. A word field whose values share a constant part is spelled as its byte shape, `` `KB[0-9]{7}` `` for KB5031354, unless -NoMint; -MintShapes declares it as a named shape instead, kept in Declarations. The lines are lexed under the session's atoms, or -Library's, so a declared shape is one token the pattern names.

Alias: `ConvertTo-TxPattern`

```powershell
ConvertTo-TrexPattern [[-Example] <string[]>] [-NotExample <string[]>] [-Anchored] [-Marked <string[]>] [-Field <Object>] [-MarksInLines] [-Unanchored] [-NoMint] [-MintShapes] [-Library <Library>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Anchored` | `switch` |  | Wraps the pattern so it must match a whole input. |
| `-Example` | `string[]` | By value | The texts the pattern must match; a blank line among them has no token and is left out. |
| `-Field` | `object` |  | Fields named by value: a dictionary of each field's name and a value it takes, or several, found anywhere in the examples. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms the lines of a pattern built for fields are lexed under, in place of the session's. |
| `-Marked` | `string[]` |  | Lines with each value to extract written `{name:text}`; given, the pattern extracts those fields from every shape of the examples. |
| `-MarksInLines` | `switch` |  | Reads marks inside the examples themselves. |
| `-MintShapes` | `switch` |  | Declares each word field's byte shape as a named shape the pattern reads, in place of an inline byte atom. |
| `-NoMint` | `switch` |  | Spells every word field as its kind, with no byte shape. |
| `-NotExample` | `string[]` |  | Texts the pattern must not match. |
| `-Unanchored` | `switch` |  | Lets a built pattern's match start and end inside a longer line. |

Writes `string`, or [Trex.BuiltPattern](../types/#trexbuiltpattern) where a field is marked or named.

## ConvertFrom-TrexText

Converts lines of text to objects, one per line a pattern reads, with a property per field, as ConvertFrom-String does from a template.

-Pattern is a pattern ConvertTo-TrexPattern built, whose fields are read as it placed them and cast to their marks' [type] as PowerShell casts, or a Trex.Pattern or source text, whose registers are the fields. -Marked builds the pattern from the marked lines, a template of several lines included, and every line piped in, as ConvertFrom-String -TemplateContent learns from its template, then converts every line piped in. A string of several lines gives an object per line the pattern reads, and a line it does not read gives none. Where a mark writes a field `{name*:text}`, a line with it begins a record, the lines after it join the record across the strings piped in, and one object is written per record, as ConvertFrom-String reads one; a field a record lacks is `$null`. A field a line marks more than once, and a register bound under a repetition, is an array of every value it has, each cast. A field marked inside another, and a register bound inside another, is a property of an object containing the outer one's Text. Where a template line marks a starred field more than once, each record a line repeats is an object, carrying the line's other fields. A Trex.Input that maps a file is read as text for its field values, a byte that is not text read as U+FFFD.

Alias: `ConvertFrom-TxText`

```powershell
ConvertFrom-TrexText [-Pattern] <Object> [-InputObject] <string> [-Library <Library>] [<CommonParameters>]
ConvertFrom-TrexText [-Pattern] <Object> [-Input] <Input> [-Library <Library>] [<CommonParameters>]
ConvertFrom-TrexText [-InputObject] <string> -Marked <string[]> [-Field <Object>] [-NotExample <string[]>] [-NoMint] [-MintShapes] [-Library <Library>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Field` | `object` |  | Fields named by value, as ConvertTo-TrexPattern -Field takes them. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to convert beside -Pattern, as the string it was made from; each input piped in is read on its own. The lines -Marked builds a pattern from stay strings. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to convert; each string piped in is read on its own. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms a pattern is compiled against, in place of the session's. |
| `-Marked` | `string[]` |  | Lines with each value to extract written `{name:text}`; the pattern is built from them and every line piped in. |
| `-MintShapes` | `switch` |  | Declares each word field's byte shape as a named shape the built pattern reads, in place of an inline byte atom. |
| `-NoMint` | `switch` |  | Spells every word field of the built pattern as its kind, with no byte shape. |
| `-NotExample` | `string[]` |  | Texts the built pattern must not match. |
| `-Pattern` | `object` |  | The pattern: one ConvertTo-TrexPattern built, a Trex.Pattern, or source text. |

Writes an object per line read, with a property per field.

## ConvertTo-TrexLiteral

Escapes a text so a TREX pattern matches it literally.

Alias: `ConvertTo-TxLiteral`

```powershell
ConvertTo-TrexLiteral [-InputObject] <string> [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-InputObject` | `string` | By value | The text to escape. |

Writes `string`.

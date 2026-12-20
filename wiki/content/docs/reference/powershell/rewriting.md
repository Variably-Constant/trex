---
title: Rewriting
linkTitle: Rewriting
weight: 20
---

`Edit-TrexText` is the module's `trex rewrite` and `Protect-TrexText` its `trex redact`. The
examples are on [rewriting](../../rewriting/) and [redaction](../../redaction/).

## Edit-TrexText

Replaces each match of a TREX pattern with a rendered template or with what a script block returns for it.

With -Template, `${name}` renders a register, `${0}` the whole match, `${name:upper}` a transform and `${ip:octet1-2}` a typed slice. With -ScriptBlock, the block runs once per match with the Trex.Match as `$_`, and its last output replaces the match. Text piped in comes back rewritten; -Path writes each file's rewritten text, -InPlace writes the files that have a match back where they are, and -Diff writes the unified diff each would take. -MaxCount replaces only the first matches of each input. -Backend says which engine finds them, as Select-TrexMatch's does. A file named outright that holds a NUL byte is left as it is and named in a warning, unless -Binary asks for it; a walk passes over one.

-Head, -Tail and -Lines rewrite the first lines of each input, its last, or a range of them, counted in records of -Record where it names one: the text written is that part alone, rewritten, and a file written back or described by its diff changes only there. -First and -Last are -Head and -Tail. -Follow writes a file's rewritten text as it grows, after its tail, its open range or the whole of it, a line at a time, until the pipeline is stopped; a file truncated, replaced or removed starts its -MaxCount count again unless -KeepCount carries it on.

-Interactive puts each change to the person first, as its diff and the template of the tokens it replaces, with a scan's explanation of its match under -Explain: they apply it, skip it, type another replacement, answer for every later change of the same template, apply everything after it, or quit, which leaves every file as it was. The changes accepted are written once the last has been answered, and how many a template answer skipped is said as a warning, with where under -ShowSkipped.

-Bytes reads the pattern as a raw search, as Select-TrexMatch's does, and -InputBytes reads a byte[] as a file containing those bytes is read. A file written back keeps every byte no edit replaced. What is written out, a file's text, a diff or a followed line, is a string, a byte that is not text read as U+FFFD. Under -Bytes a script block's match has Bytes, and the block may write bytes: a byte array, whole or enumerated, replaces the match exactly, so `{ $_.Bytes }` leaves it as it was. Through a Trex.Input that maps a file, every match is placed in bytes and has its Bytes, a script block may write bytes as under -Bytes, and the rewritten bytes are written out as a byte[], exactly.

Alias: `Edit-TxText`

```powershell
Edit-TrexText [-Pattern] <Object> [-Template] <string> -InputObject <string> [-Bytes] [-Decode] [-MaxCount <uint>] [-Backend <Backend>] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Library <Library>] [-WhatIf] [-Confirm] [<CommonParameters>]
Edit-TrexText [-Pattern] <Object> [-Template] <string> -Input <Input> [-Bytes] [-Decode] [-MaxCount <uint>] [-Backend <Backend>] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Library <Library>] [-WhatIf] [-Confirm] [<CommonParameters>]
Edit-TrexText [-Pattern] <Object> [-Template] <string> -Path <string[]> [-Bytes] [-Decode] [-InPlace] [-Diff] [-Interactive] [-ShowSkipped] [-Explain] [-Context <uint>] [-Hidden] [-NoIgnore] [-NoOpen] [-Binary] [-MaxCount <uint>] [-Backend <Backend>] [-KeepCount] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Follow] [-Library <Library>] [-WhatIf] [-Confirm] [<CommonParameters>]
Edit-TrexText [-Pattern] <Object> [-Template] <string> -LiteralPath <string[]> [-Bytes] [-Decode] [-InPlace] [-Diff] [-Interactive] [-ShowSkipped] [-Explain] [-Context <uint>] [-Hidden] [-NoIgnore] [-NoOpen] [-Binary] [-MaxCount <uint>] [-Backend <Backend>] [-KeepCount] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Follow] [-Library <Library>] [-WhatIf] [-Confirm] [<CommonParameters>]
Edit-TrexText [-Pattern] <Object> [-Template] <string> -InputBytes <byte[]> [-Bytes] [-Decode] [-Binary] [-MaxCount <uint>] [-Backend <Backend>] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Library <Library>] [-WhatIf] [-Confirm] [<CommonParameters>]
Edit-TrexText [-Pattern] <Object> -ScriptBlock <scriptblock> -InputObject <string> [-Bytes] [-Decode] [-MaxCount <uint>] [-Backend <Backend>] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Library <Library>] [-WhatIf] [-Confirm] [<CommonParameters>]
Edit-TrexText [-Pattern] <Object> -ScriptBlock <scriptblock> -Input <Input> [-Bytes] [-Decode] [-MaxCount <uint>] [-Backend <Backend>] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Library <Library>] [-WhatIf] [-Confirm] [<CommonParameters>]
Edit-TrexText [-Pattern] <Object> -ScriptBlock <scriptblock> -Path <string[]> [-Bytes] [-Decode] [-InPlace] [-Diff] [-Interactive] [-ShowSkipped] [-Explain] [-Context <uint>] [-Hidden] [-NoIgnore] [-NoOpen] [-Binary] [-MaxCount <uint>] [-Backend <Backend>] [-KeepCount] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Follow] [-Library <Library>] [-WhatIf] [-Confirm] [<CommonParameters>]
Edit-TrexText [-Pattern] <Object> -ScriptBlock <scriptblock> -LiteralPath <string[]> [-Bytes] [-Decode] [-InPlace] [-Diff] [-Interactive] [-ShowSkipped] [-Explain] [-Context <uint>] [-Hidden] [-NoIgnore] [-NoOpen] [-Binary] [-MaxCount <uint>] [-Backend <Backend>] [-KeepCount] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Follow] [-Library <Library>] [-WhatIf] [-Confirm] [<CommonParameters>]
Edit-TrexText [-Pattern] <Object> -ScriptBlock <scriptblock> -InputBytes <byte[]> [-Bytes] [-Decode] [-Binary] [-MaxCount <uint>] [-Backend <Backend>] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Library <Library>] [-WhatIf] [-Confirm] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Backend` | [Trex.Backend](../types/#trexbackend) |  | The engine that finds the matches: Auto when absent, Cpu, or Gpu, which falls back to the CPU with a note where the device cannot take the scan. |
| `-Binary` | `switch` |  | Reads files that hold a NUL byte, which a walk treats as binary. |
| `-Bytes` | `switch` |  | Reads the pattern given as text as a raw search: a byte-pattern matched anywhere in the input, which reads a file as its own bytes, a byte order mark among them, binary or not, at byte offsets. |
| `-Context` | `uint` |  | Lines of context around each change in a diff; 3 when absent. |
| `-Decode` | `switch` |  | With -Bytes, reads a file decoded, as a token pattern's scan reads one, in place of its own bytes. |
| `-Diff` | `switch` |  | Writes the unified diff each file would take instead of its text. |
| `-Explain` | `switch` |  | Writes under each change -Interactive asks about what a scan's explanation says about its match. |
| `-Follow` | `switch` |  | Writes a file's rewritten text as it grows, a line at a time, after its tail, its open range or the whole of it, until the pipeline is stopped. |
| `-Head` | `uint` |  | Rewrites the first this many lines of each input, or records of -Record, reading a file no further. |
| `-Hidden` | `switch` |  | Reads hidden files and directories a walk would skip. |
| `-InPlace` | `switch` |  | Writes each file that has a match back where it is. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to rewrite, read in place as the string it was made from; each input piped in is rewritten on its own. |
| `-InputBytes` | `byte[]` |  | A byte[] to rewrite, read as a file containing those bytes is read, its text written out as a string. Name this parameter: piping an array reads each byte as the text of a number. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to rewrite; each string piped in is rewritten on its own. |
| `-Interactive` | `switch` |  | Puts each change to the person before it is written. |
| `-KeepCount` | `switch` |  | Keeps a followed file's -MaxCount count when it is truncated, replaced or removed, in place of starting it again for the file then under its name. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms a source-text pattern is compiled against, in place of the session's. |
| `-Lines` | `object` |  | Rewrites a range of lines, or records of -Record, counted from one: `"100..200"`, `"100.."`, `"..200"`, `"7"`, or PowerShell's `100..200`. |
| `-LiteralPath` | `string[]` | By name | Files or directories to rewrite, read as written, as Get-ChildItem pipes them. |
| `-MaxCount` | `uint` |  | Replaces only the first this many matches of each input. |
| `-NoIgnore` | `switch` |  | Reads files an ignore rule excludes. |
| `-NoOpen` | `switch` |  | Reads an archive or an executable as one input rather than each of its members as an input of its own, named a.zip/dir/file or app.exe/.text. |
| `-Path` | `string[]` |  | Files or directories to rewrite; wildcards expand. |
| `-Pattern` | `object` |  | The pattern: TREX source text, or a Trex.Pattern. |
| `-ScriptBlock` | `scriptblock` |  | A script block run once per match, with the match as `$_`; its last output replaces the match, or under -Bytes the bytes it writes. |
| `-ShowSkipped` | `switch` |  | Lists the position of each change a template answer skipped, beside the count -Interactive always reports. |
| `-Tail` | `uint` |  | Rewrites the last this many lines of each input, or records of -Record, reading a file backward from its end. |
| `-Template` | `string` |  | The template rendered in place of each match. |
| `-Record` | `string` |  | What -Head, -Tail and -Lines count: a line when absent, or a unit Find-TrexRecord reads, such as `paragraph` or `block`. |

Writes `string`, `byte[]`.

## Protect-TrexText

Masks each match of a TREX pattern, keeping the fields named.

Every character of a match becomes the mask, `*` when -Mask is not given, except the fields -Keep names, which stay unmasked: `card:last4` keeps a card's last four digits, `ip:octet1-2` an address's first two octets, `e:domain` a mail domain. -Mask takes one character, a token that stands in for each masked run, `shape`, which masks letters and digits and keeps every other character so the text still lexes as it did, or `pseudonym`, which gives each distinct value a stable name per kind. Text piped in comes back masked; -Path writes each file's masked text, -InPlace writes the files back, and -Diff writes the unified diff. A file named outright that holds a NUL byte is left as it is and named in a warning, unless -Binary asks for it; a walk passes over one.

-Interactive puts each masking to the person first, as Edit-TrexText's -Interactive puts a change, with a scan's explanation of its match under -Explain and where a template answer skipped one under -ShowSkipped.

-Head, -Tail and -Lines mask the first lines of each input, its last, or a range of them, counted in records of -Record where it names one: the text written is that part alone, masked, so nothing outside it is written unmasked, and a file written back or described by its diff changes only there. -First and -Last are -Head and -Tail. -Follow writes a file's masked text as it grows, after its tail, its open range or the whole of it, a line at a time, until the pipeline is stopped.

-Bytes reads the pattern as a raw search, as Select-TrexMatch's does, and -InputBytes reads a byte[] as a file containing those bytes is read. A file written back keeps every byte no mask replaced, and what is written out is a string, a byte that is not text read as U+FFFD. Through a Trex.Input that maps a file, the masked bytes are written out as a byte[], exactly.

Alias: `Protect-TxText`

```powershell
Protect-TrexText [-Pattern] <Object> -InputObject <string> [-Bytes] [-Decode] [-Keep <string[]>] [-Mask <string>] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Library <Library>] [-WhatIf] [-Confirm] [<CommonParameters>]
Protect-TrexText [-Pattern] <Object> -Input <Input> [-Bytes] [-Decode] [-Keep <string[]>] [-Mask <string>] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Library <Library>] [-WhatIf] [-Confirm] [<CommonParameters>]
Protect-TrexText [-Pattern] <Object> -Path <string[]> [-Bytes] [-Decode] [-Keep <string[]>] [-Mask <string>] [-InPlace] [-Diff] [-Interactive] [-ShowSkipped] [-Explain] [-Context <uint>] [-Hidden] [-NoIgnore] [-NoOpen] [-Binary] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Follow] [-Library <Library>] [-WhatIf] [-Confirm] [<CommonParameters>]
Protect-TrexText [-Pattern] <Object> -LiteralPath <string[]> [-Bytes] [-Decode] [-Keep <string[]>] [-Mask <string>] [-InPlace] [-Diff] [-Interactive] [-ShowSkipped] [-Explain] [-Context <uint>] [-Hidden] [-NoIgnore] [-NoOpen] [-Binary] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Follow] [-Library <Library>] [-WhatIf] [-Confirm] [<CommonParameters>]
Protect-TrexText [-Pattern] <Object> -InputBytes <byte[]> [-Bytes] [-Decode] [-Keep <string[]>] [-Mask <string>] [-Binary] [-Head <uint>] [-Tail <uint>] [-Lines <Object>] [-Record <string>] [-Library <Library>] [-WhatIf] [-Confirm] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Binary` | `switch` |  | Reads files that hold a NUL byte, which a walk treats as binary. |
| `-Bytes` | `switch` |  | Reads the pattern given as text as a raw search: a byte-pattern matched anywhere in the input, which reads a file as its own bytes, a byte order mark among them, binary or not, at byte offsets. |
| `-Context` | `uint` |  | Lines of context around each change in a diff; 3 when absent. |
| `-Decode` | `switch` |  | With -Bytes, reads a file decoded, as a token pattern's scan reads one, in place of its own bytes. |
| `-Diff` | `switch` |  | Writes the unified diff each file would take instead of its text. |
| `-Explain` | `switch` |  | Writes under each masking -Interactive asks about what a scan's explanation says about its match. |
| `-Follow` | `switch` |  | Writes a file's masked text as it grows, a line at a time, after its tail, its open range or the whole of it, until the pipeline is stopped. |
| `-Head` | `uint` |  | Masks the first this many lines of each input, or records of -Record, reading a file no further. |
| `-Hidden` | `switch` |  | Reads hidden files and directories a walk would skip. |
| `-InPlace` | `switch` |  | Writes each file that has a match back where it is. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to mask, read in place as the string it was made from; each input piped in is masked on its own. |
| `-InputBytes` | `byte[]` |  | A byte[] to mask, read as a file containing those bytes is read, its text written out as a string. Name this parameter: piping an array reads each byte as the text of a number. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to mask; each string piped in is masked on its own. |
| `-Interactive` | `switch` |  | Puts each masking to the person before it is written. |
| `-Keep` | `string[]` |  | The fields to leave in place, as a register and an accessor: `card:last4`, `ip:octet1-2`, `e:domain`. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms a source-text pattern is compiled against, in place of the session's. |
| `-Lines` | `object` |  | Masks a range of lines, or records of -Record, counted from one: `"100..200"`, `"100.."`, `"..200"`, `"7"`, or PowerShell's `100..200`. |
| `-LiteralPath` | `string[]` | By name | Files or directories to mask, read as written, as Get-ChildItem pipes them. |
| `-Mask` | `string` |  | What stands in for a masked character: one character, a token for each run, `shape`, or `pseudonym`; `*` when absent. |
| `-NoIgnore` | `switch` |  | Reads files an ignore rule excludes. |
| `-NoOpen` | `switch` |  | Reads an archive or an executable as one input rather than each of its members as an input of its own, named a.zip/dir/file or app.exe/.text. |
| `-Path` | `string[]` |  | Files or directories to mask; wildcards expand. |
| `-Pattern` | `object` |  | The pattern: TREX source text, or a Trex.Pattern. |
| `-ShowSkipped` | `switch` |  | Lists the position of each masking a template answer skipped, beside the count -Interactive always reports. |
| `-Tail` | `uint` |  | Masks the last this many lines of each input, or records of -Record, reading a file backward from its end. |
| `-Record` | `string` |  | What -Head, -Tail and -Lines count: a line when absent, or a unit Find-TrexRecord reads, such as `paragraph` or `block`. |

Writes `string`, `byte[]`.

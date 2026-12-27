---
title: Parts of a file
linkTitle: Parts of a file
weight: 31
aliases:
  - /docs/reference/windows/
---

TREX can print, search or change only a part of a file: its first lines, its last lines, or a range of lines. It starts at
the end of the file for the last lines, so this is also fast for a large file.
[Search part of a file](../../how-to/search-files/search-part-of-a-file/) is the guide with worked examples.

The examples read this log:

```console
$ cat app.log
09:14:02 GET /orders took 120ms
09:14:05 GET /orders took 2400ms
09:14:09 GET /cart took 95ms
09:14:11 POST /login failed for bob@x.com
09:14:15 GET /cart took 1700ms
```

## Name the part

| Part | Command line | Python | PowerShell | Rust |
|---|---|---|---|---|
| The first 10 lines | `--head 10` | `head=10` | `-Head 10` | `Select::Head(10)` |
| The last 10 lines | `--tail 10` | `tail=10` | `-Tail 10` | `Select::Tail(10)` |
| Lines 2 to 4 | `--lines 2..4` | `lines="2..4"` | `-Lines 2..4` | `Select::parse_range("2..4")` |
| Line 2 to the end | `--lines 2..` | `lines="2.."` | `-Lines 2..` | `Select::parse_range("2..")` |
| The start to line 4 | `--lines ..4` | `lines="..4"` | `-Lines ..4` | `Select::parse_range("..4")` |
| Only line 4 | `--lines 4` | `lines="4"` | `-Lines 4` | `Select::parse_range("4")` |

The first line has the number 1. A range includes its first and its last line.

## Print a part

Without a pattern, the default command prints a part of the file. Its options are `--first`, `--last` and `--lines`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex --first 2 app.log
09:14:02 GET /orders took 120ms
09:14:05 GET /orders took 2400ms

$ trex --last 1 -n app.log
5:09:14:15 GET /cart took 1700ms

$ trex --lines 2..3 app.log
09:14:05 GET /orders took 2400ms
09:14:09 GET /cart took 95ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;
use trex::window::{Select, window_of};

let log = b"09:14:02 GET /orders took 120ms
09:14:05 GET /orders took 2400ms
09:14:09 GET /cart took 95ms
09:14:11 POST /login failed for bob@x.com
09:14:15 GET /cart took 1700ms
";
let end = window_of(log, Select::Tail(1), &RecordUnit::Line).expect("the last line");
assert_eq!(end.bytes, b"09:14:15 GET /cart took 1700ms\n");
assert_eq!(end.line_base, Some(4));
let range = window_of(log, Select::parse_range("2..3").expect("a range"), &RecordUnit::Line).expect("two lines");
assert_eq!(range.bytes, b"09:14:05 GET /orders took 2400ms\n09:14:09 GET /cart took 95ms\n");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> print(trex.head(2, path="app.log"), end="")
09:14:02 GET /orders took 120ms
09:14:05 GET /orders took 2400ms
>>> print(trex.tail(1, path="app.log"), end="")
09:14:15 GET /cart took 1700ms
>>> print(trex.lines("2..3", path="app.log"), end="")
09:14:05 GET /orders took 2400ms
09:14:09 GET /cart took 95ms
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexLine -Path ./app.log -Head 2 -Passthru
09:14:02 GET /orders took 120ms
09:14:05 GET /orders took 2400ms

PS> Get-TrexLine -Path ./app.log -Tail 1 | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         5 09:14:15 GET /cart took 1700ms

PS> Get-TrexLine -Path ./app.log -Lines 2..3 -Passthru
09:14:05 GET /orders took 2400ms
09:14:09 GET /cart took 95ms
```
{{< /tab >}}
{{< /tabs >}}

| Language | Notes |
|---|---|
| Command line | `-n` prints the line numbers. [`trex head`, `trex tail` and `trex lines`](../cli/head-tail-lines/) print the same parts and have more options. |
| Rust | `line_base` is the number of lines before the part, and `byte_base` the number of bytes before it. |
| Python | The functions also accept a text in place of `path=`. |
| PowerShell | Each line is a `Trex.Line` with its number and its text. `-Passthru` writes only the text. |

## Search a part

A match counts only if all of it is in the part. Its line number and its place are those of the whole file:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\R{>1s}' --lines 1..3 -n app.log
2:09:14:05 GET /orders took 2400ms

$ trex scan '\R{>1s}' app.log --tail 2 -H
app.log:5:25: "1700ms"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;
use trex::window::{Select, window_of};

let log = b"09:14:02 GET /orders took 120ms
09:14:05 GET /orders took 2400ms
09:14:09 GET /cart took 95ms
09:14:11 POST /login failed for bob@x.com
09:14:15 GET /cart took 1700ms
";
let part = window_of(log, Select::Tail(2), &RecordUnit::Line).expect("two lines");
let before = part.byte_base.expect("a known place");
let slow = trex::parse(r"\R{>1s}").expect("valid pattern");
let places: Vec<usize> = trex::scan(&slow, &part.bytes).iter().map(|m| before + m.start()).collect();
assert_eq!(places, [160]);
assert_eq!(&log[160..166], b"1700ms");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> slow = trex.Pattern(r"\R{>1s}")
>>> [(line.number, line.text) for line in slow.grep(path="app.log", lines="1..3")]
[(2, '09:14:05 GET /orders took 2400ms')]
>>> [(m.text, m.start) for m in slow.scan(open("app.log").read(), tail=2)]
[('1700ms', 160)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\R{>1s}' -Path ./app.log -Lines 1..3 | Format-Table LineNumber, Start, Text

LineNumber Start Text
---------- ----- ----
         2    58 2400ms

PS> Select-TrexMatch '\R{>1s}' -Path ./app.log -Tail 2 | Format-Table LineNumber, Start, Text

LineNumber Start Text
---------- ----- ----
         5   160 1700ms
```
{{< /tab >}}
{{< /tabs >}}

In the default command, `--first` and `--last` have a second meaning. With a pattern, they count the lines that match:

| Command | What it prints |
|---|---|
| `trex --last 2 app.log` | The last two lines of the file. |
| `trex --last 2 '\R{>1s}' app.log` | The last two lines that match, from the whole file. |
| `trex '\R{>1s}' --lines 2..4 app.log` | The lines that match in lines 2 to 4. |
| `trex scan '\R{>1s}' app.log --tail 2` | The matches in the last two lines of the file. |

## Commands with these options

`--head`, `--tail` and `--lines` have the same meaning in each of these commands:

| Command | Effect |
|---|---|
| `trex scan` | Searches only this part. |
| `trex top`, `trex count-by`, `trex uniq` | Counts only in this part. |
| `trex templates` | Lists the forms of the lines in this part. |
| `trex rewrite`, `trex redact` | Prints only this part, with the changes. |
| `trex rewrite --in-place`, `trex redact --in-place` | Changes only this part, and keeps the rest of the file as it is. |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '\E' app.log --lines 4..5
09:14:11 POST /login failed for *********
09:14:15 GET /cart took 1700ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;
use trex::window::{Select, window_of};

let log = b"09:14:02 GET /orders took 120ms
09:14:05 GET /orders took 2400ms
09:14:09 GET /cart took 95ms
09:14:11 POST /login failed for bob@x.com
09:14:15 GET /cart took 1700ms
";
let part = window_of(log, Select::parse_range("4..5").expect("a range"), &RecordUnit::Line).expect("two lines").bytes;
let mail = trex::parse(r"\E").expect("valid pattern");
let mask = trex::Template::parse("*********", &mail.capture_names()).expect("a valid template");
let text = String::from_utf8(trex::rewrite(&mail, &mask, &part)).expect("text");
assert_eq!(text.lines().next(), Some("09:14:11 POST /login failed for *********"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> print(trex.Pattern(r"\E").redact(open("app.log").read(), lines="4..5"), end="")
09:14:11 POST /login failed for *********
09:14:15 GET /cart took 1700ms
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Protect-TrexText '\E' -Path ./app.log -Lines 4..5
09:14:11 POST /login failed for *********
09:14:15 GET /cart took 1700ms
```
{{< /tab >}}
{{< /tabs >}}

## Count records in place of lines

`--record UNIT` counts a larger unit, such as `paragraph`. This file has one paragraph for each version:

```console
$ cat changes.txt
Version 4.2
Faster search in large folders.
Fixes the crash on an empty folder.

Version 4.1
Adds the search for large folders.
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex head 1 --record paragraph changes.txt
Version 4.2
Faster search in large folders.
Fixes the crash on an empty folder.
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;
use trex::window::{Select, window_of};

let changes = b"Version 4.2
Faster search in large folders.
Fixes the crash on an empty folder.

Version 4.1
Adds the search for large folders.
";
let first = window_of(changes, Select::Head(1), &RecordUnit::Paragraph).expect("a paragraph");
assert!(first.bytes.starts_with(b"Version 4.2\nFaster search in large folders.\nFixes the crash on an empty folder.\n"));
assert!(!first.bytes.windows(3).any(|three| three == b"4.1"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> print(trex.head(1, path="changes.txt", record="paragraph"), end="")
Version 4.2
Faster search in large folders.
Fixes the crash on an empty folder.
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexLine -Path ./changes.txt -Head 1 -Record paragraph -Passthru
Version 4.2
Faster search in large folders.
Fixes the crash on an empty folder.
```
{{< /tab >}}
{{< /tabs >}}

[Record units](../records/record-units/) lists every unit.

## Several files

With more than one file, the command prints the name before each part:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex --first 1 app.log changes.txt
==> app.log <==
09:14:02 GET /orders took 120ms

==> changes.txt <==
Version 4.2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;
use trex::window::{Select, window_of};

let files: [(&str, &[u8]); 2] = [
    ("app.log", b"09:14:02 GET /orders took 120ms
09:14:05 GET /orders took 2400ms
09:14:09 GET /cart took 95ms
09:14:11 POST /login failed for bob@x.com
09:14:15 GET /cart took 1700ms
"),
    ("changes.txt", b"Version 4.2
Faster search in large folders.
Fixes the crash on an empty folder.

Version 4.1
Adds the search for large folders.
"),
];
let first = files.map(|(name, text)| (name, window_of(text, Select::Head(1), &RecordUnit::Line).expect("a line").bytes));
assert_eq!(first[0], ("app.log", b"09:14:02 GET /orders took 120ms\n".to_vec()));
assert_eq!(first[1], ("changes.txt", b"Version 4.2\n".to_vec()));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for name in ("app.log", "changes.txt"):
...     print(name, repr(trex.head(1, path=name)))
app.log '09:14:02 GET /orders took 120ms\n'
changes.txt 'Version 4.2\n'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexLine -Path ./app.log, ./changes.txt -Head 1 | Select-Object @{ n = 'File'; e = { Split-Path -Leaf $_.Path } }, Text

File        Text
----        ----
app.log     09:14:02 GET /orders took 120ms
changes.txt Version 4.2
```
{{< /tab >}}
{{< /tabs >}}

- Without a file, or with `-` as the file, the command reads its standard input.
- A file in UTF-16 or UTF-32 with a byte order mark is [converted to UTF-8](../detection/text-encodings/). Lines and places are
  counted in the converted text.
- A compressed file, such as `app.log.gz`, is read as the text inside. `--no-open` reads its own bytes.
- A binary file is an error without `--binary`.

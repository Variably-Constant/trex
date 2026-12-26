---
title: Record units
linkTitle: Record units
weight: 4
---

A record unit sets what one record is. The unit `paragraph`, for example, makes one record of all lines up to the next
empty line. This file has one paragraph for each service:

```console
$ cat services.ini
[web]
host = 10.0.0.5
port = 8080

[db]
host = 10.0.0.9
admin = anna@example.com

[mail]
admin = bob@example.com
```

This example prints the second paragraph:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex lines 2..2 --record paragraph services.ini
[db]
host = 10.0.0.9
admin = anna@example.com
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;

let text = "[web]
host = 10.0.0.5
port = 8080

[db]
host = 10.0.0.9
admin = anna@example.com

[mail]
admin = bob@example.com
";
let records = RecordUnit::Paragraph.records(text.as_bytes()).expect("paragraphs");
assert_eq!(records.len(), 3);
let (start, end) = records[1];
assert_eq!(&text[start..end], "[db]\nhost = 10.0.0.9\nadmin = anna@example.com");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> text = open("services.ini").read()
>>> records = trex.records(text, "paragraph")
>>> start, end = records[1]
>>> print(text[start:end])
[db]
host = 10.0.0.9
admin = anna@example.com
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $text = Get-Content -Raw -Path ./services.ini
PS> (Get-TrexRecord $text -Record paragraph)[1].Text
[db]
host = 10.0.0.9
admin = anna@example.com
```
{{< /tab >}}
{{< /tabs >}}

## Units with a clear end

| Unit | One record is |
|---|---|
| `line` | A line. This is the default. |
| `entry` | One entry of a log, with all of its lines. See [Log entries](../log-entries/). |
| `paragraph` | The lines up to the next empty line. |
| `file` | The whole file. |
| `block` | A pair of brackets with its contents. A pair inside another pair is also a record. |

## Units that TREX finds from the contents

| Unit | One record is |
|---|---|
| `unit` | A [supertoken](../../pattern-syntax/structures/#supertokens), which is a group of tokens such as an assignment. |
| `unit:assign` | A supertoken with this role: `call`, `assign`, `kv`, `list`, `numeric` or `plain`. |
| `period` | One repetition, in a text that repeats the same sequence of supertokens. |
| `seam` | A part up to the next place where the text changes. See [Seam](../../axes/seam/). |
| `bind`, `bind:5` | A part up to the next weak connection between two bytes. See [Gravity](../../axes/gravity/). |
| `auto` | `seam` or `bind`. TREX uses the unit with more records that begin at the start of a line. |
| `texture` | A part with one kind of text, such as code. See [Spectral](../../axes/spectral/). |
| `shape` | A part whose lines have a similar outline. See [Shape](../../axes/shape/). |

The number after `bind` is a percentage: `bind:5` ends a record at the weakest five of a hundred connections. Without a
number, `bind` makes as many records as `seam`.

## Records from a pattern

| Command line | Python | PowerShell | One record is |
|---|---|---|---|
| `--record-start P` | `record_start=P` | `-RecordStart P` | The text from a match of P to the next match. |
| `--record-span P` | `record_span=P` | `-RecordSpan P` | A match of P. |

The text before the first match of `--record-start` is not in any record. In Rust, the two units are `RecordUnit::Start`
and `RecordUnit::Span`.

This example uses `--record-start` to make a record of each section, even if a section has an empty line inside:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --any -e '\E' --record-start '^ "["' --count services.ini
2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;

let text = b"[web]\nhost = 10.0.0.5\nport = 8080\n\n[db]\nhost = 10.0.0.9\nadmin = anna@example.com\n\n[mail]\nadmin = bob@example.com\n";
let sections = RecordUnit::Start(trex::parse(r#"^ "[""#).expect("valid pattern"));
let email = trex::parse(r"\E").expect("valid pattern");
let records = sections.records(text).expect("sections");
let with_email = records.iter().filter(|(start, end)| trex::is_match(&email, &text[*start..*end])).count();
assert_eq!((records.len(), with_email), (3, 2));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> start = trex.Pattern('^ "["', tokens=True)
>>> len(trex.query(r"\E", path="services.ini", record_start=start))
2
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $start = New-TrexPattern '^ "["' -Tokens
PS> (Find-TrexRecord '\E' -Path ./services.ini -RecordStart $start | Measure-Object).Count
2
```
{{< /tab >}}
{{< /tabs >}}

## Where a unit can be used

| Option | Effect |
|---|---|
| `trex scan --any -e P --record UNIT` | Prints the records with a match. See [Record queries](../record-queries/). |
| `trex head`, `tail` and `lines` with `--record UNIT` | Prints records by their number. |
| `trex scan P -C UNIT` | Prints the record around each match. See [Context](../../matching/context/). |
| `trex templates --record UNIT` | Finds the forms of whole records. |

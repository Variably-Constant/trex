---
title: Search part of a file
linkTitle: Search part of a file
weight: 3
aliases:
  - /docs/how-to/work-on-part-of-a-file/
---

A log has old lines and recent ones, and only the lines since the last release matter. This guide
searches one part of a file: a range of lines, the start or the end.

## A log with a release in it

```console
$ cat app.log
2026-03-01T22:10:41Z ERROR disk full on /var/log
2026-03-01T22:14:03Z INFO disk cleaned, 41GB free
2026-03-02T08:59:58Z INFO release 4.2 started
2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
2026-03-02T09:00:15Z INFO GET /orders took 95ms
2026-03-02T09:01:02Z ERROR payment refused for ann@y.org
2026-03-02T09:01:30Z WARN GET /orders took 2400ms
2026-03-02T09:02:11Z INFO GET /cart took 88ms
```

Release 4.2 started on line 3. The question is which errors came after it.

## Searching the whole file finds old errors

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex ERROR app.log
2026-03-01T22:10:41Z ERROR disk full on /var/log
2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
2026-03-02T09:01:02Z ERROR payment refused for ann@y.org
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-01T22:10:41Z ERROR disk full on /var/log
2026-03-01T22:14:03Z INFO disk cleaned, 41GB free
2026-03-02T08:59:58Z INFO release 4.2 started
2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
2026-03-02T09:00:15Z INFO GET /orders took 95ms
2026-03-02T09:01:02Z ERROR payment refused for ann@y.org
2026-03-02T09:01:30Z WARN GET /orders took 2400ms
2026-03-02T09:02:11Z INFO GET /cart took 88ms
";
let error = trex::parse(r#""ERROR""#).expect("valid pattern");
let numbers: Vec<usize> = (1..).zip(log.lines()).filter(|(_, line)| trex::is_match(&error, line.as_bytes())).map(|(n, _)| n).collect();
assert_eq!(numbers, [1, 4, 6]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for line in trex.Pattern('"ERROR"').grep(path="app.log"):
...     print(line.text)
2026-03-01T22:10:41Z ERROR disk full on /var/log
2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
2026-03-02T09:01:02Z ERROR payment refused for ann@y.org
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./app.log | Where-Object { Test-TrexMatch '"ERROR"' $_ }
2026-03-01T22:10:41Z ERROR disk full on /var/log
2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
2026-03-02T09:01:02Z ERROR payment refused for ann@y.org
```
{{< /tab >}}
{{< /tabs >}}

The first error is from the evening before the release, so the release did not cause it.

## Search a range of lines

First find the line of the release. `-n` prints line numbers:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n release app.log
3:2026-03-02T08:59:58Z INFO release 4.2 started
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-01T22:10:41Z ERROR disk full on /var/log
2026-03-01T22:14:03Z INFO disk cleaned, 41GB free
2026-03-02T08:59:58Z INFO release 4.2 started
2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
2026-03-02T09:00:15Z INFO GET /orders took 95ms
2026-03-02T09:01:02Z ERROR payment refused for ann@y.org
2026-03-02T09:01:30Z WARN GET /orders took 2400ms
2026-03-02T09:02:11Z INFO GET /cart took 88ms
";
let release = trex::parse(r#""release""#).expect("valid pattern");
let line = log.lines().position(|line| trex::is_match(&release, line.as_bytes()));
assert_eq!(line, Some(2)); // counted from 0, so this is line 3
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [line.number for line in trex.Pattern('"release"').grep(path="app.log")]
[3]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Select-TrexMatch '"release"' -Path ./app.log).LineNumber
3
```
{{< /tab >}}
{{< /tabs >}}

Then search from line 3 to the end of the file:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n ERROR app.log --lines 3..
4:2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
6:2026-03-02T09:01:02Z ERROR payment refused for ann@y.org
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;
use trex::window::{Select, window_of};

let log = "2026-03-01T22:10:41Z ERROR disk full on /var/log
2026-03-01T22:14:03Z INFO disk cleaned, 41GB free
2026-03-02T08:59:58Z INFO release 4.2 started
2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
2026-03-02T09:00:15Z INFO GET /orders took 95ms
2026-03-02T09:01:02Z ERROR payment refused for ann@y.org
2026-03-02T09:01:30Z WARN GET /orders took 2400ms
2026-03-02T09:02:11Z INFO GET /cart took 88ms
";
let part = window_of(log.as_bytes(), Select::parse_range("3..").expect("a range"), &RecordUnit::Line).expect("lines read");
let error = trex::parse(r#""ERROR""#).expect("valid pattern");
assert_eq!(trex::scan(&error, log.as_bytes()).len(), 3);
assert_eq!(trex::scan(&error, &part.bytes).len(), 2);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern('"ERROR"').grep(path="app.log", lines="3.."):
...     print(line.number, line.text)
4 2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
6 2026-03-02T09:01:02Z ERROR payment refused for ann@y.org
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"ERROR" .*? $ .' -Path ./app.log -Lines 3.. | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         4 ERROR payment refused for bob@x.com
         6 ERROR payment refused for ann@y.org
```
{{< /tab >}}
{{< /tabs >}}

Both errors are about payments. The line numbers are those of the whole file, so you can go to the
line in an editor.

| Range | Lines that are searched |
|---|---|
| `--lines 3..` | Line 3 and everything after it. |
| `--lines 3..6` | Lines 3 to 6. |
| `--lines ..6` | The first six lines. |

## Search the end of a file

`trex scan` has the option `--tail`. It reads the last lines from the end of the file, so it is fast
on a file of any size:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"ERROR"' app.log --tail 4 -H
app.log:6:22: "ERROR"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;
use trex::window::{Select, window_of};

let log = "2026-03-01T22:10:41Z ERROR disk full on /var/log
2026-03-01T22:14:03Z INFO disk cleaned, 41GB free
2026-03-02T08:59:58Z INFO release 4.2 started
2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
2026-03-02T09:00:15Z INFO GET /orders took 95ms
2026-03-02T09:01:02Z ERROR payment refused for ann@y.org
2026-03-02T09:01:30Z WARN GET /orders took 2400ms
2026-03-02T09:02:11Z INFO GET /cart took 88ms
";
let part = window_of(log.as_bytes(), Select::Tail(4), &RecordUnit::Line).expect("lines read");
let error = trex::parse(r#""ERROR""#).expect("valid pattern");
assert_eq!(trex::scan(&error, &part.bytes).len(), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern('"ERROR"').grep(path="app.log", tail=4):
...     print(line.number, line.text)
6 2026-03-02T09:01:02Z ERROR payment refused for ann@y.org
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"ERROR"' -Path ./app.log -Tail 4 | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         6 ERROR
```
{{< /tab >}}
{{< /tabs >}}

`--head 4` searches the first four lines in the same way.

## Print lines without searching

Without a pattern, the default command prints the lines you name:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex --last 2 app.log
2026-03-02T09:01:30Z WARN GET /orders took 2400ms
2026-03-02T09:02:11Z INFO GET /cart took 88ms

$ trex --lines 3..4 app.log
2026-03-02T08:59:58Z INFO release 4.2 started
2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;
use trex::window::{Select, window_of};

let log = "2026-03-01T22:10:41Z ERROR disk full on /var/log
2026-03-01T22:14:03Z INFO disk cleaned, 41GB free
2026-03-02T08:59:58Z INFO release 4.2 started
2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
2026-03-02T09:00:15Z INFO GET /orders took 95ms
2026-03-02T09:01:02Z ERROR payment refused for ann@y.org
2026-03-02T09:01:30Z WARN GET /orders took 2400ms
2026-03-02T09:02:11Z INFO GET /cart took 88ms
";
let last = window_of(log.as_bytes(), Select::Tail(2), &RecordUnit::Line).expect("lines read");
assert_eq!(String::from_utf8_lossy(&last.bytes).lines().count(), 2);
let middle = window_of(log.as_bytes(), Select::parse_range("3..4").expect("a range"), &RecordUnit::Line).expect("lines read");
assert!(middle.bytes.starts_with(b"2026-03-02T08:59:58Z INFO release"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> print(trex.tail(2, path="app.log"), end="")
2026-03-02T09:01:30Z WARN GET /orders took 2400ms
2026-03-02T09:02:11Z INFO GET /cart took 88ms
>>> print(trex.lines("3..4", path="app.log"), end="")
2026-03-02T08:59:58Z INFO release 4.2 started
2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexLine -Path ./app.log -Tail 2).Text
2026-03-02T09:01:30Z WARN GET /orders took 2400ms
2026-03-02T09:02:11Z INFO GET /cart took 88ms

PS> (Get-TrexLine -Path ./app.log -Lines 3..4).Text
2026-03-02T08:59:58Z INFO release 4.2 started
2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
```
{{< /tab >}}
{{< /tabs >}}

`--first` and `--last` have another meaning when there is a pattern. They then count the lines that
match:

| Command | What it prints |
|---|---|
| `trex --last 2 app.log` | The last two lines of the file. |
| `trex --last 2 ERROR app.log` | The last two lines that match, from anywhere in the file. |
| `trex scan '"ERROR"' app.log --tail 2` | Every match in the last two lines of the file. |

## Change or mask only that part

The commands that change text take the same options. This one prints the lines since the release and
hides the names in the email addresses, so that you can send the lines to someone else:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '\E:mail' app.log --lines 3.. --keep mail:domain
2026-03-02T08:59:58Z INFO release 4.2 started
2026-03-02T09:00:12Z ERROR payment refused for ****x.com
2026-03-02T09:00:15Z INFO GET /orders took 95ms
2026-03-02T09:01:02Z ERROR payment refused for ****y.org
2026-03-02T09:01:30Z WARN GET /orders took 2400ms
2026-03-02T09:02:11Z INFO GET /cart took 88ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{ReadAs, written};
use trex::records::RecordUnit;
use trex::window::{Select, window_of};
use trex::{Keep, Mask, redactions};

let log = "2026-03-01T22:10:41Z ERROR disk full on /var/log
2026-03-01T22:14:03Z INFO disk cleaned, 41GB free
2026-03-02T08:59:58Z INFO release 4.2 started
2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
2026-03-02T09:00:15Z INFO GET /orders took 95ms
2026-03-02T09:01:02Z ERROR payment refused for ann@y.org
2026-03-02T09:01:30Z WARN GET /orders took 2400ms
2026-03-02T09:02:11Z INFO GET /cart took 88ms
";
let part = window_of(log.as_bytes(), Select::parse_range("3..").expect("a range"), &RecordUnit::Line).expect("lines read").bytes;
let address = trex::parse(r"\E:mail").expect("valid pattern");
let keep = Keep::parse_list("mail:domain", &address.capture_names()).expect("valid parts");
let mut stars = Mask::parse("*").expect("a mask");
let found = trex::captures(&address, &part, &trex::scan(&address, &part));
let masked = written(&part, &redactions(&part, &found, &keep, &mut stars), ReadAs::Decoded);
let masked = String::from_utf8(masked).expect("a text");
assert!(masked.starts_with("2026-03-02T08:59:58Z INFO release 4.2 started\n"));
assert!(masked.contains("payment refused for ****x.com\n"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> log = open("app.log").read()
>>> print(trex.Pattern(r"\E:mail").redact(log, keep="mail:domain", lines="3.."), end="")
2026-03-02T08:59:58Z INFO release 4.2 started
2026-03-02T09:00:12Z ERROR payment refused for ****x.com
2026-03-02T09:00:15Z INFO GET /orders took 95ms
2026-03-02T09:01:02Z ERROR payment refused for ****y.org
2026-03-02T09:01:30Z WARN GET /orders took 2400ms
2026-03-02T09:02:11Z INFO GET /cart took 88ms
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Protect-TrexText '\E:mail' -Keep mail:domain -Path ./app.log -Lines 3..
2026-03-02T08:59:58Z INFO release 4.2 started
2026-03-02T09:00:12Z ERROR payment refused for ****x.com
2026-03-02T09:00:15Z INFO GET /orders took 95ms
2026-03-02T09:01:02Z ERROR payment refused for ****y.org
2026-03-02T09:01:30Z WARN GET /orders took 2400ms
2026-03-02T09:02:11Z INFO GET /cart took 88ms
```
{{< /tab >}}
{{< /tabs >}}

## A second example: the newest entry of a change list

This file has one heading and one paragraph for each version, with the newest first:

```console
$ cat changes.txt
Version 4.2

Faster search in large folders.
Fixes the crash on an empty folder.

Version 4.1

Adds the search for large folders.
```

`--record paragraph` counts paragraphs in place of lines. The first two paragraphs are the newest
version, for any number of lines in them:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex head 2 --record paragraph changes.txt
Version 4.2

Faster search in large folders.
Fixes the crash on an empty folder.
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;
use trex::window::{Select, window_of};

let changes = "Version 4.2

Faster search in large folders.
Fixes the crash on an empty folder.

Version 4.1

Adds the search for large folders.
";
let newest = window_of(changes.as_bytes(), Select::Head(2), &RecordUnit::Paragraph).expect("paragraphs read");
let newest = String::from_utf8_lossy(&newest.bytes);
assert!(newest.starts_with("Version 4.2") && !newest.contains("Version 4.1"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> print(trex.head(2, path="changes.txt", record="paragraph").rstrip())
Version 4.2
<BLANKLINE>
Faster search in large folders.
Fixes the crash on an empty folder.
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexLine -Path ./changes.txt -Head 2 -Record paragraph).Text
Version 4.2

Faster search in large folders.
Fixes the crash on an empty folder.
```
{{< /tab >}}
{{< /tabs >}}

## Common mistakes

### The range is written with a dash

A range has two dots, `3..6`. With a dash the command stops with an error:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex ERROR app.log --lines 3-6
trex: --lines "3-6": "3-6" is not a record number (invalid digit found in string)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let refused = trex::window::Select::parse_range("3-6").expect_err("a dash is not a range");
assert!(refused.contains("is not a record number"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> try:
...     trex.lines("3-6", path="app.log")
... except ValueError as error:
...     print(error)
lines "3-6": "3-6" is not a record number (invalid digit found in string)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> try { Get-TrexLine -Path ./app.log -Lines 3-6 } catch { $_.Exception.Message }
-Lines "3-6": "3-6" is not a record number (invalid digit found in string)
```
{{< /tab >}}
{{< /tabs >}}

### The line number is different the next time

A log can start again as an empty file, and then the release is on another line. The time of the
release stays the same. `\T{>2026-03-02T09:00:00Z}` matches a time after 09:00, and the rest of the
pattern matches the error next to it:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\T{>2026-03-02T09:00:00Z} "ERROR"' app.log
2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
2026-03-02T09:01:02Z ERROR payment refused for ann@y.org
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-01T22:10:41Z ERROR disk full on /var/log
2026-03-01T22:14:03Z INFO disk cleaned, 41GB free
2026-03-02T08:59:58Z INFO release 4.2 started
2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
2026-03-02T09:00:15Z INFO GET /orders took 95ms
2026-03-02T09:01:02Z ERROR payment refused for ann@y.org
2026-03-02T09:01:30Z WARN GET /orders took 2400ms
2026-03-02T09:02:11Z INFO GET /cart took 88ms
";
let after = trex::parse(r#"\T{>2026-03-02T09:00:00Z} "ERROR""#).expect("valid pattern");
let found: Vec<&str> = trex::scan(&after, log.as_bytes()).iter().map(|s| &log[s.range()]).collect();
assert_eq!(found, ["2026-03-02T09:00:12Z ERROR", "2026-03-02T09:01:02Z ERROR"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r'\T{>2026-03-02T09:00:00Z} "ERROR"').grep(path="app.log"):
...     print(line.text)
2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
2026-03-02T09:01:02Z ERROR payment refused for ann@y.org
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./app.log | Where-Object { Test-TrexMatch '\T{>2026-03-02T09:00:00Z} "ERROR"' $_ }
2026-03-02T09:00:12Z ERROR payment refused for bob@x.com
2026-03-02T09:01:02Z ERROR payment refused for ann@y.org
```
{{< /tab >}}
{{< /tabs >}}

## Next steps

- [Search a live stream](../search-a-live-stream/) to follow a log while it grows.
- [Filter by value](../../pull-out-data/filter-by-value/) for more conditions on times and sizes.
- [Mask private data](../../work-with-logs/mask-private-data/) for more ways to hide parts of a line.
- [Parts of a file](../../../reference/parts-of-a-file/) for every option that selects part of a file.

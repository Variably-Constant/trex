---
title: Log entries
linkTitle: Log entries
weight: 6
---

In many logs, an entry can have several lines, such as an error with the calls that led to it. The unit `entry` makes one
record of all these lines. The example file `checkout.log` has such entries:

```console
$ trex head 9 checkout.log
2026-03-02T08:00:01Z INFO checkout 3.2.0 listens on port 8080
2026-03-02T08:00:14Z INFO order 4410 paid in 84ms
2026-03-02T08:00:52Z INFO order 4411 paid in 91ms
2026-03-02T08:01:37Z INFO order 4412 paid in 79ms
2026-03-02T08:02:09Z ERROR order 4413 failed
TimeoutError: no reply from pay.example.com after 30s
    at charge (payments.js:41)
    at checkout (cart.js:12)
2026-03-02T08:02:40Z INFO order 4413 paid in 102ms
```

This example prints every entry with a `TimeoutError`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --any -e '"TimeoutError"' --record entry checkout.log
2026-03-02T08:02:09Z ERROR order 4413 failed
TimeoutError: no reply from pay.example.com after 30s
    at charge (payments.js:41)
    at checkout (cart.js:12)
--
2026-03-02T08:09:20Z ERROR order 4423 failed
TimeoutError: no reply from pay.example.com after 30s
    at charge (payments.js:41)
    at checkout (cart.js:12)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::{Quantifier, Query, RecordUnit};

let log = std::fs::read("tests/documented/checkout.log").expect("the log is read");
let query = Query {
    quantifier: Quantifier::Any,
    positives: vec![trex::parse(r#""TimeoutError""#).expect("valid pattern")],
    set: None,
    negatives: Vec::new(),
    unit: RecordUnit::Entry,
};
let hits = query.hits(&log, &trex::ShapeSet::new(), false).expect("entries");
assert_eq!(hits.len(), 2);
let first = String::from_utf8_lossy(&log[hits[0].start..hits[0].end]);
assert!(first.starts_with("2026-03-02T08:02:09Z ERROR order 4413 failed"));
assert_eq!(first.lines().count(), 4);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for r in trex.query('"TimeoutError"', path="checkout.log", record="entry"):
...     print(r.text)
2026-03-02T08:02:09Z ERROR order 4413 failed
TimeoutError: no reply from pay.example.com after 30s
    at charge (payments.js:41)
    at checkout (cart.js:12)
2026-03-02T08:09:20Z ERROR order 4423 failed
TimeoutError: no reply from pay.example.com after 30s
    at charge (payments.js:41)
    at checkout (cart.js:12)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Find-TrexRecord '"TimeoutError"' -Path ./checkout.log -Record entry).Text
2026-03-02T08:02:09Z ERROR order 4413 failed
TimeoutError: no reply from pay.example.com after 30s
    at charge (payments.js:41)
    at checkout (cart.js:12)
2026-03-02T08:09:20Z ERROR order 4423 failed
TimeoutError: no reply from pay.example.com after 30s
    at charge (payments.js:41)
    at checkout (cart.js:12)
```
{{< /tab >}}
{{< /tabs >}}

## How TREX finds the entries

First, TREX checks that the text is a log. [When a text is a log](../../detection/text-and-tables/#when-a-text-is-a-log)
lists the conditions. The most important one is that at least 20 lines start with a time, or with a number.

| Line | What it is |
|---|---|
| A line that starts with the time | The first line of an entry. The time can be the first token of the line, or one of the next seven. |
| Any other line, also an empty one | A part of the entry above it. |
| A line above the first entry | A record of its own. |

In a log with numbers in place of times, an entry starts with a number, which is one of the first two tokens of the line.

## A short log, or another form

If the text does not meet the conditions, `entry` is the same as `line`. `--record-start` then takes a pattern for the
start of an entry:

```console
$ cat events.log
2026-09-15T10:00:00Z login ok
  user bob@example.com from 10.0.0.1
2026-09-15T10:01:00Z login failed
  user amy@example.com from 10.0.0.2
2026-09-15T10:02:00Z logout
  user bob@example.com
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --all -e '"failed"' -e '\I' --record-start '^ \T' events.log
2026-09-15T10:01:00Z login failed
  user amy@example.com from 10.0.0.2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::{Quantifier, Query, RecordUnit};

let log = b"2026-09-15T10:00:00Z login ok
  user bob@example.com from 10.0.0.1
2026-09-15T10:01:00Z login failed
  user amy@example.com from 10.0.0.2
2026-09-15T10:02:00Z logout
  user bob@example.com
";
let query = Query {
    quantifier: Quantifier::All,
    positives: vec![trex::parse(r#""failed""#).expect("valid"), trex::parse(r"\I").expect("valid")],
    set: None,
    negatives: Vec::new(),
    unit: RecordUnit::Start(trex::parse(r"^ \T").expect("valid")),
};
let hits = query.hits(log, &trex::ShapeSet::new(), false).expect("entries");
let texts: Vec<&[u8]> = hits.iter().map(|hit| &log[hit.start..hit.end]).collect();
assert_eq!(texts, [&b"2026-09-15T10:01:00Z login failed\n  user amy@example.com from 10.0.0.2\n"[..]]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for r in trex.query(['"failed"', r"\I"], path="events.log", require="all", record_start=r"^ \T"):
...     print(r.text, end="")
2026-09-15T10:01:00Z login failed
  user amy@example.com from 10.0.0.2
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Find-TrexRecord '"failed"', '\I' -Path ./events.log -RecordStart '^ \T' -All).Text
2026-09-15T10:01:00Z login failed
  user amy@example.com from 10.0.0.2
```
{{< /tab >}}
{{< /tabs >}}

## Which commands use entries

The default command and `trex grep` always print lines. `trex scan` uses the entries of a log also without `--record`:

| Option of `trex scan` | In a log with entries of several lines |
|---|---|
| `-A N`, `-B N`, `-C N` | Print N entries after a match, before it, or both. |
| `-v` | Prints the entries without a match. |
| `--count` | Counts the entries with a match. |
| `--head`, `--tail`, `--lines` | Still count lines. |
| `--any`, `--all`, `--none`, `--at-least` | Print lines, except with `--record entry`. |

`--record line` counts lines in all these cases:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"at"' --count checkout.log
3
$ trex scan '"at"' --count --record line checkout.log
6
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::{Quantifier, Query, RecordUnit};

let log = std::fs::read("tests/documented/checkout.log").expect("the log is read");
let count = |unit: RecordUnit| {
    let query = Query {
        quantifier: Quantifier::Any,
        positives: vec![trex::parse(r#""at""#).expect("valid pattern")],
        set: None,
        negatives: Vec::new(),
        unit,
    };
    query.hits(&log, &trex::ShapeSet::new(), false).expect("records").len()
};
assert_eq!(count(RecordUnit::Entry), 3);
assert_eq!(count(RecordUnit::Line), 6);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> word = trex.Pattern('"at"')
>>> [line.number for line in word.grep(path="checkout.log") if line.is_match][:4]
[5, 6, 7, 8]
>>> [line.number for line in word.grep(path="checkout.log", record="line") if line.is_match][:4]
[7, 8, 17, 18]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Select-TrexMatch '"at"' -Path ./checkout.log -Count).Count
3

PS> (Select-TrexMatch '"at"' -Path ./checkout.log -Count -Record line).Count
6
```
{{< /tab >}}
{{< /tabs >}}

The log has three entries with `at`, and six lines with it. In Python, `grep` gives all lines of such an entry.

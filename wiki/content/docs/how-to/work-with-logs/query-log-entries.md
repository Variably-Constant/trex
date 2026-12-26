---
title: Search log entries of several lines
linkTitle: Search log entries of several lines
weight: 2
aliases:
  - /docs/how-to/query-records/
---

An error in a log often has more than one line: the message, and then a report from the program. A normal
search prints only the line with the word that you searched for. This guide prints the whole entry, and
finds entries by several words at once.

## The log

This shop saves orders. Two of them failed, and each failure has five lines:

```console
$ cat app.log
2026-03-02 21:58:12 INFO order 4711 saved
2026-03-02 21:58:14 ERROR order 4712 failed
Traceback (most recent call last):
  File "shop/orders.py", line 88, in save
    price = row["price"]
KeyError: 'price'
2026-03-02 21:58:19 INFO order 4713 saved
2026-03-02 21:58:31 ERROR order 4714 failed
Traceback (most recent call last):
  File "shop/stock.py", line 12, in reserve
    conn = pool.get(timeout=5)
TimeoutError: db-01 did not respond
2026-03-02 21:58:36 INFO order 4715 saved
```

## A search prints only one line

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex KeyError app.log
KeyError: 'price'
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = r#"2026-03-02 21:58:12 INFO order 4711 saved
2026-03-02 21:58:14 ERROR order 4712 failed
Traceback (most recent call last):
  File "shop/orders.py", line 88, in save
    price = row["price"]
KeyError: 'price'
2026-03-02 21:58:19 INFO order 4713 saved
2026-03-02 21:58:31 ERROR order 4714 failed
Traceback (most recent call last):
  File "shop/stock.py", line 12, in reserve
    conn = pool.get(timeout=5)
TimeoutError: db-01 did not respond
2026-03-02 21:58:36 INFO order 4715 saved
"#;
let word = trex::parse(r#""KeyError""#).expect("valid pattern");
let lines: Vec<&str> = log.lines().filter(|line| trex::is_match(&word, line.as_bytes())).collect();
assert_eq!(lines, ["KeyError: 'price'"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for line in trex.Pattern('"KeyError"').grep(path="app.log"):
...     print(line.text)
KeyError: 'price'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./app.log | Where-Object { Test-TrexMatch '"KeyError"' $_ }
KeyError: 'price'
```
{{< /tab >}}
{{< /tabs >}}

The number of the order is four lines earlier. `-B 4` prints four lines before the match, but the next
error can have a longer report.

## Print the whole entry

Every entry starts with a time at the start of a line. `--record-start` takes a pattern for that:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --any -e '"KeyError"' --record-start '^ \T' app.log
2026-03-02 21:58:14 ERROR order 4712 failed
Traceback (most recent call last):
  File "shop/orders.py", line 88, in save
    price = row["price"]
KeyError: 'price'
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::{Quantifier, Query, RecordUnit};

let log = br#"2026-03-02 21:58:12 INFO order 4711 saved
2026-03-02 21:58:14 ERROR order 4712 failed
Traceback (most recent call last):
  File "shop/orders.py", line 88, in save
    price = row["price"]
KeyError: 'price'
2026-03-02 21:58:19 INFO order 4713 saved
2026-03-02 21:58:31 ERROR order 4714 failed
Traceback (most recent call last):
  File "shop/stock.py", line 12, in reserve
    conn = pool.get(timeout=5)
TimeoutError: db-01 did not respond
2026-03-02 21:58:36 INFO order 4715 saved
"#;
let query = Query {
    quantifier: Quantifier::Any,
    positives: vec![trex::parse(r#""KeyError""#).expect("valid pattern")],
    set: None,
    negatives: Vec::new(),
    unit: RecordUnit::Start(trex::parse(r"^ \T").expect("valid pattern")),
};
let entries = query.hits(log, &trex::ShapeSet::new(), false).expect("entries");
assert_eq!(entries.len(), 1);
assert!(log[entries[0].start..entries[0].end].starts_with(b"2026-03-02 21:58:14 ERROR order 4712 failed"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for entry in trex.query('"KeyError"', path="app.log", record_start=r"^ \T"):
...     print(entry.text, end="")
2026-03-02 21:58:14 ERROR order 4712 failed
Traceback (most recent call last):
  File "shop/orders.py", line 88, in save
    price = row["price"]
KeyError: 'price'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Find-TrexRecord '"KeyError"' -Path ./app.log -RecordStart '^ \T').Text
2026-03-02 21:58:14 ERROR order 4712 failed
Traceback (most recent call last):
  File "shop/orders.py", line 88, in save
    price = row["price"]
KeyError: 'price'
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `--any` | Prints the entries that have at least one of the patterns. |
| `-e '"KeyError"'` | Gives one pattern. You can use `-e` more than once. |
| `^` | Is the start of a line. |
| `\T` | Is a time, such as `2026-03-02 21:58:14`. |

TREX starts an entry at each line that begins with a time, and the entry ends before the next one. This
log has five entries. Only the second one contains the word `KeyError`, so TREX prints lines 2 to 6.

## Search for several words

These options choose the entries. The examples use the log above:

| Option | Prints the entries that have | Example |
|---|---|---|
| `--any` | At least one of the patterns. | `--any -e '"KeyError"' -e '"TimeoutError"'` |
| `--all` | All of the patterns. | `--all -e '"ERROR"' -e '"db"'` |
| `--none` | None of the patterns. | `--none -e '"INFO"'` |
| `--at-least 2` | At least two of the patterns. | `--at-least 2 -e '"ERROR"' -e '"db"' -e '"pool"'` |

[Record queries](../../../reference/records/record-queries/) lists the same options for Python and PowerShell.

`--not` is an addition to these options. It leaves out the entries that have its pattern. This command
prints the errors that are not timeouts:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --any -e '"ERROR"' --not '"TimeoutError"' --record-start '^ \T' app.log
2026-03-02 21:58:14 ERROR order 4712 failed
Traceback (most recent call last):
  File "shop/orders.py", line 88, in save
    price = row["price"]
KeyError: 'price'
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::{Quantifier, Query, RecordUnit};

let log = br#"2026-03-02 21:58:12 INFO order 4711 saved
2026-03-02 21:58:14 ERROR order 4712 failed
Traceback (most recent call last):
  File "shop/orders.py", line 88, in save
    price = row["price"]
KeyError: 'price'
2026-03-02 21:58:19 INFO order 4713 saved
2026-03-02 21:58:31 ERROR order 4714 failed
Traceback (most recent call last):
  File "shop/stock.py", line 12, in reserve
    conn = pool.get(timeout=5)
TimeoutError: db-01 did not respond
2026-03-02 21:58:36 INFO order 4715 saved
"#;
let query = Query {
    quantifier: Quantifier::Any,
    positives: vec![trex::parse(r#""ERROR""#).expect("valid pattern")],
    set: None,
    negatives: vec![trex::parse(r#""TimeoutError""#).expect("valid pattern")],
    unit: RecordUnit::Start(trex::parse(r"^ \T").expect("valid pattern")),
};
assert_eq!(query.hits(log, &trex::ShapeSet::new(), false).expect("entries").len(), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> errors = trex.query('"ERROR"', path="app.log", record_start=r"^ \T", exclude='"TimeoutError"')
>>> [(entry.line, entry.text.splitlines()[0]) for entry in errors]
[(2, '2026-03-02 21:58:14 ERROR order 4712 failed')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Find-TrexRecord '"ERROR"' -Not '"TimeoutError"' -Path ./app.log -RecordStart '^ \T').Text
2026-03-02 21:58:14 ERROR order 4712 failed
Traceback (most recent call last):
  File "shop/orders.py", line 88, in save
    price = row["price"]
KeyError: 'price'
```
{{< /tab >}}
{{< /tabs >}}

`--count` prints how many entries match, in place of the entries.

## Make a table of the errors

A pattern can also start on one line of an entry and end on another. This one saves the number of the order
and the name of the error:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"ERROR" "order" \N:order "failed" [^\T]*? ^ \W:error ":"' app.log --fields
record  lines  order  error
1       2      4712   KeyError
2       8      4714   TimeoutError
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = r#"2026-03-02 21:58:12 INFO order 4711 saved
2026-03-02 21:58:14 ERROR order 4712 failed
Traceback (most recent call last):
  File "shop/orders.py", line 88, in save
    price = row["price"]
KeyError: 'price'
2026-03-02 21:58:19 INFO order 4713 saved
2026-03-02 21:58:31 ERROR order 4714 failed
Traceback (most recent call last):
  File "shop/stock.py", line 12, in reserve
    conn = pool.get(timeout=5)
TimeoutError: db-01 did not respond
2026-03-02 21:58:36 INFO order 4715 saved
"#;
let failure = trex::parse(r#""ERROR" "order" \N:order "failed" [^\T]*? ^ \W:error ":""#).expect("valid pattern");
let row = trex::Template::parse_report("${order} ${error}", &failure.capture_names()).expect("valid template");
let found = trex::captures(&failure, log.as_bytes(), &trex::scan(&failure, log.as_bytes()));
let rows: Vec<String> = found.iter().map(|m| row.render(m, log.as_bytes())).collect();
assert_eq!(rows, ["4712 KeyError", "4714 TimeoutError"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> failure = trex.Pattern(r'"ERROR" "order" \N:order "failed" [^\T]*? ^ \W:error ":"')
>>> [(m["order"], m["error"]) for m in failure.scan(open("app.log").read())]
[('4712', 'KeyError'), ('4714', 'TimeoutError')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $failure = '"ERROR" "order" \N:order "failed" [^\T]*? ^ \W:error ":"'
PS> Get-Content ./app.log -Raw | ConvertFrom-TrexText $failure

order error
----- -----
4712  KeyError
4714  TimeoutError
```
{{< /tab >}}
{{< /tabs >}}

`[^\T]*?` is any text without a time, so the match stays in one entry. `^ \W:error ":"` is a line that
starts with a word and a colon.

## A second example: sections of a settings file

Entries do not need a time. In this file, an empty line is between the sections:

```console
$ cat servers.conf
[web-01]
address = 10.0.0.5
backup = daily

[db-01]
address = 10.0.1.7

[web-02]
address = 10.0.0.6
backup = weekly
```

`--record paragraph` uses each paragraph as one entry. This command finds the servers without a backup:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --none -e '"backup"' --record paragraph servers.conf
[db-01]
address = 10.0.1.7
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::{Quantifier, Query, RecordUnit};

let settings = "[web-01]
address = 10.0.0.5
backup = daily

[db-01]
address = 10.0.1.7

[web-02]
address = 10.0.0.6
backup = weekly
";
let query = Query {
    quantifier: Quantifier::None,
    positives: vec![trex::parse(r#""backup""#).expect("valid pattern")],
    set: None,
    negatives: Vec::new(),
    unit: RecordUnit::Paragraph,
};
let sections = query.hits(settings.as_bytes(), &trex::ShapeSet::new(), false).expect("sections");
assert_eq!(sections.len(), 1);
assert!(settings[sections[0].start..].starts_with("[db-01]"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for section in trex.query('"backup"', path="servers.conf", record="paragraph", require="none"):
...     print(section.text)
[db-01]
address = 10.0.1.7
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Find-TrexRecord '"backup"' -Path ./servers.conf -Record paragraph -None).Text
[db-01]
address = 10.0.1.7
```
{{< /tab >}}
{{< /tabs >}}

| Your entries | Option |
|---|---|
| Each one starts with a time. | `--record-start '^ \T'` |
| Each one starts with a word, such as `BEGIN`. | `--record-start '^ "BEGIN"'` |
| An empty line is between them. | `--record paragraph` |
| Each one is a block in brackets, as in program code. | `--record block` |

## Common mistakes

### `no match`, although the word is in the log

The pattern for the start of an entry does not fit the log. In this log the time is in brackets, so no
line begins with a time:

```console
$ cat bracket.log
[2026-03-02 21:58:12] INFO order 4711 saved
[2026-03-02 21:58:14] ERROR order 4712 failed
KeyError: 'price'
```

The first search finds nothing. In the second one, the pattern for the start has the bracket too:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --any -e '"KeyError"' --record-start '^ \T' bracket.log
no match
$ trex scan --any -e '"KeyError"' --record-start '^ "[" \T' bracket.log
[2026-03-02 21:58:14] ERROR order 4712 failed
KeyError: 'price'
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::{Quantifier, Query, RecordUnit};

let log = b"[2026-03-02 21:58:12] INFO order 4711 saved
[2026-03-02 21:58:14] ERROR order 4712 failed
KeyError: 'price'
";
for (start, count) in [(r"^ \T", 0), (r#"^ "[" \T"#, 1)] {
    let query = Query {
        quantifier: Quantifier::Any,
        positives: vec![trex::parse(r#""KeyError""#).expect("valid pattern")],
        set: None,
        negatives: Vec::new(),
        unit: RecordUnit::Start(trex::parse(start).expect("valid pattern")),
    };
    assert_eq!(query.hits(log, &trex::ShapeSet::new(), false).expect("entries").len(), count);
}
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.query('"KeyError"', path="bracket.log", record_start=r"^ \T")
[]
>>> for entry in trex.query('"KeyError"', path="bracket.log", record_start=r'^ "[" \T'):
...     print(entry.text, end="")
[2026-03-02 21:58:14] ERROR order 4712 failed
KeyError: 'price'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> @(Find-TrexRecord '"KeyError"' -Path ./bracket.log -RecordStart '^ \T').Count
0

PS> (Find-TrexRecord '"KeyError"' -Path ./bracket.log -RecordStart '^ "[" \T').Text
[2026-03-02 21:58:14] ERROR order 4712 failed
KeyError: 'price'
```
{{< /tab >}}
{{< /tabs >}}

### `--not` alone finds nothing

`--not` only leaves out entries that another option found. To print the entries without a word, use
`--none` in place of `--not`: `--none -e '"INFO"'`.

## Next steps

- [Summarize a log](../summarize-a-log/) shows which kinds of entry a log has.
- [Extract fields](../../pull-out-data/extract-fields/) explains how to save values under names.
- [Records](../../../reference/records/) in the reference lists every kind of entry and every option.

---
title: Getting started
linkTitle: Getting started
weight: 10
---

In this chapter, you install TREX and make three searches in a log file: for a word, with a regular expression, and for a kind of
value.

You can use TREX on the command line, in Rust, in Python and in PowerShell. Choose a tab, and follow the tutorial in this language.

## Install TREX

{{< tabs >}}
{{< tab name="CLI" >}}
[Rust](https://rustup.rs) 1.98 or later can install the command:

```console
$ cargo install trex-re
$ trex --version
trex 0.4.1
```

The package has the name `trex-re`, and the command has the name `trex`. The
[release page](https://github.com/Variably-Constant/trex/releases/latest) has finished programs for Windows (x64), Linux (x64) and
Mac (Apple silicon).
{{< /tab >}}
{{< tab name="Rust" >}}
Add the crate to `Cargo.toml`:

```toml
[dependencies]
trex-re = "0.4.1"
```

In your code, its name is `trex`.
{{< /tab >}}
{{< tab name="Python" >}}
TREX needs Python 3.11 or later:

```console
$ pip install trex-re
```

In your code, its name is `trex`.
{{< /tab >}}
{{< tab name="PowerShell" >}}
The module works in PowerShell 7 and in Windows PowerShell 5.1:

```powershell
Install-Module Trex
```
{{< /tab >}}
{{< /tabs >}}

## The example file

The tutorial uses the log of a small web shop. Copy it into a file with the name `shop.log`:

```console
$ cat shop.log
2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
```

Each line has a time, a level, a request, its status, the time that it took, and the address of the client.

## Search for a word

On the command line, write `trex`, then a pattern, then a file. This is the default command, and it is enough for most searches. It
prints each line with a match:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex ERROR shop.log
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
";
let error = trex::parse(r#""ERROR""#).expect("a valid pattern");
let lines: Vec<&str> = log.lines().filter(|line| trex::is_match(&error, line.as_bytes())).collect();
assert_eq!(lines, [
    "2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12",
    "2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12",
]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for line in trex.Pattern('"ERROR"').grep(trex.read("shop.log")):
...     print(line.text)
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./shop.log | Where-Object { Test-TrexMatch '"ERROR"' $_ }
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< /tabs >}}

In Rust, Python and PowerShell, the word is in double quotes inside the pattern.

## Search with a regular expression

A regular expression also works. This one finds two words:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex 'WARN|ERROR' shop.log
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
";
let problem = trex::parse_bytes("WARN|ERROR").expect("a valid regular expression");
let lines: Vec<&str> = log.lines().filter(|line| trex::is_match(&problem, line.as_bytes())).collect();
assert_eq!(lines, [
    "2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12",
    "2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31",
    "2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12",
]);
```

`trex::parse_bytes` is for regular expressions, and `trex::parse` is for TREX patterns.
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern("WARN|ERROR").grep(trex.read("shop.log")):
...     print(line.text)
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./shop.log | Where-Object { Test-TrexMatch 'WARN|ERROR' $_ }
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< /tabs >}}

## Search for a kind of value

Which requests took more than one second? A regular expression compares characters, so it cannot compare `1450ms` with one second.

A TREX pattern can. `\R` is the pattern for a duration, and the braces contain a condition:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\R{>1s}' shop.log
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
";
let slow = trex::parse(r"\R{>1s}").expect("a valid pattern");
let lines: Vec<&str> = log.lines().filter(|line| trex::is_match(&slow, line.as_bytes())).collect();
assert_eq!(lines, [
    "2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12",
    "2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31",
    "2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12",
]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> slow = trex.Pattern(r"\R{>1s}")
>>> for line in slow.grep(trex.read("shop.log")):
...     print(line.text)
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./shop.log | Where-Object { Test-TrexMatch '\R{>1s}' $_ }
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< /tabs >}}

TREX compares the values, so the file and the pattern can have different units.

## Print only the match

Often you need the value and not the whole line. On the command line, use the option `-o`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o '\R{>1s}' shop.log
1450ms
2100ms
1800ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
";
let slow = trex::parse(r"\R{>1s}").expect("a valid pattern");
let times: Vec<&str> = trex::scan(&slow, log.as_bytes()).iter().map(|found| &log[found.range()]).collect();
assert_eq!(times, ["1450ms", "2100ms", "1800ms"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [found.text for found in slow.scan(trex.read("shop.log"))]
['1450ms', '2100ms', '1800ms']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\R{>1s}' -Path ./shop.log -Raw
1450ms
2100ms
1800ms
```
{{< /tab >}}
{{< /tabs >}}

## Summary

| Pattern | Kind of pattern |
|---|---|
| `ERROR` | A word. |
| `WARN\|ERROR` | A regular expression. |
| `\R{>1s}` | A TREX pattern: a duration of more than one second. |

On the command line, TREX recognizes the kind of a pattern itself.
[Search with the default command](../../how-to/search-files/the-default-command/) explains how.

In the [next chapter](../first-patterns/), you write TREX patterns for a whole request.

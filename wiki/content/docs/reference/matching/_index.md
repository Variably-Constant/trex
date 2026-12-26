---
title: Matching
linkTitle: Matching
weight: 30
---

This page describes what a match is, and which values it has. The pages in this group describe the parts of a search:

| Page | Contents |
|---|---|
| [Files and folders](files-and-folders/) | Which files a search reads, and how to choose them. |
| [Context](context/) | Lines, blocks or records around a match. |
| [Select and count lines](selecting-lines/) | Lines without a match, limits, counts and tests. |
| [Report templates](report-templates/) | A line of your own for each match. |
| [Explanations](explanations/) | Why a match fits the pattern. |
| [Pattern sets](pattern-sets/) | Many patterns with names in one search. |
| [Color and statistics](color-and-statistics/) | The colors of the output, and numbers about the search. |
| [Texture](texture/) | How to choose files by their main kind of text. |
| [Processor and graphics card](backends/) | What does the search. |

[Pattern syntax](../pattern-syntax/) describes the patterns.

## What a match is

A match is a piece of the text that fits the pattern. TREX searches from the start of the text to its end. After a match,
the search continues at the end of this match, so two matches never have the same text in them.

```console
$ cat access.log
10.0.0.5 GET /index.html 200 5120
10.0.0.7 GET /login 302 0
10.0.0.5 POST /login 200 88
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\I:ip \W:verb' access.log
[0..12] "10.0.0.5 GET"  captures: ip="10.0.0.5", verb="GET"
[34..46] "10.0.0.7 GET"  captures: ip="10.0.0.7", verb="GET"
[60..73] "10.0.0.5 POST"  captures: ip="10.0.0.5", verb="POST"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"10.0.0.5 GET /index.html 200 5120\n10.0.0.7 GET /login 302 0\n10.0.0.5 POST /login 200 88\n";
let pattern = trex::parse(r"\I:ip \W:verb").expect("valid pattern");
let found = trex::captures(&pattern, log, &trex::scan(&pattern, log));
let last = &found[2];
assert_eq!((last.start, last.end), (60, 73));
assert_eq!(last.group("verb", log), Some(&b"POST"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = open("access.log").read()
>>> for m in trex.Pattern(r"\I:ip \W:verb").scan(log):
...     print(m.start, m.end, m["ip"], m["verb"])
0 12 10.0.0.5 GET
34 46 10.0.0.7 GET
60 73 10.0.0.5 POST
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\I:ip \W:verb' -Path ./access.log | Select-Object Start, Length, Text, @{ n = 'verb'; e = { $_.Captures.verb } }

Start Length Text          verb
----- ------ ----          ----
    0     12 10.0.0.5 GET  GET
   34     12 10.0.0.7 GET  GET
   60     13 10.0.0.5 POST POST
```
{{< /tab >}}
{{< /tabs >}}

`\I` is an IP address and `\W` is a word. `:ip` and `:verb` save the two values under these names.

## Places

Each match has a start and an end. The unit is the one that the strings of the language use:

| Language | Unit |
|---|---|
| Command line, Rust | Bytes. |
| Python | Characters for a `str`. `byte_start` and `byte_end` are in bytes. |
| PowerShell | UTF-16 units, as in every .NET string. |

So `text[m.start:m.end]` in Python and `$text.Substring($m.Start, $m.Length)` in PowerShell are the text of the match.

## A saved name without a value

In the pattern `\I:ip | \E:mail`, each match has only one of the two names. The other name has no value:

| Where | Value of the other name |
|---|---|
| Command line | It is not in the output. With `--json`, it is `null`. |
| Rust, Python | `None` |
| PowerShell | `$null` |
| A template | An empty text. |

## Typed values

If a pattern saves one value of a certain kind, such as a duration, TREX also gives its value in a fixed unit. `1450ms`
and `1.45s` then have the same value.

```console
$ cat requests.log
GET /v2/users took 120ms
GET /v2/orders took 1.45s
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\R:took' requests.log --json --duration-unit ms
[{"start":19,"end":24,"text":"120ms","captures":{"took":{"text":"120ms","value":120}}},{"start":45,"end":50,"text":"1.45s","captures":{"took":{"text":"1.45s","value":1450}}}]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::token::TokenKind;
use trex::typed::{Clock, DurationUnit, ValueStyle};

let log = b"GET /v2/users took 120ms\nGET /v2/orders took 1.45s\n";
let pattern = trex::parse(r"\R:took").expect("valid pattern");
let (names, kinds) = (pattern.capture_names(), pattern.capture_kinds());
let style = ValueStyle { duration: DurationUnit::Milliseconds, ..Default::default() };
let found = trex::captures(&pattern, log, &trex::scan(&pattern, log));
let second = trex::Matched::with_kinds(&found[1], log, &names, &kinds).value("took").expect("a duration");
assert_eq!(second.json(TokenKind::Duration, style, Clock::current()), "1450");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.value("took", unit="ms") for m in trex.Pattern(r"\R:took").scan(open("requests.log").read())]
[120, 1450]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\R:took' -Path ./requests.log | ForEach-Object { $_.Groups[0].Value.TotalMilliseconds }
120
1450
```
{{< /tab >}}
{{< /tabs >}}

| Kind | Example | Python | PowerShell |
|---|---|---|---|
| Number | `42`, `0x1F` | `int` | `Int64` |
| Decimal number, money | `3.50`, `$12.50` | `Decimal` | `Decimal` |
| Percent | `85%` | `int` or `Decimal` | `Int64` or `Decimal` |
| Size | `10MB` | `int`, in bytes | `Int64`, in bytes |
| Duration | `1.5s` | `int`, in nanoseconds | `TimeSpan` |
| Time with a date | `2026-03-02T08:00:01Z` | `datetime` | `DateTimeOffset` |
| IP address | `10.0.0.7` | `int` | `String` |
| Network | `10.0.0.0/16` | `tuple` of the address and the length | `String` |
| Version | `v1.4.2` | `tuple` of the numbers | `String` |

- Every other kind, such as a word or a time without a date, has no typed value.
- In Python, `m.value("took", unit="ms")` changes the unit of a duration. `s` also works.
- On the command line, `--json` prints the typed values. `--duration-unit` gives the unit of durations: `ns`, `ms` or `s`.
- `--values` gives the form of numbers in JSON: `exact`, `natural` or `tagged`.

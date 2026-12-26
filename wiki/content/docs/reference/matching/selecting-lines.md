---
title: Select and count lines
linkTitle: Select and count lines
weight: 3
---

These options choose which lines or matches TREX prints, and count them.

## Select

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `-v` | `invert=True` | `-NotMatch` | Prints the lines without a match. |
| `-x` | `whole_line=True` | `-WholeLine` | The match must be the whole line, without the spaces at its start and end. |
| `-m N` | `max_count=N` | `-MaxCount N` | Stops after N matches in each file. With `-v`, it stops after N lines. |
| `--passthru` | | `-Passthru` | Prints every line, with the matches in color. |

```console
$ cat app.log
2026-09-27T09:00:01Z INFO GET /v2/users from 10.0.0.5 took 120ms
2026-09-27T09:00:02Z WARN retrying the primary after 3 failures
2026-09-27T09:00:03Z INFO GET /v2/orders from 10.0.0.7 took 1450ms
2026-09-27T09:00:04Z ERROR payment for bob@x.com failed: card 4111 1111 1111 1111 declined
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan -v '"INFO"' app.log
2026-09-27T09:00:02Z WARN retrying the primary after 3 failures
2026-09-27T09:00:04Z ERROR payment for bob@x.com failed: card 4111 1111 1111 1111 declined

$ trex scan -m 1 '\I' app.log
[45..53] "10.0.0.5"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::LineIndex;
use trex::report::{Context, grep_lines};

let log = b"2026-09-27T09:00:01Z INFO GET /v2/users from 10.0.0.5 took 120ms
2026-09-27T09:00:02Z WARN retrying the primary after 3 failures
2026-09-27T09:00:03Z INFO GET /v2/orders from 10.0.0.7 took 1450ms
2026-09-27T09:00:04Z ERROR payment for bob@x.com failed: card 4111 1111 1111 1111 declined
";
let select = |pattern: &str, invert: bool, max_count: Option<usize>| -> Vec<usize> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    let matches = trex::captures(&pattern, log, &trex::scan(&pattern, log));
    let context = Context { before: 0, after: 0, record: None, entries: None };
    let lines = grep_lines(log, &matches, &LineIndex::new(log), &context, invert, max_count).expect("lines");
    lines.iter().map(|line| line.line + 1).collect()
};
assert_eq!(select(r#""INFO""#, true, None), [2, 4]);
assert_eq!(select(r"\I", false, Some(1)), [1]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> info = trex.Pattern('"INFO"')
>>> [line.number for line in info.grep(path="app.log", invert=True)]
[2, 4]
>>> address = trex.Pattern(r"\I")
>>> [m.text for line in address.grep(path="app.log", max_count=1) for m in line.matches]
['10.0.0.5']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"INFO"' -Path ./app.log -NotMatch | Select-Object LineNumber

LineNumber
----------
         2
         4

PS> Select-TrexMatch '\I' -Path ./app.log -MaxCount 1 -Raw
10.0.0.5
```
{{< /tab >}}
{{< /tabs >}}

In Rust, `trex::report::grep_lines` selects lines. Its fifth argument is `-v`, and its sixth argument is `-m`.

## Several patterns

`-e PATTERN` gives a pattern and can be repeated. `-f FILE` reads one pattern from each line of a file. TREX prints the
matches of all these patterns. In the other languages, write them as one pattern with `|` between them:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan -e '\E' -e '\{card}' app.log
[235..244] "bob@x.com"
[258..277] "4111 1111 1111 1111"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"payment for bob@x.com failed: card 4111 1111 1111 1111 declined";
let pattern = trex::parse(r"\E | \{card}").expect("valid pattern");
let found: Vec<&[u8]> = trex::scan(&pattern, log).iter().map(|s| &log[s.range()]).collect();
assert_eq!(found, [&b"bob@x.com"[..], b"4111 1111 1111 1111"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r"\E | \{card}").scan(open("app.log").read())]
['bob@x.com', '4111 1111 1111 1111']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\E | \{card}' -Path ./app.log -Raw
bob@x.com
4111 1111 1111 1111
```
{{< /tab >}}
{{< /tabs >}}

A [pattern set](../pattern-sets/) also prints which pattern found each match.

## Count

| Command line | PowerShell | Counts |
|---|---|---|
| `--count` | `-Count` | The lines with a match. |
| `--count-matches` | `-CountMatches` | The matches. |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\N' app.log --count
1

$ trex scan '\N' app.log --count-matches
1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"sizes 12 and 40\nnone here\nsize 7\n";
let pattern = trex::parse(r"\N").expect("valid pattern");
let found = trex::scan(&pattern, log);
assert_eq!(found.len(), 3);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> number = trex.Pattern(r"\N")
>>> len(list(number.grep(path="app.log")))
1
>>> len(number.scan(open("app.log").read()))
1
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Select-TrexMatch '\N' -Path ./app.log -Count).Count
1

PS> (Select-TrexMatch '\N' -Path ./app.log -CountMatches).Count
1
```
{{< /tab >}}
{{< /tabs >}}

With several files, each file has its own count, and a file without a match is left out. With `--record`,
`--record-start` or `--record-span`, `--count` counts records in place of lines.

## Test whether there is a match

| Where | How |
|---|---|
| The default command, `trex grep` | The exit status is `0` with a match, and `1` without one. |
| `trex scan` | `--require-match` makes the exit status `1` when nothing matches. |
| Rust | `trex::is_match(&pattern, text)` |
| Python | `pattern.is_match(text)` |
| PowerShell | `Test-TrexMatch`, or `Select-TrexMatch -RequireMatch`, which writes an error when nothing matches. |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{uuid}' app.log --require-match
no match
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let pattern = trex::parse(r"\{uuid}").expect("valid pattern");
assert!(!trex::is_match(&pattern, b"no identifiers here"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r"\{uuid}").is_match(open("app.log").read())
False
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Test-TrexMatch '\{uuid}' -Path ./app.log
False
```
{{< /tab >}}
{{< /tabs >}}

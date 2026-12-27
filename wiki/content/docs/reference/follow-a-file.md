---
title: Follow a growing file
linkTitle: Follow a growing file
weight: 32
---

With `--follow`, a command does not stop at the end of the file. It waits, and reads each line that a program adds to the file.
[Search a live stream](../../how-to/search-files/search-a-live-stream/) is the guide with worked examples.

This log is still growing:

```console
$ cat app.log
09:14:02 10.0.0.5 GET /orders took 120ms
09:14:05 10.0.0.7 GET /orders took 2400ms
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tail 1 -f app.log | head -1
09:14:05 10.0.0.7 GET /orders took 2400ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
use std::io::Write;
use trex::follow::{Followed, Follower};

let folder = std::env::temp_dir().join(format!("trex-follow-{}", std::process::id()));
std::fs::create_dir_all(&folder).expect("the folder is made");
let log = folder.join("app.log");
std::fs::write(&log, "09:14:02 10.0.0.5 GET /orders took 120ms
09:14:05 10.0.0.7 GET /orders took 2400ms
").expect("the file is written");
let end = std::fs::metadata(&log).expect("a file").len() as usize;
let mut follower = Follower::new(&[(log.clone(), end)]).expect("a followed file");

let line = b"09:14:09 10.0.0.5 GET /cart took 95ms\n";
std::fs::OpenOptions::new().append(true).open(&log).expect("the file opens").write_all(line).expect("a line is added");
let (file, change) = follower.wait().expect("a change");
assert_eq!((file, change), (0, Followed::Appended { bytes: line.to_vec(), at: end }));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> lines = trex.follow_lines("app.log", tail=1)
>>> next(lines).text
'09:14:05 10.0.0.7 GET /orders took 2400ms'
>>> with open("app.log", "a") as log:
...     _ = log.write("09:14:09 10.0.0.5 GET /cart took 95ms\n")
>>> next(lines).text
'09:14:09 10.0.0.5 GET /cart took 95ms'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexLine -Path ./app.log -Tail 1 -Follow | Select-Object -First 1).Text
09:14:05 10.0.0.7 GET /orders took 2400ms
```
{{< /tab >}}
{{< /tabs >}}

The command runs until you press Ctrl+C. In these examples, `head -1` and `Select-Object -First 1` end it after one line.

## What can follow a file

| Result for each new line | Command line | Python | PowerShell |
|---|---|---|---|
| The line | `trex tail 0 -f FILE` | `trex.follow_lines(FILE, tail=0)` | `Get-TrexLine -Tail 0 -Follow` |
| The matches | `trex scan PATTERN FILE --follow` | `trex.follow(PATTERN, FILE)` | `Select-TrexMatch -Follow` |
| The findings of rules | `trex scan --rules RULES FILE --follow` | `Library.follow(FILE)` | `Invoke-TrexRule -Follow` |
| The line with changes | `trex rewrite PATTERN TEMPLATE FILE --follow` | `trex.follow_rewrite(PATTERN, TEMPLATE, FILE)` | `Edit-TrexText -Follow` |
| The line with masks | `trex redact PATTERN FILE --follow` | `trex.follow_redact(PATTERN, FILE)` | `Protect-TrexText -Follow` |

In Rust, `trex::follow::Follower` returns the new bytes of each file. Give them to a [stream scanner](../tools/streams/), or to
`trex::EditStream` for changes.

This example masks the addresses in each new line:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '\I' app.log --tail 1 --follow | head -1
09:14:05 ******** GET /orders took 2400ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::Edit;

let address = trex::parse(r"\I").expect("valid pattern");
let mut lines = trex::EditStream::new(trex::StreamScanner::new(address), 0, 0);
let mut mask = |_text: &[u8], _start: usize, found: &[trex::Span]| -> Result<Vec<Edit>, String> {
    let stars = |s: &trex::Span| Edit { start: s.range().start, end: s.range().end, replacement: vec![b'*'; s.range().len()] };
    Ok(found.iter().map(stars).collect())
};
let added = b"09:14:05 10.0.0.7 GET /orders took 2400ms\n"; // the bytes that the follower returns
let masked = lines.push(added, None, &mut mask).expect("masked bytes");
assert_eq!(String::from_utf8_lossy(&masked), "09:14:05 ******** GET /orders took 2400ms\n");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> lines = trex.follow_redact(r"\I", "app.log", tail=1)
>>> next(lines)
'09:14:09 ******** GET /cart took 95ms'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Protect-TrexText '\I' -Path ./app.log -Tail 1 -Follow | Select-Object -First 1
09:14:05 ******** GET /orders took 2400ms
```
{{< /tab >}}
{{< /tabs >}}

## Where it starts

| Option | Effect |
|---|---|
| None | The command first reads the whole file. |
| `--tail 0` | It leaves out the lines that are already in the file. |
| `--tail 10` | It starts with the last ten lines. |
| `--lines 100..` | It starts with line 100. |

`trex.follow` in Python is different: it starts at the end of the file. `from_end=False` first reads the whole file.

A command can follow several files. For a folder, it follows the files that are in the folder when the command starts.

## When a match appears

A match appears when no later line can change it. A pattern with a fixed number of tokens gives its matches at the end of the
line. A pattern with a repetition can wait for the next lines. [Streams](../tools/streams/#when-a-match-appears) lists the
patterns that wait.

With `--json`, each match is one JSON object on its own line.

## When the file is cut or replaced

Some servers start a new log file each night under the same name. TREX then continues with the new file:

| Event | Effect |
|---|---|
| The file becomes shorter | TREX reads the file again from its start. |
| The file is deleted or gets another name | TREX waits for a new file with the old name, and reads it from its start. |

The command prints a message for each of these events, such as `trex: app.log: truncated; printing it from its start`. The
message goes to the standard error output. In Python and PowerShell it is a warning.

## Stop after a number of matches

`-m 10` ends the command after ten matches in each file. When the file is replaced, the count starts again at zero. With
`--keep-count` it does not.

## Options that need the end of the file

A followed file has no end, so these options are an error together with `--follow`:

| Option | Reason |
|---|---|
| `--count`, `--count-matches`, `-l`, `-L`, `--stats` | The result is complete only at the end of the file. |
| `-v`, `--passthru`, `-A`, `-B`, `-C`, `--explain` | The result needs the text around a match. |
| `--any`, `--all`, `--none`, `--at-least` | The result needs the whole record. |
| `--gpu`, `--chunk-size` | A followed file is searched on the CPU, one line after the other. |

`trex top`, `trex head` and a range with a last line, such as `trex lines 1..5`, cannot follow a file either.

## Patterns that need the whole file

Some patterns compare a match with the rest of the file. With `--follow` they are an error, and the message names the part
of the pattern:

| Part of the pattern | Examples |
|---|---|
| A supertoken, or a pair of brackets | `\{assign}`, `\B(\N)` |
| A condition on the text around the match | `~<("disk")`, `~(\N)`, `~"text"` |
| A comparison with the other values of the file | `@novel`, `@shape:rare`, `\N{>+1}` |

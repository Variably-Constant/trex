---
title: Search a live stream
linkTitle: Search a live stream
weight: 4
aliases:
  - /docs/how-to/scan-input-in-pieces/
---

A server adds lines to its log, and each slow request has to appear on your screen when it happens.
This guide follows a file while it grows, reads the output of another program, and searches data that
a program receives in pieces.

## A log that is still growing

```console
$ cat app.log
09:14:02 GET /orders took 120ms
09:14:05 GET /orders took 2400ms
09:14:09 GET /cart took 95ms
```

## A normal search ends too early

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\R{>1s}' app.log
09:14:05 GET /orders took 2400ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "09:14:02 GET /orders took 120ms
09:14:05 GET /orders took 2400ms
09:14:09 GET /cart took 95ms
";
let slow = trex::parse(r"\R{>1s}").expect("valid pattern");
let found: Vec<&str> = trex::scan(&slow, log.as_bytes()).iter().map(|s| &log[s.range()]).collect();
assert_eq!(found, ["2400ms"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for line in trex.Pattern(r"\R{>1s}").grep(path="app.log"):
...     print(line.text)
09:14:05 GET /orders took 2400ms
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./app.log | Where-Object { Test-TrexMatch '\R{>1s}' $_ }
09:14:05 GET /orders took 2400ms
```
{{< /tab >}}
{{< /tabs >}}

`\R{>1s}` matches a duration over one second. The command prints the slow request that is in the file
and ends. A slow request that comes later is never printed.

## Follow the file

`--follow` keeps the search running. It searches each new line when the server writes it:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\T \W \L \W \R{>1s}' app.log --follow --format '${0}' | head -1
09:14:05 GET /orders took 2400ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
use std::io::Write;
use trex::follow::{Followed, Follower};

let folder = std::env::temp_dir().join(format!("trex-stream-{}", std::process::id()));
std::fs::create_dir_all(&folder).expect("the folder is made");
let log = folder.join("app.log");
std::fs::write(&log, "09:14:09 GET /cart took 95ms\n").expect("the file is written");

let slow = trex::parse(r"\R{>1s}").expect("valid pattern");
let end = std::fs::metadata(&log).expect("a file").len() as usize;
let mut follower = Follower::new(&[(log.clone(), end)]).expect("a followed file");
let line = b"09:14:11 GET /cart took 1700ms\n";
std::fs::OpenOptions::new().append(true).open(&log).expect("the file opens").write_all(line).expect("a line is added");

let (_file, change) = follower.wait().expect("a change");
let Followed::Appended { bytes, .. } = change else { panic!("expected new lines") };
assert_eq!(trex::scan(&slow, &bytes).len(), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> slow = trex.follow(r"\T \W \L \W \R{>1s}", "app.log", from_end=False)
>>> next(slow).text
'09:14:05 GET /orders took 2400ms'
>>> with open("app.log", "a") as log:
...     _ = log.write("09:14:11 GET /cart took 1700ms\n")
>>> next(slow).text
'09:14:11 GET /cart took 1700ms'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Select-TrexMatch '\T \W \L \W \R{>1s}' -Path ./app.log -Follow | Select-Object -First 1).Text
09:14:05 GET /orders took 2400ms
```
{{< /tab >}}
{{< /tabs >}}

The command runs until you press Ctrl+C. In the examples `head -1` and `Select-Object -First 1` end it
after the first match.

| Part | What it does here |
|---|---|
| `\T \W \L \W` | Matches the start of the line: a time, a word, a path and a word. |
| `\R{>1s}` | Matches a duration over one second. |
| `--follow` | Waits for new lines at the end of the file and searches them. |
| `--format '${0}'` | Prints the text of the match and nothing else. |

Two more options are useful here. `--tail 0` leaves out the lines that are already in the file.
`--json` prints each match as one JSON object on its own line, for another program to read.

Some servers start a new log file each night under the same name. TREX continues with the new file.

### Why the pattern has a fixed number of parts

TREX prints a match when no later line can change it. The pattern above has five parts and no
repetition, so its match is complete at the end of the line.

`\T [^\T]*? \R{>1s}` matches the same text, with any number of tokens between the time and the
duration. That repetition can continue on the next line, so TREX waits for later lines before it
prints the match. In a log with few lines, the match then appears late.

## Read the output of another program

Many tools print a live log themselves. Send their output to `trex scan`:

```sh
kubectl logs -f web | trex scan '\R{>1s}'
```

Each match is printed when its line is complete. A PowerShell cmdlet reads the output of another program in the same
way. Your own program reads its standard input line by line: `sys.stdin` in Python, `std::io::stdin()` in Rust. These
examples have two lines of text in its place:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ printf '09:14:02 GET /orders took 120ms\n09:14:05 GET /orders took 2400ms\n' | trex scan '\R{>1s}' --format 'line ${line}: ${0}'
line 2: 2400ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use std::io::BufRead;

let input = std::io::Cursor::new("09:14:02 GET /orders took 120ms\n09:14:05 GET /orders took 2400ms\n");
let slow = trex::parse(r"\R{>1s}").expect("valid pattern");
let mut found = Vec::new();
for (number, line) in (1..).zip(input.lines()) {
    let line = line.expect("a line");
    for m in trex::scan(&slow, line.as_bytes()) {
        found.push(format!("line {number}: {}", &line[m.range()]));
    }
}
assert_eq!(found, ["line 2: 2400ms"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import io
>>> piped = io.StringIO("09:14:02 GET /orders took 120ms\n09:14:05 GET /orders took 2400ms\n")
>>> for number, line in enumerate(piped, start=1):
...     for m in trex.Pattern(r"\R{>1s}").scan(line):
...         print(f"line {number}: {m.text}")
line 2: 2400ms
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> '09:14:02 GET /orders took 120ms', '09:14:05 GET /orders took 2400ms' | Select-TrexMatch '\R{>1s}' -Format 'line ${line}: ${0}'
line 2: 2400ms
```
{{< /tab >}}
{{< /tabs >}}

Use `trex scan` and not the default command after a pipe that stays open. The default command prints
its lines when the input ends.

## Search pieces inside your own program

A network connection delivers data in pieces, and a piece can end in the middle of a value. Here the
duration `2400ms` is cut in two, and a search of each piece finds nothing:

{{< tabs >}}
{{< tab name="Rust" >}}
```rust
let pieces: [&[u8]; 2] = [b"09:14:05 GET /orders took 24", b"00ms\n09:14:09 GET /cart took 95ms\n"];
let pattern = trex::parse(r"\R{>1s}").expect("valid pattern");
assert!(pieces.iter().all(|piece| trex::scan(&pattern, piece).is_empty()));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> pieces = [b"09:14:05 GET /orders took 24", b"00ms\n09:14:09 GET /cart took 95ms\n"]
>>> pattern = trex.Pattern(r"\R{>1s}")
>>> [pattern.scan(piece) for piece in pieces]
[[], []]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $pieces = '09:14:05 GET /orders took 24', "00ms`n09:14:09 GET /cart took 95ms`n"
PS> foreach ($piece in $pieces) { Test-TrexMatch '\R{>1s}' $piece }
False
False
```
{{< /tab >}}
{{< /tabs >}}

A stream scanner keeps the unfinished end of each piece and joins it to the next one:

{{< tabs >}}
{{< tab name="Rust" >}}
```rust
let mut scanner = trex::StreamScanner::new(trex::parse(r"\R{>1s}").expect("valid pattern"));
scanner.push(b"09:14:05 GET /orders took 24");
assert!(scanner.drain_committed().is_empty());
scanner.push(b"00ms\n09:14:09 GET /cart took 95ms\n");
let found = scanner.drain_committed();
assert_eq!((found.len(), found[0].range()), (1, 26..32));
assert!(scanner.finish().is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> scanner = trex.StreamScanner(pattern)
>>> [scanner.push(piece) for piece in pieces]
[[], [(26, 32)]]
>>> scanner.finish()
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $scanner = New-TrexStreamScanner '\R{>1s}'
PS> $scanner.Push($pieces[0]).Count
0

PS> $scanner.Push($pieces[1]).Text
2400ms

PS> $scanner.Finish().Count
0
```
{{< /tab >}}
{{< /tabs >}}

The second piece completes the line, so the match comes back from the second `push`. Its place, 26 to
32, is counted from the start of the stream.

## A second example: stop an upload with a card number in it

An upload arrives in pieces, and it must be refused if it contains a payment card. `\{card}` matches a
card number. The number is cut in two, and the scanner finds it as soon as the second piece arrives:

{{< tabs >}}
{{< tab name="Rust" >}}
```rust
let mut upload = trex::StreamScanner::new(trex::parse(r"\{card}").expect("valid pattern"));
let mut pieces_read = 0;
for piece in [&b"name,card\nann,4111 1111 "[..], b"1111 1111\nbob,none\n", b"cat,none\n"] {
    pieces_read += 1;
    upload.push(piece);
    if !upload.drain_committed().is_empty() {
        break;
    }
}
assert_eq!(pieces_read, 2);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> upload = trex.StreamScanner(trex.Pattern(r"\{card}"))
>>> for piece in [b"name,card\nann,4111 1111 ", b"1111 1111\nbob,none\n", b"cat,none\n"]:
...     if upload.push(piece):
...         print("refused")
...         break
refused
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $upload = New-TrexStreamScanner '\{card}'
PS> foreach ($piece in "name,card`nann,4111 1111 ", "1111 1111`nbob,none`n", "cat,none`n") {
>>     if ($upload.Push($piece)) { 'refused'; break }
>> }
refused
```
{{< /tab >}}
{{< /tabs >}}

The program can stop there, without reading the rest of the upload.

## Common mistakes

### The last match is missing

`push` returns only matches on complete lines. The last line often has no line end, so its matches
come from `finish`. Call it once, after the last piece.

### An option is refused together with `--follow`

A count, or a list of the lines that do not match, is complete only at the end of the input. A
followed file has no end, so the command stops with an error:

```console
$ trex scan '\R{>1s}' app.log --follow --count
trex scan: a followed file never ends, so --follow takes no report that is written once the input ends or reads around a match: --count, --count-matches, -l, -L, --stats, -v, --passthru, context lines, a record query, --explain or a template naming an axis
```

## Next steps

- [Search part of a file](../search-part-of-a-file/) for the last lines of a log that is complete.
- [Mask private data](../../work-with-logs/mask-private-data/) to hide values in a log while it grows.
- [Follow a growing file](../../../reference/follow-a-file/) for every command that can follow a file.

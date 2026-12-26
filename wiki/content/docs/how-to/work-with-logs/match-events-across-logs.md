---
title: Match events across logs
linkTitle: Match events across logs
weight: 5
aliases:
  - /docs/how-to/join-inputs-in-time/
---

An order fails in one log, and the reason is in the log of another program. Often the two logs have no
common number, and only the time connects them. This guide finds the lines of one log that are close in
time to an event in another log.

## The logs

Three orders failed in this shop:

```console
$ cat app.log
2026-03-02T08:00:01Z order 41 saved
2026-03-02T08:00:05Z order 42 failed
2026-03-02T08:00:09Z order 43 saved
2026-03-02T08:01:12Z order 44 failed
2026-03-02T08:02:17Z order 45 failed
2026-03-02T08:02:30Z order 46 saved
```

The database had two deadlocks, in which two tasks blocked each other:

```console
$ cat db.log
2026-03-02T08:00:04Z deadlock on orders
2026-03-02T08:01:40Z cleanup finished
2026-03-02T08:02:16Z deadlock on stock
```

## A search in both logs does not connect the events

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex 'failed|deadlock' app.log db.log
app.log:2026-03-02T08:00:05Z order 42 failed
app.log:2026-03-02T08:01:12Z order 44 failed
app.log:2026-03-02T08:02:17Z order 45 failed
db.log:2026-03-02T08:00:04Z deadlock on orders
db.log:2026-03-02T08:02:16Z deadlock on stock
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let app = "2026-03-02T08:00:01Z order 41 saved
2026-03-02T08:00:05Z order 42 failed
2026-03-02T08:00:09Z order 43 saved
2026-03-02T08:01:12Z order 44 failed
2026-03-02T08:02:17Z order 45 failed
2026-03-02T08:02:30Z order 46 saved
";
let database = "2026-03-02T08:00:04Z deadlock on orders
2026-03-02T08:01:40Z cleanup finished
2026-03-02T08:02:16Z deadlock on stock
";
let events = trex::parse_bytes("failed|deadlock").expect("valid pattern");
let found: Vec<&str> = app.lines().chain(database.lines()).filter(|line| trex::is_match(&events, line.as_bytes())).collect();
assert_eq!(found.len(), 5);
assert_eq!(found[0], "2026-03-02T08:00:05Z order 42 failed");
assert_eq!(found[3], "2026-03-02T08:00:04Z deadlock on orders");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> events = trex.Pattern("failed|deadlock")
>>> for name in ["app.log", "db.log"]:
...     for line in events.grep(open(name).read()):
...         print(name, line.text)
app.log 2026-03-02T08:00:05Z order 42 failed
app.log 2026-03-02T08:01:12Z order 44 failed
app.log 2026-03-02T08:02:17Z order 45 failed
db.log 2026-03-02T08:00:04Z deadlock on orders
db.log 2026-03-02T08:02:16Z deadlock on stock
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./app.log, ./db.log | Where-Object { Test-TrexMatch 'failed|deadlock' $_ }
2026-03-02T08:00:05Z order 42 failed
2026-03-02T08:01:12Z order 44 failed
2026-03-02T08:02:17Z order 45 failed
2026-03-02T08:00:04Z deadlock on orders
2026-03-02T08:02:16Z deadlock on stock
```
{{< /tab >}}
{{< /tabs >}}

The result has the events of both logs, and you must compare the times yourself.

## Find the failures near a deadlock

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '~within{2s}(@db.log: "deadlock") "order" \N "failed"' app.log
2026-03-02T08:00:05Z order 42 failed
2026-03-02T08:02:17Z order 45 failed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let database: &[u8] = b"2026-03-02T08:00:04Z deadlock on orders
2026-03-02T08:01:40Z cleanup finished
2026-03-02T08:02:16Z deadlock on stock
";
let app = "2026-03-02T08:00:01Z order 41 saved
2026-03-02T08:00:05Z order 42 failed
2026-03-02T08:00:09Z order 43 saved
2026-03-02T08:01:12Z order 44 failed
2026-03-02T08:02:17Z order 45 failed
2026-03-02T08:02:30Z order 46 saved
";
let near = trex::parser::parse_with_inputs(
    r#"~within{2s}(@db.log: "deadlock") "order" \N "failed""#,
    &trex::ShapeSet::new(),
    &[("db.log", database)],
)
.expect("valid pattern");
let found: Vec<&str> = trex::scan(&near, app.as_bytes()).iter().map(|s| &app[s.range()]).collect();
assert_eq!(found, ["order 42 failed", "order 45 failed"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> near = trex.Pattern(r'~within{2s}(@db.log: "deadlock") "order" \N "failed"')
>>> for line in near.grep(path="app.log"):
...     print(line.text)
2026-03-02T08:00:05Z order 42 failed
2026-03-02T08:02:17Z order 45 failed
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '~within{2s}(@db.log: "deadlock") "order" \N "failed"' -Path ./app.log | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         2 order 42 failed
         5 order 45 failed
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `@db.log` | Names the other log. |
| `"deadlock"` | Is the pattern for the event in that log. |
| `~within{2s}(...)` | Allows a match only when the two events are at most two seconds apart. |
| `"order" \N "failed"` | Finds the failed orders in `app.log`. |

TREX reads the time of each line in both logs, and compares each failure with the deadlocks:

| Failed order | Nearest deadlock | Between them | Result |
|---|---|---|---|
| 42 at 08:00:05 | 08:00:04 | 1 second | Printed |
| 44 at 08:01:12 | 08:02:16 | 64 seconds | Not printed |
| 45 at 08:02:17 | 08:02:16 | 1 second | Printed |

### Find the failures with another cause

`!` before the condition reverses it. This search finds the failures without a deadlock near them:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '!~within{2s}(@db.log: "deadlock") "order" \N "failed"' app.log
2026-03-02T08:01:12Z order 44 failed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let database: &[u8] = b"2026-03-02T08:00:04Z deadlock on orders
2026-03-02T08:01:40Z cleanup finished
2026-03-02T08:02:16Z deadlock on stock
";
let app = "2026-03-02T08:00:01Z order 41 saved
2026-03-02T08:00:05Z order 42 failed
2026-03-02T08:00:09Z order 43 saved
2026-03-02T08:01:12Z order 44 failed
2026-03-02T08:02:17Z order 45 failed
2026-03-02T08:02:30Z order 46 saved
";
let alone = trex::parser::parse_with_inputs(
    r#"!~within{2s}(@db.log: "deadlock") "order" \N "failed""#,
    &trex::ShapeSet::new(),
    &[("db.log", database)],
)
.expect("valid pattern");
let found: Vec<&str> = trex::scan(&alone, app.as_bytes()).iter().map(|s| &app[s.range()]).collect();
assert_eq!(found, ["order 44 failed"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> alone = trex.Pattern(r'!~within{2s}(@db.log: "deadlock") "order" \N "failed"')
>>> [line.text for line in alone.grep(path="app.log")]
['2026-03-02T08:01:12Z order 44 failed']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '!~within{2s}(@db.log: "deadlock") "order" \N "failed"' -Path ./app.log | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         4 order 44 failed
```
{{< /tab >}}
{{< /tabs >}}

## Choose the condition

| Condition | The line in the first log is |
|---|---|
| `~within{2s}` | At most two seconds before or after the event. |
| `~after{2s}` | After the event, by at most two seconds. |
| `~before{2s}` | Before the event, by at most two seconds. |
| `~after` | After the event, by any time. |

Use `~after` when the event is the cause, and `~before` when it is the effect.

Start with the time that your program needs to report an error, often one to five seconds. With a longer
time, the result has more lines that are near the event only by chance.

## Logs with different time zones

This database writes its local time, which is two hours ahead of UTC. It has no zone in its times:

```console
$ cat local.log
2026-03-02 10:00:04 deadlock on orders
2026-03-02 10:01:40 cleanup finished
2026-03-02 10:02:16 deadlock on stock
```

TREX uses a time without a zone as UTC, and the events are then two hours apart. Write the zone after the
name of the log:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '~within{2s}(@local.log{zone=+02:00}: "deadlock") "order" \N "failed"' app.log
2026-03-02T08:00:05Z order 42 failed
2026-03-02T08:02:17Z order 45 failed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let database: &[u8] = b"2026-03-02 10:00:04 deadlock on orders
2026-03-02 10:01:40 cleanup finished
2026-03-02 10:02:16 deadlock on stock
";
let app = "2026-03-02T08:00:01Z order 41 saved
2026-03-02T08:00:05Z order 42 failed
2026-03-02T08:00:09Z order 43 saved
2026-03-02T08:01:12Z order 44 failed
2026-03-02T08:02:17Z order 45 failed
2026-03-02T08:02:30Z order 46 saved
";
let near = trex::parser::parse_with_inputs(
    r#"~within{2s}(@local.log{zone=+02:00}: "deadlock") "order" \N "failed""#,
    &trex::ShapeSet::new(),
    &[("local.log", database)],
)
.expect("valid pattern");
let found: Vec<&str> = trex::scan(&near, app.as_bytes()).iter().map(|s| &app[s.range()]).collect();
assert_eq!(found, ["order 42 failed", "order 45 failed"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> near = trex.Pattern(r'~within{2s}(@local.log{zone=+02:00}: "deadlock") "order" \N "failed"')
>>> for line in near.grep(path="app.log"):
...     print(line.text)
2026-03-02T08:00:05Z order 42 failed
2026-03-02T08:02:17Z order 45 failed
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $near = '~within{2s}(@local.log{zone=+02:00}: "deadlock") "order" \N "failed"'
PS> Select-TrexMatch $near -Path ./app.log | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         2 order 42 failed
         5 order 45 failed
```
{{< /tab >}}
{{< /tabs >}}

`{offset=-30s}` makes the times of the other log 30 seconds earlier, and `{offset=30s}` makes them later.
Use it when the clock of one computer is wrong.

## A second example: captions and sound

The other input can also be a sound file. These are the captions of a talk, with the time when each one is
shown:

```console
$ cat talk.vtt
WEBVTT

00:00:00.100 --> 00:00:00.400
hello there

00:00:00.600 --> 00:00:01.000
[pause]

00:00:01.200 --> 00:00:01.500
goodbye now
```

This search finds the words that are shown while the sound in `talk.wav` is silent:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '~during(@talk.wav: @super:silence \{sample}) \W' talk.vtt -H
talk.vtt:7:2: "pause"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let sound = std::fs::read("tests/documented/talk.wav").expect("the sound is read");
let captions = "WEBVTT

00:00:00.100 --> 00:00:00.400
hello there

00:00:00.600 --> 00:00:01.000
[pause]

00:00:01.200 --> 00:00:01.500
goodbye now
";
let silent = trex::parser::parse_with_inputs(
    r"~during(@talk.wav: @super:silence \{sample}) \W",
    &trex::ShapeSet::new(),
    &[("talk.wav", &sound)],
)
.expect("valid pattern");
let found: Vec<&str> = trex::scan(&silent, captions.as_bytes()).iter().map(|s| &captions[s.range()]).collect();
assert_eq!(found, ["pause"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> silent = trex.Pattern(r"~during(@talk.wav: @super:silence \{sample}) \W")
>>> [m.text for m in silent.scan(open("talk.vtt").read())]
['pause']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '~during(@talk.wav: @super:silence \{sample}) \W' -Path ./talk.vtt -Raw
pause
```
{{< /tab >}}
{{< /tabs >}}

`~during` is true while the other event lasts. `@super:silence \{sample}` is the silent part of the sound.

## Common mistakes

### Nothing is found

The most frequent reason is the time zone. Compare the first times in both logs. If they are whole hours
apart, add `{zone=...}` to the other log.

### `cannot read the stream db.log`

TREX looks for the other log in the current folder. Write the path after `@`: `@logs/db.log`. A path with
a space needs double quotes: `@"old logs/db.log"`.

## Next steps

- [Find repeated or new values](../../find-what-looks-wrong/find-repeated-or-new-values/) connects two logs that have the same number or name in them.
- [Find rare lines and out-of-order times](../find-rare-lines-and-out-of-order-times/) finds a clock that goes back.
- [Events in another file](../../../reference/pattern-syntax/events-in-another-file/) in the reference lists all time
  relations.

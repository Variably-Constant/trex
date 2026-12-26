---
title: Find rare lines and out-of-order times
linkTitle: Find rare lines and out-of-order times
weight: 4
aliases:
  - /docs/how-to/find-rare-lines-and-out-of-order-times/
---

The cause of a problem is often one unusual line, or a time when the log stops. You do not know which
words to search for. This guide finds such places by the form of the lines and by their times.

## The log

The form of line 5 is different from all other lines. After it the log stops for 47 minutes, and at line 8
the clock goes back:

```console
$ cat server.log
2026-03-02T10:00:00Z GET /cart 200 12ms
2026-03-02T10:00:04Z GET /shop 200 9ms
2026-03-02T10:00:09Z POST /cart 200 40ms
2026-03-02T10:00:12Z GET /help 200 8ms
kernel: disk failure on /dev/sda
2026-03-02T10:47:30Z GET /cart 200 11ms
2026-03-02T10:47:35Z GET /shop 200 10ms
2026-03-02T09:51:02Z GET /cart 200 13ms
2026-03-02T09:51:08Z POST /cart 200 38ms
```

In a log with thousands of lines, you cannot see this by reading.

## Find the rare lines

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '^ @shape:rare .*? $ .' server.log -H
server.log:5:1: "kernel: disk failure on /dev/sda"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02T10:00:00Z GET /cart 200 12ms
2026-03-02T10:00:04Z GET /shop 200 9ms
2026-03-02T10:00:09Z POST /cart 200 40ms
2026-03-02T10:00:12Z GET /help 200 8ms
kernel: disk failure on /dev/sda
2026-03-02T10:47:30Z GET /cart 200 11ms
2026-03-02T10:47:35Z GET /shop 200 10ms
2026-03-02T09:51:02Z GET /cart 200 13ms
2026-03-02T09:51:08Z POST /cart 200 38ms
";
let rare = trex::parse(r"^ @shape:rare .*? $ .").expect("valid pattern");
let lines: Vec<&str> = trex::scan(&rare, log.as_bytes()).iter().map(|s| &log[s.range()]).collect();
assert_eq!(lines, ["kernel: disk failure on /dev/sda"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = open("server.log").read()
>>> rare = trex.Pattern(r"^ @shape:rare .*? $ .", tokens=True)
>>> [m.text for m in rare.scan(log)]
['kernel: disk failure on /dev/sda']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $rare = New-TrexPattern '^ @shape:rare .*? $ .' -Tokens
PS> Select-TrexMatch $rare -Path ./server.log | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         5 kernel: disk failure on /dev/sda
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `^` | Is the start of a line. |
| `@shape:rare` | Allows only a line with a rare form. |
| `.*?` | Is the text of the line. |
| `$ .` | Is the last token of the line. |

In Python and PowerShell, `tokens=True` and `-Tokens` make this a TREX pattern. Without them TREX reads it
as a regular expression, because `^` and `$` are signs of one.

### When a line is rare

TREX groups the lines by their form, as [`trex templates`](../summarize-a-log/) does. This log has two
forms:

| Form | Lines |
|---|---|
| `<timestamp> <word> <path> 200 <duration>` | 8 |
| `kernel: disk failure on /dev/sda` | 1 |

Nine lines in two forms are 4.5 lines for each form on average. A line is rare when its form has fewer
lines than this average.

### Choose the limit

| Pattern | A form is rare when it has |
|---|---|
| `@shape:rare` | Fewer lines than the average form. |
| `@shape:rare<5` | Fewer than five lines. |
| `@shape:rare<1%` | Less than 1% of all lines. |

Start with `@shape:rare`. If it prints too many lines, use a small number such as `@shape:rare<5`.

## Check the times

The clock report compares each time in the log with the time before it:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex clock server.log
trex clock: 353 bytes, dated timestamps: 8, timestamps with no date: 0
  from each timestamp to the next: forward 6, same time 0, back 1
  steps forward: average 476833.333 ms, variation 2.214, longest 2838000.000 ms, ending at line 6
  largest step back: 3393000.000 ms, back to line 8
  earliest to latest timestamp: 3393.000 s, 0.002 timestamps a second
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::event_time::EventTimes;
use trex::typed::Clock;

let log = b"2026-03-02T10:00:00Z GET /cart 200 12ms
2026-03-02T10:00:04Z GET /shop 200 9ms
2026-03-02T10:00:09Z POST /cart 200 40ms
2026-03-02T10:00:12Z GET /help 200 8ms
kernel: disk failure on /dev/sda
2026-03-02T10:47:30Z GET /cart 200 11ms
2026-03-02T10:47:35Z GET /shop 200 10ms
2026-03-02T09:51:02Z GET /cart 200 13ms
2026-03-02T09:51:08Z POST /cart 200 38ms
";
let times = EventTimes::read(log, Clock::current()).expect("the times of the log");
let whole = times.whole();
assert_eq!((whole.forward, whole.back), (6, 1));
assert_eq!(whole.longest_gap.0, 2_838_000_000_000); // nanoseconds
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> whole = trex.axes.clock(log).whole
>>> whole.forward, whole.back
(6, 1)
>>> whole.longest_gap_ms, whole.longest_gap_line
(2838000.0, 6)
>>> whole.largest_back_ms, whole.largest_back_line
(3393000.0, 8)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexClock -Path ./server.log).Whole | Format-List Forward, Back, LongestGapMs, LongestGapLine, LargestBackLine

Forward         : 6
Back            : 1
LongestGapMs    : 2838000
LongestGapLine  : 6
LargestBackLine : 8
```
{{< /tab >}}
{{< /tabs >}}

| In the report | What it means for this log |
|---|---|
| `forward 6` and `back 1` | The time went forward six times and back once. |
| `longest 2838000.000 ms, ending at line 6` | The log stopped for 47 minutes before line 6. |
| `largest step back: 3393000.000 ms, back to line 8` | At line 8, the clock went back almost 57 minutes. |

## Print the lines where the time goes back

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@order:desc \T .*? $ .' server.log -H
server.log:8:1: "2026-03-02T09:51:02Z GET /cart 200 13ms"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02T10:00:00Z GET /cart 200 12ms
2026-03-02T10:00:04Z GET /shop 200 9ms
2026-03-02T10:00:09Z POST /cart 200 40ms
2026-03-02T10:00:12Z GET /help 200 8ms
kernel: disk failure on /dev/sda
2026-03-02T10:47:30Z GET /cart 200 11ms
2026-03-02T10:47:35Z GET /shop 200 10ms
2026-03-02T09:51:02Z GET /cart 200 13ms
2026-03-02T09:51:08Z POST /cart 200 38ms
";
let back = trex::parse(r"@order:desc \T .*? $ .").expect("valid pattern");
let lines: Vec<&str> = trex::scan(&back, log.as_bytes()).iter().map(|s| &log[s.range()]).collect();
assert_eq!(lines, ["2026-03-02T09:51:02Z GET /cart 200 13ms"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r"@order:desc \T .*? $ .").scan(log)]
['2026-03-02T09:51:02Z GET /cart 200 13ms']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@order:desc \T .*? $ .' -Path ./server.log | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         8 2026-03-02T09:51:02Z GET /cart 200 13ms
```
{{< /tab >}}
{{< /tabs >}}

`@order:desc` allows only a time that is earlier than the time before it. `\T` is that time, and
`.*? $ .` is the rest of the line.

## Print the gaps

This pattern saves the two times on each side of a gap:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\T:before [^\T]*? \T{>+10m:before}:after' server.log --fields
record  lines  before                after
1       4      2026-03-02T10:00:12Z  2026-03-02T10:47:30Z
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02T10:00:00Z GET /cart 200 12ms
2026-03-02T10:00:04Z GET /shop 200 9ms
2026-03-02T10:00:09Z POST /cart 200 40ms
2026-03-02T10:00:12Z GET /help 200 8ms
kernel: disk failure on /dev/sda
2026-03-02T10:47:30Z GET /cart 200 11ms
2026-03-02T10:47:35Z GET /shop 200 10ms
2026-03-02T09:51:02Z GET /cart 200 13ms
2026-03-02T09:51:08Z POST /cart 200 38ms
";
let gap = trex::parse(r"\T:before [^\T]*? \T{>+10m:before}:after").expect("valid pattern");
let found = trex::captures(&gap, log, &trex::scan(&gap, log));
assert_eq!(found.len(), 1);
assert_eq!(found[0].group("before", log), Some(&b"2026-03-02T10:00:12Z"[..]));
assert_eq!(found[0].group("after", log), Some(&b"2026-03-02T10:47:30Z"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> gap = trex.Pattern(r"\T:before [^\T]*? \T{>+10m:before}:after")
>>> [(m["before"], m["after"]) for m in gap.scan(log)]
[('2026-03-02T10:00:12Z', '2026-03-02T10:47:30Z')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./server.log -Raw | ConvertFrom-TrexText '\T:before [^\T]*? \T{>+10m:before}:after'

before               after
------               -----
2026-03-02T10:00:12Z 2026-03-02T10:47:30Z
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `\T:before` | Saves a time under the name `before`. |
| `[^\T]*?` | Is any text without a time. |
| `\T{>+10m:before}` | Is the next time, if it is more than ten minutes after `before`. |
| `:after` | Saves this time under the name `after`. |

Choose a limit that is much longer than the usual step. Here a request arrives every few seconds, so ten
minutes without one are unusual.

## A second example: a missing backup

This backup runs every night at two o'clock. One night is missing:

```console
$ cat backup.log
2026-02-26 02:00:11 backup finished, 41GB
2026-02-27 02:00:09 backup finished, 41GB
2026-02-28 02:00:14 backup finished, 42GB
2026-03-02 02:00:10 backup finished, 42GB
2026-03-03 02:00:12 backup finished, 42GB
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\T:before [^\T]*? \T{>+25h:before}:after' backup.log --fields
record  lines  before               after
1       3      2026-02-28 02:00:14  2026-03-02 02:00:10
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-02-26 02:00:11 backup finished, 41GB
2026-02-27 02:00:09 backup finished, 41GB
2026-02-28 02:00:14 backup finished, 42GB
2026-03-02 02:00:10 backup finished, 42GB
2026-03-03 02:00:12 backup finished, 42GB
";
let gap = trex::parse(r"\T:before [^\T]*? \T{>+25h:before}:after").expect("valid pattern");
let found = trex::captures(&gap, log, &trex::scan(&gap, log));
assert_eq!(found.len(), 1);
assert_eq!(found[0].group("after", log), Some(&b"2026-03-02 02:00:10"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> gap = trex.Pattern(r"\T:before [^\T]*? \T{>+25h:before}:after")
>>> [(m["before"], m["after"]) for m in gap.scan(open("backup.log").read())]
[('2026-02-28 02:00:14', '2026-03-02 02:00:10')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./backup.log -Raw | ConvertFrom-TrexText '\T:before [^\T]*? \T{>+25h:before}:after'

before              after
------              -----
2026-02-28 02:00:14 2026-03-02 02:00:10
```
{{< /tab >}}
{{< /tabs >}}

The backup of March 1 did not run. The limit is 25 hours and not 24, because the backup starts a few
seconds earlier or later each night.

## Common mistakes

### The default command finds nothing

`@shape:rare` and `@order:desc` compare a line with the other lines. The default command reads one line at
a time, so use `trex scan`.

### The second of two gaps is missing

This log has two gaps of more than ten minutes:

```console
$ cat stops.log
2026-03-02T10:00:05Z ok
2026-03-02T10:20:05Z ok
2026-03-02T10:45:05Z ok
```

A match starts after the end of the match before it. In the first search below, the first gap uses the time in line 2,
so the second gap has no start. In the second search, `~(...)` checks the text after the first time, but does not make it
a part of the match:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\T:before [^\T]*? \T{>+10m:before}' stops.log --fields
record  lines  before
1       1      2026-03-02T10:00:05Z

$ trex scan '\T:before ~([^\T]*? \T{>+10m:before})' stops.log --fields
record  lines  before
1       1      2026-03-02T10:00:05Z
2       2      2026-03-02T10:20:05Z
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02T10:00:05Z ok
2026-03-02T10:20:05Z ok
2026-03-02T10:45:05Z ok
";
let count = |pattern: &str| trex::scan(&trex::parse(pattern).expect("valid pattern"), log).len();
assert_eq!(count(r"\T:before [^\T]*? \T{>+10m:before}"), 1);
assert_eq!(count(r"\T:before ~([^\T]*? \T{>+10m:before})"), 2);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> stops = open("stops.log").read()
>>> [m["before"] for m in trex.Pattern(r"\T:before [^\T]*? \T{>+10m:before}").scan(stops)]
['2026-03-02T10:00:05Z']
>>> [m["before"] for m in trex.Pattern(r"\T:before ~([^\T]*? \T{>+10m:before})").scan(stops)]
['2026-03-02T10:00:05Z', '2026-03-02T10:20:05Z']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Select-TrexMatch '\T:before [^\T]*? \T{>+10m:before}' -Path ./stops.log).LineNumber
1

PS> (Select-TrexMatch '\T:before ~([^\T]*? \T{>+10m:before})' -Path ./stops.log).LineNumber
1
2
```
{{< /tab >}}
{{< /tabs >}}

### No line is rare

If every line has its own form, each form has one line, and no form has fewer lines than the average. Use
`@shape:rare<2` to print the lines with a form of their own.

## Next steps

- [Summarize a log](../summarize-a-log/) prints the forms of the lines and their counts.
- [Match events across logs](../match-events-across-logs/) finds what happened in another log at the same time.
- [Find unusual values](../../find-what-looks-wrong/find-unusual-values/) finds numbers that are too large or too small.

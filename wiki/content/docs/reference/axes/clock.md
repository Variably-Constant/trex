---
title: Clock axis
linkTitle: Clock
weight: 23
---

The clock axis compares each time in a log with the time before it. It shows whether the times go forward, how long the pauses
are, and how many lines the log has per second.

Use it to find a pause in a log, a log in which two programs write at the same time, or a clock that was set back.

```console
$ cat sync.log
2026-03-02 09:00:00 poll ok
2026-03-02 09:00:10 poll ok
2026-03-02 09:00:20 poll ok
2026-03-02 09:05:30 poll ok
2026-03-02 09:05:25 worker started
2026-03-02 09:05:40 poll ok
2026-03-02 09:05:40 poll ok
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex clock sync.log
trex clock: 203 bytes, dated timestamps: 7, timestamps with no date: 0
  from each timestamp to the next: forward 4, same time 1, back 1
  steps forward: average 86250.000 ms, variation 1.498, longest 310000.000 ms, ending at line 4
  largest step back: 5000.000 ms, back to line 5
  earliest to latest timestamp: 340.000 s, 0.021 timestamps a second
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::event_time::EventTimes;
use trex::typed::Clock;

let log = b"2026-03-02 09:00:00 poll ok
2026-03-02 09:00:10 poll ok
2026-03-02 09:00:20 poll ok
2026-03-02 09:05:30 poll ok
2026-03-02 09:05:25 worker started
2026-03-02 09:05:40 poll ok
2026-03-02 09:05:40 poll ok
";
let times = EventTimes::read(log, Clock::current()).expect("the times of the log");
let whole = times.whole();
assert_eq!((whole.forward, whole.same_time, whole.back), (4, 1, 1));
assert_eq!(whole.mean_gap(), Some(86_250_000_000.0));
assert_eq!((whole.longest_gap.0, whole.largest_back.0), (310_000_000_000, 5_000_000_000));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> whole = trex.axes.clock(path="sync.log").whole
>>> whole.forward, whole.same_time, whole.back
(4, 1, 1)
>>> whole.longest_gap_ms, whole.longest_gap_line
(310000.0, 4)
>>> whole.largest_back_ms, whole.largest_back_line
(5000.0, 5)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexClock -Path ./sync.log).Whole | Format-List Forward, SameTime, Back, LongestGapMs, LongestGapLine, LargestBackLine

Forward         : 4
SameTime        : 1
Back            : 1
LongestGapMs    : 310000
LongestGapLine  : 4
LargestBackLine : 5
```
{{< /tab >}}
{{< /tabs >}}

## Read the report

| In the report | Meaning |
|---|---|
| `forward 4` | Four times are later than the time before. |
| `same time 1` | One time is the same as the time before: line 7. |
| `back 1` | One time is earlier than the time before: line 5. |
| `average` | The average of the four steps forward. |
| `variation 1.498` | How much these steps differ. The next table explains it. |
| `longest`, `ending at line 4` | The longest pause, and the first line after it. |
| `largest step back` | The largest step to an earlier time, and its line. |
| `timestamps a second` | The number of times, divided by the time from the earliest to the latest. |

The variation shows the rhythm of a log:

| Variation | Rhythm |
|---|---|
| Near 0 | Regular, such as a line every 10 seconds. |
| Near 1 | Random, such as requests from many users. |
| Above 1 | Groups of lines with long pauses between the groups. |

In this file, a line comes every 10 seconds. The pause of 310 seconds makes the variation 1.498.

### Choose a limit

Measure a log of the same program from a normal day first. Its longest pause and its variation are the normal values, and a
clearly higher value is a problem. [Find rare lines and out-of-order times](../../../how-to/work-with-logs/find-rare-lines-and-out-of-order-times/#print-the-gaps)
then finds the lines of each pause with a pattern.

## Conditions in a pattern

The first pattern finds a time that is earlier than the time before it. The second one finds a pause of more than one minute:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@order:desc \T' sync.log -H
sync.log:5:1: "2026-03-02 09:05:25"
$ trex scan '\T:before [^\T]*? \T{>+1m:before}:after' sync.log --format '${before} to ${after}'
2026-03-02 09:00:20 to 2026-03-02 09:05:30
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02 09:00:00 poll ok
2026-03-02 09:00:10 poll ok
2026-03-02 09:00:20 poll ok
2026-03-02 09:05:30 poll ok
2026-03-02 09:05:25 worker started
2026-03-02 09:05:40 poll ok
2026-03-02 09:05:40 poll ok
";
let back = trex::parse(r"@order:desc \T").expect("valid pattern");
let spans = trex::scan(&back, log);
assert_eq!(spans.len(), 1);
assert_eq!(&log[spans[0].range()], b"2026-03-02 09:05:25");

let pause = trex::parse(r"\T:before [^\T]*? \T{>+1m:before}:after").expect("valid pattern");
let matches = trex::captures(&pause, log, &trex::scan(&pause, log));
assert_eq!(matches[0].group("before", log), Some(&b"2026-03-02 09:00:20"[..]));
assert_eq!(matches[0].group("after", log), Some(&b"2026-03-02 09:05:30"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> log = trex.read("sync.log")
>>> [(m.line, m.text) for m in trex.Pattern(r"@order:desc \T").scan(log)]
[(5, '2026-03-02 09:05:25')]
>>> pause = trex.Pattern(r"\T:before [^\T]*? \T{>+1m:before}:after")
>>> [(m["before"], m["after"]) for m in pause.scan(log)]
[('2026-03-02 09:00:20', '2026-03-02 09:05:30')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@order:desc \T' -Path ./sync.log -Raw
2026-03-02 09:05:25

PS> Select-TrexMatch '\T:before [^\T]*? \T{>+1m:before}:after' -Path ./sync.log -Format '${before} to ${after}'
2026-03-02 09:00:20 to 2026-03-02 09:05:30
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it matches |
|---|---|
| `@order:desc \T` | A time that is earlier than the time before it. |
| `@order:asc \T` | A time that is the same as the time before it, or later. |
| `\T:before` | A time, saved with the name `before`. |
| `[^\T]*?` | The text up to the next time. |
| `\T{>+1m:before}:after` | A time more than one minute after `before`, saved with the name `after`. |

These searches need `trex scan`. The default command reads each line alone, so it cannot compare times in different lines.

## Measure parts of the file

`--spans 2` divides the file into two parts of equal size and measures each one. It shows whether a log changed during the day:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex clock sync.log --spans 2
trex clock: 203 bytes, dated timestamps: 7, timestamps with no date: 0
  from each timestamp to the next: forward 4, same time 1, back 1
  steps forward: average 86250.000 ms, variation 1.498, longest 310000.000 ms, ending at line 4
  largest step back: 5000.000 ms, back to line 5
  earliest to latest timestamp: 340.000 s, 0.021 timestamps a second
  spans:
    bytes 0..101:
      from each timestamp to the next: forward 3, same time 0, back 0
      steps forward: average 110000.000 ms, variation 1.286, longest 310000.000 ms, ending at line 4
      earliest to latest timestamp: 330.000 s, 0.012 timestamps a second
    bytes 101..203:
      from each timestamp to the next: forward 1, same time 1, back 0
      steps forward: average 15000.000 ms, variation 0.000, longest 15000.000 ms, ending at line 6
      earliest to latest timestamp: 15.000 s, 0.200 timestamps a second
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::event_time::EventTimes;
use trex::typed::Clock;

let log = b"2026-03-02 09:00:00 poll ok
2026-03-02 09:00:10 poll ok
2026-03-02 09:00:20 poll ok
2026-03-02 09:05:30 poll ok
2026-03-02 09:05:25 worker started
2026-03-02 09:05:40 poll ok
2026-03-02 09:05:40 poll ok
";
let times = EventTimes::read(log, Clock::current()).expect("the times of the log");
let half = log.len() / 2;
let (first, second) = (times.span(0, half), times.span(half, log.len()));
assert_eq!((first.stamps, second.stamps), (4, 3));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.clock(path="sync.log", spans=2)
>>> [(span.stamps, span.mean_gap_ms) for span in report.spans]
[(4, 110000.0), (3, 15000.0)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexClock -Path ./sync.log -Spans 2).Spans | Format-Table Stamps, MeanGapMs

Stamps MeanGapMs
------ ---------
     4 110000.00
     3  15000.00
```
{{< /tab >}}
{{< /tabs >}}

### Measure each paragraph

In this log, an empty line separates two runs of a job:

```console
$ cat jobs.log
2026-03-02 09:00:00 job 1 started
2026-03-02 09:00:04 job 1 read 200 files
2026-03-02 09:00:09 job 1 finished

2026-03-02 09:10:00 job 2 started
2026-03-02 09:12:30 job 2 read 200 files
2026-03-02 09:12:31 job 2 finished
```

`--grain super --layer paragraph` measures each paragraph by itself. The second run has much longer steps:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex clock jobs.log --grain super --layer paragraph
trex clock (super grain, paragraph layer): 221 bytes, 2 supertokens, dated timestamps: 6, timestamps with no date: 0
  from each timestamp to the next: forward 5, same time 0, back 0
  steps forward: average 150200.000 ms, variation 1.515, longest 591000.000 ms, ending at line 5
  earliest to latest timestamp: 751.000 s, 0.008 timestamps a second
  each supertoken over its tile (dated timestamps; steps forward, at the same time and back), every 1 of 2:
    @     0  2026-03-02 09: n=3    fwd=2    same=0    back=0
    @   111  2026-03-02 09: n=3    fwd=2    same=0    back=0
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::event_time::EventTimes;
use trex::records::RecordUnit;
use trex::typed::Clock;

let log = b"2026-03-02 09:00:00 job 1 started
2026-03-02 09:00:04 job 1 read 200 files
2026-03-02 09:00:09 job 1 finished

2026-03-02 09:10:00 job 2 started
2026-03-02 09:12:30 job 2 read 200 files
2026-03-02 09:12:31 job 2 finished
";
let times = EventTimes::read(log, Clock::current()).expect("the times of the log");
let jobs = RecordUnit::Paragraph.records(log).expect("the paragraphs");
let gaps: Vec<_> = jobs.iter().map(|&(start, end)| times.span(start, end).mean_gap()).collect();
assert_eq!(gaps, [Some(4_500_000_000.0), Some(75_500_000_000.0)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> jobs = trex.axes.clock(path="jobs.log", grain="super", layer="paragraph").supertokens
>>> [(job.stamps, job.forward, job.mean_gap_ms) for job in jobs]
[(3, 2, 4500.0), (3, 2, 75500.0)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexClock -Path ./jobs.log -Grain Super -Layer Paragraph).Supertokens | Format-Table Stamps, Forward, MeanGapMs

Stamps Forward MeanGapMs
------ ------- ---------
     3       2   4500.00
     3       2  75500.00
```
{{< /tab >}}
{{< /tabs >}}

In this report, `n` is the number of times in the paragraph, and `fwd`, `same` and `back` count its steps.
[The units of `--grain super`](../../cli/axis-commands/#the-units-of---grain-super) lists the other units, and explains
`every 1 of 2`.

## Which times count

- The first time in each line counts.
- A time without a date has no place in the order of the days, so it is not compared. The report counts it as a timestamp with
  no date.
- A time without a time zone is in the zone of `--tz`. A date without a year is in the year of `--now`.

## Fields of the report

`whole` and each item of `spans` have these fields. The names in PowerShell are the same in Pascal case, such as
`LongestGapMs`:

| Field | Contents |
|---|---|
| `stamps` | The number of lines with a date and a time. |
| `forward`, `same_time`, `back` | The number of steps in each direction. |
| `mean_gap_ms` | The average of the steps forward, in milliseconds. |
| `gap_variation` | The variation of the steps forward. |
| `longest_gap_ms`, `longest_gap_line` | The longest pause, and the first line after it. |
| `largest_back_ms`, `largest_back_line` | The largest step back, and its line. |
| `span_seconds` | The time from the earliest to the latest time. |
| `per_second` | The number of times per second. |
| `start`, `end` | The position of this part in the file. |

The report itself also has `undated`, the number of lines with a time but no date. `supertokens` has one item for each unit,
with `offset`, `text`, `stamps`, `forward`, `same_time`, `back` and `mean_gap_ms`.

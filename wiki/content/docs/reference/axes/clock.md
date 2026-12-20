---
title: The clock axis
linkTitle: Clock
weight: 23
---

How the timestamps of an input's lines move, in the order the file writes them: how many steps
from one timestamp to the next go forward, to the same time and back, how long the steps forward
are, and how many timestamps come each second.

Source: [`src/event_time.rs`](https://github.com/Variably-Constant/trex/blob/main/src/event_time.rs).

## What it reads that nothing else does

```text
10:00:00 start     10:00:00 start
10:00:01 a         10:00:01 a
10:00:01 b         10:00:04 b
10:00:04 c         10:00:01 c
```

Both logs have the same four timestamps. A list of their tokens shows the same timestamps in
each, and so does a [pattern](../../pattern-syntax/) that matches a timestamp in a range. The
clock takes them in the order the file writes them: the first log steps forward, stays at the
same time, then steps forward again, and the second steps forward twice and then back three
seconds, as a log does when two writers interleave or a clock was set back.

## The readings

| Reading | Definition | Shows |
|---|---|---|
| Step | From one timestamp to the next: forward, to the same time, or back. | The order the timestamps are written in. |
| Step forward | How long a step forward takes, summed exactly with its square. | The pace of the log. |
| Variation | The coefficient of variation of the steps forward: their standard deviation over their average. | Near 0 for a steady beat, near 1 for gaps at random, above 1 for bursts. |
| Longest step forward | The longest step forward, and the line where it ends. | Where the log went quiet. |
| Largest step back | The largest step back, and the line where it ends. | Where writers interleave or a clock was set back. |
| Rate | The timestamps each second, from the earliest to the latest. | How busy the log is. |

A run's reading counts its timestamps and steps, sums its steps forward and their squares exactly,
and keeps its first and last timestamp, its earliest and latest, and the longest step forward and
the largest step back with the line of each. Two runs join by counting the step from the first
run's last timestamp to the second's first, so a log cut at any line and joined again gives the
same reading as the whole log.

## Reading the axis

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex clock --text $'2026-11-22T10:00:00Z start\n2026-11-22T10:00:01Z a\n2026-11-22T10:00:01Z b\n2026-11-22T10:00:04Z c\n2026-11-22T10:00:02Z d\n2026-11-22T10:00:05Z e\n'
trex clock: 142 bytes, dated timestamps: 6, timestamps with no date: 0
  from each timestamp to the next: forward 3, same time 1, back 1
  steps forward: average 2333.333 ms, variation 0.404, longest 3000.000 ms, ending at line 4
  largest step back: 2000.000 ms, back to line 5
  earliest to latest timestamp: 5.000 s, 1.200 timestamps a second
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::event_time::EventTimes;
use trex::typed::Clock;

let log = b"2026-11-22T10:00:00Z start\n2026-11-22T10:00:01Z a\n2026-11-22T10:00:01Z b\n\
            2026-11-22T10:00:04Z c\n2026-11-22T10:00:02Z d\n2026-11-22T10:00:05Z e\n";
let times = EventTimes::read(log, Clock::current()).expect("the timestamps are in range");
let whole = times.whole();
assert_eq!((whole.stamps, whole.forward, whole.same_time, whole.back), (6, 3, 1, 1));
assert_eq!((whole.longest_gap.0, whole.largest_back.0), (3_000_000_000, 2_000_000_000));
assert_eq!(whole.per_second(), Some(1.2));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> log = "2026-11-22T10:00:00Z start\n2026-11-22T10:00:01Z a\n2026-11-22T10:00:01Z b\n2026-11-22T10:00:04Z c\n2026-11-22T10:00:02Z d\n2026-11-22T10:00:05Z e\n"
>>> w = trex.axes.clock(log).whole
>>> w.forward, w.same_time, w.back, w.longest_gap_line, w.largest_back_line, w.per_second
(3, 1, 1, 4, 5, 1.2)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexClock "2026-11-22T10:00:00Z start`n2026-11-22T10:00:01Z a`n2026-11-22T10:00:01Z b`n2026-11-22T10:00:04Z c`n2026-11-22T10:00:02Z d`n2026-11-22T10:00:05Z e`n").Whole | Format-List Forward, SameTime, Back, LongestGapLine, LargestBackLine

Forward         : 3
SameTime        : 1
Back            : 1
LongestGapLine  : 4
LargestBackLine : 5
```
{{< /tab >}}
{{< /tabs >}}

The steps forward of 1, 3 and 3 seconds have a variation of 0.404, the square root of
3 × 19 / 7² - 1. The first of the two longest ends at line 4, and the step back from 10:00:04 to
10:00:02 goes back to line 5.

| Flag | Effect |
|---|---|
| `--spans N` | The same counts over each of `N` equal spans of the input's bytes. |

In PowerShell `-Spans` adds those counts as `Spans`, and in Python `spans=` does. Each span's
bounds count the input's own units: UTF-16 code units in PowerShell and characters of a `str` in
Python. A line's first timestamp counts, and a line whose timestamp has no date, such as a time
of day alone, is counted separately. A timestamp with no time zone is taken in the offset `--tz` sets,
and one with no year in the year `--now` or the clock sets, as everywhere in TREX. A `Trex.Input`
or a `trex.Input` keeps the reading under one clock.

### Each supertoken

`--grain super` adds each [supertoken](../../explanation/architecture/#supertokens)'s dated
timestamps and its steps forward, at the same time and back, read over its tile: the supertoken and
the bytes back to the one before it. A step is counted where two timestamps start in the same
tile, and the step between two tiles where they join, so the tiles add up to the whole input's
reading. In the example below, each line is one supertoken, so each tile has one timestamp and no step; the
whole reading's five steps are the joins between them. The listing shows about 24 supertokens
spread evenly, or the first `N` with `--limit N`.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex clock --grain super --limit 3 --text $'2026-11-22T10:00:00Z start\n2026-11-22T10:00:01Z a\n2026-11-22T10:00:01Z b\n2026-11-22T10:00:04Z c\n2026-11-22T10:00:02Z d\n2026-11-22T10:00:05Z e\n'
trex clock (super grain): 142 bytes, 6 supertokens, dated timestamps: 6, timestamps with no date: 0
  from each timestamp to the next: forward 3, same time 1, back 1
  steps forward: average 2333.333 ms, variation 0.404, longest 3000.000 ms, ending at line 4
  largest step back: 2000.000 ms, back to line 5
  earliest to latest timestamp: 5.000 s, 1.200 timestamps a second
  each supertoken over its tile (dated timestamps; steps forward, at the same time and back), the first 3 of 6:
    @     0  2026-11-22T10: n=1    fwd=0    same=0    back=0
    @    27  2026-11-22T10: n=1    fwd=0    same=0    back=0
    @    50  2026-11-22T10: n=1    fwd=0    same=0    back=0
    ... (+3 more supertokens; raise --limit)
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(s.offset, s.stamps, s.forward) for s in trex.axes.clock(log, grain="super").supertokens][:3]
[(0, 1, 0), (27, 1, 0), (50, 1, 0)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexClock "2026-11-22T10:00:00Z start`n2026-11-22T10:00:01Z a`n2026-11-22T10:00:01Z b`n2026-11-22T10:00:04Z c`n2026-11-22T10:00:02Z d`n2026-11-22T10:00:05Z e`n" -Grain Super).Supertokens | Select-Object -First 3 | Format-Table Offset, Stamps, Forward, Back

Offset Stamps Forward Back
------ ------ ------- ----
     0      1       0    0
    27      1       0    0
    50      1       0    0
```
{{< /tab >}}
{{< /tabs >}}

## Declarations

The timestamps are the ones the lexer finds. No declaration changes them, and the command takes
none.

## Data model

`EventTime`, a run of timestamps:

| Field | Type | Meaning |
|---|---|---|
| `stamps` | `u64` | The timestamps in the run. |
| `first`, `last` | `i64` | Its first and last timestamp, in nanoseconds since the epoch. |
| `earliest`, `latest` | `i64` | Its earliest and latest timestamp. |
| `same_time`, `forward`, `back` | `u64` | Its steps to the same time, forward and back. |
| `forward_sum`, `forward_squares` | `u128` | The steps forward summed, and their squares summed, in nanoseconds. |
| `longest_gap` | `(u64, u64)` | The longest step forward, and the number of the timestamp where it ends, counting the run's first as 0. |
| `largest_back` | `(u64, u64)` | The largest step back, and the number of the timestamp where it ends. |

`mean_gap()`, `gap_variation()`, `span_seconds()` and `per_second()` come from it.
`EventTimes::read(text, clock)` keeps where each line with a dated timestamp starts and its
instant, and a pyramid of each 2 KB chunk's reading, so `span(start, end)` gives the reading of the
lines that start in a span of bytes in a few joins, and `whole()` gives the reading of every
timestamp. Its `undated` counts the lines whose timestamp has no date. An input's lattice keeps the
reading under the clock it was read with ([`Read::event_times`](../../rust/)).

## Algorithm

The timestamps are the ones the timeline finds: the first timestamp of each line, turned into an
instant with the clock. A run of one timestamp is its own reading. Joining two runs adds their
counts and sums, counts the step from the first run's last timestamp to the second's first, takes
the earlier earliest and the later latest, and keeps the longest step forward and the largest step
back of the two runs and of that step, the first where two are as large.

## Cost

One pass over the timestamps the timeline finds, and two words kept for each timestamp. Over 71
logs the fold took at most 0.015 ms, where reading the timestamps took 1.2 to 3.5 ms for 2,000
lines.

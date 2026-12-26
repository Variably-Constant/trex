---
title: Axes
linkTitle: Axes
weight: 21
sidebar:
  open: true
---

An axis is one property that TREX can measure at every place of a text. Examples are the size of a number, the depth of the brackets
and the time since the line before.

Use an axis to find something unusual if you cannot describe its text in a pattern. In this log, the queue is suddenly full, and
there is a pause before that line:

```console
$ cat queue.log
2026-03-02 08:00:00 queue 3 jobs
2026-03-02 08:00:10 queue 4 jobs
2026-03-02 08:00:20 queue 3 jobs
2026-03-02 08:04:20 queue 41000 jobs
2026-03-02 08:04:30 queue 4 jobs
```

Two axes find line 4 for two different reasons. The clock axis finds the pause, and the magnitude axis finds the large number:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex clock queue.log
trex clock: 169 bytes, dated timestamps: 5, timestamps with no date: 0
  from each timestamp to the next: forward 4, same time 0, back 0
  steps forward: average 67500.000 ms, variation 1.475, longest 240000.000 ms, ending at line 4
  earliest to latest timestamp: 270.000 s, 0.019 timestamps a second
$ trex magnitude queue.log
trex magnitude: 169 bytes, 20 tokens, total energy 159.6, 0 scale-jump(s)
  peak magnitude: 4.61 at '41000'
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02 08:00:00 queue 3 jobs
2026-03-02 08:00:10 queue 4 jobs
2026-03-02 08:00:20 queue 3 jobs
2026-03-02 08:04:20 queue 41000 jobs
2026-03-02 08:04:30 queue 4 jobs
";
let times = trex::event_time::EventTimes::read(log, trex::typed::Clock::current()).expect("the times of the log");
assert_eq!(times.whole().longest_gap.0, 240_000_000_000);

let tokens = trex::tokutil::lex_sig(log);
let sizes = trex::magnitude::analyze(&tokens, log);
let largest = (0..tokens.len()).max_by(|&a, &b| sizes.frames[a].magnitude.total_cmp(&sizes.frames[b].magnitude)).expect("a token");
assert_eq!(&log[tokens[largest].span()], b"41000");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> pause = trex.axes.clock(path="queue.log").whole
>>> pause.longest_gap_ms, pause.longest_gap_line
(240000.0, 4)
>>> trex.axes.magnitude(path="queue.log").peak.text
'41000'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexClock -Path ./queue.log).Whole | Format-List LongestGapMs, LongestGapLine

LongestGapMs   : 240000
LongestGapLine : 4

PS> (Measure-TrexMagnitude -Path ./queue.log).Peak.Text
41000
```
{{< /tab >}}
{{< /tabs >}}

Many axes are also conditions in a pattern. `\N{>+1:phase}` finds a number that is at least ten times as large as the usual number at
the same place in the earlier lines. [Axis conditions](../pattern-syntax/axis-conditions/) lists them all.

## Numbers and times

| Axis | Use it to find |
|---|---|
| [Magnitude](magnitude/) | Values that are much larger or smaller than the others. |
| [Flow](flow/) | The places where values rise, fall and turn. |
| [Clock](clock/) | Pauses in a log, and times in the wrong order. |
| [Context](context/) | The earlier values that TREX compares a number with. |

## Repeated and changed text

| Axis | Use it to find |
|---|---|
| [Echo](echo/) | Words and values that are new, unique or repeated. |
| [Units](units/) | Lines, sentences and paragraphs that are repeated. |
| [Redundancy](redundancy/) | Copied parts of a file, and how well it can be compressed. |
| [Orbit](orbit/) | Different spellings of one value. |
| [Siblings](siblings/) | The differences between several files of one kind. |
| [Memory](memory/) | The distance over which places in unknown data depend on each other. |

## The parts of a text

| Axis | Use it to find |
|---|---|
| [Shape](shape/) | Tables, and lines that have a different form. |
| [Spectral](spectral/) | Code inside a text, passwords, and the length of records. |
| [Seam](seam/) | Words and records that are written with nothing between them. |
| [Observation](observation/) | The place where one kind of text ends and another one starts. |
| [Gravity](gravity/) | Tokens that do not fit the tokens around them. |

## Brackets and names

| Axis | Use it to find |
|---|---|
| [Stress](stress/) | Deep nesting, and brackets without a partner. |
| [Relation](relation/) | Names that are used again, and lengths and positions in unknown data. |

## The names of the axes

An axis has the same name on the command line, in Python and in PowerShell: `trex stress`, `trex.axes.stress` and
`Measure-TrexStress`. Only the command for observation is shorter, `trex observe`. In Rust, most axes are a module, such as
`trex::stress`. These pages list the names, and the options that most axes have:

- [Command line](../cli/axis-commands/)
- [Python](../python/axes/)
- [Rust](../rust/axes/)
- [PowerShell](../powershell/axes/)

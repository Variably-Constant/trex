---
title: Echo axis
linkTitle: Echo
weight: 90
---

The echo axis counts how often each word, number or other value occurs in a text. It also shows which values are new, and
which ones return at regular distances.

Use it to find a word that occurs only once in a log, a message that repeats, or a value that must be unique but is not.
Punctuation and brackets are not counted.

```console
$ cat queue.log
09:00:00 poll queue empty
09:00:10 poll queue empty
09:00:20 poll queue 1 job
09:00:21 Job 4411 started
09:00:24 job 4411 FAILED
09:00:30 poll queue empty
09:00:40 poll queue 1 job
09:00:41 Job 4412 started
09:00:45 job 4412 done
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex echo queue.log --top 4
trex echo: 230 bytes, 76 tokens (38 keyed, 20 distinct), novelty 52.6%, echo rate 71.1%
  strongest echoes (top 4 of 9; first occurrence, count, period, gaps):
    poll                 x5      random (spread 0.570)
    queue                x5      random (spread 0.570)
    job                  x4     period ~47 B  beat (spread 0.249)
    empty                x3      random (spread 0.597)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let field = trex::echo::analyze_bytes(b"09:00:00 poll queue empty
09:00:10 poll queue empty
09:00:20 poll queue 1 job
09:00:21 Job 4411 started
09:00:24 job 4411 FAILED
09:00:30 poll queue empty
09:00:40 poll queue 1 job
09:00:41 Job 4412 started
09:00:45 job 4412 done
");
assert_eq!((field.keyed, field.distinct), (38, 20));
assert_eq!((field.novelty() * 1000.0).round(), 526.0);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> report = trex.axes.echo(path="queue.log")
>>> report.keyed, report.distinct, round(report.novelty, 3)
(38, 20, 0.526)
>>> [(echo.key, echo.count) for echo in report.echoes[:4]]
[('poll', 5), ('queue', 5), ('job', 4), ('empty', 3)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexEcho -Path ./queue.log).Echoes | Select-Object -First 4 | Format-Table Key, Count, Period, Recurrence

Key   Count Period Recurrence
---   ----- ------ ----------
poll      5        random
queue     5        random
job       4 47.33  beat
empty     3        random
```
{{< /tab >}}
{{< /tabs >}}

## Read the report

| In the report | Meaning |
|---|---|
| `38 keyed` | The number of counted tokens. |
| `20 distinct` | The number of different values. |
| `novelty 52.6%` | The share of tokens that occur for the first time. |
| `echo rate 71.1%` | The share of tokens whose value occurs two times or more. |
| `strongest echoes` | The values that occur most often. `--top 4` limits the list. |
| `period ~47 B` | The value returns about every 47 bytes. See [Regular distances](#regular-distances). |

## Find new, rare and frequent values

These conditions use the counts in a pattern. The word after the condition, here `\W`, is the kind of token to find:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@echo=1 \W' queue.log -H
queue.log:5:19: "FAILED"
queue.log:9:19: "done"
$ trex scan '@echo:nth=2 \W' queue.log -H
queue.log:2:10: "poll"
queue.log:2:15: "queue"
queue.log:2:21: "empty"
queue.log:5:10: "job"
queue.log:8:10: "Job"
queue.log:8:19: "started"
$ trex scan '@novel \W' queue.log -H
queue.log:1:10: "poll"
queue.log:1:15: "queue"
queue.log:1:21: "empty"
queue.log:3:23: "job"
queue.log:4:10: "Job"
queue.log:4:19: "started"
queue.log:5:19: "FAILED"
queue.log:9:19: "done"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "09:00:00 poll queue empty
09:00:10 poll queue empty
09:00:20 poll queue 1 job
09:00:21 Job 4411 started
09:00:24 job 4411 FAILED
09:00:30 poll queue empty
09:00:40 poll queue 1 job
09:00:41 Job 4412 started
09:00:45 job 4412 done
";
let found = |pattern: &str| -> Vec<&str> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, log.as_bytes()).iter().map(|span| &log[span.range()]).collect()
};
assert_eq!(found(r"@echo=1 \W"), ["FAILED", "done"]);
assert_eq!(found(r"@echo:nth=2 \W"), ["poll", "queue", "empty", "job", "Job", "started"]);
assert_eq!(found(r"@novel \W"), ["poll", "queue", "empty", "job", "Job", "started", "FAILED", "done"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> log = trex.read("queue.log")
>>> [m.text for m in trex.Pattern(r"@echo=1 \W").scan(log)]
['FAILED', 'done']
>>> [m.text for m in trex.Pattern(r"@echo:nth=2 \W").scan(log)]
['poll', 'queue', 'empty', 'job', 'Job', 'started']
>>> [m.text for m in trex.Pattern(r"@novel \W").scan(log)]
['poll', 'queue', 'empty', 'job', 'Job', 'started', 'FAILED', 'done']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@echo=1 \W' -Path ./queue.log | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         5 FAILED
         9 done

PS> (Select-TrexMatch '@echo:nth=2 \W' -Path ./queue.log -Raw) -join ' '
poll queue empty job Job started

PS> (Select-TrexMatch '@novel \W' -Path ./queue.log -Raw) -join ' '
poll queue empty job Job started FAILED done
```
{{< /tab >}}
{{< /tabs >}}

`FAILED` and `done` occur only once, and they show how each job ended.

| Condition | Matches a token |
|---|---|
| `@novel` | Where its value occurs for the first time. |
| `@echoed` | Whose value occurs two times or more. |
| `@echo>4`, `@echo=1`, `@echo<3` | Whose value occurs more than 4 times, once, or less than 3 times. |
| `@echo:nth=2`, `@echo:nth=-1` | At the second or at the last occurrence of its value. |

To choose the number in `@echo>4`, look at the counts in the report first. The guide
[Find repeated or new values](../../../how-to/find-what-looks-wrong/find-repeated-or-new-values/) also compares a text with an
older file.

## Ignore upper and lower case

`job` and `Job` are two values in the first report. `--group case` counts them as one value. In a pattern,
`(?orbit:case ...)` does the same:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex echo queue.log --group case --top 2
trex echo: 230 bytes, 76 tokens (38 keyed, 19 distinct), novelty 50.0%, echo rate 71.1%
  strongest echoes (top 2 of 8; first occurrence, count, period, gaps):
    job                  x6      random (spread 0.659)
    poll                 x5      random (spread 0.570)
$ trex scan '(?orbit:case @echo>5 \W)' queue.log -H
queue.log:3:23: "job"
queue.log:4:10: "Job"
queue.log:5:10: "job"
queue.log:7:23: "job"
queue.log:8:10: "Job"
queue.log:9:10: "job"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::echo::{EchoConfig, analyze_with};

let log = "09:00:00 poll queue empty
09:00:10 poll queue empty
09:00:20 poll queue 1 job
09:00:21 Job 4411 started
09:00:24 job 4411 FAILED
09:00:30 poll queue empty
09:00:40 poll queue 1 job
09:00:41 Job 4412 started
09:00:45 job 4412 done
";
let config = EchoConfig { orbit: trex::OrbitGroup::Case(trex::CaseFold::Simple), ..EchoConfig::default() };
let field = analyze_with(&trex::tokutil::lex_sig(log.as_bytes()), log.as_bytes(), &config);
assert_eq!(field.distinct, 19);

let pattern = trex::parse(r"(?orbit:case @echo>5 \W)").expect("valid pattern");
let found: Vec<&str> = trex::scan(&pattern, log.as_bytes()).iter().map(|span| &log[span.range()]).collect();
assert_eq!(found, ["job", "Job", "job", "job", "Job", "job"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(echo.key, echo.count) for echo in trex.axes.echo(log, group="case").echoes[:2]]
[('job', 6), ('poll', 5)]
>>> [m.text for m in trex.Pattern(r"(?orbit:case @echo>5 \W)").scan(log)]
['job', 'Job', 'job', 'job', 'Job', 'job']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexEcho -Path ./queue.log -Group case).Echoes | Select-Object -First 2 | Format-Table Key, Count

Key  Count
---  -----
job      6
poll     5

PS> (Select-TrexMatch '(?orbit:case @echo>5 \W)' -Path ./queue.log -Raw) -join ' '
job Job job job Job job
```
{{< /tab >}}
{{< /tabs >}}

[Orbit](../orbit/) lists the other groups, such as `numeric` for equal numbers, `subnet/24` for addresses of one network, and
`domain` for email addresses of one domain.

## Regular distances

A program that writes a status line regularly leaves a text that returns at equal distances. The report compares the distances
between the occurrences of each value. The spread is their standard deviation divided by their average:

| Spread | Word in the report | Meaning |
|---|---|---|
| Up to 0.3 | `beat` | The distances are almost equal. |
| 0.3 to 1 | `random` | There is no rhythm. |
| More than 1 | `bursts` | The value occurs in groups with long distances between the groups. |

In `queue.log`, the word `job` is at the bytes 74, 113, 177 and 216. The distances are 39, 64 and 39 bytes, so the average is
47 and the spread is 0.249. That is a `beat`, and `@echo:period` finds it:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@echo:period \W' queue.log -H
queue.log:3:23: "job"
queue.log:5:10: "job"
queue.log:7:23: "job"
queue.log:9:10: "job"
$ trex echo queue.log --top 3 --max-period-cv 0.1
trex echo: 230 bytes, 76 tokens (38 keyed, 20 distinct), novelty 52.6%, echo rate 71.1%
  strongest echoes (top 3 of 9; first occurrence, count, period, gaps):
    poll                 x5      random (spread 0.570)
    queue                x5      random (spread 0.570)
    job                  x4      beat (spread 0.249)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::echo::{EchoConfig, Recurrence, analyze_with};

let log = b"09:00:00 poll queue empty
09:00:10 poll queue empty
09:00:20 poll queue 1 job
09:00:21 Job 4411 started
09:00:24 job 4411 FAILED
09:00:30 poll queue empty
09:00:40 poll queue 1 job
09:00:41 Job 4412 started
09:00:45 job 4412 done
";
let tokens = trex::tokutil::lex_sig(log);
let field = analyze_with(&tokens, log, &EchoConfig::default());
let job = field.frames.iter().find(|frame| frame.start == 74).expect("the first job");
assert_eq!((job.dispersion(), job.recurrence()), (Some(0.249), Some(Recurrence::Beat)));

let strict = EchoConfig { max_period_cv: 0.1, ..EchoConfig::default() };
assert!(analyze_with(&tokens, log, &strict).frames.iter().all(|frame| frame.period == 0.0));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> job = report.echoes[2]
>>> job.key, round(job.period, 1), round(job.dispersion, 3), job.recurrence
('job', 47.3, 0.249, 'beat')
>>> trex.axes.echo(log, max_period_cv=0.1).echoes[2].period is None
True
>>> {m.text for m in trex.Pattern(r"@echo:period \W").scan(log)}
{'job'}
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexEcho -Path ./queue.log).Echoes | Where-Object Period | Format-Table Key, Count, Period, Dispersion

Key Count Period Dispersion
--- ----- ------ ----------
job     4  47.33       0.25

PS> @((Measure-TrexEcho -Path ./queue.log -MaxPeriodCv 0.1).Echoes | Where-Object Period).Count
0
```
{{< /tab >}}
{{< /tabs >}}

`--max-period-cv` sets the largest spread for a period. With 0.1, `job` has no period, because 0.249 is more than 0.1. Use a
smaller number to find only exact intervals, and a larger one for a rhythm with small pauses. `@echo:period` in a pattern always
uses 0.3.

## Every token and every line

`--field` prints each token with its count. `back` is the distance to its last occurrence, in bytes. `--grain super` counts the
new and the repeated tokens of each unit, which is a line in a log:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex echo queue.log --top 1 --field --limit 6
trex echo: 230 bytes, 76 tokens (38 keyed, 20 distinct), novelty 52.6%, echo rate 71.1%
  strongest echoes (top 1 of 9; first occurrence, count, period, gaps):
    poll                 x5      random (spread 0.570)
  per-token (token -> count | back-lag | novel):
    09:00:00             x1    back=      - novel
    poll                 x5    back=      - novel
    queue                x5    back=      - novel
    empty                x3    back=      - novel
    09:00:10             x1    back=      - novel
    poll                 x5    back=     26
    ... (+32 more tokens; raise --limit)
$ trex echo queue.log --top 1 --grain super
trex echo (super grain): 230 bytes, 76 tokens (38 keyed, 20 distinct), 9 supertokens, novelty 52.6%, echo rate 71.1%
  strongest echoes (top 1 of 9; first occurrence, count, period, gaps):
    poll                 x5      random (spread 0.570)
  each supertoken over its tile (tokens, first occurrences, echoed), every 1 of 9:
    @     0  09:00:00 poll  n=4    novel=4    echoed=3
    @    26  09:00:10 poll  n=4    novel=1    echoed=3
    @    52  09:00:20 poll  n=5    novel=3    echoed=4
    @    78  09:00:21 Job 4 n=4    novel=4    echoed=3
    @   104  09:00:24 job 4 n=4    novel=2    echoed=2
    @   129  09:00:30 poll  n=4    novel=1    echoed=3
    @   155  09:00:40 poll  n=5    novel=1    echoed=4
    @   181  09:00:41 Job 4 n=4    novel=2    echoed=3
    @   207  09:00:45 job 4 n=4    novel=2    echoed=2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;
use trex::lattice::Input;

let log = Input::new(b"09:00:00 poll queue empty
09:00:10 poll queue empty
09:00:20 poll queue 1 job
09:00:21 Job 4411 started
09:00:24 job 4411 FAILED
09:00:30 poll queue empty
09:00:40 poll queue 1 job
09:00:41 Job 4412 started
09:00:45 job 4412 done
");
let read = log.read();
let second = read.echo_field().frames.iter().filter(|frame| frame.nth == 2).count();
assert_eq!(second, 9);
let lines = read.echo_profiles(Grain::Super);
assert_eq!(lines.chunks(), 9);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> frames = trex.axes.echo(log, detail=True).frames
>>> [(frame.offset, frame.nth, frame.previous) for frame in frames if frame.text == "job"]
[(74, 1, None), (113, 2, 74), (177, 3, 113), (216, 4, 177)]
>>> lines = trex.axes.echo(log, grain="super").supertokens
>>> [(line.novel, line.text) for line in lines if line.novel > 3]
[(4, '09:00:00 poll queue empty'), (4, '09:00:21 Job 4411 started')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexEcho -Path ./queue.log -Detail).Frames | Where-Object Text -ceq 'job' | Format-Table Offset, Nth, Previous

Offset Nth Previous
------ --- --------
    74   1
   113   2 74
   177   3 113
   216   4 177

PS> (Measure-TrexEcho -Path ./queue.log -Grain Super).Supertokens | Where-Object Novel -gt 3 | Format-Table Novel, Text

Novel Text
----- ----
    4 09:00:00 poll queue empty
    4 09:00:21 Job 4411 started
```
{{< /tab >}}
{{< /tabs >}}

A line with many new values shows a new kind of event. Here the first line of `queue.log` and the first job have four new values.
[The units of `--grain super`](../../cli/axis-commands/#the-units-of---grain-super) lists the other units, and explains
`every 1 of 9`.

## Repeated structures

`--structure` compares the form of the units in place of their values. Two units with the same kinds of tokens are one
structure:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex echo queue.log --top 1 --structure
trex echo: 230 bytes, 76 tokens (38 keyed, 20 distinct), novelty 52.6%, echo rate 71.1%
  strongest echoes (top 1 of 9; first occurrence, count, period, gaps):
    poll                 x5      random (spread 0.570)
  structural rhyme (top 1 of 3 recurring supertoken structures):
    plain:TWNW                   x4
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let structures = trex::echo::analyze_super_with(b"09:00:00 poll queue empty
09:00:10 poll queue empty
09:00:20 poll queue 1 job
09:00:21 Job 4411 started
09:00:24 job 4411 FAILED
09:00:30 poll queue empty
09:00:40 poll queue 1 job
09:00:41 Job 4412 started
09:00:45 job 4412 done
", &trex::echo::EchoConfig::default());
assert_eq!(structures.iter().map(|s| s.count).max(), Some(4));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(form.key, form.count) for form in trex.axes.echo(log, structure=True).structures]
[('plain:TWNW', 4), ('plain:TWWW', 3), ('plain:TWWNW', 2)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexEcho -Path ./queue.log -Structure).Structures | Format-Table Key, Count

Key         Count
---         -----
plain:TWNW      4
plain:TWWW      3
plain:TWWNW     2
```
{{< /tab >}}
{{< /tabs >}}

Each letter is one token: `T` is a time, `W` a word and `N` a number. The form `TWNW` is the form of the four lines about a job.

## Options

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--top N` | Not available | Not available | Prints N values. The default is 8. Python and PowerShell return every value. |
| `--group G` | `group=` | `-Group` | Ignores a difference, such as `case`. |
| `--max-period-cv N` | `max_period_cv=` | `-MaxPeriodCv` | The largest spread for a period. The default is 0.3. |
| `--structure` | `structure=True` | `-Structure` | Counts the forms of the units. |
| `--field` | `detail=True` | `-Detail` | Adds every token. |

[Axis commands](../../cli/axis-commands/) has the options that most axes have.

## Fields of the report

The names in PowerShell are the same in Pascal case, such as `EchoRate`:

| Field | Contents |
|---|---|
| `tokens`, `keyed`, `distinct` | The number of tokens, of counted tokens, and of different values. |
| `novel`, `echoed` | The number of first occurrences, and of tokens whose value occurs two times or more. |
| `novelty`, `echo_rate` | The same as a share of the counted tokens. |
| `echoes` | One item for each repeated value: `key`, `count`, `period`, `dispersion`, `recurrence` and `offset`. |
| `structures` | The same for each repeated form. |
| `frames` | One item for each token: `offset`, `text`, `count`, `nth` and `previous`. |
| `supertokens` | One item for each unit: `offset`, `text`, `tokens`, `novel` and `echoed`. |
| `group` | The group. |

`dispersion` is the spread, and `recurrence` is `beat`, `random` or `bursts`.

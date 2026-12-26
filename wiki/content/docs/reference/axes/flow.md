---
title: Flow axis
linkTitle: Flow
weight: 70
---

The flow axis shows whether the values of a text rise or fall, for how long they do so, and where they turn. The values are the
sizes of the numbers. They can also be the depth of brackets or the length of the tokens.

Use it to find where a queue starts to fill, or where a load has its peak. This file has the number of waiting jobs, one value
for each minute:

```console
$ cat waiting.txt
4 9 22 61 130 310 140 52 20 8
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex flow waiting.txt --field
trex flow (signal magnitude): 30 bytes, 10 tokens, 1 reversal(s)
  peak momentum: 6 (rising)
  per-token (token -> slope | direction | momentum):
    4              slope=  +0.00 --   mom=0
    9              slope=  +0.35 up   mom=1
    22             slope=  +0.37 up   mom=2
    61             slope=  +0.39 up   mom=3
    130            slope=  +0.38 up   mom=4
    310            slope=  +0.38 up   mom=5
    140            slope=  +0.20 up   mom=6
    52             slope=  -0.02 --   mom=0
    20             slope=  -0.20 down mom=1
    8              slope=  -0.40 down mom=2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::flow::{Signal, analyze_bytes};

let field = analyze_bytes(b"4 9 22 61 130 310 140 52 20 8
", Signal::Magnitude);
let directions: Vec<i8> = field.frames.iter().map(|frame| frame.direction).collect();
assert_eq!(directions, [0, 1, 1, 1, 1, 1, 1, 0, -1, -1]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> report = trex.axes.flow(path="waiting.txt", detail=True)
>>> for frame in report.frames[4:9]:
...     print(frame.text, round(frame.slope, 2), frame.direction, frame.momentum)
130 0.38 rising 4
310 0.38 rising 5
140 0.2 rising 6
52 -0.02 steady 0
20 -0.2 falling 1
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexFlow -Path ./waiting.txt -Detail).Frames | Select-Object -Skip 4 -First 5 | Format-Table Text, Slope, Direction, Momentum

Text Slope Direction Momentum
---- ----- --------- --------
130   0.38    Rising        4
310   0.38    Rising        5
140   0.20    Rising        6
52   -0.02    Steady        0
20   -0.20   Falling        1
```
{{< /tab >}}
{{< /tabs >}}

## Read the report

| In the report | Meaning |
|---|---|
| `slope= +0.38` | The average change per token, over the last 4 tokens. It is a power of ten: 0.38 is 2.4 times as large. |
| `up`, `down` | The values rise or fall. |
| `--` | The values are steady: the slope is between -0.05 and 0.05. |
| `mom=5` | The momentum: how many tokens the direction has been the same. |
| `peak momentum: 6 (rising)` | The longest rise or fall. |
| `1 reversal(s)` | How often the direction turned. |

The slope is an average, so the report shows a turn a little later. After the peak at 310, the value 140 still has the direction
`up`, because the values before it had risen so much.

Words count too, with the size of their text. Take the numbers out of a log or a table first, as the guide
[Find where a trend turns](../../../how-to/find-what-looks-wrong/find-where-a-trend-turns/) shows. A pattern has no condition for
this axis.

## Turning points

`--reversals` prints the places where the direction changes from rising to falling, or from falling to rising:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex flow waiting.txt --reversals
trex flow (signal magnitude): 30 bytes, 10 tokens, 1 reversal(s)
  peak momentum: 6 (rising)
  reversals (1):
    @    25  20 8
$ trex flow waiting.txt --reversals --window 1
trex flow (signal magnitude): 30 bytes, 10 tokens, 1 reversal(s)
  peak momentum: 5 (rising)
  reversals (1):
    @    18  140 52 20 8
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::flow::{FlowConfig, Signal, analyze_with};

let text = b"4 9 22 61 130 310 140 52 20 8
";
let tokens = trex::tokutil::lex_sig(text);
let usual = analyze_with(&tokens, text, Signal::Magnitude, &FlowConfig::default());
assert_eq!(usual.reversals, [25]);
let short = analyze_with(&tokens, text, Signal::Magnitude, &FlowConfig { window: 1, ..FlowConfig::default() });
assert_eq!(short.reversals, [18]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(turn.text, turn.direction) for turn in trex.axes.flow(path="waiting.txt").reversals]
[('20', 'falling')]
>>> [(turn.text, turn.direction) for turn in trex.axes.flow(path="waiting.txt", window=1).reversals]
[('140', 'falling')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexFlow -Path ./waiting.txt).Reversals | Format-Table Offset, Text, Direction

Offset Text Direction
------ ---- ---------
    25 20     Falling

PS> (Measure-TrexFlow -Path ./waiting.txt -Window 1).Reversals | Format-Table Offset, Text, Direction

Offset Text Direction
------ ---- ---------
    18 140    Falling
```
{{< /tab >}}
{{< /tabs >}}

The number after `@` is the position in the file, and the text after it starts at the turn.

## Choose the window and the band

These numbers go up and down a little before they really rise:

```console
$ cat jumpy.txt
40 47 39 48 40 90 99 88 99 91
```

| Option | Larger value | Smaller value |
|---|---|---|
| `--window`, 4 by default | Ignores short changes, but shows a turn later. | Shows a turn at once, but also each small change. |
| `--steady-band`, 0.05 by default | More values count as steady. | Small rises and falls count too. |

With the default values, the report shows only the real rise at 90. With a window of 1, each small change counts:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex flow jumpy.txt
trex flow (signal magnitude): 30 bytes, 10 tokens, 0 reversal(s)
  peak momentum: 4 (rising)
$ trex flow jumpy.txt --window 1
trex flow (signal magnitude): 30 bytes, 10 tokens, 6 reversal(s)
  peak momentum: 1 (rising)
$ trex flow jumpy.txt --window 1 --steady-band 0.1
trex flow (signal magnitude): 30 bytes, 10 tokens, 0 reversal(s)
  peak momentum: 1 (rising)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::flow::{FlowConfig, Signal, analyze_with};

let text = b"40 47 39 48 40 90 99 88 99 91
";
let tokens = trex::tokutil::lex_sig(text);
let turns = |window: usize, steady_band: f32| {
    analyze_with(&tokens, text, Signal::Magnitude, &FlowConfig { window, steady_band }).reversals.len()
};
assert_eq!((turns(4, 0.05), turns(1, 0.05), turns(1, 0.1)), (0, 6, 0));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> len(trex.axes.flow(path="jumpy.txt").reversals)
0
>>> len(trex.axes.flow(path="jumpy.txt", window=1).reversals)
6
>>> len(trex.axes.flow(path="jumpy.txt", window=1, steady_band=0.1).reversals)
0
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexFlow -Path ./jumpy.txt).Reversals.Count
0

PS> (Measure-TrexFlow -Path ./jumpy.txt -Window 1).Reversals.Count
6

PS> (Measure-TrexFlow -Path ./jumpy.txt -Window 1 -SteadyBand 0.1).Reversals.Count
0
```
{{< /tab >}}
{{< /tabs >}}

To choose the band, print the slopes with `--field`. Take a number that is larger than the slopes of the normal changes and
smaller than the slope of a real rise.

## Other values

`--signal` chooses what the report follows:

| Signal | Value of each token |
|---|---|
| `magnitude` | The size of a number, as a [power of ten](../magnitude/). This is the default. |
| `stress` | The [depth](../stress/) inside brackets. |
| `length` | The length of the token in bytes. |

`--grain super` takes one value for each [unit](../units/), such as a sentence, in place of one for each token. Together with
`length`, this shows whether the sentences of a text become longer:

```console
$ cat settings.json
{"port": 8080, "tls": {"cert": "web.pem", "versions": ["1.2", "1.3"]}, "log": "info"}
$ cat report.txt
Stop. The disk is full. Remove old files now, and then start the backup again before 18:00 today.
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex flow settings.json --signal stress --reversals
trex flow (signal stress): 86 bytes, 25 tokens, 1 reversal(s)
  peak momentum: 4 (falling)
  reversals (1):
    @    68  }, "log": "info"}
$ trex flow report.txt --signal length --grain super --field
trex flow (signal length, sentence layer): 98 bytes, 3 supertokens, 0 reversal(s)
  peak momentum: 2 (rising)
  per-supertoken (supertoken -> slope | direction | momentum):
    Stop.          slope=  +0.00 --   mom=0
    The disk is fu slope= +12.00 up   mom=1
    Remove old fil slope= +34.00 up   mom=2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::flow::{FlowConfig, Signal, analyze_bytes, analyze_supertokens_with};
use trex::supertoken::{SENTENCE_RULE, TextLayer, text_units};

let settings = br#"{"port": 8080, "tls": {"cert": "web.pem", "versions": ["1.2", "1.3"]}, "log": "info"}
"#;
assert_eq!(analyze_bytes(settings, Signal::StressDepth).reversals, [68]);

let report = b"Stop. The disk is full. Remove old files now, and then start the backup again before 18:00 today.
";
let tokens = trex::lexer::lex(report);
let sentences = text_units(&tokens, report, TextLayer::Sentences(SENTENCE_RULE));
let field = analyze_supertokens_with(&tokens, &sentences, report, Signal::Length, &FlowConfig::default());
assert_eq!(field.frames.iter().map(|frame| frame.momentum).max(), Some(2));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [turn.offset for turn in trex.axes.flow(path="settings.json", signal="stress").reversals]
[68]
>>> sentences = trex.axes.flow(path="report.txt", signal="length", grain="super", detail=True)
>>> sentences.layer, [(frame.text[:8], frame.direction) for frame in sentences.frames]
('sentence', [('Stop.', 'steady'), ('The disk', 'rising'), ('Remove o', 'rising')])
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexFlow -Path ./settings.json -Signal Stress).Reversals.Offset
68

PS> (Measure-TrexFlow -Path ./report.txt -Signal Length -Grain Super -Detail).Frames | Format-Table Slope, Direction, Text

Slope Direction Text
----- --------- ----
 0.00    Steady Stop.
12.00    Rising The disk is full.
34.00    Rising Remove old files now, and then start the backup again before 18:00 today.
```
{{< /tab >}}
{{< /tabs >}}

In `settings.json`, the depth falls again at position 68, after the list of versions.

## Values that rise and fall regularly

This file has the number of requests, one value for every four hours. Six values are one day:

```console
$ cat week.txt
12 95 480 1900 510 88 11 102 455 2010 480 97 14 90 470 1850 530 85 12 99 490 1980 500 92 13 96 460 1930 520 90
```

`--analytic` measures the wave in such values:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex flow week.txt --analytic --limit 9
trex flow (signal magnitude): 111 bytes, 30 tokens, 8 reversal(s)
  peak momentum: 4 (rising)
  analytic (token -> amplitude | phase | frequency), latency 15 tokens:
    12             amp=  0.47 phase= -1.57 freq= +0.00
    95             amp=  0.66 phase= -0.82 freq= +0.75
    480            amp=  0.84 phase= -0.41 freq= +0.40
    1900           amp=  1.11 phase= +0.39 freq= +0.80
    510            amp=  0.94 phase= +1.18 freq= +0.79
    88             amp=  1.01 phase= +1.91 freq= +0.73
    11             amp=  1.06 phase= -3.05 freq= +1.33
    102            amp=  0.84 phase= -1.67 freq= +1.38
    455            amp=  0.79 phase= -0.88 freq= +0.79
    ... (+21 more tokens; raise --limit)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::flow::{Signal, analytic};

let text = b"12 95 480 1900 510 88 11 102 455 2010 480 97 14 90 470 1850 530 85 12 99 490 1980 500 92 13 96 460 1930 520 90
";
let field = analytic(&trex::tokutil::lex_sig(text), text, Signal::Magnitude);
assert_eq!(field.latency, 15);
let steps = &field.frequency[3..15];
let average = steps.iter().sum::<f32>() / steps.len() as f32;
assert_eq!((std::f32::consts::TAU / average).round(), 6.0);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import math
>>> wave = trex.axes.flow(path="week.txt", analytic=True)
>>> wave.latency, len(wave.analytic)
(15, 15)
>>> steps = [frame.frequency for frame in wave.analytic[3:]]
>>> round(2 * math.pi / (sum(steps) / len(steps)))
6
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $steps = (Measure-TrexFlow -Path ./week.txt -Analytic).Analytic | Select-Object -Skip 3 | Measure-Object Frequency -Average
PS> [Math]::Round(2 * [Math]::PI / $steps.Average)
6
```
{{< /tab >}}
{{< /tabs >}}

| Column | Meaning |
|---|---|
| `amp` | How far the values go up and down, as a power of ten. |
| `phase` | The place in the wave, from -3.14 to 3.14. It is near 0 at the highest value. |
| `freq` | How far the phase moves per token. 6.28 divided by it is the length of the wave in tokens. |

Here the average of `freq` gives a wave of 6 values, which is one day. A result needs the next 15 tokens too. The last 15 tokens
of a file therefore have only a dash.

## Options

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--signal S` | `signal=` | `-Signal` | The value to follow. |
| `--window N` | `window=` | `-Window` | The number of tokens in the average. |
| `--steady-band B` | `steady_band=` | `-SteadyBand` | The largest slope that counts as steady. |
| `--field` | `detail=True` | `-Detail` | Adds every token. |
| `--reversals` | `reversals` | `Reversals` | The turning points. Python and PowerShell always return them. |
| `--analytic` | `analytic=True` | `-Analytic` | Adds the wave. |

[Axis commands](../../cli/axis-commands/) has the options that most axes have.

## Fields of the report

The names in PowerShell are the same in Pascal case, such as `PeakMomentum`:

| Field | Contents |
|---|---|
| `signal`, `grain`, `layer` | What the report follows, and its units. |
| `tokens`, `units` | The number of tokens, and of values. |
| `peak_momentum` | The place with the longest rise or fall. |
| `reversals` | The turning points. |
| `frames` | One item for each value: `offset`, `text`, `slope`, `direction` and `momentum`. |
| `analytic` | One item for each value with a result: `offset`, `text`, `amplitude`, `phase` and `frequency`. |
| `latency` | The number of values at the end without a result. |

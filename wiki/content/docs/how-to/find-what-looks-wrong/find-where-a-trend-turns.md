---
title: Find where a trend turns
linkTitle: Find where a trend turns
weight: 2
aliases:
  - /docs/how-to/find-where-a-trend-turns/
---

A queue grows, and later it shrinks. An alert with a fixed limit shows that the queue is long, but it
does not show whether the queue is still growing. This guide finds the direction of a series of numbers,
and the place where the direction changes.

## The table

A job queue records its length every ten minutes:

```console
$ cat queue.csv
time,queue
08:00,12
08:10,15
08:20,19
08:30,26
08:40,38
08:50,41
09:00,33
09:10,24
09:20,17
09:30,13
```

The queue grows until 08:50 and shrinks after that.

## Reading the whole table finds too much

`trex flow` finds out whether the numbers of a file rise or fall, and counts how often the direction
changes:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex flow queue.csv
trex flow (signal magnitude): 101 bytes, 33 tokens, 21 reversal(s)
  peak momentum: 2 (rising)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::flow::{Signal, analyze_bytes};

let table = b"time,queue
08:00,12
08:10,15
08:20,19
08:30,26
08:40,38
08:50,41
09:00,33
09:10,24
09:20,17
09:30,13
";
assert_eq!(analyze_bytes(table, Signal::Magnitude).reversals.len(), 21);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex, trex.axes
>>> len(trex.axes.flow(path="queue.csv").reversals)
21
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexFlow -Path ./queue.csv).Reversals.Count
21
```
{{< /tab >}}
{{< /tabs >}}

It reports 21 changes of direction in a table with only one. The command uses every token in order,
also the times and the commas. So you must extract the numbers from the table first.

## Extract one column, then find its trend

The pattern matches one row and saves the number in the second column. `--format` prints only that
number:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '^ \T "," \N:depth' queue.csv --format '${depth}'
12
15
19
26
38
41
33
24
17
13
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let table = "time,queue
08:00,12
08:10,15
08:20,19
08:30,26
08:40,38
08:50,41
09:00,33
09:10,24
09:20,17
09:30,13
";
let row = trex::parse(r#"^ \T "," \N:depth"#).expect("valid pattern");
let number = trex::Template::parse_report("${depth}", &row.capture_names()).expect("valid template");
let found = trex::captures(&row, table.as_bytes(), &trex::scan(&row, table.as_bytes()));
let depth: Vec<String> = found.iter().map(|m| number.render(m, table.as_bytes())).collect();
assert_eq!(depth, ["12", "15", "19", "26", "38", "41", "33", "24", "17", "13"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> table = open("queue.csv").read()
>>> depth = [m["depth"] for m in trex.Pattern(r'^ \T "," \N:depth').scan(table)]
>>> depth
['12', '15', '19', '26', '38', '41', '33', '24', '17', '13']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $depth = Select-TrexMatch '^ \T "," \N:depth' -Path ./queue.csv -Format '${depth}'
PS> $depth -join ' '
12 15 19 26 38 41 33 24 17 13
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `^` | Starts the match at the beginning of a line. |
| `\T` | Matches a time, such as `08:00`. The header has no time, so it does not match. |
| `","` | Matches the comma. |
| `\N:depth` | Matches a number and saves it under the name `depth`. |
| `${depth}` | Prints the saved number, one on each line. |

Then find the trend of these numbers. On the command line, `> depth.txt` saves them in a file first:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '^ \T "," \N:depth' queue.csv --format '${depth}' > depth.txt
$ trex flow depth.txt --field --reversals
trex flow (signal magnitude): 30 bytes, 10 tokens, 1 reversal(s)
  peak momentum: 6 (rising)
  per-token (token -> slope | direction | momentum):
    12             slope=  +0.00 --   mom=0
    15             slope=  +0.10 up   mom=1
    19             slope=  +0.10 up   mom=2
    26             slope=  +0.11 up   mom=3
    38             slope=  +0.13 up   mom=4
    41             slope=  +0.11 up   mom=5
    33             slope=  +0.06 up   mom=6
    24             slope=  -0.01 --   mom=0
    17             slope=  -0.09 down mom=1
    13             slope=  -0.12 down mom=2
  reversals (1):
    @    24  17 13
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::flow::{Signal, analyze_bytes};

let table = "time,queue
08:00,12
08:10,15
08:20,19
08:30,26
08:40,38
08:50,41
09:00,33
09:10,24
09:20,17
09:30,13
";
let text = table.as_bytes();
let row = trex::parse(r#"^ \T "," \N:depth"#).expect("valid pattern");
let mut depth = Vec::new();
for m in trex::captures(&row, text, &trex::scan(&row, text)) {
    depth.extend_from_slice(m.group("depth", text).expect("a saved number"));
    depth.push(b'\n');
}
let trend = analyze_bytes(&depth, Signal::Magnitude);
assert_eq!(trend.reversals, [24]);
assert_eq!(&depth[24..26], b"17");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trend = trex.axes.flow(" ".join(depth), detail=True)
>>> for f in trend.frames:
...     print(f.text, f.direction, f.momentum)
12 steady 0
15 rising 1
19 rising 2
26 rising 3
38 rising 4
41 rising 5
33 rising 6
24 steady 0
17 falling 1
13 falling 2
>>> [f.text for f in trend.reversals]
['17']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $trend = Measure-TrexFlow ($depth -join ' ') -Detail
PS> $trend.Frames | Select-Object Text, Slope, Direction, Momentum | Format-Table

Text Slope Direction Momentum
---- ----- --------- --------
12    0.00    Steady        0
15    0.10    Rising        1
19    0.10    Rising        2
26    0.11    Rising        3
38    0.13    Rising        4
41    0.11    Rising        5
33    0.06    Rising        6
24   -0.01    Steady        0
17   -0.09   Falling        1
13   -0.12   Falling        2

PS> $trend.Reversals.Text
17
```
{{< /tab >}}
{{< /tabs >}}

On the command line, `--field` prints a line for each value, and `--reversals` lists the places where the
direction changes.

### How to read the output

| Column | What it is |
|---|---|
| `slope` | The average change over the four values that end here, in powers of ten. |
| `up`, `down` or `--` | The direction: rising, falling or steady. |
| `mom` | The momentum: how many values in a row have the same direction. |

The queue is longest at 41. The next value, 33, is lower, but its slope is still positive, because
the slope is an average over the last four values. At 24 the average is close to zero, so the
direction is steady. At 17 it is negative. That is the first falling value after a rise, so TREX
reports the turn there, three values after the longest queue.

## Choose how soon a turn is reported

| Option | What it does |
|---|---|
| `--window 2` | Averages two values. A turn is reported sooner, but one unusual value can cause a false one. |
| `--window 4` | Averages four values. This is the default. |
| `--window 8` | Averages eight values. Short changes are ignored, and a short series can have no turn. |

With `--window 2` the turn in the queue is reported one value earlier, at 24:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex flow depth.txt --window 2 --reversals
trex flow (signal magnitude): 30 bytes, 10 tokens, 1 reversal(s)
  peak momentum: 5 (rising)
  reversals (1):
    @    21  24 17 13
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::flow::{FlowConfig, Signal, analyze_with};

let depth = b"12
15
19
26
38
41
33
24
17
13
";
let sooner = FlowConfig { window: 2, ..FlowConfig::default() };
let trend = analyze_with(&trex::tokutil::lex_sig(depth), depth, Signal::Magnitude, &sooner);
assert_eq!(trend.reversals, [21]);
assert_eq!(&depth[21..23], b"24");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [turn.text for turn in trex.axes.flow(" ".join(depth), window=2).reversals]
['24']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexFlow ($depth -join ' ') -Window 2).Reversals.Text
24
```
{{< /tab >}}
{{< /tabs >}}

## A second example: when errors start to increase

This file has the number of errors in each minute, starting at 14:00:

```console
$ cat errors.txt
30
31
30
32
31
33
45
70
120
240
480
900
```

With a limit of 500 errors, an alert comes only in the last minute. The trend shows the increase four
minutes earlier:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex flow errors.txt --field
trex flow (signal magnitude): 40 bytes, 12 tokens, 0 reversal(s)
  peak momentum: 5 (rising)
  per-token (token -> slope | direction | momentum):
    30             slope=  +0.00 --   mom=0
    31             slope=  +0.01 --   mom=0
    30             slope=  +0.00 --   mom=0
    32             slope=  +0.01 --   mom=0
    31             slope=  +0.00 --   mom=0
    33             slope=  +0.01 --   mom=0
    45             slope=  +0.04 --   mom=0
    70             slope=  +0.08 up   mom=1
    120            slope=  +0.15 up   mom=2
    240            slope=  +0.22 up   mom=3
    480            slope=  +0.26 up   mom=4
    900            slope=  +0.28 up   mom=5
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::flow::{Signal, analyze_bytes};

let errors = "30
31
30
32
31
33
45
70
120
240
480
900
";
let trend = analyze_bytes(errors.as_bytes(), Signal::Magnitude);
let minute = trend.frames.iter().position(|f| f.direction > 0);
assert_eq!(minute, Some(7));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trend = trex.axes.flow(open("errors.txt").read(), detail=True)
>>> minute = next(i for i, f in enumerate(trend.frames) if f.direction == "rising")
>>> minute, trend.frames[minute].text
(7, '70')
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $trend = Measure-TrexFlow -Path ./errors.txt -Detail
PS> $trend.Frames | Where-Object Direction -eq Rising | Select-Object -First 1 Text, Slope, Momentum

Text Slope Momentum
---- ----- --------
70    0.08        1
```
{{< /tab >}}
{{< /tabs >}}

The values around 30 go up and down a little and count as steady. The first rising value is 70, at
14:07. From there the momentum grows with every minute.

## Common mistakes

### Small changes count as steady

A slope between -0.05 and 0.05 counts as steady. The slope is a power of ten, so values that change by
only one or two percent are always steady:

```console
$ cat disk.txt
1000
1010
1025
1040
1060
1075
1060
1040
1020
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex flow disk.txt
trex flow (signal magnitude): 45 bytes, 9 tokens, 0 reversal(s)
  peak momentum: 0 (steady)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::flow::{Signal, analyze_bytes};

let disk = b"1000
1010
1025
1040
1060
1075
1060
1040
1020
";
assert!(analyze_bytes(disk, Signal::Magnitude).reversals.is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.axes.flow(path="disk.txt").reversals
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexFlow -Path ./disk.txt).Reversals.Count
0
```
{{< /tab >}}
{{< /tabs >}}

`--steady-band` sets a narrower range. With 0.002, TREX finds the turn:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex flow disk.txt --steady-band 0.002 --reversals
trex flow (signal magnitude): 45 bytes, 9 tokens, 1 reversal(s)
  peak momentum: 6 (rising)
  reversals (1):
    @    40  1020
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::flow::{FlowConfig, Signal, analyze_with};

let disk = b"1000
1010
1025
1040
1060
1075
1060
1040
1020
";
let narrow = FlowConfig { steady_band: 0.002, ..FlowConfig::default() };
let trend = analyze_with(&trex::tokutil::lex_sig(disk), disk, Signal::Magnitude, &narrow);
assert_eq!(trend.reversals, [40]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(turn.offset, turn.text) for turn in trex.axes.flow(path="disk.txt", steady_band=0.002).reversals]
[(40, '1020')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexFlow -Path ./disk.txt -SteadyBand 0.002).Reversals | Format-Table Offset, Text, Direction

Offset Text Direction
------ ---- ---------
    40 1020   Falling
```
{{< /tab >}}
{{< /tabs >}}

### The values have units

`95ms` is one token, a duration, and `trex flow` uses the length of its text, not its value. Print the
number without its unit in the first step: `--format '${took:value}'`.

## Next steps

- [Find unusual values](../find-unusual-values/) finds single values that are different from the others.
- [Extract fields](../../pull-out-data/extract-fields/) shows more ways to get a column from a table.
- [The flow axis](../../../reference/axes/flow/) in the reference explains every number and option.

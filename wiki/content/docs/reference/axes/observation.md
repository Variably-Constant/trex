---
title: Observation axis
linkTitle: Observation
weight: 80
---

The observation axis compares the text before each place with the text after it. It finds the places where the two sides are
different, because one kind of text ends there and another one starts.

Use it to find the end of a table, a message inside a data file, or a text that was pasted into another one. Here a sentence
comes after a table:

```console
$ cat export.txt
id,host,bytes
1,alpha,1024
2,beta,2048
The export finished without errors.
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex observe export.txt --contested
trex observe: 75 bytes, 4 contested point(s)
  peak observer-dependence: 0.53 at byte 38
  contested points (4):
    @    20  ...tes 1,alpha,1024 2,beta,...
    @    38  ...,beta,2048 The export fi...
    @    49  ...The export finished with...
    @    58  ...t finished without error...
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let field = trex::observation::analyze(b"id,host,bytes
1,alpha,1024
2,beta,2048
The export finished without errors.
");
assert_eq!(field.contested, [20, 38, 49, 58]);
assert_eq!((field.frames[38].disagreement * 100.0).round(), 53.0);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> report = trex.axes.observation(path="export.txt")
>>> report.peak.offset, round(report.peak.disagreement, 2)
(38, 0.53)
>>> [(place.offset, round(place.disagreement, 2)) for place in report.contested]
[(20, 0.25), (38, 0.53), (49, 0.4), (58, 0.27)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexObservation -Path ./export.txt).Peak | Format-List Offset, Disagreement

Offset       : 38
Disagreement : 0.5264722

PS> (Measure-TrexObservation -Path ./export.txt).Contested | Format-Table Offset, Disagreement

Offset Disagreement
------ ------------
    20         0.25
    38         0.53
    49         0.40
    58         0.27
```
{{< /tab >}}
{{< /tabs >}}

## Read the report

| In the report | Meaning |
|---|---|
| `4 contested point(s)` | The number of places where the two sides are different. |
| `peak observer-dependence: 0.53` | The largest difference, from 0 to 1. |
| `at byte 38` | The position of this place. It is the end of the last row. |
| `@ 20`, `@ 38` | The position of each place, and the text around it. |

The largest difference is at the end of the table. The other places have smaller differences, such as `alpha` in the table.

### How TREX compares the two sides

TREX takes the 32 characters before a place and the 32 characters after it. It puts them into five kinds: letters, digits, spaces,
signs and other bytes. Then it measures how mixed the kinds are. The number is 0 for one kind, and 1 if all kinds are equally
frequent.

`--field` prints these numbers. A long list is a selection of 24 to 36 places at equal distances, here every 3 bytes. Rust, Python and
PowerShell return every place:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex observe export.txt --field
trex observe: 75 bytes, 4 contested point(s)
  peak observer-dependence: 0.53 at byte 38
  vantage (causal | anticausal | centered | disagree), every 3 of 75 bytes:
    @     0  c=0.00 a=0.68 m=0.55 |d|=0.68
    @     3  c=0.35 a=0.71 m=0.50 |d|=0.36
    @     6  c=0.25 a=0.77 m=0.56 |d|=0.51
    @     9  c=0.31 a=0.75 m=0.64 |d|=0.43
    @    12  c=0.27 a=0.77 m=0.71 |d|=0.51
    @    15  c=0.57 a=0.71 m=0.68 |d|=0.14
    @    18  c=0.51 a=0.74 m=0.71 |d|=0.22
    @    21  c=0.51 a=0.70 m=0.73 |d|=0.19
    @    24  c=0.62 a=0.65 m=0.74 |d|=0.02
    @    27  c=0.69 a=0.59 m=0.77 |d|=0.10
    @    30  c=0.69 a=0.54 m=0.74 |d|=0.15
    @    33  c=0.69 a=0.46 m=0.73 |d|=0.23
    @    36  c=0.72 a=0.35 m=0.73 |d|=0.36
    @    39  c=0.76 a=0.23 m=0.68 |d|=0.53
    @    42  c=0.77 a=0.32 m=0.64 |d|=0.45
    @    45  c=0.77 a=0.34 m=0.53 |d|=0.43
    @    48  c=0.70 a=0.36 m=0.53 |d|=0.33
    @    51  c=0.73 a=0.35 m=0.44 |d|=0.38
    @    54  c=0.69 a=0.38 m=0.26 |d|=0.31
    @    57  c=0.64 a=0.42 m=0.31 |d|=0.21
    @    60  c=0.58 a=0.41 m=0.32 |d|=0.17
    @    63  c=0.53 a=0.47 m=0.35 |d|=0.06
    @    66  c=0.48 a=0.46 m=0.33 |d|=0.02
    @    69  c=0.35 a=0.59 m=0.36 |d|=0.24
    @    72  c=0.23 a=0.43 m=0.39 |d|=0.20
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let field = trex::observation::analyze(b"id,host,bytes
1,alpha,1024
2,beta,2048
The export finished without errors.
");
let frame = &field.frames[39];
assert_eq!(((frame.causal * 100.0).round(), (frame.anticausal * 100.0).round()), (76.0, 23.0));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> frame = trex.axes.observation(path="export.txt", detail=True).frames[39]
>>> round(frame.causal, 2), round(frame.anticausal, 2), round(frame.centered, 2), round(frame.disagreement, 2)
(0.76, 0.23, 0.68, 0.53)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexObservation -Path ./export.txt -Detail).Frames[39] | Format-List Offset, Causal, Anticausal, Disagreement

Offset       : 39
Causal       : 0.7605727
Anticausal   : 0.2341005
Disagreement : 0.5264722
```
{{< /tab >}}
{{< /tabs >}}

| Value | Meaning | At position 39 |
|---|---|---|
| `c=` | How mixed the text before the place is. | 0.76: the table has digits, letters and commas. |
| `a=` | How mixed the text after the place is. | 0.23: the sentence is mainly letters. |
| `m=` | How mixed the text around the place is. | 0.68. |
| `\|d\|=` | The difference between `c` and `a`. | 0.53. |

TREX compares how mixed the two sides are, and not which kinds they have. If only letters come before a change and only digits
after it, both numbers are 0 at the change itself. TREX then finds two places, about 16 characters before and after it.

## Choose the limits

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex observe export.txt --contested --contested-threshold 0.4
trex observe: 75 bytes, 1 contested point(s)
  peak observer-dependence: 0.53 at byte 38
  contested points (1):
    @    38  ...,beta,2048 The export fi...
$ trex observe export.txt --contested --contested-min-gap 16
trex observe: 75 bytes, 3 contested point(s)
  peak observer-dependence: 0.53 at byte 38
  contested points (3):
    @    20  ...tes 1,alpha,1024 2,beta,...
    @    38  ...,beta,2048 The export fi...
    @    58  ...t finished without error...
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::observation::{ObservationConfig, analyze_with};

let text = b"id,host,bytes
1,alpha,1024
2,beta,2048
The export finished without errors.
";
let strong = ObservationConfig { contested_threshold: 0.4, ..ObservationConfig::default() };
assert_eq!(analyze_with(text, &strong).contested, [38]);
let apart = ObservationConfig { contested_min_gap: 16, ..ObservationConfig::default() };
assert_eq!(analyze_with(text, &apart).contested, [20, 38, 58]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [place.offset for place in trex.axes.observation(path="export.txt", contested_threshold=0.4).contested]
[38]
>>> [place.offset for place in trex.axes.observation(path="export.txt", contested_min_gap=16).contested]
[20, 38, 58]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexObservation -Path ./export.txt -ContestedThreshold 0.4).Contested.Offset
38

PS> (Measure-TrexObservation -Path ./export.txt -ContestedMinGap 16).Contested.Offset -join ' '
20 38 58
```
{{< /tab >}}
{{< /tabs >}}

| Option | Default | How to choose it |
|---|---|---|
| `--contested-threshold` | 0.2 | The smallest difference. Use 0.4 to find only changes such as the end of a table. |
| `--contested-min-gap` | 8 | The smallest number of characters between two places. Use a higher number if one change makes several places. |

To choose the threshold, print the values with `--field`. Use a number between the values inside a normal part and the value at a
change.

## Compare tokens

`--grain` sets what TREX compares:

| Grain | The two sides have | Use it for |
|---|---|---|
| `byte` | 32 characters. This is the default. | Any text. |
| `token` | 32 tokens, such as words, numbers and signs. | Tables, lists and sentences. |
| `super` | 32 supertokens. These are groups of tokens such as calls and lists. | Long files with many statements. |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex observe export.txt --grain token --contested
trex observe (token grain): 75 bytes, 21 tokens, 1 contested point(s)
  peak observer-dependence: 0.29 at byte 34
  contested points (1):
    @    34  ...24 2,beta,2048 The expor...
$ trex observe export.txt --grain super --layer role --contested
trex observe (super grain): 75 bytes, 4 supertokens, 1 contested point(s)
  peak observer-dependence: 0.36 at byte 14
  contested points (1):
    @    14  ...ost,bytes 1,alpha,1024 2...
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::observation::{ObservationConfig, contested_supertokens, contested_tokens};

let text = b"id,host,bytes
1,alpha,1024
2,beta,2048
The export finished without errors.
";
let tokens = trex::tokutil::lex_sig(text);
assert_eq!(contested_tokens(&tokens, &ObservationConfig::default()), [34]);
let units = trex::supertoken::supertokens(text);
assert_eq!(contested_supertokens(&units, &ObservationConfig::default()), [14]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(place.offset, place.text) for place in trex.axes.observation(path="export.txt", grain="token").contested]
[(34, '2048')]
>>> [(place.offset, place.text) for place in trex.axes.observation(path="export.txt", grain="super", layer="role").contested]
[(14, '1,alpha,1024')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexObservation -Path ./export.txt -Grain Token).Contested | Format-Table Offset, Text

Offset Text
------ ----
    34 2048

PS> (Measure-TrexObservation -Path ./export.txt -Grain Super -Layer Role).Contested | Format-Table Offset, Text

Offset Text
------ ----
    14 1,alpha,1024
```
{{< /tab >}}
{{< /tabs >}}

With `token`, the only place is `2048`, the last value of the table. This grain is often the most exact one for tables.

With `super`, the place is the first row. Only a list is before it, but a list and a sentence are after it. [Units](../units/)
describes the option `--layer`.

## Conditions in a pattern

`@ambiguous` is a position at such a place. This search finds the end of the table:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@ambiguous:token .' export.txt -H
export.txt:3:8: "2048"
$ trex scan '@ambiguous:token>0.3 .' export.txt
no match
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "id,host,bytes
1,alpha,1024
2,beta,2048
The export finished without errors.
";
let found = |pattern: &str| -> Vec<&str> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, text.as_bytes()).iter().map(|span| &text[span.range()]).collect()
};
assert_eq!(found(r"@ambiguous:token ."), ["2048"]);
assert!(found(r"@ambiguous:token>0.3 .").is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> text = trex.read("export.txt")
>>> [m.text for m in trex.Pattern("@ambiguous:token .").scan(text)]
['2048']
>>> [m.text for m in trex.Pattern("@ambiguous:token>0.3 .").scan(text)]
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@ambiguous:token .' -Path ./export.txt -Raw
2048

PS> (Select-TrexMatch '@ambiguous:token>0.3 .' -Path ./export.txt | Measure-Object).Count
0
```
{{< /tab >}}
{{< /tabs >}}

| Condition | Matches |
|---|---|
| `@ambiguous` | A place where the characters are different. |
| `@ambiguous:token`, `@ambiguous:super` | A place where the tokens or the supertokens are different. |
| `@ambiguous>0.4` | A place with a difference of more than 0.4. Without a number, the limit is 0.2. |
| `@ambiguous:token>=0.3` | The same for tokens, with a difference of 0.3 or more. |

The place must be inside a token. A place at a space or at the end of a line matches nothing, so `@ambiguous:token` finds more in
short lines.

[Find where one text ends](../../../how-to/find-what-looks-wrong/find-where-one-text-ends/) takes the second text out of a file.

## Observation or spectral

| Question | Axis |
|---|---|
| Where does the text change? | Observation. It compares both sides, so it finds a change without a delay. |
| What kind of text is each part? | [Spectral](../spectral/). It gives each part a name, such as `code`. |

## Options

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--contested` | `contested` | `Contested` | The places. Python and PowerShell always return them. |
| `--field` | `detail=True` | `-Detail` | Adds the values at every place. |
| `--grain G` | `grain=` | `-Grain` | What is compared. |
| `--contested-threshold T` | `contested_threshold=` | `-ContestedThreshold` | The smallest difference. |
| `--contested-min-gap N` | `contested_min_gap=` | `-ContestedMinGap` | The smallest distance between two places, for the grain `byte`. |

[Axis commands](../../cli/axis-commands/) has the options that most axes have.

## Fields of the report

The names in PowerShell are the same in Pascal case, such as `Contested`:

| Field | Contents |
|---|---|
| `length`, `grain`, `layer` | The size of the input, and the options of this report. |
| `units` | The number of characters, tokens or supertokens. |
| `peak` | The place with the largest difference. |
| `contested`, `frames` | One item for each place. |

Each place has `offset`, `text`, `causal`, `anticausal`, `centered` and `disagreement`.

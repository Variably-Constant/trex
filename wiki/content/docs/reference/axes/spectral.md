---
title: Spectral axis
linkTitle: Spectral
weight: 10
---

The spectral axis measures the bytes of a file and not its words. It shows what kind of text each part is, how mixed the
characters are, and whether the bytes repeat at a fixed distance.

Use it to find program code inside a text, a password in a settings file, or the length of a record in a file without line ends.
In this mail, line 3 is program code:

```console
$ cat mail.txt
Hello Ben, the nightly report lists every host that answered and the time that
each one needed. The server stops at the end of this loop:
for(i=1;i<n;i++){a[i]=(b[j]*c[k]+d[i-1])>>2;if(a[i]>m){m=a[i];k=i;}}
Please look at it before the next report starts, so that the morning shift has
fresh numbers. Thank you and have a good day.
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex spectral mail.txt
trex spectral: 332 bytes, 21 frames (hop 16), 2 change-points
  entropy   min 0.53  mean 0.67  max 0.79  (normalized bits/byte)
  period    none detected (no strong byte-periodicity)
  texture timeline (merged regions, cut at change-points):
    [       0..144     ] prose  H=0.62 per=0 nov=1.00
    [     144..212     ] code   H=0.77 per=0 nov=1.00
    [     212..332     ] prose  H=0.69 per=0 nov=1.00
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::spectral::{Texture, analyze, regions};

let field = analyze(b"Hello Ben, the nightly report lists every host that answered and the time that
each one needed. The server stops at the end of this loop:
for(i=1;i<n;i++){a[i]=(b[j]*c[k]+d[i-1])>>2;if(a[i]>m){m=a[i];k=i;}}
Please look at it before the next report starts, so that the morning shift has
fresh numbers. Thank you and have a good day.
");
assert_eq!(field.boundaries, [144, 212]);
assert_eq!(regions(&field), [(0, 144, Texture::Prose), (144, 212, Texture::Code), (212, 332, Texture::Prose)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> report = trex.axes.spectral(path="mail.txt")
>>> [(part.texture, part.offset, part.length) for part in report.timeline]
[('prose', 0, 144), ('code', 144, 68), ('prose', 212, 120)]
>>> round(report.entropy_minimum, 2), round(report.entropy_mean, 2), round(report.entropy_maximum, 2)
(0.53, 0.67, 0.79)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $report = Measure-TrexSpectral -Path ./mail.txt
PS> $report.Timeline | Format-Table Offset, Length, Texture, Entropy

Offset Length Texture Entropy
------ ------ ------- -------
     0    144   Prose    0.62
   144     68    Code    0.77
   212    120   Prose    0.69
```
{{< /tab >}}
{{< /tabs >}}

## Read the report

| In the report | Meaning |
|---|---|
| `332 bytes` | The size of the file. |
| `21 frames (hop 16)` | TREX records its measurements every 16 bytes. One record is a frame. |
| `2 change-points` | The number of places where the [kind of text changes](#where-the-kind-changes). |
| `entropy min 0.53 mean 0.67 max 0.79` | How [mixed the characters](#mixed-characters) are. |
| `period` | The distance at which the [bytes repeat](#records-of-a-fixed-length). |
| `[144..212] code` | One part of the file: its start, its end and its kind. |
| `H`, `per` | The entropy and the period of this part. |
| `nov` | The novelty: 1.00 if no four bytes in a row occur twice. It is lower if the text repeats. |

A part starts a few characters late, because TREX must read some characters of a new kind first. Line 3 starts at 138, and the
part with code starts at 144.

### Each measurement

`--bands` prints the frames. The five numbers are the shares of digits, letters, spaces, signs and other bytes:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex spectral mail.txt --bands --limit 11
trex spectral: 332 bytes, 21 frames (hop 16), 2 change-points
  entropy   min 0.53  mean 0.67  max 0.79  (normalized bits/byte)
  period    none detected (no strong byte-periodicity)
  per-hop frames (medium-clock mix [digit alpha space punct high]):
    @      15  [0.00 0.29 0.08 0.03 0.00]  H=0.53 per=  0 nov=1.00 prose
    @      31  [0.00 0.52 0.10 0.02 0.00]  H=0.61 per=  0 nov=1.00 prose
    @      47  [0.00 0.63 0.14 0.01 0.00]  H=0.63 per=  0 nov=1.00 prose
    @      63  [0.00 0.73 0.13 0.01 0.00]  H=0.66 per=  0 nov=1.00 prose
    @      79  [0.00 0.74 0.18 0.00 0.00]  H=0.63 per=  0 nov=1.00 prose
    @      95  [0.00 0.74 0.18 0.03 0.00]  H=0.61 per=  0 nov=1.00 prose
    @     111  [0.00 0.79 0.16 0.02 0.00]  H=0.62 per=  0 nov=1.00 prose
    @     127  [0.00 0.75 0.22 0.01 0.00]  H=0.60 per=  0 nov=1.00 prose
    @     143  [0.00 0.72 0.18 0.09 0.00]  H=0.67 per=  0 nov=1.00 prose
    @     159  [0.02 0.56 0.11 0.31 0.00]  H=0.74 per=  0 nov=1.00 code
    @     175  [0.04 0.48 0.07 0.40 0.00]  H=0.79 per=  0 nov=1.00 code
    ... (+10 more frames; raise --limit)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let field = trex::spectral::analyze(b"for(i=1;i<n;i++){a[i]=(b[j]*c[k]+d[i-1])>>2;if(a[i]>m){m=a[i];k=i;}}");
let [digits, letters, spaces, signs, other] = field.frames[3].texture_mix();
assert!(signs > letters && letters > digits && spaces == 0.0 && other == 0.0);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> frames = trex.axes.spectral(path="mail.txt", detail=True).frames
>>> [(frame.offset, frame.texture, [round(share, 2) for share in frame.mix]) for frame in frames[8:11]]
[(143, 'prose', [0.0, 0.72, 0.18, 0.09, 0.0]), (159, 'code', [0.02, 0.56, 0.11, 0.31, 0.0]), (175, 'code', [0.04, 0.48, 0.07, 0.4, 0.0])]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSpectral -Path ./mail.txt -Detail).Frames | Select-Object -Skip 8 -First 3 | Format-Table Offset, Texture, Entropy

Offset Texture Entropy
------ ------- -------
   143   Prose    0.67
   159    Code    0.74
   175    Code    0.79
```
{{< /tab >}}
{{< /tabs >}}

The share of signs is 0.09 before the code and 0.40 in the code. This is why the kind changes from `prose` to `code`.

## Kinds of text

| Kind | Contents |
|---|---|
| `prose` | Sentences: many letters and few signs. |
| `code` | Program code: many signs, and also letters. |
| `math` | Signs and digits, and few letters. |
| `data` | Very mixed characters, such as encoded data, or bytes that are not text. |
| `mixed` | No clear kind. |

The letters of all scripts count as letters, so a Greek or Japanese sentence is also `prose`.

`--classify` compares also the [form of the rows](../shape/), so it can find a table:

```console
$ cat stock.csv
item,count,price
apples,12,1.25
pears,1200,0.75
plums,7,12.50
figs,450,3.00
dates,3,9.10
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex spectral stock.csv --classify
trex spectral (region classification: shape x spectral): 89 bytes, 1 regions
    [       0..89      ] table(p5)  item,count,price apples,12,1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::shape::{RegionKind, classified_regions};

let text = b"item,count,price
apples,12,1.25
pears,1200,0.75
plums,7,12.50
figs,450,3.00
dates,3,9.10
";
assert_eq!(classified_regions(text), [(0, 89, RegionKind::Table(5))]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(part.kind, part.period) for part in trex.axes.spectral(path="stock.csv", classify=True).regions]
[('table', 5)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSpectral -Path ./stock.csv -Classify).Regions | Format-Table Offset, Length, Kind, Period

Offset Length  Kind Period
------ ------  ---- ------
     0     89 Table      5
```
{{< /tab >}}
{{< /tabs >}}

`p5` is the number of tokens in one row. With `--classify`, the kinds are `prose`, `code`, `table`, `blob` for encoded data,
`numeric` for numbers, and `mixed`.

[Find code inside text](../../../how-to/find-what-looks-wrong/find-code-inside-text/) and
[Find tables](../../../how-to/pull-out-data/find-tables/) use these kinds with whole folders.

## Where the kind changes

`--segment` prints the positions. A lower `--cp-threshold` finds weaker changes, and finds a strong change some bytes earlier:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex spectral mail.txt --segment
trex spectral: 332 bytes, 21 frames (hop 16), 2 change-points
  entropy   min 0.53  mean 0.67  max 0.79  (normalized bits/byte)
  period    none detected (no strong byte-periodicity)
  change-points (2):
    144 212
$ trex spectral mail.txt --segment --cp-threshold 2
trex spectral: 332 bytes, 21 frames (hop 16), 2 change-points
  entropy   min 0.53  mean 0.67  max 0.79  (normalized bits/byte)
  period    none detected (no strong byte-periodicity)
  change-points (2):
    137 213
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::spectral::{SpectralConfig, analyze_with};

let text = b"Hello Ben, the nightly report lists every host that answered and the time that
each one needed. The server stops at the end of this loop:
for(i=1;i<n;i++){a[i]=(b[j]*c[k]+d[i-1])>>2;if(a[i]>m){m=a[i];k=i;}}
Please look at it before the next report starts, so that the morning shift has
fresh numbers. Thank you and have a good day.
";
assert_eq!(analyze_with(text, &SpectralConfig::default()).boundaries, [144, 212]);
let config = SpectralConfig { cp_threshold: 2.0, ..SpectralConfig::default() };
assert_eq!(analyze_with(text, &config).boundaries, [137, 213]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.axes.spectral(path="mail.txt").change_points
[144, 212]
>>> trex.axes.spectral(path="mail.txt", cp_threshold=2).change_points
[137, 213]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSpectral -Path ./mail.txt).ChangePoints -join ' '
144 212

PS> (Measure-TrexSpectral -Path ./mail.txt -CpThreshold 2).ChangePoints -join ' '
137 213
```
{{< /tab >}}
{{< /tabs >}}

| Option | Default | How to choose it |
|---|---|---|
| `--cp-threshold` | 4 | How strong a change must be, compared with the usual changes before it. Use 2 or 3 for weaker changes, and 6 for only the strongest. |
| `--cp-floor` | 0.05 | The smallest change that counts in a part that never varies, such as a long line of zeros. Use a higher number if such a part has false changes. |
| `--cp-min-gap` | 4 | The smallest number of bytes between two places. |

`--record texture` divides a text at these places. See [Record units](../../records/record-units/).

## Mixed characters

The entropy is a number from 0 to 1. It shows how mixed the characters are:

| Text | Entropy |
|---|---|
| One repeated character | 0. |
| Sentences | About 0.6. |
| Program code | About 0.75. |
| Passwords, keys and packed data | 0.8 or more. |

This makes it possible to find a key without its name. The default command finds the line with the key in this file:

```console
$ cat app.env
NAME=shop
REGION=eu-central-1
API_KEY=q7Rz0LwX4vT9sYb2NcJ8uKd5HfGm3PaE6iVtBxQo1ZyWlCrS
DEBUG=false
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\F{entropy>0.8}' app.env
trex: each line is read alone here, and \F depends on other lines; to read whole files, give --spans
API_KEY=q7Rz0LwX4vT9sYb2NcJ8uKd5HfGm3PaE6iVtBxQo1ZyWlCrS
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "NAME=shop
REGION=eu-central-1
API_KEY=q7Rz0LwX4vT9sYb2NcJ8uKd5HfGm3PaE6iVtBxQo1ZyWlCrS
DEBUG=false
";
let mixed = trex::parse(r"\F{entropy>0.8}").expect("valid pattern");
let lines: Vec<&str> = text.lines().filter(|line| trex::is_match(&mixed, line.as_bytes())).collect();
assert_eq!(lines, ["API_KEY=q7Rz0LwX4vT9sYb2NcJ8uKd5HfGm3PaE6iVtBxQo1ZyWlCrS"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> mixed = trex.Pattern(r"\F{entropy>0.8}")
>>> [line.strip() for line in open("app.env") if mixed.scan(line)]
['API_KEY=q7Rz0LwX4vT9sYb2NcJ8uKd5HfGm3PaE6iVtBxQo1ZyWlCrS']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./app.env | Where-Object { Test-TrexMatch '\F{entropy>0.8}' $_ }
API_KEY=q7Rz0LwX4vT9sYb2NcJ8uKd5HfGm3PaE6iVtBxQo1ZyWlCrS
```
{{< /tab >}}
{{< /tabs >}}

TREX measures the entropy of the last 64 bytes. The message means that the default command compares each line alone, which
is right for this search. Over the complete file, the line after the key also matches, because the last 64 bytes still
include the key. To search the complete file, name the kind of token too:
`trex scan '[\{base64} && \F{entropy>0.8}]' app.env`.

To choose the number, print the entropy with `--bands` for a normal file, and use a number above its largest value.

## Records of a fixed length

`staff.dat` is an export from an old program. Each record has 20 bytes, and there are no line ends. It starts with
`0000ALICE     NY20120001BOB       CA2019`. The report finds the length:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex spectral staff.dat
trex spectral: 1200 bytes, 75 frames (hop 16), 0 change-points
  entropy   min 0.46  mean 0.59  max 0.64  (normalized bits/byte)
  period    20@0.79
  texture timeline (merged regions, cut at change-points):
    [       0..1200    ] mixed  H=0.59 per=20 nov=0.49
$ trex scan '\F{period=20}' staff.dat --count-matches
35
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = std::fs::read("tests/documented/staff.dat").expect("the file is read");
let field = trex::spectral::analyze(&text);
let strongest = field.frames.iter().max_by(|a, b| a.period_strength.total_cmp(&b.period_strength)).expect("a frame");
assert_eq!(strongest.period, 20);

let repeated = trex::parse(r"\F{period=20}").expect("valid pattern");
assert_eq!(trex::scan(&repeated, &text).len(), 35);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(period.period, round(period.strength, 2)) for period in trex.axes.spectral(path="staff.dat").periods]
[(20, 0.79)]
>>> len(trex.Pattern(r"\F{period=20}").scan(trex.read("staff.dat")))
35
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSpectral -Path ./staff.dat).Periods | Format-Table Period, Strength

Period Strength
------ --------
    20     0.79

PS> (Select-TrexMatch '\F{period=20}' -Path ./staff.dat | Measure-Object).Count
35
```
{{< /tab >}}
{{< /tabs >}}

`20@0.79` is a distance of 20 bytes with a strength of 0.79. The strength is 1.00 if all bytes repeat. TREX finds distances from 2
to 128 bytes, and it needs the first 512 bytes to find one. The matches of `\F{period=20}` start after them.

## Conditions in a pattern

This search finds the code in the mail, and the tokens at which the kind of text changes:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\F{texture:code}+' mail.txt -H
mail.txt:3:7: "1;i<n;i++){a[i]=(b[j]*c[k]+d[i-1])>>2;if(a[i]>m){m=a[i];k=i;}}\nPlease look at it"
$ trex scan '\F{onset}' mail.txt -H
mail.txt:3:7: "1"
mail.txt:4:1: "Please"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "Hello Ben, the nightly report lists every host that answered and the time that
each one needed. The server stops at the end of this loop:
for(i=1;i<n;i++){a[i]=(b[j]*c[k]+d[i-1])>>2;if(a[i]>m){m=a[i];k=i;}}
Please look at it before the next report starts, so that the morning shift has
fresh numbers. Thank you and have a good day.
";
let onset = trex::parse(r"\F{onset}").expect("valid pattern");
let tokens: Vec<&str> = trex::scan(&onset, text.as_bytes()).iter().map(|span| &text[span.range()]).collect();
assert_eq!(tokens, ["1", "Please"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> mail = trex.read("mail.txt")
>>> [m.text for m in trex.Pattern(r"\F{texture:code}+").scan(mail)]
['1;i<n;i++){a[i]=(b[j]*c[k]+d[i-1])>>2;if(a[i]>m){m=a[i];k=i;}}\nPlease look at it']
>>> [m.text for m in trex.Pattern(r"\F{onset}").scan(mail)]
['1', 'Please']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\F{texture:code}+' -Path ./mail.txt -Raw
1;i<n;i++){a[i]=(b[j]*c[k]+d[i-1])>>2;if(a[i]>m){m=a[i];k=i;}}
Please look at it

PS> Select-TrexMatch '\F{onset}' -Path ./mail.txt -Raw
1
Please
```
{{< /tab >}}
{{< /tabs >}}

| Condition | Matches a token |
|---|---|
| `\F{texture:code}` | In a part with this kind of text. The other names are `prose`, `math` and `data`. |
| `\F{entropy>0.8}`, `\F{entropy<0.3}` | In a part with a higher or lower entropy. |
| `\F{period=20}` | In a part that repeats every 20 bytes. |
| `\F{period}` | In a part that repeats at any distance. |
| `\F{onset}` | At which the kind of text changes. |

## Measure each unit

`--grain super --layer line` measures each line:

```console
$ cat lines.txt
================================
the quick brown fox jumps over
x7QzLp3vKd9wRt5yBn2mHs8cJf4gVa6e
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex spectral lines.txt --grain super --layer line
trex spectral (super grain, line layer): 97 bytes, 3 supertokens, 7 frames (hop 16), 1 change-points
  entropy   min 0.00  mean 0.48  max 0.88  (normalized bits/byte)
  period    none detected (no strong byte-periodicity)
  texture timeline (merged regions, cut at change-points):
    [       0..32      ] mixed  H=0.00 per=0 nov=0.06
    [      32..97      ] code   H=0.68 per=0 nov=1.00
  each supertoken over its tile (tokens, mean entropy, strongest period), all 3:
    @     0  ============== n=32   H=0.00 per=  0 strength=0.00
    @    33  the quick brow n=6    H=0.44 per=  0 strength=0.00
    @    64  x7QzLp3vKd9wRt n=1    H=0.81 per=  0 strength=0.00
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::profile::{AxisCtx, SpectralProfile, fold_tiles};
use trex::supertoken::{TextLayer, text_units};

let text = b"================================
the quick brown fox jumps over
x7QzLp3vKd9wRt5yBn2mHs8cJf4gVa6e
";
let tokens = trex::lexer::lex(text);
let lines = text_units(&tokens, text, TextLayer::Lines);
let field = trex::spectral::analyze(text);
let measured = AxisCtx { spectral: Some(&field), ..AxisCtx::new(text) };
let units: Vec<SpectralProfile> = fold_tiles(&lines, &tokens, text.len(), &measured);
let entropy: Vec<f32> = units.iter().map(|unit| (unit.mean_entropy() * 100.0).round() / 100.0).collect();
assert_eq!(entropy, [0.0, 0.44, 0.81]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for unit in trex.axes.spectral(path="lines.txt", grain="super", layer="line").supertokens:
...     print(round(unit.mean_entropy, 2), unit.text)
0.0 ================================
0.44 the quick brown fox jumps over
0.81 x7QzLp3vKd9wRt5yBn2mHs8cJf4gVa6e
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSpectral -Path ./lines.txt -Grain Super -Layer Line).Supertokens | Format-Table MeanEntropy, Text

MeanEntropy Text
----------- ----
       0.00 ================================
       0.44 the quick brown fox jumps over
       0.81 x7QzLp3vKd9wRt5yBn2mHs8cJf4gVa6e
```
{{< /tab >}}
{{< /tabs >}}

`H` is the average entropy of the line. [The units of
`--grain super`](../../cli/axis-commands/#the-units-of---grain-super) lists the other units.

## Options

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--bands` | `detail=True` | `-Detail` | Adds the frames. |
| `--segment` | `change_points` | `ChangePoints` | The places where the kind changes. Python and PowerShell always return them. |
| `--timeline` | `timeline` | `Timeline` | The parts, also with `--segment` or `--bands`. |
| `--classify` | `classify=True` | `-Classify` | Adds the parts with tables. |
| `--cp-threshold K` | `cp_threshold=` | `-CpThreshold` | How strong a change must be. |
| `--cp-floor F` | `cp_floor=` | `-CpFloor` | The smallest change that counts. |
| `--cp-min-gap N` | `cp_min_gap=` | `-CpMinGap` | The smallest distance between two changes. |
| `--json` | `to_dict()` | `ConvertTo-Json` | The complete report as JSON. |

[Axis commands](../../cli/axis-commands/) has the options that most axes have. This axis reads bytes, so it accepts no
declarations.

## Fields of the report

The names in PowerShell are the same in Pascal case, such as `ChangePoints`:

| Field | Contents |
|---|---|
| `length`, `hop` | The size of the input, and the distance between two frames. |
| `change_points` | The positions where the kind changes. |
| `entropy_minimum`, `entropy_mean`, `entropy_maximum` | The smallest, the average and the largest entropy. |
| `periods` | The distances at which bytes repeat: `period` and `strength`. |
| `timeline` | One item for each part: `offset`, `length`, `texture`, `entropy`, `period` and `novelty`. |
| `regions` | With `classify`, one item for each part: `offset`, `length`, `kind` and `period`. |
| `frames` | One item for each frame: `offset`, `texture`, `entropy`, `period`, `novelty` and `mix`. |
| `supertokens` | One item for each unit: `offset`, `text`, `tokens`, `mean_entropy`, `period` and `period_strength`. |

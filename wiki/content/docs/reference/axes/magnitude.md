---
title: Magnitude axis
linkTitle: Magnitude
weight: 50
---

The magnitude axis gives each token a size. The size of a number is its power of ten: 30 has the size 1.48, 1000 has 3, and
5000000000 has 9.70. The number 5000000000 is a million times as large as 5000, and its size is only 6 more.

Use it to find a value that does not fit among the others, such as a wrong limit in a settings file:

```console
$ cat limits.ini
timeout = 30
retries = 5
max_upload = 5000000000
port = 8080
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex magnitude limits.ini --field
trex magnitude: 61 bytes, 12 tokens, total energy 142.8, 4 scale-jump(s)
  peak magnitude: 9.70 at '5000000000'
  per-token (token -> magnitude | gradient | energy):
    timeout        m=  2.81 dm= +0.00 E=    7.9
    =              m=  0.00 dm= -2.81 E=    7.9
    30             m=  1.48 dm= +1.48 E=   10.1
    retries        m=  2.81 dm= +1.33 E=   17.9
    =              m=  0.00 dm= -2.81 E=   17.9
    5              m=  0.70 dm= +0.70 E=   18.4
    max_upload     m=  3.32 dm= +2.62 E=   29.5
    =              m=  0.00 dm= -3.32 E=   29.5
    5000000000     m=  9.70 dm= +9.70 E=  123.5
    port           m=  2.00 dm= -7.70 E=  127.5
    =              m=  0.00 dm= -2.00 E=  127.5
    8080           m=  3.91 dm= +3.91 E=  142.8
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"timeout = 30
retries = 5
max_upload = 5000000000
port = 8080
";
let tokens = trex::tokutil::lex_sig(text);
let field = trex::magnitude::analyze(&tokens, text);
let largest = (0..tokens.len()).max_by(|&a, &b| field.frames[a].magnitude.total_cmp(&field.frames[b].magnitude)).expect("a token");
assert_eq!(&text[tokens[largest].span()], b"5000000000");
assert_eq!((field.frames[largest].magnitude * 100.0).round(), 970.0);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> report = trex.axes.magnitude(path="limits.ini", detail=True)
>>> report.peak.text, round(report.peak.magnitude, 2)
('5000000000', 9.7)
>>> [(frame.text, round(frame.magnitude, 2)) for frame in report.frames[:3]]
[('timeout', 2.81), ('=', 0.0), ('30', 1.48)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMagnitude -Path ./limits.ini -Detail).Frames | Select-Object -First 3 | Format-Table Text, Magnitude, Gradient, Energy

Text    Magnitude Gradient Energy
----    --------- -------- ------
timeout      2.81     0.00   7.88
=            0.00    -2.81   7.88
30           1.48     1.48  10.06

PS> (Measure-TrexMagnitude -Path ./limits.ini).Peak.Text
5000000000
```
{{< /tab >}}
{{< /tabs >}}

## Read the report

Every token has a size, not only the numbers:

| Token | Size | Example |
|---|---|---|
| Number | Its power of ten. Every way to write a number counts: `6.02e23`, `0x1F`, `1_000`. | `8080` is 3.91. |
| Value with a unit | The power of ten of its [value](#values-with-a-unit). | `5s` and `5000ms` are 3.70. |
| Word or other text | The base-2 logarithm of its length in bytes. | `port` has 4 bytes, so it is 2. |
| Single sign | Always 0. | `=` is 0. |

| In the report | Meaning |
|---|---|
| `m=` | The size. |
| `dm=` | The difference from the token before. |
| `E=` | The [energy](#places-with-many-large-values) of the last 16 tokens. |
| `peak magnitude` | The largest token. TREX prints the first 60 characters of a long one, and its length. |
| `4 scale-jump(s)` | The number of [jumps](#jumps-and-outliers). |

### Values with a unit

The size of a value does not depend on the unit in which it is written. TREX changes each kind of value into one unit first:

| Kind of value | Unit | Example |
|---|---|---|
| Duration | Milliseconds | `2s` is 2000 ms, so its size is 3.30. |
| Size of data | Bytes | `1.5MiB` is 1572864 bytes, so its size is 6.20. |
| Percentage, amount of money | The number as it is | `50%` is 1.70. |
| Quantity | One unit for each family, such as grams | `5 kg` and `5000g` are 3.70. |

Here one job is a hundred times as slow as the first one, and it is written in another unit:

```console
$ cat waits.log
job 1 took 20ms
job 2 took 35ms
job 3 took 2s
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\M{>3}' waits.log -H
waits.log:3:12: "2s"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "job 1 took 20ms
job 2 took 35ms
job 3 took 2s
";
let slow = trex::parse(r"\M{>3}").expect("valid pattern");
let found: Vec<&str> = trex::scan(&slow, log.as_bytes()).iter().map(|span| &log[span.range()]).collect();
assert_eq!(found, ["2s"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r"\M{>3}").scan(trex.read("waits.log"))]
['2s']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\M{>3}' -Path ./waits.log -Raw
2s
```
{{< /tab >}}
{{< /tabs >}}

## Conditions in a pattern

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\M{>5}' limits.ini -H
limits.ini:3:14: "5000000000"
$ trex scan '\N{mag>3}' limits.ini -H
limits.ini:3:14: "5000000000"
limits.ini:4:8: "8080"
$ trex scan '\N{mag<1}' limits.ini -H
limits.ini:2:11: "5"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "timeout = 30
retries = 5
max_upload = 5000000000
port = 8080
";
let found = |pattern: &str| -> Vec<&str> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, text.as_bytes()).iter().map(|span| &text[span.range()]).collect()
};
assert_eq!(found(r"\M{>5}"), ["5000000000"]);
assert_eq!(found(r"\N{mag>3}"), ["5000000000", "8080"]);
assert_eq!(found(r"\N{mag<1}"), ["5"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> text = trex.read("limits.ini")
>>> [m.text for m in trex.Pattern(r"\M{>5}").scan(text)]
['5000000000']
>>> [m.text for m in trex.Pattern(r"\N{mag>3}").scan(text)]
['5000000000', '8080']
>>> [m.text for m in trex.Pattern(r"\N{mag<1}").scan(text)]
['5']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\M{>5}' -Path ./limits.ini -Raw
5000000000

PS> Select-TrexMatch '\N{mag>3}' -Path ./limits.ini -Raw
5000000000
8080

PS> Select-TrexMatch '\N{mag<1}' -Path ./limits.ini -Raw
5
```
{{< /tab >}}
{{< /tabs >}}

| Condition | Matches |
|---|---|
| `\N{mag>3}` | A number larger than 1000. |
| `\M{>3}` | Any token with a size of more than 3, so also a word of more than 8 letters. |
| `\N{>+1}`, `\N{>+1:name}` | A number that is at least ten times as large as the usual value. See [Context](../context/). |

To choose the number, print the sizes with `--field` and look for a large gap. Here the values have the sizes 0.70, 1.48, 3.91
and 9.70. A limit of 5 is in the largest gap, so small changes of the values do not change the result.

## Jumps and outliers

A jump is a large difference between two neighbors. An outlier is a token that is far from the average of the complete text:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex magnitude limits.ini --jumps --outliers
trex magnitude: 61 bytes, 12 tokens, total energy 142.8, 4 scale-jump(s)
  peak magnitude: 9.70 at '5000000000'
  scale discontinuities (4 jump(s)):
    @    36  = 5000000000 port = 8080
    @    38  5000000000 port = 8080
    @    49  port = 8080
    @    56  8080
  scale outliers (1):
    '5000000000'  m=9.70
$ trex magnitude limits.ini --jumps --jump-threshold 5
trex magnitude: 61 bytes, 12 tokens, total energy 142.8, 2 scale-jump(s)
  peak magnitude: 9.70 at '5000000000'
  scale discontinuities (2 jump(s)):
    @    38  5000000000 port = 8080
    @    49  port = 8080
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::magnitude::{MagnitudeConfig, analyze_with};

let text = b"timeout = 30
retries = 5
max_upload = 5000000000
port = 8080
";
let tokens = trex::tokutil::lex_sig(text);
let field = analyze_with(&tokens, text, &MagnitudeConfig::default());
assert_eq!(field.jumps, [36, 38, 49, 56]);
let outliers: Vec<&[u8]> = field.outliers().into_iter().map(|i| &text[tokens[i].span()]).collect();
assert_eq!(outliers, [&b"5000000000"[..]]);

let config = MagnitudeConfig { jump_threshold: 5.0, ..MagnitudeConfig::default() };
assert_eq!(analyze_with(&tokens, text, &config).jumps, [38, 49]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.magnitude(text)
>>> [frame.text for frame in report.jumps], [frame.text for frame in report.outliers]
(['=', '5000000000', 'port', '8080'], ['5000000000'])
>>> [frame.text for frame in trex.axes.magnitude(text, jump_threshold=5).jumps]
['5000000000', 'port']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMagnitude -Path ./limits.ini).Outliers | Format-Table Offset, Text, Magnitude

Offset Text       Magnitude
------ ----       ---------
    38 5000000000      9.70

PS> (Measure-TrexMagnitude -Path ./limits.ini -JumpThreshold 5).Jumps | Format-Table Offset, Text, Gradient

Offset Text       Gradient
------ ----       --------
    38 5000000000     9.70
    49 port          -7.70
```
{{< /tab >}}
{{< /tabs >}}

A large value makes two jumps: one before it, and one after it.

| Option | Default | How to choose it |
|---|---|---|
| `--jump-threshold` | 3 | A sign has the size 0, so each large number jumps after `=`. Use a number that is larger than the usual sizes. |
| `--outlier-sigma` | 2.5 | The distance from the average, in standard deviations. Use a smaller number to find milder outliers. |

## Places with many large values

The energy of a place is the sum of the squared sizes of the last 16 tokens. It is high where large values are close together.
`--energy` prints the highest places:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex magnitude limits.ini --energy --top 2
trex magnitude: 61 bytes, 12 tokens, total energy 142.8, 4 scale-jump(s)
  peak magnitude: 9.70 at '5000000000'
  heaviest points (top 2 of 12 by local energy):
    '8080'  E=142.8
    'port'  E=127.5
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let field = trex::magnitude::analyze_bytes(b"timeout = 30
retries = 5
max_upload = 5000000000
port = 8080
");
let highest = field.frames.iter().map(|frame| frame.energy).fold(0.0, f32::max);
assert_eq!(highest.round(), 143.0);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> frames = trex.axes.magnitude(text, detail=True).frames
>>> highest = sorted(frames, key=lambda frame: frame.energy, reverse=True)[:2]
>>> [(frame.text, round(frame.energy, 1)) for frame in highest]
[('8080', 142.8), ('port', 127.5)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMagnitude -Path ./limits.ini -Detail).Frames | Sort-Object Energy -Descending | Select-Object -First 2 | Format-Table Text, Energy

Text Energy
---- ------
8080 142.81
port 127.54
```
{{< /tab >}}
{{< /tabs >}}

The highest place is a few tokens after the large value, because the sum includes the tokens before it.

## Measure each line

`--grain super` measures each [unit](../units/), which is one setting in this file:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex magnitude limits.ini --grain super
trex magnitude (super grain): 61 bytes, 12 tokens, 4 supertokens, total energy 142.8, 4 scale-jump(s)
  peak magnitude: 9.70 at '5000000000'
  each supertoken over its tile (tokens, mean and peak magnitude, energy), all 4:
    @     0  timeout = 30   n=3    m=  1.43 max=  2.81 E=   10.1
    @    13  retries = 5    n=3    m=  1.17 max=  2.81 E=    8.4
    @    25  max_upload = 5 n=3    m=  4.34 max=  9.70 E=  105.1
    @    49  port = 8080    n=3    m=  1.97 max=  3.91 E=   19.3
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;
use trex::lattice::Input;

let input = Input::new(b"timeout = 30
retries = 5
max_upload = 5000000000
port = 8080
");
let read = input.read();
let units = read.magnitude_profiles(Grain::Super);
let averages: Vec<f32> = (0..units.chunks()).map(|k| (units.run(k, k + 1).mean() * 100.0).round() / 100.0).collect();
assert_eq!(averages, [1.43, 1.17, 4.34, 1.97]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for unit in trex.axes.magnitude(text, grain="super").supertokens:
...     print(round(unit.mean, 2), round(unit.max, 2), unit.text)
1.43 2.81 timeout = 30
1.17 2.81 retries = 5
4.34 9.7 max_upload = 5000000000
1.97 3.91 port = 8080
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMagnitude -Path ./limits.ini -Grain Super).Supertokens | Format-Table Mean, Max, Text

Mean  Max Text
----  --- ----
1.43 2.81 timeout = 30
1.17 2.81 retries = 5
4.34 9.70 max_upload = 5000000000
1.97 3.91 port = 8080
```
{{< /tab >}}
{{< /tabs >}}

`n` is the number of tokens in the line, `m` the average size, `max` the largest size, and `E` the sum of the squared sizes.
[The units of `--grain super`](../../cli/axis-commands/#the-units-of---grain-super) lists the other units.

## What the numbers have in common

`--numbers` compares the digits of all numbers. For this price list, it shows that every price is a multiple of 0.25:

```console
$ cat prices.csv
apples,1.25
pears,0.75
plums,12.50
figs,3.00
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex magnitude prices.csv --numbers
trex magnitude: 45 bytes, 12 tokens, total energy 22.9, 0 scale-jump(s)
  peak magnitude: 2.58 at 'apples'
  numbers: 4 read, 0 unread, 0 zero
    finest digit 10^-2 (2 decimal places), step 0.25
    leading digits 1-9: 2 0 1 0 0 0 1 0 0
    distance from the leading-digit law 0.1147
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"apples,1.25
pears,0.75
plums,12.50
figs,3.00
";
let numbers = trex::numbers::of_tokens(text, &trex::lexer::lex(text));
assert_eq!((numbers.count, numbers.decimals()), (4, 2));
assert_eq!(numbers.step.as_ref().map(trex::numbers::Step::to_text).as_deref(), Some("0.25"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> numbers = trex.axes.magnitude(path="prices.csv", numbers=True).numbers
>>> numbers.count, numbers.decimals, numbers.step
(4, 2, Decimal('0.25'))
>>> numbers.leading, round(numbers.law_distance, 3)
([2, 0, 1, 0, 0, 0, 1, 0, 0], 0.115)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMagnitude -Path ./prices.csv -Numbers).Numbers | Format-List Count, Decimals, Step, LawDistance

Count       : 4
Decimals    : 2
Step        : 0.25
LawDistance : 0.114675404611118
```
{{< /tab >}}
{{< /tabs >}}

| In the report | Meaning |
|---|---|
| `finest digit` | The last digit that a number has. `12.50` has two decimal places. |
| `step` | The largest value of which every number is a multiple. |
| `leading digits` | How many numbers start with 1, with 2 and so on. |
| `distance from the leading-digit law` | How different these counts are from the usual ones. |
| `unread`, `zero` | Numbers that TREX cannot read, and zeros. |

In many collections of real values, about 30 percent of the numbers start with 1, and less than 5 percent start with 9. This is
Benford's law. A distance near 0 follows it. Numbers from a small range, such as prices or identifiers, have a larger distance.

### Numbers in sound, pictures and tables

`--lens detect` reads the numbers in a file that is not a text: the samples of a sound, the colors of a picture, or the cells of
a database. `talk.wav` is a sound file:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex magnitude talk.wav --numbers --lens detect
... two lines about the bytes of the file ...
  numbers: 12800 read, 0 unread, 0 zero
    read through wav samples
    finest digit 10^0 (0 decimal places), step 1
    leading digits 1-9: 8000 1640 440 880 480 400 320 320 320
    distance from the leading-digit law 0.0720
    by kind: sample 12800
    integers: bits 0 to 7 of 8 used
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let sound = std::fs::read("tests/documented/talk.wav").expect("the file is read");
let lens = trex::lens::parse("detect").expect("a lens");
let numbers = trex::numbers::of_lens_in(&sound[..], &lens, &trex::ShapeSet::new(), &[], false).expect("the samples");
assert_eq!((numbers.profile.count, numbers.width), (12800, Some(8)));
assert_eq!(numbers.path, ["wav", "samples"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> samples = trex.axes.magnitude(path="talk.wav", numbers=True, lens="detect").numbers
>>> samples.kinds, samples.high_bits, samples.width
({'sample': 12800}, 8, 8)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMagnitude -Path ./talk.wav -Numbers -Lens detect).Numbers | Format-List Count, HighBits, LowZeroBits, Width

Count       : 12800
HighBits    : 8
LowZeroBits : 0
Width       : 8
```
{{< /tab >}}
{{< /tabs >}}

The line `integers` shows which bits of each value the file uses. A sound with 14 real bits in 16-bit samples has two bits that
are never used. [Lenses](../../records/lenses/) describes the other lenses.

## Options

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--field` | `detail=True` | `-Detail` | Adds every token. |
| `--jumps`, `--outliers` | `jumps`, `outliers` | `Jumps`, `Outliers` | Python and PowerShell always return them. |
| `--jump-threshold K` | `jump_threshold=` | `-JumpThreshold` | The smallest difference that is a jump. |
| `--outlier-sigma S` | `outlier_sigma=` | `-OutlierSigma` | The smallest distance of an outlier. |
| `--energy`, `--top N` | Not available | Not available | Prints the N highest places. |
| `--numbers` | `numbers=True` | `-Numbers` | Adds what the numbers have in common. |
| `--lens L` | `lens=` | `-Lens` | Reads the numbers through a lens. |

[Axis commands](../../cli/axis-commands/) has the options that most axes have.

## Fields of the report

The names in PowerShell are the same in Pascal case, such as `TotalEnergy`:

| Field | Contents |
|---|---|
| `tokens`, `total_energy` | The number of tokens, and the sum of all squared sizes. |
| `peak` | The largest token. |
| `jumps`, `outliers`, `frames` | One item for each token: `offset`, `text`, `magnitude`, `gradient` and `energy`. |
| `supertokens` | One item for each unit: `offset`, `text`, `tokens`, `mean`, `max`, `energy` and `numbers`. |
| `numbers` | What the numbers have in common. |
| `number_tiles` | With a lens and `grain="super"`, the numbers of each unit: `start`, `end`, `count` and `zeros`. |

`numbers` has these fields:

| Field | Contents |
|---|---|
| `count`, `unread`, `zeros` | How many numbers were found, could not be read, and are zero. |
| `decimals`, `finest`, `step` | The decimal places, the last place as a power of ten, and the step. |
| `leading`, `law_distance` | The nine counts, and the distance from Benford's law. |
| `kinds` | For a lens, how many numbers each kind of token has. |
| `or_bits`, `low_zero_bits`, `high_bits`, `width` | For a lens: the used bits, the number of unused low bits, the highest used bit, and the number of bits in a value. |

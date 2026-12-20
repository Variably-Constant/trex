---
title: The magnitude axis
linkTitle: Magnitude
weight: 50
---

The magnitude axis gives every token a size on a log scale. A number's size is its order of
magnitude, `log10` of its value, so `5000000000` reads 9.70 and `30` reads 1.48. Any other token's
size is `log2` of its length in bytes, so an eight-letter word reads 3 and a one-byte punctuation
mark reads 0. Beside each size the axis keeps the change from the token before and the energy of
the window behind it.

Source: [`src/magnitude.rs`](https://github.com/Variably-Constant/trex/blob/main/src/magnitude.rs).

## What it reads that nothing else does

```text
timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080
```

Every value here is a number. Shape reads one silhouette for all four, spectral one digit
texture, and orbit folds none together. Magnitude reads them as `m = 1.48, 0.70, 9.70, 3.91`:
the value of `max_bytes` is six orders above the next largest. The same reading finds an address among indices,
a magic constant among small literals, a size field among flags, a price among quantities.

Every example on this page reads that line, except where a reading needs an input of its own.

## The readings

| Quantity | Definition | Reads |
|---|---|---|
| Magnitude `m(t)` | A number's `log10(\|value\|)`, any other token's `log2(byte_len)`. | The scale of each token. |
| Gradient | `m[i] - m[i-1]`, the first token `0`. | The direction and rate of scale change. |
| Energy | `sum(m^2)` over the 16 tokens up to and including this one. | Where scale concentrates. |
| Jump | A token whose `\|gradient\|` is at least the jump threshold, 3 by default. | A break in scale. |
| Outlier | A token at least `outlier_sigma` standard deviations from the mean magnitude, 2.5 by default. | A value out of place in its stream. |

A number keeps its own scale whatever its spelling: `0x1F`, `1_000_000` and `2.5e9` are parsed
for their value. A word, a path or a quoted string reads its length, which is why every
punctuation mark reads 0 and why a sentence's magnitude rises and falls with its word lengths.
`6.02e23` and the same number written out read one magnitude:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex magnitude --field --text 'mole = 6.02e23 ; same = 602000000000000000000000'
trex magnitude: 48 bytes, 7 tokens, total energy 1138.9, 3 scale-jump(s)
  peak magnitude: 23.78 at '602000000000000000000000'
  per-token (token -> magnitude | gradient | energy):
    mole           m=  2.00 dm= +0.00 E=    4.0
    =              m=  0.00 dm= -2.00 E=    4.0
    6.02e23        m= 23.78 dm=+23.78 E=  569.5
    ;              m=  0.00 dm=-23.78 E=  569.5
    same           m=  2.00 dm= +2.00 E=  573.5
    =              m=  0.00 dm= -2.00 E=  573.5
    60200000000000 m= 23.78 dm=+23.78 E= 1138.9
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let field = trex::magnitude::analyze_bytes(b"mole = 6.02e23 ; same = 602000000000000000000000");
assert_eq!(field.n_tokens, 7);
let (written, spelled) = (field.frames[2].magnitude, field.frames[6].magnitude);
assert!((written - 23.78).abs() < 0.01 && (written - spelled).abs() < 1e-4);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> r = trex.axes.magnitude("mole = 6.02e23 ; same = 602000000000000000000000", detail=True)
>>> [(f.text, round(f.magnitude, 2)) for f in r.frames if f.text[0].isdigit()]
[('6.02e23', 23.78), ('602000000000000000000000', 23.78)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMagnitude 'mole = 6.02e23 ; same = 602000000000000000000000' -Detail).Frames | Where-Object Text -Match '^\d' | Format-Table Text, Magnitude

Text                     Magnitude
----                     ---------
6.02e23                      23.78
602000000000000000000000     23.78
```
{{< /tab >}}
{{< /tabs >}}

## Reading the axis

The summary line counts the tokens, totals the energy, counts the jumps and names the token of
greatest magnitude:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex magnitude --text 'timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080'
trex magnitude: 65 bytes, 15 tokens, total energy 141.8, 5 scale-jump(s)
  peak magnitude: 9.70 at '5000000000'
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let field = trex::magnitude::analyze_bytes(b"timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080");
let peak = field.frames.iter().map(|f| f.magnitude).fold(0.0f32, f32::max);
assert!((peak - 9.70).abs() < 0.01);
assert_eq!((field.n_tokens, field.jumps.len()), (15, 5));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> r = trex.axes.magnitude("timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080")
>>> r.tokens, round(r.total_energy, 1), len(r.jumps)
(15, 141.8, 5)
>>> r.peak.text, r.peak.offset, round(r.peak.magnitude, 2)
('5000000000', 41, 9.7)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $line = 'timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080'
PS> Measure-TrexMagnitude $line | Select-Object Tokens, Peak | Format-List

Tokens : 15
Peak   : 5000000000 at 41
```
{{< /tab >}}
{{< /tabs >}}

### Every token's reading

`--field` lists each token with its magnitude `m`, its gradient `dm` and its energy `E`, and
`--limit N` stops the list after `N` tokens and counts the rest. In PowerShell `-Detail` and in
Python `detail=True` add the same frames to the report:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex magnitude --field --text 'timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080'
trex magnitude: 65 bytes, 15 tokens, total energy 141.8, 5 scale-jump(s)
  peak magnitude: 9.70 at '5000000000'
  per-token (token -> magnitude | gradient | energy):
    timeout        m=  2.81 dm= +0.00 E=    7.9
    =              m=  0.00 dm= -2.81 E=    7.9
    30             m=  1.48 dm= +1.48 E=   10.1
    ;              m=  0.00 dm= -1.48 E=   10.1
    retries        m=  2.81 dm= +2.81 E=   17.9
    =              m=  0.00 dm= -2.81 E=   17.9
    5              m=  0.70 dm= +0.70 E=   18.4
    ;              m=  0.00 dm= -0.70 E=   18.4
    max_bytes      m=  3.17 dm= +3.17 E=   28.5
    =              m=  0.00 dm= -3.17 E=   28.5
    5000000000     m=  9.70 dm= +9.70 E=  122.6
    ;              m=  0.00 dm= -9.70 E=  122.6
    port           m=  2.00 dm= +2.00 E=  126.6
    =              m=  0.00 dm= -2.00 E=  126.6
    8080           m=  3.91 dm= +3.91 E=  141.8
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080";
let tokens = trex::tokutil::lex_sig(text);
let field = trex::magnitude::analyze(&tokens, text);
let first: Vec<(&[u8], f32)> = tokens
    .iter()
    .zip(&field.frames)
    .take(3)
    .map(|(t, f)| (&text[t.span()], (f.magnitude * 100.0).round() / 100.0))
    .collect();
assert_eq!(first, [(&b"timeout"[..], 2.81), (&b"="[..], 0.0), (&b"30"[..], 1.48)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> r = trex.axes.magnitude("timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080", detail=True)
>>> [(f.text, round(f.magnitude, 2), round(f.gradient, 2)) for f in r.frames[:3]]
[('timeout', 2.81, 0.0), ('=', 0.0, -2.81), ('30', 1.48, 1.48)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMagnitude $line -Detail).Frames | Select-Object -First 3 | Format-Table Offset, Text, Magnitude, Gradient

Offset Text    Magnitude Gradient
------ ----    --------- --------
     0 timeout      2.81     0.00
     8 =            0.00    -2.81
    10 30           1.48     1.48
```
{{< /tab >}}
{{< /tabs >}}

Over fewer than 16 tokens the energy window holds every token so far, so `E` here only grows;
over a longer input it rises and falls as large tokens enter and leave the window.

### Scale jumps

A jump is a token whose magnitude differs from the token before by at least the jump threshold.
`--jumps` lists them with the text that follows each; the report's jumps are frames:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex magnitude --jumps --text 'timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080'
trex magnitude: 65 bytes, 15 tokens, total energy 141.8, 5 scale-jump(s)
  peak magnitude: 9.70 at '5000000000'
  scale discontinuities (5 jump(s)):
    @    29  max_bytes = 5000000000 ;
    @    39  = 5000000000 ; port = 80
    @    41  5000000000 ; port = 8080
    @    52  ; port = 8080
    @    61  8080
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let field = trex::magnitude::analyze_bytes(b"timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080");
assert_eq!(field.jumps, [29, 39, 41, 52, 61]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> r = trex.axes.magnitude("timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080")
>>> [(f.text, f.offset) for f in r.jumps]
[('max_bytes', 29), ('=', 39), ('5000000000', 41), (';', 52), ('8080', 61)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMagnitude $line).Jumps | Format-Table Offset, Text, Gradient

Offset Text       Gradient
------ ----       --------
    29 max_bytes      3.17
    39 =             -3.17
    41 5000000000     9.70
    52 ;             -9.70
    61 8080           3.91
```
{{< /tab >}}
{{< /tabs >}}

Each large value jumps twice, once on the way in and once on the way out, and so does a long
name beside the one-byte `=`: `max_bytes` reads 3.17 and `=` reads 0, a step past three orders.

### Outliers

An outlier is a token whose magnitude is at least `outlier_sigma` standard deviations from the
stream's mean. A jump is local, a change from one token to the next; an outlier is global, a
token out of place among all of them:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex magnitude --outliers --text 'timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080'
trex magnitude: 65 bytes, 15 tokens, total energy 141.8, 5 scale-jump(s)
  peak magnitude: 9.70 at '5000000000'
  scale outliers (1):
    '5000000000'  m=9.70
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080";
let tokens = trex::tokutil::lex_sig(text);
let field = trex::magnitude::analyze(&tokens, text);
let outliers: Vec<&[u8]> = field.outliers().into_iter().map(|i| &text[tokens[i].span()]).collect();
assert_eq!(outliers, [&b"5000000000"[..]]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(f.text, round(f.magnitude, 2)) for f in r.outliers]
[('5000000000', 9.7)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMagnitude $line).Outliers | Format-Table Offset, Text, Magnitude

Offset Text       Magnitude
------ ----       ---------
    41 5000000000      9.70
```
{{< /tab >}}
{{< /tabs >}}

### Energy

Energy is the sum of squared magnitudes over the window up to a token, so it is high where large
tokens crowd together. `--energy` lists the tokens of greatest energy, `--top K` of them, three by
default; the report carries every frame's energy for the other surfaces to rank:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex magnitude --energy --top 2 --text 'timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080'
trex magnitude: 65 bytes, 15 tokens, total energy 141.8, 5 scale-jump(s)
  peak magnitude: 9.70 at '5000000000'
  heaviest points (top 2 of 15 by local energy):
    '8080'  E=141.8
    'port'  E=126.6
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080";
let tokens = trex::tokutil::lex_sig(text);
let field = trex::magnitude::analyze(&tokens, text);
let mut order: Vec<usize> = (0..field.frames.len()).collect();
order.sort_by(|&a, &b| field.frames[b].energy.total_cmp(&field.frames[a].energy));
let heaviest: Vec<&[u8]> = order.iter().take(2).map(|&i| &text[tokens[i].span()]).collect();
assert_eq!(heaviest, [&b"8080"[..], &b"port"[..]]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> frames = trex.axes.magnitude("timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080", detail=True).frames
>>> [(f.text, round(f.energy, 1)) for f in sorted(frames, key=lambda f: f.energy, reverse=True)[:2]]
[('8080', 141.8), ('port', 126.6)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMagnitude $line -Detail).Frames | Sort-Object Energy -Descending | Select-Object -First 2 | Format-Table Text, Energy

Text Energy
---- ------
8080 141.82
port 126.55
```
{{< /tab >}}
{{< /tabs >}}

### Numbers

`--numbers` reads what the numbers share below their values, and it is made only when asked:

- The finest place: the last digit any number writes, its trailing zeros counted, so `12.50`
  writes to the hundredths and the input has two decimal places.
- The step: the largest value every number is a whole multiple of, so prices in quarters step by
  `0.25` and counts in dozens by `12`. It is exact at any size: `1e999999` and `0.001` step by
  `0.001`.
- The leading digits: how many nonzero numbers lead with each digit from 1 to 9, and their distance
  from the leading-digit law (Benford's law), the mean of the nine differences between a digit's
  share and the law's `log10(1 + 1/d)`. The law gives 1 about 30% of the leads and 9 under 5%.
  Values that span several orders of magnitude tend toward it; numbers assigned in a narrow range,
  such as IDs, do not.

A number with a `0x`, `0b` or `0o` prefix reads its value, and its finest place is the units. A
number whose text does not read as one is counted as unread:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex magnitude --numbers --text 'apples 1.25 ; pears 0.75 ; plums 12.50 ; figs 3.00'
trex magnitude: 50 bytes, 11 tokens, total energy 22.9, 0 scale-jump(s)
  peak magnitude: 2.58 at 'apples'
  numbers: 4 read, 0 unread, 0 zero
    finest digit 10^-2 (2 decimal places), step 0.25
    leading digits 1-9: 2 0 1 0 0 0 1 0 0
    distance from the leading-digit law 0.1147
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"apples 1.25 ; pears 0.75 ; plums 12.50 ; figs 3.00";
let numbers = trex::numbers::of_tokens(text, &trex::lexer::lex(text));
assert_eq!(numbers.step.as_ref().map(trex::numbers::Step::to_text).as_deref(), Some("0.25"));
assert_eq!((numbers.count, numbers.decimals()), (4, 2));
assert_eq!(numbers.leading, [2, 0, 1, 0, 0, 0, 1, 0, 0]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> n = trex.axes.magnitude("apples 1.25 ; pears 0.75 ; plums 12.50 ; figs 3.00", numbers=True).numbers
>>> n.step, n.decimals, n.leading
(Decimal('0.25'), 2, [2, 0, 1, 0, 0, 0, 1, 0, 0])
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMagnitude 'apples 1.25 ; pears 0.75 ; plums 12.50 ; figs 3.00' -Numbers).Numbers | Format-List Count, Decimals, Step

Count    : 4
Decimals : 2
Step     : 0.25
```
{{< /tab >}}
{{< /tabs >}}

A whole step means every value is whole, and a step of 1 means the values share no factor. Through
an `Input` the reading is kept with the input's other readings, a profile for each chunk, so a
later span's numbers are read from it in a few joins.

### Numbers through a lens

A unit of a cut can carry a number too: a PCM sample, each channel of a pixel, a binary value of a
mesh file or a DICOM data set, an integer or real cell of a database row, a rowid, a field of the
bits cut, or a MIDI event's value. With `--numbers`, `--lens EXPR` reads those numbers in place of
the text's: `detect` reads the input through the lens [detection](../../detection/) names, and any
other [lens expression](../../records/#tokens-through-a-lens) reads it through its own. A lens reads
a file's own bytes, so the file may be binary.

The reading is the one a text gets, and a float reads as the shortest decimal that reads back to
it, as a float token's value does. It adds how many numbers each kind of unit gave, and the bits
the integers use: the lowest and the highest bit any of their magnitudes sets, out of the bits the
cut stores one in where it declares one width. Samples of 14 bits in a 16-bit stream leave its top
two bits or its low two unused. Below, the eight 16-bit samples `0 0 8 -16 24 500 -128 64` of a WAV
written in base64:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex magnitude --numbers --lens detect --text 'UklGRjQAAABXQVZFZm10IBAAAAABAAEAQB8AAIA+AAACABAAZGF0YRAAAAAAAAAACADw/xgA9AGA/0AA'
trex magnitude: 80 bytes, 1 tokens, total energy 40.0, 0 scale-jump(s)
  peak magnitude: 6.32 at 'UklGRjQAAABXQVZFZm10IBAAAAABAAEAQB8AAIA+AAACABAAZGF0YRAAAAAAAAAACADw/xgA9AGA/0AA'
  numbers: 8 read, 0 unread, 2 zero
    read through base64 wav samples
    finest digit 10^0 (0 decimal places), step 4
    leading digits 1-9: 2 1 0 0 1 1 0 1 0
    distance from the leading-digit law 0.0744
    by kind: sample 8
    integers: bits 2 to 8 of 16 used
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let wav = b"UklGRjQAAABXQVZFZm10IBAAAAABAAEAQB8AAIA+AAACABAAZGF0YRAAAAAAAAAACADw/xgA9AGA/0AA";
let detect = trex::lens::parse("detect").expect("detect is a lens");
let read = trex::numbers::of_lens_in(&wav[..], &detect, &trex::ShapeSet::new(), &[], false).expect("the WAV reads");
assert_eq!((read.profile.count, read.profile.or_bits(), read.width), (8, 0x1FC, Some(16)));
assert_eq!((read.profile.low_zero_bits(), read.profile.high_bits()), (Some(2), Some(9)));
assert_eq!(read.path, ["base64", "wav", "samples"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> wav = "UklGRjQAAABXQVZFZm10IBAAAAABAAEAQB8AAIA+AAACABAAZGF0YRAAAAAAAAAACADw/xgA9AGA/0AA"
>>> n = trex.axes.magnitude(wav, numbers=True, lens="detect").numbers
>>> n.kinds, hex(n.or_bits), n.low_zero_bits, n.high_bits, n.width
({'sample': 8}, '0x1fc', 2, 9, 16)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $wav = 'UklGRjQAAABXQVZFZm10IBAAAAABAAEAQB8AAIA+AAACABAAZGF0YRAAAAAAAAAACADw/xgA9AGA/0AA'
PS> (Measure-TrexMagnitude $wav -Numbers -Lens detect).Numbers | Format-List Count, Step, OrBits, LowZeroBits, HighBits, Width

Count       : 8
Step        : 4
OrBits      : 508
LowZeroBits : 2
HighBits    : 9
Width       : 16
```
{{< /tab >}}
{{< /tabs >}}

With `--grain super` each supertoken of the lens's reading, a run of samples or a row of cells, is
listed with the numbers of its tile, the supertoken and the units back to the one before it, in the
cut's positions: samples, pixels or atoms where the cut counts them, else bytes of what it read. A
cut that makes no supertokens, as the bits cut does, is refused there. A `Trex.Input` or a
`trex.Input` keeps the lens's reading and its numbers, at each chunk of its bytes and at each
supertoken's tile, as `Reading::number_profiles` in Rust.

### Each supertoken

`--grain super` adds each [supertoken](../../explanation/architecture/#supertokens)'s reading,
read over its tile: the supertoken and the bytes back to the one before it, the first tile from
the input's start and the last to its end. A tile's tokens are its significant tokens, whitespace
left out, and its reading is their count, their mean and largest magnitude, and their energy; with
`--numbers`, the numbers it reads. The whole input reads the same at every grain. Below, each line
is a supertoken, `size` with one number: `log2 4 = 2` beside `log10 12`, `log10 12000000` and
`log10 3`. The listing shows about 24 supertokens spread evenly, or the first `N` with
`--limit N`.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex magnitude --grain super --text 'size 12
size 12000000
size 3'
trex magnitude (super grain): 28 bytes, 6 tokens, 3 supertokens, total energy 63.5, 2 scale-jump(s)
  peak magnitude: 7.08 at '12000000'
  each supertoken over its tile (tokens, mean and peak magnitude, energy), every 1 of 3:
    @     0  size 12        n=2    m=  1.54 max=  2.00 E=    5.2
    @     8  size 12000000  n=2    m=  4.54 max=  7.08 E=   54.1
    @    22  size 3         n=2    m=  1.24 max=  2.00 E=    4.2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::profile::{AxisCtx, MagnitudeProfile, fold_tiles};

let text = b"size 12\nsize 12000000\nsize 3";
let tokens = trex::lexer::lex(text);
let units = trex::supertoken::supertokens_from(&tokens, text);
let tiles: Vec<MagnitudeProfile> = fold_tiles(&units, &tokens, text.len(), &AxisCtx::new(text));
let means: Vec<f32> = tiles.iter().map(|p| (p.mean() * 100.0).round() / 100.0).collect();
assert_eq!(means, [1.54, 4.54, 1.24]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(s.text, round(s.mean, 2)) for s in trex.axes.magnitude("size 12\nsize 12000000\nsize 3", grain="super").supertokens]
[('size 12', 1.54), ('size 12000000', 4.54), ('size 3', 1.24)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMagnitude "size 12`nsize 12000000`nsize 3" -Grain Super).Supertokens | ForEach-Object { '{0}: {1:N2}' -f $_.Text, $_.Mean }
size 12: 1.54
size 12000000: 4.54
size 3: 1.24
```
{{< /tab >}}
{{< /tabs >}}

In PowerShell `-Grain Super` fills `Supertokens`, and in Python `grain="super"` fills
`supertokens`: each supertoken's offset in the input's own units and its text, with its tile's
`tokens`, `mean`, `max` (empty for no tokens), `energy`, and with numbers the numbers it reads. A
`Trex.Input` or a `trex.Input` keeps the supertokens and their tiles' readings,
`Read::magnitude_profiles(Grain::Super)` and `number_profiles(Grain::Super)` in Rust.

## Choosing a threshold

Each cut on this axis is a number of orders of magnitude, and the readings themselves show where a
cut would be. Read `--field` first, then choose the threshold that separates what you want from
what you do not.

**A predicate's `k`.** In the field above, the values read 1.48, 0.70, 9.70 and 3.91, and every
name reads between 2 and 3.17. `\M{>5}` cuts in the wide gap between 3.91 and 9.70, so it takes
the one large value and nothing else. `\M{>3}` would also take `8080` and the name `max_bytes`.
Choose `k` in the widest gap of the values you care about, so a small change in the input does
not move a token across it.

**The jump threshold.** A jump compares neighbors, so it reads the spread between adjacent
tokens rather than the values. Punctuation reads 0, so a word or number beside an `=` jumps by
its own magnitude: at the default of 3, `max_bytes` (3.17) and `8080` (3.91) jump. To keep only
the breaks a large value makes, raise the threshold above the largest neighbor step you want to
ignore:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex magnitude --jumps --jump-threshold 5 --text 'timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080'
trex magnitude: 65 bytes, 15 tokens, total energy 141.8, 2 scale-jump(s)
  peak magnitude: 9.70 at '5000000000'
  scale discontinuities (2 jump(s)):
    @    41  5000000000 ; port = 8080
    @    52  ; port = 8080
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::magnitude::{MagnitudeConfig, analyze_with};

let text = b"timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080";
let cfg = MagnitudeConfig { jump_threshold: 5.0, ..MagnitudeConfig::default() };
let field = analyze_with(&trex::tokutil::lex_sig(text), text, &cfg);
assert_eq!(field.jumps, [41, 52]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(f.text, f.offset) for f in trex.axes.magnitude("timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080", jump_threshold=5).jumps]
[('5000000000', 41), (';', 52)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMagnitude $line -JumpThreshold 5).Jumps | Format-Table Offset, Text

Offset Text
------ ----
    41 5000000000
    52 ;
```
{{< /tab >}}
{{< /tabs >}}

The comparison is inclusive: a step of exactly the threshold is a jump.

**The outlier sigma.** An outlier is measured against the whole stream's spread, so the cut is a
count of standard deviations. Lower it to admit milder outliers, raise it to keep only the
extreme: here `5000000000` is far enough out that it is the one outlier at 1.5 and at the
default 2.5 alike. On the command line the setting is `--outlier-sigma`, in PowerShell
`-OutlierSigma` and in Python `outlier_sigma=`.

## Declarations

A declared shape or kind changes what a token is, and so changes its magnitude. `port = 8080`
declared as one token is no longer a name, a sign and a value of 3.91: it is one token of 11
bytes, which reads `log2(11) = 3.46`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex magnitude --text 'retries = 5 ; port = 8080'
trex magnitude: 25 bytes, 7 tokens, total energy 27.6, 1 scale-jump(s)
  peak magnitude: 3.91 at '8080'

$ trex magnitude --shape 'setting = `port = [0-9]{1,5}`' --text 'retries = 5 ; port = 8080'
trex magnitude: 25 bytes, 5 tokens, total energy 20.3, 1 scale-jump(s)
  peak magnitude: 3.46 at 'port = 8080'
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"retries = 5 ; port = 8080";
let mut shapes = trex::ShapeSet::new();
shapes.declare("setting = `port = [0-9]{1,5}`", trex::Precedence::Before).expect("a bounded shape");
let toks: Vec<trex::token::Token> = trex::lexer::lex_with_shapes(text, &trex::lexer::blob_runs(text), &shapes, 0)
    .into_iter()
    .filter(|t| t.is_significant())
    .collect();
assert_eq!(trex::magnitude::analyze(&toks, text).n_tokens, 5);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> lib = trex.Library()
>>> lib.shape("setting", r"port = [0-9]{1,5}")
>>> r = trex.axes.magnitude("retries = 5 ; port = 8080", lib=lib)
>>> r.tokens, r.peak.text, round(r.peak.magnitude, 2)
(5, 'port = 8080', 3.46)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $lib = New-TrexLibrary
PS> Register-TrexAtom setting -Shape 'port = [0-9]{1,5}' -Library $lib
PS> (Measure-TrexMagnitude 'retries = 5 ; port = 8080' -Library $lib).Tokens
5
```
{{< /tab >}}
{{< /tabs >}}

Every axis that reads tokens takes the declarations a scan takes: `--lib`, `--shape`,
`--shape-after`, `--kind`, `--let` and `--declare` on the command line, `-Library` in PowerShell
and `lib=` in Python ([pattern files](../../pattern-files/)).

## In a pattern

`\M{>k}` and `\M{<k}` hold where a token's magnitude crosses `k`, whatever the token's kind;
`\N{mag>k}` is a number atom with a magnitude predicate, so it skips the names and punctuation
`\M` would also weigh. The relative forms `\N{>+1}` read a value against a
[context](../context/) instead of a fixed `k`.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\M{>5}' --text 'timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080'
[41..51] "5000000000"

$ trex scan '\N{mag>3}' --text 'timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080'
[41..51] "5000000000"
[61..65] "8080"

$ trex scan '\N{mag<1}' --text 'timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080'
[25..26] "5"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str| -> Vec<String> {
    let text = "timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080";
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r"\M{>5}"), ["5000000000"]);
assert_eq!(found(r"\N{mag>3}"), ["5000000000", "8080"]);
assert_eq!(found(r"\N{mag<1}"), ["5"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> text = "timeout = 30 ; retries = 5 ; max_bytes = 5000000000 ; port = 8080"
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
PS> Select-TrexMatch '\M{>5}' -InputObject $line -Raw
5000000000

PS> Select-TrexMatch '\N{mag>3}' -InputObject $line -Raw
5000000000
8080

PS> Select-TrexMatch '\N{mag<1}' -InputObject $line -Raw
5
```
{{< /tab >}}
{{< /tabs >}}

`\M{<1}` over the same line would take every punctuation mark as well as `5`, since each reads 0.

## Data model

`MagnitudeFrame`, one token's reading:

| Field | Type | Meaning |
|---|---|---|
| `magnitude` | `f32` | A number's `log10(\|value\|)`, any other token's `log2(byte_len)`. |
| `gradient` | `f32` | The change from the previous token. |
| `energy` | `f32` | The local `sum(m^2)` over the trailing `energy_window`. |

`MagnitudeField`, one frame for each token it was read from:

| Field | Type | Meaning |
|---|---|---|
| `n_tokens` | `usize` | The token count. |
| `frames` | `Vec<MagnitudeFrame>` | One per token, frame `i` the reading of token `i`. |
| `jumps` | `Vec<usize>` | Byte offsets where `\|gradient\|` reaches the threshold. |
| `total_energy` | `f32` | `sum(m^2)` over the whole stream, summed exactly, so it is the same in any order of the tokens. |

The field keeps no copy of the tokens' spans, so its queries by byte offset take the tokens it
was read from: `magnitude_at(tokens, byte)`, `gradient_at(tokens, byte)`,
`energy_of(tokens, start, end)`; and `outliers()`. Through an `Input`, those tokens are
`read.significant_tokens()`, kept once for the magnitude, stress, flow and shape fields.
`MagnitudeConfig` holds `energy_window` (16), `jump_threshold` (3) and `outlier_sigma` (2.5);
`analyze_with(tokens, bytes, &cfg)` reads under it.

`trex::numbers::NumberProfile`, what a span's numbers share, read by `--numbers`:

| Field | Type | Meaning |
|---|---|---|
| `count` | `u64` | Numbers read, the unread ones among them. |
| `unread` | `u64` | Numbers whose text does not read as one, and floats of no finite value. |
| `finest` | `Option<i64>` | The power of ten of the finest digit written, `-2` for `12.50`. |
| `step` | `Option<Step>` | The largest value every number is a whole multiple of, `Step::to_text()` writing it. |
| `leading` | `[u64; 9]` | How many nonzero numbers lead with each digit, 1 to 9. |
| `units` | `Option<Box<UnitNumbers>>` | What units other than text add: `kinds`, how many numbers each kind of unit gave, and `or_bits`, the OR of the integers' magnitudes. `None` where every number is of text. |

`decimals()`, `zeros()` and `leading_law_distance()` read from them, and `of_kind(kind)`,
`or_bits()`, `low_zero_bits()` and `high_bits()` from `units`. The profile is a monoid, so
`trex::numbers::of_tokens(bytes, tokens)` reads runs of tokens across the cores and joins them,
and an `Input` keeps a profile for each chunk, `read.number_profiles(Grain::Byte)`, and for each
supertoken, `read.number_profiles(Grain::Super)`, with `read.numbers()` for the whole input.

`NumberProfile::of_unit(kind, bytes)` reads one unit of any cut, and
`trex::numbers::of_lens(&bytes, &expr, &shapes, &fields, tiles)` the numbers of a lens's reading as
a `LensNumbers`: its `profile`, the `width` an integer of the cut's units is stored in, the `path`
of lenses applied, and with `tiles` each supertoken's `LensTile`. `of_lens_in` reads them of an
`Input`, whose kept reading keeps them: `Reading::number_profiles(grain)` and `Reading::numbers()`.

## Algorithm

One pass over the token stream:

1. Magnitude: a number's value parsed (decimal digits, a `0x`, `0b` or `0o` prefix, an exponent,
   underscores between digits) to
   `log10(|value|)`, else `log2(byte_len)`.
2. Statistics: the stream's mean and standard deviation of `m`, and `total_energy`, in the same
   scan.
3. Gradient: `m[i] - m[i-1]`, the first token `0`.
4. Jump: `|gradient| >= jump_threshold` records a discontinuity.
5. Energy: the local `sum(m^2)` over the trailing `energy_window`.

`analyze_across_cores` reads the same field, bit for bit, in runs of 4,096 tokens across the cores:
a run reads its frames from its own tokens and the ones just before them. The mean and standard
deviation stay `f32` sums in token order, read in one walk. It takes this path from 16,384 tokens.
At 16 MB, over a lex already made, it took about a quarter of the walk's time. `trex magnitude` reads
this way from 1 MB of input, since a command's process starts the pool of workers at its first
dispatch.

`--numbers` reads each number's written digits once more. A value is a whole number times a power
of ten, and its step is held as the whole number's part prime to ten with the powers of two and of
five apart. Two steps join by the greatest common divisor of those parts and the lower of each
power, and the finest places join by the lower one, so no zeros between two scales are written.
The units of a lens's reading read the same way: an integer is its own whole number, a float is
read from the shortest decimal that reads back to it, and the integers' magnitudes join by OR.

## Cost

| Kernel | Per-token cost | Bounded by |
|---|---|---|
| Magnitude | O(1) | A numeric parse of the token text. |
| Statistics | O(1) | One accumulation pass. |
| Gradient | O(1) | Fixed |
| Energy | O(1) amortized | `energy_window` |
| Numbers | O(digits) | The number's written digits. A divisor past 2^64 is joined digit by digit. |

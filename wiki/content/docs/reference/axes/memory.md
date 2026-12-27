---
title: Memory axis
linkTitle: Memory
weight: 22
---

The memory axis measures how much one place of a file shows about later places. In an English text, the letter after a `q` is
almost always a `u`. In a file with random bytes, one byte shows nothing about the next one.

Use it to see whether unknown data has a structure, and over what distance. This is useful before you compress a file or train a
model with it. `checkout.log` is the log of a shop:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex memory checkout.log
trex memory: 1467 bytes, 239 tokens
  bytes:
    I(d), the bits a byte tells of the byte d places on:
      d =          1  2.654581
      d =          2  2.508132
      d =          4  2.394724
      d =          8  2.152345
      d =         16  2.042585
      d =         32  1.791720
      d =         64  1.394644
      d =        128  1.042426
      d =        256  0.830616
    chance: 0.501813 bits, I(1) of the bytes in a shuffled order
    remembers: 128 bytes back, the farthest d where I(d) is more than twice chance
    decay from d = 64: as a power of d, slope -0.374 (fits 0.99); as an exponential, slope -3.703e-3 (fits 0.93); 3 distances
    Hurst exponent: 0.723 over windows of 4 to 256 bytes (fits 1.00; 7 sizes)
  tokens:
    I(d), the bits a token tells of the token d places on:
      d =          1  0.614165
      d =          2  0.578680
      d =          4  0.670958
      d =          8  0.373619
      d =         16  0.318793
      d =         32  0.315433
    chance: 0.104065 bits, I(1) of the tokens in a shuffled order
    remembers: 32 tokens back, the farthest d where I(d) is more than twice chance
    decay: fewer than two distances from d = 32 with I(d) above zero
    Hurst exponent: 0.663 over windows of 4 to 32 tokens (fits 0.96; 4 sizes)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = std::fs::read("tests/documented/checkout.log").expect("the file is read");
let report = trex::dependence::read(&log, &trex::lexer::lex(&log));
let distances: Vec<u64> = report.bytes.information.iter().map(|&(distance, _)| distance).collect();
assert_eq!(distances, [1, 2, 4, 8, 16, 32, 64, 128, 256]);
assert_eq!((report.bytes.remembers, report.tokens.remembers), (Some(128), Some(32)));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> report = trex.axes.memory(path="checkout.log")
>>> [(value.distance, round(value.bits, 2)) for value in report.bytes.information]
[(1, 2.65), (2, 2.51), (4, 2.39), (8, 2.15), (16, 2.04), (32, 1.79), (64, 1.39), (128, 1.04), (256, 0.83)]
>>> round(report.bytes.chance, 2), report.bytes.remembers, round(report.bytes.hurst, 2)
(0.5, 128, 0.72)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMemory -Path ./checkout.log).Bytes | Format-List Units, Chance, Remembers, Hurst

Units     : 1467
Chance    : 0.501812824514519
Remembers : 128
Hurst     : 0.723238513147586
```
{{< /tab >}}
{{< /tabs >}}

## Read the report

The first part compares bytes, and the second part compares tokens. For a token, TREX uses its kind, such as word or number.

| In the report | Meaning |
|---|---|
| `d = 1  2.654581` | A byte gives 2.65 bits of information about the next byte. `d` is the distance: 1, 2, 4 and so on. |
| `chance: 0.501813 bits` | The same value after the bytes are mixed into a random order. |
| `remembers: 128 bytes back` | The largest distance with a value of more than two times `chance`. |
| `decay` | How the values become smaller with the distance. |
| `Hurst exponent` | Whether high values often come after [high values](#hurst-exponent). |

In this log, a byte still gives information about the place 128 bytes later. The reason is that every line has the same form.

Always compare a value with `chance`. A short file has high values for all distances, and `chance` is then high too.

### Data without a structure

`vault.img` is an encrypted disk. All its values are close to `chance`, so nothing is found at any distance:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex memory downloads/vault.img --limit 3
trex memory: 4096 bytes, 811 tokens
  bytes:
    I(d), the bits a byte tells of the byte d places on:
      d =          1  3.364072
      d =          2  3.358689
      d =          4  3.367117
      ... (+8 more distances; raise --limit)
    chance: 3.376127 bits, I(1) of the bytes in a shuffled order
    remembers: no d where I(d) is more than twice chance
    decay from d = 64: as a power of d, slope 0.035 (fits 0.84); as an exponential, slope 1.555e-4 (fits 1.00); 5 distances
    Hurst exponent: 0.530 over windows of 4 to 1024 bytes (fits 1.00; 9 sizes)
  tokens:
    I(d), the bits a token tells of the token d places on:
      d =          1  0.138780
      d =          2  0.023810
      d =          4  0.019629
      ... (+5 more distances; raise --limit)
    chance: 0.039574 bits, I(1) of the tokens in a shuffled order
    remembers: 1 tokens back, the farthest d where I(d) is more than twice chance
    decay from d = 32: as a power of d, slope 0.238 (fits 0.33); as an exponential, slope 3.458e-3 (fits 0.17); 3 distances
    Hurst exponent: 0.694 over windows of 4 to 128 tokens (fits 0.98; 6 sizes)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let data = std::fs::read("tests/documented/downloads/vault.img").expect("the file is read");
let bytes = trex::dependence::read(&data, &trex::lexer::lex(&data)).bytes;
assert_eq!(bytes.remembers, None);
assert!((bytes.information[0].1 - bytes.chance).abs() < 0.02);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> data = open("downloads/vault.img", "rb").read()
>>> values = trex.axes.memory(data).bytes
>>> round(values.information[0].bits, 2), round(values.chance, 2), values.remembers
(3.36, 3.38, None)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $data = New-TrexInput -Path ./downloads/vault.img -Map
PS> (Measure-TrexMemory -Input $data).Bytes | Format-List Units, Chance, Remembers

Units     : 4096
Chance    : 3.37612686514553
Remembers :
```
{{< /tab >}}
{{< /tabs >}}

`--limit 3` prints only the first three distances of each list. In PowerShell, `New-TrexInput -Map` gives a cmdlet the bytes of a
binary file.

### How the values become smaller

TREX compares the values with two curves. The curve with the higher `fits` describes the file better, and 1.00 is a perfect fit:

| Curve | Meaning |
|---|---|
| As a power of `d` | The values become smaller slowly. Places that are far apart still depend on each other. |
| As an exponential | The values become smaller quickly. Only near places depend on each other. |

In `checkout.log`, the power has the fit 0.99, and the exponential 0.93. The first distance for the curves is 64 bytes or 32
tokens.

### Hurst exponent

The Hurst exponent compares the values of the bytes, or the [sizes](../magnitude/) of the tokens, over parts of the file:

| Hurst exponent | Meaning |
|---|---|
| About 0.5 | The values do not depend on earlier values. This is the result for random data. |
| Above 0.5 | High values often come after high values, and low values after low ones. |
| Below 0.5 | High and low values take turns. |

A pattern has no condition for this axis.

## Measure each unit

`--grain super` measures each supertoken by itself. A supertoken is a group of tokens that TREX reads as one unit, such as an
assignment. This settings file has three values that repeat themselves, and a license key with random characters:

```console
$ cat theme.ini
line = "----------------------------------------"

border = "+--+--+--+--+--+--+--+--+--+--+--+--+--+"

stripes = "red white red white red white red white"

license_key = "q7Rz0LwX4vT9sYb2NcJ8uKd5HfGm3PaE6iVtBxQo"
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex memory theme.ini --grain super
... the report for the whole file ...
  each supertoken over its tile (bytes and significant tokens: units, I(1) in bits and the Hurst exponent), all 4:
    @     0  line = "------ bytes n=49    i1=0.945  hurst=2.762  tokens n=3     i1=none   hurst=none
    @    51  border = "+--+ bytes n=53    i1=1.564  hurst=0.231  tokens n=3     i1=none   hurst=none
    @   104  stripes = "red bytes n=53    i1=2.517  hurst=0.781  tokens n=3     i1=none   hurst=none
    @   157  license_key =  bytes n=59    i1=5.790  hurst=0.816  tokens n=3     i1=none   hurst=none
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::lattice::Input;

let input = Input::new(br#"line = "----------------------------------------"

border = "+--+--+--+--+--+--+--+--+--+--+--+--+--+"

stripes = "red white red white red white red white"

license_key = "q7Rz0LwX4vT9sYb2NcJ8uKd5HfGm3PaE6iVtBxQo"
"#);
let units = input.read().supertoken_memory();
let distances: Vec<_> = units.iter().map(|unit| unit.bytes.remembers).collect();
assert_eq!(distances, [Some(2), Some(4), Some(8), None]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for unit in trex.axes.memory(path="theme.ini", grain="super").supertokens:
...     print(unit.bytes.remembers, unit.text[:20])
2 line = "------------
4 border = "+--+--+--+
8 stripes = "red white
None license_key = "q7Rz0
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $units = (Measure-TrexMemory -Path ./theme.ini -Grain Super).Supertokens
PS> $units | Format-Table Offset, @{ Name = 'Remembers'; Expression = { $_.Bytes.Remembers } }, Text

Offset Remembers Text
------ --------- ----
     0         2 line = "----------------------------------------"
    51         4 border = "+--+--+--+--+--+--+--+--+--+--+--+--+--+"
   104         8 stripes = "red white red white red white red white"
   157           license_key = "q7Rz0LwX4vT9sYb2NcJ8uKd5HfGm3PaE6iVtBxQo"
```
{{< /tab >}}
{{< /tabs >}}

The command line prints the length of each unit as `n`, and the value for the distance 1 as `i1`. In a short unit, `i1` is high for
random text too. So use the field `remembers`, which Rust, Python and PowerShell return. It is empty for the license key, because
no character of a random text depends on an earlier one.

For a longer file, the command line prints
[a selection of the units](../../cli/axis-commands/#the-units-of---grain-super).

### Choose another unit

Without a choice, TREX measures the lines of a log, the sentences of a prose text, and the supertokens of any other file.
`--layer` sets the unit. In this file, each job has a line with one repeated word and a line with a random key:

```console
$ cat jobs.txt
start start start start start start
id 7f3a9c2e41b8d065

stop stop stop stop stop stop
id c84d1f07a9e26b53
```

`--layer line` measures each line, so the two kinds of lines have different values:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex memory jobs.txt --grain super --layer line
... the report for the whole file ...
  each supertoken over its tile (bytes and significant tokens: units, I(1) in bits and the Hurst exponent), all 4:
    @     0  start start st bytes n=35    i1=1.969  hurst=0.185  tokens n=6     i1=0.000  hurst=none
    @    36  id 7f3a9c2e41b bytes n=20    i1=4.645  hurst=none   tokens n=3     i1=none   hurst=none
    @    57  stop stop stop bytes n=31    i1=2.481  hurst=none   tokens n=6     i1=0.000  hurst=none
    @    87  id c84d1f07a9e bytes n=21    i1=4.735  hurst=none   tokens n=2     i1=none   hurst=none
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::dependence::{TokenUnits, read_span};

let text = "start start start start start start\nid 7f3a9c2e41b8d065\n\nstop stop stop stop stop stop\nid c84d1f07a9e26b53\n";
let units = TokenUnits::read(&trex::lexer::lex(text.as_bytes()), text.as_bytes());
let key = text.find("id").expect("the first key");
let words = read_span(text.as_bytes(), &units, 0, key - 1).bytes;
let random = read_span(text.as_bytes(), &units, key, key + 19).bytes;
assert_eq!((words.remembers, random.remembers), (Some(8), None));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for unit in trex.axes.memory(path="jobs.txt", grain="super", layer="line").supertokens:
...     print(unit.bytes.remembers, unit.text[:20])
8 start start start st
None id 7f3a9c2e41b8d065
4 stop stop stop stop 
None id c84d1f07a9e26b53
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $units = (Measure-TrexMemory -Path ./jobs.txt -Grain Super -Layer Line).Supertokens
PS> $units | Format-Table Offset, @{ Name = 'Remembers'; Expression = { $_.Bytes.Remembers } }, Text

Offset Remembers Text
------ --------- ----
     0         8 start start start start start start
    36           id 7f3a9c2e41b8d065
    57         4 stop stop stop stop stop stop
    87           id c84d1f07a9e26b53
```
{{< /tab >}}
{{< /tabs >}}

With `--layer paragraph`, each job is one unit, and the two kinds of lines are measured together.

## Options

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--grain super` | `grain="super"` | `-Grain Super` | Adds each supertoken. |
| `--layer NAME` | `layer=` | `-Layer` | The units: `role`, `line`, `sentence`, `clause`, `paragraph`, `document`, `record` or `partition`. |
| `--limit N` | Not available | Not available | Prints at most N distances and N supertokens. |

[Axis commands](../../cli/axis-commands/) has the declarations that all axes accept.

## Fields of the report

The names in PowerShell are the same in Pascal case, such as `Remembers`:

| Field | Contents |
|---|---|
| `bytes`, `tokens` | The values of the bytes and of the tokens. |
| `supertokens` | One item for each supertoken: `offset`, `text`, `bytes` and `tokens`. |

`bytes` and `tokens` have these fields:

| Field | Contents |
|---|---|
| `units` | The number of bytes or tokens. |
| `information` | One item for each distance: `distance` and `bits`. |
| `chance` | The value for a random order. |
| `remembers` | The largest distance with a value of more than two times `chance`. |
| `decay_from` | The first distance for the two curves. |
| `power_slope`, `power_share` | The slope and the fit of the power. |
| `exponential_slope`, `exponential_share` | The slope and the fit of the exponential. |
| `hurst`, `hurst_share` | The Hurst exponent and its fit. |
| `hurst_smallest`, `hurst_largest` | The smallest and the largest part of the file that it compares. |

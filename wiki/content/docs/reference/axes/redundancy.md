---
title: Redundancy axis
linkTitle: Redundancy
weight: 21
---

The redundancy axis finds the parts of a file that are copies of earlier parts. It compares bytes, so it also finds a copy that
starts in the middle of a word or a line.

Use it to find copied sections in a document, a settings file or program code, or to see how well a file can be compressed. In
this file, the second section repeats the first one:

```console
$ cat servers.ini
[web1]
port = 8080
timeout = 30
folder = /srv/shop

[web2]
port = 8080
timeout = 30
folder = /srv/shop
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redundancy servers.ini
trex redundancy: 103 bytes
  copied: 54 bytes (52.4%)
    copies: 3, phrases: 52, literal bytes: 49
    distance: 5.3 bits a copy on average
    longest earlier copy: 46 bytes at byte 57, from byte 5
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"[web1]
port = 8080
timeout = 30
folder = /srv/shop

[web2]
port = 8080
timeout = 30
folder = /srv/shop
";
let field = trex::redundancy::copies(text).expect("fewer than 4 GiB");
let whole = field.profile(0, text.len());
assert_eq!((whole.bytes, whole.copied, whole.copies, whole.longest), (103, 54, 3, 46));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> report = trex.axes.redundancy(path="servers.ini")
>>> report.bytes, report.copied, report.copies, report.longest
(103, 54, 3, 46)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Measure-TrexRedundancy -Path ./servers.ini | Format-List Bytes, Copied, Copies, Phrases, Longest

Bytes   : 103
Copied  : 54
Copies  : 3
Phrases : 52
Longest : 46
```
{{< /tab >}}
{{< /tabs >}}

## Read the report

| In the report | Meaning |
|---|---|
| `copied: 54 bytes (52.4%)` | The number of bytes that are in a copy. |
| `copies: 3` | The number of copies. A copy has four bytes or more. |
| `literal bytes: 49` | The number of bytes that are not in a copy. |
| `phrases: 52` | The copies and the literal bytes together. |
| `distance: 5.3 bits` | How far a copy is from its source, as a number of binary digits. Five bits are 16 to 31 bytes. |
| `longest earlier copy` | The size of the longest copy, its position, and the position of its source. |

The longest copy here has 46 bytes. It starts at position 57, and its source starts at position 5. This is the text after `web1`
and `web2`.

A pattern has no condition for this axis.

## Print every copy

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redundancy servers.ini --copies
trex redundancy: 103 bytes
  copied: 54 bytes (52.4%)
    copies: 3, phrases: 52, literal bytes: 49
    distance: 5.3 bits a copy on average
    longest earlier copy: 46 bytes at byte 57, from byte 5
  every copy (byte, bytes, from byte):
            25        4         10
            52        4          0
            57       46          5
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::redundancy::COPY_FROM;

let text = b"[web1]
port = 8080
timeout = 30
folder = /srv/shop

[web2]
port = 8080
timeout = 30
folder = /srv/shop
";
let field = trex::redundancy::copies(text).expect("fewer than 4 GiB");
let starts = field.phrases.iter().map(|&at| at as usize).filter(|&at| field.lengths[at] >= COPY_FROM);
let copies: Vec<_> = starts.map(|at| (at, field.lengths[at], field.sources[at])).collect();
assert_eq!(copies, [(25, 4, 10), (52, 4, 0), (57, 46, 5)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.redundancy(path="servers.ini", detail=True)
>>> [(copy.offset, copy.length, copy.source) for copy in report.repeats]
[(25, 4, 10), (52, 4, 0), (57, 46, 5)]
>>> text = trex.read("servers.ini")
>>> [text[copy.offset:copy.offset + copy.length] for copy in report.repeats if copy.length > 20]
[']\nport = 8080\ntimeout = 30\nfolder = /srv/shop\n']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexRedundancy -Path ./servers.ini -Detail).Repeats | Format-Table Offset, Length, Source

Offset Length Source
------ ------ ------
    25      4     10
    52      4      0
    57     46      5
```
{{< /tab >}}
{{< /tabs >}}

The three numbers are the position of the copy, its size and the position of its source. Short copies are often accidents. The
first one is only `t = `, because both `port = ` and `timeout = ` end with these four characters.

[Find repeated passages](../../../how-to/identify-and-read-other-files/find-repeated-passages/) shows how to choose the shortest
useful length.

## Measure each unit

`--grain super --layer paragraph` counts the copied bytes of each paragraph:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redundancy servers.ini --grain super --layer paragraph
trex redundancy (super grain, paragraph layer): 103 bytes, 2 supertokens
  copied: 54 bytes (52.4%)
    copies: 3, phrases: 52, literal bytes: 49
    distance: 5.3 bits a copy on average
    longest earlier copy: 46 bytes at byte 57, from byte 5
  each supertoken over its tile (copied bytes of its bytes), every 1 of 2:
    @     0  [web1] port =       4 of 50
    @    52  [web2] port =      50 of 53
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::supertoken::{TextLayer, text_units, tile_spans};

let text = b"[web1]
port = 8080
timeout = 30
folder = /srv/shop

[web2]
port = 8080
timeout = 30
folder = /srv/shop
";
let field = trex::redundancy::copies(text).expect("fewer than 4 GiB");
let paragraphs = text_units(&trex::lexer::lex(text), text, TextLayer::Paragraphs);
let copied: Vec<_> = tile_spans(&paragraphs, text.len()).map(|(start, end)| field.profile(start, end)).map(|part| (part.copied, part.bytes)).collect();
assert_eq!(copied, [(4, 50), (50, 53)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for unit in trex.axes.redundancy(path="servers.ini", grain="super", layer="paragraph").supertokens:
...     print(unit.offset, unit.copied, unit.bytes)
0 4 50
52 50 53
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $report = Measure-TrexRedundancy -Path ./servers.ini -Grain Super -Layer Paragraph
PS> $report.Supertokens | Format-Table Offset, Copied, Bytes

Offset Copied Bytes
------ ------ -----
     0      4    50
    52     50    53
```
{{< /tab >}}
{{< /tabs >}}

In the second section, 50 of 53 bytes are copies. The other three are the number `2` and the two line ends before the section.
[The units of `--grain super`](../../cli/axis-commands/#the-units-of---grain-super) lists the other units, and explains
`every 1 of 2`.

## How well the text can be predicted

`--surprisal` predicts each byte from the two bytes before it, and prints how many bits it needs on average. Fewer bits mean that
a compression program can make the text smaller:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redundancy servers.ini --surprisal
trex redundancy: 103 bytes
  copied: 54 bytes (52.4%)
    copies: 3, phrases: 52, literal bytes: 49
    distance: 5.3 bits a copy on average
    longest earlier copy: 46 bytes at byte 57, from byte 5
  surprisal: 664.0 bits, 6.446 bits a byte, each byte predicted from the two before it
$ trex redundancy --surprisal --text 'q7Rz0LwX4vT9sYb2NcJ8uKd5HfGm3PaE6iVtBxQo1ZyWlCrS'
trex redundancy: 48 bytes
  copied: 0 bytes (0.0%)
    copies: 0, phrases: 48, literal bytes: 48
    longest earlier copy: none
  surprisal: 384.0 bits, 8.000 bits a byte, each byte predicted from the two before it
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let bits = |text: &[u8]| {
    let field = trex::surprisal::surprisal(text).expect("fewer than 4 GiB");
    field.profile(0, text.len()).bits_a_byte().expect("a byte")
};
let password = b"q7Rz0LwX4vT9sYb2NcJ8uKd5HfGm3PaE6iVtBxQo1ZyWlCrS";
assert_eq!(bits(password), 8.0);
assert!(bits(b"port = 8080, port = 8081, port = 8082") < 7.0);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> round(trex.axes.redundancy(path="servers.ini", surprisal=True).surprisal_bits_a_byte, 2)
6.45
>>> trex.axes.redundancy("q7Rz0LwX4vT9sYb2NcJ8uKd5HfGm3PaE6iVtBxQo1ZyWlCrS", surprisal=True).surprisal_bits_a_byte
8.0
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexRedundancy -Path ./servers.ini -Surprisal).SurprisalBitsAByte.ToString('N2')
6.45

PS> (Measure-TrexRedundancy 'q7Rz0LwX4vT9sYb2NcJ8uKd5HfGm3PaE6iVtBxQo1ZyWlCrS' -Surprisal).SurprisalBitsAByte
8
```
{{< /tab >}}
{{< /tabs >}}

| Bits a byte | Typical text |
|---|---|
| 8 | A password, or data that is already compressed. |
| 3 to 4 | A long text in one language, or program code. |
| Below 1 | A log in which the same line comes again and again. |

A short file has a high value, because most pairs of characters occur only once in it. Compare only files of about the same size.
[Measure how far text compresses](../../../how-to/grammars-words-and-compression/measure-how-far-text-compresses/) compares the
result with real compression programs.

## Options

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--copies` | `detail=True` | `-Detail` | Adds every copy. |
| `--surprisal` | `surprisal=True` | `-Surprisal` | Adds the bits. |

[Axis commands](../../cli/axis-commands/) has the options that most axes have. This axis reads bytes, so it accepts no
declarations. A file can have up to 4 GiB.

## Fields of the report

The names in PowerShell are the same in Pascal case, such as `DistanceBits`:

| Field | Contents |
|---|---|
| `bytes`, `copied` | The number of bytes, and the number of copied bytes. |
| `copies`, `phrases` | The number of copies, and of copies and literal bytes together. |
| `longest` | The size of the longest copy. |
| `distance_bits` | The sum of the bits of all distances. |
| `repeats` | One item for each copy: `offset`, `length` and `source`. |
| `surprisal_bits`, `surprisal_bits_a_byte` | The number of bits of the text, and of one byte. |
| `supertokens` | One item for each unit: `offset`, `text`, `bytes`, `copied`, `copies`, `phrases` and `surprisal_bits_a_byte`. |

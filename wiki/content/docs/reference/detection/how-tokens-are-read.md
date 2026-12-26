---
title: How tokens are read
linkTitle: How tokens are read
weight: 14
---

`trex tokens` uses detection to choose how it reads an input. It decodes a base64 value first, and gives each value of
a JSON file its path. `--verbose` prints what was used:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --text 'TTEuNSAtLjU=' --verbose
trex tokens: detection read the input through base64
[0..2] word "M1" (input 0..3)
[2..3] punct "." (input 2..4)
[3..4] number "5" (input 4..6)
[5..6] punct "-" (input 6..8)
[6..7] punct "." (input 8..10)
[7..8] number "5" (input 9..11)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::lens::{parse, read};

let reading = read(b"TTEuNSAtLjU=", &parse("detect").expect("a lens expression")).expect("a reading");
assert_eq!(reading.bytes, b"M1.5 -.5");
assert_eq!(reading.detected, ["base64"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [t.text for t in trex.tokens("TTEuNSAtLjU=")]
['M1', '.', '5', '-', '.', '5']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexToken 'TTEuNSAtLjU=').Text -join ' '
M1 . 5 - . 5
```
{{< /tab >}}
{{< /tabs >}}

## What is decoded

| Input | What `trex tokens` reads |
|---|---|
| Text in another encoding | The text in UTF-8. |
| A base64 value | The decoded bytes. |
| A compressed file | The decompressed bytes. |

## What the tokens are

| Input | One token for each |
|---|---|
| JSON, JSON Lines, CSV, TSV, XML, YAML | Name, value and word, with its path. |
| Sound samples | Sample. |
| Pixels | Pixel. |
| Machine instructions | Instruction. |
| A database table | Row number, cell and word. |
| MIDI | Event. |
| STL, PLY, GLB | Stored value. |
| Any other text | Word, number, sign or typed value. |

[Pattern syntax](../../pattern-syntax/) describes these tokens.

## Choose the reading yourself

`--lens`, `lens=` or `-Lens` names the reading. `standard` reads the bytes as they are:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --text 'TTEuNSAtLjU=' --lens standard
[0..11] word "TTEuNSAtLjU"
[11..12] punct "="
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::lens::{parse, read};

let reading = read(b"TTEuNSAtLjU=", &parse("standard").expect("a lens")).expect("a reading");
assert_eq!(reading.bytes, b"TTEuNSAtLjU=");
assert_eq!(reading.path, ["standard"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [t.text for t in trex.tokens("TTEuNSAtLjU=", lens="standard")]
['TTEuNSAtLjU', '=']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexToken 'TTEuNSAtLjU=' -Lens standard).Text -join ' '
TTEuNSAtLjU =
```
{{< /tab >}}
{{< /tabs >}}

If the lens cannot read the input, TREX prints a warning and uses detection. [Lenses](../../records/lenses/) explains
how to combine them.

## Binary files

A file with a zero byte is refused, and the error names its format. `--binary`, `binary=True` or `-Binary` reads it.

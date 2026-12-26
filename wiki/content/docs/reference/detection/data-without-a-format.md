---
title: Data without a format
linkTitle: Data without a format
weight: 11
---

Some data has no signature and no header. TREX then compares its bytes with the patterns of sound, pictures, machine
instructions and random data. Such a type has the strength `measured`, so it is possible but not certain.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect downloads/vault.img
[0..4096] random/random (measured) entropy=7.957 chi_square=242.5: a byte histogram as flat as random bytes give: chi-square 242.5 over 255 degrees of freedom
[0..4096] data/data (structure) texture=data entropy=7.96; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let bytes = std::fs::read("tests/documented/downloads/vault.img").expect("the file is read");
let found = trex::detect::detect(&bytes);
let disk = &found.types[0];
assert_eq!((disk.name, disk.strength.label()), ("random", "measured"));
assert_eq!(disk.fields[0].shown(), "entropy=7.957");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> disk = trex.detect(path="downloads/vault.img").types[0]
>>> disk.name, disk.strength, disk.fields["entropy"]
('random', 'measured', 7.957)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $disk = (Get-TrexDetection -Path ./downloads/vault.img).Types[0]
PS> $disk.Name, $disk.Strength, $disk.Fields['entropy']
random
measured
7.957
```
{{< /tab >}}
{{< /tabs >}}

This file is an encrypted disk image.

## Types

| Type | Category | What it is | Smallest input |
|---|---|---|---|
| `pcm` | `audio` | Sound samples. | 3,858 bytes |
| `pixels` | `image` | Rows of pixels. | 3,072 bytes |
| `code` | `code` | Machine instructions. | None |
| `random` | `random` | Random bytes, such as a key or an encrypted file. | 1,280 bytes |
| `log` | `text` | A log. See [Text and tables](../text-and-tables/#when-a-text-is-a-log). | 20 lines |

## What TREX compares

| Type | The pattern |
|---|---|
| `pcm` | Each sample is close to the one before it, and the samples go up and down around zero. |
| `pixels` | Each row is similar to the row before it, and each pixel is similar to its neighbors. |
| `code` | The bytes fit the instructions of a processor clearly better than other data. |
| `random` | All 256 byte values appear equally often. |

A table of numbers that change slowly can look like pixels. A compressed file of an unknown format can look random.

## Fields

| Field | Types | Meaning |
|---|---|---|
| `encoding`, `bits_per_sample`, `channels` | `pcm` | The form of the samples. |
| `byte_order`, `signed`, `samples` | `pcm` | The order of the bytes, whether samples can be negative, and the number of samples. |
| `row_length`, `rows` | `pixels` | The bytes in one row, and the number of rows. |
| `width`, `channels`, `bits_per_channel` | `pixels` | The size of a row in pixels, and the form of a pixel. |
| `period_strength` | `pixels` | How similar the rows are, from 0 to 1. |
| `architecture`, `model_bits` | `code` | The processor, and how clearly the bytes are its instructions. |
| `entropy` | `random` | The information in each byte, in bits. Random bytes have almost 8. |
| `chi_square` | `random` | How evenly the byte values appear. Random bytes have about 255. |

Samples with no header have no `sample_rate`, because nothing in the bytes gives it.

## Base64

Base64 writes bytes as letters and digits. The type is `base64`, with the category `encoded`, and the field
`decoded_bytes`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect --text 'dGhlIHF1aWNrIGJyb3duIGZveA=='
[0..28] encoded/base64 (read) decoded_bytes=19: 28 characters of the base64 alphabet, a whole decode to 19 bytes, its decoded bytes read as text; lens base64
    [0..19] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=prose entropy=3.89; lens standard
[0..28] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=prose entropy=4.32; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = trex::detect::detect(b"dGhlIHF1aWNrIGJyb3duIGZveA==");
let contents = found.types[0].inner.as_ref().expect("the contents");
assert_eq!((found.types[0].name, contents.types[0].name, contents.len), ("base64", "text", 19));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> encoded = trex.detect("dGhlIHF1aWNrIGJyb3duIGZveA==").types[0]
>>> encoded.name, encoded.inner.types[0].name, encoded.inner.len
('base64', 'text', 19)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $encoded = (Get-TrexDetection 'dGhlIHF1aWNrIGJyb3duIGZveA==').Types[0]
PS> $encoded.Name, $encoded.Inner.Types[0].Name, $encoded.Inner.Length
base64
text
19
```
{{< /tab >}}
{{< /tabs >}}

| A run of letters and digits is base64 when | Example |
|---|---|
| Its length is a multiple of four, and it decodes to text or to a file with a signature. | `dGhlIHF1aWNrIGJyb3duIGZveA==` |
| It decodes to other bytes, and it is not similar to the words around it. | A key or a checksum in a settings file. |

A list of words such as `INT8/BF16/FP16` is not base64, and neither are hexadecimal digits.

## No type at all

| Type | When |
|---|---|
| `data` | The input is binary, and nothing else fits. |
| `empty` | The input has no bytes. |

`data` has the fields `texture`, `entropy`, `period` and `period_strength`. They have the same meaning as for a
[text](../text-and-tables/#text).

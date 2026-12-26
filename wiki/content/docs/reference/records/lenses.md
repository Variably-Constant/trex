---
title: Lenses
linkTitle: Lenses
weight: 2
---

A lens is one step in the reading of a file. One kind of lens decodes the input, such as `gzip`. The other kind divides
it into tokens, such as `json`. The lens `detect` chooses the other lenses from the contents, and TREX uses it if you do
not name a lens.

This file is a record that a deployment tool wrote. It is a JSON text, compressed with gzip, and written in base64:

```console
$ cat release.txt
H4sIAAAAAAAC/6tWykvMTVWyUlAqzsgvUNJRUCpLLSrOzM8DCpkDecUliSWlxSD5tMTMnNQUkIrkjMSiEpgWXSM9Ez1DpVoAOokdLUkAAAA=
```

`--verbose` prints which lenses `detect` used. The second command names the lenses:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens release.txt --verbose | head -4
trex tokens: detection read release.txt through base64, then gzip
[1..7] name "name" path=/name (input 14..24)
[9..15] string "shop" path=/name (input 25..35)
[10..14] word "shop" path=/name (input 26..34)
$ trex tokens --lens 'base64 gzip json' release.txt | trex -F 'path=/status'
[31..39] name "status" path=/status (input 50..64)
[41..49] string "failed" path=/status (input 61..75)
[42..48] word "failed" path=/status (input 62..72)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::lens::{parse, read};

let file = b"H4sIAAAAAAAC/6tWykvMTVWyUlAqzsgvUNJRUCpLLSrOzM8DCpkDecUliSWlxSD5tMTMnNQUkIrkjMSiEpgWXSM9Ez1DpVoAOokdLUkAAAA=\n";
let found = read(file, &parse("detect").expect("a lens")).expect("a reading");
assert_eq!(found.detected, ["base64", "gzip"]);

let named = read(file, &parse("base64 gzip json").expect("lenses")).expect("a reading");
assert_eq!(named.path, ["base64", "gzip", "json"]);
assert!(named.bytes.starts_with(br#"{"name": "shop""#));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> tokens = trex.tokens(path="release.txt", lens="base64 gzip json")
>>> [t.value for t in tokens if t.path == "/status" and t.kind == "string"]
['failed']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $tokens = Get-TrexToken -Path ./release.txt -Lens 'base64 gzip json'
PS> ($tokens | Where-Object { $_.Path -eq '/status' -and $_.Kind -eq 'string' }).Value
failed
```
{{< /tab >}}
{{< /tabs >}}

## When to name a lens

| Situation | Lens |
|---|---|
| You need the text as it is, without decoding. | `standard` |
| The file has no header that names its format, such as raw sound. | `samples{bits=16,channels=2,rate=44100}` |
| You need only one column of a table. | `csv{columns=price}` |
| You need one kind of message from a CAN bus. | `candump{id=0x3D2} bits{width=16,low}` |

The [list of lenses](../list-of-lenses/) has all names. In Rust, a pattern can also search the result of a lens. See
[Other file formats](../../pattern-syntax/other-files/#an-example).

## Combine lenses

| Form | Meaning |
|---|---|
| `A B` | First A, and then B on the result of A. |
| `A?` | A, if it can read the input. |
| `A+`, `A*` | A several times, such as base64 inside base64. `A*` also accepts no time at all. |
| `A \| B` | A. If A or a later step fails, B. |
| `A \|> B` | A. If A fails, B. If only a later step fails, TREX does not try B. |
| `A \|\| B` | The lens that reads more of the input. |
| `(A B)` | A group. |

A lens that divides the input into tokens is the last step. If the last step only decodes, TREX uses `standard` after
it. For example, `base64 gzip` gives the words and signs of the JSON text, without paths.

## Parameters

Some lenses have parameters in braces, directly after the name. A comma separates them:

| Lens | Parameter | Meaning |
|---|---|---|
| `samples` | `bits`, `channels`, `rate` | The bits of a sample, the number of channels, and the samples in one second. |
| `samples` | `little`, `big` | The order of the bytes in a sample. |
| `samples` | `signed`, `unsigned`, `int`, `float` | The kind of number. |
| `pixels` | `width`, `height`, `channels`, `bits` | The size of the picture, the values of a pixel, and the bits of a value. |
| `pixels` | `little`, `big` | The order of the bytes in a value. |
| `csv` | `columns` | A name or a number of a column. Repeat it for a second column. |
| `instructions` | `arch`, `bits` | The processor, such as `x86-64`. See [Machine code](../../pattern-syntax/other-files/machine-code/#code-without-a-header). |
| `bits` | `width` and others | The size and the place of the numbers. See [Bit fields](../../pattern-syntax/other-files/bit-fields/#the-place-of-the-numbers). |
| `candump` | `id` | The number of the messages. |

If you leave out a parameter, TREX takes its value from the header of the file, or finds it from the data. Only `bits`
always needs `width`.

## A name for your own lens

A declaration gives a name to several lenses. A [pattern file](../../pattern-files/lenses/) can contain it:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --declare 'lens packed = base64 gzip json' --lens packed release.txt | head -3
[1..7] name "name" path=/name (input 14..24)
[9..15] string "shop" path=/name (input 25..35)
[10..14] word "shop" path=/name (input 26..34)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut names = trex::ShapeSet::new();
names.declare_text("lens packed = base64 gzip json\n").expect("a declaration");
let lens = trex::lens::parse_with("packed", &names).expect("a lens");
let file = b"H4sIAAAAAAAC/6tWykvMTVWyUlAqzsgvUNJRUCpLLSrOzM8DCpkDecUliSWlxSD5tMTMnNQUkIrkjMSiEpgWXSM9Ez1DpVoAOokdLUkAAAA=\n";
let reading = trex::lens::read(file, &lens).expect("a reading");
assert_eq!(reading.path, ["base64", "gzip", "json"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> names = trex.Library()
>>> names.lens("packed", "base64 gzip json")
>>> [t.value for t in trex.tokens(path="release.txt", lens="packed", lib=names) if t.kind == "string"]
['shop', 'failed', 'shop-2.4.1']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Register-TrexLens packed 'base64 gzip json'
PS> (Get-TrexToken -Path ./release.txt -Lens packed | Where-Object Kind -eq 'string').Value
shop
failed
shop-2.4.1

PS> Unregister-TrexAtom -All
```
{{< /tab >}}
{{< /tabs >}}

In PowerShell, a name stays until the end of the session. `Unregister-TrexAtom -All` removes all names, also those of lenses.

## When a lens cannot read the input

TREX prints a warning with the reason, and then uses `detect`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --lens gzip --text 'abc'
trex tokens: warning: --lens gzip: no way through the lens expression reads this input: gzip: no gzip header at byte 0, so the input is read through detection
[0..3] word "abc"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let gzip = trex::lens::parse("gzip").expect("a lens");
let error = trex::lens::read(b"abc", &gzip).expect_err("not a gzip file");
assert!(error.to_string().ends_with("gzip: no gzip header at byte 0"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import warnings
>>> with warnings.catch_warnings(record=True) as given:
...     words = [t.text for t in trex.tokens("abc", lens="gzip")]
>>> words, str(given[0].message)
(['abc'], 'lens="gzip": no way through the lens expression reads this input: gzip: no gzip header at byte 0, so the input is read through detection')
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexToken 'abc' -Lens gzip -WarningVariable warning -WarningAction SilentlyContinue | Select-Object Kind, Text

Kind Text
---- ----
word abc

PS> $warning[0].Message
-Lens gzip: no way through the lens expression reads this input: gzip: no gzip header at byte 0, so the input is read through detection
```
{{< /tab >}}
{{< /tabs >}}

In Rust, `read` returns this reason as an error, and does not use `detect`. A name that is not a lens is an error in all
tools.

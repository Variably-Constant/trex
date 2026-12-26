---
title: Texture
linkTitle: Texture
weight: 8
---

The texture of a file is its main kind of text. TREX measures it from the contents, so the name of the file has no effect.
Use it to search only the source code, or to leave out encoded data.

| Texture | Meaning |
|---|---|
| `prose` | Sentences. |
| `code` | Source code. |
| `numeric` | Mostly numbers. |
| `table` | Rows that repeat the same columns. |
| `blob` | Encoded data, such as base64. |
| `mixed` | None of these is the main kind. Many logs are mixed. |

A file can have parts of different kinds. Its texture is the kind with the most bytes.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --files --texture sample/
sample/app.log: mixed
sample/code.rs: code
sample/payload.b64: blob
sample/prose.md: prose
sample/rows.csv: table, period 7

$ trex scan --files --texture '!blob' sample/
sample/app.log
sample/code.rs
sample/prose.md
sample/rows.csv
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::shape::{RegionKind, dominant_kind};

let rows = b"id,host,bytes,ms\n1,alpha,1024,12\n2,beta,2048,19\n3,gamma,4096,31\n4,delta,8192,44\n5,epsilon,16384,57\n6,zeta,32768,73\n";
assert_eq!(dominant_kind(rows), Some(RegionKind::Table(7)));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for path in trex.files("sample/"):
...     print(path, trex.texture(path=path))
sample/app.log ('mixed', 0)
sample/code.rs ('code', 0)
sample/payload.b64 ('blob', 0)
sample/prose.md ('prose', 0)
sample/rows.csv ('table', 7)
>>> trex.files("sample/", texture_not=["blob"])
['sample/app.log', 'sample/code.rs', 'sample/prose.md', 'sample/rows.csv']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexFile ./sample -Classify | Select-Object @{ n = 'File'; e = { Split-Path -Leaf $_.Path } }, Texture, Period

File        Texture Period
----        ------- ------
app.log       Mixed      0
code.rs        Code      0
payload.b64    Blob      0
prose.md      Prose      0
rows.csv      Table      7

PS> Get-TrexFile ./sample -ExcludeTexture Blob | Split-Path -Leaf
app.log
code.rs
prose.md
rows.csv
```
{{< /tab >}}
{{< /tabs >}}

The period of a table is the number of tokens in one row, with its commas.

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--files --texture` | `trex.texture(path=...)` | `Get-TrexFile -Classify` | Prints the texture of each file. |
| `--texture code` | `texture=["code"]` | `-Texture Code` | Reads only files with this texture. |
| `--texture '!blob'` | `texture_not=["blob"]` | `-ExcludeTexture Blob` | Leaves out files with this texture. |

These options choose files in a folder. A file that you name is always read. The [shape](../../axes/shape/) and
[spectral](../../axes/spectral/) pages describe the measurement.

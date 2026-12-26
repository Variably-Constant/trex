---
title: List tokens
linkTitle: List tokens
weight: 1
---

A list of tokens shows how TREX reads a text. Use it when a pattern does not find what you expect:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --text 'retry 3 times in 1500ms from 10.0.0.1'
[0..5] word "retry"
[6..7] number "3"
[8..13] word "times"
[14..16] word "in"
[17..23] duration "1500ms"
[24..28] word "from"
[29..37] ip "10.0.0.1"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"retry 3 times in 1500ms from 10.0.0.1";
let tokens: Vec<(&str, &[u8])> = trex::lexer::lex(text)
    .iter()
    .filter(|t| t.is_significant())
    .map(|t| (t.kind.name(), &text[t.span()]))
    .collect();
assert_eq!(tokens[4], ("duration", &b"1500ms"[..]));
assert_eq!(tokens[6], ("ip", &b"10.0.0.1"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for t in trex.tokens("retry 3 times in 1500ms from 10.0.0.1"):
...     print(t.start, t.end, t.kind, t.text, t.value)
0 5 word retry None
6 7 number 3 3
8 13 word times None
14 16 word in None
17 23 duration 1500ms 1500000000
24 28 word from None
29 37 ip 10.0.0.1 167772161
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexToken 'retry 3 times in 1500ms from 10.0.0.1'

Kind     Text     Start Length Value
----     ----     ----- ------ -----
word     retry        0      5
number   3            6      1 3
word     times        8      5
word     in          14      2
duration 1500ms      17      6 00:00:01.5000000
word     from        24      4
ip       10.0.0.1    29      8 10.0.0.1
```
{{< /tab >}}
{{< /tabs >}}

[Tokens](../../pattern-syntax/tokens/) lists the kinds, and the sign for each kind in a pattern. The list leaves out
spaces. `--whitespace`, `whitespace=True` or `-IncludeWhitespace` adds them.

## What each token has

| Value | Command line | Python | PowerShell |
|---|---|---|---|
| Kind | The first word after the place. | `kind` | `Kind` |
| Text | The text in quotes. | `text` | `Text` |
| Place | `[0..5]`, the start and the end. | `start`, `end` | `Start`, `Length` |
| Value, such as a time or a number | `--json` prints it. | `value` | `Value` |
| Place in the original input | `(input 0..11)` | `source_start`, `source_end` | `SourceStart`, `SourceLength` |
| Path in a JSON, XML, YAML or CSV file | `path=/user/name` | `path` | `Path` |
| Row and column of a database table | `row=3 column=name` | `row`, `column` | `Row`, `Column` |
| Name of a file inside an archive | At the start of the line. | `member` | `Member` |
| Other values, such as the note of a MIDI event | After the text. | `fields` | `Fields` |

[Places](../../matching/#places) describes the unit of a place in each language.

## Text that TREX decodes first

TREX decodes a base64 value or a compressed file before it lists the tokens. The place in the original input then shows
which characters a token comes from:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --text 'cGFzc3dvcmQ9czNjcjN0IQ=='
[0..8] word "password" (input 0..11)
[8..9] punct "=" (input 10..12)
[9..15] word "s3cr3t" (input 12..20)
[15..16] punct "!" (input 20..22)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let lens = trex::lens::parse("detect").expect("a lens");
let reading = trex::lens::read(b"cGFzc3dvcmQ9czNjcjN0IQ==", &lens).expect("a reading");
assert_eq!(reading.bytes, b"password=s3cr3t!");
assert_eq!(reading.detected, ["base64"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for t in trex.tokens("cGFzc3dvcmQ9czNjcjN0IQ=="):
...     print(t.kind, t.text, t.source_start, t.source_end)
word password 0 11
punct = 10 12
word s3cr3t 12 20
punct ! 20 22
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexToken 'cGFzc3dvcmQ9czNjcjN0IQ==' | Select-Object Kind, Text, SourceStart, SourceLength

Kind  Text     SourceStart SourceLength
----  ----     ----------- ------------
word  password           0           11
punct =                 10            2
word  s3cr3t            12            8
punct !                 20            2
```
{{< /tab >}}
{{< /tabs >}}

A [lens](../lenses/) changes how the input is read. `--lens standard` lists the tokens of the text as it is.

## Files inside a file

For an archive, a program or a database, the list has the tokens of every file inside. A path such as
`release.zip/README.txt` lists only this file:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens release.zip | head -4
release.zip/README.txt: [0..4] word "Shop"
release.zip/README.txt: [5..10] version "2.4.1"
release.zip/README.txt: [12..16] word "Copy"
release.zip/README.txt: [17..23] word "config"
$ trex tokens release.zip/README.txt | head -2
[0..4] word "Shop"
[5..10] version "2.4.1"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{WalkOptions, collect, read_source};

let one = ["tests/documented/release.zip/README.txt".to_string()];
let (files, _) = collect(&one, &WalkOptions::default());
let text = read_source(&files[0]).expect("the file is read");
let kinds: Vec<&str> = trex::lexer::lex(&text).iter().filter(|t| t.is_significant()).map(|t| t.kind.name()).collect();
assert_eq!(kinds[..2], ["word", "version"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> archive = "release.zip"
>>> [(t.member, t.text) for t in trex.tokens(path=archive)][:2]
[('README.txt', 'Shop'), ('README.txt', '2.4.1')]
>>> [t.text for t in trex.tokens(path=archive + "/README.txt")][:2]
['Shop', '2.4.1']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $archive = './release.zip'
PS> Get-TrexToken -Path $archive | Select-Object -First 2 Member, Text

Member     Text
------     ----
README.txt Shop
README.txt 2.4.1

PS> (Get-TrexToken -Path "$archive/README.txt" | Select-Object -First 2).Text -join ' '
Shop 2.4.1
```
{{< /tab >}}
{{< /tabs >}}

A wrong name gives an error with the names of all files inside. A track of a MIDI file has a path too, such as
`song.mid/2`. [Files inside files](../../detection/files-inside-files/) lists all formats with files inside.

## Large files

An input that does not fit into memory is kept in temporary files. [`TREX_SPILL_DIR`](../../cli/environment-variables/)
sets their folder. TREX removes them when the list is complete. If the disk is full, the error names the folder and the
number of bytes that are necessary.

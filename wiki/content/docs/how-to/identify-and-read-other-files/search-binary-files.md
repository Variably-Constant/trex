---
title: Search binary files
linkTitle: Search binary files
weight: 4
---

A binary file has no lines, and most of its bytes are not text. This guide looks for formats, texts and numbers inside
one. The example is `firmware.bin`, the software image of a network router.

## Find the formats inside

A firmware image has several files in one. `trex detect` finds the ones it recognizes:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect firmware.bin
[0..8192] data/data (structure) texture=data entropy=0.44 period=2 period_strength=0.91; lens standard
[0..512] data/data (structure) texture=data entropy=0.73; lens standard
[512..629] image/png (confirmed) width=32 height=16 channels=3 bits_per_channel=8 color=rgb interlaced=false decoded_bytes=1536: signature at 0, IHDR chunk at 8; lens png
    [0..1536] data/data (structure) texture=data entropy=2.44 period=3 period_strength=0.88; lens standard
[629..4096] data/data (structure) texture=data entropy=0 period=2 period_strength=0.88; lens standard
[4096..4224] compressed/gzip (confirmed) method=deflate operating_system=unknown modified=1772438400 name=device.conf decoded_bytes=120: signature at 0, header fields at 2; lens gzip
    [0..120] text/text (structure) encoding=utf-8 lines=4 line_ending=lf texture=mixed entropy=4.67; lens standard
[4224..8192] data/data (structure) texture=data entropy=0 period=2 period_strength=0.71; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let image = std::fs::read("tests/documented/firmware.bin").expect("the file is read");
let found = trex::detect::detect(&image);
let files = found.regions.iter().filter(|part| part.types[0].name != "data");
let places: Vec<_> = files.map(|part| (part.start, part.end, part.types[0].name)).collect();
assert_eq!(places, [(512, 629, "png"), (4096, 4224, "gzip")]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> name = "firmware.bin"
>>> image = open(name, "rb").read()
>>> for part in trex.detect(image).regions:
...     if part.types[0].name != "data":
...         print(part.start, part.end, part.types[0].name)
512 629 png
4096 4224 gzip
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $found = Get-TrexDetection -Path ./firmware.bin
PS> $found.Regions | Where-Object { $_.Types[0].Name -ne 'data' } | Select-Object Start, Length, Types

Start Length Types
----- ------ -----
  512    117 {png}
 4096    128 {gzip}
```
{{< /tab >}}
{{< /tabs >}}

The image has a PNG picture at byte 512 and a gzip file named `device.conf` at byte 4096. The parts with the type
`data/data` are the header of the image and unused space.

## Find the texts

The default command does not print binary data on the screen. It only reports that the file has a match:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\V' firmware.bin
trex grep: firmware.bin: binary file matches
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let image = std::fs::read("tests/documented/firmware.bin").expect("the file is read");
let version = trex::parse(r"\V").expect("valid pattern");
assert!(trex::is_match(&version, &image));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r"\V").is_match(image)
True
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Test-TrexMatch '\V' -Input (New-TrexInput -Path ./firmware.bin -Map)
True
```
{{< /tab >}}
{{< /tabs >}}

`trex scan --bytes` searches with a regular expression over the bytes, and prints each match. This pattern finds every
text of six or more characters:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --bytes '[ -~]{6,}' firmware.bin
[12..38] "router-fw 3.2.0 build 1187"
[548..554] "<IDATx"
[4106..4117] "device.conf"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let image = std::fs::read("tests/documented/firmware.bin").expect("the file is read");
let text = trex::parse_bytes("[ -~]{6,}").expect("valid pattern");
let found: Vec<(u32, &[u8])> = trex::scan(&text, &image).iter().map(|s| (s.start, &image[s.range()])).collect();
assert_eq!(found, [(12, &b"router-fw 3.2.0 build 1187"[..]), (548, b"<IDATx"), (4106, b"device.conf")]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(m.start, m.text) for m in trex.Pattern("[ -~]{6,}", bytes=True).scan(image)]
[(12, b'router-fw 3.2.0 build 1187'), (548, b'<IDATx'), (4106, b'device.conf')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '[ -~]{6,}' -Path ./firmware.bin -Bytes | Select-Object Start, Text

Start Text
----- ----
   12 router-fw 3.2.0 build 1187
  548 <IDATx
 4106 device.conf
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `[ -~]` | Matches one printable ASCII character. The first one is the space, and the last one is `~`. |
| `{6,}` | Repeats this six times or more. |

The first text is the name and the version of the software. The second one is not a real text: some bytes of the
picture are printable by chance. The third one is the name of the gzip file.

| Shortest text | What you get |
|---|---|
| 4 characters | Short names too, but many texts that are there by chance. |
| 6 characters | A good start for an unknown file. |
| 10 characters | Only longer names, messages and paths. |

## Find bytes

Many formats start with fixed bytes. Write a byte as `\x` and two hexadecimal digits:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --bytes '\x89PNG|\x1F\x8B\x08' firmware.bin
[512..516] "\x89PNG"
[4096..4099] "\u{1f}\x8B\u{8}"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let image = std::fs::read("tests/documented/firmware.bin").expect("the file is read");
let start = trex::parse_bytes(r"\x89PNG|\x1F\x8B\x08").expect("valid pattern");
let places: Vec<u32> = trex::scan(&start, &image).iter().map(|s| s.start).collect();
assert_eq!(places, [512, 4096]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> start = trex.Pattern(r"\x89PNG|\x1F\x8B\x08", bytes=True)
>>> [m.start for m in start.scan(image)]
[512, 4096]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\x89PNG|\x1F\x8B\x08' -Path ./firmware.bin -Bytes | Select-Object Start, Length

Start Length
----- ------
  512      4
 4096      3
```
{{< /tab >}}
{{< /tabs >}}

`\x89PNG` starts a PNG picture, and `\x1F\x8B\x08` starts a gzip file. The first number of each match is its place in
the file.

| Pattern | What it finds |
|---|---|
| `\x00` | One byte with the value 0. |
| `[\x80-\xFF]` | One byte that is not ASCII text. |
| `\xFF{16,}` | Sixteen or more bytes with the value 255, which often is unused space. |
| `[ -~]{6,}` | Six or more printable ASCII characters. |
| `FWIM.{8}` | The text `FWIM` and the eight characters after it. |

## A second example: a number stored as bytes

The size of the image is 8192 bytes. In hexadecimal that is `2000`. Most formats store the last byte first, so in four
bytes it is `00 20 00 00`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --bytes '\x00\x20\x00\x00' firmware.bin
[8..12] "\0 \0\0"
[530..534] "\0 \0\0"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let image = std::fs::read("tests/documented/firmware.bin").expect("the file is read");
assert_eq!(8192_u32.to_le_bytes(), [0x00, 0x20, 0x00, 0x00]);
let size = trex::parse_bytes(r"\x00\x20\x00\x00").expect("valid pattern");
let places: Vec<u32> = trex::scan(&size, &image).iter().map(|s| s.start).collect();
assert_eq!(places, [8, 530]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> len(image).to_bytes(4, "little").hex(" ")
'00 20 00 00'
>>> size = trex.Pattern(r"\x00\x20\x00\x00", bytes=True)
>>> [m.start for m in size.scan(image)]
[8, 530]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\x00\x20\x00\x00' -Path ./firmware.bin -Bytes | Select-Object Start, Length

Start Length
----- ------
    8      4
  530      4
```
{{< /tab >}}
{{< /tabs >}}

The match at byte 8 is in the header of the image, so the header stores the size there. The match at byte 530 is in
the picture.

## Use typed values

A TREX pattern also works on a binary file, with `--binary`. `\V` matches a version number:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\V' firmware.bin --binary
[22..27] "3.2.0"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let image = std::fs::read("tests/documented/firmware.bin").expect("the file is read");
let version = trex::parse(r"\V").expect("valid pattern");
let found: Vec<&[u8]> = trex::scan(&version, &image).iter().map(|s| &image[s.range()]).collect();
assert_eq!(found, [b"3.2.0"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(m.start, m.text) for m in trex.Pattern(r"\V").scan(image)]
[(22, b'3.2.0')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\V' -Path ./firmware.bin -Binary | Select-Object Start, Text

Start Text
----- ----
   22 3.2.0
```
{{< /tab >}}
{{< /tabs >}}

## Common mistakes

### A binary file is refused

TREX reads a file with a zero byte as binary. Without `--binary` or `--bytes`, it prints a message in place of the
matches. In PowerShell this message is a warning, and `3>&1` prints it with the output:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\V' firmware.bin
trex: firmware.bin holds a NUL byte and is binary; --binary scans it
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> try:
...     print(list(trex.Pattern(r"\V").grep(path="firmware.bin")))
... except ValueError as error:
...     print(error)
firmware.bin holds a NUL byte and is binary; binary=True reads it
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\V' -Path ./firmware.bin 3>&1
C:\Temp\demo\firmware.bin holds a NUL byte and is binary; -Binary reads it
```
{{< /tab >}}
{{< /tabs >}}

### A text in a compressed part is not found

The settings in `device.conf` are compressed, so a search of the image does not find them:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --bytes 'hostname' firmware.bin
no match
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let image = std::fs::read("tests/documented/firmware.bin").expect("the file is read");
let host = trex::parse_bytes("hostname").expect("valid pattern");
assert!(!trex::is_match(&host, &image));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern("hostname", bytes=True).scan(image)
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $image = Get-Content -Path ./firmware.bin -AsByteStream -Raw
PS> Test-TrexMatch 'hostname' -InputBytes $image -Bytes
False
```
{{< /tab >}}
{{< /tabs >}}

Take that part out, decompress it, and search the result. `trex detect` printed its place, bytes 4096 to 4224:

{{< tabs >}}
{{< tab name="Rust" >}}
```rust
let image = std::fs::read("tests/documented/firmware.bin").expect("the file is read");
let gzip = trex::lens::parse("gzip").expect("a lens");
let settings = trex::lens::read(&image[4096..4224], &gzip).expect("a gzip file").bytes;
let host = trex::parse_bytes(r"hostname=\S+").expect("valid pattern");
let found: Vec<&[u8]> = trex::scan(&host, &settings).iter().map(|s| &settings[s.range()]).collect();
assert_eq!(found, [b"hostname=router-14"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import gzip
>>> settings = gzip.decompress(image[4096:4224])
>>> [m.text for m in trex.Pattern(r"hostname=\S+", bytes=True).scan(settings)]
[b'hostname=router-14']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $image[4096..4223] | Set-Content ./device.conf.gz -AsByteStream
PS> (Get-TrexToken -Path ./device.conf.gz).Text | Select-Object -First 5 | Join-String
hostname=router-14
```
{{< /tab >}}
{{< /tabs >}}

On the command line, `tail -c +4097 firmware.bin | head -c 128 > device.conf.gz` writes these bytes to a file. Then
`trex tokens device.conf.gz` prints its contents.

## Next steps

- [Search inside archives and programs](../search-inside-archives-and-programs/) searches files that TREX can open.
- [Regular expressions](../../../reference/pattern-syntax/regular-expressions/) in the reference lists every sign of a
  regular expression.

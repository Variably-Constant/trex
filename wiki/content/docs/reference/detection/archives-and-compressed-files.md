---
title: Archives and compressed files
linkTitle: Archives and compressed files
weight: 8
---

An archive has several files inside, and has the category `archive`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect --no-open release.zip
[0..751] archive/zip (confirmed) entries=4 method=deflate encrypted=false first_entry=README.txt puid=x-fmt/263 mime=application/zip: signature at 0, compression method at 8, PRONOM signature 200 at 0, anchored at the start, PRONOM signature 200 at 672, anchored at the end
[0..751] data/data (structure) texture=data entropy=6.15 period=2 period_strength=0.38; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let bytes = std::fs::read("tests/documented/release.zip").expect("the file is read");
let found = trex::detect::detect(&bytes);
let archive = &found.types[0];
let fields: Vec<String> = archive.fields.iter().map(|field| field.shown()).collect();
assert_eq!(archive.name, "zip");
assert_eq!(fields[..4], ["entries=4", "method=deflate", "encrypted=false", "first_entry=README.txt"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> archive = trex.detect(path="release.zip").types[0]
>>> archive.name, archive.fields["entries"], archive.fields["method"]
('zip', 4, 'deflate')
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $archive = (Get-TrexDetection -Path ./release.zip -NoOpen).Types[0]
PS> $archive.Name, $archive.Fields['entries'], $archive.Fields['method']
zip
4
deflate
```
{{< /tab >}}
{{< /tabs >}}

A file of the category `compressed` is one compressed file. Its result also has the type of the contents:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect downloads/backup.dat
[0..193] compressed/gzip (confirmed) method=deflate operating_system=unknown modified=1772438400 name=orders.log decoded_bytes=352 puid=x-fmt/266 mime=application/gzip: signature at 0, header fields at 2, PRONOM signature 201 at 0, anchored at the start; lens gzip
    [0..352] text/text (structure) encoding=utf-8 lines=6 line_ending=lf texture=mixed entropy=4.79; lens standard
[0..193] data/data (structure) texture=data entropy=6.87; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let bytes = std::fs::read("tests/documented/downloads/backup.dat").expect("the file is read");
let found = trex::detect::detect(&bytes);
let contents = found.types[0].inner.as_ref().expect("the contents");
assert_eq!((found.types[0].name, contents.types[0].name, contents.len), ("gzip", "text", 352));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> packed = trex.detect(path="downloads/backup.dat").types[0]
>>> packed.name, packed.inner.types[0].name, packed.inner.len
('gzip', 'text', 352)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $packed = (Get-TrexDetection -Path ./downloads/backup.dat).Types[0]
PS> $packed.Name, $packed.Inner.Types[0].Name, $packed.Inner.Length
gzip
text
352
```
{{< /tab >}}
{{< /tabs >}}

## Archive types

| Type | What it is | What TREX checks |
|---|---|---|
| `zip` | A ZIP archive. | `PK`, and the header of the first file. |
| `tar` | A tar archive. | `ustar` at byte 257, and the checksum of the header. |
| `7z` | A 7z archive. | The 7z signature, and the checksum of the header. |
| `rar` | A RAR archive. | `Rar!`, and version 4 or 5. |
| `ar` | An `ar` archive, such as a Debian package. | `!<arch>`, and the header of the first file. |
| `cfb` | A Compound File: an older Word, Excel or Outlook file, or a Windows installer. | The Compound File signature, and a correct version. |

TREX lists the files inside `zip`, `tar`, `7z` and `cfb`. See [Files inside files](../files-inside-files/).

## Fields of archives

| Field | Formats | Meaning |
|---|---|---|
| `entries`, `first_entry` | `zip`, `tar`, `7z`, `ar` | The number of files, and the name of the first one. |
| `method` | `zip`, `7z` | The compression, such as `deflate` or `LZMA2`. |
| `encrypted` | `zip`, `7z` | Whether a password is needed. |
| `format` | `tar`, `ar` | The variant, such as `pax`, `gnu` or `deb`. |
| `version` | `rar`, `cfb`, `7z` | The version of the format. |
| `sector_size`, `streams`, `storages` | `cfb` | The size of a sector, and the number of streams and folders inside. |
| `root_clsid` | `cfb` | The number that names the program for this file. |

## Compressed types

| Type | What it is | What TREX checks |
|---|---|---|
| `gzip` | A gzip file. | `1F 8B`, and a correct header. |
| `bzip2` | A bzip2 file. | `BZh`, and the start of the first block. |
| `xz` | An xz file. | The xz signature, and its flags. |
| `zstd` | A Zstandard file. | `28 B5 2F FD`, and the header of the frame. |
| `lzip` | An lzip file. | `LZIP`, and a correct version. |
| `compress` | A `.Z` file of Unix `compress`. | `1F 9D`, and a correct code size. |
| `zlib` | A zlib stream. | Two header bytes, and the checksum of the whole contents. |
| `deflate` | A deflate stream with no header. | The whole input decompresses without an error. |
| `brotli` | A brotli stream, which has no header. | The whole input decompresses without an error. |

TREX decompresses the contents, checks their checksum, and prints their type on the indented lines. If a file is damaged,
the evidence names the error.

## Fields of compressed files

| Field | Formats | Meaning |
|---|---|---|
| `method` | All | The compression. |
| `decoded_bytes` | All | The length of the contents. |
| `name`, `modified` | `gzip` | The original name, and its time in seconds since 1970. |
| `operating_system` | `gzip` | The system that wrote the file. |
| `window`, `level` | `zlib` | The size of the window in bytes, and how strong the compression is. |
| `block_size` | `bzip2` | The size of a block in bytes. |
| `check` | `xz` | The kind of checksum. |
| `content_size`, `checksum`, `dictionary` | `zstd` | The length of the contents, and whether the file has a checksum or needs a dictionary. |
| `version`, `dictionary` | `lzip` | The version, and the size of the dictionary in bytes. |
| `max_bits`, `block_mode` | `compress` | The largest code, and whether the table can start again. |
| `window_bits`, `meta_blocks` | `brotli` | The size of the window, and the number of blocks. |

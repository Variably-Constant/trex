---
title: Detection
linkTitle: Detection
weight: 75
---

`trex detect`, `trex::detect::detect`, `trex.detect()` and `Get-TrexDetection` report what an
input is: the types its bytes read as, strongest first, each with the [category](#categories) of
data it is, the [fields](#fields) its header or its structure gives, the evidence for it and the
lens that reads it, then its [regions](#regions), every byte in one: a format as far as its
header says, text behind a byte order mark as far as it decodes and reads as text, a JSON object,
a base64 payload or an svg element in text, and between them the bytes as their structure says. What a lens
unwraps, such as the bytes in a base64 payload or a gzip stream, is detected in turn and
listed beneath it.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect --text 'TTEuNSAtLjU='
[0..12] encoded/base64 (read) decoded_bytes=8: 12 characters of the base64 alphabet, a whole decode to 8 bytes, its decoded bytes read as text; lens base64
    [0..8] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=math entropy=2.5; lens standard
[0..12] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=prose entropy=3.42; lens standard

$ trex detect --text 'GET /a 200 {"user": "bob", "ms": 12}'
[0..36] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=code entropy=4.03; lens standard
[0..11] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=math entropy=2.85; lens standard
[11..36] text/json (read) root=object depth=1: a whole parse of an object; lens json
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::detect::{Category, Strength, detect};

let found = detect(b"TTEuNSAtLjU=");
assert_eq!(found.types[0].name, "base64");
assert_eq!(found.types[0].category, Category::Encoded);
assert_eq!(found.types[0].strength, Strength::Read);
assert_eq!(found.types[0].fields[0].shown(), "decoded_bytes=8");
let inner = found.types[0].inner.as_deref().expect("decoded");
assert_eq!(inner.types[0].name, "text");

let line = detect(br#"GET /a 200 {"user": "bob", "ms": 12}"#);
let regions: Vec<(&str, usize, usize)> = line.regions.iter().map(|r| (r.types[0].name, r.start, r.end)).collect();
assert_eq!(regions, [("text", 0, 11), ("json", 11, 36)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> found = trex.detect("TTEuNSAtLjU=")
>>> [(t.name, t.category, t.strength, t.lens) for t in found.types]
[('base64', 'encoded', 'read', 'base64'), ('text', 'text', 'structure', 'standard')]
>>> found.types[0].fields
{'decoded_bytes': 8}
>>> found.types[0].inner.types[0].name
'text'
>>> [(r.start, r.end, r.types[0].name) for r in trex.detect('GET /a 200 {"user": "bob", "ms": 12}').regions]
[(0, 11, 'text'), (11, 36, 'json')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexDetection 'TTEuNSAtLjU=').Types | Select-Object Name, Category, Strength, Lens

Name   Category Strength  Lens
----   -------- --------  ----
base64 encoded  read      base64
text   text     structure standard

PS> (Get-TrexDetection 'TTEuNSAtLjU=').Types[0].Fields

Name                           Value
----                           -----
decoded_bytes                  8

PS> (Get-TrexDetection 'GET /a 200 {"user": "bob", "ms": 12}').Regions | Select-Object Start, Length, Types

Start Length Types
----- ------ -----
    0     11 {text}
   11     25 {json}
```
{{< /tab >}}
{{< /tabs >}}

A file is read as its bytes are, binary included, and a directory is walked as a scan walks one.
A region's span counts bytes on the command line and in Rust, characters of a str in Python, and
UTF-16 code units of a string in PowerShell. The evidence, and what a lens unwraps, count bytes.

## Detection as the default reading

A token listing given no lens reads its input through `detect`, the lens that applies the unwrap
lenses detection names, one after another: `text` for text in another encoding, behind a byte
order mark or in the encoding its XML declaration names ([declared encodings](#declared-encodings)),
and `base64` for a base64 payload. Where detection names neither, `detect` leaves the
bytes as they are, so it always reads. Text in UTF-16 is listed as its text and a base64 payload
as the bytes it decodes to, with the offsets in those bytes. Where the unwrapped bytes are a PCM
stream, by the fields an unwrap lens carried, as `wav`, `aiff` and `flac` carry theirs, or by the
[measured](#measured) detector, the reading is cut by `samples` and listed as one token per
sample ([samples](../pattern-syntax/#samples)); where they are pixel rows, by the fields `bmp`,
`png`, `gif`, `jpeg` and `tiff` carry or by the measured detector, it is cut by `pixels` and
listed as one token per pixel ([pixels](../pattern-syntax/#pixels)); where they are machine code,
by the executable's section header or by the measured code detector, it is cut by `instructions`
and listed as one token per instruction ([instructions](../pattern-syntax/#instructions)); where
they are a JSON text whose root is an object or an array, or JSON Lines, it is cut by `json` or
`jsonl`, where they are a table of separated values, by `csv` or `tsv`, where they are an XML
document that reads whole, an svg drawing among them, by `xml`, and where they are a YAML stream,
by `yaml`, and listed as one token per name, value or field, each with its path
([structured data](../pattern-syntax/#structured-data)); where they are an STL, a PLY or a GLB
file, or a mesh member whose `vertices` and `faces` fields lay it out, it is cut by `mesh` and
listed as one token per value the file writes as a binary number, its text by the standard cut
([meshes](../pattern-syntax/#meshes)). `--verbose`, `verbose=True` and `-Verbose`
name the lenses detection applied: on standard error, on `sys.stderr`, and on the verbose stream.

A lens expression given with `--lens`, `lens=` or `-Lens` is read in place of detection, and
`detect` can be one of its lenses, as in `detect compress`; `standard` reads the bytes as they are.
A lens that cannot read the input gives a warning that names it, and the input is read through
detection ([tokens through a lens](../records/#tokens-through-a-lens)).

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

$ trex tokens --text 'TTEuNSAtLjU=' --lens standard
[0..11] word "TTEuNSAtLjU"
[11..12] punct "="
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::lens::{parse, read};

let reading = read(b"TTEuNSAtLjU=", &parse("detect").expect("a lens expression")).expect("a reading");
assert_eq!(reading.bytes, b"M1.5 -.5");
assert_eq!(reading.path, ["base64", "standard"]);
assert_eq!(reading.detected, ["base64"]);
assert_eq!(trex::detect::unwrap_lens(b"plain text"), None);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [t.text for t in trex.tokens("TTEuNSAtLjU=")]
['M1', '.', '5', '-', '.', '5']
>>> [t.text for t in trex.tokens("TTEuNSAtLjU=", lens="standard")]
['TTEuNSAtLjU', '=']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexToken 'TTEuNSAtLjU=').Text -join ' '
M1 . 5 - . 5
PS> (Get-TrexToken 'TTEuNSAtLjU=' -Lens standard).Text -join ' '
TTEuNSAtLjU =
```
{{< /tab >}}
{{< /tabs >}}

A file whose bytes, as the reading's cut reads them, hold a NUL byte is refused with the format
detection names, unless `--binary`, `binary=True` or `-Binary` asks for it. So UTF-16 with no
byte order mark is listed, while an image, an archive, or a base64 payload that holds one is
refused, and a walk in PowerShell passes over such a file without a word.

## Strength

| Strength | The evidence |
|---|---|
| `read` | A full read of the bytes as the type: a whole parse, a whole decode. |
| `confirmed` | The type's signature, and a header field that matches it. |
| `signature` | The type's signature, with nothing further to check it against. |
| `measured` | A rule measured on real data, read from the bytes' structure alone where no signature names a type: PCM samples by their smoothness, pixel rows by their row period, machine code by its byte model, random bytes by a histogram as flat as random bytes give, a log by its templates, a lead that moves as a clock, and the message its lines carry ([measured](#measured)). |
| `structure` | What the bytes are when no format names them: text or binary data, with the texture, the entropy and the byte period the [spectral axis](../axes/spectral/) reads as its fields. |

## Categories

A category is what the bytes are for, whatever format holds them: a WAV file, a FLAC file and an
Ogg stream are all `audio`, and a program is `executable` whether it is PE, ELF or Mach-O. A type
is of one category, found by its signature where the format has one and by a full read where it
has none. On the command line a type is written `category/name`; in JSON, Python and PowerShell
each type carries `category`.

| Category | What it covers | Types |
|---|---|---|
| `text` | Prose, source, markup, logs, tables, JSON, XML, YAML, and text in another encoding. | `text`, `log`, `json`, `jsonl`, `csv`, `tsv`, `xml`, `yaml`, `utf-8`, `utf-16le`, `utf-16be`, `utf-32le`, `utf-32be`, the encodings an XML declaration names, `shift_jis`, `windows-1252`, `ibm037` and the rest, and the subtitle streams a container walk hands over, `subrip`, `ass`, `webvtt` and the rest. |
| `audio` | Sound. | `wav`, `aiff`, `flac`, `mp3`, `mp2`, `mp1`, `ogg`, `mp4` with an audio brand or with audio tracks alone, `ac3`, `pcm`, and the audio streams a container walk hands over, named by codec, `aac`, `vorbis`, `opus`, `adpcm_ms` and the rest. |
| `music` | Notation that plays. | `midi`, `rmi`, `events` |
| `image` | Pixels, drawings, and the color data they are read with. | `png`, `gif`, `jpeg`, `bmp`, `webp`, `svg`, `tiff`, `heif`, `avif`, `cr3`, `jp2`, `bpg`, `flif`, `dicom`, `icc`, `pixels` |
| `video` | Moving pictures. | `mkv`, `webm`, `avi`, `flv`, `mpegts`, `ogg` whose first packet opens a Theora, a Dirac or an OGM video stream, `mp4`, `mj2`, and the video streams a container walk hands over, named by codec, `h264`, `hevc`, `vp8`, `mjpeg` and the rest. |
| `model` | Shapes in three dimensions, as vertices and the faces between them. | `stl`, `ply`, `glb`, `gltf`, and the 3-D formats the registry names, `3dm`, `blend`, `c4d`, `x3d`, `wrl` and the rest. |
| `code` | Instructions for a machine. | `wasm`, `class`, `code` |
| `executable` | A program the system loads. | `pe`, `elf`, `macho` |
| `document` | A document to read. | `pdf` |
| `database` | A database file. | `sqlite` |
| `archive` | Files held together. | `zip`, `tar`, `cfb`, `ar`, `rar`, `7z` |
| `compressed` | Bytes made smaller. | `gzip`, `zlib`, `deflate`, `bzip2`, `xz`, `zstd`, `lzip`, `compress`, `brotli` |
| `encoded` | Bytes written as text. | `base64` |
| `random` | Bytes no model predicts: keys, ciphertext. | `random`. A base64 run whose bytes have no type is listed as `base64` containing `data`. |
| `font` | Glyphs to draw text with. | `ttf`, `otf`, `ttc`, `woff`, `woff2`, `eot` |
| `data` | Binary data of no category found, and no bytes. | `data`, `empty` |

## Fields

Every type carries fields: what its header or its structure says about the bytes, each a name and a
value that is an integer, a number, a string, or `true` or `false`. The names are the category's,
so two formats of one category name the same things the same way, and a type gives the fields
in its header and no more. A number is rounded to three decimals, an entropy to two, so every
surface shows the same value. On the command line a field is written `name=value` after the
strength, a string that contains a space quoted; in JSON `fields` is an object, in Python a `dict`,
and in PowerShell an ordered dictionary.

| Category | Fields |
|---|---|
| `text` | `encoding`; for `text`: `lines`, `line_ending` (`lf`, `crlf`, `cr`, `mixed`, or `none` for one line), `texture`, `entropy` in bits per byte, and `period` with `period_strength` where the spectral axis finds a byte period; for `utf-16le` and the other encodings: `byte_order_mark`; for `json`: `root` (`object` or `array`) and `depth`, the containers on the deepest path; for `jsonl`: `records`, a line that is not JSON text among them, `root`, the kind every JSON record's root is (`object`, `array`, `string`, `number`, `boolean` or `null`) or `mixed`, and `depth`; for `csv` and `tsv`: `separator` (`comma`, `semicolon`, `bar` or `tab`), `columns`, the fields most records have, `records`, and `header`, whether the first row names the columns, read from each column; for `xml`: `root`, the root element's name as written, `version` (`1.0` or `1.1`), `depth`, the elements on the deepest path, and `encoding` and `standalone` where the XML declaration gives them and `namespace` where the root element is in one; for `yaml`: `root`, the kind of the first document's root (`object`, `array`, `string`, `number`, `boolean`, `null` or `alias`), `null` where the stream has no document, `documents`, and `depth`, the mappings and sequences on the deepest path; for `shift_jis` and the other encodings an XML declaration names: `encoding`, the encoding read, `declared`, the name as the declaration writes it, and `byte_order_mark`; for `log`: `lines`, `templates`, `covered`, the share of lines in a template two or more lines share, and `stamped`, the share of unindented lines a timestamp leads. |
| `audio` | `encoding` (`pcm`, `float`, `alaw`, `mulaw`, `ima_adpcm`, `flac`, `vorbis`, `opus`, `speex`, a WAV format tag in hex, or an AIFF-C compression type's own characters), `sample_rate`, `channels`, `bits_per_sample`, `samples` and `duration` in seconds, as the header gives them; Opus gives the sample rate of its input; for `wav`: `decoded_bytes`, the sample bytes in the data chunk; for `aiff`: `byte_order` and `signed` where the samples are PCM or floats, and `decoded_bytes`, the sample bytes in the SSND chunk; for `flac`: `decoded_bytes`, the sample bytes its frames decode to, each sample in as many whole bytes as the stream's depth needs; for `mp3`, `mp2` and `mp1`: `version` (`1`, `2` or `2.5`), `layer`, `bitrate` in kilobits a second, `mode` (`stereo`, `joint_stereo`, `dual_channel` or `mono`), `duration` where a Xing, Info or VBRI frame counts the frames, and `id3` with the tag's version where an ID3v2 tag opens the file; for `mp4` with an audio brand: `brand`, `minor_version` and `compatible_brands`, then the movie box's `streams`, `duration`, `encoding`, `sample_rate` and `channels`; for `ogg`: `streams`, the logical streams; for an audio stream a container walk hands over, `clip.mkv/audio`: `encoding`, `kind`, the `track`, `stream`, `pid` or `serial` that names it, `sample_rate`, `channels`, `bits_per_sample`, `duration` and `language` as the container's header gives them, a PCM stream with `byte_order` and `signed` as the samples cut reads it; for `pcm`, read from the bytes alone: `encoding`, `bits_per_sample`, `channels`, `byte_order` (`little` or `big`), `signed` and `samples`, with no sample rate, which no sample carries. |
| `music` | `format`, `tracks`, and `ticks_per_beat`, or `frames_per_second` with `ticks_per_frame`. |
| `image` | `width`, `height`, `channels`, `bits_per_channel`, `color` (`gray`, `gray_alpha`, `rgb`, `rgba`, `palette`, `ycbcr` or `cmyk`); `interlaced`, `decoded_bytes`, the bytes the `png` lens hands over, and `frames` for an animated image, for PNG; `colors`, `version`, `interlaced`, `decoded_bytes`, the first frame's indexes and its color table as the `gif` lens hands them over, `frames` where the file has more than one image and `loops` where a NETSCAPE extension gives the count, for GIF; `process` (`baseline`, `extended`, `progressive`, `lossless`, `arithmetic`, `arithmetic_progressive`, `arithmetic_lossless`, `jpeg_ls` or `hierarchical`), `progressive`, `exif` and `decoded_bytes`, the pixel bytes read, for JPEG; `bits_per_pixel`, `compression`, `top_down` and `decoded_bytes`, the pixel bytes read, for BMP; `lossless`, `alpha`, `animated` and `exif` for WebP; for `svg`: `width`, `height` and `view_box` as the root element writes them; for `tiff`: `byte_order`, `width`, `height`, `channels`, `bits_per_channel`, `compression` (`none`, `lzw`, `jpeg`, `deflate`, `packbits`, `ccitt`, `jpeg2000`, `lossy_jpeg`, or the code) and `color` (`gray`, `rgb`, `palette`, `cmyk`, `ycbcr`, `cfa`, `linear_raw`), each where the first directory has the tag, `directories` where the file has two or more, the SubIFDs counted, and `decoded_bytes`, the bytes the `tiff` lens hands over of the first directory; for `heif`, `avif` and `cr3`: `brand`, `minor_version` and `compatible_brands`; for `jp2`: `brand` and `minor_version`; for `bpg`: `width`, `height`, `bits_per_channel`, `color`, `alpha` and `animated`; for `flif`: `width`, `height`, `channels`, `bits_per_channel` and `animated`; for `dicom`, what a series of the one file says about its image: `rows` and `columns` of a slice, `slices` along the normal, `times` and `echoes`, `mosaic`, the slices a Siemens mosaic frame unpacks to, where its frames are mosaics, `spacing` between rows, columns and positions, `orientation` and `position`, `gaps` and `tilt` where it has more than one position, `stored_bits`, `high_bit`, `rescale_slope` and `rescale_intercept` where the file writes them, and `transfer_syntax`, a list of numbers written between commas, and for a file with no image its `transfer_syntax`; for `icc`: `class`, `color_space`, `connection_space` and `version`; for `pixels`, read from the bytes alone: `row_length` in bytes, `channels`, `width`, `bits_per_channel`, `rows` and `period_strength`, the row period's correlation. |
| `video` | `encoding`, the first video stream's codec as ffmpeg names it (`h264`, `hevc`, `vp8`, `vp9`, `av1`, `mpeg4`, `msmpeg4v2`, `flv1`, `theora` and the rest), `width`, `height`, `frame_rate`, `duration` in seconds and `streams`, each where the container's headers give it, and `audio_encoding`, `sample_rate` and `channels` from the first audio stream; for `mkv`, `webm` and `flv`: `version`; for `avi`: `frames`; for `mpegts`: `packet_size`, `packets` and `programs`; for `mp4`: `brand`, `minor_version` and `compatible_brands` where the file has a file type box, then the movie box's `streams`, `duration`, `encoding`, `width`, `height`, `frame_rate`, `audio_encoding`, `sample_rate` and `channels`, an AAC track's rate and channels from its AudioSpecificConfig; for `mj2`: `brand`, `minor_version` and `compatible_brands`; for `ogg`: `streams`; for a video stream a container walk hands over, `clip.mkv/video`: `encoding`, `kind`, the `track`, `stream`, `pid` or `serial` that names it, `width`, `height`, `frame_rate`, `duration` and `language` as the container's header gives them. |
| `model` | For `stl`: `encoding` (`binary` or `ascii`), `facets` and `solids`; for `ply`: `encoding` in the header's own word (`ascii`, `binary_little_endian` or `binary_big_endian`), `vertices` and `faces`, the records of its `vertex` and `face` elements, and `elements`, how many elements its header declares; for `glb` and `gltf`: `meshes`, `primitives`, `accessors`, `nodes` and `images`, as many as the document declares, and `version` and `generator` where its asset names them; for a mesh a container walk hands over, `model.glb/meshes/0/0` or `part.stl/mesh`: `vertices` and `faces`, which lay its bytes out for the mesh cut. |
| `code` | `architecture` (`wasm` or `jvm`) and `version`; for `class`: `java`, the release, and `constants`; for `code`, read from the bytes alone: `architecture` (`x86-64`, `x86`, `arm64` or `powerpc`) and `model_bits`, the bits per byte by which the architecture's model explains the bytes better than the model of binary data. |
| `executable` | `architecture` (`x86`, `x86-64`, `arm`, `arm64` and the rest), `bits`, `byte_order`, `kind` (`executable`, `library`, `shared`, `object`, `core` and the rest), `sections` for PE and ELF, `subsystem` for PE, `load_commands` for Mach-O; a universal binary gives `architectures`, how many, and `architecture`, their names. |
| `document` | `version`, `linearized`, `encrypted` |
| `database` | `page_size`, `pages` where the header's count is current, `encoding`, `journal` (`rollback` or `wal`), `version`. |
| `archive` | `entries` and `first_entry`; for `zip`: `method` and `encrypted`; for `tar`: `format` (`posix`, `pax`, `gnu` or `ustar`); for `ar`: `format` (`deb`) where the first member is `debian-binary`; for `rar`: `version` (4 or 5); for `cfb`: `version` (3 or 4), `sector_size`, `streams`, `storages`, and `root_clsid` where the root entry has one; for `7z`: `version`, `entries`, `method`, the first folder's coders as 7-Zip names them, and `encrypted` where the header or a member is. |
| `compressed` | `method`, and `decoded_bytes` where the stream is read; for `gzip`: `operating_system`, and `modified` in seconds since 1970 and `name` where the header has them; for `zlib`: `window` in bytes and `level` (`fastest`, `fast`, `default` or `best`); for `bzip2`: `block_size` in bytes; for `xz`: `check`; for `zstd`: `content_size` where the frame gives it, `checksum` and `dictionary`; for `lzip`: `version` and `dictionary` in bytes; for `compress`: `max_bits` and `block_mode`; for `brotli`: `window_bits` and `meta_blocks`. The counts a lens reads on the way, the streams, blocks, frames, members or codes, ride with a reading through the lens ([lenses](../records/#tokens-through-a-lens)). |
| `encoded` | `decoded_bytes` |
| `random` | `entropy` in bits per byte and `chi_square`, the histogram's distance from a flat one over 255 degrees of freedom. |
| `font` | `tables` and `tags` for `ttf` and `otf`; `fonts` for `ttc`; `flavor` (`truetype` or `opentype`), `tables`, `unpacked_bytes`, and `packed_bytes` for `woff2`, for the WOFF formats; `version` and `font_bytes` for `eot`. |
| `data` | `texture`, `entropy`, and `period` with `period_strength` where found; `empty` has none. |

## Measured

Where no signature, header or whole read names a type, detection measures the bytes against rules
read from real data, and lists the types whose rules hold under the strength `measured`, between a signature and
the structure. Binary bytes are measured for pixel rows, a PCM stream, machine code and random
bytes; text for a log. Each rule's numbers come from one measurement over the corpus and the host
it ran on: the 70 PCM WAV files of Windows Media and the corpus WAV as the PCM positives, the corpus
BMPs and the host's as the pixel positives, the `.text` of System32's and SysWOW64's 7421 DLLs and
the corpus's executables as the code positives, Loghub's samples, Loghub's full Hadoop logs and the
Windows logs as the log positives, the random source as the random positive, and as negatives
every section that is not code, every binary file of a format TREX knows, the FLAC frames and the
compressed bodies, and the corpus's text. `examples/measure_detectors.rs` is that measurement,
one row per sample, reading every
statistic through `trex::measured`, the same code the detectors apply, and `--tables` writes the
byte models the code detector ships from the same rows.

The PCM rule decodes every layout and keeps the one whose samples cost the fewest bits between
neighbors, which names 16-bit stereo over 32-bit mono because the second channel's bytes are
then a signal of their own and not fraction bits; the lag-one correlation alone picked the true
layout for 18 of the 81 WAV data chunks, the bits for 74. A stream of one repeated value, a table
of addresses climbing by a stride, or a UTF-16 string table decodes as smooth too, so a stream
must also move, and its samples must center on zero: sound is centered on its level, and the 81
WAV data chunks measured a mean within 0.054 of zero in units of their spread, where the tables
measured 0.44 and above. Rows of pixels are smooth too, and a stable tone has a row period, so the
center tells them apart as well: where the PCM rule holds the rows are not named. The pixel rule
asks for a row period, a pixel period dividing it, smooth lanes under the pixel period, and the
correlation one pixel to either side of a row apart near the row's own, which an image gives
because it is smooth down its rows and across them. A table of fixed-size records whose fields
change slowly from one record to the next gives all of these too, and reads as pixel rows: the
icon bitmaps inside a Windows resource section are pixels, and the 232-byte event records of an
ETW trace are the false positives the measurement found, 14 of 2016 binary files, none of them in
the corpus. The row search starts at 64 KB blocks and doubles the block while two transforms of
it fit the cache the cores share, then averages the bytes in pairs once per level and refines the peak at
full resolution, until a peak is found or the lags cover half the input. The code rule scores the
bytes under each architecture's byte and four-lane models against a model of binary data that is
not code, so a run of zeros, which both models predict, scores near nothing, and the entropy band
keeps compressed and random bytes out, whose flat histograms score near zero under every model;
the x86-64 and x86 models are fitted on the 6534 code sections of System32 and SysWOW64, and name
their architecture for 3847 of 4103 and 2421 of 2423 sections of a kilobyte and more when each is
scored under models fitted without it, where the arm64 and powerpc models come from the corpus's
Mach-O fixtures alone, a few hundred bytes each.
The random rule is the chi-square of the histogram, which stays near its 255 degrees of freedom
for random bytes of any length and climbs with the length for anything with structure; a stream
compressed by a method for which TREX has no signature is as flat as random bytes, so every such format
in the corpus now has its signature. The log rule reads the templates TREX mines: a log's lines
each follow one of a few templates and open with a stamp, a number or a bracketed stamp; the
template share alone would name repetitive markup, which the lead keeps out. A real log's messages
differ: the 964 of Loghub's full Hadoop logs with twenty lines or more have 0.686 of their lines in
a shared template on average, so the floor is 0.6. The lines of a Java stack trace are indented and
open with no stamp, so the lead is counted over the lines that are not indented. A log is records
in time order, each with a message, so the lead is read as the value TREX's typed atoms give it, an
instant or a number, a date and a clock written as two numbers reading together as one time, and
it must move as a clock. Loghub's Apache sample goes back on 33 of its 1,999 steps, its lines
written a little out of order, and every full Hadoop log on 0.11% of its steps or fewer, so a
timestamp may go back on 2% of its steps. No number-led log measured goes back at all, where 425 of
the 463 DSL corpus listings that templates and lead alone read as logs go back on more than 0.5%,
a listing's offsets starting again at each block; and a number that rises by exactly 1 on half its
rises or more is counting lines. Every lead line of the Hadoop logs and of the Loghub samples the
clock keeps has a word after its lead, nine in ten must, and sorted numbers have none. A text's
lead lines can still be a table's rows: a database dump's COPY blocks have a stamp in a column of
their own. Where half the lead lines or more are in runs of twenty that TREX's table reading reads
as a table, with no word after the lead in the lead's own cell, the text is not a log. A log line's
message follows its lead in the same field, so Hadoop's retry messages, which split at their one
semicolon (`Already tried 3 time(s); maxRetries=45`) and read as a table, are still a log's lines.
The templates are mined last, for a text whose lead moves as a clock. Under these rules 856 of the
978 Hadoop logs read as logs, and 13 of Loghub's 16 samples: HPC's lines are out of time order,
OpenStack's open with the log file's own name, and HealthApp's are a bar table, which detection
names first. No text of the DSL corpus reads as a log, and of the corpus's other texts one does,
PRONOM's table of container signatures, whose rows of two record types no table reading takes.

## Types

| Name | Category | What it is | What confirms it | Lens |
|---|---|---|---|---|
| `png` | `image` | A PNG image, an animated one with its frames counted. | The signature `89 50 4E 47 0D 0A 1A 0A` and an IHDR chunk at 8. The pixels are read and detected inside it. | `png` |
| `gif` | `image` | A GIF image, one of several images with its frames counted. | `GIF8` and the version `7a` or `9a`. The first frame's pixels are read and detected inside it. | `gif` |
| `jpeg` | `image` | A JPEG image, under any of its coding processes. | `FF D8 FF` and segments that reach a start of scan after a frame header. The pixels are read and detected inside it. | `jpeg` |
| `bmp` | `image` | A BMP image. | `BM`, a reserved field of zero, a header size BMP writes, and a file size that covers the headers and fits in the bytes. The pixels are read and detected inside it. | `bmp` |
| `webp` | `image` | A WebP image. | `RIFF` and the form type `WEBP` at 8. | |
| `wav` | `audio` | WAV audio. | `RIFF` and the form type `WAVE` at 8. The data chunk's sample bytes are read and detected inside it. | `wav` |
| `flac` | `audio` | FLAC audio. | `fLaC` and a stream info block first. The frames are decoded and checked, and the samples detected inside it. | `flac` |
| `flac` | `audio` | FLAC audio. | `ID3`, an ID3v2 tag, and the `fLaC` marker with its stream info block after the tag, read and detected the same way. | `flac` |
| `mp3` | `audio` | An MPEG audio stream. | `ID3` or the frame sync `FF`, then the first valid layer III frame header within 2 KiB after the tag, or at the start where there is no tag, whose frame is followed by another matching header, ends where the input ends, or is cut short by the input's end while carrying a Xing, Info or VBRI frame. | |
| `mp2` | `audio` | An MPEG audio stream, layer II. | The same, with a layer II frame. | |
| `mp1` | `audio` | An MPEG audio stream, layer I. | The same, with a layer I frame. | |
| `mkv` | `video` | A Matroska file. | The EBML header `1A 45 DF A3` and a DocType of `matroska`. The Segment's Info and Tracks, read to the first Cluster, give the fields. | |
| `webm` | `video` | A WebM file. | The EBML header and a DocType of `webm`. The Segment's Info and Tracks give the fields. | |
| `avi` | `video` | An AVI movie. | `RIFF` and the form type `AVI ` at 8. The `hdrl` list's main header and stream headers give the fields. | |
| `flv` | `video` | A Flash Video file. | `FLV`, version 1 and a header of at least nine bytes. The `onMetaData` script tag, else the first audio and video tags, give the fields. | |
| `mpegts` | `video` | An MPEG transport stream. | The sync byte `47` repeating every 188, 192 or 204 bytes, the first at 0, or at 4 behind a timestamp. The program association table and the program maps in the packets give the fields. | |
| `ogg` | `audio` | An Ogg stream. | `OggS`, page version 0 and its flags, and the first packet where it opens a Vorbis, Opus, FLAC or Speex header. The logical streams of every page give the fields. | |
| `ogg` | `video` | An Ogg video stream. | `OggS`, page version 0 and its flags, and a first packet that opens a Theora, a Dirac or an OGM video header. The logical streams of every page give the fields. | |
| `midi` | `music` | A MIDI file. | `MThd` and a header length of 6. The file is read as its event stream and the stream detected inside it. | `midi` |
| `rmi` | `music` | A RIFF MIDI file. | `RIFF` and the form type `RMID` at 8. The data chunk's MIDI file is read and detected inside it. | `rmi` |
| `pdf` | `document` | A PDF document. | `%PDF-` and a version. | |
| `zip` | `archive` | A ZIP archive. | `PK 03 04` and a compression method, `PK 05 06` with no entries, or `PK 07 08` before a local file header. | |
| `gzip` | `compressed` | A gzip stream. | `1F 8B`, the deflate method and header fields gzip writes. Every member is inflated and checked, its contents are detected inside it, and a member that does not read says why in the evidence. | `gzip` |
| `zlib` | `compressed` | A zlib stream. | A two-byte header whose check passes, and a whole inflate whose Adler-32 matches, so a stream that is the whole input. Its contents are detected inside it. | `zlib` |
| `deflate` | `compressed` | A deflate stream. | No header at all: a raw inflate that reads every byte of the input as one stream. Its contents are detected inside it. | `deflate` |
| `brotli` | `compressed` | A brotli stream. | No header at all: a whole decode that reads every byte of the input as one stream. Its contents are detected inside it. | `brotli` |
| `bzip2` | `compressed` | A bzip2 stream. | `BZh`, a block size and the block magic. Every block is decoded and checked, the streams' contents are detected inside them, and a stream that does not read says why in the evidence. | `bzip2` |
| `xz` | `compressed` | An xz stream. | `FD 37 7A 58 5A 00` and the stream flags. Every block is decoded and checked and the index checked against them, the streams' contents are detected inside them, and a stream that does not read says why in the evidence. | `xz` |
| `zstd` | `compressed` | A Zstandard frame. | `28 B5 2F FD` and the frame header. Every frame is decoded and its checksum verified, the frames' contents are detected inside them, and a frame that does not read says why in the evidence. | `zstd` |
| `tar` | `archive` | A tar archive. | `ustar` at 257 and the header checksum. | |
| `7z` | `archive` | A 7z archive. | `37 7A BC AF 27 1C`, a major version of 0 and the signature header's CRC-32. The members are each detected as an input of its own, `box.7z/docs/a.txt`, read through the LZMA, LZMA2, BCJ x86, delta and copy coders, any other coder refused by name. | |
| `cfb` | `archive` | A Compound File, Microsoft's OLE2 structured storage: a Word 97 or Excel 97 document, a PowerPoint presentation, a Visio drawing, an Outlook message, a Windows installer. | `D0 CF 11 E0 A1 B1 1A E1`, a little-endian byte order mark, a version of 3 with a sector shift of 9 or of 4 with 12, and a mini sector shift of 6. | |
| `pe` | `executable` | A Windows executable. | `MZ` and the PE header it points at. The sections of its section table are each detected as an input of its own, `app.exe/.text`. | |
| `elf` | `executable` | An ELF executable. | `7F 45 4C 46`, its class, byte order and version. Its sections, or its loaded segments where the sections are stripped, are each detected as an input of its own, `lib.so/.rodata`. | |
| `macho` | `executable` | A Mach-O executable. | `FE ED FA CE` or `FE ED FA CF`, either way round, and a file type, or `CA FE BA BE` with an architecture count under 45 and a CPU type Mach-O names. The sections of its load commands are each detected as an input of its own, `tool/__TEXT/__text`, under the CPU's name in a universal binary. | |
| `class` | `code` | A Java class file. | `CA FE BA BE`, a version of 45 or more and a constant pool. | |
| `wasm` | `code` | A WebAssembly module. | `00 61 73 6D` and version 1. | |
| `tiff` | `image` | A TIFF image, or a raw photo on TIFF (NEF, DNG, CR2, ARW), one of several directories with them counted. | `II*\0` or `MM\0*`, and an offset of eight or more to the first image directory. The first directory's pixels are read and detected inside it. | `tiff` |
| `heif` | `image` | A HEIF image. | `ftyp` at 4 in a box of twelve bytes or more, with a major brand of `heic`, `heix`, `hevc`, `hevx`, `mif1` or `msf1`. | |
| `avif` | `image` | An AVIF image. | `ftyp` at 4 with a major brand of `avif` or `avis`. | |
| `cr3` | `image` | A Canon raw photo. | `ftyp` at 4 with the major brand `crx`. | |
| `mp4` | `audio` or `video` | An MPEG-4, QuickTime or 3GPP file. | `ftyp` at 4 with any other major brand, `M4A`, `M4B`, `M4P`, `F4A` and `F4B` audio and the rest video; or, with no file type box, a first box of `moov`, `mdat`, `free`, `skip` or `wide` and a movie box the box walk finds, audio where the tracks are audio alone. The movie box's tracks give the fields. | |
| `jp2` | `image` | A JPEG 2000 image. | The signature box `jP  ` at 4 with `0D 0A 87 0A` at 8, then a file type box with the brand `jp2`, `jpx` or `jpm`. | |
| `mj2` | `video` | A Motion JPEG 2000 movie. | The same signature box, then a file type box with the brand `mjp2`. | |
| `bpg` | `image` | A BPG image. | `BPG FB` and a pixel format of 0 to 5 in the next byte. | |
| `flif` | `image` | A FLIF image. | `FLIF`, one to four channels in the next byte's low bits, and a depth byte of `1` or `2`. | |
| `dicom` | `image` | A DICOM image. | `DICM` at 128, and the meta information group, 0002, at 132. The dicom cut reads a file that reads whole, and an image in it is read as a series of the one file for its fields. | `dicom` |
| `icc` | `image` | An ICC color profile. | `acsp` at 36 and a profile size of 128 or more at 0. | |
| `ttf` | `font` | A TrueType font. | `00 01 00 00` or `true`, then a table directory of one to 512 tables with an ASCII tag. | |
| `otf` | `font` | An OpenType font. | `OTTO` and the same table directory. | |
| `ttc` | `font` | A TrueType collection. | `ttcf`, a version of 1.0 or 2.0, and one to 1024 fonts. | |
| `woff` | `font` | A WOFF font. | `wOFF` and a flavor of `OTTO`, `00 01 00 00` or `true`. | |
| `woff2` | `font` | A WOFF2 font. | `wOF2` and the same flavors. | |
| `eot` | `font` | An Embedded OpenType font. | `LP` at 34 and a version of 1.0, 2.1 or 2.2 at 8. | |
| `ar` | `archive` | An ar archive, a Debian package among them. | `!<arch>` and a line feed, then a member header ending in the member magic. | |
| `rar` | `archive` | A RAR archive. | `Rar! 1A 07` and a version byte of 0, or 1 and 0. | |
| `lzip` | `compressed` | An lzip stream. | `LZIP`, a version of 0 or 1, and a dictionary size code from 12 to 29. Every member is decoded and checked, the members' contents are detected inside them, and a member that does not read says why in the evidence. | `lzip` |
| `compress` | `compressed` | A compress stream. | `1F 9D` and a largest code width of 9 to 16 in the next byte. The codes are decoded to the end of the data, their contents are detected inside them, and a stream that does not read says why in the evidence. | `lzw` |
| `ac3` | `audio` | An AC-3 audio stream. | `0B 77` and a sample rate code of 0 to 2 in the fifth byte. | |
| `aiff` | `audio` | An AIFF audio file. | `FORM` and the form type `AIFF` or `AIFC` at 8. The SSND chunk's sample bytes are read and detected inside it. | `aiff` |
| `dwg` | `image` | An AutoCAD drawing. | `AC10` and two version digits. | |
| `stl` | `model` | An STL model, binary or ASCII. | `solid`, then a whole read: a binary file exactly as long as its count of facets makes it, else ASCII facets to the end; a binary file that no `solid` opens, which no signature names, at the `read` strength, exactly as long as its count of one facet or more makes it with every corner of every facet three finite numbers. The mesh cut reads it, and its welded meshes are members a path names, `part.stl/mesh`. | `stl` |
| `ply` | `model` | A PLY model. | `ply`, a line end, and a whole read: the header to `end_header`, then the records it counts. | `ply` |
| `glb` | `model` | A GLB model, binary glTF 2.0. | `glTF`, version 2, the file's length, and a JSON chunk first that reads as a glTF document. The mesh cut reads it, and a walk opens it into its parts, `model.glb/json`, each encoded image once as `model.glb/images/0`, each view neither an image nor a primitive reads as `model.glb/views/0`, and each primitive `model.glb/meshes/0/0`. | `gltf` |
| `pcm` | `audio` | PCM samples with no header. | Measured ([measured](#measured)): of every layout of one to four bytes a sample, one or two channels, either byte order and either sign, the one whose decoded samples change least between neighbors, where its least smooth channel correlates at 0.9 or more, half its steps or more move, its mean is within 0.06 of zero in units of its spread, and the steps cost at most six bits a byte, over 3858 bytes or more. | |
| `pixels` | `image` | Raw pixel rows with no header. | Measured: where no PCM layout fits, a row period found by the adaptive search at a correlation of 0.9 or more, a pixel period of one to four bytes dividing it, the row's diagonal neighbors at 0.6 of its correlation or more, and every byte lane under the pixel period smooth to 0.7, over 3072 bytes or more. | |
| `code` | `code` | Machine code with no header. | Measured: the architecture whose four-lane byte model explains the bytes best over the model of binary data that is not code, by 0.3 bits a byte or more, where the entropy is between 3 and 7 bits a byte. | |
| `random` | `random` | Random bytes. | Measured: a chi-square of the byte histogram against a flat one at most 377 over 255 degrees of freedom, where random bytes exceed that once in a million, over 1280 bytes or more, five expected per value. | |
| `log` | `text` | A log. | Measured: twenty lines or more, six in ten of them in a template two or more lines share, and, of the non-blank lines that start with neither a space nor a tab, half or more led by a timestamp within eight tokens or by a number within two; the lead moving as a clock, back on at most 2% of its steps for a timestamp or 0.5% for a number, rising, and a number rising by exactly 1 on fewer than half its rises; nine in ten of the lines it leads having a word after it; fewer than half of them a table's rows. | |
| `sqlite` | `database` | An SQLite database. | `SQLite format 3` and a page size. | |
| `events` | `music` | The events of a MIDI file, its tracks merged by tick, or of one track of it. | The event stream TREX lays a MIDI file out as, `trexmidi` and its header, at the `structure` strength, with `format`, `tracks`, `events` and, for one track, `track` as fields. | `events` |
| `utf-8`, `utf-16le`, `utf-16be`, `utf-32le`, `utf-32be` | `text` | Text in that encoding. | A byte order mark, as far as the text behind it decodes; or, with no mark, a strict decode as UTF-16 of bytes that are not themselves four in five printable ASCII, into text that is four in five ASCII or has eight letters of one script; UTF-16, with a mark or without, where the text it decodes to reads as text ([UTF-16 text](#utf-16-text)). | `text` |
| `shift_jis`, `windows-1252`, `ibm037` and every encoding an XML declaration names beside UTF-8, UTF-16 and UTF-32 | `text` | Text in that encoding. | An XML declaration naming the encoding, found as XML's Appendix F finds one, and a whole decode of the bytes by the claim it makes, measured ([declared encodings](#declared-encodings)). The text is detected inside it. | `text` |
| `svg` | `image` | An SVG drawing. | An svg root element after an XML declaration, comments and a doctype, confirmed where the input ends with its closing tag. | |
| `gltf` | `model` | A glTF 2.0 document. | A whole parse of a JSON object whose `asset` names glTF version 2, listed before the `json` type it is written as. The json cut reads it. | `gltf` |
| `json` | `text` | JSON. | A whole parse of an object or an array. | `json` |
| `jsonl` | `text` | JSON Lines. | A parse of each line: nine in ten non-blank lines, and two or more, JSON records with a key of the template, the keys more than half of the records have (an array's keys its positions), where the whole is not one JSON text; the evidence names each line that is not JSON text and each record with none of the template's keys. | `jsonl` |
| `csv`, `tsv` | `text` | A table of separated values. | A strict read at the separator giving the most fields: two records or more, nine in ten of them with that many fields or one more, the lexer reading the separator at every split as a mark of its own outside a bracket pair, the columns that many, half the columns or more with one kind of value below the first row, two columns or more with a value on some row below it, two of them on half the rows or more where the first row does not read as a header, and no more than half the records opening with a space or a tab; the header read from each column, the first cell against the cells below it ([structured data](../pattern-syntax/#structured-data)). | `csv`, `tsv` |
| `xml` | `text` | An XML document. | A whole parse by XML 1.0's fifth edition, or by XML 1.1 where the declaration names version 1.1, with Namespaces in XML and the document's internal subset, each internal entity's text read once and what it adds counted at every reference rather than replaced, so an entity bomb reads in the time its declarations take, the evidence naming each entity whose references the reader keeps as written ([structured data](../pattern-syntax/#structured-data)); listed after the format it is written as where one is found, an `svg` drawing or a format the registry names; where the input opens with an XML declaration and does not read, the input's structure notes why. | `xml` |
| `yaml` | `text` | A YAML stream. | A whole parse by YAML 1.2.2 in which some document's root is a block mapping or sequence, every mapping's keys are unique and at least one value is written, or one that declares itself YAML, by a `%YAML` directive or by a comment naming it, the YAML language server's `yaml-language-server:` modeline or an editor's `mode: yaml`, `ft=yaml` or `filetype=yaml` ([structured data](../pattern-syntax/#structured-data)); weighed only where no JSON or XML reading takes the input, and listed after a format the registry names for it. | `yaml` |
| `base64` | `encoded` | A base64 payload. | A whole decode; see [base64](#base64). | `base64` |
| `text`, `data`, `empty` | `text`, `data`, `data` | Text, binary data, no bytes. | The structure: text where the bytes are well-formed UTF-8 and control bytes other than tab, line feed, vertical tab, form feed, carriage return and escape are fewer than 2% of them, with an entropy of 1 bit a byte or more where they have any; binary data otherwise. | `standard` |

## Formats the registry names

Beyond the formats TREX reads itself, detection names every format in
[PRONOM](https://www.nationalarchives.gov.uk/PRONOM/), the National Archives' format registry,
by the byte signatures DROID reads: the 2571 formats of signature file V125, 1930 of them with a
byte signature, and the 310 container signatures of the file of 19 January 2026, which name the
ZIP formats by the files inside them (a Word document by its `[Content_Types].xml`, an
OpenDocument text by its `META-INF/manifest.xml` and `content.xml`) and the formats packed as
Compound Files by their streams (a Word 97 document by its `WordDocument` and `CompObj` streams,
an Excel 97 workbook by its `Workbook` stream). `tools/pronom_table.py` compiles both files into
the three tables in `src/pronom`, `formats.tsv`, `signatures.tsv` and `containers.tsv`, whose first lines name
the versions they came from; `python tools/pronom_table.py --fetch` writes them again from the
newest files, and `--check` compares every compiled sequence with the registry's own text.

A format TREX reads itself, a PNG, a WAV, a ZIP archive, gains the registry's `puid` and `mime`
as fields on its own type, after the fields its header gives, and the registry's match as
evidence beside the detector's; the type's `name` and `version` fields stay the detector's own, a
gzip member's file name, a PDF's version. A format whose header the detector refutes, a gzip
opening followed by flag and system bytes gzip never writes, is not named by the registry's
signature either, and the input's structure notes the signature; where every byte outside the
signature is zero, a header that says nothing and so refutes nothing, the registry names the
input at the `signature` strength with that fact as evidence, which is how the registry's own
skeleton files, each a signature and nothing else, name their PUIDs. A format only the registry
names is a type of its own at the `signature` strength: its type is its first extension,
lowercase, through the names TREX gives the formats it reads (a `jpg` or `jfi` extension is `jpeg`, a `tif` is `tiff`),
or its PUID with a hyphen where the registry lists no extension (`fmt-111`); its category comes
from the registry's format type, then its MIME type's top level, then `data`:

| PRONOM format type | Category |
|---|---|
| Word Processor, Presentation, Spreadsheet, Page Description, Email | `document` |
| Text (Mark-up), Text (Structured), Text (Unstructured) | `text` |
| Image (Raster), Image (Vector) | `image` |
| Audio | `audio` |
| Video | `video` |
| Database | `database` |
| Aggregate | `archive` |
| Model | `model` |
| Dataset, GIS | `data` |
| None | The MIME type's top level where it is `image`, `audio`, `video`, `text`, `font` or `model`, else `data`. |

```console
$ trex detect fixture.mpg
[0..37700] video/m1v (signature) puid=fmt/649 name="MPEG-1 Elementary Stream": PRONOM signature 977 at 0, anchored at the start
[0..37700] data/data (structure) texture=data entropy=7.92; lens standard
$ trex detect --no-open fixture.docx
[0..22873] document/docx (confirmed) puid=fmt/412 name="Microsoft Word for Windows" version="2007 onwards" mime=application/vnd.openxmlformats-officedocument.wordprocessingml.document: PRONOM container signature 1030, Microsoft Word OOXML, the member [Content_Types].xml, PRONOM signature c1030.0.302 at 0, anchored at the start in [Content_Types].xml
[0..22873] archive/zip (confirmed) entries=12 method=deflate encrypted=false first_entry=[Content_Types].xml: signature at 0, compression method at 8
[0..22873] data/data (structure) texture=data entropy=6.53 period=2 period_strength=0.79; lens standard
[0..4624] data/data (structure) texture=data entropy=6.42 period=2 period_strength=0.72; lens standard
[4624..15964] image/jpeg (confirmed) width=395 height=512 channels=3 bits_per_channel=8 color=ycbcr process=baseline progressive=false exif=true decoded_bytes=606720: signature at 0, start of scan at 803; lens jpeg
    [0..606720] data/data (structure) texture=data entropy=0.09 period=2 period_strength=0.98; lens standard
  [4654..4774] image/tiff (confirmed) byte_order=big: signature at 0, first directory at 4, the tiff lens cannot read it: no image size; lens tiff
[15964..22873] data/data (structure) texture=data entropy=7.41 period=2 period_strength=0.65; lens standard
$ trex detect --no-open fixture.xls.cfb
[0..8704] document/xls (confirmed) puid=fmt/61 name="Microsoft Excel 97-2003 Workbook (xls)" version="8 & 8X" mime=application/vnd.ms-excel: PRONOM container signature 2010, Microsoft Excel 97 OLE2, the member Workbook, PRONOM signature c2010.0.2010 at 0, anchored at the start in Workbook
[0..8704] archive/cfb (confirmed) version=3 sector_size=512 streams=5 storages=0 root_clsid=00020810-0000-0000-c000-000000000046: signature at 0, version and sector shift at 26
[0..8704] data/data (structure) texture=data entropy=3.06 period=2 period_strength=0.97; lens standard
```

A format a container signature names is `confirmed`, its members matching it, and comes
before the archive it is packed as; where two such formats name one file, the one whose
signature checked more of its members comes first, an Android package before the Java archive
it also is. A ZIP-based format's byte signature alone, a `mimetype` member and no more, ranks
under TREX's own reading of the archive.

A signature is written as the registry writes it: hex bytes, `??` for any byte, `{n}`, `{n-m}`
and `{n-*}` for a gap of n, n to m, or n or more bytes, `[xx:yy]` for a byte in a range,
`[!xx]` for anything but, `[&xx]` for a byte with every bit of a mask set, and `(aa|bb)` for
alternatives, anchored at the start of the input, at its end, or nowhere. A signature holds one
or more sequences, all of which must match; a format holds one or more signatures, any of which
names it. Where two formats match and the registry gives one priority over the other, the other
is dropped, as DROID drops it: a PDF 1.4 is `pdf` with `puid=fmt/18`, not the generic PDF beside
it. Matching follows the signature file's own offsets, which DROID reads, where they differ from
the registry's text. On the skeleton test suite the registry publishes with its signatures, a
header-only file for every signature, each of the 1312 byte-signature skeletons and the 147
container skeletons, 66 over ZIP members and 81 over Compound File streams, names its own PUID
through the table built from the suite's own signature file (the generic Visio document's
signature is its versions' signature too, so the registry's priorities keep the versions), and
the test over the shipped table lists every skeleton whose name has moved since.

The tables are Crown copyright: they contain public sector information licensed under the
[Open Government Licence v3.0](https://www.nationalarchives.gov.uk/doc/open-government-licence/version/3/).

## Regions

The regions partition the input: every byte is in one, in order. A region found inside another,
a base64 payload inside a JSON object or an archive inside an executable, is inside it: on the
command line its lines follow the enclosing region's, indented two spaces, and on the other
surfaces it is in the enclosing region's own `regions`. An input that is one region with no other
inside it lists none.

In binary data a region is a format whose signature is found and whose header matches it, the format
that opens the input among them where the input runs on past it. It runs as far as the format
says: a PNG image to its IEND chunk, a RIFF file, a BMP image and a SQLite database by the size
their headers give, a ZIP archive to its end record, a tar archive to its two zero blocks, a PDF
document to its last end-of-file marker, a JPEG image to its end of image, a PE file to its last
section or its signature, and an ELF file to its last header table. A format whose header gives
no length runs to the end of the input. Text behind a byte order mark runs as far as it decodes,
to the first unit that is not a character or is a control character other than tab, line feed and
carriage return: where that is the whole input, the input is that text, and where it is not, the
text is a region and what follows is read on its own. A signature inside an input or a region of
its own format is part of it, since every member of a ZIP archive opens with the ZIP signature.

In text a region is a base64 run, a JSON object, or an svg element. A base64 run is a token the
lexer reads as base64, a quoted string with that shape, or the base64 inside a run the lexer keeps
whole, as a data URI's payload is. A JSON object is a brace pair the lexer matches that contains
a member and parses whole.

Between the regions found, the bytes read as their structure says: text, with its lines, or
binary data, each with its texture, its entropy and its byte period as [fields](#fields).

```console
$ trex detect --text 'x {"k": "aGVsbG8gd29ybGQhIQ=="} y'
[0..33] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=code entropy=4.27; lens standard
[0..2] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=code entropy=1; lens standard
[2..31] text/json (read) root=object depth=1: a whole parse of an object; lens json
  [9..29] encoded/base64 (read) decoded_bytes=13: a quoted string with the shape of base64, a whole decode to 13 bytes, its decoded bytes read as text; lens base64
      [0..13] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=mixed entropy=3.03; lens standard
[31..33] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=code entropy=1; lens standard
```

## Archives

An archive is read as its members. Given a ZIP or tar file, or a gzip file containing one,
`trex detect`, `trex.detect()` and `Get-TrexDetection` detect each member as an input of its own,
named under the file, `bundle.zip/docs/a.txt`, as a scan walks one
([archives](../matching/#archives)). An executable is read the same way, as its sections:
`app.exe/.text`, `lib.so/.rodata`, `tool/__TEXT/__text`, and each architecture of a universal
binary under its CPU's name, `tool/arm64/__TEXT/__text`. Every member of an executable carries
what its header says about the executable, `architecture`, `bits` and `byte_order`, and a section
the header marks code (a PE section flagged executable, an ELF section or segment of
instructions, a Mach-O section of instructions) carries `executable=true` and is `code/code` at
the `structure` strength whatever its size, with a note of what the measured code detector reads
in the same bytes: the same architecture, another, or no code in them. A member a path names on
its own, `app.exe/.text`, is read the same way ([tokens through a lens](../records/#tokens-through-a-lens)).
A SQLite database is a container too: its members are `sqlite_schema`, each table as the record
stream TREX lays its rows out as from the file's b-tree pages, each index as references to the
rows in index order, and `sqlite_free` where free space contains records that fit no single table; each
carries the database's `page_size`, `encoding`, `journal`, `pages` and `freelist`, and a table's
`table`, `columns`, `declared`, `rows`, `deleted`, `orphans`, `indexes`, `without_rowid`,
`rootpage`, `tree_pages` and `depth`, an index's `index`, `table`, `columns`, `entries`, `unique`
and `partial`. A member is `database/rows` at the `structure` strength, the stream naming itself,
and reads through the `rows` cut ([databases](../pattern-syntax/#databases)).
A Compound File, Microsoft's OLE2 structured storage (a Word 97 or Excel 97 document, a
PowerPoint presentation, a Visio drawing, an Outlook message, a Windows installer), is read as its
streams, each a member named by its storage path, `report.doc/WordDocument`,
`book.xls/_VBA_PROJECT_CUR/VBA/Module1`, through the file's allocation table, its directory and
its mini stream. A stream's directory name may open with a control character, `\x01CompObj`; the
path drops it, as the registry's container signatures write the name, and the member's `name`
field keeps it, beside the stream's `size`. The registry's OLE2 container signatures name the
document the streams make, `document/doc` or `document/xls`, before the `archive/cfb` it is
packed as ([the registry](#formats-the-registry-names)).
An animated PNG is read as its frames, members named by their number, `anim.png/1`, each a PNG of
its own carrying the frame's `frame`, `width`, `height`, `x_offset`, `y_offset`, `delay` in seconds,
`dispose` and `blend`; the file itself, kept whole, is its default image with `frames` among its
fields.
A GIF of several images is read as its frames the same way, `anim.gif/1`, each a GIF of its own on
a screen of the frame's size with the color table the frame uses, carrying `frame`, `width`,
`height`, `x_offset`, `y_offset`, `delay` in seconds, `dispose` (`unspecified`, `none`,
`background` or `previous`) and `transparency`, the transparent index, where the frame has one;
the file itself, kept whole, is its first frame with `frames` and `loops` among its fields. A GIF
of one image is not a container.
A TIFF of two or more directories, the SubIFDs counted, is read as its directories, `scan.tif/1`
and `scan.tif/1/2` for the second SubIFD of the first, each a TIFF of its own containing the
directory's values, strips, tiles and JPEG tables with its offsets rewritten and its pointers to
other directories dropped, carrying `directory`, `width`, `height`, `channels`,
`bits_per_channel`, `compression`, `color` and `subfile` (`full`, `reduced`, `page` or `mask`);
the file itself, kept whole, is its first directory with `directories` among its fields. A TIFF
of one directory is not a container.
A 7z archive is read as its members, `box.7z/docs/a.txt`, each decoded through its folder's
coders, LZMA, LZMA2, BCJ x86, delta and copy, and checked against its CRC-32; a member under any
other coder, PPMd, BZip2, Deflate, the ARM filters or 7zAES among them, is reported by the coder's
name, and an archive whose header is encrypted is reported whole. An xz, bzip2, Zstandard, lzip or
compress file containing a ZIP, a tar or a SQLite database is read as its members, as a gzip one is.
A MIDI file's tracks are members a path names, `song.mid/2` or `song.mid/Soprano`, each the
track's events as a stream timed by the whole file's tempo map, carrying `track`, `name`,
`events` and `notes`; a walk does not open the file, which reads whole as its tracks merged
through the `midi` lens, and a member is `music/events` at the `structure` strength
([music](../pattern-syntax/#music)).
A GLB file is read as its parts: its JSON chunk, `model.glb/json`; each encoded image in a buffer
view, once, `model.glb/images/0`, numbered among the document's images by the first image read
from that view; each buffer view neither an image nor a mesh primitive reads, `model.glb/views/0`;
and each primitive of each mesh, `model.glb/meshes/0/0` for mesh 0's primitive 0, a mesh member
containing the primitive's positions and triangles with `vertices` and `faces` as fields, which the
mesh cut reads. A view a primitive reads is reached through that primitive and the JSON chunk,
so the bytes of an attribute other than `POSITION`, a normal or a texture coordinate, are in no
member. A part that does not read is reported by its name, and the file itself, kept whole, reads
through the `mesh` cut. An STL file's corners welded into vertices are members a path
names, `part.stl/mesh` by equal value and `part.stl/mesh/writing` by equal writing, each a mesh
member the same way; a walk does not open the file, which reads whole as its facets, and an STL
inside an archive a walk opens is read as its two welds, as a MIDI file there is read as its
tracks ([meshes](../pattern-syntax/#meshes)).
A media container is read as its streams, each a member named by its kind, `clip.mkv/video`,
`clip.mkv/audio`, `clip.mkv/audio-2`, `clip.mkv/subtitle`: a Matroska or WebM file by its
Clusters' blocks, the lacing undone; an AVI by its data chunks; an FLV by its tags, with a
`script` member containing its metadata; an MPEG transport stream by the PES packets of each PID
its program maps name; an MP4, M4A, QuickTime or 3GP file by its sample tables, every sample
the tables list; and an Ogg file by the packets of each logical stream. A stream is handed over
in its codec's standalone form where the codec has one: an H.264 or HEVC stream as an Annex B
byte stream with its parameter sets written in and an AAC stream as ADTS frames, as ffmpeg's
filters write them; a FLAC stream in an Ogg as a native FLAC file; an OGM stream as its codec's
frames; any other as stored, the container's framing taken off. Each member is typed by the
container's header at the `structure` strength, `video/h264`, `audio/aac`, or `audio/pcm` with
the layout the samples cut reads, and carries the header's fields: `encoding`, `kind` (`video`,
`audio`, `subtitle` or `data`), the `track`, `stream`, `pid` or `serial` that names the stream,
`width`, `height` and `frame_rate` of a video stream, `sample_rate`, `channels` and
`bits_per_sample` of an audio one, and `duration` and `language` where the header gives them;
the signatures found in its bytes, an ADTS or an AC-3 frame, follow it. A stream the input cuts
short ends at the cut, which is reported by name; a file whose header names no stream is read
whole, and the walk says why.
`trex detect` and `Get-TrexDetection` detect the archive, the executable, the database, the
Compound File, the animated image, the TIFF or the media container itself first, then each of
its members: `archive/zip`, `archive/tar`, `archive/7z`, `compressed/gzip`, `compressed/xz`,
`executable/pe`, `database/sqlite`, `archive/cfb`, `image/png`, `image/gif`, `image/tiff`,
`video/mkv`, `video/mp4` or `audio/ogg`, with the fields its header gives. `--no-open` and
`-NoOpen` detect it as itself alone, and Python's `detect(path=...)` reads the one file it
names as itself.
A tar's sparse file, of the old GNU form or a pax one, is a member read through its map with
its holes as zeros.

## Base64

A run of the base64 alphabet whose length is a multiple of four, and that decodes whole, is base64
where the bytes it decodes to read as a format or as text. Where they have no type, as a key's or a
hash's bytes are, the run is base64 where nothing explains it better than random base64 does: its
own byte differences, the typography of the rest of the input (how its words move between upper
case, lower case, digits and other bytes, and which bytes each contains), and a model of the rest's
bytes, with every copy of the run left out, each cost more than the six bits a character random
base64 costs. A list of words between slashes, such as `INT8/BF16/FP16`, and a run of hex digits
alone are names. A whole input has no rest to read it against, so a lone run whose bytes have no
type is base64 where the lexer keeps it whole as a high-entropy run and its byte differences show
no structure.

## Declared encodings

Text that opens with an XML declaration naming an encoding, `<?xml version="1.0"
encoding="Shift_JIS"?>`, is read in it: its type is the encoding by the label that spells its
name, `shift_jis`, in the `text` category at the `read` strength, and the `text` lens decodes it
to UTF-8, which is detected inside it, the XML document among its types. The declaration is found
as XML 1.0's Appendix F finds one: the bytes `<?xml` in an encoding that writes ASCII's characters
as ASCII, or `4C 6F A7 94` in an EBCDIC page, the page whose reading of the declaration names that
page. A declaration of UTF-8, UTF-16 or UTF-32 makes no such type: text in those is read by its
byte order mark or its units, and where the declaration names another kind of encoding than they
show, the evidence says so, `the XML declaration names iso-8859-1, and the text is UTF-8 by its
byte order mark, which it is read as`.

TREX decodes every encoding of the WHATWG Encoding Standard by its decoders and index tables,
UTF-32, and the EBCDIC pages IBM037, IBM500, IBM875 and IBM1026 by the Unicode Consortium's
mappings, each in the standard's fatal mode, so a byte for which the encoding has no character
is an error. `tools/encoding_tables.py` writes the index tables and the labels into `src/encoding` from
the corpus's copies of the standard's files and the mappings, and `--check` compares the files in
the crate with them. A declaration naming an encoding TREX does not decode, the replacement
encoding among them, is noted by the input's structure, and the `text` lens refuses the input,
naming the encoding.

The name a declaration gives is a claim about the bytes, and detection measures it. A label is
read as the encoding it names by its own definition, ISO-8859-1 for `iso-8859-1` and `latin1`,
US-ASCII for `us-ascii`, ISO-8859-9 and ISO-8859-11 for theirs, and as the encoding in which
files so labeled are written: the page the Encoding Standard maps the label to, windows-1252 for
ISO-8859-1 and US-ASCII, windows-1254 for ISO-8859-9 and windows-874 for ISO-8859-11, and UTF-8
for every label but a Unicode one, where the bytes are UTF-8 with a character of two bytes or
more. Of the readings that decode, the one kept gives the fewest control characters other than
tab, line feed, carriage return and the line ends of the document's version, then the fewest
words of more than one writing system, Han, kana and hangul counting as one, then the fewest
characters made from bytes above 0x7F; the declared reading wins a tie, and a reading kept over
it is named in the evidence with both readings' counts. `notes.xml` declares ISO-8859-1 and
quotes its text with the bytes 93 and 94, windows-1252's curly quotes, which ISO-8859-1 reads as
control characters:

```console
$ trex detect notes.xml
[0..74] text/windows-1252 (read) encoding=windows-1252 declared=iso-8859-1 byte_order_mark=false: an XML declaration naming iso-8859-1, declared ISO-8859-1, read as windows-1252: read as windows-1252 they give 0 control characters, 0 words of more than one writing system and 3 characters from bytes above 0x7F, against 2, 0 and 3 read as ISO-8859-1; lens text
    [0..79] text/xml (read) root=note version=1.0 depth=1 encoding=iso-8859-1 puid=fmt/101 mime="application/xml, text/xml": a whole parse as XML 1.0: 1 element under the root note, PRONOM signature 34 at 0, anchored at the start; lens xml
    [0..79] text/text (structure) encoding=utf-8 lines=2 line_ending=lf texture=code entropy=4.98; lens standard
[0..74] text/xml (signature) puid=fmt/101 name="Extensible Markup Language" version=1.0 mime="application/xml, text/xml": PRONOM signature 34 at 0, anchored at the start
[0..74] data/data (structure) texture=code entropy=4.85; lens standard
```

Over the W3C XML conformance suite, eight documents declare ISO-8859-1 over a byte ISO-8859-1
reads as a control character, 0x80 or 0x8C, or 0x85 in a document of version 1.0, and each reads
as windows-1252, the byte as `€`, `Œ` or `…`; in a document of version 1.1, 0x85 is NEL, a line
end, and the declared reading is kept.

## UTF-16 text

Bytes are read as UTF-16 only where the text they decode to reads as text: behind a byte order
mark, the text as far as it decodes, and with no mark, the text a strict decode gives. Pixels
decode too: an RGBA picture whose first pixel is near white opens `FF FE`, and its bytes decode as
UTF-16 as far as the picture runs. A decoded text reads as text where its spectral entropy is
0.559 or more, or where the fused reading of 24 readings of its profile scores it as text: the
share of its tokens that are words and of supertokens, and each axis's means and shares over its
tokens. Otherwise the input is the bytes it is, and a region behind a mark reads as data. A
text behind a mark of fewer than 16 code units is too short to read and is UTF-16 as its mark
says: a file that is only the mark is an empty text.

The fused reading is a logistic regression whose weights are in `src/measured/utf16.tsv`, fitted
by `examples/measure_utf16.rs --fit` on the texts of the corpus and on tldr's pages in 38
languages and glibc's message catalogs, each written as UTF-16 and read in its own byte order
against the other. On the texts held out of the fit, it read as text 16,059 of the 16,093 that a
strict decode reads in their own byte order, none of the 26 that a strict decode reads in the
other order, nor the one binary a strict decode reads; behind a mark, it read 11 real UTF-16
files as text and none of 23 picture regions. Japanese and Chinese, written without spaces, lex a
run of characters as one word, and read as text by their entropy.

The line windows, `--head`, `--tail` and `--lines` and the `head`, `tail` and `lines` commands,
read part of an input, and decode it by its byte order mark alone.

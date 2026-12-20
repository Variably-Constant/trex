---
title: Records
linkTitle: Records
weight: 70
---

TREX reads an input as tokens, and cuts it into records: lines, paragraphs, blocks, the runs
between two matches of a pattern, or units an axis finds with no delimiter at all. A record
query asks which of several patterns each record contains. Templates and patterns built
from records are on the [building patterns](../building-patterns/) page. The flags and
parameters are on the [CLI](../cli/#scan) and [PowerShell](../powershell/records/) pages.

## Tokens

Each token has a kind and a span; a typed token's text parses as its kind. Whitespace tokens
are kept in the stream, and a pattern never matches one.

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

$ trex tokens --text 'f(a, [b])'
[0..1] word "f"
[1..2] open "("
[2..3] word "a"
[3..4] punct ","
[5..6] open "["
[6..7] word "b"
[7..8] close "]"
[8..9] close ")"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"retry 3 times in 1500ms from 10.0.0.1";
let kinds: Vec<(&str, &[u8])> = trex::lexer::lex(text)
    .iter()
    .filter(|t| t.is_significant())
    .map(|t| (t.kind.name(), &text[t.span()]))
    .collect();
assert_eq!(kinds[4], ("duration", &b"1500ms"[..]));
assert_eq!(kinds[6], ("ip", &b"10.0.0.1"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [(t.kind, t.start, t.end, t.text, t.value) for t in trex.tokens("retry 3 times in 1500ms from 10.0.0.1")]
[('word', 0, 5, 'retry', None), ('number', 6, 7, '3', 3), ('word', 8, 13, 'times', None), ('word', 14, 16, 'in', None), ('duration', 17, 23, '1500ms', 1500000000), ('word', 24, 28, 'from', None), ('ip', 29, 37, '10.0.0.1', 167772161)]
>>> [t.kind for t in trex.tokens("f(a, [b])")]
['word', 'open', 'word', 'punct', 'open', 'word', 'close', 'close']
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

PS> Get-TrexToken 'f(a, [b])' | Select-Object Kind, Text

Kind  Text
----  ----
word  f
open  (
word  a
punct ,
open  [
word  b
close ]
close )
```
{{< /tab >}}
{{< /tabs >}}

`trex tokens`, `Get-TrexToken` and `trex.tokens` leave whitespace out unless `--whitespace`,
`-IncludeWhitespace` or `whitespace=True` asks for it, and `trex tokens --json` carries each
token's value as `Get-TrexToken` and `trex.tokens` do: Python's value is the one `Match.value`
reads, a duration in nanoseconds and an address as the integer of its bits. The kinds are the
[token atoms](../pattern-syntax/#token-atoms) a pattern names.

### Tokens through a lens

A lens reads the input before its tokens are listed, and a listing given none reads through
`detect` ([detection as the default reading](../detection/#detection-as-the-default-reading)). A
cut lens turns bytes into tokens, and an unwrap lens turns bytes into the bytes they decode to. A
pattern file declares lenses of its own ([lenses](../pattern-files/#lenses)).

| Lens | Reads |
|---|---|
| `standard` | The cut that patterns read. |
| `compress` | The cut whose tokens a compressor codes: path commands apart from their numbers, signed numbers whole, the typed recognizers off except hex colors. |
| `text` | Text in UTF-16 or UTF-32, UTF-8 behind a byte order mark, or the encoding an XML declaration names, read as UTF-8; a declared encoding is a claim weighed against the bytes, the reading TREX's text signals favour kept ([declared encodings](../detection/#declared-encodings)). |
| `base64` | A base64 payload, read as the bytes it decodes to. |
| `gzip` | A gzip file, every member inflated and checked against its trailer, read as the bytes it decodes to; each byte maps back to the compressed bytes whose code made it. |
| `zlib` | A zlib stream, inflated and checked against its Adler-32, read as the bytes it decodes to, mapped the same way. |
| `deflate` | A raw deflate stream, with no framing to check it against, inflated and read as the bytes it decodes to, mapped the same way. |
| `xz` | An xz file, every block's LZMA2 data decoded behind its delta and BCJ x86 filters, every CRC-32, CRC-64 or SHA-256 check verified and the index held against the blocks, read as the bytes its streams decode to; each byte maps back to the compressed bytes whose symbol made it; `streams`, `blocks` and `filters` ride with the reading. A stream's blocks are decoded across the cores where their headers state their sizes, as `xz -T` writes them. The PowerPC, ARM, ARM-Thumb, SPARC, IA-64, ARM64 and RISC-V filters are refused by name. |
| `lzip` | An lzip file, every member's LZMA data decoded and checked against its CRC-32 and sizes, read as the bytes the members decode to, mapped the same way; `members` rides with the reading. |
| `bzip2` | A bzip2 file, every block decoded through its Huffman tables, the move-to-front and run-length stages and the inverse Burrows-Wheeler transform, checked against its CRC-32 and the stream's combined one, read as the bytes its streams decode to; each byte maps back to the block that made it; `streams` and `blocks` ride with the reading. A file of two blocks or more has its blocks decoded across the cores, each from the magic that opens it. |
| `zstd` | A Zstandard file, every frame's blocks decoded, the literals through their Huffman code and the sequences through their finite-state-entropy codes with the three repeat offsets, skippable frames stepped over and each frame's checksum verified, read as the bytes its frames decode to; each byte maps back to the block that made it; a frame that names a dictionary is refused by its id; `frames` and `blocks` ride with the reading. |
| `lzw` | A compress file, the `.Z` of Unix compress, its LZW codes of nine to sixteen bits decoded with compress's clear code and padding, read as the bytes it decodes to; each byte maps back to the code that made it; `max_bits` and `block_mode` ride with the reading. The lens is named `lzw` since `compress` names the cut above. |
| `brotli` | A brotli stream, its meta-blocks decoded through their prefix codes, block types, context maps and the static dictionary with its 121 transforms, read as the bytes it decodes to; each byte maps back to the command that made it; `window_bits` and `meta_blocks` ride with the reading. |
| `wav` | A WAV file, read as the sample bytes of its data chunk, each byte mapped to its own byte of the file; the fmt chunk's `encoding`, `sample_rate`, `channels` and `bits_per_sample` ride with the reading as its fields. |
| `aiff` | An AIFF or AIFF-C file, read as the sample bytes of its SSND chunk past the chunk's offset, each byte mapped to its own byte of the file; the COMM chunk's `encoding` (`pcm` for an AIFF and for AIFF-C's `NONE`, `twos`, `sowt`, `in24`, `in32` and `raw `, `float` for `fl32` and `fl64`, `alaw`, `mulaw`, `ima_adpcm`, or the compression type's own characters), `sample_rate` from its 80-bit extended float, `channels`, `bits_per_sample` as the width of the container a sample is stored in, `byte_order` and `signed` for PCM and floats, `samples` and `duration` ride with the reading as its fields. |
| `flac` | A FLAC stream, every frame decoded as RFC 9639 lays it out: the header's CRC-8 and the frame's CRC-16 checked, the constant, verbatim, fixed-predictor and linear-predictor subframes undone with their Rice-coded residuals and wasted bits, the side channel restored to left and right, and the stream info's MD5 verified over the samples; read as the samples interleaved, little-endian and signed, each at the stream's own depth in the fewest whole bytes that hold it, as the stream stores them, so a 12-bit stream reads as samples of -2048 to 2047 held in sixteen bits; each sample maps back to the frame that made it; `encoding`, `sample_rate`, `channels`, `bits_per_sample` as the stream's depth, `byte_order`, `signed`, `samples`, `duration` and `frames` ride with the reading. A frame that disagrees with the stream info in its channels, depth, rate, block size or length refuses the stream naming the frame and the field; a stream that starts at a frame header reads by that header, and an ID3v2 tag before the marker is skipped. |
| `bmp` | A BMP image, read as its pixels, rows top first with the padding dropped, each pixel red, green, blue and alpha where the file has one at eight bits a channel, 24- or 32-bit rows and 16-bit words; an image of one to eight bits a pixel, of palette indexes or RLE runs, as its stored indexes, a byte each, with the palette after them, each entry red, green, blue and an opaque alpha; a byte of a pixel maps back to the bytes that stored the pixel, and an entry to its bytes of the palette; `width`, `height`, `channels` and `bits_per_channel` ride with the reading, and over indexes `row_bytes`, `color=palette`, `palette_at` and `palette_entries`. |
| `png` | A PNG image, read as its stored samples, rows top first: the chunks checked by their CRCs, the image data inflated, each row's filter undone and the seven passes of an interlaced image woven into rows, each row the fewest bytes its samples fill, a sample at the file's own depth of 1, 2, 4, 8 or 16 bits, sixteen big-endian; a palette image's indexes with the palette after them, each entry red, green, blue and the alpha the transparency gives it; a gray or color image the transparency makes partly transparent as its pixels, eight bits a channel or sixteen big-endian with the transparency's alpha; a byte maps back to the bytes of the image data whose code made its row, and an entry to its three bytes of the palette; `width`, `height`, `channels`, `bits_per_channel`, `row_bytes`, at sixteen bits `byte_order`, and for a palette `color=palette`, `palette_at` and `palette_entries` ride with the reading. |
| `gif` | A GIF image, read as the stored indexes of its first frame, rows top first, a byte a pixel: the LZW codes decoded and the four passes of an interlaced image woven into rows, with the color table the frame uses after them, each entry red, green, blue and an alpha of zero for the index a graphic control extension names transparent and 255 for the rest; an index maps back to the bytes of the image data holding the code that made it, and an entry to its three bytes of the table; `width`, `height`, `channels`, `bits_per_channel`, `row_bytes`, `color=palette`, `palette_at` and `palette_entries` ride with the reading. |
| `jpeg` | A JPEG image, read as its pixels, rows top first, under every coding process the standard has in use: baseline and extended Huffman coding at eight and twelve bits, progressive, lossless, the arithmetic coder, and JPEG-LS with its HP color transformations; the coefficients run through libjpeg's integer inverse DCT, chroma upsampled with its triangle filter and the colors converted as the JFIF and Adobe markers say, so the rows equal libjpeg-turbo's byte for byte, CMYK inverted as Pillow gives it, a lossless image's components as stored; eight bits a channel, or sixteen big-endian where the file stores wider samples; a byte of a pixel maps back to the scan bytes holding the codes of its block, in a progressive image those of the first scan, and a lossless sample to its own code; `width`, `height`, `channels`, `bits_per_channel` and, at sixteen bits, `byte_order` ride with the reading. |
| `tiff` | A TIFF image, read as the stored samples of its first directory, rows top first: strips or tiles stored as they are, PackBits, LZW in either of its code orders, Deflate, CCITT Group 3 and Group 4 fax coding, horizontal differencing undone and either fill order, the tiles put together into rows, a sample of one to thirty-two bits at its own depth, one of whole bytes in the file's byte order, each row the fewest bytes its samples fill, a planar image's planes one after another, white-is-zero and CMYK as stored, a palette image's indexes with its colormap after them, each entry red, green, blue and an opaque alpha at sixteen bits little-endian, so the values equal tifffile's; a JPEG-coded image, JPEG with the tables the JPEGTables tag gives and old-style JPEG rebuilt as libtiff rebuilds it, and YCbCr as their pixels, converted to RGB with libtiff's tables from the file's coefficients and reference black and white, at eight bits or sixteen big-endian; a byte maps back to the strip or tile holding it, and to its own byte where the samples are stored as they are; `width`, `height`, `channels`, `bits_per_channel`, `color`, `compression`, `row_bytes`, `plane_bytes` for planes stored apart, at sixteen, twenty-four and thirty-two bits `byte_order`, `white_is_zero` where the samples count up toward black, for a palette `palette_at`, `palette_entries` and `palette_bits`, and `directories` where the file has two or more ride with the reading. |
| `dsf` | A DSF file, read as the DSD samples of its data chunk as stored: each channel's samples a bit each, in blocks of `block_bytes`, a block of each channel after another; each byte maps back to its own byte of the file; `encoding=dsd`, `sample_rate`, `channels`, `bits_per_sample=1`, `bit_order` (`low` where a byte's lowest bit is its first sample, as the header's 1 bit a sample says, `high` where its highest is, as its 8 says), `samples` (a channel's) and `block_bytes` ride with the reading, from which the [`bits`](#tokens-through-a-lens) cut reads a channel as atoms of a bit in that order, a block a row: `dsf bits{channel=1}`. |
| `samples` | PCM bytes read as a stream of samples, each read in its stored form (8, 16, 24 or 32-bit integers of either sign and byte order, at the stored depth the fields give, 32 or 64-bit floats); the cut keeps the layout and no token, so a position counts samples, and the tokens a scan reads, one a sample of kind `sample`, the runs over the frames as supertokens with the roles `silence`, `clip`, `steady` and `moving`, and the waves, one a cycle of the frame mean, as a layer over them ([samples](../pattern-syntax/#samples)). The layout comes from the fields the lenses before it carried (`encoding`, `bits_per_sample`, `channels`, `sample_rate`, `byte_order`, `signed`, as `wav` gives them), else from the [measured](../detection/#measured) PCM detector, and a body on the lens overrides any key: `samples{bits=16,channels=2,little,signed,rate=44100}`, with `big`, `unsigned`, `float` and `int` as the other flags. Bytes none of the three lay out are refused with a message saying what was tried; bytes past the last whole frame are not a position. A listing of this cut shows each sample's value with its channel `x`, its frame `y`, its first bit and its width, and is not refused for the NUL bytes among the samples. |
| `pixels` | Pixel rows read as the stored values of their channels, one to four channels of one to thirty-two bits each, packed as the rows the lens before it handed over; the cut keeps the layout and no token for a pixel, so a position counts pixels, and the tokens a scan reads, one a pixel of kind `pixel` with the form in which a view keeps its values, the runs inside each row as supertokens with the roles `blank`, `flat` and `textured`, the rows as a layer over them, and the raster axes over every pixel, are made from the layout when a scan first needs them and kept ([pixels](../pattern-syntax/#pixels)). A palette image's pixels are its indexes, with the color its palette gives each beside it, and CMYK inks have beside them the red, green and blue they leave; a scan reads the colors. The layout comes from the fields the lenses before it carried (`width`, `height`, `channels`, `bits_per_channel`, `byte_order`, `row_bytes`, `plane_bytes` and a palette's, as `bmp`, `png`, `gif`, `jpeg` and `tiff` give them), else from the [measured](../detection/#measured) pixel detector, and a body on the lens overrides any key: `pixels{width=640,channels=3,bits=12}`, with `height`, `little` and `big` as the other keys. Bytes none of the three lay out are refused with a message saying what was tried; bytes past the last whole pixel are not a position. A listing of this cut shows each pixel's stored value with its position, its first bit and its width, and is not refused for the NUL bytes among the pixels. |
| `bits` | Bit-packed bytes read as atoms of 1 to 64 bits on a grid the body sets, `bits{width=12,high,first=0,stride=880,across=73}`: `width`, the one key every body needs; `high` or `low`, the order in which a value's bits are read, high where neither is written; `first`, the bit at which the first row starts; `stride`, the bits from one row's start to the next's; `across`, the atoms in a row; `rows` and `last`, how many rows and the atoms of the last; and `signed`, which reads each atom as its two's complement. Over a [`candump`](#tokens-through-a-lens) lens's slots or records a row is a frame. The cut keeps the layout and no token, so a position counts atoms, and a listing shows each atom's value, its position, its first bit and its width; the tokens a scan reads, one an atom of kind `atom`, are made from the layout, a bounded pattern's from only the windows the kept ranges of each chunk allow ([bits](../pattern-syntax/#bits)). |
| `instructions` | Machine code cut as one token an instruction, each of kind `instruction` with its class in the kind (`call`, `ret`, `jump`, `branch`, `mov`, `stack`, `arith`, `logic`, `compare`, `string_op`, `syscall`, `system`, `nop`, `vector`, `invalid`), the basic blocks as supertokens with the roles `entry`, `body`, `exit`, `pad` and `data`, and the functions and the prologues as layers over them ([instructions](../pattern-syntax/#instructions)). The layout comes from the fields the lenses before it carried (`architecture` and `bits`, as an executable's section carries them), else from the [measured](../detection/#measured) code detector, and a body on the lens overrides either: `instructions{arch=x86-64}`, `instructions{arch=x86,bits=16}`, `instructions{arch=arm64}`. Bytes none of the three lay out are refused with a message saying what was tried. A listing of this cut is not refused for the NUL bytes among the instructions. |
| `rows` | A database member's record stream, which [`sqlite`](../detection/#archives) lays a table out as, cut as one token a cell, a text cell's head carrying the whole text with the text's own tokens after it, and a rowid before each row; the rows are the supertokens, live, deleted or orphan, and the cells, the text's own groupings, the pages, the subtrees of the b-tree and an index's keys are layers ([databases](../pattern-syntax/#databases)). The stream names itself, so the cut takes no body; bytes that are not a stream are refused saying so. A listing of this cut is not refused for the NUL bytes among the cells. |
| `midi` | A MIDI file, read as TREX's event stream: the tracks of a format 1 file merged by tick, the tracks in order at one tick, a format 2 file's one after another, each event with its track, its tick, its delta, its time under every tempo event and, where a tempo event is outside the first track, the specification's time too, and its bytes with running status restored; each event's record maps back to the file bytes it came from; the header's `format`, `tracks`, `ticks_per_beat` or `frames_per_second` and `ticks_per_frame`, with `events`, `notes`, `duration`, `tempo` and `tempo_tracks`, ride with the reading. |
| `rmi` | A RIFF file of form `RMID`, read as the MIDI file in its data chunk, each byte mapped to its own byte of the file. |
| `candump` | A CAN bus trace as `candump -l` writes it, `(time) interface ID#DATA` a line, remote and error frames passed over and CAN FD's `##` read; with `{id=0x3D2}`, that ID's data frames' payloads, each in a slot as wide as the longest of them, a shorter payload padded with zeros; with no body, every data frame as a Linux `struct can_frame` record of 16 bytes, or 72 where any frame is CAN FD, the ID little-endian with its extended bit set; each byte maps back to the hex digits that write it, a slot's padding to the end of its frame's digits; `id`, `frames` and `slot`, or `frames` and `record`, ride with the reading, from which the [`bits`](#tokens-through-a-lens) cut reads a signal: `candump{id=0x3D2} bits{width=16,low,first=8}`. |
| `stl` | An STL file, binary or ASCII, read as it is, each byte mapped to itself, for the `mesh` cut after it; its `encoding` (`binary` or `ascii`), `facets` and `solids` ride with the reading. Bytes that are not an STL are refused naming the byte where the ASCII grammar breaks. |
| `ply` | A PLY file, read as it is, each byte mapped to itself; its `encoding` in the header's own word (`ascii`, `binary_little_endian` or `binary_big_endian`), `vertices`, `faces` and `elements` ride with the reading. |
| `gltf` | A GLB file or a glTF 2.0 document's JSON, read as it is, each byte mapped to itself; its document's `meshes`, `primitives`, `accessors`, `nodes` and `images`, and its asset's `version` and `generator`, ride with the reading. JSON whose asset names another version is refused saying so. |
| `mesh` | An STL, a PLY or a GLB file, or a mesh member whose `vertices` and `faces` fields lay it out, cut in place as one token a value it writes as a binary number, of kind `value` with its form beside it as a sample's is (8, 16, 24 or 32-bit integers of either sign and byte order, 32 or 64-bit floats), its text, an ASCII file's, a PLY header's and a GLB's JSON chunk's, by the standard cut, and bytes with no value the mesh reads, an STL's header, a GLB's chunk types and its bytes outside every accessor a primitive reads, one token each of kind `other`; each face record and each vertex record a unit of role `face` or `vertex`, and a PLY element's record that is neither of role `element`, an STL's facets the supertokens with their corners as the layer `vertices`, a PLY's records and a member's vertices and triangles the supertokens, and a GLB's vertices and triangles the layers `vertices` and `faces` ([meshes](../pattern-syntax/#meshes)). Bytes that are none of these are refused saying so. A listing of this cut is not refused for the NUL bytes among the values. |
| `events` | A MIDI event stream, which [`midi`](#tokens-through-a-lens) lays a file out as, cut as one token an event of its class, a text-bearing event's head carrying the whole text with the text's own tokens after it; the measures are the supertokens, and the beats, the chords, the notes and the text's own groupings are layers ([music](../pattern-syntax/#music)). The stream names itself, so the cut takes no body; bytes that are not a stream are refused saying so. A listing of this cut is not refused for the NUL bytes among the events. |
| `json` | A JSON text as RFC 8259 lays it out, cut as one token a value or a member's name: a member's name of kind `name`, a string's head of kind `string` whose value is its text with the escapes undone, the standard cut's tokens over that text after it, a number of kind `number`, `true` and `false` of kind `boolean`, and `null` of kind `null`; the root object or array is the supertoken, and the objects, the arrays, the members and the text's own groupings are layers, nesting as the text does; every token has its path, a JSON Pointer ([structured data](../pattern-syntax/#structured-data)). Bytes that are not a JSON text are refused naming the byte that breaks the grammar. |
| `jsonl` | A JSON Lines file, each line with more than whitespace one JSON text, cut as `json` cuts each, or, where it is not a JSON text, a record of type `text` with the standard cut's tokens over it; the records are the supertokens, and each path is led by its record's line, `/3/user`. |
| `csv` | A table of comma-, semicolon- or bar-separated values, read as Python's `csv` module reads one in its strict mode, the separator the one detection reads, else the one giving the most fields: a header field a token of kind `name`, any other field a head token of kind `string` whose value is its text with the doubled quotes undone, the standard cut's tokens over that text after it; each row below the header is a record of members, the partition, and every token has its path, `/row/column`, counted from one with a header as row 1; whether the first row is a header is read from each column ([structured data](../pattern-syntax/#structured-data)). Bytes that are not a table are refused naming the byte that breaks it. A `columns=NAME` or `columns=NUMBER` key, given again for more, as in `csv{columns=price}`, keeps the tokens of the named columns' fields alone (a name two columns share names both), every other field keeping its head token, its member and its path. |
| `tsv` | A table of tab-separated values, cut as `csv` cuts one. |
| `xml` | An XML document as XML 1.0 (fifth edition) and XML 1.1 lay it out, under Namespaces in XML and the document's own DTD, its internal subset with its internal parameter entities, nothing outside the file read; cut as one token a name or a value: a start tag's element name, an attribute's name and an instruction's target of kind `name`, an end tag's name of kind `endtag` paired with its start tag's, an attribute's value, a text and an instruction's data each a head of kind `string` whose value is its text, a character reference or a predefined entity read as its character, a comment a head of kind `comment`, and the standard cut's tokens over each text after its head; a reference to any other entity is kept as written, a token of kind `reference` whose value is the entity's name, in content and among an attribute value's tokens; a text of whitespace alone makes no token, and the XML declaration and the document type declaration are read by the standard cut; the root element is the supertoken, and the other elements as records, the attributes as members, the references and the text's own groupings are layers; every token has its path, an XPath as lxml writes one with the names as written, `/catalog/book[2]/@id` ([structured data](../pattern-syntax/#structured-data)). Bytes that are not an XML document are refused naming the byte that breaks the grammar or a constraint. |
| `yaml` | A YAML stream as YAML 1.2.2 lays it out, its plain scalars typed by the core schema; cut as one token a key, a value, an anchor, an alias, a tag or a comment: a key, and every scalar inside a key, of kind `name`, a scalar a head of kind `string`, `number`, `boolean` or `null`, of the type its tag names or, with no such tag, a string where it is quoted or a block scalar and by the core schema where it is plain, an anchor, an alias and a tag of kinds `anchor`, `alias` and `tag`, an alias one token where it is written and not a copy of the node its anchor marks, a comment a head of kind `comment`, and the standard cut's tokens over a string's and a comment's text after its head, a string's lines folded and its escapes undone; an empty value makes no token, and the directives and the document markers are read by the standard cut; each document is a record, the partition, and the mappings as objects, the sequences as arrays, the entries as members and the text's own groupings are layers, a block mapping's, block sequence's and document's unit reaching the end of the line it ends on, the rest of that line its tail; every token has its path, a JSON Pointer whose first step is its document's number from 0, `/0/jobs/build/steps/1/run` ([structured data](../pattern-syntax/#structured-data)). Bytes that are not a YAML stream are refused naming the byte that breaks the grammar. |
| `dicom` | A DICOM file as PS3.10 and PS3.5 lay it out, its data set implicit or explicit VR, little- or big-endian, deflated, or with its pixel data encapsulated, cut in place: the preamble and `DICM` one token of kind `other`, each element's header one token of kind `other`, a text value by the standard cut, each value of a binary VR (`US`, `SS`, `UL`, `SL`, `FL`, `FD`, `AT`) one token of kind `value` with its form beside it as a sample's is, and every other value, each fragment of encapsulated pixel data, each item's header and each delimiter one token of kind `other`, a deflated data set's bytes one token; the data set is the record, each element a member, each sequence an array and each item an object, each with its path, an element's `name` (its keyword) and `type` (its VR); every token has its path, the PS3.6 keywords and the item numbers that reach its element, `/ReferencedImageSequence/0/ReferencedSOPInstanceUID`, a tag with no keyword in the registry written as its eight hex digits as PS3.18's JSON model writes one, `/00091002` ([structured data](../pattern-syntax/#structured-data)). Bytes that open as a DICOM file and do not read as one are refused saying why. A listing of this cut is not refused for the NUL bytes among the values. |
| `detect` | The unwrap lenses detection names for the bytes, one after another; none where it names none; then the `samples` cut where the bytes are a PCM stream, the `pixels` cut where they are pixel rows, the `instructions` cut where they are machine code, the `rows` cut where they are a database member, the `events` cut where they are a MIDI event stream, the `json` or `jsonl` cut where they are a JSON text whose root is an object or an array or JSON Lines, the `xml` cut where they are an XML document, the `yaml` cut where they are a YAML stream, the `csv` or `tsv` cut where they are a table, the `mesh` cut where they are an STL, a PLY or a GLB file or a mesh member, and the `dicom` cut where they are a DICOM file, by the fields an unwrap lens or a container's header carried or by the measured detector; where the system refuses a store the record stream's, the mesh file's, the DICOM file's, the JSON, the XML, the YAML or the table's detection needs, the lens does not read the bytes, and says what the system refused, rather than cutting them by a layout after it. |

A lens that cannot read says why, and an expression no way through reads the input fails
naming each lens that was asked and its reason, as `no way through the lens expression reads
this input: gzip: a CRC-32 the bytes do not match at byte 31`; a token listing given such a
lens repeats that in its warning.

A lens expression combines lens names with the operators of a pattern, and each means what it
means in a pattern:

| Form | Meaning |
|---|---|
| `A B` | A chain: `B` reads what `A` produced. |
| `A \| B` | The first that reads, tried again when a later step cannot read. |
| `A \|\| B` | The reading that covers the most input, the leftmost on a tie. |
| `A \|> B` | The first whose own reading succeeds, never tried again. |
| `A?` `A+` `A*` | Optional, one or more times, any number of times. |
| `(A)` | A group. |
| `A{key=value,flag}` | A body on a lens that takes one: the keys of a cut with parameters, written against the name with no space, `samples{bits=16,channels=2}`, `pixels{width=640,channels=3}`, `instructions{arch=x86-64}`; a lens that takes none refuses a body. |

A reading has one cut, so an unwrap after the cut, or a second cut, cannot read, and a reading
whose lenses end at bytes is cut by `standard`, unless `detect` ended it at a PCM stream, which
`samples` cuts, at pixel rows, which `pixels` cuts, at machine code, which `instructions` cuts,
at a database member's record stream, which `rows` cuts, at a MIDI file's event stream, which
`events` cuts, at a JSON text or JSON Lines, which `json` or `jsonl` cuts, at an XML document,
which `xml` cuts, at a YAML stream, which `yaml` cuts, at a table, which `csv` or `tsv` cuts,
at an STL, a PLY or a GLB file or a mesh member, which `mesh` cuts, or at a DICOM file, which
`dicom` cuts.
The spans are in the bytes the cut
read: below,
`base64` opens the payload, and `M` is at 0 in `M1.5 -.5`. Each token also gives its span in the
input, back through every lens that unwrapped it: a byte a base64 payload decodes to comes from
the two characters holding its bits, so `M` comes from `TT` at 0..2, and a character decoded from
UTF-16 comes from its code units. The command line adds `(input S..E)` where a lens moved a token,
and `--json` carries `source_start` and `source_end` on every token; Python's `Token` has
`source_start` and `source_end`, characters of a str and bytes of bytes or a file, and
PowerShell's Trex.Token has SourceStart and SourceLength, UTF-16 code units of a string and bytes
of a file, which `Format-List` shows.

A path naming a container, an archive, an executable or a database, lists every member's tokens: on the
command line each line is prefixed by the member's name, as a scan names a match, and in Python
and PowerShell each token names it, `member` and `Member`, empty for a token of the input or of
the file itself. A path naming one member, `app.exe/.text` or `bundle.zip/docs/a.txt` as a scan
prints one, lists that member alone: the longest ancestor of the path that is a file is the
container, and the rest is the member's path inside it, through every container between. A MIDI
file reads whole, its tracks merged, and its tracks are members a path names all the same,
`song.mid/2` by number or `song.mid/Soprano` by track name ([music](../pattern-syntax/#music)). A member
of an executable is read with what the executable's header says of it, so its code section lists
as instructions ([detection](../detection/#archives)); a member a walk finds that holds a NUL byte,
as a data section does, is passed over, where a file named outright is refused aloud. A path naming
a member the container does not have is refused naming the ones it has.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --lens 'base64? compress' --text 'TTEuNSAtLjU='
[0..1] word "M" (input 0..2)
[1..4] number "1.5" (input 1..6)
[5..8] number "-.5" (input 6..11)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let expr = trex::lens::parse("base64? compress").expect("a lens expression");
let reading = trex::lens::read(b"TTEuNSAtLjU=", &expr).expect("a reading");
assert_eq!(reading.bytes, b"M1.5 -.5");
assert_eq!(reading.path, ["base64", "compress"]);
let texts: Vec<&[u8]> = reading
    .tokens
    .walk()
    .map(|placed| placed.record)
    .filter(|t| t.is_significant())
    .map(|t| &reading.bytes[t.span()])
    .collect();
assert_eq!(texts, [&b"M"[..], b"1.5", b"-.5"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(t.kind, t.start, t.end, t.text) for t in trex.tokens("TTEuNSAtLjU=", lens="base64? compress")]
[('word', 0, 1, 'M'), ('number', 1, 4, '1.5'), ('number', 5, 8, '-.5')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexToken 'TTEuNSAtLjU=' -Lens 'base64? compress'

Kind   Text Start Length Value
----   ---- ----- ------ -----
word   M        0      1
number 1.5      1      3 1.5
number -.5      5      3 -0.5
```
{{< /tab >}}
{{< /tabs >}}

A lens that cannot read the input gives a warning that names the lens and the input, and the
input is read through detection: on the command line a line on standard error, in Python a
`TrexWarning`, in PowerShell a warning. A cut that reads past what it cannot read, or keeps
something as written, warns the same way, naming the input and what it read past or kept: the
`xml` cut names each entity whose references it keeps, an internal entity with the bytes its text
would take with every reference in it replaced, and an entity whose text is outside the file
with why.
Declarations apply under a lens as without one. Python counts the spans in characters where the
input is text and the bytes the cut read are UTF-8, and in bytes otherwise; PowerShell counts
the positions in UTF-16 code units of the text the cut read. A
[lens in a pattern](../pattern-syntax/#lenses), such as `@call`, is a shape the pattern matches,
not a reading of the input.

A reading too large for the physical memory available is made on disk. An input larger than the
memory available is copied once, front to back, into a file in `TREX_SPILL_DIR`, or the system
temp folder when it is unset, and the reading maps the copy, never the input's own file, so a
file another process changes or cuts short while it is read cannot change the bytes under a
token; the standard input is copied once it passes the memory available. The `standard`,
`compress`, `xml`, `json`, `jsonl`, `yaml`, `csv` and `tsv` cuts count their tokens and supertokens
before they make them, and the `xml`, `json`, `jsonl`, `yaml`, `csv` and `tsv` cuts count their folds
and their paths too. The `rows`, `events`, `samples`, `pixels` and `instructions` cuts count their tokens,
supertokens and folds the same way. The `rows` cut keeps the pages of a database's b-tree in a store sorted
by page number, and the `events` cut finds each note's length by sorting the notes struck and released in a
store. The `pixels` cut keeps each of its axes in a store, and the `instructions` cut decodes the code twice,
once to count the instructions and once to write them into a store. A token listing keeps each token's place, its path, its
row and column, or its track, tick and time, in a store of one entry a token, and reads an XML or YAML head's value
back from the document when it lists the token. The cuts with paths keep each label of their paths once while the memory available has room for the table of
labels. After that, they write a new label each time the label occurs. The `csv`, `tsv`, `json` and `jsonl` cuts lex
every cell or string once, in runs across the cores, into one token store that the table detection and the cut
both read; the other cuts lex every value into
one scratch store, made again only when a value needs more room than it has. A structure that
does not fit is written to a file in the same folder and read in place as the system pages it in. The XML reader, which the
`xml` cut and detection use, reads a document twice. The first pass counts its nodes, the stretches of bytes
their values are read from and the texts it keeps once. The second writes each into a store made
at its count, which spills the same way. Neither builds a value's text: a value's length and
whether it is blank are counted as it is read, and its stretches go to their store as they come. Detection runs the first pass alone and keeps no node.
The JSON reader, which the `json` and `jsonl` cuts and detection use, reads the bytes twice the
same way. It keeps no copy of a string's text or a member's name, and reads each back from its
literal. The YAML reader, which the `yaml` cut and detection use, reads the bytes twice the same
way. It keeps no copy of a scalar's text, and reads it again from its bytes by YAML's own rules
for folding lines, escapes and indentation. The table reader, which the `csv` and `tsv` cuts and
detection use, reads the bytes twice the same way, and reads a field's text back from its bytes.
The XML reader keeps its open elements, and the
namespace bindings their start tags make, on stacks. The `xml` cut keeps its open elements on
stacks too, the JSON reader its open containers, and the YAML reader its open collections, its
scanner's levels of indentation and flow, and its parser's states. Once
the memory available has no room for more, their older entries go to a file in
the same folder a block at a time and come back as they close. The YAML scanner keeps the tokens
it reads ahead in a queue, whose middle blocks go to the same folder and come back in order. A
JSON object and a YAML mapping keep their names in memory while the memory available has room.
After that, each new name is kept as its hash on a stack that goes to the same folder a block at
a time, and the names are sorted and counted when the object or the mapping closes. An XML start
tag's attribute names and the labels of an element's children are kept the same way. A start tag
whose attributes do not fit is read a second time to write them, and the children whose labels
went past memory are numbered when their element closes. Table detection keeps a first row's
names the same way to find a name the row repeats. The YAML
reader keeps a document's TAG directives in a store that spills, sorted by their handles. It
keeps a tag whose resolved text is not in the bytes once while the memory available has room
for its table of tags, and after that writes a new tag each time it is used. A structure's file has its disk reserved before a record is written, so a
full disk is an error naming the folder and the bytes needed; the input's copy is written as it
is read, so a full disk stops it with an error naming its file. Each file is removed when the
reading is done or the process ends. `TREX_SPILL=always` makes every input and every structure this way whatever
its size, which is how a reading made spilled is checked against one made in memory, and every
one is made this way on a platform with no memory probe.

### Listing lenses

`trex lenses`, `trex.lenses()` and `Get-TrexLens` list the lenses a lens expression can name:
the ones TREX ships, then the ones the declarations declare
([lenses](../pattern-files/#lenses)), each with its kind, its source and what it reads. A
shipped lens's kind is `cut` or `unwrap`. A declared lens's kind is read from its expression:
`cut` when every way through it ends in a cut, `unwrap` when none does, and `mixed` otherwise;
its what is its expression as written. `Library.lens()` and `Register-TrexLens` declare one by
name, and an expression no input can be read through is refused.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex lenses --declare 'lens b64text = base64 text'
name          kind    source     what
standard      cut     shipped    the cut that patterns read
compress      cut     shipped    the cut whose tokens a compressor codes: path commands apart from their numbers, signed numbers whole, the typed recognizers off except hex colors
text          unwrap  shipped    text in UTF-16 or UTF-32, UTF-8 behind a byte order mark, or the encoding an XML declaration names where the bytes are valid in it, read as UTF-8
base64        unwrap  shipped    a base64 payload, its line breaks aside, read as the bytes it decodes to
gzip          unwrap  shipped    a gzip file, every member inflated and checked, read as the bytes it decodes to
zlib          unwrap  shipped    a zlib stream, inflated and checked, read as the bytes it decodes to
deflate       unwrap  shipped    a raw deflate stream, inflated, read as the bytes it decodes to
xz            unwrap  shipped    an xz file, every block decoded and checked, read as the bytes it decodes to
lzip          unwrap  shipped    a lzip file, every member decoded and checked, read as the bytes it decodes to
bzip2         unwrap  shipped    a bzip2 file, every block decoded and checked, read as the bytes it decodes to
zstd          unwrap  shipped    a Zstandard file, every frame decoded and checked, read as the bytes it decodes to
lzw           unwrap  shipped    a compress file, its LZW codes decoded, read as the bytes it decodes to
brotli        unwrap  shipped    a brotli stream, decoded with the static dictionary, read as the bytes it decodes to
wav           unwrap  shipped    a WAV file, read as the sample bytes of its data chunk, the fmt chunk's layout carried as fields
aiff          unwrap  shipped    an AIFF or AIFF-C file, read as the sample bytes of its SSND chunk, the COMM chunk's layout carried as fields
flac          unwrap  shipped    a FLAC stream, every frame decoded and checked, read as its samples interleaved, little-endian and signed, each in as many whole bytes as the stream's depth needs, the layout carried as fields
dsf           unwrap  shipped    a DSF file, read as the DSD samples of its data chunk as stored, a bit each in the order its header gives, a block of each channel after another, the layout carried as fields, from which the bits cut reads a channel
bmp           unwrap  shipped    a BMP image, read as its pixels, rows top first, red, green, blue and alpha where it has one, eight bits a channel, or as its stored indexes, a byte each, with the palette after them where it has one to eight bits a pixel, the layout carried as fields
png           unwrap  shipped    a PNG image, read as its stored samples, rows top first, the filters undone and the passes woven, a sample at the file's own depth, sixteen bits big-endian, a palette image's indexes with the palette after them, a gray or color image a tRNS chunk makes transparent as its colors, the layout carried as fields
gif           unwrap  shipped    a GIF image, read as the stored indexes of its first frame, rows top first, the LZW codes decoded and the passes woven, a byte an index, with the color table after them, alpha zero for a transparent index, the layout carried as fields
jpeg          unwrap  shipped    a JPEG image, read as its pixels, rows top first, every coding process decoded and the colors converted as the markers say, eight bits a channel or sixteen big-endian for wider samples, the layout carried as fields
tiff          unwrap  shipped    a TIFF image, read as the stored samples of its first directory, rows top first, every strip or tile decompressed and the tiles put together, a sample at the file's own depth and byte order, the planes one after another, a palette image's indexes with the colormap after them, YCbCr and JPEG as their colors, the layout carried as fields
midi          unwrap  shipped    a MIDI file, read as its event stream, the tracks merged by tick with each event's track, tick, delta and time under the tempo map, the header's format, division, events, notes and duration carried as fields
rmi           unwrap  shipped    a RIFF file of form RMID, read as the MIDI file in its data chunk
candump       unwrap  shipped    a CAN bus trace as candump -l writes it, read with {id=N} as that ID's payloads, each in a slot as wide as the longest, or with no id as every data frame's struct can_frame record, the layout carried as fields
stl           unwrap  shipped    an STL file, binary or ASCII, read as it is, its encoding and its counts of facets and solids carried as fields
ply           unwrap  shipped    a PLY file, read as it is, its encoding, its counts of vertices and faces and how many elements its header declares carried as fields
gltf          unwrap  shipped    a GLB file or a glTF 2.0 document's JSON, read as it is, its counts of meshes, primitives, accessors, nodes and images and its asset's version and generator carried as fields
samples       cut     shipped    PCM bytes cut as one token a sample, under the layout the reading's fields give, the measured detector names or a {bits=16,channels=2,little,signed,rate=44100} body sets, with the runs of silence, clip, steady and moving as supertokens and the waves as a layer
pixels        cut     shipped    pixel rows read as the stored values of their channels, 1 to 32 bits each, under the layout the reading's fields give, the measured detector names or a {width=640,channels=3,bits=8} body sets, with no token kept for a pixel: a position counts pixels, and a scan's pixels, the runs of blank, flat and textured pixels as supertokens and the rows as a layer are made from the layout
bits          cut     shipped    bit-packed bytes read as atoms of 1 to 64 bits on a grid a {width=12,high,first=0,stride=880,across=73,signed} body sets, low for low bit first, with no token kept for an atom: a scan's tokens are made from the layout, a position counts atoms, and the readings of each chunk are kept on first need
mesh          cut     shipped    an STL, a PLY or a GLB file, or a mesh member its vertices and faces fields lay out, cut in place as one token a value it writes as a binary number, of kind value with its form, its text by the standard cut, with each face record and each vertex record a unit of role face or vertex, a PLY element's record that is neither of role element, an STL's facets as supertokens with their corners as a layer, a PLY's records and a mesh member's vertices and triangles as supertokens, and a GLB's vertices and triangles as layers
rows          cut     shipped    a database member's record stream cut as one token a cell, a text cell's words after its head and a rowid before a row, with the rows as supertokens and the cells, the text's own groupings, the pages, the subtrees and an index's keys as layers
instructions  cut     shipped    machine code cut as one token an instruction, under the architecture the reading's fields give, the measured detector names or an {arch=x86-64} body sets, with the basic blocks of entry, body, exit, pad and data as supertokens and the functions and prologues as layers
events        cut     shipped    a MIDI event stream cut as one token an event, a text event's words after its head, with the measures as supertokens and the beats, the chords, the notes and the text's own groupings as layers
json          cut     shipped    a JSON text cut as one token a value or a member's name, a string's words after its head, with the root container as the supertoken and the objects, the arrays, the members and the text's own groupings as layers, every token at its JSON Pointer path
jsonl         cut     shipped    a JSON Lines file cut as the json cut cuts each line, a line that is not a JSON text a record of type text, with the records as supertokens and each path led by its line
csv           cut     shipped    a table of comma-, semicolon- or bar-separated values cut as one token a field, its words after its head, the header told from the data by each column's signals, with the rows below the header as records of members and every token at its /row/column path
tsv           cut     shipped    a table of tab-separated values cut as the csv cut cuts one
xml           cut     shipped    an XML document cut as one token a name or a value, an end tag's name paired with its start tag's, a string's and a comment's words after its head, the declarations by the standard cut, with the root element as the supertoken and the other elements as records, the attributes as members and the text's own groupings as layers, every token at its XPath
yaml          cut     shipped    a YAML stream cut as one token a key, a value, an anchor, an alias, a tag or a comment, a key a name, a string's and a comment's words after its head, the directives and markers by the standard cut, with each document a record, the mappings as objects, the sequences as arrays, the entries as members and the text's own groupings as layers, every token at its JSON Pointer led by its document's number
dicom         cut     shipped    a DICOM file's data set cut in place as each element's header one token, a text value by the standard cut, each value of a binary VR one token of kind value with its form, every other value one token, with the data set as the record, each element a member, each sequence an array and each item an object, every token at its path of PS3.6 keywords and item numbers, a tag the registry lacks written as its eight hex digits
detect        unwrap  shipped    the unwrap lenses detection names for the bytes, in turn; none where it names none; the samples cut where the bytes are PCM, the pixels cut where they are pixel rows, the instructions cut where they are code, the rows cut where they are a database member, the events cut where they are a MIDI event stream, the json or jsonl cut where they are a JSON text or JSON Lines, the xml cut where they are an XML document, the yaml cut where they are a YAML stream, the csv or tsv cut where they are a table, the mesh cut where they are an STL, a PLY or a GLB file or a mesh member, the dicom cut where they are a DICOM file
b64text       unwrap  --declare  base64 text
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut shapes = trex::ShapeSet::new();
shapes.declare_text("lens maybe = standard | text\n").expect("a pattern file");
let listed = trex::lens::listing(&shapes);
let last = listed.last().expect("a declared lens");
assert_eq!((last.name, last.kind, last.what), ("maybe", trex::lens::Kind::Mixed, "standard | text"));
assert_eq!(listed[0].origin, trex::lens::Origin::Shipped);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> lib = trex.Library()
>>> lib.lens("maybe", "standard | text")
>>> [(lens.name, lens.kind, lens.source) for lens in trex.lenses(lib=lib)][-2:]
[('detect', 'unwrap', 'shipped'), ('maybe', 'mixed', 'library')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Unregister-TrexAtom -All -Confirm:$false
PS> Register-TrexLens maybe 'standard | text'
PS> Get-TrexLens maybe | Select-Object Name, Kind, Source, What

Name  Kind  Source  What
----  ----  ------  ----
maybe mixed session standard | text
```
{{< /tab >}}
{{< /tabs >}}

## Record units

| Unit | A record is |
|---|---|
| `line` | A line, without its newline; the default, though a log whose entries run several lines has its entries play the part of lines in the reports that read records ([Entries of several lines](#entries-of-several-lines)). |
| `entry` | A log's entry, from a line holding the log's lead up to the next, each line before the first entry a record of its own, where the input reads as a log whose entries run several lines; a line elsewhere. |
| `paragraph` | A run of lines holding something other than whitespace. |
| `file` | The whole input. |
| `block` | A balanced bracket group, from its opening bracket to its closing one; the one unit whose records nest. |
| `unit`, `unit:ROLE` | A [supertoken](../../explanation/architecture/#supertokens), the statement, clause or argument list, of the role `call`, `assign`, `kv`, `list`, `numeric` or `plain` where one is named. |
| `period` | The stream's own record period in supertokens; the whole input where it has none. |
| `seam` | The [seam](../axes/seam/) axis's segments, cut where the past stops predicting the future. |
| `bind`, `bind:Q` | The bytes cut where they hold together least under the input's pair field, as many cuts as `seam` makes, or a cut at every bond in the weakest `Q` percent. |
| `auto` | `seam` or `bind`, whichever puts more of its cuts at the input's line starts; `seam` where they tie. |
| `texture` | The [spectral](../axes/spectral/) texture regions. |
| `shape` | The [shape](../axes/shape/) axis's regions between its silhouette change-points. |

`--record-start PATTERN` makes a record of each run from one match of the pattern to the next,
or to the end of the input, the bytes before the first match in no record; `--record-span
PATTERN` makes each match a record. On the command line `lines N..N --record UNIT` prints the
Nth record of a unit, which shows where the unit cuts.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ printf 'a 1\nb 2\n\nc 3' | trex lines 1..1 --record paragraph
a 1
b 2

$ printf 'a 1\nb 2\n\nc 3' | trex lines 2..2 --record paragraph
c 3
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;

let text = b"a 1\nb 2\n\nc 3";
assert_eq!(RecordUnit::Paragraph.records(text).expect("paragraphs read"), [(0, 7), (9, 12)]);
assert_eq!(RecordUnit::parse("line").expect("a unit").records(text).expect("lines read"), [(0, 3), (4, 7), (8, 8), (9, 12)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> trex.records("a 1\nb 2\n\nc 3", "paragraph")
[(0, 7), (9, 12)]
>>> trex.records("a 1\nb 2\n\nc 3", "line")
[(0, 3), (4, 7), (8, 8), (9, 12)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexRecord "a 1`nb 2`n`nc 3" -Record paragraph | Format-List

Text   : a 1
         b 2
Start  : 0
Length : 7

Text   : c 3
Start  : 9
Length : 3

PS> Get-TrexRecord "a 1`nb 2`n`nc 3" | Select-Object Start, Length, Text

Start Length Text
----- ------ ----
    0      3 a 1
    4      3 b 2
    8      0
    9      3 c 3
```
{{< /tab >}}
{{< /tabs >}}

The same units cut a [window](../windows/), the [context](../matching/#context) printed around a
match, and the records a count or a table counts.

## Record queries

A query keeps the records containing every pattern (`--all`), at least one (`--any`), none
(`--none`) or at least N (`--at-least N`), and drops a record containing a pattern `--not` names.
A record definition or `--not` with no quantifier is `--any`. In Python `trex.query` asks the
same, `require="all"`, `"any"` (the default) or `"none"` and `at_least=N`, `exclude=` for
`--not`, and gives a `Record` for each, its patterns by the text each was given as. Every pattern is scanned once
over the whole input, and a record contains a pattern where one of its matches overlaps the
record, so `^` and `$` read lines and `\A` and `\z` the input whatever the record is.

```console
$ cat notes.txt
from 10.0.0.1
to bob@x.com

from 10.0.0.2
nothing

mail amy@y.org
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --all -e '\I' -e '\E' --record paragraph notes.txt
from 10.0.0.1
to bob@x.com

$ trex scan --any -e '\E' notes.txt
to bob@x.com
--
mail amy@y.org

$ trex scan --any -e '\I' -e '\E' --record paragraph --json notes.txt
[{"line":1,"start":0,"end":26,"text":"from 10.0.0.1\nto bob@x.com","patterns":[0,1]},{"line":4,"start":28,"end":49,"text":"from 10.0.0.2\nnothing","patterns":[0]},{"line":7,"start":51,"end":65,"text":"mail amy@y.org","patterns":[1]}]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::{Quantifier, Query, RecordUnit};

let notes = b"from 10.0.0.1\nto bob@x.com\n\nfrom 10.0.0.2\nnothing\n\nmail amy@y.org\n";
let query = Query {
    quantifier: Quantifier::Any,
    positives: vec![trex::parse(r"\I").expect("valid"), trex::parse(r"\E").expect("valid")],
    set: None,
    negatives: Vec::new(),
    unit: RecordUnit::Paragraph,
};
let hits: Vec<(usize, usize, Vec<usize>)> = query
    .hits(notes, &trex::ShapeSet::new(), false)
    .expect("the paragraphs read")
    .into_iter()
    .map(|h| (h.start, h.end, h.present))
    .collect();
assert_eq!(hits, [(0, 26, vec![0, 1]), (28, 49, vec![0]), (51, 65, vec![1])]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(r.line, r.patterns) for r in trex.query([r"\I", r"\E"], path="notes.txt", require="all", record="paragraph")]
[(1, ['\\I', '\\E'])]
>>> [(r.start, r.end, r.patterns) for r in trex.query([r"\I", r"\E"], path="notes.txt", record="paragraph")]
[(0, 26, ['\\I', '\\E']), (28, 49, ['\\I']), (51, 65, ['\\E'])]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Find-TrexRecord '\I', '\E' -Path ./notes.txt -Record paragraph -All | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         1 from 10.0.0.1…

PS> Find-TrexRecord '\I', '\E' -Path ./notes.txt -Record paragraph | Select-Object LineNumber, Patterns

LineNumber Patterns
---------- --------
         1 {\I, \E}
         4 {\I}
         7 {\E}
```
{{< /tab >}}
{{< /tabs >}}

A record a query keeps prints as the lines it covers, each `path:line:text` over named inputs
and bare over one, with `--` between records that do not touch; `--count` counts the records,
`-l` and `-L` name the files, `-m N` keeps the first N records, and `--json` gives one object a
record with its first line, byte span, text and the patterns present, by index in the order
given or by name under `--patterns`. A query takes no `--format`, `--explain`, context lines,
`-v`, `--passthru`, `-x` or `--single-match`.

## Entries of several lines

A scan finds a log's entries on its own. Where detection reads the input as a log whose
entries run several lines, such as a stack trace under a stamped line, each entry is a
record. An entry opens at a line holding the log's lead: a timestamp within its first eight
tokens where the log's lines lead with one, a number within its first two where they lead
with numbers. Every other line, blank ones included, continues the entry above it, and each
line before the first entry is a record of its own.

With no record flag, an entry plays every part a line plays in the reports that read
records. A match selects its whole entry, every line of it; `-A`, `-B` and `-C` count
entries; `-v` selects the entries no match touches, and `-m` under `-v` counts them;
`--passthru` selects the entries a match touches; `--count` counts the entries holding a
match. The report that prints each match's span and text is the same, and the windows,
`--head`, `--tail` and `--lines`, still count lines. Python's `Pattern.grep` marks every line
of a selected entry `is_match`. Select-TrexMatch's `-NotMatch` writes every line of each
entry no match touches, `-Context` counts entries into `PreContext` and `PostContext`, the
match's own entry among them, and `-Count` counts entries.

`--record entry` (`record="entry"` in Python, `-Record entry` in PowerShell) names the entries
wherever a record unit is named: the windows, a record query, `-C entry`, and the `head`,
`tail` and `lines` commands. On an input that does not read as a log of several-line entries it is
the lines. `--record line` names the lines in their place, as `record="line"` does for
`Pattern.grep` and `-Record line` for Select-TrexMatch.

A text that detection does not read as a log, such as one of fewer than twenty lines, keeps its lines,
and `--record-start` makes its records by hand. A timestamp at the head of a line starts a
log entry, so `--record-start '^ \T'` makes each entry, however many lines it runs, one
record:

```console
$ cat events.log
2026-09-15T10:00:00Z login ok
  user bob@x.com from 10.0.0.1
2026-09-15T10:01:00Z login failed
  user amy@y.org from 10.0.0.2
2026-09-15T10:02:00Z logout
  user bob@x.com
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --all -e '\E' -e '\I{in:10.0.0.0/24}' --record-start '^ \T' events.log
2026-09-15T10:00:00Z login ok
  user bob@x.com from 10.0.0.1
2026-09-15T10:01:00Z login failed
  user amy@y.org from 10.0.0.2

$ trex scan --none -e '\I' --record-start '^ \T' events.log
2026-09-15T10:02:00Z logout
  user bob@x.com

$ trex scan --any -e '\E' --record-start '^ \T' --count events.log
3
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::{Quantifier, Query, RecordUnit};

let events = b"2026-09-15T10:00:00Z login ok
  user bob@x.com from 10.0.0.1
2026-09-15T10:01:00Z login failed
  user amy@y.org from 10.0.0.2
2026-09-15T10:02:00Z logout
  user bob@x.com
";
let query = Query {
    quantifier: Quantifier::None,
    positives: vec![trex::parse(r"\I").expect("valid")],
    set: None,
    negatives: Vec::new(),
    unit: RecordUnit::Start(trex::parse(r"^ \T").expect("valid")),
};
let kept: Vec<&[u8]> = query.hits(events, &trex::ShapeSet::new(), false).expect("the records read").iter().map(|h| &events[h.start..h.end]).collect();
assert_eq!(kept, [&b"2026-09-15T10:02:00Z logout\n  user bob@x.com\n"[..]]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [r.line for r in trex.query([r"\E", r"\I{in:10.0.0.0/24}"], path="events.log", require="all", record_start=r"^ \T")]
[1, 3]
>>> [r.text for r in trex.query(r"\I", path="events.log", require="none", record_start=r"^ \T")]
['2026-09-15T10:02:00Z logout\n  user bob@x.com\n']
>>> len(trex.query(r"\E", path="events.log", require="any", record_start=r"^ \T"))
3
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Find-TrexRecord '\I' -Path ./events.log -RecordStart '^ \T' -None | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         5 2026-09-15T10:02:00Z logout…
```
{{< /tab >}}
{{< /tabs >}}

A supertoken is a record with no delimiter: `unit:assign` makes every binding one, whatever the
language.

```console
$ cat code.txt
x = 1
foo(3)
y = 3
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --any -e '\N{>=3}' --record unit:assign code.txt
y = 3
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::{Quantifier, Query, RecordUnit};

let code = b"x = 1\nfoo(3)\ny = 3\n";
let query = Query {
    quantifier: Quantifier::Any,
    positives: vec![trex::parse(r"\N{>=3}").expect("valid pattern")],
    set: None,
    negatives: Vec::new(),
    unit: RecordUnit::parse("unit:assign").expect("a unit"),
};
let kept: Vec<&[u8]> = query.hits(code, &trex::ShapeSet::new(), false).expect("the units read").iter().map(|h| &code[h.start..h.end]).collect();
assert_eq!(kept, [&b"y = 3"[..]]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(r.line, r.text) for r in trex.query(r"\N{>=3}", path="code.txt", require="any", record="unit:assign")]
[(3, 'y = 3')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Find-TrexRecord '\N{>=3}' -Path ./code.txt -Record unit:assign | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         3 y = 3
```
{{< /tab >}}
{{< /tabs >}}

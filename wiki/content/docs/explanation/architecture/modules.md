---
title: Modules
linkTitle: Modules
weight: 1
---

These are the public modules of the crate `trex-re`. [docs.rs](https://docs.rs/trex-re) lists the functions and types in each module. Two
more modules, `route_table` and `steps`, are only for the measurements of the project.

## Tokens

| Module | Contents |
|---|---|
| `byte_lex` | The rules of the lexer as automata for bytes. |
| `custom` | The tokens, kinds and patterns that you declare. |
| `declarations` | A list of declarations and pattern files, in the order in which you added them. |
| `decoded` | The content of an encoded token, such as a base64 value or a JSON Web Token. |
| `encoding` | Converts UTF-16 and UTF-32 to UTF-8. |
| `lexer` | Divides a text into tokens, and finds the partner of each bracket. |
| `library` | The names that TREX already has, such as `\{uuid}`. |
| `parallel_lex` | Divides a large text into tokens on several processor cores. |
| `quantity` | Numbers with a unit, such as `5 km`, and their comparison. |
| `supertoken` | Groups of tokens that TREX reads as one unit, and the units axis. |
| `timeline` | The times of logs, sounds and films on one time line. |
| `token` | The types `Token` and `TokenKind`. |
| `tokutil` | Functions for tokens that several axes use. |
| `typed` | Conditions on a value, such as `{>1s}`. |

## Patterns

| Module | Contents |
|---|---|
| `ast` | The parts of a pattern as a tree. |
| `builder` | Builds a pattern from Rust code. |
| `bytepat` | Regular expressions, for one token or for a whole text. |
| `edit` | Compares two words that differ in a few letters. |
| `grammar` | Makes a parser from the rules of a grammar. |
| `infer` | Writes a pattern from examples. |
| `parser` | Reads the text of a TREX pattern. |
| `pattern_reading` | Detects whether a pattern is a TREX pattern or a regular expression. |
| `pattern_set` | Compares many patterns with one text in one pass. |
| `posix` | Translates the basic and extended regular expressions of `grep`. |
| `templates` | Groups the lines of a log by their form. |

## Search

| Module | Contents |
|---|---|
| `byte_dfa` | A fast automaton for regular expressions, built during the search. |
| `byte_nfa` | The simple automaton for regular expressions. |
| `byte_search` | The search with a regular expression. |
| `byte_simd` | A fast search for an exact text. |
| `captures` | A buffer for saved values that a program can use again. |
| `cursor` | Matches one after another, and searches that stop early. |
| `dual_grain` | Reads tokens and compares them on two threads. |
| `ends_simd` | Chooses the matches that do not overlap. |
| `engine` | The functions `scan` and `captures`, and the second engine. |
| `explain` | Shows why a pattern matched. |
| `gpu` | The search on an NVIDIA graphics card. |
| `index` | An index of a folder, which shows the files that cannot match. |
| `kind_route` | A direct search for a row of token kinds, such as `\W \N`. |
| `lattice` | Keeps the tokens and other measurements of a text for the next search. |
| `nfa` | The first engine, which goes through the tokens once. |
| `prefilter` | Filters that show whether a text can contain a word. |
| `quoted` | Finds matches inside quoted text, for a redaction. |
| `split` | Finds words with a regular expression search over the tokens. |
| `stats` | Counts of a search, such as matches and bytes. |
| `streaming` | Searches data that arrives in pieces. |
| `tandem` | Divides many texts between the processor and the graphics card. |
| `trace` | Shows which part of TREX did a search. |

## Results and changes

| Module | Contents |
|---|---|
| `aggregate` | Counts, sums and averages for each key. |
| `message` | The place where the messages of the library go. |
| `paint` | The colors of the output. |
| `records` | Divides a text into records, such as lines, entries or paragraphs, and searches them. |
| `report` | The output of a search as text or JSON. |
| `review` | Shows each change before it is written. |
| `rewrite` | Replaces matches with a template. |
| `rule_scan` | Checks files with the rules of a pattern file. |

## Files

| Module | Contents |
|---|---|
| `archive` | The files in ZIP, tar, gzip and other archives. |
| `cfb` | Compound Files, such as old Word and Excel documents. |
| `detect` | Detects the type of a file. |
| `files` | Finds the files in a folder, and shows the difference between two versions of a text. |
| `follow` | Reads the text that a program adds to a file. |
| `measured` | Detects data that has no format of its own, such as machine code or random bytes. |
| `pronom` | The signatures of file formats from the PRONOM list. |
| `resident` | The background process of the `trex` command. |
| `sections` | The sections of a program file. |
| `window` | The first lines of a file, the last lines, or a range. |

## Structured data

| Module | Contents |
|---|---|
| `bits` | Reads data in units of any number of bits. |
| `candump` | The log of a CAN bus. |
| `csv` | CSV and TSV tables. |
| `instructions` | Machine code, with one token for each instruction. |
| `json` | JSON and JSON Lines. |
| `lens` | The ways to read a file, for example as samples or as instructions. |
| `paths` | The path of a value in a structured file, such as `/user/name`. |
| `repeats` | Stores the repeated parts of structured data only once. |
| `rows` | The rows and cells of a database table. |
| `sqlite` | SQLite databases. |
| `xml` | XML documents. |
| `yaml` | YAML documents. |

## Pictures, sound, video and models

| Module | Contents |
|---|---|
| `aiff` | AIFF sounds. |
| `avi` | AVI videos. |
| `bmp` | BMP pictures. |
| `ccitt` | The compression of fax pages in TIFF pictures. |
| `dicom` | DICOM files from medical devices. |
| `ebml` | Matroska and WebM videos. |
| `elementary` | Writes a video or sound track of a film as a file of its own. |
| `events` | The events of a MIDI file, in the order of their time. |
| `flac` | FLAC sounds. |
| `flv` | FLV videos. |
| `gif` | GIF pictures. |
| `gltf` | 3D models in the glTF format. |
| `jpeg` | JPEG pictures. |
| `mesh` | The points and surfaces of a 3D model. |
| `midi` | MIDI files. |
| `mp3` | MP3 sounds. |
| `mp4` | MP4 and QuickTime files. |
| `mpegts` | MPEG transport streams. |
| `nifti` | NIfTI files with medical pictures. |
| `ogg` | Ogg files. |
| `pixels` | Pixels, rows and areas of a picture as tokens. |
| `ply` | PLY 3D models. |
| `png` | PNG pictures. |
| `raster` | Measures the axes over the pixels of a picture. |
| `samples` | The samples of a sound as tokens. |
| `stl` | STL 3D models. |
| `tiff` | TIFF pictures. |
| `volume` | Pictures with a depth, such as those of a scanner. |

## Compression formats

| Module | Contents |
|---|---|
| `brotli` | The Brotli format. |
| `bzip2` | The bzip2 format. |
| `compress_z` | The old `.Z` format. |
| `inflate` | The method of ZIP, gzip and PNG files. |
| `lzip` | The lzip format. |
| `lzma` | The methods LZMA and LZMA2. |
| `lzw` | The method of GIF, TIFF and `.Z` files. |
| `sevenzip` | Archives of 7-Zip. |
| `xz` | The xz format. |
| `zstd` | The Zstandard format. |

## Axes

| Module | Contents |
|---|---|
| `context` | The [context axis](../../../reference/axes/context/). |
| `dependence` | The [memory axis](../../../reference/axes/memory/). |
| `echo` | The [echo axis](../../../reference/axes/echo/). |
| `event_time` | The [clock axis](../../../reference/axes/clock/). |
| `flow` | The [flow axis](../../../reference/axes/flow/). |
| `gravity` | The [gravity axis](../../../reference/axes/gravity/). |
| `magnitude` | The [magnitude axis](../../../reference/axes/magnitude/). |
| `observation` | The [observation axis](../../../reference/axes/observation/). |
| `orbit` | The [orbit axis](../../../reference/axes/orbit/). |
| `redundancy` | The [redundancy axis](../../../reference/axes/redundancy/). |
| `relation` | The [relation axis](../../../reference/axes/relation/). |
| `seam` | The [seam axis](../../../reference/axes/seam/). |
| `shape` | The [shape axis](../../../reference/axes/shape/). |
| `siblings` | The [siblings axis](../../../reference/axes/siblings/). |
| `spectral` | The [spectral axis](../../../reference/axes/spectral/). |
| `stress` | The [stress axis](../../../reference/axes/stress/). |

The [units axis](../../../reference/axes/units/) is in `supertoken`.

## Parts of the axes

| Module | Contents |
|---|---|
| `action` | Combines the size of the numbers with the depth of the brackets. |
| `canon` | One form for all spellings of a mathematical sign, such as `θ` and `theta`. |
| `curvature` | Shows which relations connect dense groups of tokens, and which are the only connection. |
| `e8` | The symmetry group E8, which the orbit axis uses. |
| `entanglement` | Counts the relations that cross each place of a text. |
| `gauge` | Replaces the names of variables, so that two blocks can be compared. |
| `geodesic` | The shortest way between two tokens through their relations. |
| `holography` | Checks whether the signs of the brackets alone give the complete nesting. |
| `nesting` | The indentation of each line, and brackets without a partner. |
| `numbers` | The decimal places, the common step and the first digits of the numbers in a text. |
| `pairing` | Finds the equal parts of two texts, in their order. |
| `planar` | The symmetry group of a drawing. |
| `profile` | Combines the measurements of tokens to one for a larger unit. |
| `record_orbit` | Compares records whose fields can have a different order. |
| `resonator` | Finds the period of repeated tokens or bytes. |
| `selfref` | Finds numbers that are the length, the position or the count of another part. |
| `surprisal` | The information in each byte, in bits. |
| `topology` | Counts the separate parts and the loops of the relations. |

## Words for language models

| Module | Contents |
|---|---|
| `bpe` | Makes a list of the most frequent pieces of words in a text. |
| `prior_cache` | The stored model for [compression](../../../reference/tools/compression/), with the feature `compress`. |

## Computer and memory

| Module | Contents |
|---|---|
| `cores` | The number of processor cores that TREX can use. |
| `environment` | Checks the values of the environment variables of TREX. |
| `exact` | Adds numbers so that their order does not change the sum. |
| `fp128` | Numbers with 128 bits. |
| `host` | The size of the memory and of the processor caches. |
| `isa` | The instructions that the processor has. |
| `set_once` | A value that a program sets once and then only reads. |
| `spill` | Stores large results in a file when the memory is too small. |

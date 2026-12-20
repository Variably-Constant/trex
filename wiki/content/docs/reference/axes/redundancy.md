---
title: The redundancy axis
linkTitle: Redundancy
weight: 21
---

How much of an input repeats bytes before it: each byte's longest earlier copy, and the greedy
parse that copies every run of 4 bytes or more seen before and writes the other bytes as they
are. With `--surprisal` it also gives what each byte costs in bits when the two bytes before it
predict it.

Source: [`src/redundancy.rs`](https://github.com/Variably-Constant/trex/blob/main/src/redundancy.rs)
and [`src/surprisal.rs`](https://github.com/Variably-Constant/trex/blob/main/src/surprisal.rs).

## What it reads that nothing else does

```text
abcdabcdabcdabcd
dbcadcabbadcdacb
```

Both strings have four of each letter, so a reading of byte counts, such as the
[spectral](../spectral/) entropy, reads them alike. The first repeats its first four bytes three
times, and the parse copies 12 of its 16 bytes; the second never repeats four bytes in a row, and
the parse copies none. The [echo](../echo/) axis reads repeated tokens, and each string is one
token, so it reads no repeat in either.

## The readings

| Reading | Definition | Reads |
|---|---|---|
| Longest earlier copy | At each byte, the longest run starting there that also starts at an earlier byte, and the earliest such byte the suffix array gives. | How far the input from here was said before. |
| Phrase | A step of the greedy parse: a copy where the byte's longest earlier copy is 4 bytes or more, a literal byte elsewhere. | One unit a dictionary coder writes. |
| Copied | The bytes in the parse's copies. | How much of the input repeats bytes before it. |
| Distance bits | For each copy, the length in binary digits of how far back its source is. | What naming the copies' sources costs. |
| Surprisal | Each byte's cost in bits, predicted from the two bytes before it by the input's counts less that byte. | How well the input predicts itself, byte by byte. |

A span's reading counts its bytes, the bytes the parse copies into it, the phrases and the copies
that start in it, the bits of those copies' distances, and the longest earlier copy of a byte in
it. The counts add and the longest is a maximum, so two spans one after the other read as the span
they make, cut at any byte.

## Reading the axis

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redundancy --text 'abcdabcdabcdabcd'
trex redundancy: 16 bytes
  copied: 12 bytes (75.0%)
    copies: 1, phrases: 5, literal bytes: 4
    distance: 3.0 bits a copy on average
    longest earlier copy: 12 bytes at byte 4, from byte 0

$ trex redundancy --text 'dbcadcabbadcdacb'
trex redundancy: 16 bytes
  copied: 0 bytes (0.0%)
    copies: 0, phrases: 16, literal bytes: 16
    longest earlier copy: 3 bytes at byte 9, from byte 3
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::redundancy::copies;

let periodic = copies(b"abcdabcdabcdabcd").expect("fewer than 4 GiB");
let whole = periodic.profile(0, 16);
assert_eq!((whole.copied, whole.phrases, whole.copies, whole.longest), (12, 5, 1, 12));
let shuffled = copies(b"dbcadcabbadcdacb").expect("fewer than 4 GiB");
assert_eq!((shuffled.profile(0, 16).copied, shuffled.lengths[9], shuffled.sources[9]), (0, 3, 3));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> [(r.copied, r.copies, r.longest) for r in map(trex.axes.redundancy, ["abcdabcdabcdabcd", "dbcadcabbadcdacb"])]
[(12, 1, 12), (0, 0, 3)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> 'abcdabcdabcdabcd', 'dbcadcabbadcdacb' | Measure-TrexRedundancy | Format-Table Bytes, Copied, Copies, Longest

Bytes Copied Copies Longest
----- ------ ------ -------
   16     12      1      12
   16      0      0       3
```
{{< /tab >}}
{{< /tabs >}}

A copy may reach into its own bytes: the copy at byte 4 repeats the 12 bytes from byte 0, which
it overlaps, as an LZ77 coder writes a run.

| Flag | Effect |
|---|---|
| `--copies` | Every copy of the parse: the byte it starts at, its bytes, and the byte it copies from. |
| `--surprisal` | What the bytes cost in bits, each byte predicted from the two bytes before it. |
| `--grain G` | `byte`, the default, `token` or `super`: at `super`, each supertoken's copies, and its bits a byte with `--surprisal`, read over its tile. |
| `--limit N` | At most `N` rows of `--copies`, and the first `N` supertokens at `--grain super`. |

In PowerShell `-Detail` adds every copy to the report as `Repeats`, and in Python `detail=True`
does; each copy's places count the input's own units, UTF-16 code units in PowerShell and
characters of a `str` in Python. A `Trex.Input` or a `trex.Input` keeps the copies it reads.

### Every copy

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redundancy --copies --text 'to be or not to be'
trex redundancy: 18 bytes
  copied: 5 bytes (27.8%)
    copies: 1, phrases: 14, literal bytes: 13
    distance: 4.0 bits a copy on average
    longest earlier copy: 5 bytes at byte 13, from byte 0
  every copy (byte, bytes, from byte):
            13        5          0
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::redundancy::{COPY_FROM, copies};

let field = copies(b"to be or not to be").expect("fewer than 4 GiB");
let every: Vec<(u32, u32, u32)> = field
    .phrases
    .iter()
    .filter(|&&at| field.lengths[at as usize] >= COPY_FROM)
    .map(|&at| (at, field.lengths[at as usize], field.sources[at as usize]))
    .collect();
assert_eq!(every, [(13, 5, 0)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(c.offset, c.length, c.source) for c in trex.axes.redundancy("to be or not to be", detail=True).repeats]
[(13, 5, 0)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexRedundancy 'to be or not to be' -Detail).Repeats | Format-Table

Offset Length Source
------ ------ ------
    13      5      0
```
{{< /tab >}}
{{< /tabs >}}

### What the bytes cost

`--surprisal` predicts each byte from the two bytes before it, using the counts of those two bytes
and of each byte after them over the whole input, less the byte being predicted, with half a count
added to each of the 256 bytes that can follow them. A byte that appears `n` times after two bytes
that appear `t` times costs `-log2((n - 1/2) / (t + 127))` bits. A byte that the rest of the input
predicts well costs little, and a byte that appears only once after its two bytes costs 8 bits or
more. Over 34 files this model came closest to xz's own bits a byte of the byte models measured,
within 0.65 bits on average.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redundancy --surprisal --text 'abcdabcdabcdabcd'
trex redundancy: 16 bytes
  copied: 12 bytes (75.0%)
    copies: 1, phrases: 5, literal bytes: 4
    distance: 3.0 bits a copy on average
    longest earlier copy: 12 bytes at byte 4, from byte 0
  surprisal: 92.0 bits, 5.750 bits a byte, each byte predicted from the two before it

$ trex redundancy --surprisal --text 'dbcadcabbadcdacb'
trex redundancy: 16 bytes
  copied: 0 bytes (0.0%)
    copies: 0, phrases: 16, literal bytes: 16
    longest earlier copy: 3 bytes at byte 9, from byte 3
  surprisal: 124.9 bits, 7.806 bits a byte, each byte predicted from the two before it
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::surprisal::surprisal;

let periodic = surprisal(b"abcdabcdabcdabcd").expect("fewer than 4 GiB").profile(0, 16);
let shuffled = surprisal(b"dbcadcabbadcdacb").expect("fewer than 4 GiB").profile(0, 16);
assert!(periodic.bits() < shuffled.bits());
// Two bytes, each the only byte after its context: -log2(0.5 / 128) = 8 bits apiece.
assert_eq!(surprisal(b"xy").expect("fewer than 4 GiB").profile(0, 2).bits(), 16.0);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [round(trex.axes.redundancy(s, surprisal=True).surprisal_bits_a_byte, 3) for s in ["abcdabcdabcdabcd", "dbcadcabbadcdacb"]]
[5.75, 7.806]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexRedundancy 'xy' -Surprisal).SurprisalBits
16
```
{{< /tab >}}
{{< /tabs >}}

In PowerShell `-Surprisal` fills `SurprisalBits` and `SurprisalBitsAByte`, and in Python
`surprisal=True` fills `surprisal_bits` and `surprisal_bits_a_byte`; without it they are empty,
and the copies keep their own cost. A `Trex.Input` or a `trex.Input` keeps the costs it reads.

### Each supertoken

At the supertoken grain each [supertoken](../../explanation/architecture/#supertokens) is read over its tile: the
supertoken and the bytes back to the one before it, the first tile from the input's start and the
last to its end. The tiles cover the input end to end, so the whole input reads the same at every
grain, and the tiles' readings add up to it. Below, the three supertokens' tiles are bytes 0 to 5,
5 to 12 and 12 to 19; the copy at byte 7 starts in the second tile and runs to the end, so the
tiles copy 0, 5 and 7 bytes. The listing shows about 24 supertokens spread evenly, or the first
`N` with `--limit N`.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redundancy --grain super --text 'a = 1; a = 1; a = 1'
trex redundancy (super grain): 19 bytes, 3 supertokens
  copied: 12 bytes (63.2%)
    copies: 1, phrases: 8, literal bytes: 7
    distance: 3.0 bits a copy on average
    longest earlier copy: 12 bytes at byte 7, from byte 0
  each supertoken over its tile (copied bytes of its bytes), every 1 of 3:
    @     0  a = 1               0 of 5
    @     7  a = 1               5 of 7
    @    14  a = 1               7 of 7
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::redundancy::copies;
use trex::supertoken::{supertokens_from, tile_spans};

let text = b"a = 1; a = 1; a = 1";
let field = copies(text).expect("fewer than 4 GiB");
let units = supertokens_from(&trex::lexer::lex(text), text);
let tiles: Vec<(u64, u64)> = tile_spans(&units, text.len()).map(|(start, end)| field.profile(start, end)).map(|p| (p.copied, p.bytes)).collect();
assert_eq!(tiles, [(0, 5), (5, 7), (7, 7)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(s.offset, s.copied, s.bytes) for s in trex.axes.redundancy("a = 1; a = 1; a = 1", grain="super").supertokens]
[(0, 0, 5), (7, 5, 7), (14, 7, 7)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexRedundancy 'a = 1; a = 1; a = 1' -Grain Super).Supertokens | Format-Table Offset, Text, Copied, Bytes

Offset Text  Copied Bytes
------ ----  ------ -----
     0 a = 1      0     5
     7 a = 1      5     7
    14 a = 1      7     7
```
{{< /tab >}}
{{< /tabs >}}

In PowerShell `-Grain Super` fills `Supertokens`, and in Python `grain="super"` fills
`supertokens`: each supertoken's offset in the input's own units and its text, with its tile's
bytes, copied bytes, copies, phrases, and with surprisal its bits a byte. A `Trex.Input` or a `trex.Input` keeps the
supertokens and their tiles' readings, `Read::copy_profiles(Grain::Super)` and
`surprisal_profiles(Grain::Super)` in Rust.

## Declarations

The command reads bytes, which no declaration changes, and takes none.

## Data model

`CopyField`, keyed by byte offset:

| Field | Type | Meaning |
|---|---|---|
| `lengths` | `Vec<u32>` | Each byte's longest earlier copy, in bytes, `0` where no earlier byte starts the same byte. |
| `sources` | `Vec<u32>` | The byte each longest earlier copy starts at, the byte itself where the copy is empty. |
| `phrases` | `Vec<u32>` | The bytes the parse's phrases start at, in order. |

`profile(start, end)` reads the bytes `start..end` as a `CopyProfile`:

| `CopyProfile` field | Type | Meaning |
|---|---|---|
| `bytes` | `u64` | The span's bytes. |
| `copied` | `u64` | The span's bytes the parse copies from earlier bytes. |
| `phrases` | `u64` | The phrases that start in the span. |
| `copies` | `u64` | The copies that start in the span. |
| `distance_bits` | `u64` | The bits those copies' distances take. |
| `longest` | `u32` | The longest earlier copy of a byte in the span. |

`copies(input)` reads the field, and is `None` for an input of 4 GiB or more, which a suffix array
of 32-bit entries cannot index. `suffix_array(input)` returns the suffix array it reads from.
`COPY_FROM` is 4, the fewest bytes in a copy of the parse. An input's lattice keeps the field
and each 2 KB chunk's profile, or each supertoken's ([`Read::copy_field`, `copy_profiles` and
`copies`](../../rust/)).

`surprisal::SurprisalField` has `costs`, a `Vec<u16>` of each byte's cost in units of 2^-10
bits, rounded to nearest, and `profile(start, end)` reads a span as a `SurprisalProfile`: its
`bytes` and its `units`, both `u64` and both adding, so a span's code length is an exact sum cut at
any byte, with `bits()` and `bits_a_byte()` reading them in bits. `surprisal(input)` reads the
field, and is `None` for an input of 4 GiB or more, too large for 32-bit counts. An input's
lattice keeps the field and each 2 KB chunk's profile, or each supertoken's
([`Read::surprisal_field`, `surprisal_profiles` and `surprisal(start, end)`](../../rust/)).

## Algorithm

A byte's longest earlier copy is the longest prefix its suffix shares with a suffix that starts
before it. Of those suffixes, the two nearest it in the suffix array, one on each side, share the
longest prefix.

Under 256 KB the suffix array is made by induced sorting (SA-IS): the suffixes that start a run of
smaller bytes after larger ones are sorted by sorting their substrings, recursively where two are
equal, and the order of every other suffix is induced from theirs, in time linear in the input. The
common prefix of each pair of neighbors in the array is read in one more linear pass (Kasai's), and
the prefix a stretch of the array shares is the least of them in it. One pass in each direction over
the array, keeping a stack of the earlier-starting suffixes seen, finds both neighbors of every
suffix and the prefix each shares.

From 256 KB the same readings are made across the cores. The suffixes are put in buckets by their
first two bytes and each bucket is sorted by its next few; the suffixes still tied are sorted by the
rank of the suffix as many bytes on as they share, which doubles what they are sorted by, until none
are tied. An input whose suffixes share so much that few are told apart that way is sorted by SA-IS
instead. Blocks of the array find the neighbors each on its own and then across blocks, and the bytes
a suffix shares with its neighbors are compared from one fewer than the suffix a byte before shares.

The parse starts at byte 0 and, at each phrase, takes the byte's longest earlier copy where it
is 4 bytes or more and one literal byte elsewhere.

## Cost

Linear time in the input under 256 KB, and from there a sort of the suffixes still tied at each
doubling, which the cores share; an input the sorts tell apart slowly is sorted in linear time. The
field keeps at most three 32-bit entries a byte: each byte's copy length and source, and the start of
each phrase. Reading it also needs the suffix array and, under 256 KB, the common prefixes and the
induced sort's own buffers; from 256 KB, each suffix's rank and a key for each suffix still tied.

The surprisal is two passes, one counting each context and each byte after it, one reading each
byte's cost from the counts. The counts are a table of 2^24 32-bit entries, one for each context of
two bytes and the byte after it, whose pages no context of the input reaches are never touched,
and the field keeps 2 bytes a byte.

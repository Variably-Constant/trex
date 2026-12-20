---
title: The memory axis
linkTitle: Memory
weight: 22
---

How far an input's units depend on the units before them, read over its bytes and over its
significant tokens: I(d), the bits a unit tells of the unit d places on, and the Hurst exponent of
the units' values.

Source: [`src/dependence.rs`](https://github.com/Variably-Constant/trex/blob/main/src/dependence.rs).

## What it reads that nothing else does

The other axes read a unit beside its near neighbors: [echo](../echo/) the repeats of a token,
[gravity](../gravity/) the pairs within 64 bytes or 32 tokens, [seam](../seam/) a context of a few
bytes. This axis reads how far the dependence reaches: the information a unit carries about the
unit 1, 2, 4, ... places on, out to a quarter of the input, beside what chance leaves of it.

Over the campaign's 4 MB heads, a code file's bytes still tell 0.020 bits of the byte 262,144
places on, against 0.0004 by chance, and their I(d) drops as a power of d (slope -0.20, fitting
0.94 of its spread); a prose file's bytes reach chance by about 4,096 bytes back; and a megabyte of
random bytes reads chance at every distance. The Hurst exponent reads the same order: 0.51 for the
random bytes, 0.61 to 0.75 for prose, 0.75 to 0.85 for code and data, 0.97 for a SQLite file, and
0.35 to 0.58 for logs whose lines repeat in turn.

## The readings

| Reading | Definition | Reads |
|---|---|---|
| I(d) | The plug-in estimate of the mutual information between a unit and the unit d places on, from the counts of every such pair, plus Miller and Madow's correction for the bins a finite count fills. | The bits a unit tells of a unit d places on. |
| Chance | I(1) of the units in an order drawn from a fixed seed. | What the estimate reads where there is no dependence. |
| Remembers | The farthest d at which I(d) is more than twice chance. | How far back the input still depends on itself. |
| Decay | Lines fitted to log2 I(d) against log2 d (a power law) and against d (an exponential), from d = 64 for bytes and 32 for tokens, gravity's reach. | How the dependence drops past the near pairs. |
| Hurst exponent | The slope of the log fluctuation against the log window size, by detrended fluctuation over windows of 4, 8, 16, ... units the input fills four times. | 0.5 where the values have no memory, more where a rise is followed by rises, less where it turns back. |

A byte's unit is the byte and its value is the byte. A token's unit is its kind and its value is
its [magnitude](../magnitude/).

## Reading the axis

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex memory --text 'abcdabcdabcdabcd'
trex memory: 16 bytes, 1 tokens
  bytes:
    I(d), the bits a byte tells of the byte d places on:
... the bits at d = 1, 2 and 4 ...
    remembers: 4 bytes back, the farthest d where I(d) is more than twice chance
    decay: fewer than two distances from d = 64 with I(d) above zero
    Hurst exponent: too few bytes for two window sizes
  tokens:
    I(d): too few tokens for a distance
    chance: 0.000000 bits, I(1) of the tokens in a shuffled order
    remembers: no d where I(d) is more than twice chance
    decay: fewer than two distances from d = 32 with I(d) above zero
    Hurst exponent: too few tokens for two window sizes
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "abcd".repeat(500);
let memory = trex::dependence::read(text.as_bytes(), &trex::lexer::lex(text.as_bytes()));
let distances: Vec<u64> = memory.bytes.information.iter().map(|&(d, _bits)| d).collect();
assert_eq!(distances, [1, 2, 4, 8, 16, 32, 64, 128, 256]);
assert!((memory.bytes.information[0].1 - 2.0).abs() < 0.01, "each byte names the next");
assert_eq!(memory.bytes.remembers, Some(256));
assert!(memory.tokens.information.is_empty(), "the text is one token");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> m = trex.axes.memory("abcd" * 500)
>>> [i.distance for i in m.bytes.information]
[1, 2, 4, 8, 16, 32, 64, 128, 256]
>>> round(m.bytes.information[0].bits, 2), m.bytes.remembers, m.bytes.decay_from
(2.0, 256, 64)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMemory ('abcd' * 500)).Bytes | Format-Table Units, Remembers, DecayFrom

Units Remembers DecayFrom
----- --------- ---------
 2000       256        64
```
{{< /tab >}}
{{< /tabs >}}

Each byte of `abcd` repeated names the byte after it, and the byte any number of places on, so I(d)
is 2 bits, the most four letters can carry, at every distance read.

| Flag | Effect |
|---|---|
| `--grain G` | `byte`, the default, `token` or `super`: at `super`, each supertoken's bytes and significant tokens, their I(1) and their Hurst exponent, read over its tile. |
| `--limit N` | At most `N` rows of I(d) for each kind of unit, and the first `N` supertokens at `--grain super`. |

In Python the report's `bytes` and `tokens` each hold `information`, a list of `Information` with
`distance` and `bits`, beside `chance`, `remembers`, `decay_from`, the two fits' slopes and shares
and the Hurst exponent with its share and its smallest and largest window; in PowerShell the same
as `Trex.Dependence` objects. A `trex.Input` or a `Trex.Input` keeps the reading.

### Each supertoken

`--grain super` adds each [supertoken](../../explanation/architecture/#supertokens)'s bytes and
significant tokens, their I(1) and their Hurst exponent, read over its tile: the supertoken and the
bytes back to the one before it. A tile's pairs are counted again over its own units, so its I(d)
and its chance are those of its bytes and its tokens read alone; its fluctuation reads the windows
inside the tile at their places in the input. Below, a run of one letter tells nothing of the next,
two letters in turn tell about one bit of it and four in turn about two, the correction for so few
pairs adding a little to each. The whole input reads the same at every grain, and the listing
shows about 24 supertokens spread evenly, or the first `N` with `--limit N`.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex memory --grain super --text $'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\nabababababababababababababababababababab\nabcdabcdabcdabcdabcdabcdabcdabcdabcdabcd\n'
trex memory (super grain): 123 bytes, 3 tokens, 3 supertokens
... the whole input's reading, as at the byte grain ...
  each supertoken over its tile (bytes and significant tokens: units, I(1) in bits and the Hurst exponent), every 1 of 3:
    @     0  aaaaaaaaaaaaaa bytes n=40    i1=0.000  hurst=none   tokens n=1     i1=none   hurst=none
    @    41  ababababababab bytes n=41    i1=1.018  hurst=0.126  tokens n=1     i1=none   hurst=none
    @    82  abcdabcdabcdab bytes n=42    i1=2.055  hurst=0.126  tokens n=1     i1=none   hurst=none
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> text = "a" * 40 + "\n" + "ab" * 20 + "\n" + "abcd" * 10 + "\n"
>>> m = trex.axes.memory(text, grain="super")
>>> [(s.offset, s.bytes.units, round(s.bytes.information[0].bits, 3)) for s in m.supertokens]
[(0, 40, 0.0), (41, 41, 1.018), (82, 42, 2.055)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMemory ('a' * 40 + "`n" + 'ab' * 20 + "`n" + 'abcd' * 10 + "`n") -Grain Super).Supertokens.Bytes | Format-Table Units, Remembers

Units Remembers
----- ---------
   40
   41 8
   42 8
```
{{< /tab >}}
{{< /tabs >}}

In Python each `MemorySupertoken` has its `offset` in the input's own units, its `text`, and `bytes`
and `tokens`, each a `Dependence` of its tile; in PowerShell each `Trex.MemorySupertoken` the same,
with offsets in UTF-16 code units. A `trex.Input` or a `Trex.Input` reads the tiles' fluctuations
from those its lattice keeps for each supertoken, and counts their pairs again at each call.

## Declarations

The token reading takes the declarations that decide the lex: `--lib FILE|DIR`, `--shape`,
`--shape-after`, `--kind`, `--let` and `--declare`, `lib=` in Python and `-Library` in PowerShell.
An input read with declarations is lexed again for the call, and its kept reading is the one of the
default lex.

## Data model

`trex::dependence::read(bytes, toks)` returns a `MemoryReading` with a `Dependence` for the bytes
and one for the significant tokens:

| `Dependence` field | Type | Meaning |
|---|---|---|
| `units` | `u64` | The units read. |
| `information` | `Vec<(u64, f64)>` | I(d) in bits at d = 1, 2, 4, ... up to a quarter of the units. |
| `chance` | `f64` | I(1) of the units in an order drawn from a fixed seed. |
| `remembers` | `Option<u64>` | The farthest d at which I(d) is more than twice chance. |
| `decay` | `Option<Decay>` | The power and exponential fits, each a `Fit` of `slope` and `share`, from `from`. |
| `hurst` | `Option<Hurst>` | The exponent, its `share`, its `smallest` and `largest` window and the `sizes` fitted. |

The two readings are monoids in the `AxisProfile` shape, so the profile tower folds them at every
rung. `Pairs::of(distance, units)` counts the pairs one distance apart and keeps its first and last
`distance` units; `Pairs::join` adds two counts and the pairs that cross the join, so a span's count
is the same however it is cut, `Pairs::extend_with` adds a later count in place, and
`Pairs::information` reads I(d) from it. `Fluctuation::of(at, value)` is one unit at its place in
the input; `Fluctuation::join` joins two spans, each keeping the squares of its whole windows and
the moment sums of the windows it cuts at its ends, and `Fluctuation::hurst` reads the
exponent. A significant token reads its unit and its value from the input's `TokenUnits` through
`AxisCtx::memory`, a `MemoryCtx` that also names the distance `Pairs` counts at. An input's lattice
keeps the reading ([`Read::memory`](../../rust/)), and `read_in` reads through it.

`read_span(bytes, &units, start, end)` reads a part of an input, `units` its `TokenUnits`: the
part's pairs counted again over its units each time the part is read, and the fluctuation of the
windows inside the part, at their places in the input. `read_spans` reads many parts across the
cores. Through an input, `Read::memory_of(start, end)` joins the fluctuations its lattice keeps for
each 2 KB chunk inside the part to those of the units at its two ends, and
`Read::supertoken_memory()` reads each supertoken's tile from the fluctuations kept for each
supertoken. No table of pairs is kept for a chunk or a run.

## Algorithm

I(d) at each distance is one pass over the units, counting each pair in a table: the plug-in
estimate is the entropy of the first units plus the entropy of the second less the entropy of the
pairs, and the correction adds (k1 - 1 + k2 - 1 - (k12 - 1)) / (2 N ln 2) bits for the k bins each
count fills and the N pairs. A count of fewer than 2^19 units reads each unit as its value's place
among the values the units take, in a table of those values squared; a larger count takes the table
of all 65,536 pairs of values, in 32-bit cells from 2^21 units. All read the same bits, since each
entropy adds its terms in the order of the values' bytes and passes over a value no pair takes.
Over heads of code, data, logs, prose and wiki text, the table of the values taken reads a part's
distances and chance as fast as the full table or faster at every size measured, one supertoken's
tile up to 2^18 units; from 2^20 units, in a build of one codegen unit for the x86-64 baseline, it is
slower in 16 of 54 heads, parts and runs read and faster in one. The 32-bit cells count 2^22 units
as fast as 64-bit ones or faster in every head and build, and are slower in some at every size from
2^16 to 2^20. From 2^16 units the distances are counted on cores of their own, as fast as one after
another or faster at every size measured, 2^16 to 2^22 units. The chance's order is drawn as Fisher
and Yates draw one, from splitmix64 with a fixed seed, and its draws are made across the cores from
2^21 units: at every size measured from 2^16 to 2^20 units the cores take as long as one core or
longer.

Detrended fluctuation sums each window's values as they run from the window's first unit, fits the
running sum by least squares, and squares and sums what the line leaves. The windows start at whole
multiples of their size from the input's start, and a line takes up any constant and any slope, so a
window's squares depend only on its own values, and they are held as exact integer moment sums and
summed exactly ([`crate::exact`](../../rust/)). One pass reads the windows of 4 units, and each pair
of windows of one size joins into the window of twice the size, so every size is read in the same
pass. The pass is read in chunks of 65,536 units, across the cores from two chunks, as fast as one
after another or faster over the bytes and the token values at every size measured. A token
reading's units are read in runs of 4,096 tokens across the cores from 16,384 tokens.

## Cost

Time linear in the input for each distance, and one pass for every window size together. The
reading holds one table of counts for each distance being counted and one window's moment sums for
each window size; what an input's lattice keeps of the whole reading is the reading itself, a few
hundred bytes. A part's reading counts its pairs again, in time linear in the part for each
distance, and the lattice keeps, where a part is asked for, the input's token units, 17 bytes a
significant token, and the fluctuations of its chunks or of its supertokens, within the memory
limit.

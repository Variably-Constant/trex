---
title: The axes
linkTitle: The axes
weight: 15
---

A pattern asks what each token is: a number, a word, a bracket group. An axis reads what the
input does at each position: how large a value is against the values beside it, how deep the
brackets around it run, whether its content has been seen before. TREX has thirteen, each a
reading taken at every position and kept by byte offset, so every axis answers for the same
place and a pattern can ask any of them there.

## What an axis is

An axis reads one grain of the input: its bytes, its tokens, or the
[supertokens](../architecture/#supertokens) its tokens group into.
It takes its reading at every position in one pass, and marks the points where the reading
turns: a jump, a peak, a fracture, a reversal, a contested point, a change point, a cut. The
[reference pages](../../reference/axes/) give each axis's readings, events and cost.

Each is read on its own by a command, a cmdlet, a function in Python's `trex.axes` and a Rust
module, and most inside a pattern as well.

## The thirteen

| Axis | Grain | Reads at each position | What it alone reads |
|---|---|---|---|
| [Spectral](../../reference/axes/spectral/) | Byte | The byte-class mix at five timescales, entropy, byte period, novelty. | A fixed-width file's record width, 19 bytes, where shape reads one silhouette. |
| [Observation](../../reference/axes/observation/) | Byte | The entropy behind, ahead and around, and how far they disagree. | The line break where code turns into a base64 blob, nine bytes before spectral's cut. |
| [Seam](../../reference/axes/seam/) | Byte, token, supertoken | Where the input before a point stops predicting the input after it. | The six words in `thebirdsflyoverthehouses`, one token to the lexer. |
| [Redundancy](../../reference/axes/redundancy/) | Byte | The longest run from here that also starts at an earlier byte, and the copies a greedy parse takes. | `abcdabcdabcdabcd` copying 12 of its 16 bytes where a shuffle of the same letters copies none. |
| [Shape](../../reference/axes/shape/) | Token | Each token's silhouette, the period it repeats at, the template regions. | Rows of different widths repeating `N , N , N`. |
| [Orbit](../../reference/axes/orbit/) | Token | Each token's representative under case, notation or word shape. | `ERROR`, `Error` and `error` as one token. |
| [Magnitude](../../reference/axes/magnitude/) | Token | The order of magnitude, its change, the energy of the window behind. | `max_bytes` six orders above the values beside it. |
| [Stress](../../reference/axes/stress/) | Token | Bracket depth, how long the brackets have stayed open, where they release. | An argument list held open 17 tokens. |
| [Flow](../../reference/axes/flow/) | Token | The slope, direction and momentum of a per-token signal. | A climb with no single jump in it, and where it turns. |
| [Echo](../../reference/axes/echo/) | Token | Whether a token's content returns, how often, how far, how regularly. | The session opened and never closed. |
| [Relation](../../reference/axes/relation/) | Token pairs | Enclosure, binding, adjacency and reuse between tokens, and the loops they make. | Two scopes equal up to renaming. |
| [Gravity](../../reference/axes/gravity/) | Byte, token, supertoken | How much more or less often each type follows another at each gap than chance, and how hard a unit's past pushes it away. | `sda` and `sdb` in a log that puts a number after every other `=`. |
| [Context](../../reference/axes/context/) | Token | The other readings folded over what a token is read against. | `latency = 12000` against the values `latency` had before. |
| [Memory](../../reference/axes/memory/) | Byte, token | How many bits a unit tells of the unit 1, 2, 4, ... places on, and the Hurst exponent of the units' values. | A code file's bytes still telling the byte 262,144 places on fifty times what chance does. |

Each reference page opens with the worked case in the last column, measured against the axes
that read the same input alike.

## How they differ

Three distinctions separate axes that look alike.

Grain. Spectral, observation, seam and redundancy read bytes, so they read what the lexer
cannot split, a blob or a binary file. The token axes read a field as one unit whatever its width. Spectral's
period is of byte values and shape's of token silhouettes, so a fixed-width file has a period for
the first and rows of varying width have one for the second. Gravity reads whichever grain it is
asked for, and learns a field of its own at each.

Direction. Spectral reads each byte from the bytes before it, so a change shows in its reading a
few bytes late. Observation compares the past with the future at each byte, and seam reads both
directions at each cut. Gravity's strain reads a unit against the units before it, and its bound
weighs the pairs on both sides of a cut.

Reach. Magnitude, flow, spectral and observation read a window around or behind the position.
Echo and relation read the whole input, so a value's return and a name's scope are found at any
distance, and redundancy finds a run's earlier copy anywhere before it. Gravity learns from the whole input which types pull one another, and reads a unit
against those within 64 bytes, 32 tokens or 16 supertokens of it. Stress carries every bracket
still open, and context folds a window and five histories a token is related to. Memory reads how
far the dependence itself reaches, at distances out to a quarter of the input.

## How they combine

With a pattern. Most axes have an anchor or a predicate a pattern names beside its atoms:
`\M{>k}` for magnitude, `@nested>k` for stress, `@ambiguous` for observation, `@seam` for seam,
`@novel` and `@echoed` for echo, `\F{...}` for spectral, `(?orbit:G ...)` for orbit, `@strain`,
`@bound` and `@kin` for gravity, and the relative forms `\N{>+1:...}` for context. They compose
like any atom; a word two brackets deep whose content recurs elsewhere:

```console
$ trex scan '@nested>=2 @echoed \W' --text 'x = 1; f(x, g(x, y))'
[14..15] "x"
```

With each other. Flow reads the trend of another axis's reading, magnitude by default and stress
or token length on request. Echo and shape read their keys under an orbit group. Context folds
magnitude, stress, spectral, echo, observation, seam and flow. Seam can take spectral's change
points at its cuts, and the region classification reads spectral texture, the lexer's encoded
tokens and shape period together.

```console
$ trex flow --signal stress --text 'f(g(h(x))) k(y)'
trex flow (signal stress): 15 bytes, 14 tokens, 1 reversal(s)
  peak momentum: 6 (rising)

$ trex echo --group case --text 'ERROR disk full; Error disk full; error disk full'
trex echo: 49 bytes, 19 tokens (9 keyed, 3 distinct), novelty 33.3%, echo rate 100.0%
  strongest echoes (top 3 of 3; first occurrence, count, period, gaps):
    ERROR                x3     period ~17 B  beat (spread 0.000)
    disk                 x3     period ~17 B  beat (spread 0.000)
    full                 x3     period ~17 B  beat (spread 0.000)
```

The [axes reference](../../reference/axes/#where-each-axis-is-read) lists where each axis is read:
its command, cmdlet, Python function, Rust module and pattern form.

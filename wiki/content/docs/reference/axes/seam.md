---
title: The seam axis
linkTitle: Seam
weight: 20
---

The points where an input divides into units: a cut is where the bytes before a point stop
predicting the bytes after it, read in both directions, with no dictionary.

Source: [`src/seam.rs`](https://github.com/Variably-Constant/trex/blob/main/src/seam.rs).

## What it reads that nothing else does

```text
thebirdsflyoverthehouses
```

The lexer reads one word, 24 bytes long, and spectral and observation find no change and no
contested point: every byte is a lowercase letter. Seam reads where the letters before a point
stop predicting the letters after it, and against an English letter model cuts the six words,
`the birds fly over the houses`. With no model it reads the same signal from the input's own
repeats: on 400 words with their spaces removed it recovers all 399 boundaries with 400 cuts,
where byte-pair encoding trained on the same bytes places 164 ([boundary
recovery](#boundary-recovery)).

## The readings

| Reading | Definition | Reads |
|---|---|---|
| Forward entropy | The entropy, in bits, of the byte that follows the longest context before the byte that the input contains at least twice. | How freely the input goes on from here. |
| Backward entropy | The same read from the right: of the byte that precedes the longest context after the byte. | How freely the input could have led here. |
| Strength | For a cut before byte `t`, the forward entropy at `t-1` plus the backward entropy at `t`. | How sharply the past stops predicting the future. |
| Cut | A local maximum of the strength above the input's mean by `--cut-threshold` standard deviations, 0.6 by default, and every token start. | Where one unit ends and the next begins. |
| Segment | The bytes between two cuts. | One unit. |
| Lean | At a unit, ahead where its forward entropy is above its backward entropy, behind where it is below, even where they are equal; at the byte rung every byte, at the token rung every significant token at its first byte. | Which side of the unit is the harder to predict. |
| Turns | The adjacent units whose leans differ. | How often that side changes. |
| Persistence | The turns over what leans drawn on their own with the same shares would give. | Under 1 the lean persists for runs; over 1 it alternates. |

With a model the two readings are the surprisal of each byte under the model's counts, in bits,
and the strength of a cut before `t` is the surprisal of byte `t` after the bytes before it plus
that of byte `t-1` before the bytes after it.

## Reading the axis

With `--english` the reader scores each seam against order-3 letter counts taken from a
paragraph of English, so a short string with no spaces divides where English does not join its
letters:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex seam --english --text 'thebirdsflyoverthehouses'
trex seam: 24 bytes, order 3, 6 segments (bidirectional branching entropy)
  lean over bytes: 24 units, ahead 29.2%, behind 70.8%, even 0.0%; 12 turns, persistence 1.263
  lean over tokens: 1 units, ahead 0.0%, behind 100.0%, even 0.0%; 0 turns, persistence none
  segments:
    [     0..3     ] "the"
    [     3..8     ] "birds"
    [     8..11    ] "fly"
    [    11..15    ] "over"
    [    15..18    ] "the"
    [    18..24    ] "houses"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::seam::{SeamConfig, analyze_with_model, english_model};

let text = "thebirdsflyoverthehouses";
let field = analyze_with_model(text.as_bytes(), &english_model(), &SeamConfig::default());
let units: Vec<&str> = field.segments().iter().map(|&(s, e)| &text[s..e]).collect();
assert_eq!(units, ["the", "birds", "fly", "over", "the", "houses"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> [s.text for s in trex.axes.seam("thebirdsflyoverthehouses", english=True).segments]
['the', 'birds', 'fly', 'over', 'the', 'houses']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSeam 'thebirdsflyoverthehouses' -English).Segments | Format-Table

Offset Length Text
------ ------ ----
     0      3 the
     3      5 birds
     8      3 fly
    11      4 over
    15      3 the
    18      6 houses
```
{{< /tab >}}
{{< /tabs >}}

A cluster the paragraph does not hold can be cut inside a word:

```console
$ trex seam --english --text 'opentheshopdoorearly'
trex seam: 20 bytes, order 3, 7 segments (bidirectional branching entropy)
  lean over bytes: 20 units, ahead 40.0%, behind 55.0%, even 5.0%; 9 turns, persistence 0.885
  lean over tokens: 1 units, ahead 100.0%, behind 0.0%, even 0.0%; 0 turns, persistence none
  segments:
    [     0..4     ] "open"
    [     4..7     ] "the"
    [     7..9     ] "sh"
    [     9..11    ] "op"
    [    11..13    ] "do"
    [    13..15    ] "or"
    [    15..20    ] "early"
```

Without a model the reader takes its statistics from the input itself. Every token start the
lexer finds is a cut, so spaced text divides at its tokens; a short string with no spaces has too
few repeats for its own counts to place the cuts:

```console
$ trex seam --text 'the cat sat'
trex seam: 11 bytes, order 3, 5 segments (bidirectional branching entropy)
  lean over bytes: 11 units, ahead 27.3%, behind 18.2%, even 54.5%; 6 turns, persistence 1.008
  lean over tokens: 3 units, ahead 33.3%, behind 0.0%, even 66.7%; 1 turns, persistence 1.125
  segments:
    [     0..3     ] "the"
    [     3..4     ] " "
    [     4..7     ] "cat"
    [     7..8     ] " "
    [     8..11    ] "sat"

$ trex seam --text 'thebirdsflyoverthehouses'
trex seam: 24 bytes, order 3, 5 segments (bidirectional branching entropy)
  lean over bytes: 24 units, ahead 8.3%, behind 20.8%, even 70.8%; 11 turns, persistence 1.068
  lean over tokens: 1 units, ahead 0.0%, behind 0.0%, even 100.0%; 0 turns, persistence none
  segments:
    [     0..14    ] "thebirdsflyove"
    [    14..18    ] "rthe"
    [    18..19    ] "h"
    [    19..23    ] "ouse"
    [    23..24    ] "s"
```

| Flag | Effect |
|---|---|
| `--english` | Scores seams against the built-in English letter model. |
| `--order K` | The longest context, in bytes, 3 by default. |
| `--passes N` | Confidence passes, one by default. |
| `--cut-threshold K` | A cut's strength is at least `K` standard deviations above the input's mean strength, 0.6 by default. |
| `--segment` | The segments, which are printed by default. |
| `--field` | The forward and backward branching entropy at every byte, and the strength of a cut before it. |
| `--limit N` | At most `N` rows of `--field` and of the segments. |
| `--json` | The cuts, both entropies and the strengths as JSON. |
| `--recover [FILE]` | Scores the cuts against known word boundaries; see [below](#boundary-recovery). |
| `--grain-separation` | The [grain-separation](../orbit/#grain-separation) scores on a synthetic instruction stream. |

`--compress` and the model-building flags need a build with the `compress` feature. In
PowerShell `-English`, `-Order`, `-Passes` and `-CutThreshold` match the flags, and `-Detail` adds
every byte's frame; in Python `english=True`, `order=`, `passes=`, `cut_threshold=` and
`detail=True` do.

### Every byte's reading

`--field` lists every byte with its forward and backward reading and the strength of a cut
before it, `-Detail` and `detail=True` the same frames. Under the English model `the` runs on
into `b` with a surprise: `e` after `th` costs 2.47 bits and `b` after `the` 8.29, so the cut
before `b` is the strongest of the four:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex seam --english --field --limit 4 --text 'thebirdsflyoverthehouses'
trex seam: 24 bytes, order 3, 6 segments (bidirectional branching entropy)
  lean over bytes: 24 units, ahead 29.2%, behind 70.8%, even 0.0%; 12 turns, persistence 1.263
  lean over tokens: 1 units, ahead 0.0%, behind 100.0%, even 0.0%; 0 turns, persistence none
  per-byte branching entropy, and the strength of a cut before the byte:
         0 t  fwd=8.00 bwd=8.10 str=0.00
         1 h  fwd=2.47 bwd=8.01 str=10.57
         2 e  fwd=2.47 bwd=8.01 str=10.48
         3 b  fwd=8.29 bwd=6.43 str=16.31
    ... (+20 more bytes; raise --limit)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::seam::{SeamConfig, analyze_with_model, english_model};

let field = analyze_with_model(b"thebirdsflyoverthehouses", &english_model(), &SeamConfig::default());
let near = |v: f32, want: f32| (v - want).abs() < 0.001;
assert!(near(field.fwd_at(3), 8.295) && near(field.bwd_at(3), 6.426) && near(field.strength_at(3), 16.306));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> f = trex.axes.seam("thebirdsflyoverthehouses", english=True, detail=True).frames
>>> [(x.text, round(x.forward, 2), round(x.backward, 2), round(x.boundary, 2)) for x in f[1:4]]
[('h', 2.47, 8.01, 10.57), ('e', 2.47, 8.01, 10.48), ('b', 8.29, 6.43, 16.31)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSeam 'thebirdsflyoverthehouses' -English -Detail).Frames | Select-Object -Skip 1 -First 3 | Format-Table Offset, Text, Forward, Backward, Boundary

Offset Text Forward Backward Boundary
------ ---- ------- -------- --------
     1 h       2.47     8.01    10.57
     2 e       2.47     8.01    10.48
     3 b       8.29     6.43    16.31
```
{{< /tab >}}
{{< /tabs >}}

`--json` gives the cuts, both readings and the strengths of the whole input as arrays.

### Each supertoken

`--grain super` adds each [supertoken](../../explanation/architecture/#supertokens)'s reading,
read over its tile: the supertoken and the bytes back to the one before it, the first tile from
the input's start and the last to its end. A tile's reading is its significant tokens, their
mean forward and backward entropy where each starts, how many of them start a segment, and the
strongest seam before one of them, all from the seams this call reads. Below, the strongest seam
rises from 2.00 in the first line's tile to 4.69 in the third's. The three lines read as prose
with no mark to end a sentence, so with no layer named they would be one sentence; the example
names the role cut, whose units here are the lines. `--limit 3` cuts the segment listing too.
The whole input reads the same at every grain.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex seam --grain super --layer role --limit 3 --text 'the cat sat on the mat
the dog sat on the log
a bird flew over it all'
trex seam (super grain): 69 bytes, 3 supertokens, order 3, 35 segments (bidirectional branching entropy)
  lean over bytes: 69 units, ahead 21.7%, behind 27.5%, even 50.7%; 46 turns, persistence 1.092
  lean over tokens: 18 units, ahead 11.1%, behind 33.3%, even 55.6%; 10 turns, persistence 1.036
  segments:
    [     0..3     ] "the"
    [     3..4     ] " "
    [     4..7     ] "cat"
    ... (+32 more segments; raise --limit)
  each supertoken over its tile (tokens, mean forward and backward entropy, cuts, strongest seam), the first 3 of 3:
    @     0  the cat sat on n=6    fwd=0.23 bwd=0.31 cuts=6   strongest=2.00
    @    23  the dog sat on n=6    fwd=0.66 bwd=0.81 cuts=6   strongest=4.00
    @    46  a bird flew ov n=6    fwd=0.74 bwd=1.15 cuts=6   strongest=4.69
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;
use trex::lattice::Input;

let input = Input::new(b"the cat sat on the mat\nthe dog sat on the log\na bird flew over it all");
let read = input.read();
let tiles = read.seam_profiles(Grain::Super);
let strongest: Vec<f32> = (0..tiles.chunks()).map(|k| (tiles.run(k, k + 1).strength_max * 100.0).round() / 100.0).collect();
assert_eq!(strongest, [2.0, 4.0, 4.69]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(s.offset, s.cuts, round(s.strongest, 2)) for s in trex.axes.seam("the cat sat on the mat\nthe dog sat on the log\na bird flew over it all", grain="super", layer="role").supertokens]
[(0, 6, 2.0), (23, 6, 4.0), (46, 6, 4.69)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSeam "the cat sat on the mat`nthe dog sat on the log`na bird flew over it all" -Grain Super -Layer Role).Supertokens | Format-Table Offset, Tokens, Cuts, Strongest

Offset Tokens Cuts Strongest
------ ------ ---- ---------
     0      6    6      2.00
    23      6    6      4.00
    46      6    6      4.69
```
{{< /tab >}}
{{< /tabs >}}

In PowerShell `-Grain Super` fills `Supertokens`, and in Python `grain="super"` fills
`supertokens`: each supertoken's offset in the input's own units and its text, with its tile's
tokens, mean forward and backward entropy, cuts and strongest seam, read from the seams that call
reads, so `-English`, `english=True`, the order and the cut threshold all count. A `Trex.Input`
or a `trex.Input` keeps the supertokens, and `Read::seam_profiles(Grain::Super)` keeps their
tiles' readings under the default seams in Rust.

### The lean

`trex seam` prints the lean over the bytes and over the significant tokens, and `lean=True` and
`-Lean` add it to the Python and PowerShell reports, whose `lean` is `None` and `$null` without
them: the lean is two more passes, over the bytes and over the tokens, so a report reads it only
when it is asked for. A unit leans ahead
where what follows it is the harder to predict, its forward entropy above its backward one,
behind where what precedes it is, and neither way where the two are equal. The turns count the
adjacent units whose leans differ, and the persistence sets them against the turns leans drawn
on their own with the same shares would make: under 1 the lean holds for runs, over 1 it
alternates. Over the bytes of this log line the lean holds, 0.850; over its tokens it
alternates, 1.367.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex seam --limit 0 --text 'ERROR disk full; WARN slow disk; error disk full; ERROR net down; warn slow net'
trex seam: 79 bytes, order 3, 33 segments (bidirectional branching entropy)
  lean over bytes: 79 units, ahead 16.5%, behind 15.2%, even 68.4%; 32 turns, persistence 0.850
  lean over tokens: 19 units, ahead 26.3%, behind 21.1%, even 52.6%; 15 turns, persistence 1.367
  segments:
    ... (+33 more segments; raise --limit)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"ERROR disk full; WARN slow disk; error disk full; ERROR net down; warn slow net";
let field = trex::seam::analyze(text);
let bytes = trex::profile::LeanProfile::of_field(&field, 0, text.len());
let tokens = trex::profile::LeanProfile::of_tokens(text, &trex::lexer::lex(text), &field);
assert_eq!((bytes.units(), bytes.ahead, bytes.behind, bytes.even, bytes.turns), (79, 13, 12, 54, 32));
assert_eq!((tokens.units(), tokens.ahead, tokens.behind, tokens.even, tokens.turns), (19, 5, 4, 10, 15));
assert!(tokens.persistence().is_some_and(|p| (p - 1.367).abs() < 0.001));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> lean = trex.axes.seam("ERROR disk full; WARN slow disk; error disk full; ERROR net down; warn slow net", lean=True).lean
>>> [(r.units, r.ahead, r.behind, r.even, r.turns, round(r.persistence, 3)) for r in (lean.bytes, lean.tokens)]
[(79, 13, 12, 54, 32, 0.85), (19, 5, 4, 10, 15, 1.367)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $lean = (Measure-TrexSeam 'ERROR disk full; WARN slow disk; error disk full; ERROR net down; warn slow net' -Lean).Lean
PS> $lean.Bytes.Turns, $lean.Tokens.Turns
32
15
PS> [math]::Round($lean.Tokens.Persistence, 3)
1.367
```
{{< /tab >}}
{{< /tabs >}}

## Choosing a threshold

A cut is a local maximum of the strength at least `--cut-threshold` standard deviations above
the input's mean strength. Read `--field` for the strengths before choosing: at 0.6 the English
model cuts the six words; at 0.2 it also cuts inside `birds` and `over`, where the strength has a
weaker local maximum; at 1.5 no maximum clears the bar and the string stays whole:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex seam --english --cut-threshold 0.2 --text 'thebirdsflyoverthehouses'
trex seam: 24 bytes, order 3, 8 segments (bidirectional branching entropy)
  lean over bytes: 24 units, ahead 29.2%, behind 70.8%, even 0.0%; 12 turns, persistence 1.263
  lean over tokens: 1 units, ahead 0.0%, behind 100.0%, even 0.0%; 0 turns, persistence none
  segments:
    [     0..3     ] "the"
    [     3..6     ] "bir"
    [     6..8     ] "ds"
    [     8..11    ] "fly"
    [    11..13    ] "ov"
    [    13..15    ] "er"
    [    15..18    ] "the"
    [    18..24    ] "houses"

$ trex seam --english --cut-threshold 1.5 --text 'thebirdsflyoverthehouses'
trex seam: 24 bytes, order 3, 1 segments (bidirectional branching entropy)
  lean over bytes: 24 units, ahead 29.2%, behind 70.8%, even 0.0%; 12 turns, persistence 1.263
  lean over tokens: 1 units, ahead 0.0%, behind 100.0%, even 0.0%; 0 turns, persistence none
  segments:
    [     0..24    ] "thebirdsflyoverthehouses"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::seam::{SeamConfig, analyze_with_model, english_model};

let text = "thebirdsflyoverthehouses";
let cut = |k: f32| -> Vec<&str> {
    let cfg = SeamConfig { cut_threshold: k, ..SeamConfig::default() };
    analyze_with_model(text.as_bytes(), &english_model(), &cfg).segments().iter().map(|&(s, e)| &text[s..e]).collect()
};
assert_eq!(cut(0.2), ["the", "bir", "ds", "fly", "ov", "er", "the", "houses"]);
assert_eq!(cut(1.5), ["thebirdsflyoverthehouses"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [s.text for s in trex.axes.seam("thebirdsflyoverthehouses", english=True, cut_threshold=0.2).segments]
['the', 'bir', 'ds', 'fly', 'ov', 'er', 'the', 'houses']
>>> [s.text for s in trex.axes.seam("thebirdsflyoverthehouses", english=True, cut_threshold=1.5).segments]
['thebirdsflyoverthehouses']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSeam 'thebirdsflyoverthehouses' -English -CutThreshold 0.2).Segments.Text -join ' '
the bir ds fly ov er the houses

PS> (Measure-TrexSeam 'thebirdsflyoverthehouses' -English -CutThreshold 1.5).Segments.Text -join ' '
thebirdsflyoverthehouses
```
{{< /tab >}}
{{< /tabs >}}

Without a model every token start is a cut whatever the threshold, and no entropy cut is
inside a token of 12 bytes or fewer, so the threshold decides only the cuts inside longer tokens.
The anchors take their own threshold, in the same standard deviations,
as [In a pattern](#in-a-pattern) shows.

## Declarations

The command reads bytes, which no declaration changes, and takes none. `@seam` and `@seam:super`
read the token kinds and the supertoken roles a scan's lex gives, so in a pattern they follow
the scan's declarations as every token reading does.

## In a pattern

`@seam:byte` is a zero-width anchor at a strong cut of the byte reading: a cut whose seam strength
is at least one standard deviation above the input's mean. `@seam`, which is `@seam:token`, runs
the same reader over the sequence of token kinds, and `@seam:super` over the sequence of
[supertoken](../../../explanation/architecture/#supertokens) roles; the
[pattern syntax](../../pattern-syntax/#axis-predicates-and-anchors) page has
each.

A threshold after the anchor keeps the cuts whose strength is more than that many standard
deviations above the mean, or at least that many with `>=`: `@seam:byte` alone is
`@seam:byte>=1`, and `@seam` and `@seam:super` alone take every cut their reading finds.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@seam:byte \W' --text 'aaaa bbbb aaaa bbbb cccc aaaa bbbb'
[10..14] "aaaa"
[20..24] "cccc"
[25..29] "aaaa"

$ trex scan '@seam:byte>1.5 \W' --text 'aaaa bbbb aaaa bbbb cccc aaaa bbbb'
[25..29] "aaaa"

$ trex scan '@seam \W' --text 'let x = 1 ; let y = 2 ; print x ; print y ;'
[4..5] "x"
[34..39] "print"

$ trex scan '@seam>1 \W' --text 'let x = 1 ; let y = 2 ; print x ; print y ;'
[4..5] "x"

$ trex scan '@seam:super .' --text 'x = 1 ; y = 2 ; f(a, b) ; g(c, d) ; z = 3 ;'
[16..17] "f"
[26..27] "g"
[36..37] "z"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
let (spaced, code) = ("aaaa bbbb aaaa bbbb cccc aaaa bbbb", "let x = 1 ; let y = 2 ; print x ; print y ;");
assert_eq!(found(r"@seam:byte \W", spaced), ["aaaa", "cccc", "aaaa"]);
assert_eq!(found(r"@seam:byte>1.5 \W", spaced), ["aaaa"]);
assert_eq!(found(r"@seam \W", code), ["x", "print"]);
assert_eq!(found(r"@seam>1 \W", code), ["x"]);
assert_eq!(found("@seam:super .", "x = 1 ; y = 2 ; f(a, b) ; g(c, d) ; z = 3 ;"), ["f", "g", "z"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> spaced, code = "aaaa bbbb aaaa bbbb cccc aaaa bbbb", "let x = 1 ; let y = 2 ; print x ; print y ;"
>>> [m.text for m in trex.Pattern(r"@seam:byte \W").scan(spaced)]
['aaaa', 'cccc', 'aaaa']
>>> [m.text for m in trex.Pattern(r"@seam:byte>1.5 \W").scan(spaced)]
['aaaa']
>>> [m.text for m in trex.Pattern(r"@seam \W").scan(code)], [m.text for m in trex.Pattern(r"@seam>1 \W").scan(code)]
(['x', 'print'], ['x'])
>>> [m.text for m in trex.Pattern(r"@seam:super .").scan("x = 1 ; y = 2 ; f(a, b) ; g(c, d) ; z = 3 ;")]
['f', 'g', 'z']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@seam:byte \W' -InputObject 'aaaa bbbb aaaa bbbb cccc aaaa bbbb' -Raw
aaaa
cccc
aaaa

PS> Select-TrexMatch '@seam:byte>1.5 \W' -InputObject 'aaaa bbbb aaaa bbbb cccc aaaa bbbb' -Raw
aaaa

PS> Select-TrexMatch '@seam \W' -InputObject 'let x = 1 ; let y = 2 ; print x ; print y ;' -Raw
x
print

PS> Select-TrexMatch '@seam:super .' -InputObject 'x = 1 ; y = 2 ; f(a, b) ; g(c, d) ; z = 3 ;' -Raw
f
g
z
```
{{< /tab >}}
{{< /tabs >}}

The byte reading holds at the second `aaaa`, at `cccc` and at the `aaaa` after it, and only the
last is more than 1.5 standard deviations above the mean. The token reading cuts where the
sequence of token kinds stops predicting itself, and the supertoken reading where the sequence of
roles does, here at both calls and at the binding after them.

## Records

`--record seam` cuts an input into records at the seam's cuts, the reader's own statistics with
no model ([record units](../../records/#record-units)). Every token start is a cut, so on spaced
text the records are the words and the spaces between them, and over real files the unit makes
from 1.02 to 1.23 records a significant token, measured on ten 16 MB inputs of different kinds.
`auto` takes it or
[`bind`](../gravity/#records), whichever puts more of its cuts at the starts of lines.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ printf 'aaaa bbbb aaaa bbbb cccc aaaa bbbb' | trex lines 1..3 --record seam
aaaa bbbb
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;

let records = RecordUnit::Seam.records(b"aaaa bbbb aaaa bbbb cccc aaaa bbbb").expect("the seam's records read");
assert_eq!(records[..5], [(0, 4), (4, 5), (5, 9), (9, 10), (10, 14)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.records("aaaa bbbb aaaa bbbb cccc aaaa bbbb", "seam")[:5]
[(0, 4), (4, 5), (5, 9), (9, 10), (10, 14)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexRecord 'aaaa bbbb aaaa bbbb cccc aaaa bbbb' -Record seam | Select-Object -First 5 | Format-Table Start, Length

Start Length
----- ------
    0      4
    4      1
    5      4
    9      1
   10      4
```
{{< /tab >}}
{{< /tabs >}}

## Boundary recovery

`--recover` removes the spaces from a text, segments what is left, and scores the cuts against
where the spaces were, a cut within one byte of a true boundary counting as a hit. `--compare-bpe`
scores byte-pair encoding with 200 merges trained on the same bytes. With no file the text is 400
words drawn from a vocabulary of 15 (`--words` and `--seed` set the draw), so each word recurs
about 27 times; with a file it is the file's own words, up to `--max-bytes` bytes (131,072 by
default).

```console
$ trex seam --recover --compare-bpe
trex seam --recover: 2113 bytes (400 words), 399 true boundaries, order 3, passes 1
  seam (no dictionary):   P=0.998 R=1.000 F1=0.999  (400 cuts, 399 hit)
  count-BPE (200 merges): P=1.000 R=0.411 F1=0.583  (164 piece boundaries)
  -> seam recovers word boundaries +0.416 F1 over count-BPE: the bidirectional
     predictive signal (past<->future branching entropy) BPE has no access to.

$ trex seam --recover --compare-bpe --max-bytes 16384 moby.txt
trex seam --recover: 16383 bytes, 3169 true boundaries, order 3, passes 1
  seam (no dictionary):   P=0.543 R=0.755 F1=0.632  (4405 cuts, 2393 hit)
  count-BPE (200 merges): P=0.365 R=0.939 F1=0.525  (8165 piece boundaries)
  -> seam recovers word boundaries +0.107 F1 over count-BPE: the bidirectional
     predictive signal (past<->future branching entropy) BPE has no access to.
```

On the first 131,072 bytes of Moby Dick seam reads P 0.644, R 0.825, F1 0.723 and count-BPE P
0.397, R 0.981, F1 0.565. Seam takes 0.58 seconds there; with `--compare-bpe` the command takes
7.6 minutes, against 7 seconds at 16 kB, the count-BPE baseline's time growing with the square
of the input.

## Data model

`SeamField`, keyed by byte offset:

| Field | Type | Meaning |
|---|---|---|
| `len` | `usize` | The input length in bytes. |
| `fwd_entropy` | `Vec<f32>` | The forward branching entropy at each byte. |
| `bwd_entropy` | `Vec<f32>` | The backward branching entropy at each byte. |
| `boundary` | `Vec<f32>` | The seam strength of a cut before each byte. |
| `cuts` | `Vec<usize>` | The byte offsets that start a segment, ascending, from `0`. |

| Method | Returns |
|---|---|
| `fwd_at(byte)` / `bwd_at(byte)` / `strength_at(byte)` | One reading, `0.0` past the input. |
| `starts_segment(byte)` | Whether a segment starts at `byte`. |
| `segments()` | The segments as `[start, end)` spans. |
| `internal_cuts()` | The cuts other than `0`. |
| `strong_cuts()` | The cuts whose strength is at least one standard deviation above the mean. |

`analyze(input)` reads with the default configuration and `analyze_with(input, cfg)` with a
`SeamConfig`. `analyze_with_model(input, &model, cfg)` scores against a `SeamModel`, which
`SeamModel::train(corpus, order)` builds and `english_model()` returns for English.
`analyze_tokens` and `analyze_supertokens` return the cuts over the token-kind and supertoken-role
sequences, and `analyze_symbols` reads any `u32` symbol stream.

| `SeamConfig` field | Default | Meaning |
|---|---|---|
| `order` | 3 | The longest context, in bytes, at most 8. |
| `cut_threshold` | 0.6 | A cut needs `boundary > mean + cut_threshold * std`. |
| `min_seg` | 1 | The fewest bytes between two cuts. |
| `spectral_fusion` | `false` | Adds the [spectral](../spectral/) change-points as a bonus. |
| `lexer_fusion` | `true` | Makes every lexer token start a cut. |
| `min_count` | 2 | The observations a context needs before it is used over a shorter one. |
| `passes` | 0 | Confidence passes. `0` runs one. |
| `vigilance` | `None` | Merges contexts whose follower distributions agree to at least this fraction. |

## Algorithm

For each order from 1 to `order` the reader counts, over the whole input, the byte that follows
each context (forward) and the byte that precedes it (backward). At each byte it takes the longest
context seen at least `min_count` times and reads the Shannon entropy of its follower or
predecessor distribution. The seam strength of a cut before byte `t` is the forward entropy at
`t-1` plus the backward entropy at `t`.

A cut is placed at a local maximum of the strength above `mean + cut_threshold * std` and at least
`min_seg` bytes after the last cut. With `lexer_fusion` every token start is a cut and no entropy
cut is inside a token of 12 bytes or fewer. With `spectral_fusion` each spectral change-point
adds 1.5 to the strength of the seams within a byte of it. A second pass and later ones add 2.0 to
both ends of every segment whose bytes recur elsewhere, from the first pass's strengths, and cut
again.

With a model the forward and backward readings are the surprisal, in bits, of the byte under the
model's counts, backing off to shorter contexts and to 8 bits for a context the model never saw,
and the strength of a cut before `t` is the forward surprisal of byte `t` plus the backward
surprisal of byte `t-1`. Token starts are still cuts, and cuts may be inside short tokens.

Over the token kinds and the supertoken roles (`analyze_tokens`, `analyze_supertokens`, and the
`@seam` and `@seam:super` grains) the reader counts symbols in place of bytes, and the strength of
a cut before `t` is the fall of the forward entropy from `t-1` to `t` plus the rise of the
backward entropy, each where it is positive; every local maximum above zero is a cut.

`analyze_across_cores` reads the same field, bit for bit, under a context of up to three bytes. The
forward and the backward counts are counts of the same runs of bytes: `a b c d` counts once for the
context `a b c` and once for `b c d`. Each such run holds a pair of bytes in its middle, so all that
the contexts around a pair read is how the bytes on either side of it fall together. The bytes around
each pair are gathered in runs of the input across the cores, each pair then reads its contexts'
entropies, and each byte reads its own from those, each step across the cores. It takes this path from
64 KB. At 16 MB, its lex included, it took 0.09 to 0.16 of the walk's time. Longer contexts and
`vigilance` are read in one walk. `trex seam` reads this way from 256 KB of input, since a command's
process starts the pool of workers at its first dispatch.

## Cost

Two counting passes, forward and backward, of `order` context updates a byte, then one backoff
lookup and one entropy read a byte in each direction. The contexts held are bounded by the
distinct `k`-grams of the input.

---
title: The units reading
linkTitle: Units
weight: 26
---

Each unit of a layer read against the others: the nearest earlier unit it repeats, by its text
or by the shapes of its tokens; how strongly the input is cut before it and how strongly it holds
together after it; and, given a layer below it, how many of that layer's units it contains and how
many tokens they contain.

Source: [`src/supertoken.rs`](https://github.com/Variably-Constant/trex/blob/main/src/supertoken.rs).

## What it reads that nothing else does

```text
Stop here.
Go on.
STOP HERE.
Stop here.
Go  on.
```

The [echo axis](../echo/) reads whether a token returns. A unit is a run of tokens, a line, a
sentence or a clause, and the units reading reads whether the whole unit returns: the fourth line
is the first again. Read case folded, the third line is the first too, and read by its tokens,
the space between them left out, the fifth is the second. Read by the shapes of its tokens, a
capitalized word, a short word and a period, every line but the shouted one has the first line's
shape.

## The readings

| Field | What it reads |
|---|---|
| Echo | The nearest earlier unit of the unit's key, by its index among the layer's units; none for the first unit of its key. |
| Echoes | How many earlier units are of the unit's key. |
| Shape | The nearest earlier unit whose significant tokens have the shape classes the unit's have, in order; none for the first unit of its shape. |
| Shapes | How many earlier units are of the unit's shape. |
| Seam | The seam strength of the cut before the unit, as the [seam axis](../seam/) reads it; none at the input's first byte. |
| Bound | The binding of the cut after the unit, in bits per pair, in the pair field over the layer's units, as the [gravity axis](../gravity/) reads it at the supertoken grain; none at the last unit. |
| Holds | With a layer below: how many of its units are inside the unit, how many start inside it and end past it, and the fewest, most and mean significant tokens of those inside. |

A unit's key is one of three:

| Key | Two units are of one key where |
|---|---|
| `text`, the default | Their bytes are the same as written. |
| `folded` | Their bytes are the same case folded. |
| `orbit` | Their significant tokens are the same in order, each read as its orbit under a group, `identity` by default, as the [orbit axis](../orbit/) reads a token. The space between the tokens is left out. |

## Reading the units

The layer is named as every axis names one at the supertoken grain: `role`, the role cut's
units, by default, `line`, `sentence`, `clause`, `paragraph`, `document`, `record` or
`partition`, by the same rules.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex units --text $'Stop here.\nGo on.\nSTOP HERE.\nStop here.\nGo  on.' --layer line
trex units (line layer, keyed by text): 47 bytes, 5 units, 1 after one of their key, 3 after one of their shape
  each unit (index, offset and text; the nearest earlier unit of its key and how many earlier units have it; the same of its shape; the seam before it; the bound after it):
    #0     @     0  Stop here.      echo     -   0  shape     -   0  seam      -  bound   0.00
    #1     @    11  Go on.          echo     -   0  shape     0   1  seam   0.00  bound   0.00
    #2     @    18  STOP HERE.      echo     -   0  shape     -   0  seam   1.00  bound   0.00
    #3     @    29  Stop here.      echo     0   1  shape     1   2  seam   1.00  bound   0.00
    #4     @    40  Go  on.         echo     -   0  shape     3   3  seam   0.00  bound      -
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::supertoken::{TextLayer, UnitKey, text_units, unit_echoes, unit_shapes};

let text = b"Stop here.\nGo on.\nSTOP HERE.\nStop here.\nGo  on.";
let toks = trex::lexer::lex(text);
let lines = text_units(&toks, text, TextLayer::Lines);
let nearest = |key| unit_echoes(&lines, &toks, text, key).expect("room for the keys").iter().map(|e| e.nearest).collect::<Vec<_>>();
assert_eq!(nearest(UnitKey::Text), [None, None, None, Some(0), None]);
assert_eq!(nearest(UnitKey::Folded), [None, None, Some(0), Some(2), None]);
let shapes: Vec<Option<usize>> = unit_shapes(&lines, &toks, text).expect("room for the classes").iter().map(|e| e.nearest).collect();
assert_eq!(shapes, [None, Some(0), None, Some(1), Some(3)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> text = "Stop here.\nGo on.\nSTOP HERE.\nStop here.\nGo  on."
>>> [(u.index, u.text, u.echo, u.shape) for u in trex.axes.units(text, layer="line").units]
[(0, 'Stop here.', None, None), (1, 'Go on.', None, 0), (2, 'STOP HERE.', None, None), (3, 'Stop here.', 0, 1), (4, 'Go  on.', None, 3)]
>>> [u.echo for u in trex.axes.units(text, layer="line", key="folded").units]
[None, None, 0, 2, None]
>>> [u.echo for u in trex.axes.units(text, layer="line", key="orbit").units]
[None, None, None, 0, 1]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexUnits "Stop here.`nGo on.`nSTOP HERE.`nStop here.`nGo  on." -Layer Line).Units | Select-Object Index, Text, Echo, Shape

Index Text       Echo Shape
----- ----       ---- -----
    0 Stop here.
    1 Go on.          0
    2 STOP HERE.
    3 Stop here. 0    1
    4 Go  on.         3
```
{{< /tab >}}
{{< /tabs >}}

`--key folded` and `--key orbit`, `key="folded"` and `key="orbit"`, and `-Key Folded` and
`-Key Orbit` read the other keys, and `--group`, `group=` and `-Group` name the group a token is
read under with the orbit key, a group as the echo axis takes one: under `case` the shouted line
is the first's again, and under `numeric` `size 0x10 here` and `size 16 here` are one key.

## The layer below

`--below NAME`, `below=` and `-Below` name a layer whose units each unit holds, as a layer is
named, but not `partition`. A unit holds the units of that layer inside it, from its start to its
end; a unit of the layer below that starts inside it and ends past it is counted as crossing its
end and held by neither, so a layer that nests in the one read has none crossing. Each rule a
sentence's or a clause's end is read by goes to whichever of the two layers reads by it.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex units --text $'One, two. Three.\n\nFour, five six.' --layer paragraph --below clause
trex units (paragraph layer, holding the clause layer's units, keyed by text): 33 bytes, 2 units, 0 after one of their key, 0 after one of their shape
  each unit (index, offset and text; the nearest earlier unit of its key and how many earlier units have it; the same of its shape; the seam before it; the bound after it; the units below inside it and crossing its end, and the fewest, most and mean tokens of those inside):
    #0     @     0  One, two. Thre  echo     -   0  shape     -   0  seam      -  bound   0.00  holds   3 crossing  0  tokens 2-2 mean 2.00
    #1     @    18  Four, five six  echo     -   0  shape     -   0  seam   1.00  bound      -  holds   2 crossing  0  tokens 2-3 mean 2.50
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::supertoken::{CLAUSE_RULE, SENTENCE_RULE, TextLayer, text_units, unit_composition};

let text = b"One, two. Three.\n\nFour, five six.";
let toks = trex::lexer::lex(text);
let paragraphs = text_units(&toks, text, TextLayer::Paragraphs);
let clauses = text_units(&toks, text, TextLayer::Clauses(SENTENCE_RULE, CLAUSE_RULE));
let held = unit_composition(&paragraphs, &clauses, &toks).expect("room for the result");
assert_eq!((held[0].units, held[1].units, held[1].crossing), (3, 2, 0));
let sizes = held[1].sizes.expect("two clauses are inside");
assert_eq!((sizes.fewest, sizes.most, sizes.mean), (2, 3, 2.5));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> held = trex.axes.units("One, two. Three.\n\nFour, five six.", layer="paragraph", below="clause")
>>> [(u.holds.units, u.holds.crossing, u.holds.fewest, u.holds.most, u.holds.mean) for u in held.units]
[(3, 0, 2, 2, 2.0), (2, 0, 2, 3, 2.5)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexUnits "One, two. Three.`n`nFour, five six." -Layer Paragraph -Below Clause).Units | ForEach-Object Holds

Units Crossing Fewest Most Mean
----- -------- ------ ---- ----
    3        0      2    2    2
    2        0      2    3  2.5
```
{{< /tab >}}
{{< /tabs >}}

## Data model

`supertoken::unit_relations(units, toks, bytes, seam, key, below)` reads every relation of a
layer's units over the lex `toks` of `bytes`, with `seam` the seam field of `bytes` where the
caller holds it, or none, and `below` another layer's units or none, and gives a `UnitRelation` a
unit, or `spill::Refused::Memory` where the system refuses the room the keys, their hashes, their
table, the seam strengths or the relations take, each sized before it fills:

| Field | Type | Meaning |
|---|---|---|
| `echo` | `Earlier` | `nearest`, the nearest earlier unit of the unit's key, and `count`, how many earlier units are of it. |
| `shape` | `Earlier` | The same over the shape classes of the unit's significant tokens. |
| `seam` | `Option<f32>` | The seam strength of the cut before the unit. |
| `bound` | `Option<f32>` | The binding of the cut after the unit. |
| `holds` | `Option<Composition>` | With a layer below, `units`, `crossing` and `sizes`, the `fewest`, `most` and `mean` significant tokens of the units inside. |

`unit_echoes`, `unit_shapes` and `unit_composition` read the parts alone,
`gravity::unit_bindings` the bindings, the values `gravity::Readings::read_units` holds, and
`seam::boundaries_at(bytes, cfg, starts)` the seam strengths, the values the seam field holds at
those offsets. A unit's
significant tokens are the ones starting at or after its start and ending at or before its end,
as `supertoken::TokenCounter` counts them. `UnitLayer::named_with_below` names the two layers and
gives each the rules it reads by.

## Algorithm

A unit's key is written as bytes, the unit's own, its case folded bytes, or each of its tokens'
forms under the group behind the form's length, so no two runs of forms spell one key; its shape
is written as its tokens' shape classes. The keys are written across the cores, a run of units a
core, and hashed across the cores; one walk in the units' order then finds each unit's nearest
earlier unit of the same hash and holds the two keys to be equal, and where two keys of one hash
differ every key is read again by itself. A unit below is counted where a unit holds it, by the
significant tokens it holds as `TokenCounter` counts a layer's, and the units are read in leaves
across the cores, so composition keeps nothing but its result.

A seam strength under the default settings is the forward entropy at the byte before the cut and
the backward entropy at the byte after it, both read from the counts of the whole input. From
64 KB, where the seam field's counts are made across the cores, the counts are made once and the
strengths read at the units' starts alone; a shorter input's field is read whole, in one walk.
An input that keeps its seam field, a `trex.Input` or a `Trex.Input`, reads them from the field
it keeps.

---
title: The relation axis
linkTitle: Relation
weight: 95
---

The directed graph between token positions: which bracket head encloses which token, which
operands a binding punctuation joins, which tokens are adjacent, and where content repeats; and
what that graph's tree and its loops measure.

Source: [`src/relation.rs`](https://github.com/Variably-Constant/trex/blob/main/src/relation.rs),
with the graph readings in `holography.rs`, `curvature.rs`, `topology.rs`, `geodesic.rs`,
`entanglement.rs` and `gauge.rs`.

## What it reads that nothing else does

```text
[ x ( x ) ] [ y ( y ) ]
[ x ( y ) ] [ y ( x ) ]
```

In both lines `x` and `y` each occur twice and every name has one shape, so echo and orbit read
the two alike: two names each twice, six forms in two orbits. Relation reads how each use relates
to the scopes around it. In the first line each use is bound by its own scope,
`[ # ( ^0 ) ] [ # ( ^0 ) ]`; in the second each use is free in its scope, the name the other
scope binds, `[ # ( y ) ] [ # ( x ) ]`, and the net holonomy is 0 where the first line's is +2.
The same reading finds a name used outside the scope that binds it, a variable shadowed in a
nested block, or two functions equal up to renaming.

## The relations

| Edge | From | To |
|---|---|---|
| `Encloses` | The word heading a paired bracket. | Each content token inside it. |
| `Operator` | The left operand of `=` or `:`. | The right operand. |
| `Adjacent` | A significant token. | The next significant token. |

An unpaired bracket encloses nothing. Each content token's frame records its depth, the number of
paired brackets around it, and the heads enclosing it, outermost first.

A repeated word, number or literal adds a reuse chord from its previous occurrence. The chord's
residual is the depth of the later occurrence less the depth of the earlier: zero for a reuse
within one scope, positive for a name used deeper than it was first seen, negative for one used
shallower. The holonomy is the summed absolute residual, the net holonomy the summed signed
residual, and the nesting load the number of tokens inside at least one bracket.

## Reading the axis

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex relation --text 'x = 1; f(x, g(x))'
trex relation: 17 bytes, 17 tokens, max depth 2, nesting load 7
  edges: 5 encloses, 1 operator, 12 adjacent
  holonomy: 2 (2 reuse chord(s), 2 scope-crossing), net +2 (reuse flows inward)
  holography: 4 boundary events, 2 bulk node(s), holographic defect 2 (= reuse chords)
  bulk = 5 enclosure edge(s) rebuilt from the boundary + 2 holonomy chord(s)
  curvature: min -4 (sharpest bottleneck), mean -0.35, 8 bridge edge(s)
  topology: 13 nodes, 20 edges, b0 1 component(s), b1 8 independent loop(s), euler -7
  geodesic: longest reuse shortcut collapses a 9-token span to one hop
  entanglement: peak 5, minimal cut 0 crossing(s) before token 15
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::relation::{RelationKind, analyze_bytes};

let text = b"x = 1; f(x, g(x))";
let field = analyze_bytes(text);
assert_eq!(field.max_depth(), 2);
assert_eq!(field.edges_of(RelationKind::Encloses).count(), 5);
assert_eq!(field.edges_of(RelationKind::Operator).count(), 1);
assert_eq!((field.chords.len(), field.holonomy(), field.net_holonomy()), (2, 2, 2));
assert_eq!(trex::topology::analyze_bytes(text).cycle_rank, 8);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> r = trex.axes.relation("x = 1; f(x, g(x))", detail=True)
>>> r.max_depth, r.encloses, r.operators, r.reuse_chords, r.holonomy, r.net_holonomy, r.cycle_rank
(2, 5, 1, 2, 2, 2, 8)
>>> [(c.from_, c.to, c.residual, c.from_offset, c.to_offset) for c in r.chords]
[('x', 'x', 1, 0, 9), ('x', 'x', 1, 9, 14)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Measure-TrexRelation 'x = 1; f(x, g(x))' | Select-Object MaxDepth, Encloses, Operators, ReuseChords, Holonomy, NetHolonomy, CycleRank | Format-List

MaxDepth    : 2
Encloses    : 5
Operators   : 1
ReuseChords : 2
Holonomy    : 2
NetHolonomy : 2
CycleRank   : 8
```
{{< /tab >}}
{{< /tabs >}}

`x` is bound at depth 0 and used at depths 1 and 2, so both chords cross a scope and the net
holonomy is +2.

| Flag | Effect |
|---|---|
| `--edges` | Every directed edge, then every reuse chord with its residual. |
| `--field` | Each enclosed token's depth and enclosing heads. |
| `--canonical` | The [alpha-equivalence form](#alpha-equivalence). |
| `--references` | The numbers that name a length, an offset or a count of the input: [references](#references). |
| `--limit N` | At most `N` rows of `--edges` and `--field`. |

In Python `detail=True` adds the `edges`, `chords` and `frames` lists, an edge's and a chord's
first token under `from_` since `from` is a Python keyword, `canonical=True` the
alpha-equivalence form and `references=True` the references. In PowerShell `-Detail` adds the
`Edges`, `Chords` and `Frames` arrays, `-Canonical` the alpha-equivalence form and `-References`
the references:

```powershell
PS> (Measure-TrexRelation 'x = 1; f(x, g(x))' -Detail).Chords | Format-Table

From To Residual FromOffset ToOffset
---- -- -------- ---------- --------
x    x         1          0        9
x    x         1          9       14
```

## Graph readings

The readings below are of the same edges and chords, taken undirected.

| Reading | What it counts |
|---|---|
| Holography | The bracket open and close events (boundary events), the bracket pairs (bulk nodes), the enclosure edges rebuilt from the open and close sequence alone, and the reuse chords that sequence cannot carry (the holographic defect). |
| Curvature | Per edge, `4 - deg(u) - deg(v) + 3 * triangles(u, v)`: the minimum, the mean, and the bridges, the edges below zero. |
| Topology | Nodes `V`, edges `E`, components `b0`, independent loops `b1 = E - V + b0`, and `V - E`. |
| Geodesic | The most tokens a single reuse chord spans. |
| Entanglement | Per cut between two tokens, the enclosure, operator and reuse edges that cross it; the peak, and the first interior cut with the fewest crossings. |

The CLI names the minimal cut by token index; PowerShell's `MinimalCutOffset` is the byte offset
of that token.

## Alpha-equivalence

The first word inside a `[ ]` binds its scope. The alpha-equivalence form writes each binder as
`#`, each use of a bound name as `^k`, where `k` counts the `[ ]` scopes between the use and its
binder, and keeps a free name literal, so two inputs that differ only in their bound names read
alike:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex relation --canonical --text '[ x ( x ) ]'
... the readings ...
  canonical form (alpha-equivalence):
    [ # ( ^0 ) ]

$ trex relation --canonical --text '[ y ( y ) ]'
... the readings ...
  canonical form (alpha-equivalence):
    [ # ( ^0 ) ]

$ trex relation --canonical --text '[ x ( y ) ]'
... the readings ...
  canonical form (alpha-equivalence):
    [ # ( y ) ]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::gauge::{alpha_equivalent, canonicalize_bytes};

assert_eq!(canonicalize_bytes(b"[ x ( x ) ]"), "[ # ( ^0 ) ]");
assert!(alpha_equivalent(b"[ x ( x ) ]", b"[ y ( y ) ]"));
assert_eq!(canonicalize_bytes(b"[ x ( y ) ]"), "[ # ( y ) ]");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [trex.axes.relation(text, canonical=True).canonical for text in ("[ x ( x ) ]", "[ y ( y ) ]", "[ x ( y ) ]")]
['[ # ( ^0 ) ]', '[ # ( ^0 ) ]', '[ # ( y ) ]']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexRelation '[ x ( x ) ]' -Canonical).Canonical
[ # ( ^0 ) ]

PS> (Measure-TrexRelation '[ y ( y ) ]' -Canonical).Canonical
[ # ( ^0 ) ]

PS> (Measure-TrexRelation '[ x ( y ) ]' -Canonical).Canonical
[ # ( y ) ]
```
{{< /tab >}}
{{< /tabs >}}

## References

`--references` reads the numbers that name a length, an offset or a count of the same input,
which is how records written with their lengths before them are read where no reader knows
their format. It is made only when asked. Each run of decimal digits that is no part of a
fraction or an exponent reads as a whole number `N`, and makes three claims:

- The length claim names the byte `N` past the run and the delimiters right after it, up to four
  of `:`, space, tab, carriage return and line feed. It matches where a token starts or ends
  there, or the input ends there: `5:hello`, `$5\r\nhello` and a `Content-Length` header before
  its body each name the byte after the text they measure.
- The offset claim names byte `N` of the input, as a PDF's `startxref` does, and matches where a
  token starts there.
- The count claim matches where the chain right after the run has `N` records.

A length that ends where the next run of digits starts, after at most four separators (`,`, `$`,
`*`, `:`, `;`, space, tab, carriage return and line feed), links the two records, and the links
make chains. The links are read from the bytes, so `4:spam4:eggs` is two records though the lexer
reads `spam4` as one word. Chance alone matches a length claim about as often as a token starts or
ends at a byte, and an offset claim as often as a token starts at one; the reading prints both
beside the matches:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex relation --references --text '5:hello,5:world,'
... the readings ...
  references: 2 numbers
    lengths: 2 matched, 1.1 by chance
    offsets: 0 matched of 2, 1.0 by chance
    links: 1, counts: 0
    longest chain: 2 records from byte 0
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"5:hello,5:world,";
let refs = trex::selfref::analyze(&trex::lexer::lex(text), text);
let p = refs.profile();
assert_eq!((p.numbers, p.lengths, p.links, p.counts, p.longest), (2, 2, 1, 0, 2));
assert_eq!(refs.chains(), [(0, 2)]);
assert_eq!(p.numbers as f64 * refs.boundary_share(), 1.125);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> refs = trex.axes.relation("5:hello,5:world,", references=True).references
>>> refs.numbers, refs.lengths, refs.links, refs.counts, refs.longest
(2, 2, 1, 0, 2)
>>> refs.chains, refs.lengths_by_chance, refs.offsets_by_chance
([(0, 2)], 1.125, 1.0)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexRelation '5:hello,5:world,' -References).References | Format-List Numbers, Lengths, LengthsByChance, Links, Longest, Chains

Numbers         : 2
Lengths         : 2
LengthsByChance : 1.125
Links           : 1
Longest         : 2
Chains          : {2 records at 0}
```
{{< /tab >}}
{{< /tabs >}}

Both lengths match, though chance alone would match about one of them here, since over half of
these bytes start or end a token: a reading over a few numbers says little, and one over many
says more the further its matches are above chance. A chain's offset is a byte in the CLI and in
Rust, in Python a character of a `str` and a byte of `bytes`, and in PowerShell a UTF-16 code
unit.

### Each supertoken

With `--references`, `--grain super` adds each
[supertoken](../../explanation/architecture/#supertokens)'s references, read over its tile: the
supertoken and the bytes back to the one before it, the first tile from the input's start and the
last to its end. A tile holds the claims of the runs of digits that start in it: the numbers read,
and the length, offset and count claims matched. Below, each record's tile holds its own length
claim, and the one link, from the first record to the second, is the first tile's. The tiles'
counts add up to the input's. The listing shows about 24
supertokens spread evenly, or the first `N` with `--limit N`.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex relation --grain super --references --text '5:hello,
5:world,'
trex relation (super grain): 17 bytes, 9 tokens, 2 supertokens, max depth 0, nesting load 0
  edges: 0 encloses, 2 operator, 7 adjacent
  holonomy: 0 (1 reuse chord(s), 0 scope-crossing), net +0 (balanced)
  holography: 0 boundary events, 0 bulk node(s), holographic defect 1 (= reuse chords)
  bulk = 0 enclosure edge(s) rebuilt from the boundary + 1 holonomy chord(s)
  curvature: min -3 (sharpest bottleneck), mean 0.20, 3 bridge edge(s)
  topology: 8 nodes, 10 edges, b0 1 component(s), b1 3 independent loop(s), euler -2
  geodesic: longest reuse shortcut collapses a 5-token span to one hop
  entanglement: peak 2, minimal cut 0 crossing(s) before token 8
  references: 2 numbers
    lengths: 2 matched, 1.2 by chance
    offsets: 0 matched of 2, 0.9 by chance
    links: 1, counts: 0
    longest chain: 2 records from byte 0
  each supertoken over its tile (numbers, lengths, offsets and counts matched), every 1 of 2:
    @     0  5:hello,       numbers=1   lengths=1   offsets=0   counts=0
    @     9  5:world,       numbers=1   lengths=1   offsets=0   counts=0
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;
use trex::lattice::Input;

let input = Input::new(b"5:hello,\n5:world,");
let read = input.read();
let tiles = read.reference_profiles(Grain::Super);
let claims: Vec<(u64, u64, u64)> = (0..tiles.chunks())
    .map(|k| tiles.run(k, k + 1))
    .map(|p| (p.numbers, p.lengths, p.links))
    .collect();
assert_eq!(claims, [(1, 1, 1), (1, 1, 0)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(s.text, s.numbers, s.lengths, s.links) for s in trex.axes.relation("5:hello,\n5:world,", grain="super", references=True).supertokens]
[('5:hello,', 1, 1, 1), ('5:world,', 1, 1, 0)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexRelation "5:hello,`n5:world," -Grain Super -References).Supertokens | Format-Table Offset, Text, Numbers, Lengths, Links

Offset Text     Numbers Lengths Links
------ ----     ------- ------- -----
     0 5:hello,       1       1     1
     9 5:world,       1       1     0
```
{{< /tab >}}
{{< /tabs >}}

In PowerShell `-Grain Super` with `-References` fills `Supertokens`, and in Python
`grain="super"` with `references=True` fills `supertokens`; without them the call stops and says
to add them. Each supertoken has its offset in the input's own units and its text, with its
tile's numbers and its length, offset and count claims matched and its links. A `Trex.Input` or a
`trex.Input` keeps the supertokens and their tiles' readings,
`Read::reference_profiles(Grain::Super)` in Rust.

## Choosing a threshold

Relation has no threshold of its own: every reading is a count over the graph of the input's
brackets and names, so the choice is which count answers your question. A positive net holonomy
says reuse flows inward, names bound outside a scope and read inside it; a negative one says
values flow back out. The minimal cut names the token where the input splits with fewest
relations crossing, the place to divide it; the geodesic names the longest span one reuse
crosses. To compare inputs, read the same count over each, as the opening example compares two
lines by their canonical forms and their net holonomy, +2 against 0.

## Declarations

A declared shape or kind changes what a token is, and so the nodes of the graph and the names a
reuse chord joins. Every axis that reads tokens takes the declarations a scan takes: `--lib`,
`--shape`, `--shape-after`, `--kind`, `--let` and `--declare` on the command line, `-Library` in
PowerShell and `lib=` in Python ([pattern files](../../pattern-files/)); the
[magnitude](../magnitude/#declarations) page shows one at work.

## Data model

`RelationField`:

| Field | Type | Meaning |
|---|---|---|
| `n_tokens` | `usize` | Tokens in the lexed stream, whitespace included. |
| `spans` | `Vec<(usize, usize)>` | The byte span of each token. |
| `frames` | `Vec<RelationFrame>` | For each token, `depth` and `enclosure`, the enclosing heads outermost first. |
| `edges` | `Vec<Edge>` | `from`, `to` and `kind` of every edge. |
| `chords` | `Vec<Chord>` | `from`, `to` and `residual` of every reuse chord. |
| `nesting_load` | `usize` | Tokens inside at least one paired bracket. |

| Method | Returns |
|---|---|
| `edges_of(kind)` | The edges of one kind. |
| `max_depth()` | The deepest enclosure. |
| `holonomy()` / `net_holonomy()` | The summed absolute and signed residuals. |
| `twisted_chords()` | The chords with a non-zero residual. |
| `contracted_edges(&map)` | The undirected edges between the nodes of a `NodeMap`: one per token, or one per [supertoken](../../../explanation/architecture/#supertokens). |

`relation::analyze(toks, bytes)` reads an already-lexed stream and `analyze_bytes(bytes)` lexes
first. `holography`, `curvature`, `topology`, `geodesic` and `entanglement` each have
`analyze(toks, bytes)`, `analyze_bytes(bytes)` and `analyze_over(toks, bytes, &map)`, the last
reading the graph contracted onto a `NodeMap`. Each also has `of_field(&field)`, which reads it from
a relation field already made, so several of them read one field; holography's takes the tokens too.
`geodesic::max_shortcut(&field)` reads the longest shortcut from the field's chords alone.

`relation::analyze_across_cores(toks, bytes)` reads the same field across the cores from 32,768
tokens. `relation::report(toks, bytes)` reads every number the command prints as a `RelationReport`, with
neither the field nor its edges made: the edges of each kind, the reuses and their holonomy, the
boundary reading, the least and the mean curvature and the bridges, the `Topology`, the longest
shortcut, the peak, and the minimal cut as a `MinimalCut`, which is the index of the token after it,
the byte that token starts at and how many edges cross it. `relation::report_in(x)` reads them of
bytes or an `Input`, whose lattice keeps them.

`SelfRefField`, the [references](#references):

| Field | Type | Meaning |
|---|---|---|
| `claims` | `Vec<Claim>` | Each run of digits's claims, by the byte the run starts at. |
| `starts` | `u64` | The places a token starts at. |
| `boundaries` | `u64` | The places a token starts or ends at, the last token's end among them. |
| `len` | `u64` | The input's length in bytes. |

| Method | Returns |
|---|---|
| `start_share()` / `boundary_share()` | `starts` and `boundaries` over `len`: how often chance alone matches an offset claim and a length claim. |
| `claims_in(start, end)` | The claims of the runs that start inside `start..end`. |
| `profile()` | The `SelfRefProfile` of the whole input. |
| `chains()` | Each chain of two records or more, from the record no other links to: the byte it starts at and its records. |

A `Claim` holds its run's `start` and `value`, whether its `length`, `offset` and `count` claims
match, whether the value names a byte inside the input (`offset_made`), the claim its length links
to (`next`), and the records of the `chain` that starts at it. `SelfRefProfile` holds the
`numbers`, `lengths`, `offsets_made`, `offsets`, `links` and `counts` of a span, which add, and
its `longest` chain, a maximum, so it folds over any span through `AxisCtx::selfref` as every axis
profile does. `selfref::analyze(toks, bytes)` reads the claims against the significant tokens of
a lex, so a lex with its whitespace tokens and one without give the same claims.

## Cost

The command, `trex.axes.relation()` and `Measure-TrexRelation` read their numbers with no edge made:
one pass over the tokens for what each one is, one over the brackets for their groups, one with a map
from content to its last position for the reuses, and one that reads each edge where its later token
is. An edge's curvature is counted from the few tokens beside its two ends, the heads they share and
how many tokens their groups have, so no list of neighbors is made. Every pass but the one over the
brackets runs across the cores from 32,768 tokens. The pass over the edges of a shorter stream does
too, where deep nesting gives it as much to read. An enclosed token has one `Encloses` edge from each
head above it, so the time grows with the tokens times the depth. The memory grows with the tokens,
and by 16 bytes a core for each head around the deepest token.

`relation::analyze` makes the edges themselves, which `--edges`, `--field`, `detail=True` and
`-Detail` list: the enclosure, operator and adjacency edges are one pass over the tokens with a stack
of open brackets, and the reuse chords one pass with a map. Its edges grow with the tokens times the
depth.

The references are one pass over the bytes for the runs of digits, a binary search into the
tokens for each claim, and one pass over the runs from the last for the chains: a record's chain
is known when the record before it is read.

---
title: Relation axis
linkTitle: Relation
weight: 95
---

The relation axis finds pairs of tokens that belong to each other. A pair can be:

- A word and a token in the brackets after it.
- The two sides of `=` or `:`.
- A name and the next place where it is used.

Use it to find where a name is used again, or to compare two blocks of code that differ only in their names. It also finds lengths
and positions in a file with an unknown format.

```console
$ cat invoice.py
RATE = 1.19

def total(price, count):
    return round(price * count * RATE, 2)

print(total(9.99, 3))
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex relation invoice.py
trex relation: 103 bytes, 46 tokens, max depth 2, nesting load 23
  edges: 17 encloses, 2 operator, 30 adjacent
  holonomy: 2 (4 reuse chord(s), 2 scope-crossing), net +2 (reuse flows inward)
  holography: 8 boundary events, 4 bulk node(s), holographic defect 4 (= reuse chords)
  bulk = 17 enclosure edge(s) rebuilt from the boundary + 4 holonomy chord(s)
  curvature: min -9 (sharpest bottleneck), mean -0.89, 25 bridge edge(s)
  topology: 31 nodes, 53 edges, b0 1 component(s), b1 23 independent loop(s), euler -22
  geodesic: longest reuse shortcut collapses a 29-token span to one hop
  entanglement: peak 11, minimal cut 0 crossing(s) before token 43
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::relation::{RelationKind, analyze_bytes};

let code = b"RATE = 1.19

def total(price, count):
    return round(price * count * RATE, 2)

print(total(9.99, 3))
";
let pairs = analyze_bytes(code);
assert_eq!(pairs.max_depth(), 2);
assert_eq!(pairs.edges_of(RelationKind::Encloses).count(), 17);
assert_eq!(pairs.edges_of(RelationKind::Operator).count(), 2);
assert_eq!((pairs.chords.len(), pairs.twisted_chords(), pairs.net_holonomy()), (4, 2, 2));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> report = trex.axes.relation(path="invoice.py")
>>> report.max_depth, report.encloses, report.operators
(2, 17, 2)
>>> report.reuse_chords, report.scope_crossing_chords, report.net_holonomy
(4, 2, 2)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Measure-TrexRelation -Path ./invoice.py | Format-List MaxDepth, Encloses, Operators, ReuseChords, ScopeCrossingChords, NetHolonomy

MaxDepth            : 2
Encloses            : 17
Operators           : 2
ReuseChords         : 4
ScopeCrossingChords : 2
NetHolonomy         : 2
```
{{< /tab >}}
{{< /tabs >}}

Four names are used again. `RATE` and `total` are first written outside all brackets, and later inside some.

## Read the report

| In the report | Meaning |
|---|---|
| `max depth` | The largest number of brackets around one token. |
| `nesting load` | The number of tokens inside brackets, with the spaces. |
| `encloses` | A word before a bracket, and a token inside that bracket, such as `round` and `price`. |
| `operator` | The two sides of a `=` or a `:`, such as `RATE` and `1.19`. |
| `adjacent` | Two neighbors. |
| `reuse chord(s)` | A word, number or quoted text, and the next place with the same text. |
| `scope-crossing` | The reuses with a different number of brackets around the two places. |
| `holonomy` | The sum of these differences, each counted as positive. |
| `net` | The sum of the differences with their sign. Above 0, most names are used deeper inside brackets than before. |

The `:` at the end of the line with `def` makes the second `operator` pair here. The lines from `holography` to `entanglement`
describe [the pairs as a graph](#the-pairs-as-a-graph).

## Names that are used again

`--edges` lists all pairs. The reuses are at the end of the list, and `residual` is the difference in depth:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex relation invoice.py --edges | trex 'residual'
  reuse chords (from -> to, residual = scope jump):
         price -> price      residual +0
         count -> count      residual +0
          RATE -> RATE       residual +1
         total -> total      residual +1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = "RATE = 1.19

def total(price, count):
    return round(price * count * RATE, 2)

print(total(9.99, 3))
";
let pairs = trex::relation::analyze_bytes(code.as_bytes());
let reuses: Vec<(&str, i32, usize)> = pairs
    .chords
    .iter()
    .map(|reuse| {
        let (start, end) = pairs.spans[reuse.from];
        (&code[start..end], reuse.residual, pairs.spans[reuse.to].0 - start)
    })
    .collect();
assert_eq!(reuses, [("price", 0, 32), ("count", 0, 33), ("RATE", 1, 71), ("total", 1, 70)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.relation(path="invoice.py", detail=True)
>>> for reuse in report.chords:
...     print(reuse.from_, reuse.residual, reuse.to_offset - reuse.from_offset)
price 0 32
count 0 33
RATE 1 71
total 1 70
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexRelation -Path ./invoice.py -Detail).Chords | Format-Table

From  To    Residual FromOffset ToOffset
----  --    -------- ---------- --------
price price        0         23       55
count count        0         30       63
RATE  RATE         1          0       71
total total        1         17       87
```
{{< /tab >}}
{{< /tabs >}}

| Difference | Meaning |
|---|---|
| 0 | Both places have the same depth. `price` is in the brackets of `total`, and later in those of `round`. |
| Above 0 | The name is used deeper than before. `RATE` is outside all brackets first, and then inside `round(...)`. |
| Below 0 | The name is used less deep than before, such as a word from a list that is used again after the list. |

Python also prints the distance between the two places, in characters. Look first at the largest differences and distances. A
person who reads the second place has to go far back to find the first one.

## The brackets around a token

`--field` lists each token inside brackets, with its depth and the word before each bracket:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex relation invoice.py --field | trex -F '9.99'
    9.99           d= 2  [print > total]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = "RATE = 1.19

def total(price, count):
    return round(price * count * RATE, 2)

print(total(9.99, 3))
";
let pairs = trex::relation::analyze_bytes(code.as_bytes());
let text = |token: usize| &code[pairs.spans[token].0..pairs.spans[token].1];
let price = (0..pairs.n_tokens).find(|&token| text(token) == "9.99").expect("the number is in the code");
let frame = &pairs.frames[price];
let words: Vec<&str> = frame.enclosure.iter().map(|&word| text(word)).collect();
assert_eq!((frame.depth, words), (2, vec!["print", "total"]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(frame.depth, frame.enclosure) for frame in report.frames if frame.text == "9.99"]
[(2, ['print', 'total'])]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexRelation -Path ./invoice.py -Detail).Frames | Where-Object Text -eq '9.99' | Format-Table

Offset Text Depth Enclosure
------ ---- ----- ---------
    93 9.99     2 {print, total}
```
{{< /tab >}}
{{< /tabs >}}

`9.99` is in the brackets of `total`, which are in the brackets of `print`.

## Compare texts without their names

In Smalltalk, `[ :each | each name ]` is a block of code, and `each` is the name of its input. The first two lines of this file do
the same. The third line has a mistake, because its block has no `each`:

```console
$ cat blocks.st
people collect: [ :each | each name ]
people collect: [ :person | person name ]
people collect: [ :person | each name ]
```

`--canonical` replaces the names, so that lines with the same meaning become equal:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex relation --canonical --text 'people collect: [ :each | each name ]' | trex -A 1 'canonical'
  canonical form (alpha-equivalence):
    people collect : [ : # | ^0 name ]
$ trex relation --canonical --text 'people collect: [ :person | person name ]' | trex -A 1 'canonical'
  canonical form (alpha-equivalence):
    people collect : [ : # | ^0 name ]
$ trex relation --canonical --text 'people collect: [ :person | each name ]' | trex -A 1 'canonical'
  canonical form (alpha-equivalence):
    people collect : [ : # | each name ]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::gauge::{alpha_equivalent, canonicalize_bytes};

let first = b"people collect: [ :each | each name ]";
let second = b"people collect: [ :person | person name ]";
let third = b"people collect: [ :person | each name ]";
assert_eq!(canonicalize_bytes(first), "people collect : [ : # | ^0 name ]");
assert_eq!(canonicalize_bytes(third), "people collect : [ : # | each name ]");
assert!(alpha_equivalent(first, second));
assert!(!alpha_equivalent(first, third));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in open("blocks.st"):
...     print(trex.axes.relation(line, canonical=True).canonical)
people collect : [ : # | ^0 name ]
people collect : [ : # | ^0 name ]
people collect : [ : # | each name ]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./blocks.st | ForEach-Object { (Measure-TrexRelation $_ -Canonical).Canonical }
people collect : [ : # | ^0 name ]
people collect : [ : # | ^0 name ]
people collect : [ : # | each name ]
```
{{< /tab >}}
{{< /tabs >}}

| In the result | Meaning |
|---|---|
| `#` | The name of the block. This is the first word inside `[ ]`. |
| `^0` | The name of the block around this place. `^1` is the name of the next block outside it. |
| A word | A word that is not the name of a block around it, such as `each` in the third line. |

TREX reads only blocks in `[ ]`, and only their first word as a name. In `[ :sum :each | sum + each ]`, it replaces `sum` and
keeps `each`.

## Find lengths, counts and positions

Many files contain numbers that describe the file itself. The first file here has the number of its messages in the first line,
and the length of each message before its text. The second file ends with an index of positions, as a PDF file does:

```console
$ cat messages.txt
3
12:order placed
7:shipped
9:delivered
$ cat recipes.txt
Bread: flour, water, salt, yeast
Soup: onions, carrots, stock
Salad: lettuce, olives, lemon
Index: Bread 0, Soup 33, Salad 62
```

`--references` compares each whole number with these three meanings:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex relation messages.txt --references | trex -A 5 'references'
  references: 4 numbers
    lengths: 4 matched, 1.6 by chance
    offsets: 0 matched of 4, 1.1 by chance
    links: 2, counts: 1
    longest chain: 3 records from byte 2
$ trex relation recipes.txt --references | trex -A 5 'references'
  references: 3 numbers
    lengths: 1 matched, 1.3 by chance
    offsets: 3 matched of 3, 0.8 by chance
    links: 0, counts: 0
    no chain of two records or more
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let messages = b"3
12:order placed
7:shipped
9:delivered
";
let found = trex::selfref::analyze(&trex::lexer::lex(messages), messages);
let totals = found.profile();
assert_eq!((totals.numbers, totals.lengths, totals.counts), (4, 4, 1));
assert_eq!(found.chains(), [(2, 3)]);

let recipes = b"Bread: flour, water, salt, yeast
Soup: onions, carrots, stock
Salad: lettuce, olives, lemon
Index: Bread 0, Soup 33, Salad 62
";
let found = trex::selfref::analyze(&trex::lexer::lex(recipes), recipes);
let positions: Vec<u64> = found.claims.iter().filter(|number| number.offset).map(|number| number.value).collect();
assert_eq!(positions, [0, 33, 62]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> found = trex.axes.relation(path="messages.txt", references=True).references
>>> found.numbers, found.lengths, found.lengths_by_chance, found.counts, found.chains
(4, 4, 1.6, 1, [(2, 3)])
>>> found = trex.axes.relation(path="recipes.txt", references=True).references
>>> found.numbers, found.offsets, round(found.offsets_by_chance, 1)
(3, 3, 0.8)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $found = (Measure-TrexRelation -Path ./messages.txt -References).References
PS> $found | Format-List Numbers, Lengths, LengthsByChance, Counts, Chains

Numbers         : 4
Lengths         : 4
LengthsByChance : 1.6
Counts          : 1
Chains          : {3 records at 2}

PS> (Measure-TrexRelation -Path ./recipes.txt -References).References | Format-List Numbers, Offsets, OffsetsByChance

Numbers         : 3
Offsets         : 3
OffsetsByChance : 0.785714285714286
```
{{< /tab >}}
{{< /tabs >}}

| In the report | Meaning |
|---|---|
| `lengths` | A token starts or ends that many bytes after the number and its `:`, spaces or line end. |
| `offsets` | A token starts at that byte of the file. The first byte is 0. |
| `by chance` | The matches to expect if the numbers had no such meaning. |
| `links` | The lengths whose text ends where the next length starts. |
| `counts` | The numbers with exactly that many linked records after them, such as `3`. |
| `longest chain` | The most records that are linked in a row, and the position of the first. |

A number can match by chance. As a length, even the `3` in the first line matches, because the word `order` starts three bytes
after that line. Use these signs together:

- Many more matches than by chance, in a file with many numbers.
- A chain of several records.
- A count that fits the chain after it.

Python and PowerShell read a file as text, so bytes that are not text change the positions. For a PDF or another binary file, use
the command line, or give them the bytes:

- Python: `trex.axes.relation(open("scan.pdf", "rb").read(), references=True)`
- PowerShell: `Measure-TrexRelation -Input (New-TrexInput -Path ./scan.pdf -Map) -References`

### Each record

`--grain super --layer line` counts the matches in each line:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex relation messages.txt --references --grain super --layer line | trex -F '@'
    @     0  3              numbers=1   lengths=1   offsets=0   counts=1
    @     2  12:order place numbers=1   lengths=1   offsets=0   counts=0
    @    18  7:shipped      numbers=1   lengths=1   offsets=0   counts=0
    @    28  9:delivered    numbers=1   lengths=1   offsets=0   counts=0
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let messages = b"3
12:order placed
7:shipped
9:delivered
";
let found = trex::selfref::analyze(&trex::lexer::lex(messages), messages);
let numbers: Vec<(u64, bool, bool)> = found.claims.iter().map(|number| (number.value, number.length, number.count)).collect();
assert_eq!(numbers, [(3, true, true), (12, true, false), (7, true, false), (9, true, false)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.axes.relation(path="messages.txt", references=True, grain="super", layer="line").supertokens:
...     print(line.numbers, line.lengths, line.counts, line.links, line.text)
1 1 1 0 3
1 1 0 1 12:order placed
1 1 0 1 7:shipped
1 1 0 0 9:delivered
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexRelation -Path ./messages.txt -References -Grain Super -Layer Line).Supertokens | Format-Table Numbers, Lengths, Counts, Links, Text

Numbers Lengths Counts Links Text
------- ------- ------ ----- ----
      1       1      1     0 3
      1       1      0     1 12:order placed
      1       1      0     1 7:shipped
      1       1      0     0 9:delivered
```
{{< /tab >}}
{{< /tabs >}}

[The units of `--grain super`](../../cli/axis-commands/#the-units-of---grain-super) lists the other units.

## The pairs as a graph

TREX also reads the pairs as a graph. Each token that is not a space is a node, and each pair is an edge:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex relation invoice.py | trex -A 3 'curvature'
  curvature: min -9 (sharpest bottleneck), mean -0.89, 25 bridge edge(s)
  topology: 31 nodes, 53 edges, b0 1 component(s), b1 23 independent loop(s), euler -22
  geodesic: longest reuse shortcut collapses a 29-token span to one hop
  entanglement: peak 11, minimal cut 0 crossing(s) before token 43
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = b"RATE = 1.19

def total(price, count):
    return round(price * count * RATE, 2)

print(total(9.99, 3))
";
let report = trex::relation::report(&trex::lexer::lex(code), code);
assert_eq!((report.topology.nodes, report.topology.edges, report.topology.cycle_rank), (31, 53, 23));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report.nodes, report.graph_edges, report.cycle_rank
(31, 53, 23)
>>> report.max_shortcut, report.peak_entanglement, report.bridges
(29, 11, 25)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Measure-TrexRelation -Path ./invoice.py | Format-List Nodes, GraphEdges, CycleRank, MaxShortcut, PeakEntanglement, Bridges

Nodes            : 31
GraphEdges       : 53
CycleRank        : 23
MaxShortcut      : 29
PeakEntanglement : 11
Bridges          : 25
```
{{< /tab >}}
{{< /tabs >}}

| In the report | Meaning |
|---|---|
| `boundary events`, `bulk node(s)` | The number of brackets, and of pairs of brackets. |
| `holographic defect` | The number of reuses. The brackets alone do not show these pairs. |
| `curvature` | For each edge: 4, minus the edges of its two tokens, plus 3 for each token that has an edge to both. |
| `bridge edge(s)` | The edges with a curvature below 0. |
| `component(s)` | The separate parts of the graph. Neighbors are pairs, so a file has one part. |
| `independent loop(s)` | The edges, minus the nodes, plus the parts. More brackets and reuses give more loops. |
| `euler` | The nodes minus the edges. |
| `geodesic` | The largest distance between a name and its next use, in tokens with the spaces. |
| `peak` | The largest number of pairs with one token before a place and one after it. |
| `minimal cut` | The first place inside the file with the fewest such pairs. |

The last two values do not count the pairs of neighbors.

One value alone is not useful. Compare the values of two versions of a file: more loops, a higher peak and a longer distance show
that the parts of the text depend more on each other.

A pattern has no condition for this axis. To find a name that hides another one, use a
[saved name](../../../how-to/read-and-change-code/find-a-name-reused-across-scopes/).

## Options

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--edges` | `detail=True` | `-Detail` | Adds every pair and every reuse. |
| `--field` | `detail=True` | `-Detail` | Adds every token inside brackets. |
| `--canonical` | `canonical=True` | `-Canonical` | Adds the text without its names. |
| `--references` | `references=True` | `-References` | Adds the lengths, counts and positions. |
| `--limit N` | Not available | Not available | Prints at most N rows of each list. |

[Axis commands](../../cli/axis-commands/) has the options that most axes have. `--grain super` needs `--references` here.

## Fields of the report

The names in PowerShell are the same in Pascal case, such as `MaxDepth`:

| Field | Contents |
|---|---|
| `max_depth`, `nesting_load` | The largest depth, and the number of tokens inside brackets. |
| `encloses`, `operators`, `adjacencies` | The number of pairs of each kind. |
| `reuse_chords`, `scope_crossing_chords` | The number of reuses, and of those with a difference in depth. |
| `holonomy`, `net_holonomy` | The sums of the differences. |
| `edges` | One item for each pair: `kind`, `from_`, `to`, `from_offset` and `to_offset`. |
| `chords` | One item for each reuse: `from_`, `to`, `residual`, `from_offset` and `to_offset`. |
| `frames` | One item for each token inside brackets: `offset`, `text`, `depth` and `enclosure`. |
| `canonical` | The text without its names. |
| `references` | `numbers`, `lengths`, `offsets_made`, `offsets`, `counts`, `links`, `longest`, `chains`, `lengths_by_chance` and `offsets_by_chance`. |
| `supertokens` | One item for each unit: `offset`, `text`, `numbers`, `lengths`, `offsets`, `counts` and `links`. |
| `boundary_events`, `bulk_nodes` | The number of brackets, and of pairs of brackets. |
| `boundary_closed` | True if each bracket has a partner. |
| `rebuilt_edges`, `holographic_defect` | The `encloses` pairs found from the brackets alone, and the number of reuses. |
| `nodes`, `graph_edges`, `components` | The nodes, the edges and the separate parts of the graph. |
| `cycle_rank`, `euler` | The number of loops, and the nodes minus the edges. |
| `min_ricci`, `mean_ricci`, `bridges` | The smallest and the average curvature, and the number of edges below 0. |
| `max_shortcut`, `peak_entanglement` | The largest distance between a name and its next use, and the peak. |
| `minimal_cut`, `minimal_cut_offset` | The number of pairs across the cut, and its position. |

- `offsets_made` is the number of values that can be a position in the file. `longest` is the size of the longest chain.
- An item of `chains` has the position of the chain and the number of its records. In PowerShell, their names are `Offset` and
  `Records`.
- In PowerShell, `from_` is `From`.

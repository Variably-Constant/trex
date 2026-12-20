---
title: The orbit axis
linkTitle: Orbit
weight: 40
---

The orbit axis reads each token as the canonical representative of its orbit under a symmetry
group: two spans that differ only by a symmetry of the group are one token.

Source: [`src/orbit.rs`](https://github.com/Variably-Constant/trex/blob/main/src/orbit.rs),
[`src/canon.rs`](https://github.com/Variably-Constant/trex/blob/main/src/canon.rs).

## What it reads that nothing else does

```text
ERROR disk full; Error disk full; error disk full
```

As written, the three spellings of the level are three different words, each seen once: echo finds
`disk` and `full` recurring three times and the level not at all. Orbit reads each token under a
symmetry, here case, and folds `ERROR`, `Error` and `error` into one orbit, six forms into four;
echo keyed under the same group then finds the level three times too. Under `notation`, `θ` and
`theta` are one symbol, and under `shape` an unseen word joins the words spelled like it.

## The groups

| Group | One orbit | Where |
|---|---|---|
| `identity` | The literal bytes. | `OrbitGroup::Identity` |
| `case` | `Cat` = `cat` = `CAT`, at one of [four widths](#the-widths-of-case) | `OrbitGroup::Case` (`CaseFold`) |
| `notation` | `theta` = `\theta` = the glyph, case folded too | `OrbitGroup::Notation` (`canon::canon_symbol`) |
| `shape` | `cat` = `dog` = `bat` (`CVC`) | `OrbitGroup::Shape` |
| `e8` | `aei` = `bcd` = `123`, one profile of character kinds | `OrbitGroup::E8` (`orbit::embed_e8`) |
| `ip` | `2001:DB8::1` = `2001:db8:0:0:0:0:0:1` | `OrbitGroup::Ip` |
| `url` | `HTTP://Example.Com:80` = `http://example.com/` | `OrbitGroup::Url` |
| `time` | `2024-01-02T03:04:05Z` = `2024-01-02T04:04:05+01:00`, one instant | `OrbitGroup::Time` |
| `path` | `C:\a\b` = `C:/a/b` | `OrbitGroup::Path` |
| `fold` | `Café` = `cafe` = the fullwidth `ｃａｆｅ` | `OrbitGroup::Fold` |
| `numeric` | `1e3` = `0x3e8` = `1_000` = `1000.0` | `OrbitGroup::Numeric` |
| A typed relation | `10.0.0.1` = `10.0.0.200` under `subnet/24`, `amy@corp.example` = `bob@corp.example` under `domain` | `OrbitGroup::Typed` |
| Register renaming | Code blocks up to a relabeling of registers. | `canon::rename_invariant_sig` |

A word's shape is its consonant, vowel and digit pattern, invariant to which symbol fills each
slot, so an unseen word maps to a known shape orbit. `e8` reads a span as eight counts: its
vowels, consonants, digits, spaces, punctuation, capitals and other bytes, and a band for its
length. Two spans are one orbit when their counts are related by a symmetry of the E8 lattice,
and swapping the counts of two kinds is such a symmetry, so `aei`, `bcd` and `123` fold though
they share no character, while `cat` and `the`, two consonants and a vowel in either order, are a second
orbit. Under `shape` the five stay apart:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex orbit --group e8 --collapse --text 'aei bcd 123 cat the'
trex orbit --collapse (group e8): 5 raw forms -> 2 orbits (2.5x reduction)
    "E8[0,0,0,0,0,0,4,8]"  <-  ["123", "aei", "bcd"]
    "E8[0,0,0,0,0,2,4,6]"  <-  ["cat", "the"]

$ trex orbit --group shape --collapse --text 'aei bcd 123 cat the'
trex orbit --collapse (group shape): 5 raw forms -> 5 orbits (1x reduction)
    "CCC"
    "CCV"
    "CVC"
    "DDD"
    "VVV"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{OrbitGroup, canonical};

assert_eq!(canonical(b"aei", OrbitGroup::E8), canonical(b"123", OrbitGroup::E8));
assert_eq!(canonical(b"cat", OrbitGroup::E8), canonical(b"the", OrbitGroup::E8));
assert_ne!(canonical(b"aei", OrbitGroup::E8), canonical(b"cat", OrbitGroup::E8));
assert_ne!(canonical(b"aei", OrbitGroup::Shape), canonical(b"123", OrbitGroup::Shape));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> r = trex.axes.orbit("aei bcd 123 cat the", group="e8")
>>> r.forms, r.orbits
(5, 2)
>>> [(c.orbit, c.forms) for c in r.classes]
[('E8[0,0,0,0,0,0,4,8]', ['123', 'aei', 'bcd']), ('E8[0,0,0,0,0,2,4,6]', ['cat', 'the'])]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexOrbit 'aei bcd 123 cat the' -Group e8).Classes | Format-Table

Orbit               Forms
-----               -----
E8[0,0,0,0,0,0,4,8] {123, aei, bcd}
E8[0,0,0,0,0,2,4,6] {cat, the}
```
{{< /tab >}}
{{< /tabs >}}

Every group in the table but register renaming is a value of `--group`, `-Group` and `group=`
on the orbit, echo and shape readings, and a pattern's `(?orbit:G ...)` takes each of them, as
the [pattern syntax](../../pattern-syntax/#binding-back-reference-and-symmetry) page lists. A
typed relation is any relation that page names, `day` and `hour` among them, with its width where
it takes one, as in `subnet/24`.

Every use calls `orbit::canonical(span, group)`: `collapse` folds symmetry-equivalent spans to
one token and reports how much that shrinks the vocabulary, `shape_boundaries` cuts where the
symbol kind changes, `matches` returns every span in a query's orbit, and `same_orbit` says
whether two spans are in one orbit.

## The widths of case

`case` folds by Unicode simple case folding, which gives every character one character. A letter
is one letter in each of its forms: `s` and the long s `ſ`, and a sigma, a final sigma and a
capital one. A width after a slash names another fold, wherever a group is named:

| Group | Folds by | One orbit | In Rust |
|---|---|---|---|
| `case/ascii` | The ASCII letters alone, `A` to `Z` with `a` to `z`. | `is` = `IS`, and `iſ` apart | `CaseFold::Ascii` |
| `case` | Unicode simple case folding, one character to one. | `is` = `IS` = `iſ`, and `ΣΣ` = `σσ` | `CaseFold::Simple` |
| `case/full` | Unicode full case folding, one character to one, two or three. | `STRASSE` = `straße`, the sharp s folding to `ss` | `CaseFold::Full` |
| `case/lower` | The text lowercased whole. | `ΣΑΣ` = `σας`, a capital sigma at a word's end lowercasing to a final one | `CaseFold::Lower` |

ASCII, simple and full folding nest in that order: two texts one of them reads as one, the next
reads as one too. `case/lower` is none of the three, since what a letter lowercases to can turn
on where it is in its text: `ΣΣ` lowercases to `σς`, so it is not `σσ` there. The foldings are
those of Unicode 18.0.0's `CaseFolding.txt`, and its Turkic foldings of the dotted and the
dotless i are not read. `fold` decomposes compatibility forms, drops marks and then folds by full
case folding. In a [byte-pattern](../../pattern-syntax/#byte-patterns) `(?i)` is the simple fold
and `(?ia)` the ASCII one.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex orbit --collapse --group case --text 'is IS iſ STRASSE straße Strasse'
trex orbit --collapse (group case): 6 raw forms -> 3 orbits (2x reduction)
    "is"  <-  ["IS", "is", "iſ"]
    "strasse"  <-  ["STRASSE", "Strasse"]
    "straße"

$ trex orbit --collapse --group case/ascii --text 'is IS iſ STRASSE straße Strasse'
trex orbit --collapse (group case/ascii): 6 raw forms -> 4 orbits (1.5x reduction)
    "is"  <-  ["IS", "is"]
    "iſ"
    "strasse"  <-  ["STRASSE", "Strasse"]
    "straße"

$ trex orbit --collapse --group case/full --text 'is IS iſ STRASSE straße Strasse'
trex orbit --collapse (group case/full): 6 raw forms -> 2 orbits (3x reduction)
    "is"  <-  ["IS", "is", "iſ"]
    "strasse"  <-  ["STRASSE", "Strasse", "straße"]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{CaseFold, OrbitGroup, same_orbit};

let same = |a: &str, b: &str, fold: CaseFold| same_orbit(a.as_bytes(), b.as_bytes(), OrbitGroup::Case(fold));
assert!(same("is", "iſ", CaseFold::Simple) && !same("is", "iſ", CaseFold::Ascii));
assert!(same("STRASSE", "straße", CaseFold::Full) && !same("STRASSE", "straße", CaseFold::Simple));
assert!(same("ΣΣ", "σσ", CaseFold::Simple) && !same("ΣΣ", "σσ", CaseFold::Lower));
assert_eq!(OrbitGroup::parse("case/full"), Some(OrbitGroup::Case(CaseFold::Full)));
assert_eq!(OrbitGroup::parse("case"), Some(OrbitGroup::Case(CaseFold::Simple)));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> r = trex.axes.orbit("is IS iſ STRASSE straße Strasse", group="case/full")
>>> r.forms, r.orbits
(6, 2)
>>> [(c.orbit, c.forms) for c in r.classes]
[('is', ['IS', 'is', 'iſ']), ('strasse', ['STRASSE', 'Strasse', 'straße'])]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexOrbit 'is IS iſ STRASSE straße Strasse' -Group case/full).Classes | Format-Table

Orbit   Forms
-----   -----
is      {IS, is, iſ}
strasse {STRASSE, Strasse, straße}
```
{{< /tab >}}
{{< /tabs >}}

## Reading the axis

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex orbit --same-as cat --group case --text 'the Cat and the CAT and a cat'
trex orbit --same-as "cat" (group case): 3 spans in the same orbit
    [     4..7     ] "Cat"
    [    16..19    ] "CAT"
    [    26..29    ] "cat"

$ trex orbit --collapse --group shape --text 'cat dog bat sat mat the fox'
trex orbit --collapse (group shape): 7 raw forms -> 2 orbits (3.5x reduction)
    "CCV"
    "CVC"  <-  ["bat", "cat", "dog", "fox", "mat", "sat"]

$ trex orbit --boundary --text 'cat123dog!!'
trex orbit --boundary: 3 symbol-kind transitions
    [     0..3     ] "cat"
    [     3..6     ] "123"
    [     6..9     ] "dog"
    [     9..11    ] "!!"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{CaseFold, OrbitGroup, canonical};

let case = OrbitGroup::Case(CaseFold::Simple);
assert_eq!(canonical(b"Cat", case), canonical(b"CAT", case));
assert_eq!(canonical(b"dog", OrbitGroup::Shape), "CVC");
assert_eq!(canonical(b"the", OrbitGroup::Shape), "CCV");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> r = trex.axes.orbit("the Cat and the CAT and a cat", group="case", same_as="cat")
>>> r.tokens, r.forms, r.orbits
(8, 6, 4)
>>> [(t.text, t.offset) for t in r.matches]
[('Cat', 4), ('CAT', 16), ('cat', 26)]
>>> [(c.orbit, c.forms) for c in trex.axes.orbit("cat dog bat sat mat the fox").classes]
[('CCV', ['the']), ('CVC', ['bat', 'cat', 'dog', 'fox', 'mat', 'sat'])]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Measure-TrexOrbit 'the Cat and the CAT and a cat' -Group case -SameAs cat | Select-Object Tokens, Forms, Orbits, Matches | Format-List

Tokens  : 8
Forms   : 6
Orbits  : 4
Matches : {Cat at 4, CAT at 16, cat at 26}

PS> (Measure-TrexOrbit 'cat dog bat sat mat the fox' -Group shape).Classes | Format-Table

Orbit Forms
----- -----
CCV   {the}
CVC   {bat, cat, dog, fox…}
```
{{< /tab >}}
{{< /tabs >}}

`--group G` names the group, any one [above](#the-groups) and `shape` by default. `--collapse`
prints the orbit table and the vocabulary reduction, `--boundary` the symbol-kind boundaries and
`--same-as QUERY` every span in the query's orbit; with no mode flag each token is listed with its
representative, and `--limit N` stops any of these lists after `N` rows and counts the rest. In
PowerShell `-Group` names the group and `-SameAs` lists the tokens in one
text's orbit; in Python `group=` and `same_as=` do, and `detail=True` adds every token with its
orbit and the runs of one kind of character.

## Records by their fields

`--fields` reads each line as a record of fields under the group. The fields are the spans between
the separator that appears most often outside brackets, of a comma, a semicolon, a bar, an
ampersand and a tab, or between runs of spaces where the line has none of them. Where a line starts
with a bracket and ends with its mate, as a JSON Lines object does, the fields are the spans inside
that pair. Each field is folded token by token under the group, and the records are counted three
ways: as written, by their fields in order, and by their fields in any order. A record that is the
same as another except for the order of its fields, as a JSON object written with its keys in
another order is, is what the third count finds.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex orbit --fields --group identity --text $'a=1, b=2\nb=2, a=1\na=1, b=2\nc=3\n'
trex orbit --fields (group identity): 4 records, 3 with two fields or more
    distinct as written: 3
    distinct by their fields in order: 3
    distinct by their fields in any order: 2
    the same as another except for the order of their fields: 1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::OrbitGroup;
use trex::record_orbit::read_lines;

let records = read_lines(b"a=1, b=2\nb=2, a=1\na=1, b=2\nc=3\n", OrbitGroup::Identity);
assert_eq!((records.records, records.multi_field), (4, 3));
assert_eq!((records.distinct_written(), records.distinct_in_order(), records.distinct_in_any_order()), (3, 3, 2));
assert_eq!(records.order_only(), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> f = trex.axes.orbit("a=1, b=2\nb=2, a=1\na=1, b=2\nc=3\n", group="identity", fields=True).fields
>>> f.records, f.distinct_written, f.distinct_in_order, f.distinct_any_order, f.order_only
(4, 3, 3, 2, 1)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexOrbit "a=1, b=2`nb=2, a=1`na=1, b=2`nc=3`n" -Group identity -Fields).Fields | Format-List

Records          : 4
MultiField       : 3
DistinctWritten  : 3
DistinctInOrder  : 3
DistinctAnyOrder : 2
OrderOnly        : 1
```
{{< /tab >}}
{{< /tabs >}}

A declared atom lexes the lines as it lexes the tokens, and a `Trex.Input` or a `trex.Input` read
with the default lex keeps the reading. Over 52 text files of 831,764 lines, field order alone hid
94 repeats, all in three files, and over 39,251 JSON Lines objects it hid none: the fold in any
order finds the records a producer wrote in another order, which most producers never do.

### Each supertoken

With `--fields`, `--grain super` adds each [supertoken](../../explanation/architecture/#supertokens)'s
records, read over its tile: the records whose line starts in the supertoken and the bytes back to
the one before it, so the tiles add up to the whole input's counts. A supertoken runs to a line's
end, a semicolon or a bracket, so below each line's record is read by its first supertoken, the
third's after its indent. `--grain super` without `--fields` is refused. The listing shows about 24
supertokens spread evenly, or the first `N` with `--limit N`.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex orbit --fields --group identity --grain super --text $'a=1; b=2\nc=3\n  d=4; e=5\n'
trex orbit --fields (group identity, super grain): 3 records, 2 with two fields or more, 5 supertokens
    distinct as written: 3
    distinct by their fields in order: 3
    distinct by their fields in any order: 3
    the same as another except for the order of their fields: 0
  each supertoken over its tile (records whose line starts in it: with two fields or more, distinct as written, by fields in order and in any order), every 1 of 5:
    @     0  a=1            records=1   two+=1   written=1   in order=1   any order=1
    @     5  b=2            records=0   two+=0   written=0   in order=0   any order=0
    @     9  c=3            records=1   two+=0   written=1   in order=1   any order=1
    @    15  d=4            records=1   two+=1   written=1   in order=1   any order=1
    @    20  e=5            records=0   two+=0   written=0   in order=0   any order=0
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::orbit::OrbitGroup;
use trex::profile::{AxisCtx, fold_tiles};
use trex::record_orbit::{RecordField, RecordOrbits};

let text: &[u8] = b"a=1; b=2\nc=3\n  d=4; e=5\n";
let toks = trex::lexer::lex(text);
let units = trex::supertoken::supertokens_from(&toks, text);
let field = RecordField::new(text, &toks, OrbitGroup::Identity, &trex::ShapeSet::new());
let ctx = AxisCtx { records: Some(&field), ..AxisCtx::new(text) };
let tiles: Vec<RecordOrbits> = fold_tiles(&units, &toks, text.len(), &ctx);
let records: Vec<u64> = tiles.iter().map(|t| t.records).collect();
assert_eq!(records, [1, 0, 1, 1, 0]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(s.text, s.records) for s in trex.axes.orbit("a=1; b=2\nc=3\n  d=4; e=5\n", group="identity", fields=True, grain="super").supertokens]
[('a=1', 1), ('b=2', 0), ('c=3', 1), ('d=4', 1), ('e=5', 0)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexOrbit "a=1; b=2`nc=3`n  d=4; e=5`n" -Group identity -Fields -Grain Super).Supertokens | Format-Table Offset, Text, Records, MultiField

Offset Text Records MultiField
------ ---- ------- ----------
     0 a=1        1          1
     5 b=2        0          0
     9 c=3        1          0
    15 d=4        1          1
    20 e=5        0          0
```
{{< /tab >}}
{{< /tabs >}}

## In a pattern

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '(?orbit:case "cat")' --text 'the Cat and the CAT and a cat'
[4..7] "Cat"
[16..19] "CAT"
[26..29] "cat"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let pat = trex::parse(r#"(?orbit:case "cat")"#).expect("valid pattern");
let text = "the Cat and the CAT and a cat";
let found: Vec<&str> = trex::scan(&pat, text.as_bytes()).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, ["Cat", "CAT", "cat"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern('(?orbit:case "cat")').scan("the Cat and the CAT and a cat")]
['Cat', 'CAT', 'cat']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '(?orbit:case "cat")' -InputObject 'the Cat and the CAT and a cat' -Raw
Cat
CAT
cat
```
{{< /tab >}}
{{< /tabs >}}

## Choosing a threshold

Orbit has no numeric threshold: its one setting is the group, and the group decides what counts
as the same token. Choose the narrowest group that folds the variation you mean to ignore and no
more. `case` folds `Cat`, `CAT` and `cat` and keeps every other word its own; `shape` folds them
too, but would also fold `dog`, `bat` and any other consonant-vowel-consonant word into the same
orbit. `--collapse` shows what a group folds, so compare two before choosing:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex orbit --collapse --group case --text 'the Cat and the CAT and a cat'
trex orbit --collapse (group case): 6 raw forms -> 4 orbits (1.5x reduction)
    "a"
    "and"
    "cat"  <-  ["CAT", "Cat", "cat"]
    "the"

$ trex orbit --collapse --group shape --text 'the Cat and the CAT and a cat'
trex orbit --collapse (group shape): 6 raw forms -> 4 orbits (1.5x reduction)
    "CCV"
    "CVC"  <-  ["CAT", "Cat", "cat"]
    "V"
    "VCC"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{CaseFold, OrbitGroup, canonical};

let case = OrbitGroup::Case(CaseFold::Simple);
assert_eq!(canonical(b"CAT", case), "cat");
assert_eq!(canonical(b"CAT", OrbitGroup::Shape), canonical(b"dog", OrbitGroup::Shape));
assert_ne!(canonical(b"CAT", case), canonical(b"dog", case));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(c.orbit, c.forms) for c in trex.axes.orbit("the Cat and the CAT and a cat", group="case").classes if len(c.forms) > 1]
[('cat', ['CAT', 'Cat', 'cat'])]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexOrbit 'the Cat and the CAT and a cat' -Group case).Classes | Where-Object { $_.Forms.Count -gt 1 } | Format-Table Orbit, Forms

Orbit Forms
----- -----
cat   {CAT, Cat, cat}
```
{{< /tab >}}
{{< /tabs >}}

Over this line the two groups fold the same three spellings, so either reads them as one; over a
line that also held `dog`, `shape` would fold it in with them and `case` would not.

## Declarations

A declared shape or kind changes what a token is, and so changes the span a group canonicalizes. Every
axis that reads tokens takes the declarations a scan takes: `--lib`, `--shape`, `--shape-after`,
`--kind`, `--let` and `--declare` on the command line, `-Library` in PowerShell and `lib=` in
Python ([pattern files](../../pattern-files/)); the [magnitude](../magnitude/#declarations) page
shows one at work.

## Grain separation

The register-renaming orbit separates a coarse grain (functions) from a fine grain (basic
blocks) in a token stream with no markers given: a recurring prologue at each function head is
one rename-invariant orbit whatever registers it uses. `trex seam --grain-separation` scores four
strategies against known grain on a synthetic stream:

```console
$ trex seam --grain-separation --words 60
trex seam --grain-separation: 1539 instructions, 60 functions, 210 blocks (synthetic)
  flat single-threshold  (function): P=0.198 R=0.900 F1=0.324  <- the conflation
  multi-scale coarse tier(function): P=0.417 R=0.250 F1=0.312
  multi-scale fine tier  (block)   : P=0.430 R=0.367 F1=0.396
  prologue-orbit         (function): P=1.000 R=1.000 F1=1.000
  UNIFIED  discovered coarse marker [8, 0, 1] (the recurring inter-function transition):
    function (texture discovers, marker completes, +/-1): P=1.000 R=0.983 F1=0.992
    block    (function anchors + texture)  : P=0.472 R=0.433 F1=0.452
```

The prologue orbit recovers function grain at F1 1.000 where a flat predictability threshold
reaches 0.324.

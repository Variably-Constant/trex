---
title: Shapes
linkTitle: Shapes
weight: 2
---

`` shape NAME = `A` `` gives a name to characters. TREX uses a shape while it divides the text, so a shape can have a form
that TREX would divide in another way. A [kind](../kinds/) is the better choice if it can describe the format.

A British postcode is an example. It has a space inside, and TREX divides its second part into a number and a word:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --text 'to SW1A 2AA'
[0..2] word "to"
[3..7] word "SW1A"
[8..9] number "2"
[9..11] word "AA"
$ trex tokens --shape 'postcode = `[A-Z]{1,2}\d[A-Z\d]? \d[A-Z]{2}`' --text 'to SW1A 2AA'
[0..2] word "to"
[3..11] postcode "SW1A 2AA"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{Precedence, ShapeSet, parser::parse_with_shapes, scan_with_shapes};

let mut names = ShapeSet::new();
names.declare(r"postcode = `[A-Z]{1,2}\d[A-Z\d]? \d[A-Z]{2}`", Precedence::Before).expect("a declaration");
let postcode = parse_with_shapes(r"\{postcode}", &names).expect("valid pattern");
let found = scan_with_shapes(&postcode, b"to SW1A 2AA", &names);
assert_eq!((found[0].start(), found[0].end()), (3, 11));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> names = trex.Library()
>>> names.shape("postcode", r"[A-Z]{1,2}\d[A-Z\d]? \d[A-Z]{2}")
>>> [(t.kind, t.text) for t in trex.tokens("to SW1A 2AA")]
[('word', 'to'), ('word', 'SW1A'), ('number', '2'), ('word', 'AA')]
>>> [(t.kind, t.text) for t in trex.tokens("to SW1A 2AA", lib=names)]
[('word', 'to'), ('postcode', 'SW1A 2AA')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Register-TrexAtom postcode -Shape '[A-Z]{1,2}\d[A-Z\d]? \d[A-Z]{2}'
PS> Get-TrexToken 'to SW1A 2AA' | Select-Object Kind, Text

Kind     Text
----     ----
word     to
postcode SW1A 2AA

PS> Unregister-TrexAtom postcode
```
{{< /tab >}}
{{< /tabs >}}

The text between backticks is a [regular expression](../../pattern-syntax/characters/). In PowerShell, a name stays until the end of
the session. `Unregister-TrexAtom` removes it.

## Rules

- A shape must have a longest possible length. `\d{1,8}` is correct, and `\d+` is an error.
- A shape matches whole words only. `` `C\d{5}` `` matches `C00042`, and finds nothing in `C0004217`.
- If two shapes match at the same place, TREX uses the longer match. If both have the same length, it uses the shape that
  is declared first.

## The start of a longer word

Some formats have no space or sign after them, such as a code before a check digit. The word `prefix` after the regular
expression allows a shape to be the start of a longer word:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --shape 'code = `C\d{5}`' --text 'C0004217'
[0..8] word "C0004217"
$ trex tokens --shape 'code = `C\d{5}` prefix' --text 'C0004217'
[0..6] code "C00042"
[6..8] number "17"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{Precedence, ShapeSet, parser::parse_with_shapes, scan_with_shapes};

let count = |declaration: &str| {
    let mut names = ShapeSet::new();
    names.declare(declaration, Precedence::Before).expect("a declaration");
    let code = parse_with_shapes(r"\{code}", &names).expect("valid pattern");
    scan_with_shapes(&code, b"C0004217", &names).len()
};
assert_eq!((count(r"code = `C\d{5}`"), count(r"code = `C\d{5}` prefix")), (0, 1));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> whole, start = trex.Library(), trex.Library()
>>> whole.shape("code", r"C\d{5}")
>>> start.shape("code", r"C\d{5}", prefix=True)
>>> [t.text for t in trex.tokens("C0004217", lib=whole)]
['C0004217']
>>> [t.text for t in trex.tokens("C0004217", lib=start)]
['C00042', '17']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Register-TrexAtom code -Shape 'C\d{5}' -Prefix
PS> (Get-TrexToken 'C0004217').Text -join ', '
C00042, 17

PS> Unregister-TrexAtom code
```
{{< /tab >}}
{{< /tabs >}}

## Before or after the kinds that TREX has

A shape comes before every kind of token that TREX has. It can then take a part of a date or an address. With
`shape-after`, the kinds that TREX has come first:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --shape 'year = `20\d{2}`' --text '2026-03-02'
[0..4] year "2026"
[4..5] punct "-"
[5..7] number "03"
[7..8] punct "-"
[8..10] number "02"
$ trex tokens --shape-after 'year = `20\d{2}`' --text '2026-03-02 or 2026'
[0..10] timestamp "2026-03-02"
[11..13] word "or"
[14..18] year "2026"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{Precedence, ShapeSet, parser::parse_with_shapes, scan_with_shapes};

let count = |precedence: Precedence| {
    let mut names = ShapeSet::new();
    names.declare(r"year = `20\d{2}`", precedence).expect("a declaration");
    let year = parse_with_shapes(r"\{year}", &names).expect("valid pattern");
    scan_with_shapes(&year, b"2026-03-02 or 2026", &names).len()
};
assert_eq!((count(Precedence::Before), count(Precedence::After)), (2, 1));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> before, after = trex.Library(), trex.Library()
>>> before.shape("year", r"20\d{2}")
>>> after.shape("year", r"20\d{2}", after=True)
>>> [t.kind for t in trex.tokens("2026-03-02 or 2026", lib=before)]
['year', 'punct', 'number', 'punct', 'number', 'word', 'year']
>>> [t.kind for t in trex.tokens("2026-03-02 or 2026", lib=after)]
['timestamp', 'word', 'year']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Register-TrexAtom year -Shape '20\d{2}' -After
PS> (Get-TrexToken '2026-03-02 or 2026').Kind -join ', '
timestamp, word, year

PS> Unregister-TrexAtom year
```
{{< /tab >}}
{{< /tabs >}}

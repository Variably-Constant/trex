---
title: Orbit axis
linkTitle: Orbit
weight: 40
---

The orbit axis finds texts that are the same value in different forms, such as `Café` and `CAFE`. You choose a rule for the
differences that do not count. All forms that are equal under this rule are one orbit.

Use it to find different spellings of one name in a table, or all forms of one address in a log:

```console
$ cat customers.csv
17,Café Müller,Berlin
18,CAFE MULLER,berlin
19,Lindt,Zürich
20,Cafe Müller,Zurich
```

`--collapse` prints a list of the orbits. The rule `fold` ignores accents and upper or lower case:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex orbit customers.csv --group fold --collapse
trex orbit --collapse (group fold): 15 raw forms -> 10 orbits (1.5x reduction)
    ","
    "17"
    "18"
    "19"
    "20"
    "berlin"  <-  ["Berlin", "berlin"]
    "cafe"  <-  ["CAFE", "Cafe", "Café"]
    "lindt"
    "muller"  <-  ["MULLER", "Müller"]
    "zurich"  <-  ["Zurich", "Zürich"]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::OrbitGroup;

let text = "17,Café Müller,Berlin
18,CAFE MULLER,berlin
19,Lindt,Zürich
20,Cafe Müller,Zurich
";
let orbits = trex::orbit::collapse(text.as_bytes(), OrbitGroup::Fold);
assert_eq!(orbits.len(), 10);
assert_eq!(orbits["cafe"], ["CAFE", "Cafe", "Café"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> report = trex.axes.orbit(path="customers.csv", group="fold")
>>> report.forms, report.orbits
(15, 10)
>>> [(orbit.orbit, orbit.forms) for orbit in report.classes if len(orbit.forms) > 1]
[('berlin', ['Berlin', 'berlin']), ('cafe', ['CAFE', 'Cafe', 'Café']), ('muller', ['MULLER', 'Müller']), ('zurich', ['Zurich', 'Zürich'])]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $report = Measure-TrexOrbit -Path ./customers.csv -Group fold
PS> $report.Classes | Where-Object { $_.Forms.Count -gt 1 } | Format-Table Orbit, Forms

Orbit  Forms
-----  -----
berlin {Berlin, berlin}
cafe   {CAFE, Cafe, Café}
muller {MULLER, Müller}
zurich {Zurich, Zürich}
```
{{< /tab >}}
{{< /tabs >}}

| In the report | Meaning |
|---|---|
| `15 raw forms` | The number of different tokens in the file. |
| `10 orbits` | The number of different values under the rule. |
| `1.5x reduction` | The first number divided by the second. |
| `"cafe"` | The form that TREX uses for the whole orbit. |
| `<-  ["CAFE", "Cafe", "Café"]` | The forms in the file. A line without this part has only one form. |

## Rules

| Rule | These texts are the same |
|---|---|
| `case` | `Error` and `ERROR`. |
| `fold` | `Café`, `CAFE` and the wide letters `ｃａｆｅ`. |
| `numeric` | `1000`, `1_000`, `1e3` and `0x3e8`. |
| `ip` | `2001:DB8::1` and `2001:db8:0:0:0:0:0:1`. |
| `url` | `HTTP://Example.com:80` and `http://example.com/`. |
| `time` | `2024-01-02T03:04:05Z` and `2024-01-02T04:04:05+01:00`. |
| `path` | `C:\a\b` and `C:/a/b`. |
| `notation` | `theta`, `\theta` and `θ`. |
| `shape` | `cat` and `dog`: a consonant, a vowel and a consonant. This is the default. |
| `e8` | `aei`, `bcd` and `123`: three characters of one kind each. |
| `identity` | Only texts with exactly the same characters. |
| `subnet/24`, `domain`, `day` | Values with one equal part, such as two addresses in one network. |

[One part of a value](../../pattern-syntax/comparisons/#one-part-of-a-value) lists the other rules of the last kind.

### Choose a rule

Use the rule that joins the spellings of one name, and nothing else. For this file, `case` is too narrow: `Café` and `Cafe` are
two orbits. `shape` is too wide: `Berlin` and `MULLER` are one orbit:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex orbit customers.csv --group case --collapse
trex orbit --collapse (group case): 15 raw forms -> 13 orbits (1.1538461x reduction)
    ","
    "17"
    "18"
    "19"
    "20"
    "berlin"  <-  ["Berlin", "berlin"]
    "cafe"  <-  ["CAFE", "Cafe"]
    "café"
    "lindt"
    "muller"
    "müller"
    "zurich"
    "zürich"
$ trex orbit customers.csv --group shape --collapse
trex orbit --collapse (group shape): 15 raw forms -> 9 orbits (1.6666666x reduction)
    "."
    "C..CCVC"
    "C..CVCC"
    "CVC.."
    "CVCCC"
    "CVCCVC"  <-  ["Berlin", "MULLER", "berlin"]
    "CVCV"  <-  ["CAFE", "Cafe"]
    "CVCVCC"
    "DD"  <-  ["17", "18", "19", "20"]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{CaseFold, OrbitGroup, same_orbit};

let same = |a: &str, b: &str, rule: OrbitGroup| same_orbit(a.as_bytes(), b.as_bytes(), rule);
assert!(!same("Café", "Cafe", OrbitGroup::Case(CaseFold::Simple)));
assert!(same("Café", "Cafe", OrbitGroup::Fold));
assert!(same("Berlin", "MULLER", OrbitGroup::Shape));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for rule in ["case", "shape"]:
...     joined = [orbit.forms for orbit in trex.axes.orbit(path="customers.csv", group=rule).classes if len(orbit.forms) > 1]
...     print(rule, joined)
case [['Berlin', 'berlin'], ['CAFE', 'Cafe']]
shape [['Berlin', 'MULLER', 'berlin'], ['CAFE', 'Cafe'], ['17', '18', '19', '20']]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexOrbit -Path ./customers.csv -Group case).Classes | Where-Object { $_.Forms.Count -gt 1 } | Format-Table Orbit, Forms

Orbit  Forms
-----  -----
berlin {Berlin, berlin}
cafe   {CAFE, Cafe}

PS> (Measure-TrexOrbit -Path ./customers.csv -Group shape).Classes | Where-Object { $_.Forms.Count -gt 1 } | Format-Table Orbit, Forms

Orbit  Forms
-----  -----
CVCCVC {Berlin, MULLER, berlin}
CVCV   {CAFE, Cafe}
DD     {17, 18, 19, 20}
```
{{< /tab >}}
{{< /tabs >}}

The rule `shape` writes `C` for a consonant, `V` for a vowel, `D` for a digit and a point for each other byte. The letter `ü`
has two bytes, so `Müller` is `C..CCVC`.

### Upper and lower case

`case` has four variants. They are different only for letters outside English:

| Rule | Letters that are the same |
|---|---|
| `case/ascii` | Only `A` to `Z` and `a` to `z`. |
| `case` | All forms of one letter, such as `Σ`, `σ` and `ς`. |
| `case/full` | Also a letter and its spelling with two letters, such as `ß` and `ss`. |
| `case/lower` | Texts that are equal after a change to lower case. |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex orbit --collapse --group case --text 'Straße STRASSE strasse'
trex orbit --collapse (group case): 3 raw forms -> 2 orbits (1.5x reduction)
    "strasse"  <-  ["STRASSE", "strasse"]
    "straße"
$ trex orbit --collapse --group case/full --text 'Straße STRASSE strasse'
trex orbit --collapse (group case/full): 3 raw forms -> 1 orbits (3x reduction)
    "strasse"  <-  ["STRASSE", "Straße", "strasse"]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{CaseFold, OrbitGroup, same_orbit};

let same = |a: &str, b: &str, fold: CaseFold| same_orbit(a.as_bytes(), b.as_bytes(), OrbitGroup::Case(fold));
assert!(!same("Straße", "STRASSE", CaseFold::Simple));
assert!(same("Straße", "STRASSE", CaseFold::Full));
assert!(!same("ΣΑΣ", "σας", CaseFold::Ascii));
assert!(same("ΣΑΣ", "σας", CaseFold::Lower));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [orbit.forms for orbit in trex.axes.orbit("Straße STRASSE strasse", group="case").classes]
[['STRASSE', 'strasse'], ['Straße']]
>>> [orbit.forms for orbit in trex.axes.orbit("Straße STRASSE strasse", group="case/full").classes]
[['STRASSE', 'Straße', 'strasse']]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexOrbit 'Straße STRASSE strasse' -Group case).Classes | Format-Table Orbit, Forms

Orbit   Forms
-----   -----
strasse {STRASSE, strasse}
straße  {Straße}

PS> (Measure-TrexOrbit 'Straße STRASSE strasse' -Group case/full).Classes | Format-Table Orbit, Forms

Orbit   Forms
-----   -----
strasse {STRASSE, Straße, strasse}
```
{{< /tab >}}
{{< /tabs >}}

## Find all forms of one text

`--same-as` prints each place where a form of the text occurs:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex orbit customers.csv --group fold --same-as zurich
trex orbit --same-as "zurich" (group fold): 2 spans in the same orbit
    [    55..62    ] "Zürich"
    [    79..85    ] "Zurich"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::OrbitGroup;

let text = "17,Café Müller,Berlin
18,CAFE MULLER,berlin
19,Lindt,Zürich
20,Cafe Müller,Zurich
";
let found = trex::orbit::matches(text.as_bytes(), b"zurich", OrbitGroup::Fold);
let forms: Vec<&str> = found.iter().map(|token| token.raw.as_str()).collect();
assert_eq!(forms, ["Zürich", "Zurich"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.orbit(path="customers.csv", group="fold", same_as="zurich")
>>> [(token.offset, token.text) for token in report.matches]
[(53, 'Zürich'), (75, 'Zurich')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexOrbit -Path ./customers.csv -Group fold -SameAs zurich).Matches | Format-Table Offset, Text

Offset Text
------ ----
    53 Zürich
    75 Zurich
```
{{< /tab >}}
{{< /tabs >}}

The numbers are positions in the file. The command line and Rust count bytes, and Python and PowerShell count characters.

## Conditions in a pattern

`(?orbit:RULE ...)` uses the rule for each quoted word in the parentheses. The default command prints the lines:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '(?orbit:fold "cafe" "muller")' customers.csv
17,Café Müller,Berlin
18,CAFE MULLER,berlin
20,Cafe Müller,Zurich
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "17,Café Müller,Berlin
18,CAFE MULLER,berlin
19,Lindt,Zürich
20,Cafe Müller,Zurich
";
let name = trex::parse(r#"(?orbit:fold "cafe" "muller")"#).expect("valid pattern");
let found: Vec<&str> = trex::scan(&name, text.as_bytes()).iter().map(|span| &text[span.range()]).collect();
assert_eq!(found, ["Café Müller", "CAFE MULLER", "Cafe Müller"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern('(?orbit:fold "cafe" "muller")').grep(path="customers.csv"):
...     print(line.text)
17,Café Müller,Berlin
18,CAFE MULLER,berlin
20,Cafe Müller,Zurich
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./customers.csv | Where-Object { Test-TrexMatch '(?orbit:fold "cafe" "muller")' $_ }
17,Café Müller,Berlin
18,CAFE MULLER,berlin
20,Cafe Müller,Zurich
```
{{< /tab >}}
{{< /tabs >}}

A rule between `=` and a saved name compares two places in the text. This search finds a customer whose new name is only another
spelling of the old one:

```console
$ cat renames.log
renamed Cafe to Café
renamed Lindt to Lind
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '"renamed" \W:old "to" =fold old' renames.log
renamed Cafe to Café
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let same = trex::parse(r#""renamed" \W:old "to" =fold old"#).expect("valid pattern");
assert!(trex::is_match(&same, "renamed Cafe to Café".as_bytes()));
assert!(!trex::is_match(&same, b"renamed Lindt to Lind"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r'"renamed" \W:old "to" =fold old').grep(path="renames.log"):
...     print(line.text)
renamed Cafe to Café
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./renames.log | Where-Object { Test-TrexMatch '"renamed" \W:old "to" =fold old' $_ }
renamed Cafe to Café
```
{{< /tab >}}
{{< /tabs >}}

| Condition | Matches |
|---|---|
| `(?orbit:fold "cafe")` | Each form of the quoted text. |
| `=fold old` | A form of the text that was saved as `old`. |

[Equal in another form](../../pattern-syntax/comparisons/) has more examples of both.

## Records with their fields in another order

The first two lines of this file have the same fields in a different order:

```console
$ cat routes.conf
host=a.example, port=80
port=80, host=a.example

host=b.example, port=443
```

`--fields` divides each line into its fields and counts the lines that are different:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex orbit routes.conf --fields --group identity
trex orbit --fields (group identity): 3 records, 3 with two fields or more
    distinct as written: 3
    distinct by their fields in order: 3
    distinct by their fields in any order: 2
    the same as another except for the order of their fields: 1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::OrbitGroup;

let text = b"host=a.example, port=80
port=80, host=a.example

host=b.example, port=443
";
let records = trex::record_orbit::read_lines(text, OrbitGroup::Identity);
assert_eq!((records.distinct_written(), records.distinct_in_any_order()), (3, 2));
assert_eq!(records.order_only(), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> records = trex.axes.orbit(path="routes.conf", group="identity", fields=True).fields
>>> records.records, records.distinct_written, records.distinct_any_order, records.order_only
(3, 3, 2, 1)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexOrbit -Path ./routes.conf -Group identity -Fields).Fields | Format-List

Records          : 3
MultiField       : 3
DistinctWritten  : 3
DistinctInOrder  : 3
DistinctAnyOrder : 2
OrderOnly        : 1
```
{{< /tab >}}
{{< /tabs >}}

The last line of the report shows one record that repeats another one in a different order. An empty line is not a record.

TREX separates the fields at the sign that occurs most often outside brackets: a comma, a semicolon, `|`, `&` or a tab. A line
without these signs is separated at its spaces. In a JSON object, the fields are the members of the object.

The rule applies to each field. With `--group case`, `Host=a.example` and `host=a.example` are the same field.

### Count the records of each part

`--grain super --layer paragraph` counts the records of each paragraph:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex orbit routes.conf --fields --group identity --grain super --layer paragraph
trex orbit --fields (group identity, super grain, paragraph layer): 3 records, 3 with two fields or more, 2 supertokens
    distinct as written: 3
    distinct by their fields in order: 3
    distinct by their fields in any order: 2
    the same as another except for the order of their fields: 1
  each supertoken over its tile (records whose line starts in it: with two fields or more, distinct as written, by fields in order and in any order), every 1 of 2:
    @     0  host=a.example records=2   two+=2   written=2   in order=2   any order=1
    @    49  host=b.example records=1   two+=1   written=1   in order=1   any order=1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::OrbitGroup;
use trex::records::RecordUnit;

let text = b"host=a.example, port=80
port=80, host=a.example

host=b.example, port=443
";
let paragraphs = RecordUnit::Paragraph.records(text).expect("the paragraphs");
let counts: Vec<_> = paragraphs
    .iter()
    .map(|&(start, end)| trex::record_orbit::read_lines(&text[start..end], OrbitGroup::Identity))
    .map(|records| (records.records, records.distinct_in_any_order()))
    .collect();
assert_eq!(counts, [(2, 1), (1, 1)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.orbit(path="routes.conf", group="identity", fields=True, grain="super", layer="paragraph")
>>> [(unit.records, unit.distinct_any_order) for unit in report.supertokens]
[(2, 1), (1, 1)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $report = Measure-TrexOrbit -Path ./routes.conf -Group identity -Fields -Grain Super -Layer Paragraph
PS> $report.Supertokens | Format-Table Offset, Records, DistinctWritten, DistinctAnyOrder

Offset Records DistinctWritten DistinctAnyOrder
------ ------- --------------- ----------------
     0       2               2                1
    49       1               1                1
```
{{< /tab >}}
{{< /tabs >}}

The first paragraph has two records that are the same, and the second one has one record.
[The units of `--grain super`](../../cli/axis-commands/#the-units-of---grain-super) lists the other units, and explains
`every 1 of 2`.

## Split a text by the kind of character

`--boundary` starts a new part where letters, digits and signs follow each other. This is a part number:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex orbit --boundary --text 'AB1234-xy'
trex orbit --boundary: 3 symbol-kind transitions
    [     0..2     ] "AB"
    [     2..6     ] "1234"
    [     6..7     ] "-"
    [     7..9     ] "xy"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
assert_eq!(trex::orbit::shape_boundaries(b"AB1234-xy"), [2, 6, 7]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [part.text for part in trex.axes.orbit("AB1234-xy", detail=True).segments]
['AB', '1234', '-', 'xy']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexOrbit 'AB1234-xy' -Detail).Segments | Format-Table Offset, Length, Text

Offset Length Text
------ ------ ----
     0      2 AB
     2      4 1234
     6      1 -
     7      2 xy
```
{{< /tab >}}
{{< /tabs >}}

## Options

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--group RULE` | `group=` | `-Group` | The rule. The default is `shape`. |
| `--collapse` | `classes` | `Classes` | The orbits. Python and PowerShell always return them. |
| `--same-as TEXT` | `same_as=` | `-SameAs` | The places with a form of this text. |
| `--fields` | `fields=True` | `-Fields` | Compares the lines by their fields. |
| `--boundary` | `detail=True` | `-Detail` | Splits the text by the kind of character. |
| No option | `detail=True` | `-Detail` | Each token and the form of its orbit. |

[Axis commands](../../cli/axis-commands/) has the options that most axes have. `--grain super` needs `--fields`.

## Fields of the report

The names in PowerShell are the same in Pascal case, such as `Classes`:

| Field | Contents |
|---|---|
| `tokens`, `forms`, `orbits` | The number of tokens, of different tokens, and of orbits. |
| `classes` | One item for each orbit: `orbit` and `forms`. |
| `matches`, `frames` | One item for each token: `offset`, `length`, `text` and `orbit`. |
| `segments` | The parts by the kind of character: `offset`, `length` and `text`. |
| `fields` | The counts of the records. |
| `supertokens` | One item for each unit: `offset`, `text` and the counts of its records. |

The counts of records are `records`, `multi_field` for records with two fields or more, `distinct_written`,
`distinct_in_order` and `distinct_any_order`. `fields` also has `order_only`.

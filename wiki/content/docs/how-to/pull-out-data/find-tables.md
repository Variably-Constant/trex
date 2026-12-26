---
title: Find tables
linkTitle: Find tables
weight: 4
aliases:
  - /docs/how-to/find-tables/
---

An old program exported a folder of files, and their names do not describe what is in them. This guide
finds the files that are tables, and then takes the rows and columns that you need.

## The files

```console
$ cat export/A1.txt
4711|2026-03-02|EUR|125.00|paid
4712|2026-03-02|USD|80.50|open
4713|2026-03-03|EUR|19.99|paid
4714|2026-03-03|GBP|240.00|paid
4715|2026-03-04|EUR|61.25|open
4716|2026-03-05|EUR|310.00|paid
$ cat export/A2.txt
Dear team,

the new cooling unit arrived on Monday. We placed it in the cellar next to the old one,
and both ran together for a week. The old unit is slower but it uses less power.

Best regards,
Ann
$ cat export/A3.txt
cellar   07:00  11.4  62%
cellar   08:00  11.6  61%
attic    07:00  19.2  40%
attic    08:00  19.9  39%
garage   07:00   8.1  71%
garage   08:00   8.3  70%
$ cat export/A4.txt
#!/bin/sh
for f in /var/spool/meter/*.txt; do
  cp "$f" /srv/export/ || exit 1
done
$ cat export/A5.txt
1001;blue mug;12.50
1002;tray;18.25
1003;big red tea pot;34.00
1004;glass jar;7.80
1005;cup;5.40
```

`A1` has a bar between the columns. `A3` has only spaces, and the number of spaces changes.

## See what each file is

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --files --texture export/
export/A1.txt: table, period 9
export/A2.txt: prose
export/A3.txt: table, period 4
export/A4.txt: code
export/A5.txt: code
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let orders = b"4711|2026-03-02|EUR|125.00|paid
4712|2026-03-02|USD|80.50|open
4713|2026-03-03|EUR|19.99|paid
4714|2026-03-03|GBP|240.00|paid
4715|2026-03-04|EUR|61.25|open
4716|2026-03-05|EUR|310.00|paid
";
let script = b"#!/bin/sh\nfor f in /var/spool/meter/*.txt; do\n  cp \"$f\" /srv/export/ || exit 1\ndone\n";
assert!(trex::shape::dominant_kind(orders).is_some_and(|kind| kind.named("table")));
assert!(!trex::shape::dominant_kind(script).is_some_and(|kind| kind.named("table")));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import pathlib, trex
>>> for path in trex.files("export/"):
...     print(pathlib.PurePath(path).name, *trex.texture(path=path))
A1.txt table 9
A2.txt prose 0
A3.txt table 4
A4.txt code 0
A5.txt code 0
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexFile ./export -Classify | Select-Object @{ n = 'File'; e = { Split-Path -Leaf $_.Path } }, Texture, Period

File   Texture Period
----   ------- ------
A1.txt   Table      9
A2.txt   Prose      0
A3.txt   Table      4
A4.txt    Code      0
A5.txt    Code      0
```
{{< /tab >}}
{{< /tabs >}}

`A1` and `A3` are tables. `A5` is a table too, but it is not in this list as one.
[Tables with several words in a column](#tables-with-several-words-in-a-column) shows how to find it.

## How TREX recognizes a table

TREX compares the kinds of the tokens. In a table, the same kinds come back in every row. These are the
tokens of one row of `A3`:

| Token | Kind |
|---|---|
| `cellar` | Word |
| `07:00` | Time |
| `11.4` | Number |
| `62%` | Percentage |

After these four tokens, the next row starts with a word again. This number of tokens is the period, so
`A3` has a period of 4. `A1` has a period of 9, because each row has five values and four bars. The width
of the columns makes no difference.

Three rows are enough for most tables.

## Search only the tables

`--texture table` skips every file that is not a table. This search finds the amounts over 200:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W "|" \N{>200}' export/ --texture table
export/A1.txt:4:17: "GBP|240.00"
export/A1.txt:6:17: "EUR|310.00"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let orders = "4711|2026-03-02|EUR|125.00|paid
4712|2026-03-02|USD|80.50|open
4713|2026-03-03|EUR|19.99|paid
4714|2026-03-03|GBP|240.00|paid
4715|2026-03-04|EUR|61.25|open
4716|2026-03-05|EUR|310.00|paid
";
let letter = "Dear team,

the new cooling unit arrived on Monday. We placed it in the cellar next to the old one,
and both ran together for a week. The old unit is slower but it uses less power.

Best regards,
Ann
";
let large = trex::parse(r#"\W "|" \N{>200}"#).expect("valid pattern");
let mut found = Vec::new();
for text in [orders, letter] {
    if trex::shape::dominant_kind(text.as_bytes()).is_some_and(|kind| kind.named("table")) {
        found.extend(trex::scan(&large, text.as_bytes()).iter().map(|s| &text[s.range()]));
    }
}
assert_eq!(found, ["GBP|240.00", "EUR|310.00"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> large = trex.Pattern(r'\W "|" \N{>200}')
>>> for path in trex.files("export/", texture=["table"]):
...     print(pathlib.PurePath(path).name, [m.text for m in large.scan(trex.read(path))])
A1.txt ['GBP|240.00', 'EUR|310.00']
A3.txt []
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\W "|" \N{>200}' -Path ./export -Texture Table | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         4 GBP|240.00
         6 EUR|310.00
```
{{< /tab >}}
{{< /tabs >}}

`--texture` takes these kinds. `!` before a kind, such as `'!prose'`, skips the files of that kind:

| Kind | The file is mostly |
|---|---|
| `table` | Rows with the same kinds of token. |
| `prose` | Sentences. |
| `code` | Program code or settings. |
| `numeric` | Numbers without rows. |
| `blob` | Encoded or random data, such as a key. |
| `mixed` | None of these. |

## Take the columns that you need

Write one row as a pattern, and save each column under a name:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '^ \N:order "|" \T:day "|" \W "|" \N{>200}:amount' export/A1.txt --fields
record  lines  order  day         amount
1       4      4714   2026-03-03  240.00
2       6      4716   2026-03-05  310.00
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let orders = b"4711|2026-03-02|EUR|125.00|paid
4712|2026-03-02|USD|80.50|open
4713|2026-03-03|EUR|19.99|paid
4714|2026-03-03|GBP|240.00|paid
4715|2026-03-04|EUR|61.25|open
4716|2026-03-05|EUR|310.00|paid
";
let row = trex::parse(r#"^ \N:order "|" \T:day "|" \W "|" \N{>200}:amount"#).expect("valid pattern");
let found: Vec<&[u8]> = trex::captures(&row, orders, &trex::scan(&row, orders))
    .iter()
    .map(|m| m.group("order", orders).expect("an order number"))
    .collect();
assert_eq!(found, [b"4714", b"4716"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> row = trex.Pattern(r'^ \N:order "|" \T:day "|" \W "|" \N{>200}:amount')
>>> for m in row.scan(open("export/A1.txt").read()):
...     print(m["order"], m["day"], m["amount"])
4714 2026-03-03 240.00
4716 2026-03-05 310.00
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./export/A1.txt | ConvertFrom-TrexText '^ \N:order "|" \T:day "|" \W "|" \N{>200}:amount'

order day        amount
----- ---        ------
4714  2026-03-03 240.00
4716  2026-03-05 310.00
```
{{< /tab >}}
{{< /tabs >}}

## A second example: a table with only spaces

The rows of `A3` have no separator, so the pattern lists only the values. This one finds the rooms with a
humidity over 65%:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '^ \W:room \T:time \N:temperature \%{>65}:humidity' export/A3.txt --fields
record  lines  room    time   temperature  humidity
1       5      garage  07:00  8.1          71%
2       6      garage  08:00  8.3          70%
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let readings = "cellar   07:00  11.4  62%
cellar   08:00  11.6  61%
attic    07:00  19.2  40%
attic    08:00  19.9  39%
garage   07:00   8.1  71%
garage   08:00   8.3  70%
";
let bytes = readings.as_bytes();
let row = trex::parse(r"^ \W:room \T:time \N:temperature \%{>65}:humidity").expect("valid pattern");
let report = trex::Template::parse_report("${room} ${time} ${humidity}", &row.capture_names()).expect("valid template");
let found = trex::captures(&row, bytes, &trex::scan(&row, bytes));
let rows: Vec<String> = found.iter().map(|m| report.render(m, bytes)).collect();
assert_eq!(rows, ["garage 07:00 71%", "garage 08:00 70%"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> row = trex.Pattern(r"^ \W:room \T:time \N:temperature \%{>65}:humidity")
>>> for m in row.scan(open("export/A3.txt").read()):
...     print(m["room"], m["time"], m["temperature"], m["humidity"])
garage 07:00 8.1 71%
garage 08:00 8.3 70%
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./export/A3.txt | ConvertFrom-TrexText '^ \W:room \T:time \N:temperature \%{>65}:humidity'

room   time  temperature humidity
----   ----  ----------- --------
garage 07:00 8.1         71%
garage 08:00 8.3         70%
```
{{< /tab >}}
{{< /tabs >}}

## Tables with several words in a column

In `A5`, one name has one word and another name has four. The rows have a different number of tokens, so
the kinds do not come back in a fixed period. The detection of file types finds such a table by its separator:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect export/A5.txt
[0..97] text/csv (read) separator=semicolon columns=3 records=5 header=false: 3 fields on 5 of 5 records, split at ';', 3 of 3 columns hold one kind of value, the first row reads as data like the rows below it in 2 of 3 columns and as names in 0, data outweighing names 4 to 0; lens csv
[0..97] text/text (structure) encoding=utf-8 lines=5 line_ending=lf texture=math entropy=4.42; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::detect::{Strength, detect};

let list = b"1001;blue mug;12.50
1002;tray;18.25
1003;big red tea pot;34.00
1004;glass jar;7.80
1005;cup;5.40
";
let found = detect(list);
let first = &found.types[0];
assert_eq!((first.name, first.strength), ("csv", Strength::Read));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> table = trex.detect(path="export/A5.txt").types[0]
>>> table.name, table.fields["separator"], table.fields["columns"]
('csv', 'semicolon', 3)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexDetection -Path ./export/A5.txt).Types[0] | Select-Object Category, Name, Strength

Category Name Strength
-------- ---- --------
text     csv  read
```
{{< /tab >}}
{{< /tabs >}}

The result describes a table with three columns, separated by semicolons. In the pattern, `.*?`
matches the words of the name:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '^ \N:id ";" (.*?):name ";" \N{>10}:price' export/A5.txt --fields
record  lines  id    name             price
1       1      1001  blue mug         12.50
2       2      1002  tray             18.25
3       3      1003  big red tea pot  34.00
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let list = "1001;blue mug;12.50
1002;tray;18.25
1003;big red tea pot;34.00
1004;glass jar;7.80
1005;cup;5.40
";
let bytes = list.as_bytes();
let row = trex::parse(r#"^ \N:id ";" (.*?):name ";" \N{>10}:price"#).expect("valid pattern");
let report = trex::Template::parse_report("${name}: ${price}", &row.capture_names()).expect("valid template");
let found = trex::captures(&row, bytes, &trex::scan(&row, bytes));
let rows: Vec<String> = found.iter().map(|m| report.render(m, bytes)).collect();
assert_eq!(rows, ["blue mug: 12.50", "tray: 18.25", "big red tea pot: 34.00"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> row = trex.Pattern(r'^ \N:id ";" (.*?):name ";" \N{>10}:price')
>>> for m in row.scan(open("export/A5.txt").read()):
...     print(m["id"], m["name"], m["price"])
1001 blue mug 12.50
1002 tray 18.25
1003 big red tea pot 34.00
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./export/A5.txt | ConvertFrom-TrexText '^ \N:id ";" (.*?):name ";" \N{>10}:price'

id   name            price
--   ----            -----
1001 blue mug        12.50
1002 tray            18.25
1003 big red tea pot 34.00
```
{{< /tab >}}
{{< /tabs >}}

| Way | What it finds |
|---|---|
| `--texture table` | Rows with the same kinds of token, with or without a separator. |
| `trex detect` | Rows separated by a comma, a semicolon, a tab or a bar, with any text in the cells. |

## Common mistakes

### A small table is not found

With one or two rows, TREX cannot be sure that the kinds repeat. Use a pattern for the row in place of
`--texture`.

### A table inside a longer text is not found

`--texture` describes a whole file. A letter with a table in it is mostly prose. The guide on
[code or data inside text](../../find-what-looks-wrong/find-code-inside-text/) finds the part that is a
table.

## Next steps

- [Filter by value](../filter-by-value/) shows more conditions such as `{>200}`.
- [Search structured data](../../identify-and-read-other-files/search-structured-data/) uses the column names of a CSV file.
- [Shape](../../../reference/axes/shape/) in the reference explains how TREX finds a period.

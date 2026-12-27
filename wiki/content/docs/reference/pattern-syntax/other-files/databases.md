---
title: Databases
linkTitle: Databases
weight: 5
---

TREX reads an SQLite file as tables with rows and cells. Each table has its own path, such as `shop.db/orders`. A search
such as `trex refunded shop.db` finds text in the rows. The patterns on this page also use the names of the columns. This
example lists the status of every order in the example file `shop.db`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --files shop.db
shop.db/sqlite_schema
shop.db/customers
shop.db/orders
$ trex tokens shop.db/orders | head -7
[106..108] rowid 4410 row=4410
[109..112] integer 4410 row=4410 column=id
[112..113] integer 1 row=4410 column=customer
[113..122] real "59.9" row=4410 column=total
[122..123] text "paid" row=4410 column=status
[123..127] word "paid" row=4410 column=status
[127..128] null null row=4410 column=note
$ trex tokens shop.db/orders | trex 'text .*column=status'
[122..123] text "paid" row=4410 column=status
[140..141] text "refunded" row=4411 column=status
[186..187] text "paid" row=4412 column=status
[221..222] text "open" row=4413 column=status
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::files::{Contents, Source, WalkOptions, collect};
use trex::lens::{parse, read_member};

let path = "tests/documented/shop.db/orders".to_string();
let stored = WalkOptions { contents: Contents::Stored, ..WalkOptions::default() };
let (files, _) = collect(&[path], &stored);
let Source::Member { bytes, fields, .. } = &files[0] else { panic!("a table") };
let lens = parse("detect").expect("a lens");
let table = read_member(bytes, &lens, &trex::ShapeSet::new(), fields).expect("rows");
let count = |pattern: &str| {
    let pattern = trex::parse(pattern).expect("a pattern");
    scan_reading(&pattern, &table).expect("a pattern for a table").len()
};
assert_eq!(count(r"\{cell}{column=status}"), 4);
assert_eq!(count(r"\{cell}{column=status,text=paid}"), 2);
assert_eq!(count(r"\{cell}{column=total,value>100}"), 2);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> database = "shop.db"
>>> cells = trex.tokens(path=database + "/orders")
>>> [(t.row, t.value) for t in cells if t.column == "status" and t.kind == "text"]
[('4410', 'paid'), ('4411', 'refunded'), ('4412', 'paid'), ('4413', 'open')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $database = './shop.db'
PS> $cells = Get-TrexToken -Path "$database/orders"
PS> $cells | Where-Object { $_.Column -eq 'status' -and $_.Kind -eq 'text' } | Select-Object Row, Value

Row  Value
---  -----
4410 paid
4411 refunded
4412 paid
4413 open
```
{{< /tab >}}
{{< /tabs >}}

A cell with a text gives a `text` token for the whole text, and then a token for each word in it. The patterns below run
in Rust. For the other tools, see [Which tools use these patterns](../#which-tools-use-these-patterns).

## The rows as text

The default command, `trex scan`, Python and PowerShell search the rows of a table as text. Each row is a line:

| In the table | In the text |
|---|---|
| Two cells of a row | A tab is between them. |
| A tab or a line end inside a cell | `\t` or `\n` |
| An empty cell | Nothing. |
| Binary data | Its length and its first bytes, such as `40 bytes 0001020304050607..`. |

Positions and line numbers count in this text, and not in the file. The deleted rows are a part of their own, such as
`app.db/users/deleted`.

## Cells

| Pattern | What it matches | In this table |
|---|---|---|
| `\{cell}{column=status}` | Every cell of a column. | Four cells. |
| `\{cell}{column=status,text=refunded}` | A cell with this text. | The order 4411. |
| `\{cell}{column=note,text:*invoice*}` | A cell with a free part in its text. | The order 4412. |
| `\{cell}{column=total,value>100}` | A cell with a number above 100. | The orders 4411 and 4413. |
| `\{cell}{column=note,type=null}` | An empty cell. | The order 4410. |
| `\{cell}{rowid=4411}` | Every cell of a row. | Five cells. |

| Condition | What it compares |
|---|---|
| `column` | The name of the column. |
| `text`, `value` | The text, or the number. |
| `type` | The kind of the stored value: `null`, `integer`, `real`, `text` or `blob`. |
| `declared` | The type that the table gives the column, such as `TEXT`. |
| `len`, `bytes` | The length of the value. |
| `rowid` | The number of the row. |

SQLite stores a number without decimals as an integer, also in a column for decimal numbers. The total `120.0` has the
type `integer`. The condition `value` compares both types.

## Rows

| Pattern | What it matches | In this table |
|---|---|---|
| `\{row}{rowid=4411}` | A whole row. | One row. |
| `\{row}{cells=5}` | A row with five cells. | All four rows. |
| `\{rowid} \{cell}{column=id} \{cell}{column=customer}` | The start of a row, in three steps. | All four rows. |

## Values in any column

| Pattern | What it matches | In this table |
|---|---|---|
| `\{rowid}{>4411}` | The number of a row. | Two rows. |
| `\{integer}{>100}` | A whole number. | The four `id` cells, and the totals 120 and 940. |
| `\{real}{<60}` | A number with decimals. | The totals 59.9 and 18.5. |
| `\{text}{:*transit*}` | A text. | `damaged in transit` |
| `"transit"` | A word inside a text. | `transit` |
| `\{null}` | An empty cell. | One cell. |
| `\{blob}{len>1000}` | Binary data, such as a picture. | None. |

## Deleted rows and pages

SQLite often leaves a deleted row in the file until other data uses its place:

| Pattern | What it matches |
|---|---|
| `\{deleted}` | A deleted row that is still in the file. |
| `\{orphan}` | An entry of an index whose row is missing. |
| `\{page}{free>2000}` | The rows of one page of the file that has more than 2,000 free bytes. |
| `\{page}{deleted=1}` | The deleted rows of one page. |

SQLite overwrites the first four bytes of a deleted row, which have its number and, in a short row, the type of its first
value. TREX finds the row if all other bytes are still there, and works out the rest from the columns of the table:

- The number of the row is 0 where it is overwritten, and an `INTEGER PRIMARY KEY` column is then empty.
- A first value of 0, 1 or an empty text is shown as empty where its type is overwritten.
- An earlier version of a changed row counts as a deleted row.
- A row that a newer row has partly overwritten is not listed.
- A row without its number is not listed where another page has a row with the same values, because SQLite also leaves
  copies when it moves rows.
- A table with one text column can give a text with a missing end.
- A `WITHOUT ROWID` table has no deleted rows.

A deleted row has the conditions of a row, such as `rowid`.

## Paths in a database

| Path | What it has |
|---|---|
| `shop.db/orders` | The rows of a table. |
| `shop.db/sqlite_schema` | The commands that created the tables. |
| `app.db/idx_users_email` | The entries of an index with this name, in the order of the index. |
| `app.db/sqlite_free` | The deleted rows that fit more than one table. |
| `app.db/users/deleted` | In a search of the rows as text: the deleted rows of the table. |
| `app.db/users/orphans` | In a search of the rows as text: the rows that only an index still has. |

In an index, `\{key}{entries>1}` matches the entries with the same value. In a table,
`\{row}{rank.idx_users_email<10}` matches the rows that are first in the index.

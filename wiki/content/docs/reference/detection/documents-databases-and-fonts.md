---
title: Documents, databases and fonts
linkTitle: Documents, databases and fonts
weight: 7
---

These types have the category `document`, `database` or `font`. `shop.db` is an SQLite database:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect --no-open shop.db
[0..3072] database/sqlite (confirmed) page_size=1024 pages=3 encoding=utf-8 journal=rollback version=3.45.0: signature at 0, page size at 16
[0..3072] database/db (signature) puid=fmt/729 name="SQLite Database File Format" version=3 mime=application/x-sqlite3: PRONOM signature 1053 at 0, anchored at the start
[0..3072] data/data (structure) texture=data entropy=1.56 period=2 period_strength=0.87; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let bytes = std::fs::read("tests/documented/shop.db").expect("the file is read");
let found = trex::detect::detect(&bytes);
let database = &found.types[0];
let fields: Vec<String> = database.fields.iter().map(|field| field.shown()).collect();
assert_eq!(database.name, "sqlite");
assert_eq!(fields[..3], ["page_size=1024", "pages=3", "encoding=utf-8"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> database = trex.detect(path="shop.db").types[0]
>>> database.name, database.fields["pages"], database.fields["encoding"]
('sqlite', 3, 'utf-8')
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $database = (Get-TrexDetection -Path ./shop.db -NoOpen).Types[0]
PS> $database.Name, $database.Fields['pages'], $database.Fields['encoding']
sqlite
3
utf-8
```
{{< /tab >}}
{{< /tabs >}}

## Documents

| Type | What it is | What TREX checks |
|---|---|---|
| `pdf` | A PDF document. | `%PDF-`, and a version after it. |

| Field | Meaning |
|---|---|
| `version` | The PDF version. |
| `linearized` | Whether a browser can show the first page before it has the whole file. |
| `encrypted` | Whether the document is encrypted. |

Files of Word, Excel, PowerPoint and OpenDocument are archives. TREX recognizes them from the files inside, and names
them `docx`, `xlsx`, `odt` and so on. [Other formats](../other-formats/) has an example.

## Databases

| Type | What it is | What TREX checks |
|---|---|---|
| `sqlite` | An SQLite database. | `SQLite format 3`, and a correct page size. |
| `rows` | The rows of one table, as TREX reads them. | The header that TREX writes. |

| Field of `sqlite` | Meaning |
|---|---|
| `page_size`, `pages` | The size and the number of pages. |
| `encoding` | The encoding of the texts. |
| `journal` | `rollback` or `wal`. |
| `version` | The version of SQLite that wrote the file last. |

Without `--no-open`, TREX also lists each table. The fields of a table are:

| Field of `rows` | Meaning |
|---|---|
| `table` | The name of the table. |
| `columns`, `declared` | The names of the columns, and their declared types. |
| `rows`, `deleted`, `orphans` | The number of rows, of deleted rows that are still in the file, and of index entries without a row. |
| `indexes` | The names of the indexes of this table. |
| `without_rowid` | Whether the table is a `WITHOUT ROWID` table. |
| `rootpage`, `tree_pages`, `depth` | The place and the size of the table in the file. |
| `freelist` | The number of unused pages in the database. |

An index has the fields `index`, `table`, `columns`, `entries`, `unique` and `partial`.

## Fonts

| Type | What it is | What TREX checks |
|---|---|---|
| `ttf` | A TrueType font. | `00 01 00 00` or `true`, and a correct list of tables. |
| `otf` | An OpenType font. | `OTTO`, and a correct list of tables. |
| `ttc` | Several TrueType fonts in one file. | `ttcf`, and a correct version. |
| `woff` | A WOFF font for websites. | `wOFF`, and the kind of the font inside. |
| `woff2` | A WOFF2 font for websites. | `wOF2`, and the kind of the font inside. |
| `eot` | An Embedded OpenType font. | `LP` at byte 34, and a correct version. |

| Field | Formats | Meaning |
|---|---|---|
| `tables`, `tags` | `ttf`, `otf` | The number of tables, and their names. |
| `fonts` | `ttc` | The number of fonts. |
| `flavor`, `tables`, `unpacked_bytes` | `woff`, `woff2` | `truetype` or `opentype`, the number of tables, and the size after decompression. |
| `packed_bytes` | `woff2` | The compressed size. |
| `version`, `font_bytes` | `eot` | The version, and the size of the font. |

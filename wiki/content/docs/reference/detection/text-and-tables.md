---
title: Text and tables
linkTitle: Text and tables
weight: 2
---

These types have the category `text`. This text is an XML document:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect --text '<catalog><book id="7">Moby Dick</book></catalog>'
[0..48] text/xml (read) root=catalog version=1.0 depth=2: a whole parse as XML 1.0: 2 elements under the root catalog; lens xml
[0..48] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=code entropy=4.09; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = trex::detect::detect(br#"<catalog><book id="7">Moby Dick</book></catalog>"#);
let document = &found.types[0];
let fields: Vec<String> = document.fields.iter().map(|field| field.shown()).collect();
assert_eq!((document.name, document.strength.label()), ("xml", "read"));
assert_eq!(fields, ["root=catalog", "version=1.0", "depth=2"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> document = trex.detect('<catalog><book id="7">Moby Dick</book></catalog>').types[0]
>>> document.name, document.strength, document.fields["root"], document.fields["depth"]
('xml', 'read', 'catalog', 2)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $document = (Get-TrexDetection '<catalog><book id="7">Moby Dick</book></catalog>').Types[0]
PS> $document.Name, $document.Strength, $document.Fields['root'], $document.Fields['depth']
xml
read
catalog
2
```
{{< /tab >}}
{{< /tabs >}}

## Types

| Type | What it is |
|---|---|
| `text` | Any text in UTF-8. |
| `log` | A log, with a time or a number at the start of its lines. |
| `json` | One JSON object or array. |
| `jsonl` | JSON Lines: one JSON record on each line. |
| `csv` | A table with commas, semicolons or bars between the values. |
| `tsv` | A table with tabs between the values. |
| `xml` | An XML document. |
| `yaml` | A YAML file. |

An SVG drawing is an [image](../images/), and is also listed as `xml`. For encodings other than UTF-8, see
[Text encodings](../text-encodings/).

## When a text gets a type

| Type | Condition |
|---|---|
| `text` | The bytes are correct UTF-8, and fewer than 2% of them are control characters. |
| `json` | The whole text is one correct object or array. |
| `jsonl` | At least two lines, and nine of ten lines, are records with the same names. |
| `csv`, `tsv` | At least two rows, and nine of ten rows, have the same number of values. |
| `xml` | The whole text is a correct XML 1.0 or 1.1 document. |
| `yaml` | The whole text is correct YAML 1.2, with a mapping or a list that has at least one value. |

A text that breaks its rules in one place gets the type `text`. `jsonl` accepts a few broken lines, such as the last
line of a file that was cut, and names them in the evidence.

A table also needs columns that each have one kind of value, so a text with some commas is not a table.

## When a text is a log

All these conditions have to be true:

- At least 20 lines start with a time, or with a number.
- These are at least half of the lines. Lines that start with a space do not count.
- At least six of ten lines have the same form as another line.
- The times or numbers go up. A few of them can go back.
- Almost every such line has a word after the time or the number.
- Fewer than half of the lines are rows of a table.

## Fields

### `text`

| Field | Meaning |
|---|---|
| `encoding` | The encoding, `utf-8`. |
| `lines` | The number of lines. |
| `line_ending` | `lf`, `crlf`, `cr`, `mixed`, or `none` for one line. |
| `texture` | The kind of text: `prose`, `code`, `math`, `data` or `mixed`. |
| `entropy` | The information in each byte, in bits. Text usually has 4 to 5. |
| `period`, `period_strength` | The distance in bytes after which the text repeats, and how regular it is from 0 to 1. |

### `log`

| Field | Meaning |
|---|---|
| `lines` | The number of lines. |
| `templates` | The number of different line forms. |
| `covered` | The share of lines whose form appears at least twice. |
| `stamped` | The share of lines that start with a time. |

### `json` and `jsonl`

| Field | Meaning |
|---|---|
| `root` | The kind of the outer value: `object` or `array`. For `jsonl`, `mixed` if the lines differ. |
| `depth` | The largest number of objects and arrays inside each other. |
| `records` | For `jsonl`, the number of lines. |

### `csv` and `tsv`

| Field | Meaning |
|---|---|
| `separator` | `comma`, `semicolon`, `bar` or `tab`. |
| `columns` | The number of values in most rows. |
| `records` | The number of rows. |
| `header` | Whether the first row has the names of the columns. |

### `xml`

| Field | Meaning |
|---|---|
| `root` | The name of the outer element. |
| `version` | `1.0` or `1.1`. |
| `depth` | The largest number of elements inside each other. |
| `encoding`, `standalone` | The values from the XML declaration, if it has them. |
| `namespace` | The namespace of the outer element, if it has one. |

### `yaml`

| Field | Meaning |
|---|---|
| `root` | The kind of the outer value of the first document. |
| `documents` | The number of documents in the file. |
| `depth` | The largest number of mappings and lists inside each other. |

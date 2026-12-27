---
title: Patterns for other file formats
linkTitle: Other file formats
weight: 16
---

Some files contain more than plain text. TREX reads a JSON file as names and values, a picture as pixels, and a song as
notes. Each page of this group lists the patterns for one kind of file:

| Page | Patterns for |
|---|---|
| [JSON](json/) | Names, values, objects and lists, also in JSON Lines files. |
| [Tables](tables/) | Rows and columns of CSV and TSV files. |
| [XML](xml/) | Elements, attributes, comments and references. |
| [YAML](yaml/) | Settings, lists, anchors and aliases. |
| [Databases](databases/) | Rows and cells of SQLite files. |
| [Pictures](pictures/) | Pixels, edges and areas of one color. |
| [Sound](sound/) | Samples, silent parts and waves. |
| [Music](music/) | Notes, chords and measures of MIDI files. |
| [3D models](3d-models/) | Faces and corners of STL, PLY and GLB files. |
| [Medical images](medical-images/) | The elements of DICOM files. |
| [Machine code](machine-code/) | Instructions and functions of a program. |
| [Bit fields](bit-fields/) | Numbers that use a fixed number of bits. |

## Which tools use these patterns

| Tool | What it does with these files |
|---|---|
| Rust library | Searches them with the patterns. |
| Command line | Lists their tokens with `trex tokens`. |
| Python | Lists them with `trex.tokens`. |
| PowerShell | Lists them with `Get-TrexToken`. |

On the command line, in Python and in PowerShell, a pattern such as `\{member}` is an error. List the tokens there, and
select the ones you need. Every page shows both ways.

## An example

This file has the settings of a server. The example finds the memory limit:

```console
$ cat server.json
{"name": "db-1", "ports": [5432, 9100], "limits": {"memory": 4096, "files": 1024}}
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens server.json | trex -F 'path=/limits/memory'
[51..59] name "memory" path=/limits/memory
[61..65] number "4096" path=/limits/memory
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::lens::{parse, read};

let text = br#"{"name": "db-1", "ports": [5432, 9100], "limits": {"memory": 4096, "files": 1024}}
"#;
let file = read(text, &parse("detect").expect("a lens")).expect("a JSON file");
let limit = trex::parse(r"\{member}{path=/limits/memory}").expect("a pattern");
let found = scan_reading(&limit, &file).expect("a pattern for JSON");
assert_eq!(&file.bytes[found[0].range()], br#""memory": 4096"#);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> tokens = trex.tokens(path="server.json")
>>> [t.value for t in tokens if t.path == "/limits/memory" and t.kind == "number"]
[4096]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $tokens = Get-TrexToken -Path ./server.json
PS> ($tokens | Where-Object { $_.Path -eq '/limits/memory' -and $_.Kind -eq 'number' }).Value
4096
```
{{< /tab >}}
{{< /tabs >}}

In Rust, a lens reads the file, and `scan_reading` searches the result. The lens `detect` recognizes the format from the
content. The other [lenses](../../records/list-of-lenses/) read one format each.

## Supertokens

A supertoken is a group of tokens that TREX reads as one unit: a setting with its value, a row of a table or a measure of
music. In JSON, a name with its value is a `member`:

| Form | What it matches |
|---|---|
| `\{member}` | A whole member. |
| `\{member}{name=memory}` | A whole member that meets the condition. |
| `@super:member` | A position inside a member. It has no width, so write a token after it. |
| `@super:member{depth=2}` | A position inside a member with this number. This form compares numbers only. |

`trex tokens --super` lists the supertokens with the values that a condition can compare:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --super server.json
[0..82] object path= len=3 keys=3 depth=0 bytes=82
[50..81] object path=/limits len=2 keys=2 depth=1 bytes=31
[26..38] array path=/ports len=2 depth=1 bytes=12
[1..15] member path=/name name=name type=string depth=1 bytes=14
[17..38] member path=/ports name=ports type=array depth=1 bytes=21
[40..81] member path=/limits name=limits type=object depth=1 bytes=41
[51..65] member path=/limits/memory name=memory type=number depth=2 bytes=14
[67..80] member path=/limits/files name=files type=number depth=2 bytes=13
[10..14] numeric tokens=3
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::lens::{parse, read};

let text = br#"{"name": "db-1", "ports": [5432, 9100], "limits": {"memory": 4096, "files": 1024}}
"#;
let file = read(text, &parse("detect").expect("a lens")).expect("a JSON file");
let count = |pattern: &str| {
    let pattern = trex::parse(pattern).expect("a pattern");
    scan_reading(&pattern, &file).expect("a pattern for JSON").len()
};
assert_eq!(count(r"\{member}{type=array}"), 1);
assert_eq!(count(r"\{member}{depth=2}"), 2);
assert_eq!(count(r"@super:member{depth=2} \N"), 2);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> groups = trex.tokens(path="server.json", super=True)
>>> [g.fields["path"] for g in groups if g.role == "member" and g.fields["depth"] == "2"]
['/limits/memory', '/limits/files']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $groups = Get-TrexToken -Path ./server.json -Supertokens
PS> ($groups | Where-Object { $_.Role -eq 'member' -and $_.Fields['depth'] -eq '2' }).Fields.path
/limits/memory
/limits/files
```
{{< /tab >}}
{{< /tabs >}}

A match of a supertoken starts at its first name or value and ends at its last one. The closing bracket is not a part of the
match.

## Conditions

| Kind of value | Signs | Example |
|---|---|---|
| Number | `=`, `!=`, `<`, `<=`, `>` and `>=` | `\{object}{keys>3}` |
| Text | `=` and `!=` for the whole text | `\{member}{type=array}` |
| Text with a free part | `:`, with `*` for any text and `?` for one character | `\{string}{:Leeds*}` |
| Time | The signs for numbers, with `s` or `ms` | `\{note}{seconds>=1s}` |

A comma starts the next condition: `\{member}{type=array,depth=2}`. For a value with a comma, write `?` in the place of
the comma: `\{string}{:Leeds? UK}`.

## A file inside a file

A table of a database and a section of a program have their own path, such as `shop.db/orders`. In Rust, `collect` opens
it and `read_member` reads it. `Contents::Stored` gives the bytes of a table as the file has them, and not its rows as
text:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --files shop.db
shop.db/sqlite_schema
shop.db/customers
shop.db/orders
$ trex tokens shop.db/orders | trex -F 'text "refunded"'
[140..141] text "refunded" row=4411 column=status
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
let refunded = trex::parse(r"\{cell}{column=status,text=refunded}").expect("a pattern");
assert_eq!(scan_reading(&refunded, &table).expect("a pattern for a table").len(), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> database = "shop.db"
>>> [t.row for t in trex.tokens(path=database + "/orders") if t.kind == "text" and t.value == "refunded"]
['4411']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $database = './shop.db'
PS> (Get-TrexToken -Path "$database/orders" | Where-Object { $_.Kind -eq 'text' -and $_.Value -eq 'refunded' }).Row
4411
```
{{< /tab >}}
{{< /tabs >}}

## Errors

| Message | Reason |
|---|---|
| `the pattern is for a MIDI file, and the input is read as text` | The command line, Python and PowerShell search text only. List the values of the file with `trex tokens`. |
| `the pattern is for a MIDI file, and the input was read as JSON` | The pattern is for another kind of file. |
| `the pattern is for a MIDI file, and the input was read as text` | TREX found no MIDI file in the input. Check it with `trex detect`. |
| `no field ... on a member; its fields are ...` | The supertoken does not have this value. The message lists the values it has. |

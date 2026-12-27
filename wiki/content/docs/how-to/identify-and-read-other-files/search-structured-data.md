---
title: Search structured data
linkTitle: Search structured data
weight: 3
---

In a JSON file, a table or a database, the same name can appear in several places. This guide finds a value by its
place in the file, and not only by its text.

## Two settings with one name

This file has two settings named `timeout`. The one for the database is needed here:

```console
$ cat service.json
{
  "service": "checkout",
  "timeout": 30,
  "database": {
    "host": "db.example.com",
    "timeout": 5
  },
  "regions": ["eu-west", "us-east"]
}
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n timeout service.json
3:  "timeout": 30,
6:    "timeout": 5
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = r#"{
  "service": "checkout",
  "timeout": 30,
  "database": {
    "host": "db.example.com",
    "timeout": 5
  },
  "regions": ["eu-west", "us-east"]
}
"#;
let timeout = trex::parse_bytes("timeout").expect("valid pattern");
let numbers: Vec<usize> = (1..).zip(text.lines()).filter(|(_, line)| trex::is_match(&timeout, line.as_bytes())).map(|(n, _)| n).collect();
assert_eq!(numbers, [3, 6]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for line in trex.Pattern("timeout", bytes=True).grep(open("service.json").read()):
...     print(line.number, line.text)
3   "timeout": 30,
6     "timeout": 5
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./service.json | Where-Object { Test-TrexMatch 'timeout' $_ -Bytes }
  "timeout": 30,
    "timeout": 5
```
{{< /tab >}}
{{< /tabs >}}

A search by text finds both. It does not show which one is part of `database`.

## List the values with their paths

`trex tokens` recognizes the format and prints each part of the file with its path. The path has the names that lead
to a value. A second `trex` keeps only the texts and the numbers:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens service.json | trex '\] (string|number) '
[15..25] string "checkout" path=/service
[40..42] number "30" path=/timeout
[72..88] string "db.example.com" path=/database/host
[105..106] number "5" path=/database/timeout
[126..135] string "eu-west" path=/regions/0
[137..146] string "us-east" path=/regions/1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::lens::{parse, read};

let text = br#"{
  "service": "checkout",
  "timeout": 30,
  "database": {
    "host": "db.example.com",
    "timeout": 5
  },
  "regions": ["eu-west", "us-east"]
}
"#;
let json = read(text, &parse("detect").expect("a lens")).expect("a JSON file");
let inside = trex::parse(r"\{member}{depth=2}").expect("valid pattern");
let found = scan_reading(&inside, &json).expect("a pattern for JSON");
let settings: Vec<&[u8]> = found.iter().map(|s| &json.bytes[s.range()]).collect();
assert_eq!(settings, [&br#""host": "db.example.com""#[..], br#""timeout": 5"#]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> tokens = trex.tokens(path="service.json")
>>> for t in tokens:
...     if t.kind in ("string", "number"):
...         print(t.path, t.value)
/service checkout
/timeout 30
/database/host db.example.com
/database/timeout 5
/regions/0 eu-west
/regions/1 us-east
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $tokens = Get-TrexToken -Path ./service.json
PS> $tokens | Where-Object Kind -in 'string', 'number' | Select-Object Path, Value

Path              Value
----              -----
/service          checkout
/timeout          30
/database/host    db.example.com
/database/timeout 5
/regions/0        eu-west
/regions/1        us-east
```
{{< /tab >}}
{{< /tabs >}}

| Part of the line | What it means |
|---|---|
| `[105..106]` | The place of the value in the file, in bytes. |
| `number` | The kind of the value. |
| `"5"` | The text. |
| `path=/database/timeout` | The path: `timeout` inside `database`. |

Without the second command, `trex tokens` also prints a line for each name, with the kind `name`, and a line for each
word of a text.

In Rust, a pattern selects the values. `\{member}` is a name with its value, and `{depth=2}` keeps only those inside
another object. Here these are the two settings of `database`.

## Take one value

The path selects the value:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens service.json | trex -F 'path=/database/timeout'
[94..103] name "timeout" path=/database/timeout
[105..106] number "5" path=/database/timeout
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::lens::{parse, read};

let text = br#"{
  "service": "checkout",
  "timeout": 30,
  "database": {
    "host": "db.example.com",
    "timeout": 5
  },
  "regions": ["eu-west", "us-east"]
}
"#;
let json = read(text, &parse("detect").expect("a lens")).expect("a JSON file");
let setting = trex::parse(r"\{member}{path=/database/timeout}").expect("valid pattern");
let found = scan_reading(&setting, &json).expect("a pattern for JSON");
assert_eq!(&json.bytes[found[0].range()], br#""timeout": 5"#);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [t.value for t in tokens if t.path == "/database/timeout" and t.kind == "number"]
[5]
>>> [t.value for t in tokens if t.path.startswith("/regions/") and t.kind == "string"]
['eu-west', 'us-east']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> ($tokens | Where-Object { $_.Path -eq '/database/timeout' -and $_.Kind -eq 'number' }).Value
5

PS> ($tokens | Where-Object { $_.Path -like '/regions/*' -and $_.Kind -eq 'string' }).Value
eu-west
us-east
```
{{< /tab >}}
{{< /tabs >}}

In Python and PowerShell, `value` is a real number or text, so a program can calculate with it.

## The same for other formats

| Format | Example of a path | What it means |
|---|---|---|
| JSON | `/regions/0` | The first entry of the list `regions`. |
| JSON Lines | `/2/user` | `user` in the record on line 2. |
| CSV and TSV | `/3/total` | The column `total` in row 3. The header is row 1. |
| YAML | `/0/jobs/test/steps/1` | A path in the first document of the file. |
| XML | `/catalog/book[2]/@id` | The attribute `id` of the second `book`. |

This table has a comma inside one of the names:

```console
$ cat orders.csv
order,customer,total,status
4410,Anna Berg,59.90,paid
4411,"Okafor, Ben",120.00,refunded
4412,Anna Berg,18.50,paid
```

A split at each comma puts `Ben` into the wrong column. TREX reads the quotation marks, so the column is correct:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens orders.csv | trex ' string .*/customer$'
[33..42] string "Anna Berg" path=/2/customer
[59..72] string "Okafor, Ben" path=/3/customer
[94..103] string "Anna Berg" path=/4/customer
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::lens::{parse, read};

let text = br#"order,customer,total,status
4410,Anna Berg,59.90,paid
4411,"Okafor, Ben",120.00,refunded
4412,Anna Berg,18.50,paid
"#;
let table = read(text, &parse("detect").expect("a lens")).expect("a table");
let customer = trex::parse(r"\{member}{path=/3/customer}").expect("valid pattern");
let found = scan_reading(&customer, &table).expect("a pattern for a table");
assert_eq!(&table.bytes[found[0].range()], br#""Okafor, Ben""#);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> table = trex.tokens(path="orders.csv")
>>> [t.value for t in table if t.path.endswith("/customer") and t.kind == "string"]
['Anna Berg', 'Okafor, Ben', 'Anna Berg']
>>> sum(float(t.value) for t in table if t.path.endswith("/total") and t.kind == "string")
198.4
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $table = Get-TrexToken -Path ./orders.csv
PS> ($table | Where-Object { $_.Path -like '*/customer' -and $_.Kind -eq 'string' }).Value
Anna Berg
Okafor, Ben
Anna Berg

PS> $totals = ($table | Where-Object { $_.Path -like '*/total' -and $_.Kind -eq 'string' }).Value
PS> ($totals | Measure-Object -Sum).Sum
198.4
```
{{< /tab >}}
{{< /tabs >}}

The Python and PowerShell examples also add up the column `total`.

## A second example: a database

An SQLite file is a set of tables. A search reads each row as a line, with a tab between two cells:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex refunded shop.db
shop.db/orders:4411	2	120	refunded	damaged in transit
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{WalkOptions, collect, read_source};

let refunded = trex::parse("refunded").expect("valid pattern");
let (tables, _) = collect(&["tests/documented/shop.db".to_string()], &WalkOptions::default());
let mut rows = Vec::new();
for table in &tables {
    let text = String::from_utf8(read_source(table).expect("the table is read")).expect("a text");
    rows.extend(text.lines().filter(|row| trex::is_match(&refunded, row.as_bytes())).map(String::from));
}
assert_eq!(rows, ["4411\t2\t120\trefunded\tdamaged in transit"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern("refunded").grep(path="shop.db"):
...     print(line.path, line.number, line.text.split("\t"))
shop.db/orders 2 ['4411', '2', '120', 'refunded', 'damaged in transit']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> foreach ($m in Select-TrexMatch refunded -Path ./shop.db) {
>>     '{0}, row {1}' -f (Split-Path $m.Path -Leaf), $m.LineNumber
>> }
orders, row 2
```
{{< /tab >}}
{{< /tabs >}}

The line does not show the names of the columns. `trex tokens` does. List the tables first:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --files shop.db
shop.db/sqlite_schema
shop.db/customers
shop.db/orders
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{WalkOptions, collect};

let (tables, _) = collect(&["tests/documented/shop.db".to_string()], &WalkOptions::default());
let names: Vec<String> = tables.iter().map(|table| table.name().replace("tests/documented/", "")).collect();
assert_eq!(names, ["shop.db/sqlite_schema", "shop.db/customers", "shop.db/orders"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.files("shop.db")
['shop.db/sqlite_schema', 'shop.db/customers', 'shop.db/orders']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexFile ./shop.db).Path
C:\Temp\demo\shop.db/sqlite_schema
C:\Temp\demo\shop.db/customers
C:\Temp\demo\shop.db/orders
```
{{< /tab >}}
{{< /tabs >}}

To read the rows of a table, write its name after the name of the file:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens shop.db/orders | head -7
[106..108] rowid 4410 row=4410
[109..112] integer 4410 row=4410 column=id
[112..113] integer 1 row=4410 column=customer
[113..122] real "59.9" row=4410 column=total
[122..123] text "paid" row=4410 column=status
[123..127] word "paid" row=4410 column=status
[127..128] null null row=4410 column=note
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
let orders = read_member(bytes, &lens, &trex::ShapeSet::new(), fields).expect("rows");
let count = |pattern: &str| {
    let pattern = trex::parse(pattern).expect("valid pattern");
    scan_reading(&pattern, &orders).expect("a pattern for a table").len()
};
assert_eq!(count(r"\{row}"), 4);
assert_eq!(count(r"\{cell}{column=status,text=paid}"), 2);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> database = "shop.db"
>>> cells = trex.tokens(path=database + "/orders", binary=True)
>>> for t in cells[:7]:
...     print(t.row, t.column, t.kind, t.value)
4410 None rowid 4410
4410 id integer 4410
4410 customer integer 1
4410 total real 59.9
4410 status text paid
4410 status word None
4410 note null None
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $database = './shop.db'
PS> $cells = Get-TrexToken -Path "$database/orders" -Binary
PS> $cells | Select-Object -First 7 Row, Column, Kind, Value

Row  Column   Kind    Value
---  ------   ----    -----
4410          rowid    4410
4410 id       integer  4410
4410 customer integer     1
4410 total    real    59.90
4410 status   text     paid
4410 status   word
4410 note     null
```
{{< /tab >}}
{{< /tabs >}}

Each line has the row and the column of the cell. This finds the notes of all orders:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens shop.db/orders | trex ' text .*column=note$'
[149..150] text "damaged in transit" row=4411 column=note
[191..192] text "gift, no invoice" row=4412 column=note
[226..227] text "waiting for stock" row=4413 column=note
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
let orders = read_member(bytes, &lens, &trex::ShapeSet::new(), fields).expect("rows");
let count = |pattern: &str| {
    let pattern = trex::parse(pattern).expect("valid pattern");
    scan_reading(&pattern, &orders).expect("a pattern for a table").len()
};
assert_eq!(count(r"\{cell}{column=note,type=text}"), 3);
assert_eq!(count(r"\{cell}{column=note,text:*invoice*}"), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(t.row, t.value) for t in cells if t.column == "note" and t.kind == "text"]
[('4411', 'damaged in transit'), ('4412', 'gift, no invoice'), ('4413', 'waiting for stock')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $cells | Where-Object { $_.Column -eq 'note' -and $_.Kind -eq 'text' } | Select-Object Row, Value

Row  Value
---  -----
4411 damaged in transit
4412 gift, no invoice
4413 waiting for stock
```
{{< /tab >}}
{{< /tabs >}}

## Common mistakes

### The lines have no path

The file is not complete, or it has an error, so TREX reads it as text. `trex detect` shows this. Here the end of the
file is missing:

```console
$ cat broken.json
{
  "service": "checkout",
  "database": {
    "host": "db.example.com"
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect broken.json
[0..72] text/text (structure) encoding=utf-8 lines=4 line_ending=lf texture=code entropy=4.2; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = br#"{
  "service": "checkout",
  "database": {
    "host": "db.example.com"
"#;
assert_eq!(trex::detect::detect(text).types[0].name, "text");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.detect(path="broken.json").types[0].name
'text'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexDetection -Path ./broken.json).Types[0].Name
text
```
{{< /tab >}}
{{< /tabs >}}

A complete JSON file has the type `json`.

### A pattern with a path is refused

Only Rust searches with patterns such as `\{member}{path=/database/timeout}`. The command line, Python and PowerShell
print the error `the pattern is for structured data, such as JSON, and the input is read as text`. List the values and
select them by their path, as this guide does.

## Next steps

- [Extract fields](../../pull-out-data/extract-fields/) works on lines of text.
- [Find tables](../../pull-out-data/find-tables/) finds a table inside a longer text.
- [Other file formats](../../../reference/pattern-syntax/other-files/) in the reference lists the patterns for each
  format.

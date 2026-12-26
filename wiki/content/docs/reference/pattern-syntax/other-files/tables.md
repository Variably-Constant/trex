---
title: Tables in CSV and TSV
linkTitle: Tables
weight: 2
---

TREX reads a table as rows and named columns. The path of a value has the number of its row and the name of its column.
This example finds the refunded order:

```console
$ cat sales.csv
order,customer,city,total,status
4410,Anna Berg,Oslo,59.90,paid
4411,"Okafor, Ben",Leeds,120.00,refunded
4412,Anna Berg,Oslo,18.50,
4413,Carla Diaz,Porto,940.00,paid
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens sales.csv | head -10
[0..5] name "order" path=/1/order
[6..14] name "customer" path=/1/customer
[15..19] name "city" path=/1/city
[20..25] name "total" path=/1/total
[26..32] name "status" path=/1/status
[33..37] string "4410" path=/2/order
[33..37] number "4410" path=/2/order
[38..47] string "Anna Berg" path=/2/customer
[38..42] word "Anna" path=/2/customer
[43..47] word "Berg" path=/2/customer
$ trex tokens sales.csv | trex -F 'string "refunded"'
[96..104] string "refunded" path=/3/status
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::lens::{parse, read};

let text = br#"order,customer,city,total,status
4410,Anna Berg,Oslo,59.90,paid
4411,"Okafor, Ben",Leeds,120.00,refunded
4412,Anna Berg,Oslo,18.50,
4413,Carla Diaz,Porto,940.00,paid
"#;
let table = read(text, &parse("csv").expect("a lens")).expect("a table");
let find = |pattern: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("a pattern");
    let found = scan_reading(&pattern, &table).expect("a pattern for a table");
    found.iter().map(|m| String::from_utf8_lossy(&table.bytes[m.range()]).into_owned()).collect()
};
assert_eq!(find(r"~(\{member}{name=status}) \{string}{=refunded}"), ["refunded"]);
assert_eq!(find(r"\{member}{path=/3/customer}"), [r#""Okafor, Ben""#]);
assert_eq!(find(r"\{record}{line=3}"), [r#"4411,"Okafor, Ben",Leeds,120.00,refunded"#]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> tokens = trex.tokens(path="sales.csv")
>>> [t.path for t in tokens if t.path.endswith("/status") and t.value == "refunded"]
['/3/status']
>>> [t.value for t in tokens if t.path == "/3/customer" and t.kind == "string"]
['Okafor, Ben']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $tokens = Get-TrexToken -Path ./sales.csv
PS> ($tokens | Where-Object { $_.Path -like '*/status' -and $_.Value -eq 'refunded' }).Path
/3/status

PS> ($tokens | Where-Object { $_.Path -eq '/3/customer' -and $_.Kind -eq 'string' }).Value
Okafor, Ben
```
{{< /tab >}}
{{< /tabs >}}

The path `/3/status` means row 3, column `status`. The header is row 1. The patterns below run in Rust. For the other
tools, see [Which tools use these patterns](../#which-tools-use-these-patterns).

## Values

| Pattern | What it matches | In this file |
|---|---|---|
| `\{name}{=city}` | The name of a column, in the header. | `city` |
| `\{string}{=Oslo}` | A value, compared as a whole. | `Oslo`, two times. |
| `\{string}{:*Berg*}` | A value with a free part. | `Anna Berg`, two times. |
| `"Ben"` | A word inside a value. | `Ben` |
| `\{number}{>100}` | A number in any column. | Four orders and two totals. |

## Columns and rows

| Pattern | What it matches | In this file |
|---|---|---|
| `\{member}{name=total}` | Every value of a column. | The four totals. |
| `\{member}{path=/3/city}` | The value in one row and one column. | `Leeds` |
| `\{record}{line=3}` | The row that starts on line 3. | The order `4411`. |
| `\{record}{len=5}` | A row with five values. | All four orders. |

## Several conditions

| Pattern | What it matches | In this file |
|---|---|---|
| `~(\{member}{name=status}) \{string}{=refunded}` | A value of this column with this text. | `refunded` |
| `\{string}{=Oslo} . \{string}{=paid}` | Two values with one value between them. | `Oslo,59.90,paid` |
| `\{number}{>100} \{member}{name=status}` | A number in the column before `status`. | `120.00,refunded` and `940.00,paid` |

`~(...)` is a condition on the text that follows. See
[Conditions on the surroundings](../../conditions-on-the-surroundings/).

## Rules

| Case | What TREX does |
|---|---|
| The first row has names, and the rows below have other kinds of values | The first row is the header. |
| There is no header | A column has its number in the path: `/1/3` is the third value of the first row. |
| A value in quotes has a comma or a line break | It is one value. The quotes are not a part of the value. |
| A value is empty | It has no token, but `len` counts it. |
| The values are separated by semicolons, bars or tabs | TREX recognizes this. For tabs, the lens in Rust is `tsv`. |

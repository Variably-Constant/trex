---
title: Save a pattern
linkTitle: Save a pattern
weight: 5
---

A pattern from [marked values](../marked-values/) can be saved as a [pattern file](../../pattern-files/). Later searches then
use its name, `\{extract}`, and need no examples.

## Write the file

`--lib-file` prints the pattern file:

```console
$ cat orders.log
09:14 order 4410 paid by anna@example.com
09:15 order 4411 failed
09:17 order 4412 paid by ben@example.com
09:21 order 4413 failed
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex infer --mark '09:14 order {[int]id:4410} {state:paid} by {who:anna@example.com}' --mark '09:15 order {[int]id:4411} {state:failed}' -f orders.log --lib-file
# Built by trex infer from 4 lines in 2 shapes; `extract` names every shape in order.
let extract_1 = ^ \T "order" (\N):id (\W):state "by" (\E):who ~<($ .)
let extract_2 = ^ \T "order" (\N):id (\W):state ~<($ .)
let extract = \{extract_1} | \{extract_2}
fields extract {[int]id} {state} {who}
test extract accepts "09:14 order 4410 paid by anna@example.com" "09:15 order 4411 failed"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::infer::build::{Mint, Spec, build};

let marks = "09:14 order {[int]id:4410} {state:paid} by {who:anna@example.com}\n09:15 order {[int]id:4411} {state:failed}";
let marked = trex::infer::marks::parse_lines(marks).expect("valid marks");
let lines = ["09:17 order 4412 paid by ben@example.com".to_string(), "09:21 order 4413 failed".to_string()];
let shapes = trex::ShapeSet::new();
let spec = Spec { lines: &lines, marked: &marked, hints: &[], counters: &[], shapes: &shapes, unanchored: false, mint: Mint::Inline };
let file = build(&spec).expect("a pattern").file();
assert!(file.contains("fields extract {[int]id} {state} {who}"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> lines = open("orders.log").read().splitlines()
>>> marks = ["09:14 order {[int]id:4410} {state:paid} by {who:anna@example.com}", "09:15 order {[int]id:4411} {state:failed}"]
>>> built = trex.infer(lines, marked=marks)
>>> with open("orders.trex", "w") as f:
...     _ = f.write(built.file)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $marks = '09:14 order {[int]id:4410} {state:paid} by {who:anna@example.com}', '09:15 order {[int]id:4411} {state:failed}'
PS> $built = Get-Content -Path ./orders.log | ConvertTo-TrexPattern -Marked $marks
PS> $built.File | Set-Content ./orders.trex
```
{{< /tab >}}
{{< /tabs >}}

On the command line, add `> orders.trex` to write the text to a file. It has these lines:

| Line | Purpose |
|---|---|
| `let extract_1`, `let extract_2` | The pattern for each form of the lines. |
| `let extract` | All forms together. |
| `fields extract` | The names and types of the [columns](../../pattern-files/sub-patterns/#columns). |
| `test extract accepts` | Lines that the pattern must match. `trex lib --test orders.trex` [tests](../../pattern-files/tests/) them. |

## Use the file

Give the file to a search and use the name `\{extract}` as the pattern:

```console
$ cat orders.trex
let extract_1 = ^ \T "order" (\N):id (\W):state "by" (\E):who ~<($ .)
let extract_2 = ^ \T "order" (\N):id (\W):state ~<($ .)
let extract = \{extract_1} | \{extract_2}
fields extract {[int]id} {state} {who}
$ cat today.log
10:02 order 4420 failed
10:05 order 4421 paid by carla@example.com
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{extract}' --lib orders.trex today.log --fields
record  lines  id    state   who
1       1      4420  failed  -
2       2      4421  paid    carla@example.com
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::infer::build::{fields_for, read_records};

let file = r#"let extract_1 = ^ \T "order" (\N):id (\W):state "by" (\E):who ~<($ .)
let extract_2 = ^ \T "order" (\N):id (\W):state ~<($ .)
let extract = \{extract_1} | \{extract_2}
fields extract {[int]id} {state} {who}
"#;
let mut shapes = trex::ShapeSet::new();
shapes.declare_text(file).expect("a pattern file");
let pattern = trex::parser::parse_with_shapes(r"\{extract}", &shapes).expect("a pattern");
let fields = fields_for(r"\{extract}", &pattern, &shapes);

let today = "10:02 order 4420 failed\n10:05 order 4421 paid by carla@example.com";
let records = read_records(&fields, &pattern, &shapes, today).expect("records");
assert_eq!(records.len(), 2);
assert_eq!(records[1].values[2].as_ref().expect("an address").joined(), "carla@example.com");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> orders = trex.Pattern(r"\{extract}", lib="orders.trex")
>>> for record in orders.records(open("today.log").read()):
...     print(record["values"])
{'id': '4420', 'state': 'failed', 'who': None}
{'id': '4421', 'state': 'paid', 'who': 'carla@example.com'}
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Import-TrexAtom ./orders.trex
PS> Get-Content -Path ./today.log | ConvertFrom-TrexText '\{extract}'

  id state  who
  -- -----  ---
4420 failed
4421 paid   carla@example.com
```
{{< /tab >}}
{{< /tabs >}}

- To use two such files in one search, give the patterns different names. Replace `extract` in every line of one file.
- For a single search, `--pattern` prints only the pattern, and `trex scan` accepts it as it is. In PowerShell, give the
  result of `ConvertTo-TrexPattern` to `ConvertFrom-TrexText`.

---
title: Sub-patterns
linkTitle: Sub-patterns
weight: 3
---

`let NAME = PATTERN` gives a name to a part of a pattern. TREX puts the part in the place of `\{NAME}`. The names that it
saves stay available, which is the difference from a [kind](../kinds/):

```console
$ cat requests.trex
let request = \I:client \W:verb \U:page \N:status
$ cat requests.log
10.0.0.5 GET https://shop.example.com/cart 200
10.0.0.9 POST https://shop.example.com/pay 503
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{request}' --lib requests.trex requests.log --fields
record  lines  client    verb  page                           status
1       1      10.0.0.5  GET   https://shop.example.com/cart  200
2       2      10.0.0.9  POST  https://shop.example.com/pay   503
$ trex scan '\{request} \R{>1s}' --lib requests.trex --text '10.0.0.5 GET https://shop.example.com/pay 200 2s'
[0..48] "10.0.0.5 GET https://shop.example.com/pay 200 2s"  captures: client="10.0.0.5", page="https://shop.example.com/pay", status="200", verb="GET"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"10.0.0.5 GET https://shop.example.com/cart 200\n10.0.0.9 POST https://shop.example.com/pay 503\n";
let mut names = trex::ShapeSet::new();
names.declare_text(r"let request = \I:client \W:verb \U:page \N:status").expect("a declaration");
let request = trex::parser::parse_with_shapes(r"\{request}", &names).expect("valid pattern");
let spans = trex::scan_with_shapes(&request, log, &names);
let found = trex::captures_with_shapes(&request, log, &names, &spans);
assert_eq!(found[1].group("client", log), Some(&b"10.0.0.9"[..]));
assert_eq!(found[1].group("status", log), Some(&b"503"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> request = trex.Pattern(r"\{request}", lib="requests.trex")
>>> for m in request.scan(open("requests.log").read()):
...     print(m["client"], m["verb"], m["status"])
10.0.0.5 GET 200
10.0.0.9 POST 503
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $names = New-TrexLibrary -Path ./requests.trex
PS> Get-Content -Path ./requests.log | ConvertFrom-TrexText '\{request}' -Library $names

client   verb page                          status
------   ---- ----                          ------
10.0.0.5 GET  https://shop.example.com/cart 200
10.0.0.9 POST https://shop.example.com/pay  503
```
{{< /tab >}}
{{< /tabs >}}

If the part has a name of its own in the pattern, as in `\{request}:r`, the saved names are `r.client`, `r.verb` and so on.

## Columns

`fields NAME {A} {B}` sets the columns that `--fields` prints for a sub-pattern: their order, their names and their
types. The line comes after the `let` line:

```console
$ cat columns.trex
let request = \I:client \W:verb \U:page \N:status
fields request {[int]status} {page:path} {client}
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{request}' --lib columns.trex requests.log --fields
record  lines  status  page   client
1       1      200     /cart  10.0.0.5
2       2      503     /pay   10.0.0.9
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut names = trex::ShapeSet::new();
names.declare_text("let request = \\I:client \\W:verb \\U:page \\N:status\nfields request {[int]status} {page:path} {client}\n").expect("declarations");
let request = trex::parser::parse_with_shapes(r"\{request}", &names).expect("valid pattern");
let columns = trex::infer::build::fields_for(r"\{request}", &request, &names);
let templates: Vec<&str> = columns.iter().map(|c| c.template.as_str()).collect();
assert_eq!(templates, ["${status}", "${page:path}", "${client}"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> request = trex.Pattern(r"\{request}", lib="columns.trex")
>>> request.records(open("requests.log").read())
[{'lines': [0], 'values': {'status': '200', 'page': '/cart', 'client': '10.0.0.5'}}, {'lines': [1], 'values': {'status': '503', 'page': '/pay', 'client': '10.0.0.9'}}]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $names = New-TrexLibrary -Path ./columns.trex
PS> Get-Content -Path ./requests.log | ConvertFrom-TrexText '\{request}' -Library $names

status page  client
------ ----  ------
   200 /cart 10.0.0.5
   503 /pay  10.0.0.9
```
{{< /tab >}}
{{< /tabs >}}

| Form | Column |
|---|---|
| `{client}` | The text that is saved as `client`. |
| `{[int]status}` | The same with a type. In PowerShell, the value is then a number. |
| `{page:path}` | A part of the value. [Rewriting](../../rewriting/) lists the parts of each kind. |
| `{Person.Name}` | A column `Name` inside a column `Person`. |
| `{Name*}` | The first column of a record that has several lines. |

`trex infer` writes a `fields` line for a [pattern that it makes from examples](../../building-patterns/). An unknown name,
type or part is an error, and so is a column that occurs two times.

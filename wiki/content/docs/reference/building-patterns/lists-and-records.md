---
title: Lists and records
linkTitle: Lists and records
weight: 4
---

[Marks](../marked-values/) can also describe several values of one kind in a line, and records with several lines:

| Input | How to mark it | Result |
|---|---|---|
| [Several values with one meaning](#lists) | The same name two times. | A list. |
| [A value that has parts](#values-with-parts) | A mark inside a mark. | The value and its parts. |
| [A record of several lines](#records-of-several-lines) | `*` after the name of its first value. | One record with all values. |
| [Several records in one line](#several-records-in-one-line) | `*` in two records. | One record for each. |

## Lists

Mark two of the values with the same name:

```console
$ cat hops.log
GET /cart from 10.0.0.1 via 10.0.0.2 ok
GET /pay from 10.0.0.7 via 10.0.0.8 via 10.0.0.9 ok
GET /cart from 10.0.0.3 ok
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex infer --mark 'GET /cart from {ip:10.0.0.1} via {ip:10.0.0.2} ok' -f hops.log
pattern  ^ "GET" \L "from" (\I):ip ("via" (\I):ip)* "ok" ~<($ .)
format   ${ip[*]}

shape  lines  reads
1      1-3    ip marked

line  shape  ip                          text
1     1      10.0.0.1,10.0.0.2           GET /cart from 10.0.0.1 via 10.0.0.2 ok
2     1      10.0.0.7,10.0.0.8,10.0.0.9  GET /pay from 10.0.0.7 via 10.0.0.8 via 10.0.0.9 ok
3     1      10.0.0.3                    GET /cart from 10.0.0.3 ok
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::infer::build::{Mint, Spec, Value, build};

let marked = trex::infer::marks::parse_lines("GET /cart from {ip:10.0.0.1} via {ip:10.0.0.2} ok").expect("valid marks");
let lines = ["GET /pay from 10.0.0.7 via 10.0.0.8 via 10.0.0.9 ok".to_string(), "GET /cart from 10.0.0.3 ok".to_string()];
let shapes = trex::ShapeSet::new();
let spec = Spec { lines: &lines, marked: &marked, hints: &[], counters: &[], shapes: &shapes, unanchored: false, mint: Mint::Inline };
let built = build(&spec).expect("a pattern");
assert_eq!(built.pattern, r#"^ "GET" \L "from" (\I):ip ("via" (\I):ip)* "ok" ~<($ .)"#);
assert_eq!(built.rows[1].values[0], Some(Value::Many(vec!["10.0.0.7".into(), "10.0.0.8".into(), "10.0.0.9".into()])));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> lines = open("hops.log").read().splitlines()
>>> built = trex.infer(lines, marked=["GET /cart from {ip:10.0.0.1} via {ip:10.0.0.2} ok"])
>>> for row in built.rows:
...     print(row["values"])
{'ip': ['10.0.0.1', '10.0.0.2']}
{'ip': ['10.0.0.7', '10.0.0.8', '10.0.0.9']}
{'ip': ['10.0.0.3']}
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./hops.log | ConvertFrom-TrexText -Marked 'GET /cart from {ip:10.0.0.1} via {ip:10.0.0.2} ok'

ip
--
{10.0.0.1, 10.0.0.2}
{10.0.0.7, 10.0.0.8, 10.0.0.9}
{10.0.0.3}
```
{{< /tab >}}
{{< /tabs >}}

The text between the two marks separates the values, here `via`. A line with one address has a list with one value. In a
report template, `${ip[*]}` prints the whole list.

## Values with parts

Put a mark around other marks to save a value and its parts:

```console
$ cat ports.log
listen 10.0.0.4:8080 ok
listen 10.0.0.7:9090 ok
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex infer --mark 'listen {endpoint:{ip:10.0.0.4}:{port:8080}} ok' -f ports.log
pattern  ^ "listen" ((\I):ip ":" (\N):port):endpoint "ok" ~<($ .)
format   ${endpoint}\t${endpoint.ip}\t${endpoint.port}
suggest  endpoint.ip as \{ip_private}

shape  lines  reads
1      1-2    endpoint endpoint.ip endpoint.port marked

line  shape  endpoint       endpoint.ip  endpoint.port  text
1     1      10.0.0.4:8080  10.0.0.4     8080           listen 10.0.0.4:8080 ok
2     1      10.0.0.7:9090  10.0.0.7     9090           listen 10.0.0.7:9090 ok
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::infer::build::{Mint, Spec, Value, build};

let marked = trex::infer::marks::parse_lines("listen {endpoint:{ip:10.0.0.4}:{port:8080}} ok").expect("valid marks");
let lines = ["listen 10.0.0.7:9090 ok".to_string()];
let shapes = trex::ShapeSet::new();
let spec = Spec { lines: &lines, marked: &marked, hints: &[], counters: &[], shapes: &shapes, unanchored: false, mint: Mint::Inline };
let built = build(&spec).expect("a pattern");
let names: Vec<&str> = built.fields.iter().map(|field| field.name.as_str()).collect();
assert_eq!(names, ["endpoint", "endpoint.ip", "endpoint.port"]);
let last: Vec<String> = built.rows[1].values.iter().flatten().map(Value::joined).collect();
assert_eq!(last, ["10.0.0.7:9090", "10.0.0.7", "9090"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> lines = open("ports.log").read().splitlines()
>>> built = trex.infer(lines, marked=["listen {endpoint:{ip:10.0.0.4}:{port:8080}} ok"])
>>> built.rows[1]["values"]
{'endpoint': {'text': '10.0.0.7:9090', 'ip': '10.0.0.7', 'port': '9090'}}
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $found = Get-Content -Path ./ports.log | ConvertFrom-TrexText -Marked 'listen {endpoint:{ip:10.0.0.4}:{port:8080}} ok'
PS> $found.endpoint

Text          ip       port
----          --       ----
10.0.0.4:8080 10.0.0.4 8080
10.0.0.7:9090 10.0.0.7 9090
```
{{< /tab >}}
{{< /tabs >}}

The full name of a part starts with the name of the value, as in `${endpoint.port}`.

## Records of several lines

In this file, a contact has a name and sometimes a phone number. Write `*` after the name of the first value:

```console
$ cat contacts.txt
Name: Anna Berg
Phone: 425-888-7766
Name: Ben Okafor
Name: Carla Diaz
Phone: 206-555-0100
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex infer --mark 'Name: {name*:Eva Lind}
Phone: {phone:425-123-6789}' -f contacts.txt
pattern  ^ "Name" ":" (\W \W):name ~<($ .) | ^ "Phone" ":" (.*? $ .):phone ~<($ .)
format   ${name}\t${phone}

shape  lines    reads
1      1 3 5-6  name marked; no phone
2      2 4 7    phone marked; no name

line  shape  name        phone         text
1     1      Eva Lind    -             Name: Eva Lind
2     2      -           425-123-6789  Phone: 425-123-6789
3     1      Anna Berg   -             Name: Anna Berg
4     2      -           425-888-7766  Phone: 425-888-7766
5     1      Ben Okafor  -             Name: Ben Okafor
6     1      Carla Diaz  -             Name: Carla Diaz
7     2      -           206-555-0100  Phone: 206-555-0100

record  lines  name        phone
1       1-2    Eva Lind    425-123-6789
2       3-4    Anna Berg   425-888-7766
3       5      Ben Okafor  -
4       6-7    Carla Diaz  206-555-0100
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::infer::build::{Mint, Spec, Value, build};

let marked = trex::infer::marks::parse_lines("Name: {name*:Eva Lind}\nPhone: {phone:425-123-6789}").expect("valid marks");
let text = "Name: Anna Berg\nPhone: 425-888-7766\nName: Ben Okafor\nName: Carla Diaz\nPhone: 206-555-0100";
let lines: Vec<String> = text.lines().map(str::to_string).collect();
let shapes = trex::ShapeSet::new();
let spec = Spec { lines: &lines, marked: &marked, hints: &[], counters: &[], shapes: &shapes, unanchored: false, mint: Mint::Inline };
let built = build(&spec).expect("a pattern");
let phones: Vec<Option<String>> = built.records.iter().map(|record| record.values[1].as_ref().map(Value::joined)).collect();
assert_eq!(phones[1..], [Some("425-888-7766".to_string()), None, Some("206-555-0100".to_string())]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> lines = open("contacts.txt").read().splitlines()
>>> built = trex.infer(lines, marked=["Name: {name*:Eva Lind}\nPhone: {phone:425-123-6789}"])
>>> for record in built.records:
...     print(record["values"])
{'name': 'Eva Lind', 'phone': '425-123-6789'}
{'name': 'Anna Berg', 'phone': '425-888-7766'}
{'name': 'Ben Okafor', 'phone': None}
{'name': 'Carla Diaz', 'phone': '206-555-0100'}
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $template = "Name: {name*:Eva Lind}`nPhone: {phone:425-123-6789}"
PS> Get-Content -Path ./contacts.txt | ConvertFrom-TrexText -Marked $template

name       phone
----       -----
Anna Berg  425-888-7766
Ben Okafor
Carla Diaz 206-555-0100
```
{{< /tab >}}
{{< /tabs >}}

- A record starts at each line that has the value with `*`. The lines after it belong to the same record.
- Lines before the first record belong to no record.
- The command, Rust and Python also list the record of the marked example, if the input does not have it.
  `ConvertFrom-TrexText` lists only the input.

To save the whole record as one value too, put a mark with `*` around all of its lines. The first line needs another mark:

```text
{contact*:Name: {name:Eva Lind}
Phone: {phone:425-123-6789}}
```

## Several records in one line

Each line of this plan has a day, and one or more people with their hours. Mark two people in one line:

```console
$ cat shifts.txt
Mon: Anna Berg (8), Ben Okafor (4)
Tue: Carla Diaz (6)
Wed: Anna Berg (8), Carla Diaz (4), Ben Okafor (2)
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex infer --mark '{day:Mon}: {name*:Eva Lind} ({hours:8}), {name*:Tom Reed} ({hours:4})' -f shifts.txt
pattern  ^ (\W):day ":" (\W \W):name "(" (\N):hours ")" ("," (\W \W):name "(" (\N):hours ")")* ~<($ .)
format   ${day}\t${name[*]}\t${hours[*]}
suggest  day as \{weekday}

shape  lines  reads
1      1-4    day name hours marked

line  shape  day  name                             hours  text
1     1      Mon  Eva Lind,Tom Reed                8,4    Mon: Eva Lind (8), Tom Reed (4)
2     1      Mon  Anna Berg,Ben Okafor             8,4    Mon: Anna Berg (8), Ben Okafor (4)
3     1      Tue  Carla Diaz                       6      Tue: Carla Diaz (6)
4     1      Wed  Anna Berg,Carla Diaz,Ben Okafor  8,4,2  Wed: Anna Berg (8), Carla Diaz (4), Ben Okafor (2)

record  lines  day  name        hours
1       1      Mon  Eva Lind    8
2       1      Mon  Tom Reed    4
3       2      Mon  Anna Berg   8
4       2      Mon  Ben Okafor  4
5       3      Tue  Carla Diaz  6
6       4      Wed  Anna Berg   8
7       4      Wed  Carla Diaz  4
8       4      Wed  Ben Okafor  2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::infer::build::{Mint, Spec, Value, build};

let marked = trex::infer::marks::parse_lines("{day:Mon}: {name*:Eva Lind} ({hours:8}), {name*:Tom Reed} ({hours:4})").expect("valid marks");
let lines = ["Tue: Carla Diaz (6)".to_string(), "Wed: Anna Berg (8), Carla Diaz (4), Ben Okafor (2)".to_string()];
let shapes = trex::ShapeSet::new();
let spec = Spec { lines: &lines, marked: &marked, hints: &[], counters: &[], shapes: &shapes, unanchored: false, mint: Mint::Inline };
let built = build(&spec).expect("a pattern");
let last: Vec<String> = built.records.last().expect("a record").values.iter().flatten().map(Value::joined).collect();
assert_eq!(last, ["Wed", "Ben Okafor", "2"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> lines = open("shifts.txt").read().splitlines()
>>> built = trex.infer(lines, marked=["{day:Mon}: {name*:Eva Lind} ({hours:8}), {name*:Tom Reed} ({hours:4})"])
>>> for record in built.records[2:]:
...     print(record["values"])
{'day': 'Mon', 'name': 'Anna Berg', 'hours': '8'}
{'day': 'Mon', 'name': 'Ben Okafor', 'hours': '4'}
{'day': 'Tue', 'name': 'Carla Diaz', 'hours': '6'}
{'day': 'Wed', 'name': 'Anna Berg', 'hours': '8'}
{'day': 'Wed', 'name': 'Carla Diaz', 'hours': '4'}
{'day': 'Wed', 'name': 'Ben Okafor', 'hours': '2'}
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $marks = '{day:Mon}: {name*:Eva Lind} ({[int]hours:8}), {name*:Tom Reed} ({[int]hours:4})'
PS> Get-Content -Path ./shifts.txt | ConvertFrom-TrexText -Marked $marks

day name       hours
--- ----       -----
Mon Anna Berg      8
Mon Ben Okafor     4
Tue Carla Diaz     6
Wed Anna Berg      8
Wed Carla Diaz     4
Wed Ben Okafor     2
```
{{< /tab >}}
{{< /tabs >}}

The day is outside the records, so every record of the line has it.

- Both marked records need the same names in the same order.
- The text between two records can be the same as the text between two values, as in `Anna, 8, Ben, 4`.
- After the last record of a line, the separator can be there or not.
- A line in another form has no values. TREX still builds the pattern for the other lines.
- Values directly next to each other need the same kinds of tokens as the marked ones, so that TREX can see where one ends.

Without the `*`, TREX cannot know that a second name begins a new record. The message shows what to write:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex infer --mark '{name:Anna}, {hours:8}, {name:Ben}, {hours:4}' 'Carla, 6, Dan, 5'
trex infer: line 1 marks hours between two values of name; if each name starts a new record, write `*` after its name, as in {name*:text}
  line 1: Anna, 8, Ben, 4
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::infer::build::{BuildError, Mint, Spec, build};

let marked = trex::infer::marks::parse_lines("{name:Anna}, {hours:8}, {name:Ben}, {hours:4}").expect("valid marks");
let lines = ["Carla, 6, Dan, 5".to_string()];
let shapes = trex::ShapeSet::new();
let spec = Spec { lines: &lines, marked: &marked, hints: &[], counters: &[], shapes: &shapes, unanchored: false, mint: Mint::Inline };
let error = build(&spec).expect_err("no start of a record");
assert_eq!(error, BuildError::Between { field: "name".into(), other: "hours".into(), line: 0 });
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> try:
...     trex.infer(["Carla, 6, Dan, 5"], marked=["{name:Anna}, {hours:8}, {name:Ben}, {hours:4}"])
... except ValueError as error:
...     print(str(error).split(";")[0])
line 1 marks hours between two values of name
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $marks = '{name:Anna}, {hours:8}, {name:Ben}, {hours:4}'
PS> try { 'Carla, 6, Dan, 5' | ConvertTo-TrexPattern -Marked $marks } catch { $_.Exception.Message.Split(';')[0] }
line 1 marks hours between two values of name
```
{{< /tab >}}
{{< /tabs >}}

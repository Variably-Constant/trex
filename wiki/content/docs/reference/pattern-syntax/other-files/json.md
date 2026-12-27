---
title: JSON
linkTitle: JSON
weight: 1
---

TREX reads a JSON file as names and values. Each value has a path with the names that lead to it. `trex tokens` shows
them:

```console
$ cat account.json
{
  "user": "anna",
  "roles": ["admin", "editor"],
  "active": true,
  "manager": null,
  "logins": 1204,
  "address": { "city": "Oslo, Norway" }
}
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens account.json
[4..10] name "user" path=/user
[12..18] string "anna" path=/user
[13..17] word "anna" path=/user
[22..29] name "roles" path=/roles
[32..39] string "admin" path=/roles/0
[33..38] word "admin" path=/roles/0
[41..49] string "editor" path=/roles/1
[42..48] word "editor" path=/roles/1
[54..62] name "active" path=/active
[64..68] boolean true path=/active
[72..81] name "manager" path=/manager
[83..87] null null path=/manager
[91..99] name "logins" path=/logins
[101..105] number "1204" path=/logins
[109..118] name "address" path=/address
[122..128] name "city" path=/address/city
[130..144] string "Oslo, Norway" path=/address/city
[131..135] word "Oslo" path=/address/city
[135..136] punct "," path=/address/city
[137..143] word "Norway" path=/address/city
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::lens::{parse, read};

let text = br#"{
  "user": "anna",
  "roles": ["admin", "editor"],
  "active": true,
  "manager": null,
  "logins": 1204,
  "address": { "city": "Oslo, Norway" }
}
"#;
let file = read(text, &parse("json").expect("a lens")).expect("a JSON file");
let find = |pattern: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("a pattern");
    let found = scan_reading(&pattern, &file).expect("a pattern for JSON");
    found.iter().map(|m| String::from_utf8_lossy(&file.bytes[m.range()]).into_owned()).collect()
};
assert_eq!(find(r"\{string}{:Oslo*}"), [r#""Oslo, Norway""#]);
assert_eq!(find(r"\{name}{=logins} \{number}"), [r#""logins": 1204"#]);
assert_eq!(find(r"\{member}{path=/address/city}"), [r#""city": "Oslo, Norway""#]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> tokens = trex.tokens(path="account.json")
>>> [(t.path, t.value) for t in tokens if t.kind in ("string", "number", "boolean")]
[('/user', 'anna'), ('/roles/0', 'admin'), ('/roles/1', 'editor'), ('/active', 'true'), ('/logins', 1204), ('/address/city', 'Oslo, Norway')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $tokens = Get-TrexToken -Path ./account.json
PS> $tokens | Where-Object { $_.Kind -in 'string', 'number', 'boolean' } | Select-Object Path, Value

Path          Value
----          -----
/user         anna
/roles/0      admin
/roles/1      editor
/active       true
/logins       1204
/address/city Oslo, Norway
```
{{< /tab >}}
{{< /tabs >}}

A text in quotes gives a `string` token for the whole text, and then a token for each word in it. The patterns below run
in Rust. For the other tools, see [Which tools use these patterns](../#which-tools-use-these-patterns).

## Names and values

| Pattern | What it matches | In this file |
|---|---|---|
| `\{name}{=city}` | A name. | `"city"` |
| `\{string}{=anna}` | A text in quotes, compared as a whole. | `"anna"` |
| `\{string}{:Oslo*}` | A text with a free part. | `"Oslo, Norway"` |
| `\{string}{len>6}` | A text with more than 6 characters. | `"Oslo, Norway"` |
| `"Norway"` | A word inside a text. | `Norway` |
| `\{number}{>1000}` | A number, also one inside a text. `\N` is the same. | `1204` |
| `\{boolean}{=true}` | `true` or `false`. | `true` |
| `\{null}` | An empty value. | `null` |
| `\{name}{=logins} \{number}` | A name and then its value. | `"logins": 1204` |

## Supertokens

A supertoken is a group of tokens that TREX reads as one unit:

| Pattern | What it matches | In this file |
|---|---|---|
| `\{member}{name=city}` | A name with its value. | `"city": "Oslo, Norway"` |
| `\{member}{path=/address/city}` | The member at this path. | `"city": "Oslo, Norway"` |
| `\{member}{type=array}` | A member whose value is a list. | `roles` |
| `\{object}{keys=1}` | An object with one name. | The value of `address`. |
| `\{array}{len=2}` | A list with two values. | The value of `roles`. |

These conditions compare the values of a supertoken:

| Condition | Supertokens | What it compares |
|---|---|---|
| `name` | `member` | The name, without its quotes. |
| `type` | `member` | The kind of the value: `object`, `array`, `string`, `number`, `boolean` or `null`. |
| `path` | All | The path, such as `/address/city`. An entry of a list has its number, from 0: `/roles/1`. |
| `len` | `object`, `array` | The number of values. |
| `len` | `member` | The number of characters in the name. |
| `keys` | `object` | The number of different names. |
| `depth` | All | The number of objects and lists around it. A member at the top has 1. |
| `bytes` | All | The number of bytes in the file. |

A member has no condition for its value. Write its name and then the value, as in `\{name}{=logins} \{number}{>1000}`.

## JSON Lines

A JSON Lines file has one JSON text on each line, and many programs write their logs in this format. Each line is a
`record`, and a path starts with the number of the line. This example finds the requests that took more than one second:

```console
$ cat requests.jsonl
{"id": 41, "path": "/cart", "ms": 38}
{"id": 42, "path": "/checkout", "ms": 1870}
{"id": 43, "path": "/cart", "ms": 41}
{"id": 44, "path": "/checkout", "ms": 2210}
{"id": 45, "path": "/pay", "ms": 72}
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '"\"ms\"" ":" \N{>1000}' requests.jsonl
{"id": 42, "path": "/checkout", "ms": 1870}
{"id": 44, "path": "/checkout", "ms": 2210}
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::lens::{parse, read};

let text = br#"{"id": 41, "path": "/cart", "ms": 38}
{"id": 42, "path": "/checkout", "ms": 1870}
{"id": 43, "path": "/cart", "ms": 41}
{"id": 44, "path": "/checkout", "ms": 2210}
{"id": 45, "path": "/pay", "ms": 72}
"#;
let file = read(text, &parse("jsonl").expect("a lens")).expect("a JSON Lines file");
let slow = trex::parse(r"\{name}{=ms} \{number}{>1000}").expect("a pattern");
let found = scan_reading(&slow, &file).expect("a pattern for JSON");
let found: Vec<_> = found.iter().map(|m| String::from_utf8_lossy(&file.bytes[m.range()])).collect();
assert_eq!(found, [r#""ms": 1870"#, r#""ms": 2210"#]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> tokens = trex.tokens(path="requests.jsonl")
>>> [(t.path, t.value) for t in tokens if t.path.endswith("/ms") and t.kind == "number" and t.value > 1000]
[('/2/ms', 1870), ('/4/ms', 2210)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $tokens = Get-TrexToken -Path ./requests.jsonl
PS> $tokens | Where-Object { $_.Path -like '*/ms' -and $_.Kind -eq 'number' -and $_.Value -gt 1000 } | Select-Object Path, Value

Path  Value
----  -----
/2/ms  1870
/4/ms  2210
```
{{< /tab >}}
{{< /tabs >}}

The default command reads the file as text and prints the whole line. For text, a name is written with its quotes:
`"\"ms\""`.

| Pattern | What it matches | In this file |
|---|---|---|
| `\{record}{line=2}` | The record on line 2. | The request with the number 42. |
| `\{record}{len=3}` | A record with three values. | All five lines. |
| `\{member}{path=/2/ms}` | A member of the record on line 2. | `"ms": 1870` |
| `\{record}{type=text}` | A line that is not correct JSON, such as a line that was cut. | None. |

## Rules

| Case | What TREX does |
|---|---|
| The file has an error, such as a missing bracket | It reads the file as plain text, without paths. |
| At least nine of ten lines are correct JSON | It reads the file as JSON Lines. |
| Fewer lines are correct | It reads the file as plain text. The lens `jsonl` reads it as JSON Lines. |
| A text has an escape, such as `\"` or `\u00e9` | A condition compares the real character. |
| An object or a list is empty | It has no token, so no pattern matches it. |

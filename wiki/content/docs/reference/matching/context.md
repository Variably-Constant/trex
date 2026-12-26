---
title: Context
linkTitle: Context
weight: 2
---

Context is the text around a match. TREX can print a number of lines, or the whole block or record that the match is in.

## A number of lines

| Command line | Python | PowerShell | Prints |
|---|---|---|---|
| `-A N` | `after=N` | `-Context 0, N` | N lines after the match. |
| `-B N` | `before=N` | `-Context N, 0` | N lines before the match. |
| `-C N` | `context=N` | `-Context N` | N lines before and after the match. |

```console
$ cat access.log
10.0.0.5 GET /index.html 200 5120
10.0.0.7 GET /login 302 0
10.0.1.9 GET /missing 404 312
10.0.0.5 POST /login 200 88
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"404"' access.log -C 1
2-10.0.0.7 GET /login 302 0
3:23: "404"
4-10.0.0.5 POST /login 200 88
```

A colon comes after the line number of a match, and a dash after the number of another line. `--` separates two groups of
lines with a gap between them.
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::LineIndex;
use trex::report::{Context, grep_lines};

let log = b"10.0.0.5 GET /index.html 200 5120
10.0.0.7 GET /login 302 0
10.0.1.9 GET /missing 404 312
10.0.0.5 POST /login 200 88
";
let pattern = trex::parse(r#""404""#).expect("valid pattern");
let found = trex::captures(&pattern, log, &trex::scan(&pattern, log));
let index = LineIndex::new(log);
let context = Context { before: 1, after: 1, record: None, entries: None };
let lines = grep_lines(log, &found, &index, &context, false, None).expect("the lines are read");
let numbers: Vec<(usize, bool)> = lines.iter().map(|l| (l.line + 1, l.selected)).collect();
assert_eq!(numbers, [(2, false), (3, true), (4, false)]);
```

`selected` is true for a line with a match.
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> pattern = trex.Pattern('"404"')
>>> for line in pattern.grep(path="access.log", context=1):
...     print(line.number, line.is_match, line.text)
2 False 10.0.0.7 GET /login 302 0
3 True 10.0.1.9 GET /missing 404 312
4 False 10.0.0.5 POST /login 200 88
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"404"' -Path ./access.log -Context 1 | Format-List LineNumber, Text, PreContext, PostContext

LineNumber  : 3
Text        : 404
PreContext  : {10.0.0.7 GET /login 302 0}
PostContext : {10.0.0.5 POST /login 200 88}
```
{{< /tab >}}
{{< /tabs >}}

## A whole block or record

In place of a number, write the name of a unit. TREX then prints the whole unit that the match is in:

| Name | Prints |
|---|---|
| `block` | The innermost pair of brackets around the match, with everything between them. |
| `paragraph` | The lines between two empty lines. |
| `unit` | The [supertoken](../../pattern-syntax/structures/#supertokens), which is a group of tokens such as a function call. |
| `record` | The record that `--record`, `--record-start` or `--record-span` describes. |

All other [record units](../../records/record-units/) also work.

```console
$ cat body.txt
header line
fn outer(a) {
  let v = inner(a, 42);
  return 99;
}
trailer line
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"99"' body.txt -C block
2-fn outer(a) {
3-  let v = inner(a, 42);
4:10: "99"
5-}

$ trex scan '"42"' body.txt -C block
3:20: "42"
```

`-C` prints the whole unit. `-B` prints it from its start to the match, and `-A` from the match to its end. A name and a
number can be used together:

```console
$ trex scan '"99"' body.txt -B 1 -A block
3-  let v = inner(a, 42);
4:10: "99"
5-}
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::LineIndex;
use trex::records::RecordUnit;
use trex::report::{Context, grep_lines};

let body = b"header line\nfn outer(a) {\n  let v = inner(a, 42);\n  return 99;\n}\ntrailer line\n";
let pattern = trex::parse(r#""99""#).expect("valid pattern");
let found = trex::captures(&pattern, body, &trex::scan(&pattern, body));
let index = LineIndex::new(body);
let context = Context { before: 0, after: 0, record: Some((&RecordUnit::Block, true, true)), entries: None };
let lines = grep_lines(body, &found, &index, &context, false, None).expect("the lines are read");
let numbers: Vec<usize> = lines.iter().map(|l| l.line + 1).collect();
assert_eq!(numbers, [2, 3, 4, 5]);
```

The two `true` values choose the lines before the match and the lines after it.
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> body = open("body.txt").read()
>>> [line.number for line in trex.Pattern('"99"').grep(body, context="block")]
[2, 3, 4, 5]
>>> [line.number for line in trex.Pattern('"99"').grep(body, before=1, after="block")]
[3, 4, 5]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"99"' -Path ./body.txt -Context block | Format-List LineNumber, Text, PreContext, PostContext

LineNumber  : 4
Text        : 99
PreContext  : {fn outer(a) {,   let v = inner(a, 42);}
PostContext : {}}
```
{{< /tab >}}
{{< /tabs >}}

The block of `99` is the body of `outer`. The block of `42` is only the call `inner(a, 42)`, which is on one line. If a
match is in no unit of this kind, TREX prints only the line of the match.

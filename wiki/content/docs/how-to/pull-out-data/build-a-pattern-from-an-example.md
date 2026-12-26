---
title: Build a pattern from an example
linkTitle: Build a pattern from an example
weight: 3
aliases:
  - /docs/how-to/build-and-reuse-a-pattern/
---

You need the same values from a log every day. TREX can write the pattern for them: you mark the values
in one or two lines, and it compares these lines with the rest of the log. This guide builds a pattern
for the log of a mail server, saves it, and uses it on the next log.

## The log

```console
$ cat mail.log
2026-03-02 09:14:02 mx1 delivered from=ann@y.org to=bob@x.com size=4812
2026-03-02 09:15:40 mx1 delivered from=eve@x.com to=kim@y.org size=120399
2026-03-02 09:16:05 mx2 bounced from=ted@z.net to=old@x.com reason="no such user"
2026-03-02 09:17:31 mx2 delivered from=kim@y.org to=ann@y.org size=733
2026-03-02 09:18:02 mx1 bounced from=ann@y.org to=max@z.net reason="mailbox full"
```

The lines have two layouts. A delivered message has a size, and a bounced message has a reason.

## Mark the values that you need

Copy one line of each layout into a file. Put `{name:` and `}` around each value:

```console
$ cat marks.txt
2026-03-02 09:14:02 mx1 {result:delivered} from=ann@y.org to={to:bob@x.com} size={size:4812}
2026-03-02 09:16:05 mx2 {result:bounced} from=ted@z.net to={to:old@x.com} reason={reason:"no such user"}
```

Then give TREX the marked lines and the log:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex infer --marks marks.txt -f mail.log
pattern  ^ \T \W (\W):result "from" "=" \E "to" "=" (\E):to "size" "=" (\N):size ~<($ .) | ^ \T \W (\W):result "from" "=" \E "to" "=" (\E):to "reason" "=" (\Q):reason ~<($ .)
format   ${result}\t${to}\t${size}\t${reason}

shape  lines  reads
1      1 3-4  result to size marked; no reason
2      2 5    result to reason marked; no size

line  shape  result     to         size    reason          text
1     1      delivered  bob@x.com  4812    -               2026-03-02 09:14:02 mx1 delivered from=ann@y.org to=bob@x.com size=4812
2     2      bounced    old@x.com  -       "no such user"  2026-03-02 09:16:05 mx2 bounced from=ted@z.net to=old@x.com reason="no such user"
3     1      delivered  kim@y.org  120399  -               2026-03-02 09:15:40 mx1 delivered from=eve@x.com to=kim@y.org size=120399
4     1      delivered  ann@y.org  733     -               2026-03-02 09:17:31 mx2 delivered from=kim@y.org to=ann@y.org size=733
5     2      bounced    max@z.net  -       "mailbox full"  2026-03-02 09:18:02 mx1 bounced from=ann@y.org to=max@z.net reason="mailbox full"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::infer::build::{Mint, Spec, build};

let marks = r#"2026-03-02 09:14:02 mx1 {result:delivered} from=ann@y.org to={to:bob@x.com} size={size:4812}
2026-03-02 09:16:05 mx2 {result:bounced} from=ted@z.net to={to:old@x.com} reason={reason:"no such user"}
"#;
let log = r#"2026-03-02 09:14:02 mx1 delivered from=ann@y.org to=bob@x.com size=4812
2026-03-02 09:15:40 mx1 delivered from=eve@x.com to=kim@y.org size=120399
2026-03-02 09:16:05 mx2 bounced from=ted@z.net to=old@x.com reason="no such user"
2026-03-02 09:17:31 mx2 delivered from=kim@y.org to=ann@y.org size=733
2026-03-02 09:18:02 mx1 bounced from=ann@y.org to=max@z.net reason="mailbox full"
"#;
let marked = trex::infer::marks::parse_lines(marks).expect("valid marks");
let lines: Vec<String> = log.lines().map(String::from).collect();
let shapes = trex::ShapeSet::new();
let spec = Spec { lines: &lines, marked: &marked, hints: &[], counters: &[], shapes: &shapes, unanchored: false, mint: Mint::Inline };
let built = build(&spec).expect("a pattern");
let names: Vec<&str> = built.fields.iter().map(|field| field.name.as_str()).collect();
assert_eq!(names, ["result", "to", "size", "reason"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> marks = open("marks.txt").read().splitlines()
>>> log = open("mail.log").read().splitlines()
>>> built = trex.infer(log, marked=marks)
>>> for row in built.rows:
...     print(*row["values"].values())
delivered bob@x.com 4812 None
bounced old@x.com None "no such user"
delivered kim@y.org 120399 None
delivered ann@y.org 733 None
bounced max@z.net None "mailbox full"
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $built = Get-Content ./mail.log | ConvertTo-TrexPattern -Marked (Get-Content ./marks.txt)
PS> Get-Content ./mail.log | ConvertFrom-TrexText $built

result    to        size   reason
------    --        ----   ------
delivered bob@x.com 4812
delivered kim@y.org 120399
bounced   old@x.com        "no such user"
delivered ann@y.org 733
bounced   max@z.net        "mailbox full"
```
{{< /tab >}}
{{< /tabs >}}

## Check the result

The command prints a report with three parts:

| Part | What it shows |
|---|---|
| `pattern` | The pattern that TREX wrote. |
| `shape` | Each layout, and the lines that have it. |
| `line` | The values that the pattern takes from each line. |

Read the last part first. Each row must have the right value in each column. The marked lines are part of
the list, and a dash means that the line has no such value.

## How TREX writes the pattern

TREX compares the lines of one layout, token by token:

| In the lines | In the pattern |
|---|---|
| The same text in every line, such as `from=` | The text: `"from" "="` |
| Different values of one kind, such as `4812` and `733` | The kind: `\N` |
| A marked value | The kind and your name: `(\N):size` |
| The end of the line | `~<($ .)` |

So TREX needs at least two lines of each layout. With only one line, nothing shows which parts change.

## Save the pattern and use it again

A pattern file stores a pattern under a name. `--lib-file` prints the text of such a file, and `> mail.trex`
saves it:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex infer --marks marks.txt -f mail.log --lib-file > mail.trex
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::infer::build::{Mint, Spec, build};

let marks = r#"2026-03-02 09:14:02 mx1 {result:delivered} from=ann@y.org to={to:bob@x.com} size={size:4812}
2026-03-02 09:16:05 mx2 {result:bounced} from=ted@z.net to={to:old@x.com} reason={reason:"no such user"}
"#;
let log = r#"2026-03-02 09:14:02 mx1 delivered from=ann@y.org to=bob@x.com size=4812
2026-03-02 09:15:40 mx1 delivered from=eve@x.com to=kim@y.org size=120399
2026-03-02 09:16:05 mx2 bounced from=ted@z.net to=old@x.com reason="no such user"
2026-03-02 09:17:31 mx2 delivered from=kim@y.org to=ann@y.org size=733
2026-03-02 09:18:02 mx1 bounced from=ann@y.org to=max@z.net reason="mailbox full"
"#;
let marked = trex::infer::marks::parse_lines(marks).expect("valid marks");
let lines: Vec<String> = log.lines().map(String::from).collect();
let shapes = trex::ShapeSet::new();
let spec = Spec { lines: &lines, marked: &marked, hints: &[], counters: &[], shapes: &shapes, unanchored: false, mint: Mint::Inline };
let file = build(&spec).expect("a pattern").file();
assert!(file.contains("fields extract {result} {to} {size} {reason}"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> with open("mail.trex", "w") as file:
...     _ = file.write(built.file)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $built.File | Set-Content ./mail.trex
```
{{< /tab >}}
{{< /tabs >}}

These are the patterns in the file:

```console
$ cat mail.trex
let extract_1 = ^ \T \W (\W):result "from" "=" \E "to" "=" (\E):to "size" "=" (\N):size ~<($ .)
let extract_2 = ^ \T \W (\W):result "from" "=" \E "to" "=" (\E):to "reason" "=" (\Q):reason ~<($ .)
let extract = \{extract_1} | \{extract_2}
fields extract {result} {to} {size} {reason}
```

`extract` is the name of the whole pattern. This is the log of the next day:

```console
$ cat today.log
2026-03-03 08:01:12 mx1 delivered from=bob@x.com to=ann@y.org size=2048
2026-03-03 08:02:55 mx2 bounced from=ann@y.org to=old@x.com reason="no such user"
2026-03-03 08:03:10 mx2 deferred from=eve@x.com to=ted@z.net retry=300s
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{extract}' --lib mail.trex today.log --fields
record  lines  result     to         size  reason
1       1      delivered  ann@y.org  2048  -
2       2      bounced    old@x.com  -     "no such user"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let file = r#"let extract_1 = ^ \T \W (\W):result "from" "=" \E "to" "=" (\E):to "size" "=" (\N):size ~<($ .)
let extract_2 = ^ \T \W (\W):result "from" "=" \E "to" "=" (\E):to "reason" "=" (\Q):reason ~<($ .)
let extract = \{extract_1} | \{extract_2}
fields extract {result} {to} {size} {reason}
"#;
let log = r#"2026-03-03 08:01:12 mx1 delivered from=bob@x.com to=ann@y.org size=2048
2026-03-03 08:02:55 mx2 bounced from=ann@y.org to=old@x.com reason="no such user"
2026-03-03 08:03:10 mx2 deferred from=eve@x.com to=ted@z.net retry=300s
"#;
let mut names = trex::ShapeSet::new();
names.declare_text(file).expect("valid declarations");
let mail = trex::parser::parse_with_shapes(r"\{extract}", &names).expect("valid pattern");
let spans = trex::scan_with_shapes(&mail, log.as_bytes(), &names);
let found = trex::captures_with_shapes(&mail, log.as_bytes(), &names, &spans);
let results: Vec<&[u8]> = found.iter().filter_map(|m| m.group("result", log.as_bytes())).collect();
assert_eq!(results, [&b"delivered"[..], b"bounced"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> mail = trex.Pattern(r"\{extract}", lib="mail.trex")
>>> for record in mail.records(open("today.log").read()):
...     print(record["values"])
{'result': 'delivered', 'to': 'ann@y.org', 'size': '2048', 'reason': None}
{'result': 'bounced', 'to': 'old@x.com', 'size': None, 'reason': '"no such user"'}
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Import-TrexAtom ./mail.trex
PS> Get-Content ./today.log | ConvertFrom-TrexText '\{extract}'

result    to        size reason
------    --        ---- ------
delivered ann@y.org 2048
bounced   old@x.com      "no such user"
```
{{< /tab >}}
{{< /tabs >}}

## A second example: a pattern for text like this

Without marks, TREX writes a pattern that finds all text like your examples. `--not` is an example that
the pattern must not find:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex infer 'GET /index.html 200' 'GET /login 204' --not 'GET /old 500'
"GET" \L \N{200..299}
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = trex::infer::infer_against(&[b"GET /index.html 200", b"GET /login 204"], &[b"GET /old 500"]).expect("a pattern");
assert_eq!(found.pattern(), r#""GET" \L \N{200..299}"#);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> print(trex.infer(["GET /index.html 200", "GET /login 204"], against=["GET /old 500"]))
"GET" \L \N{200..299}
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> ConvertTo-TrexPattern 'GET /index.html 200', 'GET /login 204' -NotExample 'GET /old 500'
"GET" \L \N{200..299}
```
{{< /tab >}}
{{< /tabs >}}

`"GET"` is the same in both examples, `\L` is a path, and `\N{200..299}` leaves out the 500. This is also
a quick way to learn how a TREX pattern is written.

## Common mistakes

### A value is in the wrong column

This happens when you mark only one of the layouts. TREX then looks for the size in the bounced lines
too, and takes the reason. Mark one line of each layout.

### The pattern contains a time or an address

There was only one line of that layout, so TREX used its text as it is. Add another line of the same
layout to the log or to the examples.

### Lines are missing from the table

The log has a layout that was not in the examples. In `today.log`, the `deferred` line is such a line.
Print the lines that the pattern does not match:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan -v '\{extract}' --lib mail.trex today.log
2026-03-03 08:03:10 mx2 deferred from=eve@x.com to=ted@z.net retry=300s
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let file = r#"let extract_1 = ^ \T \W (\W):result "from" "=" \E "to" "=" (\E):to "size" "=" (\N):size ~<($ .)
let extract_2 = ^ \T \W (\W):result "from" "=" \E "to" "=" (\E):to "reason" "=" (\Q):reason ~<($ .)
let extract = \{extract_1} | \{extract_2}
fields extract {result} {to} {size} {reason}
"#;
let log = r#"2026-03-03 08:01:12 mx1 delivered from=bob@x.com to=ann@y.org size=2048
2026-03-03 08:02:55 mx2 bounced from=ann@y.org to=old@x.com reason="no such user"
2026-03-03 08:03:10 mx2 deferred from=eve@x.com to=ted@z.net retry=300s
"#;
let mut names = trex::ShapeSet::new();
names.declare_text(file).expect("valid declarations");
let mail = trex::parser::parse_with_shapes(r"\{extract}", &names).expect("valid pattern");
let left: Vec<&str> = log.lines().filter(|line| trex::scan_with_shapes(&mail, line.as_bytes(), &names).is_empty()).collect();
assert_eq!(left, ["2026-03-03 08:03:10 mx2 deferred from=eve@x.com to=ted@z.net retry=300s"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in mail.grep(path="today.log", invert=True):
...     print(line.text)
2026-03-03 08:03:10 mx2 deferred from=eve@x.com to=ted@z.net retry=300s
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Select-TrexMatch '\{extract}' -Path ./today.log -NotMatch).Text
2026-03-03 08:03:10 mx2 deferred from=eve@x.com to=ted@z.net retry=300s
```
{{< /tab >}}
{{< /tabs >}}

Add these lines to the examples and build the pattern again.

## Next steps

- [Extract fields](../extract-fields/) explains the parts of such a pattern.
- [Test your declarations](../../teach-trex-your-formats/test-your-declarations/) checks a pattern file each time you change it.
- [A pattern that extracts fields](../../../reference/building-patterns/marked-values/) in the reference covers lists and records of several lines.

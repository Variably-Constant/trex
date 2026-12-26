---
title: Replacements from a function
linkTitle: Replacements from a function
weight: 2
---

A template can only copy parts of a match. In Rust, Python and PowerShell, a function can calculate the new text. This
example writes all durations of a log in milliseconds:

```console
$ cat times.log
GET /cart took 2s
GET /pay took 1450ms
GET /orders took 1m30s
```

{{< tabs >}}
{{< tab name="Rust" >}}
```rust
use trex::typed::TypedValue;

let text = b"GET /cart took 2s\nGET /pay took 1450ms\nGET /orders took 1m30s\n";
let pattern = trex::parse(r"\R:time").expect("valid pattern");
let changed = trex::rewrite_with(&pattern, text, |found| match found.value("time") {
    Some(TypedValue::Num(nanoseconds)) => format!("{}ms", nanoseconds.as_f64().expect("a number") / 1e6),
    _ => found.text().into_owned(),
});
assert_eq!(changed, b"GET /cart took 2000ms\nGET /pay took 1450ms\nGET /orders took 90000ms\n");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> text = open("times.log").read()
>>> changed = trex.Pattern(r"\R:time").rewrite(lambda m: f'{m.value("time", unit="ms")}ms', text)
>>> print(changed, end="")
GET /cart took 2000ms
GET /pay took 1450ms
GET /orders took 90000ms
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Edit-TrexText '\R:time' -ScriptBlock { '{0}ms' -f $_.Groups[0].Value.TotalMilliseconds } -Path ./times.log
GET /cart took 2000ms
GET /pay took 1450ms
GET /orders took 90000ms
```
{{< /tab >}}
{{< /tabs >}}

TREX calls the function for each match and writes the result in the place of the match.

| Language | What the function gets | How it reads a value |
|---|---|---|
| Rust | A `Matched` | `get("mail:domain")` for the text, `value("time")` for the typed value. |
| Python | A `Match` | `m["mail:domain"]` for the text, `m.value("time")` for the typed value. |
| PowerShell | A `Trex.Match` in `$_` | `$_.Captures.mail` for the text, `$_.Groups[0].Value` for the typed value of the first name. |

- `get` in Rust and `m[...]` in Python accept the same names and parts as a [template](../templates/).
- A typed duration is in nanoseconds, and a typed size in bytes. In Python, `unit=` gives another unit, and in PowerShell a
  duration is a `TimeSpan`.
- In Python, the function returns `str` for a text, and `bytes` for bytes.
- In PowerShell, the last output of the script block is the new text.

This example adds a number to each address, which a template cannot do:

{{< tabs >}}
{{< tab name="Rust" >}}
```rust
let pattern = trex::parse(r"\E:mail").expect("valid pattern");
let mut count = 0;
let changed = trex::rewrite_with(&pattern, b"ann@example.com, ben@example.org", |found| {
    count += 1;
    format!("{count}:{}", found.get("mail:user").expect("a part of an address"))
});
assert_eq!(changed, b"1:ann, 2:ben");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> from itertools import count
>>> number = count(1)
>>> trex.Pattern(r"\E:mail").rewrite(lambda m: f'{next(number)}:{m["mail:user"]}', "ann@example.com, ben@example.org")
'1:ann, 2:ben'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $script:number = 0
PS> 'ann@example.com, ben@example.org' | Edit-TrexText '\E:mail' -ScriptBlock { $script:number++; '{0}:{1}' -f $script:number, $_.Captures.mail.Split('@')[0] }
1:ann, 2:ben
```
{{< /tab >}}
{{< /tabs >}}

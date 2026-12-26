---
title: A pattern from examples
linkTitle: A pattern from examples
weight: 2
---

`trex infer` writes a pattern that fits every example. It needs at least two examples:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex infer '10.0.0.1 GET /index.html status 200 12ms' '10.0.0.2 POST /login status 302 40ms'
\I \W \L "status" \N \R
$ trex infer 'disk failure on sda' 'disk failed sda'
"disk" \W{1,2} "sda"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::infer::infer;

let requests = infer(&[
    b"10.0.0.1 GET /index.html status 200 12ms",
    b"10.0.0.2 POST /login status 302 40ms",
]);
assert_eq!(requests.expect("a pattern").pattern(), r#"\I \W \L "status" \N \R"#);
let disks = infer(&[b"disk failure on sda", b"disk failed sda"]);
assert_eq!(disks.expect("a pattern").pattern(), r#""disk" \W{1,2} "sda""#);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> print(trex.infer(["10.0.0.1 GET /index.html status 200 12ms", "10.0.0.2 POST /login status 302 40ms"]))
\I \W \L "status" \N \R
>>> print(trex.infer(["disk failure on sda", "disk failed sda"]))
"disk" \W{1,2} "sda"
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> ConvertTo-TrexPattern '10.0.0.1 GET /index.html status 200 12ms', '10.0.0.2 POST /login status 302 40ms'
\I \W \L "status" \N \R

PS> ConvertTo-TrexPattern 'disk failure on sda', 'disk failed sda'
"disk" \W{1,2} "sda"
```
{{< /tab >}}
{{< /tabs >}}

TREX compares the examples token by token, and tests the result with every example:

| In the examples | In the pattern | Example |
|---|---|---|
| The same text | The text. | `"status"` |
| Different texts of one kind | The kind. | `\N` |
| Tokens of different kinds | Every kind that occurs. | `[\N \W]` |
| A different number of tokens of one kind | The kind, with the smallest and the largest number. | `\W{1,2}` |
| A token that only some examples have | The token with `?`. | `\W?` |
| Texts that differ only in case, or in the form of the same value | One text, and [what TREX ignores](../../pattern-syntax/comparisons/). | `(?orbit:case "get")` |

## Examples that must not match

`--not` gives an example that the pattern must not match. TREX then adds a range to a value:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex infer 'code 200' 'code 204' --not 'code 500'
"code" \N{200..299}
$ trex infer 'code 200' 'code 204' --not 'code 201'
trex infer: the inferred pattern `"code" \N` still matches counter-example 1; nothing the examples have in common distinguishes them
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::infer::infer_against;

let codes: [&[u8]; 2] = [b"code 200", b"code 204"];
assert_eq!(infer_against(&codes, &[b"code 500"]).expect("a pattern").pattern(), r#""code" \N{200..299}"#);
assert!(infer_against(&codes, &[b"code 201"]).is_err());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> print(trex.infer(["code 200", "code 204"], against=["code 500"]))
"code" \N{200..299}
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> ConvertTo-TrexPattern 'code 200', 'code 204' -NotExample 'code 500'
"code" \N{200..299}
```
{{< /tab >}}
{{< /tabs >}}

The second command prints an error, because no simple range has 200 and 204 and leaves out 201. These kinds can have a
range:

| Kind | Range | Example |
|---|---|---|
| Number | Up to the next round number. | `\N{200..299}` |
| Address | The smallest network with all examples. | `\I{in:10.0.0.0/20}` |
| Time | The year, the month, the day or the hour of all examples. | `\T{year=2026,month=3}` |
| Version | The same major version, or also the same minor one. | `\V{major=1}` |

## Whole lines

`--anchored` writes a pattern that matches only a whole line:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex infer 'user bob logged in' 'user amy logged in' --anchored
^ "user" \W "logged" $ "in"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let written = trex::infer::infer(&[b"user bob logged in", b"user amy logged in"]).expect("a pattern");
assert_eq!(written.anchored(), r#"^ "user" \W "logged" $ "in""#);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> print(trex.infer(["user bob logged in", "user amy logged in"], anchored=True))
^ "user" \W "logged" $ "in"
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> ConvertTo-TrexPattern 'user bob logged in', 'user amy logged in' -Anchored
^ "user" \W "logged" $ "in"
```
{{< /tab >}}
{{< /tabs >}}

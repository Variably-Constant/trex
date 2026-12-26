---
title: Rewriting
linkTitle: Rewriting
weight: 35
---

A rewrite replaces each match with a new text, which can contain parts of the match. This example changes settings to the
format of JSON:

```console
$ cat settings.conf
port = 8080
workers = 4
timeout = 30
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite '\W:name "=" \N:value' '"${name}": ${value},' settings.conf
"port": 8080,
"workers": 4,
"timeout": 30,
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{Template, parse, rewrite};

let pattern = parse(r#"\W:name "=" \N:value"#).expect("valid pattern");
let template = Template::parse(r#""${name}": ${value},"#, &pattern.capture_names()).expect("valid template");
let changed = rewrite(&pattern, &template, b"port = 8080\nworkers = 4\ntimeout = 30\n");
assert_eq!(changed, b"\"port\": 8080,\n\"workers\": 4,\n\"timeout\": 30,\n");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> settings = open("settings.conf").read()
>>> print(trex.Pattern(r'\W:name "=" \N:value').rewrite('"${name}": ${value},', settings), end="")
"port": 8080,
"workers": 4,
"timeout": 30,
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Edit-TrexText '\W:name "=" \N:value' '"${name}": ${value},' -Path ./settings.conf
"port": 8080,
"workers": 4,
"timeout": 30,
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `\W:name` | Matches a word and saves it as `name`. |
| `"="` | Matches the sign between the two values. |
| `\N:value` | Matches a number and saves it as `value`. |
| `"${name}": ${value},` | Is the new text. `${name}` and `${value}` are replaced by the saved values. |

The result is printed, and the file does not change.

| Page | Contents |
|---|---|
| [Templates](templates/) | The forms of the new text, and the parts of each kind of value. |
| [Replacements from a function](functions/) | New texts that your program calculates. |
| [Files](files/) | Showing and writing the changes in many files. |
| [Review](review/) | Accepting or refusing each change. |

To hide values, use a [redaction](../redaction/).

## Only the first matches

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite '\N' 'N' --text '1 2 3 4' -m 2
N N 3 4
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let pattern = trex::parse(r"\N").expect("valid pattern");
let template = trex::Template::parse("N", &pattern.capture_names()).expect("valid template");
assert_eq!(trex::rewrite_n(&pattern, &template, b"1 2 3 4", 2), b"N N 3 4");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r"\N").rewrite_n("N", "1 2 3 4", 2)
'N N 3 4'
>>> trex.Pattern(r"\N").rewrite_first("N", "1 2 3 4")
'N 2 3 4'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> '1 2 3 4' | Edit-TrexText '\N' 'N' -MaxCount 2
N N 3 4
```
{{< /tab >}}
{{< /tabs >}}

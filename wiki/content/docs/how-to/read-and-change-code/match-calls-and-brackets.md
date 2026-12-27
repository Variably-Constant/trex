---
title: Match calls and brackets
linkTitle: Match calls and brackets
weight: 1
aliases:
  - /docs/how-to/match-balanced-groups/
---

A program should not wait forever for a server, so each call to `fetch` needs a `timeout`. This guide finds
the calls without one. The same patterns work for all text in brackets, such as JSON objects and lists.

## The code

```console
$ cat client.py
def load(url):
    page = fetch(url, timeout=5)
    data = fetch(build(url, "v2"), retries=3)
    log("fetched :)", len(data))
    save(fetch(url, headers=make(token(), lang="en"), timeout=30))
    return fetch(url)
```

Lines 3 and 6 have no timeout.

## A regular expression loses the end of the call

This expression matches `fetch(` and everything up to the next `)`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o 'fetch\(.*?\)' client.py
fetch(url, timeout=5)
fetch(build(url, "v2")
fetch(url, headers=make(token()
fetch(url)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = r#"def load(url):
    page = fetch(url, timeout=5)
    data = fetch(build(url, "v2"), retries=3)
    log("fetched :)", len(data))
    save(fetch(url, headers=make(token(), lang="en"), timeout=30))
    return fetch(url)
"#;
let call = trex::parse_bytes(r"fetch\(.*?\)").expect("valid pattern");
let calls: Vec<&str> = trex::scan(&call, code.as_bytes()).iter().map(|s| &code[s.range()]).collect();
assert_eq!(calls, ["fetch(url, timeout=5)", r#"fetch(build(url, "v2")"#, "fetch(url, headers=make(token()", "fetch(url)"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> code = open("client.py").read()
>>> for m in trex.Pattern(r"fetch\(.*?\)").scan(code):
...     print(m.text)
fetch(url, timeout=5)
fetch(build(url, "v2")
fetch(url, headers=make(token()
fetch(url)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch 'fetch\(.*?\)' -Path ./client.py -Raw
fetch(url, timeout=5)
fetch(build(url, "v2")
fetch(url, headers=make(token()
fetch(url)
```
{{< /tab >}}
{{< /tabs >}}

Two of the four calls are cut off, because they have other calls inside them. With `.*` in place of `.*?`,
the expression goes to the last `)` of the line, and line 5 gets one bracket too many. A regular expression
cannot count which brackets belong together.

## Match the whole call

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o '"fetch" \B(.*)' client.py
fetch(url, timeout=5)
fetch(build(url, "v2"), retries=3)
fetch(url, headers=make(token(), lang="en"), timeout=30)
fetch(url)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = r#"def load(url):
    page = fetch(url, timeout=5)
    data = fetch(build(url, "v2"), retries=3)
    log("fetched :)", len(data))
    save(fetch(url, headers=make(token(), lang="en"), timeout=30))
    return fetch(url)
"#;
let call = trex::parse(r#""fetch" \B(.*)"#).expect("valid pattern");
let calls: Vec<&str> = trex::scan(&call, code.as_bytes()).iter().map(|s| &code[s.range()]).collect();
assert_eq!(calls.len(), 4);
assert_eq!(calls[1], r#"fetch(build(url, "v2"), retries=3)"#);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for m in trex.Pattern(r'"fetch" \B(.*)').scan(code):
...     print(m.text)
fetch(url, timeout=5)
fetch(build(url, "v2"), retries=3)
fetch(url, headers=make(token(), lang="en"), timeout=30)
fetch(url)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"fetch" \B(.*)' -Path ./client.py -Raw
fetch(url, timeout=5)
fetch(build(url, "v2"), retries=3)
fetch(url, headers=make(token(), lang="en"), timeout=30)
fetch(url)
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `"fetch"` | Finds the word `fetch`. |
| `\B(` and `)` | Match two brackets that belong together. |
| `.*` | Is everything between them, also other brackets. |

TREX connects each opening bracket with its closing bracket before it searches. In line 5, it connects the
bracket after `fetch` with the second-to-last bracket of the line. The bracket in `"fetched :)"` is part of
a quoted text, so it is not counted.

## Find the calls without a timeout

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n '"fetch" !~#("timeout") \B(.*)' client.py
3:    data = fetch(build(url, "v2"), retries=3)
6:    return fetch(url)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = r#"def load(url):
    page = fetch(url, timeout=5)
    data = fetch(build(url, "v2"), retries=3)
    log("fetched :)", len(data))
    save(fetch(url, headers=make(token(), lang="en"), timeout=30))
    return fetch(url)
"#;
let call = trex::parse(r#""fetch" !~#("timeout") \B(.*)"#).expect("valid pattern");
let calls: Vec<&str> = trex::scan(&call, code.as_bytes()).iter().map(|s| &code[s.range()]).collect();
assert_eq!(calls, [r#"fetch(build(url, "v2"), retries=3)"#, "fetch(url)"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r'"fetch" !~#("timeout") \B(.*)').scan(code)]
['fetch(build(url, "v2"), retries=3)', 'fetch(url)']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"fetch" !~#("timeout") \B(.*)' -Path ./client.py | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         3 fetch(build(url, "v2"), retries=3)
         6 fetch(url)
```
{{< /tab >}}
{{< /tabs >}}

`!~#("timeout")` is a condition for the brackets that come next: the word `timeout` must not be anywhere
inside them. Write the condition directly before `\B`.

| Condition | The brackets have in them |
|---|---|
| `~#(A)` | A match of `A`. |
| `!~#(A)` | No match of `A`. |
| `~#{3,}(A)` | At least three matches of `A`. |

`A` can be any pattern. This search finds the calls with a timeout of ten seconds or more:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o '"fetch" ~#("timeout" "=" \N{>=10}) \B(.*)' client.py
fetch(url, headers=make(token(), lang="en"), timeout=30)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = r#"def load(url):
    page = fetch(url, timeout=5)
    data = fetch(build(url, "v2"), retries=3)
    log("fetched :)", len(data))
    save(fetch(url, headers=make(token(), lang="en"), timeout=30))
    return fetch(url)
"#;
let long = trex::parse(r#""fetch" ~#("timeout" "=" \N{>=10}) \B(.*)"#).expect("valid pattern");
let calls: Vec<&str> = trex::scan(&long, code.as_bytes()).iter().map(|s| &code[s.range()]).collect();
assert_eq!(calls, [r#"fetch(url, headers=make(token(), lang="en"), timeout=30)"#]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r'"fetch" ~#("timeout" "=" \N{>=10}) \B(.*)').scan(code)]
['fetch(url, headers=make(token(), lang="en"), timeout=30)']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"fetch" ~#("timeout" "=" \N{>=10}) \B(.*)' -Path ./client.py -Raw
fetch(url, headers=make(token(), lang="en"), timeout=30)
```
{{< /tab >}}
{{< /tabs >}}

## Other brackets

| Pattern | What it matches |
|---|---|
| `\B(.*)` | Round brackets and their content. |
| `\B[.*]` | Square brackets and their content. |
| `\B{.*}` | Braces and their content. |
| `@call` | A name and its round brackets, for any function. |
| `@block` | A block in braces. |
| `@nesting` | A pair of any brackets. |

## A second example: a key that appears twice

In JSON, a program usually ignores the first of two equal keys. This server has two hosts, and nobody
notices:

```console
$ cat settings.json
{
  "server": {"host": "10.0.0.7", "port": 8080, "host": "10.0.0.9"},
  "mail": {"host": "10.0.0.8", "port": 25}
}
```

The key `host` is also in the `mail` object, and that is correct. The pattern must find two equal keys in
the same pair of braces:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\B{ [^{}]* \Q::key ":" [^{}]* =key ":" [^{}]* }' settings.json -H
settings.json:2:13: "{\"host\": \"10.0.0.7\", \"port\": 8080, \"host\": \"10.0.0.9\"}"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let settings = r#"{
  "server": {"host": "10.0.0.7", "port": 8080, "host": "10.0.0.9"},
  "mail": {"host": "10.0.0.8", "port": 25}
}
"#;
let twice = trex::parse(r#"\B{ [^{}]* \Q::key ":" [^{}]* =key ":" [^{}]* }"#).expect("valid pattern");
let found: Vec<&str> = trex::scan(&twice, settings.as_bytes()).iter().map(|s| &settings[s.range()]).collect();
assert_eq!(found, [r#"{"host": "10.0.0.7", "port": 8080, "host": "10.0.0.9"}"#]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> twice = trex.Pattern(r'\B{ [^{}]* \Q::key ":" [^{}]* =key ":" [^{}]* }')
>>> [m.text for m in twice.scan(open("settings.json").read())]
['{"host": "10.0.0.7", "port": 8080, "host": "10.0.0.9"}']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\B{ [^{}]* \Q::key ":" [^{}]* =key ":" [^{}]* }' -Path ./settings.json | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         2 {"host": "10.0.0.7", "port": 8080, "host": "10.0.0.9"}
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `\Q::key ":"` | Saves a quoted key under the name `key`. With `::`, the name is valid only inside these braces. |
| `=key ":"` | Finds the same key again. |
| `[^{}]*` | Is any text without other braces. |

## Common mistakes

### A call with several lines is not found

The default command compares one line at a time. For calls that continue on the next line, use `trex scan`, or give the
default command the option `--spans`. In the other languages, search the whole text and not each line:

```console
$ cat long.py
answer = fetch(
    url,
    retries=3,
)
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '"fetch" !~#("timeout") \B(.*)' long.py
trex: no line has a match; to find a match that covers several lines, give --spans
$ trex scan '"fetch" !~#("timeout") \B(.*)' long.py -H
long.py:1:10: "fetch(\n    url,\n    retries=3,\n)"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = "answer = fetch(
    url,
    retries=3,
)
";
let call = trex::parse(r#""fetch" !~#("timeout") \B(.*)"#).expect("valid pattern");
assert_eq!(code.lines().filter(|line| trex::is_match(&call, line.as_bytes())).count(), 0);
assert_eq!(trex::scan(&call, code.as_bytes()).len(), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> call = trex.Pattern(r'"fetch" !~#("timeout") \B(.*)')
>>> long = open("long.py").read()
>>> len([line for line in long.splitlines() if call.scan(line)])
0
>>> len(call.scan(long))
1
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $call = '"fetch" !~#("timeout") \B(.*)'
PS> @(Get-Content -Path ./long.py | Where-Object { Test-TrexMatch $call $_ }).Count
0

PS> @(Select-TrexMatch $call -Path ./long.py).Count
1
```
{{< /tab >}}
{{< /tabs >}}

### A call inside another call is missing

`trex -o '@call' client.py` prints `save(...)` as one match and does not list the `fetch` inside it. After
a match, the search continues behind it. Write the name of the function to find the inner calls.

## Next steps

- [Rename across files](../rename-across-files/) changes the calls that you find.
- [Find deep nesting](../find-deep-nesting/) finds the places with the most brackets inside each other.
- [Saved names](../../../reference/pattern-syntax/saved-names/) in the reference explains `::` and `=`.

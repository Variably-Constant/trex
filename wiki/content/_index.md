---
title: TREX
toc: false
---

TREX searches logs, code, data files and other text. A pattern can be a word, a regular expression, or a kind of value, such as a
duration of more than one second.

## One command for most searches

Write `trex`, then a pattern, then a file or a folder. TREX detects which kind of pattern it is, and prints the lines that match:

```console
$ cat shop.log
2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2.1s from 10.0.0.31
```

```console
$ trex ERROR shop.log
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
$ trex 'ERROR|WARN' shop.log
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:44 WARN POST /order 200 2.1s from 10.0.0.31
$ trex '\R{>1s}' shop.log
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:44 WARN POST /order 200 2.1s from 10.0.0.31
```

| Pattern | Kind of pattern |
|---|---|
| `ERROR` | A word. |
| `ERROR\|WARN` | A regular expression. |
| `\R{>1s}` | A TREX pattern: a duration of more than one second. |

The last search finds `1450ms` and also `2.1s`, because TREX compares the values and not the characters. This is the default command.
[Search with the default command](docs/how-to/search-files/the-default-command/) shows its options.

## What a TREX pattern can do

TREX divides a text into *tokens*, such as words, numbers, times and addresses. A pattern describes these tokens:

| Task | Pattern | Matches |
|---|---|---|
| Compare a value | `\N{500..599}` | A number from 500 to 599. |
| Save a value | `\I:client` | An IP address, and saves it under the name `client`. |
| Match complete brackets | `"fetch" \B` | A call of `fetch` with all brackets inside it. |
| Use a saved value again | `\W:word =word` | A word that is written twice. |
| Find an unusual value | `\W:name "=" \N{>+1:name}` | A number at least ten times as large as the usual one with this name. |

## The same search in your language

TREX is also a library for Rust and Python, and a module for PowerShell. This search prints who waited longer than one second:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\R{>1s}:took "from" \I:client' shop.log --format '${client} waited ${took}'
10.0.0.12 waited 1450ms
10.0.0.31 waited 2.1s
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
";
let slow = trex::parse(r#"\R{>1s}:took "from" \I:client"#).expect("a valid pattern");
let found = trex::captures(&slow, log, &trex::scan(&slow, log));
assert_eq!(found[0].group("client", log), Some(&b"10.0.0.12"[..]));
assert_eq!(found[0].group("took", log), Some(&b"1450ms"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = open("shop.log").read()
>>> for found in trex.Pattern(r'\R{>1s}:took "from" \I:client').scan(log):
...     print(found["client"], "waited", found["took"])
10.0.0.12 waited 1450ms
10.0.0.31 waited 2.1s
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\R{>1s}:took "from" \I:client' -Path ./shop.log -Format '${client} waited ${took}'
10.0.0.12 waited 1450ms
10.0.0.31 waited 2.1s
```
{{< /tab >}}
{{< /tabs >}}

The time for a search grows with the length of the text. No pattern makes it grow exponentially, which some regular expressions do in
other programs. [The engine](docs/explanation/the-engine/) explains why.

## Where to start

| Section | Use it to |
|---|---|
| [Tutorial](docs/tutorial/) | Learn TREX step by step, from the installation to names for your own formats. |
| [Guides](docs/how-to/) | Solve a task, such as a search in a folder, a table from a log, or a mask for private data. |
| [Reference](docs/reference/) | Look up a pattern, an option or a function. |
| [Explanation](docs/explanation/) | Read how TREX works, and how it differs from regular expressions. |

TREX is licensed under MIT.

---
title: Your first patterns
linkTitle: Your first patterns
weight: 20
---

In this chapter, you write patterns for several values in a row, add conditions, and repeat or skip a part of a line. The examples
use the log from the [first chapter](../getting-started/):

```console
$ cat shop.log
2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
```

## See the tokens

TREX first divides a text into tokens. A token is one unit, such as a word, a number or an address. This example prints the tokens
of a line, each with its kind:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --text '08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12'
[0..8] timestamp "08:00:09"
[9..14] word "ERROR"
[15..19] word "POST"
[20..26] path "/order"
[27..30] number "500"
[31..37] duration "1450ms"
[38..42] word "from"
[43..52] ip "10.0.0.12"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let line = "08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12";
let tokens = trex::tokutil::lex_sig(line.as_bytes());
let kinds: Vec<(&str, String)> = tokens.iter().map(|token| (&line[token.span()], token.kind.name().to_string())).collect();
assert_eq!(kinds[0], ("08:00:09", "timestamp".to_string()));
assert_eq!(kinds[5], ("1450ms", "duration".to_string()));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for token in trex.tokens("08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12"):
...     print(token.kind, token.text)
timestamp 08:00:09
word ERROR
word POST
path /order
number 500
duration 1450ms
word from
ip 10.0.0.12
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexToken '08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12' | Format-Table Kind, Text

Kind      Text
----      ----
timestamp 08:00:09
word      ERROR
word      POST
path      /order
number    500
duration  1450ms
word      from
ip        10.0.0.12
```
{{< /tab >}}
{{< /tabs >}}

A pattern has a short name for each kind of token:

| Pattern | Kind of token | Example |
|---|---|---|
| `\W` | Word | `POST` |
| `\N` | Number | `500` |
| `\T` | Time | `08:00:09` |
| `\R` | Duration | `1450ms` |
| `\I` | IP address | `10.0.0.12` |
| `\L` | Path | `/order` |
| `\E` | Email address | `ann@example.com` |
| `\U` | URL | `https://example.com` |
| `\Q` | Text in quotes | `"a text"` |
| `.` | Any token | |

[Tokens](../../reference/pattern-syntax/tokens/) lists the other kinds, such as sizes, versions and money.

## Write tokens in a row

Write the tokens one after another. Text in double quotes matches exactly that text. This pattern is the word `POST`, then a path,
then a number:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o '"POST" \L \N' shop.log
POST /order 500
POST /order 200
POST /order 500
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
";
let post = trex::parse(r#""POST" \L \N"#).expect("a valid pattern");
let found: Vec<&str> = trex::scan(&post, log.as_bytes()).iter().map(|found| &log[found.range()]).collect();
assert_eq!(found, ["POST /order 500", "POST /order 200", "POST /order 500"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> log = open("shop.log").read()
>>> for found in trex.Pattern(r'"POST" \L \N').scan(log):
...     print(found.text)
POST /order 500
POST /order 200
POST /order 500
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"POST" \L \N' -Path ./shop.log -Raw
POST /order 500
POST /order 200
POST /order 500
```
{{< /tab >}}
{{< /tabs >}}

A pattern does not describe the spaces between tokens. The spaces in the pattern only make it easier to read.

## Add a condition

A condition is in braces directly after the token. This pattern finds requests that failed and took more than 1.5 seconds. `500..599`
is a range, and both ends belong to it:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\N{500..599} \R{>1500ms}' shop.log
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
";
let failed = trex::parse(r"\N{500..599} \R{>1500ms}").expect("a valid pattern");
let lines: Vec<&str> = log.lines().filter(|line| trex::is_match(&failed, line.as_bytes())).collect();
assert_eq!(lines, ["2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r"\N{500..599} \R{>1500ms}").grep(log):
...     print(line.text)
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./shop.log | Where-Object { Test-TrexMatch '\N{500..599} \R{>1500ms}' $_ }
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< /tabs >}}

Each kind has conditions that fit its values:

| Pattern | Meaning |
|---|---|
| `\N{>=500}` | A number of 500 or more. |
| `\R{100ms..2s}` | A duration from 100 milliseconds to 2 seconds. |
| `\T{hour=8}` | A time from 08:00 to 08:59. |
| `\I{in:10.0.0.0/28}` | An address from 10.0.0.0 to 10.0.0.15. |

[Conditions on values](../../reference/pattern-syntax/values/) lists them all.

## Choose between tokens

`|` separates two choices. Put them in round brackets if the pattern continues:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o '\W ("/cart" | "/help") \N' shop.log
GET /cart 200
GET /cart 200
GET /help 200
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
";
let pages = trex::parse(r#"\W ("/cart" | "/help") \N"#).expect("a valid pattern");
let found: Vec<&str> = trex::scan(&pages, log.as_bytes()).iter().map(|found| &log[found.range()]).collect();
assert_eq!(found, ["GET /cart 200", "GET /cart 200", "GET /help 200"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for found in trex.Pattern(r'\W ("/cart" | "/help") \N').scan(log):
...     print(found.text)
GET /cart 200
GET /cart 200
GET /help 200
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\W ("/cart" | "/help") \N' -Path ./shop.log -Raw
GET /cart 200
GET /cart 200
GET /help 200
```
{{< /tab >}}
{{< /tabs >}}

## Repeat a token

These signs come after a token or a group:

| Sign | Meaning |
|---|---|
| `+` | Once or more. |
| `*` | Any number of times, also not at all. |
| `?` | Once or not at all. |
| `{2,4}` | Two to four times. |

`\W+` is one or more words in a row, so this match starts at the first word of the line:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o '\W+ \L' shop.log
INFO GET /cart
ERROR POST /order
INFO GET /cart
WARN POST /order
INFO GET /help
ERROR POST /order
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let line = "2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31";
let words = trex::parse(r"\W+ \L").expect("a valid pattern");
let found = trex::scan(&words, line.as_bytes());
assert_eq!(&line[found[0].range()], "WARN POST /order");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for found in trex.Pattern(r"\W+ \L").scan(log):
...     print(found.text)
INFO GET /cart
ERROR POST /order
INFO GET /cart
WARN POST /order
INFO GET /help
ERROR POST /order
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\W+ \L' -Path ./shop.log -Raw
INFO GET /cart
ERROR POST /order
INFO GET /cart
WARN POST /order
INFO GET /help
ERROR POST /order
```
{{< /tab >}}
{{< /tabs >}}

## Skip tokens

`.` is any token, and `.*?` skips as few tokens as possible. This pattern starts at `POST` and ends at the next address:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o '"POST" .*? \I' shop.log
POST /order 500 1450ms from 10.0.0.12
POST /order 200 2100ms from 10.0.0.31
POST /order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
";
let post = trex::parse(r#""POST" .*? \I"#).expect("a valid pattern");
let found: Vec<&str> = trex::scan(&post, log.as_bytes()).iter().map(|found| &log[found.range()]).collect();
assert_eq!(found, [
    "POST /order 500 1450ms from 10.0.0.12",
    "POST /order 200 2100ms from 10.0.0.31",
    "POST /order 500 1800ms from 10.0.0.12",
]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for found in trex.Pattern(r'"POST" .*? \I').scan(log):
...     print(found.text)
POST /order 500 1450ms from 10.0.0.12
POST /order 200 2100ms from 10.0.0.31
POST /order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"POST" .*? \I' -Path ./shop.log -Raw
POST /order 500 1450ms from 10.0.0.12
POST /order 200 2100ms from 10.0.0.31
POST /order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< /tabs >}}

The default command compares each line alone. In the other languages, `.*?` can also skip to a later line if the present line has no
address. [Repetition](../../reference/pattern-syntax/sequences-and-repetition/#repetition) explains how to prevent that.

## Try it

Which addresses made a request for `/order`? Write the pattern yourself, and then compare it with this one:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o '"/order" \N \R "from" \I' shop.log
/order 500 1450ms from 10.0.0.12
/order 200 2100ms from 10.0.0.31
/order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let line = "2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31";
let order = trex::parse(r#""/order" \N \R "from" \I"#).expect("a valid pattern");
let found = trex::scan(&order, line.as_bytes());
assert_eq!(&line[found[0].range()], "/order 200 2100ms from 10.0.0.31");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for found in trex.Pattern(r'"/order" \N \R "from" \I').scan(log):
...     print(found.text)
/order 500 1450ms from 10.0.0.12
/order 200 2100ms from 10.0.0.31
/order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"/order" \N \R "from" \I' -Path ./shop.log -Raw
/order 500 1450ms from 10.0.0.12
/order 200 2100ms from 10.0.0.31
/order 500 1800ms from 10.0.0.12
```
{{< /tab >}}
{{< /tabs >}}

The match still has more than the address. In the [next chapter](../binding-and-balance/), you save single values of a match.

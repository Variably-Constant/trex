---
title: Save values and match brackets
linkTitle: Saved values, brackets
weight: 30
---

In this chapter, you take single values out of a match, compare a value with an earlier one, and find complete pairs of brackets.

## Save a value

The log from the [first chapter](../getting-started/) again:

```console
$ cat shop.log
2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
```

Who waited longer than one second, and for which page? Write `:` and a name after a token, and TREX saves its text under this name.
This pattern saves `page`, `took` and `client`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\L:page \N \R{>1s}:took .*? \I:client' shop.log --format '${client} waited ${took} for ${page}'
10.0.0.12 waited 1450ms for /order
10.0.0.31 waited 2100ms for /order
10.0.0.12 waited 1800ms for /order
```

`trex scan` prints the matches and not the lines. `--format` prints one line for each match, and `${client}` is a saved value.
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
";
let slow = trex::parse(r"\L:page \N \R{>1s}:took .*? \I:client").expect("a valid pattern");
let matches = trex::captures(&slow, log, &trex::scan(&slow, log));
assert_eq!(matches.len(), 3);
assert_eq!(matches[0].group("client", log), Some(&b"10.0.0.12"[..]));
assert_eq!(matches[0].group("took", log), Some(&b"1450ms"[..]));
assert_eq!(matches[0].group("page", log), Some(&b"/order"[..]));
```

`trex::scan` finds the matches, and `trex::captures` adds the saved values. `group` returns one value.
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = open("shop.log").read()
>>> slow = trex.Pattern(r"\L:page \N \R{>1s}:took .*? \I:client")
>>> for found in slow.scan(log):
...     print(found["client"], "waited", found["took"], "for", found["page"])
10.0.0.12 waited 1450ms for /order
10.0.0.31 waited 2100ms for /order
10.0.0.12 waited 1800ms for /order
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $slow = Select-TrexMatch '\L:page \N \R{>1s}:took .*? \I:client' -Path ./shop.log
PS> $slow | ForEach-Object { "$($_.Captures.client) waited $($_.Captures.took) for $($_.Captures.page)" }
10.0.0.12 waited 1450ms for /order
10.0.0.31 waited 2100ms for /order
10.0.0.12 waited 1800ms for /order
```
{{< /tab >}}
{{< /tabs >}}

## Make a table

The saved values of all matches make a table, with one column for each name:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\L:page \N:status \R:took .*? \I:client' shop.log --fields
record  lines  page    status  took    client
1       1      /cart   200     120ms   10.0.0.7
2       2      /order  500     1450ms  10.0.0.12
3       3      /cart   200     95ms    10.0.0.7
4       4      /order  200     2100ms  10.0.0.31
5       5      /help   200     80ms    10.0.0.12
6       6      /order  500     1800ms  10.0.0.12
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
";
let request = trex::parse(r"\L:page \N:status \R:took .*? \I:client").expect("a valid pattern");
let mut rows = Vec::new();
for found in trex::captures(&request, log, &trex::scan(&request, log)) {
    let row = ["page", "status", "took", "client"].map(|name| found.group(name, log).unwrap());
    rows.push(row.map(|value| String::from_utf8_lossy(value).into_owned()));
}
assert_eq!(rows, [["/cart", "200", "120ms", "10.0.0.7"], ["/order", "500", "1450ms", "10.0.0.12"]]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> request = trex.Pattern(r"\L:page \N:status \R:took .*? \I:client")
>>> for found in request.scan(log):
...     print(found.captures)
{'client': '10.0.0.7', 'page': '/cart', 'status': '200', 'took': '120ms'}
{'client': '10.0.0.12', 'page': '/order', 'status': '500', 'took': '1450ms'}
{'client': '10.0.0.7', 'page': '/cart', 'status': '200', 'took': '95ms'}
{'client': '10.0.0.31', 'page': '/order', 'status': '200', 'took': '2100ms'}
{'client': '10.0.0.12', 'page': '/help', 'status': '200', 'took': '80ms'}
{'client': '10.0.0.12', 'page': '/order', 'status': '500', 'took': '1800ms'}
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./shop.log | ConvertFrom-TrexText '\L:page \N:status \R:took .*? \I:client' | Format-Table

page   status took   client
----   ------ ----   ------
/cart  200    120ms  10.0.0.7
/order 500    1450ms 10.0.0.12
/cart  200    95ms   10.0.0.7
/order 200    2100ms 10.0.0.31
/help  200    80ms   10.0.0.12
/order 500    1800ms 10.0.0.12
```
{{< /tab >}}
{{< /tabs >}}

## Use a saved value again

`=word` matches a token only if it is equal to the saved value `word`. This finds words that are written twice by mistake:

```console
$ cat page.html
<h1>Your cart</h1>
<p>Thank you for for your order.</p>
<b>Total: 42 EUR</i>
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\W:word =word' page.html
<p>Thank you for for your order.</p>
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let line = b"<p>Thank you for for your order.</p>";
let twice = trex::parse(r"\W:word =word").expect("a valid pattern");
let found = trex::captures_first(&twice, line).expect("a match");
assert_eq!(&line[found.span().range()], b"for for");
assert_eq!(found.group("word", line), Some(&b"for"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> page = open("page.html").read()
>>> for line in trex.Pattern(r"\W:word =word").grep(page):
...     print(line.text)
<p>Thank you for for your order.</p>
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./page.html | Where-Object { Test-TrexMatch '\W:word =word' $_ }
<p>Thank you for for your order.</p>
```
{{< /tab >}}
{{< /tabs >}}

The two tokens do not have to be next to each other. The next pattern saves the name of an HTML tag, skips the text, and then expects
an end tag with the same name:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '<\W:tag> .* </=tag>' page.html --format '${tag}: ${0}'
h1: <h1>Your cart</h1>
p: <p>Thank you for for your order.</p>
```

`${0}` is the whole match.
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let page = "<h1>Your cart</h1>
<p>Thank you for for your order.</p>
<b>Total: 42 EUR</i>
";
let element = trex::parse(r"<\W:tag> .* </=tag>").expect("a valid pattern");
let found: Vec<&str> = trex::scan(&element, page.as_bytes()).iter().map(|found| &page[found.range()]).collect();
assert_eq!(found, ["<h1>Your cart</h1>", "<p>Thank you for for your order.</p>"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for found in trex.Pattern(r"<\W:tag> .* </=tag>").scan(page):
...     print(found["tag"], found.text)
h1 <h1>Your cart</h1>
p <p>Thank you for for your order.</p>
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '<\W:tag> .* </=tag>' -Path ./page.html -Format '${tag}: ${0}'
h1: <h1>Your cart</h1>
p: <p>Thank you for for your order.</p>
```
{{< /tab >}}
{{< /tabs >}}

The third line is not in the result, because `</i>` does not end `<b>`.

## Match a pair of brackets

Brackets can contain other brackets:

```console
$ cat cart.py
def total(cart):
    price = fetch(cart.url, retries(3))
    return round(price * 1.19, 2)
```

A regular expression has a problem with them:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o 'fetch\(.*?\)' cart.py
fetch(cart.url, retries(3)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let line = "    price = fetch(cart.url, retries(3))";
let call = trex::parse_bytes(r"fetch\(.*?\)").expect("a valid regular expression");
let found = trex::scan(&call, line.as_bytes());
assert_eq!(&line[found[0].range()], "fetch(cart.url, retries(3)");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> code = open("cart.py").read()
>>> trex.Pattern(r"fetch\(.*?\)").find(code).text
'fetch(cart.url, retries(3)'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch 'fetch\(.*?\)' -Path ./cart.py -Raw
fetch(cart.url, retries(3)
```
{{< /tab >}}
{{< /tabs >}}

The match ends at the first `)`, which belongs to `retries`. In a TREX pattern, `\B` is a complete pair of brackets with everything
inside:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o '"fetch" \B' cart.py
fetch(cart.url, retries(3))
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let line = "    price = fetch(cart.url, retries(3))";
let call = trex::parse(r#""fetch" \B"#).expect("a valid pattern");
let found = trex::scan(&call, line.as_bytes());
assert_eq!(&line[found[0].range()], "fetch(cart.url, retries(3))");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r'"fetch" \B').find(code).text
'fetch(cart.url, retries(3))'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"fetch" \B' -Path ./cart.py -Raw
fetch(cart.url, retries(3))
```
{{< /tab >}}
{{< /tabs >}}

A pattern in brackets after `\B` describes the inside. This one finds a call of `round`, and saves the number after the last comma:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"round" \B(.* , \N:digits)' cart.py --format '${digits} digits'
2 digits
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let line = b"    return round(price * 1.19, 2)";
let round = trex::parse(r#""round" \B(.* , \N:digits)"#).expect("a valid pattern");
let found = trex::captures_first(&round, line).expect("a match");
assert_eq!(found.group("digits", line), Some(&b"2"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r'"round" \B(.* , \N:digits)').find(code)["digits"]
'2'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Select-TrexMatch '"round" \B(.* , \N:digits)' -Path ./cart.py).Captures.digits
2
```
{{< /tab >}}
{{< /tabs >}}

| Pattern | Meaning |
|---|---|
| `\B` | A pair of `( )`, `[ ]` or `{ }`. |
| `\B(P)`, `\B[P]`, `\B{P}` | One of these pairs. Its complete inside fits the pattern `P`. |

[Brackets and structures](../../reference/pattern-syntax/structures/) shows how to search inside them.

## Try it

Print the client and the page of each request that failed. A failed request has a status from 500 to 599:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\L:page \N{500..599} .*? \I:client' shop.log --format '${client}: ${page}'
10.0.0.12: /order
10.0.0.12: /order
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let line = b"2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12";
let failed = trex::parse(r"\L:page \N{500..599} .*? \I:client").expect("a valid pattern");
let found = trex::captures_first(&failed, line).expect("a match");
assert_eq!(found.group("client", line), Some(&b"10.0.0.12"[..]));
assert_eq!(found.group("page", line), Some(&b"/order"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for found in trex.Pattern(r"\L:page \N{500..599} .*? \I:client").scan(log):
...     print(found["client"], found["page"])
10.0.0.12 /order
10.0.0.12 /order
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\L:page \N{500..599} .*? \I:client' -Path ./shop.log -Format '${client}: ${page}'
10.0.0.12: /order
10.0.0.12: /order
```
{{< /tab >}}
{{< /tabs >}}

The [next chapter](../axes-and-tools/) shows how to find unusual values that you cannot describe in a pattern.

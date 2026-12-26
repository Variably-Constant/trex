---
title: Tokens, lenses and records
linkTitle: Tokens, lenses, records
weight: 33
---

TREX divides a text into tokens, such as a word or a time. A pattern describes tokens. TREX can also divide a text into
records, such as a paragraph or an entry of a log, and print whole records.

| Page | Contents |
|---|---|
| [List tokens](tokens/) | The tokens of a text or a file, with their places and values. |
| [Lenses](lenses/) | How to choose the way in which TREX reads a file. |
| [List of lenses](list-of-lenses/) | Every lens, by kind of file. |
| [Record units](record-units/) | Lines, paragraphs, log entries, brackets and other units. |
| [Record queries](record-queries/) | Records that have several patterns, or do not have one. |
| [Log entries](log-entries/) | Logs in which one entry has several lines. |

## An example

The example file `checkout.log` is the log of a web shop. Most of its entries have one line, and an error has four. The
first command lists tokens. The second one prints the fifth entry:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --text 'order 4413 paid in 102ms'
[0..5] word "order"
[6..10] number "4413"
[11..15] word "paid"
[16..18] word "in"
[19..24] duration "102ms"
$ trex lines 5..5 --record entry checkout.log
2026-03-02T08:02:09Z ERROR order 4413 failed
TimeoutError: no reply from pay.example.com after 30s
    at charge (payments.js:41)
    at checkout (cart.js:12)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"order 4413 paid in 102ms";
let kinds: Vec<&str> = trex::lexer::lex(text).iter().filter(|t| t.is_significant()).map(|t| t.kind.name()).collect();
assert_eq!(kinds, ["word", "number", "word", "word", "duration"]);

let log = std::fs::read("tests/documented/checkout.log").expect("the log is read");
let entries = trex::records::RecordUnit::Entry.records(&log).expect("entries");
let fifth = String::from_utf8_lossy(&log[entries[4].0..entries[4].1]);
assert_eq!(fifth.lines().count(), 4);
assert!(fifth.ends_with("at checkout (cart.js:12)"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [(t.kind, t.text) for t in trex.tokens("order 4413 paid in 102ms")]
[('word', 'order'), ('number', '4413'), ('word', 'paid'), ('word', 'in'), ('duration', '102ms')]
>>> log = open("checkout.log").read()
>>> start, end = trex.records(log, "entry")[4]
>>> print(log[start:end])
2026-03-02T08:02:09Z ERROR order 4413 failed
TimeoutError: no reply from pay.example.com after 30s
    at charge (payments.js:41)
    at checkout (cart.js:12)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexToken 'order 4413 paid in 102ms' | Select-Object Kind, Text

Kind     Text
----     ----
word     order
number   4413
word     paid
word     in
duration 102ms

PS> $log = Get-Content -Raw -Path ./checkout.log
PS> (Get-TrexRecord $log -Record entry)[4].Text
2026-03-02T08:02:09Z ERROR order 4413 failed
TimeoutError: no reply from pay.example.com after 30s
    at charge (payments.js:41)
    at checkout (cart.js:12)
```
{{< /tab >}}
{{< /tabs >}}

---
title: Building patterns
linkTitle: Building patterns
weight: 23
---

TREX can write patterns. It compares several lines of a text: what is equal in all of them stays as text, and what differs
becomes a kind of token.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex infer 'order 4410 paid in 84ms' 'order 4411 paid in 91ms'
"order" \N "paid" "in" \R
$ trex '"order" \N "paid" "in" \R' checkout.log | head -2
2026-03-02T08:00:14Z INFO order 4410 paid in 84ms
2026-03-02T08:00:52Z INFO order 4411 paid in 91ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let written = trex::infer::infer(&[b"order 4410 paid in 84ms", b"order 4411 paid in 91ms"]).expect("a pattern");
assert_eq!(written.pattern(), r#""order" \N "paid" "in" \R"#);

let log = std::fs::read("tests/documented/checkout.log").expect("the log is read");
let pattern = trex::parse(&written.pattern()).expect("valid pattern");
assert_eq!(trex::scan(&pattern, &log).len(), 17);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> pattern = trex.infer(["order 4410 paid in 84ms", "order 4411 paid in 91ms"])
>>> pattern
'"order" \\N "paid" "in" \\R'
>>> len(trex.Pattern(pattern).scan(open("checkout.log").read()))
17
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $pattern = ConvertTo-TrexPattern 'order 4410 paid in 84ms', 'order 4411 paid in 91ms'
PS> $pattern
"order" \N "paid" "in" \R

PS> (Select-TrexMatch $pattern -Path ./checkout.log | Measure-Object).Count
17
```
{{< /tab >}}
{{< /tabs >}}

| Page | Contents |
|---|---|
| [Forms of lines](templates/) | Which forms the lines of a log have, and which forms are rare or new. |
| [A pattern from examples](from-examples/) | A pattern that fits all of your examples. |
| [Marked values](marked-values/) | A pattern that saves the values that you mark in a line. |
| [Lists and records](lists-and-records/) | Marks for several values in one line, and for records of several lines. |
| [Save a pattern](save-a-pattern/) | A pattern file for the next use. |

The guide [Build a pattern from an example](../../how-to/pull-out-data/build-a-pattern-from-an-example/) teaches the steps
with a mail log.

## In each language

| Language | Forms of lines | Patterns |
|---|---|---|
| Command line | [`trex templates`](../cli/templates-and-infer/#trex-templates) | [`trex infer`](../cli/templates-and-infer/#trex-infer) |
| Python | `trex.templates` | `trex.infer` |
| PowerShell | `Get-TrexRecordShape` | `ConvertTo-TrexPattern` |
| Rust | `trex::templates::Mining` | `trex::infer` |

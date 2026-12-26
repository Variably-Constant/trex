---
title: Tests
linkTitle: Tests
weight: 4
---

A `test` line lists texts that a name must match, and texts that it must not match. A command runs all tests of a file:

```console
$ cat good.trex
kind ticket = `OPS|DB|WEB` "-" \N
test ticket accepts "OPS-1234" "DB-77" rejects "UTF-8"
$ cat wrong.trex
kind ticket = \W "-" \N
test ticket accepts "OPS-1234" "see DB-77" rejects "UTF-8"
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex lib --test good.trex
good.trex: 1 test passed
$ trex lib --test wrong.trex
wrong.trex:2: ticket accepts "see DB-77": matched only "DB-77" at 4..9
  tokens: word "see", ticket "DB-77"
wrong.trex:2: ticket rejects "UTF-8": matched "UTF-8" at 0..5
wrong.trex: 1 of 1 test failed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut names = trex::ShapeSet::new();
names.declare_text(r#"kind ticket = \W "-" \N
test ticket accepts "OPS-1234" "see DB-77" rejects "UTF-8"
"#).expect("a pattern file");
let failures = names.run_tests();
assert_eq!(failures.len(), 2);
assert_eq!((failures[0].line, failures[0].name.as_str()), (2, "ticket"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [(test.name, test.passed) for test in trex.Library.load("good.trex").test()]
[('ticket', True)]
>>> for failure in trex.Library.load("wrong.trex").test()[0].failures:
...     print(failure)
accepts "see DB-77": matched only "DB-77" at 4..9
  tokens: word "see", ticket "DB-77"
rejects "UTF-8": matched "UTF-8" at 0..5
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Test-TrexAtom -Library (New-TrexLibrary -Path ./good.trex) | Select-Object Name, Passed

Name   Passed
----   ------
ticket   True

PS> (Test-TrexAtom -Library (New-TrexLibrary -Path ./wrong.trex)).Failures
accepts "see DB-77": matched only "DB-77" at 4..9
  tokens: word "see", ticket "DB-77"
rejects "UTF-8": matched "UTF-8" at 0..5
```
{{< /tab >}}
{{< /tabs >}}

In the second file, `see DB-77` has a word that is not a part of the ticket, and `UTF-8` has the form of a ticket. The
guide [Test your declarations](../../../how-to/teach-trex-your-formats/test-your-declarations/) explains how to choose
good examples.

## When a test passes

| Word | The test passes if |
|---|---|
| `accepts` | The name matches the whole text, from the first token to the last one. |
| `rejects` | The name matches at no place in the text. |

- Each word can have several texts. A line can have both words, or only one.
- In a text, `\"` is a quotation mark, `\\` is a backslash, `\n` is a line break and `\t` is a tab.
- The name can be a kind, a shape, a sub-pattern, a rule, or one of the [names that TREX has](../shipped-names/).
- A `test` line can be above the line that it tests.

## Run the tests

| Language | How |
|---|---|
| Command line | `trex lib --test FILE...` prints each failure with its line, and then ends with exit status 1. |
| Rust | `ShapeSet::run_tests` returns the failures. |
| Python | `Library.test()` returns a result for each line, with `name`, `passed` and `failures`. |
| PowerShell | `Test-TrexAtom` returns the same results. `-Quiet` returns only `$true` or `$false`. |

With several files, a file can test the names of the files before it. `Library.shipped().test()` in Python and
`Test-TrexAtom -Shipped` in PowerShell run the tests of the names that TREX has.

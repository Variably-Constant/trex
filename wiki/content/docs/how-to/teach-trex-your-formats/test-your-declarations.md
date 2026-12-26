---
title: Test your declarations
linkTitle: Test your declarations
weight: 4
aliases:
  - /docs/how-to/test-a-pattern-file/
---

A declaration can find too much or too little, and a search does not show which. This guide adds examples to a
declaration file: texts that a name must match, and texts that it must not match. One command checks them all.

## The first declaration

A support team has ticket numbers such as `OPS-1234` and `DB-77`. The first try is a word, a dash and a number. The
`test` line below it lists four examples:

```console
$ cat first.trex
kind ticket = \W "-" \N
test ticket accepts "OPS-1234" "DB-77" rejects "UTF-8" "2026-03-02"
```

| Part | What it does |
|---|---|
| `test ticket` | Starts a test for the name `ticket`. |
| `accepts` | Lists texts that must match from the first to the last character. |
| `rejects` | Lists texts that must have no match anywhere in them. |

## Run the tests

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex lib --test first.trex
first.trex:2: ticket rejects "UTF-8": matched "UTF-8" at 0..5
first.trex: 1 of 1 test failed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut names = trex::ShapeSet::new();
names.declare_text(r#"kind ticket = \W "-" \N
test ticket accepts "OPS-1234" "DB-77" rejects "UTF-8" "2026-03-02"
"#).expect("valid declarations");
let failures = names.run_tests();
assert_eq!(failures.len(), 1);
assert_eq!(failures[0].name, "ticket");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for test in trex.Library.load("first.trex").test():
...     print(test.name, test.passed)
...     for failure in test.failures:
...         print(failure)
ticket False
rejects "UTF-8": matched "UTF-8" at 0..5
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $names = New-TrexLibrary -Path ./first.trex
PS> Test-TrexAtom -Library $names | Select-Object Name, Passed

Name   Passed
----   ------
ticket  False

PS> (Test-TrexAtom -Library $names).Failures
rejects "UTF-8": matched "UTF-8" at 0..5
```
{{< /tab >}}
{{< /tabs >}}

The result has the line of the test, the text, and the part that matched. `UTF-8` is also a word, a dash and a
number, so the declaration finds too much.

## Correct the declaration

The list of projects is short, so the declaration can name them:

```console
$ cat support.trex
kind ticket = `OPS|DB|WEB` "-" \N
test ticket accepts "OPS-1234" "DB-77" rejects "UTF-8" "2026-03-02"
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex lib --test support.trex
support.trex: 1 test passed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut names = trex::ShapeSet::new();
names.declare_text(r#"kind ticket = `OPS|DB|WEB` "-" \N
test ticket accepts "OPS-1234" "DB-77" rejects "UTF-8" "2026-03-02"
"#).expect("valid declarations");
assert!(names.run_tests().is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(test.name, test.passed) for test in trex.Library.load("support.trex").test()]
[('ticket', True)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Test-TrexAtom -Library (New-TrexLibrary -Path ./support.trex) | Select-Object Name, Passed

Name   Passed
----   ------
ticket   True
```
{{< /tab >}}
{{< /tabs >}}

Keep the `test` line in the file. When somebody changes the declaration later, the same command shows whether it
still works. It ends with exit status 1 when a test fails, so a script can stop.

## Choose good examples

| Example | Why |
|---|---|
| A normal value from your data | It shows that the declaration works. |
| The shortest and the longest value | They find a range such as `{1,5}` that is too small. |
| A similar text that is something else, such as `UTF-8` | It finds a declaration that matches too much. |
| A value with one wrong character | It finds a part that is too general. |

Take the examples from real files. When a search finds something wrong, add that text to `rejects`.

## A second example: a line of an order

A test can also check a `let` pattern that uses another declaration. Here an order has an article number, an `x` and
a count:

```console
$ cat order.trex
shape article = `[A-Z]{2}\d{4}(-[A-Z]{1,2})?`
let order = \{article}:article "x" \N:count
test article accepts "AB1200" "AB1200-XL" rejects "AB12" "ab1200"
test order accepts "AB1200-XL x 3" rejects "AB1200-XL 3"
```

You can name several files, and TREX runs the tests of all of them. This command tests both files of this page:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex lib --test support.trex order.trex
support.trex: 1 test passed
order.trex: 2 tests passed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut names = trex::ShapeSet::new();
names.declare_text(r#"kind ticket = `OPS|DB|WEB` "-" \N
test ticket accepts "OPS-1234" "DB-77" rejects "UTF-8" "2026-03-02"
"#).expect("valid declarations");
names.declare_text(r#"shape article = `[A-Z]{2}\d{4}(-[A-Z]{1,2})?`
let order = \{article}:article "x" \N:count
test article accepts "AB1200" "AB1200-XL" rejects "AB12" "ab1200"
test order accepts "AB1200-XL x 3" rejects "AB1200-XL 3"
"#).expect("valid declarations");
assert_eq!(names.tests().len(), 3);
assert!(names.run_tests().is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for file in ["support.trex", "order.trex"]:
...     print(file, [(test.name, test.passed) for test in trex.Library.load(file).test()])
support.trex [('ticket', True)]
order.trex [('article', True), ('order', True)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Test-TrexAtom -Library (New-TrexLibrary -Path ./support.trex, ./order.trex) | Select-Object Name, Passed

Name    Passed
----    ------
ticket    True
article   True
order     True
```
{{< /tab >}}
{{< /tabs >}}

## Common mistakes

### The text has more than the value

`accepts` needs a match of the whole text. The words around the value make the test fail:

```console
$ cat whole.trex
kind ticket = `OPS|DB|WEB` "-" \N
test ticket accepts "see OPS-1234"
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex lib --test whole.trex
whole.trex:2: ticket accepts "see OPS-1234": matched only "OPS-1234" at 4..12
  tokens: word "see", ticket "OPS-1234"
whole.trex: 1 of 1 test failed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut names = trex::ShapeSet::new();
names.declare_text(r#"kind ticket = `OPS|DB|WEB` "-" \N
test ticket accepts "see OPS-1234"
"#).expect("valid declarations");
let failures = names.run_tests();
assert_eq!((failures.len(), failures[0].line), (1, 2));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for failure in trex.Library.load("whole.trex").test()[0].failures:
...     print(failure)
accepts "see OPS-1234": matched only "OPS-1234" at 4..12
  tokens: word "see", ticket "OPS-1234"
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Test-TrexAtom -Library (New-TrexLibrary -Path ./whole.trex)).Failures
accepts "see OPS-1234": matched only "OPS-1234" at 4..12
  tokens: word "see", ticket "OPS-1234"
```
{{< /tab >}}
{{< /tabs >}}

Write only the value: `"OPS-1234"`. The line `tokens` shows how TREX split the text.

### The text has quotes in it

Write `\"` for a quote inside an example, `\n` for a new line and `\t` for a tab:

```console
$ cat title.trex
let title = "title" "=" \Q
test title accepts "title = \"My shop\"" rejects "title = My shop"
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex lib --test title.trex
title.trex: 1 test passed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut names = trex::ShapeSet::new();
names.declare_text(r#"let title = "title" "=" \Q
test title accepts "title = \"My shop\"" rejects "title = My shop"
"#).expect("valid declarations");
assert!(names.run_tests().is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(test.name, test.passed) for test in trex.Library.load("title.trex").test()]
[('title', True)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Test-TrexAtom -Library (New-TrexLibrary -Path ./title.trex) | Select-Object Name, Passed

Name  Passed
----  ------
title   True
```
{{< /tab >}}
{{< /tabs >}}

### There are no tests in the file

Without a `test` line, there is nothing to check, and no test fails. The command line prints a message:

```console
$ cat empty.trex
kind ticket = `OPS|DB|WEB` "-" \N
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex lib --test empty.trex
empty.trex: no test lines
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut names = trex::ShapeSet::new();
names.declare_text(r#"kind ticket = `OPS|DB|WEB` "-" \N
"#).expect("valid declarations");
assert!(names.tests().is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Library.load("empty.trex").test()
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> @(Test-TrexAtom -Library (New-TrexLibrary -Path ./empty.trex)).Count
0
```
{{< /tab >}}
{{< /tabs >}}

## Next steps

- [See why a pattern matched](../see-why-a-pattern-matched/) helps when a test fails and the reason is not clear.
- [Check files with rules](../../read-and-change-code/check-files-with-rules/) uses `test` lines for rules too.
- [Tests](../../../reference/pattern-files/tests/) in the reference describes the `test` line in full.

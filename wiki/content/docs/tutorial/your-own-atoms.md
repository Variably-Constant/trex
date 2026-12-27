---
title: Names for your own formats
linkTitle: Names for your formats
weight: 60
---

TREX has short names for common values, such as `\I` for an IP address. Your data also has formats of its own, such as an error code
or an invoice number. In this chapter, you give them names, test the names, and use them in searches.

This is the log of an application with an Oracle database:

```console
$ cat app.log
2026-10-08T09:00:01Z ERROR ORA-00942 on INV-2026-000123
2026-10-08T09:00:02Z ERROR java.sql.SQLException: ORA-00942: table or view does not exist
    at com.example.billing.InvoiceDao.load(InvoiceDao.java:88)
    at com.example.billing.OrderService.pay(OrderService.java:41)
2026-10-08T09:05:40Z WARN ORA-01017 on INV-2026-000124
2026-10-08T09:07:12Z ERROR ORA-00942 on INV-2025-000098
```

## Look at the tokens

An error code such as `ORA-00942` is one value for you. TREX has no name for this format, so it divides the code into three tokens:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --text 'ORA-00942'
[0..3] word "ORA"
[3..4] punct "-"
[4..9] number "00942"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = b"ORA-00942";
let parts: Vec<&[u8]> = trex::tokutil::lex_sig(code).iter().map(|token| &code[token.start()..token.end()]).collect();
assert_eq!(parts, [&b"ORA"[..], b"-", b"00942"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [(token.kind, token.text) for token in trex.tokens("ORA-00942")]
[('word', 'ORA'), ('punct', '-'), ('number', '00942')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexToken 'ORA-00942' | Format-Table Kind, Text

Kind   Text
----   ----
word   ORA
punct  -
number 00942
```
{{< /tab >}}
{{< /tabs >}}

## Let TREX write the pattern

You need a pattern for the code. TREX can write it from examples. Parts that are equal in all examples stay as text, and the other
parts become a kind of token:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex infer 'ORA-00942' 'ORA-01017'
"ORA" "-" \N
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let written = trex::infer::infer(&[b"ORA-00942", b"ORA-01017"]).expect("a pattern");
assert_eq!(written.pattern(), r#""ORA" "-" \N"#);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> print(trex.infer(["ORA-00942", "ORA-01017"]))
"ORA" "-" \N
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> ConvertTo-TrexPattern 'ORA-00942', 'ORA-01017'
"ORA" "-" \N
```
{{< /tab >}}
{{< /tabs >}}

## Give the pattern a name

Write the name and the pattern into a text file, a *pattern file*. `kind` joins all tokens of the pattern to one token:

```console
$ cat app.trex
kind ora = "ORA" "-" \N
```

With this file, `\{ora}` is the pattern for such a code. How often does each code occur in the log?

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex top '\{ora}' '${0}' --lib app.trex app.log
ORA-00942  3
ORA-01017  1
```

`trex top` counts the values, and `${0}` is the whole match. With the same option, the default command prints the lines that have
the code before the word `on`:

```console
$ trex '\{ora} "on"' --lib app.trex app.log
2026-10-08T09:00:01Z ERROR ORA-00942 on INV-2026-000123
2026-10-08T09:05:40Z WARN ORA-01017 on INV-2026-000124
2026-10-08T09:07:12Z ERROR ORA-00942 on INV-2025-000098
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-10-08T09:00:01Z ERROR ORA-00942 on INV-2026-000123
2026-10-08T09:05:40Z WARN ORA-01017 on INV-2026-000124
2026-10-08T09:07:12Z ERROR ORA-00942 on INV-2025-000098
";
let mut names = trex::ShapeSet::new();
names.declare_text(r#"kind ora = "ORA" "-" \N"#).expect("a pattern file");
let code = trex::parser::parse_with_shapes(r"\{ora}", &names).expect("a valid pattern");
let mut counts = std::collections::BTreeMap::new();
for found in trex::scan_with_shapes(&code, log, &names) {
    *counts.entry(&log[found.range()]).or_insert(0) += 1;
}
assert_eq!((counts[&b"ORA-00942"[..]], counts[&b"ORA-01017"[..]]), (2, 1));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> log = open("app.log").read()
>>> code = trex.Pattern(r"\{ora}", lib="app.trex")
>>> code.count_by("${0}", log, order="count")
[('ORA-00942', 3), ('ORA-01017', 1)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $names = New-TrexLibrary -Path ./app.trex
PS> Group-TrexMatch '\{ora}' -Key '${0}' -Path ./app.log -Library $names

Key       Count
---       -----
ORA-00942     3
ORA-01017     1
```
{{< /tab >}}
{{< /tabs >}}

## Test the name

An Oracle code always has five digits. Is that also true for the name `ora`? A `test` line contains texts that the name must match,
and texts that it must not match:

```console
$ cat app.trex
kind ora = "ORA" "-" \N
test ora accepts "ORA-00942" rejects "ORA-942"
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex lib --test app.trex
app.trex:2: ora rejects "ORA-942": matched "ORA-942" at 0..7
app.trex: 1 of 1 test failed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut names = trex::ShapeSet::new();
names.declare_text(r#"kind ora = "ORA" "-" \N
test ora accepts "ORA-00942" rejects "ORA-942"
"#).expect("a pattern file");
assert_eq!(names.run_tests().len(), 1);
```

`run_tests` returns the failures.
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for test in trex.Library.load("app.trex").test():
...     print(test.name, test.passed, test.failures)
ora False ['rejects "ORA-942": matched "ORA-942" at 0..7']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Test-TrexAtom -Library (New-TrexLibrary -Path ./app.trex) | Format-List Name, Passed, Failures

Name     : ora
Passed   : False
Failures : {rejects "ORA-942": matched "ORA-942" at 0..7}
```
{{< /tab >}}
{{< /tabs >}}

The test fails, because `\N` is a number of any length. A regular expression between backticks can count the digits:

```console
$ cat app.trex
kind ora = "ORA" "-" `\d{5}`
test ora accepts "ORA-00942" rejects "ORA-942"
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex lib --test app.trex
app.trex: 1 test passed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut names = trex::ShapeSet::new();
names.declare_text(r#"kind ora = "ORA" "-" `\d{5}`
test ora accepts "ORA-00942" rejects "ORA-942"
"#).expect("a pattern file");
assert!(names.run_tests().is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(test.name, test.passed) for test in trex.Library.load("app.trex").test()]
[('ora', True)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Test-TrexAtom -Library (New-TrexLibrary -Path ./app.trex) | Format-List Name, Passed

Name   : ora
Passed : True
```
{{< /tab >}}
{{< /tabs >}}

## Save the parts of a value

An invoice number has a year and a number, and you need each of them alone. `let` gives a name to a pattern and keeps its saved
values:

```console
$ cat app.trex
kind ora = "ORA" "-" `\d{5}`
let invoice = "INV" "-" \N:year "-" \N:number
test ora accepts "ORA-00942" rejects "ORA-942"
test invoice accepts "INV-2026-000123" rejects "INV-2026"
```

This table shows which invoice had which error:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{ora}:code "on" \{invoice}' --lib app.trex app.log --fields
record  lines  code       year  number
1       1      ORA-00942  2026  000123
2       5      ORA-01017  2026  000124
3       6      ORA-00942  2025  000098
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-10-08T09:00:01Z ERROR ORA-00942 on INV-2026-000123\n";
let mut names = trex::ShapeSet::new();
names.declare_text(r#"kind ora = "ORA" "-" `\d{5}`
let invoice = "INV" "-" \N:year "-" \N:number
"#).expect("a pattern file");
let error = trex::parser::parse_with_shapes(r#"\{ora}:code "on" \{invoice}"#, &names).expect("a valid pattern");
let found = trex::captures_with_shapes(&error, log, &names, &trex::scan_with_shapes(&error, log, &names));
assert_eq!(found[0].group("code", log), Some(&b"ORA-00942"[..]));
assert_eq!(found[0].group("year", log), Some(&b"2026"[..]));
assert_eq!(found[0].group("number", log), Some(&b"000123"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> error = trex.Pattern(r'\{ora}:code "on" \{invoice}', lib="app.trex")
>>> for found in error.scan(log):
...     print(found["code"], found["year"], found["number"])
ORA-00942 2026 000123
ORA-01017 2026 000124
ORA-00942 2025 000098
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $names = New-TrexLibrary -Path ./app.trex
PS> Get-Content -Path ./app.log | ConvertFrom-TrexText '\{ora}:code "on" \{invoice}' -Library $names

code      year number
----      ---- ------
ORA-00942 2026 000123
ORA-01017 2026 000124
ORA-00942 2025 000098
```
{{< /tab >}}
{{< /tabs >}}

| Declaration | Use it for |
|---|---|
| `kind` | A format that becomes one token, such as `ORA-00942`. |
| `let` | A pattern whose saved values you need, such as the year of an invoice. |
| `shape` | A format that TREX divides in the wrong places. It is one regular expression for all characters. |

## Search for whole entries

Some entries of this log have several lines: an error, and then the calls that led to it. Which entries contain an Oracle code and
the method `pay`? A new entry starts with a time, so `\T` is the pattern for the start of an entry:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --all -e '\{ora}' -e '"pay"' --record-start '\T' --lib app.trex app.log
2026-10-08T09:00:02Z ERROR java.sql.SQLException: ORA-00942: table or view does not exist
    at com.example.billing.InvoiceDao.load(InvoiceDao.java:88)
    at com.example.billing.OrderService.pay(OrderService.java:41)
```

Each `-e` is one pattern. With `--all`, an entry must match every pattern.
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::{Quantifier, Query, RecordUnit};

let log = b"2026-10-08T09:00:01Z ERROR ORA-00942 on INV-2026-000123
2026-10-08T09:00:02Z ERROR java.sql.SQLException: ORA-00942: table or view does not exist
    at com.example.billing.InvoiceDao.load(InvoiceDao.java:88)
    at com.example.billing.OrderService.pay(OrderService.java:41)
2026-10-08T09:05:40Z WARN ORA-01017 on INV-2026-000124
";
let mut names = trex::ShapeSet::new();
names.declare_text(r#"kind ora = "ORA" "-" `\d{5}`"#).expect("a pattern file");
let pattern = |text: &str| trex::parser::parse_with_shapes(text, &names).expect("a valid pattern");
let query = Query {
    quantifier: Quantifier::All,
    positives: vec![pattern(r"\{ora}"), pattern(r#""pay""#)],
    set: None,
    negatives: Vec::new(),
    unit: RecordUnit::Start(pattern(r"\T")),
};
let entries = query.hits(log, &names, false).expect("entries");
assert_eq!(entries.len(), 1);
assert!(log[entries[0].start..entries[0].end].starts_with(b"2026-10-08T09:00:02Z"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for entry in trex.query([r"\{ora}", '"pay"'], path="app.log", require="all", record_start=r"\T", lib="app.trex"):
...     print(entry.text, end="")
2026-10-08T09:00:02Z ERROR java.sql.SQLException: ORA-00942: table or view does not exist
    at com.example.billing.InvoiceDao.load(InvoiceDao.java:88)
    at com.example.billing.OrderService.pay(OrderService.java:41)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Find-TrexRecord '\{ora}', '"pay"' -All -Path ./app.log -RecordStart '\T' -Library $names).Text
2026-10-08T09:00:02Z ERROR java.sql.SQLException: ORA-00942: table or view does not exist
    at com.example.billing.InvoiceDao.load(InvoiceDao.java:88)
    at com.example.billing.OrderService.pay(OrderService.java:41)
```
{{< /tab >}}
{{< /tabs >}}

## Try it

Print one sentence for each invoice with an error, such as `ORA-00942: invoice 000123 of 2026`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{ora}:code "on" \{invoice}' --lib app.trex app.log --format '${code}: invoice ${number} of ${year}'
ORA-00942: invoice 000123 of 2026
ORA-01017: invoice 000124 of 2026
ORA-00942: invoice 000098 of 2025
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-10-08T09:05:40Z WARN ORA-01017 on INV-2026-000124\n";
let mut names = trex::ShapeSet::new();
names.declare_text(r#"kind ora = "ORA" "-" `\d{5}`
let invoice = "INV" "-" \N:year "-" \N:number
"#).expect("a pattern file");
let error = trex::parser::parse_with_shapes(r#"\{ora}:code "on" \{invoice}"#, &names).expect("a valid pattern");
let found = &trex::captures_with_shapes(&error, log, &names, &trex::scan_with_shapes(&error, log, &names))[0];
let value = |name| String::from_utf8_lossy(found.group(name, log).expect("a saved value"));
let sentence = format!("{}: invoice {} of {}", value("code"), value("number"), value("year"));
assert_eq!(sentence, "ORA-01017: invoice 000124 of 2026");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for found in error.scan(log):
...     print(f"{found['code']}: invoice {found['number']} of {found['year']}")
ORA-00942: invoice 000123 of 2026
ORA-01017: invoice 000124 of 2026
ORA-00942: invoice 000098 of 2025
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $sentence = '${code}: invoice ${number} of ${year}'
PS> Select-TrexMatch '\{ora}:code "on" \{invoice}' -Path ./app.log -Library $names -Format $sentence
ORA-00942: invoice 000123 of 2026
ORA-01017: invoice 000124 of 2026
ORA-00942: invoice 000098 of 2025
```
{{< /tab >}}
{{< /tabs >}}

## Where to continue

This was the last chapter of the tutorial.

| Page | Use it for |
|---|---|
| [Guides](../../how-to/) | Complete solutions for a task, such as a search in a folder or a summary of a log. |
| [Teach TREX your formats](../../how-to/teach-trex-your-formats/) | More about pattern files, with declarations that you can copy. |
| [Reference](../../reference/) | All patterns, options and functions. |

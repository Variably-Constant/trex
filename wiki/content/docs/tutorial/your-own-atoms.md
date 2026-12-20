---
title: Your own atoms
linkTitle: Your own atoms
weight: 60
---

TREX knows numbers, addresses, timestamps and its other built-in kinds, and the shipped library
adds seventy-five more. Your data has kinds of its own: an error code, an invoice number, a stack
frame. This chapter declares them as atoms, tests them and shares them, with one application log
throughout:

```console
$ cat app.log
2026-10-08T09:00:01Z ERROR ORA-00942 on INV-2026-000123
2026-10-08T09:00:02Z ERROR java.sql.SQLException: ORA-00942: table or view does not exist
    at com.example.billing.InvoiceDao.load(InvoiceDao.java:88)
    at com.example.billing.OrderService.pay(OrderService.java:41)
2026-10-08T09:05:40Z WARN ORA-01017 on INV-2026-000124
2026-10-08T09:07:12Z ERROR ORA-00942 on INV-2025-000098
```

## What the lexer does with a code it does not know

The lexer splits text it has no kind for at punctuation, so an Oracle error code is three tokens:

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
let lib = trex::ShapeSet::new();
let text = b"ORA-00942";
let tokens: Vec<(String, &[u8])> = trex::lexer::lex_with_shapes(text, &trex::lexer::blob_runs(text), &lib, 0)
    .iter()
    .filter(|t| t.is_significant())
    .map(|t| (lib.kind_name(t.kind), &text[t.start()..t.end()]))
    .collect();
assert_eq!(
    tokens,
    [("word".to_string(), &b"ORA"[..]), ("punct".to_string(), &b"-"[..]), ("number".to_string(), &b"00942"[..])]
);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [(t.kind, t.text) for t in trex.tokens("ORA-00942")]
[('word', 'ORA'), ('punct', '-'), ('number', '00942')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexToken 'ORA-00942' | Select-Object Kind, Text

Kind   Text
----   ----
word   ORA
punct  -
number 00942
```
{{< /tab >}}
{{< /tabs >}}

A pattern can spell the code token by token, but a pattern skips the whitespace between tokens, so
`"ORA" "-" \N` also matches a code written with spaces and too few digits:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"ORA" "-" \N' --text 'ORA-00942 ORA - 942'
[0..9] "ORA-00942"
[10..19] "ORA - 942"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let pat = trex::parse(r#""ORA" "-" \N"#).expect("valid pattern");
let text = "ORA-00942 ORA - 942";
let found: Vec<&str> = trex::scan(&pat, text.as_bytes()).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, ["ORA-00942", "ORA - 942"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r'"ORA" "-" \N').scan("ORA-00942 ORA - 942")]
['ORA-00942', 'ORA - 942']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"ORA" "-" \N' -InputObject 'ORA-00942 ORA - 942' -Raw
ORA-00942
ORA - 942
```
{{< /tab >}}
{{< /tabs >}}

## Declare a shape

A shape is a name and a byte-pattern, tried against the text before the built-in kinds, so the
code becomes one token of a kind of its own. Put the declaration in a pattern file:

```console
$ cat app.trex
shape ora = `ORA-\d{5}`
```

Every command that reads the file lexes the code as one token, and a pattern names it `\{ora}`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --lib app.trex --text 'ORA-00942'
[0..9] ora "ORA-00942"

$ trex top '\{ora}' '${0}' --lib app.trex app.log
ORA-00942  3
ORA-01017  1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut lib = trex::ShapeSet::new();
lib.declare_text("shape ora = `ORA-\\d{5}`").expect("a declaration that parses");
let text = b"ORA-00942";
let tokens: Vec<(String, &[u8])> = trex::lexer::lex_with_shapes(text, &trex::lexer::blob_runs(text), &lib, 0)
    .iter()
    .filter(|t| t.is_significant())
    .map(|t| (lib.kind_name(t.kind), &text[t.start()..t.end()]))
    .collect();
assert_eq!(tokens, [("ora".to_string(), &b"ORA-00942"[..])]);

let log = b"2026-10-08T09:00:01Z ERROR ORA-00942 on INV-2026-000123\n2026-10-08T09:00:02Z ERROR java.sql.SQLException: ORA-00942: table or view does not exist\n    at com.example.billing.InvoiceDao.load(InvoiceDao.java:88)\n    at com.example.billing.OrderService.pay(OrderService.java:41)\n2026-10-08T09:05:40Z WARN ORA-01017 on INV-2026-000124\n2026-10-08T09:07:12Z ERROR ORA-00942 on INV-2025-000098\n";
let pat = trex::parser::parse_with_shapes(r"\{ora}", &lib).expect("valid pattern");
let mut counts: Vec<(&[u8], usize)> = Vec::new();
for span in trex::scan_with_shapes(&pat, log, &lib) {
    let code = &log[span.range()];
    match counts.iter_mut().find(|(c, _)| *c == code) {
        Some((_, n)) => *n += 1,
        None => counts.push((code, 1)),
    }
}
assert_eq!(counts, [(&b"ORA-00942"[..], 3), (&b"ORA-01017"[..], 1)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> lib = trex.Library.load("app.trex")
>>> [(t.kind, t.text) for t in trex.tokens("ORA-00942", lib=lib)]
[('ora', 'ORA-00942')]
>>> log = trex.read("app.log")
>>> trex.Pattern(r"\{ora}", lib=lib).count_by("${0}", log, order="count")
[('ORA-00942', 3), ('ORA-01017', 1)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $lib = New-TrexLibrary -Path ./app.trex
PS> Get-TrexToken 'ORA-00942' -Library $lib | Select-Object Kind, Text

Kind Text
---- ----
ora  ORA-00942

PS> Group-TrexMatch '\{ora}' -Key '${0}' -Path ./app.log -Library $lib

Key       Count
---       -----
ORA-00942     3
ORA-01017     1
```
{{< /tab >}}
{{< /tabs >}}

In PowerShell, `Import-TrexAtom ./app.trex` declares the file for the rest of the session in place
of `-Library`, and in Python `lib=` also takes the file's path.

Between the backticks, `ORA-` is those four characters and `\d{5}` is five digits. A byte-pattern
always matches the whole token, so it needs no `^` or `$`. These are the pieces most shapes use:

| Write | Matches |
|---|---|
| `\d`, `\a`, `\h` | A digit, a letter, a hex digit. |
| `\u`, `\l` | An uppercase letter, a lowercase letter. |
| `\w` | A letter, a digit or `_`. |
| `[\a\d]`, `[\u_-]` | One character of the class: a letter or a digit; an uppercase letter, `_` or `-`. |
| `[[:alnum:]]` | A POSIX name in a class, here a letter or a digit. |
| `{5}`, `{2,4}`, `?` | Five, two to four, or zero or one of what comes before. |

A shape must have a fixed maximum length, so write `{m,n}` rather than `+` or `*`.
[Byte-patterns](../../reference/pattern-syntax/#byte-patterns) lists every escape and POSIX name,
and the parse errors.

## Test it

A `test` line names texts the atom must match whole and texts it must not match anywhere. Add one
under the shape:

```console
$ cat app.trex
shape ora = `ORA-\d{5}`
test ora accepts "ORA-00942" rejects "ORA-942" "ora-00942"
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
let mut lib = trex::ShapeSet::new();
lib.declare_text("shape ora = `ORA-\\d{5}`\ntest ora accepts \"ORA-00942\" rejects \"ORA-942\" \"ora-00942\"").expect("declarations that parse");
assert!(lib.run_tests().is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(t.name, t.passed) for t in trex.Library.load("app.trex").test()]
[('ora', True)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Test-TrexAtom -Library (New-TrexLibrary -Path ./app.trex) | Select-Object Name, Passed

Name Passed
---- ------
ora    True
```
{{< /tab >}}
{{< /tabs >}}

`lib --test` exits 1 when a test fails and prints what the atom matched instead, so the test lines
in a shared file check the atoms wherever the file is used.

## Choose the declaration

| Line | Makes | Use it when |
|---|---|---|
| ``shape NAME = `BYTES` `` | One token from a byte-pattern, tried before the built-in kinds. | The value has a fixed written form the lexer splits, such as `ORA-00942`. |
| ``shape-after NAME = `BYTES` `` | The same, tried only where no built-in kind matched. | The byte-pattern would also match text a built-in kind reads. |
| `kind NAME = PATTERN` | One token from the tokens a pattern matches. | The value is made of tokens, such as a stack frame. |
| `let NAME = PATTERN` | A named sub-pattern, read in place, its captures kept. | You want the parts of a value, such as an invoice's year. |

A stack frame is many tokens in a fixed layout, so it is a kind. An invoice number's year and
sequence are wanted on their own, so it is a `let` with captures, and a `fields` line names them:

```console
$ cat app.trex
shape ora = `ORA-\d{5}`
test ora accepts "ORA-00942" rejects "ORA-942" "ora-00942"
kind frame = "at" \W ("." \W)* \B(.*)
test frame accepts "at com.example.Foo.bar(Foo.java:42)" rejects "at noon"
let invoice = "INV" "-" \N:year "-" \N:seq
fields invoice {[int]year} {seq}
test invoice accepts "INV-2026-000123" rejects "INV-2026"
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex lib --test app.trex
app.trex: 3 tests passed

$ trex scan '\{frame}' --lib app.trex app.log
[150..208] "at com.example.billing.InvoiceDao.load(InvoiceDao.java:88)"
[213..274] "at com.example.billing.OrderService.pay(OrderService.java:41)"

$ trex scan '\{invoice}' --lib app.trex app.log --fields
record  lines  year  seq
1       1      2026  000123
2       5      2026  000124
3       6      2025  000098
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut lib = trex::ShapeSet::new();
lib.declare_text("kind frame = \"at\" \\W (\".\" \\W)* \\B(.*)\nlet invoice = \"INV\" \"-\" \\N:year \"-\" \\N:seq").expect("declarations that parse");
let log = b"2026-10-08T09:00:01Z ERROR ORA-00942 on INV-2026-000123\n2026-10-08T09:00:02Z ERROR java.sql.SQLException: ORA-00942: table or view does not exist\n    at com.example.billing.InvoiceDao.load(InvoiceDao.java:88)\n    at com.example.billing.OrderService.pay(OrderService.java:41)\n2026-10-08T09:05:40Z WARN ORA-01017 on INV-2026-000124\n2026-10-08T09:07:12Z ERROR ORA-00942 on INV-2025-000098\n";

let frame = trex::parser::parse_with_shapes(r"\{frame}", &lib).expect("valid pattern");
let frames: Vec<&[u8]> = trex::scan_with_shapes(&frame, log, &lib).iter().map(|s| &log[s.range()]).collect();
assert_eq!(
    frames,
    [&b"at com.example.billing.InvoiceDao.load(InvoiceDao.java:88)"[..], b"at com.example.billing.OrderService.pay(OrderService.java:41)"]
);

let invoice = trex::parser::parse_with_shapes(r"\{invoice}", &lib).expect("valid pattern");
let parts: Vec<(&[u8], &[u8])> = trex::captures_with_shapes(&invoice, log, &lib, &trex::scan_with_shapes(&invoice, log, &lib))
    .iter()
    .map(|m| (m.group("year", log).expect("bound"), m.group("seq", log).expect("bound")))
    .collect();
assert_eq!(parts, [(&b"2026"[..], &b"000123"[..]), (b"2026", b"000124"), (b"2025", b"000098")]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> lib = trex.Library.load("app.trex")
>>> [m.text for m in trex.Pattern(r"\{frame}", lib=lib).scan(log)]
['at com.example.billing.InvoiceDao.load(InvoiceDao.java:88)', 'at com.example.billing.OrderService.pay(OrderService.java:41)']
>>> [r["values"] for r in trex.Pattern(r"\{invoice}", lib=lib).records(log)]
[{'year': '2026', 'seq': '000123'}, {'year': '2026', 'seq': '000124'}, {'year': '2025', 'seq': '000098'}]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $lib = New-TrexLibrary -Path ./app.trex
PS> Select-TrexMatch '\{frame}' -Path ./app.log -Library $lib -Raw
at com.example.billing.InvoiceDao.load(InvoiceDao.java:88)
at com.example.billing.OrderService.pay(OrderService.java:41)
PS> Get-Content ./app.log | ConvertFrom-TrexText '\{invoice}' -Library $lib

year seq
---- ---
2026 000123
2026 000124
2025 000098
```
{{< /tab >}}
{{< /tabs >}}

A kind keeps no captures, since it is one token: to take a frame's class and line number, declare
it with `let` instead.

## An exception and its frames as one record

A stack trace runs over several lines, and a search line by line sees each frame alone.
`--record-start '^ \T'` starts a record at each line that opens with a timestamp, so an exception
and its frames are one record, and a search for a frame returns the whole exception:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{frame}' --lib app.trex --record-start '^ \T' app.log
2026-10-08T09:00:02Z ERROR java.sql.SQLException: ORA-00942: table or view does not exist
    at com.example.billing.InvoiceDao.load(InvoiceDao.java:88)
    at com.example.billing.OrderService.pay(OrderService.java:41)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::{Quantifier, Query, RecordUnit};

let mut lib = trex::ShapeSet::new();
lib.declare_text("kind frame = \"at\" \\W (\".\" \\W)* \\B(.*)").expect("a declaration that parses");
let log = b"2026-10-08T09:00:01Z ERROR ORA-00942 on INV-2026-000123\n2026-10-08T09:00:02Z ERROR java.sql.SQLException: ORA-00942: table or view does not exist\n    at com.example.billing.InvoiceDao.load(InvoiceDao.java:88)\n    at com.example.billing.OrderService.pay(OrderService.java:41)\n2026-10-08T09:05:40Z WARN ORA-01017 on INV-2026-000124\n2026-10-08T09:07:12Z ERROR ORA-00942 on INV-2025-000098\n";
let query = Query {
    quantifier: Quantifier::Any,
    positives: vec![trex::parser::parse_with_shapes(r"\{frame}", &lib).expect("valid pattern")],
    set: None,
    negatives: Vec::new(),
    unit: RecordUnit::Start(trex::parse(r"^ \T").expect("valid pattern")),
};
let records: Vec<&[u8]> = query.hits(log, &lib, false).expect("the records read").iter().map(|h| &log[h.start..h.end]).collect();
assert_eq!(
    records,
    [&b"2026-10-08T09:00:02Z ERROR java.sql.SQLException: ORA-00942: table or view does not exist\n    at com.example.billing.InvoiceDao.load(InvoiceDao.java:88)\n    at com.example.billing.OrderService.pay(OrderService.java:41)\n"[..]]
);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [r.text for r in trex.query(r"\{frame}", path="app.log", record_start=r"^ \T", lib=lib)]
['2026-10-08T09:00:02Z ERROR java.sql.SQLException: ORA-00942: table or view does not exist\n    at com.example.billing.InvoiceDao.load(InvoiceDao.java:88)\n    at com.example.billing.OrderService.pay(OrderService.java:41)\n']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Find-TrexRecord '\{frame}' -Path ./app.log -RecordStart '^ \T' -Library $lib | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         2 2026-10-08T09:00:02Z ERROR java.sql.SQLException: ORA-00942: table or view does not exis…
```
{{< /tab >}}
{{< /tabs >}}

## Share the atoms

Atoms a team shares go in a folder of pattern files, one subject a file. `--lib` takes the
folder, and `lib --test` tests every file in it and exits 1 when one fails, which makes it the
check to run in CI:

```console
$ cat patterns/oracle.trex
shape ora = `ORA-\d{5}`
test ora accepts "ORA-00942" rejects "ORA-942"
$ cat patterns/java.trex
kind frame = "at" \W ("." \W)* \B(.*)
test frame accepts "at com.example.Foo.bar(Foo.java:42)" rejects "at noon"
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex lib --test patterns/
patterns/java.trex: 1 test passed
patterns/oracle.trex: 1 test passed

$ trex top '\{ora}' '${0}' --lib patterns/ app.log
ORA-00942  3
ORA-01017  1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut team = trex::ShapeSet::new();
team.declare_text("kind frame = \"at\" \\W (\".\" \\W)* \\B(.*)\ntest frame accepts \"at com.example.Foo.bar(Foo.java:42)\" rejects \"at noon\"").expect("java.trex");
team.declare_text("shape ora = `ORA-\\d{5}`\ntest ora accepts \"ORA-00942\" rejects \"ORA-942\"").expect("oracle.trex");
assert!(team.run_tests().is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(t.name, t.passed) for t in trex.Library.load("patterns/").test()]
[('frame', True), ('ora', True)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Test-TrexAtom -Library (New-TrexLibrary -Path ./patterns) | Select-Object Name, Passed

Name  Passed
----  ------
frame   True
ora     True
```
{{< /tab >}}
{{< /tabs >}}

## Let TREX propose a shape

With examples in hand but no byte-pattern yet, the pattern builder proposes one. Mark the field in
one example, give the others, and `--mint-shapes` declares the field's shape:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex infer --mark 'error[{code:E0382}]: borrow of moved value' 'error[E0499]: cannot borrow as mutable more than once' 'error[E0308]: mismatched types' --mint-shapes
... the pattern and its template ...
declare  shape code = `E[0-9]{4}`
... the shapes and the lines each took ...
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::infer::build::{build, Mint, Spec};

let marked = trex::infer::marks::parse_lines("error[{code:E0382}]: borrow of moved value").expect("valid marks");
let lines = [
    "error[E0382]: borrow of moved value".to_string(),
    "error[E0499]: cannot borrow as mutable more than once".to_string(),
    "error[E0308]: mismatched types".to_string(),
];
let shapes = trex::ShapeSet::new();
let spec = Spec { lines: &lines, marked: &marked, hints: &[], counters: &[], shapes: &shapes, unanchored: false, mint: Mint::Shapes };
let built = build(&spec).expect("a pattern");
assert_eq!(built.declarations, ["shape code = `E[0-9]{4}`"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> errors = ["error[E0382]: borrow of moved value", "error[E0499]: cannot borrow as mutable more than once", "error[E0308]: mismatched types"]
>>> trex.infer(errors, marked=["error[{code:E0382}]: borrow of moved value"], mint_shapes=True).declarations
['shape code = `E[0-9]{4}`']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $errors = 'error[E0382]: borrow of moved value', 'error[E0499]: cannot borrow as mutable more than once', 'error[E0308]: mismatched types'
PS> (ConvertTo-TrexPattern -Example $errors -Marked 'error[{code:E0382}]: borrow of moved value' -MintShapes).Declarations
shape code = `E[0-9]{4}`
```
{{< /tab >}}
{{< /tabs >}}

Put the line in a pattern file with a `test` line, and the shape is one of your atoms.

## Next

[Custom atom recipes](../../how-to/custom-atom-recipes/) declares atoms for codes, ids, secrets
and log formats people search for, each tested and used on every surface.
[Pattern files](../../reference/pattern-files/) lists every declaration line, and
[declare an atom for one command](../../how-to/declare-an-atom-for-one-command/) declares one
without a file.

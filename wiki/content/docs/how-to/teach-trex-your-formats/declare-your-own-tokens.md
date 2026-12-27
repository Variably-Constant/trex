---
title: Declare your own tokens
linkTitle: Declare your own tokens
weight: 1
aliases:
  - /docs/how-to/declare-your-own-atoms/
---

A support team writes ticket numbers such as `OPS-1234` and customer numbers such as `C00042` into its log. TREX
has no kind of token for them. This guide gives each of them a name, so a pattern can use `\{ticket}` in the same
way as `\I` for an IP address.

## The log

```console
$ cat support.log
2026-03-02 09:00 OPS-1234 opened for C00042 by ann
2026-03-02 09:05 DB-77 linked to OPS-1234
2026-03-02 09:07 OPS-1250 opened for C00077 by bob
2026-03-02 09:09 export for C00042 saved as UTF-8
2026-03-02 09:12 OPS-1234 closed for C00042
```

## A regular expression finds too much

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o '[A-Z]+-\d+' support.log
OPS-1234
DB-77
OPS-1234
OPS-1250
UTF-8
OPS-1234
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 09:00 OPS-1234 opened for C00042 by ann
2026-03-02 09:05 DB-77 linked to OPS-1234
2026-03-02 09:07 OPS-1250 opened for C00077 by bob
2026-03-02 09:09 export for C00042 saved as UTF-8
2026-03-02 09:12 OPS-1234 closed for C00042
";
let ticket = trex::parse_bytes(r"[A-Z]+-\d+").expect("valid pattern");
let found: Vec<&str> = trex::scan(&ticket, log.as_bytes()).iter().map(|s| &log[s.range()]).collect();
assert_eq!(found, ["OPS-1234", "DB-77", "OPS-1234", "OPS-1250", "UTF-8", "OPS-1234"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = open("support.log").read()
>>> [m.text for m in trex.Pattern(r"[A-Z]+-\d+").scan(log)]
['OPS-1234', 'DB-77', 'OPS-1234', 'OPS-1250', 'UTF-8', 'OPS-1234']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '[A-Z]+-\d+' -Path ./support.log -Raw
OPS-1234
DB-77
OPS-1234
OPS-1250
UTF-8
OPS-1234
```
{{< /tab >}}
{{< /tabs >}}

`UTF-8` is not a ticket. A longer expression can leave it out, but then every search needs the longer expression.

## Look at the tokens

First check the names that TREX has: `trex lib` prints them, and [Token recipes](../token-recipes/) has more. No name
fits these two formats. `trex tokens` shows how TREX splits a text:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --text 'OPS-1234 opened for C00042'
[0..3] word "OPS"
[3..4] punct "-"
[4..8] number "1234"
[9..15] word "opened"
[16..19] word "for"
[20..26] word "C00042"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "OPS-1234 opened for C00042";
let tokens: Vec<&str> = trex::lexer::lex(text.as_bytes()).iter().filter(|t| t.is_significant()).map(|t| &text[t.span()]).collect();
assert_eq!(tokens, ["OPS", "-", "1234", "opened", "for", "C00042"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for token in trex.tokens("OPS-1234 opened for C00042"):
...     print(token.kind, token.text)
word OPS
punct -
number 1234
word opened
word for
word C00042
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexToken 'OPS-1234 opened for C00042' | Format-Table Kind, Text

Kind   Text
----   ----
word   OPS
punct  -
number 1234
word   opened
word   for
word   C00042
```
{{< /tab >}}
{{< /tabs >}}

A ticket is three tokens: a word, a dash and a number. A customer number is one word.

## Give the formats a name

Write one line for each format into a text file:

```console
$ cat support.trex
kind ticket = `OPS|DB|WEB` "-" \N
kind customer = `C\d{5}`
```

| Part | What it does |
|---|---|
| `kind ticket =` | Starts the declaration of a token with the name `ticket`. A pattern uses it as `\{ticket}`. |
| `` `OPS\|DB\|WEB` `` | Is one of the three projects of the team. The text between backticks is a regular expression for one whole token. |
| `"-"` | Is the dash. |
| `\N` | Is a number. |
| `` `C\d{5}` `` | Is the letter `C` and five digits. |

With `--lib`, TREX reads the file and joins the parts to one token:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --lib support.trex --text 'OPS-1234 opened for C00042'
[0..8] ticket "OPS-1234"
[9..15] word "opened"
[16..19] word "for"
[20..26] customer "C00042"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let declarations = r#"kind ticket = `OPS|DB|WEB` "-" \N
kind customer = `C\d{5}`
"#;
let mut names = trex::ShapeSet::new();
names.declare_text(declarations).expect("valid declarations");
let text = "OPS-1234 opened for C00042";
let tokens = trex::lexer::lex_with_shapes(text.as_bytes(), &[], &names, 0);
let parts: Vec<&str> = tokens.iter().filter(|t| t.is_significant()).map(|t| &text[t.span()]).collect();
assert_eq!(parts, ["OPS-1234", "opened", "for", "C00042"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for token in trex.tokens("OPS-1234 opened for C00042", lib="support.trex"):
...     print(token.kind, token.text)
ticket OPS-1234
word opened
word for
customer C00042
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $names = New-TrexLibrary -Path ./support.trex
PS> Get-TrexToken 'OPS-1234 opened for C00042' -Library $names | Format-Table Kind, Text

Kind     Text
----     ----
ticket   OPS-1234
word     opened
word     for
customer C00042
```
{{< /tab >}}
{{< /tabs >}}

## Use the names in a pattern

The default command prints the lines that have a ticket and a customer:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\{ticket} .* \{customer}' --lib support.trex support.log
2026-03-02 09:00 OPS-1234 opened for C00042 by ann
2026-03-02 09:07 OPS-1250 opened for C00077 by bob
2026-03-02 09:12 OPS-1234 closed for C00042
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 09:00 OPS-1234 opened for C00042 by ann
2026-03-02 09:05 DB-77 linked to OPS-1234
2026-03-02 09:07 OPS-1250 opened for C00077 by bob
2026-03-02 09:09 export for C00042 saved as UTF-8
2026-03-02 09:12 OPS-1234 closed for C00042
";
let declarations = r#"kind ticket = `OPS|DB|WEB` "-" \N
kind customer = `C\d{5}`
"#;
let mut names = trex::ShapeSet::new();
names.declare_text(declarations).expect("valid declarations");
let both = trex::parser::parse_with_shapes(r"\{ticket} .* \{customer}", &names).expect("valid pattern");
let found = |line: &str| !trex::scan_with_shapes(&both, line.as_bytes(), &names).is_empty();
let numbers: Vec<usize> = (1..).zip(log.lines()).filter(|(_, line)| found(line)).map(|(n, _)| n).collect();
assert_eq!(numbers, [1, 3, 5]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> both = trex.Pattern(r"\{ticket} .* \{customer}", lib="support.trex")
>>> for line in log.splitlines():
...     if both.is_match(line):
...         print(line)
2026-03-02 09:00 OPS-1234 opened for C00042 by ann
2026-03-02 09:07 OPS-1250 opened for C00077 by bob
2026-03-02 09:12 OPS-1234 closed for C00042
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./support.log | Where-Object { Test-TrexMatch '\{ticket} .* \{customer}' $_ -Library $names }
2026-03-02 09:00 OPS-1234 opened for C00042 by ann
2026-03-02 09:07 OPS-1250 opened for C00077 by bob
2026-03-02 09:12 OPS-1234 closed for C00042
```
{{< /tab >}}
{{< /tabs >}}

This search makes a table of the opened tickets. Each name that is saved in the pattern becomes a column:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{ticket}:ticket "opened" "for" \{customer}:customer "by" \W:who' --lib support.trex support.log --fields
record  lines  ticket    customer  who
1       1      OPS-1234  C00042    ann
2       3      OPS-1250  C00077    bob
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 09:00 OPS-1234 opened for C00042 by ann
2026-03-02 09:05 DB-77 linked to OPS-1234
2026-03-02 09:07 OPS-1250 opened for C00077 by bob
2026-03-02 09:09 export for C00042 saved as UTF-8
2026-03-02 09:12 OPS-1234 closed for C00042
";
let declarations = r#"kind ticket = `OPS|DB|WEB` "-" \N
kind customer = `C\d{5}`
"#;
let mut names = trex::ShapeSet::new();
names.declare_text(declarations).expect("valid declarations");
let opened = trex::parser::parse_with_shapes(r#"\{ticket}:ticket "opened" "for" \{customer}:customer"#, &names).expect("valid pattern");
let found = trex::scan_with_shapes(&opened, log.as_bytes(), &names);
let m = &trex::captures_with_shapes(&opened, log.as_bytes(), &names, &found)[1];
assert_eq!(found.len(), 2);
assert_eq!(m.group("ticket", log.as_bytes()), Some(&b"OPS-1250"[..]));
assert_eq!(m.group("customer", log.as_bytes()), Some(&b"C00077"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> opened = trex.Pattern(r'\{ticket}:ticket "opened" "for" \{customer}:customer "by" \W:who', lib="support.trex")
>>> for m in opened.scan(log):
...     print(m["ticket"], m["customer"], m["who"])
OPS-1234 C00042 ann
OPS-1250 C00077 bob
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./support.log | ConvertFrom-TrexText '\{ticket}:ticket "opened" "for" \{customer}:customer "by" \W:who' -Library $names

ticket   customer who
------   -------- ---
OPS-1234 C00042   ann
OPS-1250 C00077   bob
```
{{< /tab >}}
{{< /tabs >}}

In PowerShell, `Import-TrexAtom ./support.trex` declares the names for the whole session. After that, `-Library` is
not needed.

## Count and mask them

Other commands read the same file. `trex top` counts each value, and `trex redact` replaces the customer numbers
before the log is shared:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex top '\{ticket}' '${0}' --lib support.trex support.log
OPS-1234  3
DB-77     1
OPS-1250  1

$ trex redact '\{customer}' --mask pseudonym --lib support.trex support.log
2026-03-02 09:00 OPS-1234 opened for CUSTOMER_1 by ann
2026-03-02 09:05 DB-77 linked to OPS-1234
2026-03-02 09:07 OPS-1250 opened for CUSTOMER_2 by bob
2026-03-02 09:09 export for CUSTOMER_1 saved as UTF-8
2026-03-02 09:12 OPS-1234 closed for CUSTOMER_1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use std::collections::BTreeMap;
use trex::Mask;
use trex::rewrite::redactions_with_shapes;

let log = "2026-03-02 09:00 OPS-1234 opened for C00042 by ann
2026-03-02 09:05 DB-77 linked to OPS-1234
2026-03-02 09:07 OPS-1250 opened for C00077 by bob
2026-03-02 09:09 export for C00042 saved as UTF-8
2026-03-02 09:12 OPS-1234 closed for C00042
";
let mut names = trex::ShapeSet::new();
names.declare_text(r#"kind ticket = `OPS|DB|WEB` "-" \N
kind customer = `C\d{5}`
"#).expect("valid declarations");

let ticket = trex::parser::parse_with_shapes(r"\{ticket}", &names).expect("valid pattern");
let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
for s in trex::scan_with_shapes(&ticket, log.as_bytes(), &names) {
    *counts.entry(&log[s.range()]).or_default() += 1;
}
assert_eq!((counts["OPS-1234"], counts["DB-77"], counts["OPS-1250"]), (3, 1, 1));

let customer = trex::parser::parse_with_shapes(r"\{customer}", &names).expect("valid pattern");
let found = trex::scan_with_shapes(&customer, log.as_bytes(), &names);
let mut mask = Mask::parse("pseudonym").expect("a valid mask");
let edits = redactions_with_shapes(log.as_bytes(), &found, &[], &mut mask, &customer, &names);
let masks: Vec<&[u8]> = edits.iter().map(|edit| &edit.replacement[..]).collect();
assert_eq!(masks, [&b"CUSTOMER_1"[..], b"CUSTOMER_2", b"CUSTOMER_1", b"CUSTOMER_1"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r"\{ticket}", lib="support.trex").count_by("${0}", log, order="count")
[('OPS-1234', 3), ('DB-77', 1), ('OPS-1250', 1)]
>>> print(trex.Pattern(r"\{customer}", lib="support.trex").redact(log, mask="pseudonym"), end="")
2026-03-02 09:00 OPS-1234 opened for CUSTOMER_1 by ann
2026-03-02 09:05 DB-77 linked to OPS-1234
2026-03-02 09:07 OPS-1250 opened for CUSTOMER_2 by bob
2026-03-02 09:09 export for CUSTOMER_1 saved as UTF-8
2026-03-02 09:12 OPS-1234 closed for CUSTOMER_1
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Group-TrexMatch '\{ticket}' -Key '${0}' -Path ./support.log -Library $names

Key      Count
---      -----
OPS-1234     3
DB-77        1
OPS-1250     1

PS> Protect-TrexText '\{customer}' -Mask pseudonym -Path ./support.log -Library $names
2026-03-02 09:00 OPS-1234 opened for CUSTOMER_1 by ann
2026-03-02 09:05 DB-77 linked to OPS-1234
2026-03-02 09:07 OPS-1250 opened for CUSTOMER_2 by bob
2026-03-02 09:09 export for CUSTOMER_1 saved as UTF-8
2026-03-02 09:12 OPS-1234 closed for CUSTOMER_1
```
{{< /tab >}}
{{< /tabs >}}

The masked log uses the name of the token, and the same customer has the same number everywhere.

## A second example: names of cloud resources

Some formats are not made of a few simple tokens. In this log, each entry has the name of a resource at AWS:

```console
$ cat audit.log
09:14:02 denied arn:aws:iam::123456789012:role/ops-admin
09:14:09 allowed arn:aws:s3:::shop-backup/2026/orders
09:15:31 denied arn:aws:iam::123456789012:role/ops-admin
09:16:40 denied arn:aws:s3:::shop-backup/2026/users
```

TREX splits such a name into about fourteen tokens, and the split is different for each name. For such formats, use
`shape`. A shape is one regular expression for all the characters of the token, and TREX tries it before it splits
the text. This search counts how often each resource was denied:

```console
$ cat aws.trex
shape arn = `arn:aws:[a-z0-9-]{1,30}:[a-z0-9-]{0,20}:\d{0,12}:[\w+=.@/:*-]{1,200}`
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex top '"denied" \{arn}:resource' '${resource}' --lib aws.trex audit.log
arn:aws:iam::123456789012:role/ops-admin  2
arn:aws:s3:::shop-backup/2026/users       1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"09:14:02 denied arn:aws:iam::123456789012:role/ops-admin
09:14:09 allowed arn:aws:s3:::shop-backup/2026/orders
09:15:31 denied arn:aws:iam::123456789012:role/ops-admin
09:16:40 denied arn:aws:s3:::shop-backup/2026/users
";
let mut names = trex::ShapeSet::new();
names.declare_text(r#"shape arn = `arn:aws:[a-z0-9-]{1,30}:[a-z0-9-]{0,20}:\d{0,12}:[\w+=.@/:*-]{1,200}`
"#).expect("valid declarations");
let denied = trex::parser::parse_with_shapes(r#""denied" \{arn}:resource"#, &names).expect("valid pattern");
let found = trex::captures_with_shapes(&denied, log, &names, &trex::scan_with_shapes(&denied, log, &names));
let resources: Vec<&[u8]> = found.iter().map(|m| m.group("resource", log).expect("a resource")).collect();
assert_eq!(resources.len(), 3);
assert_eq!(resources[2], b"arn:aws:s3:::shop-backup/2026/users");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> denied = trex.Pattern(r'"denied" \{arn}:resource', lib="aws.trex")
>>> for resource, count in denied.count_by("${resource}", open("audit.log").read(), order="count"):
...     print(count, resource)
2 arn:aws:iam::123456789012:role/ops-admin
1 arn:aws:s3:::shop-backup/2026/users
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $aws = New-TrexLibrary -Path ./aws.trex
PS> Group-TrexMatch '"denied" \{arn}:resource' -Key '${resource}' -Path ./audit.log -Library $aws

Key                                      Count
---                                      -----
arn:aws:iam::123456789012:role/ops-admin     2
arn:aws:s3:::shop-backup/2026/users          1
```
{{< /tab >}}
{{< /tabs >}}

## Choose between kind and shape

| Declaration | Use it when | Example |
|---|---|---|
| `kind` | The format is made of words, numbers and signs. | `OPS-1234` |
| `shape` | The format has many tokens, or TREX splits it in the wrong place. | `arn:aws:s3:::shop-backup/2026/users` |

Start with `kind`. A `shape` needs a largest length, such as `{1,30}`. TREX does not accept `+` and `*` in it.

Both match whole words only. The shape `` `C\d{5}` `` finds `C00042`, and nothing in `C0004217`. If a format can be the
[start of a longer word](../../../reference/pattern-files/shapes/#the-start-of-a-longer-word), write `prefix` after the
shape.

## Common mistakes

### A shape has no largest length

```console
$ cat open.trex
shape ticket = `[A-Z]+-\d+`
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{ticket}' --lib open.trex support.log
trex: open.trex: line 1: the pattern must be bounded; `*`, `+` and `{m,}` have no fixed length
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut names = trex::ShapeSet::new();
let error = names.declare_text(r"shape ticket = `[A-Z]+-\d+`
").unwrap_err();
assert!(error.msg.contains("the pattern must be bounded"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> try:
...     trex.Library.load("open.trex")
... except ValueError as error:
...     print(str(error).split(": ", 1)[1])
line 1: the pattern must be bounded; `*`, `+` and `{m,}` have no fixed length
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> try { New-TrexLibrary -Path ./open.trex } catch { $_.Exception.Message }
C:\Temp\demo\open.trex: line 1: the pattern must be bounded; `*`, `+` and `{m,}` have no fixed length
```
{{< /tab >}}
{{< /tabs >}}

Replace `+` and `*` with a range such as `{1,5}`.

### The name is already used

```console
$ cat mail.trex
kind email = \W "@" \W
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{email}' --lib mail.trex support.log
trex: mail.trex: line 1: TREX has a kind with the name email; choose another name
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut names = trex::ShapeSet::new();
let error = names.declare_text(r#"kind email = \W "@" \W
"#).unwrap_err();
assert!(error.msg.contains("TREX has a kind with the name email"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> try:
...     trex.Library.load("mail.trex")
... except ValueError as error:
...     print(str(error).split(": ", 1)[1])
line 1: TREX has a kind with the name email; choose another name
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> try { New-TrexLibrary -Path ./mail.trex } catch { $_.Exception.Message }
C:\Temp\demo\mail.trex: line 1: TREX has a kind with the name email; choose another name
```
{{< /tab >}}
{{< /tabs >}}

TREX has its own token for email addresses. Choose another name, such as `shop_mail`.

## Next steps

- [Token recipes](../token-recipes/) has declarations for common formats that you can copy.
- [Test your declarations](../test-your-declarations/) finds mistakes in them.
- [Declare a token for one command](../declare-a-token-for-one-command/) needs no file.
- [Pattern files](../../../reference/pattern-files/) lists every kind of declaration.

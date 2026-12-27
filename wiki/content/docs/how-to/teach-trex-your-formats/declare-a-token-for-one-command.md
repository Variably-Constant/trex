---
title: Declare a token for one command
linkTitle: Declare a token for one command
weight: 3
aliases:
  - /docs/how-to/declare-an-atom-for-one-command/
---

A search that you run once does not need a file for its declarations. This guide writes them on the command line. It
counts the connections to each server in a firewall log, where an address and a port belong together.

## The log

```console
$ cat firewall.log
09:14:02 accept 10.0.0.7:51022 -> 10.0.0.9:443
09:14:03 accept 10.0.0.8:51023 -> 10.0.0.9:443
09:14:05 refuse 10.0.0.7:51031 -> 10.0.0.9:22
09:14:09 accept 10.0.0.7:51044 -> 10.0.0.9:443
```

The address after `->` is the server. Ports 443 and 22 are two different services on it.

## Counting addresses leaves out the port

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex top '\I:ip' '${ip}' firewall.log
10.0.0.9  4
10.0.0.7  3
10.0.0.8  1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use std::collections::BTreeMap;

let log = "09:14:02 accept 10.0.0.7:51022 -> 10.0.0.9:443
09:14:03 accept 10.0.0.8:51023 -> 10.0.0.9:443
09:14:05 refuse 10.0.0.7:51031 -> 10.0.0.9:22
09:14:09 accept 10.0.0.7:51044 -> 10.0.0.9:443
";
let address = trex::parse(r"\I").expect("valid pattern");
let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
for s in trex::scan(&address, log.as_bytes()) {
    *counts.entry(&log[s.range()]).or_default() += 1;
}
assert_eq!((counts["10.0.0.9"], counts["10.0.0.7"], counts["10.0.0.8"]), (4, 3, 1));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = open("firewall.log").read()
>>> trex.Pattern(r"\I:ip").count_by("${ip}", log, order="count")
[('10.0.0.9', 4), ('10.0.0.7', 3), ('10.0.0.8', 1)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Group-TrexMatch '\I:ip' -Key '${ip}' -Path ./firewall.log

Key      Count
---      -----
10.0.0.9     4
10.0.0.7     3
10.0.0.8     1
```
{{< /tab >}}
{{< /tabs >}}

This counts the clients too, and it does not show which service they used.

## Join the address and the port

`--kind` declares one token that is made of other tokens. Here `server` is an address, a colon and a number:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex top '">" \{server}:to' '${to}' --kind 'server = \I ":" \N' firewall.log
10.0.0.9:443  3
10.0.0.9:22   1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "09:14:02 accept 10.0.0.7:51022 -> 10.0.0.9:443
09:14:03 accept 10.0.0.8:51023 -> 10.0.0.9:443
09:14:05 refuse 10.0.0.7:51031 -> 10.0.0.9:22
09:14:09 accept 10.0.0.7:51044 -> 10.0.0.9:443
";
let mut names = trex::ShapeSet::new();
names.declare_kind(r#"server = \I ":" \N"#).expect("valid declaration");
let to = trex::parser::parse_with_shapes(r#"">" \{server}:to"#, &names).expect("valid pattern");
let found = trex::scan_with_shapes(&to, log.as_bytes(), &names);
let servers: Vec<&[u8]> = trex::captures_with_shapes(&to, log.as_bytes(), &names, &found)
    .iter()
    .map(|m| m.group("to", log.as_bytes()).expect("a server"))
    .collect();
assert_eq!(servers, [&b"10.0.0.9:443"[..], b"10.0.0.9:443", b"10.0.0.9:22", b"10.0.0.9:443"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> names = trex.Library()
>>> names.kind("server", r'\I ":" \N')
>>> trex.Pattern(r'">" \{server}:to', lib=names).count_by("${to}", log, order="count")
[('10.0.0.9:443', 3), ('10.0.0.9:22', 1)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $names = New-TrexLibrary
PS> Register-TrexAtom server -Kind '\I ":" \N' -Library $names
PS> Group-TrexMatch '">" \{server}:to' -Key '${to}' -Path ./firewall.log -Library $names

Key          Count
---          -----
10.0.0.9:443     3
10.0.0.9:22      1
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `--kind 'server = \I ":" \N'` | Joins an IP address, a colon and a number to one token with the name `server`. |
| `">" \{server}:to` | Finds the server after the arrow, and saves it as `to`. |
| `'${to}'` | Is the text to count. |

## The four options

| Option | What it declares |
|---|---|
| `--kind 'NAME = PATTERN'` | A token made of other tokens. |
| `` --shape 'NAME = `EXPRESSION`' `` | A token described by a regular expression for its characters. |
| `--let 'NAME = PATTERN'` | A pattern with a name. It keeps the names saved inside it. |
| `--declare 'LINE'` | A line in the form of a declaration file, such as `kind server = ...`. |

The default command, `trex scan` and the tables all accept these options. The default command prints the lines of the
refused connections:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '"refuse" \{server}' --kind 'server = \I ":" \N' firewall.log
09:14:05 refuse 10.0.0.7:51031 -> 10.0.0.9:22
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "09:14:02 accept 10.0.0.7:51022 -> 10.0.0.9:443
09:14:03 accept 10.0.0.8:51023 -> 10.0.0.9:443
09:14:05 refuse 10.0.0.7:51031 -> 10.0.0.9:22
09:14:09 accept 10.0.0.7:51044 -> 10.0.0.9:443
";
let mut names = trex::ShapeSet::new();
names.declare_kind(r#"server = \I ":" \N"#).expect("valid declaration");
let refused = trex::parser::parse_with_shapes(r#""refuse" \{server}"#, &names).expect("valid pattern");
let lines: Vec<&str> = log.lines().filter(|line| !trex::scan_with_shapes(&refused, line.as_bytes(), &names).is_empty()).collect();
assert_eq!(lines, ["09:14:05 refuse 10.0.0.7:51031 -> 10.0.0.9:22"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r'"refuse" \{server}', lib=names).grep(log):
...     print(line.text)
09:14:05 refuse 10.0.0.7:51031 -> 10.0.0.9:22
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./firewall.log | Where-Object { Test-TrexMatch '"refuse" \{server}' $_ -Library $names }
09:14:05 refuse 10.0.0.7:51031 -> 10.0.0.9:22
```
{{< /tab >}}
{{< /tabs >}}

You can use each option several times. TREX reads them from left to right, and a declaration can use the names before
it. This search builds on `server` to make a table of the refused connections:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{refused}' --kind 'server = \I ":" \N' --let 'refused = "refuse" \{server}:from "->" \{server}:to' firewall.log --fields
record  lines  from            to
1       3      10.0.0.7:51031  10.0.0.9:22
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"09:14:02 accept 10.0.0.7:51022 -> 10.0.0.9:443
09:14:03 accept 10.0.0.8:51023 -> 10.0.0.9:443
09:14:05 refuse 10.0.0.7:51031 -> 10.0.0.9:22
09:14:09 accept 10.0.0.7:51044 -> 10.0.0.9:443
";
let mut names = trex::ShapeSet::new();
names.declare_kind(r#"server = \I ":" \N"#).expect("valid declaration");
names.declare_let(r#"refused = "refuse" \{server}:from "->" \{server}:to"#).expect("valid declaration");
let refused = trex::parser::parse_with_shapes(r"\{refused}", &names).expect("valid pattern");
let found = trex::captures_with_shapes(&refused, log, &names, &trex::scan_with_shapes(&refused, log, &names));
assert_eq!(found.len(), 1);
assert_eq!(found[0].group("from", log), Some(&b"10.0.0.7:51031"[..]));
assert_eq!(found[0].group("to", log), Some(&b"10.0.0.9:22"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> names.let("refused", r'"refuse" \{server}:from "->" \{server}:to')
>>> [(m["from"], m["to"]) for m in trex.Pattern(r"\{refused}", lib=names).scan(log)]
[('10.0.0.7:51031', '10.0.0.9:22')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Register-TrexAtom refused -Pattern '"refuse" \{server}:from "->" \{server}:to' -Library $names
PS> Get-Content ./firewall.log | ConvertFrom-TrexText '\{refused}' -Library $names

from           to
----           --
10.0.0.7:51031 10.0.0.9:22
```
{{< /tab >}}
{{< /tabs >}}

[Declare your own tokens](../declare-your-own-tokens/#choose-between-kind-and-shape) explains when to use `kind` and
when to use `shape`.

## A second example: results of a test run

A test program prints a line for each test. The name of a test has two parts, a module and a test:

```console
$ cat test.log
test cart::total ... ok (12 ms)
test cart::empty ... FAILED (3 ms)
test order::pay ... ok (150 ms)
test order::cancel ... FAILED (9 ms)
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{case} "..." "FAILED"' --let 'case = \W:module "::" \W:test' test.log --fields
record  lines  module  test
1       2      cart    empty
2       4      order   cancel
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"test cart::total ... ok (12 ms)
test cart::empty ... FAILED (3 ms)
test order::pay ... ok (150 ms)
test order::cancel ... FAILED (9 ms)
";
let mut names = trex::ShapeSet::new();
names.declare_let(r#"case = \W:module "::" \W:test"#).expect("valid declaration");
let failed = trex::parser::parse_with_shapes(r#"\{case} "..." "FAILED""#, &names).expect("valid pattern");
let row = trex::Template::parse_report("${module} ${test}", &failed.capture_names()).expect("valid template");
let found = trex::captures_with_shapes(&failed, log, &names, &trex::scan_with_shapes(&failed, log, &names));
let rows: Vec<String> = found.iter().map(|m| row.render(m, log)).collect();
assert_eq!(rows, ["cart empty", "order cancel"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> cases = trex.Library()
>>> cases.let("case", r'\W:module "::" \W:test')
>>> failed = trex.Pattern(r'\{case} "..." "FAILED"', lib=cases)
>>> [(m["module"], m["test"]) for m in failed.scan(open("test.log").read())]
[('cart', 'empty'), ('order', 'cancel')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $cases = New-TrexLibrary
PS> Register-TrexAtom case -Pattern '\W:module "::" \W:test' -Library $cases
PS> Get-Content ./test.log | ConvertFrom-TrexText '\{case} "..." "FAILED"' -Library $cases

module test
------ ----
cart   empty
order  cancel
```
{{< /tab >}}
{{< /tabs >}}

A `let` pattern makes a long pattern easier to read. Its saved names, `module` and `test`, become columns of the
table.

## Common mistakes

### A name is used before its declaration

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{refused}' --let 'refused = "refuse" \{server}' --kind 'server = \I ":" \N' firewall.log
trex: line 1: pattern error at byte 11: unknown name \{server}; TREX has no kind or unit of this name, and nothing declares one
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut names = trex::ShapeSet::new();
let error = names.declare_let(r#"refused = "refuse" \{server}"#).unwrap_err();
assert!(error.msg.contains(r"unknown name \{server}"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> try:
...     trex.Library().let("refused", r'"refuse" \{server}')
... except ValueError as error:
...     print(str(error).split(";")[0])
line 1: pattern error at byte 11: unknown name \{server}
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> try {
>>     Register-TrexAtom refused -Pattern '"refuse" \{server}' -Library (New-TrexLibrary)
>> } catch { $_.Exception.Message.Split(';')[0] }
line 1: pattern error at byte 11: unknown name \{server}
```
{{< /tab >}}
{{< /tabs >}}

`refused` uses `server` before it is declared. Declare `server` first.

### The shell changes the declaration

Put each declaration in single quotes. Without them, a shell such as Bash runs the text between backticks as a
command.

### The name is already used

A declaration cannot have the name of a kind that TREX has, such as `email` or `tag`. TREX prints an error and does not
search. [Declare your own tokens](../declare-your-own-tokens/#the-name-is-already-used) shows this error.

## Next steps

- [Declare your own tokens](../declare-your-own-tokens/) keeps the declarations in a file, for searches that you repeat.
- [Count and rank matches](../../work-with-logs/count-and-rank-matches/) has more about `trex top`.
- [Pattern files](../../../reference/pattern-files/) lists every kind of declaration.

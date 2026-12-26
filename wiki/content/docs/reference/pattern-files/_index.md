---
title: Pattern files
linkTitle: Pattern files
weight: 22
---

A pattern file gives names to the formats in your data. A pattern then uses the name, such as `\{ticket}`. The file is a
text file with one declaration on each line:

```console
$ cat support.trex
# Names for the support team
kind ticket = `OPS|DB|WEB` "-" \N
let person = \W | \E
test ticket accepts "OPS-1234" rejects "UTF-8"
rule new_ticket note "${t} was opened" = \{ticket}:t "opened"
$ cat support.log
2026-03-02 09:00 OPS-1234 opened for C00042 by ann
2026-03-02 09:05 DB-77 linked to OPS-1234
2026-03-02 09:09 export for C00042 saved as UTF-8
```

This example finds the tickets, runs the test, and checks the log with the rule:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{ticket}' --lib support.trex support.log -H
support.log:1:18: "OPS-1234"
support.log:2:18: "DB-77"
support.log:2:34: "OPS-1234"
$ trex lib --test support.trex
support.trex: 1 test passed
$ trex scan --rules support.trex support.log
support.log:1:18: note: OPS-1234 was opened [new_ticket]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02 09:00 OPS-1234 opened for C00042 by ann
2026-03-02 09:05 DB-77 linked to OPS-1234
2026-03-02 09:09 export for C00042 saved as UTF-8
";
let mut names = trex::ShapeSet::new();
names.declare_text(r#"kind ticket = `OPS|DB|WEB` "-" \N
test ticket accepts "OPS-1234" rejects "UTF-8"
rule new_ticket note "${t} was opened" = \{ticket}:t "opened"
"#).expect("a pattern file");
let ticket = trex::parser::parse_with_shapes(r"\{ticket}", &names).expect("valid pattern");
assert_eq!(trex::scan_with_shapes(&ticket, log, &names).len(), 3);
assert!(names.run_tests().is_empty());

let check = trex::rule_scan::RuleScan::new(names).expect("valid rules");
let lines = trex::files::LineIndex::new(log);
let found = check.findings(Some("support.log"), log, &lines, None).expect("findings");
assert_eq!(found[0].message, "OPS-1234 was opened");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> names = trex.Library.load("support.trex")
>>> log = open("support.log").read()
>>> [m.text for m in trex.Pattern(r"\{ticket}", lib=names).scan(log)]
['OPS-1234', 'DB-77', 'OPS-1234']
>>> [test.passed for test in names.test()]
[True]
>>> [(f.line, f.message) for f in names.check(path="support.log")]
[(1, 'OPS-1234 was opened')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $names = New-TrexLibrary -Path ./support.trex
PS> Select-TrexMatch '\{ticket}' -Path ./support.log -Library $names -Raw
OPS-1234
DB-77
OPS-1234

PS> Test-TrexAtom -Library $names | Select-Object Name, Passed

Name   Passed
----   ------
ticket   True

PS> Invoke-TrexRule -Path ./support.log -RuleFile ./support.trex | Select-Object Region, Message

Region Message
------ -------
1:18   OPS-1234 was opened
```
{{< /tab >}}
{{< /tabs >}}

The guide [Declare your own tokens](../../how-to/teach-trex-your-formats/declare-your-own-tokens/) teaches it step by
step.

## The lines of a file

| Line | What it declares | Page |
|---|---|---|
| `kind NAME = PATTERN` | A name for tokens that belong together. They become one token. | [Kinds](kinds/) |
| `` shape NAME = `A` `` | A name for characters. TREX uses it before it divides the text into tokens. | [Shapes](shapes/) |
| `` shape-after NAME = `A` `` | The same, but the kinds that TREX has come first. | [Shapes](shapes/) |
| `let NAME = PATTERN` | A name for a part of a pattern. | [Sub-patterns](sub-patterns/) |
| `fields NAME {A} {B}` | The columns of a sub-pattern. | [Sub-patterns](sub-patterns/#columns) |
| `test NAME accepts "A" rejects "B"` | Texts that the name must match, or must not match. | [Tests](tests/) |
| `rule NAME error "A" = PATTERN` | A pattern with a message for the reader. | [Rules](rules/) |
| `lens NAME = A B` | A name for several lenses. | [Lenses](lenses/) |
| `# TEXT` | A comment. | |

An empty line has no meaning. A line with an error stops the command, and the message gives the number of the line.

| Page | Contents |
|---|---|
| [Kinds](kinds/) | Names for one or more tokens. |
| [Shapes](shapes/) | Names for characters, where a kind is not enough. |
| [Sub-patterns](sub-patterns/) | Names for parts of a pattern, and their columns in a table. |
| [Tests](tests/) | Examples that check a name. |
| [Rules](rules/) | Patterns with a message, a severity and a fix. |
| [Lenses](lenses/) | Names for lenses, with tests. |
| [Libraries](libraries/) | How to keep declarations in a program, a session or a command. |
| [Names that TREX has](shipped-names/) | 75 ready names, such as `\{iban}` and `\{docker_image}`. |

## Read a file

| Language | How |
|---|---|
| Command line | `--lib FILE`. For rules, `--rules FILE`. |
| Python | `trex.Pattern(P, lib="FILE")`, or `trex.Library.load("FILE")`. |
| PowerShell | `Import-TrexAtom FILE` for the whole session, or `-Library` for one command. |
| Rust | `ShapeSet::declare_file`, or `declare_text` for a string. |

- A folder in place of a file means all `.trex` files in it, sorted by their paths.
- `--lib` can be given several times. A file can use the names of the files before it.
- The default command and `trex grep` do not read pattern files. Use `trex scan`.
- `--declare LINE` reads one line from the command line. `--kind`, `--shape`, `--shape-after` and `--let` do the same
  without the first word.

## Rules for names

- A name has letters, digits and `_`.
- A name that TREX has for a kind of token, such as `word` or `ip`, is an error.
- One of the [75 ready names](shipped-names/) can be declared again. Your declaration then replaces it.
- A declaration can use only the names above it.
- If two `let` lines have the same name, the second one replaces the first. For `kind` and `shape`, a repeated name is an
  error.

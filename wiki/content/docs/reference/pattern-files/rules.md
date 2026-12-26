---
title: Rules
linkTitle: Rules
weight: 5
---

A rule is a pattern with a message for the person who reads the result. `trex scan --rules FILE` checks files with all
rules of a pattern file. A result of a rule is called a finding.

```console
$ cat rules.trex
rule private_ip warning "private address ${addr} in ${path:name}" = \{ip_private}:addr
fix private_ip = ${addr:octet1-2}.x.x

rule card_number error "card number ending in ${card:last4}" = \{card}:card
rule todo note "a TODO in ${path:name}" = "TODO"
$ cat app.conf
host = 10.0.0.5
pay 4111 1111 1111 1111 now
# TODO rotate the keys
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --rules rules.trex app.conf
app.conf:1:8: warning: private address 10.0.0.5 in app.conf [private_ip]
  fix: "10.0.x.x"
app.conf:2:5: error: card number ending in 1111 [card_number]
app.conf:3:3: note: a TODO in app.conf [todo]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let rules = r#"rule card_number error "card number ending in ${card:last4}" = \{card}:card
rule todo note "a TODO in ${path:name}" = "TODO"
"#;
let conf = b"host = 10.0.0.5\npay 4111 1111 1111 1111 now\n# TODO rotate the keys\n";
let mut names = trex::ShapeSet::new();
names.declare_text(rules).expect("a pattern file");
let check = trex::rule_scan::RuleScan::new(names).expect("valid rules");
let lines = trex::files::LineIndex::new(conf);
let found = check.findings(Some("app.conf"), conf, &lines, None).expect("findings");
let messages: Vec<&str> = found.iter().map(|f| f.message.as_str()).collect();
assert_eq!(messages, ["card number ending in 1111", "a TODO in app.conf"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> rules = trex.Library.load("rules.trex")
>>> for f in rules.check(path="app.conf"):
...     print(f.line, f.severity, f.rule, f.message, f.fix)
1 warning private_ip private address 10.0.0.5 in app.conf 10.0.x.x
2 error card_number card number ending in 1111 None
3 note todo a TODO in app.conf None
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Invoke-TrexRule -Path ./app.conf -RuleFile ./rules.trex | Select-Object Rule, Severity, Region, Message

Rule        Severity Region Message
----        -------- ------ -------
private_ip   Warning 1:8    private address 10.0.0.5 in app.conf
card_number    Error 2:5    card number ending in 1111
todo            Note 3:3    a TODO in app.conf
```
{{< /tab >}}
{{< /tabs >}}

The guide [Check files with rules](../../../how-to/read-and-change-code/check-files-with-rules/) also explains how to fix
files, and how to run the check for each change of a project.

## The parts of a rule

| Line | Part | Meaning |
|---|---|---|
| `rule NAME error "TEXT" = PATTERN` | Severity | `error`, `warning` or `note`. Without this word, it is `warning`. |
| | Message | A [report template](../../matching/report-templates/) with the saved names of the pattern. |
| | Pattern | The text to find. |
| `fix NAME = TEXT` | Fix | A template for the new text. `--fix` writes it into the file. |
| `files NAME = *.py, *.toml` | Files | The rule checks only these files. |
| `unless NAME = PATTERN` | Exception | There is no finding if the line, or the record, also has this pattern. |
| `record NAME = UNIT` | Record | The [unit](../../records/record-units/) in which `unless` searches. |
| `record-start NAME = PATTERN` | Record | The start of a record. |
| `record-span NAME = PATTERN` | Record | A record is a match of the pattern. |
| `meta NAME KEY = TEXT` | Extra data | A value for other programs, such as `meta card_number cwe = CWE-359`. |

The message and the fix can also use `${rule}`, `${severity}`, `${path}`, `${line}` and `${col}`.

## A rule on several lines

A rule can also have a line for each part:

```console
$ cat vault.trex
rule open_password
  pattern = "password"
  unless = "vault"
  record = paragraph
  message = a password outside the vault
  severity = error
$ cat notes.txt
password = first
vault: yes

password = second
owner: anna
```

The rule has a finding for each paragraph with `password` and without `vault`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --rules vault.trex notes.txt
notes.txt:4:1: error: a password outside the vault [open_password]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let rule = r#"rule open_password
  pattern = "password"
  unless = "vault"
  record = paragraph
  message = a password outside the vault
  severity = error
"#;
let notes = b"password = first\nvault: yes\n\npassword = second\nowner: anna\n";
let mut names = trex::ShapeSet::new();
names.declare_text(rule).expect("a pattern file");
let check = trex::rule_scan::RuleScan::new(names).expect("valid rules");
let lines = trex::files::LineIndex::new(notes);
let found = check.findings(Some("notes.txt"), notes, &lines, None).expect("findings");
assert_eq!(found.len(), 1);
assert_eq!(lines.line_of(found[0].start) + 1, 4);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(f.line, f.message) for f in trex.Library.load("vault.trex").check(path="notes.txt")]
[(4, 'a password outside the vault')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Invoke-TrexRule -Path ./notes.txt -RuleFile ./vault.trex | Select-Object Region, Message

Region Message
------ -------
4:1    a password outside the vault
```
{{< /tab >}}
{{< /tabs >}}

With `unless` or `record`, the finding covers the whole record. In this form of a rule, `meta.KEY = TEXT` is the line for
extra data.

## Output

| Option of `trex scan --rules` | Output |
|---|---|
| None | The place, the severity, the message, the name of the rule, and the fix. |
| `--format TEMPLATE` | A line of your own for each finding. |
| `--github` | The form that GitHub shows beside the changed lines. |
| `--sarif` | A SARIF file, which many code review services can read. |
| `--fix` | The files are changed. With `--dry-run`, only the changes are printed. |

The command ends with exit status 1 if there is a finding with the severity `error`. A folder in place of a rules file
means all `.trex` files in it.

A rule is also a name. `\{private_ip}` is its pattern, and a [`test` line](../tests/) can test it.

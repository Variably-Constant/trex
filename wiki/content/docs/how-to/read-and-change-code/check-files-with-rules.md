---
title: Check files with rules
linkTitle: Check files with rules
weight: 4
aliases:
  - /docs/how-to/lint-with-rules/
---

A project replaces the function `get_price` with `fetch_price`, and every call to `fetch` needs a timeout. New
code can break these rules. This guide writes the rules into one file, checks the code with them, and runs the
check on a server for each change.

## The code

```console
$ cat shop/cart.py
import prices

def total(cart):
    # TODO: use the currency of the customer
    return sum(prices.get_price(item.id, "EUR") for item in cart)
$ cat shop/client.py
def load(url):
    page = fetch(url, timeout=5)
    return fetch(url + "/next")
```

Line 5 of `cart.py` uses the old name. Line 3 of `client.py` has a call without a timeout.

## One search for each rule

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n '"get_price"' shop/
shop/cart.py:5:    return sum(prices.get_price(item.id, "EUR") for item in cart)

$ trex -n '"fetch" !~#("timeout") \B(.*)' shop/
shop/client.py:3:    return fetch(url + "/next")
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let cart = r#"    return sum(prices.get_price(item.id, "EUR") for item in cart)"#;
let old_name = trex::parse(r#""get_price""#).expect("valid pattern");
assert!(trex::is_match(&old_name, cart.as_bytes()));

let client = r#"def load(url):
    page = fetch(url, timeout=5)
    return fetch(url + "/next")
"#;
let no_timeout = trex::parse(r#""fetch" !~#("timeout") \B(.*)"#).expect("valid pattern");
let lines: Vec<&str> = client.lines().filter(|line| trex::is_match(&no_timeout, line.as_bytes())).collect();
assert_eq!(lines, [r#"    return fetch(url + "/next")"#]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for pattern in ['"get_price"', r'"fetch" !~#("timeout") \B(.*)']:
...     for line in trex.Pattern(pattern).grep(path="shop/"):
...         print(line.path, line.number, line.text)
shop/cart.py 5     return sum(prices.get_price(item.id, "EUR") for item in cart)
shop/client.py 3     return fetch(url + "/next")
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> foreach ($pattern in '"get_price"', '"fetch" !~#("timeout") \B(.*)') {
>>     Select-TrexMatch $pattern -Path ./shop | ForEach-Object { "$(Split-Path -Leaf $_.Path) line $($_.LineNumber): $($_.Text)" }
>> }
cart.py line 5: get_price
client.py line 3: fetch(url + "/next")
```
{{< /tab >}}
{{< /tabs >}}

The two searches find both places. But each person on the team needs both patterns, and the output does not
explain what is wrong.

## Write a rules file

A rules file is a text file. Each rule has a name, a severity, a message and a pattern:

```console
$ cat rules.trex
# The function has a new name.
rule old_name error "write fetch_price in place of get_price" = "get_price"
fix old_name = fetch_price

# A call without a timeout can wait forever.
rule no_timeout error "this call to fetch has no timeout" = "fetch" !~#("timeout") \B(.*)

rule todo note "a TODO in ${path:name}" = "TODO"
```

| Part | What it does |
|---|---|
| `rule old_name` | Starts a rule and gives it a name. A name can have letters, digits and `_`. |
| `error` | Is the severity: `error`, `warning` or `note`. |
| `"write fetch_price ..."` | Is the message for the person who fixes the code. |
| `= "get_price"` | Is the TREX pattern to search for. |
| `fix old_name = fetch_price` | Is the new text for each match. A rule does not need a fix. |
| `${path:name}` | Writes the name of the file into the message. |

## Check the files

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --rules rules.trex shop/
shop/cart.py:4:7: note: a TODO in cart.py [todo]
shop/cart.py:5:23: error: write fetch_price in place of get_price [old_name]
  fix: "fetch_price"
shop/client.py:3:12: error: this call to fetch has no timeout [no_timeout]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let rules = r#"rule no_timeout error "this call to fetch has no timeout" = "fetch" !~#("timeout") \B(.*)
rule todo note "a TODO in ${path:name}" = "TODO"
"#;
let code = r#"def load(url):
    page = fetch(url, timeout=5)
    return fetch(url + "/next")
"#;
let mut set = trex::ShapeSet::new();
set.declare_text(rules).expect("a rules file");
let check = trex::rule_scan::RuleScan::new(set).expect("valid rules");
let lines = trex::files::LineIndex::new(code.as_bytes());
let found = check.findings(Some("shop/client.py"), code.as_bytes(), &lines, None).expect("findings");
assert_eq!(found.len(), 1);
assert_eq!(check.rules()[found[0].rule].name, "no_timeout");
assert_eq!(lines.line_of(found[0].start) + 1, 3);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> rules = trex.Library.load("rules.trex")
>>> for f in rules.check(path="shop/"):
...     print(f.path, f.line, f.severity, f.message)
shop/cart.py 4 note a TODO in cart.py
shop/cart.py 5 error write fetch_price in place of get_price
shop/client.py 3 error this call to fetch has no timeout
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Invoke-TrexRule -Path ./shop -RuleFile ./rules.trex | Format-Table Rule, Severity, Region, Message

Rule       Severity Region Message
----       -------- ------ -------
todo           Note 4:7    a TODO in cart.py
old_name      Error 5:23   write fetch_price in place of get_price
no_timeout    Error 3:12   this call to fetch has no timeout
```
{{< /tab >}}
{{< /tabs >}}

Each result has the file, the line, the column, the severity, the message and the name of the rule.

The command ends with exit status 1 when an `error` rule finds something, so a script can stop. Results of
`warning` and `note` rules are printed, but the exit status is 0.

## Let TREX fix the code

`--fix` replaces each match of a rule that has a `fix` line. Add `--dry-run` to see the changes first:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --rules rules.trex shop/ --fix --dry-run
--- shop/cart.py
+++ shop/cart.py
@@ -2,4 +2,4 @@

 def total(cart):
     # TODO: use the currency of the customer
-    return sum(prices.get_price(item.id, "EUR") for item in cart)
+    return sum(prices.fetch_price(item.id, "EUR") for item in cart)

$ trex scan --rules rules.trex shop/ --fix
shop/cart.py: 1 replacement
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = b"total = prices.get_price(7)\n";
let mut set = trex::ShapeSet::new();
set.declare_text("rule old_name error \"write fetch_price\" = \"get_price\"\nfix old_name = fetch_price\n").expect("a rules file");
let check = trex::rule_scan::RuleScan::new(set).expect("valid rules");
let lines = trex::files::LineIndex::new(code);
let (edits, _) = check.fix_edits("cart.py", code, &lines).expect("the fixes");
let fixed = trex::files::written(code, &edits, trex::files::ReadAs::Decoded);
assert_eq!(fixed, b"total = prices.fetch_price(7)\n");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> print(rules.fix("shop/", dry_run=True), end="")
--- shop/cart.py
+++ shop/cart.py
@@ -2,4 +2,4 @@
<BLANKLINE>
 def total(cart):
     # TODO: use the currency of the customer
-    return sum(prices.get_price(item.id, "EUR") for item in cart)
+    return sum(prices.fetch_price(item.id, "EUR") for item in cart)
>>> rules.fix("shop/")
1
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Invoke-TrexRule -Path ./shop -RuleFile ./rules.trex -Fix
PS> Get-Content -Path ./shop/cart.py
import prices

def total(cart):
    # TODO: use the currency of the customer
    return sum(prices.fetch_price(item.id, "EUR") for item in cart)
```
{{< /tab >}}
{{< /tabs >}}

The rule `no_timeout` has no `fix` line, because only a person can choose the timeout.

## Run the check for each change

A CI service, such as GitHub Actions, runs commands on a server for each change. This step stops the change
when an `error` rule finds something:

```yaml
- name: Check the code
  run: trex scan --rules rules.trex --github shop/
```

With `--github`, TREX prints the results in the form that GitHub shows beside the changed lines. The old name is
already fixed, so two results are left:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --rules rules.trex --github shop/
::notice file=shop/cart.py,line=4,col=7,endLine=4,endColumn=11,title=todo::a TODO in cart.py
::error file=shop/client.py,line=3,col=12,endLine=3,endColumn=32,title=no_timeout::this call to fetch has no timeout
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let client = br#"def load(url):
    page = fetch(url, timeout=5)
    return fetch(url + "/next")
"#;
let rule = r#"rule no_timeout error "this call to fetch has no timeout" = "fetch" !~#("timeout") \B(.*)"#;
let mut set = trex::ShapeSet::new();
set.declare_text(rule).expect("a rules file");
let check = trex::rule_scan::RuleScan::new(set).expect("valid rules");
let lines = trex::files::LineIndex::new(client);
let found = check.findings(Some("shop/client.py"), client, &lines, None).expect("findings");
let line = check.github_line(Some("shop/client.py"), client, &lines, &found[0]);
assert!(line.starts_with("::error file=shop/client.py,line=3,col=12"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for f in rules.check(path="shop/"):
...     print(f.github())
::notice file=shop/cart.py,line=4,col=7,endLine=4,endColumn=11,title=todo::a TODO in cart.py
::error file=shop/client.py,line=3,col=12,endLine=3,endColumn=32,title=no_timeout::this call to fetch has no timeout
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Invoke-TrexRule -Path ./shop -RuleFile ./rules.trex -GitHub
::notice file=C%3A/Temp/demo/shop/cart.py,line=4,col=7,endLine=4,endColumn=11,title=todo::a TODO in cart.py
::error file=C%3A/Temp/demo/shop/client.py,line=3,col=12,endLine=3,endColumn=32,title=no_timeout::this call to fetch has no timeout
```
{{< /tab >}}
{{< /tabs >}}

`--sarif` prints a SARIF file, which GitHub, GitLab and other services can read. PowerShell has the option
`-Sarif`, and Python the function `trex.sarif`.

## A second example: settings files

These rules find risky settings before a program is installed:

```console
$ cat deploy.trex
rule debug_on error "debug mode is on" = "debug" "=" "true"
fix debug_on = debug = false
files debug_on = *.ini

rule plain_password error "a password in the file" = "password" "=" !~("$") .
rule public_port warning "port ${port} is open to every address" = "0.0.0.0" ":" \N:port
rule long_wait warning "a timeout of ${time}, the limit is 60s" = "timeout" "=" \R{>60s}:time
$ cat conf/shop.ini
listen = 0.0.0.0:8080
timeout = 5m
debug = true
password = $DB_PASSWORD
$ cat conf/mail.ini
listen = 127.0.0.1:25
timeout = 30s
password = hunter2
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --rules deploy.trex conf/
conf/mail.ini:3:1: error: a password in the file [plain_password]
conf/shop.ini:1:10: warning: port 8080 is open to every address [public_port]
conf/shop.ini:2:1: warning: a timeout of 5m, the limit is 60s [long_wait]
conf/shop.ini:3:1: error: debug mode is on [debug_on]
  fix: "debug = false"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let rules = r#"rule debug_on error "debug mode is on" = "debug" "=" "true"
fix debug_on = debug = false
files debug_on = *.ini

rule plain_password error "a password in the file" = "password" "=" !~("$") .
rule public_port warning "port ${port} is open to every address" = "0.0.0.0" ":" \N:port
rule long_wait warning "a timeout of ${time}, the limit is 60s" = "timeout" "=" \R{>60s}:time
"#;
let settings = b"listen = 0.0.0.0:8080
timeout = 5m
debug = true
password = $DB_PASSWORD
";
let mut set = trex::ShapeSet::new();
set.declare_text(rules).expect("a rules file");
let check = trex::rule_scan::RuleScan::new(set).expect("valid rules");
let lines = trex::files::LineIndex::new(settings);
let found = check.findings(Some("conf/shop.ini"), settings, &lines, None).expect("findings");
let messages: Vec<&str> = found.iter().map(|f| f.message.as_str()).collect();
assert_eq!(messages, ["port 8080 is open to every address", "a timeout of 5m, the limit is 60s", "debug mode is on"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for f in trex.Library.load("deploy.trex").check(path="conf/"):
...     print(f.path, f.line, f.severity, f.message)
conf/mail.ini 3 error a password in the file
conf/shop.ini 1 warning port 8080 is open to every address
conf/shop.ini 2 warning a timeout of 5m, the limit is 60s
conf/shop.ini 3 error debug mode is on
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Invoke-TrexRule -Path ./conf -RuleFile ./deploy.trex | Format-Table Rule, Severity, Region, Message

Rule           Severity Region Message
----           -------- ------ -------
plain_password    Error 3:1    a password in the file
public_port     Warning 1:10   port 8080 is open to every address
long_wait       Warning 2:1    a timeout of 5m, the limit is 60s
debug_on          Error 3:1    debug mode is on
```
{{< /tab >}}
{{< /tabs >}}

| Rule | What it finds |
|---|---|
| `debug_on` | The setting `debug = true`. The `files` line limits the rule to files that end with `.ini`. |
| `plain_password` | A password that does not start with `$`. `$DB_PASSWORD` is read from the environment, so it is correct. |
| `public_port` | The address `0.0.0.0` with a port. The pattern saves the port, and the message writes it. |
| `long_wait` | A timeout of more than 60 seconds, in any unit. `5m` is 300 seconds. |

## Common mistakes

### A correct place is reported

Add an `unless` line with a word, and write that word on the lines that are correct:

```console
$ cat names.trex
rule old_name error "write fetch_price in place of get_price" = "get_price"
unless old_name = "allow_old_name"
$ cat prices.py
def get_price(id):  # allow_old_name
    return fetch_price(id, "EUR")
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --rules names.trex prices.py
no finding
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let rules = r#"rule old_name error "write fetch_price in place of get_price" = "get_price"
unless old_name = "allow_old_name"
"#;
let code = br#"def get_price(id):  # allow_old_name
    return fetch_price(id, "EUR")
"#;
let mut set = trex::ShapeSet::new();
set.declare_text(rules).expect("a rules file");
let check = trex::rule_scan::RuleScan::new(set).expect("valid rules");
let lines = trex::files::LineIndex::new(code);
assert!(check.findings(Some("prices.py"), code, &lines, None).expect("findings").is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Library.load("names.trex").check(path="prices.py")
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> @(Invoke-TrexRule -Path ./prices.py -RuleFile ./names.trex).Count
0
```
{{< /tab >}}
{{< /tabs >}}

### A rule finds too much or nothing

Write examples for the rule into the file, in a `test` line:

```console
$ cat timeout.trex
rule no_timeout error "no timeout" = "fetch" !~#("timeout") \B(.*)
test no_timeout accepts "fetch(url)" rejects "fetch(url, timeout=5)"
```

This command checks the examples:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex lib --test timeout.trex
timeout.trex: 1 test passed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let rules = r#"rule no_timeout error "no timeout" = "fetch" !~#("timeout") \B(.*)
test no_timeout accepts "fetch(url)" rejects "fetch(url, timeout=5)"
"#;
let mut set = trex::ShapeSet::new();
set.declare_text(rules).expect("a rules file");
assert!(set.run_tests().is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(test.name, test.passed) for test in trex.Library.load("timeout.trex").test()]
[('no_timeout', True)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Test-TrexAtom -Library (New-TrexLibrary -Path ./timeout.trex) | Select-Object Name, Passed

Name       Passed
----       ------
no_timeout   True
```
{{< /tab >}}
{{< /tabs >}}

### A key in a JSON file is not found

In JSON, `"password"` is one token together with its quotes. Write the quotes in the pattern as well:
`"\"password\"" ":" \Q`.

## Next steps

- [Match calls and brackets](../match-calls-and-brackets/) explains the pattern for calls without a timeout.
- [Rename across files](../rename-across-files/) changes a name everywhere.
- [Test your declarations](../../teach-trex-your-formats/test-your-declarations/) has more about `test` lines.
- [Rules](../../../reference/pattern-files/rules/) in the reference lists every field.

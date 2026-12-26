---
title: Find deep nesting
linkTitle: Find deep nesting
weight: 5
aliases:
  - /docs/how-to/find-deep-nesting/
---

An `if` inside a loop inside another `if` is hard to read and hard to test. This guide finds such code in a
whole project, and makes a rule that reports it when somebody adds more. It works for code with brackets, such
as JavaScript, C and Java, and a second example does the same for Python.

## The code

```console
$ cat shop/checkout.js
function checkout(cart, user) {
  for (const item of cart.items) {
    if (item.available) {
      if (user.country === "DE") {
        if (item.price > 100) {
          sendTax(item);
        }
      }
    }
  }
  return cart.total;
}
$ cat shop/total.js
function total(cart) {
  if (cart.empty) return 0;
  return cart.items.length;
}
```

The `if` in line 5 of `checkout.js` is inside four blocks: the function, the loop and two other `if` blocks.

## A search for the word finds every `if`

This search counts the lines with an `if` in each file:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -c if shop/
shop/checkout.js:3
shop/total.js:1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = r#"function checkout(cart, user) {
  for (const item of cart.items) {
    if (item.available) {
      if (user.country === "DE") {
        if (item.price > 100) {
          sendTax(item);
        }
      }
    }
  }
  return cart.total;
}
"#;
let word = trex::parse(r#""if""#).expect("valid pattern");
assert_eq!(code.lines().filter(|line| trex::is_match(&word, line.as_bytes())).count(), 3);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import collections, trex
>>> collections.Counter(line.path for line in trex.Pattern('"if"').grep(path="shop/"))
Counter({'shop/checkout.js': 3, 'shop/total.js': 1})
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"if"' -Path ./shop -Count | ForEach-Object { "$(Split-Path -Leaf $_.Path) $($_.Count)" }
checkout.js 3
total.js 1
```
{{< /tab >}}
{{< /tabs >}}

The number does not show how deep each `if` is. A search for spaces at the start of the line depends on the
style of each file.

## Find the deep places

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@nested>=4 ("if" | "for" | "while")' shop/
shop/checkout.js:5:9: "if"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = r#"function checkout(cart, user) {
  for (const item of cart.items) {
    if (item.available) {
      if (user.country === "DE") {
        if (item.price > 100) {
          sendTax(item);
        }
      }
    }
  }
  return cart.total;
}
"#;
let deep = trex::parse(r#"@nested>=4 ("if" | "for" | "while")"#).expect("valid pattern");
let lines = trex::files::LineIndex::new(code.as_bytes());
let found: Vec<usize> = trex::scan(&deep, code.as_bytes()).iter().map(|m| lines.line_of(m.range().start) + 1).collect();
assert_eq!(found, [5]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> code = open("shop/checkout.js").read()
>>> for m in trex.Pattern('@nested>=4 ("if" | "for" | "while")').scan(code):
...     print("line", code.count("\n", 0, m.start) + 1, m.text)
line 5 if
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@nested>=4 ("if" | "for" | "while")' -Path ./shop | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         5 if
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `@nested>=4` | Requires at least four open brackets before this place. |
| `("if" \| "for" \| "while")` | Matches one of the three words. |

TREX counts all kinds of brackets: `{`, `(` and `[`. A bracket inside a quoted text does not count.

This search needs `trex scan`. The default command reads each line alone, so it cannot count brackets that were
opened on earlier lines.

## Choose the number

| Place of the `if` | Depth |
|---|---|
| In a function | 1 |
| In a method of a class | 2 |
| In one more block, such as a loop | One more |

Start with a high number, such as 6. Fix the places in the list, and then use a smaller number.

`trex stress` prints the depth of the deepest place in a file as `max depth`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex stress shop/checkout.js
trex stress: 236 bytes, 60 tokens, max depth 6, 14 peak(s), 6 fracture(s)
  peak load: 118 (depth 5, strain 5)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = br#"function checkout(cart, user) {
  for (const item of cart.items) {
    if (item.available) {
      if (user.country === "DE") {
        if (item.price > 100) {
          sendTax(item);
        }
      }
    }
  }
  return cart.total;
}
"#;
assert_eq!(trex::stress::analyze_bytes(code).max_depth, 6);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> trex.axes.stress(code).max_depth
6
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexStress -Path ./shop/checkout.js).MaxDepth
6
```
{{< /tab >}}
{{< /tabs >}}

The depth is 6 here, because the brackets of `sendTax(item)` count too.

## Report new places

Write the search as a rule, and run it for each change:

```console
$ cat nesting.trex
rule deep_code warning "this ${0} is inside four blocks" = @nested>=4 ("if" | "for" | "while")
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --rules nesting.trex shop/
shop/checkout.js:5:9: warning: this if is inside four blocks [deep_code]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let rule = r#"rule deep_code warning "this ${0} is inside four blocks" = @nested>=4 ("if" | "for" | "while")
"#;
let code = br#"function checkout(cart, user) {
  for (const item of cart.items) {
    if (item.available) {
      if (user.country === "DE") {
        if (item.price > 100) {
          sendTax(item);
        }
      }
    }
  }
  return cart.total;
}
"#;
let mut set = trex::ShapeSet::new();
set.declare_text(rule).expect("a rules file");
let check = trex::rule_scan::RuleScan::new(set).expect("valid rules");
let lines = trex::files::LineIndex::new(code);
let found = check.findings(Some("shop/checkout.js"), code, &lines, None).expect("findings");
assert_eq!(found[0].message, "this if is inside four blocks");
assert_eq!(lines.line_of(found[0].start) + 1, 5);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for f in trex.Library.load("nesting.trex").check(path="shop/"):
...     print(f.path, f.line, f.severity, f.message)
shop/checkout.js 5 warning this if is inside four blocks
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Invoke-TrexRule -Path ./shop -RuleFile ./nesting.trex | Format-Table Rule, Severity, Region, Message

Rule      Severity Region Message
----      -------- ------ -------
deep_code  Warning 5:9    this if is inside four blocks
```
{{< /tab >}}
{{< /tabs >}}

[Check files with rules](../check-files-with-rules/) shows how to run it on a server.

## A second example: Python code

Python has no brackets around blocks. The number of spaces at the start of a line shows the depth, so a regular
expression finds the deep places:

```console
$ cat report.py
def report(orders):
    for order in orders:
        if order.paid:
            for item in order.items:
                if item.tax:
                    print(item.name, item.tax)
    return len(orders)
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n '^ {16,}(if|for|while)\b' report.py
5:                if item.tax:
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = "def report(orders):
    for order in orders:
        if order.paid:
            for item in order.items:
                if item.tax:
                    print(item.name, item.tax)
    return len(orders)
";
let deep = trex::parse_bytes(r"^ {16,}(if|for|while)\b").expect("valid pattern");
let numbers: Vec<usize> = (1..).zip(code.lines()).filter(|(_, line)| trex::is_match(&deep, line.as_bytes())).map(|(n, _)| n).collect();
assert_eq!(numbers, [5]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r"^ {16,}(if|for|while)\b").grep(open("report.py").read()):
...     print(line.number, line.text)
5                 if item.tax:
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '^ {16,}(if|for|while)\b' -Path ./report.py | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         5                 if
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `^` | Is the start of the line. |
| ` {16,}` | Matches 16 spaces or more: four levels with four spaces each. |
| `(if\|for\|while)\b` | Matches one of the three words. `\b` is the end of the word. |

`--indentation` prints how a file is indented. `widest` is the largest indentation:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex stress report.py --indentation
trex stress: 204 bytes, 43 tokens, max depth 1, 0 peak(s), 0 fracture(s)
  peak load: 7 (depth 1, strain 7)
  indentation: 7 lines, 0 blank, 6 indented, 0 with tabs, 0 mixed
    step 4 bytes, widest 20 (5 steps), rise 20, fall 16
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = b"def report(orders):
    for order in orders:
        if order.paid:
            for item in order.items:
                if item.tax:
                    print(item.name, item.tax)
    return len(orders)
";
let lines = trex::nesting::IndentProfile::of_lines(code, 0, code.len());
assert_eq!((lines.step, lines.widest), (4, 20));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> lines = trex.axes.stress(path="report.py", indentation=True).indentation
>>> lines.step, lines.widest
(4, 20)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexStress -Path ./report.py -Indentation).Indentation | Format-List Step, Widest

Step   : 4
Widest : 20
```
{{< /tab >}}
{{< /tabs >}}

## Common mistakes

### A bracket is missing

TREX counts a bracket only when it has a partner. After a missing bracket, the depth is too small, and the search
finds nothing. `--unpaired` lists the brackets without a partner:

```console
$ cat broken.js
function total(cart) {
  if (cart.empty) {
    return round(cart.sum;
  }
  return cart.sum;
}
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex stress broken.js --unpaired
trex stress: 95 bytes, 27 tokens, max depth 1, 0 peak(s), 0 fracture(s)
  peak load: 3 (depth 1, strain 3)
  unpaired brackets: 5 of 9
    kind  opens  closes  unpaired opens  unpaired closes  unmet closes  unmet opens
    ()        3       2               1                0             0            1
    []        0       0               0                0             0            0
    {}        2       2               2                2             0            0
    @    21  {   if (cart.empty) {
    @    41  {     return round(cart.
    @    59  (cart.sum;   }   return
    @    72  }   return cart.sum; }
    @    93  }
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::nesting::{BracketProfile, unpaired};
use trex::profile::{AxisCtx, fold_tokens};

let code = b"function total(cart) {
  if (cart.empty) {
    return round(cart.sum;
  }
  return cart.sum;
}
";
let tokens = trex::lexer::lex(code);
let brackets: BracketProfile = fold_tokens(0, &tokens, &AxisCtx::new(code));
assert_eq!(brackets.unpaired_opens, [1, 0, 2]); // (, [ and {
let places: Vec<usize> = unpaired(&tokens).map(|i| tokens[i].start()).collect();
assert_eq!(places, [21, 41, 59, 72, 93]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> brackets = trex.axes.stress(path="broken.js", unpaired=True).unpaired
>>> [(kind.kind, kind.unmet_opens) for kind in brackets.kinds]
[('()', 1), ('[]', 0), ('{}', 0)]
>>> [(place.offset, place.text) for place in brackets.at]
[(21, '{'), (41, '{'), (59, '('), (72, '}'), (93, '}')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $unpaired = (Measure-TrexStress -Path ./broken.js -Unpaired).Unpaired
PS> $unpaired.Kinds | Format-Table Kind, Opens, Closes, UnmetOpens

Kind Opens Closes UnmetOpens
---- ----- ------ ----------
()       3      2          1
[]       0      0          0
{}       2      2          0

PS> $unpaired.At | Format-Table Offset, Text

Offset Text
------ ----
    21 {
    41 {
    59 (
    72 }
    93 }
```
{{< /tab >}}
{{< /tabs >}}

In the column `unmet opens`, the row `()` has a 1: one `(` has no closing bracket. The list starts each line
with the position of the bracket in the file. The `(` in line 3 is at position 59.

## Next steps

- [Match calls and brackets](../match-calls-and-brackets/) matches the text inside brackets.
- [Check files with rules](../check-files-with-rules/) runs this search for each change.
- [The stress axis](../../../reference/axes/stress/) describes the other numbers that `trex stress` prints.

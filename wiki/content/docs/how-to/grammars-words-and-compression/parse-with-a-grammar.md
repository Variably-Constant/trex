---
title: Parse with a grammar
linkTitle: Parse with a grammar
weight: 1
aliases:
  - /docs/how-to/parse-with-a-token-grammar/
---

People write alert rules such as `cpu > 90 and disk > 80 or errors > 5` into a settings file. A program has to check
that each rule is complete, and which parts belong together. This guide describes the rules with a grammar, and TREX
does both.

## A pattern is not enough

A pattern finds one comparison in the text:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W ">" \N' --text 'cpu > 90 and disk > 80 or errors > 5'
[0..8] "cpu > 90"
[13..22] "disk > 80"
[26..36] "errors > 5"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "cpu > 90 and disk > 80 or errors > 5";
let check = trex::parse(r#"\W ">" \N"#).expect("valid pattern");
let found: Vec<&str> = trex::scan(&check, text.as_bytes()).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, ["cpu > 90", "disk > 80", "errors > 5"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r'\W ">" \N').scan("cpu > 90 and disk > 80 or errors > 5")]
['cpu > 90', 'disk > 80', 'errors > 5']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\W ">" \N' -InputObject 'cpu > 90 and disk > 80 or errors > 5' -Raw
cpu > 90
disk > 80
errors > 5
```
{{< /tab >}}
{{< /tabs >}}

It does not show whether `disk > 80` belongs to the `and` before it or to the `or` after it. It also does not show
that a rule such as `cpu > 90 and disk >` has a part missing.

## Write the grammar

A grammar is a list of named parts. Each part is made of tokens and other parts:

```console
$ cat alerts.grammar
rule  := <rule> "or" <both> | <both>
both  := <both> "and" <check> | <check>
check := ident <op> number | "(" <rule> ")"
op    := ">" | "<" | "="
```

| Part | What it means |
|---|---|
| `rule :=` | Starts the description of the part `rule`. The first part in the file is the whole text. |
| `<both>` | Is another part of the grammar. |
| `"or"` | Is exactly this token. |
| `ident` and `number` | Are any word and any number. |
| `\|` | Separates the alternatives. |

`and` is stronger than `or` because `both` is a part of `rule`. A part can contain itself, so a rule can have any
number of comparisons.

## Parse a text

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex grammar alerts.grammar --text 'cpu > 90 and disk > 80 or errors > 5'
(rule (both (check cpu > 90) and (check disk > 80)) or (check errors > 5))

$ trex grammar alerts.grammar --text 'cpu > 90 and (disk > 80 or errors > 5)'
(both (check cpu > 90) and (check ( (rule (check disk > 80) or (check errors > 5)) )))

$ trex grammar alerts.grammar --text 'cpu > 90 and disk >'
no parse
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let alerts = trex::Grammar::parse(r#"rule  := <rule> "or" <both> | <both>
both  := <both> "and" <check> | <check>
check := ident <op> number | "(" <rule> ")"
op    := ">" | "<" | "="
"#).expect("a grammar");
let tree = alerts.parse_input(b"cpu > 90 and disk > 80 or errors > 5").expect("a complete rule");
assert_eq!(tree.sexpr(), "(rule (both (check cpu > 90) and (check disk > 80)) or (check errors > 5))");
assert!(!alerts.recognizes(b"cpu > 90 and disk >"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> alerts = trex.Grammar(open("alerts.grammar").read())
>>> alerts.parse("cpu > 90 and disk > 80 or errors > 5").expression
'(rule (both (check cpu > 90) and (check disk > 80)) or (check errors > 5))'
>>> alerts.accepts("cpu > 90 and disk >")
False
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $alerts = New-TrexGrammar -Path ./alerts.grammar
PS> $alerts.Parse('cpu > 90 and disk > 80 or errors > 5').Expression
(rule (both (check cpu > 90) and (check disk > 80)) or (check errors > 5))

PS> $alerts.Test('cpu > 90 and disk >')
False
```
{{< /tab >}}
{{< /tabs >}}

The result shows each part in round brackets. In the first rule, the `and` part is inside the `or` part, so the two
comparisons on the left belong together. In the second rule, the brackets of the text change that. The third rule is
not complete, and TREX prints `no parse`.

## A second example: a price formula

A formula has the same structure. `*` and `/` are stronger than `+` and `-`, so they are in the inner part:

```console
$ cat price.grammar
sum   := <sum> "+" <item> | <sum> "-" <item> | <item>
item  := <item> "*" <value> | <item> "/" <value> | <value>
value := number | ident | "(" <sum> ")"
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex grammar price.grammar --text 'price * count + shipping'
(sum (item price * count) + shipping)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let price = trex::Grammar::parse(r#"sum   := <sum> "+" <item> | <sum> "-" <item> | <item>
item  := <item> "*" <value> | <item> "/" <value> | <value>
value := number | ident | "(" <sum> ")"
"#).expect("a grammar");
let tree = price.parse_input(b"price * count + shipping").expect("a complete formula");
assert_eq!(tree.sexpr(), "(sum (item price * count) + shipping)");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Grammar(open("price.grammar").read()).parse("price * count + shipping").expression
'(sum (item price * count) + shipping)'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (New-TrexGrammar -Path ./price.grammar).Parse('price * count + shipping').Expression
(sum (item price * count) + shipping)
```
{{< /tab >}}
{{< /tabs >}}

The product `price * count` is one part, and the sum adds `shipping` to it.

## Common mistakes

### The grammar can read a text in two ways

This shorter grammar has only one part, so nothing shows whether `and` or `or` is stronger. `--count` prints the
number of ways to read the text:

```console
$ cat flat.grammar
rule := <rule> "and" <rule> | <rule> "or" <rule> | ident ">" number
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex grammar flat.grammar --text 'cpu > 90 and disk > 80 or errors > 5' --count
2

$ trex grammar alerts.grammar --text 'cpu > 90 and disk > 80 or errors > 5' --count
1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let flat = trex::Grammar::parse(r#"rule := <rule> "and" <rule> | <rule> "or" <rule> | ident ">" number
"#).expect("a grammar");
assert_eq!(flat.count_parses(b"cpu > 90 and disk > 80 or errors > 5"), 2);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> flat = trex.Grammar(open("flat.grammar").read())
>>> rule = "cpu > 90 and disk > 80 or errors > 5"
>>> flat.count(rule), alerts.count(rule)
(2, 1)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $flat = New-TrexGrammar -Path ./flat.grammar
PS> Invoke-TrexGrammar $flat 'cpu > 90 and disk > 80 or errors > 5' -Count
2

PS> Invoke-TrexGrammar $alerts 'cpu > 90 and disk > 80 or errors > 5' -Count
1
```
{{< /tab >}}
{{< /tabs >}}

A good grammar gives 1 for each text. Use one part for each level of strength, as in `alerts.grammar`.

### The name of a part has a typing mistake

In this grammar, the second line uses `<chek>`, and the third line describes `check`. TREX reads the whole grammar
before the text, so it finds the mistake at once:

```console
$ cat wrong-name.grammar
rule  := <rule> "or" <group> | <group>
group := <group> "and" <chek> | <chek>
check := ident ">" number
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex grammar wrong-name.grammar --text 'cpu > 90'
trex: grammar error at line 2: <chek> names no rule; did you mean <check>?
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let wrong_name = trex::Grammar::parse(r#"rule  := <rule> "or" <group> | <group>
group := <group> "and" <chek> | <chek>
check := ident ">" number
"#);
let error = wrong_name.expect_err("a part without a description");
assert_eq!(error.to_string(), "grammar error at line 2: <chek> names no rule; did you mean <check>?");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> try:
...     trex.Grammar(open("wrong-name.grammar").read())
... except ValueError as error:
...     print(error)
grammar error at line 2: <chek> names no rule; did you mean <check>?
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> try { New-TrexGrammar -Path ./wrong-name.grammar } catch { $_.Exception.Message }
grammar error at line 2: <chek> names no rule; did you mean <check>?
```
{{< /tab >}}
{{< /tabs >}}

A name in `<` and `>` must be at the start of a line of the grammar. Correct `<chek>`, and the text gets its tree.

### A sign of two characters is not found

`">="` is two tokens. Write `">" "="` in the grammar.

## Next steps

- [Split words that run together](../split-run-together-words/) uses a grammar to choose between words.
- [Grammars](../../../reference/tools/grammars/) in the reference lists every form, and how to give weights to the
  alternatives.

---
title: Brackets and structures
linkTitle: Brackets and structures
weight: 13
---

`\B(A)` matches an opening bracket, a content that matches A, and the correct closing bracket. Brackets inside the content are
counted, so the match ends at the right place:

```console
$ cat orders.js
save(order(41), user("anna"))
load(41)
close()
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W \B(.*)' orders.js -H
orders.js:1:1: "save(order(41), user(\"anna\"))"
orders.js:2:1: "load(41)"
orders.js:3:1: "close()"
$ trex scan '\W \B(\N)' orders.js -H
orders.js:1:6: "order(41)"
orders.js:2:1: "load(41)"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = r#"save(order(41), user("anna"))
load(41)
close()
"#;
let find = |pattern: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(find(r"\W \B(.*)"), [r#"save(order(41), user("anna"))"#, "load(41)", "close()"]);
assert_eq!(find(r"\W \B(\N)"), ["order(41)", "load(41)"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"\W \B(.*)").scan(open("orders.js").read())]
['save(order(41), user("anna"))', 'load(41)', 'close()']
>>> [m.text for m in trex.Pattern(r"\W \B(\N)").scan(open("orders.js").read())]
['order(41)', 'load(41)']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\W \B(.*)' -Path ./orders.js -Raw
save(order(41), user("anna"))
load(41)
close()

PS> Select-TrexMatch '\W \B(\N)' -Path ./orders.js -Raw
order(41)
load(41)
```
{{< /tab >}}
{{< /tabs >}}

| Pattern | Matches |
|---|---|
| `\B` | A pair of brackets of any kind, with its content. |
| `\B(A)`, `\B[A]`, `\B{A}` | A pair of this kind whose content matches A. |
| `\B(.*)` | A pair of round brackets with any content. |
| `\B()` | A pair of round brackets without content. |
| `\W \B(.*)` | A function call. |

In the first example, the match of `save(...)` contains the call `order(41)`. A search does not look for more matches inside a
match, so `order(41)` is found only by the second pattern. For a condition on the content of brackets, see
[Conditions on the surroundings](../conditions-on-the-surroundings/).

## Short names

| Pattern | Matches | Example |
|---|---|---|
| `@call` | A name and round brackets. | `save(a, b)` |
| `@block` | Curly brackets. | `{ a: 1 }` |
| `@nesting` | Any brackets, as `\B`. | `[1, 2]` |
| `@assignment` | A name and `=`. | `x =` |
| `@kv` | A name and `:` or `=`. | `port:` |
| `@flag` | An option of a command, without its value. | `-v`, `--no-pager` |
| `@list` | Values with commas between them. | `1, 2, 3` |
| `@range` | Two numbers with `..`, `-` or `:` between them. | `1..5` |
| `@string`, `@number`, `@ident` | A quoted text, a number or a word. | `"a"`, `42`, `name` |

## A picture of the tokens

`#"..."` shows the order of the tokens. `W` is a word, `N` is a number, `.` is any token, and every other character is itself:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '#"W(N,N)"' --text 'resize(640, 480) move(x, 3) wait(5)'
[0..16] "resize(640, 480)"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "resize(640, 480) move(x, 3) wait(5)";
let pattern = trex::parse(r#"#"W(N,N)""#).expect("valid pattern");
let found: Vec<&str> = trex::scan(&pattern, text.as_bytes()).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, ["resize(640, 480)"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern('#"W(N,N)"').scan("resize(640, 480) move(x, 3) wait(5)")]
['resize(640, 480)']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '#"W(N,N)"' -InputObject 'resize(640, 480) move(x, 3) wait(5)' -Raw
resize(640, 480)
```
{{< /tab >}}
{{< /tabs >}}

## Supertokens

A supertoken is a group of tokens that TREX reads as one unit, such as a call or a list. Each supertoken has a role, and
`trex tokens --super` lists them:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --super --text 'x = 1 ; save(a, b) ; port : 80 ; a, b, c ; 1 2 3'
[0..5] assign tokens=3
[8..12] call tokens=1
[13..17] plain tokens=3
[21..30] kv tokens=3
[33..40] list tokens=5
[43..48] numeric tokens=3
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "x = 1 ; save(a, b) ; port : 80 ; a, b, c ; 1 2 3";
let groups: Vec<(&str, &str)> = trex::supertoken::supertokens(text.as_bytes())
    .iter()
    .map(|g| (g.role.label(), &text[g.start..g.end]))
    .collect();
assert_eq!(
    groups,
    [("assign", "x = 1"), ("call", "save"), ("plain", "a, b"), ("kv", "port : 80"), ("list", "a, b, c"), ("numeric", "1 2 3")]
);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> text = "x = 1 ; save(a, b) ; port : 80 ; a, b, c ; 1 2 3"
>>> for g in trex.tokens(text, super=True):
...     print(g.role, text[g.start:g.end])
assign x = 1
call save
plain a, b
kv port : 80
list a, b, c
numeric 1 2 3
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexToken 'x = 1 ; save(a, b) ; port : 80 ; a, b, c ; 1 2 3' -Supertokens

Layer       Role    Start Length Fields
-----       ----    ----- ------ ------
supertokens assign      0      5 {[tokens, 3]}
supertokens call        8      4 {[tokens, 1]}
supertokens plain      13      4 {[tokens, 3]}
supertokens kv         21      9 {[tokens, 3]}
supertokens list       33      7 {[tokens, 5]}
supertokens numeric    43      5 {[tokens, 3]}
```
{{< /tab >}}
{{< /tabs >}}

`@super` is a position before the first token of a supertoken, and `@super:ROLE` is a position inside a supertoken with
this role:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@super:call \W' --text 'x = 1 ; save(a, b) ; port : 80 ; a, b, c'
[8..12] "save"
$ trex scan '@super:list .' --text 'x = 1 ; save(a, b) ; port : 80 ; a, b, c'
[33..34] "a"
[34..35] ","
[36..37] "b"
[37..38] ","
[39..40] "c"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "x = 1 ; save(a, b) ; port : 80 ; a, b, c";
let find = |pattern: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(find(r"@super:call \W"), ["save"]);
assert_eq!(find("@super:list ."), ["a", ",", "b", ",", "c"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r"@super:call \W").scan("x = 1 ; save(a, b) ; port : 80 ; a, b, c")]
['save']
>>> [m.text for m in trex.Pattern("@super:list .").scan("x = 1 ; save(a, b) ; port : 80 ; a, b, c")]
['a', ',', 'b', ',', 'c']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@super:call \W' -InputObject 'x = 1 ; save(a, b) ; port : 80 ; a, b, c' -Raw
save

PS> Select-TrexMatch '@super:list .' -InputObject 'x = 1 ; save(a, b) ; port : 80 ; a, b, c' -Raw
a
,
b
,
c
```
{{< /tab >}}
{{< /tabs >}}

| Role | Supertoken |
|---|---|
| `call` | A name before round brackets. |
| `assign` | A name, `=` and a value. |
| `kv` | A name, `:` and a value. |
| `list` | Values with commas between them. |
| `numeric` | Several numbers. |
| `plain` | Every other text. |

A database, a sound, a picture, a program and a piece of music have other roles.
[Other file formats](../other-files/) lists them.

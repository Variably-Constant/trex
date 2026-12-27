---
title: Sequences, choices and repetition
linkTitle: Sequences, choices, repetition
weight: 4
---

| Pattern | Matches |
|---|---|
| `A B` | A, and then B. The space in the pattern has no meaning. |
| `A \| B` | A or B. A has priority. |
| `A \|\| B` | A or B. The longer match has priority. |
| `A \|> B` | A or B. If A matches, TREX does not try B. |
| `A*`, `A+`, `A?` | A any number of times, at least once, or at most once. |
| `A{3}`, `A{2,4}` | A three times, or two to four times. |
| `(A B)` | A group, for example for a repetition: `(A B)+`. |
| `[A B]` | One token that is A or B. |
| `(?>A)` | A without a second attempt. |

## Choices

The three signs for a choice give different results when one side is the start of the other:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W | \W \W' --text 'a b'
[0..1] "a"
[2..3] "b"

$ trex scan '\W || \W \W' --text 'a b'
[0..3] "a b"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let find = |pattern: &str, text: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(find(r"\W | \W \W", "a b"), ["a", "b"]);
assert_eq!(find(r"\W || \W \W", "a b"), ["a b"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"\W | \W \W").scan("a b")]
['a', 'b']
>>> [m.text for m in trex.Pattern(r"\W || \W \W").scan("a b")]
['a b']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\W | \W \W' -InputObject 'a b' -Raw
a
b

PS> Select-TrexMatch '\W || \W \W' -InputObject 'a b' -Raw
a b
```
{{< /tab >}}
{{< /tabs >}}

`|` takes the first side that matches, so each word is a match of its own. `||` takes the longer side. If the rest of the
pattern does not match after that side, `|` and `||` try the other one.

`|>` takes the first side that matches and never the second one. In this example, the first side is `a`. The next token is
`b` and not `c`, so there is no match:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '("a" | "a" "b") "c"' --text 'a b c'
[0..5] "a b c"

$ trex scan '("a" |> "a" "b") "c"' --text 'a b c'
no match
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let find = |pattern: &str, text: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(find(r#"("a" | "a" "b") "c""#, "a b c"), ["a b c"]);
assert!(find(r#"("a" |> "a" "b") "c""#, "a b c").is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern('("a" | "a" "b") "c"').scan("a b c")]
['a b c']
>>> [m.text for m in trex.Pattern('("a" |> "a" "b") "c"').scan("a b c")]
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '("a" | "a" "b") "c"' -InputObject 'a b c' -Raw
a b c

PS> Select-TrexMatch '("a" |> "a" "b") "c"' -InputObject 'a b c' -Raw
```
{{< /tab >}}
{{< /tabs >}}

## Repetition

| Pattern | Which length it prefers |
|---|---|
| `A*`, `A+`, `A?`, `A{2,4}` | The longest. |
| `A*?`, `A+?`, `A??`, `A{2,4}?` | The shortest. |
| `A*+`, `A++`, `A?+` | Only the longest. It never gives a token back. |

The shortest form is useful between two known tokens:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"[" .*? "]"' --text '[a b] c [d]'
[0..5] "[a b]"
[8..11] "[d]"

$ trex scan '"[" .* "]"' --text '[a b] c [d]'
[0..11] "[a b] c [d]"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let find = |pattern: &str, text: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(find(r#""[" .*? "]""#, "[a b] c [d]"), ["[a b]", "[d]"]);
assert_eq!(find(r#""[" .* "]""#, "[a b] c [d]"), ["[a b] c [d]"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern('"[" .*? "]"').scan("[a b] c [d]")]
['[a b]', '[d]']
>>> [m.text for m in trex.Pattern('"[" .* "]"').scan("[a b] c [d]")]
['[a b] c [d]']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"[" .*? "]"' -InputObject '[a b] c [d]' -Raw
[a b]
[d]

PS> Select-TrexMatch '"[" .* "]"' -InputObject '[a b] c [d]' -Raw
[a b] c [d]
```
{{< /tab >}}
{{< /tabs >}}

`.*?` stops at the first `]`, and `.*` at the last one. Both also continue over the end of a line. In a log with a time
at the start of each line, `[^\T]*?` keeps a match on one line.

`(?>A)` and the third form keep only the longest match. The first pattern gives one number back for the last `\N`, and the
second one does not:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\N+ \N' --text '1 2 3'
[0..5] "1 2 3"

$ trex scan '(?>\N+) \N' --text '1 2 3'
no match
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let find = |pattern: &str, text: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(find(r"\N+ \N", "1 2 3"), ["1 2 3"]);
assert!(find(r"(?>\N+) \N", "1 2 3").is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r"\N+ \N").scan("1 2 3")]
['1 2 3']
>>> [m.text for m in trex.Pattern(r"(?>\N+) \N").scan("1 2 3")]
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\N+ \N' -InputObject '1 2 3' -Raw
1 2 3

PS> Select-TrexMatch '(?>\N+) \N' -InputObject '1 2 3' -Raw
```
{{< /tab >}}
{{< /tabs >}}

## Sets of tokens

A pattern in square brackets matches one token:

| Pattern | Matches one token that |
|---|---|
| `[A B]` | Is A or B. |
| `[^A B]` | Is not A and not B. |
| `[A && B]` | Is A and also B. |
| `[A -- B]` | Is A and not B. |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '[\N \W]+' --text 'a 1 , b'
[0..3] "a 1"
[6..7] "b"

$ trex scan '[\W && \h]' --text 'deadbeef xyz cafe'
[0..8] "deadbeef"
[13..17] "cafe"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let find = |pattern: &str, text: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(find(r"[\N \W]+", "a 1 , b"), ["a 1", "b"]);
assert_eq!(find(r"[\W && \h]", "deadbeef xyz cafe"), ["deadbeef", "cafe"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r"[\N \W]+").scan("a 1 , b")]
['a 1', 'b']
>>> [m.text for m in trex.Pattern(r"[\W && \h]").scan("deadbeef xyz cafe")]
['deadbeef', 'cafe']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '[\N \W]+' -InputObject 'a 1 , b' -Raw
a 1
b

PS> Select-TrexMatch '[\W && \h]' -InputObject 'deadbeef xyz cafe' -Raw
deadbeef
cafe
```
{{< /tab >}}
{{< /tabs >}}

The second pattern finds words that have only hex digits. Put a hyphen or an `&` in quotes, as in `["-"]`.

In `[A B]`, a part can also have several tokens: a text such as `"->"`, or a [supertoken](../structures/) such as `\{assign}`.
TREX then uses the part with the longest match, so `["a" "a b"]` matches `a b`. In the other three forms, each part is one
token.

## Order

A repetition belongs to the one item before it, so `A B+` is A and then one or more B. A sequence is stronger than a
choice, so `A B | C` is `A B` or C. Use a group for any other order: `(A B)+` or `A (B | C)`.

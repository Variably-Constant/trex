---
title: Regular expressions
linkTitle: Regular expressions
weight: 3
---

TREX can also search with a regular expression. It compares characters, and not tokens, so a match can start and end at
any place in the text.

| Form | Use it for |
|---|---|
| [A search with a regular expression](#search-with-a-regular-expression) | Finding text by its characters only. |
| [`\{bytes:A}`](#between-two-tokens) | One part of a TREX pattern that covers whole tokens. |
| [`(?bytes:A)`](#inside-a-token) | One part of a TREX pattern that can start or end inside a token. |

## Search with a regular expression

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --bytes '(?<=\$)\d+' --text 'cost $42, then 7'
[6..8] "42"

$ trex scan --bytes '\b(\w+) \1\b' --text 'the the cat sat sat on'
[0..7] "the the"  captures: 1="the"
[12..19] "sat sat"  captures: 1="sat"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let find = |pattern: &str, text: &str| -> Vec<String> {
    let pattern = trex::parse_bytes(pattern).expect("valid pattern");
    trex::scan(&pattern, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(find(r"(?<=\$)\d+", "cost $42, then 7"), ["42"]);
assert_eq!(find(r"\b(\w+) \1\b", "the the cat sat sat on"), ["the the", "sat sat"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"(?<=\$)\d+", bytes=True).scan("cost $42, then 7")]
['42']
>>> [m.text for m in trex.Pattern(r"\b(\w+) \1\b", bytes=True).scan("the the cat sat sat on")]
['the the', 'sat sat']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '(?<=\$)\d+' -InputObject 'cost $42, then 7' -Bytes -Raw
42

PS> Select-TrexMatch '\b(\w+) \1\b' -InputObject 'the the cat sat sat on' -Bytes -Raw
the the
sat sat
```
{{< /tab >}}
{{< /tabs >}}

| Where | How |
|---|---|
| The default command | `trex 'A\|B' FILE` recognizes most regular expressions. `-P` names the form. |
| `trex scan`, `rewrite`, `redact`, `top` | `--bytes` |
| Rust | `trex::parse_bytes` |
| Python | `trex.Pattern(A, bytes=True)` |
| PowerShell | `-Bytes` |

The signs are those of [the characters of a token](../characters/), and these:

| Sign | Matches |
|---|---|
| `^`, `$` | The start or the end of a line. With `(?-m)`, the start or the end of the text. |
| `\A`, `\z` | The start or the end of the text. |
| `.` | Any character, and also a line break. With `(?-s)`, not a line break. |
| `(A)` | A group. Its text is saved under its number: `${1}`. |
| `(?<name>A)` | A group that is saved under a name. |
| `\1`, `\g{-1}`, `\k<name>` | The same text as the group. |
| `(?=A)`, `(?!A)` | A place before A, or not before A. |
| `(?<=A)`, `(?<!A)` | A place after A, or not after A. A must have a longest length, as in `a{1,8}`. |
| `(?>A)`, `A++` | A without a second attempt at a shorter or longer match. |

- If several matches start at the same place, TREX takes the one that the expression names first, as Perl and Python do.
  `a|ab` finds `a` in `ab`. `--longest-end` also prints where the longest match ends.
- The time for a search grows with the length of the text. No expression makes it grow exponentially.
- A search reads the bytes of a file as they are. `--decode` converts UTF-16 and other encodings first.

## Between two tokens

`\{bytes:A}` is a regular expression as a part of a TREX pattern. It starts at the start of a token and stops at the end of
a token, and it can cover several tokens and the spaces between them:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\I \{bytes:\s+-\s+} \T' --text '10.0.0.1  -  2026-11-04T10:00:00Z up'
[0..33] "10.0.0.1  -  2026-11-04T10:00:00Z"

$ trex scan '"a" \{bytes:,?} "b"' --text 'a,b a b'
[0..3] "a,b"
[4..7] "a b"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let find = |pattern: &str, text: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(find(r"\I \{bytes:\s+-\s+} \T", "10.0.0.1  -  2026-11-04T10:00:00Z up"), ["10.0.0.1  -  2026-11-04T10:00:00Z"]);
assert_eq!(find(r#""a" \{bytes:,?} "b""#, "a,b a b"), ["a,b", "a b"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r"\I \{bytes:\s+-\s+} \T").scan("10.0.0.1  -  2026-11-04T10:00:00Z up")]
['10.0.0.1  -  2026-11-04T10:00:00Z']
>>> [m.text for m in trex.Pattern(r'"a" \{bytes:,?} "b"').scan("a,b a b")]
['a,b', 'a b']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\I \{bytes:\s+-\s+} \T' -InputObject '10.0.0.1  -  2026-11-04T10:00:00Z up' -Raw
10.0.0.1  -  2026-11-04T10:00:00Z

PS> Select-TrexMatch '"a" \{bytes:,?} "b"' -InputObject 'a,b a b' -Raw
a,b
a b
```
{{< /tab >}}
{{< /tabs >}}

- Write `\}` for a bracket that the expression does not open.
- A group with a name saves its text, as in `\{bytes:(?<code>[A-Z]+)}`.
- `(?>\{bytes:A})` uses only the match that the expression prefers.

## Inside a token

`(?bytes:A)` can start and end inside a token. The token is then cut at this place, and the parts of the pattern before
and after it match the pieces:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W:stem (?bytes:ed\b)' --text 'walked jumped'
[0..6] "walked"  captures: stem="walk"
[7..13] "jumped"  captures: stem="jump"

$ trex scan '\W (?bytes:_) \W' --text 'foo_bar x'
[0..7] "foo_bar"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let rows = |pattern: &str, template: &str, text: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    let row = trex::Template::parse_report(template, &pattern.capture_names()).expect("valid template");
    trex::captures(&pattern, text.as_bytes(), &trex::scan(&pattern, text.as_bytes())).iter().map(|m| row.render(m, text.as_bytes())).collect()
};
assert_eq!(rows(r"\W:stem (?bytes:ed\b)", "${stem}", "walked jumped"), ["walk", "jump"]);
assert_eq!(rows(r"\W (?bytes:_) \W", "${0}", "foo_bar x"), ["foo_bar"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m["stem"] for m in trex.Pattern(r"\W:stem (?bytes:ed\b)").scan("walked jumped")]
['walk', 'jump']
>>> [m.text for m in trex.Pattern(r"\W (?bytes:_) \W").scan("foo_bar x")]
['foo_bar']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> ConvertFrom-TrexText '\W:stem (?bytes:ed\b)' -InputObject 'walked jumped'

stem
----
walk
jump

PS> Select-TrexMatch '\W (?bytes:_) \W' -InputObject 'foo_bar x' -Raw
foo_bar
```
{{< /tab >}}
{{< /tabs >}}

- A piece keeps the kind of its token. A piece of a version is a part of a version, and not a number.
- Without `(?bytes:...)`, a pattern never matches a part of a token: `\W \W` does not match `walked`.
- TREX ignores spaces before and after `(?bytes:...)`, as between all parts of a pattern.

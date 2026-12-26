---
title: The characters of a token
linkTitle: Characters of a token
weight: 2
---

Some tokens have no name in TREX, such as a seat number. Describe their characters with a regular expression between
backticks. It must fit the whole token:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '`[A-Z]{2}\d+`' --text 'seat AB12, gate Q7, row x9'
[5..9] "AB12"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "seat AB12, gate Q7, row x9";
let pattern = trex::parse(r"`[A-Z]{2}\d+`").expect("valid pattern");
let found: Vec<&str> = trex::scan(&pattern, text.as_bytes()).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, ["AB12"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"`[A-Z]{2}\d+`").scan("seat AB12, gate Q7, row x9")]
['AB12']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '`[A-Z]{2}\d+`' -InputObject 'seat AB12, gate Q7, row x9' -Raw
AB12
```
{{< /tab >}}
{{< /tabs >}}

## One sign for the whole token

Outside backticks, a small letter after a backslash describes every character of a token:

| Sign | Every character is |
|---|---|
| `\d` | A digit. |
| `\w` | A letter, a digit or `_`. |
| `\a` | A letter. |
| `\u` | A capital letter. |
| `\l` | A small letter. |
| `\h` | A hex digit. |

So `\u` matches `ERROR` and not `Error`. A capital letter after a backslash is different: it names a kind of token, such
as `\N` for a number.

## Between backticks

| Sign | Matches |
|---|---|
| `a`, `é` | This character. |
| `.` | Any character. |
| `[a-z]`, `[^a-z]` | A character in the set, or one that is not in it. |
| `\d`, `\w`, `\a`, `\u`, `\l`, `\h` | One character of the kind in the table above. |
| `\s` | A space, a tab or a line break. |
| `\D`, `\W`, `\S` | One character that `\d`, `\w` or `\s` does not match. |
| `\p{L}`, `\P{L}` | A character in a Unicode category, or one that is not in it. |
| `[[:alpha:]]` | A character of a POSIX class. |
| `\b`, `\B` | The start or the end of a word, or a place that is neither. |
| `\n`, `\t`, `\r`, `\f`, `\v` | A line feed, a tab, a carriage return, a form feed, a vertical tab. |
| `\x{E9}` | The character with this number, `é`. |
| `\xE9` | The byte with this number. |
| `\.`, `\[` | The character after the backslash. |
| `A\|B` | A or B. |
| `A*`, `A+`, `A?`, `A{2}`, `A{2,4}` | A repeated. |
| `(A)`, `(?:A)` | A group. |

- `\d`, `\w` and the other letters match only ASCII characters. For all languages, use `\p{...}`.
- The Unicode categories are `L`, `N`, `Alnum`, `Lu`, `Ll`, `White_Space` and `C`, and long names such as `Letter`.
- The POSIX classes are `alnum`, `alpha`, `blank`, `cntrl`, `digit`, `graph`, `lower`, `print`, `punct`, `space`, `upper`,
  `word` and `xdigit`.

## Flags

| Flag | Effect |
|---|---|
| `(?i)` | Ignores the case of letters in every language, so `(?i)café` matches `CAFÉ`. |
| `(?ia)` | Ignores the case of the letters A to Z only. |
| `(?x)` | Ignores spaces in the expression, and the text from `#` to the end of the line. |
| `(?U)` | A repetition prefers the shortest match. |
| `(?i:A)` | Uses the flag only in this group. |
| `(?-i)` | Turns the flag off. |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '`(?i)café`' --text 'Cafe CAFÉ café'
[5..10] "CAFÉ"
[11..16] "café"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "Cafe CAFÉ café";
let pattern = trex::parse("`(?i)café`").expect("valid pattern");
let found: Vec<&str> = trex::scan(&pattern, text.as_bytes()).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, ["CAFÉ", "café"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern("`(?i)café`").scan("Cafe CAFÉ café")]
['CAFÉ', 'café']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '`(?i)café`' -InputObject 'Cafe CAFÉ café' -Raw
CAFÉ
café
```
{{< /tab >}}
{{< /tabs >}}

## Save a part of a token

A group with a name saves a part of the token:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '`(?<row>[A-Z]+)(?<seat>\d+)`' --text 'seat AB12'
[5..9] "AB12"  captures: row="AB", seat="12"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "seat AB12";
let pattern = trex::parse(r"`(?<row>[A-Z]+)(?<seat>\d+)`").expect("valid pattern");
let row = trex::Template::parse_report("${row} ${seat}", &pattern.capture_names()).expect("valid template");
let found = trex::captures(&pattern, text.as_bytes(), &trex::scan(&pattern, text.as_bytes()));
let rows: Vec<String> = found.iter().map(|m| row.render(m, text.as_bytes())).collect();
assert_eq!(rows, ["AB 12"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(m["row"], m["seat"]) for m in trex.Pattern(r"`(?<row>[A-Z]+)(?<seat>\d+)`").scan("seat AB12")]
[('AB', '12')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> ConvertFrom-TrexText '`(?<row>[A-Z]+)(?<seat>\d+)`' -InputObject 'seat AB12'

row seat
--- ----
AB  12
```
{{< /tab >}}
{{< /tabs >}}

`(?P<row>...)` and `(...):row` have the same meaning. If a name follows the last backtick, it saves the whole token, and
the group is saved as `NAME.row`.

## Common mistakes

| Do not write | Write | Reason |
|---|---|---|
| `^`, `$` | Nothing | The expression always fits the whole token. |
| `[A-z]` | `[A-Za-z]` | `[A-z]` also contains `[`, `\`, `]`, `^`, `_` and the backtick. |
| `[\w-.]` | `[\w.-]` | A `-` between two signs is a range. |
| `\u0041` | `A` or `\x{41}` | `\u` is a capital letter. |
| `\u{2014}` | `\x{2014}` | `\u{2014}` is 2014 capital letters. |
| `\1` | `=name` | [Saved names](../saved-names/) compare whole tokens. |
| `(?=A)`, `(?>A)`, `A++` | A [regular expression](../regular-expressions/) | These signs work only there. |

TREX prints an error with the place for each of these, except for `[A-z]` and `\u{2014}`.

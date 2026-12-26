---
title: Pattern syntax
linkTitle: Pattern syntax
weight: 20
---

A TREX pattern describes the tokens of a text, from left to right. A token is one word, one number, one address or one
other unit. This pattern finds the requests that took more than one second:

```console
$ cat requests.log
2026-03-02T08:00:01Z 10.0.0.5 GET /cart 200 120ms
2026-03-02T08:00:04Z 10.0.0.9 POST /pay 503 1450ms
2026-03-02T08:00:09Z 10.0.0.5 GET /cart 200 1.2s
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\I \W \L \N \R{>1s}' requests.log
2026-03-02T08:00:04Z 10.0.0.9 POST /pay 503 1450ms
2026-03-02T08:00:09Z 10.0.0.5 GET /cart 200 1.2s
$ trex scan '\I:client \W \L \N \R{>1s}:took' requests.log --format '${client} ${took}'
10.0.0.9 1450ms
10.0.0.5 1.2s
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02T08:00:01Z 10.0.0.5 GET /cart 200 120ms
2026-03-02T08:00:04Z 10.0.0.9 POST /pay 503 1450ms
2026-03-02T08:00:09Z 10.0.0.5 GET /cart 200 1.2s
";
let slow = trex::parse(r"\I \W \L \N \R{>1s}").expect("valid pattern");
let lines: Vec<usize> = (1..).zip(log.lines()).filter(|(_, line)| trex::is_match(&slow, line.as_bytes())).map(|(n, _)| n).collect();
assert_eq!(lines, [2, 3]);

let named = trex::parse(r"\I:client \W \L \N \R{>1s}:took").expect("valid pattern");
let row = trex::Template::parse_report("${client} ${took}", &named.capture_names()).expect("valid template");
let found = trex::captures(&named, log.as_bytes(), &trex::scan(&named, log.as_bytes()));
assert_eq!(row.render(&found[0], log.as_bytes()), "10.0.0.9 1450ms");
assert_eq!(row.render(&found[1], log.as_bytes()), "10.0.0.5 1.2s");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for line in trex.Pattern(r"\I \W \L \N \R{>1s}").grep(path="requests.log"):
...     print(line.text)
2026-03-02T08:00:04Z 10.0.0.9 POST /pay 503 1450ms
2026-03-02T08:00:09Z 10.0.0.5 GET /cart 200 1.2s
>>> text = open("requests.log").read()
>>> for m in trex.Pattern(r"\I:client \W \L \N \R{>1s}:took").scan(text):
...     print(m.format("${client} ${took}", text))
10.0.0.9 1450ms
10.0.0.5 1.2s
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./requests.log | Where-Object { Test-TrexMatch '\I \W \L \N \R{>1s}' $_ }
2026-03-02T08:00:04Z 10.0.0.9 POST /pay 503 1450ms
2026-03-02T08:00:09Z 10.0.0.5 GET /cart 200 1.2s

PS> Select-TrexMatch '\I:client \W \L \N \R{>1s}:took' -Path ./requests.log -Format '${client} ${took}'
10.0.0.9 1450ms
10.0.0.5 1.2s
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it matches here |
|---|---|
| `\I` | An IP address. |
| `\W` | A word, such as `GET`. |
| `\L` | A path, such as `/cart`. |
| `\N` | A number, which is the status of the request. |
| `\R{>1s}` | A duration of more than one second. |
| `:client`, `:took` | Nothing. They save the text of the part before them under a name. |

`1450ms` and `1.2s` have different units, and TREX compares them as durations. The spaces between the parts have no
meaning.

## The signs

| Sign | Matches | Page |
|---|---|---|
| `"failed"` | This word. | [Tokens](tokens/) |
| `.` | Any token. | [Tokens](tokens/) |
| `\W`, `\N`, `\I`, `\T` | A word, a number, an IP address, a time. | [Tokens](tokens/) |
| `` `[A-Z]{2}\d+` `` | A token with these characters. | [Characters of a token](characters/) |
| `A B` | A, and then B. | [Sequences](sequences-and-repetition/) |
| `A \| B` | A or B. | [Choices](sequences-and-repetition/#choices) |
| `A?`, `A+`, `A{2,4}` | A at most once, at least once, two to four times. | [Repetition](sequences-and-repetition/#repetition) |
| `.*?` | The tokens up to the next part. | [Repetition](sequences-and-repetition/#repetition) |
| `[^\N]` | Any token except a number. | [Sets of tokens](sequences-and-repetition/#sets-of-tokens) |
| `\N{>=500}` | A number of 500 or more. | [Conditions on a value](values/) |
| `A:name` | A. Its text is saved as `name`. | [Saved names](saved-names/) |
| `=name` | The saved text again. | [Saved names](saved-names/) |
| `^`, `$` | The start of a line, and the last token of a line. | [Positions](positions/) |
| `~(A)`, `!~(A)` | A place before A, and a place that is not before A. | [Conditions on the surroundings](conditions-on-the-surroundings/) |
| `\B(A)` | A pair of brackets with A between them. | [Brackets and structures](structures/) |
| `@novel A` | A, if its text occurs for the first time. | [Conditions on measurements](axis-conditions/) |
| `(?bytes:A)` | A regular expression inside the pattern. | [Regular expressions](regular-expressions/) |

## Tokens and their order

| Page | Contents |
|---|---|
| [Tokens](tokens/) | The names of all kinds of tokens, such as `\I` for an address. |
| [Characters of a token](characters/) | Tokens that have no name, such as a seat number. |
| [Regular expressions](regular-expressions/) | Searches that compare characters, alone or inside a TREX pattern. |
| [Sequences, choices and repetition](sequences-and-repetition/) | How the parts of a pattern are combined. |
| [Positions](positions/) | The start and the end of a line or a text. |
| [Brackets and structures](structures/) | Brackets with their contents, and supertokens, which are groups of tokens. |

## Values

| Page | Contents |
|---|---|
| [Conditions on a value](values/) | Numbers, sizes, addresses, versions and lists of values. |
| [Quantities](quantities/) | Numbers with a unit, such as `5 kg` or `20°C`. |
| [Times](time/) | Dates, times of day, and the age of an event. |
| [Encoded text](encoded-text/) | The content of base64 and JSON Web Tokens. |

## Comparisons and conditions

| Page | Contents |
|---|---|
| [Saved names](saved-names/) | A text that is saved and compared in the same pattern. |
| [Equal in another form](comparisons/) | Two texts that are equal except for case, order or notation. |
| [Conditions on the surroundings](conditions-on-the-surroundings/) | A text that must be before or after the match, or must not be there. |
| [Events in another file](events-in-another-file/) | Events in a second file at about the same time. |
| [Conditions on measurements](axis-conditions/) | Repeated, new and unusual texts, and the depth in brackets. |

## More pages

| Page | Contents |
|---|---|
| [Other file formats](other-files/) | JSON, tables, databases, pictures, sound and programs. |
| [Differences from regex](differences-from-regex/) | The same tasks in a regular expression and in a TREX pattern. |
| [Pattern files](../pattern-files/) | Names for your own tokens and patterns. |

## TREX pattern or regular expression

A pattern can be a TREX pattern or a regular expression. The default command, Python and PowerShell recognize which one
it is. An option names the kind when TREX reads a pattern in the other way:

| Tool | Without an option | TREX pattern | Regular expression |
|---|---|---|---|
| `trex PATTERN FILE` | TREX recognizes the kind. | `-t` | `-P` |
| `trex scan` | It is a TREX pattern. | | `--bytes` |
| `trex.Pattern(P)` in Python | TREX recognizes the kind. | `tokens=True` | `bytes=True` |
| PowerShell | TREX recognizes the kind. | `New-TrexPattern P -Tokens` | `-Bytes` |
| Rust | `trex::pattern_reading::read` recognizes the kind. | `trex::parse` | `trex::parse_bytes` |

Some patterns are correct in both languages and have two meanings. In a TREX pattern, `^ \W` is the first word of a line.
In a regular expression, it is a line that starts with a space and a sign, such as a comma.
[How TREX recognizes the form](../cli/the-default-command/#how-trex-recognizes-the-form) lists the rules.

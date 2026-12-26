---
title: TREX patterns and regular expressions
linkTitle: Differences from regex
weight: 17
---

A regular expression describes characters. A TREX pattern describes tokens, such as a word, an address or a duration. In
this file, both kinds of patterns search for requests that took more than one second:

```console
$ cat requests.log
GET /cart 950ms
GET /pay 1.2s
GET /cart 1400ms
GET /help 80ms
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\d{4,}ms' requests.log
GET /cart 1400ms
$ trex '\R{>1s}' requests.log
GET /pay 1.2s
GET /cart 1400ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "GET /cart 950ms
GET /pay 1.2s
GET /cart 1400ms
GET /help 80ms
";
let lines = |pattern: &str| -> Vec<usize> {
    let pattern = trex::pattern_reading::read(pattern, None).expect("valid pattern").pattern;
    (1..).zip(log.lines()).filter(|(_, line)| trex::is_match(&pattern, line.as_bytes())).map(|(n, _)| n).collect()
};
assert_eq!(lines(r"\d{4,}ms"), [3]);
assert_eq!(lines(r"\R{>1s}"), [2, 3]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = open("requests.log").read()
>>> [line.text for line in trex.Pattern(r"\d{4,}ms").grep(log)]
['GET /cart 1400ms']
>>> [line.text for line in trex.Pattern(r"\R{>1s}").grep(log)]
['GET /pay 1.2s', 'GET /cart 1400ms']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./requests.log | Where-Object { Test-TrexMatch '\d{4,}ms' $_ }
GET /cart 1400ms

PS> Get-Content -Path ./requests.log | Where-Object { Test-TrexMatch '\R{>1s}' $_ }
GET /pay 1.2s
GET /cart 1400ms
```
{{< /tab >}}
{{< /tabs >}}

The first command uses a regular expression for four or more digits before `ms`. It misses `1.2s`. In the second command,
`\R` is any duration, and the condition compares its value.

The default command, Python and PowerShell recognize both kinds. See
[How TREX recognizes the form](../../cli/the-default-command/#how-trex-recognizes-the-form).

## One sign, two meanings

| Sign | In a regular expression | In a TREX pattern |
|---|---|---|
| `.` | One character. | One token. |
| `\W` | A character that is not a letter, a digit or `_`. | A word. |
| `\S` | A character that is not a space. | The spaces between two tokens. |
| `\D` | A character that is not a digit. | An MD5, SHA-1 or SHA-256 hash. |
| `\B` | A place inside a word. | A pair of brackets. |
| `\N` | A character other than a line break. | A number. |
| `"` | A quotation mark. | The start or the end of a text. |
| `error` | These five characters. | An error. Write `"error"`. |
| A space | A space. | No meaning. |

## The same task in both

| Task | Regular expression | TREX pattern |
|---|---|---|
| A word | `\berror\b` | `"error"` |
| Any word | `\w+` | `\W` |
| A number | `\d+(\.\d+)?` | `\N` |
| A word of a certain form | `web[0-9]+` | `` `web[0-9]+` `` |
| A name with a hyphen, such as `web-14` | `[a-z]+-[0-9]+` | `(?bytes:[a-z]+-[0-9]+)` |
| One of two words | `error\|failed` | `"error" \| "failed"` |
| Repetition | `a+`, `a*`, `a?`, `a{2,3}` | `A+`, `A*`, `A?`, `A{2,3}` |
| The shortest text up to a sign | `.*?` | `.*?` |
| Everything except numbers | `[^0-9]` | `[^\N]` |
| Ignoring upper and lower case | `(?i)error` | `(?orbit:case "error")` |
| Saving a text | `(\w+)` | `\W:name` |
| The same text again | `\1` | `=name` |
| Using the text in a replacement | `$1` | `${name}` |
| Before, and not before | `(?=a)`, `(?!a)` | `~(A)`, `!~(A)` |
| After, and not after | `(?<=a)`, `(?<!a)` | `~<(A)`, `!~<(A)` |
| Brackets inside brackets | `(?R)` in some languages | `\B(.*)` |
| The start and the end of a line | `^`, `$` | `^`, `$` |

In a TREX pattern, `$` is written in front of the last token: `$ "failed"` is `failed` at the end of a line.

## What a TREX pattern adds

| Condition | Example | Page |
|---|---|---|
| The value of a number, a size or a time | `\Z{>1GB}`, `\T{age<2h}` | [Conditions on a value](../values/) |
| Units | `\{qty}{>1min}` finds `95 sec` and `2 h`. | [Quantities](../quantities/) |
| Another spelling of the same value | `=ip address` | [Equal in another form](../comparisons/) |
| Counting | `~>12{2,}("retry")` | [Conditions on the surroundings](../conditions-on-the-surroundings/) |
| Events in another file | `~within{2s}(@db.log: "deadlock")` | [Events in another file](../events-in-another-file/) |
| Repeated, new or unusual text | `@echoed`, `@novel` | [Conditions on measurements](../axis-conditions/) |

## What it does not have

| In some regular expressions | In a TREX pattern |
|---|---|
| A choice that depends on a group, `(?(1)a\|b)` | Two patterns with `\|`. |
| A group that calls another group, `(?&name)` | A [grammar](../../../how-to/grammars-words-and-compression/parse-with-a-grammar/). |

For everything that is about single characters, use a [regular expression](../regular-expressions/). A TREX pattern can
contain one: `(?bytes:[a-z]+)`.

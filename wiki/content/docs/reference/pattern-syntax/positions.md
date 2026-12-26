---
title: Positions
linkTitle: Positions
weight: 12
---

These signs match a position and not a text: the start or the end of a line, of the whole text, or of the last match.

```console
$ cat servers.txt
web1 10.0.0.5 active
web2 10.0.0.6 standby
db1 10.0.0.7 active
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '^ \W' servers.txt -H
servers.txt:1:1: "web1"
servers.txt:2:1: "web2"
servers.txt:3:1: "db1"
$ trex scan '$ \W' servers.txt -H
servers.txt:1:15: "active"
servers.txt:2:15: "standby"
servers.txt:3:14: "active"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "web1 10.0.0.5 active
web2 10.0.0.6 standby
db1 10.0.0.7 active
";
let find = |pattern: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(find(r"^ \W"), ["web1", "web2", "db1"]);
assert_eq!(find(r"$ \W"), ["active", "standby", "active"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"^ \W", tokens=True).scan(open("servers.txt").read())]
['web1', 'web2', 'db1']
>>> [m.text for m in trex.Pattern(r"$ \W").scan(open("servers.txt").read())]
['active', 'standby', 'active']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch (New-TrexPattern '^ \W' -Tokens) -Path ./servers.txt -Raw
web1
web2
db1

PS> Select-TrexMatch '$ \W' -Path ./servers.txt -Raw
active
standby
active
```
{{< /tab >}}
{{< /tabs >}}

| Sign | Position |
|---|---|
| `^` | Before the first token of a line. |
| `$` | Before the last token of a line. |
| `\A` | Before the first token of the text. |
| `\z` | Before the last token of the text. |
| `\G` | Directly after the last match, or at the start of the text. |
| `\K` | The start of the result. The part of the pattern before it must match too. |
| `@2` | Inside the second of several values with commas between them. |

`$` and `\z` are written in front of the token, so the last word of a line is `$ \W`. Spaces at the start or the end of a line
have no effect. In a [regular expression](../regular-expressions/), `^`, `$` and `\b` have their usual meaning.

## Frequent uses

| Pattern | Finds |
|---|---|
| `^ "ERROR"` | `ERROR` at the start of a line. |
| `$ "failed"` | `failed` at the end of a line. |
| `^ $ \W` | A line with only one word. |
| `"error" (.*? $ .):rest` | The word `error`, and the rest of the line as `rest`. |
| `^ \T [^\T]*? $ "failed"` | A line that starts with a time and ends with `failed`. |

## The other signs

`\K` removes the first part of a match from the result, `\G` accepts only matches without a gap between them, and `@2`
selects a value by its number:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"port" ":" \K \N' --text 'port: 8080 host: web1'
[6..10] "8080"
$ trex scan '\G \N' --text '1 2 x 3 4'
[0..1] "1"
[2..3] "2"
$ trex scan '@2 .' --text 'Anna, Paris, 34'
[6..11] "Paris"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let find = |pattern: &str, text: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(find(r#""port" ":" \K \N"#, "port: 8080 host: web1"), ["8080"]);
assert_eq!(find(r"\G \N", "1 2 x 3 4"), ["1", "2"]);
assert_eq!(find("@2 .", "Anna, Paris, 34"), ["Paris"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r'"port" ":" \K \N').scan("port: 8080 host: web1")]
['8080']
>>> [m.text for m in trex.Pattern(r"\G \N").scan("1 2 x 3 4")]
['1', '2']
>>> [m.text for m in trex.Pattern("@2 .").scan("Anna, Paris, 34")]
['Paris']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"port" ":" \K \N' -InputObject 'port: 8080 host: web1' -Raw
8080

PS> Select-TrexMatch '\G \N' -InputObject '1 2 x 3 4' -Raw
1
2

PS> Select-TrexMatch '@2 .' -InputObject 'Anna, Paris, 34' -Raw
Paris
```
{{< /tab >}}
{{< /tabs >}}

In the second example, the word `x` is a gap, so `3` and `4` are not found. `@2` counts the commas from the start of the text.
With the default command, it counts them from the start of each line.

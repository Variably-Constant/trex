---
title: Conditions on the surroundings
linkTitle: Conditions on the surroundings
weight: 10
---

A condition with `~` checks the text before or after a match. This text must match the pattern in the condition, but it is
not part of the result. With `!` in front, it must not match.

```console
$ cat jobs.log
job 17 started on web1
job 17 failed on web1 after 3 attempts
job 18 started on web2
job 18 failed on web2, no attempts left
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"job" \N ~("failed")' jobs.log -H
jobs.log:2:1: "job 17"
jobs.log:4:1: "job 18"
$ trex scan '~<("on") \W' jobs.log -H
jobs.log:1:19: "web1"
jobs.log:2:18: "web1"
jobs.log:3:19: "web2"
jobs.log:4:18: "web2"
$ trex scan '"job" \N !~>5("after")' jobs.log -H
jobs.log:1:1: "job 17"
jobs.log:3:1: "job 18"
jobs.log:4:1: "job 18"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "job 17 started on web1
job 17 failed on web1 after 3 attempts
job 18 started on web2
job 18 failed on web2, no attempts left
";
let find = |pattern: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, log.as_bytes()).iter().map(|s| log[s.range()].to_string()).collect()
};
assert_eq!(find(r#""job" \N ~("failed")"#), ["job 17", "job 18"]);
assert_eq!(find(r#"~<("on") \W"#), ["web1", "web1", "web2", "web2"]);
assert_eq!(find(r#""job" \N !~>5("after")"#), ["job 17", "job 18", "job 18"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r'"job" \N ~("failed")').scan(open("jobs.log").read())]
['job 17', 'job 18']
>>> [m.text for m in trex.Pattern(r'~<("on") \W').scan(open("jobs.log").read())]
['web1', 'web1', 'web2', 'web2']
>>> [m.text for m in trex.Pattern(r'"job" \N !~>5("after")').scan(open("jobs.log").read())]
['job 17', 'job 18', 'job 18']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"job" \N ~("failed")' -Path ./jobs.log -Raw
job 17
job 18

PS> Select-TrexMatch '~<("on") \W' -Path ./jobs.log -Raw
web1
web1
web2
web2

PS> Select-TrexMatch '"job" \N !~>5("after")' -Path ./jobs.log -Raw
job 17
job 18
job 18
```
{{< /tab >}}
{{< /tabs >}}

- The first pattern finds a job where the next word is `failed`.
- The second one finds the word after `on`.
- The third one finds a job without the word `after` in the next five tokens.

| Condition | The match continues only if |
|---|---|
| `~(A)` | A matches directly after this place. |
| `~<(A)` | A matches directly before this place. |
| `~>5(A)` | A matches at one of the next five tokens. |
| `~#(A)` | A matches inside the brackets that open at this place. |
| `~"text"` | The rest of the text contains these characters. |

Each condition has an opposite: `!~(A)`, `!~<(A)`, `!~>5(A)`, `!~#(A)` and `!~"text"`.

## Where to write the condition

The place of the condition in the pattern is the place in the text where TREX checks it:

| Pattern | Finds |
|---|---|
| `\N ~("failed")` | A number before the word `failed`. |
| `~<("on") \W` | A word after `on`. |
| `\W ~<("on")` | Only the word `on`, because it is the text directly before the condition. |
| `\W ~#("id") \B` | A call such as `find(id)`, because the bracket opens directly after the word. |

## Count matches

A number in braces sets how many times A must match:

| Condition | A matches |
|---|---|
| `~>12{2}(A)` | Exactly two times in the next twelve tokens. |
| `~>12{2,}(A)` | Two times or more in the next twelve tokens. |
| `~#{2,4}(A)` | Two to four times inside the brackets. |

This example finds the function calls with three numbers or more:

```console
$ cat draw.js
resize(640, 480)
draw(line(0, 0), 3)
move(5); wait(1); stop(2)
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W ~#{3,}(\N) \B' draw.js -H
draw.js:2:1: "draw(line(0, 0), 3)"
$ trex scan '\W ~>12{3,}(\N) \B' draw.js -H
draw.js:1:1: "resize(640, 480)"
draw.js:2:1: "draw(line(0, 0), 3)"
draw.js:3:1: "move(5)"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "resize(640, 480)
draw(line(0, 0), 3)
move(5); wait(1); stop(2)
";
let find = |pattern: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(find(r"\W ~#{3,}(\N) \B"), ["draw(line(0, 0), 3)"]);
assert_eq!(find(r"\W ~>12{3,}(\N) \B"), ["resize(640, 480)", "draw(line(0, 0), 3)", "move(5)"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r"\W ~#{3,}(\N) \B").scan(open("draw.js").read())]
['draw(line(0, 0), 3)']
>>> [m.text for m in trex.Pattern(r"\W ~>12{3,}(\N) \B").scan(open("draw.js").read())]
['resize(640, 480)', 'draw(line(0, 0), 3)', 'move(5)']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\W ~#{3,}(\N) \B' -Path ./draw.js -Raw
draw(line(0, 0), 3)

PS> Select-TrexMatch '\W ~>12{3,}(\N) \B' -Path ./draw.js -Raw
resize(640, 480)
draw(line(0, 0), 3)
move(5)
```
{{< /tab >}}
{{< /tabs >}}

`~#` counts only inside the brackets of the call, and inner brackets are included. `~>12` counts the next twelve tokens, so it
also counts numbers of the next call.

## Rules

| Rule | Example |
|---|---|
| `~<(A)` needs a largest length. | `~<(\N{1,3})` is correct, and `~<(\N+)` is an error. |
| `~"text"` compares characters, not tokens. | `~"err"` finds `error`, and `~("err")` does not. |
| `~"text"` checks to the end of the text. | With the default command, this is the end of the line. |
| Several conditions can follow each other. | `~"retry" !~"ok" \T` needs both. |

[Events in another file](../events-in-another-file/) describes conditions on the time of an event in a second file, and
[Positions](../positions/) describes the start and the end of a line.

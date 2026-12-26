---
title: TREX and regular expressions
linkTitle: TREX and regular expressions
weight: 12
---

Some tasks are difficult or impossible for a regular expression. This page shows four examples, each with a regular expression in Python
or PowerShell and with a TREX pattern. For a list of the signs in both languages, see
[Differences from regular expressions](../../reference/pattern-syntax/differences-from-regex/).

## Frequent tasks

| Task | TREX pattern | Notes |
|---|---|---|
| An IP address | `\I` | A regular expression must describe the numbers from 0 to 255 by their digits. |
| An address in a network | `\I{in:10.0.0.0/8}` | A regular expression needs a different form for each network. |
| A number above 1024 | `\N{>1024}` | A regular expression needs a choice for each number of digits. |
| A duration of more than half a second | `\R{>500ms}` | A regular expression cannot compare `1.2s` with `500ms`. |
| A card number | `\{creditcard}` | TREX also calculates the check digit. |
| A word that is written twice | `\W:word =word` | The regular expression is `\b(\w+)\s+\1\b`. |
| The same address in two spellings | `\I:a .* =ip a` | In a regular expression, `\1` compares only the characters. |
| A call with other calls inside | `\W \B(.*)` | Python, JavaScript and Go have no regular expression for it. |

## Compare values

Which errors came from the network 10.0.0.0/8 and took longer than half a second?

```console
$ cat app.log
ERROR from 10.1.2.3 took 1.2s
ERROR from 8.8.8.8 took 2s
ERROR from 10.0.0.9 took 450ms
INFO from 10.0.0.7 took 3s
ERROR from 10.4.4.4 took 750ms
```

A regular expression can find the parts of each line. Then your own code must convert the units and compare the durations:

{{< tabs >}}
{{< tab name="Python" >}}
```python
>>> import re
>>> line = re.compile(r"^ERROR from (10\.\d+\.\d+\.\d+) took ([\d.]+)(ms|s|m)$", re.M)
>>> unit = {"ms": 1, "s": 1000, "m": 60000}
>>> log = open("app.log").read()
>>> [found[1] for found in line.finditer(log) if float(found[2]) * unit[found[3]] > 500]
['10.1.2.3', '10.4.4.4']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $line = '^ERROR from (10\.\d+\.\d+\.\d+) took ([\d.]+)(ms|s|m)$'
PS> $unit = @{ ms = 1; s = 1000; m = 60000 }
PS> $slow = { $_ -match $line -and [double]$Matches[2] * $unit[$Matches[3]] -gt 500 }
PS> Get-Content -Path ./app.log | Where-Object $slow | ForEach-Object { $_.Split(' ')[2] }
10.1.2.3
10.4.4.4
```
{{< /tab >}}
{{< /tabs >}}

In a TREX pattern, the network and the duration are two conditions:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '"ERROR" "from" \I{in:10.0.0.0/8} "took" \R{>500ms}' app.log
ERROR from 10.1.2.3 took 1.2s
ERROR from 10.4.4.4 took 750ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "ERROR from 10.1.2.3 took 1.2s
ERROR from 8.8.8.8 took 2s
ERROR from 10.0.0.9 took 450ms
INFO from 10.0.0.7 took 3s
ERROR from 10.4.4.4 took 750ms
";
let slow = trex::parse(r#""ERROR" "from" \I{in:10.0.0.0/8} "took" \R{>500ms}"#).expect("a valid pattern");
let lines: Vec<&str> = trex::scan(&slow, log.as_bytes()).iter().map(|found| &log[found.range()]).collect();
assert_eq!(lines, ["ERROR from 10.1.2.3 took 1.2s", "ERROR from 10.4.4.4 took 750ms"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> slow = trex.Pattern(r'"ERROR" "from" \I{in:10.0.0.0/8}:client "took" \R{>500ms}')
>>> [found["client"] for found in slow.scan(log)]
['10.1.2.3', '10.4.4.4']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $slow = Select-TrexMatch '"ERROR" "from" \I{in:10.0.0.0/8}:client "took" \R{>500ms}' -Path ./app.log
PS> $slow.Captures.client
10.1.2.3
10.4.4.4
```
{{< /tab >}}
{{< /tabs >}}

## Find a value in another spelling

This line has the same IPv6 address twice, in a short and in a long spelling. In a regular expression, `\1` compares the characters, so
there is no match:

```console
$ cat route.log
route from 2001:db8::1 to 2001:0db8:0000:0000:0000:0000:0000:0001 ok
```

{{< tabs >}}
{{< tab name="Python" >}}
```python
>>> route = open("route.log").read()
>>> re.search(r"from (\S+) to \1", route) is None
True
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-Content -Path ./route.log -Raw) -match 'from (\S+) to \1'
False
```
{{< /tab >}}
{{< /tabs >}}

In a TREX pattern, `=ip a` is an address with the same value as the saved address `a`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '"from" \I:a "to" =ip a' route.log
route from 2001:db8::1 to 2001:0db8:0000:0000:0000:0000:0000:0001 ok
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let line = b"route from 2001:db8::1 to 2001:0db8:0000:0000:0000:0000:0000:0001 ok";
let same = trex::parse(r#""from" \I:a "to" =ip a"#).expect("a valid pattern");
assert!(trex::is_match(&same, line));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r'"from" \I:a "to" =ip a').is_match(route)
True
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Test-TrexMatch '"from" \I:a "to" =ip a' (Get-Content -Path ./route.log)
True
```
{{< /tab >}}
{{< /tabs >}}

`=time` and `=url` do the same for times and URLs. [Comparisons](../../reference/pattern-syntax/comparisons/) lists them all.

## Match brackets inside brackets

This line has a call with other calls inside it. The last call is not complete:

```console
$ cat calls.txt
f(a, g(b, h(c)), d) and x(y
```

A regular expression must count the brackets. Python, JavaScript and Go cannot do this. PowerShell can, with a long expression:

```powershell
PS> $call = '\w+\((?>[^()]+|\((?<d>)|\)(?<-d>))*(?(d)(?!))\)'
PS> [regex]::Match((Get-Content -Path ./calls.txt -Raw), $call).Value
f(a, g(b, h(c)), d)
```

In a TREX pattern, `\B(.*)` is a complete pair of round brackets with any content:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o '\W \B(.*)' calls.txt
f(a, g(b, h(c)), d)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "f(a, g(b, h(c)), d) and x(y";
let call = trex::parse(r"\W \B(.*)").expect("a valid pattern");
let calls: Vec<&str> = trex::scan(&call, text.as_bytes()).iter().map(|found| &text[found.range()]).collect();
assert_eq!(calls, ["f(a, g(b, h(c)), d)"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> calls = open("calls.txt").read()
>>> [found.text for found in trex.Pattern(r"\W \B(.*)").scan(calls)]
['f(a, g(b, h(c)), d)']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\W \B(.*)' -Path ./calls.txt -Raw
f(a, g(b, h(c)), d)
```
{{< /tab >}}
{{< /tabs >}}

## Nested repetitions

The regular expression `(a+)+b` has a repetition inside a repetition. If a text has many `a` and no `b`, some programs test every way to
divide the characters between the two `+`. Each two additional characters make the search about four times slower:

| Characters | Python `re` | PowerShell `[regex]` |
|---|---|---|
| 20 | 39 ms | 97 ms |
| 22 | 158 ms | 347 ms |
| 24 | 626 ms | 1,377 ms |

These times are from an AMD Ryzen 9 7900X with Python 3.13 and PowerShell 7.6. With the option `NonBacktracking`, PowerShell needs less
than 0.1 ms, but then an expression with `\1` is an error.

TREX goes through the text once, and it can still use saved values. This example has 100,000 words `a`:

{{< tabs >}}
{{< tab name="Rust" >}}
```rust
let nested = trex::parse(r#"("a"+)+ "b""#).expect("a valid pattern");
let row = "a ".repeat(100_000);
assert!(trex::scan(&nested, format!("b {row}").as_bytes()).is_empty());
assert_eq!(trex::scan(&nested, format!("{row}b").as_bytes()).len(), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> nested = trex.Pattern('("a"+)+ "b"')
>>> row = "a " * 100_000
>>> len(nested.scan("b " + row)), len(nested.scan(row + "b"))
(0, 1)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $row = 'a ' * 100000
PS> Test-TrexMatch '("a"+)+ "b"' "b $row"
False

PS> Test-TrexMatch '("a"+)+ "b"' "${row}b"
True
```
{{< /tab >}}
{{< /tabs >}}

The first text starts with a `b`, because TREX does not start the comparison when a necessary word is missing.
[The engine](../the-engine/) explains how the time grows for each kind of pattern.

## Tasks for your own code

| Task | Reason |
|---|---|
| Check that a date exists. | `\T` checks only the form of a date, so it also matches `2026-02-31`. |
| Check the rules for a password. | `Passw0rd!` is two tokens for TREX. Use a regular expression for the whole string. |

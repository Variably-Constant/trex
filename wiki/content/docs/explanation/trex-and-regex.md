---
title: TREX and regex
linkTitle: TREX and regex
weight: 12
---

A regex matches characters. TREX first splits the input into typed tokens, such as numbers,
words, IP addresses and durations, and a pattern matches those tokens. An IP address is one atom
in a TREX pattern, and a pattern can test a token's value, such as whether a duration is over half
a second.

This page compares the regex commonly used for everyday jobs with the TREX pattern for the same
job. Then it works through four jobs in full: one where a regex needs extra code, one a regex
cannot do, one only some regex engines can do, and one that makes a backtracking regex engine
exponentially slow. Regex engines do not all support the same features, so each example names
the engine it uses: Python's `re` or PowerShell's .NET regex. The pattern syntax reference lists
[how each regex construct is written in TREX](../../reference/pattern-syntax/#what-regex-has-and-trex-spells-differently).

## Common jobs

| Job | Regex | TREX | Notes |
|---|---|---|---|
| Email address | `[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}` | `\E` | `\E{domain:example.com}` matches only addresses at that domain. |
| URL | `https?:\/\/(www\.)?[-a-zA-Z0-9@:%._+~#=]{1,256}\.[a-zA-Z0-9()]{1,6}\b([-a-zA-Z0-9()@:%_+.~#?&/=]*)` | `\U` | `\U{host:*.internal}` matches only URLs whose host ends in `.internal`. |
| IPv4 address | `(?:(?:25[0-5]\|2[0-4][0-9]\|1[0-9]{2}\|[1-9]?[0-9])\.){3}(?:25[0-5]\|2[0-4][0-9]\|1[0-9]{2}\|[1-9]?[0-9])` | `\I` | Both check that each number is 0 to 255. `\I` also matches IPv6 addresses. |
| Address in a network | `10\.(?:(?:25[0-5]\|2[0-4][0-9]\|1[0-9]{2}\|[1-9]?[0-9])\.){2}(?:25[0-5]\|2[0-4][0-9]\|1[0-9]{2}\|[1-9]?[0-9])` | `\I{in:10.0.0.0/8}` | The regex has to be rewritten for each network. |
| CIDR block | `(?:(?:25[0-5]\|2[0-4][0-9]\|1[0-9]{2}\|[1-9]?[0-9])\.){3}(?:25[0-5]\|2[0-4][0-9]\|1[0-9]{2}\|[1-9]?[0-9])\/(?:3[0-2]\|[12]?[0-9])\b` | `\C` | Both check each number and a prefix of at most 32. |
| Card number | `\b(?:4[0-9]{12}(?:[0-9]{3})?\|5[1-5][0-9]{14}\|3[47][0-9]{13})\b` | `\{creditcard}` | `\{creditcard}` also checks the Luhn check digit, so it rejects `4111111111111112`, which the regex accepts. |
| Repeated word | `\b(\w+)\s+\1\b` | `\W:w =w` | `\W:w =case w` also matches `The the`. |
| Number over 1024 | `\b(?:102[5-9]\|10[3-9]\d\|1[1-9]\d\d\|[2-9]\d{3}\|[1-9]\d{4,})\b` | `\N{>1024}` | `\N` compares the value, so it also matches `1e4`, which the regex misses. |
| Duration over half a second | No practical regex | `\R{>500ms}` | `\R` compares the value in any unit, so `1.2s` and `750ms` both match. |
| Hex color | `#?([a-fA-F0-9]{6}\|[a-fA-F0-9]{3})` | `\H` | The regex also matches words such as `add` and `decade`. `\H` needs the `#`. |
| UUID | `[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}` | `\{uuid}` | `\{uuid}{version=4}` matches only version 4 UUIDs. |
| Word with a digit and a capital letter | `\b(?=\w*\d)(?=\w*[A-Z])\w+\b` | `` [`.*\d.*` && `.*[A-Z].*`] `` | One byte-pattern for each rule, combined with `&&` instead of lookaheads. |
| Function call with nested calls | `\w+(?<p>\((?:[^()]++\|(?&p))*\))` | `\W \B(.*)` | The regex works in PCRE and Perl. .NET needs balancing groups, and Python's `re`, JavaScript, Go and RE2 cannot express it. |
| The same address written two ways | No practical regex | `\I:a .* =ip a` | A backreference only matches identical text. `=time` and `=url` do the same for times and URLs. |

## Error lines by network and duration

Keep the error lines whose client is in `10.0.0.0/8` and whose request took longer than half a
second, whatever unit the time is written in:

```console
$ cat app.log
ERROR from 10.1.2.3 took 1.2s
ERROR from 8.8.8.8 took 2s
ERROR from 10.0.0.9 took 450ms
INFO from 10.0.0.7 took 3s
ERROR from 10.4.4.4 took 750ms
```

A regex can match an address in the network only by spelling out the range of each number in it.
Comparing `1.2s` with `500ms` in a regex would take a digit range for every unit, so the
comparison is done in code. In Python and in PowerShell:

```python
>>> import re
>>> octet = r"(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)"
>>> line = re.compile(rf"^ERROR from (10\.{octet}\.{octet}\.{octet}) took (\d+(?:\.\d+)?)(ms|s|m)$")
>>> unit = {"ms": 1, "s": 1000, "m": 60000}
>>> [l for l in open("app.log").read().splitlines() if (m := line.match(l)) and float(m[2]) * unit[m[3]] > 500]
['ERROR from 10.1.2.3 took 1.2s', 'ERROR from 10.4.4.4 took 750ms']
```

```powershell
PS> $octet = '(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)'
PS> $line = "^ERROR from (10\.$octet\.$octet\.$octet) took (\d+(?:\.\d+)?)(ms|s|m)$"
PS> Get-Content ./app.log | Where-Object { $_ -match $line -and [double]$Matches[2] * @{ ms = 1; s = 1000; m = 60000 }[$Matches[3]] -gt 500 }
ERROR from 10.1.2.3 took 1.2s
ERROR from 10.4.4.4 took 750ms
```

In TREX, the network and the time limit are conditions on typed atoms. `\R{>500ms}` compares the
duration's value in any unit, and `:client` and `:took` name the captured values:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"ERROR" "from" \I{in:10.0.0.0/8}:client "took" \R{>500ms}:took' app.log
[0..29] "ERROR from 10.1.2.3 took 1.2s"  captures: client="10.1.2.3", took="1.2s"
[115..145] "ERROR from 10.4.4.4 took 750ms"  captures: client="10.4.4.4", took="750ms"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "ERROR from 10.1.2.3 took 1.2s\nERROR from 8.8.8.8 took 2s\nERROR from 10.0.0.9 took 450ms\nINFO from 10.0.0.7 took 3s\nERROR from 10.4.4.4 took 750ms\n";
let p = trex::parse(r#""ERROR" "from" \I{in:10.0.0.0/8}:client "took" \R{>500ms}:took"#).expect("valid pattern");
let lines: Vec<&str> = trex::scan(&p, log.as_bytes()).iter().map(|s| &log[s.range()]).collect();
assert_eq!(lines, ["ERROR from 10.1.2.3 took 1.2s", "ERROR from 10.4.4.4 took 750ms"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = open("app.log").read()
>>> [(m["client"], m["took"]) for m in trex.Pattern(r'"ERROR" "from" \I{in:10.0.0.0/8}:client "took" \R{>500ms}:took').scan(log)]
[('10.1.2.3', '1.2s'), ('10.4.4.4', '750ms')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"ERROR" "from" \I{in:10.0.0.0/8}:client "took" \R{>500ms}:took' -Path ./app.log -Raw
ERROR from 10.1.2.3 took 1.2s
ERROR from 10.4.4.4 took 750ms
```
{{< /tab >}}
{{< /tabs >}}

## The same address written two ways

This log line has the same IPv6 address twice, once in short form and once in full. A regex
backreference only matches the exact same text, so neither Python nor PowerShell finds it:

```python
>>> re.search(r"from (\S+) to \1", "from 2001:db8::1 to 2001:0db8:0000:0000:0000:0000:0000:0001 ok") is None
True
```

```powershell
PS> 'from 2001:db8::1 to 2001:0db8:0000:0000:0000:0000:0000:0001 ok' -match 'from (\S+) to \1'
False
```

`=ip a` matches an address equal to the one captured in `a`, however it is written. `=time t` does
the same for a time written in two formats or time zones, and `=url u` for a URL written two ways,
compared after RFC 3986 normalization:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"from" \I:a .* "to" =ip a' --text 'from 2001:db8::1 to 2001:0db8:0000:0000:0000:0000:0000:0001 ok'
[0..59] "from 2001:db8::1 to 2001:0db8:0000:0000:0000:0000:0000:0001"  captures: a="2001:db8::1"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "from 2001:db8::1 to 2001:0db8:0000:0000:0000:0000:0000:0001 ok";
let p = trex::parse(r#""from" \I:a .* "to" =ip a"#).expect("valid pattern");
let found: Vec<&str> = trex::scan(&p, text.as_bytes()).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, ["from 2001:db8::1 to 2001:0db8:0000:0000:0000:0000:0000:0001"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r'"from" \I:a .* "to" =ip a').scan("from 2001:db8::1 to 2001:0db8:0000:0000:0000:0000:0000:0001 ok")]
['from 2001:db8::1 to 2001:0db8:0000:0000:0000:0000:0000:0001']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"from" \I:a .* "to" =ip a' -InputObject 'from 2001:db8::1 to 2001:0db8:0000:0000:0000:0000:0000:0001 ok' -Raw
from 2001:db8::1 to 2001:0db8:0000:0000:0000:0000:0000:0001
```
{{< /tab >}}
{{< /tabs >}}

## A function call with nested calls

A function call can have other calls among its arguments. Matching the whole call means matching
its brackets in pairs, which a regex can do only with features some engines add. Python's `re`,
JavaScript, Go and RE2 have no way to write it. PCRE and Perl use recursion,
`\w+(?<p>\((?:[^()]++|(?&p))*\))`, and .NET, which PowerShell uses, has balancing groups:

```powershell
PS> [regex]::Match('f(a, g(b, h(c)), d) and x(y', '\w+\((?>[^()]+|\((?<d>)|\)(?<-d>))*(?(d)(?!))\)').Value
f(a, g(b, h(c)), d)
```

TREX's lexer pairs up the brackets as it reads the input, so a balanced group is a single atom:
`\B(.*)` matches a pair of parentheses with anything inside. The unclosed `x(y` is not a group, so
it does not match:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W \B(.*)' --text 'f(a, g(b, h(c)), d) and x(y'
[0..19] "f(a, g(b, h(c)), d)"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "f(a, g(b, h(c)), d) and x(y";
let p = trex::parse(r"\W \B(.*)").expect("valid pattern");
let found: Vec<&str> = trex::scan(&p, text.as_bytes()).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, ["f(a, g(b, h(c)), d)"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r"\W \B(.*)").scan("f(a, g(b, h(c)), d) and x(y")]
['f(a, g(b, h(c)), d)']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\W \B(.*)' -InputObject 'f(a, g(b, h(c)), d) and x(y' -Raw
f(a, g(b, h(c)), d)
```
{{< /tab >}}
{{< /tabs >}}

## Nested quantifiers

`(a+)+b` is the classic example of a pattern that makes a backtracking engine slow. On a run of
`a` with no `b`, the engine tries every way of splitting the run between the two `+` before it
gives up, so every two extra characters make it about four times slower. Measured on an AMD Ryzen
9 7900X under Windows 11, with Python 3.13 and PowerShell 7.6 on .NET 10:

| Characters | Python `re` | PowerShell `[regex]` | PowerShell `[regex]` with `NonBacktracking` |
|---|---|---|---|
| 20 | 39 ms | 97 ms | 0.02 ms |
| 22 | 158 ms | 347 ms | 0.04 ms |
| 24 | 626 ms | 1,377 ms | 0.04 ms |

.NET 7 added the `NonBacktracking` option, which PowerShell 7.3 and later can pass to `[regex]`.
It avoids the slowdown by never backtracking, and for that reason it rejects any pattern with a
backreference:

```powershell
PS> try { [regex]::new('(\w+)\s+\1', 'NonBacktracking') } catch { $_.Exception.InnerException.Message }
RegexOptions.NonBacktracking is not supported in conjunction with expressions containing: 'backreference (\ number)'.
```

TREX never backtracks, and it still supports back-references. Its engine reads each token once
and keeps track of every position the pattern could be at, all at the same time. The
[engine](../the-engine/) page gives the worst-case time for each kind of pattern.

If the input does not contain a literal the pattern requires, such as the `"b"` here, TREX reports
no match without running the engine. So the input with no match below starts with a `b`, which
makes the engine read every token:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --count '("a"+)+ "b"' --text 'b a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a'
0

$ trex scan --count '("a"+)+ "b"' --text 'a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a b'
1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let p = trex::parse(r#"("a"+)+ "b""#).expect("valid pattern");
let run = "a ".repeat(100_000);
assert!(trex::scan(&p, format!("b {run}").as_bytes()).is_empty());
assert_eq!(trex::scan(&p, format!("{run}b").as_bytes()).len(), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> run = "a " * 100_000
>>> nested = trex.Pattern(r'("a"+)+ "b"')
>>> [m.text for m in nested.scan("b " + run)]
[]
>>> len(nested.scan(run + "b"))
1
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $run = 'a ' * 100000
PS> @(Select-TrexMatch '("a"+)+ "b"' -InputObject ('b ' + $run)).Count
0
PS> @(Select-TrexMatch '("a"+)+ "b"' -InputObject ($run + 'b')).Count
1
```
{{< /tab >}}
{{< /tabs >}}

## Jobs better left to a regex or to code

`\T` checks that a date has the form of a date, not that the date exists: `2026-02-31` and
`2026-13-01` both match. The usual date regex, `\d{4}-(0[1-9]|1[0-2])-(0[1-9]|[12]\d|3[01])`,
rejects month 13 but still accepts February 31. Check that a date exists in code.

A byte-pattern matches inside a single token, and the lexer splits a word at punctuation:
`Passw0rd!` is the word `Passw0rd` followed by the punctuation `!`. So a rule about a whole string
that contains punctuation, such as the usual password check
`^(?=.*[a-z])(?=.*[A-Z])(?=.*\d)(?=.*[@$!%*?&])[A-Za-z\d@$!%*?&]{8,}$`, is a job for a regex.

## Regex habits that work differently in TREX

`^` comes before the first token of a line, as in a regex. `$` comes before the last token of a
line, not after it. So `$ \W` matches the last word of each line, which a regex writes `\w+$`, and
`\W $` matches the word before the last one.

`.` matches any one token, and line breaks are whitespace between tokens, so `.*` can match across
lines. To keep a match on one line, write out the tokens of the line, as the first example does.

A literal is written in quotes and matches a whole token: `"ERROR"` matches the word `ERROR` but
not `ERRORS`.

Inside a byte-pattern, `\a`, `\l`, `\u` and `\h` match a letter, a lowercase letter, an uppercase
letter and a hex digit, in a class or out, so `\a` is not the bell character a regex reads it as.
`\n`, `\t`, `\r`, `\f` and `\v` are the control characters, `\x41` is the one byte 41, and
`\x{E9}` is the character `é`; a regex's `\u0041` is a parse error there, so write the
character itself or `\x{41}`. `^`, `$`, `\A` and `\z` outside a class are parse errors too, since a
byte-pattern between backticks matches the whole token, and so is a backreference such as `\1`:
`=name` compares whole tokens. `[A-z]` holds `[`, `\`, `]`, `^`, `_` and the backtick as well as
the letters.

---
title: See why a pattern matched
linkTitle: See why a pattern matched
weight: 5
aliases:
  - /docs/how-to/explain-why-a-pattern-matched/
---

A search misses a line that you expected, or finds one that you did not. This guide shows two commands that give the
reason. `trex tokens` shows how TREX splits a text, and `--explain` shows what a match had to pass.

## A search that misses a line

This log has the running times of three jobs. The first two took longer than one minute:

```console
$ cat times.log
job 17 took 5 min
job 18 took 95 sec
job 19 took 1450ms
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\R{>1m}' times.log
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"job 17 took 5 min
job 18 took 95 sec
job 19 took 1450ms
";
let long = trex::parse(r"\R{>1m}").expect("valid pattern");
assert!(trex::scan(&long, log).is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> trex.Pattern(r"\R{>1m}").scan(open("times.log").read())
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\R{>1m}' -Path ./times.log
```
{{< /tab >}}
{{< /tabs >}}

The pattern looks right, but it finds nothing.

### Look at the tokens

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens times.log
[0..3] word "job"
[4..6] number "17"
[7..11] word "took"
[12..17] quantity "5 min"
[18..21] word "job"
[22..24] number "18"
[25..29] word "took"
[30..36] quantity "95 sec"
[37..40] word "job"
[41..43] number "19"
[44..48] word "took"
[49..55] duration "1450ms"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::token::TokenKind;

let text = b"took 5 min, took 1450ms";
let kinds: Vec<TokenKind> = trex::lexer::lex(text).iter().filter(|t| t.is_significant()).map(|t| t.kind).collect();
assert_eq!(kinds, [TokenKind::Word, TokenKind::Quantity, TokenKind::Punct, TokenKind::Word, TokenKind::Duration]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for token in trex.tokens("took 5 min, took 1450ms"):
...     print(token.kind, token.text)
word took
quantity 5 min
punct ,
word took
duration 1450ms
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexToken 'took 5 min, took 1450ms' | Select-Object Kind, Text

Kind     Text
----     ----
word     took
quantity 5 min
punct    ,
word     took
duration 1450ms
```
{{< /tab >}}
{{< /tabs >}}

Each line has the position, the kind and the text of one token. `1450ms` is a `duration`, which `\R` matches. `5 min`
and `95 sec` are of the kind `quantity`, a number with a unit after a space.

### Correct the pattern

`\{qty}` matches a quantity. Use the kind that `trex tokens` shows:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\{qty}{>1min}' times.log
job 17 took 5 min
job 18 took 95 sec
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "job 17 took 5 min
job 18 took 95 sec
job 19 took 1450ms
";
let long = trex::parse(r"\{qty}{>1min}").expect("valid pattern");
let found: Vec<&str> = trex::scan(&long, log.as_bytes()).iter().map(|s| &log[s.range()]).collect();
assert_eq!(found, ["5 min", "95 sec"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r"\{qty}{>1min}").grep(path="times.log"):
...     print(line.text)
job 17 took 5 min
job 18 took 95 sec
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./times.log | Where-Object { Test-TrexMatch '\{qty}{>1min}' $_ }
job 17 took 5 min
job 18 took 95 sec
```
{{< /tab >}}
{{< /tabs >}}

## A search that finds only one of two lines

Both lines have a number with 16 digits, and `\{card}` finds one of them:

```console
$ cat payments.log
09:14:02 paid with 4111 1111 1111 1111 for order 1042
09:14:09 paid with 4111 1111 1111 1112 for order 1043
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\{card}' payments.log
09:14:02 paid with 4111 1111 1111 1111 for order 1042
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "09:14:02 paid with 4111 1111 1111 1111 for order 1042
09:14:09 paid with 4111 1111 1111 1112 for order 1043
";
let card = trex::parse(r"\{card}").expect("valid pattern");
let found: Vec<&str> = trex::scan(&card, log.as_bytes()).iter().map(|s| &log[s.range()]).collect();
assert_eq!(found, ["4111 1111 1111 1111"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r"\{card}").grep(path="payments.log"):
...     print(line.text)
09:14:02 paid with 4111 1111 1111 1111 for order 1042
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./payments.log | Where-Object { Test-TrexMatch '\{card}' $_ }
09:14:02 paid with 4111 1111 1111 1111 for order 1042
```
{{< /tab >}}
{{< /tabs >}}

`--explain` prints the reason below each match:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{card}' payments.log --explain
[19..38] "4111 1111 1111 1111"
  tokens: creditcard "4111 1111 1111 1111"
  guard: creditcard: 13 to 19 digits with a card network's prefix and length, passing the Luhn check
  route: a route, not the engine
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let line = b"paid with 4111 1111 1111 1111 for order 1042";
let card = trex::parse(r"\{card}").expect("valid pattern");
let found = trex::captures(&card, line, &trex::scan(&card, line));
let why = trex::explain::Explainer::new(&card, line, &trex::ShapeSet::new()).explain(&found[0], "");
assert!(why.guards[0].ends_with("passing the Luhn check"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> line = "paid with 4111 1111 1111 1111 for order 1042"
>>> trex.Pattern(r"\{card}").find(line).explain(line)["guards"]
["creditcard: 13 to 19 digits with a card network's prefix and length, passing the Luhn check"]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Select-TrexMatch '\{card}' -InputObject 'paid with 4111 1111 1111 1111' -Explain).Explanation.Guards
creditcard: 13 to 19 digits with a card network's prefix and length, passing the Luhn check
```
{{< /tab >}}
{{< /tabs >}}

| Line | What it shows |
|---|---|
| `tokens` | The kind and the text of each token in the match. |
| `guard` | The checks that the text passed. |
| `route` | The part of TREX that found the match. You need it only for a report about speed. |

The last digit of a card number is a check digit. The Luhn check calculates it from the other digits. The number in
the second line has a wrong last digit, so it is not a card number.

## A second example: a condition that compares numbers

This pattern finds a number that is about ten times larger than usual. `--explain` prints the numbers it was compared
with:

```console
$ cat requests.log
GET /cart 200 12
GET /help 200 15
GET /cart 200 9
GET /report 200 4000
GET /help 200 14
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\N{>+1:phase}' requests.log --explain
[66..70] "4000"
  tokens: number "4000"
  magnitude: 3.60 "4000"
  baseline: phase: mean 1.07, spread 0.09, over 3 "4000"
  route: the set engine over a whole lex
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"GET /cart 200 12
GET /help 200 15
GET /cart 200 9
GET /report 200 4000
GET /help 200 14
";
let large = trex::parse(r"\N{>+1:phase}").expect("valid pattern");
let found = trex::captures(&large, log, &trex::scan(&large, log));
let why = trex::explain::Explainer::new(&large, log, &trex::ShapeSet::new()).explain(&found[0], "");
let readings: Vec<(&str, &str)> = why.readings.iter().map(|r| (r.axis, r.value.as_str())).collect();
assert_eq!(readings, [("magnitude", "3.60"), ("baseline", "phase: mean 1.07, spread 0.09, over 3")]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> log = open("requests.log").read()
>>> for reading in trex.Pattern(r"\N{>+1:phase}").find(log).explain(log)["readings"]:
...     print(reading)
('magnitude', '4000', '3.60')
('baseline', '4000', 'phase: mean 1.07, spread 0.09, over 3')
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $found = Select-TrexMatch '\N{>+1:phase}' -Path ./requests.log -Explain
PS> $found.Explanation.Readings | Format-Table Axis, Text, Value

Axis      Text Value
----      ---- -----
magnitude 4000 3.60
baseline  4000 phase: mean 1.07, spread 0.09, over 3
```
{{< /tab >}}
{{< /tabs >}}

| Line | What it shows |
|---|---|
| `magnitude` | The size of the number as a power of ten. 4000 is 10 to the power of 3.60. |
| `baseline` | The usual size. The three earlier numbers in this column have a mean of 1.07, which is about 12. |

3.60 is more than 1 larger than 1.07, so the number matches.
[Find unusual values](../../find-what-looks-wrong/find-unusual-values/) explains these conditions.

## Which command to use

| Question | Command |
|---|---|
| Why is my text not found? | `trex tokens --text 'TEXT'` |
| Why did this text match? | `trex scan 'PATTERN' FILE --explain` |
| Was my pattern used as a regular expression or as a TREX pattern? | `trex --explain 'PATTERN' FILE` |

## Common mistakes

### The condition is inside the name

The condition has its own braces: `\{qty}{>1min}` and not `\{qty>1min}`. The second form is an error. The message
shows the correct form, and the mark `^` is below the place of the mistake:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\{qty>1min}' times.log
trex: pattern error at byte 2: unknown name \{qty>1min}; a condition has its own braces, as in \{qty}{>1min}
  \{qty>1min}
    ^
This is read as a TREX pattern; for a regular expression, give -P or write it /PATTERN/
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let error = trex::parse(r"\{qty>1min}").unwrap_err();
assert!(error.msg.ends_with(r"a condition has its own braces, as in \{qty}{>1min}"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> try:
...     trex.Pattern(r"\{qty>1min}", tokens=True)
... except ValueError as error:
...     print(str(error).split(";")[0])
pattern error at byte 2: unknown name \{qty>1min}
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> try { New-TrexPattern '\{qty>1min}' -Tokens } catch { $_.Exception.Message.Split(';')[0] }
pattern error at byte 2 of '\{qty>1min}': unknown name \{qty>1min}
```
{{< /tab >}}
{{< /tabs >}}

## Next steps

- [Declare your own tokens](../declare-your-own-tokens/) helps when no kind of token fits your text.
- [Search with the default command](../../search-files/the-default-command/#see-which-kind-was-used) explains how TREX
  detects the kind of a pattern.
- [Explanations](../../../reference/matching/explanations/) in the reference lists every line of the output.

---
title: Filter by value
linkTitle: Filter by value
weight: 2
aliases:
  - /docs/how-to/filter-by-typed-values/
---

You need the slow requests, the large downloads or the server errors from a web log. The values have
different units, so `1450ms` and `2m10s` must both count as "over a second". This guide shows how to
compare values in place of characters.

## The log

Each line has the time, the client, the request, the status, the size of the response and the duration:

```console
$ cat requests.log
2026-03-02T21:58:12Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
2026-03-02T22:10:05Z 192.168.0.7 POST /login 500 312B 95ms
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
```

Two requests took longer than a second: line 2 and line 4.

## A regular expression compares characters

Four digits before `ms` is over a second, so this expression seems right:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\d{4,}ms' requests.log
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02T21:58:12Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
2026-03-02T22:10:05Z 192.168.0.7 POST /login 500 312B 95ms
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
";
let digits = trex::parse_bytes(r"\d{4,}ms").expect("valid pattern");
let found: Vec<&str> = trex::scan(&digits, log.as_bytes()).iter().map(|s| &log[s.range()]).collect();
assert_eq!(found, ["1450ms"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = open("requests.log").read()
>>> [m.text for m in trex.Pattern(r"\d{4,}ms").scan(log)]
['1450ms']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\d{4,}ms' -Path ./requests.log -Raw
1450ms
```
{{< /tab >}}
{{< /tabs >}}

It misses the slowest request, because `2m10s` has other units. An expression for every unit is long and
easy to get wrong.

## Compare the value

`\R` is a duration, and the braces contain the condition:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\R{>1s}' requests.log
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02T21:58:12Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
2026-03-02T22:10:05Z 192.168.0.7 POST /login 500 312B 95ms
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
";
let slow = trex::parse(r"\R{>1s}").expect("valid pattern");
let lines: Vec<&str> = log.lines().filter(|line| !trex::scan(&slow, line.as_bytes()).is_empty()).collect();
assert_eq!(lines.len(), 2);
assert!(lines[1].ends_with("2m10s"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r"\R{>1s}").grep(path="requests.log"):
...     print(line.number, line.text)
2 2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
4 2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./requests.log | Where-Object { Test-TrexMatch '\R{>1s}' $_ }
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
```
{{< /tab >}}
{{< /tabs >}}

TREX reads `1450ms` as 1.45 seconds and `2m10s` as 130 seconds, and then compares them with one second.

## Kinds of value

Each kind of value has its own atom. An atom is the name of a kind of token, such as `\R`:

| Pattern | What it finds in this log |
|---|---|
| `\R{>1s}` | Durations over one second: `1450ms` and `2m10s`. |
| `\Z{>=1MB}` | Sizes of one megabyte or more: `2MB` and `1.5GB`. |
| `\N{500..599}` | Numbers from 500 to 599: the status `500`. |
| `\I{in:10.0.0.0/16}` | Addresses in that network: `10.0.0.5` and `10.0.1.9`. |
| `\T{hour>=22}` | Times from 22:00 to midnight: lines 2 and 3. |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\Z{>=1MB}' requests.log
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s

$ trex '\N{500..599}' requests.log
2026-03-02T22:10:05Z 192.168.0.7 POST /login 500 312B 95ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02T21:58:12Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
2026-03-02T22:10:05Z 192.168.0.7 POST /login 500 312B 95ms
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
";
let find = |pattern: &str| -> Vec<&str> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, log.as_bytes()).iter().map(|s| &log[s.range()]).collect()
};
assert_eq!(find(r"\Z{>=1MB}"), ["2MB", "1.5GB"]);
assert_eq!(find(r"\N{500..599}"), ["500"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r"\Z{>=1MB}").scan(log)]
['2MB', '1.5GB']
>>> [m.text for m in trex.Pattern(r"\N{500..599}").scan(log)]
['500']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\Z{>=1MB}' -Path ./requests.log | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         2 2MB
         4 1.5GB

PS> Select-TrexMatch '\N{500..599}' -Path ./requests.log | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         3 500
```
{{< /tab >}}
{{< /tabs >}}

`\$` is an amount of money, `\%` is a percentage and `\V` is a version number.
[Conditions on a value](../../../reference/pattern-syntax/values/) lists every kind and its
conditions.

## Write a condition

| Condition | Meaning |
|---|---|
| `{>1s}` `{<1s}` | More than one second, less than one second. |
| `{>=1MB}` `{<=1MB}` | At least one megabyte, at most one megabyte. |
| `{=200}` `{!=200}` | Equal to 200, not equal to 200. |
| `{500..599}` | From 500 to 599. Both ends are included. |
| `{>=1MB,<1GB}` | Both conditions are true. |

## Combine conditions on one line

Write both patterns with `.*` between them, in the order of the line. This search finds slow requests
from one network:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\I{in:10.0.0.0/16} .* \R{>1s}' requests.log
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02T21:58:12Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
2026-03-02T22:10:05Z 192.168.0.7 POST /login 500 312B 95ms
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
";
let slow = trex::parse(r"\I{in:10.0.0.0/16} .* \R{>1s}").expect("valid pattern");
let numbers: Vec<usize> = (1..).zip(log.lines()).filter(|(_, line)| trex::is_match(&slow, line.as_bytes())).map(|(n, _)| n).collect();
assert_eq!(numbers, [2, 4]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> slow = trex.Pattern(r"\I{in:10.0.0.0/16} .* \R{>1s}")
>>> for line in log.splitlines():
...     if slow.find(line):
...         print(line)
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./requests.log | Where-Object { Test-TrexMatch '\I{in:10.0.0.0/16} .* \R{>1s}' $_ }
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
```
{{< /tab >}}
{{< /tabs >}}

The default command compares the pattern with one line at a time. In the other tabs, the program does the same, because
`.*` can continue on the next line.

For one condition or the other, give each one with `-e`. In a single pattern, `|` between the two means the same. This
search finds slow requests and server errors:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -e '\R{>1s}' -e '\N{500..599}' requests.log
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
2026-03-02T22:10:05Z 192.168.0.7 POST /login 500 312B 95ms
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02T21:58:12Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
2026-03-02T22:10:05Z 192.168.0.7 POST /login 500 312B 95ms
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
";
let either = trex::parse(r"\R{>1s} | \N{500..599}").expect("valid pattern");
let numbers: Vec<usize> = (1..).zip(log.lines()).filter(|(_, line)| trex::is_match(&either, line.as_bytes())).map(|(n, _)| n).collect();
assert_eq!(numbers, [2, 3, 4]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r"\R{>1s} | \N{500..599}").grep(path="requests.log"):
...     print(line.text)
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
2026-03-02T22:10:05Z 192.168.0.7 POST /login 500 312B 95ms
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./requests.log | Where-Object { Test-TrexMatch '\R{>1s} | \N{500..599}' $_ }
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
2026-03-02T22:10:05Z 192.168.0.7 POST /login 500 312B 95ms
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
```
{{< /tab >}}
{{< /tabs >}}

## Filter by time

| Pattern | Lines it finds |
|---|---|
| `\T{>2026-03-02T22:00:00Z}` | After 22:00 on March 2. |
| `\T{2026-03-02T22:00:00Z..2026-03-02T23:00:00Z}` | Between 22:00 and 23:00 on March 2. |
| `\T{hour<6}` | Before six in the morning, on any day. |
| `\T{age<2h}` | In the last two hours. |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\T{hour<6}' requests.log
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02T21:58:12Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
2026-03-02T22:10:05Z 192.168.0.7 POST /login 500 312B 95ms
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
";
let night = trex::parse(r"\T{hour<6}").expect("valid pattern");
let found: Vec<&str> = trex::scan(&night, log.as_bytes()).iter().map(|s| &log[s.range()]).collect();
assert_eq!(found, ["2026-03-03T00:15:31Z"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r"\T{hour<6}").grep(path="requests.log"):
...     print(line.text)
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./requests.log | Where-Object { Test-TrexMatch '\T{hour<6}' $_ }
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
```
{{< /tab >}}
{{< /tabs >}}

`age` uses the clock of the computer. You can set another time, for example to test the search on an old log. Rust and
Python take it as seconds since 1970:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex --now 2026-03-03T01:00:00Z '\T{age<2h}' requests.log
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
let log = "2026-03-02T21:58:12Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T22:03:40Z 10.0.1.9 GET /report 200 2MB 1450ms
2026-03-02T22:10:05Z 192.168.0.7 POST /login 500 312B 95ms
2026-03-03T00:15:31Z 10.0.0.5 GET /export 200 1.5GB 2m10s
";
trex::set_now(Some(1_772_499_600));
let recent = trex::parse(r"\T{age<2h}").expect("valid pattern");
let found: Vec<&str> = trex::scan(&recent, log.as_bytes()).iter().map(|s| &log[s.range()]).collect();
assert_eq!(found, ["2026-03-03T00:15:31Z"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import datetime
>>> trex.set_now(int(datetime.datetime.fromisoformat("2026-03-03T01:00:00+00:00").timestamp()))
>>> [m.text for m in trex.Pattern(r"\T{age<2h}").scan(log)]
['2026-03-03T00:15:31Z']
>>> trex.set_now(None)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Set-TrexClock -Now '2026-03-03T01:00:00Z'
PS> Select-TrexMatch '\T{age<2h}' -Path ./requests.log -Raw
2026-03-03T00:15:31Z

PS> Set-TrexClock -SystemClock
```
{{< /tab >}}
{{< /tabs >}}

## A second example: old versions of a package

A security notice requires `openssl` 3.0.8 or later. This list has the version on each computer:

```console
$ cat packages.txt
web-01 openssl 3.0.13
web-02 openssl 3.0.7
db-01 openssl 3.1.4
db-02 openssl 1.1.1
```

A regular expression for `3.0.0` to `3.0.7` also finds `3.0.13`, because its first characters are the
same:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex 'openssl 3\.0\.[0-7]' packages.txt
web-01 openssl 3.0.13
web-02 openssl 3.0.7
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let list = "web-01 openssl 3.0.13
web-02 openssl 3.0.7
db-01 openssl 3.1.4
db-02 openssl 1.1.1
";
let old = trex::parse_bytes(r"openssl 3\.0\.[0-7]").expect("valid pattern");
let found: Vec<&str> = trex::scan(&old, list.as_bytes()).iter().map(|s| &list[s.range()]).collect();
assert_eq!(found, ["openssl 3.0.1", "openssl 3.0.7"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> packages = open("packages.txt").read()
>>> [line.text for line in trex.Pattern(r"openssl 3\.0\.[0-7]").grep(packages)]
['web-01 openssl 3.0.13', 'web-02 openssl 3.0.7']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./packages.txt | Where-Object { Test-TrexMatch 'openssl 3\.0\.[0-7]' $_ }
web-01 openssl 3.0.13
web-02 openssl 3.0.7
```
{{< /tab >}}
{{< /tabs >}}

`\V` compares versions part by part, so 13 is more than 8:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '"openssl" \V{<3.0.8}' packages.txt
web-02 openssl 3.0.7
db-02 openssl 1.1.1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let list = "web-01 openssl 3.0.13
web-02 openssl 3.0.7
db-01 openssl 3.1.4
db-02 openssl 1.1.1
";
let old = trex::parse(r#""openssl" \V{<3.0.8}"#).expect("valid pattern");
let lines: Vec<&str> = list.lines().filter(|line| !trex::scan(&old, line.as_bytes()).is_empty()).collect();
assert_eq!(lines, ["web-02 openssl 3.0.7", "db-02 openssl 1.1.1"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [line.text for line in trex.Pattern(r'"openssl" \V{<3.0.8}').grep(path="packages.txt")]
['web-02 openssl 3.0.7', 'db-02 openssl 1.1.1']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./packages.txt | Where-Object { Test-TrexMatch '"openssl" \V{<3.0.8}' $_ }
web-02 openssl 3.0.7
db-02 openssl 1.1.1
```
{{< /tab >}}
{{< /tabs >}}

## Units with a space, and other units

`\R` and `\Z` find the short forms, such as `1450ms`, `2m10s` and `1.5GB`. For a unit after a space, or
for a weight or a temperature, use `\{qty}`, which is any quantity:

```console
$ cat backup.log
copied photos in 95 sec
copied mail in 1450 ms
copied film in 2h
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\{qty}{>1min}' backup.log
copied photos in 95 sec
copied film in 2h
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "copied photos in 95 sec
copied mail in 1450 ms
copied film in 2h
";
let long = trex::parse(r"\{qty}{>1min}").expect("valid pattern");
let found: Vec<&str> = trex::scan(&long, log.as_bytes()).iter().map(|s| &log[s.range()]).collect();
assert_eq!(found, ["95 sec", "2h"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [line.text for line in trex.Pattern(r"\{qty}{>1min}").grep(path="backup.log")]
['copied photos in 95 sec', 'copied film in 2h']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./backup.log | Where-Object { Test-TrexMatch '\{qty}{>1min}' $_ }
copied photos in 95 sec
copied film in 2h
```
{{< /tab >}}
{{< /tabs >}}

| In the text | Pattern |
|---|---|
| `95 sec` or `4 min` | `\{qty}{>1min}` |
| `5 kg` or `800g` | `\{qty}{>2kg}` |
| `-4°C` or `20 °F` | `\{qty}{<0°C}` |

In `\{qty}`, `m` is a meter. Write `min` for minutes.

## Common mistakes

### `is not a duration`

The condition has no unit. Write `\R{>1000ms}` in place of `\R{>1000}`.

### A number is not found

`\N` is a number without a unit. `1450ms` is a duration, so `\N{>1000}` does not find it. Use the atom
for the kind of value: `\R`, `\Z`, `\$` or `\%`.

### The conditions are in the wrong order

`\R{>1s} .* \I` finds nothing here, because the address comes before the duration on each line. Write the
parts in the order of the line.

## Next steps

- [Extract fields](../extract-fields/) writes the values that match into a table.
- [Find unusual values](../../find-what-looks-wrong/find-unusual-values/) is for when you do not have a limit to compare with.
- [Count and rank matches](../../work-with-logs/count-and-rank-matches/) adds up values and finds the largest ones.

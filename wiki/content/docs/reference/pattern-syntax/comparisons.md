---
title: Equal in another form
linkTitle: Equal in another form
weight: 9
---

Two texts can mean the same and have different letters: `Error` and `error`, or two forms of one IP address. A word between
`=` and the [saved name](../saved-names/) sets which differences TREX ignores:

```console
$ cat logins.txt
login 10.0.0.5 then 10.0.0.77
login 10.0.0.5 then 10.0.9.1
login 2001:db8::1 then 2001:0db8:0:0:0:0:0:1
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '"login" \I:first "then" =subnet first' logins.txt
login 10.0.0.5 then 10.0.0.77
login 2001:db8::1 then 2001:0db8:0:0:0:0:0:1
$ trex '"login" \I:first "then" =ip first' logins.txt
login 2001:db8::1 then 2001:0db8:0:0:0:0:0:1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "login 10.0.0.5 then 10.0.0.77
login 10.0.0.5 then 10.0.9.1
login 2001:db8::1 then 2001:0db8:0:0:0:0:0:1
";
let lines = |pattern: &str| -> Vec<usize> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    (1..).zip(text.lines()).filter(|(_, line)| trex::is_match(&pattern, line.as_bytes())).map(|(n, _)| n).collect()
};
assert_eq!(lines(r#""login" \I:first "then" =subnet first"#), [1, 3]);
assert_eq!(lines(r#""login" \I:first "then" =ip first"#), [3]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for line in trex.Pattern(r'"login" \I:first "then" =subnet first').grep(path="logins.txt"):
...     print(line.text)
login 10.0.0.5 then 10.0.0.77
login 2001:db8::1 then 2001:0db8:0:0:0:0:0:1
>>> for line in trex.Pattern(r'"login" \I:first "then" =ip first').grep(path="logins.txt"):
...     print(line.text)
login 2001:db8::1 then 2001:0db8:0:0:0:0:0:1
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./logins.txt | Where-Object { Test-TrexMatch '"login" \I:first "then" =subnet first' $_ }
login 10.0.0.5 then 10.0.0.77
login 2001:db8::1 then 2001:0db8:0:0:0:0:0:1

PS> Get-Content -Path ./logins.txt | Where-Object { Test-TrexMatch '"login" \I:first "then" =ip first' $_ }
login 2001:db8::1 then 2001:0db8:0:0:0:0:0:1
```
{{< /tab >}}
{{< /tabs >}}

`=subnet` compares only the network of the two addresses, and `=ip` compares the complete addresses in any form.

## The same value in another form

| Comparison | Equal, for example |
|---|---|
| `=case name` | `Error` and `error`. |
| `=fold name` | `café`, `cafe` and `Cafe`. |
| `=numeric name` | `1000`, `1_000` and `0x3e8`. |
| `=ip name` | `2001:db8::1` and `2001:0db8:0:0:0:0:0:1`. |
| `=url name` | `http://Example.com:80/a` and `http://example.com/a`. |
| `=time name` | `2026-09-15T00:00:00+02:00` and `2026-09-14T22:00:00Z`. |
| `=path name` | `C:\tmp\a.txt` and `C:/tmp/a.txt`. |
| `=notation name` | `theta` and `θ`. |
| `=shape name` | `cat` and `dog`: a consonant, a vowel and a consonant. |
| `=edit1 name` | `color` and `colors`: at most one different character. |

The number in `=edit1` is the largest number of differences, so `=edit2` accepts two. A difference is one character more, one
character less, or another character in its place.

## One part of a value

| Comparison | Equal when both have the same |
|---|---|
| `=subnet name`, `=subnet/16 name` | Network. The size is 24 bits for IPv4 and 64 bits for IPv6, or the given number. |
| `=domain name`, `=user name` | Part of an email address. |
| `=host name`, `=port name` | Part of a web address. |
| `=day name`, `=hour name`, `=month name`, `=year name` | Part of a date. |
| `=major name`, `=minor name`, `=patch name` | Part of a version. |
| `=dir name`, `=name name`, `=ext name` | Folder, file name or extension of a path. |
| `=issuer name`, `=last4 name` | Company or last four digits of a card number. |
| `=cc name` | Country code of a phone number. |
| `=oui name` | Manufacturer of a network card. |
| `=algo name` | Kind of hash. |
| `=family name`, `=prefix name` | IPv4 or IPv6, or the size of a network. |
| `=magnitude name` | Number of digits: `1200` and `4700`. |
| `=len name` | Length of a word. |

A word such as `day` directly after `=` is a comparison only when a name comes after it. `=day` alone is a saved name `day`.

## A rule for a whole group

`(?orbit:RULE ...)` uses one rule for each word in quotes and each `=name` inside the group. `RULE` is any word from the two
tables, except `edit1`:

```console
$ cat events.txt
Error in module Alpha, retry module alpha
error in module Alpha, retry module Beta
warning in module Gamma
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '(?orbit:case "error" .*? "module" \W:name .*? "module" =name)' events.txt
Error in module Alpha, retry module alpha
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "Error in module Alpha, retry module alpha
error in module Alpha, retry module Beta
warning in module Gamma
";
let pattern = trex::parse(r#"(?orbit:case "error" .*? "module" \W:name .*? "module" =name)"#).expect("valid pattern");
let numbers: Vec<usize> = (1..).zip(text.lines()).filter(|(_, line)| trex::is_match(&pattern, line.as_bytes())).map(|(n, _)| n).collect();
assert_eq!(numbers, [1]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r'(?orbit:case "error" .*? "module" \W:name .*? "module" =name)').grep(path="events.txt"):
...     print(line.text)
Error in module Alpha, retry module alpha
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./events.txt | Where-Object { Test-TrexMatch '(?orbit:case "error" .*? "module" \W:name .*? "module" =name)' $_ }
Error in module Alpha, retry module alpha
```
{{< /tab >}}
{{< /tabs >}}

| Detail | Example |
|---|---|
| A comparison with its own rule keeps it. | `=ip a` inside `(?orbit:case ...)` compares addresses. |
| One group cannot be inside another. | Use a rule on `=name` for the second one. |
| `case` has variants. | `case/ascii` is only for `A` to `Z`. With `case/full`, `straße` and `STRASSE` are equal. |

The group also works with the [conditions on measurements](../axis-conditions/), and the [orbit page](../../axes/orbit/)
explains each rule.

## Small differences

`~1` after a word or a group accepts one difference:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"receive"~1' --text 'receive recieve recive received'
[0..7] "receive"
[16..22] "recive"
[23..31] "received"
$ trex scan '("user" \W:who "logged" "in")~1' --text 'user bob has logged in'
[0..22] "user bob has logged in"  captures: who="has"
$ trex scan '("user" \W:who "logged" "in")~1' --text 'user bob logged'
[0..15] "user bob logged"  captures: who="bob"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let rows = |pattern: &str, template: &str, text: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    let row = trex::Template::parse_report(template, &pattern.capture_names()).expect("valid template");
    trex::captures(&pattern, text.as_bytes(), &trex::scan(&pattern, text.as_bytes())).iter().map(|m| row.render(m, text.as_bytes())).collect()
};
assert_eq!(rows(r#""receive"~1"#, "${0}", "receive recieve recive received"), ["receive", "recive", "received"]);
assert_eq!(rows(r#"("user" \W:who "logged" "in")~1"#, "${who}", "user bob has logged in"), ["has"]);
assert_eq!(rows(r#"("user" \W:who "logged" "in")~1"#, "${who}", "user bob logged"), ["bob"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern('"receive"~1').scan("receive recieve recive received")]
['receive', 'recive', 'received']
>>> [m["who"] for m in trex.Pattern(r'("user" \W:who "logged" "in")~1').scan("user bob has logged in")]
['has']
>>> [m["who"] for m in trex.Pattern(r'("user" \W:who "logged" "in")~1').scan("user bob logged")]
['bob']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"receive"~1' -InputObject 'receive recieve recive received' -Raw
receive
recive
received

PS> ConvertFrom-TrexText '("user" \W:who "logged" "in")~1' -InputObject 'user bob has logged in'

who
---
has

PS> ConvertFrom-TrexText '("user" \W:who "logged" "in")~1' -InputObject 'user bob logged'

who
---
bob
```
{{< /tab >}}
{{< /tabs >}}

| Pattern | What a difference is |
|---|---|
| `"receive"~1` | One character more, less or changed. Two characters in the wrong order are two differences. |
| `("user" \W "logged" "in")~1` | One token more, less or changed. |

In a group, each part must match exactly one token, so repetitions and choices between groups are not possible. The number
must be smaller than the number of parts.

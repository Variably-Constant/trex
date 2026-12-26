---
title: Find repeated or new values
linkTitle: Find repeated or new values
weight: 3
aliases:
  - /docs/how-to/find-repeated-or-new-content/
---

An address that logs in for the first time can be an attack. A setting that appears twice in one file
is usually a mistake. This guide finds the values that are new compared with another file, and the
values that occur more than once.

## Two days of a login log

```console
$ cat yesterday.log
09:14:02 login ok user=ann from 10.0.0.5
09:14:40 login ok user=bob from 10.0.0.9
09:15:11 login failed user=ann from 10.0.0.5
09:16:27 login ok user=cat from 10.0.0.5
$ cat today.log
09:02:18 login ok user=bob from 10.0.0.9
09:05:51 login ok user=ann from 10.0.0.5
09:07:33 login failed user=root from 203.0.113.77
09:07:35 login failed user=root from 203.0.113.77
09:07:36 login failed user=admin from 203.0.113.80
09:11:04 login ok user=cat from 10.0.0.12
```

Three of today's addresses did not appear yesterday: 203.0.113.77, 203.0.113.80 and 10.0.0.12.

## Comparing the files line by line does not help

A tool such as `diff` compares whole lines. Every line in a log starts with its own time, so every
line of today's log is different from every line of yesterday's. `trex -o '\I' today.log` lists the
addresses, but then you have to compare the two lists yourself.

## Compare one kind of value with the other file

`@novel:@yesterday.log` is a condition on the token that follows it. It is true when that token
occurs nowhere in `yesterday.log`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '@novel:@yesterday.log \I' today.log
09:07:33 login failed user=root from 203.0.113.77
09:07:35 login failed user=root from 203.0.113.77
09:07:36 login failed user=admin from 203.0.113.80
09:11:04 login ok user=cat from 10.0.0.12
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ShapeSet;
use trex::parser::parse_with_inputs;

let yesterday = b"09:14:02 login ok user=ann from 10.0.0.5
09:14:40 login ok user=bob from 10.0.0.9
09:15:11 login failed user=ann from 10.0.0.5
09:16:27 login ok user=cat from 10.0.0.5
";
let today = "09:02:18 login ok user=bob from 10.0.0.9
09:05:51 login ok user=ann from 10.0.0.5
09:07:33 login failed user=root from 203.0.113.77
09:07:35 login failed user=root from 203.0.113.77
09:07:36 login failed user=admin from 203.0.113.80
09:11:04 login ok user=cat from 10.0.0.12
";
let pat = parse_with_inputs(r"@novel:@yesterday.log \I", &ShapeSet::new(), &[("yesterday.log", &yesterday[..])]).expect("valid pattern");
let found: Vec<&str> = trex::scan(&pat, today.as_bytes()).iter().map(|m| &today[m.range()]).collect();
assert_eq!(found, ["203.0.113.77", "203.0.113.77", "203.0.113.80", "10.0.0.12"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> today = open("today.log").read()
>>> [m.text for m in trex.Pattern(r"@novel:@yesterday.log \I").scan(today)]
['203.0.113.77', '203.0.113.77', '203.0.113.80', '10.0.0.12']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@novel:@yesterday.log \I' -Path ./today.log | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         3 203.0.113.77
         4 203.0.113.77
         5 203.0.113.80
         6 10.0.0.12
```
{{< /tab >}}
{{< /tabs >}}

### How the pattern works

| Part | What it does here |
|---|---|
| `@novel` | Matches no text itself. It checks that the next token is new. |
| `:@yesterday.log` | Names the file to compare with. TREX reads it once, before the scan starts. |
| `\I` | Matches an IP address, so addresses are the only values compared. |

TREX first collects every token of `yesterday.log`. Then it goes through `today.log`. At
`10.0.0.9` on the first line the collection contains the same token, so there is no match. At
`203.0.113.77` on line 3 it does not, so the address is reported.

## Choose what counts as new

Put another atom after the condition to compare another kind of value:

| Pattern | What it finds |
|---|---|
| `@novel:@yesterday.log \I` | Every new address, each time it occurs. |
| `"user" "=" @novel:@yesterday.log \W:who` | Every user name that is new. |
| `(?orbit:subnet/24 @novel:@yesterday.log \I)` | Every address from a new network. |

The last pattern compares addresses by network. `subnet/24` means that two addresses count as equal
when their first three numbers are equal. 10.0.0.12 is in the same network as yesterday's addresses,
so only the outside addresses are left:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '(?orbit:subnet/24 @novel:@yesterday.log \I)' today.log
09:07:33 login failed user=root from 203.0.113.77
09:07:35 login failed user=root from 203.0.113.77
09:07:36 login failed user=admin from 203.0.113.80
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ShapeSet;
use trex::parser::parse_with_inputs;

let yesterday = b"09:14:02 login ok user=ann from 10.0.0.5
09:14:40 login ok user=bob from 10.0.0.9
09:15:11 login failed user=ann from 10.0.0.5
09:16:27 login ok user=cat from 10.0.0.5
";
let today = "09:02:18 login ok user=bob from 10.0.0.9
09:05:51 login ok user=ann from 10.0.0.5
09:07:33 login failed user=root from 203.0.113.77
09:07:35 login failed user=root from 203.0.113.77
09:07:36 login failed user=admin from 203.0.113.80
09:11:04 login ok user=cat from 10.0.0.12
";
let pat = parse_with_inputs(r"(?orbit:subnet/24 @novel:@yesterday.log \I)", &ShapeSet::new(), &[("yesterday.log", &yesterday[..])]).expect("valid pattern");
let found: Vec<&str> = trex::scan(&pat, today.as_bytes()).iter().map(|m| &today[m.range()]).collect();
assert_eq!(found, ["203.0.113.77", "203.0.113.77", "203.0.113.80"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r"(?orbit:subnet/24 @novel:@yesterday.log \I)").scan(today)]
['203.0.113.77', '203.0.113.77', '203.0.113.80']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '(?orbit:subnet/24 @novel:@yesterday.log \I)' -Path ./today.log | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         3 203.0.113.77
         4 203.0.113.77
         5 203.0.113.80
```
{{< /tab >}}
{{< /tabs >}}

## A second example: a setting given twice

Two names appear twice in this settings file. The next person to edit it may change the wrong line:

```console
$ cat settings.env
APP_NAME=shop
PORT=8080
LOG_LEVEL=info
DB_HOST=db.internal
DB_POOL=20
CACHE_TTL=300
DB_HOST=db2.internal
DEBUG=false
MAIL_FROM=shop
PORT=9090
```

`@echoed` is true when the next token occurs somewhere else in the same file. `^` limits the match to
the first token of a line, which is the setting's name. The other occurrence is on another line, so
the command is `trex scan`, which compares the pattern with the whole file:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '^ @echoed \W:name' settings.env --format 'line ${line}: ${name}'
line 2: PORT
line 4: DB_HOST
line 7: DB_HOST
line 10: PORT
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let settings = "APP_NAME=shop
PORT=8080
LOG_LEVEL=info
DB_HOST=db.internal
DB_POOL=20
CACHE_TTL=300
DB_HOST=db2.internal
DEBUG=false
MAIL_FROM=shop
PORT=9090
";
let pat = trex::parse(r"^ @echoed \W:name").expect("valid pattern");
let found: Vec<&str> = trex::scan(&pat, settings.as_bytes()).iter().map(|m| &settings[m.range()]).collect();
assert_eq!(found, ["PORT", "DB_HOST", "DB_HOST", "PORT"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> settings = open("settings.env").read()
>>> [m["name"] for m in trex.Pattern(r"^ @echoed \W:name").scan(settings)]
['PORT', 'DB_HOST', 'DB_HOST', 'PORT']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '^ @echoed \W:name' -Path ./settings.env | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         2 PORT
         4 DB_HOST
         7 DB_HOST
        10 PORT
```
{{< /tab >}}
{{< /tabs >}}

Lines 2 and 10 both set `PORT`, and lines 4 and 7 both set `DB_HOST`. The word `shop` also occurs
twice, and it is not reported, because it is never the first token of a line.

## Common mistakes

### `@novel` without a file

`@novel` alone compares a token with the text before it in the same file, and not with yesterday's
log. With `trex scan` it finds the first occurrence of every address:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@novel \I' today.log -H
today.log:1:33: "10.0.0.9"
today.log:2:33: "10.0.0.5"
today.log:3:38: "203.0.113.77"
today.log:5:39: "203.0.113.80"
today.log:6:33: "10.0.0.12"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let today = "09:02:18 login ok user=bob from 10.0.0.9
09:05:51 login ok user=ann from 10.0.0.5
09:07:33 login failed user=root from 203.0.113.77
09:07:35 login failed user=root from 203.0.113.77
09:07:36 login failed user=admin from 203.0.113.80
09:11:04 login ok user=cat from 10.0.0.12
";
let first = trex::parse(r"@novel \I").expect("valid pattern");
let found: Vec<&str> = trex::scan(&first, today.as_bytes()).iter().map(|m| &today[m.range()]).collect();
assert_eq!(found, ["10.0.0.9", "10.0.0.5", "203.0.113.77", "203.0.113.80", "10.0.0.12"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r"@novel \I").scan(today)]
['10.0.0.9', '10.0.0.5', '203.0.113.77', '203.0.113.80', '10.0.0.12']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@novel \I' -Path ./today.log | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         1 10.0.0.9
         2 10.0.0.5
         3 203.0.113.77
         5 203.0.113.80
         6 10.0.0.12
```
{{< /tab >}}
{{< /tabs >}}

### The other file is not found

The file's name is part of the pattern. When TREX cannot open the file, the error is a pattern error,
`cannot read the second input`, followed by the name. The name is relative to the folder you run
the command in, and not to the folder of the scanned file.

### Every value is new

The comparison is exact, so `ann` and `Ann` are two different words. Put the pattern inside
`(?orbit:case ...)` to compare words without their case.

## Next steps

- [Find rare lines and out-of-order times](../../work-with-logs/find-rare-lines-and-out-of-order-times/) for lines whose form is unusual.
- [Match variants of a name](../../read-and-change-code/match-variants-of-a-name/) for the other ways two values can count as the same.
- [The echo axis](../../../reference/axes/echo/) for counts, distances and regular repeats.

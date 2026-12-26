---
title: Compare two files
linkTitle: Compare two files
weight: 5
---

A service works on one server and fails on another, and their settings are almost the same. This guide finds the
differences between two files, and separates real differences from changed numbers and dates.

```console
$ cat staging.conf
[server]
port = 8080
workers = 4
timeout = 30

[database]
host = db-staging.example.com
pool = 10
$ cat production.conf
[server]
port = 8080
workers = 16
timeout = 30
keepalive = 75

[database]
host = db1.example.com
pool = 40
```

## Find the lines that differ

The default command can take its patterns from a file. Here each line of `staging.conf` is a pattern, and the command
prints the lines of `production.conf` that match no pattern. A program needs no pattern for this, because it can compare
the lines directly:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n -v -x -F -f staging.conf production.conf
3:workers = 16
5:keepalive = 75
8:host = db1.example.com
9:pool = 40
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let staging = "[server]
port = 8080
workers = 4
timeout = 30

[database]
host = db-staging.example.com
pool = 10
";
let production = "[server]
port = 8080
workers = 16
timeout = 30
keepalive = 75

[database]
host = db1.example.com
pool = 40
";
let known: Vec<&str> = staging.lines().collect();
let new: Vec<&str> = production.lines().filter(|line| !known.contains(line)).collect();
assert_eq!(new, ["workers = 16", "keepalive = 75", "host = db1.example.com", "pool = 40"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> staging = set(open("staging.conf").read().splitlines())
>>> [line for line in open("production.conf").read().splitlines() if line not in staging]
['workers = 16', 'keepalive = 75', 'host = db1.example.com', 'pool = 40']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./production.conf | Where-Object { $_ -notin (Get-Content -Path ./staging.conf) }
workers = 16
keepalive = 75
host = db1.example.com
pool = 40
```
{{< /tab >}}
{{< /tabs >}}

| Option | What it does |
|---|---|
| `-f staging.conf` | Reads the patterns from this file, one on each line. |
| `-F` | Reads each pattern as plain text. |
| `-x` | Compares whole lines. |
| `-v` | Prints the lines that do not match. |
| `-n` | Prints the line numbers. |

Exchange the two files to find the lines that are only in `staging.conf`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n -v -x -F -f production.conf staging.conf
3:workers = 4
7:host = db-staging.example.com
8:pool = 10
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let staging = "[server]
port = 8080
workers = 4
timeout = 30

[database]
host = db-staging.example.com
pool = 10
";
let production = "[server]
port = 8080
workers = 16
timeout = 30
keepalive = 75

[database]
host = db1.example.com
pool = 40
";
let known: Vec<&str> = production.lines().collect();
let old: Vec<&str> = staging.lines().filter(|line| !known.contains(line)).collect();
assert_eq!(old, ["workers = 4", "host = db-staging.example.com", "pool = 10"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> production = set(open("production.conf").read().splitlines())
>>> [line for line in open("staging.conf").read().splitlines() if line not in production]
['workers = 4', 'host = db-staging.example.com', 'pool = 10']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./staging.conf | Where-Object { $_ -notin (Get-Content -Path ./production.conf) }
workers = 4
host = db-staging.example.com
pool = 10
```
{{< /tab >}}
{{< /tabs >}}

## Find only the values that differ

`@novel:@staging.conf` is true for a value that is not in `staging.conf`. The dot after it is the value itself:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@novel:@staging.conf .' production.conf
[31..33] "16"
[47..56] "keepalive"
[59..61] "75"
[81..84] "db1"
[104..106] "40"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let staging = "[server]
port = 8080
workers = 4
timeout = 30

[database]
host = db-staging.example.com
pool = 10
";
let production = "[server]
port = 8080
workers = 16
timeout = 30
keepalive = 75

[database]
host = db1.example.com
pool = 40
";
let inputs = [("staging.conf", staging.as_bytes())];
let new = trex::parser::parse_with_inputs("@novel:@staging.conf .", &trex::ShapeSet::new(), &inputs).expect("valid pattern");
let values: Vec<&str> = trex::scan(&new, production.as_bytes()).iter().map(|s| &production[s.range()]).collect();
assert_eq!(values, ["16", "keepalive", "75", "db1", "40"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> new = trex.Pattern("@novel:@staging.conf .")
>>> [m.text for m in new.scan(open("production.conf").read())]
['16', 'keepalive', '75', 'db1', '40']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@novel:@staging.conf .' -Path ./production.conf -Raw
16
keepalive
75
db1
40
```
{{< /tab >}}
{{< /tabs >}}

The order of the lines is not important here, so this also works for two files that are sorted differently.

## Measure how similar two files are

`trex siblings --by content` pairs the lines of the two files and counts them:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex siblings --by content staging.conf production.conf
trex siblings: 2 files, paired by content with the first file, its tokens within paired supertokens

             positions  in 2+ files  match  differ  match %  match from start  longest run
lines               10            7      5       2    71.4%                 2            2
tokens              32           23     21       2    91.3%                 8            8
supertokens          9            6      4       2    66.7%                 2            2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;
use trex::siblings::{TokenPairing, read_paired};

let staging = b"port = 8080\nworkers = 4\ntimeout = 30\n";
let production = b"port = 8080\nworkers = 16\ntimeout = 30\nkeepalive = 75\n";
let lines = read_paired(&[staging, production], Grain::Byte, TokenPairing::TopDown).lines;
assert_eq!((lines.positions, lines.matching, lines.differing), (4, 2, 1));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> lines = trex.axes.siblings(["staging.conf", "production.conf"], by="content").lines
>>> lines.positions, lines.matching, lines.differing
(10, 5, 2)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSiblings -Path ./staging.conf, ./production.conf -By Content).Lines | Select-Object Positions, Matching, Differing

Positions Matching Differing
--------- -------- ---------
       10        5         2
```
{{< /tab >}}
{{< /tabs >}}

| Number in the row `lines` | What it counts |
|---|---|
| 10 positions | All lines of the two files together, where a pair counts as one. |
| 7 in 2+ files | The lines that have a partner in the other file. |
| 5 match | The pairs with exactly the same text. |
| 2 differ | The pairs where only digits differ: `workers` and `pool`. |

The other three lines have no partner. They are `keepalive`, and the line `host` of each file.

## A second example: two logs

Almost every line of a log has a time or a number, so all lines of two logs are different. Compare the forms of the
lines instead:

```console
$ cat monday.log
2026-03-02 08:00:01 INFO request 4410 done in 12ms
2026-03-02 08:00:02 WARN cache miss for item 118
2026-03-02 08:00:04 WARN cache miss for item 131
2026-03-02 08:00:05 INFO request 4412 done in 11ms
$ cat tuesday.log
2026-03-03 08:00:01 INFO request 5120 done in 14ms
2026-03-03 08:00:03 WARN cache miss for item 204
2026-03-03 08:00:03 ERROR cache refused the connection to 10.0.0.7
2026-03-03 08:00:04 INFO request 5121 done in 310ms
2026-03-03 08:00:07 WARN cache miss for item 118
2026-03-03 08:00:09 ERROR cache refused the connection to 10.0.0.7
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex templates tuesday.log --against monday.log --novel
novel   2  <timestamp> ERROR cache refused the connection to 10.0.0.7
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::templates::Mining;

let monday = "2026-03-02 08:00:01 INFO request 4410 done in 12ms
2026-03-02 08:00:02 WARN cache miss for item 118
2026-03-02 08:00:04 WARN cache miss for item 131
2026-03-02 08:00:05 INFO request 4412 done in 11ms
";
let tuesday = "2026-03-03 08:00:01 INFO request 5120 done in 14ms
2026-03-03 08:00:03 WARN cache miss for item 204
2026-03-03 08:00:03 ERROR cache refused the connection to 10.0.0.7
2026-03-03 08:00:04 INFO request 5121 done in 310ms
2026-03-03 08:00:07 WARN cache miss for item 118
2026-03-03 08:00:09 ERROR cache refused the connection to 10.0.0.7
";
let forms = Mining::mine(tuesday.as_bytes());
let shared = forms.shared_with(&Mining::mine(monday.as_bytes()));
let new: Vec<(usize, String)> = forms.templates.iter().zip(&shared).filter(|(_, shared)| !**shared).map(|(form, _)| (form.count(), form.readable())).collect();
assert_eq!(new, [(2, "<timestamp> ERROR cache refused the connection to 10.0.0.7".to_string())]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import pathlib
>>> for form in trex.templates(path="tuesday.log", against=pathlib.Path("monday.log"), novel=True):
...     print(form["count"], form["readable"])
2 <timestamp> ERROR cache refused the connection to 10.0.0.7
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexRecordShape -Path ./tuesday.log -Against ./monday.log -Novel | Select-Object Count, Readable

Count Readable
----- --------
    2 <timestamp> ERROR cache refused the connection to 10.0.0.7
```
{{< /tab >}}
{{< /tabs >}}

Only the error is new on Tuesday. The number before it is the number of such lines.

## Common mistakes

### A line that differs only in spaces is printed

`-x` compares every character, so `port = 8080` and `port=8080` are different lines. `@novel` compares values and
ignores spaces.

### Every line after a new one differs

Without `--by content`, `trex siblings` compares line 5 with line 5. One additional line moves all lines after it.
Use `--by content` when lines can be added.

## Next steps

- [Summarize a log](../../work-with-logs/summarize-a-log/) explains the forms of lines.
- [Find repeated or new values](../../find-what-looks-wrong/find-repeated-or-new-values/) has more uses of `@novel`.
- [The siblings axis](../../../reference/axes/siblings/) in the reference lists every count.

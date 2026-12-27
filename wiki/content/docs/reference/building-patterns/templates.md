---
title: Forms of lines
linkTitle: Forms of lines
weight: 1
---

Two lines have the same form if they have the same kinds of tokens in the same order. TREX lists the forms of a log with
their number of lines, the most frequent first. A long log often has only a few forms:

```console
$ cat requests.log
10.0.0.1 GET /index.html status 200 12ms
10.0.0.2 GET /about.html status 200 8ms
10.0.0.1 POST /login status 302 40ms
10.0.0.3 GET /index.html status 200 11ms
10.0.0.9 GET /admin status 403 3ms
kernel: disk failure on /dev/sda
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex templates requests.log
5  <ip> <word> <path> status <number> <duration>
1  kernel: disk failure on /dev/sda
$ trex templates requests.log --pattern
5  \I \W \L "status" \N \R
1  "kernel" ":" "disk" "failure" "on" "/dev/sda"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"10.0.0.1 GET /index.html status 200 12ms
10.0.0.2 GET /about.html status 200 8ms
10.0.0.1 POST /login status 302 40ms
10.0.0.3 GET /index.html status 200 11ms
10.0.0.9 GET /admin status 403 3ms
kernel: disk failure on /dev/sda
";
let forms = trex::templates::Mining::mine(log).templates;
assert_eq!(forms[0].count(), 5);
assert_eq!(forms[0].readable(), "<ip> <word> <path> status <number> <duration>");
assert_eq!(forms[0].pattern(), r#"\I \W \L "status" \N \R"#);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for form in trex.templates(path="requests.log"):
...     print(form["count"], form["readable"], "|", form["pattern"])
5 <ip> <word> <path> status <number> <duration> | \I \W \L "status" \N \R
1 kernel: disk failure on /dev/sda | "kernel" ":" "disk" "failure" "on" "/dev/sda"
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexRecordShape -Path ./requests.log | Select-Object Count, Readable, Pattern

Count Readable                                      Pattern
----- --------                                      -------
    5 <ip> <word> <path> status <number> <duration> \I \W \L "status" \N \R
    1 kernel: disk failure on /dev/sda              "kernel" ":" "disk" "failure" "on" "/dev/sda"
```
{{< /tab >}}
{{< /tabs >}}

A text that is equal in all lines of a form stays as it is, such as `status`. Any other token is shown by its kind, such as
`<ip>`. The pattern of a form finds all lines of this form.

## Rare forms

A form is rare if it has fewer lines than the average form. In this log, the average is three lines:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex templates requests.log --rare
1  kernel: disk failure on /dev/sda
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::templates::{Mining, Rarity};

let log = b"10.0.0.1 GET /index.html status 200 12ms
10.0.0.2 GET /about.html status 200 8ms
10.0.0.1 POST /login status 302 40ms
kernel: disk failure on /dev/sda
";
let forms = Mining::mine(log);
let rare: Vec<String> = (0..forms.templates.len())
    .filter(|&i| forms.is_rare(i, Rarity::Mean))
    .map(|i| forms.templates[i].readable())
    .collect();
assert_eq!(rare, ["kernel: disk failure on /dev/sda"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [form["readable"] for form in trex.templates(path="requests.log", rare=True)]
['kernel: disk failure on /dev/sda']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexRecordShape -Path ./requests.log -Rare).Readable
kernel: disk failure on /dev/sda
```
{{< /tab >}}
{{< /tabs >}}

`--cut 5` sets the limit to five lines, and `--cut 1%` to one percent of the lines. In a pattern,
[`@shape:rare`](../../axes/shape/) is a place in a line with a rare form.

## Compare two logs

`--against` compares the forms with those of a second log. A form is `shared` if the second log also has it, and `novel`
if not:

```console
$ cat today.log
user bob logged in
user amy logged in
disk sda ok
disk sdb ok
quota 90 exceeded
$ cat yesterday.log
user carl logged in
user dana logged in
user eve logged in
disk sda ok
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex templates today.log --against yesterday.log
novel   2  disk <word> ok
shared  2  user <word> logged in
novel   1  quota 90 exceeded
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::templates::Mining;

let today = Mining::mine(b"user bob logged in\nuser amy logged in\ndisk sda ok\ndisk sdb ok\nquota 90 exceeded\n");
let yesterday = Mining::mine(b"user carl logged in\nuser dana logged in\nuser eve logged in\ndisk sda ok\n");
let shared = today.shared_with(&yesterday);
let novel: Vec<String> = today.templates.iter().zip(&shared).filter(|(_, s)| !**s).map(|(t, _)| t.readable()).collect();
assert_eq!(novel, ["disk <word> ok", "quota 90 exceeded"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> from pathlib import Path
>>> for form in trex.templates(path="today.log", against=Path("yesterday.log")):
...     print(form["novel"], form["count"], form["readable"])
True 2 disk <word> ok
False 2 user <word> logged in
True 1 quota 90 exceeded
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexRecordShape -Path ./today.log -Against ./yesterday.log | Select-Object Novel, Count, Readable

Novel Count Readable
----- ----- --------
 True     2 disk <word> ok
False     2 user <word> logged in
 True     1 quota 90 exceeded
```
{{< /tab >}}
{{< /tabs >}}

`disk <word> ok` is novel, because the second log has only `disk sda ok`. One line is not enough to show that the name can
change. Compare a log with several older logs to get fewer novel forms.

- `--novel` prints only the novel forms.
- In Python, a string for `against` is a text, and a `Path` is a file.

## Records of several lines

With `--record`, TREX compares [records](../../records/record-units/) and not lines:

```console
$ cat jobs.log
job alpha
status ok
took 12s

job bravo
status failed
took 30s
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex templates jobs.log --record paragraph
2  job <word>
status <word>
took <duration>
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;

let log = b"job alpha\nstatus ok\ntook 12s\n\njob bravo\nstatus failed\ntook 30s\n";
let records = RecordUnit::Paragraph.records(log).expect("paragraphs");
let forms = trex::templates::Mining::mine_records(&trex::lexer::lex(log), log, &records).templates;
assert_eq!(forms.len(), 1);
assert_eq!(forms[0].readable(), "job <word>\nstatus <word>\ntook <duration>");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> print(trex.templates(path="jobs.log", record="paragraph")[0]["readable"])
job <word>
status <word>
took <duration>
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexRecordShape -Path ./jobs.log -Record paragraph).Readable
job <word>
status <word>
took <duration>
```
{{< /tab >}}
{{< /tabs >}}

`--record-start` and `--record-span` take a pattern for the start of a record, or for the whole record.

## Declared tokens

With a [declaration](../../pattern-files/), a token of your own format is one part of the form, with its name:

```console
$ cat tickets.log
OPS-1203 opened for anna
OPS-1204 opened for ben
OPS-1300 opened for carla
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex templates tickets.log
3  OPS-<number> opened for <word>
$ trex templates tickets.log --shape 'ticket = `OPS-\d{1,6}`'
3  <ticket> opened for <word>
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{Precedence, ShapeSet, records::RecordUnit, templates::Mining};

let log = b"OPS-1203 opened for anna\nOPS-1204 opened for ben\nOPS-1300 opened for carla\n";
let mut names = ShapeSet::new();
names.declare(r"ticket = `OPS-\d{1,6}`", Precedence::Before).expect("a declaration");
let lines = RecordUnit::Line.records(log).expect("lines");
let forms = Mining::mine_parts(log, &lines, &names).templates;
assert_eq!(forms[0].readable(), "<ticket> opened for <word>");
assert_eq!(forms[0].pattern(), r#"\{ticket} "opened" "for" \W"#);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> names = trex.Library()
>>> names.shape("ticket", r"OPS-\d{1,6}")
>>> for form in trex.templates(path="tickets.log", lib=names):
...     print(form["readable"], "|", form["pattern"])
<ticket> opened for <word> | \{ticket} "opened" "for" \W
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Register-TrexAtom ticket -Shape 'OPS-\d{1,6}'
PS> Get-TrexRecordShape -Path ./tickets.log | Select-Object Readable, Pattern

Readable                   Pattern
--------                   -------
<ticket> opened for <word> \{ticket} "opened" "for" \W

PS> Unregister-TrexAtom ticket
```
{{< /tab >}}
{{< /tabs >}}

A search with the pattern of such a form needs the same declaration.

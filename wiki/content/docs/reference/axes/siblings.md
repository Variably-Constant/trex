---
title: Siblings axis
linkTitle: Siblings
weight: 24
---

The siblings axis compares several files of one kind, such as the settings of all web servers. It counts the places where the
files are the same, and the places where they are different.

Use it to find a setting that is different on one server, or to see whether a set of files has one common form:

```console
$ cat web1.conf
host = web1
port = 8080
timeout = 30
region = eu
$ cat web2.conf
host = web2
port = 8080
timeout = 30
region = eu
$ cat web3.conf
host = web3
port = 8080
timeout = 60
region = eu
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex siblings web1.conf web2.conf web3.conf
trex siblings: 3 files, compared position by position

             positions  in 2+ files  match  differ  match %  match from start  longest run
bytes               49           49     47       2    95.9%                10           23
lines                4            4      2       2    50.0%                 0            1
tokens              12           12     10       2    83.3%                 2            5
token kinds         12           12     12       0   100.0%                12           12
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;

let web1 = b"host = web1\nport = 8080\ntimeout = 30\nregion = eu\n";
let web2 = b"host = web2\nport = 8080\ntimeout = 30\nregion = eu\n";
let web3 = b"host = web3\nport = 8080\ntimeout = 60\nregion = eu\n";
let report = trex::siblings::read(&[&web1[..], &web2[..], &web3[..]], Grain::Byte);
assert_eq!((report.lines.matching, report.lines.differing), (2, 2));
assert_eq!((report.kinds.matching, report.kinds.differing), (12, 0));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> report = trex.axes.siblings(["web1.conf", "web2.conf", "web3.conf"])
>>> report.lines.matching, report.lines.differing, report.lines.matching_share
(2, 2, 0.5)
>>> report.kinds.matching, report.kinds.differing
(12, 0)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Measure-TrexSiblings -Path web1.conf, web2.conf, web3.conf | Format-List Siblings, Bytes, Lines, Tokens, Kinds

Siblings : 3
Bytes    : 47 of 49 positions match
Lines    : 2 of 4 positions match
Tokens   : 10 of 12 positions match
Kinds    : 12 of 12 positions match
```
{{< /tab >}}
{{< /tabs >}}

## Read the report

| Row | What is compared |
|---|---|
| `bytes` | The bytes with the same position in each file. |
| `lines` | The lines with the same number. |
| `tokens` | The tokens with the same number. A token is a word, a number or a sign. |
| `token kinds` | The kinds of these tokens, such as word or number, and not their text. |

| Column | Meaning |
|---|---|
| `positions` | The number of places in the longest file. |
| `in 2+ files` | The places that two files or more have. |
| `match`, `differ` | The places where these files are the same, and where they are different. |
| `match %` | The share of the places that are the same. |
| `match from start` | The number of places before the first difference. |
| `longest run` | The largest number of equal places in a row. |

All token kinds match here, so the files have one form. Two lines have different values.

A pattern has no condition for this axis. To find a value that only one file has, use `@novel:@FILE`. See [Echo](../echo/).

## Find the lines that differ

`--grain super --layer line` compares each line of the first file with the other files:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex siblings web1.conf web2.conf web3.conf --grain super --layer line
trex siblings (super grain, line layer): 3 files, 4 supertokens in the first, compared position by position

             positions  in 2+ files  match  differ  match %  match from start  longest run
bytes               49           49     47       2    95.9%                10           23
lines                4            4      2       2    50.0%                 0            1
tokens              12           12     10       2    83.3%                 2            5
token kinds         12           12     12       0   100.0%                12           12

  each supertoken over its tile (token positions: by text n, match and differ, then by kind match and differ), every 1 of 4:
    @     0  host = web1    n=3    match=2    differ=1    kinds match=3    differ=0
    @    12  port = 8080    n=3    match=3    differ=0    kinds match=3    differ=0
    @    24  timeout = 30   n=3    match=2    differ=1    kinds match=3    differ=0
    @    37  region = eu    n=3    match=3    differ=0    kinds match=3    differ=0
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;

let web1 = b"host = web1; port = 8080; timeout = 30; region = eu";
let web2 = b"host = web2; port = 8080; timeout = 30; region = eu";
let web3 = b"host = web3; port = 8080; timeout = 60; region = eu";
let report = trex::siblings::read(&[&web1[..], &web2[..], &web3[..]], Grain::Super);
let different: Vec<_> = report.supertokens.iter().map(|unit| unit.tokens.differing).collect();
assert_eq!(different, [1, 0, 1, 0]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.siblings(["web1.conf", "web2.conf", "web3.conf"], grain="super", layer="line")
>>> [unit.text for unit in report.supertokens if unit.tokens.differing > 0]
['host = web1', 'timeout = 30']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $report = Measure-TrexSiblings -Path web1.conf, web2.conf, web3.conf -Grain Super -Layer Line
PS> $report.Supertokens | Where-Object { $_.Tokens.Differing -gt 0 } | ForEach-Object Text
host = web1
timeout = 30
```
{{< /tab >}}
{{< /tabs >}}

The host name must be different on each server. The `timeout` is the setting to check.
[The units of `--grain super`](../../cli/axis-commands/#the-units-of---grain-super) lists the other units, and explains
`every 1 of 4`.

This axis counts, and does not print the other values. [Compare two files](../../../how-to/identify-and-read-other-files/compare-two-files/)
prints the lines that are different.

## Compare files with extra lines

One extra line moves all lines after it, so the lines with the same number have different contents. This file has a comment in
its first line, and another `timeout`:

```console
$ cat new.conf
# moved to the new rack
host = web1
port = 8080
timeout = 45
region = eu
```

`--by content` first finds the lines that belong together, and then compares them:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex siblings web1.conf new.conf
trex siblings: 2 files, compared position by position

             positions  in 2+ files  match  differ  match %  match from start  longest run
bytes               73           49      2      47     4.1%                 0            1
lines                5            4      0       4     0.0%                 0            0
tokens              18           12      2      10    16.7%                 0            1
token kinds         18           12      6       6    50.0%                 0            2
$ trex siblings web1.conf new.conf --by content
trex siblings: 2 files, paired by content with the first file, its tokens within paired supertokens

             positions  in 2+ files  match  differ  match %  match from start  longest run
lines                5            4      3       1    75.0%                 0            2
tokens              18           12     11       1    91.7%                 0            8
supertokens          5            4      3       1    75.0%                 0            2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;
use trex::siblings::{TokenPairing, read, read_paired};

let old = b"host = web1\nport = 8080\ntimeout = 30\nregion = eu\n";
let new = b"# moved to the new rack\nhost = web1\nport = 8080\ntimeout = 45\nregion = eu\n";
let files = [&old[..], &new[..]];
assert_eq!(read(&files, Grain::Byte).lines.matching, 0);
let lines = read_paired(&files, Grain::Byte, TokenPairing::TopDown).lines;
assert_eq!((lines.matching, lines.differing), (3, 1));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.axes.siblings(["web1.conf", "new.conf"]).lines.matching
0
>>> report = trex.axes.siblings(["web1.conf", "new.conf"], by="content")
>>> report.lines.positions, report.lines.matching, report.lines.differing
(5, 3, 1)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSiblings -Path web1.conf, new.conf).Lines.Matching
0

PS> (Measure-TrexSiblings -Path web1.conf, new.conf -By Content).Lines | Format-List Positions, Matching, Differing

Positions : 5
Matching  : 3
Differing : 1
```
{{< /tab >}}
{{< /tabs >}}

Two lines belong together if they are equal, or differ only in their digits. This is why `timeout = 45` belongs to
`timeout = 30`. The comment has no partner, so it is a place in one file only.

With `--by content`, the row `supertokens` compares groups of tokens, and there is no row for bytes and token kinds.

### Compare the tokens of the complete files

TREX first finds the supertokens that belong together, and then compares the tokens inside them. `--exact` compares the tokens of
the complete files instead. It can find more equal tokens, and it is slower for large files:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex siblings web1.conf new.conf --by content --exact
trex siblings: 2 files, paired by content with the first file, its tokens over the whole streams

             positions  in 2+ files  match  differ  match %  match from start  longest run
lines                5            4      3       1    75.0%                 0            2
tokens              18           12     11       1    91.7%                 0            8
supertokens          5            4      3       1    75.0%                 0            2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;
use trex::siblings::{TokenPairing, read_paired};

let old = b"host = web1\nport = 8080\ntimeout = 30\nregion = eu\n";
let new = b"# moved to the new rack\nhost = web1\nport = 8080\ntimeout = 45\nregion = eu\n";
let tokens = read_paired(&[&old[..], &new[..]], Grain::Byte, TokenPairing::Exact).tokens;
assert_eq!((tokens.matching, tokens.differing), (11, 1));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.siblings(["web1.conf", "new.conf"], by="content", exact=True)
>>> report.pairing, report.tokens.matching, report.tokens.differing
('exact', 11, 1)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $report = Measure-TrexSiblings -Path web1.conf, new.conf -By Content -Exact
PS> $report.Pairing, $report.Tokens.Matching, $report.Tokens.Differing
exact
11
1
```
{{< /tab >}}
{{< /tabs >}}

## Options

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--by content` | `by="content"` | `-By Content` | Compares the lines that belong together. |
| `--exact` | `exact=True` | `-Exact` | Compares the tokens of the complete files. |
| `--grain super` | `grain="super"` | `-Grain Super` | Adds each unit of the first file. |

[Axis commands](../../cli/axis-commands/) has the options that most axes have. This axis accepts text files, and no
declarations. In PowerShell, `-Path` can also be a folder, and then all files in it are compared.

## Fields of the report

The names in PowerShell are the same in Pascal case, such as `Siblings`:

| Field | Contents |
|---|---|
| `paths`, `siblings` | The files, and the number of files. |
| `bytes`, `lines`, `tokens`, `kinds` | One comparison for each row. |
| `supertokens` | With `grain="super"`, one item for each unit: `offset`, `text`, `tokens` and `kinds`. |

A comparison has `positions`, `in_two_or_more`, `matching`, `differing`, `matching_share`, `matching_from_start` and
`longest_run`.

With `by="content"`, the report has other fields:

| Field | Contents |
|---|---|
| `pairing` | `top-down`, or `exact` with the option `--exact`. |
| `lines`, `tokens`, `supertokens` | One comparison for each row. |
| `tiles` | With `grain="super"`, one item for each unit: `offset`, `text`, `lines` and `tokens`. |

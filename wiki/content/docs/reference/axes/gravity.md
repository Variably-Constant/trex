---
title: Gravity axis
linkTitle: Gravity
weight: 97
---

The gravity axis finds the tokens that do not fit the tokens around them. It compares each token with the rest of the same file,
so it needs no examples and no rules.

Use it to find the unusual places in a log or a table without a description of the usual ones. In this log, `=` is followed by a
number, except in two lines:

```console
$ cat app.log
12:00:01 INFO start job=17
12:00:02 INFO read rows=1200
12:00:03 INFO read rows=1180
12:00:04 WARN slow disk=sda
12:00:05 INFO read rows=1210
12:00:06 INFO write rows=3590
12:00:07 ERROR lost disk=sdb
12:00:08 INFO read rows=1190
12:00:09 INFO done job=17
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex gravity app.log
trex gravity (token grain): 256 bytes, 54 tokens, 4 types, 0 gravity class(es)
  most strain: 0.68 bits at 'sda' (byte 109, percentile 98)
  weakest cut: 0.53 bits per pair before 'disk' (byte 104, percentile 0)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;
use trex::gravity::Readings;

let log = b"12:00:01 INFO start job=17
12:00:02 INFO read rows=1200
12:00:03 INFO read rows=1180
12:00:04 WARN slow disk=sda
12:00:05 INFO read rows=1210
12:00:06 INFO write rows=3590
12:00:07 ERROR lost disk=sdb
12:00:08 INFO read rows=1190
12:00:09 INFO done job=17
";
let readings = Readings::read(Grain::Token, log, &trex::lexer::lex(log));
assert_eq!((readings.len(), readings.types()), (54, 4));
let (start, end) = readings.span_of(readings.most_strained(1)[0]);
assert_eq!(&log[start..end], b"sda");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> report = trex.axes.gravity(path="app.log")
>>> report.units, report.types
(54, 4)
>>> report.strained[0].text, round(report.strained[0].strain, 2)
('sda', 0.68)
>>> report.weakest[0].text, round(report.weakest[0].bound, 2)
('disk', 0.53)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $report = Measure-TrexGravity -Path ./app.log
PS> $report | Format-List Units, Types

Units : 54
Types : 4

PS> $report.Strained | Select-Object -First 1 | Format-Table Offset, Text, Strain

Offset Text Strain
------ ---- ------
   109 sda    0.68
```
{{< /tab >}}
{{< /tabs >}}

| In the report | Meaning |
|---|---|
| `54 tokens, 4 types` | The number of tokens and of their kinds. This log has times, words, numbers and `=`. |
| `0 gravity class(es)` | The [groups of similar types](#groups-of-similar-types). |
| `most strain` | The token that fits the tokens before it worst. |
| `weakest cut` | The place whose two sides fit each other worst. |
| `percentile 98` | 98 of 100 values in this file are lower. |

## How TREX measures a token

TREX counts how often one kind of token follows another, for each distance between them. Then it compares each count with the
number to expect by chance. Every token gets two values from this, in bits:

| Value | Meaning | Example |
|---|---|---|
| Strain | How unusual the token is after the 32 tokens before it. Below 0, it is usual. | 1 means half as often as by chance. |
| Bound | How well the eight tokens before a place fit the eight tokens after it. | 1 means twice as often as by chance. |

The first token has no values, because nothing comes before it.

## The most unusual tokens

`--strain` lists the tokens with the highest strain, and `--top` gives their number:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex gravity app.log --strain --top 3
trex gravity (token grain): 256 bytes, 54 tokens, 4 types, 0 gravity class(es)
  most strain: 0.68 bits at 'sda' (byte 109, percentile 98)
  weakest cut: 0.53 bits per pair before 'disk' (byte 104, percentile 0)
  most strained (3 of 53 tokens with a reading):
    @   109  sda               0.68 bits  percentile  98
    @   197  sdb               0.62 bits  percentile  96
    @    20  job              -0.24 bits  percentile  94
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;
use trex::gravity::Readings;

let log = b"12:00:01 INFO start job=17
12:00:02 INFO read rows=1200
12:00:03 INFO read rows=1180
12:00:04 WARN slow disk=sda
12:00:05 INFO read rows=1210
12:00:06 INFO write rows=3590
12:00:07 ERROR lost disk=sdb
12:00:08 INFO read rows=1190
12:00:09 INFO done job=17
";
let readings = Readings::read(Grain::Token, log, &trex::lexer::lex(log));
let starts: Vec<usize> = readings.most_strained(3).into_iter().map(|token| readings.start_of(token)).collect();
assert_eq!(starts, [109, 197, 20]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for token in trex.axes.gravity(path="app.log", top=3).strained:
...     print(token.offset, token.text, round(token.strain, 2), round(token.strain_percentile))
109 sda 0.68 98
197 sdb 0.62 96
20 job -0.24 94
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexGravity -Path ./app.log -Top 3).Strained | Format-Table Offset, Text, Strain, StrainPercentile

Offset Text Strain StrainPercentile
------ ---- ------ ----------------
   109 sda    0.68            98.11
   197 sdb    0.62            96.23
    20 job   -0.24            94.34
```
{{< /tab >}}
{{< /tabs >}}

Only `sda` and `sdb` have a strain above 0. `job` is third, but its value is below 0, so it is usual.

The same command finds the missing price in a table:

```console
$ cat prices.csv
date,shop,article,price
2026-03-01,Bern,lamp,19.90
2026-03-01,Bern,table,149.00
2026-03-02,Basel,lamp,19.90
2026-03-02,Bern,chair,n/a
2026-03-03,Basel,table,149.00
2026-03-03,Bern,lamp,19.90
2026-03-04,Basel,chair,49.50
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex gravity prices.csv
trex gravity (token grain): 220 bytes, 58 tokens, 5 types, 0 gravity class(es)
  most strain: 0.28 bits at 'a' (byte 132, percentile 98)
  weakest cut: -0.15 bits per pair before ',' (byte 4, percentile 0)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;
use trex::gravity::Readings;

let table = b"date,shop,article,price
2026-03-01,Bern,lamp,19.90
2026-03-01,Bern,table,149.00
2026-03-02,Basel,lamp,19.90
2026-03-02,Bern,chair,n/a
2026-03-03,Basel,table,149.00
2026-03-03,Bern,lamp,19.90
2026-03-04,Basel,chair,49.50
";
let readings = Readings::read(Grain::Token, table, &trex::lexer::lex(table));
assert_eq!(readings.start_of(readings.most_strained(1)[0]), 132);
assert_eq!(&table[130..133], b"n/a");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> worst = trex.axes.gravity(path="prices.csv").strained[0]
>>> worst.offset, worst.text, round(worst.strain, 2)
(132, 'a', 0.28)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexGravity -Path ./prices.csv -Top 1).Strained | Format-Table Offset, Text, Strain

Offset Text Strain
------ ---- ------
   132 a      0.28
```
{{< /tab >}}
{{< /tabs >}}

`n/a` is three tokens, `n`, `/` and `a`. A second word directly after a sign is rare in this table.

## The weakest places

`--bound` lists the places whose two sides fit each other worst. Each place is before the token in the list:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex gravity app.log --bound --top 4
trex gravity (token grain): 256 bytes, 54 tokens, 4 types, 0 gravity class(es)
  most strain: 0.68 bits at 'sda' (byte 109, percentile 98)
  weakest cut: 0.53 bits per pair before 'disk' (byte 104, percentile 0)
  weakest cuts (4 of 53), each before the token named:
    @   104  disk              0.53 bits per pair  percentile   0
    @   192  disk              0.53 bits per pair  percentile   0
    @   109  sda               0.53 bits per pair  percentile   4
    @   197  sdb               0.53 bits per pair  percentile   4
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;
use trex::gravity::Readings;

let log = b"12:00:01 INFO start job=17
12:00:02 INFO read rows=1200
12:00:03 INFO read rows=1180
12:00:04 WARN slow disk=sda
12:00:05 INFO read rows=1210
12:00:06 INFO write rows=3590
12:00:07 ERROR lost disk=sdb
12:00:08 INFO read rows=1190
12:00:09 INFO done job=17
";
let readings = Readings::read(Grain::Token, log, &trex::lexer::lex(log));
let starts: Vec<usize> = readings.weakest_cuts(4).into_iter().map(|token| readings.start_of(token)).collect();
assert_eq!(starts, [104, 192, 109, 197]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for token in trex.axes.gravity(path="app.log", top=4).weakest:
...     print(token.offset, token.text, round(token.bound, 2))
104 disk 0.53
192 disk 0.53
109 sda 0.53
197 sdb 0.53
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexGravity -Path ./app.log -Top 4).Weakest | Format-Table Offset, Text, Bound

Offset Text Bound
------ ---- -----
   104 disk  0.53
   192 disk  0.53
   109 sda   0.53
   197 sdb   0.53
```
{{< /tab >}}
{{< /tabs >}}

All four places are around the two disk names. The [record unit](../../records/record-units/) `bind` uses such places as the ends
of records.

## Values of each token

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex gravity app.log --field --limit 6
trex gravity (token grain): 256 bytes, 54 tokens, 4 types, 0 gravity class(es)
  most strain: 0.68 bits at 'sda' (byte 109, percentile 98)
  weakest cut: 0.53 bits per pair before 'disk' (byte 104, percentile 0)
  per-token (offset, token, strain in bits and its percentile, bound in bits per pair and its percentile, class):
    @     0  12:00:01             -     -        -     -   -
    @     9  INFO             -0.76    45     1.19    96   -
    @    14  start            -0.47    58     0.77    42   -
    @    20  job              -0.24    94     0.71    38   -
    @    23  =                -1.04    38     0.71    40   -
    @    24  17               -1.17    19     0.87    79   -
    ... (+48 more tokens; raise --limit)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;
use trex::gravity::Readings;

let log = b"12:00:01 INFO start job=17
12:00:02 INFO read rows=1200
12:00:03 INFO read rows=1180
12:00:04 WARN slow disk=sda
12:00:05 INFO read rows=1210
12:00:06 INFO write rows=3590
12:00:07 ERROR lost disk=sdb
12:00:08 INFO read rows=1190
12:00:09 INFO done job=17
";
let readings = Readings::read(Grain::Token, log, &trex::lexer::lex(log));
let rounded = |value: Option<f32>| value.map(|bits| (bits * 100.0).round() / 100.0);
assert_eq!(rounded(readings.reading_of(0).strain), None);
let info = readings.reading_of(1);
assert_eq!((rounded(info.strain), rounded(info.bound)), (Some(-0.76), Some(1.19)));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for token in trex.axes.gravity(path="app.log", detail=True).frames[1:4]:
...     print(token.text, round(token.strain, 2), round(token.bound, 2))
INFO -0.76 1.19
start -0.47 0.77
job -0.24 0.71
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexGravity -Path ./app.log -Detail).Frames | Select-Object -First 4 | Format-Table Offset, Text, Strain, StrainPercentile, Bound, BoundPercentile

Offset Text     Strain StrainPercentile Bound BoundPercentile
------ ----     ------ ---------------- ----- ---------------
     0 12:00:01
     9 INFO     -0.76  45.28            1.19  96.23
    14 start    -0.47  58.49            0.77  41.51
    20 job      -0.24  94.34            0.71  37.74
```
{{< /tab >}}
{{< /tabs >}}

The columns are the position, the token, its strain with the percentile, its bound with the percentile, and its group.

## Conditions in a pattern

These conditions need `trex scan`, because they compare each token with the whole file. `${@gravity.strain}` prints the value of
a match:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@strain>0b .' app.log --format 'line ${line}: ${0} has the strain ${@gravity.strain}'
line 4: sda has the strain 0.68
line 7: sdb has the strain 0.62
$ trex scan '@bound<10 .' app.log -H
app.log:4:20: "disk"
app.log:4:25: "sda"
app.log:7:21: "disk"
app.log:7:26: "sdb"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "12:00:01 INFO start job=17
12:00:02 INFO read rows=1200
12:00:03 INFO read rows=1180
12:00:04 WARN slow disk=sda
12:00:05 INFO read rows=1210
12:00:06 INFO write rows=3590
12:00:07 ERROR lost disk=sdb
12:00:08 INFO read rows=1190
12:00:09 INFO done job=17
";
let found = |pattern: &str| -> Vec<&str> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, log.as_bytes()).iter().map(|span| &log[span.range()]).collect()
};
assert_eq!(found("@strain>0b ."), ["sda", "sdb"]);
assert_eq!(found("@bound<10 ."), ["disk", "sda", "disk", "sdb"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> log = trex.read("app.log")
>>> for match in trex.Pattern("@strain>0b .").scan(log):
...     print(match.format("${0} has the strain ${@gravity.strain}", log))
sda has the strain 0.68
sdb has the strain 0.62
>>> [match.text for match in trex.Pattern("@bound<10 .").scan(log)]
['disk', 'sda', 'disk', 'sdb']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@strain>0b .' -Path ./app.log -Format 'line ${line}: ${0} has the strain ${@gravity.strain}'
line 4: sda has the strain 0.68
line 7: sdb has the strain 0.62

PS> (Select-TrexMatch '@bound<10 .' -Path ./app.log -Raw) -join ' '
disk sda disk sdb
```
{{< /tab >}}
{{< /tabs >}}

| Condition | Matches a token |
|---|---|
| `@strain>0b` | With a strain above 0 bits. |
| `@strain>90` | With a strain higher than 90 of 100 values in the file. |
| `@bound<0.6b` | After a place with a bound below 0.6 bits. |
| `@bound<10` | After one of the weakest 10 of 100 places. |
| `@kin("x")` | Of the same kind as the example `x`, or of the same group. |
| `=kin name` | Of the same kind as a saved name, or of the same group. |

To choose a limit, list the values with `--strain` or `--bound` first:

- Use bits if the values have a clear gap. Here, only the two disk names are above 0.
- Use a percentage if all values are close together, as the bounds are here.
- A percentage finds tokens in every file. `@strain>90` finds five tokens in this log, and three of them are usual.

Add `:byte` or `:super` to the name to compare characters or [supertokens](../units/), as in `@strain:byte>90`. A supertoken is a
group of tokens that TREX reads as one unit, such as a line of a log.

### Lines with the same form

With `:super`, `@kin` accepts a whole line as an example. It finds the lines with the same form, also if the example is not in the
file. `=kin:super` does the same with a saved name:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '^ @kin:super("09:30:00 ERROR full disk=sdc") .*? $ .' app.log -H
app.log:4:1: "12:00:04 WARN slow disk=sda"
app.log:7:1: "12:00:07 ERROR lost disk=sdb"
$ trex scan '"WARN":first .*? ^ (=kin:super first):next' app.log --format 'line ${line}: the next similar line starts with ${next}'
line 4: the next similar line starts with 12:00:07
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "12:00:01 INFO start job=17
12:00:02 INFO read rows=1200
12:00:03 INFO read rows=1180
12:00:04 WARN slow disk=sda
12:00:05 INFO read rows=1210
12:00:06 INFO write rows=3590
12:00:07 ERROR lost disk=sdb
12:00:08 INFO read rows=1190
12:00:09 INFO done job=17
";
let similar = trex::parse(r#"^ @kin:super("09:30:00 ERROR full disk=sdc") .*? $ ."#).expect("valid pattern");
let lines: Vec<&str> = trex::scan(&similar, log.as_bytes()).iter().map(|span| &log[span.range()]).collect();
assert_eq!(lines, ["12:00:04 WARN slow disk=sda", "12:00:07 ERROR lost disk=sdb"]);

let next = trex::parse(r#""WARN":first .*? ^ (=kin:super first):next"#).expect("valid pattern");
let spans = trex::scan(&next, log.as_bytes());
let found = trex::captures(&next, log.as_bytes(), &spans);
assert_eq!(found[0].group("next", log.as_bytes()), Some(&b"12:00:07"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> similar = trex.Pattern('^ @kin:super("09:30:00 ERROR full disk=sdc") .*? $ .', tokens=True)
>>> [match.text for match in similar.scan(log)]
['12:00:04 WARN slow disk=sda', '12:00:07 ERROR lost disk=sdb']
>>> following = trex.Pattern('"WARN":first .*? ^ (=kin:super first):next', tokens=True)
>>> [match["next"] for match in following.scan(log)]
['12:00:07']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $similar = New-TrexPattern '^ @kin:super("09:30:00 ERROR full disk=sdc") .*? $ .' -Tokens
PS> Select-TrexMatch $similar -Path ./app.log -Raw
12:00:04 WARN slow disk=sda
12:00:07 ERROR lost disk=sdb

PS> $following = New-TrexPattern '"WARN":first .*? ^ (=kin:super first):next' -Tokens
PS> (Select-TrexMatch $following -Path ./app.log).Captures.next
12:00:07
```
{{< /tab >}}
{{< /tabs >}}

In Python and PowerShell, `tokens=True` and `-Tokens` make sure that a pattern with `^` is read as a TREX pattern.

## Groups of similar types

If a file has at least 16 frequent types, TREX also sorts them into 16 groups. The types of one group are used in similar places.
Two settings give enough types: `--grain byte` makes each character a type, and `--group identity` makes each word a type.

Moby-Dick is a long novel. In its text, the vowels `a`, `e` and `o` are in one group, and so are the words `his` and `he`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex gravity moby.txt --grain byte --classes | trex a
    class  6: 324114 bytes of 'a', 'e', 'o', 's'
$ trex gravity moby.txt --group identity --classes | trex his
    class  8: 4134 tokens of 'his', 'he'
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;
use trex::gravity::Readings;
use trex::orbit::OrbitGroup;

let novel = std::fs::read("tests/documented/moby.txt").expect("the novel");
let letters = Readings::read(Grain::Byte, &novel, &[]);
assert!(letters.kin(u32::from(b'a'), u32::from(b'e')));

let words = Readings::read_orbits(OrbitGroup::Identity, &novel, &trex::lexer::lex(&novel));
let (his, he) = (words.type_named("his").expect("a type"), words.type_named("he").expect("a type"));
assert!(words.kin(his, he));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> letters = trex.axes.gravity(path="moby.txt", grain="byte")
>>> [group.types for group in letters.classes if "a" in group.types]
[['a', 'e', 'o', 's']]
>>> words = trex.axes.gravity(path="moby.txt", group="identity")
>>> [group.types for group in words.classes if "his" in group.types]
[['his', 'he']]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $letters = Measure-TrexGravity -Path ./moby.txt -Grain Byte
PS> ($letters.Classes | Where-Object { $_.Types -ccontains 'a' }).Types -join ' '
a e o s

PS> $words = Measure-TrexGravity -Path ./moby.txt -Group identity
PS> ($words.Classes | Where-Object { $_.Types -ccontains 'his' }).Types -join ' '
his he
```
{{< /tab >}}
{{< /tabs >}}

`--group` accepts [the rules of the orbit axis](../orbit/#rules). With `case`, for example, `The` and `the` are one type. The 255
most frequent texts are types, and all other texts together are one more.

## Options

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--strain`, `--bound` | `strained`, `weakest` | `Strained`, `Weakest` | Python and PowerShell always return them. |
| `--top K` | `top=` | `-Top` | The length of these two lists. The default is 8. |
| `--field` | `detail=True` | `-Detail` | Adds the values of each token. |
| `--classes` | `classes` | `Classes` | The groups of similar types. |
| `--group RULE` | `group=` | `-Group` | Makes a type of each text, and not of each kind of token. |
| `--grain byte` | `grain="byte"` | `-Grain Byte` | Compares characters. |
| `--grain super` | `grain="super"` | `-Grain Super` | Compares supertokens. |

[Axis commands](../../cli/axis-commands/) has the options that most axes have.

## Fields of the report

The names in PowerShell are the same in Pascal case, such as `Strained`:

| Field | Contents |
|---|---|
| `units`, `types` | The number of tokens, and of their types. |
| `strained`, `weakest`, `frames` | One item for each token: `offset`, `text` and the next four values. |
| `strain`, `strain_percentile` | The strain, and its place among all values of the file. |
| `bound`, `bound_percentile` | The bound of the place before the token, and its place among all values. |
| `classes` | One item for each group: `class_`, `types`, and `units` with the number of tokens. |

A token in `frames` also has `class_`, the number of its group. In PowerShell, this field is `Class`.

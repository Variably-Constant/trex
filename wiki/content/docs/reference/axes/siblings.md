---
title: The siblings axis
linkTitle: Siblings
weight: 24
---

Compares a set of files of one kind position by position: the same byte offset, line number and
token number in each file, and where the files match and where they differ.

Source: [`src/siblings.rs`](https://github.com/Variably-Constant/trex/blob/main/src/siblings.rs).

## What it reads that nothing else does

```text
a.txt      b.txt      c.txt
start      start      start
alpha 1    alpha 2    alpha 1
beta       beta       gamma
```

Every other axis looks at one input. A set of files of one kind, such as the logs of one job's
runs or the pages written from one template, has a common outline, and the siblings axis shows
where the files of the set match. These three match on their first line, differ in a number on
the second and in a word on the third. By byte, the first 12 bytes are the same in all three
files. By token kind, every position matches, since a number in place of a number and a word in
place of a word keep each token's kind.

## The readings

| Column | What it counts |
|---|---|
| Positions | The positions, up to the longest file's: byte offsets, line numbers or token numbers. |
| In 2+ files | The positions in two files or more. |
| Match | Of those, the positions where every file with the position has the same value. |
| Differ | Of those, the positions where the values differ. |
| Match % | Match as a share of in 2+ files. |
| Match from start | The positions from the start where every file matches. |
| Longest run | The longest run of matching positions. |

A position past the end of a shorter file is in fewer files, and a position in only one file
neither matches nor differs. The token kinds row compares each token's kind, such as a word or a
number, not its text.

## Reading the axis

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ cat a.txt
start
alpha 1
beta
$ cat b.txt
start
alpha 2
beta
$ cat c.txt
start
alpha 1
gamma
$ trex siblings a.txt b.txt c.txt
trex siblings: 3 files, compared position by position

             positions  in 2+ files  match  differ  match %  match from start  longest run
bytes               20           19     13       6    68.4%                12           12
lines                3            3      1       2    33.3%                 1            1
tokens               4            4      2       2    50.0%                 2            2
token kinds          4            4      4       0   100.0%                 4            4
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;
use trex::siblings;

let a: &[u8] = b"start\nalpha 1\nbeta\n";
let b: &[u8] = b"start\nalpha 2\nbeta\n";
let c: &[u8] = b"start\nalpha 1\ngamma\n";
let read = siblings::read(&[a, b, c], Grain::Byte);
let bytes = read.bytes;
assert_eq!((bytes.positions, bytes.in_two_or_more, bytes.matching, bytes.differing), (20, 19, 13, 6));
assert_eq!((bytes.matching_from_start, bytes.longest_run), (12, 12));
assert_eq!((read.kinds.matching, read.kinds.differing), (4, 0));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> s = trex.axes.siblings(["a.txt", "b.txt", "c.txt"])
>>> s.siblings, s.bytes.matching, s.bytes.differing, s.bytes.matching_from_start, s.kinds.matching_share
(3, 13, 6, 12, 1.0)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSiblings -Path a.txt, b.txt, c.txt).Bytes | Format-List Positions, InTwoOrMore, Matching, Differing, MatchingFromStart, LongestRun

Positions         : 20
InTwoOrMore       : 19
Matching          : 13
Differing         : 6
MatchingFromStart : 12
LongestRun        : 12
```
{{< /tab >}}
{{< /tabs >}}

The 20th byte is the newline after `gamma`, which only `c.txt` has. Of the other 19, the 12 of
`start` and `alpha ` match, then the number differs, the newline after it matches, and the five
bytes of the third line differ.

The command takes the files of the set, with `--grain`, `--limit`, `--by` and `--exact` below.
Each file is decoded the way a scan decodes a file, and a binary file, one with a NUL byte, is
refused by name:
`trex siblings` and `trex.axes.siblings` stop with an error, and `Measure-TrexSiblings` names it
in an error and compares the rest. A directory given to `Measure-TrexSiblings` is walked, and
every file found joins the set, as do files piped in.

### Each supertoken

`--grain super` adds each [supertoken](../../explanation/architecture/#supertokens) of the first
file, read over its tile: the supertoken and the bytes back to the one before it. A tile's reading
is the set compared at the token positions inside it, by each token's text and by its kind; the
last tile also reads the positions past the first file's last token, so the tiles add up to the
tokens and token kinds rows. Below, `alpha 1` contains the number that differs and `beta` the word
that `c.txt` changes. The first file's lines read as prose with no mark to end a sentence, so with
no layer named they would be one sentence; the example names the role cut, whose units here are
the lines. The listing shows about 24 supertokens spread evenly, or the first `N` with
`--limit N`.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ cat a.txt
start
alpha 1
beta
$ cat b.txt
start
alpha 2
beta
$ cat c.txt
start
alpha 1
gamma
$ trex siblings a.txt b.txt c.txt --grain super --layer role
trex siblings (super grain): 3 files, 3 supertokens in the first, compared position by position

             positions  in 2+ files  match  differ  match %  match from start  longest run
bytes               20           19     13       6    68.4%                12           12
lines                3            3      1       2    33.3%                 1            1
tokens               4            4      2       2    50.0%                 2            2
token kinds          4            4      4       0   100.0%                 4            4

  each supertoken over its tile (token positions: by text n, match and differ, then by kind match and differ), every 1 of 3:
    @     0  start          n=1    match=1    differ=0    kinds match=1    differ=0
    @     6  alpha 1        n=2    match=1    differ=1    kinds match=2    differ=0
    @    14  beta           n=1    match=0    differ=1    kinds match=1    differ=0
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;
use trex::siblings;

let a: &[u8] = b"start\nalpha 1\nbeta\n";
let b: &[u8] = b"start\nalpha 2\nbeta\n";
let c: &[u8] = b"start\nalpha 1\ngamma\n";
let read = siblings::read(&[a, b, c], Grain::Super);
let differing: Vec<u64> = read.supertokens.iter().map(|s| s.tokens.differing).collect();
assert_eq!(differing, [0, 1, 1]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(s.text, s.tokens.matching, s.tokens.differing) for s in trex.axes.siblings(["a.txt", "b.txt", "c.txt"], grain="super", layer="role").supertokens]
[('start', 1, 0), ('alpha 1', 1, 1), ('beta', 0, 1)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSiblings -Path a.txt, b.txt, c.txt -Grain Super -Layer Role).Supertokens | Select-Object Offset, Text, @{n='Matching';e={$_.Tokens.Matching}}, @{n='Differing';e={$_.Tokens.Differing}}

Offset Text    Matching Differing
------ ----    -------- ---------
     0 start          1         0
     6 alpha 1        1         1
    14 beta           0         1
```
{{< /tab >}}
{{< /tabs >}}

In PowerShell `-Grain Super` fills `Supertokens`, and in Python `grain="super"` fills
`supertokens`: each supertoken's offset in the first file and its text, with its tile's
`Tokens` and `Kinds` comparisons. At `byte`, the default, and `token`, nothing is listed.

### By content

A line put into one file shifts every line after it by one, so by position the lines after it
are compared with their neighbors. `--by content` pairs each file's lines, tokens and
supertokens with the first file's instead: in order, as many as possible, two units pairing
where their text is the same apart from digits, so a number that changes does not stop a line
pairing. Each pair is a position, compared by its text, and a unit that pairs with none is a
position in its own file alone. Below, the note put into `two.conf` is a line of its own, the
three lines around it match, and the host that changes is the one line that differs.

The supertokens are paired first, and the tokens then within each run of paired supertokens and
each stretch between two, so a token never pairs across a run's edge. `--exact` pairs the tokens
over the whole streams instead, as many as any pairing in order gives; here the two give the
same counts.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ cat one.conf
start
port = 8080
host = web1
end
$ cat two.conf
start
# a note
port = 8080
host = web2
end
$ trex siblings one.conf two.conf
trex siblings: 2 files, compared position by position

             positions  in 2+ files  match  differ  match %  match from start  longest run
bytes               43           34      6      28    17.6%                 6            6
lines                5            4      1       3    25.0%                 1            1
tokens              11            8      2       6    25.0%                 1            1
token kinds         11            8      4       4    50.0%                 1            2
$ trex siblings --by content one.conf two.conf
trex siblings: 2 files, paired by content with the first file, its tokens within paired supertokens

             positions  in 2+ files  match  differ  match %  match from start  longest run
lines                5            4      3       1    75.0%                 1            1
tokens              11            8      7       1    87.5%                 1            5
supertokens          5            4      3       1    75.0%                 1            1
$ trex siblings --by content --exact one.conf two.conf
trex siblings: 2 files, paired by content with the first file, its tokens over the whole streams

             positions  in 2+ files  match  differ  match %  match from start  longest run
lines                5            4      3       1    75.0%                 1            1
tokens              11            8      7       1    87.5%                 1            5
supertokens          5            4      3       1    75.0%                 1            1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::ast::Grain;
use trex::siblings::{self, TokenPairing};

let one: &[u8] = b"start\nport = 8080\nhost = web1\nend\n";
let two: &[u8] = b"start\n# a note\nport = 8080\nhost = web2\nend\n";
let read = siblings::read_paired(&[one, two], Grain::Byte, TokenPairing::TopDown);
let lines = read.lines;
assert_eq!((lines.positions, lines.in_two_or_more, lines.matching, lines.differing), (5, 4, 3, 1));
let exact = siblings::read_paired(&[one, two], Grain::Byte, TokenPairing::Exact);
assert_eq!((exact.tokens.matching, exact.tokens.differing), (read.tokens.matching, read.tokens.differing));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> s = trex.axes.siblings(["one.conf", "two.conf"], by="content")
>>> s.pairing, s.lines.matching, s.lines.differing, s.tokens.matching, s.tokens.differing
('top-down', 3, 1, 7, 1)
>>> trex.axes.siblings(["one.conf", "two.conf"], by="content", exact=True).pairing
'exact'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $s = Measure-TrexSiblings -Path one.conf, two.conf -By Content
PS> $s.Pairing
top-down
PS> $s.Lines | Format-List Positions, InTwoOrMore, Matching, Differing

Positions   : 5
InTwoOrMore : 4
Matching    : 3
Differing   : 1
```
{{< /tab >}}
{{< /tabs >}}

`--exact` is refused without `--by content`, `exact=True` without `by="content"` raises
`ValueError`, and `-Exact` without `-By Content` is an error. By content, Python returns a
`PairedSiblingsReport` and PowerShell writes a `Trex.PairedSiblingsReport`: the files, how the
tokens were paired, `top-down` or `exact`, a comparison for the lines, the tokens
and the supertokens, and the grain. With `--grain super`, `grain="super"` or `-Grain Super` the
first file's supertokens are listed over their tiles as above, each with its tile's token
positions and line positions compared: the report's `tiles`, each a `PairedSiblingsSupertoken`
(`Trex.PairedSiblingsSupertoken` in PowerShell) with its offset, its text, and its tile's
`lines` and `tokens`.

## Declarations

The tokens are the ones the default lex makes. No declaration changes them, and the command takes
none.

## Data model

`Agreement`, a run of positions compared across a set of inputs:

| Field | Type | Meaning |
|---|---|---|
| `positions` | `u64` | The positions in the run. |
| `in_two_or_more` | `u64` | The positions in two inputs or more. |
| `matching` | `u64` | Of those, the positions where every input with the position has the same value. |
| `differing` | `u64` | Of those, the positions where the values differ. |
| `matching_from_start` | `u64` | The positions from the run's start where every input of the set has the same value. |
| `longest_run` | `u64` | The longest run of matching positions. |

`matching_share()` is `matching` over `in_two_or_more`, or none where no position is in two
inputs. `siblings::read(inputs, grain)` returns a `SiblingReading` with the set's size, the grain
and an `Agreement` for each kind of position: `bytes`, `lines`, `tokens` and `kinds`, and at
`Grain::Super` each supertoken of the first input over its tile. `Agreement` is an `AxisProfile`,
read token by token through a `SiblingField`, so the tower folds it at every rung. `Seen` is what
the set has at one position: no input yet, one value with how many inputs have it, or values
that differ with how many inputs have one.

By content, `siblings::read_paired(inputs, grain, pairing)` returns a `PairedReading` with the
set's size, the grain, the `TokenPairing` by which it paired the tokens (`TopDown`, the default, or
`Exact`) and an `Agreement` for the `lines`, the `tokens` and the `supertokens`, and at
`Grain::Super` each supertoken of the first input over its tile, with its `lines` and `tokens`.
`SiblingField::paired(units)` is the field of any units paired by content, and
`paired_within_supertokens(supers, words, ends)` gives the supertokens' field and the tokens'
paired within them.

## Algorithm

At each position, an input's value is the byte, the line without its line end, the token's bytes,
or the token's kind, with a line or a token's bytes compared by a 64-bit hash. Folding the inputs'
values at one position is a monoid in the inputs: no value joined with a value gives that value,
two equal values give the value with both counts, and two different values give values that
differ. So reading a set in two parts and joining them gives the same result as reading it whole.
Folding a run of positions is a monoid too: two runs add their counts, the count from the start
grows only across a run that matches all the way through, and each run keeps the matching
positions at its two ends, so the longest run of two runs joined is the longest in either or the
one that crosses where they meet.

By content, each other file's units are paired with the first file's by a longest common
subsequence of their keys, a 64-bit hash of each unit's text with each run of digits read as
one digit: the equal keys at the two ends first, then Myers' difference in linear space until
it has taken as many steps as Hyyrö's bit-parallel reading takes words, and from there
Hirschberg's split at the middle by two bit-parallel readings, one from each end, on two cores.
Top down, the supertokens are paired first, and the tokens of each run of paired supertokens,
and of each stretch between two runs, are paired among themselves, the pieces across the cores;
the lines are always paired over the whole files. Each other file is paired with the first on a
core of its own.

## Cost

One pass over each input for each kind of position, after the lex. Over 58 sets of real files, 55
Hadoop applications' task logs with 11 to 29 files each, 12 of this section's pages, 46 of Argo's
health check files and 141 of PostgreSQL's isolation test outputs, joining the two halves of each
set gave the same result as reading the set whole every time. One kind of position, with building
its values, the lex for tokens and kinds and that check of the halves included, took at most
4.5 ms for a Hadoop application and at most 73 ms for the 141 PostgreSQL files, which have 998,108
byte positions. Position by position, few positions match in these sets: in a Hadoop set a median
of 4.5% of the byte positions in two files or more match, 0% of the line numbers, 10% of the
tokens and 18% of the token kinds.

By content, over the same 58 sets, the tokens paired top down took 73.2 ms in all against
262.9 ms over the whole streams, and over 3 large sets 49.8 ms against 3,279 ms. Top down put
101,987 of 972,264 token positions in two files or more, 0.46% fewer than the 102,457 of the
whole streams, and its pairs matched in text slightly more often, 88.49% against 88.31%. These
are single runs on a loaded box.

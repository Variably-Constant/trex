---
title: Seam axis
linkTitle: Seam
weight: 20
---

The seam axis finds the places where a text divides into parts. It needs no separators, no list of words and no pattern.

Use it to split words or records that are written with nothing between them, or to find the words that change from line to line.
This file has the states of a lock, written without spaces:

```console
$ cat doors.txt
openclosedlockedopenclosedopenclosedlockedopenlockedclosedopenopenlockedopenclosedclosedopenlocked
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex seam doors.txt --limit 6
trex seam: 99 bytes, order 3, 21 segments (bidirectional branching entropy)
  lean over bytes: 99 units, ahead 29.3%, behind 32.3%, even 38.4%; 71 turns, persistence 1.094
  lean over tokens: 1 units, ahead 100.0%, behind 0.0%, even 0.0%; 0 turns, persistence none
  segments:
    [     0..1     ] "o"
    [     1..4     ] "pen"
    [     4..10    ] "closed"
    [    10..16    ] "locked"
    [    16..20    ] "open"
    [    20..26    ] "closed"
    ... (+15 more segments; raise --limit)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let doors = "openclosedlockedopenclosedopenclosedlockedopenlockedclosedopenopenlockedopenclosedclosedopenlocked
";
let field = trex::seam::analyze(doors.as_bytes());
let parts: Vec<&str> = field.segments().iter().map(|&(start, end)| &doors[start..end]).collect();
assert_eq!(parts.len(), 21);
assert_eq!(parts[..6], ["o", "pen", "closed", "locked", "open", "closed"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> report = trex.axes.seam(path="doors.txt")
>>> len(report.segments), [part.text for part in report.segments[:6]]
(21, ['o', 'pen', 'closed', 'locked', 'open', 'closed'])
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSeam -Path ./doors.txt).Segments | Select-Object -First 6 | Format-Table

Offset Length Text
------ ------ ----
     0      1 o
     1      3 pen
     4      6 closed
    10      6 locked
    16      4 open
    20      6 closed
```
{{< /tab >}}
{{< /tabs >}}

TREX finds the states `open`, `closed` and `locked`. Only the first one is cut in two, because the text is short.
[Choose the settings](#choose-the-settings) shows how to correct this.

| In the report | Meaning |
|---|---|
| `order 3` | TREX compares up to three characters before and after each place. |
| `21 segments` | The number of parts. The line end is the last one. |
| `[ 4..10 ] "closed"` | A part: its first position, the position after its end, and its text. |
| `lean over bytes`, `lean over tokens` | [The side that is harder to predict](#the-side-that-is-harder-to-predict). |

## How TREX finds the places

In this file, `ope` is always followed by `n`. But `pen` is followed by `c`, `l` or `o`, because a new state starts there. TREX
compares each place with all places that have the same characters before it, and measures how uncertain the next character is. It
does the same from the other side.

`--field` prints the values of each character. The second command keeps only the lines of that list:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex seam doors.txt --field --limit 6 | trex -F 'fwd='
         0 o  fwd=1.56 bwd=0.59 str=0.00
         1 p  fwd=0.00 bwd=0.00 str=1.56
         2 e  fwd=0.00 bwd=0.00 str=0.00
         3 n  fwd=1.41 bwd=0.00 str=0.00
         4 c  fwd=0.00 bwd=0.92 str=2.32
         5 l  fwd=0.00 bwd=0.00 str=0.00
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let doors = b"openclosedlockedopenclosedopenclosedlockedopenlockedclosedopenopenlockedopenclosedclosedopenlocked
";
let field = trex::seam::analyze(doors);
let rounded = |value: f32| (value * 100.0).round() / 100.0;
assert_eq!(rounded(field.fwd_at(3)), 1.41);
assert_eq!((rounded(field.bwd_at(4)), rounded(field.strength_at(4))), (0.92, 2.32));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.seam(path="doors.txt", detail=True)
>>> for frame in report.frames[:6]:
...     print(frame.text, round(frame.forward, 2), round(frame.backward, 2), round(frame.boundary, 2))
o 1.56 0.59 0.0
p 0.0 0.0 1.56
e 0.0 0.0 0.0
n 1.41 0.0 0.0
c 0.0 0.92 2.32
l 0.0 0.0 0.0
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSeam -Path ./doors.txt -Detail).Frames | Select-Object -First 6 | Format-Table Offset, Text, Forward, Backward, Boundary

Offset Text Forward Backward Boundary
------ ---- ------- -------- --------
     0 o       1.56     0.59     0.00
     1 p       0.00     0.00     1.56
     2 e       0.00     0.00     0.00
     3 n       1.41     0.00     0.00
     4 c       0.00     0.92     2.32
     5 l       0.00     0.00     0.00
```
{{< /tab >}}
{{< /tabs >}}

| Value | Meaning |
|---|---|
| `fwd` | How uncertain the next character is. 0 means that it is always the same. |
| `bwd` | How uncertain the character before it is. |
| `str` | The strength of a cut before this character: `fwd` of the character before it, plus its own `bwd`. |

The values are in bits: 1 means two characters with the same frequency, and 2 means four. After `n` the value is 1.41, and before
`c` it is 0.92. The strength of a cut between them is 2.32, because TREX adds the values before it rounds them.

TREX cuts where the strength is higher than at the places beside it, and above a limit. In a text with spaces, it also cuts at the
start of each token, so each word and each space is a part.

## Choose the settings

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex seam doors.txt --cut-threshold 0.2 --limit 5 | trex -F '"'
    [     0..1     ] "o"
    [     1..4     ] "pen"
    [     4..10    ] "closed"
    [    10..14    ] "lock"
    [    14..16    ] "ed"
$ trex seam doors.txt --cut-threshold 2 --limit 5 | trex -F '"'
    [     0..4     ] "open"
    [     4..10    ] "closed"
    [    10..20    ] "lockedopen"
    [    20..30    ] "closedopen"
    [    30..36    ] "closed"
$ trex seam doors.txt --passes 2 --limit 5 | trex -F '"'
    [     0..4     ] "open"
    [     4..10    ] "closed"
    [    10..16    ] "locked"
    [    16..20    ] "open"
    [    20..26    ] "closed"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::seam::{SeamConfig, analyze_with};

let doors = "openclosedlockedopenclosedopenclosedlockedopenlockedclosedopenopenlockedopenclosedclosedopenlocked
";
let first_five = |config: SeamConfig| -> Vec<&str> {
    let field = analyze_with(doors.as_bytes(), &config);
    field.segments().iter().take(5).map(|&(start, end)| &doors[start..end]).collect()
};
let low = first_five(SeamConfig { cut_threshold: 0.2, ..SeamConfig::default() });
assert_eq!(low, ["o", "pen", "closed", "lock", "ed"]);
let high = first_five(SeamConfig { cut_threshold: 2.0, ..SeamConfig::default() });
assert_eq!(high, ["open", "closed", "lockedopen", "closedopen", "closed"]);
let twice = first_five(SeamConfig { passes: 2, ..SeamConfig::default() });
assert_eq!(twice, ["open", "closed", "locked", "open", "closed"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for settings in ({"cut_threshold": 0.2}, {"cut_threshold": 2}, {"passes": 2}):
...     report = trex.axes.seam(path="doors.txt", **settings)
...     print(settings, [part.text for part in report.segments[:5]])
{'cut_threshold': 0.2} ['o', 'pen', 'closed', 'lock', 'ed']
{'cut_threshold': 2} ['open', 'closed', 'lockedopen', 'closedopen', 'closed']
{'passes': 2} ['open', 'closed', 'locked', 'open', 'closed']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSeam -Path ./doors.txt -CutThreshold 0.2).Segments.Text[0..4] -join ' '
o pen closed lock ed

PS> (Measure-TrexSeam -Path ./doors.txt -CutThreshold 2).Segments.Text[0..4] -join ' '
open closed lockedopen closedopen closed

PS> (Measure-TrexSeam -Path ./doors.txt -Passes 2).Segments.Text[0..4] -join ' '
open closed locked open closed
```
{{< /tab >}}
{{< /tabs >}}

A low limit cuts `locked` into two parts, and a high limit joins `locked` and `open`. With a second pass, all states are right.

| Setting | Default | How to choose it |
|---|---|---|
| `--cut-threshold K` | 0.6 | The smallest strength of a cut, in standard deviations above the average. Raise it if words are cut into pieces. Lower it if words are joined. |
| `--passes N` | 1 | In a second pass, parts that occur several times get stronger edges. Use 2 for a short text. |
| `--order K` | 3 | The number of characters to compare, up to 8. A larger number needs a longer text. |

### Test the settings

`--recover` removes the spaces from a text, splits it again, and compares the result with the real words. So you can test the
settings on a text that is like yours. `moby.txt` is the novel Moby-Dick, and `--max-bytes` uses only its first part:

```console
$ trex seam --recover moby.txt --max-bytes 16384
trex seam --recover: 16383 bytes, 3169 true boundaries, order 3, passes 1
  seam (no dictionary):   P=0.543 R=0.755 F1=0.632  (4405 cuts, 2393 hit)
$ trex seam --recover moby.txt --max-bytes 16384 --order 5
trex seam --recover: 16383 bytes, 3169 true boundaries, order 5, passes 1
  seam (no dictionary):   P=0.506 R=0.630 F1=0.561  (3949 cuts, 1997 hit)
```

| In the result | Meaning |
|---|---|
| `P` | The share of the cuts that are between two words. A cut one character beside the right place counts too. |
| `R` | The share of the places between two words that have a cut. |
| `F1` | One value for `P` and `R` together. Use the settings with the highest one. |

This novel has many different words, and most are rare, so only about half of the cuts are right. The three states of the lock are
repeated many times, so the result there is much better.

## Short texts in English

In a short text without repeated words, TREX has nothing to compare. `--english` compares it with the letters of a small English
text that is part of TREX:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex seam --english --text 'theshopisopentoday' | trex -F '"'
    [     0..3     ] "the"
    [     3..7     ] "shop"
    [     7..9     ] "is"
    [     9..15    ] "opento"
    [    15..18    ] "day"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::seam::{SeamConfig, analyze_with_model, english_model};

let text = "theshopisopentoday";
let field = analyze_with_model(text.as_bytes(), &english_model(), &SeamConfig::default());
let words: Vec<&str> = field.segments().iter().map(|&(start, end)| &text[start..end]).collect();
assert_eq!(words, ["the", "shop", "is", "opento", "day"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [part.text for part in trex.axes.seam("theshopisopentoday", english=True).segments]
['the', 'shop', 'is', 'opento', 'day']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSeam 'theshopisopentoday' -English).Segments.Text -join ' '
the shop is opento day
```
{{< /tab >}}
{{< /tabs >}}

The result needs a check, because some cuts can be wrong, as in `opento` and `day`. If you know which words can occur, use
[a list of words](../../../how-to/grammars-words-and-compression/split-run-together-words/).

## Conditions in a pattern

`@seam` matches at a place where a new part starts. Two more forms compare characters or whole supertokens. A supertoken is a
group of tokens that TREX reads as one unit, such as a call or a line of a log. These conditions need `trex scan`, because they
compare each place with the whole file.

In the first of these files, the name of the service changes from line to line. In the second file, one line has a different form:

```console
$ cat services.log
service api started
service web started
service api started
service db crashed
service web started
service api started
service mail started
$ cat status.log
08:14 web-01 ok 120
08:15 web-02 ok 98
08:16 web-01 ok 110
08:17 web-02 failed: disk "sda1" full
08:18 web-01 ok 115
08:19 web-02 ok 101
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@seam:byte>1.5 \W' services.log -H
services.log:1:9: "api"
services.log:2:9: "web"
services.log:3:9: "api"
services.log:4:9: "db"
services.log:5:9: "web"
services.log:6:9: "api"
services.log:7:9: "mail"
services.log:7:14: "started"
$ trex scan '@seam>2 \W' status.log -H
status.log:4:22: "disk"
status.log:4:34: "full"
$ trex scan '@seam:super .' status.log -H
status.log:4:1: "08:17"
status.log:5:1: "08:18"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let services = "service api started
service web started
service api started
service db crashed
service web started
service api started
service mail started
";
let status = r#"08:14 web-01 ok 120
08:15 web-02 ok 98
08:16 web-01 ok 110
08:17 web-02 failed: disk "sda1" full
08:18 web-01 ok 115
08:19 web-02 ok 101
"#;
let found = |pattern: &str, text: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, text.as_bytes()).iter().map(|span| text[span.range()].to_string()).collect()
};
assert_eq!(found(r"@seam:byte>1.5 \W", services)[..5], ["api", "web", "api", "db", "web"]);
assert_eq!(found(r"@seam>2 \W", status), ["disk", "full"]);
assert_eq!(found("@seam:super .", status), ["08:17", "08:18"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> services, status = trex.read("services.log"), trex.read("status.log")
>>> [m.text for m in trex.Pattern(r"@seam:byte>1.5 \W").scan(services)]
['api', 'web', 'api', 'db', 'web', 'api', 'mail', 'started']
>>> [m.text for m in trex.Pattern(r"@seam>2 \W").scan(status)]
['disk', 'full']
>>> [m.text for m in trex.Pattern("@seam:super .").scan(status)]
['08:17', '08:18']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Select-TrexMatch '@seam:byte>1.5 \W' -Path ./services.log -Raw) -join ' '
api web api db web api mail started

PS> (Select-TrexMatch '@seam>2 \W' -Path ./status.log -Raw) -join ' '
disk full

PS> (Select-TrexMatch '@seam:super .' -Path ./status.log -Raw) -join ' '
08:17 08:18
```
{{< /tab >}}
{{< /tabs >}}

| Condition | What it compares | In the example |
|---|---|---|
| `@seam:byte` | The characters. | Finds the service names, and the word after the only `mail`. |
| `@seam` | The kinds of the tokens, such as word, number and sign. | Finds words in the line that is different. |
| `@seam:super` | The kinds of the supertokens. | Finds the start of that line, and of the line after it. |

The number after `>` or `>=` counts standard deviations above the average. `@seam:byte` without a number is `@seam:byte>=1`. The
other two match every change if they have no number. Raise the number by 0.5 until only the places that you look for are left.

## Measure each line

`--grain super --layer line` gives the values of each line. The line that is different has the strongest cut:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex seam status.log --grain super --layer line --limit 6 | trex -F '@'
    @     0  08:14 web-01 o n=6    fwd=0.73 bwd=0.35 cuts=6   strongest=2.84
    @    20  08:15 web-02 o n=6    fwd=0.33 bwd=0.17 cuts=6   strongest=2.47
    @    39  08:16 web-01 o n=6    fwd=0.42 bwd=0.00 cuts=6   strongest=2.47
    @    59  08:17 web-02 f n=9    fwd=0.69 bwd=0.35 cuts=9   strongest=4.05
    @    97  08:18 web-01 o n=6    fwd=0.42 bwd=0.00 cuts=6   strongest=2.47
    @   117  08:19 web-02 o n=6    fwd=0.42 bwd=0.17 cuts=6   strongest=2.47
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::profile::{AxisCtx, SeamProfile, fold_tiles};
use trex::supertoken::{TextLayer, text_units};

let text = br#"08:14 web-01 ok 120
08:15 web-02 ok 98
08:16 web-01 ok 110
08:17 web-02 failed: disk "sda1" full
08:18 web-01 ok 115
08:19 web-02 ok 101
"#;
let tokens = trex::lexer::lex(text);
let lines = text_units(&tokens, text, TextLayer::Lines);
let field = trex::seam::analyze(text);
let measured = AxisCtx { seam: Some(&field), ..AxisCtx::new(text) };
let units: Vec<SeamProfile> = fold_tiles(&lines, &tokens, text.len(), &measured);
let strongest: Vec<f32> = units.iter().map(|unit| (unit.strength_max * 100.0).round() / 100.0).collect();
assert_eq!(strongest, [2.84, 2.47, 2.47, 4.05, 2.47, 2.47]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.axes.seam(path="status.log", grain="super", layer="line").supertokens:
...     print(line.tokens, line.cuts, round(line.strongest, 2), line.text)
6 6 2.84 08:14 web-01 ok 120
6 6 2.47 08:15 web-02 ok 98
6 6 2.47 08:16 web-01 ok 110
9 9 4.05 08:17 web-02 failed: disk "sda1" full
6 6 2.47 08:18 web-01 ok 115
6 6 2.47 08:19 web-02 ok 101
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSeam -Path ./status.log -Grain Super -Layer Line).Supertokens | Format-Table Tokens, Cuts, Strongest, Text

Tokens Cuts Strongest Text
------ ---- --------- ----
     6    6      2.84 08:14 web-01 ok 120
     6    6      2.47 08:15 web-02 ok 98
     6    6      2.47 08:16 web-01 ok 110
     9    9      4.05 08:17 web-02 failed: disk "sda1" full
     6    6      2.47 08:18 web-01 ok 115
     6    6      2.47 08:19 web-02 ok 101
```
{{< /tab >}}
{{< /tabs >}}

`n` is the number of tokens, `fwd` and `bwd` are averages, and `strongest` is the strongest cut in the line.
[The units of `--grain super`](../../cli/axis-commands/#the-units-of---grain-super) lists the other units.

## Use the parts as records

`--record seam` makes each part a [record](../../records/record-units/). This example counts the records with `locked`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --any -e '(?bytes:locked)' --record seam doors.txt --count
5
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;

let doors = b"openclosedlockedopenclosedopenclosedlockedopenlockedclosedopenopenlockedopenclosedclosedopenlocked
";
let records = RecordUnit::Seam.records(doors).expect("records");
assert_eq!(records.iter().filter(|&&(start, end)| &doors[start..end] == b"locked").count(), 5);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> len(trex.query("(?bytes:locked)", path="doors.txt", record="seam"))
5
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Find-TrexRecord '(?bytes:locked)' -Path ./doors.txt -Record seam).Count
5
```
{{< /tab >}}
{{< /tabs >}}

## The side that is harder to predict

The report also compares both values of each character and of each token. This is the first line about them for `doors.txt`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex seam doors.txt | trex -F 'lean over bytes'
  lean over bytes: 99 units, ahead 29.3%, behind 32.3%, even 38.4%; 71 turns, persistence 1.094
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::profile::LeanProfile;

let doors = b"openclosedlockedopenclosedopenclosedlockedopenlockedclosedopenopenlockedopenclosedclosedopenlocked
";
let lean = LeanProfile::of_field(&trex::seam::analyze(doors), 0, doors.len());
assert_eq!((lean.ahead, lean.behind, lean.even, lean.turns), (29, 32, 38, 71));
assert!(lean.persistence().is_some_and(|value| (value - 1.094).abs() < 0.001));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> lean = trex.axes.seam(path="doors.txt", lean=True).lean.bytes
>>> lean.ahead, lean.behind, lean.even, lean.turns, round(lean.persistence, 3)
(29, 32, 38, 71, 1.094)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSeam -Path ./doors.txt -Lean).Lean.Bytes | Format-List Ahead, Behind, Even, Turns, Persistence

Ahead       : 29
Behind      : 32
Even        : 38
Turns       : 71
Persistence : 1.09376532498397
```
{{< /tab >}}
{{< /tabs >}}

| In the report | Meaning |
|---|---|
| `ahead` | The next character is harder to predict than the one before. |
| `behind` | The character before is harder to predict. |
| `even` | Both are equal. |
| `turns` | The number of neighbors with a different result. |
| `persistence` | The turns, divided by the number to expect by chance. Below 1, the same result lasts for several characters. |

## Options

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--field` | `detail=True` | `-Detail` | Adds the values of each character. |
| `--cut-threshold K` | `cut_threshold=` | `-CutThreshold` | The smallest strength of a cut. |
| `--passes N` | `passes=` | `-Passes` | The number of passes. |
| `--order K` | `order=` | `-Order` | The number of characters to compare. |
| `--english` | `english=True` | `-English` | Compares with a small English text. |
| Always printed | `lean=True` | `-Lean` | Adds the side that is harder to predict. |
| `--segment` | Always returned | Always returned | Prints the parts. The command does this without the option too. |
| `--recover [FILE]` | Not available | Not available | Tests the settings. Without a file, TREX makes a text of 400 words. |
| `--max-bytes N` | Not available | Not available | The part of the file for `--recover`. The default is 131,072 bytes. |
| `--words N`, `--seed N` | Not available | Not available | The number and the choice of words for the text that TREX makes. |
| `--compare-bpe` | Not available | Not available | Compares `--recover` with a [subword tokenizer](../../tools/subword-tokenizers/). It is slow for a long file. |
| `--grain-separation` | Not available | Not available | Tests the method on machine instructions that TREX makes. |

[Axis commands](../../cli/axis-commands/) has the options that most axes have.

## Fields of the report

The names in PowerShell are the same in Pascal case, such as `Segments`:

| Field | Contents |
|---|---|
| `length`, `order` | The length of the text, and the number of characters to compare. |
| `segments` | One item for each part: `offset`, `length` and `text`. |
| `frames` | One item for each character: `offset`, `text`, `forward`, `backward` and `boundary`. |
| `lean` | `bytes` and `tokens`, each with `units`, `ahead`, `behind`, `even`, `turns` and `persistence`. |
| `supertokens` | One item for each unit: `offset`, `text`, `tokens`, `forward`, `backward`, `cuts` and `strongest`. |

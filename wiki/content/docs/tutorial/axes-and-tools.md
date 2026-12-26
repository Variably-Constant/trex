---
title: Axes and tools
linkTitle: Axes and tools
weight: 40
---

The first three chapters describe the text to find. Sometimes you cannot describe it, because you only have a question: is there a
pause in this log, or which number is too large? For such questions, TREX measures properties of a text. Each property is an *axis*.

Each axis has a command, such as `trex clock`. Many axes are also conditions in a pattern, such as `@novel`. This chapter shows one
example for each axis. Read the ones that fit your data:

| Question | Axis |
|---|---|
| Which value is too large? | [Magnitude](#magnitude), [Context](#context) |
| When do the values rise or fall? | [Flow](#flow) |
| Is there a pause in the log? | [Clock](#clock) |
| What is new, or occurs only once? | [Echo](#echo) |
| Which line is repeated, or what is copied? | [Units](#units), [Redundancy](#redundancy) |
| Is this the same value with another spelling? | [Orbit](#orbit) |
| Where do two files differ? | [Siblings](#siblings) |
| How is an unknown file structured? | [Memory](#memory), [Shape](#shape), [Seam](#seam) |
| Where does another kind of text start? | [Spectral](#spectral), [Observation](#observation) |
| What does not fit the text around it? | [Gravity](#gravity) |
| How are the parts of this code connected or nested? | [Relation](#relation), [Stress](#stress) |

## Numbers and times

### Magnitude

The magnitude of a number is its power of ten. 1000 has the magnitude 3, and 5000000000 has 9.7. One setting here is far above the
others:

```console
$ cat settings.ini
retries = 3
timeout = 30
max_size = 5000000000
workers = 8
```

`\M{>6}` is a number with a magnitude above 6, which is more than one million:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\M{>6}' settings.ini
max_size = 5000000000
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let settings = "retries = 3
timeout = 30
max_size = 5000000000
workers = 8
";
let large = trex::parse(r"\M{>6}").expect("a valid pattern");
let lines: Vec<&str> = settings.lines().filter(|line| trex::is_match(&large, line.as_bytes())).collect();
assert_eq!(lines, ["max_size = 5000000000"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> settings = open("settings.ini").read()
>>> [line.text for line in trex.Pattern(r"\M{>6}").grep(settings)]
['max_size = 5000000000']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./settings.ini | Where-Object { Test-TrexMatch '\M{>6}' $_ }
max_size = 5000000000
```
{{< /tab >}}
{{< /tabs >}}

[Magnitude](../../reference/axes/magnitude/) also finds jumps between two numbers.

### Context

A fixed limit such as `>6` works only if you can choose the number. Otherwise, compare each value with the earlier values that have
the same name:

```console
$ cat import.log
09:00 read rows=1200
09:01 read rows=1180
09:02 read disk=sda
09:03 read rows=95000
09:04 read rows=1210
09:05 read disk=sdb
09:06 read rows=1190
09:07 read rows=1230
```

`\N{>+1:name}` is a number at least ten times as large as the average of the earlier ones after the same `name`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W:name "=" \N{>+1:name}' import.log -H
import.log:4:12: "rows=95000"  captures: name="rows"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "09:00 read rows=1200
09:01 read rows=1180
09:02 read disk=sda
09:03 read rows=95000
09:04 read rows=1210
";
let unusual = trex::parse(r#"\W:name "=" \N{>+1:name}"#).expect("a valid pattern");
let found = trex::scan(&unusual, log.as_bytes());
assert_eq!(&log[found[0].range()], "rows=95000");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> log = open("import.log").read()
>>> [(m.line, m.text) for m in trex.Pattern(r'\W:name "=" \N{>+1:name}').scan(log)]
[(4, 'rows=95000')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\W:name "=" \N{>+1:name}' -Path ./import.log | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         4 rows=95000
```
{{< /tab >}}
{{< /tabs >}}

The earlier values of `rows` are 1200 and 1180, so 95000 is unusual. [Context](../../reference/axes/context/) shows other
comparisons, for example with the same column of the earlier lines.

### Flow

This file has the number of visitors for each hour. When did the number start to fall?

```console
$ cat visitors.txt
4 9 22 61 130 310 140 52 20 8
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex flow --reversals --window 1 visitors.txt
trex flow (signal magnitude): 30 bytes, 10 tokens, 1 reversal(s)
  peak momentum: 5 (rising)
  reversals (1):
    @    18  140 52 20 8
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::flow::{FlowConfig, Signal, analyze_with};

let visitors = b"4 9 22 61 130 310 140 52 20 8";
let tokens = trex::tokutil::lex_sig(visitors);
let flow = analyze_with(&tokens, visitors, Signal::Magnitude, &FlowConfig { window: 1, ..FlowConfig::default() });
let turn = flow.reversals[0];
assert_eq!(&visitors[turn..turn + 3], b"140");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(turn.text, turn.direction) for turn in trex.axes.flow(path="visitors.txt", window=1).reversals]
[('140', 'falling')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexFlow -Path ./visitors.txt -Window 1).Reversals | Format-Table Offset, Text, Direction

Offset Text Direction
------ ---- ---------
    18 140    Falling
```
{{< /tab >}}
{{< /tabs >}}

A reversal is a place where the direction changes. The values fall from `140` on. See [Flow](../../reference/axes/flow/).

### Clock

The clock axis compares each time with the one before. How long was the longest pause in the log of the shop?

```console
$ cat shop.log
2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex clock shop.log
trex clock: 367 bytes, dated timestamps: 6, timestamps with no date: 0
  from each timestamp to the next: forward 5, same time 0, back 0
  steps forward: average 36200.000 ms, variation 0.746, longest 81000.000 ms, ending at line 3
  earliest to latest timestamp: 181.000 s, 0.033 timestamps a second
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
";
let times = trex::event_time::EventTimes::read(log, trex::typed::Clock::current()).expect("the times of the log");
let nanoseconds = times.whole().longest_gap.0;
assert_eq!(nanoseconds, 81_000_000_000);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> times = trex.axes.clock(path="shop.log").whole
>>> times.longest_gap_ms, times.longest_gap_line
(81000.0, 3)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexClock -Path ./shop.log).Whole | Format-List LongestGapMs, LongestGapLine

LongestGapMs   : 81000
LongestGapLine : 3
```
{{< /tab >}}
{{< /tabs >}}

The pause of 81 seconds ends at line 3. See [Clock](../../reference/axes/clock/).

## Repeated and changed text

### Echo

`@echo=1` finds words that occur only once in the file. In a log, they are often the interesting ones:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@echo=1 \W' shop.log -H
shop.log:4:21: "WARN"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
";
let once = trex::parse(r"@echo=1 \W").expect("a valid pattern");
let found: Vec<&str> = trex::scan(&once, log.as_bytes()).iter().map(|found| &log[found.range()]).collect();
assert_eq!(found, ["WARN"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> log = open("shop.log").read()
>>> [(m.line, m.text) for m in trex.Pattern(r"@echo=1 \W").scan(log)]
[(4, 'WARN')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@echo=1 \W' -Path ./shop.log | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         4 WARN
```
{{< /tab >}}
{{< /tabs >}}

All other words of the log occur in two lines or more. `@novel` finds the first place of each word; an example is at the end of this
chapter. See [Echo](../../reference/axes/echo/).

### Units

The units axis compares whole lines, sentences or paragraphs. Is one of these steps written twice?

```console
$ cat steps.txt
Stop the server.
Copy the files.
Start the server.
Stop the server.
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex units steps.txt --layer line
trex units (line layer, keyed by text): 68 bytes, 4 units, 1 after one of their key, 3 after one of their shape
  each unit (index, offset and text; the nearest earlier unit of its key and how many earlier units have it; the same of its shape; the seam before it; the bound after it):
    #0     @     0  Stop the serve  echo     -   0  shape     -   0  seam      -  bound   0.00
    #1     @    17  Copy the files  echo     -   0  shape     0   1  seam   1.00  bound   0.00
    #2     @    33  Start the serv  echo     -   0  shape     1   2  seam   0.92  bound   0.00
    #3     @    51  Stop the serve  echo     0   1  shape     2   3  seam   1.00  bound      -
```

The number after `echo` is the earlier line with the same text. The first line is `#0`.
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::supertoken::{TextLayer, UnitKey, text_units, unit_echoes};

let steps = b"Stop the server.
Copy the files.
Start the server.
Stop the server.
";
let tokens = trex::lexer::lex(steps);
let lines = text_units(&tokens, steps, TextLayer::Lines);
let repeats = unit_echoes(&lines, &tokens, steps, UnitKey::Text).expect("enough memory");
assert_eq!(repeats[3].nearest, Some(0));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> lines = trex.axes.units(path="steps.txt", layer="line").units
>>> [(line.index, line.text, line.echo) for line in lines if line.echo is not None]
[(3, 'Stop the server.', 0)]
```

`echo` is the index of the earlier line with the same text.
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexUnits -Path ./steps.txt -Layer Line).Units | Format-Table Index, Echo, Text

Index Echo Text
----- ---- ----
    0      Stop the server.
    1      Copy the files.
    2      Start the server.
    3 0    Stop the server.
```

`Echo` is the index of the earlier line with the same text.
{{< /tab >}}
{{< /tabs >}}

See [Units](../../reference/axes/units/).

### Redundancy

How much of a file is a copy of earlier text? The lines of a log have much in common:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redundancy shop.log
trex redundancy: 367 bytes
  copied: 251 bytes (68.4%)
    copies: 16, phrases: 132, literal bytes: 116
    distance: 6.6 bits a copy on average
    longest earlier copy: 34 bytes at byte 284, from byte 104
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
";
let copies = trex::redundancy::copies(log).expect("fewer than 4 GiB");
let whole = copies.profile(0, log.len());
assert_eq!((whole.bytes, whole.copied), (367, 251));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.redundancy(path="shop.log")
>>> report.bytes, report.copied
(367, 251)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Measure-TrexRedundancy -Path ./shop.log | Format-List Bytes, Copied, Longest

Bytes   : 367
Copied  : 251
Longest : 34
```
{{< /tab >}}
{{< /tabs >}}

Of 367 bytes, 251 are copies, because the lines have the same date and mostly the same words. A file with many copies becomes much
smaller when you compress it. See [Redundancy](../../reference/axes/redundancy/).

### Orbit

People write one value in different ways:

```console
$ cat cities.csv
city,orders
Zurich,12
Bern,4
Zürich,9
ZURICH,1
```

`(?orbit:fold ...)` ignores case and accents inside its brackets:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '(?orbit:fold "zurich")' cities.csv
Zurich,12
Zürich,9
ZURICH,1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let cities = "Zurich,12
Bern,4
Zürich,9
ZURICH,1
";
let zurich = trex::parse(r#"(?orbit:fold "zurich")"#).expect("a valid pattern");
let lines: Vec<&str> = cities.lines().filter(|line| trex::is_match(&zurich, line.as_bytes())).collect();
assert_eq!(lines, ["Zurich,12", "Zürich,9", "ZURICH,1"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> cities = open("cities.csv", encoding="utf-8").read()
>>> [line.text for line in trex.Pattern('(?orbit:fold "zurich")').grep(cities)]
['Zurich,12', 'Zürich,9', 'ZURICH,1']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./cities.csv | Where-Object { Test-TrexMatch '(?orbit:fold "zurich")' $_ }
Zurich,12
Zürich,9
ZURICH,1
```
{{< /tab >}}
{{< /tabs >}}

[Orbit](../../reference/axes/orbit/) lists the other rules, for example for URLs and version numbers.

### Siblings

Two servers should have the same settings, except for their names:

```console
$ cat web1.conf
host = web1
port = 8080
timeout = 30
$ cat web2.conf
host = web2
port = 8080
timeout = 60
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex siblings web1.conf web2.conf
trex siblings: 2 files, compared position by position

             positions  in 2+ files  match  differ  match %  match from start  longest run
bytes               37           37     35       2    94.6%                10           23
lines                3            3      1       2    33.3%                 0            1
tokens               9            9      7       2    77.8%                 2            5
token kinds          9            9      9       0   100.0%                 9            9
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let web1 = b"host = web1\nport = 8080\ntimeout = 30\n";
let web2 = b"host = web2\nport = 8080\ntimeout = 60\n";
let report = trex::siblings::read(&[&web1[..], &web2[..]], trex::ast::Grain::Byte);
assert_eq!((report.lines.matching, report.lines.differing), (1, 2));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.siblings(["web1.conf", "web2.conf"])
>>> report.lines.matching, report.lines.differing
(1, 2)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSiblings -Path ./web1.conf, ./web2.conf).Lines | Format-List Matching, Differing

Matching  : 1
Differing : 2
```
{{< /tab >}}
{{< /tabs >}}

Two lines differ, and not only one: the servers also have different timeouts. [Siblings](../../reference/axes/siblings/) shows how to
print these lines.

### Memory

The memory axis measures how well one place of a file predicts another one. In a file with records of the same length, the
prediction is best at the distance of one record:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex memory shop.log | trex -A 5 'tokens:'
  tokens:
    I(d), the bits a token tells of the token d places on:
      d =          1  1.829638
      d =          2  1.875100
      d =          4  2.123373
      d =          8  2.495808
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.0.12
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.0.12
";
let tokens = trex::dependence::read(log, &trex::lexer::lex(log)).tokens;
let best = tokens.information.iter().max_by(|a, b| a.1.total_cmp(&b.1)).expect("a distance");
assert_eq!(best.0, 8);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> tokens = trex.axes.memory(path="shop.log").tokens
>>> [(value.distance, round(value.bits, 2)) for value in tokens.information]
[(1, 1.83), (2, 1.88), (4, 2.12), (8, 2.5)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexMemory -Path ./shop.log).Tokens.Information | Format-Table Distance, Bits

Distance Bits
-------- ----
       1 1.83
       2 1.88
       4 2.12
       8 2.50
```
{{< /tab >}}
{{< /tabs >}}

The value is highest for a distance of 8 tokens, because each line has 8 tokens. In the same way, you can find the length of the
records in an unknown file. See [Memory](../../reference/axes/memory/).

## The parts of a text

### Shape

The shape axis compares the kinds of the tokens. It shows whether the lines of a file have the same form:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex shape shop.log
trex shape: 367 bytes, 48 tokens, 1 template region(s), 3 change-point(s)
  dominant shape-period: 8 tokens  (strength 1.00)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
";
let shape = trex::shape::analyze_bytes(log);
let strongest = shape.frames.iter().max_by(|a, b| a.period_strength.total_cmp(&b.period_strength)).expect("a token");
assert_eq!(strongest.period, 8);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.shape(path="shop.log")
>>> report.dominant_period, round(report.dominant_strength, 2)
(8, 1.0)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Measure-TrexShape -Path ./shop.log | Format-List DominantPeriod, DominantStrength

DominantPeriod   : 8
DominantStrength : 1
```
{{< /tab >}}
{{< /tabs >}}

The same kinds of tokens repeat after 8 tokens. The strength 1.00 means that all lines have this form. See
[Shape](../../reference/axes/shape/).

### Spectral

This mail contains a line of code:

```console
$ cat mail.txt
Hello Ben, the nightly report lists every host that answered and the time that
each one needed. The server stops at the end of this loop:
for(i=1;i<n;i++){a[i]=(b[j]*c[k]+d[i-1])>>2;if(a[i]>m){m=a[i];k=i;}}
Please look at it before the next report starts, so that the morning shift has
fresh numbers. Thank you and have a good day.
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex spectral mail.txt --classify
trex spectral (region classification: shape x spectral): 332 bytes, 3 regions
    [       0..144     ] prose      Hello Ben, the nightly repor
    [     144..212     ] code       1;i<n;i++){a[i]=(b[j]*c[k]+d
    [     212..332     ] prose      e look at it before the next
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::spectral::{Texture, analyze, regions};

let mail = b"Hello Ben, the nightly report lists every host that answered and the time that
each one needed. The server stops at the end of this loop:
for(i=1;i<n;i++){a[i]=(b[j]*c[k]+d[i-1])>>2;if(a[i]>m){m=a[i];k=i;}}
Please look at it before the next report starts, so that the morning shift has
fresh numbers. Thank you and have a good day.
";
let kinds: Vec<Texture> = regions(&analyze(mail)).iter().map(|part| part.2).collect();
assert_eq!(kinds, [Texture::Prose, Texture::Code, Texture::Prose]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(part.texture, part.offset, part.length) for part in trex.axes.spectral(path="mail.txt").timeline]
[('prose', 0, 144), ('code', 144, 68), ('prose', 212, 120)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSpectral -Path ./mail.txt).Timeline | Format-Table Offset, Length, Texture

Offset Length Texture
------ ------ -------
     0    144   Prose
   144     68    Code
   212    120   Prose
```
{{< /tab >}}
{{< /tabs >}}

TREX finds the code from the characters alone. See [Spectral](../../reference/axes/spectral/).

### Seam

The seam axis divides a text that has no spaces. `--english` helps with English words:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex seam --english --text 'thebirdsflyoverthehouses'
trex seam: 24 bytes, order 3, 6 segments (bidirectional branching entropy)
  lean over bytes: 24 units, ahead 29.2%, behind 70.8%, even 0.0%; 12 turns, persistence 1.263
  lean over tokens: 1 units, ahead 0.0%, behind 100.0%, even 0.0%; 0 turns, persistence none
  segments:
    [     0..3     ] "the"
    [     3..8     ] "birds"
    [     8..11    ] "fly"
    [    11..15    ] "over"
    [    15..18    ] "the"
    [    18..24    ] "houses"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::seam::{SeamConfig, analyze_with_model, english_model};

let text = "thebirdsflyoverthehouses";
let seams = analyze_with_model(text.as_bytes(), &english_model(), &SeamConfig::default());
let words: Vec<&str> = seams.segments().iter().map(|&(start, end)| &text[start..end]).collect();
assert_eq!(words, ["the", "birds", "fly", "over", "the", "houses"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [part.text for part in trex.axes.seam("thebirdsflyoverthehouses", english=True).segments]
['the', 'birds', 'fly', 'over', 'the', 'houses']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSeam 'thebirdsflyoverthehouses' -English).Segments.Text -join ' '
the birds fly over the houses
```
{{< /tab >}}
{{< /tabs >}}

For other texts, TREX compares the repeated parts of the text itself. See [Seam](../../reference/axes/seam/).

### Observation

The observation axis compares the text before each place with the text after it. `@ambiguous:token` finds the places where the two
sides differ most, for example the end of a table:

```console
$ cat export.txt
id,host,bytes
1,alpha,1024
2,beta,2048
The export finished without errors.
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@ambiguous:token .' export.txt -H
export.txt:3:8: "2048"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let export = "id,host,bytes
1,alpha,1024
2,beta,2048
The export finished without errors.
";
let end = trex::parse("@ambiguous:token .").expect("a valid pattern");
let found = trex::scan(&end, export.as_bytes());
assert_eq!(&export[found[0].range()], "2048");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> export = open("export.txt").read()
>>> [(m.line, m.text) for m in trex.Pattern("@ambiguous:token .").scan(export)]
[(3, '2048')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@ambiguous:token .' -Path ./export.txt | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         3 2048
```
{{< /tab >}}
{{< /tabs >}}

`2048` is the last value of the table, and a sentence follows it. See [Observation](../../reference/axes/observation/).

### Gravity

The gravity axis measures how well a token fits the tokens before it. `@strain>0b` finds the tokens that do not fit. Here is the log
of the import again:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@strain>0b .' import.log -H
import.log:3:17: "sda"
import.log:6:17: "sdb"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "09:00 read rows=1200
09:01 read rows=1180
09:02 read disk=sda
09:03 read rows=95000
09:04 read rows=1210
09:05 read disk=sdb
09:06 read rows=1190
09:07 read rows=1230
";
let unusual = trex::parse("@strain>0b .").expect("a valid pattern");
let found: Vec<&str> = trex::scan(&unusual, log.as_bytes()).iter().map(|found| &log[found.range()]).collect();
assert_eq!(found, ["sda", "sdb"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> log = open("import.log").read()
>>> [(m.line, m.text) for m in trex.Pattern("@strain>0b .").scan(log)]
[(3, 'sda'), (6, 'sdb')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@strain>0b .' -Path ./import.log | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         3 sda
         6 sdb
```
{{< /tab >}}
{{< /tabs >}}

In the other lines, a number follows the `=`, so the two words `sda` and `sdb` are unusual there. You did not describe the usual lines:
TREX compares each token with the rest of the file. See [Gravity](../../reference/axes/gravity/).

### Relation

These two blocks of Smalltalk code return the name of a person. Only their variables have different names, `each` and `person`.
`--canonical` replaces the variables, so that you can compare the blocks:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex relation --canonical --text '[ :each | each name ]' | trex -A 1 'canonical'
  canonical form (alpha-equivalence):
    [ : # | ^0 name ]
$ trex relation --canonical --text '[ :person | person name ]' | trex -A 1 'canonical'
  canonical form (alpha-equivalence):
    [ : # | ^0 name ]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::gauge::canonicalize_bytes;

let first = canonicalize_bytes(b"[ :each | each name ]");
let second = canonicalize_bytes(b"[ :person | person name ]");
assert_eq!(first, "[ : # | ^0 name ]");
assert_eq!(first, second);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.axes.relation("[ :each | each name ]", canonical=True).canonical
'[ : # | ^0 name ]'
>>> trex.axes.relation("[ :person | person name ]", canonical=True).canonical
'[ : # | ^0 name ]'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexRelation '[ :each | each name ]' -Canonical).Canonical

[ : # | ^0 name ]

PS> (Measure-TrexRelation '[ :person | person name ]' -Canonical).Canonical

[ : # | ^0 name ]
```
{{< /tab >}}
{{< /tabs >}}

The two results are equal, so the blocks do the same. [Relation](../../reference/axes/relation/) also finds where a name is used
again.

### Stress

Code with many nested brackets is hard to read. `@nested>=4` finds words inside four or more brackets:

```console
$ cat total.js
function total(cart) {
  return round(sum(cart.items.map(item => tax(item))));
}
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@nested>=4 \W' total.js -H
total.js:2:35: "item"
total.js:2:43: "tax"
total.js:2:47: "item"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = "function total(cart) {
  return round(sum(cart.items.map(item => tax(item))));
}
";
let deep = trex::parse(r"@nested>=4 \W").expect("a valid pattern");
let found: Vec<&str> = trex::scan(&deep, code.as_bytes()).iter().map(|found| &code[found.range()]).collect();
assert_eq!(found, ["item", "tax", "item"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> code = open("total.js").read()
>>> [(m.line, m.column, m.text) for m in trex.Pattern(r"@nested>=4 \W").scan(code)]
[(2, 35, 'item'), (2, 43, 'tax'), (2, 47, 'item')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@nested>=4 \W' -Path ./total.js | Format-Table LineNumber, Column, Text

LineNumber Column Text
---------- ------ ----
         2     35 item
         2     43 tax
         2     47 item
```
{{< /tab >}}
{{< /tabs >}}

The bracket of the function and the calls of `round`, `sum` and `map` are the first four. [Stress](../../reference/axes/stress/) also
finds brackets that are never closed.

## Change what a pattern finds

TREX can also replace the matches. This example hides a part of each address before you share the log. `${client:octet1-2}` is the
first half of the saved address:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite '\I:client' '${client:octet1-2}.x.x' shop.log
2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.x.x
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.x.x
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.x.x
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.x.x
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.x.x
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.x.x
```

The command prints the new text. With `--in-place`, it writes the file.
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7\n";
let address = trex::parse(r"\I:client").expect("a valid pattern");
let hidden = trex::Template::parse("${client:octet1-2}.x.x", &address.capture_names()).expect("a valid template");
assert_eq!(trex::rewrite(&address, &hidden, log), b"2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.x.x\n");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> log = open("shop.log").read()
>>> print(trex.Pattern(r"\I:client").rewrite("${client:octet1-2}.x.x", log), end="")
2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.x.x
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.x.x
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.x.x
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.x.x
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.x.x
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.x.x
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Edit-TrexText '\I:client' '${client:octet1-2}.x.x' -Path ./shop.log
2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.x.x
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.x.x
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.x.x
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.x.x
2026-03-02 08:02:10 INFO GET /help 200 80ms from 10.0.x.x
2026-03-02 08:03:02 ERROR POST /order 500 1800ms from 10.0.x.x
```

The cmdlet returns the new text. With `-InPlace`, it writes the file.
{{< /tab >}}
{{< /tabs >}}

[Rewriting](../../reference/rewriting/) and [Mask private data](../../how-to/work-with-logs/mask-private-data/) have more examples.

## Try it

Find the first place of each word in `shop.log`. In which line does `WARN` occur for the first time?

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@novel \W' shop.log -H
shop.log:1:21: "INFO"
shop.log:1:26: "GET"
shop.log:1:46: "from"
shop.log:2:21: "ERROR"
shop.log:2:27: "POST"
shop.log:4:21: "WARN"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
2026-03-02 08:01:44 WARN POST /order 200 2100ms from 10.0.0.31
";
let first = trex::parse(r"@novel \W").expect("a valid pattern");
let found: Vec<&str> = trex::scan(&first, log.as_bytes()).iter().map(|found| &log[found.range()]).collect();
assert_eq!(found, ["INFO", "GET", "from", "ERROR", "POST", "WARN"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(m.line, m.text) for m in trex.Pattern(r"@novel \W").scan(log)]
[(1, 'INFO'), (1, 'GET'), (1, 'from'), (2, 'ERROR'), (2, 'POST'), (4, 'WARN')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@novel \W' -Path ./shop.log | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         1 INFO
         1 GET
         1 from
         2 ERROR
         2 POST
         4 WARN
```
{{< /tab >}}
{{< /tabs >}}

The [next chapter](../beyond-regex/) shows more forms of patterns: places in a line, conditions on the text before and after a
match, and patterns for the characters of a word.

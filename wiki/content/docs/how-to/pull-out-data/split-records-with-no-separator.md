---
title: Split records with no separator
linkTitle: Split records with no separator
weight: 6
aliases:
  - /docs/how-to/segment-without-delimiters/
---

Some programs write one record after the other with no line breaks between them. The file is then one long
line, and a search for one record prints all of them. This guide shows three ways to get separate records.

## Choose a method

| Your records | What to use |
|---|---|
| Each one starts with the same kind of value, such as a time. | [A line break before that value](#records-that-start-with-a-time) |
| Each one has the same layout of letters and digits. | [A regular expression with `-o`](#records-with-a-fixed-layout) |
| You do not know the layout, and the same records come back many times. | [`trex seam`](#records-with-an-unknown-layout) |

## Records that start with a time

This log lost its line breaks when it was copied. It has five records:

```console
$ cat joined.log
2026-03-02T21:58:12Z web-01 started 2026-03-02T21:59:40Z db-01 query slow 812ms 2026-03-02T22:03:05Z web-01 disk 91% full 2026-03-02T22:04:51Z db-01 query slow 1450ms 2026-03-02T22:07:30Z web-02 started
```

A search for `slow` prints everything, because the file has only one line:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex slow joined.log
2026-03-02T21:58:12Z web-01 started 2026-03-02T21:59:40Z db-01 query slow 812ms 2026-03-02T22:03:05Z web-01 disk 91% full 2026-03-02T22:04:51Z db-01 query slow 1450ms 2026-03-02T22:07:30Z web-02 started
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let joined = "2026-03-02T21:58:12Z web-01 started 2026-03-02T21:59:40Z db-01 query slow 812ms 2026-03-02T22:03:05Z web-01 disk 91% full 2026-03-02T22:04:51Z db-01 query slow 1450ms 2026-03-02T22:07:30Z web-02 started
";
let slow = trex::parse(r#""slow""#).expect("valid pattern");
let lines: Vec<&str> = joined.lines().filter(|line| trex::is_match(&slow, line.as_bytes())).collect();
assert_eq!(lines, [joined.trim_end()]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> joined = open("joined.log").read()
>>> for line in trex.Pattern('"slow"').grep(joined):
...     print(line.text)
2026-03-02T21:58:12Z web-01 started 2026-03-02T21:59:40Z db-01 query slow 812ms 2026-03-02T22:03:05Z web-01 disk 91% full 2026-03-02T22:04:51Z db-01 query slow 1450ms 2026-03-02T22:07:30Z web-02 started
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"slow"' -Path ./joined.log | Format-Table LineNumber, Start, Text

LineNumber Start Text
---------- ----- ----
         1    69 slow
         1   155 slow
```
{{< /tab >}}
{{< /tabs >}}

A rewrite replaces each match of a pattern. This one writes a line break before each time:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite '\T:time' '\n${time}' joined.log

2026-03-02T21:58:12Z web-01 started
2026-03-02T21:59:40Z db-01 query slow 812ms
2026-03-02T22:03:05Z web-01 disk 91% full
2026-03-02T22:04:51Z db-01 query slow 1450ms
2026-03-02T22:07:30Z web-02 started
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{Template, parse, rewrite};

let joined = b"2026-03-02T21:58:12Z web-01 started 2026-03-02T21:59:40Z db-01 query slow 812ms 2026-03-02T22:03:05Z web-01 disk 91% full 2026-03-02T22:04:51Z db-01 query slow 1450ms 2026-03-02T22:07:30Z web-02 started
";
let time = parse(r"\T:time").expect("valid pattern");
let line_break = Template::parse(r"\n${time}", &time.capture_names()).expect("valid template");
let fixed = String::from_utf8(rewrite(&time, &line_break, joined)).expect("text");
assert_eq!(fixed.lines().filter(|line| line.contains("slow")).count(), 2);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for record in trex.Pattern(r"\T:time").rewrite(r"\n${time}", joined).split("\n"):
...     if "slow" in record:
...         print(record)
2026-03-02T21:59:40Z db-01 query slow 812ms 
2026-03-02T22:04:51Z db-01 query slow 1450ms 
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./joined.log | Edit-TrexText '\T:time' '\n${time}'
2026-03-02T21:58:12Z web-01 started
2026-03-02T21:59:40Z db-01 query slow 812ms
2026-03-02T22:03:05Z web-01 disk 91% full
2026-03-02T22:04:51Z db-01 query slow 1450ms
2026-03-02T22:07:30Z web-02 started
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `\T` | Finds each time. |
| `:time` | Saves it under the name `time`. |
| `\n` | Writes a line break. |
| `${time}` | Writes the saved time after the line break. |

TREX uses `2026-03-02T21:58:12Z` as one token, a single unit of text with a kind. The numbers in `812ms`
and `91%` belong to tokens of other kinds, so they do not start a record.

Save the output in a file, and search that file as usual.

### Read the records without changing the file

`--record-start` gives the pattern for the start of a record. `trex scan` then searches records in place of lines, and
prints the ones that have a match for `-e`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --any -e '"slow"' --record-start '\T' joined.log
2026-03-02T21:59:40Z db-01 query slow 812ms
2026-03-02T22:04:51Z db-01 query slow 1450ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;

let joined = b"2026-03-02T21:58:12Z web-01 started 2026-03-02T21:59:40Z db-01 query slow 812ms 2026-03-02T22:03:05Z web-01 disk 91% full 2026-03-02T22:04:51Z db-01 query slow 1450ms 2026-03-02T22:07:30Z web-02 started
";
let start = trex::parse(r"\T").expect("valid pattern");
let records = RecordUnit::Start(start).records(joined).expect("records");
let word = trex::parse(r#""slow""#).expect("valid pattern");
let slow: Vec<&[u8]> = records.iter().map(|&(from, to)| joined[from..to].trim_ascii()).filter(|record| trex::is_match(&word, record)).collect();
assert_eq!((records.len(), slow.len()), (5, 2));
assert_eq!(slow[0], b"2026-03-02T21:59:40Z db-01 query slow 812ms");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [r.text for r in trex.query('"slow"', path="joined.log", record_start=r"\T")]
['2026-03-02T21:59:40Z db-01 query slow 812ms ', '2026-03-02T22:04:51Z db-01 query slow 1450ms ']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Find-TrexRecord '"slow"' -Path ./joined.log -RecordStart '\T').Text
2026-03-02T21:59:40Z db-01 query slow 812ms
2026-03-02T22:04:51Z db-01 query slow 1450ms
```
{{< /tab >}}
{{< /tabs >}}

To print records by their number, use `trex lines`. `trex lines 2..2 --record-start '\T' joined.log` prints the second one.

## Records with a fixed layout

A weather station sends a number for the station, the temperature, the humidity and the battery. The
letters show where each value starts:

```console
$ cat packets.txt
ID02T213H40B96ID04T215H39B98ID01T224H45B96ID02T201H45B98ID04T207H40B95ID02T222H44B99
```

Describe one record with a regular expression, and add `-o`. This option prints each match on its own
line, without the rest of the text:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o 'ID\d+T\d+H\d+B\d+' packets.txt
ID02T213H40B96
ID04T215H39B98
ID01T224H45B96
ID02T201H45B98
ID04T207H40B95
ID02T222H44B99
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let packets = "ID02T213H40B96ID04T215H39B98ID01T224H45B96ID02T201H45B98ID04T207H40B95ID02T222H44B99
";
let record = trex::pattern_reading::read(r"ID\d+T\d+H\d+B\d+", None).expect("valid pattern");
let found: Vec<&str> = trex::scan(&record.pattern, packets.as_bytes()).iter().map(|s| &packets[s.range()]).collect();
assert_eq!(found.len(), 6);
assert_eq!(found[1], "ID04T215H39B98");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> packets = open("packets.txt").read()
>>> [m.text for m in trex.Pattern(r"ID\d+T\d+H\d+B\d+").scan(packets)]
['ID02T213H40B96', 'ID04T215H39B98', 'ID01T224H45B96', 'ID02T201H45B98', 'ID04T207H40B95', 'ID02T222H44B99']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch 'ID\d+T\d+H\d+B\d+' -Path ./packets.txt -Raw
ID02T213H40B96
ID04T215H39B98
ID01T224H45B96
ID02T201H45B98
ID04T207H40B95
ID02T222H44B99
```
{{< /tab >}}
{{< /tabs >}}

`\d+` is one or more digits, so the numbers can have any length.

## Records with an unknown layout

This file has the names of the calls that a program made. There are 36 of them, with nothing between them:

```console
$ cat calls.txt
readblockopenfilewriteblockclosefileclosefileopenfileopenfilesyncdisksyncdiskopenfileclosefilesyncdiskwriteblocksyncdiskwriteblocksyncdiskreadblockopenfilewriteblockopenfileopenfileopenfilesyncdisksyncdiskopenfilereadblockclosefilewriteblocksyncdiskwriteblockreadblockopenfilewriteblockwriteblockwriteblockreadblock
```

`trex seam` finds the names without a pattern. It needs only the text:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex seam --limit 5 calls.txt
trex seam: 316 bytes, order 3, 37 segments (bidirectional branching entropy)
  lean over bytes: 316 units, ahead 21.8%, behind 28.8%, even 49.4%; 157 turns, persistence 0.797
  lean over tokens: 1 units, ahead 100.0%, behind 0.0%, even 0.0%; 0 turns, persistence none
  segments:
    [     0..9     ] "readblock"
    [     9..17    ] "openfile"
    [    17..27    ] "writeblock"
    [    27..36    ] "closefile"
    [    36..45    ] "closefile"
    ... (+32 more segments; raise --limit)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let calls = "readblockopenfilewriteblockclosefileclosefileopenfileopenfilesyncdisksyncdiskopenfileclosefilesyncdiskwriteblocksyncdiskwriteblocksyncdiskreadblockopenfilewriteblockopenfileopenfileopenfilesyncdisksyncdiskopenfilereadblockclosefilewriteblocksyncdiskwriteblockreadblockopenfilewriteblockwriteblockwriteblockreadblock
";
let field = trex::seam::analyze(calls.as_bytes());
let names: Vec<&str> = field.segments().iter().map(|&(start, end)| &calls[start..end]).collect();
assert_eq!(names[..5], ["readblock", "openfile", "writeblock", "closefile", "closefile"]);
assert_eq!(names.iter().filter(|name| **name == "openfile").count(), 10);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import collections, trex.axes
>>> calls = open("calls.txt").read().strip()
>>> collections.Counter(s.text for s in trex.axes.seam(calls).segments)
Counter({'openfile': 10, 'writeblock': 9, 'syncdisk': 8, 'readblock': 5, 'closefile': 4})
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $calls = (Get-Content -Raw ./calls.txt).Trim()
PS> (Measure-TrexSeam $calls).Segments | Group-Object Text -NoElement

Count Name
----- ----
    4 closefile
   10 openfile
    5 readblock
    8 syncdisk
    9 writeblock
```
{{< /tab >}}
{{< /tabs >}}

The command prints each name with its position in the text, and `--limit 5` prints only the first five.
The number 37 in the first line counts the 36 names and the line break at the end of the file. The two
lines after it describe the text as a whole.

The Python and PowerShell examples count how often each name occurs.

### How TREX finds the names

TREX counts which character comes after each group of three characters in this text:

| After | The next character is | What TREX does |
|---|---|---|
| `ope` | Always `n`. | Continues the name. |
| `ile` | `c`, `o`, `r`, `s` or `w`. | Ends the name. |

A name ends where the next character is hard to predict. TREX does the same from the end of the text to
the start, and uses both results.

### When it works

Each record must come back about ten times. If each one occurs only three times, about one record in
three is cut in the wrong place.

Numbers that change in every record have the same effect. In `packets.txt` above, almost every number is
different, and `trex seam` does not find the records:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex seam --limit 4 packets.txt
trex seam: 85 bytes, order 3, 15 segments (bidirectional branching entropy)
  lean over bytes: 85 units, ahead 34.1%, behind 34.1%, even 31.8%; 73 turns, persistence 1.304
  lean over tokens: 1 units, ahead 0.0%, behind 100.0%, even 0.0%; 0 turns, persistence none
  segments:
    [     0..6     ] "ID02T2"
    [     6..22    ] "13H40B96ID04T215"
    [    22..25    ] "H39"
    [    25..31    ] "B98ID0"
    ... (+11 more segments; raise --limit)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let packets = "ID02T213H40B96ID04T215H39B98ID01T224H45B96ID02T201H45B98ID04T207H40B95ID02T222H44B99
";
let field = trex::seam::analyze(packets.as_bytes());
let parts: Vec<&str> = field.segments().iter().map(|&(start, end)| &packets[start..end]).collect();
assert_eq!(parts[..4], ["ID02T2", "13H40B96ID04T215", "H39", "B98ID0"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [s.text for s in trex.axes.seam(packets).segments][:4]
['ID02T2', '13H40B96ID04T215', 'H39', 'B98ID0']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSeam -Path ./packets.txt).Segments.Text | Select-Object -First 4
ID02T2
13H40B96ID04T215
H39
B98ID0
```
{{< /tab >}}
{{< /tabs >}}

Use a regular expression for such text.

### Choose the number of cuts

| Option | Effect |
|---|---|
| `--cut-threshold 1` | Gives fewer cuts. The standard value is 0.6. |
| `--cut-threshold 0.3` | Gives more cuts. |

Start without the option. Use a higher number when names are cut in the middle, and a lower number when
two names stay together.

## English words without spaces

TREX can compare the text with English in place of its own repeats. It then also splits a short text:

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
let field = analyze_with_model(text.as_bytes(), &english_model(), &SeamConfig::default());
let words: Vec<&str> = field.segments().iter().map(|&(start, end)| &text[start..end]).collect();
assert_eq!(words, ["the", "birds", "fly", "over", "the", "houses"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [s.text for s in trex.axes.seam("thebirdsflyoverthehouses", english=True).segments]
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

TREX has only one paragraph of English for this, so it cuts less common words in the wrong place. For
other words, [use a list of words](../../grammars-words-and-compression/split-run-together-words/).

## Common mistakes

### A record is cut in the middle

These records have a second time in them, and `\T` starts a record at each one:

```console
$ cat jobs.log
2026-03-02T21:58:12Z job 17 due 2026-03-03T00:00:00Z 2026-03-02T21:59:40Z job 18 due 2026-03-03T06:00:00Z
```

The first rewrite below cuts each record in two. The second one adds the next word of the record to the pattern, and saves
both parts under one name:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite '\T:time' '\n${time}' jobs.log

2026-03-02T21:58:12Z job 17 due
2026-03-03T00:00:00Z
2026-03-02T21:59:40Z job 18 due
2026-03-03T06:00:00Z

$ trex rewrite '(\T "job"):start' '\n${start}' jobs.log

2026-03-02T21:58:12Z job 17 due 2026-03-03T00:00:00Z
2026-03-02T21:59:40Z job 18 due 2026-03-03T06:00:00Z
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let jobs = "2026-03-02T21:58:12Z job 17 due 2026-03-03T00:00:00Z 2026-03-02T21:59:40Z job 18 due 2026-03-03T06:00:00Z
";
let start = trex::parse(r#"(\T "job"):start"#).expect("valid pattern");
let line_break = trex::Template::parse(r"\n${start}", &start.capture_names()).expect("valid template");
let fixed = String::from_utf8(trex::rewrite(&start, &line_break, jobs.as_bytes())).expect("text");
assert_eq!(fixed.trim().lines().count(), 2);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> jobs = open("jobs.log").read()
>>> print(trex.Pattern(r'(\T "job"):start').rewrite(r"\n${start}", jobs).strip())
2026-03-02T21:58:12Z job 17 due 2026-03-03T00:00:00Z 
2026-03-02T21:59:40Z job 18 due 2026-03-03T06:00:00Z
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./jobs.log | Edit-TrexText '(\T "job"):start' '\n${start}'
2026-03-02T21:58:12Z job 17 due 2026-03-03T00:00:00Z
2026-03-02T21:59:40Z job 18 due 2026-03-03T06:00:00Z
```
{{< /tab >}}
{{< /tabs >}}

## Next steps

- [Extract fields](../extract-fields/) makes a table from the records.
- [Search a live stream](../../search-files/search-a-live-stream/) shows how to search data while it arrives.
- [Records](../../../reference/records/) in the reference lists other units, such as paragraphs and blocks.

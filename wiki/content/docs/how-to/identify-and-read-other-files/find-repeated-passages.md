---
title: Find repeated passages
linkTitle: Find repeated passages
weight: 6
---

People often copy a passage from one place of a document or a program to another. Later someone corrects one copy and
forgets the other. This guide finds the copies.

This handbook has one sentence twice, and two sentences that are almost the same:

```console
$ cat handbook.md
Backups

The nightly backup starts at 02:00 and copies every database to the archive server.
Report a failed backup to the operations channel before 09:00.

Restore

Stop the service before you restore a database.
Report a failed restore to the operations channel before 09:00.

Laptops

The nightly backup starts at 02:00 and copies every database to the archive server.
A laptop must be connected to the office network during the backup.
```

## Lines that appear twice

Start with whole lines. `trex templates` groups the lines that have the same form, and counts each group:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex templates handbook.md
3  <word>
2  Report a failed <word> to the operations channel before 09:00.
2  The nightly backup starts at 02:00 and copies every database to the archive server.
1  A laptop must be connected to the office network during the backup.
1  Stop the service before you restore a database.
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::templates::Mining;

let text = "Backups

The nightly backup starts at 02:00 and copies every database to the archive server.
Report a failed backup to the operations channel before 09:00.

Restore

Stop the service before you restore a database.
Report a failed restore to the operations channel before 09:00.

Laptops

The nightly backup starts at 02:00 and copies every database to the archive server.
A laptop must be connected to the office network during the backup.
";
let forms = Mining::mine(text.as_bytes());
let repeated: Vec<(usize, String)> = forms.templates.iter().filter(|form| form.count() > 1).map(|form| (form.count(), form.readable())).collect();
assert_eq!(repeated, [
    (3, "<word>".to_string()),
    (2, "Report a failed <word> to the operations channel before 09:00.".to_string()),
    (2, "The nightly backup starts at 02:00 and copies every database to the archive server.".to_string()),
]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for form in trex.templates(path="handbook.md"):
...     if form["count"] > 1:
...         print(form["count"], form["readable"])
3 <word>
2 Report a failed <word> to the operations channel before 09:00.
2 The nightly backup starts at 02:00 and copies every database to the archive server.
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexRecordShape -Path ./handbook.md | Where-Object Count -gt 1 | Select-Object Count, Readable

Count Readable
----- --------
    3 <word>
    2 Report a failed <word> to the operations channel before 09:00.
    2 The nightly backup starts at 02:00 and copies every database to the archive server.
```
{{< /tab >}}
{{< /tabs >}}

| Form | What it means |
|---|---|
| `2  The nightly backup ...` | This line is in the file twice. |
| `2  Report a failed <word> ...` | Two lines differ only in the word at `<word>`. |
| `3  <word>` | Three lines have only one word. These are the headings. |

This is quick, but it compares whole lines. A sentence that was copied into the middle of a longer line has another
form, and TREX does not count it as a copy.

## Copies of any length

`trex redundancy` finds every part of the text that appeared earlier, also in the middle of a line:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redundancy handbook.md
trex redundancy: 440 bytes
  copied: 236 bytes (53.6%)
    copies: 17, phrases: 221, literal bytes: 204
    distance: 7.1 bits a copy on average
    longest earlier copy: 88 bytes at byte 284, from byte 5
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "Backups

The nightly backup starts at 02:00 and copies every database to the archive server.
Report a failed backup to the operations channel before 09:00.

Restore

Stop the service before you restore a database.
Report a failed restore to the operations channel before 09:00.

Laptops

The nightly backup starts at 02:00 and copies every database to the archive server.
A laptop must be connected to the office network during the backup.
";
let field = trex::redundancy::copies(text.as_bytes()).expect("less than 4 GiB");
let whole = field.profile(0, text.len());
assert_eq!((whole.bytes, whole.copied, whole.copies, whole.longest), (440, 236, 17, 88));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> report = trex.axes.redundancy(path="handbook.md")
>>> report.bytes, report.copied, report.copies, report.longest
(440, 236, 17, 88)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Measure-TrexRedundancy -Path ./handbook.md | Select-Object Bytes, Copied, Copies, Longest

Bytes Copied Copies Longest
----- ------ ------ -------
  440    236     17      88
```
{{< /tab >}}
{{< /tabs >}}

More than half of the bytes are copies. The longest copy has 88 bytes. It starts at byte 284, and the original is at
byte 5.

`--grain super --layer line` shows the result for each line:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redundancy --grain super --layer line handbook.md
trex redundancy (super grain, line layer): 440 bytes, 9 supertokens
  copied: 236 bytes (53.6%)
    copies: 17, phrases: 221, literal bytes: 204
    distance: 7.1 bits a copy on average
    longest earlier copy: 88 bytes at byte 284, from byte 5
  each supertoken over its tile (copied bytes of its bytes), every 1 of 9:
    @     0  Backups             0 of 7
    @     9  The nightly ba      5 of 85
    @    93  Report a faile     15 of 63
    @   157  Restore             0 of 9
    @   166  Stop the servi     33 of 49
    @   214  Report a faile     64 of 64
    @   279  Laptops             4 of 9
    @   288  The nightly ba     85 of 85
    @   372  A laptop must      30 of 69
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::supertoken::{TextLayer, text_units, tile_spans};

let text = "Backups

The nightly backup starts at 02:00 and copies every database to the archive server.
Report a failed backup to the operations channel before 09:00.

Restore

Stop the service before you restore a database.
Report a failed restore to the operations channel before 09:00.

Laptops

The nightly backup starts at 02:00 and copies every database to the archive server.
A laptop must be connected to the office network during the backup.
";
let bytes = text.as_bytes();
let field = trex::redundancy::copies(bytes).expect("less than 4 GiB");
let lines = text_units(&trex::lexer::lex(bytes), bytes, TextLayer::Lines);
let copied: Vec<_> = tile_spans(&lines, bytes.len()).map(|(start, end)| field.profile(start, end)).map(|line| (line.copied, line.bytes)).collect();
assert_eq!(copied, [(0, 7), (5, 85), (15, 63), (0, 9), (33, 49), (64, 64), (4, 9), (85, 85), (30, 69)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.redundancy(path="handbook.md", grain="super", layer="line")
>>> for line in report.supertokens:
...     print(line.offset, line.copied, "of", line.bytes)
0 0 of 7
9 5 of 85
93 15 of 63
157 0 of 9
166 33 of 49
214 64 of 64
279 4 of 9
288 85 of 85
372 30 of 69
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $report = Measure-TrexRedundancy -Path ./handbook.md -Grain Super -Layer Line
PS> $report.Supertokens | Format-Table Offset, Copied, Bytes

Offset Copied Bytes
------ ------ -----
     0      0     7
     9      5    85
    93     15    63
   157      0     9
   166     33    49
   214     64    64
   279      4     9
   288     85    85
   372     30    69
```
{{< /tab >}}
{{< /tabs >}}

On the command line, `every 1 of 9` means that the list has all nine lines. [A long list is a
selection](../../../reference/cli/axis-commands/#the-units-of---grain-super).

Each row has the position of a line, the number of its copied bytes, and the number of all its bytes. The line breaks before
a line are counted with it:

| Line | Copied | What it means |
|---|---|---|
| `@ 288 The nightly ba` | 85 of 85 | The whole line is a copy. |
| `@ 214 Report a faile` | 64 of 64 | Every part of the line appeared earlier, in one or more pieces. |
| `@ 166 Stop the servi` | 33 of 49 | Only common words appeared earlier. |

## Print the copied text

`--copies` lists every copy with three numbers: its position, its length, and the position of the original. A program
can use these numbers to print the text. These examples leave out copies below 30 bytes, and print the last line of each
other copy:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redundancy handbook.md --copies
trex redundancy: 440 bytes
  copied: 236 bytes (53.6%)
    copies: 17, phrases: 221, literal bytes: 204
    distance: 7.1 bits a copy on average
    longest earlier copy: 88 bytes at byte 284, from byte 5
  every copy (byte, bytes, from byte):
            22        5          1
           108        8         20
           116        7         70
           170        5        118
           175        4         85
           182        8        141
           195        6        158
           203        9         60
           212       18         91
           230        8        194
           238       41        116
           284       88          5
           375        5        280
           398        9        237
           409        4        179
           427        5         72
           432        6        109
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "Backups

The nightly backup starts at 02:00 and copies every database to the archive server.
Report a failed backup to the operations channel before 09:00.

Restore

Stop the service before you restore a database.
Report a failed restore to the operations channel before 09:00.

Laptops

The nightly backup starts at 02:00 and copies every database to the archive server.
A laptop must be connected to the office network during the backup.
";
let field = trex::redundancy::copies(text.as_bytes()).expect("less than 4 GiB");
let starts = field.phrases.iter().map(|&at| at as usize).filter(|&at| field.lengths[at] >= 30);
let long: Vec<_> = starts.map(|at| (at, text[at..at + field.lengths[at] as usize].trim().lines().last().expect("a line"))).collect();
assert_eq!(long, [
    (238, "to the operations channel before 09:00."),
    (284, "The nightly backup starts at 02:00 and copies every database to the archive server."),
]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> text = open("handbook.md").read()
>>> for copy in trex.axes.redundancy(text, detail=True).repeats:
...     if copy.length >= 30:
...         copied = text[copy.offset:copy.offset + copy.length]
...         print(copy.offset, copy.length, copy.source, copied.strip().splitlines()[-1])
238 41 116 to the operations channel before 09:00.
284 88 5 The nightly backup starts at 02:00 and copies every database to the archive server.
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $text = Get-Content -Raw -Path ./handbook.md
PS> $long = (Measure-TrexRedundancy $text -Detail).Repeats | Where-Object Length -ge 30
PS> foreach ($copy in $long) {
>>     $copied = $text.Substring($copy.Offset, $copy.Length).Trim()
>>     '{0} {1} {2} {3}' -f $copy.Offset, $copy.Length, $copy.Source, ($copied -split '\n')[-1]
>> }
238 41 116 to the operations channel before 09:00.
284 88 5 The nightly backup starts at 02:00 and copies every database to the archive server.
```
{{< /tab >}}
{{< /tabs >}}

The second long copy has 88 bytes, but its last line has only 83. It starts with the letters `ps` and a blank line,
because the headings `Backups` and `Laptops` both end with these letters.

## Choose the shortest length

| Shortest length | What you get |
|---|---|
| Below 10 | Common words and word endings. Too many results. |
| 30 | Parts of sentences. Start here for a text. |
| 80 and more | Whole sentences, and blocks of code. |

## A second example: copied code

These two functions do the same with another variable:

```console
$ cat orders.py
def create(order):
    if order is None:
        raise ValueError("no order")
    log.info("start", order.id)
    save(order)

def cancel(invoice):
    if invoice is None:
        raise ValueError("no invoice")
    log.info("start", invoice.id)
    delete(invoice)
```

The forms of the lines show it:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex templates orders.py
2  <word>(<word>)
2  def <word>(<word>):
2  if <word> is None:
2  log.info("start", <word>.id)
2  raise ValueError(<quoted>)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::templates::Mining;

let code = r#"def create(order):
    if order is None:
        raise ValueError("no order")
    log.info("start", order.id)
    save(order)

def cancel(invoice):
    if invoice is None:
        raise ValueError("no invoice")
    log.info("start", invoice.id)
    delete(invoice)
"#;
let forms = Mining::mine(code.as_bytes());
let lines: Vec<(usize, String)> = forms.templates.iter().map(|form| (form.count(), form.readable())).collect();
assert_eq!(lines.len(), 5);
assert!(lines.contains(&(2, "if <word> is None:".to_string())));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for form in trex.templates(path="orders.py"):
...     print(form["count"], form["readable"])
2 <word>(<word>)
2 def <word>(<word>):
2 if <word> is None:
2 log.info("start", <word>.id)
2 raise ValueError(<quoted>)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexRecordShape -Path ./orders.py | Select-Object Count, Readable

Count Readable
----- --------
    2 <word>(<word>)
    2 def <word>(<word>):
    2 if <word> is None:
    2 log.info("start", <word>.id)
    2 raise ValueError(<quoted>)
```
{{< /tab >}}
{{< /tabs >}}

Every form appears twice, so the second function is a copy of the first one with other names. `<word>` is a word that
changes from line to line, and `<quoted>` is a quoted text.

## Common mistakes

### A changed word splits a copy

`backup` and `restore` differ in the two sentences about the operations channel. The part after the word is found as
one copy, and the part before it as another. Look at the copied bytes of the line, and not only at the longest copy.

### Everything is a copy

A log or a table repeats the same words on each line, so most of its bytes are copies. Use
[Summarize a log](../../work-with-logs/summarize-a-log/) for such a file.

## Next steps

- [Compare two files](../compare-two-files/) finds what differs, and not what is the same.
- [Find repeated or new values](../../find-what-looks-wrong/find-repeated-or-new-values/) finds single values that
  repeat.
- [The redundancy axis](../../../reference/axes/redundancy/) in the reference lists every number.

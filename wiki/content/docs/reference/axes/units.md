---
title: Units
linkTitle: Units
weight: 26
---

A unit is a part of a text, such as a line, a sentence or a paragraph. `trex units` compares each unit with the other units of
the text.

Use it to find lines or sentences that are repeated, or paragraphs with very long sentences. In this file, the last line
repeats the second one:

```console
$ cat steps.txt
Stop the server.
Copy the files.
Start the server.
Stop the Server.
Check the log.
Copy the files.
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex units steps.txt --layer line
trex units (line layer, keyed by text): 99 bytes, 6 units, 1 after one of their key, 3 after one of their shape
  each unit (index, offset and text; the nearest earlier unit of its key and how many earlier units have it; the same of its shape; the seam before it; the bound after it):
    #0     @     0  Stop the serve  echo     -   0  shape     -   0  seam      -  bound   0.00
    #1     @    17  Copy the files  echo     -   0  shape     0   1  seam   0.92  bound   0.00
    #2     @    33  Start the serv  echo     -   0  shape     1   2  seam   0.97  bound   0.00
    #3     @    51  Stop the Serve  echo     -   0  shape     -   0  seam   0.92  bound   0.00
    #4     @    68  Check the log.  echo     -   0  shape     -   0  seam   0.92  bound   0.00
    #5     @    83  Copy the files  echo     1   1  shape     2   3  seam   0.97  bound      -
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::supertoken::{TextLayer, UnitKey, text_units, unit_echoes, unit_shapes};

let text = b"Stop the server.
Copy the files.
Start the server.
Stop the Server.
Check the log.
Copy the files.
";
let tokens = trex::lexer::lex(text);
let lines = text_units(&tokens, text, TextLayer::Lines);
let repeats = unit_echoes(&lines, &tokens, text, UnitKey::Text).expect("enough memory");
assert_eq!((repeats[5].nearest, repeats[5].count), (Some(1), 1));
let shapes = unit_shapes(&lines, &tokens, text).expect("enough memory");
assert_eq!((shapes[5].nearest, shapes[5].count), (Some(2), 3));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> report = trex.axes.units(path="steps.txt", layer="line")
>>> report.echoed
1
>>> [(unit.index, unit.text, unit.echo) for unit in report.units if unit.echo is not None]
[(5, 'Copy the files.', 1)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexUnits -Path ./steps.txt -Layer Line).Units | Format-Table Index, Echo, Echoes, Shape, Shapes, Text

Index Echo Echoes Shape Shapes Text
----- ---- ------ ----- ------ ----
    0           0            0 Stop the server.
    1           0 0          1 Copy the files.
    2           0 1          2 Start the server.
    3           0            0 Stop the Server.
    4           0            0 Check the log.
    5 1         1 2          3 Copy the files.
```
{{< /tab >}}
{{< /tabs >}}

## Read the report

| In the report | Meaning |
|---|---|
| `#5` | The number of the unit. The first unit is 0. |
| `@ 83` | The position in the file. |
| `echo 1 1` | The nearest earlier unit with the same text is `#1`, and one earlier unit has this text. |
| `shape 2 3` | The nearest earlier unit with the same shape is `#2`, and three earlier units have this shape. |
| `seam` | How strongly the text changes before this unit. See [Seam](../seam/). |
| `bound` | How strongly this unit belongs to the next one. See [Gravity](../gravity/). |
| `-` | There is no such unit. |

Two units have the same shape if their tokens have the same kinds in the same order. The kinds of words are short words of up to
four letters, longer words, and words such as `Server`, `HTML`, `user_id` and `userId`. Each sign is a kind of its own. All
numbers are one kind.

`Copy the files.` and `Start the server.` have the same shape: a word with a capital letter, a short word, a longer word and a
point. `Check the log.` is different, because `log` is a short word.

## Choose the units

`--layer` sets the kind of unit:

| Layer | One unit is |
|---|---|
| `line` | A line. |
| `sentence` | A sentence. The end of a line also ends it, but not if the next line starts with a small letter. |
| `clause` | A part of a sentence, up to a comma, a semicolon, a colon or a dash. |
| `paragraph` | All lines up to an empty line. |
| `document` | The complete text. |
| `record` | A row of a table, or a record of a JSON Lines file. |
| `role` | A supertoken. This is a group of tokens that TREX reads as one unit, such as a call or a list. |
| `partition` | A part that you give with `--partition`. |

Without `--layer`, TREX uses lines for a log, sentences for prose, and supertokens for any other text. The option works in the same
way for each command with `--grain super`.

This example divides one sentence into clauses, and one line of code into supertokens:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex units --layer clause --text 'Stop the server, copy the files, then start it.'
trex units (clause layer, keyed by text): 47 bytes, 3 units, 0 after one of their key, 0 after one of their shape
  each unit (index, offset and text; the nearest earlier unit of its key and how many earlier units have it; the same of its shape; the seam before it; the bound after it):
    #0     @     0  Stop the serve  echo     -   0  shape     -   0  seam      -  bound   0.00
    #1     @    17  copy the files  echo     -   0  shape     -   0  seam   1.00  bound   0.00
    #2     @    33  then start it.  echo     -   0  shape     -   0  seam   1.00  bound      -
$ trex units --layer role --text 'total = add(price, tax); print(total)'
trex units (role layer, keyed by text): 37 bytes, 4 units, 0 after one of their key, 1 after one of their shape
  each unit (index, offset and text; the nearest earlier unit of its key and how many earlier units have it; the same of its shape; the seam before it; the bound after it):
    #0     @     0  total = add     echo     -   0  shape     -   0  seam      -  bound   0.33
    #1     @    12  price, tax      echo     -   0  shape     -   0  seam   2.00  bound   0.35
    #2     @    25  print           echo     -   0  shape     -   0  seam   3.00  bound   0.33
    #3     @    31  total           echo     -   0  shape     2   1  seam   2.92  bound      -
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::supertoken::{CLAUSE_RULE, SENTENCE_RULE, TextLayer, supertokens_from, text_units};

let text = b"Stop the server, copy the files, then start it.";
let clauses = text_units(&trex::lexer::lex(text), text, TextLayer::Clauses(SENTENCE_RULE, CLAUSE_RULE));
assert_eq!(clauses.len(), 3);

let code = b"total = add(price, tax); print(total)";
assert_eq!(supertokens_from(&trex::lexer::lex(code), code).len(), 4);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [unit.text for unit in trex.axes.units("Stop the server, copy the files, then start it.", layer="clause").units]
['Stop the server,', 'copy the files,', 'then start it.']
>>> [unit.text for unit in trex.axes.units("total = add(price, tax); print(total)", layer="role").units]
['total = add', 'price, tax', 'print', 'total']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexUnits 'Stop the server, copy the files, then start it.' -Layer Clause).Units.Text
Stop the server,
copy the files,
then start it.

PS> (Measure-TrexUnits 'total = add(price, tax); print(total)' -Layer Role).Units.Text
total = add
price, tax
print
total
```
{{< /tab >}}
{{< /tabs >}}

[Where a sentence ends](../../cli/axis-commands/#where-a-sentence-ends) has the options for abbreviations, line ends and commas.

### Give your own units

`--partition` reads the units from a file. Each line has the start and the end of one unit in bytes. The units are in order, and
they do not overlap:

```console
$ cat parts.txt
0 33
33 83
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex units steps.txt --partition parts.txt
trex units (partition layer, keyed by text): 99 bytes, 2 units, 0 after one of their key, 0 after one of their shape
  each unit (index, offset and text; the nearest earlier unit of its key and how many earlier units have it; the same of its shape; the seam before it; the bound after it):
    #0     @     0  Stop the serve  echo     -   0  shape     -   0  seam      -  bound   0.00
    #1     @    33  Start the serv  echo     -   0  shape     -   0  seam   0.97  bound      -
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::supertoken::UnitLayer;

let text = b"Stop the server.
Copy the files.
Start the server.
Stop the Server.
Check the log.
Copy the files.
";
let parts = UnitLayer::partition(vec![(0, 33), (33, 83)], text.len()).expect("the parts are in order");
let units = parts.units(&trex::lexer::lex(text), text);
assert_eq!((units[1].start, units[1].end), (33, 83));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [unit.text for unit in trex.axes.units(path="steps.txt", partition=[(0, 33), (33, 83)]).units]
['Stop the server.\nCopy the files.\n', 'Start the server.\nStop the Server.\nCheck the log.\n']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexUnits -Path ./steps.txt -Partition 0, 33, 33, 83).Units | Format-Table Index, Offset, Length

Index Offset Length
----- ------ ------
    0      0     33
    1     33     50
```
{{< /tab >}}
{{< /tabs >}}

## Choose which units are equal

`--key` sets which differences do not count. In `steps.txt`, `Stop the server.` and `Stop the Server.` differ in one capital
letter:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex units steps.txt --layer line --key folded
trex units (line layer, keyed by folded text): 99 bytes, 6 units, 2 after one of their key, 3 after one of their shape
  each unit (index, offset and text; the nearest earlier unit of its key and how many earlier units have it; the same of its shape; the seam before it; the bound after it):
    #0     @     0  Stop the serve  echo     -   0  shape     -   0  seam      -  bound   0.00
    #1     @    17  Copy the files  echo     -   0  shape     0   1  seam   0.92  bound   0.00
    #2     @    33  Start the serv  echo     -   0  shape     1   2  seam   0.97  bound   0.00
    #3     @    51  Stop the Serve  echo     0   1  shape     -   0  seam   0.92  bound   0.00
    #4     @    68  Check the log.  echo     -   0  shape     -   0  seam   0.92  bound   0.00
    #5     @    83  Copy the files  echo     1   1  shape     2   3  seam   0.97  bound      -
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::supertoken::{TextLayer, UnitKey, text_units, unit_echoes};

let text = b"Stop the server.
Copy the files.
Start the server.
Stop the Server.
Check the log.
Copy the files.
";
let tokens = trex::lexer::lex(text);
let lines = text_units(&tokens, text, TextLayer::Lines);
let repeats = unit_echoes(&lines, &tokens, text, UnitKey::Folded).expect("enough memory");
assert_eq!(repeats[3].nearest, Some(0));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.units(path="steps.txt", layer="line", key="folded")
>>> [(unit.index, unit.echo) for unit in report.units if unit.echo is not None]
[(3, 0), (5, 1)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexUnits -Path ./steps.txt -Layer Line -Key Folded).Units | Where-Object Echoes -gt 0 | Format-Table Index, Echo, Text

Index Echo Text
----- ---- ----
    3    0 Stop the Server.
    5    1 Copy the files.
```
{{< /tab >}}
{{< /tabs >}}

| Key | Two units are equal |
|---|---|
| `text` | If all characters are the same. This is the default. |
| `folded` | Also if they differ in upper and lower case. |
| `orbit` | If their tokens are equal under the rule in `--group`. Spaces do not count. |

The rules of `--group` are on the [Orbit](../orbit/#rules) page. Without `--group`, the tokens must be the same.

## Count the smaller units

`--below` counts the units of a second layer in each unit. This text has a very long sentence in its second paragraph:

```console
$ cat readme.txt
Install the package. Then start the server.

Open the settings file, set the port and the folder, save the file, start the server again and
check the log, because the server does not start if the port is in use. Then open the page.
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex units readme.txt --layer paragraph --below sentence
trex units (paragraph layer, holding the sentence layer's units, keyed by text): 232 bytes, 2 units, 0 after one of their key, 0 after one of their shape
  each unit (index, offset and text; the nearest earlier unit of its key and how many earlier units have it; the same of its shape; the seam before it; the bound after it; the units below inside it and crossing its end, and the fewest, most and mean tokens of those inside):
    #0     @     0  Install the pa  echo     -   0  shape     -   0  seam      -  bound   0.00  holds   2 crossing  0  tokens 4-5 mean 4.50
    #1     @    45  Open the setti  echo     -   0  shape     -   0  seam   1.58  bound      -  holds   2 crossing  0  tokens 5-38 mean 21.50
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::supertoken::{SENTENCE_RULE, TextLayer, text_units, unit_composition};

let text = b"Install the package. Then start the server.

Open the settings file, set the port and the folder, save the file, start the server again and
check the log, because the server does not start if the port is in use. Then open the page.
";
let tokens = trex::lexer::lex(text);
let paragraphs = text_units(&tokens, text, TextLayer::Paragraphs);
let sentences = text_units(&tokens, text, TextLayer::Sentences(SENTENCE_RULE));
let counts = unit_composition(&paragraphs, &sentences, &tokens).expect("enough memory");
let longest: Vec<_> = counts.iter().filter_map(|count| count.sizes.as_ref()).map(|sizes| sizes.most).collect();
assert_eq!(longest, [5, 38]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.units(path="readme.txt", layer="paragraph", below="sentence")
>>> [(unit.holds.units, unit.holds.fewest, unit.holds.most, unit.holds.mean) for unit in report.units]
[(2, 4, 5, 4.5), (2, 5, 38, 21.5)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexUnits -Path ./readme.txt -Layer Paragraph -Below Sentence).Units.Holds | Format-Table

Units Crossing Fewest Most Mean
----- -------- ------ ---- ----
    2        0      4    5  4.5
    2        0      5   38 21.5
```
{{< /tab >}}
{{< /tabs >}}

| In the report | Meaning |
|---|---|
| `holds 2` | The number of sentences in this paragraph. |
| `crossing 0` | The number of sentences that start in this paragraph and end after it. |
| `tokens 5-38` | The size of the shortest and of the longest sentence, in tokens. |
| `mean 21.50` | The average size of the sentences. |

## Options

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--layer NAME` | `layer=` | `-Layer` | The units. |
| `--partition FILE` | `partition=` | `-Partition` | Your own units. |
| `--key K` | `key=` | `-Key` | Which units are equal: `text`, `folded` or `orbit`. |
| `--group RULE` | `group=` | `-Group` | The rule for the key `orbit`. |
| `--below NAME` | `below=` | `-Below` | The smaller units to count. |

[Axis commands](../../cli/axis-commands/) has the options that most axes have.

## Fields of the report

The names in PowerShell are the same in Pascal case, such as `Echoed`:

| Field | Contents |
|---|---|
| `echoed`, `shaped` | The number of units with an equal earlier unit, and with an earlier unit of the same shape. |
| `layer`, `below`, `key`, `group` | The options of this report. |
| `units` | One item for each unit. |

Each item of `units` has these fields:

| Field | Contents |
|---|---|
| `index`, `offset`, `length`, `text` | The number, the position, the length and the text of the unit. |
| `echo`, `echoes` | The nearest earlier unit that is equal, and the number of such units. |
| `shape`, `shapes` | The same for the shape. |
| `seam`, `bound` | The values of the two other axes. |
| `holds` | With `below`: `units`, `crossing`, `fewest`, `most` and `mean`. |

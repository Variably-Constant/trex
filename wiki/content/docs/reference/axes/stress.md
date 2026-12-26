---
title: Stress axis
linkTitle: Stress
weight: 60
---

The stress axis counts the open brackets around each token. It shows how deep a text is nested, how long each bracket stays
open, and which brackets have no partner.

Use it to find code that is hard to read because it is nested too deep, or a document that is cut off:

```console
$ cat total.js
function total(cart) {
  return round(sum(cart.items.map(item => tax(item))));
}
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex stress total.js
trex stress: 81 bytes, 29 tokens, max depth 5, 4 peak(s), 1 fracture(s)
  peak load: 53 (depth 4, strain 7)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let field = trex::stress::analyze_bytes(b"function total(cart) {
  return round(sum(cart.items.map(item => tax(item))));
}
");
assert_eq!((field.n_tokens, field.max_depth), (29, 5));
assert_eq!((field.peaks.len(), field.fractures.len()), (4, 1));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> report = trex.axes.stress(path="total.js")
>>> report.tokens, report.max_depth
(29, 5)
>>> report.peak_load.text, report.peak_load.offset, report.peak_load.load
(')', 73, 53.0)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Measure-TrexStress -Path ./total.js | Format-List Tokens, MaxDepth, PeakLoad

Tokens   : 29
MaxDepth : 5
PeakLoad : ) at 73, depth 4
```
{{< /tab >}}
{{< /tabs >}}

## Read the report

| In the report | Meaning |
|---|---|
| `29 tokens` | The number of words, numbers and signs. |
| `max depth 5` | The largest number of brackets around one token. `item` in `tax(item)` is inside five brackets. |
| `4 peak(s)`, `1 fracture(s)` | [Places where the depth changes](#places-where-the-depth-changes). |
| `peak load: 53` | The largest [load](#values-of-each-token) of a token. |

TREX counts `(`, `[` and `{`. A bracket inside a quoted text does not count.

## Values of each token

`--field` prints three values for each token. This example is one short call:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex stress --field --text 'retry(fetch(url, 30), 3)'
trex stress: 24 bytes, 11 tokens, max depth 2, 2 peak(s), 1 fracture(s)
  peak load: 8 (depth 1, strain 8)
  per-token (token -> depth | strain | load):
    retry          d=  0 strain=    0 load=     0
    (              d=  0 strain=    0 load=     0
    fetch          d=  1 strain=    1 load=     1
    (              d=  1 strain=    2 load=     2
    url            d=  2 strain=    1 load=     4
    ,              d=  2 strain=    2 load=     6
    30             d=  2 strain=    3 load=     8
    )              d=  1 strain=    6 load=     6
    ,              d=  1 strain=    7 load=     7
    3              d=  1 strain=    8 load=     8
    )              d=  0 strain=    0 load=     0
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"retry(fetch(url, 30), 3)";
let tokens = trex::tokutil::lex_sig(text);
let field = trex::stress::analyze(&tokens, text);
assert_eq!(&text[tokens[6].span()], b"30");
let frame = field.frames[6];
assert_eq!((frame.depth, frame.strain, frame.load), (2, 3.0, 8.0));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> frames = trex.axes.stress("retry(fetch(url, 30), 3)", detail=True).frames
>>> [(frame.text, frame.depth, frame.strain, frame.load) for frame in frames[4:7]]
[('url', 2, 1.0, 4.0), (',', 2, 2.0, 6.0), ('30', 2, 3.0, 8.0)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexStress 'retry(fetch(url, 30), 3)' -Detail).Frames | Where-Object Depth -eq 2 | Format-Table Text, Depth, Strain, Load

Text Depth Strain Load
---- ----- ------ ----
url      2   1.00 4.00
,        2   2.00 6.00
30       2   3.00 8.00
```
{{< /tab >}}
{{< /tabs >}}

| Value | Meaning | The token `30` |
|---|---|---|
| `d=` | Depth: the number of brackets around the token. | 2, because `fetch(` and `retry(` are open. |
| `strain=` | The distance from the nearest open bracket, in tokens. | 3 tokens after the bracket of `fetch(`. |
| `load=` | The sum of the distances from all open brackets. | 3 from `fetch(` and 5 from `retry(` are 8. |

A bracket has the depth outside its pair, so the first `(` and the last `)` have the depth 0.

The load is high where long brackets are nested in each other. A person who reads this place has to remember many open brackets
that started far before it.

## Places where the depth changes

A peak is a token that is deeper than one of its neighbors, and not less deep than the other one. A fracture is the first of
several closing brackets:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex stress total.js --peaks --fractures
trex stress: 81 bytes, 29 tokens, max depth 5, 4 peak(s), 1 fracture(s)
  peak load: 53 (depth 4, strain 7)
  stress peaks (4):
    @    38  sum(cart.items.map(item
    @    42  cart.items.map(item => t
    @    57  item => tax(item)))); }
    @    69  item)))); }
  fractures (1):
    @    73  )))); }
$ trex stress total.js --peaks --peak-min-depth 4
trex stress: 81 bytes, 29 tokens, max depth 5, 2 peak(s), 1 fracture(s)
  peak load: 53 (depth 4, strain 7)
  stress peaks (2):
    @    57  item => tax(item)))); }
    @    69  item)))); }
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::stress::{StressConfig, analyze_with};

let text = b"function total(cart) {
  return round(sum(cart.items.map(item => tax(item))));
}
";
let tokens = trex::tokutil::lex_sig(text);
let field = analyze_with(&tokens, text, &StressConfig::default());
assert_eq!((field.peaks, field.fractures), (vec![38, 42, 57, 69], vec![73]));

let config = StressConfig { peak_min_depth: 4, ..StressConfig::default() };
assert_eq!(analyze_with(&tokens, text, &config).peaks, [57, 69]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.stress(path="total.js")
>>> [(frame.text, frame.offset, frame.depth) for frame in report.peaks]
[('sum', 38, 2), ('cart', 42, 3), ('item', 57, 4), ('item', 69, 5)]
>>> [(frame.text, frame.offset) for frame in report.fractures]
[(')', 73)]
>>> [frame.offset for frame in trex.axes.stress(path="total.js", peak_min_depth=4).peaks]
[57, 69]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexStress -Path ./total.js).Peaks | Format-Table Offset, Text, Depth

Offset Text Depth
------ ---- -----
    38 sum      2
    42 cart     3
    57 item     4
    69 item     5

PS> (Measure-TrexStress -Path ./total.js).Fractures.Offset
73

PS> (Measure-TrexStress -Path ./total.js -PeakMinDepth 4).Peaks.Offset
57
69
```
{{< /tab >}}
{{< /tabs >}}

The number after `@` is the position in the file. The four brackets `))))` make only one fracture, at the first bracket.

| Option | Default | How to choose it |
|---|---|---|
| `--peak-min-depth` | 2 | The smallest depth of a peak. Use one more than the depth that is usual in your files. |
| `--fracture-min-depth` | 2 | The smallest depth from which the brackets close. Use 4 to find `))))` and longer groups. |

## Conditions in a pattern

`@nested` compares the depth of the next token. This search finds each word inside four brackets or more:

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
let text = "function total(cart) {
  return round(sum(cart.items.map(item => tax(item))));
}
";
let deep = trex::parse(r"@nested>=4 \W").expect("valid pattern");
let found: Vec<&str> = trex::scan(&deep, text.as_bytes()).iter().map(|span| &text[span.range()]).collect();
assert_eq!(found, ["item", "tax", "item"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r"@nested>=4 \W").scan(trex.read("total.js"))]
['item', 'tax', 'item']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@nested>=4 \W' -Path ./total.js -Raw
item
tax
item
```
{{< /tab >}}
{{< /tabs >}}

| Condition | Matches a token |
|---|---|
| `@nested>=4` | Inside four brackets or more. |
| `@nested>4` | Inside more than four brackets. |

To choose the number, run `trex stress` on files that are easy to read, and note `max depth`. Then search for a larger depth.
Each function, block, call and list adds one. [Find deep nesting](../../../how-to/read-and-change-code/find-deep-nesting/) makes
a rule that reports such code in each change.

## Brackets without a partner

This file is cut off after `[2`:

```console
$ cat export.json
{"orders": [
  {"id": 17, "items": [4, 9]},
  {"id": 18, "items": [2
```

`--unpaired` counts the brackets of each kind, and prints the position of each one that has no partner:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex stress export.json --unpaired
trex stress: 69 bytes, 27 tokens, max depth 2, 2 peak(s), 1 fracture(s)
  peak load: 13 (depth 2, strain 3)
  unpaired brackets: 4 of 8
    kind  opens  closes  unpaired opens  unpaired closes  unmet closes  unmet opens
    ()        0       0               0                0             0            0
    []        3       1               2                0             0            2
    {}        3       1               2                0             0            2
    @     0  {"orders": [   {"id": 17
    @    11  [   {"id": 17, "items":
    @    46  {"id": 18, "items": [2
    @    66  [2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::nesting::{BracketProfile, unpaired};
use trex::profile::{AxisCtx, fold_tokens};

let text = br#"{"orders": [
  {"id": 17, "items": [4, 9]},
  {"id": 18, "items": [2
"#;
let tokens = trex::lexer::lex(text);
let brackets: BracketProfile = fold_tokens(0, &tokens, &AxisCtx::new(text));
assert_eq!(brackets.unpaired_opens, [0, 2, 2]);
let positions: Vec<usize> = unpaired(&tokens).map(|i| tokens[i].start()).collect();
assert_eq!(positions, [0, 11, 46, 66]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> brackets = trex.axes.stress(path="export.json", unpaired=True).unpaired
>>> brackets.count, [(kind.kind, kind.unmet_opens) for kind in brackets.kinds]
(4, [('()', 0), ('[]', 2), ('{}', 2)])
>>> [(frame.offset, frame.text) for frame in brackets.at]
[(0, '{'), (11, '['), (46, '{'), (66, '[')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $unpaired = (Measure-TrexStress -Path ./export.json -Unpaired).Unpaired
PS> $unpaired.Kinds | Format-Table Kind, Opens, Closes, UnpairedOpens, UnmetOpens

Kind Opens Closes UnpairedOpens UnmetOpens
---- ----- ------ ------------- ----------
()       0      0             0          0
[]       3      1             2          2
{}       3      1             2          2

PS> $unpaired.At.Offset
0
11
46
66
```
{{< /tab >}}
{{< /tabs >}}

| Column | Meaning |
|---|---|
| `opens`, `closes` | The number of opening and closing brackets of this kind. |
| `unpaired opens`, `unpaired closes` | The brackets without a partner. |
| `unmet closes`, `unmet opens` | The brackets without a partner, if the other two kinds are ignored. |

The two unpaired columns also count a bracket that crosses another pair. In `( [ ) ]`, both round brackets are unpaired, but none
is unmet. So the unmet columns show which kind is missing, and the list of positions shows where to look.

A bracket without a partner adds no depth. The `max depth` of a damaged file is too small.

## Indentation

Some formats use spaces and not brackets for the levels. In this file, the last two lines have five spaces, and four would be
correct:

```console
$ cat ports.yaml
server:
  host: example.com
  ports:
     - 80
     - 443
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex stress ports.yaml --indentation
trex stress: 58 bytes, 13 tokens, max depth 0, 0 peak(s), 0 fracture(s)
  peak load: 0 (depth 0, strain 0)
  indentation: 5 lines, 0 blank, 4 indented, 0 with tabs, 0 mixed
    step 1 bytes, widest 5 (5 steps), rise 5, fall 0
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::nesting::IndentProfile;

let text = b"server:
  host: example.com
  ports:
     - 80
     - 443
";
let lines = IndentProfile::of_lines(text, 0, text.len());
assert_eq!((lines.indented, lines.step, lines.widest), (4, 1, 5));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> lines = trex.axes.stress(path="ports.yaml", indentation=True).indentation
>>> lines.indented, lines.step, lines.widest
(4, 1, 5)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexStress -Path ./ports.yaml -Indentation).Indentation | Format-List Indented, Step, Widest

Indented : 4
Step     : 1
Widest   : 5
```
{{< /tab >}}
{{< /tabs >}}

| In the report | Meaning |
|---|---|
| `4 indented` | The number of lines that start with spaces or tabs. |
| `with tabs`, `mixed` | Lines that are indented with tabs, and lines with both tabs and spaces. |
| `step 1 bytes` | The largest number that divides every indentation. |
| `widest 5` | The largest indentation. |
| `rise 5`, `fall 0` | The sum of all increases, and of all decreases, from one line to the next. |

The indentations here are 2 and 5, so the step is 1. With four spaces in the last two lines, the step would be 2. A step of 1 is
a sign that one line does not fit the others.

## Measure each line

`--grain super --layer line` measures each line. It shows that line 2 is the deepest one:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex stress total.js --grain super --layer line
trex stress (super grain, line layer): 81 bytes, 29 tokens, 3 supertokens, max depth 5, 4 peak(s), 1 fracture(s)
  peak load: 53 (depth 4, strain 7)
  each supertoken over its tile (tokens, deepest and mean depth), every 1 of 3:
    @     0  function total n=6    d=  1 mean= 0.17
    @    25  return round(s n=22   d=  5 mean= 2.77
    @    79  }              n=1    d=  0 mean= 0.00
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"function total(cart) {
  return round(sum(cart.items.map(item => tax(item))));
}
";
let tokens = trex::tokutil::lex_sig(text);
let field = trex::stress::analyze(&tokens, text);
let mut deepest = [0; 3];
for (token, frame) in tokens.iter().zip(&field.frames) {
    let line = text[..token.start()].iter().filter(|&&byte| byte == b'\n').count();
    deepest[line] = frame.depth.max(deepest[line]);
}
assert_eq!(deepest, [1, 5, 0]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for unit in trex.axes.stress(path="total.js", grain="super", layer="line").supertokens:
...     print(unit.tokens, unit.max_depth, round(unit.mean_depth, 2), unit.text)
6 1 0.17 function total(cart) {
22 5 2.77 return round(sum(cart.items.map(item => tax(item))));
1 0 0.0 }
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexStress -Path ./total.js -Grain Super -Layer Line).Supertokens | Format-Table Tokens, MaxDepth, MeanDepth, Text

Tokens MaxDepth MeanDepth Text
------ -------- --------- ----
     6        1      0.17 function total(cart) {
    22        5      2.77 return round(sum(cart.items.map(item => tax(item))));
     1        0      0.00 }
```
{{< /tab >}}
{{< /tabs >}}

`n` is the number of tokens in the line, `d` the largest depth, and `mean` the average depth.
[The units of `--grain super`](../../cli/axis-commands/#the-units-of---grain-super) lists the other units, and explains
`every 1 of 3`.

## Options

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--field` | `detail=True` | `-Detail` | Adds every token. |
| `--peaks`, `--fractures` | `peaks`, `fractures` | `Peaks`, `Fractures` | Python and PowerShell always return them. |
| `--peak-min-depth D` | `peak_min_depth=` | `-PeakMinDepth` | The smallest depth of a peak. |
| `--fracture-min-depth D` | `fracture_min_depth=` | `-FractureMinDepth` | The smallest depth of a fracture. |
| `--unpaired` | `unpaired=True` | `-Unpaired` | Adds the brackets without a partner. |
| `--indentation` | `indentation=True` | `-Indentation` | Adds the indentation of the lines. |

[Axis commands](../../cli/axis-commands/) has the options that most axes have.

## Fields of the report

The names in PowerShell are the same in Pascal case, such as `MaxDepth`:

| Field | Contents |
|---|---|
| `tokens`, `max_depth` | The number of tokens, and the largest depth. |
| `peak_load` | The token with the largest load. |
| `peaks`, `fractures`, `frames` | One item for each token: `offset`, `text`, `depth`, `strain` and `load`. |
| `supertokens` | One item for each unit: `offset`, `text`, `tokens`, `max_depth` and `mean_depth`. |
| `indentation` | `lines`, `blank`, `indented`, `tabbed`, `mixed`, `step`, `widest`, `deepest`, `width_sum`, `rise` and `fall`. |
| `unpaired` | `count` (the brackets without a partner), `brackets` (all brackets), `kinds` and `at`. |
| Each item of `kinds` | `kind`, `opens`, `closes`, `unpaired_opens`, `unpaired_closes`, `unmet_opens` and `unmet_closes`. |

- `deepest` is the number of steps in the largest indentation, and `width_sum` is the sum of all indentations.
- `at` has one item for each bracket without a partner, with the same fields as `peaks`.
- With `indentation` or `unpaired`, each item of `supertokens` also has `lines`, `indented` and `widest`, or `unpaired`.

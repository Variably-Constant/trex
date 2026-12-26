---
title: Shape axis
linkTitle: Shape
weight: 30
---

The shape axis compares the form of tokens and lines, and ignores their text. The rows `apples,12,1.25` and `pears,1200,0.75`
have the same form: a word, a comma, a number, a comma and a number.

Use it to find a table inside a text, all rows with one form, or a line that is different from the others:

```console
$ cat stock.csv
item,count,price
apples,12,1.25
pears,1200,0.75
plums,7,12.50
figs,450,3.00
dates,3,9.10
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex shape stock.csv
trex shape: 89 bytes, 30 tokens, 1 template region(s), 4 change-point(s)
  dominant shape-period: 5 tokens  (strength 0.80)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"item,count,price
apples,12,1.25
pears,1200,0.75
plums,7,12.50
figs,450,3.00
dates,3,9.10
";
let field = trex::shape::analyze_bytes(text);
let strongest = field.frames.iter().max_by(|a, b| a.period_strength.total_cmp(&b.period_strength)).expect("a token");
assert_eq!((field.n_tokens, strongest.period), (30, 5));
assert_eq!((strongest.period_strength * 100.0).round(), 80.0);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> report = trex.axes.shape(path="stock.csv")
>>> report.tokens, report.dominant_period, round(report.dominant_strength, 2)
(30, 5, 0.8)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Measure-TrexShape -Path ./stock.csv | Format-List Tokens, DominantPeriod, DominantStrength, Regions, ChangePoints

Tokens           : 30
DominantPeriod   : 5
DominantStrength : 0.8
Regions          : {at 53, 35 long, period 5}
ChangePoints     : {4, 17, 27, 62}
```
{{< /tab >}}
{{< /tabs >}}

## Read the report

| In the report | Meaning |
|---|---|
| `30 tokens` | The number of words, numbers and signs. |
| `dominant shape-period: 5 tokens` | The form repeats after five tokens, because each row has five tokens. |
| `strength 0.80` | 80 percent of the tokens have the same form as the token five places before them. |
| `1 template region(s)` | The [part of the file that repeats like a table](#find-a-table). |
| `4 change-point(s)` | The [places where a new form starts](#find-a-new-form). |

A text without a repeated form has the period `none`.

### The form of each token

`--classes` prints the form of each token as a code:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex shape stock.csv --classes --limit 8
trex shape: 89 bytes, 30 tokens, 1 template region(s), 4 change-point(s)
  dominant shape-period: 5 tokens  (strength 0.80)
  per-token (token -> class | period | strength | novelty):
    item           cls=00010005 per=0   str=0.00 nov=1.00
    ,              cls=0008002c per=0   str=0.00 nov=1.00
    count          cls=00010000 per=0   str=0.00 nov=1.00
    ,              cls=0008002c per=0   str=0.00 nov=1.00
    price          cls=00010000 per=0   str=0.00 nov=1.00
    apples         cls=00010000 per=0   str=0.00 nov=1.00
    ,              cls=0008002c per=0   str=0.00 nov=1.00
    12             cls=00000000 per=0   str=0.00 nov=1.00
    ... (+22 more tokens; raise --limit)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let field = trex::shape::analyze_bytes(b"item,count,price
apples,12,1.25
");
let codes: Vec<String> = field.frames[..3].iter().map(|frame| format!("{:08x}", frame.class)).collect();
assert_eq!(codes, ["00010005", "0008002c", "00010000"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.shape(path="stock.csv", detail=True)
>>> [(frame.text, f"{frame.class_:08x}", frame.novelty) for frame in report.frames[:3]]
[('item', '00010005', 1.0), (',', '0008002c', 1.0), ('count', '00010000', 1.0)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $frames = (Measure-TrexShape -Path ./stock.csv -Detail).Frames
PS> $frames | Select-Object -First 3 | ForEach-Object { '{0} {1:x8}' -f $_.Text, $_.Class }
item 00010005
, 0008002c
count 00010000
```
{{< /tab >}}
{{< /tabs >}}

| Code | Form |
|---|---|
| `00000000` | A number. |
| `00010005` | A word of up to four letters. |
| `00010000` | A longer word in small letters. |
| `00010001` | A word such as `Server`. |
| `00010002`, `00010003`, `00010004` | A name such as `user_id`, `userId` and `MAX_SIZE`. |
| `0008002c` | A comma. The last four digits are the code of the sign. |

Other kinds of tokens, such as times and quoted texts, have other codes.

| Column | Meaning |
|---|---|
| `per`, `str` | The period at this token and its strength. They are 0 until TREX has read several rows. |
| `nov` | 1.00 if the last three forms are in this order for the first time. It is 0.50 for the second time, and then becomes smaller. |

## Find a table

`--period` prints each part of the file that repeats like a table:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex shape stock.csv --period
trex shape: 89 bytes, 30 tokens, 1 template region(s), 4 change-point(s)
  dominant shape-period: 5 tokens  (strength 0.80)
  template regions (byte span -> shape-period):
    [      53..88      ] period 5    ,7,12.50 figs,450,3.00 dates
$ trex shape stock.csv --period --template-strength 0.9
trex shape: 89 bytes, 30 tokens, 0 template region(s), 4 change-point(s)
  dominant shape-period: 5 tokens  (strength 0.80)
  template regions (byte span -> shape-period):
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::shape::{ShapeConfig, analyze_with};

let text = b"item,count,price
apples,12,1.25
pears,1200,0.75
plums,7,12.50
figs,450,3.00
dates,3,9.10
";
let tokens = trex::tokutil::lex_sig(text);
assert_eq!(analyze_with(&tokens, text, &ShapeConfig::default()).shape_regions(&tokens), [(53, 88, 5)]);

let config = ShapeConfig { template_strength: 0.9, ..ShapeConfig::default() };
assert!(analyze_with(&tokens, text, &config).shape_regions(&tokens).is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(region.offset, region.length, region.period) for region in trex.axes.shape(path="stock.csv").regions]
[(53, 35, 5)]
>>> trex.axes.shape(path="stock.csv", template_strength=0.9).regions
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexShape -Path ./stock.csv).Regions | Format-Table Offset, Length, Period

Offset Length Period
------ ------ ------
    53     35      5

PS> (Measure-TrexShape -Path ./stock.csv -TemplateStrength 0.9).Regions.Count
0
```
{{< /tab >}}
{{< /tabs >}}

The numbers in brackets are the start and the end of the part. It starts in the fourth row, because TREX must read several rows
before it finds the period. [`trex spectral --classify`](../spectral/#kinds-of-text) prints the complete table, and
[Find tables](../../../how-to/pull-out-data/find-tables/) uses it.

`--template-strength` is the smallest strength of a table. The default is 0.6. Use a higher number to find only very regular
tables. It must not be higher than the strength in the report, which is 0.80 here.

## Find a new form

`--segment` prints the places where three forms are in a new order:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex shape stock.csv --segment
trex shape: 89 bytes, 30 tokens, 1 template region(s), 4 change-point(s)
  dominant shape-period: 5 tokens  (strength 0.80)
  shape change-points (4):  4 17 27 62
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"item,count,price
apples,12,1.25
pears,1200,0.75
plums,7,12.50
figs,450,3.00
dates,3,9.10
";
assert_eq!(trex::shape::analyze_bytes(text).boundaries, [4, 17, 27, 62]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.axes.shape(path="stock.csv").change_points
[4, 17, 27, 62]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexShape -Path ./stock.csv).ChangePoints -join ' '
4 17 27 62
```
{{< /tab >}}
{{< /tabs >}}

| Position | What is new |
|---|---|
| 4 | The start of the file. Every form is new there. |
| 17 | `apples`, the first word after the header. |
| 27 | `1.25`, the first number after a number and a comma. |
| 62 | `figs`, the first short word in a row. |

There are at least four tokens between two places. `--record shape` divides a text at these places. See
[Record units](../../records/record-units/).

## Compare the words and not only their form

All words in this file are written in capital letters, so they have the same form. The period is 1:

```console
$ cat calls.txt
GET PUT GET DEL
GET PUT GET DEL
GET PUT GET DEL
GET PUT GET DEL
GET PUT GET DEL
GET PUT GET DEL
```

With `--group`, two tokens have the same form if they are equal under a [rule of the orbit axis](../orbit/#rules). The rule
`identity` compares the exact words, and finds the four calls that repeat:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex shape calls.txt
trex shape: 96 bytes, 24 tokens, 1 template region(s), 1 change-point(s)
  dominant shape-period: 1 tokens  (strength 1.00)
$ trex shape calls.txt --group identity
trex shape: 96 bytes, 24 tokens, 1 template region(s), 2 change-point(s)
  dominant shape-period: 4 tokens  (strength 1.00)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::orbit::OrbitGroup;

let text = "GET PUT GET DEL\n".repeat(6);
let by_form = trex::shape::analyze_bytes(text.as_bytes());
let by_word = trex::shape::analyze_bytes_over(text.as_bytes(), OrbitGroup::Identity);
let last = |field: &trex::shape::ShapeField| field.frames.last().map(|frame| frame.period);
assert_eq!((last(&by_form), last(&by_word)), (Some(1), Some(4)));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.axes.shape(path="calls.txt").dominant_period
1
>>> trex.axes.shape(path="calls.txt", group="identity").dominant_period
4
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexShape -Path ./calls.txt).DominantPeriod
1

PS> (Measure-TrexShape -Path ./calls.txt -Group identity).DominantPeriod
4
```
{{< /tab >}}
{{< /tabs >}}

## Conditions in a pattern

### Rows with one form

`#"W,N,N"` matches a word, a comma, a number, a comma and a number. It finds each row and not the header:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '#"W,N,N"' stock.csv -H
stock.csv:2:1: "apples,12,1.25"
stock.csv:3:1: "pears,1200,0.75"
stock.csv:4:1: "plums,7,12.50"
stock.csv:5:1: "figs,450,3.00"
stock.csv:6:1: "dates,3,9.10"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "item,count,price
apples,12,1.25
pears,1200,0.75
plums,7,12.50
figs,450,3.00
dates,3,9.10
";
let row = trex::parse(r##"#"W,N,N""##).expect("valid pattern");
let rows: Vec<&str> = trex::scan(&row, text.as_bytes()).iter().map(|span| &text[span.range()]).collect();
assert_eq!(rows, ["apples,12,1.25", "pears,1200,0.75", "plums,7,12.50", "figs,450,3.00", "dates,3,9.10"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern('#"W,N,N"').scan(trex.read("stock.csv"))]
['apples,12,1.25', 'pears,1200,0.75', 'plums,7,12.50', 'figs,450,3.00', 'dates,3,9.10']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '#"W,N,N"' -Path ./stock.csv -Raw
apples,12,1.25
pears,1200,0.75
plums,7,12.50
figs,450,3.00
dates,3,9.10
```
{{< /tab >}}
{{< /tabs >}}

| In the quotes | Matches |
|---|---|
| `W` | A word. |
| `N` | A number. |
| `.` | One token of any kind. |
| Another sign | The sign itself. |

### Lines with a rare form

`@shape:rare` allows only tokens in a line whose form is rare:

```console
$ cat app.log
2026-03-02 09:00:01 GET /cart 200
2026-03-02 09:00:02 GET /cart 200
2026-03-02 09:00:04 GET /login 200
2026-03-02 09:00:05 disk almost full
2026-03-02 09:00:07 GET /cart 500
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '^ @shape:rare .*? $ .' app.log -H
app.log:4:1: "2026-03-02 09:00:05 disk almost full"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 09:00:01 GET /cart 200
2026-03-02 09:00:02 GET /cart 200
2026-03-02 09:00:04 GET /login 200
2026-03-02 09:00:05 disk almost full
2026-03-02 09:00:07 GET /cart 500
";
let rare = trex::parse(r"^ @shape:rare .*? $ .").expect("valid pattern");
let lines: Vec<&str> = trex::scan(&rare, log.as_bytes()).iter().map(|span| &log[span.range()]).collect();
assert_eq!(lines, ["2026-03-02 09:00:05 disk almost full"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> rare = trex.Pattern(r"^ @shape:rare .*? $ .", tokens=True)
>>> [m.text for m in rare.scan(trex.read("app.log"))]
['2026-03-02 09:00:05 disk almost full']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $rare = New-TrexPattern '^ @shape:rare .*? $ .' -Tokens
PS> Select-TrexMatch $rare -Path ./app.log -Raw
2026-03-02 09:00:05 disk almost full
```
{{< /tab >}}
{{< /tabs >}}

| Condition | A form is rare |
|---|---|
| `@shape:rare` | If it has fewer lines than the average form. |
| `@shape:rare<5` | If it has fewer than five lines. |
| `@shape:rare<1%` | If it has less than one percent of the lines. |

`trex templates` prints the number of lines of each form. Choose a limit between the rare forms and the usual ones:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex templates app.log
4  <timestamp> GET <path> <number>
1  2026-03-02 09:00:05 disk almost full
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02 09:00:01 GET /cart 200
2026-03-02 09:00:02 GET /cart 200
2026-03-02 09:00:04 GET /login 200
2026-03-02 09:00:05 disk almost full
2026-03-02 09:00:07 GET /cart 500
";
let forms = trex::templates::Mining::mine(log).templates;
let counts: Vec<_> = forms.iter().map(|form| form.count()).collect();
assert_eq!(counts, [4, 1]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for form in trex.templates(path="app.log"):
...     print(form["count"], form["readable"])
4 <timestamp> GET <path> <number>
1 2026-03-02 09:00:05 disk almost full
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexRecordShape -Path ./app.log | Select-Object Count, Readable

Count Readable
----- --------
    4 <timestamp> GET <path> <number>
    1 2026-03-02 09:00:05 disk almost full
```
{{< /tab >}}
{{< /tabs >}}

[Find rare lines](../../../how-to/work-with-logs/find-rare-lines-and-out-of-order-times/) explains this search with a longer log.

## Measure each unit

`--grain super` prints the forms in each [unit](../units/), which is one row here. The first four forms are in the list, and `(+1)`
counts the others:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex shape stock.csv --grain super
trex shape (super grain): 89 bytes, 30 tokens, 6 supertokens, 1 template region(s), 4 change-point(s)
  dominant shape-period: 5 tokens  (strength 0.80)
  each supertoken over its tile (tokens, their shape classes in order), every 1 of 6:
    @     0  item,count,pri n=5    00010005 0008002c 00010000 0008002c (+1)
    @    17  apples,12,1.25 n=5    00010000 0008002c 00000000 0008002c (+1)
    @    32  pears,1200,0.7 n=5    00010000 0008002c 00000000 0008002c (+1)
    @    48  plums,7,12.50  n=5    00010000 0008002c 00000000 0008002c (+1)
    @    62  figs,450,3.00  n=5    00010005 0008002c 00000000 0008002c (+1)
    @    76  dates,3,9.10   n=5    00010000 0008002c 00000000 0008002c (+1)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::profile::{AxisCtx, ShapeProfile, fold_tiles};

let text = b"item,count,price
apples,12,1.25
pears,1200,0.75
";
let tokens = trex::lexer::lex(text);
let units = trex::supertoken::supertokens_from(&tokens, text);
let rows: Vec<ShapeProfile> = fold_tiles(&units, &tokens, text.len(), &AxisCtx::new(text));
assert_eq!(rows.len(), 3);
assert_ne!(rows[0].silhouette, rows[1].silhouette);
assert_eq!(rows[1].silhouette, rows[2].silhouette);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> rows = trex.axes.shape(path="stock.csv", grain="super").supertokens
>>> [row.text for row in rows if row.classes == rows[1].classes]
['apples,12,1.25', 'pears,1200,0.75', 'plums,7,12.50', 'dates,3,9.10']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $rows = (Measure-TrexShape -Path ./stock.csv -Grain Super).Supertokens
PS> $rows | Group-Object { $_.Classes -join ' ' } | Format-Table Count, @{ Name = 'First'; Expression = { $_.Group[0].Text } }

Count First
----- -----
    4 apples,12,1.25
    1 figs,450,3.00
    1 item,count,price
```
{{< /tab >}}
{{< /tabs >}}

The form of the row of `figs` is different from the row of `apples`, because `figs` is a short word.
[The units of `--grain super`](../../cli/axis-commands/#the-units-of---grain-super) lists the other units, and explains
`every 1 of 6`.

## Options

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--classes` | `detail=True` | `-Detail` | Adds the form of every token. |
| `--period` | `regions` | `Regions` | The parts like a table. Python and PowerShell always return them. |
| `--template-strength S` | `template_strength=` | `-TemplateStrength` | The smallest strength of a table. |
| `--segment` | `change_points` | `ChangePoints` | The places with a new form. Python and PowerShell always return them. |
| `--group RULE` | `group=` | `-Group` | Compares the tokens under a rule. |
| `--json` | `to_dict()` | `ConvertTo-Json` | The complete report as JSON. |

[Axis commands](../../cli/axis-commands/) has the options that most axes have.

## Fields of the report

The names in PowerShell are the same in Pascal case, such as `DominantPeriod`:

| Field | Contents |
|---|---|
| `tokens`, `group` | The number of tokens, and the rule. |
| `dominant_period`, `dominant_strength` | The period with the highest strength, and this strength. |
| `regions` | One item for each part like a table: `offset`, `length` and `period`. |
| `change_points` | The positions with a new form. |
| `frames` | One item for each token: `offset`, `text`, `class_`, `period`, `period_strength` and `novelty`. |
| `supertokens` | One item for each unit: `offset`, `text` and `classes`. |

In PowerShell, `class_` is `Class`.

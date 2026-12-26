---
title: Marked values
linkTitle: Marked values
weight: 3
---

A mark is `{name:value}` around a value in an example line. TREX then writes a pattern that saves this value in all lines:

```console
$ cat orders.log
09:14 order 4410 paid by anna@example.com
09:15 order 4411 failed
09:17 order 4412 paid by ben@example.com
09:21 order 4413 failed
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex infer --mark '09:14 order {id:4410} {state:paid} by {who:anna@example.com}' -f orders.log
pattern  ^ \T "order" (\N):id (\W):state "by" (\E):who ~<($ .) | ^ \T "order" (\N):id "failed" ~<($ .)
format   ${id}\t${state}\t${who}

shape  lines  reads
1      1 3    id state who marked
2      2 4    id by the literals of shape 1; no state who

line  shape  id    state  who               text
1     1      4410  paid   anna@example.com  09:14 order 4410 paid by anna@example.com
2     2      4411  -      -                 09:15 order 4411 failed
3     1      4412  paid   ben@example.com   09:17 order 4412 paid by ben@example.com
4     2      4413  -      -                 09:21 order 4413 failed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::infer::build::{Mint, Spec, Value, build};

let marked = trex::infer::marks::parse_lines("09:14 order {id:4410} {state:paid} by {who:anna@example.com}").expect("valid marks");
let lines = ["09:15 order 4411 failed".to_string(), "09:17 order 4412 paid by ben@example.com".to_string()];
let shapes = trex::ShapeSet::new();
let spec = Spec { lines: &lines, marked: &marked, hints: &[], counters: &[], shapes: &shapes, unanchored: false, mint: Mint::Inline };
let built = build(&spec).expect("a pattern");
let last: Vec<String> = built.rows[2].values.iter().flatten().map(Value::joined).collect();
assert_eq!(last, ["4412", "paid", "ben@example.com"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> lines = open("orders.log").read().splitlines()
>>> built = trex.infer(lines, marked=["09:14 order {id:4410} {state:paid} by {who:anna@example.com}"])
>>> for row in built.rows:
...     print(row["values"])
{'id': '4410', 'state': 'paid', 'who': 'anna@example.com'}
{'id': '4411', 'state': None, 'who': None}
{'id': '4412', 'state': 'paid', 'who': 'ben@example.com'}
{'id': '4413', 'state': None, 'who': None}
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $built = Get-Content -Path ./orders.log | ConvertTo-TrexPattern -Marked '09:14 order {id:4410} {state:paid} by {who:anna@example.com}'
PS> Get-Content -Path ./orders.log | ConvertFrom-TrexText $built

id   state who
--   ----- ---
4410 paid  anna@example.com
4411
4412 paid  ben@example.com
4413
```
{{< /tab >}}
{{< /tabs >}}

The output has the pattern, a [report template](../../matching/report-templates/) with all names, the forms of the lines, and
the values from each line. The marked line is the first one in the list.

Lines 2 and 4 have another form, without `by` and an address. TREX finds the `id` there, because the word before it is the
same. The example does not show where the state is in this form, so `state` is empty. Mark a line of this form too:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex infer --mark '09:14 order {id:4410} {state:paid} by {who:anna@example.com}' --mark '09:15 order {id:4411} {state:failed}' -f orders.log --pattern
^ \T "order" (\N):id (\W):state "by" (\E):who ~<($ .) | ^ \T "order" (\N):id (\W):state ~<($ .)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::infer::build::{Mint, Spec, Value, build};
use trex::infer::marks::parse_lines;

let marked = parse_lines(
    "09:14 order {id:4410} {state:paid} by {who:anna@example.com}\n09:15 order {id:4411} {state:failed}",
)
.expect("valid marks");
let lines = ["09:17 order 4412 paid by ben@example.com".to_string(), "09:21 order 4413 failed".to_string()];
let shapes = trex::ShapeSet::new();
let spec = Spec { lines: &lines, marked: &marked, hints: &[], counters: &[], shapes: &shapes, unanchored: false, mint: Mint::Inline };
let built = build(&spec).expect("a pattern");
let states: Vec<String> = built.rows.iter().flat_map(|row| &row.values[1]).map(Value::joined).collect();
assert_eq!(states, ["paid", "failed", "paid", "failed"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> marks = ["09:14 order {id:4410} {state:paid} by {who:anna@example.com}", "09:15 order {id:4411} {state:failed}"]
>>> print(trex.infer(lines, marked=marks).pattern)
^ \T "order" (\N):id (\W):state "by" (\E):who ~<($ .) | ^ \T "order" (\N):id (\W):state ~<($ .)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $marks = '09:14 order {id:4410} {state:paid} by {who:anna@example.com}', '09:15 order {id:4411} {state:failed}'
PS> Get-Content -Path ./orders.log | ConvertFrom-TrexText -Marked $marks

id   state  who
--   -----  ---
4410 paid   anna@example.com
4411 failed
4412 paid   ben@example.com
4413 failed
```
{{< /tab >}}
{{< /tabs >}}

Give at least two lines of each form. With one line, TREX cannot find out which words change, and the pattern has a text
such as `"09:15"` in place of `\T`.

## Ways to mark

| Way | Command line | Python | PowerShell |
|---|---|---|---|
| A marked copy of a line | `--mark LINE` | `marked=[LINE]` | `-Marked LINE` |
| A file with marked lines | `--marks FILE` | | |
| Marks in the example lines | `--marked` | `marks_in_lines=True` | `-MarksInLines` |
| The name with one of its values | `--field id=4410` | `fields={"id": "4410"}` | `-Field @{ id = '4410' }` |

## Forms of a mark

| Mark | Meaning |
|---|---|
| `{id:4410}` | The value is saved as `id`. |
| `{[int]id:4410}` | The same with a type. In PowerShell, the value is then a number. |
| `https://{host:example.com}/a` | A part of a token, here the host of an address. |
| `{ip:10.0.0.1} via {ip:10.0.0.2}` | A [list](../lists-and-records/#lists) of values. |
| `{page:{n:1} of {all:3}}` | A [value with parts](../lists-and-records/#values-with-parts). |
| `{Name*:Eva Lind}` | The first value of a [record](../lists-and-records/#records-of-several-lines). |

The marks are the same as in the templates of `ConvertFrom-String` in PowerShell. A type is one of `int`, `long`, `double`,
`decimal`, `bool`, `char`, `string`, `datetime`, `timespan`, `guid`, `version`, `ipaddress`, `mailaddress` and `uri`.

## How a value is written in the pattern

| Values | In the pattern | Example |
|---|---|---|
| Tokens of one kind | The kind. | `(\N):id` |
| Words with equal letters and a fixed number of digits | Their characters. | `` (`KB[0-9]{7}`):update `` |
| Values that fit one of the [names that TREX has](../../pattern-files/shipped-names/) | The name. | `(\{cve}):id` |
| Values with a different number of words, at the end of a line | The rest of the line. | `(.*? $ .):note` |
| A value that some lines do not have | The value with `?`. | `(\N)?:port` |
| A value that occurs a second time in each line | [`=name`](../../pattern-syntax/saved-names/) in the second place. | `=tag` |

- `--no-mint` writes only the kind, and `--mint-shapes` declares the characters as a [shape](../../pattern-files/shapes/).
- `--not LINE` gives a line that the pattern must not match, as for [examples](../from-examples/#examples-that-must-not-match).
- A line `suggest` in the output gives a name that also fits, such as `\{log_level}` for `ERROR` and `WARN`.
- With `--lib`, the pattern can use the names of your own [pattern files](../../pattern-files/).

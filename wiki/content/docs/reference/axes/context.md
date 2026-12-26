---
title: Context axis
linkTitle: Context
weight: 100
---

A number is unusual only in comparison with other numbers. The context axis shows which tokens TREX compares a number with,
such as the tokens before it or the earlier values of the same name.

Use it to choose a condition such as `\N{>+1:name}`, or to find out why such a condition did not match.

```console
$ cat worker.log
worker a rows=100 bytes=5000000
worker b rows=120 bytes=5200000
worker a rows=90 bytes=4900000
worker b rows=12000 bytes=5100000
```

For `bytes`, 5000000 is a normal value. For `rows`, 12000 is unusual:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\N{>+1}' worker.log -H
worker.log:1:25: "5000000"
worker.log:2:25: "5200000"
worker.log:3:24: "4900000"
worker.log:4:15: "12000"
worker.log:4:27: "5100000"
$ trex scan '\W:name "=" \N{>+1:name}' worker.log -H
worker.log:4:10: "rows=12000"  captures: name="rows"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "worker a rows=100 bytes=5000000
worker b rows=120 bytes=5200000
worker a rows=90 bytes=4900000
worker b rows=12000 bytes=5100000
";
let found = |pattern: &str| -> Vec<&str> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, log.as_bytes()).iter().map(|span| &log[span.range()]).collect()
};
assert_eq!(found(r"\N{>+1}"), ["5000000", "5200000", "4900000", "12000", "5100000"]);
assert_eq!(found(r#"\W:name "=" \N{>+1:name}"#), ["rows=12000"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = trex.read("worker.log")
>>> [m.text for m in trex.Pattern(r"\N{>+1}").scan(log)]
['5000000', '5200000', '4900000', '12000', '5100000']
>>> [m.text for m in trex.Pattern(r'\W:name "=" \N{>+1:name}').scan(log)]
['rows=12000']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\N{>+1}' -Path ./worker.log -Raw
5000000
5200000
4900000
12000
5100000

PS> Select-TrexMatch '\W:name "=" \N{>+1:name}' -Path ./worker.log -Raw
rows=12000
```
{{< /tab >}}
{{< /tabs >}}

The first pattern compares each number with the 32 tokens before it, so it finds every `bytes` value. The second pattern
compares a number with the earlier values of the same name.

## The contexts

| Context | The number is compared with | In a pattern |
|---|---|---|
| `window` | The 32 tokens before it. This is the default. | `\N{>+1}` |
| `key` | The earlier values of the same name. | `\W:name "=" \N{>+1:name}` |
| `phase` | The values in the same column of earlier records. | `\N{>+1:phase}` |
| `regime` | The tokens since the kind of the text changed. | `\N{>+1:regime}` |
| `enclosing` | The words before the brackets around it. | `\N{>+1:enclosing}` |
| `echo` | The earlier tokens with the same text. | `\N{>+1:echo}` |
| `unit` | The tokens of its own [unit](../units/), such as a line. | Not available |
| `units` | The tokens of the last 8 units. | Not available |

Use `key` for a text with names and values, and `phase` for a table. A `window` also has words. A word counts with the
[size of its text](../magnitude/), so the window is useful only where most tokens are numbers.

## See the context of a token

`--field` prints every token with its context, and `--fold key` chooses the context:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex context worker.log --fold key --field --limit 11
trex context (key fold): 129 bytes, 32 tokens, 4 supertokens
  record period: 8 tokens (live periods 8, 16, 11, 3, 5, 13)
  alignment: regime 0.00, shape 0.50, seam 0.75 of supertokens at their role's usual offset
  per-token context, the values each one's key was bound to before:
    @     0  worker         over 0
    @     7  a              over 0
    @     9  rows           over 0
    @    13  =              over 0
    @    14  100            over 0
    @    18  bytes          over 0
    @    23  =              over 0
    @    24  5000000        over 0
    @    32  worker         over 0
    @    39  b              over 0
    @    41  rows           over 1
        magnitude: mean 2.00, spread 0.00, max 2.00
        stress: mean 0.00, max 0
        spectral: entropy 0.58, period 0, strength 0.00
        echo: novel 1, echoed 0
        observation: causal 0.53, anticausal 0.71, centered 0.69, disagreement 0.18, disagreement max 0.18, contested 0
        seam: forward 0.92, backward 1.00, strength 1.81, strength max 1.81, cuts 1
        flow: slope 0.50, rising 1, falling 0, steady 0, momentum 1, reversals 0
    ... (+21 more tokens; raise --limit)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::context::{ContextConfig, Contexts, Fold};

let log = b"worker a rows=100 bytes=5000000
worker b rows=120 bytes=5200000
worker a rows=90 bytes=4900000
worker b rows=12000 bytes=5100000
";
let tokens = trex::lexer::lex(log);
let contexts = Contexts::read(&tokens, log, &ContextConfig::default());
let last = tokens.iter().rposition(|t| &log[t.span()] == b"rows").expect("the last name rows");
let earlier = contexts.at(Fold::Key, last).magnitude;
assert_eq!(earlier.count, 3);
assert!((earlier.mean() - 2.01).abs() < 0.01);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.context(log, fold="key", detail=True)
>>> for frame in report.frames:
...     if frame.text == "rows" and frame.over:
...         print(frame.offset, frame.over, round(frame.magnitude.mean, 2))
41 1 2.0
73 2 2.04
104 3 2.01
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $frames = (Measure-TrexContext -Path ./worker.log -Fold Key -Detail).Frames
PS> $frames | Where-Object { $_.Over -and $_.Text -eq 'rows' } | Format-Table Offset, Over, @{ Name = 'Mean'; Expression = { $_.Magnitude.Mean } }

Offset Over Mean
------ ---- ----
    41    1 2.00
    73    2 2.04
   104    3 2.01
```
{{< /tab >}}
{{< /tabs >}}

| In the report | Meaning |
|---|---|
| `over 1` | The number of tokens in the context. |
| `over 0` | There is nothing to compare with, so a condition with this context matches nothing here. |
| `mean 2.00` | The average power of ten: 2.00 is 100. |
| `spread` | How much the powers of ten differ, as a standard deviation. |
| `max` | The largest power of ten. |
| `stress`, `spectral` and the other lines | The same tokens, measured by the other axes. The page of each axis explains its values. |

### Choose the number in the condition

In the last line of the file, the earlier values of `rows` are 100, 120 and 90. Their average power of ten is 2.01. The number
12000 has the power of ten 4.08, which is 2.07 higher:

| Condition | Result for 12000 |
|---|---|
| `\N{>+1:name}` | A match, because 2.07 is more than 1. |
| `\N{>+2:name}` | A match, because 2.07 is more than 2. |
| `\N{>+3:name}` | No match. |

`+1` means ten times as large, `+2` a hundred times, and `+0.3` two times. Start with `+1`. If the pattern finds normal values,
use a larger number.

`\N{>+2s:name}` counts in standard deviations, so it adapts to values that change a lot. For values that are almost equal, such
as 100, 101 and 100, it also finds very small differences. Use the form without `s` for them.

## Columns of a record

Each line of `worker.log` has the same form of 8 tokens. TREX finds this record by itself and numbers its tokens from 0.
`--period` prints the number of each token:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex context worker.log --period --limit 9
trex context (window fold): 129 bytes, 32 tokens, 4 supertokens
  record period: 8 tokens (live periods 8, 16, 11, 3, 5, 13)
  alignment: regime 0.00, shape 0.50, seam 0.75 of supertokens at their role's usual offset
  per-token column of the record period:
    @     0  worker           0
    @     7  a                1
    @     9  rows             2
    @    13  =                3
    @    14  100              4
    @    18  bytes            5
    @    23  =                6
    @    24  5000000          7
    @    32  worker           0
    ... (+23 more tokens; raise --limit)
$ trex scan '@phase:4 \N' worker.log -H
worker.log:1:15: "100"
worker.log:2:15: "120"
worker.log:3:15: "90"
worker.log:4:15: "12000"
$ trex scan '\N{>+1:phase}' worker.log -H
worker.log:4:15: "12000"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::context::{ContextConfig, Contexts};

let log = "worker a rows=100 bytes=5000000
worker b rows=120 bytes=5200000
worker a rows=90 bytes=4900000
worker b rows=12000 bytes=5100000
";
let tokens = trex::lexer::lex(log.as_bytes());
let contexts = Contexts::read(&tokens, log.as_bytes(), &ContextConfig::default());
assert_eq!(contexts.live_periods[0], 8);

let found = |pattern: &str| -> Vec<&str> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, log.as_bytes()).iter().map(|span| &log[span.range()]).collect()
};
assert_eq!(found(r"@phase:4 \N"), ["100", "120", "90", "12000"]);
assert_eq!(found(r"\N{>+1:phase}"), ["12000"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> report = trex.axes.context(log, detail=True)
>>> report.period, [(frame.text, frame.phase) for frame in report.frames[2:5]]
(8, [('rows', 2), ('=', 3), ('100', 4)])
>>> [m.text for m in trex.Pattern(r"@phase:4 \N").scan(log)]
['100', '120', '90', '12000']
>>> [m.text for m in trex.Pattern(r"\N{>+1:phase}").scan(log)]
['12000']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexContext -Path ./worker.log).Period
8

PS> Select-TrexMatch '@phase:4 \N' -Path ./worker.log -Raw
100
120
90
12000

PS> Select-TrexMatch '\N{>+1:phase}' -Path ./worker.log -Raw
12000
```
{{< /tab >}}
{{< /tabs >}}

The number of `rows` is always token 4 of its record, so `@phase:4 \N` finds these numbers, and `\N{>+1:phase}` compares them
only with each other.

A text can repeat in several ways. `live periods` lists all record sizes that fit, with the strongest first:

| Condition | Record size |
|---|---|
| `@phase:4` | The strongest, here 8. |
| `@phase:4/16` | 16 tokens, which is two lines here. |
| `@phase:4#2` | The second in the list. |

## Compare the starts of the units

`--agreement` compares the start of each unit with the changes that three other axes find near it. A number is a distance in
tokens, and 0 is the start of the unit itself:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex context worker.log --agreement
trex context (window fold): 129 bytes, 32 tokens, 4 supertokens
  record period: 8 tokens (live periods 8, 16, 11, 3, 5, 13)
  alignment: regime 0.00, shape 0.50, seam 0.75 of supertokens at their role's usual offset
  per-supertoken (role, then the nearest spectral change point, shape change point and seam cut, in tokens from its start):
    @     0  worker a rows= assign      -    0    0
    @    32  worker b rows= assign      -    0    2
    @    64  worker a rows= assign      -   -8    2
    @    95  worker b rows= assign      -  -16    2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::context::{ContextConfig, Contexts};

let log = b"worker a rows=100 bytes=5000000
worker b rows=120 bytes=5200000
worker a rows=90 bytes=4900000
worker b rows=12000 bytes=5100000
";
let contexts = Contexts::read(&trex::lexer::lex(log), log, &ContextConfig::default());
assert_eq!(contexts.field.agreement.len(), 4);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(unit.offset, unit.regime, unit.shape, unit.seam) for unit in report.agreement]
[(0, None, 0, 0), (32, None, 0, 2), (64, None, -8, 2), (95, None, -16, 2)]
>>> report.alignment.seam
0.75
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexContext -Path ./worker.log -Detail).Agreement | Format-Table Offset, Role, Regime, Shape, Seam

Offset Role   Regime Shape Seam
------ ----   ------ ----- ----
     0 assign            0    0
    32 assign            0    2
    64 assign           -8    2
    95 assign          -16    2
```
{{< /tab >}}
{{< /tabs >}}

| Column | Nearest change of |
|---|---|
| `regime` | The kind of text ([spectral](../spectral/) axis). A dash means that there is none near the unit. |
| `shape` | The form of the tokens ([shape](../shape/) axis). |
| `seam` | How well the text can be predicted ([seam](../seam/) axis). |

The line `alignment` has the share of units with the usual distance. Here `seam 0.75` means that three of the four units have
the same distance to a seam. A value near 1 shows that the units are real records of the text.

## Options

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--fold F` | `fold=` | `-Fold` | The context to print. |
| `--field` | `detail=True` | `-Detail` | Adds the context of every token. |
| `--token-window N` | `token_window=` | `-TokenWindow` | The number of tokens in `window`, in place of 32. |
| `--unit-window N` | `unit_window=` | `-UnitWindow` | The number of units in `units`, in place of 8. |

The two window options change only the report. A condition in a pattern always uses 32 tokens.
[Axis commands](../../cli/axis-commands/) has the options that most axes have.

## Fields of the report

The names in PowerShell are the same in Pascal case, such as `LivePeriods`:

| Field | Contents |
|---|---|
| `fold`, `layer` | The context, and the kind of unit. |
| `tokens`, `units` | The number of tokens and units. |
| `period`, `live_periods` | The strongest record size, and the complete list. |
| `alignment` | The shares for `regime`, `shape` and `seam`. |
| `agreement` | One item for each unit, with `offset`, `text`, `role`, `regime`, `shape` and `seam`. |
| `frames` | One item for each token, with `detail=True`. |

Each frame has these fields:

| Field | Contents |
|---|---|
| `offset`, `text` | The token. |
| `phase` | Its number in the record. |
| `over` | The number of tokens in its context. |
| `magnitude` | `mean`, `spread` and `max`. |
| `stress` | `mean` and `max` of the [depth](../stress/). |
| `spectral` | `entropy`, `period` and `strength`. |
| `echo` | `novel` and `echoed`: how many texts were new, and how many had occurred before. |
| `observation` | `causal`, `anticausal`, `centered`, `disagreement`, `disagreement_max` and `contested`. |
| `seam` | `forward`, `backward`, `strength`, `strength_max` and `cuts`. |
| `flow` | `slope`, `rising`, `falling`, `steady`, `momentum` and `reversals`. |

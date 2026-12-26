---
title: Bit fields
linkTitle: Bit fields
weight: 12
---

Some devices write numbers that do not fill whole bytes, or put several numbers into one message. The lens `bits` reads
such numbers. You give the size of a number and its place.

This file is a recording of the data bus of a car, as the Linux program `candump` writes it. The first two bytes of each
message `3D2` are the speed of the engine:

```console
$ cat drive.log
(1767225600.000000) can0 3D2#0000E803
(1767225600.100000) can0 1A0#7F
(1767225600.200000) can0 3D2#9001E803
(1767225600.300000) can0 3D2#2003E903
(1767225600.400000) can0 1A0#7E
(1767225600.500000) can0 3D2#B004EA03
(1767225600.600000) can0 3D2#4006EA03
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --lens 'candump{id=0x3D2} bits{width=16,low}' drive.log
[0..1] atom 0 x=0 y=0 bit=0 width=16 (input 29..33)
[1..2] atom 400 x=0 y=1 bit=32 width=16 (input 99..103)
[2..3] atom 800 x=0 y=2 bit=64 width=16 (input 137..141)
[3..4] atom 1200 x=0 y=3 bit=96 width=16 (input 207..211)
[4..5] atom 1600 x=0 y=4 bit=128 width=16 (input 245..249)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::lens::{parse, read};

let text = b"(1767225600.000000) can0 3D2#0000E803
(1767225600.100000) can0 1A0#7F
(1767225600.200000) can0 3D2#9001E803
(1767225600.300000) can0 3D2#2003E903
(1767225600.400000) can0 1A0#7E
(1767225600.500000) can0 3D2#B004EA03
(1767225600.600000) can0 3D2#4006EA03
";
let lens = parse("candump{id=0x3D2} bits{width=16,low}").expect("a lens");
let speeds = read(text, &lens).expect("a recording");
let count = |pattern: &str| {
    let pattern = trex::parse(pattern).expect("a pattern");
    scan_reading(&pattern, &speeds).expect("a pattern for bits").len()
};
assert_eq!(count(r"\{atom}"), 5);
assert_eq!(count(r"\{atom}{>1000}"), 2);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> speeds = trex.tokens(path="drive.log", lens="candump{id=0x3D2} bits{width=16,low}")
>>> [t.value for t in speeds]
[0, 400, 800, 1200, 1600]
>>> [t.value for t in speeds if t.value > 1000]
[1200, 1600]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $speeds = Get-TrexToken -Path ./drive.log -Lens 'candump{id=0x3D2} bits{width=16,low}'
PS> ($speeds | Where-Object Value -gt 1000).Value
1200
1600
```
{{< /tab >}}
{{< /tabs >}}

`candump{id=0x3D2}` takes the messages with this number, and `bits{width=16,low}` reads 16 bits of each one. The
bytes `90 01` are the number 400, because the low byte is the first one.

## The place of the numbers

| Key | What it sets |
|---|---|
| `width=16` | The number of bits, from 1 to 64. This key is always necessary. |
| `low` | The lowest bit is the first one. Many devices with Intel processors write in this order. |
| `high` | The highest bit is the first one. This is the order without `low` or `high`. |
| `signed` | The number can be negative. |
| `first=8` | The bit at which the first number starts. Without it, this is bit 0. |
| `across=4` | The number of values in one row. |
| `stride=48` | The number of bits from the start of one row to the start of the next one. |
| `rows=10`, `last=2` | The number of rows, and the number of values in the last row. |

Without `across` and `stride`, all numbers are one row. A message of `candump` is a row of its own.

## Patterns

The pattern for one number is `\{atom}`. These patterns run in Rust. For the other tools, see
[Which tools use these patterns](../#which-tools-use-these-patterns).

| Pattern | What it matches | In this recording |
|---|---|---|
| `\{atom}{>1000}` | A number above 1000. | 1200 and 1600. |
| `\{atom}{!=0}` | A number other than 0. | Four numbers. |
| `\{atom}{y>2}` | A number after row 2. Rows and places are counted from 0. | 1200 and 1600. |
| `\{atom}{x=0}`, `@row \{atom}` | The first number of a row. | All five. |
| `\{atom}{<500} \{atom}{>700}` | A number below 500 and then one above 700. | 400 and 800. |

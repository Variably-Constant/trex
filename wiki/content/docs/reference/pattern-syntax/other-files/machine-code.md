---
title: Machine code
linkTitle: Machine code
weight: 11
---

A program has its instructions in a section, such as `.text`. TREX reads this section as instructions and functions,
for x86 and ARM processors. The example file `libreport.so` is a small Linux library. This example finds the calls of
its functions:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --files --binary libreport.so
libreport.so/.text
libreport.so/.rodata
libreport.so/.shstrtab
$ trex tokens libreport.so/.text | head -13
[0..1] instruction push
[1..4] instruction mov
[4..8] instruction sub imm=0x20
[8..11] instruction mov disp=-0x4
[11..18] instruction lea disp=+0x8c
[18..23] instruction call rel=+0x19 -> 0x30
[23..25] instruction test
[25..27] instruction je rel=+0x7 -> 0x22
[27..32] instruction mov imm=0x1
[32..34] instruction jmp rel=+0x2 -> 0x24
[34..36] instruction xor
[36..37] instruction leave
[37..38] instruction ret
$ trex tokens libreport.so/.text | trex call
[18..23] instruction call rel=+0x19 -> 0x30
[68..73] instruction call rel=+0x7 -> 0x50
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::files::{Source, WalkOptions, collect};
use trex::lens::{parse, read_member};

let path = "tests/documented/libreport.so/.text".to_string();
let (files, _) = collect(&[path], &WalkOptions::default());
let Source::Member { bytes, fields, .. } = &files[0] else { panic!("a section") };
let lens = parse("detect").expect("a lens");
let code = read_member(bytes, &lens, &trex::ShapeSet::new(), fields).expect("instructions");
let count = |pattern: &str| {
    let pattern = trex::parse(pattern).expect("a pattern");
    scan_reading(&pattern, &code).expect("a pattern for code").len()
};
assert_eq!(count(r"\{call}"), 2);
assert_eq!(count(r"\{instruction}{target=0x30}"), 1);
assert_eq!(count(r"\{instruction}{imm=41} \{syscall}"), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> library = "libreport.so"
>>> code = trex.tokens(path=library + "/.text")
>>> [(t.start, t.value) for t in code if t.value.startswith("call")]
[(18, 'call rel=+0x19 -> 0x30'), (68, 'call rel=+0x7 -> 0x50')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $library = './libreport.so'
PS> $code = Get-TrexToken -Path "$library/.text"
PS> ($code | Where-Object Value -like 'call*').Value
call rel=+0x19 -> 0x30
call rel=+0x7 -> 0x50
```
{{< /tab >}}
{{< /tabs >}}

`-> 0x30` is the place in the section to which the call leads. The patterns below run in Rust. For the other tools, see
[Which tools use these patterns](../#which-tools-use-these-patterns).

## Kinds of instructions

| Pattern | What it matches | In this library |
|---|---|---|
| `\{instruction}` | Any instruction. | 28 instructions. |
| `\{call}` | A call of a function. | Two. |
| `\{ret}` | The return from a function. | Three. |
| `\{jump}` | A jump without a condition. | One. |
| `\{branch}` | A jump with a condition. | Two. |
| `\{syscall}` | A call of the operating system. | One. |
| `\{nop}` | An instruction that does nothing. | Three. |

The other kinds are `\{mov}`, `\{arith}`, `\{logic}`, `\{compare}`, `\{stack}`, `\{string_op}`, `\{vector}`, `\{system}`
and `\{invalid}`. The last one is a byte that is not an instruction.

## Parts of an instruction

| Pattern | What it matches | In this library |
|---|---|---|
| `\{instruction}{mnemonic=lea}` | An instruction with this name. | Two. |
| `\{instruction}{opcode=0xE8}` | The number of the operation. | Two calls. |
| `\{instruction}{imm=41} \{syscall}` | A number in the instruction, here before a call of the system. | One. In Linux, 41 opens a connection. |
| `\{instruction}{disp<0}` | The distance to a place in memory. | One. |
| `\{instruction}{target=0x30}` | The place to which a call or a jump leads. | One. |
| `\{instruction}{len>5}` | The length, in bytes. | Four. |
| `\{instruction}{size=32}` | The size of the values, in bits. | Eight. |

A number is decimal, or hexadecimal with `0x`. `lock`, `rep`, `rex`, `vex` and `evex` are 1 if the instruction has this
prefix, and 0 if not.

## Functions

| Pattern | What it matches | In this library |
|---|---|---|
| `\{function}` | A whole function. | Three. |
| `\{function}{calls>=1}` | A function that calls other functions. | Two. |
| `\{function}{frame>=32}` | A function that uses 32 or more bytes of the stack. | One. |
| `\{function}{len<5}` | A function with fewer than five instructions. | One. |
| `\{prologue}` | The usual instructions at the start of a function. | Two. |
| `@super:exit \{instruction}` | An instruction in the last part of a function, which returns. | Four. |

Other conditions of a function are `bytes`, its length, and `branches`, the number of its jumps. A function has parts
with the names `entry`, `body` and `exit`. The bytes between two functions are `pad`, and data between them is `data`.

## Code without a header

The header of a program names the processor. For a file without a header, the lens in Rust needs it:

| Code | Lens |
|---|---|
| 64-bit x86 | `instructions{arch=x86-64}` |
| 32-bit or 16-bit x86 | `instructions{arch=x86,bits=32}`, `instructions{arch=x86,bits=16}` |
| 64-bit ARM | `instructions{arch=arm64}` |

---
title: Programs and code
linkTitle: Programs and code
weight: 9
---

A program or a library that a system can load has the category `executable`. Other machine instructions have the
category `code`.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect libreport.so
libreport.so: [0..632] executable/elf (confirmed) architecture=x86-64 bits=64 byte_order=little kind=shared sections=4 puid=fmt/690: signature at 0, class, byte order and version at 4, PRONOM signature 1017 at 0, anchored at the start
libreport.so: [0..632] data/data (structure) texture=data entropy=3.72 period=2 period_strength=0.49; lens standard
libreport.so/.text: [0..96] code/code (structure) architecture=x86-64 bits=64 byte_order=little executable=true: the executable's section header marks it code, the measured detector names no code in its 96 bytes
libreport.so/.text: [0..96] data/data (structure) texture=data entropy=4.29; lens standard
libreport.so/.rodata: [0..189] data/data (structure) texture=mixed entropy=4.53; lens standard
libreport.so/.shstrtab: [0..25] data/data (structure) texture=mixed entropy=3.32; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let bytes = std::fs::read("tests/documented/libreport.so").expect("the file is read");
let found = trex::detect::detect(&bytes);
let library = &found.types[0];
let fields: Vec<String> = library.fields.iter().map(|field| field.shown()).collect();
assert_eq!(library.name, "elf");
assert_eq!(fields[..4], ["architecture=x86-64", "bits=64", "byte_order=little", "kind=shared"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> library = trex.detect(path="libreport.so").types[0]
>>> library.name, library.fields["architecture"], library.fields["kind"]
('elf', 'x86-64', 'shared')
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> foreach ($part in Get-TrexDetection -Path ./libreport.so) {
>>     '{0}: {1}' -f (Split-Path $part.Path -Leaf), $part.Types[0].Name
>> }
libreport.so: elf
.text: code
.rodata: data
.shstrtab: data
```
{{< /tab >}}
{{< /tabs >}}

The command line and PowerShell also open the program and list its sections. Python and Rust identify the file itself.

## Types

| Type | What it is | What TREX checks |
|---|---|---|
| `pe` | A program or a library for Windows. | `MZ`, and the PE header. |
| `elf` | A program or a library for Linux and other systems. | `7F 45 4C 46`, and a correct class, byte order and version. |
| `macho` | A program or a library for macOS and iOS. | The Mach-O signature, and a correct file type. |
| `class` | A compiled Java class. | `CA FE BA BE`, and a version of 45 or more. |
| `wasm` | A WebAssembly module. | `00 61 73 6D`, and version 1. |
| `code` | A section with instructions, or instructions with no header. | The mark in the program's header, or the pattern of the bytes. |

TREX also lists the sections of `pe`, `elf` and `macho`, such as `libreport.so/.rodata`. See
[Files inside files](../files-inside-files/).

## Fields of programs

| Field | Formats | Meaning |
|---|---|---|
| `architecture` | All three | The processor, such as `x86-64` or `arm64`. |
| `bits` | All three | 32 or 64. |
| `byte_order` | All three | `little` or `big`. |
| `kind` | All three | `executable`, `library`, `shared`, `object`, `core` or another kind. |
| `sections` | `pe`, `elf` | The number of sections. |
| `subsystem` | `pe` | The kind of Windows program, such as a console program. |
| `load_commands` | `macho` | The number of load commands. |
| `architectures` | `macho` | The number of processors, for a universal file. |

A section has `architecture`, `bits` and `byte_order` of its program. A section with instructions also has
`executable=true` and the type `code`.

## Fields of code

| Field | Types | Meaning |
|---|---|---|
| `architecture` | `class`, `wasm`, `code` | `jvm`, `wasm`, or a processor. |
| `version` | `class`, `wasm` | The version of the format. |
| `java`, `constants` | `class` | The Java release, and the number of constants. |
| `model_bits` | `code` with no header | How clearly the bytes are instructions. A higher number is clearer. |

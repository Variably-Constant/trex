---
title: Choose CPU or GPU
linkTitle: Choose CPU or GPU
weight: 8
aliases:
  - /docs/how-to/choose-a-backend/
---

TREX can compare a pattern with a text on the processor (CPU) or on an NVIDIA graphics card (GPU). Both
find the same matches. This guide shows the one task where a GPU saves time, and how to choose.

| What you do | What to use |
|---|---|
| Search files with a command. | The CPU. This is the default. |
| Scan each text once in a program. | The CPU. |
| Scan one large text with many patterns in a Rust program. | The GPU, with the text kept in its memory. |

## The log

```console
$ cat access.log
10.0.0.5 GET /index.html 200 5120
10.0.0.7 GET /login 302 0
10.0.1.9 GET /missing 404 312
10.0.0.5 POST /login 200 88
```

The log of a busy web server has millions of these lines.

## One search is not faster on a GPU

These are example times for one search of a log of 10 MB, on a desktop computer:

| Command | Time |
|---|---|
| `trex scan '\I' access.log --cpu` | 0.12 s |
| `trex scan '\I' access.log --gpu` | 0.24 s |

There are two reasons:

- TREX divides the text into tokens on the CPU in both cases, and that is most of the work.
- The GPU needs more than 0.1 seconds to start, and each command starts it again.

## Choose for one scan

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\I' access.log --cpu
[0..8] "10.0.0.5"
[34..42] "10.0.0.7"
[60..68] "10.0.1.9"
[90..98] "10.0.0.5"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"10.0.0.5 GET /index.html 200 5120
10.0.0.7 GET /login 302 0
10.0.1.9 GET /missing 404 312
10.0.0.5 POST /login 200 88
";
let address = trex::parse(r"\I").expect("valid pattern");
let (found, used) = trex::scan_with_backend(&address, log, trex::Backend::Cpu);
assert_eq!(found.len(), 4);
assert_eq!(used, trex::BackendUsed::Cpu);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = open("access.log").read()
>>> [m.text for m in trex.Pattern(r"\I").scan(log, backend="cpu")]
['10.0.0.5', '10.0.0.7', '10.0.1.9', '10.0.0.5']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\I' -Path ./access.log -Backend Cpu -Raw
10.0.0.5
10.0.0.7
10.0.1.9
10.0.0.5
```
{{< /tab >}}
{{< /tabs >}}

| Choice | Command | Rust | Python | PowerShell |
|---|---|---|---|---|
| CPU | `--cpu` | `Backend::Cpu` | `backend="cpu"` | `-Backend Cpu` |
| GPU | `--gpu` | `Backend::Gpu` | `backend="gpu"` | `-Backend Gpu` |
| Automatic | Not available | `Backend::Auto` | `backend="auto"` | `-Backend Auto` |

A command uses the CPU when you give no option. Python and PowerShell use the automatic choice. It
measures both on the first scans of a text size and then uses the faster one.

## When TREX uses the CPU anyway

TREX uses the CPU when there is no GPU, and for a pattern that the GPU cannot run. With `--gpu`, the
command prints a message about it. In Rust, the result names the processor that did the work:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\N{>1000}' access.log --gpu
gpu: not applicable (pattern outside device subset, no device, or built without --features gpu); using CPU
[29..33] "5120"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"10.0.0.5 GET /index.html 200 5120
10.0.0.7 GET /login 302 0
10.0.1.9 GET /missing 404 312
10.0.0.5 POST /login 200 88
";
let large = trex::parse(r"\N{>1000}").expect("valid pattern");
let (found, used) = trex::scan_with_backend(&large, log, trex::Backend::Gpu);
assert_eq!(found.len(), 1);
assert_eq!(used, trex::BackendUsed::Cpu);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r"\N{>1000}").scan(log, backend="gpu")]
['5120']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\N{>1000}' -Path ./access.log -Backend Gpu -Raw
5120
```
{{< /tab >}}
{{< /tabs >}}

| On the GPU or the CPU | Only on the CPU |
|---|---|
| A kind of token: `\I` | A condition on a value: `\N{>1000}` |
| A word: `"GET"` | A choice: `"GET"\|"POST"` |
| A gap: `.*` or `.{1,3}` | The shortest gap: `.*?` |
| The same word twice: `\W:x =x` | The start or end of a line: `^` or `$` |

A regular expression and a token that you declare yourself also run only on the CPU.

## Keep a text on the GPU

A Rust program checks one large log with many patterns. `GpuTokens::upload` divides the text into tokens
once and copies them to the GPU. After that, each scan only compares the pattern:

```rust
use trex::gpu::GpuTokens;

let log = b"10.0.0.5 GET /index.html 200 5120
10.0.0.7 GET /login 302 0
10.0.1.9 GET /missing 404 312
10.0.0.5 POST /login 200 88
";
let patterns = [r"\W \L", r"\I .{1,2} \N", r"\W .{1,3} \N"];
let kept = GpuTokens::upload(log);
let mut counts = Vec::new();
for source in patterns {
    let pattern = trex::parse(source).expect("valid pattern");
    let found = match kept.as_ref().and_then(|tokens| tokens.scan(&pattern)) {
        Some(found) => found,
        None => trex::scan(&pattern, log),
    };
    counts.push(found.len());
}
assert_eq!(counts, [4, 4, 4]);
```

`upload` returns `None` when there is no GPU, and `scan` returns `None` for a pattern that the GPU
cannot run. The example then uses the CPU.

These are example times for each scan of a log of 50 MB on an NVIDIA GeForce RTX 5070. On the CPU, the
text was in [an input that keeps its tokens](../speed-up-repeated-searches/):

| Pattern | CPU | GPU |
|---|---|---|
| `\W \I` | 7 ms | 12 ms |
| `\I .{1,2} \N` | 36 ms | 12 ms |
| `\W .{1,3} \I` | 89 ms | 12 ms |

The GPU needs the same time for every pattern. The CPU is faster for a short pattern and slower for one
with a gap. Copying the log to the GPU took 0.22 seconds, so use the GPU for ten or more patterns with
gaps.

A pattern with a word or a saved name needs more than the kinds of the tokens. Copy the text with one of
these calls:

| Call | Patterns it is for |
|---|---|
| `GpuTokens::upload` | Kinds of token and gaps. |
| `GpuTokens::upload_with_magnitudes` | Also the power of ten of a number: `\M{>3}`. |
| `GpuTokens::upload_with_properties` | Also words and saved names. |

## What the GPU needs

| System | What it needs |
|---|---|
| Windows and Linux | An NVIDIA card with driver version 525 or later. |
| FreeBSD and macOS | TREX uses the CPU. |

`trex::device_available()` in Rust, `trex.device_available()` in Python and
`(Get-TrexInfo).DeviceAvailable` in PowerShell return true when TREX can use a GPU.

## Common mistakes

### The search got slower with `--gpu`

This is normal for one search. Remove the option.

### The GPU has no effect on a pattern

The pattern uses something from the "Only on the CPU" column. Two changes can help:

- Write a choice such as `"GET"|"POST"` as two patterns, one for each word.
- For a condition on a value, scan for the kind on the GPU and check the values in your program.

## Next steps

- [Speed up repeated searches](../speed-up-repeated-searches/) saves time on every computer, without a GPU.
- [Search for many patterns at once](../search-for-many-patterns/) finds a list of patterns in one scan.

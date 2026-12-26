---
title: Processor and graphics card
linkTitle: Processor and graphics card
weight: 9
---

TREX can search with the processor or with an NVIDIA graphics card. Both find the same matches. The guide
[Choose CPU or GPU](../../../how-to/search-files/choose-cpu-or-gpu/) shows when the graphics card saves time.

| Language | Default |
|---|---|
| Command line, Rust | The processor. |
| Python, PowerShell | The faster one. TREX measures both on the first searches of a text size. |

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| | `backend="auto"` | `-Backend Auto` | Chooses the faster one. |
| `--cpu` | `backend="cpu"` | `-Backend Cpu` | Uses only the processor. |
| `--gpu` | `backend="gpu"` | `-Backend Gpu` | Uses the graphics card. |
| `--chunk-size N` | `chunk_size=N` | `-ChunkSize N` | Reads the text in pieces of N bytes. |
| `--dual-grain` | `dual_grain=True` | `-DualGrain` | Reads the tokens on one thread and compares them on a second one. |

If the graphics card cannot do a search, `--gpu` prints a warning and TREX uses the processor.

`--chunk-size` and `--dual-grain` do not change the matches. They are for tests and for measurements:

```console
$ cat access.log
10.0.0.5 GET /index.html 200 5120
10.0.0.7 GET /login 302 0
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\I' access.log --chunk-size 7
[0..8] "10.0.0.5"
[34..42] "10.0.0.7"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"10.0.0.5 GET /index.html 200 5120\n10.0.0.7 GET /login 302 0\n";
let pattern = trex::parse(r"\I").expect("valid pattern");
let whole = trex::scan(&pattern, log);
assert_eq!(trex::scan_chunked(&pattern, log.chunks(7)), whole);
assert_eq!(trex::scan_dual_grain(&pattern, log).0, whole);
```

`trex::scan_with_backend` takes a `Backend`: `Auto`, `Cpu` or `Gpu`.
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = open("access.log").read()
>>> [m.text for m in trex.Pattern(r"\I").scan(log, chunk_size=7)]
['10.0.0.5', '10.0.0.7']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\I' -Path ./access.log -ChunkSize 7 -Raw
10.0.0.5
10.0.0.7
```
{{< /tab >}}
{{< /tabs >}}

To search a text that arrives in pieces, use the [stream scanner](../../tools/streams/).

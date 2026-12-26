---
title: CPU and GPU
linkTitle: CPU and GPU
weight: 11
---

`scan` runs on the CPU and uses all its cores for a large text. `scan_with_backend` can use an NVIDIA graphics card:

```rust
use trex::{Backend, BackendUsed};

let log = b"from 10.0.4.17 took 120ms\nfrom 10.0.4.18 took 95ms\n";
let address = trex::parse(r"\I").expect("valid pattern");
let (spans, used) = trex::scan_with_backend(&address, log, Backend::Cpu);
assert_eq!((spans.len(), used), (2, BackendUsed::Cpu));
```

| `Backend` | Effect |
|---|---|
| `Auto` | Uses the graphics card for a large text and a pattern that it can run fast. |
| `Cpu` | Uses only the CPU. |
| `Gpu` | Uses the graphics card. Without a card, or for a pattern that it cannot run, the CPU does the search. |

The matches are the same each time. `BackendUsed` is the part of the computer that did the search. `Split` means that both did a part.

| Function | Result |
|---|---|
| `device_available()` | `true` if the computer has a graphics card that TREX can use. |
| `gpu_eligible(&pattern)` | `true` if the graphics card can run the pattern. |
| `gpu::GpuTokens::upload(text)` | The tokens of a text in the memory of the graphics card, for several searches. |
| `tokens.scan(&pattern)` | The matches in these tokens, or `None` for a pattern that the card cannot run. |

[Choose the CPU or the GPU](../../../how-to/search-files/choose-cpu-or-gpu/) shows when a graphics card is faster.

## One search on the CPU and the graphics card

`tandem::scan_batch_tandem` divides many texts between the CPU and the graphics card:

```rust
let address = trex::parse(r"\I").expect("valid pattern");
let texts = vec![b"from 10.0.4.17".to_vec(), b"from 10.0.4.18 to 10.0.4.19".to_vec()];
let found = trex::tandem::scan_batch_tandem(&address, texts);
assert_eq!(found.iter().map(Vec::len).collect::<Vec<_>>(), [1, 2]);
```

The feature `tandem` is on by default. A program that needs only the CPU can leave out the code for graphics cards:

```toml
[dependencies]
trex-re = { version = "0.4.1", default-features = false }
```

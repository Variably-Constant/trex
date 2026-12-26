---
title: A search on two threads
linkTitle: A search on two threads
weight: 30
---

A search has two steps: TREX divides the text into tokens, and then compares the pattern with them. The function `scan_dual_grain` does
both at the same time. One thread reads the tokens, and a second thread compares the tokens that are ready.

| Language | How |
|---|---|
| Command line | `trex scan PATTERN FILE --dual-grain` |
| Rust | `trex::scan_dual_grain(&pattern, text)` |
| Python | `trex.Pattern(PATTERN).scan(text, dual_grain=True)` |
| PowerShell | `Select-TrexMatch PATTERN -Path FILE -DualGrain` |

This option is for tests and measurements. The matches are the same as in a usual search.

## How the threads work together

1. The first thread divides the text into at most 64 pieces, and reads their tokens one piece after another.
2. The second thread compares the pattern with the tokens of the pieces that are ready.
3. It keeps a match when no later token can change it. A match over the end of a piece waits for the next piece.

Some patterns need the whole text, for example `~"text"`, which searches the rest of the text. Their matches are ready only at the
end.

## Measure both threads

The command line prints how long each thread worked, and PowerShell does the same with `-Verbose`. In Rust, the function returns these
times:

```rust
let log = "08:00:09 ERROR POST /order 500 1450ms\n".repeat(10_000);
let slow = trex::parse(r"\R{>1s}").expect("a valid pattern");
let (found, timing) = trex::scan_dual_grain(&slow, log.as_bytes());
assert_eq!(found.len(), 10_000);
println!("tokens: {:?}, comparison: {:?}", timing.producer_busy, timing.consumer_busy);
println!("whole search: {:?}, both at once: {:?}", timing.wall, timing.overlap());
```

`overlap` is the shortest time in which both threads worked at once.

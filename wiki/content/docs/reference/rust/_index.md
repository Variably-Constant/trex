---
title: Rust
linkTitle: Rust
weight: 11
---

The crate `trex-re` is the engine of the `trex` command as a library. In the code, its name is `trex`.

## Add the crate

```toml
[dependencies]
trex-re = "0.4.1"
```

The crate needs Rust 1.98 or later. It has these features:

| Feature | In the default build | Effect |
|---|---|---|
| `gpu` | Yes. | Can search on an NVIDIA graphics card. |
| `tandem` | Yes. | Can divide one search between the CPU and the graphics card. |
| `calibration` | Yes. | Stores measurements of this computer in a file, so the next program starts faster. |
| `compress` | No. | Adds [compression](../tools/compression/). It builds only from the source on GitHub. |

`default-features = false` leaves out all code for graphics cards.

## First example

```console
$ cat app.log
09:14:02 INFO GET /orders took 120ms
09:14:05 WARN GET /orders took 2400ms
09:14:09 INFO GET /cart took 95ms
```

This program finds each request that took longer than one second:

```rust
let log = b"09:14:02 INFO GET /orders took 120ms
09:14:05 WARN GET /orders took 2400ms
09:14:09 INFO GET /cart took 95ms
";
let slow = trex::parse(r"\L:page \W \R{>1s}:took").expect("valid pattern");
let spans = trex::scan(&slow, log);
for m in trex::captures(&slow, log, &spans) {
    assert_eq!(m.group("page", log), Some(&b"/orders"[..]));
    assert_eq!(m.group("took", log), Some(&b"2400ms"[..]));
}
assert_eq!(spans.len(), 1);
```

- `parse` compiles the pattern. A wrong pattern is a `ParseError` with a message and a position.
- `scan` returns the position of each match, and `captures` adds the saved names.
- Every function takes bytes, `&[u8]`. For a `&str`, use `text.as_bytes()`. All positions count bytes.

## Pages

These pages show the functions for common tasks. [docs.rs](https://docs.rs/trex-re) lists every public item of the crate:

| Page | Contents |
|---|---|
| [Search a text](search/) | Compiling a pattern, searching, and reading a match. |
| [Values and settings](values-and-settings/) | Numbers and times from a match, the clock and the time zone. |
| [Changes and masks](changes/) | Replacing or hiding matches. |
| [Pattern sets and streams](sets-and-streams/) | Searching for many patterns, searching data in pieces, and following a file. |
| [Files and records](files-and-records/) | Finding files, reading a part of a file, and searching records. |
| [Declarations and rules](declarations-and-rules/) | Pattern files, your own tokens, and rules with findings. |
| [Tokens and file types](tokens-and-file-types/) | The tokens of a text, its type, and patterns from examples. |
| [Grammars, encoders, indexes and filters](tools/) | The types `Grammar`, `Bpe`, `Index` and the filters. |
| [Input](input/) | Keeping a text in memory for several searches. |
| [Axes](axes/) | The modules that measure a text. |
| [CPU and GPU](cpu-and-gpu/) | Choosing where a search runs. |

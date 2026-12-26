---
title: Input
linkTitle: Input
weight: 9
---

A search first divides the text into tokens. A `lattice::Input` keeps these tokens, so the next search of the same text is faster:

```console
$ cat app.log
09:14:02 INFO GET /orders took 120ms
09:14:05 WARN GET /orders took 2400ms
```

```rust
use trex::lattice::Input;

let log = Input::new(b"09:14:02 INFO GET /orders took 120ms
09:14:05 WARN GET /orders took 2400ms
");
let slow = trex::parse(r"\R{>1s}").expect("valid pattern");
let warning = trex::parse(r#""WARN""#).expect("valid pattern");
assert_eq!(trex::scan_in(&slow, &log).len(), 1);
assert_eq!(trex::scan_in(&warning, &log).len(), 1);
```

An `Input` is useful for several searches of one large text. For a single search, use `scan`.

| Function | Result |
|---|---|
| `Input::new(bytes)` | An `Input` for a `&[u8]`. The text stays in your program. |
| `Input::from_file(path)` | An `Input` for a file, without a copy of the file in memory. |
| `scan_in(&pattern, &input)` | The matches, as `scan` returns them. |
| `input.bytes()` | The text. |
| `detect::detect_in(&input)` | The [type](../../detection/) of the text. |

Another program that writes into the file during a search can cause wrong results. Read the file into memory in this case.

## The axes of an Input

`input.read()` gives the result of each [axis](../../axes/). It calculates a result when you first use it, and keeps it:

```rust
use trex::lattice::Input;

let settings = Input::new(br#"{"port": 8080, "tls": {"cert": "web.pem", "versions": ["1.2", "1.3"]}}"#);
let axes = settings.read();
assert_eq!(axes.stress_field().max_depth, 3);
assert_eq!(axes.significant_tokens().len(), 21);
```

## The memory limit

TREX uses at most one sixteenth of the memory of the computer for kept tokens. When this memory is full, it releases some tokens, and makes them again when a search needs them. The results are the same.

`lattice::set_memory` changes the limit:

| Value | Limit |
|---|---|
| `Memory::Bytes(1 << 30)` | This number of bytes. |
| `Memory::Share(16)` | One sixteenth of the memory that the program can use. |
| `Memory::Bytes(0)` | TREX keeps nothing. |

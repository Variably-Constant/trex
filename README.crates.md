# trex-re

[![crates.io](https://img.shields.io/crates/v/trex-re?style=flat-square)](https://crates.io/crates/trex-re)
[![docs.rs](https://img.shields.io/docsrs/trex-re?style=flat-square)](https://docs.rs/trex-re)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg?style=flat-square)](https://github.com/Variably-Constant/trex/blob/main/LICENSE-MIT)

TREX (Token Regular EXpression) is a regex-shaped pattern language over typed tokens. The lexer reads the input once into typed tokens and a pattern matches over them: a whole number, word, quoted string, IP address, URL, email address, timestamp, version and 17 more kinds are one atom each, and the whitespace between tokens is never written. A capture binds a named register that a later token must equal, a balanced bracket group matches whole, and matching does not backtrack. Seventeen property axes measure the input at each position, and a pattern can use most of them as a condition.

This crate is the Rust library and the `trex` command. The package is `trex-re`, and the library it names in code is `trex`:

```toml
[dependencies]
trex-re = "0.4.1"
```

A register binds a token that a later `=name` must equal, so `<\W:t>.*</=t>` matches an element closed by its own tag. A value predicate compares a token's value, so `\N{>=100}` finds the numbers of 100 or more. A rewrite template reads a capture's typed fields, such as an email address's domain:

```rust
let tag = trex::parse(r"<\W:t>.*</=t>").expect("valid pattern");
let html = b"say <div>hi</div> now";
let m = &trex::captures(&tag, html, &trex::scan(&tag, html))[0];
assert_eq!((&html[m.start..m.end], m.group("t", html)), (&b"<div>hi</div>"[..], Some(&b"div"[..])));

let big = trex::parse(r"\N{>=100}").expect("valid pattern");
let nums = b"5 50 500 5000";
let found: Vec<&[u8]> = trex::scan(&big, nums).iter().map(|s| &nums[s.range()]).collect();
assert_eq!(found, [&b"500"[..], &b"5000"[..]]);

let mail = trex::parse(r"\E:e").expect("valid pattern");
let tmpl = trex::Template::parse("[${e:domain}]", &mail.capture_names()).expect("valid template");
assert_eq!(trex::rewrite(&mail, &tmpl, b"mail bob@x.com now"), b"mail [x.com] now");
```

## The command

`cargo install trex-re` installs the `trex` command. `trex PATTERN FILE` is the default command. It prints the lines that match, and the pattern can be a word, a regular expression or a TREX pattern:

```console
$ cat shop.log
2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:44 WARN POST /order 200 2.1s from 10.0.0.31
```

```console
$ trex ERROR shop.log
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
$ trex 'ERROR|WARN' shop.log
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:44 WARN POST /order 200 2.1s from 10.0.0.31
$ trex '\R{>1s}' shop.log
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:44 WARN POST /order 200 2.1s from 10.0.0.31
```

`\R{>1s}` is a duration of more than one second. TREX compares the values, so `1450ms` and `2.1s` both match.

Other commands print the matches themselves, change them or hide them. They read files, directories, `-` for standard input, or `--text`:

```console
$ trex scan '\N{>=100}' --text '5 50 500 5000'
[5..8] "500"
[9..13] "5000"
$ trex rewrite '\E:e' '[${e:domain}]' --text 'mail bob@x.com now'
mail [x.com] now
```

Binaries for Windows x64, Linux x64 and macOS arm64 are on the [latest GitHub release](https://github.com/Variably-Constant/trex/releases/latest).

On Windows, a build with `RUSTFLAGS` set to `-C target-feature=+crt-static` (`RUSTFLAGS="-C target-feature=+crt-static" cargo install trex-re` in a POSIX shell) includes the C runtime in the binary, so it starts faster and needs no Visual C++ runtime. A `RUSTFLAGS` given there replaces any rustflags of your own.

## Feature flags

| Feature | Default | Adds |
|---|---|---|
| `gpu` | On | The CUDA scan backend, through `cudarc`. A build made without an `nvcc` of CUDA 12.0 or later runs on the CPU. |
| `tandem` | On | CPU and GPU batch dispatch through the scheduler's hybrid join. It implies `gpu`. |
| `calibration` | On | Flynnel's per-host calibration table. A process's first dispatch reads the table or stores one, and prints on the standard error what it found unless `trex::notice` has a sink. Without it, each process measures its own profile, keeps nothing and prints nothing. |
| `compress` | Off | `trex compress`, the coder options of `trex seam`, and the 21.6 MB byte-ngram prior they read. It builds only from a checkout, since the published crate leaves the prior out. |

`--no-default-features` builds with no CUDA dependency at all.

## Requirements

Rust 1.98 or later, edition 2024. The `gpu` feature compiles the CUDA kernel with an `nvcc` of CUDA 12.0 or later where one is installed and loads it through the NVIDIA driver at run time; a build without one, or a machine without a device, runs on the CPU.

## Documentation

- [The documentation](https://wiki.variablyconstant.com/trex/): tutorials, how-to guides and the reference
- [Pattern syntax](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/)
- [The Rust API by task](https://wiki.variablyconstant.com/trex/reference/rust/) and the [generated reference](https://docs.rs/trex-re)
- The [GitHub README](https://github.com/Variably-Constant/trex#readme) for the Python and PowerShell modules, the architecture and the benchmarks

## License

MIT. See [LICENSE-MIT](https://github.com/Variably-Constant/trex/blob/main/LICENSE-MIT).

<div align="center">

# TREX (Token Regular EXpression)

**A regex-shaped pattern language over typed tokens.**

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg?style=flat-square)](https://github.com/Variably-Constant/trex/blob/main/Cargo.toml)
[![Python](https://img.shields.io/badge/Python-3.11%2B-3776AB.svg?style=flat-square)](https://wiki.variablyconstant.com/trex/reference/python/)
[![PowerShell](https://img.shields.io/badge/PowerShell-5.1%20%7C%207-5391FE.svg?style=flat-square)](https://wiki.variablyconstant.com/trex/reference/powershell/)
[![CUDA](https://img.shields.io/badge/CUDA-optional-76B900.svg?style=flat-square)](https://wiki.variablyconstant.com/trex/how-to/search-files/choose-cpu-or-gpu/)

**[Documentation](https://wiki.variablyconstant.com/trex/)** | [Getting started](https://wiki.variablyconstant.com/trex/tutorial/getting-started/) | [Pattern syntax](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/) | [Command reference](https://wiki.variablyconstant.com/trex/reference/cli/)

The lexer reads the input once into typed tokens and a pattern matches over them: `\N` is one whole number, `\E` one email address, `\B(...)` one balanced bracket group, and the whitespace between tokens is never written. A capture binds a named register that a later `=name` must equal. Matching does not backtrack. TREX is a command-line binary, a Rust library, a Python module and a PowerShell module.

</div>

---

<details>
<summary><b>Table of contents</b></summary>

- [Features](#features)
- [Quick start](#quick-start)
- [Why TREX](#why-trex)
- [What a pattern can say](#what-a-pattern-can-say)
- [Commands](#commands)
- [Architecture](#architecture)
- [Performance](#performance)
- [Repository layout](#repository-layout)
- [Building and testing](#building-and-testing)
- [Platforms and MSRV](#platforms-and-msrv)
- [Wiki](#wiki)
- [Credits and influences](#credits-and-influences)
- [Use of AI tools](#use-of-ai-tools)
- [License](#license)

</details>

---

## Features

<details open>
<summary><b>What you get</b></summary>

- [One command for most searches](https://wiki.variablyconstant.com/trex/how-to/search-files/the-default-command/): `trex PATTERN FILE` takes a word, a regular expression or a TREX pattern, and detects which one it is.
- 25 built-in token kinds, from numbers and words to IP addresses, URLs, timestamps and payment cards, each one atom.
- [Value predicates](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/values/) in a kind's own units: `\N{500..599}`, `\I{in:10.0.0.0/8}`, `\T{age<24h}`.
- Balanced groups and named registers, with back-references exact or up to case, shape, representation or a typed relation.
- [Custom atoms](https://wiki.variablyconstant.com/trex/reference/pattern-files/) declared in a file with `test` lines, beside a shipped library of 75 named kinds and patterns.
- [Byte-patterns](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/characters/) that match the characters of one token, with escapes such as `\d`, `\a` and `\h` and POSIX names such as `[:alnum:]` in classes: `` `npm_[\a\d]{36}` ``.
- A [raw search](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/regular-expressions/): a regular expression over the input's bytes, with lookaround, back-references and atomic groups, that never backtracks.
- [`trex grep`](https://wiki.variablyconstant.com/trex/how-to/search-files/search-like-grep/), which takes grep's flags and prints the lines a pattern finds as GNU grep prints them.
- [Rewrites](https://wiki.variablyconstant.com/trex/how-to/read-and-change-code/rename-across-files/) that slice a capture by its typed fields, and redaction that keeps named fields.
- Files, standard input and directories walked under `.gitignore` rules, with in-place rewriting behind a diff dry run.
- [`head`, `tail` and `lines`](https://wiki.variablyconstant.com/trex/reference/cli/head-tail-lines/), and the same windows on a scan, a rewrite or a redaction, read from the end of a file nearest them; `--follow` reads on as the file grows.
- [Seventeen property axes](https://wiki.variablyconstant.com/trex/reference/axes/), each read by a command over the input and most also terms inside a pattern.
- [Time assertions](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/events-in-another-file/) that join the input to a second one by when things happen: the caption words shown while a WAV is silent, `~during(@talk.wav: @super:silence \{sample}) \W`, or the log lines within a second of another log's, each read in its own zone.
- [Detection](https://wiki.variablyconstant.com/trex/reference/detection/) of what an input is, with the evidence for each type: formats by their signatures and headers, encodings, JSON, tables and base64 by a full read, and the payloads, objects and embedded files inside it.
- A [CUDA backend](https://wiki.variablyconstant.com/trex/how-to/search-files/choose-cpu-or-gpu/) in the default build for patterns that read only token kinds.
- A [Python module](https://wiki.variablyconstant.com/trex/reference/python/) with patterns, files, libraries of declared atoms and rules, every axis in `trex.axes`, and type stubs.
- A [PowerShell module](https://wiki.variablyconstant.com/trex/reference/powershell/) of 61 cmdlets that write matches, findings and reports as objects, with each register's value as a .NET type.

</details>

## Quick start

<details open>
<summary><b>CLI</b></summary>

Download the `trex` binary for your system from the [latest release](https://github.com/Variably-Constant/trex/releases/latest), unpack it and put `trex` on your `PATH`:

| System | Archive |
|---|---|
| Windows x64 | `trex-0.4.0-x86_64-pc-windows-msvc.zip` |
| Linux x64 | `trex-0.4.0-x86_64-unknown-linux-gnu.tar.gz` |
| macOS arm64 | `trex-0.4.0-aarch64-apple-darwin.tar.gz` |

`SHA256SUMS` beside them lists each archive's digest, and the Windows `trex.exe` has an Authenticode signature by Variably Constant. To build the command from source instead, `cargo install trex-re` installs it from crates.io. On Windows, a build with `RUSTFLAGS` set to `-C target-feature=+crt-static` (`RUSTFLAGS="-C target-feature=+crt-static" cargo install trex-re` in a POSIX shell) includes the C runtime in the binary, so it starts faster and needs no Visual C++ runtime. A `RUSTFLAGS` given there replaces any rustflags of your own.

`trex PATTERN FILE` is the default command. It prints the lines that match, and the pattern can be a word, a regular expression or a TREX pattern:

```console
$ cat shop.log
2026-03-02 08:00:01 INFO GET /cart 200 120ms from 10.0.0.7
2026-03-02 08:00:09 ERROR POST /order 500 1450ms from 10.0.0.12
2026-03-02 08:01:30 INFO GET /cart 200 95ms from 10.0.0.7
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
$ trex scan '\E:e' --text 'ping bob@x.com' --json
[{"start":5,"end":14,"text":"bob@x.com","captures":{"e":"bob@x.com"}}]

$ trex rewrite '\E:e' '[${e:domain}]' --text 'mail bob@x.com now'
mail [x.com] now

$ trex redact '\E:e' --keep e:domain --text 'mail bob@x.com now'
mail ****x.com now
```

TREX searches a directory with all its subdirectories and skips hidden and binary files. It prints the path, line and column of each match, and `-C` prints the lines around it. In this example `logs/a.log` has the five lines `alpha 10`, `beta 20`, `gamma 300`, `delta 4000` and `epsilon 5`:

```console
$ trex scan '\N{>=1000}' logs/ -C 1
logs/a.log-3-gamma 300
logs/a.log:4:7: "4000"
logs/a.log-5-epsilon 5
```

</details>

<details>
<summary><b>Rust</b></summary>

As a library, the package is `trex-re` and the crate it names is `trex`:

```toml
[dependencies]
trex-re = "0.4.1"
```

</details>

<details>
<summary><b>Python</b></summary>

The Python module installs from PyPI:

```text
pip install trex-re
```

```python
>>> import trex
>>> m = trex.Pattern(r"<\W:t>.*</=t>").find("say <div>hi</div> now")
>>> (m.start, m.end, m.text, m["t"])
(4, 17, '<div>hi</div>', 'div')
```

</details>

<details>
<summary><b>PowerShell</b></summary>

The PowerShell module installs from the PowerShell Gallery:

```powershell
Install-Module Trex
```

```powershell
PS> Select-TrexMatch '\R:t' -InputObject 'retried after 1500ms' | ForEach-Object { $_.Groups[0].Value.TotalSeconds }
1.5

PS> 'mail bob@x.com now' | Protect-TrexText '\E:e' -Keep e:domain
mail ****x.com now
```

</details>

## Why TREX

A regular expression reads bytes, so a number is written `[-+]?\d+(?:\.\d+)?`, the space between two items is `\s*`, and a capture is numbered by the position of its parenthesis. TREX reads tokens. The lexer finds where a number ends, whitespace does not appear in a pattern, and a capture has a name, so adding a group renumbers nothing.

A pattern can also require what a regular expression cannot. Here the closing tag must equal the opening one:

```console
$ trex scan '<\W:t>.*</=t>' --text '<div>hi</div>'
[0..13] "<div>hi</div>"  captures: t="div"
```

`\W:t` binds the tag's word to the register `t`, and `=t` requires a later token equal to it. The engine keeps registers per thread instead of backtracking. With a bind one token wide, scan time grew at 0.91x to 1.06x of linear from 25,000 to 6,400,000 tokens. A bind of unbounded width, `\W+:x =x`, grew quadratically from 500 to 8,000 tokens. [`examples/backref_scaling.rs`](https://github.com/Variably-Constant/trex/blob/main/examples/backref_scaling.rs) runs both, and [Differences from regular expressions](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/differences-from-regex/) maps each regex construct.

The [TREX and regular expressions](https://wiki.variablyconstant.com/trex/explanation/trex-and-regex/) page compares TREX with Python's `re` and PowerShell's .NET regex on four jobs, with examples for the command line, Rust, Python and PowerShell:

| Job | With a regex | TREX |
|---|---|---|
| Error lines from a client in `10.0.0.0/8` that took over half a second | Each number's range written out, plus code to compare `1.2s` with `500ms` | `"ERROR" "from" \I{in:10.0.0.0/8} "took" \R{>500ms}` |
| One IPv6 address written in short form and in full | Not practical: a backreference only matches identical text | `"from" \I:a .* "to" =ip a` |
| A function call with nested calls | Recursion in PCRE and Perl, balancing groups in .NET; not possible in Python's `re`, JavaScript, Go or RE2 | `\W \B(.*)` |
| `(a+)+b` on a run of `a` with no `b` | About four times slower for every two extra characters, in Python's `re` and in PowerShell | `("a"+)+ "b"` |

TREX does not backtrack, so the last pattern takes time in proportion to the length of the input.

## What a pattern can say

The construct families, each with the section that defines it. [`examples/patterns.rs`](https://github.com/Variably-Constant/trex/blob/main/examples/patterns.rs) runs each one against a real input and asserts its match count.

<details>
<summary><b>The pattern language</b></summary>

| Construct | Example | Reference |
|---|---|---|
| Token atoms | `\N` `\W` `\Q` `\I` `\E` `\T` `\{uuid}` `\{phone}` | [Tokens](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/tokens/) |
| Byte classes and byte-patterns inside one token | `\d`, `` `[A-Z]{2,4}-\d{1,4}` ``, `` `npm_[\a\d]{36}` `` | [The characters of a token](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/characters/) |
| Sequence, choice, repetition | `A B`, `A\|B`, `A*`, `A{2,4}` | [Sequences, choices and repetition](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/sequences-and-repetition/) |
| Value predicates | `\N{500..599}`, `\V{>=2.0,<3}`, `\Z{>1GiB}`, `\T{age<24h}` | [Conditions on a value](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/values/) |
| Quantities in any unit | `\{qty}{>5kg}` | [Quantities](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/quantities/) |
| Decoded content | `\{jwt}{alg:none}`, `\{base64}{bits>7}` | [Encoded text](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/encoded-text/) |
| Balanced groups | `\B(...)`, `\W \B(.*)` | [Brackets and structures](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/structures/) |
| Registers and back-references | `\W:t ... =t`, `=case t`, `=subnet a` | [Saved names](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/saved-names/) |
| Guards | `~"lit"`, `!~"lit"` | [Conditions on the surroundings](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/conditions-on-the-surroundings/) |
| Time assertions | `~during(@talk.wav: P)`, `~within{1s}(@db.log{zone=+02:00}: P)`, `~before{<2s}(@job.log: P)` | [Events in another file](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/events-in-another-file/) |
| Line position | `^ A`, `$ A` | [Positions](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/positions/) |
| Lenses | `@call`, `@block`, `@kv`, `@list` | [Short names](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/structures/#short-names) |
| Axis predicates and anchors | `\M{>6}`, `\F{entropy>0.8}`, `@seam`, `@echoed` | [Conditions on measurements](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/axis-conditions/) |
| Declared names and the library | `\{ticket}`, `\{iban}`; `let`, `kind`, `shape`, `rule` and `test` lines | [Pattern files](https://wiki.variablyconstant.com/trex/reference/pattern-files/) |
| Rewrite accessors | `${ip:octet1-2}`, `${email:domain}`, `${t:upper}` | [Parts of a value](https://wiki.variablyconstant.com/trex/reference/rewriting/templates/#parts-of-a-value) |

</details>

## Commands

`trex PATTERN FILE` is the default command. There are also twenty-two tools and seventeen axis commands. Every flag is in the [command reference](https://wiki.variablyconstant.com/trex/reference/cli/).

<details>
<summary><b>All commands</b></summary>

| Command | What it does |
|---|---|
| `trex PATTERN [FILE]...` | Prints the lines that match a word, a regular expression or a TREX pattern. |
| `scan` | Reports each match with its span and registers, as text, JSON, a template per match, or with context lines. |
| `grep` | Prints the lines a pattern finds, as GNU grep prints them. `-P` reads a raw search. |
| `resident` | Shows or stops the process a large `grep` leaves behind so the searches after it start warm, and turns it off or on for every run. |
| `head`, `tail`, `lines` | Print an input's first N lines, its last N lines, or the lines from A to B. `tail -f` follows a growing file. |
| `rewrite` | Replaces each match with a rendered template, in the files with `--in-place` or as a diff with `--dry-run`. |
| `redact` | Masks each match, keeping the named fields. |
| `templates` | Lists each distinct record shape once, with its count. |
| `infer` | Finds the most specific pattern every example matches. |
| `top`, `count-by`, `uniq` | Group matches by a rendered key. |
| `index` | Indexes a tree so a later scan opens only the files that can match. |
| `tokens` | Lists each token of an input with its kind, span and value. |
| `detect` | Names the types of an input, strongest first, each with its evidence, and the regions inside it. |
| `escape` | Writes the pattern that matches a text literally. |
| `lib` | Shows the shipped library. `--test` runs a pattern file's `test` lines. |
| `lenses` | Lists the lenses a lens expression can name, with what each reads. |
| `prefilter` | Tests which literals can occur in a file, with a Bloom, Cuckoo or Xor filter. |
| `grammar` | Parses an input against a token grammar, with semiring values. |
| `bpe` | Trains and applies a byte-pair-encoding subword tokenizer. |
| `magnitude`, `spectral`, `shape`, `orbit`, `seam`, `redundancy`, `stress`, `flow`, `observe`, `echo`, `relation`, `gravity`, `context`, `memory`, `siblings`, `clock`, `units` | Each reads one [property axis](https://wiki.variablyconstant.com/trex/reference/axes/). |

</details>

A build with `--features compress` adds `compress`, which reports the code length a context-mixing model assigns to the input.

## Architecture

```mermaid
flowchart LR
    subgraph lex ["one lex"]
        Bytes["input<br/>files, stdin, --text"]
        Enc["transcode<br/>UTF-8, UTF-16, UTF-32"]
        Lexer["lexer<br/>typed tokens, bracket mates"]
        Bytes --> Enc --> Lexer
    end
    subgraph run ["matching"]
        Router["router<br/>by pattern and measured cost"]
        Nfa["single-pass NFA<br/>no backtracking"]
        Fold["set-reachability fold<br/>balanced groups, fields, axes"]
        Gpu["CUDA scan<br/>token-kind patterns"]
        Router --> Nfa
        Router --> Fold
        Router --> Gpu
    end
    Pattern["pattern"] --> Parser["parser<br/>AST, program"] --> Router
    Lexer --> Router
    Nfa --> Out["matches<br/>spans, registers"]
    Fold --> Out
    Gpu --> Out

    style Bytes fill:#374151,stroke:#6b7280,color:#f9fafb
    style Enc fill:#1e3a8a,stroke:#3b82f6,color:#ffffff
    style Lexer fill:#1e3a8a,stroke:#3b82f6,color:#ffffff
    style Pattern fill:#374151,stroke:#6b7280,color:#f9fafb
    style Parser fill:#5b21b6,stroke:#8b5cf6,color:#ffffff
    style Router fill:#5b21b6,stroke:#8b5cf6,color:#ffffff
    style Nfa fill:#0f766e,stroke:#14b8a6,color:#ffffff
    style Fold fill:#0f766e,stroke:#14b8a6,color:#ffffff
    style Gpu fill:#9a3412,stroke:#ea580c,color:#ffffff
    style Out fill:#374151,stroke:#6b7280,color:#f9fafb
```

[The architecture page](https://wiki.variablyconstant.com/trex/explanation/architecture/) shows how the parts work together and lists every module, and [the engine](https://wiki.variablyconstant.com/trex/explanation/the-engine/) explains the two matchers.

<details>
<summary><b>What is the same everywhere</b></summary>

- The engine reads the significant tokens only and skips whitespace.
- A pattern that the graphics card cannot run is run by the engine, so the results are always the same.
- Lexing across cores is byte-identical to the serial lexer, and a chunked scan returns the whole-input match set.
- On the subset shared with a regular expression, the single-pass engine reports the `regex` crate's spans on all 20,000 generated cases in `tests/conformance.rs`.

</details>

## Performance

TREX, the `regex` crate, Python's `re` and Perl compile, test, find, count, capture, replace and split with the same patterns over one generated corpus. The computer has Windows 11 and a Ryzen 9 7900X. TREX is the default build with the GPU disabled. Each time is the sum over the 68 rows that every engine can run:

| Statements | Corpus | TREX | `regex` | Python `re` | Perl |
|---|---|---|---|---|---|
| 25,000 | 0.86 MB | 11.9 ms | 36.3 ms | 416.7 ms | 201.5 ms |
| 400,000 | 14.97 MB | 176.0 ms | 633.5 ms | 7,169.2 ms | 3,298.3 ms |

Over the 149 operations both TREX and `regex` can express, `regex` is faster on 73 and TREX on 76, and TREX finishes the set 3.65x to 3.69x faster across two passes. The harnesses in [`benches/`](https://github.com/Variably-Constant/trex/tree/main/benches) produce every row.

## Repository layout

| Path | Role |
|---|---|
| `src/` | The library, and the `trex` binary in `src/main.rs`. |
| `kernels/` | CUDA kernels compiled to PTX at build time. |
| `examples/` | Runnable examples. `patterns.rs` asserts every construct. |
| `tests/` | Integration tests. `wiki_examples.rs` runs every console block in this file and the wiki against the built binary. |
| `tests/documented/` | The files those console blocks read. |
| `benches/` | The harnesses that produce the performance figures above. |
| `wiki/` | The Hugo site. |
| `python/` | The crate behind the `trex-re` wheel, the `trex` package it builds into with its type stubs, and its pytest suites. |
| `powershell/` | The crate behind the `Trex` PowerShell module, and its Pester suites. |
| `_corpus/` | The English sample and the prior the `compress` feature compiles in. |

## Building and testing

```text
cargo build --release                          # default features: gpu, tandem, calibration
cargo build --release --no-default-features    # CPU only, no CUDA dependency
cargo build --release --features compress      # adds trex compress and its 21.6 MB prior
python tools/fetch_corpus.py                   # the real-file corpus the detection test reads, once
cargo test --profile release-test              # every test target, documented examples included
cargo clippy --all-targets --all-features
```

The detection test reads a corpus of real files of every format, four public sources pinned by commit and checksum that `tools/fetch_corpus.py` downloads into `target/corpus` (`TREX_CORPUS` names another directory); without it, that one test fails naming the script. The Python module builds from `python/` into the active virtual environment with `pip install maturin` and then `maturin develop --release -m python/Cargo.toml`.

The PowerShell module builds with [PWRS](https://github.com/Variably-Constant/PWRS) 1.1.0 from crates.io and `cargo pwrs` 1.2.0, `cargo install cargo-pwrs --version 1.2.0`, which builds a module on that release. In `powershell/`, `cargo pwrs build --release` builds the module into `target/pwrs/Trex` and `cargo pwrs test --release` runs its Rust tests and then its Pester suites, the documented PowerShell examples among them, in PowerShell 7 and in Windows PowerShell 5.1. The report suites compare the module's output with the command's, so `TREX_CLI` names a `trex` binary built from the same tree. A build of the module that names no flags is for the baseline CPU of its platform, so the module imports on any machine of that architecture; `tools/baseline_instructions.py path/to/trex_pwrs.dll` checks a built x86-64 library for that: no function but the kernels picked at run time, trex's and its crates', may hold an instruction past the baseline, read by function from the PDB, where the module's release profile writes line tables. On Windows such a build carries the C runtime inside. A `RUSTFLAGS` in the environment replaces the module's own flags, so a build that sets one names its CPU itself: `-C target-cpu=x86-64 -C target-feature=+crt-static` is the module as it ships for Windows.

| Feature | Default | Adds |
|---|---|---|
| `gpu` | On | The CUDA scan backend, through `cudarc`. A build made without an `nvcc` of CUDA 12.0 or later runs on the CPU. |
| `tandem` | On | CPU and GPU batch dispatch through the scheduler's hybrid join. It implies `gpu`. |
| `calibration` | On | Flynnel's per-host calibration table. A process's first dispatch reads the table or stores one, and prints on the standard error what it found unless `trex::notice` has a sink. Without it, each process measures its own profile, keeps nothing and prints nothing. |
| `compress` | Off | `trex compress`, the coder options of `trex seam`, and the 21.6 MB byte-ngram prior they read. It builds only from a checkout, since the published crate leaves the prior out. |

| Variable | Read by | Effect |
|---|---|---|
| `TREX_PARALLEL_LEX_THRESHOLD` | The lexer | The input size in bytes from which lexing runs across cores. |
| `TREX_TRACE` | Every route | Prints to standard error which route answered each call. |
| `TREX_SEAM_CLUSTER_REPORT` | The seam field | With a clustering vigilance set in `SeamConfig`, prints how many context classes it kept. |
| `TREX_KIND_COLOR` | `scan` | How much of a line the token kinds paint: `none`, `values` or `all`, as `--colors kind:*:LEVEL` sets for one run. |
| `NO_COLOR`, `TERM`, `COLORTERM` | `scan` | The color depth, as other terminal tools read them. |
| `VISUAL`, `EDITOR` | `-i` review | The editor that the reply `e` opens. |
| `CUDA_VISIBLE_DEVICES` | The CUDA driver | `-1` hides the device, so the default build runs on the CPU. |
| `TREX_REQUIRE_CUDA` | The build | `1` fails a Windows or Linux build whose CUDA kernel did not compile, naming why. |

## Platforms and MSRV

- Rust 1.98 or later, edition 2024.
- The command and the library are built and tested on Windows 11 x64, and the published crate builds with or without a CUDA toolkit.
- The CUDA backend is on Windows and Linux, the systems NVIDIA ships a CUDA toolkit for. Every Windows and Linux binary, wheel and module library of a release includes its kernel, built with CUDA 12.0, which loads on an NVIDIA driver of the 525 series or later. The macOS ones run on the CPU.
- The `gpu` feature compiles `kernels/scan.cu` at build time with an `nvcc` of CUDA 12.0 or later, the one on `PATH`, else in `$CUDA_PATH/bin`, else the newest installed toolkit, and loads it through the NVIDIA driver at run time. A build without one, or a machine without a device, runs on the CPU; `TREX_REQUIRE_CUDA=1` fails a Windows or Linux build that could not compile it.
- Python 3.11 or later, from stable-ABI wheels for Windows x64, Linux x64 (`manylinux_2_28`) and macOS arm64, each tested when it is built, and from the source distribution elsewhere.
- PowerShell 7 and Windows PowerShell 5.1, from one module with libraries for Windows x64, Linux x64 and macOS arm64. Its Pester suites pass on each.

## Wiki

The wiki is at **[wiki.variablyconstant.com/trex](https://wiki.variablyconstant.com/trex/)**, built from [`wiki/`](https://github.com/Variably-Constant/trex/tree/main/wiki) by the Variably Constant website's build. `.github/workflows/wiki-deploy.yml` publishes `wiki/redirects` to the wiki's old address, variably-constant.github.io/trex, on every push to main, so each page there sends readers to the same page on the wiki host.

It has a tutorial, guides in eight groups by task, explanations, and reference pages for the commands, the pattern syntax, the library API, the Python module, the PowerShell module and each property axis.

## Credits and influences

- The conformance tests compare the spans of the single-pass engine with those of the [regex](https://github.com/rust-lang/regex) crate's PikeVM, and the engine lays out a loop as that crate's compiler does.
- The set-reachability fold is the operational form of Antimirov's partial derivatives, over a token alphabet with a register environment.
- [ignore](https://crates.io/crates/ignore), ripgrep's directory walker, applies `.gitignore` and `.ignore` rules to every directory argument.
- [cudarc](https://crates.io/crates/cudarc) loads the PTX kernel and drives the device.
- [Flynnel](https://crates.io/crates/flynnel) schedules the parallel lexer and the tandem CPU and GPU dispatch.
- [PyO3](https://github.com/PyO3/pyo3) and [maturin](https://github.com/PyO3/maturin) build the Python module.
- [PWRS](https://github.com/Variably-Constant/PWRS) builds the PowerShell module.

## Use of AI tools

The author used Claude (Anthropic) via the Claude Code CLI for code development assistance, documentation drafting, and benchmark scripting during the preparation of this repository. All design decisions and the final content were determined by the author. The implementation, the tests and the benchmark results were verified through zero-warning `cargo clippy` in four feature configurations, `cargo test` of every target in the default and `compress` builds, a test that runs every documented command against the built binary, the PowerShell module's Pester suites in PowerShell 7 and Windows PowerShell 5.1, and end-to-end runs of the release binaries on Windows 11 x64.

## License

MIT, as written in [`LICENSE-MIT`](https://github.com/Variably-Constant/trex/blob/main/LICENSE-MIT).

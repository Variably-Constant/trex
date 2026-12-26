---
title: Architecture
linkTitle: Architecture
weight: 40
---

TREX is one Rust crate, `trex-re`. The command, the Python package and the PowerShell module all use it, so they find the same matches.

## From a file to a match

| Step | What TREX does | Modules |
|---|---|---|
| Open the file | Opens archives, and converts other encodings to UTF-8. | `files`, `archive`, `encoding` |
| Detect the type | Reads a database, a sound or a program as its own kind of tokens. | `detect`, `lens` |
| Read the pattern | Detects its kind, and compiles it. | `pattern_reading`, `parser` |
| Divide the text | Makes the tokens, and finds the partner of each bracket. | `lexer`, `parallel_lex` |
| Compare | Compares the pattern with the tokens. | `nfa`, `engine` |
| Write the result | Writes the matches as text, as JSON or with a template. | `report`, `rewrite` |

| Page | Contents |
|---|---|
| [Modules](modules/) | All modules of the crate, with one sentence for each. |

## Ways to run a search

The Rust crate has several functions for a search. All of them find the same matches:

| Function | Use it for |
|---|---|
| `scan` | One text in memory. This is the usual way. |
| `scan_in` | Several searches in one text. TREX keeps the tokens between the searches. |
| `StreamScanner`, `scan_chunked` | Data that arrives in pieces. |
| `scan_dual_grain` | Measurements. One thread reads the tokens, and a second one compares them. |
| `scan_with_backend` | A choice between the processor and a graphics card. |
| `gpu::GpuTokens` | Many patterns for one text in the memory of a graphics card. |
| `tandem::scan_batch_tandem` | Many texts, divided between the processor and a graphics card. |
| `PatternSet` | Many patterns in one pass. |

The [Rust reference](../../reference/rust/) has an example for each.

## Graphics cards

A program with TREX contains the code for the graphics card, so a computer needs only the driver of the card. If the card cannot run a
pattern, TREX uses the processor.

| Language | When it uses the card |
|---|---|
| Command line | Only with `--gpu`. |
| Rust | Only with `scan_with_backend`, `GpuTokens` or `scan_batch_tandem`. |
| Python, PowerShell | When the card was faster in the first searches of this text size. |

## The same matches as a regular expression

A TREX pattern can use forms that a regular expression has too, such as words, numbers, `|`, `*` and `*?`. For such patterns, the first
[engine](../the-engine/) finds the same matches as the Rust crate `regex`. The test
[conformance.rs](https://github.com/Variably-Constant/trex/blob/main/tests/conformance.rs) compares both with 20,000 random patterns.

The second engine can give a different result if a pattern has a shortest repetition, such as `*?`, inside another repetition. It then
finds several short matches in place of one.

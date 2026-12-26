---
title: Reference
linkTitle: Reference
weight: 3
sidebar:
  open: true
---

The reference describes every command, option, pattern and function, each with a tested example. The [guides](../how-to/) show how to
solve a task with them.

`trex PATTERN FILE` is the command for most searches. [The default command](cli/the-default-command/) describes which patterns it
accepts and what it prints.

## Command line and languages

| Page | Contents |
|---|---|
| [Command line](cli/) | The default command, and all other commands with their options. |
| [Rust](rust/) | The crate `trex-re`, which contains TREX as a library. |
| [Python](python/) | The package `trex-re`, with patterns, matches and files. |
| [PowerShell](powershell/) | The module `Trex`, with a cmdlet for each task. |

## Patterns

| Page | Contents |
|---|---|
| [Pattern syntax](pattern-syntax/) | Every kind of token, condition and operator that a pattern can have. |
| [Axes](axes/) | Properties of a text that TREX can measure, such as the size of numbers or the depth of brackets. |
| [Pattern files](pattern-files/) | Files with names for your own formats, and with rules. |
| [Building patterns](building-patterns/) | Patterns that TREX makes from examples. |

## Searching and changing text

| Page | Contents |
|---|---|
| [Matching](matching/) | What a match is, the kinds of output, and how a folder is searched. |
| [Parts of a file](parts-of-a-file/) | Reading only the first lines, the last lines or a range of lines. |
| [Follow a growing file](follow-a-file/) | Reading the lines that a program adds to a log. |
| [Tokens, lenses and records](records/) | How TREX divides a text, and how to find whole records. |
| [Counts, sums and averages](aggregates/) | Groups of matches, with a calculation for each group. |
| [Rewriting](rewriting/) | Replacing each match with a new text. |
| [Redaction](redaction/) | Masking private data. |

## Unknown files and other tools

| Page | Contents |
|---|---|
| [Detection](detection/) | Finding the type of a file from its contents. |
| [Tools](tools/) | Indexes, streams, grammars, subword tokenizers, prefilters and compression. |

---
title: Command line
linkTitle: CLI
weight: 10
---

Start with [the default command](the-default-command/). `trex PATTERN FILE` accepts a word, a piece of text, a regular
expression or a TREX pattern, and prints the lines with a match:

```console
$ cat server.log
2026-03-02 08:00:01 INFO 10.0.0.7 logged in
2026-03-02 08:00:09 ERROR 10.0.0.12 login failed after 1450ms
$ trex failed server.log
2026-03-02 08:00:09 ERROR 10.0.0.12 login failed after 1450ms
```

## Commands

| Command | What it does |
|---|---|
| [`trex PATTERN FILE`](the-default-command/) | Prints the lines with a match. |
| [`trex scan`](scan/) | Prints each match, with its place and its saved values. |
| [`trex grep`](grep/) | Prints the same lines as GNU grep. |
| [`trex head`, `tail`, `lines`](head-tail-lines/) | Prints a part of a file. |
| [`trex rewrite`, `redact`](rewrite-and-redact/) | Changes matches, or masks them. |
| [`trex top`, `count-by`, `uniq`](count-top-uniq/) | Counts matches in groups. |
| [`trex templates`, `infer`](templates-and-infer/) | Lists the forms of lines, or makes a pattern from examples. |
| [`trex tokens`, `detect`, `lenses`, `lib`, `escape`](tokens-and-detect/) | Shows how TREX reads an input. |
| [`trex index`, `prefilter`, `grammar`, `bpe`, `compress`](other-tools/) | Smaller tools. |
| [`trex spectral`, `seam`, `echo` and others](axis-commands/) | Measures one property of a text. |
| [`trex resident`](background-process/) | Controls the process that makes repeated searches faster. |
| [Environment variables](environment-variables/) | Change the memory, the folder for temporary data, and other settings of every command. |

## Options of every command

| Option | Effect |
|---|---|
| `-h`, `--help` | Prints the options. `trex --help` prints the options of all commands. |
| `--` | Ends the options. A pattern, a text or a file name after it can start with a dash. |
| `--now TIME` | Uses this time in place of the present time, for patterns such as `\T{age<2h}`. |
| `--tz OFFSET` | The time zone of the times that name no zone, such as `+02:00`. |
| `--date-order dmy` | Reads `03/04/2026` as April 3. `mdy` reads it as March 4. |

`trex --version` prints the version. A command prints an error for an option that it does not have.

## Input

| Form | What it reads |
|---|---|
| `FILE` | A file. Most commands accept several. |
| `FOLDER` | The files in a folder, without hidden files, ignored files and binary files. |
| `-` | The standard input. Most commands also read it when no file is given. |
| `--text TEXT` | The text itself. The default command, `grep`, `head`, `tail`, `lines`, `infer` and `siblings` do not have this option. |

TREX converts UTF-16 and UTF-32 to UTF-8. [Text encodings](../detection/text-encodings/) describes how it recognizes
them.

## Output

A list is complete, with two exceptions. If a text is long, the [supertokens of
`--grain super`](axis-commands/#the-units-of---grain-super) and the places of `trex observe --field` are a selection at equal
distances. The line above such a list gives the distance.

The axis commands have `--limit N`. It prints the first N lines of a list, and then the number of lines that were left out.

## Exit status

The exit status is the number that a command gives to the shell when it ends.

| Status | Default command and `trex grep` | Other commands |
|---|---|---|
| `0` | At least one line has a match. | The command worked. |
| `1` | No line has a match. | An error, such as a missing file. |
| `2` | An error, such as a missing file. | Not used. |

`trex scan`, `trex rewrite` and `trex redact` also give `0` when nothing matches. With `--require-match`, they then give `1`.

## Install

`cargo install trex-re` compiles the command and installs it. The
[release page](https://github.com/Variably-Constant/trex/releases/latest) has finished programs for Windows (x64), Linux (x64) and
Mac (Apple silicon). The Linux program needs glibc 2.28 or later, as in Debian 10, Ubuntu 20.04 and RHEL 8.

On Windows, a compiled command needs the Visual C++ runtime. With this setting, the command contains the runtime, and it also
starts faster:

```sh
RUSTFLAGS="-C target-feature=+crt-static" cargo install trex-re
```

In PowerShell, set the variable first: `$env:RUSTFLAGS = '-C target-feature=+crt-static'`.

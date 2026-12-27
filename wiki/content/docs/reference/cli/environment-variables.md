---
title: Environment variables
linkTitle: Environment variables
weight: 12
---

| Variable | Value | Effect |
|---|---|---|
| `TREX_RESIDENT` | `off` | Does not use or start the [background process](../background-process/). |
| `TREX_LATTICE_MEMORY` | `2GB`, `1/16` or `0` | The most memory for the results that TREX keeps between searches: a size, a part of the memory, or nothing. |
| `TREX_SPILL_DIR` | A folder | The folder for temporary data that does not fit into memory. The default is the system's folder. |
| `TREX_CPU_MAX` | A name from the table below | The newest processor instructions that TREX uses. |
| `TREX_CPU_EXTRAS` | `none` | Does not use special instructions that only some processors have. |
| `TREX_PARALLEL_LEX_THRESHOLD` | A number of bytes | From this size, TREX uses several processor cores to divide a text into tokens. |
| `TREX_KIND_COLOR` | `none`, `values` or `all` | Which tokens of a line have a [color](../../matching/color-and-statistics/): none, only values such as numbers, or all. |
| `TREX_TRACE` | `1` | Prints to standard error how `trex scan` did each search, such as [which engine](../../../explanation/the-engine/) it used. `0` turns it off. |

The variables also work for the Python package and the PowerShell module. A variable without a value has no effect.

TREX stops when a value is not correct, and the message has the values that it takes. For `TREX_LATTICE_MEMORY=lots`, it
is:

`trex: TREX_LATTICE_MEMORY: "lots" is not a size; it takes a size such as 2GB or 512MiB, a share such as 1/16, or 0`

In Python, `import trex` raises a `ValueError` with this message. In PowerShell, `Import-Module Trex` fails with it.

## Variables of other programs

TREX also reads these variables, which many programs use:

| Variable | Effect |
|---|---|
| `NO_COLOR` | TREX prints no colors on a terminal. `--color=always` still prints them. |
| `TERM`, `COLORTERM` | The number of colors that the terminal has. |
| `GREP_COLORS` | The colors of the default command and `trex grep`, in the format of GNU `grep`. |
| `VISUAL`, `EDITOR` | The editor that opens when you change a text in a [review](../../rewriting/review/). |
| `CUDA_VISIBLE_DEVICES` | With `-1`, TREX finds no graphics card and uses the processor. |

## Values of `TREX_CPU_MAX`

TREX tests the processor and uses the best instructions it has. This variable is for tests, and for a virtual machine
that reports instructions it does not have.

| Processor | Values |
|---|---|
| Intel and AMD | `scalar`, `x86-64`, `x86-64-v2`, `x86-64-v3`, `x86-64-v4` |
| ARM | `scalar`, `neon` |
| All | `native`, which is the default. |

## For `trex compress` on a graphics card

| Variable | Effect |
|---|---|
| `TREX_GPU_CHUNK` | The size of one piece in bytes. |
| `TREX_GPU_OVERLAP` | The bytes before a piece that the model reads first. |

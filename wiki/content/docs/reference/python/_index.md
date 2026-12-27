---
title: Python
linkTitle: Python
weight: 12
---

The Python package `trex-re` uses the same patterns as the `trex` command. The name of the module is `trex`.

## Install

```console
$ pip install trex-re
```

TREX needs Python 3.11 or later.

| System | What pip installs |
|---|---|
| Windows (x64) | A compiled package. Its library has a digital signature. |
| Linux (x64, glibc 2.28 or later) | A compiled package. |
| Mac with Apple silicon (macOS 11 or later) | A compiled package. |
| Other systems | The source code. pip compiles it, which needs the [Rust compiler](https://rustup.rs). |

The package includes type hints, so an editor shows the arguments and the result of each function.

## First example

```console
$ cat app.log
09:14:02 INFO GET /orders took 120ms
09:14:05 WARN GET /orders took 2400ms
09:14:09 INFO GET /cart took 95ms
09:14:11 WARN GET /cart took 1700ms
```

This program finds each request that took longer than one second:

```python
>>> import trex
>>> slow = trex.Pattern(r"\T:time .*? \L:page \W \R{>1s}:took")
>>> for line in open("app.log"):
...     m = slow.find(line)
...     if m:
...         print(m["time"], m["page"], m.value("took", unit="ms"))
09:14:05 /orders 2400
09:14:11 /cart 1700
```

`Pattern` compiles the pattern once. `find` returns the first match in a text, or `None`. `m["page"]` is the text of a saved
name, and `m.value("took", unit="ms")` is a number.

Write the pattern as a raw string, `r"..."`. Python then keeps each backslash as it is.

## Pages

| Page | Contents |
|---|---|
| [Text, bytes and positions](text-and-bytes/) | What you can search, and what the positions count. |
| [Pattern](pattern/) | Compiling a pattern, and searching a text with it. |
| [Match](match/) | The text, the position and the saved names of a match. |
| [Files](files/) | Searching files, reading a part of a file, and following a log. |
| [Changes and masks](changes/) | Replacing or hiding matches in texts and files. |
| [Pattern sets and streams](sets-and-streams/) | Searching for many patterns, and searching data in pieces. |
| [Declarations and rules](declarations-and-rules/) | Pattern files, your own tokens, and rules with findings. |
| [Tokens and file types](tokens-and-file-types/) | The tokens of a text, its type, and patterns from examples. |
| [Grammars, encoders, indexes and filters](tools/) | The classes `Grammar`, `Bpe`, `Index` and `Prefilter`. |
| [Input](input/) | Keeping a text in memory for several searches. |
| [Axes](axes/) | The functions of `trex.axes`, which measure a text. |

## Errors and warnings

| Error | Cause |
|---|---|
| `ValueError` | The pattern, a template or an option is not correct. The message names the position. |
| `KeyError` | The pattern does not save this name. |
| `TypeError` | The input is not a text, bytes or a [`trex.Input`](input/). |
| `OSError` | A file cannot be read or written. |

```python
>>> try:
...     trex.Pattern(r"\N{>=100")
... except ValueError as error:
...     print(error)
pattern error at byte 8: expected '}' to close the condition
To find this text itself, put it in quotes: "\\N{>=100"
>>> try:
...     trex.Pattern(r"\{emial}")
... except ValueError as error:
...     print(error)
pattern error at byte 2: unknown name \{emial}; did you mean \{email}?
This is read as a TREX pattern; for a regular expression, give bytes=True or write it /PATTERN/
```

The second line of a message depends on the text. A correct regular expression gets the way to search with it. A text that
is not a correct regular expression gets the pattern in quotes, which finds the text itself.

A problem that does not stop the work is a `trex.TrexWarning`. One example is a fix that TREX does not write because it
overlaps another one. Another example is a column of `group_by` that has no value for one of the keys.

## Settings

| Function | Effect |
|---|---|
| `trex.set_now(seconds)` | Sets the time that `now` and `age` mean in a pattern, in seconds since 1970. `None` is the clock of the computer. |
| `trex.set_tz_offset(seconds)` | Sets the time zone of times without one, in seconds east of UTC. |
| `trex.set_date_order("dmy")` | Reads `03/04/2026` as April 3. With `"mdy"`, it is March 4. |
| `trex.set_lattice_memory("512MiB")` | Limits the memory for texts that TREX [keeps between searches](input/#the-memory-limit). |
| `trex.device_available()` | Returns `True` when the computer has an NVIDIA graphics card that TREX can use. |
| `trex.version()`, `trex.__version__` | The version of TREX. |

TREX also reads its [environment variables](../cli/environment-variables/) when Python imports it. With a wrong value,
`import trex` raises a `ValueError` that has the correct values.

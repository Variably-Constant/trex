---
title: Input
linkTitle: Input
weight: 10
---

A search first divides the text into tokens. A `trex.Input` keeps these tokens, so the next search of the same text is faster:

```console
$ cat app.log
09:14:02 INFO GET /orders took 120ms
09:14:05 WARN GET /orders took 2400ms
```

```python
>>> import trex
>>> with trex.Input.from_file("app.log") as log:
...     print(len(trex.Pattern(r"\R{>1s}").scan(log)), len(trex.Pattern('"WARN"').scan(log)))
1 1
```

An `Input` is useful for several searches of one large text. For a single search, use the text itself.

## Make an Input

| Call | Contents | Results |
|---|---|---|
| `trex.Input(text)` | A `str` or `bytes`. | The type of the text. |
| `trex.Input.from_file(path)` | The text of a file, as [`trex.read`](../text-and-bytes/#read-a-file) returns it. | `str` |
| `trex.Input.from_file(path, map=True)` | The bytes of the file, without a copy in memory. | `bytes` |
| `trex.Input(buffer)` | A `bytearray`, a `memoryview` or an `mmap`, without a copy. | `bytes` |

An `Input` can take the place of a text in every search, count and change, and in the functions of [`trex.axes`](../axes/).

| Attribute | Contents |
|---|---|
| `nbytes` | The size of the text in bytes. |
| `kept_nbytes` | The memory for the tokens and the other results that it keeps. |
| `close()`, `closed` | Releases the memory. A later search with this `Input` is a `ValueError`. |

A `with` block closes the `Input` at its end.

A match that was found in an `Input` has no `path`, also when the text came from a file.

## A buffer or a mapped file

The bytes of a buffer can change between two searches. Each search reads the present bytes:

```python
>>> data = bytearray(b"took 120ms")
>>> view = trex.Input(data)
>>> duration = trex.Pattern(r"\R")
>>> duration.find(view).text
b'120ms'
>>> data[5:8] = b"999"
>>> duration.find(view).text
b'999ms'
```

- While the `Input` is open, you cannot change the length of the buffer. Python raises a `BufferError`.
- During a search of a buffer, no other Python thread runs, so no thread can change the bytes at that moment.
- Another program that writes into a mapped file during a search can cause wrong results. Search a copy of the bytes in this case.

## The memory limit

TREX uses at most one sixteenth of the memory of the computer for kept tokens. When this memory is full, it releases some
tokens, and makes them again when a search needs them. The results are the same.

`trex.set_lattice_memory` changes the limit:

| Value | Limit |
|---|---|
| `"4GiB"`, `"512MiB"` | This size. |
| `"1/16"` | One sixteenth of the memory that the program can use. |
| `"0"` | TREX keeps nothing. |
| `1000000` | This number of bytes. |

TREX also keeps the tokens of a `str` or `bytes` that you search a second time.

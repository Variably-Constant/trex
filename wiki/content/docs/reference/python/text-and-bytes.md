---
title: Text, bytes and positions
linkTitle: Text and bytes
weight: 1
---

Each function takes a `str`, `bytes`, or a [`trex.Input`](../input/). The result has the type of the input:

| Input | Text of a match | `start` and `end` count |
|---|---|---|
| `str` | `str` | Characters. |
| `bytes` | `bytes` | Bytes. |

```python
>>> import trex
>>> address = trex.Pattern(r"\I")
>>> text = "café 10.0.0.5"
>>> m = address.find(text)
>>> m.span(), text[m.start:m.end]
((5, 13), '10.0.0.5')
>>> address.find(text.encode()).span()
(6, 14)
```

The letter `é` is one character and two bytes in UTF-8, so the two positions are different. A match in a `str` also has the
position in bytes: `byte_start`, `byte_end` and `byte_span()`.

## Read a file

`trex.read(path)` returns the text of a file. It [converts](../../detection/text-encodings/) UTF-16 and other encodings, as a
search of the file does:

```console
$ cat app.log
09:14:02 GET /orders from 10.0.0.5
09:14:05 GET /cart from 10.0.0.7
```

```python
>>> text = trex.read("app.log")
>>> [m.text for m in address.scan(text)]
['10.0.0.5', '10.0.0.7']
```

For a binary file, use `bytes`: `address.scan(open(path, "rb").read())`.

A text file can also have a few bytes that are not text, for example after a write error. `trex.read` raises a `ValueError`
for it. A search with `path=` reads the file:

- Such bytes are shown as the character `U+FFFD`.
- `start` and `end` count the characters of the shown text, and `byte_start` and `byte_end` the bytes of the file.
- `rewrite_file` keeps these bytes as they are.

Many functions also take the file itself, with `path=`. [Files](../files/) lists them.

## Search a part of the text

These arguments select a [part of the text](../../parts-of-a-file/). Use only one of them in a call:

| Argument | Part |
|---|---|
| `head=10` | The first ten lines. |
| `tail=10` | The last ten lines. |
| `lines="3..8"` | Lines 3 to 8. |
| `record="paragraph"` | With one of the others: counts [paragraphs or another unit](../../records/record-units/) in place of lines. |

```python
>>> [(m.text, m.line) for m in address.scan(text, tail=1)]
[('10.0.0.7', 2)]
```

The position and the line number of a match are those of the whole text.

## Threads

Other Python threads run while TREX searches a `str` or `bytes`, because the search releases the interpreter lock (GIL). An
[`Input` over a buffer](../input/#a-buffer-or-a-mapped-file) is the exception.

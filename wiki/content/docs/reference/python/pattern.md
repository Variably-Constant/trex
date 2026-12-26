---
title: Pattern
linkTitle: Pattern
weight: 2
---

`trex.Pattern(source)` compiles a pattern. `trex.parse(source)` does the same. The examples search this text:

```console
$ cat app.log
09:14:02 INFO GET /orders took 120ms
09:14:05 WARN GET /orders took 2400ms
09:14:09 INFO GET /cart took 95ms
09:14:11 WARN GET /cart took 1700ms
```

```python
>>> import trex
>>> log = open("app.log").read()
>>> slow = trex.Pattern(r"\R{>1s}")
>>> [m.text for m in slow.scan(log)]
['2400ms', '1700ms']
```

## Arguments

| Argument | Effect |
|---|---|
| `lib=` | Uses the names of a [pattern file](../../pattern-files/). The value is a path, a folder, a [`Library`](../declarations-and-rules/), or a list. |
| `tokens=True` | Reads the source as a TREX pattern. |
| `bytes=True` | Reads the source as a [regular expression](../../pattern-syntax/regular-expressions/) for bytes. |
| `decode=True` | With `bytes=True`, converts a file to UTF-8 before the search. |

Without `tokens` and `bytes`, TREX finds out which of the two the source is, as the
[default command](../../cli/the-default-command/) does. `reading` shows the result:

```python
>>> trex.Pattern(r"\I").reading, trex.Pattern(r"[a-z]+\d").reading
('tokens', 'bytes')
```

Give a single word its own quotation marks: `trex.Pattern('"timeout"')`. Without them, the word is read as single letters and
finds nothing.

## Search

| Method | Result |
|---|---|
| `is_match(text)` | `True` if the pattern matches somewhere in the text. |
| `find(text)` | The first [`Match`](../match/), or `None`. |
| `scan(text)` | A list with all matches. |
| `find_iter(text)` | A `Matches` iterator over the same matches. `len()` of it is their number. |
| `grep(text)` | An iterator over the [lines](../files/#line) with a match. With `path=`, it searches files. |
| `split(text)` | A list with the text between the matches. |
| `splitn(text, 3)` | The same with at most three pieces. The last piece contains the rest. |

`captures` is another name for `find`, and `captures_iter` for `find_iter`.

```python
>>> slow.is_match(log), len(slow.find_iter(log))
(True, 2)
>>> trex.Pattern('","').split("ann,ben,cat")
['ann', 'ben', 'cat']
>>> trex.Pattern('","').splitn("ann,ben,cat", 2)
['ann', 'ben,cat']
```

### Options of a search

| Argument | Methods | Effect |
|---|---|---|
| `head=`, `tail=`, `lines=`, `record=` | All except `split` and `splitn` | Searches only a [part of the text](../text-and-bytes/#search-a-part-of-the-text). |
| `longest_end=True` | `find`, `scan`, `find_iter`, `grep` | Also gives each match its [longest end](../match/#position). |
| `backend="cpu"`, `"gpu"` | `scan`, `find_iter`, `grep` | Chooses the [CPU or the GPU](../../matching/backends/). The default is `"auto"`. |
| `chunk_size=`, `dual_grain=True` | `scan`, `find_iter` | Options for tests of the engine. The matches stay the same. |

## Count

| Method | Result |
|---|---|
| `count_by(key, text)` | A list of pairs: the key and the number of matches. |
| `group_by(key, text)` | A list of [`Group`](#group) objects, which can also have sums and averages. |
| `distinct(key, text)` | A list of the different keys. |

```python
>>> request = trex.Pattern(r"\L:page \W \R:took")
>>> request.count_by("${page}", log)
[('/cart', 2), ('/orders', 2)]
>>> for group in request.group_by("${page}", log, max="took", duration_unit="ms"):
...     print(group.key, group.count, group.max["took"])
/cart 2 1700
/orders 2 2400
```

[Counts, sums and averages](../../aggregates/) describes the keys and the columns. The arguments are:

| Argument | Effect |
|---|---|
| `path=` | Counts in files in place of a text. |
| `order="count"` | Puts the largest group first. The default is `"key"`. |
| `limit=5` | Returns only the first five groups. |
| `sum=`, `avg=`, `min=`, `max=` | The saved name for this column, or a list of names. |
| `percentiles={"took": (50, 95)}` | The saved name and its percentiles. |
| `percentile_method=` | `"nearest"`, `"linear"`, `"lower"` or `"hybrid"`. |
| `duration_unit="ms"` | The unit of durations: `"ns"`, `"ms"` or `"s"`. |
| `binary=True` | Also reads binary files. |

### Group

| Attribute | Contents |
|---|---|
| `key`, `count` | The key, and the number of matches. |
| `sum`, `avg`, `min`, `max` | A `dict` with the value for each saved name. |
| `percentiles` | A `dict` for each saved name, with the value of each percentile. |
| `to_dict()` | The group as a `dict`. |

## Change and mask

`rewrite`, `redact` and the methods for files are on [Changes and masks](../changes/).

## Read fields

`records(text)` returns the saved names of each record. A pattern from [`trex.infer`](../tokens-and-file-types/#infer) also
marks where each record starts:

```python
>>> request.records(log)[0]
{'lines': [0], 'values': {'page': '/orders', 'took': '120ms'}}
```

## Attributes

| Attribute | Contents |
|---|---|
| `source` | The source of the pattern. |
| `reading` | `"tokens"` for a TREX pattern, `"bytes"` for a regular expression. |
| `reason` | Why TREX chose this reading. |
| `capture_names()` | The saved names, in the order of the pattern. |
| `fields` | A `dict` for each field that `records` reads. |

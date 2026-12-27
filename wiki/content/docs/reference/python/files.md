---
title: Files
linkTitle: Files
weight: 4
---

These functions read files themselves, with `path=`. The path is a file, a folder, or a list of both. The examples read two
files:

```console
$ cat app.log
09:14:02 INFO GET /orders took 120ms
09:14:05 WARN GET /orders took 2400ms
09:14:09 INFO GET /cart took 95ms
09:14:11 WARN GET /cart took 1700ms
$ cat old.log
08:59:58 INFO GET /cart took 88ms
09:01:12 WARN GET /cart took 3100ms
```

## Search files

`grep` returns each line with a match, as the [default command](../../cli/the-default-command/) prints it:

```python
>>> import trex
>>> slow = trex.Pattern(r"\R{>1s}")
>>> for line in slow.grep(path=["app.log", "old.log"]):
...     print(line.path, line.number, line.text)
app.log 2 09:14:05 WARN GET /orders took 2400ms
app.log 4 09:14:11 WARN GET /cart took 1700ms
old.log 2 09:01:12 WARN GET /cart took 3100ms
```

`grep` searches each file as one text, so a match can continue on the next line. The result is then the line where the
match starts. The default command searches each line alone. To do the same in Python, use `is_match` on each line.

| Argument | Effect |
|---|---|
| `before=2`, `after=2`, `context=2` | Also returns lines around each match. |
| `invert=True` | Returns the lines without a match. |
| `whole_line=True` | Returns a line only if the pattern matches the whole line. |
| `max_count=10` | Stops after ten matches in each file. |
| `head=`, `tail=`, `lines=` | Searches only a [part of each file](../text-and-bytes/#search-a-part-of-the-text). |
| `record="paragraph"` | Returns the whole [paragraph or another unit](../../records/record-units/) in place of the line. |

In a folder, `grep` leaves out hidden files, binary files, and files that `.gitignore` names. These arguments are the same in
all functions that read folders:

| Argument | Effect |
|---|---|
| `globs=["*.ini"]` | Reads only files with these names. `"!*.bak"` leaves out names. |
| `hidden=True` | Also reads hidden files. |
| `no_ignore=True` | Also reads files that `.gitignore` names. |
| `binary=True` | Also reads binary files. |
| `no_open=True` | Reads an archive, a compressed file or a program as the bytes that it is. |

These functions read each file in an archive, and the text in a compressed file such as `app.log.gz`. A search also reads
every part of a program or a database that you name. `grep` then returns each text of a program, and each row of a table,
as a line:

```python
>>> for line in trex.Pattern("connection").grep(path="libreport.so"):
...     print(line.path, line.text)
libreport.so/.rodata connection to 192.0.2.15:9100 failed
```

### Line

| Attribute | Contents |
|---|---|
| `path`, `number` | The file and the line number. `path` is `None` for a text. |
| `text` | The line without its line end. |
| `is_match` | `False` for a line that was added by `before`, `after` or `context`. |
| `matches` | A list with each [`Match`](../match/) that starts on this line. |

## Search records

`trex.query` returns whole records that contain some patterns and not others. A record is a line, or a larger unit:

```python
>>> for record in trex.query(r'"/cart"', path="app.log", exclude=r"\R{<1s}"):
...     print(record.line, record.text)
4 09:14:11 WARN GET /cart took 1700ms
```

| Argument | Effect |
|---|---|
| `require="all"` | Needs every pattern of the list. `"any"` is the default, and `"none"` needs records without them. |
| `at_least=2` | Needs two or more of the patterns. |
| `exclude=` | A pattern, or a list of patterns, that the record must not contain. |
| `record="paragraph"` | The [unit](../../records/record-units/) of a record. |
| `record_start=`, `record_span=` | A [pattern](../../records/) for the start of a record, or for the whole record. |
| `max_count=10` | Returns only the first ten records. |
| `lib=`, `bytes=True`, `decode=True` | The arguments of [`Pattern`](../pattern/#arguments), for each pattern in the call. |

A `Record` has these attributes:

| Attribute | Contents |
|---|---|
| `path`, `line` | The file, and the line on which the record starts. |
| `start`, `end`, `byte_start`, `byte_end` | Its position. |
| `text` | The record. |
| `patterns` | The patterns that were found in it. |
| `to_dict()` | The record as a `dict`. |

`trex.records(text, unit)` returns the start and the end of each record, without a search.

## Read files

| Function | Result |
|---|---|
| `trex.read(path)` | The text of a file, [converted](../text-and-bytes/#read-a-file) if necessary. |
| `trex.head(5, path=...)`, `trex.tail(5, path=...)` | The first, or the last, five lines. |
| `trex.lines("3..8", path=...)` | Lines 3 to 8. |
| `trex.files(folder)` | A list with the files that a search of this folder reads. |

```python
>>> print(trex.tail(1, path="old.log"), end="")
09:01:12 WARN GET /cart took 3100ms
>>> trex.files(["app.log", "old.log"])
['app.log', 'old.log']
```

`trex.files("release.zip")` lists the files inside an archive, and `trex.files("release.zip/config")` the ones in a folder of
it. Every function with `path=` reads a file by such a path, for example `release.zip/README.txt`.

- For one named binary file, `trex.files` raises a `ValueError`. `binary=True` lists it.
- `trex.read`, `trex.head`, `trex.tail` and `trex.lines` raise a `ValueError` for a file with bytes that are not text. A
  pattern can still search it with `path=`.

`trex.files` has more arguments to choose files:

| Argument | Effect |
|---|---|
| `types=["py"]`, `types_not=["py"]` | Only, or not, files of a [type](../../matching/files-and-folders/#choose-files), such as `py` for Python. |
| `texture=["code"]`, `texture_not=["prose"]` | Only, or not, files with this [texture](../../matching/texture/). |
| `sort="modified"` | The order: `"path"`, `"modified"`, `"accessed"` or `"created"`. |
| `reverse=True` | Turns the order around. |

`trex.texture(path=...)` returns the texture of one file.

## Follow a file

These functions wait at the end of the file and return each new line or match.
[Follow a growing file](../../follow-a-file/) describes what happens when the file is replaced:

| Function | Each item |
|---|---|
| `trex.follow(pattern, path)` | A [`Match`](../match/) in a new line. |
| `trex.follow_lines(path, tail=0)` | A new [`Line`](#line). |
| `trex.follow_rewrite(pattern, template, path)` | A new line with the changes, as a `str`. |
| `trex.follow_redact(pattern, path)` | A new line with the masks, as a `str`. |

```python
>>> new = trex.follow(slow, "app.log")
>>> with open("app.log", "a") as log:
...     _ = log.write("09:14:20 WARN GET /orders took 5100ms\n")
>>> next(new).text
'5100ms'
```

| Argument | Effect |
|---|---|
| `from_end=False` | For `follow`: first searches the whole file. |
| `tail=10`, `lines="100.."` | For the others: starts with the last ten lines, or with line 100. |
| `max_count=10` | Ends after ten matches in each file. |
| `keep_count=True` | Does not start this count again when the file is replaced. |

## Statistics

`trex.scan_stats()` returns a `ScanStats` object, which describes the last search of this thread:

```python
>>> matches = slow.scan(trex.read("old.log"))
>>> stats = trex.scan_stats()
>>> stats.matches, stats.files_searched, stats.bytes_searched
(1, 1, 70)
```

| Attribute | Contents |
|---|---|
| `matches`, `matched_lines`, `files_with_matches` | What the search found. |
| `files_searched`, `bytes_searched` | What it read. |
| `tokens_lexed`, `device_bytes` | The number of tokens, and the bytes that a GPU searched. |
| `searching`, `lexing`, `matching`, `elapsed` | The time for each step, as a `timedelta`. |
| `routes` | How the engine searched. Each `ScanRoute` has a `rung` and the number of its `inputs`. |

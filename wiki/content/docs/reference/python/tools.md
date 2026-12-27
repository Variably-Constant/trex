---
title: Grammars, encoders, indexes and filters
linkTitle: Grammars, indexes and more
weight: 9
---

Four classes do more than search for a pattern. Each one has a page with examples:

| Class | Use |
|---|---|
| [`Grammar`](#grammar) | Checking a text against a [grammar](../../tools/grammars/), and splitting run-together words. |
| [`Bpe`](#bpe) | Dividing words into [subwords](../../tools/subword-tokenizers/), as language models do. |
| [`Index`](#index) | Searching a large folder again and again with an [index](../../tools/indexes/). |
| [`Prefilter`](#prefilter) | Checking many words against one text with a [filter](../../tools/prefilters/). |

## Grammar

```python
>>> import trex
>>> backup = trex.Grammar('''
... command := "backup" ident ("every" <time>)?
... time := number "hours" | number "minutes"
... ''')
>>> tree = backup.parse("backup photos every 6 hours")
>>> tree.expression
'(command backup photos every (time 6 hours))'
>>> backup.accepts("backup every hours")
False
```

A grammar starts with its first rule. `trex.Grammar(source, start="time")` starts with the rule `time`.

| Method | Result |
|---|---|
| `parse(text)` | A `ParseNode`, or `None` if the text does not fit the grammar. |
| `accepts(text)` | `True` if the text fits. |
| `count(text)` | The number of ways to parse the text. |
| `best(text)`, `probability(text)` | The probability of the best way, and of all ways together. |
| `start`, `rules` | The first rule, and the names of all rules. |

`path=` reads the text from a file. A `ParseNode` has `rule`, `text`, `children`, `expression`, `path` and `to_dict()`.

These methods split a text without spaces into words of a list:

| Method | Result |
|---|---|
| `segment(text, words)` | A list of `Tiling` objects, with the most probable first. Each has `words`, `probability` and `parses`. |
| `count_segmentations(text, words)` | The number of ways. |
| `best_segmentation_probability(text, words)` | The probability of the first one. |

```python
>>> name = trex.Grammar("name := <name> ident @0.5 | ident @0.5")
>>> [result.words for result in name.segment("userlogin", ["user", "login", "log", "in"])]
[['user', 'login'], ['user', 'log', 'in']]
```

## Bpe

```python
>>> log = "GET /orders took 95ms\nGET /cart took 88ms\n" * 50
>>> model = trex.Bpe.train(log, merges=40)
>>> model.encode("GET /orders took 88ms")
['GET</w>', '/orders</w>', 'took</w>', '88ms</w>']
```

| Call | Result |
|---|---|
| `trex.Bpe.train(text, merges=1000)` | A model with at most this number of merges. `path=` reads files, and `max_bytes=` limits what is read. |
| `trex.Bpe.load(path)`, `trex.Bpe(source)` | A model from a file, or from its text. |
| `encode(text)` | The subwords. |
| `save(path)` | Writes the model into a file. |
| `merges`, `len(model)`, `model.model` | The number of merges, the same number, and the text of the model. |

## Index

```console
$ cat week/monday.log
2026-03-02T09:14:02Z INFO login user=ann from 10.0.0.7
$ cat week/tuesday.log
2026-03-03T10:02:19Z ERROR payment refused for ann@y.org
```

```python
>>> index = trex.Index.build("week/")
>>> index.files, index.candidates(r"\E")
(2, ['week/tuesday.log'])
```

| Call | Result |
|---|---|
| `trex.Index.build(folder)` | Writes the index of a folder and returns it. It takes `hidden=`, `no_ignore=` and `globs=`. |
| `trex.Index.load(folder)` | Reads the index of a folder. Without one, it raises `FileNotFoundError`. |
| `candidates(pattern)` | The files that a search has to open. |
| `files`, `len(index)` | The number of files in the index. |
| `root`, `path` | The folder, and the file with the index. |

[Indexes](../../tools/indexes/#when-trex-opens-a-file) lists the patterns that open every file.

## Prefilter

```python
>>> known = trex.Prefilter("blocked: ann@y.org, bob@x.com")
>>> known.might_contain("ann@y.org"), known.might_contain("ted@z.net")
(True, False)
```

| Call | Result |
|---|---|
| `trex.Prefilter(text, kind="bloom")` | A filter over a text or, with `path=`, over files. The kinds are `"bloom"`, `"cuckoo"` and `"xor"`. |
| `might_contain(word)` | `False` if the text does not contain the word. `True` means that it can. |
| `test("ann@y.org", "ted@z.net")` | A `LiteralTest` for each word, which also has the result of a search. |
| `verify()` | A `FilterCheck` for each kind of filter, with the results of a test on this text. |
| `filter`, `bytes` | The kind of filter, and the size of the text. |

| Class | Attributes |
|---|---|
| `LiteralTest` | `literal`, `filter`, `might_occur`, `occurs` |
| `FilterCheck` | `filter`, `present_probes`, `false_negatives`, `absent_probes`, `absent_rejected` |

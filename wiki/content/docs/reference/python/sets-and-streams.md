---
title: Pattern sets and streams
linkTitle: Sets and streams
weight: 6
---

A `PatternSet` searches a text for several patterns at once. A `StreamScanner` searches data that arrives in pieces.

## PatternSet

```python
>>> import trex
>>> text = "login failed for bob@example.com from 10.0.0.5"
>>> watch = trex.PatternSet([r"\I", r"\E", '"failed"'])
>>> for number, m in watch.scan(text):
...     print(number, m.text)
2 failed
1 bob@example.com
0 10.0.0.5
```

The number is the place of the pattern in the list. The matches are in the order of the text.

A [pattern file](../../pattern-files/) gives each pattern a name:

```console
$ cat checks.trex
let failed = "failed"
let slow = \R{>1s}
```

```python
>>> checks = trex.PatternSet.from_file("checks.trex")
>>> [(m.pattern, m.text) for number, m in checks.scan("login failed after 5s")]
[('failed', 'failed'), ('slow', '5s')]
```

| Method | Result |
|---|---|
| `scan(text)` | A list of pairs with every match: the number of the pattern, and the [`Match`](../match/). |
| `is_match(text)` | `True` if one of the patterns matches. |
| `matches(text)` | The numbers of the patterns that match. |
| `matches_at(text, 20)` | The numbers of the patterns that match at or after this position. |
| `matches_with_spans(text)` | The number and the first match of each pattern that matches. |
| `group_by(key, text)`, `distinct(key, text)` | [Counts](../pattern/#count) over all patterns. `${pattern}` in the key is the name of the pattern. |
| `names`, `len(set)` | The names, or the numbers as text, and how many patterns there are. |

`PatternSet` and `PatternSet.from_file` take `bytes=True` and `decode=True`, and `PatternSet` also takes `tokens=True`. They have
the same meaning as for [`Pattern`](../pattern/#arguments).

## StreamScanner

Give each piece to `push`. It returns the positions of the matches that no later piece can change. `finish` returns the
rest:

```python
>>> scanner = trex.StreamScanner(trex.Pattern(r"\R{>1s}"))
>>> scanner.push(b"09:14:05 GET /orders took 24")
[]
>>> scanner.push(b"00ms\n09:14:09 GET /cart took 95ms\n")
[(26, 32)]
>>> scanner.finish()
[]
```

The duration `2400ms` was cut in two, and the scanner finds it after the second piece. The positions count bytes from the start
of the stream.

`StreamScanner` also takes a `PatternSet`. Each result then starts with the number of the pattern:

```python
>>> scanner = trex.StreamScanner(watch)
>>> scanner.push(b"login failed for bob@example.com\n") + scanner.finish()
[(2, 6, 12), (1, 17, 32)]
```

[Streams](../../tools/streams/#when-a-match-appears) describes when each kind of pattern gives its matches. To follow a file on the
disk, use [`trex.follow`](../files/#follow-a-file).

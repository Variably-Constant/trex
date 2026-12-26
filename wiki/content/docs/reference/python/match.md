---
title: Match
linkTitle: Match
weight: 3
---

A `Match` is one result of a search. `find` returns one, and `scan` returns a list of them:

```python
>>> import trex
>>> text = "09:14:05 WARN GET /orders took 2400ms for ann@example.com"
>>> request = trex.Pattern(r"\W:level \W \L:page \W \R:took \W \E:user")
>>> m = request.find(text)
>>> m.text
'WARN GET /orders took 2400ms for ann@example.com'
>>> m["page"], m["took"]
('/orders', '2400ms')
```

## Position

| Attribute | Contents |
|---|---|
| `start`, `end`, `span()` | The position in the text: characters for a `str`, bytes for `bytes`. |
| `byte_start`, `byte_end`, `byte_span()` | The position in bytes. |
| `line`, `column` | The line and the column of the start. Both start at 1. |
| `path` | The file, or `None` for a text. |
| `longest_end`, `byte_longest_end` | The end of the longest match from this start. It is `None` without `longest_end=True`. |

```python
>>> m.span(), m.line, m.column
((9, 57), 1, 10)
```

## Saved names

`m[name]` returns the text of a saved name. `m.group(name)` does the same:

| Expression | Result |
|---|---|
| `m["user"]` | The text that has this name. It is `None` if this part of the pattern had no match. |
| `m["user:domain"]` | A [part of the value](../../rewriting/templates/#parts-of-a-value). |
| `m["0"]` | The whole match. |
| `m["1"]` | The first saved name of the pattern. |
| `m["part.key"]` | A name inside another name. |

```python
>>> m["user"], m["user:domain"], m["page:upper"], m["1"]
('ann@example.com', 'example.com', '/ORDERS', 'WARN')
>>> m.captures
{'level': 'WARN', 'page': '/orders', 'took': '2400ms', 'user': 'ann@example.com'}
```

In a repetition, one name has several texts:

```python
>>> ports = trex.Pattern(r'"ports" (\N:port)+').find("ports 22 80 443")
>>> ports["port"], ports["port[0]"], ports["port[*]"], ports.captures["port"]
('443', '22', '22,80,443', ['22', '80', '443'])
```

| Method | Result |
|---|---|
| `captures` | A `dict` with all saved names in alphabetical order. A name in a repetition has a list. |
| `capture_span(name)` | The position of the saved text, or `None`. |
| `capture_byte_span(name)` | The same position in bytes. |
| `kind(name)` | The kind of token, such as `"email"` or `"duration"`. |

## Typed values

`m.value(name)` returns a value that you can calculate with, or `None` if the text has no such value:

```python
>>> m.value("took", unit="ms"), m.kind("took")
(2400, 'duration')
```

| Kind | Python type |
|---|---|
| Number, percentage, size in bytes | `int`, or `Decimal` with decimal places. |
| Duration | `int` or `Decimal`, in nanoseconds. `unit="ms"` and `unit="s"` change the unit. |
| Money | `Decimal`. |
| Time with a date | `datetime` in UTC. |
| Version | A tuple with the parts, such as `((1, 10, 2), ())` for `1.10.2`. |
| IP address | `int`. `ipaddress.ip_address()` converts it. |
| Other text | `None`. |

A time without a date, such as `09:14:05`, has no typed value.

## Other methods

| Method | Result |
|---|---|
| `format(template, text)` | A line for this match. The [report template](../../matching/report-templates/) can use saved names and fields such as `${line}`. |
| `explain(text)` | A `dict` with the [reasons for the match](../../matching/explanations/). |
| `pattern` | The name of the pattern, for a match from a [`PatternSet`](../sets-and-streams/). Otherwise it is `None`. |

Both methods need the text that was searched:

```python
>>> m.format("${user:user} waited ${took:value} ms on line ${line}", text)
'ann waited 2400 ms on line 1'
>>> m.explain(text)["tokens"][:2]
[('word', 'WARN'), ('word', 'GET')]
```

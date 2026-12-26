---
title: Axes
linkTitle: Axes
weight: 11
---

The module `trex.axes` has one function for each [axis](../../axes/). An axis measures one property of a text at every place,
such as how deep it is inside brackets:

```console
$ cat settings.json
{"port": 8080, "tls": {"cert": "web.pem", "versions": ["1.2", "1.3"]}}
```

```python
>>> import trex
>>> report = trex.axes.stress(path="settings.json")
>>> report.max_depth, report.tokens
(3, 21)
>>> trex.axes.echo("retry db1, retry db1, retry db2").novelty
0.5
```

## Functions

Each function returns a report. The page of the axis explains the measurement and the report:

| Function | What it measures | Arguments of its own |
|---|---|---|
| [`clock`](../../axes/clock/) | How the times in a log move. | `spans=` |
| [`context`](../../axes/context/) | The values that a token is compared with. | `fold=`, `token_window=`, `unit_window=` |
| [`echo`](../../axes/echo/) | Repeated words and values. | `group=`, `structure=True`, `max_period_cv=` |
| [`flow`](../../axes/flow/) | Whether values rise or fall. | `signal=`, `analytic=True`, `window=`, `steady_band=` |
| [`gravity`](../../axes/gravity/) | How well each token fits the tokens around it. | `group=`, `top=` |
| [`magnitude`](../../axes/magnitude/) | The size of numbers, and unusual ones. | `jump_threshold=`, `outlier_sigma=`, `numbers=True`, `lens=` |
| [`memory`](../../axes/memory/) | How much one place of a file shows about later places. | |
| [`observation`](../../axes/observation/) | Places where one kind of text ends and another one starts. | `contested_threshold=`, `contested_min_gap=` |
| [`orbit`](../../axes/orbit/) | Different spellings of one value. | `group=`, `same_as=`, `fields=True` |
| [`redundancy`](../../axes/redundancy/) | Copies of earlier text. | `surprisal=True` |
| [`relation`](../../axes/relation/) | Tokens that belong to each other. | `canonical=True`, `references=True` |
| [`seam`](../../axes/seam/) | The places where a text divides into parts. | `order=`, `passes=`, `english=True`, `cut_threshold=`, `lean=True` |
| [`shape`](../../axes/shape/) | The forms of lines and tokens, and tables. | `group=`, `template_strength=` |
| [`siblings`](../../axes/siblings/) | What several files have in common. | `by=`, `exact=True` |
| [`spectral`](../../axes/spectral/) | The kind of text, and how evenly the bytes are used. | `classify=True`, `cp_threshold=`, `cp_floor=`, `cp_min_gap=` |
| [`stress`](../../axes/stress/) | How deep brackets are nested. | `peak_min_depth=`, `fracture_min_depth=`, `indentation=True`, `unpaired=True` |
| [`units`](../../axes/units/) | Units such as lines and sentences, compared with earlier ones. | `below=`, `key=`, `group=` |

`siblings` takes a list of two or more files. The other functions take a text, or a file with `path=`.

## Common arguments

| Argument | Effect |
|---|---|
| `path=` | Reads a file. |
| `lib=` | Uses the declarations of a [pattern file](../../pattern-files/). `clock`, `redundancy`, `seam`, `siblings` and `spectral` do not have it. |
| `grain=` | Measures `"byte"`, `"token"` or `"super"`, which is a [larger unit](#choose-the-units). |
| `detail=True` | Also returns the value at every place, in `frames`. `clock`, `memory`, `siblings` and `units` do not have it. |

## Choose the units

With `grain="super"`, `layer=` chooses the unit. `context` and `units` always use such a unit and have no `grain=`. `memory` has no
`layer=`, and always uses `"role"`:

| Value | One unit is |
|---|---|
| `"role"` | A supertoken with one function, such as a call or a list. A supertoken is a group of tokens that TREX reads as one unit. |
| `"line"` | A line. |
| `"sentence"`, `"clause"`, `"paragraph"`, `"document"` | A part of a text. |
| `"record"` | A row of a table, or a record of a JSON Lines file. |
| `"partition"` | Your own part of the text. `partition=[(0, 36), (37, 74)]` gives the start and the end of each one. |

Without `layer=`, a log uses lines, a prose text uses sentences, and any other text uses supertokens. The report has the name in
`layer`.

With `grain="super"`, `orbit` also needs `fields=True`, and `relation` needs `references=True`.

These arguments change where a sentence or a clause ends. [Where a sentence ends](../../cli/axis-commands/#where-a-sentence-ends)
explains the values:

| Argument | Values |
|---|---|
| `sentence_marks=` | `"marks"`, `"no_lowercase"` (the default), `"not_abbreviated"` |
| `line_ends=` | `"no_lowercase"` (the default), `"never"` |
| `clause_marks=` | `"every"` (the default), `"strong"` |

This example compares the lines of a log with each other:

```console
$ cat app.log
09:14:02 INFO GET /orders took 120ms
09:14:05 INFO GET /cart took 95ms
09:14:05 INFO GET /cart took 95ms
```

```python
>>> units = trex.axes.units(path="app.log", layer="line").units
>>> [(unit.index, unit.echo) for unit in units]
[(0, None), (1, None), (2, 1)]
```

The first line has the number 0. The third line, number 2, repeats line number 1.

## Reports

| Attribute | Contents |
|---|---|
| `path`, `length` | The file, and the length of the text. |
| `frames` | The value at every place, with `detail=True`. |
| `supertokens` | The values of each unit, with `grain="super"`. |
| `to_dict()` | The report as a `dict`. |

The other attributes have the same names as in PowerShell, but in small letters: `MaxDepth` is `max_depth`. Two names are
different, because Python does not allow them: `class_` and `from_`.

Positions count characters for a `str` and bytes for `bytes`.

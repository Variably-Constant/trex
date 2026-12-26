---
title: Tokens and file types
linkTitle: Tokens and file types
weight: 8
---

These functions show how TREX reads a text, and help you to write a pattern for it.

## Tokens

`trex.tokens` returns a `Token` for each [token](../../records/tokens/) of a text or a file:

```python
>>> import trex
>>> for token in trex.tokens("GET /orders took 2400ms"):
...     print(token.kind, token.text)
word GET
path /orders
word took
duration 2400ms
```

TREX first detects the format of the text. For JSON and other structured data, each token has its place in the data:

```python
>>> [(token.path, token.text) for token in trex.tokens('{"port": 8080, "debug": true}')]
[('/port', '"port"'), ('/port', '8080'), ('/debug', '"debug"'), ('/debug', 'true')]
```

| Argument | Effect |
|---|---|
| `path=` | Reads a file. A path such as `backup.zip/notes.txt` reads one file of an archive. |
| `lens="base64 json"` | Reads the text with these [lenses](../../records/lenses/) in place of the detected format. |
| `lib=` | Uses the declarations of a [pattern file](../../pattern-files/). |
| `whitespace=True` | Also returns the spaces and line ends. |
| `binary=True` | Also reads a binary file. |
| `verbose=True` | Prints the name of each lens to the standard error output. |
| `super=True` | Returns [larger units](#units) in place of the tokens. |

### Token

| Attribute | Contents |
|---|---|
| `kind`, `text`, `value` | The kind, the text, and the [typed value](../match/#typed-values). |
| `start`, `end` | The position in the text that the lens made. |
| `source_start`, `source_end` | The position in the input itself. |
| `path` | The place in JSON, YAML, XML, a table or a DICOM file, such as `/debug`. |
| `row`, `column` | The row and the column in a database. |
| `member` | The file inside an archive or a program. |
| `fields` | A `dict` with more facts for a [MIDI event](../../pattern-syntax/other-files/music/), such as its `pitch` and `time`. |
| `to_dict()` | The token as a `dict`. |

An attribute that does not apply is `None`.

### Units

With `super=True`, the result is a list of `Unit` objects. A unit is a supertoken: a group of tokens that TREX reads as one, such
as a call or a list:

```python
>>> text = "resize(640, 480) failed"
>>> for unit in trex.tokens(text, super=True):
...     print(unit.role, text[unit.start:unit.end], unit.fields)
call resize {'tokens': '1'}
numeric 640, 480 {'tokens': '3'}
plain failed {'tokens': '1'}
```

| Attribute | Contents |
|---|---|
| `role` | The kind of unit, such as `"call"`. |
| `layer` | The sort of units that this one belongs to, such as `"supertokens"` or `"rows"`. |
| `start`, `end` | The position. |
| `fields` | A `dict` with facts about the unit. Each value is a text. |
| `member` | The file inside an archive or a program. |

`layer="line"` returns lines in place of supertokens. The other layers are `"role"`, `"sentence"`, `"clause"`, `"paragraph"` and
`"document"`. [Layers](../axes/#choose-the-units) describes them, and the rules `sentence_marks=`, `line_ends=` and
`clause_marks=`.

[Supertokens in other files](../../pattern-syntax/other-files/#supertokens) lists the roles and fields for each format.

### Lenses

`trex.lenses()` returns a `Lens` for each lens, also for those in the pattern file that you give with `lib=`:

```python
>>> [lens.what for lens in trex.lenses() if lens.name == "base64"]
['a base64 payload, its line breaks aside, read as the bytes it decodes to']
```

A `Lens` has `name`, `kind`, `source` and `what`. The `kind` is `"unwrap"` for a lens that decodes bytes, `"cut"` for one that
divides them into tokens, and `"mixed"` for both.

## File types

`trex.detect` finds the type of a text or a file from its contents:

```python
>>> found = trex.detect('{"port": 8080, "debug": true}')
>>> [(kind.name, kind.category, kind.strength) for kind in found.types]
[('json', 'text', 'read'), ('text', 'text', 'structure')]
```

| Attribute of a `Detection` | Contents |
|---|---|
| `types` | A `DetectedType` for each type of the whole input. The strongest is first. |
| `regions` | A `DetectedRegion` for each part with a type of its own. |
| `len` | The length of the input. |
| `lines()` | The lines that `trex detect` prints. |
| `to_dict()` | The detection as a `dict`. |

| Attribute of a `DetectedType` | Contents |
|---|---|
| `name`, `what`, `category` | The type, such as `"png"`, its description, and its [category](../../detection/results/). |
| `strength` | How strong the [evidence](../../detection/results/) is, such as `"confirmed"`. |
| `evidence` | A list with the reasons. |
| `fields` | A `dict` with facts, such as the width of a picture. |
| `lens` | The [lens](../../records/lenses/) that reads this type, or `None`. |
| `inner` | The `Detection` of the decoded contents, or `None`. |

A `DetectedRegion` has `start`, `end`, `types` and `regions`. `trex.detect(path=...)` reads one file and does not open archives.

## Forms of the lines

`trex.templates` groups the lines of a log by their [form](../../building-patterns/templates/), and returns a pattern for each:

```console
$ cat app.log
09:14:02 INFO GET /orders took 120ms
09:14:05 WARN GET /orders took 2400ms
09:14:09 INFO GET /cart took 95ms
09:14:11 WARN payment refused
```

```python
>>> for form in trex.templates(path="app.log"):
...     print(form["count"], form["readable"], form["pattern"])
3 <timestamp> <word> GET <path> took <duration> \T \W "GET" \L "took" \R
1 09:14:11 WARN payment refused "09:14:11" "WARN" "payment" "refused"
```

| Argument | Effect |
|---|---|
| `cut="5"`, `cut="1%"` | A form with fewer lines than this number, or this share, is rare. |
| `against="old.log"` | Compares with a text, or with a file as `pathlib.Path("old.log")`. |
| `novel=True` | Returns only the forms that the other log does not have. |
| `rare=True` | Returns only the rare forms. |
| `record=`, `record_start=`, `record_span=` | Groups [records](../../records/) in place of lines. |
| `head=`, `tail=`, `lines=`, `lib=` | The same as for a search. |

Each result is a `dict` with `count`, `records`, `readable`, `pattern`, `rare`, `novel` and `covered`. `records` has the number of
each line, and the first line is 0.

## Infer

`trex.infer` makes a pattern [from examples](../../building-patterns/from-examples/):

```python
>>> trex.infer(["ORD-1042", "ORD-977"])
'"ORD" "-" \\N'
>>> trex.infer(["ORD-1042", "ORD-977"], anchored=True, against=["ORD"])
'^ "ORD" "-" $ \\N'
```

| Argument | Effect |
|---|---|
| `against=[...]` | Texts that the pattern must not match. |
| `anchored=True` | The pattern matches only a whole line. |

With `marked=`, it returns a `Built` object. Its pattern [saves values](../../building-patterns/marked-values/). Mark each
value in one line:

```python
>>> lines = open("app.log").read().splitlines()[:3]
>>> built = trex.infer(lines, marked=["09:14:02 INFO GET {page:/orders} took {spent:120ms}"])
>>> built.pattern
'^ \\T \\W "GET" (\\L):page "took" (\\R):spent ~<($ .)'
>>> [row["values"] for row in built.rows]
[{'page': '/orders', 'spent': '120ms'}, {'page': '/orders', 'spent': '2400ms'}, {'page': '/cart', 'spent': '95ms'}]
```

| Argument | Effect |
|---|---|
| `marked=[...]` | Lines with marks. |
| `marks_in_lines=True` | The examples themselves have the marks. |
| `fields={"page": "/orders"}` | Names with a value each, in place of marks. |
| `unanchored=True` | The pattern can start and end inside a line. |
| `no_mint=True` | Writes values such as `KB5034441` as `\W`, and not by [their characters](../../building-patterns/marked-values/#how-a-value-is-written-in-the-pattern). |
| `mint_shapes=True` | Writes the characters of such values as `shape` lines, in `declarations`. |
| `lib=` | Uses the declarations of a pattern file. |

### Built

| Attribute | Contents |
|---|---|
| `pattern` | The pattern. |
| `format` | A template that writes all values. |
| `file` | The text of a pattern file with this pattern. |
| `rows`, `records` | The values of each line, and of each record. |
| `fields`, `shapes` | A `dict` for each value, and for each form of a line. |
| `declarations` | The `shape` lines from `mint_shapes=True`. |
| `suggestions` | For each value, the names of TREX that also match it. |

## Other functions

| Function | Result |
|---|---|
| `trex.escape("GET /orders?id=7")` | A pattern that matches this text literally. |
| `trex.texture(text)` | The [texture](../../matching/texture/) of a text, such as `("prose", 0)`. For a table, the number counts the tokens in one row. |

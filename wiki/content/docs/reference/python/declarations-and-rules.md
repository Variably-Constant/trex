---
title: Declarations and rules
linkTitle: Declarations and rules
weight: 7
---

A `Library` contains the declarations of [pattern files](../../pattern-files/): your own names for patterns, and rules that
report findings. This pattern file has both:

```console
$ cat shop.trex
kind order_id = "ORD" "-" \N
test order_id accepts "ORD-1042" rejects "ORD"

rule debug_on error "Debug mode is on." = "debug" "=" "true":value
fix debug_on = debug = false
files debug_on = *.ini
```

```python
>>> import trex
>>> shop = trex.Library.load("shop.trex")
>>> order = trex.Pattern(r"\{order_id}", lib=shop)
>>> order.find("The refund for ORD-1042 is ready.").text
'ORD-1042'
```

`lib=` also takes the path directly: `trex.Pattern(r"\{order_id}", lib="shop.trex")`.

## Make a library

| Call | Result |
|---|---|
| `trex.Library.load("shop.trex", "more/")` | The declarations of these files, and of each `.trex` file in the folder. |
| `trex.Library.shipped()` | The [names that TREX includes](../../pattern-files/shipped-names/). |
| `trex.Library()` | An empty library. |

`bytes=True` reads each pattern as a regular expression for bytes. `decode=True` then converts each file before the rules read
it.

### Add and remove declarations

| Method | Same line in a pattern file |
|---|---|
| `shape(name, regex)` | [`` shape NAME = `REGEX` ``](../../pattern-files/shapes/). With `after=True` it is `shape-after`. With `prefix=True` the line has the word `prefix`. |
| `kind(name, pattern)` | [`kind NAME = PATTERN`](../../pattern-files/kinds/) |
| `let(name, pattern)` | [`let NAME = PATTERN`](../../pattern-files/sub-patterns/) |
| `lens(name, expression)` | [`lens NAME = EXPRESSION`](../../pattern-files/lenses/) |
| `declare(line)` | Any other line, such as a `rule`. |

```python
>>> new = trex.Library()
>>> new.shape("ticket", r"[A-Z]{2,5}-\d{1,6}", accepts=["TRX-12"], rejects=["TRX"])
>>> new.names, trex.Pattern(r"\{ticket}", lib=new).find("See TRX-12.").text
(['ticket'], 'TRX-12')
```

`accepts=` and `rejects=` are the examples of a `test` line. `replace=True` replaces a declaration with the same name. Without it,
the second declaration is a `ValueError`.

| Method | Effect |
|---|---|
| `include("more.trex")` | Adds the declarations of a file or a folder. |
| `remove("ticket")` | Removes a name, or an included file. It is an error if another declaration uses the name. |
| `clear()` | Removes everything. |

### Read a library

| Expression | Result |
|---|---|
| `lib.names`, `len(lib)`, `"ticket" in lib` | The declared names. |
| `lib.files` | The files that were read. |
| `list(lib)` | An `Atom` for each declaration. |
| `lib.rules` | A `Rule` for each rule. |
| `lib.test()` | An `AtomTest` for each `test` line, or a `LensTest` for a lens. |

```python
>>> [(result.name, result.passed) for result in shop.test()]
[('order_id', True)]
```

| Class | Attributes |
|---|---|
| `Atom` | `name`, `form`, `definition`, `source`, `description` |
| `AtomTest`, `LensTest` | `name`, `passed`, `accepts`, `rejects`, `failures`, `file` |
| `Rule` | `name`, `severity`, `message`, `pattern`, `fix`, `files`, `tags`, `meta`, `file`, `line` |

The `form` of an `Atom` is `"shape"`, `"shape-after"`, `"kind"`, `"let"` or `"rule"`. `failures` lists the examples that gave the
wrong result. Each class has `to_dict()`.

## Check files with rules

`check` returns a `Finding` for each match of a [rule](../../pattern-files/rules/):

```console
$ cat web.ini
debug = true
port = 8080
```

```python
>>> for finding in shop.check(path="web.ini"):
...     print(finding.format("${path}:${line}: ${rule}"), finding.message)
web.ini:1: debug_on Debug mode is on.
```

`shop.check(text)` checks a text in place of a file. The rule above has a `files` line, so it reads only files whose names end in
`.ini`.

| Argument | Effect |
|---|---|
| `max_count=10` | Stops after ten findings in each file. |
| `head=`, `tail=`, `lines=`, `record=` | Checks only a [part of each file](../../parts-of-a-file/). |
| `longest_end=True` | Also gives each finding its longest end. |
| `globs=`, `hidden=`, `no_ignore=`, `no_open=`, `binary=` | Which [files of a folder](../files/#search-files) are read. |

### Finding

| Attribute | Contents |
|---|---|
| `rule`, `severity`, `message` | The name of the rule, `"error"`, `"warning"` or `"note"`, and its message. |
| `path`, `line`, `column`, `end_line`, `end_column` | The place in the file. |
| `start`, `end`, `byte_start`, `byte_end`, `longest_end`, `byte_longest_end` | The position in the text, as for a [`Match`](../match/#position). |
| `text`, `captures` | The text of the match, and the saved names. |
| `fix`, `fix_span` | The suggested text, and the position that it replaces. |
| `definition` | The `Rule`. |
| `format(template)`, `github()` | The finding as a line of text, or as an annotation for GitHub Actions. |
| `to_dict()` | The finding as a `dict`. |

`trex.sarif(findings, lib=shop)` returns a SARIF report, and `trex.findings_json(findings)` a JSON list.

### Fix files

`fix` writes the fixes into the files and returns their number. With `dry_run=True` it returns the changes and writes nothing:

```python
>>> print(shop.fix("web.ini", dry_run=True), end="")
--- web.ini
+++ web.ini
@@ -1,2 +1,2 @@
-debug = true
+debug = false
 port = 8080
>>> shop.fix("web.ini")
1
```

`review=` and `show_skipped=` work as in [`rewrite_file`](../changes/#review-each-change).

### Follow files

`follow` returns a `Follow` iterator. It waits for new lines and gives each finding in them. The other arguments are those of
`check`, and `keep_count=True` as in [`trex.follow`](../files/#follow-a-file):

```python
>>> new_findings = shop.follow("web.ini", tail=0)
>>> with open("web.ini", "a") as config:
...     _ = config.write("debug = true\n")
>>> next(new_findings).line
3
```

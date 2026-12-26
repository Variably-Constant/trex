---
title: Changes and masks
linkTitle: Changes and masks
weight: 5
---

A `Pattern` can replace its matches in a text or in files. The examples read this file:

```console
$ cat web.ini
host = 10.0.0.5
backup = 10.0.0.7
port = 8080
```

## Change a text

`rewrite` replaces each match with a [template](../../rewriting/templates/):

```python
>>> import trex
>>> config = trex.read("web.ini")
>>> address = trex.Pattern(r"\I:ip")
>>> print(address.rewrite("10.1.${ip:octet3-4}", config), end="")
host = 10.1.0.5
backup = 10.1.0.7
port = 8080
```

| Method | Replaces |
|---|---|
| `rewrite(template, text)` | Every match. |
| `rewrite_first(template, text)` | The first match. |
| `rewrite_n(template, text, 5)` | The first five matches. |

A function can take the place of the template. It gets each [`Match`](../match/) and returns the new text:

```python
>>> def next_port(m):
...     return f"port = {m.value('number') + 1}"
>>> print(trex.Pattern(r'"port" "=" \N:number').rewrite(next_port, config), end="")
host = 10.0.0.5
backup = 10.0.0.7
port = 8081
```

The function returns a `str` for a `str`, and `bytes` for `bytes`. Another type is a `TypeError`.

## Change files

`diff` returns the changes without writing them, and `rewrite_file` writes them:

```python
>>> print(address.diff("10.1.${ip:octet3-4}", "web.ini"), end="")
--- web.ini
+++ web.ini
@@ -1,3 +1,3 @@
-host = 10.0.0.5
-backup = 10.0.0.7
+host = 10.1.0.5
+backup = 10.1.0.7
 port = 8080
>>> address.rewrite_file("10.1.${ip:octet3-4}", "web.ini")
2
>>> print(open("web.ini").read(), end="")
host = 10.1.0.5
backup = 10.1.0.7
port = 8080
```

`rewrite_file` returns the number of changes. It keeps the encoding of each file.

| Argument | Effect |
|---|---|
| `context=3` | For `diff`: the number of lines around each change. |
| `max_count=1` | Changes only the first match in each file. |
| `head=`, `tail=`, `lines=` | Changes only this [part of each file](../../parts-of-a-file/). |
| `review=` | Calls a function for each change. Its result controls what is written. |

[Rewriting files](../../rewriting/files/) describes the arguments for folders.

## Review each change

`review` takes a function. TREX calls it with each change, a `Change`, and writes only what the function approves:

```python
>>> def only_backup(change):
...     return "-backup" in change.diff
>>> address.rewrite_file("10.2.${ip:octet3-4}", "web.ini", review=only_backup)
1
>>> print(open("web.ini").read(), end="")
host = 10.1.0.5
backup = 10.2.0.7
port = 8080
```

| Result of the function | Effect |
|---|---|
| `True` | Writes this change. |
| `False` | Leaves this match as it is. |
| A `str` | Writes this text in place of the suggested one. |
| `"template"` | Writes this change and all later ones of the same form. |
| `"skip template"` | Leaves out this change and all later ones of the same form. |
| `"all"` | Writes this change and all later ones. |
| `"quit"` | Leaves out this change and all later ones. |

| Attribute of a `Change` | Contents |
|---|---|
| `path`, `start`, `end` | The file and the position of the match. |
| `text`, `replacement` | The old text and the suggested one. |
| `diff` | The change with the lines around it. |
| `template`, `later` | The form of the match, and how many later changes have the same form. |
| `index`, `total` | The number of this change, and the number of all changes. |
| `explanation` | The [reasons for the match](../../matching/explanations/), with `explain=True`. |
| `to_dict()` | The change as a `dict`. |

The form of a match is the kinds of its tokens, such as `word punct number` for `port = 8080`. With `show_skipped=True`, a
warning shows each change that was left out because of its form.

[Review each change](../../rewriting/review/) shows the same choices on the command line.

## Mask

`redact` hides matches and can keep a part of each one:

```python
>>> address.redact("10.0.0.5 logged in", keep="ip:octet1-2")
'10.0**** logged in'
>>> address.redact("10.0.0.5 and 10.0.0.7, then 10.0.0.5", mask="pseudonym")
'IP_1 and IP_2, then IP_1'
```

| Method | Result |
|---|---|
| `redact(text)` | The text with the masks. |
| `redact_diff(path)` | The changes that `redact_file` would write. |
| `redact_file(path)` | Writes the masks into the files, and returns their number. |

| Argument | Effect |
|---|---|
| `keep="ip:octet1-2"` | The parts that stay readable. |
| `mask="[ip]"` | The text for each match: one character, a text, `"shape"` or `"pseudonym"`. |

[Redaction](../../redaction/) describes both. The two methods for files take the same arguments as `diff` and `rewrite_file`.

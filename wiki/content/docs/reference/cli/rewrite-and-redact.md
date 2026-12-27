---
title: trex rewrite and trex redact
linkTitle: rewrite, redact
weight: 5
---

```text
trex rewrite PATTERN TEMPLATE [FILE|FOLDER|-]... [OPTION]...
trex redact PATTERN [FILE|FOLDER|-]... [OPTION]...
```

`trex rewrite` replaces each match with a text. `trex redact` replaces the characters of each match with `*`:

```console
$ trex rewrite '\N:n "items"' '${n} pieces' --text 'box with 12 items'
box with 12 pieces

$ trex redact '\E' --text 'mail from anna@example.com'
mail from ****************
```

Without `--in-place`, both print the changed text and do not change the file. [Rewriting](../../rewriting/) describes
templates, and [Redaction](../../redaction/) describes masks.

## When nothing matches

Both commands print a message and change nothing. The exit status is `0`, and with `--require-match` it is `1`:

```console
$ cat notes.txt
box with 12 items
$ trex redact '\E' notes.txt --in-place
trex redact: no match in notes.txt, so nothing is changed
```

## Options of both commands

| Option | Effect |
|---|---|
| `--text TEXT` | Changes this text. |
| `--in-place` | Writes the changes into the files. |
| `--dry-run` | Prints the changes as a diff, and writes nothing. |
| `-C N` | The number of unchanged lines around each change in the diff. |
| `-i`, `--interactive` | Shows each change, and makes only those that you accept. |
| `-U`, `--update-all` | With `-i`, makes all changes and does not wait. |
| `--show-skipped` | With `-i`, lists the places that were left out. |
| `--explain` | With `-i`, prints why each match fits. |
| `--require-match` | The exit status is not 0 when nothing matches. |
| `--bytes` | Reads the pattern as a [regular expression](../../pattern-syntax/regular-expressions/) over the bytes. |
| `--decode` | With `--bytes`, converts the file to UTF-8 first. |
| `--head N`, `--tail N`, `--lines A..B` | Changes only this part of each file. |
| `--record UNIT`, `--record-start PATTERN`, `--record-span PATTERN` | The unit that `--head` and `--tail` count. |
| `--follow` | Continues with the lines that are added to the file. |
| `--lib`, `--kind`, `--shape`, `--shape-after`, `--let`, `--declare` | [Declarations](../scan/#declarations). |
| `--hidden`, `--no-ignore`, `--binary` | Also reads hidden, ignored or binary files. |
| `--no-open` | Reads an archive, a compressed file or a program as the bytes that it is. |

A compressed file and a file inside an archive can be read, but not changed.

## Options of `trex rewrite`

| Option | Effect |
|---|---|
| `-m N` | Changes only the first N matches in each file. |
| `--keep-count` | With `--follow` and `-m`, does not start the count again when the file is replaced. |
| `--cpu`, `--gpu` | Uses only the processor, or the graphics card. |

## Options of `trex redact`

| Option | Effect |
|---|---|
| `--keep 'NAME:PART, ...'` | Leaves parts of a match readable, such as `card:last4`. |
| `--mask CHARACTER` | Uses another character. |
| `--mask TEXT` | Writes this text once in place of each match. |
| `--mask shape` | Writes `a` for a letter and `0` for a digit, in every script. |
| `--mask pseudonym` | Writes the same made-up name for the same value each time. |

---
title: Why tokens
linkTitle: Why tokens
weight: 10
---

A regular expression describes the characters of a text. TREX first divides the text into *tokens*, such as words, numbers, times and
addresses, and a pattern then describes the tokens. This page explains what that makes possible.

## Each token has a kind

`trex tokens` prints the tokens of a line, each with its kind:

```console
$ trex tokens --text '08:00:09 ERROR 10.0.0.12 needed 1450ms (retry 2)'
[0..8] timestamp "08:00:09"
[9..14] word "ERROR"
[15..24] ip "10.0.0.12"
[25..31] word "needed"
[32..38] duration "1450ms"
[39..40] open "("
[40..45] word "retry"
[46..47] number "2"
[47..48] close ")"
```

So a pattern only names the kind. It does not describe the characters of the value:

| Task | Regular expression | TREX pattern |
|---|---|---|
| A duration | `\d+(?:\.\d+)?(?:ns\|us\|ms\|s\|m\|h)` | `\R` |
| An address | `\d{1,3}(?:\.\d{1,3}){3}` | `\I` |
| A text in quotes | `"(?:[^"\\]\|\\.)*"` | `\Q` |

## A token has a value

`1450ms` and `2.1s` are two durations, and TREX can compare them with one second. A regular expression can only compare the characters:

```console
$ cat took.txt
took 1450ms
took 0.8s
took 2.1s
```

```console
$ trex -o '\R{>1s}' took.txt
1450ms
2.1s
```

## Brackets have partners

TREX finds the partner of each bracket when it divides the text. So `\B(.*)` is a complete pair of brackets, also when there are other
pairs inside. Most regular expressions cannot count brackets.

## Spaces are not a part of the pattern

Spaces separate tokens, but they are not tokens. A pattern matches each way to write them:

```console
$ cat ports.txt
port:8080
port: 8080
port : 8080
```

```console
$ trex -o '\W ":" \N' ports.txt
port:8080
port: 8080
port : 8080
```

## Words of all languages

TREX reads characters and not bytes, so a word can have letters of any script:

```console
$ trex scan '\W' --text 'Zürich 東京 Афины'
[0..7] "Zürich"
[8..14] "東京"
[15..25] "Афины"
```

It also reads files in UTF-16 and UTF-32. [Text encodings](../../reference/detection/text-encodings/) lists the encodings that it
recognizes.

## When a regular expression is better

A token is always whole, and most patterns need the tokens of the whole text. For some tasks, a regular expression is the better
choice, and TREX accepts it in the same command:

| Task | Example |
|---|---|
| Find a part of a word. | `trex 'err' FILE` finds only the word `err`. `trex 'err\w*' FILE` also finds `error`. |
| Find certain spaces. | `trex 'disk\s{2,}full' FILE` finds two spaces or more. |
| Check a whole string with signs, such as a password. | `trex '^\S{8,}$' FILE` finds lines with eight characters or more. |

[A regular expression in a pattern](../../tutorial/beyond-regex/#a-regular-expression-in-a-pattern) shows how to use both in one
match.

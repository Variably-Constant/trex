---
title: trex scan
linkTitle: scan
weight: 2
---

```text
trex scan PATTERN [FILE|FOLDER|-]... [OPTION]...
trex scan -e PATTERN... [FILE|FOLDER|-]... [OPTION]...
trex scan --rules FILE [FILE|FOLDER|-]... [OPTION]...
trex scan --files [FOLDER]...
```

`trex scan` prints each match with its place. It compares the pattern with the whole file, so a match can start on one
line and end on another. It also reads the files in an archive, the text in a compressed file, and the parts of a program
or a database that you name.

```console
$ trex scan '\I:ip \W:verb' --text '10.0.0.5 GET /index.html 200'
[0..12] "10.0.0.5 GET"  captures: ip="10.0.0.5", verb="GET"
```

The pattern is always a TREX pattern. The [default command](../the-default-command/#matches-in-place-of-lines) with
`--spans` prints the same matches and accepts every form of pattern.

## Patterns

| Option | Effect |
|---|---|
| `-e PATTERN` | Gives a pattern. Several are read as alternatives. |
| `-f FILE` | Reads patterns from a file, one on each line. |
| `--patterns FILE` | Searches for named patterns from a file, and prints the name with each match. See [pattern sets](../../matching/pattern-sets/). |
| `--single-match` | With `--patterns`, prints only the first match of each pattern in a file. |
| `--bytes` | Reads each pattern as a [regular expression](../../pattern-syntax/regular-expressions/) over the bytes of the file. |
| `--decode` | With `--bytes`, converts the file to UTF-8 first. |
| `--longest-end` | With `--bytes`, also prints where the longest match from the same place ends. |

## Declarations

These options give a name to a format of your own. [Pattern files](../../pattern-files/) describes the forms.

| Option | Effect |
|---|---|
| `--lib FILE` | Reads declarations from a pattern file, or from every `.trex` file in a folder. |
| `--kind 'NAME = PATTERN'` | Declares a token by a pattern. |
| `--shape 'NAME = REGEX'` | Declares a token by a regular expression between backticks. |
| `--shape-after 'NAME = REGEX'` | The same, but the tokens that TREX has take priority. |
| `--let 'NAME = PATTERN'` | Gives a name to a part of a pattern. |
| `--declare LINE` | Declares any line that a pattern file can have. |

## Output

| Option | Effect |
|---|---|
| `-o` | Prints only the matched text. |
| `--fields` | Prints a table with a column for each saved name. |
| `--format TEMPLATE` | Prints one line for each match. See [report templates](../../matching/report-templates/). |
| `--json` | Prints the matches as JSON. |
| `--values exact`, `natural`, `tagged` | The form of numbers and times in JSON. |
| `--duration-unit ns`, `ms`, `s` | The unit of durations in JSON. |
| `--explain` | Prints why each match fits. See [explanations](../../matching/explanations/). |
| `--count`, `--count-matches` | Prints the number of lines with a match, or of matches. |
| `-l`, `-L` | Prints the names of the files with a match, or without one. |
| `-H`, `--no-filename` | Always prints the path, the line and the column, or never. |
| `--passthru` | Prints every line, with the matches in color. |
| `--color=WHEN`, `--colors SPEC` | When to use [colors](../../matching/color-and-statistics/), and which. |
| `--stats`, `--stats=line` | Prints statistics after the matches. |

## Selection

| Option | Effect |
|---|---|
| `-v` | Prints the lines without a match. |
| `-x` | The match must be the whole line. |
| `-m N` | Stops after N matches in each file. |
| `-A N`, `-B N`, `-C N` | Prints N lines after, before, or around each match. A record unit also works. |
| `--head N`, `--tail N`, `--lines A..B` | Searches only this part of each file. |
| `--follow` | Continues with the lines that are added to the file. |
| `--keep-count` | With `--follow` and `-m`, does not start the count again when the file is replaced. |
| `--require-match` | The exit status is not 0 when nothing matches. |

## Records

A record is a unit such as a log entry of several lines. [Records](../../records/) describes them.

| Option | Effect |
|---|---|
| `--record UNIT` | The kind of record, such as `paragraph` or `entry`. |
| `--record-start PATTERN` | A record starts at each match of this pattern. |
| `--record-span PATTERN` | Each match of this pattern is a record. |
| `--all`, `--any`, `--none`, `--at-least N` | Prints the records in which all, any, none or at least N of the patterns match. |
| `--not PATTERN` | Leaves out the records with this pattern. |

## Rules

[Rules](../../pattern-files/rules/) describes the file.

| Option | Effect |
|---|---|
| `--rules FILE` | Checks the files with the rules of this file. |
| `--fix` | Corrects each finding that has a correction. |
| `--fix --dry-run` | Prints the corrections and does not write them. |
| `-i` | Shows each correction, and makes only those that you accept. |
| `-U` | With `-i`, makes all corrections and does not wait. |
| `--github` | Prints the findings for GitHub Actions. |
| `--sarif` | Prints the findings as SARIF 2.1.0. |

## Files

| Option | Effect |
|---|---|
| `--files` | Lists the files that would be searched. |
| `-g GLOB` | Searches only files whose path fits. `!GLOB` leaves them out. |
| `-t TYPE`, `-T TYPE` | Searches only files of a type, such as `rust`, or leaves them out. |
| `--type-list` | Lists the types. |
| `--hidden`, `--no-ignore`, `--binary` | Also searches hidden, ignored or binary files. |
| `--no-open` | Reads an archive, a compressed file or a program as the bytes that it is. |
| `--sort KEY`, `--sortr KEY` | Sorts the files by `path`, `modified`, `accessed` or `created`. `--sortr` reverses the order. |
| `--texture KIND` | Searches only files with this main kind of text, such as `code` or `prose`. See [texture](../../matching/texture/). |
| `--index`, `--no-index` | Writes an [index](../../tools/indexes/) during the search, or does not read one. |

## Processor and graphics card

`trex scan` uses the processor. These options are for tests and special cases, and they do not change the matches. See
[Processor and graphics card](../../matching/backends/).

| Option | Effect |
|---|---|
| `--cpu`, `--gpu` | Uses only the processor, or the graphics card. |
| `--chunk-size N` | Reads the input in pieces of N bytes. |
| `--dual-grain` | Reads the tokens on one thread and compares them on a second one. |

---
title: trex top, count-by and uniq
linkTitle: top, count-by, uniq
weight: 6
---

```text
trex top PATTERN KEY [FILE|FOLDER|-]... [OPTION]...
trex count-by PATTERN KEY [FILE|FOLDER|-]... [OPTION]...
trex uniq PATTERN KEY [FILE|FOLDER|-]... [OPTION]...
```

These commands put the matches into groups by a key, such as `${ip}`:

```console
$ cat access.log
10.0.0.5 GET /index.html 200 5120
10.0.0.7 GET /login 302 0
10.0.0.5 POST /login 200 88
$ trex top '\I:ip [^\I]*? \N $ \N:bytes' '${ip}' access.log --sum '${bytes}'
          count  --sum bytes
10.0.0.5      2         5208
10.0.0.7      1            0
```

| Command | Order |
|---|---|
| `trex top` | The largest group first. |
| `trex count-by` | By key. |
| `trex uniq` | By key, without the numbers. |

The default command has the same function as an option: `trex --top KEY PATTERN FILE`.

## Columns

| Option | Adds a column with |
|---|---|
| `--sum '${name}'` | The sum of the values with this saved name. |
| `--avg '${name}'` | The average. |
| `--min '${name}'`, `--max '${name}'` | The smallest, or the largest value. |
| `--p50 '${name}'`, `--p95 '${name}'`, `--p99 '${name}'` | A percentile. Any whole number from 0 to 100 works. |

Repeat an option for more columns. [Aggregates](../../aggregates/) explains percentiles and averages.

## Options

| Option | Effect |
|---|---|
| `-n N` | Prints only the first N groups. |
| `--patterns FILE` | Counts the matches of each named pattern in a file. |
| `--percentile METHOD` | `nearest`, `linear`, `lower` or `hybrid`. |
| `--avg-form FORM` | The form of an average that is not a whole number: `repetend` or `rational`. |
| `--json` | Prints the table as JSON. |
| `--values FORM`, `--duration-unit UNIT` | The form of numbers and durations. |
| `--text TEXT` | Counts in this text. |
| `--bytes`, `--decode` | Reads the pattern as a regular expression over the bytes, or over the converted text. |
| `--head N`, `--tail N`, `--lines A..B` | Counts only in this part of each file. |
| `--record UNIT`, `--record-start PATTERN`, `--record-span PATTERN` | The unit that `--head` and `--tail` count. |
| `--lib`, `--kind`, `--shape`, `--shape-after`, `--let`, `--declare` | [Declarations](../scan/#declarations). |
| `--hidden`, `--no-ignore`, `--binary` | Also reads hidden, ignored or binary files. |
| `--no-open` | Reads an archive, a compressed file or a program as the bytes that it is. |

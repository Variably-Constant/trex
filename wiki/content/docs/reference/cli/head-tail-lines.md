---
title: trex head, tail and lines
linkTitle: head, tail, lines
weight: 4
---

```text
trex head N [FILE|FOLDER|-]... [OPTION]...
trex tail N [FILE|FOLDER|-]... [OPTION]...
trex lines A..B [FILE|FOLDER|-]... [OPTION]...
```

These commands print a part of a file:

```console
$ cat queue.log
08:00 queue 4
08:01 queue 9
08:02 queue 31
08:03 queue 12
$ trex tail 2 queue.log -n
3:08:02 queue 31
4:08:03 queue 12

$ trex lines 2..3 queue.log
08:01 queue 9
08:02 queue 31
```

`A..` prints from line A to the end, and `..B` from the start to line B.

| Option | Effect |
|---|---|
| `-n`, `--line-number` | Prints line numbers. |
| `-f`, `--follow` | Continues with the lines that are added to the file. |
| `--record UNIT` | Counts records, such as `paragraph`, in place of lines. |
| `--record-start PATTERN`, `--record-span PATTERN` | Counts records that you describe with a pattern. |
| `-H`, `--no-filename` | Prints the file name before the lines, or does not. |
| `--hidden`, `--no-ignore`, `--binary` | Also reads hidden, ignored or binary files. |
| `--no-open` | Reads an archive, a compressed file or a program as the bytes that it is. |
| `--color=WHEN`, `--colors SPEC` | When to use [colors](../../matching/color-and-statistics/), and which. With `-n`, numbers and times in the lines have colors too. |

To search such a part, use `--first`, `--last` and `--lines` of [the default command](../the-default-command/), or
`--head`, `--tail` and `--lines` of [`trex scan`](../scan/). [Parts of a file](../../parts-of-a-file/) describes both.

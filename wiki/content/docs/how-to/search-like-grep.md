---
title: Search like grep
linkTitle: Search like grep
weight: 8
---

`trex grep` prints the lines a pattern finds as GNU grep prints them, with grep's
flags and exit status, so a habit or a script that uses grep can use it as it is.
The [command reference](../../reference/cli/#grep) lists the flags.

```console
$ cat notes.txt
the rollout starts monday
check the queue before starting
Rollout notes for the second wave
mail bob@x.com about the rollout
```

## Find the lines

A pattern is a basic regular expression unless a flag says otherwise, and each
line that holds a match prints:

```console
$ trex grep rollout notes.txt
the rollout starts monday
mail bob@x.com about the rollout
```

`-n` numbers the lines, and `-i` folds case:

```console
$ trex grep -n -i rollout notes.txt
1:the rollout starts monday
3:Rollout notes for the second wave
4:mail bob@x.com about the rollout
```

`-c` counts the lines instead, and `-w` holds a match to whole words:

```console
$ trex grep -c -w the notes.txt
4
```

`-E` reads an extended regular expression, and `-o` prints each match on a line
of its own:

```console
$ trex grep -o -E 'st[a-z]+' notes.txt
starts
starting
```

`-A`, `-B` and `-C` print the lines around each match:

```console
$ trex grep -C 1 queue notes.txt
the rollout starts monday
check the queue before starting
Rollout notes for the second wave
```

`-z` reads lines that end at a NUL, as `find -print0` and `sort -z` write them,
and prints a NUL after each line and each match. A line feed is then a byte
like any other, and a NUL never makes a file binary.

## Walk a tree

A directory walks with no flag, skipping hidden files and the files `.gitignore`
and `.ignore` rule out; `--hidden` and `--no-ignore` add each back, and `-r`
reads everything:

```console
$ trex grep -n queue .
./notes.txt:2:check the queue before starting
```

With no path, what is piped or redirected in is read, and with neither the
current folder walks.

## Match typed tokens

`-t` reads a token pattern, with each line lexed alone, so `\E` finds the line
holding an email address:

```console
$ trex grep -t '\E' notes.txt
mail bob@x.com about the rollout
```

## Where it differs from GNU grep

Each row is what GNU grep 3.0 does under a UTF-8 locale beside what `trex grep`
does.

| Case | GNU grep 3.0 | `trex grep` |
|---|---|---|
| A directory with no `-r` | "Is a directory", exit 2. | Walks it, skipping hidden and ignored files. |
| No path, nothing piped | Reads the terminal. | Walks the current folder. |
| A file with a UTF-16 or UTF-32 mark | Reads its bytes. | Decodes it; `-U` reads its bytes. |
| `-w` beside a letter past ASCII | `éfoo` contains the word `foo`, `fooé` does not. | Neither contains it. |
| `-P` | A Perl regular expression. | TREX's raw search, with lookaround and references, one pattern. |
| `-t` | None | A token pattern. |
| A NUL deep in a file | Binary from the read the NUL comes in, the reads sized by a buffer that grows; `Binary file NAME matches` on the standard output. | As GNU grep 3.12: binary from the read the NUL comes in, 96 KiB rounded up to whole pages; `trex grep: NAME: binary file matches` on the standard error. |
| A line with a byte that is not UTF-8 | Left out; `Binary file NAME matches` on the standard output. | As GNU grep 3.12: left out; `trex grep: NAME: binary file matches` on the standard error. |

## Later searches

A search that reads 16 MiB starts a resident, a process that keeps a worker pool
running for the searches after it. For each file of 8 MiB or more its searches
read, a walk's files among them, the resident keeps a sketch of the three-byte
runs in each 2 KiB of the file, made while no search is answered and kept within
the memory limit `TREX_LATTICE_MEMORY` sets, a sixteenth of the memory the
process may use, or a quarter of a smaller limit set on the process, unless it
names another, so a later search whose every match contains
three bytes or more, or one of a few such runs as several words or a word under
`-i` do, reads only the parts of the file those bytes can be in. With
a device it also keeps those files in device memory, up to half of it, and finds
there where a later search's pattern can start. `trex resident status` says whether one is running and where its
messages go, `trex resident stop` asks it to exit, and it exits by itself after
ten minutes with nothing asked. `TREX_RESIDENT=off` keeps a search from asking a
resident or starting one.

---
title: trex grep
linkTitle: grep
weight: 3
---

```text
trex grep [OPTION]... PATTERN [FILE|FOLDER]...
```

`trex grep` has the options, the output and the exit status of GNU grep. Use it in a script that was written for `grep`.
For a new search, use [the default command](../the-default-command/), which also accepts TREX patterns.

```console
$ cat app.toml
listen = "0.0.0.0:8080"
timeout = 30
$ trex grep -n 'time' app.toml
2:timeout = 30
```

## The language of the pattern

| Option | Pattern |
|---|---|
| `-G`, `--basic-regexp` | A basic regular expression. This is the default, as in `grep`. |
| `-E`, `--extended-regexp` | An extended regular expression. |
| `-F`, `--fixed-strings` | Plain text. |
| `-P`, `--perl-regexp` | A regular expression with all features. |
| `-t`, `--tokens` | A TREX pattern, compared with one line at a time. |

## Patterns

| Option | Effect |
|---|---|
| `-e`, `--regexp=PATTERN` | Gives a pattern. Repeat it for more patterns. |
| `-f`, `--file=FILE` | Reads patterns from a file, one on each line. |
| `-i`, `-y`, `--ignore-case` | Ignores the case of letters. |
| `--no-ignore-case` | Uses the case of letters. This is the default. |
| `-w`, `--word-regexp` | Finds whole words only. |
| `-x`, `--line-regexp` | The match must be the whole line. |
| `--lib`, `--kind`, `--shape`, `--shape-after`, `--let`, `--declare` | With `-t`, give names of your own. See [declarations](../scan/#declarations). |

## Selection

| Option | Effect |
|---|---|
| `-v`, `--invert-match` | Prints the lines without a match. |
| `-m`, `--max-count=N` | Stops after N lines in each file. |
| `-A`, `--after-context=N` | Also prints N lines after each line. |
| `-B`, `--before-context=N` | Also prints N lines before each line. |
| `-C`, `--context=N` | Also prints N lines around each line. A number alone, such as `-5`, has the same effect. |

## Output

| Option | Effect |
|---|---|
| `-c`, `--count` | Prints the number of lines with a match. |
| `-l`, `--files-with-matches` | Prints the names of the files with a match. |
| `-L`, `--files-without-match` | Prints the names of the files without a match. |
| `-o`, `--only-matching` | Prints only the matched text. |
| `-q`, `--quiet`, `--silent` | Prints nothing, and stops at the first match. |
| `-s`, `--no-messages` | Prints no message for a file that cannot be read. |
| `-n`, `--line-number` | Prints the line number. |
| `-b`, `--byte-offset` | Prints the place in bytes. |
| `-H`, `--with-filename` | Prints the file name. |
| `-h`, `--no-filename` | Does not print the file name. |
| `--label=NAME` | The name for the standard input. |
| `-T`, `--initial-tab` | Prints a tab before the text of the line. |
| `-Z`, `--null` | Prints a zero byte after each file name. |
| `--group-separator=TEXT` | The text between two groups of lines. The default is `--`. |
| `--no-group-separator` | Prints nothing between two groups. |
| `--color=WHEN` | `always`, `never` or `auto`. |
| `--line-buffered` | Prints each line at once. |

## Binary files and encodings

| Option | Effect |
|---|---|
| `-a`, `--text` | Searches a binary file as text. |
| `-I` | Leaves out binary files. |
| `--binary-files=TYPE` | `binary`, `text` or `without-match`. |
| `-U`, `--binary` | Keeps the carriage return at the end of a line. |
| `-z`, `--null-data` | A line ends with a zero byte, and not with a line feed. |
| `--decode` | Converts every encoding that TREX has, such as UTF-16. |

For a binary file with a match, the command prints only `binary file matches`.

## Files

| Option | Effect |
|---|---|
| `-r`, `--recursive` | Searches everything in a folder. |
| `-R`, `--dereference-recursive` | The same, and follows symbolic links. |
| `--hidden` | Also searches hidden files. |
| `--no-ignore` | Also searches ignored files. |
| `--include=GLOB` | Searches only files whose name fits. |
| `--exclude=GLOB` | Leaves out files whose name fits. |
| `--exclude-from=FILE` | Reads the names to leave out from a file. |
| `--exclude-dir=GLOB` | Leaves out folders whose name fits. |
| `-d`, `--directories=ACTION` | What to do with a folder: `read`, `recurse` or `skip`. |
| `-D`, `--devices=ACTION` | What to do with a device: `read` or `skip`. |

Without `-r`, a folder is searched without its hidden and ignored files. Without a file, the command reads the pipe. If
there is no pipe, it searches the current folder.

## Differences from GNU grep

| Case | `trex grep` |
|---|---|
| A folder without `-r` | Is searched. GNU grep prints a message. |
| `.gitignore` | Excludes files, unless `-r` or `--no-ignore` is given. |
| `-t` | Is an addition for TREX patterns. |

## Exit status

`0` for a match, `1` for no match, and `2` for an error.

## For tests

`--route NAME` selects the way a file is read. Every way gives the same result. The names are `unread`,
`sketch-whole`, `sketch-ahead`, `sketch-texts-whole`, `sketch-texts-ahead`, `sketch-words-whole`,
`sketch-words-ahead`, `device-first`, `device-ahead`, `streamed`, `whole`, `walk` and `column`.

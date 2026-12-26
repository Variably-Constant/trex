---
title: The default command
linkTitle: The default command
weight: 1
---

```text
trex [OPTION]... PATTERN [FILE|FOLDER]...
trex [OPTION]... -e PATTERN... [FILE|FOLDER]...
trex [OPTION]... -f PATTERN_FILE [FILE|FOLDER]...
```

`trex PATTERN FILE` prints each line that has a match. It is the command for most searches. The pattern can have any
form that TREX has, and TREX recognizes the form:

```console
$ cat server.log
2026-03-02 08:00:01 INFO 10.0.0.7 logged in
2026-03-02 08:00:09 ERROR 10.0.0.12 login failed after 1450ms
2026-03-02 08:01:30 INFO 10.0.0.7 logged out
$ trex failed server.log
2026-03-02 08:00:09 ERROR 10.0.0.12 login failed after 1450ms

$ trex 'logged (in|out)' server.log
2026-03-02 08:00:01 INFO 10.0.0.7 logged in
2026-03-02 08:01:30 INFO 10.0.0.7 logged out

$ trex '\R{>1s}' server.log
2026-03-02 08:00:09 ERROR 10.0.0.12 login failed after 1450ms
```

The guide [Search with the default command](../../../how-to/search-files/the-default-command/) teaches it step by step.

## The forms of a pattern

| Form | Example | What it finds |
|---|---|---|
| A word | `failed` | The whole word, and not a part of a longer word. |
| A regular expression | `logged (in\|out)` | Text that fits the expression, at any place in a line. |
| A TREX pattern | `\R{>1s}` | Tokens, such as a duration of more than one second. |
| `/TEXT/FLAGS` | `/error/i` | Always a regular expression, with flags such as `i`. |

`--explain` prints how TREX read the pattern, and why:

```console
$ trex --explain failed server.log
trex: read "failed" as a token pattern: a bare word is the token equal to it, "failed"; for a byte search, give -P or write it /PATTERN/
2026-03-02 08:00:09 ERROR 10.0.0.12 login failed after 1450ms

$ trex --explain 'logged (in|out)' server.log
trex: read "logged (in|out)" as a byte search: 0 of its signs mean something only to a token pattern and 1 only to a byte search; for a token pattern, give -t
2026-03-02 08:00:01 INFO 10.0.0.7 logged in
2026-03-02 08:01:30 INFO 10.0.0.7 logged out
```

In these messages, a byte search is a regular expression, and a token pattern is a TREX pattern.

## How TREX recognizes the form

TREX uses the first rule that fits:

1. An option such as `-t`, `-P` or `-F` gives the form.
2. `/TEXT/FLAGS` is a regular expression.
3. A pattern that is correct in only one of the two languages has the form of that language.
4. A single word is a TREX pattern for the whole word.
5. TREX counts the signs that only one language has. The language with more signs gives the form.
6. TREX tries both forms on the first file, and uses the one that finds a match. If both find one, it uses the TREX
   pattern.

When rule 6 gives the form, TREX prints a message with the form and the reason. Rule 6 does not work for a folder or after a
pipe, so use `-F` there to find text such as `disk full`.

## Choose the form yourself

| Option | The pattern is |
|---|---|
| `-t`, `--tokens` | A TREX pattern. |
| `-P`, `--perl-regexp` | A regular expression with all features. |
| `-E`, `--extended-regexp` | An extended regular expression, as in `grep -E`. |
| `-G`, `--basic-regexp` | A basic regular expression, as in `grep`. |
| `-F`, `--fixed-strings` | Plain text. |

## Patterns

| Option | Effect |
|---|---|
| `-e PATTERN` | Gives a pattern. Repeat it for more patterns. |
| `-f FILE` | Reads patterns from a file, one on each line. |
| `-i` | Ignores the difference between capital and small letters. |
| `-w` | Finds whole words only. |
| `-x` | The match must be the whole line. |
| `-v` | Prints the lines without a match. |
| `--now TIME` | Uses this time in place of the present time, for patterns such as `\T{age<2h}`. |

## Output

| Option | Effect |
|---|---|
| `-n` | Prints line numbers. |
| `-o` | Prints only the matched text. |
| `-c` | Prints the number of lines with a match. |
| `-l`, `-L` | Prints the names of the files with a match, or without one. |
| `-A N`, `-B N`, `-C N` | Also prints N lines after, before, or around each line. |
| `-m N` | Stops after N lines in each file. |
| `-q` | Prints nothing. The exit status shows whether there is a match. |
| `-H`, `--no-filename` | Always prints the file name, or never. |
| `--color=WHEN` | `always`, `never` or `auto`. Always write the `=`. |

## Matches in place of lines

`--spans` prints each match in place of its line, with the place where it starts and ends. TREX then compares the
pattern with the whole file, so a match can start on one line and end on another.

```console
$ trex --spans '\I:ip' server.log
[25..33] "10.0.0.7"  captures: ip="10.0.0.7"
[70..79] "10.0.0.12"  captures: ip="10.0.0.12"
[131..139] "10.0.0.7"  captures: ip="10.0.0.7"

$ trex --spans '\I:ip' server.log --format 'line ${line}: ${ip}'
line 1: 10.0.0.7
line 2: 10.0.0.12
line 3: 10.0.0.7
```

| Option | Effect |
|---|---|
| `--spans` | Prints each match and its place in bytes. Add `-H` for the file, the line and the column. |
| `--spans --format TEMPLATE` | Prints a line of your own for each match. |
| `--spans --fields` | Prints a table with a column for each saved name. |
| `--spans --json` | Prints the matches as JSON. |
| `--spans --lib FILE` | Reads your own [declarations](../scan/#declarations). |

The other options of [`trex scan`](../scan/) work with `--spans` by their long names, except for `--files`, `--patterns`,
`--rules`, `--texture` and `--type-list`. The options `-E`, `-F`, `-G`, `-n`, `-q`, `-w` and `--last` of the default command do not
work with it.

## A part of a file

| Option | Effect |
|---|---|
| `--first N` | Prints only the first N lines with a match. |
| `--last N` | Prints only the last N lines with a match. |
| `--lines A..B` | Searches only line A to line B. |

Without a pattern, these three options print the lines of the file:

```console
$ trex --last 1 server.log
2026-03-02 08:01:30 INFO 10.0.0.7 logged out
```

## Count and group

| Option | Effect |
|---|---|
| `--top KEY` | Counts the matches for each key, with the largest number first. |
| `--count-by KEY` | The same, sorted by the key. |
| `--uniq KEY` | Prints each key once. |

A key is a text with saved names, such as `${ip}`. With these options, `--first N` limits the number of keys.
[Count, top and uniq](../count-top-uniq/) lists the options for sums and averages.

```console
$ trex --top '${ip}' '\I:ip' server.log
10.0.0.7   2
10.0.0.12  1
```

## Files and folders

| Option | Effect |
|---|---|
| `--include GLOB` | Searches only files whose name fits, such as `'*.log'`. |
| `--exclude GLOB` | Leaves out files whose name fits. |
| `--exclude-dir GLOB` | Leaves out folders whose name fits. |
| `--hidden` | Also searches hidden files. |
| `--no-ignore` | Also searches files that `.gitignore` excludes. |
| `-r` | Searches everything in a folder, with hidden and ignored files. |
| `-a` | Searches a binary file as text. |

- Without a file, TREX searches the text from a pipe. Without a pipe, it searches the current folder.
- `-` is the standard input.
- All other options of [`trex grep`](../grep/) also work.

## Exit status

| Status | Meaning |
|---|---|
| `0` | At least one line has a match. |
| `1` | No line has a match. |
| `2` | An error, such as a missing file. |

With `--spans`, the status is `0` also when nothing matches, as in `trex scan`.

## When to use another command

| You need | Use |
|---|---|
| Files inside an archive | [`trex scan`](../scan/) |
| Records of several lines, or rules | [`trex scan`](../scan/) |
| A changed text | [`trex rewrite`](../rewrite-and-redact/) |
| A word that is the name of a command, such as `top` | `trex -e top FILE` |

## Quotes

Write a pattern in single quotes, so that the shell does not change it. To find a text with quotes, or one exact token:

| Shell | Example |
|---|---|
| Bash, zsh, PowerShell 7 | `trex '"10.0.0.7"' server.log` |
| Windows PowerShell 5.1 | `trex '\"10.0.0.7\"' server.log` |
| Command Prompt | `trex "\"10.0.0.7\"" server.log` |

Git Bash on Windows changes a pattern that starts with `/`, such as `/error/i`, into a path. Use `-P '(?i)error'`
there, or set `MSYS_NO_PATHCONV=1`.

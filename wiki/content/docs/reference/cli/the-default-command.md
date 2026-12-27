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
| An empty text | `''` | Every line. With `-t` it finds nothing, and TREX prints a message. |

`--explain` prints how TREX read the pattern, and why:

```console
$ trex --explain failed server.log
trex: read 'failed' as a TREX pattern: one word matches that whole word, "failed"; for a regular expression, give -P or write it /PATTERN/
2026-03-02 08:00:09 ERROR 10.0.0.12 login failed after 1450ms

$ trex --explain 'logged (in|out)' server.log
trex: read 'logged (in|out)' as a regular expression: it has 0 signs of a TREX pattern and 2 of a regular expression; for a TREX pattern, give -t
2026-03-02 08:00:01 INFO 10.0.0.7 logged in
2026-03-02 08:01:30 INFO 10.0.0.7 logged out
```

## How TREX recognizes the form

TREX uses the first rule that fits:

1. An option such as `-t`, `-P` or `-F` gives the form.
2. `/TEXT/FLAGS` is a regular expression.
3. A text that is not correct in either language is [plain text](#a-search-for-the-text-itself).
4. A pattern that is correct in only one of the two languages has the form of that language.
5. A single word is a TREX pattern for the whole word.
6. TREX counts the signs of each language. The language with more signs gives the form. Words without quotes, such as
   `disk full`, are a sign of a regular expression.
7. TREX searches the files with both forms, and uses the one that finds a match. If both find one, it uses the TREX
   pattern.

When rule 7 gives the form, TREX prints a message with the form and the reason. It prints none if both forms find the same
matches. In a single file, the first 64 KB in which the matches differ decide. After a pipe, TREX cannot read the text
twice, so rule 7 always gives a TREX pattern there.

## A search for the text itself

TREX searches for the text as you typed it in two cases, and prints a message:

- The text is not a correct pattern of either kind.
- The pattern finds nothing, and the files have the text.

```console
$ cat deploy.sh
cp app.conf ${HOME}/app.conf
echo "release {{ version }} is ready"
$ trex '{{ version }}' deploy.sh
trex: '{{ version }}' is not a valid pattern of either kind, so this searches for the text as typed; -F does so without this message
echo "release {{ version }} is ready"

$ trex log server.log
trex: 'log' is not here as a whole word, so this searches for the text as typed; -F does so without this message
2026-03-02 08:00:01 INFO 10.0.0.7 logged in
2026-03-02 08:00:09 ERROR 10.0.0.12 login failed after 1450ms
2026-03-02 08:01:30 INFO 10.0.0.7 logged out
```

`-F` always searches for the text. The other options that give the form, such as `-t` and `-P`, only use the pattern. A
mistake in it is then an error.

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
| `--lib`, `--kind`, `--shape`, `--shape-after`, `--let`, `--declare` | Give a TREX pattern names of your own. See [declarations](../scan/#declarations). |

This search declares `session` as an address, the word `logged` and one more word:

```console
$ trex '\{session}' --kind 'session = \I "logged" \W' server.log
2026-03-02 08:00:01 INFO 10.0.0.7 logged in
2026-03-02 08:01:30 INFO 10.0.0.7 logged out
```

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

The other options of [`trex scan`](../scan/) work with `--spans` by their long names, except for `--files`, `--patterns`,
`--rules`, `--texture` and `--type-list`. The options `-E`, `-G`, `-n`, `-q`, `-w` and `--last` of the default command do not work
with it.

## A part of a file

| Option | Effect |
|---|---|
| `--first N` | Prints only the first N lines with a match, for each file. |
| `--last N` | Prints only the last N lines with a match, for each file. |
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
| `--no-open` | Searches the bytes of an archive or a compressed file, and not the text inside. |

- Without a file, TREX searches the text from a pipe. Without a pipe, it searches the current folder.
- `-` is the standard input.
- All other options of [`trex grep`](../grep/) also work.

TREX looks into these files:

| File | What TREX searches |
|---|---|
| A ZIP, tar or 7z archive | Each file inside, also in an archive inside it. |
| A compressed file, such as `app.log.gz` | The text inside. |
| A program or a database that you name | Its parts, such as `app.exe/.rdata` or `shop.db/orders`. Each text of a program and each row of a table is a line. |

The name of the part is before each line. In a folder, a program or a database with a match gets only the message
`binary file matches`. [Files inside files](../../detection/files-inside-files/) lists all formats.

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

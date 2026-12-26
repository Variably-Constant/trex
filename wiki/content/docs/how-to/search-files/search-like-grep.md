---
title: Use trex in place of grep
linkTitle: Use trex in place of grep
weight: 6
aliases:
  - /docs/how-to/search-like-grep/
---

A build script uses `grep`, and it has to run on a computer that does not have `grep`, such as one
with Windows. `trex grep` takes the same options, prints the same lines and ends with the same exit
status as GNU grep.

For a search that you type yourself, [the default command](../the-default-command/) is shorter.

## A build log

```console
$ cat build.log
[1/4] compile server.c
[2/4] compile orders.c
orders.c:88: warning: unused variable 'total'
[3/4] compile mail.c
mail.c:14: error: missing ';' before '}'
mail.c:20: error: unknown name 'adress'
[4/4] link failed: 2 errors, 1 warning
```

## Change one word in the script

This script stops when the log has an error in it:

```sh
if grep -q 'error:' build.log; then
    echo 'The build failed.'
    exit 1
fi
```

Write `trex grep` in place of `grep`, and change nothing else:

```sh
if trex grep -q 'error:' build.log; then
    echo 'The build failed.'
    exit 1
fi
```

`-q` prints nothing. The script uses only the exit status, which is a number that a command returns
when it ends:

| Exit status | Meaning |
|---|---|
| `0` | A line matches. |
| `1` | No line matches. |
| `2` | There was an error, such as a file that does not exist. |

## The options you know

The options are the ones of GNU grep, and they can be combined:

```console
$ trex grep -n 'error:' build.log
5:mail.c:14: error: missing ';' before '}'
6:mail.c:20: error: unknown name 'adress'

$ trex grep -c 'error:' build.log
2

$ trex grep -C 1 'warning:' build.log
[2/4] compile orders.c
orders.c:88: warning: unused variable 'total'
[3/4] compile mail.c
```

`-n` prints line numbers, `-c` counts the lines, and `-C 1` adds one line before and one line after each match.
`trex grep --help` lists all the options.

## Choose how the pattern is read

`trex grep` does not detect the kind of pattern. Like GNU grep, it uses a basic regular expression
unless you give one of these options:

| Option | Kind of pattern | `a+b` finds |
|---|---|---|
| None, or `-G` | A basic regular expression. | The text `a+b`. |
| `-E` | An extended regular expression. | `ab`, `aab` and so on. |
| `-F` | Exact text. | The text `a+b`. |
| `-P` | A regular expression with everything that TREX adds, such as conditions on the text before a match. | `ab`, `aab` and so on. |
| `-t` | A TREX pattern. | Nothing. A TREX pattern has its own signs. |

The next pattern has a `+` that means "one or more", so the command needs `-E`. `-o` prints only the text
that matched:

```console
$ trex grep -o -E '[a-z]+\.c:[0-9]+' build.log
orders.c:88
mail.c:14
mail.c:20
```

## A second example: a check before a commit

A team does not allow the word `FIXME` in its source code. The check searches a folder and prints
every place that has the word:

```console
$ cat src/orders.c
int total(int count) {
    /* FIXME: use the discount */
    return count * 100;
}
$ cat src/mail.c
void send_mail(void) {
}
```

```console
$ trex grep -n FIXME src/
src/orders.c:2:    /* FIXME: use the discount */
```

The exit status is `0` here, because there is a match, so a script can stop the commit. GNU grep needs
`-r` to search a folder. `trex grep` searches it with or without `-r`.

## Where it differs from GNU grep

| Case | What `trex grep` does |
|---|---|
| A folder without `-r` | Searches it, and leaves out hidden files and the files listed in `.gitignore`. |
| No file and no pipe | Searches the current folder. |
| A file in UTF-16 or UTF-32 | Decodes the text. `-U` searches its bytes. |
| `-w` next to a letter such as `é` | Counts it as a letter, so `foo` is not a whole word in `éfoo`. |
| `-P` | Uses the regular expressions of TREX and not those of Perl. |
| `-t` | Uses a TREX pattern. GNU grep has no such option. |
| A match in a binary file | Writes `binary file matches` to the error output, as GNU grep 3.12 does. |

## Common mistakes

### `error|warning` finds nothing

In a basic regular expression `|` is an ordinary character. Add `-E`:

```console
$ trex grep 'error:|warning:' build.log

$ trex grep -E 'error:|warning:' build.log
orders.c:88: warning: unused variable 'total'
mail.c:14: error: missing ';' before '}'
mail.c:20: error: unknown name 'adress'
```

### A bracket finds too many lines

Brackets mean "one of these characters", so `[4/4]` finds every line with a `4` or a `/`. `-F` searches
for the exact text:

```console
$ trex grep -F '[4/4]' build.log
[4/4] link failed: 2 errors, 1 warning
```

## Next steps

- [Search with the default command](../the-default-command/) for a search that detects the kind of pattern.
- [Search a folder of files](../search-a-folder-of-files/) for the options that choose files.
- [`trex grep`](../../../reference/cli/grep/) in the reference lists every option.

---
title: Other tools
linkTitle: index, grammar, bpe and others
weight: 9
---

## `trex index`

```text
trex index FOLDER... [--list] [-g GLOB]... [--hidden] [--no-ignore]
```

`trex index` writes an index of a folder, so that later scans open fewer files. [Indexes](../../tools/indexes/)
describes it.

| Option | Effect |
|---|---|
| `--list` | Prints what the index has, and writes nothing. |
| `-g GLOB` | Includes only files whose path fits. |
| `--hidden`, `--no-ignore` | Also includes hidden files, or ignored files. |

## `trex prefilter`

```text
trex prefilter FILE --literal TEXT... [OPTION]...
```

`trex prefilter` prints whether a text can be in a file. [Prefilters](../../tools/prefilters/) describes it.

| Option | Effect |
|---|---|
| `--literal TEXT` | The text to look for. Repeat it for more texts. |
| `--filter KIND` | The kind of filter: `bloom`, `cuckoo` or `xor`. |
| `--verify` | Checks that the filter misses no text. |
| `--text TEXT` | Reads this text in place of a file. |

## `trex grammar`

```text
trex grammar GRAMMAR_FILE FILE [OPTION]...
trex grammar --grammar-text GRAMMAR --text TEXT [OPTION]...
```

`trex grammar` checks a text against a grammar and prints its structure. [Grammars](../../tools/grammars/) describes
the form of a grammar.

| Option | Effect |
|---|---|
| `--start NAME` | The part that describes the whole text. The default is the first one. |
| `--count` | Prints the number of ways to read the text. |
| `--best` | Prints the probability of the most probable way. |
| `--prob` | Prints the sum of the probabilities of all ways. |
| `--segment TEXT --dict FILE` | Splits a text without spaces into words of the file. |
| `--list` | With `--segment`, prints each result. |

Without an option, the command prints the structure of the text. Use only one of `--count`, `--best`, `--prob` and `--list`.
With `--segment`, `--prob` is not possible.

## `trex bpe`

```text
trex bpe train FILE [--merges N] [--max-bytes N]
trex bpe encode FILE --model MODEL_FILE
trex bpe encode --text TEXT --model MODEL_FILE
```

`trex bpe train` finds the most frequent pieces of words in a text and prints them. `trex bpe encode` splits a text into
these pieces.
[Subword tokenizers](../../tools/subword-tokenizers/) describes both.

| Option | Effect |
|---|---|
| `--merges N` | The number of steps. The default is 1000. |
| `--max-bytes N` | Reads only the first N bytes of the text. |
| `--model FILE` | The output of `trex bpe train`. |

## `trex compress`

```text
trex compress FILE [OPTION]...
trex compress --text TEXT [OPTION]...
```

`trex compress` estimates how small a text can be compressed. It writes no compressed file. The command is only in a
build that you make with `cargo build --release --features compress`. [Compression](../../tools/compression/) describes
the output.

| Option | Effect |
|---|---|
| `--compare` | Prints the result of every model, with its speed. |
| `--no-baked` | Does not use the English text that is part of TREX. |
| `--prior-cache FOLDER` | Keeps the prepared data in a folder, so that the next start is faster. |
| `--max-bytes N` | Reads only the first N bytes. |
| `--chunks N` | Uses N cores, or all cores with `0`. |
| `--gpu`, `--hybrid` | Uses the graphics card, or the card and the processor. |
| `--second-mixer` | Adds a second mixer, which reads the rhythm of the text. |

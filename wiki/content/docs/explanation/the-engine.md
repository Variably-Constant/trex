---
title: The engine
linkTitle: The engine
weight: 20
---

This page explains how TREX finds the matches of a pattern, and how the time for a search depends on the pattern.

## The steps of a search

1. TREX checks whether a match is possible. If the pattern contains the word `"FATAL"` and the text does not, the search ends here.
2. For a simple pattern, such as one word or `\W \N`, TREX searches the text directly. It then needs no engine.
3. For every other pattern, TREX divides the text into tokens, and an engine compares the pattern with them.

With the environment variable `TREX_TRACE=1`, TREX prints how it did each search.

## Two engines

The first engine goes through the tokens once. At each token, it keeps every place in the pattern that is still possible, so it never
goes back in the text. It can do most patterns: tokens, conditions on values, `|`, repetitions, and saved names.

The second engine starts at each token, and collects all tokens at which a match can end. TREX uses it for patterns with one of these
forms:

| Form | Example |
|---|---|
| Brackets and their content | `\B(...)` |
| The text before or after a match | `~(A)`, `!~(A)`, `~<(A)` |
| A repetition that never gives a token back | `(?>A)`, `A++` |
| The longer choice, or only the first one | `A \|\| B`, `A \|> B` |
| A condition from an axis | `@seam`, `@super`, `\F{...}`, `\N{>+1}` |
| A number of different tokens | `("a" "b" "c")~1` |
| Spaces as a part of the pattern | `\S` |

On a large text, the second engine uses all processor cores.

## How the time grows

| Pattern | The time grows |
|---|---|
| Without a saved name | In proportion to the number of tokens. |
| `\W:x =x`, which saves one token | In proportion to the number of tokens. |
| `\W+:x =x`, which saves any number of tokens | With the square of the number of tokens. |
| With a form for the second engine | At most with a fixed power of the number of tokens, but never exponentially. |

So for a large file, save single tokens and not repetitions.

## No exponential time

Some regular expressions need a very long time in other programs. The usual example is `(a+)+b`. A program that goes back in the text
tests every way to divide a row of `a` characters between the two `+`. Each two additional characters make this about four times
slower:

| Characters | Time |
|---|---|
| 14 | 394 µs |
| 28 | 4.26 s |

TREX never goes back in the text. The comparable pattern `(.*)* \N`, in a text without a number, needs 33 to 39 ns for each token. This
is true for 50,000 tokens and also for 800,000. The program
[linear_immunity](https://github.com/Variably-Constant/trex/blob/main/examples/linear_immunity.rs) runs both examples.

[TREX and regular expressions](../trex-and-regex/#nested-repetitions) compares TREX with Python and PowerShell in the same way.

## How the special forms work

| Form | What the engine does |
|---|---|
| `\W:name`, `=name` | Each possible match has its own saved values, so TREX does not search for them again. |
| `\B(...)` | TREX finds the partner of each bracket before the comparison. Brackets inside brackets need no additional work. |
| `~"text"` | TREX searches the rest of the text for these characters, and does not compare tokens. |

---
title: Grammars, tokenizers and prefilters
linkTitle: Tools
weight: 4
---

These are the objects of the [other tools](../../streams/).

## Grammar

A grammar from [New-TrexGrammar](../../streams/#new-trexgrammar). `Start` is the part that describes the whole text, and `Rules` lists
all parts:

```powershell
PS> $sum = New-TrexGrammar 'expr := <expr> "+" <expr> @0.5 | number @0.5'
PS> $sum.CountParses('1 + 2 + 3'), $sum.BestProbability('1 + 2 + 3')
2
0.03125
```

| Method | Result |
|---|---|
| `Parse(text)` | The structure as a [ParseNode](#parsenode), or `$null`. |
| `Test(text)` | `$true` if the text fits the grammar. |
| `CountParses(text)` | The number of possible structures. |
| `BestProbability(text)` | The probability of the most probable structure. |
| `TotalProbability(text)` | The sum of the probabilities of all structures. |

These methods split a text without spaces into words. `words` is an array of strings:

| Method | Result |
|---|---|
| `Segment(text, words)` | Each result as a [Tiling](#tiling). The most probable one is first. |
| `CountSegmentations(text, words)` | The number of results. |
| `BestSegmentationProbability(text, words)` | The probability of the most probable result. |

## ParseNode

One part of the structure of a text:

| Property | Type | Contents |
|---|---|---|
| `Rule` | `string` | The part of the grammar. It is empty for a token. |
| `Text` | `string` | The text, with one space between the tokens. |
| `Children` | [ParseNode](#parsenode)`[]` | The parts inside. |
| `Expression` | `string` | The whole structure as one line. |
| `Path` | `string` | The file. It is empty for text. |

## Tiling

One way to split a text into words:

| Property | Type | Contents |
|---|---|---|
| `Words` | `string[]` | The words. |
| `Probability` | `double` | The probability of the most probable structure. |
| `Parses` | `ulong` | The number of structures. |

## Bpe

A subword tokenizer from [New-TrexBpe](../../streams/#new-trexbpe). `Merges` is the number of its steps, and `Model` is the text that
`Export-TrexBpe` writes. `Encode(text)` splits a text into subwords.

## Prefilter

A filter from [New-TrexPrefilter](../../streams/#new-trexprefilter). `Filter` is its kind, and `Bytes` is the size of the text.
`MightContain(word)` returns `$false` if the word is not in the text.

## LiteralTest

The result for one word, from [Test-TrexPrefilter](../../streams/#test-trexprefilter):

| Property | Type | Contents |
|---|---|---|
| `Literal` | `string` | The word. |
| `Filter` | [FilterKind](../enumerations/) | The kind of filter. |
| `MightOccur` | `bool` | `$false` if the filter excludes the word. |
| `Occurs` | `bool` | `$true` if the text contains the word. |

## FilterCheck

The result of `Test-TrexPrefilter -Verify` for one kind of filter:

| Property | Type | Contents |
|---|---|---|
| `Filter` | [FilterKind](../enumerations/) | The kind of filter. |
| `PresentProbes` | `long` | The number of tested parts of the text. |
| `FalseNegatives` | `long` | How many of them the filter excluded. This must be 0. |
| `AbsentProbes` | `long` | The number of tested words that are not in the text. |
| `AbsentRejected` | `long` | How many of them the filter excluded. |

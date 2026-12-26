---
title: Streams and other tools
linkTitle: Streams, tools
weight: 80
---

These cmdlets search text that arrives in pieces, read text with a grammar, split words into subwords, and test quickly whether a
text can contain a word. [Tools](../../tools/) explains each tool, with the same examples in the other languages.

## New-TrexStreamScanner

Makes a scanner for text that arrives in pieces. A match can start in one piece and end in the next one:

```powershell
PS> $scan = New-TrexStreamScanner '\E'
PS> $scan.Push("mail bob@x.com`nand ann@y.").Text
bob@x.com

PS> $scan.Push("org now`nthen ted@z.net").Text
ann@y.org

PS> $scan.Finish().Text
ted@z.net
```

`Push` accepts the next piece and returns the matches that later text cannot change. `Finish` ends the stream and returns the other
matches. Each one is a [StreamMatch](../types/matches-and-files/#streammatch), and its position counts from the start of the stream.

| Parameter | Effect |
|---|---|
| `-Pattern` | The pattern, or a list of patterns. It cannot use your own [names](../atoms/). |
| `-Bytes` | Reads the pattern as a regular expression for bytes. The pieces are then `byte[]` values. |

## New-TrexGrammar

Makes a grammar object from a text or a file. [Grammars](../../tools/grammars/) describes the lines of a grammar:

```console
$ cat arith.grammar
expr   := <expr> "+" <term> | <expr> "-" <term> | <term>
term   := <term> "*" <factor> | <term> "/" <factor> | <factor>
factor := number | ident | "(" <expr> ")"
```

```powershell
PS> $grammar = New-TrexGrammar -Path ./arith.grammar
PS> $grammar.Test('2 +')
False

PS> $grammar.Parse('2 + 3 * 4').Expression
(expr 2 + (term 3 * 4))
```

| Parameter | Effect |
|---|---|
| `-Source` | The text of the grammar. |
| `-Path` | The file with the grammar. |
| `-Start term` | The part that describes the whole text. The default is the first part of the grammar. |

[Grammar](../types/tools/#grammar) lists the methods of the object.

## Invoke-TrexGrammar

Reads a text with a grammar, and returns its structure as a [ParseNode](../types/tools/#parsenode):

```powershell
PS> (Invoke-TrexGrammar $grammar '2 - 3 - 4').Expression
(expr (expr 2 - 3) - 4)

PS> Invoke-TrexGrammar 'expr := <expr> "+" <expr> | number' '1 + 2 + 3 + 4' -Count
5
```

A text that does not fit the grammar gives an error.

| Parameter | Effect |
|---|---|
| `-Grammar` | A grammar object, or the text of a grammar. |
| `-Start` | Another part that describes the whole text. |
| `-Count` | Returns the number of possible structures. |
| `-Best` | Returns the probability of the most probable structure. |
| `-Probability` | Returns the sum of the probabilities of all structures. |
| `-Segment notebookcover` | Splits this text into words of the dictionary, in every way that fits the grammar. |
| `-Dictionary` | The words for `-Segment`. |

It also has the parameters for [text](../common-parameters/#text) and [files](../common-parameters/#files). The time for `-Count`,
`-Best` and `-Probability` grows quickly with the length of a text, so give the cmdlet one sentence at a time.

## New-TrexBpe

Trains a [subword tokenizer](../../tools/subword-tokenizers/) on a text. It splits words into pieces that are frequent in the text:

```console
$ cat corpus.txt
low low low low lower lower
newest newest newest widest
```

```powershell
PS> $model = New-TrexBpe -Path ./corpus.txt -Merges 10
PS> $model.Encode('lower lowest') -join ' '
low er </w> low est</w>
```

`</w>` marks the end of a word.

| Parameter | Effect |
|---|---|
| `-Merges 10` | The number of steps. Each step joins two pieces. The default is 1000. |
| `-MaxBytes 10MB` | Uses only the first 10 MB of the text. |

It also has the parameters for [text](../common-parameters/#text) and [files](../common-parameters/#files).

## Export-TrexBpe

Writes a tokenizer to a file. `-Bpe` is the tokenizer, and `-Path` is the file:

```powershell
PS> Export-TrexBpe -Path ./words.bpe -Bpe $model
```

## Import-TrexBpe

Reads a tokenizer from the file in `-Path`. The file can come from `Export-TrexBpe` or from `trex bpe train`:

```powershell
PS> $model = Import-TrexBpe -Path ./words.bpe
PS> $model.Encode('lowest') -join ' '
low est</w>
```

## ConvertTo-TrexBpe

Splits text into subwords, and returns each one as a string:

```powershell
PS> 'lower', 'lowest' | ConvertTo-TrexBpe $model
low
er
</w>
low
est</w>
```

`-Bpe` is the tokenizer. The cmdlet also has the parameters for [text](../common-parameters/#text) and
[files](../common-parameters/#files).

## New-TrexPrefilter

Makes a [prefilter](../../tools/prefilters/), a small summary of a text. It shows quickly that a word is not in the text:

```powershell
PS> $filter = New-TrexPrefilter -InputObject 'invoice-1024 sent, port=10230'
PS> $filter.MightContain('invoice-1024'), $filter.MightContain('invoice-2048')
True
False
```

`$false` is always correct. After `$true`, search the text, because the word can still be missing.

`-Filter` chooses the kind: `Bloom`, `Cuckoo` or `Xor`. The cmdlet also has the parameters for [text](../common-parameters/#text) and
[files](../common-parameters/#files).

## Test-TrexPrefilter

Tests words with a prefilter, and then searches the text for them:

```powershell
PS> $text = 'invoice-1024 sent, port=10230'
PS> Test-TrexPrefilter -InputObject $text -Literal invoice-1024, invoice-2048, invoice-1023

Literal      Filter MightOccur Occurs
-------      ------ ---------- ------
invoice-1024 Bloom  True       True
invoice-2048 Bloom  False      False
invoice-1023 Bloom  True       False
```

The filter does not exclude `invoice-1023`, but the word is not in the text.

| Parameter | Effect |
|---|---|
| `-Literal` | The words to test. |
| `-Filter Cuckoo` | The kind of filter: `Bloom`, `Cuckoo` or `Xor`. |
| `-Verify` | Tests all three kinds with this text, and counts wrong results. |

It also has the parameters for [text](../common-parameters/#text) and [files](../common-parameters/#files).

---
title: Learn a subword tokenizer
linkTitle: Learn a subword tokenizer
weight: 3
aliases:
  - /docs/how-to/learn-a-subword-tokenizer/
---

A language model or a search index has a fixed list of words. A new word, such as `reconnecting`, is not in the list.
A subword tokenizer splits such a word into known pieces, here `re` and `connecting`. This guide creates the list of
pieces from your own text, with byte-pair encoding (BPE).

## The text to learn from

```console
$ cat corpus.txt
connect connect connect connected connected connecting connecting
error error errors errors reload reload loading loading loaded
restart restart restarted restarting waiting waiting waited
```

`reconnecting` is not in this text, but `re` and `connecting` are frequent.

## Learn the pieces

BPE starts with single letters. In each step it joins the two neighboring pieces that appear together most often. The
number of steps is the number of merges:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex bpe train corpus.txt --merges 5
trex bpe: learned 5 merges from 189 bytes in 0.0s
c	o
c	t
co	n
con	n
conn	e
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let corpus = b"connect connect connect connected connected connecting connecting
error error errors errors reload reload loading loading loaded
restart restart restarted restarting waiting waiting waited
";
let bpe = trex::bpe::Bpe::train(corpus, 5);
assert_eq!(bpe.to_lines(), "c\to\nc\tt\nco\tn\ncon\tn\nconn\te\n");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for merge in trex.Bpe.train(path="corpus.txt", merges=5).model.splitlines():
...     print(merge.split("\t"))
['c', 'o']
['c', 't']
['co', 'n']
['con', 'n']
['conn', 'e']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (New-TrexBpe -Path ./corpus.txt -Merges 5).Model
c	o
c	t
co	n
con	n
conn	e
```
{{< /tab >}}
{{< /tabs >}}

The first merge joins `c` and `o`, and the third one adds `n`. After five merges, the piece `conne` exists.

## Split new words

With 30 merges, TREX splits `reconnecting` into two pieces. The command line saves the merges in a file first, and
`--model` reads the file:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex bpe train corpus.txt --merges 30 > words.bpe
trex bpe: learned 30 merges from 189 bytes in 0.0s
$ trex bpe encode --text 'reconnecting' --model words.bpe
re connecting</w>
$ trex bpe encode --text 'loader' --model words.bpe
load er </w>
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let corpus = b"connect connect connect connected connected connecting connecting
error error errors errors reload reload loading loading loaded
restart restart restarted restarting waiting waiting waited
";
let bpe = trex::bpe::Bpe::train(corpus, 30);
assert_eq!(bpe.encode(b"reconnecting"), ["re", "connecting</w>"]);
assert_eq!(bpe.encode(b"loader"), ["load", "er", "</w>"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> bpe = trex.Bpe.train(path="corpus.txt", merges=30)
>>> bpe.encode("reconnecting")
['re', 'connecting</w>']
>>> bpe.encode("loader")
['load', 'er', '</w>']
>>> bpe.save("words.bpe")
>>> trex.Bpe.load("words.bpe").encode("reconnected")
['re', 'connected</w>']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $bpe = Get-Content -Path ./corpus.txt | New-TrexBpe -Merges 30
PS> $bpe.Encode('reconnecting') -join ' '
re connecting</w>

PS> $bpe.Encode('loader') -join ' '
load er </w>

PS> Export-TrexBpe ./words.bpe -Bpe $bpe
PS> (Import-TrexBpe ./words.bpe).Encode('reconnected') -join ' '
re connected</w>
```
{{< /tab >}}
{{< /tabs >}}

`</w>` marks the end of a word. With it, `connect` at the end of a word and `connect` inside `connected` are two
different pieces.

## Choose the number of merges

| Merges | Result |
|---|---|
| Few | Many short pieces. Every word can be split, but the pieces have little meaning. |
| Many | Whole words of your text become pieces. A new word still splits into smaller ones. |

With five merges, the same word has eight pieces:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex bpe train corpus.txt --merges 5 > small.bpe
trex bpe: learned 5 merges from 189 bytes in 0.0s
$ trex bpe encode --text 'reconnecting' --model small.bpe
r e conne ct i n g </w>
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let corpus = b"connect connect connect connected connected connecting connecting
error error errors errors reload reload loading loading loaded
restart restart restarted restarting waiting waiting waited
";
let small = trex::bpe::Bpe::train(corpus, 5);
assert_eq!(small.encode(b"reconnecting"), ["r", "e", "conne", "ct", "i", "n", "g", "</w>"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Bpe.train(path="corpus.txt", merges=5).encode("reconnecting")
['r', 'e', 'conne', 'ct', 'i', 'n', 'g', '</w>']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (New-TrexBpe -Path ./corpus.txt -Merges 5).Encode('reconnecting') -join ' '
r e conne ct i n g </w>
```
{{< /tab >}}
{{< /tabs >}}

This example is very small. For a real text, start with 1000, which is the default, and compare how many pieces the
words of a second text have.

## A second example: product codes

BPE also finds the pieces of codes, without a description of their form:

```console
$ cat codes.txt
SHOE-RED-42 SHOE-RED-43 SHOE-BLUE-42 SHOE-BLUE-44
SHIRT-RED-M SHIRT-RED-L SHIRT-BLUE-M SHIRT-BLUE-L
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex bpe train codes.txt --merges 25 > codes.bpe
trex bpe: learned 25 merges from 100 bytes in 0.0s
$ trex bpe encode --text 'SHIRT-RED-XL' --model codes.bpe
SHIRT-RED- X L</w>
$ trex bpe encode --text 'SHOE-RED-44' --model codes.bpe
SHOE-RED- 44 </w>
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let codes = trex::bpe::Bpe::train(b"SHOE-RED-42 SHOE-RED-43 SHOE-BLUE-42 SHOE-BLUE-44
SHIRT-RED-M SHIRT-RED-L SHIRT-BLUE-M SHIRT-BLUE-L
", 25);
assert_eq!(codes.encode(b"SHIRT-RED-XL"), ["SHIRT-RED-", "X", "L</w>"]);
assert_eq!(codes.encode(b"SHOE-RED-44"), ["SHOE-RED-", "44", "</w>"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> codes = trex.Bpe.train(path="codes.txt", merges=25)
>>> codes.encode("SHIRT-RED-XL")
['SHIRT-RED-', 'X', 'L</w>']
>>> codes.encode("SHOE-RED-44")
['SHOE-RED-', '44', '</w>']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $codes = New-TrexBpe -Path ./codes.txt -Merges 25
PS> $codes.Encode('SHIRT-RED-XL') -join ' '
SHIRT-RED- X L</w>

PS> $codes.Encode('SHOE-RED-44') -join ' '
SHOE-RED- 44 </w>
```
{{< /tab >}}
{{< /tabs >}}

A new size, such as `XL`, splits into smaller pieces, and the rest of the code is one piece.

## Common mistakes

### The pieces do not fit the words

The merges depend on the text they come from. Learn them from the same kind of text that you split later, such as logs
for logs.

## Next steps

- [Split words that run together](../split-run-together-words/) splits with a list of words that you write.
- [Subword tokenizers](../../../reference/tools/subword-tokenizers/) in the reference lists every option.

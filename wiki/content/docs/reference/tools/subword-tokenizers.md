---
title: Subword tokenizers
linkTitle: Subword tokenizers
weight: 4
---

A subword tokenizer splits words into pieces that are frequent in a text. TREX finds the pieces with byte-pair encoding
(BPE). It starts with single letters. In each step, it joins the two neighboring pieces that appear together most often:

```console
$ cat corpus.txt
low low low low lower lower
newest newest newest widest
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex bpe train corpus.txt --merges 10
trex bpe: learned 10 merges from 56 bytes in 0.0s
l	o
lo	w
e	s
es	t
est	</w>
low	</w>
e	w
ew	est</w>
n	ewest</w>
e	r

$ trex bpe train corpus.txt --merges 10 > words.bpe
trex bpe: learned 10 merges from 56 bytes in 0.0s
$ trex bpe encode --text 'lower lowest' --model words.bpe
low er </w> low est</w>
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let model = trex::bpe::Bpe::train(b"low low low low lower lower\nnewest newest newest widest\n", 10);
assert_eq!(model.encode(b"lower lowest"), ["low", "er", "</w>", "low", "est</w>"]);
let same = trex::bpe::Bpe::parse(&model.to_lines()).expect("a model");
assert_eq!(same.encode(b"lowest"), ["low", "est</w>"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> model = trex.Bpe.train(path="corpus.txt", merges=10)
>>> model.encode("lower lowest")
['low', 'er', '</w>', 'low', 'est</w>']
>>> model.save("words.bpe")
>>> trex.Bpe.load("words.bpe").encode("lowest")
['low', 'est</w>']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $model = New-TrexBpe -Path ./corpus.txt -Merges 10
PS> $model.Encode('lower lowest') -join ' '
low er </w> low est</w>

PS> Export-TrexBpe ./words.bpe -Bpe $model
PS> (Import-TrexBpe ./words.bpe).Encode('lowest') -join ' '
low est</w>
```
{{< /tab >}}
{{< /tabs >}}

Each output line of `trex bpe train` is one step: the two pieces that it joins, with a tab between them. `</w>` marks the end
of a word. `lowest` is not in the text, but both of its pieces are.

On the command line, `trex bpe encode` reads the steps from a file. Rust, Python and PowerShell read the same file.

## Functions

| Task | Rust | Python | PowerShell |
|---|---|---|---|
| Learn from a text | `Bpe::train(text, 1000)` | `trex.Bpe.train(text, merges=1000)` | `$text \| New-TrexBpe -Merges 1000` |
| Learn from files | | `trex.Bpe.train(path=FILES)` | `New-TrexBpe -Path FILES` |
| Split a text | `model.encode(text)` | `model.encode(text)` | `$model.Encode(TEXT)`, `ConvertTo-TrexBpe` |
| Write the model | `model.to_lines()` | `model.save(FILE)` | `Export-TrexBpe FILE` |
| Read a model | `Bpe::parse(lines)` | `trex.Bpe.load(FILE)` | `Import-TrexBpe FILE` |

- The default number of steps is 1000. The same text and the same number always give the same model.
- For a very large text, `--max-bytes N` uses only its start. In Python, the parameter is `max_bytes`, and in
  PowerShell `-MaxBytes`.

The guide [Learn a subword tokenizer](../../../how-to/grammars-words-and-compression/learn-a-subword-tokenizer/) shows how to
choose the number of steps.

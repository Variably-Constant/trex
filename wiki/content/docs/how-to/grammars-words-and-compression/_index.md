---
title: Grammars, words and compression
linkTitle: Grammars, words and compression
weight: 7
---

Use these guides when a pattern is not enough: for text with rules inside rules, and for the way a text is built from
words.

| Guide | Use it for |
|---|---|
| [Parse with a grammar](parse-with-a-grammar/) | Checking a rule or a formula, and finding which parts of it belong together. |
| [Split words that run together](split-run-together-words/) | Turning `priceperitem` into three words with a list of words. |
| [Learn a subword tokenizer](learn-a-subword-tokenizer/) | Splitting new words into pieces that are frequent in your own text. |
| [Measure how far text compresses](measure-how-far-text-compresses/) | Estimating how small a file can get, and comparing how much two files repeat themselves. |

A grammar describes a whole text, and a pattern describes a part to find. To find brackets that belong together, a
pattern is enough: use the guide on [calls and brackets](../read-and-change-code/match-calls-and-brackets/).

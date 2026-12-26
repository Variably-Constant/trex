---
title: Split words that run together
linkTitle: Split words that run together
weight: 2
aliases:
  - /docs/how-to/split-run-together-words/
---

A program exported a table, and the spaces in the column names are gone: `priceperitem`, `itemsoldtotal`. This guide
splits such names with a list of words, and chooses the right result when there are two.

## The list of words

Write the words that can be in the names into a file, one on each line:

```console
$ cat words.txt
item
items
sold
old
total
price
per
```

## One name can have two results

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex grammar --grammar-text 'name := <name> ident | ident' --segment priceperitem --dict words.txt --list
price per item	1	1

$ trex grammar --grammar-text 'name := <name> ident | ident' --segment itemsoldtotal --dict words.txt --list
item sold total	1	1
items old total	1	1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let words: Vec<String> = ["item", "items", "sold", "old", "total", "price", "per"].map(String::from).to_vec();
let any = trex::Grammar::parse("name := <name> ident | ident").expect("a grammar");
assert_eq!(any.segment("priceperitem", &words).len(), 1);
let results: Vec<String> = any.segment("itemsoldtotal", &words).iter().map(|result| result.words.join(" ")).collect();
assert_eq!(results, ["item sold total", "items old total"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> words = open("words.txt").read().split()
>>> any_words = trex.Grammar("name := <name> ident | ident")
>>> for name in ["priceperitem", "itemsoldtotal"]:
...     print([" ".join(result.words) for result in any_words.segment(name, words)])
['price per item']
['item sold total', 'items old total']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $words = Get-Content -Path ./words.txt
PS> $any = New-TrexGrammar 'name := <name> ident | ident'
PS> 'priceperitem', 'itemsoldtotal' | ForEach-Object { Invoke-TrexGrammar $any -Segment $_ -Dictionary $words }

Words               Probability Parses
-----               ----------- ------
{price, per, item}            1      1
{item, sold, total}           1      1
{items, old, total}           1      1
```
{{< /tab >}}
{{< /tabs >}}

`priceperitem` has one result. `itemsoldtotal` has two: `item sold total` and `items old total`. The list of words
alone cannot show which one is right.

| Part | What it does |
|---|---|
| `--segment` | Is the text to split. |
| `--dict` | Is the file with the words. |
| `--grammar-text` | Is a grammar for the result. `name := <name> ident \| ident` allows one word or more, in any order. |
| `--list` | Prints each result, its probability and the number of ways the grammar can read it. |

## Choose the right result

A grammar can describe which words follow each other. Here a name is a price for each item, or a total of sold
items:

```console
$ cat columns.grammar
name  := <thing> "sold" "total" | "price" "per" <thing>
thing := "item" | "items"
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex grammar columns.grammar --segment itemsoldtotal --dict words.txt --list
item sold total	1	1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let words: Vec<String> = ["item", "items", "sold", "old", "total", "price", "per"].map(String::from).to_vec();
let columns = trex::Grammar::parse(r#"name  := <thing> "sold" "total" | "price" "per" <thing>
thing := "item" | "items"
"#).expect("a grammar");
let results = columns.segment("itemsoldtotal", &words);
assert_eq!(results.len(), 1);
assert_eq!(results[0].words, ["item", "sold", "total"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> columns = trex.Grammar(open("columns.grammar").read())
>>> [" ".join(result.words) for result in columns.segment("itemsoldtotal", words)]
['item sold total']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $columns = New-TrexGrammar -Path ./columns.grammar
PS> Invoke-TrexGrammar $columns -Segment itemsoldtotal -Dictionary $words

Words               Probability Parses
-----               ----------- ------
{item, sold, total}           1      1
```
{{< /tab >}}
{{< /tabs >}}

`items old total` does not fit the grammar, so only the right result is left.
[Parse with a grammar](../parse-with-a-grammar/) explains the form of the grammar.

## A second example: prefer fewer words

With a large list of words, a name often splits into many short words. Weights prefer the results with fewer words.
`@0.5` gives each word the probability one half, so each additional word makes the result less probable:

```console
$ cat products.txt
note
book
notebook
cover
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex grammar --grammar-text 'name := <name> ident @0.5 | ident @0.5' --segment notebookcover --dict products.txt --list
notebook cover	0.25	1
note book cover	0.125	1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let products = ["note", "book", "notebook", "cover"].map(String::from);
let weighted = trex::Grammar::parse("name := <name> ident @0.5 | ident @0.5").expect("a grammar");
let results = weighted.segment("notebookcover", &products);
assert_eq!((results[0].words.join(" "), results[0].probability), ("notebook cover".to_string(), 0.25));
assert_eq!((results[1].words.join(" "), results[1].probability), ("note book cover".to_string(), 0.125));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> weighted = trex.Grammar("name := <name> ident @0.5 | ident @0.5")
>>> for result in weighted.segment("notebookcover", open("products.txt").read().split()):
...     print(" ".join(result.words), result.probability)
notebook cover 0.25
note book cover 0.125
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $weighted = New-TrexGrammar 'name := <name> ident @0.5 | ident @0.5'
PS> Invoke-TrexGrammar $weighted -Segment notebookcover -Dictionary (Get-Content -Path ./products.txt)

Words               Probability Parses
-----               ----------- ------
{notebook, cover}          0.25      1
{note, book, cover}       0.125      1
```
{{< /tab >}}
{{< /tabs >}}

The most probable result is the first line.

## Common mistakes

### There is no result

Every part of the text has to be in the list. `unit` is missing here, so TREX prints nothing:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex grammar --grammar-text 'name := <name> ident | ident' --segment priceperunit --dict words.txt --list
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let words: Vec<String> = ["item", "items", "sold", "old", "total", "price", "per"].map(String::from).to_vec();
let any = trex::Grammar::parse("name := <name> ident | ident").expect("a grammar");
assert!(any.segment("priceperunit", &words).is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> any_words.segment("priceperunit", words)
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> @(Invoke-TrexGrammar $any -Segment priceperunit -Dictionary $words).Count
0
```
{{< /tab >}}
{{< /tabs >}}

Add the word to the file.

## Next steps

- [Split records with no separator](../../pull-out-data/split-records-with-no-separator/) works without a list of
  words.
- [Split a text without spaces](../../../reference/tools/grammars/#split-a-text-without-spaces) in the reference lists every option.

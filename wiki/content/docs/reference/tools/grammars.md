---
title: Grammars
linkTitle: Grammars
weight: 3
---

A grammar describes how the parts of a text fit together. Each line has the name of a part, `:=` and what the part is made
of. This grammar is for sums and products:

```console
$ cat arith.grammar
expr   := <expr> "+" <term> | <expr> "-" <term> | <term>
term   := <term> "*" <factor> | <term> "/" <factor> | <factor>
factor := number | ident | "(" <expr> ")"
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex grammar arith.grammar --text '2 + 3 * 4'
(expr 2 + (term 3 * 4))
$ trex grammar arith.grammar --text '2 - 3 - 4'
(expr (expr 2 - 3) - 4)
$ trex grammar arith.grammar --text '2 +'
no parse
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let grammar = trex::Grammar::parse(
    r#"expr   := <expr> "+" <term> | <expr> "-" <term> | <term>
term   := <term> "*" <factor> | <term> "/" <factor> | <factor>
factor := number | ident | "(" <expr> ")""#,
)
.expect("a grammar");
let tree = grammar.parse_input(b"2 + 3 * 4").expect("the text fits");
assert_eq!(tree.sexpr(), "(expr 2 + (term 3 * 4))");
assert!(grammar.parse_input(b"2 +").is_none());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> grammar = trex.Grammar(trex.read("arith.grammar"))
>>> grammar.parse("2 + 3 * 4").expression
'(expr 2 + (term 3 * 4))'
>>> grammar.parse("2 - 3 - 4").expression
'(expr (expr 2 - 3) - 4)'
>>> grammar.accepts("2 +")
False
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $grammar = New-TrexGrammar -Path ./arith.grammar
PS> (Invoke-TrexGrammar $grammar '2 + 3 * 4').Expression
(expr 2 + (term 3 * 4))

PS> (Invoke-TrexGrammar $grammar '2 - 3 - 4').Expression
(expr (expr 2 - 3) - 4)

PS> $grammar.Test('2 +')
False
```
{{< /tab >}}
{{< /tabs >}}

The output has each part in brackets, with its name. A part with only one part inside is left out, so `2` is not
`(term (factor 2))`.

## Forms

| Form | Fits |
|---|---|
| `<name>` | Another part of the grammar. |
| `"+"` | One token with exactly this text. |
| `number`, `ident`, `string`, `punct` | One number, word, text in quotes or sign. |
| `ip`, `url`, `email`, `time` | One token of this kind. |
| `A B` | A, and then B. |
| `A \| B` | A or B. |
| `( A B \| C )` | A group. |
| `A*`, `A+`, `A?` | Any number of A, one or more, or none or one. |
| `A @0.5` | A with a [weight](#weights). |
| `# text` | Nothing. The text is a comment. |

- The first part describes the whole text. `--start NAME` chooses another part.
- A sign of two characters, such as `>=`, is two tokens: `">" "="`.
- The order of the alternatives does not change whether a text fits. Where a text has several trees, `--text` prints one of
  them, and an earlier alternative comes first.
- Each name in `<` and `>` needs a line of its own, and each part has one line. TREX prints an error for the first mistake.
- The grammar file can be in UTF-8, UTF-16 or UTF-32.
- A part that starts with itself, such as `expr` above, groups from the left: `2 - 3 - 4` is `(2 - 3) - 4`.

## Count the ways to read a text

A grammar can allow several structures for one text. `--count` prints their number:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex grammar --grammar-text 'expr := <expr> "+" <expr> | number' --text '1 + 2 + 3 + 4' --count
5
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let grammar = trex::Grammar::parse(r#"expr := <expr> "+" <expr> | number"#).expect("a grammar");
assert_eq!(grammar.count_parses(b"1 + 2 + 3 + 4"), 5);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Grammar('expr := <expr> "+" <expr> | number').count("1 + 2 + 3 + 4")
5
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Invoke-TrexGrammar 'expr := <expr> "+" <expr> | number' '1 + 2 + 3 + 4' -Count
5
```
{{< /tab >}}
{{< /tabs >}}

The number is 0 for a text that does not fit, and the command then ends with an error status.

## Weights

A weight after an alternative, such as `@0.5`, is its probability. The probability of a structure is the product of the
weights of all its alternatives:

| Option | Rust | Python | PowerShell | Result |
|---|---|---|---|---|
| `--best` | `best_parse_prob` | `best` | `-Best` | The probability of the most probable structure. |
| `--prob` | `total_prob` | `probability` | `-Probability` | The sum for all structures. |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex grammar --grammar-text 'expr := <expr> "+" <expr> @0.5 | number @0.5' --text '1 + 2 + 3' --best
0.03125
$ trex grammar --grammar-text 'expr := <expr> "+" <expr> @0.5 | number @0.5' --text '1 + 2 + 3' --prob
0.0625
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let grammar = trex::Grammar::parse(r#"expr := <expr> "+" <expr> @0.5 | number @0.5"#).expect("a grammar");
assert_eq!(grammar.best_parse_prob(b"1 + 2 + 3"), 0.03125);
assert_eq!(grammar.total_prob(b"1 + 2 + 3"), 0.0625);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> grammar = trex.Grammar('expr := <expr> "+" <expr> @0.5 | number @0.5')
>>> grammar.best("1 + 2 + 3"), grammar.probability("1 + 2 + 3")
(0.03125, 0.0625)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $grammar = New-TrexGrammar 'expr := <expr> "+" <expr> @0.5 | number @0.5'
PS> Invoke-TrexGrammar $grammar '1 + 2 + 3' -Best
0.03125

PS> Invoke-TrexGrammar $grammar '1 + 2 + 3' -Probability
0.0625
```
{{< /tab >}}
{{< /tabs >}}

Each structure uses five alternatives: `+` two times and `number` three times. 0.5 five times is 0.03125, and there are two
structures.

## Split a text without spaces

`--segment` splits a text into words from a list, and keeps the results that fit the grammar. With `--list`, each line has
the words, the probability and the number of structures:

```console
$ cat words.txt
note
book
notebook
cover
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex grammar --grammar-text 'name := <name> ident @0.5 | ident @0.5' --segment notebookcover --dict words.txt --list
notebook cover	0.25	1
note book cover	0.125	1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let grammar = trex::Grammar::parse("name := <name> ident @0.5 | ident @0.5").expect("a grammar");
let words = ["note", "book", "notebook", "cover"].map(String::from);
let found = grammar.segment("notebookcover", &words);
assert_eq!(found[0].words, ["notebook", "cover"]);
assert_eq!((found[0].probability, found[0].parses), (0.25, 1));
assert_eq!(found[1].words, ["note", "book", "cover"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> grammar = trex.Grammar("name := <name> ident @0.5 | ident @0.5")
>>> for result in grammar.segment("notebookcover", ["note", "book", "notebook", "cover"]):
...     print(result.words, result.probability, result.parses)
['notebook', 'cover'] 0.25 1
['note', 'book', 'cover'] 0.125 1
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $words = Get-Content -Path ./words.txt
PS> Invoke-TrexGrammar 'name := <name> ident @0.5 | ident @0.5' -Segment notebookcover -Dictionary $words

Words               Probability Parses
-----               ----------- ------
{notebook, cover}          0.25      1
{note, book, cover}       0.125      1
```
{{< /tab >}}
{{< /tabs >}}

The most probable result is first. `--count` prints the number of all structures, and `--best` the highest probability. A
long text can have very many results.

Two guides use these functions: [Parse with a grammar](../../../how-to/grammars-words-and-compression/parse-with-a-grammar/)
and [Split words that run together](../../../how-to/grammars-words-and-compression/split-run-together-words/).

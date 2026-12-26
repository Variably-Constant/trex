---
title: Explanations
linkTitle: Explanations
weight: 5
---

An explanation shows why a match fits the pattern. The guide
[See why a pattern matched](../../../how-to/teach-trex-your-formats/see-why-a-pattern-matched/) shows how to use it to
correct a pattern.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{card}' --explain --text 'pay 4111 1111 1111 1111 now'
[4..23] "4111 1111 1111 1111"
  tokens: creditcard "4111 1111 1111 1111"
  guard: creditcard: 13 to 19 digits with a card network's prefix and length, passing the Luhn check
  route: a route, not the engine

$ trex scan '\N{>+1}' --explain --text 'sizes 12 15 9 4000'
[14..18] "4000"
  tokens: number "4000"
  magnitude: 3.60 "4000"
  baseline: window: mean 1.38, spread 0.55, over 4 "4000"
  route: the set engine over a whole lex
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let pattern = trex::parse(r"\{card}").expect("valid pattern");
let text = b"pay 4111 1111 1111 1111 now";
let found = trex::captures(&pattern, text, &trex::scan(&pattern, text));
let explainer = trex::explain::Explainer::new(&pattern, text, &trex::ShapeSet::new());
let why = explainer.explain(&found[0], "");
assert_eq!(why.tokens, [("creditcard".to_string(), "4111 1111 1111 1111".to_string())]);
assert!(why.guards[0].ends_with("passing the Luhn check"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> text = "pay 4111 1111 1111 1111 now"
>>> why = trex.Pattern(r"\{card}").find(text).explain(text)
>>> why["tokens"]
[('creditcard', '4111 1111 1111 1111')]
>>> why["guards"]
["creditcard: 13 to 19 digits with a card network's prefix and length, passing the Luhn check"]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $why = (Select-TrexMatch '\{card}' -InputObject 'pay 4111 1111 1111 1111 now' -Explain).Explanation
PS> $why.Tokens

Kind       Text
----       ----
creditcard 4111 1111 1111 1111

PS> $why.Guards
creditcard: 13 to 19 digits with a card network's prefix and length, passing the Luhn check
```
{{< /tab >}}
{{< /tabs >}}

| Line | Meaning |
|---|---|
| `tokens` | The kind and the text of each token in the match. |
| `guard` | The check that a value passed. The Luhn check is the check digit of a card number. |
| `magnitude`, `baseline` and others | The measured value for each condition of the pattern. [Report templates](../report-templates/#names-for-conditions) lists the names. |
| `route` | The method of the search. All methods find the same matches. |

In the second example, `\N{>+1}` finds a number that is at least ten times as large as the usual one. Both sizes are powers
of ten. The usual size is 1.38, and the size of `4000` is 3.60. The difference is more than 1, so the number matches.

- `--json` adds the explanation to each match, under the name `explain`.
- An explanation needs the whole text in memory.
- In the default command, `--explain` prints how TREX read the pattern. With `--spans`, it also explains each match.

---
title: Tokens and file types
linkTitle: Tokens and file types
weight: 7
---

## Tokens

`lexer::lex` returns the tokens of a text:

```rust
let text = b"GET /cart took 95ms";
let tokens = trex::lexer::lex(text);
let kinds: Vec<&str> = tokens.iter().filter(|t| t.is_significant()).map(|t| t.kind.name()).collect();
assert_eq!(kinds, ["word", "path", "word", "duration"]);
assert_eq!(&text[tokens[2].span()], b"/cart");
```

| Method of `Token` | Result |
|---|---|
| `kind.name()` | The kind of the token, as in [Tokens](../../pattern-syntax/tokens/). |
| `span()` | Its position. |
| `is_significant()` | `false` for spaces and line ends. |
| `mate()` | For a bracket, the number of the other bracket of the pair. |

`supertokens(text)` returns the supertokens. A supertoken is a group of tokens that TREX reads as one unit, such as a call or a list. Each one has `start`, `end`, `depth` and `role`:

```rust
let code = b"total = add(price, tax);";
let units = trex::supertokens(code);
assert_eq!(units[0].role.label(), "call");
assert_eq!(&code[units[0].start..units[0].end], b"total = add");
assert_eq!((&code[units[1].start..units[1].end], units[1].depth), (&b"price, tax"[..], 1));
```

## Read data through a lens

`lens::read` applies a [lens](../../records/lenses/) and returns the tokens of the result, for example the values of a CSV file. `engine::scan_reading` searches them:

```rust
let table = b"id,total\n1001,12.50\n1002,80.00\n";
let lens = trex::lens::parse("csv").expect("a lens");
let reading = trex::lens::read(table, &lens).expect("a table");
let large = trex::parse(r"\N{>50,<100}").expect("valid pattern");
let spans = trex::engine::scan_reading(&large, &reading).expect("a search");
assert_eq!(&reading.bytes[spans[0].range()], b"80.00");
```

## The type of a file

`detect::detect` finds the type of a text or a binary file. [Type detection](../../detection/) explains the results:

```rust
use trex::detect::{Strength, detect};

let found = detect(b"{\"id\": 1001, \"total\": 12.5}\n");
assert_eq!(found.types[0].name, "json");
assert_eq!(found.types[0].strength, Strength::Read);
```

| Field | Contents |
|---|---|
| `types` | The types of the complete input, with the strongest evidence first. |
| `types[0].fields` | Details, such as the width of a picture. |
| `types[0].inner` | The type of the data in a compressed file. |
| `regions` | The parts of the input with a type of their own. |

`found.lines()` returns the lines of `trex detect`, and `found.json()` returns the output of `trex detect --json`.

## Patterns from examples

| Function | Use |
|---|---|
| `templates::Mining::mine(text)` | The forms of the lines of a log. [Templates](../../building-patterns/templates/) has an example. |
| `infer::infer(&lines)` | A pattern for some example lines. See [From examples](../../building-patterns/from-examples/). |
| `infer::infer_against(&lines, &others)` | A pattern that does not match other lines. |
| `infer::build::build(&spec)` | A pattern for marked values. See [Marked values](../../building-patterns/marked-values/). |

## Why a pattern matched

`explain::Explainer` gives the tokens of a match and what each condition found:

```rust
let log = b"09:14:05 WARN GET /orders took 2400ms";
let slow = trex::parse(r"\L \W \R{>1s}").expect("valid pattern");
let m = trex::captures_first(&slow, log).expect("one match");
let shapes = trex::ShapeSet::new();
let why = trex::explain::Explainer::new(&slow, log, &shapes).explain(&m, "");
assert_eq!(why.tokens[0], ("path".to_string(), "/orders".to_string()));
```

For a pattern with a condition on an axis, `readings` has the value of the axis at each token. [Explanations](../../matching/explanations/) describes these values.

---
title: Grammars, encoders, indexes and filters
linkTitle: Grammars, encoders, indexes and filters
weight: 8
---

The pages of the group [Tools](../../tools/) explain what each of these is for. This page shows the Rust types.

## Grammar

A `Grammar` reads a text by rules, and returns a tree of `Node` values. [Grammars](../../tools/grammars/) has the syntax:

```rust
let rules = r#"sum := <sum> "+" <item> | <item>
item := number | "(" <sum> ")""#;
let grammar = trex::Grammar::parse(rules).expect("valid rules");
let tree = grammar.parse_input(b"1 + (2 + 3)").expect("a sum");
assert_eq!(tree.sexpr(), "(sum 1 + (item ( (sum 2 + 3) )))");
assert!(grammar.parse_input(b"1 + ").is_none());
```

| Function | Result |
|---|---|
| `Grammar::parse(rules)` | The grammar. The first rule is the start. |
| `grammar.with_start("item")` | The same grammar with another start. |
| `grammar.parse_input(text)` | The tree of the complete text, or `None`. |
| `grammar.recognizes(text)` | `true` if the grammar accepts the text. |
| `grammar.segment(text, &words)` | Every way to divide a text without spaces into words. |
| `tree.fold(token, rule)` | One value for the whole tree. `token` makes a value from a token, and `rule` from the name of a rule and the values inside it. |

## Subword encoder

`bpe::Bpe` finds the frequent character groups of a text. [Subword tokenizers](../../tools/subword-tokenizers/) has a larger example:

```rust
use trex::bpe::Bpe;

let encoder = Bpe::train(b"low lower lowest slow slower slowest", 6);
let parts = encoder.encode(b"slowest");
assert_eq!(parts.concat().trim_end_matches("</w>"), "slowest");
let same = Bpe::parse(&encoder.to_lines()).expect("saved groups");
assert_eq!(same.encode(b"slowest"), parts);
```

`to_lines` returns the text to save, and `Bpe::parse` reads it again.

## Index

An `index::Index` has a short summary of each file. `refuses` returns `true` for a file that cannot match, so a program does not need to open it:

```rust,standalone_crate
let folder = std::env::temp_dir().join("trex-wiki-index");
std::fs::create_dir_all(&folder).expect("make the folder");
let (first, second) = (folder.join("app.log"), folder.join("db.log"));
std::fs::write(&first, "09:14:02 login failed\n").expect("write app.log");
std::fs::write(&second, "09:14:03 connected\n").expect("write db.log");

let index = trex::index::Index::build(&folder, &[first.clone(), second.clone()]);
let failed = trex::parse(r#""failed""#).expect("valid pattern");
assert!(!index.refuses(&failed, &first));
assert!(index.refuses(&failed, &second));

index.save(&folder).expect("write the index");
assert_eq!(trex::index::Index::load(&folder).expect("the index").len(), 2);
```

[Indexes](../../tools/indexes/) lists the patterns for which an index can leave out a file that matches.

## Filters

A filter tests whether a text can contain a word. It is small, and it never excludes a word that is present. See
[Prefilters](../../tools/prefilters/).

```rust
use trex::prefilter::{Membership, XorFilter};

let filter = XorFilter::build(b"login failed for ann");
assert!(filter.might_contain(b"failed"));
```

`BloomFilter` and `CuckooFilter` have the same functions.

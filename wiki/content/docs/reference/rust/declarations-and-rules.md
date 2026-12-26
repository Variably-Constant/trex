---
title: Declarations and rules
linkTitle: Declarations and rules
weight: 6
---

A `ShapeSet` has the names that you declare. Each function that uses them takes the set as an argument.

```console
$ cat orders.trex
kind order = "ORD" "-" \N
let late = \{order}:id "late" \{quantity}:by
test order accepts "ORD-1001" rejects "ORD-"
$ cat orders.log
09:14:02 ORD-1001 packed
09:14:05 ORD-1002 late 45 min
```

## Use a pattern file

`declare_text` adds the lines of a [pattern file](../../pattern-files/). `parse_with_shapes`, `scan_with_shapes` and `captures_with_shapes` then accept its names:

```rust
use trex::parser::parse_with_shapes;

let library = r#"kind order = "ORD" "-" \N
let late = \{order}:id "late" \{quantity}:by
test order accepts "ORD-1001" rejects "ORD-"
"#;
let log = b"09:14:02 ORD-1001 packed
09:14:05 ORD-1002 late 45 min
";
let mut shapes = trex::ShapeSet::new();
shapes.declare_text(library).expect("valid declarations");
assert!(shapes.run_tests().is_empty());

let late = parse_with_shapes(r"\{late}", &shapes).expect("valid pattern");
let spans = trex::scan_with_shapes(&late, log, &shapes);
let matches = trex::captures_with_shapes(&late, log, &shapes, &spans);
assert_eq!(matches[0].group("id", log), Some(&b"ORD-1002"[..]));
```

| Method of `ShapeSet` | Effect |
|---|---|
| `declare_text(text)` | Adds all declarations of a text. |
| `declare_file(path)` | Adds all declarations of a file. |
| `declare_kind("order = ...")` | Adds one kind of token. |
| `declare_let("late = ...")` | Adds one sub-pattern. |
| `declare_lens("payload = ...")` | Adds one [lens](../../records/lenses/). |
| `run_tests()` | Runs the `test` lines, and returns the tests that failed. |

An error is a `ShapeError` with the declaration and a message. For a file, the message includes the number of the line.

### Change the declarations later

`Declarations` is a list from which you can also remove names. `set()` returns its `ShapeSet`:

```rust
let log = b"09:14:02 ORD-1001 packed
09:14:05 ORD-1002 late 45 min
";
let mut names = trex::Declarations::new();
names.declare(r#"kind order = "ORD" "-" \N"#, None).expect("a valid declaration");
let order = trex::parser::parse_with_shapes(r"\{order}", names.set()).expect("valid pattern");
assert_eq!(trex::scan_with_shapes(&order, log, names.set()).len(), 2);

names.remove(&["order".to_string()], &[]).expect("a declared name");
assert!(trex::parser::parse_with_shapes(r"\{order}", names.set()).is_err());
```

`include(&[path])` adds pattern files, and `atoms()` lists the declared names.

## Check files with rules

A `rule_scan::RuleScan` applies the [rules](../../pattern-files/rules/) of a set to one text at a time:

```rust
use trex::files::{LineIndex, ReadAs, written};

let mut shapes = trex::ShapeSet::new();
shapes
    .declare_text("rule debug_on warning \"debug is on\" = \"debug\" \"=\" \"true\"\nfix debug_on = debug=false\n")
    .expect("a valid rule");
let rules = trex::rule_scan::RuleScan::new(shapes).expect("valid rules");

let config = b"port=8080\ndebug=true\n";
let index = LineIndex::new(config);
let findings = rules.findings(Some("app.ini"), config, &index, None).expect("findings");
assert_eq!(findings[0].message, "debug is on");
assert_eq!(rules.rules()[findings[0].rule].name, "debug_on");
assert_eq!(index.line_col(config, findings[0].start), (2, 1));

let (edits, _) = rules.fix_edits("app.ini", config, &index).expect("fixes");
assert_eq!(written(config, &edits, ReadAs::Bytes), b"port=8080\ndebug=false\n");
```

`fix_edits` also returns the fixes that it left out because they overlap an earlier one. `sarif` writes the findings as a SARIF document, and `github_line` writes one finding for GitHub Actions.

---
title: Changes and masks
linkTitle: Changes and masks
weight: 3
---

The examples on this page change this text:

```console
$ cat app.log
09:14:02 user ann@example.com from 10.0.4.17 took 1500ms
09:14:05 user ben@example.com from 10.0.4.18 took 95ms
```

## Replace matches

A `Template` is the new text for each match. It can use the saved names of the pattern, as described in [Templates](../../rewriting/templates/):

```rust
let log = b"09:14:02 user ann@example.com from 10.0.4.17 took 1500ms
09:14:05 user ben@example.com from 10.0.4.18 took 95ms
";
let pattern = trex::parse(r#""user" \{email}:user "from" \I:ip"#).expect("valid pattern");
let names = pattern.capture_names();
let template = trex::Template::parse("${ip} ${user:user}", &names).expect("valid template");
let changed = trex::rewrite(&pattern, &template, log);
assert_eq!(changed, b"09:14:02 10.0.4.17 ann took 1500ms\n09:14:05 10.0.4.18 ben took 95ms\n");
```

| Function | Effect |
|---|---|
| `rewrite(&pattern, &template, text)` | Replaces every match. |
| `rewrite_n(&pattern, &template, text, 2)` | Replaces the first two matches. |
| `rewrite_first(&pattern, &template, text)` | Replaces the first match. |
| `rewrite_with(&pattern, text, function)` | Replaces every match with the result of a function. |
| `rewrite_n_with(&pattern, text, 2, function)` | Does the same for the first two matches. |

All of them return the complete new text as `Vec<u8>`.

## Compute the new text

The function gets a `Matched`. It has the text of the match, its saved names, and its [values](../values-and-settings/):

```rust
let log = b"09:14:02 user ann@example.com from 10.0.4.17 took 1500ms
09:14:05 user ben@example.com from 10.0.4.18 took 95ms
";
let duration = trex::parse(r"\R").expect("valid pattern");
let changed = trex::rewrite_with(&duration, log, |m| {
    let milliseconds: f64 = m.text().trim_end_matches("ms").parse().expect("a number");
    format!("{:.2}s", milliseconds / 1000.0)
});
let text = String::from_utf8(changed).expect("UTF-8");
assert!(text.contains("took 1.50s") && text.contains("took 0.10s"));
```

| Method of `Matched` | Result |
|---|---|
| `text()`, `as_bytes()` | The text of the match. |
| `group("user")` | The text of a saved name. |
| `get("user:domain")` | A reference, as in a template. |
| `value("took")` | The typed value of a saved name. |
| `start()`, `end()` | The position of the match. |

## Mask private data

`redactions` returns the changes that hide the matches. `Keep` is the part that stays readable, and `Mask` is the replacement text. [Masking](../../redaction/) describes both:

```rust
use trex::rewrite::{Keep, Mask, redactions};

let log = b"09:14:02 user ann@example.com from 10.0.4.17 took 1500ms
09:14:05 user ben@example.com from 10.0.4.18 took 95ms
";
let address = trex::parse(r"\I:ip").expect("valid pattern");
let matches: Vec<_> = trex::captures_iter(&address, log).collect();
let keep = Keep::parse_list("ip:octet1-2", &address.capture_names()).expect("valid parts");
let mut mask = Mask::parse("*").expect("a valid mask");
let edits = redactions(log, &matches, &keep, &mut mask);
let masked = trex::files::written(log, &edits, trex::files::ReadAs::Bytes);
let text = String::from_utf8(masked).expect("UTF-8");
assert!(text.contains("user ann@example.com from 10.0***** took"));
```

The mask `*` writes one asterisk for each hidden character.

Use one `Mask` for all your files. With `pseudonym`, each value then has the same replacement in every file.

## Changes as a list

`rewrite::edits` returns each change as a `files::Edit` with `start`, `end` and `replacement`. `unified_diff` shows them, and `files::written` applies them:

```rust
let log = b"09:14:02 user ann@example.com from 10.0.4.17 took 1500ms
09:14:05 user ben@example.com from 10.0.4.18 took 95ms
";
let name = trex::parse(r#""ben@example.com""#).expect("valid pattern");
let template = trex::Template::parse("dan@example.com", &[]).expect("valid template");
let edits = trex::rewrite::edits(&name, &template, log);
assert_eq!(edits.len(), 1);
let diff = trex::files::unified_diff("app.log", log, &edits, 0);
assert!(diff.contains("+09:14:05 user dan@example.com from"));
```

`review::review` shows each change to your function, which returns an `Answer`: `Accept`, `Skip`, `Replace(text)`, `AcceptTemplate`, `SkipTemplate`, `AcceptAll` or `Quit`. [Reviewing changes](../../rewriting/review/) describes them.

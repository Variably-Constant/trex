---
title: Search a text
linkTitle: Search a text
weight: 1
---

The examples on this page search this text:

```console
$ cat app.log
09:14:02 INFO GET /orders took 120ms
09:14:05 WARN GET /orders took 2400ms
09:14:09 INFO GET /cart took 95ms
```

## Compile a pattern

`trex::parse` reads a TREX pattern:

```rust
let log = b"09:14:02 INFO GET /orders took 120ms
09:14:05 WARN GET /orders took 2400ms
09:14:09 INFO GET /cart took 95ms
";
let duration = trex::parse(r"\R").expect("valid pattern");
assert_eq!(trex::scan(&duration, log).len(), 3);

let error = trex::parse(r"\R{>1s").unwrap_err();
assert_eq!((error.pos, error.msg.as_str()), (6, "expected '}' to close the condition"));
```

The error has the position in the pattern, in bytes, and a message.

| Function | Use |
|---|---|
| `parse(source)` | A TREX pattern. |
| `parse_bytes(source)` | A [regular expression](../../pattern-syntax/regular-expressions/) for bytes. |
| `pattern_reading::read(source, None)` | A pattern of either kind. It finds out which one it is, as the [default command](../../cli/the-default-command/) does. |
| `parser::parse_with_shapes(source, &shapes)` | A pattern with names from a [pattern file](../declarations-and-rules/). |
| `parse_with_inputs(source, &shapes, &inputs)` | A pattern that also reads [other texts](../../pattern-syntax/events-in-another-file/), such as `@db.log`. |

`PatternBuilder` sets options before it compiles:

```rust
let warn = trex::PatternBuilder::new(r#""warn""#).case_insensitive(true).build().expect("valid pattern");
assert!(trex::is_match(&warn, b"09:14:05 WARN GET /orders took 2400ms"));
```

## Search

| Function | Result |
|---|---|
| `is_match(&pattern, text)` | `true` if the pattern matches somewhere. |
| `find(&pattern, text)` | The position of the first match as a `Span`, or `None`. |
| `scan(&pattern, text)` | A `Vec` with the position of every match. |
| `find_iter(&pattern, text)` | An iterator over the same positions, which searches step by step. |
| `find_at(&pattern, text, 40)` | The first match at or after this byte. |
| `captures_first(&pattern, text)` | The first match with its saved names, as a `Match`. |
| `captures(&pattern, text, &spans)` | A `Match` for each position from `scan`. |
| `captures_iter(&pattern, text)` | An iterator over the matches with their saved names. |
| `split(&pattern, text)`, `splitn(&pattern, text, 3)` | The text between the matches. |

```rust
let log = b"09:14:02 INFO GET /orders took 120ms
09:14:05 WARN GET /orders took 2400ms
09:14:09 INFO GET /cart took 95ms
";
let slow = trex::parse(r"\R{>1s}").expect("valid pattern");
let span = trex::find(&slow, log).expect("one match");
assert_eq!(&log[span.range()], b"2400ms");
let comma = trex::parse(r#"",""#).expect("valid pattern");
assert_eq!(trex::split(&comma, b"ann,ben,cat").count(), 3);
```

A `Span` has `start()`, `end()`, `len()` and `range()`.

`escape("GET /orders")` returns a pattern that matches this text literally.

## Read a match

```rust
let log = b"09:14:02 INFO GET /orders took 120ms
09:14:05 WARN GET /orders took 2400ms
09:14:09 INFO GET /cart took 95ms
";
let request = trex::parse(r"\W:level \W \L:page \W \R:took").expect("valid pattern");
let m = trex::captures_first(&request, log).expect("one match");
assert_eq!(m.span().range(), 9..36);
assert_eq!(m.group("page", log), Some(&b"/orders"[..]));
let (whole, [level, page, took]) = m.extract(log);
assert_eq!((whole.len(), level, page, took), (27, &b"INFO"[..], &b"/orders"[..], &b"120ms"[..]));
```

| Method | Result |
|---|---|
| `span()` | The position of the whole match. |
| `group("page", text)` | The text of a saved name. It is empty if this part of the pattern had no match. |
| `group_span("page")` | Its position. |
| `capture_named("page")` | Its position, or `None` if this part of the pattern had no match. |
| `extract(text)` | The whole match, and all saved names in the order of the pattern. |
| `names()` | The saved names in alphabetical order. |
| `list("port")` | Every position of a name in a repetition, for a match from `captures_with_lists`. |

`pattern.capture_names()` returns the names of a pattern without a search.

### The longest end

A match ends at the place that the pattern prefers. For a repetition such as `\N+?`, this is the first possible place.
`engine::longest_end` returns the last possible place:

```rust
let text = b"port 80 443 8080 open";
let ports = trex::parse(r#""port" \N+?"#).expect("valid pattern");
let m = trex::captures_first(&ports, text).expect("one match");
assert_eq!(&text[m.span().range()], b"port 80");
assert_eq!(trex::engine::longest_end(&ports, text, &m), 16);
```

## Search without new memory

`CaptureSlots` is a buffer for the saved names that you can use again for each text:

```rust
let request = trex::parse(r"\L:page \W \R:took").expect("valid pattern");
let mut slots = trex::CaptureSlots::of(&request);
for line in [&b"GET /orders took 120ms"[..], b"GET /cart took 95ms"] {
    trex::captures_read(&request, line, &mut slots).expect("a match");
    let page = slots.by_name("page").expect("a page");
    assert!(line[page.range()].starts_with(b"/"));
}
```

## Statistics

`stats::ScanStats` has what [`--stats`](../../cli/scan/) prints, such as the number of files, bytes and tokens.

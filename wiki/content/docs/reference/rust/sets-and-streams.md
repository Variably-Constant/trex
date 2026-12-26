---
title: Pattern sets and streams
linkTitle: Pattern sets and streams
weight: 4
---

## Search for many patterns

A `PatternSet` searches for all its patterns in one pass:

```console
$ cat app.log
09:14:02 login ann from 10.0.4.17
09:14:05 payment failed after 2400ms
09:14:09 login ben from 10.0.4.18
```

```rust
let log = b"09:14:02 login ann from 10.0.4.17
09:14:05 payment failed after 2400ms
09:14:09 login ben from 10.0.4.18
";
let rules = r#"let login = "login" \W:user "from" \I
let slow = \R{>1s}:took
"#;
let mut shapes = trex::ShapeSet::new();
let set = trex::PatternSet::from_text(rules, &mut shapes).expect("valid patterns");

let found: Vec<(String, usize)> = set.scan(log).iter().map(|(i, span)| (set.name(*i), span.start())).collect();
assert_eq!(found, [("login".to_string(), 9), ("slow".to_string(), 64), ("login".to_string(), 80)]);
assert_eq!(set.matches(log), [0, 1]);
```

| Function | Result |
|---|---|
| `PatternSet::new(patterns)` | A set without names. |
| `PatternSet::named(patterns, names)` | A set with your names. |
| `PatternSet::from_text(text, &mut shapes)` | The set of a [pattern file](../../matching/pattern-sets/). |
| `set.scan(text)` | Every match, as the number of its pattern and its position. |
| `set.scan_matches(text, false)` | The same matches with their saved names. |
| `set.matches(text)` | The numbers of the patterns that match somewhere. |
| `set.is_match(text)` | `true` if at least one pattern matches. |
| `set.matches_with_spans(text)` | The first match of each pattern. |
| `set.name(0)` | The name of a pattern. |

## Search data in pieces

A `StreamScanner` finds the same matches as `scan`, also when a match is divided between two pieces. Each position counts from the start of the stream:

```rust
let timeout = trex::parse(r#""timeout" "after" \R:limit"#).expect("valid pattern");
let mut scanner = trex::StreamScanner::new(timeout);
scanner.push(b"09:14:02 ok\n09:14:05 time");
assert!(scanner.drain_committed().is_empty());
scanner.push(b"out after 30s\n09:14:09 ok\n");
let spans = scanner.drain_committed();
assert_eq!(spans[0].range(), 21..38);
assert!(scanner.finish().is_empty());
```

| Type or function | Use |
|---|---|
| `StreamScanner::new(pattern)` | Positions of the matches. |
| `StreamScanner::over_set(set)` | The same for a pattern set. `drain_committed_with_members` returns the number of the pattern too. |
| `HeldStream::new(scanner, 0, Some(0))` | Matches together with their text. `held()` is the part of the stream in memory, and `lines_before()` is the number of the lines before it. |
| `EditStream::new(scanner, 0, 0)` | Changes a stream. `push` returns the new text that is complete. |
| `scan_chunked(&pattern, pieces)` | All matches of an iterator of pieces. |

`commits_early()` is `false` for a pattern that needs the complete text, such as one with `@shape:rare`. The scanner then returns every match at the end, and it keeps the complete text in memory.

[Streams](../../tools/streams/) explains when a match is final.

## Follow a file

`follow::Follower` waits for new text in one file or several:

```rust,standalone_crate
use std::io::Write;

let path = std::env::temp_dir().join("trex-wiki-follow.log");
std::fs::write(&path, "09:14:02 ok\n").expect("write the file");

let mut follower = trex::follow::Follower::new(&[(path.clone(), 12)]).expect("follow the file");
let mut file = std::fs::OpenOptions::new().append(true).open(&path).expect("open the file");
file.write_all(b"09:14:05 failed\n").expect("add a line");
file.flush().expect("write the line");

let (_, event) = follower.wait().expect("new text");
if let trex::follow::Followed::Appended { bytes, at } = event {
    assert_eq!((bytes.as_slice(), at), (&b"09:14:05 failed\n"[..], 12));
}
```

Each file has the position from which to follow it. `wait` returns the number of the file and one event. `poll` returns at once, with `None` if there is no event.

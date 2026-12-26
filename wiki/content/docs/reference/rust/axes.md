---
title: Axes
linkTitle: Axes
weight: 10
---

An [axis](../../axes/) measures one property of a text at every place, such as how deep it is inside brackets. A pattern uses an axis in a condition, such as `@nested>2`. A program can also read the measurement itself:

```rust
let settings = br#"{"port": 8080, "tls": {"cert": "web.pem", "versions": ["1.2", "1.3"]}}"#;
let field = trex::stress::analyze_bytes(settings);
assert_eq!(field.max_depth, 3);

let retries = trex::echo::analyze_bytes(b"retry db1, retry db1, retry db2");
assert_eq!(retries.novelty(), 0.5);
```

Each axis has a function. `text` is a `&[u8]`, and `tokens` is the result of `lexer::lex(text)`:

| Axis | Function |
|---|---|
| [Clock](../../axes/clock/) | `event_time::EventTimes::read(text, clock)` |
| [Context](../../axes/context/) | `context::analyze(text)` |
| [Echo](../../axes/echo/) | `echo::analyze_bytes(text)` |
| [Flow](../../axes/flow/) | `flow::analyze_bytes(text, signal)` |
| [Gravity](../../axes/gravity/) | `gravity::Readings::read(grain, text, &tokens)` |
| [Magnitude](../../axes/magnitude/) | `magnitude::analyze_bytes(text)` |
| [Memory](../../axes/memory/) | `dependence::read(text, &tokens)` |
| [Observation](../../axes/observation/) | `observation::analyze(text)` |
| [Orbit](../../axes/orbit/) | `orbit::collapse(text, group)` |
| [Redundancy](../../axes/redundancy/) | `redundancy::copies(text)` |
| [Relation](../../axes/relation/) | `relation::analyze_bytes(text)` |
| [Seam](../../axes/seam/) | `seam::analyze(text)` |
| [Shape](../../axes/shape/) | `shape::analyze_bytes(text)` |
| [Siblings](../../axes/siblings/) | `siblings::read(&[first, second], grain)` |
| [Spectral](../../axes/spectral/) | `spectral::analyze(text)` |
| [Stress](../../axes/stress/) | `stress::analyze_bytes(text)` |
| [Units](../../axes/units/) | `supertoken::unit_relations(&units, &tokens, text, None, key, None)` |

- The page of each axis explains the measurement and shows an example.
- Many modules also have `analyze_with`, which takes your own settings, such as a `stress::StressConfig`.
- To read several axes of one text, use the [`Input`](../input/#the-axes-of-an-input) of the text. Each axis is then calculated once.

---
title: Events in another file
linkTitle: Events in another file
weight: 11
---

A condition with a time relation compares the time of a line with events in a second file. This pattern finds the failed
orders with a deadlock in the database at most two seconds before or after them:

```console
$ cat app.log
2026-03-02T08:00:05Z order 42 failed
2026-03-02T08:01:12Z order 44 failed
2026-03-02T08:02:17Z order 45 failed
$ cat db.log
2026-03-02T08:00:04Z deadlock on orders
2026-03-02T08:01:40Z cleanup finished
2026-03-02T08:02:16Z deadlock on stock
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '~within{2s}(@db.log: "deadlock") "order" \N' app.log
2026-03-02T08:00:05Z order 42 failed
2026-03-02T08:02:17Z order 45 failed
$ trex '!~within{2s}(@db.log: "deadlock") "order" \N' app.log
2026-03-02T08:01:12Z order 44 failed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02T08:00:05Z order 42 failed
2026-03-02T08:01:12Z order 44 failed
2026-03-02T08:02:17Z order 45 failed
";
let db = "2026-03-02T08:00:04Z deadlock on orders
2026-03-02T08:01:40Z cleanup finished
2026-03-02T08:02:16Z deadlock on stock
";
let parse = |pattern: &str| trex::parser::parse_with_inputs(pattern, &trex::ShapeSet::new(), &[("db.log", db.as_bytes())]);
let lines = |pattern: &str| -> Vec<usize> {
    let pattern = parse(pattern).expect("valid pattern");
    (1..).zip(log.lines()).filter(|(_, line)| trex::is_match(&pattern, line.as_bytes())).map(|(n, _)| n).collect()
};
assert_eq!(lines(r#"~within{2s}(@db.log: "deadlock") "order" \N"#), [1, 3]);
assert_eq!(lines(r#"!~within{2s}(@db.log: "deadlock") "order" \N"#), [2]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for line in trex.Pattern(r'~within{2s}(@db.log: "deadlock") "order" \N').grep(path="app.log"):
...     print(line.text)
2026-03-02T08:00:05Z order 42 failed
2026-03-02T08:02:17Z order 45 failed
>>> for line in trex.Pattern(r'!~within{2s}(@db.log: "deadlock") "order" \N').grep(path="app.log"):
...     print(line.text)
2026-03-02T08:01:12Z order 44 failed
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./app.log | Where-Object { Test-TrexMatch '~within{2s}(@db.log: "deadlock") "order" \N' $_ }
2026-03-02T08:00:05Z order 42 failed
2026-03-02T08:02:17Z order 45 failed

PS> Get-Content -Path ./app.log | Where-Object { Test-TrexMatch '!~within{2s}(@db.log: "deadlock") "order" \N' $_ }
2026-03-02T08:01:12Z order 44 failed
```
{{< /tab >}}
{{< /tabs >}}

| Part | Meaning |
|---|---|
| `~within{2s}` | The relation, with the largest distance. |
| `@db.log` | The second file. |
| `"deadlock"` | The pattern for the events in the second file. |
| `!` | The opposite: no such event. |

[Match events across logs](../../../how-to/work-with-logs/match-events-across-logs/) is a guide with more examples.

## Relations

| Relation | The line here is |
|---|---|
| `within{2s}` | At most two seconds before or after the event. |
| `before`, `after` | Before or after the event. |
| `before{2s}`, `after{2s}` | Before or after the event, by at most two seconds. |

A distance is a whole number with `ns`, `us`, `ms`, `s`, `min` or `h`. `{<2s}` is less than two seconds.

A line of a log is one moment. Captions and sounds have a start and an end, so more relations are possible:

| Relation | The part here |
|---|---|
| `during` | Starts after the event starts, and ends before it ends. |
| `contains` | Starts before the event starts, and ends after it ends. |
| `overlaps`, `overlappedby` | Starts first and ends inside the event, or starts inside it and ends after it. |
| `meets`, `metby` | Ends when the event starts, or starts when it ends. |
| `starts`, `startedby` | Starts with the event and ends first, or ends after it. |
| `finishes`, `finishedby` | Ends with the event and starts after it, or starts before it. |
| `equals` | Has the same start and the same end. |

## Files

| Kind of file | One event | Time |
|---|---|---|
| A log | A line with a time, and the lines without a time after it. | The time in the line. |
| Captions, `.vtt` or `.srt` | A caption with its time line. | From its start to its end. |
| A sound, `.wav`, only as the second file | A part of the sound that matches. | From its start to its end. |

| Name of the second file | Meaning |
|---|---|
| `@db.log`, `@"old logs/db.log"` | A path, in quotes if it has a space, a colon or a bracket. |
| `@db.log{zone=+02:00}` | Times without a zone are in this zone. |
| `@db.log{offset=-30s}` | All times are 30 seconds earlier. |
| `@talk.vtt{offset=2026-09-15T08:00:00Z}` | The captions start at this moment. |

The path is relative to the current folder, or to the folder of the [pattern file](../../pattern-files/) that contains the
pattern. TREX reads the second file one time, at the start of the search.

A log has dates and a sound has none, so a condition between the two needs `offset`. Without it, TREX prints a message and
the condition is never true.

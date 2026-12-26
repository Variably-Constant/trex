---
title: Record queries
linkTitle: Record queries
weight: 5
---

A record query prints the records that have several patterns, or that do not have one. A
[record](../record-units/) is a line, a paragraph, a log entry or another unit.

```console
$ cat services.ini
[web]
host = 10.0.0.5
port = 8080

[db]
host = 10.0.0.9
admin = anna@example.com

[mail]
admin = bob@example.com
```

The first query finds the services with an address and an email address. The second one finds the services with an
address and without an email address:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --all -e '\I' -e '\E' --record paragraph services.ini
[db]
host = 10.0.0.9
admin = anna@example.com
$ trex scan --all -e '\I' --not '\E' --record paragraph services.ini
[web]
host = 10.0.0.5
port = 8080
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::{Quantifier, Query, RecordUnit};

let text = b"[web]\nhost = 10.0.0.5\nport = 8080\n\n[db]\nhost = 10.0.0.9\nadmin = anna@example.com\n\n[mail]\nadmin = bob@example.com\n";
let find = |with: &[&str], without: &[&str]| -> Vec<(usize, usize)> {
    let compiled = |patterns: &[&str]| patterns.iter().map(|p| trex::parse(p).expect("valid pattern")).collect();
    let query = Query {
        quantifier: Quantifier::All,
        positives: compiled(with),
        set: None,
        negatives: compiled(without),
        unit: RecordUnit::Paragraph,
    };
    let hits = query.hits(text, &trex::ShapeSet::new(), false).expect("records");
    hits.iter().map(|hit| (hit.start, hit.end)).collect()
};
assert_eq!(find(&[r"\I", r"\E"], &[]), [(35, 80)]);
assert_eq!(find(&[r"\I"], &[r"\E"]), [(0, 33)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for r in trex.query([r"\I", r"\E"], path="services.ini", require="all", record="paragraph"):
...     print(r.text)
[db]
host = 10.0.0.9
admin = anna@example.com
>>> for r in trex.query(r"\I", path="services.ini", exclude=r"\E", record="paragraph"):
...     print(r.text)
[web]
host = 10.0.0.5
port = 8080
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Find-TrexRecord '\I', '\E' -Path ./services.ini -Record paragraph -All).Text
[db]
host = 10.0.0.9
admin = anna@example.com

PS> (Find-TrexRecord '\I' -Path ./services.ini -Record paragraph -Not '\E').Text
[web]
host = 10.0.0.5
port = 8080
```
{{< /tab >}}
{{< /tabs >}}

## Which records are printed

| The record has | Command line | Python | PowerShell |
|---|---|---|---|
| At least one of the patterns. This is the default. | `--any` | `require="any"` | `-Any` |
| All patterns. | `--all` | `require="all"` | `-All` |
| None of the patterns. | `--none` | `require="none"` | `-None` |
| At least N of the patterns. | `--at-least N` | `at_least=N` | `-AtLeast N` |
| Not this pattern, in addition to the conditions above. | `--not P` | `exclude=P` | `-Not P` |

On the command line, `-e` comes before each pattern. In Rust, `Quantifier` has the values `Any`, `All`, `None` and
`AtLeast(N)`.

- A pattern is in a record if a match has at least one character in the record.
- `^` and `$` are the start of a line and its last token, also in a record with several lines.
- `--not` needs at least one other pattern. To find records without a pattern, use `--none`.

## Output

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --any -e '\I' -e '\E' --record paragraph --count services.ini
3
$ trex scan --all -e '\I' -e '\E' --record paragraph --json services.ini
[{"line":5,"start":35,"end":80,"text":"[db]\nhost = 10.0.0.9\nadmin = anna@example.com","patterns":[0,1]}]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::{Quantifier, Query, RecordUnit};

let text = b"[web]\nhost = 10.0.0.5\nport = 8080\n\n[db]\nhost = 10.0.0.9\nadmin = anna@example.com\n\n[mail]\nadmin = bob@example.com\n";
let query = Query {
    quantifier: Quantifier::Any,
    positives: vec![trex::parse(r"\I").expect("valid"), trex::parse(r"\E").expect("valid")],
    set: None,
    negatives: Vec::new(),
    unit: RecordUnit::Paragraph,
};
let hits = query.hits(text, &trex::ShapeSet::new(), false).expect("records");
let found: Vec<(usize, usize, &[usize])> = hits.iter().map(|hit| (hit.start, hit.end, &hit.present[..])).collect();
assert_eq!(found, [(0, 33, &[0][..]), (35, 80, &[0, 1]), (82, 112, &[1])]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> found = trex.query([r"\I", r"\E"], path="services.ini", record="paragraph")
>>> len(found)
3
>>> [(r.line, r.start, r.end, r.patterns) for r in found]
[(1, 0, 33, ['\\I']), (5, 35, 80, ['\\I', '\\E']), (9, 82, 112, ['\\E'])]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Find-TrexRecord '\I', '\E' -Path ./services.ini -Record paragraph | Select-Object LineNumber, Start, Length, Patterns

LineNumber Start Length Patterns
---------- ----- ------ --------
         1     0     33 {\I}
         5    35     45 {\I, \E}
         9    82     30 {\E}
```
{{< /tab >}}
{{< /tabs >}}

| Option of `trex scan` | Effect |
|---|---|
| `--count` | Prints the number of records. |
| `--json` | Prints an object for each record: its first line, its place, its text, and the numbers of the patterns in it. |
| `-l`, `-L` | Prints the names of the files with a record, or without one. |
| `-m N` | Prints only the first N records. |

- `--` separates two records that do not follow each other.
- With several files, each line starts with the name of the file and the number of the line.
- With a [pattern set](../../matching/pattern-sets/), the output has the names of the patterns in place of their numbers.
- A record query does not accept `--format`, `--explain`, `-A`, `-B`, `-C`, `-v`, `-x`, `--passthru` or `--single-match`.

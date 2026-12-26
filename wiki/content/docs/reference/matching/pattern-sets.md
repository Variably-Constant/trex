---
title: Pattern sets
linkTitle: Pattern sets
weight: 6
---

A pattern set is a list of patterns that TREX searches for at the same time. Each match has the name of its pattern. The
guide [Search for many patterns](../../../how-to/search-files/search-for-many-patterns/) shows a complete example.

```console
$ cat rules.trex
# what a line can have
let host = \I:addr
let mail = \E:e
\N{>=100}
$ cat notes.txt
from 10.0.0.1 at 500 to bob@x.com
x = 7 and 10.0.0.2
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --patterns rules.trex notes.txt
[5..13] "10.0.0.1"  captures: addr="10.0.0.1"  pattern: host
[17..20] "500"  pattern: 4
[24..33] "bob@x.com"  captures: e="bob@x.com"  pattern: mail
[44..52] "10.0.0.2"  captures: addr="10.0.0.2"  pattern: host

$ trex scan --patterns rules.trex notes.txt --format '${pattern}: ${0}'
host: 10.0.0.1
4: 500
mail: bob@x.com
host: 10.0.0.2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let rules = r"let host = \I:addr
let mail = \E:e
\N{>=100}
";
let notes = b"from 10.0.0.1 at 500 to bob@x.com\nx = 7 and 10.0.0.2\n";
let mut shapes = trex::ShapeSet::new();
let set = trex::PatternSet::from_text(rules, &mut shapes).expect("a valid pattern file");
let names: Vec<String> = set.scan(notes).iter().map(|(member, _)| set.name(*member)).collect();
assert_eq!(names, ["host", "3", "mail", "host"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> rules = trex.PatternSet.from_file("rules.trex")
>>> for index, m in rules.scan(open("notes.txt").read()):
...     print(rules.names[index], m.text)
host 10.0.0.1
4 500
mail bob@x.com
host 10.0.0.2
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch -PatternFile ./rules.trex -Path ./notes.txt | Select-Object Pattern, Text

Pattern Text
------- ----
host    10.0.0.1
4       500
mail    bob@x.com
host    10.0.0.2
```
{{< /tab >}}
{{< /tabs >}}

## The file

| Line | Meaning |
|---|---|
| `let NAME = PATTERN` | A pattern with a name. |
| `PATTERN` | A pattern without a name. Its name is the number of its line. |
| `kind NAME = PATTERN`, `` shape NAME = `REGEX` `` | A [declaration](../../pattern-files/) that all patterns in the file can use. |
| `# TEXT` | A comment. |

## Options

| Command line | PowerShell | Effect |
|---|---|---|
| `--patterns FILE` | `-PatternFile FILE` | Reads the patterns from a file. |
| `--single-match` | `-SingleMatch` | Prints only the first match of each pattern in a file. |

- In Python and Rust, `PatternSet([...])` makes a set from a list. The names are the numbers of the patterns.
- In PowerShell, `Select-TrexMatch '\E', '\I'` makes a set. The names are the patterns.
- In a template, a saved name of another pattern in the set is an empty text.
- A set always uses the processor, and not the graphics card.

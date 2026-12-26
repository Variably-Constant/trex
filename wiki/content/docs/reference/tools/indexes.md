---
title: Indexes
linkTitle: Indexes
weight: 1
---

An index has a short summary of each file in a folder. `trex scan` compares the pattern with the summaries, and opens only
the files that can match:

```console
$ cat week/monday.log
2026-03-02T09:14:02Z INFO login user=ann from 10.0.0.7
2026-03-02T09:20:41Z INFO request took 120ms
$ cat week/tuesday.log
2026-03-03T10:02:11Z INFO request took 95ms
2026-03-03T10:02:19Z ERROR payment refused for ann@y.org
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex index week/
week/: 2 files indexed
$ trex scan '\E' week/
week/tuesday.log:2:48: "ann@y.org"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
use trex::index::Index;

let folder = std::env::temp_dir().join(format!("trex-week-{}", std::process::id()));
std::fs::create_dir_all(&folder).expect("the folder is made");
let paths = [folder.join("monday.log"), folder.join("tuesday.log")];
std::fs::write(&paths[0], "2026-03-02T09:14:02Z INFO login user=ann from 10.0.0.7\n").expect("the file is written");
std::fs::write(&paths[1], "2026-03-03T10:02:19Z ERROR payment refused for ann@y.org\n").expect("the file is written");
Index::build(&folder, &paths).save(&folder).expect("the index is written");

let index = Index::load(&folder).expect("the index is read");
let address = trex::parse(r"\E").expect("valid pattern");
assert!(index.refuses(&address, &paths[0]));
assert!(!index.refuses(&address, &paths[1]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> index = trex.Index.build("week/")
>>> index.candidates(r"\E")
['week/tuesday.log']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (New-TrexIndex ./week).Files
2

PS> Select-TrexMatch '\E' -Path ./week -Raw
ann@y.org
```
{{< /tab >}}
{{< /tabs >}}

The search opens only `tuesday.log`, because the summary of `monday.log` has no email address.

## What the index has

The index is the file `.trex-index` in the folder. It needs about 320 bytes for each file:

| Part of a summary | Helps with |
|---|---|
| The kinds of tokens in the file | `\E`, `\I` and the other names. |
| A filter of its words | `"payment"` |
| Its smallest and its largest number | `\N{>1000}` |
| Its first and its last time | `\T{>2026-03-05}` |
| Its size, and the time of its last change | Opening a file that changed after the index was written. |

## When TREX opens a file

TREX opens every file that can match, and also these:

| Case | Which files |
|---|---|
| A file is new or changed since the index was written | This file. |
| The command names a file and not its folder | This file. |
| The pattern is a choice, such as `\E \| \I` | All files. |
| The pattern also fits files without the token, such as `\N*` | All files. |
| The command has `-v`, `-L`, `--passthru` or `--no-index` | All files. |

The default command and `trex grep` do not read an index.

## Patterns that need `--no-index`

For two kinds of pattern, the search leaves out files that have a match. Search with `--no-index` for them:

| Pattern | Example |
|---|---|
| A limit on a duration, a quantity, a percentage or an amount of money | `\R{>1s}` |
| Quoted text that is not a word, such as an address, a path, a number or a time | `"10.0.0.5"` |

## Read and write an index

| Task | Command line | Rust | Python | PowerShell |
|---|---|---|---|---|
| Write it | `trex index week/` | `Index::build(&folder, &paths)` and `save` | `trex.Index.build("week/")` | `New-TrexIndex ./week` |
| Read it | `trex index week/ --list` | `Index::load(&folder)` | `trex.Index.load("week/")` | |
| List the files that can match | | `index.refuses(&pattern, &path)` for each file | `index.candidates(pattern)` | |
| Write it during a search | `trex scan PATTERN week/ --index` | | | |

`trex scan` and `Select-TrexMatch` read an index by themselves. The guide
[Speed up repeated searches](../../../how-to/search-files/speed-up-repeated-searches/) shows when an index makes a search
faster.

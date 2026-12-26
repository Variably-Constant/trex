---
title: Speed up repeated searches
linkTitle: Speed up repeated searches
weight: 7
aliases:
  - /docs/how-to/index-a-tree/
  - /docs/how-to/pre-check-a-corpus-for-a-literal/
---

When you search the same files many times, much of the work is the same each time. This guide shows
how to do that work only once.

| What you search | What to use |
|---|---|
| A folder, with the default command | The command alone. It is fast without any preparation. |
| A folder of large files, with `trex scan` | An index. |
| One text, with several patterns, in a program | An input, which keeps the work of the first search. |
| One text, for hundreds of words, in a program | A word filter. |

## The logs

A web shop writes one log a day. Each log here has two lines. A real one has many thousands:

```console
$ cat week/monday.log
2026-03-02T09:14:02Z INFO login user=ann from 10.0.0.7
2026-03-02T09:20:41Z INFO request took 120ms
$ cat week/tuesday.log
2026-03-03T10:02:11Z INFO request took 95ms
2026-03-03T10:02:19Z ERROR payment refused for ann@y.org
$ cat week/wednesday.log
2026-03-04T08:55:30Z INFO request took 88ms
2026-03-04T08:59:07Z INFO queue has 0 jobs
$ cat week/thursday.log
2026-03-05T11:40:12Z WARN request took 2400ms
2026-03-05T11:41:03Z INFO queue has 5120 jobs
```

Only Tuesday's log has an email address.

## Without an index, every file is opened

`trex scan` divides each file into tokens before it compares them with the pattern. `--stats` prints
how much work a search did:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\E' week/ --stats
week/tuesday.log:2:48: "ann@y.org"

1 matches
1 matched lines
1 files contained matches
4 files searched
... the sizes and times ...
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
use trex::files::{WalkOptions, collect, read_source};

let week = std::env::temp_dir().join(format!("trex-week-{}", std::process::id()));
std::fs::create_dir_all(&week).expect("the folder is made");
for (name, text) in [
    ("monday.log", "2026-03-02T09:14:02Z INFO login user=ann from 10.0.0.7\n"),
    ("tuesday.log", "2026-03-03T10:02:19Z ERROR payment refused for ann@y.org\n"),
    ("wednesday.log", "2026-03-04T08:59:07Z INFO queue has 0 jobs\n"),
    ("thursday.log", "2026-03-05T11:41:03Z INFO queue has 5120 jobs\n"),
] {
    std::fs::write(week.join(name), text).expect("the file is written");
}

let address = trex::parse(r"\E").expect("valid pattern");
let (files, _) = collect(&[week.display().to_string()], &WalkOptions::default());
let found = files.iter().filter(|file| trex::is_match(&address, &read_source(file).expect("the file is read"))).count();
assert_eq!((files.len(), found), (4, 1));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import pathlib, trex
>>> for line in trex.Pattern(r"\E").grep(path="week/"):
...     print(pathlib.PurePath(line.path).name, line.number)
tuesday.log 2
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\E' -Path ./week -Stats | Select-Object -Last 1 | Format-List Matches, FilesSearched

Matches       : 1
FilesSearched : 4
```
{{< /tab >}}
{{< /tabs >}}

TREX opened four files to find one address. The next search opens all four again.

## Write an index

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex index week/
week/: 4 files indexed

$ trex scan '\E' week/ --stats
week/tuesday.log:2:48: "ann@y.org"

1 matches
1 matched lines
1 files contained matches
1 files searched
... the sizes and times ...
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
use trex::index::Index;

let folder = std::env::temp_dir().join(format!("trex-index-{}", std::process::id()));
std::fs::create_dir_all(&folder).expect("the folder is made");
let mut paths = Vec::new();
for (name, text) in [
    ("monday.log", "2026-03-02T09:14:02Z INFO login user=ann from 10.0.0.7\n"),
    ("tuesday.log", "2026-03-03T10:02:19Z ERROR payment refused for ann@y.org\n"),
    ("thursday.log", "2026-03-05T11:41:03Z INFO queue has 5120 jobs\n"),
] {
    let path = folder.join(name);
    std::fs::write(&path, text).expect("the file is written");
    paths.push(path);
}
Index::build(&folder, &paths).save(&folder).expect("the index is written");

let index = Index::load(&folder).expect("the index is read");
let address = trex::parse(r"\E").expect("valid pattern");
let open: Vec<_> = paths.iter().filter(|path| !index.refuses(&address, path)).collect();
assert_eq!(open, [&folder.join("tuesday.log")]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> index = trex.Index.build("week/")
>>> len(index)
4
>>> for path in index.candidates(r"\E"):
...     found = trex.Pattern(r"\E").scan(trex.read(path))
...     print(pathlib.PurePath(path).name, [m.text for m in found])
tuesday.log ['ann@y.org']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (New-TrexIndex ./week).Files
4

PS> Select-TrexMatch '\E' -Path ./week -Raw
ann@y.org
```
{{< /tab >}}
{{< /tabs >}}

With the index, TREX opened one file. The matches are the same.

`trex scan` and `Select-TrexMatch` use the index by themselves. In Python, `candidates` returns the
files that the program has to open. In Rust, `refuses` returns true for a file that cannot match.

## How an index works

The index is one file, `week/.trex-index`. For each log it has a short summary:

| Part of the summary | For `thursday.log` |
|---|---|
| The kinds of token in the file | Times, words, durations and numbers. |
| A filter of the words in the file | `queue` is in it, `payment` is not. |
| The smallest and largest number | 5120 for both. |
| The first and last time | 11:40:12 and 11:41:03 on March 5. |

TREX compares each pattern with the summaries and opens only the files that can match:

| Pattern | Files that TREX opens | Why |
|---|---|---|
| `\E` | `tuesday.log` | No other file has an email address. |
| `"payment"` | `tuesday.log` | No other file has the word. |
| `\N{>1000}` | `thursday.log` | Its largest number is over 1000. |
| `\T{>2026-03-05}` | `thursday.log` | Its last time is after the start of March 5. |
| `"INFO"` | All four | Every file has the word. |
| `"ERROR"\|"WARN"` | All four | TREX opens every file for a choice between patterns. |

## When an index helps

An index helps most when the files are large and few of them match. These are example times on a
desktop computer:

| Folder | Search without an index | Search with an index | Time to write the index |
|---|---|---|---|
| 40 logs of 10 MB, 2 of them with a match | 0.62 s | 0.05 s | 4.4 s |
| 5,000 source files, 140 MB in total | 0.46 s | 0.38 s | 57 s |

For thousands of small files, the index takes a long time to write and saves little.

## Keep the index current

The files can change after the index is written. TREX always opens a file that is new or changed, so
the search still finds everything:

```console
$ cat week/wednesday.log
2026-03-04T08:55:30Z INFO request took 88ms
2026-03-04T09:12:44Z ERROR payment refused for ted@z.net
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\E' week/
week/tuesday.log:2:48: "ann@y.org"
week/wednesday.log:2:48: "ted@z.net"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
use trex::index::Index;

let folder = std::env::temp_dir().join(format!("trex-changed-{}", std::process::id()));
std::fs::create_dir_all(&folder).expect("the folder is made");
let log = folder.join("wednesday.log");
std::fs::write(&log, "2026-03-04T08:55:30Z INFO request took 88ms\n").expect("the file is written");
Index::build(&folder, &[log.clone()]).save(&folder).expect("the index is written");

let index = Index::load(&folder).expect("the index is read");
let address = trex::parse(r"\E").expect("valid pattern");
assert!(index.refuses(&address, &log));

let longer = "2026-03-04T08:55:30Z INFO request took 88ms\n2026-03-04T09:12:44Z ERROR payment refused for ted@z.net\n";
std::fs::write(&log, longer).expect("the file is written");
assert!(!index.refuses(&address, &log));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> sorted(pathlib.PurePath(path).name for path in index.candidates(r"\E"))
['tuesday.log', 'wednesday.log']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\E' -Path ./week -Raw
ann@y.org
ted@z.net
```
{{< /tab >}}
{{< /tabs >}}

Every changed file makes the search a little slower, so write the index again after many changes. You
can do that during a search with `trex scan --index`.

In a git repository, add `.trex-index` to `.gitignore`.

## A second example: many patterns on one text in a program

A script reads one log and searches it for addresses, slow requests and errors. When each search
starts from the file, TREX divides the same text into tokens three times. An input keeps the tokens
after the first search. On the command line, `-e` gives several patterns to one search:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan -e '\E' -e '\R{>90ms}' -e '"ERROR"' week/tuesday.log
[39..43] "95ms"
[65..70] "ERROR"
[91..100] "ann@y.org"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::lattice::Input;

let text = b"2026-03-03T10:02:11Z INFO request took 95ms
2026-03-03T10:02:19Z ERROR payment refused for ann@y.org
";
let log = Input::new(text);
let mut found = Vec::new();
for source in [r"\E", r"\R{>90ms}", r#""ERROR""#] {
    let pattern = trex::parse(source).expect("valid pattern");
    for span in trex::scan_in(&pattern, &log) {
        found.push(String::from_utf8_lossy(&text[span.range()]).into_owned());
    }
}
assert_eq!(found, ["ann@y.org", "95ms", "ERROR"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> log = trex.Input.from_file("week/tuesday.log")
>>> for pattern in [r"\E", r"\R{>90ms}", '"ERROR"']:
...     print([m.text for m in trex.Pattern(pattern).scan(log)])
['ann@y.org']
['95ms']
['ERROR']
>>> log.close()
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $log = New-TrexInput -Path ./week/tuesday.log
PS> foreach ($pattern in '\E', '\R{>90ms}', '"ERROR"') { (Select-TrexMatch $pattern -Input $log).Text }
ann@y.org
95ms
ERROR

PS> $log.Dispose()
```
{{< /tab >}}
{{< /tabs >}}

The kept tokens need memory, about 60 MB for a log of 10 MB. `close()` in Python and `Dispose()` in
PowerShell release it.

## A third example: hundreds of words in one text

The shop closed some accounts. This example finds which of them are in the log.

A word filter is a small summary of the text. For each word it gives one of two results: the word is
not in the text, or it may be in the text.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex prefilter week/tuesday.log --literal ann@y.org --literal bob@x.com
bloom: "ann@y.org" -> might occur; present (confirmed)
bloom: "bob@x.com" -> ABSENT (rejected with no corpus scan)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::prefilter::{BloomFilter, Membership};

let log = b"2026-03-03T10:02:19Z ERROR payment refused for ann@y.org\n";
let filter = BloomFilter::build(log);
let closed = ["ann@y.org", "bob@x.com", "ted@z.net"];
let possible: Vec<_> = closed.iter().filter(|name| filter.might_contain(name.as_bytes())).collect();
assert_eq!(possible, [&"ann@y.org"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> filter = trex.Prefilter(path="week/tuesday.log")
>>> closed = ["ann@y.org", "bob@x.com", "ted@z.net"]
>>> [name for name in closed if filter.might_contain(name)]
['ann@y.org']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $filter = Get-Content ./week/tuesday.log | New-TrexPrefilter
PS> 'ann@y.org', 'bob@x.com', 'ted@z.net' | Where-Object { $filter.MightContain($_) }
ann@y.org
```
{{< /tab >}}
{{< /tabs >}}

Search the text for each word that is left, to be sure that it is there. The command does this itself
and prints `confirmed`.

For a log of 10 MB, TREX needs about 0.2 seconds to make a filter. The filter then checks a thousand
words in less than a millisecond. A thousand searches take more than a second. For a few words, search
for them directly.

## The background process

After a search of 16 MB or more, the default command leaves a process running in the background. It
keeps a summary of each large file in memory, so the next search of the same files is faster. It ends
after ten minutes without a search.

| Command | What it does |
|---|---|
| `trex resident status` | Prints whether the process is running. |
| `trex resident stop` | Ends it. The next large search starts it again. |
| `trex resident off` | Ends it and prevents it from starting. |
| `trex resident on` | Lets it start again. |

## Common mistakes

### The index makes no difference

| Cause | What to do |
|---|---|
| Most files can match the pattern. | Add a rarer word to the pattern, or search without an index. |
| You searched a folder above the one with the index. | Name the folder where the index is: `week/`. |
| You used the default command. | Use `trex scan`. The default command does not read an index. |

### The search finds nothing with an index

Two kinds of pattern do not work with an index: a limit on a value with a unit, such as `\R{>1s}`, and quoted text that is
not a word, such as `"10.0.0.7"`. Search without the index for them:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"10.0.0.7"' week/ --no-index
week/monday.log:1:47: "10.0.0.7"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let monday = "2026-03-02T09:14:02Z INFO login user=ann from 10.0.0.7
2026-03-02T09:20:41Z INFO request took 120ms
";
let address = trex::parse(r#""10.0.0.7""#).expect("valid pattern");
let numbers: Vec<usize> = (1..).zip(monday.lines()).filter(|(_, line)| trex::is_match(&address, line.as_bytes())).map(|(n, _)| n).collect();
assert_eq!(numbers, [1]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [line.number for line in trex.Pattern('"10.0.0.7"').grep(path="week/monday.log")]
[1]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"10.0.0.7"' -Path ./week -NoIndex -Raw
10.0.0.7
```
{{< /tab >}}
{{< /tabs >}}

[Indexes](../../../reference/tools/indexes/#patterns-that-need---no-index) lists all of these patterns.

### A file is missing from the index

The index has the files that a search of the folder opens. Hidden files and files listed in
`.gitignore` or `.ignore` are left out. `trex index --hidden --no-ignore week/` adds them.

## Next steps

- [Search with the default command](../the-default-command/) is the fastest way to find text in a folder.
- [Search for many patterns at once](../search-for-many-patterns/) searches for a whole list in one pass.
- [Indexes](../../../reference/tools/indexes/) and [prefilters](../../../reference/tools/prefilters/) in the reference list every option.

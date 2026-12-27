---
title: Files and folders
linkTitle: Files and folders
weight: 1
---

A search accepts any number of files and folders. The rules on this page are the same on the command line, in Python, in
PowerShell and in Rust.

## What TREX reads in a folder

| Item | What TREX does | Option to change it |
|---|---|---|
| A text file | Reads it. | |
| A hidden file or folder | Leaves it out. | `--hidden` |
| A file that `.gitignore`, `.ignore` or `.rgignore` excludes | Leaves it out. | `--no-ignore` |
| An archive | Reads each file inside. | `--no-open` |
| A compressed file, such as `app.log.gz` | Reads the text inside. | `--no-open` |
| A binary file | Leaves it out. | `--binary` |
| A program or a database | Leaves out each part that is binary. | `--binary` |

A binary file is a file with a zero byte. UTF-16 and UTF-32 text with a byte order mark is not binary. A byte order mark
is a few bytes at the start of a file that name its encoding.

A file that you name is always read, even if it is hidden or ignored. A search also reads every part of a program or a
database that you name. Any other binary file still needs `--binary`.

```console
$ cat tree/counts.txt
alpha 3
beta 11
$ cat tree/logs/a.log
from 10.0.0.1 at 09:14
retry once
$ cat tree/logs/b.log
queue drained
nothing to report
$ cat tree/notes/c.txt
mail bob@x.com about the rollout
$ cat tree/notes/d.txt
rollout notes for the second wave
check the queue before starting
```

With several files, each match has its file, its line and its column. Lines and columns start at 1.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"queue" | "rollout"' tree/logs/ tree/notes/
tree/logs/b.log:1:1: "queue"
tree/notes/c.txt:1:26: "rollout"
tree/notes/d.txt:1:1: "rollout"
tree/notes/d.txt:2:11: "queue"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{WalkOptions, collect, read_source};

let pattern = trex::parse(r#""queue" | "rollout""#).expect("valid pattern");
let folders = ["tests/documented/tree/logs", "tests/documented/tree/notes"].map(String::from);
let (files, errors) = collect(&folders, &WalkOptions::default());
assert!(errors.is_empty());
let mut words = Vec::new();
for file in &files {
    let text = read_source(file).expect("the file is read");
    for found in trex::scan(&pattern, &text) {
        words.push(String::from_utf8_lossy(&text[found.range()]).into_owned());
    }
}
assert_eq!(words, ["queue", "rollout", "rollout", "queue"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> pattern = trex.Pattern('"queue" | "rollout"')
>>> for path in trex.files(["tree/logs/", "tree/notes/"]):
...     for m in pattern.scan(trex.read(path)):
...         print(path, m.text)
tree/logs/b.log queue
tree/notes/c.txt rollout
tree/notes/d.txt rollout
tree/notes/d.txt queue
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"queue" | "rollout"' -Path ./tree/logs, ./tree/notes | Select-Object @{ n = 'File'; e = { Split-Path -Leaf $_.Path } }, LineNumber, Column, Text

File  LineNumber Column Text
----  ---------- ------ ----
b.log          1      1 queue
c.txt          1     26 rollout
d.txt          1      1 rollout
d.txt          2     11 queue
```
{{< /tab >}}
{{< /tabs >}}

## Choose files

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `-g '*.txt'` | `globs=["*.txt"]` | `-Include '*.txt'` | Reads only files whose path fits. |
| `-g '!*.txt'` | `globs=["!*.txt"]` | `-Include '!*.txt'` | Leaves these files out. |
| `-t log` | `types=["log"]` | `-FileType log` | Reads only files of this type. |
| `-T log` | `types_not=["log"]` | `-ExcludeFileType log` | Leaves files of this type out. |
| `--hidden` | `hidden=True` | `-Hidden` | Also reads hidden files. |
| `--no-ignore` | `no_ignore=True` | `-NoIgnore` | Also reads ignored files. |
| `--binary` | `binary=True` | `-Binary` | Also reads binary files. |
| `--no-open` | `no_open=True` | `-NoOpen` | Reads an archive, a compressed file or a program as the bytes that it is. |

A type is a group of file names, such as `rust` for `*.rs`. `trex scan --type-list` prints all types.
[Texture](../texture/) chooses files by their main kind of text.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"queue"' tree/logs/ tree/notes/ -g '*.txt'
tree/notes/d.txt:2:11: "queue"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{WalkOptions, collect};

let folders = ["tests/documented/tree/logs", "tests/documented/tree/notes"].map(String::from);
let options = WalkOptions { globs: vec!["*.txt".to_string()], ..Default::default() };
let (files, _) = collect(&folders, &options);
assert_eq!(files.len(), 2);
assert!(files[0].name().ends_with("c.txt"));
assert!(files[1].name().ends_with("d.txt"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.files(["tree/logs/", "tree/notes/"], globs=["*.txt"])
['tree/notes/c.txt', 'tree/notes/d.txt']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"queue"' -Path ./tree -Include '*.txt' | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         2 queue
```
{{< /tab >}}
{{< /tabs >}}

## List files

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--files` | `trex.files(...)` | `Get-TrexFile` | Lists the files, and does not search them. |
| `-l` | | `-FilesWithMatches` | Lists the files with a match. |
| `-L` | | `-FilesWithoutMatch` | Lists the files without a match. |
| `--sort path` | `sort="path"` | `-Sort Path` | Sorts by `path`, `modified`, `accessed` or `created`. |
| `--sortr path` | `reverse=True` | `-Descending` | Reverses the order. |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --files tree/logs/ tree/notes/ -t log
tree/logs/a.log
tree/logs/b.log

$ trex scan -l '\E' tree/logs/ tree/notes/
tree/notes/c.txt

$ trex scan -L '\E' tree/logs/ tree/notes/ --sortr path
tree/notes/d.txt
tree/logs/b.log
tree/logs/a.log
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{WalkOptions, collect, read_source};

let folders = ["tests/documented/tree/logs", "tests/documented/tree/notes"].map(String::from);
let options = WalkOptions { types: vec!["log".to_string()], ..Default::default() };
let (logs, _) = collect(&folders, &options);
assert_eq!(logs.len(), 2);

let email = trex::parse(r"\E").expect("valid pattern");
let (files, _) = collect(&folders, &WalkOptions::default());
let with_email: Vec<String> = files
    .iter()
    .filter(|file| trex::is_match(&email, &read_source(file).expect("the file is read")))
    .map(|file| file.name())
    .collect();
assert_eq!(with_email.len(), 1);
assert!(with_email[0].ends_with("c.txt"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> folders = ["tree/logs/", "tree/notes/"]
>>> trex.files(folders, types=["log"])
['tree/logs/a.log', 'tree/logs/b.log']
>>> email = trex.Pattern(r"\E")
>>> [path for path in trex.files(folders) if email.is_match(trex.read(path))]
['tree/notes/c.txt']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexFile ./tree -FileType log | Split-Path -Leaf
a.log
b.log

PS> Select-TrexMatch '\E' -Path ./tree -FilesWithMatches | Split-Path -Leaf
c.txt
```
{{< /tab >}}
{{< /tabs >}}

## Archives and programs

TREX reads the parts of an archive like the files of a folder. The name of a part comes after the name of the archive,
such as `bundle.zip/docs/a.txt`. A path can also name a folder in the archive: `bundle.zip/docs` has every file in it. An
archive inside an archive is read, too.

A compressed file without an archive in it, such as `app.log.gz`, is read as the text inside, under its own name.

A program has sections as its parts, such as `app.exe/.text`. A database has its tables, such as `shop.db/orders`. Each row
of a table is a line, with a tab between two cells. [Files inside files](../../detection/files-inside-files/) lists all
formats and the names of their parts.

- TREX prints the name of a part that it cannot read, such as an encrypted file, and reads the other parts.
- TREX cannot change a part or a compressed file. An in-place rewrite prints an error. A dry run shows the changes.
- `--follow` searches an archive or a compressed file once, and does not wait for more.
- An [index](../../tools/indexes/) contains an archive as one file.
- `trex grep` does not open files, like GNU grep. The default command opens them.

## Files that cannot be read

TREX prints a message with the name of the file and the reason, and reads the other files. The exit status is then `1`. With
the default command and `trex grep`, it is `2`. In Python, `trex.files` raises an `OSError` with all the reasons.

In Rust, `collect` returns the files and the errors as two lists. `trex::files::Walk` returns the files one at a time. It
has the parts of only one archive in memory, so it is the better choice for many archives.

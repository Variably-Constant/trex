---
title: Search a folder of files
linkTitle: Search a folder of files
weight: 2
aliases:
  - /docs/how-to/search-a-tree-of-files/
---

You want to rename a setting, and first you need every place that uses it. This guide searches a
project folder, chooses which files are searched, and lists the files that have a match.

## The project

The setting is `DB_HOST`. A script sets it, a program reads it and a page of documentation describes
it:

```console
$ cat shop/server.py
import os

host = os.environ["DB_HOST"]

def ping():
    return connect(host, timeout="30s")
$ cat shop/deploy/start.sh
export DB_HOST=10.0.0.7
export DB_HOSTS=3
python server.py
$ cat shop/docs/setup.md
# Setup

Set `DB_HOST` to the address of the database.
Ask ops@example.com for a password.
$ cat shop/.env
DB_HOST=10.0.0.7
DB_USER=shop
$ cat shop/.ignore
build/
$ cat shop/build/start.sh
export DB_HOST=10.0.0.7
```

The script in `build` is a copy made by a build tool.

## Searching for the characters finds too much

`-F` searches for exact text. It also finds `DB_HOSTS`, which is a different setting:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n -F DB_HOST shop/
shop/deploy/start.sh:1:export DB_HOST=10.0.0.7
shop/deploy/start.sh:2:export DB_HOSTS=3
shop/docs/setup.md:3:Set `DB_HOST` to the address of the database.
shop/server.py:3:host = os.environ["DB_HOST"]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let script = "export DB_HOST=10.0.0.7
export DB_HOSTS=3
python server.py
";
let characters = trex::parse_bytes("DB_HOST").expect("valid pattern");
let lines: Vec<&str> = script.lines().filter(|line| trex::is_match(&characters, line.as_bytes())).collect();
assert_eq!(lines, ["export DB_HOST=10.0.0.7", "export DB_HOSTS=3"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import pathlib, trex
>>> for line in trex.Pattern("DB_HOST", bytes=True).grep(path="shop/"):
...     print(pathlib.PurePath(line.path).name, line.number)
start.sh 1
start.sh 2
setup.md 3
server.py 3
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch 'DB_HOST' -Path ./shop -Bytes | ForEach-Object { "$(Split-Path -Leaf $_.Path) $($_.LineNumber)" }
start.sh 1
start.sh 2
setup.md 3
server.py 3
```
{{< /tab >}}
{{< /tabs >}}

## Search for the whole word

Without `-F`, a single word matches only the whole word:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n DB_HOST shop/
shop/deploy/start.sh:1:export DB_HOST=10.0.0.7
shop/docs/setup.md:3:Set `DB_HOST` to the address of the database.
shop/server.py:3:host = os.environ["DB_HOST"]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
use trex::files::{WalkOptions, collect, read_source};

let folder = std::env::temp_dir().join(format!("trex-folder-{}", std::process::id()));
for (name, text) in [
    ("shop/server.py", "import os\n\nhost = os.environ[\"DB_HOST\"]\n"),
    ("shop/deploy/start.sh", "export DB_HOST=10.0.0.7\nexport DB_HOSTS=3\n"),
    ("shop/docs/setup.md", "# Setup\n\nSet `DB_HOST` to the address of the database.\n"),
    ("shop/.env", "DB_HOST=10.0.0.7\n"),
] {
    let path = folder.join(name);
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("the folder is made");
    std::fs::write(path, text).expect("the file is written");
}
std::env::set_current_dir(&folder).expect("the folder opens");

let word = trex::parse_bytes(r"\bDB_HOST\b").expect("valid pattern");
let (files, errors) = collect(&["shop".to_string()], &WalkOptions::default());
assert!(errors.is_empty());
let mut found = Vec::new();
for file in &files {
    let text = read_source(file).expect("the file is read");
    if !trex::scan(&word, &text).is_empty() {
        found.push(file.name().replace('\\', "/"));
    }
}
found.sort();
assert_eq!(found, ["shop/deploy/start.sh", "shop/docs/setup.md", "shop/server.py"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> name = trex.Pattern(r"\bDB_HOST\b")
>>> for line in name.grep(path="shop/"):
...     print(pathlib.PurePath(line.path).name, line.number)
start.sh 1
setup.md 3
server.py 3
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\bDB_HOST\b' -Path ./shop | ForEach-Object { "$(Split-Path -Leaf $_.Path) $($_.LineNumber)" }
start.sh 1
setup.md 3
server.py 3
```
{{< /tab >}}
{{< /tabs >}}

TREX searches the folder and every folder inside it. Each line of the output has the name of the
file, the line number and the text of the line.

In Rust, Python and PowerShell the pattern is a regular expression, where `\b` is the edge of a word.
They treat text in quotes as one token, so a TREX pattern for the word does not find it inside
`"DB_HOST"`. The default command also searches inside quotes.

## Add the files that are left out

Two files with the setting are missing from the result. TREX leaves out two groups of files unless an
option adds them:

| Files | Why they are left out | Command line | Rust | Python | PowerShell |
|---|---|---|---|---|---|
| `.env` | The name starts with a dot, which marks a hidden file. | `--hidden` | `hidden: true` | `hidden=True` | `-Hidden` |
| `build/start.sh` | The file `.ignore` lists its folder. | `--no-ignore` | `no_ignore: true` | `no_ignore=True` | `-NoIgnore` |

`.ignore` is a list of files and folders to leave out, one on each line. In a git repository, TREX also
reads `.gitignore`, so everything that git ignores is left out.

The rename must change `.env` too. The build tool makes `build` again by itself, so only `--hidden` is
needed here:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n --hidden DB_HOST shop/
shop/.env:1:DB_HOST=10.0.0.7
shop/deploy/start.sh:1:export DB_HOST=10.0.0.7
shop/docs/setup.md:3:Set `DB_HOST` to the address of the database.
shop/server.py:3:host = os.environ["DB_HOST"]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
use trex::files::{WalkOptions, collect};

let folder = std::env::temp_dir().join(format!("trex-hidden-{}", std::process::id()));
std::fs::create_dir_all(&folder).expect("the folder is made");
for name in [".env", "start.sh"] {
    std::fs::write(folder.join(name), "DB_HOST=10.0.0.7\n").expect("the file is written");
}
let shop = [folder.display().to_string()];
let (files, _errors) = collect(&shop, &WalkOptions::default());
assert_eq!(files.len(), 1);
let (files, _errors) = collect(&shop, &WalkOptions { hidden: true, ..WalkOptions::default() });
assert_eq!(files.len(), 2);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in name.grep(path="shop/", hidden=True):
...     print(pathlib.PurePath(line.path).name, line.number)
.env 1
start.sh 1
setup.md 3
server.py 3
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\bDB_HOST\b' -Path ./shop -Hidden | ForEach-Object { "$(Split-Path -Leaf $_.Path) $($_.LineNumber)" }
.env 1
start.sh 1
setup.md 3
server.py 3
```
{{< /tab >}}
{{< /tabs >}}

A file that you name yourself is always searched, hidden or not: `trex DB_HOST shop/.env`.

## Choose files by name

| Option | Files that are searched |
|---|---|
| `--include '*.py'` | Only the Python files. |
| `--exclude '*.md'` | All files except the Markdown files. |
| `--exclude-dir docs` | All files except those in a folder named `docs`. |

In these names `*` means any text. Keep the quotes, because without them the shell replaces `*.py`
with the names of files in the current folder:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n DB_HOST shop/ --include '*.sh'
shop/deploy/start.sh:1:export DB_HOST=10.0.0.7
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
use trex::files::{WalkOptions, collect};

let folder = std::env::temp_dir().join(format!("trex-include-{}", std::process::id()));
std::fs::create_dir_all(&folder).expect("the folder is made");
for name in ["server.py", "setup.md", "start.sh"] {
    std::fs::write(folder.join(name), "DB_HOST=10.0.0.7\n").expect("the file is written");
}
let scripts = WalkOptions { globs: vec!["*.sh".to_string()], ..WalkOptions::default() };
let (files, _errors) = collect(&[folder.display().to_string()], &scripts);
assert_eq!(files.len(), 1);
assert!(files[0].name().ends_with("start.sh"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [pathlib.PurePath(line.path).name for line in name.grep(path="shop/", globs=["*.sh"])]
['start.sh']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\bDB_HOST\b' -Path ./shop -Include '*.sh' | ForEach-Object { "$(Split-Path -Leaf $_.Path) $($_.LineNumber)" }
start.sh 1
```
{{< /tab >}}
{{< /tabs >}}

A name with `!` before it leaves the files out in Rust and Python: `globs=["!*.md"]`. PowerShell has `-Exclude '*.md'`.

## List files or count lines

`-l` prints only the names of the files with a match, and `-L` the names of the files without one.
`-c` prints how many lines match in each file:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -l DB_HOST shop/
shop/deploy/start.sh
shop/docs/setup.md
shop/server.py

$ trex -c DB_HOST shop/
shop/deploy/start.sh:1
shop/docs/setup.md:1
shop/server.py:1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let word = trex::parse_bytes(r"\bDB_HOST\b").expect("valid pattern");
let script = "export DB_HOST=10.0.0.7
export DB_HOSTS=3
python server.py
";
let count = script.lines().filter(|line| trex::is_match(&word, line.as_bytes())).count();
assert_eq!(count, 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import collections
>>> counts = collections.Counter(pathlib.PurePath(line.path).name for line in name.grep(path="shop/"))
>>> sorted(counts)
['server.py', 'setup.md', 'start.sh']
>>> counts["start.sh"]
1
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\bDB_HOST\b' -Path ./shop -FilesWithMatches | Split-Path -Leaf
start.sh
setup.md
server.py

PS> Select-TrexMatch '\bDB_HOST\b' -Path ./shop -Count | ForEach-Object { "$(Split-Path -Leaf $_.Path) $($_.Count)" }
start.sh 1
setup.md 1
server.py 1
```
{{< /tab >}}
{{< /tabs >}}

## A second example: slow requests in a folder of logs

Two web servers and a database server each write a log:

```console
$ cat logs/web-01.log
09:14:02 GET /orders 200 120ms
09:14:05 GET /orders 200 2400ms
09:14:09 GET /cart 200 95ms
$ cat logs/web-02.log
09:14:03 GET /orders 200 110ms
09:14:06 GET /cart 200 105ms
$ cat logs/db-01.log
09:14:05 slow query 2310ms on orders
09:14:30 backup finished in 41s
```

`\R{>2s}` matches a duration over two seconds. `--include 'web-*'` limits the search to the web
servers:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\R{>2s}' logs/ --include 'web-*'
logs/web-01.log:09:14:05 GET /orders 200 2400ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
use trex::files::{WalkOptions, collect, read_source};

let folder = std::env::temp_dir().join(format!("trex-web-logs-{}", std::process::id()));
std::fs::create_dir_all(&folder).expect("the folder is made");
for (name, text) in [
    ("web-01.log", "09:14:02 GET /orders 200 120ms
09:14:05 GET /orders 200 2400ms
09:14:09 GET /cart 200 95ms
"),
    ("web-02.log", "09:14:03 GET /orders 200 110ms
09:14:06 GET /cart 200 105ms
"),
    ("db-01.log", "09:14:05 slow query 2310ms on orders
09:14:30 backup finished in 41s
"),
] {
    std::fs::write(folder.join(name), text).expect("the file is written");
}

let web = WalkOptions { globs: vec!["web-*".to_string()], ..WalkOptions::default() };
let (files, _) = collect(&[folder.display().to_string()], &web);
let slow = trex::parse(r"\R{>2s}").expect("valid pattern");
let mut found = Vec::new();
for file in &files {
    let text = String::from_utf8(read_source(file).expect("the file is read")).expect("a text");
    found.extend(text.lines().filter(|line| trex::is_match(&slow, line.as_bytes())).map(String::from));
}
assert_eq!((files.len(), found), (2, vec!["09:14:05 GET /orders 200 2400ms".to_string()]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r"\R{>2s}").grep(path="logs/", globs=["web-*"]):
...     print(pathlib.PurePath(line.path).name, line.text)
web-01.log 09:14:05 GET /orders 200 2400ms
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\R{>2s}' -Path ./logs -Include 'web-*' | ForEach-Object { "$(Split-Path -Leaf $_.Path) line $($_.LineNumber): $($_.Text)" }
web-01.log line 2: 2400ms
```
{{< /tab >}}
{{< /tabs >}}

One request on `web-01` took 2.4 seconds. Without `--include`, the search also finds the slow query and
the backup in the log of the database server.

## Common mistakes

### Text with a space or a dot is not found

In a folder, TREX uses such text as a TREX pattern, and each word then has to be written in double
quotes. Add `-F` to search for the text as it is written:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -F 'backup finished' logs/
logs/db-01.log:09:14:30 backup finished in 41s
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "09:14:05 slow query 2310ms on orders
09:14:30 backup finished in 41s
";
let text = trex::parse_bytes("backup finished").expect("valid pattern");
assert!(trex::is_match(&text, log.as_bytes()));
let tokens = trex::parse(r#""backup" "finished""#).expect("valid pattern");
assert!(trex::is_match(&tokens, log.as_bytes()));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for pattern in [trex.Pattern("backup finished", bytes=True), trex.Pattern('"backup" "finished"')]:
...     print([pathlib.PurePath(line.path).name for line in pattern.grep(path="logs/")])
['db-01.log']
['db-01.log']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch 'backup finished' -Path ./logs -Bytes | ForEach-Object { "$(Split-Path -Leaf $_.Path) $($_.Text)" }
db-01.log backup finished

PS> Select-TrexMatch '"backup" "finished"' -Path ./logs | ForEach-Object { "$(Split-Path -Leaf $_.Path) $($_.Text)" }
db-01.log backup finished
```
{{< /tab >}}
{{< /tabs >}}

### `binary file matches` appears in the output

The match is in an image, a program or an archive. TREX prints this message in place of the line,
because the line is not text. `-a` prints the line anyway.

### The search takes long

Name a smaller folder, or choose files with `--include`. A search for a word is faster than a search
for a kind of value, such as `\R{>2s}`. The guide on
[repeated searches](../speed-up-repeated-searches/) shows what else saves time.

## Next steps

- [Search for many patterns at once](../search-for-many-patterns/) to look for a list of names.
- [Rename across files](../../read-and-change-code/rename-across-files/) to change every place that was found.
- [Search inside archives and programs](../../identify-and-read-other-files/search-inside-archives-and-programs/) for zip files.

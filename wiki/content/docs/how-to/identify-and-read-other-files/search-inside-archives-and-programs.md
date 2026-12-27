---
title: Search inside archives and programs
linkTitle: Search archives and programs
weight: 2
---

A setting is somewhere in a release archive, an old log is compressed, or a program connects to a server that you do not
recognize. This guide searches inside such files without unpacking them.

## Search an archive

`release.zip` has some settings and a log. The default command opens the archive and searches each file inside:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex timeout release.zip
release.zip/config/app.toml:timeout = 30
release.zip/config/app.toml:timeout = 5
release.zip/startup.log:2026-03-02 08:00:07 ERROR database timeout after 5s
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{WalkOptions, collect, read_source};

let timeout = trex::parse("timeout").expect("valid pattern");
let (files, _) = collect(&["tests/documented/release.zip".to_string()], &WalkOptions::default());
let mut found = Vec::new();
for file in &files {
    let text = String::from_utf8(read_source(file).expect("the file is read")).expect("a text");
    found.extend(text.lines().filter(|line| trex::is_match(&timeout, line.as_bytes())).map(String::from));
}
assert_eq!(found, ["timeout = 30", "timeout = 5", "2026-03-02 08:00:07 ERROR database timeout after 5s"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> timeout = trex.Pattern("timeout")
>>> for line in timeout.grep(path="release.zip"):
...     print(line.path, line.number, line.text)
release.zip/config/app.toml 2 timeout = 30
release.zip/config/app.toml 6 timeout = 5
release.zip/startup.log 3 2026-03-02 08:00:07 ERROR database timeout after 5s
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> foreach ($m in Select-TrexMatch 'timeout' -Path ./release.zip) {
>>     '{0}:{1}' -f (Split-Path $m.Path -Leaf), $m.LineNumber
>> }
app.toml:2
app.toml:6
startup.log:3
```
{{< /tab >}}
{{< /tabs >}}

The path before each line has the name of the archive and then the name of the file inside it.

TREX recognizes such a file by its contents, so its name does not matter:

| File | What TREX searches |
|---|---|
| ZIP, tar or 7z archive | Each file in the archive. An archive inside it is opened, too. |
| File compressed with gzip, xz, bzip2, Zstandard, lzip or `compress` | The text inside. A compressed tar archive is searched file by file. |
| Program or library | Its parts, such as the constant texts. |
| SQLite database | The rows of each table. |

In a folder, TREX also opens the archives and the compressed files. It opens a program or a database only when you name it.

## Search a compressed log

`downloads/backup.dat` is a log that a nightly job compressed with gzip. Search it like any other log:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n payment downloads/backup.dat
2:2026-03-01 09:14:03 INFO payment accepted for order 4410
5:2026-03-01 09:31:22 ERROR payment timeout for order 4411
6:2026-03-01 09:32:22 INFO payment accepted for order 4411
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{WalkOptions, collect, read_source};

let payment = trex::parse("payment").expect("valid pattern");
let (files, _) = collect(&["tests/documented/downloads/backup.dat".to_string()], &WalkOptions::default());
let log = String::from_utf8(read_source(&files[0]).expect("the file is read")).expect("a text");
let found: Vec<&str> = log.lines().filter(|line| trex::is_match(&payment, line.as_bytes())).collect();
assert_eq!(found.len(), 3);
assert_eq!(found[1], "2026-03-01 09:31:22 ERROR payment timeout for order 4411");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> payment = trex.Pattern("payment")
>>> for line in payment.grep(path="downloads/backup.dat"):
...     print(line.number, line.text)
2 2026-03-01 09:14:03 INFO payment accepted for order 4410
5 2026-03-01 09:31:22 ERROR payment timeout for order 4411
6 2026-03-01 09:32:22 INFO payment accepted for order 4411
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> foreach ($m in Select-TrexMatch 'payment \W "for" "order" \N' -Path ./downloads/backup.dat) {
>>     '{0}: {1}' -f $m.LineNumber, $m.Text
>> }
2: payment accepted for order 4410
5: payment timeout for order 4411
6: payment accepted for order 4411
```
{{< /tab >}}
{{< /tabs >}}

The numbers count the lines of the text inside. A folder with old logs, such as `app.log.2.gz`, works in the same way:
`trex payment logs/`.

## Choose what to search

| Command | What it does |
|---|---|
| `trex timeout release.zip -l` | Prints only the names of the files with a match. |
| `trex timeout release.zip/config/app.toml` | Searches one file in the archive. |
| `trex timeout release.zip/config` | Searches a folder in the archive. |
| `trex timeout releases/` | Searches a folder, and every archive in it. |
| `trex timeout release.zip --no-open` | Searches the bytes of the archive file itself. |
| `trex scan --files release.zip` | Lists the files in the archive. |

Start with the list of the files:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --files release.zip
release.zip/README.txt
release.zip/config/app.toml
release.zip/config/logging.toml
release.zip/startup.log
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{WalkOptions, collect};

let (files, _) = collect(&["tests/documented/release.zip".to_string()], &WalkOptions::default());
let names: Vec<String> = files.iter().map(|file| file.name().replace("tests/documented/", "")).collect();
assert_eq!(names, ["release.zip/README.txt", "release.zip/config/app.toml", "release.zip/config/logging.toml", "release.zip/startup.log"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.files("release.zip")
['release.zip/README.txt', 'release.zip/config/app.toml', 'release.zip/config/logging.toml', 'release.zip/startup.log']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexFile ./release.zip).Path
C:\Temp\demo\release.zip/README.txt
C:\Temp\demo\release.zip/config/app.toml
C:\Temp\demo\release.zip/config/logging.toml
C:\Temp\demo\release.zip/startup.log
```
{{< /tab >}}
{{< /tabs >}}

Then search only `config/app.toml`. This pattern also compares the value, so only a timeout above 10 is a match:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '"timeout" "=" \N{>10}' release.zip/config/app.toml
timeout = 30
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{WalkOptions, collect, read_source};

let long = trex::parse(r#""timeout" "=" \N{>10}"#).expect("valid pattern");
let (files, _) = collect(&["tests/documented/release.zip/config/app.toml".to_string()], &WalkOptions::default());
let text = read_source(&files[0]).expect("the file is read");
let found: Vec<&[u8]> = trex::scan(&long, &text).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, [b"timeout = 30"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> long = trex.Pattern(r'"timeout" "=" \N{>10}')
>>> [line.text for line in long.grep(path="release.zip/config/app.toml")]
['timeout = 30']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"timeout" "=" \N{>10}' -Path ./release.zip/config/app.toml -Raw
timeout = 30
```
{{< /tab >}}
{{< /tabs >}}

## Search a program

A program keeps its texts, such as addresses and messages, next to its instructions. `libreport.so` is a Linux
library, and `\U` matches a web address:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\U' libreport.so
libreport.so/.rodata:https://updates.example.com/v2/latest.json
libreport.so/.rodata:https://telemetry.example.net/ingest
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let program = std::fs::read("tests/documented/libreport.so").expect("the file is read");
let address = trex::parse(r"\U").expect("valid pattern");
let found: Vec<&[u8]> = trex::scan(&address, &program).iter().map(|s| &program[s.range()]).collect();
assert_eq!(found, [&b"https://updates.example.com/v2/latest.json"[..], b"https://telemetry.example.net/ingest"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> address = trex.Pattern(r"\U")
>>> for line in address.grep(path="libreport.so"):
...     print(line.path, line.text)
libreport.so/.rodata https://updates.example.com/v2/latest.json
libreport.so/.rodata https://telemetry.example.net/ingest
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\U' -Path ./libreport.so -Raw
https://updates.example.com/v2/latest.json
https://telemetry.example.net/ingest
```
{{< /tab >}}
{{< /tabs >}}

The library connects to two servers. `.rodata` is the part of the program with the addresses. Each text in a program ends
with a zero byte, so the command prints each one as a line of its own.

## A second example: find the part of the program

A program has several parts, which are called sections. This command lists them:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --files libreport.so
libreport.so/.text
libreport.so/.rodata
libreport.so/.shstrtab
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{WalkOptions, collect};

let (sections, _) = collect(&["tests/documented/libreport.so".to_string()], &WalkOptions::default());
let names: Vec<String> = sections.iter().map(|section| section.name().replace("tests/documented/", "")).collect();
assert_eq!(names, ["libreport.so/.text", "libreport.so/.rodata", "libreport.so/.shstrtab"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.files("libreport.so")
['libreport.so/.text', 'libreport.so/.rodata', 'libreport.so/.shstrtab']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexFile ./libreport.so).Path
C:\Temp\demo\libreport.so/.text
C:\Temp\demo\libreport.so/.rodata
C:\Temp\demo\libreport.so/.shstrtab
```
{{< /tab >}}
{{< /tabs >}}

`.text` has the instructions, and `.rodata` has the constant texts. To search one section, write its name after the
name of the program. `\I` matches an IP address:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\I' libreport.so/.rodata
connection to 192.0.2.15:9100 failed
$ trex scan '\I' libreport.so/.rodata
[166..176] "192.0.2.15"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{WalkOptions, collect, read_source};

let address = trex::parse(r"\I").expect("valid pattern");
let (sections, _) = collect(&["tests/documented/libreport.so/.rodata".to_string()], &WalkOptions::default());
let texts = read_source(&sections[0]).expect("the section is read");
let found: Vec<_> = trex::scan(&address, &texts).iter().map(|s| (s.start(), &texts[s.range()])).collect();
assert_eq!(found, [(166, &b"192.0.2.15"[..])]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> address = trex.Pattern(r"\I")
>>> for line in address.grep(path="libreport.so/.rodata"):
...     print(line.text, [(m.start, m.text) for m in line.matches])
connection to 192.0.2.15:9100 failed [(166, '192.0.2.15')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\I' -Path ./libreport.so/.rodata | Select-Object Start, Text

Start Text
----- ----
  166 192.0.2.15
```
{{< /tab >}}
{{< /tabs >}}

The program also has one fixed IP address, in an error message. The address starts at byte 166 of the section. `trex`
prints the text around it, and `trex scan` prints the position.

## Common mistakes

### A folder search does not show the text in a program

In a folder, TREX does not open programs and databases. It only names a program with a match:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex 192.0.2.15 .
trex: ./libreport.so: binary file matches
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{WalkOptions, collect, read_source};

let fixed = trex::parse(r"\I{=192.0.2.15}").expect("valid pattern");
let files_with_it = |path: &str| {
    let (files, _) = collect(&[path.to_string()], &WalkOptions::default());
    let has_it = files.iter().filter(|file| {
        let bytes = read_source(file).expect("the file is read");
        !file.is_binary(&bytes) && trex::is_match(&fixed, &bytes)
    });
    has_it.count()
};
assert_eq!(files_with_it("tests/documented"), 0);
assert_eq!(files_with_it("tests/documented/libreport.so"), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> fixed = trex.Pattern(r"\I{=192.0.2.15}")
>>> list(fixed.grep(path="."))
[]
>>> [line.text for line in fixed.grep(path="libreport.so")]
['connection to 192.0.2.15:9100 failed']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\I{=192.0.2.15}' -Path .

PS> Select-TrexMatch '\I{=192.0.2.15}' -Path ./libreport.so -Raw
192.0.2.15
```
{{< /tab >}}
{{< /tabs >}}

Give the name of the program: `trex 192.0.2.15 libreport.so`. To search every program of a folder, use
`trex scan --binary`, `binary=True` in Python, or `-Binary` in PowerShell.

### An archive cannot be changed

TREX reads the files inside an archive or a compressed file, but it does not write them:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite timeout limit release.zip/config/app.toml --in-place
trex: release.zip/config/app.toml: a member of an archive is read, not written
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{WalkOptions, collect};

let (files, _) = collect(&["tests/documented/release.zip/config/app.toml".to_string()], &WalkOptions::default());
let refused = files[0].written_to().expect_err("a file in an archive");
assert_eq!(refused, "tests/documented/release.zip/config/app.toml: a member of an archive is read, not written");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> try:
...     timeout.rewrite_file("limit", "release.zip/config/app.toml")
... except OSError as error:
...     print(error)
release.zip/config/app.toml: a member of an archive is read, not written
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> try { Edit-TrexText timeout limit -Path ./release.zip/config/app.toml -InPlace -ErrorAction Stop } catch { $_.Exception.Message }
C:\Temp\demo\release.zip/config/app.toml: a member of an archive is read, not written
```
{{< /tab >}}
{{< /tabs >}}

Without `--in-place`, the command prints the changed text. Write it to a file, and put that file into a new archive.

## Next steps

- [Search binary files](../search-binary-files/) finds bytes and hidden files in any file.
- [Search structured data](../search-structured-data/) reads the tables of a database.
- [Files inside files](../../../reference/detection/files-inside-files/) in the reference lists every kind of file that
  TREX opens.

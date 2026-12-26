---
title: Search inside archives and programs
linkTitle: Search archives and programs
weight: 2
---

A setting is somewhere in a release archive, or a program connects to a server that you do not recognize. This guide
searches inside such files without unpacking them.

## The default command is not enough

`release.zip` has some settings and a log. The default command finds nothing in it, because it searches the
compressed bytes of the archive. A program that reads the whole file has the same problem:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '"timeout"' release.zip
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let archive = std::fs::read("tests/documented/release.zip").expect("the file is read");
let timeout = trex::parse(r#""timeout""#).expect("valid pattern");
assert!(!trex::is_match(&timeout, &archive));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> timeout = trex.Pattern('"timeout"')
>>> archive = "release.zip"
>>> timeout.is_match(open(archive, "rb").read())
False
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Test-TrexMatch '"timeout"' -InputBytes (Get-Content -Path ./release.zip -AsByteStream -Raw)
False
```
{{< /tab >}}
{{< /tabs >}}

## Search an archive

`trex scan` opens the archive and searches each file inside:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"timeout"' release.zip -H
release.zip/config/app.toml:2:1: "timeout"
release.zip/config/app.toml:6:1: "timeout"
release.zip/startup.log:3:36: "timeout"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{WalkOptions, collect, read_source};

let timeout = trex::parse(r#""timeout""#).expect("valid pattern");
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
>>> for line in timeout.grep(path="release.zip"):
...     print(line.path, line.number, line.text)
release.zip/config/app.toml 2 timeout = 30
release.zip/config/app.toml 6 timeout = 5
release.zip/startup.log 3 2026-03-02 08:00:07 ERROR database timeout after 5s
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> foreach ($m in Select-TrexMatch '"timeout"' -Path ./release.zip) {
>>     '{0}:{1}' -f (Split-Path $m.Path -Leaf), $m.LineNumber
>> }
app.toml:2
app.toml:6
startup.log:3
```
{{< /tab >}}
{{< /tabs >}}

The path before each match has the name of the archive and then the name of the file inside it. TREX opens ZIP, tar, 7z
and compressed tar files, and an archive inside another archive.

## Choose what to search

| Command | What it does |
|---|---|
| `trex scan --files release.zip` | Lists the files inside. |
| `trex scan '"timeout"' release.zip/config/app.toml` | Searches one file in the archive. |
| `trex scan '"timeout"' releases/` | Searches a folder, and every archive in it. |
| `trex scan '"timeout"' release.zip -l` | Prints only the names of the files with a match. |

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
$ trex scan '"timeout" "=" \N{>10}' release.zip/config/app.toml
[24..36] "timeout = 30"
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
library. This command prints every address of a web server in it:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --bytes 'https?://[\w./-]+' libreport.so
[179..221] "https://updates.example.com/v2/latest.json"
[222..258] "https://telemetry.example.net/ingest"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let program = std::fs::read("tests/documented/libreport.so").expect("the file is read");
let address = trex::parse_bytes(r"https?://[\w./-]+").expect("valid pattern");
let found: Vec<&[u8]> = trex::scan(&address, &program).iter().map(|s| &program[s.range()]).collect();
assert_eq!(found, [&b"https://updates.example.com/v2/latest.json"[..], b"https://telemetry.example.net/ingest"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> address = trex.Pattern(r"https?://[\w./-]+", bytes=True)
>>> name = "libreport.so"
>>> [m.text for m in address.scan(open(name, "rb").read())]
[b'https://updates.example.com/v2/latest.json', b'https://telemetry.example.net/ingest']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch 'https?://[\w./-]+' -Path ./libreport.so -Bytes -Raw
https://updates.example.com/v2/latest.json
https://telemetry.example.net/ingest
```
{{< /tab >}}
{{< /tabs >}}

`--bytes` reads the pattern as a regular expression over the bytes of the file. A regular expression is the better
choice here, because the texts of a program follow each other with no space between them.

## A second example: find the part of the program

A program has several parts, which are called sections. This command lists them:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --files --binary libreport.so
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
>>> trex.files("libreport.so", binary=True)
['libreport.so/.text', 'libreport.so/.rodata', 'libreport.so/.shstrtab']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexFile ./libreport.so -Binary).Path
C:\Temp\demo\libreport.so/.text
C:\Temp\demo\libreport.so/.rodata
C:\Temp\demo\libreport.so/.shstrtab
```
{{< /tab >}}
{{< /tabs >}}

`.text` has the instructions, and `.rodata` has the constant texts. With `--binary`, a TREX pattern searches each
section. `\I` matches an IP address, and `-H` prints the name of its section:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\I' libreport.so --binary -H
libreport.so/.rodata:1:167: "192.0.2.15"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{WalkOptions, collect, read_source};

let address = trex::parse(r"\I").expect("valid pattern");
let (sections, _) = collect(&["tests/documented/libreport.so".to_string()], &WalkOptions::default());
let mut found = Vec::new();
for section in &sections {
    let bytes = read_source(section).expect("the section is read");
    for m in trex::scan(&address, &bytes) {
        found.push((section.name(), String::from_utf8_lossy(&bytes[m.range()]).into_owned()));
    }
}
assert_eq!(found.len(), 1);
assert!(found[0].0.ends_with(".rodata"));
assert_eq!(found[0].1, "192.0.2.15");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> address = trex.Pattern(r"\I")
>>> for line in address.grep(path="libreport.so", binary=True):
...     print(line.path, [m.text for m in line.matches])
libreport.so/.rodata ['192.0.2.15']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> foreach ($m in Select-TrexMatch '\I' -Path ./libreport.so -Binary) {
>>     '{0}: {1}' -f (Split-Path $m.Path -Leaf), $m.Text
>> }
.rodata: 192.0.2.15
```
{{< /tab >}}
{{< /tabs >}}

## Common mistakes

### A search of a program finds nothing

Without `--binary`, TREX skips every section that is not text, and prints no message:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\I' libreport.so -H
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> list(address.grep(path="libreport.so"))
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\I' -Path ./libreport.so
```
{{< /tab >}}
{{< /tabs >}}

Add `--binary`, as in the example above. In Python this is `binary=True`, and in PowerShell `-Binary`.

### A compressed log is not opened

`downloads/backup.dat` is one log, compressed with gzip. It is not an archive with files inside, so TREX does not open
it:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"payment"' downloads/backup.dat
trex: downloads/backup.dat holds a NUL byte and is binary; --binary scans it
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> payment = trex.Pattern('"payment"')
>>> try:
...     print(list(payment.grep(path="downloads/backup.dat")))
... except ValueError as error:
...     print(error)
downloads/backup.dat holds a NUL byte and is binary; binary=True reads it
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"payment"' -Path ./downloads/backup.dat 3>&1
C:\Temp\demo\downloads\backup.dat holds a NUL byte and is binary; -Binary reads it
```
{{< /tab >}}
{{< /tabs >}}

Decompress the log first. On the command line, `gzip -dc orders.log.gz | trex payment` does both steps. In a program:

{{< tabs >}}
{{< tab name="Rust" >}}
```rust
let file = std::fs::read("tests/documented/downloads/backup.dat").expect("the file is read");
let gzip = trex::lens::parse("gzip").expect("a lens");
let log = String::from_utf8(trex::lens::read(&file, &gzip).expect("a gzip file").bytes.to_vec()).expect("a text");
let payment = trex::parse(r#""payment""#).expect("valid pattern");
let found: Vec<&str> = log.lines().filter(|line| trex::is_match(&payment, line.as_bytes())).collect();
assert_eq!(found.len(), 3);
assert_eq!(found[1], "2026-03-01 09:31:22 ERROR payment timeout for order 4411");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import gzip
>>> log = gzip.open("downloads/backup.dat", "rt").read()
>>> for line in payment.grep(log):
...     print(line.text)
2026-03-01 09:14:03 INFO payment accepted for order 4410
2026-03-01 09:31:22 ERROR payment timeout for order 4411
2026-03-01 09:32:22 INFO payment accepted for order 4411
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $file = [IO.MemoryStream]::new((Get-Content -Path ./downloads/backup.dat -AsByteStream -Raw))
PS> $stream = [IO.Compression.GZipStream]::new($file, [IO.Compression.CompressionMode]::Decompress)
PS> $log = [IO.StreamReader]::new($stream).ReadToEnd()
PS> $log -split '\n' | Where-Object { Test-TrexMatch '"payment"' $_ }
2026-03-01 09:14:03 INFO payment accepted for order 4410
2026-03-01 09:31:22 ERROR payment timeout for order 4411
2026-03-01 09:32:22 INFO payment accepted for order 4411
```
{{< /tab >}}
{{< /tabs >}}

### One match has several texts

`\U` matches a web address. In a program it does not stop at the end of a text, so its match also has the texts after
the address:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\U' libreport.so --binary
libreport.so/.rodata:1:20: "https://updates.example.com/v2/latest.json\0https://telemetry.example.net/ingest\0/etc/report/agent.toml\0cannot"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let program = std::fs::read("tests/documented/libreport.so").expect("the file is read");
let address = trex::parse(r"\U").expect("valid pattern");
let first = trex::scan(&address, &program)[0];
assert!(program[first.range()].starts_with(b"https://updates.example.com/v2/latest.json\0https://telemetry"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r"\U").find(open(name, "rb").read()).text[:60]
b'https://updates.example.com/v2/latest.json\x00https://telemetry'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Select-TrexMatch '\U' -Path ./libreport.so -Binary -Raw).Split([char]0)
https://updates.example.com/v2/latest.json
https://telemetry.example.net/ingest
/etc/report/agent.toml
cannot
```
{{< /tab >}}
{{< /tabs >}}

A zero byte, printed as `\0`, ends each text. Use the regular expression from [Search a program](#search-a-program) for
web addresses.

## Next steps

- [Search binary files](../search-binary-files/) finds bytes and hidden files in any file.
- [Search structured data](../search-structured-data/) reads the tables of a database.
- [Files inside files](../../../reference/detection/files-inside-files/) in the reference lists every kind of file that
  TREX opens.

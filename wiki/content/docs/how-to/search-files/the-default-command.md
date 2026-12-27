---
title: Search with the default command
linkTitle: The default command
weight: 1
---

`trex PATTERN FILE` is the command for everyday searches. The pattern can be a word, a piece of
text, a regular expression or a TREX pattern. TREX detects which kind it is and prints the lines
that match.

## Five searches in one log

```console
$ cat app.log
2026-03-02 09:14:02 INFO  worker started, port=8080
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:14:09 INFO  retry 1 of 3, timeouts so far: 1
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
2026-03-02 09:15:40 ERROR disk full on /var/log
2026-03-02 09:16:02 INFO  mail sent to ops@example.com
```

The first tab of each example is the command. The other tabs make the same search in Rust, Python and PowerShell.

### A word

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex timeout app.log
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 09:14:02 INFO  worker started, port=8080
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:14:09 INFO  retry 1 of 3, timeouts so far: 1
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
2026-03-02 09:15:40 ERROR disk full on /var/log
2026-03-02 09:16:02 INFO  mail sent to ops@example.com
";
let pattern = trex::parse("timeout").expect("valid pattern");
let numbers: Vec<usize> = (1..).zip(log.lines()).filter(|(_, line)| trex::is_match(&pattern, line.as_bytes())).map(|(n, _)| n).collect();
assert_eq!(numbers, [2]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for line in trex.Pattern("timeout").grep(path="app.log"):
...     print(line.text)
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./app.log | Where-Object { Test-TrexMatch timeout $_ }
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
```
{{< /tab >}}
{{< /tabs >}}

A single word matches only the whole word. Line 3 has `timeouts`, so it is not printed.

If no line has the word, the command searches for the letters as you typed them, and prints a message:

```console
$ trex time app.log
trex: 'time' is not here as a whole word, so this searches for the text as typed; -F does so without this message
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:14:09 INFO  retry 1 of 3, timeouts so far: 1
```

The command does this for every pattern that finds nothing, if the file has the text that you typed. Rust, Python and
PowerShell search only once.

### A piece of text

Put text with spaces in single quotes:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex 'disk full' app.log
2026-03-02 09:15:40 ERROR disk full on /var/log
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 09:14:02 INFO  worker started, port=8080
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:14:09 INFO  retry 1 of 3, timeouts so far: 1
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
2026-03-02 09:15:40 ERROR disk full on /var/log
2026-03-02 09:16:02 INFO  mail sent to ops@example.com
";
let pattern = trex::parse_bytes("disk full").expect("valid pattern");
let numbers: Vec<usize> = (1..).zip(log.lines()).filter(|(_, line)| trex::is_match(&pattern, line.as_bytes())).map(|(n, _)| n).collect();
assert_eq!(numbers, [5]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern("disk full").grep(open("app.log").read()):
...     print(line.text)
2026-03-02 09:15:40 ERROR disk full on /var/log
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./app.log | Where-Object { Test-TrexMatch 'disk full' $_ }
2026-03-02 09:15:40 ERROR disk full on /var/log
```
{{< /tab >}}
{{< /tabs >}}

Symbols such as `.`, `*` and `(` have a meaning in a pattern. Add `-F` to search for exactly the text that you type, as
in `trex -F 'total (net)' app.log`.

### A regular expression

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex 'ERROR|WARN' app.log
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
2026-03-02 09:15:40 ERROR disk full on /var/log
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 09:14:02 INFO  worker started, port=8080
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:14:09 INFO  retry 1 of 3, timeouts so far: 1
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
2026-03-02 09:15:40 ERROR disk full on /var/log
2026-03-02 09:16:02 INFO  mail sent to ops@example.com
";
let pattern = trex::parse_bytes("ERROR|WARN").expect("valid pattern");
let numbers: Vec<usize> = (1..).zip(log.lines()).filter(|(_, line)| trex::is_match(&pattern, line.as_bytes())).map(|(n, _)| n).collect();
assert_eq!(numbers, [2, 4, 5]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern("ERROR|WARN").grep(open("app.log").read()):
...     print(line.text)
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
2026-03-02 09:15:40 ERROR disk full on /var/log
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./app.log | Where-Object { Test-TrexMatch 'ERROR|WARN' $_ }
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
2026-03-02 09:15:40 ERROR disk full on /var/log
```
{{< /tab >}}
{{< /tabs >}}

### A kind of value

A TREX pattern can name a kind of text. `\I` is an IP address, `\E` is an email address and `\N` is
a number:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\I' app.log
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 09:14:02 INFO  worker started, port=8080
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:14:09 INFO  retry 1 of 3, timeouts so far: 1
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
2026-03-02 09:15:40 ERROR disk full on /var/log
2026-03-02 09:16:02 INFO  mail sent to ops@example.com
";
let pattern = trex::parse(r"\I").expect("valid pattern");
let found: Vec<&str> = trex::scan(&pattern, log.as_bytes()).iter().map(|s| &log[s.range()]).collect();
assert_eq!(found, ["10.0.0.7", "10.0.0.77"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r"\I").grep(path="app.log"):
...     print(line.text)
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./app.log | Where-Object { Test-TrexMatch '\I' $_ }
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
```
{{< /tab >}}
{{< /tabs >}}

### A value with a condition

`\R` is a duration, and the braces contain a condition. This search finds durations over one second:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\R{>1s}' app.log
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 09:14:02 INFO  worker started, port=8080
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:14:09 INFO  retry 1 of 3, timeouts so far: 1
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
2026-03-02 09:15:40 ERROR disk full on /var/log
2026-03-02 09:16:02 INFO  mail sent to ops@example.com
";
let pattern = trex::parse(r"\R{>1s}").expect("valid pattern");
let found: Vec<&str> = trex::scan(&pattern, log.as_bytes()).iter().map(|s| &log[s.range()]).collect();
assert_eq!(found, ["5000ms"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r"\R{>1s}").grep(path="app.log"):
...     print(line.text)
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./app.log | Where-Object { Test-TrexMatch '\R{>1s}' $_ }
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
```
{{< /tab >}}
{{< /tabs >}}

`5000ms` is more than one second, and `812ms` is not. TREX compares the values, so the file and the
pattern can use different units. A regular expression compares characters and cannot do this.

## How TREX detects the kind of pattern

TREX checks these rules in order and uses the first one that fits:

| Pattern | How TREX uses it |
|---|---|
| Text between slashes, such as `/error/i` | As a regular expression. The letters after the second slash are its options. |
| Text that is valid in only one of the two languages | As a pattern in that language. `\I` is valid only in TREX. |
| Text that is valid in neither language, such as `{{ name }}` | As the text itself. TREX prints a message. |
| One word, such as `timeout` | As that whole word. |
| Text with more signs of one language | As a pattern in that language. |
| Text with the same number of signs of both | As the kind that finds a match in the files. If both kinds find one, as a TREX pattern. |

These are signs of each language:

| Language | Signs |
|---|---|
| Regular expression | `[a-z]` `\d` `\w` `\s` `\b` `.*` `a+` `a\|b` `^` `$` |
| TREX | `\N` `\I` `\E` `\U` `"text"` `\{name}` `\W:name` `@novel` |

Words without quotes are a sign of a regular expression too. TREX searches for `disk full` as the text that it is.

### See which kind was used

`--explain` prints the kind and the reason before the results. Rust, Python and PowerShell use the same rules, and a
compiled pattern has its kind as a value:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex --explain 'ERROR|WARN' app.log
trex: read 'ERROR|WARN' as a regular expression: it has 0 signs of a TREX pattern and 2 of a regular expression; for a TREX pattern, give -t
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
2026-03-02 09:15:40 ERROR disk full on /var/log
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::pattern_reading::{Grammar, read};

let levels = read("ERROR|WARN", None).expect("valid pattern");
assert_eq!(levels.grammar, Grammar::Bytes);
let slow = read(r"\R{>1s}", None).expect("valid pattern");
assert_eq!(slow.grammar, Grammar::Tokens);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern("ERROR|WARN").reading
'bytes'
>>> trex.Pattern(r"\R{>1s}").reading
'tokens'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (New-TrexPattern 'ERROR|WARN').Reading
bytes

PS> (New-TrexPattern '\R{>1s}').Reading
tokens
```
{{< /tab >}}
{{< /tabs >}}

TREX prints this message without `--explain` when it had to search with both kinds. The next pattern has one sign of each
language, the double quotes and `.*`:

```console
$ trex '"ERROR" .*' app.log
trex: read '"ERROR" .*' as a TREX pattern: this kind finds a match in app.log where the other finds none; for a regular expression, give -P or write it /PATTERN/
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:15:40 ERROR disk full on /var/log
```

A regular expression finds `"ERROR"` only with its double quotes, and this log has none. After a pipe, TREX cannot read
the text twice. It uses such a pattern as a TREX pattern there, and prints the message.

### Choose the kind yourself

| Kind of pattern | Command line | Rust | Python | PowerShell |
|---|---|---|---|---|
| A TREX pattern | `-t` | `trex::parse` | `tokens=True` | `New-TrexPattern P -Tokens` |
| A regular expression | `-P` | `trex::parse_bytes` | `bytes=True` | `-Bytes` |
| Exact text | `-F` | `trex::parse_bytes` | `bytes=True` | `-Bytes` |

For exact text in the last three, write a backslash before each sign of a regular expression, such as `\.` for a dot.

The kind can change the result. As text, `10.0.0.7` is also the start of `10.0.0.77`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -F '10.0.0.7' app.log
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77

$ trex '"10.0.0.7"' app.log
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 09:14:02 INFO  worker started, port=8080
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:14:09 INFO  retry 1 of 3, timeouts so far: 1
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
2026-03-02 09:15:40 ERROR disk full on /var/log
2026-03-02 09:16:02 INFO  mail sent to ops@example.com
";
let text = trex::parse_bytes(r"10\.0\.0\.7").expect("valid pattern");
assert_eq!(trex::scan(&text, log.as_bytes()).len(), 2);
let token = trex::parse(r#""10.0.0.7""#).expect("valid pattern");
assert_eq!(trex::scan(&token, log.as_bytes()).len(), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r"10\.0\.0\.7", bytes=True).grep(open("app.log").read()):
...     print(line.text)
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
>>> for line in trex.Pattern('"10.0.0.7"').grep(path="app.log"):
...     print(line.text)
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./app.log | Where-Object { Test-TrexMatch '10\.0\.0\.7' $_ -Bytes }
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77

PS> Get-Content -Path ./app.log | Where-Object { Test-TrexMatch '"10.0.0.7"' $_ }
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
```
{{< /tab >}}
{{< /tabs >}}

In a TREX pattern, text in double quotes matches whole tokens, and never a part of one. A token is one unit of text, such
as a word, a number or an address. The second search finds only the address `10.0.0.7`.

The default command also searches inside quoted text in the file. `trex timeout` finds the word in
`error = "db timeout"`. `trex scan` uses the quoted text as one token and does not find the word in it.

## A second example: a folder of source files

```console
$ cat shop/server.py
import os

TIMEOUT = "30s"
ADMIN = "ops@example.com"

def connect(host="10.0.0.7"):
    # TODO: read the port from the settings
    return os.environ.get("PORT", 8080)
$ cat shop/index.html
<!-- TODO: add the footer -->
<p>Write to help@example.com for a refund.</p>
```

Name a folder in place of the file, and TREX searches the text files in it. Each result starts with
the name of its file, and `-n` adds the line number:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex TODO shop/
shop/index.html:<!-- TODO: add the footer -->
shop/server.py:    # TODO: read the port from the settings

$ trex -n '\E' shop/
shop/index.html:2:<p>Write to help@example.com for a refund.</p>
shop/server.py:4:ADMIN = "ops@example.com"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
use trex::files::{WalkOptions, collect, read_source};

let folder = std::env::temp_dir().join(format!("trex-shop-{}", std::process::id()));
std::fs::create_dir_all(&folder).expect("the folder is made");
for (name, text) in [
    ("server.py", "ADMIN = \"ops@example.com\"\n# TODO: read the port from the settings\n"),
    ("index.html", "<!-- TODO: add the footer -->\n<p>Write to help@example.com for a refund.</p>\n"),
] {
    std::fs::write(folder.join(name), text).expect("the file is written");
}

let todo = trex::parse(r#""TODO""#).expect("valid pattern");
let (files, errors) = collect(&[folder.display().to_string()], &WalkOptions::default());
assert!(errors.is_empty());
assert_eq!(files.len(), 2);
for file in &files {
    let text = read_source(file).expect("the file is read");
    assert_eq!(trex::scan(&todo, &text).len(), 1);
}
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import pathlib
>>> for line in trex.Pattern('"TODO"').grep(path="shop/"):
...     print(pathlib.PurePath(line.path).name, line.text)
index.html <!-- TODO: add the footer -->
server.py     # TODO: read the port from the settings
>>> for line in trex.Pattern(r"\E").grep(path="shop/"):
...     print(pathlib.PurePath(line.path).name, line.number, line.text)
index.html 2 <p>Write to help@example.com for a refund.</p>
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"TODO"' -Path ./shop | ForEach-Object { "$(Split-Path -Leaf $_.Path) $($_.LineNumber)" }
index.html 1
server.py 7

PS> Select-TrexMatch '\E' -Path ./shop | ForEach-Object { "$(Split-Path -Leaf $_.Path) $($_.LineNumber) $($_.Text)" }
index.html 2 help@example.com
```
{{< /tab >}}
{{< /tabs >}}

The address in `server.py` is inside quotes. The default command searches there too, so it prints two addresses. Python and
PowerShell use the quoted text as one token and print one address.

TREX also searches the files in an archive, and the text in a compressed file such as `app.log.gz`. The guide
[Search inside archives and programs](../../identify-and-read-other-files/search-inside-archives-and-programs/) shows how.

With no file and no folder, TREX searches the current folder. After a pipe, it searches the output
of the command before the pipe.

## The options you need most

| Option | What it does |
|---|---|
| `-n` | Prints the line number. |
| `-i` | Ignores the difference between upper and lower case. |
| `-c` | Prints how many lines match. |
| `-l` | Prints only the names of the files with a match. |
| `-o` | Prints only the text that matched. |
| `-v` | Prints the lines that do not match. |
| `-C 2` | Adds two lines before and two lines after each match. |
| `--first 5` | Prints only the first five lines. |
| `--spans` | Prints each match in place of its line. |

The single letters are the ones that `grep` uses.

## Print the match in place of the line

Add `--spans` to print each match in place of its line. `-H` then adds the file, the line and the column where the
match starts. `--format` prints a line of your own:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex --spans '\R:took' app.log -H
app.log:2:44: "5000ms"  captures: took="5000ms"
app.log:4:38: "812ms"  captures: took="812ms"

$ trex --spans '\R:took' app.log --format 'line ${line} took ${took}'
line 2 took 5000ms
line 4 took 812ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 09:14:02 INFO  worker started, port=8080
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:14:09 INFO  retry 1 of 3, timeouts so far: 1
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
2026-03-02 09:15:40 ERROR disk full on /var/log
2026-03-02 09:16:02 INFO  mail sent to ops@example.com
";
let pattern = trex::parse(r"\R:took").expect("valid pattern");
let row = trex::Template::parse_report("took ${took}", &pattern.capture_names()).expect("valid template");
let found = trex::captures(&pattern, log.as_bytes(), &trex::scan(&pattern, log.as_bytes()));
let rows: Vec<String> = found.iter().map(|m| row.render(m, log.as_bytes())).collect();
assert_eq!(rows, ["took 5000ms", "took 812ms"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> log = open("app.log").read()
>>> found = trex.Pattern(r"\R:took").scan(log)
>>> [(m.start, m["took"]) for m in found]
[(95, '5000ms'), (212, '812ms')]
>>> for m in found:
...     print(m.format("line ${line} took ${took}", log))
line 2 took 5000ms
line 4 took 812ms
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\R:took' -Path ./app.log | Format-Table LineNumber, Start, Text

LineNumber Start Text
---------- ----- ----
         2    95 5000ms
         4   212 812ms

PS> Select-TrexMatch '\R:took' -Path ./app.log -Format 'line ${line} took ${took}'
line 2 took 5000ms
line 4 took 812ms
```
{{< /tab >}}
{{< /tabs >}}

`\R:took` saves the duration under the name `took`, and `${took}` prints it. `${line}` is the line number.

### Matches over several lines

Without `--spans`, TREX compares the pattern with one line at a time. With `--spans`, it compares the pattern with the
whole file. Two kinds of pattern need the whole file:

- A match that starts on one line and ends on another.
- A condition that compares a value with earlier lines, such as "ten times the usual value".

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -t '"ERROR" .*? "WARN"' app.log
trex: no line has a match; to find a match that covers several lines, give --spans
$ trex --spans -t '"ERROR" .*? "WARN"' app.log -H
app.log:2:21: "ERROR db timeout after 5000ms from 10.0.0.7\n2026-03-02 09:14:09 INFO  retry 1 of 3, timeouts so far: 1\n2026-03-02 09:15:31 WARN"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 09:14:02 INFO  worker started, port=8080
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:14:09 INFO  retry 1 of 3, timeouts so far: 1
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
2026-03-02 09:15:40 ERROR disk full on /var/log
2026-03-02 09:16:02 INFO  mail sent to ops@example.com
";
let pattern = trex::parse(r#""ERROR" .*? "WARN""#).expect("valid pattern");
let found: Vec<&str> = trex::scan(&pattern, log.as_bytes()).iter().map(|s| &log[s.range()]).collect();
assert_eq!(found.len(), 1);
assert_eq!(found[0].lines().count(), 3);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for m in trex.Pattern('"ERROR" .*? "WARN"', tokens=True).scan(log):
...     print(m.text)
ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:14:09 INFO  retry 1 of 3, timeouts so far: 1
2026-03-02 09:15:31 WARN
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch (New-TrexPattern '"ERROR" .*? "WARN"' -Tokens) -Path ./app.log | Format-Table LineNumber, Start, Length

LineNumber Start Length
---------- ----- ------
         2    72    127
```
{{< /tab >}}
{{< /tabs >}}

The first command finds no line, because no single line has both words. Its message names the option for the whole file.
The second command finds the text from the first `ERROR` to the next `WARN`. In Rust, Python and PowerShell, a search
always compares the whole text.

Many guides use `trex scan`. It prints the same matches as `trex --spans -t`, and it accepts only TREX patterns.

## Common mistakes

### A word is not found

A single word matches with the same letters and the same case. `error` does not find `ERROR` or
`errors`. Add `-i` to ignore case, and use a regular expression for other endings:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex error app.log

$ trex -i error app.log
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:15:40 ERROR disk full on /var/log

$ trex 'timeouts?' app.log
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:14:09 INFO  retry 1 of 3, timeouts so far: 1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 09:14:02 INFO  worker started, port=8080
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:14:09 INFO  retry 1 of 3, timeouts so far: 1
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
2026-03-02 09:15:40 ERROR disk full on /var/log
2026-03-02 09:16:02 INFO  mail sent to ops@example.com
";
let count = |pattern: &str| {
    let pattern = trex::parse_bytes(pattern).expect("valid pattern");
    trex::scan(&pattern, log.as_bytes()).len()
};
assert_eq!(count(r"\berror\b"), 0);
assert_eq!(count(r"(?i)\berror\b"), 2);
assert_eq!(count("timeouts?"), 2);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> list(trex.Pattern('"error"').grep(log))
[]
>>> [line.number for line in trex.Pattern(r"(?i)\berror\b").grep(log)]
[2, 5]
>>> [line.number for line in trex.Pattern("timeouts?").grep(log)]
[2, 3]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./app.log | Where-Object { Test-TrexMatch '"error"' $_ }

PS> Get-Content -Path ./app.log | Where-Object { Test-TrexMatch '(?i)\berror\b' $_ }
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:15:40 ERROR disk full on /var/log

PS> Get-Content -Path ./app.log | Where-Object { Test-TrexMatch 'timeouts?' $_ }
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:14:09 INFO  retry 1 of 3, timeouts so far: 1
```
{{< /tab >}}
{{< /tabs >}}

### Every line has a match

`@novel` matches a value that is not in the text before it. This pattern looks for the first line of each level. The
default command compares one line at a time, so each level is new on every line. Its message names the option for the
whole file:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -c '@novel ["INFO" "ERROR" "WARN"]' app.log
trex: each line is read alone here, and @novel depends on other lines; to read whole files, give --spans
6

$ trex --spans '@novel ["INFO" "ERROR" "WARN"]' app.log -H
app.log:1:21: "INFO"
app.log:2:21: "ERROR"
app.log:4:21: "WARN"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 09:14:02 INFO  worker started, port=8080
2026-03-02 09:14:07 ERROR db timeout after 5000ms from 10.0.0.7
2026-03-02 09:14:09 INFO  retry 1 of 3, timeouts so far: 1
2026-03-02 09:15:31 WARN  slow query 812ms from 10.0.0.77
2026-03-02 09:15:40 ERROR disk full on /var/log
2026-03-02 09:16:02 INFO  mail sent to ops@example.com
";
let first = trex::parse(r#"@novel ["INFO" "ERROR" "WARN"]"#).expect("valid pattern");
let found: Vec<&str> = trex::scan(&first, log.as_bytes()).iter().map(|s| &log[s.range()]).collect();
assert_eq!(found, ["INFO", "ERROR", "WARN"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern('@novel ["INFO" "ERROR" "WARN"]').scan(log)]
['INFO', 'ERROR', 'WARN']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@novel ["INFO" "ERROR" "WARN"]' -Path ./app.log | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         1 INFO
         2 ERROR
         4 WARN
```
{{< /tab >}}
{{< /tabs >}}

### The pattern has a mistake

TREX searches for the text as you typed it. If the file does not have it either, TREX prints the pattern, and `^` below
it marks the position of the mistake. Here the `}` is missing:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\R{>1s' app.log
trex: '\R{>1s' is not a valid pattern of either kind, so this searches for the text as typed; -F does so without this message
trex: the text is not here either; pattern error at byte 6: expected '}' to close the condition
  \R{>1s
        ^
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let error = trex::parse(r"\R{>1s").expect_err("a missing bracket");
assert_eq!((error.pos, error.msg.as_str()), (6, "expected '}' to close the condition"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> try:
...     trex.Pattern(r"\R{>1s")
... except ValueError as error:
...     print(error)
pattern error at byte 6: expected '}' to close the condition
To find this text itself, put it in quotes: "\\R{>1s"
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> try { New-TrexPattern '\R{>1s' } catch { $_.Exception.Message }
pattern error at byte 6 of '\R{>1s': expected '}' to close the condition
To find this text itself, put it in quotes: "\\R{>1s"
```
{{< /tab >}}
{{< /tabs >}}

Python and PowerShell do not search for the text itself. Their message has the pattern that finds it.

For a wrong name, the message has the right one: `unknown name \{emial}; did you mean \{email}?`

### The word is also the name of a command

`trex scan app.log` starts the `scan` command. Write `-e` before the pattern to search for the word:
`trex -e scan app.log`.

### The shell changes the pattern

A shell gives special meanings to characters such as `$`, `*`, `|` and `"`. Quotes around the pattern
prevent that, and each shell has its own way to write them:

| Shell | What to type |
|---|---|
| Bash, zsh and PowerShell 7 | `trex '"10.0.0.7"' app.log` |
| Windows PowerShell 5.1 | `trex '\"10.0.0.7\"' app.log` |
| Command Prompt | `trex "\"10.0.0.7\"" app.log` |

Git Bash on Windows changes a pattern between slashes into a file path. Use `trex -i error` there in
place of `trex '/error/i'`.

## Next steps

- [Search a folder of files](../search-a-folder-of-files/) shows how to choose which files are searched.
- [Extract fields](../../pull-out-data/extract-fields/) shows how to save parts of a match under a name.
- [Find unusual values](../../find-what-looks-wrong/find-unusual-values/) shows more conditions on numbers.
- [The command reference](../../../reference/cli/) lists every option.

---
title: How-to guides
linkTitle: How-To
weight: 2
---

Each guide solves one task, with a real file and a command that you can copy. Most guides show the command line, Rust,
Python and PowerShell. If you have not used TREX before, start with the [tutorial](../tutorial/).

## Start with the default command

`trex PATTERN FILE` is the command for most searches. The pattern can be a word, a piece of text, a regular expression
or a kind of value, and TREX recognizes which one it is:

```console
$ cat server.log
2026-03-02 08:00:01 INFO 10.0.0.7 logged in
2026-03-02 08:00:09 ERROR 10.0.0.12 login failed after 1450ms
2026-03-02 08:01:30 INFO 10.0.0.7 logged out
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex failed server.log
2026-03-02 08:00:09 ERROR 10.0.0.12 login failed after 1450ms

$ trex 'logged (in|out)' server.log
2026-03-02 08:00:01 INFO 10.0.0.7 logged in
2026-03-02 08:01:30 INFO 10.0.0.7 logged out

$ trex '\R{>1s}' server.log
2026-03-02 08:00:09 ERROR 10.0.0.12 login failed after 1450ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02 08:00:01 INFO 10.0.0.7 logged in
2026-03-02 08:00:09 ERROR 10.0.0.12 login failed after 1450ms
2026-03-02 08:01:30 INFO 10.0.0.7 logged out
";
let failed = trex::parse(r#""failed""#).expect("valid pattern");
assert_eq!(trex::scan(&failed, log.as_bytes()).len(), 1);
let logged = trex::parse_bytes("logged (in|out)").expect("valid pattern");
assert_eq!(trex::scan(&logged, log.as_bytes()).len(), 2);
let slow = trex::parse(r"\R{>1s}").expect("valid pattern");
assert_eq!(trex::scan(&slow, log.as_bytes()).len(), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = open("server.log").read()
>>> for pattern in ['"failed"', "logged (in|out)", r"\R{>1s}"]:
...     print([m.text for m in trex.Pattern(pattern).scan(log)])
['failed']
['logged in', 'logged out']
['1450ms']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"failed"' -Path ./server.log -Raw
failed

PS> Select-TrexMatch 'logged (in|out)' -Path ./server.log -Raw
logged in
logged out

PS> Select-TrexMatch '\R{>1s}' -Path ./server.log -Raw
1450ms
```
{{< /tab >}}
{{< /tabs >}}

`failed` is a word, `logged (in|out)` is a regular expression, and `\R{>1s}` is a duration of more than one second.
[Search with the default command](search-files/the-default-command/) explains this in detail.

## The groups

| Guides | Use them for |
|---|---|
| [Search files](search-files/) | Finding text and values in files, folders and running programs. |
| [Pull out data](pull-out-data/) | Taking values out of text, and making a table or JSON from them. |
| [Work with logs](work-with-logs/) | Summarizing a log, counting its lines, finding its errors and masking private data. |
| [Find what looks wrong](find-what-looks-wrong/) | Finding unusual values and unexpected text when you have no exact text to search for. |
| [Read and change code](read-and-change-code/) | Finding calls and blocks, renaming across files, and checking code with rules. |
| [Teach TREX your formats](teach-trex-your-formats/) | Giving your own ticket numbers, codes and log lines a name in patterns. |
| [Grammars, words and compression](grammars-words-and-compression/) | Checking text against a grammar, and splitting words. |
| [Identify and read other files](identify-and-read-other-files/) | Reading archives, programs, databases and binary files, and comparing two files. |

## Find a guide by your question

| Your question | Guide |
|---|---|
| Which lines have a value above a limit? | [Filter by value](pull-out-data/filter-by-value/) |
| What is in this log? | [Summarize a log](work-with-logs/summarize-a-log/) |
| Which address appears most often? | [Count and rank matches](work-with-logs/count-and-rank-matches/) |
| How do I get a pattern without writing it? | [Build a pattern from an example](pull-out-data/build-a-pattern-from-an-example/) |
| How do I hide private data before I share a file? | [Mask private data](work-with-logs/mask-private-data/) |
| How do I change a name in many files? | [Rename across files](read-and-change-code/rename-across-files/) |
| Why does my pattern not match? | [See why a pattern matched](teach-trex-your-formats/see-why-a-pattern-matched/) |
| What kind of file is this? | [Identify an unknown file](identify-and-read-other-files/identify-an-unknown-file/) |

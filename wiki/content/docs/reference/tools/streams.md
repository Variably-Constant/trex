---
title: Streams
linkTitle: Streams
weight: 2
---

A stream scanner searches data that arrives in pieces, for example from a network connection. A piece can end inside a
value. All matches together are the same as in one search of the whole data:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ printf 'mail bob@x.com\nand ann@y.org now\nthen ted@z.net\n' | trex scan '\E'
[5..14] "bob@x.com"
[19..28] "ann@y.org"
[38..47] "ted@z.net"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut scan = trex::StreamScanner::new(trex::parse(r"\E").expect("valid pattern"));
scan.push(b"mail bob@x.com\nand ann@y.");
let first: Vec<_> = scan.drain_committed().iter().map(|m| m.range()).collect();
scan.push(b"org now\nthen ted@z.net");
let second: Vec<_> = scan.drain_committed().iter().map(|m| m.range()).collect();
let last: Vec<_> = scan.finish().iter().map(|m| m.range()).collect();
assert_eq!((first, second, last), (vec![5..14], vec![19..28], vec![38..47]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> scan = trex.StreamScanner(trex.Pattern(r"\E"))
>>> scan.push(b"mail bob@x.com\nand ann@y.")
[(5, 14)]
>>> scan.push(b"org now\nthen ted@z.net")
[(19, 28)]
>>> scan.finish()
[(38, 47)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $scan = New-TrexStreamScanner '\E'
PS> $scan.Push("mail bob@x.com`nand ann@y.")

Start Length Text      Pattern
----- ------ ----      -------
    5      9 bob@x.com

PS> $scan.Push("org now`nthen ted@z.net")

Start Length Text      Pattern
----- ------ ----      -------
   19      9 ann@y.org

PS> $scan.Finish()

Start Length Text      Pattern
----- ------ ----      -------
   38      9 ted@z.net
```
{{< /tab >}}
{{< /tabs >}}

The address `ann@y.org` is cut in two, and the scanner finds it after the second piece. The places count from the start of
the stream.

| Step | Rust | Python | PowerShell |
|---|---|---|---|
| Give a piece | `scan.push(piece)` | `scan.push(piece)` | `$scan.Push(piece)` |
| Get the matches | `scan.drain_committed()` | They are the result of `push`. | They are the result of `Push`. |
| End the stream and get the last matches | `scan.finish()` | `scan.finish()` | `$scan.Finish()` |

On the command line, `trex scan` reads its standard input in this way. `--chunk-size N` also reads a file in pieces of N
bytes.

## When a match appears

A match appears when no later data can change it:

| Pattern | When its matches appear |
|---|---|
| A fixed number of tokens, such as `\T \W \R` | At the end of the line. |
| A search for bytes, such as `(?bytes:[a-z]+)` | After the next line. |
| A repetition without a limit, such as `\W+ \R` | When the repetition cannot continue. This is often on a later line. |
| A condition on the text around it: `~(...)`, `~<(...)` | At the end of the data. |
| A pair of brackets or a supertoken, such as `\B(.*)` or `\{assign}` | At the end of the data. |
| A comparison with the whole text, such as `@echoed` or `@seam` | At the end of the data. |

For a match that appears at the end, the scanner keeps all data in memory. `trex scan` then prints how many bytes it kept.

## Several patterns

One scanner can search for several patterns. Each match has the number of its pattern:

```console
$ cat pair.trex
\E
\I
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ printf 'from 10.0.0.1 to bob@x.com\n' | trex scan --patterns pair.trex
[5..13] "10.0.0.1"  pattern: 2
[17..26] "bob@x.com"  pattern: 1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let set = trex::PatternSet::new(vec![trex::parse(r"\E").expect("valid"), trex::parse(r"\I").expect("valid")]);
let mut scan = trex::StreamScanner::over_set(set);
scan.push(b"from 10.0.0.1 to bob@");
scan.push(b"x.com");
let found: Vec<(usize, usize)> = scan.finish_with_members().iter().map(|(number, m)| (*number, m.start())).collect();
assert_eq!(found, [(1, 5), (0, 17)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> scan = trex.StreamScanner(trex.PatternSet([r"\E", r"\I"]))
>>> scan.push(b"from 10.0.0.1 to bob@") + scan.push(b"x.com") + scan.finish()
[(1, 5, 13), (0, 17, 26)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $scan = New-TrexStreamScanner '\E', '\I'
PS> @($scan.Push('from 10.0.0.1 to bob@')) + @($scan.Push('x.com')) + @($scan.Finish()) | Select-Object Pattern, Start, Text

Pattern Start Text
------- ----- ----
\I          5 10.0.0.1
\E         17 bob@x.com
```
{{< /tab >}}
{{< /tabs >}}

The command line counts the patterns from 1, and Rust and Python count them from 0. PowerShell prints the pattern itself.

The guide [Search a live stream](../../../how-to/search-files/search-a-live-stream/) follows a log file while it grows.

---
title: Color and statistics
linkTitle: Color and statistics
weight: 7
---

## Color

TREX uses colors when it prints to a terminal, and none when it prints to a file or a pipe. These options change that:

| Command line | PowerShell | Effect |
|---|---|---|
| `--color=auto` | | Uses colors in a terminal. This is the default. |
| `--color=always` | `-Color` | Always uses colors. |
| `--color=never` | `-ColorDepth None` | Never uses colors. |
| `--color=16`, `--color=256`, `--color=truecolor` | `-ColorDepth` | Uses this number of colors. |
| `--colors SPEC` | `-Colors SPEC` | Changes a color. Repeat it for more changes. |

The last two rows are for `trex scan`, `trex head`, `trex tail` and `trex lines`. The default command has them only with `--spans`.
Some [environment variables](../../cli/environment-variables/) also change the colors.

### What has a color

| Part of the output | Color |
|---|---|
| The match | Bold red |
| The path | Magenta |
| The line and the column | Green |
| Separators | Cyan |

`trex scan` prints whole lines with `-A`, `-B`, `-C` and `--passthru`. The values in these lines also have colors, as in the
output of `trex lines -n`:

| Kinds | Color in a terminal with 16 colors |
|---|---|
| `ip`, `cidr`, `mac`, `url`, `email`, `phone` | Blue |
| `path`, `geo` | Cyan |
| `number`, `percent`, `bytesize`, `money`, `duration`, `quantity` | Yellow |
| `timestamp` | Green |
| `uuid`, `version`, `hexcolor`, `quoted` | Magenta |
| `creditcard`, `jwt`, `base64`, `hash`, `hex` | Red, underlined |

With 256 colors or more, each kind has its own color. Words, brackets and spaces have no color.

### Change a color

| Value of `--colors` | Effect |
|---|---|
| `match:fg:red` | The color of the text of a match. |
| `path:bg:#202020` | The color behind the path. |
| `line:style:bold` | The style of the line number. |
| `separator:none` | No color for separators. |
| `kind:ip:fg:cyan` | The color of one kind of value. |
| `kind:*:none` | No colors for values. |
| `capture:NAME:fg:green` | The color of a saved name. |

The parts are `match`, `path`, `line`, `column` and `separator`. The environment variable `TREX_KIND_COLOR` chooses which
tokens have a color: `none`, `values` or `all`. `--colors` takes priority over it.

## Statistics

With `trex scan`, `--stats` prints numbers about the search after the matches. `--stats=line` prints them in one line. The default
command has both options only with `--spans`.

```console
$ cat access.log
10.0.0.5 GET /index.html 200 5120
10.0.0.7 GET /login 302 0
10.0.1.9 GET /missing 404 312
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\N{>=1000}' access.log --stats
[29..33] "5120"

1 matches
1 matched lines
1 files contained matches
1 files searched
16 bytes printed
90 bytes searched
0.000309 seconds spent searching
0.000948 seconds
15 tokens lexed
0.000028 seconds spent lexing
0.000281 seconds spent matching
1 files answered by one serial sweep of the stream
1 files answered by the single-pass engine over a whole lex
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::LineIndex;
use trex::stats::{Counting, ScanStats};

let log = b"10.0.0.5 GET /index.html 200 5120\n10.0.0.7 GET /login 302 0\n";
let pattern = trex::parse(r"\I").expect("valid pattern");
let mut stats = ScanStats::default();
let counting = Counting::start();
let found = trex::captures(&pattern, log, &trex::scan(&pattern, log));
counting.finish(&mut stats);
stats.count(&LineIndex::new(log), log.len(), &found);
assert_eq!((stats.matches, stats.matched_lines, stats.bytes_searched), (2, 2, 60));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> found = trex.Pattern(r"\I").scan(open("access.log").read())
>>> stats = trex.scan_stats()
>>> stats.matches, stats.matched_lines, stats.bytes_searched
(3, 3, 90)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\I' -Path ./access.log -Stats | Select-Object -Last 1 | Format-List Matches, MatchedLines, FilesSearched, BytesSearched

Matches       : 3
MatchedLines  : 3
FilesSearched : 1
BytesSearched : 90
```
{{< /tab >}}
{{< /tabs >}}

| Line | Meaning |
|---|---|
| `matches`, `matched lines` | The number of matches, and of lines with a match. |
| `files contained matches`, `files searched` | The number of files. |
| `bytes printed`, `bytes searched` | The size of the output, and of the input. |
| `seconds spent searching`, `seconds` | The time of the search, and of the whole command. |
| `tokens lexed` | The number of tokens that TREX read. It is 0 if the search did not need tokens. |
| `seconds spent lexing`, `seconds spent matching` | The time to read tokens, and the rest of the search time. |
| `files answered by ...` | The method of the search, with the number of files. |

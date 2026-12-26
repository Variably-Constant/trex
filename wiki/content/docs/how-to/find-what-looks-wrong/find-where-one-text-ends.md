---
title: Find where one text ends and another begins
linkTitle: Find where one text ends
weight: 5
aliases:
  - /docs/how-to/find-where-text-reads-two-ways/
---

A script joins two files into one by mistake, or a report has a table after its sentences. This guide
finds the place where the first part ends, and extracts the second part. The search needs no information
about the two texts.

## Two files in one

```console
$ cat joined.txt
Release notes for version 4.2

This version is faster when a folder has many files, and it fixes the crash on an empty
folder. Update it on every server before the end of the week.

[server]
host = 10.0.0.5
port = 8080
timeout = 30
retries = 5

[cache]
size = 512
ttl = 300
```

The first part is a release note, and the second is a settings file. The task is to get the settings
alone.

## Searching for the first line is not enough

The second part starts with `[server]`, so a search for it works on this file. Another file can start
with a different line, and then the search finds nothing.

## Find the place where the text changes

`trex observe --contested` lists the places where the text before a place and the text after it are
different in kind:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex observe joined.txt --contested --contested-threshold 0.4
trex observe: 274 bytes, 1 contested point(s)
  peak observer-dependence: 0.51 at byte 173
  contested points (1):
    @   173  ... end of the week.  [serv...
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::observation::{ObservationConfig, analyze_with};

let text = "Release notes for version 4.2

This version is faster when a folder has many files, and it fixes the crash on an empty
folder. Update it on every server before the end of the week.

[server]
host = 10.0.0.5
port = 8080
timeout = 30
retries = 5

[cache]
size = 512
ttl = 300
";
let cfg = ObservationConfig { contested_threshold: 0.4, ..ObservationConfig::default() };
assert_eq!(analyze_with(text.as_bytes(), &cfg).contested, [173]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex, trex.axes
>>> text = open("joined.txt").read()
>>> r = trex.axes.observation(text, contested_threshold=0.4)
>>> [(c.offset, round(c.disagreement, 2)) for c in r.contested]
[(173, 0.51)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexObservation -Path ./joined.txt -ContestedThreshold 0.4).Contested | Format-Table Offset, Disagreement

Offset Disagreement
------ ------------
   173         0.51
```
{{< /tab >}}
{{< /tabs >}}

The output calls such a place a contested point. There is one here, 173 bytes from the start of the
file. It is in the last line of the release note, nine characters before `[server]`.

### How TREX finds the place

At every character, TREX takes the 32 characters before it and the 32 characters after it. It puts
them in five groups: letters, digits, spaces, symbols, and bytes that are not text. Then it measures
how evenly the five groups are mixed. The measure is 0 when all characters are in one group and 1 when
every group is equally large.

| Place | Before it | After it | Difference |
|---|---|---|---|
| Byte 100, inside the release note | 0.4 | 0.35 | 0.05 |
| Byte 173, at the end of the note | 0.3 | 0.8 | 0.5 |

Sentences are almost all letters and spaces, so their number is low. Settings have letters, digits
and symbols together, so their number is high. The two sides differ only where the text changes.

## Extract the second part

`@ambiguous>0.4` finds the same place in a pattern. The rest of the pattern continues to the end of that
line, and saves everything after it:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@ambiguous>0.4 .*? $ . (.*):rest' joined.txt --format '${rest}'
[server]
host = 10.0.0.5
port = 8080
timeout = 30
retries = 5

[cache]
size = 512
ttl = 300
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "Release notes for version 4.2

This version is faster when a folder has many files, and it fixes the crash on an empty
folder. Update it on every server before the end of the week.

[server]
host = 10.0.0.5
port = 8080
timeout = 30
retries = 5

[cache]
size = 512
ttl = 300
";
let pat = trex::parse(r"@ambiguous>0.4 .*? $ . (.*):rest").expect("valid pattern");
let found = trex::captures(&pat, text.as_bytes(), &trex::scan(&pat, text.as_bytes()));
let rest = found[0].group("rest", text.as_bytes()).expect("the second part");
assert!(rest.starts_with(b"[server]\nhost = 10.0.0.5\n"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> found = trex.Pattern(r"@ambiguous>0.4 .*? $ . (.*):rest").scan(text)
>>> found[0]["rest"].splitlines()[:3]
['[server]', 'host = 10.0.0.5', 'port = 8080']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@ambiguous>0.4 .*? $ . (.*):rest' -Path ./joined.txt -Format '${rest}'
[server]
host = 10.0.0.5
port = 8080
timeout = 30
retries = 5

[cache]
size = 512
ttl = 300
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `@ambiguous>0.4` | Matches at a place where the two sides differ by more than 0.4. It matches no text itself. |
| `.*?` | Matches the tokens after the place, as few as possible. |
| `$ .` | Matches the last token of the line. In a TREX pattern, `$` comes before that token. |
| `(.*):rest` | Matches everything after the line and saves it under the name `rest`. |
| `${rest}` | Prints only the saved text. |

The place can be a few characters before the real change. The pattern continues to the end of the line,
so the result is still exact.

## A second example: the table in a report

This report has two sentences and then a table with no header. Its rows have a different form from
the settings above:

```console
$ cat report.txt
Disk check on db-01, run every night at two in the morning by the backup account.
The disk that keeps the logs is filling up, and the other two have enough room.
/dev/sda1 50G 21G 27G 44% /
/dev/sdb1 200G 188G 2.1G 99% /var/log
/dev/sdc1 500G 120G 355G 26% /srv
```

The same pattern extracts the table:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@ambiguous>0.4 .*? $ . (.*):rest' report.txt --format '${rest}'
/dev/sda1 50G 21G 27G 44% /
/dev/sdb1 200G 188G 2.1G 99% /var/log
/dev/sdc1 500G 120G 355G 26% /srv
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let report = b"Disk check on db-01, run every night at two in the morning by the backup account.
The disk that keeps the logs is filling up, and the other two have enough room.
/dev/sda1 50G 21G 27G 44% /
/dev/sdb1 200G 188G 2.1G 99% /var/log
/dev/sdc1 500G 120G 355G 26% /srv
";
let pat = trex::parse(r"@ambiguous>0.4 .*? $ . (.*):rest").expect("valid pattern");
let found = trex::captures(&pat, report, &trex::scan(&pat, report));
let table = found[0].group("rest", report).expect("the table");
assert!(table.starts_with(b"/dev/sda1 50G 21G"));
assert_eq!(table.split(|&byte| byte == b'\n').filter(|row| !row.is_empty()).count(), 3);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> found = trex.Pattern(r"@ambiguous>0.4 .*? $ . (.*):rest").scan(open("report.txt").read())
>>> found[0]["rest"].splitlines()
['/dev/sda1 50G 21G 27G 44% /', '/dev/sdb1 200G 188G 2.1G 99% /var/log', '/dev/sdc1 500G 120G 355G 26% /srv']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@ambiguous>0.4 .*? $ . (.*):rest' -Path ./report.txt -Format '${rest}'
/dev/sda1 50G 21G 27G 44% /
/dev/sdb1 200G 188G 2.1G 99% /var/log
/dev/sdc1 500G 120G 355G 26% /srv
```
{{< /tab >}}
{{< /tabs >}}

## Choose the threshold

The threshold is the smallest difference that is listed. A lower one lists more places:

| Threshold | Places in `joined.txt` |
|---|---|
| 0.2 | 8 |
| 0.3 | 5 |
| 0.4 | 1 |
| 0.5 | 1 |
| 0.6 | 0 |

Start with 0.4. If no place is listed, try 0.3. If places inside one of the texts are listed, try 0.5.
At 0.2 the list for this file includes the version number in the first line, because digits next to
words are a small change too.

## Common mistakes

### The two parts are the same kind of text

TREX compares groups of characters, and not words. An English letter followed by a French one has the
same mix of letters and spaces from start to end, so TREX lists no place.

### The second part is very short

Each side is 32 characters long. A part that is much shorter, such as `id=7;` after a long sentence,
does not change the mix enough. Search for its text.

### The second part is in the middle

A part with text before and after it has two places, one at each end. The pattern above then also
saves the text after the part. To print only the lines in the middle, use the search in
[Find code or data inside text](../find-code-inside-text/).

## Next steps

- [Find code or data inside text](../find-code-inside-text/) to name the kind of each part.
- [Find tables](../../pull-out-data/find-tables/) to read the rows and columns of a table.
- [The observation axis](../../../reference/axes/observation/) for every reading and option.

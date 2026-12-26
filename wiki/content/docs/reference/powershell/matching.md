---
title: Matching
linkTitle: Matching
weight: 10
---

These cmdlets find text and files. The examples use this log:

```console
$ cat server.log
2026-03-02 08:00:01 INFO 10.0.0.7 loaded in 120ms
2026-03-02 08:00:09 ERROR 10.0.0.12 failed after 1450ms
2026-03-02 08:01:30 INFO 10.0.0.7 loaded in 2100ms
```

## Select-TrexMatch

Finds each match of a pattern, and returns a [Match](../types/matches-and-files/#match) object for it:

```powershell
PS> Select-TrexMatch '\R{>1s}' -Path ./server.log | Format-Table LineNumber, Column, Text

LineNumber Column Text
---------- ------ ----
         2     50 1450ms
         3     45 2100ms

PS> Select-TrexMatch '\R{>1s}' -Path ./server.log -Format 'line ${line} took ${0}'
line 2 took 1450ms
line 3 took 2100ms
```

It has the parameters for [text](../common-parameters/#text), [files](../common-parameters/#files),
[files in a folder](../common-parameters/#files-in-a-folder), [a part of a text](../common-parameters/#a-part-of-a-text),
[bytes](../common-parameters/#bytes), [names](../common-parameters/#names) and [jobs](../common-parameters/#jobs).

### Which matches it finds

| Parameter | Effect |
|---|---|
| `-Pattern` | The pattern, or a list of patterns. A pattern is a text or an object from [New-TrexPattern](#new-trexpattern). |
| `-MaxCount 5` | Returns at most five matches from each file. |
| `-List` | Returns only the first match of each file. |
| `-SingleMatch` | Returns only the first match of each pattern, if there are several patterns. |
| `-NotMatch` | Returns the lines without a match. |
| `-WholeLine` | Returns only the matches that are a whole line. |
| `-PerString` | Searches each string from the pipeline alone, and not all strings as one text. |
| `-RequireMatch` | Writes an error if nothing matches. |

### What it returns

| Parameter | Result |
|---|---|
| `-Raw` | The text of each match. |
| `-Format` | A line for each match, from a [report template](../../matching/report-templates/). |
| `-Quiet` | `$true` if there is a match, and `$false` if not. |
| `-Count` | The number of lines with a match, for each file. |
| `-CountMatches` | The number of matches, for each file. |
| `-FilesWithMatches` | The names of the files with a match. |
| `-FilesWithoutMatch` | The names of the files without a match. |
| `-Context 2` | Adds two lines before and two lines after each match, in `PreContext` and `PostContext`. |
| `-LongestEnd` | Adds the end of the longest possible match. |
| `-Explain` | Adds the [reason](../../matching/explanations/) for each match, in `Explanation`. |
| `-Stats` | Adds an object with the number of matches and files, and the time. |
| `-Passthru` | All lines, with the matches in color. |

`-Context 1, 3` adds one line before the match and three after it. `-Context paragraph` adds the rest of the paragraph.

These parameters return the same text as the command line:

| Parameter | Result |
|---|---|
| `-Json` | The matches in JSON. |
| `-ValueSpelling` | How `-Json` writes numbers: `Exact`, `Natural` or `Tagged`. |
| `-DurationUnit` | How `-Json` writes durations: `Nanoseconds`, `Milliseconds` or `Seconds`. |
| `-Color` | The report in color. |
| `-ColorDepth` | The number of colors: `None`, `Ansi16`, `Ansi256` or `TrueColor`. |
| `-Colors` | Your own colors, such as `match:fg:red`. |

### How it runs

| Parameter | Effect |
|---|---|
| `-Follow` | Waits for new lines at the end of the file. The second name is `-Wait`. |
| `-KeepCount` | With `-Follow` and `-MaxCount`, continues the count if the file is replaced. |
| `-Index` | Makes an [index](#new-trexindex) of the folder during the search. |
| `-NoIndex` | Does not use an index. |
| `-Backend Gpu` | Uses the [GPU](../../../how-to/search-files/choose-cpu-or-gpu/). The other values are `Cpu` and `Auto`. |
| `-DualGrain`, `-ChunkSize` | Other ways to run the search. They find the same matches. |
| `-RecordStart` | For `-Count` and `-Context`: a pattern for the start of each record. |
| `-RecordSpan` | For `-Count` and `-Context`: a pattern for the whole record. |

In a log with [entries of several lines](../../records/log-entries/), `-Context`, `-NotMatch` and `-Count` use whole entries.

## Test-TrexMatch

Returns `$true` if a pattern matches, and `$false` if not:

```powershell
PS> Test-TrexMatch '\R{>1s}' 'took 1450ms'
True

PS> Get-Content -Path ./server.log | Where-Object { Test-TrexMatch '\R{>2s}' $_ }
2026-03-02 08:01:30 INFO 10.0.0.7 loaded in 2100ms
```

`-Pattern` is the pattern, or a list of patterns. The cmdlet also has the parameters for [text](../common-parameters/#text), for
[files](../common-parameters/#files) without `-LiteralPath`, for [a part of a text](../common-parameters/#a-part-of-a-text), for
[bytes](../common-parameters/#bytes) and for [names](../common-parameters/#names).

## Get-TrexLine

Returns the first lines, the last lines or a range of lines, each with its number:

```powershell
PS> Get-TrexLine -Path ./server.log -Tail 2 | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         2 2026-03-02 08:00:09 ERROR 10.0.0.12 failed after 1450ms
         3 2026-03-02 08:01:30 INFO 10.0.0.7 loaded in 2100ms

PS> Get-TrexLine -Path ./server.log -Lines 1..1 -Passthru
2026-03-02 08:00:01 INFO 10.0.0.7 loaded in 120ms
```

| Parameter | Effect |
|---|---|
| `-Passthru` | Returns strings, and not [Line](../types/matches-and-files/#line) objects. |
| `-Follow` | Waits for new lines at the end of the file. |

It also has the parameters for [text](../common-parameters/#text), [files](../common-parameters/#files),
[a part of a text](../common-parameters/#a-part-of-a-text), and `-Hidden`, `-NoIgnore`, `-Binary` and `-NoOpen` for
[files in a folder](../common-parameters/#files-in-a-folder).

## New-TrexPattern

Makes a pattern object. TREX then reads the pattern only once, and the object has methods for your own scripts:

```powershell
PS> $slow = New-TrexPattern '\R{>1s}:took'
PS> $slow.IsMatch('took 1450ms')
True

PS> $slow.Replace('took 1450ms', '[${took}]')
took [1450ms]

PS> $slow.Reading
tokens
```

| Parameter | Effect |
|---|---|
| `-Pattern` | The text of the pattern. |
| `-Tokens` | Always reads it as a TREX pattern. |

It also has `-Library`, and `-Bytes` and `-Decode` for [bytes](../common-parameters/#bytes).

| Method | Result |
|---|---|
| `IsMatch(text)` | `$true` if the pattern matches. |
| `Find(text)` | The first match, or `$null`. |
| `FindAll(text)` | All matches. |
| `Replace(text, template)` | The text with each match replaced. |
| `Split(text)` | The parts of the text between the matches. |

The methods accept a string, a `byte[]` or an object from [New-TrexInput](#new-trexinput). `Reading` is `tokens` for a TREX
pattern and `bytes` for a regular expression, and `Reason` explains why.

## New-TrexInput

Keeps a text together with the results of its analysis. Use it if several cmdlets read the same text:

```powershell
PS> $log = New-TrexInput -Path ./server.log
PS> Select-TrexMatch '\R{>1s}' -Input $log -Raw
1450ms
2100ms

PS> (Measure-TrexClock -Input $log).Whole.LongestGapMs
81000

PS> $log.Dispose()
```

| Parameter | Effect |
|---|---|
| `-InputObject` | The text. |
| `-Path`, `-LiteralPath` | The file. TREX reads it once, and later changes to the file have no effect. |
| `-Map` | Reads the bytes of the file at each use. It accepts binary files, and positions count bytes. |

`Dispose()` frees the memory. `Kept` is the size of the results that TREX keeps, in bytes.

TREX also keeps a string of 2,048 characters or more that you use twice. For a file, use `-Path` or `Get-Content -Raw`. A file
that arrives line by line from the pipeline is much slower.

## Get-TrexFile

Lists the files that a search reads, without a search:

```powershell
PS> (Get-TrexFile -Path . -Include '*.log').Path | Split-Path -Leaf
server.log
```

`-Classify` adds the kind of text of each file, in `Texture`. The cmdlet also has the parameters for
[files](../common-parameters/#files), [files in a folder](../common-parameters/#files-in-a-folder) and
[results in parts](../common-parameters/#results-in-parts). Without `-Path`, it lists the current folder.

## Get-TrexFileType

Lists the names for `-FileType` and `-ExcludeFileType`, each with its file names. `-Name` accepts `*`:

```powershell
PS> Get-TrexFileType -Name 'py*' | Format-Table Name, Globs

Name   Globs
----   -----
py     {*.py, *.pyi}
python {*.py, *.pyi}
```

## New-TrexIndex

Makes an index of a folder. A later search of the folder then opens only the files that can have a match:

```powershell
PS> New-TrexIndex -Path . | Format-Table Files

Files
-----
    1
```

| Parameter | Effect |
|---|---|
| `-Path` | The folders. |
| `-Hidden`, `-NoIgnore`, `-Include` | Choose the [files in a folder](../common-parameters/#files-in-a-folder). |
| `-AsJob` | Runs in the [background](../common-parameters/#jobs). |

`Select-TrexMatch` uses the index without an option. [Indexes](../../tools/indexes/) describes when to make a new one.

## Get-TrexIndex

Returns the number of files in the index of a folder, and the name of the index file. `-Path` is the folder:

```powershell
PS> (Get-TrexIndex -Path .).Files
1
```

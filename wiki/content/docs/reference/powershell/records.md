---
title: Records and tokens
linkTitle: Records, tokens
weight: 40
---

These cmdlets show how TREX reads a text, find whole records, and make patterns from examples. The examples use this log:

```console
$ cat jobs.log
08:00:01 job 17 started
08:00:04 job 17 done in 3s
08:00:05 job 18 started
08:00:09 job 18 failed: no space
08:00:12 job 19 started
08:00:13 job 19 done in 1s
```

## Get-TrexToken

Lists the tokens of a text, each with its kind and its typed value:

```powershell
PS> Get-TrexToken 'job 17 done in 3s' | Format-Table Start, Text, Kind, Value

Start Text Kind     Value
----- ---- ----     -----
    0 job  word
    4 17   number   17
    7 done word
   12 in   word
   15 3s   duration 00:00:03
```

| Parameter | Effect |
|---|---|
| `-IncludeWhitespace` | Also lists the spaces and line ends. |
| `-Supertokens` | Lists the supertokens. A supertoken is a group of tokens that TREX reads as one unit, such as a call. |
| `-Lens compress` | Reads the file through a [lens](../../records/lenses/). |

It also has `-Path` for [files](../common-parameters/#files), `-Binary` for
[files in a folder](../common-parameters/#files-in-a-folder), and the parameters for [text](../common-parameters/#text),
[results in parts](../common-parameters/#results-in-parts) and [names](../common-parameters/#names) without `-PatternFile`.

## Get-TrexDetection

Finds out what type a file or a text has. The strongest type is first:

```powershell
PS> (Get-TrexDetection -Path ./jobs.log).Types | Format-Table Name, What, Strength

Name What Strength
---- ---- --------
text text structure
```

`Regions` contains the parts of the input that have a type of their own. [Results](../../detection/results/) explains the strengths.

The cmdlet has the parameters for [text](../common-parameters/#text) and [jobs](../common-parameters/#jobs), `-Path` for
[files](../common-parameters/#files), and `-Hidden`, `-NoIgnore` and `-NoOpen` for
[files in a folder](../common-parameters/#files-in-a-folder).

## Get-TrexRecord

Splits a text into records, such as paragraphs. `-Record` names the [unit](../../records/record-units/), and the default is `line`:

```powershell
PS> Get-TrexRecord "one`n`ntwo and`nthree" -Record paragraph | Format-Table Start, Length

Start Length
----- ------
    0      3
    5     13
```

It also has the parameters for [text](../common-parameters/#text).

## Get-TrexRecordShape

Lists the different forms of the lines in a log. The parts that change are replaced by their kind:

```powershell
PS> Get-TrexRecordShape -Path ./jobs.log | Format-Table Count, Readable

Count Readable
----- --------
    3 <timestamp> job <number> started
    2 <timestamp> job <number> done in <duration>
    1 08:00:09 job 18 failed: no space
```

`Pattern` is a TREX pattern for each form.

| Parameter | Effect |
|---|---|
| `-Rare` | Returns only the rare forms. |
| `-Cut 5` | The limit for a rare form: a number of lines, a share such as `1%`, or `mean`. |
| `-Against ./old.log` | Compares with other files, and marks each new form in `Novel`. |
| `-Novel` | Returns only the new forms. |
| `-RecordStart` | A pattern for the start of each record. |
| `-RecordSpan` | A pattern for a whole record. |

It also has the parameters for [text](../common-parameters/#text), [files](../common-parameters/#files),
[a part of a text](../common-parameters/#a-part-of-a-text) and [names](../common-parameters/#names) without `-PatternFile`. For a
folder it has `-Hidden`, `-NoIgnore`, `-Binary` and `-NoOpen`.

[Summarize a log](../../../how-to/work-with-logs/summarize-a-log/) is a guide with these parameters.

## Find-TrexRecord

Finds the records that have certain patterns. This example finds jobs that neither started nor finished in this line:

```powershell
PS> Find-TrexRecord '"job"' -Not '"started"', '"done"' -Path ./jobs.log | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         4 08:00:09 job 18 failed: no space
```

| Parameter | Effect |
|---|---|
| `-Pattern` | The pattern, or a list of patterns. |
| `-Any` | A record must have at least one of the patterns. This is the default. |
| `-All` | A record must have all patterns. |
| `-None` | A record must have none of the patterns. |
| `-AtLeast 2` | A record must have at least two of the patterns. |
| `-Not` | More patterns that a record must not have. |
| `-MaxCount 5` | Returns at most five records from each file. |
| `-Record`, `-RecordStart`, `-RecordSpan` | The [unit](../../records/record-units/), or a pattern for its start or for the whole record. |

It also has the parameters for [text](../common-parameters/#text), [files](../common-parameters/#files),
[bytes](../common-parameters/#bytes), [results in parts](../common-parameters/#results-in-parts) and
[names](../common-parameters/#names) without `-PatternFile`.

## ConvertTo-TrexPattern

Makes a pattern from examples. `{name:text}` marks a value in an example, and the pattern then saves this value:

```powershell
PS> $built = ConvertTo-TrexPattern -Marked '{time:08:00:04} job {id:17} done in {took:3s}'
PS> $built.Pattern
^ (\T):time "job" (\N):id "done" "in" (\R):took ~<($ .)
```

Without marks, the result is a pattern for the whole text, as a string:

```powershell
PS> 'v1.2.3', 'v2.0.1' | ConvertTo-TrexPattern
\V
```

| Parameter | Effect |
|---|---|
| `-Example` | The examples. They can also come from the pipeline. |
| `-Marked` | Examples with marks. |
| `-MarksInLines` | Reads the marks in the examples of `-Example`. |
| `-Field @{ id = 17 }` | Marks a value by its text, wherever it is in the examples. |
| `-NotExample` | Texts that the pattern must not match. |
| `-Anchored` | The pattern must match a whole text. |
| `-Unanchored` | A pattern with marks can also match a part of a line. |
| `-NoMint` | Writes the kind of a word, and not a regular expression for its letters and digits. |
| `-MintShapes` | Writes such a regular expression as a name of its own, in `Declarations`. |

`-Library` gives the [names](../common-parameters/#names) for the pattern, but there is no `-PatternFile`.
[A pattern from examples](../../building-patterns/from-examples/) explains the results.

## ConvertFrom-TrexText

Makes an object from each line that fits a pattern. The saved values are its properties:

```powershell
PS> Get-Content -Path ./jobs.log | ConvertFrom-TrexText $built | Format-Table

time     id took
----     -- ----
08:00:04 17 3s
08:00:13 19 1s
```

| Parameter | Effect |
|---|---|
| `-Pattern` | A pattern from [ConvertTo-TrexPattern](#convertto-trexpattern), or any other pattern. |
| `-Marked` | Examples with marks. TREX makes the pattern from them and from all lines of the input. |
| `-Field`, `-NotExample`, `-NoMint`, `-MintShapes` | The same as in [ConvertTo-TrexPattern](#convertto-trexpattern). |

It also has the parameters for [text](../common-parameters/#text) and [names](../common-parameters/#names) without `-PatternFile`.

With a mark such as `{id*:17}`, a line with this value starts a new object, and the lines after it belong to the same object.
[Lists and records](../../building-patterns/lists-and-records/) describes these marks.

## ConvertTo-TrexLiteral

Makes a pattern that matches a text exactly. `-InputObject` is the text:

```powershell
PS> ConvertTo-TrexLiteral 'f(x) [1]'
"f" "(" "x" ")" "[" "1" "]"
```

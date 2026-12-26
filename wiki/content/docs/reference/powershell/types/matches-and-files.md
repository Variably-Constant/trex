---
title: Matches and files
linkTitle: Matches and files
weight: 1
---

These are the objects of the [matching](../../matching/) cmdlets and of the [stream scanner](../../streams/#new-trexstreamscanner).
The examples use this log:

```console
$ cat server.log
2026-03-02 08:00:01 INFO 10.0.0.7 loaded in 120ms
2026-03-02 08:00:09 ERROR 10.0.0.12 failed after 1450ms
2026-03-02 08:01:30 INFO 10.0.0.7 loaded in 2100ms
```

## Match

One match. `Select-TrexMatch` returns it, and also the methods `Find` and `FindAll` of a [Pattern](#pattern):

```powershell
PS> $found = Select-TrexMatch '\I:client \W+ \R{>1s}:took' -Path ./server.log | Select-Object -First 1
PS> $found | Format-List LineNumber, Column, Text, Captures

LineNumber : 2
Column     : 27
Text       : 10.0.0.12 failed after 1450ms
Captures   : {[client, 10.0.0.12], [took, 1450ms]}
```

| Property | Type | Contents |
|---|---|---|
| `Path` | `string` | The file. It is empty for text. |
| `LineNumber`, `Column` | `long` | The line and the column of the start. Both start at 1. |
| `Start`, `Length` | `long` | The [position](../../objects-and-values/#positions), in characters or in bytes. |
| `Text` | `string` | The text of the match. |
| `Captures` | Hash table | The text of each saved value, for example `$found.Captures.client`. |
| `Groups` | [Capture](#capture)`[]` | Each saved value with its kind and its typed value, sorted by name. |
| `Pattern` | `string` | The name of the pattern, if there are several. |

Some properties are `$null` or empty without a parameter:

| Property | Type | Parameter | Contents |
|---|---|---|---|
| `Bytes` | `byte[]` | `-Bytes` | The bytes of the match. |
| `LongestEnd` | `long` | `-LongestEnd` | The end of the longest possible match. |
| `PreContext`, `PostContext` | `string[]` | `-Context` | The lines before and after the match. |
| `Explanation` | [Explanation](#explanation) | `-Explain` | The reason for the match. |

## Capture

One saved value of a match, in `Groups`:

```powershell
PS> $found.Groups | Where-Object Name -eq took | Format-List Name, Text, Kind, Value, Start

Name  : took
Text  : 1450ms
Kind  : duration
Value : 00:00:01.4500000
Start : 99
```

| Property | Type | Contents |
|---|---|---|
| `Name` | `string` | The name in the pattern. |
| `Text` | `string` | The text. In a repetition, it is the last one. |
| `Items` | `string[]` | All texts of a value in a repetition. |
| `Kind` | `string` | The kind of token, such as `ip`. It is empty for several tokens. |
| `Value` | `object` | The typed value, or `$null`. See [the types of values](../../objects-and-values/#the-types-of-values). |
| `Start`, `Length` | `long` | The position in the file or text. |
| `Bytes` | `byte[]` | The bytes of the value, with `-Bytes`. |

## Group

One group from [Group-TrexMatch](../../grouping/#group-trexmatch):

| Property | Type | Contents |
|---|---|---|
| `Key` | `string` | The key of the group. |
| `Count` | `long` | The number of matches. |
| `Sum`, `Average`, `Minimum`, `Maximum` | Type of the value | The calculations that you chose. |
| `P50`, `P95` | Type of the value | One property for each number in `-Percentile`. |
| `Bytes` | `byte[]` | The bytes of the key, with `-Bytes`. |

If a calculation has several names, each property has the name in it, such as `Sum_took`.

## MatchCount

The result of `-Count` and `-CountMatches`:

| Property | Type | Contents |
|---|---|---|
| `Path` | `string` | The file. It is empty for text. |
| `Count` | `long` | The number of lines with a match, or of all matches. |

## Line

One line from [Get-TrexLine](../../matching/#get-trexline):

| Property | Type | Contents |
|---|---|---|
| `Path` | `string` | The file. It is empty for text. |
| `LineNumber` | `long` | The number of the line, from 1. |
| `Text` | `string` | The text without the line end. |
| `Bytes` | `byte[]` | The bytes, for a file from `New-TrexInput -Map`. |

## File

One file from [Get-TrexFile](../../matching/#get-trexfile):

| Property | Type | Contents |
|---|---|---|
| `Path` | `string` | The name of the file. |
| `Texture` | [RegionKind](../enumerations/) | What most of the file is, such as `Code`. It needs `-Classify` or `-Texture`. |
| `Period` | `int` | For a table, the number of tokens in a row. |

## FileType

One type from [Get-TrexFileType](../../matching/#get-trexfiletype). `Name` is the name for `-FileType`, and `Globs` has the file
names, such as `*.py`.

## IndexInfo

The index of a folder, from [New-TrexIndex](../../matching/#new-trexindex) and [Get-TrexIndex](../../matching/#get-trexindex):

| Property | Type | Contents |
|---|---|---|
| `Root` | `string` | The folder. |
| `Path` | `string` | The file with the index. |
| `Files` | `long` | The number of files in the index. |

## Pattern

A pattern object from [New-TrexPattern](../../matching/#new-trexpattern). That section lists its methods `IsMatch`, `Find`, `FindAll`,
`Replace` and `Split`.

| Property | Type | Contents |
|---|---|---|
| `Source` | `string` | The text of the pattern. |
| `CaptureNames` | `string[]` | The names of the saved values, in the order of the pattern. |
| `Reading` | `string` | `tokens` for a TREX pattern, and `bytes` for a regular expression. |
| `Reason` | `string` | Why TREX reads the pattern in this way. |

## Input

A text from [New-TrexInput](../../matching/#new-trexinput):

| Property | Type | Contents |
|---|---|---|
| `Bytes` | `long` | The size of the text. |
| `Kept` | `long` | The size of the results that TREX keeps for it, in bytes. |

## StreamScanner

A scanner from [New-TrexStreamScanner](../../streams/#new-trexstreamscanner). `Source` has its patterns.

| Method | Result |
|---|---|
| `Push(piece)` | The matches that later text cannot change. |
| `Finish()` | The other matches. The stream then ends. |

## StreamMatch

One match from a stream scanner:

| Property | Type | Contents |
|---|---|---|
| `Start`, `Length` | `long` | The position from the start of the stream. |
| `Text` | `string` | The text of the match. |
| `Pattern` | `string` | The pattern that matched, if there are several. |
| `Bytes` | `byte[]` | The bytes of the match, with `-Bytes`. |

## Explanation

The [reason for a match](../../../matching/explanations/), with `-Explain`:

```powershell
PS> $found = Select-TrexMatch '\R{>2s}' -Path ./server.log -Explain
PS> $found.Explanation.Tokens | Format-Table

Kind     Text
----     ----
duration 2100ms
```

| Property | Type | Contents |
|---|---|---|
| `Tokens` | [ExplainedToken](#explainedtoken)`[]` | The tokens of the match. |
| `Guards` | `string[]` | Extra tests, such as the check digit of a card number. |
| `Readings` | [Reading](#reading)`[]` | The values of the [axes](../../../axes/) in the pattern. |
| `Route` | `string` | The method that TREX used for the search. |

## ExplainedToken

One token of an explanation. `Kind` is its kind, and `Text` is its text.

## Reading

The value of an axis at one token:

| Property | Type | Contents |
|---|---|---|
| `Axis` | `string` | The axis. |
| `Text` | `string` | The token. |
| `Value` | `string` | The value that the pattern compared. |
| `Parts` | Hash table | Single values, if the axis has several. |

## ScanStats

The numbers from `Select-TrexMatch -Stats`:

| Property | Type | Contents |
|---|---|---|
| `Matches`, `MatchedLines` | `long` | The number of matches, and of lines with a match. |
| `FilesWithMatches`, `FilesSearched` | `long` | The number of files. Each string from the pipeline counts as one file. |
| `BytesSearched`, `TokensLexed` | `long` | The size of the text, and the number of its tokens. |
| `Elapsed`, `Searching` | `TimeSpan` | The whole time, and the time of the search. |
| `Lexing`, `Matching` | `TimeSpan` | The two parts of the search: dividing the text into tokens, and comparing them. |
| `DeviceBytes` | `long` | The number of bytes that the GPU searched. |
| `Routes` | [ScanRoute](#scanroute)`[]` | The methods that TREX used. |

## ScanRoute

One method of the search. `Rung` is its name, and `Inputs` is the number of files that it searched.

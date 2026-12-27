---
title: Common parameters
linkTitle: Common parameters
weight: 3
---

These parameters mean the same in every cmdlet that has them. The section of each cmdlet names its groups.

The examples use this folder:

```console
$ cat site/app.log
2026-03-02 08:00:01 INFO start
2026-03-02 08:00:09 ERROR login failed
2026-03-02 08:01:30 INFO login ok
2026-03-02 08:02:11 ERROR disk full
$ cat site/settings.py
RETRIES = 3
ERROR = "red"
```

## Text

| Parameter | Effect |
|---|---|
| `-InputObject` | The text. You can also write it after the pattern, without the name of the parameter. |
| `-Input` | A text from [New-TrexInput](../matching/#new-trexinput), which TREX analyzes only once. |

Text can also come from the pipeline. `Select-TrexMatch`, `Group-TrexMatch`, `Get-TrexRecordShape`, `New-TrexInput`, `New-TrexBpe`,
`New-TrexPrefilter` and `Test-TrexPrefilter` read all strings as the lines of one text. The other cmdlets read each string alone:

```powershell
PS> Select-TrexMatch '\N' 'room 12, floor 3' -Raw
12
3

PS> 'one 1', 'two 2' | Select-TrexMatch '\N' | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         1 1
         2 2
```

## Files

| Parameter | Effect |
|---|---|
| `-Path` | One or more files or folders. It accepts the wildcards `*` and `?`. |
| `-LiteralPath` | The same, but the name is used exactly as it is. It accepts the output of `Get-ChildItem`. |

```powershell
PS> Select-TrexMatch '"ERROR"' -Path ./site | Format-Table LineNumber, @{ Name = 'File'; Expression = { Split-Path $_.Path -Leaf } }

LineNumber File
---------- ----
         2 app.log
         4 app.log
         2 settings.py

PS> (Get-ChildItem ./site -Filter *.log | Select-TrexMatch '"ERROR"').Count
2
```

TREX converts UTF-16 and UTF-32 files with a byte order mark to text. It opens an archive and reads each file inside, and it
reads a compressed file, such as `app.log.gz`, as the text inside. A file with a zero byte is binary, and TREX does not read
it without `-Binary`. A search still reads every part of a program or a database that you name.

## Files in a folder

In a folder, TREX leaves out hidden files, binary files, and the files that `.gitignore` or `.ignore` name.

| Parameter | Effect |
|---|---|
| `-Hidden` | Also reads hidden files and folders. |
| `-NoIgnore` | Also reads the files in `.gitignore` and `.ignore`. |
| `-Binary` | Also reads binary files. |
| `-NoOpen` | Reads an archive, a compressed file or a program as the bytes that it is. |
| `-Include '*.log'` | Reads only the files with such a name. `'!*.tmp'` leaves files out. |
| `-FileType py` | Reads only the files of a type. [Get-TrexFileType](../matching/#get-trexfiletype) lists the types. |
| `-ExcludeFileType py` | Leaves out the files of a type. |
| `-Texture Code` | Reads only files that are mostly one kind of text: `Prose`, `Code`, `Table`, `Numeric`, `Blob` or `Mixed`. |
| `-ExcludeTexture Code` | Leaves out such files. |
| `-Sort Modified` | Sorts the files by `Path`, `Modified`, `Accessed` or `Created`. The oldest file is first. |
| `-Descending` | Reverses the order. |

```powershell
PS> @(Select-TrexMatch '"ERROR"' -Path ./site -FileType py).Count
1
```

## A part of a text

| Parameter | Effect |
|---|---|
| `-Head 10` | Reads only the first 10 lines. The second name is `-First`. |
| `-Tail 10` | Reads only the last 10 lines. The second name is `-Last`. |
| `-Lines 100..200` | Reads the lines 100 to 200. `'100..'` reads all lines from 100. |
| `-Record paragraph` | Counts paragraphs or other [records](../../records/record-units/), and not lines. |

```powershell
PS> Select-TrexMatch '"ERROR"' -Path ./site/app.log -Tail 2 | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         4 ERROR
```

The numbers in the result are the ones of the whole file.

## Results in parts

`Find-TrexRecord`, `Get-TrexFile` and `Get-TrexToken` can return a part of their results:

| Parameter | Effect |
|---|---|
| `-First 10` | Returns the first 10 results. |
| `-Skip 10` | Leaves out 10 results first. |
| `-IncludeTotalCount` | Also returns the number of all results. |

```powershell
PS> (Get-TrexToken 'room 12, floor 3' -Skip 1 -First 2).Text
12
,
```

## Bytes

| Parameter | Effect |
|---|---|
| `-Bytes` | Reads the pattern as a regular expression for the bytes of a file. |
| `-Decode` | With `-Bytes`, converts the file to text first. |
| `-InputBytes` | A `byte[]` in place of a text. Always write the name of this parameter. |

The matches then have their bytes in `Bytes`, and `Start` and `Length` count bytes:

```powershell
PS> $found = Select-TrexMatch '\x04\x05' -InputBytes ([byte[]](1, 4, 5, 9)) -Bytes
PS> $found.Start, $found.Bytes.Count -join ' '
1 2
```

## Names

| Parameter | Effect |
|---|---|
| `-Library` | Uses the names of a [library](../atoms/#new-trexlibrary), and not the ones of the session. |
| `-PatternFile` | Reads the patterns from a [pattern file](../../pattern-files/). Each `let` line is one pattern with a name. |

## Units of the axes

| Parameter | Effect |
|---|---|
| `-Detail` | Also returns the value at each place, in `Frames`. |
| `-Grain Super` | Measures `Byte`, `Token` or `Super`. `Super` measures larger units, in `Supertokens`. |
| `-Layer Line` | The unit of `Super`: `Role`, `Line`, `Sentence`, `Clause`, `Paragraph`, `Document`, `Record` or `Partition`. |
| `-Partition 0, 40, 41, 80` | Your own units. Each pair is the start and the end of one unit. |
| `-SentenceMarks` | The signs that end a sentence: `Marks`, `NoLowercase` or `NotAbbreviated`. |
| `-LineEnds` | Whether the end of a line ends a sentence: `NoLowercase` or `Never`. |
| `-ClauseMarks` | The signs that end a part of a sentence: `Every` or `Strong`. |

[The units of `--grain super`](../../cli/axis-commands/#the-units-of---grain-super) explains the units and the last three parameters.

```powershell
PS> (Measure-TrexStress 'f(a, g(b))' -Detail).Frames | Select-Object -First 3 | Format-Table Text, Depth

Text Depth
---- -----
f        0
(        0
a        1
```

## Trial runs

A cmdlet that writes files or changes settings has the PowerShell parameters `-WhatIf` and `-Confirm`:

| Parameter | Effect |
|---|---|
| `-WhatIf` | Prints what the cmdlet would do, and changes nothing. |
| `-Confirm` | Waits for your permission before each change. |

```powershell
PS> Edit-TrexText '"login"' 'sign-in' -Path ./site/app.log -InPlace -WhatIf
PS> Get-Content -Path ./site/app.log -TotalCount 2
2026-03-02 08:00:01 INFO start
2026-03-02 08:00:09 ERROR login failed
```

## Jobs

`-AsJob` runs a cmdlet in the background and returns a job. `Get-Job`, `Wait-Job`, `Receive-Job` and `Stop-Job` work with it.
`Select-TrexMatch`, `Invoke-TrexRule`, `Get-TrexDetection` and `New-TrexIndex` have this parameter:

```powershell
PS> $job = Select-TrexMatch '"ERROR"' -Path ./site -AsJob
PS> (Receive-Job $job -Wait -AutoRemoveJob).Count
3
```

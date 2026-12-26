---
title: Axes
linkTitle: Axes
weight: 70
---

An axis is one property of a text, such as the depth of its brackets or the size of its numbers. Each of these cmdlets measures one
axis and returns a report. [The axes](../../axes/) helps you to choose one, and its pages explain each report with more examples.

Many examples use this log:

```console
$ cat app.log
2026-03-02 12:00:01 INFO start job=17
2026-03-02 12:00:02 INFO read rows=1200
2026-03-02 12:00:03 INFO read rows=1180
2026-03-02 12:00:04 WARN slow disk=sda
2026-03-02 12:01:05 INFO read rows=95000
2026-03-02 12:01:06 INFO write rows=3590
2026-03-02 12:01:07 ERROR lost disk=sdb
2026-03-02 12:01:08 INFO read rows=1190
2026-03-02 12:01:09 INFO done job=17
```

## Shared parameters

| Parameters | Cmdlets without them |
|---|---|
| `-Path` and `-LiteralPath` for [files](../common-parameters/#files) | None. |
| `-InputObject` and `-Input` for [text](../common-parameters/#text) | `Measure-TrexSiblings` |
| `-Library` for [names](../common-parameters/#names) | `Measure-TrexClock`, `Measure-TrexRedundancy`, `Measure-TrexSeam`, `Measure-TrexSiblings`, `Measure-TrexSpectral` |
| `-Detail`, which adds every token | `Measure-TrexClock`, `Measure-TrexMemory`, `Measure-TrexSiblings`, `Measure-TrexUnits` |
| `-Grain`, which chooses [what is measured](../common-parameters/#units-of-the-axes) | `Measure-TrexContext`, `Measure-TrexUnits` |
| `-Layer`, `-Partition`, `-SentenceMarks`, `-LineEnds` and `-ClauseMarks` for the larger [units](../common-parameters/#units-of-the-axes) | `Measure-TrexMemory` |

`-Path` does not read a binary file. Use [New-TrexInput](../matching/#new-trexinput) with `-Map` for it, and then `-Input`.

## Measure-TrexClock

Measures how the times in a log move. The example prints the longest pause in milliseconds. See [Clock](../../axes/clock/).

```powershell
PS> (Measure-TrexClock -Path ./app.log).Whole.LongestGapMs
61000
```

`-Spans 4` also measures four equal parts of the file. The cmdlet also has the [shared parameters](#shared-parameters).

## Measure-TrexContext

Shows the values that TREX compares a token with, such as the earlier numbers after `rows=`. See [Context](../../axes/context/).

```powershell
PS> $frames = (Measure-TrexContext -Path ./app.log -Fold Key -Detail).Frames
PS> ($frames | Where-Object Text -eq 'rows').Over
0
1
2
3
4
```

`Over` is the number of earlier values.

| Parameter | Effect |
|---|---|
| `-Fold Key` | The kind of context: `Window`, `Unit`, `Units`, `Enclosing`, `Echo`, `Regime`, `Phase` or `Key`. |
| `-TokenWindow 16` | The number of tokens in `Window`. The default is 32. |
| `-UnitWindow 4` | The number of units in `Units`. The default is 8. |

It also has the [shared parameters](#shared-parameters).

## Measure-TrexEcho

Counts how often each word and value is repeated. See [Echo](../../axes/echo/).

```powershell
PS> (Measure-TrexEcho -Path ./app.log).Echoes | Select-Object -First 3 | Format-Table Key, Count

Key  Count
---  -----
INFO     7
rows     5
read     4
```

| Parameter | Effect |
|---|---|
| `-Group case` | Counts words as equal under an [orbit rule](../../axes/orbit/#rules), such as `case`. |
| `-MaxPeriodCv 0.1` | The largest spread of the distances for a period. The default is 0.3. |
| `-Structure` | Counts the forms of the units. |

It also has the [shared parameters](#shared-parameters).

## Measure-TrexFlow

Shows where values rise, fall and turn. See [Flow](../../axes/flow/).

```powershell
PS> (Measure-TrexFlow '4 9 22 61 130 310 140 52 20 8' -Window 1).Reversals | Format-Table Offset, Text, Direction

Offset Text Direction
------ ---- ---------
    18 140    Falling
```

| Parameter | Effect |
|---|---|
| `-Signal Length` | The value to follow: `Magnitude`, `Stress` (the depth of brackets) or `Length`. |
| `-Window 1` | The number of tokens in the average. The default is 4. |
| `-SteadyBand 0.1` | The largest slope that counts as steady. The default is 0.05. |
| `-Analytic` | Adds the length of a repeated wave. |

It also has the [shared parameters](#shared-parameters).

## Measure-TrexGravity

Finds the tokens that do not fit the tokens around them. See [Gravity](../../axes/gravity/).

```powershell
PS> (Measure-TrexGravity -Path ./app.log -Top 2).Strained | Format-Table Offset, Text, Strain

Offset Text Strain
------ ---- ------
   153 sda    0.68
   275 sdb    0.62
```

| Parameter | Effect |
|---|---|
| `-Group identity` | Compares the texts of the tokens, and not only their kinds. |
| `-Top 2` | The length of the lists `Strained` and `Weakest`. The default is 8. |

It also has the [shared parameters](#shared-parameters).

## Measure-TrexMagnitude

Finds the largest numbers, and numbers that are unusual. See [Magnitude](../../axes/magnitude/).

```powershell
PS> (Measure-TrexMagnitude -Path ./app.log).Peak.Text
95000
```

| Parameter | Effect |
|---|---|
| `-JumpThreshold 2` | The smallest difference that is a jump, in powers of ten. The default is 3. |
| `-OutlierSigma 3` | The smallest distance of an outlier, in standard deviations. The default is 2.5. |
| `-Numbers` | Adds what the numbers have in common, such as their number of decimals. |
| `-Lens samples` | With `-Numbers`, reads the numbers of a sound, a picture or a table through a [lens](../../records/lenses/). |

It also has the [shared parameters](#shared-parameters).

## Measure-TrexMemory

Measures the distance in bytes over which two places of a file depend on each other. See [Memory](../../axes/memory/).

```powershell
PS> (Measure-TrexMemory -Path ./app.log).Bytes.Remembers
16
```

It has only the [shared parameters](#shared-parameters).

## Measure-TrexObservation

Finds the places where one kind of text ends and another one starts. Here it is the end of the table. See
[Observation](../../axes/observation/).

```console
$ cat export.txt
id,host,bytes
1,alpha,1024
2,beta,2048
The export finished without errors.
```

```powershell
PS> (Measure-TrexObservation -Path ./export.txt).Peak | Format-List Offset, Disagreement

Offset       : 38
Disagreement : 0.5264722
```

| Parameter | Effect |
|---|---|
| `-ContestedThreshold 0.4` | The smallest difference between the two sides, from 0 to 1. The default is 0.2. |
| `-ContestedMinGap 16` | The smallest distance between two places in bytes. The default is 8. |

It also has the [shared parameters](#shared-parameters).

## Measure-TrexOrbit

Finds different spellings of one value. See [Orbit](../../axes/orbit/).

```powershell
PS> (Measure-TrexOrbit 'Error warning ERROR error' -Group case).Classes | Format-Table Orbit, Forms

Orbit   Forms
-----   -----
error   {ERROR, Error, error}
warning {warning}
```

| Parameter | Effect |
|---|---|
| `-Group case` | The [rule](../../axes/orbit/#rules) for spellings that are equal. The default is `shape`. |
| `-SameAs error` | Lists the places with a spelling of this text, in `Matches`. |
| `-Fields` | Compares the lines by their fields. |

It also has the [shared parameters](#shared-parameters).

## Measure-TrexRedundancy

Finds copies of earlier text, and shows how well a file can be compressed. See [Redundancy](../../axes/redundancy/).

```powershell
PS> Measure-TrexRedundancy -Path ./app.log | Format-List Bytes, Copied, Longest

Bytes   : 356
Copied  : 242
Longest : 21
```

`-Surprisal` adds the average number of bits that each byte needs. The cmdlet also has the [shared parameters](#shared-parameters).

## Measure-TrexRelation

Finds tokens that belong to each other, such as a function and its arguments. See [Relation](../../axes/relation/).

```powershell
PS> Measure-TrexRelation 'cost = round(price * count, 2)' | Format-List MaxDepth, Encloses, Operators

MaxDepth  : 1
Encloses  : 5
Operators : 1
```

| Parameter | Effect |
|---|---|
| `-Canonical` | Adds the text without its names, to compare the structure of two texts. |
| `-References` | Adds the numbers that are the length, the position or the number of something in the file. |

It also has the [shared parameters](#shared-parameters).

## Measure-TrexSeam

Finds the places where a text divides into words or records, also without spaces. See [Seam](../../axes/seam/).

```console
$ cat doors.txt
openclosedlockedopenclosedopenclosedlockedopenlockedclosedopenopenlockedopenclosedclosedopenlocked
```

```powershell
PS> (Measure-TrexSeam -Path ./doors.txt -Passes 2).Segments.Text[0..4] -join ' '
open closed locked open closed
```

| Parameter | Effect |
|---|---|
| `-CutThreshold 1` | The smallest strength of a cut. The default is 0.6. A larger number gives longer parts. |
| `-Order 2` | The number of characters to compare. The default is 3. |
| `-Passes 2` | The number of passes. The default is 1. |
| `-English` | Compares with a small English text. |
| `-Lean` | Adds the side of each token that is harder to predict. |

It also has the [shared parameters](#shared-parameters).

## Measure-TrexShape

Finds tables and lines of the same form. See [Shape](../../axes/shape/).

```powershell
PS> (Measure-TrexShape -Path ./app.log).DominantPeriod
6
```

The form of the tokens repeats after six tokens: a time, two words, a name, `=` and a value.

| Parameter | Effect |
|---|---|
| `-Group identity` | Compares the tokens under an [orbit rule](../../axes/orbit/#rules). |
| `-TemplateStrength 0.9` | The smallest strength of a table, from 0 to 1. The default is 0.6. |

It also has the [shared parameters](#shared-parameters).

## Measure-TrexSiblings

Compares files of one kind. See [Siblings](../../axes/siblings/).

```console
$ cat web1.conf
host = web1
port = 8080
region = eu
$ cat web2.conf
host = web2
port = 8080
region = eu
```

```powershell
PS> (Measure-TrexSiblings -Path ./web1.conf, ./web2.conf).Lines | Format-List Matching, Differing

Matching  : 2
Differing : 1
```

| Parameter | Effect |
|---|---|
| `-By Content` | Compares the lines that belong together. The default is `Position`. |
| `-Exact` | With `-By Content`, compares the tokens of the complete files. |

It also has the [shared parameters](#shared-parameters).

## Measure-TrexSpectral

Shows which kind of text each part of a file has. See [Spectral](../../axes/spectral/).

```console
$ cat mail.txt
Hello Ben, the nightly report lists every host that answered and the time that
each one needed. The server stops at the end of this loop:
for(i=1;i<n;i++){a[i]=(b[j]*c[k]+d[i-1])>>2;if(a[i]>m){m=a[i];k=i;}}
Please look at it before the next report starts, so that the morning shift has
fresh numbers. Thank you and have a good day.
```

```powershell
PS> (Measure-TrexSpectral -Path ./mail.txt).Timeline | Format-Table Offset, Length, Texture

Offset Length Texture
------ ------ -------
     0    144   Prose
   144     68    Code
   212    120   Prose
```

| Parameter | Effect |
|---|---|
| `-Classify` | Adds the parts with tables. |
| `-CpThreshold 2` | How strong a change must be. The default is 4. |
| `-CpFloor 0.1` | The smallest change that counts, as a part of the average. The default is 0.05. |
| `-CpMinGap 16` | The smallest distance between two changes in bytes. The default is 4. |

It also has the [shared parameters](#shared-parameters).

## Measure-TrexStress

Measures how deep brackets are nested. See [Stress](../../axes/stress/).

```powershell
PS> Measure-TrexStress 'retry(fetch(url, 30), 3)' | Format-List Tokens, MaxDepth

Tokens   : 11
MaxDepth : 2
```

| Parameter | Effect |
|---|---|
| `-Unpaired` | Adds the brackets without a partner. |
| `-Indentation` | Adds the indentation of the lines. |
| `-PeakMinDepth 4` | The smallest depth of a peak. The default is 2. |
| `-FractureMinDepth 4` | The smallest depth from which a fall is a fracture. The default is 2. |

It also has the [shared parameters](#shared-parameters).

## Measure-TrexUnits

Lists units such as lines and sentences, and compares each one with the earlier ones. See [Units](../../axes/units/).

```powershell
PS> (Measure-TrexUnits 'Stop the server, copy the files, then start it.' -Layer Clause).Units.Text
Stop the server,
copy the files,
then start it.
```

| Parameter | Effect |
|---|---|
| `-Key Folded` | Which units are equal: `Text`, `Folded` (without case) or `Orbit`. |
| `-Group numeric` | The [orbit rule](../../axes/orbit/#rules) for `-Key Orbit`. |
| `-Below Sentence` | Counts smaller units in each unit. |

It also has the [shared parameters](#shared-parameters).

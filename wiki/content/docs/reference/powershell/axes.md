---
title: Property axes
linkTitle: Property axes
weight: 70
---

Each `Measure-Trex` cmdlet reads one [property axis](../../axes/) over text or files and writes
a report per input: counts and summary readings as properties, and the frames that stand out as
arrays; `-Detail` adds a frame at every position. The examples are on each axis's page.

## Measure-TrexMagnitude

Reads the magnitude axis: each token's order of magnitude, its change from the token before, and the energy of the window behind it.

A number's magnitude is log10 of its value and any other token's log2 of its length. Jumps are the tokens where it changes by at least -JumpThreshold orders from the token before, three by default; outliers are the tokens at least -OutlierSigma standard deviations from the input's mean, two and a half by default. The whole input reads the same at every grain; -Grain Super adds each supertoken's reading over its tile, the supertoken and the bytes back to the one before it.

With -Numbers, -Lens reads the numbers through a lens instead of the input's default lex: the values the units of its cut carry, of a file's own bytes, which may be binary. A file the lens does not read is an error record, and the rest are still read.

Alias: `Measure-TxMagnitude`

```powershell
Measure-TrexMagnitude [-InputObject] <string> [-Detail] [-JumpThreshold <float>] [-OutlierSigma <float>] [-Numbers] [-Lens <string>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexMagnitude [-Input] <Input> [-Detail] [-JumpThreshold <float>] [-OutlierSigma <float>] [-Numbers] [-Lens <string>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexMagnitude -Path <string[]> [-Detail] [-JumpThreshold <float>] [-OutlierSigma <float>] [-Numbers] [-Lens <string>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexMagnitude -LiteralPath <string[]> [-Detail] [-JumpThreshold <float>] [-OutlierSigma <float>] [-Numbers] [-Lens <string>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Detail` | `switch` |  | Adds every token's frame to the report. |
| `-ClauseMarks` | [Trex.ClauseMarks](../types/#trexclausemarks) |  | The marks a clause ends at beside its sentence's end: Every when absent. |
| `-Layer` | [Trex.Layer](../types/#trexlayer) |  | At the Super grain, the units read: when absent, Line where detection reads the input as a log, Sentence where it reads prose and Role otherwise; Role, the role cut's; Line, Sentence, Clause, Paragraph or Document, the text's; Record, the records of the cut detection reads the input through; or Partition, the units -Partition gives. |
| `-LineEnds` | [Trex.LineEnds](../types/#trexlineends) |  | Whether a line end ends a sentence or a clause: NoLowercase when absent. |
| `-Partition` | `long[]` |  | The caller's own units at the Super grain, each unit's start and end in turn, in the input's offsets. |
| `-SentenceMarks` | [Trex.SentenceMarks](../types/#trexsentencemarks) |  | The marks a sentence or a clause ends at: NoLowercase when absent. |
| `-Grain` | [Trex.Grain](../types/#trexgrain) |  | The stream read: Token when absent, Byte, or Super, which adds each supertoken's reading over its tile. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from: its text is not copied, and the axis reads the field the input keeps and keeps the one it makes. Each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-JumpThreshold` | `float` |  | The change in orders of magnitude from the token before that makes a jump: three when absent. |
| `-Lens` | `string` |  | The lens expression through which the numbers are read in place of the input's default lex, such as `samples` or `rows`, with -Numbers. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms that decide the lex, in place of the session's. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, as written, as Get-ChildItem pipes them. |
| `-Numbers` | `switch` |  | Adds what the numbers share below their values: the finest decimal place at which a digit is written, the largest step of which every value is a whole multiple, and how often each digit leads one, against the leading-digit law. |
| `-OutlierSigma` | `float` |  | The standard deviations from the input's mean that make an outlier: two and a half when absent. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |

Writes [Trex.MagnitudeReport](../types/#trexmagnitudereport).

## Measure-TrexStress

Reads the stress axis: how deeply the paired brackets nest at each token, how long the innermost has been held open, and how long all of them together.

Peaks are the local maxima of depth at least -PeakMinDepth deep, and fractures the tokens where the depth starts to fall from a level at least -FractureMinDepth deep, both two by default. An unpaired bracket is a character of the text and opens no level. -Indentation adds the nesting the lines' indentation writes, and -Unpaired the brackets the lexer left unpaired, each kind's counts and where each unpaired bracket is. The whole input reads the same at every grain; -Grain Super adds each supertoken's reading over its tile, the supertoken and the bytes back to the one before it, with the lines -Indentation reads and the brackets -Unpaired counts that start in the tile.

Alias: `Measure-TxStress`

```powershell
Measure-TrexStress [-InputObject] <string> [-Detail] [-PeakMinDepth <uint>] [-FractureMinDepth <uint>] [-Indentation] [-Unpaired] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexStress [-Input] <Input> [-Detail] [-PeakMinDepth <uint>] [-FractureMinDepth <uint>] [-Indentation] [-Unpaired] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexStress -Path <string[]> [-Detail] [-PeakMinDepth <uint>] [-FractureMinDepth <uint>] [-Indentation] [-Unpaired] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexStress -LiteralPath <string[]> [-Detail] [-PeakMinDepth <uint>] [-FractureMinDepth <uint>] [-Indentation] [-Unpaired] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Detail` | `switch` |  | Adds every token's frame to the report. |
| `-FractureMinDepth` | `uint` |  | The depth from which a fall must start to be a fracture: two when absent. |
| `-ClauseMarks` | [Trex.ClauseMarks](../types/#trexclausemarks) |  | The marks a clause ends at beside its sentence's end: Every when absent. |
| `-Layer` | [Trex.Layer](../types/#trexlayer) |  | At the Super grain, the units read: when absent, Line where detection reads the input as a log, Sentence where it reads prose and Role otherwise; Role, the role cut's; Line, Sentence, Clause, Paragraph or Document, the text's; Record, the records of the cut detection reads the input through; or Partition, the units -Partition gives. |
| `-LineEnds` | [Trex.LineEnds](../types/#trexlineends) |  | Whether a line end ends a sentence or a clause: NoLowercase when absent. |
| `-Partition` | `long[]` |  | The caller's own units at the Super grain, each unit's start and end in turn, in the input's offsets. |
| `-SentenceMarks` | [Trex.SentenceMarks](../types/#trexsentencemarks) |  | The marks a sentence or a clause ends at: NoLowercase when absent. |
| `-Grain` | [Trex.Grain](../types/#trexgrain) |  | The stream read: Token when absent, Byte, or Super, which adds each supertoken's reading over its tile. |
| `-Indentation` | `switch` |  | Adds the nesting the lines' indentation writes. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from: its text is not copied, and the axis reads the field the input keeps and keeps the one it makes. Each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms that decide the lex, in place of the session's. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, as written, as Get-ChildItem pipes them. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |
| `-PeakMinDepth` | `uint` |  | The depth a local maximum must reach to be a peak: two when absent. |
| `-Unpaired` | `switch` |  | Adds the brackets the lexer left unpaired. |

Writes [Trex.StressReport](../types/#trexstressreport).

## Measure-TrexFlow

Reads the flow axis: the trend of a per-token signal, the magnitude by default, how long it has run one way, and where it reverses.

-Signal Stress reads the trend of the nesting depth instead, and -Signal Length that of the token lengths. -Grain Super reads it from supertoken to supertoken. -Analytic adds the signal's position in its swing: its envelope, its phase and how fast the swing runs.

Alias: `Measure-TxFlow`

```powershell
Measure-TrexFlow [-InputObject] <string> [-Signal <FlowSignal>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Detail] [-Analytic] [-Window <uint>] [-SteadyBand <float>] [-Library <Library>] [<CommonParameters>]
Measure-TrexFlow [-Input] <Input> [-Signal <FlowSignal>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Detail] [-Analytic] [-Window <uint>] [-SteadyBand <float>] [-Library <Library>] [<CommonParameters>]
Measure-TrexFlow -Path <string[]> [-Signal <FlowSignal>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Detail] [-Analytic] [-Window <uint>] [-SteadyBand <float>] [-Library <Library>] [<CommonParameters>]
Measure-TrexFlow -LiteralPath <string[]> [-Signal <FlowSignal>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Detail] [-Analytic] [-Window <uint>] [-SteadyBand <float>] [-Library <Library>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Analytic` | `switch` |  | Adds every unit's analytic reading and the latency it carries. |
| `-Detail` | `switch` |  | Adds every unit's frame to the report. |
| `-ClauseMarks` | [Trex.ClauseMarks](../types/#trexclausemarks) |  | The marks a clause ends at beside its sentence's end: Every when absent. |
| `-Layer` | [Trex.Layer](../types/#trexlayer) |  | At the Super grain, the units read: when absent, Line where detection reads the input as a log, Sentence where it reads prose and Role otherwise; Role, the role cut's; Line, Sentence, Clause, Paragraph or Document, the text's; Record, the records of the cut detection reads the input through; or Partition, the units -Partition gives. |
| `-LineEnds` | [Trex.LineEnds](../types/#trexlineends) |  | Whether a line end ends a sentence or a clause: NoLowercase when absent. |
| `-Partition` | `long[]` |  | The caller's own units at the Super grain, each unit's start and end in turn, in the input's offsets. |
| `-SentenceMarks` | [Trex.SentenceMarks](../types/#trexsentencemarks) |  | The marks a sentence or a clause ends at: NoLowercase when absent. |
| `-Grain` | [Trex.Grain](../types/#trexgrain) |  | The stream over which the trend is read: Token when absent, or Super. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from: its text is not copied, and the token grain's trend is read from the field the input keeps, which it keeps once made. Each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms that decide the lex, in place of the session's. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, as written, as Get-ChildItem pipes them. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |
| `-Signal` | [Trex.FlowSignal](../types/#trexflowsignal) |  | The signal whose trend is read: Magnitude when absent. |
| `-SteadyBand` | `float` |  | How far from zero a slope reads as steady: 0.05 when absent. |
| `-Window` | `uint` |  | The number of units over which the slope is averaged: four when absent. |

Writes [Trex.FlowReport](../types/#trexflowreport).

## Measure-TrexClock

Reads the clock axis: how the timestamps of an input's lines move, in the order in which the input writes them.

It counts the steps from one timestamp to the next that go forward, to the same time and back, and gives the average of the steps forward, their variation and the longest, the largest step back, and the timestamps per second from the earliest to the latest. A line's first timestamp counts, and one with no date is counted separately. -Spans adds the same counts over each of that many equal spans of the input's bytes. The whole input reads the same at every grain; -Grain Super adds each supertoken's reading over its tile, the supertoken and the bytes back to the one before it.

Alias: `Measure-TxClock`

```powershell
Measure-TrexClock [-InputObject] <string> [-Spans <uint>] [-Grain <Grain>] [<CommonParameters>]
Measure-TrexClock [-Input] <Input> [-Spans <uint>] [-Grain <Grain>] [<CommonParameters>]
Measure-TrexClock -Path <string[]> [-Spans <uint>] [-Grain <Grain>] [<CommonParameters>]
Measure-TrexClock -LiteralPath <string[]> [-Spans <uint>] [-Grain <Grain>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Grain` | [Trex.Grain](../types/#trexgrain) |  | The stream read: Byte when absent, Token, or Super, which adds each supertoken's reading over its tile. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from: its text is not copied, and the axis reads the reading the input keeps and keeps the one it makes. Each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, as written, as Get-ChildItem pipes them. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |
| `-Spans` | `uint` |  | How many equal spans of the input's bytes over which to read the clock as well; none when absent. |

Writes [Trex.ClockReport](../types/#trexclockreport).

## Measure-TrexObservation

Reads the observation axis: the entropy of the classes behind each unit, ahead of it and around it, and the points where behind and ahead differ most.

At the byte grain the entropies are of five byte classes, digits, letters, whitespace, other characters and bytes that are not part of a well-formed UTF-8 character, so they read the texture of the text and not its words; a letter outside ASCII is a letter, and any other character outside ASCII counts once. -Grain Token reads the sequence of token kinds instead, and -Grain Super the sequence of supertoken roles, each lexed with the atoms in force, the session's or -Library's; the byte reading takes no atoms.

Alias: `Measure-TxObservation`

```powershell
Measure-TrexObservation [-InputObject] <string> [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Detail] [-ContestedThreshold <float>] [-ContestedMinGap <uint>] [-Library <Library>] [<CommonParameters>]
Measure-TrexObservation [-Input] <Input> [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Detail] [-ContestedThreshold <float>] [-ContestedMinGap <uint>] [-Library <Library>] [<CommonParameters>]
Measure-TrexObservation -Path <string[]> [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Detail] [-ContestedThreshold <float>] [-ContestedMinGap <uint>] [-Library <Library>] [<CommonParameters>]
Measure-TrexObservation -LiteralPath <string[]> [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Detail] [-ContestedThreshold <float>] [-ContestedMinGap <uint>] [-Library <Library>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-ContestedMinGap` | `uint` |  | The bytes between two contested points at the byte grain: 8 when absent. |
| `-ContestedThreshold` | `float` |  | The disagreement a contested point must reach, from 0 to 1: 0.2 when absent. |
| `-Detail` | `switch` |  | Adds every unit's frame to the report. |
| `-ClauseMarks` | [Trex.ClauseMarks](../types/#trexclausemarks) |  | The marks a clause ends at beside its sentence's end: Every when absent. |
| `-Layer` | [Trex.Layer](../types/#trexlayer) |  | At the Super grain, the units read: when absent, Line where detection reads the input as a log, Sentence where it reads prose and Role otherwise; Role, the role cut's; Line, Sentence, Clause, Paragraph or Document, the text's; Record, the records of the cut detection reads the input through; or Partition, the units -Partition gives. |
| `-LineEnds` | [Trex.LineEnds](../types/#trexlineends) |  | Whether a line end ends a sentence or a clause: NoLowercase when absent. |
| `-Partition` | `long[]` |  | The caller's own units at the Super grain, each unit's start and end in turn, in the input's offsets. |
| `-SentenceMarks` | [Trex.SentenceMarks](../types/#trexsentencemarks) |  | The marks a sentence or a clause ends at: NoLowercase when absent. |
| `-Grain` | [Trex.Grain](../types/#trexgrain) |  | The stream read: Byte when absent, Token or Super. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from: its text is not copied, and the byte grain is read from the field the input keeps, which it keeps once made. Each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms that decide the lex at the Token and Super grains, in place of the session's; the byte grain reads bytes and takes none. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, as written, as Get-ChildItem pipes them. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |

Writes [Trex.ObservationReport](../types/#trexobservationreport).

## Measure-TrexEcho

Reads the echo axis: which words, numbers and literals recur, how many times, and whether they recur at a regular distance.

-Group reads the keys under a symmetry, so under `case` `Error` and `ERROR` are one key, and under `subnet/24` so are all the addresses of one network. -Structure adds the structures that recur among supertokens, so `alpha: one` and `bravo: two` are one structure, a key beside a value. A key recurring three or more times has a period where the spread of its distances is at most -MaxPeriodCv of their mean, 0.3 by default. The whole input reads the same at every grain; -Grain Super adds each supertoken's reading over its tile, the supertoken and the bytes back to the one before it, under the same group.

Alias: `Measure-TxEcho`

```powershell
Measure-TrexEcho [-InputObject] <string> [-Group <string>] [-Structure] [-Detail] [-MaxPeriodCv <float>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexEcho [-Input] <Input> [-Group <string>] [-Structure] [-Detail] [-MaxPeriodCv <float>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexEcho -Path <string[]> [-Group <string>] [-Structure] [-Detail] [-MaxPeriodCv <float>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexEcho -LiteralPath <string[]> [-Group <string>] [-Structure] [-Detail] [-MaxPeriodCv <float>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Detail` | `switch` |  | Adds every keyed token's frame to the report. |
| `-ClauseMarks` | [Trex.ClauseMarks](../types/#trexclausemarks) |  | The marks a clause ends at beside its sentence's end: Every when absent. |
| `-Layer` | [Trex.Layer](../types/#trexlayer) |  | At the Super grain, the units read: when absent, Line where detection reads the input as a log, Sentence where it reads prose and Role otherwise; Role, the role cut's; Line, Sentence, Clause, Paragraph or Document, the text's; Record, the records of the cut detection reads the input through; or Partition, the units -Partition gives. |
| `-LineEnds` | [Trex.LineEnds](../types/#trexlineends) |  | Whether a line end ends a sentence or a clause: NoLowercase when absent. |
| `-Partition` | `long[]` |  | The caller's own units at the Super grain, each unit's start and end in turn, in the input's offsets. |
| `-SentenceMarks` | [Trex.SentenceMarks](../types/#trexsentencemarks) |  | The marks a sentence or a clause ends at: NoLowercase when absent. |
| `-Grain` | [Trex.Grain](../types/#trexgrain) |  | The stream read: Token when absent, Byte, or Super, which adds each supertoken's reading over its tile. |
| `-Group` | `string` |  | The symmetry under which the keys are read: `identity`, exact text, when absent. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from, its text not copied; each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms that decide the lex, in place of the session's. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, as written, as Get-ChildItem pipes them. |
| `-MaxPeriodCv` | `float` |  | How widely a key's distances may spread, as a fraction of their mean, for it to have a period: 0.3 when absent. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |
| `-Structure` | `switch` |  | Adds the structures that recur among supertokens. |

Writes [Trex.EchoReport](../types/#trexechoreport).

## Measure-TrexOrbit

Reads the orbit axis: each token as the representative of its orbit under a symmetry, and how far the symmetry folds the input's vocabulary.

Under `shape`, the default, `cat`, `dog` and `bat` are one orbit, a consonant, a vowel and a consonant; under `case`, so are `Error` and `ERROR`, and under `numeric`, `1e3`, `0x3e8` and `1_000`. -SameAs lists the tokens in the same orbit as a text: every token that equals it up to the group. -Fields adds the input's lines read as records of fields under the group: how many are distinct as written, by their fields in order and by their fields in any order, which a Trex.Input keeps. With -Fields, the whole input reads the same at every grain; -Grain Super adds each supertoken's records over its tile, the supertoken and the bytes back to the one before it: the records whose line starts in it.

Alias: `Measure-TxOrbit`

```powershell
Measure-TrexOrbit [-InputObject] <string> [-Group <string>] [-SameAs <string>] [-Detail] [-Fields] [-Grain <Grain>] [-Library <Library>] [<CommonParameters>]
Measure-TrexOrbit [-Input] <Input> [-Group <string>] [-SameAs <string>] [-Detail] [-Fields] [-Grain <Grain>] [-Library <Library>] [<CommonParameters>]
Measure-TrexOrbit -Path <string[]> [-Group <string>] [-SameAs <string>] [-Detail] [-Fields] [-Grain <Grain>] [-Library <Library>] [<CommonParameters>]
Measure-TrexOrbit -LiteralPath <string[]> [-Group <string>] [-SameAs <string>] [-Detail] [-Fields] [-Grain <Grain>] [-Library <Library>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Detail` | `switch` |  | Adds every token with its orbit and the runs of one kind of character. |
| `-Fields` | `switch` |  | Adds the input's lines read as records of fields under the group: how many are distinct as written, by their fields in order and by their fields in any order. |
| `-Grain` | [Trex.Grain](../types/#trexgrain) |  | The stream read: Byte when absent, Token, or Super, which with -Fields adds each supertoken's records over its tile. -Grain Super without -Fields is an error. |
| `-Group` | `string` |  | The symmetry under which the tokens are read: `shape` when absent. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from, its text not copied; each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms that decide the lex, in place of the session's. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, as written, as Get-ChildItem pipes them. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |
| `-SameAs` | `string` |  | A text: the report lists every token in its orbit, each equal to it up to the group. |

Writes [Trex.OrbitReport](../types/#trexorbitreport).

## Measure-TrexShape

Reads the shape axis: each token's shape, the period at which the shapes repeat, and the regions that repeat like a table or a list of records.

A table reads as a region whether or not its columns line up, since the period is of token shapes and not of bytes. -Group reads each token's shape under a symmetry. A region is a run whose period repeats with a strength of at least -TemplateStrength, 0.6 by default. The whole input reads the same at every grain; -Grain Super adds each supertoken's shape classes over its tile, the supertoken and the bytes back to the one before it.

Alias: `Measure-TxShape`

```powershell
Measure-TrexShape [-InputObject] <string> [-Group <string>] [-Detail] [-TemplateStrength <float>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexShape [-Input] <Input> [-Group <string>] [-Detail] [-TemplateStrength <float>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexShape -Path <string[]> [-Group <string>] [-Detail] [-TemplateStrength <float>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexShape -LiteralPath <string[]> [-Group <string>] [-Detail] [-TemplateStrength <float>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Detail` | `switch` |  | Adds every token's frame to the report. |
| `-ClauseMarks` | [Trex.ClauseMarks](../types/#trexclausemarks) |  | The marks a clause ends at beside its sentence's end: Every when absent. |
| `-Layer` | [Trex.Layer](../types/#trexlayer) |  | At the Super grain, the units read: when absent, Line where detection reads the input as a log, Sentence where it reads prose and Role otherwise; Role, the role cut's; Line, Sentence, Clause, Paragraph or Document, the text's; Record, the records of the cut detection reads the input through; or Partition, the units -Partition gives. |
| `-LineEnds` | [Trex.LineEnds](../types/#trexlineends) |  | Whether a line end ends a sentence or a clause: NoLowercase when absent. |
| `-Partition` | `long[]` |  | The caller's own units at the Super grain, each unit's start and end in turn, in the input's offsets. |
| `-SentenceMarks` | [Trex.SentenceMarks](../types/#trexsentencemarks) |  | The marks a sentence or a clause ends at: NoLowercase when absent. |
| `-Grain` | [Trex.Grain](../types/#trexgrain) |  | The stream read: Token when absent, Byte, or Super, which adds each supertoken's shape classes over its tile. |
| `-Group` | `string` |  | The symmetry under which each token's shape is read; the lexer's own shape when absent. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from: its text is not copied, and without -Group the axis reads the field the input keeps and keeps the one it makes. Each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms that decide the lex, in place of the session's. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, as written, as Get-ChildItem pipes them. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |
| `-TemplateStrength` | `float` |  | How strongly a run's period must repeat for it to be a region, from 0 to 1: 0.6 when absent. |

Writes [Trex.ShapeReport](../types/#trexshapereport).

## Measure-TrexRelation

Reads the relation axis: the graph an input's brackets, binding punctuation, adjacency and repeated content make, and what that graph's tree and its loops measure.

A reuse joins a later occurrence of repeated content to the earlier, and its depth difference is its holonomy: a tree has none, and a name bound outside and used deeper has some. The curvature, topology, geodesic and entanglement readings are of the same graph. -Canonical adds the input's alpha-equivalence form, which reads alike for two texts that differ only in the names their brackets bind. -References with -Grain Super adds each supertoken's references over its tile, the supertoken and the bytes back to the one before it.

Alias: `Measure-TxRelation`

```powershell
Measure-TrexRelation [-InputObject] <string> [-Canonical] [-Detail] [-References] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexRelation [-Input] <Input> [-Canonical] [-Detail] [-References] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexRelation -Path <string[]> [-Canonical] [-Detail] [-References] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexRelation -LiteralPath <string[]> [-Canonical] [-Detail] [-References] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Canonical` | `switch` |  | Adds the input's alpha-equivalence form. |
| `-Detail` | `switch` |  | Adds every edge, every reuse and every nested token's frame. |
| `-ClauseMarks` | [Trex.ClauseMarks](../types/#trexclausemarks) |  | The marks a clause ends at beside its sentence's end: Every when absent. |
| `-Layer` | [Trex.Layer](../types/#trexlayer) |  | At the Super grain, the units read: when absent, Line where detection reads the input as a log, Sentence where it reads prose and Role otherwise; Role, the role cut's; Line, Sentence, Clause, Paragraph or Document, the text's; Record, the records of the cut detection reads the input through; or Partition, the units -Partition gives. |
| `-LineEnds` | [Trex.LineEnds](../types/#trexlineends) |  | Whether a line end ends a sentence or a clause: NoLowercase when absent. |
| `-Partition` | `long[]` |  | The caller's own units at the Super grain, each unit's start and end in turn, in the input's offsets. |
| `-SentenceMarks` | [Trex.SentenceMarks](../types/#trexsentencemarks) |  | The marks a sentence or a clause ends at: NoLowercase when absent. |
| `-Grain` | [Trex.Grain](../types/#trexgrain) |  | The stream read: Token when absent, Byte, or Super, which with -References adds each supertoken's references over its tile. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from, its text not copied; each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms that decide the lex, in place of the session's. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, as written, as Get-ChildItem pipes them. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |
| `-References` | `switch` |  | Adds the numbers that name a length, an offset or a count elsewhere in the input, each kind beside what chance alone matches, and the chains of records their lengths make. |

Writes [Trex.RelationReport](../types/#trexrelationreport).

## Measure-TrexSpectral

Reads the spectral axis: the entropy, byte period, novelty and class mix of an input's bytes along its length, where they change, and the texture of each stretch between, prose, code, mathematics, data or mixed.

-Classify adds the regions read by texture and by token shape together, so a table whose columns do not line up still reads as a table. A change point is where the byte statistics move past their running mean by more than -CpThreshold mean deviations, 4 by default, or -CpFloor of the mean, 0.05 by default, at least -CpMinGap bytes after the last, 4 by default. The whole input reads the same at every grain; -Grain Super adds each supertoken's reading over its tile, the supertoken and the bytes back to the one before it. The axis reads bytes, so it takes no atoms.

Alias: `Measure-TxSpectral`

```powershell
Measure-TrexSpectral [-InputObject] <string> [-Classify] [-Detail] [-CpThreshold <float>] [-CpFloor <float>] [-CpMinGap <uint>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [<CommonParameters>]
Measure-TrexSpectral [-Input] <Input> [-Classify] [-Detail] [-CpThreshold <float>] [-CpFloor <float>] [-CpMinGap <uint>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [<CommonParameters>]
Measure-TrexSpectral -Path <string[]> [-Classify] [-Detail] [-CpThreshold <float>] [-CpFloor <float>] [-CpMinGap <uint>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [<CommonParameters>]
Measure-TrexSpectral -LiteralPath <string[]> [-Classify] [-Detail] [-CpThreshold <float>] [-CpFloor <float>] [-CpMinGap <uint>] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Classify` | `switch` |  | Adds the regions read by texture and token shape together. |
| `-CpFloor` | `float` |  | The least move, as a fraction of the running mean, that makes a change point: 0.05 when absent. |
| `-CpMinGap` | `uint` |  | The bytes between two change points: 4 when absent. |
| `-CpThreshold` | `float` |  | How many mean deviations past the running mean make a change point: 4 when absent. |
| `-Detail` | `switch` |  | Adds every frame to the report. |
| `-ClauseMarks` | [Trex.ClauseMarks](../types/#trexclausemarks) |  | The marks a clause ends at beside its sentence's end: Every when absent. |
| `-Layer` | [Trex.Layer](../types/#trexlayer) |  | At the Super grain, the units read: when absent, Line where detection reads the input as a log, Sentence where it reads prose and Role otherwise; Role, the role cut's; Line, Sentence, Clause, Paragraph or Document, the text's; Record, the records of the cut detection reads the input through; or Partition, the units -Partition gives. |
| `-LineEnds` | [Trex.LineEnds](../types/#trexlineends) |  | Whether a line end ends a sentence or a clause: NoLowercase when absent. |
| `-Partition` | `long[]` |  | The caller's own units at the Super grain, each unit's start and end in turn, in the input's offsets. |
| `-SentenceMarks` | [Trex.SentenceMarks](../types/#trexsentencemarks) |  | The marks a sentence or a clause ends at: NoLowercase when absent. |
| `-Grain` | [Trex.Grain](../types/#trexgrain) |  | The stream read: Byte when absent, Token, or Super, which adds each supertoken's reading over its tile. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from: its text is not copied, and the axis reads the field the input keeps and keeps the one it makes. Each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, as written, as Get-ChildItem pipes them. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |

Writes [Trex.SpectralReport](../types/#trexspectralreport).

## Measure-TrexSeam

Reads the seam axis: where an input divides into units, found where the text before a point stops predicting the text after it, read in both directions, with no dictionary.

-English reads with a model of English letter sequences, so even a short string divides where English does not join its letters, and a unit may be cut inside a token the lexer read. A cut needs a seam strength at least -CutThreshold standard deviations above the input's mean, 0.6 by default. -Lean adds the lean over the bytes and over the significant tokens: which side of each unit is the harder to predict, and how often that side turns. The whole input reads the same at every grain; -Grain Super adds each supertoken's reading over its tile, the supertoken and the bytes back to the one before it, from the seams this call reads. The axis reads bytes, so it takes no atoms.

Alias: `Measure-TxSeam`

```powershell
Measure-TrexSeam [-InputObject] <string> [-Order <uint>] [-Passes <uint>] [-CutThreshold <float>] [-English] [-Detail] [-Lean] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [<CommonParameters>]
Measure-TrexSeam [-Input] <Input> [-Order <uint>] [-Passes <uint>] [-CutThreshold <float>] [-English] [-Detail] [-Lean] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [<CommonParameters>]
Measure-TrexSeam -Path <string[]> [-Order <uint>] [-Passes <uint>] [-CutThreshold <float>] [-English] [-Detail] [-Lean] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [<CommonParameters>]
Measure-TrexSeam -LiteralPath <string[]> [-Order <uint>] [-Passes <uint>] [-CutThreshold <float>] [-English] [-Detail] [-Lean] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-CutThreshold` | `float` |  | How many standard deviations above the input's mean seam strength a cut needs: 0.6 when absent. |
| `-Detail` | `switch` |  | Adds every byte's frame to the report. |
| `-English` | `switch` |  | Reads with a model of English letter sequences. |
| `-ClauseMarks` | [Trex.ClauseMarks](../types/#trexclausemarks) |  | The marks a clause ends at beside its sentence's end: Every when absent. |
| `-Layer` | [Trex.Layer](../types/#trexlayer) |  | At the Super grain, the units read: when absent, Line where detection reads the input as a log, Sentence where it reads prose and Role otherwise; Role, the role cut's; Line, Sentence, Clause, Paragraph or Document, the text's; Record, the records of the cut detection reads the input through; or Partition, the units -Partition gives. |
| `-LineEnds` | [Trex.LineEnds](../types/#trexlineends) |  | Whether a line end ends a sentence or a clause: NoLowercase when absent. |
| `-Partition` | `long[]` |  | The caller's own units at the Super grain, each unit's start and end in turn, in the input's offsets. |
| `-SentenceMarks` | [Trex.SentenceMarks](../types/#trexsentencemarks) |  | The marks a sentence or a clause ends at: NoLowercase when absent. |
| `-Grain` | [Trex.Grain](../types/#trexgrain) |  | The stream read: Byte when absent, Token, or Super, which adds each supertoken's reading over its tile. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from: its text is not copied, and without -English the axis reads the field the input keeps and keeps the one it makes. Each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-Lean` | `switch` |  | Adds the lean over the bytes and over the significant tokens: which side of each unit is the harder to predict, and how often that side turns. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, as written, as Get-ChildItem pipes them. |
| `-Order` | `uint` |  | The longest context over which the entropy is read, in bytes: 3 when absent. |
| `-Passes` | `uint` |  | How many confidence passes to run: one when absent. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |

Writes [Trex.SeamReport](../types/#trexseamreport).

## Measure-TrexMemory

Reads the memory axis: how far an input's bytes and its significant tokens depend on the ones before them.

I(d), the bits a unit tells of the unit d positions on, is read at d = 1, 2, 4, ... up to a quarter of the units, beside chance, the farthest d it stays above twice chance, and its decay fitted as a power of d and as an exponential. The Hurst exponent reads the units' values, a byte's value and a token's magnitude, by detrended fluctuation. The whole input reads the same at every grain; -Grain Super adds each supertoken's reading over its tile, the supertoken and the bytes back to the one before it.

Alias: `Measure-TxMemory`

```powershell
Measure-TrexMemory [-InputObject] <string> [-Library <Library>] [-Grain <Grain>] [<CommonParameters>]
Measure-TrexMemory [-Input] <Input> [-Library <Library>] [-Grain <Grain>] [<CommonParameters>]
Measure-TrexMemory -Path <string[]> [-Library <Library>] [-Grain <Grain>] [<CommonParameters>]
Measure-TrexMemory -LiteralPath <string[]> [-Library <Library>] [-Grain <Grain>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Grain` | [Trex.Grain](../types/#trexgrain) |  | The stream read: Byte when absent, Token, or Super, which adds each supertoken's reading over its tile. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from: its text is not copied, and the axis reads the reading the input keeps and keeps the one it makes. Each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms that decide the lex, in place of the session's. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, as written, as Get-ChildItem pipes them. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |

Writes [Trex.MemoryReport](../types/#trexmemoryreport).

## Measure-TrexRedundancy

Reads the redundancy axis: how much of an input repeats bytes before it.

Each byte's longest earlier copy is the longest run starting there that also starts at an earlier byte, and the greedy parse copies every such run of 4 bytes or more and writes the other bytes as they are. -Surprisal adds what the bytes cost in bits: each byte predicted from the two bytes before it, by the whole input's counts less that byte. The whole input reads the same at every grain; -Grain Super adds each supertoken's reading over its tile, the supertoken and the bytes back to the one before it. The axis reads bytes, so it takes no atoms.

Alias: `Measure-TxRedundancy`

```powershell
Measure-TrexRedundancy [-InputObject] <string> [-Detail] [-Surprisal] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [<CommonParameters>]
Measure-TrexRedundancy [-Input] <Input> [-Detail] [-Surprisal] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [<CommonParameters>]
Measure-TrexRedundancy -Path <string[]> [-Detail] [-Surprisal] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [<CommonParameters>]
Measure-TrexRedundancy -LiteralPath <string[]> [-Detail] [-Surprisal] [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Detail` | `switch` |  | Adds every copy of the parse to the report. |
| `-Surprisal` | `switch` |  | Adds what the bytes cost in bits, each byte predicted from the two bytes before it. |
| `-ClauseMarks` | [Trex.ClauseMarks](../types/#trexclausemarks) |  | The marks a clause ends at beside its sentence's end: Every when absent. |
| `-Layer` | [Trex.Layer](../types/#trexlayer) |  | At the Super grain, the units read: when absent, Line where detection reads the input as a log, Sentence where it reads prose and Role otherwise; Role, the role cut's; Line, Sentence, Clause, Paragraph or Document, the text's; Record, the records of the cut detection reads the input through; or Partition, the units -Partition gives. |
| `-LineEnds` | [Trex.LineEnds](../types/#trexlineends) |  | Whether a line end ends a sentence or a clause: NoLowercase when absent. |
| `-Partition` | `long[]` |  | The caller's own units at the Super grain, each unit's start and end in turn, in the input's offsets. |
| `-SentenceMarks` | [Trex.SentenceMarks](../types/#trexsentencemarks) |  | The marks a sentence or a clause ends at: NoLowercase when absent. |
| `-Grain` | [Trex.Grain](../types/#trexgrain) |  | The stream read: Byte when absent, Token, or Super, which adds each supertoken's reading over its tile. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from: its text is not copied, and the axis reads the copies the input keeps and keeps the ones it makes. Each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, as written, as Get-ChildItem pipes them. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |

Writes [Trex.RedundancyReport](../types/#trexredundancyreport).

## Measure-TrexGravity

Reads the pair field: how much more or less often each type of unit follows another at each gap than chance alone would, and three readings taken from it.

A unit's Strain is its mean potential against the units before it, high where its past pushes it away; the Bound of the cut before it is the attraction across that cut, low where the input holds together least; and its Class groups the types the field treats alike. -Grain Token reads the significant tokens, Byte the bytes and Super the supertokens, the token and super grains lexed with the atoms in force, the session's or -Library's; the byte grain takes no atoms. -Group types each significant token by its text up to a symmetry in place of its kind, a group as Measure-TrexEcho and Measure-TrexOrbit take one, the 255 commonest kept and every other one type more, at the Token grain. -Top sizes the lists of the most strained units and the weakest cuts.

Alias: `Measure-TxGravity`

```powershell
Measure-TrexGravity [-InputObject] <string> [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Group <string>] [-Top <uint>] [-Detail] [-Library <Library>] [<CommonParameters>]
Measure-TrexGravity [-Input] <Input> [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Group <string>] [-Top <uint>] [-Detail] [-Library <Library>] [<CommonParameters>]
Measure-TrexGravity -Path <string[]> [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Group <string>] [-Top <uint>] [-Detail] [-Library <Library>] [<CommonParameters>]
Measure-TrexGravity -LiteralPath <string[]> [-Grain <Grain>] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Group <string>] [-Top <uint>] [-Detail] [-Library <Library>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Detail` | `switch` |  | Adds every unit's frame to the report. |
| `-ClauseMarks` | [Trex.ClauseMarks](../types/#trexclausemarks) |  | The marks a clause ends at beside its sentence's end: Every when absent. |
| `-Layer` | [Trex.Layer](../types/#trexlayer) |  | At the Super grain, the units read: when absent, Line where detection reads the input as a log, Sentence where it reads prose and Role otherwise; Role, the role cut's; Line, Sentence, Clause, Paragraph or Document, the text's; Record, the records of the cut detection reads the input through; or Partition, the units -Partition gives. |
| `-LineEnds` | [Trex.LineEnds](../types/#trexlineends) |  | Whether a line end ends a sentence or a clause: NoLowercase when absent. |
| `-Partition` | `long[]` |  | The caller's own units at the Super grain, each unit's start and end in turn, in the input's offsets. |
| `-SentenceMarks` | [Trex.SentenceMarks](../types/#trexsentencemarks) |  | The marks a sentence or a clause ends at: NoLowercase when absent. |
| `-Grain` | [Trex.Grain](../types/#trexgrain) |  | The stream read: Token when absent, Byte or Super. |
| `-Group` | `string` |  | The symmetry under which each significant token's text is read, the tokens typed by it in place of their kinds, at the Token grain; their kinds when absent. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from, its text not copied; each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms that decide the lex at the Token and Super grains, in place of the session's; the byte grain reads bytes and takes none. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, as written, as Get-ChildItem pipes them. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |
| `-Top` | `uint` |  | How many of the most strained units and the weakest cuts the report lists: 8 when absent. |

Writes [Trex.GravityReport](../types/#trexgravityreport).

## Measure-TrexContext

Reads the context axis: each token read against what surrounds it.

-Fold names the context as `\N{>+1:F}` names it: Window, the tokens before it; Unit, the supertoken holding it; Units, the window of supertokens ending there; Enclosing, the heads of the brackets around it; Echo, its key's earlier occurrences; Regime, the tokens since the texture last changed; Phase, the earlier tokens at its column of the record period; Key, the values bound to its key before. Every frame carries each axis's reading over the tokens its context folds. -TokenWindow and -UnitWindow set the windows, 32 tokens and 8 supertokens when absent, and the lex reads the atoms in force, the session's or -Library's.

Alias: `Measure-TxContext`

```powershell
Measure-TrexContext [-InputObject] <string> [-Fold <ContextFold>] [-TokenWindow <uint>] [-UnitWindow <uint>] [-Detail] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexContext [-Input] <Input> [-Fold <ContextFold>] [-TokenWindow <uint>] [-UnitWindow <uint>] [-Detail] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexContext -Path <string[]> [-Fold <ContextFold>] [-TokenWindow <uint>] [-UnitWindow <uint>] [-Detail] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexContext -LiteralPath <string[]> [-Fold <ContextFold>] [-TokenWindow <uint>] [-UnitWindow <uint>] [-Detail] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-ClauseMarks` | [Trex.ClauseMarks](../types/#trexclausemarks) |  | The marks a clause ends at beside its sentence's end: Every when absent. |
| `-Detail` | `switch` |  | Adds every token's context and every supertoken's agreement to the report. |
| `-Layer` | [Trex.Layer](../types/#trexlayer) |  | The supertokens read: when absent, Line where detection reads the input as a log, Sentence where it reads prose and Role otherwise; Role, the role cut's; Line, Sentence, Clause, Paragraph or Document, the text's; Record, the records of the cut detection reads the input through; or Partition, the units -Partition gives. |
| `-LineEnds` | [Trex.LineEnds](../types/#trexlineends) |  | Whether a line end ends a sentence or a clause: NoLowercase when absent. |
| `-Partition` | `long[]` |  | The caller's own supertokens, each unit's start and end in turn, in the input's offsets. |
| `-SentenceMarks` | [Trex.SentenceMarks](../types/#trexsentencemarks) |  | The marks a sentence or a clause ends at: NoLowercase when absent. |
| `-Fold` | [Trex.ContextFold](../types/#trexcontextfold) |  | The context read: Window when absent. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from, its text not copied; each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms that decide the lex, in place of the session's. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, as written, as Get-ChildItem pipes them. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |
| `-TokenWindow` | `uint` |  | The significant tokens a window folds: 32 when absent. The window before a token is the one ending at the token before it. |
| `-UnitWindow` | `uint` |  | The supertokens the unit window folds: 8 when absent. |

Writes [Trex.ContextReport](../types/#trexcontextreport).

## Measure-TrexUnits

Reads the units of a layer, each against the others.

A unit's Echo is the nearest earlier unit of its key and Echoes how many earlier units are of it: under -Key Text, the default, its text as written; Folded, its text case folded; or Orbit, its significant tokens in order, each under -Group, identity when absent, a group as Measure-TrexEcho takes one. Its Shape and Shapes are the same over its tokens' shape classes. Each unit also carries the Seam strength of the cut before it and the Bound of the cut after it in the pair field over the layer's units. -Below names the layer whose units each unit contains, as -Layer names one but Partition: its Holds gives the units inside it, those crossing its end, and the fewest, most and mean significant tokens of those inside. -SentenceMarks, -LineEnds and -ClauseMarks are given to whichever of the two layers reads by them, and the lex reads the atoms in force, the session's or -Library's.

Alias: `Measure-TxUnits`

```powershell
Measure-TrexUnits [-InputObject] <string> [-Layer <Layer>] [-Below <Layer>] [-Key <UnitKey>] [-Group <string>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexUnits [-Input] <Input> [-Layer <Layer>] [-Below <Layer>] [-Key <UnitKey>] [-Group <string>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexUnits -Path <string[]> [-Layer <Layer>] [-Below <Layer>] [-Key <UnitKey>] [-Group <string>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
Measure-TrexUnits -LiteralPath <string[]> [-Layer <Layer>] [-Below <Layer>] [-Key <UnitKey>] [-Group <string>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [-Library <Library>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-Below` | [Trex.Layer](../types/#trexlayer) |  | The layer whose units each unit contains, named as -Layer names one but Partition. |
| `-ClauseMarks` | [Trex.ClauseMarks](../types/#trexclausemarks) |  | The marks a clause ends at beside its sentence's end: Every when absent. |
| `-Group` | `string` |  | With -Key Orbit, the symmetry each token is read under: identity when absent. |
| `-Input` | [Trex.Input](../types/#trexinput) | By value | A Trex.Input from New-TrexInput to read, as the string it was made from, its text not copied; each input piped in is read on its own. |
| `-InputObject` | `string` | Via `-PipedLine` | The text to read; each string piped in is read on its own. |
| `-Key` | [Trex.UnitKey](../types/#trexunitkey) |  | What two units of one key share: Text when absent. |
| `-Layer` | [Trex.Layer](../types/#trexlayer) |  | The units read: when absent, Line where detection reads the input as a log, Sentence where it reads prose and Role otherwise; Role, the role cut's; Line, Sentence, Clause, Paragraph or Document, the text's; Record, the records of the cut detection reads the input through; or Partition, the units -Partition gives. |
| `-Library` | [Trex.Library](../types/#trexlibrary) |  | The atoms that decide the lex, in place of the session's. |
| `-LineEnds` | [Trex.LineEnds](../types/#trexlineends) |  | Whether a line end ends a sentence or a clause: NoLowercase when absent. |
| `-LiteralPath` | `string[]` | By name | Files or directories to read, as written, as Get-ChildItem pipes them. |
| `-Partition` | `long[]` |  | The caller's own units, each unit's start and end in turn, in the input's offsets. |
| `-Path` | `string[]` |  | Files or directories to read; wildcards expand. |
| `-SentenceMarks` | [Trex.SentenceMarks](../types/#trexsentencemarks) |  | The marks a sentence or a clause ends at: NoLowercase when absent. |

Writes [Trex.UnitsReport](../types/#trexunitsreport).

## Measure-TrexSiblings

Reads the siblings axis: compares a set of files of one kind, where they match and where they differ.

Every file -Path or -LiteralPath names, or a directory's walk finds, is one file of the set, decoded the way a scan decodes a file, and files piped in join the one set. A binary file, one with a NUL byte, is named in an error and left out of the set. By position, the default, at each byte offset, line number and significant token number, and by each token's kind, the report counts the positions in two files or more, how many of those match in every file with the position and how many differ, the positions from the start where every file matches, and the longest run of matching positions. The whole set reads the same at every grain; -Grain Super adds each supertoken of the first file read over its tile, the supertoken and the bytes back to the one before it: its token positions compared by text and by kind, the last tile also reading the positions past the first file's last token.

-By Content pairs each file's lines, significant tokens and supertokens with the first file's, in order and as many as possible, two units pairing where their text is the same apart from digits, and writes a Trex.PairedSiblingsReport that compares the set at each kind of unit: a unit of the first file is a position in every file with a unit paired with it, and an unpaired unit of another file a position of that file alone. The supertokens pair first, and the tokens then within each run of paired supertokens and each stretch between two; -Exact pairs the tokens over the whole streams instead, as many as any pairing in order gives. -Grain Super adds each supertoken of the first file over its tile, its lines and its tokens compared.

-Layer names the supertokens read at the Super grain, as the other axes take it. -By Content cuts each file into the layer's units alone, so there it reads the role cut or a text layer, and refuses Partition and Record, which are units of the first file.

Alias: `Measure-TxSiblings`

```powershell
Measure-TrexSiblings [-Path] <string[]> [-Grain <Grain>] [-By <SiblingComparison>] [-Exact] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [<CommonParameters>]
Measure-TrexSiblings -LiteralPath <string[]> [-Grain <Grain>] [-By <SiblingComparison>] [-Exact] [-Layer <Layer>] [-SentenceMarks <SentenceMarks>] [-LineEnds <LineEnds>] [-ClauseMarks <ClauseMarks>] [-Partition <long[]>] [<CommonParameters>]
```

| Parameter | Type | Pipeline | Description |
|---|---|---|---|
| `-By` | [Trex.SiblingComparison](../types/#trexsiblingcomparison) |  | How the files are compared: Position when absent, or Content, which pairs each file's units with the first file's and writes a Trex.PairedSiblingsReport. |
| `-Exact` | `switch` |  | With -By Content, pairs the tokens over the whole streams, as many as any pairing in order gives, in place of within the paired supertokens. |
| `-ClauseMarks` | [Trex.ClauseMarks](../types/#trexclausemarks) |  | The marks a clause ends at beside its sentence's end: Every when absent. |
| `-Layer` | [Trex.Layer](../types/#trexlayer) |  | At the Super grain, the units read: when absent, Line where detection reads the input as a log, Sentence where it reads prose and Role otherwise; Role, the role cut's; Line, Sentence, Clause, Paragraph or Document, the text's; Record, the records of the cut detection reads the input through; or Partition, the units -Partition gives. |
| `-LineEnds` | [Trex.LineEnds](../types/#trexlineends) |  | Whether a line end ends a sentence or a clause: NoLowercase when absent. |
| `-Partition` | `long[]` |  | The caller's own units at the Super grain, each unit's start and end in turn, in the input's offsets. |
| `-SentenceMarks` | [Trex.SentenceMarks](../types/#trexsentencemarks) |  | The marks a sentence or a clause ends at: NoLowercase when absent. |
| `-Grain` | [Trex.Grain](../types/#trexgrain) |  | The stream read: Byte when absent, Token, or Super, which adds each supertoken of the first file read over its tile. |
| `-LiteralPath` | `string[]` | By name | The files or directories, as written, as Get-ChildItem pipes them. |
| `-Path` | `string[]` | By value | The files, or directories whose files, make the set; wildcards expand. |

Writes [Trex.SiblingsReport](../types/#trexsiblingsreport), or [Trex.PairedSiblingsReport](../types/#trexpairedsiblingsreport) with -By Content.

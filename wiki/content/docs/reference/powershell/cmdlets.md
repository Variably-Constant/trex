---
title: All cmdlets
linkTitle: All cmdlets
weight: 2
---

## Find text and files

| Cmdlet | What it does |
|---|---|
| [`Select-TrexMatch`](../matching/#select-trexmatch) | Finds the matches of a pattern in text, files and folders. |
| [`Test-TrexMatch`](../matching/#test-trexmatch) | Returns `$true` if a pattern matches. |
| [`Get-TrexLine`](../matching/#get-trexline) | Returns the first lines, the last lines or a range of lines. |
| [`New-TrexPattern`](../matching/#new-trexpattern) | Makes a pattern object that you can use many times. |
| [`New-TrexInput`](../matching/#new-trexinput) | Keeps a text, so that TREX analyzes it only once. |
| [`Get-TrexFile`](../matching/#get-trexfile) | Lists the files that a search of a folder reads. |
| [`Get-TrexFileType`](../matching/#get-trexfiletype) | Lists the names for `-FileType`. |
| [`New-TrexIndex`](../matching/#new-trexindex) | Makes an index of a folder, for faster searches. |
| [`Get-TrexIndex`](../matching/#get-trexindex) | Describes the index of a folder. |

## Change and count

| Cmdlet | What it does |
|---|---|
| [`Edit-TrexText`](../rewriting/#edit-trextext) | Replaces the matches in text or files. |
| [`Protect-TrexText`](../rewriting/#protect-trextext) | Masks the matches, such as card numbers. |
| [`Group-TrexMatch`](../grouping/#group-trexmatch) | Counts the matches in groups, and calculates sums and averages. |

## Records, tokens and patterns

| Cmdlet | What it does |
|---|---|
| [`Get-TrexToken`](../records/#get-trextoken) | Lists the tokens of a text, with their kinds and values. |
| [`Get-TrexDetection`](../records/#get-trexdetection) | Finds out what type a file or a text has. |
| [`Get-TrexRecord`](../records/#get-trexrecord) | Splits a text into records, such as paragraphs. |
| [`Get-TrexRecordShape`](../records/#get-trexrecordshape) | Lists the different forms of the lines in a log. |
| [`Find-TrexRecord`](../records/#find-trexrecord) | Finds records that have several patterns, or do not have one. |
| [`ConvertTo-TrexPattern`](../records/#convertto-trexpattern) | Makes a pattern from examples. |
| [`ConvertFrom-TrexText`](../records/#convertfrom-trextext) | Makes an object from each line of a text. |
| [`ConvertTo-TrexLiteral`](../records/#convertto-trexliteral) | Makes a pattern for an exact text. |

## Rules

| Cmdlet | What it does |
|---|---|
| [`Get-TrexRule`](../rules/#get-trexrule) | Lists the rules. |
| [`Invoke-TrexRule`](../rules/#invoke-trexrule) | Checks text or files with rules. |
| [`ConvertTo-TrexSarif`](../rules/#convertto-trexsarif) | Writes the findings in the SARIF format. |

## Names and settings

| Cmdlet | What it does |
|---|---|
| [`Register-TrexAtom`](../atoms/#register-trexatom) | Gives a pattern a name. |
| [`Import-TrexAtom`](../atoms/#import-trexatom) | Reads the names from a pattern file. |
| [`Get-TrexAtom`](../atoms/#get-trexatom) | Lists the names. |
| [`Test-TrexAtom`](../atoms/#test-trexatom) | Runs the tests of the names. |
| [`Unregister-TrexAtom`](../atoms/#unregister-trexatom) | Removes names. |
| [`New-TrexLibrary`](../atoms/#new-trexlibrary) | Makes a set of names that is separate from the session. |
| [`Register-TrexLens`](../atoms/#register-trexlens) | Gives a lens a name. |
| [`Get-TrexLens`](../atoms/#get-trexlens) | Lists the lenses. |
| [`Get-TrexClock`](../atoms/#get-trexclock) | Returns the time that patterns such as `\T{age<2h}` use. |
| [`Set-TrexClock`](../atoms/#set-trexclock) | Changes this time, the time zone and the order of dates. |
| [`Get-TrexInfo`](../atoms/#get-trexinfo) | Returns the version, and whether a GPU can be used. |
| [`Set-TrexLatticeMemory`](../atoms/#set-trexlatticememory) | Limits the memory for kept results. |

## Axes

| Cmdlet | What it measures |
|---|---|
| [`Measure-TrexClock`](../axes/#measure-trexclock) | How the times in a log move. |
| [`Measure-TrexContext`](../axes/#measure-trexcontext) | The values that a token is compared with. |
| [`Measure-TrexEcho`](../axes/#measure-trexecho) | Repeated words and values. |
| [`Measure-TrexFlow`](../axes/#measure-trexflow) | Whether values rise or fall. |
| [`Measure-TrexGravity`](../axes/#measure-trexgravity) | How well each token fits the tokens around it. |
| [`Measure-TrexMagnitude`](../axes/#measure-trexmagnitude) | The size of numbers, and unusual ones. |
| [`Measure-TrexMemory`](../axes/#measure-trexmemory) | How much one place of a file shows about later places. |
| [`Measure-TrexObservation`](../axes/#measure-trexobservation) | Places where one kind of text ends and another one starts. |
| [`Measure-TrexOrbit`](../axes/#measure-trexorbit) | Different spellings of one value. |
| [`Measure-TrexRedundancy`](../axes/#measure-trexredundancy) | Copies of earlier text. |
| [`Measure-TrexRelation`](../axes/#measure-trexrelation) | Tokens that belong to each other. |
| [`Measure-TrexSeam`](../axes/#measure-trexseam) | The places where a text divides into parts. |
| [`Measure-TrexShape`](../axes/#measure-trexshape) | The forms of lines and tokens, and tables. |
| [`Measure-TrexSiblings`](../axes/#measure-trexsiblings) | What several files have in common. |
| [`Measure-TrexSpectral`](../axes/#measure-trexspectral) | The kind of text, and how evenly the bytes are used. |
| [`Measure-TrexStress`](../axes/#measure-trexstress) | How deep brackets are nested. |
| [`Measure-TrexUnits`](../axes/#measure-trexunits) | Units such as lines and sentences, compared with earlier ones. |

## Streams and other tools

| Cmdlet | What it does |
|---|---|
| [`New-TrexStreamScanner`](../streams/#new-trexstreamscanner) | Searches text that arrives in pieces. |
| [`New-TrexGrammar`](../streams/#new-trexgrammar) | Makes a grammar object. |
| [`Invoke-TrexGrammar`](../streams/#invoke-trexgrammar) | Reads a text with a grammar. |
| [`New-TrexBpe`](../streams/#new-trexbpe) | Trains a subword tokenizer. |
| [`Import-TrexBpe`](../streams/#import-trexbpe) | Reads a subword tokenizer from a file. |
| [`Export-TrexBpe`](../streams/#export-trexbpe) | Writes a subword tokenizer to a file. |
| [`ConvertTo-TrexBpe`](../streams/#convertto-trexbpe) | Splits a text into subwords. |
| [`New-TrexPrefilter`](../streams/#new-trexprefilter) | Makes a filter that tests whether a text can contain a word. |
| [`Test-TrexPrefilter`](../streams/#test-trexprefilter) | Tests words with such a filter. |

---
title: Objects and values
linkTitle: Objects and values
weight: 4
---

The cmdlets return objects, and not text. This page shows what a match contains, and how to use its values:

```console
$ cat orders.log
2026-03-02 09:14:07 order 4411 from 10.0.0.7 took 320ms
2026-03-02 09:15:40 order 4412 from 10.0.0.12 took 1450ms
```

## A match

This pattern saves three values, `id`, `client` and `took`:

```powershell
PS> $found = Select-TrexMatch '"order" \N:id .*? \I:client .*? \R:took' -Path ./orders.log
PS> $found | Format-Table LineNumber, Column, Text

LineNumber Column Text
---------- ------ ----
         1     21 order 4411 from 10.0.0.7 took 320ms
         2     21 order 4412 from 10.0.0.12 took 1450ms

PS> $found[1].Captures.client
10.0.0.12
```

`Captures` contains the text of each saved value. `Groups` also has the kind, the position and the typed value:

```powershell
PS> $found[1].Groups | Format-Table Name, Text, Kind, Value

Name   Text      Kind     Value
----   ----      ----     -----
client 10.0.0.12 ip       10.0.0.12
id     4412      number   4412
took   1450ms    duration 00:00:01.4500000
```

The names are sorted. [Match](../types/matches-and-files/#match) lists all properties.

## The types of values

| Kind of token | Example | Type of `Value` |
|---|---|---|
| Number, percentage | `42`, `85%` | `long`, or `decimal` for a fraction. |
| Money | `$12.50` | `decimal` |
| Size | `10MB` | `long`, in bytes. |
| Duration | `1450ms` | `TimeSpan` |
| Time | `2026-03-02T09:14:07Z` | `DateTimeOffset` |
| Address, version | `10.0.0.7`, `3.2.1` | `string`, in its usual spelling. |
| Other kinds | `error`, `"a text"` | `$null`. Use `Text`. |

The types make it easy to calculate. This is the average duration:

```powershell
PS> $durations = $found | ForEach-Object { ($_.Groups | Where-Object Name -eq took).Value }
PS> ($durations | Measure-Object -Property TotalMilliseconds -Average).Average
885
```

## Positions

`Start` and `Length` count the characters of a .NET string, so `Substring` returns the match:

```powershell
PS> $text = Get-Content -Path ./orders.log -Raw
PS> $match = Select-TrexMatch '\I' $text | Select-Object -First 1
PS> $text.Substring($match.Start, $match.Length)
10.0.0.7
```

`LineNumber` and `Column` start at 1. With [bytes](../common-parameters/#bytes) as the input, `Start` and `Length` count bytes.

## Errors

An error has the usual .NET type, so `try` and `catch` can separate the cases:

| Type | Reason |
|---|---|
| `ArgumentException` | A pattern or a parameter is wrong. |
| `IOException` | A file cannot be read or written. |
| `InvalidDataException` | A text does not have the form that the cmdlet needs. |
| `InvalidOperationException` | The object or the input cannot do this. |
| `ObjectDisposedException` | A stream scanner was used after its end. |
| `InsufficientMemoryException` | The memory is not sufficient. |

A search without a match is not an error. With `-RequireMatch`, it is one.

## Changes to files

`Edit-TrexText` and `Protect-TrexText` return the new text. They write a file only with `-InPlace`. Every cmdlet that writes files
or changes settings has `-WhatIf` and `-Confirm`.

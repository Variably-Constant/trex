---
title: PowerShell
linkTitle: PowerShell
weight: 13
sidebar:
  open: true
---

`Trex` is a PowerShell module with 61 cmdlets. They do the same as the `trex` command, and return objects that you can sort,
filter and calculate with:

```powershell
Install-Module Trex
```

The module works in PowerShell 7 on Windows x64, Linux x64 and macOS arm64, and in Windows PowerShell 5.1. On Linux, it needs
glibc 2.34 or later, as in Debian 12, Ubuntu 22.04 and RHEL 9.

## A first search

```console
$ cat server.log
2026-03-02 08:00:01 INFO 10.0.0.7 loaded in 120ms
2026-03-02 08:00:09 ERROR 10.0.0.12 failed after 1450ms
2026-03-02 08:01:30 INFO 10.0.0.7 loaded in 2100ms
```

`Select-TrexMatch` finds the matches of a pattern. `\R{>1s}` is a duration of more than one second, and `:took` saves it under
a name:

```powershell
PS> $slow = Select-TrexMatch '\R{>1s}:took' -Path ./server.log
PS> $slow | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         2 1450ms
         3 2100ms
```

A saved value has a .NET type. A duration is a `TimeSpan`, so PowerShell can calculate with it:

```powershell
PS> ($slow.Groups.Value | Measure-Object -Property TotalSeconds -Maximum).Maximum
2.1
```

Write patterns in single quotes. In double quotes, PowerShell replaces names that start with `$`.

## Pages

| Page | Contents |
|---|---|
| [All cmdlets](cmdlets/) | One line about each cmdlet. |
| [Common parameters](common-parameters/) | Parameters that many cmdlets have, such as `-Path` and `-Tail`. |
| [Objects and values](objects-and-values/) | What a match contains, the types of values, positions and errors. |
| [Matching](matching/) | Finding text and files, pattern objects, and indexes. |
| [Rewriting](rewriting/) | Changing text, and masking private data. |
| [Grouping](grouping/) | Counting matches, with sums, averages and percentiles. |
| [Records and tokens](records/) | Tokens, records, file types, and patterns made from examples. |
| [Rules](rules/) | Checking files with rules. |
| [Names and settings](atoms/) | Your own names for patterns, the clock, and the memory. |
| [Axes](axes/) | Measuring one property of a text, such as its nesting depth. |
| [Streams and other tools](streams/) | Text that arrives in pieces, grammars, subword tokenizers and prefilters. |
| [Types](types/) | The properties of the objects. |
| [Build the module](build-the-module/) | Making the module from the source code. |

## Short names and help

Each cmdlet has a second name with `Tx`: `Select-TxMatch` is the same as `Select-TrexMatch`.

`Get-Help Select-TrexMatch -Full` prints every parameter in PowerShell, and `Get-Help Select-TrexMatch -Online` opens its page
on this site.

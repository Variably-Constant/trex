---
title: Rules and names
linkTitle: Rules and names
weight: 3
---

These are the objects of the cmdlets for [rules](../../rules/) and for [names and settings](../../atoms/). The example uses this
rules file:

```console
$ cat rules.trex
rule old_name error "write fetch_price in place of get_price" = "get_price"
fix old_name = fetch_price
```

## Finding

One result of [Invoke-TrexRule](../../rules/#invoke-trexrule):

```powershell
PS> Invoke-TrexRule 'cost = get_price(4)' -RuleFile ./rules.trex | Format-List Rule, Severity, Message, Region, Text, Fix

Rule     : old_name
Severity : Error
Message  : write fetch_price in place of get_price
Region   : 1:8
Text     : get_price
Fix      : fetch_price
```

| Property | Type | Contents |
|---|---|---|
| `Rule` | `string` | The name of the rule. |
| `Severity` | [Severity](../enumerations/) | `Error`, `Warning` or `Note`. |
| `Message` | `string` | The message of the rule. |
| `Path` | `string` | The file. It is empty for text. |
| `Region` | [Region](#region) | The lines and columns. |
| `Start`, `Length` | `long` | The position, in characters or in bytes. |
| `Text` | `string` | The text that the rule found. |
| `Captures` | Hash table | The text of each saved value. |
| `Fix` | `string` | The new text, or `$null` if the rule has no fix. |
| `FixRegion` | [Region](#region) | The place that the new text replaces. |
| `Definition` | [Rule](#rule) | The rule itself. |
| `Bytes` | `byte[]` | The bytes of the text, with `-Bytes`. |
| `LongestEnd` | `long` | The end of the longest possible match, with `-LongestEnd`. |

## Region

The start and the end of a finding. All numbers start at 1:

| Property | Contents |
|---|---|
| `Line`, `Column` | The first character. |
| `EndLine`, `EndColumn` | The character after the last one. |

## Rule

One rule from [Get-TrexRule](../../rules/#get-trexrule):

| Property | Type | Contents |
|---|---|---|
| `Name` | `string` | The name. |
| `Severity` | [Severity](../enumerations/) | `Error`, `Warning` or `Note`. |
| `Message` | `string` | The message, as it is in the file. |
| `Pattern` | `string` | The pattern. |
| `Fix` | `string` | The new text for each match. |
| `Files` | `string[]` | The file names for the rule, such as `*.py`. |
| `Meta` | Hash table | The values of the `meta` lines. |
| `Tags` | `string[]` | The values of `meta.tags`. |
| `File`, `Line` | `string`, `long` | The file and the line of the rule. |

## Atom

One name from [Get-TrexAtom](../../atoms/#get-trexatom):

| Property | Type | Contents |
|---|---|---|
| `Name` | `string` | The name, for `\{name}` in a pattern. |
| `Form` | [AtomForm](../enumerations/) | How the name is made, such as `Kind`. |
| `Definition` | `string` | The pattern or the regular expression. |
| `Source` | `string` | `session`, `library`, `shipped`, or the pattern file. |
| `Description` | `string` | For a name in TREX, what it finds. |

## AtomTest

The result of one `test` line, from [Test-TrexAtom](../../atoms/#test-trexatom):

| Property | Type | Contents |
|---|---|---|
| `Name` | `string` | The name that the line tests. |
| `Passed` | `bool` | `$true` if all texts have the expected result. |
| `Accepts`, `Rejects` | `string[]` | The texts of the line. |
| `Failures` | `string[]` | The reasons for wrong results. |
| `File` | `string` | The pattern file. |

## Lens

One lens from [Get-TrexLens](../../atoms/#get-trexlens):

| Property | Type | Contents |
|---|---|---|
| `Name` | `string` | The name. |
| `Kind` | `string` | `cut`, `unwrap` or `mixed`. |
| `Source` | `string` | `shipped`, `session`, `library`, or the pattern file. |
| `What` | `string` | A description, or the expression of your own lens. |

## LensTest

The result of one `test lens` line. It has the same properties as [AtomTest](#atomtest): `Name`, `Passed`, `Accepts`, `Rejects`,
`Failures` and `File`.

## Library

A set of names from [New-TrexLibrary](../../atoms/#new-trexlibrary). `Names` lists the names, and `Files` lists the pattern files.
`Declare(line)` adds one line of a pattern file.

## Clock

The settings from [Get-TrexClock](../../atoms/#get-trexclock):

| Property | Type | Contents |
|---|---|---|
| `Now` | `DateTimeOffset` | The time for conditions such as `\T{age<1h}`. |
| `Fixed` | `bool` | `$true` if `Set-TrexClock -Now` set the time. |
| `TimeZoneOffset` | `TimeSpan` | The time zone of times without one. |
| `DateOrder` | [DateOrder](../enumerations/) | The order of the numbers in `03/04/2026`. |

## Info

The result of [Get-TrexInfo](../../atoms/#get-trexinfo). `Version` is the version of TREX, and `DeviceAvailable` is `$true` if TREX can
use an NVIDIA GPU.

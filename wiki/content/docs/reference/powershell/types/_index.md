---
title: Types
linkTitle: Types
weight: 90
---

The cmdlets return objects. These pages list the properties of each type of object. The full name of a type starts with `Trex.`:

```powershell
PS> $token = Get-TrexToken '1450ms'
PS> $token.GetType().FullName
Trex.Token

PS> $token | Format-List Kind, Text, Start, Length, Value

Kind   : duration
Text   : 1450ms
Start  : 0
Length : 6
Value  : 00:00:01.4500000
```

For some types, PowerShell prints only the most important properties. `Format-List *` prints every property.

| Page | Types |
|---|---|
| [Matches and files](matches-and-files/) | `Match`, `Capture`, `Group`, `Line`, `File`, `Pattern`, `Input` and others. |
| [Tokens and records](tokens-and-records/) | `Token`, `Unit`, `Detection`, `Record`, `RecordShape`, `BuiltPattern` and others. |
| [Rules and names](rules-and-names/) | `Finding`, `Rule`, `Atom`, `Lens`, `Library`, `Clock` and others. |
| [Grammars, tokenizers and prefilters](tools/) | `Grammar`, `ParseNode`, `Bpe`, `Prefilter` and others. |
| [Reports of the axes](axis-reports/) | The report of each `Measure-` cmdlet. |
| [Enumerations](enumerations/) | The names that parameters such as `-Grain` accept. |

## Objects that use other memory

`Pattern`, `Input`, `Library`, `Grammar`, `Bpe`, `Prefilter` and `StreamScanner` keep their data outside the memory of .NET.
PowerShell frees this memory after the last use of the object. `Dispose()` frees it immediately, which helps with large inputs:

```powershell
PS> $text = New-TrexInput 'a large text'
PS> $text.Dispose()
PS> $text.IsDisposed
True
```

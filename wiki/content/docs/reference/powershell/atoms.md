---
title: Names and settings
linkTitle: Names, settings
weight: 60
---

You can give a pattern a name, such as `ticket`. The pattern `\{ticket}` then finds your ticket numbers in every cmdlet of the
session. A [library](#new-trexlibrary) is a set of names that is separate from the session.

The examples use these two files:

```console
$ cat support.trex
kind ticket = \W "-" \N
shape customer = `C\d{5}`
test ticket accepts "HD-204" rejects "HD204"
$ cat support.log
2026-03-02 08:00:01 HD-204 opened for C10482
2026-03-02 08:00:09 HD-205 opened for C10007
2026-03-02 08:01:30 HD-204 closed
```

## Register-TrexAtom

Gives a pattern a name:

```powershell
PS> Register-TrexAtom room -Kind '"room" \N' -Accepts 'room 12' -Rejects 'floor 12'
PS> Select-TrexMatch '\{room}' 'meet in room 12 at noon' -Raw
room 12
```

There are three forms. [Kinds](../../pattern-files/kinds/), [shapes](../../pattern-files/shapes/) and
[sub-patterns](../../pattern-files/sub-patterns/) explain them with examples:

| Parameter | Effect |
|---|---|
| `-Kind` | A pattern. All tokens of a match become one token with this name. |
| `-Shape 'C\d{5}'` | A regular expression for the characters of one token. It needs a largest length. |
| `-Pattern` | A part of a pattern. TREX puts it in the place of the name. |

| Parameter | Effect |
|---|---|
| `-Name` | The name. It can have letters, digits and `_`. |
| `-After` | With `-Shape`, uses the shape only where TREX does not find another kind of token. |
| `-Prefix` | With `-Shape`, allows the [start of a longer word](../../pattern-files/shapes/#the-start-of-a-longer-word). |
| `-Accepts` | Texts that the name must match as a whole. [Test-TrexAtom](#test-trexatom) checks them. |
| `-Rejects` | Texts in which the name must not match. |
| `-Force` | Replaces a name that exists. |
| `-PassThru` | Returns the name as an [Atom](../types/rules-and-names/#atom) object. |
| `-Library` | Adds the name to a library, and not to the session. |

## Import-TrexAtom

Reads all names of a [pattern file](../../pattern-files/) into the session:

```powershell
PS> Import-TrexAtom ./support.trex
PS> Select-TrexMatch '\{customer}' -Path ./support.log -Raw
C10482
C10007
```

| Parameter | Effect |
|---|---|
| `-Path`, `-LiteralPath` | One or more files, or a folder of `.trex` files. |
| `-Library` | Adds the names to a library, and not to the session. |
| `-PassThru` | Returns an object for each name. |

After a change to the file, import it again. If the session already has one of the names from another source, the cmdlet writes an
error and imports nothing.

## Get-TrexAtom

Lists the names of the session. With `-Shipped`, it lists the names that TREX has without a file:

```powershell
PS> Get-TrexAtom | Format-Table Name, Form, Definition

Name      Form Definition
----      ---- ----------
room      Kind "room" \N
ticket    Kind \W "-" \N
customer Shape `C\d{5}`

PS> Get-TrexAtom docker* -Shipped | Format-Table Name, Form

Name         Form
----         ----
docker_image Kind
```

| Parameter | Effect |
|---|---|
| `-Name docker*` | Lists only such names. |
| `-Shipped` | Lists the [names in TREX](../../pattern-files/shipped-names/). |
| `-Library` | Lists the names of a library. |

## Test-TrexAtom

Runs the tests of the names. A test comes from `-Accepts` and `-Rejects`, or from a `test` line of a pattern file:

```powershell
PS> $broken = New-TrexLibrary -Declaration 'kind ticket = \W "-" \N', 'test ticket accepts "HD204"'
PS> Test-TrexAtom -Library $broken | Format-List Name, Passed, Failures

Name     : ticket
Passed   : False
Failures : {accepts "HD204": no match
             tokens: word "HD204"}
```

`Failures` gives the reason, and the tokens of the text.

| Parameter | Effect |
|---|---|
| `-Name ticket` | Tests only this name. It can have the wildcards `*` and `?`. |
| `-Quiet` | Returns only `$true` or `$false` for all tests together. |
| `-Shipped` | Tests the names in TREX. |
| `-Library` | Tests the names of a library. |

## Unregister-TrexAtom

Removes names from the session:

```powershell
PS> Unregister-TrexAtom room
PS> Unregister-TrexAtom -Path ./support.trex
PS> @(Get-TrexAtom).Count
0
```

| Parameter | Effect |
|---|---|
| `-Name` | Names from `Register-TrexAtom`. |
| `-Path` | All names from this file or folder. Names from a file can only be removed together. |
| `-All` | All names. |
| `-Library` | Removes the names from a library. |

A name stays if another name uses it, and the cmdlet writes an error. Remove both names with one command.

## New-TrexLibrary

Makes a set of names that is separate from the session. `-Library` gives it to another cmdlet:

```powershell
PS> $names = New-TrexLibrary -Path ./support.trex -Declaration 'let floor = "floor" \N'
PS> $names.Names -join ', '
ticket, customer, floor

PS> Select-TrexMatch '\{ticket} "opened"' -Path ./support.log -Library $names -Raw
HD-204 opened
HD-205 opened
```

| Parameter | Effect |
|---|---|
| `-Path` | One or more pattern files, or a folder of `.trex` files. |
| `-Declaration` | Lines of a pattern file, as strings. |
| `-FromSession` | Starts with a copy of the names of the session. |
| `-Bytes` | Reads the patterns of the library as regular expressions for the bytes of a file. |
| `-Decode` | With `-Bytes`, converts a file to text first. |

`$names.Declare('let id = \N')` adds a line later. The method has the same effect as `-Declaration`.

## Register-TrexLens

Gives a name to a [lens expression](../../records/lenses/#combine-lenses). `-Lens` and other expressions can then use the name:

```powershell
PS> Register-TrexLens packed 'base64 gzip json'
PS> Get-TrexLens packed | Format-Table Name, Kind, Source, What

Name   Kind Source  What
----   ---- ------  ----
packed cut  session base64 gzip json
```

| Parameter | Effect |
|---|---|
| `-Name` | The name. It can have letters, digits and `_`. |
| `-Expression` | The lens expression. |
| `-Force` | Replaces a lens that exists. |
| `-PassThru` | Returns the lens as an object. |
| `-Library` | Adds the lens to a library, and not to the session. |

## Get-TrexLens

Lists the [lenses in TREX](../../records/list-of-lenses/) and your own ones:

```powershell
PS> Get-TrexLens *64* | Format-Table Name, Kind, Source

Name   Kind   Source
----   ----   ------
base64 unwrap shipped
```

`Kind` is `cut` for a lens that divides data into tokens, and `unwrap` for one that decodes data. `mixed` is an expression with both.
`-Name` accepts the wildcards `*` and `?`, and `-Library` also lists the lenses of a library.

## Get-TrexClock

Returns the time that conditions such as `\T{age<1h}` use, the time zone and the order of dates. [Set-TrexClock](#set-trexclock) has
an example.

## Set-TrexClock

Changes the time for all later searches of the session. This makes a search for `\T{age<1h}` repeatable:

```powershell
PS> Set-TrexClock -Now '2026-03-02T09:00:00Z'
PS> (Select-TrexMatch '\T{age<1h}' -Path ./support.log).Count
3

PS> Set-TrexClock -SystemClock -PassThru | Format-List Fixed, TimeZoneOffset, DateOrder

Fixed          : False
TimeZoneOffset : 00:00:00
DateOrder      : DayFirst
```

| Parameter | Effect |
|---|---|
| `-Now` | Uses this time in place of the present time. |
| `-SystemClock` | Uses the present time again. |
| `-TimeZoneOffset 02:00` | The time zone of times without one. The default is UTC. |
| `-DateOrder MonthFirst` | Reads `03/04/2026` as March 4. The default is `DayFirst`. |
| `-PassThru` | Returns the new settings. |

## Get-TrexInfo

Returns the version of TREX, and in `DeviceAvailable` whether TREX can use an NVIDIA GPU:

```powershell
PS> Get-TrexInfo

Version DeviceAvailable
------- ---------------
0.5.0   True
```

## Set-TrexLatticeMemory

Limits the memory for the results that TREX keeps for a later search of the same text, such as its tokens:

```powershell
PS> Set-TrexLatticeMemory -Bytes 512MB
```

| Parameter | Effect |
|---|---|
| `-Bytes 512MB` | The limit in bytes. With 0, TREX keeps no results. |
| `-Share 16` | The limit as a part of the memory of the computer. 16 is one sixteenth, and this is the default. |

If the memory is full, TREX first removes the results of the text that you did not use for the longest time. The variable
`TREX_LATTICE_MEMORY` sets the limit before the module starts, as `2GB` or `1/16`. With a wrong value in this or another
[variable of TREX](../../cli/environment-variables/), `Import-Module Trex` fails, and the message has the correct values.

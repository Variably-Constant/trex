---
title: Rewriting
linkTitle: Rewriting
weight: 20
---

`Edit-TrexText` replaces matches, and `Protect-TrexText` masks them. Both return the new text. They write a file only with
`-InPlace`. The examples use this file:

```console
$ cat users.csv
name,mail,card
Ann,ann@example.com,4111 1111 1111 1111
Ben,ben@example.org,5500 0000 0000 0004
```

## Edit-TrexText

Replaces each match with a [template](../../rewriting/templates/) or with the output of a script block:

```powershell
PS> Edit-TrexText '\E:mail' '<${mail:domain}>' -Path ./users.csv
name,mail,card
Ann,<example.com>,4111 1111 1111 1111
Ben,<example.org>,5500 0000 0000 0004

PS> 'took 2s' | Edit-TrexText '\R:took' -ScriptBlock { "$($_.Groups[0].Value.TotalMilliseconds) ms" }
took 2000 ms
```

| Parameter | Effect |
|---|---|
| `-Pattern` | The pattern, or an object from [New-TrexPattern](../matching/#new-trexpattern). |
| `-Template` | The new text. `${mail}` is a saved value, `${mail:domain}` is one part of that value, and `${0}` is the whole match. |
| `-ScriptBlock` | A script that runs for each match. `$_` is the match, and the output replaces it. |
| `-MaxCount 1` | Replaces only the first match of each text or file. |
| `-KeepCount` | With `-Follow` and `-MaxCount`, continues the count if the file is replaced. |
| `-Backend Gpu` | Uses the [GPU](../../../how-to/search-files/choose-cpu-or-gpu/). The other values are `Cpu` and `Auto`. |

It also has the parameters to [write and review files](#write-and-review-files), and the ones for
[text](../common-parameters/#text), [files](../common-parameters/#files), [a part of a text](../common-parameters/#a-part-of-a-text),
[bytes](../common-parameters/#bytes) and [names](../common-parameters/#names) without `-PatternFile`. For a folder it has
`-Hidden`, `-NoIgnore`, `-Binary` and `-NoOpen`.

With `-Bytes`, a script block can also return a `byte[]`, and the match in `$_` has its bytes in `Bytes`.

## Protect-TrexText

Writes `*` in place of each character of a match. `-Keep` gives the parts that stay readable:

```powershell
PS> Protect-TrexText '\{card}:card' -Keep 'card:last4' -Path ./users.csv
name,mail,card
Ann,ann@example.com,***************1111
Ben,ben@example.org,***************0004

PS> 'mail from ann@example.com' | Protect-TrexText '\E' -Mask pseudonym
mail from EMAIL_1
```

| Parameter | Effect |
|---|---|
| `-Pattern` | The pattern, or an object from [New-TrexPattern](../matching/#new-trexpattern). |
| `-Keep 'card:last4'` | The parts that stay readable. Each one is a saved name and a [part of its value](../../redaction/). |
| `-Mask '#'` | Another character, or a text such as `[removed]` that replaces the whole match. |
| `-Mask shape` | Replaces each letter with `a` and each digit with `0`, so the text keeps its form. |
| `-Mask pseudonym` | Gives each value a name such as `EMAIL_1`. The same value always gets the same name. |

It also has the parameters to [write and review files](#write-and-review-files), and the ones for
[text](../common-parameters/#text), [files](../common-parameters/#files), [a part of a text](../common-parameters/#a-part-of-a-text),
[bytes](../common-parameters/#bytes) and [names](../common-parameters/#names) without `-PatternFile`. For a folder it has
`-Hidden`, `-NoIgnore`, `-Binary` and `-NoOpen`.

> [!WARNING]
> Check the result with `-Diff` before you write a file. [Redaction](../../redaction/) describes cases in which a private value
> stays readable.

## Write and review files

Both cmdlets have these parameters. `-Diff` shows the changes without writing them:

```powershell
PS> Edit-TrexText '"Ann"' 'Anna' -Path ./users.csv -Diff
--- C:\Temp\demo\users.csv
+++ C:\Temp\demo\users.csv
@@ -1,3 +1,3 @@
 name,mail,card
-Ann,ann@example.com,4111 1111 1111 1111
+Anna,ann@example.com,4111 1111 1111 1111
 Ben,ben@example.org,5500 0000 0000 0004
```

| Parameter | Effect |
|---|---|
| `-InPlace` | Writes each file that has a match. |
| `-Diff` | Returns the changes in the unified diff format. |
| `-Context 1` | The number of unchanged lines around each change in the diff. The default is 3. |
| `-Interactive` | Shows each change, and writes it only if you accept it. See [Review](../../rewriting/review/). |
| `-Explain` | With `-Interactive`, adds the reason for each match. |
| `-ShowSkipped` | With `-Interactive`, lists the places that the key `S` left out. |
| `-Follow` | Waits for new lines at the end of the file, and returns them with the changes. |

`-Head`, `-Tail` and `-Lines` return only that part of the text. With `-InPlace`, the rest of the file stays as it is.

If no file has a match, the cmdlets write a warning such as `no match in 3 files, so nothing is changed`.

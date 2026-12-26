---
title: Rules
linkTitle: Rules
weight: 50
---

A rule is a pattern with a message. These cmdlets check files with rules and write the results in the formats of other tools.
[Rules](../../pattern-files/rules/) describes the lines of a rules file. The examples use these two files:

```console
$ cat rules.trex
rule old_name error "write fetch_price in place of get_price" = "get_price"
fix old_name = fetch_price
rule todo note "a TODO in ${path:name}" = "TODO"
$ cat cart.py
import prices

def total(cart):
    # TODO: use the currency of the customer
    return sum(prices.get_price(item.id, "EUR") for item in cart)
```

## Invoke-TrexRule

Checks text, files or folders, and returns a [Finding](../types/rules-and-names/#finding) for each place that breaks a rule:

```powershell
PS> $findings = Invoke-TrexRule -Path ./cart.py -RuleFile ./rules.trex
PS> $findings | Format-Table Rule, Severity, Region, Message

Rule     Severity Region Message
----     -------- ------ -------
todo         Note 4:7    a TODO in cart.py
old_name    Error 5:23   write fetch_price in place of get_price
```

`Region` is the line and the column.

| Parameter | Effect |
|---|---|
| `-RuleFile` | The files with the rules, or a folder of `.trex` files. Without it, the cmdlet uses the rules of the session. |
| `-MaxCount 10` | Returns at most ten findings from each file. |
| `-RequireMatch` | Writes an error if there is no finding. |
| `-Follow` | Waits for new lines at the end of the file, and checks them. |
| `-KeepCount` | With `-Follow` and `-MaxCount`, continues the count if the file is replaced. |

It also has the parameters for [text](../common-parameters/#text), [files](../common-parameters/#files),
[a part of a text](../common-parameters/#a-part-of-a-text), [bytes](../common-parameters/#bytes),
[names](../common-parameters/#names) without `-PatternFile`, and [jobs](../common-parameters/#jobs). For a folder it has `-Include`,
`-Hidden`, `-NoIgnore`, `-Binary` and `-NoOpen`.

`-AsJob` does not work together with `-Follow`. With `-Fix`, it needs `-Diff`.

### Change the files

`-Diff` shows the changes that `-Fix` would make:

```powershell
PS> Invoke-TrexRule -Path ./cart.py -RuleFile ./rules.trex -Diff
--- C:\Temp\demo\cart.py
+++ C:\Temp\demo\cart.py
@@ -2,4 +2,4 @@

 def total(cart):
     # TODO: use the currency of the customer
-    return sum(prices.get_price(item.id, "EUR") for item in cart)
+    return sum(prices.fetch_price(item.id, "EUR") for item in cart)
```

| Parameter | Effect |
|---|---|
| `-Fix` | Writes the new text of each rule that has a `fix` line into the files. |
| `-Diff` | Returns the changes in the unified diff format, and writes no file. |
| `-Context 1` | The number of unchanged lines around each change in the diff. The default is 3. |
| `-Interactive` | With `-Fix`, shows each change, and writes it only if you accept it. See [Review](../../rewriting/review/). |
| `-ShowSkipped` | With `-Interactive`, lists the places that the key `S` left out. |

### Other results

```powershell
PS> Invoke-TrexRule -Path ./cart.py -RuleFile ./rules.trex -Format '${rule}: line ${line}, ${message}'
todo: line 4, a TODO in cart.py
old_name: line 5, write fetch_price in place of get_price
```

| Parameter | Result |
|---|---|
| `-Format` | A line for each finding. The [template](../../matching/report-templates/) can have `${rule}`, `${severity}`, `${message}` and `${fix}`. |
| `-Count` | The number of findings in each file. |
| `-FilesWithMatches` | The names of the files with a finding. |
| `-FilesWithoutMatch` | The names of the files without a finding. |
| `-GitHub` | Lines that GitHub Actions shows next to the code. |
| `-Sarif` | The findings in the SARIF format. |
| `-Json` | The findings in JSON, as `trex scan --rules --json` prints them. |
| `-LongestEnd` | Adds the end of the longest possible match. |

## Get-TrexRule

Lists the rules of the session, of a library or of a file. Each one is a [Rule](../types/rules-and-names/#rule):

```powershell
PS> Get-TrexRule -RuleFile ./rules.trex | Format-Table Name, Severity, Pattern, Fix

Name     Severity Pattern     Fix
----     -------- -------     ---
old_name    Error "get_price" fetch_price
todo         Note "TODO"
```

| Parameter | Effect |
|---|---|
| `-Name old*` | Lists only the rules with such a name. |
| `-RuleFile` | The files with the rules, or a folder of `.trex` files. |
| `-Library` | Lists the rules of a [library](../atoms/#new-trexlibrary). |

## ConvertTo-TrexSarif

Writes findings in SARIF 2.1.0, a JSON format that code editors and build servers can read. `-Finding` accepts the findings from
the pipeline:

```powershell
PS> $report = $findings | ConvertTo-TrexSarif | ConvertFrom-Json
PS> $report.runs[0].results.Count
2
```

Use it if you filter the findings first. Otherwise `Invoke-TrexRule -Sarif` gives the same text.

---
title: Grouping
linkTitle: Grouping
weight: 30
---

## Group-TrexMatch

Counts the matches in groups. The first argument is the pattern, and the second one is the key that forms the groups:

```console
$ cat requests.log
2026-03-02 08:00:01 10.0.0.7 GET /cart took 120ms
2026-03-02 08:00:09 10.0.0.12 GET /cart took 1450ms
2026-03-02 08:01:30 10.0.0.7 POST /order took 2100ms
2026-03-02 08:01:44 10.0.0.7 GET /cart took 95ms
```

```powershell
PS> Group-TrexMatch '\I:client .*? \R:took' '${client}' -Path ./requests.log -Average took -Maximum took | Format-Table

Key       Count Average          Maximum
---       ----- -------          -------
10.0.0.7      3 00:00:00.7716666 00:00:02.1000000
10.0.0.12     1 00:00:01.4500000 00:00:01.4500000
```

Each group is an object with `Key` and `Count`, and one property for each calculation. The values have the
[.NET type](../objects-and-values/#the-types-of-values) of their kind:

```powershell
PS> $groups = Group-TrexMatch '\I:client .*? \R:took' '${client}' -Path ./requests.log -Sum took
PS> $groups[0].Sum.TotalSeconds
2.315
```

| Parameter | Effect |
|---|---|
| `-Pattern` | The pattern, or a list of patterns. |
| `-Key` | The key, as a [report template](../../matching/report-templates/). `${client:octet1-2}` is a part of a value, and `${path}` the file. |
| `-SortBy Key` | Sorts by the key. The default is `Count`, with the largest group first. |
| `-MaxCount 10` | Returns only the first 10 groups. |
| `-Unique` | Returns only the keys, as strings. |

It also has the parameters for [text](../common-parameters/#text), [files](../common-parameters/#files),
[a part of a text](../common-parameters/#a-part-of-a-text), [bytes](../common-parameters/#bytes) and
[names](../common-parameters/#names). For a folder it has `-Hidden`, `-NoIgnore`, `-Binary` and `-NoOpen`.

### Calculations

| Parameter | Effect |
|---|---|
| `-Sum took` | Adds the values. |
| `-Average took` | Calculates the average. |
| `-Minimum took`, `-Maximum took` | Returns the smallest and the largest value. |
| `-Percentile 50, 95` | Calculates these percentiles, as `P50` and `P95`. |
| `-PercentileOf took` | The value for the percentiles. |
| `-PercentileMethod` | How to calculate between two values: `Nearest`, `Linear`, `Lower` or `Hybrid`. |

Each of them accepts several names. The properties then have the name in them: `-Sum took, size` returns `Sum_took` and `Sum_size`.

```powershell
PS> Group-TrexMatch '\I .*? \R:took' 'all' -Path ./requests.log -Percentile 50, 95 -PercentileOf took | Format-Table

Key Count P50              P95
--- ----- ---              ---
all     4 00:00:00.1200000 00:00:02.1000000
```

[Averages and percentiles](../../aggregates/) explains the methods. [Count and rank matches](../../../how-to/work-with-logs/count-and-rank-matches/)
has more examples.

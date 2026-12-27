---
title: Times
linkTitle: Times
weight: 7
---

`\T` matches a date, a time of day, or both. A condition compares it with a fixed time, with the present time, or with
another time in the text.

```console
$ cat backup.log
2026-09-10T02:00:00Z backup of db1 finished
2026-09-13T02:00:00Z backup of db1 finished
2026-09-14T23:30:00Z backup of db2 finished
2026-09-15T02:00:00Z backup of db1 failed
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\T{>=2026-09-13,<2026-09-15}' backup.log
2026-09-13T02:00:00Z backup of db1 finished
2026-09-14T23:30:00Z backup of db2 finished
$ trex '\T{hour>=22}' backup.log
2026-09-14T23:30:00Z backup of db2 finished
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-09-10T02:00:00Z backup of db1 finished
2026-09-13T02:00:00Z backup of db1 finished
2026-09-14T23:30:00Z backup of db2 finished
2026-09-15T02:00:00Z backup of db1 failed
";
let lines = |pattern: &str| -> Vec<usize> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    (1..).zip(log.lines()).filter(|(_, line)| trex::is_match(&pattern, line.as_bytes())).map(|(n, _)| n).collect()
};
assert_eq!(lines(r"\T{>=2026-09-13,<2026-09-15}"), [2, 3]);
assert_eq!(lines(r"\T{hour>=22}"), [3]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for line in trex.Pattern(r"\T{>=2026-09-13,<2026-09-15}").grep(path="backup.log"):
...     print(line.text)
2026-09-13T02:00:00Z backup of db1 finished
2026-09-14T23:30:00Z backup of db2 finished
>>> for line in trex.Pattern(r"\T{hour>=22}").grep(path="backup.log"):
...     print(line.text)
2026-09-14T23:30:00Z backup of db2 finished
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./backup.log | Where-Object { Test-TrexMatch '\T{>=2026-09-13,<2026-09-15}' $_ }
2026-09-13T02:00:00Z backup of db1 finished
2026-09-14T23:30:00Z backup of db2 finished

PS> Get-Content -Path ./backup.log | Where-Object { Test-TrexMatch '\T{hour>=22}' $_ }
2026-09-14T23:30:00Z backup of db2 finished
```
{{< /tab >}}
{{< /tabs >}}

## Conditions

| Condition | Matches |
|---|---|
| `\T{>2026-09-13}`, `\T{<=2026-09-13T12:00:00Z}` | A later or an earlier time. |
| `\T{2026-09-13..2026-09-15}` | A time between the two, or one of the two. |
| `\T{hour>=22}` | A part of the time: `year`, `month`, `day`, `hour`, `minute` or `second`. |
| `\T{>12:30}` | A time of day in a text without dates. |
| `\T{age<24h}` | A time less than 24 hours ago, or in the future. |
| `\T{age<24h,<now}` | A time in the last 24 hours. |
| `\T{>now}` | A time in the future. |

| Detail | Example |
|---|---|
| A date without a time is the start of the day. | `\T{2026-09-13..2026-09-15}` ends at 00:00 on September 15. |
| Times with different zones are compared correctly. | `2026-09-15T00:00:00+02:00` is `2026-09-14T22:00:00Z`. |
| A part is compared as it is in the text. | `\T{hour=0}` matches `2026-09-15T00:00:00+02:00`. |
| A time without the necessary part does not match. | `\T{>2026-09-13}` and `\T{age<24h}` never match `12:30`. |

## The present time

`age` and `now` use the clock of the computer. `--now` gives another time, for example for a test or for an old log:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex --now 2026-09-15T12:00:00Z '\T{age<24h}' backup.log
2026-09-14T23:30:00Z backup of db2 finished
2026-09-15T02:00:00Z backup of db1 failed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
let log = "2026-09-10T02:00:00Z backup of db1 finished
2026-09-13T02:00:00Z backup of db1 finished
2026-09-14T23:30:00Z backup of db2 finished
2026-09-15T02:00:00Z backup of db1 failed
";
trex::set_now(Some(1_789_473_600)); // 2026-09-15 12:00 UTC
let pattern = trex::parse(r"\T{age<24h}").expect("valid pattern");
let numbers: Vec<usize> = (1..).zip(log.lines()).filter(|(_, line)| trex::is_match(&pattern, line.as_bytes())).map(|(n, _)| n).collect();
assert_eq!(numbers, [3, 4]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.set_now(1789473600)  # 2026-09-15 12:00 UTC
>>> for line in trex.Pattern(r"\T{age<24h}").grep(path="backup.log"):
...     print(line.text)
2026-09-14T23:30:00Z backup of db2 finished
2026-09-15T02:00:00Z backup of db1 failed
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Set-TrexClock -Now '2026-09-15T12:00:00Z'

PS> Get-Content -Path ./backup.log | Where-Object { Test-TrexMatch '\T{age<24h}' $_ }
2026-09-14T23:30:00Z backup of db2 finished
2026-09-15T02:00:00Z backup of db1 failed
```
{{< /tab >}}
{{< /tabs >}}

The setting in a program applies to all later searches. This table shows how to set it and how to go back:

| Language | Set the time | Use the clock again |
|---|---|---|
| Command line | `--now 2026-09-15T12:00:00Z` | The option applies to one command. |
| Rust | `trex::set_now(Some(SECONDS))` | `trex::set_now(None)` |
| Python | `trex.set_now(SECONDS)` | `trex.set_now(None)` |
| PowerShell | `Set-TrexClock -Now TIME` | `Set-TrexClock -SystemClock` |

`SECONDS` is the number of seconds since January 1, 1970, in UTC.

## Compare with a saved time

`\T:first` saves a time as `first`. A condition with a sign, a duration and the name compares a later time with it:

| Condition | Matches |
|---|---|
| `\T{>+10m:first}` | A time more than 10 minutes after `first`. |
| `\T{<+500ms:first}` | A time less than 500 ms after `first`, or before it. |
| `\T{<-30m:first}` | A time more than 30 minutes before `first`. |

Two times without a date are compared by the shortest way on the clock, also at midnight. `00:01` is two minutes after
`23:59`, and `13:30` is 11 hours and 30 minutes before `01:00`. A time with a date and one without a date never match.

This pattern finds two lines with a gap of more than 10 minutes between them:

```console
$ cat server.log
2026-09-14T08:00:00Z started
2026-09-14T08:00:04Z ready
2026-09-14T09:30:00Z request
2026-09-14T09:30:02Z request
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\T:first [^\T]*? \T{>+10m:first}:second' server.log
[29..76] "2026-09-14T08:00:04Z ready\n2026-09-14T09:30:00Z"  captures: first="2026-09-14T08:00:04Z", second="2026-09-14T09:30:00Z"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-09-14T08:00:00Z started
2026-09-14T08:00:04Z ready
2026-09-14T09:30:00Z request
2026-09-14T09:30:02Z request
";
let pattern = trex::parse(r"\T:first [^\T]*? \T{>+10m:first}:second").expect("valid pattern");
let row = trex::Template::parse_report("${first} ${second}", &pattern.capture_names()).expect("valid template");
let found = trex::captures(&pattern, log.as_bytes(), &trex::scan(&pattern, log.as_bytes()));
let rows: Vec<String> = found.iter().map(|m| row.render(m, log.as_bytes())).collect();
assert_eq!(rows, ["2026-09-14T08:00:04Z 2026-09-14T09:30:00Z"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(m["first"], m["second"]) for m in trex.Pattern(r"\T:first [^\T]*? \T{>+10m:first}:second").scan(open("server.log").read())]
[('2026-09-14T08:00:04Z', '2026-09-14T09:30:00Z')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./server.log -Raw | ConvertFrom-TrexText '\T:first [^\T]*? \T{>+10m:first}:second'

first                second
-----                ------
2026-09-14T08:00:04Z 2026-09-14T09:30:00Z
```
{{< /tab >}}
{{< /tabs >}}

`[^\T]*?` matches tokens that are not times, so the pattern compares each time with the next one. For more examples, see
[Find rare lines and times out of order](../../../how-to/work-with-logs/find-rare-lines-and-out-of-order-times/).

## Forms of a time

| Form | Used in |
|---|---|
| `2026-09-01T12:00:00Z`, `2026-09-01T12:00:00.123+02:00` | ISO 8601 and most programs. |
| `2026-09-01 12:00:00`, `2026-09-01 12:00:00,123` | Logs of many programs. |
| `2026-09-01`, `2026/09/01` | Dates. |
| `12:30`, `12:30:45`, `12:30:45.5` | Times of day. |
| `Sep 14 18:50:53` | The system log of Linux. |
| `10/Oct/2000:13:55:36 -0700` | The access logs of Apache and nginx. |
| `15/09/2026`, `09/15/2026` | Dates with the year at the end. |

| Detail | Example |
|---|---|
| A date with `/` needs a year of four digits. | `1/2/3` is three numbers. |
| `20260914`, `14.09.2026`, `2026-9-4` and `8:05` are not times. | Declare them in a [pattern file](../../pattern-files/). |
| `Sep 14 18:50:53` has no year. | TREX uses the present year, or the year before for a date in the future. |

## Time zone, and order of day and month

A time without a zone is in UTC, and `03/04/2026` is April 3. Two options change this:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex --date-order mdy scan '\T{month=3}' --text 'due 03/04/2026'
[4..14] "03/04/2026"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
let text = "due 03/04/2026";
trex::set_date_order_day_first(false);
let pattern = trex::parse(r"\T{month=3}").expect("valid pattern");
let found: Vec<&str> = trex::scan(&pattern, text.as_bytes()).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, ["03/04/2026"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.set_date_order("mdy")
>>> [m.text for m in trex.Pattern(r"\T{month=3}").scan("due 03/04/2026")]
['03/04/2026']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Set-TrexClock -DateOrder MonthFirst

PS> Select-TrexMatch '\T{month=3}' -InputObject 'due 03/04/2026' -Raw
03/04/2026
```
{{< /tab >}}
{{< /tabs >}}

| Language | Zone of a time without a zone | Month before day |
|---|---|---|
| Command line | `--tz +02:00` | `--date-order mdy` |
| Rust | `trex::set_tz_offset(7200)` | `trex::set_date_order_day_first(false)` |
| Python | `trex.set_tz_offset(7200)` | `trex.set_date_order("mdy")` |
| PowerShell | `Set-TrexClock -TimeZoneOffset 02:00` | `Set-TrexClock -DateOrder MonthFirst` |

A date such as `15/09/2026` has only one possible meaning, so the order has no effect on it.

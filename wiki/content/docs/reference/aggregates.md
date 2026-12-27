---
title: Counts, sums and averages
linkTitle: Counts and sums
weight: 34
---

TREX can put matches into groups, count each group, and add up the values in it.
[Count and rank matches](../../how-to/work-with-logs/count-and-rank-matches/) is the guide with worked examples. This page
lists every order, key, column and percentile.

| Language | Functions |
|---|---|
| Command line | `--top KEY`, `--count-by KEY`, `--uniq KEY` |
| Python | `count_by`, `group_by`, `distinct` |
| PowerShell | [`Group-TrexMatch`](../powershell/grouping/) |
| Rust | `trex::aggregate::Table` |

Most examples read this log. Each line has the time, the address, the request, the status, the size and the duration:

```console
$ cat access.log
2026-03-02T09:12:01Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T09:12:04Z 10.0.0.7 GET /login 302 88B 8ms
2026-03-02T09:15:11Z 10.0.0.5 POST /login 200 88B 41ms
2026-03-02T09:47:30Z 10.0.0.5 GET /report 200 2MB 1450ms
2026-03-02T10:02:13Z 10.0.1.9 GET /old 404 312B 4ms
2026-03-02T10:05:45Z 10.0.0.7 GET /report 200 3MB 1380ms
```

## Order

Three orders are possible. The table can also end after a number of groups:

| Order | Command line | Python | PowerShell |
|---|---|---|---|
| Largest group first | `--top KEY` | `order="count"` | `-SortBy Count` |
| By key | `--count-by KEY` | `order="key"` | `-SortBy Key` |
| By key, without the counts | `--uniq KEY` | `distinct` | `-Unique` |
| Only the first five groups | `--first 5` | `limit=5` | `-MaxCount 5` |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\I:ip' --top '${ip}' access.log
10.0.0.5  3
10.0.0.7  2
10.0.1.9  1
$ trex '\I:ip' --uniq '${ip}' access.log
10.0.0.5
10.0.0.7
10.0.1.9
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::aggregate::{Order, Table};

let log = b"2026-03-02T09:12:01Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T09:12:04Z 10.0.0.7 GET /login 302 88B 8ms
2026-03-02T09:15:11Z 10.0.0.5 POST /login 200 88B 41ms
2026-03-02T09:47:30Z 10.0.0.5 GET /report 200 2MB 1450ms
2026-03-02T10:02:13Z 10.0.1.9 GET /old 404 312B 4ms
2026-03-02T10:05:45Z 10.0.0.7 GET /report 200 3MB 1380ms
";
let address = trex::parse(r"\I:ip").expect("valid pattern");
let mut table = Table::new(Vec::new());
for m in trex::captures(&address, log, &trex::scan(&address, log)) {
    table.add(m.group("ip", log).expect("an address").to_vec(), &m, log);
}
let rows: Vec<(&[u8], u64)> = table.rows(Order::Count).iter().map(|row| (row.key, row.count)).collect();
assert_eq!(rows, [(&b"10.0.0.5"[..], 3), (&b"10.0.0.7"[..], 2), (&b"10.0.1.9"[..], 1)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> address = trex.Pattern(r"\I:ip")
>>> [(group.key, group.count) for group in address.group_by("${ip}", path="access.log", order="count")]
[('10.0.0.5', 3), ('10.0.0.7', 2), ('10.0.1.9', 1)]
>>> address.distinct("${ip}", path="access.log")
['10.0.0.5', '10.0.0.7', '10.0.1.9']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Group-TrexMatch '\I:ip' -Key '${ip}' -Path ./access.log

Key      Count
---      -----
10.0.0.5     3
10.0.0.7     2
10.0.1.9     1

PS> Group-TrexMatch '\I:ip' -Key '${ip}' -Path ./access.log -Unique
10.0.0.5
10.0.0.7
10.0.1.9
```
{{< /tab >}}
{{< /tabs >}}

- Groups with the same count are in the order of their keys.
- Keys are compared as text, so `10` comes before `9`.
- Without `-SortBy`, PowerShell writes the largest group first. Without `order=`, Python sorts by key.
- With `--first 1`, the command also prints how many groups there are: `3 keys over 6 matches; 1 shown`.

[`trex top`, `trex count-by` and `trex uniq`](../cli/count-top-uniq/) print the same tables. They also read a pattern file.

## Keys

A key is a [template](../matching/report-templates/): saved names in braces, and other text between them.

| Key | One group for each |
|---|---|
| `${ip}` | Address. |
| `${ip:octet1-3}` | Network, such as `10.0.0`. |
| `${status} ${page}` | Status and page together. |
| `${path}` | File, when you search more than one. |
| `${line}` | Line number. |
| `${pattern}` | Pattern, when you search for more than one. |
| `all` | One group with all matches, because the text is the same for each match. |

`:octet1-3` is one of the [parts of a value](../rewriting/templates/#parts-of-a-value). This example counts the requests
from each network:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\I:ip' --count-by '${ip:octet1-3}' access.log
10.0.0  5
10.0.1  1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::aggregate::{Order, Table};

let log = b"2026-03-02T09:12:01Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T09:12:04Z 10.0.0.7 GET /login 302 88B 8ms
2026-03-02T09:15:11Z 10.0.0.5 POST /login 200 88B 41ms
2026-03-02T09:47:30Z 10.0.0.5 GET /report 200 2MB 1450ms
2026-03-02T10:02:13Z 10.0.1.9 GET /old 404 312B 4ms
2026-03-02T10:05:45Z 10.0.0.7 GET /report 200 3MB 1380ms
";
let address = trex::parse(r"\I:ip").expect("valid pattern");
let key = trex::Template::parse_report("${ip:octet1-3}", &address.capture_names()).expect("a valid key");
let place = trex::ReportAt { path: "access.log", line: 0, col: 0, offsets: None, pattern: None, rule: None, longest_end: None };
let mut table = Table::new(Vec::new());
for m in trex::captures(&address, log, &trex::scan(&address, log)) {
    table.add(key.render_report(&m, log, &place), &m, log);
}
let rows: Vec<(&[u8], u64)> = table.rows(Order::Key).iter().map(|row| (row.key, row.count)).collect();
assert_eq!(rows, [(&b"10.0.0"[..], 5), (&b"10.0.1"[..], 1)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(group.key, group.count) for group in address.group_by("${ip:octet1-3}", path="access.log")]
[('10.0.0', 5), ('10.0.1', 1)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Group-TrexMatch '\I:ip' -Key '${ip:octet1-3}' -Path ./access.log -SortBy Key

Key    Count
---    -----
10.0.0     5
10.0.1     1
```
{{< /tab >}}
{{< /tabs >}}

A match can have no text for the key, for example when the saved name is in an optional part of the pattern. The command
line counts these matches in a group with the key `-`. In Python and PowerShell the key of this group is empty.

## Count several patterns in several files

A [pattern file](../pattern-files/) gives each pattern a name. `trex top` reads the file with `--patterns`. In the key,
`${pattern}` is the name of the pattern, and `${path}` is the name of the file with the match:

```console
$ cat checks.trex
let timeout = "timeout"
let refused = "refused"
let slow = \R{>1s}
$ cat web.log
09:12:01 GET /report 1450ms
09:12:07 upstream timeout after 30s
09:13:40 GET /report 1380ms
$ cat db.log
09:12:05 connection refused
09:12:06 connection refused
09:14:02 query took 2300ms
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex top --patterns checks.trex '${pattern}' web.log db.log
slow     4
refused  2
timeout  1
$ trex top --patterns checks.trex '${path} ${pattern}' web.log db.log
web.log slow     3
db.log refused   2
db.log slow      1
web.log timeout  1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::aggregate::{Order, Table};

let checks = r#"let timeout = "timeout"
let refused = "refused"
let slow = \R{>1s}
"#;
let web = b"09:12:01 GET /report 1450ms
09:12:07 upstream timeout after 30s
09:13:40 GET /report 1380ms
";
let db = b"09:12:05 connection refused
09:12:06 connection refused
09:14:02 query took 2300ms
";
let mut shapes = trex::ShapeSet::new();
let set = trex::PatternSet::from_text(checks, &mut shapes).expect("a valid pattern file");
let mut table = Table::new(Vec::new());
for text in [&web[..], &db[..]] {
    for (number, m) in set.scan_matches(text, false) {
        table.add(set.name(number).to_string(), &m, text);
    }
}
let rows: Vec<(&[u8], u64)> = table.rows(Order::Count).iter().map(|row| (row.key, row.count)).collect();
assert_eq!(rows, [(&b"slow"[..], 4), (&b"refused"[..], 2), (&b"timeout"[..], 1)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> checks = trex.PatternSet.from_file("checks.trex")
>>> for group in checks.group_by("${pattern}", path=["web.log", "db.log"], order="count"):
...     print(group.key, group.count)
slow 4
refused 2
timeout 1
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Group-TrexMatch -PatternFile ./checks.trex -Key '${pattern}' -Path ./web.log, ./db.log

Key     Count
---     -----
slow        4
refused     2
timeout     1
```
{{< /tab >}}
{{< /tabs >}}

## Columns

An option adds a column to the table. Each option reads one saved name, and you can use it again for another name:

| Column | Command line | Python | PowerShell |
|---|---|---|---|
| Sum | `--sum '${size}'` | `sum="size"` | `-Sum size` |
| Average | `--avg '${size}'` | `avg="size"` | `-Average size` |
| Smallest value | `--min '${size}'` | `min="size"` | `-Minimum size` |
| Largest value | `--max '${size}'` | `max="size"` | `-Maximum size` |
| Percentile | `--p95 '${size}'` | `percentiles={"size": 95}` | `-Percentile 95 -PercentileOf size` |

This example shows the data and the slowest request for each page:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\L:page \N \Z:size \R:time' --count-by '${page}' --sum '${size}' --max '${time}' --duration-unit ms access.log
             count  --sum size  --max time
/index.html      1        5120          12
/login           2         176          41
/old             1         312           4
/report          2     5000000        1450
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::aggregate::{Order, Table, columns};
use trex::typed::{Agg, DurationUnit, Percentile, QuotientForm, ValueStyle};

let log = b"2026-03-02T09:12:01Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T09:12:04Z 10.0.0.7 GET /login 302 88B 8ms
2026-03-02T09:15:11Z 10.0.0.5 POST /login 200 88B 41ms
2026-03-02T09:47:30Z 10.0.0.5 GET /report 200 2MB 1450ms
2026-03-02T10:02:13Z 10.0.1.9 GET /old 404 312B 4ms
2026-03-02T10:05:45Z 10.0.0.7 GET /report 200 3MB 1380ms
";
let pattern = trex::parse(r"\L:page \N \Z:size \R:time").expect("valid pattern");
let options = [(Agg::Sum, "size".to_string()), (Agg::Max, "time".to_string())];
let mut table = Table::new(columns(&options, &pattern.capture_kinds(), Percentile::Nearest).expect("valid columns"));
for m in trex::captures(&pattern, log, &trex::scan(&pattern, log)) {
    table.add(m.group("page", log).expect("a page").to_vec(), &m, log);
}
let rows = table.rows(Order::Key);
let style = ValueStyle { duration: DurationUnit::Milliseconds, ..ValueStyle::new() };
let cell = |row: usize, column: usize| {
    let asked = &table.columns()[column];
    rows[row].values[column]?.report(asked.agg, asked.kind, style, QuotientForm::Repetend, Percentile::Nearest, trex::Clock::current())
};
assert_eq!((rows[3].key, rows[3].count), (&b"/report"[..], 2));
assert_eq!((cell(3, 0).as_deref(), cell(3, 1).as_deref()), (Some("5000000"), Some("1450")));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> pages = trex.Pattern(r"\L:page \N \Z:size \R:time")
>>> for group in pages.group_by("${page}", path="access.log", sum="size", max="time", duration_unit="ms"):
...     print(group.key, group.count, group.sum["size"], group.max["time"])
/index.html 1 5120 12
/login 2 176 41
/old 1 312 4
/report 2 5000000 1450
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Group-TrexMatch '\L:page \N \Z:size \R:time' -Key '${page}' -Path ./access.log -Sum size -Maximum time -SortBy Key

Key         Count     Sum Maximum
---         -----     --- -------
/index.html     1    5120 00:00:00.0120000
/login          2     176 00:00:00.0410000
/old            1     312 00:00:00.0040000
/report         2 5000000 00:00:01.4500000
```
{{< /tab >}}
{{< /tabs >}}

### Which values a column can have

| Values | Sum and average | Smallest, largest and percentiles |
|---|---|---|
| Numbers, sizes, durations, quantities, money, percentages | Yes. | Yes. |
| Times with a date, versions, IP addresses | No. | Yes. |
| Words, paths, links and other text | No. | No. |

For the other combinations TREX prints an error before it reads a file. The saved name must be on one token of one kind.
`\R:time` is correct. `(\N | \R):time` is an error, because the kind can be different in each match. `\{qty}:size` is an
error too, because it finds quantities, sizes, durations and percentages. Use one of them, such as `\{quantity}:size`.

### A column without a value

Some values have no sum and no order, such as a mass and a frequency. The column is then empty, and a message gives the
reason and the solution:

```console
$ cat parts.txt
web 5 kg
web 3 GHz
db 2 kg
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\W:k \{quantity}:v' --count-by '${k}' --sum '${v}' parts.txt
trex: --sum v has no value for 1 of 2 keys: 'web' has quantities of different families, as mass and frequency; add {family:mass} to the pattern to use one family
     count  --sum v
db       1   2000 g
web      2        -
$ trex '\W:k \{quantity}{family:mass}:v' --count-by '${k}' --sum '${v}' parts.txt
     count  --sum v
db       1   2000 g
web      1   5000 g
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::aggregate::{Order, Table, columns, no_value};
use trex::typed::{Agg, Percentile};

let text = b"web 5 kg\nweb 3 GHz\ndb 2 kg\n";
let pattern = trex::parse(r"\W:k \{quantity}:v").expect("valid pattern");
let options = [(Agg::Sum, "v".to_string())];
let mut table = Table::new(columns(&options, &pattern.capture_kinds(), Percentile::Nearest).expect("quantities have a sum"));
for m in trex::captures(&pattern, text, &trex::scan(&pattern, text)) {
    table.add(m.group("k", text).expect("a name").to_vec(), &m, text);
}
let rows = table.rows(Order::Key);
let web = rows[1].values[0].expect("two quantities");
let reason = no_value(Agg::Sum, &[(rows[1].key, web)], rows.len()).expect("a reason");
assert!(reason.starts_with("has no value for 1 of 2 keys: 'web' has quantities of different families"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import warnings
>>> with warnings.catch_warnings(record=True) as warned:
...     warnings.simplefilter("always")
...     groups = trex.Pattern(r"\W:k \{quantity}:v").group_by("${k}", path="parts.txt", sum="v")
>>> [(group.key, group.sum["v"]) for group in groups]
[('db', 2000), ('web', None)]
>>> str(warned[0].message).split(";")[0]
"sum= over v has no value for 1 of 2 keys: 'web' has quantities of different families, as mass and frequency"
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $groups = Group-TrexMatch '\W:k \{quantity}:v' -Key '${k}' -Path ./parts.txt -Sum v -SortBy Key -WarningVariable reason
PS> $groups | ForEach-Object { "$($_.Key): $($_.Sum)" }
db: 2000
web:

PS> "$reason".Split(';')[0]
Sum of v has no value for 1 of 2 keys: 'web' has quantities of different families, as mass and frequency
```
{{< /tab >}}
{{< /tabs >}}

With `--json`, such a column is `null`.

### How the values are printed

| Value | Command line | Python | PowerShell |
|---|---|---|---|
| Size | Bytes. | Bytes. | Bytes. |
| Duration | Nanoseconds, or the unit of `--duration-unit`. | Nanoseconds, or the unit of `duration_unit=`. | A `TimeSpan`. |
| Quantity | In the base unit, such as `2000 g`. | The number in the base unit. | The number in the base unit. |
| Money, percentage | A number. | A `Decimal` or an `int`. | A `decimal`. |
| Time | The time in UTC, such as `2026-10-08T09:00:01Z`. | A `datetime`. | A `DateTimeOffset`. |
| Version | The version, such as `1.9.0`. | A tuple with the parts. | The version, such as `1.9.0`. |
| IP address | The address, such as `10.0.0.5`. | The address as one large number. | The address, such as `10.0.0.5`. |

`--json` prints values that a program can calculate with: seconds since 1970 for a time, the parts of a version, and an IP
address as one large number. A number that is not exact in JSON is in quotation marks, and `--values natural` removes them.

In PowerShell, a column over one name is a property such as `Sum`. Columns over several names have the name at the end, such as
`Sum_size` and `Sum_time`.

## Averages

An average is exact on the command line, in Rust and in Python. PowerShell rounds it to the 28 or 29 digits of a
`decimal`:

| Where | Average of `1`, `2` and `4` |
|---|---|
| Command line | `2.(3)`, where the digits in brackets repeat without end. |
| Command line with `--avg-form rational` | `7/3` |
| Rust with `QuotientForm::Repetend` | `2.(3)` |
| Rust with `QuotientForm::Rational` | `7/3` |
| Python | `Fraction(7, 3)` |
| PowerShell | `2.3333333333333333333333333333` |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\N:n' --count-by all --avg '${n}' --text '1 2 4'
     count  --avg n
all      3    2.(3)
$ trex '\N:n' --count-by all --avg '${n}' --avg-form rational --text '1 2 4'
     count  --avg n
all      3      7/3
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::aggregate::{Order, Table, columns};
use trex::typed::{Agg, Percentile, QuotientForm, ValueStyle};

let text = b"1 2 4";
let pattern = trex::parse(r"\N:n").expect("valid pattern");
let average = |form: QuotientForm| {
    let options = [(Agg::Avg, "n".to_string())];
    let mut table = Table::new(columns(&options, &pattern.capture_kinds(), Percentile::Nearest).expect("numbers have an average"));
    for m in trex::captures(&pattern, text, &trex::scan(&pattern, text)) {
        table.add("all".to_string(), &m, text);
    }
    let column = table.columns()[0].clone();
    let rows = table.rows(Order::Key);
    rows[0].values[0]?.report(column.agg, column.kind, ValueStyle::new(), form, Percentile::Nearest, trex::Clock::current())
};
assert_eq!(average(QuotientForm::Repetend).as_deref(), Some("2.(3)"));
assert_eq!(average(QuotientForm::Rational).as_deref(), Some("7/3"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r"\N:n").group_by("all", "1 2 4", avg="n")[0].avg["n"]
Fraction(7, 3)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> ('1 2 4' | Group-TrexMatch '\N:n' -Key all -Average n).Average
2.3333333333333333333333333333
```
{{< /tab >}}
{{< /tabs >}}

## Percentiles

The 95th percentile is the value that 95 of 100 values do not exceed. `--p0` to `--p100` are possible.

With few values, the exact place of a percentile is usually between two values. `--percentile` chooses the result for this
case:

| Method | Result | 99th percentile of `10 20 30 40` |
|---|---|---|
| `nearest` | The next larger value. This is the default. | `40` |
| `linear` | A number between the two values, in proportion to the place. | `39.7` |
| `lower` | The next smaller value. | `30` |
| `hybrid` | As `linear`. For times, versions and addresses as `nearest`. | `39.7` |

For times, versions and addresses, `linear` is an error. TREX does not calculate a value between two of them.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\N:n' --count-by all --p50 '${n}' --p99 '${n}' --text '10 20 30 40'
     count  --p50 n  --p99 n
all      4       20       40
$ trex '\N:n' --count-by all --p50 '${n}' --p99 '${n}' --percentile linear --text '10 20 30 40'
     count  --p50 n  --p99 n
all      4       25     39.7
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::aggregate::{Order, Table, columns};
use trex::typed::{Agg, Percentile, QuotientForm, ValueStyle};

let text = b"10 20 30 40";
let pattern = trex::parse(r"\N:n").expect("valid pattern");
let p99 = |method: Percentile| {
    let options = [(Agg::Pct(99), "n".to_string())];
    let mut table = Table::new(columns(&options, &pattern.capture_kinds(), method).expect("numbers have an order"));
    for m in trex::captures(&pattern, text, &trex::scan(&pattern, text)) {
        table.add("all".to_string(), &m, text);
    }
    let column = table.columns()[0].clone();
    let rows = table.rows(Order::Key);
    rows[0].values[0]?.report(column.agg, column.kind, ValueStyle::new(), QuotientForm::Repetend, method, trex::Clock::current())
};
assert_eq!(p99(Percentile::Nearest).as_deref(), Some("40"));
assert_eq!(p99(Percentile::Linear).as_deref(), Some("39.7"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> numbers = trex.Pattern(r"\N:n")
>>> numbers.group_by("all", "10 20 30 40", percentiles={"n": (50, 99)})[0].percentiles
{'n': {50: 20, 99: 40}}
>>> numbers.group_by("all", "10 20 30 40", percentiles={"n": (50, 99)}, percentile_method="linear")[0].percentiles
{'n': {50: 25, 99: Decimal('39.7')}}
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> '10 20 30 40' | Group-TrexMatch '\N:n' -Key all -Percentile 50, 99 -PercentileOf n

Key Count P50 P99
--- ----- --- ---
all     4  20  40

PS> '10 20 30 40' | Group-TrexMatch '\N:n' -Key all -Percentile 50, 99 -PercentileOf n -PercentileMethod Linear

Key Count P50   P99
--- ----- ---   ---
all     4  25 39.70
```
{{< /tab >}}
{{< /tabs >}}

## Count in a part of each file

`--head N`, `--tail N` and `--lines A..B` count only in this [part of each file](../parts-of-a-file/):

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\I:ip' --top '${ip}' --tail 3 access.log
10.0.0.5  1
10.0.0.7  1
10.0.1.9  1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::aggregate::{Order, Table};
use trex::records::RecordUnit;
use trex::window::{Select, window_of};

let log = b"2026-03-02T09:12:01Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T09:12:04Z 10.0.0.7 GET /login 302 88B 8ms
2026-03-02T09:15:11Z 10.0.0.5 POST /login 200 88B 41ms
2026-03-02T09:47:30Z 10.0.0.5 GET /report 200 2MB 1450ms
2026-03-02T10:02:13Z 10.0.1.9 GET /old 404 312B 4ms
2026-03-02T10:05:45Z 10.0.0.7 GET /report 200 3MB 1380ms
";
let end = window_of(log, Select::Tail(3), &RecordUnit::Line).expect("the last lines").bytes;
let address = trex::parse(r"\I:ip").expect("valid pattern");
let mut table = Table::new(Vec::new());
for m in trex::captures(&address, &end, &trex::scan(&address, &end)) {
    table.add(m.group("ip", &end).expect("an address").to_vec(), &m, &end);
}
assert_eq!(table.rows(Order::Count).len(), 3);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(group.key, group.count) for group in address.group_by("${ip}", path="access.log", tail=3)]
[('10.0.0.5', 1), ('10.0.0.7', 1), ('10.0.1.9', 1)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Group-TrexMatch '\I:ip' -Key '${ip}' -Path ./access.log -Tail 3

Key      Count
---      -----
10.0.0.5     1
10.0.0.7     1
10.0.1.9     1
```
{{< /tab >}}
{{< /tabs >}}

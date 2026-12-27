---
title: Count and rank matches
linkTitle: Count and rank matches
weight: 3
aliases:
  - /docs/how-to/count-and-rank-matches/
---

Which address sends the most requests to your server? Which page sends the most data? This guide counts
each value in a log, puts the counts in order, and adds up sizes and durations.

## The log

Each line has the time, the address, the request, the status, the size and the duration:

```console
$ cat access.log
2026-03-02T09:12:01Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T09:12:04Z 10.0.0.7 GET /login 302 88B 8ms
2026-03-02T09:14:20Z 10.0.1.9 GET /old 404 312B 5ms
2026-03-02T09:15:11Z 10.0.0.5 POST /login 200 88B 41ms
2026-03-02T09:47:30Z 10.0.0.5 GET /report 200 2MB 1450ms
2026-03-02T10:02:13Z 10.0.1.9 GET /old 404 312B 4ms
2026-03-02T10:05:45Z 10.0.0.7 GET /report 200 3MB 1380ms
2026-03-02T10:31:09Z 10.0.0.5 GET /index.html 200 5120B 11ms
```

## Counting the lines is not enough

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -c '\I' access.log
8
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02T09:12:01Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T09:12:04Z 10.0.0.7 GET /login 302 88B 8ms
2026-03-02T09:14:20Z 10.0.1.9 GET /old 404 312B 5ms
2026-03-02T09:15:11Z 10.0.0.5 POST /login 200 88B 41ms
2026-03-02T09:47:30Z 10.0.0.5 GET /report 200 2MB 1450ms
2026-03-02T10:02:13Z 10.0.1.9 GET /old 404 312B 4ms
2026-03-02T10:05:45Z 10.0.0.7 GET /report 200 3MB 1380ms
2026-03-02T10:31:09Z 10.0.0.5 GET /index.html 200 5120B 11ms
";
let address = trex::parse(r"\I").expect("valid pattern");
let count = log.lines().filter(|line| trex::is_match(&address, line.as_bytes())).count();
assert_eq!(count, 8);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = open("access.log").read()
>>> len(list(trex.Pattern(r"\I").grep(log)))
8
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Select-TrexMatch '\I' -Path ./access.log -Count).Count
8
```
{{< /tab >}}
{{< /tabs >}}

All eight lines have an address. This number does not show which address is the most frequent.

## Count each value

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\I:ip' --top '${ip}' access.log
10.0.0.5  4
10.0.0.7  2
10.0.1.9  2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use std::collections::BTreeMap;

let log = b"2026-03-02T09:12:01Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T09:12:04Z 10.0.0.7 GET /login 302 88B 8ms
2026-03-02T09:14:20Z 10.0.1.9 GET /old 404 312B 5ms
2026-03-02T09:15:11Z 10.0.0.5 POST /login 200 88B 41ms
2026-03-02T09:47:30Z 10.0.0.5 GET /report 200 2MB 1450ms
2026-03-02T10:02:13Z 10.0.1.9 GET /old 404 312B 4ms
2026-03-02T10:05:45Z 10.0.0.7 GET /report 200 3MB 1380ms
2026-03-02T10:31:09Z 10.0.0.5 GET /index.html 200 5120B 11ms
";
let address = trex::parse(r"\I:ip").expect("valid pattern");
let mut counts: BTreeMap<&[u8], u32> = BTreeMap::new();
for m in trex::captures(&address, log, &trex::scan(&address, log)) {
    *counts.entry(m.group("ip", log).expect("an address")).or_default() += 1;
}
assert_eq!(counts[&b"10.0.0.5"[..]], 4);
assert_eq!(counts[&b"10.0.1.9"[..]], 2);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r"\I:ip").count_by("${ip}", log, order="count")
[('10.0.0.5', 4), ('10.0.0.7', 2), ('10.0.1.9', 2)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Group-TrexMatch '\I:ip' -Key '${ip}' -Path ./access.log

Key      Count
---      -----
10.0.0.5     4
10.0.0.7     2
10.0.1.9     2
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `\I` | Finds each IP address. |
| `:ip` | Saves the address under the name `ip`. |
| `--top` | Counts the matches with the same key, and prints the most frequent key first. |
| `'${ip}'` | Is the key: the saved address. |

TREX found eight addresses, and four of them are `10.0.0.5`.

## Choose the order of the rows

| Option | What it prints |
|---|---|
| `--top KEY` | The most frequent key first. |
| `--count-by KEY` | The keys in alphabetical order, so `10` comes before `9`. |
| `--uniq KEY` | Only the keys, without the counts. |
| `--first 5` | Only the first five rows. |

## Group by a part of a value

A key can use a part of a value, or more than one value:

| Key | One row for each |
|---|---|
| `${ip:octet1-3}` | Network, such as `10.0.0`. |
| `${time:hour}` | Hour of the day. |
| `${status} ${page}` | Status and page together. |
| `${path}` | File, when you search more than one. |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\T:time' --count-by '${time:hour}' access.log
09   5
10   3

$ trex '\L:page \N:status' --top '${status} ${page}' access.log
200 /index.html  2
200 /report      2
404 /old         2
200 /login       1
302 /login       1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use std::collections::BTreeMap;

let log = b"2026-03-02T09:12:01Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T09:12:04Z 10.0.0.7 GET /login 302 88B 8ms
2026-03-02T09:14:20Z 10.0.1.9 GET /old 404 312B 5ms
2026-03-02T09:15:11Z 10.0.0.5 POST /login 200 88B 41ms
2026-03-02T09:47:30Z 10.0.0.5 GET /report 200 2MB 1450ms
2026-03-02T10:02:13Z 10.0.1.9 GET /old 404 312B 4ms
2026-03-02T10:05:45Z 10.0.0.7 GET /report 200 3MB 1380ms
2026-03-02T10:31:09Z 10.0.0.5 GET /index.html 200 5120B 11ms
";
let time = trex::parse(r"\T:time").expect("valid pattern");
let key = trex::Template::parse_report("${time:hour}", &time.capture_names()).expect("valid template");
let mut counts: BTreeMap<String, u32> = BTreeMap::new();
for m in trex::captures(&time, log, &trex::scan(&time, log)) {
    *counts.entry(key.render(&m, log)).or_default() += 1;
}
assert_eq!((counts["09"], counts["10"]), (5, 3));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r"\T:time").count_by("${time:hour}", log)
[('09', 5), ('10', 3)]
>>> for key, count in trex.Pattern(r"\L:page \N:status").count_by("${status} ${page}", log, order="count"):
...     print(key, count)
200 /index.html 2
200 /report 2
404 /old 2
200 /login 1
302 /login 1
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Group-TrexMatch '\T:time' -Key '${time:hour}' -Path ./access.log

Key Count
--- -----
09      5
10      3

PS> Group-TrexMatch '\L:page \N:status' -Key '${status} ${page}' -Path ./access.log

Key             Count
---             -----
200 /index.html     2
200 /report         2
404 /old            2
200 /login          1
302 /login          1
```
{{< /tab >}}
{{< /tabs >}}

[Parts of a value](../../../reference/rewriting/templates/#parts-of-a-value) lists the parts of each kind.

## Add up sizes and durations

`--sum` and `--max` add a column to the table. This command shows the data and the slowest request for
each page:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\L:page \N \Z:size \R:time' --top '${page}' --sum '${size}' --max '${time}' --duration-unit ms access.log
             count  --sum size  --max time
/index.html      2       10240          12
/login           2         176          41
/old             2         624           5
/report          2     5000000        1450
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::aggregate::{Order, Table, columns};
use trex::typed::{Agg, Percentile, QuotientForm, ValueStyle};

let log = b"2026-03-02T09:12:01Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T09:12:04Z 10.0.0.7 GET /login 302 88B 8ms
2026-03-02T09:14:20Z 10.0.1.9 GET /old 404 312B 5ms
2026-03-02T09:15:11Z 10.0.0.5 POST /login 200 88B 41ms
2026-03-02T09:47:30Z 10.0.0.5 GET /report 200 2MB 1450ms
2026-03-02T10:02:13Z 10.0.1.9 GET /old 404 312B 4ms
2026-03-02T10:05:45Z 10.0.0.7 GET /report 200 3MB 1380ms
2026-03-02T10:31:09Z 10.0.0.5 GET /index.html 200 5120B 11ms
";
let pattern = trex::parse(r"\L:page \N \Z:size").expect("valid pattern");
let total = [(Agg::Sum, "size".to_string())];
let mut table = Table::new(columns(&total, &pattern.capture_kinds(), Percentile::Nearest).expect("sizes have a sum"));
for m in trex::captures(&pattern, log, &trex::scan(&pattern, log)) {
    table.add(m.group("page", log).expect("a page").to_vec(), &m, log);
}
let sum = &table.columns()[0];
let rows = table.rows(Order::Key);
let bytes = rows[3].values[0].and_then(|v| v.report(sum.agg, sum.kind, ValueStyle::new(), QuotientForm::Repetend, Percentile::Nearest, trex::Clock::current()));
assert_eq!((rows[3].key, bytes.as_deref()), (&b"/report"[..], Some("5000000")));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> pages = trex.Pattern(r"\L:page \N \Z:size").group_by("${page}", path="access.log", sum="size")
>>> for page in sorted(pages, key=lambda page: page.sum["size"], reverse=True):
...     print(page.key, page.count, page.sum["size"])
/report 2 5000000
/index.html 2 10240
/old 2 624
/login 2 176
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Group-TrexMatch '\L:page \N \Z:size' -Key '${page}' -Sum size -Path ./access.log | Sort-Object Sum -Descending

Key         Count     Sum
---         -----     ---
/report         2 5000000
/index.html     2   10240
/old            2     624
/login          2     176
```
{{< /tab >}}
{{< /tabs >}}

`/report` sent almost all of the data, although it has only two requests. Sizes are printed in bytes.
Durations are printed in nanoseconds, and `--duration-unit ms` changes them to milliseconds.

The rows stay in the order of the count. The Python and PowerShell examples sort them by the sum.

| Option | Column |
|---|---|
| `--sum '${size}'` | The sum of all values. |
| `--avg '${time}'` | The average. |
| `--min '${time}'` | The smallest value. |
| `--max '${time}'` | The largest value. |
| `--p95 '${time}'` | The 95th percentile: 95 of 100 values are this large or smaller. |

One very slow request changes the average a lot, and the 95th percentile only a little. Use the percentile
with 20 values or more. With fewer values it is the same as the largest one.

## A second example: space by type of file

This list has the size and the name of each file:

```console
$ cat files.txt
1.2MB ./photos/beach.jpg
840kB ./photos/tree.jpg
12kB ./notes/plan.md
3MB ./photos/house.jpg
4kB ./notes/todo.md
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\Z:size \L:file' --top '${file:ext}' --sum '${size}' files.txt
     count  --sum size
jpg      3     5040000
md       2       16000
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use std::collections::BTreeMap;
use trex::rewrite::Matched;

let list = b"1.2MB ./photos/beach.jpg
840kB ./photos/tree.jpg
12kB ./notes/plan.md
3MB ./photos/house.jpg
4kB ./notes/todo.md
";
let file = trex::parse(r"\Z:size \L:file").expect("valid pattern");
let (names, kinds) = (file.capture_names(), file.capture_kinds());
let key = trex::Template::parse_report("${file:ext}", &names).expect("valid template");
let mut sums: BTreeMap<String, f64> = BTreeMap::new();
for m in trex::captures(&file, list, &trex::scan(&file, list)) {
    let size = Matched::with_kinds(&m, list, &names, &kinds).value("size").expect("a size");
    *sums.entry(key.render(&m, list)).or_default() += size.as_decimal().expect("a number").nearest_f64();
}
assert_eq!((sums["jpg"], sums["md"]), (5_040_000.0, 16_000.0));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for group in trex.Pattern(r"\Z:size \L:file").group_by("${file:ext}", path="files.txt", sum="size"):
...     print(group.key, group.count, group.sum["size"])
jpg 3 5040000
md 2 16000
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Group-TrexMatch '\Z:size \L:file' -Key '${file:ext}' -Sum size -Path ./files.txt

Key Count     Sum
--- -----     ---
jpg     3 5040000
md      2   16000
```
{{< /tab >}}
{{< /tabs >}}

`${file:ext}` is the ending of the file name. The sum is correct although the sizes have different units,
because TREX adds up the values and not the text.

## Common mistakes

### The count is too small

The option `--count-by` compares the pattern with one line at a time. The command `trex count-by`, Rust, Python and
PowerShell compare it with the whole text, so a match can continue on the next lines. Two requests have a status of 400
or higher, but the first count below has only one. `.*` matched everything from the first line to the last error.

Use `[^\T]*?` in its place, as in the second count. It is any text without a time, so the match stays on one line:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex count-by '\T:time .* \N{>=400}' '${time:hour}' access.log
09   1

$ trex count-by '\T:time [^\T]*? \N{>=400}' '${time:hour}' access.log
09   1
10   1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02T09:12:01Z 10.0.0.5 GET /index.html 200 5120B 12ms
2026-03-02T09:12:04Z 10.0.0.7 GET /login 302 88B 8ms
2026-03-02T09:14:20Z 10.0.1.9 GET /old 404 312B 5ms
2026-03-02T09:15:11Z 10.0.0.5 POST /login 200 88B 41ms
2026-03-02T09:47:30Z 10.0.0.5 GET /report 200 2MB 1450ms
2026-03-02T10:02:13Z 10.0.1.9 GET /old 404 312B 4ms
2026-03-02T10:05:45Z 10.0.0.7 GET /report 200 3MB 1380ms
2026-03-02T10:31:09Z 10.0.0.5 GET /index.html 200 5120B 11ms
";
let count = |pattern: &str| trex::scan(&trex::parse(pattern).expect("valid pattern"), log).len();
assert_eq!(count(r"\T:time .* \N{>=400}"), 1);
assert_eq!(count(r"\T:time [^\T]*? \N{>=400}"), 2);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r"\T:time .* \N{>=400}").count_by("${time:hour}", log)
[('09', 1)]
>>> trex.Pattern(r"\T:time [^\T]*? \N{>=400}").count_by("${time:hour}", log)
[('09', 1), ('10', 1)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Group-TrexMatch '\T:time .* \N{>=400}' -Key '${time:hour}' -Path ./access.log

Key Count
--- -----
09      1

PS> Group-TrexMatch '\T:time [^\T]*? \N{>=400}' -Key '${time:hour}' -Path ./access.log

Key Count
--- -----
09      1
10      1
```
{{< /tab >}}
{{< /tabs >}}

### Every row has the key `$ip`

The key needs braces: `'${ip}'`. Without them, `$ip` is normal text.

### `the pattern saves nothing as ip`

The key uses a name that is not in the pattern. Save the value under that name: `\I:ip` in place of `\I`.

## Next steps

- [Filter by value](../../pull-out-data/filter-by-value/) counts only some of the values, such as durations over a second.
- [Summarize a log](../summarize-a-log/) counts the kinds of line in a log.
- [Aggregates](../../../reference/aggregates/) in the reference lists every option for counting.

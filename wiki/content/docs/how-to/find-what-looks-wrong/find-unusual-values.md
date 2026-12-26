---
title: Find unusual values
linkTitle: Find unusual values
weight: 1
aliases:
  - /docs/how-to/find-outliers/
---

A limit such as "slower than 500 ms" is easy to write and often wrong. One page of a site is
always slow, another is always fast, and one limit cannot suit both. This guide finds the values
that are unusual compared with their own history.

## The log

A monitor writes one line a minute. Each line has the time three pages took, in milliseconds:

```console
$ cat timings.log
09:00 checkout_ms=1900 cart_ms=52 products_ms=48
09:01 checkout_ms=2100 cart_ms=47 products_ms=45
09:02 checkout_ms=1850 cart_ms=55 products_ms=51
09:03 checkout_ms=1950 cart_ms=49 products_ms=950
09:04 checkout_ms=2050 cart_ms=51 products_ms=47
```

Look at 09:03. The products page usually takes about 48 ms, and at 09:03 it took 950. The checkout
page takes about 1,900 ms every minute, which is normal for it. The task is to report the first
and leave out the second.

## A fixed limit finds too much

`\N` matches a number, and `\N{>500}` matches a number over 500:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\N{>500}' timings.log
09:00 checkout_ms=1900 cart_ms=52 products_ms=48
09:01 checkout_ms=2100 cart_ms=47 products_ms=45
09:02 checkout_ms=1850 cart_ms=55 products_ms=51
09:03 checkout_ms=1950 cart_ms=49 products_ms=950
09:04 checkout_ms=2050 cart_ms=51 products_ms=47
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "09:00 checkout_ms=1900 cart_ms=52 products_ms=48
09:01 checkout_ms=2100 cart_ms=47 products_ms=45
09:02 checkout_ms=1850 cart_ms=55 products_ms=51
09:03 checkout_ms=1950 cart_ms=49 products_ms=950
09:04 checkout_ms=2050 cart_ms=51 products_ms=47
";
let pat = trex::parse(r"\N{>500}").expect("valid pattern");
let found: Vec<&str> = trex::scan(&pat, log.as_bytes()).iter().map(|m| &log[m.range()]).collect();
assert_eq!(found, ["1900", "2100", "1850", "1950", "950", "2050"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = open("timings.log").read()
>>> [m.text for m in trex.Pattern(r"\N{>500}").scan(log)]
['1900', '2100', '1850', '1950', '950', '2050']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\N{>500}' -Path ./timings.log | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         1 1900
         2 2100
         3 1850
         4 1950
         4 950
         5 2050
```
{{< /tab >}}
{{< /tabs >}}

Every line has a number over 500, because the checkout page is always that slow. A higher limit does
not help. At 2000 the search leaves out the 950 and still finds two normal checkouts.

## Compare each page with its own history

Save the page's name, then compare the number with the earlier numbers of the same page. The earlier
numbers are on other lines, so the command is `trex scan`, which compares the pattern with the whole
file:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W:page "=" \N{>+1:page}:took' timings.log -H
timings.log:4:35: "products_ms=950"  captures: page="products_ms", took="950"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "09:00 checkout_ms=1900 cart_ms=52 products_ms=48
09:01 checkout_ms=2100 cart_ms=47 products_ms=45
09:02 checkout_ms=1850 cart_ms=55 products_ms=51
09:03 checkout_ms=1950 cart_ms=49 products_ms=950
09:04 checkout_ms=2050 cart_ms=51 products_ms=47
";
let pat = trex::parse(r#"\W:page "=" \N{>+1:page}:took"#).expect("valid pattern");
let found: Vec<&str> = trex::scan(&pat, log.as_bytes()).iter().map(|m| &log[m.range()]).collect();
assert_eq!(found, ["products_ms=950"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> unusual = trex.Pattern(r'\W:page "=" \N{>+1:page}:took')
>>> [(m["page"], m["took"]) for m in unusual.scan(log)]
[('products_ms', '950')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\W:page "=" \N{>+1:page}:took' -Path ./timings.log | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         4 products_ms=950
```
{{< /tab >}}
{{< /tabs >}}

The only match is on line 4: the products page at 09:03.

### How the pattern works

| Part | What it does here |
|---|---|
| `\W:page` | Matches a word and saves it under the name `page`. The word is `checkout_ms`, `cart_ms` or `products_ms`. |
| `"="` | Matches the equals sign. |
| `\N` | Matches a number. |
| `{>+1:page}` | Keeps the number only if it is at least ten times the usual value for this `page`. |
| `:took` | Saves the number under the name `took`, so the output shows it. |

TREX reads the log from the top. For each name, it collects the numbers that came after that name on
earlier lines. At `products_ms=950` the earlier numbers are 48, 45 and 51. The new number is about
twenty times as large, so it matches. At `checkout_ms=1950` the earlier numbers are 1900, 2100 and
1850, so it does not match.

### See what a value was compared with

`--explain` prints the comparison under each match:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W:page "=" \N{>+1:page}:took' timings.log --explain
[181..196] "products_ms=950"  captures: page="products_ms", took="950"
  tokens: word "products_ms", punct "=", number "950"
  magnitude: 3.46 "products_ms"
  baseline: key page: mean 1.68, spread 0.02, over 3 "products_ms"
  magnitude: 0.00 "="
  baseline: key page: mean 1.68, spread 0.02, over 3 "="
  magnitude: 2.98 "950"
  baseline: key page: mean 1.68, spread 0.02, over 3 "950"
  route: the set engine over a whole lex
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"09:00 checkout_ms=1900 cart_ms=52 products_ms=48
09:01 checkout_ms=2100 cart_ms=47 products_ms=45
09:02 checkout_ms=1850 cart_ms=55 products_ms=51
09:03 checkout_ms=1950 cart_ms=49 products_ms=950
09:04 checkout_ms=2050 cart_ms=51 products_ms=47
";
let unusual = trex::parse(r#"\W:page "=" \N{>+1:page}:took"#).expect("valid pattern");
let found = trex::captures(&unusual, log, &trex::scan(&unusual, log));
let explainer = trex::explain::Explainer::new(&unusual, log, &trex::ShapeSet::new());
let why = explainer.explain(&found[0], "");
let history = why.readings.iter().rfind(|reading| reading.axis == "baseline").expect("a history");
assert_eq!(history.text, "950");
assert_eq!(history.value, "key page: mean 1.68, spread 0.02, over 3");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> why = unusual.find(log).explain(log)
>>> for reading in why["readings"][-2:]:
...     print(reading)
('magnitude', '950', '2.98')
('baseline', '950', 'key page: mean 1.68, spread 0.02, over 3')
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $found = Select-TrexMatch '\W:page "=" \N{>+1:page}:took' -Path ./timings.log -Explain
PS> $found.Explanation.Readings | Select-Object -Last 2 Axis, Text, Value

Axis      Text Value
----      ---- -----
magnitude 950  2.98
baseline  950  key page: mean 1.68, spread 0.02, over 3
```
{{< /tab >}}
{{< /tabs >}}

The `baseline` lines describe the history. `over 3` means that TREX used three earlier values. The
mean is a power of ten: 1.68 means 10 to the power 1.68, which is about 48 ms. The matched number is
2.98, which is 950 ms.

## Choose the size of the change

The number after `+` or `-` is a power of ten, so `+1` means ten times the usual value and `+2`
means a hundred times:

| Condition | What it matches |
|---|---|
| `{>+2:page}` | A hundred times the usual value, or more. |
| `{>+1:page}` | Ten times the usual value, or more. |
| `{>+0.3:page}` | Twice the usual value, or more. |
| `{<-1:page}` | A tenth of the usual value, or less. |

Start with `+1`. If it leaves out a change that matters, try `+0.3`. If it finds normal values, try a
larger number.

## A second example: a table of daily orders

A shop exports its orders and refunds for each day. The values have no names beside them, only a
column:

```console
$ cat orders.csv
date,orders,refunds
2026-09-01,212,3
2026-09-02,198,4
2026-09-03,205,2
2026-09-04,220,61
2026-09-05,1,3
2026-09-06,207,5
```

Two days look wrong. September 4 has 61 refunds, and September 5 has a single order. `:phase`
compares a number with the earlier numbers in the same column. `--lines 2..` starts at the second
line, which leaves out the header:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\N{>+1:phase} | \N{<-1:phase}' orders.csv --lines 2.. -H
orders.csv:5:16: "61"
orders.csv:6:12: "1"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;
use trex::window::{Select, window_of};

let table = b"date,orders,refunds
2026-09-01,212,3
2026-09-02,198,4
2026-09-03,205,2
2026-09-04,220,61
2026-09-05,1,3
2026-09-06,207,5
";
let rows = window_of(table, Select::parse_range("2..").expect("a range"), &RecordUnit::Line).expect("lines read");
let pat = trex::parse(r"\N{>+1:phase} | \N{<-1:phase}").expect("valid pattern");
let found: Vec<&[u8]> = trex::scan(&pat, &rows.bytes).iter().map(|m| &rows.bytes[m.range()]).collect();
assert_eq!(found, [&b"61"[..], &b"1"[..]]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> orders = open("orders.csv").read()
>>> [m.text for m in trex.Pattern(r"\N{>+1:phase} | \N{<-1:phase}").scan(orders, lines="2..")]
['61', '1']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\N{>+1:phase} | \N{<-1:phase}' -Path ./orders.csv -Lines 2.. | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         5 61
         6 1
```
{{< /tab >}}
{{< /tabs >}}

The pattern has two halves joined by `|`, which means "or". The first half finds the 61 refunds,
and the second finds the single order.

TREX works out the columns itself. Every row repeats the same five tokens: a date, a comma, a
number, a comma and a number. The place of a token in that repeat is its column. No separator has to
be named, so the same pattern works on tabs, spaces or bars.

## Common mistakes

### The header row is read as data

Without `--lines 2..` the same scan finds nothing at all:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\N{>+1:phase}' orders.csv
no match
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let table = b"date,orders,refunds
2026-09-01,212,3
2026-09-02,198,4
2026-09-03,205,2
2026-09-04,220,61
2026-09-05,1,3
2026-09-06,207,5
";
let unusual = trex::parse(r"\N{>+1:phase}").expect("valid pattern");
assert!(trex::scan(&unusual, table).is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r"\N{>+1:phase}").scan(orders)
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\N{>+1:phase}' -Path ./orders.csv
```
{{< /tab >}}
{{< /tabs >}}

The header word `refunds` is in the same column as the numbers, so it becomes part of their
history. Leave the header out whenever a table has one.

### The first value is never reported

The first value of a name or a column has nothing to be compared with, so it never matches. If a
problem can be on the first line, add a fixed limit as well:
`\W:page "=" (\N{>+1:page} | \N{>5000})`.

### The values have units

For TREX, `950ms` is not a number. It is a duration, one token with its own atom, `\R`. A comparison
with earlier values needs plain numbers, and with a duration it compares the wrong thing. Remove the
units first, save the result, and search that:

```console
$ cat with-units.log
09:00 checkout=1900ms cart=52ms products=48ms
09:01 checkout=2100ms cart=47ms products=45ms
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite '\R:t' '${t:value}' with-units.log
09:00 checkout=1900 cart=52 products=48
09:01 checkout=2100 cart=47 products=45
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"09:00 checkout=1900ms cart=52ms products=48ms\n";
let duration = trex::parse(r"\R:t").expect("valid pattern");
let number = trex::Template::parse("${t:value}", &duration.capture_names()).expect("valid template");
assert_eq!(trex::rewrite(&duration, &number, log), b"09:00 checkout=1900 cart=52 products=48\n");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> print(trex.Pattern(r"\R:t").rewrite("${t:value}", open("with-units.log").read()), end="")
09:00 checkout=1900 cart=52 products=48
09:01 checkout=2100 cart=47 products=45
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Edit-TrexText '\R:t' '${t:value}' -Path ./with-units.log
09:00 checkout=1900 cart=52 products=48
09:01 checkout=2100 cart=47 products=45
```
{{< /tab >}}
{{< /tabs >}}

A fixed limit has no such problem: `\R{>500ms}` compares durations by their length in time,
whichever unit each one is written in.

### Small changes are reported

`{>+2s:page}`, with an `s`, counts standard deviations instead of powers of ten. A standard
deviation is the usual distance of a value from the average. When the earlier values are few and
close together, that distance is tiny, and a normal value is reported:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W:page "=" \N{>+2s:page}:took' timings.log -H
timings.log:3:24: "cart_ms=55"  captures: page="cart_ms", took="55"
timings.log:3:35: "products_ms=51"  captures: page="products_ms", took="51"
timings.log:4:35: "products_ms=950"  captures: page="products_ms", took="950"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "09:00 checkout_ms=1900 cart_ms=52 products_ms=48
09:01 checkout_ms=2100 cart_ms=47 products_ms=45
09:02 checkout_ms=1850 cart_ms=55 products_ms=51
09:03 checkout_ms=1950 cart_ms=49 products_ms=950
09:04 checkout_ms=2050 cart_ms=51 products_ms=47
";
let deviations = trex::parse(r#"\W:page "=" \N{>+2s:page}:took"#).expect("valid pattern");
let found: Vec<&str> = trex::scan(&deviations, log.as_bytes()).iter().map(|m| &log[m.range()]).collect();
assert_eq!(found, ["cart_ms=55", "products_ms=51", "products_ms=950"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r'\W:page "=" \N{>+2s:page}:took').scan(log)]
['cart_ms=55', 'products_ms=51', 'products_ms=950']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\W:page "=" \N{>+2s:page}:took' -Path ./timings.log | Select-Object LineNumber, Text

LineNumber Text
---------- ----
         3 cart_ms=55
         3 products_ms=51
         4 products_ms=950
```
{{< /tab >}}
{{< /tabs >}}

A cart time of 55 ms is not a problem. Use the `s` form only on a long history, and use `+1` or
`+0.3` on a short one.

## Next steps

- [Find where a trend turns](../find-where-a-trend-turns/) for values that change slowly.
- [Filter by value](../../pull-out-data/filter-by-value/) for fixed limits on times, sizes and addresses.
- [The context axis](../../../reference/axes/context/) for every history a value can be compared with.

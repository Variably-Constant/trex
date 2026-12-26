---
title: Values and settings
linkTitle: Values and settings
weight: 2
---

A number, a size, a duration or a time in a match has a value that a program can compare and add up.

```console
$ cat requests.log
2026-03-02 09:14:02 GET /orders 1.5KB in 120ms
2026-03-02 09:14:05 GET /orders 12KB in 2400ms
2026-03-02 09:14:09 GET /cart 800B in 95ms
```

## Read a value

`rewrite::Matched` gives the value of a saved name. It needs the names of the pattern and their kinds:

```rust
use trex::rewrite::Matched;

let log = b"2026-03-02 09:14:02 GET /orders 1.5KB in 120ms
2026-03-02 09:14:05 GET /orders 12KB in 2400ms
2026-03-02 09:14:09 GET /cart 800B in 95ms
";
let request = trex::parse(r"\Z:size \W \R:took").expect("valid pattern");
let (names, kinds) = (request.capture_names(), request.capture_kinds());

let mut bytes = 0.0;
for m in trex::captures_iter(&request, log) {
    let m = Matched::with_kinds(&m, log, &names, &kinds);
    let size = m.value("size").expect("a size");
    bytes += size.as_decimal().expect("a number").nearest_f64();
}
assert_eq!(bytes, 14_300.0);
```

`1.5KB` is 1,500 bytes, and `1.5KiB` is 1,536 bytes.

`value` returns a `typed::TypedValue`:

| Kind in the pattern | Value |
|---|---|
| `\N` number | `Num`, with the number. |
| `\Z` size | `Num`, in bytes. |
| `\R` duration | `Num`, in nanoseconds. |
| `\$` money, `\%` percentage | `Num`, without the sign. |
| `\T` time | `Instant`, with the fields of the date and the time. |
| `\I` address | `Ip`. |
| `\{cidr}` block of addresses | `Cidr`, with the address and the prefix length. |
| `\V` version | `Version`, with its parts. |

It returns `None` for a name that covers several tokens, for `\{quantity}`, and for a kind without a value, such as a word.

| Method | Result |
|---|---|
| `value.compare(&other)` | The order of two values of one kind. |
| `value.as_decimal()` | The `Decimal` of a `Num`. |
| `decimal.nearest_f64()` | The nearest `f64`. |
| `decimal.to_text()` | The exact decimal digits. A `Decimal` never rounds. |
| `value.json(kind, style, clock)` | The value as JSON. |

`ValueStyle` chooses the [form of the JSON](../../cli/scan/) and the unit of a duration.

## Time zone, clock and date order

These settings are for the whole program. They change how TREX reads times:

| Function | Effect |
|---|---|
| `set_now(Some(seconds))` | `{age<2h}` and `{<now}` use this time, in seconds since 1970. `None` selects the system clock. |
| `set_tz_offset(7200)` | A time without a zone is in this zone, in seconds east of UTC. |
| `set_date_order_day_first(true)` | `03/02/2026` is February 3. |

```rust,standalone_crate
let log = b"2026-03-02 09:14:02 GET /orders 1.5KB in 120ms
2026-03-02 09:14:05 GET /orders 12KB in 2400ms
2026-03-02 09:14:09 GET /cart 800B in 95ms
";
trex::set_now(Some(1_772_442_850));
let recent = trex::parse(r"\T{age<5s}").expect("valid pattern");
let spans = trex::scan(&recent, log);
assert_eq!(spans.len(), 1);
assert_eq!(&log[spans[0].range()], b"2026-03-02 09:14:09");
```

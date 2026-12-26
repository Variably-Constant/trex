---
title: Prefilters
linkTitle: Prefilters
weight: 5
---

A prefilter is a small summary of a text. It shows quickly that a word is not in the text. For every other word, only a
search shows whether it is there:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex prefilter --text 'invoice-1024 sent, port=10230' --literal invoice-1024 --literal invoice-2048 --literal invoice-1023
bloom: "invoice-1024" -> might occur; present (confirmed)
bloom: "invoice-2048" -> ABSENT (rejected with no corpus scan)
bloom: "invoice-1023" -> might occur; filter false positive
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::prefilter::{BloomFilter, Membership};

let filter = BloomFilter::build(b"invoice-1024 sent, port=10230");
assert!(filter.might_contain(b"invoice-1024"));
assert!(!filter.might_contain(b"invoice-2048"));
assert!(filter.might_contain(b"invoice-1023"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> filter = trex.Prefilter("invoice-1024 sent, port=10230")
>>> for result in filter.test("invoice-1024", "invoice-2048", "invoice-1023"):
...     print(result.literal, result.might_occur, result.occurs)
invoice-1024 True True
invoice-2048 False False
invoice-1023 True False
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Test-TrexPrefilter -InputObject 'invoice-1024 sent, port=10230' -Literal invoice-1024, invoice-2048, invoice-1023

Literal      Filter MightOccur Occurs
-------      ------ ---------- ------
invoice-1024 Bloom  True       True
invoice-2048 Bloom  False      False
invoice-1023 Bloom  True       False
```
{{< /tab >}}
{{< /tabs >}}

| Result | Meaning |
|---|---|
| `ABSENT` | The word is not in the text. This is always correct. |
| `might occur; present (confirmed)` | The filter did not exclude the word, and a search found it. |
| `might occur; filter false positive` | The filter did not exclude the word, but it is not in the text. |

The filter has each sequence of four bytes in the text. All of the sequences in `invoice-1023` occur: `1023` is in the port
number, and the others are in `invoice-1024`. A word with fewer than four bytes is never excluded.

## Use a filter in a program

A program makes the filter one time, and then tests many words:

| Language | Make a filter | Test a word |
|---|---|---|
| Rust | `BloomFilter::build(text)` | `filter.might_contain(word)` |
| Python | `trex.Prefilter(text)` or `trex.Prefilter(path=FILE)` | `filter.might_contain(word)` |
| PowerShell | `New-TrexPrefilter -InputObject TEXT` | `$filter.MightContain($word)` |

The guide [Speed up repeated searches](../../../how-to/search-files/speed-up-repeated-searches/#a-third-example-hundreds-of-words-in-one-text)
has an example with a log.

## Kinds of filters

All kinds give the same result for a word that is in the text:

| Command line | Rust | Python |
|---|---|---|
| `--filter bloom`, the default | `BloomFilter` | `kind="bloom"` |
| `--filter cuckoo` | `CuckooFilter` | `kind="cuckoo"` |
| `--filter xor` | `XorFilter` | `kind="xor"` |

`--verify` tests all three kinds with this text. It prints how many parts of the text they excluded, which must be 0, and
how many other words they excluded.

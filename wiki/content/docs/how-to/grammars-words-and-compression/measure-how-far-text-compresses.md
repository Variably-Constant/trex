---
title: Measure how far text compresses
linkTitle: Measure how far text compresses
weight: 4
aliases:
  - /docs/how-to/compress-text/
---

A web shop stores its logs compressed. The developers plan to write each log entry as JSON. The question is how much more
storage that needs. `trex compress` estimates the compressed size of a text. It does not write a compressed file.

The normal TREX program does not have this command. Build it from the source of TREX:

```sh
cargo build --release --features compress
```

## The same entries in two formats

```console
$ cat plain.log
2026-03-02T09:17:22Z INFO order 4410 paid by carla@example.com in 137ms
2026-03-02T09:19:52Z INFO order 4411 paid by greta@example.com in 134ms
2026-03-02T09:22:04Z INFO order 4412 paid by anna@example.com in 108ms
2026-03-02T09:24:52Z INFO order 4413 paid by jonas@example.com in 117ms
2026-03-02T09:25:13Z INFO order 4414 paid by emil@example.com in 133ms
$ cat events.jsonl
{"time": "2026-03-02T09:17:22Z", "level": "INFO", "order": 4410, "state": "paid", "customer": "carla@example.com", "ms": 137}
{"time": "2026-03-02T09:19:52Z", "level": "INFO", "order": 4411, "state": "paid", "customer": "greta@example.com", "ms": 134}
{"time": "2026-03-02T09:22:04Z", "level": "INFO", "order": 4412, "state": "paid", "customer": "anna@example.com", "ms": 108}
{"time": "2026-03-02T09:24:52Z", "level": "INFO", "order": 4413, "state": "paid", "customer": "jonas@example.com", "ms": 117}
{"time": "2026-03-02T09:25:13Z", "level": "INFO", "order": 4414, "state": "paid", "customer": "emil@example.com", "ms": 133}
```

## The file size is not enough

The plain file has 358 bytes and the JSON file has 628, which is 75% more. Most of the additional bytes are names such as
`"customer"`. They are the same in each line, and a compression program needs very little space for a repeated text.

## Estimate the compressed size

```console
$ trex compress plain.log
trex compress: 358 bytes -> 105 bytes  (2.342 bits/byte, 29.3% of original)
  coder: logistic mix + orbit + baked prior   0.01 MB/s   (--compare for the full table)
$ trex compress events.jsonl
trex compress: 628 bytes -> 142 bytes  (1.797 bits/byte, 22.6% of original)
  coder: logistic mix + orbit + baked prior   0.03 MB/s   (--compare for the full table)
```

After compression, the JSON file needs only 37 bytes more than the plain file.

| Part of the output | Meaning |
|---|---|
| `358 bytes -> 105 bytes` | The size of the text, and its estimated size after compression. |
| `2.342 bits/byte` | The estimate for each byte of the text. Without compression, a byte has 8 bits. |
| `29.3% of original` | The estimated size, compared with the size of the text. |
| `coder` | The method and the speed of this run. |

## How the estimate works

TREX reads the text from the start. For each byte, it calculates how probable this byte is after the bytes before it. A
probable byte needs almost no space, and an unexpected one needs much:

| Part of `events.jsonl` | Space that it needs |
|---|---|
| `"customer": "` in line 1 | Much, because it is new. |
| `"customer": "` in the other lines | Almost none, because it comes after every state. |
| `4411` after `4410` | Little, because only the last digit changes. |
| `137` in `"ms": 137` | Much, because the lines before it do not show this number. |

Each name in the JSON file is new only once. With more entries, the difference between the two formats becomes smaller:

| Entries | Plain, compressed | JSON, compressed | Difference |
|---|---|---|---|
| 5 | 105 bytes | 142 bytes | 35% |
| 100 | 734 bytes | 792 bytes | 8% |
| 1,000 | 4,824 bytes | 4,930 bytes | 2% |

For a real log with many entries, JSON costs almost no additional storage.

## Choose the options

| Option | When to use it |
|---|---|
| `--no-baked` | For logs and data. The result is almost the same, and a run needs about 100 MB of memory in place of 1.6 GB. |
| `--max-bytes 1000000` | For a large file. TREX reads only the first million bytes. |
| `--chunks 0` | For a large file. TREX divides it between all processor cores. The estimate is then a little too high. |
| `--compare` | To print the estimates of other methods too. |

Without `--no-baked`, TREX prepares statistics of English text before each run. They help only with short English texts.

## A second example: a number for each request

The developers also plan a random number in each entry, to find all entries of one request:

```console
$ cat numbered.log
2026-03-02T09:17:22Z INFO order 4410 paid by carla@example.com in 137ms request=e57b47b9-93f3-4fc7-a2b8-a158e9f0fcf8
2026-03-02T09:19:52Z INFO order 4411 paid by greta@example.com in 134ms request=02635545-9390-487c-8364-92adbb4bb95c
2026-03-02T09:22:04Z INFO order 4412 paid by anna@example.com in 108ms request=265b9716-fc96-470a-a7b1-519df2e4d9af
2026-03-02T09:24:52Z INFO order 4413 paid by jonas@example.com in 117ms request=96772783-c8c8-4276-9eac-708b0f3b5607
2026-03-02T09:25:13Z INFO order 4414 paid by emil@example.com in 133ms request=b9eabb84-129d-4ca5-b743-79d5bc1dd3d8
$ trex compress numbered.log
trex compress: 583 bytes -> 247 bytes  (3.378 bits/byte, 42.4% of original)
  coder: logistic mix + orbit + baked prior   0.03 MB/s   (--compare for the full table)
```

The compressed size is more than twice as large as before. No byte of a random number is probable, so compression does not
make it smaller. With 1,000 entries, the log grows from 4,824 bytes to 25,887. A number that increases by one for each request
needs little space: the same log then has 5,899 bytes.

## Common mistakes

### The command is not in this program

The normal TREX program prints this message:

```text
trex compress: this binary was built without the compress feature; build one with: cargo build --release --features compress
```

Build TREX as shown at the top of this page.

### The estimate is larger than the file

Encrypted and compressed files contain no repetition. This file is an encrypted disk image:

```console
$ trex compress downloads/vault.img
trex compress: 4096 bytes -> 4300 bytes  (8.398 bits/byte, 105.0% of original)
  coder: logistic mix + orbit + baked prior   0.07 MB/s   (--compare for the full table)
```

Measure the text before it is encrypted or compressed.

### A short English text has a very low estimate

The statistics of English text in TREX make the estimate for a short sentence very low. `--no-baked` gives the size without
them:

```console
$ trex compress --text 'Thank you for your order. We will send it tomorrow.'
trex compress: 51 bytes -> 13 bytes  (2.014 bits/byte, 25.5% of original)
  coder: logistic mix + orbit + baked prior   0.00 MB/s   (--compare for the full table)
$ trex compress --text 'Thank you for your order. We will send it tomorrow.' --no-baked
trex compress: 51 bytes -> 39 bytes  (5.966 bits/byte, 76.5% of original)
  coder: logistic mix + orbit (corpus-free)   0.00 MB/s   (--compare for the full table)
```

### Another program gives a different size

Each compression program has its own method. `gzip` needs 170 bytes for `plain.log` and 210 for `events.jsonl`. Use
`trex compress` to compare two texts, and your compression program to find the exact size.

## Next steps

- [Find repeated passages](../../identify-and-read-other-files/find-repeated-passages/) prints which parts of a text repeat.
- [Summarize a log](../../work-with-logs/summarize-a-log/) finds the forms of the lines in a log.
- [Compression](../../../reference/tools/compression/) in the reference describes every option and method.

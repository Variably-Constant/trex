---
title: Compression
linkTitle: Compression
weight: 6
---

`trex compress` estimates how small a text can be compressed. It does not write a compressed file. The command is only in a
program that you build with this option:

```sh
cargo build --release --features compress
```

This example estimates the size of a sentence:

```console
$ trex compress --text 'the quick brown fox jumps over the lazy dog the quick brown fox jumps'
trex compress: 69 bytes -> 15 bytes  (1.626 bits/byte, 21.7% of original)
  coder: logistic mix + orbit + baked prior   0.00 MB/s   (--compare for the full table)
```

| Part of the output | Meaning |
|---|---|
| `69 bytes -> 15 bytes` | The size of the text, and its estimated size after compression. |
| `1.626 bits/byte` | The estimate for each byte of the text. Without compression, a byte has 8 bits. |
| `21.7% of original` | The estimated size, compared with the size of the text. |
| `coder` | The method and the speed of this run. |

The guide [Measure how far text compresses](../../../how-to/grammars-words-and-compression/measure-how-far-text-compresses/)
explains the result with an example.

## The English text in TREX

TREX contains statistics of English text, which improve the estimate for short texts. Each run prepares them first:

| Option | Memory | Disk | Use it for |
|---|---|---|---|
| None | About 1.6 GB | None | English texts. |
| `--no-baked` | About 100 MB | None | Logs, data and other languages. TREX does not use the statistics. |
| `--prior-cache FOLDER` | About 340 MB | 1.4 GB | Many runs. The first run writes the prepared statistics to the folder, and later runs start faster. |

## Large files

| Option | Effect |
|---|---|
| `--max-bytes N` | Reads only the first N bytes. |
| `--chunks N` | Divides the file into N parts, one for each processor core. `0` uses all cores. |
| `--gpu` | Uses an NVIDIA graphics card. |
| `--hybrid` | Uses the graphics card and the processor together. |

These options are faster, and the estimate is a little higher, because each part starts without the parts before it.

| Variable | Effect with `--gpu` and `--hybrid` |
|---|---|
| `TREX_GPU_CHUNK` | The size of one part in bytes. |
| `TREX_GPU_OVERLAP` | The number of bytes that each part reads again from the part before it. |

## Other methods

`--compare` prints the estimates of all methods in bits for each byte. A lower number is better:

| Name in the output | Method |
|---|---|
| `raw` | No compression. |
| `adaptive order-0` | Uses only how often each byte occurs. |
| `multi-scale mix, order-4` | Uses up to four bytes before each byte. |
| `BPE stream alone` | [Splits words into pieces](../subword-tokenizers/), without the size of the list of pieces. |
| `BPE stream + codebook` | The same with the size of the list. |
| `PPM order-3`, `order-8`, `order-16` | Finds the last 3, 8 or 16 bytes earlier in the text. |
| `PPM order-16 + orbit context` | The same, and also ignores case and digits. |
| `logistic mix` | Combines the results of several lengths. |
| `logistic mix + orbit models` | The same, and also ignores case and digits. This is `--no-baked`. |
| `+ baked model` | The same with the English statistics. This is the default. |
| `CTW depth-24` | Combines all lengths up to 24 bits. |

`--second-mixer` adds a method that uses the rhythm of the text. It needs a large file, because its settings are part of the
estimate.

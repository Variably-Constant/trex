---
title: trex tokens, detect and others
linkTitle: tokens, detect, lenses, lib
weight: 8
---

These commands show how TREX reads an input, and which names it has.

## `trex tokens`

```text
trex tokens FILE [OPTION]...
trex tokens --text TEXT [OPTION]...
```

`trex tokens` lists the tokens of an input, with the place, the kind and the text of each:

```console
$ trex tokens --text 'login from 10.0.0.12 took 1450ms'
[0..5] word "login"
[6..10] word "from"
[11..20] ip "10.0.0.12"
[21..25] word "took"
[26..32] duration "1450ms"
```

| Option | Effect |
|---|---|
| `--whitespace` | Also lists the spaces. |
| `--lens NAME` | Reads the input in a certain way, such as `standard` for the bytes as they are. |
| `--verbose` | Prints which lenses TREX used. |
| `--json` | Prints the tokens as JSON, with their values. |
| `--super` | Lists the supertokens. A supertoken is a group of tokens, such as a call or a list. |
| `--super --layer NAME` | Lists the units of one kind: `line`, `sentence`, `clause`, `paragraph`, `document` or `role`. |
| `--binary` | Reads a file with zero bytes. |
| `--lib`, `--kind`, `--shape`, `--shape-after`, `--let`, `--declare` | [Declarations](../scan/#declarations). |

With `--super`, the options [`--sentence-marks`, `--line-ends` and `--clause-marks`](../axis-commands/#where-a-sentence-ends)
also work.

Some inputs have more information in each line:

| Input | Added to each token |
|---|---|
| Encoded text, such as base64 | `(input 0..3)`, the place in the original input. |
| JSON, YAML, XML, CSV | `path=/user/name`, the path of the value. |
| A database table | `row=3 column=name`. |
| A MIDI file | The track, the time and the values of the event. |
| An archive or a program | The name of the part, at the start of the line. |

[How tokens are read](../../detection/how-tokens-are-read/) explains how TREX chooses the reading.

## `trex detect`

```text
trex detect [FILE|FOLDER|-]... [--json] [--no-open] [--hidden] [--no-ignore]
trex detect --text TEXT [--json]
```

`trex detect` prints the type of a file from its contents. [Detection](../../detection/) lists the options and the
types.

## `trex lenses`

```text
trex lenses [--json] [--lib FILE]
```

`trex lenses` lists the names that `--lens` accepts:

```console
$ trex lenses | head -4
name          kind    source   what
standard      cut     shipped  the cut that patterns read
compress      cut     shipped  the cut whose tokens a compressor codes: path commands apart from their numbers, signed numbers whole, the typed recognizers off except hex colors
text          unwrap  shipped  text in UTF-16 or UTF-32, UTF-8 behind a byte order mark, or the encoding an XML declaration names where the bytes are valid in it, read as UTF-8
```

| Column | Meaning |
|---|---|
| `name` | The name. |
| `kind` | `cut` splits the input into tokens. `unwrap` decodes it. `mixed` does both. |
| `source` | `shipped`, or the file with the declaration. |
| `what` | A description. |

## `trex lib`

```text
trex lib [--json]
trex lib --test [FILE|FOLDER]...
```

`trex lib` lists the names that TREX has in addition to its short names, such as `\{iban}` and `\{docker_image}`:

```console
$ trex lib | head -4
name           form     guard    what
iban           kind     checked  an IBAN, compact or in groups of four, with its country's length and the mod 97-10 check
isbn           kind     checked  an ISBN-10 (mod 11, X as ten) or ISBN-13 (978 or 979, EAN check), hyphens or spaces allowed
vin            kind     checked  a vehicle identification number: seventeen characters without I, O or Q and the check digit ninth
```

`--test` runs the `test` lines of your own pattern files, and prints each one that fails.

## `trex escape`

```text
trex escape TEXT
```

`trex escape` prints a pattern that matches exactly this text:

```console
$ trex escape 'a+b (c)'
"a" "+" "b" "(" "c" ")"
```

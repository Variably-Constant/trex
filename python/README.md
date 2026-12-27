# TREX for Python

The [TREX](https://github.com/Variably-Constant/trex) engine as a Python module. TREX is a
regex-shaped pattern language over typed tokens, such as numbers, words, quoted strings, IP
addresses, URLs, email addresses, timestamps and balanced bracket groups. A pattern can save a
text and require it again later, and it can compare values. Matching does not backtrack.

```console
$ pip install trex-re
```

```python
>>> import trex
>>> p = trex.Pattern(r"<\W:t>.*</=t>")
>>> m = p.find("say <div>hi</div> now")
>>> (m.start, m.end, m.text, m["t"])
(4, 17, '<div>hi</div>', 'div')
>>> [m.text for m in trex.Pattern(r"\N{>=100}").find_iter("5 50 500 5000")]
['500', '5000']
>>> trex.Pattern(r"\E:e").rewrite("[${e:domain}]", "mail bob@x.com now")
'mail [x.com] now'
>>> trex.Pattern(r"\E:e").rewrite(lambda m: m["e:user"].upper(), "mail bob@x.com now")
'mail BOB now'
```

## Inputs and offsets

You can search a `str`, `bytes`, or a `trex.Input` made from a text, a buffer or a file.

- In a `str`, the position of a match counts characters, so `s[m.start:m.end] == m.text`.
- In `bytes`, the position counts bytes.
- `byte_start` and `byte_end` count bytes of the UTF-8 text for both.
- The result has the type of the input: a `str` gives `str`, and `bytes` give `bytes`.

## API

The [Python reference](https://wiki.variablyconstant.com/trex/reference/python/) describes every
class and function with its arguments. These are its pages:

- [Pattern](https://wiki.variablyconstant.com/trex/reference/python/pattern/): `Pattern` and `parse` compile a pattern, which finds, counts, splits and groups the matches in a text.
- [Match](https://wiki.variablyconstant.com/trex/reference/python/match/): the position of a match, its text, its saved names and their typed values.
- [Changes and masks](https://wiki.variablyconstant.com/trex/reference/python/changes/): `rewrite` with a template or a function, `redact`, and changes to files with a preview as a diff.
- [Files](https://wiki.variablyconstant.com/trex/reference/python/files/): searches and records in files, `files`, `read`, `head`, `tail`, `lines`, and the functions that follow a growing file.
- [Pattern sets and streams](https://wiki.variablyconstant.com/trex/reference/python/sets-and-streams/): `PatternSet` searches for many patterns at once, and `StreamScanner` searches input that arrives in pieces.
- [Declarations and rules](https://wiki.variablyconstant.com/trex/reference/python/declarations-and-rules/): `Library` reads pattern files, adds your own tokens to a pattern, and checks and corrects files with rules.
- [Tokens and file types](https://wiki.variablyconstant.com/trex/reference/python/tokens-and-file-types/): `tokens` lists the tokens of a text, `detect` names its type, `templates` lists the forms of its lines, and `infer` makes a pattern from examples.
- [Input](https://wiki.variablyconstant.com/trex/reference/python/input/): `Input` keeps a text, a buffer or a mapped file with its tokens, so several searches read it once.
- [Grammars, encoders, indexes and filters](https://wiki.variablyconstant.com/trex/reference/python/tools/): `Grammar`, `Bpe`, `Index` and `Prefilter`.
- [Axes](https://wiki.variablyconstant.com/trex/reference/python/axes/): `trex.axes` has one function for each of the seventeen axes, such as `magnitude`, `stress` and `units`, and each function returns a report.
- [Settings](https://wiki.variablyconstant.com/trex/reference/python/#settings): `set_now`, `set_tz_offset`, `set_date_order`, `set_lattice_memory`, `version` and `device_available`.

Other Python threads run during a search, except when the input is an `Input` made from a buffer
or a mapped file. The
[pattern syntax reference](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/)
describes the pattern language.

## Building

The wheel is built with [maturin](https://www.maturin.rs) from this directory of the
TREX repository, with the `gpu` feature and the stable ABI from Python 3.11:

```console
$ pip install maturin
$ maturin build --release -m python/Cargo.toml
```

PyPI has a wheel for Windows (`win_amd64`), Linux (`manylinux_2_28_x86_64`) and macOS
(`macosx_11_0_arm64`). Each one is installed and passes the test suite when it is built. The
library in the Windows wheel, `trex.pyd`, has an Authenticode signature by Variably Constant.

PyPI accepts no FreeBSD wheels, so pip builds TREX there from the source distribution. A wheel
built on FreeBSD 15.0 passes the same test suite. On a computer without a CUDA driver, TREX runs
on the CPU, and the missing driver is not an error.

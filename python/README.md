# TREX for Python

The [TREX](https://github.com/Variably-Constant/trex) engine as a Python module: a
regex-shaped pattern language whose alphabet is typed tokens (numbers, words, quoted
strings, IPs, URLs, emails, timestamps, balanced bracket groups, and the rest), with
long-distance binding, typed value predicates, and no catastrophic backtracking.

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

Every scan takes a `str` or `bytes`, or a `trex.Input` holding one, a buffer or a
file. A `str` is scanned as its UTF-8 bytes and reported in characters, so `s[m.start:m.end] == m.text`; `bytes` are scanned and
reported as bytes. A match also carries `byte_start` and `byte_end`, its UTF-8 byte
offsets, whatever the input was. Results come back in the input's type: `str` for
`str`, `bytes` for `bytes`.

## API

The [Python reference](https://wiki.variablyconstant.com/trex/reference/python/) gives every
class and function with its arguments. The module covers:

- [Patterns](https://wiki.variablyconstant.com/trex/reference/python/#pattern): `Pattern` and `parse` compile one, which finds, scans, greps, rewrites with a template or a callable, redacts, splits, counts and groups, over a text or the files `path=` names, and rewrites files in place or as a diff.
- [Matches](https://wiki.variablyconstant.com/trex/reference/python/#match): each `Match` has its span in the input's units and in bytes, its text, its registers, their typed values and kinds, and `explain` and `format`.
- [Inputs](https://wiki.variablyconstant.com/trex/reference/python/#input): `Input` holds a text, a buffer or a mapped file with the readings made of it, so several calls over one text lex it once.
- [Pattern sets and streams](https://wiki.variablyconstant.com/trex/reference/python/#patternset-and-streamscanner): `PatternSet` asks many patterns over one lex, and `StreamScanner` scans input pushed in chunks.
- [Libraries and rules](https://wiki.variablyconstant.com/trex/reference/python/#library): `Library` holds the shapes, kinds, patterns, lenses and rules of pattern files, checks the rules, fixes what they find and follows files as they grow.
- [Detection and tokens](https://wiki.variablyconstant.com/trex/reference/python/#detection): `detect` names what an input is and the regions inside it, `tokens` lists the tokens or supertokens it reads as, and `lenses` lists the lenses that can read it.
- [Records, templates and inference](https://wiki.variablyconstant.com/trex/reference/python/#functions): `query`, `records`, `templates` and `infer` read an input's records, the templates they share and a pattern from examples.
- [Files and following](https://wiki.variablyconstant.com/trex/reference/python/#functions): `files`, `read`, `head`, `tail`, `lines`, `follow`, `follow_lines`, `follow_rewrite` and `follow_redact`.
- [Grammars, encoders, indexes and filters](https://wiki.variablyconstant.com/trex/reference/python/#grammars-encoders-indexes-and-filters): `Grammar`, `Bpe`, `Index` and `Prefilter`.
- [The axes](https://wiki.variablyconstant.com/trex/reference/python/#axes): `trex.axes` reads the seventeen property axes, one function each, from `magnitude` and `stress` to `siblings` and `units`, each returning a report of its readings.
- [Settings](https://wiki.variablyconstant.com/trex/reference/python/#functions): `set_now`, `set_tz_offset`, `set_date_order`, `set_lattice_memory`, `scan_stats`, `version` and `device_available`.

Scans release the interpreter lock while they run, except over an `Input` holding a buffer or
a mapped file. The pattern language is documented in the
[pattern syntax reference](https://wiki.variablyconstant.com/trex/reference/pattern-syntax/).

## Building

The wheel is built with [maturin](https://www.maturin.rs) from this directory of the
TREX repository, with the `gpu` feature and the stable ABI from Python 3.11:

```console
$ pip install maturin
$ maturin build --release -m python/Cargo.toml
```

PyPI carries a wheel for Windows (`win_amd64`), Linux (`manylinux_2_28_x86_64`) and macOS
(`macosx_11_0_arm64`), each installed and its suite run when it is built; the Windows wheel's
library, `trex.pyd`, carries an Authenticode signature by Variably Constant. PyPI takes no
FreeBSD wheel, so pip builds one there from the source distribution; a wheel built on FreeBSD
15.0 passes the same suite. A host without a CUDA
driver runs the CPU engine; the device is probed once and its absence is not an error.

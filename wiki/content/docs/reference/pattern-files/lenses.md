---
title: Lenses in a pattern file
linkTitle: Lenses
weight: 6
---

`lens NAME = A B` gives a name to a [lens expression](../../records/lenses/#combine-lenses). `test lens` checks it with
examples:

```console
$ cat lenses.trex
lens packed_json = base64 gzip? json
test lens packed_json accepts "eyJhIjogMX0=" as "{\"a\": 1}" rejects "plain text"
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --lib lenses.trex --lens packed_json --text 'eyJhIjogMX0='
[1..4] name "a" path=/a (input 1..6)
[6..7] number "1" path=/a (input 8..10)
$ trex lib --test lenses.trex
lenses.trex: 1 test passed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut names = trex::ShapeSet::new();
names.declare_text(r#"lens packed_json = base64 gzip? json
test lens packed_json accepts "eyJhIjogMX0=" as "{\"a\": 1}" rejects "plain text"
"#).expect("a pattern file");
assert!(names.run_tests().is_empty());
let lens = trex::lens::parse_with("packed_json", &names).expect("a lens");
let reading = trex::lens::read_with(b"eyJhIjogMX0=", &lens, &names).expect("a reading");
assert_eq!(reading.bytes, br#"{"a": 1}"#);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> names = trex.Library.load("lenses.trex")
>>> [(t.path, t.value) for t in trex.tokens("eyJhIjogMX0=", lens="packed_json", lib=names)]
[('/a', 'a'), ('/a', 1)]
>>> [(test.name, test.passed) for test in names.test()]
[('packed_json', True)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $names = New-TrexLibrary -Path ./lenses.trex
PS> Get-TrexToken 'eyJhIjogMX0=' -Lens packed_json -Library $names | Select-Object Path, Value

Path Value
---- -----
/a   a
/a   1

PS> Test-TrexAtom -Library $names | Select-Object Name, Passed

Name        Passed
----        ------
packed_json   True
```
{{< /tab >}}
{{< /tabs >}}

| Part of `test lens` | The test passes if |
|---|---|
| `accepts "A"` | The lens can read A. |
| `accepts "A" as "B"` | The lens can read A, and the decoded text is B. |
| `rejects "A"` | The lens cannot read A. |

- `\xFF` in a text is the byte with this number in hex. `\"`, `\\`, `\n` and `\t` have the same meaning as in a
  [test for a name](../tests/).
- An expression can use the lenses from the lines above it.
- A name of a lens that TREX has, or of a kind, a shape, a sub-pattern or a rule in the same file, is an error.

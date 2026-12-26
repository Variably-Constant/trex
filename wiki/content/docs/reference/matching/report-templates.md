---
title: Report templates
linkTitle: Report templates
weight: 4
---

A report template is a line of your own for each match. TREX replaces the names in `${...}` with values from the match.

```console
$ cat access.log
10.0.0.5 GET /index.html 200 5120
10.0.0.7 GET /login 302 0
10.0.1.9 GET /missing 404 312
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\I:ip \W:verb' access.log --format 'line ${line}: ${verb} from ${ip}'
line 1: GET from 10.0.0.5
line 2: GET from 10.0.0.7
line 3: GET from 10.0.1.9
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"10.0.0.5 GET /index.html 200 5120";
let pattern = trex::parse(r"\I:ip \W:verb").expect("valid pattern");
let names = pattern.capture_names();
let template = trex::Template::parse_report("${verb} from ${ip}", &names).expect("valid template");
let found = trex::captures(&pattern, log, &trex::scan(&pattern, log));
assert_eq!(template.render(&found[0], log), "GET from 10.0.0.5");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = open("access.log").read()
>>> for m in trex.Pattern(r"\I:ip \W:verb").scan(log):
...     print(m.format("line ${line}: ${verb} from ${ip}", log))
line 1: GET from 10.0.0.5
line 2: GET from 10.0.0.7
line 3: GET from 10.0.1.9
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\I:ip \W:verb' -Path ./access.log -Format 'line ${line}: ${verb} from ${ip}'
line 1: GET from 10.0.0.5
line 2: GET from 10.0.0.7
line 3: GET from 10.0.1.9
```
{{< /tab >}}
{{< /tabs >}}

## Names

| Name | Value |
|---|---|
| `${0}` | The text of the match. |
| `${ip}` | The text that is saved under the name `ip`. |
| `${ip:octet1-3}` | A [part](../../rewriting/templates/#parts-of-a-value) of a saved value. |
| `${path}` | The file. `${path:name}` is its name without the folder. |
| `${line}` | The number of the line. |
| `${col}` | The column, in characters. |
| `${start}`, `${end}` | The place of the match, in the [unit of the language](../#places). |
| `${pattern}` | The name of the pattern, in a [pattern set](../pattern-sets/). |
| `\t`, `\n` | A tab, or a line break. |

A pattern cannot save a value under a name that the template uses for something else, such as `line`. TREX prints an
error, and you give the saved value another name.

## Names for conditions

A pattern can have a condition that measures the text. `\N{>+1}`, for example, finds a number that is at least ten times
larger than the usual one. A name with `@` prints the measured value:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\N{>+1}' --text 'sizes 12 15 9 4000' --format '${0}: size ${@magnitude}, usual size ${@baseline.mean}'
4000: size 3.60, usual size 1.38
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"sizes 12 15 9 4000";
let pattern = trex::parse(r"\N{>+1}").expect("valid pattern");
let found = trex::captures(&pattern, text, &trex::scan(&pattern, text));
let why = trex::explain::Explainer::new(&pattern, text, &trex::ShapeSet::new()).explain(&found[0], "");
let template = trex::Template::parse_report("${0}: size ${@magnitude}, usual size ${@baseline.mean}", &[]).expect("valid template");
assert_eq!(template.render_explained(&found[0], text, None, &why), "4000: size 3.60, usual size 1.38");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> text = "sizes 12 15 9 4000"
>>> m = trex.Pattern(r"\N{>+1}").find(text)
>>> m.format("${0}: size ${@magnitude}, usual size ${@baseline.mean}", text)
'4000: size 3.60, usual size 1.38'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\N{>+1}' -InputObject 'sizes 12 15 9 4000' -Format '${0}: size ${@magnitude}, usual size ${@baseline.mean}'
4000: size 3.60, usual size 1.38
```
{{< /tab >}}
{{< /tabs >}}

Both sizes are powers of ten: 3.60 is the size of 4000, and 1.38 is the size of 24.

| Name | Value | Parts, written after a dot |
|---|---|---|
| `${@kind}` | The kinds of the tokens. | |
| `${@guard}` | The check that a value passed, such as the check digit of a card number. | |
| `${@route}` | The method of the search. | |
| `${@magnitude}` | The size of a number as a power of ten. | |
| `${@baseline}` | The usual size of the numbers up to this one, as a power of ten. | `scope`, `mean`, `spread`, `count` |
| `${@spectral}` | The kind of text around a token. | `entropy`, `period`, `strength`, `novelty`, `texture` |
| `${@echo}` | The repetition of a value. | `count`, `occurrence`, `period`, `rung` |
| `${@order}` | The order of the values. | |
| `${@template}` | The form of the line. | `rarity`, `cut`, `template`, `count`, `covered` |
| `${@nesting}` | The depth in brackets. | `depth` |
| `${@seam}` | A place where the text changes. | `on`, `grain`, `cut` |
| `${@ambiguous}` | A place with two readings. | `contested`, `grain`, `cut` |
| `${@gravity}` | How strongly a token belongs to its group. | `strain`, `bound`, `class`, `grain` |
| `${@super}` | The [supertoken](../../pattern-syntax/structures/#supertokens) around the match, such as a call. | `role`, `depth`, `begins` |
| `${@phase}` | The place in a repeating sequence. | `phase`, `period` |
| `${@field}` | The column in a table. | `index` |
| `${@join}` | The value found in another file. | `occurs`, `other`, `rung`, `key` |

- A name prints an empty text if the pattern has no condition of this kind.
- With several tokens in a match, the name prints one value for each. `${@magnitude[0]}` prints only the first.
- [Axes](../../axes/) explains what each of them measures.

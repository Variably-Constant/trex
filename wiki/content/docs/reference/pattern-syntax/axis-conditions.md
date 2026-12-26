---
title: Conditions on measurements
linkTitle: Conditions on measurements
weight: 14
---

TREX measures each token in several ways: how large a number is, how often a text occurs, or how deep it is inside brackets.
Each measurement is an [axis](../../axes/), and a pattern can use it as a condition:

```console
$ cat worker.log
2026-03-02T08:00:00Z web1 took=120
2026-03-02T08:00:05Z web1 took=98
2026-03-02T08:00:03Z web2 took=110
2026-03-02T08:00:09Z web1 took=4800
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W:name "=" \N{>+1:name}' worker.log -H
worker.log:4:27: "took=4800"  captures: name="took"
$ trex scan '@order:desc \T' worker.log -H
worker.log:3:1: "2026-03-02T08:00:03Z"
$ trex scan '@novel \W' worker.log -H
worker.log:1:22: "web1"
worker.log:1:27: "took"
worker.log:3:22: "web2"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "2026-03-02T08:00:00Z web1 took=120
2026-03-02T08:00:05Z web1 took=98
2026-03-02T08:00:03Z web2 took=110
2026-03-02T08:00:09Z web1 took=4800
";
let rows = |pattern: &str, template: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    let row = trex::Template::parse_report(template, &pattern.capture_names()).expect("valid template");
    trex::captures(&pattern, log.as_bytes(), &trex::scan(&pattern, log.as_bytes())).iter().map(|m| row.render(m, log.as_bytes())).collect()
};
assert_eq!(rows(r#"\W:name "=" \N{>+1:name}"#, "${name}"), ["took"]);
assert_eq!(rows(r"@order:desc \T", "${0}"), ["2026-03-02T08:00:03Z"]);
assert_eq!(rows(r"@novel \W", "${0}"), ["web1", "took", "web2"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m["name"] for m in trex.Pattern(r'\W:name "=" \N{>+1:name}').scan(open("worker.log").read())]
['took']
>>> [m.text for m in trex.Pattern(r"@order:desc \T").scan(open("worker.log").read())]
['2026-03-02T08:00:03Z']
>>> [m.text for m in trex.Pattern(r"@novel \W").scan(open("worker.log").read())]
['web1', 'took', 'web2']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./worker.log -Raw | ConvertFrom-TrexText '\W:name "=" \N{>+1:name}'

name
----
took

PS> Select-TrexMatch '@order:desc \T' -Path ./worker.log -Raw
2026-03-02T08:00:03Z

PS> Select-TrexMatch '@novel \W' -Path ./worker.log -Raw
web1
took
web2
```
{{< /tab >}}
{{< /tabs >}}

- The first pattern finds a number that is at least ten times the usual number after the same name.
- The second one finds a time that is earlier than the time before it.
- The third one finds each word where it occurs for the first time.

These conditions compare tokens of different lines, so use `trex scan`. The default command compares one line at a time.

## Size of a number

A size here is a power of ten: `+1` means ten times as large, `+2` a hundred times, and `+0.3` two times.

| Condition | Matches a number |
|---|---|
| `\N{mag>=3}` | Of 1000 or more. |
| `\N{>+1}` | At least ten times the usual value of the 32 tokens before it. |
| `\N{<-1}` | At most a tenth of this usual value. |
| `\N{>+2s}` | More than two standard deviations above the usual value. |

A name after the size sets which values are the usual ones:

| Condition | Usual values |
|---|---|
| `\N{>+1:name}` | The values after the same saved `name`, with `=` or `:` between them. |
| `\N{>+1:phase}` | The values in the same column. The text must repeat a record, such as a row of a table. |
| `\N{>+1:regime}` | The values after the last change of the text, for example from words to data. |
| `\N{>+1:enclosing}` | The words before the brackets around the number. |

See [Magnitude](../../axes/magnitude/), [Context](../../axes/context/) and the guide
[Find unusual values](../../../how-to/find-what-looks-wrong/find-unusual-values/).

## New and repeated texts

| Condition | Matches a token |
|---|---|
| `@novel` | Where its text occurs for the first time. |
| `@echoed` | Whose text occurs two times or more. |
| `@echo>2`, `@echo=2`, `@echo<5` | Whose text occurs this number of times. |
| `@echo:nth=2`, `@echo:nth=-1` | At the second or at the last occurrence. |
| `@echo:period`, `@echo:period=40` | Whose text returns at equal distances, for example every 40 bytes. |
| `@novel:@old.log` | Whose text is not in the file `old.log`. |
| `@echoed:@old.log` | Whose text is also in the file `old.log`. |

`(?orbit:case @echo>2)` ignores upper and lower case. Punctuation is never counted. See [Echo](../../axes/echo/) and the guide
[Find repeated or new values](../../../how-to/find-what-looks-wrong/find-repeated-or-new-values/).

## Lines, order and columns

| Condition | Matches a token |
|---|---|
| `@shape:rare` | In a line with a rare form. |
| `@shape:rare<5`, `@shape:rare<1%` | In a line whose form has fewer than five lines, or less than one percent of the lines. |
| `@order:desc` | That is a time earlier than the time before it. Both times need a date. |
| `@order:asc` | That is the same time as the time before it, or a later time. |
| `@phase:2` | In the third column of a repeated record, because the first column is 0. |
| `@phase:2/6` | In the third column of records with six tokens. |

See [Shape](../../axes/shape/), [Clock](../../axes/clock/) and the guide
[Find rare lines](../../../how-to/work-with-logs/find-rare-lines-and-out-of-order-times/).

## Brackets

| Condition | Matches a token |
|---|---|
| `@nested>2` | Inside more than two pairs of brackets. |
| `@nested>=2` | Inside two pairs of brackets or more. |

See [Stress](../../axes/stress/).

## Kind of text and changes in a text

| Condition | Matches a token |
|---|---|
| `\F{texture:code}` | In a text like program code. The other names are `prose`, `math` and `data`. |
| `\F{entropy>0.9}` | In a part with mixed characters, such as a password. The scale is 0 to 1. |
| `\F{period=16}`, `\F{period}` | In a part that repeats every 16 bytes, or at any distance. |
| `\F{onset}` | Where the kind of text changes. |
| `@seam`, `@seam:byte`, `@seam:super` | Where the order of tokens, bytes or [supertokens](../structures/#supertokens) is unexpected. |
| `@seam>2` | At a strong change only. The number counts standard deviations. |
| `@ambiguous`, `@ambiguous>0.5` | Where the text can be read in two ways. The scale is 0 to 1. |

See [Spectral](../../axes/spectral/), [Seam](../../axes/seam/) and [Observation](../../axes/observation/).

## Neighbors

These conditions use the [gravity](../../axes/gravity/) axis, which measures which kinds of tokens often occur near each other:

| Condition | Matches a token |
|---|---|
| `@strain>90` | That is unusual after the tokens before it. The number is a percentage: 10 of 100 tokens match. |
| `@bound<10` | Where the text before and the text after belong together least. |
| `@kin("x")`, `=kin name` | Of the same group of kinds as `x` or as the saved name. |

`@strain:byte`, `@strain:super`, `@bound:byte` and `@bound:super` use bytes or supertokens in place of tokens.

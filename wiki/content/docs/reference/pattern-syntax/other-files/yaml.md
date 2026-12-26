---
title: YAML
linkTitle: YAML
weight: 4
---

TREX reads a YAML file as settings, lists and comments. Each value has a path that starts with the number of its
document, from 0. This example finds the command of every step:

```console
$ cat workflow.yaml
defaults: &base
  image: ubuntu:24.04
  timeout: 30
jobs:
  test:
    settings: *base
    steps:
      - run: cargo test
      - run: cargo clippy   # TODO: refuse warnings
  build:
    timeout: 90
    steps:
      - run: cargo build --release
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens workflow.yaml | head -12
[0..8] name "defaults" path=/0/defaults
[10..15] anchor "base" path=/0/defaults
[18..23] name "image" path=/0/defaults/image
[25..37] string "ubuntu:24.04" path=/0/defaults/image
[25..31] word "ubuntu" path=/0/defaults/image
[31..32] punct ":" path=/0/defaults/image
[32..37] number "24.04" path=/0/defaults/image
[40..47] name "timeout" path=/0/defaults/timeout
[49..51] number "30" path=/0/defaults/timeout
[52..56] name "jobs" path=/0/jobs
[60..64] name "test" path=/0/jobs/test
[70..78] name "settings" path=/0/jobs/test/settings
$ trex tokens workflow.yaml | trex 'string .*/run'
[110..120] string "cargo test" path=/0/jobs/test/steps/0/run
[134..146] string "cargo clippy" path=/0/jobs/test/steps/1/run
[222..243] string "cargo build --release" path=/0/jobs/build/steps/0/run
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::lens::{parse, read};

let text = br#"defaults: &base
  image: ubuntu:24.04
  timeout: 30
jobs:
  test:
    settings: *base
    steps:
      - run: cargo test
      - run: cargo clippy   # TODO: refuse warnings
  build:
    timeout: 90
    steps:
      - run: cargo build --release
"#;
let file = read(text, &parse("yaml").expect("a lens")).expect("a YAML file");
let find = |pattern: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("a pattern");
    let found = scan_reading(&pattern, &file).expect("a pattern for YAML");
    found.iter().map(|m| String::from_utf8_lossy(&file.bytes[m.range()]).into_owned()).collect()
};
assert_eq!(find(r"\{member}{name=run}"), ["run: cargo test", "run: cargo clippy", "run: cargo build --release"]);
assert_eq!(find(r"\{name}{=timeout} \{number}{>60}"), ["timeout: 90"]);
assert_eq!(find(r"\{alias}{=base}"), ["*base"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> tokens = trex.tokens(path="workflow.yaml")
>>> [t.value for t in tokens if t.path.endswith("/run") and t.kind == "string"]
['cargo test', 'cargo clippy', 'cargo build --release']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $tokens = Get-TrexToken -Path ./workflow.yaml
PS> ($tokens | Where-Object { $_.Path -like '*/run' -and $_.Kind -eq 'string' }).Value
cargo test
cargo clippy
cargo build --release
```
{{< /tab >}}
{{< /tabs >}}

The path `/0/jobs/test/steps/1/run` names the second step, because the entries of a list are counted from 0. The
patterns below run in Rust. For the other tools, see
[Which tools use these patterns](../#which-tools-use-these-patterns).

## Names and values

| Pattern | What it matches | In this file |
|---|---|---|
| `\{name}{=timeout}` | The name of a setting. | `timeout`, two times. |
| `\{string}{=cargo test}` | A text, compared as a whole. | `cargo test` |
| `\{string}{:cargo*}` | A text with a free part. | The three commands. |
| `"clippy"` | A word inside a text. | `clippy` |
| `\{name}{=timeout} \{number}{>60}` | A setting with a number above 60. | `timeout: 90` |
| `\{comment}{:*TODO*}` | A comment. | The comment about warnings. |
| `\{boolean}{=true}`, `\{null}` | `true` or `false`, and an empty value. | None. |

## Anchors, aliases and tags

An anchor gives a part of the file a name, and an alias uses this part in another place:

| Pattern | What it matches | In this file |
|---|---|---|
| `\{anchor}{=base}` | The place where the part gets its name. | `&base` |
| `\{alias}{=base}` | A place that uses the part. | `*base` |
| `\{member}{anchor=base}` | A setting that has this anchor or uses it. | `defaults` and `settings` |
| `\{tag}{:*str}` | A tag, which sets the kind of a value, such as `!!str`. | None. |

TREX does not put the named part in the place of the alias, so its values are found one time.

## Supertokens

A supertoken is a group of tokens that TREX reads as one unit:

| Pattern | What it matches | In this file |
|---|---|---|
| `\{member}{name=run}` | A name with its value. | The three commands. |
| `\{member}{path=/0/jobs/test/steps/1/run}` | The setting at this path. | `run: cargo clippy` |
| `\{member}{type=array}` | A setting whose value is a list. | Both `steps`. |
| `\{array}{len=2}` | A list with two entries. | The steps of `test`. |
| `\{object}{path=/0/defaults}` | The settings at this path. | `image` and `timeout` |
| `\{record}` | A whole document. | The file has one. |

The conditions are the ones for [JSON](../json/#supertokens), and these:

| Condition | What it compares |
|---|---|
| `type=alias` | The value is an alias. |
| `anchor` | The name of the anchor. |
| `tag` | The full name of the tag, such as `tag:yaml.org,2002:str`. |

## Rules

| Case | What TREX does |
|---|---|
| A value is `yes`, `no`, `on` or `off` | It is a text, as in YAML 1.2. Only `true` and `false` are booleans. |
| A number is in quotes, or has the tag `!!str` | It is a text. |
| The file has several documents, separated by `---` | Each one is a record, and its paths start with its number. |
| A name appears two times in one object | It reads the file as plain text. The lens `yaml` still reads it. |

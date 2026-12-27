---
title: Saved names
linkTitle: Saved names
weight: 8
---

`:name` after a part of a pattern saves the text that this part matches. Later in the same pattern, `=name` matches the same
text again. In this file, the first pattern finds the files that belong to the person who opened them:

```console
$ cat access.log
user=anna file=report owner=anna
user=bob file=plan owner=anna
user=eva file=notes owner=Eva
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '"user" "=" \W:who .*? "owner" "=" =who' access.log
user=anna file=report owner=anna
$ trex '"user" "=" \W:who .*? "owner" "=" =case who' access.log
user=anna file=report owner=anna
user=eva file=notes owner=Eva
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "user=anna file=report owner=anna
user=bob file=plan owner=anna
user=eva file=notes owner=Eva
";
let lines = |pattern: &str| -> Vec<usize> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    (1..).zip(log.lines()).filter(|(_, line)| trex::is_match(&pattern, line.as_bytes())).map(|(n, _)| n).collect()
};
assert_eq!(lines(r#""user" "=" \W:who .*? "owner" "=" =who"#), [1]);
assert_eq!(lines(r#""user" "=" \W:who .*? "owner" "=" =case who"#), [1, 3]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for line in trex.Pattern(r'"user" "=" \W:who .*? "owner" "=" =who').grep(path="access.log"):
...     print(line.text)
user=anna file=report owner=anna
>>> for line in trex.Pattern(r'"user" "=" \W:who .*? "owner" "=" =case who').grep(path="access.log"):
...     print(line.text)
user=anna file=report owner=anna
user=eva file=notes owner=Eva
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./access.log | Where-Object { Test-TrexMatch '"user" "=" \W:who .*? "owner" "=" =who' $_ }
user=anna file=report owner=anna

PS> Get-Content -Path ./access.log | Where-Object { Test-TrexMatch '"user" "=" \W:who .*? "owner" "=" =case who' $_ }
user=anna file=report owner=anna
user=eva file=notes owner=Eva
```
{{< /tab >}}
{{< /tabs >}}

`=case who` ignores upper and lower case, so the second pattern also finds `eva` and `Eva`. See
[Equal in another form](../comparisons/) for more comparisons of this kind.

| Pattern | Meaning |
|---|---|
| `\W:who` | Saves a word as `who`. |
| `(\W "." \W):file` | Saves the text of a group as `file`. |
| `=who` | The text of `who` again. |
| `\W::part` | Saves a name only inside the present pair of brackets, such as `\B(...)`. |

## Rules for names

- A name has letters, digits and `_`, and starts with a letter.
- `=name` works only after the part that saves the name. A pattern where nothing before `=name` saves the name is an error.
- If a pattern saves the same name two times, the second text replaces the first.
- `path`, `line`, `col`, `start` and `end` have another meaning in a report template. Do not use them as names there.

## Where a saved name is available

| Place | Form | Page |
|---|---|---|
| The same pattern | `=who` | This page. |
| A condition on a time or a number | `\T{>+10m:first}`, `\N{>+1:before}` | [Times](../time/), [Conditions on measurements](../axis-conditions/) |
| A report | `--format '${who}'` | [Report templates](../../matching/report-templates/) |
| A replacement | `trex rewrite PATTERN '${who}'` | [Rewriting](../../rewriting/) |
| Python, PowerShell and Rust | `m["who"]` | [What a match is](../../matching/#a-saved-name-without-a-value) |

## A name inside a named group

The full name of a part inside a named group starts with the name of the group:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '(\W:key "=" \N:value):pair' --text 'x = 1; y = 22'
[0..5] "x = 1"  captures: pair="x = 1", pair.key="x", pair.value="1"
[7..13] "y = 22"  captures: pair="y = 22", pair.key="y", pair.value="22"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "x = 1; y = 22";
let pattern = trex::parse(r#"(\W:key "=" \N:value):pair"#).expect("valid pattern");
let row = trex::Template::parse_report("${pair} ${pair.key} ${pair.value}", &pattern.capture_names()).expect("valid template");
let found = trex::captures(&pattern, text.as_bytes(), &trex::scan(&pattern, text.as_bytes()));
let rows: Vec<String> = found.iter().map(|m| row.render(m, text.as_bytes())).collect();
assert_eq!(rows, ["x = 1 x 1", "y = 22 y 22"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(m["pair"], m["pair.key"], m["pair.value"]) for m in trex.Pattern(r'(\W:key "=" \N:value):pair').scan("x = 1; y = 22")]
[('x = 1', 'x', '1'), ('y = 22', 'y', '22')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> ConvertFrom-TrexText '(\W:key "=" \N:value):pair' -InputObject 'x = 1; y = 22'

pair
----
@{Text=x = 1; key=x; value=1}
@{Text=y = 22; key=y; value=22}
```
{{< /tab >}}
{{< /tabs >}}

## A name inside a repetition

A repetition saves its name several times. A report shows the last text. In a template, a number in square brackets selects
one text, `0` is the first one, and `*` gives all of them with commas:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite '(\W:host ",")+ \W:last' '${host[0]} ... ${last}' --text 'web1, web2, web3, web4'
web1 ... web4
$ trex rewrite '(\W:host ",")+ \W:last' '${host[*]}' --text 'web1, web2, web3, web4'
web1,web2,web3
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let pattern = trex::parse(r#"(\W:host ",")+ \W:last"#).expect("valid pattern");
let template = trex::Template::parse("${host[0]} ... ${last}", &pattern.capture_names()).expect("valid template");
let changed = trex::rewrite(&pattern, &template, "web1, web2, web3, web4".as_bytes());
assert_eq!(String::from_utf8_lossy(&changed), "web1 ... web4");
let pattern = trex::parse(r#"(\W:host ",")+ \W:last"#).expect("valid pattern");
let template = trex::Template::parse("${host[*]}", &pattern.capture_names()).expect("valid template");
let changed = trex::rewrite(&pattern, &template, "web1, web2, web3, web4".as_bytes());
assert_eq!(String::from_utf8_lossy(&changed), "web1,web2,web3");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r'(\W:host ",")+ \W:last').rewrite("${host[0]} ... ${last}", "web1, web2, web3, web4")
'web1 ... web4'
>>> trex.Pattern(r'(\W:host ",")+ \W:last').rewrite("${host[*]}", "web1, web2, web3, web4")
'web1,web2,web3'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Edit-TrexText '(\W:host ",")+ \W:last' '${host[0]} ... ${last}' -InputObject 'web1, web2, web3, web4'
web1 ... web4

PS> Edit-TrexText '(\W:host ",")+ \W:last' '${host[*]}' -InputObject 'web1, web2, web3, web4'
web1,web2,web3
```
{{< /tab >}}
{{< /tabs >}}

`--json` prints all of them as a list, and in Rust `Match::list` returns them.

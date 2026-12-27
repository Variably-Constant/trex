---
title: Templates
linkTitle: Templates
weight: 1
---

A template is the new text for a match. TREX replaces the names in `${...}` with values from the match:

```console
$ cat users.log
login ann@example.com from 192.168.5.9
login ben@example.org from 10.0.3.77
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite '\E:mail "from" \I:ip' '${mail:domain} in ${ip:octet1-2}.x.x' users.log
login example.com in 192.168.x.x
login example.org in 10.0.x.x
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"login ann@example.com from 192.168.5.9\nlogin ben@example.org from 10.0.3.77\n";
let pattern = trex::parse(r#"\E:mail "from" \I:ip"#).expect("valid pattern");
let template = trex::Template::parse("${mail:domain} in ${ip:octet1-2}.x.x", &pattern.capture_names()).expect("valid template");
assert_eq!(trex::rewrite(&pattern, &template, text), b"login example.com in 192.168.x.x\nlogin example.org in 10.0.x.x\n");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> users = open("users.log").read()
>>> print(trex.Pattern(r'\E:mail "from" \I:ip').rewrite("${mail:domain} in ${ip:octet1-2}.x.x", users), end="")
login example.com in 192.168.x.x
login example.org in 10.0.x.x
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Edit-TrexText '\E:mail "from" \I:ip' '${mail:domain} in ${ip:octet1-2}.x.x' -Path ./users.log
login example.com in 192.168.x.x
login example.org in 10.0.x.x
```
{{< /tab >}}
{{< /tabs >}}

## Forms

| Form | New text |
|---|---|
| `${0}` | The whole match. |
| `${name}` | The value that the pattern saves as `name`. |
| `${1}`, `${2}` | The first and the second saved value. |
| `${name:domain}` | A [part](#parts-of-a-value) of the value. |
| `${name:first3\|upper}` | Several changes, from left to right. |
| `${name[0]}` | The first value, if the name is in a repetition. |
| `${name[*]}` | All values of a repetition, with commas. |
| `${0:longest}` | The match with its longest possible end. |
| `$$` | A dollar sign. |
| `\n`, `\t`, `\\` | A line break, a tab and a backslash. |

- A name that the pattern does not save is an error, and TREX changes nothing.
- The name of a part that did not match gives an empty text. An example is `b` in `(\W:a | \N:b)` for a word.
- For a name in a repetition, `${name}` gives the last value.

## Parts of a value

| Pattern | Parts | Example |
|---|---|---|
| `\E` | `user`, `domain` | `domain` of `ann@example.com` is `example.com`. |
| `\I`, IPv4 | `octet1` to `octet4`, `octet1-2` | `octet1-2` of `192.168.5.9` is `192.168`. |
| `\I`, IPv6 | `group1` to `group8`, `group1-2` | `group1-2` of `2001:db8::1` is `2001:db8`. |
| `\U` | `scheme`, `host`, `port`, `path`, `query` | `path` of `https://x.org/a/b?q=1` is `/a/b`. |
| `\V` | `major`, `minor`, `patch` | `minor` of `1.42.7` is `42`. |
| `\T` | `year`, `month`, `day`, `hour`, `minute`, `second` | `hour` of `2026-03-02T09:14:07Z` is `09`. |
| `\L` | `dir`, `name`, `ext` | `name` of `/var/log/app.log` is `app.log`. |
| `\{qty}`, `\Z`, `\R`, `\%`, `\$` | `value`, `unit` | `unit` of `250ms` is `ms`, and `value` of `$5` is `5`. |

These work with every value:

| Form | Result | Example |
|---|---|---|
| `first3`, `last3` | The first or the last three characters. | `last4` of `4111 1111 1111 1111` is `1111`. |
| `trim` | The value without spaces at its start and end. | |
| `upper`, `lower` | Capital letters or small letters. | `upper` of `error` is `ERROR`. |

Use only the parts that the table lists for a pattern. For another part, such as `host` for an email address, TREX prints no
error. The result is then empty or the whole value.

The same parts work in [report templates](../../matching/report-templates/), in the keys of
[counts](../../cli/count-top-uniq/), and in the values that a [redaction](../../redaction/) keeps.

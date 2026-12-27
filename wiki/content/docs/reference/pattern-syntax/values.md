---
title: Conditions on a value
linkTitle: Conditions on a value
weight: 5
---

A condition in braces after the name of a kind compares the value of the token. `\N{>500}` matches `1200` and does not
match `42`. TREX compares a size as a number of bytes, an address as an address, and a version as a version.

```console
$ cat requests.log
10.20.30.40 GET /api/orders 200 512B client=2.5.1
8.8.8.8 GET /api/orders 503 20KB client=1.4.2
10.0.255.1 POST /api/orders 500 3MB client=3.0.0
192.168.1.9 GET /health 200 90B client=2.9.3
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\N{>=500}' requests.log
8.8.8.8 GET /api/orders 503 20KB client=1.4.2
10.0.255.1 POST /api/orders 500 3MB client=3.0.0
$ trex '\I{in:10.0.0.0/8}' requests.log
10.20.30.40 GET /api/orders 200 512B client=2.5.1
10.0.255.1 POST /api/orders 500 3MB client=3.0.0
$ trex '\Z{>10KB}' requests.log
8.8.8.8 GET /api/orders 503 20KB client=1.4.2
10.0.255.1 POST /api/orders 500 3MB client=3.0.0
$ trex '\V{>=2.0,<3}' requests.log
10.20.30.40 GET /api/orders 200 512B client=2.5.1
192.168.1.9 GET /health 200 90B client=2.9.3
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "10.20.30.40 GET /api/orders 200 512B client=2.5.1
8.8.8.8 GET /api/orders 503 20KB client=1.4.2
10.0.255.1 POST /api/orders 500 3MB client=3.0.0
192.168.1.9 GET /health 200 90B client=2.9.3
";
let lines = |pattern: &str| -> Vec<usize> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    (1..).zip(log.lines()).filter(|(_, line)| trex::is_match(&pattern, line.as_bytes())).map(|(n, _)| n).collect()
};
assert_eq!(lines(r"\N{>=500}"), [2, 3]);
assert_eq!(lines(r"\I{in:10.0.0.0/8}"), [1, 3]);
assert_eq!(lines(r"\Z{>10KB}"), [2, 3]);
assert_eq!(lines(r"\V{>=2.0,<3}"), [1, 4]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for line in trex.Pattern(r"\N{>=500}").grep(path="requests.log"):
...     print(line.text)
8.8.8.8 GET /api/orders 503 20KB client=1.4.2
10.0.255.1 POST /api/orders 500 3MB client=3.0.0
>>> for line in trex.Pattern(r"\I{in:10.0.0.0/8}").grep(path="requests.log"):
...     print(line.text)
10.20.30.40 GET /api/orders 200 512B client=2.5.1
10.0.255.1 POST /api/orders 500 3MB client=3.0.0
>>> for line in trex.Pattern(r"\Z{>10KB}").grep(path="requests.log"):
...     print(line.text)
8.8.8.8 GET /api/orders 503 20KB client=1.4.2
10.0.255.1 POST /api/orders 500 3MB client=3.0.0
>>> for line in trex.Pattern(r"\V{>=2.0,<3}").grep(path="requests.log"):
...     print(line.text)
10.20.30.40 GET /api/orders 200 512B client=2.5.1
192.168.1.9 GET /health 200 90B client=2.9.3
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./requests.log | Where-Object { Test-TrexMatch '\N{>=500}' $_ }
8.8.8.8 GET /api/orders 503 20KB client=1.4.2
10.0.255.1 POST /api/orders 500 3MB client=3.0.0

PS> Get-Content -Path ./requests.log | Where-Object { Test-TrexMatch '\I{in:10.0.0.0/8}' $_ }
10.20.30.40 GET /api/orders 200 512B client=2.5.1
10.0.255.1 POST /api/orders 500 3MB client=3.0.0

PS> Get-Content -Path ./requests.log | Where-Object { Test-TrexMatch '\Z{>10KB}' $_ }
8.8.8.8 GET /api/orders 503 20KB client=1.4.2
10.0.255.1 POST /api/orders 500 3MB client=3.0.0

PS> Get-Content -Path ./requests.log | Where-Object { Test-TrexMatch '\V{>=2.0,<3}' $_ }
10.20.30.40 GET /api/orders 200 512B client=2.5.1
192.168.1.9 GET /health 200 90B client=2.9.3
```
{{< /tab >}}
{{< /tabs >}}

## Signs

| Condition | Matches |
|---|---|
| `\N{=200}`, `\N{!=200}` | The number 200, or every other number. |
| `\N{>500}`, `\N{>=500}`, `\N{<500}`, `\N{<=500}` | Larger or smaller numbers. |
| `\N{500..599}` | 500, 599, and the numbers between them. |
| `\N{>=500,<600}` | Numbers for which both conditions are true. |
| `\L{name:app.*}` | A text. `*` is any text, and `?` is one character. |
| `\I{in:10.0.0.0/8}` | A member of a group, for example of a network. |
| `\I{in:@networks.txt}` | A member of a [list in a file](#lists-in-a-file). |

Spaces around a comma have no meaning. The value after the sign is a fixed value. To compare two values of the same text,
see [Saved names](../saved-names/) and [Times](../time/).

## Kinds with one value

| Kind | Examples | What TREX compares |
|---|---|---|
| Number | `\N{>500}`, `\N{>=1.5,<2}` | The number. `0x3e8` in the text is 1000. |
| Size | `\Z{>1GiB}` | The number of bytes. `KB` is 1000 bytes, and `KiB` is 1024. |
| Duration | `\R{>500ms}`, `\R{>2m30s}` | The length of time. |
| Quantity | `\{qty}{>5kg}` | The value in any unit of the same family. See [Quantities](../quantities/). |
| Money | `\${>1000}` | The amount. |
| Percentage | `\%{>50}` | The number before the sign. |
| Time | `\T{>2026-09-01}`, `\T{age<24h}` | The moment. See [Times](../time/). |
| Version | `\V{>=2.0,<3}` | The order of releases. `2.0.0-rc1` comes before `2.0.0`. |
| IP address | `\I{>=10.0.0.5}` | The address as a number. |

An address, a network and a version also have conditions of their own:

| Condition | Matches |
|---|---|
| `\I{in:10.0.0.0/8}` | An address in this network. |
| `\I{10.0.0.1..10.0.0.9}` | An address between two addresses, or one of the two. |
| `\I{v4}`, `\I{v6}` | An address of IPv4, or of IPv6. |
| `\C{contains:10.1.2.3}` | A network that contains this address. |
| `\C{in:10.0.0.0/8}` | A network inside this network. |
| `\C{prefix>=24}` | A network with a prefix of 24 bits or more. |
| `\V{major=2}`, `\V{major=1,minor>=4}` | A part of the version: `major`, `minor` or `patch`. |
| `\V{pre:rc*}` | A version before a release, such as `2.0.0-rc1`. |

Some servers write an IPv4 address in IPv6 form, such as `::ffff:10.0.0.7`. TREX compares it as `10.0.0.7`, so
`\I{in:10.0.0.0/8}` matches it. Only `{v4}` and `{v6}` compare the form in which the address is written.

## Kinds with named parts

Some kinds have several parts, and a condition always names one:

| Kind | Parts | Example |
|---|---|---|
| Web address | `scheme`, `host`, `port`, `path`, `query` | `\U{host:*.internal,port=443}` |
| Email address | `user`, `domain` | `\E{domain:example.com}` |
| File path | `dir`, `name`, `ext` | `\L{ext:log}` |
| Word, quoted text | `len`, the number of characters | `\W{len>8}` |
| Card number | `issuer`, `last4`, `len` | `\{card}{issuer:visa}` |
| Phone number | `cc`, the country code | `\{phone}{cc=44}` |
| UUID | `version` | `\{uuid}{version=4}` |
| Network card address | `oui`, the first three numbers | `\{mac}{oui:00:1a:2b}` |
| Hash | `algo`: `md5`, `sha1` or `sha256` | `\D{algo:sha256}` |
| Coordinates | `lat`, `long` | `\{geo}{lat>0,long<0}` |

Details of some parts:

| Part | Detail |
|---|---|
| `port` | An address without a port has the standard port of its scheme, such as 443 for `https`. |
| `len` of a quoted text | The quotes count too, so the length of `"ok"` is 4. |
| `issuer` | One of `visa`, `mastercard`, `amex`, `discover`, `jcb`, `diners`, `mir`, `unionpay` and `maestro`. |
| `host`, `domain`, `scheme`, `issuer`, `algo` | TREX ignores upper and lower case. |
| `path`, `query`, `user`, `dir`, `name`, `ext` | Upper and lower case are different. With `-i` or `(?orbit:case ...)` around the pattern, TREX ignores them. |

`\{base64}` and `\{jwt}` have conditions on their contents. See [Encoded text](../encoded-text/).

## Lists in a file

`in:@FILE` finds the values that are in a list, and `!=@FILE` the values that are not in it:

```console
$ cat networks.txt
# Our networks
10.0.0.0/8
192.168.1.0/24
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\I{in:@networks.txt}' requests.log
10.20.30.40 GET /api/orders 200 512B client=2.5.1
10.0.255.1 POST /api/orders 500 3MB client=3.0.0
192.168.1.9 GET /health 200 90B client=2.9.3
$ trex '\I{!=@networks.txt}' requests.log
8.8.8.8 GET /api/orders 503 20KB client=1.4.2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
let log = "10.20.30.40 GET /api/orders 200 512B client=2.5.1
8.8.8.8 GET /api/orders 503 20KB client=1.4.2
10.0.255.1 POST /api/orders 500 3MB client=3.0.0
192.168.1.9 GET /health 200 90B client=2.9.3
";
let folder = std::env::temp_dir().join(format!("trex-lists-{}", std::process::id()));
std::fs::create_dir_all(&folder).expect("the folder is made");
std::fs::write(folder.join("networks.txt"), "# Our networks\n10.0.0.0/8\n192.168.1.0/24\n").expect("the file is written");
std::env::set_current_dir(&folder).expect("the folder opens");

let lines = |pattern: &str| -> Vec<usize> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    (1..).zip(log.lines()).filter(|(_, line)| trex::is_match(&pattern, line.as_bytes())).map(|(n, _)| n).collect()
};
assert_eq!(lines(r"\I{in:@networks.txt}"), [1, 3, 4]);
assert_eq!(lines(r"\I{!=@networks.txt}"), [2]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r"\I{in:@networks.txt}").grep(path="requests.log"):
...     print(line.text)
10.20.30.40 GET /api/orders 200 512B client=2.5.1
10.0.255.1 POST /api/orders 500 3MB client=3.0.0
192.168.1.9 GET /health 200 90B client=2.9.3
>>> for line in trex.Pattern(r"\I{!=@networks.txt}").grep(path="requests.log"):
...     print(line.text)
8.8.8.8 GET /api/orders 503 20KB client=1.4.2
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./requests.log | Where-Object { Test-TrexMatch '\I{in:@networks.txt}' $_ }
10.20.30.40 GET /api/orders 200 512B client=2.5.1
10.0.255.1 POST /api/orders 500 3MB client=3.0.0
192.168.1.9 GET /health 200 90B client=2.9.3

PS> Get-Content -Path ./requests.log | Where-Object { Test-TrexMatch '\I{!=@networks.txt}' $_ }
8.8.8.8 GET /api/orders 503 20KB client=1.4.2
```
{{< /tab >}}
{{< /tabs >}}

| Condition | Lines of the file |
|---|---|
| `\I{in:@networks.txt}` | Addresses and networks. |
| `\C{in:@networks.txt}` | Networks. |
| `\N{in:@ports.txt}`, `\V{in:@versions.txt}` | Numbers, or versions. |
| `\W{in:@words.txt}` | Words. |
| `\W{in:case:@words.txt}` | Words. TREX ignores upper and lower case. |
| `\E{domain:@domains.txt}`, `\U{host:@hosts.txt}` | The texts of one part. |

The file has one value on each line. TREX skips empty lines and lines that start with `#`. The path is relative to the
current folder. In a [pattern file](../../pattern-files/), it is relative to the folder of that file.

## Common errors

| Pattern | Problem | Correct pattern |
|---|---|---|
| `\N{>1,000}` | A comma separates two conditions. | `\N{>1000}` |
| `\N{>500}{<900}` | Two conditions need one pair of braces. | `\N{>500,<900}` |
| `\R{>5}` | A duration needs a unit. | `\R{>5s}` |
| `\U{>1024}` | A web address has several parts. | `\U{port>1024}` |

TREX prints an error for each of these patterns, with the position of the problem.

---
title: Encoded text
linkTitle: Encoded text
weight: 15
---

`\{base64}` matches a value in base64, and `\{jwt}` a JSON Web Token, which many websites use for logins. A condition on one
of them compares the decoded content:

```console
$ cat secrets.yaml
db-host: ZGItMDEuc2hvcC5leGFtcGxlLmNvbQ==
tls-key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ==
session-key: PsP+GSJ03/rr+sUVuZpnc862Hgh0NAXf9FYfAMOkV8A=
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\{base64}{text:*PRIVATE KEY*}' secrets.yaml
tls-key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ==
$ trex '\{base64}{bits>4.5}' secrets.yaml
session-key: PsP+GSJ03/rr+sUVuZpnc862Hgh0NAXf9FYfAMOkV8A=
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "db-host: ZGItMDEuc2hvcC5leGFtcGxlLmNvbQ==
tls-key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ==
session-key: PsP+GSJ03/rr+sUVuZpnc862Hgh0NAXf9FYfAMOkV8A=
";
let lines = |pattern: &str| -> Vec<usize> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    (1..).zip(text.lines()).filter(|(_, line)| trex::is_match(&pattern, line.as_bytes())).map(|(n, _)| n).collect()
};
assert_eq!(lines(r"\{base64}{text:*PRIVATE KEY*}"), [2]);
assert_eq!(lines(r"\{base64}{bits>4.5}"), [3]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for line in trex.Pattern(r"\{base64}{text:*PRIVATE KEY*}").grep(path="secrets.yaml"):
...     print(line.text)
tls-key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ==
>>> for line in trex.Pattern(r"\{base64}{bits>4.5}").grep(path="secrets.yaml"):
...     print(line.text)
session-key: PsP+GSJ03/rr+sUVuZpnc862Hgh0NAXf9FYfAMOkV8A=
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./secrets.yaml | Where-Object { Test-TrexMatch '\{base64}{text:*PRIVATE KEY*}' $_ }
tls-key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ==

PS> Get-Content -Path ./secrets.yaml | Where-Object { Test-TrexMatch '\{base64}{bits>4.5}' $_ }
session-key: PsP+GSJ03/rr+sUVuZpnc862Hgh0NAXf9FYfAMOkV8A=
```
{{< /tab >}}
{{< /tabs >}}

The first search finds a text in the decoded value. The second one finds random data, such as a key. The guide
[Read inside encoded text](../../../how-to/pull-out-data/read-inside-encoded-text/) has more examples.

## Conditions on base64

| Condition | The decoded value |
|---|---|
| `{text:*key*}` | Is like this text. `*` is any text. Upper and lower case are different, and `-i` ignores them. |
| `{bits>4.5}` | Has more than 4.5 bits of entropy in each byte, so it looks random. The scale is 0 to 8. |
| `{texture:code}` | Is like program code. The other names are `prose`, `math` and `data`. |
| `{period=16}` | Repeats a pattern every 16 bytes. |
| `{match:address}` | Contains a match of the pattern `address`, which `--let` or a pattern file declares. |

A short value has a low entropy even if it is random. 32 random bytes have about 4.9 bits, and 1000 random bytes have about
7.8 bits.

## Conditions on a JSON Web Token

| Condition | The token |
|---|---|
| `{role:admin}`, `{iss:*.internal}` | Has a claim with this name and value. |
| `{ver=2}`, `{ver>1}` | Has a claim with a number. |
| `{exp<now}`, `{iat>=2026-03-01}` | Has a claim with a time. `exp`, `nbf` and `iat` are times. |
| `{alg:none}`, `{kid:k-*}` | Has this value in its header. |
| `{role:admin,exp<now}` | Has the role and is expired. |
| `{text:*admin*}` | Has this text anywhere in its claims. |
| `{header:*none*}` | Has this text anywhere in its header. |

| Detail | Example |
|---|---|
| Names that belong to the header | `alg`, `typ`, `kid`, `cty`, `crit`, `enc`, `zip`, `jku` and `x5u`. Other names are claims. |
| A claim with one of these names | `{payload.typ:access}` |
| A name in the header, written in full | `{header.alg:none}` |

TREX does not check the signature of a token, because this needs a key. A match shows only what the token contains.

---
title: Read inside encoded text
linkTitle: Read inside encoded text
weight: 5
aliases:
  - /docs/how-to/match-inside-encoded-content/
---

Settings files and login tokens often store text in base64, and a normal search does not find the words in
it. This guide searches the decoded text, first in a settings file and then in login tokens.

## The file

This file has the settings of a web shop. Each value under `data` is written in base64, a code that uses
only letters, digits, `+` and `/`:

```console
$ cat secrets.yaml
kind: Secret
metadata:
  name: shop
data:
  db-host: ZGItMDEuc2hvcC5leGFtcGxlLmNvbQ==
  api-url: aHR0cHM6Ly9hcGkuc2hvcC5leGFtcGxlLmNvbS92Mg==
  greeting: SGVsbG8gYW5kIHdlbGNvbWUgdG8gdGhlIHNob3A=
  tls-key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ==
  session-key: PsP+GSJ03/rr+sUVuZpnc862Hgh0NAXf9FYfAMOkV8A=
  password: cGFzc3dvcmQ=
```

Before you share the file, check that it has no private key in it.

## A search for the words finds nothing

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex 'PRIVATE KEY' secrets.yaml
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let settings = "kind: Secret
metadata:
  name: shop
data:
  db-host: ZGItMDEuc2hvcC5leGFtcGxlLmNvbQ==
  api-url: aHR0cHM6Ly9hcGkuc2hvcC5leGFtcGxlLmNvbS92Mg==
  greeting: SGVsbG8gYW5kIHdlbGNvbWUgdG8gdGhlIHNob3A=
  tls-key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ==
  session-key: PsP+GSJ03/rr+sUVuZpnc862Hgh0NAXf9FYfAMOkV8A=
  password: cGFzc3dvcmQ=
";
let words = trex::parse_bytes("PRIVATE KEY").expect("valid pattern");
assert!(!trex::is_match(&words, settings.as_bytes()));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> settings = open("secrets.yaml").read()
>>> trex.Pattern("PRIVATE KEY", bytes=True).scan(settings)
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch 'PRIVATE KEY' -Path ./secrets.yaml -Bytes
```
{{< /tab >}}
{{< /tabs >}}

The file has these words only in their encoded form.

## Search the decoded text

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\{base64}{text:*PRIVATE KEY*}' secrets.yaml
  tls-key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ==
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let settings = "kind: Secret
metadata:
  name: shop
data:
  db-host: ZGItMDEuc2hvcC5leGFtcGxlLmNvbQ==
  api-url: aHR0cHM6Ly9hcGkuc2hvcC5leGFtcGxlLmNvbS92Mg==
  greeting: SGVsbG8gYW5kIHdlbGNvbWUgdG8gdGhlIHNob3A=
  tls-key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ==
  session-key: PsP+GSJ03/rr+sUVuZpnc862Hgh0NAXf9FYfAMOkV8A=
  password: cGFzc3dvcmQ=
";
let key = trex::parse(r"\{base64}{text:*PRIVATE KEY*}").expect("valid pattern");
let lines: Vec<&str> = settings.lines().filter(|line| !trex::scan(&key, line.as_bytes()).is_empty()).collect();
assert_eq!(lines, ["  tls-key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ=="]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r"\{base64}{text:*PRIVATE KEY*}").grep(path="secrets.yaml"):
...     print(line.number, line.text)
8   tls-key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ==
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./secrets.yaml | Where-Object { Test-TrexMatch '\{base64}{text:*PRIVATE KEY*}' $_ }
  tls-key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ==
```
{{< /tab >}}
{{< /tabs >}}

## How the pattern works

| Part | What it does here |
|---|---|
| `\{base64}` | Finds each base64 value. |
| `{text:...}` | Decodes the value and compares its text. |
| `*PRIVATE KEY*` | Matches a text with these words in it. Each `*` is any text. |

TREX finds five base64 values in this file and decodes each of them. Four of them are text:

| Setting | Decoded text |
|---|---|
| `db-host` | `db-01.shop.example.com` |
| `api-url` | `https://api.shop.example.com/v2` |
| `greeting` | `Hello and welcome to the shop` |
| `tls-key` | `-----BEGIN RSA PRIVATE KEY-----` |

Only the text of `tls-key` has the words, so TREX prints that line. The fifth value, `session-key`, is 32
random bytes. The last value, `password`, is too short for TREX to read it as base64.
[Common mistakes](#a-short-value-is-not-found) shows how to find such values.

### Print the decoded text of a value

The list of the tokens of a value has its decoded text. A token is one unit of text, such as a word, a number
or a web address:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --text 'aHR0cHM6Ly9hcGkuc2hvcC5leGFtcGxlLmNvbS92Mg=='
[0..31] url "https://api.shop.example.com/v2" (input 0..42)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let value = b"aHR0cHM6Ly9hcGkuc2hvcC5leGFtcGxlLmNvbS92Mg==";
let lens = trex::lens::parse("detect").expect("a lens");
let reading = trex::lens::read(value, &lens).expect("a reading");
assert_eq!(reading.bytes, b"https://api.shop.example.com/v2");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(t.kind, t.text) for t in trex.tokens("aHR0cHM6Ly9hcGkuc2hvcC5leGFtcGxlLmNvbS92Mg==")]
[('url', 'https://api.shop.example.com/v2')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexToken 'aHR0cHM6Ly9hcGkuc2hvcC5leGFtcGxlLmNvbS92Mg==' | Select-Object Kind, Text

Kind Text
---- ----
url  https://api.shop.example.com/v2
```
{{< /tab >}}
{{< /tabs >}}

On the command line, `[0..31]` is the position in the decoded text, and `input 0..42` is the position in the encoded
value.

## Choose the condition

| Condition | The decoded value |
|---|---|
| `{text:*example.com*}` | Has `example.com` in it. |
| `{text:https:*}` | Starts with `https:`. |
| `{bits>4.5}` | Is random, such as a key. |
| `{match:address}` | Has a match of the pattern with the name `address`. |

### Find random keys

`bits` is the entropy of the decoded bytes. It is low when a value repeats the same characters, and high
when almost every byte is different. This is the entropy of each value in the file:

| Setting | Length | Entropy |
|---|---|---|
| `tls-key` | 31 bytes | 3.38 bits |
| `greeting` | 29 bytes | 3.60 bits |
| `db-host` | 22 bytes | 3.88 bits |
| `api-url` | 31 bytes | 3.94 bits |
| `session-key` | 32 bytes | 4.75 bits |

The four texts are below 4 bits, and the random key is above 4.5:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\{base64}{bits>4.5}' secrets.yaml
  session-key: PsP+GSJ03/rr+sUVuZpnc862Hgh0NAXf9FYfAMOkV8A=
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let settings = "kind: Secret
metadata:
  name: shop
data:
  db-host: ZGItMDEuc2hvcC5leGFtcGxlLmNvbQ==
  api-url: aHR0cHM6Ly9hcGkuc2hvcC5leGFtcGxlLmNvbS92Mg==
  greeting: SGVsbG8gYW5kIHdlbGNvbWUgdG8gdGhlIHNob3A=
  tls-key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ==
  session-key: PsP+GSJ03/rr+sUVuZpnc862Hgh0NAXf9FYfAMOkV8A=
  password: cGFzc3dvcmQ=
";
let random = trex::parse(r"\{base64}{bits>4.5}").expect("valid pattern");
let found: Vec<&str> = trex::scan(&random, settings.as_bytes()).iter().map(|s| &settings[s.range()]).collect();
assert_eq!(found, ["PsP+GSJ03/rr+sUVuZpnc862Hgh0NAXf9FYfAMOkV8A="]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for line in trex.Pattern(r"\{base64}{bits>4.5}").grep(path="secrets.yaml"):
...     print(line.number, line.text)
9   session-key: PsP+GSJ03/rr+sUVuZpnc862Hgh0NAXf9FYfAMOkV8A=
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\{base64}{bits>4.5}' -Path ./secrets.yaml | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         9 PsP+GSJ03/rr+sUVuZpnc862Hgh0NAXf9FYfAMOkV8A=
```
{{< /tab >}}
{{< /tabs >}}

A short value has few different bytes, so its entropy cannot be high. Choose the limit for the length of
the keys that you look for:

| Length of the key | Highest entropy | Start with |
|---|---|---|
| 16 bytes | 4 bits | `{bits>3.7}` |
| 32 bytes | 5 bits | `{bits>4.5}` |
| 64 bytes or more | 6 bits or more | `{bits>5}` |

With `{bits>3.7}`, some normal text matches too.

### Use a pattern of your own

`{match:address}` compares the decoded text with a TREX pattern. That pattern needs a name, and `\U` is a web address:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{base64}{match:address}' secrets.yaml --let 'address = \U' -H
secrets.yaml:6:12: "aHR0cHM6Ly9hcGkuc2hvcC5leGFtcGxlLmNvbS92Mg=="
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let settings = "kind: Secret
metadata:
  name: shop
data:
  db-host: ZGItMDEuc2hvcC5leGFtcGxlLmNvbQ==
  api-url: aHR0cHM6Ly9hcGkuc2hvcC5leGFtcGxlLmNvbS92Mg==
  greeting: SGVsbG8gYW5kIHdlbGNvbWUgdG8gdGhlIHNob3A=
  tls-key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ==
  session-key: PsP+GSJ03/rr+sUVuZpnc862Hgh0NAXf9FYfAMOkV8A=
  password: cGFzc3dvcmQ=
";
let mut names = trex::ShapeSet::new();
names.declare_text(r"let address = \U").expect("valid declarations");
let encoded = trex::parser::parse_with_shapes(r"\{base64}{match:address}", &names).expect("valid pattern");
let found: Vec<&str> = trex::scan_with_shapes(&encoded, settings.as_bytes(), &names).iter().map(|s| &settings[s.range()]).collect();
assert_eq!(found, ["aHR0cHM6Ly9hcGkuc2hvcC5leGFtcGxlLmNvbS92Mg=="]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> names = trex.Library()
>>> names.let("address", r"\U")
>>> [m.text for m in trex.Pattern(r"\{base64}{match:address}", lib=names).scan(settings)]
['aHR0cHM6Ly9hcGkuc2hvcC5leGFtcGxlLmNvbS92Mg==']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Register-TrexAtom address -Pattern '\U'
PS> Select-TrexMatch '\{base64}{match:address}' -Path ./secrets.yaml -Raw
aHR0cHM6Ly9hcGkuc2hvcC5leGFtcGxlLmNvbS92Mg==
```
{{< /tab >}}
{{< /tabs >}}

`--let` is an option of `trex scan`, so this search does not use the default command.

## A second example: login tokens

A website gives a login token to each user who signs in. The most common kind is a JSON Web Token (JWT). It
has three parts with dots between them:

| Part | What is in it |
|---|---|
| Header | The method that signs the token. |
| Claims | The name of the user, their rights, and the time when the token expires. |
| Signature | The proof that the website made the token. |

The header and the claims are base64, so a search for `admin` in a list of tokens finds nothing:

```console
$ cat logins.txt
ann eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJhbm4iLCJyb2xlIjoidXNlciIsImV4cCI6MTc3MjUzNTYwMH0.j9w9kLA72PzxBxhOnCOVzVWT6M4nOYypuc28Tb7EOKg
ben eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJiZW4iLCJyb2xlIjoiYWRtaW4iLCJleHAiOjE3NzI0NDkyMDB9.1MHKrmXn4V3mRjCsQfZqKnZLOrejPY505LS0O_kjxIU
kim eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJraW0iLCJyb2xlIjoidXNlciIsImV4cCI6MTc3MjM2MjgwMH0.Wq0avxBHsms64C8a-w64fV3R1nMc-6RP3q6ap1QrBwk
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex admin logins.txt
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let logins = "ann eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJhbm4iLCJyb2xlIjoidXNlciIsImV4cCI6MTc3MjUzNTYwMH0.j9w9kLA72PzxBxhOnCOVzVWT6M4nOYypuc28Tb7EOKg
ben eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJiZW4iLCJyb2xlIjoiYWRtaW4iLCJleHAiOjE3NzI0NDkyMDB9.1MHKrmXn4V3mRjCsQfZqKnZLOrejPY505LS0O_kjxIU
kim eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJraW0iLCJyb2xlIjoidXNlciIsImV4cCI6MTc3MjM2MjgwMH0.Wq0avxBHsms64C8a-w64fV3R1nMc-6RP3q6ap1QrBwk
";
let word = trex::parse(r#""admin""#).expect("valid pattern");
assert!(!trex::is_match(&word, logins.as_bytes()));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> logins = open("logins.txt").read()
>>> trex.Pattern('"admin"').scan(logins)
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"admin"' -Path ./logins.txt
```
{{< /tab >}}
{{< /tabs >}}

`\{jwt}` finds a login token, and its conditions use the names of the claims. This search finds the users
with the role `admin`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W:user \{jwt}{role:admin}' logins.txt --format '${line}: ${user}'
2: ben
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let logins = b"ann eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJhbm4iLCJyb2xlIjoidXNlciIsImV4cCI6MTc3MjUzNTYwMH0.j9w9kLA72PzxBxhOnCOVzVWT6M4nOYypuc28Tb7EOKg
ben eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJiZW4iLCJyb2xlIjoiYWRtaW4iLCJleHAiOjE3NzI0NDkyMDB9.1MHKrmXn4V3mRjCsQfZqKnZLOrejPY505LS0O_kjxIU
kim eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJraW0iLCJyb2xlIjoidXNlciIsImV4cCI6MTc3MjM2MjgwMH0.Wq0avxBHsms64C8a-w64fV3R1nMc-6RP3q6ap1QrBwk
";
let admin = trex::parse(r"\W:user \{jwt}{role:admin}").expect("valid pattern");
let users: Vec<&[u8]> = trex::captures(&admin, logins, &trex::scan(&admin, logins))
    .iter()
    .map(|m| m.group("user", logins).expect("a user"))
    .collect();
assert_eq!(users, [b"ben"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> admin = trex.Pattern(r"\W:user \{jwt}{role:admin}")
>>> [m["user"] for m in admin.scan(logins)]
['ben']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./logins.txt | ConvertFrom-TrexText '\W:user \{jwt}{role:admin}'

user
----
ben
```
{{< /tab >}}
{{< /tabs >}}

`\W:user` saves the word before the token under the name `user`. `--format` prints the line number and this
name in place of the long token.

| Condition | The token |
|---|---|
| `{role:admin}` | Has the claim `role` with the value `admin`. |
| `{sub:ann}` | Is for the user `ann`. |
| `{exp<now}` | Has expired. |
| `{exp<2026-03-03}` | Expires before March 3, 2026. |
| `{alg:HS256}` | Is signed with the method HS256. |
| `{role:admin,exp<now}` | Has the role `admin` and has expired. |

`now` is the time on your computer, and `--now` sets another time. This search lists the tokens that have
expired by nine in the morning on March 3:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W:user \{jwt}{exp<now}' logins.txt --now 2026-03-03T09:00:00Z --format '${line}: ${user}'
2: ben
3: kim
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
let logins = "ann eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJhbm4iLCJyb2xlIjoidXNlciIsImV4cCI6MTc3MjUzNTYwMH0.j9w9kLA72PzxBxhOnCOVzVWT6M4nOYypuc28Tb7EOKg
ben eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJiZW4iLCJyb2xlIjoiYWRtaW4iLCJleHAiOjE3NzI0NDkyMDB9.1MHKrmXn4V3mRjCsQfZqKnZLOrejPY505LS0O_kjxIU
kim eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJraW0iLCJyb2xlIjoidXNlciIsImV4cCI6MTc3MjM2MjgwMH0.Wq0avxBHsms64C8a-w64fV3R1nMc-6RP3q6ap1QrBwk
";
let bytes = logins.as_bytes();
trex::set_now(Some(1_772_528_400));
let expired = trex::parse(r"\W:user \{jwt}{exp<now}").expect("valid pattern");
let found = trex::captures(&expired, bytes, &trex::scan(&expired, bytes));
let users: Vec<&[u8]> = found.iter().filter_map(|m| m.group("user", bytes)).collect();
assert_eq!(users, [b"ben", b"kim"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import datetime
>>> trex.set_now(int(datetime.datetime.fromisoformat("2026-03-03T09:00:00+00:00").timestamp()))
>>> [m["user"] for m in trex.Pattern(r"\W:user \{jwt}{exp<now}").scan(logins)]
['ben', 'kim']
>>> trex.set_now(None)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Set-TrexClock -Now '2026-03-03T09:00:00Z'
PS> Get-Content ./logins.txt | ConvertFrom-TrexText '\W:user \{jwt}{exp<now}'

user
----
ben
kim

PS> Set-TrexClock -SystemClock
```
{{< /tab >}}
{{< /tabs >}}

TREX does not check the signature, because that needs the secret key of the website. A match shows what is
written in the token, not that the token is valid.

### Find login tokens without a signature

A token with the value `none` for `alg` in its header has no signature, so anyone can write one. A server must not accept it.
This line of a log has such a token:

```console
$ cat unsigned.txt
eve eyJhbGciOiJub25lIn0.eyJzdWIiOiJldmUiLCJyb2xlIjoiYWRtaW4iLCJleHAiOjE3NzI1MzU2MDB9.
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W:user \{jwt}{alg:none}' unsigned.txt --format '${line}: ${user}'
1: eve
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let logins = b"eve eyJhbGciOiJub25lIn0.eyJzdWIiOiJldmUiLCJyb2xlIjoiYWRtaW4iLCJleHAiOjE3NzI1MzU2MDB9.
";
let unsigned = trex::parse(r"\W:user \{jwt}{alg:none}").expect("valid pattern");
let found = trex::captures(&unsigned, logins, &trex::scan(&unsigned, logins));
assert_eq!(found[0].group("user", logins), Some(&b"eve"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> unsigned = trex.Pattern(r"\W:user \{jwt}{alg:none}")
>>> [m["user"] for m in unsigned.scan(open("unsigned.txt").read())]
['eve']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./unsigned.txt | ConvertFrom-TrexText '\W:user \{jwt}{alg:none}'

user
----
eve
```
{{< /tab >}}
{{< /tabs >}}

## Common mistakes

### A short value is not found

TREX reads a value as base64 when it has 16 characters or more. The value of `password` has 12. Search for
the name of the setting, and then decode the value:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex password secrets.yaml
  password: cGFzc3dvcmQ=

$ trex tokens --text 'cGFzc3dvcmQ='
[0..8] word "password" (input 0..11)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let lens = trex::lens::parse("detect").expect("a lens");
let reading = trex::lens::read(b"cGFzc3dvcmQ=", &lens).expect("a reading");
assert_eq!(reading.bytes, b"password");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [line.text for line in trex.Pattern('"password"').grep(settings)]
['  password: cGFzc3dvcmQ=']
>>> [t.text for t in trex.tokens("cGFzc3dvcmQ=")]
['password']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./secrets.yaml | Where-Object { Test-TrexMatch '"password"' $_ }
  password: cGFzc3dvcmQ=

PS> (Get-TrexToken 'cGFzc3dvcmQ=').Text
password
```
{{< /tab >}}
{{< /tabs >}}

### The words have other capital letters

`{text:*private key*}` does not find `PRIVATE KEY`. Add `-i` to the command, and TREX ignores capital letters
in the condition too. Inside a pattern, `(?orbit:case ...)` does the same.

### A word in an email is not found

An email stores an encoded text in lines of 76 characters, and TREX decodes each line separately. A word
that starts on one line and ends on the next is not found. Search for other words of the same text too.

## Next steps

- [Filter by value](../filter-by-value/) shows conditions for numbers, sizes and times.
- [Mask private data](../../work-with-logs/mask-private-data/) replaces keys and tokens before you share a file.
- [Encoded text](../../../reference/pattern-syntax/encoded-text/) in the reference lists every condition for encoded values.

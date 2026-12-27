---
title: Tokens
linkTitle: Tokens
weight: 1
---

A token is one unit of text, such as a word, a number, an address or a date. TREX divides a text into tokens first, and a
pattern describes the tokens. `trex tokens` shows the tokens of a text:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --text 'GET /index.html 200 from 10.0.0.5 in 12ms'
[0..3] word "GET"
[4..15] path "/index.html"
[16..19] number "200"
[20..24] word "from"
[25..33] ip "10.0.0.5"
[34..36] word "in"
[37..41] duration "12ms"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "GET /index.html 200 from 10.0.0.5 in 12ms";
let tokens: Vec<(&str, &str)> = trex::lexer::lex(text.as_bytes())
    .iter()
    .filter(|t| t.is_significant())
    .map(|t| (t.kind.name(), &text[t.start as usize..t.end as usize]))
    .collect();
assert_eq!(tokens, [
    ("word", "GET"),
    ("path", "/index.html"),
    ("number", "200"),
    ("word", "from"),
    ("ip", "10.0.0.5"),
    ("word", "in"),
    ("duration", "12ms"),
]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [(t.kind, t.text) for t in trex.tokens("GET /index.html 200 from 10.0.0.5 in 12ms")]
[('word', 'GET'), ('path', '/index.html'), ('number', '200'), ('word', 'from'), ('ip', '10.0.0.5'), ('word', 'in'), ('duration', '12ms')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexToken 'GET /index.html 200 from 10.0.0.5 in 12ms' | Select-Object Kind, Text

Kind     Text
----     ----
word     GET
path     /index.html
number   200
word     from
ip       10.0.0.5
word     in
duration 12ms
```
{{< /tab >}}
{{< /tabs >}}

Each name in the tables below matches exactly one token of its kind. Some kinds have a short name and a long name, and
both mean the same: `\I` is `\{ip}`.

## Text

| Short | Long | Matches | Example |
|---|---|---|---|
| `\W` | `\{word}` | A word, or a name in code. | `timeout`, `user_id` |
| `\Q` | `\{quoted}` | A text in quotes. | `"disk full"` |
| `\P` | `\{punct}` | A punctuation mark. | `,` |
| `\S` | `\{whitespace}` | The spaces between two tokens. | |
| `.` | | Any token. | |
| `"text"` | | Exactly this token. | `"ERROR"` |
| `ERROR` | | The same as `"ERROR"`. A word of letters, digits and underscores needs no quotes. | `user_id` |
| `"text"~1` | | This token, or one with a single different character. | `"address"~1` matches `adress` |

## Numbers and values with a unit

| Short | Long | Matches | Example |
|---|---|---|---|
| `\N` | `\{number}` | A number. | `42`, `12.5`, `0x3e8`, `1_000` |
| `\%` | `\{percent}` | A percentage. | `85%` |
| `\$` | `\{money}` | An amount of money. | `$1,234.56` |
| `\Z` | `\{bytesize}` | A size in bytes. | `10MB`, `1.5GiB` |
| `\R` | `\{duration}` | A duration. | `1500ms`, `3h20m` |
| `\T` | `\{timestamp}` | A date, a time, or both. | `2026-03-02T08:00:01Z` |
| | `\{quantity}` | A number with another unit. | `5kg`, `-40°C`, `3.2 GHz` |
| | `\{qty}` | Every value with a unit. See [quantities](../quantities/). | `5kg`, `10MB`, `1500ms` |

## Addresses

| Short | Long | Matches | Example |
|---|---|---|---|
| `\I` | `\{ip}` | An IPv4 or IPv6 address. | `10.0.0.5`, `2001:db8::1` |
| `\C` | `\{cidr}` | A network. | `10.0.0.0/8` |
| | `\{mac}` | The address of a network card. | `00:1a:2b:3c:4d:5e` |
| `\U` | `\{url}` | A web address. | `https://example.com/x` |
| `\E` | `\{email}` | An email address. | `anna@example.com` |
| `\L` | `\{path}` | The path of a file. | `/var/log/app.log` |
| | `\{phone}`, `\{tel}` | A phone number. | `+44 20 7946 0958` |
| | `\{geo}`, `\{coord}` | A latitude and a longitude. | `52.5200,13.4050` |

## Identifiers and codes

| Short | Long | Matches | Example |
|---|---|---|---|
| `\V` | `\{version}` | A version number. | `1.4.2`, `v2.0.0-rc1` |
| `\H` | `\{hexcolor}` | A color. | `#ff8800` |
| `\D` | `\{hash}`, `\{hashdigest}` | An MD5, SHA-1 or SHA-256 hash. | 32, 40 or 64 hex digits |
| | `\{hex}` | Hex digits of another length, more than 32. | |
| | `\{uuid}` | A UUID. | `123e4567-e89b-12d3-a456-426614174000` |
| | `\{creditcard}`, `\{card}` | A card number. | `4111 1111 1111 1111` |
| | `\{jwt}` | A JSON Web Token. | `eyJhbGciOi...` |
| | `\{base64}`, `\{b64}` | Data in base64. | `aGVsbG8gd29ybGQh` |

## More names

| Names | Page |
|---|---|
| 75 more kinds, such as `\{iban}` and `\{docker_image}` | [Names that TREX has](../../pattern-files/shipped-names/) |
| Your own names | [Pattern files](../../pattern-files/) |
| `\B(...)`, a pair of brackets with its contents | [Structures](../structures/) |
| Cells, rows, notes, machine instructions, pixels | [Other file formats](../other-files/) |

## Rules for some kinds

| Kind | Rule |
|---|---|
| Number | A comma separates numbers, so `1,000` is three tokens. |
| Number | A minus sign is a token of its own, so `-3` is `-` and `3`. |
| Number | A letter ends a number, so `1e3a` is `1` and `e3a`. |
| Number | It has the digits 0 to 9. A digit of another script, such as `٣`, is a punctuation mark. |
| Money | Only a dollar sign makes an amount. For another currency, write its sign: `"€" \N`. |
| Quoted text | It must end on the same line. A backslash at the end of the line continues it on the next one. |
| Path | It starts with `/`, `./`, `../`, `~/`, a drive such as `C:\`, or `\\server\share`. |
| Path | `photos/beach.jpg` is several tokens. A [regular expression between two tokens](../regular-expressions/#between-two-tokens) matches it: `\{bytes:[\w.-]+(?:/[\w.-]+)+}`. |
| Email address | It can have the letters of every script, as in `jürgen@müller.de` and `用户@例子.广告`. |
| Email address | A text in another script directly before or after it is not a part of it. In `请联系ann@example.com谢谢`, the token is `ann@example.com`. |
| Email address | In a script without spaces, digits after a word start an address: `发到12345@qq.com` has `12345@qq.com`. |
| Card number | It has 13 to 19 digits, starts as the numbers of a card company do, and has a correct check digit. |
| Base64 | It has 16 characters or more, a length that is a multiple of 4, and many different characters. |
| Coordinates | Both numbers have four or more decimal places and are in the valid range. |
| Phone number | It starts with `+` and a country code, or is a North American number such as `212-555-0147`. |

## Punctuation after a token

A dot or a bracket after a token is a token of its own:

| Text | Token |
|---|---|
| `Write to bob@x.com.` | `bob@x.com` |
| `(https://a.com/x).` | `https://a.com/x` |
| `https://a.com/x_(y)` | `https://a.com/x_(y)`, because the bracket opens in the address. |

## Spaces

A pattern ignores the spaces between two tokens. Use `\S` where a space is necessary: `\W \S \W` matches `a b`. A pattern
cannot start with `\S`.

## A text of several tokens

A text in double quotes can have several tokens. It matches exactly that text, with the same spaces:

| Pattern | Matches | Does not match |
|---|---|---|
| `"disk full"` | `disk full` | `disk  full` with two spaces, and `mydisk full`. |
| `"disk" "full"` | `disk full`, and `disk  full` with two spaces. | `mydisk full` |
| `"->"` | `->` | `- >` |

`trex escape` writes such a pattern for any text. It puts a backslash before each double quote and each backslash of the
text:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex escape 'x.y (a+b)*'
"x.y (a+b)*"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
assert_eq!(trex::escape("x.y (a+b)*"), r#""x.y (a+b)*""#);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> print(trex.escape("x.y (a+b)*"))
"x.y (a+b)*"
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> ConvertTo-TrexLiteral 'x.y (a+b)*'
"x.y (a+b)*"
```
{{< /tab >}}
{{< /tabs >}}

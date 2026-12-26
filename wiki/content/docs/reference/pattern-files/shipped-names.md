---
title: Names that TREX has
linkTitle: Names that TREX has
weight: 8
---

TREX has 75 names in addition to its [kinds of tokens](../../pattern-syntax/tokens/). A pattern can use them without a
pattern file:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{iban}' --text 'pay DE89370400440532013000, not DE00370400440532013000'
[4..26] "DE89370400440532013000"
$ trex lib | head -3
name           form     guard    what
iban           kind     checked  an IBAN, compact or in groups of four, with its country's length and the mod 97-10 check
isbn           kind     checked  an ISBN-10 (mod 11, X as ten) or ISBN-13 (978 or 979, EAN check), hyphens or spaces allowed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let iban = trex::parse(r"\{iban}").expect("valid pattern");
let found = trex::scan(&iban, b"pay DE89370400440532013000, not DE00370400440532013000");
assert_eq!(found.len(), 1);
assert_eq!((found[0].start(), found[0].end()), (4, 26));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"\{iban}").scan("pay DE89370400440532013000, not DE00370400440532013000")]
['DE89370400440532013000']
>>> trex.Library.shipped().names[:3]
['iban', 'isbn', 'vin']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\{iban}' -InputObject 'pay DE89370400440532013000, not DE00370400440532013000' -Raw
DE89370400440532013000

PS> (Get-TrexAtom -Shipped | Select-Object -First 3).Name -join ', '
iban, isbn, vin
```
{{< /tab >}}
{{< /tabs >}}

The second number has a wrong check digit, so it is not an IBAN.

## Numbers with a check digit

TREX calculates the check digit of these numbers, and does not match a number with a wrong one.

| Name | Matches |
|---|---|
| `iban` | A bank account number, also in groups of four. |
| `isbn` | A book number with 10 or 13 digits, also with hyphens or spaces. |
| `ean13`, `ean8`, `upca` | An article number from a barcode. |
| `isin` | The number of a security, such as a share. |
| `vin` | The number of a vehicle. |
| `imei` | The number of a mobile phone. |
| `btcaddr`, `ethaddr` | A Bitcoin or an Ethereum address. |

## Keys and secrets

| Name | Matches |
|---|---|
| `github_token` | A GitHub token, such as `ghp_...`. TREX checks its last six characters. |
| `awskey` | The ID of an AWS access key. |
| `google_key` | A Google API key. |
| `slack_token`, `stripe_key`, `twilio_key` | A key of the service. |
| `private_key` | A private key in PEM form, from the `BEGIN` line to the `END` line. |

## Software

| Name | Matches |
|---|---|
| `git_sha` | A full Git commit ID. |
| `cve` | The number of a vulnerability, such as `CVE-2021-44228`. |
| `docker_image` | The name of a container image, such as `library/nginx:1.27`. |
| `k8s_name` | A Kubernetes name with at most 63 characters. |
| `mime` | A media type, such as `text/html`. |
| `log_level` | A level such as `ERROR` or `warn`, in any case. |

## Networks and HTTP

| Name | Matches |
|---|---|
| `ip_private` | An address of a private network, such as `10.0.0.5` or `192.168.1.1`. |
| `ip_loopback` | `127.0.0.0/8` or `::1`. |
| `ip_linklocal` | `169.254.0.0/16` or `fe80::/10`. |
| `http_method` | `GET`, `POST` or another method, in upper case. |
| `http_status` | A number from 100 to 599. |
| `http_1xx` to `http_5xx` | A status from one of the five groups, such as 500 to 599. |

## Words

| Name | Matches |
|---|---|
| `weekday`, `month` | A name or its short form, in English and in any case. |
| `country` | A country code with two letters, such as `DE`. |
| `currency` | A currency code, such as `USD`. |

## Units that need a context

A single letter such as `m` or `V` has many meanings. These names match a number with such a unit only if a word near it
fits, such as `battery` near `12 V`:

| Quantity | Unit | Words |
|---|---|---|
| Temperature | `kelvin` | `temperature_word` |
| Length | `meter`, `inch` | `length_word` |
| Time | `second`, `hour` | `time_word` |
| Mass | `gram`, `tonne` | `mass_word` |
| Electric current | `ampere` | `current_word` |
| Voltage | `volt` | `voltage_word` |
| Power | `watt` | `power_word` |
| Force | `newton` | `force_word` |
| Energy | `joule`, `calorie` | `energy_word` |
| Volume | `liter`, `gallon` | `volume_word` |
| Pressure | `bar` | `pressure_word` |

For each quantity, there is also a name that ends in `_cue`, such as `voltage_cue`. It matches one of the words, or a
value of this quantity. [Quantities](../../pattern-syntax/quantities/#a-space-before-the-unit) explains how TREX uses
them.

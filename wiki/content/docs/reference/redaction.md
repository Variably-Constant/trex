---
title: Redaction
linkTitle: Redaction
weight: 36
---

A redaction masks each match, so that nobody can read it. Parts of a match can stay readable:

```console
$ cat payments.log
09:14 card 4111 1111 1111 1111 from 10.1.2.3 by ann@example.com
09:15 order 1234 5678 1234 5678 from 10.1.7.9 by ben@example.org
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '(\{card}:card | \I:ip | \E:mail)' --keep 'card:last4, ip:octet1-2, mail:domain' payments.log
09:14 card ***************1111 from 10.1**** by ****example.com
09:15 order 1234 5678 1234 5678 from 10.1**** by ****example.org
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{Keep, Mask, redactions};

let text = b"card 4111 1111 1111 1111 from 10.1.2.3 by ann@example.com";
let pattern = trex::parse(r"(\{card}:card | \I:ip | \E:mail)").expect("valid pattern");
let keep = Keep::parse_list("card:last4, ip:octet1-2, mail:domain", &pattern.capture_names()).expect("valid parts");
let mut mask = Mask::parse("*").expect("a mask");
let matches = trex::captures(&pattern, text, &trex::scan(&pattern, text));
let mut out = Vec::new();
let mut at = 0;
for change in redactions(text, &matches, &keep, &mut mask) {
    out.extend_from_slice(&text[at..change.start]);
    out.extend_from_slice(&change.replacement);
    at = change.end;
}
out.extend_from_slice(&text[at..]);
assert_eq!(out, b"card ***************1111 from 10.1**** by ****example.com");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> text = open("payments.log").read()
>>> pattern = trex.Pattern(r"(\{card}:card | \I:ip | \E:mail)")
>>> print(pattern.redact(text, keep="card:last4, ip:octet1-2, mail:domain"), end="")
09:14 card ***************1111 from 10.1**** by ****example.com
09:15 order 1234 5678 1234 5678 from 10.1**** by ****example.org
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $keep = 'card:last4', 'ip:octet1-2', 'mail:domain'
PS> Protect-TrexText '(\{card}:card | \I:ip | \E:mail)' -Keep $keep -Path ./payments.log
09:14 card ***************1111 from 10.1**** by ****example.com
09:15 order 1234 5678 1234 5678 from 10.1**** by ****example.org
```
{{< /tab >}}
{{< /tabs >}}

Each masked character becomes one `*`. The number `1234 5678 1234 5678` is not masked, because it is not a valid card
number: its last digit is wrong.

> [!WARNING]
> A redaction masks only what the pattern matches. The name of a person, or a card number with a wrong digit, stays
> readable. The guide
> [Mask private data](../../how-to/work-with-logs/mask-private-data/#a-customer-number-is-still-in-the-result)
> declares a token for a number that TREX has no kind for.

## Keep a part

`--keep` has a list of saved names, each with one of the [parts of a value](../rewriting/templates/#parts-of-a-value):

| Form | What stays readable |
|---|---|
| `card:last4` | The last four characters. |
| `ip:octet1-2` | The first two numbers of the address. |
| `mail:domain` | The text after the `@`. |
| `0:first2` | The first two characters of the whole match. |

Each part belongs to a kind of value. Another part, such as `mail:host` for an email address, is an error. A name can also
save values of several kinds, as in `(\U | \E):address`. A value without the part is masked completely then, and TREX prints
a message.

## Text inside quotes

In a JSON log, most values are inside quotes. A search such as `trex scan '\E'` uses a text in quotes as one token, and finds
no address in it. A redaction also searches the text inside double or single quotes:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '\E' --text '{"user":"ann@example.com","ms":12}'
{"user":"***************","ms":12}
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::quoted::with_matches_in_strings;
use trex::{Mask, ShapeSet, redactions};

let text = br#"{"user":"ann@example.com","ms":12}"#;
let pattern = trex::parse(r"\E").expect("valid pattern");
let outside = trex::captures(&pattern, text, &trex::scan(&pattern, text));
let matches = with_matches_in_strings(&pattern, text, &ShapeSet::new(), outside);
let mut mask = Mask::parse("*").expect("a mask");
let changes = redactions(text, &matches, &[], &mut mask);
assert_eq!(changes.len(), 1);
assert_eq!(&text[changes[0].start..changes[0].end], b"ann@example.com");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r"\E").redact('{"user":"ann@example.com","ms":12}')
'{"user":"***************","ms":12}'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> '{"user":"ann@example.com","ms":12}' | Protect-TrexText '\E'
{"user":"***************","ms":12}
```
{{< /tab >}}
{{< /tabs >}}

A condition that compares a value with the rest of the text, such as `@novel`, cannot be used inside quotes. TREX then
masks only the matches outside of the quotes, and prints a message.

## Masks

| `--mask` | `ann@example.com` becomes | Use |
|---|---|---|
| None, or one character | `***************` | The length and the columns of the text stay the same. |
| `[mail]` or another text | `[mail]` | One text for each match. |
| `shape` | `aaa@aaaaaaa.aaa` | The result has the form of the old value, so TREX still finds it as an address. |
| `pseudonym` | `EMAIL_1` | The same value always has the same name, so you can still see which lines belong together. |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '\E' --mask '[mail]' --text 'from ann@example.com to ben@example.org'
from [mail] to [mail]
$ trex redact '\E' --mask shape --text 'from ann@example.com to ben@example.org'
from aaa@aaaaaaa.aaa to aaa@aaaaaaa.aaa
$ trex redact '\E' --mask pseudonym --text 'from ann@example.com to ben@example.org and ann@example.com'
from EMAIL_1 to EMAIL_2 and EMAIL_1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{Mask, redactions};

let text = b"from ann@example.com to ben@example.org and ann@example.com";
let pattern = trex::parse(r"\E").expect("valid pattern");
let mut mask = Mask::parse("pseudonym").expect("a mask");
let matches = trex::captures(&pattern, text, &trex::scan(&pattern, text));
let names: Vec<Vec<u8>> = redactions(text, &matches, &[], &mut mask).into_iter().map(|change| change.replacement).collect();
assert_eq!(names, [b"EMAIL_1".to_vec(), b"EMAIL_2".to_vec(), b"EMAIL_1".to_vec()]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r"\E").redact("from ann@example.com to ben@example.org", mask="[mail]")
'from [mail] to [mail]'
>>> trex.Pattern(r"\E").redact("from ann@example.com to ben@example.org", mask="shape")
'from aaa@aaaaaaa.aaa to aaa@aaaaaaa.aaa'
>>> trex.Pattern(r"\E").redact("from ann@example.com to ben@example.org and ann@example.com", mask="pseudonym")
'from EMAIL_1 to EMAIL_2 and EMAIL_1'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> 'from ann@example.com to ben@example.org' | Protect-TrexText '\E' -Mask '[mail]'
from [mail] to [mail]

PS> 'from ann@example.com to ben@example.org' | Protect-TrexText '\E' -Mask shape
from aaa@aaaaaaa.aaa to aaa@aaaaaaa.aaa

PS> 'from ann@example.com to ben@example.org and ann@example.com' | Protect-TrexText '\E' -Mask pseudonym
from EMAIL_1 to EMAIL_2 and EMAIL_1
```
{{< /tab >}}
{{< /tabs >}}

> [!WARNING]
> `shape` replaces the letters and digits of every script. The result still shows the length of a value, its spaces and its
> punctuation, so use another mask for names.

> [!WARNING]
> `\N` finds only numbers with the digits 0 to 9. To mask the digits of every script, such as `٣٤٥`, use
> `\N | \{bytes:\p{N}+}`.

`pseudonym` counts each kind of value for itself, in the order in which the values appear. A
[declared](../pattern-files/) kind gives its own name: the values of `customer` become `CUSTOMER_1` and `CUSTOMER_2`.

## Files

The options are the same as for [rewriting files](../rewriting/files/). `--dry-run` shows the changes, and `--in-place` writes
them:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '\{card}:card' --keep card:last4 payments.log --dry-run
--- payments.log
+++ payments.log
@@ -1,2 +1,2 @@
-09:14 card 4111 1111 1111 1111 from 10.1.2.3 by ann@example.com
+09:14 card ***************1111 from 10.1.2.3 by ann@example.com
 09:15 order 1234 5678 1234 5678 from 10.1.7.9 by ben@example.org
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{Keep, Mask, redactions};

let log = b"09:14 card 4111 1111 1111 1111 from 10.1.2.3 by ann@example.com\n";
let pattern = trex::parse(r"\{card}:card").expect("valid pattern");
let keep = Keep::parse_list("card:last4", &pattern.capture_names()).expect("valid parts");
let mut mask = Mask::parse("*").expect("a mask");
let matches = trex::captures(&pattern, log, &trex::scan(&pattern, log));
let changes = redactions(log, &matches, &keep, &mut mask);
let diff = trex::files::unified_diff("payments.log", log, &changes, 3);
assert!(diff.ends_with("+09:14 card ***************1111 from 10.1.2.3 by ann@example.com\n"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> print(trex.Pattern(r"\{card}:card").redact_diff("payments.log", keep="card:last4"), end="")
--- payments.log
+++ payments.log
@@ -1,2 +1,2 @@
-09:14 card 4111 1111 1111 1111 from 10.1.2.3 by ann@example.com
+09:14 card ***************1111 from 10.1.2.3 by ann@example.com
 09:15 order 1234 5678 1234 5678 from 10.1.7.9 by ben@example.org
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Protect-TrexText '\{card}:card' -Keep card:last4 -Path ./payments.log -Diff
--- C:\Temp\demo\payments.log
+++ C:\Temp\demo\payments.log
@@ -1,2 +1,2 @@
-09:14 card 4111 1111 1111 1111 from 10.1.2.3 by ann@example.com
+09:14 card ***************1111 from 10.1.2.3 by ann@example.com
 09:15 order 1234 5678 1234 5678 from 10.1.7.9 by ben@example.org
```
{{< /tab >}}
{{< /tabs >}}

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--dry-run` | `redact_diff` | `-Diff` | Prints the changes. |
| `--in-place` | `redact_file` | `-InPlace` | Writes the changes. |
| `--interactive` | `review=` | `-Interactive` | Waits for your [decision](../rewriting/review/) on each change. |
| `--head 1`, `--tail 1`, `--lines 5..9` | `head`, `tail`, `lines` | `-Head`, `-Tail`, `-Lines` | Prints only this part of the file. |
| `--follow` | | `-Follow` | Also masks lines that are added later. |

With `--head`, `--tail` and `--lines`, the rest of the file is not printed, so no private data from it is visible:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '\E' payments.log --head 1
09:14 card 4111 1111 1111 1111 from 10.1.2.3 by ***************
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::records::RecordUnit;
use trex::window::{Select, window_of};
use trex::{Mask, redactions};

let log = b"09:14 from 10.1.2.3 by ann@example.com\n09:15 from 10.1.7.9 by ben@example.org\n";
let first = window_of(log, Select::Head(1), &RecordUnit::Line).expect("a line").bytes;
let pattern = trex::parse(r"\E").expect("valid pattern");
let mut mask = Mask::parse("*").expect("a mask");
let matches = trex::captures(&pattern, &first, &trex::scan(&pattern, &first));
let changes = redactions(&first, &matches, &[], &mut mask);
assert_eq!((changes.len(), changes[0].replacement.as_slice()), (1, &b"***************"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> print(trex.Pattern(r"\E").redact(text, head=1), end="")
09:14 card 4111 1111 1111 1111 from 10.1.2.3 by ***************
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Protect-TrexText '\E' -Path ./payments.log -Head 1
09:14 card 4111 1111 1111 1111 from 10.1.2.3 by ***************
```
{{< /tab >}}
{{< /tabs >}}

The guide [Mask private data](../../how-to/work-with-logs/mask-private-data/) shows how to find the private data in a log.

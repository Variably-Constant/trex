---
title: Mask private data
linkTitle: Mask private data
weight: 6
aliases:
  - /docs/how-to/redact-and-follow-logs/
---

You want to send a log to another company, but it has addresses, emails and card numbers in it. This guide
replaces such data and leaves the rest of the log as it is.

## The log

```console
$ cat app.log
2026-03-02T09:00:01Z GET /account from 10.0.0.5 took 120ms
2026-03-02T09:00:04Z payment by ann@example.com failed, card 4111 1111 1111 1111 declined
2026-03-02T09:00:05Z GET /orders?user=ann@example.com from 10.0.0.7 took 95ms
2026-03-02T09:00:09Z login ann@example.com from 10.0.0.5
```

## A search for 16 digits misses the card

A card number has 16 digits, so this regular expression seems right. It finds nothing, because the number
has spaces in it:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\d{16}' app.log
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02T09:00:01Z GET /account from 10.0.0.5 took 120ms
2026-03-02T09:00:04Z payment by ann@example.com failed, card 4111 1111 1111 1111 declined
2026-03-02T09:00:05Z GET /orders?user=ann@example.com from 10.0.0.7 took 95ms
2026-03-02T09:00:09Z login ann@example.com from 10.0.0.5
";
let digits = trex::parse_bytes(r"\d{16}").expect("valid pattern");
assert!(!trex::is_match(&digits, log));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = open("app.log").read()
>>> trex.Pattern(r"\d{16}").scan(log)
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\d{16}' -Path ./app.log
```
{{< /tab >}}
{{< /tabs >}}

An expression for each kind of private data is long, and it is easy to miss a form.

## Mask each kind of value

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '(\{card} | \I | \E)' app.log
2026-03-02T09:00:01Z GET /account from ******** took 120ms
2026-03-02T09:00:04Z payment by *************** failed, card ******************* declined
2026-03-02T09:00:05Z GET /orders?user=*************** from ******** took 95ms
2026-03-02T09:00:09Z login *************** from ********
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{Mask, redactions};

let log = b"2026-03-02T09:00:01Z GET /account from 10.0.0.5 took 120ms
2026-03-02T09:00:04Z payment by ann@example.com failed, card 4111 1111 1111 1111 declined
2026-03-02T09:00:05Z GET /orders?user=ann@example.com from 10.0.0.7 took 95ms
2026-03-02T09:00:09Z login ann@example.com from 10.0.0.5
";
let private = trex::parse(r"(\{card} | \I | \E)").expect("valid pattern");
let mut stars = Mask::parse("*").expect("a mask");
let matches = trex::captures(&private, log, &trex::scan(&private, log));
let mut masked = Vec::new();
let mut at = 0;
for edit in redactions(log, &matches, &[], &mut stars) {
    masked.extend_from_slice(&log[at..edit.start]);
    masked.extend_from_slice(&edit.replacement);
    at = edit.end;
}
masked.extend_from_slice(&log[at..]);
assert!(masked.ends_with(b"login *************** from ********\n"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> private = trex.Pattern(r"(\{card} | \I | \E)")
>>> print(private.redact(log), end="")
2026-03-02T09:00:01Z GET /account from ******** took 120ms
2026-03-02T09:00:04Z payment by *************** failed, card ******************* declined
2026-03-02T09:00:05Z GET /orders?user=*************** from ******** took 95ms
2026-03-02T09:00:09Z login *************** from ********
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Protect-TrexText '(\{card} | \I | \E)' -Path ./app.log
2026-03-02T09:00:01Z GET /account from ******** took 120ms
2026-03-02T09:00:04Z payment by *************** failed, card ******************* declined
2026-03-02T09:00:05Z GET /orders?user=*************** from ******** took 95ms
2026-03-02T09:00:09Z login *************** from ********
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it finds |
|---|---|
| `\{card}` | Card numbers, with or without spaces. |
| `\I` | IP addresses. |
| `\E` | Email addresses. |
| `( \| )` | Any one of the three. |

Each character becomes one `*`, so the columns of the log stay in place.

TREX also checks the last digit of a card number, which is calculated from the other digits. Another
number with 16 digits, such as the number of an order, is usually not masked.

> [!WARNING]
> `\E` does not find an email address with letters such as `ü`, so the address stays readable. Declare
> [a token of your own](#an-email-address-with-other-letters-is-still-in-the-result) for such addresses.

## Keep a part of each value

Sometimes the reader needs a part of the value, for example to find the right card. Save each kind under a
name, and list the parts to keep:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '(\{card}:card | \I:ip | \E:email)' --keep 'card:last4, ip:octet1-2, email:domain' app.log
2026-03-02T09:00:01Z GET /account from 10.0**** took 120ms
2026-03-02T09:00:04Z payment by ****example.com failed, card ***************1111 declined
2026-03-02T09:00:05Z GET /orders?user=****example.com from 10.0**** took 95ms
2026-03-02T09:00:09Z login ****example.com from 10.0****
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{Keep, Mask, redactions};

let log = b"2026-03-02T09:00:01Z GET /account from 10.0.0.5 took 120ms
2026-03-02T09:00:04Z payment by ann@example.com failed, card 4111 1111 1111 1111 declined
2026-03-02T09:00:05Z GET /orders?user=ann@example.com from 10.0.0.7 took 95ms
2026-03-02T09:00:09Z login ann@example.com from 10.0.0.5
";
let private = trex::parse(r"(\{card}:card | \I:ip | \E:email)").expect("valid pattern");
let keep = Keep::parse_list("card:last4, ip:octet1-2, email:domain", &private.capture_names()).expect("valid parts");
let mut stars = Mask::parse("*").expect("a mask");
let matches = trex::captures(&private, log, &trex::scan(&private, log));
let texts: Vec<String> = redactions(log, &matches, &keep, &mut stars)
    .iter()
    .map(|edit| String::from_utf8_lossy(&edit.replacement).into_owned())
    .collect();
assert_eq!(texts[..3], ["10.0****", "****example.com", "***************1111"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> named = trex.Pattern(r"(\{card}:card | \I:ip | \E:email)")
>>> print(named.redact(log, keep="card:last4, ip:octet1-2, email:domain"), end="")
2026-03-02T09:00:01Z GET /account from 10.0**** took 120ms
2026-03-02T09:00:04Z payment by ****example.com failed, card ***************1111 declined
2026-03-02T09:00:05Z GET /orders?user=****example.com from 10.0**** took 95ms
2026-03-02T09:00:09Z login ****example.com from 10.0****
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Protect-TrexText '(\{card}:card | \I:ip | \E:email)' -Keep card:last4, ip:octet1-2, email:domain -Path ./app.log
2026-03-02T09:00:01Z GET /account from 10.0**** took 120ms
2026-03-02T09:00:04Z payment by ****example.com failed, card ***************1111 declined
2026-03-02T09:00:05Z GET /orders?user=****example.com from 10.0**** took 95ms
2026-03-02T09:00:09Z login ****example.com from 10.0****
```
{{< /tab >}}
{{< /tabs >}}

| Part to keep | What stays |
|---|---|
| `card:last4` | The last four digits. |
| `ip:octet1-2` | The first two numbers of the address. |
| `email:domain` | The part after the `@`. |

> [!WARNING]
> Use only a part that fits the kind of value. With another part, such as `email:host`, the whole value stays
> readable, and TREX prints no error.

[Redaction](../../../reference/redaction/#keep-a-part) links to all parts.

## Replace each value with a name

With stars, the reader cannot see that one user caused three of the events. `--mask pseudonym` gives each
value a name, and the same value always has the same name:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '(\{card} | \I | \E)' --mask pseudonym app.log
2026-03-02T09:00:01Z GET /account from IP_1 took 120ms
2026-03-02T09:00:04Z payment by EMAIL_1 failed, card CREDITCARD_1 declined
2026-03-02T09:00:05Z GET /orders?user=EMAIL_1 from IP_2 took 95ms
2026-03-02T09:00:09Z login EMAIL_1 from IP_1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{Mask, redactions};

let log = b"2026-03-02T09:00:01Z GET /account from 10.0.0.5 took 120ms
2026-03-02T09:00:04Z payment by ann@example.com failed, card 4111 1111 1111 1111 declined
2026-03-02T09:00:05Z GET /orders?user=ann@example.com from 10.0.0.7 took 95ms
2026-03-02T09:00:09Z login ann@example.com from 10.0.0.5
";
let private = trex::parse(r"(\{card} | \I | \E)").expect("valid pattern");
let mut names = Mask::parse("pseudonym").expect("a mask");
let matches = trex::captures(&private, log, &trex::scan(&private, log));
let texts: Vec<String> = redactions(log, &matches, &[], &mut names)
    .iter()
    .map(|edit| String::from_utf8_lossy(&edit.replacement).into_owned())
    .collect();
assert_eq!(texts, ["IP_1", "EMAIL_1", "CREDITCARD_1", "EMAIL_1", "IP_2", "EMAIL_1", "IP_1"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> print(private.redact(log, mask="pseudonym"), end="")
2026-03-02T09:00:01Z GET /account from IP_1 took 120ms
2026-03-02T09:00:04Z payment by EMAIL_1 failed, card CREDITCARD_1 declined
2026-03-02T09:00:05Z GET /orders?user=EMAIL_1 from IP_2 took 95ms
2026-03-02T09:00:09Z login EMAIL_1 from IP_1
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Protect-TrexText '(\{card} | \I | \E)' -Mask pseudonym -Path ./app.log
2026-03-02T09:00:01Z GET /account from IP_1 took 120ms
2026-03-02T09:00:04Z payment by EMAIL_1 failed, card CREDITCARD_1 declined
2026-03-02T09:00:05Z GET /orders?user=EMAIL_1 from IP_2 took 95ms
2026-03-02T09:00:09Z login EMAIL_1 from IP_1
```
{{< /tab >}}
{{< /tabs >}}

| Mask | `ann@example.com` becomes | Use it when |
|---|---|---|
| None | `***************` | You only want to remove the value. |
| `--mask pseudonym` | `EMAIL_1` | The reader must see which lines belong together. |
| `--mask shape` | `aaa@aaaaaaa.aaa` | A program reads the result and needs values of the same form. |
| `--mask '[removed]'` | `[removed]` | You want a text of your own. |

> [!WARNING]
> `--mask shape` replaces only the letters from A to Z and the digits. Letters such as `ü` and `Я` stay readable, so
> use another mask for the names of people.

## Choose the files and lines

| Option | What it does |
|---|---|
| `--dry-run` | Prints the changes and writes nothing. |
| `--in-place` | Changes the files themselves. Make a copy first. |
| `--tail 100` | Masks and prints only the last 100 lines. |
| `--follow` | Continues with each new line of a log that grows. |

A command that follows a file runs until you press Ctrl+C. Here it stops after one line:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '(\{card} | \I | \E)' app.log --tail 1 --follow | head -1
2026-03-02T09:00:09Z login *************** from ********
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::Edit;

let private = trex::parse(r"(\{card} | \I | \E)").expect("valid pattern");
let mut lines = trex::EditStream::new(trex::StreamScanner::new(private), 0, 0);
let mut mask = |_text: &[u8], _start: usize, found: &[trex::Span]| -> Result<Vec<Edit>, String> {
    let stars = |s: &trex::Span| Edit { start: s.range().start, end: s.range().end, replacement: vec![b'*'; s.range().len()] };
    Ok(found.iter().map(stars).collect())
};
let added = b"2026-03-02T09:00:09Z login ann@example.com from 10.0.0.5\n"; // the new bytes of the log
let masked = lines.push(added, None, &mut mask).expect("masked bytes");
assert_eq!(String::from_utf8_lossy(&masked), "2026-03-02T09:00:09Z login *************** from ********\n");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> lines = trex.follow_redact(r"(\{card} | \I | \E)", "app.log", tail=1)
>>> print(next(lines), end="")
2026-03-02T09:00:09Z login *************** from ********
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Protect-TrexText '(\{card} | \I | \E)' -Path ./app.log -Tail 1 -Follow | Select-Object -First 1
2026-03-02T09:00:09Z login *************** from ********
```
{{< /tab >}}
{{< /tabs >}}

In Rust, a `Follower` returns the new bytes of the log, as in the example of
[Search a live stream](../../search-files/search-a-live-stream/#follow-the-file).

## A second example: passwords in a settings file

A password has no form of its own. Only the name before it shows that it is secret:

```console
$ cat settings.env
HOST=10.0.0.7
API_KEY=8f3kLm92xQpZ77ab
password = "tr0ub4dor"
NAME=shop
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '~<(("password" | "API_KEY") "=") .' settings.env
HOST=10.0.0.7
API_KEY=****************
password = ***********
NAME=shop
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let settings = r#"HOST=10.0.0.7
API_KEY=8f3kLm92xQpZ77ab
password = "tr0ub4dor"
NAME=shop
"#;
let secret = trex::parse(r#"~<(("password" | "API_KEY") "=") ."#).expect("valid pattern");
let found: Vec<&str> = trex::scan(&secret, settings.as_bytes()).iter().map(|s| &settings[s.range()]).collect();
assert_eq!(found, ["8f3kLm92xQpZ77ab", r#""tr0ub4dor""#]); // the values to mask
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> secret = trex.Pattern(r'~<(("password" | "API_KEY") "=") .')
>>> print(secret.redact(open("settings.env").read()), end="")
HOST=10.0.0.7
API_KEY=****************
password = ***********
NAME=shop
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Protect-TrexText '~<(("password" | "API_KEY") "=") .' -Path ./settings.env
HOST=10.0.0.7
API_KEY=****************
password = ***********
NAME=shop
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `~<(...)` | Allows a match only directly after this text. The text itself is not masked. |
| `("password" \| "API_KEY") "="` | Is one of the two names and an equals sign. |
| `.` | Is the value: one token, a single unit of text. |

## Common mistakes

### Private data is still in the result

TREX masks only the kinds that you list. A name such as `Ann Miller` is two normal words, and a card number
with a wrong digit is not a card number:

```console
$ cat notes.txt
Order 4711 for Ann Miller, card 1234 5678 9012 3456, phone +49 30 901820
Order 4712 for ann@example.com, card 4111-1111-1111-1111
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '(\{card} | \E | \{phone})' notes.txt
Order 4711 for Ann Miller, card 1234 5678 9012 3456, phone *************
Order 4712 for ***************, card *******************
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let notes = "Order 4711 for Ann Miller, card 1234 5678 9012 3456, phone +49 30 901820
Order 4712 for ann@example.com, card 4111-1111-1111-1111
";
let private = trex::parse(r"(\{card} | \E | \{phone})").expect("valid pattern");
let found: Vec<&str> = trex::scan(&private, notes.as_bytes()).iter().map(|s| &notes[s.range()]).collect();
assert_eq!(found, ["+49 30 901820", "ann@example.com", "4111-1111-1111-1111"]); // the values to mask
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> print(trex.Pattern(r"(\{card} | \E | \{phone})").redact(open("notes.txt").read()), end="")
Order 4711 for Ann Miller, card 1234 5678 9012 3456, phone *************
Order 4712 for ***************, card *******************
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Protect-TrexText '(\{card} | \E | \{phone})' -Path ./notes.txt
Order 4711 for Ann Miller, card 1234 5678 9012 3456, phone *************
Order 4712 for ***************, card *******************
```
{{< /tab >}}
{{< /tabs >}}

Read a part of the result yourself before you send it.

### An email address with other letters is still in the result

`\E` finds only addresses with the letters from A to Z, digits and a few signs. For an address such as
`jürgen@müller.de`, declare a token of your own that describes its characters:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '\{address}' --shape 'address = `[^\s@=]{1,64}@[^\s@]{1,255}`' --text 'mail jürgen@müller.de or ann@example.com'
mail **************** or ***************
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::{Precedence, ShapeSet, parser::parse_with_shapes, scan_with_shapes};

let text = "mail jürgen@müller.de or ann@example.com";
let mut names = ShapeSet::new();
names.declare(r"address = `[^\s@=]{1,64}@[^\s@]{1,255}`", Precedence::Before).expect("a declaration");
let address = parse_with_shapes(r"\{address}", &names).expect("valid pattern");
let found: Vec<&str> = scan_with_shapes(&address, text.as_bytes(), &names).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, ["jürgen@müller.de", "ann@example.com"]); // the values to mask
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> names = trex.Library()
>>> names.shape("address", r"[^\s@=]{1,64}@[^\s@]{1,255}")
>>> trex.Pattern(r"\{address}", lib=names).redact("mail jürgen@müller.de or ann@example.com")
'mail **************** or ***************'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $names = New-TrexLibrary
PS> Register-TrexAtom address -Shape '[^\s@=]{1,64}@[^\s@]{1,255}' -Library $names
PS> 'mail jürgen@müller.de or ann@example.com' | Protect-TrexText '\{address}' -Library $names
mail **************** or ***************
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `[^\s@=]{1,64}` | Is the part before the `@`: up to 64 characters without a space, `@` or `=`. |
| `[^\s@]{1,255}` | Is the part after the `@`: up to 255 characters without a space. |

A comma or a period directly after the address is masked too. In a longer pattern, write `\{address}` in place of
`\E`.

### `2 inputs need --in-place or --dry-run`

Without these options, the command prints the result, and it can print only one file. Run it once for each
file, or make a copy of the folder and use `--in-place` there.

## Next steps

- [Filter by value](../../pull-out-data/filter-by-value/) lists more kinds of value.
- [Search a live stream](../../search-files/search-a-live-stream/) shows more ways to use `--follow`.
- [Redaction](../../../reference/redaction/) in the reference lists every mask and option.

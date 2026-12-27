---
title: Find code or data inside text
linkTitle: Find code or data inside text
weight: 4
aliases:
  - /docs/how-to/find-where-text-changes-kind/
---

People paste code into emails, error reports into tickets and query results into documents. Nothing
marks where the pasted part starts. This guide finds it from the characters, in any programming language.

## An email with a function in it

```console
$ cat mail.txt
Hi team, the total in the cart is wrong when a customer has two coupons. I looked at the page
in the browser and found the function that works it out. This is what it does today:

function total(items,c){let t=0;for(const i of items){t+=i.price*i.qty;}if(c){t-=t*c.rate;}
c.used=c.used+1;if(c.next){t-=t*c.next.rate;}return Math.round(t*100)/100;}

The second coupon is taken off a price that is already lower, so the customer pays more than the
page promised. Could someone look at this before the sale starts on Monday? I can help with the
testing, and the support team has a list of the orders that need a refund.
```

Lines 4 and 5 are JavaScript, and the rest is a letter.

## Searching for a brace is not enough

A search for `{` finds these two lines. It misses code that has no braces, such as Python. It also
finds a sentence that contains one brace.

## Search for text that has the form of code

`\F{texture:code}` matches a token when the characters around it look like code. The `+` means one or
more tokens in a row:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n '\F{texture:code}+' mail.txt
trex: each line is read alone here, and \F depends on other lines; to read whole files, give --spans
4:function total(items,c){let t=0;for(const i of items){t+=i.price*i.qty;}if(c){t-=t*c.rate;}
5:c.used=c.used+1;if(c.next){t-=t*c.next.rate;}return Math.round(t*100)/100;}
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mail = "Hi team, the total in the cart is wrong when a customer has two coupons. I looked at the page
in the browser and found the function that works it out. This is what it does today:

function total(items,c){let t=0;for(const i of items){t+=i.price*i.qty;}if(c){t-=t*c.rate;}
c.used=c.used+1;if(c.next){t-=t*c.next.rate;}return Math.round(t*100)/100;}

The second coupon is taken off a price that is already lower, so the customer pays more than the
page promised. Could someone look at this before the sale starts on Monday? I can help with the
testing, and the support team has a list of the orders that need a refund.
";
let code = trex::parse(r"\F{texture:code}+").expect("valid pattern");
let lines: Vec<usize> = (1..).zip(mail.lines()).filter(|(_, line)| !trex::scan(&code, line.as_bytes()).is_empty()).map(|(n, _)| n).collect();
assert_eq!(lines, [4, 5]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> code = trex.Pattern(r"\F{texture:code}+")
>>> [number for number, line in enumerate(open("mail.txt"), 1) if code.scan(line)]
[4, 5]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./mail.txt | Where-Object { Test-TrexMatch '\F{texture:code}+' $_ }
function total(items,c){let t=0;for(const i of items){t+=i.price*i.qty;}if(c){t-=t*c.rate;}
c.used=c.used+1;if(c.next){t-=t*c.next.rate;}return Math.round(t*100)/100;}
```
{{< /tab >}}
{{< /tabs >}}

The command prints the two lines of the function and no line of the letter. The message above them means
that the default command compares the pattern with one line at a time, so the counts start again on every
line. That is right for this search. [Common mistakes](#trex-scan-finds-more-than-the-code) shows the same
pattern over the whole file.

### How TREX recognizes code

TREX puts every character in one of five groups: letters, digits, spaces, symbols, and bytes that are
not text. At each place in a line, it counts how many of the last thirty or so characters are in each
group. Then it compares the counts with these descriptions:

| Condition | The characters around the match |
|---|---|
| `\F{texture:prose}` | More than half are letters, and few are symbols. |
| `\F{texture:code}` | More than one in five is a symbol, and there are letters too. |
| `\F{texture:math}` | Symbols and digits, with few letters. |
| `\F{texture:data}` | Very mixed characters, such as encoded data, or bytes that are not text. |

In `t+=i.price*i.qty;` six of the seventeen characters are symbols, so it counts as code. In the
sentence "Could someone look at this" there are none.

## Divide a whole file into regions

`trex spectral --classify` lists the regions of a file in order and names the kind of each. Use it to
see how one file is built:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex spectral --classify mail.txt
trex spectral (region classification: shape x spectral): 617 bytes, 3 regions
    [       0..203     ] prose      Hi team, the total in the ca
    [     203..357     ] code       {let t=0;for(const i of item
    [     357..617     ] prose      nd coupon is taken off a pri
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::shape::{RegionKind, classified_regions};

let mail = "Hi team, the total in the cart is wrong when a customer has two coupons. I looked at the page
in the browser and found the function that works it out. This is what it does today:

function total(items,c){let t=0;for(const i of items){t+=i.price*i.qty;}if(c){t-=t*c.rate;}
c.used=c.used+1;if(c.next){t-=t*c.next.rate;}return Math.round(t*100)/100;}

The second coupon is taken off a price that is already lower, so the customer pays more than the
page promised. Could someone look at this before the sale starts on Monday? I can help with the
testing, and the support team has a list of the orders that need a refund.
";
let regions = classified_regions(mail.as_bytes());
assert_eq!(regions, [(0, 203, RegionKind::Prose), (203, 357, RegionKind::Code), (357, 617, RegionKind::Prose)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex.axes
>>> mail = open("mail.txt").read()
>>> for r in trex.axes.spectral(mail, classify=True).regions:
...     print(r.kind, r.offset, r.length)
prose 0 203
code 203 154
prose 357 260
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Measure-TrexSpectral -Path ./mail.txt -Classify).Regions | Format-Table Offset, Length, Kind

Offset Length  Kind
------ ------  ----
     0    203 Prose
   203    154  Code
   357    260 Prose
```
{{< /tab >}}
{{< /tabs >}}

The three regions are the start of the letter, the function and the end of the letter. The numbers
are the first and last place of each region, counted in bytes from the start of the file.

A region starts a little late, because the counts need some characters before they change. Here the
function starts at the first column of line 4, and its region starts 23 characters after that. For
the exact text, use the line search above.

## A second example: which messages contain code

A folder has three messages. One is the letter, one contains a Python error report, and one is only
text:

```console
$ cat inbox/coupon.txt
Hi team, the total in the cart is wrong when a customer has two coupons. I looked at the page
in the browser and found the function that works it out. This is what it does today:

function total(items,c){let t=0;for(const i of items){t+=i.price*i.qty;}if(c){t-=t*c.rate;}
c.used=c.used+1;if(c.next){t-=t*c.next.rate;}return Math.round(t*100)/100;}
$ cat inbox/export.txt
Hello, since this morning the export page shows an error for every customer we try.
We restarted the server twice and nothing changed. The log on the server has this:

Traceback (most recent call last):
  File "/srv/shop/export.py", line 88, in write_rows
    row = [order["id"], order["total"] / order["count"]]
ZeroDivisionError: division by zero
$ cat inbox/delivery.txt
Hello, please move my delivery to Thursday. I am away on Tuesday and Wednesday, and nobody
else can open the door. Thank you for your help with this, and have a good week.
```

`{12,}` means twelve tokens or more in a row. It leaves out a message with one formula or one web
address in it:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\F{texture:code}{12,}' inbox/
trex: each line is read alone here, and \F depends on other lines; to read whole files, give --spans
inbox/coupon.txt:function total(items,c){let t=0;for(const i of items){t+=i.price*i.qty;}if(c){t-=t*c.rate;}
inbox/coupon.txt:c.used=c.used+1;if(c.next){t-=t*c.next.rate;}return Math.round(t*100)/100;}
inbox/export.txt:    row = [order["id"], order["total"] / order["count"]]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = trex::parse(r"\F{texture:code}{12,}").expect("valid pattern");
let report = r#"Hello, since this morning the export page shows an error for every customer we try.
We restarted the server twice and nothing changed. The log on the server has this:

Traceback (most recent call last):
  File "/srv/shop/export.py", line 88, in write_rows
    row = [order["id"], order["total"] / order["count"]]
ZeroDivisionError: division by zero
"#;
let delivery = "Hello, please move my delivery to Thursday. I am away on Tuesday and Wednesday, and nobody
else can open the door. Thank you for your help with this, and have a good week.
";
assert_eq!(trex::scan(&code, report.as_bytes()).len(), 1);
assert!(trex::scan(&code, delivery.as_bytes()).is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> lines = trex.Pattern(r"\F{texture:code}{12,}").grep(path="inbox/")
>>> sorted({line.path for line in lines})
['inbox/coupon.txt', 'inbox/export.txt']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\F{texture:code}{12,}' -Path ./inbox -FilesWithMatches | Split-Path -Leaf
coupon.txt
export.txt
```
{{< /tab >}}
{{< /tabs >}}

A search for a brace finds only the first of the two messages, because Python has no braces here.
With `-l`, the command prints only the names of the files.

## Common mistakes

### A short piece of code is not found

The counts cover about thirty characters. A piece that is much shorter, such as `x=1;` inside a
sentence, does not change them enough. Search for its text.

### `trex scan` finds more than the code

The default command starts the counts again on every line, so its lines are exact. `trex scan`
compares the pattern with the whole file. Its counts need some characters to change back after the
code, so its match ends one word too late:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\F{texture:code}+' mail.txt -H
mail.txt:4:45: "of items){t+=i.price*i.qty;}if(c){t-=t*c.rate;}\nc.used=c.used+1;if(c.next){t-=t*c.next.rate;}return Math.round(t*100)/100;}\n\nThe"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mail = "Hi team, the total in the cart is wrong when a customer has two coupons. I looked at the page
in the browser and found the function that works it out. This is what it does today:

function total(items,c){let t=0;for(const i of items){t+=i.price*i.qty;}if(c){t-=t*c.rate;}
c.used=c.used+1;if(c.next){t-=t*c.next.rate;}return Math.round(t*100)/100;}

The second coupon is taken off a price that is already lower, so the customer pays more than the
page promised. Could someone look at this before the sale starts on Monday? I can help with the
testing, and the support team has a list of the orders that need a refund.
";
let code = trex::parse(r"\F{texture:code}+").expect("valid pattern");
let found: Vec<&str> = trex::scan(&code, mail.as_bytes()).iter().map(|s| &mail[s.range()]).collect();
assert_eq!(found.len(), 1);
assert!(found[0].starts_with("of items){t+="));
assert!(found[0].ends_with("return Math.round(t*100)/100;}\n\nThe"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> found = code.find(mail).text
>>> found[:9], found[-5:]
('of items)', '\n\nThe')
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\F{texture:code}+' -Path ./mail.txt -Raw
of items){t+=i.price*i.qty;}if(c){t-=t*c.rate;}
c.used=c.used+1;if(c.next){t-=t*c.next.rate;}return Math.round(t*100)/100;}

The
```
{{< /tab >}}
{{< /tabs >}}

### Log lines count as prose or as code

A log line has words, a time and a few symbols, so it can match either description. To find logs, use
[detection](../../../reference/detection/), which recognizes them by the form of their lines.

## Next steps

- [Find where one text ends and another begins](../find-where-one-text-ends/) to cut a file in two.
- [Find tables](../../pull-out-data/find-tables/) for tables inside text.
- [Read inside encoded text](../../pull-out-data/read-inside-encoded-text/) for base64 and tokens.
- [The spectral axis](../../../reference/axes/spectral/) for the counts, and for binary files.

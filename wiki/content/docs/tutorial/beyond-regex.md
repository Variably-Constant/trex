---
title: More pattern tools
linkTitle: More pattern tools
weight: 50
---

This chapter has more forms of patterns, for example for the end of a line, for the text around a match, and for the characters of a
word. The sections do not depend on each other, so read the ones that you need. The
[reference](../../reference/pattern-syntax/) lists all forms.

## The start and the end of a line

This is the log of a program that makes a backup every night:

```console
$ cat backup.log
02:00:00 backup of /srv/shop started
02:00:41 backup of /srv/shop done
02:01:00 backup of /srv/mail started
02:01:12 copy failed, trying again
02:01:55 backup of /srv/mail done
02:02:00 backup of /srv/wiki started
02:02:09 copy failed, trying again
02:02:31 backup of /srv/wiki failed
```

Which backup failed? The word `failed` alone finds too much, because the program also prints it before it copies a file again. In the
second pattern, `$` is the place before the last token of a line:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex failed backup.log
02:01:12 copy failed, trying again
02:02:09 copy failed, trying again
02:02:31 backup of /srv/wiki failed
$ trex '$ "failed"' backup.log
02:02:31 backup of /srv/wiki failed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "02:02:00 backup of /srv/wiki started
02:02:09 copy failed, trying again
02:02:31 backup of /srv/wiki failed
";
let lines = |pattern: &str| -> Vec<&str> {
    let pattern = trex::parse(pattern).expect("a valid pattern");
    log.lines().filter(|line| trex::is_match(&pattern, line.as_bytes())).collect()
};
assert_eq!(lines(r#""failed""#), ["02:02:09 copy failed, trying again", "02:02:31 backup of /srv/wiki failed"]);
assert_eq!(lines(r#"$ "failed""#), ["02:02:31 backup of /srv/wiki failed"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> log = open("backup.log").read()
>>> for line in trex.Pattern('"failed"').grep(log):
...     print(line.text)
02:01:12 copy failed, trying again
02:02:09 copy failed, trying again
02:02:31 backup of /srv/wiki failed
>>> for line in trex.Pattern('$ "failed"').grep(log):
...     print(line.text)
02:02:31 backup of /srv/wiki failed
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./backup.log | Where-Object { Test-TrexMatch '"failed"' $_ }
02:01:12 copy failed, trying again
02:02:09 copy failed, trying again
02:02:31 backup of /srv/wiki failed

PS> Get-Content -Path ./backup.log | Where-Object { Test-TrexMatch '$ "failed"' $_ }
02:02:31 backup of /srv/wiki failed
```
{{< /tab >}}
{{< /tabs >}}

`^` is the place before the first token of a line. [Positions](../../reference/pattern-syntax/positions/) lists the others, such as
the start of the whole text.

## Text before and after a match

Which folders have a complete backup? `~(A)` checks the text after a place. This text must match A, but it does not become a part of
the result:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o '\L ~("done")' backup.log
/srv/shop
/srv/mail
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "02:00:00 backup of /srv/shop started
02:00:41 backup of /srv/shop done
02:02:00 backup of /srv/wiki started
02:02:31 backup of /srv/wiki failed
";
let complete = trex::parse(r#"\L ~("done")"#).expect("a valid pattern");
let folders: Vec<&str> = trex::scan(&complete, log.as_bytes()).iter().map(|found| &log[found.range()]).collect();
assert_eq!(folders, ["/srv/shop"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [found.text for found in trex.Pattern(r'\L ~("done")').scan(log)]
['/srv/shop', '/srv/mail']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\L ~("done")' -Path ./backup.log -Raw
/srv/shop
/srv/mail
```
{{< /tab >}}
{{< /tabs >}}

With `!` in front, the text must not match. The next pattern finds a backup without an end. It saves a folder that has the word
`started` after it, and then checks that the same folder with the word `done` does not follow in the next 40 tokens:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\L:folder "started" !~>40(=folder "done")' backup.log --format '${folder}'
/srv/wiki
```

The end of a backup is in a later line. `trex scan` compares the whole file, so it can find that line. The default command compares
each line alone.
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"02:01:00 backup of /srv/mail started
02:01:12 copy failed, trying again
02:01:55 backup of /srv/mail done
02:02:00 backup of /srv/wiki started
02:02:09 copy failed, trying again
02:02:31 backup of /srv/wiki failed
";
let open = trex::parse(r#"\L:folder "started" !~>40(=folder "done")"#).expect("a valid pattern");
let matches = trex::captures(&open, log, &trex::scan(&open, log));
assert_eq!(matches.len(), 1);
assert_eq!(matches[0].group("folder", log), Some(&b"/srv/wiki"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> open_backup = trex.Pattern(r'\L:folder "started" !~>40(=folder "done")')
>>> [found["folder"] for found in open_backup.scan(log)]
['/srv/wiki']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Select-TrexMatch '\L:folder "started" !~>40(=folder "done")' -Path ./backup.log).Captures.folder
/srv/wiki
```
{{< /tab >}}
{{< /tabs >}}

| Condition | The match continues only if |
|---|---|
| `~(A)` | A follows directly. |
| `~>40(A)` | A starts at one of the next 40 tokens. |
| `~<(A)` | A is directly before this place. |
| `~"text"` | The rest of the text contains `text`. |
| `!~(A)` | A does not follow. Each condition has this opposite. |

[Conditions on the surroundings](../../reference/pattern-syntax/conditions-on-the-surroundings/) shows more examples.

## Names for structures

Some structures are frequent in code and in data, so TREX has names for them:

| Name | Matches |
|---|---|
| `@call` | A name and round brackets, as in `load(4)`. |
| `@block` | Curly brackets with their content. |
| `@list` | Values with commas between them. |
| `@assignment` | A name and `=`. |

This example finds the function calls in a small script:

```console
$ cat cart.js
const items = [12, 40, 7];
if (isEmpty(cart)) { showMessage("The cart is empty."); }
if (hasCoupon(cart)) { applyCoupon(cart.owner, 10); }
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o '@call' cart.js
if (isEmpty(cart))
showMessage("The cart is empty.")
if (hasCoupon(cart))
applyCoupon(cart.owner, 10)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = "const items = [12, 40, 7];
if (isEmpty(cart)) { showMessage(\"The cart is empty.\"); }
if (hasCoupon(cart)) { applyCoupon(cart.owner, 10); }
";
let call = trex::parse("@call").expect("a valid pattern");
let calls: Vec<&str> = trex::scan(&call, code.as_bytes()).iter().map(|found| &code[found.range()]).collect();
assert_eq!(calls[..2], ["if (isEmpty(cart))", "showMessage(\"The cart is empty.\")"]);
assert_eq!(calls[2..], ["if (hasCoupon(cart))", "applyCoupon(cart.owner, 10)"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> code = open("cart.js").read()
>>> for found in trex.Pattern("@call").scan(code):
...     print(found.text)
if (isEmpty(cart))
showMessage("The cart is empty.")
if (hasCoupon(cart))
applyCoupon(cart.owner, 10)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@call' -Path ./cart.js -Raw
if (isEmpty(cart))
showMessage("The cart is empty.")
if (hasCoupon(cart))
applyCoupon(cart.owner, 10)
```
{{< /tab >}}
{{< /tabs >}}

`if (...)` has the form of a call, but it is not one. TREX uses only the signs in the text and has no rules for a programming
language. The next section removes `if` from the result.

## Sets of tokens

A set in square brackets matches one token. `[\W -- "if"]` is any word except `if`, and `\B` is a pair of brackets with its content:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o '[\W -- "if"] \B' cart.js
isEmpty(cart)
showMessage("The cart is empty.")
hasCoupon(cart)
applyCoupon(cart.owner, 10)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = "if (isEmpty(cart)) { showMessage(\"The cart is empty.\"); }\n";
let call = trex::parse(r#"[\W -- "if"] \B"#).expect("a valid pattern");
let calls: Vec<&str> = trex::scan(&call, code.as_bytes()).iter().map(|found| &code[found.range()]).collect();
assert_eq!(calls, ["isEmpty(cart)", "showMessage(\"The cart is empty.\")"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for found in trex.Pattern(r'[\W -- "if"] \B').scan(code):
...     print(found.text)
isEmpty(cart)
showMessage("The cart is empty.")
hasCoupon(cart)
applyCoupon(cart.owner, 10)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '[\W -- "if"] \B' -Path ./cart.js -Raw
isEmpty(cart)
showMessage("The cart is empty.")
hasCoupon(cart)
applyCoupon(cart.owner, 10)
```
{{< /tab >}}
{{< /tabs >}}

| Set | Matches one token that |
|---|---|
| `["ERROR" "WARN"]` | Is `ERROR` or `WARN`. |
| `[^"GET"]` | Is not `GET`. |
| `[\W -- "if"]` | Is a word, but not `if`. |
| `[\W && \h]` | Is a word that has only hex digits. |

A regular expression also uses square brackets. If your pattern is only a set of words, name its kind, or TREX reads it as a regular
expression:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -t -o '["isEmpty" "hasCoupon"]' cart.js
isEmpty
hasCoupon
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = "if (isEmpty(cart)) { showMessage(\"The cart is empty.\"); }\n";
let check = trex::parse(r#"["isEmpty" "hasCoupon"]"#).expect("a valid pattern");
let found = trex::scan(&check, code.as_bytes());
assert_eq!(&code[found[0].range()], "isEmpty");
```

`trex::parse` reads every pattern as a TREX pattern, and `trex::parse_bytes` reads it as a regular expression.
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [found.text for found in trex.Pattern('["isEmpty" "hasCoupon"]', tokens=True).scan(code)]
['isEmpty', 'hasCoupon']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $check = New-TrexPattern '["isEmpty" "hasCoupon"]' -Tokens
PS> Select-TrexMatch $check -Path ./cart.js -Raw
isEmpty
hasCoupon
```
{{< /tab >}}
{{< /tabs >}}

## The characters of a word

Which functions check something? In this script, their names start with `is` or `has`. A regular expression between backticks describes
the characters of one token:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o '`(is|has)[A-Z]\w*`' cart.js
isEmpty
hasCoupon
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = "if (isEmpty(cart)) { showMessage(\"The cart is empty.\"); }
if (hasCoupon(cart)) { applyCoupon(cart.owner, 10); }
";
let check = trex::parse(r"`(is|has)[A-Z]\w*`").expect("a valid pattern");
let names: Vec<&str> = trex::scan(&check, code.as_bytes()).iter().map(|found| &code[found.range()]).collect();
assert_eq!(names, ["isEmpty", "hasCoupon"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [found.text for found in trex.Pattern(r"`(is|has)[A-Z]\w*`").scan(code)]
['isEmpty', 'hasCoupon']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '`(is|has)[A-Z]\w*`' -Path ./cart.js -Raw
isEmpty
hasCoupon
```
{{< /tab >}}
{{< /tabs >}}

The expression must fit the whole token. The word `is` in the message does not fit, because no capital letter follows in it.
[The characters of a token](../../reference/pattern-syntax/characters/) lists the signs.

## The longer choice

`|` takes the first choice that matches. `||` takes the longer one. In a manual, a number can have a unit after it:

```console
$ cat manual.txt
Stop the service and wait 5 minutes.
Copy the files.
Start the service, wait 30 seconds, and check it 3 times.
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o '\N | \N \W' manual.txt
5
30
3
$ trex -o '\N || \N \W' manual.txt
5 minutes
30 seconds
3 times
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let manual = "Start the service, wait 30 seconds, and check it 3 times.";
let find = |pattern: &str| -> Vec<&str> {
    let pattern = trex::parse(pattern).expect("a valid pattern");
    trex::scan(&pattern, manual.as_bytes()).iter().map(|found| &manual[found.range()]).collect()
};
assert_eq!(find(r"\N | \N \W"), ["30", "3"]);
assert_eq!(find(r"\N || \N \W"), ["30 seconds", "3 times"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> manual = open("manual.txt").read()
>>> [found.text for found in trex.Pattern(r"\N | \N \W").scan(manual)]
['5', '30', '3']
>>> [found.text for found in trex.Pattern(r"\N || \N \W").scan(manual)]
['5 minutes', '30 seconds', '3 times']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\N | \N \W' -Path ./manual.txt -Raw
5
30
3

PS> Select-TrexMatch '\N || \N \W' -Path ./manual.txt -Raw
5 minutes
30 seconds
3 times
```
{{< /tab >}}
{{< /tabs >}}

## A regular expression in a pattern

Which hosts needed more than one second for a reply?

```console
$ cat ping.log
08:00 web-1.shop.example 12ms
08:00 db-1.shop.example 1400ms
08:01 web-2.shop.example 9ms
08:01 db-1.shop.example 1650ms
```

A host name such as `db-1.shop.example` consists of several tokens, because it contains `-` and `.`. Describe it by its characters:
`(?bytes:A)` is a regular expression A as one part of a TREX pattern. The other part compares the duration by its value:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '(?bytes:[\w.-]+):host \R{>1s}:took' ping.log --format '${host} needed ${took}'
db-1.shop.example needed 1400ms
db-1.shop.example needed 1650ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"08:00 web-1.shop.example 12ms
08:00 db-1.shop.example 1400ms
";
let slow = trex::parse(r"(?bytes:[\w.-]+):host \R{>1s}:took").expect("a valid pattern");
let matches = trex::captures(&slow, log, &trex::scan(&slow, log));
assert_eq!(matches[0].group("host", log), Some(&b"db-1.shop.example"[..]));
assert_eq!(matches[0].group("took", log), Some(&b"1400ms"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> replies = open("ping.log").read()
>>> for found in trex.Pattern(r"(?bytes:[\w.-]+):host \R{>1s}:took").scan(replies):
...     print(found["host"], "needed", found["took"])
db-1.shop.example needed 1400ms
db-1.shop.example needed 1650ms
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '(?bytes:[\w.-]+):host \R{>1s}:took' -Path ./ping.log -Format '${host} needed ${took}'
db-1.shop.example needed 1400ms
db-1.shop.example needed 1650ms
```
{{< /tab >}}
{{< /tabs >}}

This table helps you to choose:

| You search for | Use |
|---|---|
| Certain characters, also inside a word | A regular expression. |
| A value, a pair of brackets or a saved name | A TREX pattern. |
| Both in one match | A TREX pattern with `(?bytes:A)`. |

## Try it

The backup program copied some files again. At which times? Print only the time of each of these lines:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o '^ \T ~("copy")' backup.log
02:01:12
02:02:09
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "02:02:00 backup of /srv/wiki started
02:02:09 copy failed, trying again
02:02:31 backup of /srv/wiki failed
";
let again = trex::parse(r#"^ \T ~("copy")"#).expect("a valid pattern");
let found = trex::scan(&again, log.as_bytes());
assert_eq!(&log[found[0].range()], "02:02:09");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [found.text for found in trex.Pattern(r'^ \T ~("copy")').scan(log)]
['02:01:12', '02:02:09']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '^ \T ~("copy")' -Path ./backup.log -Raw
02:01:12
02:02:09
```
{{< /tab >}}
{{< /tabs >}}

In the [next chapter](../your-own-atoms/), you give names to the values in your own files.

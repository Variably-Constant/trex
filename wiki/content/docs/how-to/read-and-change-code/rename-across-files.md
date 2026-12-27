---
title: Rename across files
linkTitle: Rename across files
weight: 3
aliases:
  - /docs/how-to/rename-matches/
---

The function `get_price` gets a new name, `fetch_price`, in every file of a project. This guide shows all the
changes first and then writes them with one command. It also changes the order of the arguments in a call, and
moves a list of servers to another network.

## The files

```console
$ cat shop/cart.py
import prices

def total(cart):
    return sum(prices.get_price(item.id, "EUR") for item in cart)

def offers():
    return prices.get_price_list("EUR")
$ cat shop/invoice.py
import prices

def invoice(order):
    amount = prices.get_price(order.id, "EUR")
    return f"Total: {amount}"
$ cat shop/README.md
Call `get_price(id, currency)` for one price.
```

`get_price_list` is a different function, and it must keep its name.

## Replacing plain text changes too much

"Replace all" in an editor replaces the text `get_price` everywhere, and `get_price_list` becomes
`fetch_price_list`. This search lists the names that have the text in them:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o 'get_price\w*' shop/
shop/README.md:get_price
shop/cart.py:get_price
shop/cart.py:get_price_list
shop/invoice.py:get_price
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = r#"import prices

def total(cart):
    return sum(prices.get_price(item.id, "EUR") for item in cart)

def offers():
    return prices.get_price_list("EUR")
"#;
let names = trex::parse_bytes(r"get_price\w*").expect("valid pattern");
let found: Vec<&str> = trex::scan(&names, code.as_bytes()).iter().map(|s| &code[s.range()]).collect();
assert_eq!(found, ["get_price", "get_price_list"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import pathlib, trex
>>> names = trex.Pattern(r"get_price\w*")
>>> for path in sorted(pathlib.Path("shop").iterdir(), key=lambda path: path.name):
...     print(path.name, [m.text for m in names.scan(path.read_text())])
README.md ['get_price']
cart.py ['get_price', 'get_price_list']
invoice.py ['get_price']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch 'get_price\w*' -Path ./shop | ForEach-Object { "$(Split-Path -Leaf $_.Path) $($_.Text)" }
README.md get_price
cart.py get_price
cart.py get_price_list
invoice.py get_price
```
{{< /tab >}}
{{< /tabs >}}

## Show the changes first

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite '"get_price"' fetch_price shop/ --dry-run
--- shop/README.md
+++ shop/README.md
@@ -1,1 +1,1 @@
-Call `get_price(id, currency)` for one price.
+Call `fetch_price(id, currency)` for one price.
--- shop/cart.py
+++ shop/cart.py
@@ -1,7 +1,7 @@
 import prices

 def total(cart):
-    return sum(prices.get_price(item.id, "EUR") for item in cart)
+    return sum(prices.fetch_price(item.id, "EUR") for item in cart)

 def offers():
     return prices.get_price_list("EUR")
--- shop/invoice.py
+++ shop/invoice.py
@@ -1,5 +1,5 @@
 import prices

 def invoice(order):
-    amount = prices.get_price(order.id, "EUR")
+    amount = prices.fetch_price(order.id, "EUR")
     return f"Total: {amount}"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = r#"import prices

def invoice(order):
    amount = prices.get_price(order.id, "EUR")
    return f"Total: {amount}"
"#;
let old = trex::parse(r#""get_price""#).expect("valid pattern");
let new = trex::Template::parse("fetch_price", &old.capture_names()).expect("valid template");
let edits = trex::rewrite::edits(&old, &new, code.as_bytes());
let diff = trex::files::unified_diff("shop/invoice.py", code.as_bytes(), &edits, 0);
assert!(diff.contains("-    amount = prices.get_price(order.id, \"EUR\")\n"));
assert!(diff.contains("+    amount = prices.fetch_price(order.id, \"EUR\")\n"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> rename = trex.Pattern('"get_price"')
>>> print(rename.diff("fetch_price", "shop/invoice.py"), end="")
--- shop/invoice.py
+++ shop/invoice.py
@@ -1,5 +1,5 @@
 import prices
<BLANKLINE>
 def invoice(order):
-    amount = prices.get_price(order.id, "EUR")
+    amount = prices.fetch_price(order.id, "EUR")
     return f"Total: {amount}"
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Edit-TrexText '"get_price"' fetch_price -Path ./shop/invoice.py -Diff
--- C:\Temp\demo\shop\invoice.py
+++ C:\Temp\demo\shop\invoice.py
@@ -1,5 +1,5 @@
 import prices

 def invoice(order):
-    amount = prices.get_price(order.id, "EUR")
+    amount = prices.fetch_price(order.id, "EUR")
     return f"Total: {amount}"
```
{{< /tab >}}
{{< /tabs >}}

This format is called a diff. A line with `-` is the old line, and a line with `+` is the new one. The other
lines do not change.

| Part | What it does here |
|---|---|
| `"get_price"` | Matches the whole word `get_price`. The word `get_price_list` is not equal to it. |
| `fetch_price` | Is the new text. |
| `shop/` | Is the folder. Hidden files and files listed in `.gitignore` are left out. |
| `--dry-run` | Prints the changes and writes nothing. |

## Write the changes

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite '"get_price"' fetch_price shop/ --in-place
shop/README.md: 1 replacement
shop/cart.py: 1 replacement
shop/invoice.py: 1 replacement
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
use trex::files::{ReadAs, WalkOptions, collect, read_source, written};

let folder = std::env::temp_dir().join(format!("trex-rename-{}", std::process::id()));
std::fs::create_dir_all(folder.join("shop")).expect("a folder");
std::fs::write(folder.join("shop/README.md"), "Call `get_price(id, currency)` for one price.\n").expect("a file");
std::env::set_current_dir(&folder).expect("the folder opens");

let old = trex::parse(r#""get_price""#).expect("valid pattern");
let new = trex::Template::parse("fetch_price", &old.capture_names()).expect("valid template");
let (files, _) = collect(&["shop/".to_string()], &WalkOptions::default());
for file in &files {
    let raw = read_source(file).expect("a readable file");
    let edits = trex::rewrite::edits(&old, &new, &trex::encoding::text_of(&raw));
    if !edits.is_empty() {
        std::fs::write(file.name(), written(&raw, &edits, ReadAs::Decoded)).expect("written");
    }
}
let text = std::fs::read_to_string("shop/README.md").expect("readable");
assert_eq!(text, "Call `fetch_price(id, currency)` for one price.\n");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> rename.rewrite_file("fetch_price", "shop/")
3
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Edit-TrexText '"get_price"' fetch_price -Path ./shop -InPlace
PS> Get-Content -Path ./shop/README.md
Call `fetch_price(id, currency)` for one price.
```
{{< /tab >}}
{{< /tabs >}}

TREX does not keep a copy of the old files. Commit your work to version control before you use `--in-place`.

To decide for each change, use `--interactive`, or `-Interactive` in PowerShell. TREX prints one change and
waits for a letter: `y` accepts the change, `n` skips it, `a` accepts all the others, and `q` stops without
writing anything.

## Use parts of the old text in the new text

In the new function, the currency is the first argument. Save each argument under a name, and write the names
in the new text:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite '"get_price" \B( (.*):id "," (.*?):currency )' 'fetch_price(${currency}, ${id})' --text 'get_price(item.id, "EUR")'
fetch_price("EUR", item.id)

$ trex rewrite '"get_price" \B( (.*):id "," (.*?):currency )' 'fetch_price(${currency}, ${id})' --text 'get_price(find(cart, 7), "EUR")'
fetch_price("EUR", find(cart, 7))
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let call = trex::parse(r#""get_price" \B( (.*):id "," (.*?):currency )"#).expect("valid pattern");
let new = trex::Template::parse("fetch_price(${currency}, ${id})", &call.capture_names()).expect("valid template");
assert_eq!(trex::rewrite(&call, &new, br#"get_price(item.id, "EUR")"#), br#"fetch_price("EUR", item.id)"#);
assert_eq!(trex::rewrite(&call, &new, br#"get_price(find(cart, 7), "EUR")"#), br#"fetch_price("EUR", find(cart, 7))"#);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> call = trex.Pattern(r'"get_price" \B( (.*):id "," (.*?):currency )')
>>> for old in ['get_price(item.id, "EUR")', 'get_price(find(cart, 7), "EUR")']:
...     print(call.rewrite("fetch_price(${currency}, ${id})", old))
fetch_price("EUR", item.id)
fetch_price("EUR", find(cart, 7))
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $calls = 'get_price(item.id, "EUR")', 'get_price(find(cart, 7), "EUR")'
PS> $calls | Edit-TrexText '"get_price" \B( (.*):id "," (.*?):currency )' 'fetch_price(${currency}, ${id})'
fetch_price("EUR", item.id)
fetch_price("EUR", find(cart, 7))
```
{{< /tab >}}
{{< /tabs >}}

`(.*):id` matches as much text as possible, so it ends at the last comma. In the second call, the comma inside
`find(cart, 7)` therefore belongs to the first argument.

These are the forms you can use in the new text:

| Form | What it writes |
|---|---|
| `${id}` | The text saved as `id`. |
| `${0}` | The whole match. |
| `${id:upper}` | The saved text in capital letters. `lower` writes small letters. |
| `${id:first3}` | The first three characters. `last3` writes the last three. |
| `${ip:octet4}` | The fourth number of an IPv4 address. |
| `${url:host}` | The host of a web address. |
| `$$` | A dollar sign. |

## A second example: servers in another network

The servers move from the network `10.0.1.x` to `10.0.2.x`. The last number of each address stays the same:

```console
$ cat net/hosts.txt
10.0.1.7   web
10.0.1.21  app
10.0.3.2   mail
# agent version 10.0.1
$ cat net/web.conf
listen 10.0.1.7:80
server 10.0.1.21:8080
server 10.0.10.5:8080
log 110.0.1.9
```

Replacing the text `10.0.1` also changes `10.0.10.5`, `110.0.1.9` and the version number. This pattern matches
only the addresses of that network:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite '\I{in:10.0.1.0/24}:ip' '10.0.2.${ip:octet4}' net/ --dry-run
--- net/hosts.txt
+++ net/hosts.txt
@@ -1,4 +1,4 @@
-10.0.1.7   web
-10.0.1.21  app
+10.0.2.7   web
+10.0.2.21  app
 10.0.3.2   mail
 # agent version 10.0.1
--- net/web.conf
+++ net/web.conf
@@ -1,4 +1,4 @@
-listen 10.0.1.7:80
-server 10.0.1.21:8080
+listen 10.0.2.7:80
+server 10.0.2.21:8080
 server 10.0.10.5:8080
 log 110.0.1.9
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let hosts = "10.0.1.7   web
10.0.1.21  app
10.0.3.2   mail
# agent version 10.0.1
";
let old = trex::parse(r"\I{in:10.0.1.0/24}:ip").expect("valid pattern");
let new = trex::Template::parse("10.0.2.${ip:octet4}", &old.capture_names()).expect("valid template");
let moved = String::from_utf8(trex::rewrite(&old, &new, hosts.as_bytes())).expect("text");
assert!(moved.starts_with("10.0.2.7   web\n10.0.2.21  app\n10.0.3.2   mail\n"));
assert!(moved.contains("version 10.0.1"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> move = trex.Pattern(r"\I{in:10.0.1.0/24}:ip")
>>> print(move.rewrite("10.0.2.${ip:octet4}", open("net/hosts.txt").read()), end="")
10.0.2.7   web
10.0.2.21  app
10.0.3.2   mail
# agent version 10.0.1
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./net/hosts.txt | Edit-TrexText '\I{in:10.0.1.0/24}:ip' '10.0.2.${ip:octet4}'
10.0.2.7   web
10.0.2.21  app
10.0.3.2   mail
# agent version 10.0.1
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `\I` | Matches an IP address. |
| `{in:10.0.1.0/24}` | Takes only the addresses from `10.0.1.0` to `10.0.1.255`. |
| `:ip` | Saves the address under the name `ip`. |
| `${ip:octet4}` | Writes the fourth number of the address. |

## Calculate the new text

A program needs every time in milliseconds, and its settings use several units:

```console
$ cat timeouts.ini
connect = 2s
read = 1500ms
session = 5m
```

A template cannot convert units. In Rust, Python and PowerShell, a function can return the new text:

{{< tabs >}}
{{< tab name="Rust" >}}
```rust
use trex::typed::TypedValue;

let settings = "connect = 2s
read = 1500ms
session = 5m
";
let time = trex::parse(r"\R:t").expect("valid pattern");
let out = trex::rewrite_with(&time, settings.as_bytes(), |m| match m.value("t") {
    Some(TypedValue::Num(ns)) => format!("{}ms", ns.as_f64().expect("a number") / 1e6),
    _ => m.text().to_string(),
});
assert_eq!(out, b"connect = 2000ms\nread = 1500ms\nsession = 300000ms\n");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> time = trex.Pattern(r"\R:t")
>>> print(time.rewrite(lambda m: f'{m.value("t", unit="ms")}ms', open("timeouts.ini").read()), end="")
connect = 2000ms
read = 1500ms
session = 300000ms
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./timeouts.ini | Edit-TrexText '\R:t' -ScriptBlock { '{0}ms' -f $_.Groups[0].Value.TotalMilliseconds }
connect = 2000ms
read = 1500ms
session = 300000ms
```
{{< /tab >}}
{{< /tabs >}}

## Common mistakes

### Nothing changes

For TREX, a name is one token. `price_list` is only a part of the name `get_price_list`, so this command changes
nothing and prints a message:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite price_list tariffs shop/ --dry-run
trex rewrite: no match in 3 files, so nothing is changed
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let part = trex::parse("price_list").expect("valid pattern");
assert!(trex::scan(&part, br#"return prices.get_price_list("EUR")"#).is_empty());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern("price_list", tokens=True).rewrite_file("tariffs", "shop/")
0
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Edit-TrexText price_list tariffs -Path ./shop -Diff
```

The command writes a warning: `no match in 3 files, so nothing is changed`.
{{< /tab >}}
{{< /tabs >}}

Write the whole name. A regular expression also finds a part of a name, and `trex rewrite` needs the option `--bytes`
for one.

### A name inside quotes does not change

For TREX, `"get_price failed"` is one token, so it does not find the word inside. A regular expression also finds
text in quotes. `trex rewrite` needs the option `--bytes` for it:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite '\bget_price\b' fetch_price --text 'log("get_price failed")' --bytes
log("fetch_price failed")
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let old = trex::parse_bytes(r"\bget_price\b").expect("valid pattern");
let new = trex::Template::parse("fetch_price", &old.capture_names()).expect("valid template");
assert_eq!(trex::rewrite(&old, &new, br#"log("get_price failed")"#), br#"log("fetch_price failed")"#);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> print(trex.Pattern(r"\bget_price\b").rewrite("fetch_price", 'log("get_price failed")'))
log("fetch_price failed")
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> 'log("get_price failed")' | Edit-TrexText '\bget_price\b' fetch_price
log("fetch_price failed")
```
{{< /tab >}}
{{< /tabs >}}

## Next steps

- [Match calls and brackets](../match-calls-and-brackets/) finds the calls that need a change.
- [Check files with rules](../check-files-with-rules/) reports each new use of the old name.
- [Rewriting](../../../reference/rewriting/) lists every option.

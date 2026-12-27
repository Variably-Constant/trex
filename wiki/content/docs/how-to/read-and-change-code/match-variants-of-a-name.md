---
title: Match different spellings of a name
linkTitle: Different spellings of a name
weight: 2
aliases:
  - /docs/how-to/match-up-to-a-symmetry/
---

The number of a user has five names in this project: `user_id` in the database, `userId` in JavaScript,
`UserId` in C#, `USER_ID` in the settings and `user-id` in web addresses. This guide finds all five with one
search. It also finds two names that differ only in a capital letter, which is a common bug in JavaScript.

## The files

```console
$ cat app/schema.sql
CREATE TABLE orders (id INTEGER, user_id INTEGER, total NUMERIC);
$ cat app/client.js
const url = `/orders?user-id=${order.userId}`;
if (!order.userId) throw new Error("no user");
$ cat app/Order.cs
public int UserId { get; set; }
public string UserIdentity { get; set; }
$ cat app/deploy.env
DEFAULT_ORDER=7
USER_ID=1042
```

`UserIdentity` in `Order.cs` is a different name, and the search must not find it.

## One spelling finds one file

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex user_id app/
app/schema.sql:CREATE TABLE orders (id INTEGER, user_id INTEGER, total NUMERIC);

$ trex -i user_id app/
app/deploy.env:USER_ID=1042
app/schema.sql:CREATE TABLE orders (id INTEGER, user_id INTEGER, total NUMERIC);
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let lines = ["id INTEGER, user_id INTEGER", "const id = order.userId;", "public int UserId;", "USER_ID=1042"];
let count = |pattern: &str| {
    let name = trex::parse_bytes(pattern).expect("valid pattern");
    lines.iter().filter(|line| trex::is_match(&name, line.as_bytes())).count()
};
assert_eq!((count("user_id"), count("(?i)user_id")), (1, 2));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import pathlib, trex
>>> for spelling in ["user_id", "(?i)user_id"]:
...     found = trex.Pattern(spelling, bytes=True).grep(path="app/")
...     print([pathlib.PurePath(line.path).name for line in found])
['schema.sql']
['deploy.env', 'schema.sql']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> foreach ($spelling in 'user_id', '(?i)user_id') {
>>     "$(Select-TrexMatch $spelling -Path ./app -Bytes -FilesWithMatches | Split-Path -Leaf)"
>> }
schema.sql
deploy.env schema.sql
```
{{< /tab >}}
{{< /tabs >}}

With `-i`, TREX ignores capital letters, and the search also finds `USER_ID`. The other three names have no
underscore, so they are still missing.

## Find every spelling

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -i -w 'user[-_]?id' app/
app/Order.cs:public int UserId { get; set; }
app/client.js:const url = `/orders?user-id=${order.userId}`;
app/client.js:if (!order.userId) throw new Error("no user");
app/deploy.env:USER_ID=1042
app/schema.sql:CREATE TABLE orders (id INTEGER, user_id INTEGER, total NUMERIC);
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let lines = [
    "CREATE TABLE orders (id INTEGER, user_id INTEGER, total NUMERIC);",
    "const url = `/orders?user-id=${order.userId}`;",
    "public int UserId { get; set; }",
    "public string UserIdentity { get; set; }",
    "USER_ID=1042",
];
let name = trex::pattern_reading::read(r"(?i)\buser[-_]?id\b", None).expect("valid pattern").pattern;
let counts: Vec<usize> = lines.iter().map(|line| trex::scan(&name, line.as_bytes()).len()).collect();
assert_eq!(counts, [1, 2, 1, 0, 1]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> name = trex.Pattern(r"(?i)\buser[-_]?id\b")
>>> for path in sorted(pathlib.Path("app").iterdir(), key=lambda path: path.name):
...     for m in name.scan(path.read_text()):
...         print(path.name, m.text)
Order.cs UserId
client.js user-id
client.js userId
client.js userId
deploy.env USER_ID
schema.sql user_id
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '(?i)\buser[-_]?id\b' -Path ./app | ForEach-Object { "$(Split-Path -Leaf $_.Path) line $($_.LineNumber): $($_.Text)" }
Order.cs line 1: UserId
client.js line 1: user-id
client.js line 1: userId
client.js line 2: userId
deploy.env line 2: USER_ID
schema.sql line 1: user_id
```
{{< /tab >}}
{{< /tabs >}}

This is a regular expression. The default command takes it in the same way as a TREX pattern.

| Part | What it does here |
|---|---|
| `-i` | Ignores capital letters. In the other languages, `(?i)` at the start does this. |
| `-w` | Finds whole words only, so `UserIdentity` is left out. In the other languages, `\b` marks the edge of a word. |
| `user` and `id` | Are the two parts of the name. |
| `[-_]?` | Allows a dash, an underscore or nothing between them. |

For a name with three parts, write `[-_]?` twice: `'order[-_]?item[-_]?count'`.

## Ignore capital letters in one part of a pattern

`-i` applies to the whole pattern. In SQL, words such as `select` can be written in any case, but the name
of a table is often exact. This search finds the queries that read every column of the table `Orders`:

```console
$ cat queries.sql
SELECT * FROM Orders;
select id, total from Orders where total > 5;
Select * From orders;
select * from Orders where paid = 0;
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n '(?orbit:case "select" "*" "from") "Orders"' queries.sql
1:SELECT * FROM Orders;
4:select * from Orders where paid = 0;
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let queries = "SELECT * FROM Orders;
select id, total from Orders where total > 5;
Select * From orders;
select * from Orders where paid = 0;
";
let every = trex::parse(r#"(?orbit:case "select" "*" "from") "Orders""#).expect("valid pattern");
let numbers: Vec<usize> = (1..).zip(queries.lines()).filter(|(_, line)| trex::is_match(&every, line.as_bytes())).map(|(n, _)| n).collect();
assert_eq!(numbers, [1, 4]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> every = trex.Pattern('(?orbit:case "select" "*" "from") "Orders"')
>>> for line in every.grep(path="queries.sql"):
...     print(line.number, line.text)
1 SELECT * FROM Orders;
4 select * from Orders where paid = 0;
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '(?orbit:case "select" "*" "from") "Orders"' -Path ./queries.sql | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         1 SELECT * FROM Orders
         4 select * from Orders
```
{{< /tab >}}
{{< /tabs >}}

The words inside `(?orbit:case ...)` match in any case. `"Orders"` is outside, so line 3 with the table
`orders` is not found. An orbit is a set of texts that count as the same.

## A second example: names that differ in one capital letter

JavaScript reports no error for `order.userid` when the property is called `userId`. The value is
`undefined`, and this function always returns 0:

```console
$ cat cart.js
function total(order) {
  const userId = order.userId;
  if (!order.userid) return 0;
  const lineItems = order.lineItems;
  return lineItems.length * order.unitPrice;
}
```

The two spellings are on different lines, so this search needs `trex scan`, which compares the pattern with
the whole file:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W:name .*? !~(=name) (=case name):other' cart.js --format 'line ${line}: ${name} and ${other}'
line 2: userId and userid
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = "function total(order) {
  const userId = order.userId;
  if (!order.userid) return 0;
  const lineItems = order.lineItems;
  return lineItems.length * order.unitPrice;
}
";
let pair = trex::parse(r"\W:name .*? !~(=name) (=case name):other").expect("valid pattern");
let found = trex::scan(&pair, code.as_bytes());
let m = &trex::captures(&pair, code.as_bytes(), &found)[0];
assert_eq!(m.group("name", code.as_bytes()), Some(&b"userId"[..]));
assert_eq!(m.group("other", code.as_bytes()), Some(&b"userid"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> pair = trex.Pattern(r"\W:name .*? !~(=name) (=case name):other")
>>> [(m["name"], m["other"]) for m in pair.scan(open("cart.js").read())]
[('userId', 'userid')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\W:name .*? !~(=name) (=case name):other' -Path ./cart.js -Format 'line ${line}: ${name} and ${other}'
line 2: userId and userid
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `\W:name` | Saves a word under the name `name`. |
| `.*?` | Skips the text up to the next part. |
| `!~(=name)` | Leaves out the words that are exactly the same. |
| `(=case name):other` | Finds the same word with other capital letters, and saves it as `other`. |

The words `function`, `total` and `order` have no such partner in the file. `userId` in line 2 has one:
`userid` in line 3. A pair can also be correct, such as a class `Order` and a variable `order`.

## Compare other kinds of values

| Comparison | The two values are the same when |
|---|---|
| `=name` | Every character is equal. |
| `=case name` | Only capital letters differ. |
| `=fold name` | Only capital letters and accents differ, such as `Café` and `cafe`. |
| `=path name` | They are one path, written with `\` or with `/`. |
| `=url name` | They are one web address. The case of the host and the default port make no difference. |
| `=ip name` | They are one IP address, such as `2001:db8::1` and `2001:DB8:0:0:0:0:0:1`. |
| `=time name` | They are the same moment, also in two time zones. |
| `=numeric name` | They are one number, such as `1000` and `1e3`. |
| `=notation name` | They are one symbol, such as `theta`, `\theta` and `θ`. |

For example, this list has two redirects to their own address. A browser that opens one of them never gets a
page:

```console
$ cat redirects.txt
http://shop.example.com/old -> http://shop.example.com/new
http://shop.example.com/cart -> http://shop.example.com/cart
http://Shop.example.com:80/help -> http://shop.example.com/help
http://shop.example.com/faq -> http://shop.example.com/FAQ
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n '\U:from "->" =url from' redirects.txt
2:http://shop.example.com/cart -> http://shop.example.com/cart
3:http://Shop.example.com:80/help -> http://shop.example.com/help
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let redirects = "http://shop.example.com/old -> http://shop.example.com/new
http://shop.example.com/cart -> http://shop.example.com/cart
http://Shop.example.com:80/help -> http://shop.example.com/help
http://shop.example.com/faq -> http://shop.example.com/FAQ
";
let same = trex::parse(r#"\U:from "->" =url from"#).expect("valid pattern");
let numbers: Vec<usize> = (1..).zip(redirects.lines()).filter(|(_, line)| trex::is_match(&same, line.as_bytes())).map(|(n, _)| n).collect();
assert_eq!(numbers, [2, 3]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> same = trex.Pattern(r'\U:from "->" =url from')
>>> for line in same.grep(path="redirects.txt"):
...     print(line.number, line.text)
2 http://shop.example.com/cart -> http://shop.example.com/cart
3 http://Shop.example.com:80/help -> http://shop.example.com/help
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\U:from "->" =url from' -Path ./redirects.txt | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         2 http://shop.example.com/cart -> http://shop.example.com/cart
         3 http://Shop.example.com:80/help -> http://shop.example.com/help
```
{{< /tab >}}
{{< /tabs >}}

In line 3, port 80 is the default port of `http`. In line 4, `faq` and `FAQ` are two different pages.

## Common mistakes

### A text in quotes has other spaces

`"select *"` is exactly this text, with one space. The query below has two. Put each word in its own quotes, and TREX
ignores the spaces between them:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"select *"' --text 'select  * from Orders'
no match
$ trex scan '"select" "*"' --text 'select  * from Orders'
[0..9] "select  *"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let query = b"select  * from Orders";
let one_text = trex::parse(r#""select *""#).expect("valid pattern");
let two_words = trex::parse(r#""select" "*""#).expect("valid pattern");
assert!(!trex::is_match(&one_text, query));
assert!(trex::is_match(&two_words, query));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> query = "select  * from Orders"
>>> [trex.Pattern(pattern).is_match(query) for pattern in ['"select *"', '"select" "*"']]
[False, True]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> foreach ($pattern in '"select *"', '"select" "*"') { Test-TrexMatch $pattern 'select  * from Orders' }
False
True
```
{{< /tab >}}
{{< /tabs >}}

### `notation` does not find `userId`

The comparison `notation` is for symbols such as `θ`. It does not connect `user_id` with `userId`. Use the
regular expression from the start of this guide.

## Next steps

- [Rename across files](../rename-across-files/) changes a name after you find it.
- [Extract fields](../../pull-out-data/extract-fields/) explains saved names.
- [The orbit axis](../../../reference/axes/orbit/) lists every comparison.

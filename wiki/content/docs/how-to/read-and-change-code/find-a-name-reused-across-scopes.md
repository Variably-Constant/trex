---
title: Find a name that hides another one
linkTitle: Names that hide another
weight: 6
aliases:
  - /docs/how-to/find-a-name-reused-across-scopes/
---

A function calculates a sum and always returns 0. Its loop declares a second variable with the same name, so the
program adds to the wrong one. This is called shadowing: the inner name hides the outer name. This guide finds
such pairs without the name of the variable, and uses the same pattern on the settings of a web server.

## The code

```console
$ cat cart.js
function sum(items) {
  let total = 0;
  for (const item of items) {
    let total = item.price * item.count;
    if (item.taxed) {
      total = total * 1.19;
    }
  }
  return total;
}

function count(items) {
  let total = 0;
  for (const item of items) {
    total = total + item.count;
  }
  return total;
}
```

In `sum`, line 4 has a second `let total`. It belongs to the loop, and `return total` in line 9 returns the first
one, which is still 0. The function `count` is correct.

## A search for the name is not enough

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n '"let" "total"' cart.js
2:  let total = 0;
4:    let total = item.price * item.count;
13:  let total = 0;
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = "function sum(items) {
  let total = 0;
  for (const item of items) {
    let total = item.price * item.count;
    if (item.taxed) {
      total = total * 1.19;
    }
  }
  return total;
}

function count(items) {
  let total = 0;
  for (const item of items) {
    total = total + item.count;
  }
  return total;
}
";
let declaration = trex::parse(r#""let" "total""#).expect("valid pattern");
let numbers: Vec<usize> = (1..).zip(code.lines()).filter(|(_, line)| trex::is_match(&declaration, line.as_bytes())).map(|(n, _)| n).collect();
assert_eq!(numbers, [2, 4, 13]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for line in trex.Pattern('"let" "total"').grep(path="cart.js"):
...     print(line.number, line.text)
2   let total = 0;
4     let total = item.price * item.count;
13   let total = 0;
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"let" "total"' -Path ./cart.js | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         2 let total
         4 let total
        13 let total
```
{{< /tab >}}
{{< /tabs >}}

This finds all three declarations. It does not show that line 4 is inside the same function as line 2 and that
line 13 is not. You also need to know the name before you can search for it.

## Find every hidden name

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"let" \W:name (\B{.*} | [^}])*? \B{ .*? "let" =name .* }' cart.js --format 'line ${line}: ${name} is declared again in an inner block'
line 2: total is declared again in an inner block
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = "function sum(items) {
  let total = 0;
  for (const item of items) {
    let total = item.price * item.count;
    if (item.taxed) {
      total = total * 1.19;
    }
  }
  return total;
}

function count(items) {
  let total = 0;
  for (const item of items) {
    total = total + item.count;
  }
  return total;
}
";
let hidden = trex::parse(r#""let" \W:name (\B{.*} | [^}])*? \B{ .*? "let" =name .* }"#).expect("valid pattern");
let found = trex::scan(&hidden, code.as_bytes());
let lines = trex::files::LineIndex::new(code.as_bytes());
assert_eq!(found.len(), 1);
assert_eq!(lines.line_of(found[0].range().start) + 1, 2);
let m = &trex::captures(&hidden, code.as_bytes(), &found)[0];
assert_eq!(m.group("name", code.as_bytes()), Some(&b"total"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> code = open("cart.js").read()
>>> hidden = trex.Pattern(r'"let" \W:name (\B{.*} | [^}])*? \B{ .*? "let" =name .* }')
>>> for m in hidden.scan(code):
...     print("line", code.count("\n", 0, m.start) + 1, m["name"])
line 2 total
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"let" \W:name (\B{.*} | [^}])*? \B{ .*? "let" =name .* }' -Path ./cart.js -Format 'line ${line}: ${name}'
line 2: total
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `"let" \W:name` | Finds a declaration, and saves the name of the variable. |
| `(\B{.*} \| [^}])*?` | Skips whole blocks and other text, but never leaves the block of the declaration. |
| `\B{` and `}` | Match a later block with its closing bracket. |
| `.*? "let" =name .*` | Requires another declaration of the same name somewhere in that block. |

In `sum`, the first declaration saves the name `total`. The block of the loop has `let total` in it, so the pattern
matches. In `count`, the block of the loop has no declaration. The search also does not connect line 2 with line
13, because the `}` in line 10 ends the function `sum`.

This search needs `trex scan`, because the two declarations are on different lines.

## Other languages

Only the declaration is different in each language:

| Language | First declaration | Second declaration |
|---|---|---|
| JavaScript | `("let" \| "const") \W:name` | `("let" \| "const") =name` |
| Go | `"var" \W:name` | `=name ":" "="` |
| C and C++ | `("int" \| "long" \| "double") \W:name` | `("int" \| "long" \| "double") =name` |

In Go, a hidden `err` makes a function return no error although there was one:

```console
$ cat load.go
func load(names []string) error {
	var err error
	if len(names) == 0 {
		return nil
	}
	for _, name := range names {
		data, err := read(name)
		save(data, err)
	}
	return err
}
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"var" \W:name (\B{.*} | [^}])*? \B{ .*? =name ":" "=" .* }' load.go --format 'line ${line}: ${name} is declared again in an inner block'
line 2: err is declared again in an inner block
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let code = b"func load(names []string) error {
	var err error
	if len(names) == 0 {
		return nil
	}
	for _, name := range names {
		data, err := read(name)
		save(data, err)
	}
	return err
}
";
let hidden = trex::parse(r#""var" \W:name (\B{.*} | [^}])*? \B{ .*? =name ":" "=" .* }"#).expect("valid pattern");
let found = trex::captures(&hidden, code, &trex::scan(&hidden, code));
assert_eq!(found.len(), 1);
assert_eq!(found[0].group("name", code), Some(&b"err"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> hidden = trex.Pattern(r'"var" \W:name (\B{.*} | [^}])*? \B{ .*? =name ":" "=" .* }')
>>> [m["name"] for m in hidden.scan(open("load.go").read())]
['err']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $hidden = '"var" \W:name (\B{.*} | [^}])*? \B{ .*? =name ":" "=" .* }'
PS> Select-TrexMatch $hidden -Path ./load.go -Format 'line ${line}: ${name}'
line 2: err
```
{{< /tab >}}
{{< /tabs >}}

## A second example: settings of a web server

In the settings of nginx, a block can replace a setting of the block around it. This search lists the replaced
settings with both values:

```console
$ cat site.conf
server {
  client_max_body_size 10m;
  gzip on;
  location /upload {
    client_max_body_size 200m;
  }
  location /static {
    expires 30d;
  }
}
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '^ \W:name .:outer (\B{.*} | [^}])*? \B{ .*? ^ =name .:inner .* }' site.conf --fields
record  lines  name                  outer  inner
1       2      client_max_body_size  10m    200m
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let conf = "server {
  client_max_body_size 10m;
  gzip on;
  location /upload {
    client_max_body_size 200m;
  }
  location /static {
    expires 30d;
  }
}
";
let replaced = trex::parse(r"^ \W:name .:outer (\B{.*} | [^}])*? \B{ .*? ^ =name .:inner .* }").expect("valid pattern");
let found = trex::scan(&replaced, conf.as_bytes());
let m = &trex::captures(&replaced, conf.as_bytes(), &found)[0];
assert_eq!(m.group("outer", conf.as_bytes()), Some(&b"10m"[..]));
assert_eq!(m.group("inner", conf.as_bytes()), Some(&b"200m"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> replaced = trex.Pattern(r"^ \W:name .:outer (\B{.*} | [^}])*? \B{ .*? ^ =name .:inner .* }")
>>> [(m["name"], m["outer"], m["inner"]) for m in replaced.scan(open("site.conf").read())]
[('client_max_body_size', '10m', '200m')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Raw -Path ./site.conf | ConvertFrom-TrexText '^ \W:name .:outer (\B{.*} | [^}])*? \B{ .*? ^ =name .:inner .* }'

name                 outer inner
----                 ----- -----
client_max_body_size 10m   200m
```
{{< /tab >}}
{{< /tabs >}}

`^` is the start of a line, where the name of a setting is. `.` matches one token, here the value after the name.

## Common mistakes

### A declaration after another block is not found

A shorter pattern, with `[^}]*?` in the middle, stops at the first `}`. It misses the Go example, because the `if`
block is between the two declarations. Keep `(\B{.*} | [^}])*?`.

### Nothing is found in a file with a missing bracket

`\B{` needs a pair of brackets. [Find deep nesting](../find-deep-nesting/#a-bracket-is-missing) shows how to find a
bracket without a partner.

## Next steps

- [Check files with rules](../check-files-with-rules/) runs this search for each change.
- [Match calls and brackets](../match-calls-and-brackets/) explains `\B`.
- [The relation axis](../../../reference/axes/relation/) lists every place where a name is used again, with its depth.

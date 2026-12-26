---
title: Libraries
linkTitle: Libraries
weight: 7
---

A library is a set of declarations in a program. Each language has its own form:

| Language | Library | Where it is used |
|---|---|---|
| Command line | The files and options of the command. | Only in this command. |
| Python | `trex.Library` | In every pattern that has it as `lib=`. |
| PowerShell | The session | In every command, until you remove a name or end the session. |
| PowerShell | `New-TrexLibrary` | In every command that has it as `-Library`. |
| Rust | `trex::ShapeSet` | In every function that has it as an argument. |

This example adds a name to the names of a file:

```console
$ cat support.trex
kind ticket = `OPS|DB|WEB` "-" \N
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{change}' --lib support.trex --let 'change = \{ticket}:new "replaces" \{ticket}:old' --text 'OPS-12 replaces DB-7'
[0..20] "OPS-12 replaces DB-7"  captures: new="OPS-12", old="DB-7"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut names = trex::ShapeSet::new();
names.declare_text(r#"kind ticket = `OPS|DB|WEB` "-" \N"#).expect("a pattern file");
names.declare_text(r#"let change = \{ticket}:new "replaces" \{ticket}:old"#).expect("a declaration");
let change = trex::parser::parse_with_shapes(r"\{change}", &names).expect("valid pattern");
assert_eq!(trex::scan_with_shapes(&change, b"OPS-12 replaces DB-7", &names).len(), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> names = trex.Library.load("support.trex")
>>> names.let("change", r'\{ticket}:new "replaces" \{ticket}:old')
>>> names.names
['ticket', 'change']
>>> m = trex.Pattern(r"\{change}", lib=names).find("OPS-12 replaces DB-7")
>>> m["new"], m["old"]
('OPS-12', 'DB-7')
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $names = New-TrexLibrary -Path ./support.trex -Declaration 'let change = \{ticket}:new "replaces" \{ticket}:old'
PS> $names.Names -join ', '
ticket, change

PS> ConvertFrom-TrexText '\{change}' -InputObject 'OPS-12 replaces DB-7' -Library $names

new    old
---    ---
OPS-12 DB-7
```
{{< /tab >}}
{{< /tabs >}}

## Python

| Call | Effect |
|---|---|
| `trex.Library()` | Makes an empty library. |
| `trex.Library.load("FILE")` | Makes a library from a pattern file. |
| `lib.include("FILE")` | Adds a pattern file. |
| `lib.kind(NAME, PATTERN)`, `lib.let(NAME, PATTERN)` | Adds a kind or a sub-pattern. |
| `lib.shape(NAME, REGEX, after=False)` | Adds a shape. |
| `lib.lens(NAME, EXPRESSION)` | Adds a lens. |
| `lib.declare(LINE)` | Adds any line that a pattern file can have. |
| `lib.remove(NAME)`, `lib.clear()` | Removes one name, or all names. |
| `lib.names`, `lib.rules` | Lists the names, or the rules. |

`trex.Pattern(P, lib="FILE")` reads a file without a library object.

## PowerShell

| Command | Effect |
|---|---|
| `Import-TrexAtom FILE` | Adds a pattern file to the session. |
| `Register-TrexAtom NAME -Kind P` | Adds a kind. `-Shape` and `-Pattern` add a shape or a sub-pattern. |
| `Register-TrexLens NAME EXPRESSION` | Adds a lens. |
| `Get-TrexAtom`, `Get-TrexLens` | Lists the names. |
| `Unregister-TrexAtom NAME` | Removes a name. `-All` removes all names. |
| `New-TrexLibrary` | Makes a library that is not a part of the session. `-FromSession` copies the names of the session. |

These commands have `-Library` too, and then change that library and not the session.

---
title: Kinds
linkTitle: Kinds
weight: 1
---

`kind NAME = PATTERN` gives a name to tokens that belong together. All tokens of a match become one token with this name:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --kind 'ticket = \W "-" \N' --text 'OPS-1234 was closed'
[0..8] ticket "OPS-1234"
[9..12] word "was"
[13..19] word "closed"
$ trex scan '\{ticket} "was" "closed"' --kind 'ticket = \W "-" \N' --text 'OPS-1234 was closed'
[0..19] "OPS-1234 was closed"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut names = trex::ShapeSet::new();
names.declare_text(r#"kind ticket = \W "-" \N"#).expect("a declaration");
let closed = trex::parser::parse_with_shapes(r#"\{ticket} "was" "closed""#, &names).expect("valid pattern");
let found = trex::scan_with_shapes(&closed, b"OPS-1234 was closed", &names);
assert_eq!((found[0].start(), found[0].end()), (0, 19));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> names = trex.Library()
>>> names.kind("ticket", r'\W "-" \N')
>>> [(t.kind, t.text) for t in trex.tokens("OPS-1234 was closed", lib=names)]
[('ticket', 'OPS-1234'), ('word', 'was'), ('word', 'closed')]
>>> trex.Pattern(r'\{ticket} "was" "closed"', lib=names).find("OPS-1234 was closed").text
'OPS-1234 was closed'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Register-TrexAtom ticket -Kind '\W "-" \N'
PS> Get-TrexToken 'OPS-1234 was closed' | Select-Object Kind, Text

Kind   Text
----   ----
ticket OPS-1234
word   was
word   closed

PS> Select-TrexMatch '\{ticket} "was" "closed"' -InputObject 'OPS-1234 was closed' -Raw
OPS-1234 was closed

PS> Unregister-TrexAtom ticket
```
{{< /tab >}}
{{< /tabs >}}

In PowerShell, a name stays until the end of the session. `Unregister-TrexAtom` removes it.

A kind can have any [TREX pattern](../../pattern-syntax/). For a certain form of a word, write a regular expression
between backticks. It must fit the whole token:

| Declaration | Matches | Does not match |
|---|---|---|
| `` kind customer = `C\d{5}` `` | `C00042` | `C000421`, `AC00042` |
| `` kind ticket = `OPS\|DB` "-" \N `` | `OPS-1234` | `UTF-8` |
| `kind range = \N "-" \N` | `10-20`, `10 - 20` | `10-` |
| `kind call = \W \B(.*)` | `save(a, b)` | `save` |

## Rules

- A kind joins tokens after TREX has divided the text. It cannot divide a token.
- After that, a pattern can match the new token only as a whole. `\{ticket}` or `.` matches it, and `\W` does not.
- TREX uses the kinds in the order of their lines. The first kind takes its tokens in the whole text, and then the next
  one. A kind can therefore contain a kind from a line above.
- The names that the pattern of a kind saves are not available. Use a [sub-pattern](../sub-patterns/) to keep them.
- All commands that read the same declarations divide the text in the same way.

---
title: XML
linkTitle: XML
weight: 3
---

TREX reads an XML file as elements, attributes, texts and comments. SVG drawings are XML files too. This example finds
the titles of all books:

```console
$ cat catalog.xml
<catalog>
  <!-- TODO: add the prices -->
  <book id="b1" lang="en">
    <title>Dune</title>
    <year>1965</year>
  </book>
  <book id="b2">
    <title>Moby Dick &amp; other stories</title>
    <year>1851</year>
  </book>
</catalog>
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens catalog.xml | head -14
[1..8] name "catalog" path=/catalog
[12..41] comment " TODO: add the prices " path=/catalog/comment()
[17..21] word "TODO" path=/catalog/comment()
[21..22] punct ":" path=/catalog/comment()
[23..26] word "add" path=/catalog/comment()
[27..30] word "the" path=/catalog/comment()
[31..37] word "prices" path=/catalog/comment()
[45..49] name "book" path=/catalog/book[1]
[50..52] name "id" path=/catalog/book[1]/@id
[53..57] string "b1" path=/catalog/book[1]/@id
[54..56] word "b1" path=/catalog/book[1]/@id
[58..62] name "lang" path=/catalog/book[1]/@lang
[63..67] string "en" path=/catalog/book[1]/@lang
[64..66] word "en" path=/catalog/book[1]/@lang
$ trex tokens catalog.xml | trex 'string .*/title/text'
[80..84] string "Dune" path=/catalog/book[1]/title/text()
[153..182] string "Moby Dick & other stories" path=/catalog/book[2]/title/text()
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::lens::{parse, read};

let text = br#"<catalog>
  <!-- TODO: add the prices -->
  <book id="b1" lang="en">
    <title>Dune</title>
    <year>1965</year>
  </book>
  <book id="b2">
    <title>Moby Dick &amp; other stories</title>
    <year>1851</year>
  </book>
</catalog>
"#;
let file = read(text, &parse("xml").expect("a lens")).expect("an XML file");
let find = |pattern: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("a pattern");
    let found = scan_reading(&pattern, &file).expect("a pattern for XML");
    found.iter().map(|m| String::from_utf8_lossy(&file.bytes[m.range()]).into_owned()).collect()
};
assert_eq!(find(r"\{name}{=title} \{string}"), ["title>Dune", "title>Moby Dick &amp; other stories"]);
assert_eq!(find(r"\{member}{path=/catalog/book[2]/@id}"), [r#"id="b2""#]);
assert_eq!(find(r"\{record}{name=book,keys=2}").len(), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> tokens = trex.tokens(path="catalog.xml")
>>> [t.value for t in tokens if t.path.endswith("/title/text()") and t.kind == "string"]
['Dune', 'Moby Dick & other stories']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $tokens = Get-TrexToken -Path ./catalog.xml
PS> ($tokens | Where-Object { $_.Path -like '*/title/text()' -and $_.Kind -eq 'string' }).Value
Dune
Moby Dick & other stories
```
{{< /tab >}}
{{< /tabs >}}

The patterns below run in Rust. For the other tools, see
[Which tools use these patterns](../#which-tools-use-these-patterns).

## Paths

| Path | What it names |
|---|---|
| `/catalog/book[2]` | The second `book` in `catalog`. The number is there when several elements have the same name. |
| `/catalog/book[2]/@id` | An attribute. |
| `/catalog/book[2]/title/text()` | The text of an element. |
| `/catalog/comment()` | A comment. |

## Names and texts

| Pattern | What it matches | In this file |
|---|---|---|
| `\{name}{=book}` | The name of an element, at its start. | `book`, two times. |
| `\{name}{=id}` | The name of an attribute. | `id`, two times. |
| `\{endtag}{=book}` | The name of an element, at its end. | `book`, two times. |
| `\{string}{=Dune}` | A text or the value of an attribute, compared as a whole. | `Dune` |
| `\{string}{:Moby*}` | A text with a free part. | The second title. |
| `"stories"` | A word inside a text. | `stories` |
| `\{comment}{:*TODO*}` | A comment. | The comment about prices. |

## Elements and attributes

| Pattern | What it matches | In this file |
|---|---|---|
| `\{record}{name=book}` | An element with everything inside it. | Both books. |
| `\{record}{path=/catalog/book[2]}` | The element at this path. | The second book. |
| `\{record}{name=book,keys=2}` | An element with two attributes. | The first book. |
| `\{member}{name=id}` | An attribute with its value. | `id="b1"` and `id="b2"` |
| `\{name}{=year} \{string}{=1851}` | An element with this text. | `year>1851` |
| `\{number}{<1900} \{endtag}{=year}` | An element that ends with a number below 1900. | `1851</year` |

These conditions compare the values of an element or an attribute:

| Condition | For | What it compares |
|---|---|---|
| `name` | Both | The name, with its prefix, such as `svg:path`. |
| `namespace` | Both | The address that belongs to the prefix. |
| `path` | Both | The path. |
| `keys` | Elements | The number of attributes. |
| `len` | Elements | The number of elements directly inside. |
| `depth` | Both | The number of elements around it. The outer element has 0. |
| `line` | Elements | The line on which the element starts. |
| `defaulted` | Elements | The attributes that get their value from the document type declaration. |

## References

An XML file can declare a text one time, such as `<!ENTITY firm "Example Ltd">`, and use it in many places as `&firm;`.
TREX keeps such a reference as one token and does not put the text in its place:

| Pattern | What it matches |
|---|---|
| `\{reference}{=firm}` | A reference with this name. |
| `@super:reference{replaced>1000000} \{reference}` | A reference whose text would have more than a million bytes. |

A small file can declare a text that becomes gigabytes long. Some programs stop working when they read such a file. TREX
prints a warning with the length.

## Rules

| Case | What TREX does |
|---|---|
| The file has an error, such as a missing end | It reads the file as plain text. |
| A text has an escaped character, such as `&amp;` | A condition compares the real character, `&`. |
| A text has only spaces and line breaks | It gives no token. |
| The file declares another encoding | It reads the file in this encoding. |
| A reference names a text in another file | It does not open the other file, and it prints a warning. |

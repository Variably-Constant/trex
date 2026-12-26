---
title: Medical images
linkTitle: Medical images
weight: 10
---

A DICOM file has a medical image and facts about it, such as the patient and the date. Each fact is an element with a
number and a name. TREX reads the elements by their names. The example file `scan.dcm` is a small image with a made-up
patient. This example finds the name of the patient:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens scan.dcm | trex -F 'path=/PatientName'
[310..318] other "\u{10}\0\u{10}\0PN\n\0" path=/PatientName
[318..322] word "Berg" path=/PatientName
[322..323] punct "^" path=/PatientName
[323..327] word "Anna" path=/PatientName
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::lens::{parse, read};

let bytes = std::fs::read("tests/documented/scan.dcm").expect("the image");
let image = read(&bytes, &parse("dicom").expect("a lens")).expect("a DICOM file");
let find = |pattern: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("a pattern");
    let found = scan_reading(&pattern, &image).expect("a pattern for DICOM");
    found.iter().map(|m| String::from_utf8_lossy(&image.bytes[m.range()]).into_owned()).collect()
};
assert_eq!(find(r#"\W "^" \W"#), ["Berg^Anna"]);
assert_eq!(find(r"\{member}{path=/PatientName}").len(), 1);
assert_eq!(find(r"\{member}{type=PN}").len(), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> tokens = trex.tokens(path="scan.dcm")
>>> [t.text for t in tokens if t.path == "/PatientName" and t.kind == "word"]
[b'Berg', b'Anna']
>>> [t.value for t in tokens if t.path == "/Rows" and t.kind == "value"]
[4]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $tokens = Get-TrexToken -Path ./scan.dcm
PS> ($tokens | Where-Object { $_.Path -eq '/PatientName' -and $_.Kind -eq 'word' }).Text
Berg
Anna

PS> ($tokens | Where-Object { $_.Path -eq '/Rows' -and $_.Kind -eq 'value' }).Value
4
```
{{< /tab >}}
{{< /tabs >}}

The token of the kind `other` is the head of the element, which has its number, its type and its length. The patterns
below run in Rust. For the other tools, see [Which tools use these patterns](../#which-tools-use-these-patterns).

## Elements

| Pattern | What it matches | In this image |
|---|---|---|
| `\{member}{path=/PatientName}` | An element by its name. | One. |
| `\{member}{path=/(0010,0010)}` | The same element by its number. | One. |
| `\{member}{path=/00100010}` | The same, without the brackets and the comma. | One. |
| `\{member}{type=PN}` | An element by its type. `PN` is the name of a person. | One. |
| `\{member}{type=US}` | An element with a whole number. | Seven. |
| `\{value}{=4}` | A number. | The rows and the columns. |
| `"Berg"` | A word in a text. | One. |
| `\{record}` | All elements of the file. | One. |

The types are the two-letter names of the DICOM standard, such as `DA` for a date and `UI` for a unique identifier.

## Elements inside elements

Some elements have a list of items, and each item has its own elements:

| Pattern | What it matches |
|---|---|
| `\{array}{path=/ReferencedImageSequence}` | The list of an element. |
| `\{object}{path=/ReferencedImageSequence/0}` | Its first item. |
| `\{member}{path=/ReferencedImageSequence/0/ReferencedSOPInstanceUID}` | An element of the first item. |

## Rules

| Case | What TREX does |
|---|---|
| An element has no name in the standard, such as one of a manufacturer | Its path has its number: `/00091002`. |
| The element is text, a date or an identifier | It reads the words, numbers and dates in it. |
| The element has numbers in binary form, such as `Rows` | Each number is a `value`. |
| The element is the image itself, `PixelData` | It is one token. |
| The file is compressed as a whole | It is one token, except the elements at its start. |

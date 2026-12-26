---
title: Pictures
linkTitle: Pictures
weight: 6
---

TREX reads a picture as pixels. Each pixel has a color, a column `x` and a row `y`, both counted from 0. The example
file `icon.png` has 8 by 4 pixels with a red bar on a white ground. In this drawing, `#` is red and `.` is white:

```text
........
.######.
.######.
........
```

This example counts the red pixels:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens icon.png | head -11
[0..1] pixel #ffffff x=0 y=0 bit=0 width=24 (input 44..48)
[1..2] pixel #ffffff x=1 y=0 bit=24 width=24 (input 45..48)
[2..3] pixel #ffffff x=2 y=0 bit=48 width=24 (input 45..48)
[3..4] pixel #ffffff x=3 y=0 bit=72 width=24 (input 45..48)
[4..5] pixel #ffffff x=4 y=0 bit=96 width=24 (input 45..48)
[5..6] pixel #ffffff x=5 y=0 bit=120 width=24 (input 45..48)
[6..7] pixel #ffffff x=6 y=0 bit=144 width=24 (input 45..48)
[7..8] pixel #ffffff x=7 y=0 bit=168 width=24 (input 45..48)
[8..9] pixel #ffffff x=0 y=1 bit=192 width=24 (input 48..50)
[9..10] pixel #d02020 x=1 y=1 bit=216 width=24 (input 49..53)
[10..11] pixel #d02020 x=2 y=1 bit=240 width=24 (input 52..55)
$ trex tokens icon.png | trex -F '#d02020' -c
12
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::lens::{parse, read};

let bytes = std::fs::read("tests/documented/icon.png").expect("the picture");
let picture = read(&bytes, &parse("png pixels").expect("a lens")).expect("a PNG file");
let find = |pattern: &str| -> Vec<std::ops::Range<usize>> {
    let pattern = trex::parse(pattern).expect("a pattern");
    scan_reading(&pattern, &picture).expect("a pattern for pictures").iter().map(|m| m.range()).collect()
};
assert_eq!(find(r"\{pixel}{=#d02020}").len(), 12);
assert_eq!(find(r"\{pixel}{=#d02020}+"), [9..15, 17..23]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> pixels = trex.tokens(path="icon.png")
>>> sum(p.value == "#d02020" for p in pixels)
12
>>> sorted({p.fields["y"] for p in pixels if p.value == "#d02020"})
[1, 2]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $pixels = Get-TrexToken -Path ./icon.png
PS> $red = $pixels | Where-Object Value -eq '#d02020'
PS> $red.Count
12

PS> $red.Fields.y | Select-Object -Unique
1
2
```
{{< /tab >}}
{{< /tabs >}}

The place of a match counts pixels: `9..15` are the six red pixels of row 1. The patterns below run in Rust. For the
other tools, see [Which tools use these patterns](../#which-tools-use-these-patterns).

## Colors and places

| Pattern | What it matches | In this picture |
|---|---|---|
| `\{pixel}{=#d02020}` | A pixel of this color. | 12 pixels. |
| `\{pixel}{!=#ffffff}` | A pixel of any other color. | 12 pixels. |
| `\{pixel}{r>200,g<100}` | A pixel by its red, green and blue: `r`, `g` and `b`. | 12 pixels. |
| `\{pixel}{lum>128}` | A bright pixel. `lum` is the brightness, from 0 to 255. | 20 pixels. |
| `\{pixel}{x=0}` | A pixel in the first column. | 4 pixels. |
| `\{pixel}{y>2}` | A pixel below row 2. | 8 pixels. |
| `@row \{pixel}` | The first pixel of a row. | 4 pixels. |

For a transparent picture, `a` is 0 for a pixel that is not visible and 255 for a solid one.

## Edges and areas

| Pattern | What it matches | In this picture |
|---|---|---|
| `@edge>100 \{pixel}` | A pixel that differs from the one before it by more than 100, in red, green or blue. | The start of the bar and the white pixel after it, in both rows. |
| `@super:blank \{pixel}` | A pixel in a row with only one color. | The first and the last row. |
| `@super:flat \{pixel}` | A pixel in a group of equal pixels inside a row. | The bar. |
| `@super:flat{>=3px} \{pixel}` | The same, for a group of three or more pixels. | The bar. |
| `@super:textured \{pixel}` | Any other pixel. | The 4 white pixels beside the bar. |
| `@super:row{flatness>=6} \{pixel}` | A pixel in a row with few changes. 8 is a row without changes. | The first and the last row. |

## The surroundings of a pixel

These conditions compare a pixel and its eight neighbors, by their brightness:

| Pattern | What it matches |
|---|---|
| `\{pixel}{mean>200}` | The average brightness is above 200. |
| `\{pixel}{min>200}`, `\{pixel}{max<50}` | All of them are bright, or all are dark. |
| `\{pixel}{range<16}` | The brightest and the darkest one differ by less than 16. |
| `\{pixel}{flat=8}` | All eight neighbors have the color of the pixel. |
| `\{pixel}{grad>64}` | The brightness changes strongly here, as at an edge. |
| `\{pixel}{dir=0}` | The brightness grows in this direction. |

| `dir` | The picture becomes brighter toward |
|---|---|
| 0, 2 | The right. 0 is also slightly down, and 2 slightly up. |
| 4, 6 | The left. 4 is also slightly down, and 6 slightly up. |
| 1, 5 | The bottom. 1 is also slightly to the right, and 5 to the left. |
| 3, 7 | The top. 3 is also slightly to the right, and 7 to the left. |
| 8 | No direction. The brightness does not change. |

## Kinds of pictures

| Picture | How to read it in Rust | Detail |
|---|---|---|
| PNG, BMP, GIF, JPEG or TIFF | `parse("detect")` | The lens can also be named, as in `png pixels`. |
| Pixels without a header | `parse("pixels{width=640,channels=3,bits=8}")` | The size has to be given. |
| A gray picture | The same | `\{pixel}{>100}` compares the gray value. |
| A picture with a palette, such as a GIF | The same | `\{pixel}{=3}` compares the number in the palette. The other conditions compare the color. |
| More than 8 bits for each color | The same | `r`, `g`, `b` and `lum` have larger values. A color such as `#ff0000` still fits. |

A repetition does not stop at the end of a row. `\{pixel}{=#ffffff}+` gives one match for row 0 and the first pixel of
row 1.

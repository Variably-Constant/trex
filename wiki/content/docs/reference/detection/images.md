---
title: Images
linkTitle: Images
weight: 4
---

These types have the category `image`. `photo.txt` is a picture with a wrong file name:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect downloads/photo.txt
[0..167] image/png (confirmed) width=48 height=32 channels=3 bits_per_channel=8 color=rgb interlaced=false decoded_bytes=4608 puid=fmt/11 mime=image/png: signature at 0, IHDR chunk at 8, PRONOM signature 58 at 0, anchored at the start, PRONOM signature 58 at 155, anchored at the end; lens png
    [0..4608] image/pixels (measured) row_length=144 channels=3 width=48 bits_per_channel=8 rows=32 period_strength=0.908: a row period of 144 bytes, correlation 0.908, its diagonal neighbors at 0.97 of it, a pixel period of 3 bytes, correlation 0.930, every lane smooth to 0.93
    [0..4608] data/data (structure) texture=data entropy=2.55 period=3 period_strength=0.93; lens standard
[0..167] data/data (structure) texture=data entropy=6.33; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let bytes = std::fs::read("tests/documented/downloads/photo.txt").expect("the file is read");
let found = trex::detect::detect(&bytes);
let photo = &found.types[0];
let fields: Vec<String> = photo.fields.iter().map(|field| field.shown()).collect();
assert_eq!(photo.name, "png");
assert_eq!(fields[..3], ["width=48", "height=32", "channels=3"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> photo = trex.detect(path="downloads/photo.txt").types[0]
>>> photo.name, photo.fields["width"], photo.fields["height"], photo.fields["color"]
('png', 48, 32, 'rgb')
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $photo = (Get-TrexDetection -Path ./downloads/photo.txt).Types[0]
PS> $photo.Name, $photo.Fields['width'], $photo.Fields['height'], $photo.Fields['color']
png
48
32
rgb
```
{{< /tab >}}
{{< /tabs >}}

## Types

| Type | What it is | What TREX checks |
|---|---|---|
| `png` | A PNG image. | The PNG signature, and an `IHDR` chunk at byte 8. |
| `jpeg` | A JPEG image. | `FF D8 FF`, and a header that leads to the picture data. |
| `gif` | A GIF image. | `GIF87a` or `GIF89a`. |
| `bmp` | A BMP image. | `BM`, a correct header size, and a file size that fits. |
| `webp` | A WebP image. | `RIFF`, and `WEBP` at byte 8. |
| `tiff` | A TIFF image, or a raw photo in NEF, DNG, CR2 or ARW. | `II*\0` or `MM\0*`, and the place of the first picture. |
| `heif` | A HEIF image, such as an iPhone photo. | `ftyp` at byte 4, with a brand of HEIF. |
| `avif` | An AVIF image. | `ftyp` at byte 4, with the brand `avif` or `avis`. |
| `cr3` | A Canon raw photo. | `ftyp` at byte 4, with the brand `crx`. |
| `jp2` | A JPEG 2000 image. | The JPEG 2000 signature, with the brand `jp2`, `jpx` or `jpm`. |
| `bpg` | A BPG image. | `BPG FB`, and a correct pixel format. |
| `flif` | A FLIF image. | `FLIF`, and a correct number of channels. |
| `svg` | An SVG drawing. | An `svg` element as the outer element. |
| `dicom` | A medical image. | `DICM` at byte 128, and the first group of data elements. |
| `dwg` | An AutoCAD drawing. | `AC10`, and two digits for the version. |
| `icc` | A color profile. | `acsp` at byte 36, and a correct size. |
| `pixels` | Pixels with no header. | The pattern of the bytes. See [Data without a format](../data-without-a-format/). |

TREX decodes the pixels of `png`, `jpeg`, `gif`, `bmp` and `tiff`, and prints their type on the indented lines. For `gif` and
`tiff`, these are the pixels of the first picture.

## Fields of most images

| Field | Meaning |
|---|---|
| `width`, `height` | The size in pixels. |
| `channels` | The number of values for each pixel, such as 3 for red, green and blue. |
| `bits_per_channel` | The bits for each of these values. |
| `color` | `gray`, `gray_alpha`, `rgb`, `rgba`, `palette`, `ycbcr` or `cmyk`. TIFF also has `cfa` and `linear_raw`. |
| `decoded_bytes` | The length of the decoded pixels. |

## Fields of one format

| Field | Formats | Meaning |
|---|---|---|
| `interlaced` | `png`, `gif` | Whether the lines are stored in several passes. |
| `frames` | `png`, `gif` | The number of pictures in an animation. |
| `loops` | `gif` | How often the animation repeats. |
| `colors`, `version` | `gif` | The size of the color table, and the GIF version. |
| `process` | `jpeg` | The way of coding, such as `baseline` or `progressive`. |
| `progressive`, `exif` | `jpeg` | Whether the image is progressive, and whether it has camera data. |
| `bits_per_pixel`, `compression`, `top_down` | `bmp` | The bits for each pixel, the compression, and whether the first line is the top one. |
| `lossless`, `alpha`, `animated`, `exif` | `webp` | Whether the image has each of these. |
| `alpha`, `animated` | `bpg` | Whether the image has transparency or several pictures. |
| `animated` | `flif` | Whether the image has several pictures. |
| `view_box` | `svg` | The value of `viewBox`. |
| `byte_order`, `compression` | `tiff` | `little` or `big`, and the name of the compression. |
| `directories` | `tiff` | The number of pictures in the file, if there are at least two. |
| `brand`, `minor_version` | `heif`, `avif`, `cr3`, `jp2` | The variant of the format. |
| `compatible_brands` | `heif`, `avif`, `cr3` | Other variants that can read the file. |
| `class`, `color_space`, `connection_space`, `version` | `icc` | The values from the header of the profile. |

## Fields of `dicom`

A DICOM file can have many slices of one scan.

| Field | Meaning |
|---|---|
| `rows`, `columns` | The size of one slice in pixels. |
| `slices`, `times`, `echoes` | The number of slices, of moments in time, and of echoes. |
| `mosaic` | The number of slices in one Siemens mosaic picture. |
| `spacing` | The distance between rows, columns and slices. |
| `orientation`, `position` | The direction and the place of the slices in the scanner. |
| `gaps`, `tilt` | Whether slices are missing, and whether the scanner was tilted. |
| `stored_bits`, `high_bit` | How the values are stored. |
| `rescale_slope`, `rescale_intercept` | The numbers that convert a stored value into a real one. |
| `transfer_syntax` | The compression of the pixels. A file without a picture has only this field. |

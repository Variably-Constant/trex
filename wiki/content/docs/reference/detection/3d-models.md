---
title: 3D models
linkTitle: 3D models
weight: 10
---

These types have the category `model`. A model has a list of points, which are called vertices, and a list of the faces
between them. `plate.stl` is a rectangular plate with twelve triangles:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect --no-open plate.stl
[0..684] model/stl (read) encoding=binary facets=12 solids=1: an 80-byte header, a facet count of 12 and 50 bytes a facet to the end, every corner finite; lens stl
[0..684] data/data (structure) texture=data entropy=1.8 period=50 period_strength=0.51; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let bytes = std::fs::read("tests/documented/plate.stl").expect("the file is read");
let found = trex::detect::detect(&bytes);
let fields: Vec<String> = found.types[0].fields.iter().map(|field| field.shown()).collect();
assert_eq!(found.types[0].name, "stl");
assert_eq!(fields, ["encoding=binary", "facets=12", "solids=1"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> plate = trex.detect(path="plate.stl").types[0]
>>> plate.name, plate.fields["facets"], plate.fields["solids"]
('stl', 12, 1)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $plate = (Get-TrexDetection -Path ./plate.stl -NoOpen).Types[0]
PS> $plate.Name, $plate.Fields['facets'], $plate.Fields['solids']
stl
12
1
```
{{< /tab >}}
{{< /tabs >}}

## Types

| Type | What it is | What TREX checks |
|---|---|---|
| `stl` | An STL model, binary or text. | The whole file. The number of triangles must fit the length of a binary file. |
| `ply` | A PLY model. | The header, and the number of records that it names. |
| `glb` | A glTF 2.0 model in one binary file. | `glTF`, version 2, the length, and the JSON part. |
| `gltf` | A glTF 2.0 model as a JSON file. | A whole JSON object that names glTF version 2. |

TREX names other 3D formats, such as `blend` and `3dm`, from the [PRONOM registry](../other-formats/).

## Fields

| Field | Formats | Meaning |
|---|---|---|
| `encoding` | `stl`, `ply` | `binary` or `ascii`. For `ply`, the word in the header. |
| `facets`, `solids` | `stl` | The number of triangles, and of bodies. |
| `vertices`, `faces` | `ply` | The number of points, and of faces. |
| `elements` | `ply` | The number of kinds of record. |
| `meshes`, `primitives`, `accessors`, `nodes`, `images` | `glb`, `gltf` | The number of each in the document. |
| `version`, `generator` | `glb`, `gltf` | The version of glTF, and the program that wrote the file. |

A mesh inside a model has the fields `vertices` and `faces`. [Files inside files](../files-inside-files/) gives the names
of these meshes.

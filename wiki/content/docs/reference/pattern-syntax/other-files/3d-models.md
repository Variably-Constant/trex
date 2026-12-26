---
title: 3D models
linkTitle: 3D models
weight: 9
---

A 3D model is a list of flat faces, and each face has corners. TREX reads the faces, the corners and their numbers from
STL, PLY and GLB files. The example file `plate.stl` is a plate of 40 by 20 by 3 millimeters with 12 triangles. This
example finds the faces that point upward:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --super plate.stl | head -4
[84..134] face index=0 corners=3 nx=0 ny=0 nz=-1 attribute=0
[134..184] face index=1 corners=3 nx=0 ny=0 nz=-1 attribute=0
[184..234] face index=2 corners=3 nx=0 ny=0 nz=1 attribute=0
[234..284] face index=3 corners=3 nx=0 ny=0 nz=1 attribute=0
$ trex tokens --super plate.stl | trex 'face .*nz=1 '
[184..234] face index=2 corners=3 nx=0 ny=0 nz=1 attribute=0
[234..284] face index=3 corners=3 nx=0 ny=0 nz=1 attribute=0
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::lens::{parse, read};

let bytes = std::fs::read("tests/documented/plate.stl").expect("the plate");
let model = read(&bytes, &parse("stl mesh").expect("a lens")).expect("an STL file");
let count = |pattern: &str| {
    let pattern = trex::parse(pattern).expect("a pattern");
    scan_reading(&pattern, &model).expect("a pattern for models").len()
};
assert_eq!(count(r"\{face}"), 12);
assert_eq!(count(r"\{face}{nz>0.9}"), 2);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> groups = trex.tokens(path="plate.stl", super=True)
>>> [g.fields["index"] for g in groups if g.role == "face" and float(g.fields["nz"]) > 0.9]
['2', '3']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $groups = Get-TrexToken -Path ./plate.stl -Supertokens
PS> ($groups | Where-Object { $_.Role -eq 'face' -and [double]$_.Fields.nz -gt 0.9 }).Fields.index
2
3
```
{{< /tab >}}
{{< /tabs >}}

`nx`, `ny` and `nz` are the direction of a face. A face with `nz=1` points straight up. The patterns below run in Rust.
For the other tools, see [Which tools use these patterns](../#which-tools-use-these-patterns).

## Faces and corners

| Pattern | What it matches | In this model |
|---|---|---|
| `\{face}` | A face. | 12 triangles. |
| `\{face}{nz>0.9}` | A face that points upward. | 2 triangles. |
| `\{face}{index=0}` | The first face of the file. | One. |
| `\{face}{corners=3}` | A face with three corners. | All 12. |
| `\{vertex}{z=3}` | A corner, by its place `x`, `y` and `z`. | 18 corners. |
| `\{vertex}{x>0,y>0}` | A corner in this area. | 10 corners. |
| `\{value}{=40}` | A stored number. | 18 numbers. |
| `@super:face{nz>0.9} \{value}` | Each number of a face that points upward. | 26 numbers. |

## Each corner one time

An STL file stores a corner again for every triangle that uses it. The path `plate.stl/mesh` has each corner one time:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --super plate.stl/mesh | trex vertex
[0..12] vertex index=0 x=0 y=0 z=0
[12..24] vertex index=1 x=0 y=20 z=0
[24..36] vertex index=2 x=40 y=20 z=0
[36..48] vertex index=3 x=40 y=0 z=0
[48..60] vertex index=4 x=0 y=0 z=3
[60..72] vertex index=5 x=40 y=0 z=3
[72..84] vertex index=6 x=40 y=20 z=3
[84..96] vertex index=7 x=0 y=20 z=3
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::files::{Source, WalkOptions, collect};
use trex::lens::{parse, read_member};

let path = "tests/documented/plate.stl/mesh".to_string();
let (files, _) = collect(&[path], &WalkOptions::default());
let Source::Member { bytes, fields, .. } = &files[0] else { panic!("a mesh") };
let lens = parse("detect").expect("a lens");
let mesh = read_member(bytes, &lens, &trex::ShapeSet::new(), fields).expect("a mesh");
let corner = trex::parse(r"\{vertex}").expect("a pattern");
assert_eq!(scan_reading(&corner, &mesh).expect("a pattern for models").len(), 8);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> name = "plate.stl"
>>> corners = [g for g in trex.tokens(path=name + "/mesh", super=True) if g.role == "vertex"]
>>> len(corners), max(float(c.fields["x"]) for c in corners)
(8, 40.0)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $name = './plate.stl'
PS> $corners = Get-TrexToken -Path "$name/mesh" -Supertokens | Where-Object Role -eq 'vertex'
PS> $corners.Count
8
```
{{< /tab >}}
{{< /tabs >}}

## Differences between the formats

| Format | What TREX reads |
|---|---|
| STL | Triangles with `nx`, `ny` and `nz`. A binary file also has an `attribute`, a number that some programs use for a color. |
| PLY | Corners and faces with the names that the file gives them, such as `\{vertex}{red=255}`. |
| PLY, other lists | Each entry is an `\{element}`, such as `\{element}{vertex2>10}` for an edge. |
| GLB | The corners and triangles of each part of the model. |

A GLB file also has parts with their own paths:

| Path | What it has |
|---|---|
| `model.glb/json` | The description of the model, in JSON. |
| `model.glb/images/0` | The first picture. |
| `model.glb/meshes/0/0` | The first part of the first model. |
| `model.glb/views/0` | Other data. |

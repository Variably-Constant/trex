//! Meshes as the mesh lenses read them: vertices, faces and how the vertices
//! are told apart.
//!
//! A mesh file writes vertices and faces. PLY and glTF write each vertex once
//! and each face as the indices of its vertices; an STL writes each face's
//! corners inside the face, so a point that several faces share is written
//! once for each of them. A [`Mesh`] is the faces as vertex indices in file
//! order, with the [`Identity`] that told the vertices apart: the file's own
//! indices, every corner apart, or the corners that write the same welded
//! into one vertex.
//!
//! Every value stays where the file writes it. A vertex is named by its first
//! writing, a corner or a record, and a number reads as [`Written`]: the bits
//! of a binary value, or the text of an ASCII one.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::hash::Hash;

use crate::fxhash::FxFinalBuild;

/// A number as a mesh file writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Written<'a> {
    /// The bits of a binary 32-bit float.
    F32(u32),
    /// The bits of a binary 64-bit float.
    F64(u64),
    /// A binary signed integer.
    Signed(i64),
    /// A binary unsigned integer.
    Unsigned(u64),
    /// The text of an ASCII number.
    Text(&'a [u8]),
}

impl Written<'_> {
    /// The value: a binary float exactly, an integer exactly up to 2^53 and
    /// the nearest 64-bit float past it, and text as Rust reads a decimal, the
    /// nearest 64-bit float to it.
    ///
    /// # Errors
    ///
    /// Text that is not a number, with why.
    #[allow(clippy::cast_precision_loss)]
    pub fn value(self) -> Result<f64, String> {
        match self {
            Written::F32(bits) => Ok(f64::from(f32::from_bits(bits))),
            Written::F64(bits) => Ok(f64::from_bits(bits)),
            Written::Signed(n) => Ok(n as f64),
            Written::Unsigned(n) => Ok(n as f64),
            Written::Text(text) => text_value(text),
        }
    }
}

/// The value an ASCII number's text writes.
///
/// # Errors
///
/// Text that is not UTF-8, or not a number, with why.
pub(crate) fn text_value(text: &[u8]) -> Result<f64, String> {
    let text = std::str::from_utf8(text).map_err(|why| format!("a number's text that is not UTF-8: {why}"))?;
    text.parse::<f64>().map_err(|why| format!("{text:?} is not a number: {why}"))
}

/// How a mesh's vertices are told apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Identity {
    /// By the file's own indices, as PLY and glTF faces name their vertices.
    Indexed,
    /// Every corner its own vertex, as an STL writes its faces.
    Apart,
    /// Corners that write the same, the same bits or the same text, are one
    /// vertex.
    SameWriting,
    /// Corners whose values are equal are one vertex: `+0` and `-0` are
    /// equal, and a NaN equals nothing.
    SameValue,
}

impl Identity {
    /// The identity as a listing names it: `indexed`, `apart`, `writing` or
    /// `value`.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Identity::Indexed => "indexed",
            Identity::Apart => "apart",
            Identity::SameWriting => "writing",
            Identity::SameValue => "value",
        }
    }
}

/// A mesh: its faces as vertex indices in file order, and how its vertices
/// were told apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mesh {
    pub identity: Identity,
    /// How many vertices.
    pub vertices: usize,
    /// Every face's corners as vertex indices, face after face.
    pub corners: Vec<u32>,
    /// Where each face's corners start in `corners`, and one more at the end,
    /// where faces have different numbers of corners; `None` where every face
    /// has [`Mesh::arity`].
    pub offsets: Option<Vec<u32>>,
    /// The corners of every face, where all faces have as many; 0 otherwise.
    pub arity: u32,
    /// For each vertex, the first corner, in file order, that writes it:
    /// under [`Identity::Indexed`] the vertex's own record.
    pub first: Vec<u32>,
}

impl Mesh {
    /// How many faces.
    #[must_use]
    pub fn faces(&self) -> usize {
        match &self.offsets {
            Some(offsets) => offsets.len().saturating_sub(1),
            None if self.arity > 0 => self.corners.len() / self.arity as usize,
            None => 0,
        }
    }

    /// The vertex indices of face `k`.
    #[must_use]
    pub fn face(&self, k: usize) -> &[u32] {
        match &self.offsets {
            Some(offsets) => &self.corners[offsets[k] as usize..offsets[k + 1] as usize],
            None => {
                let arity = self.arity as usize;
                &self.corners[k * arity..(k + 1) * arity]
            }
        }
    }
}

/// The mesh of `corners` corners in file order, `arity` to a face, its
/// vertices told apart by `identity`: [`Identity::Apart`] makes each corner a
/// vertex; [`Identity::SameWriting`] and [`Identity::SameValue`] make one
/// vertex of the corners whose keys are equal, `key` giving corner `c`'s key
/// under the identity, or `None` for a corner equal to no other, a NaN under
/// [`Identity::SameValue`].
///
/// # Panics
///
/// `identity` is [`Identity::Indexed`], which names its vertices by the
/// file's indices and welds nothing, or there are more corners than a `u32`
/// counts.
#[must_use]
pub fn weld<K: Hash + Eq>(corners: usize, arity: u32, identity: Identity, key: impl Fn(usize) -> Option<K>) -> Mesh {
    assert!(identity != Identity::Indexed, "an indexed mesh names its vertices by the file's indices");
    let count = u32::try_from(corners).expect("a mesh's corners fit a u32 count");
    if identity == Identity::Apart {
        let indices: Vec<u32> = (0..count).collect();
        return Mesh { identity, vertices: corners, corners: indices.clone(), offsets: None, arity, first: indices };
    }
    let mut seen: HashMap<K, u32, FxFinalBuild> = HashMap::with_capacity_and_hasher(corners / 2, FxFinalBuild::default());
    let mut indices = Vec::with_capacity(corners);
    let mut first = Vec::new();
    for c in 0..count {
        let vertex = match key(c as usize) {
            Some(k) => *seen.entry(k).or_insert_with(|| {
                first.push(c);
                (first.len() - 1) as u32
            }),
            None => {
                first.push(c);
                (first.len() - 1) as u32
            }
        };
        indices.push(vertex);
    }
    Mesh { identity, vertices: first.len(), corners: indices, offsets: None, arity, first }
}

/// The welds of `corners` corners by equal value and by equal writing, both
/// from one pass keyed by value, `arity` corners to a face: `value` gives
/// corner `c`'s key under [`Identity::SameValue`], `None` for a NaN, and
/// `written` its writing. A corner joins the vertex its value names and,
/// where it writes as that vertex's first corner does, that corner's writing
/// vertex; a corner that writes its value another way, a zero with the other
/// sign or another text of the same number, and a NaN, which joins no value, is told
/// apart by its writing in a second map. Each weld is the one [`weld`] makes
/// under its identity, vertex for vertex. The second map stays empty where
/// no corner writes a value two ways and none is a NaN, and then the two
/// welds are the same.
///
/// # Panics
///
/// There are more corners than a `u32` counts.
#[must_use]
pub fn weld_both<K: Hash + Eq, W: Hash + Eq>(corners: usize, arity: u32, value: impl Fn(usize) -> Option<K>, written: impl Fn(usize) -> W) -> (Mesh, Mesh) {
    let count = u32::try_from(corners).expect("a mesh's corners fit a u32 count");
    let mut values: HashMap<K, u32, FxFinalBuild> = HashMap::with_capacity_and_hasher(corners / 2, FxFinalBuild::default());
    let mut apart: HashMap<W, u32, FxFinalBuild> = HashMap::with_hasher(FxFinalBuild::default());
    let (mut value_corners, mut value_first) = (Vec::with_capacity(corners), Vec::new());
    let (mut writing_corners, mut writing_first) = (Vec::with_capacity(corners), Vec::new());
    // For each value vertex, the writing vertex of its first corner.
    let mut writing_of: Vec<u32> = Vec::new();
    for c in 0..count {
        let w = written(c as usize);
        // The corner's value vertex, and whether an earlier corner met it.
        let (vertex, met) = match value(c as usize) {
            Some(key) => match values.entry(key) {
                Entry::Occupied(seen) => (*seen.get(), Some(true)),
                Entry::Vacant(new) => {
                    value_first.push(c);
                    (*new.insert((value_first.len() - 1) as u32), Some(false))
                }
            },
            None => {
                value_first.push(c);
                ((value_first.len() - 1) as u32, None)
            }
        };
        value_corners.push(vertex);
        let writing = match met {
            Some(false) => {
                writing_first.push(c);
                (writing_first.len() - 1) as u32
            }
            Some(true) if written(value_first[vertex as usize] as usize) == w => writing_of[vertex as usize],
            Some(true) | None => *apart.entry(w).or_insert_with(|| {
                writing_first.push(c);
                (writing_first.len() - 1) as u32
            }),
        };
        if met != Some(true) {
            writing_of.push(writing);
        }
        writing_corners.push(writing);
    }
    let by_value = Mesh { identity: Identity::SameValue, vertices: value_first.len(), corners: value_corners, offsets: None, arity, first: value_first };
    let by_writing = Mesh { identity: Identity::SameWriting, vertices: writing_first.len(), corners: writing_corners, offsets: None, arity, first: writing_first };
    (by_value, by_writing)
}

/// The welds of `corners` corners by equal value and by equal writing, the
/// weld by value made from the weld by writing: one pass over the corners
/// keyed by `written`, then each writing vertex's value, `value` of its
/// first corner, keyed once per vertex. Corners that write the same have the
/// same value, so each value vertex is a union of writing vertices, numbered
/// by its first; where no two writing vertices have one value, the two welds
/// are the same and the corners are not passed again. A NaN joins no value,
/// so each corner with one is a vertex of its own, which no union of
/// writing vertices gives: where a vertex has a NaN, the weld by value
/// takes its own pass. Each weld is the one [`weld`] makes under its
/// identity, vertex for vertex.
///
/// # Panics
///
/// There are more corners than a `u32` counts.
#[must_use]
pub fn weld_by_writing_first<K: Hash + Eq, W: Hash + Eq>(corners: usize, arity: u32, written: impl Fn(usize) -> W, value: impl Fn(usize) -> Option<K>) -> (Mesh, Mesh) {
    let by_writing = weld(corners, arity, Identity::SameWriting, |c| Some(written(c)));
    let mut values: HashMap<K, u32, FxFinalBuild> = HashMap::with_capacity_and_hasher(by_writing.vertices, FxFinalBuild::default());
    let mut first = Vec::with_capacity(by_writing.vertices);
    // For each writing vertex, its value vertex.
    let mut value_of: Vec<u32> = Vec::with_capacity(by_writing.vertices);
    let mut same = true;
    let mut nan = false;
    for (w, &c) in by_writing.first.iter().enumerate() {
        let Some(key) = value(c as usize) else {
            nan = true;
            break;
        };
        let v = *values.entry(key).or_insert_with(|| {
            first.push(c);
            (first.len() - 1) as u32
        });
        same &= v as usize == w;
        value_of.push(v);
    }
    if nan {
        return (weld(corners, arity, Identity::SameValue, value), by_writing);
    }
    let by_value = if same {
        Mesh { identity: Identity::SameValue, ..by_writing.clone() }
    } else {
        let joined = by_writing.corners.iter().map(|&w| value_of[w as usize]).collect();
        Mesh { identity: Identity::SameValue, vertices: first.len(), corners: joined, offsets: None, arity, first }
    };
    (by_value, by_writing)
}

/// The key by which a corner's three values weld under [`Identity::SameValue`]:
/// each value's 64-bit bits with `-0` read as `+0`; `None` where a value is a
/// NaN, which equals nothing.
#[must_use]
pub fn value_key(values: [f64; 3]) -> Option<[u64; 3]> {
    if values.iter().any(|v| v.is_nan()) {
        return None;
    }
    Some(values.map(|v| if v == 0.0 { 0 } else { v.to_bits() }))
}

/// A mesh file's format, as the mesh cut reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// An STL file: its facets, each a normal, three corners and an
    /// attribute.
    Stl,
    /// A PLY file: its elements' records in turn.
    Ply,
    /// A GLB file: its primitives' vertices and faces in its binary chunk.
    Glb,
    /// A primitive member: one mesh's vertices and triangles as a container
    /// lays them out, [`primitive`]'s bytes under its fields.
    Primitive,
}

impl Format {
    /// The format as a listing names it: `stl`, `ply`, `glb` or `primitive`.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Format::Stl => "stl",
            Format::Ply => "ply",
            Format::Glb => "glb",
            Format::Primitive => "primitive",
        }
    }
}

/// What a reading carries of the mesh the mesh cut read: its file's format,
/// whether the file writes its values as binary numbers, and how many
/// vertices and faces it writes, each of an STL's corners a vertex.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeshLayout {
    pub format: Format,
    pub binary: bool,
    pub vertices: u64,
    pub faces: u64,
}

/// A fold record's kind: a vertex.
pub(crate) const VERTEX: u32 = 0;
/// A fold record's kind: a face.
pub(crate) const FACE: u32 = 1;
/// A fold record's kind: a record of a PLY element that is neither.
pub(crate) const ELEMENT: u32 = 2;

/// One mesh unit's fold record: where the unit starts in the bytes the cut
/// read, its number among its element's records, how many corners it has (a
/// face's count, 0 for any other unit), the element it is a record of (an
/// STL's facets 0 and corners 1, a PLY's element by its position in the
/// header, a GLB's primitive by its position among every mesh's), and its
/// kind. Its fields have fixed positions in memory, so a store keeps it in
/// memory or in a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoldRecord {
    pub start: u64,
    pub index: u64,
    pub corners: u64,
    pub element: u32,
    pub kind: u32,
}

/// The layout of the file a mesh cut read, as its reader read it, through
/// which a fold's fields are read.
#[derive(Debug, PartialEq)]
pub enum Tables {
    Stl(crate::stl::Stl),
    Ply(crate::ply::Ply),
    Glb,
    /// A primitive member, its coordinates `width` bytes each.
    Primitive {
        width: usize,
    },
}

/// The folds of a mesh cut's units, one per unit, with the file's layout,
/// through which their fields are read.
#[derive(Clone, Debug)]
pub struct Folds {
    records: crate::spill::Store<FoldRecord>,
    tables: std::sync::Arc<Tables>,
}

impl Folds {
    /// How many folds there are, one per unit.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether there is no fold.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// The fold of unit `k`, its fields read from `bytes`, which must be the
    /// bytes the cut read; `None` past the last fold.
    #[must_use]
    pub fn get<'a>(&'a self, k: usize, bytes: &'a [u8]) -> Option<Fold<'a>> {
        Some(Fold { record: self.records.get(k)?, tables: &self.tables, bytes })
    }
}

/// One mesh unit's fold, as a body reads it: its record, the layout of its
/// file and the bytes the cut read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fold<'a> {
    pub record: &'a FoldRecord,
    tables: &'a Tables,
    bytes: &'a [u8],
}

/// The axis a field names: `x` or `nx` 0, `y` or `ny` 1, `z` or `nz` 2.
fn axis_of(name: &str) -> Option<usize> {
    match name {
        "x" | "nx" => Some(0),
        "y" | "ny" => Some(1),
        "z" | "nz" => Some(2),
        _ => None,
    }
}

impl Fold<'_> {
    /// The unit's role: a vertex, a face, or a PLY element's record.
    #[must_use]
    pub fn role(&self) -> crate::supertoken::Role {
        match self.record.kind {
            VERTEX => crate::supertoken::Role::Vertex,
            FACE => crate::supertoken::Role::Face,
            _ => crate::supertoken::Role::Element,
        }
    }

    /// The name of the element the unit is a record of: `vertex` and `face`
    /// for an STL's corners and facets and a GLB's vertices and triangles, a
    /// PLY element's name as its header writes it.
    #[must_use]
    pub fn element(&self) -> &str {
        match (self.tables, self.record.kind) {
            (Tables::Ply(ply), _) => ply.elements.get(self.record.element as usize).map_or("", |e| e.name.as_str()),
            (Tables::Stl(_) | Tables::Glb | Tables::Primitive { .. }, FACE) => "face",
            (Tables::Stl(_) | Tables::Glb | Tables::Primitive { .. }, _) => "vertex",
        }
    }

    /// The unit's field `name` as a number: `index` and a face's `corners`
    /// from its record; a vertex's `x`, `y` and `z`, an STL facet's `nx`,
    /// `ny`, `nz` and `attribute`, and a PLY record's scalar property by its
    /// own name, read from the bytes as the file writes them; `None` where
    /// the unit has no such field.
    ///
    /// # Panics
    ///
    /// A value the reader checked that no longer reads as a number, which
    /// bytes other than the ones the cut read would make.
    #[must_use]
    pub fn named(&self, name: &str) -> Option<f64> {
        let r = self.record;
        match name {
            "index" => return Some(r.index as f64),
            "corners" if r.kind == FACE => return Some(r.corners as f64),
            _ => {}
        }
        let start = r.start as usize;
        let float_at = |at: usize| -> Option<f64> {
            let raw = self.bytes.get(at..at + 4)?;
            Some(f64::from(f32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]])))
        };
        let checked = |w: Written<'_>| w.value().expect("a number the read checked");
        match self.tables {
            Tables::Stl(stl) => {
                let binary = stl.encoding == crate::stl::Encoding::Binary;
                match (r.kind, name, axis_of(name)) {
                    (VERTEX, "x" | "y" | "z", Some(axis)) if binary => float_at(start + 4 * axis),
                    (VERTEX, "x" | "y" | "z", Some(axis)) => {
                        let (k, c) = (r.index as usize / 3, r.index as usize % 3);
                        Some(checked(stl.number(self.bytes, k, 3 + 3 * c + axis)))
                    }
                    (FACE, "nx" | "ny" | "nz", Some(axis)) if binary => float_at(start + 4 * axis),
                    (FACE, "nx" | "ny" | "nz", Some(axis)) => Some(checked(stl.number(self.bytes, r.index as usize, axis))),
                    (FACE, "attribute", _) => stl.attribute(self.bytes, r.index as usize).map(f64::from),
                    _ => None,
                }
            }
            Tables::Ply(ply) => {
                let e = r.element as usize;
                let element = ply.elements.get(e)?;
                let p = element.property(name)?;
                match element.properties[p].kind {
                    crate::ply::Kind::Scalar(_) => Some(checked(ply.value(self.bytes, e, r.index as usize, p))),
                    crate::ply::Kind::List { .. } => None,
                }
            }
            Tables::Glb => match (r.kind, axis_of(name)) {
                (VERTEX, Some(axis)) if matches!(name, "x" | "y" | "z") => float_at(start + 4 * axis),
                _ => None,
            },
            Tables::Primitive { width } => match (r.kind, axis_of(name)) {
                (VERTEX, Some(axis)) if matches!(name, "x" | "y" | "z") && *width == 8 => {
                    let at = start + 8 * axis;
                    let raw = self.bytes.get(at..at + 8)?;
                    Some(f64::from_le_bytes([raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7]]))
                }
                (VERTEX, Some(axis)) if matches!(name, "x" | "y" | "z") => float_at(start + 4 * axis),
                _ => None,
            },
        }
    }

    /// The names of the unit's fields, in the order a listing gives them:
    /// `index`; a face's `corners`; a vertex's `x`, `y` and `z` and an STL
    /// facet's `nx`, `ny`, `nz` and, in a binary file, `attribute`; a PLY
    /// record's scalar properties by their own names, in its header's order.
    #[must_use]
    pub fn names(&self) -> Vec<&str> {
        let r = self.record;
        let mut names = vec!["index"];
        if r.kind == FACE {
            names.push("corners");
        }
        match self.tables {
            Tables::Stl(stl) if r.kind == FACE => {
                names.extend(["nx", "ny", "nz"]);
                if stl.encoding == crate::stl::Encoding::Binary {
                    names.push("attribute");
                }
            }
            Tables::Stl(_) | Tables::Glb | Tables::Primitive { .. } if r.kind == VERTEX => names.extend(["x", "y", "z"]),
            Tables::Stl(_) | Tables::Glb | Tables::Primitive { .. } => {}
            Tables::Ply(ply) => {
                if let Some(element) = ply.elements.get(r.element as usize) {
                    names.extend(element.properties.iter().filter(|p| matches!(p.kind, crate::ply::Kind::Scalar(_))).map(|p| p.name.as_str()));
                }
            }
        }
        names
    }
}

/// What a listing shows of a mesh unit's fold, as `name=value` pairs: the
/// name of the PLY element a unit of role `element` is a record of, then
/// each field [`Fold::names`] names with its value.
#[must_use]
pub fn fold_pairs(fold: &Fold<'_>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    if fold.record.kind == ELEMENT {
        out.push(("element".to_string(), fold.element().to_string()));
    }
    for name in fold.names() {
        if let Some(value) = fold.named(name) {
            out.push((name.to_string(), value.to_string()));
        }
    }
    out
}

/// The token kind of a binary value of `bits` bits, signed or not, a float
/// or not, big-endian where `big`.
///
/// # Panics
///
/// A width no sample form has, which no mesh format writes.
fn value_kind(bits: u32, signed: bool, float: bool, big: bool) -> crate::token::TokenKind {
    crate::token::TokenKind::Value(crate::samples::SampleForm::new(bits, signed, big, float).expect("every value a mesh file writes has a sample form"))
}

/// The token kind of a PLY value of type `s`, big-endian where `big`.
fn ply_value_kind(s: crate::ply::Scalar, big: bool) -> crate::token::TokenKind {
    use crate::ply::Scalar;
    match s {
        Scalar::I8 => value_kind(8, true, false, big),
        Scalar::U8 => value_kind(8, false, false, big),
        Scalar::I16 => value_kind(16, true, false, big),
        Scalar::U16 => value_kind(16, false, false, big),
        Scalar::I32 => value_kind(32, true, false, big),
        Scalar::U32 => value_kind(32, false, false, big),
        Scalar::F32 => value_kind(32, true, true, big),
        Scalar::F64 => value_kind(64, true, true, big),
    }
}

/// The token kind of a glTF component of type `c`, little-endian as GLB
/// writes every value.
fn gltf_value_kind(c: crate::gltf::Component) -> crate::token::TokenKind {
    use crate::gltf::Component;
    match c {
        Component::I8 => value_kind(8, true, false, false),
        Component::U8 => value_kind(8, false, false, false),
        Component::I16 => value_kind(16, true, false, false),
        Component::U16 => value_kind(16, false, false, false),
        Component::U32 => value_kind(32, false, false, false),
        Component::F32 => value_kind(32, true, true, false),
    }
}

/// The mesh cut: `input`'s bytes, an STL, a PLY or a GLB file, or a
/// primitive member its fields lay out ([`primitive`]), cut in place. Each
/// value the file writes as a binary number is one token of kind `value`
/// with its form; text, an ASCII file's, a PLY header's and a GLB's JSON
/// chunk's, is cut by the standard cut; and bytes with no value the mesh
/// reads, an STL's header, a GLB's chunk types and its bytes outside every
/// accessor a primitive reads, are each one token of kind `other`. Each face
/// record and each vertex record is a unit of role `face` or `vertex`, and a
/// record of a PLY element that is neither of role `element`, each with its
/// fold: an STL's facets are its partition with their corners as a layer of
/// vertices inside them, a PLY's records and a primitive member's vertices
/// and triangles its partition, and a GLB's vertices and triangles two
/// layers.
///
/// # Errors
///
/// Bytes that are not an STL, PLY or GLB file or a primitive member, as their
/// reader refuses them, or a store the system would not make or write.
pub fn cut(input: &crate::lens::CutInput<'_>) -> Result<crate::lens::Cutting, crate::spill::ReadError> {
    cut_with(input.bytes, input.fields, input.shapes, &crate::spill::Placement::Measured)
}

/// [`cut`] over `bytes`, carrying `fields`, under the declared `shapes`.
///
/// # Errors
///
/// What [`cut`] refuses.
pub fn cut_as(bytes: &[u8], fields: &[crate::detect::Field], shapes: &crate::custom::ShapeSet) -> Result<crate::lens::Cutting, crate::spill::ReadError> {
    cut_with(bytes, fields, shapes, &crate::spill::Placement::Measured)
}

/// [`cut_as`], with `place` deciding where each structure is kept. Every
/// structure is counted first and then written into a store made at its
/// count.
///
/// # Errors
///
/// What [`cut`] refuses.
pub(crate) fn cut_with(bytes: &[u8], fields: &[crate::detect::Field], shapes: &crate::custom::ShapeSet, place: &crate::spill::Placement) -> Result<crate::lens::Cutting, crate::spill::ReadError> {
    if crate::gltf::is_glb(bytes) {
        return glb_cut(bytes, shapes, place);
    }
    if crate::ply::opens_as_ply(bytes) {
        return ply_cut(bytes, shapes, place);
    }
    if crate::stl::is_binary(bytes) || crate::stl::opens_as_ascii(bytes) {
        return stl_cut(bytes, shapes, place);
    }
    if let Some((layout, width)) = primitive_layout(bytes, fields) {
        return primitive_cut(layout, width, place);
    }
    Err(crate::spill::ReadError::Invalid(
        "no mesh file: neither a binary STL's length, an ASCII STL's `solid`, a PLY header, a GLB header nor a primitive member's vertices and faces".to_string(),
    ))
}

/// The layout of `bytes`, carrying `fields`, where they are a mesh the mesh
/// cut reads: a GLB file, a PLY file, an STL file of ASCII text, a binary STL
/// as long as its count of facets makes it with every corner finite, or a
/// primitive member its fields lay out; `None` for bytes that are none of
/// them.
///
/// # Errors
///
/// Bytes that open as a mesh file and do not read as one, as its reader
/// refuses them, or a store the system would not make.
pub fn layout(bytes: &[u8], fields: &[crate::detect::Field]) -> Result<Option<MeshLayout>, crate::spill::ReadError> {
    if crate::gltf::is_glb(bytes) {
        return Ok(Some(GlbReading::of(bytes)?.layout()));
    }
    if crate::ply::opens_as_ply(bytes) {
        return Ok(Some(ply_layout(&crate::ply::read(bytes)?)));
    }
    if crate::stl::reads_as_binary(bytes) || crate::stl::opens_as_ascii(bytes) {
        return Ok(Some(stl_layout(&crate::stl::read(bytes)?)));
    }
    Ok(primitive_layout(bytes, fields).map(|(layout, _)| layout))
}

/// A primitive member's bytes and fields: each of `vertices`' three
/// coordinates as a 32-bit float or, where `wide`, a 64-bit one, then each
/// of `mesh`'s triangles as its three vertex indices, 32-bit and unsigned,
/// every number little-endian; the fields `vertices` and `faces` count them
/// and so lay the bytes out for the mesh cut.
///
/// # Errors
///
/// A mesh whose faces are not triangles, or whose vertices are not the ones
/// given.
pub fn primitive(vertices: &[[f64; 3]], wide: bool, mesh: &Mesh) -> Result<(Vec<u8>, Vec<crate::detect::Field>), String> {
    if mesh.faces() > 0 && (mesh.arity != 3 || mesh.offsets.is_some()) {
        return Err(format!("faces of {} corners, and a primitive member holds triangles", mesh.arity));
    }
    if mesh.vertices != vertices.len() {
        return Err(format!("{} vertices for a mesh of {}", vertices.len(), mesh.vertices));
    }
    let width = if wide { 8 } else { 4 };
    let mut bytes = Vec::with_capacity(vertices.len() * 3 * width + mesh.corners.len() * 4);
    for v in vertices {
        for &c in v {
            if wide {
                bytes.extend_from_slice(&c.to_le_bytes());
            } else {
                bytes.extend_from_slice(&(c as f32).to_le_bytes());
            }
        }
    }
    for &i in &mesh.corners {
        bytes.extend_from_slice(&i.to_le_bytes());
    }
    let fields = vec![crate::detect::Field::int("vertices", vertices.len() as u64), crate::detect::Field::int("faces", mesh.faces() as u64)];
    Ok((bytes, fields))
}

/// The layout of a mesh member, as [`primitive`] writes one: `fields` count
/// its `vertices` and `faces` and `bytes` contain them exactly; `None` for
/// bytes that the fields do not lay out as one.
pub(crate) fn member_layout(bytes: &[u8], fields: &[crate::detect::Field]) -> Option<MeshLayout> {
    primitive_layout(bytes, fields).map(|(layout, _)| layout)
}

/// The layout of a primitive member and its coordinates' width: `fields`
/// count its `vertices` and `faces`, one vertex or more, and `bytes` contain
/// that many coordinates of 4 or of 8 bytes and that many triangles of
/// 4-byte indices, and nothing else.
fn primitive_layout(bytes: &[u8], fields: &[crate::detect::Field]) -> Option<(MeshLayout, usize)> {
    let count = |name: &str| {
        fields.iter().find(|f| f.name == name).and_then(|f| match f.value {
            crate::detect::FieldValue::Integer(n) => Some(n),
            crate::detect::FieldValue::Number(_) | crate::detect::FieldValue::Text(_) | crate::detect::FieldValue::Flag(_) => None,
        })
    };
    let (vertices, faces) = (count("vertices")?, count("faces")?);
    let coordinates = (bytes.len() as u64).checked_sub(faces.checked_mul(12)?)?;
    let width = [4u64, 8].into_iter().find(|&w| vertices > 0 && vertices.checked_mul(3 * w) == Some(coordinates))?;
    Some((MeshLayout { format: Format::Primitive, binary: true, vertices, faces }, width as usize))
}

/// The mesh cut over a primitive member laid out as `layout`, its
/// coordinates `width` bytes each: each coordinate and each index a value,
/// each vertex and each triangle a unit, in order, the vertices before the
/// triangles.
fn primitive_cut(layout: MeshLayout, width: usize, place: &crate::spill::Placement) -> Result<crate::lens::Cutting, crate::spill::ReadError> {
    use crate::supertoken::{Role, SuperToken, UnitsWriter};
    use crate::token::Token;
    let (vertices, faces) = (layout.vertices as usize, layout.faces as usize);
    let coordinate = value_kind(8 * width as u32, true, true, false);
    let index = value_kind(32, false, false, false);
    let span = 3 * width;
    let start_of_faces = vertices * span;
    let mut tokens = crate::spill::Writer::placed(3 * (vertices + faces), place)?;
    for k in 0..3 * vertices {
        tokens.push(Token::new(coordinate, k * width, (k + 1) * width));
    }
    for k in 0..3 * faces {
        let at = start_of_faces + 4 * k;
        tokens.push(Token::new(index, at, at + 4));
    }
    let mut units = UnitsWriter::new(vertices + faces, place)?;
    for i in 0..vertices {
        let start = i * span;
        units.push(SuperToken { start, end: start + span, depth: 0, role: Role::Vertex }, FoldRecord { start: start as u64, index: i as u64, corners: 0, element: 0, kind: VERTEX });
    }
    for k in 0..faces {
        let start = start_of_faces + 12 * k;
        units.push(SuperToken { start, end: start + 12, depth: 0, role: Role::Face }, FoldRecord { start: start as u64, index: k as u64, corners: 3, element: 1, kind: FACE });
    }
    Ok(cutting(tokens.finish()?, units.finish()?, Vec::new(), Tables::Primitive { width }, layout, Vec::new()))
}

/// How far a read of `bytes` as a mesh file gets: a GLB's chunks as
/// [`crate::gltf::extent`] walks them, a PLY's records as
/// [`crate::ply::extent`] reads them, and otherwise an STL's facets as
/// [`crate::stl::extent`] reads them, 0 where no facet is whole.
#[must_use]
pub fn extent(bytes: &[u8]) -> usize {
    if crate::gltf::is_glb(bytes) {
        crate::gltf::extent(bytes)
    } else if crate::ply::opens_as_ply(bytes) {
        crate::ply::extent(bytes)
    } else {
        crate::stl::extent(bytes)
    }
}

/// The axis readings over `bytes`, the eight axes' bundle folded over the
/// standard cut's tokens as [`crate::yaml::profile`] folds it over any bytes.
#[must_use]
pub fn profile(bytes: &[u8]) -> crate::profile::Profile {
    crate::yaml::profile(bytes)
}

/// One mesh as [`bits`] prices it: each vertex's position as written, and
/// its faces.
struct Priced<'a> {
    positions: Vec<[Written<'a>; 3]>,
    mesh: Mesh,
}

/// The meshes of the mesh file `bytes`, as [`bits`] prices them.
fn priced(bytes: &[u8]) -> Result<Vec<Priced<'_>>, crate::spill::ReadError> {
    use crate::spill::ReadError;
    if crate::gltf::is_glb(bytes) {
        let parts = crate::gltf::glb(bytes)?;
        let doc = crate::gltf::document(&bytes[parts.json.0..parts.json.1])?;
        let buffer: &[u8] = match parts.bin {
            Some((start, end)) => &bytes[start..end],
            None => &[],
        };
        let mut meshes = Vec::new();
        for (m, primitives) in doc.meshes.iter().enumerate() {
            for (p, primitive) in primitives.iter().enumerate() {
                let mesh = doc.primitive_mesh(buffer, m, p).map_err(|why| ReadError::Invalid(format!("mesh {m}'s primitive {p}: {why}")))?;
                let position = primitive.attributes.iter().find(|(name, _)| name == "POSITION").map(|&(_, a)| a).ok_or_else(|| ReadError::Invalid(format!("mesh {m}'s primitive {p} has no POSITION")))?;
                let mut positions = Vec::with_capacity(mesh.vertices);
                for i in 0..mesh.vertices {
                    let mut v = [Written::Unsigned(0); 3];
                    for (j, c) in v.iter_mut().enumerate() {
                        *c = doc.component(buffer, position, i, j).map_err(|why| ReadError::Invalid(format!("mesh {m}'s primitive {p}: {why}")))?;
                    }
                    positions.push(v);
                }
                meshes.push(Priced { positions, mesh });
            }
        }
        return Ok(meshes);
    }
    if crate::ply::opens_as_ply(bytes) {
        let ply = crate::ply::read(bytes)?;
        let (mut positions, mut mesh) = (Vec::new(), Mesh { identity: Identity::Indexed, vertices: 0, corners: Vec::new(), offsets: None, arity: 0, first: Vec::new() });
        if let Some(e) = ply.element("vertex") {
            let element = &ply.elements[e];
            let axes = [element.property("x"), element.property("y"), element.property("z")];
            if let [Some(x), Some(y), Some(z)] = axes {
                positions = (0..element.count).map(|k| [x, y, z].map(|p| ply.value(bytes, e, k, p))).collect();
            }
        }
        if let Some(e) = ply.element("face")
            && let Some(p) = ply.elements[e].property("vertex_indices").or_else(|| ply.elements[e].property("vertex_index"))
        {
            let mut offsets = vec![0u32];
            for k in 0..ply.elements[e].count {
                for w in ply.list(bytes, e, k, p) {
                    let index = match w {
                        Written::Unsigned(n) => u32::try_from(n).map_err(|why| why.to_string()),
                        Written::Signed(n) => u32::try_from(n).map_err(|why| why.to_string()),
                        Written::Text(text) => text_value(text).and_then(|v| {
                            if v.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&v) { Ok(v as u32) } else { Err(format!("{v} is not a whole number that fits in a u32")) }
                        }),
                        Written::F32(_) | Written::F64(_) => Err("a float names no vertex".to_string()),
                    };
                    mesh.corners.push(index.map_err(|why| ReadError::Invalid(format!("face {k} names a vertex by {w:?}: {why}")))?);
                }
                offsets.push(u32::try_from(mesh.corners.len()).map_err(|why| ReadError::Invalid(format!("{} corners: {why}", mesh.corners.len())))?);
            }
            mesh.offsets = Some(offsets);
        }
        mesh.vertices = positions.len();
        mesh.first = (0..u32::try_from(positions.len()).map_err(|why| ReadError::Invalid(format!("{} vertices: {why}", positions.len())))?).collect();
        return Ok(vec![Priced { positions, mesh }]);
    }
    let stl = crate::stl::read(bytes)?;
    let corners = 3 * stl.facets;
    let positions: Vec<[Written<'_>; 3]> = (0..corners).map(|c| stl.corner(bytes, c / 3, c % 3)).collect();
    let by_value = weld(corners, 3, Identity::SameValue, |c| value_key(positions[c].map(|w| w.value().expect("a number the read checked"))));
    Ok(vec![Priced { positions, mesh: by_value }])
}

/// The bits of the meshes in the mesh file `bytes`, each priced by seam's
/// array coder at order 2 ([`crate::seam::adaptive_byte_bits_arrays`]) as
/// the cheaper of two readings of its vertices' positions and of two of its
/// faces' indices. A position is read as stored, a binary number in its own
/// width and an ASCII one as its text and a space, or, where every position
/// is a binary float, each axis's bits XOR the vertex before's; an index as
/// stored, 32 bits, or as the zigzag of its difference from the index
/// before, in LEB128. An STL's mesh is its corners welded by value, a PLY's
/// its own vertices and faces, and a GLB's each primitive's.
///
/// # Errors
///
/// Bytes that are not a mesh file, as their reader refuses them.
///
/// # Panics
///
/// A number the read checked that no longer reads, which bytes other than
/// the ones read would make.
pub fn bits(bytes: &[u8]) -> Result<f64, crate::spill::ReadError> {
    let coded = |b: &[u8]| crate::seam::adaptive_byte_bits_arrays(b, 2);
    let mut total = 0.0;
    for Priced { positions, mesh } in priced(bytes)? {
        let (mut stored, mut predicted, mut floats) = (Vec::new(), Vec::new(), true);
        let mut before = [0u64; 3];
        for &v in mesh.first.iter().map(|&c| &positions[c as usize]) {
            for (axis, w) in v.into_iter().enumerate() {
                match w {
                    Written::F32(bits) => {
                        stored.extend_from_slice(&bits.to_le_bytes());
                        predicted.extend_from_slice(&(bits ^ before[axis] as u32).to_le_bytes());
                        before[axis] = u64::from(bits);
                    }
                    Written::F64(bits) => {
                        stored.extend_from_slice(&bits.to_le_bytes());
                        predicted.extend_from_slice(&(bits ^ before[axis]).to_le_bytes());
                        before[axis] = bits;
                    }
                    Written::Signed(n) => {
                        stored.extend_from_slice(&n.to_le_bytes());
                        floats = false;
                    }
                    Written::Unsigned(n) => {
                        stored.extend_from_slice(&n.to_le_bytes());
                        floats = false;
                    }
                    Written::Text(text) => {
                        stored.extend_from_slice(text);
                        stored.push(b' ');
                        floats = false;
                    }
                }
            }
        }
        total += if floats { coded(&stored).min(coded(&predicted)) } else { coded(&stored) };
        if !mesh.corners.is_empty() {
            let (mut plain, mut deltas, mut last) = (Vec::with_capacity(4 * mesh.corners.len()), Vec::new(), 0i64);
            for &c in &mesh.corners {
                plain.extend_from_slice(&c.to_le_bytes());
                let d = i64::from(c) - last;
                let mut zigzag = ((d << 1) ^ (d >> 63)) as u64;
                while zigzag >= 0x80 {
                    deltas.push((zigzag & 0x7F) as u8 | 0x80);
                    zigzag >>= 7;
                }
                deltas.push(zigzag as u8);
                last = i64::from(c);
            }
            total += coded(&plain).min(coded(&deltas));
        }
    }
    Ok(total)
}

/// The layout of the STL file read as `stl`: each facet a face and each of
/// its corners a vertex.
fn stl_layout(stl: &crate::stl::Stl) -> MeshLayout {
    MeshLayout { format: Format::Stl, binary: stl.encoding == crate::stl::Encoding::Binary, vertices: 3 * stl.facets as u64, faces: stl.facets as u64 }
}

/// The layout of the PLY file read as `ply`: its `vertex` and `face`
/// elements' records.
fn ply_layout(ply: &crate::ply::Ply) -> MeshLayout {
    let count = |name: &str| ply.elements.iter().filter(|e| e.name == name).map(|e| e.count as u64).sum();
    MeshLayout { format: Format::Ply, binary: ply.format != crate::ply::Format::Ascii, vertices: count("vertex"), faces: count("face") }
}

/// A partition's or a layer's units, with their fold records.
type Units = (crate::spill::Store<crate::supertoken::SuperToken>, crate::spill::Store<FoldRecord>);

/// Units in order of their starts, each its start, its end, and its fold's
/// element and index.
type Spans<'r> = Box<dyn Iterator<Item = (usize, usize, (u32, u64))> + 'r>;

/// The cutting of a mesh: its tokens, its partition and layers with their
/// folds, read through `tables`, and its layout.
fn cutting(tokens: crate::spill::Store<crate::token::Token>, partition: Units, layers: Vec<(&'static str, Units)>, tables: Tables, layout: MeshLayout, notes: Vec<String>) -> crate::lens::Cutting {
    let tables = std::sync::Arc::new(tables);
    let folds = |records| crate::supertoken::Folds::Mesh(Folds { records, tables: std::sync::Arc::clone(&tables) });
    let (units, records) = partition;
    crate::lens::Cutting {
        tokens: crate::repeats::Grammar::flat(tokens),
        supertokens: units,
        folds: folds(records),
        layers: layers.into_iter().map(|(name, (units, records))| crate::supertoken::Layer::new(name, units, folds(records))).collect(),
        layout: Some(crate::lens::Layout::Mesh(layout)),
        axes: None,
        notes,
    }
}

/// The tokens of a binary STL of `len` bytes: its header one token of kind
/// `other`, its facet count a value, each facet's twelve floats and its
/// attribute values, and bytes past the last facet one token of kind
/// `other`.
fn stl_binary_tokens(stl: &crate::stl::Stl, len: usize, mut each: impl FnMut(crate::token::Token)) {
    use crate::token::{Token, TokenKind};
    let (count, float, attribute) = (value_kind(32, false, false, false), value_kind(32, true, true, false), value_kind(16, false, false, false));
    each(Token::new(TokenKind::Other, 0, 80));
    each(Token::new(count, 80, crate::stl::HEAD));
    for k in 0..stl.facets {
        let at = crate::stl::HEAD + k * crate::stl::FACET;
        for n in 0..crate::stl::NUMBERS {
            each(Token::new(float, at + 4 * n, at + 4 * n + 4));
        }
        each(Token::new(attribute, at + 48, at + crate::stl::FACET));
    }
    if stl.read < len {
        each(Token::new(TokenKind::Other, stl.read, len));
    }
}

/// The mesh cut over an STL file.
fn stl_cut(bytes: &[u8], shapes: &crate::custom::ShapeSet, place: &crate::spill::Placement) -> Result<crate::lens::Cutting, crate::spill::ReadError> {
    use crate::supertoken::{Role, SuperToken, UnitsWriter};
    let stl = crate::stl::read(bytes)?;
    let binary = stl.encoding == crate::stl::Encoding::Binary;
    let tokens = if binary {
        let mut count = 0usize;
        stl_binary_tokens(&stl, bytes.len(), |_| count += 1);
        let mut tokens = crate::spill::Writer::placed(count, place)?;
        stl_binary_tokens(&stl, bytes.len(), |t| {
            tokens.push(t);
        });
        tokens.finish()?
    } else {
        crate::lexer::lex_stored_as::<crate::lexer::Standard>(bytes, shapes, place)?
    };
    let mut faces = UnitsWriter::new(stl.facets, place)?;
    let mut corners = UnitsWriter::new(3 * stl.facets, place)?;
    for k in 0..stl.facets {
        let (start, end) = stl.record(k);
        faces.push(SuperToken { start, end, depth: 0, role: Role::Face }, FoldRecord { start: start as u64, index: k as u64, corners: 3, element: 0, kind: FACE });
        for c in 0..3 {
            let (cs, ce) = if binary { (start + 12 + 12 * c, start + 24 + 12 * c) } else { (stl.number_span(k, 3 + 3 * c).0, stl.number_span(k, 5 + 3 * c).1) };
            corners.push(SuperToken { start: cs, end: ce, depth: 1, role: Role::Vertex }, FoldRecord { start: cs as u64, index: (3 * k + c) as u64, corners: 0, element: 1, kind: VERTEX });
        }
    }
    let layout = stl_layout(&stl);
    Ok(cutting(tokens, faces.finish()?, vec![("vertices", corners.finish()?)], Tables::Stl(stl), layout, Vec::new()))
}

/// How many items a list's count says, as the PLY reader checked it.
fn list_len(count: Written<'_>) -> usize {
    match count {
        Written::Unsigned(n) => usize::try_from(n).expect("a list the read checked fits in memory"),
        Written::Signed(n) => usize::try_from(n).expect("a list count the read checked is not negative"),
        Written::F32(_) | Written::F64(_) | Written::Text(_) => panic!("a list count the read checked is an integer"),
    }
}

/// The value tokens of a binary PLY body, record by record: each scalar
/// property one token, each list its count and then its items.
fn ply_value_tokens(ply: &crate::ply::Ply, bytes: &[u8], mut each: impl FnMut(crate::token::Token)) {
    use crate::ply::Kind;
    use crate::token::Token;
    let big = ply.format == crate::ply::Format::BinaryBig;
    for (e, element) in ply.elements.iter().enumerate() {
        for k in 0..element.count {
            let (mut at, _) = ply.record(e, k);
            for property in &element.properties {
                match property.kind {
                    Kind::Scalar(s) => {
                        each(Token::new(ply_value_kind(s, big), at, at + s.bytes()));
                        at += s.bytes();
                    }
                    Kind::List { count, item } => {
                        let n = list_len(count.read(bytes, at, big).expect("a list count the read checked"));
                        each(Token::new(ply_value_kind(count, big), at, at + count.bytes()));
                        at += count.bytes();
                        for _item in 0..n {
                            each(Token::new(ply_value_kind(item, big), at, at + item.bytes()));
                            at += item.bytes();
                        }
                    }
                }
            }
        }
    }
}

/// The mesh cut over a PLY file.
fn ply_cut(bytes: &[u8], shapes: &crate::custom::ShapeSet, place: &crate::spill::Placement) -> Result<crate::lens::Cutting, crate::spill::ReadError> {
    use crate::supertoken::{Role, SuperToken, UnitsWriter};
    use crate::token::{Token, TokenKind};
    let ply = crate::ply::read(bytes)?;
    let binary = ply.format != crate::ply::Format::Ascii;
    let tokens = if binary {
        let header = crate::lexer::lex_with_shapes_as::<crate::lexer::Standard>(&bytes[..ply.body], shapes);
        let tail = ply.read < bytes.len();
        let mut count = header.len() + usize::from(tail);
        ply_value_tokens(&ply, bytes, |_| count += 1);
        let mut tokens = crate::spill::Writer::placed(count, place)?;
        for t in header {
            tokens.push(t);
        }
        ply_value_tokens(&ply, bytes, |t| {
            tokens.push(t);
        });
        if tail {
            tokens.push(Token::new(TokenKind::Other, ply.read, bytes.len()));
        }
        tokens.finish()?
    } else {
        crate::lexer::lex_stored_as::<crate::lexer::Standard>(bytes, shapes, place)?
    };
    let records: usize = ply.elements.iter().map(|e| e.count).sum();
    let mut units = UnitsWriter::new(records, place)?;
    for (e, element) in ply.elements.iter().enumerate() {
        let (role, kind) = match element.name.as_str() {
            "vertex" => (Role::Vertex, VERTEX),
            "face" => (Role::Face, FACE),
            _ => (Role::Element, ELEMENT),
        };
        let list = element.property("vertex_indices").or_else(|| element.property("vertex_index"));
        for k in 0..element.count {
            let (start, end) = ply.record(e, k);
            let corners = match (kind, list) {
                (FACE, Some(p)) => ply.list(bytes, e, k, p).len() as u64,
                _ => 0,
            };
            units.push(SuperToken { start, end, depth: 0, role }, FoldRecord { start: start as u64, index: k as u64, corners, element: e as u32, kind });
        }
    }
    let layout = ply_layout(&ply);
    Ok(cutting(tokens, units.finish()?, Vec::new(), Tables::Ply(ply), layout, Vec::new()))
}

/// An accessor whose elements are in a GLB's binary chunk: where its first
/// element starts in the file, its elements' stride, how many there are, and
/// its components' count and type.
#[derive(Clone, Copy, Debug)]
struct Held {
    base: usize,
    stride: usize,
    count: usize,
    width: usize,
    component: crate::gltf::Component,
}

impl Held {
    /// Where element `i` starts in the file.
    fn at(&self, i: usize) -> usize {
        self.base + i * self.stride
    }
}

/// Accessor `a` of `doc` as it is in the binary chunk `bin` of a GLB; why
/// not, where the file has no binary chunk or the accessor's elements are
/// elsewhere or past its view.
fn held(doc: &crate::gltf::Gltf, a: usize, bin: Option<(usize, usize)>) -> Result<Held, String> {
    let bin = bin.ok_or_else(|| format!("accessor {a}'s elements are in a binary chunk the file does not have"))?;
    let accessor = doc.accessors.get(a).ok_or_else(|| format!("no accessor {a}"))?;
    let v = accessor.view.ok_or_else(|| format!("accessor {a} has no buffer view; its elements are zeros"))?;
    let view = doc.views.get(v).ok_or_else(|| format!("accessor {a} names buffer view {v}, which the document lacks"))?;
    if view.buffer != 0 {
        return Err(format!("accessor {a}'s view {v} is in buffer {}, outside the binary chunk", view.buffer));
    }
    if accessor.count > 0 {
        doc.element_at(a, accessor.count - 1)?;
    }
    let element = accessor.width * accessor.component.bytes();
    let stride = match view.stride {
        Some(stride) => stride,
        None => element,
    };
    if bin.0 + view.offset + view.length > bin.1 {
        return Err(format!("accessor {a}'s view {v} runs past the binary chunk"));
    }
    Ok(Held { base: bin.0 + view.offset + accessor.offset, stride, count: accessor.count, width: accessor.width, component: accessor.component })
}

/// Gives `each` every span of `streams`, each stream's spans in order of
/// their starts, merged in order of their starts; a span that starts before
/// the last one given ends is passed over.
fn merged<T: Copy>(streams: &mut [&mut dyn Iterator<Item = (usize, usize, T)>], mut each: impl FnMut(usize, usize, T)) {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let mut heads: Vec<Option<(usize, usize, T)>> = streams.iter_mut().map(|s| s.next()).collect();
    let mut heap: BinaryHeap<Reverse<(usize, usize)>> = heads.iter().enumerate().filter_map(|(s, head)| head.map(|(start, _, _)| Reverse((start, s)))).collect();
    let mut last_end = 0usize;
    while let Some(Reverse((_, s))) = heap.pop() {
        let Some((start, end, payload)) = heads[s] else { continue };
        if start >= last_end {
            each(start, end, payload);
            last_end = end;
        }
        heads[s] = streams[s].next();
        if let Some((next, _, _)) = heads[s] {
            heap.push(Reverse((next, s)));
        }
    }
}

/// What the mesh cut reads of a GLB: its chunks, its document, the
/// accessors its primitives read as they are in the binary chunk, and why each
/// one it cannot read is passed over.
struct GlbReading {
    glb: crate::gltf::Glb,
    /// Each accessor a primitive reads that is in the binary chunk, once.
    values: Vec<Held>,
    /// For each primitive, in order over every mesh: its `POSITION`
    /// accessor and, for a primitive of triangles, its indices' accessor or
    /// `None` where its vertices are its corners in order.
    primitives: Vec<(Held, Option<Option<Held>>)>,
    notes: Vec<String>,
}

impl GlbReading {
    fn of(bytes: &[u8]) -> Result<GlbReading, crate::spill::ReadError> {
        let glb = crate::gltf::glb(bytes)?;
        let doc = crate::gltf::document(&bytes[glb.json.0..glb.json.1])?;
        let mut notes = Vec::new();
        let mut used: Vec<usize> = Vec::new();
        let mut primitives = Vec::new();
        let bin = glb.bin;
        for (m, mesh) in doc.meshes.iter().enumerate() {
            for (p, primitive) in mesh.iter().enumerate() {
                used.extend(primitive.attributes.iter().map(|&(_, a)| a));
                used.extend(primitive.indices);
                let Some(&(_, position)) = primitive.attributes.iter().find(|(name, _)| name == "POSITION") else {
                    notes.push(format!("mesh {m}'s primitive {p} has no POSITION, so it has no vertex"));
                    continue;
                };
                let positions = match held(&doc, position, bin) {
                    Ok(h) if h.component == crate::gltf::Component::F32 && h.width == 3 => h,
                    Ok(_) => {
                        notes.push(format!("mesh {m}'s primitive {p}: its POSITION is not three floats"));
                        continue;
                    }
                    Err(why) => {
                        notes.push(format!("mesh {m}'s primitive {p}: {why}"));
                        continue;
                    }
                };
                // A face is a triangle of a primitive of triangles, mode 4.
                let faces = match (primitive.mode, primitive.indices) {
                    (4, Some(a)) => match held(&doc, a, bin) {
                        Ok(h) => Some(Some(h)),
                        Err(why) => {
                            notes.push(format!("mesh {m}'s primitive {p}'s indices: {why}"));
                            None
                        }
                    },
                    (4, None) => Some(None),
                    _ => None,
                };
                primitives.push((positions, faces));
            }
        }
        used.sort_unstable();
        used.dedup();
        let mut values = Vec::with_capacity(used.len());
        for a in used {
            match held(&doc, a, bin) {
                Ok(h) => values.push(h),
                Err(why) => notes.push(format!("{why}, so its values are not tokens")),
            }
        }
        Ok(GlbReading { glb, values, primitives, notes })
    }

    /// The layout of the GLB: every primitive's vertices and triangles.
    fn layout(&self) -> MeshLayout {
        MeshLayout {
            format: Format::Glb,
            binary: true,
            vertices: self.primitives.iter().map(|(positions, _)| positions.count as u64).sum(),
            faces: (0..self.primitives.len()).map(|p| self.triangles(p).count() as u64).sum(),
        }
    }

    /// The vertices of primitive `p`: each one's `POSITION` element.
    fn vertices(&self, p: usize) -> impl Iterator<Item = (usize, usize, (u32, u64))> + '_ {
        let positions = self.primitives[p].0;
        (0..positions.count).map(move |i| (positions.at(i), positions.at(i) + 12, (p as u32, i as u64)))
    }

    /// The triangles of primitive `p`: each one's three indices, or its
    /// three corners' `POSITION` elements where the primitive has none.
    fn triangles(&self, p: usize) -> impl Iterator<Item = (usize, usize, (u32, u64))> + '_ {
        let (positions, faces) = self.primitives[p];
        let (over, size) = match faces {
            Some(Some(indices)) => (Some(indices), indices.component.bytes()),
            Some(None) => (Some(positions), 12),
            None => (None, 0),
        };
        let count = over.map_or(0, |h| h.count / 3);
        (0..count).map(move |t| {
            let h = over.expect("a primitive with triangles");
            (h.at(3 * t), h.at(3 * t + 2) + size, (p as u32, t as u64))
        })
    }
}

/// The tokens of a GLB, chunk by chunk: each chunk's length a value and its
/// type one token of kind `other`; the JSON chunk's text by the standard
/// cut, `json` its tokens in place; in the binary chunk each component of
/// every accessor a primitive reads a value, and every stretch between them
/// one token of kind `other`; any other chunk's data one token of kind
/// `other`.
fn glb_tokens(bytes: &[u8], reading: &GlbReading, json: &[crate::token::Token], mut each: impl FnMut(crate::token::Token)) {
    use crate::token::{Token, TokenKind};
    let word = value_kind(32, false, false, false);
    each(Token::new(TokenKind::Other, 0, 4));
    each(Token::new(word, 4, 8));
    each(Token::new(word, 8, 12));
    let mut at = 12usize;
    while at + 8 <= bytes.len() {
        let size = u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as usize;
        let (start, end) = (at + 8, (at + 8 + size).min(bytes.len()));
        each(Token::new(word, at, at + 4));
        each(Token::new(TokenKind::Other, at + 4, start));
        if (start, end) == reading.glb.json {
            for &t in json {
                each(t);
            }
        } else if Some((start, end)) == reading.glb.bin {
            let mut cursor = start;
            let mut streams: Vec<_> = reading
                .values
                .iter()
                .map(|h| {
                    let size = h.component.bytes();
                    (0..h.count).flat_map(move |i| (0..h.width).map(move |j| (h.at(i) + j * size, h.at(i) + (j + 1) * size, h.component)))
                })
                .collect();
            let mut refs: Vec<&mut dyn Iterator<Item = (usize, usize, crate::gltf::Component)>> = streams.iter_mut().map(|s| s as &mut dyn Iterator<Item = _>).collect();
            merged(&mut refs, |s, e, component| {
                if s > cursor {
                    each(Token::new(TokenKind::Other, cursor, s));
                }
                each(Token::new(gltf_value_kind(component), s, e));
                cursor = e;
            });
            if cursor < end {
                each(Token::new(TokenKind::Other, cursor, end));
            }
        } else if start < end {
            each(Token::new(TokenKind::Other, start, end));
        }
        at = end;
    }
    if at < bytes.len() {
        each(Token::new(TokenKind::Other, at, bytes.len()));
    }
}

/// The units of one of a GLB's layers, `spans` each primitive's in order,
/// merged in order of their starts, a unit that overlaps the one before
/// passed over, each of `role` with its fold of `kind` and `corners`.
fn glb_units<'r>(reading: &'r GlbReading, spans: impl Fn(usize) -> Spans<'r>, role: crate::supertoken::Role, kind: u32, corners: u64, place: &crate::spill::Placement) -> Result<Units, crate::spill::ReadError> {
    use crate::supertoken::{SuperToken, UnitsWriter};
    let walk = |each: &mut dyn FnMut(usize, usize, (u32, u64))| {
        let mut streams: Vec<_> = (0..reading.primitives.len()).map(&spans).collect();
        let mut refs: Vec<&mut dyn Iterator<Item = (usize, usize, (u32, u64))>> = streams.iter_mut().map(|s| s.as_mut() as &mut dyn Iterator<Item = _>).collect();
        merged(&mut refs, each);
    };
    let mut count = 0usize;
    walk(&mut |_, _, _| count += 1);
    let mut units = UnitsWriter::new(count, place)?;
    walk(&mut |start, end, (element, index)| {
        units.push(SuperToken { start, end, depth: 0, role }, FoldRecord { start: start as u64, index, corners, element, kind });
    });
    Ok(units.finish()?)
}

/// The mesh cut over a GLB file.
fn glb_cut(bytes: &[u8], shapes: &crate::custom::ShapeSet, place: &crate::spill::Placement) -> Result<crate::lens::Cutting, crate::spill::ReadError> {
    use crate::supertoken::Role;
    let reading = GlbReading::of(bytes)?;
    let (json_start, json_end) = reading.glb.json;
    let mut json = crate::lexer::lex_with_shapes_as::<crate::lexer::Standard>(&bytes[json_start..json_end], shapes);
    for t in &mut json {
        t.shift(json_start);
    }
    let mut count = 0usize;
    glb_tokens(bytes, &reading, &json, |_| count += 1);
    let mut tokens = crate::spill::Writer::placed(count, place)?;
    glb_tokens(bytes, &reading, &json, |t| {
        tokens.push(t);
    });
    let tokens = tokens.finish()?;
    let vertices = glb_units(&reading, |p| Box::new(reading.vertices(p)), Role::Vertex, VERTEX, 0, place)?;
    let faces = glb_units(&reading, |p| Box::new(reading.triangles(p)), Role::Face, FACE, 3, place)?;
    let layout = reading.layout();
    let empty = crate::supertoken::UnitsWriter::<FoldRecord>::new(0, place)?.finish()?;
    let notes = reading.notes.clone();
    Ok(cutting(tokens, empty, vec![("vertices", vertices), ("faces", faces)], Tables::Glb, layout, notes))
}

#[cfg(test)]
mod tests {
    use super::{Identity, Written, value_key, weld};

    /// Six corners, two triangles: a point written as zero and as negative
    /// zero, a point written the same way twice, and two corners with a NaN.
    fn corners() -> Vec<[f32; 3]> {
        vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [f32::NAN, 0.0, 0.0], [-0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [f32::NAN, 0.0, 0.0]]
    }

    /// Under [`Identity::Apart`] each corner is a vertex; welded by writing,
    /// the two zeros stay separate and the NaN corners, whose bits are the
    /// same, join; welded by value, the zeros join and no NaN joins anything.
    #[test]
    fn each_identity_tells_the_corners_apart_as_it_says() {
        let written: Vec<[Written<'_>; 3]> = corners().iter().map(|c| c.map(|v| Written::F32(v.to_bits()))).collect();
        let values: Vec<[f64; 3]> = corners().iter().map(|c| c.map(f64::from)).collect();
        let apart = weld::<u8>(6, 3, Identity::Apart, |_| None);
        assert_eq!((apart.vertices, apart.faces()), (6, 2));
        let by_writing = weld(6, 3, Identity::SameWriting, |c| Some(written[c]));
        assert_eq!(by_writing.corners, vec![0, 1, 2, 3, 1, 2]);
        assert_eq!(by_writing.first, vec![0, 1, 2, 3]);
        let by_value = weld(6, 3, Identity::SameValue, |c| value_key(values[c]));
        assert_eq!(by_value.corners, vec![0, 1, 2, 0, 1, 3]);
        assert_eq!(by_value.face(1), &[0, 1, 3]);
    }

    /// The one pass keyed by value, and the weld by value made from the weld
    /// by writing, each give each identity's own weld, vertex for vertex:
    /// over the zeros and NaNs, over text that writes one number two ways, a
    /// NaN first, and corners that each write a value once.
    #[test]
    fn one_pass_welds_as_each_identity_does() {
        let bits: Vec<[Written<'_>; 3]> = corners().iter().map(|c| c.map(|v| Written::F32(v.to_bits()))).collect();
        let texts: [&[u8]; 6] = [b"1", b"nan", b"1.0", b"2", b"1", b"1.0"];
        let text: Vec<[Written<'_>; 3]> = texts.iter().map(|&t| [Written::Text(t), Written::Text(b"0"), Written::Text(b"0")]).collect();
        let nan_first: Vec<[Written<'_>; 3]> = bits.iter().rev().copied().collect();
        let distinct: Vec<[Written<'_>; 3]> = [1.5f32, 2.5, 3.5, 4.5, 5.5, 6.5].iter().map(|v| [Written::F32(v.to_bits()), Written::F32(0), Written::F32(0)]).collect();
        for written in [&bits, &text, &nan_first, &distinct] {
            let values: Vec<[f64; 3]> = written.iter().map(|p| p.map(|w| w.value().expect("a number"))).collect();
            let (by_value, by_writing) = super::weld_both(6, 3, |c| value_key(values[c]), |c| written[c]);
            assert_eq!(by_value, weld(6, 3, Identity::SameValue, |c| value_key(values[c])));
            assert_eq!(by_writing, weld(6, 3, Identity::SameWriting, |c| Some(written[c])));
            assert_eq!(super::weld_by_writing_first(6, 3, |c| written[c], |c| value_key(values[c])), (by_value, by_writing));
        }
        let no_nan: Vec<[Written<'_>; 3]> = bits.iter().copied().filter(|p| !matches!(p[0], Written::F32(b) if f32::from_bits(b).is_nan())).chain(bits[..2].iter().copied()).collect();
        let values: Vec<[f64; 3]> = no_nan.iter().map(|p| p.map(|w| w.value().expect("a number"))).collect();
        let (by_value, by_writing) = super::weld_by_writing_first(6, 3, |c| no_nan[c], |c| value_key(values[c]));
        assert_eq!((by_value.vertices, by_writing.vertices), (2, 3));
        assert_eq!(by_value, weld(6, 3, Identity::SameValue, |c| value_key(values[c])));
        assert_eq!(by_writing, weld(6, 3, Identity::SameWriting, |c| Some(no_nan[c])));
        let values: Vec<[f64; 3]> = distinct.iter().map(|p| p.map(|w| w.value().expect("a number"))).collect();
        let (by_value, by_writing) = super::weld_both(6, 3, |c| value_key(values[c]), |c| distinct[c]);
        assert_eq!((by_value.corners, by_value.first), (by_writing.corners, by_writing.first));
    }
}

/// The mesh cut, its members and its detection over files made in memory.
#[cfg(test)]
mod cut_tests {
    use super::{Format, MeshLayout, cut_as, fold_pairs, layout};
    use crate::custom::ShapeSet;
    use crate::detect::{Category, Field};
    use crate::lens::{Cutting, Layout};
    use crate::supertoken::{Folds, Role, UnitFold};
    use crate::token::TokenKind;

    /// A binary STL of two facets under `header`: the first faces up from
    /// three corners, the second faces down from the same three in another
    /// order, its first corner written as negative zero, with attribute 7.
    fn binary_stl(header: &[u8]) -> Vec<u8> {
        let mut b = header.to_vec();
        b.resize(80, b' ');
        b.extend(2u32.to_le_bytes());
        let facets: [([f32; 3], [[f32; 3]; 3], u16); 2] =
            [([0.0, 0.0, 1.0], [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], 0), ([0.0, 0.0, -1.0], [[-0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]], 7)];
        for (normal, corners, attribute) in facets {
            for v in std::iter::once(normal).chain(corners) {
                for c in v {
                    b.extend(c.to_le_bytes());
                }
            }
            b.extend(attribute.to_le_bytes());
        }
        b
    }

    /// An ASCII PLY of three colored vertices, a face and an edge.
    const PLY: &[u8] = b"ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nelement face 1\nproperty list uchar int vertex_indices\nelement edge 1\nproperty int vertex1\nproperty int vertex2\nend_header\n0 0 0 255\n1 0 0 0\n0 1 0 9\n3 0 1 2\n0 1\n";

    /// Whether the tokens of `cutting` cover `len` bytes in order, each
    /// starting where the one before ends.
    fn covers(cutting: &Cutting, len: usize) -> bool {
        let tokens = cutting.flat_tokens();
        tokens.windows(2).all(|w| w[0].end() == w[1].start()) && tokens.first().is_some_and(|t| t.start() == 0) && tokens.last().is_some_and(|t| t.end() == len)
    }

    /// Field `name` of the fold of unit `k` of `folds`, read from `bytes`.
    fn field(folds: &Folds, bytes: &[u8], k: usize, name: &str) -> Option<f64> {
        match folds.get(k, bytes) {
            Some(UnitFold::Mesh(fold)) => fold.named(name),
            other => panic!("unit {k} has no mesh fold: {other:?}"),
        }
    }

    /// What a listing shows of the fold of unit `k` of `folds`.
    fn pairs(folds: &Folds, bytes: &[u8], k: usize) -> Vec<(String, String)> {
        match folds.get(k, bytes) {
            Some(UnitFold::Mesh(fold)) => fold_pairs(&fold),
            other => panic!("unit {k} has no mesh fold: {other:?}"),
        }
    }

    fn shown(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|&(n, v)| (n.to_string(), v.to_string())).collect()
    }

    /// A binary STL cuts into its header, its count and every number a value
    /// of its own form, its facets the partition and their corners a layer
    /// of vertices, each fold reading the file's numbers by name.
    #[test]
    fn a_binary_stl_cuts_into_values_with_its_facets_and_corners_as_units() {
        let b = binary_stl(b"made in a test");
        let cutting = cut_as(&b, &[], &ShapeSet::new()).expect("cuts");
        assert!(covers(&cutting, b.len()));
        let tokens = cutting.flat_tokens();
        assert_eq!(tokens.len(), 2 + 2 * 13);
        assert_eq!((tokens[0].kind, tokens[0].start(), tokens[0].end()), (TokenKind::Other, 0, 80));
        let float = TokenKind::Value(crate::samples::SampleForm::new(32, true, false, true).expect("a form"));
        assert_eq!((tokens[2].kind, tokens[2].start()), (float, 84));
        assert_eq!(tokens[14].kind, TokenKind::Value(crate::samples::SampleForm::new(16, false, false, false).expect("a form")));
        let faces: Vec<(usize, usize, Role)> = cutting.supertokens.as_slice().iter().map(|u| (u.start, u.end, u.role)).collect();
        assert_eq!(faces, vec![(84, 134, Role::Face), (134, 184, Role::Face)]);
        assert_eq!(cutting.layers.len(), 1);
        let corners = &cutting.layers[0];
        assert_eq!((&*corners.name, corners.units.len()), ("vertices", 6));
        assert_eq!((corners.units.as_slice()[1].start, corners.units.as_slice()[1].end, corners.units.as_slice()[1].role), (108, 120, Role::Vertex));
        assert_eq!(field(&cutting.folds, &b, 0, "nz"), Some(1.0));
        assert_eq!(field(&cutting.folds, &b, 1, "nz"), Some(-1.0));
        assert_eq!(field(&cutting.folds, &b, 1, "attribute"), Some(7.0));
        assert_eq!(field(&cutting.folds, &b, 1, "corners"), Some(3.0));
        assert_eq!(field(&cutting.folds, &b, 1, "x"), None, "a face has no position");
        assert_eq!(field(&corners.folds, &b, 1, "x"), Some(1.0));
        assert_eq!(field(&corners.folds, &b, 4, "index"), Some(4.0));
        assert_eq!(pairs(&cutting.folds, &b, 1), shown(&[("index", "1"), ("corners", "3"), ("nx", "0"), ("ny", "0"), ("nz", "-1"), ("attribute", "7")]));
        assert_eq!(pairs(&corners.folds, &b, 3), shown(&[("index", "3"), ("x", "-0"), ("y", "0"), ("z", "0")]));
        assert_eq!(cutting.layout, Some(Layout::Mesh(MeshLayout { format: Format::Stl, binary: true, vertices: 6, faces: 2 })));
    }

    /// An ASCII STL cuts by the standard cut, its facets and corners units
    /// over its text, each number read from the text that writes it.
    #[test]
    fn an_ascii_stl_cuts_its_text_with_its_facets_and_corners_as_units() {
        let b = b"solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1.5 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid t\n";
        let cutting = cut_as(b, &[], &ShapeSet::new()).expect("cuts");
        let face = &cutting.supertokens.as_slice()[0];
        assert_eq!(&b[face.start..face.end], &b"facet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1.5 0 0\nvertex 0 1 0\nendloop\nendfacet"[..]);
        let corner = &cutting.layers[0].units.as_slice()[1];
        assert_eq!(&b[corner.start..corner.end], &b"1.5 0 0"[..]);
        assert_eq!(field(&cutting.layers[0].folds, b, 1, "x"), Some(1.5));
        assert_eq!(pairs(&cutting.folds, b, 0), shown(&[("index", "0"), ("corners", "3"), ("nx", "0"), ("ny", "0"), ("nz", "1")]));
        assert_eq!(cutting.layout, Some(Layout::Mesh(MeshLayout { format: Format::Stl, binary: false, vertices: 3, faces: 1 })));
    }

    /// A PLY's records are its partition, a vertex's, a face's and another
    /// element's, each read by its properties' own names.
    #[test]
    fn a_ply_cuts_its_records_into_vertices_faces_and_elements() {
        let cutting = cut_as(PLY, &[], &ShapeSet::new()).expect("cuts");
        let roles: Vec<Role> = cutting.supertokens.as_slice().iter().map(|u| u.role).collect();
        assert_eq!(roles, vec![Role::Vertex, Role::Vertex, Role::Vertex, Role::Face, Role::Element]);
        assert_eq!(field(&cutting.folds, PLY, 2, "red"), Some(9.0));
        assert_eq!(field(&cutting.folds, PLY, 3, "corners"), Some(3.0));
        assert_eq!(pairs(&cutting.folds, PLY, 1), shown(&[("index", "1"), ("x", "1"), ("y", "0"), ("z", "0"), ("red", "0")]));
        assert_eq!(pairs(&cutting.folds, PLY, 4), shown(&[("element", "edge"), ("index", "0"), ("vertex1", "0"), ("vertex2", "1")]));
        assert_eq!(cutting.layout, Some(Layout::Mesh(MeshLayout { format: Format::Ply, binary: false, vertices: 3, faces: 1 })));
    }

    /// A binary PLY's values are tokens of their declared types, a list its
    /// count then its items.
    #[test]
    fn a_binary_ply_cuts_its_values_by_their_types() {
        let mut b = b"ply\nformat binary_big_endian 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n".to_vec();
        let body = b.len();
        for v in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for c in v {
                b.extend(c.to_be_bytes());
            }
        }
        b.push(3);
        for i in [0i32, 1, 2] {
            b.extend(i.to_be_bytes());
        }
        let cutting = cut_as(&b, &[], &ShapeSet::new()).expect("cuts");
        assert!(covers(&cutting, b.len()));
        let values: Vec<TokenKind> = cutting.flat_tokens().iter().filter(|t| t.start() >= body).map(|t| t.kind).collect();
        let form = |bits, signed, float| TokenKind::Value(crate::samples::SampleForm::new(bits, signed, true, float).expect("a form"));
        assert_eq!(values.len(), 13);
        assert_eq!((values[0], values[9], values[10]), (form(32, true, true), form(8, false, false), form(32, true, false)));
        assert_eq!(field(&cutting.folds, &b, 1, "x"), Some(1.0));
        assert_eq!(cutting.layout, Some(Layout::Mesh(MeshLayout { format: Format::Ply, binary: true, vertices: 3, faces: 1 })));
    }

    /// A GLB's bytes are its header's and chunks' values, its JSON by the
    /// standard cut and every component a primitive reads a value, with its
    /// vertices and triangles as layers.
    #[test]
    fn a_glb_cuts_its_chunks_with_its_vertices_and_triangles_as_layers() {
        let b = crate::gltf::tests::triangle();
        let cutting = cut_as(&b, &[], &ShapeSet::new()).expect("cuts");
        assert!(covers(&cutting, b.len()));
        let bin = b.len() - 44;
        let names: Vec<&str> = cutting.layers.iter().map(|l| &*l.name).collect();
        assert_eq!(names, ["vertices", "faces"]);
        let vertices: Vec<(usize, usize)> = cutting.layers[0].units.as_slice().iter().map(|u| (u.start, u.end)).collect();
        assert_eq!(vertices, vec![(bin, bin + 12), (bin + 12, bin + 24), (bin + 24, bin + 36)]);
        let face = &cutting.layers[1].units.as_slice()[0];
        assert_eq!((face.start, face.end, face.role), (bin + 36, bin + 42, Role::Face));
        let index = TokenKind::Value(crate::samples::SampleForm::new(16, false, false, false).expect("a form"));
        let at_index: Vec<TokenKind> = cutting.flat_tokens().iter().filter(|t| t.start() >= bin + 36).map(|t| t.kind).collect();
        assert_eq!(at_index, vec![index, index, index, TokenKind::Other], "three indices, then the chunk's padding");
        assert_eq!(field(&cutting.layers[0].folds, &b, 2, "y"), Some(1.0));
        assert_eq!(cutting.layout, Some(Layout::Mesh(MeshLayout { format: Format::Glb, binary: true, vertices: 3, faces: 1 })));
        assert!(cutting.notes.is_empty(), "{:?}", cutting.notes);
        let top = crate::detect::detect(&b).types.remove(0);
        assert_eq!((top.name, top.category, top.lens), ("glb", Category::Model, Some("gltf")));
        assert!(top.fields.contains(&Field::text("generator", "trex test")), "{:?}", top.fields);
    }

    /// A GLB opens into its parts, its JSON and each primitive a member the
    /// mesh cut reads by its fields; the two buffer views its one primitive
    /// reads, its positions and its indices, are that primitive's and not
    /// members of their own.
    #[test]
    fn a_glb_opens_into_its_parts_each_primitive_a_member() {
        let opened = crate::archive::open(&crate::gltf::tests::triangle()).expect("a container").expect("opens");
        assert_eq!(opened.kind, "glb");
        assert!(opened.errors.is_empty(), "{:?}", opened.errors);
        let paths: Vec<&str> = opened.members.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(paths, ["json", "meshes/0/0"]);
        let primitive = &opened.members[1];
        assert_eq!(primitive.fields, vec![Field::int("vertices", 3u64), Field::int("faces", 1u64)]);
        assert_eq!(primitive.bytes.len(), 3 * 12 + 12);
        let cutting = cut_as(&primitive.bytes, &primitive.fields, &ShapeSet::new()).expect("cuts");
        assert!(covers(&cutting, primitive.bytes.len()));
        let roles: Vec<Role> = cutting.supertokens.as_slice().iter().map(|u| u.role).collect();
        assert_eq!(roles, vec![Role::Vertex, Role::Vertex, Role::Vertex, Role::Face]);
        assert_eq!(field(&cutting.folds, &primitive.bytes, 2, "y"), Some(1.0));
        assert_eq!(cutting.layout, Some(Layout::Mesh(MeshLayout { format: Format::Primitive, binary: true, vertices: 3, faces: 1 })));
        let reading = crate::lens::read_member(&primitive.bytes, &crate::lens::parse("detect").expect("a lens"), &ShapeSet::new(), &primitive.fields).expect("reads");
        assert_eq!(reading.path, ["mesh"]);
    }

    /// An STL's members are its two welds, each a primitive member the mesh
    /// cut reads by its fields: the corner written as negative zero joins
    /// its vertex by value and is a vertex of its own by its writing.
    #[test]
    fn an_stl_opens_into_its_welds_each_a_primitive_member() {
        let stl = binary_stl(b"made in a test");
        let welds = crate::archive::open(&stl).expect("a file of named members").expect("opens");
        assert_eq!(welds.kind, "stl");
        assert!(welds.errors.is_empty(), "{:?}", welds.errors);
        let found: Vec<(&str, &[Field])> = welds.members.iter().map(|m| (m.path.as_str(), &m.fields[..])).collect();
        let counts = |v: u64, f: u64| vec![Field::int("vertices", v), Field::int("faces", f)];
        assert_eq!(found, vec![("mesh", &counts(3, 2)[..]), ("mesh/writing", &counts(4, 2)[..])]);
        let by_value = &welds.members[0];
        assert_eq!(by_value.bytes.len(), 3 * 12 + 2 * 12);
        assert_eq!(layout(&by_value.bytes, &[]).expect("reads"), None, "a primitive is laid out by its fields");
        let cutting = cut_as(&by_value.bytes, &by_value.fields, &ShapeSet::new()).expect("cuts");
        assert!(covers(&cutting, by_value.bytes.len()));
        let roles: Vec<Role> = cutting.supertokens.as_slice().iter().map(|u| u.role).collect();
        assert_eq!(roles, vec![Role::Vertex, Role::Vertex, Role::Vertex, Role::Face, Role::Face]);
        assert_eq!(field(&cutting.folds, &by_value.bytes, 1, "x"), Some(1.0));
        assert_eq!(pairs(&cutting.folds, &by_value.bytes, 4), shown(&[("index", "1"), ("corners", "3")]));
        assert_eq!(cutting.layout, Some(Layout::Mesh(MeshLayout { format: Format::Primitive, binary: true, vertices: 3, faces: 2 })));
        let head = &stl[..stl.len().min(512)];
        assert!(crate::archive::has_named_members(head) && !crate::archive::may_be_container(head));
    }

    /// Detection names a binary STL by its length, a PLY by its signature and
    /// a glTF document before the JSON it is, each a model with its fields,
    /// and the detect lens reads each through the mesh cut or the json cut.
    #[test]
    fn detection_names_each_mesh_file_a_model() {
        let stl = binary_stl(b"made in a test");
        let top = crate::detect::detect(&stl).types.remove(0);
        assert_eq!((top.name, top.category, top.lens), ("stl", Category::Model, Some("stl")));
        assert_eq!(top.fields, vec![Field::text("encoding", "binary"), Field::int("facets", 2u64), Field::int("solids", 1u64)]);
        let top = crate::detect::detect(PLY).types.remove(0);
        assert_eq!((top.name, top.category, top.lens), ("ply", Category::Model, Some("ply")));
        assert!(top.fields.starts_with(&[Field::text("encoding", "ascii"), Field::int("vertices", 3u64), Field::int("faces", 1u64), Field::int("elements", 3u64)]), "{:?}", top.fields);
        let json = br#"{"asset":{"version":"2.0","generator":"trex test"},"meshes":[]}"#;
        let found = crate::detect::detect(json);
        let names: Vec<&str> = found.types.iter().map(|t| t.name).collect();
        assert_eq!(&names[..2], ["gltf", "json"]);
        assert!(found.types[0].fields.contains(&Field::text("generator", "trex test")), "{:?}", found.types[0].fields);
        let detect = crate::lens::parse("detect").expect("a lens");
        for (bytes, path) in [(&stl[..], ["mesh"]), (PLY, ["mesh"]), (&json[..], ["json"])] {
            let reading = crate::lens::read(bytes, &detect).expect("reads");
            assert_eq!(reading.path, path);
        }
    }

    /// A body on a mesh unit reads its fold's fields by name, and a pattern
    /// reading a mesh over a reading that is not one is refused.
    #[test]
    fn a_body_on_a_mesh_unit_reads_its_fields_by_name() {
        let stl = binary_stl(b"made in a test");
        let reading = crate::lens::read(&stl, &crate::lens::parse("detect").expect("a lens")).expect("reads");
        let spans = |pattern: &str| -> Vec<(u32, u32)> {
            let p = crate::parse(pattern).expect("parses");
            crate::engine::scan_reading(&p, &reading).expect("scans").iter().map(|s| (s.start, s.end)).collect()
        };
        assert_eq!(spans(r"\{face}{nz>0.5}"), vec![(84, 134)]);
        assert_eq!(spans(r"\{face}{attribute>5}"), vec![(134, 184)]);
        assert_eq!(spans(r"\{vertex}{x>0.5}"), vec![(108, 120), (170, 182)]);
        assert_eq!(spans(r"\{value}{>6}"), vec![(182, 184)], "the second facet's attribute, 7");
        let json = crate::lens::read(br#"{"a": 1}"#, &crate::lens::parse("json").expect("a lens")).expect("reads");
        let refused = crate::engine::scan_reading(&crate::parse(r"\{face}").expect("parses"), &json).expect_err("refused");
        assert_eq!(refused, "the pattern is for a 3D model, and the input was read as JSON; to read such a file, use the lens mesh");
    }
}

/// The mesh readers checked against tools/mesh_oracle.py's dumps of the
/// corpus's mesh files, which readers sharing no code with TREX wrote.
#[cfg(test)]
mod corpus_tests {
    use std::path::{Path, PathBuf};

    use super::{Format, Identity, MeshLayout, Written, cut_as, text_value, value_key, weld};
    use crate::oracle::{corpus_dir, sha256_hex, source_dir};

    /// Every file under `dir`, its subdirectories walked, in sorted order.
    fn files_under(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut pending = vec![dir.to_path_buf()];
        while let Some(next) = pending.pop() {
            for entry in std::fs::read_dir(&next).unwrap_or_else(|why| panic!("{}: {why}", next.display())) {
                let path = entry.unwrap_or_else(|why| panic!("{}: {why}", next.display())).path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    out.push(path);
                }
            }
        }
        out.sort();
        out
    }

    /// A mesh as the oracle writes it: its vertices and faces counted, and
    /// the SHA-256 of its positions and of its faces.
    #[derive(Debug, PartialEq, Eq)]
    struct Hashed {
        vertices: usize,
        faces: usize,
        positions: String,
        faces_sha: String,
    }

    /// `positions`, the bytes of the positions, and `faces` hashed as the
    /// oracle hashes them: each face its corner count, then its indices, each
    /// a little-endian 32-bit unsigned integer.
    fn hashed(positions: &[u8], vertices: usize, faces: &[Vec<u32>]) -> Hashed {
        let mut face_bytes = Vec::new();
        for face in faces {
            face_bytes.extend_from_slice(&u32::try_from(face.len()).expect("a face's corners count").to_le_bytes());
            for &v in face {
                face_bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        Hashed { vertices, faces: faces.len(), positions: sha256_hex(positions), faces_sha: sha256_hex(&face_bytes) }
    }

    /// The bytes the oracle stores a number as: a binary value in its own
    /// `width`, little-endian; an ASCII number as the float of `width` bytes,
    /// or the integer, that its reader parses the text to, through a 64-bit
    /// float as numpy-stl and plyfile parse text.
    fn stored_bytes(w: Written<'_>, width: usize, float: bool) -> Vec<u8> {
        match w {
            Written::F32(bits) => bits.to_le_bytes().to_vec(),
            Written::F64(bits) => bits.to_le_bytes().to_vec(),
            Written::Signed(n) => n.to_le_bytes()[..width].to_vec(),
            Written::Unsigned(n) => n.to_le_bytes()[..width].to_vec(),
            Written::Text(text) => {
                let value = text_value(text).expect("a number the read checked");
                match (float, width) {
                    (true, 4) => (value as f32).to_bits().to_le_bytes().to_vec(),
                    (true, _) => value.to_bits().to_le_bytes().to_vec(),
                    (false, _) => (value as i64).to_le_bytes()[..width].to_vec(),
                }
            }
        }
    }

    /// What TREX reads of one mesh file, in the oracle's terms: each mesh the
    /// oracle's readers give, by reader and number, and an STL's welds.
    #[derive(Default)]
    struct Reading {
        meshes: Vec<(&'static str, usize, Hashed)>,
        /// The vertices left when the corners numpy-stl reads are welded by
        /// equal bits, for a binary file alone, and by equal value.
        welds: Option<(Option<usize>, usize)>,
    }

    /// An STL's reading: numpy-stl reads an ASCII file's first solid alone,
    /// trimesh every solid.
    fn stl_reading(b: &[u8], ascii: bool) -> Result<Reading, String> {
        let stl = crate::stl::read(b).map_err(|why| why.to_string())?;
        let facets_of = |first_solid: bool| match (first_solid && ascii, stl.solids.first()) {
            (true, Some(solid)) => solid.facets.clone(),
            (true, None) | (false, Some(_) | None) => 0..stl.facets,
        };
        let hash = |facets: std::ops::Range<usize>| {
            let mut positions = Vec::new();
            for k in facets.clone() {
                for c in 0..3 {
                    for w in stl.corner(b, k, c) {
                        positions.extend(stored_bytes(w, 4, true));
                    }
                }
            }
            let faces: Vec<Vec<u32>> = (0..facets.len()).map(|k| (0..3).map(|c| u32::try_from(3 * k + c).expect("a corner index")).collect()).collect();
            hashed(&positions, 3 * facets.len(), &faces)
        };
        let numpy = facets_of(true);
        let corners: Vec<[Written<'_>; 3]> = numpy.clone().flat_map(|k| (0..3).map(move |c| (k, c))).map(|(k, c)| stl.corner(b, k, c)).collect();
        let values: Vec<[f64; 3]> = corners.iter().map(|p| p.map(|w| w.value().expect("a number the read checked"))).collect();
        let by_value = weld(corners.len(), 3, Identity::SameValue, |c| value_key(values[c])).vertices;
        let by_bits = (!ascii).then(|| weld(corners.len(), 3, Identity::SameWriting, |c| Some(corners[c])).vertices);
        Ok(Reading { meshes: vec![("numpy-stl", 0, hash(numpy)), ("trimesh", 0, hash(facets_of(false)))], welds: Some((by_bits, by_value)) })
    }

    /// A PLY's reading: its vertex element's x, y and z, and its faces.
    fn ply_reading(b: &[u8]) -> Result<Reading, String> {
        let ply = crate::ply::read(b).map_err(|why| why.to_string())?;
        let ev = ply.element("vertex").ok_or("no vertex element")?;
        let element = &ply.elements[ev];
        let mut axes = Vec::new();
        for name in ["x", "y", "z"] {
            let p = element.property(name).ok_or_else(|| format!("no {name}"))?;
            match element.properties[p].kind {
                crate::ply::Kind::Scalar(scalar) => axes.push((p, scalar)),
                crate::ply::Kind::List { .. } => return Err(format!("{name} is a list")),
            }
        }
        let mut positions = Vec::new();
        for k in 0..element.count {
            for &(p, scalar) in &axes {
                positions.extend(stored_bytes(ply.value(b, ev, k, p), scalar.bytes(), !scalar.is_integer()));
            }
        }
        let mut faces = Vec::new();
        if let Some(ef) = ply.element("face") {
            let face = &ply.elements[ef];
            if let Some(p) = face.property("vertex_indices").or_else(|| face.property("vertex_index")) {
                for k in 0..face.count {
                    let indices = ply.list(b, ef, k, p).into_iter().map(|w| u32::from_le_bytes(stored_bytes(w, 4, false).try_into().expect("four bytes"))).collect();
                    faces.push(indices);
                }
            }
        }
        Ok(Reading { meshes: vec![("plyfile", 0, hashed(&positions, element.count, &faces))], welds: None })
    }

    /// A GLB's reading: each primitive of each mesh, in document order, its
    /// positions as the POSITION accessor's elements are stored.
    fn glb_reading(b: &[u8]) -> Result<Reading, String> {
        let parts = crate::gltf::glb(b).map_err(|why| why.to_string())?;
        let Some((start, end)) = parts.bin else { return Ok(Reading::default()) };
        let doc = crate::gltf::document(&b[parts.json.0..parts.json.1]).map_err(|why| why.to_string())?;
        let bin = &b[start..end];
        let mut meshes = Vec::new();
        for (m, primitives) in doc.meshes.iter().enumerate() {
            for (p, primitive) in primitives.iter().enumerate() {
                let position = primitive.attributes.iter().find(|(name, _)| name == "POSITION").map(|&(_, a)| a).ok_or("a primitive with no POSITION")?;
                let accessor = &doc.accessors[position];
                let size = accessor.width * accessor.component.bytes();
                let mut positions = Vec::new();
                for i in 0..accessor.count {
                    let at = doc.element_at(position, i)?;
                    positions.extend_from_slice(bin.get(at..at + size).ok_or_else(|| format!("element {i} of accessor {position} runs past the binary chunk"))?);
                }
                let mesh = doc.primitive_mesh(bin, m, p)?;
                let faces: Vec<Vec<u32>> = (0..mesh.faces()).map(|f| mesh.face(f).to_vec()).collect();
                meshes.push(("pygltflib", meshes.len(), hashed(&positions, accessor.count, &faces)));
            }
        }
        Ok(Reading { meshes, welds: None })
    }

    /// The differences between TREX's reading of `b` and the oracle's dump of
    /// it, none where they match.
    fn differences(b: &[u8], dump: &str) -> Vec<String> {
        let format = dump.lines().find_map(|line| line.strip_prefix("file\tformat=")).unwrap_or("none");
        let reading = match format {
            "stl-binary" => stl_reading(b, false),
            "stl-ascii" => stl_reading(b, true),
            "ply" => ply_reading(b),
            "glb" => glb_reading(b),
            other => return vec![format!("the oracle names the format {other}")],
        };
        let mut out = Vec::new();
        for line in dump.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields[..] {
                ["mesh", reader, k, vertices, faces, positions, faces_sha] => {
                    let want = Hashed {
                        vertices: vertices.trim_start_matches("vertices=").parse().expect("a count"),
                        faces: faces.trim_start_matches("faces=").parse().expect("a count"),
                        positions: positions.trim_start_matches("positions=").to_string(),
                        faces_sha: faces_sha.trim_start_matches("faces=").to_string(),
                    };
                    let k: usize = k.parse().expect("a mesh number");
                    match &reading {
                        Ok(read) => match read.meshes.iter().find(|(r, n, _)| *r == reader && *n == k) {
                            Some((_, _, got)) if *got == want => {}
                            Some((_, _, got)) => out.push(format!("{reader} mesh {k}: TREX reads {got:?}, the oracle {want:?}")),
                            None => out.push(format!("{reader} mesh {k}: TREX reads no such mesh")),
                        },
                        Err(why) => out.push(format!("{reader} mesh {k}: TREX refuses the file: {why}")),
                    }
                }
                ["weld", writing, value] => {
                    let writing: usize = writing.trim_start_matches("writing=").parse().expect("a count");
                    let value: usize = value.trim_start_matches("value=").parse().expect("a count");
                    match &reading {
                        Ok(Reading { welds: Some((by_bits, by_value)), .. }) => {
                            if *by_value != value {
                                out.push(format!("the weld by value leaves {by_value} vertices, the oracle's {value}"));
                            }
                            if by_bits.is_some_and(|n| n != writing) {
                                out.push(format!("the weld by bits leaves {by_bits:?} vertices, the oracle's {writing}"));
                            }
                        }
                        Ok(Reading { welds: None, .. }) => out.push("the oracle welds a file TREX does not read as an STL".to_string()),
                        Err(why) => out.push(format!("weld: TREX refuses the file: {why}")),
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Every STL, PLY and GLB file of file-type's fixtures and trimesh's
    /// models reads as tools/mesh_oracle.py's readers read it, wherever they
    /// read it: numpy-stl (an ASCII file's first solid) and trimesh (every
    /// solid) for STL, plyfile for PLY and pygltflib for GLB, each mesh by its
    /// counts and the SHA-256 of its positions as stored and of its faces; an
    /// STL's welds by equal value and, for a binary file, by equal bits, by
    /// the vertices numpy counts.
    #[test]
    fn every_corpus_mesh_reads_as_its_oracle_says() {
        let (mut checked, mut failures) = (0usize, Vec::new());
        for (source, under) in [("file-type", "fixture"), ("trimesh", "models")] {
            let base = source_dir(source);
            for file in files_under(&base.join(under)) {
                let relative = file.strip_prefix(&base).expect("a file under its source").to_string_lossy().replace('\\', "/");
                let dump_path = corpus_dir().join("oracle").join(source).join(format!("{}.mesh", relative.replace('/', "__")));
                if !dump_path.is_file() {
                    continue;
                }
                let dump = std::fs::read_to_string(&dump_path).unwrap_or_else(|why| panic!("{}: {why}", dump_path.display()));
                let bytes = std::fs::read(&file).unwrap_or_else(|why| panic!("{}: {why}", file.display()));
                checked += 1;
                for difference in differences(&bytes, &dump) {
                    failures.push(format!("{source}/{relative}: {difference}"));
                }
            }
        }
        assert!(checked >= 70, "{checked} mesh files compared; run tools/mesh_oracle.py to write the dumps");
        assert!(failures.is_empty(), "{} differences over {checked} files:\n{}", failures.len(), failures.join("\n"));
    }

    /// Each dump's meshes by reader, `(reader, vertices, faces)`, in order.
    fn dumped_meshes(dump: &str) -> Vec<(String, u64, u64)> {
        let count = |field: &str, key: &str| -> u64 { field.trim_start_matches(key).parse().expect("a count") };
        dump.lines()
            .filter_map(|line| match line.split('\t').collect::<Vec<&str>>()[..] {
                ["mesh", reader, _k, vertices, faces, _positions, _faces_sha] => Some((reader.to_string(), count(vertices, "vertices="), count(faces, "faces="))),
                _ => None,
            })
            .collect()
    }

    /// How a file the dump `dump` describes reads through detection to the
    /// mesh cut, against the oracle's counts: the reading's path, its
    /// tokens covering every byte in order, its layout's vertices and faces,
    /// detection's fields, and the vertices and faces each member says.
    fn cut_differences(b: &[u8], dump: &str) -> Vec<String> {
        use crate::detect::Field;
        let mut out = Vec::new();
        let Some(format) = dump.lines().find_map(|line| line.strip_prefix("file\tformat=")) else {
            return vec!["the dump names no format".to_string()];
        };
        // A binary STL of no facet says nothing its zero count does not, so
        // detection names no model of it; the mesh cut, asked, reads it.
        if format == "stl-binary" && b.len() == crate::stl::HEAD {
            return match cut_as(b, &[], &crate::custom::ShapeSet::new()) {
                Ok(cutting) if cutting.layout == Some(crate::lens::Layout::Mesh(MeshLayout { format: Format::Stl, binary: true, vertices: 0, faces: 0 })) => Vec::new(),
                Ok(cutting) => vec![format!("the mesh cut lays an empty STL out as {:?}", cutting.layout)],
                Err(why) => vec![format!("the mesh cut refuses an empty STL: {why}")],
            };
        }
        let reading = match crate::lens::read(b, &crate::lens::parse("detect").expect("a lens")) {
            Ok(reading) => reading,
            Err(why) => return vec![format!("detection's reading refuses the file: {why}")],
        };
        if reading.path != ["mesh"] {
            out.push(format!("detection reads the file through {:?}", reading.path));
        }
        let tokens = reading.flat_tokens();
        if !(tokens.windows(2).all(|w| w[0].end() == w[1].start()) && tokens.first().is_none_or(|t| t.start() == 0) && tokens.last().is_none_or(|t| t.end() == b.len())) {
            out.push("the tokens do not cover the bytes in order".to_string());
        }
        let meshes = dumped_meshes(dump);
        let of = |reader: &str| meshes.iter().filter(|(r, _, _)| r == reader).map(|&(_, v, f)| (v, f)).collect::<Vec<(u64, u64)>>();
        let laid = reading.mesh().map(|l| (l.vertices, l.faces));
        let top = crate::detect::detect(b).types.remove(0);
        let field = |name: &str| top.fields.iter().find(|f| f.name == name).cloned();
        let counts = |members: &crate::archive::Opened, path: &str| -> Option<(u64, u64)> {
            let fields = &members.members.iter().find(|m| m.path == path)?.fields;
            let n = |name: &str| fields.iter().find(|f| f.name == name).and_then(|f| match f.value {
                crate::detect::FieldValue::Integer(n) => Some(n),
                crate::detect::FieldValue::Number(_) | crate::detect::FieldValue::Text(_) | crate::detect::FieldValue::Flag(_) => None,
            });
            Some((n("vertices")?, n("faces")?))
        };
        match format {
            "stl-binary" | "stl-ascii" => {
                // trimesh reads every solid, where it reads the file.
                let trimesh = of("trimesh");
                let faces: u64 = trimesh.iter().map(|&(_, f)| f).sum();
                if !trimesh.is_empty() && laid != Some((3 * faces, faces)) {
                    out.push(format!("the cut lays out {laid:?}, trimesh reads {faces} faces"));
                }
                if !trimesh.is_empty() && field("facets") != Some(Field::int("facets", faces)) {
                    out.push(format!("detection's facets {:?}, trimesh's faces {faces}", field("facets")));
                }
                let welds = dump.lines().find_map(|line| line.strip_prefix("weld\t")).map(|w| {
                    let n = |key: &str| w.split('\t').find_map(|part| part.strip_prefix(key)).map(|v| v.parse::<u64>().expect("a count"));
                    (n("writing="), n("value="))
                });
                // The oracle's welds are numpy-stl's, which reads an ASCII
                // file's first solid alone, and the members weld every solid.
                let solids = match crate::stl::read(b) {
                    Ok(stl) => stl.solids.len(),
                    Err(why) => {
                        out.push(format!("the STL does not read: {why}"));
                        return out;
                    }
                };
                match (crate::stl::members(b), welds) {
                    (Ok(_), _) if solids > 1 => {}
                    (Ok(members), Some((writing, value))) => {
                        if counts(&members, "mesh").map(|(v, _)| v) != value {
                            out.push(format!("the mesh member's vertices {:?}, the weld by value's {value:?}", counts(&members, "mesh")));
                        }
                        if format == "stl-binary" && counts(&members, "mesh/writing").map(|(v, _)| v) != writing {
                            out.push(format!("the mesh/writing member's vertices {:?}, the weld by bits' {writing:?}", counts(&members, "mesh/writing")));
                        }
                    }
                    (Ok(_), None) => out.push("the oracle gives no weld".to_string()),
                    (Err(why), _) => out.push(format!("the STL's members do not read: {why}")),
                }
            }
            // Where plyfile reads no mesh of a file, the oracle has nothing
            // against which to check the cut.
            "ply" => {
                if let Some(&(vertices, faces)) = of("plyfile").first() {
                    if laid != Some((vertices, faces)) {
                        out.push(format!("the cut lays out {laid:?}, plyfile reads {:?}", (vertices, faces)));
                    }
                    if field("vertices") != Some(Field::int("vertices", vertices)) || field("faces") != Some(Field::int("faces", faces)) {
                        out.push(format!("detection's fields {:?}, plyfile's {:?}", top.fields, (vertices, faces)));
                    }
                }
            }
            "glb" => {
                let primitives = of("pygltflib");
                if primitives.is_empty() {
                    return out;
                }
                let vertices: u64 = primitives.iter().map(|&(v, _)| v).sum();
                if laid.map(|(v, _)| v) != Some(vertices) {
                    out.push(format!("the cut lays out {laid:?}, pygltflib reads {vertices} vertices"));
                }
                if field("primitives") != Some(Field::int("primitives", primitives.len() as u64)) {
                    out.push(format!("detection's primitives {:?}, pygltflib's {}", field("primitives"), primitives.len()));
                }
                match crate::gltf::members(b) {
                    Ok(members) => {
                        let doc = crate::gltf::document_of(b).expect("a document the cut read");
                        let paths = doc.meshes.iter().enumerate().flat_map(|(m, p)| (0..p.len()).map(move |p| format!("meshes/{m}/{p}")));
                        for (path, want) in paths.zip(primitives.iter().copied()) {
                            match counts(&members, &path) {
                                Some(got) if got == want => {}
                                got => out.push(format!("{path}: the member says {got:?}, pygltflib {want:?}")),
                            }
                        }
                    }
                    Err(why) => out.push(format!("the GLB's parts do not read: {why}")),
                }
            }
            other => out.push(format!("the oracle names the format {other}")),
        }
        out
    }

    /// Every mesh file the oracle dumped reads through detection to the mesh
    /// cut, its tokens covering its bytes, its layout, detection's fields and
    /// its members with the counts the oracle's readers give.
    #[test]
    fn every_corpus_mesh_cuts_through_detection_to_its_oracles_counts() {
        let (mut checked, mut failures) = (0usize, Vec::new());
        for (source, under) in [("file-type", "fixture"), ("trimesh", "models")] {
            let base = source_dir(source);
            for file in files_under(&base.join(under)) {
                let relative = file.strip_prefix(&base).expect("a file under its source").to_string_lossy().replace('\\', "/");
                let dump_path = corpus_dir().join("oracle").join(source).join(format!("{}.mesh", relative.replace('/', "__")));
                if !dump_path.is_file() {
                    continue;
                }
                let dump = std::fs::read_to_string(&dump_path).unwrap_or_else(|why| panic!("{}: {why}", dump_path.display()));
                let bytes = std::fs::read(&file).unwrap_or_else(|why| panic!("{}: {why}", file.display()));
                checked += 1;
                for difference in cut_differences(&bytes, &dump) {
                    failures.push(format!("{source}/{relative}: {difference}"));
                }
            }
        }
        assert!(checked >= 70, "{checked} mesh files compared; run tools/mesh_oracle.py to write the dumps");
        assert!(failures.is_empty(), "{} differences over {checked} files:\n{}", failures.len(), failures.join("\n"));
    }
}

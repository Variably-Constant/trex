//! glTF 2.0 files: scenes, nodes, meshes and the buffers their data is in.
//!
//! A glTF document is JSON. Its `nodes` form a tree, each placed by a
//! `matrix` or by a `translation`, `rotation` and `scale`, and a node names
//! the `mesh` it draws; `scenes` list the root nodes. A mesh is a list of
//! `primitives`, each naming the accessor of every vertex attribute
//! (`POSITION`, `NORMAL`, `TEXCOORD_0` and the rest), the accessor of its
//! indices where it has them, and a `mode`: 0 points, 1 lines, 2 a line loop,
//! 3 a line strip, 4 triangles, 5 a triangle strip, 6 a triangle fan. An
//! accessor reads `count` elements of a `type` (`SCALAR`, `VEC2` to `VEC4`,
//! `MAT2` to `MAT4`) whose components are of a `componentType` (5120 `i8`,
//! 5121 `u8`, 5122 `i16`, 5123 `u16`, 5125 `u32`, 5126 `f32`, little-endian)
//! out of a buffer view, from its `byteOffset`, the view's `byteStride` apart
//! where it gives one and packed together where it does not. A view is a
//! stretch of a buffer.
//!
//! A GLB file holds the document and its first buffer in one file: a 12-byte
//! header, `glTF`, the version 2 and the file's length, then chunks, each its
//! length, its type and its data, the JSON chunk first and the binary chunk,
//! type `BIN` with a zero byte, after it.
//!
//! A reading keeps where each value is written and never a copy of it: an
//! accessor's element is found by its view's offset and stride, and its
//! components read as written.

use crate::json::{Document, Kind as JsonKind};
use crate::mesh::{Identity, Mesh, Written};
use crate::spill::ReadError;

/// A GLB file's chunk types, as their four bytes read little-endian.
const JSON_CHUNK: u32 = 0x4E4F_534A;
const BIN_CHUNK: u32 = 0x004E_4942;

/// An accessor component's type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Component {
    I8,
    U8,
    I16,
    U16,
    U32,
    F32,
}

impl Component {
    /// The type a `componentType` number names.
    fn numbered(n: u64) -> Option<Component> {
        Some(match n {
            5120 => Component::I8,
            5121 => Component::U8,
            5122 => Component::I16,
            5123 => Component::U16,
            5125 => Component::U32,
            5126 => Component::F32,
            _ => return None,
        })
    }

    /// The bytes one component takes.
    #[must_use]
    pub fn bytes(self) -> usize {
        match self {
            Component::I8 | Component::U8 => 1,
            Component::I16 | Component::U16 => 2,
            Component::U32 | Component::F32 => 4,
        }
    }

    /// The component written at `at` of `b`, little-endian; `None` where `b`
    /// ends first.
    #[must_use]
    pub fn read(self, b: &[u8], at: usize) -> Option<Written<'static>> {
        let raw = b.get(at..at + self.bytes())?;
        Some(match self {
            Component::I8 => Written::Signed(i64::from(raw[0] as i8)),
            Component::U8 => Written::Unsigned(u64::from(raw[0])),
            Component::I16 => Written::Signed(i64::from(i16::from_le_bytes([raw[0], raw[1]]))),
            Component::U16 => Written::Unsigned(u64::from(u16::from_le_bytes([raw[0], raw[1]]))),
            Component::U32 => Written::Unsigned(u64::from(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))),
            Component::F32 => Written::F32(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]])),
        })
    }
}

/// An accessor: typed elements out of a buffer view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accessor {
    /// Its view; `None` for one whose elements are all zero.
    pub view: Option<usize>,
    pub offset: usize,
    pub component: Component,
    pub normalized: bool,
    pub count: usize,
    /// The components in an element: 1 for `SCALAR` up to 16 for `MAT4`.
    pub width: usize,
    /// Whether it carries sparse substitutions over its view's elements.
    pub sparse: bool,
}

/// A stretch of a buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub buffer: usize,
    pub offset: usize,
    pub length: usize,
    pub stride: Option<usize>,
}

/// One primitive of a mesh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Primitive {
    /// Each attribute's name and accessor, in the order the document writes
    /// them.
    pub attributes: Vec<(String, usize)>,
    pub indices: Option<usize>,
    pub mode: u8,
    pub material: Option<usize>,
    /// The names of the extensions the primitive uses.
    pub extensions: Vec<String>,
}

/// A node of the tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub name: Option<String>,
    pub children: Vec<usize>,
    pub mesh: Option<usize>,
    pub matrix: Option<Vec<f64>>,
    pub translation: Option<Vec<f64>>,
    pub rotation: Option<Vec<f64>>,
    pub scale: Option<Vec<f64>>,
}

/// An image: in a buffer view with its MIME type, or at a URI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub view: Option<usize>,
    pub mime: Option<String>,
    pub uri: Option<String>,
}

/// A glTF document as read.
#[derive(Clone, Debug, PartialEq)]
pub struct Gltf {
    pub accessors: Vec<Accessor>,
    pub views: Vec<View>,
    /// Each buffer's length and its URI, where it names one.
    pub buffers: Vec<(usize, Option<String>)>,
    /// Each mesh's primitives.
    pub meshes: Vec<Vec<Primitive>>,
    pub nodes: Vec<Node>,
    /// Each scene's root nodes.
    pub scenes: Vec<Vec<usize>>,
    pub images: Vec<Image>,
    pub extensions_used: Vec<String>,
    pub extensions_required: Vec<String>,
    /// The glTF version the `asset` names, where it names one.
    pub version: Option<String>,
    /// What wrote the file, where the `asset` names it.
    pub generator: Option<String>,
}

/// A GLB file's parts: the version, where the JSON chunk's data is, and
/// where the binary chunk's is, where the file has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glb {
    pub version: u32,
    pub json: (usize, usize),
    pub bin: Option<(usize, usize)>,
}

/// Whether `b` opens as a GLB file.
#[must_use]
pub fn is_glb(b: &[u8]) -> bool {
    b.starts_with(b"glTF")
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    let raw = b.get(at..at + 4)?;
    Some(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

/// How far a read of `b` as a GLB file gets: past its 12-byte header, the
/// end of the last whole chunk in the bytes; 0 where no GLB header opens
/// them.
#[must_use]
pub fn extent(b: &[u8]) -> usize {
    if !is_glb(b) || b.len() < 12 {
        return 0;
    }
    let mut at = 12usize;
    while let Some(size) = u32_at(b, at)
        && u32_at(b, at + 4).is_some()
        && let Some(end) = (at + 8).checked_add(size as usize).filter(|&end| end <= b.len())
    {
        at = end;
    }
    at
}

/// The chunks of the GLB file `b`.
///
/// # Errors
///
/// No GLB header; a version other than 2; a length that is not the file's;
/// no JSON chunk first; a chunk that runs past the file; each as
/// [`ReadError::Invalid`].
pub fn glb(b: &[u8]) -> Result<Glb, ReadError> {
    glb_parts(b).map_err(ReadError::Invalid)
}

fn glb_parts(b: &[u8]) -> Result<Glb, String> {
    if !is_glb(b) || b.len() < 12 {
        return Err("no GLB header: `glTF` and two 32-bit words".to_string());
    }
    let version = u32_at(b, 4).ok_or("the header ends before its version")?;
    if version != 2 {
        return Err(format!("version {version}; a GLB file of glTF 2.0 is version 2"));
    }
    let length = u32_at(b, 8).ok_or("the header ends before its length")? as usize;
    if length != b.len() {
        return Err(format!("the header gives a length of {length} bytes and the file holds {}", b.len()));
    }
    let mut at = 12usize;
    let mut json = None;
    let mut bin = None;
    while at < b.len() {
        let size = u32_at(b, at).ok_or_else(|| format!("a chunk header at byte {at} that the file cuts short"))? as usize;
        let kind = u32_at(b, at + 4).ok_or_else(|| format!("a chunk header at byte {at} that the file cuts short"))?;
        let start = at + 8;
        let end = start.checked_add(size).filter(|&end| end <= b.len()).ok_or_else(|| format!("the chunk at byte {at} runs past the file"))?;
        match kind {
            JSON_CHUNK if json.is_none() && at == 12 => json = Some((start, end)),
            BIN_CHUNK if bin.is_none() && json.is_some() => bin = Some((start, end)),
            JSON_CHUNK | BIN_CHUNK => return Err(format!("a second or misplaced chunk of type {kind:#010x} at byte {at}")),
            // A chunk of a type the reader does not know is passed over, as
            // the format asks.
            _ => {}
        }
        at = end;
    }
    let json = json.ok_or("no JSON chunk opens the file")?;
    Ok(Glb { version, json, bin })
}

/// The document `json`, the bytes of a glTF document's JSON.
///
/// # Errors
///
/// Bytes that are not JSON text; a member of the wrong JSON kind; an index or
/// a count that is not a whole number; an accessor of an unknown component or
/// element type; each as [`ReadError::Invalid`].
pub fn document(json: &[u8]) -> Result<Gltf, ReadError> {
    let doc = crate::json::parse(json)?;
    Tree::of(&doc, json).gltf().map_err(ReadError::Invalid)
}

/// The document of `b`, a GLB file's JSON chunk's or a glTF document's own
/// JSON, whose `asset` names glTF 2.0 where it is not a GLB file, whose header
/// already says so.
///
/// # Errors
///
/// A GLB file [`glb`] refuses, a document [`document`] refuses, or JSON whose
/// `asset` names no version 2 of glTF, as [`ReadError::Invalid`].
pub fn document_of(b: &[u8]) -> Result<Gltf, ReadError> {
    if is_glb(b) {
        let parts = glb(b)?;
        return document(&b[parts.json.0..parts.json.1]);
    }
    let doc = document(b)?;
    match doc.version.as_deref() {
        Some(v) if v.starts_with("2.") => Ok(doc),
        Some(v) => Err(ReadError::Invalid(format!("the asset names glTF {v}, and this reading reads glTF 2"))),
        None => Err(ReadError::Invalid("no `asset` naming a glTF version".to_string())),
    }
}

/// What a reading of `b`, a GLB file or a glTF 2.0 document's JSON, carries
/// of it: how many `meshes`, `primitives`, `accessors`, `nodes` and `images`
/// its document declares, the glTF `version` its asset names and the
/// `generator` that wrote it, each where the asset names it.
///
/// # Errors
///
/// What [`document_of`] refuses.
pub fn fields(b: &[u8]) -> Result<Vec<crate::detect::Field>, ReadError> {
    Ok(document_of(b)?.fields())
}

impl Gltf {
    /// The fields [`fields`] gives for the document read as `self`.
    #[must_use]
    pub fn fields(&self) -> Vec<crate::detect::Field> {
        use crate::detect::Field;
        let mut fields = vec![
            Field::int("meshes", self.meshes.len() as u64),
            Field::int("primitives", self.meshes.iter().map(Vec::len).sum::<usize>() as u64),
            Field::int("accessors", self.accessors.len() as u64),
            Field::int("nodes", self.nodes.len() as u64),
            Field::int("images", self.images.len() as u64),
        ];
        if let Some(version) = &self.version {
            fields.push(Field::text("version", version.clone()));
        }
        if let Some(generator) = &self.generator {
            fields.push(Field::text("generator", generator.clone()));
        }
        fields
    }
}

/// A JSON document with each container's values listed, for reading members
/// by name.
struct Tree<'a> {
    doc: &'a Document,
    input: &'a [u8],
    children: Vec<Vec<usize>>,
}

impl<'a> Tree<'a> {
    fn of(doc: &'a Document, input: &'a [u8]) -> Tree<'a> {
        let mut children = vec![Vec::new(); doc.len()];
        for k in 0..doc.len() {
            if let Some(parent) = doc.node(k, input).parent() {
                children[parent].push(k);
            }
        }
        Tree { doc, input, children }
    }

    fn kind(&self, k: usize) -> JsonKind {
        self.doc.node(k, self.input).kind()
    }

    /// The member of object `k` named `name`.
    fn member(&self, k: usize, name: &str) -> Option<usize> {
        self.children[k].iter().copied().find(|&c| self.doc.node(c, self.input).name().is_some_and(|n| n == name))
    }

    /// The values of the array member `name` of object `k`, none where it
    /// has no such member.
    fn array(&self, k: usize, name: &str) -> Result<Vec<usize>, String> {
        match self.member(k, name) {
            None => Ok(Vec::new()),
            Some(m) if self.kind(m) == JsonKind::Array => Ok(self.children[m].clone()),
            Some(m) => Err(format!("`{name}` at byte {} is not an array", self.doc.node(m, self.input).start())),
        }
    }

    /// A number's text.
    fn number_text(&self, k: usize) -> Result<&'a str, String> {
        let node = self.doc.node(k, self.input);
        if node.kind() != JsonKind::Number {
            return Err(format!("the value at byte {} is not a number", node.start()));
        }
        std::str::from_utf8(&self.input[node.start()..node.end()]).map_err(|why| format!("the number at byte {} is not text: {why}", node.start()))
    }

    /// The whole number member `name` of object `k`, where it has one.
    fn index(&self, k: usize, name: &str) -> Result<Option<usize>, String> {
        let Some(m) = self.member(k, name) else { return Ok(None) };
        let text = self.number_text(m)?;
        text.parse::<usize>().map(Some).map_err(|why| format!("`{name}` is {text}, not a whole number: {why}"))
    }

    /// Number `k` as the nearest 64-bit float to its text.
    fn float(&self, k: usize) -> Result<f64, String> {
        let text = self.number_text(k)?;
        text.parse::<f64>().map_err(|why| format!("{text} is not a number: {why}"))
    }

    /// The array of numbers member `name` of object `k`, where it has one.
    fn floats(&self, k: usize, name: &str) -> Result<Option<Vec<f64>>, String> {
        if self.member(k, name).is_none() {
            return Ok(None);
        }
        self.array(k, name)?.into_iter().map(|v| self.float(v)).collect::<Result<Vec<f64>, String>>().map(Some)
    }

    /// The string member `name` of object `k`, where it has one.
    fn string(&self, k: usize, name: &str) -> Result<Option<String>, String> {
        let Some(m) = self.member(k, name) else { return Ok(None) };
        match self.doc.node(m, self.input).text() {
            Some(text) => Ok(Some(text.into_owned())),
            None => Err(format!("`{name}` is not a string")),
        }
    }

    /// The names of the members of the object member `name` of `k`.
    fn names(&self, k: usize, name: &str) -> Vec<String> {
        match self.member(k, name) {
            Some(m) => self.children[m].iter().filter_map(|&c| self.doc.node(c, self.input).name().map(std::borrow::Cow::into_owned)).collect(),
            None => Vec::new(),
        }
    }

    fn strings(&self, k: usize, name: &str) -> Result<Vec<String>, String> {
        self.array(k, name)?
            .into_iter()
            .map(|v| self.doc.node(v, self.input).text().map(std::borrow::Cow::into_owned).ok_or_else(|| format!("a value of `{name}` is not a string")))
            .collect()
    }

    fn gltf(&self) -> Result<Gltf, String> {
        let root = 0usize;
        if self.doc.is_empty() || self.kind(root) != JsonKind::Object {
            return Err("the document is not a JSON object".to_string());
        }
        let mut accessors = Vec::new();
        for a in self.array(root, "accessors")? {
            let component = self.index(a, "componentType")?.ok_or("an accessor with no componentType")?;
            let component = Component::numbered(component as u64).ok_or_else(|| format!("componentType {component} is not a glTF component type"))?;
            let width = match self.string(a, "type")?.as_deref() {
                Some("SCALAR") => 1,
                Some("VEC2") => 2,
                Some("VEC3") => 3,
                Some("VEC4" | "MAT2") => 4,
                Some("MAT3") => 9,
                Some("MAT4") => 16,
                other => return Err(format!("an accessor of type {other:?}, which glTF does not have")),
            };
            let normalized = match self.member(a, "normalized") {
                Some(m) => {
                    let node = self.doc.node(m, self.input);
                    node.kind() == JsonKind::Bool && &self.input[node.start()..node.end()] == b"true"
                }
                None => false,
            };
            accessors.push(Accessor {
                view: self.index(a, "bufferView")?,
                offset: self.index(a, "byteOffset")?.unwrap_or(0),
                component,
                normalized,
                count: self.index(a, "count")?.ok_or("an accessor with no count")?,
                width,
                sparse: self.member(a, "sparse").is_some(),
            });
        }
        let mut views = Vec::new();
        for v in self.array(root, "bufferViews")? {
            views.push(View {
                buffer: self.index(v, "buffer")?.ok_or("a buffer view with no buffer")?,
                offset: self.index(v, "byteOffset")?.unwrap_or(0),
                length: self.index(v, "byteLength")?.ok_or("a buffer view with no byteLength")?,
                stride: self.index(v, "byteStride")?,
            });
        }
        let mut buffers = Vec::new();
        for buffer in self.array(root, "buffers")? {
            buffers.push((self.index(buffer, "byteLength")?.ok_or("a buffer with no byteLength")?, self.string(buffer, "uri")?));
        }
        let mut meshes = Vec::new();
        for mesh in self.array(root, "meshes")? {
            let mut primitives = Vec::new();
            for p in self.array(mesh, "primitives")? {
                let mut attributes = Vec::new();
                if let Some(attrs) = self.member(p, "attributes") {
                    for &a in &self.children[attrs] {
                        let name = self.doc.node(a, self.input).name().map_or(String::new(), std::borrow::Cow::into_owned);
                        let text = self.number_text(a)?;
                        let accessor = text.parse::<usize>().map_err(|why| format!("attribute {name} names accessor {text}, not a whole number: {why}"))?;
                        attributes.push((name, accessor));
                    }
                }
                let mode = self.index(p, "mode")?.unwrap_or(4);
                let mode = u8::try_from(mode).map_err(|why| format!("mode {mode}: {why}"))?;
                primitives.push(Primitive { attributes, indices: self.index(p, "indices")?, mode, material: self.index(p, "material")?, extensions: self.names(p, "extensions") });
            }
            meshes.push(primitives);
        }
        let mut nodes = Vec::new();
        for n in self.array(root, "nodes")? {
            let children = self.array(n, "children")?
                .into_iter()
                .map(|c| self.number_text(c).and_then(|text| text.parse::<usize>().map_err(|why| format!("a child {text}: {why}"))))
                .collect::<Result<Vec<usize>, String>>()?;
            nodes.push(Node {
                name: self.string(n, "name")?,
                children,
                mesh: self.index(n, "mesh")?,
                matrix: self.floats(n, "matrix")?,
                translation: self.floats(n, "translation")?,
                rotation: self.floats(n, "rotation")?,
                scale: self.floats(n, "scale")?,
            });
        }
        let mut scenes = Vec::new();
        for s in self.array(root, "scenes")? {
            let roots = self.array(s, "nodes")?
                .into_iter()
                .map(|r| self.number_text(r).and_then(|text| text.parse::<usize>().map_err(|why| format!("a scene's node {text}: {why}"))))
                .collect::<Result<Vec<usize>, String>>()?;
            scenes.push(roots);
        }
        let mut images = Vec::new();
        for i in self.array(root, "images")? {
            images.push(Image { view: self.index(i, "bufferView")?, mime: self.string(i, "mimeType")?, uri: self.string(i, "uri")? });
        }
        let (version, generator) = match self.member(root, "asset") {
            Some(asset) if self.kind(asset) == JsonKind::Object => (self.string(asset, "version")?, self.string(asset, "generator")?),
            Some(asset) => return Err(format!("`asset` at byte {} is not an object", self.doc.node(asset, self.input).start())),
            None => (None, None),
        };
        Ok(Gltf {
            accessors,
            views,
            buffers,
            meshes,
            nodes,
            scenes,
            images,
            extensions_used: self.strings(root, "extensionsUsed")?,
            extensions_required: self.strings(root, "extensionsRequired")?,
            version,
            generator,
        })
    }
}

impl Gltf {
    /// Where element `i` of accessor `a` starts in its buffer.
    ///
    /// # Errors
    ///
    /// An accessor with no view, whose elements are zeros that are not in the
    /// buffer, or a view or element past what the document declares.
    pub fn element_at(&self, a: usize, i: usize) -> Result<usize, String> {
        let accessor = self.accessors.get(a).ok_or_else(|| format!("no accessor {a}"))?;
        let v = accessor.view.ok_or_else(|| format!("accessor {a} has no buffer view; its elements are zeros"))?;
        let view = self.views.get(v).ok_or_else(|| format!("accessor {a} names buffer view {v}, which the document lacks"))?;
        let element = accessor.width * accessor.component.bytes();
        let stride = view.stride.unwrap_or(element);
        let at = view.offset + accessor.offset + i * stride;
        if accessor.offset + i * stride + element > view.length {
            return Err(format!("element {i} of accessor {a} runs past buffer view {v}"));
        }
        Ok(at)
    }

    /// Component `j` of element `i` of accessor `a`, read from `buffer`, the
    /// bytes of the accessor's buffer, as written.
    ///
    /// # Errors
    ///
    /// What [`Gltf::element_at`] refuses, or a buffer that ends first.
    pub fn component<'b>(&self, buffer: &'b [u8], a: usize, i: usize, j: usize) -> Result<Written<'b>, String> {
        let accessor = &self.accessors[a];
        let at = self.element_at(a, i)? + j * accessor.component.bytes();
        accessor.component.read(buffer, at).ok_or_else(|| format!("element {i} of accessor {a} runs past its buffer"))
    }

    /// The mesh of primitive `p` of mesh `m`: its faces as indices of its
    /// vertices, the elements of its `POSITION` accessor, read from
    /// `buffer`. Triangles are its faces in order; a strip's and a fan's
    /// triangles are the ones glTF 2.0 section 3.7.2.1 builds from their
    /// vertices; points and lines make no face.
    ///
    /// # Errors
    ///
    /// No `POSITION` attribute; indices that are not unsigned integers or name
    /// no vertex; a sparse accessor, whose substitutions this reading does
    /// not apply; what [`Gltf::component`] refuses.
    pub fn primitive_mesh(&self, buffer: &[u8], m: usize, p: usize) -> Result<Mesh, String> {
        let primitive = &self.meshes[m][p];
        let position = primitive.attributes.iter().find(|(name, _)| name == "POSITION").map(|&(_, a)| a).ok_or("a primitive with no POSITION")?;
        let vertices = self.accessors[position].count;
        // A count is checked against its view's bytes before a store is made for it:
        // the last element of each accessor must end inside its view.
        if vertices > 0 {
            self.element_at(position, vertices - 1)?;
        }
        let order: Vec<u32> = match primitive.indices {
            Some(a) => {
                if self.accessors[a].sparse {
                    return Err(format!("indices accessor {a} is sparse"));
                }
                if self.accessors[a].count > 0 {
                    self.element_at(a, self.accessors[a].count - 1)?;
                }
                let mut order = Vec::with_capacity(self.accessors[a].count);
                for i in 0..self.accessors[a].count {
                    let index = match self.component(buffer, a, i, 0)? {
                        Written::Unsigned(n) if (n as usize) < vertices => n as u32,
                        other => return Err(format!("index {i} of accessor {a} is {other:?}, which names no vertex of {vertices}")),
                    };
                    order.push(index);
                }
                order
            }
            None => (0..u32::try_from(vertices).map_err(|why| format!("{vertices} vertices: {why}"))?).collect(),
        };
        let corners: Vec<u32> = match primitive.mode {
            4 => order[..order.len() - order.len() % 3].to_vec(),
            5 => (0..order.len().saturating_sub(2)).flat_map(|i| [order[i], order[i + 1 + i % 2], order[i + 2 - i % 2]]).collect(),
            6 => (0..order.len().saturating_sub(2)).flat_map(|i| [order[i + 1], order[i + 2], order[0]]).collect(),
            _ => Vec::new(),
        };
        let first = (0..u32::try_from(vertices).map_err(|why| format!("{vertices} vertices: {why}"))?).collect();
        Ok(Mesh { identity: Identity::Indexed, vertices, corners, offsets: None, arity: 3, first })
    }

    /// The bytes of buffer view `v` in `buffer`, the bytes of buffer 0, which
    /// a GLB file holds in its binary chunk.
    ///
    /// # Errors
    ///
    /// No such view, a view of another buffer, or one that runs past
    /// `buffer`.
    pub fn view_bytes<'b>(&self, buffer: &'b [u8], v: usize) -> Result<&'b [u8], String> {
        let view = self.views.get(v).ok_or_else(|| format!("no buffer view {v}"))?;
        if view.buffer != 0 {
            return Err(format!("buffer view {v} is in buffer {}, outside the file", view.buffer));
        }
        view.offset.checked_add(view.length).and_then(|end| buffer.get(view.offset..end)).ok_or_else(|| format!("buffer view {v} runs past the binary chunk"))
    }

    /// Primitive `p` of mesh `m` as a primitive member's bytes and fields
    /// ([`crate::mesh::primitive`]): its `POSITION` elements, three 32-bit
    /// floats each, and the triangles [`Gltf::primitive_mesh`] reads, both
    /// from `buffer`.
    ///
    /// # Errors
    ///
    /// What [`Gltf::primitive_mesh`] refuses, or a `POSITION` of anything but
    /// three floats as written.
    pub fn primitive_member(&self, buffer: &[u8], m: usize, p: usize) -> Result<(Vec<u8>, Vec<crate::detect::Field>), String> {
        let mesh = self.primitive_mesh(buffer, m, p)?;
        let position = self.meshes[m][p].attributes.iter().find(|(name, _)| name == "POSITION").map(|&(_, a)| a).ok_or("a primitive with no POSITION")?;
        let accessor = &self.accessors[position];
        if accessor.component != Component::F32 || accessor.width != 3 || accessor.sparse {
            return Err(format!("its POSITION, accessor {position}, is not three floats as written"));
        }
        let mut vertices = Vec::with_capacity(accessor.count);
        for i in 0..accessor.count {
            let mut v = [0f64; 3];
            for (j, c) in v.iter_mut().enumerate() {
                *c = self.component(buffer, position, i, j)?.value()?;
            }
            vertices.push(v);
        }
        crate::mesh::primitive(&vertices, false, &mesh)
    }
}

/// The parts of the GLB file `b`, each a member: its JSON chunk as `json`;
/// each encoded image in a buffer view as `images/N`, `N` the position among
/// the document's images of the first image read from that view; each buffer
/// view neither an image nor a mesh primitive reads as `views/N`; and each
/// primitive of each mesh as `meshes/M/P`, a primitive member the mesh cut
/// reads ([`Gltf::primitive_member`]). A view a primitive reads, by an
/// attribute or its indices, is reached through the primitive and the
/// document, and is not a member of its own, so the bytes of an attribute other
/// than `POSITION` are in no member. A part that cannot be read is an error
/// naming it and why, beside the parts that can.
///
/// # Errors
///
/// A GLB file [`glb`] refuses, or whose document [`document`] refuses.
pub fn members(b: &[u8]) -> Result<crate::archive::Opened, String> {
    use crate::archive::Member;
    let parts = glb_parts(b)?;
    let json = &b[parts.json.0..parts.json.1];
    let doc = document(json).map_err(|why| why.to_string())?;
    let buffer: &[u8] = match parts.bin {
        Some((start, end)) => &b[start..end],
        None => &[],
    };
    let mut members = Vec::new();
    let mut errors = Vec::new();
    match crate::spill::Bytes::copied(json) {
        Ok(bytes) => members.push(Member { path: "json".to_string(), bytes, fields: Vec::new() }),
        Err(why) => errors.push(format!("json: {why}")),
    }
    // The views an image is read from, each the member of its first image
    // alone, so each encoded image is one member.
    let mut imaged = vec![false; doc.views.len()];
    for (i, image) in doc.images.iter().enumerate() {
        // An image at a URI is outside the file, and no part of it.
        let Some(v) = image.view else {
            continue;
        };
        if imaged.get(v) == Some(&true) {
            continue;
        }
        match doc.view_bytes(buffer, v).and_then(crate::spill::Bytes::copied) {
            Ok(bytes) => {
                imaged[v] = true;
                members.push(Member { path: format!("images/{i}"), bytes, fields: Vec::new() });
            }
            Err(why) => errors.push(format!("images/{i}: {why}")),
        }
    }
    // The views a mesh primitive reads, by an attribute or its indices.
    let mut meshed = vec![false; doc.views.len()];
    for primitive in doc.meshes.iter().flatten() {
        for a in primitive.attributes.iter().map(|&(_, a)| a).chain(primitive.indices) {
            if let Some(v) = doc.accessors.get(a).and_then(|accessor| accessor.view)
                && let Some(read) = meshed.get_mut(v)
            {
                *read = true;
            }
        }
    }
    for v in (0..doc.views.len()).filter(|&v| !imaged[v] && !meshed[v]) {
        match doc.view_bytes(buffer, v).and_then(crate::spill::Bytes::copied) {
            Ok(bytes) => members.push(Member { path: format!("views/{v}"), bytes, fields: Vec::new() }),
            Err(why) => errors.push(format!("views/{v}: {why}")),
        }
    }
    for (m, primitives) in doc.meshes.iter().enumerate() {
        for p in 0..primitives.len() {
            match doc.primitive_member(buffer, m, p) {
                Ok((bytes, fields)) => members.push(Member { path: format!("meshes/{m}/{p}"), bytes: bytes.into(), fields }),
                Err(why) => errors.push(format!("meshes/{m}/{p}: {why}")),
            }
        }
    }
    Ok(crate::archive::Opened { kind: "glb", members, errors })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{document, glb, members};
    use crate::mesh::Written;

    /// A GLB of one triangle, the fixture the mesh cut's tests read: its
    /// asset names the generator `trex test`, its three positions come
    /// first in the binary chunk and its three 16-bit indices after them,
    /// the chunk padded to 44 bytes, and one node draws its mesh.
    pub(crate) fn triangle() -> Vec<u8> {
        let json = r#"{"asset":{"version":"2.0","generator":"trex test"},"buffers":[{"byteLength":42}],"bufferViews":[{"buffer":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":6}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}],"meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}],"nodes":[{"mesh":0}],"scenes":[{"nodes":[0]}]}"#;
        let mut bin = Vec::new();
        for v in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for c in v {
                bin.extend(c.to_le_bytes());
            }
        }
        for i in [0u16, 1, 2] {
            bin.extend(i.to_le_bytes());
        }
        file(json, &bin)
    }

    /// A GLB of `json` and `bin`, each chunk padded to four bytes as the
    /// format asks.
    fn file(json: &str, bin: &[u8]) -> Vec<u8> {
        let mut j = json.as_bytes().to_vec();
        while !j.len().is_multiple_of(4) {
            j.push(b' ');
        }
        let mut data = bin.to_vec();
        while !data.len().is_multiple_of(4) {
            data.push(0);
        }
        let length = u32::try_from(12 + 8 + j.len() + 8 + data.len()).expect("a test's file");
        let mut out = b"glTF".to_vec();
        out.extend(2u32.to_le_bytes());
        out.extend(length.to_le_bytes());
        out.extend(u32::try_from(j.len()).expect("a test's chunk").to_le_bytes());
        out.extend(0x4E4F_534Au32.to_le_bytes());
        out.extend(j);
        out.extend(u32::try_from(data.len()).expect("a test's chunk").to_le_bytes());
        out.extend(0x004E_4942u32.to_le_bytes());
        out.extend(data);
        out
    }

    /// A GLB's members contain each encoded image once, under the number of the
    /// first image read from it, and list as a view only what neither an
    /// image nor a primitive reads: here one view two images share, the two
    /// views the primitive reads and one view nothing reads.
    #[test]
    fn each_encoded_image_is_one_member_and_no_view_a_part_reads_is_a_member() {
        let json = r#"{"asset":{"version":"2.0"},"buffers":[{"byteLength":56}],"bufferViews":[{"buffer":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":6},{"buffer":0,"byteOffset":44,"byteLength":8},{"buffer":0,"byteOffset":52,"byteLength":4}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}],"images":[{"bufferView":2,"mimeType":"image/png"},{"bufferView":2,"mimeType":"image/png"}],"meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}],"nodes":[{"mesh":0}],"scenes":[{"nodes":[0]}]}"#;
        let mut bin = Vec::new();
        for v in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for c in v {
                bin.extend(c.to_le_bytes());
            }
        }
        for i in [0u16, 1, 2] {
            bin.extend(i.to_le_bytes());
        }
        bin.extend([0u8, 0]);
        let image = b"\x89PNG\r\n\x1a\n";
        bin.extend(image);
        bin.extend([1u8, 2, 3, 4]);
        let opened = members(&file(json, &bin)).expect("opens");
        assert!(opened.errors.is_empty(), "{:?}", opened.errors);
        let paths: Vec<&str> = opened.members.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(paths, ["json", "images/0", "views/3", "meshes/0/0"]);
        assert_eq!(opened.members[1].bytes, image);
        assert_eq!(opened.members[2].bytes, [1u8, 2, 3, 4]);
    }

    /// A triangle strip of four vertices with 16-bit indices reads as the
    /// two triangles glTF 2.0 section 3.7.2.1 builds from a strip, each
    /// position as its bits, and its node's translation as written.
    #[test]
    fn a_strip_reads_as_the_triangles_the_specification_makes() {
        let json = r#"{"asset":{"version":"2.0"},"buffers":[{"byteLength":56}],"bufferViews":[{"buffer":0,"byteLength":48},{"buffer":0,"byteOffset":48,"byteLength":8}],"accessors":[{"bufferView":0,"componentType":5126,"count":4,"type":"VEC3"},{"bufferView":1,"componentType":5123,"count":4,"type":"SCALAR"}],"meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1,"mode":5}]}],"nodes":[{"mesh":0,"translation":[1,2,3]}],"scenes":[{"nodes":[0]}]}"#;
        let mut bin = Vec::new();
        for v in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]] {
            for c in v {
                bin.extend(c.to_le_bytes());
            }
        }
        for i in [0u16, 1, 2, 3] {
            bin.extend(i.to_le_bytes());
        }
        let b = file(json, &bin);
        let parts = glb(&b).expect("a GLB");
        let doc = document(&b[parts.json.0..parts.json.1]).expect("its document");
        let (start, end) = parts.bin.expect("a binary chunk");
        let buffer = &b[start..end];
        let mesh = doc.primitive_mesh(buffer, 0, 0).expect("the strip's mesh");
        assert_eq!(mesh.corners, vec![0, 1, 2, 1, 3, 2]);
        assert_eq!(mesh.vertices, 4);
        assert_eq!(doc.component(buffer, 0, 3, 1), Ok(Written::F32(1.0f32.to_bits())));
        assert_eq!(doc.nodes[0].mesh, Some(0));
        assert_eq!(doc.nodes[0].translation, Some(vec![1.0, 2.0, 3.0]));
        assert_eq!(doc.scenes, vec![vec![0]]);
    }
}

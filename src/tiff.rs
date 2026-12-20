//! A TIFF image read as its pixels: the image file directories walked, the
//! first one's strips or tiles decompressed and unpacked, the samples
//! brought to eight or sixteen bits, and the colors given as the photometric
//! interpretation says, as libtiff gives them; with how each pixel traces
//! back to the strip or tile that holds it, for the lens that maps them.
//! Every directory, the SubIFDs included, is a member of the file, each a
//! TIFF of its own.
//!
//! ```
//! assert!(trex::tiff::is_tiff(b"II*\0\x08\0\0\0"));
//! assert!(!trex::tiff::is_tiff(b"GIF89a"));
//! ```

use crate::archive::{Member, Opened};
use crate::ccitt::Scheme;
use crate::detect::Field;
use crate::lzw::{self, Order};
use crate::spill::{ReadError, Refused};

/// Whether `head` opens a classic TIFF: a byte order mark and the number 42.
#[must_use]
pub fn is_tiff(head: &[u8]) -> bool {
    head.starts_with(b"II*\0") || head.starts_with(b"MM\0*")
}

/// The values of one tag.
#[derive(Clone, Debug, PartialEq)]
pub enum Values {
    /// Bytes, shorts, longs and their signed kinds, as integers.
    Numbers(Vec<i64>),
    /// Rationals, each as its numerator and denominator.
    Rationals(Vec<(i64, i64)>),
    /// ASCII, its ending NUL dropped.
    Text(String),
    /// Undefined bytes, and floats, kept raw.
    Raw(Vec<u8>),
}

/// One entry of a directory: the tag, the type code, how many values, where
/// the values are in the file, and the values read.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub tag: u16,
    pub kind: u16,
    pub count: usize,
    pub at: usize,
    pub values: Values,
}

/// An image file directory: where it is, its entries in file order, and
/// where the next directory is, 0 for none.
#[derive(Clone, Debug, PartialEq)]
pub struct Directory {
    pub at: usize,
    pub entries: Vec<Entry>,
    pub next: usize,
}

impl Directory {
    #[must_use]
    pub fn get(&self, tag: u16) -> Option<&Entry> {
        self.entries.iter().find(|e| e.tag == tag)
    }

    /// The integer values of `tag`, where it is numbers.
    #[must_use]
    pub fn numbers(&self, tag: u16) -> &[i64] {
        match self.get(tag).map(|e| &e.values) {
            Some(Values::Numbers(v)) => v,
            _ => &[],
        }
    }

    /// The first integer value of `tag`.
    #[must_use]
    pub fn number(&self, tag: u16) -> Option<i64> {
        self.numbers(tag).first().copied()
    }

    /// The first integer value of `tag` as a size, or `default`.
    fn size(&self, tag: u16, default: usize) -> usize {
        match self.number(tag) {
            Some(v) if v >= 0 => v as usize,
            _ => default,
        }
    }

    /// The rational values of `tag`, each as libtiff makes a float of it: the
    /// numerator and the denominator each converted, then divided.
    #[must_use]
    pub fn rationals(&self, tag: u16) -> Vec<f32> {
        match self.get(tag).map(|e| &e.values) {
            Some(Values::Rationals(v)) => v
                .iter()
                .map(|&(a, b)| if b == 0 { 0.0 } else { a as f32 / b as f32 })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The raw bytes of `tag`, where it is of the undefined type.
    #[must_use]
    pub fn raw(&self, tag: u16) -> &[u8] {
        match self.get(tag).map(|e| &e.values) {
            Some(Values::Raw(v)) => v,
            _ => &[],
        }
    }
}

/// The bytes one value of a type takes; 0 for a type the standard does not
/// have.
fn type_size(kind: u16) -> usize {
    match kind {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 | 13 => 4,
        5 | 10 | 12 | 16..=18 => 8,
        _ => 0,
    }
}

/// A reader of the file's integers in its byte order.
#[derive(Clone, Copy)]
struct Bytes<'a> {
    data: &'a [u8],
    little: bool,
}

impl Bytes<'_> {
    fn u16(&self, at: usize) -> Option<u16> {
        let b = self.data.get(at..at + 2)?;
        Some(if self.little {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        })
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let b = self.data.get(at..at + 4)?;
        Some(if self.little {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
        } else {
            u32::from_be_bytes([b[0], b[1], b[2], b[3]])
        })
    }

    /// The directory at `at`: its entries, each with its values read where
    /// the file holds them whole.
    fn directory(&self, at: usize) -> Result<Directory, String> {
        let count = usize::from(self.u16(at).ok_or_else(|| {
            format!(
                "the file ends at byte {} inside the directory count at byte {at}",
                self.data.len()
            )
        })?);
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let e = at + 2 + 12 * i;
            let (Some(tag), Some(kind), Some(n)) = (self.u16(e), self.u16(e + 2), self.u32(e + 4))
            else {
                return Err(format!(
                    "the file ends at byte {} inside entry {i} of the directory at byte {at}",
                    self.data.len()
                ));
            };
            let n = n as usize;
            let size = type_size(kind);
            let total = size * n;
            let start = if total <= 4 {
                e + 8
            } else {
                self.u32(e + 8).map_or(usize::MAX, |o| o as usize)
            };
            let values = match self.data.get(start..start.saturating_add(total)) {
                Some(raw) if size > 0 => self.values(kind, n, raw),
                _ => Values::Raw(Vec::new()),
            };
            entries.push(Entry {
                tag,
                kind,
                count: n,
                at: start,
                values,
            });
        }
        let next = self.u32(at + 2 + 12 * count).ok_or_else(|| {
            format!(
                "the file ends at byte {} before the link after the directory at byte {at}",
                self.data.len()
            )
        })? as usize;
        Ok(Directory { at, entries, next })
    }

    /// `n` values of type `kind` from `raw`.
    fn values(&self, kind: u16, n: usize, raw: &[u8]) -> Values {
        let word = |k: usize| self.u16_of(raw, k);
        let long = |k: usize| self.u32_of(raw, k);
        match kind {
            1 | 7 if kind == 7 => Values::Raw(raw.to_vec()),
            1 => Values::Numbers(raw.iter().map(|&b| i64::from(b)).collect()),
            6 => Values::Numbers(raw.iter().map(|&b| i64::from(b as i8)).collect()),
            2 => {
                let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                Values::Text(String::from_utf8_lossy(&raw[..end]).into_owned())
            }
            3 => Values::Numbers((0..n).map(|k| i64::from(word(2 * k))).collect()),
            8 => Values::Numbers((0..n).map(|k| i64::from(word(2 * k) as i16)).collect()),
            4 | 13 => Values::Numbers((0..n).map(|k| i64::from(long(4 * k))).collect()),
            9 => Values::Numbers((0..n).map(|k| i64::from(long(4 * k) as i32)).collect()),
            5 => Values::Rationals((0..n).map(|k| (i64::from(long(8 * k)), i64::from(long(8 * k + 4)))).collect()),
            10 => Values::Rationals((0..n).map(|k| (i64::from(long(8 * k) as i32), i64::from(long(8 * k + 4) as i32))).collect()),
            _ => Values::Raw(raw.to_vec()),
        }
    }

    fn u16_of(&self, raw: &[u8], k: usize) -> u16 {
        if self.little {
            u16::from_le_bytes([raw[k], raw[k + 1]])
        } else {
            u16::from_be_bytes([raw[k], raw[k + 1]])
        }
    }

    fn u32_of(&self, raw: &[u8], k: usize) -> u32 {
        let b = [raw[k], raw[k + 1], raw[k + 2], raw[k + 3]];
        if self.little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    }
}

/// What a walk of the file finds: the byte order, every directory with its
/// path (the main chain numbered from 1, a SubIFD as `1/2`, the second
/// SubIFD of the first directory), and the faults that cut the walk short.
#[derive(Clone, Debug, PartialEq)]
pub struct Parsed {
    pub little: bool,
    pub directories: Vec<(String, Directory)>,
    pub faults: Vec<String>,
}

/// The directories of `file`: the main chain from the header's offset, and
/// the SubIFDs each names.
///
/// # Errors
///
/// No TIFF header; a BigTIFF, which is not read; a first directory the
/// file does not hold.
pub fn walk(file: &[u8]) -> Result<Parsed, String> {
    if !is_tiff(file) {
        if file.starts_with(b"II+\0") || file.starts_with(b"MM\0+") {
            return Err("a BigTIFF, which is not read".to_string());
        }
        return Err("no TIFF header".to_string());
    }
    let bytes = Bytes {
        data: file,
        little: file.starts_with(b"II"),
    };
    let first = bytes
        .u32(4)
        .ok_or_else(|| format!("the file ends at byte {} inside the header", file.len()))?
        as usize;
    if first < 8 {
        return Err(format!(
            "a first directory at byte {first}, inside the header"
        ));
    }
    let mut parsed = Parsed {
        little: bytes.little,
        directories: Vec::new(),
        faults: Vec::new(),
    };
    let mut seen = Vec::new();
    let mut at = first;
    let mut number = 1;
    while at != 0 {
        if seen.contains(&at) {
            parsed.faults.push(format!(
                "directory {number} would be the directory at byte {at} again"
            ));
            break;
        }
        seen.push(at);
        let directory = match bytes.directory(at) {
            Ok(d) => d,
            Err(e) => {
                parsed.faults.push(format!("directory {number}: {e}"));
                break;
            }
        };
        let subs: Vec<usize> = directory
            .numbers(330)
            .iter()
            .filter(|&&o| o > 0)
            .map(|&o| o as usize)
            .collect();
        let next = directory.next;
        parsed.directories.push((number.to_string(), directory));
        for (m, sub) in subs.into_iter().enumerate() {
            let path = format!("{number}/{}", m + 1);
            if seen.contains(&sub) {
                parsed.faults.push(format!(
                    "{path} would be a directory already walked, at byte {sub}"
                ));
                continue;
            }
            seen.push(sub);
            match bytes.directory(sub) {
                Ok(d) => parsed.directories.push((path, d)),
                Err(e) => parsed.faults.push(format!("{path}: {e}")),
            }
        }
        at = next;
        number += 1;
    }
    if parsed.directories.is_empty() && parsed.faults.is_empty() {
        parsed.faults.push("no directory".to_string());
    }
    Ok(parsed)
}

/// The name a compression shows under in the fields, the one the detect
/// fields use; the number where it has no name.
#[must_use]
pub fn compression_name(compression: u16) -> String {
    match compression {
        1 => "none".to_string(),
        2..=4 => "ccitt".to_string(),
        5 => "lzw".to_string(),
        6 | 7 => "jpeg".to_string(),
        8 | 32946 => "deflate".to_string(),
        32773 => "packbits".to_string(),
        34712 => "jpeg2000".to_string(),
        34892 => "lossy_jpeg".to_string(),
        other => other.to_string(),
    }
}

/// What a compression the crate does not read is called, for the refusal.
fn unread_compression(compression: u16) -> String {
    match compression {
        32766 => "NeXT".to_string(),
        32771 => "word-aligned CCITT RLE".to_string(),
        32809 => "ThunderScan".to_string(),
        32895..=32898 => "IT8".to_string(),
        32908 => "Pixar film".to_string(),
        32909 => "PixarLog".to_string(),
        32947 => "Kodak DCS".to_string(),
        34661 => "JBIG".to_string(),
        34676 => "SGILog".to_string(),
        34677 => "SGILog24".to_string(),
        34712 => "JPEG 2000".to_string(),
        34887 => "LERC".to_string(),
        34892 => "lossy JPEG".to_string(),
        34925 => "LZMA".to_string(),
        50000 => "Zstd".to_string(),
        50001 => "WebP".to_string(),
        50002 => "JPEG XL".to_string(),
        other => format!("compression {other}"),
    }
}

/// The name a photometric interpretation shows under in the fields before
/// the pixels are made, the one the detect fields use; the number where it
/// has no name.
#[must_use]
pub fn color_name(photometric: u16) -> String {
    match photometric {
        0 | 1 => "gray".to_string(),
        2 => "rgb".to_string(),
        3 => "palette".to_string(),
        4 => "mask".to_string(),
        5 => "cmyk".to_string(),
        6 => "ycbcr".to_string(),
        8 => "cielab".to_string(),
        9 => "icclab".to_string(),
        10 => "itulab".to_string(),
        32803 => "cfa".to_string(),
        32844 => "logl".to_string(),
        32845 => "logluv".to_string(),
        34892 => "linear_raw".to_string(),
        other => other.to_string(),
    }
}

/// The color the pixels come out in: a palette and YCbCr as red, green and
/// blue, the rest as stored.
fn output_color(photometric: u16) -> String {
    match photometric {
        0 | 1 | 4 => "gray".to_string(),
        2 | 3 | 6 => "rgb".to_string(),
        other => color_name(other),
    }
}

/// What the subfile type says a directory holds: `full`, or the kinds its
/// bits name.
fn subfile_name(d: &Directory) -> String {
    match (d.number(254), d.number(255)) {
        (Some(bits), _) => {
            let mut parts = Vec::new();
            if bits & 1 != 0 {
                parts.push("reduced");
            }
            if bits & 2 != 0 {
                parts.push("page");
            }
            if bits & 4 != 0 {
                parts.push("mask");
            }
            if parts.is_empty() { "full".to_string() } else { parts.join(" ") }
        }
        (None, Some(2)) => "reduced".to_string(),
        (None, Some(3)) => "page".to_string(),
        _ => "full".to_string(),
    }
}

/// What the first directory says of its image and how the image is stored.
struct Layout {
    little: bool,
    width: usize,
    height: usize,
    spp: usize,
    bps: usize,
    compression: u16,
    photometric: u16,
    photometric_assumed: bool,
    planar: bool,
    predictor: u16,
    reversed: bool,
    colormap: Vec<i64>,
    tile: Option<(usize, usize)>,
    rows_per_strip: usize,
    offsets: Vec<usize>,
    counts: Vec<usize>,
    subsampling: (usize, usize),
    luma: [f32; 3],
    reference: [f32; 6],
    jpeg_tables: Vec<u8>,
    two_d: bool,
    jpeg_proc: usize,
    interchange: Option<(usize, usize)>,
    q_tables: Vec<usize>,
    dc_tables: Vec<usize>,
    ac_tables: Vec<usize>,
    restart: usize,
    predictors: usize,
    point: usize,
}

/// The values of `tag` as libtiff reads a float array: rationals divided in
/// single precision, or whole numbers where the file wrote those instead.
fn floats(d: &Directory, tag: u16) -> Vec<f32> {
    let rationals = d.rationals(tag);
    if rationals.is_empty() { d.numbers(tag).iter().map(|&n| n as f32).collect() } else { rationals }
}

/// Numbers as sizes, where none is negative.
fn sizes(numbers: &[i64], what: &str) -> Result<Vec<usize>, String> {
    numbers.iter().map(|&n| if n < 0 { Err(format!("a negative {what} of {n}")) } else { Ok(n as usize) }).collect()
}

/// The layout of the image directory `d` describes, or why it is not read.
fn layout(d: &Directory, little: bool) -> Result<Layout, String> {
    let interchange = match (d.number(513), d.number(514)) {
        (Some(o), Some(n)) if o > 0 && n > 0 => Some((o as usize, n as usize)),
        _ => None,
    };
    // A directory of nothing but a JPEG interchange stream is an old-style
    // JPEG directory whether or not it says so.
    let compression = match d.number(259) {
        None if interchange.is_some() && d.get(273).is_none() && d.get(324).is_none() => 6,
        None => 1,
        Some(c @ (1..=8 | 32773 | 32946)) => c as u16,
        Some(c) => {
            let name = if (0..=65535).contains(&c) { unread_compression(c as u16) } else { format!("compression {c}") };
            return Err(format!("{name} compression, which is not read"));
        }
    };
    // An old-style JPEG directory may leave its size, its samples and its
    // colors to the JPEG stream it holds; 0 marks what the stream decides.
    let (width, height) = match (d.number(256), d.number(257)) {
        (Some(w), Some(h)) if w > 0 && h > 0 => (w as usize, h as usize),
        (Some(w), Some(h)) => return Err(format!("an image of {w} by {h} pixels")),
        (None, None) if compression == 6 => (0, 0),
        _ => return Err("no image size".to_string()),
    };
    let spp = match d.number(277) {
        Some(n) if n > 0 => n as usize,
        Some(n) => return Err(format!("{n} samples a pixel")),
        None if compression == 6 => 0,
        None => 1,
    };
    let bits = d.numbers(258);
    let bps = match bits.first() {
        Some(&b) => b,
        None => 1,
    };
    if bits.iter().any(|&b| b != bps) {
        let list: Vec<String> = bits.iter().map(ToString::to_string).collect();
        return Err(format!("samples of differing depths, {}", list.join(", ")));
    }
    if !(1..=32).contains(&bps) {
        return Err(format!("{bps}-bit samples, which are not read"));
    }
    let bps = bps as usize;
    match d.number(339) {
        None | Some(1 | 4) => {}
        Some(2) => return Err("signed integer samples, which are not read".to_string()),
        Some(3) => return Err("floating point samples, which are not read".to_string()),
        Some(5 | 6) => return Err("complex samples, which are not read".to_string()),
        Some(f) => return Err(format!("sample format {f}")),
    }
    // Without a photometric interpretation libtiff takes fax data as white
    // is zero, old-style JPEG as YCbCr, three samples as RGB and the rest as
    // black is zero.
    let photometric_assumed = d.number(262).is_none();
    let photometric = match d.number(262) {
        Some(p) if (0..=65535).contains(&p) => p as u16,
        Some(p) => return Err(format!("photometric interpretation {p}")),
        None if (2..=4).contains(&compression) => 0,
        None if compression == 6 => 6,
        None if spp >= 3 => 2,
        None => 1,
    };
    let planar = match d.number(284) {
        None | Some(1) => false,
        Some(2) => true,
        Some(p) => return Err(format!("planar configuration {p}")),
    };
    let predictor = match d.number(317) {
        None | Some(1) => 1,
        Some(2) => {
            if !matches!(bps, 8 | 16 | 32) {
                return Err(format!("horizontal differencing of {bps}-bit samples, which is not read"));
            }
            2
        }
        Some(3) => return Err("floating point differencing, which is not read".to_string()),
        Some(p) => return Err(format!("predictor {p}")),
    };
    let reversed = match d.number(266) {
        None | Some(1) => false,
        Some(2) => true,
        Some(f) => return Err(format!("fill order {f}")),
    };
    let colormap = d.numbers(320).to_vec();
    // A sizeless old-style JPEG directory leaves its colors to its stream.
    match photometric {
        _ if width == 0 => {}
        3 => {
            if bps > 16 {
                return Err(format!("a palette of {bps}-bit indexes, which is not read"));
            }
            let wanted = 3 << bps;
            if colormap.len() != wanted {
                return Err(format!("a colormap of {} entries where {bps}-bit indexes take {wanted}", colormap.len()));
            }
        }
        6 => {
            if spp != 3 && spp != 0 {
                return Err(format!("YCbCr with {spp} samples a pixel"));
            }
            if bps != 8 && compression != 7 {
                return Err(format!("{bps}-bit YCbCr, which is not read"));
            }
            if planar {
                return Err("YCbCr in separate planes, which is not read".to_string());
            }
        }
        _ => {}
    }
    let subsampling = {
        let s = d.numbers(530);
        match (s.first(), s.get(1)) {
            (Some(&h), Some(&v)) if h > 0 && v > 0 => (h as usize, v as usize),
            _ => (2, 2),
        }
    };
    if photometric == 6 && compression != 7 && !matches!(subsampling, (1, 1) | (1, 2) | (2, 1) | (2, 2) | (4, 1) | (4, 2) | (4, 4)) {
        return Err(format!("YCbCr subsampling of {} by {}, which is not read", subsampling.0, subsampling.1));
    }
    if (2..=4).contains(&compression) && (bps != 1 || spp != 1) {
        return Err(format!("fax coding of {spp} samples of {bps} bits, which is not read"));
    }
    // A file with tile dimensions is tiled, its tiles under the tile tags or,
    // as some writers put them, under the strip tags, as libtiff reads them.
    let tile = match (d.get(322), d.get(323)) {
        (Some(_), Some(_)) => {
            let (tw, th) = (d.size(322, 0), d.size(323, 0));
            if tw == 0 || th == 0 {
                return Err(format!("tiles of {tw} by {th} pixels"));
            }
            Some((tw, th))
        }
        _ => None,
    };
    let offsets = if d.get(324).is_some() { d.numbers(324) } else { d.numbers(273) };
    let counts = if d.get(324).is_some() { d.numbers(325) } else { d.numbers(279) };
    if offsets.is_empty() && !(compression == 6 && interchange.is_some()) {
        return Err(if tile.is_some() { "no tile offsets" } else { "no strip offsets" }.to_string());
    }
    let offsets = sizes(offsets, "offset")?;
    let mut counts = sizes(counts, "byte count")?;
    let rows_per_strip = match d.number(278) {
        Some(r) if r > 0 && (r as usize) < height => r as usize,
        _ => height.max(1),
    };
    if counts.is_empty() && !offsets.is_empty() {
        // One uncompressed strip with no byte count holds the whole image.
        if tile.is_none() && offsets.len() == 1 && compression == 1 && !planar && photometric != 6 {
            counts = vec![(width * spp * bps).div_ceil(8) * height];
        } else {
            return Err(if tile.is_some() { "no tile byte counts" } else { "no strip byte counts" }.to_string());
        }
    }
    let luma = match floats(d, 529).as_slice() {
        [r, g, b, ..] => [*r, *g, *b],
        _ => [0.299, 0.587, 0.114],
    };
    let reference = match floats(d, 532).as_slice() {
        [a, b, c, e, f, g, ..] => [*a, *b, *c, *e, *f, *g],
        _ => [0.0, 255.0, 128.0, 255.0, 128.0, 255.0],
    };
    Ok(Layout {
        little,
        width,
        height,
        spp,
        bps,
        compression,
        photometric,
        photometric_assumed,
        planar,
        predictor,
        reversed,
        colormap,
        tile,
        rows_per_strip,
        offsets,
        counts,
        subsampling,
        luma,
        reference,
        jpeg_tables: d.raw(347).to_vec(),
        two_d: compression == 3 && d.number(292).is_some_and(|o| o & 1 == 1),
        jpeg_proc: d.size(512, 1),
        interchange,
        q_tables: sizes(d.numbers(519), "table offset")?,
        dc_tables: sizes(d.numbers(520), "table offset")?,
        ac_tables: sizes(d.numbers(521), "table offset")?,
        restart: d.size(515, 0),
        predictors: d.size(517, 1),
        point: d.size(518, 0),
    })
}

/// One strip or tile: where it lands in the image, which plane it holds, and
/// where its bytes are in the file.
struct Segment {
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    plane: usize,
    offset: usize,
    length: usize,
}

/// The strips or tiles of the image, plane by plane, each with its place.
fn segments(l: &Layout) -> Result<Vec<Segment>, String> {
    let planes = if l.planar { l.spp } else { 1 };
    let mut out = Vec::new();
    let mut take = |index: usize, what: &str, x: usize, y: usize, width: usize, height: usize, plane: usize| -> Result<(), String> {
        let (Some(&offset), Some(&length)) = (l.offsets.get(index), l.counts.get(index)) else {
            return Err(format!("{what} {} has no offset or no byte count", index + 1));
        };
        out.push(Segment { x, y, width, height, plane, offset, length });
        Ok(())
    };
    match l.tile {
        Some((tw, th)) => {
            let (across, down) = (l.width.div_ceil(tw), l.height.div_ceil(th));
            for p in 0..planes {
                for ty in 0..down {
                    for tx in 0..across {
                        take(p * across * down + ty * across + tx, "tile", tx * tw, ty * th, tw, th, p)?;
                    }
                }
            }
        }
        None => {
            let per_plane = l.height.div_ceil(l.rows_per_strip);
            for p in 0..planes {
                for s in 0..per_plane {
                    let y = s * l.rows_per_strip;
                    take(p * per_plane + s, "strip", 0, y, l.width, l.rows_per_strip.min(l.height - y), p)?;
                }
            }
        }
    }
    Ok(out)
}

/// The bytes a segment's samples take in the file's layout: rows padded to a
/// byte, or, for subsampled YCbCr, blocks of luma with one chroma pair each.
fn expected_bytes(l: &Layout, seg: &Segment, samples: usize) -> usize {
    if l.photometric == 6 && !l.planar && l.compression != 7 {
        let (hs, vs) = l.subsampling;
        seg.width.div_ceil(hs) * seg.height.div_ceil(vs) * (hs * vs + 2)
    } else {
        (seg.width * samples * l.bps).div_ceil(8) * seg.height
    }
}

#[cfg(test)]
thread_local! {
    /// The bytes of the largest room a decode on this thread made ahead of
    /// the bytes the tags state, for a test to read.
    static LARGEST_ROOM: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The bytes PackBits runs make: a count byte, then a literal run of one
/// more than it where it is 0 to 127, a byte repeated one more than its
/// negation where it is negative, and nothing where it is -128. Refused
/// where the system refuses memory for the bytes, or the data ends before
/// `expected` of them.
fn packbits(data: &[u8], expected: usize) -> Result<Vec<u8>, ReadError> {
    // The room is the `expected` bytes as far as the rule gives for the
    // data's bytes, since the count expected comes from the tags whatever
    // the runs make. A run makes 64 bytes a byte of data at most, so that
    // room holds whatever the data makes.
    let ahead = crate::spill::room_ahead(expected, data.len());
    #[cfg(test)]
    {
        LARGEST_ROOM.set(LARGEST_ROOM.get().max(ahead));
    }
    let mut out: Vec<u8> = Vec::new();
    crate::spill::grow(&mut out, ahead, true).map_err(|refused| ReadError::Refused { words: format!("room for {ahead} bytes: {refused}"), refused })?;
    let ended = |made: usize| ReadError::Invalid(format!("the data ends after {made} of {expected} bytes"));
    let mut at = 0;
    while out.len() < expected {
        let Some(&n) = data.get(at) else {
            return Err(ended(out.len()));
        };
        at += 1;
        let n = n as i8;
        if n == -128 {
            continue;
        }
        let room = expected - out.len();
        if n < 0 {
            let Some(&b) = data.get(at) else {
                return Err(ended(out.len()));
            };
            at += 1;
            out.extend(std::iter::repeat_n(b, ((1 - i32::from(n)) as usize).min(room)));
        } else {
            let count = (usize::from(n as u8) + 1).min(room);
            let Some(literal) = data.get(at..at + count) else {
                return Err(ended(out.len()));
            };
            out.extend_from_slice(literal);
            at += count;
        }
    }
    Ok(out)
}

/// Undoes horizontal differencing over `bytes`, row by row: each sample has
/// the one `stride` samples before it added, over 8, 16 or 32 bits in the
/// file's byte order.
fn undo_predictor(bytes: &mut [u8], l: &Layout, seg: &Segment, samples: usize) {
    let row_bytes = (seg.width * samples * l.bps).div_ceil(8);
    if row_bytes == 0 {
        return;
    }
    let stride = samples;
    for row in bytes.chunks_exact_mut(row_bytes) {
        match l.bps {
            8 => {
                for i in stride..row.len() {
                    let prev = row[i - stride];
                    row[i] = row[i].wrapping_add(prev);
                }
            }
            16 => {
                let n = row.len() / 2;
                for i in stride..n {
                    let sum = word16(row, i - stride, l.little).wrapping_add(word16(row, i, l.little));
                    row[2 * i..2 * i + 2].copy_from_slice(&if l.little { sum.to_le_bytes() } else { sum.to_be_bytes() });
                }
            }
            _ => {
                let n = row.len() / 4;
                for i in stride..n {
                    let sum = word32(row, i - stride, l.little).wrapping_add(word32(row, i, l.little));
                    row[4 * i..4 * i + 4].copy_from_slice(&if l.little { sum.to_le_bytes() } else { sum.to_be_bytes() });
                }
            }
        }
    }
}

fn word16(row: &[u8], k: usize, little: bool) -> u16 {
    let b = [row[2 * k], row[2 * k + 1]];
    if little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) }
}

fn word32(row: &[u8], k: usize, little: bool) -> u32 {
    let b = [row[4 * k], row[4 * k + 1], row[4 * k + 2], row[4 * k + 3]];
    if little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) }
}

/// Sample `k` of a row of samples `bps` bits deep: whole bytes in the file's
/// byte order, other depths packed from each byte's high bit down.
pub(crate) fn sample_at(row: &[u8], k: usize, bps: usize, little: bool) -> u64 {
    match bps {
        8 => u64::from(row[k]),
        16 => u64::from(word16(row, k, little)),
        24 => {
            let b = &row[3 * k..3 * k + 3];
            if little {
                u64::from(b[0]) | u64::from(b[1]) << 8 | u64::from(b[2]) << 16
            } else {
                u64::from(b[0]) << 16 | u64::from(b[1]) << 8 | u64::from(b[2])
            }
        }
        32 => u64::from(word32(row, k, little)),
        _ => {
            let start = k * bps;
            (0..bps).fold(0u64, |v, i| {
                let p = start + i;
                (v << 1) | u64::from((row[p >> 3] >> (7 - (p & 7))) & 1)
            })
        }
    }
}

/// A sample of `bps` bits scaled to the output depth: to eight bits where
/// the samples are eight or fewer, to sixteen otherwise, over the full range.
fn scale(v: u64, bps: usize, out_bits: usize) -> u16 {
    let top = (1u64 << bps) - 1;
    let scaled = if out_bits == 8 {
        if bps == 8 { v } else { (v * 255 + top / 2) / top }
    } else if bps == 16 {
        v
    } else {
        (v * 65535 + top / 2) / top
    };
    scaled as u16
}

/// What the inflate of a strip's or tile's data stopped on, as a read error,
/// at the byte of the file: its byte in the data counted from `offset`, the
/// data's place in the file. What the system refused, with the inflate's
/// words, where it refused memory, and the words alone where the stream
/// breaks.
fn inflate_refusal(mut error: crate::inflate::InflateError, offset: usize) -> ReadError {
    error.at += offset;
    let words = error.to_string();
    match error.refused {
        Some(refused) => ReadError::Refused { refused, words },
        None => ReadError::Invalid(words),
    }
}

/// The bytes of a strip or tile that is not JPEG coded: the fill order
/// undone, the compression undone, and the differencing undone.
fn plain_segment(data: &[u8], l: &Layout, seg: &Segment) -> Result<crate::spill::Buffer, ReadError> {
    let samples = if l.planar { 1 } else { l.spp };
    let expected = expected_bytes(l, seg, samples);
    let reversed: Vec<u8>;
    let data: &[u8] = if l.reversed {
        reversed = data.iter().map(|b| b.reverse_bits()).collect();
        &reversed
    } else {
        data
    };
    let mut bytes: crate::spill::Buffer = match l.compression {
        1 => {
            if data.len() < expected {
                return Err(ReadError::Invalid(format!("{} bytes where {expected} are due", data.len())));
            }
            data[..expected].to_vec().into()
        }
        2..=4 => {
            let scheme = match l.compression {
                2 => Scheme::Rle,
                3 => Scheme::Group3 { two_d: l.two_d },
                _ => Scheme::Group4,
            };
            crate::ccitt::decode(data, seg.width, seg.height, scheme)?.into()
        }
        5 => {
            // Old-style LZW, which libtiff tells by a first code of zero and
            // an odd second byte, packs its codes from the low bit and widens
            // them one code later.
            if data.len() >= 2 && data[0] == 0 && data[1] & 1 == 1 {
                lzw::decode(data, 8, expected, Order::LowFirst, false)?.bytes
            } else {
                lzw::decode(data, 8, expected, Order::HighFirst, true)?.bytes
            }
        }
        8 | 32946 => {
            let mut bytes = crate::inflate::zlib_stated_bytes(data, expected).map_err(|e| inflate_refusal(e, seg.offset))?;
            if bytes.len() < expected {
                return Err(ReadError::Invalid(format!("a deflate stream of {} bytes where {expected} are due", bytes.len())));
            }
            bytes.truncate(expected);
            bytes.into()
        }
        32773 => packbits(data, expected)?.into(),
        other => return Err(ReadError::Invalid(format!("{} compression, which is not read", unread_compression(other)))),
    };
    if l.predictor == 2 {
        undo_predictor(&mut bytes, l, seg, samples);
    }
    Ok(bytes)
}

/// Lengthens the grid with zeros to hold the image's first `rows` rows, every
/// sample of them, as [`grow_rows`] does.
///
/// # Errors
///
/// [`ReadError::Refused`] where the system refuses the room, with the grid
/// left as it is.
fn lengthen(grid: &mut Vec<u16>, l: &Layout, rows: usize) -> Result<(), ReadError> {
    // The width by the height by the samples was counted with no overflow
    // before the grid was made.
    grow_rows(grid, l.width * l.spp, l.height, rows).map_err(|refused| ReadError::Refused { words: format!("{} by {} pixels of {} samples: {refused}", l.width, l.height, l.spp), refused })
}

/// Lengthens `grid`, rows of `row` values each of which an image holds
/// `height`, with zeros to hold its first `rows`: room is made first where
/// the grid has too little, twice its length at least, as a vector grows
/// where values are pushed onto it, and the whole image at most.
///
/// # Errors
///
/// [`Refused::Memory`] where the system refuses the room, with the grid
/// left as it is.
fn grow_rows(grid: &mut Vec<u16>, row: usize, height: usize, rows: usize) -> Result<(), Refused> {
    let need = rows.min(height) * row;
    if grid.len() < need {
        if grid.capacity() < need {
            let len = grid.len();
            let to = len.saturating_mul(2).min(row * height).max(need);
            crate::spill::grow(grid, to - len, true)?;
        }
        grid.resize(need, 0);
    }
    Ok(())
}

/// Writes a segment's samples into the grid: a palette's indexes as they
/// are, every other sample scaled to the output depth; subsampled YCbCr
/// blocks spread over their pixels, the chroma repeated.
fn place(grid: &mut [u16], l: &Layout, seg: &Segment, bytes: &[u8], out_bits: usize) {
    let samples = if l.planar { 1 } else { l.spp };
    if l.photometric == 6 {
        let (hs, vs) = l.subsampling;
        let cols = seg.width.div_ceil(hs);
        let block = hs * vs + 2;
        for by in 0..seg.height.div_ceil(vs) {
            for bx in 0..cols {
                let base = (by * cols + bx) * block;
                let (cb, cr) = (bytes[base + hs * vs], bytes[base + hs * vs + 1]);
                for j in 0..vs {
                    let y = seg.y + by * vs + j;
                    if y >= l.height {
                        continue;
                    }
                    for i in 0..hs {
                        let x = seg.x + bx * hs + i;
                        if x >= l.width {
                            continue;
                        }
                        let k = (y * l.width + x) * 3;
                        grid[k] = u16::from(bytes[base + j * hs + i]);
                        grid[k + 1] = u16::from(cb);
                        grid[k + 2] = u16::from(cr);
                    }
                }
            }
        }
        return;
    }
    let palette = l.photometric == 3;
    let row_bytes = (seg.width * samples * l.bps).div_ceil(8);
    for r in 0..seg.height {
        let y = seg.y + r;
        if y >= l.height {
            break;
        }
        let row = &bytes[r * row_bytes..(r + 1) * row_bytes];
        for x in 0..seg.width {
            let gx = seg.x + x;
            if gx >= l.width {
                break;
            }
            for s in 0..samples {
                let v = sample_at(row, x * samples + s, l.bps, l.little);
                let c = if l.planar { seg.plane } else { s };
                grid[(y * l.width + gx) * l.spp + c] = if palette { v as u16 } else { scale(v, l.bps, out_bits) };
            }
        }
    }
}

/// Writes a JPEG strip's or tile's pixels into the grid: the stream decoded
/// with the tables the JPEGTables tag gives, its colors as the photometric
/// interpretation says, the grid lengthened to the strip's last row once the
/// stream has made its pixels.
fn jpeg_place(grid: &mut Vec<u16>, l: &Layout, seg: &Segment, data: &[u8], out_bits: usize) -> Result<(), ReadError> {
    let colors = if l.photometric == 6 { crate::jpeg::Colors::YCbCr } else { crate::jpeg::Colors::Stored };
    let tables = if l.jpeg_tables.is_empty() { None } else { Some(l.jpeg_tables.as_slice()) };
    let image = crate::jpeg::decode_as(tables, data, colors)?;
    let samples = if l.planar { 1 } else { l.spp };
    let (visible_w, visible_h) = (seg.width.min(l.width - seg.x), seg.height.min(l.height - seg.y));
    let (iw, ih) = (image.width as usize, image.height as usize);
    if iw < visible_w || ih < visible_h {
        return Err(ReadError::Invalid(format!("a JPEG of {iw} by {ih} pixels where the strip is {visible_w} by {visible_h}")));
    }
    if usize::from(image.channels) != samples {
        return Err(ReadError::Invalid(format!("a JPEG of {} components where the file has {samples} samples a pixel", image.channels)));
    }
    if usize::from(image.bits) != out_bits {
        return Err(ReadError::Invalid(format!("a JPEG of {}-bit samples where the file has {}-bit samples", image.bits, l.bps)));
    }
    lengthen(grid, l, seg.y + visible_h)?;
    let each = out_bits / 8;
    for r in 0..visible_h {
        for x in 0..visible_w {
            for s in 0..samples {
                let k = ((r * iw + x) * samples + s) * each;
                let v = if each == 1 { u16::from(image.pixels[k]) } else { u16::from_be_bytes([image.pixels[k], image.pixels[k + 1]]) };
                let c = if l.planar { seg.plane } else { s };
                grid[((seg.y + r) * l.width + seg.x + x) * l.spp + c] = v;
            }
        }
    }
    Ok(())
}

/// Rewrites the scan header of a DCT JPEG `stream` to a full band with no
/// successive approximation, as libtiff writes the scan header of every
/// old-style JPEG it decodes, whatever the file's says.
fn fix_sos(stream: &mut [u8]) {
    let mut at = 2;
    let mut lossless = false;
    while at + 4 <= stream.len() && stream[at] == 0xFF {
        let marker = stream[at + 1];
        if marker == 0xFF {
            at += 1;
            continue;
        }
        if (0xD0..=0xD9).contains(&marker) || marker == 0x01 {
            return;
        }
        let length = usize::from(u16::from_be_bytes([stream[at + 2], stream[at + 3]]));
        if matches!(marker, 0xC3 | 0xC7 | 0xCB | 0xCF) {
            lossless = true;
        }
        if marker == 0xDA {
            let end = at + 2 + length;
            if !lossless && length >= 6 && end <= stream.len() {
                stream[end - 3..end].copy_from_slice(&[0, 63, 0]);
            }
            return;
        }
        at += 2 + length;
    }
}

/// The complete JPEG stream an old-style JPEG directory holds, where it
/// holds one: the interchange stream where it carries a scan, else the one
/// strip or tile that starts with a start of image marker.
///
/// # Errors
///
/// An interchange stream running past the end of the file.
fn ojpeg_whole(file: &[u8], l: &Layout) -> Result<Option<(usize, usize)>, String> {
    if let Some((o, n)) = l.interchange {
        let stream = file.get(o..o + n).ok_or_else(|| format!("a JPEG stream at byte {o} of {n} bytes runs past the end of the file"))?;
        if sos_end(stream).is_some_and(|end| end + 2 < stream.len()) {
            return Ok(Some((o, n)));
        }
    }
    if let ([offset], [length]) = (l.offsets.as_slice(), l.counts.as_slice())
        && file.get(*offset..*offset + 2) == Some(&[0xFF, 0xD8])
    {
        return Ok(Some((*offset, *length)));
    }
    Ok(None)
}

/// Where the start of scan segment of the JPEG `stream` ends, where it has
/// one.
fn sos_end(stream: &[u8]) -> Option<usize> {
    let mut at = 2;
    while let (Some(&0xFF), Some(&marker)) = (stream.get(at), stream.get(at + 1)) {
        if marker == 0xFF {
            at += 1;
            continue;
        }
        if marker == 0xD9 || (0xD0..=0xD8).contains(&marker) || marker == 0x01 {
            return None;
        }
        let length = usize::from(u16::from_be_bytes([*stream.get(at + 2)?, *stream.get(at + 3)?]));
        at += 2 + length;
        if marker == 0xDA {
            return Some(at);
        }
    }
    None
}

/// The JPEG stream an old-style JPEG strip or tile decodes as, as libtiff
/// builds it: the interchange stream's headers where the file has them, or
/// tables from the JPEGQTables, JPEGDCTables and JPEGACTables tags, a frame
/// of the segment's size and a scan, then the segment's bytes.
fn ojpeg_stream(file: &[u8], l: &Layout, seg: &Segment, data: &[u8]) -> Result<Vec<u8>, String> {
    let samples = if l.planar { 1 } else { l.spp };
    if seg.width > 65535 || seg.height > 65535 {
        return Err(format!("a segment of {} by {} pixels, more than a JPEG frame holds", seg.width, seg.height));
    }
    let mut out = Vec::new();
    let mut has_sos = false;
    match l.interchange {
        Some((o, n)) => {
            let stream = file.get(o..o + n).ok_or_else(|| format!("a JPEG stream at byte {o} of {n} bytes runs past the end of the file"))?;
            match sos_end(stream) {
                Some(end) => {
                    out.extend_from_slice(&stream[..end]);
                    has_sos = true;
                }
                None => out.extend_from_slice(match stream.strip_suffix(&[0xFF, 0xD9]) {
                    Some(s) => s,
                    None => stream,
                }),
            }
        }
        None => {
            out.extend_from_slice(&[0xFF, 0xD8]);
            for (i, &q) in l.q_tables.iter().enumerate() {
                let table = file.get(q..q + 64).ok_or_else(|| format!("quantization table {} at byte {q} runs past the end of the file", i + 1))?;
                out.extend_from_slice(&[0xFF, 0xDB, 0, 67, i as u8]);
                out.extend_from_slice(table);
            }
            for (class, offsets) in [(0u8, &l.dc_tables), (1u8, &l.ac_tables)] {
                for (i, &t) in offsets.iter().enumerate() {
                    let counts = file.get(t..t + 16).ok_or_else(|| format!("Huffman table {} at byte {t} runs past the end of the file", i + 1))?;
                    let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
                    let values = file.get(t + 16..t + 16 + total).ok_or_else(|| format!("Huffman table {} at byte {t} runs past the end of the file", i + 1))?;
                    let length = 3 + 16 + total;
                    out.extend_from_slice(&[0xFF, 0xC4, (length >> 8) as u8, length as u8, (class << 4) | i as u8]);
                    out.extend_from_slice(counts);
                    out.extend_from_slice(values);
                }
            }
            if l.restart > 0 {
                out.extend_from_slice(&[0xFF, 0xDD, 0, 4, (l.restart >> 8) as u8, l.restart as u8]);
            }
            let marker = match l.jpeg_proc {
                1 => 0xC0,
                14 => 0xC3,
                p => return Err(format!("JPEGProc {p}, which is not read")),
            };
            let length = 8 + 3 * samples;
            out.extend_from_slice(&[0xFF, marker, (length >> 8) as u8, length as u8, l.bps as u8, (seg.height >> 8) as u8, seg.height as u8, (seg.width >> 8) as u8, seg.width as u8, samples as u8]);
            for c in 0..samples {
                let hv = if l.photometric == 6 && c == 0 { ((l.subsampling.0 << 4) | l.subsampling.1) as u8 } else { 0x11 };
                out.extend_from_slice(&[c as u8, hv, c.min(l.q_tables.len().saturating_sub(1)) as u8]);
            }
        }
    }
    if !has_sos {
        let length = 6 + 2 * samples;
        out.extend_from_slice(&[0xFF, 0xDA, (length >> 8) as u8, length as u8, samples as u8]);
        for c in 0..samples {
            let (td, ta) = (c.min(l.dc_tables.len().saturating_sub(1)), c.min(l.ac_tables.len().saturating_sub(1)));
            out.extend_from_slice(&[c as u8, ((td << 4) | ta) as u8]);
        }
        if l.jpeg_proc == 14 {
            out.extend_from_slice(&[l.predictors as u8, 0, (l.point & 0xF) as u8]);
        } else {
            out.extend_from_slice(&[0, 63, 0]);
        }
    }
    if has_sos {
        fix_sos(&mut out);
    }
    out.extend_from_slice(data);
    out.extend_from_slice(&[0xFF, 0xD9]);
    Ok(out)
}

/// Writes an old-style JPEG stream's components into the grid as libtiff
/// takes them from libjpeg's raw output: YCbCr as luma and chroma, each
/// pixel given the chroma of its block, for the conversion that follows;
/// anything else as stored.
fn ojpeg_place(grid: &mut Vec<u16>, l: &Layout, seg: &Segment, stream: &[u8], out_bits: usize) -> Result<(), ReadError> {
    let planes = crate::jpeg::decode_planes(None, stream)?;
    ojpeg_planes(grid, l, seg, &planes, out_bits)
}

/// Writes the components `planes` of an old-style JPEG segment into the
/// grid, as [`ojpeg_place`] says, the grid lengthened to the segment's last
/// row once the components are seen to cover it.
fn ojpeg_planes(grid: &mut Vec<u16>, l: &Layout, seg: &Segment, planes: &crate::jpeg::Planes, out_bits: usize) -> Result<(), ReadError> {
    if usize::from(planes.bits) != l.bps {
        return Err(ReadError::Invalid(format!("a JPEG of {}-bit samples where the file has {}-bit samples", planes.bits, l.bps)));
    }
    let samples = if l.planar { 1 } else { l.spp };
    let (visible_w, visible_h) = (seg.width.min(l.width - seg.x), seg.height.min(l.height - seg.y));
    if planes.width < visible_w || planes.height < visible_h {
        return Err(ReadError::Invalid(format!("a JPEG of {} by {} pixels where the strip is {visible_w} by {visible_h}", planes.width, planes.height)));
    }
    if planes.planes.len() != samples {
        return Err(ReadError::Invalid(format!("a JPEG of {} components where the file has {samples} samples a pixel", planes.planes.len())));
    }
    lengthen(grid, l, seg.y + visible_h)?;
    if l.photometric == 6 {
        let [luma, cb, cr] = planes.planes.as_slice() else {
            return Err(ReadError::Invalid(format!("a JPEG of {} components where YCbCr takes three", planes.planes.len())));
        };
        if luma.h != planes.hmax || luma.v != planes.vmax {
            return Err(ReadError::Invalid("luma sampled below the chroma, which is not read".to_string()));
        }
        let (hb, vb, hr, vr) = (planes.hmax / cb.h, planes.vmax / cb.v, planes.hmax / cr.h, planes.vmax / cr.v);
        for r in 0..visible_h {
            for x in 0..visible_w {
                let k = ((seg.y + r) * l.width + seg.x + x) * 3;
                grid[k] = luma.samples[r * luma.stride + x];
                grid[k + 1] = cb.samples[(r / vb) * cb.stride + x / hb];
                grid[k + 2] = cr.samples[(r / vr) * cr.stride + x / hr];
            }
        }
        return Ok(());
    }
    for (c, plane) in planes.planes.iter().enumerate() {
        if plane.h != planes.hmax || plane.v != planes.vmax {
            return Err(ReadError::Invalid(format!("component {} of an old-style JPEG that is not YCbCr is subsampled, which is not read", c + 1)));
        }
        let channel = if l.planar { seg.plane } else { c };
        for r in 0..visible_h {
            for x in 0..visible_w {
                grid[((seg.y + r) * l.width + seg.x + x) * l.spp + channel] = scale(u64::from(plane.samples[r * plane.stride + x]), l.bps, out_bits);
            }
        }
    }
    Ok(())
}

/// libtiff's YCbCr to RGB tables, built from the luma coefficients and the
/// reference black and white in single precision as its
/// `TIFFYCbCrToRGBInit` builds them.
struct YCbCr {
    y: [i32; 256],
    cr_r: [i32; 256],
    cb_b: [i32; 256],
    cr_g: [i32; 256],
    cb_g: [i32; 256],
}

impl YCbCr {
    fn new(luma: [f32; 3], reference: [f32; 6]) -> YCbCr {
        let fix = |x: f32| -> i32 { (f64::from(x * 65536.0) + 0.5) as i32 };
        let clamp = |f: f32, lo: f32, hi: f32| -> f32 {
            if f.is_nan() || f < lo {
                lo
            } else if f > hi {
                hi
            } else {
                f
            }
        };
        let (lr, lg, lb) = (luma[0], luma[1], luma[2]);
        let f1 = 2.0 - 2.0 * lr;
        let d1 = fix(clamp(f1, 0.0, 2.0));
        let f2 = lr * f1 / lg;
        let d2 = -fix(clamp(f2, 0.0, 2.0));
        let f3 = 2.0 - 2.0 * lb;
        let d3 = fix(clamp(f3, 0.0, 2.0));
        let f4 = lb * f3 / lg;
        let d4 = -fix(clamp(f4, 0.0, 2.0));
        let code2v = |c: i32, rb: f32, rw: f32, cr: f32| -> f32 {
            let d = rw - rb;
            ((c - rb as i32) as f32 * cr) / if d == 0.0 { 1.0 } else { d }
        };
        let clampw = |v: f32| -> f32 { v.clamp(-4096.0, 4096.0) };
        let mut t = YCbCr { y: [0; 256], cr_r: [0; 256], cb_b: [0; 256], cr_g: [0; 256], cb_g: [0; 256] };
        for i in 0..256 {
            let x = i as i32 - 128;
            let cr = clampw(code2v(x, reference[4] - 128.0, reference[5] - 128.0, 127.0)) as i32;
            let cb = clampw(code2v(x, reference[2] - 128.0, reference[3] - 128.0, 127.0)) as i32;
            t.cr_r[i] = (d1 * cr + 32768) >> 16;
            t.cb_b[i] = (d3 * cb + 32768) >> 16;
            t.cr_g[i] = d2 * cr;
            t.cb_g[i] = d4 * cb + 32768;
            t.y[i] = clampw(code2v(x + 128, reference[0], reference[1], 255.0)) as i32;
        }
        t
    }

    /// Red, green and blue for one pixel's luma and chroma.
    fn rgb(&self, y: u8, cb: u8, cr: u8) -> [u8; 3] {
        let (y, cb, cr) = (usize::from(y), usize::from(cb), usize::from(cr));
        let clamp = |i: i32| i.clamp(0, 255) as u8;
        [clamp(self.y[y] + self.cr_r[cr]), clamp(self.y[y] + ((self.cb_g[cb] + self.cr_g[cr]) >> 16)), clamp(self.y[y] + self.cb_b[cb])]
    }
}

/// The pixel bytes from the grid: a palette's indexes looked up, YCbCr
/// converted unless libjpeg already did, white-is-zero inverted, and the
/// rest as they are; two bytes a sample, big-endian, at sixteen bits.
fn finish(grid: &[u16], l: &Layout, out_bits: usize, converted: bool) -> Result<Vec<u8>, ReadError> {
    let channels = if l.photometric == 3 { 3 } else { l.spp };
    let each = out_bits / 8;
    let pixels_total = l.width * l.height;
    let mut pixels: Vec<u8> = Vec::new();
    crate::spill::grow(&mut pixels, pixels_total * channels * each, true)
        .map_err(|refused| ReadError::Refused { words: format!("{} by {} pixels of {channels} samples: {refused}", l.width, l.height), refused })?;
    pixels.resize(pixels_total * channels * each, 0);
    let put = |pixels: &mut [u8], k: usize, v: u16| {
        if each == 1 {
            pixels[k] = v as u8;
        } else {
            pixels[2 * k..2 * k + 2].copy_from_slice(&v.to_be_bytes());
        }
    };
    match l.photometric {
        3 => {
            let entries = l.colormap.len() / 3;
            for (p, &sample) in grid.iter().enumerate() {
                let index = usize::from(sample);
                if index >= entries {
                    return Err(ReadError::Invalid(format!("a palette index of {index} past the colormap of {entries} entries")));
                }
                for c in 0..3 {
                    let v = l.colormap[c * entries + index].clamp(0, 65535) as u16;
                    put(&mut pixels, p * 3 + c, if out_bits == 8 { v >> 8 } else { v });
                }
            }
        }
        6 if !converted => {
            let tables = YCbCr::new(l.luma, l.reference);
            for p in 0..pixels_total {
                let rgb = tables.rgb(grid[p * 3] as u8, grid[p * 3 + 1] as u8, grid[p * 3 + 2] as u8);
                for (c, &v) in rgb.iter().enumerate() {
                    put(&mut pixels, p * 3 + c, u16::from(v));
                }
            }
        }
        0 => {
            let top: u16 = if out_bits == 8 { 255 } else { 65535 };
            for (k, &v) in grid.iter().enumerate() {
                put(&mut pixels, k, top - v);
            }
        }
        _ => {
            for (k, &v) in grid.iter().enumerate() {
                put(&mut pixels, k, v);
            }
        }
    }
    Ok(pixels)
}

/// The samples of a TIFF's first directory as the file packs them: the
/// image's size, its samples a pixel and their depth, whether its planes are
/// stored apart and its words are little-endian, its photometric
/// interpretation and its compression, the size of a tile (a strip the
/// image's width by its rows), how many directories the file holds and how
/// far it runs, and each strip or tile with its compression, fill order and
/// differencing undone, its samples at their stored depth, each row padded
/// to a byte.
#[derive(Clone, Debug)]
pub struct Packed {
    pub width: usize,
    pub height: usize,
    pub spp: usize,
    pub bps: usize,
    pub planar: bool,
    pub little: bool,
    pub photometric: u16,
    pub compression: u16,
    pub tile_width: usize,
    pub tile_height: usize,
    /// How many directories the file holds, the SubIFDs counted.
    pub directories: u32,
    /// How far the file runs, as [`Image::read`] gives it.
    pub read: usize,
    /// A palette image's colormap, every red, then every green, then every
    /// blue, sixteen bits each, with where its values are in the file;
    /// `None` for an image of direct colors.
    pub colormap: Option<(Vec<u16>, usize)>,
    pub segments: Vec<PackedSegment>,
}

/// One strip or tile of a [`Packed`] image: where it lands, which plane it
/// holds, the bytes of the file holding it, whether they hold its samples as
/// they are, each byte of a row its own, and its samples.
#[derive(Clone, Debug)]
pub struct PackedSegment {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
    pub plane: usize,
    pub start: usize,
    pub end: usize,
    pub stored: bool,
    pub bytes: crate::spill::Buffer,
}

impl Packed {
    /// The samples a row of one plane holds a pixel: all of them, or one
    /// where the planes are stored apart.
    fn samples(&self) -> usize {
        if self.planar { 1 } else { self.spp }
    }

    /// The bytes a row of one plane takes: its samples' bits padded to a
    /// byte.
    #[must_use]
    pub fn row_bytes(&self) -> usize {
        (self.width * self.samples() * self.bps).div_ceil(8)
    }

    /// The bytes a plane takes: every row of the image, which is the whole
    /// image where its samples are stored together.
    #[must_use]
    pub fn plane_bytes(&self) -> usize {
        self.row_bytes() * self.height
    }

    /// How the rows [`Self::rows`] makes trace back to the file: every
    /// strip or tile, those of each plane after those of the plane before
    /// it, with the bytes of the file holding it, and, where it holds its
    /// samples as they are, the bytes a row of it takes and the bits a pixel
    /// takes.
    #[must_use]
    pub fn trace(&self) -> Trace {
        let bits = self.samples() * self.bps;
        let tiles = self
            .segments
            .iter()
            .map(|s| Tile { x: s.x, y: s.y, start: s.start, end: s.end, exact: s.stored.then(|| ((s.width * bits).div_ceil(8), bits)) })
            .collect();
        Trace { tile_width: self.tile_width, tile_height: self.tile_height, across: self.width.div_ceil(self.tile_width), tiles }
    }

    /// The image's rows top first, each [`Self::row_bytes`] long, a planar
    /// image's planes one after another: the strips' rows as they come, each
    /// tile's rows put at their place in the image's rows, its bits past the
    /// image's right edge dropped, and rows outside every strip and tile zero.
    ///
    /// # Errors
    ///
    /// [`ReadError::Refused`] where the system refuses memory for the rows,
    /// or the rows take more bytes than can be counted.
    pub fn rows(self) -> Result<crate::spill::Buffer, ReadError> {
        let (row_bytes, plane_bytes, bits) = (self.row_bytes(), self.plane_bytes(), self.samples() * self.bps);
        let (width, height, spp) = (self.width, self.height, self.spp);
        let planes = if self.planar { spp } else { 1 };
        let Some(total) = plane_bytes.checked_mul(planes) else {
            return Err(ReadError::Invalid(format!("{width} by {height} pixels of {spp} samples, more bytes than can be counted")));
        };
        let refused = |refused: Refused| ReadError::Refused { words: format!("{width} by {height} pixels of {spp} samples: {refused}"), refused };
        let strips = self.tile_width == width;
        let mut out = crate::spill::Buffer::new();
        if strips {
            out.try_reserve_exact(total).map_err(refused)?;
        } else {
            out = crate::spill::zeroed(total).map_err(refused)?.into();
        }
        for seg in self.segments {
            let base = seg.plane * plane_bytes;
            let rows = seg.height.min(height.saturating_sub(seg.y));
            if strips {
                // A strip's rows follow the rows before it; one whose bytes
                // end early is made up with zeros, as are rows outside every
                // strip.
                let due = rows * row_bytes;
                let held = seg.bytes.len().min(due);
                out.try_extend_from_slice(&seg.bytes[..held]).map_err(refused)?;
                out.try_extend_from_slice(&vec![0u8; due - held]).map_err(refused)?;
                continue;
            }
            let (tile_row, across) = ((seg.width * bits).div_ceil(8), seg.width.min(width.saturating_sub(seg.x)) * bits);
            for r in 0..rows {
                let Some(row) = seg.bytes.get(r * tile_row..(r + 1) * tile_row) else {
                    break;
                };
                copy_bits(row, &mut out[base + (seg.y + r) * row_bytes..base + (seg.y + r + 1) * row_bytes], seg.x * bits, across);
            }
        }
        // Strips that stop short of the image leave its last rows zero.
        if out.len() < total {
            out.try_extend_from_slice(&vec![0u8; total - out.len()]).map_err(refused)?;
        }
        Ok(out)
    }
}

/// Copies the first `bits` bits of `src` into `dst` from its bit `to`, each
/// byte's highest bit first: whole bytes where both start on a byte, and the
/// bits of a last part byte kept apart from the bits after them.
fn copy_bits(src: &[u8], dst: &mut [u8], to: usize, bits: usize) {
    if to.is_multiple_of(8) {
        let (at, whole, rest) = (to / 8, bits / 8, bits % 8);
        dst[at..at + whole].copy_from_slice(&src[..whole]);
        if rest > 0 {
            let mask = 0xFFu8 << (8 - rest);
            dst[at + whole] = (dst[at + whole] & !mask) | (src[whole] & mask);
        }
        return;
    }
    let mut done = 0;
    while done < bits {
        let n = (bits - done).min(56);
        let value = crate::bits::atom_wide(src, done as u64, n as u32, crate::bits::BitOrder::High);
        crate::bits::put_atom(dst, (to + done) as u64, n as u32, crate::bits::BitOrder::High, value);
        done += n;
    }
}

/// The samples of the TIFF `file`'s first directory as it packs them, for a
/// reading of its samples at their stored depth.
///
/// # Errors
///
/// What `walk` refuses, or the fault that stopped it before any directory;
/// what the directory's layout refuses; a JPEG-coded or YCbCr image, whose
/// samples are not packed rows; a directory with no size or no strips; a
/// strip or tile that runs past the file or does not decode.
pub fn packed(file: &[u8]) -> Result<Packed, ReadError> {
    let parsed = walk(file)?;
    let Some((_, first)) = parsed.directories.first() else {
        return Err(ReadError::Invalid(match parsed.faults.first() {
            Some(fault) => fault.clone(),
            None => "no directory".to_string(),
        }));
    };
    let l = layout(first, parsed.little)?;
    if matches!(l.compression, 6 | 7) || l.photometric == 6 {
        return Err(ReadError::Invalid("a JPEG-coded or YCbCr image, whose samples are not packed rows".to_string()));
    }
    if l.width == 0 || l.height == 0 {
        return Err(ReadError::Invalid("no image size".to_string()));
    }
    let segs = segments(&l)?;
    if segs.is_empty() {
        return Err(ReadError::Invalid("no strips or tiles".to_string()));
    }
    let read = reach(&parsed, &Bytes { data: file, little: parsed.little }).min(file.len());
    let stored = l.compression == 1 && l.predictor != 2;
    let mut out = Vec::with_capacity(segs.len());
    for (i, seg) in segs.iter().enumerate() {
        let what = format!("{} {}", if l.tile.is_some() { "tile" } else { "strip" }, i + 1);
        let data = file.get(seg.offset..seg.offset.saturating_add(seg.length)).ok_or_else(|| format!("{what} at byte {} of {} bytes runs past the end of the file", seg.offset, seg.length))?;
        let bytes = plain_segment(data, &l, seg).map_err(|e| e.reworded(|words| format!("{what}: {words}")))?;
        let (start, end) = (seg.offset, seg.offset + seg.length);
        out.push(PackedSegment { x: seg.x, y: seg.y, width: seg.width, height: seg.height, plane: seg.plane, start, end, stored, bytes });
    }
    let (tile_width, tile_height) = match l.tile {
        Some(size) => size,
        None => (l.width, l.rows_per_strip),
    };
    // The layout checked a palette's colormap holds three values an index,
    // each clamped here to the sixteen bits a colormap's value takes.
    let colormap = match (l.photometric, first.get(320)) {
        (3, Some(entry)) => Some((l.colormap.iter().map(|&v| v.clamp(0, 65535) as u16).collect(), entry.at)),
        _ => None,
    };
    Ok(Packed {
        width: l.width,
        height: l.height,
        spp: l.spp,
        bps: l.bps,
        planar: l.planar,
        little: l.little,
        photometric: l.photometric,
        compression: l.compression,
        tile_width,
        tile_height,
        directories: parsed.directories.len() as u32,
        read,
        colormap,
        segments: out,
    })
}

/// The photometric interpretation and the compression of the TIFF `file`'s
/// first directory, as its layout reads them, for a reader to choose between
/// the samples as [`packed`] gives them and the pixels as [`decode`] does.
///
/// # Errors
///
/// What [`walk`] refuses, or the fault that stopped it before any
/// directory; what the directory's layout refuses.
pub fn stored_as(file: &[u8]) -> Result<(u16, u16), ReadError> {
    let parsed = walk(file)?;
    let Some((_, first)) = parsed.directories.first() else {
        return Err(ReadError::Invalid(match parsed.faults.first() {
            Some(fault) => fault.clone(),
            None => "no directory".to_string(),
        }));
    };
    let l = layout(first, parsed.little)?;
    Ok((l.photometric, l.compression))
}

/// One strip or tile of the first plane, for the lens: where it lands, the
/// file bytes holding it, and, where the file stores the samples as they
/// are, the bytes a row takes and the bits a pixel takes, so a pixel's own
/// bytes are found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    pub x: usize,
    pub y: usize,
    pub start: usize,
    pub end: usize,
    pub exact: Option<(usize, usize)>,
}

/// How a pixel's bytes trace back to the file: the strips or tiles of the
/// first directory over a grid `across` tiles wide, each `tile_width` by
/// `tile_height` pixels (a strip the image's width by its rows).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trace {
    pub tile_width: usize,
    pub tile_height: usize,
    pub across: usize,
    pub tiles: Vec<Tile>,
}

/// The pixels of a TIFF's first directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Samples a pixel is given: three for a palette's colors and for YCbCr
    /// as red, green and blue, the samples as stored otherwise, extra
    /// samples counted.
    pub channels: u8,
    /// 8, or 16 where a sample is wider than eight bits, scaled to the full
    /// range and written big-endian.
    pub bits: u8,
    /// The pixels, rows top first, `channels` samples each.
    pub pixels: Vec<u8>,
    /// How far the file runs: the end of the last byte any directory refers
    /// to, or of the file where a reference runs past it.
    pub read: usize,
    /// The color the pixels come out in: `gray`, `rgb`, `cmyk`, or the
    /// photometric interpretation's name where it is left as stored.
    pub color: String,
    pub compression: u16,
    /// How many directories the file holds, the SubIFDs counted.
    pub directories: u32,
    pub trace: Trace,
}

/// The end of the last byte a directory's own bytes and values reach, the
/// Exif, GPS and interoperability directories it points at walked too; a
/// pointer to a directory the file does not hold puts the end past the file.
fn reach_directory(d: &Directory, bytes: &Bytes<'_>, seen: &mut Vec<usize>, end: &mut usize) {
    *end = (*end).max(d.at + 2 + 12 * d.entries.len() + 4);
    for e in &d.entries {
        let total = type_size(e.kind) * e.count;
        if total > 4 {
            *end = (*end).max(e.at.saturating_add(total));
        }
    }
    for tag in [34665u16, 34853, 40965] {
        for &at in d.numbers(tag) {
            if at > 0 && !seen.contains(&(at as usize)) {
                seen.push(at as usize);
                match bytes.directory(at as usize) {
                    Ok(sub) => reach_directory(&sub, bytes, seen, end),
                    Err(_directory_the_file_does_not_hold) => *end = usize::MAX,
                }
            }
        }
    }
}

/// The end of the last byte any directory of `parsed` refers to: its own
/// entries, their values, the metadata directories it points at, the strips
/// or tiles, and the JPEG tables.
fn reach(parsed: &Parsed, bytes: &Bytes<'_>) -> usize {
    let span = |o: i64, n: i64| -> usize { if o < 0 || n < 0 { 0 } else { (o as usize).saturating_add(n as usize) } };
    let mut end = 8usize;
    let mut seen: Vec<usize> = parsed.directories.iter().map(|(_, d)| d.at).collect();
    for (_, d) in &parsed.directories {
        reach_directory(d, bytes, &mut seen, &mut end);
        for (offsets, counts) in [(273u16, 279u16), (324, 325)] {
            for (&o, &n) in d.numbers(offsets).iter().zip(d.numbers(counts)) {
                end = end.max(span(o, n));
            }
        }
        if let (Some(o), Some(n)) = (d.number(513), d.number(514)) {
            end = end.max(span(o, n));
        }
        for &q in d.numbers(519) {
            end = end.max(span(q, 64));
        }
        for tag in [520u16, 521] {
            for &t in d.numbers(tag) {
                if t >= 0
                    && let Some(counts) = bytes.data.get(t as usize..t as usize + 16)
                {
                    let sum: usize = counts.iter().map(|&c| usize::from(c)).sum();
                    end = end.max(t as usize + 16 + sum);
                }
            }
        }
    }
    end
}

/// The pixels of the TIFF `file`'s first directory, with how they trace back
/// to it.
///
/// # Errors
///
/// [`ReadError::Refused`] where the system refuses memory for the samples,
/// the pixels or a strip's or tile's bytes. [`ReadError::Invalid`] for what
/// [`walk`] refuses, or the fault that stopped it before any directory; a
/// directory with no size or no strips; a compression, sample format, depth,
/// color layout or differencing the crate does not read, each by name; a
/// strip or tile that runs past the file, that ends early, or whose codes do
/// not decode; a JPEG strip that does not match the file.
pub fn decode(file: &[u8]) -> Result<Image, ReadError> {
    let parsed = walk(file)?;
    let Some((_, first)) = parsed.directories.first() else {
        return Err(ReadError::Invalid(match parsed.faults.first() {
            Some(fault) => fault.clone(),
            None => "no directory".to_string(),
        }));
    };
    let bytes = Bytes { data: file, little: parsed.little };
    let mut l = layout(first, parsed.little)?;
    let read = reach(&parsed, &bytes).min(file.len());
    let directories = parsed.directories.len() as u32;
    // An old-style JPEG directory whose interchange stream, strip or tile is
    // a complete JPEG is read from that one stream, whatever its strips say.
    // Where the directory gives no size of its own, libtiff cannot read it,
    // and the stream is read as the JPEG it is; otherwise the components
    // come raw and the chroma is converted here, as libtiff does.
    let whole = if l.compression == 6 { ojpeg_whole(file, &l)? } else { None };
    let mut planes = None;
    if let Some((o, n)) = whole {
        let stream = &file[o..o + n];
        let one = |width: usize, height: usize| Trace { tile_width: width, tile_height: height, across: 1, tiles: vec![Tile { x: 0, y: 0, start: o, end: o + n, exact: None }] };
        if l.width == 0 || l.height == 0 {
            let image = crate::jpeg::decode(stream).map_err(|e| format!("the JPEG stream at byte {o}: {e}"))?;
            let trace = one(image.width as usize, image.height as usize);
            return Ok(Image { width: image.width, height: image.height, channels: image.channels, bits: image.bits, pixels: image.pixels, read, color: image.color.to_string(), compression: 6, directories, trace });
        }
        let mut fixed = stream.to_vec();
        fix_sos(&mut fixed);
        let decoded = crate::jpeg::decode_planes(None, &fixed).map_err(|e| format!("the JPEG stream at byte {o}: {e}"))?;
        if l.spp == 0 {
            l.spp = decoded.planes.len();
        }
        if l.photometric_assumed && decoded.planes.len() != 3 {
            l.photometric = if decoded.planes.len() == 4 { 5 } else { 1 };
        }
        planes = Some((decoded, one(l.width, l.height)));
    }
    if l.width == 0 || l.height == 0 {
        return Err(ReadError::Invalid("no image size".to_string()));
    }
    if l.spp == 0 {
        l.spp = 1;
    }
    if l.photometric == 6 && l.spp != 3 {
        return Err(ReadError::Invalid(format!("YCbCr with {} samples a pixel", l.spp)));
    }
    let out_bits = if l.bps <= 8 { 8 } else { 16 };
    let total = l.width.checked_mul(l.height).and_then(|p| p.checked_mul(l.spp)).ok_or_else(|| format!("{} by {} pixels of {} samples, more than can be counted", l.width, l.height, l.spp))?;
    // The grid of samples, two bytes each: room for it ahead as far as the
    // rule gives for the file's bytes, since the tags state the image's size
    // whatever its strips hold. Where that room holds the whole image, as it
    // does for a file whose samples take no more than the rule's multiple
    // of its bytes, the grid is made whole at once, as zeros; past it, each
    // strip or tile lengthens the grid with zeros to the last row it covers
    // once its samples are made.
    let ahead = crate::spill::room_ahead(total.saturating_mul(2), file.len()) / 2;
    #[cfg(test)]
    {
        LARGEST_ROOM.set(LARGEST_ROOM.get().max(ahead * 2));
    }
    let mut grid: Vec<u16> = Vec::new();
    crate::spill::grow(&mut grid, ahead, true).map_err(|refused| ReadError::Refused { words: format!("{} by {} pixels of {} samples: {refused}", l.width, l.height, l.spp), refused })?;
    if ahead == total {
        grid.resize(total, 0);
    }
    let (tile_width, tile_height, across) = match l.tile {
        Some((tw, th)) => (tw, th, l.width.div_ceil(tw)),
        None => (l.width, l.rows_per_strip, 1),
    };
    let mut trace = Trace { tile_width, tile_height, across, tiles: Vec::new() };
    if let Some((decoded, whole_trace)) = planes {
        let seg = Segment { x: 0, y: 0, width: l.width, height: l.height, plane: 0, offset: whole_trace.tiles[0].start, length: whole_trace.tiles[0].end - whole_trace.tiles[0].start };
        ojpeg_planes(&mut grid, &l, &seg, &decoded, out_bits).map_err(|e| e.reworded(|words| format!("the JPEG stream at byte {}: {words}", seg.offset)))?;
        trace = whole_trace;
    } else {
        let segs = segments(&l)?;
        if segs.is_empty() {
            return Err(ReadError::Invalid("no strips or tiles".to_string()));
        }
        for (i, seg) in segs.iter().enumerate() {
            let what = format!("{} {}", if l.tile.is_some() { "tile" } else { "strip" }, i + 1);
            let data = file.get(seg.offset..seg.offset.saturating_add(seg.length)).ok_or_else(|| format!("{what} at byte {} of {} bytes runs past the end of the file", seg.offset, seg.length))?;
            let samples = if l.planar { 1 } else { l.spp };
            let mut exact = None;
            match l.compression {
                7 => jpeg_place(&mut grid, &l, seg, data, out_bits).map_err(|e| e.reworded(|words| format!("{what}: {words}")))?,
                6 => {
                    let stream = ojpeg_stream(file, &l, seg, data).map_err(|e| format!("{what}: {e}"))?;
                    ojpeg_place(&mut grid, &l, seg, &stream, out_bits).map_err(|e| e.reworded(|words| format!("{what}: {words}")))?;
                }
                _ => {
                    let plain = plain_segment(data, &l, seg).map_err(|e| e.reworded(|words| format!("{what}: {words}")))?;
                    lengthen(&mut grid, &l, seg.y + seg.height)?;
                    place(&mut grid, &l, seg, &plain, out_bits);
                    if l.compression == 1 && l.predictor != 2 && l.photometric != 6 {
                        exact = Some(((seg.width * samples * l.bps).div_ceil(8), samples * l.bps));
                    }
                }
            }
            if seg.plane == 0 {
                trace.tiles.push(Tile { x: seg.x, y: seg.y, start: seg.offset, end: seg.offset + seg.length, exact });
            }
        }
    }
    // Rows no strip or tile covered stay zero, as the whole grid was before
    // any was placed.
    lengthen(&mut grid, &l, l.height)?;
    let converted = l.compression == 7 && l.photometric == 6;
    let pixels = finish(&grid, &l, out_bits, converted)?;
    let channels = if l.photometric == 3 { 3 } else { l.spp };
    Ok(Image {
        width: l.width as u32,
        height: l.height as u32,
        channels: channels as u8,
        bits: out_bits as u8,
        pixels,
        read,
        color: output_color(l.photometric),
        compression: l.compression,
        directories,
        trace,
    })
}

/// How far the TIFF `b` runs: the end of the last byte any directory refers
/// to, where every directory is whole and no reference runs past the file.
#[must_use]
pub fn extent(b: &[u8]) -> Option<usize> {
    match walk(b) {
        Ok(parsed) if parsed.faults.is_empty() => {
            let end = reach(&parsed, &Bytes { data: b, little: parsed.little });
            (end <= b.len()).then_some(end)
        }
        _ => None,
    }
}

/// What an entry of a rebuilt directory holds.
enum Payload {
    /// Up to four bytes of values, in the entry itself.
    Inline([u8; 4]),
    /// Values written after the directory, the entry pointing at them.
    Values(Vec<u8>),
    /// Blocks of bytes written after the directory, the entry holding their
    /// offsets as longs.
    Blobs(Vec<Vec<u8>>),
}

/// A TIFF holding the directory `d` alone: the same byte order, the
/// directory at byte 8 with its entries sorted, every value and every strip,
/// tile and JPEG table it refers to copied in and the offsets rewritten, and
/// the tags pointing at other directories dropped.
fn alone(bytes: &Bytes<'_>, d: &Directory) -> Vec<u8> {
    let file = bytes.data;
    let slice = |o: i64, n: i64| -> Vec<u8> {
        if o < 0 || n <= 0 {
            return Vec::new();
        }
        let start = (o as usize).min(file.len());
        let end = start.saturating_add(n as usize).min(file.len());
        file[start..end].to_vec()
    };
    let blobs = |offsets: &[i64], counts: &[i64]| -> Vec<Vec<u8>> { offsets.iter().zip(counts).map(|(&o, &c)| slice(o, c)).collect() };
    let table = |o: i64| -> Vec<u8> {
        if o < 0 {
            return Vec::new();
        }
        match file.get(o as usize..o as usize + 16) {
            Some(counts) => {
                let n: usize = counts.iter().map(|&c| usize::from(c)).sum();
                slice(o, (16 + n) as i64)
            }
            None => Vec::new(),
        }
    };
    let put16 = |v: usize| -> [u8; 2] {
        let v = v as u16;
        if bytes.little { v.to_le_bytes() } else { v.to_be_bytes() }
    };
    let put32 = |v: usize| -> [u8; 4] {
        let v = v as u32;
        if bytes.little { v.to_le_bytes() } else { v.to_be_bytes() }
    };
    let strips = blobs(d.numbers(273), d.numbers(279));
    let tiles = blobs(d.numbers(324), d.numbers(325));
    let lengths = |blobs: &[Vec<u8>]| -> Vec<u8> { blobs.iter().flat_map(|b| put32(b.len())).collect() };
    let mut entries: Vec<(u16, u16, usize, Payload)> = Vec::new();
    for e in &d.entries {
        let item = match e.tag {
            330 | 34665 | 34853 | 40965 => continue,
            273 if !strips.is_empty() => (273, 4, strips.len(), Payload::Blobs(strips.clone())),
            279 if !strips.is_empty() => (279, 4, strips.len(), Payload::Values(lengths(&strips))),
            324 if !tiles.is_empty() => (324, 4, tiles.len(), Payload::Blobs(tiles.clone())),
            325 if !tiles.is_empty() => (325, 4, tiles.len(), Payload::Values(lengths(&tiles))),
            513 | 514 => match (d.number(513), d.number(514)) {
                (Some(o), Some(n)) => {
                    let stream = slice(o, n);
                    if e.tag == 513 { (513, 4, 1, Payload::Blobs(vec![stream])) } else { (514, 4, 1, Payload::Values(put32(stream.len()).to_vec())) }
                }
                _ => continue,
            },
            519 => (519, 4, d.numbers(519).len(), Payload::Blobs(d.numbers(519).iter().map(|&q| slice(q, 64)).collect())),
            520 | 521 => (e.tag, 4, d.numbers(e.tag).len(), Payload::Blobs(d.numbers(e.tag).iter().map(|&t| table(t)).collect())),
            _ => {
                let total = type_size(e.kind) * e.count;
                if total <= 4 {
                    match file.get(e.at..e.at + 4) {
                        Some(v) => (e.tag, e.kind, e.count, Payload::Inline([v[0], v[1], v[2], v[3]])),
                        None => continue,
                    }
                } else {
                    match file.get(e.at..e.at + total) {
                        Some(v) => (e.tag, e.kind, e.count, Payload::Values(v.to_vec())),
                        None => continue,
                    }
                }
            }
        };
        if matches!(&item.3, Payload::Blobs(b) if b.is_empty()) {
            continue;
        }
        entries.push(item);
    }
    entries.sort_by_key(|e| e.0);
    let n = entries.len();
    let base = 8 + 2 + 12 * n + 4;
    let mut ifd: Vec<u8> = Vec::with_capacity(base - 8);
    let mut data: Vec<u8> = Vec::new();
    ifd.extend_from_slice(&put16(n));
    for (tag, kind, count, payload) in entries {
        ifd.extend_from_slice(&put16(usize::from(tag)));
        ifd.extend_from_slice(&put16(usize::from(kind)));
        ifd.extend_from_slice(&put32(count));
        match payload {
            Payload::Inline(v) => ifd.extend_from_slice(&v),
            Payload::Values(v) if v.len() <= 4 => {
                let mut four = [0u8; 4];
                four[..v.len()].copy_from_slice(&v);
                ifd.extend_from_slice(&four);
            }
            Payload::Values(v) => {
                if data.len() % 2 == 1 {
                    data.push(0);
                }
                ifd.extend_from_slice(&put32(base + data.len()));
                data.extend_from_slice(&v);
            }
            Payload::Blobs(blobs) => {
                let mut offsets = Vec::with_capacity(blobs.len());
                for blob in blobs {
                    if data.len() % 2 == 1 {
                        data.push(0);
                    }
                    offsets.push(base + data.len());
                    data.extend_from_slice(&blob);
                }
                if let [offset] = offsets.as_slice() {
                    ifd.extend_from_slice(&put32(*offset));
                } else {
                    if data.len() % 2 == 1 {
                        data.push(0);
                    }
                    ifd.extend_from_slice(&put32(base + data.len()));
                    for offset in offsets {
                        data.extend_from_slice(&put32(offset));
                    }
                }
            }
        }
    }
    ifd.extend_from_slice(&put32(0));
    let mut out = if bytes.little { b"II*\0".to_vec() } else { b"MM\0*".to_vec() };
    out.extend_from_slice(&put32(8));
    out.extend(ifd);
    out.extend(data);
    out
}

/// What a directory's header says of its image, as a member's fields.
fn member_fields(path: &str, d: &Directory) -> Vec<Field> {
    let mut out = vec![Field::text("directory", path)];
    let int = |tag: u16| d.number(tag).filter(|&v| v >= 0).map(|v| v as u64);
    if let Some(width) = int(256) {
        out.push(Field::int("width", width));
    }
    if let Some(height) = int(257) {
        out.push(Field::int("height", height));
    }
    out.push(Field::int("channels", d.size(277, 1) as u64));
    if let Some(bits) = int(258) {
        out.push(Field::int("bits_per_channel", bits));
    }
    out.push(Field::text("compression", match d.number(259) {
        Some(c) if (0..=65535).contains(&c) => compression_name(c as u16),
        Some(c) => c.to_string(),
        None => compression_name(1),
    }));
    if let Some(p) = d.number(262) {
        out.push(Field::text("color", if (0..=65535).contains(&p) { color_name(p as u16) } else { p.to_string() }));
    }
    out.push(Field::text("subfile", subfile_name(d)));
    out
}

/// The directories of the TIFF `b` as members: each a TIFF of its own, named
/// by its number in the main chain from 1, or `K/M` for the `M`th SubIFD of
/// directory `K`, with what its header says as fields. A fault that stopped
/// the walk is reported beside the directories before it.
///
/// # Errors
///
/// What [`walk`] refuses.
pub fn directories(b: &[u8]) -> Result<Opened, String> {
    let parsed = walk(b)?;
    let bytes = Bytes { data: b, little: parsed.little };
    let mut opened = Opened { kind: "tiff", ..Opened::default() };
    opened.errors.extend(parsed.faults.iter().cloned());
    for (path, d) in &parsed.directories {
        opened.members.push(Member { path: path.clone(), bytes: alone(&bytes, d).into(), fields: member_fields(path, d) });
    }
    Ok(opened)
}

#[cfg(test)]
pub(crate) mod build {
    //! A TIFF writer for tests: data blocks first, then directories of raw
    //! entries, the first ones chained and the rest reached through tags.

    pub(crate) fn short(little: bool, v: u16) -> Vec<u8> {
        if little { v.to_le_bytes().to_vec() } else { v.to_be_bytes().to_vec() }
    }

    pub(crate) fn long(little: bool, v: u32) -> Vec<u8> {
        if little { v.to_le_bytes().to_vec() } else { v.to_be_bytes().to_vec() }
    }

    pub(crate) fn shorts(little: bool, v: &[u16]) -> Vec<u8> {
        v.iter().flat_map(|&x| short(little, x)).collect()
    }

    pub(crate) fn longs(little: bool, v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|&x| long(little, x)).collect()
    }

    /// Where each of `blobs` lands in a file [`file`] makes: after the
    /// header, each starting on an even byte.
    pub(crate) fn blob_offsets(blobs: &[Vec<u8>]) -> Vec<u32> {
        let mut at = 8usize;
        let mut out = Vec::with_capacity(blobs.len());
        for b in blobs {
            if at % 2 == 1 {
                at += 1;
            }
            out.push(at as u32);
            at += b.len();
        }
        out
    }

    /// A TIFF of `blobs` then `dirs`, each directory's entries given as the
    /// tag, the type and the raw values in the byte order (the count from
    /// the type's size); the first `chain` directories linked in order, the
    /// rest unlinked. The file and where each directory starts.
    pub(crate) fn file(little: bool, blobs: &[Vec<u8>], dirs: &[Vec<(u16, u16, Vec<u8>)>], chain: usize) -> (Vec<u8>, Vec<u32>) {
        let mut out = if little { b"II*\0".to_vec() } else { b"MM\0*".to_vec() };
        out.extend(long(little, 0));
        for b in blobs {
            if out.len() % 2 == 1 {
                out.push(0);
            }
            out.extend_from_slice(b);
        }
        let mut starts = Vec::with_capacity(dirs.len());
        let mut link = Some(4usize);
        for (k, entries) in dirs.iter().enumerate() {
            if out.len() % 2 == 1 {
                out.push(0);
            }
            let at = out.len();
            starts.push(at as u32);
            if let Some(l) = link {
                out[l..l + 4].copy_from_slice(&long(little, at as u32));
            }
            let n = entries.len();
            let values_at = at + 2 + 12 * n + 4;
            let mut ifd = short(little, n as u16);
            let mut values: Vec<u8> = Vec::new();
            for (tag, kind, raw) in entries {
                let size = super::type_size(*kind).max(1);
                ifd.extend(short(little, *tag));
                ifd.extend(short(little, *kind));
                ifd.extend(long(little, (raw.len() / size) as u32));
                if raw.len() <= 4 {
                    let mut four = raw.clone();
                    four.resize(4, 0);
                    ifd.extend(four);
                } else {
                    if values.len() % 2 == 1 {
                        values.push(0);
                    }
                    ifd.extend(long(little, (values_at + values.len()) as u32));
                    values.extend_from_slice(raw);
                }
            }
            link = (k + 1 < chain).then_some(at + 2 + 12 * n);
            ifd.extend(long(little, 0));
            out.extend(ifd);
            out.extend(values);
        }
        (out, starts)
    }
}

#[cfg(test)]
mod tests {
    use super::build::{blob_offsets, file, long, longs, short, shorts};
    use super::*;

    /// The grid's room made ahead of a file that states 20,000 by 20,000
    /// pixels in a few bytes, and what the file is refused with: the room is
    /// 256 times the file's bytes at most.
    fn refused_with_room(tiff: &[u8]) -> String {
        LARGEST_ROOM.set(0);
        let refused = match decode(tiff) {
            Ok(image) => panic!("{} pixel bytes made from a file of {} bytes", image.pixels.len(), tiff.len()),
            Err(ReadError::Invalid(refused)) => refused,
            Err(refused) => panic!("refused for memory where the strip's words were due: {refused}"),
        };
        let most = crate::spill::ROOM_MULTIPLE * tiff.len();
        assert!(LARGEST_ROOM.get() <= most, "{} bytes of room made ahead of a file of {} bytes, where {most} is the most: {refused}", LARGEST_ROOM.get(), tiff.len());
        refused
    }

    #[test]
    fn a_strip_stating_more_than_the_file_holds_is_refused_with_little_room_made() {
        // One stored strip of four bytes under a gray image of 20,000 by
        // 20,000 pixels.
        let tiff = one(true, &[0; 4], image_entries(true, (20_000, 20_000), &[8], 1, 1, 1, (8, 4)), vec![]);
        assert_eq!(refused_with_room(&tiff), "strip 1: 4 bytes where 400000000 are due");
    }

    #[test]
    fn a_tile_stating_more_than_the_file_holds_is_refused_with_little_room_made() {
        // One stored tile of four bytes, 20,000 pixels on a side, under a
        // gray image of the same size.
        let entries: Entries = vec![
            (256, 3, short(true, 20_000)),
            (257, 3, short(true, 20_000)),
            (258, 3, shorts(true, &[8])),
            (259, 3, short(true, 1)),
            (262, 3, short(true, 1)),
            (277, 3, short(true, 1)),
            (322, 3, short(true, 20_000)),
            (323, 3, short(true, 20_000)),
            (324, 4, long(true, 8)),
            (325, 4, long(true, 4)),
        ];
        let tiff = one(true, &[0; 4], entries, vec![]);
        assert_eq!(refused_with_room(&tiff), "tile 1: 4 bytes where 400000000 are due");
    }

    #[test]
    fn planes_stating_more_than_the_file_holds_are_refused_with_little_room_made() {
        // Three stored strips of four bytes, one a plane, under a red, green
        // and blue image of 20,000 by 20,000 pixels stored plane by plane.
        let blobs = vec![vec![0u8; 4]; 3];
        let at = blob_offsets(&blobs);
        let entries: Entries = vec![
            (256, 3, short(true, 20_000)),
            (257, 3, short(true, 20_000)),
            (258, 3, shorts(true, &[8, 8, 8])),
            (259, 3, short(true, 1)),
            (262, 3, short(true, 2)),
            (273, 4, longs(true, &at)),
            (277, 3, short(true, 3)),
            (278, 3, short(true, 20_000)),
            (279, 4, longs(true, &[4, 4, 4])),
            (284, 3, short(true, 2)),
        ];
        let tiff = file(true, &blobs, &[entries], 1).0;
        assert_eq!(refused_with_room(&tiff), "strip 1: 4 bytes where 400000000 are due");
    }

    #[test]
    fn the_grid_is_lengthened_to_the_rows_placed_and_to_the_whole_image_at_most() {
        // Ten rows of eight samples in room for eight samples: the first 3
        // rows, then 7, then 30 asked for in turn.
        let mut grid: Vec<u16> = Vec::new();
        grid.try_reserve_exact(8).expect("room for eight samples");
        grow_rows(&mut grid, 8, 10, 3).expect("room for three rows");
        assert_eq!((grid.len(), grid.capacity()), (24, 24));
        grid[23] = 5;
        grow_rows(&mut grid, 8, 10, 7).expect("room for seven rows");
        assert_eq!((grid.len(), grid.capacity()), (56, 56));
        grow_rows(&mut grid, 8, 10, 30).expect("room for the whole image");
        assert_eq!((grid.len(), grid.capacity()), (80, 80));
        assert_eq!(grid.iter().filter(|&&v| v != 0).count(), 1, "the samples placed stay and the rest are zero");
        assert_eq!(grid[23], 5);
    }

    #[test]
    fn packbits_stating_more_than_its_runs_make_is_given_room_by_its_bytes() {
        // A run of 128 zeros in two bytes under a stated count of 2^30
        // bytes: the room made ahead is 256 times the two bytes at most,
        // and the strip is refused where its data ends.
        LARGEST_ROOM.set(0);
        let refused = packbits(&[0x81, 0x00], 1 << 30).expect_err("two bytes make 128");
        assert_eq!(refused, ReadError::Invalid("the data ends after 128 of 1073741824 bytes".to_string()));
        let most = crate::spill::ROOM_MULTIPLE * 2;
        assert!(LARGEST_ROOM.get() <= most, "{} bytes of room made ahead of two bytes of runs, where {most} is the most", LARGEST_ROOM.get());
    }

    #[test]
    fn a_deflate_strip_that_does_not_inflate_is_refused_at_its_byte_of_the_file() {
        // A gray strip at byte 8 of the file, its zlib header's check broken
        // in its second byte, which is the file's byte 9.
        let little = true;
        let mut deflated = zlib_stored(&GRAY);
        deflated[1] = 0x02;
        let f = one(little, &deflated, image_entries(little, (5, 3), &[8], 8, 1, 1, (8, deflated.len() as u32)), vec![]);
        assert_eq!(f[9], 0x02);
        match decode(&f) {
            Ok(image) => panic!("{} pixel bytes from a broken stream", image.pixels.len()),
            Err(why) => assert_eq!(why, ReadError::Invalid("strip 1: a zlib header whose check fails at byte 9".to_string())),
        }
    }

    #[test]
    fn a_strip_the_system_refuses_memory_for_is_refused_for_memory() {
        // 4,096 by 4,096 gray samples in one LZW strip of zeros, a few
        // kilobytes of codes: the strip's room ahead is address space
        // reserved for its bytes, and where the system backs no more than a
        // megabyte of it the decode is refused for memory, the strip named.
        let little = true;
        let made = vec![0u8; 4096 * 4096];
        let coded = lzw::build::encode(&made, 8, Order::HighFirst, true);
        let f = one(little, &coded, image_entries(little, (4096, 4096), &[8], 5, 1, 1, (8, coded.len() as u32)), vec![]);
        let ceiling = crate::spill::Ceiling::at(1 << 20);
        let refused = decode(&f);
        drop(ceiling);
        match refused {
            Ok(image) => panic!("{} pixel bytes made past what the system backs", image.pixels.len()),
            Err(why) => {
                assert_eq!(why.kind(), crate::spill::ReadErrorKind::Memory, "{why}");
                let words = why.to_string();
                assert!(words.starts_with("strip 1: the system refused ") && words.ends_with(" bytes of memory"), "{words}");
            }
        }
    }

    /// A directory's raw entries: the tag, the type and the values.
    type Entries = Vec<(u16, u16, Vec<u8>)>;

    /// The entries of a one-strip image of `size` pixels, its strip at
    /// `strip.0` of `strip.1` bytes.
    fn image_entries(little: bool, size: (u16, u16), bits: &[u16], compression: u16, photometric: u16, spp: u16, strip: (u32, u32)) -> Entries {
        vec![
            (256, 3, short(little, size.0)),
            (257, 3, short(little, size.1)),
            (258, 3, shorts(little, bits)),
            (259, 3, short(little, compression)),
            (262, 3, short(little, photometric)),
            (273, 4, long(little, strip.0)),
            (277, 3, short(little, spp)),
            (278, 3, short(little, size.1)),
            (279, 4, long(little, strip.1)),
        ]
    }

    /// A one-strip, one-directory TIFF of `data` with `extra` entries.
    fn one(little: bool, data: &[u8], mut entries: Entries, extra: Entries) -> Vec<u8> {
        entries.extend(extra);
        entries.sort_by_key(|e| e.0);
        file(little, &[data.to_vec()], &[entries], 1).0
    }

    /// A zlib stream holding `data` in one stored block.
    fn zlib_stored(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0x78, 0x01, 0x01];
        out.extend((data.len() as u16).to_le_bytes());
        out.extend((!(data.len() as u16)).to_le_bytes());
        out.extend_from_slice(data);
        let (mut a, mut b) = (1u32, 0u32);
        for &d in data {
            a = (a + u32::from(d)) % 65521;
            b = (b + a) % 65521;
        }
        out.extend(((b << 16) | a).to_be_bytes());
        out
    }

    const GRAY: [u8; 15] = [0, 50, 100, 150, 200, 10, 60, 110, 160, 210, 20, 70, 120, 170, 220];

    #[test]
    fn a_gray_image_reads_back_through_every_codec_in_both_byte_orders() {
        for little in [true, false] {
            let mut packed = vec![14u8];
            packed.extend_from_slice(&GRAY);
            let coded = lzw::build::encode(&GRAY, 8, Order::HighFirst, true);
            let mut diffed = GRAY.to_vec();
            for row in diffed.as_chunks_mut::<5>().0 {
                for i in (1..5).rev() {
                    row[i] = row[i].wrapping_sub(row[i - 1]);
                }
            }
            let coded_diffed = lzw::build::encode(&diffed, 8, Order::HighFirst, true);
            // Old-style LZW: codes from the low bit, widened one code later,
            // told by its first two bytes.
            let old_style = lzw::build::encode(&GRAY, 8, Order::LowFirst, false);
            assert!(old_style[0] == 0 && old_style[1] & 1 == 1, "{old_style:02x?}");
            let deflated = zlib_stored(&GRAY);
            let reversed: Vec<u8> = GRAY.iter().map(|b| b.reverse_bits()).collect();
            let cases: [(u16, &[u8], Entries); 7] = [
                (1, &GRAY, vec![]),
                (32773, &packed, vec![]),
                (5, &coded, vec![]),
                (5, &coded_diffed, vec![(317, 3, short(little, 2))]),
                (5, &old_style, vec![]),
                (8, &deflated, vec![]),
                (1, &reversed, vec![(266, 3, short(little, 2))]),
            ];
            for (compression, data, extra) in cases {
                let f = one(little, data, image_entries(little, (5, 3), &[8], compression, 1, 1, (8, data.len() as u32)), extra);
                let image = decode(&f).unwrap_or_else(|e| panic!("compression {compression}, little {little}: {e}"));
                assert_eq!((image.width, image.height, image.channels, image.bits, image.color.as_str()), (5, 3, 1, 8, "gray"), "compression {compression}");
                assert_eq!(image.pixels, GRAY, "compression {compression}, little {little}");
                assert_eq!((image.compression, image.directories, image.read), (compression, 1, f.len()));
                assert_eq!(extent(&f), Some(f.len()));
                assert_eq!(image.trace.tiles.len(), 1);
                let tile = &image.trace.tiles[0];
                assert_eq!((tile.x, tile.y, tile.start, tile.end), (0, 0, 8, 8 + data.len()));
                assert_eq!(tile.exact, if compression == 1 { Some((5, 8)) } else { None }, "compression {compression}");
            }
        }
    }

    #[test]
    fn depths_scale_and_colors_come_out_as_the_photometric_interpretation_says() {
        let little = true;
        // One bit a pixel, white is zero: ten pixels wide over two rows.
        let bilevel = [0b1100_0000u8, 0b0000_0000, 0b0000_0000, 0b1100_0000];
        let image = decode(&one(little, &bilevel, image_entries(little, (10, 2), &[1], 1, 0, 1, (8, 4)), vec![])).expect("reads");
        let mut want = vec![255u8; 20];
        for k in [0, 1, 18, 19] {
            want[k] = 0;
        }
        assert_eq!(image.pixels, want);
        // Four bits a pixel scale by 17.
        let image = decode(&one(little, &[0x0F, 0x80], image_entries(little, (3, 1), &[4], 1, 1, 1, (8, 2)), vec![])).expect("reads");
        assert_eq!(image.pixels, [0, 255, 136]);
        // Twelve bits a pixel, packed from the high bit, scale to sixteen.
        let image = decode(&one(little, &[0x12, 0x34, 0x56], image_entries(little, (2, 1), &[12], 1, 1, 1, (8, 3)), vec![])).expect("reads");
        let scaled = |v: u64| ((v * 65535 + 2047) / 4095) as u16;
        assert_eq!((image.bits, image.pixels.as_slice()), (16, &[scaled(0x123).to_be_bytes(), scaled(0x456).to_be_bytes()].concat()[..]));
        // Sixteen bits little-endian in the file, big-endian out.
        let image = decode(&one(little, &[0x34, 0x12, 0xFF, 0xFF], image_entries(little, (2, 1), &[16], 1, 1, 1, (8, 4)), vec![])).expect("reads");
        assert_eq!(image.pixels, [0x12, 0x34, 0xFF, 0xFF]);
        // Twenty-four bits a pixel scale to sixteen.
        let image = decode(&one(little, &[0xFF, 0xFF, 0xFF, 0, 0, 0x80], image_entries(little, (2, 1), &[24], 1, 1, 1, (8, 6)), vec![])).expect("reads");
        assert_eq!(image.pixels, [0xFF, 0xFF, 0x80, 0x00]);
        // A two-bit palette: the indexes to the colormap's high bytes.
        let mut colormap: Vec<u16> = Vec::new();
        for c in 0..3u16 {
            for i in 0..4u16 {
                colormap.push((c * 4 + i) * 0x1100);
            }
        }
        let image = decode(&one(little, &[0b0001_1011], image_entries(little, (4, 1), &[2], 1, 3, 1, (8, 1)), vec![(320, 3, shorts(little, &colormap))])).expect("reads");
        assert_eq!((image.channels, image.color.as_str()), (3, "rgb"));
        assert_eq!(image.pixels, [0x00, 0x44, 0x88, 0x11, 0x55, 0x99, 0x22, 0x66, 0xAA, 0x33, 0x77, 0xBB]);
        // YCbCr in 2 by 2 blocks: one block of four pixels with centered
        // chroma comes out as its luma.
        let image = decode(&one(little, &[10, 20, 30, 40, 128, 128], image_entries(little, (2, 2), &[8, 8, 8], 1, 6, 3, (8, 6)), vec![(530, 3, shorts(little, &[2, 2]))])).expect("reads");
        assert_eq!((image.channels, image.color.as_str()), (3, "rgb"));
        assert_eq!(image.pixels, [10, 10, 10, 20, 20, 20, 30, 30, 30, 40, 40, 40]);
        // Red, green and blue in separate planes, one strip each.
        let planes = [1u8, 2, 3, 4, 5, 6];
        let offsets = blob_offsets(&[planes.to_vec()]);
        let mut entries = image_entries(little, (2, 1), &[8, 8, 8], 1, 2, 3, (0, 0));
        entries.retain(|e| e.0 != 273 && e.0 != 279);
        entries.push((273, 4, longs(little, &[offsets[0], offsets[0] + 2, offsets[0] + 4])));
        entries.push((279, 4, longs(little, &[2, 2, 2])));
        entries.push((284, 3, short(little, 2)));
        entries.sort_by_key(|e| e.0);
        let image = decode(&file(little, &[planes.to_vec()], &[entries], 1).0).expect("reads");
        assert_eq!(image.pixels, [1, 3, 5, 2, 4, 6]);
        assert_eq!(image.trace.tiles.len(), 1, "the first plane's strip alone traces");
    }

    #[test]
    fn directories_are_members_each_a_tiff_alone() {
        let little = false;
        let (a, b, c) = ([1u8, 2, 3, 4], [9u8, 8, 7, 6, 5, 4], [0xAAu8]);
        let blobs = [a.to_vec(), b.to_vec(), c.to_vec()];
        let offsets = blob_offsets(&blobs);
        let dir_a = |sub: u32| {
            let mut e = image_entries(little, (2, 2), &[8], 1, 1, 1, (offsets[0], 4));
            e.push((330, 4, long(little, sub)));
            e.push((254, 4, long(little, 0)));
            e.sort_by_key(|x| x.0);
            e
        };
        let mut dir_b = image_entries(little, (3, 2), &[8], 1, 1, 1, (offsets[1], 6));
        dir_b.push((254, 4, long(little, 2)));
        dir_b.sort_by_key(|x| x.0);
        let mut dir_c = image_entries(little, (2, 1), &[1], 1, 1, 1, (offsets[2], 1));
        dir_c.push((254, 4, long(little, 1)));
        dir_c.sort_by_key(|x| x.0);
        let (_, starts) = file(little, &blobs, &[dir_a(0), dir_b.clone(), dir_c.clone()], 2);
        let (f, _) = file(little, &blobs, &[dir_a(starts[2]), dir_b, dir_c], 2);
        let parsed = walk(&f).expect("walks");
        assert_eq!(parsed.directories.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["1", "1/1", "2"]);
        assert!(parsed.faults.is_empty(), "{:?}", parsed.faults);
        let image = decode(&f).expect("reads");
        assert_eq!((image.pixels.as_slice(), image.directories), (&a[..], 3));
        let opened = directories(&f).expect("opens");
        assert_eq!(opened.kind, "tiff");
        assert!(opened.errors.is_empty());
        assert_eq!(opened.members.iter().map(|m| m.path.as_str()).collect::<Vec<_>>(), ["1", "1/1", "2"]);
        let shown: Vec<String> = opened.members[1].fields.iter().map(Field::shown).collect();
        assert_eq!(shown, ["directory=1/1", "width=2", "height=1", "channels=1", "bits_per_channel=1", "compression=none", "color=gray", "subfile=reduced"]);
        assert_eq!(opened.members[2].fields.last().map(Field::shown), Some("subfile=page".to_string()));
        // Each member is a TIFF of one directory holding the same pixels.
        for (member, want) in opened.members.iter().zip([a.to_vec(), vec![255, 0], b.to_vec()]) {
            let alone = decode(&member.bytes).unwrap_or_else(|e| panic!("{}: {e}", member.path));
            assert_eq!((alone.directories, alone.pixels), (1, want), "{}", member.path);
            assert!(member.bytes.len() < f.len());
        }
        // The archive walk opens a file of several directories, not one of a
        // single directory; detection counts them.
        assert_eq!(crate::archive::open(&f).expect("a container").expect("opens").members.len(), 3);
        assert!(crate::archive::open(&opened.members[0].bytes).is_none());
        let fields: Vec<String> = crate::detect::detect(&f).types[0].fields.iter().map(Field::shown).collect();
        assert!(fields.contains(&"directories=3".to_string()), "{fields:?}");
    }

    #[test]
    fn a_broken_file_is_refused_by_name() {
        // The words of a refusal for what the bytes are, which no memory
        // refused is taken for.
        let words = |error: ReadError| match error {
            ReadError::Invalid(words) => words,
            refused => panic!("refused for memory where the bytes' words were due: {refused}"),
        };
        assert_eq!(words(decode(b"GIF89a").expect_err("no tiff")), "no TIFF header");
        assert_eq!(words(decode(b"II+\0\x08\0\0\0").expect_err("big")), "a BigTIFF, which is not read");
        assert_eq!(words(decode(b"II*\0\x04\0\0\0").expect_err("inside")), "a first directory at byte 4, inside the header");
        assert_eq!(words(decode(b"II*\0\x08\0\0\0").expect_err("cut")), "directory 1: the file ends at byte 8 inside the directory count at byte 8");
        assert_eq!(extent(b"II*\0\x08\0\0\0"), None);
        let little = true;
        let refused = |data: &[u8], compression: u16, extra: Vec<(u16, u16, Vec<u8>)>| -> String {
            words(decode(&one(little, data, image_entries(little, (2, 1), &[8], compression, 1, 1, (8, data.len() as u32)), extra)).expect_err("refused"))
        };
        assert_eq!(refused(&[1, 2], 32809, vec![]), "ThunderScan compression, which is not read");
        assert_eq!(refused(&[1, 2], 34676, vec![]), "SGILog compression, which is not read");
        assert_eq!(refused(&[1, 2], 1, vec![(339, 3, short(little, 3))]), "floating point samples, which are not read");
        assert_eq!(refused(&[1, 2], 1, vec![(317, 3, short(little, 3))]), "floating point differencing, which is not read");
        assert_eq!(refused(&[1], 1, vec![]), "strip 1: 1 bytes where 2 are due");
        let past = one(little, &[1, 2], image_entries(little, (2, 1), &[8], 1, 1, 1, (1000, 2)), vec![]);
        assert_eq!(words(decode(&past).expect_err("past")), "strip 1 at byte 1000 of 2 bytes runs past the end of the file");
        assert_eq!(extent(&past), None);
    }

    fn corpus_dir() -> std::path::PathBuf {
        match std::env::var_os("TREX_CORPUS") {
            Some(dir) => std::path::PathBuf::from(dir),
            None => std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"),
        }
    }

    /// The directory of the corpus source `source`, as tools/corpus.tsv names
    /// it in its `#dir` lines.
    fn corpus_source_dir(source: &str) -> std::path::PathBuf {
        let dir = include_str!("../tools/corpus.tsv")
            .lines()
            .filter_map(|line| line.strip_prefix("#dir\t"))
            .find_map(|rest| rest.split_once('\t').filter(|(name, _)| *name == source).map(|(_, dir)| dir))
            .expect("the manifest names the source's directory");
        corpus_dir().join(dir)
    }

    /// The bytes a hex string spells.
    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).expect("hex")).collect()
    }

    /// The number a `key=value` field of a page line gives.
    fn field(fields: &[&str], key: &str, name: &str) -> usize {
        let value = fields.iter().find_map(|f| f.strip_prefix(key).and_then(|v| v.strip_prefix('='))).unwrap_or_else(|| panic!("{name}: no {key}"));
        value.parse().unwrap_or_else(|e| panic!("{name}: {key}={value}: {e}"))
    }

    /// What the oracle gives for one directory: its pixels, or why it does
    /// not read it.
    enum Page {
        Pixels { width: usize, height: usize, channels: usize, bits: usize, rows: Vec<Vec<u8>> },
        Refused(String),
    }

    #[test]
    fn every_corpus_tiff_decodes_as_the_oracle_decodes_it() {
        let oracle = corpus_dir().join("oracle");
        let mut dumps: Vec<(String, std::path::PathBuf, Vec<u8>)> = Vec::new();
        for source in ["file-type", "small", "libtiff", "tiff-written"] {
            let dir = oracle.join(source);
            let entries = std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", dir.display()));
            for entry in entries {
                let dump = entry.unwrap_or_else(|e| panic!("{}: {e}", dir.display())).path();
                let Some(name) = dump.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".dump")) else {
                    continue;
                };
                let text = std::fs::read_to_string(&dump).unwrap_or_else(|e| panic!("{}: {e}", dump.display()));
                if !(text.starts_with("file\tdirectories=") || text.starts_with("error\t")) {
                    continue;
                }
                let path = if source == "tiff-written" { dir.join(name) } else { corpus_source_dir(source).join(name.replace("__", "/")) };
                let file = match std::fs::read(&path) {
                    Ok(file) => file,
                    // A dump whose file this source does not hold is another
                    // oracle's.
                    Err(why) if why.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(why) => panic!("{}: {why}", path.display()),
                };
                if !is_tiff(&file) {
                    continue;
                }
                dumps.push((format!("{source}/{name}"), dump, file));
            }
        }
        dumps.sort_by(|a, b| a.0.cmp(&b.0));
        assert!(dumps.len() >= 95, "{} dumps", dumps.len());
        let (mut read, mut refused, mut unverified) = (0, 0, 0);
        let mut failures: Vec<String> = Vec::new();
        for (name, dump, file) in &dumps {
            let text = std::fs::read_to_string(dump).unwrap_or_else(|e| panic!("{}: {e}", dump.display()));
            let mut lines = text.lines();
            let first = match lines.next() {
                Some(line) => line,
                None => panic!("{name}: an empty dump"),
            };
            if let Some(why) = first.strip_prefix("error\t") {
                assert!(decode(file).is_err(), "{name}: the oracle cannot walk it ({why}) but the crate reads it");
                refused += 1;
                continue;
            }
            let count: usize = first
                .strip_prefix("file\tdirectories=")
                .map(|n| n.parse().unwrap_or_else(|e| panic!("{name}: {first:?}: {e}")))
                .unwrap_or_else(|| panic!("{name}: {first:?} names no directory count"));
            let parsed = walk(file).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(parsed.directories.len(), count, "{name}: directories");
            if count == 0 {
                assert!(decode(file).is_err(), "{name}: no directory, yet the crate reads it");
                refused += 1;
                continue;
            }
            let mut pages: Vec<(String, Page)> = Vec::new();
            for line in lines {
                if let Some(rest) = line.strip_prefix("page\t") {
                    let mut parts = rest.split('\t');
                    let number = match parts.next() {
                        Some(n) => n.to_string(),
                        None => panic!("{name}: a page line with no number"),
                    };
                    let fields: Vec<&str> = parts.collect();
                    let page = match fields.first().and_then(|f| f.strip_prefix("error=")) {
                        Some(why) => Page::Refused(why.to_string()),
                        None => Page::Pixels {
                            width: field(&fields, "width", name),
                            height: field(&fields, "height", name),
                            channels: field(&fields, "channels", name),
                            bits: field(&fields, "bits", name),
                            rows: Vec::new(),
                        },
                    };
                    pages.push((number, page));
                } else if let Some(hex) = line.strip_prefix("row\t")
                    && let Some((_, Page::Pixels { rows, .. })) = pages.last_mut()
                {
                    rows.push(unhex(hex));
                }
            }
            for (number, expected) in &pages {
                let bytes = if number == "1" {
                    file.clone()
                } else {
                    let opened = directories(file).unwrap_or_else(|e| panic!("{name}: {e}"));
                    opened.members.iter().find(|m| &m.path == number).unwrap_or_else(|| panic!("{name}: no member {number}")).bytes.to_vec()
                };
                let decoded = decode(&bytes);
                match expected {
                    Page::Pixels { width, height, .. } if *width == 0 || *height == 0 => {
                        println!("{name} page {number}: unverified, the oracle gives an empty image");
                        unverified += 1;
                    }
                    Page::Pixels { width, height, channels, bits, rows } => {
                        let image = match decoded {
                            Ok(image) => image,
                            Err(e) => {
                                failures.push(format!("{name} page {number}: the oracle reads it but the crate refuses: {e}"));
                                continue;
                            }
                        };
                        let got_shape = (image.width as usize, image.height as usize, usize::from(image.channels), usize::from(image.bits));
                        if got_shape != (*width, *height, *channels, *bits) {
                            failures.push(format!("{name} page {number}: the crate gives {got_shape:?} for the size, channels and depth, the oracle {:?}", (width, height, channels, bits)));
                            continue;
                        }
                        let stride = width * channels * (bits / 8);
                        let differing = rows.iter().enumerate().find(|(y, row)| &image.pixels[y * stride..(y + 1) * stride] != row.as_slice());
                        if let Some((y, row)) = differing {
                            let got = &image.pixels[y * stride..(y + 1) * stride];
                            let x = match got.iter().zip(row).position(|(a, b)| a != b) {
                                Some(x) => x,
                                None => got.len().min(row.len()),
                            };
                            failures.push(format!("{name} page {number}: row {y} differs from byte {x}: the crate gives {:02x?}, the oracle {:02x?}", &got[x..(x + 12).min(got.len())], &row[x..(x + 12).min(row.len())]));
                            continue;
                        }
                        read += 1;
                    }
                    Page::Refused(why) => match decoded {
                        Ok(image) => {
                            println!("{name} page {number}: unverified, {} by {} pixels read where the oracle refuses: {why}", image.width, image.height);
                            unverified += 1;
                        }
                        Err(e) => {
                            println!("{name} page {number}: refused by both; the oracle says {why}; the crate says {e}");
                            refused += 1;
                        }
                    },
                }
            }
        }
        println!("{read} directories read as the oracle reads them, {refused} refused by both, {unverified} unverified");
        assert!(failures.is_empty(), "{} directories differ from the oracle:\n{}", failures.len(), failures.join("\n"));
        assert!(read >= 85, "{read} directories read");
    }
}

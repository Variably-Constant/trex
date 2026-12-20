//! A GIF image read as its pixels: the logical screen and its color table,
//! the extensions walked, the image data sub-blocks gathered and their LZW
//! codes decoded by the shared [`crate::lzw`] decoder, the four passes of an
//! interlaced image woven into rows, and each index given its color from the
//! table the image uses, with alpha where a graphic control extension names a
//! transparent index; with how each pixel's byte traces back through the
//! codes to the file, for the lens that maps them. A GIF of several images is
//! a container too: each frame a GIF of its own, the file itself its first
//! frame.
//!
//! ```
//! assert!(trex::gif::is_gif(b"GIF89a"));
//! assert!(!trex::gif::is_gif(b"\x89PNG\r\n\x1a\n"));
//! ```

use crate::archive::{Member, Opened};
use crate::detect::Field;
use crate::lzw::{self, Order};
use crate::palette::Palette;
use crate::spill::ReadError;

/// Whether `head` opens a GIF: the signature with a version of 87a or 89a.
#[must_use]
pub fn is_gif(head: &[u8]) -> bool {
    head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a")
}

fn u16_le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*b.get(at..)?.first_chunk::<2>()?))
}

/// The logical screen descriptor and the global color table after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen<'a> {
    /// `87a` or `89a`.
    pub version: [u8; 3],
    pub width: u16,
    pub height: u16,
    /// The packed field: whether a global color table follows, the color
    /// resolution, whether the table is sorted, and the table's size.
    pub packed: u8,
    pub background: u8,
    pub aspect: u8,
    /// The global color table, three bytes an entry.
    pub table: Option<&'a [u8]>,
}

/// The graphic control extension before an image: how the frame is disposed
/// of once shown, how long it shows in hundredths of a second, and the index
/// that is transparent where one is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Control {
    pub dispose: u8,
    pub delay: u16,
    pub transparent: Option<u8>,
}

/// One image of the file: where its descriptor starts, its place and size on
/// the screen, whether its rows come in four passes, its own color table where
/// it has one, the control extension before it, its LZW minimum code size, and
/// its data sub-blocks as where each starts in the file with its length.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture<'a> {
    pub at: usize,
    pub left: u16,
    pub top: u16,
    pub width: u16,
    pub height: u16,
    pub interlaced: bool,
    pub table: Option<&'a [u8]>,
    pub control: Option<Control>,
    pub min_code_size: u8,
    pub blocks: Vec<(usize, usize)>,
}

/// What a walk of the file's blocks finds: the screen, the images in order,
/// how many times an animation loops where a NETSCAPE extension says, how far
/// the file runs, through its trailer, and the fault that stopped the walk
/// where one did, after what it had found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed<'a> {
    pub screen: Screen<'a>,
    pub images: Vec<Picture<'a>>,
    pub loops: Option<u16>,
    pub read: usize,
    pub fault: Option<String>,
}

/// The color table of the size `packed` gives, at `at`, and the byte after it.
fn table_at<'a>(file: &'a [u8], at: usize, packed: u8, what: &str) -> Result<(&'a [u8], usize), String> {
    let size = 3usize << ((packed & 7) + 1);
    let table = file.get(at..at + size).ok_or_else(|| format!("the file ends at byte {} inside {what} of {size} bytes at byte {at}", file.len()))?;
    Ok((table, at + size))
}

/// The data sub-blocks from `at`, each as where it starts with its length,
/// and the byte after their terminator; a file that ends where the terminator
/// would be has its blocks whole.
fn sub_blocks(file: &[u8], mut at: usize, what: &str) -> Result<(Vec<(usize, usize)>, usize), String> {
    let mut out = Vec::new();
    loop {
        let Some(&size) = file.get(at) else {
            return Ok((out, at));
        };
        if size == 0 {
            return Ok((out, at + 1));
        }
        let size = usize::from(size);
        if at + 1 + size > file.len() {
            return Err(format!("the file ends at byte {} inside a {size}-byte sub-block of {what} at byte {at}", file.len()));
        }
        out.push((at + 1, size));
        at += 1 + size;
    }
}

/// The extension at `at`: a graphic control extension is kept for the image
/// after it, a NETSCAPE application extension gives the loop count, and every
/// other one is passed by; the byte after it.
fn extension(file: &[u8], at: usize, control: &mut Option<Control>, loops: &mut Option<u16>) -> Result<usize, String> {
    let Some(&label) = file.get(at + 1) else {
        return Err(format!("the file ends at byte {} inside the extension at byte {at}", file.len()));
    };
    let (blocks, after) = sub_blocks(file, at + 2, "the extension")?;
    match label {
        0xF9 => {
            let Some(&(start, 4)) = blocks.first() else {
                return Err(format!("a graphic control extension at byte {at} whose block is not 4 bytes"));
            };
            let packed = file[start];
            *control = Some(Control {
                dispose: (packed >> 2) & 7,
                delay: u16::from_le_bytes([file[start + 1], file[start + 2]]),
                transparent: (packed & 1 != 0).then_some(file[start + 3]),
            });
        }
        0xFF => {
            if let [(name, 11), (data, 3), ..] = blocks[..]
                && &file[name..name + 11] == b"NETSCAPE2.0"
                && file[data] == 1
            {
                *loops = u16_le(file, data + 1);
            }
        }
        _ => {}
    }
    Ok(after)
}

/// The image whose descriptor starts at `at`, under `control`, the control
/// extension before it; the picture and the byte after its data.
fn image(file: &[u8], at: usize, control: Option<Control>) -> Result<(Picture<'_>, usize), String> {
    let (Some(left), Some(top), Some(width), Some(height), Some(&flags)) = (u16_le(file, at + 1), u16_le(file, at + 3), u16_le(file, at + 5), u16_le(file, at + 7), file.get(at + 9)) else {
        return Err(format!("the file ends at byte {} inside the image descriptor at byte {at}", file.len()));
    };
    if width == 0 || height == 0 {
        return Err(format!("an image of {width} by {height} pixels at byte {at}, which has no pixels"));
    }
    let mut after = at + 10;
    let mut table = None;
    if flags & 0x80 != 0 {
        let (found, next) = table_at(file, after, flags, "the local color table")?;
        table = Some(found);
        after = next;
    }
    let Some(&min_code_size) = file.get(after) else {
        return Err(format!("the file ends at byte {} before the image data of the image at byte {at}", file.len()));
    };
    let (blocks, end) = sub_blocks(file, after + 1, "the image data")?;
    Ok((Picture { at, left, top, width, height, interlaced: flags & 0x40 != 0, table, control, min_code_size, blocks }, end))
}

/// The blocks of `file`: the screen, then every extension and image through
/// the trailer.
///
/// # Errors
///
/// No signature, or a file that ends inside the logical screen descriptor or
/// the global color table. A fault after that, a block introducer GIF does
/// not have, a block the file ends inside, or an image with no pixels, stops
/// the walk and is reported in `fault`, with the images found before it.
pub fn walk(file: &[u8]) -> Result<Parsed<'_>, String> {
    if !is_gif(file) {
        return Err("no GIF signature".to_string());
    }
    let (Some(width), Some(height), Some(&packed), Some(&background), Some(&aspect)) = (u16_le(file, 6), u16_le(file, 8), file.get(10), file.get(11), file.get(12)) else {
        return Err(format!("the file ends at byte {} inside the logical screen descriptor", file.len()));
    };
    let mut at = 13;
    let mut table = None;
    if packed & 0x80 != 0 {
        let (found, after) = table_at(file, at, packed, "the global color table")?;
        table = Some(found);
        at = after;
    }
    let screen = Screen { version: [file[3], file[4], file[5]], width, height, packed, background, aspect, table };
    let mut parsed = Parsed { screen, images: Vec::new(), loops: None, read: at, fault: None };
    let mut control = None;
    while let Some(&introducer) = file.get(at) {
        let step = match introducer {
            0x3B => {
                at += 1;
                break;
            }
            0x21 => extension(file, at, &mut control, &mut parsed.loops),
            0x2C => image(file, at, control.take()).map(|(picture, after)| {
                parsed.images.push(picture);
                after
            }),
            other => Err(format!("a block introducer of {other:#04X} at byte {at}, where GIF has an extension, an image or the trailer")),
        };
        match step {
            Ok(after) => at = after,
            Err(fault) => {
                parsed.fault = Some(fault);
                break;
            }
        }
    }
    parsed.read = at;
    Ok(parsed)
}

/// The stored row each display row comes from: the rows of an interlaced
/// image come in four passes, every eighth row from the first, every eighth
/// from the fifth, every fourth from the third and every second from the
/// second; a plain image's rows come in order.
#[must_use]
pub fn row_order(height: usize, interlaced: bool) -> Vec<usize> {
    if !interlaced {
        return (0..height).collect();
    }
    let mut order = vec![0; height];
    let mut next = 0;
    for (start, step) in [(0, 8), (4, 8), (2, 4), (1, 2)] {
        for y in (start..height).step_by(step) {
            order[y] = next;
            next += 1;
        }
    }
    order
}

/// How a pixel's byte traces back: the stored row each display row comes
/// from, the codes as the decoder recorded them, how many bytes of the image
/// data they took, and where each data sub-block is in the file with its
/// length.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trace {
    pub order: Vec<usize>,
    pub codes: Vec<u32>,
    pub consumed: usize,
    pub blocks: Vec<(usize, usize)>,
}

/// The pixels of a GIF's first image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u16,
    pub height: u16,
    /// Three for red, green and blue; four with alpha, where the image has a
    /// transparent index.
    pub channels: u8,
    /// The pixels, rows top first, `channels` bytes each.
    pub pixels: Vec<u8>,
    /// How far the file runs: the end of its trailer, or where the walk
    /// stopped.
    pub read: usize,
    /// How many images the file holds.
    pub frames: u32,
    pub trace: Trace,
}

/// The pixels of `p`, one of the images on `screen`, from `file`: the
/// channels a pixel is given, the pixels and how they trace back.
fn pixels(file: &[u8], screen: &Screen<'_>, p: &Picture<'_>) -> Result<(u8, Vec<u8>, Trace), ReadError> {
    let table = p.table.or(screen.table).ok_or_else(|| format!("the image at byte {} has no color table, neither its own nor the screen's", p.at))?;
    if !(1..=8).contains(&p.min_code_size) {
        return Err(ReadError::Invalid(format!("an LZW minimum code size of {} for the image at byte {}, outside 1 to 8", p.min_code_size, p.at)));
    }
    let (w, h) = (usize::from(p.width), usize::from(p.height));
    let mut data = Vec::with_capacity(p.blocks.iter().map(|&(_, len)| len).sum());
    for &(at, len) in &p.blocks {
        data.extend_from_slice(&file[at..at + len]);
    }
    // The decoder counts the bytes it makes, which here are the pixels; a
    // refusal keeps its words, which count bytes of memory.
    let decoded = lzw::decode(&data, p.min_code_size, w * h, Order::LowFirst, false).map_err(|e| {
        e.reworded(|words| format!("the image data of the image at byte {}: {}", p.at, words.replace(&format!(" of {} bytes", w * h), &format!(" of {} pixels", w * h))))
    })?;
    let transparent = p.control.and_then(|c| c.transparent);
    let channels = if transparent.is_some() { 4 } else { 3 };
    let order = row_order(h, p.interlaced);
    // The transparent index's alpha is zero and every other's 255; a pixel
    // of three channels takes no alpha.
    let palette = Palette::new(table, |i| if transparent == Some(i as u8) { 0 } else { 255 });
    let mut out = crate::spill::zeroed(w * h * channels).map_err(|refused| ReadError::Refused { words: format!("the pixels of the image at byte {}: {refused}", p.at), refused })?;
    for (y, &stored) in order.iter().enumerate() {
        let row = &decoded.bytes[stored * w..(stored + 1) * w];
        if let Err(x) = palette.expand(row, &mut out[y * w * channels..(y + 1) * w * channels], channels) {
            return Err(ReadError::Invalid(format!("a color index of {} at pixel {x}, {y} where the color table has {} entries", row[x], palette.entries())));
        }
    }
    Ok((channels as u8, out, Trace { order, codes: decoded.codes, consumed: decoded.bits.div_ceil(8), blocks: p.blocks.clone() }))
}

/// The pixels of the GIF `file`'s first image, with how they trace back to it.
///
/// # Errors
///
/// [`ReadError::Refused`] where the system refuses memory for the image
/// data's bytes or the pixels. [`ReadError::Invalid`] for what [`walk`]
/// refuses, or the fault that stopped it before any image; a file with no
/// image; an image with no color table; an LZW minimum code size outside 1 to
/// 8; image data whose codes do not decode, or that end before the pixels are
/// complete; a color index past the table.
pub fn decode(file: &[u8]) -> Result<Image, ReadError> {
    let parsed = walk(file)?;
    let Some(first) = parsed.images.first() else {
        return Err(ReadError::Invalid(match parsed.fault {
            Some(fault) => fault,
            None => "no image".to_string(),
        }));
    };
    let (channels, pixels, trace) = pixels(file, &parsed.screen, first)?;
    Ok(Image { width: first.width, height: first.height, channels, pixels, read: parsed.read, frames: parsed.images.len() as u32, trace })
}

/// The stored indexes of a GIF's first image: a byte a pixel, rows top
/// first, an interlaced image's passes woven into rows; the color table its
/// pixels index, each entry's red, green and blue with an alpha of zero for
/// the transparent index and 255 for the rest, with where the table is in
/// the file; and how the indexes trace back to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Indexed {
    pub width: u16,
    pub height: u16,
    pub indexes: Vec<u8>,
    pub table: Vec<[u8; 4]>,
    pub table_at: usize,
    pub read: usize,
    pub frames: u32,
    pub trace: Trace,
}

/// The stored indexes of the GIF `file`'s first image, with its color table.
///
/// # Errors
///
/// What [`decode`] refuses, but for an index past the table, which a
/// reading of the indexes keeps.
pub fn indexed(file: &[u8]) -> Result<Indexed, ReadError> {
    let parsed = walk(file)?;
    let Some(p) = parsed.images.first() else {
        return Err(ReadError::Invalid(match parsed.fault {
            Some(fault) => fault,
            None => "no image".to_string(),
        }));
    };
    let table = p.table.or(parsed.screen.table).ok_or_else(|| format!("the image at byte {} has no color table, neither its own nor the screen's", p.at))?;
    if !(1..=8).contains(&p.min_code_size) {
        return Err(ReadError::Invalid(format!("an LZW minimum code size of {} for the image at byte {}, outside 1 to 8", p.min_code_size, p.at)));
    }
    let (w, h) = (usize::from(p.width), usize::from(p.height));
    let mut data = Vec::with_capacity(p.blocks.iter().map(|&(_, len)| len).sum());
    for &(at, len) in &p.blocks {
        data.extend_from_slice(&file[at..at + len]);
    }
    let decoded = lzw::decode(&data, p.min_code_size, w * h, Order::LowFirst, false).map_err(|e| {
        e.reworded(|words| format!("the image data of the image at byte {}: {}", p.at, words.replace(&format!(" of {} bytes", w * h), &format!(" of {} pixels", w * h))))
    })?;
    let order = row_order(h, p.interlaced);
    let mut indexes = crate::spill::zeroed(w * h).map_err(|refused| ReadError::Refused { words: format!("the indexes of the image at byte {}: {refused}", p.at), refused })?;
    for (y, &stored) in order.iter().enumerate() {
        indexes[y * w..(y + 1) * w].copy_from_slice(&decoded.bytes[stored * w..(stored + 1) * w]);
    }
    let transparent = p.control.and_then(|c| c.transparent);
    let entries = table.as_chunks::<3>().0.iter().enumerate().map(|(i, &[r, g, b])| [r, g, b, if transparent == Some(i as u8) { 0 } else { 255 }]).collect();
    // The table is a slice of the file, so its place is how far its first
    // byte is from the file's.
    let table_at = table.as_ptr() as usize - file.as_ptr() as usize;
    let trace = Trace { order, codes: decoded.codes, consumed: decoded.bits.div_ceil(8), blocks: p.blocks.clone() };
    Ok(Indexed { width: p.width, height: p.height, indexes, table: entries, table_at, read: parsed.read, frames: parsed.images.len() as u32, trace })
}

/// Whether `bytes` are a GIF of two or more images, whose frames are members.
#[must_use]
pub fn is_animated(bytes: &[u8]) -> bool {
    walk(bytes).is_ok_and(|parsed| parsed.images.len() >= 2)
}

/// How far the GIF `b` runs, through its trailer, where every block is whole.
#[must_use]
pub fn extent(b: &[u8]) -> Option<usize> {
    match walk(b) {
        Ok(parsed) if parsed.fault.is_none() => Some(parsed.read),
        _ => None,
    }
}

/// A GIF holding `p` alone: a screen of the image's size, the color table
/// the image uses as the global table, the control extension before it, and
/// the image at the top left with its data as stored.
fn alone(file: &[u8], screen: &Screen<'_>, p: &Picture<'_>) -> Vec<u8> {
    let table = p.table.or(screen.table);
    let mut out = b"GIF".to_vec();
    out.extend_from_slice(&screen.version);
    let mut packed = screen.packed & 0x70;
    let mut background = 0;
    if let Some(t) = table {
        packed |= 0x80 | ((t.len() / 3).trailing_zeros() - 1) as u8;
        if 3 * usize::from(screen.background) + 3 <= t.len() {
            background = screen.background;
        }
    }
    out.extend_from_slice(&p.width.to_le_bytes());
    out.extend_from_slice(&p.height.to_le_bytes());
    out.extend_from_slice(&[packed, background, screen.aspect]);
    if let Some(t) = table {
        out.extend_from_slice(t);
    }
    if let Some(c) = p.control {
        let (flag, index) = match c.transparent {
            Some(index) => (1, index),
            None => (0, 0),
        };
        out.extend_from_slice(&[0x21, 0xF9, 4, (c.dispose << 2) | flag]);
        out.extend_from_slice(&c.delay.to_le_bytes());
        out.extend_from_slice(&[index, 0]);
    }
    out.extend_from_slice(&[0x2C, 0, 0, 0, 0]);
    out.extend_from_slice(&p.width.to_le_bytes());
    out.extend_from_slice(&p.height.to_le_bytes());
    out.push(if p.interlaced { 0x40 } else { 0 });
    out.push(p.min_code_size);
    for &(at, len) in &p.blocks {
        out.push(len as u8);
        out.extend_from_slice(&file[at..at + len]);
    }
    out.extend_from_slice(&[0, 0x3B]);
    out
}

/// The disposal method's name: what happens to the frame once shown.
fn dispose_name(dispose: u8) -> String {
    match dispose {
        0 => "unspecified".to_string(),
        1 => "none".to_string(),
        2 => "background".to_string(),
        3 => "previous".to_string(),
        other => other.to_string(),
    }
}

/// The images of the GIF `b` as members: each a GIF of its own, named by its
/// number from 1, with the frame's size, its place on the screen, its delay
/// in seconds, its disposal method and its transparent index where it has one
/// as fields. A fault that stopped the walk is reported after the frames
/// before it.
///
/// # Errors
///
/// What [`walk`] refuses.
pub fn frames(b: &[u8]) -> Result<Opened, String> {
    let parsed = walk(b)?;
    let mut opened = Opened { kind: "gif", ..Opened::default() };
    if let Some(fault) = &parsed.fault {
        opened.errors.push(fault.clone());
    }
    for (k, p) in parsed.images.iter().enumerate() {
        let number = k + 1;
        let (delay, dispose, transparent) = match p.control {
            Some(control) => (control.delay, control.dispose, control.transparent),
            None => (0, 0, None),
        };
        let mut fields = vec![
            Field::int("frame", number as u64),
            Field::int("width", p.width),
            Field::int("height", p.height),
            Field::int("x_offset", p.left),
            Field::int("y_offset", p.top),
            Field::num("delay", f64::from(delay) / 100.0, 2),
            Field::text("dispose", dispose_name(dispose)),
        ];
        if let Some(index) = transparent {
            fields.push(Field::int("transparency", index));
        }
        opened.members.push(Member { path: number.to_string(), bytes: alone(b, &parsed.screen, p).into(), fields });
    }
    Ok(opened)
}

#[cfg(test)]
pub(crate) mod build {
    //! GIF files built in memory for tests, their pixels LZW-coded.

    use crate::lzw::{self, Order};

    /// One image of a file being built: its place and size, whether its rows
    /// are stored in four passes, its own color table, the four bytes of a
    /// graphic control extension before it, its LZW minimum code size and
    /// its pixels in stored order.
    pub(crate) struct Frame<'a> {
        pub left: u16,
        pub top: u16,
        pub width: u16,
        pub height: u16,
        pub interlaced: bool,
        pub table: Option<&'a [u8]>,
        pub control: Option<[u8; 4]>,
        pub min_code_size: u8,
        pub pixels: &'a [u8],
    }

    /// The LZW codes for `pixels` under `min_code_size`, packed into bytes as
    /// GIF packs them.
    pub(crate) fn lzw(pixels: &[u8], min_code_size: u8) -> Vec<u8> {
        lzw::build::encode(pixels, min_code_size, Order::LowFirst, false)
    }

    /// `data` as sub-blocks of up to 255 bytes, each after its length, with
    /// the terminator.
    pub(crate) fn sub_blocks(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len() + data.len() / 255 + 2);
        for block in data.chunks(255) {
            out.push(block.len() as u8);
            out.extend_from_slice(block);
        }
        out.push(0);
        out
    }

    /// The packed field of a color table of `len` bytes: the table flag and
    /// its size.
    fn table_bits(len: usize) -> u8 {
        0x80 | ((len / 3).trailing_zeros() - 1) as u8
    }

    /// The header and logical screen descriptor, with the global table `table`
    /// where there is one.
    pub(crate) fn screen(version: &[u8; 3], width: u16, height: u16, table: Option<&[u8]>) -> Vec<u8> {
        let mut out = b"GIF".to_vec();
        out.extend_from_slice(version);
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        let packed = match table {
            Some(t) => table_bits(t.len()),
            None => 0,
        };
        out.extend_from_slice(&[packed, 0, 0]);
        if let Some(t) = table {
            out.extend_from_slice(t);
        }
        out
    }

    /// `frame` as its blocks: the control extension where it has one, the
    /// descriptor, the local table where it has one, and the coded pixels.
    pub(crate) fn image(frame: &Frame<'_>) -> Vec<u8> {
        let mut out = Vec::new();
        if let Some(control) = frame.control {
            out.extend_from_slice(&[0x21, 0xF9, 4]);
            out.extend_from_slice(&control);
            out.push(0);
        }
        out.push(0x2C);
        for v in [frame.left, frame.top, frame.width, frame.height] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        let mut flags = if frame.interlaced { 0x40 } else { 0 };
        if let Some(t) = frame.table {
            flags |= table_bits(t.len());
        }
        out.push(flags);
        if let Some(t) = frame.table {
            out.extend_from_slice(t);
        }
        out.push(frame.min_code_size);
        out.extend(sub_blocks(&lzw(frame.pixels, frame.min_code_size)));
        out
    }

    /// A GIF of `frames` on a screen of `width` by `height` with the global
    /// table `table`, the blocks `extra` after the screen, closed by the
    /// trailer.
    pub(crate) fn gif(version: &[u8; 3], width: u16, height: u16, table: Option<&[u8]>, extra: &[u8], frames: &[Frame<'_>]) -> Vec<u8> {
        let mut out = screen(version, width, height, table);
        out.extend_from_slice(extra);
        for frame in frames {
            out.extend(image(frame));
        }
        out.push(0x3B);
        out
    }

    /// A color table of `entries` colors, entry `i` being `(i, 2 i, 3 i)`.
    pub(crate) fn table(entries: usize) -> Vec<u8> {
        (0..entries).flat_map(|i| [i as u8, (2 * i) as u8, (3 * i) as u8]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::build::{Frame, gif, table};
    use super::*;

    #[test]
    fn an_image_stating_more_pixels_than_its_data_makes_is_refused_with_words() {
        // Thirty-five bytes: a screen and an image of 65535 by 65535 pixels
        // under a table of two colors, and image data of four codes. The
        // data ends after four pixels, and the refusal says so.
        let mut file = b"GIF89a".to_vec();
        file.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF, 0x80, 0, 0]);
        file.extend_from_slice(&[0, 0, 0, 255, 255, 255]);
        file.extend_from_slice(&[0x2C, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0]);
        file.extend_from_slice(&[2, 2, 0x04, 0x00, 0, 0x3B]);
        assert_eq!(file.len(), 35);
        let refused = decode(&file).expect_err("the data makes four pixels");
        assert_eq!(refused, ReadError::Invalid("the image data of the image at byte 19: the data ends after 4 of 4294836225 pixels".to_string()));
    }

    #[test]
    fn image_data_the_system_refuses_memory_for_is_refused_in_bytes_of_memory() {
        // 4,096 by 4,096 pixels of one color under a table of two colors:
        // sixteen million pixels from a few kilobytes of codes, made in room
        // ahead of address space reserved for them. Where the system backs
        // no more than a megabyte of it, the decode is refused for memory,
        // counted in bytes, and the image's count of pixels stays its own.
        let colors = table(2);
        let pixels = vec![0u8; 4096 * 4096];
        let file = gif(b"89a", 4096, 4096, Some(&colors), &[], &[plain(4096, 4096, 2, &pixels)]);
        let ceiling = crate::spill::Ceiling::at(1 << 20);
        let refused = decode(&file);
        drop(ceiling);
        match refused {
            Ok(image) => panic!("{} bytes of pixels made past what the system backs", image.pixels.len()),
            Err(why) => {
                assert_eq!(why.kind(), crate::spill::ReadErrorKind::Memory, "{why}");
                let words = why.to_string();
                assert!(words.starts_with("the image data of the image at byte 19: the system refused ") && words.ends_with(" bytes of memory"), "{words}");
            }
        }
    }

    #[test]
    fn pixels_the_system_refuses_memory_for_are_refused_with_words() {
        // Two by two pixels of three bytes each, the image at byte 25 after
        // the screen and a table of four colors: twelve bytes, refused where
        // the system gives no more than eleven, and made once it gives them.
        let colors = table(4);
        let file = gif(b"89a", 2, 2, Some(&colors), &[], &[plain(2, 2, 2, &[0, 1, 2, 3])]);
        let ceiling = crate::spill::Ceiling::at(11);
        let refused = decode(&file);
        drop(ceiling);
        match refused {
            Ok(image) => panic!("{} bytes of pixels made past what the system gives", image.pixels.len()),
            Err(why) => assert_eq!(
                why,
                ReadError::Refused { refused: crate::spill::Refused::Memory { bytes: 12 }, words: "the pixels of the image at byte 25: the system refused 12 bytes of memory".to_string() }
            ),
        }
        match decode(&file) {
            Ok(image) => assert_eq!(image.pixels, [0, 0, 0, 1, 2, 3, 2, 4, 6, 3, 6, 9]),
            Err(why) => panic!("{why}"),
        }
    }

    /// A frame of `pixels` at the top left of the screen, its rows in order,
    /// under the global table.
    fn plain<'a>(width: u16, height: u16, min_code_size: u8, pixels: &'a [u8]) -> Frame<'a> {
        Frame { left: 0, top: 0, width, height, interlaced: false, table: None, control: None, min_code_size, pixels }
    }

    #[test]
    fn indexes_become_their_colors_and_a_transparent_index_becomes_alpha() {
        let colors = table(4);
        let file = gif(b"89a", 2, 2, Some(&colors), &[], &[plain(2, 2, 2, &[0, 1, 2, 3])]);
        let image = decode(&file).expect("reads");
        assert_eq!((image.width, image.height, image.channels, image.frames), (2, 2, 3, 1));
        assert_eq!(image.pixels, [0, 0, 0, 1, 2, 3, 2, 4, 6, 3, 6, 9]);
        assert_eq!(image.read, file.len());
        assert_eq!(image.trace.order, [0, 1]);
        assert_eq!(image.trace.blocks.len(), 1);
        assert_eq!(image.trace.codes.iter().map(|c| c & 0xFFFF).sum::<u32>(), 4, "the codes made the four pixels");
        assert_eq!(extent(&file), Some(file.len()));
        assert!(!is_animated(&file));
        // Index 1 transparent, under a control extension with a delay of
        // half a second and the frame disposed of to the background.
        let mut frame = plain(2, 2, 2, &[0, 1, 2, 3]);
        frame.control = Some([0b0000_1001, 50, 0, 1]);
        let file = gif(b"89a", 2, 2, Some(&colors), &[], &[frame]);
        let image = decode(&file).expect("reads");
        assert_eq!(image.channels, 4);
        assert_eq!(image.pixels, [0, 0, 0, 255, 1, 2, 3, 0, 2, 4, 6, 255, 3, 6, 9, 255]);
        let parsed = walk(&file).expect("walks");
        assert_eq!(parsed.images[0].control, Some(Control { dispose: 2, delay: 50, transparent: Some(1) }));
        assert_eq!(parsed.loops, None);
        // The data in two sub-blocks, a table of 256 colors and a long row,
        // so the table fills and the coder clears it: the pixels come back
        // whole, and the sub-blocks are both in the trace.
        let colors = table(256);
        let pixels: Vec<u8> = (0..20_000u32).map(|i| (i * 7919 % 251) as u8).collect();
        let file = gif(b"87a", 200, 100, Some(&colors), &[], &[plain(200, 100, 8, &pixels)]);
        let image = decode(&file).expect("reads");
        assert_eq!(image.pixels.len(), 60_000);
        assert!(image.pixels.as_chunks::<3>().0.iter().zip(&pixels).all(|(px, &i)| *px == [i, (2 * u16::from(i)) as u8, (3 * u16::from(i)) as u8]));
        assert!(image.trace.blocks.len() > 1, "{} sub-blocks", image.trace.blocks.len());
        assert_eq!(image.trace.codes.iter().map(|c| c & 0xFFFF).sum::<u32>(), 20_000);
        let data: usize = image.trace.blocks.iter().map(|&(_, len)| len).sum();
        assert!(image.trace.consumed <= data, "{} bytes of codes within {data} bytes of data", image.trace.consumed);
    }

    #[test]
    fn an_interlaced_image_reads_as_the_plain_one() {
        let colors = table(16);
        let value = |x: usize, y: usize| ((x + 3 * y) % 16) as u8;
        let mut rows = Vec::new();
        for y in 0..9 {
            rows.extend((0..5).map(|x| value(x, y)));
        }
        let order = row_order(9, true);
        assert_eq!(order, [0, 5, 3, 6, 2, 7, 4, 8, 1]);
        let mut stored = vec![0u8; rows.len()];
        for (y, &slot) in order.iter().enumerate() {
            stored[slot * 5..(slot + 1) * 5].copy_from_slice(&rows[y * 5..(y + 1) * 5]);
        }
        let flat = decode(&gif(b"87a", 5, 9, Some(&colors), &[], &[plain(5, 9, 4, &rows)])).expect("reads");
        let mut frame = plain(5, 9, 4, &stored);
        frame.interlaced = true;
        let laced = decode(&gif(b"87a", 5, 9, Some(&colors), &[], &[frame])).expect("reads");
        assert_eq!(flat.pixels, laced.pixels);
        assert_eq!(laced.trace.order, order);
        assert_eq!(flat.trace.order, (0..9).collect::<Vec<_>>());
        assert_eq!(laced.pixels[3 * (5 * 2 + 1)..3 * (5 * 2 + 2)], [7, 14, 21]);
    }

    #[test]
    fn a_broken_file_is_refused_by_block_and_byte() {
        // The words of a refusal for what the bytes are, which no memory
        // refused is taken for.
        let words = |error: ReadError| match error {
            ReadError::Invalid(words) => words,
            refused => panic!("refused for memory where the bytes' words were due: {refused}"),
        };
        let colors = table(4);
        let file = gif(b"89a", 2, 2, Some(&colors), &[], &[plain(2, 2, 2, &[0, 1, 2, 3])]);
        assert_eq!(words(decode(b"\x89PNG").expect_err("no signature")), "no GIF signature");
        assert_eq!(words(decode(b"GIF89a\x02\x00\x02").expect_err("a short screen")), "the file ends at byte 9 inside the logical screen descriptor");
        assert_eq!(words(decode(&file[..20]).expect_err("a short table")), "the file ends at byte 20 inside the global color table of 12 bytes at byte 13");
        let mut introducer = file.clone();
        introducer[25] = 0x55;
        assert_eq!(words(decode(&introducer).expect_err("a stray byte")), "a block introducer of 0x55 at byte 25, where GIF has an extension, an image or the trailer");
        assert_eq!(extent(&introducer), None, "a fault leaves the extent unstated");
        assert_eq!(words(decode(b"GIF89a\x01\x00\x01\x00\x00\x00\x00;").expect_err("no image")), "no image");
        let cut = &file[..file.len() - 3];
        let refusal = words(decode(cut).expect_err("cut inside the data"));
        assert!(refusal.starts_with(&format!("the file ends at byte {} inside a ", cut.len())) && refusal.ends_with("-byte sub-block of the image data at byte 36"), "{refusal}");
        assert_eq!(words(decode(&gif(b"89a", 1, 1, None, &[], &[plain(1, 1, 2, &[0])])).expect_err("no table")), "the image at byte 13 has no color table, neither its own nor the screen's");
        assert_eq!(words(decode(&gif(b"89a", 1, 1, Some(&colors), &[], &[plain(1, 1, 9, &[0])])).expect_err("a code size of 9")), "an LZW minimum code size of 9 for the image at byte 25, outside 1 to 8");
        let past = gif(b"89a", 2, 1, Some(&colors), &[], &[plain(2, 1, 3, &[1, 5])]);
        assert_eq!(words(decode(&past).expect_err("index 5")), "a color index of 5 at pixel 1, 0 where the color table has 4 entries");
        // Fewer pixels coded than the image holds: the end code comes early.
        let short = gif(b"89a", 2, 2, Some(&colors), &[], &[plain(2, 2, 2, &[0, 1])]);
        assert_eq!(words(decode(&short).expect_err("two of four")), "the image data of the image at byte 25: the end code comes after 2 of 4 pixels");
        // A frame the walk cannot read after one it can: the file reads as
        // its first frame, and the frames walk reports the fault.
        let mut two = gif(b"89a", 2, 2, Some(&colors), &[], &[plain(2, 2, 2, &[0, 1, 2, 3]), plain(2, 2, 2, &[3, 2, 1, 0])]);
        let last = two.len() - 1;
        two.truncate(last - 2);
        let image = decode(&two).expect("the first frame reads");
        assert_eq!((image.frames, image.read), (1, 41), "the walk stopped at the second image's descriptor");
        let opened = frames(&two).expect("the walk opens what it can");
        assert_eq!(opened.members.len(), 1);
        assert_eq!(opened.errors.len(), 1, "{:?}", opened.errors);
        assert!(opened.errors[0].starts_with("the file ends at byte "), "{}", opened.errors[0]);
    }

    #[test]
    fn an_animation_is_its_frames_each_a_gif() {
        let colors = table(4);
        let local = table(8);
        let loops: &[u8] = &[0x21, 0xFF, 11, b'N', b'E', b'T', b'S', b'C', b'A', b'P', b'E', b'2', b'.', b'0', 3, 1, 7, 0, 0];
        let first = plain(2, 2, 2, &[0, 1, 2, 3]);
        let second = Frame { left: 1, top: 1, width: 1, height: 1, interlaced: false, table: Some(&local), control: Some([0b0000_1001, 10, 0, 3]), min_code_size: 3, pixels: &[5] };
        let file = gif(b"89a", 3, 3, Some(&colors), loops, &[first, second]);
        assert!(is_animated(&file));
        assert_eq!(walk(&file).expect("walks").loops, Some(7));
        assert_eq!(decode(&file).expect("reads").frames, 2);
        let opened = frames(&file).expect("opens");
        assert_eq!(opened.kind, "gif");
        assert!(opened.errors.is_empty(), "{:?}", opened.errors);
        assert_eq!(opened.members.iter().map(|m| m.path.as_str()).collect::<Vec<_>>(), ["1", "2"]);
        let one = decode(&opened.members[0].bytes).expect("the first frame reads alone");
        assert_eq!((one.width, one.height, one.channels, one.frames), (2, 2, 3, 1));
        assert_eq!(one.pixels, decode(&file).expect("reads").pixels, "the file is its first frame");
        let two = decode(&opened.members[1].bytes).expect("the second frame reads alone");
        assert_eq!((two.width, two.height, two.channels), (1, 1, 4));
        assert_eq!(two.pixels, [5, 10, 15, 255], "its own table colors it");
        assert_eq!(walk(&opened.members[1].bytes).expect("walks").screen.table, Some(&local[..]), "the table it uses is the member's global table");
        let shown: Vec<String> = opened.members[1].fields.iter().map(Field::shown).collect();
        assert_eq!(shown, ["frame=2", "width=1", "height=1", "x_offset=1", "y_offset=1", "delay=0.1", "dispose=background", "transparency=3"]);
        let shown: Vec<String> = opened.members[0].fields.iter().map(Field::shown).collect();
        assert_eq!(shown, ["frame=1", "width=2", "height=2", "x_offset=0", "y_offset=0", "delay=0", "dispose=unspecified"]);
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

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The value of `key` in a tab-separated dump line.
    fn value<'a>(line: &'a str, key: &str, name: &str) -> &'a str {
        line.split('\t').find_map(|part| part.strip_prefix(key).and_then(|rest| rest.strip_prefix('='))).unwrap_or_else(|| panic!("{name}: no {key} in {line:?}"))
    }

    /// Every GIF of the corpus, the file-type fixture, small's files and
    /// giflib's pictures, decodes as Pillow decodes it: the same frames,
    /// each the same size at the same place with the same rows, a
    /// transparent index as alpha, an interlaced image woven, and the first
    /// frame the file itself; every frame's delay, disposal and transparent
    /// index as Pillow reads them; and every file Pillow refuses is refused.
    #[test]
    fn every_corpus_gif_decodes_as_pillow_decodes_it() {
        let mut files: Vec<(&str, std::path::PathBuf)> = Vec::new();
        for (source, under) in [("file-type", "fixture"), ("small", ""), ("giflib", "pic")] {
            let dir = corpus_source_dir(source).join(under);
            let entries = std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", dir.display()));
            for entry in entries {
                let path = entry.unwrap_or_else(|e| panic!("{}: {e}", dir.display())).path();
                if path.is_file() {
                    files.push((source, path));
                }
            }
        }
        files.sort();
        let (mut read, mut refused) = (0usize, 0usize);
        for (source, path) in files {
            let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            if !is_gif(&bytes) {
                continue;
            }
            let name = path.file_name().expect("a file name").to_string_lossy().into_owned();
            let dump_path = corpus_dir().join("oracle").join(source).join(format!("{name}.dump"));
            let dump = std::fs::read_to_string(&dump_path).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", dump_path.display()));
            let mut lines = dump.lines().peekable();
            let head = lines.next().unwrap_or_else(|| panic!("{name}: an empty dump"));
            let decoded = decode(&bytes);
            if let Some(why) = head.strip_prefix("error\t") {
                assert!(decoded.is_err(), "{name}: the oracle refuses it ({why}) and the decoder reads it");
                refused += 1;
                continue;
            }
            let image = decoded.unwrap_or_else(|e| panic!("{name}: {e}, where Pillow reads it"));
            let count: u32 = value(head, "frames", &name).parse().expect("a frame count");
            assert_eq!(image.frames, count, "{name}: the frames");
            let members = if count >= 2 { frames(&bytes).unwrap_or_else(|e| panic!("{name}: {e}")).members } else { Vec::new() };
            if count >= 2 {
                assert_eq!(members.len(), count as usize, "{name}: the members");
            }
            let mut seen = 0u32;
            while let Some(line) = lines.next() {
                let Some(rest) = line.strip_prefix("frame\t") else {
                    panic!("{name}: a line of {line:?} where a frame is wanted");
                };
                let number: u32 = rest.split('\t').next().expect("a number").parse().expect("a frame number");
                let frame = if number == 1 { image.clone() } else { decode(&members[number as usize - 1].bytes).unwrap_or_else(|e| panic!("{name}: frame {number}: {e}, where Pillow reads it")) };
                let (width, height) = (value(line, "width", &name).parse::<u16>().expect("a width"), value(line, "height", &name).parse::<u16>().expect("a height"));
                assert_eq!((frame.width, frame.height), (width, height), "{name}: frame {number}'s size");
                let channels = match value(line, "mode", &name) {
                    "RGB" => 3,
                    "RGBA" => 4,
                    other => panic!("{name}: a mode of {other}"),
                };
                assert_eq!(usize::from(frame.channels), channels, "{name}: frame {number}'s channels");
                let row_len = usize::from(width) * channels;
                let mut rows = 0;
                while let Some(row_hex) = lines.peek().and_then(|l| l.strip_prefix("row\t")) {
                    assert_eq!(hex(&frame.pixels[rows * row_len..(rows + 1) * row_len]), row_hex, "{name}: frame {number} row {rows}");
                    rows += 1;
                    lines.next();
                }
                assert_eq!(rows, usize::from(height), "{name}: frame {number}'s rows");
                if count >= 2 {
                    let fields: Vec<String> = members[number as usize - 1].fields.iter().map(Field::shown).collect();
                    let field = |key: &str| fields.iter().find_map(|f| f.strip_prefix(key).and_then(|rest| rest.strip_prefix('='))).map(str::to_string);
                    assert_eq!((field("x_offset"), field("y_offset")), (Some(value(line, "x", &name).to_string()), Some(value(line, "y", &name).to_string())), "{name}: frame {number}'s place");
                    let delay: f64 = field("delay").expect("a delay").parse().expect("a number");
                    let duration = match value(line, "duration", &name) {
                        "-" => 0.0,
                        ms => ms.parse::<f64>().expect("milliseconds"),
                    };
                    assert!((delay * 1000.0 - duration).abs() < 0.5, "{name}: frame {number}'s delay of {delay} s against {duration} ms");
                    let transparency = match value(line, "transparency", &name) {
                        "-" => None,
                        index => Some(index.to_string()),
                    };
                    assert_eq!(field("transparency"), transparency, "{name}: frame {number}'s transparent index");
                    let dispose = match value(line, "disposal", &name) {
                        "0" => "unspecified",
                        "1" => "none",
                        "2" => "background",
                        "3" => "previous",
                        other => other,
                    };
                    assert_eq!(field("dispose").as_deref(), Some(dispose), "{name}: frame {number}'s disposal");
                }
                seen += 1;
            }
            assert_eq!(seen, count, "{name}: frames in the dump");
            read += 1;
        }
        // 10 read and 1 refused today: the file-type fixture, small's
        // transparent pixel and giflib's eight pictures, and small's GIF with
        // no image.
        assert!(read >= 10 && refused >= 1, "{read} read and {refused} refused");
    }
}

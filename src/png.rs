//! A PNG image read as its pixels: the chunks checked by their CRCs, the
//! image data inflated through the inflate module, each row's filter undone
//! against the row above, the seven passes of an interlaced image woven into
//! rows, a palette's indexes and samples under eight bits scaled to eight-bit
//! channels, and sixteen-bit samples kept big-endian; with how each pixel's
//! bytes trace back through the stream to the file, for the lens that maps
//! them. An animated PNG is a container too: each frame a PNG of its own,
//! the file itself its default image.
//!
//! ```
//! assert!(trex::png::is_png(b"\x89PNG\r\n\x1a\n"));
//! assert!(!trex::png::is_png(b"GIF89a"));
//! ```

use crate::archive::{Member, Opened};
use crate::detect::Field;
use crate::inflate;
use crate::palette::Palette;
use crate::spill::{ReadError, Refused};

/// The eight bytes every PNG opens with.
pub const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// The seven passes of an interlaced image: where each starts and how far it
/// steps, across and down.
const ADAM7: [(usize, usize, usize, usize); 7] = [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)];

/// Whether `head` opens a PNG.
#[must_use]
pub fn is_png(head: &[u8]) -> bool {
    head.starts_with(SIGNATURE)
}

fn u16_be(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(*b.get(at..)?.first_chunk::<2>()?))
}

fn u32_be(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

/// One chunk: its type, its data, and where the data starts in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chunk<'a> {
    pub kind: [u8; 4],
    pub data: &'a [u8],
    pub at: usize,
}

impl Chunk<'_> {
    /// The type as text.
    fn name(&self) -> String {
        String::from_utf8_lossy(&self.kind).into_owned()
    }
}

/// The chunks of `file` through its IEND chunk, each with its CRC checked.
///
/// # Errors
///
/// No signature; a chunk cut short, naming it and the byte; a chunk type that
/// is not four letters; a CRC the type and data do not give, naming the chunk
/// and the byte; no IEND chunk.
pub fn chunks(file: &[u8]) -> Result<Vec<Chunk<'_>>, String> {
    if !is_png(file) {
        return Err("no PNG signature".to_string());
    }
    let mut out = Vec::new();
    let mut at = SIGNATURE.len();
    loop {
        let Some(len) = u32_be(file, at) else {
            return Err(format!("the file ends at byte {} with no IEND chunk", file.len()));
        };
        let len = len as usize;
        let Some(kind) = file.get(at + 4..at + 8) else {
            return Err(format!("the file ends at byte {} inside a chunk's type", file.len()));
        };
        if !kind.iter().all(u8::is_ascii_alphabetic) {
            return Err(format!("a chunk type of {:?} at byte {}, not four letters", String::from_utf8_lossy(kind), at + 4));
        }
        let name = String::from_utf8_lossy(kind);
        let data_at = at + 8;
        let Some(data) = file.get(data_at..data_at + len) else {
            return Err(format!("the file ends at byte {} inside the {name} chunk's {len} bytes of data", file.len()));
        };
        let Some(stated) = u32_be(file, data_at + len) else {
            return Err(format!("the file ends at byte {} before the {name} chunk's CRC", file.len()));
        };
        let computed = inflate::crc32(&file[at + 4..data_at + len]);
        if stated != computed {
            return Err(format!("the {name} chunk at byte {at} has a CRC of {stated:08X} where its bytes give {computed:08X}"));
        }
        out.push(Chunk { kind: [kind[0], kind[1], kind[2], kind[3]], data, at: data_at });
        at = data_at + len + 4;
        if kind == b"IEND" {
            return Ok(out);
        }
    }
}

/// The image header: the size, the bits a sample, the color type and whether
/// the rows come in seven passes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub width: u32,
    pub height: u32,
    /// 1, 2, 4, 8 or 16, as the color type allows.
    pub depth: u8,
    /// 0 gray, 2 red, green and blue, 3 a palette, 4 gray with alpha, 6 red,
    /// green and blue with alpha.
    pub color: u8,
    pub interlaced: bool,
}

impl Header {
    /// The header the IHDR chunk `ihdr` holds.
    fn parse(ihdr: &Chunk<'_>) -> Result<Header, String> {
        if ihdr.kind != *b"IHDR" {
            return Err(format!("the first chunk is {} where IHDR is wanted", ihdr.name()));
        }
        if ihdr.data.len() != 13 {
            return Err(format!("an IHDR chunk of {} bytes, not 13", ihdr.data.len()));
        }
        let d = ihdr.data;
        let (width, height) = (u32::from_be_bytes([d[0], d[1], d[2], d[3]]), u32::from_be_bytes([d[4], d[5], d[6], d[7]]));
        let (depth, color, compression, filter, interlace) = (d[8], d[9], d[10], d[11], d[12]);
        if width == 0 || height == 0 || width > 0x7FFF_FFFF || height > 0x7FFF_FFFF {
            return Err(format!("an image of {width} by {height} pixels, which PNG does not allow"));
        }
        let depths: &[u8] = match color {
            0 => &[1, 2, 4, 8, 16],
            2 | 4 | 6 => &[8, 16],
            3 => &[1, 2, 4, 8],
            _ => return Err(format!("color type {color}, which PNG does not have")),
        };
        if !depths.contains(&depth) {
            return Err(format!("a depth of {depth} bits under color type {color}, which PNG does not allow"));
        }
        if compression != 0 {
            return Err(format!("compression method {compression}, where PNG has only 0"));
        }
        if filter != 0 {
            return Err(format!("filter method {filter}, where PNG has only 0"));
        }
        if interlace > 1 {
            return Err(format!("interlace method {interlace}, where PNG has 0 and 1"));
        }
        Ok(Header { width, height, depth, color, interlaced: interlace == 1 })
    }

    /// Samples a pixel holds in the file.
    #[must_use]
    pub fn channels(&self) -> usize {
        match self.color {
            0 | 3 => 1,
            2 => 3,
            4 => 2,
            _ => 4,
        }
    }

    /// Bits a pixel holds in the file.
    #[must_use]
    pub fn bits_per_pixel(&self) -> usize {
        self.channels() * usize::from(self.depth)
    }

    /// Bytes a row of `width` pixels takes in the file, the filter byte aside.
    #[must_use]
    pub fn row_bytes(&self, width: usize) -> usize {
        (width * self.bits_per_pixel()).div_ceil(8)
    }

    /// Bytes a filter reaches back: a pixel's, or one where a pixel is under
    /// a byte.
    fn filter_step(&self) -> usize {
        (self.bits_per_pixel() / 8).max(1)
    }
}

/// One pass of an image's rows: where it starts and how far it steps across
/// and down, its own width and height, and where its rows start in the
/// filtered stream. A plain image is one pass over the whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pass {
    pub x0: usize,
    pub y0: usize,
    pub dx: usize,
    pub dy: usize,
    pub width: usize,
    pub height: usize,
    pub start: usize,
}

/// The passes the header's rows come in, a pass of no pixels holding no bytes.
#[must_use]
pub fn passes(h: &Header) -> Vec<Pass> {
    let (w, hgt) = (h.width as usize, h.height as usize);
    if !h.interlaced {
        return vec![Pass { x0: 0, y0: 0, dx: 1, dy: 1, width: w, height: hgt, start: 0 }];
    }
    let mut out = Vec::with_capacity(7);
    let mut start = 0;
    for (x0, y0, dx, dy) in ADAM7 {
        let width = if w > x0 { (w - x0).div_ceil(dx) } else { 0 };
        let height = if hgt > y0 { (hgt - y0).div_ceil(dy) } else { 0 };
        out.push(Pass { x0, y0, dx, dy, width, height, start });
        if width > 0 {
            start += height * (1 + h.row_bytes(width));
        }
    }
    out
}

/// How many bytes the header's rows take in the filtered stream, pass by
/// pass, each row after its filter byte; none where they are more than a
/// `usize` counts. Where it is some, no count [`passes`] makes for the same
/// header is past what a `usize` holds.
fn filtered_len(h: &Header) -> Option<usize> {
    let (w, hgt) = (h.width as usize, h.height as usize);
    let plain = [(0, 0, 1, 1)];
    let steps: &[(usize, usize, usize, usize)] = if h.interlaced { &ADAM7 } else { &plain };
    steps.iter().try_fold(0usize, |sum, &(x0, y0, dx, dy)| {
        if w <= x0 || hgt <= y0 {
            return Some(sum);
        }
        let row = (w - x0).div_ceil(dx).checked_mul(h.bits_per_pixel())?.div_ceil(8).checked_add(1)?;
        sum.checked_add((hgt - y0).div_ceil(dy).checked_mul(row)?)
    })
}

/// The refusal of an image whose rows or pixels take more bytes than a
/// `usize` counts.
fn uncounted(h: &Header) -> String {
    format!("an image of {} by {} pixels at {} bits a pixel, which takes more bytes than can be counted", h.width, h.height, h.bits_per_pixel())
}

/// What the system refused the rows of pass `pass`, in words.
#[cold]
#[inline(never)]
fn rows_refused(pass: usize, refused: Refused) -> ReadError {
    ReadError::Refused { words: format!("the rows of pass {pass}: {refused}"), refused }
}

/// The rows of one pass as the stream holds them, each row's filter undone
/// against the row above, the first row's against a row of zeros: the samples
/// of every row, one after another.
fn unfilter(raw: &[u8], row_bytes: usize, step: usize, height: usize, pass: usize) -> Result<Vec<u8>, ReadError> {
    let mut out = crate::spill::zeroed(row_bytes * height).map_err(|refused| rows_refused(pass, refused))?;
    let zeros = crate::spill::zeroed(row_bytes).map_err(|refused| rows_refused(pass, refused))?;
    for y in 0..height {
        let line = &raw[y * (1 + row_bytes)..(y + 1) * (1 + row_bytes)];
        let (filter, cur) = (line[0], &line[1..]);
        if filter > 4 {
            return Err(ReadError::Invalid(format!("row {y} of pass {pass} has filter type {filter}, which PNG does not have")));
        }
        let (before, rest) = out.split_at_mut(y * row_bytes);
        let prior: &[u8] = if y == 0 { &zeros } else { &before[(y - 1) * row_bytes..] };
        let row = &mut rest[..row_bytes];
        match filter {
            0 => row.copy_from_slice(cur),
            1 => crate::png_simd::sub(row, cur, step),
            2 => crate::png_simd::up(row, cur, prior),
            3 => crate::png_simd::average(row, cur, prior, step),
            _ => crate::png_simd::paeth(row, cur, prior, step),
        }
    }
    Ok(out)
}

/// How a pixel's bytes trace back: the header's passes, the stream's symbols
/// as the inflate recorded them, how many bytes of the stream they took, and
/// where each IDAT chunk's data is in the file with its length.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trace {
    pub header: Header,
    pub passes: Vec<Pass>,
    pub symbols: Vec<u32>,
    pub consumed: usize,
    pub idat: Vec<(usize, usize)>,
}

/// The pixels of a PNG image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Channels a pixel is given: one for gray, two with alpha, three for
    /// red, green and blue, four with alpha; a palette image gets its colors.
    pub channels: u8,
    /// 8, or 16 where the file holds sixteen-bit samples, big-endian.
    pub bits: u8,
    /// The pixels, rows top first, `channels` samples each.
    pub pixels: Vec<u8>,
    /// How far the file runs: the end of its IEND chunk.
    pub read: usize,
    pub trace: Trace,
    /// How many frames an animated file announces; 0 for a still image.
    pub frames: u32,
}

/// The transparency a tRNS chunk gives: the alpha of each palette entry, or
/// the one sample value that is transparent.
enum Transparency<'a> {
    Palette(&'a [u8]),
    Gray(u16),
    Rgb([u16; 3]),
}

/// What the chunks before the image data say of the pixels: the palette and
/// the transparency.
struct Tables<'a> {
    plte: Option<&'a [u8]>,
    trns: Option<Transparency<'a>>,
}

impl Tables<'_> {
    fn read<'a>(h: &Header, found: &[Chunk<'a>]) -> Result<Tables<'a>, String> {
        let mut plte = None;
        let mut trns = None;
        for c in found {
            match &c.kind {
                b"PLTE" => {
                    if c.data.is_empty() || !c.data.len().is_multiple_of(3) || c.data.len() > 768 {
                        return Err(format!("a PLTE chunk of {} bytes, not 3 to 768 in threes", c.data.len()));
                    }
                    plte = Some(c.data);
                }
                b"tRNS" => {
                    trns = Some(match h.color {
                        0 => Transparency::Gray(u16_be(c.data, 0).ok_or_else(|| format!("a tRNS chunk of {} bytes where a gray image takes 2", c.data.len()))?),
                        2 => {
                            let (Some(r), Some(g), Some(b)) = (u16_be(c.data, 0), u16_be(c.data, 2), u16_be(c.data, 4)) else {
                                return Err(format!("a tRNS chunk of {} bytes where a color image takes 6", c.data.len()));
                            };
                            Transparency::Rgb([r, g, b])
                        }
                        3 => Transparency::Palette(c.data),
                        other => return Err(format!("a tRNS chunk under color type {other}, which has its own alpha")),
                    });
                }
                _ => {}
            }
        }
        if h.color == 3 && plte.is_none() {
            return Err("a palette image with no PLTE chunk".to_string());
        }
        Ok(Tables { plte, trns })
    }

    /// Channels a pixel is given, and bits a channel.
    fn output(&self, h: &Header) -> (usize, u8) {
        let alpha = usize::from(self.trns.is_some());
        let channels = match h.color {
            0 => 1 + alpha,
            2 | 3 => 3 + alpha,
            4 => 2,
            _ => 4,
        };
        (channels, if h.depth == 16 { 16 } else { 8 })
    }
}

/// A sample of `depth` bits at `index` in `row`, samples packed from the high
/// bits of each byte.
pub(crate) fn sample(row: &[u8], index: usize, depth: usize) -> u16 {
    match depth {
        16 => u16::from_be_bytes([row[2 * index], row[2 * index + 1]]),
        8 => u16::from(row[index]),
        _ => {
            let bit = index * depth;
            let shift = 8 - depth - bit % 8;
            u16::from((row[bit / 8] >> shift) & ((1u8 << depth) - 1))
        }
    }
}

/// `v`, a sample of `depth` bits under eight, scaled to eight.
fn scaled(v: u16, depth: usize) -> u8 {
    let max = (1u16 << depth) - 1;
    ((v * 255 + max / 2) / max) as u8
}

/// How the file's samples become the image's pixels: the header, the
/// palette and transparency, the image's width and the bytes a pixel is
/// given.
struct Expansion<'a> {
    h: &'a Header,
    tables: &'a Tables<'a>,
    width: usize,
    out_bpp: usize,
    /// A palette image's colors, its alpha beside them.
    palette: Option<Palette>,
}

impl Expansion<'_> {
    /// Writes the pixels of row `r` of `pass`, unfiltered as `row`, into
    /// `out` at their places in the image.
    fn place(&self, pass: &Pass, r: usize, row: &[u8], out: &mut [u8]) -> Result<(), String> {
        let depth = usize::from(self.h.depth);
        let channels = self.h.channels();
        let y = pass.y0 + r * pass.dy;
        // A row of eight-bit indexes whose pixels are next to each other in
        // the image, as every row of an image that is not interlaced is, is
        // made by the palette's table in one call.
        if let (Some(palette), 8, 1) = (&self.palette, depth, pass.dx) {
            let from = (y * self.width + pass.x0) * self.out_bpp;
            let indexes = &row[..pass.width];
            return palette.expand(indexes, &mut out[from..from + pass.width * self.out_bpp], self.out_bpp).map_err(|xi| {
                format!("a palette index of {} at pixel {}, {y} where the palette has {} entries", indexes[xi], pass.x0 + xi, palette.entries())
            });
        }
        for xi in 0..pass.width {
            let x = pass.x0 + xi * pass.dx;
            let dst = (y * self.width + x) * self.out_bpp;
            let pixel = &mut out[dst..dst + self.out_bpp];
            match self.h.color {
                3 => {
                    let index = usize::from(sample(row, xi, depth));
                    let plte = self.tables.plte.expect("a palette image has its PLTE chunk, as Tables::read requires");
                    let Some(color) = plte.get(3 * index..3 * index + 3) else {
                        return Err(format!("a palette index of {index} at pixel {x}, {y} where the palette has {} entries", plte.len() / 3));
                    };
                    pixel[..3].copy_from_slice(color);
                    if let Some(Transparency::Palette(alpha)) = &self.tables.trns {
                        pixel[3] = match alpha.get(index) {
                            Some(&a) => a,
                            None => 255,
                        };
                    }
                }
                _ => {
                    let mut raw = [0u16; 4];
                    for (c, slot) in raw.iter_mut().take(channels).enumerate() {
                        *slot = sample(row, xi * channels + c, depth);
                    }
                    for (c, &value) in raw.iter().take(channels).enumerate() {
                        match depth {
                            16 => pixel[2 * c..2 * c + 2].copy_from_slice(&value.to_be_bytes()),
                            8 => pixel[c] = value as u8,
                            _ => pixel[c] = scaled(value, depth),
                        }
                    }
                    let transparent = match &self.tables.trns {
                        Some(Transparency::Gray(v)) => raw[0] == *v,
                        Some(Transparency::Rgb(v)) => raw[..3] == v[..],
                        _ => continue,
                    };
                    let alpha = if transparent { 0u16 } else { u16::MAX };
                    if depth == 16 {
                        pixel[2 * channels..2 * channels + 2].copy_from_slice(&alpha.to_be_bytes());
                    } else {
                        pixel[channels] = (alpha >> 8) as u8;
                    }
                }
            }
        }
        Ok(())
    }
}

/// The frames the acTL chunk before the image data announces, summed over
/// the one such chunk a file has; 0 where there is none, a still image.
fn announced_frames(found: &[Chunk<'_>]) -> u32 {
    found.iter().take_while(|c| c.kind != *b"IDAT").filter(|c| c.kind == *b"acTL").take(1).filter_map(|c| u32_be(c.data, 0)).sum()
}

/// The byte of the file that byte `at` of the IDAT chunks' data, joined in
/// order, is: counted through each chunk's start in the file and its length,
/// the end of the last chunk's data where `at` is the end of the joined data.
fn file_byte(idat: &[(usize, usize)], at: usize) -> usize {
    let mut before = 0;
    for &(start, len) in idat {
        if at < before + len {
            return start + (at - before);
        }
        before += len;
    }
    idat.last().map_or(at, |&(start, len)| start + len + (at - before))
}

/// Why the image data did not inflate, at the byte of the file it stopped
/// on: what the system refused, where it refused memory, and the words of
/// the break in the stream otherwise.
#[cold]
#[inline(never)]
fn inflate_refused(mut e: inflate::InflateError, idat: &[(usize, usize)]) -> ReadError {
    e.at = file_byte(idat, e.at);
    let words = e.to_string();
    match e.refused {
        Some(refused) => ReadError::Refused { words: format!("the image data: {words}"), refused },
        None => ReadError::Invalid(format!("the image data does not inflate: {words}")),
    }
}

/// What the system refused the image's pixels, in words.
#[cold]
#[inline(never)]
fn pixels_refused(refused: Refused) -> ReadError {
    ReadError::Refused { words: format!("the image's pixels: {refused}"), refused }
}

/// A PNG's rows as the file packs them: the header, and each pass that holds
/// pixels with its rows one after another, their filters undone and their
/// filter bytes dropped, each taking [`Header::row_bytes`] of the pass's
/// width; with how they trace back to the file, how far the file runs,
/// whether a tRNS chunk makes a color or a palette entry transparent, and a
/// palette image's palette.
#[derive(Clone, Debug)]
pub struct PackedRows {
    pub header: Header,
    pub passes: Vec<(Pass, Vec<u8>)>,
    pub trace: Trace,
    pub read: usize,
    pub transparent: bool,
    /// Each entry's red, green, blue and alpha, the alpha the tRNS chunk
    /// gives it or 255 past the chunk's entries, with where the PLTE chunk's
    /// data is in the file; `None` for an image of direct colors.
    pub palette: Option<(Vec<[u8; 4]>, usize)>,
}

impl PackedRows {
    /// The image's rows top first as the file packs them, each
    /// [`Header::row_bytes`] of its width: the one pass's rows, or an
    /// interlaced image's passes woven together, each pixel's bits put at its
    /// place in its row.
    ///
    /// # Errors
    ///
    /// [`ReadError::Refused`] where the system refuses memory for the woven
    /// rows.
    pub fn rows(self) -> Result<Vec<u8>, ReadError> {
        PackedRows::woven(&self.header, self.passes)
    }

    /// The rows of an image whose header is `h` and whose passes hold
    /// `passes`, as [`Self::rows`] gives them.
    ///
    /// # Errors
    ///
    /// [`ReadError::Refused`] where the system refuses memory for the woven
    /// rows.
    pub fn woven(h: &Header, passes: Vec<(Pass, Vec<u8>)>) -> Result<Vec<u8>, ReadError> {
        if !h.interlaced {
            return Ok(passes.into_iter().next().map_or_else(Vec::new, |(_, rows)| rows));
        }
        let (width, bpp) = (h.width as usize, h.bits_per_pixel() as u64);
        let row_bits = (h.row_bytes(width) * 8) as u64;
        // The passes' rows hold every pixel's bits, so the woven rows take
        // no more bytes than were counted for them.
        let mut out = crate::spill::zeroed(h.row_bytes(width) * h.height as usize).map_err(pixels_refused)?;
        for (pass, rows) in &passes {
            let pass_bits = (h.row_bytes(pass.width) * 8) as u64;
            for r in 0..pass.height {
                let y = (pass.y0 + r * pass.dy) as u64;
                for xi in 0..pass.width {
                    let x = (pass.x0 + xi * pass.dx) as u64;
                    let (from, to) = (r as u64 * pass_bits + xi as u64 * bpp, y * row_bits + x * bpp);
                    if bpp.is_multiple_of(8) {
                        // A pixel of whole bytes moves as its bytes.
                        let (from, to, n) = ((from >> 3) as usize, (to >> 3) as usize, (bpp >> 3) as usize);
                        out[to..to + n].copy_from_slice(&rows[from..from + n]);
                    } else {
                        let value = crate::bits::atom_wide(rows, from, bpp as u32, crate::bits::BitOrder::High);
                        crate::bits::put_atom(&mut out, to, bpp as u32, crate::bits::BitOrder::High, value);
                    }
                }
            }
        }
        Ok(out)
    }
}

/// The rows of the PNG `file` as it packs them, for a reading of its
/// samples at their own depth.
///
/// # Errors
///
/// What `decode` refuses before it gives the pixels their colors: what
/// `chunks` refuses, a header PNG does not allow, image data that does not
/// inflate or holds other than the rows take, or a filter type PNG does not
/// have.
pub fn packed_rows(file: &[u8]) -> Result<PackedRows, ReadError> {
    let found = chunks(file)?;
    let first = found.first().ok_or_else(|| "no chunks".to_string())?;
    let h = Header::parse(first)?;
    rows_of(file, &found, h)
}

/// The rows of the PNG `file` as it packs them, as [`packed_rows`] gives
/// them, a palette image's indexes with its palette, or `None` for a gray
/// or color image a tRNS chunk makes partly transparent, which is read as
/// its colors; told from the chunks before any image data is inflated.
///
/// # Errors
///
/// What [`packed_rows`] refuses.
pub fn stored_rows(file: &[u8]) -> Result<Option<PackedRows>, ReadError> {
    let found = chunks(file)?;
    let first = found.first().ok_or_else(|| "no chunks".to_string())?;
    let h = Header::parse(first)?;
    if h.color != 3 && found.iter().any(|c| c.kind == *b"tRNS") {
        return Ok(None);
    }
    rows_of(file, &found, h).map(Some)
}

/// The rows of the PNG `file`, whose chunks are `found` and header `h`, as
/// [`packed_rows`] gives them.
fn rows_of(file: &[u8], found: &[Chunk<'_>], h: Header) -> Result<PackedRows, ReadError> {
    let tables = Tables::read(&h, found)?;
    let palette = match (h.color, tables.plte) {
        (3, Some(plte)) => {
            let alpha = |i: usize| match &tables.trns {
                Some(Transparency::Palette(alpha)) => match alpha.get(i) {
                    Some(&a) => a,
                    None => 255,
                },
                _ => 255,
            };
            let entries = plte.as_chunks::<3>().0.iter().enumerate().map(|(i, &[r, g, b])| [r, g, b, alpha(i)]).collect();
            let at = found.iter().find(|c| c.kind == *b"PLTE").expect("the PLTE chunk the tables read").at;
            Some((entries, at))
        }
        _ => None,
    };
    let idat: Vec<(usize, usize)> = found.iter().filter(|c| c.kind == *b"IDAT").map(|c| (c.at, c.data.len())).collect();
    if idat.is_empty() {
        return Err(ReadError::Invalid("no IDAT chunk".to_string()));
    }
    let mut stream = Vec::with_capacity(idat.iter().map(|&(_, len)| len).sum());
    for &(at, len) in &idat {
        stream.extend_from_slice(&file[at..at + len]);
    }
    let wanted = filtered_len(&h).ok_or_else(|| uncounted(&h))?;
    let inflated = inflate::zlib_stated(&stream, wanted).map_err(|e| inflate_refused(e, &idat))?;
    if inflated.bytes.len() != wanted {
        return Err(ReadError::Invalid(format!("the rows take {wanted} bytes and the image data holds {}", inflated.bytes.len())));
    }
    let every = passes(&h);
    let mut out = Vec::new();
    for (k, pass) in every.iter().enumerate() {
        if pass.width == 0 || pass.height == 0 {
            continue;
        }
        let row_bytes = h.row_bytes(pass.width);
        let raw = &inflated.bytes[pass.start..pass.start + pass.height * (1 + row_bytes)];
        out.push((*pass, unfilter(raw, row_bytes, h.filter_step(), pass.height, k)?));
    }
    let read = found.last().map_or(file.len(), |c| c.at + c.data.len() + 4);
    let transparent = found.iter().any(|c| c.kind == *b"tRNS");
    let trace = Trace { header: h, passes: every, symbols: inflated.symbols, consumed: inflated.consumed, idat };
    Ok(PackedRows { header: h, passes: out, trace, read, transparent, palette })
}

/// The pixels of the PNG `file`, with how they trace back to it.
///
/// # Errors
///
/// [`ReadError::Refused`] where the system refuses memory for the image
/// data's bytes, the rows or the pixels. [`ReadError::Invalid`] for what
/// [`chunks`] refuses; a header PNG does not allow, or one whose rows or
/// pixels take more bytes than can be counted; a palette image with no
/// palette, or a palette or transparency chunk of the wrong size; image data
/// that does not inflate, at the byte of the file it stops on, or that holds
/// other than the rows take; a filter type PNG does not have; a palette index
/// past the palette.
pub fn decode(file: &[u8]) -> Result<Image, ReadError> {
    let found = chunks(file)?;
    let first = found.first().ok_or_else(|| "no chunks".to_string())?;
    let h = Header::parse(first)?;
    let tables = Tables::read(&h, &found)?;
    let idat: Vec<(usize, usize)> = found.iter().filter(|c| c.kind == *b"IDAT").map(|c| (c.at, c.data.len())).collect();
    if idat.is_empty() {
        return Err(ReadError::Invalid("no IDAT chunk".to_string()));
    }
    let mut stream = Vec::with_capacity(idat.iter().map(|&(_, len)| len).sum());
    for &(at, len) in &idat {
        stream.extend_from_slice(&file[at..at + len]);
    }
    let wanted = filtered_len(&h).ok_or_else(|| uncounted(&h))?;
    let passes = passes(&h);
    let inflated = inflate::zlib_stated(&stream, wanted).map_err(|e| inflate_refused(e, &idat))?;
    if inflated.bytes.len() != wanted {
        return Err(ReadError::Invalid(format!("the rows take {wanted} bytes and the image data holds {}", inflated.bytes.len())));
    }
    let (channels, bits) = tables.output(&h);
    let out_bpp = channels * usize::from(bits / 8);
    let (width, height) = (h.width as usize, h.height as usize);
    let pixels_len = width.checked_mul(height).and_then(|count| count.checked_mul(out_bpp)).ok_or_else(|| uncounted(&h))?;
    let mut pixels = crate::spill::zeroed(pixels_len).map_err(pixels_refused)?;
    // A palette image's colors as one table, each entry's alpha the tRNS
    // chunk's for it and 255 past it, where it has one; a pixel without
    // alpha takes the first three bytes of its entry.
    let palette = tables.plte.filter(|_| h.color == 3).map(|plte| {
        Palette::new(plte, |i| match &tables.trns {
            Some(Transparency::Palette(alpha)) => match alpha.get(i) {
                Some(&a) => a,
                None => 255,
            },
            _ => 255,
        })
    });
    let expansion = Expansion { h: &h, tables: &tables, width, out_bpp, palette };
    for (k, pass) in passes.iter().enumerate() {
        if pass.width == 0 || pass.height == 0 {
            continue;
        }
        let row_bytes = h.row_bytes(pass.width);
        let raw = &inflated.bytes[pass.start..pass.start + pass.height * (1 + row_bytes)];
        let rows = unfilter(raw, row_bytes, h.filter_step(), pass.height, k)?;
        for r in 0..pass.height {
            expansion.place(pass, r, &rows[r * row_bytes..(r + 1) * row_bytes], &mut pixels)?;
        }
    }
    let end = found.last().map_or(file.len(), |c| c.at + c.data.len() + 4);
    Ok(Image {
        width: h.width,
        height: h.height,
        channels: channels as u8,
        bits,
        pixels,
        read: end,
        trace: Trace { header: h, passes, symbols: inflated.symbols, consumed: inflated.consumed, idat },
        frames: announced_frames(&found),
    })
}

/// Whether `bytes`, a file or its first bytes, open an animated PNG: a PNG
/// with an acTL chunk before its image data, as far as the bytes reach.
#[must_use]
pub fn is_apng(bytes: &[u8]) -> bool {
    if !is_png(bytes) {
        return false;
    }
    let mut at = SIGNATURE.len();
    while let (Some(len), Some(kind)) = (u32_be(bytes, at), bytes.get(at + 4..at + 8)) {
        match kind {
            b"acTL" => return true,
            b"IDAT" | b"IEND" => return false,
            _ => at += 12 + len as usize,
        }
    }
    false
}

/// A CRC-closed chunk of type `kind` holding `data`.
fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 12);
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = inflate::crc32(&out[4..]);
    out.extend_from_slice(&crc.to_be_bytes());
    out
}

/// One frame of an animated PNG being gathered: its control chunk and the
/// image data chunks after it.
struct Frame<'a> {
    control: &'a [u8],
    data: Vec<&'a [u8]>,
}

/// The frames of the animated PNG `b` as members: each a PNG of its own,
/// named by its number from 1, with the frame's place, size, delay and the
/// disposal and blending the animation asks for as fields. The default image
/// is the first frame where its control chunk comes before the image data,
/// and no frame otherwise.
///
/// # Errors
///
/// What [`chunks`] refuses, a header PNG does not allow, no acTL chunk, or
/// frame data before any frame control chunk.
pub fn frames(b: &[u8]) -> Result<Opened, String> {
    let found = chunks(b)?;
    let first = found.first().ok_or_else(|| "no chunks".to_string())?;
    Header::parse(first)?;
    let announced = found.iter().find(|c| c.kind == *b"acTL").and_then(|c| u32_be(c.data, 0)).ok_or_else(|| "no acTL chunk".to_string())?;
    let mut opened = Opened { kind: "apng", ..Opened::default() };
    let mut gathered: Vec<Frame<'_>> = Vec::new();
    let mut carried: Vec<Vec<u8>> = Vec::new();
    let idat_first = found.iter().position(|c| c.kind == *b"IDAT");
    let fctl_first = found.iter().position(|c| c.kind == *b"fcTL");
    // The image data is a frame only where a control chunk comes before it;
    // otherwise it is the default image alone.
    let data_is_a_frame = matches!((idat_first, fctl_first), (Some(i), Some(f)) if f < i);
    for c in &found {
        match &c.kind {
            b"PLTE" | b"tRNS" | b"gAMA" | b"cHRM" | b"sRGB" | b"iCCP" | b"sBIT" => carried.push(chunk(&c.kind, c.data)),
            b"fcTL" => gathered.push(Frame { control: c.data, data: Vec::new() }),
            b"IDAT" if data_is_a_frame => {
                if let Some(frame) = gathered.first_mut() {
                    frame.data.push(c.data);
                }
            }
            b"fdAT" => match gathered.last_mut() {
                Some(frame) => frame.data.push(c.data.get(4..).ok_or_else(|| format!("an fdAT chunk of {} bytes at byte {}, short of its sequence number", c.data.len(), c.at))?),
                None => return Err(format!("an fdAT chunk at byte {} before any fcTL chunk", c.at)),
            },
            _ => {}
        }
    }
    if gathered.len() as u32 != announced {
        opened.errors.push(format!("acTL announces {announced} frames and the file holds {}", gathered.len()));
    }
    for (k, frame) in gathered.iter().enumerate() {
        let number = k + 1;
        let (Some(width), Some(height), Some(x), Some(y), Some(num), Some(den)) =
            (u32_be(frame.control, 4), u32_be(frame.control, 8), u32_be(frame.control, 12), u32_be(frame.control, 16), u16_be(frame.control, 20), u16_be(frame.control, 22))
        else {
            opened.errors.push(format!("{number}: an fcTL chunk of {} bytes, short of 26", frame.control.len()));
            continue;
        };
        if frame.data.is_empty() {
            opened.errors.push(format!("{number}: a frame with no image data"));
            continue;
        }
        let mut ihdr = first.data.to_vec();
        ihdr[..4].copy_from_slice(&width.to_be_bytes());
        ihdr[4..8].copy_from_slice(&height.to_be_bytes());
        let mut bytes = SIGNATURE.to_vec();
        bytes.extend(chunk(b"IHDR", &ihdr));
        for c in &carried {
            bytes.extend_from_slice(c);
        }
        for data in &frame.data {
            bytes.extend(chunk(b"IDAT", data));
        }
        bytes.extend(chunk(b"IEND", &[]));
        let dispose = match frame.control.get(24) {
            Some(1) => "background",
            Some(2) => "previous",
            _ => "none",
        };
        let blend = if frame.control.get(25) == Some(&1) { "over" } else { "source" };
        let delay = f64::from(num) / f64::from(if den == 0 { 100 } else { den });
        let fields = vec![
            Field::int("frame", number as u64),
            Field::int("width", u64::from(width)),
            Field::int("height", u64::from(height)),
            Field::int("x_offset", u64::from(x)),
            Field::int("y_offset", u64::from(y)),
            Field::num("delay", delay, 3),
            Field::text("dispose", dispose),
            Field::text("blend", blend),
        ];
        opened.members.push(Member { path: number.to_string(), bytes: bytes.into(), fields });
    }
    Ok(opened)
}

#[cfg(test)]
pub(crate) mod build {
    //! PNG files built in memory for tests, their image data in stored
    //! deflate blocks.

    use super::SIGNATURE;
    use crate::inflate::{adler32, crc32};

    /// A CRC-closed chunk.
    pub(crate) fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&crc32(&out[4..]).to_be_bytes());
        out
    }

    /// A zlib stream of `data` in stored blocks.
    pub(crate) fn zlib_stored(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0x78, 0x01];
        if data.is_empty() {
            out.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
        }
        let mut blocks = data.chunks(65_535).peekable();
        while let Some(block) = blocks.next() {
            out.push(u8::from(blocks.peek().is_none()));
            out.extend_from_slice(&(block.len() as u16).to_le_bytes());
            out.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
            out.extend_from_slice(block);
        }
        out.extend_from_slice(&adler32(data).to_be_bytes());
        out
    }

    /// The IHDR data for an image.
    pub(crate) fn ihdr(width: u32, height: u32, depth: u8, color: u8, interlaced: bool) -> [u8; 13] {
        let mut out = [0u8; 13];
        out[..4].copy_from_slice(&width.to_be_bytes());
        out[4..8].copy_from_slice(&height.to_be_bytes());
        out[8] = depth;
        out[9] = color;
        out[12] = u8::from(interlaced);
        out
    }

    /// A PNG of `filtered`, the rows as the stream holds them with their
    /// filter bytes, under one header, with the chunks `extra` between the
    /// header and the image data, the stream split into IDAT chunks of
    /// `split` bytes.
    pub(crate) fn png(header: [u8; 13], extra: &[Vec<u8>], filtered: &[u8], split: usize) -> Vec<u8> {
        let mut out = SIGNATURE.to_vec();
        out.extend(chunk(b"IHDR", &header));
        for c in extra {
            out.extend_from_slice(c);
        }
        let stream = zlib_stored(filtered);
        for part in stream.chunks(split.max(1)) {
            out.extend(chunk(b"IDAT", part));
        }
        out.extend(chunk(b"IEND", &[]));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::build::{chunk, ihdr, png, zlib_stored};
    use super::*;

    /// The words of a refusal for what the bytes are, which no memory
    /// refused is taken for.
    fn words(error: ReadError) -> String {
        match error {
            ReadError::Invalid(words) => words,
            refused => panic!("refused for memory where the bytes' words were due: {refused}"),
        }
    }

    #[test]
    fn rows_that_take_more_bytes_than_can_be_counted_are_refused_with_words() {
        // The widest and tallest image PNG allows, at 64 bits a pixel.
        let widest = png(ihdr(0x7FFF_FFFF, 0x7FFF_FFFF, 16, 6, false), &[], &[0], 64);
        assert_eq!(
            words(decode(&widest).expect_err("more bytes than are counted")),
            "an image of 2147483647 by 2147483647 pixels at 64 bits a pixel, which takes more bytes than can be counted"
        );
    }

    #[test]
    fn rows_whose_count_would_wrap_to_the_length_of_the_data_are_refused_with_words() {
        // A width and a height whose rows' bytes, counted in 64 bits and let
        // wrap, come to 1412, which is what this file's image data holds.
        let (width, height) = (1_078_857_907u32, 2_137_300_004u32);
        assert_eq!((u128::from(height) * (1 + 8 * u128::from(width))) % (1u128 << 64), 1412);
        let chosen = png(ihdr(width, height, 16, 6, false), &[], &[0; 1412], 64);
        assert_eq!(
            words(decode(&chosen).expect_err("more bytes than are counted")),
            "an image of 1078857907 by 2137300004 pixels at 64 bits a pixel, which takes more bytes than can be counted"
        );
    }

    #[test]
    fn rows_are_unfiltered_and_a_palette_is_expanded() {
        // Two rows of two RGB pixels: the first row plain, the second with
        // the sub filter, so its bytes are differences from the pixel left.
        let filtered = [0u8, 10, 20, 30, 40, 50, 60, 1, 1, 2, 3, 1, 1, 1];
        let file = png(ihdr(2, 2, 8, 2, false), &[], &filtered, 7);
        let image = decode(&file).expect("reads");
        assert_eq!((image.width, image.height, image.channels, image.bits), (2, 2, 3, 8));
        assert_eq!(image.pixels, [10, 20, 30, 40, 50, 60, 1, 2, 3, 2, 3, 4]);
        assert_eq!(image.read, file.len());
        assert_eq!(image.trace.idat.len(), 4, "the stream was split into four chunks");
        assert_eq!(image.frames, 0);
        // A 2-bit palette image of four pixels in one byte, the second entry
        // transparent, each pixel its color with its alpha.
        let plte = chunk(b"PLTE", &[255, 0, 0, 0, 255, 0, 0, 0, 255, 9, 9, 9]);
        let trns = chunk(b"tRNS", &[255, 0]);
        let file = png(ihdr(4, 1, 2, 3, false), &[plte, trns], &[0, 0b0001_1011], 64);
        let image = decode(&file).expect("reads");
        assert_eq!((image.channels, image.bits), (4, 8));
        assert_eq!(image.pixels, [255, 0, 0, 255, 0, 255, 0, 0, 0, 0, 255, 255, 9, 9, 9, 255]);
        // Gray at four bits scales to eight; the up and average filters.
        let filtered = [0u8, 0x0F, 2, 0x10, 3, 0x10];
        let file = png(ihdr(2, 3, 4, 0, false), &[], &filtered, 64);
        let image = decode(&file).expect("reads");
        assert_eq!((image.channels, image.bits), (1, 8));
        assert_eq!(image.pixels, [0, 255, 17, 255, 17, 255]);
    }

    #[test]
    fn an_interlaced_image_reads_as_the_plain_one_and_sixteen_bits_stay_big_endian() {
        // A 5 by 5 gray image whose pixel at (x, y) is 10 x + y, written
        // plain and as its seven passes, each row unfiltered.
        let value = |x: usize, y: usize| (10 * x + y) as u8;
        let mut plain = Vec::new();
        for y in 0..5 {
            plain.push(0);
            plain.extend((0..5).map(|x| value(x, y)));
        }
        let h = Header { width: 5, height: 5, depth: 8, color: 0, interlaced: true };
        let mut woven = Vec::new();
        for pass in passes(&h) {
            if pass.width == 0 {
                continue;
            }
            for r in 0..pass.height {
                woven.push(0);
                woven.extend((0..pass.width).map(|xi| value(pass.x0 + xi * pass.dx, pass.y0 + r * pass.dy)));
            }
        }
        let flat = decode(&png(ihdr(5, 5, 8, 0, false), &[], &plain, 1000)).expect("reads");
        let laced = decode(&png(ihdr(5, 5, 8, 0, true), &[], &woven, 1000)).expect("reads");
        assert_eq!(flat.pixels, laced.pixels);
        assert_eq!(laced.pixels[5 * 2 + 3], 32);
        assert_eq!(laced.trace.passes.len(), 7);
        assert_eq!(laced.trace.passes[6].start, woven.len() - 2 * (1 + 5), "the last pass holds the two odd rows");
        // Sixteen-bit red, green and blue with a transparent color.
        let trns = chunk(b"tRNS", &[0, 1, 0, 2, 0, 3]);
        let filtered = [0u8, 0, 1, 0, 2, 0, 3, 0xAB, 0xCD, 0, 0, 0xFF, 0xFF];
        let image = decode(&png(ihdr(2, 1, 16, 2, false), &[trns], &filtered, 1000)).expect("reads");
        assert_eq!((image.channels, image.bits), (4, 16));
        assert_eq!(image.pixels, [0, 1, 0, 2, 0, 3, 0, 0, 0xAB, 0xCD, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]);
    }

    #[test]
    fn a_broken_file_is_refused_by_chunk_and_byte() {
        let filtered = [0u8, 7];
        let file = png(ihdr(1, 1, 8, 0, false), &[], &filtered, 1000);
        let mut bad_crc = file.clone();
        let last = bad_crc.len() - 1;
        bad_crc[last - 20] ^= 1;
        let refusal = words(decode(&bad_crc).expect_err("a wrong CRC"));
        assert!(refusal.starts_with("the IDAT chunk at byte 33 has a CRC of "), "{refusal}");
        let cut = &file[..file.len() - 20];
        assert_eq!(words(decode(cut).expect_err("cut")), format!("the file ends at byte {} inside the IDAT chunk's 13 bytes of data", cut.len()));
        assert_eq!(words(decode(b"GIF89a").expect_err("no signature")), "no PNG signature");
        let mut depth = file.clone();
        depth[24] = 3;
        let fixed = inflate::crc32(&depth[12..29]).to_be_bytes();
        depth[29..33].copy_from_slice(&fixed);
        assert_eq!(words(decode(&depth).expect_err("a depth of 3")), "a depth of 3 bits under color type 0, which PNG does not allow");
        let short = png(ihdr(2, 2, 8, 0, false), &[], &[0, 1, 2], 1000);
        assert_eq!(words(decode(&short).expect_err("short rows")), "the rows take 6 bytes and the image data holds 3");
        let filter = png(ihdr(1, 1, 8, 0, false), &[], &[5, 7], 1000);
        assert_eq!(words(decode(&filter).expect_err("filter 5")), "row 0 of pass 0 has filter type 5, which PNG does not have");
        let no_plte = png(ihdr(1, 1, 8, 3, false), &[], &[0, 0], 1000);
        assert_eq!(words(decode(&no_plte).expect_err("no palette")), "a palette image with no PLTE chunk");
        let past = png(ihdr(1, 1, 8, 3, false), &[chunk(b"PLTE", &[1, 2, 3])], &[0, 4], 1000);
        assert_eq!(words(decode(&past).expect_err("index 4")), "a palette index of 4 at pixel 0, 0 where the palette has 1 entries");
    }

    #[test]
    fn image_data_that_does_not_inflate_is_refused_at_its_byte_of_the_file() {
        // The image data in IDAT chunks of one byte each, its zlib header's
        // check broken in its second byte: the first IDAT chunk is at byte 33
        // and holds byte 41, the second is at byte 46 and holds byte 54,
        // which is where the inflate stops.
        let mut stream = zlib_stored(&[0, 7]);
        stream[1] = 0x02;
        let mut file = SIGNATURE.to_vec();
        file.extend(chunk(b"IHDR", &ihdr(1, 1, 8, 0, false)));
        for part in stream.chunks(1) {
            file.extend(chunk(b"IDAT", part));
        }
        file.extend(chunk(b"IEND", &[]));
        assert_eq!(file[54], 0x02);
        assert_eq!(words(decode(&file).expect_err("a broken check")), "the image data does not inflate: a zlib header whose check fails at byte 54");
        // The byte past the joined data's end is the byte past the last
        // chunk's data.
        assert_eq!(file_byte(&[(41, 1), (54, 1), (67, 0), (79, 2)], 4), 81);
        assert_eq!(file_byte(&[(41, 1), (54, 1), (67, 0), (79, 2)], 2), 79);
    }

    #[test]
    fn rows_and_pixels_the_system_refuses_memory_for_are_refused_with_words() {
        // Two rows of two RGB pixels, the second row under the sub filter:
        // twelve bytes of pixels, and twelve of rows in the one pass, each
        // refused where the system gives no more than eleven bytes, and the
        // pixels made once it gives them.
        let filtered = [0u8, 10, 20, 30, 40, 50, 60, 1, 1, 2, 3, 1, 1, 1];
        let file = png(ihdr(2, 2, 8, 2, false), &[], &filtered, 64);
        let ceiling = crate::spill::Ceiling::at(11);
        let pixels = decode(&file);
        let rows = unfilter(&filtered, 6, 3, 2, 0);
        drop(ceiling);
        let twelve = Refused::Memory { bytes: 12 };
        match pixels {
            Ok(image) => panic!("{} bytes of pixels made past what the system gives", image.pixels.len()),
            Err(why) => assert_eq!(why, ReadError::Refused { refused: twelve.clone(), words: "the image's pixels: the system refused 12 bytes of memory".to_string() }),
        }
        match rows {
            Ok(rows) => panic!("{} bytes of rows made past what the system gives", rows.len()),
            Err(why) => assert_eq!(why, ReadError::Refused { refused: twelve, words: "the rows of pass 0: the system refused 12 bytes of memory".to_string() }),
        }
        match decode(&file) {
            Ok(image) => assert_eq!(image.pixels, [10, 20, 30, 40, 50, 60, 1, 2, 3, 2, 3, 4]),
            Err(why) => panic!("{why}"),
        }
    }

    #[test]
    fn a_reading_through_the_png_lens_says_what_the_system_refused() {
        // The image of the test above, read through the lens under the same
        // ceiling: the lens's error carries the decoder's words of what the
        // system refused, the rows the lens hands over as stored.
        let filtered = [0u8, 10, 20, 30, 40, 50, 60, 1, 1, 2, 3, 1, 1, 1];
        let file = png(ihdr(2, 2, 8, 2, false), &[], &filtered, 64);
        let lens = crate::lens::parse("png").expect("parses");
        let ceiling = crate::spill::Ceiling::at(11);
        let read = crate::lens::read(&file, &lens);
        drop(ceiling);
        match read {
            Ok(reading) => panic!("{} bytes read past what the system gives", reading.bytes.len()),
            Err(why) => assert!(why.to_string().contains("the rows of pass 0: the system refused 12 bytes of memory"), "{why}"),
        }
    }

    #[test]
    fn an_animated_file_is_its_frames_each_a_png() {
        let mut file = SIGNATURE.to_vec();
        file.extend(chunk(b"IHDR", &ihdr(2, 1, 8, 0, false)));
        file.extend(chunk(b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]));
        let mut control = vec![0u8; 26];
        control[4..8].copy_from_slice(&2u32.to_be_bytes());
        control[8..12].copy_from_slice(&1u32.to_be_bytes());
        control[20..24].copy_from_slice(&[0, 1, 0, 10]);
        file.extend(chunk(b"fcTL", &control));
        file.extend(chunk(b"IDAT", &zlib_stored(&[0, 1, 2])));
        control[..4].copy_from_slice(&1u32.to_be_bytes());
        control[4..8].copy_from_slice(&1u32.to_be_bytes());
        control[12..16].copy_from_slice(&1u32.to_be_bytes());
        control[24] = 1;
        control[25] = 1;
        file.extend(chunk(b"fcTL", &control));
        let mut fdat = 2u32.to_be_bytes().to_vec();
        fdat.extend(zlib_stored(&[0, 9]));
        file.extend(chunk(b"fdAT", &fdat));
        file.extend(chunk(b"IEND", &[]));
        assert!(is_apng(&file) && !is_apng(&png(ihdr(1, 1, 8, 0, false), &[], &[0, 7], 1000)));
        assert!(is_apng(&file[..41]), "the first bytes of the file, through the acTL chunk's type, say so");
        assert!(!is_apng(&file[..40]), "cut inside the acTL chunk's type, the bytes do not say so");
        let opened = frames(&file).expect("opens");
        assert_eq!(opened.kind, "apng");
        assert!(opened.errors.is_empty(), "{:?}", opened.errors);
        assert_eq!(opened.members.iter().map(|m| m.path.as_str()).collect::<Vec<_>>(), ["1", "2"]);
        let first = decode(&opened.members[0].bytes).expect("the first frame reads");
        assert_eq!((first.width, first.height, first.pixels.as_slice()), (2, 1, &[1u8, 2][..]));
        let second = decode(&opened.members[1].bytes).expect("the second frame reads");
        assert_eq!((second.width, second.height, second.pixels.as_slice()), (1, 1, &[9u8][..]));
        let shown: Vec<String> = opened.members[1].fields.iter().map(Field::shown).collect();
        assert_eq!(shown, ["frame=2", "width=1", "height=1", "x_offset=1", "y_offset=0", "delay=0.1", "dispose=background", "blend=over"]);
        assert_eq!(decode(&file).expect("the default image reads").frames, 2);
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

    /// Every PNG of the corpus, the file-type fixtures, small's files and the
    /// whole of PngSuite, decodes as Pillow decodes it: the same size and
    /// rows, a palette as its colors, a transparent color as alpha, a
    /// sixteen-bit gray image kept at sixteen bits and every other
    /// sixteen-bit image by its high bytes, which are all Pillow keeps; and
    /// every file Pillow or the chunk checksums refuse is refused.
    #[test]
    fn every_corpus_png_decodes_as_pillow_decodes_it() {
        let mut files: Vec<(&str, std::path::PathBuf)> = Vec::new();
        for (source, under) in [("file-type", "fixture"), ("small", ""), ("pngsuite", "")] {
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
            if !is_png(&bytes) {
                continue;
            }
            let name = path.file_name().expect("a file name").to_string_lossy().into_owned();
            let dump_path = corpus_dir().join("oracle").join(source).join(format!("{name}.dump"));
            let dump = std::fs::read_to_string(&dump_path).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", dump_path.display()));
            let mut lines = dump.lines();
            let head = lines.next().unwrap_or_else(|| panic!("{name}: an empty dump"));
            let decoded = decode(&bytes);
            if let Some(why) = head.strip_prefix("error\t") {
                assert!(decoded.is_err(), "{name}: the oracle refuses it ({why}) and TREX reads it");
                refused += 1;
                continue;
            }
            let image = decoded.unwrap_or_else(|e| panic!("{name}: {e}, where Pillow reads it"));
            let field = |key: &str| {
                head.split('\t').find_map(|part| part.strip_prefix(key).and_then(|rest| rest.strip_prefix('='))).unwrap_or_else(|| panic!("{name}: no {key} in the dump's first line"))
            };
            let (width, height, mode) = (field("width").parse::<u32>().expect("a width"), field("height").parse::<u32>().expect("a height"), field("mode"));
            let frames = field("frames").parse::<u32>().expect("a frame count");
            assert_eq!((image.width, image.height), (width, height), "{name}: the size");
            assert_eq!(image.frames.max(1), frames, "{name}: the frames");
            let bands = match mode {
                "L" | "I;16" => 1,
                "LA" => 2,
                "RGB" => 3,
                "RGBA" => 4,
                other => panic!("{name}: a mode of {other}"),
            };
            let rows: Vec<&str> = lines.filter_map(|l| l.strip_prefix("row\t")).collect();
            assert_eq!(rows.len(), height as usize, "{name}: the rows");
            let channels = usize::from(image.channels);
            let row_len = width as usize * channels * usize::from(image.bits / 8);
            for (y, row_hex) in rows.iter().enumerate() {
                let row = &image.pixels[y * row_len..(y + 1) * row_len];
                // What Pillow kept of each pixel: a sixteen-bit gray image's
                // first channel whole; a sixteen-bit gray image with alpha
                // as red, green, blue and alpha, the gray's high byte three
                // times; every other sixteen-bit image's high bytes; and
                // every byte of an eight-bit image.
                let kept: Vec<u8> = match (mode, image.bits, channels) {
                    ("I;16", _, _) => row.chunks_exact(channels * 2).flat_map(|px| px[..2].to_vec()).collect(),
                    (_, 16, 2) if bands == 4 => row.as_chunks::<4>().0.iter().flat_map(|px| [px[0], px[0], px[0], px[2]]).collect(),
                    // A sixteen-bit color image's transparent color: Pillow
                    // keeps the colors alone, so the alpha is compared with
                    // nothing.
                    (_, 16, 4) if bands == 3 => row.as_chunks::<8>().0.iter().flat_map(|px| [px[0], px[2], px[4]]).collect(),
                    (_, 16, _) => {
                        assert_eq!(channels, bands, "{name}: the channels");
                        row.as_chunks::<2>().0.iter().map(|s| s[0]).collect()
                    }
                    _ => {
                        assert_eq!(channels, bands, "{name}: the channels");
                        row.to_vec()
                    }
                };
                assert_eq!(hex(&kept), *row_hex, "{name}: row {y}");
            }
            read += 1;
        }
        // 166 read and 10 refused today: PngSuite's 170 files with a PNG
        // signature, four file-type fixtures and small's two files, less
        // the eight broken PngSuite files, the corrupt fixture and the cut
        // file.
        assert!(read >= 166 && refused >= 10, "{read} read and {refused} refused");
    }
}

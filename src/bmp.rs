//! A BMP image read as its pixels: rows top first, each pixel red, green,
//! blue and alpha where the file has one, at eight bits a channel, whatever
//! the file stored, 24- or 32-bit rows, 16-bit words, palette indexes of one,
//! two, four or eight bits, or RLE runs, with the 4-byte row padding dropped;
//! and where each pixel's bytes came from among the file's.
//!
//! ```
//! let mut file = b"BM".to_vec();
//! file.extend_from_slice(&62u32.to_le_bytes());
//! file.extend_from_slice(&[0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0]);
//! file.extend_from_slice(&1i32.to_le_bytes());
//! file.extend_from_slice(&2i32.to_le_bytes());
//! file.extend_from_slice(&[1, 0, 24, 0]);
//! file.extend_from_slice(&[0; 24]);
//! file.extend_from_slice(&[0, 0, 255, 0, 255, 0, 0, 0]);
//! let image = trex::bmp::decode(&file).expect("reads");
//! assert_eq!((image.width, image.height, image.channels), (1, 2, 3));
//! assert_eq!(image.pixels, [0, 0, 255, 255, 0, 0], "the top row first, red before blue");
//! ```

/// A stretch of pixels made alike: where it starts among the bytes made and
/// among the bytes read, how many units it holds, and each unit's bytes made
/// and read. A unit is one pixel of a direct row, the pixels one byte of
/// indexes holds, or the pixels one RLE code makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stretch {
    pub made: usize,
    pub read: usize,
    pub count: usize,
    pub made_len: usize,
    pub read_len: usize,
}

/// The pixels of a BMP image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Three for red, green and blue; four with alpha.
    pub channels: u8,
    /// The pixels, rows top first, `channels` bytes each.
    pub pixels: Vec<u8>,
    /// Where each pixel's bytes came from, in the order of `pixels`.
    pub stretches: Vec<Stretch>,
    /// How far the file runs: the size its header gives, or the input's end
    /// where it says further.
    pub read: usize,
}

fn u16_le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*b.get(at..)?.first_chunk::<2>()?))
}

fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

/// A channel's value under `mask`, scaled to eight bits.
fn channel(word: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let value = (word & mask) >> mask.trailing_zeros();
    match mask.count_ones() {
        8 => value as u8,
        wide if wide > 8 => (value >> (wide - 8)) as u8,
        narrow => {
            let max = (1u32 << narrow) - 1;
            ((value * 255 + max / 2) / max) as u8
        }
    }
}

/// The file bytes a run of pixels is read from: where they start and how
/// many there are.
#[derive(Clone, Copy)]
struct Code {
    at: usize,
    len: usize,
}

/// What the headers say of the pixels.
struct Layout<'a> {
    bytes: &'a [u8],
    offset: usize,
    width: usize,
    height: usize,
    top_down: bool,
    bits: usize,
    channels: usize,
    masks: [u32; 4],
    /// Each palette entry as red, green and blue.
    palette: Vec<[u8; 3]>,
}

impl Layout<'_> {
    /// The output row a stored row is: stored rows run bottom up unless the
    /// height is negative.
    fn row_out(&self, stored: usize) -> usize {
        if self.top_down { stored } else { self.height - 1 - stored }
    }

    /// Where pixel `x` of stored row `stored` starts among the bytes made.
    fn made_at(&self, stored: usize, x: usize) -> usize {
        (self.row_out(stored) * self.width + x) * self.channels
    }

    /// The color of palette entry `index`, read at `at`.
    fn color(&self, index: usize, at: usize) -> Result<[u8; 3], String> {
        self.palette
            .get(index)
            .copied()
            .ok_or_else(|| format!("an index of {index} past the palette's {} entries at {at}", self.palette.len()))
    }

    /// Writes `n` pixels of `color` at `x` of stored row `stored`, read from
    /// the bytes of `code`.
    fn paint(&self, out: &mut Image, stored: usize, x: usize, n: usize, color: [u8; 3], code: Code) -> Result<(), String> {
        if n == 0 {
            return Ok(());
        }
        if x + n > self.width {
            return Err(format!("a run of {n} pixels past the row's end at {}", code.at));
        }
        let made = self.made_at(stored, x);
        for k in 0..n {
            out.pixels[made + 3 * k..made + 3 * k + 3].copy_from_slice(&color);
        }
        out.stretches.push(Stretch { made, read: code.at, count: 1, made_len: 3 * n, read_len: code.len });
        Ok(())
    }

    /// Writes the pixels the RLE data leaves unspecified between pixel `x` of
    /// stored row `from` and pixel `to_x` of stored row `to`, in the file's
    /// order, as the first palette entry, each row's run mapped to `code`,
    /// the one that skipped it.
    fn skip(&self, out: &mut Image, from: usize, x: usize, to: usize, to_x: usize, code: Code) -> Result<(), String> {
        let blank = self.color(0, code.at)?;
        let (mut row, mut at) = (from, x);
        while row < to || (row == to && at < to_x) {
            let end = if row == to { to_x } else { self.width };
            self.paint(out, row, at, end - at, blank, code)?;
            if row == to {
                break;
            }
            row += 1;
            at = 0;
        }
        Ok(())
    }

    /// The rows stored whole: each pixel from its own bytes, or from the byte
    /// of indexes holding it.
    fn direct(&self, out: &mut Image) -> Result<(), String> {
        let b = self.bytes;
        let stride = (self.bits * self.width).div_ceil(32) * 4;
        let end = stride.checked_mul(self.height).and_then(|n| n.checked_add(self.offset));
        if end.is_none_or(|end| end > b.len()) {
            return Err(format!(
                "the pixel rows run to {}, past the input's {} bytes",
                end.map_or("more than this build can count".to_string(), |n| n.to_string()),
                b.len()
            ));
        }
        for stored in 0..self.height {
            let src = self.offset + stored * stride;
            let dst = self.made_at(stored, 0);
            match self.bits {
                24 => {
                    for x in 0..self.width {
                        let p = src + 3 * x;
                        out.pixels[dst + 3 * x..dst + 3 * x + 3].copy_from_slice(&[b[p + 2], b[p + 1], b[p]]);
                    }
                    out.stretches.push(Stretch { made: dst, read: src, count: self.width, made_len: 3, read_len: 3 });
                }
                16 | 32 => {
                    let bytes = self.bits / 8;
                    for x in 0..self.width {
                        let p = src + bytes * x;
                        let word = if bytes == 2 { u32::from(u16_le(b, p).unwrap_or(0)) } else { u32_le(b, p).unwrap_or(0) };
                        let at = dst + self.channels * x;
                        for (c, mask) in self.masks.iter().take(self.channels).enumerate() {
                            out.pixels[at + c] = channel(word, *mask);
                        }
                    }
                    out.stretches.push(Stretch { made: dst, read: src, count: self.width, made_len: self.channels, read_len: bytes });
                }
                bits => {
                    // Indexes packed from the high bits of each byte.
                    let a_byte = 8 / bits;
                    let (full, rest) = (self.width / a_byte, self.width % a_byte);
                    for x in 0..self.width {
                        let byte = b[src + x / a_byte];
                        let index = usize::from(byte >> (8 - bits * (x % a_byte + 1))) & ((1 << bits) - 1);
                        out.pixels[dst + 3 * x..dst + 3 * x + 3].copy_from_slice(&self.color(index, src + x / a_byte)?);
                    }
                    if full > 0 {
                        out.stretches.push(Stretch { made: dst, read: src, count: full, made_len: 3 * a_byte, read_len: 1 });
                    }
                    if rest > 0 {
                        out.stretches.push(Stretch {
                            made: dst + 3 * a_byte * full,
                            read: src + full,
                            count: 1,
                            made_len: 3 * rest,
                            read_len: 1,
                        });
                    }
                }
            }
        }
        // The rows were walked as stored; the stretches go in output order.
        out.stretches.sort_by_key(|s| s.made);
        Ok(())
    }

    /// The rows stored as RLE8 or RLE4 runs: an encoded run of one index, or
    /// two alternating, an absolute run of indexes, the end of a line, a
    /// delta skipping pixels, and the end of the bitmap.
    fn rle(&self, out: &mut Image) -> Result<(), String> {
        let b = self.bytes;
        let rle8 = self.bits == 8;
        let (mut row, mut x, mut p) = (0usize, 0usize, self.offset);
        let cut = |p: usize| format!("the RLE data cut short at {p}");
        loop {
            let (Some(&count), Some(&value)) = (b.get(p), b.get(p + 1)) else {
                return Err(cut(p));
            };
            if row >= self.height && !(count == 0 && value == 1) {
                return Err(format!("RLE data past the last row at {p}"));
            }
            match (count, value) {
                (0, 0) => {
                    self.skip(out, row, x, row + 1, 0, Code { at: p, len: 2 })?;
                    row += 1;
                    x = 0;
                    p += 2;
                }
                (0, 1) => {
                    if row < self.height {
                        self.skip(out, row, x, self.height - 1, self.width, Code { at: p, len: 2 })?;
                    }
                    break;
                }
                (0, 2) => {
                    let (Some(&dx), Some(&dy)) = (b.get(p + 2), b.get(p + 3)) else {
                        return Err(cut(p));
                    };
                    let (to_row, to_x) = (row + usize::from(dy), x + usize::from(dx));
                    if to_row >= self.height || to_x > self.width {
                        return Err(format!("a delta to a pixel outside the image at {p}"));
                    }
                    self.skip(out, row, x, to_row, to_x, Code { at: p, len: 4 })?;
                    row = to_row;
                    x = to_x;
                    p += 4;
                }
                (0, n) => {
                    let n = usize::from(n);
                    let data = if rle8 { n } else { n.div_ceil(2) };
                    let padded = data + (data & 1);
                    let Some(indexes) = b.get(p + 2..p + 2 + padded) else {
                        return Err(cut(p));
                    };
                    for k in 0..n {
                        let index =
                            if rle8 { usize::from(indexes[k]) } else { usize::from(indexes[k / 2] >> (4 * (1 - k % 2))) & 15 };
                        self.paint(out, row, x + k, 1, self.color(index, p)?, Code { at: p, len: 2 + padded })?;
                    }
                    // One stretch for the run, in place of the one a pixel.
                    out.stretches.truncate(out.stretches.len() - n);
                    out.stretches.push(Stretch { made: self.made_at(row, x), read: p, count: 1, made_len: 3 * n, read_len: 2 + padded });
                    x += n;
                    p += 2 + padded;
                }
                (n, v) => {
                    let n = usize::from(n);
                    let code = Code { at: p, len: 2 };
                    if rle8 {
                        self.paint(out, row, x, n, self.color(usize::from(v), p)?, code)?;
                    } else {
                        let (high, low) = (self.color(usize::from(v >> 4), p)?, self.color(usize::from(v & 15), p)?);
                        for k in 0..n {
                            self.paint(out, row, x + k, 1, if k % 2 == 0 { high } else { low }, code)?;
                        }
                        out.stretches.truncate(out.stretches.len() - n);
                        out.stretches.push(Stretch { made: self.made_at(row, x), read: p, count: 1, made_len: 3 * n, read_len: 2 });
                    }
                    x += n;
                    p += 2;
                }
            }
        }
        out.stretches.sort_by_key(|s| s.made);
        Ok(())
    }
}

/// The pixels of the BMP image `b`.
///
/// # Errors
///
/// No BM signature; a header cut short, of a size no BMP writes, or giving a
/// width or height of zero; a palette or the pixel rows cut short; a bits-a-
/// pixel or a compression no BMP writes; a JPEG- or PNG-compressed image,
/// which is not read; or RLE data that runs outside the image.
pub fn decode(b: &[u8]) -> Result<Image, String> {
    decode_as(b, false).map(|(image, _palette)| image)
}

/// The stored indexes of a BMP image of one to eight bits a pixel: a byte
/// an index, rows top first, with where each came from as
/// [`Image::stretches`] gives a pixel's; and the palette, each entry's red,
/// green and blue, with where it starts in the file and the bytes an entry
/// takes there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Indexed {
    pub width: u32,
    pub height: u32,
    pub indexes: Vec<u8>,
    pub stretches: Vec<Stretch>,
    pub palette: Vec<[u8; 3]>,
    pub palette_at: usize,
    pub entry: usize,
    pub read: usize,
}

/// The stored indexes of the BMP image `b`, or `None` for an image of more
/// than eight bits a pixel, whose pixels are their colors.
///
/// # Errors
///
/// What [`decode`] refuses.
pub fn indexed(b: &[u8]) -> Result<Option<Indexed>, String> {
    let (image, palette) = decode_as(b, true)?;
    let Some((palette, palette_at, entry)) = palette else {
        return Ok(None);
    };
    // Each pixel was made as its index's entry of a palette whose entry `i`
    // is red `i`, so its red is its index and every stretch counts three
    // bytes a pixel.
    let indexes = image.pixels.as_chunks::<3>().0.iter().map(|&[index, _green, _blue]| index).collect();
    let stretches = image.stretches.iter().map(|s| Stretch { made: s.made / 3, made_len: s.made_len / 3, ..*s }).collect();
    Ok(Some(Indexed { width: image.width, height: image.height, indexes, stretches, palette, palette_at, entry, read: image.read }))
}

/// A palette as [`decode_as`] gives it back: each entry's red, green and
/// blue, where it starts in the file, and the bytes an entry takes there.
type StoredPalette = (Vec<[u8; 3]>, usize, usize);

/// The pixels of the BMP image `b`, as [`decode`] gives them; where
/// `indexes` asks and the image is of one to eight bits a pixel, each
/// pixel's red is its index, its green and blue zero, and the palette comes
/// back with where it starts in the file and the bytes an entry takes.
fn decode_as(b: &[u8], indexes: bool) -> Result<(Image, Option<StoredPalette>), String> {
    if !b.starts_with(b"BM") {
        return Err("no BM signature".to_string());
    }
    let at = |n: usize| u32_le(b, n).ok_or_else(|| format!("the header cut short at {n}"));
    let at16 = |n: usize| u16_le(b, n).ok_or_else(|| format!("the header cut short at {n}"));
    let size = at(2)? as usize;
    let offset = at(10)? as usize;
    let header = at(14)? as usize;
    let (width, height, bits, compression, colors_used) = match header {
        12 => (i64::from(at16(18)?), i64::from(at16(20)?), at16(24)?, 0u32, 0u32),
        40.. => (i64::from(at(18)? as i32), i64::from(at(22)? as i32), at16(28)?, at(30)?, at(46)?),
        other => return Err(format!("an info header of {other} bytes, which no BMP writes")),
    };
    if width <= 0 {
        return Err(format!("a width of {width}"));
    }
    if height == 0 {
        return Err("a height of 0".to_string());
    }
    let (top_down, height) = (height < 0, height.unsigned_abs() as usize);
    let width = width as usize;
    let bits = usize::from(bits);
    if !matches!(bits, 1 | 2 | 4 | 8 | 16 | 24 | 32) {
        return Err(format!("{bits} bits a pixel, which no BMP writes"));
    }
    let mut masks = match bits {
        16 => [0x7C00, 0x03E0, 0x001F, 0],
        32 => [0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0],
        _ => [0; 4],
    };
    let mut palette_at = 14 + header;
    if matches!(compression, 3 | 6) && matches!(bits, 16 | 32) {
        if header >= 52 {
            masks = [at(54)?, at(58)?, at(62)?, if header >= 56 { at(66)? } else { 0 }];
        } else {
            let given = if compression == 6 { 4 } else { 3 };
            for (i, mask) in masks.iter_mut().take(given).enumerate() {
                *mask = at(54 + 4 * i)?;
            }
            palette_at += 4 * given;
        }
    } else if header >= 108 && bits == 32 {
        masks[3] = at(66)?;
    }
    let channels = if masks[3] != 0 && matches!(bits, 16 | 32) { 4 } else { 3 };
    let palette: Vec<[u8; 3]> = if bits <= 8 {
        let entries = if colors_used == 0 { 1usize << bits } else { colors_used as usize };
        let entry = if header == 12 { 3 } else { 4 };
        (0..entries)
            .map(|i| {
                let p = palette_at + i * entry;
                b.get(p..p + 3).map(|c| [c[2], c[1], c[0]]).ok_or_else(|| format!("the palette cut short at {p}"))
            })
            .collect::<Result<_, _>>()?
    } else {
        Vec::new()
    };
    let read = if size >= offset && size <= b.len() { size } else { b.len() };
    let (palette, stored) = if indexes && bits <= 8 {
        let entry = if header == 12 { 3 } else { 4 };
        let marked = (0..palette.len()).map(|i| [i as u8, 0, 0]).collect();
        (marked, Some((palette, palette_at, entry)))
    } else {
        (palette, None)
    };
    let layout = Layout { bytes: b, offset, width, height, top_down, bits, channels, masks, palette };
    let pixel_bytes = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(channels))
        .ok_or_else(|| format!("an image of {width} by {height} pixels, more than this build can count"))?;
    let mut out = Image {
        width: width as u32,
        height: height as u32,
        channels: channels as u8,
        pixels: Vec::new(),
        stretches: Vec::new(),
        read,
    };
    match compression {
        0 | 3 | 6 => {
            out.pixels = vec![0; pixel_bytes];
            layout.direct(&mut out)?;
        }
        1 | 2 => {
            if (compression == 1 && bits != 8) || (compression == 2 && bits != 4) {
                let kind = if compression == 1 { 8 } else { 4 };
                return Err(format!("RLE{kind} compression of {bits}-bit pixels, which no BMP writes"));
            }
            out.pixels = vec![0; pixel_bytes];
            layout.rle(&mut out)?;
        }
        4 => return Err("a JPEG-compressed BMP, which is not read".to_string()),
        5 => return Err("a PNG-compressed BMP, which is not read".to_string()),
        other => return Err(format!("compression {other}, which no BMP writes")),
    }
    Ok((out, stored))
}

#[cfg(test)]
mod tests {
    use super::{Stretch, decode};

    /// A file of `rows`, each a stored row's bytes without padding, under an
    /// info header of 40 bytes plus `extra`, `bits` a pixel and
    /// `compression`, with `palette` entries of four bytes after the header
    /// and `height` as signed.
    fn file_of(width: i32, height: i32, bits: u16, compression: u32, extra: &[u8], palette: &[u8], rows: &[&[u8]]) -> Vec<u8> {
        let header = 40 + extra.len();
        let offset = 14 + header + palette.len();
        let stride = (usize::from(bits) * usize::try_from(width).expect("a width")).div_ceil(32) * 4;
        let mut out = b"BM".to_vec();
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        out.extend_from_slice(&(header as u32).to_le_bytes());
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&bits.to_le_bytes());
        out.extend_from_slice(&compression.to_le_bytes());
        out.extend_from_slice(&[0; 12]);
        out.extend_from_slice(&((palette.len() / 4) as u32).to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(extra);
        out.extend_from_slice(palette);
        // A direct row is padded to its stride; RLE data, given as one row,
        // is longer than a stride and goes in as it is.
        for row in rows {
            out.extend_from_slice(row);
            out.resize(out.len() + stride.saturating_sub(row.len()), 0);
        }
        let size = (out.len() as u32).to_le_bytes();
        out[2..6].copy_from_slice(&size);
        out
    }

    #[test]
    fn direct_rows_come_out_top_first_as_red_green_blue() {
        // Two rows of two pixels, stored bottom first: the bottom row red and
        // green, the top row blue and white, each row padded to eight bytes.
        let file = file_of(2, 2, 24, 0, &[], &[], &[&[0, 0, 255, 0, 255, 0], &[255, 0, 0, 255, 255, 255]]);
        let image = decode(&file).expect("reads");
        assert_eq!((image.width, image.height, image.channels), (2, 2, 3));
        assert_eq!(image.pixels, [0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255, 0]);
        assert_eq!(
            image.stretches,
            [
                Stretch { made: 0, read: 54 + 8, count: 2, made_len: 3, read_len: 3 },
                Stretch { made: 6, read: 54, count: 2, made_len: 3, read_len: 3 },
            ]
        );
        assert_eq!(image.read, file.len());
        // A negative height stores the rows top first.
        let down = file_of(2, -2, 24, 0, &[], &[], &[&[0, 0, 255, 0, 255, 0], &[255, 0, 0, 255, 255, 255]]);
        assert_eq!(decode(&down).expect("reads").pixels, [255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
        // 32-bit rows keep alpha only where a mask names it.
        let mut v4 = vec![0u8; 68];
        v4[..4].copy_from_slice(&0x00FF_0000u32.to_le_bytes());
        v4[4..8].copy_from_slice(&0x0000_FF00u32.to_le_bytes());
        v4[8..12].copy_from_slice(&0x0000_00FFu32.to_le_bytes());
        v4[12..16].copy_from_slice(&0xFF00_0000u32.to_le_bytes());
        let rgba = decode(&file_of(1, 1, 32, 3, &v4, &[], &[&[1, 2, 3, 4]])).expect("reads");
        assert_eq!((rgba.channels, rgba.pixels.as_slice()), (4, &[3, 2, 1, 4][..]));
        let rgbx = decode(&file_of(1, 1, 32, 0, &[], &[], &[&[1, 2, 3, 4]])).expect("reads");
        assert_eq!((rgbx.channels, rgbx.pixels.as_slice()), (3, &[3, 2, 1][..]));
        // 16-bit words scale their five-bit channels to eight.
        let word = decode(&file_of(1, 1, 16, 0, &[], &[], &[&0x7C10u16.to_le_bytes()])).expect("reads");
        assert_eq!(word.pixels, [255, 0, 132]);
    }

    #[test]
    fn indexes_expand_through_the_palette_a_byte_a_unit() {
        let palette = [10, 20, 30, 0, 40, 50, 60, 0, 70, 80, 90, 0, 1, 2, 3, 0];
        let eight = decode(&file_of(3, 1, 8, 0, &[], &palette, &[&[0, 1, 2]])).expect("reads");
        assert_eq!(eight.pixels, [30, 20, 10, 60, 50, 40, 90, 80, 70]);
        assert_eq!(eight.stretches, [Stretch { made: 0, read: 70, count: 3, made_len: 3, read_len: 1 }]);
        let four = decode(&file_of(3, 1, 4, 0, &[], &palette, &[&[0x01, 0x20]])).expect("reads");
        assert_eq!(four.pixels, eight.pixels);
        assert_eq!(
            four.stretches,
            [
                Stretch { made: 0, read: 70, count: 1, made_len: 6, read_len: 1 },
                Stretch { made: 6, read: 71, count: 1, made_len: 3, read_len: 1 },
            ]
        );
        let one = decode(&file_of(9, 1, 1, 0, &[], &palette[..8], &[&[0b1010_0000, 0b1000_0000]])).expect("reads");
        assert_eq!(&one.pixels[..6], [60, 50, 40, 30, 20, 10]);
        assert_eq!(&one.pixels[24..], [60, 50, 40]);
        assert_eq!(one.stretches.len(), 2);
        let past = decode(&file_of(1, 1, 8, 0, &[], &palette[..4], &[&[3]])).expect_err("past the palette");
        assert!(past.contains("past the palette"), "{past}");
    }

    #[test]
    fn rle_runs_paint_the_rows_and_map_each_run_to_its_code() {
        let palette = [0, 0, 0, 0, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 0];
        // The bottom row: one red, then blue, green and red as an absolute
        // run of three, padded to an even length, then the end of the line;
        // the top row: four green, then the end of the bitmap.
        let data: &[u8] = &[1, 1, 0, 3, 3, 2, 1, 0, 0, 0, 4, 2, 0, 1];
        let file = file_of(4, 2, 8, 1, &[], &palette, &[data]);
        let image = decode(&file).expect("reads");
        let (red, green, blue) = ([255, 0, 0], [0, 255, 0], [0, 0, 255]);
        assert_eq!(image.pixels, [green, green, green, green, red, blue, green, red].concat());
        let made: Vec<(usize, usize, usize)> = image.stretches.iter().map(|s| (s.made, s.made_len, s.read)).collect();
        assert_eq!(made, [(0, 12, 70 + 10), (12, 3, 70), (15, 9, 70 + 2)]);
        // A delta leaves the pixels it skips as the first entry.
        let skipped = file_of(4, 1, 8, 1, &[], &palette, &[&[1, 1, 0, 2, 2, 0, 1, 2, 0, 1]]);
        assert_eq!(decode(&skipped).expect("reads").pixels, [red, [0, 0, 0], [0, 0, 0], green].concat());
        // RLE4 alternates the two indexes of a run.
        let four = file_of(3, 1, 4, 2, &[], &palette, &[&[3, 0x12, 0, 1]]);
        assert_eq!(decode(&four).expect("reads").pixels, [red, green, red].concat());
        let long = decode(&file_of(4, 1, 8, 1, &[], &palette, &[&[5, 1, 0, 1]])).expect_err("too long");
        assert!(long.contains("past the row's end"), "{long}");
    }

    #[test]
    fn what_cannot_be_read_says_why() {
        assert_eq!(decode(b"GIF").expect_err("no BM"), "no BM signature");
        let mut short = file_of(2, 2, 24, 0, &[], &[], &[&[0; 6], &[0; 6]]);
        short.truncate(60);
        assert!(decode(&short).expect_err("cut").contains("past the input's 60 bytes"));
        assert!(decode(&file_of(1, 1, 24, 4, &[], &[], &[&[0; 3]])).expect_err("jpeg").contains("JPEG-compressed"));
        assert!(decode(&file_of(0, 1, 24, 0, &[], &[], &[])).expect_err("width").contains("a width of 0"));
        assert!(decode(&file_of(1, 1, 7, 0, &[], &[], &[&[0]])).expect_err("bits").contains("7 bits a pixel"));
    }
}

//! Volumes as the volume lenses read them: voxels on a grid of columns, rows
//! and slices.
//!
//! A volume is `nx` columns by `ny` rows by `nz` slices of voxels, each voxel
//! `channels` samples of one [`SampleForm`]. Its buffer moves fastest along
//! a row, then from row to row, then from slice to slice, a voxel's samples
//! side by side. Each slice keeps the bytes of the file it was read from,
//! and the volume keeps where the file places each slice in space, so the
//! slices read in their order along the slice normal whatever order the file
//! wrote them in.

use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::dicom::{DOUBLE_PIXEL_DATA, Dicom, FLOAT_PIXEL_DATA, Pixels};
use crate::repeats::{Builder, Grammar, Overflow, Piece};
use crate::samples::{SampleForm, SampleValue};
use crate::set_once::SetOnce;
use crate::token::{Token, TokenKind};

/// A volume's grid and its voxels' form, and where its slices are.
#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    pub nx: u32,
    pub ny: u32,
    pub nz: u32,
    /// The lengths of the dimensions past the slices, the fourth first: a
    /// NIfTI file's time, then its values' components; none for a DICOM
    /// file's frames, which this reading lays out as slices.
    pub further: Vec<u64>,
    pub channels: u32,
    pub form: SampleForm,
    /// How many of a sample's bits hold its value, and the highest of them,
    /// as the file writes them; every bit for a float.
    pub stored: u32,
    pub high: u32,
    /// Whether the file writes a color's planes apart.
    pub planar: bool,
    /// Each slice's bytes as the file writes them, in file order: its native
    /// voxels, or its frame's compressed fragments.
    pub slices: Vec<(usize, usize)>,
    /// Whether the slices are compressed fragments rather than voxels.
    pub encapsulated: bool,
    /// Each slice's first voxel's place in space, in file order, where the
    /// file writes one.
    pub positions: Vec<[f64; 3]>,
    /// The spacing between rows and between columns, as the file writes it.
    pub spacing: Option<[f64; 2]>,
    /// The row's and the column's direction cosines, as the file writes them.
    pub orientation: Option<[f64; 6]>,
    /// The slices in their order along the normal: slice `k` of the volume is
    /// file slice `order[k]`; file order where the file places no slice.
    pub order: Vec<u32>,
}

impl Volume {
    /// The bytes one voxel takes.
    #[must_use]
    pub fn voxel_bytes(&self) -> usize {
        self.form.bytes() * self.channels as usize
    }

    /// The bytes one slice's voxels take.
    #[must_use]
    pub fn slice_bytes(&self) -> usize {
        self.voxel_bytes() * self.nx as usize * self.ny as usize
    }

    /// How many voxels the volume holds, over every further dimension.
    #[must_use]
    pub fn voxels(&self) -> u64 {
        self.further.iter().fold(u64::from(self.nx) * u64::from(self.ny) * u64::from(self.nz), |n, &d| n * d)
    }

    /// Whether the file writes its slices in their order along the normal.
    #[must_use]
    pub fn in_order(&self) -> bool {
        self.order.iter().enumerate().all(|(k, &s)| k == s as usize)
    }

    /// The voxels in one buffer, along a row fastest, then from row to row,
    /// then from slice to slice in their order along the normal: `bytes`'
    /// own where the slices are one run in that order, a copy otherwise.
    /// `bytes` is what the slices are spans of, the data set's bytes.
    ///
    /// # Errors
    ///
    /// Compressed slices, which this reading holds as fragments and does not
    /// decode; color written plane by plane, which this reading does not
    /// interleave.
    pub fn buffer<'a>(&self, bytes: &'a [u8]) -> Result<Cow<'a, [u8]>, String> {
        if self.encapsulated {
            return Err("compressed slices, held as their fragments".to_string());
        }
        if self.planar && self.channels > 1 {
            return Err("color written plane by plane".to_string());
        }
        let one_run = self.in_order() && self.slices.windows(2).all(|w| w[0].1 == w[1].0);
        if let (true, Some(first), Some(last)) = (one_run, self.slices.first(), self.slices.last()) {
            return Ok(Cow::Borrowed(&bytes[first.0..last.1]));
        }
        let mut out = Vec::with_capacity(self.slice_bytes() * self.slices.len());
        for &s in &self.order {
            let (start, end) = self.slices[s as usize];
            out.extend_from_slice(&bytes[start..end]);
        }
        Ok(Cow::Owned(out))
    }

    /// The value a sample's word holds, `sample` being its bytes: its stored
    /// bits, shifted down past the bits below them, the bits above cleared,
    /// and a signed value's sign carried up from its stored top bit; `None`
    /// for a float form, whose words are their values, or bytes that are not
    /// one sample's worth.
    #[must_use]
    pub fn stored_value(&self, sample: &[u8]) -> Option<i64> {
        if self.form.float() || sample.len() != self.form.bytes() {
            return None;
        }
        Some(ValuePath::of(self).value(word(self.form, sample)))
    }
}

/// A sample's bytes read as an unsigned number in the form's byte order.
fn word(form: SampleForm, sample: &[u8]) -> u64 {
    let mut word = 0u64;
    if form.big() {
        for &b in sample {
            word = (word << 8) | u64::from(b);
        }
    } else {
        for &b in sample.iter().rev() {
            word = (word << 8) | u64::from(b);
        }
    }
    word
}

/// How a volume's sample words give their values: the bits below the stored
/// ones, the stored bits' mask, and whether the stored top bit is a sign;
/// beside them the form's width and sign, by which a word reads as itself.
#[derive(Clone, Copy, Debug)]
struct ValuePath {
    low: u32,
    stored: u32,
    mask: u64,
    signed: bool,
    bits: u32,
}

impl ValuePath {
    fn of(volume: &Volume) -> ValuePath {
        let stored = volume.stored.clamp(1, 64);
        let low = (volume.high + 1).saturating_sub(stored).min(63);
        let mask = if stored == 64 { u64::MAX } else { (1u64 << stored) - 1 };
        ValuePath { low, stored, mask, signed: volume.form.signed(), bits: volume.form.bits() }
    }

    /// The value the word holds through its stored bits.
    fn value(self, word: u64) -> i64 {
        let v = (word >> self.low) & self.mask;
        if self.signed && self.stored < 64 && (v >> (self.stored - 1)) & 1 == 1 { (v | !self.mask) as i64 } else { v as i64 }
    }

    /// The word read as a number of the form's own width and sign.
    fn itself(self, word: u64) -> i64 {
        if self.signed && self.bits < 64 {
            let shift = 64 - self.bits;
            ((word << shift) as i64) >> shift
        } else {
            word as i64
        }
    }
}

/// Whether every sample's word in `words` is its value: whether each word's
/// stored bits are its lowest and the bits above them are clear, or carry a
/// signed value's sign up; a float form's words always are.
#[must_use]
pub fn clean(volume: &Volume, words: &[u8]) -> bool {
    if volume.form.float() {
        return true;
    }
    let path = ValuePath::of(volume);
    words.chunks_exact(volume.form.bytes()).all(|s| {
        let w = word(volume.form, s);
        path.itself(w) == path.value(w)
    })
}

/// `words` with each sample written as its value, at the form's width and
/// in its byte order; a float form's words as they are.
#[must_use]
pub fn normalized(volume: &Volume, words: &[u8]) -> Vec<u8> {
    let form = volume.form;
    if form.float() {
        return words.to_vec();
    }
    let path = ValuePath::of(volume);
    let width = form.bytes();
    let mut out = Vec::with_capacity(words.len());
    for s in words.chunks_exact(width) {
        let bytes = path.value(word(form, s)).to_le_bytes();
        if form.big() {
            out.extend(bytes[..width].iter().rev());
        } else {
            out.extend_from_slice(&bytes[..width]);
        }
    }
    out
}

/// The voxels' tokens, one a voxel spanning its bytes in the buffer
/// [`Volume::buffer`] gives, held as the grid's rules: one row's tokens as
/// the terminals, a slice as its rows, each a use of the row shifted by the
/// bytes before it, and the volume as its slices, the same way.
///
/// # Errors
///
/// A grid whose bytes pass 2^64.
pub fn voxel_rules(volume: &Volume) -> Result<Grammar<Token>, Overflow> {
    let kind = TokenKind::Sample(volume.form);
    let voxel = volume.voxel_bytes();
    let row_bytes = (voxel * volume.nx as usize) as u64;
    let slice_bytes = row_bytes * u64::from(volume.ny);
    let mut builder = Builder::new();
    let row = builder.rule(vec![Piece::Run((0..volume.nx as usize).map(|x| Token::new(kind, x * voxel, (x + 1) * voxel)).collect())])?;
    let slice = builder.rule((0..u64::from(volume.ny)).map(|y| Piece::Use(row, y * row_bytes)).collect())?;
    let whole = builder.rule((0..volume.slices.len() as u64).map(|z| Piece::Use(slice, z * slice_bytes)).collect())?;
    builder.finish(whole)
}

/// The share of a volume's voxels, in thousandths, whose tokens
/// [`Voxels::token`] reads from the rules one at a time before it stores the
/// tokens and reads them from there.
pub const STORE_AFTER_THOUSANDTHS: u64 = 150;

/// A volume's voxels as a lens holds them, each reading made on the first
/// question that needs it and kept: the words as the file writes them, the
/// file's own bytes where the slices are one run in order; the tokens as the
/// grid's rules, a row's tokens whatever the volume's size; the tokens stored
/// one a voxel; whether every word is its value; and the values written out,
/// where a word is not.
pub struct Voxels<'a> {
    volume: &'a Volume,
    words: Cow<'a, [u8]>,
    rules: Grammar<Token>,
    stored: SetOnce<Vec<Token>>,
    /// How many tokens [`Voxels::token`] has read from the rules.
    lookups: AtomicU64,
    clean: SetOnce<bool>,
    values: SetOnce<Vec<u8>>,
}

impl std::fmt::Debug for Voxels<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Voxels")
            .field("voxels", &self.rules.len())
            .field("in_place", &self.in_place())
            .field("stored", &self.stored.get().is_some())
            .field("lookups", &self.lookups.load(Ordering::Relaxed))
            .field("clean", &self.clean.get())
            .field("values", &self.values.get().is_some())
            .finish_non_exhaustive()
    }
}

impl<'a> Voxels<'a> {
    /// The voxels of `volume`, whose slices are spans of `bytes`.
    ///
    /// # Errors
    ///
    /// What [`Volume::buffer`] refuses; a grid whose bytes pass 2^64.
    pub fn new(volume: &'a Volume, bytes: &'a [u8]) -> Result<Voxels<'a>, String> {
        let words = volume.buffer(bytes)?;
        let rules = voxel_rules(volume).map_err(|why| why.to_string())?;
        Ok(Voxels { volume, words, rules, stored: SetOnce::new(), lookups: AtomicU64::new(0), clean: SetOnce::new(), values: SetOnce::new() })
    }

    /// The words as the file writes them, the slices in their order along
    /// the normal.
    #[must_use]
    pub fn words(&self) -> &[u8] {
        &self.words
    }

    /// Whether the words are the file's own bytes rather than a copy.
    #[must_use]
    pub fn in_place(&self) -> bool {
        matches!(self.words, Cow::Borrowed(_))
    }

    /// The tokens as the grid's rules, which a walk by runs reads a row at a
    /// time.
    #[must_use]
    pub fn rules(&self) -> &Grammar<Token> {
        &self.rules
    }

    /// The tokens stored one a voxel, made from the rules on the first call
    /// and kept.
    ///
    /// # Panics
    ///
    /// A voxel's bytes past 4 GiB of the words, which a token's offsets do
    /// not reach.
    #[must_use]
    pub fn stored(&self) -> &[Token] {
        self.stored.get_or_build(|| {
            let mut out = Vec::with_capacity(usize::try_from(self.rules.len()).expect("stored tokens fit in memory"));
            for run in self.rules.walk_runs() {
                let base = usize::try_from(run.base).expect("a voxel's offset fits a usize");
                out.extend(run.records.iter().map(|&t| {
                    let mut t = t;
                    t.shift(base);
                    t
                }));
            }
            out
        })
    }

    /// Whether the tokens are stored.
    #[must_use]
    pub fn is_stored(&self) -> bool {
        self.stored.get().is_some()
    }

    /// The token of voxel `index`, `None` past the last voxel: from the
    /// stored tokens where they are made, and otherwise from the rules, until
    /// the lookups reach [`STORE_AFTER_THOUSANDTHS`] of the voxels, when the
    /// tokens are stored.
    ///
    /// # Panics
    ///
    /// The voxel's bytes past 4 GiB of the words.
    #[must_use]
    pub fn token(&self, index: u64) -> Option<Token> {
        let stored = match self.stored.get() {
            Some(stored) => stored,
            None if self.lookups.fetch_add(1, Ordering::Relaxed) < self.rules.len() / 1000 * STORE_AFTER_THOUSANDTHS => {
                return self.rules.get(index).map(|placed| {
                    let mut t = *placed.record;
                    t.shift(usize::try_from(placed.base).expect("a voxel's offset fits a usize"));
                    t
                });
            }
            None => self.stored(),
        };
        if index < stored.len() as u64 { Some(stored[index as usize]) } else { None }
    }

    /// Whether every word is its value, found by one pass over the words on
    /// the first call and kept.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        *self.clean.get_or_build(|| clean(self.volume, &self.words))
    }

    /// The samples' values at the form's width: the words themselves where
    /// every word is its value, and otherwise the words with each sample
    /// written as its value, made on the first call that needs them and kept.
    #[must_use]
    pub fn values(&self) -> &[u8] {
        if self.is_clean() { &self.words } else { self.values.get_or_build(|| normalized(self.volume, &self.words)) }
    }

    /// The value of sample `k`, the voxels' samples counted in buffer order:
    /// the word read as itself where every word is known to be its value, the
    /// written values' where they are made, and the word's stored bits
    /// otherwise; it makes no reading. `None` for a float form or past the
    /// last sample.
    #[must_use]
    pub fn value(&self, k: usize) -> Option<i64> {
        let form = self.volume.form;
        let width = form.bytes();
        let at = k.checked_mul(width)?;
        let sample = |bytes: &[u8]| -> Option<i64> {
            match form.value(bytes.get(at..at + width)?) {
                Some(SampleValue::Int(v)) => Some(v),
                Some(SampleValue::Float(_)) | None => None,
            }
        };
        if self.clean.get() == Some(&true) {
            return sample(&self.words);
        }
        if let Some(values) = self.values.get() {
            return sample(values);
        }
        self.volume.stored_value(self.words.get(at..at + width)?)
    }
}

/// The volume of the DICOM file `d`, read from `b`: its frames as slices.
///
/// # Errors
///
/// What [`Dicom::pixels`], [`Dicom::positions`], [`Dicom::orientation`] and
/// [`Dicom::spacing`] refuse; a sample depth with no sample form; native pixel data
/// shorter than its frames; encapsulated pixel data whose fragments cannot be
/// told apart into frames.
pub fn from_dicom(d: &Dicom, b: &[u8]) -> Result<Volume, String> {
    let pixels = d.pixels(b)?;
    let float = matches!(pixels.tag, FLOAT_PIXEL_DATA | DOUBLE_PIXEL_DATA);
    let bits = match pixels.tag {
        FLOAT_PIXEL_DATA => 32,
        DOUBLE_PIXEL_DATA => 64,
        _ => pixels.allocated,
    };
    let form = SampleForm::new(bits, pixels.signed || float, d.syntax.big, float).ok_or_else(|| format!("{bits}-bit samples, which no sample form holds"))?;
    let encapsulated = d.syntax.encapsulated && !float;
    let slices = if encapsulated {
        frames_of_fragments(d, &pixels, b)?
    } else {
        let (start, end) = d.elements[pixels.element].value;
        let frame = pixels.frame_bytes();
        if frame == 0 {
            return Err(format!("{} rows of {} columns, which hold no voxel", pixels.rows, pixels.columns));
        }
        let need = frame.checked_mul(pixels.frames as usize).ok_or("the frames' bytes overflow a length")?;
        if end - start < need {
            return Err(format!("pixel data of {} bytes for {} frames of {frame}", end - start, pixels.frames));
        }
        (0..pixels.frames as usize).map(|k| (start + k * frame, start + (k + 1) * frame)).collect()
    };
    let positions = d.positions(b, pixels.frames)?;
    let orientation = d.orientation(b)?;
    let order = order_along(&positions, d.normal(b)?, pixels.frames);
    let (stored, high) = if float { (bits, bits - 1) } else { (pixels.stored, pixels.high) };
    Ok(Volume {
        nx: pixels.columns,
        ny: pixels.rows,
        nz: pixels.frames,
        further: Vec::new(),
        channels: pixels.samples,
        form,
        stored,
        high,
        planar: pixels.planar,
        slices,
        encapsulated,
        positions,
        spacing: d.spacing(b)?,
        orientation,
        order,
    })
}

/// The volume of the NIfTI file `n`: x, y and z from its first three
/// dimensions, each further dimension's length as written, and every slice
/// of every further index in file order, each slice placed by the file's
/// affine where it has one.
///
/// # Errors
///
/// Values in an image file beside the header, which this reading does not
/// open; a type with no sample form; a dimension longer than a `u32` counts.
pub fn from_nifti(n: &crate::nifti::Nifti) -> Result<Volume, String> {
    let (form, channels) = n.form().ok_or_else(|| format!("NIfTI datatype {}, which no sample form holds", n.datatype))?;
    let (start, _) = n.data.ok_or("values in an image file beside the header")?;
    let axis = |k: usize| -> Result<u32, String> {
        let length = n.dims.get(k).copied().unwrap_or(1);
        u32::try_from(length).map_err(|why| format!("dimension {} of length {length}: {why}", k + 1))
    };
    let (nx, ny, nz) = (axis(0)?, axis(1)?, axis(2)?);
    let further: Vec<u64> = n.dims.iter().skip(3).copied().collect();
    let slice = form.bytes() * channels as usize * nx as usize * ny as usize;
    let count = further.iter().try_fold(u64::from(nz), |c, &d| c.checked_mul(d)).ok_or("slices whose count overflows")?;
    let count = u32::try_from(count).map_err(|why| format!("{count} slices: {why}"))?;
    let slices: Vec<(usize, usize)> = (0..count as usize).map(|k| (start + k * slice, start + (k + 1) * slice)).collect();
    let affine = n.affine();
    let positions = match affine {
        Some(a) => (0..count)
            .map(|k| {
                let z = f64::from(k % nz);
                [a[0][2] * z + a[0][3], a[1][2] * z + a[1][3], a[2][2] * z + a[2][3]]
            })
            .collect(),
        None => Vec::new(),
    };
    let orientation = affine.map(|a| {
        let unit = |c: usize| {
            let length = (a[0][c] * a[0][c] + a[1][c] * a[1][c] + a[2][c] * a[2][c]).sqrt();
            if length > 0.0 { [a[0][c] / length, a[1][c] / length, a[2][c] / length] } else { [0.0; 3] }
        };
        let (row, column) = (unit(0), unit(1));
        [row[0], row[1], row[2], column[0], column[1], column[2]]
    });
    let spacing = match (n.spacing.first(), n.spacing.get(1)) {
        (Some(&dx), Some(&dy)) => Some([dy, dx]),
        (Some(&dx), None) => Some([1.0, dx]),
        (None, Some(_) | None) => None,
    };
    let bits = form.bits();
    Ok(Volume {
        nx,
        ny,
        nz,
        further,
        channels,
        form,
        stored: bits,
        high: bits - 1,
        planar: false,
        slices,
        encapsulated: false,
        positions,
        spacing,
        orientation,
        order: (0..count).collect(),
    })
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The file's slices sorted by their positions projected on `normal`, the
/// sort stable so slices at one place keep their file order; file order
/// where the file places fewer slices than it holds or gives no normal.
fn order_along(positions: &[[f64; 3]], normal: Option<[f64; 3]>, frames: u32) -> Vec<u32> {
    let mut order: Vec<u32> = (0..frames).collect();
    let Some(normal) = normal else { return order };
    if positions.len() != frames as usize {
        return order;
    }
    order.sort_by(|&a, &c| dot(positions[a as usize], normal).total_cmp(&dot(positions[c as usize], normal)));
    order
}

/// Each frame's compressed bytes, from the first byte of its first fragment
/// to the last of its last: one fragment a frame where the counts agree, all
/// of them for one frame, and otherwise the frames the basic offset table
/// starts, its offsets counted from the first fragment's item header. `b` is
/// the file's bytes.
fn frames_of_fragments(d: &Dicom, pixels: &Pixels, b: &[u8]) -> Result<Vec<(usize, usize)>, String> {
    let Some((table, data)) = d.fragments.split_first() else {
        return Err("encapsulated pixel data with no basic offset table".to_string());
    };
    let frames = pixels.frames as usize;
    if data.len() == frames {
        return Ok(data.to_vec());
    }
    let (Some(first), Some(last)) = (data.first(), data.last()) else {
        return Err(format!("encapsulated pixel data with no fragment for its {frames} frames"));
    };
    if frames == 1 {
        return Ok(vec![(first.0, last.1)]);
    }
    let bytes = d.data_set_bytes(b);
    let table = &bytes[table.0..table.1];
    if table.len() != 4 * frames {
        return Err(format!("{} fragments for {frames} frames and a basic offset table of {} bytes", data.len(), table.len()));
    }
    let base = first.0 - 8;
    let starts: Vec<usize> = table.as_chunks::<4>().0.iter().map(|&c| base + u32::from_le_bytes(c) as usize).collect();
    let mut out = Vec::with_capacity(frames);
    for (k, &start) in starts.iter().enumerate() {
        let next = starts.get(k + 1).copied().unwrap_or(usize::MAX);
        let held: Vec<&(usize, usize)> = data.iter().filter(|f| (start..next).contains(&(f.0 - 8))).collect();
        match (held.first(), held.last()) {
            (Some(a), Some(z)) => out.push((a.0, z.1)),
            (Some(_) | None, Some(_) | None) => return Err(format!("frame {k}'s offset {} starts no fragment", start - base)),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::{Volume, Voxels, from_nifti, order_along};
    use crate::nifti::Nifti;
    use crate::samples::SampleForm;
    use crate::token::{Token, TokenKind};

    /// A volume of `nx` by `ny` by `nz` voxels of `form` holding `stored`
    /// bits up to bit `high`, its slices one run in order from byte 0.
    fn grid(form: SampleForm, stored: u32, high: u32, (nx, ny, nz): (u32, u32, u32)) -> Volume {
        let slice = form.bytes() * nx as usize * ny as usize;
        Volume {
            nx,
            ny,
            nz,
            further: Vec::new(),
            channels: 1,
            form,
            stored,
            high,
            planar: false,
            slices: (0..nz as usize).map(|k| (k * slice, (k + 1) * slice)).collect(),
            encapsulated: false,
            positions: Vec::new(),
            spacing: None,
            orientation: None,
            order: (0..nz).collect(),
        }
    }

    /// The grid's rules hold one row's tokens and hand out every voxel's
    /// token; the lookups read the rules until they reach their share of the
    /// voxels, then store the tokens, and every lookup gives the same token
    /// before and after.
    #[test]
    fn the_rules_hand_out_every_voxels_token_as_stored() {
        let u16le = SampleForm::new(16, false, false, false).expect("a form");
        let v = grid(u16le, 12, 11, (50, 40, 2));
        let bytes = vec![0u8; 8000];
        let voxels = Voxels::new(&v, &bytes).expect("native slices");
        assert!(voxels.in_place());
        assert_eq!((voxels.rules().rule_count(), voxels.rules().terminal_count(), voxels.rules().len()), (3, 50, 4000));
        let expected: Vec<Token> = (0..4000).map(|k| Token::new(TokenKind::Sample(u16le), 2 * k, 2 * k + 2)).collect();
        let share = 4000 / 1000 * super::STORE_AFTER_THOUSANDTHS;
        let from_rules: Vec<Token> = (0..share).map(|i| voxels.token(i).expect("a voxel")).collect();
        assert!(!voxels.is_stored(), "{share} lookups read the rules");
        assert_eq!(voxels.token(4000), None);
        assert!(voxels.is_stored(), "the lookup past the share stores the tokens");
        assert_eq!(voxels.stored(), &expected[..]);
        assert_eq!(from_rules, expected[..from_rules.len()]);
        let from_stored: Vec<Option<Token>> = (0..4001).map(|i| voxels.token(i)).collect();
        assert_eq!(from_stored[..4000].iter().map(|t| t.expect("a voxel")).collect::<Vec<_>>(), expected);
        assert_eq!(from_stored[4000], None);
    }

    /// Words that are their values are the values, with no copy; a word with
    /// a bit above its stored ones, a signed value whose sign is not carried
    /// up, and stored bits above the word's lowest are written out, and each
    /// sample reads the same value whichever reading answers it.
    #[test]
    fn words_that_are_their_values_are_read_in_place() {
        let le = |words: &[u16]| -> Vec<u8> { words.iter().flat_map(|w| w.to_le_bytes()).collect() };
        let u16le = SampleForm::new(16, false, false, false).expect("a form");
        // Each case: the form, the stored bits and the high bit, two words,
        // the values they hold, and whether the words are their values.
        let cases = [
            (u16le, 12, 11, [0x0123, 0x0FFF], [0x123, 0xFFF], true),
            (u16le, 12, 11, [0x8123, 0x0FFF], [0x123, 0xFFF], false),
            (SampleForm::S16LE, 12, 11, [0xF800, 0x07FF], [-2048, 2047], true),
            (SampleForm::S16LE, 12, 11, [0x0800, 0x07FF], [-2048, 2047], false),
            (u16le, 12, 15, [0x1230, 0xFFF0], [0x123, 0xFFF], false),
        ];
        for (form, stored, high, words, values, clean) in cases {
            let v = grid(form, stored, high, (2, 1, 1));
            let bytes = le(&words);
            let voxels = Voxels::new(&v, &bytes).expect("native slices");
            let by_path: Vec<Option<i64>> = (0..3).map(|k| voxels.value(k)).collect();
            assert_eq!(by_path, [Some(values[0]), Some(values[1]), None], "{words:x?}");
            assert_eq!(voxels.is_clean(), clean, "{words:x?}");
            let written: Vec<u8> = values.iter().flat_map(|&x| i16::try_from(x).expect("a 16-bit value").to_le_bytes()).collect();
            assert_eq!(voxels.values(), &written[..], "{words:x?}");
            assert_eq!(std::ptr::eq(voxels.values(), voxels.words()), clean, "{words:x?}");
            let by_reading: Vec<Option<i64>> = (0..3).map(|k| voxels.value(k)).collect();
            assert_eq!(by_reading, by_path, "{words:x?}");
        }
    }

    /// Slices read in their order along the normal whatever order the file
    /// wrote them in, two at one place keeping their file order; with no
    /// normal, or fewer positions than slices, in file order.
    #[test]
    fn slices_read_in_their_order_along_the_normal() {
        let positions = [[0.0, 0.0, 2.0], [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]];
        assert_eq!(order_along(&positions, Some([0.0, 0.0, 1.0]), 4), vec![1, 2, 3, 0]);
        assert_eq!(order_along(&positions, Some([0.0, 0.0, -1.0]), 4), vec![0, 2, 3, 1]);
        assert_eq!(order_along(&positions, None, 4), vec![0, 1, 2, 3]);
        assert_eq!(order_along(&positions[..2], Some([0.0, 0.0, 1.0]), 4), vec![0, 1, 2, 3]);
    }

    /// Two slices of two 16-bit voxels, each slice four bytes of `0..8`.
    fn two_slices(order: Vec<u32>) -> Volume {
        Volume {
            nx: 2,
            ny: 1,
            nz: 2,
            further: Vec::new(),
            channels: 1,
            form: SampleForm::S16LE,
            stored: 16,
            high: 15,
            planar: false,
            slices: vec![(0, 4), (4, 8)],
            encapsulated: false,
            positions: Vec::new(),
            spacing: None,
            orientation: None,
            order,
        }
    }

    /// Slices that are one run in their order are the bytes' own; slices out
    /// of order are copied in it.
    #[test]
    fn the_buffer_is_borrowed_in_order_and_copied_out_of_it() {
        let bytes: Vec<u8> = (0..8).collect();
        match two_slices(vec![0, 1]).buffer(&bytes).expect("native slices") {
            Cow::Borrowed(voxels) => assert_eq!(voxels, &bytes[..]),
            Cow::Owned(voxels) => panic!("slices in order were copied: {voxels:?}"),
        }
        let copied = two_slices(vec![1, 0]).buffer(&bytes).expect("native slices").into_owned();
        assert_eq!(copied, vec![4, 5, 6, 7, 0, 1, 2, 3]);
    }

    /// A NIfTI volume of two time points keeps time as a further dimension,
    /// lays out each time point's slices in turn, and places each slice by
    /// the sform.
    #[test]
    fn a_nifti_volume_places_each_slice_by_its_affine() {
        let n = Nifti {
            version: 1,
            big: false,
            single: true,
            dims: vec![2, 2, 3, 2],
            datatype: 4,
            bitpix: 16,
            spacing: vec![0.5, 0.5, 2.0, 1.0],
            qfac: 1.0,
            vox_offset: 352,
            slope: 1.0,
            inter: 0.0,
            units: 10,
            intent_code: 0,
            qform_code: 0,
            sform_code: 1,
            quatern: [0.0; 3],
            qoffset: [0.0; 3],
            srow: [[0.5, 0.0, 0.0, 10.0], [0.0, 0.5, 0.0, 20.0], [0.0, 0.0, 2.0, 30.0]],
            data: Some((352, 400)),
        };
        let v = from_nifti(&n).expect("an int16 volume");
        assert_eq!((v.nx, v.ny, v.nz, v.further.clone(), v.voxels()), (2, 2, 3, vec![2], 24));
        assert_eq!(v.slices.len(), 6);
        assert_eq!(v.slices[1], (360, 368));
        assert_eq!(v.positions[4], [10.0, 20.0, 32.0]);
        assert_eq!(v.spacing, Some([0.5, 0.5]));
        assert_eq!(v.orientation, Some([1.0, 0.0, 0.0, 0.0, 1.0, 0.0]));
    }
}

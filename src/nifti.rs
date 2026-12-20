//! NIfTI files: a volume of voxels behind a fixed header.
//!
//! A NIfTI-1 header is 348 bytes and a NIfTI-2 header 540, told apart by
//! their `magic`. The header's first field is its own length, which says the
//! file's byte order: read in the other order it is not 348 or 540. The
//! header gives the array's dimensions (`dim`: how many, then each one's
//! length, x first, up to seven), the type of each value (`datatype`), the
//! spacing along each dimension (`pixdim`), where the values start in a
//! single `.nii` file (`vox_offset`), a scaling of the values (`scl_slope`
//! and `scl_inter`), the units of the spacing (`xyzt_units`), and two
//! transforms placing the voxels in space, a rotation written as a
//! quaternion with an offset (`qform`) and an affine of three rows (`sform`),
//! each with a code saying which space it places them in. A single file's
//! `magic` is `n+1` or `n+2`; a header written beside its image file has
//! `ni1` or `ni2`. The values follow x fastest, then y, then z, then each
//! further dimension: the fourth is time, the fifth a value's components
//! (nifti1.h and nifti2.h of the NIfTI C library).
//!
//! A reading keeps where each value is written and never a copy of it.

use crate::samples::SampleForm;
use crate::spill::ReadError;

/// A NIfTI file's header as written, and where its values are.
#[derive(Clone, Debug, PartialEq)]
pub struct Nifti {
    /// 1 or 2.
    pub version: u8,
    pub big: bool,
    /// Whether the values are in this file, as `n+1` and `n+2` say, rather
    /// than in an image file beside it.
    pub single: bool,
    /// Each dimension's length, x first.
    pub dims: Vec<u64>,
    pub datatype: u16,
    pub bitpix: u16,
    /// The spacing along each dimension, as `pixdim` writes it.
    pub spacing: Vec<f64>,
    /// `pixdim[0]`: the sign of the third axis of the quaternion's rotation.
    pub qfac: f64,
    pub vox_offset: u64,
    pub slope: f64,
    pub inter: f64,
    /// The spacing's units: space in the low three bits, time in the next
    /// three.
    pub units: u8,
    pub intent_code: i32,
    pub qform_code: i32,
    pub sform_code: i32,
    pub quatern: [f64; 3],
    pub qoffset: [f64; 3],
    pub srow: [[f64; 4]; 3],
    /// The values' bytes in this file, where it holds them.
    pub data: Option<(usize, usize)>,
}

/// Whether `b` opens as a NIfTI file: the magic of a NIfTI-2 header, `n+2`
/// or `ni2` with its four check bytes, at byte 4, or of a NIfTI-1 header,
/// `n+1` or `ni1`, at byte 344.
#[must_use]
pub fn is_nifti(b: &[u8]) -> bool {
    version_of(b).is_some()
}

/// The version the magic gives.
fn version_of(b: &[u8]) -> Option<u8> {
    if matches!(b.get(4..12), Some(b"n+2\0\r\n\x1a\n" | b"ni2\0\r\n\x1a\n")) {
        Some(2)
    } else if matches!(b.get(344..348), Some(b"n+1\0" | b"ni1\0")) {
        Some(1)
    } else {
        None
    }
}

/// A reader of a header's fields in its byte order.
struct Fields<'a> {
    b: &'a [u8],
    big: bool,
}

impl Fields<'_> {
    fn raw<const N: usize>(&self, at: usize) -> [u8; N] {
        let mut out = [0u8; N];
        out.copy_from_slice(&self.b[at..at + N]);
        if self.big {
            out.reverse();
        }
        out
    }

    fn i16(&self, at: usize) -> i16 {
        i16::from_le_bytes(self.raw(at))
    }

    fn i32(&self, at: usize) -> i32 {
        i32::from_le_bytes(self.raw(at))
    }

    fn i64(&self, at: usize) -> i64 {
        i64::from_le_bytes(self.raw(at))
    }

    fn f32(&self, at: usize) -> f64 {
        f64::from(f32::from_le_bytes(self.raw(at)))
    }

    fn f64(&self, at: usize) -> f64 {
        f64::from_le_bytes(self.raw(at))
    }
}

/// `b` read as a NIfTI file.
///
/// # Errors
///
/// No NIfTI magic; a header the file cuts short, or whose length field reads
/// as its length in neither byte order; a dimension count outside 1 to 7 or a
/// dimension's length below 1; a type and bits that disagree or no type NIfTI
/// writes; a single file whose values start inside its header or run past
/// its end; each as [`ReadError::Invalid`].
pub fn read(b: &[u8]) -> Result<Nifti, ReadError> {
    read_nifti(b).map_err(ReadError::Invalid)
}

fn read_nifti(b: &[u8]) -> Result<Nifti, String> {
    let version = version_of(b).ok_or("no NIfTI-1 or NIfTI-2 magic")?;
    let (header, wanted) = if version == 1 { (348usize, 348i32) } else { (540, 540) };
    if b.len() < header {
        return Err(format!("a NIfTI-{version} header takes {header} bytes and the file holds {}", b.len()));
    }
    let raw = [b[0], b[1], b[2], b[3]];
    let big = match (i32::from_le_bytes(raw), i32::from_be_bytes(raw)) {
        (le, _) if le == wanted => false,
        (_, be) if be == wanted => true,
        (le, _) => return Err(format!("the header's length field reads {le}, not {wanted} in either byte order")),
    };
    let f = Fields { b, big };
    let single = if version == 1 { b[344..].starts_with(b"n+1") } else { b[4..].starts_with(b"n+2") };
    let (count, dims, datatype, bitpix, pixdim, vox_offset) = if version == 1 {
        let count = f.i16(40);
        let dims: Vec<i64> = (1..=7).map(|k| i64::from(f.i16(40 + 2 * k))).collect();
        let pixdim: Vec<f64> = (0..8).map(|k| f.f32(76 + 4 * k)).collect();
        (i64::from(count), dims, f.i16(70), f.i16(72), pixdim, f.f32(108))
    } else {
        let dims: Vec<i64> = (1..=7).map(|k| f.i64(16 + 8 * k)).collect();
        let pixdim: Vec<f64> = (0..8).map(|k| f.f64(104 + 8 * k)).collect();
        (f.i64(16), dims, f.i16(12), f.i16(14), pixdim, f.i64(168) as f64)
    };
    if !(1..=7).contains(&count) {
        return Err(format!("{count} dimensions; a NIfTI array has 1 to 7"));
    }
    let count = count as usize;
    let mut lengths = Vec::with_capacity(count);
    for (k, &d) in dims[..count].iter().enumerate() {
        let length = u64::try_from(d).map_err(|why| format!("dimension {} of length {d}: {why}", k + 1))?;
        if length == 0 {
            return Err(format!("dimension {} of length 0", k + 1));
        }
        lengths.push(length);
    }
    let datatype = u16::try_from(datatype).map_err(|why| format!("datatype {datatype}: {why}"))?;
    let bitpix = u16::try_from(bitpix).map_err(|why| format!("bitpix {bitpix}: {why}"))?;
    if type_bits(datatype) != Some(bitpix) {
        return Err(format!("datatype {datatype} with {bitpix} bits a voxel, which NIfTI does not pair"));
    }
    let (scaling, units, intent_code, qform_code, sform_code, quatern, qoffset, srow) = if version == 1 {
        let row = |at: usize| [f.f32(at), f.f32(at + 4), f.f32(at + 8), f.f32(at + 12)];
        (
            (f.f32(112), f.f32(116)),
            b[123],
            i32::from(f.i16(68)),
            i32::from(f.i16(252)),
            i32::from(f.i16(254)),
            [f.f32(256), f.f32(260), f.f32(264)],
            [f.f32(268), f.f32(272), f.f32(276)],
            [row(280), row(296), row(312)],
        )
    } else {
        let row = |at: usize| [f.f64(at), f.f64(at + 8), f.f64(at + 16), f.f64(at + 24)];
        (
            (f.f64(176), f.f64(184)),
            f.i32(500).to_le_bytes()[0],
            f.i32(504),
            f.i32(344),
            f.i32(348),
            [f.f64(352), f.f64(360), f.f64(368)],
            [f.f64(376), f.f64(384), f.f64(392)],
            [row(400), row(432), row(464)],
        )
    };
    let data = if single {
        if !(vox_offset.is_finite() && vox_offset >= header as f64) {
            return Err(format!("values at byte {vox_offset}, inside the {header}-byte header"));
        }
        let start = vox_offset as u64;
        let voxels = lengths.iter().try_fold(1u64, |n, &d| n.checked_mul(d)).ok_or("dimensions whose product overflows")?;
        let bytes = voxels.checked_mul(u64::from(bitpix)).map(|bits| bits.div_ceil(8)).ok_or("values whose length overflows")?;
        let end = start.checked_add(bytes).ok_or("values whose end overflows")?;
        if end > b.len() as u64 {
            return Err(format!("values from byte {start} to {end}, past the file's {} bytes", b.len()));
        }
        Some((start as usize, end as usize))
    } else {
        None
    };
    Ok(Nifti {
        version,
        big,
        single,
        spacing: pixdim[1..=count].to_vec(),
        qfac: pixdim[0],
        dims: lengths,
        datatype,
        bitpix,
        vox_offset: vox_offset as u64,
        slope: scaling.0,
        inter: scaling.1,
        units,
        intent_code,
        qform_code,
        sform_code,
        quatern,
        qoffset,
        srow,
        data,
    })
}

/// The bits a value of NIfTI datatype `datatype` takes, `None` for a code
/// NIfTI does not have.
fn type_bits(datatype: u16) -> Option<u16> {
    Some(match datatype {
        2 | 256 => 8,
        4 | 512 => 16,
        8 | 16 | 768 | 2304 => 32,
        32 | 64 | 1024 | 1280 => 64,
        128 => 24,
        1536 | 1792 => 128,
        2048 => 256,
        _ => return None,
    })
}

impl Nifti {
    /// The sample form of one channel of a voxel and how many channels a
    /// voxel has; `None` for a type with no sample form: 64-bit integers,
    /// complex values and 128-bit floats.
    #[must_use]
    pub fn form(&self) -> Option<(SampleForm, u32)> {
        let one = |bits: u32, signed: bool, float: bool| SampleForm::new(bits, signed, self.big, float);
        Some(match self.datatype {
            2 => (one(8, false, false)?, 1),
            256 => (one(8, true, false)?, 1),
            4 => (one(16, true, false)?, 1),
            512 => (one(16, false, false)?, 1),
            8 => (one(32, true, false)?, 1),
            768 => (one(32, false, false)?, 1),
            16 => (one(32, true, true)?, 1),
            64 => (one(64, true, true)?, 1),
            128 => (one(8, false, false)?, 3),
            2304 => (one(8, false, false)?, 4),
            _ => return None,
        })
    }

    /// The affine that places voxel `(i, j, k)` in space, three rows of four:
    /// the sform's rows where its code names a space, else the qform's
    /// rotation, scaled by the spacing and `qfac`, with its offset, where its
    /// code names one; `None` where neither does. A spacing that is not above
    /// zero scales by one, as the NIfTI C library reads it.
    #[must_use]
    pub fn affine(&self) -> Option<[[f64; 4]; 3]> {
        if self.sform_code > 0 {
            return Some(self.srow);
        }
        if self.qform_code <= 0 {
            return None;
        }
        let [b, c, d] = self.quatern;
        let a = (1.0 - (b * b + c * c + d * d)).max(0.0).sqrt();
        let r = [
            [a * a + b * b - c * c - d * d, 2.0 * (b * c - a * d), 2.0 * (b * d + a * c)],
            [2.0 * (b * c + a * d), a * a + c * c - b * b - d * d, 2.0 * (c * d - a * b)],
            [2.0 * (b * d - a * c), 2.0 * (c * d + a * b), a * a + d * d - c * c - b * b],
        ];
        let q = if self.qfac < 0.0 { -1.0 } else { 1.0 };
        let s = |k: usize| self.spacing.get(k).copied().filter(|&v| v > 0.0).unwrap_or(1.0);
        let scale = [s(0), s(1), s(2) * q];
        Some([0, 1, 2].map(|row| [r[row][0] * scale[0], r[row][1] * scale[1], r[row][2] * scale[2], self.qoffset[row]]))
    }
}

#[cfg(test)]
mod tests {
    use super::read;

    /// A single-file NIfTI-1 volume of two by two by two signed 16-bit
    /// voxels, spaced 0.5 by 0.5 by 2, its sform the diagonal of the spacing
    /// moved by (10, 20, 30), its fields written big-endian where `big`.
    fn file(big: bool) -> Vec<u8> {
        let mut b = vec![0u8; 352];
        let i16_at = |b: &mut Vec<u8>, at: usize, v: i16| b[at..at + 2].copy_from_slice(&if big { v.to_be_bytes() } else { v.to_le_bytes() });
        let f32_at = |b: &mut Vec<u8>, at: usize, v: f32| b[at..at + 4].copy_from_slice(&if big { v.to_be_bytes() } else { v.to_le_bytes() });
        b[0..4].copy_from_slice(&if big { 348i32.to_be_bytes() } else { 348i32.to_le_bytes() });
        for (k, d) in [3i16, 2, 2, 2, 1, 1, 1, 1].into_iter().enumerate() {
            i16_at(&mut b, 40 + 2 * k, d);
        }
        i16_at(&mut b, 70, 4);
        i16_at(&mut b, 72, 16);
        for (k, s) in [1.0f32, 0.5, 0.5, 2.0].into_iter().enumerate() {
            f32_at(&mut b, 76 + 4 * k, s);
        }
        f32_at(&mut b, 108, 352.0);
        i16_at(&mut b, 254, 1);
        for (row, values) in [[0.5f32, 0.0, 0.0, 10.0], [0.0, 0.5, 0.0, 20.0], [0.0, 0.0, 2.0, 30.0]].into_iter().enumerate() {
            for (c, v) in values.into_iter().enumerate() {
                f32_at(&mut b, 280 + 16 * row + 4 * c, v);
            }
        }
        b[344..348].copy_from_slice(b"n+1\0");
        for v in 0i16..8 {
            b.extend(if big { (v - 4).to_be_bytes() } else { (v - 4).to_le_bytes() });
        }
        b
    }

    /// The header reads in either byte order: its dimensions, the form of a
    /// voxel, where the values are and the sform as the affine.
    #[test]
    fn a_single_file_reads_in_either_byte_order() {
        for big in [false, true] {
            let b = file(big);
            let n = read(&b).unwrap_or_else(|why| panic!("big={big}: {why}"));
            assert_eq!((n.version, n.big, n.single), (1, big, true));
            assert_eq!(n.dims, vec![2, 2, 2]);
            assert_eq!(n.spacing, vec![0.5, 0.5, 2.0]);
            assert_eq!(n.data, Some((352, 368)));
            let (form, channels) = n.form().expect("int16 has a sample form");
            assert_eq!((form.label(), channels), (if big { "s16be" } else { "s16le" }.to_string(), 1));
            assert_eq!(n.affine(), Some([[0.5, 0.0, 0.0, 10.0], [0.0, 0.5, 0.0, 20.0], [0.0, 0.0, 2.0, 30.0]]));
        }
    }

    /// Values the header places past the file's end are refused.
    #[test]
    fn values_past_the_end_are_refused() {
        let mut b = file(false);
        b.truncate(360);
        let why = read(&b).expect_err("eight voxels in eight bytes").to_string();
        assert!(why.contains("past the file"), "{why}");
    }

    /// A file of the magic alone, as PRONOM's skeleton of NIfTI-1 is, opens
    /// as NIfTI and is refused by its length field.
    #[test]
    fn the_magic_alone_is_refused_by_the_length_field() {
        let mut b = vec![0u8; 348];
        b[344..348].copy_from_slice(b"n+1\0");
        assert!(super::is_nifti(&b));
        let why = read(&b).expect_err("a header of zeros").to_string();
        assert!(why.contains("length field reads 0"), "{why}");
    }
}

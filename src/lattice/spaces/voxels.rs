//! The volume bricks of [`crate::lattice::bricks`], timed: their making and
//! size, box readings from them against reading the boxes' samples, and
//! finds of a range from them against reading every sample, for whole, `f32`
//! and `f64` samples.

use crate::lattice::bricks::{Grid, VolumeBricks, VoxelReading, count_range, read_box};
use crate::lattice::spaces::best;
use crate::samples::SampleForm;

/// The value a whole sample maps to: the sample less 1,024, times 3/256, as
/// a CT volume's stored numbers map to its values. Each step is exact in an
/// `f32` and an `f64`, so numpy finds the same values.
fn mapped(sample: u16) -> f64 {
    (f64::from(sample) - 1024.0) * (3.0 / 256.0)
}

/// The boxes a timing reads: `count` boxes `side` voxels along each axis, or
/// as many as the volume holds along a shorter axis, placed at random from a
/// seed of the side, or the whole volume where `side` is 0.
fn timed_boxes(size: [usize; 3], side: usize, count: usize) -> Vec<([usize; 3], [usize; 3])> {
    let fit = size.map(|n| if side == 0 { n } else { side.min(n) });
    let mut state = side as u64 + 17;
    let mut next = |n: usize| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize % n
    };
    (0..count)
        .map(|_box| {
            let lo = [0, 1, 2].map(|axis| next(size[axis] - fit[axis] + 1));
            (lo, [0, 1, 2].map(|axis| lo[axis] + fit[axis]))
        })
        .collect()
}

/// A box's reading as the oracle reads it: its form and its fields.
fn fields(read: &VoxelReading) -> (&'static str, String) {
    match read {
        VoxelReading::Whole(read) => ("u16", format!("{}\t{}\t{}\t{}\t{}\t{}", read.count, read.sum, read.squares, read.least, read.most, read.repeats)),
        VoxelReading::Float(read) => (
            "f32",
            format!(
                "{}\t{:?}\t{:?}\t{:?}\t{:?}\t{}\t{}",
                read.count,
                read.sum.value(),
                read.squares.value(),
                read.least,
                read.most,
                read.unordered,
                read.repeats
            ),
        ),
        VoxelReading::Double(read) => (
            "f64",
            format!(
                "{}\t{:?}\t{:?}\t{:?}\t{:?}\t{}\t{}",
                read.count,
                read.sum.value(),
                read.squares.value(),
                read.least,
                read.most,
                read.unordered,
                read.repeats
            ),
        ),
    }
}

/// Times one form of a volume under `label`, a line each: the making and
/// size of its bricks, boxes of each side of `sides`, `count` of each, read
/// from the bricks and from the samples, and the voxels of each range found
/// from the bricks and by reading every sample. Every way is asserted to
/// agree, and a sample of the boxes' readings and each range's count are
/// printed for numpy to check.
fn time_form(label: &str, fixture: &str, grid: &Grid<'_>, sides: &[usize], count: usize, ranges: &[(&str, f64, f64)]) {
    let (making_ms, bricks) = best(|| VolumeBricks::of(grid));
    println!("arm\t{label}|bricks\t{making_ms:.3}");
    println!("size\t{label}|bricks_bytes\t{}", bricks.bytes());
    for &side in sides {
        let every = timed_boxes(grid.size(), side, if side == 0 { 3 } else { count });
        let at = if side == 0 { format!("{label}|whole") } else { format!("{label}|side_{side}") };
        let (scan_ms, by_scan) = best(|| every.iter().map(|&(lo, hi)| read_box(grid, lo, hi)).collect::<Vec<_>>());
        let (bricks_ms, by_bricks) = best(|| every.iter().map(|&(lo, hi)| bricks.reading(grid, lo, hi)).collect::<Result<Vec<_>, String>>());
        assert_eq!(by_bricks, Ok(by_scan.clone()), "{at}: boxes by the bricks");
        println!("arm\t{at}|boxes_bricks\t{bricks_ms:.3}");
        println!("arm\t{at}|boxes_scan\t{scan_ms:.3}");
        println!("boxes\t{at}\t{}", every.len());
        for (&(lo, hi), read) in every.iter().zip(&by_scan).step_by(50) {
            let (form, line) = fields(read);
            println!("box\t{fixture}\t{form}\t{} {} {}\t{} {} {}\t{line}", lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]);
        }
    }
    let (form, _whole) = fields(&bricks.whole());
    for &(range, low, high) in ranges {
        let at = format!("{label}|where_{range}");
        let (scan_ms, scanned) = best(|| count_range(grid, low, high));
        let (bricks_ms, found) = best(|| bricks.found(grid, low, high));
        assert_eq!(found, Ok(scanned), "{at}: found by the bricks");
        let (kept, of) = bricks.bricks_where(low, high);
        println!("arm\t{at}|bricks\t{bricks_ms:.3}");
        println!("arm\t{at}|scan\t{scan_ms:.3}");
        println!("kept\t{at}\t{} of {of} bricks", kept.len());
        println!("found\t{fixture}\t{form}\t{low:?}\t{high:?}\t{scanned}");
    }
}

/// Where each way of reading a box spends its time over the volumes the
/// list `TREX_T470_VOLUMES` names, a line each (a raw file of little-endian
/// u16 samples, x fastest, its shape beside it in a `.shape` file), for the
/// whole samples and for the `f32` and `f64` values they map to: the making
/// and size of the bricks, boxes of several sizes read from the bricks and
/// from the samples, and the voxels of four ranges found from the bricks and
/// by reading every sample. It prints a sample of the boxes' readings and
/// each range's count for numpy to check, and asserts that every way agrees.
#[test]
#[ignore = "a timing over the volumes TREX_T470_VOLUMES lists"]
fn where_box_readings_spend_their_time() {
    let list = std::env::var("TREX_T470_VOLUMES").expect("TREX_T470_VOLUMES names the list of volumes");
    let text = std::fs::read_to_string(&list).expect("the list reads");
    let form = |bits: u32, float: bool| SampleForm::new(bits, !float && bits > 16, false, float).expect("a form the samples cut makes");
    for fixture in text.lines().filter(|line| !line.trim().is_empty() && !line.starts_with('#')) {
        let name = std::path::Path::new(fixture).file_stem().expect("a fixture has a name").to_string_lossy().to_string();
        let shape = std::fs::read_to_string(format!("{fixture}.shape")).expect("the shape reads");
        let size: Vec<usize> = shape.split_whitespace().map(|n| n.parse().expect("a shape is three counts")).collect();
        let size = [size[0], size[1], size[2]];
        let bytes = std::fs::read(fixture).expect("the volume reads");
        let (pairs, rest) = bytes.as_chunks::<2>();
        assert!(rest.is_empty(), "{name}: the samples are whole");
        let held: Vec<u16> = pairs.iter().map(|&pair| u16::from_le_bytes(pair)).collect();
        println!("volume\t{name}\t{size:?}\t{} bytes", bytes.len());
        let ranges = [("none", 65_000u16, u16::MAX), ("high", 2_000, u16::MAX), ("low", 0, 500), ("floor", 880, 920)];
        let whole = Grid::new(&bytes, form(16, false), 1, 0, size).expect("the bytes hold the voxels");
        let whole_ranges: Vec<(&str, f64, f64)> = ranges.iter().map(|&(range, low, high)| (range, f64::from(low), f64::from(high))).collect();
        time_form(&format!("{name}|u16"), fixture, &whole, &[4, 16, 64, 128, 0], 1000, &whole_ranges);
        let mapped_ranges: Vec<(&str, f64, f64)> = ranges.iter().map(|&(range, low, high)| (range, mapped(low), mapped(high))).collect();
        let floats: Vec<u8> = held.iter().flat_map(|&sample| (mapped(sample) as f32).to_le_bytes()).collect();
        let float = Grid::new(&floats, form(32, true), 1, 0, size).expect("the bytes hold the voxels");
        time_form(&format!("{name}|f32"), fixture, &float, &[16, 64], 200, &mapped_ranges);
        let doubles: Vec<u8> = held.iter().flat_map(|&sample| mapped(sample).to_le_bytes()).collect();
        let double = Grid::new(&doubles, form(64, true), 1, 0, size).expect("the bytes hold the voxels");
        time_form(&format!("{name}|f64"), fixture, &double, &[16, 64], 200, &mapped_ranges);
    }
}

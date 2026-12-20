//! A volume's readings kept by bricks: each brick of [`BRICK`] voxels a side
//! read once, and each level above the join of each 2 x 2 x 2 group of the
//! level below, up to one node for the whole volume.
//!
//! A box of voxels splits along any of the three axes into two boxes, and a
//! reading keeps the volume's law when the reading of two boxes side by side,
//! along any axis, is the join of their readings. One join along every axis
//! with one identity commutes, by the Eckmann-Hilton argument, so a box's
//! reading is [`Commutative`]: how many voxels the box holds, the exact sums
//! of their samples and of their squares, the least and the greatest. A
//! reading of a voxel's neighbors, here whether it repeats the voxel to its
//! west, is read at the voxel, its neighbor read from the samples whether the
//! box holds it or not, and summed.
//!
//! A box's reading joins every node the box covers whole, from the top level
//! down, and reads the voxels of the bricks it cuts. A find of the voxels
//! whose samples are in a range reads the levels from the top down and passes
//! over each node whose least and greatest leave no room for the range, which
//! makes the bricks a min-max octree. A brick kept is read in short rows,
//! about three times the cost a voxel of one long read, so where the bricks a
//! find keeps hold over a quarter of the volume, the find reads the samples
//! whole instead.
//!
//! Whole samples sum in integers, `f32` samples in [`ExactSum`] and `f64`
//! samples in [`ExactSum64`], so a sum is the same whatever order the voxels
//! join in.

use crate::exact::{ExactSum, ExactSum64};
use crate::lattice::{Commutative, Monoid};
use crate::samples::SampleForm;

/// The voxels a brick holds along each axis: a brick is 8 x 8 x 8, 512
/// voxels.
pub const BRICK: usize = 8;

/// One channel of a volume's samples: the bytes, one voxel after another
/// along a row, then from row to row, then from slice to slice, each voxel
/// its channels' samples side by side; the form of a sample; and the voxels
/// along each axis, x first.
#[derive(Clone, Copy, Debug)]
pub struct Grid<'a> {
    bytes: &'a [u8],
    form: SampleForm,
    stride: usize,
    offset: usize,
    size: [usize; 3],
}

impl<'a> Grid<'a> {
    /// Channel `channel` of the volume `bytes` holds: `size` voxels along x,
    /// y and z, each `channels` samples of `form`.
    ///
    /// # Errors
    ///
    /// A channel past the last, or bytes that do not hold the voxels the size
    /// names, every one whole.
    pub fn new(bytes: &'a [u8], form: SampleForm, channels: usize, channel: usize, size: [usize; 3]) -> Result<Grid<'a>, String> {
        if channel >= channels {
            return Err(format!("channel {channel} of a volume of {channels} channels"));
        }
        let stride = channels * form.bytes();
        let Some(held) = size.iter().try_fold(stride, |held, &along| held.checked_mul(along)) else {
            return Err(format!("{size:?} voxels of {stride} bytes is more than memory addresses"));
        };
        if bytes.len() != held {
            return Err(format!("{} bytes for {size:?} voxels of {stride} bytes", bytes.len()));
        }
        Ok(Grid { bytes, form, stride, offset: channel * form.bytes(), size })
    }

    /// The voxels along x, y and z.
    #[must_use]
    pub fn size(&self) -> [usize; 3] {
        self.size
    }

    /// The form of a sample.
    #[must_use]
    pub fn form(&self) -> SampleForm {
        self.form
    }
}

/// How the bytes of a sample of one form read as a value.
trait Decode {
    /// The value a sample reads as.
    type Value: Copy + PartialEq;

    /// The sample whose first byte is `at` in `bytes`.
    fn decode(bytes: &[u8], at: usize) -> Self::Value;
}

/// Whole samples of `BYTES` bytes, signed or not, big-endian or little.
struct Whole<const BYTES: usize, const SIGNED: bool, const BIG: bool>;

impl<const BYTES: usize, const SIGNED: bool, const BIG: bool> Decode for Whole<BYTES, SIGNED, BIG> {
    type Value = i64;

    fn decode(bytes: &[u8], at: usize) -> i64 {
        let mut value = 0u64;
        for k in 0..BYTES {
            value = (value << 8) | u64::from(bytes[at + if BIG { k } else { BYTES - 1 - k }]);
        }
        if SIGNED {
            let unused = 64 - 8 * BYTES as u32;
            ((value << unused) as i64) >> unused
        } else {
            value as i64
        }
    }
}

/// `f32` samples, big-endian or little.
struct Float32<const BIG: bool>;

impl<const BIG: bool> Decode for Float32<BIG> {
    type Value = f32;

    fn decode(bytes: &[u8], at: usize) -> f32 {
        let word = [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
        if BIG { f32::from_be_bytes(word) } else { f32::from_le_bytes(word) }
    }
}

/// `f64` samples, big-endian or little.
struct Float64<const BIG: bool>;

impl<const BIG: bool> Decode for Float64<BIG> {
    type Value = f64;

    fn decode(bytes: &[u8], at: usize) -> f64 {
        let word: [u8; 8] = std::array::from_fn(|k| bytes[at + k]);
        if BIG { f64::from_be_bytes(word) } else { f64::from_le_bytes(word) }
    }
}

/// Runs `$body` with `$d` the decoder of the whole sample form `$form`.
macro_rules! by_whole_form {
    ($form:expr, $d:ident, $body:expr) => {{
        let form: SampleForm = $form;
        match (form.bytes(), form.signed(), form.big()) {
            (1, false, _big) => {
                type $d = Whole<1, false, false>;
                $body
            }
            (1, true, _big) => {
                type $d = Whole<1, true, false>;
                $body
            }
            (2, false, false) => {
                type $d = Whole<2, false, false>;
                $body
            }
            (2, false, true) => {
                type $d = Whole<2, false, true>;
                $body
            }
            (2, true, false) => {
                type $d = Whole<2, true, false>;
                $body
            }
            (2, true, true) => {
                type $d = Whole<2, true, true>;
                $body
            }
            (3, false, false) => {
                type $d = Whole<3, false, false>;
                $body
            }
            (3, false, true) => {
                type $d = Whole<3, false, true>;
                $body
            }
            (3, true, false) => {
                type $d = Whole<3, true, false>;
                $body
            }
            (3, true, true) => {
                type $d = Whole<3, true, true>;
                $body
            }
            (4, false, false) => {
                type $d = Whole<4, false, false>;
                $body
            }
            (4, false, true) => {
                type $d = Whole<4, false, true>;
                $body
            }
            (4, true, false) => {
                type $d = Whole<4, true, false>;
                $body
            }
            (4, true, true) => {
                type $d = Whole<4, true, true>;
                $body
            }
            (bytes, signed, big) => unreachable!("no whole sample form of {bytes} bytes, signed {signed}, big {big}"),
        }
    }};
}

/// A box's reading of the voxels of one kind of value.
pub trait Voxels: Commutative + Copy {
    /// The value a sample reads as.
    type Value: Copy + PartialEq;

    /// Reads one voxel of `value`, which repeats its west where `repeats`.
    fn add(&mut self, value: Self::Value, repeats: bool);

    /// Whether the box may hold a sample from `low` up to `high`, both
    /// included: true where its least and greatest leave room for one.
    fn may_hold(&self, low: f64, high: f64) -> bool;

    /// `value` as an `f64`, which holds every whole sample of up to 32 bits
    /// and every float exactly.
    fn wide(value: Self::Value) -> f64;
}

/// A box's reading of whole samples: how many voxels it holds, the sums of
/// their samples and of their squares, the least and the greatest, and how
/// many repeat the voxel to their west.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WholeVoxels {
    pub count: u64,
    pub sum: i128,
    pub squares: u128,
    pub least: i64,
    pub most: i64,
    pub repeats: u64,
}

impl Monoid for WholeVoxels {
    fn identity() -> Self {
        WholeVoxels { count: 0, sum: 0, squares: 0, least: i64::MAX, most: i64::MIN, repeats: 0 }
    }

    fn join(&self, later: &Self) -> Self {
        WholeVoxels {
            count: self.count + later.count,
            sum: self.sum + later.sum,
            squares: self.squares + later.squares,
            least: self.least.min(later.least),
            most: self.most.max(later.most),
            repeats: self.repeats + later.repeats,
        }
    }
}

impl Commutative for WholeVoxels {}

impl Voxels for WholeVoxels {
    type Value = i64;

    fn add(&mut self, value: i64, repeats: bool) {
        let magnitude = u128::from(value.unsigned_abs());
        self.count += 1;
        self.sum += i128::from(value);
        self.squares += magnitude * magnitude;
        self.least = self.least.min(value);
        self.most = self.most.max(value);
        self.repeats += u64::from(repeats);
    }

    fn may_hold(&self, low: f64, high: f64) -> bool {
        (self.least as f64) <= high && low <= (self.most as f64)
    }

    fn wide(value: i64) -> f64 {
        value as f64
    }
}

/// A box's reading of `f32` samples: how many voxels it holds, the exact sums
/// of their samples and of their squares, the least and the greatest of the
/// samples that are numbers, how many are not numbers, and how many repeat
/// the voxel to their west.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloatVoxels {
    pub count: u64,
    pub sum: ExactSum,
    pub squares: ExactSum,
    pub least: f32,
    pub most: f32,
    pub unordered: u64,
    pub repeats: u64,
}

impl Monoid for FloatVoxels {
    fn identity() -> Self {
        FloatVoxels {
            count: 0,
            sum: ExactSum::default(),
            squares: ExactSum::default(),
            least: f32::INFINITY,
            most: f32::NEG_INFINITY,
            unordered: 0,
            repeats: 0,
        }
    }

    fn join(&self, later: &Self) -> Self {
        FloatVoxels {
            count: self.count + later.count,
            sum: self.sum.join(&later.sum),
            squares: self.squares.join(&later.squares),
            least: self.least.min(later.least),
            most: self.most.max(later.most),
            unordered: self.unordered + later.unordered,
            repeats: self.repeats + later.repeats,
        }
    }
}

impl Commutative for FloatVoxels {}

impl Voxels for FloatVoxels {
    type Value = f32;

    fn add(&mut self, value: f32, repeats: bool) {
        self.count += 1;
        self.sum.add(value);
        self.squares.add_square(value);
        if value.is_nan() {
            self.unordered += 1;
        } else {
            self.least = self.least.min(value);
            self.most = self.most.max(value);
        }
        self.repeats += u64::from(repeats);
    }

    fn may_hold(&self, low: f64, high: f64) -> bool {
        f64::from(self.least) <= high && low <= f64::from(self.most)
    }

    fn wide(value: f32) -> f64 {
        f64::from(value)
    }
}

/// A box's reading of `f64` samples: how many voxels it holds, the exact sums
/// of their samples and of their `f64` squares, the least and the greatest of
/// the samples that are numbers, how many are not numbers, and how many
/// repeat the voxel to their west.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DoubleVoxels {
    pub count: u64,
    pub sum: ExactSum64,
    pub squares: ExactSum64,
    pub least: f64,
    pub most: f64,
    pub unordered: u64,
    pub repeats: u64,
}

impl Monoid for DoubleVoxels {
    fn identity() -> Self {
        DoubleVoxels {
            count: 0,
            sum: ExactSum64::default(),
            squares: ExactSum64::default(),
            least: f64::INFINITY,
            most: f64::NEG_INFINITY,
            unordered: 0,
            repeats: 0,
        }
    }

    fn join(&self, later: &Self) -> Self {
        DoubleVoxels {
            count: self.count + later.count,
            sum: self.sum.join(&later.sum),
            squares: self.squares.join(&later.squares),
            least: self.least.min(later.least),
            most: self.most.max(later.most),
            unordered: self.unordered + later.unordered,
            repeats: self.repeats + later.repeats,
        }
    }
}

impl Commutative for DoubleVoxels {}

impl Voxels for DoubleVoxels {
    type Value = f64;

    fn add(&mut self, value: f64, repeats: bool) {
        self.count += 1;
        self.sum.add(value);
        self.squares.add_square(value);
        if value.is_nan() {
            self.unordered += 1;
        } else {
            self.least = self.least.min(value);
            self.most = self.most.max(value);
        }
        self.repeats += u64::from(repeats);
    }

    fn may_hold(&self, low: f64, high: f64) -> bool {
        self.least <= high && low <= self.most
    }

    fn wide(value: f64) -> f64 {
        value
    }
}

/// The reading of the box from `lo` up to `hi` of `grid`, each voxel read
/// from its sample, a voxel's west read where the volume holds one.
fn scan<R: Voxels, D: Decode<Value = R::Value>>(grid: &Grid<'_>, lo: [usize; 3], hi: [usize; 3]) -> R {
    let [nx, ny, _nz] = grid.size;
    let mut read = R::identity();
    if (0..3).any(|axis| lo[axis] >= hi[axis]) {
        return read;
    }
    for z in lo[2]..hi[2] {
        for y in lo[1]..hi[1] {
            let row = (z * ny + y) * nx;
            let sample = |x: usize| D::decode(grid.bytes, (row + x) * grid.stride + grid.offset);
            let mut west = if lo[0] > 0 { Some(sample(lo[0] - 1)) } else { None };
            for x in lo[0]..hi[0] {
                let value = sample(x);
                read.add(value, west == Some(value));
                west = Some(value);
            }
        }
    }
    read
}

/// How many voxels of the box from `lo` up to `hi` of `grid` hold a sample
/// from `low` up to `high`, both included.
fn count_in<R: Voxels, D: Decode<Value = R::Value>>(grid: &Grid<'_>, lo: [usize; 3], hi: [usize; 3], low: f64, high: f64) -> u64 {
    let [nx, ny, _nz] = grid.size;
    let mut found = 0;
    for z in lo[2]..hi[2] {
        for y in lo[1]..hi[1] {
            let row = (z * ny + y) * nx;
            for x in lo[0]..hi[0] {
                let value = R::wide(D::decode(grid.bytes, (row + x) * grid.stride + grid.offset));
                found += u64::from((low..=high).contains(&value));
            }
        }
    }
    found
}

/// One level of a pyramid of bricks: a reading for each node, x fastest, and
/// how many nodes it holds along each axis.
#[derive(Clone, Debug)]
struct Level<R> {
    readings: Vec<R>,
    counts: [usize; 3],
}

impl<R> Level<R> {
    /// The place of node `at` among the readings.
    fn place(&self, at: [usize; 3]) -> usize {
        (at[2] * self.counts[1] + at[1]) * self.counts[0] + at[0]
    }
}

/// The nodes of the level below that node `at` of a pyramid's level joins:
/// up to 2 x 2 x 2 of them, those inside the `counts` the level below holds.
fn children(at: [usize; 3], counts: [usize; 3]) -> impl Iterator<Item = [usize; 3]> {
    (0..8)
        .map(move |d| [2 * at[0] + (d & 1), 2 * at[1] + ((d >> 1) & 1), 2 * at[2] + (d >> 2)])
        .filter(move |child| (0..3).all(|axis| child[axis] < counts[axis]))
}

/// The box of brick `brick`, x fastest, of a first level of `counts` bricks
/// over a volume of `size`: the last bricks along an axis end where the
/// volume does.
fn brick_box(brick: usize, counts: [usize; 3], size: [usize; 3]) -> ([usize; 3], [usize; 3]) {
    let at = [brick % counts[0], (brick / counts[0]) % counts[1], brick / (counts[0] * counts[1])];
    let lo = at.map(|a| a * BRICK);
    (lo, [0, 1, 2].map(|axis| (lo[axis] + BRICK).min(size[axis])))
}

/// A volume's readings kept by bricks of [`BRICK`] voxels a side: the first
/// level a reading for each brick, the last bricks along an axis short where
/// the volume ends inside them, and each level above a reading of each 2 x 2
/// x 2 group of the nodes below it, up to one node for the whole volume.
#[derive(Clone, Debug)]
struct Bricks<R> {
    levels: Vec<Level<R>>,
}

impl<R: Voxels> Bricks<R> {
    /// The bricks of `grid`, its samples read by `D`, the first level read
    /// across the cores.
    fn of<D: Decode<Value = R::Value>>(grid: &Grid<'_>) -> Bricks<R> {
        let size = grid.size;
        let counts = size.map(|n| n.div_ceil(BRICK));
        let mut first = vec![R::identity(); counts[0] * counts[1] * counts[2]];
        // A plan counts its items in a u32, and past that the count only sizes how
        // the work is shared, so it stops there.
        let batch = first.len().min(u32::MAX as usize) as u32;
        let plan = flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut first, 1, |base, readings| {
            for (k, reading) in readings.iter_mut().enumerate() {
                let (lo, hi) = brick_box(base + k, counts, size);
                *reading = scan::<R, D>(grid, lo, hi);
            }
        });
        let mut levels = vec![Level { readings: first, counts }];
        while levels[levels.len() - 1].counts.iter().any(|&count| count > 1) {
            let below = &levels[levels.len() - 1];
            let counts = below.counts.map(|count| count.div_ceil(2));
            let mut readings = Vec::with_capacity(counts[0] * counts[1] * counts[2]);
            for k in 0..counts[2] {
                for j in 0..counts[1] {
                    for i in 0..counts[0] {
                        readings.push(children([i, j, k], below.counts).fold(R::identity(), |joined, child| joined.join(&below.readings[below.place(child)])));
                    }
                }
            }
            levels.push(Level { readings, counts });
        }
        Bricks { levels }
    }

    /// The nodes of the top level, x fastest.
    fn top(&self) -> impl Iterator<Item = [usize; 3]> {
        let counts = self.levels[self.levels.len() - 1].counts;
        (0..counts[0] * counts[1] * counts[2]).map(move |node| [node % counts[0], (node / counts[0]) % counts[1], node / (counts[0] * counts[1])])
    }

    /// The reading of the whole volume: the top level's.
    fn whole(&self) -> R {
        let top = &self.levels[self.levels.len() - 1];
        top.readings.iter().fold(R::identity(), |joined, reading| joined.join(reading))
    }

    /// The reading of the box from `lo` up to `hi`: each node whose voxels
    /// are all inside the box is joined whole, from the top level down, and
    /// each brick the box cuts is read from its samples. A box of a brick's
    /// voxels or fewer is read from its samples alone, which is faster than
    /// the walk down to its bricks.
    fn reading<D: Decode<Value = R::Value>>(&self, grid: &Grid<'_>, lo: [usize; 3], hi: [usize; 3]) -> R {
        let voxels: usize = (0..3).map(|axis| hi[axis].saturating_sub(lo[axis])).product();
        if voxels <= BRICK * BRICK * BRICK {
            return scan::<R, D>(grid, lo, hi);
        }
        let mut read = R::identity();
        for at in self.top() {
            self.descend::<D>(grid, self.levels.len() - 1, at, (lo, hi), &mut read);
        }
        read
    }

    /// Joins into `read` the part of the box `(lo, hi)` the node `at` of level
    /// `level` covers.
    fn descend<D: Decode<Value = R::Value>>(&self, grid: &Grid<'_>, level: usize, at: [usize; 3], (lo, hi): ([usize; 3], [usize; 3]), read: &mut R) {
        let side = BRICK << level;
        let from = at.map(|a| a * side);
        let to = [0, 1, 2].map(|axis| (from[axis] + side).min(grid.size[axis]));
        let cut_lo = [0, 1, 2].map(|axis| from[axis].max(lo[axis]));
        let cut_hi = [0, 1, 2].map(|axis| to[axis].min(hi[axis]));
        if (0..3).any(|axis| cut_lo[axis] >= cut_hi[axis]) {
            return;
        }
        let nodes = &self.levels[level];
        if cut_lo == from && cut_hi == to {
            *read = read.join(&nodes.readings[nodes.place(at)]);
            return;
        }
        if level == 0 {
            *read = read.join(&scan::<R, D>(grid, cut_lo, cut_hi));
            return;
        }
        for child in children(at, self.levels[level - 1].counts) {
            self.descend::<D>(grid, level - 1, child, (lo, hi), read);
        }
    }

    /// The bricks of the first level, by place, x fastest, that may hold a
    /// sample from `low` up to `high`: the levels are read from the top down,
    /// and a node whose least and greatest leave no room for one is passed
    /// over with every brick below it.
    fn bricks_where(&self, low: f64, high: f64) -> Vec<usize> {
        let top = self.levels.len() - 1;
        let mut ahead: Vec<(usize, [usize; 3])> = self.top().map(|at| (top, at)).collect();
        let mut kept = Vec::new();
        while let Some((level, at)) = ahead.pop() {
            let nodes = &self.levels[level];
            if !nodes.readings[nodes.place(at)].may_hold(low, high) {
                continue;
            }
            if level == 0 {
                kept.push(nodes.place(at));
                continue;
            }
            ahead.extend(children(at, self.levels[level - 1].counts).map(|child| (level - 1, child)));
        }
        kept
    }

    /// How many voxels hold a sample from `low` up to `high`, both included:
    /// the samples of each brick that may hold one are read, or every sample
    /// where those bricks hold over a quarter of the volume.
    fn found<D: Decode<Value = R::Value>>(&self, grid: &Grid<'_>, low: f64, high: f64) -> u64 {
        let kept = self.bricks_where(low, high);
        let bricks = &self.levels[0];
        if kept.len() * 4 > bricks.readings.len() {
            return count_in::<R, D>(grid, [0, 0, 0], grid.size, low, high);
        }
        kept.into_iter()
            .map(|brick| {
                let (lo, hi) = brick_box(brick, bricks.counts, grid.size);
                count_in::<R, D>(grid, lo, hi, low, high)
            })
            .sum()
    }

    /// The bytes the readings take, every level's.
    fn bytes(&self) -> usize {
        self.levels.iter().map(|level| level.readings.capacity() * size_of::<R>()).sum()
    }
}

/// The bricks of each kind of value.
#[derive(Clone, Debug)]
enum Kept {
    Whole(Bricks<WholeVoxels>),
    Float(Bricks<FloatVoxels>),
    Double(Bricks<DoubleVoxels>),
}

/// A box's reading, by the kind of value the volume's samples read as. An
/// `f64` reading holds two sums of 34 words each, so it is held apart.
#[derive(Clone, Debug, PartialEq)]
pub enum VoxelReading {
    /// Whole samples, signed or not, of 8 to 32 bits.
    Whole(WholeVoxels),
    /// `f32` samples.
    Float(FloatVoxels),
    /// `f64` samples.
    Double(Box<DoubleVoxels>),
}

/// The reading of the box from `lo` up to `hi` of `grid`, read from its
/// samples with no bricks kept.
#[must_use]
pub fn read_box(grid: &Grid<'_>, lo: [usize; 3], hi: [usize; 3]) -> VoxelReading {
    match (grid.form.float(), grid.form.big(), grid.form.bytes()) {
        (true, false, 4) => VoxelReading::Float(scan::<FloatVoxels, Float32<false>>(grid, lo, hi)),
        (true, true, 4) => VoxelReading::Float(scan::<FloatVoxels, Float32<true>>(grid, lo, hi)),
        (true, false, _eight) => VoxelReading::Double(Box::new(scan::<DoubleVoxels, Float64<false>>(grid, lo, hi))),
        (true, true, _eight) => VoxelReading::Double(Box::new(scan::<DoubleVoxels, Float64<true>>(grid, lo, hi))),
        (false, _big, _bytes) => VoxelReading::Whole(by_whole_form!(grid.form, D, scan::<WholeVoxels, D>(grid, lo, hi))),
    }
}

/// How many voxels of `grid` hold a sample from `low` up to `high`, both
/// included, read from its samples with no bricks kept.
#[must_use]
pub fn count_range(grid: &Grid<'_>, low: f64, high: f64) -> u64 {
    let (lo, hi) = ([0, 0, 0], grid.size);
    match (grid.form.float(), grid.form.big(), grid.form.bytes()) {
        (true, false, 4) => count_in::<FloatVoxels, Float32<false>>(grid, lo, hi, low, high),
        (true, true, 4) => count_in::<FloatVoxels, Float32<true>>(grid, lo, hi, low, high),
        (true, false, _eight) => count_in::<DoubleVoxels, Float64<false>>(grid, lo, hi, low, high),
        (true, true, _eight) => count_in::<DoubleVoxels, Float64<true>>(grid, lo, hi, low, high),
        (false, _big, _bytes) => by_whole_form!(grid.form, D, count_in::<WholeVoxels, D>(grid, lo, hi, low, high)),
    }
}

/// A volume's readings kept by bricks of [`BRICK`] voxels a side, made from
/// one channel of its samples, for any sample form.
#[derive(Clone, Debug)]
pub struct VolumeBricks {
    form: SampleForm,
    size: [usize; 3],
    kept: Kept,
}

impl VolumeBricks {
    /// The bricks of `grid`, each brick read across the cores.
    #[must_use]
    pub fn of(grid: &Grid<'_>) -> VolumeBricks {
        let kept = match (grid.form.float(), grid.form.big(), grid.form.bytes()) {
            (true, false, 4) => Kept::Float(Bricks::of::<Float32<false>>(grid)),
            (true, true, 4) => Kept::Float(Bricks::of::<Float32<true>>(grid)),
            (true, false, _eight) => Kept::Double(Bricks::of::<Float64<false>>(grid)),
            (true, true, _eight) => Kept::Double(Bricks::of::<Float64<true>>(grid)),
            (false, _big, _bytes) => Kept::Whole(by_whole_form!(grid.form, D, Bricks::of::<D>(grid))),
        };
        VolumeBricks { form: grid.form, size: grid.size, kept }
    }

    /// Whether `grid` is the one the bricks were made of, by its form and
    /// size.
    fn check(&self, grid: &Grid<'_>) -> Result<(), String> {
        if grid.form != self.form || grid.size != self.size {
            return Err(format!(
                "bricks of {:?} voxels of {} read against {:?} voxels of {}",
                self.size,
                self.form.label(),
                grid.size,
                grid.form.label()
            ));
        }
        Ok(())
    }

    /// The reading of the box from `lo` up to `hi` of `grid`, the volume the
    /// bricks were made of: every node the box covers whole joined, from the
    /// top level down, and the voxels of the bricks it cuts read.
    ///
    /// # Errors
    ///
    /// A grid of another form or size than the bricks were made of.
    pub fn reading(&self, grid: &Grid<'_>, lo: [usize; 3], hi: [usize; 3]) -> Result<VoxelReading, String> {
        self.check(grid)?;
        Ok(match &self.kept {
            Kept::Whole(bricks) => VoxelReading::Whole(by_whole_form!(grid.form, D, bricks.reading::<D>(grid, lo, hi))),
            Kept::Float(bricks) if grid.form.big() => VoxelReading::Float(bricks.reading::<Float32<true>>(grid, lo, hi)),
            Kept::Float(bricks) => VoxelReading::Float(bricks.reading::<Float32<false>>(grid, lo, hi)),
            Kept::Double(bricks) if grid.form.big() => VoxelReading::Double(Box::new(bricks.reading::<Float64<true>>(grid, lo, hi))),
            Kept::Double(bricks) => VoxelReading::Double(Box::new(bricks.reading::<Float64<false>>(grid, lo, hi))),
        })
    }

    /// How many voxels of `grid`, the volume the bricks were made of, hold a
    /// sample from `low` up to `high`, both included: the bricks that may
    /// hold one read, or every sample where they hold over a quarter of the
    /// volume.
    ///
    /// # Errors
    ///
    /// A grid of another form or size than the bricks were made of.
    pub fn found(&self, grid: &Grid<'_>, low: f64, high: f64) -> Result<u64, String> {
        self.check(grid)?;
        Ok(match &self.kept {
            Kept::Whole(bricks) => by_whole_form!(grid.form, D, bricks.found::<D>(grid, low, high)),
            Kept::Float(bricks) if grid.form.big() => bricks.found::<Float32<true>>(grid, low, high),
            Kept::Float(bricks) => bricks.found::<Float32<false>>(grid, low, high),
            Kept::Double(bricks) if grid.form.big() => bricks.found::<Float64<true>>(grid, low, high),
            Kept::Double(bricks) => bricks.found::<Float64<false>>(grid, low, high),
        })
    }

    /// The bricks, by place, x fastest, that may hold a sample from `low` up
    /// to `high`, and how many bricks there are.
    #[must_use]
    pub fn bricks_where(&self, low: f64, high: f64) -> (Vec<usize>, usize) {
        match &self.kept {
            Kept::Whole(bricks) => (bricks.bricks_where(low, high), bricks.levels[0].readings.len()),
            Kept::Float(bricks) => (bricks.bricks_where(low, high), bricks.levels[0].readings.len()),
            Kept::Double(bricks) => (bricks.bricks_where(low, high), bricks.levels[0].readings.len()),
        }
    }

    /// The reading of the whole volume, the top level's.
    #[must_use]
    pub fn whole(&self) -> VoxelReading {
        match &self.kept {
            Kept::Whole(bricks) => VoxelReading::Whole(bricks.whole()),
            Kept::Float(bricks) => VoxelReading::Float(bricks.whole()),
            Kept::Double(bricks) => VoxelReading::Double(Box::new(bricks.whole())),
        }
    }

    /// The bytes the readings take, every level's.
    #[must_use]
    pub fn bytes(&self) -> usize {
        match &self.kept {
            Kept::Whole(bricks) => bricks.bytes(),
            Kept::Float(bricks) => bricks.bytes(),
            Kept::Double(bricks) => bricks.bytes(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lattice::assert_commutes;

    /// A value of a volume: a whole sample or a float, as the test makes it.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Value {
        Whole(i64),
        Float(f64),
    }

    /// The forms the tests read, each with the least and greatest whole value
    /// it holds, and none for a float.
    fn forms() -> Vec<(SampleForm, Option<(i64, i64)>)> {
        let form = |bits, signed, big, float| SampleForm::new(bits, signed, big, float).expect("a form the samples cut makes");
        vec![
            (form(8, false, false, false), Some((0, 255))),
            (form(8, true, false, false), Some((-128, 127))),
            (form(16, false, false, false), Some((0, 65_535))),
            (form(16, true, true, false), Some((-32_768, 32_767))),
            (form(24, false, false, false), Some((0, (1 << 24) - 1))),
            (form(24, true, true, false), Some((-(1 << 23), (1 << 23) - 1))),
            (form(32, false, true, false), Some((0, u32::MAX.into()))),
            (form(32, true, false, false), Some((i32::MIN.into(), i32::MAX.into()))),
            (form(32, true, false, true), None),
            (form(32, true, true, true), None),
            (form(64, true, false, true), None),
            (form(64, true, true, true), None),
        ]
    }

    /// The values of `count` voxels from `seed`: runs of one value broken at
    /// random, inside `range` for whole samples; for floats, values of every
    /// size, with values that are not finite numbers and a negative zero among
    /// them.
    fn values(count: usize, range: Option<(i64, i64)>, seed: u64) -> Vec<Value> {
        let mut state = seed;
        let mut value = match range {
            Some(_range) => Value::Whole(0),
            None => Value::Float(0.0),
        };
        (0..count)
            .map(|k| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                if (state >> 60) < 6 {
                    value = match range {
                        Some((least, most)) => Value::Whole(least + ((state >> 20) % (most - least + 1) as u64) as i64),
                        None => Value::Float(match k % 97 {
                            0 => f64::NAN,
                            1 => f64::INFINITY,
                            2 => f64::NEG_INFINITY,
                            3 => -0.0,
                            _ => ((state >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * 2f64.powi((state % 40) as i32 - 20),
                        }),
                    };
                }
                value
            })
            .collect()
    }

    /// The bytes of `values` as `channels` channels of `form`, each value in
    /// channel `channel` and the other channels holding values of their own.
    fn bytes_of(values: &[Value], form: SampleForm, channels: usize, channel: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(values.len() * channels * form.bytes());
        for (k, &value) in values.iter().enumerate() {
            for other in 0..channels {
                let value = if other == channel { value } else { values[(k * 7 + other) % values.len()] };
                let mut sample = match value {
                    Value::Whole(whole) => whole.to_le_bytes()[..form.bytes()].to_vec(),
                    Value::Float(float) if form.bytes() == 4 => (float as f32).to_le_bytes().to_vec(),
                    Value::Float(float) => float.to_le_bytes().to_vec(),
                };
                if form.big() {
                    sample.reverse();
                }
                out.extend_from_slice(&sample);
            }
        }
        out
    }

    /// The reading of the box from `lo` up to `hi` of `values`, a volume of
    /// `size`, read straight from the values as `form` holds them, for the
    /// bricks to agree with.
    fn by_hand(values: &[Value], form: SampleForm, size: [usize; 3], lo: [usize; 3], hi: [usize; 3]) -> VoxelReading {
        let held = |value: Value| match value {
            Value::Float(float) if form.bytes() == 4 => Value::Float(f64::from(float as f32)),
            other => other,
        };
        let (mut whole, mut float, mut double) = (WholeVoxels::identity(), FloatVoxels::identity(), DoubleVoxels::identity());
        for z in lo[2]..hi[2] {
            for y in lo[1]..hi[1] {
                for x in lo[0]..hi[0] {
                    let at = (z * size[1] + y) * size[0] + x;
                    let value = held(values[at]);
                    let repeats = x > 0 && held(values[at - 1]) == value;
                    match value {
                        Value::Whole(v) => whole.add(v, repeats),
                        Value::Float(v) if form.bytes() == 4 => float.add(v as f32, repeats),
                        Value::Float(v) => double.add(v, repeats),
                    }
                }
            }
        }
        match (form.float(), form.bytes()) {
            (false, _bytes) => VoxelReading::Whole(whole),
            (true, 4) => VoxelReading::Float(float),
            (true, _eight) => VoxelReading::Double(Box::new(double)),
        }
    }

    /// Boxes inside a volume of `size` from `seed`, of every shape, with the
    /// whole volume and an empty box.
    fn boxes(size: [usize; 3], seed: u64, count: usize) -> Vec<([usize; 3], [usize; 3])> {
        let mut state = seed;
        let mut next = |n: usize| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as usize % n
        };
        let mut every: Vec<([usize; 3], [usize; 3])> = (0..count)
            .map(|_box| {
                let a = [0, 1, 2].map(|axis| next(size[axis] + 1));
                let b = [0, 1, 2].map(|axis| next(size[axis] + 1));
                ([0, 1, 2].map(|axis| a[axis].min(b[axis])), [0, 1, 2].map(|axis| a[axis].max(b[axis])))
            })
            .collect();
        every.push(([0, 0, 0], size));
        every.push(([1, 1, 1], [1, 1, 1]));
        every
    }

    /// A box's reading from the bricks is what reading its values gives, for
    /// every form the samples cut makes of each kind, big-endian and little,
    /// one channel of three and a channel alone, in volumes whose last
    /// bricks are short, in a volume one voxel deep, an image, and in a
    /// volume of one voxel; and the top level holds the whole volume's.
    #[test]
    fn a_box_reads_from_the_bricks_as_its_values_do() {
        for (form, range) in forms() {
            for size in [[37, 29, 23], [16, 16, 16], [100, 70, 1], [1, 1, 1], [65, 3, 40]] {
                let held = values(size[0] * size[1] * size[2], range, size[0] as u64 + u64::from(form.code()));
                for (channels, channel) in [(1, 0), (3, 1)] {
                    let bytes = bytes_of(&held, form, channels, channel);
                    let grid = Grid::new(&bytes, form, channels, channel, size).expect("the bytes hold the voxels");
                    let bricks = VolumeBricks::of(&grid);
                    assert_eq!(bricks.whole(), by_hand(&held, form, size, [0, 0, 0], size), "{}: {size:?}, the whole", form.label());
                    for (lo, hi) in boxes(size, 9, 120) {
                        let want = by_hand(&held, form, size, lo, hi);
                        let read = bricks.reading(&grid, lo, hi).expect("the grid the bricks were made of");
                        assert_eq!(read, want, "{}: {size:?}, {lo:?}..{hi:?}", form.label());
                        assert_eq!(read_box(&grid, lo, hi), want, "{}: {size:?}, {lo:?}..{hi:?} from the samples", form.label());
                    }
                }
            }
        }
    }

    /// The bricks find the voxels of a range that reading the values finds,
    /// for a range of values no voxel has, a narrow one, a wide one that keeps most
    /// bricks and so reads every sample, and one past every value.
    #[test]
    fn the_bricks_find_what_reading_the_values_finds() {
        for (form, range) in forms() {
            let size = [37, 29, 23];
            let held = values(size[0] * size[1] * size[2], range, 5 + u64::from(form.code()));
            let bytes = bytes_of(&held, form, 1, 0);
            let grid = Grid::new(&bytes, form, 1, 0, size).expect("the bytes hold the voxels");
            let bricks = VolumeBricks::of(&grid);
            let wide = |value: Value| match value {
                Value::Whole(v) => v as f64,
                Value::Float(v) if form.bytes() == 4 => f64::from(v as f32),
                Value::Float(v) => v,
            };
            let (least, most) = match range {
                Some((least, most)) => (least as f64, most as f64),
                None => (-1.0e6, 1.0e6),
            };
            let middle = least + (most - least) / 2.0;
            for (low, high) in [(most + 1.0, most + 2.0), (middle, middle + (most - least) / 100.0), (least, most), (f64::NEG_INFINITY, f64::INFINITY), (2.0, 1.0)] {
                let want = held.iter().filter(|&&value| (low..=high).contains(&wide(value))).count() as u64;
                assert_eq!(bricks.found(&grid, low, high), Ok(want), "{}: {low} to {high}", form.label());
                assert_eq!(count_range(&grid, low, high), want, "{}: {low} to {high} from the samples", form.label());
            }
        }
    }

    /// The readings of boxes that cut a volume into parts keep the
    /// [`Commutative`] law, and the parts join to the whole volume's reading
    /// in any order.
    #[test]
    fn readings_of_boxes_keep_the_commutative_law() {
        for (form, range) in forms() {
            let size = [21, 18, 9];
            let held = values(size[0] * size[1] * size[2], range, 77 + u64::from(form.code()));
            let bytes = bytes_of(&held, form, 1, 0);
            let grid = Grid::new(&bytes, form, 1, 0, size).expect("the bytes hold the voxels");
            let bricks = VolumeBricks::of(&grid);
            let mut parts = Vec::new();
            for (x0, x1) in [(0, 7), (7, 21)] {
                for (y0, y1) in [(0, 9), (9, 18)] {
                    for (z0, z1) in [(0, 4), (4, 9)] {
                        parts.push(bricks.reading(&grid, [x0, y0, z0], [x1, y1, z1]).expect("the grid the bricks were made of"));
                    }
                }
            }
            match parts.as_slice() {
                [VoxelReading::Whole(_), ..] => {
                    let parts: Vec<WholeVoxels> = parts.iter().filter_map(|part| if let VoxelReading::Whole(read) = part { Some(*read) } else { None }).collect();
                    assert_commutes(&parts, 1);
                    assert_eq!(VoxelReading::Whole(parts.iter().fold(WholeVoxels::identity(), |joined, part| joined.join(part))), bricks.whole());
                }
                [VoxelReading::Float(_), ..] => {
                    let parts: Vec<FloatVoxels> = parts.iter().filter_map(|part| if let VoxelReading::Float(read) = part { Some(*read) } else { None }).collect();
                    assert_commutes(&parts, 2);
                    assert_eq!(VoxelReading::Float(parts.iter().fold(FloatVoxels::identity(), |joined, part| joined.join(part))), bricks.whole());
                }
                [VoxelReading::Double(_), ..] => {
                    let parts: Vec<DoubleVoxels> = parts.iter().filter_map(|part| if let VoxelReading::Double(read) = part { Some(**read) } else { None }).collect();
                    assert_commutes(&parts, 3);
                    assert_eq!(VoxelReading::Double(Box::new(parts.iter().fold(DoubleVoxels::identity(), |joined, part| joined.join(part)))), bricks.whole());
                }
                [] => panic!("a volume cut into eight parts has parts"),
            }
        }
    }

    /// A grid refuses bytes that do not hold its voxels and a channel past
    /// the last, and bricks refuse a grid of another form or size.
    #[test]
    fn a_grid_and_its_bricks_refuse_what_does_not_fit() {
        let form = SampleForm::new(16, false, false, false).expect("u16 is a form");
        assert!(Grid::new(&[0; 7], form, 1, 0, [2, 2, 1]).is_err(), "seven bytes do not hold four u16 voxels");
        assert!(Grid::new(&[0; 8], form, 1, 1, [2, 2, 1]).is_err(), "a channel past the last");
        assert!(Grid::new(&[0; 8], form, 1, 0, [usize::MAX, 2, 2]).is_err(), "a size past memory");
        let bytes = [0u8; 16];
        let grid = Grid::new(&bytes, form, 1, 0, [2, 2, 2]).expect("eight u16 voxels");
        let other = Grid::new(&bytes, form, 1, 0, [4, 2, 1]).expect("eight u16 voxels of another shape");
        let bricks = VolumeBricks::of(&grid);
        assert!(bricks.reading(&other, [0, 0, 0], [1, 1, 1]).is_err(), "a grid of another size");
        assert_eq!(bricks.found(&grid, 0.0, 0.0), Ok(8));
    }
}

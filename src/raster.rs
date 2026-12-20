//! The raster lens: trex's axes read over pixels.
//!
//! trex reads a byte stream as tokens and its axes as readings of a token in
//! its context: how big it is, which way the stream is heading, what form a
//! span has, where the past stops predicting the future. An image is the same
//! kind of object laid in a plane. A pixel is a token - its samples are its
//! bytes - and a token's context is no longer the tokens before it in a line
//! but the pixels before it in the plane: the causal neighborhood, the row so
//! far and the rows above. This module reads the axes there.
//!
//! | axis          | over tokens                       | over pixels                                   |
//! |---------------|-----------------------------------|-----------------------------------------------|
//! | magnitude     | a value's order of magnitude      | the local change's order of magnitude          |
//! | flow          | which way a signal heads, how fast | the gradient's direction and size, through the plane's reflection group |
//! | shape         | a span's silhouette               | which neighbors are above a prediction         |
//! | seam          | where the past stops predicting   | which way an edge runs, from the row and the column energies |
//! | observation   | how much the vantage changes a reading | how far apart predictors from different sides land |
//! | stress        | how long a structure is held open | how long a run has been held                  |
//! | spectral      | the stream's texture over time    | a leaky integral of the error along the scan  |
//! | echo          | where content recurs              | the neighborhood's content address            |
//! | role          | a token's part in its structure   | a sample's channel                            |
//!
//! Every reading is integer arithmetic on the causal neighborhood, so a coder
//! and its decoder read the same value at every pixel: nothing here looks at
//! a sample that has not been coded.
//!
//! The readings fold, as token readings fold up trex's supertoken chain: a
//! row's readings merge into a [`Fold`], a monoid, and the row above's fold is
//! the reading one grain up - a pixel's unit.
//!
//! ```
//! use trex::raster::{Around, Fold, flow, magnitude};
//!
//! // A gray image whose samples grow from west to east: three rows of three.
//! let rows: [[u16; 3]; 3] = [[0, 10, 20], [0, 10, 20], [0, 10, 20]];
//! // The last pixel, read from its row and the two rows above it.
//! let a = Around::read(&rows[2], Some(&rows[1]), Some(&rows[0]), 2, 1, 0);
//! // The samples grow to the east: octant 0, a gradient of size 5.
//! assert_eq!(flow(&a), (0, 5));
//! assert_eq!(magnitude(&a), 5);
//!
//! // Rows fold into bands, and bands into the image.
//! let mut row = Fold::default();
//! row.add(false, 5, 0);
//! row.add(true, 0, trex::planar::NO_OCTANT);
//! let band = row.merge(&row);
//! // Four pixels, half of them repeating their west (four eighths), most flowing in octant 0.
//! assert_eq!((band.count, band.flatness(), band.current()), (4, 4, 0));
//! ```

use crate::planar;

/// One channel's causal neighborhood: the samples to the west, north,
/// north-west and north-east, two to the west, two to the north, and the
/// north-east's north.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Around {
    pub w: i32,
    pub n: i32,
    pub nw: i32,
    pub ne: i32,
    pub ww: i32,
    pub nn: i32,
    pub nne: i32,
}

impl Around {
    /// The neighborhood of sample `c` of pixel `x` in `cur`, a row being
    /// coded of pixels with `ch` samples each, under the rows `up` and `up2`
    /// above it when there are such rows. `cur` holds the row's samples up to
    /// the pixel; the pixel's own are not read.
    ///
    /// A neighbor outside the image takes the value of the nearest one
    /// inside, in a fixed order, so every pixel has a whole neighborhood: on
    /// the first row the north is the west, on the first column the west is
    /// the north, past the last column the north-east is the north. The first
    /// pixel of the image has nothing before it and reads zeros.
    #[must_use]
    pub fn read(cur: &[u16], up: Option<&[u16]>, up2: Option<&[u16]>, x: usize, ch: usize, c: usize) -> Around {
        let at = |row: &[u16], px: usize| i32::from(row[px * ch + c]);
        let width = up.map_or(usize::MAX, |u| u.len() / ch);
        let w = match (x, up) {
            (1.., _) => at(cur, x - 1),
            (0, Some(u)) => at(u, 0),
            (0, None) => 0,
        };
        let (n, nw, ne) = match up {
            Some(u) => {
                let n = at(u, x);
                let nw = if x > 0 { at(u, x - 1) } else { n };
                let ne = if x + 1 < width { at(u, x + 1) } else { n };
                (n, nw, ne)
            }
            None => (w, w, w),
        };
        let ww = if x > 1 { at(cur, x - 2) } else { w };
        let (nn, nne) = match up2 {
            Some(u) => (at(u, x), if x + 1 < width { at(u, x + 1) } else { at(u, x) }),
            None => (n, ne),
        };
        Around { w, n, nw, ne, ww, nn, nne }
    }

    /// The horizontal and vertical change around the pixel: CALIC's `dh`,
    /// the differences along rows, and `dv`, the differences along columns.
    #[must_use]
    pub fn energies(&self) -> (i32, i32) {
        let dh = (self.w - self.ww).abs() + (self.n - self.nw).abs() + (self.n - self.ne).abs();
        let dv = (self.w - self.nw).abs() + (self.n - self.nn).abs() + (self.ne - self.nne).abs();
        (dh, dv)
    }

    /// The intensity gradient at the pixel, estimated from the differences
    /// along the row and the row above, `x` to the east and `y` down the
    /// image: the way the samples grow.
    #[must_use]
    pub fn gradient(&self) -> planar::V {
        let gx = (self.w - self.ww) + (self.ne - self.nw);
        let gy = (self.w - self.nw) + (self.n - self.nn) + (self.ne - self.nne);
        (i64::from(gx), i64::from(gy))
    }
}

/// How many predictors [`predictors`] gives.
pub const PREDICTORS: usize = 8;

/// LOCO-I's median edge detector: the west or the north when the north-west
/// says an edge runs between them, the plane through all three otherwise.
#[must_use]
pub fn med(a: &Around) -> i32 {
    let (lo, hi) = if a.w < a.n { (a.w, a.n) } else { (a.n, a.w) };
    if a.nw >= hi {
        lo
    } else if a.nw <= lo {
        hi
    } else {
        a.w + a.n - a.nw
    }
}

/// PNG's Paeth predictor: whichever of west, north and north-west is
/// nearest the plane through them, ties to the west, then the north.
#[must_use]
pub fn paeth(a: &Around) -> i32 {
    let p = a.w + a.n - a.nw;
    let (pa, pb, pc) = ((p - a.w).abs(), (p - a.n).abs(), (p - a.nw).abs());
    if pa <= pb && pa <= pc {
        a.w
    } else if pb <= pc {
        a.n
    } else {
        a.nw
    }
}

/// CALIC's gradient-adjusted prediction, its thresholds scaled from eight-bit
/// samples to samples up to `max`.
#[must_use]
pub fn gap(a: &Around, max: i32) -> i32 {
    let s = |t: i32| t * max / 255;
    let (dh, dv) = a.energies();
    let d = dv - dh;
    if d > s(80) {
        return a.w;
    }
    if d < -s(80) {
        return a.n;
    }
    // Twice the prediction, so the halves and quarters stay integers until
    // the end; then rounded half up.
    let mut p2 = (a.w + a.n) + (a.ne - a.nw) / 2;
    if d > s(32) {
        p2 = (p2 + 2 * a.w) / 2;
    } else if d > s(8) {
        p2 = (3 * p2 + 2 * a.w) / 4;
    } else if d < -s(32) {
        p2 = (p2 + 2 * a.n) / 2;
    } else if d < -s(8) {
        p2 = (3 * p2 + 2 * a.n) / 4;
    }
    ((p2 + 1) / 2).clamp(0, max)
}

/// Eight predictions of the pixel's sample, each from another reading of the
/// neighborhood, all within `0 ..= max`: the west, the north, the plane
/// through west, north and north-west, the median edge detector, the west
/// and north-east averaged, the north-east's column carried down, the
/// north-east's row carried over, and CALIC's gradient-adjusted prediction.
#[must_use]
pub fn predictors(a: &Around, max: i32) -> [i32; PREDICTORS] {
    let clamp = |v: i32| v.clamp(0, max);
    [
        a.w,
        a.n,
        clamp(a.w + a.n - a.nw),
        med(a),
        (a.w + a.ne + 1) >> 1,
        clamp(a.n + a.ne - a.nne),
        clamp(a.w + a.ne - a.n),
        gap(a, max),
    ]
}

/// The bit length of `v`, zero for zero: the log scale every axis reads a
/// size on.
#[must_use]
pub fn bit_len(v: u32) -> u8 {
    (32 - v.leading_zeros()) as u8
}

/// The magnitude axis: the order of magnitude of the change around the
/// pixel, the bit length of `dh + dv`. Flat ground reads zero.
#[must_use]
pub fn magnitude(a: &Around) -> u8 {
    let (dh, dv) = a.energies();
    bit_len((dh + dv) as u32)
}

/// The flow axis: the gradient's orientation under the plane's reflection
/// group - which of the eight octants [`planar::octant`] names, the way the
/// samples grow, so an edge from dark to light and one from light to dark
/// read apart - and its size on a log scale. Flat ground reads
/// [`planar::NO_OCTANT`] and size zero.
#[must_use]
pub fn flow(a: &Around) -> (u8, u8) {
    let g = a.gradient();
    (planar::octant(g), planar::size(g))
}

/// The shape axis: the neighborhood's silhouette against a prediction `p` -
/// which of the west, north, north-west, north-east, west's west and north's
/// north are above it, a bit each. Two neighborhoods of one form read alike
/// whatever their values.
#[must_use]
pub fn shape(a: &Around, p: i32) -> u8 {
    u8::from(a.w > p)
        | u8::from(a.n > p) << 1
        | u8::from(a.nw > p) << 2
        | u8::from(a.ne > p) << 3
        | u8::from(a.ww > p) << 4
        | u8::from(a.nn > p) << 5
}

/// The seam axis: which way an edge runs through the neighborhood, read from
/// where the row stops predicting (`dh`) against where the column does
/// (`dv`), in CALIC's seven classes on samples up to `max`: 0 a sharp
/// horizontal edge, where the west predicts and the north does not, through
/// 3, no edge, to 6 a sharp vertical one.
#[must_use]
pub fn seam(a: &Around, max: i32) -> u8 {
    let s = |t: i32| t * max / 255;
    let (dh, dv) = a.energies();
    let d = dv - dh;
    if d > s(80) {
        0
    } else if d > s(32) {
        1
    } else if d > s(8) {
        2
    } else if d >= -s(8) {
        3
    } else if d >= -s(32) {
        4
    } else if d >= -s(80) {
        5
    } else {
        6
    }
}

/// The observation axis: how much the reading depends on the vantage - the
/// spread of predictions made from different sides of the neighborhood, on
/// a log scale. Zero when every vantage agrees.
#[must_use]
pub fn observation(preds: &[i32]) -> u8 {
    match (preds.iter().min(), preds.iter().max()) {
        (Some(lo), Some(hi)) => bit_len((hi - lo) as u32),
        // No predictions, no disagreement.
        _ => 0,
    }
}

/// The stress axis: how long a span has been held open - a run of pixels the
/// same as their west, or of rows the same as the row above - on a log
/// scale, at most fifteen.
#[must_use]
pub fn stress(run: u32) -> u8 {
    bit_len(run).min(15)
}

/// The spectral axis: a leaky integral of a scalar along the scan, so a busy
/// stretch reads busy for a while after it and a quiet one settles. Fed a
/// coding error's size per sample, it reads the texture of the stream of
/// errors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Leaky {
    acc: u32,
}

impl Leaky {
    /// Feed one value; each feeding keeps three quarters of what was held.
    pub fn feed(&mut self, v: u32) {
        self.acc = self.acc - (self.acc >> 2) + v.min(1 << 20);
    }

    /// The held level on a log scale.
    #[must_use]
    pub fn level(&self) -> u8 {
        bit_len(self.acc >> 2)
    }
}

/// The echo axis: a neighborhood's content address. Two neighborhoods with
/// the same samples have the same address wherever they are in the image,
/// so whatever followed one is evidence for the other.
#[must_use]
pub fn echo(a: &Around) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for v in [a.w, a.n, a.nw, a.ne, a.ww, a.nn, a.nne] {
        h = (h ^ v as u32 as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// A sample's part in its pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Gray,
    Red,
    Green,
    Blue,
    Alpha,
    /// A palette index, or packed samples: a name, not a quantity.
    Index,
}

/// The role of sample `c` in a pixel of `channels` samples - gray, gray with
/// alpha, red-green-blue, or red-green-blue with alpha - or [`Role::Index`]
/// throughout when the samples are not quantities.
#[must_use]
pub fn role(channels: usize, c: usize, quantity: bool) -> Role {
    if !quantity {
        return Role::Index;
    }
    match (channels, c) {
        (1, _) | (2, 0) => Role::Gray,
        (2, _) | (4, 3) => Role::Alpha,
        (_, 0) => Role::Red,
        (_, 1) => Role::Green,
        (_, 2) => Role::Blue,
        // A sample past the four a pixel has names no role of its own.
        _ => Role::Index,
    }
}

/// The order a pixel's samples are best read in: coverage before color,
/// since an invisible pixel's color is noise; green before red and blue,
/// since it carries most of the light and the others are read against it.
#[must_use]
pub fn order(channels: usize) -> &'static [usize] {
    match channels {
        1 => &[0],
        2 => &[1, 0],
        3 => &[1, 0, 2],
        4 => &[3, 1, 0, 2],
        // More samples than a PNG pixel holds: read in place.
        _ => &[0, 1, 2, 3, 4, 5, 6, 7],
    }
}

/// A row's readings folded together: a monoid, so rows merge into bands and
/// bands into the image as tokens merge up trex's supertoken chain. The row
/// above's fold is the rung over a pixel. Its fields have fixed places in
/// memory, so a reading can keep its folds in a store.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fold {
    /// Pixels folded.
    pub count: u32,
    /// Pixels the same as their west.
    pub runs: u32,
    /// The magnitudes summed.
    pub magnitude: u32,
    /// Votes for each flow octant, the ninth for flat ground.
    pub flow: [u32; 9],
}

impl Fold {
    /// Fold one pixel in: whether it repeats its west, its magnitude, and
    /// its flow octant.
    pub fn add(&mut self, repeat: bool, magnitude: u8, octant: u8) {
        self.count += 1;
        self.runs += u32::from(repeat);
        self.magnitude += u32::from(magnitude);
        self.flow[usize::from(octant.min(planar::NO_OCTANT))] += 1;
    }

    /// The monoid's product: both folds' pixels together.
    #[must_use]
    pub fn merge(&self, o: &Fold) -> Fold {
        let mut flow = self.flow;
        for (f, g) in flow.iter_mut().zip(o.flow) {
            *f += g;
        }
        Fold { count: self.count + o.count, runs: self.runs + o.runs, magnitude: self.magnitude + o.magnitude, flow }
    }

    /// How much of the fold repeats its west, in eighths; zero for an empty
    /// fold, which has no pixel to repeat anything.
    #[must_use]
    pub fn flatness(&self) -> u8 {
        match (self.runs * 8).checked_div(self.count) {
            Some(eighths) => eighths as u8,
            // No pixel folded, so no pixel repeated its west.
            None => 0,
        }
    }

    /// The fold's mean magnitude, rounded down; zero for an empty fold,
    /// which has no magnitude to average.
    #[must_use]
    pub fn activity(&self) -> u8 {
        match self.magnitude.checked_div(self.count) {
            Some(mean) => mean as u8,
            // No pixel folded, so no magnitude was summed.
            None => 0,
        }
    }

    /// The octant most of the fold's pixels flow in, the lowest on a tie;
    /// [`planar::NO_OCTANT`] for flat ground or an empty fold.
    #[must_use]
    pub fn current(&self) -> u8 {
        let mut best = planar::NO_OCTANT;
        let mut most = 0;
        for (o, &v) in self.flow.iter().enumerate().take(8) {
            if v > most {
                most = v;
                best = o as u8;
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::{Around, Fold, Leaky, echo, flow, gap, magnitude, med, observation, order, paeth, predictors, role, seam, shape, stress, Role};
    use crate::planar;

    fn flat(v: i32) -> Around {
        Around { w: v, n: v, nw: v, ne: v, ww: v, nn: v, nne: v }
    }

    #[test]
    fn the_neighborhood_fills_from_inside_the_image() {
        // A 3-pixel row of one-sample pixels, two rows above.
        let up2 = [1u16, 2, 3];
        let up = [4u16, 5, 6];
        let cur = [7u16, 8, 0];
        let a = Around::read(&cur, Some(&up), Some(&up2), 1, 1, 0);
        assert_eq!(a, Around { w: 7, n: 5, nw: 4, ne: 6, ww: 7, nn: 2, nne: 3 });
        // Last column: the north-east is the north, its north the north's.
        let a = Around::read(&cur, Some(&up), Some(&up2), 2, 1, 0);
        assert_eq!((a.ne, a.nne), (6, 3));
        // First row: everything above is the west.
        let a = Around::read(&cur, None, None, 2, 1, 0);
        assert_eq!(a, Around { w: 8, n: 8, nw: 8, ne: 8, ww: 7, nn: 8, nne: 8 });
        // First pixel of the image: zeros.
        assert_eq!(Around::read(&cur, None, None, 0, 1, 0), flat(0));
        // First column below a row: the west is the north.
        let a = Around::read(&cur, Some(&up), None, 0, 1, 0);
        assert_eq!((a.w, a.n, a.nw, a.nn), (4, 4, 4, 4));
    }

    #[test]
    fn the_predictors_read_edges_as_their_authors_do() {
        // A vertical edge: dark west, light north side.
        let a = Around { w: 10, n: 200, nw: 10, ne: 200, ww: 10, nn: 200, nne: 200 };
        assert_eq!(med(&a), 200);
        assert_eq!(paeth(&a), 200);
        // Strong horizontal change (dh) and none vertically: the north
        // predicts, and the seam is a sharp vertical edge.
        assert_eq!(gap(&a, 255), 200);
        assert_eq!(seam(&a, 255), 6);
        let p = predictors(&flat(77), 255);
        assert!(p.iter().all(|&v| v == 77));
        assert_eq!(observation(&p), 0);
        assert_eq!(magnitude(&flat(77)), 0);
        assert_eq!(flow(&flat(77)), (planar::NO_OCTANT, 0));
    }

    #[test]
    fn flow_tells_a_rising_edge_from_a_falling_one() {
        let rising = Around { w: 100, n: 50, nw: 50, ne: 50, ww: 100, nn: 0, nne: 0 };
        let falling = Around { w: 0, n: 50, nw: 50, ne: 50, ww: 0, nn: 100, nne: 100 };
        let (r, f) = (flow(&rising), flow(&falling));
        assert_ne!(r.0, f.0);
        assert_eq!(r.1, f.1);
    }

    #[test]
    fn shape_reads_form_not_value() {
        let a = Around { w: 10, n: 20, nw: 5, ne: 30, ww: 1, nn: 25, nne: 0 };
        let b = Around { w: 110, n: 120, nw: 105, ne: 130, ww: 101, nn: 125, nne: 0 };
        assert_eq!(shape(&a, 15), shape(&b, 115));
        assert_eq!(shape(&a, 15), 0b10_1010);
    }

    #[test]
    fn roles_and_order_put_coverage_first() {
        assert_eq!(order(4), &[3, 1, 0, 2]);
        assert_eq!(role(4, 3, true), Role::Alpha);
        assert_eq!(role(3, 1, true), Role::Green);
        assert_eq!(role(2, 1, true), Role::Alpha);
        assert_eq!(role(1, 0, false), Role::Index);
    }

    #[test]
    fn the_fold_is_a_monoid() {
        let mut a = Fold::default();
        a.add(true, 0, planar::NO_OCTANT);
        a.add(false, 5, 3);
        let mut b = Fold::default();
        b.add(false, 7, 3);
        let mut c = Fold::default();
        c.add(true, 1, 1);
        assert_eq!(a.merge(&b).merge(&c), a.merge(&b.merge(&c)));
        assert_eq!(a.merge(&Fold::default()), a);
        assert_eq!(a.merge(&b).current(), 3);
        assert_eq!(a.flatness(), 4);
        let mut l = Leaky::default();
        for _ in 0..20 {
            l.feed(64);
        }
        assert_eq!(l.level(), 7);
    }

    #[test]
    fn stress_echo_and_the_leaky_level_read_runs_content_and_busyness() {
        assert_eq!(stress(0), 0);
        assert_eq!(stress(3), 2);
        assert_eq!(stress(u32::MAX), 15, "a run's stress stops at fifteen");

        let a = Around { w: 1, n: 2, nw: 3, ne: 4, ww: 5, nn: 6, nne: 7 };
        assert_eq!(echo(&a), echo(&Around { ..a }), "the same samples have the same address");
        assert_ne!(echo(&a), echo(&Around { ne: 9, ..a }));

        let mut level = Leaky::default();
        for _ in 0..20 {
            level.feed(100);
        }
        assert!(level.level() > 0);
        for _ in 0..40 {
            level.feed(0);
        }
        assert_eq!(level.level(), 0, "a quiet stretch settles");
    }
}

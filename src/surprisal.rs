//! Surprisal at the byte grain: what each byte of an input costs in bits
//! under a model built from the input's own counts, the second half of the
//! redundancy reading beside [`crate::redundancy`]'s copies.
//!
//! The model is order 2: a byte is predicted from the two bytes before it, or
//! from the one byte or none at the input's start, each of those shorter
//! contexts counted separately. Its counts are the whole input's less the
//! byte's own (leave-one-out), with half a count added to each of a context's
//! 256 bytes: a byte that appears `n` times after a context that appears `t`
//! times costs `-log2((n - 1 + 1/2) / (t - 1 + 128))` bits. Each cost is kept
//! rounded to the nearest 2^-10 bit, so the code length of a span, the sum of
//! its bytes' costs, is an exact sum that adds across any cut.
//!
//! [`SurprisalProfile`] reads a span: its bytes and the units its bytes cost,
//! counts that add.

use crate::profile::{AxisCtx, AxisProfile};
use crate::token::Token;

/// The units in one bit of a byte's cost.
pub const UNITS: u64 = 1024;

/// The contexts of two bytes, one for each pair of byte values.
const PAIRS: usize = 1 << 16;

/// The contexts: of two bytes, then of one byte, then the empty one.
const CONTEXTS: usize = PAIRS + 256 + 1;

/// Each byte's cost under the model built from the input's own counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SurprisalField {
    /// The cost of each byte, in units of 2^-10 bits.
    pub costs: Vec<u16>,
}

impl SurprisalField {
    /// The reading of the bytes `start..end`.
    #[must_use]
    pub fn profile(&self, start: usize, end: usize) -> SurprisalProfile {
        let end = end.min(self.costs.len());
        if start >= end {
            return SurprisalProfile::default();
        }
        SurprisalProfile {
            bytes: (end - start) as u64,
            units: self.costs[start..end].iter().map(|&c| u64::from(c)).sum(),
        }
    }

    /// How many bytes the field takes.
    #[must_use]
    pub fn size(&self) -> usize {
        self.costs.capacity() * std::mem::size_of::<u16>()
    }
}

/// What a span's bytes cost under the input's own model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SurprisalProfile {
    /// The span's bytes.
    pub bytes: u64,
    /// What they cost, in units of 2^-10 bits.
    pub units: u64,
}

impl SurprisalProfile {
    /// What the span's bytes cost, in bits.
    #[must_use]
    pub fn bits(&self) -> f64 {
        self.units as f64 / UNITS as f64
    }

    /// What a byte of the span costs on average, in bits; none for a span of
    /// no bytes.
    #[must_use]
    pub fn bits_a_byte(&self) -> Option<f64> {
        (self.bytes > 0).then(|| self.bits() / self.bytes as f64)
    }
}

impl AxisProfile for SurprisalProfile {
    fn identity() -> Self {
        SurprisalProfile::default()
    }

    /// The reading of two spans one after the other.
    fn combine(&self, later: &Self) -> Self {
        SurprisalProfile { bytes: self.bytes + later.bytes, units: self.units + later.units }
    }

    /// The reading of the token's bytes, from the field in `ctx`; a token read
    /// with no field reads its bytes and no cost.
    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        match ctx.surprisal {
            Some(field) => field.profile(tok.start(), tok.end()),
            None => SurprisalProfile { bytes: (tok.end() - tok.start()) as u64, units: 0 },
        }
    }
}

/// The context that predicts byte `at` of `bytes`: the two bytes before it,
/// or the one byte or none at the input's start.
fn context(bytes: &[u8], at: usize) -> usize {
    match at {
        0 => PAIRS + 256,
        1 => PAIRS + usize::from(bytes[0]),
        _ => usize::from(bytes[at - 2]) << 8 | usize::from(bytes[at - 1]),
    }
}

/// From this many bytes the costs are read from the counts across the cores.
const ACROSS_FROM: usize = 1 << 18;

/// The bytes a leaf of them takes.
const LEAF: usize = 1 << 14;

/// Each byte's cost in `bytes` under the order-2 model built from the counts
/// of `bytes`, each byte left out of the counts that predict it; none for an
/// input of `u32::MAX` bytes or more, too large for 32-bit counts.
#[must_use]
pub fn surprisal(bytes: &[u8]) -> Option<SurprisalField> {
    if bytes.len() >= u32::MAX as usize {
        return None;
    }
    // The counts of each context, and of each byte after each context, dense:
    // the pages of the table no context of the input reaches are never
    // touched.
    let mut totals = vec![0u32; CONTEXTS];
    let mut pairs = vec![0u32; CONTEXTS << 8];
    for (at, &byte) in bytes.iter().enumerate() {
        let ctx = context(bytes, at);
        totals[ctx] += 1;
        pairs[ctx << 8 | usize::from(byte)] += 1;
    }
    let cost = |at: usize| {
        let ctx = context(bytes, at);
        let both = f64::from(pairs[ctx << 8 | usize::from(bytes[at])]);
        let total = f64::from(totals[ctx]);
        let bits = -((both - 0.5) / (total + 127.0)).log2();
        // A cost is under 34 bits, since a context's count is under 2^32, so
        // 2^-10 bits a unit leaves room in 16 bits.
        (bits * UNITS as f64).round() as u16
    };
    let costs = if bytes.len() < ACROSS_FROM {
        (0..bytes.len()).map(cost).collect()
    } else {
        crate::filled::filled(bytes.len(), LEAF, |from, slots| {
            for at in from..from + slots.len() {
                slots.push(cost(at));
            }
        })
    };
    Some(SurprisalField { costs })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bits each byte of `bytes` costs, read as the redundancy rows'
    /// example reads its leave-one-out model, in f64 and with no rounding.
    fn costs_in_bits(bytes: &[u8]) -> Vec<f64> {
        use std::collections::HashMap;
        let key = |at: usize| -> u64 {
            let from = at.saturating_sub(2);
            bytes[from..at].iter().fold((at - from) as u64, |key, &b| (key << 8) | u64::from(b))
        };
        let (mut with_byte, mut alone) = (HashMap::new(), HashMap::new());
        for (at, &byte) in bytes.iter().enumerate() {
            *with_byte.entry((key(at) << 8) | u64::from(byte)).or_insert(0u32) += 1;
            *alone.entry(key(at)).or_insert(0u32) += 1;
        }
        bytes
            .iter()
            .enumerate()
            .map(|(at, &byte)| {
                let both = f64::from(with_byte[&((key(at) << 8) | u64::from(byte))]);
                let total = f64::from(alone[&key(at)]);
                -((both - 1.0 + 0.5) / (total - 1.0 + 128.0)).log2()
            })
            .collect()
    }

    fn sample() -> Vec<u8> {
        let mut text = b"the cat sat on the mat; the cat ate the rat. ".repeat(40);
        text.extend_from_slice(&(0u8..=255).collect::<Vec<_>>());
        text
    }

    /// A long input's costs, read across the cores, are the ones its counts
    /// give a byte at a time.
    #[test]
    fn the_costs_of_a_long_input_are_the_ones_its_counts_give() {
        let mut state = 7u64;
        let bytes: Vec<u8> = (0..ACROSS_FROM + 4_321)
            .map(|at| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                if at % 5 == 0 { (state >> 56) as u8 } else { b"the cat sat on the mat; "[at % 24] }
            })
            .collect();
        let (mut totals, mut pairs) = (vec![0u32; CONTEXTS], vec![0u32; CONTEXTS << 8]);
        for (at, &byte) in bytes.iter().enumerate() {
            totals[context(&bytes, at)] += 1;
            pairs[context(&bytes, at) << 8 | usize::from(byte)] += 1;
        }
        let want: Vec<u16> = bytes
            .iter()
            .enumerate()
            .map(|(at, &byte)| {
                let ctx = context(&bytes, at);
                let bits = -((f64::from(pairs[ctx << 8 | usize::from(byte)]) - 0.5) / (f64::from(totals[ctx]) + 127.0)).log2();
                (bits * UNITS as f64).round() as u16
            })
            .collect();
        assert!(surprisal(&bytes).expect("a field").costs == want);
    }

    #[test]
    fn each_byte_costs_what_the_leave_one_out_model_reads() {
        let bytes = sample();
        let field = surprisal(&bytes).expect("a field");
        assert_eq!(field.costs.len(), bytes.len());
        for (at, (&cost, bits)) in field.costs.iter().zip(costs_in_bits(&bytes)).enumerate() {
            let read = f64::from(cost) / UNITS as f64;
            assert!((read - bits).abs() <= 0.5 / UNITS as f64 + 1e-9, "byte {at}: {read} against {bits}");
        }
    }

    #[test]
    fn a_span_cut_at_every_byte_reads_as_the_whole() {
        let bytes = sample();
        let field = surprisal(&bytes).expect("a field");
        let whole = field.profile(0, bytes.len());
        assert_eq!(whole.bytes, bytes.len() as u64);
        for cut in 0..=bytes.len() {
            assert_eq!(field.profile(0, cut).combine(&field.profile(cut, bytes.len())), whole, "cut at {cut}");
        }
        assert_eq!(whole.units, field.costs.iter().map(|&c| u64::from(c)).sum::<u64>());
    }

    #[test]
    fn a_repeated_text_costs_less_a_byte_than_one_that_does_not_repeat() {
        let repeated = b"abcd".repeat(512);
        // A xorshift sequence: the two bytes before a byte do not predict it.
        let mut state = 0x9e37_79b9u32;
        let spread: Vec<u8> = (0..2048)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state >> 24) as u8
            })
            .collect();
        let low = surprisal(&repeated).expect("a field").profile(0, repeated.len()).bits_a_byte().expect("bytes");
        let high = surprisal(&spread).expect("a field").profile(0, spread.len()).bits_a_byte().expect("bytes");
        // A byte that the two bytes before it predict costs
        // -log2(511.5 / 639), about 0.32 bits, once its context appears 512
        // times; a byte of a context seen once costs -log2(0.5 / 128), 8.
        assert!(low < 0.5 && high > 7.0, "{low} {high}");
    }

    #[test]
    fn the_shortest_inputs_read() {
        assert_eq!(surprisal(b"").expect("a field").costs, Vec::<u16>::new());
        let one = surprisal(b"x").expect("a field");
        // One byte after the empty context, read with its own count left out:
        // -log2(0.5 / 128) = 8 bits.
        assert_eq!(one.costs, vec![8 * UNITS as u16]);
        assert_eq!(surprisal(b"xy").expect("a field").profile(0, 2).bits(), 16.0);
    }
}

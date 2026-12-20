//! What the key of an input's bytes costs, read in the byte cuts' pass or alone,
//! against what the cuts and a scan of fresh bytes cost, beside the other keys
//! that were timed against it.
//!
//! The library's key, `trex::lattice::ContentKey`, reads each chunk's 128-bit
//! XXH3 as a digit of two polynomials modulo 2^61 - 1. The others: "mix" reads
//! each chunk into a 128-bit digest by two multiply-and-fold lanes and joins the
//! digests the same way; "sip" does so with the standard library's hasher, two
//! tagged hashes a chunk; "poly" is two polynomials of the bytes themselves
//! modulo 2^61 - 1, eight lanes a chunk, so it joins at any byte, as the byte
//! cuts do. Before anything is timed, each key of a file is checked to come out
//! the same from its chunks as from one reading of all its bytes, and the
//! library's key made beside the cuts to be the key made alone.
//!
//! Arms, each over the whole file:
//! - "cuts": the four byte cuts' pyramid, each chunk read once for all four
//!   across the cores.
//! - "cuts + mix", "cuts + poly" and "cuts + sip": the same pass with the key
//!   read from each chunk while it is in the cache.
//! - "byte cuts" and "byte cuts + key": `ByteCuts::of` and `ByteCuts::with_key`,
//!   the four cuts' pyramids as the lattice keeps them, without and with the key.
//! - "key", "mix", "poly" and "sip chunks": the key alone across the cores,
//!   "key" by `ContentKey::of`.
//! - "sip": the standard library's hasher over the whole input on one thread.
//! - "scan words": `trex::scan` of `\W+ \N` over the bytes, lex included, what a
//!   kept reading can save a second operation.
//! - "scan literal": `trex::scan` of `"the"`, a route that reads the bytes
//!   around one literal.
//!
//! Each round times each arm once, the order turning each round. A row gives each
//! arm's median in milliseconds and, in brackets, the median over the rounds of
//! its time divided by "cuts" in the same round.
//!
//! Usage: `what_a_content_key_costs <rounds> <file>...`

use std::hash::{Hash, Hasher};
use std::hint::black_box;
use std::time::Instant;

use trex::lattice::{ByteCuts, CHUNK, ContentKey, Cut, Feeds, FirstNul, Monoid, Present, Pyramid, Utf8Edges};

/// The Mersenne prime 2^61 - 1 the polynomials are read modulo.
const P: u64 = (1 << 61) - 1;

/// The bases of the two polynomials, odd constants below `P`.
const BASE: [u64; 2] = [0x0F35_A7BD_2C3E_9F11 % P, 0x1A2B_3C4D_5E6F_7A8B % P];

fn mul_mod(a: u64, b: u64) -> u64 {
    let product = u128::from(a) * u128::from(b);
    let folded = (product as u64 & P) + (product >> 61) as u64;
    if folded >= P { folded - P } else { folded }
}

fn add_mod(a: u64, b: u64) -> u64 {
    let sum = a + b;
    if sum >= P { sum - P } else { sum }
}

fn pow_mod(mut base: u64, mut exponent: u64) -> u64 {
    let mut out = 1;
    while exponent > 0 {
        if exponent & 1 == 1 {
            out = mul_mod(out, base);
        }
        base = mul_mod(base, base);
        exponent >>= 1;
    }
    out
}

/// Two polynomials of a sequence of digits modulo `P`, each with the power of its
/// base the sequence's length raises it to, so two sequences placed end to end
/// join.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Polys {
    value: [u64; 2],
    power: [u64; 2],
}

impl Monoid for Polys {
    fn identity() -> Self {
        Polys { value: [0, 0], power: [1, 1] }
    }

    fn join(&self, later: &Self) -> Self {
        Polys {
            value: std::array::from_fn(|k| add_mod(mul_mod(self.value[k], later.power[k]), later.value[k])),
            power: std::array::from_fn(|k| mul_mod(self.power[k], later.power[k])),
        }
    }
}

/// The two polynomials of `bytes`, each byte a digit, one byte after another.
fn poly_serial(bytes: &[u8]) -> Polys {
    let mut value = [0u64; 2];
    for &byte in bytes {
        for (sum, &base) in value.iter_mut().zip(BASE.iter()) {
            *sum = add_mod(mul_mod(*sum, base), u64::from(byte));
        }
    }
    let len = bytes.len() as u64;
    Polys { value, power: [pow_mod(BASE[0], len), pow_mod(BASE[1], len)] }
}

/// The key that joins at any byte: the two polynomials of the bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Poly(Polys);

impl Monoid for Poly {
    fn identity() -> Self {
        Poly(Polys::identity())
    }

    fn join(&self, later: &Self) -> Self {
        Poly(self.0.join(&later.0))
    }
}

impl Cut for Poly {
    /// Eight runs of the bytes read side by side, so eight chains of multiplies
    /// run at once, then joined in order with the bytes left over.
    fn of(bytes: &[u8]) -> Self {
        const LANES: usize = 8;
        let lane = bytes.len() / LANES;
        let (body, rest) = bytes.split_at(lane * LANES);
        let runs: [&[u8]; LANES] = std::array::from_fn(|k| &body[k * lane..(k + 1) * lane]);
        let mut value = [[0u64; 2]; LANES];
        for at in 0..lane {
            for (sums, run) in value.iter_mut().zip(runs.iter()) {
                let byte = u64::from(run[at]);
                sums[0] = add_mod(mul_mod(sums[0], BASE[0]), byte);
                sums[1] = add_mod(mul_mod(sums[1], BASE[1]), byte);
            }
        }
        let power = [pow_mod(BASE[0], lane as u64), pow_mod(BASE[1], lane as u64)];
        let joined = value.iter().fold(Polys::identity(), |sum, &run| sum.join(&Polys { value: run, power }));
        Poly(joined.join(&poly_serial(rest)))
    }
}

const SEEDS: [u64; 4] = [0x243F_6A88_85A3_08D3, 0x1319_8A2E_0370_7344, 0xA409_3822_299F_31D0, 0x082E_FA98_EC4E_6C89];

/// The product of `a` and `b` folded to 64 bits, high half into low.
fn fold(a: u64, b: u64) -> u64 {
    let product = u128::from(a) * u128::from(b);
    product as u64 ^ (product >> 64) as u64
}

/// A 128-bit digest of `bytes` by two multiply-and-fold lanes over its 16-byte
/// blocks, the last block padded and the length folded in at the end.
fn mix128(bytes: &[u8]) -> [u64; 2] {
    let (mut lane0, mut lane1) = (SEEDS[0], SEEDS[1]);
    let (blocks, tail) = bytes.as_chunks::<16>();
    let mut step = |block: &[u8; 16]| {
        let (low, high) = block.split_at(8);
        let w0 = u64::from_le_bytes(low.try_into().expect("eight bytes"));
        let w1 = u64::from_le_bytes(high.try_into().expect("eight bytes"));
        lane0 = fold(w0 ^ SEEDS[2], w1 ^ lane0);
        lane1 = fold(w1 ^ SEEDS[3], w0 ^ lane1);
    };
    for block in blocks {
        step(block);
    }
    let mut last = [0u8; 16];
    last[..tail.len()].copy_from_slice(tail);
    step(&last);
    let len = bytes.len() as u64;
    [fold(lane0 ^ SEEDS[0], lane1 ^ len), fold(lane1 ^ SEEDS[1], lane0 ^ len.rotate_left(32))]
}

/// The key that joins at chunk edges: each chunk's 128-bit digest a digit of the
/// two polynomials.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mix(Polys);

impl Monoid for Mix {
    fn identity() -> Self {
        Mix(Polys::identity())
    }

    fn join(&self, later: &Self) -> Self {
        Mix(self.0.join(&later.0))
    }
}

impl Cut for Mix {
    /// One digit for the whole of `bytes`, which is a chunk in the pyramid: this
    /// joins as the bytes do only where they are split at chunk edges.
    fn of(bytes: &[u8]) -> Self {
        let digest = mix128(bytes);
        Mix(Polys { value: [digest[0] % P, digest[1] % P], power: BASE })
    }
}

/// The key that joins at chunk edges by the standard library's hasher: each
/// chunk's digit two 64-bit hashes of it, one led by each of two tags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sip(Polys);

impl Monoid for Sip {
    fn identity() -> Self {
        Sip(Polys::identity())
    }

    fn join(&self, later: &Self) -> Self {
        Sip(self.0.join(&later.0))
    }
}

impl Cut for Sip {
    /// One digit for the whole of `bytes`, as [`Mix`] reads one.
    fn of(bytes: &[u8]) -> Self {
        let tagged = |tag: u8| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            hasher.write_u8(tag);
            hasher.write(bytes);
            hasher.finish() % P
        };
        Sip(Polys { value: [tagged(0), tagged(1)], power: BASE })
    }
}

/// The key of a whole input from a pyramid of its whole chunks and its bytes past
/// them, where there are any.
fn key_of<C: Cut>(pyramid: &Pyramid<C>, bytes: &[u8]) -> C {
    let whole = pyramid.run(0, pyramid.chunks());
    match &bytes[pyramid.covered()..] {
        [] => whole,
        tail => whole.join(&C::of(tail)),
    }
}

type Cuts = ((Feeds, FirstNul), (Present, Utf8Edges));

/// One arm: its name and what it times, which gives back a value kept from the
/// optimizer.
type Arm<'a> = (&'static str, Box<dyn Fn() -> u64 + 'a>);

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    let usage = "usage: what_a_content_key_costs <rounds> <file>...";
    let mut args = std::env::args().skip(1);
    let given = args.next().expect(usage);
    let rounds: usize = given.parse().unwrap_or_else(|why| panic!("rounds is a count, not {given:?}: {why}"));
    let files: Vec<String> = args.collect();
    assert!(!files.is_empty() && rounds > 0, "{usage}");
    let words = trex::parse(r"\W+ \N").expect("the pattern parses");
    let literal = trex::parse(r#""the""#).expect("the pattern parses");
    for file in &files {
        let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
        let mixed = key_of(&Pyramid::<Mix>::of(&bytes), &bytes);
        let mut by_chunks = Mix::identity();
        for chunk in bytes.chunks(CHUNK) {
            by_chunks = by_chunks.join(&Mix::of(chunk));
        }
        assert_eq!(mixed, by_chunks, "{file}: the mix key from its pyramid is the key of its chunks in order");
        let sipped = key_of(&Pyramid::<Sip>::of(&bytes), &bytes);
        let sip_chunks = bytes.chunks(CHUNK).fold(Sip::identity(), |key, chunk| key.join(&Sip::of(chunk)));
        assert_eq!(sipped, sip_chunks, "{file}: the sip key from its pyramid is the key of its chunks in order");
        let polied = key_of(&Pyramid::<Poly>::of(&bytes), &bytes);
        assert_eq!(polied.0, poly_serial(&bytes), "{file}: the poly key from its pyramid is the polynomial of its bytes");
        let fused = Pyramid::<(Cuts, Mix)>::of(&bytes);
        assert_eq!(key_of(&fused, &bytes).1, mixed, "{file}: the key read beside the cuts is the key read alone");
        let key = ContentKey::of(&bytes);
        assert_eq!(ByteCuts::with_key(&bytes).1, key, "{file}: the library's key made beside the cuts is the key made alone");
        println!("# {file}: {} bytes, {} whole chunks", bytes.len(), bytes.len() / CHUNK);
        let bytes = &bytes[..];
        let arms: Vec<Arm<'_>> = vec![
            ("cuts", Box::new(|| Pyramid::<Cuts>::of(bytes).chunks() as u64)),
            ("cuts + mix", Box::new(|| key_of(&Pyramid::<(Cuts, Mix)>::of(bytes), bytes).1.0.value[0])),
            ("cuts + poly", Box::new(|| key_of(&Pyramid::<(Cuts, Poly)>::of(bytes), bytes).1.0.value[0])),
            ("cuts + sip", Box::new(|| key_of(&Pyramid::<(Cuts, Sip)>::of(bytes), bytes).1.0.value[0])),
            ("byte cuts", Box::new(|| ByteCuts::of(bytes).size() as u64)),
            ("byte cuts + key", Box::new(|| ByteCuts::with_key(bytes).1.len())),
            ("key", Box::new(|| ContentKey::of(bytes).len())),
            ("mix", Box::new(|| key_of(&Pyramid::<Mix>::of(bytes), bytes).0.value[0])),
            ("poly", Box::new(|| key_of(&Pyramid::<Poly>::of(bytes), bytes).0.value[0])),
            ("sip chunks", Box::new(|| key_of(&Pyramid::<Sip>::of(bytes), bytes).0.value[0])),
            (
                "sip",
                Box::new(|| {
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    bytes.hash(&mut hasher);
                    hasher.finish()
                }),
            ),
            ("scan words", Box::new(|| trex::scan(&words, bytes).len() as u64)),
            ("scan literal", Box::new(|| trex::scan(&literal, bytes).len() as u64)),
        ];
        let mut times = vec![Vec::new(); arms.len()];
        let mut ratios = vec![Vec::new(); arms.len()];
        for round in 0..rounds {
            let mut this_round = vec![0f64; arms.len()];
            for turn in 0..arms.len() {
                let k = (turn + round) % arms.len();
                let clock = Instant::now();
                black_box((arms[k].1)());
                this_round[k] = clock.elapsed().as_secs_f64() * 1e3;
            }
            for (k, &ms) in this_round.iter().enumerate() {
                times[k].push(ms);
                ratios[k].push(ms / this_round[0]);
            }
        }
        let row: Vec<String> = arms
            .iter()
            .enumerate()
            .map(|(k, (name, _time))| format!("{name} {:.3} ms ({:.3})", median(times[k].clone()), median(ratios[k].clone())))
            .collect();
        println!("{}", row.join("\t"));
    }
}

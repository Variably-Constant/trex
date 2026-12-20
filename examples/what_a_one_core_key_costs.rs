//! What the content key's digests cost on one core, by each form of the one
//! XXH3-128 the key reads: xxhash-rust, which compiles in the vector code of the
//! CPU the build is for, and twox-hash, which picks AVX2 when the program runs;
//! beside the key made across the cores. Before anything is timed, every chunk's
//! digest and the digest of the bytes past the last whole chunk are checked
//! equal under both forms.
//!
//! Arms, each over the whole file, each chunk of `trex::lattice::CHUNK` bytes a
//! digest and the bytes past the last whole chunk one more, as the key reads
//! them:
//! - "xxhash-rust here": every digest on the calling thread by xxhash-rust.
//! - "twox here": every digest on the calling thread by twox-hash.
//! - "key across": `ContentKey::of`, the digests made across the cores by the
//!   form the build reads.
//!
//! Each round times each arm once, the order turning each round. A row gives each
//! arm's median in milliseconds and, in brackets, its median in GB a second.
//!
//! Usage: `what_a_one_core_key_costs <rounds> <file>...`

use std::hint::black_box;
use std::time::Instant;

use trex::lattice::{CHUNK, ContentKey};

/// The digests of `bytes` as the key reads them, by `digest`, folded to one value
/// kept from the optimizer.
fn digests(bytes: &[u8], digest: impl Fn(&[u8]) -> u128) -> u128 {
    let (chunks, tail) = bytes.as_chunks::<CHUNK>();
    let mut folded = chunks.iter().fold(0u128, |sum, chunk| sum ^ digest(chunk.as_slice()));
    if !tail.is_empty() {
        folded ^= digest(tail);
    }
    folded
}

/// One arm: its name and what it times.
type Arm<'a> = (&'static str, Box<dyn Fn() -> u128 + 'a>);

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    let usage = "usage: what_a_one_core_key_costs <rounds> <file>...";
    let mut args = std::env::args().skip(1);
    let given = args.next().expect(usage);
    let rounds: usize = given.parse().unwrap_or_else(|why| panic!("rounds is a count, not {given:?}: {why}"));
    let files: Vec<String> = args.collect();
    assert!(!files.is_empty() && rounds > 0, "{usage}");
    for file in &files {
        let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
        let (chunks, tail) = bytes.as_chunks::<CHUNK>();
        for (k, chunk) in chunks.iter().enumerate() {
            let rust = xxhash_rust::xxh3::xxh3_128(chunk.as_slice());
            assert_eq!(twox_hash::XxHash3_128::oneshot(chunk.as_slice()), rust, "{file}: chunk {k} digests alike");
        }
        assert_eq!(twox_hash::XxHash3_128::oneshot(tail), xxhash_rust::xxh3::xxh3_128(tail), "{file}: the tail digests alike");
        println!("# {file}: {} bytes, {} whole chunks", bytes.len(), chunks.len());
        let bytes = &bytes[..];
        let arms: Vec<Arm<'_>> = vec![
            ("xxhash-rust here", Box::new(|| digests(bytes, xxhash_rust::xxh3::xxh3_128))),
            ("twox here", Box::new(|| digests(bytes, twox_hash::XxHash3_128::oneshot))),
            ("key across", Box::new(|| u128::from(ContentKey::of(bytes).len()))),
        ];
        let mut times = vec![Vec::new(); arms.len()];
        for round in 0..rounds {
            for turn in 0..arms.len() {
                let k = (turn + round) % arms.len();
                let clock = Instant::now();
                black_box((arms[k].1)());
                times[k].push(clock.elapsed().as_secs_f64() * 1e3);
            }
        }
        let row: Vec<String> = arms
            .iter()
            .enumerate()
            .map(|(k, (name, _time))| {
                let ms = median(times[k].clone());
                format!("{name} {ms:.3} ms ({:.1} GB/s)", bytes.len() as f64 / ms / 1e6)
            })
            .collect();
        println!("{}", row.join("\t"));
    }
}

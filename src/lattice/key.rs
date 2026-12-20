//! What an input holds, as a key: equal bytes give equal keys, and a buffer that
//! changed gives another, so a reading kept of one input is never read for
//! another.
//!
//! Each whole chunk's 128-bit XXH3 is a digit, and so are the bytes past the
//! last whole chunk where there are any. The digits are read in order as two
//! polynomials modulo the prime 2^61 - 1, one over each half of a digit, and
//! the input's length goes beside them. The chunks' digests are made across the
//! cores, in the byte cuts' pass where the input borrows its bytes, and on
//! the calling thread where a check of a short input's bytes makes them
//! ([`crate::lattice::Input::with_checked`]).

use crate::lattice::CHUNK;

/// The Mersenne prime 2^61 - 1 the polynomials are read modulo.
const P: u64 = (1 << 61) - 1;

/// The bases of the two polynomials, odd and below [`P`].
const BASE: [u64; 2] = [0x0F35_A7BD_2C3E_9F11, 0x1A2B_3C4D_5E6F_7A8B];
const _: () = assert!(BASE[0] < P && BASE[1] < P, "each base is below the prime");

fn mul_mod(a: u64, b: u64) -> u64 {
    let product = u128::from(a) * u128::from(b);
    let folded = (product as u64 & P) + (product >> 61) as u64;
    if folded >= P { folded - P } else { folded }
}

fn add_mod(a: u64, b: u64) -> u64 {
    let sum = a + b;
    if sum >= P { sum - P } else { sum }
}

/// A chunk's 128-bit XXH3, one digit of a key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Digest(u128);

impl Digest {
    /// The digest of `bytes`: XXH3-128 with the default secret and no seed, by
    /// xxhash-rust where the build has AVX-512, whose code it compiles in, and
    /// by twox-hash elsewhere, which picks AVX2 when the program runs. The two
    /// give the same digest of every input.
    pub(crate) fn of(bytes: &[u8]) -> Digest {
        #[cfg(target_feature = "avx512f")]
        let digest = xxhash_rust::xxh3::xxh3_128(bytes);
        #[cfg(not(target_feature = "avx512f"))]
        let digest = twox_hash::XxHash3_128::oneshot(bytes);
        Digest(digest)
    }
}

/// The key of an input's bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ContentKey {
    len: u64,
    value: [u64; 2],
}

impl ContentKey {
    /// The key of `bytes`, its whole chunks' digests made across the cores.
    #[must_use]
    pub fn of(bytes: &[u8]) -> ContentKey {
        ContentKey::of_digests(&crate::lattice::per_chunk(bytes, Digest::of, Digest::default()), bytes)
    }

    /// The key of `bytes` made on the calling thread, chunk by chunk: the key
    /// [`ContentKey::of`] makes across the cores.
    #[must_use]
    pub(crate) fn of_here(bytes: &[u8]) -> ContentKey {
        let digests: Vec<Digest> = bytes.as_chunks::<CHUNK>().0.iter().map(|chunk| Digest::of(chunk.as_slice())).collect();
        ContentKey::of_digests(&digests, bytes)
    }

    /// The key of `bytes` from `digests`, the digests of its whole chunks in
    /// order, as a pass that read the chunks for something else made them.
    pub(crate) fn of_digests(digests: &[Digest], bytes: &[u8]) -> ContentKey {
        debug_assert_eq!(digests.len(), bytes.len() / CHUNK, "a digest for each whole chunk");
        let tail = &bytes[digests.len() * CHUNK..];
        let last = (!tail.is_empty()).then(|| Digest::of(tail));
        let mut value = [0u64; 2];
        for digest in digests.iter().chain(last.iter()) {
            let halves = [(digest.0 as u64) % P, ((digest.0 >> 64) as u64) % P];
            for ((sum, &base), half) in value.iter_mut().zip(BASE.iter()).zip(halves) {
                *sum = add_mod(mul_mod(*sum, base), half);
            }
        }
        ContentKey { len: bytes.len() as u64, value }
    }

    /// How many bytes the input holds.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.len
    }

    /// Whether the input holds no byte.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The key as text: the length, a colon, then the two polynomials in 32 hex
    /// digits.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = String::with_capacity(54);
        match self.write_text(&mut text) {
            Ok(()) => text,
            Err(why) => panic!("a string takes what is written to it: {why}"),
        }
    }

    /// Write the text [`Self::to_text`] gives to `out`, with no string made.
    ///
    /// # Errors
    ///
    /// What `out` gives.
    pub(crate) fn write_text(&self, out: &mut impl std::fmt::Write) -> std::fmt::Result {
        write!(out, "{}:{:016x}{:016x}", self.len, self.value[0], self.value[1])
    }

    /// The key [`Self::to_text`] wrote.
    ///
    /// # Errors
    ///
    /// What in `text` is not part of a key: no colon, a length that is not a
    /// count, other than 32 hex digits, or a value past the prime.
    pub fn from_text(text: &str) -> Result<ContentKey, String> {
        let (len, hex) = text.split_once(':').ok_or_else(|| format!("{text:?} has no colon after its length"))?;
        let len: u64 = len.parse().map_err(|why| format!("the length {len:?}: {why}"))?;
        if hex.len() != 32 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("{hex:?} is not 32 hex digits"));
        }
        let half = |digits: &str| u64::from_str_radix(digits, 16).map_err(|why| format!("{digits:?}: {why}"));
        let value = [half(&hex[..16])?, half(&hex[16..])?];
        if value.iter().any(|&each| each >= P) {
            return Err(format!("{hex:?} holds a value past the prime"));
        }
        Ok(ContentKey { len, value })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bytes of every value in an order no two places repeat for long.
    fn mixed(len: usize, seed: u64) -> Vec<u8> {
        let mut state = seed | 1;
        (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn equal_bytes_give_equal_keys_and_a_changed_byte_another() {
        for len in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 7 * CHUNK + 300] {
            let bytes = mixed(len, 0x9E37);
            let key = ContentKey::of(&bytes);
            assert_eq!(key, ContentKey::of(&bytes.clone()), "{len} bytes key alike");
            assert_eq!(key.len(), len as u64);
            for at in [0, len / 2, len.saturating_sub(1)] {
                if at < len {
                    let mut changed = bytes.clone();
                    changed[at] ^= 0x20;
                    assert_ne!(ContentKey::of(&changed), key, "{len} bytes with byte {at} changed");
                }
            }
        }
    }

    #[test]
    fn a_key_tells_chunks_apart_by_their_order_and_the_bytes_past_them() {
        let one = mixed(CHUNK, 3);
        let two = mixed(CHUNK, 5);
        let ab: Vec<u8> = one.iter().chain(two.iter()).copied().collect();
        let ba: Vec<u8> = two.iter().chain(one.iter()).copied().collect();
        assert_ne!(ContentKey::of(&ab), ContentKey::of(&ba), "the same chunks in another order");
        let mut longer = ab.clone();
        longer.push(0);
        assert_ne!(ContentKey::of(&longer), ContentKey::of(&ab), "one byte past the chunks");
        assert_ne!(ContentKey::of(&[0u8; CHUNK]), ContentKey::of(&[0u8; 2 * CHUNK]), "zeros of two lengths");
    }

    #[test]
    fn a_key_made_on_one_core_is_the_key_made_across_the_cores() {
        // The lengths the other key tests read, and one of many whole chunks
        // that the cores share between them.
        for len in [
            0, 1, 5, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK, 2 * CHUNK + 1, 3 * CHUNK + 17, 7 * CHUNK + 300,
            64 * CHUNK + 9,
        ] {
            let bytes = mixed(len, 0x5A17);
            assert_eq!(ContentKey::of_here(&bytes), ContentKey::of(&bytes), "{len} bytes");
        }
        assert_eq!(ContentKey::of_here(&[0u8; 2 * CHUNK]), ContentKey::of(&[0u8; 2 * CHUNK]), "zeros");
    }

    #[test]
    fn both_forms_give_the_one_digest_of_every_input() {
        // Every length a chunk's digest or the bytes past the last whole chunk
        // can take, the short and long paths of XXH3 alike, and runs of whole
        // chunks, over bytes of every value: each form gives the same digest,
        // and the one the build reads is it.
        let check = |part: &[u8], what: &str| {
            let rust = xxhash_rust::xxh3::xxh3_128(part);
            assert_eq!(twox_hash::XxHash3_128::oneshot(part), rust, "{what}: the two forms");
            assert_eq!(Digest::of(part).0, rust, "{what}: the build's form");
        };
        let bytes = mixed(2 * CHUNK + 300, 0x7E57);
        for len in 0..=bytes.len() {
            check(&bytes[..len], &format!("{len} bytes"));
        }
        for chunks in [3, 17, 64] {
            check(&mixed(chunks * CHUNK + 5, chunks as u64), &format!("{chunks} chunks"));
        }
    }

    #[test]
    fn a_key_reads_back_from_its_text() {
        for len in [0, 5, 3 * CHUNK + 17] {
            let key = ContentKey::of(&mixed(len, 11));
            assert_eq!(ContentKey::from_text(&key.to_text()), Ok(key));
        }
        for text in ["", "12", "12:", "x:00000000000000000000000000000000", "1:0000000000000000000000000000000g", "1:ffffffffffffffffffffffffffffffff"] {
            assert!(ContentKey::from_text(text).is_err(), "{text:?} is no key");
        }
    }
}

//! What naming a kept reading by its composition path costs beside today's
//! fixed slot, the numbers a design of readings named by path is read against
//! before any choice of it goes to the owner. In that design a reading is the
//! path that makes it from the bytes, `base . lens* . homomorphism . rung`,
//! printed in one canonical text and hashed to a path key, and one map from
//! the content key and the path key holds every kept reading.
//!
//! Usage: `what_a_reading_path_costs <file>... [--rounds N] [--calls N]`
//!
//! Each file is read through an input whose lattice keeps the whole lex: the
//! significant parts, kept by a scan as a user's call keeps them. The rows:
//!
//! - `find`: the nanoseconds one find of the kept parts takes, these ways:
//!   `slot`, today's fixed slot read through the input (`Read::kept_parts`);
//!   `slot again`, the same a second time, which says how far apart two
//!   timings of one way are; `map, interned`, a map from the content key and a
//!   path id interned once per input to the kept reading, among the 64 paths a
//!   router's table names; `map, hashed`, the same map keyed by a 64-bit path
//!   key made by hashing the path's canonical text on each call; and each map
//!   behind the guard, the input's read taken for each find and the content
//!   key read through it for the map's lookup, as a store kept in the input's
//!   lattice is reached. A sample is `--calls` finds in a row, 1,000,000
//!   unless given; in a round each way takes one sample, the one a round
//!   starts with moving on by one, over `--rounds` rounds, 7 unless given, and
//!   the median is given, with each way behind the guard and the slot again
//!   as the median of its time over the slot's in the same round.
//! - `scan`: the milliseconds of the hot call those finds serve, a scan
//!   through the input of a token pattern that reads the kept lex, the median
//!   of the same rounds, and the share of it one find by each way is.
//! - `intern`: the nanoseconds interning the 64 paths into a map takes, once
//!   per input.
//! - `route`: the nanoseconds a router takes per file to choose the cheapest
//!   of K paths by their measured costs, K 4, 16 and 64, beside the fixed
//!   order's one lookup of the file's route, and the milliseconds of either
//!   over a walk of 2,524 files, the corpus's count of text files.
//! - `meet`: the significant tokens, and the bytes the kept parts and a mark of
//!   two bytes a token hold kept apart, against what a kept meet of the two, a
//!   pair a token, holds.
//! - `meet read`: the kept parts' kinds and spans with a two-byte mark a
//!   token, read three ways, each read a sum over every token of its kind,
//!   span length and mark: the readings kept apart and read in step; the same
//!   a second time, the copy arm; a meet of the three kept as one triple a
//!   token; and the meet made for each read by zipping the three. Each way
//!   reads once a round in the same rotated rounds.
//! - `meet reads`: the same pair read 1, 2, 4, 8, 16, 32 and 64 times, four
//!   forms: read in step every time; the meet kept from the first read, made
//!   then and read kept after; the meet made for each read; and the meet kept
//!   once the pair's reads pass the break-even, read in step until then. The
//!   break-even is the reads after which a kept meet has saved what making it
//!   costs, from a single read of each of the three timed five times before
//!   the rounds. Each form reads through the same three functions, one read
//!   in step, one read of a kept meet and the making of a meet, so the forms
//!   differ in what they call and when. In step is read twice a round, the
//!   second the copy arm, and each form is given as the median of its time
//!   over in step's in the same round.
//! - `width`: the width a kept reading is held at, read three ways over the
//!   spans of the kept parts, each read a sum of every span's length: the
//!   spans as kept, at 32 bits, widened to 64 in the reader's loop, the rung
//!   inside one reading; the same a second time, the copy arm; a copy at 64
//!   bits kept beside them, the rung in the path, a reading for each width;
//!   and a copy at 64 bits made for each read, the wider reading made on
//!   demand and not kept. Each way reads once a round in the same rotated
//!   rounds, and the bytes each holds are given.
//!
//! The maps hash with a fold of the key's words, since a content key and a
//! path key are hashes already, and with the standard library's hash beside
//! it in the `find` rows.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use trex::lattice::{ContentKey, Input};

/// Finds a sample takes where `--calls` names no count.
const CALLS: usize = 1_000_000;

/// Rounds where `--rounds` names no count.
const ROUNDS: usize = 7;

/// The paths a router's table names, the kept parts among them.
const PATHS: usize = 64;

/// The text files of the corpus a walk reads.
const WALKED: usize = 2_524;

/// Say `why` on the standard error and end with exit status 2.
fn stop(why: &str) -> ! {
    eprintln!("what_a_reading_path_costs: {why}");
    std::process::exit(2);
}

/// A hash of a key's words folded into one, for keys that are hashes already.
#[derive(Default)]
struct Folding(u64);

impl Hasher for Folding {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0_u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.write_u64(u64::from_le_bytes(word));
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

type Fold = BuildHasherDefault<Folding>;

/// A kept reading as the maps hold it: the spans of the input's first kept
/// part.
type Kept = Arc<Vec<(u32, u32)>>;

/// The canonical text of the path numbered `at` among a table's paths: the
/// kept parts first, then lens chains, cuts, folds and rungs.
fn path_text(at: usize) -> String {
    const LENSES: [&str; 4] = ["", "lens(csv).", "lens(json).", "lens(utf16)."];
    const READINGS: [&str; 4] = ["lex.parts", "lex.tokens", "supertokens", "column"];
    const RUNGS: [&str; 4] = ["u32", "u64", "u16", "u128"];
    format!("bytes.{}{}@{}", LENSES[(at / 16) % 4], READINGS[(at / 4) % 4], RUNGS[at % 4])
}

/// The 64-bit key of a path's canonical text.
fn path_key(text: &str) -> u64 {
    xxhash_rust::xxh3::xxh3_64(text.as_bytes())
}

/// The middle of `times`, the mean of the two middle ones where they number
/// even.
fn median(mut times: Vec<f64>) -> f64 {
    times.sort_by(f64::total_cmp);
    let count = times.len();
    if count % 2 == 1 { times[count / 2] } else { f64::midpoint(times[count / 2 - 1], times[count / 2]) }
}

/// The times of `arms`, a list for each: rounds in which each arm runs once,
/// the one a round starts with moving on by one each round.
fn rounds(count: usize, arms: &mut [&mut dyn FnMut() -> f64]) -> Vec<Vec<f64>> {
    let mut times = vec![Vec::with_capacity(count); arms.len()];
    for round in 0..count {
        for turn in 0..arms.len() {
            let arm = (turn + round) % arms.len();
            times[arm].push(arms[arm]());
        }
    }
    times
}

/// Nanoseconds one of `calls` runs of `find` in a row takes.
fn per_call_ns(calls: usize, find: &mut dyn FnMut() -> usize) -> f64 {
    let clock = Instant::now();
    for _call in 0..calls {
        black_box(find());
    }
    clock.elapsed().as_secs_f64() * 1e9 / calls as f64
}

/// The rows of one file.
fn file_rows(file: &str, bytes: &[u8], rounds_count: usize, calls: usize) {
    let input = Input::new(bytes);
    for source in [r"\W", r"\W:a \W:b \W:c \W:d =a"] {
        let pattern = match trex::parse(source) {
            Ok(pattern) => pattern,
            Err(why) => stop(&format!("{source}: {}", why.msg)),
        };
        black_box(trex::scan_in(&pattern, &input));
    }
    let read = input.read();
    let Some(parts) = read.kept_parts() else { stop(&format!("{file}: the input keeps no lex after its scans")) };
    let significant: usize = parts.iter().map(|part| part.kinds.len()).sum();
    width_rows(file, parts, rounds_count);
    meet_rows(file, parts, rounds_count);
    let key: ContentKey = *read.content_key();
    let first: Kept = Arc::new(parts.first().map_or_else(Vec::new, |part| part.spans.clone()));
    drop(read);

    let texts: Vec<String> = (0..PATHS).map(path_text).collect();
    let mut by_id: HashMap<(ContentKey, u32), Kept, Fold> = HashMap::default();
    let mut by_key: HashMap<(ContentKey, u64), Kept, Fold> = HashMap::default();
    let mut by_key_std: HashMap<(ContentKey, u64), Kept> = HashMap::new();
    for (at, text) in texts.iter().enumerate() {
        let id = u32::try_from(at).expect("64 paths fit a u32");
        by_id.insert((key, id), Arc::clone(&first));
        by_key.insert((key, path_key(text)), Arc::clone(&first));
        by_key_std.insert((key, path_key(text)), Arc::clone(&first));
    }
    let parts_text = texts[0].as_str();
    let mut interned: HashMap<&str, u32> = HashMap::new();
    for (at, text) in texts.iter().enumerate() {
        interned.insert(text.as_str(), u32::try_from(at).expect("64 paths fit a u32"));
    }
    let Some(&parts_id) = interned.get(parts_text) else { stop("the kept parts' path is not interned") };

    let walk = match trex::parse(r"\W \N") {
        Ok(pattern) => pattern,
        Err(why) => stop(&format!("\\W \\N: {}", why.msg)),
    };
    let mut slot = || input.read().kept_parts().map_or(0, <[trex::lexer::Significant]>::len);
    let mut slot_again = || input.read().kept_parts().map_or(0, <[trex::lexer::Significant]>::len);
    let mut map_interned = || by_id.get(&(key, parts_id)).map_or(0, |kept| kept.len());
    let mut map_hashed = || by_key.get(&(key, path_key(parts_text))).map_or(0, |kept| kept.len());
    let mut map_hashed_std = || by_key_std.get(&(key, path_key(parts_text))).map_or(0, |kept| kept.len());
    let mut guarded_interned = || {
        let read = input.read();
        by_id.get(&(*read.content_key(), parts_id)).map_or(0, |kept| kept.len())
    };
    let mut guarded_hashed = || {
        let read = input.read();
        by_key.get(&(*read.content_key(), path_key(parts_text))).map_or(0, |kept| kept.len())
    };
    let times = rounds(
        rounds_count,
        &mut [
            &mut || per_call_ns(calls, &mut slot),
            &mut || per_call_ns(calls, &mut slot_again),
            &mut || per_call_ns(calls, &mut map_interned),
            &mut || per_call_ns(calls, &mut map_hashed),
            &mut || per_call_ns(calls, &mut map_hashed_std),
            &mut || per_call_ns(calls, &mut guarded_interned),
            &mut || per_call_ns(calls, &mut guarded_hashed),
            &mut || {
                let clock = Instant::now();
                black_box(trex::scan_in(&walk, &input));
                clock.elapsed().as_secs_f64() * 1e3
            },
        ],
    );
    let ns: Vec<f64> = times[..7].iter().map(|arm| median(arm.clone())).collect();
    let scan_ms = median(times[7].clone());
    let over_slot = |arm: usize| median(times[arm].iter().zip(&times[0]).map(|(way, slot)| way / slot).collect());
    println!(
        "find\t{file}\t{} bytes\t{significant} significant tokens\tslot {:.2} ns\tslot again {:.2} ns\tmap, interned {:.2} ns\tmap, hashed {:.2} ns\tmap, hashed, standard hash {:.2} ns\tbehind the guard: interned {:.2} ns, {:.3} of the slot\thashed {:.2} ns, {:.3} of the slot\tslot again {:.3} of the slot",
        bytes.len(),
        ns[0],
        ns[1],
        ns[2],
        ns[3],
        ns[4],
        ns[5],
        over_slot(5),
        ns[6],
        over_slot(6),
        over_slot(1)
    );
    let share = |ns: f64| ns / (scan_ms * 1e6);
    println!(
        "scan\t{file}\t{scan_ms:.4} ms\ta find's share: slot {:.2e}\tmap, interned {:.2e}\tmap, hashed {:.2e}\tmap, hashed, standard hash {:.2e}",
        share(ns[0]),
        share(ns[2]),
        share(ns[3]),
        share(ns[4])
    );

    let mut intern_times = Vec::with_capacity(rounds_count);
    for _round in 0..rounds_count {
        let clock = Instant::now();
        for _input in 0..10_000 {
            let mut map: HashMap<&str, u32> = HashMap::with_capacity(PATHS);
            for (at, text) in texts.iter().enumerate() {
                map.insert(text.as_str(), at as u32);
            }
            black_box(map);
        }
        intern_times.push(clock.elapsed().as_secs_f64() * 1e9 / 10_000.0);
    }
    println!("intern\t{file}\t{PATHS} paths\t{:.0} ns an input", median(intern_times));

    let meet_pair = std::mem::size_of::<(u32, (u32, u32), u16)>();
    let apart = significant * (std::mem::size_of::<u32>() + std::mem::size_of::<(u32, u32)>() + std::mem::size_of::<u16>());
    let meet = significant * meet_pair;
    println!("meet\t{file}\t{significant} significant tokens\tapart {apart} bytes\tmeet {meet} bytes\tmeet over apart {:.3}\tmeet kept beside both {:.3}", meet as f64 / apart as f64, (meet + apart) as f64 / apart as f64);
}

/// The width rows of one file's kept parts: their spans read at the 32 bits
/// they are kept at and widened in the loop, against a 64-bit copy kept
/// beside them and a 64-bit copy made for each read, each read a sum of every
/// span's length, all three held to one sum first.
fn width_rows(file: &str, parts: &[trex::lexer::Significant], rounds_count: usize) {
    let spans: usize = parts.iter().map(|part| part.spans.len()).sum();
    let wide: Vec<(u64, u64)> = parts.iter().flat_map(|part| part.spans.iter()).map(|&(start, end)| (u64::from(start), u64::from(end))).collect();
    let narrow_sum = || parts.iter().flat_map(|part| part.spans.iter()).map(|&(start, end)| u64::from(end) - u64::from(start)).sum::<u64>();
    let wide_sum = || wide.iter().map(|&(start, end)| end - start).sum::<u64>();
    let made_sum = || {
        let made: Vec<(u64, u64)> = parts.iter().flat_map(|part| part.spans.iter()).map(|&(start, end)| (u64::from(start), u64::from(end))).collect();
        made.iter().map(|&(start, end)| end - start).sum::<u64>()
    };
    let (narrow, kept, made) = (narrow_sum(), wide_sum(), made_sum());
    if narrow != kept || narrow != made {
        stop(&format!("{file}: the sums of the spans' lengths differ: {narrow} at 32 bits, {kept} kept at 64, {made} made at 64"));
    }
    let timed = |sum: &dyn Fn() -> u64| {
        let clock = Instant::now();
        black_box(sum());
        clock.elapsed().as_secs_f64() * 1e3
    };
    let times = rounds(rounds_count, &mut [&mut || timed(&narrow_sum), &mut || timed(&narrow_sum), &mut || timed(&wide_sum), &mut || timed(&made_sum)]);
    let ms: Vec<f64> = times.iter().map(|arm| median(arm.clone())).collect();
    let narrow_bytes = spans * std::mem::size_of::<(u32, u32)>();
    let wide_bytes = spans * std::mem::size_of::<(u64, u64)>();
    println!(
        "width\t{file}\t{spans} spans\t32 bits kept {narrow_bytes} bytes\t64 bits kept beside {wide_bytes} bytes\t32 bits widened in the loop {:.3} ms\tagain {:.3} ms\t64 bits kept {:.3} ms\t64 bits made each read {:.3} ms",
        ms[0], ms[1], ms[2], ms[3]
    );
}

/// A meet a token: the token's kind, its span and its mark.
type Met = (u32, (u32, u32), u16);

/// One read of the kept parts and the marks in step: the sum over every token
/// of its kind, its span's length and its mark.
#[inline(never)]
fn read_in_step(parts: &[trex::lexer::Significant], marks: &[u16]) -> u64 {
    parts
        .iter()
        .flat_map(|part| part.kinds.iter().zip(&part.spans))
        .zip(marks)
        .map(|((&kind, &(start, end)), &mark)| u64::from(kind) + u64::from(end - start) + u64::from(mark))
        .sum()
}

/// One read of a kept meet: the same sum, from the meet.
#[inline(never)]
fn read_met(met: &[Met]) -> u64 {
    met.iter().map(|&(kind, (start, end), mark)| u64::from(kind) + u64::from(end - start) + u64::from(mark)).sum()
}

/// The meet of the kept parts and the marks, made.
#[inline(never)]
fn make_met(parts: &[trex::lexer::Significant], marks: &[u16]) -> Vec<Met> {
    parts.iter().flat_map(|part| part.kinds.iter().zip(&part.spans)).zip(marks).map(|((&kind, &span), &mark)| (kind, span, mark)).collect()
}

/// The meet rows of one file's kept parts: their kinds and spans read with a
/// two-byte mark a token beside them, the two kept apart and read in step,
/// against a meet of the three kept as one triple a token, and the meet made
/// by zipping them for each read; each read a sum over every token of its
/// kind, its span's length and its mark, the three held to one sum first.
fn meet_rows(file: &str, parts: &[trex::lexer::Significant], rounds_count: usize) {
    let marks: Vec<u16> = parts.iter().flat_map(|part| part.kinds.iter().zip(&part.spans)).map(|(&kind, &(start, _end))| (kind ^ start) as u16).collect();
    let zipped = || parts.iter().flat_map(|part| part.kinds.iter().zip(&part.spans)).zip(&marks).map(|((&kind, &span), &mark)| (kind, span, mark));
    let kept: Vec<(u32, (u32, u32), u16)> = zipped().collect();
    let read = |(kind, (start, end), mark): (u32, (u32, u32), u16)| u64::from(kind) + u64::from(end - start) + u64::from(mark);
    let apart_sum = || zipped().map(read).sum::<u64>();
    let kept_sum = || kept.iter().copied().map(read).sum::<u64>();
    let made_sum = || {
        let made: Vec<(u32, (u32, u32), u16)> = zipped().collect();
        made.into_iter().map(read).sum::<u64>()
    };
    let (apart, met, made) = (apart_sum(), kept_sum(), made_sum());
    if apart != met || apart != made {
        stop(&format!("{file}: the sums over the meet differ: {apart} apart, {met} kept, {made} made"));
    }
    let timed = |sum: &dyn Fn() -> u64| {
        let clock = Instant::now();
        black_box(sum());
        clock.elapsed().as_secs_f64() * 1e3
    };
    let times = rounds(rounds_count, &mut [&mut || timed(&apart_sum), &mut || timed(&apart_sum), &mut || timed(&kept_sum), &mut || timed(&made_sum)]);
    let ms: Vec<f64> = times.iter().map(|arm| median(arm.clone())).collect();
    println!(
        "meet read\t{file}\t{} tokens\tapart, read in step {:.3} ms\tagain {:.3} ms\ta kept meet {:.3} ms\ta meet made each read {:.3} ms",
        marks.len(),
        ms[0],
        ms[1],
        ms[2],
        ms[3]
    );

    // Every form below reads through the same three functions, so the forms
    // differ in what they call and when, never in how a call compiles.
    let once = |sum: &dyn Fn() -> u64| median((0..5).map(|_time| timed(sum)).collect());
    let (apart_ms, kept_ms, made_ms) = (once(&|| read_in_step(parts, &marks)), once(&|| read_met(&kept)), once(&|| read_met(&make_met(parts, &marks))));
    let break_even = if apart_ms > kept_ms { ((made_ms - kept_ms) / (apart_ms - kept_ms)).ceil() as usize } else { usize::MAX };
    for reads in [1_usize, 2, 4, 8, 16, 32, 64] {
        let in_step = || (0..reads).map(|_read| read_in_step(parts, &marks)).sum::<u64>();
        let kept_from_the_first = || {
            let met = make_met(parts, &marks);
            (0..reads).map(|_read| read_met(&met)).sum::<u64>()
        };
        let made_each_read = || (0..reads).map(|_read| read_met(&make_met(parts, &marks))).sum::<u64>();
        let past_the_break_even = || {
            let mut kept_meet: Option<Vec<Met>> = None;
            let mut total = 0_u64;
            for count in 0..reads {
                if kept_meet.is_none() && count >= break_even {
                    kept_meet = Some(make_met(parts, &marks));
                }
                total += match &kept_meet {
                    Some(met) => read_met(met),
                    None => read_in_step(parts, &marks),
                };
            }
            total
        };
        let sums = [in_step(), kept_from_the_first(), made_each_read(), past_the_break_even()];
        if sums.iter().any(|&sum| sum != sums[0]) {
            stop(&format!("{file}: the sums of {reads} reads differ: {sums:?}"));
        }
        let times = rounds(
            rounds_count,
            &mut [&mut || timed(&in_step), &mut || timed(&in_step), &mut || timed(&kept_from_the_first), &mut || timed(&made_each_read), &mut || timed(&past_the_break_even)],
        );
        let over_in_step = |arm: usize| median(times[arm].iter().zip(&times[0]).map(|(form, step)| form / step).collect());
        println!(
            "meet reads\t{file}\t{reads} reads\tbreak-even {}\tin step {:.3} ms\tagain {:.3}\tkept from the first read {:.3}\tmade each read {:.3}\tkept past the break-even {:.3}",
            if break_even == usize::MAX { "never".to_string() } else { break_even.to_string() },
            median(times[0].clone()),
            over_in_step(1),
            over_in_step(2),
            over_in_step(3),
            over_in_step(4)
        );
    }
}

/// The router's rows: choosing among K paths per file by measured cost,
/// beside the fixed order's one lookup, over a walk of [`WALKED`] files.
fn route_rows(rounds_count: usize) {
    let pattern: u64 = 0x5EED_0000_0000_0001;
    let mut fixed: HashMap<(u64, u64), u8, Fold> = HashMap::default();
    for file in 0..WALKED as u64 {
        fixed.insert((file, pattern), (file % 7) as u8);
    }
    let fixed_ns = {
        let mut times = Vec::with_capacity(rounds_count);
        for _round in 0..rounds_count {
            let clock = Instant::now();
            for file in 0..WALKED as u64 {
                black_box(fixed.get(&(file, pattern)));
            }
            times.push(clock.elapsed().as_secs_f64() * 1e9 / WALKED as f64);
        }
        median(times)
    };
    for candidates in [4_usize, 16, 64] {
        let paths: Vec<u64> = (0..candidates).map(|at| path_key(&path_text(at))).collect();
        let mut costs: HashMap<(u64, u64, u64), u32, Fold> = HashMap::default();
        for file in 0..WALKED as u64 {
            for (at, &path) in paths.iter().enumerate() {
                costs.insert((file, pattern, path), ((file as usize * 31 + at * 17) % 997) as u32);
            }
        }
        let mut times = Vec::with_capacity(rounds_count);
        for _round in 0..rounds_count {
            let clock = Instant::now();
            for file in 0..WALKED as u64 {
                let cheapest = paths.iter().filter_map(|&path| costs.get(&(file, pattern, path)).map(|&cost| (cost, path))).min();
                black_box(cheapest);
            }
            times.push(clock.elapsed().as_secs_f64() * 1e9 / WALKED as f64);
        }
        let routed_ns = median(times);
        println!(
            "route\t{candidates} paths\t{routed_ns:.1} ns a file\tthe fixed order {fixed_ns:.1} ns a file\tover a walk of {WALKED} files {:.3} ms against {:.3} ms",
            routed_ns * WALKED as f64 / 1e6,
            fixed_ns * WALKED as f64 / 1e6
        );
    }
}

fn main() {
    let mut files: Vec<String> = Vec::new();
    let (mut rounds_count, mut calls) = (ROUNDS, CALLS);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--rounds" | "--calls" => {
                let Some(given) = args.next() else { stop(&format!("{arg} takes a count")) };
                let count: usize = match given.parse() {
                    Ok(count) if count > 0 => count,
                    Ok(_zero) => stop(&format!("{arg} takes a count over 0")),
                    Err(why) => stop(&format!("{arg} {given}: {why}")),
                };
                if arg == "--rounds" {
                    rounds_count = count;
                } else {
                    calls = count;
                }
            }
            flag if flag.starts_with("--") => stop(&format!("{flag} is no option of this example")),
            _a_file => files.push(arg),
        }
    }
    if files.is_empty() {
        stop("name one file or more");
    }
    for file in &files {
        let bytes = match std::fs::read(file) {
            Ok(bytes) => bytes,
            Err(why) => stop(&format!("{file}: {why}")),
        };
        file_rows(file, &bytes, rounds_count, calls);
    }
    route_rows(rounds_count);
}

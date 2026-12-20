//! What a volume lens would read of a volume, and what each choice costs:
//! the numbers that decide a volume's buffer, its tokens, its values and its
//! bits, each single reading beside the hybrid that makes a reading on the
//! first question that needs it and answers each question from the reading
//! measured faster.
//!
//! Each argument is a DICOM file, a NIfTI file or a folder. For a file,
//! "read" is `trex::dicom::read` over a DICOM file's bytes, or
//! `trex::nifti::read` over a NIfTI file's, and "volume" is the volume
//! `trex::volume::from_dicom` or `trex::volume::from_nifti` builds from it. A
//! folder's DICOM files, its subfolders walked, are grouped into series by
//! their series instance UID and grid, and each series' frames are ordered
//! along the normal of its first file: "open" is reading every file, its
//! volume and its group, and ordering the frames; "join" copies each series'
//! frames into one buffer in that order, the volume read from it. A file
//! that reads as no volume, and a series left in file order, are listed with
//! why.
//! Then, for a volume whose slices are its voxels as written:
//!
//! - "assemble" copies the slices into one buffer in their order along the
//!   normal, along a row fastest, then from row to row, then from slice to
//!   slice: what a volume costs where its slices are not one run in that
//!   order already;
//! - "normalize" is `trex::volume::normalized`, each sample written as the
//!   value its stored bits hold: what a volume of values, rather than of the
//!   words as written, costs;
//! - "voxel tokens" writes one `trex::token::Token` a voxel, 16 bytes each:
//!   what a cut of one token a voxel holds and costs before any run or axis;
//! - "rules" is `trex::volume::voxel_rules`, the same tokens as the grid's
//!   rules; its walk is checked to give every stored token's start in order;
//!   three scans of every token's start are timed: the stored tokens, the
//!   rules' walk a record at a time, and their walk a run at a time,
//!   `trex::repeats::Grammar::walk_runs`;
//! - "lookups" read the tokens of 2^20 voxels picked at random from the
//!   rules alone, `Grammar::get`, from the stored tokens alone, and through
//!   `trex::volume::Voxels::token`, which reads the rules and stores the
//!   tokens once its lookups reach `trex::volume::STORE_AFTER_THOUSANDTHS` of
//!   the voxels, with whether it stored them; "store" is the time
//!   `Voxels::stored` takes to make them, and "break even" the lookups whose
//!   time saved from the rules' equals it;
//! - "values" says whether every word is its value, with the time
//!   `trex::volume::clean` takes to find it; then a pass reading every
//!   sample's value through its stored bits, a pass reading every word of
//!   `Voxels::values` as itself, and, where a word is not its value, "break
//!   even", the passes whose time saved equals writing out the values; and
//!   2^20 values read at random through `Voxels::value`,
//!   through the stored bits before any reading is made and from the values
//!   after;
//! - "pixels cut" is the pixels cut over the first slice, where its samples
//!   take a pixel form, eight or sixteen unsigned bits, with its runs, rows
//!   and axes: the whole cost a voxel takes under a cut of that shape;
//! - the bits are measured over a sample, the volume's first whole slices up
//!   to 1 MiB and at least one: the seam's PPM coder at order 8 over the
//!   voxels as written, with the time that one coding takes, and seam's
//!   adaptive order-0 coder and the PPM coder over the residuals of LOCO-I's
//!   median edge predictor within each slice, with the time the prediction
//!   and the order-0 coding take, then over those residuals less the same
//!   place's in the slice before; then the same two readings, the voxels as
//!   written and the residuals within each slice, over every byte of the
//!   volume by the array coder, `trex::seam::adaptive_byte_bits_arrays`, at
//!   orders 0, 1 and 2, with each coding's time, and the reading each coder
//!   prices shorter.
//!
//! Times are medians over the rounds, in milliseconds, but for the codings,
//! each timed once.
//!
//! Usage: `what_a_volume_lens_reads <rounds> <file or folder>...`

use std::collections::BTreeMap;
use std::hint::black_box;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::Instant;

use trex::dicom::Dicom;
use trex::samples::SampleValue;
use trex::token::{Token, TokenKind};
use trex::volume::{Volume, Voxels};

/// The most voxel bytes the PPM coder's bits are measured over, in whole
/// slices.
const BITS_SAMPLE: usize = 1 << 20;

/// How many voxels the lookups at random read.
const LOOKUPS: usize = 1 << 20;

/// The series instance UID's tag.
const SERIES_UID: u32 = 0x0020_000E;

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn timed(rounds: usize, mut call: impl FnMut()) -> f64 {
    let mut times = Vec::with_capacity(rounds);
    for _round in 0..rounds {
        let clock = Instant::now();
        call();
        times.push(clock.elapsed().as_secs_f64() * 1e3);
    }
    median(times)
}

fn ms_since(clock: Instant) -> f64 {
    clock.elapsed().as_secs_f64() * 1e3
}

/// `count` indices below `len`, spread by a xorshift generator from a fixed
/// seed, so every run reads the same ones.
fn spread(len: u64, count: usize) -> Vec<u64> {
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    (0..count)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % len.max(1)
        })
        .collect()
}

/// The volume's voxels copied into one buffer, its slices in their order
/// along the normal, from `b`, the bytes the slices are spans of.
fn assemble(volume: &Volume, b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(volume.slice_bytes() * volume.slices.len());
    for &s in &volume.order {
        let (start, end) = volume.slices[s as usize];
        out.extend_from_slice(&b[start..end]);
    }
    out
}

/// Every sample's value, or `None` for a float form, which the predictor
/// does not read.
fn values(volume: &Volume, voxels: &[u8]) -> Option<Vec<i64>> {
    if volume.form.float() {
        return None;
    }
    let width = volume.form.bytes();
    Some(
        voxels
            .chunks_exact(width)
            .map(|s| match volume.form.value(s) {
                Some(SampleValue::Int(v)) => v,
                Some(SampleValue::Float(_)) | None => panic!("an integer form reads every sample of its width"),
            })
            .collect(),
    )
}

fn zigzag(d: i64) -> u64 {
    ((d << 1) ^ (d >> 63)) as u64
}

/// The residuals of LOCO-I's median edge predictor within each slice, for
/// each channel apart, as zigzag words, and the same less the residual at
/// the same place in the slice before.
fn residuals(volume: &Volume, values: &[i64]) -> (Vec<u64>, Vec<u64>) {
    let within = within_slices(volume, values);
    let slice = volume.nx as usize * volume.ny as usize * volume.channels as usize;
    let across: Vec<u64> = (0..within.len()).map(|k| zigzag(if k >= slice { within[k] - within[k - slice] } else { within[k] })).collect();
    (within.into_iter().map(zigzag).collect(), across)
}

/// The residuals of LOCO-I's median edge predictor within each slice, for
/// each channel apart.
fn within_slices(volume: &Volume, values: &[i64]) -> Vec<i64> {
    let (nx, ny, ch) = (volume.nx as usize, volume.ny as usize, volume.channels as usize);
    let nz = values.len() / (nx * ny * ch);
    let mut within = vec![0i64; values.len()];
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                for c in 0..ch {
                    let at = |x: usize, y: usize| ((z * ny + y) * nx + x) * ch + c;
                    let a = if x > 0 { values[at(x - 1, y)] } else if y > 0 { values[at(x, y - 1)] } else { 0 };
                    let n = if y > 0 { values[at(x, y - 1)] } else { a };
                    let nw = if x > 0 && y > 0 { values[at(x - 1, y - 1)] } else { n };
                    let predicted = if nw >= a.max(n) {
                        a.min(n)
                    } else if nw <= a.min(n) {
                        a.max(n)
                    } else {
                        a + n - nw
                    };
                    within[at(x, y)] = values[at(x, y)] - predicted;
                }
            }
        }
    }
    within
}

/// Words written in the fewest little-endian bytes that hold the largest.
fn packed(words: &[u64]) -> Vec<u8> {
    let width = words.iter().copied().max().map_or(1, |largest| (8 - largest.leading_zeros() as usize / 8).max(1));
    let mut out = Vec::with_capacity(words.len() * width);
    for &w in words {
        out.extend_from_slice(&w.to_le_bytes()[..width]);
    }
    out
}

fn report(rounds: usize, file: &str, b: &[u8]) {
    if trex::nifti::is_nifti(b) {
        let nifti = match trex::nifti::read(b) {
            Ok(nifti) => nifti,
            Err(why) => {
                println!("{file}\tdoes not read: {why}");
                return;
            }
        };
        let read_ms = timed(rounds, || {
            black_box(trex::nifti::read(b).expect("it read once"));
        });
        let volume = match trex::volume::from_nifti(&nifti) {
            Ok(volume) => volume,
            Err(why) => {
                println!("{file}\tread_ms={read_ms:.3}\tno volume: {why}");
                return;
            }
        };
        println!(
            "{file}\tbytes={}\tread_ms={read_ms:.3}\tnifti={}\tdims={:?}\tdatatype={}\tform={}\tchannels={}\tspacing={:?}\tunits={}\tqform={}\tsform={}",
            b.len(),
            nifti.version,
            nifti.dims,
            nifti.datatype,
            volume.form.label(),
            volume.channels,
            volume.spacing,
            nifti.units,
            nifti.qform_code,
            nifti.sform_code
        );
        measure(rounds, &volume, b);
        return;
    }
    if !trex::dicom::is_dicom(b) {
        println!("{file}\tneither a NIfTI magic nor a DICOM preamble");
        return;
    }
    let dicom = match trex::dicom::read(b) {
        Ok(dicom) => dicom,
        Err(why) => {
            println!("{file}\tdoes not read: {why}");
            return;
        }
    };
    let read_ms = timed(rounds, || {
        black_box(trex::dicom::read(b).expect("it read once"));
    });
    let volume = match trex::volume::from_dicom(&dicom, b) {
        Ok(volume) => volume,
        Err(why) => {
            println!("{file}\tread_ms={read_ms:.3}\telements={}\tno volume: {why}", dicom.elements.len());
            return;
        }
    };
    println!(
        "{file}\tbytes={}\tread_ms={read_ms:.3}\telements={}\tsyntax={}\tgrid={}x{}x{}\tchannels={}\tform={}\tstored={}\thigh={}\tencapsulated={}\tin_order={}\tpositions={}\tspacing={:?}",
        b.len(),
        dicom.elements.len(),
        dicom.syntax.uid,
        volume.nx,
        volume.ny,
        volume.nz,
        volume.channels,
        volume.form.label(),
        volume.stored,
        volume.high,
        volume.encapsulated,
        volume.in_order(),
        volume.positions.len(),
        volume.spacing
    );
    measure(rounds, &volume, dicom.data_set_bytes(b));
}

/// Every file under `dir`, its subfolders walked, in sorted order.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|why| panic!("cannot list {}: {why}", dir.display()))
        .map(|entry| entry.unwrap_or_else(|why| panic!("cannot list {}: {why}", dir.display())).path())
        .collect();
    entries.sort();
    let mut out = Vec::new();
    for path in entries {
        if path.is_dir() {
            out.extend(files_under(&path));
        } else {
            out.push(path);
        }
    }
    out
}

/// A series' key: its UID, its grid and its voxels' form, so the frames of
/// one key read as one volume.
type SeriesKey = (String, u32, u32, u32, u8, u32, u32, bool);

/// Each file of a folder read: its data set and its volume, or why it reads
/// as no volume.
type Opened = Vec<Result<(Dicom, Volume), String>>;

/// A folder's series: for each key, its frames in their order along the
/// normal of its first file, each frame its file's index and its own; how
/// many files read as volumes; each file that did not, and each series left
/// in file order, with why.
struct Series {
    frames: BTreeMap<SeriesKey, Vec<(usize, usize)>>,
    volumes: usize,
    refused: Vec<(usize, String)>,
    unordered: Vec<(String, String)>,
}

/// The data set and volume of file `f`, which a series' frames name only
/// where it read as a volume.
fn opened(read: &Opened, f: usize) -> &(Dicom, Volume) {
    match &read[f] {
        Ok(pair) => pair,
        Err(why) => panic!("a series names file {f}, which read as no volume: {why}"),
    }
}

/// Every file of `files` read, each one's volume built and keyed, and each
/// key's frames ordered along its first file's normal.
fn open(files: &[Vec<u8>]) -> (Opened, Series) {
    let mut read: Opened = Vec::with_capacity(files.len());
    let mut frames: BTreeMap<SeriesKey, Vec<(usize, usize)>> = BTreeMap::new();
    let mut refused = Vec::new();
    let mut volumes = 0;
    for (f, b) in files.iter().enumerate() {
        let one = if trex::dicom::is_dicom(b) {
            match trex::dicom::read(b) {
                Ok(d) => match trex::volume::from_dicom(&d, b) {
                    Ok(v) => Ok((d, v)),
                    Err(why) => Err(format!("no volume: {why}")),
                },
                Err(why) => Err(format!("does not read: {why}")),
            }
        } else {
            Err("no DICOM preamble".to_string())
        };
        match &one {
            Ok((d, v)) => {
                volumes += 1;
                let uid = match d.find(SERIES_UID) {
                    Some(k) => d.text(b, k),
                    None => String::new(),
                };
                let key = (uid, v.nx, v.ny, v.channels, v.form.code(), v.stored, v.high, v.encapsulated);
                frames.entry(key).or_default().extend((0..v.slices.len()).map(|k| (f, k)));
            }
            Err(why) => refused.push((f, why.clone())),
        }
        read.push(one);
    }
    let mut unordered = Vec::new();
    for (key, list) in &mut frames {
        let Some(&(first, _)) = list.first() else { continue };
        let normal = match opened(&read, first).0.normal(&files[first]) {
            Ok(Some(normal)) => normal,
            Ok(None) => {
                unordered.push((key.0.clone(), "its first file writes no orientation".to_string()));
                continue;
            }
            Err(why) => {
                unordered.push((key.0.clone(), why));
                continue;
            }
        };
        let place = |&(f, k): &(usize, usize)| -> f64 {
            let v = &opened(&read, f).1;
            v.positions.get(k).map_or(0.0, |p| p[0] * normal[0] + p[1] * normal[1] + p[2] * normal[2])
        };
        list.sort_by(|a, c| place(a).total_cmp(&place(c)));
    }
    (read, Series { frames, volumes, refused, unordered })
}

/// One series' frames copied into one buffer in their order, from each
/// file's data set bytes.
fn join(files: &[Vec<u8>], read: &Opened, frames: &[(usize, usize)]) -> Vec<u8> {
    let mut out = Vec::new();
    for &(f, k) in frames {
        let (d, v) = opened(read, f);
        let (start, end) = v.slices[k];
        out.extend_from_slice(&d.data_set_bytes(&files[f])[start..end]);
    }
    out
}

/// Every series of the DICOM files under `dir`, each measured as one volume.
fn series(rounds: usize, dir: &Path) {
    let paths = files_under(dir);
    let files: Vec<Vec<u8>> = paths.iter().map(|p| std::fs::read(p).unwrap_or_else(|why| panic!("cannot read {}: {why}", p.display()))).collect();
    let open_ms = timed(rounds, || {
        black_box(open(&files));
    });
    let (read, found) = open(&files);
    println!(
        "{}\tfolder\tfiles={}\tvolumes={}\trefused={}\tseries={}\topen_ms={open_ms:.3}",
        dir.display(),
        files.len(),
        found.volumes,
        found.refused.len(),
        found.frames.len()
    );
    for (f, why) in &found.refused {
        println!("  refused {}\t{why}", paths[*f].display());
    }
    for (uid, why) in &found.unordered {
        println!("  in file order {uid}\t{why}");
    }
    for (key, frames) in &found.frames {
        let (uid, nx, ny, channels, _, stored, high, encapsulated) = key;
        let Some(&(first, _)) = frames.first() else { continue };
        let (d0, v0) = opened(&read, first);
        let mut files_in: Vec<usize> = frames.iter().map(|&(f, _)| f).collect();
        files_in.sort_unstable();
        files_in.dedup();
        let head = format!(
            "  series {uid}\tfiles={}\tgrid={nx}x{ny}x{}\tchannels={channels}\tform={}\tstored={stored}\thigh={high}\tsyntax={}",
            files_in.len(),
            frames.len(),
            v0.form.label(),
            d0.syntax.uid
        );
        if *encapsulated {
            println!("{head}\tcompressed frames");
            continue;
        }
        let join_ms = timed(rounds, || {
            black_box(join(&files, &read, frames));
        });
        let joined = join(&files, &read, frames);
        let slice = v0.slice_bytes();
        let positions: Vec<[f64; 3]> = frames.iter().filter_map(|&(f, k)| opened(&read, f).1.positions.get(k).copied()).collect();
        let count = u32::try_from(frames.len()).expect("a series' frames count");
        let volume = Volume {
            nz: count,
            further: Vec::new(),
            slices: (0..frames.len()).map(|k| (k * slice, (k + 1) * slice)).collect(),
            positions: if positions.len() == frames.len() { positions } else { Vec::new() },
            order: (0..count).collect(),
            ..v0.clone()
        };
        println!("{head}\tjoin_ms={join_ms:.3}\tbytes={}", joined.len());
        measure(rounds, &volume, &joined);
    }
}

/// The measurements of `volume`, whose slices are spans of `source`.
fn measure(rounds: usize, volume: &Volume, source: &[u8]) {
    if volume.encapsulated {
        println!("  compressed frames: {}", volume.slices.len());
        return;
    }
    let held = match Voxels::new(volume, source) {
        Ok(held) => held,
        Err(why) => {
            println!("  no voxels: {why}");
            return;
        }
    };
    let in_place = if held.in_place() { "yes" } else { "no, copied" };
    let voxels_count = volume.voxels();
    let assemble_ms = timed(rounds, || {
        black_box(assemble(volume, source));
    });
    let voxels = held.words();
    let normalize_ms = timed(rounds, || {
        black_box(trex::volume::normalized(volume, voxels));
    });
    let voxel = volume.voxel_bytes();
    let kind = TokenKind::Sample(volume.form);
    let tokens_ms = timed(rounds, || {
        let tokens: Vec<Token> = (0..voxels.len() / voxel).map(|k| Token::new(kind, k * voxel, (k + 1) * voxel)).collect();
        black_box(tokens);
    });
    let per_voxel = |ms: f64| ms * 1e6 / voxels_count.max(1) as f64;
    println!(
        "  in_place={in_place}\tassemble_ms={assemble_ms:.3}\tnormalize_ms={normalize_ms:.3}\tvoxels={voxels_count}\tvoxel_tokens_ms={tokens_ms:.3}\tvoxel_token_ns={:.2}\tvoxel_token_bytes={}\tvoxel_bytes={}",
        per_voxel(tokens_ms),
        voxels_count * 16,
        voxels.len()
    );
    let rules_ms = timed(rounds, || {
        black_box(trex::volume::voxel_rules(volume).expect("the grid's bytes count"));
    });
    let grammar = held.rules();
    let tokens: Vec<Token> = (0..voxels.len() / voxel).map(|k| Token::new(kind, k * voxel, (k + 1) * voxel)).collect();
    let same = tokens.iter().map(|t| t.start() as u64).eq(grammar.walk().map(|placed| placed.base + placed.record.start() as u64));
    assert!(same, "the grammar's walk gives every stored token's start in order");
    let walk_stored_ms = timed(rounds, || {
        let mut sum = 0u64;
        for t in &tokens {
            sum = sum.wrapping_add(t.start() as u64);
        }
        black_box(sum);
    });
    drop(tokens);
    let walk_rules_ms = timed(rounds, || {
        let mut sum = 0u64;
        for placed in grammar.walk() {
            sum = sum.wrapping_add(placed.base + placed.record.start() as u64);
        }
        black_box(sum);
    });
    let walk_runs_ms = timed(rounds, || {
        let mut sum = 0u64;
        for run in grammar.walk_runs() {
            for t in run.records {
                sum = sum.wrapping_add(run.base + t.start() as u64);
            }
        }
        black_box(sum);
    });
    println!(
        "  rules_ms={rules_ms:.3}\trules={}\trule_terminals={}\twalk_stored_ns={:.2}\twalk_rules_ns={:.2}\twalk_runs_ns={:.2}",
        grammar.rule_count(),
        grammar.terminal_count(),
        per_voxel(walk_stored_ms),
        per_voxel(walk_rules_ms),
        per_voxel(walk_runs_ms)
    );
    lookups(rounds, volume, source);
    values_hybrid(rounds, volume, source, &held);
    let width = NonZeroU32::new(volume.nx).expect("a volume of columns");
    match trex::pixels::PixelForm::new(volume.channels, volume.form.bits(), volume.form.big()) {
        Some(form) if !volume.form.signed() => {
            let layout = trex::pixels::PixelLayout::of(form, width, volume.ny);
            let slice = &voxels[..volume.slice_bytes()];
            let cut_ms = timed(rounds, || {
                black_box(trex::pixels::cut_as(slice, layout).expect("the slice cuts"));
            });
            let pixels = u64::from(volume.nx) * u64::from(volume.ny);
            println!("  pixels_cut_ms={cut_ms:.3}\tpixels_cut_ns={:.2}", cut_ms * 1e6 / pixels as f64);
        }
        Some(_) | None => println!("  pixels cut: {} samples take no pixel form", volume.form.label()),
    }
    bits(volume, voxels);
}

/// The tokens of voxels picked at random from the rules alone, from the
/// stored tokens alone, and through the holder, which reads the rules and
/// stores the tokens once its lookups reach its share of the voxels, each
/// round from a holder made afresh; and the time making the stored tokens
/// takes. The stored tokens are let go at the end.
fn lookups(rounds: usize, volume: &Volume, source: &[u8]) {
    let fresh = Voxels::new(volume, source).expect("the voxels held once");
    let rules = fresh.rules();
    let picks = spread(rules.len(), LOOKUPS);
    let from_rules_ms = timed(rounds, || {
        let mut sum = 0u64;
        for &i in &picks {
            let placed = rules.get(i).expect("a voxel inside the volume");
            sum = sum.wrapping_add(placed.base + placed.record.start() as u64);
        }
        black_box(sum);
    });
    let open_ms = timed(rounds, || {
        black_box(Voxels::new(volume, source).expect("the voxels held once"));
    });
    let store_ms = timed(rounds, || {
        let voxels = Voxels::new(volume, source).expect("the voxels held once");
        black_box(voxels.stored().len());
    }) - open_ms;
    let stored = Voxels::new(volume, source).expect("the voxels held once");
    let tokens = stored.stored();
    let from_stored_ms = timed(rounds, || {
        let mut sum = 0u64;
        for &i in &picks {
            sum = sum.wrapping_add(tokens[i as usize].start() as u64);
        }
        black_box(sum);
    });
    let routed = |voxels: &Voxels<'_>| {
        let mut sum = 0u64;
        for &i in &picks {
            sum = sum.wrapping_add(voxels.token(i).expect("a voxel inside the volume").start() as u64);
        }
        black_box(sum);
    };
    let routed_ms = timed(rounds, || routed(&Voxels::new(volume, source).expect("the voxels held once"))) - open_ms;
    let after = Voxels::new(volume, source).expect("the voxels held once");
    routed(&after);
    let per_lookup = |ms: f64| ms * 1e6 / LOOKUPS as f64;
    let gap = per_lookup(from_rules_ms) - per_lookup(from_stored_ms);
    let break_even = if gap > 0.0 { format!("{:.0}", store_ms * 1e6 / gap) } else { "never".to_string() };
    println!(
        "  lookups={LOOKUPS}\tfrom_rules_ns={:.2}\tfrom_stored_ns={:.2}\trouted_ns={:.2}\trouted_stored={}\tstore_ms={store_ms:.3}\tbreak_even_lookups={break_even}\trules_bytes_about={}\tstored_bytes={}",
        per_lookup(from_rules_ms),
        per_lookup(from_stored_ms),
        per_lookup(routed_ms),
        after.is_stored(),
        16 * rules.terminal_count() + 32 * (volume.ny as usize + volume.slices.len()),
        16 * tokens.len()
    );
}

/// Whether the words are their values, and what reading every value costs
/// through the stored bits, from the words as themselves and from the values
/// written out.
fn values_hybrid(rounds: usize, volume: &Volume, source: &[u8], held: &Voxels<'_>) {
    if volume.form.float() {
        println!("  values: {} words are their values", volume.form.label());
        return;
    }
    let words = held.words();
    let width = volume.form.bytes();
    let samples = words.len() / width;
    let clean_ms = timed(rounds, || {
        black_box(trex::volume::clean(volume, words));
    });
    let clean = held.is_clean();
    let unclean = words.chunks_exact(width).filter(|&s| volume.stored_value(s).map(SampleValue::Int) != volume.form.value(s)).count();
    let through_bits_ms = timed(rounds, || {
        let mut sum = 0i64;
        for s in words.chunks_exact(width) {
            sum = sum.wrapping_add(volume.stored_value(s).expect("an integer form's sample"));
        }
        black_box(sum);
    });
    let as_themselves_ms = timed(rounds, || {
        let mut sum = 0i64;
        for s in held.values().chunks_exact(width) {
            if let Some(SampleValue::Int(v)) = volume.form.value(s) {
                sum = sum.wrapping_add(v);
            }
        }
        black_box(sum);
    });
    let gap = through_bits_ms - as_themselves_ms;
    let break_even = match (clean, gap > 0.0) {
        (true, _) => "no copy".to_string(),
        (false, true) => format!("{:.1}", normalize_cost(rounds, volume, words) / gap),
        (false, false) => "never".to_string(),
    };
    let picks: Vec<usize> = spread(samples as u64, LOOKUPS).into_iter().map(|i| i as usize).collect();
    let pick = |voxels: &Voxels<'_>| {
        let mut sum = 0i64;
        for &k in &picks {
            sum = sum.wrapping_add(voxels.value(k).expect("an integer sample inside the volume"));
        }
        black_box(sum);
    };
    let fresh = Voxels::new(volume, source).expect("the voxels held once");
    let first_ms = timed(rounds, || pick(&fresh));
    black_box(fresh.values().len());
    let made_ms = timed(rounds, || pick(&fresh));
    let per_sample = |ms: f64| ms * 1e6 / samples.max(1) as f64;
    let per_pick = |ms: f64| ms * 1e6 / LOOKUPS as f64;
    println!(
        "  values\tclean={clean}\tunclean_samples={unclean}\tclean_ms={clean_ms:.3}\tthrough_bits_ns={:.2}\tas_themselves_ns={:.2}\tbreak_even_passes={break_even}\tpick_through_bits_ns={:.2}\tpick_made_ns={:.2}",
        per_sample(through_bits_ms),
        per_sample(as_themselves_ms),
        per_pick(first_ms),
        per_pick(made_ms)
    );
}

/// The time writing out the values takes.
fn normalize_cost(rounds: usize, volume: &Volume, words: &[u8]) -> f64 {
    timed(rounds, || {
        black_box(trex::volume::normalized(volume, words));
    })
}

/// One reading's bits over every byte by the array coder at orders 0, 1 and
/// 2, each with the time its coding takes.
fn arrays(reading: &[u8]) -> [(f64, f64); 3] {
    [0, 1, 2].map(|order| {
        let clock = Instant::now();
        let bits = trex::seam::adaptive_byte_bits_arrays(reading, order);
        (bits, ms_since(clock))
    })
}

/// The bits of the voxels as written and of the residuals within each
/// slice: by the PPM coder over a sample, and by the array coder over every
/// byte.
fn bits(volume: &Volume, voxels: &[u8]) {
    let voxel = volume.voxel_bytes();
    let slice_bytes = volume.slice_bytes().max(1);
    let sample_slices = (BITS_SAMPLE / slice_bytes).clamp(1, (voxels.len() / slice_bytes).max(1));
    let sample = &voxels[..(sample_slices * slice_bytes).min(voxels.len())];
    let sample_voxels = (sample.len() / voxel.max(1)) as f64;
    let clock = Instant::now();
    let raw_bits = trex::seam::ppm_byte_bits(sample, 8, false);
    let ppm8_ms = ms_since(clock);
    let mut line = format!("  bits_sample_slices={sample_slices}\tbits_sample_bytes={}\tppm8_ms={ppm8_ms:.1}\tbits_a_voxel_raw_ppm8={:.3}", sample.len(), raw_bits / sample_voxels);
    let mut med_ppm8 = None;
    if let Some(values) = values(volume, sample) {
        let clock = Instant::now();
        let (within, across) = residuals(volume, &values);
        let within_bytes = packed(&within);
        let med_ms = ms_since(clock);
        let across_bytes = packed(&across);
        let clock = Instant::now();
        let within_o0 = trex::seam::adaptive_byte_bits(&within_bytes, 0, false);
        let o0_ms = ms_since(clock);
        let within_ppm8 = trex::seam::ppm_byte_bits(&within_bytes, 8, false) / sample_voxels;
        med_ppm8 = Some(within_ppm8);
        line.push_str(&format!(
            "\tmed_ms={med_ms:.1}\to0_ms={o0_ms:.1}\tmed_o0={:.3}\tmed_ppm8={within_ppm8:.3}\tmed_across_o0={:.3}\tmed_across_ppm8={:.3}",
            within_o0 / sample_voxels,
            trex::seam::adaptive_byte_bits(&across_bytes, 0, false) / sample_voxels,
            trex::seam::ppm_byte_bits(&across_bytes, 8, false) / sample_voxels,
        ));
    }
    println!("{line}");
    let all_voxels = (voxels.len() / voxel.max(1)).max(1) as f64;
    let raw = arrays(voxels);
    let mut line = format!("  bits_every_byte={}", voxels.len());
    for (order, (b, ms)) in raw.iter().enumerate() {
        line.push_str(&format!("\traw_o{order}={:.3}\traw_o{order}_ms={ms:.1}", b / all_voxels));
    }
    match values(volume, voxels) {
        Some(all) => {
            let clock = Instant::now();
            let within: Vec<u64> = within_slices(volume, &all).into_iter().map(zigzag).collect();
            drop(all);
            let within_bytes = packed(&within);
            let med_ms = ms_since(clock);
            drop(within);
            let med = arrays(&within_bytes);
            line.push_str(&format!("\tmed_all_ms={med_ms:.1}"));
            for (order, (b, ms)) in med.iter().enumerate() {
                line.push_str(&format!("\tmed_o{order}={:.3}\tmed_o{order}_ms={ms:.1}", b / all_voxels));
            }
            let shorter = |raw: f64, med: f64| if med < raw { "med" } else { "raw" };
            let by_arrays = shorter(raw[2].0, med[2].0);
            let by_ppm8 = med_ppm8.map_or("none", |m| shorter(raw_bits / sample_voxels, m));
            line.push_str(&format!("\tshorter_by_o2={by_arrays}\tshorter_by_ppm8={by_ppm8}\tagree={}", by_arrays == by_ppm8));
        }
        None => line.push_str("\tmed: float samples, not predicted"),
    }
    println!("{line}");
}

fn main() {
    let usage = "usage: what_a_volume_lens_reads <rounds> <file or folder>...";
    let mut args = std::env::args().skip(1);
    let given = args.next().expect(usage);
    let rounds: usize = given.parse().unwrap_or_else(|why| panic!("rounds is a count, not {given:?}: {why}"));
    let paths: Vec<String> = args.collect();
    assert!(!paths.is_empty() && rounds > 0, "{usage}");
    for path in &paths {
        if Path::new(path).is_dir() {
            series(rounds, Path::new(path));
            continue;
        }
        let b = std::fs::read(path).unwrap_or_else(|why| panic!("cannot read {path}: {why}"));
        report(rounds, path, &b);
    }
}

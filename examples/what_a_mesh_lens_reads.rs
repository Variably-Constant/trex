//! What a mesh lens would read of a mesh file, and what each choice costs:
//! the numbers that decide a mesh's tokens, how its vertices are told apart
//! and how its bits are priced, each single reading beside the hybrid that
//! makes a reading on the first question that needs it and answers each
//! question from the reading measured faster.
//!
//! For each file given, an STL, a PLY or a GLB, "read" is the format's own
//! reader over the file's bytes, and the mesh cut, `trex::mesh::cut_as`, is
//! timed over the file with the tokens and units it makes, beside the bits
//! the mesh lens prices, `trex::mesh::bits`. Then for each mesh the file
//! holds:
//!
//! - its vertices and faces as the file indexes them, an STL's corners each
//!   its own vertex;
//! - for an STL, the vertices left when the corners that write the same are
//!   welded, keyed by the corners' writings and, in a binary file, by their
//!   bits, and when the corners of equal value are, with each weld's time
//!   and how many corners write a negative zero; then both welds from one
//!   pass keyed by value, `trex::mesh::weld_both`, with each writing, and
//!   both from the weld by writing, `trex::mesh::weld_by_writing_first`,
//!   keyed by each writing, each checked to be the two welds vertex for
//!   vertex, and whether the two welds are the same;
//! - the tokens a cut would make at two grains, a record (an STL facet's
//!   normal, each corner and the attribute; a PLY record; a glTF accessor's
//!   element) or a value (each coordinate, index and attribute), with the
//!   time to write each grain's spans as `trex::token::Token`s; an ASCII
//!   file's tokens, and a GLB's JSON chunk's, are its text's as the standard
//!   lex reads them; for a binary STL, each grain's tokens also as rules, a
//!   facet's tokens used once a facet through a rule for each power of two
//!   of facets, checked to give every stored token's start, with the time to
//!   make them, to store the tokens from them, to scan every token's start
//!   from the stored tokens and by the rules' walk a run at a time, and to
//!   read the tokens of 2^20 indices picked at random from each;
//! - the bits the seam's PPM coder at order 8 gives, each over a sample of at
//!   most 1 MiB: the file's first bytes, with the time that one coding takes;
//!   the positions of the mesh's first vertices, as stored and with each
//!   binary coordinate XORed with the one the vertex before writes; and the
//!   indices of its first corners, as stored and each written as the zigzag
//!   of its difference from the one before, in LEB128; and the predicted
//!   positions and indices again by the seam's adaptive order-0 coder, with
//!   the time each coder's codings take. A vertex's bits are its position's
//!   and its share of the indices, the corners over the vertices; an STL's
//!   corners apart write no index. Then the same four readings over every
//!   vertex and corner by the array coder,
//!   `trex::seam::adaptive_byte_bits_arrays`, at orders 0, 1 and 2, with the
//!   time each order's codings take, and the reading of the positions and of
//!   the indices each coder prices shorter.
//!
//! Times are medians over the rounds, in milliseconds, but for the codings,
//! each timed once.
//!
//! Usage: `what_a_mesh_lens_reads <rounds> [--cut] <file>...`, `--cut`
//! measuring the mesh cut and the lens's bits alone.

use std::hint::black_box;
use std::time::Instant;

use trex::mesh::{Identity, Mesh, Written, value_key, weld, weld_both, weld_by_writing_first};
use trex::repeats::{Builder, Grammar, Piece, RuleId};
use trex::token::{Token, TokenKind};

/// The most stored bytes each part's PPM bits are measured over.
const BITS_SAMPLE: usize = 1 << 20;

/// How many tokens the lookups at random read.
const LOOKUPS: usize = 1 << 20;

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

/// One mesh of a file: each writing of a vertex's position, and the faces.
struct Shape<'a> {
    label: String,
    positions: Vec<[Written<'a>; 3]>,
    mesh: Mesh,
}

/// The bytes a written number is stored as: a binary value's own width,
/// little-endian, or an ASCII number's text and a space.
fn stored(w: Written<'_>, out: &mut Vec<u8>) {
    match w {
        Written::F32(bits) => out.extend_from_slice(&bits.to_le_bytes()),
        Written::F64(bits) => out.extend_from_slice(&bits.to_le_bytes()),
        Written::Signed(n) => out.extend_from_slice(&n.to_le_bytes()),
        Written::Unsigned(n) => out.extend_from_slice(&n.to_le_bytes()),
        Written::Text(text) => {
            out.extend_from_slice(text);
            out.push(b' ');
        }
    }
}

fn leb128(mut v: u64, out: &mut Vec<u8>) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn zigzag(d: i64) -> u64 {
    ((d << 1) ^ (d >> 63)) as u64
}

fn ppm8(b: &[u8]) -> f64 {
    trex::seam::ppm_byte_bits(b, 8, false)
}

fn order0(b: &[u8]) -> f64 {
    trex::seam::adaptive_byte_bits(b, 0, false)
}

/// A mesh's four readings over every vertex and corner, and where each
/// reading's sample ends: the first whole units past 1 MiB, with how many
/// units the sample holds.
struct Readings {
    plain: Vec<u8>,
    predicted: Vec<u8>,
    /// Whether a position is text or integers, which are not predicted.
    text: bool,
    positions: usize,
    index_plain: Vec<u8>,
    index_deltas: Vec<u8>,
    corners: usize,
    /// The sample's end in `plain` and `predicted`, and its positions.
    position_cut: (usize, usize, usize),
    /// The sample's end in `index_plain` and `index_deltas`, and its corners.
    index_cut: (usize, usize, usize),
}

fn readings(shape: &Shape<'_>) -> Readings {
    let mesh = &shape.mesh;
    let mut plain = Vec::new();
    let mut predicted = Vec::new();
    let mut text = false;
    let mut before = [0u64; 3];
    // The sample holds the positions that start inside its first BITS_SAMPLE
    // bytes, and the indices the same way.
    let mut position_cut = (0, 0, 0);
    for (n, &w) in mesh.first.iter().enumerate() {
        let inside = plain.len() < BITS_SAMPLE;
        let position = shape.positions[w as usize];
        for (axis, &value) in position.iter().enumerate() {
            stored(value, &mut plain);
            match value {
                Written::F32(bits) => {
                    predicted.extend_from_slice(&(bits ^ before[axis] as u32).to_le_bytes());
                    before[axis] = u64::from(bits);
                }
                Written::F64(bits) => {
                    predicted.extend_from_slice(&(bits ^ before[axis]).to_le_bytes());
                    before[axis] = bits;
                }
                Written::Signed(_) | Written::Unsigned(_) | Written::Text(_) => text = true,
            }
        }
        if inside {
            position_cut = (plain.len(), predicted.len(), n + 1);
        }
    }
    let positions = mesh.first.len();
    let mut index_plain = Vec::new();
    let mut index_deltas = Vec::new();
    let mut index_cut = (0, 0, 0);
    let mut corners = 0usize;
    if mesh.identity != Identity::Apart {
        let mut last = 0i64;
        for (n, &c) in mesh.corners.iter().enumerate() {
            let inside = index_plain.len() < BITS_SAMPLE;
            index_plain.extend_from_slice(&c.to_le_bytes());
            leb128(zigzag(i64::from(c) - last), &mut index_deltas);
            last = i64::from(c);
            if inside {
                index_cut = (index_plain.len(), index_deltas.len(), n + 1);
            }
        }
        corners = mesh.corners.len();
    }
    Readings {
        position_cut,
        index_cut,
        plain,
        predicted,
        text,
        positions,
        index_plain,
        index_deltas,
        corners,
    }
}

/// A mesh's bits, each part over its sample.
struct Bits {
    /// The bits of a position, as stored and as predicted, by the PPM coder
    /// at order 8, and as predicted by the adaptive order-0 coder; the
    /// predicted bits are `None` where a position is text or integers, which
    /// are not predicted.
    position_stored: f64,
    position_predicted: Option<f64>,
    position_predicted_o0: Option<f64>,
    /// The bits of an index the same three ways.
    index_stored: f64,
    index_predicted: f64,
    index_predicted_o0: f64,
    /// How many positions and corners the samples hold.
    positions: usize,
    corners: usize,
    /// The time the PPM codings took, and the order-0 codings.
    ppm8_ms: f64,
    o0_ms: f64,
}

fn mesh_bits(r: &Readings) -> Bits {
    let (plain_end, predicted_end, positions) = r.position_cut;
    let (index_end, deltas_end, corners) = r.index_cut;
    let per = |bits: f64, n: usize| bits / n.max(1) as f64;
    let clock = Instant::now();
    let position_stored = per(ppm8(&r.plain[..plain_end]), positions);
    let position_predicted = (!r.text).then(|| per(ppm8(&r.predicted[..predicted_end]), positions));
    let index_stored = per(ppm8(&r.index_plain[..index_end]), corners);
    let index_predicted = per(ppm8(&r.index_deltas[..deltas_end]), corners);
    let ppm8_ms = ms_since(clock);
    let clock = Instant::now();
    let position_predicted_o0 = (!r.text).then(|| per(order0(&r.predicted[..predicted_end]), positions));
    let index_predicted_o0 = per(order0(&r.index_deltas[..deltas_end]), corners);
    let o0_ms = ms_since(clock);
    Bits { position_stored, position_predicted, position_predicted_o0, index_stored, index_predicted, index_predicted_o0, positions, corners, ppm8_ms, o0_ms }
}

/// The four readings over every vertex and corner by the array coder at
/// orders 0, 1 and 2, a position's and an index's bits each, with the time
/// each order's codings take, and the reading of each part each coder
/// prices shorter, the PPM coder's over its samples beside.
fn every_byte_line(r: &Readings, bits: &Bits) -> String {
    let per = |b: f64, n: usize| b / n.max(1) as f64;
    let mut line = format!("    bits_every_byte\tpositions={}\tcorners={}", r.positions, r.corners);
    let mut by_order = Vec::new();
    for order in 0..=2 {
        let clock = Instant::now();
        let position_stored = per(trex::seam::adaptive_byte_bits_arrays(&r.plain, order), r.positions);
        let position_predicted = (!r.text).then(|| per(trex::seam::adaptive_byte_bits_arrays(&r.predicted, order), r.positions));
        let index_stored = per(trex::seam::adaptive_byte_bits_arrays(&r.index_plain, order), r.corners);
        let index_predicted = per(trex::seam::adaptive_byte_bits_arrays(&r.index_deltas, order), r.corners);
        let ms = ms_since(clock);
        let predicted = position_predicted.map_or_else(|| "text".to_string(), |p| format!("{p:.2}"));
        line.push_str(&format!(
            "\to{order}_ms={ms:.1}\to{order}_position_stored={position_stored:.2}\to{order}_position_predicted={predicted}\to{order}_index_stored={index_stored:.2}\to{order}_index_predicted={index_predicted:.2}"
        ));
        by_order.push((position_stored, position_predicted, index_stored, index_predicted));
    }
    let shorter = |stored: f64, predicted: Option<f64>| match predicted {
        Some(p) if p < stored => "predicted",
        Some(_) => "stored",
        None => "stored, text",
    };
    let (p_stored, p_predicted, i_stored, i_predicted) = by_order[2];
    let position_o2 = shorter(p_stored, p_predicted);
    let position_ppm8 = shorter(bits.position_stored, bits.position_predicted);
    line.push_str(&format!("\tpositions_shorter_by_o2={position_o2}\tpositions_shorter_by_ppm8={position_ppm8}"));
    if r.corners > 0 {
        let index_o2 = shorter(i_stored, Some(i_predicted));
        let index_ppm8 = shorter(bits.index_stored, Some(bits.index_predicted));
        line.push_str(&format!("\tindices_shorter_by_o2={index_o2}\tindices_shorter_by_ppm8={index_ppm8}"));
    }
    line
}

fn tokens_of(spans: &[(usize, usize)]) -> Vec<Token> {
    spans.iter().map(|&(start, end)| Token::new(TokenKind::Other, start, end)).collect()
}

/// The time to write `spans` as tokens, and how many there are.
fn token_row(rounds: usize, spans: &[(usize, usize)]) -> String {
    let ms = timed(rounds, || {
        black_box(tokens_of(spans));
    });
    format!("{}\t{ms:.3}", spans.len())
}

fn lex_row(rounds: usize, text: &[u8]) -> String {
    let count = trex::lexer::lex(text).len();
    let ms = timed(rounds, || {
        black_box(trex::lexer::lex(text));
    });
    format!("{count}\t{ms:.3}")
}

fn print_shape(shape: &Shape<'_>) {
    let mesh = &shape.mesh;
    let r = readings(shape);
    let bits = mesh_bits(&r);
    let vertices = mesh.vertices.max(1) as f64;
    let share = if mesh.identity == Identity::Apart { 0.0 } else { mesh.corners.len() as f64 / vertices };
    let predicted = match (bits.position_predicted, bits.position_predicted_o0) {
        (Some(position), Some(position_o0)) => format!(
            "{position:.2}\tbits_a_vertex_predicted={:.2}\tbits_a_position_predicted_o0={position_o0:.2}\tbits_a_vertex_predicted_o0={:.2}",
            position + bits.index_predicted * share,
            position_o0 + bits.index_predicted_o0 * share
        ),
        (Some(_) | None, Some(_) | None) => "text\tbits_a_vertex_predicted=text".to_string(),
    };
    println!(
        "  {}\tidentity={}\tvertices={}\tfaces={}\tbits_sample_positions={}\tbits_sample_corners={}\tppm8_ms={:.1}\to0_ms={:.1}\tbits_a_position_stored={:.2}\tbits_an_index_stored={:.2}\tbits_an_index_predicted={:.2}\tbits_an_index_predicted_o0={:.2}\tbits_a_vertex_stored={:.2}\tbits_a_position_predicted={predicted}",
        shape.label,
        mesh.identity.label(),
        mesh.vertices,
        mesh.faces(),
        bits.positions,
        bits.corners,
        bits.ppm8_ms,
        bits.o0_ms,
        bits.position_stored,
        bits.index_stored,
        bits.index_predicted,
        bits.index_predicted_o0,
        bits.position_stored + bits.index_stored * share
    );
    println!("{}", every_byte_line(&r, &bits));
}

/// A rule of `count` uses of `rule`, each `stride` bytes past the one
/// before, held in about two rules a power of two: each power's rule is two
/// uses of the power's below, and the count is the powers its bits name.
fn repeated(builder: &mut Builder<Token>, rule: RuleId, count: u64, stride: u64) -> RuleId {
    let mut powers = vec![rule];
    while (1u64 << powers.len()) <= count {
        let k = powers.len() - 1;
        let half = powers[k];
        powers.push(builder.rule(vec![Piece::Use(half, 0), Piece::Use(half, stride << k)]).expect("a power of two of facets counts"));
    }
    let mut pieces = Vec::new();
    let mut offset = 0u64;
    for k in (0..powers.len()).rev() {
        if (count >> k) & 1 == 1 {
            pieces.push(Piece::Use(powers[k], offset));
            offset += stride << k;
        }
    }
    builder.rule(pieces).expect("the facets count")
}

/// A binary STL's tokens as rules: the header and the facet count, then
/// `facet`, one facet's tokens at their offsets within it, once a facet,
/// each facet 50 bytes past the one before.
fn stl_rules(facets: usize, facet: Vec<Token>) -> Grammar<Token> {
    let mut builder = Builder::new();
    let one = builder.rule(vec![Piece::Run(facet)]).expect("a facet's tokens count");
    let all = repeated(&mut builder, one, facets as u64, 50);
    let head = vec![Token::new(TokenKind::Other, 0, 80), Token::new(TokenKind::Other, 80, 84)];
    let whole = builder.rule(vec![Piece::Run(head), Piece::Use(all, 84)]).expect("the file's tokens count");
    builder.finish(whole).expect("the file's offsets fit")
}

/// One grain's tokens stored and as rules: the time to make the rules, to
/// store the tokens from them, to scan every token's start each way, and to
/// read the tokens of indices picked at random each way.
fn grain_line(rounds: usize, name: &str, spans: &[(usize, usize)], facets: usize, facet: &[Token]) -> String {
    let stored = tokens_of(spans);
    let rules_ms = timed(rounds, || {
        black_box(stl_rules(facets, facet.to_vec()));
    });
    let rules = stl_rules(facets, facet.to_vec());
    let same = stored.iter().map(|t| t.start() as u64).eq(rules.walk().map(|placed| placed.base + placed.record.start() as u64));
    assert!(same, "the {name} rules' walk gives every stored token's start in order");
    let from_rules_ms = timed(rounds, || {
        let mut out = Vec::with_capacity(stored.len());
        for run in rules.walk_runs() {
            let base = usize::try_from(run.base).expect("an offset in memory");
            out.extend(run.records.iter().map(|&t| {
                let mut t = t;
                t.shift(base);
                t
            }));
        }
        black_box(out);
    });
    let scan_stored_ms = timed(rounds, || {
        let mut sum = 0u64;
        for t in &stored {
            sum = sum.wrapping_add(t.start() as u64);
        }
        black_box(sum);
    });
    let scan_runs_ms = timed(rounds, || {
        let mut sum = 0u64;
        for run in rules.walk_runs() {
            for t in run.records {
                sum = sum.wrapping_add(run.base + t.start() as u64);
            }
        }
        black_box(sum);
    });
    let picks = spread(stored.len() as u64, LOOKUPS);
    let get_stored_ms = timed(rounds, || {
        let mut sum = 0u64;
        for &i in &picks {
            sum = sum.wrapping_add(stored[i as usize].start() as u64);
        }
        black_box(sum);
    });
    let get_rules_ms = timed(rounds, || {
        let mut sum = 0u64;
        for &i in &picks {
            let placed = rules.get(i).expect("an index inside the tokens");
            sum = sum.wrapping_add(placed.base + placed.record.start() as u64);
        }
        black_box(sum);
    });
    let per_token = |ms: f64| ms * 1e6 / stored.len().max(1) as f64;
    let per_pick = |ms: f64| ms * 1e6 / LOOKUPS as f64;
    format!(
        "  grains_{name}\ttokens={}\tstored_bytes={}\trules={}\trule_terminals={}\trules_ms={rules_ms:.3}\tstore_from_rules_ms={from_rules_ms:.3}\tscan_stored_ns={:.2}\tscan_runs_ns={:.2}\tget_stored_ns={:.2}\tget_rules_ns={:.2}",
        stored.len(),
        16 * stored.len(),
        rules.rule_count(),
        rules.terminal_count(),
        per_token(scan_stored_ms),
        per_token(scan_runs_ms),
        per_pick(get_stored_ms),
        per_pick(get_rules_ms)
    )
}

fn stl(rounds: usize, b: &[u8]) {
    let stl = match trex::stl::read(b) {
        Ok(stl) => stl,
        Err(why) => {
            println!("  does not read: {why}");
            return;
        }
    };
    let read_ms = timed(rounds, || {
        black_box(trex::stl::read(b).expect("it read once"));
    });
    let facets = stl.facets;
    println!("  read_ms={read_ms:.3}\tencoding={:?}\tsolids={}\tfacets={facets}", stl.encoding, stl.solids.len());
    let mut positions = Vec::with_capacity(3 * facets);
    for k in 0..facets {
        for c in 0..3 {
            positions.push(stl.corner(b, k, c));
        }
    }
    let negative_zero = positions.iter().filter(|p| p.contains(&Written::F32(0x8000_0000))).count();
    let corners = 3 * facets;
    let apart = weld::<u8>(corners, 3, Identity::Apart, |_| None);
    print_shape(&Shape { label: "soup".to_string(), positions: positions.clone(), mesh: apart });
    let writing_ms = timed(rounds, || {
        black_box(weld(corners, 3, Identity::SameWriting, |c| Some(positions[c])));
    });
    let by_writing = weld(corners, 3, Identity::SameWriting, |c| Some(positions[c]));
    let values: Vec<[f64; 3]> = positions.iter().map(|p| p.map(|w| w.value().expect("a number the read checked"))).collect();
    let value_ms = timed(rounds, || {
        black_box(weld(corners, 3, Identity::SameValue, |c| value_key(values[c])));
    });
    let by_value = weld(corners, 3, Identity::SameValue, |c| value_key(values[c]));
    println!(
        "  weld\tcorners={corners}\tnegative_zero_corners={negative_zero}\tby_writing={}\tby_writing_ms={writing_ms:.3}\tby_value={}\tby_value_ms={value_ms:.3}",
        by_writing.vertices, by_value.vertices
    );
    let both_ms = timed(rounds, || {
        black_box(weld_both(corners, 3, |c| value_key(values[c]), |c| positions[c]));
    });
    let (both_value, both_writing) = weld_both(corners, 3, |c| value_key(values[c]), |c| positions[c]);
    assert!(both_value == by_value && both_writing == by_writing, "one pass gives each identity's own weld");
    let writing_first_ms = timed(rounds, || {
        black_box(weld_by_writing_first(corners, 3, |c| positions[c], |c| value_key(values[c])));
    });
    let (first_value, first_writing) = weld_by_writing_first(corners, 3, |c| positions[c], |c| value_key(values[c]));
    assert!(first_value == by_value && first_writing == by_writing, "the weld by value made from the weld by writing is its own");
    let mut line = format!(
        "  weld_hybrid\tboth_ms={both_ms:.3}\twriting_first_ms={writing_first_ms:.3}\tvalue_then_writing_ms={:.3}\twelds_agree={}",
        value_ms + writing_ms,
        by_value.corners == by_writing.corners && by_value.first == by_writing.first
    );
    if stl.encoding == trex::stl::Encoding::Binary {
        let bits: Vec<[u32; 3]> = positions
            .iter()
            .map(|p| {
                p.map(|w| match w {
                    Written::F32(bits) => bits,
                    other => panic!("a binary STL writes a corner as {other:?}"),
                })
            })
            .collect();
        let bits_ms = timed(rounds, || {
            black_box(weld(corners, 3, Identity::SameWriting, |c| Some(bits[c])));
        });
        assert!(weld(corners, 3, Identity::SameWriting, |c| Some(bits[c])) == by_writing, "the bits weld as the writings do");
        let both_bits_ms = timed(rounds, || {
            black_box(weld_both(corners, 3, |c| value_key(values[c]), |c| bits[c]));
        });
        let (bits_value, bits_writing) = weld_both(corners, 3, |c| value_key(values[c]), |c| bits[c]);
        assert!(bits_value == by_value && bits_writing == by_writing, "one pass keyed by bits gives each identity's own weld");
        let bits_first_ms = timed(rounds, || {
            black_box(weld_by_writing_first(corners, 3, |c| bits[c], |c| value_key(values[c])));
        });
        let (first_value, first_writing) = weld_by_writing_first(corners, 3, |c| bits[c], |c| value_key(values[c]));
        assert!(first_value == by_value && first_writing == by_writing, "the weld by value made from the weld by bits is its own");
        line.push_str(&format!(
            "\tby_bits_ms={bits_ms:.3}\tboth_bits_ms={both_bits_ms:.3}\tbits_first_ms={bits_first_ms:.3}\tvalue_then_bits_ms={:.3}",
            value_ms + bits_ms
        ));
    }
    println!("{line}");
    print_shape(&Shape { label: "welded".to_string(), positions, mesh: by_value });
    match stl.encoding {
        trex::stl::Encoding::Binary => {
            let mut record = vec![(0, 80), (80, 84)];
            let mut value = vec![(0, 80), (80, 84)];
            for k in 0..facets {
                let (start, _) = stl.record(k);
                record.push((start, start + 12));
                for c in 0..3 {
                    record.push((start + 12 + 12 * c, start + 24 + 12 * c));
                }
                record.push((start + 48, start + 50));
                for n in 0..trex::stl::NUMBERS {
                    value.push(stl.number_span(k, n));
                }
                value.push((start + 48, start + 50));
            }
            println!("  tokens_record\t{}", token_row(rounds, &record));
            println!("  tokens_value\t{}", token_row(rounds, &value));
            let at = |start: usize, end: usize| Token::new(TokenKind::Other, start, end);
            let record_facet: Vec<Token> = [(0, 12), (12, 24), (24, 36), (36, 48), (48, 50)].iter().map(|&(s, e)| at(s, e)).collect();
            let value_facet: Vec<Token> = (0..12).map(|n| at(4 * n, 4 * n + 4)).chain(std::iter::once(at(48, 50))).collect();
            println!("{}", grain_line(rounds, "record", &record, facets, &record_facet));
            println!("{}", grain_line(rounds, "value", &value, facets, &value_facet));
        }
        trex::stl::Encoding::Ascii => println!("  tokens_text\t{}", lex_row(rounds, b)),
    }
}

fn ply(rounds: usize, b: &[u8]) {
    let ply = match trex::ply::read(b) {
        Ok(ply) => ply,
        Err(why) => {
            println!("  does not read: {why}");
            return;
        }
    };
    let read_ms = timed(rounds, || {
        black_box(trex::ply::read(b).expect("it read once"));
    });
    let names: Vec<String> = ply.elements.iter().map(|e| format!("{}:{}", e.name, e.count)).collect();
    println!("  read_ms={read_ms:.3}\tformat={:?}\telements={}", ply.format, names.join(","));
    let Some(ev) = ply.element("vertex") else {
        println!("  no vertex element");
        return;
    };
    let element = &ply.elements[ev];
    let (Some(px), Some(py), Some(pz)) = (element.property("x"), element.property("y"), element.property("z")) else {
        println!("  no x, y and z");
        return;
    };
    let positions: Vec<[Written<'_>; 3]> = (0..element.count).map(|k| [ply.value(b, ev, k, px), ply.value(b, ev, k, py), ply.value(b, ev, k, pz)]).collect();
    let vertices = element.count;
    let mut corners = Vec::new();
    let mut offsets = vec![0u32];
    if let Some(ef) = ply.element("face") {
        let face = &ply.elements[ef];
        if let Some(p) = face.property("vertex_indices").or_else(|| face.property("vertex_index")) {
            for k in 0..face.count {
                for w in ply.list(b, ef, k, p) {
                    let index = match w {
                        Written::Unsigned(n) => n,
                        Written::Signed(n) if n >= 0 => n as u64,
                        Written::Text(text) => std::str::from_utf8(text).expect("ASCII text").parse::<u64>().expect("a whole index"),
                        other => panic!("face {k} names vertex {other:?}"),
                    };
                    assert!((index as usize) < vertices, "face {k} names vertex {index} of {vertices}");
                    corners.push(index as u32);
                }
                offsets.push(corners.len() as u32);
            }
        }
    }
    let faces = offsets.len() - 1;
    let arity = if faces > 0 && offsets.windows(2).all(|w| w[1] - w[0] == offsets[1]) { offsets[1] } else { 0 };
    let first = (0..vertices as u32).collect();
    let mesh = Mesh { identity: Identity::Indexed, vertices, corners, offsets: (arity == 0 && faces > 0).then_some(offsets), arity, first };
    print_shape(&Shape { label: "mesh".to_string(), positions, mesh });
    match ply.format {
        trex::ply::Format::Ascii => println!("  tokens_text\t{}", lex_row(rounds, b)),
        trex::ply::Format::BinaryLittle | trex::ply::Format::BinaryBig => {
            let mut record = vec![(0, ply.body)];
            let mut value = vec![(0, ply.body)];
            for (e, element) in ply.elements.iter().enumerate() {
                for k in 0..element.count {
                    let (start, end) = ply.record(e, k);
                    record.push((start, end));
                    let mut at = start;
                    for (p, property) in element.properties.iter().enumerate() {
                        match property.kind {
                            trex::ply::Kind::Scalar(s) => {
                                value.push((at, at + s.bytes()));
                                at += s.bytes();
                            }
                            trex::ply::Kind::List { count, item } => {
                                value.push((at, at + count.bytes()));
                                at += count.bytes();
                                for _item in ply.list(b, e, k, p) {
                                    value.push((at, at + item.bytes()));
                                    at += item.bytes();
                                }
                            }
                        }
                    }
                }
            }
            println!("  tokens_record\t{}", token_row(rounds, &record));
            println!("  tokens_value\t{}", token_row(rounds, &value));
        }
    }
}

fn glb(rounds: usize, b: &[u8]) {
    let read = trex::gltf::glb(b).and_then(|parts| trex::gltf::document(&b[parts.json.0..parts.json.1]).map(|doc| (parts, doc)));
    let (parts, doc) = match read {
        Ok(read) => read,
        Err(why) => {
            println!("  does not read: {why}");
            return;
        }
    };
    let read_ms = timed(rounds, || {
        let parts = trex::gltf::glb(b).expect("it read once");
        black_box(trex::gltf::document(&b[parts.json.0..parts.json.1]).expect("it read once"));
    });
    let Some((bin_start, bin_end)) = parts.bin else {
        println!("  read_ms={read_ms:.3}\tno binary chunk");
        return;
    };
    let bin = &b[bin_start..bin_end];
    println!(
        "  read_ms={read_ms:.3}\tnodes={}\tmeshes={}\taccessors={}\tviews={}\timages={}\textensions={:?}",
        doc.nodes.len(),
        doc.meshes.len(),
        doc.accessors.len(),
        doc.views.len(),
        doc.images.len(),
        doc.extensions_used
    );
    println!("  tokens_json_text\t{}", lex_row(rounds, &b[parts.json.0..parts.json.1]));
    let mut record = Vec::new();
    let mut value = Vec::new();
    let mut used = Vec::new();
    for (m, primitives) in doc.meshes.iter().enumerate() {
        for (p, primitive) in primitives.iter().enumerate() {
            let mesh = match doc.primitive_mesh(bin, m, p) {
                Ok(mesh) => mesh,
                Err(why) => {
                    println!("  mesh{m}/prim{p}\tdoes not read: {why}");
                    continue;
                }
            };
            let position = primitive.attributes.iter().find(|(name, _)| name == "POSITION").map(|&(_, a)| a).expect("a primitive that read has a POSITION");
            let positions: Vec<[Written<'_>; 3]> = (0..doc.accessors[position].count)
                .map(|i| [0, 1, 2].map(|j| doc.component(bin, position, i, j).expect("an element the mesh read")))
                .collect();
            print_shape(&Shape { label: format!("mesh{m}/prim{p}"), positions, mesh });
            used.extend(primitive.attributes.iter().map(|&(_, a)| a));
            used.extend(primitive.indices);
        }
    }
    used.sort_unstable();
    used.dedup();
    for a in used {
        let accessor = &doc.accessors[a];
        let size = accessor.component.bytes();
        for i in 0..accessor.count {
            let at = match doc.element_at(a, i) {
                Ok(at) => bin_start + at,
                Err(why) => {
                    println!("  accessor {a}\tits elements are not in the binary chunk: {why}");
                    break;
                }
            };
            record.push((at, at + accessor.width * size));
            for j in 0..accessor.width {
                value.push((at + j * size, at + (j + 1) * size));
            }
        }
    }
    record.sort_unstable();
    value.sort_unstable();
    println!("  tokens_record\t{}", token_row(rounds, &record));
    println!("  tokens_value\t{}", token_row(rounds, &value));
}

fn main() {
    let usage = "usage: what_a_mesh_lens_reads <rounds> [--cut] <file>...";
    let mut args = std::env::args().skip(1).peekable();
    let given = args.next().expect(usage);
    let rounds: usize = given.parse().unwrap_or_else(|why| panic!("rounds is a count, not {given:?}: {why}"));
    let cut_only = args.next_if(|a| a == "--cut").is_some();
    let files: Vec<String> = args.collect();
    assert!(!files.is_empty() && rounds > 0, "{usage}");
    if cut_only {
        println!("file\tbytes");
        for file in &files {
            let b = std::fs::read(file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
            println!("{file}\t{}", b.len());
            cut(rounds, file, &b);
        }
        return;
    }
    println!("file\tbytes\tbits_sample_bytes\tppm8_ms\tfile_bits_a_byte");
    for file in &files {
        let b = std::fs::read(file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
        let sample = &b[..b.len().min(BITS_SAMPLE)];
        let clock = Instant::now();
        let file_bits = ppm8(sample);
        let ppm8_ms = ms_since(clock);
        println!("{file}\t{}\t{}\t{ppm8_ms:.1}\t{:.3}", b.len(), sample.len(), file_bits / sample.len().max(1) as f64);
        if trex::gltf::is_glb(&b) {
            cut(rounds, file, &b);
            glb(rounds, &b);
        } else if trex::ply::opens_as_ply(&b) {
            cut(rounds, file, &b);
            ply(rounds, &b);
        } else if trex::stl::is_binary(&b) || trex::stl::opens_as_ascii(&b) {
            cut(rounds, file, &b);
            stl(rounds, &b);
        } else {
            println!("  no STL, PLY or GLB");
        }
    }
}

/// The mesh cut over `b`, the file `file`, as the mesh lens makes it: its
/// tokens and units, the median time of a cut and that time a byte; then
/// the lens's bits, `trex::mesh::bits`, a byte, with the time they take.
fn cut(rounds: usize, file: &str, b: &[u8]) {
    let shapes = trex::ShapeSet::new();
    if let Err(why) = trex::mesh::cut_as(b, &[], &shapes) {
        println!("  cut\trefused\t{file}: {why}");
        return;
    }
    let mut counts = (0usize, 0usize);
    let cut_ms = timed(rounds, || {
        let cutting = trex::mesh::cut_as(b, &[], &shapes).unwrap_or_else(|why| panic!("{file}: the mesh cut refuses it: {why}"));
        counts = (cutting.flat_tokens().len(), cutting.supertokens.len() + cutting.layers.iter().map(|l| l.units.len()).sum::<usize>());
    });
    let clock = Instant::now();
    let bits = match trex::mesh::bits(b) {
        Ok(bits) => bits,
        Err(why) => {
            println!("  bits\trefused\t{file}: {why}");
            return;
        }
    };
    let bits_ms = ms_since(clock);
    let per_byte = |v: f64| v / b.len().max(1) as f64;
    println!(
        "  cut\ttokens={}\tunits={}\tcut_ms={cut_ms:.2}\tcut_ns_a_byte={:.2}\tbits_a_byte={:.3}\tbits_ms={bits_ms:.1}",
        counts.0,
        counts.1,
        per_byte(cut_ms * 1e6),
        per_byte(bits)
    );
}

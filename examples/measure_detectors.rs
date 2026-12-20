//! The statistics the measured detectors read, over real data, one row a
//! sample: the corpus under `TREX_CORPUS` or `target/corpus`, and every file
//! under each directory named on the command line; a root named `dir/*`
//! gives the files of `dir` alone, and a root that is a file gives that
//! file. `--tables DIR` also writes the byte models the code detector ships,
//! fitted on every code sample and every section or data sample seen.
//!
//! ```text
//! cargo run --profile release-test --example measure_detectors -- C:\Windows\Media "C:\Windows\System32\*" > rows.tsv
//! ```
//!
//! A WAV gives its data chunk as `pcm`, with the header's encoding, width and
//! channels as the truth; a BMP its rows as `pixels`, with the width and the
//! channels; an executable each code section as `code` with the header's
//! architecture, a UPX section as `compressed`, and every other section as
//! `section`; a gzip, zlib, bzip2, xz, Zstandard or FLAC file its body past
//! the header as `compressed`; a `.log` file as `log` and other text as
//! `text`; a `.rnd` file, or a `.bin` file under a directory named random,
//! as `random`; and any other binary file as `data` under the type detection
//! gives it.
//!
//! Every statistic is the library's own, from `trex::measured`, so the
//! numbers here are the numbers the detectors apply: the histogram's
//! entropy, chi-square, top share and share of foreign control bytes, which
//! text detection bounds; the autocorrelation at lags one to
//! eight and the strongest lag past eight and past 64 in one pass of 64 KB
//! blocks, and the adaptive row period; the lag-one correlation of each byte
//! lane under periods two to eight; the PCM layout whose samples correlate
//! most, the one whose first differences cost the fewest bits, and the truth
//! layout's numbers; each architecture's byte and lane models scored
//! against the model of binary data, each sample left out of the models it
//! is scored under; whether a raw deflate reads the bytes; the template
//! reading of text; and the measured types the detectors give the sample.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use trex::detect::{Category, Field, FieldValue};
use trex::measured::{self, BLOCK, Histogram, LeadClock, ModelCounts};

const PERIODS: [usize; 5] = [2, 3, 4, 6, 8];
const ARCHITECTURES: [&str; 4] = ["x86-64", "x86", "arm64", "powerpc"];

/// One sample a file gives: its class, its truth, the PCM layout the truth
/// names where it names one, the member of the file it is, and its bytes.
struct Sample {
    class: &'static str,
    truth: String,
    pcm_truth: Option<String>,
    member: Option<String>,
    bytes: Vec<u8>,
}

struct Row {
    class: &'static str,
    truth: String,
    source: String,
    hist: Histogram,
    r: [f64; 9],
    long_lag: usize,
    long_r: f64,
    row_lag: usize,
    row_r: f64,
    row_sharp: f64,
    adaptive: Option<measured::RowPeriod>,
    lanes: Vec<String>,
    pcm_best: String,
    pcm_best_r: f64,
    pcm_truth_r: Option<f64>,
    pcm_bits_best: String,
    pcm_bits: f64,
    pcm_bits_truth: Option<f64>,
    pcm_moving: f64,
    pick: Option<measured::PcmReading>,
    truth_reading: Option<measured::PcmReading>,
    pixel: Option<measured::PixelReading>,
    deflate: String,
    log: Option<measured::LogReading>,
    tabled: Option<Result<(usize, usize), String>>,
    detected: String,
    /// For a text, the milliseconds a whole lex of it takes, as a scan lexes
    /// its input, and the milliseconds the measured log reading takes: over
    /// its lines, each lexed on its own, and over the whole lex's tokens.
    lex_ms: Option<f64>,
    log_ms: Option<f64>,
    over_ms: Option<f64>,
    /// For a text, each of [`SCANS`] as [`trex::scan`] runs it.
    scans: Vec<ScanCost>,
}

/// The scans timed beside the log reading, by column name: a word and a
/// timestamp.
const SCANS: [(&str, &str); 2] = [("error", "\"ERROR\""), ("stamp", "\\T")];

/// One scan of a text: the rungs of the trace that answered it, in the
/// order they answered, how many matches it found, and its milliseconds.
struct ScanCost {
    route: String,
    hits: usize,
    ms: f64,
}

/// Scan `text` for `pattern` once with the trace keeping its rungs, for the
/// route, and once with the trace off, for the time, so the time does not
/// include the trace's own cost.
fn scan_cost(pattern: &trex::ast::Pattern, text: &[u8]) -> ScanCost {
    trex::trace::clear();
    trex::trace::record();
    let hits = trex::scan(pattern, text).len();
    trex::trace::stop();
    let route = trex::trace::take_recorded().iter().map(|r| r.rung.as_str()).collect::<Vec<_>>().join(" / ");
    let started = std::time::Instant::now();
    std::hint::black_box(trex::scan(pattern, text).len());
    ScanCost { route, hits, ms: started.elapsed().as_secs_f64() * 1e3 }
}

/// Of the lines holding a text's lead, how many there are and how many are
/// a table's rows, as the log detector reads them, where the text has
/// twenty lines and half its unindented lines hold a lead.
fn lead_tabled(text: &[u8], log: &measured::LogReading) -> Option<Result<(usize, usize), String>> {
    let stamps = log.stamped_flush >= measured::LOG_LEAD_FLOOR;
    let led = log.lines >= measured::LOG_MIN_LINES && (stamps || log.numbered_flush >= measured::LOG_LEAD_FLOOR);
    led.then(|| measured::lead_lines_tabled(text, stamps))
}

fn main() {
    let corpus = std::env::var_os("TREX_CORPUS")
        .map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"), PathBuf::from);
    let mut roots = vec![corpus];
    let mut tables: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--tables" {
            tables = args.next().map(PathBuf::from);
            if tables.is_none() {
                eprintln!("--tables takes a directory");
                std::process::exit(2);
            }
        } else {
            roots.push(PathBuf::from(arg));
        }
    }
    let mut rows = Vec::new();
    for root in &roots {
        let mut files = Vec::new();
        if root.file_name().is_some_and(|n| n == "*") {
            list(root.parent().expect("a `*` has a directory before it"), &mut files);
        } else if root.is_file() {
            files.push(root.clone());
        } else {
            walk(root, &mut files);
        }
        files.sort();
        eprintln!("{}: {} files", root.display(), files.len());
        for file in files {
            let bytes = match std::fs::read(&file) {
                Ok(bytes) => bytes,
                Err(e) => {
                    eprintln!("{}: not read: {e}", file.display());
                    continue;
                }
            };
            if bytes.is_empty() {
                continue;
            }
            for sample in samples(&file, &bytes) {
                let source = match &sample.member {
                    Some(m) => format!("{}/{m}", file.display()),
                    None => file.display().to_string(),
                };
                rows.push(measure(&sample, source));
            }
        }
    }
    let (archs, data) = fit(&rows);
    if let Some(dir) = &tables {
        if let Err(e) = std::fs::create_dir_all(dir) {
            eprintln!("{}: not created: {e}", dir.display());
            std::process::exit(1);
        }
        for (name, counts) in archs.iter().map(|(n, c)| (*n, c)).chain(std::iter::once(("data", &data))) {
            let path = dir.join(format!("{name}.tsv"));
            if let Err(e) = std::fs::write(&path, counts.table()) {
                eprintln!("{}: not written: {e}", path.display());
                std::process::exit(1);
            }
            eprintln!("{}: written", path.display());
        }
    }
    let mut header: Vec<String> = ["class", "truth", "source", "n", "entropy", "chi2", "top_share", "control_share"].iter().map(ToString::to_string).collect();
    header.extend((1..=8).map(|lag| format!("r{lag}")));
    header.extend(["long_lag", "long_r", "row_lag", "row_r", "row_sharp", "adaptive_lag", "adaptive_r", "adaptive_sharp", "adaptive_level"].iter().map(ToString::to_string));
    header.extend(PERIODS.iter().map(|p| format!("lanes{p}")));
    header.extend(["pcm_best", "pcm_best_r", "pcm_truth_r", "pcm_bits_best", "pcm_bits", "pcm_bits_truth", "pcm_moving"].iter().map(ToString::to_string));
    header.extend(["pick", "pick_bits", "pick_r", "pick_moving", "pick_turns", "pick_offset", "truth_turns", "truth_offset"].iter().map(ToString::to_string));
    header.extend(["pixel_lag", "pixel_r", "pixel_level", "pixel_channels", "pixel_channel_r", "pixel_diagonal", "pixel_lane_min"].iter().map(ToString::to_string));
    for arch in ARCHITECTURES {
        header.push(format!("lvd_{arch}"));
        header.push(format!("lvd4_{arch}"));
    }
    header.extend(["deflate", "templates", "lines", "repeated_share", "lead_stamp", "lead_number", "flush_lines", "lead_stamp_flush", "lead_number_flush"].iter().map(ToString::to_string));
    for lead in ["stamp", "number"] {
        header.extend(["values", "down", "equal", "index", "worded", "unread"].iter().map(|s| format!("{lead}_{s}")));
    }
    header.extend(["lead_lines", "lead_tabled"].iter().map(ToString::to_string));
    header.extend(["detected", "lex_ms", "log_ms", "over_ms"].iter().map(ToString::to_string));
    for (name, _) in SCANS {
        header.extend(["route", "hits", "ms"].iter().map(|s| format!("{name}_{s}")));
    }
    let mut out = header.join("\t");
    out.push('\n');
    for row in &rows {
        let mut cells: Vec<String> = vec![
            row.class.to_string(),
            row.truth.clone(),
            row.source.clone(),
            row.hist.n.to_string(),
            format!("{:.3}", row.hist.entropy()),
            format!("{:.1}", row.hist.chi_square()),
            format!("{:.4}", row.hist.counts.iter().max().copied().expect("256 counts") as f64 / row.hist.n.max(1) as f64),
            format!("{:.6}", row.hist.control_share()),
        ];
        cells.extend(row.r[1..].iter().map(|r| format!("{r:.3}")));
        cells.push(row.long_lag.to_string());
        cells.push(format!("{:.3}", row.long_r));
        cells.push(row.row_lag.to_string());
        cells.push(format!("{:.3}", row.row_r));
        cells.push(format!("{:.3}", row.row_sharp));
        match row.adaptive {
            Some(found) => cells.extend([found.lag.to_string(), format!("{:.3}", found.r), format!("{:.3}", found.sharpness), found.level.to_string()]),
            None => cells.extend(["0", "0", "0", "-"].iter().map(ToString::to_string)),
        }
        cells.extend(row.lanes.iter().cloned());
        cells.push(row.pcm_best.clone());
        cells.push(format!("{:.3}", row.pcm_best_r));
        cells.push(row.pcm_truth_r.map_or_else(|| "-".to_string(), |r| format!("{r:.3}")));
        cells.push(row.pcm_bits_best.clone());
        cells.push(format!("{:.3}", row.pcm_bits));
        cells.push(row.pcm_bits_truth.map_or_else(|| "-".to_string(), |r| format!("{r:.3}")));
        cells.push(format!("{:.3}", row.pcm_moving));
        match &row.pick {
            Some(p) => cells.extend([p.key(), format!("{:.3}", p.bits), format!("{:.3}", p.smoothness), format!("{:.3}", p.moving), format!("{:.3}", p.turns), format!("{:.3}", p.offset)]),
            None => cells.extend(["-", "-", "-", "-", "-", "-"].iter().map(ToString::to_string)),
        }
        match &row.truth_reading {
            Some(t) => cells.extend([format!("{:.3}", t.turns), format!("{:.3}", t.offset)]),
            None => cells.extend(["-", "-"].iter().map(ToString::to_string)),
        }
        match &row.pixel {
            Some(p) => cells.extend([
                p.row.lag.to_string(),
                format!("{:.3}", p.row.r),
                p.row.level.to_string(),
                p.channels.to_string(),
                format!("{:.3}", p.channel_r),
                format!("{:.3}", p.diagonal),
                format!("{:.3}", p.lane_min),
            ]),
            None => cells.extend(["0", "0", "-", "0", "0", "0", "0"].iter().map(ToString::to_string)),
        }
        // The sample is left out of the model it was fitted into, so a score
        // is never of a sample against itself.
        let mut data_without = data.clone();
        if row.class == "section" || row.class == "data" {
            data_without.remove(&row.hist);
        }
        for arch in ARCHITECTURES {
            match archs.iter().find(|(name, _)| *name == arch) {
                Some((_, counts)) => {
                    let mut code_without = counts.clone();
                    if row.class == "code" && row.truth == arch {
                        code_without.remove(&row.hist);
                    }
                    let (bytes, lanes) = measured::score(&row.hist, &code_without, &data_without);
                    cells.push(format!("{bytes:.3}"));
                    cells.push(format!("{lanes:.3}"));
                }
                None => cells.extend(["-".to_string(), "-".to_string()]),
            }
        }
        cells.push(row.deflate.clone());
        match row.log {
            Some(log) => {
                cells.extend([
                    log.templates.to_string(),
                    log.lines.to_string(),
                    format!("{:.3}", log.repeated),
                    format!("{:.3}", log.stamped),
                    format!("{:.3}", log.numbered),
                    log.flush.to_string(),
                    format!("{:.3}", log.stamped_flush),
                    format!("{:.3}", log.numbered_flush),
                ]);
                cells.extend(clock_cells(&log.stamp_clock));
                cells.extend(clock_cells(&log.number_clock));
            }
            None => cells.extend(std::iter::repeat_n("-".to_string(), 20)),
        }
        match &row.tabled {
            Some(Ok((lines, tabled))) => cells.extend([lines.to_string(), tabled.to_string()]),
            Some(Err(e)) => {
                eprintln!("{}: the lead lines' table reading: {e}", row.source);
                cells.extend(["-".to_string(), "error".to_string()]);
            }
            None => cells.extend(["-".to_string(), "-".to_string()]),
        }
        cells.push(row.detected.clone());
        for ms in [row.lex_ms, row.log_ms, row.over_ms] {
            cells.push(ms.map_or_else(|| "-".to_string(), |ms| format!("{ms:.3}")));
        }
        if row.scans.is_empty() {
            cells.extend(std::iter::repeat_n("-".to_string(), 3 * SCANS.len()));
        }
        for scan in &row.scans {
            cells.extend([scan.route.clone(), scan.hits.to_string(), format!("{:.3}", scan.ms)]);
        }
        out.push_str(&cells.join("\t"));
        out.push('\n');
    }
    print!("{out}");
    eprintln!("{} rows", rows.len());
}

/// Every file under `dir`, each directory that does not list or entry that
/// does not read named on stderr.
fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for path in entries(dir) {
        if path.is_dir() {
            walk(&path, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

/// The files of `dir` itself.
fn list(dir: &Path, out: &mut Vec<PathBuf>) {
    out.extend(entries(dir).into_iter().filter(|p| p.is_file()));
}

/// The entries of `dir`, a directory that does not list or an entry that
/// does not read named on stderr.
fn entries(dir: &Path) -> Vec<PathBuf> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            eprintln!("{}: not listed: {e}", dir.display());
            return Vec::new();
        }
    };
    let mut out = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) => out.push(entry.path()),
            Err(e) => eprintln!("{}: an entry not read: {e}", dir.display()),
        }
    }
    out
}

fn field_text(fields: &[Field], name: &str) -> Option<String> {
    fields.iter().find(|f| f.name == name).map(|f| match &f.value {
        FieldValue::Text(s) => s.clone(),
        FieldValue::Integer(n) => n.to_string(),
        FieldValue::Number(v) => v.to_string(),
        FieldValue::Flag(b) => b.to_string(),
    })
}

fn field_int(fields: &[Field], name: &str) -> Option<u64> {
    fields.iter().find(|f| f.name == name).and_then(|f| match f.value {
        FieldValue::Integer(n) => Some(n),
        _ => None,
    })
}

fn whole(class: &'static str, truth: &str, bytes: &[u8]) -> Vec<Sample> {
    vec![Sample { class, truth: truth.to_string(), pcm_truth: None, member: None, bytes: bytes.to_vec() }]
}

fn body(file: &Path, truth: &str, member: &str, bytes: Option<&[u8]>) -> Vec<Sample> {
    match bytes {
        Some(b) => vec![Sample { class: "compressed", truth: truth.to_string(), pcm_truth: None, member: Some(member.to_string()), bytes: b.to_vec() }],
        None => {
            eprintln!("{}: a {truth} header with no {member} after it", file.display());
            Vec::new()
        }
    }
}

/// The samples one file gives.
fn samples(file: &Path, bytes: &[u8]) -> Vec<Sample> {
    let name = file.file_name().expect("a file read from a directory has a name").to_string_lossy().to_lowercase();
    if name.ends_with(".rnd") || name.ends_with(".bin") && file.parent().is_some_and(|p| p.to_string_lossy().contains("random")) {
        return whole("random", "random", bytes);
    }
    let found = trex::detect::detect(bytes);
    let Some(first) = found.types.first() else { return Vec::new() };
    let fields = &first.fields;
    match first.name {
        "wav" => {
            let Some(trex::lens::Op::Unwrap(unwrap)) = trex::lens::lens("wav").map(|l| l.op) else {
                eprintln!("{}: the wav lens is not an unwrap", file.display());
                return Vec::new();
            };
            let unwrapped = match unwrap(bytes) {
                Ok(unwrapped) => unwrapped,
                Err(why) => {
                    eprintln!("{}: the wav lens cannot read it: {why}", file.display());
                    return Vec::new();
                }
            };
            if unwrapped.bytes.is_empty() {
                return Vec::new();
            }
            let encoding = field_text(&unwrapped.fields, "encoding").expect("the wav lens gives the encoding");
            let bits = field_int(&unwrapped.fields, "bits_per_sample").expect("the wav lens gives the bits per sample");
            let channels = field_int(&unwrapped.fields, "channels").expect("the wav lens gives the channels");
            let pcm_truth = (encoding == "pcm" && matches!(bits, 8 | 16 | 24 | 32))
                .then(|| format!("{}{bits}lex{channels}", if bits > 8 { 's' } else { 'u' }));
            vec![Sample { class: "pcm", truth: format!("{encoding} {bits} {channels}ch"), pcm_truth, member: Some("data".to_string()), bytes: unwrapped.bytes.to_vec() }]
        }
        "bmp" => match trex::bmp::decode(bytes) {
            Ok(image) if !image.pixels.is_empty() => vec![Sample {
                class: "pixels",
                truth: format!("{}x{} {}ch", image.width, image.height, image.channels),
                pcm_truth: None,
                member: Some("pixels".to_string()),
                bytes: image.pixels,
            }],
            Ok(_) => Vec::new(),
            Err(why) => {
                eprintln!("{}: the bmp lens cannot read it: {why}", file.display());
                Vec::new()
            }
        },
        "pe" | "elf" | "macho" => {
            let opened = match trex::archive::open(bytes) {
                Some(Ok(opened)) => opened,
                Some(Err(why)) => {
                    eprintln!("{}: its sections do not read: {why}", file.display());
                    return Vec::new();
                }
                None => {
                    eprintln!("{}: not opened as an executable", file.display());
                    return Vec::new();
                }
            };
            for why in &opened.errors {
                eprintln!("{}: {why}", file.display());
            }
            let fat = bytes.starts_with(&[0xCA, 0xFE, 0xBA, 0xBE]);
            let architecture = field_text(fields, "architecture").expect("an executable's detection names its architecture");
            opened
                .members
                .into_iter()
                .filter(|m| !m.bytes.is_empty())
                .map(|m| {
                    let arch = if fat { m.path.split('/').next().expect("a path has a first part").to_string() } else { architecture.clone() };
                    let (class, truth) = if m.path.ends_with(".text") || m.path.ends_with("__text") {
                        ("code", arch)
                    } else if m.path.starts_with("UPX") {
                        ("compressed", "upx".to_string())
                    } else {
                        ("section", m.path.rsplit('/').next().expect("a path has a last part").to_string())
                    };
                    Sample { class, truth, pcm_truth: None, member: Some(m.path), bytes: m.bytes.to_vec() }
                })
                .collect()
        }
        "gzip" => body(file, "deflate", "body", gzip_body(bytes)),
        "zlib" => body(file, "deflate", "body", bytes.get(2..)),
        "bzip2" => body(file, "bzip2", "body", bytes.get(4..)),
        "xz" => body(file, "xz", "body", bytes.get(12..)),
        "zstd" => body(file, "zstd", "body", bytes.get(4..)),
        "flac" => body(file, "flac", "frames", flac_frames(bytes)),
        _ if first.category == Category::Text => whole(if name.ends_with(".log") { "log" } else { "text" }, first.name, bytes),
        other => whole("data", other, bytes),
    }
}

/// The deflate stream of the gzip file `b`: past its header and its
/// optional fields, before its trailer.
fn gzip_body(b: &[u8]) -> Option<&[u8]> {
    let flags = *b.get(3)?;
    let mut at = 10;
    if flags & 4 != 0 {
        let xlen = usize::from(u16::from_le_bytes([*b.get(at)?, *b.get(at + 1)?]));
        at += 2 + xlen;
    }
    for bit in [8, 16] {
        if flags & bit != 0 {
            at += b.get(at..)?.iter().position(|&c| c == 0)? + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    b.get(at..b.len().checked_sub(8)?)
}

/// The frames of the FLAC file `b`, past its metadata blocks.
fn flac_frames(b: &[u8]) -> Option<&[u8]> {
    let mut at = 4;
    loop {
        let header = b.get(at..at + 4)?;
        let last = header[0] & 0x80 != 0;
        at += 4 + usize::from(header[1]) * 65536 + usize::from(header[2]) * 256 + usize::from(header[3]);
        if last {
            break;
        }
    }
    b.get(at..)
}

/// The cells of one lead's clock: the values read, the shares of the steps
/// between them that go down and stay equal, the share of the rises that
/// step as an index does, the share of the lead lines with a word after the
/// lead, and the lead tokens with no value.
fn clock_cells(clock: &LeadClock) -> [String; 6] {
    let steps = clock.steps().max(1) as f64;
    [
        clock.values.to_string(),
        format!("{:.4}", clock.down as f64 / steps),
        format!("{:.4}", clock.equal as f64 / steps),
        format!("{:.4}", clock.index as f64 / clock.rises().max(1) as f64),
        format!("{:.4}", clock.message()),
        clock.unread.to_string(),
    ]
}

/// The strongest local maximum of `acf` from lag `from` on.
fn peak(acf: &[f64], from: usize) -> (usize, f64) {
    let (mut best_lag, mut best_r) = (0, 0.0);
    for lag in from.max(1)..acf.len() {
        if acf[lag] > best_r && acf[lag] >= acf[lag - 1] && acf.get(lag + 1).is_none_or(|&next| acf[lag] >= next) {
            best_lag = lag;
            best_r = acf[lag];
        }
    }
    (best_lag, best_r)
}

fn measure(sample: &Sample, source: String) -> Row {
    let b = &sample.bytes;
    let hist = Histogram::of(b);
    let acf = measured::autocorrelation(b, BLOCK, BLOCK / 2);
    let mut r = [0.0; 9];
    for (lag, slot) in r.iter_mut().enumerate() {
        *slot = acf.get(lag).copied().unwrap_or(0.0);
    }
    let (long_lag, long_r) = peak(&acf, 9);
    let (row_lag, row_r) = peak(&acf, 64);
    let row_sharp = if row_lag == 0 { 0.0 } else { row_r - acf[row_lag - 1].max(acf.get(row_lag + 1).copied().unwrap_or(0.0)) };
    let lanes = PERIODS
        .iter()
        .map(|&p| (0..p).map(|k| format!("{:.2}", measured::lag1(b.iter().skip(k).step_by(p).map(|&c| f64::from(c))))).collect::<Vec<_>>().join("/"))
        .collect();
    let readings = measured::pcm_readings(b);
    let by_smoothness = readings.iter().max_by(|a, b| a.smoothness.total_cmp(&b.smoothness)).expect("28 layouts");
    let by_bits = readings.iter().min_by(|a, b| a.bits.total_cmp(&b.bits)).expect("28 layouts");
    let truth = readings.iter().find(|reading| sample.pcm_truth.as_deref() == Some(reading.key().as_str()));
    let pick = measured::pcm_pick(&readings).cloned();
    let pixel = measured::pixel_reading(b);
    let adaptive = pixel.as_ref().map(|p| p.row);
    let deflate = match trex::inflate::inflate(b) {
        Ok(inflated) => format!("ok:{}/{}", inflated.consumed, b.len()),
        Err(e) => format!("err@{}", e.at),
    };
    let is_text = sample.class == "text" || sample.class == "log";
    let log = is_text.then(|| measured::log_reading(b));
    let tabled = log.as_ref().and_then(|l| lead_tabled(b, l));
    let ms_of = |started: std::time::Instant| started.elapsed().as_secs_f64() * 1e3;
    let (detected, log_ms, lex_ms, over_ms) = if is_text {
        let started = std::time::Instant::now();
        let found = measured::text(b);
        let log_ms = ms_of(started);
        let started = std::time::Instant::now();
        let toks = trex::lexer::lex(b);
        let lex_ms = ms_of(started);
        let started = std::time::Instant::now();
        let over = measured::text_over(b, &toks);
        let over_ms = ms_of(started);
        if over != found {
            eprintln!("{source}: the log reading over the whole lex gives {over:?} where over its lines it gives {found:?}");
        }
        let name = match found {
            Ok(found) => found.map_or_else(String::new, |t| t.name.to_string()),
            Err(e) => {
                eprintln!("{source}: the log reading: {e}");
                "error".to_string()
            }
        };
        (name, Some(log_ms), Some(lex_ms), Some(over_ms))
    } else {
        (measured::binary(b).iter().map(|t| t.name).collect::<Vec<_>>().join("+"), None, None, None)
    };
    let scans = if is_text {
        SCANS.iter().map(|&(_, src)| scan_cost(&trex::parse(src).expect("the timed patterns parse"), b)).collect()
    } else {
        Vec::new()
    };
    Row {
        class: sample.class,
        truth: sample.truth.clone(),
        source,
        hist,
        r,
        long_lag,
        long_r,
        row_lag,
        row_r,
        row_sharp,
        adaptive,
        lanes,
        pcm_best: by_smoothness.key(),
        pcm_best_r: by_smoothness.smoothness,
        pcm_truth_r: truth.map(|t| t.smoothness),
        pcm_bits_best: by_bits.key(),
        pcm_bits: by_bits.bits,
        pcm_bits_truth: truth.map(|t| t.bits),
        pcm_moving: by_bits.moving,
        pick,
        truth_reading: truth.cloned(),
        pixel,
        deflate,
        log,
        tabled,
        detected,
        lex_ms,
        log_ms,
        over_ms,
        scans,
    }
}

/// The byte and lane counts of each architecture's code samples, and of
/// the section and data samples, which are binary data that is not code.
fn fit(rows: &[Row]) -> (Vec<(&'static str, ModelCounts)>, ModelCounts) {
    let mut archs: BTreeMap<&'static str, ModelCounts> = BTreeMap::new();
    let mut data = ModelCounts::default();
    for row in rows {
        match row.class {
            "code" => {
                if let Some(&arch) = ARCHITECTURES.iter().find(|&&a| a == row.truth) {
                    archs.entry(arch).or_default().add(&row.hist);
                }
            }
            "section" | "data" => data.add(&row.hist),
            _ => {}
        }
    }
    (archs.into_iter().collect(), data)
}

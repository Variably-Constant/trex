//! The readings of bytes as UTF-16, one row a reading, over every file
//! under each path named on the command line. A file that opens with a
//! UTF-16 byte order mark is read on the text detection reads behind the
//! mark, from the mark to `encoding::marked_extent` (`marked`), any other
//! file as it is (`as-is`); with `--encode`, a text that is UTF-8 with no
//! NUL byte is also written as UTF-16 LE and as UTF-16 BE with no mark, and
//! each form is read (`encoded-le`, `encoded-be`). With `--verdict`, each
//! row ends with whether `measured::decoded_reads_as_text` reads each byte
//! order's decode as text (`le_text`, `be_text`). `--fit TABLE ROWS...`
//! fits the fused reading on rows written with `--encode` and writes the
//! table `src/measured/utf16.tsv` holds.
//!
//! ```text
//! cargo run --profile release-test --example measure_utf16 -- --encode DIR... > rows.tsv
//! cargo run --profile release-test --example measure_utf16 -- --fit src/measured/utf16.tsv rows.tsv...
//! ```
//!
//! Every reading is the library's own. Of the bytes: what
//! `encoding::read_as`, the rule detection applies, reads them as; the
//! histogram's entropy, chi-square, top share and share of foreign control
//! bytes; the autocorrelation at lags one to eight; the lag-one correlation
//! of the even bytes and of the odd bytes; and the period and its strength
//! that `spectral::analyze` finds over all of them. Of the text each byte
//! order decodes the bytes to, under `le_` and `be_`: the significant
//! tokens, the share of them that are words, and supertokens per
//! significant token; then the profile every axis folds over the tokens,
//! read as the 20 readings `yaml::readings` gives, each a mean or a share
//! over the tokens, and beside them the profile's other readings: the
//! largest magnitude, depth, disagreement and seam strength, the period and
//! its strength over the tokens, the shares of contested and of steady
//! tokens, and the longest momentum. Only the NUL bytes at even and at odd
//! offsets are counted here.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use trex::encoding::{self, Encoding};
use trex::measured::{self, BLOCK, Histogram};
use trex::profile::{AxisCtx, AxisProfile, Profile, fold_profiles, fold_tokens};
use trex::token::{Token, TokenKind};

/// The readings of a decoded text before the profile's.
const TEXT: [&str; 3] = ["tokens", "words", "supertokens"];

/// The profile's readings past the 20 of `yaml::readings`, in the order
/// `ladder` writes them.
const MORE: [&str; 9] = [
    "magnitude_max",
    "stress_max_depth",
    "spectral_period",
    "spectral_period_strength",
    "observation_disagreement_max",
    "observation_contested",
    "seam_strength_max",
    "flow_momentum_max",
    "flow_steady",
];

/// The tokens each first fold takes, before the folds are folded in pairs.
const RUN: usize = 64;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--fit") {
        let Some((table, rows)) = args[1..].split_first() else {
            eprintln!("measure_utf16: --fit takes the table to write and the rows to fit on");
            std::process::exit(2);
        };
        let rows: Vec<PathBuf> = rows.iter().map(PathBuf::from).collect();
        if let Err(e) = fit(&rows).and_then(|fitted| std::fs::write(table, fitted).map_err(|e| format!("{table}: {e}"))) {
            eprintln!("measure_utf16: {e}");
            std::process::exit(1);
        }
        return;
    }
    let mut encode = false;
    let mut verdict = false;
    let mut roots = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--encode" => encode = true,
            "--verdict" => verdict = true,
            _ => roots.push(PathBuf::from(arg)),
        }
    }
    let mut files = Vec::new();
    for root in &roots {
        if let Err(e) = gather(root, &mut files) {
            eprintln!("measure_utf16: {}: {e}", root.display());
            std::process::exit(1);
        }
    }
    let mut header: Vec<String> =
        ["set", "path", "bytes", "read_as", "nul_even", "nul_odd", "entropy", "chi2", "top_share", "control_share"]
            .iter()
            .map(ToString::to_string)
            .collect();
    header.extend((1..=8).map(|lag| format!("r{lag}")));
    header.extend(["lag1_even", "lag1_odd", "period", "period_strength"].iter().map(ToString::to_string));
    for order in ["le", "be"] {
        header.extend(TEXT.iter().chain(&trex::yaml::READINGS).chain(&MORE).map(|c| format!("{order}_{c}")));
    }
    if verdict {
        header.extend(["le_text", "be_text"].iter().map(ToString::to_string));
    }
    println!("{}", header.join("\t"));
    // The library's verdict on each byte order's decode, as two more columns.
    let verdicts = |le: &[u8], be: &[u8]| if verdict { format!("\t{}\t{}", reads(le), reads(be)) } else { String::new() };
    let mut failed = false;
    for path in files {
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) => {
                eprintln!("measure_utf16: {}: {e}", path.display());
                failed = true;
                continue;
            }
        };
        let (read, mark) = encoding::read_as(&bytes);
        let (set, body) = if mark > 0 && matches!(read, Encoding::Utf16Le | Encoding::Utf16Be) {
            let extent = encoding::marked_extent(&bytes).expect("an input that opens with a mark has an extent");
            ("marked", &bytes[mark..extent])
        } else {
            ("as-is", &bytes[..])
        };
        let le_text = decoded(body, u16::from_le_bytes);
        let be_text = decoded(body, u16::from_be_bytes);
        let le = ladder(le_text.as_bytes());
        let be = ladder(be_text.as_bytes());
        let given = verdicts(le_text.as_bytes(), be_text.as_bytes());
        println!("{set}\t{}\t{}\t{le}\t{be}{given}", path.display(), columns(body));
        drop((le_text, be_text));
        if encode
            && !bytes.is_empty()
            && !bytes.contains(&0)
            && let Cow::Borrowed(text) = String::from_utf8_lossy(&bytes)
        {
            // Each form decodes to the text in its own byte order, and in the
            // other to the text's units with their two bytes swapped, the same
            // units from both forms. One form is held at a time.
            let same = ladder(text.as_bytes());
            let le_form: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let swapped_text = decoded(&le_form, u16::from_be_bytes);
            let swapped = ladder(swapped_text.as_bytes());
            let given = verdicts(text.as_bytes(), swapped_text.as_bytes());
            println!("encoded-le\t{}\t{}\t{same}\t{swapped}{given}", path.display(), columns(&le_form));
            let given = verdicts(swapped_text.as_bytes(), text.as_bytes());
            drop((le_form, swapped_text));
            let be_form: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
            println!("encoded-be\t{}\t{}\t{swapped}\t{same}{given}", path.display(), columns(&be_form));
        }
    }
    if failed {
        std::process::exit(1);
    }
}

/// Every file under `root` in name order, or `root` itself where it is a
/// file.
fn gather(root: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if root.is_file() {
        files.push(root.to_path_buf());
        return Ok(());
    }
    let mut entries = std::fs::read_dir(root)?.map(|entry| entry.map(|e| e.path())).collect::<std::io::Result<Vec<_>>>()?;
    entries.sort();
    for path in entries {
        gather(&path, files)?;
    }
    Ok(())
}

/// The text `bytes` decode to as UTF-16 units read by `unit`, a lone last
/// byte left out and each unpaired surrogate replaced.
fn decoded(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> String {
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| unit(*c)).collect();
    String::from_utf16_lossy(&units)
}

/// The readings of `bytes` themselves, as tab-separated columns from
/// `bytes` to `period_strength`.
fn columns(bytes: &[u8]) -> String {
    let (read, mark) = encoding::read_as(bytes);
    let read_as = match (read, mark) {
        (Encoding::Utf8, 0) => "bytes".to_string(),
        (encoding, 0) => name(encoding).to_string(),
        (encoding, _) => format!("{}+mark", name(encoding)),
    };
    let nul_even = bytes.iter().step_by(2).filter(|&&b| b == 0).count();
    let nul_odd = bytes.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
    let hist = Histogram::of(bytes);
    let top = hist.counts.iter().max().copied().expect("256 counts") as f64 / hist.n.max(1) as f64;
    // An input shorter than 16 bytes has fewer than eight lags, and each lag
    // it has no reading at is written as zero.
    let acf = measured::autocorrelation(bytes, BLOCK, 8);
    let lags: Vec<String> = acf.iter().skip(1).chain(std::iter::repeat(&0.0)).take(8).map(|r| format!("{r:.3}")).collect();
    let lane = |first: usize| measured::lag1(bytes.iter().skip(first).step_by(2).map(|&b| f64::from(b)));
    let frame = trex::spectral::analyze(bytes).signature(0, bytes.len());
    format!(
        "{}\t{read_as}\t{nul_even}\t{nul_odd}\t{:.3}\t{:.1}\t{top:.4}\t{:.6}\t{}\t{:.3}\t{:.3}\t{}\t{:.3}",
        bytes.len(),
        hist.entropy(),
        hist.chi_square(),
        hist.control_share(),
        lags.join("\t"),
        lane(0),
        lane(1),
        frame.period,
        frame.period_strength
    )
}

/// The readings of `text`, one byte order's decode, as tab-separated
/// columns in the order of `TEXT`, `yaml::READINGS` and `MORE`.
fn ladder(text: &[u8]) -> String {
    let tk = trex::lexer::lex(text);
    let bare = AxisCtx::new(text);
    // An axis reads no field but its own, so each axis is folded with its
    // field alone and the field dropped before the next is built: the
    // largest field is held at once, not the sum of them.
    let magnitude = folded(&tk, &bare);
    let shape = folded(&tk, &bare);
    let stress = {
        let field = trex::stress::analyze(&tk, text);
        folded(&tk, &AxisCtx { stress: Some((&field, &tk)), ..bare })
    };
    let spectral = {
        let field = trex::spectral::analyze(text);
        folded(&tk, &AxisCtx { spectral: Some(&field), ..bare })
    };
    let echo = {
        let field = trex::echo::analyze(&tk, text);
        folded(&tk, &AxisCtx { echo: Some(&field), ..bare })
    };
    let observation = {
        let field = trex::observation::analyze(text);
        folded(&tk, &AxisCtx { observation: Some(&field), ..bare })
    };
    let seam = {
        let field = trex::seam::analyze(text);
        folded(&tk, &AxisCtx { seam: Some(&field), ..bare })
    };
    let flow = {
        let field = trex::flow::analyze(&tk, text, trex::flow::Signal::Magnitude);
        folded(&tk, &AxisCtx { flow: Some((&field, &tk)), ..bare })
    };
    let p = Profile { magnitude, stress, shape, spectral, echo, observation, seam, flow };
    let significant = tk.iter().filter(|t| t.is_significant()).count();
    let words = tk.iter().filter(|t| t.kind == TokenKind::Word).count();
    let supertokens = trex::supertoken::supertokens_from(&tk, text).len();
    let share = |n: usize| if significant == 0 { 0.0 } else { n as f64 / significant as f64 };
    let tokens = f64::from(p.echo.count.max(1));
    let more = [
        if p.magnitude.count == 0 { 0.0 } else { f64::from(p.magnitude.max) },
        f64::from(p.stress.max_depth),
        f64::from(p.spectral.period),
        f64::from(p.spectral.period_strength),
        f64::from(p.observation.disagreement_max),
        f64::from(p.observation.contested) / tokens,
        f64::from(p.seam.strength_max),
        f64::from(p.flow.momentum_max),
        f64::from(p.flow.steady) / tokens,
    ];
    let mut cells = vec![significant.to_string(), format!("{:.3}", share(words)), format!("{:.3}", share(supertokens))];
    cells.extend(trex::yaml::readings(&p).iter().map(|r| format!("{r:.3}")));
    cells.extend(more.iter().map(|r| format!("{r:.3}")));
    cells.join("\t")
}

/// The profile an axis folds over `tk`: each run of `RUN` tokens folded,
/// then the runs' profiles folded in pairs until one is left. The monoid
/// gives the same profile under any grouping, up to the rounding of its
/// sums, and a fold one token at a time copies the shape axis's whole
/// silhouette at each token.
fn folded<P: AxisProfile>(tk: &[Token], ctx: &AxisCtx<'_>) -> P {
    let mut level: Vec<P> = tk.chunks(RUN).enumerate().map(|(i, run)| fold_tokens(i * RUN, run, ctx)).collect();
    if level.is_empty() {
        return P::identity();
    }
    while level.len() > 1 {
        level = level.chunks(2).map(fold_profiles).collect();
    }
    level.swap_remove(0)
}

/// The name an encoding goes by in a row.
fn name(encoding: Encoding) -> &'static str {
    match encoding {
        Encoding::Utf8 => "utf-8",
        Encoding::Utf16Le => "utf-16le",
        Encoding::Utf16Be => "utf-16be",
        Encoding::Utf32Le => "utf-32le",
        Encoding::Utf32Be => "utf-32be",
    }
}

/// `1` where the library reads `text`, a decode, as text, `0` where it
/// reads it as data decoded.
fn reads(text: &[u8]) -> u8 {
    u8::from(trex::measured::decoded_reads_as_text(text))
}

/// The readings that enter the fused reading on a log scale, `ln(1 + x)`
/// with its sign: each has a long tail.
const LOGGED: [&str; 2] = ["magnitude_mean", "magnitude_spread"];

/// The fused reading's table, as `src/measured/utf16.tsv` holds it, fitted
/// on the rows of the files `paths` name, as this example writes them with
/// `--encode`: a logistic regression over `measured::TEXT_READINGS`, each
/// of `LOGGED` on a log scale and every reading standardized by its mean
/// and spread over the fit, with each class weighed equally and a ridge of
/// 0.001 a row on every weight but the intercept, fitted by Newton's
/// method. A text written as UTF-16 gives a row of each class: its own byte
/// order's readings as text, the other order's as data. Only the training
/// half is fitted on, the texts whose path has an even CRC-32.
fn fit(paths: &[PathBuf]) -> Result<String, String> {
    let names = trex::measured::TEXT_READINGS;
    let mut x: Vec<[f64; 24]> = Vec::new();
    let mut y: Vec<bool> = Vec::new();
    for path in paths {
        let rows = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut lines = rows.lines();
        let header: Vec<&str> = lines.next().ok_or_else(|| format!("{}: no header", path.display()))?.split('\t').collect();
        let column = |name: &str| {
            header.iter().position(|&h| h == name).ok_or_else(|| format!("{}: no column {name}", path.display()))
        };
        let (set, at) = (column("set")?, column("path")?);
        let mut orders = [[0usize; 24]; 2];
        for (columns, order) in orders.iter_mut().zip(["le", "be"]) {
            for (slot, name) in columns.iter_mut().zip(names) {
                *slot = column(&format!("{order}_{name}"))?;
            }
        }
        for (n, line) in lines.enumerate() {
            let cells: Vec<&str> = line.split('\t').collect();
            if cells.len() != header.len() {
                return Err(format!("{}: line {}: {} cells under a header of {}", path.display(), n + 2, cells.len(), header.len()));
            }
            let own = match cells[set] {
                "encoded-le" => 0,
                "encoded-be" => 1,
                _ => continue,
            };
            if trex::inflate::crc32(cells[at].as_bytes()) & 1 == 1 {
                continue;
            }
            for (order, text) in [(own, true), (1 - own, false)] {
                let mut row = [0.0; 24];
                for (slot, (&c, name)) in row.iter_mut().zip(orders[order].iter().zip(names)) {
                    let value: f64 = cells[c]
                        .parse()
                        .map_err(|e| format!("{}: line {}: {name} {:?}: {e}", path.display(), n + 2, cells[c]))?;
                    *slot = if LOGGED.contains(&name) { value.signum() * value.abs().ln_1p() } else { value };
                }
                x.push(row);
                y.push(text);
            }
        }
    }
    let n = x.len() as f64;
    let texts = y.iter().filter(|&&t| t).count() as f64;
    if texts == 0.0 || texts == n {
        return Err(format!("{n} rows to fit on, {texts} of them text: the fit needs both classes"));
    }
    let mut mean = [0.0; 24];
    let mut spread = [0.0; 24];
    for (j, (m, s)) in mean.iter_mut().zip(spread.iter_mut()).enumerate() {
        *m = x.iter().map(|r| r[j]).sum::<f64>() / n;
        let variance = x.iter().map(|r| (r[j] - *m).powi(2)).sum::<f64>() / n;
        *s = if variance > 0.0 { variance.sqrt() } else { 1.0 };
    }
    let z: Vec<[f64; 25]> = x
        .iter()
        .map(|r| {
            let mut v = [1.0; 25];
            for (slot, ((value, m), s)) in v[1..].iter_mut().zip(r.iter().zip(&mean).zip(&spread)) {
                *slot = (value - m) / s;
            }
            v
        })
        .collect();
    let weight = |text: bool| if text { 0.5 * n / texts } else { 0.5 * n / (n - texts) };
    let ridge = 1e-3 * n;
    let mut beta = [0.0; 25];
    for _ in 0..50 {
        let mut gradient = [0.0; 25];
        let mut hessian = [[0.0; 25]; 25];
        for (v, &text) in z.iter().zip(&y) {
            let t: f64 = beta.iter().zip(v).map(|(b, x)| b * x).sum();
            let p = 1.0 / (1.0 + (-t).exp());
            let w = weight(text);
            let residual = w * (p - f64::from(u8::from(text)));
            let curvature = w * p * (1.0 - p);
            for (a, (g, row)) in gradient.iter_mut().zip(hessian.iter_mut()).enumerate() {
                *g += residual * v[a];
                for (h, vb) in row[..=a].iter_mut().zip(v) {
                    *h += curvature * v[a] * vb;
                }
            }
        }
        for a in 1..25 {
            gradient[a] += ridge * beta[a];
            hessian[a][a] += ridge;
        }
        let step = cholesky_solve(&hessian, &gradient)?;
        for (b, s) in beta.iter_mut().zip(&step) {
            *b -= s;
        }
        if step.iter().all(|s| s.abs() < 1e-9) {
            break;
        }
    }
    let mut table = String::from("reading\tscale\tweight\tmean\tspread\n");
    table.push_str(&format!("intercept\tlinear\t{}\t0\t1\n", beta[0]));
    for (j, name) in names.iter().enumerate() {
        let scale = if LOGGED.contains(name) { "log" } else { "linear" };
        table.push_str(&format!("{name}\t{scale}\t{}\t{}\t{}\n", beta[j + 1], mean[j], spread[j]));
    }
    Ok(table)
}

/// The solution `s` of `a s = b` for a symmetric positive definite `a`, of
/// which the lower triangle is read, by its Cholesky factor.
fn cholesky_solve(a: &[[f64; 25]; 25], b: &[f64; 25]) -> Result<[f64; 25], String> {
    let mut l = [[0.0; 25]; 25];
    for i in 0..25 {
        for j in 0..=i {
            let sum: f64 = (0..j).map(|k| l[i][k] * l[j][k]).sum();
            if i == j {
                let d = a[i][i] - sum;
                if d <= 0.0 {
                    return Err(format!("the fit's curvature is not positive definite at term {i}"));
                }
                l[i][i] = d.sqrt();
            } else {
                l[i][j] = (a[i][j] - sum) / l[j][j];
            }
        }
    }
    let mut forward = [0.0; 25];
    for i in 0..25 {
        forward[i] = (b[i] - (0..i).map(|k| l[i][k] * forward[k]).sum::<f64>()) / l[i][i];
    }
    let mut s = [0.0; 25];
    for i in (0..25).rev() {
        s[i] = (forward[i] - (i + 1..25).map(|k| l[k][i] * s[k]).sum::<f64>()) / l[i][i];
    }
    Ok(s)
}

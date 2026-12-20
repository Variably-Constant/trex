//! The numbers the files' cuts carry: each file, and each member of a
//! container among them, is read through `detect` or through the lens
//! `--lens` names, and the profile of its reading's numbers is printed, with
//! the numbers of each of its channels where it reads pixels, and the numbers
//! with each float at its exact value where it reads floats.
//!
//!     cargo run --example numbers_of_a_reading -- [--lens EXPR] <file>...

use trex::numbers::{ChannelNumbers, FloatForm, NumberKind, NumberProfile, Step};
use trex::profile::{AxisCtx, AxisProfile};
use trex::token::{Token, TokenKind};

/// The numbers of a reading with each float read at its exact value.
#[derive(Clone, Debug, Default, PartialEq)]
struct Dyadic(NumberProfile);

impl AxisProfile for Dyadic {
    fn identity() -> Self {
        Dyadic::default()
    }

    fn combine(&self, other: &Self) -> Self {
        Dyadic(self.0.combine(&other.0))
    }

    fn of_token(idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        let bytes = &ctx.bytes[tok.span()];
        let float = match tok.kind {
            TokenKind::Sample(form) | TokenKind::Value(form) => match form.value(bytes) {
                Some(trex::samples::SampleValue::Float(value)) => Some(value),
                Some(trex::samples::SampleValue::Int(_)) | None => None,
            },
            TokenKind::Cell(trex::rows::Storage::Real) => match trex::rows::cell_at(bytes, 0) {
                Some((trex::rows::Value::Real(value), _)) => Some(value),
                _ => None,
            },
            _ => None,
        };
        Dyadic(match float {
            Some(value) => NumberProfile::of_float(value, FloatForm::Dyadic),
            None => NumberProfile::of_token(idx, tok, ctx),
        })
    }
}

/// The finest digit and the step of `p`, and its leading digits, each line led
/// by `lead`.
fn show_profile(lead: &str, p: &NumberProfile) {
    match p.finest {
        Some(place) => println!("{lead}finest digit 10^{place}, step {}", p.step.as_ref().map_or("none".to_string(), Step::to_text)),
        None => println!("{lead}finest digit none, no number reads"),
    }
    println!("{lead}leading digits 1-9: {}", p.leading.map(|n| n.to_string()).join(" "));
    match (p.low_zero_bits(), p.high_bits()) {
        (Some(low), Some(high)) => println!("{lead}low bits zero in every nonzero integer: {low}, highest bit used {high} (OR of magnitudes 0x{:X})", p.or_bits()),
        _ => println!("{lead}low bits zero in every nonzero integer: none read"),
    }
}

fn show(name: &str, bytes: &trex::spill::Bytes, expr: &trex::lens::Expr, fields: &[trex::detect::Field]) -> Result<(), Box<dyn std::error::Error>> {
    let reading = trex::lens::read_bytes(bytes, expr, &trex::ShapeSet::new(), fields)?;
    let p = trex::numbers::of_reading(&reading)?;
    println!("{name}");
    println!("  read through {}", if reading.path.is_empty() { "nothing".to_string() } else { reading.path.join(" ") });
    println!("  numbers: {} read, {} unread, {} zero", p.read(), p.unread, p.zeros());
    let kinds: Vec<String> = NumberKind::ALL
        .into_iter()
        .filter(|kind| p.of_kind(*kind) > 0)
        .map(|kind| format!("{} {}", kind.name(), p.of_kind(kind)))
        .collect();
    println!("    by kind: {}", kinds.join(", "));
    show_profile("    ", &p);
    // The numbers the reading keeps are the same numbers, and its tiles add up
    // to them.
    let kept = reading.numbers()?;
    let tiles = trex::numbers::tiles_of_reading(&reading)?;
    let added = tiles.as_ref().map(|tiles| tiles.iter().fold(NumberProfile::default(), |all, tile| all.combine(&tile.numbers)));
    println!(
        "    kept {}, {} supertokens {}",
        if kept == p { "equal" } else { "UNEQUAL" },
        tiles.as_ref().map_or("no".to_string(), |tiles| tiles.len().to_string()),
        match added {
            Some(added) if added == p => "add up",
            Some(_) => "do not add up",
            None => "",
        }
    );
    if p.of_kind(NumberKind::Pixel) > 0 {
        let channels: ChannelNumbers = trex::numbers::fold_reading(&reading)?;
        for (k, channel) in channels.channels.iter().enumerate().filter(|(_, channel)| channel.count > 0) {
            println!("    channel {k}: {} read, {} zero", channel.read(), channel.zeros());
            show_profile("      ", channel);
        }
    }
    let Dyadic(dyadic) = trex::numbers::fold_reading(&reading)?;
    if (dyadic.finest, &dyadic.step, dyadic.leading) != (p.finest, &p.step, p.leading) {
        println!("    each float at its exact value:");
        show_profile("      ", &dyadic);
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1).peekable();
    let mut expr = trex::lens::parse("detect")?;
    if args.peek().is_some_and(|arg| arg == "--lens") {
        args.next();
        expr = trex::lens::parse(&args.next().ok_or("--lens needs an expression")?)?;
    }
    let files: Vec<String> = args.collect();
    let walk = trex::files::Walk::new(&files, &trex::files::WalkOptions::default());
    for found in walk {
        let source = found?;
        let bytes = trex::files::read_bytes(&source)?;
        let fields: &[trex::detect::Field] = match &source {
            trex::files::Source::Member { fields, .. } => fields,
            trex::files::Source::File(_) | trex::files::Source::Stdin => &[],
        };
        show(&source.name(), &bytes, &expr, fields)?;
    }
    Ok(())
}

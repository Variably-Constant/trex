//! TREX (Token Regular EXpression).
//!
//! TREX is a regex-shaped pattern language whose alphabet is
//! typed tokens rather than raw bytes. A structure-aware lexer
//! turns input into a stream of typed atoms (numbers, words,
//! quoted strings, IPs, balanced bracket groups, punctuation),
//! and patterns are matched over that stream by a single-pass
//! engine, with a set-reachability engine (the operational form of
//! the Antimirov partial derivative) for the constructs it routes
//! away; both carry a register environment.
//!
//! The result is a one-line, regex-terse surface that expresses
//! three things regular expressions cannot:
//!
//! - balanced, nestable bracket groups (the lexer pairs them, so
//!   `\B(...)` is a single primitive rather than an impossible
//!   recursion),
//! - long-distance binding (`:name` writes a register, `=name`
//!   requires an equal token later), evaluated by a register-set
//!   automaton with no catastrophic backtracking, unlike a
//!   backtracking backreference,
//! - content-addressed lookahead (`~"lit"`), answered by a
//!   presence prefilter rather than a positional scan.
//!
//! ## Dual-grain scanning
//!
//! Tokens are spans of bytes, so a scan has two stages over the
//! same input: the byte grain lexes the bytes into tokens and the
//! token grain matches the pattern over them. [`scan_dual_grain`]
//! runs the two on two threads as a producer and a consumer and
//! returns the matches [`scan`] returns. See
//! `wiki/content/docs/explanation/architecture/_index.md` for the architecture.

// Crate-wide: no unsafe. A module or an item that needs it opts in with
// `allow(unsafe_code)` and states there the contract that makes it sound:
// the SIMD bodies, each called only behind the feature probe that discharges
// its `#[target_feature]` precondition; the calls into the operating system
// and the device; the parallel lexer's writes to disjoint parts; a vector's
// length set once its runs have filled it; the decoders' writer, which appends
// within capacity reserved ahead, reads back what it wrote and sets a vector's
// length to it; a vector made of zeroed memory the allocator gave, so that a
// refusal of it is said in words; the mapped files read in place; and the
// pointer a set-once cell keeps its value behind.
// `deny` (not `forbid`) is what lets those opt in.
#![deny(unsafe_code)]

pub(crate) mod ac3;
pub mod action;
pub mod aggregate;
pub(crate) mod ahead;
pub mod archive;
pub mod bits;
pub mod bmp;
pub mod sections;
pub mod ast;
pub mod byte_dfa;
pub mod byte_lex;
pub mod byte_nfa;
pub mod byte_search;
pub mod byte_simd;
pub mod bytepat;
pub mod bpe;
pub mod builder;
pub mod candump;
pub mod canon;
pub mod captures;
pub(crate) mod casefold;
pub mod cfb;
mod checksum;
pub mod context;
pub mod cores;
pub mod cursor;
pub mod curvature;
pub mod decoded;
pub mod custom;
pub mod declarations;
pub mod dependence;
pub mod detect;
pub mod dicom;
pub mod dual_grain;
pub mod e8;
pub mod echo;
pub mod edit;
pub mod encoding;
pub mod ends_simd;
pub(crate) mod adler_simd;
pub(crate) mod base64_simd;
pub(crate) mod crc_simd;
pub(crate) mod cut_simd;
pub(crate) mod fft_simd;
pub(crate) mod period_simd;
pub(crate) mod png_simd;
pub(crate) mod span_simd;
pub(crate) mod utf16_simd;
pub(crate) mod utf8_simd;
pub mod entanglement;
pub mod environment;
pub mod event_time;
pub mod exact;
pub mod files;
pub(crate) mod filled;
pub mod flow;
pub mod follow;
pub mod fp128;
mod fxhash;
pub mod gauge;
pub mod engine;
pub mod gpu;
pub mod geodesic;
pub mod grammar;
pub mod gravity;
pub mod holography;
pub mod host;
pub mod isa;
pub mod kind_route;
pub mod lattice;
pub mod lens;
pub mod lexer;
pub mod library;
pub mod magnitude;
pub mod nesting;
pub mod measured;
pub mod mesh;
pub mod nfa;
pub mod nifti;
pub mod observation;
pub mod orbit;
pub mod pairing;
pub mod paint;
pub(crate) mod palette;
pub mod planar;
pub mod ply;
pub mod raster;
pub mod parallel_lex;
pub mod parser;
pub mod pattern_reading;
pub(crate) mod pool;
pub mod pattern_set;
pub mod pixels;
pub mod png;
pub mod gif;
pub mod gltf;
pub mod jpeg;
pub mod tiff;
pub mod lzw;
pub mod ccitt;
pub mod lzma;
pub mod lzip;
pub mod xz;
pub mod sevenzip;
pub mod bzip2;
pub mod zstd;
pub mod brotli;
pub mod compress_z;
pub mod aiff;
pub mod flac;
pub mod mp3;
pub mod ebml;
pub mod avi;
pub mod flv;
pub mod mpegts;
pub mod elementary;
pub mod mp4;
pub mod ogg;
pub mod csv;
pub mod json;
pub(crate) mod names;
pub mod numbers;
#[cfg(test)]
pub(crate) mod oracle;
pub mod paths;
pub mod posix;
pub mod prefilter;
#[cfg(feature = "compress")]
pub mod prior_cache;
pub mod profile;
pub mod pronom;
pub mod selfref;
pub mod explain;
pub mod index;
pub mod infer;
pub mod inflate;
pub mod instructions;
pub mod rows;
pub mod sqlite;
pub mod events;
pub mod message;
pub mod midi;
pub mod quantity;
pub mod quoted;
pub mod record_orbit;
pub mod records;
pub mod templates;
pub mod redundancy;
pub mod surprisal;
pub mod relation;
pub mod repeats;
pub mod report;
pub mod resident;
pub mod resonator;
pub mod review;
pub mod rewrite;
#[doc(hidden)]
pub mod route_table;
pub mod rule_scan;
pub mod samples;
pub mod seam;
pub mod set_once;
pub mod shape;
pub mod siblings;
mod sorted;
pub mod spectral;
pub mod spill;
pub mod split;
pub mod stats;
#[doc(hidden)]
pub mod steps;
pub mod stl;
pub mod streaming;
pub mod stress;
pub mod supertoken;
#[cfg(feature = "tandem")]
pub mod tandem;
pub mod timeline;
pub mod token;
pub mod tokutil;
pub mod topology;
pub mod trace;
pub mod typed;
pub mod volume;
pub mod window;
pub mod xml;
pub mod yaml;

/// Where the notes of the scheduler TREX runs its parallel work on go: a
/// calibration it measured, a lever it read. A program embedding TREX
/// installs a sink with [`notice::set_sink`]; with none installed they print
/// to the standard error.
pub use flynnel::notice;

pub use context::{
    Agreement, ContextConfig, ContextField, RelationContext, RelationReading, Window,
    WindowProfile, WindowReading,
};
pub use captures::{
    CaptureSlots, SlotCursor, captures_read, captures_read_at, captures_read_iter,
    static_captures_len, static_token_extent,
};
pub use cursor::{
    Cursor, MatchCursor, MatchRef, Split, capture_names, captures_at, captures_first, captures_iter,
    captures_len, escape, find, find_at, find_iter, is_match_at, shortest_match,
    shortest_match_at, split, split_at_depth, splitn,
};
pub use curvature::{Curvature, EdgeCurvature};
pub use dual_grain::{GrainTiming, scan_dual_grain};
pub use echo::{EchoConfig, EchoField, EchoFrame, SuperEcho};
pub use entanglement::Entanglement;
pub use custom::{
    DeclaredLens, LensTest, LibTest, Precedence, Rule, Severity, ShapeError, ShapeSet, TestFailure, TestLine,
    TokenShape,
};
pub use declarations::Declarations;
pub use ast::EmptyLoop;
pub use builder::PatternBuilder;
pub use pattern_set::{PatternSet, SetMatches};
pub use engine::{
    INLINE_REGS, Match, Regs, Span, WideSpan, captures, captures_over, captures_over_with_lists, captures_with_empty_loop,
    captures_with_lists, captures_with_shapes, captures_with_shapes_and_lists, is_match, longest_end,
    longest_end_with_empty_loop, longest_end_with_shapes, longest_ends, longest_ends_with_empty_loop,
    longest_ends_with_shapes, scan, scan_in, scan_with_empty_loop, scan_with_shapes,
};
pub use parser::parse_with_empty_loop;
pub use flow::{
    AnalyticConfig, AnalyticField, FlowConfig, FlowField, FlowFrame, Signal, analytic,
    analytic_signal,
};
pub use gpu::{
    Backend, BackendUsed, Engine, Ran, device_available, gpu_eligible, scan_engine, scan_engine_entries, scan_gpu,
    scan_with_backend,
};
pub use geodesic::Geodesic;
pub use grammar::{Grammar, GrammarError, Node};
pub use holography::Holography;
pub use magnitude::{MagnitudeConfig, MagnitudeField, MagnitudeFrame};
pub use observation::{ObservationConfig, ObservationField, ObservationFrame};
pub use orbit::{CaseFold, OrbitGroup, OrbitToken, canonical, same_orbit, tokenize};
pub use parser::{ParseError, parse, parse_bytes, parse_with_inputs};
pub use typed::{
    Clock, date_order_day_first, now_override, set_date_order_day_first, set_now, set_tz_offset,
};
pub use profile::{
    AxisCtx, AxisProfile, EchoProfile, MagnitudeProfile, Profile, ShapeProfile, SpectralProfile,
    StressProfile, fold_profiles, fold_tokens,
};
pub use relation::{Chord, Edge, MinimalCut, RelationField, RelationFrame, RelationKind, RelationReport};
pub use resonator::{
    Spectrum, analyze_symbols, over_byte_values, over_bytes, over_supertokens, over_tokens,
};
pub use rewrite::{
    Field, Keep, Longest, Mask, Matched, Reference, ReportAt, ReportField, ReportRule, Spanned, Template,
    TemplateError, redactions, redactions_with_shapes, rewrite, rewrite_first, rewrite_n, rewrite_n_with,
    rewrite_with, rewrite_with_backend,
};
pub use seam::{Recovery, SeamConfig, SeamField};
pub use shape::{RegionKind, ShapeConfig, ShapeField, ShapeFrame};
pub use spectral::{
    CodeTexture, SpectralField, SpectralFrame, Texture, analyze, code_regions, code_texture,
    high_entropy_runs, regions,
};
pub use streaming::{EditStream, HeldStream, StreamScanner, scan_chunked};
pub use stress::{StressConfig, StressField, StressFrame};
pub use supertoken::{Role, SuperToken, supertokens};
pub use topology::Topology;

/// The crate version string, sourced from the package manifest.
///
/// Exposed so the binary and any embedding host report a single
/// authoritative version.
#[must_use]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// The README of crates.io and the wiki pages with Rust examples, as doctests.
#[cfg(doctest)]
mod wiki;

#[cfg(test)]
mod tests {
    use super::*;

    /// A function whose error is `Box<dyn std::error::Error + Send + Sync>`
    /// can use `?` on every result of the library.
    #[test]
    fn every_error_type_is_a_standard_error() {
        fn is_error<E: std::error::Error + Send + Sync + 'static>() {}
        is_error::<ParseError>();
        is_error::<TemplateError>();
        is_error::<GrammarError>();
        is_error::<aggregate::ColumnError>();
        is_error::<custom::ShapeError>();
        is_error::<declarations::DeclareError>();
        is_error::<infer::InferError>();
        is_error::<infer::build::BuildError>();
        is_error::<infer::marks::MarkError>();
        is_error::<inflate::InflateError>();
        is_error::<pattern_reading::ReadError>();
        is_error::<prefilter::WindowRefusal>();
        is_error::<repeats::Overflow>();
        is_error::<spill::ReadError>();
        is_error::<spill::Refused>();
    }

    /// An error prints what is wrong and where, as the command line does.
    #[test]
    fn an_error_prints_what_is_wrong_and_where() {
        let template = Template::parse("${host", &[]).expect_err("the brace is not closed");
        assert_eq!(template.to_string(), "template error at byte 0: unterminated ${...}");
        let grammar = Grammar::parse("total = price").expect_err("a rule is written with `:=`");
        assert_eq!(grammar.to_string(), "grammar error at line 1: expected `name := ...`");
    }

    #[test]
    fn version_is_non_empty() {
        assert!(!version().is_empty());
    }
}

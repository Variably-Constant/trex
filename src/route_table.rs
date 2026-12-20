//! The routes a scan through an input can take, by name, down which a
//! measurement sends a scan one route at a time
//! ([`crate::engine::scan_by_route`]); what an input's lattice keeps when a scan
//! reads it; and a file's stamp, its length and write time, by which a keeper
//! tells a changed file from the one it kept.

use std::time::{SystemTime, UNIX_EPOCH};

/// The routes one kind of work can take, each with a name.
pub trait RouteSet: Copy + Eq + std::hash::Hash + std::fmt::Debug + 'static {
    /// Every route of the set.
    const EVERY: &'static [Self];

    /// The route's name, as a measurement and `--route` give it.
    fn name(self) -> &'static str;

    /// The route a name names.
    #[must_use]
    fn named(name: &str) -> Option<Self> {
        Self::EVERY.iter().copied().find(|route| route.name() == name)
    }
}

/// A route a scan through an input can take, where its lattice keeps readings of
/// it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ScanRoute {
    /// The input's lattice, by its gates' prices: what a scan through an input
    /// does.
    Lattice,
    /// The windows around the pattern's opening literal, whatever the prices say.
    Windows,
    /// The regions around the chunks the readings keep, whatever the prices say.
    Chunks,
    /// The bytes through the automatic backend, which can reach the device: no
    /// route of a raw search, which the device never takes.
    Backend,
    /// A raw search jumping by every run its matches hold, each looked for
    /// from a call's first start, where the lattice's route jumps by those
    /// a bounded distance off and those behind parts that name their bytes.
    EveryRun,
    /// A raw search jumping by the lattice route's runs and, once a call's
    /// threads have read into a dot or a negated class, by a run behind it.
    Waiting,
    /// A raw search by the bytes every match opens with alone.
    Opening,
    /// A raw search of one word, or one of several, read by the split's
    /// column over the input's tokens: the tokens and the column made on the
    /// first ask and kept.
    Column,
    /// A raw search of a word, one of several or a run of them, read by the
    /// split's walk of every token of the input, the tokens made on the first
    /// ask and kept.
    Walk,
    /// A raw search by the raw search alone, where the fixed order reads it by
    /// the split's column first: a whole word under `(?i)` or one of several
    /// whole words of ASCII.
    Raw,
}

impl ScanRoute {
    /// Every route.
    pub const ALL: [ScanRoute; 10] = [
        ScanRoute::Lattice,
        ScanRoute::Windows,
        ScanRoute::Chunks,
        ScanRoute::Backend,
        ScanRoute::EveryRun,
        ScanRoute::Waiting,
        ScanRoute::Opening,
        ScanRoute::Column,
        ScanRoute::Walk,
        ScanRoute::Raw,
    ];
}

impl RouteSet for ScanRoute {
    const EVERY: &'static [ScanRoute] = &ScanRoute::ALL;

    fn name(self) -> &'static str {
        match self {
            ScanRoute::Lattice => "lattice",
            ScanRoute::Windows => "windows",
            ScanRoute::Chunks => "chunks",
            ScanRoute::Backend => "backend",
            ScanRoute::EveryRun => "every-run",
            ScanRoute::Waiting => "waiting",
            ScanRoute::Opening => "opening",
            ScanRoute::Column => "column",
            ScanRoute::Walk => "walk",
            ScanRoute::Raw => "raw",
        }
    }
}

/// What an input's lattice keeps for a scan of a pattern, which decides what the
/// chunk route reads. A first scan, with nothing kept, has no state here.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ScanHeld {
    /// The whole lex the pattern's engine reads.
    Lex,
    /// A reading the chunks read, and no such lex.
    Readings,
}

/// When a file was last written, as its file system keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteTime {
    /// Written this many ns after 1970.
    At(u128),
    /// Written before 1970, which has no such count.
    BeforeTheEpoch,
    /// The write time cannot be read, as its error says: the file system keeps
    /// none, or has one this host cannot read.
    Unread(String),
}

/// When the file `about` describes was last written.
#[must_use]
pub fn write_time(about: &std::fs::Metadata) -> WriteTime {
    write_time_of(about.modified())
}

/// When a file was last written, from what its metadata gave for that.
fn write_time_of(modified: std::io::Result<SystemTime>) -> WriteTime {
    match modified {
        Ok(at) => write_time_at(at),
        Err(why) => WriteTime::Unread(why.to_string()),
    }
}

/// A file written at `at`.
fn write_time_at(at: SystemTime) -> WriteTime {
    match at.duration_since(UNIX_EPOCH) {
        Ok(since) => WriteTime::At(since.as_nanos()),
        Err(_written_before_1970) => WriteTime::BeforeTheEpoch,
    }
}

/// The length of the file `about` describes, and when it was last written in ns
/// since 1970: 0 where it was written before 1970 or its write time cannot be
/// read, each said in the trace, which leaves the length to tell a changed file
/// from the one kept.
#[must_use]
pub fn stamp(about: &std::fs::Metadata) -> (u64, u128) {
    let modified = match write_time(about) {
        WriteTime::At(at) => at,
        WriteTime::BeforeTheEpoch => {
            crate::trace::event(format_args!("a file written before 1970 is stamped with no write time; its length alone tells it changed"));
            0
        }
        WriteTime::Unread(why) => {
            crate::trace::event(format_args!("a file's write time: {why}; it is stamped with none, and its length alone tells it changed"));
            0
        }
    };
    (about.len(), modified)
}

/// The bytes from which a resident sketches a file it searches and keeps it.
pub const SKETCH_FROM: u64 = 8 * 1024 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    /// Every scan route is named by its own name and by no other, and a name
    /// that is no route's names none.
    #[test]
    fn every_scan_route_reads_back_by_its_name() {
        for route in ScanRoute::ALL {
            assert_eq!(ScanRoute::named(route.name()), Some(route), "{route:?}");
        }
        assert_eq!(ScanRoute::named("streamed"), None, "a search's route is no route of a scan's");
    }

    /// A file written before 1970 and a write time that cannot be read, as where
    /// the file system keeps none, are told apart from a time and from each
    /// other, the second with its error.
    #[test]
    fn a_write_time_before_1970_or_none_kept_is_named() {
        assert_eq!(write_time_at(UNIX_EPOCH + std::time::Duration::from_micros(7)), WriteTime::At(7_000));
        let earlier = UNIX_EPOCH.checked_sub(std::time::Duration::from_secs(1)).expect("a time before 1970 is held here");
        assert_eq!(write_time_at(earlier), WriteTime::BeforeTheEpoch);
        let unkept = std::io::Error::new(std::io::ErrorKind::Unsupported, "no write time here");
        assert_eq!(write_time_of(Err(unkept)), WriteTime::Unread("no write time here".to_string()));
    }
}

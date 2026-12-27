//! The inputs a command reads and the shapes it reports them in: a walk over
//! a tree under ignore rules, the binary check, the line and column of a byte
//! offset, and a unified diff built from the edits a rewrite makes.
//!
//! A directory is walked the way ripgrep walks one: `.gitignore`, `.ignore`
//! and `.rgignore` rules apply, hidden entries are skipped, and a file holding
//! a NUL byte is binary and skipped. Each of those has a switch that widens it.
//! A file named on the command line is read whatever the rules say.
//!
//! An archive is opened the way a directory is walked: a ZIP or tar file, or
//! a gzip file holding one, is replaced by its members, each an input of its
//! own named `a.zip/dir/file`, and a member that is itself an archive is
//! opened in turn, as deep as they nest. An executable opens the same way,
//! into its sections, `app.exe/.text`. The one member not opened is one
//! whose bytes equal an archive above it, which is an archive holding itself.
//! `no_open` keeps every archive and executable whole, as one input, and
//! `archives_only`, how a raw search walks, opens a file archive and keeps
//! every other container whole. A path naming a member reads that member
//! under either, and a path naming a folder inside an archive reads each file
//! under it.

use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::encoding::OffsetUnit;

/// What a walk skips and what it does not, and how its files are ordered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WalkOptions {
    /// Read hidden files and directories.
    pub hidden: bool,
    /// Ignore no ignore file.
    pub no_ignore: bool,
    /// Follow a symbolic link met in a walked directory, as `grep -R` does.
    pub follow: bool,
    /// Keep an archive whole, as one input, rather than reading each of its
    /// members as an input of its own.
    pub no_open: bool,
    /// Open only a file archive, as [`crate::archive::open_archive`] reads
    /// one, and keep an executable, a database or an image or media file
    /// whole, as one input.
    pub archives_only: bool,
    /// Hand over each container the walk opens, whole, as an input of its own
    /// just before its members, as `trex detect` lists what a file is and then
    /// what it holds.
    pub whole_first: bool,
    /// How a compressed file with no archive in it, and a table of a database,
    /// are handed over.
    pub contents: Contents,
    /// Globs a walked file is kept by (`*.rs`) or dropped by (`!*.min.js`),
    /// read against its path under the directory walked, as ripgrep's `-g`
    /// reads them; a file named on the command line is read whatever they
    /// say.
    pub globs: Vec<String>,
    /// The file types a walked file is kept by, under ripgrep's names.
    pub types: Vec<String>,
    /// The file types a walked file is dropped by.
    pub types_not: Vec<String>,
    /// How every file collected is ordered, or path order within each
    /// directory walked.
    pub sort: Option<Sort>,
}

impl WalkOptions {
    /// The test a file's first bytes pass for a walk under these options to
    /// open the file, where it opens any.
    fn admits(&self) -> Option<fn(&[u8]) -> bool> {
        match (self.no_open, self.archives_only) {
            (true, _) => None,
            (false, true) => Some(crate::archive::may_be_archive),
            (false, false) => Some(crate::archive::may_be_container),
        }
    }

    /// How a walk under these options opens a container.
    fn opening(&self) -> Opening {
        let open: Opener = match (self.archives_only, self.contents) {
            (true, Contents::Stored) => crate::archive::open_archive_shared,
            (true, Contents::Text | Contents::AllText) => crate::archive::open_archive_decoded,
            (false, contents) => members_of(contents),
        };
        Opening { open, whole_first: self.whole_first, contents: self.contents }
    }

    /// Whether the globs and types are ones a walk can apply.
    ///
    /// # Errors
    ///
    /// The first glob that does not parse, or the first type name the walk
    /// does not know, in ripgrep's words.
    pub fn check(&self) -> Result<(), String> {
        let mut overrides = ignore::overrides::OverrideBuilder::new(".");
        for glob in &self.globs {
            overrides.add(glob).map_err(|e| format!("glob {glob:?}: {e}"))?;
        }
        overrides.build().map_err(|e| format!("globs: {e}"))?;
        file_types(&self.types, &self.types_not)?;
        Ok(())
    }
}

/// How a walk hands over a compressed file with no archive in it, such as
/// `app.log.gz`, and a table of a database.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Contents {
    /// As a text search reads them. The compressed file comes under its own name
    /// with the bytes it decodes to. A table of a database that was given by name is
    /// a text with a line for each row and a tab between two cells, its deleted rows
    /// a text of their own, `app.db/users/deleted`. A database found in a folder
    /// keeps its tables as it stores them, which is binary, as a program found there
    /// keeps its sections.
    #[default]
    Text,
    /// As [`Contents::Text`], with every database's tables as text, for a search
    /// that reads the binary files of a folder too.
    AllText,
    /// As the file stores them, for a reader with a lens for each, as `trex tokens`
    /// is.
    Stored,
}

impl Contents {
    /// What a search takes, `binary` saying whether it reads binary files.
    #[must_use]
    pub fn for_search(binary: bool) -> Contents {
        if binary { Contents::AllText } else { Contents::Text }
    }
}

/// What reads the members of any container for a walk with `contents`.
fn members_of(contents: Contents) -> Opener {
    match contents {
        Contents::Stored => crate::archive::open_shared,
        Contents::Text | Contents::AllText => crate::archive::open_decoded,
    }
}

/// An order for the files a walk collects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    /// What the files are ordered by.
    pub key: SortKey,
    /// Largest first.
    pub reverse: bool,
}

/// What `--sort` orders files by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    /// The path, as text.
    Path,
    /// The time the file was last written.
    Modified,
    /// The time the file was last read.
    Accessed,
    /// The time the file was created.
    Created,
}

impl SortKey {
    /// A key as `--sort` names it.
    #[must_use]
    pub fn parse(s: &str) -> Option<SortKey> {
        match s {
            "path" => Some(SortKey::Path),
            "modified" => Some(SortKey::Modified),
            "accessed" => Some(SortKey::Accessed),
            "created" => Some(SortKey::Created),
            _ => None,
        }
    }
}

/// The type filter `types` and `types_not` ask for, or none where neither
/// names one.
fn file_types(types: &[String], types_not: &[String]) -> Result<Option<ignore::types::Types>, String> {
    if types.is_empty() && types_not.is_empty() {
        return Ok(None);
    }
    let mut builder = ignore::types::TypesBuilder::new();
    builder.add_defaults();
    for t in types {
        builder.select(t);
    }
    for t in types_not {
        builder.negate(t);
    }
    builder.build().map(Some).map_err(|e| e.to_string())
}

/// ripgrep's file types, each name with its globs, as `--type-list` prints
/// them.
#[must_use]
pub fn type_list() -> Vec<(String, Vec<String>)> {
    let mut builder = ignore::types::TypesBuilder::new();
    builder.add_defaults();
    builder
        .definitions()
        .iter()
        .map(|d| (d.name().to_string(), d.globs().iter().map(ToString::to_string).collect()))
        .collect()
}

/// The time of the file at `path` that a sort by `key` uses, or `None` for a
/// sort by path, which uses no time. The file's metadata is read under every
/// key, so a sort by path also reports a file whose metadata cannot be read.
/// A member of an archive is given the time of its archive file.
///
/// # Errors
///
/// The file's metadata cannot be read, or the system reports no such time
/// for it.
fn time_at(path: &Path, key: SortKey) -> Result<Option<std::time::SystemTime>, String> {
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("{}: cannot read its metadata to sort it: {e}", path.display()))?;
    let time = match key {
        SortKey::Path => return Ok(None),
        SortKey::Modified => meta.modified(),
        SortKey::Accessed => meta.accessed(),
        SortKey::Created => meta.created(),
    };
    time.map(Some).map_err(|e| format!("{}: the system reports no such time to sort it by: {e}", path.display()))
}

/// One input a command reads.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// The standard input, named `-` or given when no path is.
    Stdin,
    /// A file, named or found under a directory.
    File(PathBuf),
    /// A member of an archive, read out of the file at `container`, or out
    /// of an archive that is itself a member of it; or what a compressed file
    /// decodes to.
    Member {
        container: PathBuf,
        /// The member's path inside the archive, after the path of each
        /// archive between it and the file, every part joined by `/`. It is empty
        /// for what the compressed file at `container` decodes to.
        path: String,
        /// The member's bytes, as the archive gives them, shared by every
        /// clone of the source, and with the archive where they are a range of
        /// its bytes.
        bytes: crate::spill::Bytes,
        /// What the container's header says of the member: a section's
        /// `architecture`, `bits`, `byte_order` and, where it holds code,
        /// `executable`; empty for a member of an archive.
        fields: Vec<crate::detect::Field>,
        /// Whether the member is a part of a program, a database or another file
        /// with parts, and the walk was given that file or this part by name. A
        /// search reads such a part also where it has a NUL byte.
        named: bool,
    },
}

impl Source {
    /// The name a report prefixes: the path, `-` for the standard input, or
    /// `container/path` for a member of an archive.
    #[must_use]
    pub fn name(&self) -> String {
        match self {
            Source::Stdin => "-".to_string(),
            Source::File(p) => p.to_string_lossy().into_owned(),
            Source::Member { container, path, .. } if path.is_empty() => container.to_string_lossy().into_owned(),
            Source::Member { container, path, .. } => format!("{}/{path}", container.to_string_lossy()),
        }
    }

    /// Whether this is a part of a program, a database or another file with parts,
    /// and the walk was given that file or this part by name. A search reads such a
    /// part also where it has a NUL byte, which leaves out any other binary input.
    #[must_use]
    pub fn is_named_part(&self) -> bool {
        matches!(self, Source::Member { named: true, .. })
    }

    /// Whether a search leaves out this input, whose bytes are `raw`, unless it was
    /// asked for binary files: [`is_binary`] says that they are binary, and the input
    /// is no part that [`Self::is_named_part`] names.
    #[must_use]
    pub fn is_binary(&self, raw: &[u8]) -> bool {
        !self.is_named_part() && is_binary(raw)
    }

    /// This input for a search by lines, where it is a binary part that
    /// [`Self::is_named_part`] names: a text in a program ends with a NUL, so a line
    /// feed replaces each NUL, and each text is a line at its own place in the part.
    /// `None` for any other input, whose lines are those it has.
    #[must_use]
    pub fn by_texts(&self) -> Option<Source> {
        let Source::Member { container, path, bytes, fields, named: true } = self else { return None };
        if !is_binary(bytes) {
            return None;
        }
        let lines: Vec<u8> = bytes.iter().map(|&b| if b == 0 { b'\n' } else { b }).collect();
        Some(Source::Member {
            container: container.clone(),
            path: path.clone(),
            bytes: lines.into(),
            fields: fields.clone(),
            named: true,
        })
    }

    /// The path of the file that this input is the whole of: the file itself, or the
    /// compressed file whose text it is. `None` for the standard input and for an
    /// input inside a file.
    #[must_use]
    pub fn whole_file(&self) -> Option<&Path> {
        match self {
            Source::File(path) => Some(path),
            Source::Member { container, path, .. } if path.is_empty() => Some(container),
            Source::Stdin | Source::Member { .. } => None,
        }
    }

    /// The file to which an edit of this input is written.
    ///
    /// # Errors
    ///
    /// The standard input, a member of an archive and a compressed file are read and
    /// not written; the message names the input and says which it is.
    pub fn written_to(&self) -> Result<&Path, String> {
        let what = match self {
            Source::File(path) => return Ok(path),
            Source::Stdin => "the standard input",
            Source::Member { path, .. } if path.is_empty() => "a compressed file",
            Source::Member { .. } => "a member of an archive",
        };
        Err(format!("{}: {what} is read, not written", self.name()))
    }

    /// Whether `path` is the path of this one input: the name a report prints
    /// for it, or, for a member that has a name of its own beside its place in
    /// the container, as a track of a MIDI file has, that name. A folder that
    /// has the input in it is not its path.
    #[must_use]
    pub fn is_at(&self, path: &Path) -> bool {
        let (container, member, fields) = match self {
            Source::Stdin => return path == Path::new("-"),
            Source::File(file) => return file == path,
            Source::Member { container, path: member, .. } if member.is_empty() => return container == path,
            Source::Member { container, path, fields, .. } => (container, path, fields),
        };
        let is_path_of = |name: &str| {
            let mut whole = container.clone().into_os_string();
            whole.push("/");
            whole.push(name);
            path == Path::new(&whole)
        };
        is_path_of(member)
            || fields.iter().any(|f| f.name == "name" && matches!(&f.value, crate::detect::FieldValue::Text(name) if is_path_of(name)))
    }
}

/// Every input that `paths` names, all held in memory at once, in the order
/// a [`Walk`] over the same paths hands them over. The errors come with them,
/// each naming its path: first the errors met while finding the inputs, then
/// each container's errors in the order the containers were opened.
#[must_use]
pub fn collect(paths: &[String], opts: &WalkOptions) -> (Vec<Source>, Vec<String>) {
    let mut walk = Walk::new(paths, opts);
    let mut errors = walk.errors_found();
    let mut sources = Vec::new();
    for found in walk {
        match found {
            Ok(source) => sources.push(source),
            Err(e) => errors.push(e),
        }
    }
    (sources, errors)
}

/// The inputs inside the file at `path`, as a walk under `opts` that was given the
/// file by name hands them over, and the errors met, each of which begins with
/// `path`. A file that the walk does not open, or that is no container, is the one
/// input. This is for a command that reads the start of every file itself, and so
/// knows which of them to open.
#[must_use]
pub fn open_file(path: &Path, opts: &WalkOptions) -> (Vec<Source>, Vec<String>) {
    if opts.no_open {
        return (vec![Source::File(path.to_path_buf())], Vec::new());
    }
    opened(path, opts.opening(), Given::File)
}

/// The one input at `path`, for a command that reads one. A path that goes on after a
/// file is what the file has there: a file in an archive, such as
/// `release.zip/config/app.toml`, an archive there, whole, or a part of a program or a
/// database. A compressed file and a table come as a walk with `contents` hands them
/// over. An archive, a program or a database that `path` ends with is the file itself.
/// A file that is not there is given as its path, for the read to report.
///
/// # Errors
///
/// `path` is a folder, there is nothing at that place in the file, or a compressed file
/// does not decode. The message begins with the path.
pub fn input_at(path: &Path, contents: Contents) -> Result<Source, String> {
    let a_folder = || format!("{}: a folder, not a file", path.display());
    if path.is_dir() {
        return Err(a_folder());
    }
    // Only a path that goes on after a file can name a part of that file, and only a
    // compressed file has another input at its own path: the text inside it.
    let is_file = path.is_file();
    let is_part = !is_file && path.ancestors().skip(1).any(Path::is_file);
    let has_text = is_file
        && contents != Contents::Stored
        && head_admits(path, crate::archive::is_compressed).map_err(|e| format!("{}: {e}", path.display()))?;
    if !is_part && !has_text {
        return Ok(Source::File(path.to_path_buf()));
    }
    // An archive inside an archive is handed over whole before its files, and a
    // compressed file before its text.
    let walk = WalkOptions { whole_first: true, contents, ..WalkOptions::default() };
    let (found, errors) = collect(&[path.to_string_lossy().into_owned()], &walk);
    if found.is_empty() || (has_text && !errors.is_empty()) {
        return Err(errors.join("; "));
    }
    found.into_iter().rfind(|one| one.is_at(path)).ok_or_else(a_folder)
}

/// Whether `path` names an input of a [`Walk`]: a file, a folder, or a place inside a
/// file with parts, such as `release.zip/config/app.toml`. The file is not opened, so
/// it can lack that place.
#[must_use]
pub fn names_an_input(path: &Path) -> bool {
    path.exists() || path.ancestors().skip(1).any(Path::is_file)
}

/// `found`, a file under the folder `arg`, written with `/` after `arg` where
/// `arg` has a `/`, as in `logs/old/friday.log` for `logs/old`. Windows takes
/// both separators and the walk joins with its own.
fn with_separators_of(arg: &str, found: PathBuf) -> PathBuf {
    if !cfg!(windows) || !arg.contains('/') {
        return found;
    }
    let under = found.to_str().and_then(|text| text.strip_prefix(arg)).map(|rest| rest.replace('\\', "/"));
    under.map_or(found, |rest| PathBuf::from(format!("{arg}{rest}")))
}

/// The inputs that a list of paths names, handed over one at a time.
///
/// A file is handed over as itself, and `-` as the standard input. A
/// directory is walked under the options, with its files in path order. An
/// archive is replaced by its members, unless the options keep it whole.
/// When the options name a sort, all the inputs come in the sort's order.
///
/// The walk opens a container only when it reaches it, and hands over all of
/// the container's members before it opens the next one. So a walk over a
/// tree of archives holds the members of one archive at a time.
///
/// Some errors are found before any input is handed over: a directory or a
/// file that cannot be read, a glob or a file type the walk cannot apply, a
/// member path that names no member, and a file time a sort cannot read.
/// [`Walk::errors_found`] returns them. A container's own errors come when
/// the walk opens it, among the inputs, just before its members.
pub struct Walk {
    /// The inputs not yet reached, in the walk's order.
    planned: VecDeque<Planned>,
    /// The members of the last container opened that are not ready yet, in
    /// the walk's order.
    open: VecDeque<(Place, Source)>,
    /// What is ready to hand over, in order.
    ready: VecDeque<Ready>,
    errors: Vec<String>,
    /// Whether the sort puts the largest key first.
    reverse: bool,
    /// How many inputs have been handed over.
    handed: usize,
    /// How many inputs are ready to hand over.
    ahead: usize,
    /// The filter that picks which inputs the walk hands over, when only some
    /// of them are wanted.
    keep: Option<Keep>,
    /// How the walk opens a container: what reads its members, and whether it
    /// is handed over whole just before them ([`WalkOptions::whole_first`]).
    opening: Opening,
}

/// The filter a walk applies to each input it reaches. The walk hands over
/// only the inputs the filter keeps.
type Keep = Box<dyn FnMut(&Source) -> bool + Send + Sync>;

/// What reads the members of a file a walk opens: `None` where the file is
/// no container of the kinds it opens.
type Opener = fn(&crate::spill::Bytes) -> Option<Result<crate::archive::Opened, String>>;

/// One thing a walk has ready to hand over: an input, an error from a
/// container, or a mark showing where an opened container's members end.
enum Ready {
    Found(Result<Source, String>),
    End,
}

/// One input in a walk's plan: its place in the walk's order, and either the
/// source itself or a container to open when the walk reaches it.
struct Planned {
    place: Place,
    what: Plan,
}

enum Plan {
    Source(Source),
    /// A source the walk's filter already kept, so the filter is not applied
    /// to it again.
    Kept(Source),
    /// A container, opened when the walk reaches it. `copies` holds each
    /// place where the walk found it. It holds more than one place when the
    /// same file was named twice under a sort by path, because that sort
    /// mixes the members of the two copies together. `again` is true once the
    /// walk has opened the container and put it back, so that a planned input
    /// that comes before the container's first member is handed over first.
    /// `named` says that the walk was given the container by name, and did not
    /// only find it in a folder.
    Container { path: PathBuf, named: bool, copies: Vec<usize>, again: bool },
}

/// An input's place in a walk's order. The standard input comes before every
/// file, since it has no time and no path to sort by. Then inputs are ordered
/// by the sort's key, and then by the order the walk found them in. A
/// container's members take the container's place, in their own order.
#[derive(Clone)]
struct Place {
    stdin: bool,
    key: Key,
    found: usize,
    member: usize,
}

/// The key a walk sorts its inputs by.
#[derive(Clone)]
enum Key {
    /// No key: the inputs keep the order they were found in.
    Found,
    /// The file time a sort by time uses. `None` means the time could not be
    /// read, and it sorts before every time.
    Time(Option<std::time::SystemTime>),
    /// The name a sort by path uses.
    Name(Name),
}

/// A name that a sort by path uses, or a place just after every name that
/// starts with a given prefix. Under a reversed sort by path, a container's
/// members come before its own name, so the container waits at the place
/// just after its members' names until the walk opens it.
#[derive(Clone)]
enum Name {
    Exactly(String),
    Past(String),
}

/// How two names compare under a sort by path. Two names compare as text. A
/// place after a prefix comes after every name that starts with the prefix
/// or sorts before it, and before every other name. Of two such places, the
/// one after the longer prefix comes first when one prefix starts with the
/// other; otherwise their prefixes compare as text.
fn name_order(a: &Name, b: &Name) -> std::cmp::Ordering {
    use std::cmp::Ordering::{Equal, Greater, Less};
    let past = |name: &str, prefix: &str| if name.starts_with(prefix) || name < prefix { Less } else { Greater };
    match (a, b) {
        (Name::Exactly(a), Name::Exactly(b)) => a.cmp(b),
        (Name::Exactly(a), Name::Past(p)) => past(a, p),
        (Name::Past(p), Name::Exactly(b)) => past(b, p).reverse(),
        (Name::Past(p), Name::Past(q)) if p == q => Equal,
        (Name::Past(p), Name::Past(q)) if p.starts_with(q.as_str()) => Less,
        (Name::Past(p), Name::Past(q)) if q.starts_with(p.as_str()) => Greater,
        (Name::Past(p), Name::Past(q)) => p.cmp(q),
    }
}

/// How two places compare in a walk's order. When `reverse` is true, the
/// largest sort key comes first.
fn order(a: &Place, b: &Place, reverse: bool) -> std::cmp::Ordering {
    let by_key = match (&a.key, &b.key) {
        (Key::Time(x), Key::Time(y)) => x.cmp(y),
        (Key::Name(x), Key::Name(y)) => name_order(x, y),
        _ => std::cmp::Ordering::Equal,
    };
    b.stdin
        .cmp(&a.stdin)
        .then(if reverse { by_key.reverse() } else { by_key })
        .then(a.found.cmp(&b.found))
        .then(a.member.cmp(&b.member))
}

impl Walk {
    /// A walk over `paths` under `opts`. It plans every input now, and keeps
    /// the errors it meets for [`Walk::errors_found`].
    #[must_use]
    pub fn new(paths: &[String], opts: &WalkOptions) -> Walk {
        let mut walk = Walk {
            planned: VecDeque::new(),
            open: VecDeque::new(),
            ready: VecDeque::new(),
            errors: Vec::new(),
            reverse: opts.sort.is_some_and(|sort| sort.reverse),
            handed: 0,
            ahead: 0,
            keep: None,
            opening: opts.opening(),
        };
        let types = match file_types(&opts.types, &opts.types_not) {
            Ok(types) => types,
            Err(e) => {
                walk.errors.push(e);
                return walk;
            }
        };
        let mut found: Vec<Plan> = Vec::new();
        for arg in paths {
            if arg == "-" {
                found.push(Plan::Source(Source::Stdin));
                continue;
            }
            let path = Path::new(arg);
            if !path.is_dir() {
                // A path that is not a directory is a file only if something
                // exists there. `is_dir` is also false for a path that does
                // not exist. Without this check a missing path would be
                // collected as a file: `--files` would list it as if it
                // existed, the run would exit with status zero, and only a
                // command that reads it would report the error. The check
                // reads the link itself, so a broken symlink is still
                // collected, and the read that follows reports it and names
                // what broke.
                match path.symlink_metadata() {
                    Ok(_) => plan_file(path.to_path_buf(), true, opts.admits(), &mut found, &mut walk.errors),
                    // A path with no file behind it may name a member of a
                    // container, or a folder inside one, the way a report
                    // names one: the longest leading part of the path that is
                    // a file, then the path inside it.
                    Err(e) => match members_at(path, Opening { open: members_of(opts.contents), ..walk.opening }) {
                        Some((members, errors)) => {
                            found.extend(members.into_iter().map(Plan::Source));
                            walk.errors.extend(errors);
                        }
                        None => walk.errors.push(format!("{}: {e}", path.display())),
                    },
                }
                continue;
            }
            let mut files: Vec<PathBuf> = Vec::new();
            let mut builder = ignore::WalkBuilder::new(path);
            builder
                .hidden(!opts.hidden)
                .ignore(!opts.no_ignore)
                .git_ignore(!opts.no_ignore)
                .git_global(!opts.no_ignore)
                .git_exclude(!opts.no_ignore)
                .parents(!opts.no_ignore)
                .follow_links(opts.follow);
            if !opts.globs.is_empty() {
                let mut overrides = ignore::overrides::OverrideBuilder::new(path);
                for glob in &opts.globs {
                    if let Err(e) = overrides.add(glob) {
                        walk.errors.push(format!("glob {glob:?}: {e}"));
                    }
                }
                match overrides.build() {
                    Ok(overrides) => {
                        builder.overrides(overrides);
                    }
                    Err(e) => walk.errors.push(format!("{arg}: globs: {e}")),
                }
            }
            if let Some(types) = &types {
                builder.types(types.clone());
            }
            for entry in builder.build() {
                match entry {
                    Ok(e) => {
                        // A tree's own index file is trex's record of the
                        // tree, not one of the tree's files. `--hidden` adds
                        // the files you hid to the walk, but not this one.
                        let is_index = e.file_name() == std::ffi::OsStr::new(crate::index::INDEX_FILE);
                        if e.file_type().is_some_and(|t| t.is_file()) && !is_index {
                            files.push(with_separators_of(arg, e.into_path()));
                        }
                    }
                    Err(e) => walk.errors.push(format!("{arg}: {e}")),
                }
            }
            files.sort();
            for file in files {
                plan_file(file, false, opts.admits(), &mut found, &mut walk.errors);
            }
        }
        let mut planned: Vec<Planned> = Vec::with_capacity(found.len());
        for (at, mut what) in found.into_iter().enumerate() {
            if let Plan::Container { copies, .. } = &mut what {
                copies.push(at);
            }
            let key = match opts.sort {
                None => Key::Found,
                Some(sort) => walk.key_of(&what, sort),
            };
            let stdin = matches!(what, Plan::Source(Source::Stdin));
            planned.push(Planned { place: Place { stdin, key, found: at, member: 0 }, what });
        }
        let reverse = walk.reverse;
        if opts.sort.is_some() {
            planned.sort_by(|a, b| order(&a.place, &b.place, reverse));
        }
        // When the same container is named twice under a sort by path, the
        // sort mixes the members of the two copies together, so the walk
        // opens the container once for both copies.
        let by_path = opts.sort.is_some_and(|sort| sort.key == SortKey::Path);
        for next in planned {
            if by_path
                && let Plan::Container { path, named: also_named, copies: more, .. } = &next.what
                && let Some(Planned { what: Plan::Container { path: last, named, copies, .. }, .. }) = walk.planned.back_mut()
                && last == path
            {
                *named |= also_named;
                copies.extend(more);
                continue;
            }
            walk.planned.push_back(next);
        }
        walk
    }

    /// The key that `sort` sorts `what` by. A time that cannot be read is
    /// reported as one of the walk's errors and sorts as no time. Under a
    /// sort by path, a container's key is its own name, the first place any
    /// of its members can take. Under a reversed sort by path, its key is the
    /// place just after all its members' names.
    fn key_of(&mut self, what: &Plan, sort: Sort) -> Key {
        let path = match what {
            Plan::Source(Source::Stdin) | Plan::Kept(Source::Stdin) => None,
            Plan::Source(Source::File(path) | Source::Member { container: path, .. })
            | Plan::Kept(Source::File(path) | Source::Member { container: path, .. })
            | Plan::Container { path, .. } => Some(path),
        };
        let time = match path.map(|path| time_at(path, sort.key)) {
            None => None,
            Some(Ok(time)) => time,
            Some(Err(e)) => {
                self.errors.push(e);
                None
            }
        };
        match (sort.key, what) {
            (SortKey::Path, Plan::Source(source) | Plan::Kept(source)) => Key::Name(Name::Exactly(source.name())),
            (SortKey::Path, Plan::Container { path, .. }) if sort.reverse => {
                Key::Name(Name::Past(format!("{}/", path.to_string_lossy())))
            }
            (SortKey::Path, Plan::Container { path, .. }) => Key::Name(Name::Exactly(path.to_string_lossy().into_owned())),
            _ => Key::Time(time),
        }
    }

    /// The errors met while finding the inputs, each naming its path. The
    /// first call takes them, so a later call returns none.
    pub fn errors_found(&mut self) -> Vec<String> {
        std::mem::take(&mut self.errors)
    }

    /// This walk, set to hand over only the inputs for which `keep` returns
    /// true. The walk calls `keep` on each input when it reaches it.
    #[must_use]
    pub fn keeping(mut self, keep: impl FnMut(&Source) -> bool + Send + Sync + 'static) -> Walk {
        self.keep = Some(Box::new(keep));
        self
    }

    /// Whether the walk hands over more than one input in all. To find out,
    /// it looks ahead until it reaches a second input, opening any containers
    /// on the way. The inputs it looks at are still handed over later, in
    /// order.
    pub fn several(&mut self) -> bool {
        while self.handed + self.ahead < 2 {
            if !self.advance() {
                return false;
            }
        }
        true
    }

    /// Whether the walk hands over the standard input. It finds out without
    /// handing anything over: it applies its filter to the standard input
    /// now and keeps the result.
    pub fn has_stdin(&mut self) -> bool {
        let mut planned = VecDeque::with_capacity(self.planned.len());
        for mut next in std::mem::take(&mut self.planned) {
            if matches!(next.what, Plan::Source(Source::Stdin)) {
                if self.keep.as_mut().is_some_and(|keep| !keep(&Source::Stdin)) {
                    continue;
                }
                next.what = Plan::Kept(Source::Stdin);
            }
            planned.push_back(next);
        }
        self.planned = planned;
        self.planned.iter().any(|p| matches!(p.what, Plan::Kept(Source::Stdin)))
            || self.ready.iter().any(|r| matches!(r, Ready::Found(Ok(Source::Stdin))))
    }

    /// The inputs and errors the walk hands over before it opens another
    /// container: the planned inputs up to the next container, then that
    /// container's members. When no container is left, the batch holds the
    /// rest. Returns `None` once everything has been handed over.
    pub fn next_batch(&mut self) -> Option<Vec<Result<Source, String>>> {
        let mut batch = Vec::new();
        loop {
            match self.ready.pop_front() {
                Some(Ready::Found(found)) => {
                    self.count_handed(&found);
                    batch.push(found);
                }
                Some(Ready::End) if !batch.is_empty() => return Some(batch),
                Some(Ready::End) => {}
                None => {
                    if !self.advance() {
                        return (!batch.is_empty()).then_some(batch);
                    }
                }
            }
        }
    }

    fn count_handed(&mut self, found: &Result<Source, String>) {
        if found.is_ok() {
            self.handed += 1;
            self.ahead -= 1;
        }
    }

    /// Makes `source` ready to hand over, if the walk's filter keeps it.
    fn hand(&mut self, source: Source) {
        if self.keep.as_mut().is_none_or(|keep| keep(&source)) {
            self.ready.push_back(Ready::Found(Ok(source)));
            self.ahead += 1;
        }
    }

    /// Moves the walk to the next input in its order and makes it ready. To
    /// reach a container's members, the walk opens the container and makes
    /// its errors ready first. Returns false once there is nothing left to
    /// reach.
    fn advance(&mut self) -> bool {
        let reverse = self.reverse;
        loop {
            let take_open = match (self.open.front(), self.planned.front()) {
                (None, None) => return false,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (Some((member, _)), Some(next)) => !order(&next.place, member, reverse).is_lt(),
            };
            if take_open {
                let (_, source) = self.open.pop_front().expect("a member is open");
                self.hand(source);
                if self.open.is_empty() {
                    self.ready.push_back(Ready::End);
                }
                return true;
            }
            let Planned { place, what } = self.planned.pop_front().expect("an input is planned");
            let (path, named, copies, again) = match what {
                Plan::Source(source) => {
                    self.hand(source);
                    return true;
                }
                Plan::Kept(source) => {
                    self.ready.push_back(Ready::Found(Ok(source)));
                    self.ahead += 1;
                    return true;
                }
                Plan::Container { path, named, copies, again } => (path, named, copies, again),
            };
            let (sources, errors) = opened(&path, self.opening, if named { Given::File } else { Given::Nothing });
            let mut members: Vec<(Place, Source)> = Vec::with_capacity(sources.len() * copies.len());
            for &found in &copies {
                for (member, source) in sources.iter().enumerate() {
                    let key = match &place.key {
                        Key::Name(_) => Key::Name(Name::Exactly(source.name())),
                        other => other.clone(),
                    };
                    members.push((Place { stdin: false, key, found, member }, source.clone()));
                }
            }
            drop(sources);
            members.sort_by(|a, b| order(&a.0, &b.0, reverse));
            // If a planned input comes before the container's first member,
            // the walk puts the container back and opens it again at that
            // member's place. This happens at most once per container, and it
            // keeps the walk holding one container's members at a time.
            if !again
                && let (Some((first, _)), Some(next)) = (members.first(), self.planned.front())
                && order(&next.place, first, reverse).is_lt()
            {
                let first = first.clone();
                let at = self.planned.partition_point(|p| !order(&first, &p.place, reverse).is_lt());
                self.planned.insert(at, Planned { place: first, what: Plan::Container { path, named, copies, again: true } });
                continue;
            }
            self.ready.extend(errors.into_iter().map(|e| Ready::Found(Err(e))));
            if members.is_empty() {
                self.ready.push_back(Ready::End);
                return true;
            }
            self.open.extend(members);
            self.open.make_contiguous().sort_by(|a, b| order(&a.0, &b.0, reverse));
        }
    }
}

impl Iterator for Walk {
    type Item = Result<Source, String>;

    fn next(&mut self) -> Option<Result<Source, String>> {
        loop {
            match self.ready.pop_front() {
                Some(Ready::Found(found)) => {
                    self.count_handed(&found);
                    return Some(found);
                }
                Some(Ready::End) => {}
                None => {
                    if !self.advance() {
                        return None;
                    }
                }
            }
        }
    }
}

/// Plans the file at `path` for a walk. When the file's first bytes pass
/// `admits`, the walk opens it when it reaches it. Otherwise, and where
/// nothing is opened, the plan holds the file itself. A file whose first
/// bytes cannot be read is reported as an error and not planned.
fn plan_file(path: PathBuf, named: bool, admits: Option<fn(&[u8]) -> bool>, found: &mut Vec<Plan>, errors: &mut Vec<String>) {
    let Some(admits) = admits else {
        found.push(Plan::Source(Source::File(path)));
        return;
    };
    match head_admits(&path, admits) {
        Ok(true) => found.push(Plan::Container { path, named, copies: Vec::new(), again: false }),
        Ok(false) => found.push(Plan::Source(Source::File(path))),
        Err(e) => errors.push(format!("{}: {e}", path.display())),
    }
}

/// Whether `admits` returns true for the start of the file at `path`: its
/// first 512 bytes, or the whole file when it is shorter. The tests of
/// [`crate::archive`], such as [`crate::archive::is_compressed`], read that many.
///
/// # Errors
///
/// The file cannot be opened or read.
pub fn head_admits(path: &Path, admits: fn(&[u8]) -> bool) -> std::io::Result<bool> {
    let mut head = Vec::new();
    std::fs::File::open(path).and_then(|file| file.take(512).read_to_end(&mut head))?;
    Ok(admits(&head))
}

/// How a walk opens a container: what reads its members, whether the container
/// is handed over whole just before them, and how a table of a database comes
/// ([`WalkOptions::contents`]).
#[derive(Clone, Copy)]
struct Opening {
    open: Opener,
    whole_first: bool,
    contents: Contents,
}

/// What a walk was given by name of a container that it opens.
#[derive(Clone, Copy)]
enum Given<'a> {
    /// Nothing: the walk found the file in a folder.
    Nothing,
    /// The file.
    File,
    /// What is at this path inside the file.
    Inside(&'a str),
}

impl Given<'_> {
    /// Whether that is what is at `path` inside the file, the empty path being the
    /// file itself.
    fn is(self, path: &str) -> bool {
        match self {
            Given::Nothing => false,
            Given::File => path.is_empty(),
            Given::Inside(wanted) => path == wanted,
        }
    }

    /// Whether that is what is at `path` inside the file, or in it.
    fn is_in(self, path: &str) -> bool {
        match self {
            Given::Inside(wanted) => wanted.strip_prefix(path).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')),
            Given::Nothing | Given::File => self.is(path),
        }
    }
}

/// The path of the member `member` of what is at `inside` in a file. An empty one
/// of the two adds nothing.
fn path_in(inside: &str, member: &str) -> String {
    let joint = if inside.is_empty() || member.is_empty() { "" } else { "/" };
    format!("{inside}{joint}{member}")
}

/// Opens the container at `path` as `opening` says. Returns its members,
/// opening any container nested inside it to reach the members within, each
/// container whole just before its members where `opening` hands them over,
/// or the file itself when it turns out not to be a container or cannot be
/// read as one. Also returns the errors met, each naming its path. `given` is
/// what the walk was given by name of it. The container's bytes are dropped once
/// it has been opened, or, where members share them, with the last of those
/// members.
fn opened(path: &Path, opening: Opening, given: Given<'_>) -> (Vec<Source>, Vec<String>) {
    let (mut sources, mut errors) = (Vec::new(), Vec::new());
    let bytes = match read_bytes(&Source::File(path.to_path_buf())) {
        Ok(bytes) => bytes,
        Err(e) => {
            errors.push(format!("{}: {e}", path.display()));
            return (sources, errors);
        }
    };
    match (opening.open)(&bytes) {
        Some(Ok(opened)) => {
            if opening.whole_first {
                sources.push(Source::File(path.to_path_buf()));
            }
            let outer = Outer { file: path, inside: "", above: &[&bytes], opening, given };
            outer.add_members(opened, &mut sources, &mut errors);
        }
        Some(Err(e)) => {
            errors.push(format!("{}: {e}", path.display()));
            sources.push(Source::File(path.to_path_buf()));
        }
        None => sources.push(Source::File(path.to_path_buf())),
    }
    (sources, errors)
}

/// A container that a walk has opened: the file at `file`, or a member of it at
/// the path `inside`. `above` has the bytes of the file and of every container
/// from it to this one.
struct Outer<'a> {
    file: &'a Path,
    inside: &'a str,
    above: &'a [&'a [u8]],
    opening: Opening,
    given: Given<'a>,
}

impl Outer<'_> {
    /// Adds the members of `opened`, what this container has in it, to `sources`.
    /// A member that is itself a container is replaced by its own members, after
    /// itself whole where the walk hands containers over, unless its bytes equal
    /// one above it, which is a container holding itself and is read once. A member
    /// that could not be read is reported under the file's name.
    fn add_members(&self, opened: crate::archive::Opened, sources: &mut Vec<Source>, errors: &mut Vec<String>) {
        let within = path_in(&self.file.to_string_lossy(), self.inside);
        for e in opened.errors {
            errors.push(format!("{within}/{e}"));
        }
        let has_parts = !crate::archive::has_files(opened.kind);
        for member in opened.members {
            let path = path_in(self.inside, &member.path);
            let shown = path_in(&within, &member.path);
            let named = has_parts && (self.given.is(self.inside) || self.given.is_in(&path));
            let source = |path: String, bytes, fields| Source::Member { container: self.file.to_path_buf(), path, bytes, fields, named };
            let as_text = match self.opening.contents {
                Contents::Text => named,
                Contents::AllText => true,
                Contents::Stored => false,
            };
            if opened.kind == "sqlite" && as_text {
                match crate::rows::texts(&member.bytes) {
                    // The entries of an index are rows of its table, which the
                    // table's text has already.
                    Ok(rows) if rows.of_index && !self.given.is(&path) => {}
                    Ok(rows) => sources.extend(rows.texts.into_iter().map(|(ending, text)| source(format!("{path}{ending}"), text.into(), member.fields.clone()))),
                    Err(e) => errors.push(format!("{shown}: {e}")),
                }
                continue;
            }
            let bytes = member.bytes;
            if !self.above.iter().any(|outer| *outer == &bytes[..]) {
                match (self.opening.open)(&bytes) {
                    Some(Ok(inner)) => {
                        if self.opening.whole_first {
                            sources.push(source(path.clone(), bytes.clone(), member.fields));
                        }
                        let mut above = self.above.to_vec();
                        above.push(&bytes);
                        Outer { inside: &path, above: &above, ..*self }.add_members(inner, sources, errors);
                        continue;
                    }
                    Some(Err(e)) => errors.push(format!("{shown}: {e}")),
                    None => {}
                }
            }
            sources.push(source(path, bytes, member.fields));
        }
    }
}

/// The members `path` names, and the errors met while the container was
/// opened. The longest ancestor of the path that is a file is the container,
/// and the rest is a path inside it, through every container between: one
/// member, as in `app.exe/.text` or `a.tar.gz/dir/file`, or a folder or a
/// container inside it, as in `a.tar.gz/dir`, which names each member under
/// it. The containers are opened as `opening` says. `None` where no ancestor is a
/// file. Where the container has nothing at that path, there are no members, and
/// the first error names the members it has.
fn members_at(path: &Path, opening: Opening) -> Option<(Vec<Source>, Vec<String>)> {
    let mut rest: Vec<String> = Vec::new();
    let mut file = path.to_path_buf();
    while !file.is_file() {
        let name = file.file_name()?.to_string_lossy().into_owned();
        rest.insert(0, name);
        file = file.parent()?.to_path_buf();
        if file.as_os_str().is_empty() {
            return None;
        }
    }
    if rest.is_empty() {
        return None;
    }
    let wanted = rest.join("/");
    let (mut members, mut errors) = (Vec::new(), Vec::new());
    // A MIDI file's tracks are members a path names, though a walk reads
    // the file whole; a track is named by its number or by its track name.
    match head_admits(&file, crate::archive::has_named_members) {
        Ok(true) => (members, errors) = opened(&file, opening, Given::Inside(&wanted)),
        Ok(false) => members.push(Source::File(file.clone())),
        Err(e) => errors.push(format!("{}: {e}", file.display())),
    }
    let folder = format!("{wanted}/");
    let own_name = crate::detect::FieldValue::Text(wanted.clone());
    let (mut names, mut asked, mut by_name) = (Vec::new(), Vec::new(), None);
    for member in members {
        let Source::Member { path, fields, .. } = &member else { continue };
        // What a compressed file decodes to has no path inside it.
        if path.is_empty() {
            continue;
        }
        names.push(path.clone());
        if *path == wanted || path.starts_with(&folder) {
            asked.push(member);
        } else if by_name.is_none() && fields.iter().any(|f| f.name == "name" && f.value == own_name) {
            by_name = Some(member);
        }
    }
    if asked.is_empty() {
        asked.extend(by_name);
    }
    // The members under a member's own path are its files only where it is a
    // container. A model has the members `mesh` and `mesh/writing`, and the
    // path of the first names only that one.
    let is_whole = |one: &Source| matches!(one, Source::Member { path, .. } if *path == wanted);
    let is_container = |one: &Source| matches!(one, Source::Member { bytes, .. } if matches!(crate::archive::open_shared(bytes), Some(Ok(_))));
    if asked.iter().any(is_whole) && !asked.iter().all(is_whole) && !asked.iter().any(|one| is_whole(one) && is_container(one)) {
        asked.retain(is_whole);
    }
    if !asked.is_empty() {
        // An error that names another member of the container is about a file
        // that was not asked for.
        let container = format!("{}/", file.display());
        let own_error = format!("{wanted}: ");
        errors.retain(|e| e.strip_prefix(&container).is_none_or(|inside| inside.starts_with(&folder) || inside.starts_with(&own_error)));
        return Some((asked, errors));
    }
    let listed = if names.is_empty() {
        format!("{} is no container", file.display())
    } else if names.len() <= 8 {
        format!("its members are {}", names.join(", "))
    } else {
        format!("its members are {} and {} more", names[..8].join(", "), names.len() - 8)
    };
    let mut why = format!("{}: no member {wanted}; {listed}", file.display());
    for e in errors {
        why.push_str("; ");
        why.push_str(&e);
    }
    Some((Vec::new(), vec![why]))
}

/// The raw bytes of a source; `crate::encoding::decode` turns them into
/// UTF-8 text once `is_binary` has passed them. A member of an archive gives
/// the bytes it was read with.
///
/// # Errors
///
/// The file cannot be read, or the standard input cannot.
pub fn read_source(src: &Source) -> std::io::Result<Vec<u8>> {
    match src {
        Source::Stdin => {
            let mut buf = Vec::new();
            std::io::stdin().lock().read_to_end(&mut buf)?;
            Ok(buf)
        }
        Source::File(p) => std::fs::read(p),
        Source::Member { bytes, .. } => Ok(bytes.to_vec()),
    }
}

/// The bytes of a source as a reading holds them: in memory where they fit
/// the physical memory available, else copied once, front to back, into a
/// spill file the reading maps, never the file itself, so a file another
/// process changes or cuts short while it is read cannot change the bytes
/// under a token. The standard input is read the same way, and a member of
/// a container gives the bytes it was read with, shared.
///
/// # Errors
///
/// The file or the standard input cannot be read, `TREX_SPILL` holds a
/// value it does not take, or the spill file cannot be made or written.
pub fn read_bytes(src: &Source) -> Result<crate::spill::Bytes, String> {
    let place = crate::spill::Placement::Measured;
    match src {
        Source::Stdin => crate::spill::Bytes::read(std::io::stdin().lock(), None, &place),
        Source::File(path) => read_file(std::fs::File::open(path).map_err(|e| e.to_string())?),
        Source::Member { bytes, .. } => Ok(bytes.clone()),
    }
}

/// The bytes of a file already open, from its current position to its end, held
/// as [`read_bytes`] holds a file it opens: in memory where they fit, else in a
/// spill file. A caller that opened the file to ask about it first reads it with
/// this and opens it once.
///
/// # Errors
///
/// The file cannot be read, `TREX_SPILL` holds a value it does not take, or the
/// spill file cannot be made or written.
pub fn read_file(file: std::fs::File) -> Result<crate::spill::Bytes, String> {
    let len = match file.metadata() {
        Ok(meta) if meta.is_file() => Some(meta.len()),
        // A pipe or a device gives no length.
        Ok(_not_a_file) => None,
        // A file whose metadata cannot be read is read to its end all the same,
        // and a read that fails says why.
        Err(why) => {
            crate::trace::event(format_args!("a file's metadata: {why}; it is read to its end with no length to make room for"));
            None
        }
    };
    crate::spill::Bytes::read(file, len, &crate::spill::Placement::Measured)
}

/// Whether the bytes open with a UTF-16 or UTF-32 byte order mark, which
/// declares them text whatever NULs they hold.
#[must_use]
pub fn has_bom(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xFF, 0xFE])
        || bytes.starts_with(&[0xFE, 0xFF])
        || bytes.starts_with(&[0x00, 0x00, 0xFE, 0xFF])
}

/// Whether the raw bytes hold a NUL and carry no byte order mark, which
/// marks a file binary; BOM-less UTF-16 counts as binary here.
#[must_use]
pub fn is_binary(bytes: &[u8]) -> bool {
    !has_bom(bytes) && bytes.contains(&0)
}

/// Whether the file at `path` is binary as [`is_binary`] reads its bytes,
/// read no further than its first NUL byte.
///
/// # Errors
///
/// The file cannot be opened or read.
pub fn is_binary_file(path: &Path) -> std::io::Result<bool> {
    let mut file = std::fs::File::open(path)?;
    let mut buf = vec![0u8; 64 * 1024];
    // The first four bytes are read before anything is decided, since they
    // hold the byte order mark where there is one.
    let mut head = 0;
    while head < 4 {
        match file.read(&mut buf[head..]) {
            Ok(0) => break,
            Ok(n) => head += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    if has_bom(&buf[..head]) {
        return Ok(false);
    }
    if buf[..head].contains(&0) {
        return Ok(true);
    }
    loop {
        match file.read(&mut buf) {
            Ok(0) => return Ok(false),
            Ok(n) if buf[..n].contains(&0) => return Ok(true),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// The byte offset each line of an input begins at, for turning a match
/// offset into a line and a column.
///
/// An index over a window of a longer input, a head, a tail or a range of
/// it, reports that input's own line numbers and byte offsets: [`within`]
/// gives the window's offset. Its positions stay the window's own, so
/// [`line_of`] and [`line_span`] index the window; only [`line_col`],
/// [`number`] and [`offset`] give the longer input's.
///
/// [`within`]: LineIndex::within
/// [`line_of`]: LineIndex::line_of
/// [`line_span`]: LineIndex::line_span
/// [`line_col`]: LineIndex::line_col
/// [`number`]: LineIndex::number
/// [`offset`]: LineIndex::offset
#[derive(Clone, Debug)]
pub struct LineIndex {
    starts: Vec<usize>,
    len: usize,
    /// The input's offset in a longer one: its first byte's offset;
    /// `None` for a window whose place was not counted, which only a report
    /// printing no offset is built over.
    byte_base: Option<usize>,
    /// How many lines of the longer input come before this one's first;
    /// `None` for a window whose lines ahead were not counted, which only a
    /// report printing no line number is built over.
    line_base: Option<usize>,
    /// The unit [`Self::offsets`] counts in.
    unit: OffsetUnit,
    /// How many of `unit` the longer input holds before this one; `None`
    /// for a window where they were not counted.
    unit_base: Option<usize>,
    /// Where each line begins, counted in `unit` from the input's start;
    /// empty where every byte offset is its own offset in the unit.
    unit_starts: Vec<usize>,
}

impl LineIndex {
    #[must_use]
    pub fn new(input: &[u8]) -> Self {
        let mut starts = vec![0];
        starts.extend(input.iter().enumerate().filter(|&(_, &b)| b == b'\n').map(|(i, _)| i + 1));
        LineIndex {
            starts,
            len: input.len(),
            byte_base: Some(0),
            line_base: Some(0),
            unit: OffsetUnit::Bytes,
            unit_base: Some(0),
            unit_starts: Vec::new(),
        }
    }

    /// This index over a window of a longer input, whose first byte is at
    /// `byte_base` of it after `line_base` of its lines, where each was
    /// counted.
    #[must_use]
    pub fn within(mut self, byte_base: Option<usize>, line_base: Option<usize>) -> Self {
        self.byte_base = byte_base;
        self.line_base = line_base;
        self
    }

    /// This index counting the offsets [`Self::offsets`] gives in `unit`,
    /// the unit of the surface reporting them, with `unit_base` of it in the
    /// longer input ahead of `input`, the text the index was built over,
    /// where they were counted. Counted in bytes, the offsets are placed by
    /// the byte base [`Self::within`] gives.
    #[must_use]
    pub fn counting(mut self, input: &[u8], unit: OffsetUnit, unit_base: Option<usize>) -> Self {
        self.unit = unit;
        self.unit_base = unit_base;
        self.unit_starts = if unit == OffsetUnit::Bytes || input.is_ascii() {
            Vec::new()
        } else {
            let mut from = 0;
            let mut at = 0;
            self.starts
                .iter()
                .map(|&start| {
                    at += unit.count_lossy(&input[from..start]);
                    from = start;
                    at
                })
                .collect()
        };
        self
    }

    /// The offsets of `start..end` of the input in the input it is a window
    /// of, counted in the unit [`Self::counting`] names, bytes where it named
    /// none; `None` where that place was not counted. A byte inside a
    /// character takes the character's offset.
    #[must_use]
    pub fn offsets(&self, input: &[u8], start: usize, end: usize) -> Option<(usize, usize)> {
        if self.unit == OffsetUnit::Bytes {
            return self.byte_base.map(|base| (base + start, base + end));
        }
        let base = self.unit_base?;
        Some((base + self.units_at(input, start), base + self.units_at(input, end)))
    }

    /// Byte offset `at` of the input counted in the index's unit from the
    /// input's start.
    fn units_at(&self, input: &[u8], at: usize) -> usize {
        if self.unit_starts.is_empty() {
            return at;
        }
        let at = crate::encoding::char_start(input, at);
        let line = self.line_of(at);
        self.unit_starts[line] + self.unit.count_lossy(&input[self.starts[line]..at])
    }

    /// The one-based number a report prints for zero-based line `line`.
    ///
    /// # Panics
    ///
    /// The index is over a window whose lines ahead were not counted: a
    /// report that numbers its lines asks for them to be counted, so this is
    /// a report numbering lines it chose not to count.
    #[must_use]
    pub fn number(&self, line: usize) -> usize {
        self.line_base.expect("the lines ahead of a window are counted wherever a report numbers its lines") + line + 1
    }

    /// Offset `at` of this index's input, as an offset of the input it is a
    /// window of.
    ///
    /// # Panics
    ///
    /// The index is over a window whose place was not counted: a report that
    /// prints an offset asks for it to be counted, so this is a report
    /// printing an offset it chose not to count.
    #[must_use]
    pub fn offset(&self, at: usize) -> usize {
        self.byte_base.expect("a window is placed wherever a report prints its offsets") + at
    }

    /// This index's input's offset in the input it is a window of, where that
    /// was counted.
    #[must_use]
    pub fn base(&self) -> Option<usize> {
        self.byte_base
    }

    /// How many lines of the input this index is a window of come before
    /// its own first line, where they were counted.
    #[must_use]
    pub fn lines_before(&self) -> Option<usize> {
        self.line_base
    }

    /// How many lines the input has: an input ending in a newline has an
    /// empty last line that is not counted, and an empty input has none.
    #[must_use]
    pub fn lines(&self) -> usize {
        match self.starts.last() {
            Some(&last) if last == self.len => self.starts.len() - 1,
            _ => self.starts.len(),
        }
    }

    /// The zero-based line that contains an offset.
    #[must_use]
    pub fn line_of(&self, offset: usize) -> usize {
        match self.starts.binary_search(&offset) {
            Ok(i) => i,
            Err(i) => i - 1,
        }
    }

    /// Where a zero-based line begins; the input's end for the line after the
    /// last.
    fn start_of(&self, line: usize) -> usize {
        self.starts.get(line).copied().unwrap_or(self.len)
    }

    /// The byte range of a zero-based line, without its newline.
    #[must_use]
    pub fn line_span(&self, line: usize) -> (usize, usize) {
        let start = self.starts[line];
        let end = match self.starts.get(line + 1) {
            Some(&next) => next - 1,
            None => self.len,
        };
        (start, end)
    }

    /// The one-based line and one-based character column of an offset, the
    /// line numbered as the longer input numbers it where this index is over
    /// a window of one.
    #[must_use]
    pub fn line_col(&self, input: &[u8], offset: usize) -> (usize, usize) {
        let line = self.line_of(offset);
        let start = self.starts[line];
        let col = lossy_chars(&input[start..offset]) + 1;
        (self.number(line), col)
    }
}

/// How many characters `bytes` read as, each invalid sequence one
/// replacement character, as a column counts them.
fn lossy_chars(bytes: &[u8]) -> usize {
    String::from_utf8_lossy(bytes).chars().count()
}

/// The line and column of byte offsets of a text, counted as they are
/// asked: the cursor moves from the offset last asked to the next, forward
/// or back, counting only the bytes between, so a scan's matches in order
/// cost one pass over the text and no table of its lines. Lines and columns
/// count from one, the column in characters, as [`LineIndex::line_col`]
/// gives them.
#[derive(Clone, Debug)]
pub struct LineCursor<'a> {
    text: &'a [u8],
    /// The byte offset last asked, the zero-based line it is on, where that
    /// line begins, and the characters from there to it.
    byte: usize,
    line: usize,
    line_start: usize,
    col: usize,
}

impl<'a> LineCursor<'a> {
    /// A cursor over `text`, from its first byte.
    #[must_use]
    pub fn new(text: &'a [u8]) -> Self {
        LineCursor { text, byte: 0, line: 0, line_start: 0, col: 0 }
    }

    /// The one-based line and one-based character column of byte offset `b`.
    pub fn at(&mut self, b: usize) -> (usize, usize) {
        if b >= self.byte {
            let between = &self.text[self.byte..b];
            match between.iter().rposition(|&c| c == b'\n') {
                Some(last) => {
                    self.line += crate::byte_simd::count_byte(between, b'\n');
                    self.line_start = self.byte + last + 1;
                    self.col = lossy_chars(&self.text[self.line_start..b]);
                }
                None => self.col += lossy_chars(between),
            }
        } else {
            self.line -= crate::byte_simd::count_byte(&self.text[b..self.byte], b'\n');
            self.line_start = self.text[..b].iter().rposition(|&c| c == b'\n').map_or(0, |p| p + 1);
            self.col = lossy_chars(&self.text[self.line_start..b]);
        }
        self.byte = b;
        (self.line + 1, self.col + 1)
    }
}

/// One replacement a rewrite makes: the bytes at `start..end` become
/// `replacement`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub replacement: Vec<u8>,
}

/// How the text a rewrite edited was read from a file's bytes, which is what
/// the offsets of its edits count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadAs {
    /// As [`crate::encoding::decode`] decodes them.
    Decoded,
    /// As that, then read as a string reads UTF-8, each ill-formed part one
    /// U+FFFD, as `String::from_utf8_lossy` reads it.
    Lossy,
    /// As they are, a byte order mark among them, so an edit's offsets are
    /// the file's own.
    Bytes,
}

impl ReadAs {
    /// The text of `raw`, a file's bytes, read this way.
    #[must_use]
    pub fn text(self, raw: &[u8]) -> std::borrow::Cow<'_, [u8]> {
        match self {
            ReadAs::Decoded => crate::encoding::text_of(raw),
            ReadAs::Lossy => {
                let text = crate::encoding::text_of(raw);
                std::borrow::Cow::Owned(String::from_utf8_lossy(&text).into_owned().into_bytes())
            }
            ReadAs::Bytes => std::borrow::Cow::Borrowed(raw),
        }
    }
}

/// The file `raw` once `edits` are written into it: edits of its text as
/// `read` says it was read, in order and none overlapping. Every byte no
/// edit replaces is kept as it was, the byte order mark among them, and each
/// replacement is written in the encoding the file is read in.
#[must_use]
pub fn written(raw: &[u8], edits: &[Edit], read: ReadAs) -> Vec<u8> {
    let (encoding, mark) = match read {
        ReadAs::Bytes => (crate::encoding::Encoding::Utf8, 0),
        ReadAs::Decoded | ReadAs::Lossy => crate::encoding::read_as(raw),
    };
    let units = &raw[mark..];
    let mut places = crate::encoding::Places::new(units, encoding, read == ReadAs::Lossy);
    let mut out = Vec::with_capacity(raw.len());
    out.extend_from_slice(&raw[..mark]);
    let mut kept = 0;
    for e in edits {
        let start = places.latest(e.start);
        out.extend_from_slice(&units[kept..start]);
        out.extend_from_slice(&crate::encoding::encode(&e.replacement, encoding));
        kept = places.earliest(e.end);
    }
    out.extend_from_slice(&units[kept..]);
    out
}

/// The unified diff between an input and the same input with `edits`
/// applied, `context` lines around each change, hunks merged where their
/// context would overlap. A last line without a line ending is marked as
/// `diff` marks one, so `patch` and `git apply` take the diff. Empty where the
/// edits change nothing.
#[must_use]
pub fn unified_diff(path: &str, old: &[u8], edits: &[Edit], context: usize) -> String {
    let index = LineIndex::new(old);
    let edited = edited_lines(old, &index, edits);
    let changes: Vec<ChangedLines<'_>> = edited
        .iter()
        .filter_map(|e| ChangedLines::between(e.first, &old[index.start_of(e.first)..index.start_of(e.until)], &e.new))
        .collect();
    if changes.is_empty() {
        return String::new();
    }
    let mut out = format!("--- {path}\n+++ {path}\n");
    let kept = |out: &mut String, lines: std::ops::Range<usize>| {
        for line in lines {
            push_line(out, ' ', &old[index.start_of(line)..index.start_of(line + 1)]);
        }
    };
    // How many lines the hunks so far take out and put in.
    let (mut gone, mut come) = (0, 0);
    let mut left = changes.as_slice();
    while let [head, ..] = left {
        let more = left.windows(2).take_while(|pair| pair[1].first - pair[0].until() <= 2 * context).count();
        let (hunk, later) = left.split_at(more + 1);
        let from = head.first.saturating_sub(context);
        let until = (hunk[more].until() + context).min(index.lines());
        let was: usize = hunk.iter().map(|change| change.was.len()).sum();
        let is: usize = hunk.iter().map(|change| change.is.len()).sum();
        // A side without lines is placed by the line before it.
        let side = |from: usize, lines: usize| format!("{},{lines}", if lines == 0 { from } else { from + 1 });
        let (old_side, new_side) = (side(from, until - from), side(from + come - gone, until - from + is - was));
        out.push_str(&format!("@@ -{old_side} +{new_side} @@\n"));
        let mut at = from;
        for change in hunk {
            kept(&mut out, at..change.first);
            for line in &change.was {
                push_line(&mut out, '-', line);
            }
            for line in &change.is {
                push_line(&mut out, '+', line);
            }
            at = change.until();
        }
        kept(&mut out, at..until);
        (gone, come) = (gone + was, come + is);
        left = later;
    }
    out
}

/// Whole lines of a text that edits reach, and what the edits make of them.
struct EditedLines {
    /// The first line, counted from zero, and the line after the last.
    first: usize,
    until: usize,
    /// The new text of the lines.
    new: Vec<u8>,
    /// How far the old text is in `new` already.
    read: usize,
}

/// The lines of `old` that `edits` reach, lines beside each other as one run.
fn edited_lines(old: &[u8], index: &LineIndex, edits: &[Edit]) -> Vec<EditedLines> {
    let mut sorted: Vec<&Edit> = edits.iter().collect();
    sorted.sort_by_key(|e| (e.start, e.end));
    let mut runs: Vec<EditedLines> = Vec::new();
    for e in sorted {
        let first = index.line_of(e.start);
        let until = if e.end > e.start { index.line_of(e.end - 1) + 1 } else { (first + 1).min(index.lines()) };
        let mut run = match runs.pop() {
            Some(open) if first <= open.until => open,
            closed => {
                runs.extend(closed);
                EditedLines { first, until, new: Vec::new(), read: index.start_of(first) }
            }
        };
        run.new.extend_from_slice(&old[run.read..e.start]);
        run.new.extend_from_slice(&e.replacement);
        run.read = e.end;
        run.until = run.until.max(until);
        // A line that an edit leaves without its ending goes on in the next.
        let unended = run.new.last().is_some_and(|&b| b != b'\n');
        if unended && run.read == index.start_of(run.until) && run.until < index.lines() {
            run.until += 1;
        }
        runs.push(run);
    }
    for run in &mut runs {
        run.new.extend_from_slice(&old[run.read..index.start_of(run.until)]);
    }
    runs
}

/// Lines that change, each with its line ending.
struct ChangedLines<'a> {
    /// The first of them in the old text, counted from zero.
    first: usize,
    was: Vec<&'a [u8]>,
    is: Vec<&'a [u8]>,
}

impl<'a> ChangedLines<'a> {
    /// What changes where `was`, the lines of the old text from `first` on,
    /// become `is`: neither the lines that both begin with nor those that both
    /// end with. `None` where that is every line.
    fn between(first: usize, was: &'a [u8], is: &'a [u8]) -> Option<Self> {
        let lines = |text: &'a [u8]| -> Vec<&'a [u8]> { text.split_inclusive(|&b| b == b'\n').collect() };
        let (mut was, mut is) = (lines(was), lines(is));
        let beginning = was.iter().zip(&is).take_while(|(was, is)| was == is).count();
        was.drain(..beginning);
        is.drain(..beginning);
        let ending = was.iter().rev().zip(is.iter().rev()).take_while(|(was, is)| was == is).count();
        was.truncate(was.len() - ending);
        is.truncate(is.len() - ending);
        let changed = ChangedLines { first: first + beginning, was, is };
        (!changed.was.is_empty() || !changed.is.is_empty()).then_some(changed)
    }

    /// The line after the last that changes, in the old text.
    fn until(&self) -> usize {
        self.first + self.was.len()
    }
}

/// `line` as a diff has it after `mark`, with the note `diff` puts after a last
/// line without a line ending.
fn push_line(out: &mut String, mark: char, line: &[u8]) {
    let (text, note) = match line.strip_suffix(b"\n") {
        Some(text) => (text, ""),
        None => (line, "\\ No newline at end of file\n"),
    };
    out.push(mark);
    out.push_str(&String::from_utf8_lossy(text));
    out.push('\n');
    out.push_str(note);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_index_places_offsets() {
        let text = b"one\ntwo\n\nfour";
        let idx = LineIndex::new(text);
        assert_eq!(idx.lines(), 4);
        assert_eq!(idx.line_col(text, 0), (1, 1));
        assert_eq!(idx.line_col(text, 3), (1, 4));
        assert_eq!(idx.line_col(text, 4), (2, 1));
        assert_eq!(idx.line_col(text, 8), (3, 1));
        assert_eq!(idx.line_col(text, 10), (4, 2));
        assert_eq!(idx.line_span(1), (4, 7));
        assert_eq!(idx.line_span(3), (9, 13));
        let trailing = LineIndex::new(b"a\nb\n");
        assert_eq!(trailing.lines(), 2);
        assert_eq!(LineIndex::new(b"").lines(), 0);
        assert_eq!(LineIndex::new(b"\n").lines(), 1);
        // A column counts characters, not bytes.
        let accented = "caf\u{E9} x".as_bytes();
        assert_eq!(LineIndex::new(accented).line_col(accented, 6), (1, 6));
    }

    #[test]
    fn an_index_counts_offsets_in_the_surfaces_unit() {
        let text = "\u{E9}\u{1F600} abc\n\u{4E2D} xyz";
        let b = text.as_bytes();
        let (s, e) = (text.find("xyz").expect("xyz"), b.len());
        let bytes = LineIndex::new(b);
        assert_eq!(bytes.offsets(b, s, e), Some((s, e)));
        let points = LineIndex::new(b).counting(b, OffsetUnit::CodePoints, Some(0));
        let ahead = text[..s].chars().count();
        assert_eq!(points.offsets(b, s, e), Some((ahead, ahead + 3)));
        let utf16 = LineIndex::new(b).counting(b, OffsetUnit::Utf16, Some(0));
        let ahead16 = text[..s].encode_utf16().count();
        assert_eq!(utf16.offsets(b, s, e), Some((ahead16, ahead16 + 3)));
        // A window adds the length of the text before it, in each unit.
        let window = LineIndex::new(b).within(Some(100), Some(9)).counting(b, OffsetUnit::Utf16, Some(40));
        assert_eq!(window.offsets(b, s, e), Some((40 + ahead16, 43 + ahead16)));
        assert_eq!(LineIndex::new(b).within(Some(100), Some(9)).offsets(b, s, e), Some((100 + s, 100 + e)));
        // Uncounted, nothing is placed.
        let unplaced = LineIndex::new(b).counting(b, OffsetUnit::CodePoints, None);
        assert_eq!(unplaced.offsets(b, s, e), None);
        // A byte inside a character takes the character's offset.
        let inside = text.find('\u{1F600}').expect("the emoji") + 2;
        assert_eq!(points.offsets(b, inside, inside), Some((1, 1)));
        // Bytes that are no UTF-8 count as the U+FFFD that shows them.
        let latin = b"caf\xE9 \x80\n\xE4\xB8 xyz";
        let s = latin.len() - 3;
        for unit in [OffsetUnit::CodePoints, OffsetUnit::Utf16] {
            let index = LineIndex::new(latin).counting(latin, unit, Some(0));
            assert_eq!(index.offsets(latin, s, latin.len()), Some((9, 12)), "{unit:?}");
        }
    }

    #[test]
    fn a_line_cursor_reads_as_a_line_index_does() {
        let text = "caf\u{E9} one\n\n\u{4E2D}\u{6587} two three\nlast \u{1F600} x";
        let b = text.as_bytes();
        let index = LineIndex::new(b);
        let starts: Vec<usize> = text.char_indices().map(|(i, _)| i).chain([b.len()]).collect();
        let mut forward = LineCursor::new(b);
        for &at in &starts {
            assert_eq!(forward.at(at), index.line_col(b, at), "forward at {at}");
        }
        let mut back = LineCursor::new(b);
        for &at in starts.iter().rev() {
            assert_eq!(back.at(at), index.line_col(b, at), "back at {at}");
        }
        let mut jumping = LineCursor::new(b);
        for &at in &[b.len(), 3, 20, 0, 14, 14, 30] {
            let at = at.min(b.len());
            let at = crate::encoding::char_start(b, at);
            assert_eq!(jumping.at(at), index.line_col(b, at), "jumping to {at}");
        }
    }

    #[test]
    fn a_unified_diff_comes_from_the_edits() {
        let old = b"a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n";
        // `c` becomes `C` and `i` becomes two lines: two hunks under one line
        // of context, one hunk under three.
        let edits = vec![
            Edit { start: 4, end: 5, replacement: b"C".to_vec() },
            Edit { start: 16, end: 17, replacement: b"i1\ni2".to_vec() },
        ];
        let one = unified_diff("f.txt", old, &edits, 1);
        assert_eq!(
            one,
            "--- f.txt\n+++ f.txt\n@@ -2,3 +2,3 @@\n b\n-c\n+C\n d\n@@ -8,3 +8,4 @@\n h\n-i\n+i1\n+i2\n j\n"
        );
        let three = unified_diff("f.txt", old, &edits, 3);
        assert_eq!(
            three,
            "--- f.txt\n+++ f.txt\n@@ -1,10 +1,11 @@\n a\n b\n-c\n+C\n d\n e\n f\n g\n h\n-i\n+i1\n+i2\n j\n"
        );
        assert_eq!(unified_diff("f.txt", old, &[], 3), "");
        let one_edit = |old: &[u8], (start, end): (usize, usize), new: &str| {
            let diff = unified_diff("t", old, &[Edit { start, end, replacement: new.as_bytes().to_vec() }], 0);
            diff.strip_prefix("--- t\n+++ t\n").map(str::to_string)
        };
        let hunk = |text: &str| Some(text.to_string());
        // An edit that puts the same text back changes nothing.
        assert_eq!(one_edit(old, (4, 5), "c"), None);
        // The last line has no line ending.
        assert_eq!(
            one_edit(b"x\ny", (2, 3), "Y"),
            hunk("@@ -2,1 +2,1 @@\n-y\n\\ No newline at end of file\n+Y\n\\ No newline at end of file\n")
        );
        // A line taken out, a line joined to the next, a line put between two,
        // and a line put into an empty input.
        assert_eq!(one_edit(b"one\nfoo\ntwo 2\n", (4, 8), ""), hunk("@@ -2,1 +1,0 @@\n-foo\n"));
        assert_eq!(one_edit(b"one\nfoo\ntwo 2\n", (5, 8), ""), hunk("@@ -2,2 +2,1 @@\n-foo\n-two 2\n+ftwo 2\n"));
        assert_eq!(one_edit(b"one\ntwo\n", (4, 4), "new\n"), hunk("@@ -1,0 +2,1 @@\n+new\n"));
        assert_eq!(one_edit(b"", (0, 0), "new\n"), hunk("@@ -0,0 +1,1 @@\n+new\n"));
    }

    /// `old` with `diff` applied, each line of a hunk read at the place that the
    /// hunk's header gives.
    fn patched(old: &[u8], diff: &str) -> Vec<u8> {
        let lines: Vec<&[u8]> = old.split_inclusive(|&b| b == b'\n').collect();
        let mut new: Vec<&[u8]> = Vec::new();
        let mut taken = 0;
        let mut rest = diff.split_inclusive('\n').skip(2).peekable();
        while let Some(header) = rest.next() {
            let digits = header.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty());
            let numbers: Vec<usize> = digits.map(|n| n.parse().expect("a number")).collect();
            let &[from, mut was, to, mut is] = numbers.as_slice() else { panic!("no header: {header:?}") };
            let from = if was == 0 { from } else { from - 1 };
            new.extend(&lines[taken..from]);
            taken = from;
            assert_eq!(new.len(), if is == 0 { to } else { to - 1 }, "{header:?} places the new side");
            while was + is > 0 {
                let line = rest.next().expect("a header counts its hunk's lines");
                let unended = rest.next_if(|note| *note == "\\ No newline at end of file\n").is_some();
                let text = if unended { line[1..].trim_end_matches('\n') } else { &line[1..] };
                if !line.starts_with('+') {
                    assert_eq!(text.as_bytes(), lines[taken], "{line:?} is the old text's line");
                    taken += 1;
                    was -= 1;
                }
                if !line.starts_with('-') {
                    new.push(text.as_bytes());
                    is -= 1;
                }
            }
        }
        new.extend(&lines[taken..]);
        new.concat()
    }

    /// Whatever the edits, their diff makes the edited text of the old one, with
    /// any number of lines of context.
    #[test]
    fn a_unified_diff_applied_gives_the_edited_text() {
        let mut seed = 7u64;
        let mut draw = |below: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % below
        };
        let parts = ["a", "b\n", "\n", "c\nd", "", "a\n"];
        for _round in 0..4000 {
            let mut text = String::new();
            for _part in 0..draw(9) {
                text.push_str(parts[draw(parts.len())]);
            }
            let (mut edits, mut want, mut read) = (Vec::new(), Vec::new(), 0);
            while draw(4) > 0 {
                let start = read + draw(text.len() - read + 1);
                let end = start + draw((text.len() - start + 1).min(4));
                let replacement = parts[draw(parts.len())].as_bytes().to_vec();
                want.extend_from_slice(&text.as_bytes()[read..start]);
                want.extend_from_slice(&replacement);
                edits.push(Edit { start, end, replacement });
                read = end;
            }
            want.extend_from_slice(&text.as_bytes()[read..]);
            for context in 0..3 {
                let diff = unified_diff("t", text.as_bytes(), &edits, context);
                assert_eq!(patched(text.as_bytes(), &diff), want, "{text:?} with {edits:?} in {context} lines:\n{diff}");
            }
        }
    }

    /// Edits written into a file land in the encoding it is read in and keep
    /// every byte they do not replace: the mark, a lone surrogate, a value
    /// that is no character, the trailing part of a unit, and bytes a string
    /// could not hold.
    #[test]
    fn edits_are_written_into_the_bytes_the_file_holds() {
        use crate::encoding::{decode, read_as};

        // Each run of digits in `text` bracketed.
        fn bracketed(text: &[u8]) -> Vec<Edit> {
            let mut edits = Vec::new();
            let mut i = 0;
            while i < text.len() {
                let run = text[i..].iter().take_while(|b| b.is_ascii_digit()).count();
                if run == 0 {
                    i += 1;
                    continue;
                }
                let mut replacement = b"<".to_vec();
                replacement.extend_from_slice(&text[i..i + run]);
                replacement.push(b'>');
                edits.push(Edit { start: i, end: i + run, replacement });
                i += run;
            }
            edits
        }
        fn applied(text: &[u8], edits: &[Edit]) -> Vec<u8> {
            let mut out = Vec::new();
            let mut at = 0;
            for e in edits {
                out.extend_from_slice(&text[at..e.start]);
                out.extend_from_slice(&e.replacement);
                at = e.end;
            }
            out.extend_from_slice(&text[at..]);
            out
        }
        fn marked(mark: &[u8], body: impl IntoIterator<Item = u8>) -> Vec<u8> {
            mark.iter().copied().chain(body).collect()
        }
        let le16 = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let be16 = |s: &str| s.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<u8>>();
        let le32 = |s: &str| s.chars().flat_map(|c| u32::from(c).to_le_bytes()).collect::<Vec<u8>>();
        let be32 = |s: &str| s.chars().flat_map(|c| u32::from(c).to_be_bytes()).collect::<Vec<u8>>();

        let text = "one 1\nd\u{E9}j\u{E0} 22\n\u{1F600} 333 \u{4E2D}\n";
        let plain = "one 1\ntwo 22\nthree 333\n";
        let files: Vec<Vec<u8>> = vec![
            text.as_bytes().to_vec(),
            marked(&[0xEF, 0xBB, 0xBF], text.bytes()),
            marked(&[0xFF, 0xFE], le16(text)),
            marked(&[0xFE, 0xFF], be16(text)),
            marked(&[0xFF, 0xFE, 0, 0], le32(text)),
            marked(&[0, 0, 0xFE, 0xFF], be32(text)),
            le16(plain),
            be16(plain),
        ];
        for raw in &files {
            let read = decode(raw.clone());
            let edits = bracketed(&read);
            assert_eq!(edits.len(), 3, "{:02X?}", &raw[..4]);
            assert_eq!(written(raw, &[], ReadAs::Decoded), *raw);
            let out = written(raw, &edits, ReadAs::Decoded);
            assert_eq!(read_as(&out), read_as(raw), "{:02X?}", &raw[..4]);
            assert_eq!(decode(out), applied(&read, &edits), "{:02X?}", &raw[..4]);
        }

        // A lone surrogate stays as the unit it is, though it reads as U+FFFD.
        let lone = [&[0xFF, 0xFE][..], &le16("a "), &[0x00, 0xD8], &le16(" 1\n")].concat();
        let out = written(&lone, &bracketed(&decode(lone.clone())), ReadAs::Decoded);
        assert_eq!(out, [&[0xFF, 0xFE][..], &le16("a "), &[0x00, 0xD8], &le16(" <1>\n")].concat());

        // A value that is no character reads as nothing and stays on its side
        // of the edits either side of it.
        let invalid = [0x00, 0x00, 0x11, 0x00];
        let odd = [&[0xFF, 0xFE, 0, 0][..], &le32("a"), &invalid, &le32(" 1\n")].concat();
        let a = vec![Edit { start: 0, end: 1, replacement: b"A".to_vec() }];
        assert_eq!(
            written(&odd, &a, ReadAs::Decoded),
            [&[0xFF, 0xFE, 0, 0][..], &le32("A"), &invalid, &le32(" 1\n")].concat()
        );
        let space = vec![Edit { start: 1, end: 2, replacement: b"_".to_vec() }];
        assert_eq!(
            written(&odd, &space, ReadAs::Decoded),
            [&[0xFF, 0xFE, 0, 0][..], &le32("a"), &invalid, &le32("_1\n")].concat()
        );

        // The trailing part of a unit stays after the last edit.
        let cut = [&[0xFE, 0xFF][..], &be16("x 7"), &[0x41]].concat();
        let out = written(&cut, &bracketed(&decode(cut.clone())), ReadAs::Decoded);
        assert_eq!(out, [&[0xFE, 0xFF][..], &be16("x <7>"), &[0x41]].concat());

        // Bytes that are not UTF-8 stay, whether the edits count them as they
        // are or as the U+FFFD a string holds for each.
        let latin = b"caf\xE9 1\nna\xEFve 22\n".to_vec();
        let want = b"caf\xE9 <1>\nna\xEFve <22>\n".to_vec();
        assert_eq!(written(&latin, &bracketed(&latin), ReadAs::Decoded), want);
        let lossy = String::from_utf8_lossy(&latin).into_owned();
        assert_eq!(written(&latin, &bracketed(lossy.as_bytes()), ReadAs::Lossy), want);
        assert_eq!(written(&latin, &[], ReadAs::Lossy), latin);
    }

    #[test]
    fn binary_is_a_nul_anywhere_outside_a_bom() {
        assert!(!is_binary(b"plain text\n"));
        assert!(is_binary(b"text then \0 later"));
        assert!(is_binary(&[0]));
        assert!(!is_binary(b""));
        assert!(is_binary(b"h\0i\0\n\0"), "BOM-less UTF-16 is binary");
        assert!(!is_binary(&[0xFF, 0xFE, b'h', 0, b'i', 0]), "UTF-16 LE BOM");
        assert!(!is_binary(&[0xFE, 0xFF, 0, b'h', 0, b'i']), "UTF-16 BE BOM");
        assert!(!is_binary(&[0xFF, 0xFE, 0, 0, b'h', 0, 0, 0]), "UTF-32 LE BOM");
        assert!(!is_binary(&[0, 0, 0xFE, 0xFF, 0, 0, 0, b'h']), "UTF-32 BE BOM");
    }

    /// A path that is not there is an error the walk met, not a file.
    ///
    /// Collected as a file it reaches `--files`, which prints the names it
    /// would search without reading them, so the run lists a path that does
    /// not exist and exits zero.
    #[test]
    fn a_path_that_is_not_there_is_an_error_rather_than_a_source() {
        let root = std::env::temp_dir().join(format!("trex/absent-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("the test's directory is made");
        let here = root.join("here.log");
        std::fs::write(&here, "x").expect("the one real file is written");
        let ask = |p: &std::path::Path| {
            collect(&[p.to_string_lossy().into_owned()], &WalkOptions::default())
        };

        let (sources, errors) = ask(&here);
        assert_eq!(sources.len(), 1, "a file that is there is a source");
        assert!(errors.is_empty(), "{errors:?}");

        for absent in [root.join("gone.log"), root.join("gone")] {
            let (sources, errors) = ask(&absent);
            assert!(sources.is_empty(), "{} became a source: {sources:?}", absent.display());
            assert_eq!(errors.len(), 1, "{} reported no error", absent.display());
            assert!(
                errors[0].contains("gone"),
                "the error names the path it is about: {errors:?}"
            );
        }
        std::fs::remove_dir_all(&root).expect("the test's directory is removed");
    }

    #[test]
    fn a_walk_reads_what_ripgrep_reads() {
        let root = std::env::temp_dir().join(format!("trex/walk-{}", std::process::id()));
        let make = |rel: &str, body: &str| {
            let p = root.join(rel);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).expect("the test tree's directories are made");
            }
            std::fs::write(&p, body).expect("the test tree's files are written");
        };
        make("keep.log", "x");
        make("sub/deep.txt", "y");
        make("sub/.hidden", "z");
        make("build/out.o", "\0\0");
        make(".ignore", "build/\n");
        let (plain, errors) = collect(&[root.to_string_lossy().into_owned()], &WalkOptions::default());
        assert!(errors.is_empty(), "{errors:?}");
        let names: Vec<String> = plain
            .iter()
            .map(|s| s.name().replace('\\', "/"))
            .map(|n| n[n.rfind(root.file_name().and_then(|f| f.to_str()).expect("a name")).expect("under root")..].to_string())
            .collect();
        assert!(names.iter().any(|n| n.ends_with("keep.log")), "{names:?}");
        assert!(names.iter().any(|n| n.ends_with("sub/deep.txt")), "{names:?}");
        assert!(!names.iter().any(|n| n.ends_with(".hidden")), "hidden skipped: {names:?}");
        assert!(!names.iter().any(|n| n.ends_with("out.o")), "ignored skipped: {names:?}");
        let (wide, _) = collect(
            &[root.to_string_lossy().into_owned()],
            &WalkOptions { hidden: true, no_ignore: true, ..WalkOptions::default() },
        );
        assert!(wide.iter().any(|s| s.name().ends_with(".hidden")));
        assert!(wide.iter().any(|s| s.name().ends_with("out.o")));
        // A folder written with `/` gives its files with `/` on Windows too.
        let slashed = root.to_string_lossy().replace('\\', "/");
        let (found, _) = collect(std::slice::from_ref(&slashed), &WalkOptions::default());
        let names: Vec<String> = found.iter().map(Source::name).collect();
        assert_eq!(names, [format!("{slashed}/keep.log"), format!("{slashed}/sub/deep.txt")]);
        // A file named directly is read whatever the rules say, and `-` is
        // the standard input.
        let (named, _) = collect(
            &[root.join("build/out.o").to_string_lossy().into_owned(), "-".to_string()],
            &WalkOptions::default(),
        );
        assert_eq!(named.len(), 2);
        assert_eq!(named[1], Source::Stdin);
        std::fs::remove_dir_all(&root).expect("the test tree is removed");
    }

    #[test]
    fn a_file_is_binary_exactly_when_its_bytes_are() {
        let root = std::env::temp_dir().join(format!("trex/binary-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("the test's directory is made");
        // A NUL past the first read, so the check reads on past it.
        let mut late = vec![b'a'; 200_000];
        late.push(0);
        let cases: [(&str, Vec<u8>); 7] = [
            ("empty", Vec::new()),
            ("short", b"ab".to_vec()),
            ("zero", b"\0".to_vec()),
            ("text", b"hello world\n".to_vec()),
            ("late", late),
            ("utf16", vec![0xFF, 0xFE, b'a', 0, b'b', 0]),
            ("utf32", vec![0, 0, 0xFE, 0xFF, 0, 0, 0, b'a']),
        ];
        for (name, bytes) in &cases {
            let p = root.join(name);
            std::fs::write(&p, bytes).expect("the test's file is written");
            assert_eq!(is_binary_file(&p).expect("a readable file"), is_binary(bytes), "{name}");
        }
        assert!(is_binary_file(&root.join("absent")).is_err());
        std::fs::remove_dir_all(&root).expect("the test's directory is removed");
    }

    /// An archive is walked as a directory is: each member an input of its
    /// own, named under the file, as deep as archives nest; `no_open` keeps
    /// the file whole, and `whole_first` hands each archive over whole just
    /// before its members; an archive named outright opens too, and sorts by
    /// its file's time.
    #[test]
    fn an_archive_is_walked_as_a_directory_is() {
        use crate::archive::build::{gzip_of, tar_of, zip_of};
        let tag = format!("archive-{}", std::process::id());
        let root = std::env::temp_dir().join("trex").join(&tag);
        std::fs::create_dir_all(&root).expect("the test's directory is made");
        let inner = zip_of(&[("deep/x.txt", b"inner text", None)]);
        let tar = tar_of(&[("docs/a.txt", b"hello\n"), ("inner.zip", &inner)]);
        std::fs::write(root.join("bundle.tar.gz"), gzip_of(&tar)).expect("the archive is written");
        std::fs::write(root.join("plain.txt"), "plain").expect("the file is written");
        let names = |sources: &[Source]| -> Vec<String> {
            sources
                .iter()
                .map(|s| {
                    let n = s.name().replace('\\', "/");
                    n[n.rfind(&tag).expect("under the root")..].to_string()
                })
                .collect()
        };
        let (sources, errors) = collect(&[root.to_string_lossy().into_owned()], &WalkOptions::default());
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            names(&sources),
            [
                format!("{tag}/bundle.tar.gz/docs/a.txt"),
                format!("{tag}/bundle.tar.gz/inner.zip/deep/x.txt"),
                format!("{tag}/plain.txt"),
            ]
        );
        assert_eq!(read_source(&sources[1]).expect("a member reads"), b"inner text");
        assert_eq!(read_bytes(&sources[1]).expect("a member reads"), b"inner text");
        assert_eq!(read_bytes(&sources[2]).expect("a file reads"), b"plain");
        let whole = WalkOptions { no_open: true, ..WalkOptions::default() };
        let (kept, errors) = collect(&[root.to_string_lossy().into_owned()], &whole);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(names(&kept), [format!("{tag}/bundle.tar.gz"), format!("{tag}/plain.txt")]);
        // A walk that hands each container over whole gives the archive, then
        // its file, then the archive inside it whole and that archive's file.
        let first = WalkOptions { whole_first: true, ..WalkOptions::default() };
        let (listed, errors) = collect(&[root.to_string_lossy().into_owned()], &first);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            names(&listed),
            [
                format!("{tag}/bundle.tar.gz"),
                format!("{tag}/bundle.tar.gz/docs/a.txt"),
                format!("{tag}/bundle.tar.gz/inner.zip"),
                format!("{tag}/bundle.tar.gz/inner.zip/deep/x.txt"),
                format!("{tag}/plain.txt"),
            ]
        );
        assert!(matches!(&listed[0], Source::File(_)), "{listed:?}");
        assert_eq!(read_source(&listed[2]).expect("a member reads"), inner);
        let by_time = WalkOptions { sort: Some(Sort { key: SortKey::Modified, reverse: false }), ..WalkOptions::default() };
        let (named, errors) = collect(&[root.join("bundle.tar.gz").to_string_lossy().into_owned()], &by_time);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(named.len(), 2);
        assert!(matches!(&named[0], Source::Member { path, .. } if path == "docs/a.txt"), "{named:?}");
        // A path naming a member opens the longest ancestor that is a file
        // and walks down to the member; one naming no member of it lists
        // what there is; one under no file at all is the missing file.
        let member = root.join("bundle.tar.gz").join("inner.zip").join("deep").join("x.txt");
        let (one, errors) = collect(&[member.to_string_lossy().into_owned()], &WalkOptions::default());
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(names(&one), [format!("{tag}/bundle.tar.gz/inner.zip/deep/x.txt")]);
        assert_eq!(read_source(&one[0]).expect("a member reads"), b"inner text");
        assert!(one[0].is_at(&member) && !one[0].is_at(member.parent().expect("a folder")), "{one:?}");
        // A path naming a folder inside the archive, or an archive inside it,
        // reads each file under it.
        for (inside, under) in [("docs", "docs/a.txt"), ("inner.zip", "inner.zip/deep/x.txt")] {
            let folder = root.join("bundle.tar.gz").join(inside);
            let (found, errors) = collect(&[folder.to_string_lossy().into_owned()], &WalkOptions::default());
            assert!(errors.is_empty(), "{errors:?}");
            assert_eq!(names(&found), [format!("{tag}/bundle.tar.gz/{under}")]);
            assert!(!found[0].is_at(&folder), "{found:?}");
        }
        let nested = root.join("bundle.tar.gz").join("inner.zip");
        let (listed, errors) = collect(&[nested.to_string_lossy().into_owned()], &first);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(names(&listed), [format!("{tag}/bundle.tar.gz/inner.zip"), format!("{tag}/bundle.tar.gz/inner.zip/deep/x.txt")]);
        let absent = root.join("bundle.tar.gz").join("docs").join("b.txt");
        let (none, errors) = collect(&[absent.to_string_lossy().into_owned()], &WalkOptions::default());
        assert!(none.is_empty());
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("no member docs/b.txt; its members are docs/a.txt, inner.zip/deep/x.txt"), "{errors:?}");
        let missing = root.join("nothing.tar.gz").join("a.txt");
        let (none, errors) = collect(&[missing.to_string_lossy().into_owned()], &WalkOptions::default());
        assert!(none.is_empty() && errors.len() == 1 && !errors[0].contains("no member"), "{errors:?}");
        std::fs::remove_dir_all(&root).expect("the test's directory is removed");
    }

    /// The path of a member names that member alone, also where the path of
    /// another member goes on after it: a model has `mesh` and `mesh/writing`.
    #[test]
    fn a_path_names_its_own_member_and_none_beside_it() {
        let mut stl = vec![b' '; 80];
        stl.extend(1u32.to_le_bytes());
        for at in [0f32, 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 0.] {
            stl.extend(at.to_le_bytes());
        }
        stl.extend([0, 0]);
        let root = std::env::temp_dir().join("trex").join(format!("model-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("the test's directory is made");
        let model = root.join("part.stl");
        std::fs::write(&model, stl).expect("the model is written");
        for whole_first in [false, true] {
            let opts = WalkOptions { whole_first, ..WalkOptions::default() };
            for member in ["mesh", "mesh/writing"] {
                let path = model.join(member);
                let (found, errors) = collect(&[path.to_string_lossy().into_owned()], &opts);
                assert!(errors.is_empty(), "{errors:?}");
                assert!(matches!(&found[..], [one] if one.is_at(&path)), "{member}: {found:?}");
            }
        }
        std::fs::remove_dir_all(&root).expect("the test's directory is removed");
    }

    /// A compressed file is its text, under its own name. The parts of a program and the
    /// tables of a database are named, and the tables are text, where the walk was given
    /// the file or the part. In a folder they are as the file stores them, unless the
    /// walk takes every table as text. A walk for the stored bytes decodes nothing.
    #[test]
    fn what_a_file_has_inside_is_text_where_the_file_was_given_by_name() {
        use crate::archive::build::gzip_of;
        let root = std::env::temp_dir().join("trex").join(format!("contents-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("the test's directory is made");
        let (log, program, database) = (root.join("app.log.gz"), root.join("report.so"), root.join("shop.db"));
        std::fs::write(&log, gzip_of(b"one\ntwo\n")).expect("the log is written");
        std::fs::write(&program, include_bytes!("../tests/documented/libreport.so")).expect("the program is written");
        std::fs::write(&database, include_bytes!("../tests/documented/shop.db")).expect("the database is written");
        let read = |path: &Path, contents: Contents| {
            let (found, errors) = collect(&[path.to_string_lossy().into_owned()], &WalkOptions { contents, ..WalkOptions::default() });
            assert!(errors.is_empty(), "{errors:?}");
            found
        };

        let text = read(&log, Contents::Text);
        assert!(matches!(text.as_slice(), [one] if one.is_at(&log) && one.whole_file() == Some(&log) && !one.is_named_part()), "{text:?}");
        assert_eq!(read_bytes(&text[0]).expect("the text reads"), b"one\ntwo\n");
        let refused = text[0].written_to().expect_err("a compressed file is not written");
        assert_eq!(refused, format!("{}: a compressed file is read, not written", log.display()));
        assert_eq!(read(&log, Contents::Stored), [Source::File(log.clone())]);
        assert_eq!(open_file(&log, &WalkOptions::default()).0, text);

        // Each input's path in its file, whether it is a named part, and whether its
        // bytes are binary.
        let parts = |found: &[Source]| -> Vec<(String, bool, bool)> {
            let parts = found.iter().filter_map(|source| match source {
                Source::Member { path, bytes, .. } if !path.is_empty() => Some((path.clone(), source.is_named_part(), is_binary(bytes))),
                Source::Member { .. } | Source::File(_) | Source::Stdin => None,
            });
            parts.collect()
        };
        let part = |path: &str, named: bool, binary: bool| (path.to_string(), named, binary);
        let tables = |named: bool, binary: bool| ["sqlite_schema", "customers", "orders"].map(|table| part(table, named, binary));
        assert_eq!(parts(&read(&database, Contents::Text)), tables(true, false));
        assert_eq!(parts(&read(&database, Contents::Stored)), tables(true, true));
        let orders = read(&database.join("orders"), Contents::Text);
        assert_eq!(parts(&orders), [part("orders", true, false)]);
        assert_eq!(read(&database, Contents::Text)[2], orders[0]);
        let texts = read(&program.join(".rodata"), Contents::Text);
        assert_eq!(parts(&texts), [part(".rodata", true, true)]);
        let in_folder = |contents: Contents| parts(&read(&root, contents));
        let sections = in_folder(Contents::Text)[..3].to_vec();
        assert!(sections.iter().all(|(_path, named, _binary)| !named), "{sections:?}");
        assert_eq!(in_folder(Contents::Text)[3..], tables(false, true));
        assert_eq!(in_folder(Contents::AllText)[3..], tables(false, false));

        // The one input at a path, for a command that reads one.
        assert_eq!(input_at(&log, Contents::Text), Ok(text[0].clone()));
        assert_eq!(input_at(&log, Contents::Stored), Ok(Source::File(log.clone())));
        assert_eq!(input_at(&database, Contents::Text), Ok(Source::File(database.clone())), "the file itself");
        assert_eq!(input_at(&database.join("orders"), Contents::Text), Ok(orders[0].clone()));
        assert_eq!(input_at(&root, Contents::Text), Err(format!("{}: a folder, not a file", root.display())));
        assert!(input_at(&database.join("nothing"), Contents::Text).is_err_and(|why| why.contains("no member nothing")));

        // Each text of the program's part is a line at its own place.
        let lines = texts[0].by_texts().expect("the part is binary");
        let (stored, lines) = (read_bytes(&texts[0]).expect("reads"), read_bytes(&lines).expect("reads"));
        assert_eq!(stored.len(), lines.len());
        assert!(stored.iter().zip(lines.iter()).all(|(&was, &is)| is == if was == 0 { b'\n' } else { was }));
        assert_eq!(LineIndex::new(&lines).line_col(&lines, 166), (6, 15));
        assert!(orders[0].by_texts().is_none(), "the rows are lines already");
        assert!(read(&root, Contents::Text).iter().all(|source| source.by_texts().is_none()), "nothing there was given by name");
        std::fs::remove_dir_all(&root).expect("the test's directory is removed");
    }

    /// A file, a folder and a place inside a file name an input. A place under nothing
    /// does not.
    #[test]
    fn a_place_inside_a_file_names_an_input() {
        let root = std::env::temp_dir().join("trex").join(format!("named-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("the test's directory is made");
        let file = root.join("release.zip");
        std::fs::write(&file, b"PK").expect("the file is written");
        for path in [root.clone(), file.clone(), file.join("config"), file.join("config").join("app.toml")] {
            assert!(names_an_input(&path), "{}", path.display());
        }
        for path in [root.join("other.zip"), root.join("other.zip").join("config"), PathBuf::from("no such file"), PathBuf::new()] {
            assert!(!names_an_input(&path), "{}", path.display());
        }
        std::fs::remove_dir_all(&root).expect("the test's directory is removed");
    }

    /// The names of the inputs `walk` hands over, in order, and the errors it
    /// returns along the way.
    fn handed(walk: Walk) -> (Vec<String>, Vec<String>) {
        let (mut names, mut errors) = (Vec::new(), Vec::new());
        for found in walk {
            match found {
                Ok(source) => names.push(source.name()),
                Err(e) => errors.push(e),
            }
        }
        (names, errors)
    }

    /// Every input of `paths` and the errors met, made the simple way: a walk
    /// with no sort opens each container where it finds it, and then the
    /// whole list is sorted at once by the sort's key, with the standard
    /// input first. The sort is stable, so inputs with the same key keep the
    /// order they were found in. A sorted walk must hand its inputs over in
    /// this order.
    fn all_at_once(paths: &[String], opts: &WalkOptions) -> (Vec<String>, Vec<String>) {
        let unsorted = WalkOptions { sort: None, ..opts.clone() };
        let (mut all, mut errors) = (Vec::new(), Vec::new());
        for found in Walk::new(paths, &unsorted) {
            match found {
                Ok(source) => all.push(source),
                Err(e) => errors.push(e),
            }
        }
        if let Some(sort) = opts.sort {
            let time = |s: &Source| match s {
                Source::Stdin => None,
                Source::File(p) | Source::Member { container: p, .. } => time_at(p, sort.key).expect("the test's files have times"),
            };
            all.sort_by(|a, b| {
                let order = match sort.key {
                    SortKey::Path => a.name().cmp(&b.name()),
                    _ => time(a).cmp(&time(b)),
                };
                (*b == Source::Stdin).cmp(&(*a == Source::Stdin)).then(if sort.reverse { order.reverse() } else { order })
            });
        }
        (all.into_iter().map(|s| s.name()).collect(), errors)
    }

    /// A walk hands its inputs over in the same order as the whole list
    /// sorted at once, under every sort. The test tree has names that sort
    /// between a container and its members: a file and another archive whose
    /// names are a container's name followed by a character that sorts before
    /// `/`, a broken archive with such a neighbor, a container named twice,
    /// and a member named next to its container. The walk returns the same
    /// errors as the whole list, and no batch holds more than one container's
    /// members.
    #[test]
    fn a_walk_hands_over_its_inputs_in_the_order_of_the_whole_list_sorted_at_once() {
        use crate::archive::build::{tar_of, zip_of};
        let tag = format!("walk-order-{}", std::process::id());
        let root = std::env::temp_dir().join("trex").join(&tag);
        std::fs::create_dir_all(&root).expect("the test's directory is made");
        let files: [(&str, Vec<u8>); 7] = [
            ("a.zip", zip_of(&[("m/1.txt", b"one", None), ("z.txt", b"zed", None)])),
            ("a.zip.txt", b"beside".to_vec()),
            ("a.zip.zip", zip_of(&[("inner.txt", b"inner", None)])),
            ("b.tar", tar_of(&[("x.txt", b"ex")])),
            ("broken.zip", b"PK\x03\x04 is no archive".to_vec()),
            ("broken.zip-notes", b"notes".to_vec()),
            ("plain.txt", b"plain".to_vec()),
        ];
        for (name, bytes) in &files {
            std::fs::write(root.join(name), bytes).expect("the test's file is written");
        }
        let dir = root.to_string_lossy().into_owned();
        let a_zip = root.join("a.zip").to_string_lossy().into_owned();
        let member = root.join("a.zip").join("z.txt").to_string_lossy().into_owned();
        let named = [vec![dir.clone()], vec![dir.clone(), a_zip.clone()], vec![a_zip, member, dir]];
        let sorts = [SortKey::Path, SortKey::Modified]
            .into_iter()
            .flat_map(|key| [false, true].map(|reverse| Some(Sort { key, reverse })));
        for sort in std::iter::once(None).chain(sorts) {
            let opts = WalkOptions { sort, ..WalkOptions::default() };
            for paths in &named {
                let (walked, mut errors) = handed(Walk::new(paths, &opts));
                let (sorted, mut expected) = all_at_once(paths, &opts);
                assert_eq!(walked, sorted, "{paths:?} under {sort:?}");
                errors.sort();
                expected.sort();
                assert_eq!(errors, expected, "{paths:?} under {sort:?}");
                assert_eq!(errors.len(), 1, "the broken archive's error is reported once: {errors:?}");
                let mut walk = Walk::new(paths, &opts);
                let mut batched = Vec::new();
                while let Some(batch) = walk.next_batch() {
                    let mut containers: Vec<PathBuf> = Vec::new();
                    for found in batch {
                        match found {
                            Ok(Source::Member { container, .. }) => containers.push(container),
                            Ok(Source::File(_) | Source::Stdin) => {}
                            Err(e) => batched.push(e),
                        }
                    }
                    containers.dedup();
                    assert!(containers.len() <= 1, "a batch holds one container's members at most: {containers:?}");
                }
                batched.sort();
                assert_eq!(batched, errors, "the batches hold the walk's errors");
            }
        }
        std::fs::remove_dir_all(&root).expect("the test's directory is removed");
    }

    /// `several` looks ahead as far as the second input, opening a container
    /// to count its members, and the inputs it looked at are still handed
    /// over in order. `keeping` drops the inputs its filter rejects, and
    /// `has_stdin` applies the filter to the standard input only once. The
    /// errors met while finding the inputs come before any input. A broken
    /// archive's error comes when the walk opens it, just before the archive
    /// file itself.
    #[test]
    fn a_walk_looks_ahead_for_a_second_input_and_keeps_what_its_filter_keeps() {
        use crate::archive::build::zip_of;
        let tag = format!("walk-ahead-{}", std::process::id());
        let root = std::env::temp_dir().join("trex").join(&tag);
        std::fs::create_dir_all(&root).expect("the test's directory is made");
        std::fs::write(root.join("one.zip"), zip_of(&[("only.txt", b"only", None)])).expect("written");
        std::fs::write(root.join("two.zip"), zip_of(&[("a.txt", b"a", None), ("b.txt", b"b", None)])).expect("written");
        std::fs::write(root.join("broken.zip"), b"PK\x03\x04 is no archive").expect("written");
        let path = |name: &str| root.join(name).to_string_lossy().into_owned();
        let mut alone = Walk::new(&[path("one.zip"), path("missing.txt")], &WalkOptions::default());
        let found = alone.errors_found();
        assert!(found.len() == 1 && found[0].contains("missing.txt"), "{found:?}");
        assert!(!alone.several(), "one container with one member is one input");
        assert_eq!(handed(alone), (vec![format!("{}/only.txt", path("one.zip"))], Vec::new()));
        let mut both = Walk::new(&[path("one.zip"), path("two.zip")], &WalkOptions::default());
        assert!(both.several());
        let (names, errors) = handed(both);
        assert_eq!(names, [format!("{}/only.txt", path("one.zip")), format!("{}/a.txt", path("two.zip")), format!("{}/b.txt", path("two.zip"))]);
        assert!(errors.is_empty(), "{errors:?}");
        let mut kept = Walk::new(&[path("one.zip"), path("two.zip")], &WalkOptions::default()).keeping(|s| !s.name().ends_with("a.txt"));
        assert!(kept.several());
        let (names, errors) = handed(kept);
        assert_eq!((names.len(), errors.len()), (2, 0), "the filter drops the member it rejects: {names:?}");
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = std::sync::Arc::clone(&calls);
        let mut stdin = Walk::new(&["-".to_string()], &WalkOptions::default()).keeping(move |s| {
            counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            *s == Source::Stdin
        });
        assert!(stdin.has_stdin());
        assert_eq!(stdin.next().expect("the standard input").expect("a source"), Source::Stdin);
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1, "the filter is applied to the standard input once");
        let mut broken = Walk::new(&[path("broken.zip")], &WalkOptions::default());
        let error = broken.next().expect("the archive's error first").expect_err("an error");
        assert!(error.contains("broken.zip"), "{error}");
        let file = broken.next().expect("then the file itself").expect("a source");
        assert_eq!(file, Source::File(root.join("broken.zip")));
        assert!(broken.next().is_none());
        std::fs::remove_dir_all(&root).expect("the test's directory is removed");
    }

    /// A member the archive cannot give is reported under the file and the
    /// rest are read; an archive that cannot be read as one is reported and
    /// kept as a file; a member whose bytes equal an archive above it is read
    /// once, as bytes, where any other archive is opened.
    #[test]
    fn an_archive_reports_what_it_cannot_give_and_one_holding_itself_is_read_once() {
        use crate::archive::build::{tar_of, zip_of};
        let tag = format!("members-{}", std::process::id());
        let root = std::env::temp_dir().join("trex").join(&tag);
        std::fs::create_dir_all(&root).expect("the test's directory is made");
        let mut wrong = zip_of(&[("x/y.txt", b"stored text", None), ("z.txt", b"ok", None)]);
        wrong[30 + 7] ^= 1;
        std::fs::write(root.join("wrong.zip"), &wrong).expect("the archive is written");
        let mut cut = tar_of(&[("a.txt", b"hello")]);
        cut.truncate(515);
        std::fs::write(root.join("cut.tar"), &cut).expect("the archive is written");
        let (sources, errors) = collect(&[root.to_string_lossy().into_owned()], &WalkOptions::default());
        let under: Vec<String> = sources
            .iter()
            .map(|s| {
                let n = s.name().replace('\\', "/");
                n[n.rfind(&tag).expect("under the root") + tag.len() + 1..].to_string()
            })
            .collect();
        assert_eq!(under, ["cut.tar", "wrong.zip/z.txt"]);
        let errors: Vec<String> = errors.iter().map(|e| e.replace('\\', "/")).collect();
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors[0].ends_with("cut.tar: an entry cut short at 0"), "{errors:?}");
        assert!(errors[1].ends_with("wrong.zip/x/y.txt: a CRC-32 the bytes do not match"), "{errors:?}");
        std::fs::remove_dir_all(&root).expect("the test's directory is removed");

        let inner = zip_of(&[("deep/x.txt", b"inner text", None)]);
        let tar = tar_of(&[("inner.zip", &inner)]);
        let members = |above: &[&[u8]]| {
            let (mut sources, mut errors) = (Vec::new(), Vec::new());
            let opening = WalkOptions::default().opening();
            let outer = Outer { file: Path::new("t.tar"), inside: "", above, opening, given: Given::File };
            outer.add_members(crate::archive::tar(&tar).expect("reads"), &mut sources, &mut errors);
            assert!(errors.is_empty(), "{errors:?}");
            sources
        };
        let opened = members(&[&tar]);
        assert_eq!(opened.len(), 1);
        assert!(matches!(&opened[0], Source::Member { path, .. } if path == "inner.zip/deep/x.txt"), "{opened:?}");
        let once = members(&[&tar, &inner]);
        assert_eq!(once.len(), 1);
        assert!(
            matches!(&once[0], Source::Member { path, bytes, .. } if path == "inner.zip" && bytes[..] == inner[..]),
            "{once:?}"
        );
    }
}

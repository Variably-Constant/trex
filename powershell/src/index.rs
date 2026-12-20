//! A tree's index: one small summary per file, the token kinds its lex made,
//! a filter over its words and the ranges its numbers and timestamps span,
//! written at the tree's root so a later scan opens only the files that can
//! match. It is an optimization only: a file the index has not seen, or one
//! that changed since, is scanned, so an index that is stale or absent costs
//! time and never a match.

use pwrs::prelude::*;

use crate::common::arg_err;
use crate::matching::{next_file, walk_of};

/// What is in a tree's index.
#[psclass(name = "Trex.IndexInfo")]
#[derive(Clone, Default)]
pub struct TrexIndexInfo {
    /// The tree the index covers.
    pub root: String,
    /// The index file, at the tree's root.
    pub path: String,
    /// How many files it covers.
    pub files: i64,
}

impl TrexIndexInfo {
    fn of(root: &std::path::Path, index: &trex::index::Index) -> Self {
        TrexIndexInfo {
            root: root.display().to_string(),
            path: root.join(trex::index::INDEX_FILE).display().to_string(),
            files: index.len() as i64,
        }
    }
}

/// The directories `paths` name, each once, refusing a path that is not a
/// directory, since an index covers a tree.
fn trees(ps: &Pipeline<'_>, paths: &[String]) -> PsResult<Vec<std::path::PathBuf>> {
    let mut out = Vec::new();
    for given in paths {
        for resolved in ps.resolve_path(given, false)? {
            let dir = std::path::PathBuf::from(&resolved);
            if !dir.is_dir() {
                return Err(arg_err("TrexIndexTree", format!("{resolved} is not a directory; an index covers a tree")));
            }
            if !out.contains(&dir) {
                out.push(dir);
            }
        }
    }
    Ok(out)
}

/// Writes the index of each tree named at its root, so every later scan of
/// the tree opens only the files that can match.
///
/// The tree is walked as a scan walks it, with .gitignore and .ignore rules
/// applied and hidden files skipped unless asked for. Select-TrexMatch reads
/// the index of each directory it scans without being asked, and -Index
/// writes one while it scans. -AsJob confirms each index first and then
/// writes them all in one job that Get-Job, Wait-Job, Receive-Job and
/// Stop-Job work on, and the command returns the job when its input ends.
///
/// # Examples
/// New-TrexIndex ./logs
/// New-TrexIndex ./src -Include '*.rs'
/// New-TrexIndex ./logs -AsJob | Wait-Job | Receive-Job
#[cmdlet(verb = "New", noun = "TrexIndex", alias = "New-TxIndex", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/matching/#new-trexindex", supports_should_process, as_job, output = ["Trex.IndexInfo"])]
#[derive(Default)]
pub struct NewTrexIndex {
    /// The trees to index; wildcards expand.
    #[param(mandatory, position = 0, value_from_pipeline, supports_wildcards)]
    pub path: Vec<String>,
    /// Indexes hidden files and directories a walk would skip.
    #[param]
    pub hidden: bool,
    /// Indexes files an ignore rule excludes.
    #[param]
    pub no_ignore: bool,
    /// Indexes a walked file only when a glob matches it, or drops it for a
    /// glob that starts with `!`.
    #[param]
    pub include: Vec<String>,
    /// Whether -AsJob was given, read once before input arrives.
    in_job: bool,
    /// The trees confirmed for the job -AsJob starts once input ends.
    confirmed: Vec<std::path::PathBuf>,
}

impl NewTrexIndex {
    /// The walk's options: an index covers the files of a tree, so an
    /// archive stays one file.
    fn options(&self) -> PsResult<trex::files::WalkOptions> {
        let opts = trex::files::WalkOptions {
            hidden: self.hidden,
            no_ignore: self.no_ignore,
            no_open: true,
            globs: self.include.clone(),
            ..trex::files::WalkOptions::default()
        };
        opts.check().map_err(|e| arg_err("TrexWalk", e))?;
        Ok(opts)
    }
}

/// Walks the tree `dir`, writes its index at its root and writes to `out`
/// what is in the index: the work of New-TrexIndex for one tree, which runs
/// on the pipeline's thread or on a job's.
fn index_tree(out: &impl Streams, dir: &std::path::Path, opts: &trex::files::WalkOptions) -> PsResult<()> {
    let shown = dir.display().to_string();
    let mut inputs = walk_of(out, std::slice::from_ref(&shown), opts)?;
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    while let Some(source) = next_file(out, &mut inputs)? {
        match source {
            trex::files::Source::File(p) => files.push(p),
            trex::files::Source::Stdin | trex::files::Source::Member { .. } => {}
        }
    }
    let index = trex::index::Index::build(dir, &files);
    index.save(dir).map_err(|e| crate::common::write_err("TrexIndexWrite", &dir.join(trex::index::INDEX_FILE).display().to_string(), &e))?;
    out.write(TrexIndexInfo::of(dir, &index))
}

impl Cmdlet for NewTrexIndex {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        self.in_job = ps.as_job()?;
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let opts = self.options()?;
        for dir in trees(ps, &self.path)? {
            // Asked here before the tree is walked: only the pipeline's
            // thread can ask, and a job's cannot.
            if !ps.should_process(&dir.join(trex::index::INDEX_FILE).display().to_string(), "Write the index")? {
                continue;
            }
            if self.in_job {
                self.confirmed.push(dir);
            } else {
                index_tree(ps, &dir, &opts)?;
            }
        }
        Ok(())
    }

    fn end(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        if !self.in_job || self.confirmed.is_empty() {
            return Ok(());
        }
        let (trees, opts) = (std::mem::take(&mut self.confirmed), self.options()?);
        let job = ps.start_job(Some("TrexIndex"), move |job| {
            for dir in &trees {
                if job.stopping() {
                    return Ok(());
                }
                index_tree(job, dir, &opts)?;
            }
            Ok(())
        })?;
        ps.write_object(&job)
    }
}

/// Writes what is in the index at each tree's root.
///
/// # Examples
/// Get-TrexIndex ./logs
#[cmdlet(verb = "Get", noun = "TrexIndex", alias = "Get-TxIndex", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/matching/#get-trexindex", output = ["Trex.IndexInfo"])]
#[derive(Default)]
pub struct GetTrexIndex {
    /// The trees whose index to read; wildcards expand.
    #[param(mandatory, position = 0, value_from_pipeline, supports_wildcards)]
    pub path: Vec<String>,
}

impl Cmdlet for GetTrexIndex {
    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        for dir in trees(ps, &self.path)? {
            match trex::index::Index::load(&dir) {
                Some(index) => ps.write(TrexIndexInfo::of(&dir, &index))?,
                None => ps.write_error(&crate::common::going_on(arg_err(
                    "TrexNoIndex",
                    format!("{} holds no index this trex wrote", dir.display()),
                )))?,
            }
        }
        Ok(())
    }
}

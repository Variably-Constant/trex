//! `scan --rules`: the rules of pattern files scanned over the inputs through
//! [`trex::rule_scan`], every finding reported under its rule with the
//! message rendered from the match, its severity and its fix: as
//! compiler-style lines, JSON, one SARIF document or GitHub workflow
//! annotations, or with the fixes applied through the rewrite review.

use std::path::Path;
use std::process::ExitCode;

use trex::files::{LineIndex, Source, Walk, WalkOptions};
use trex::rule_scan::{Finding, Found, Place, RuleScan, declare_rule_files};

use crate::cli_files::{Editing, FILE_NS, across_cores, edit_sources, review_sources};
use crate::cli_window::{Part, Restrict, Windowing, read_part_to_search};

/// What `scan --rules` was asked.
pub(crate) struct RulesRun<'a> {
    /// The declarations `--lib` and `--shape` made, which the rule files
    /// add to.
    pub shapes: trex::ShapeSet,
    /// The `--rules` arguments: pattern files, and directories of them.
    pub rules: &'a [String],
    pub paths: Vec<String>,
    pub text: Option<Vec<u8>>,
    pub walk: WalkOptions,
    pub json: bool,
    pub sarif: bool,
    pub github: bool,
    pub format: Option<String>,
    /// `--longest-end`: each finding reports its match's longest end.
    pub longest_end: bool,
    pub count: bool,
    pub files_with_matches: bool,
    pub files_without_match: bool,
    pub max_count: Option<usize>,
    /// `--keep-count`: a followed file truncated, replaced or removed keeps
    /// its `-m` count rather than starting it again.
    pub keep_count: bool,
    pub require_match: bool,
    pub binary: bool,
    /// How an input is read: as the bytes it is under `--bytes`, and decoded
    /// otherwise.
    pub read: trex::files::ReadAs,
    pub fix: bool,
    pub dry_run: bool,
    pub interactive: bool,
    /// The lines of context a dry run's diff shows around each fix.
    pub context: usize,
    pub painter: trex::paint::Painter,
    /// `--head`, `--tail`, `--lines` and `--follow`: the part of each input
    /// scanned, and whether each file is followed as it grows.
    pub windowing: Windowing,
    /// What the window counts.
    pub unit: trex::records::RecordUnit,
}

/// What one input came to.
enum Outcome {
    Pending,
    Binary,
    Failed(String),
    Scanned(Found),
}

/// Which report the findings print as.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Human,
    Json,
    Sarif,
    Github,
    Format,
    Count,
    FilesWith,
    FilesWithout,
}

pub(crate) fn run(mut run: RulesRun<'_>) -> ExitCode {
    if let Err(e) = declare_rule_files(&mut run.shapes, run.rules) {
        crate::out::say!("trex: {e}");
        return ExitCode::FAILURE;
    }
    if run.shapes.rules().is_empty() {
        crate::out::say!("trex scan: {} holds no rule", run.rules.join(", "));
        return ExitCode::FAILURE;
    }
    let mut scan = match RuleScan::new(run.shapes.clone()) {
        Ok(s) => s,
        Err(e) => {
            crate::out::say!("trex: {e}");
            return ExitCode::FAILURE;
        }
    };
    let template = match &run.format {
        Some(src) => match trex::Template::parse_report(src, &scan.capture_names()) {
            Ok(t) => Some(t),
            Err(e) => {
                crate::out::say!("trex: --format error at byte {}: {}", e.pos, e.msg);
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };
    let reports_longest = run.longest_end || template.as_ref().is_some_and(trex::Template::reads_longest);
    if run.windowing.follow && (reports_longest || scan.reads_longest()) {
        crate::out::say!(
            "trex scan: a followed file never ends, so no match's longest end is ever known; --follow takes no --longest-end, and no ${{longest_end}} or ${{0:longest}} in a --format, a message or a fix"
        );
        return ExitCode::FAILURE;
    }
    if reports_longest {
        scan = scan.with_longest_ends();
    }
    let form = if run.json {
        Form::Json
    } else if run.sarif {
        Form::Sarif
    } else if run.github {
        Form::Github
    } else if template.is_some() {
        Form::Format
    } else if run.count {
        Form::Count
    } else if run.files_with_matches {
        Form::FilesWith
    } else if run.files_without_match {
        Form::FilesWithout
    } else {
        Form::Human
    };
    let report = Report {
        scan: &scan,
        form,
        template: template.as_ref(),
        painter: &run.painter,
        longest_end: run.longest_end,
    };

    // An inline string is one input with no name; a window cuts it as it
    // cuts a file.
    if let Some(text) = &run.text {
        if !run.paths.is_empty() {
            return crate::text_and_path("scan");
        }
        if run.fix {
            crate::out::say!("trex scan: --fix writes files and takes no --text");
            return ExitCode::FAILURE;
        }
        if run.files_with_matches || run.files_without_match {
            crate::out::say!("trex scan: -l and -L name files and take no --text");
            return ExitCode::FAILURE;
        }
        if run.windowing.follow {
            crate::out::say!("trex scan: --follow follows files by name and takes no --text");
            return ExitCode::FAILURE;
        }
        let part = match Part::of_text(text.clone(), run.windowing.select, &run.unit) {
            Ok(part) => part,
            Err(e) => {
                crate::out::say!("trex: --text: {e}");
                return ExitCode::FAILURE;
            }
        };
        let findings = match scan.findings(None, &part.text, &part.index(), run.max_count) {
            Ok(findings) => findings,
            Err(e) => {
                crate::out::say!("trex: --text: {e}");
                return ExitCode::FAILURE;
            }
        };
        let found = vec![found_of(None, part, findings)];
        let mut printed = Printed::default();
        report.print(&found, false, &mut printed);
        let (total, errors) = report.finish(printed);
        return exit(false, total, errors, run.require_match);
    }

    let a_directory = run.paths.iter().any(|p| Path::new(p).is_dir());
    // With no path named, the input is the standard input. Each input is
    // scanned when the walk hands it over, and a container's members are
    // dropped before the next container is opened.
    let named = if run.paths.is_empty() { vec!["-".to_string()] } else { run.paths.clone() };
    let mut inputs = Walk::new(&named, &run.walk);
    let walk_errors = inputs.errors_found();
    for e in &walk_errors {
        crate::out::say!("trex: {e}");
    }
    let mut failed = !walk_errors.is_empty();

    if run.fix {
        if inputs.has_stdin() {
            crate::out::say!("trex scan: --fix writes files and cannot write the standard input");
            return ExitCode::FAILURE;
        }
        let edits_of = |src: &Source, piece: crate::cli_window::Piece<'_>| {
            let name = src.name();
            let (edits, skipped) = scan.fix_edits(&name, piece.text, &piece.index())?;
            for s in skipped {
                crate::out::say!(
                    "trex: {name}:{}:{}: the fix of {} overlaps an earlier fix; skipped",
                    s.line,
                    s.col,
                    scan.rules()[s.rule].name
                );
            }
            Ok(edits)
        };
        let how = Editing {
            failed,
            a_directory,
            binary: run.binary,
            read: run.read,
            command: "scan",
            verb: "fixes",
            dry_run: run.dry_run,
            require_match: run.require_match,
            context: run.context,
            restrict: Restrict::of(&run.windowing, &run.unit),
        };
        return if run.interactive {
            // A rule's review explains nothing under a fix: what a rule's
            // finding means is its own message, which the report already
            // prints, rather than the axes its pattern read.
            review_sources(inputs, how, None, false, edits_of)
        } else {
            // A rule's fixes carry nothing from one input to the next, so the
            // order the cores finish in is not visible in what they write.
            edit_sources(inputs, how, edits_of)
        };
    }

    // Every report here but the counts and the file lists places a finding
    // on its line and at its offsets, as does a message writing either,
    // which a tail's lines and bytes ahead of it are counted for, and a
    // follow continues the tail's offsets.
    let places = !matches!(form, Form::Count | Form::FilesWith | Form::FilesWithout);
    let numbers = places || scan.messages_read_place();
    let offsets = places || run.windowing.follow || scan.messages_read_offsets();
    let undecoded = run.read == trex::files::ReadAs::Bytes;
    let asked =
        trex::window::Asked { numbers, offsets, binary: run.binary, units: false, undecoded, growing: run.windowing.follow };
    if run.windowing.follow {
        if inputs.has_stdin() {
            crate::out::say!(
                "trex scan: --follow follows files by name, and the standard input is read as it arrives already; name the file"
            );
            return ExitCode::FAILURE;
        }
        let prefixed = a_directory || inputs.several();
        return crate::cli_follow::follow_rules(inputs, &run, &report, asked, prefixed, failed);
    }
    let prefixed = a_directory || inputs.several();
    let mut printed = Printed::default();
    // The inputs are scanned across the cores one batch at a time. A batch is
    // what the walk hands over before it opens another container. Each
    // batch's findings are printed, and its inputs dropped, before the next
    // batch is scanned.
    while let Some(batch) = inputs.next_batch() {
        let mut sources: Vec<Source> = Vec::with_capacity(batch.len());
        for found in batch {
            match found {
                Ok(source) => sources.push(source),
                Err(e) => {
                    crate::out::say!("trex: {e}");
                    failed = true;
                }
            }
        }
        let mut outcomes: Vec<Outcome> = sources.iter().map(|_| Outcome::Pending).collect();
        across_cores(&mut outcomes, FILE_NS, |k, slot| {
            let src = &sources[k];
            let part = match read_part_to_search(src, run.windowing.select, &run.unit, asked) {
                Ok(part) => part,
                Err(e) => {
                    *slot = Outcome::Failed(format!("cannot read {}: {e}", src.name()));
                    return;
                }
            };
            if !run.binary && part.binary {
                *slot = Outcome::Binary;
                return;
            }
            let name = src.name();
            match scan.findings(Some(&name), &part.text, &part.index(), run.max_count) {
                Ok(findings) => *slot = Outcome::Scanned(found_of(Some(name), part, findings)),
                Err(e) => *slot = Outcome::Failed(format!("{name}: {e}")),
            }
        });
        let mut found: Vec<Found> = Vec::new();
        for (src, outcome) in sources.iter().zip(outcomes) {
            match outcome {
                Outcome::Pending => {}
                // A file named directly is refused when it holds a NUL byte,
                // as a scan refuses it. A file found by walking a directory
                // is skipped silently.
                Outcome::Binary => {
                    if !a_directory {
                        crate::out::say!("trex: {} holds a NUL byte and is binary; --binary scans it", src.name());
                        failed = true;
                    }
                }
                Outcome::Failed(e) => {
                    crate::out::say!("trex: {e}");
                    failed = true;
                }
                Outcome::Scanned(one) => found.push(one),
            }
        }
        report.print(&found, prefixed, &mut printed);
    }
    let (total, errors) = report.finish(printed);
    exit(failed, total, errors, run.require_match)
}

/// One input's findings as the report reads them: its name, the part a
/// window took of it and that part's offset, and the findings over it.
fn found_of(name: Option<String>, part: Part, findings: Vec<Finding>) -> Found {
    Found { name, input: part.text, byte_base: part.byte_base, line_base: part.line_base, findings }
}

/// The exit status: failure where an input could not be read, where a
/// finding is an error, or where `--require-match` found nothing.
fn exit(failed: bool, total: usize, errors: usize, require_match: bool) -> ExitCode {
    if failed || errors > 0 || (require_match && total == 0) { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

/// How the findings print.
pub(crate) struct Report<'a> {
    pub(crate) scan: &'a RuleScan,
    form: Form,
    template: Option<&'a trex::Template>,
    painter: &'a trex::paint::Painter,
    /// `--longest-end`: each finding's line writes its match's longest end.
    longest_end: bool,
}

/// What a report has printed so far, one batch of inputs at a time: the
/// count of findings and of errors among them, and the JSON objects and
/// SARIF results that go into its single document once the last batch is
/// printed.
#[derive(Default)]
pub(crate) struct Printed {
    total: usize,
    errors: usize,
    objects: Vec<String>,
    results: Vec<trex::rule_scan::SarifResult>,
}

impl Report<'_> {
    /// Prints one batch of inputs' findings in the report's form, and adds
    /// the counts of findings and of errors to `printed`. The JSON objects
    /// and SARIF results of each batch are kept in `printed` until
    /// [`Self::finish`] writes them. A count names its input when the scan
    /// reads several inputs.
    fn print(&self, found: &[Found], prefixed: bool, printed: &mut Printed) {
        let (total, errors) = self.print_findings(found, prefixed, &mut |object| printed.objects.push(object));
        printed.total += total;
        printed.errors += errors;
        if matches!(self.form, Form::Sarif) {
            printed.results.extend(self.scan.sarif_results(found));
        }
    }

    /// Writes what the report writes once every input has been printed: the
    /// JSON array, the SARIF document, or the line saying there was no
    /// finding. Returns the count of findings and of errors among them.
    fn finish(&self, printed: Printed) -> (usize, usize) {
        match self.form {
            Form::Json => crate::out::line(&format!("[{}]", printed.objects.join(","))),
            Form::Sarif => crate::out::line(&self.scan.sarif_of(&printed.results)),
            Form::Human if printed.total == 0 => crate::out::line("no finding"),
            _ => {}
        }
        (printed.total, printed.errors)
    }

    /// Prints the findings of `found` in the report's form, each line as
    /// soon as it is made, and returns the count of findings and of errors
    /// among them. Each JSON object goes to `json`: [`Self::print`] gathers
    /// them into one array, and a followed file prints them one line at a
    /// time as its findings become final. A SARIF document, and the line
    /// saying there were no findings, are written once, by [`Self::finish`].
    pub(crate) fn print_findings(
        &self,
        found: &[Found],
        prefixed: bool,
        json: &mut dyn FnMut(String),
    ) -> (usize, usize) {
        use trex::paint::Role;
        let rules = self.scan.rules();
        let mut total = 0usize;
        let mut errors = 0usize;
        for one in found {
            let Found { name, input, findings, .. } = one;
            total += findings.len();
            errors += findings.iter().filter(|f| rules[f.rule].severity == trex::Severity::Error).count();
            let index = one.index();
            let name = name.as_deref();
            match self.form {
                Form::Count => match name {
                    Some(n) if prefixed => crate::out::line(&format!(
                        "{}{}{}",
                        self.painter.paint(Role::Path, n),
                        self.painter.paint(Role::Separator, ":"),
                        findings.len()
                    )),
                    _ => crate::out::line(&findings.len().to_string()),
                },
                Form::FilesWith => {
                    if let Some(n) = name
                        && !findings.is_empty()
                    {
                        crate::out::line(&self.painter.paint(Role::Path, n));
                    }
                }
                Form::FilesWithout => {
                    if let Some(n) = name
                        && findings.is_empty()
                    {
                        crate::out::line(&self.painter.paint(Role::Path, n));
                    }
                }
                Form::Json => {
                    for f in findings {
                        json(self.scan.finding_json(name, input, &index, f));
                    }
                }
                Form::Sarif => {}
                Form::Github => {
                    for f in findings {
                        crate::out::line(&self.scan.github_line(name, input, &index, f));
                    }
                }
                Form::Format => {
                    let Some(template) = self.template else {
                        continue;
                    };
                    for f in findings {
                        let rule = &rules[f.rule];
                        let place = Place::of(&index, input, f.start, f.end);
                        let at = trex::ReportAt {
                            path: name.unwrap_or(""),
                            line: place.line,
                            col: place.col,
                            offsets: index.offsets(input, f.m.start, f.m.end),
                            longest_end: f.longest_end.and_then(|end| index.offsets(input, end, end)).map(|(_, end)| end),
                            pattern: Some(&rule.name),
                            rule: Some(trex::ReportRule {
                                name: &rule.name,
                                severity: rule.severity.name(),
                                message: &f.message,
                                fix: f.fix.as_deref().unwrap_or(""),
                            }),
                        };
                        crate::out::bytes_line(&f.render_report_bytes(template, input, &at));
                    }
                }
                Form::Human => {
                    for f in findings {
                        crate::out::line(&self.human_line(name, input, &index, f));
                        if let Some(fix) = &f.fix {
                            crate::out::line(&format!("  fix: {fix:?}"));
                        }
                    }
                }
            }
        }
        (total, errors)
    }

    /// `path:line:col: severity: message [rule]`, the path where the input
    /// has a name, painted by role, with `longest_end=N` after it under
    /// `--longest-end`.
    fn human_line(&self, name: Option<&str>, input: &[u8], index: &LineIndex, f: &Finding) -> String {
        use trex::paint::Role;
        let rule = &self.scan.rules()[f.rule];
        let (line, col) = index.line_col(input, f.start);
        let sep = |s: &str| self.painter.paint(Role::Separator, s);
        let mut out = String::new();
        if let Some(n) = name {
            out.push_str(&self.painter.paint(Role::Path, n));
            out.push_str(&sep(":"));
        }
        out.push_str(&self.painter.paint(Role::Line, &line.to_string()));
        out.push_str(&sep(":"));
        out.push_str(&self.painter.paint(Role::Column, &col.to_string()));
        out.push_str(&sep(":"));
        out.push(' ');
        out.push_str(rule.severity.name());
        out.push_str(": ");
        out.push_str(&f.message);
        out.push_str(" [");
        out.push_str(&rule.name);
        out.push(']');
        if let Some(end) = f.longest_end.filter(|_| self.longest_end) {
            out.push_str(&format!(" longest_end={}", index.offset(end)));
        }
        out
    }
}

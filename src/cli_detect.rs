//! `trex detect`: what each input is, the types its bytes read as with the
//! evidence for each, and the regions inside it that read as a type of their
//! own.

use std::process::ExitCode;

/// `trex detect [INPUT]... | --text STRING [--json] [--hidden] [--no-ignore] [--no-open]`:
/// each input's types, strongest first, and its regions, as
/// [`trex::detect::Detection::lines`] writes them, or with `--json` as one
/// object an input. An input is a file, a directory walked as a scan walks
/// one, or the standard input, named `-` or read when no input is named. A
/// container the walk opens, an archive, an executable, a database or a
/// media file, is an input whole and then each of its members one. Several
/// inputs put each one's path before its lines. The bytes are read as they
/// are, binary included, since what they are is the question, and kept as
/// [`trex::files::read_bytes`] keeps them: in memory where they fit, else
/// copied once into a spill file, and a member's bytes are the ones it was
/// read with, shared.
pub(crate) fn run_detect(args: &[String]) -> ExitCode {
    let mut text: Option<Vec<u8>> = None;
    let mut paths: Vec<String> = Vec::new();
    let mut json = false;
    let mut walk = trex::files::WalkOptions { whole_first: true, ..trex::files::WalkOptions::default() };
    let mut paths_only = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            given if paths_only || !crate::is_flag(given) => paths.push(given.to_string()),
            "--" => paths_only = true,
            "-h" | "--help" => {
                println!("{DETECT_USAGE}");
                println!("  what each input is: the types its bytes read as, strongest first, each with");
                println!("  its evidence and the lens that reads it, then the regions inside it that read");
                println!("  as a type of their own; what a lens unwraps is detected in turn, indented");
                println!("  --json                 each input as one JSON object");
                println!("  --hidden --no-ignore   read what a walk of a directory skips, as a scan does");
                println!("  --no-open              read an archive, an executable or another container as one input, without its members");
                println!("  an INPUT that begins with a dash goes after --");
                return ExitCode::SUCCESS;
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    crate::out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                text = Some(v.clone().into_bytes());
            }
            "--json" => json = true,
            "--hidden" => walk.hidden = true,
            "--no-ignore" => walk.no_ignore = true,
            "--no-open" => walk.no_open = true,
            flag => return crate::unknown_flag("detect", flag),
        }
        i += 1;
    }
    if let Some(bytes) = text {
        if !paths.is_empty() {
            crate::out::say!("trex detect: give INPUT or --text STRING, not both");
            return ExitCode::FAILURE;
        }
        write(&trex::detect::detect_in(&trex::lattice::Input::new(&bytes)), None, false, json);
        return ExitCode::SUCCESS;
    }
    if paths.is_empty() {
        paths.push("-".to_string());
    }
    // Each input is detected when the walk hands it over, and a container's
    // members are dropped before the next container is opened.
    let mut inputs = trex::files::Walk::new(&paths, &walk);
    let mut failed = false;
    for e in inputs.errors_found() {
        crate::out::say!("trex: {e}");
        failed = true;
    }
    let several = paths.iter().any(|p| std::path::Path::new(p).is_dir()) || inputs.several();
    // The walk keeps the detections of the bytes the lenses unwrap, so bytes a
    // file and its members each decode, as a preview a file's region and a
    // member's region both hold, are detected once.
    trex::detect::keeping_detections(|| {
        for found in inputs {
            let source = match found {
                Ok(source) => source,
                Err(e) => {
                    crate::out::say!("trex: {e}");
                    failed = true;
                    continue;
                }
            };
            let source = &source;
            match trex::files::read_bytes(source) {
                // A detection lexes the whole input, and its tokens' 32-bit
                // offsets cannot place a byte past 4 GiB, so a longer input is
                // refused by name and the walk goes on.
                Ok(bytes) if bytes.len() > u32::MAX as usize => {
                    crate::out::say!("trex: {}: the input is {} bytes, past the 4 GiB a detection reads", source.name(), bytes.len());
                    failed = true;
                }
                Ok(bytes) => {
                    // A member of an executable is read with what its header says
                    // of it; any other input on its bytes alone.
                    let found = match source {
                        trex::files::Source::Member { fields, .. } => trex::detect::detect_member(&bytes, fields),
                        _ => trex::detect::detect_in(&trex::lattice::Input::new(&bytes)),
                    };
                    write(&found, Some(&source.name()), several, json);
                }
                Err(e) => {
                    crate::out::say!("trex: {}: {e}", source.name());
                    failed = true;
                }
            }
        }
    });
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

/// One input's detection: its lines, after `name: ` where `several` inputs
/// are read, or one JSON object carrying `path` where the input has a name.
fn write(found: &trex::detect::Detection, name: Option<&str>, several: bool, json: bool) {
    if json {
        let object = found.json();
        match name {
            Some(path) => crate::out::line(&format!("{{\"path\":\"{}\",{}", crate::json_escape(path), &object[1..])),
            None => crate::out::line(&object),
        }
        return;
    }
    for line in found.lines() {
        match name {
            Some(path) if several => crate::out::line(&format!("{path}: {line}")),
            _ => crate::out::line(&line),
        }
    }
}

/// The usage `trex detect` prints.
const DETECT_USAGE: &str = "usage: trex detect [INPUT]... | --text STRING [--json] [--hidden] [--no-ignore] [--no-open]";

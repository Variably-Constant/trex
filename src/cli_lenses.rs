//! `trex lenses`: the lenses a lens expression can name, the ones TREX ships
//! and the ones the declarations declare.

use std::process::ExitCode;

/// `trex lenses [--json] [--lib F] [--shape D] [--shape-after D] [--kind D]
/// [--let D] [--declare L]`: each lens a lens expression read under the
/// declarations can name, as the columns name, kind, source and what: the
/// ones TREX ships, then the ones the declarations declare, a declared
/// lens's kind read from its expression and its what the expression as
/// its line writes it; with `--json` an array of objects.
pub(crate) fn run_lenses(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut decls = trex::Declarations::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!("{LENSES_USAGE}");
                println!("  each lens a lens expression can name: its name, its kind (cut, unwrap or");
                println!("  mixed), its source (shipped, the pattern file, or --declare) and what it reads");
                println!("  --json                 an array of objects");
                println!("  --lib, --shape, --shape-after, --kind, --let, --declare");
                println!("                         the declarations, read in order, as a scan reads them");
                return ExitCode::SUCCESS;
            }
            "--json" => json = true,
            "--shape" | "--shape-after" | "--kind" | "--let" | "--declare" => {
                i += 1;
                if let Err(e) = crate::cli_files::declare_flag(&mut decls, &args[i - 1], args.get(i)) {
                    crate::out::say!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            }
            "--lib" => {
                i += 1;
                let Some(path) = args.get(i) else {
                    crate::out::say!("trex: --lib needs a pattern file, or a directory of .trex files");
                    return ExitCode::FAILURE;
                };
                if let Err(e) = crate::cli_files::declare_file(&mut decls, path) {
                    crate::out::say!("trex: {e}");
                    return ExitCode::FAILURE;
                }
            }
            flag => return crate::unknown_flag("lenses", flag),
        }
        i += 1;
    }
    let listed = trex::lens::listing(decls.set());
    let sources: Vec<String> = listed
        .iter()
        .map(|l| match l.origin {
            trex::lens::Origin::Shipped => "shipped".to_string(),
            trex::lens::Origin::Declared(Some(path)) => path.display().to_string(),
            trex::lens::Origin::Declared(None) => "--declare".to_string(),
        })
        .collect();
    if json {
        let objects: Vec<String> = listed
            .iter()
            .zip(&sources)
            .map(|(l, source)| {
                format!(
                    "{{\"name\":\"{}\",\"kind\":\"{}\",\"source\":\"{}\",\"what\":\"{}\"}}",
                    crate::json_escape(l.name),
                    l.kind.label(),
                    crate::json_escape(source),
                    crate::json_escape(l.what)
                )
            })
            .collect();
        crate::out::line(&format!("[{}]", objects.join(",")));
        return ExitCode::SUCCESS;
    }
    let name = listed.iter().map(|l| l.name.len()).fold("name".len(), usize::max);
    let source = sources.iter().map(String::len).fold("source".len(), usize::max);
    crate::out::line(&format!("{:<name$}  {:<6}  {:<source$}  what", "name", "kind", "source"));
    for (l, from) in listed.iter().zip(&sources) {
        crate::out::line(&format!("{:<name$}  {:<6}  {:<source$}  {}", l.name, l.kind.label(), from, l.what));
    }
    ExitCode::SUCCESS
}

/// The usage `trex lenses` prints.
const LENSES_USAGE: &str =
    "usage: trex lenses [--json] [--lib FILE|DIR] [--shape|--shape-after|--kind|--let DECL] [--declare LINE]";

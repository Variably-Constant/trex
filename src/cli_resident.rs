//! `trex resident`: the process [`trex::resident`] describes.
//!
//! A run over a large input starts one, so nothing has to run this by hand. With
//! no word it serves this binary's folder until it has been idle long enough,
//! `--folder` serves the folder a run started it for, with its messages kept in
//! the folder's log, `--after` names the run it waits for before it starts its
//! pool and the device, `stop` asks a running one to exit, `status` says
//! whether one is running, what keeps runs from one, and where its messages go,
//! `off` keeps every run of every trex build of this user from asking or
//! starting one, whatever the run's environment, and asks a running one to
//! exit, and `on` takes that back.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: trex resident [--folder FOLDER [--after PID] | stop | status | off | on]";

/// Run `trex resident`.
pub(crate) fn run_resident(args: &[String]) -> ExitCode {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        [] => match trex::resident::folder() {
            Some(folder) => serve(&folder, None),
            None => {
                eprintln!("trex resident: no folder for a resident on this host");
                ExitCode::FAILURE
            }
        },
        ["--folder", folder] => started(folder, None),
        ["--folder", folder, "--after", starter] => match starter.parse::<u32>() {
            Ok(starter) => started(folder, Some(starter)),
            Err(why) => {
                eprintln!("trex resident: --after {starter}: {why}\n{USAGE}");
                ExitCode::FAILURE
            }
        },
        ["stop"] => {
            println!("{}", if trex::resident::stop() { "asked the resident to stop" } else { "no resident is running" });
            ExitCode::SUCCESS
        }
        ["off"] => match trex::resident::switch(true) {
            Ok(file) => {
                println!("turned off for every run, by {}", file.display());
                if trex::resident::stop() {
                    println!("asked the running resident to stop");
                }
                ExitCode::SUCCESS
            }
            Err(why) => {
                eprintln!("trex resident: {why}");
                ExitCode::FAILURE
            }
        },
        ["on"] => match trex::resident::switch(false) {
            Ok(file) => {
                println!("turned on: {} is gone", file.display());
                if trex::resident::turned_off_by() == Some(trex::resident::Off::Environment) {
                    println!("TREX_RESIDENT=off still keeps this process's runs from one");
                }
                ExitCode::SUCCESS
            }
            Err(why) => {
                eprintln!("trex resident: {why}");
                ExitCode::FAILURE
            }
        },
        ["status"] => {
            match trex::resident::alive() {
                Some(pid) => println!("running as process {pid}"),
                None => println!("not running"),
            }
            match trex::resident::turned_off_by() {
                Some(trex::resident::Off::Environment) => println!("turned off by TREX_RESIDENT=off"),
                Some(trex::resident::Off::Switch(file)) => println!("turned off by {}", file.display()),
                None => {}
            }
            if let Some(folder) = trex::resident::folder() {
                println!("its messages go to {}", folder.join("log").display());
            }
            ExitCode::SUCCESS
        }
        ["-h" | "--help"] => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _other => {
            eprintln!("trex resident: unknown words {}\n{USAGE}", words.join(" "));
            ExitCode::FAILURE
        }
    }
}

/// Serve `folder` as a run started the resident to, with its messages kept in the
/// folder's log, after process `starter` has exited where one is named.
fn started(folder: &str, starter: Option<u32>) -> ExitCode {
    let folder = PathBuf::from(folder);
    match std::fs::create_dir_all(&folder).and_then(|()| trex::resident::keep_messages_in(&folder)) {
        Ok(()) => serve(&folder, starter),
        Err(why) => {
            eprintln!("trex resident: {}: {why}", folder.display());
            ExitCode::FAILURE
        }
    }
}

/// Answer what is asked in `folder` until the resident leaves, once the pool and
/// the device are up, which start once process `starter` has exited where one is
/// named, so they take nothing from the search of the run that started them. Asks
/// wait for neither, since a run finds no resident until they are up.
fn serve(folder: &Path, starter: Option<u32>) -> ExitCode {
    // Asks come to a resident one at a time with idle between them, so its pool's
    // workers find no work after each ask and spin through Flynnel's idle window
    // for nothing. The adaptive window shortens itself while parks outnumber the
    // spins that found work. A run alone keeps Flynnel's fixed window.
    flynnel::set_spin_adaptive(true);
    trex::trace::event(format_args!(
        "the resident's pool spins adaptively: {}, its window {} rounds",
        flynnel::sched::spin_adaptive(),
        flynnel::spin_window()
    ));
    let prepare = || {
        if let Some(starter) = starter {
            match trex::resident::wait_for_exit(starter) {
                Ok(()) => {}
                Err(why) => eprintln!("trex resident: waiting for process {starter}: {why}"),
            }
        }
        // Two slots that do nothing, said to take long enough that the pool starts.
        crate::cli_files::across_cores(&mut [0u8; 2], u32::MAX, |_at, _slot| {});
        crate::cli_grep::start_device();
        crate::cli_grep::start_sketches();
    };
    match trex::resident::serve(folder, prepare, answer, crate::cli_grep::between_asks) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("trex resident: {why}");
            ExitCode::FAILURE
        }
    }
}

/// Answer `ask` for its asker: grep and the one search by their own answers, which
/// write their reports to the asker as they go, a run's ask for a tie's reading
/// from the readings this resident keeps, and any other command by
/// [`run_swapped`].
fn answer(ask: trex::resident::Ask, out: &mut trex::resident::Answering<'_>) -> (u8, Vec<String>) {
    if ask.command == "grep" {
        return crate::cli_grep::answer(ask, out);
    }
    if ask.command == crate::cli_grep::ONE_SEARCH {
        return crate::cli_grep::answer_one_search(ask, out);
    }
    if ask.command == crate::cli_grep::TIE_READING || ask.command == crate::cli_grep::TIE_KEEP {
        return crate::cli_grep::answer_tie(&ask, out);
    }
    run_swapped(ask, out)
}

/// What a panic said, where it said it in text.
fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    match (panic.downcast_ref::<String>(), panic.downcast_ref::<&str>()) {
        (Some(text), _) => text.clone(),
        (None, Some(text)) => (*text).to_string(),
        (None, None) => "a panic with no message in text".to_string(),
    }
}

/// Run `ask`'s command for its asker: in the asker's folder, on a thread of its
/// own, with this process's standard output and error pointed at two pipes. What
/// comes through the first is sent to the asker as it comes; what comes through
/// the second is given back, a message a line, once the command has ended, with
/// the command's exit status. A listing has the resident keep the large files it
/// names.
fn run_swapped(ask: trex::resident::Ask, out: &mut trex::resident::Answering<'_>) -> (u8, Vec<String>) {
    use std::io::{Read, Write};
    let _answering = crate::cli_grep::Asking::begin();
    let listed = crate::cli_lines::Listing::named(&ask.command)
        .and_then(|which| crate::cli_lines::a_resident_may_list(which, &ask.args))
        .map(|may| (std::path::PathBuf::from(&ask.folder), may.inputs));
    let failed = |why: String| (2, vec![format!("trex resident: {why}")]);
    let home = match std::env::current_dir() {
        Ok(home) => home,
        Err(why) => return failed(format!("the resident's own folder: {why}")),
    };
    if let Err(why) = std::env::set_current_dir(&ask.folder) {
        return failed(format!("{}: {why}", ask.folder));
    }
    let pipes = std::io::pipe().and_then(|output| std::io::pipe().map(|errors| (output, errors)));
    let ((mut output, output_end), (mut errors, errors_end)) = match pipes {
        Ok(pipes) => pipes,
        Err(why) => {
            back_home(&home);
            return failed(format!("a pipe for the command's output: {why}"));
        }
    };
    let words: Vec<String> = std::iter::once(ask.command).chain(ask.args).collect();
    let held = crate::cli_grep::HeldReadings::now();
    let (ran, said, pumped) = std::thread::scope(|scope| {
        let command = scope.spawn(move || -> Result<ExitCode, String> {
            let swapped = trex::resident::Swapped::to(&output_end, &errors_end).map_err(|why| format!("pointing the command's output at the asker: {why}"))?;
            // The held sketches are only read, so a command that panics leaves
            // nothing of them half changed.
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::cli_grep::answering_with(held, || crate::run_command(&words))));
            // What the command printed and this thread still has goes to the
            // asker's pipe before the standard output is pointed back.
            crate::out::flush();
            drop(swapped);
            drop(output_end);
            drop(errors_end);
            ran.map_err(|panic| format!("the command panicked: {}", panic_text(panic.as_ref())))
        });
        let gathered = scope.spawn(move || {
            let mut said = Vec::new();
            errors.read_to_end(&mut said).map(|_bytes| said)
        });
        // The pipe is read to its end even once the asker has gone, so the command,
        // whose output nothing takes then, still runs to its end.
        let mut part = vec![0u8; 64 * 1024];
        let mut asker_takes = true;
        let pumped = loop {
            match output.read(&mut part) {
                Ok(0) => break Ok(()),
                Ok(read) => {
                    if asker_takes && let Err(why) = out.write_all(&part[..read]) {
                        trex::trace::event(format_args!("the asker of a command went away: {why}"));
                        asker_takes = false;
                    }
                }
                Err(why) if why.kind() == std::io::ErrorKind::Interrupted => {}
                Err(why) => break Err(why),
            }
        };
        (command.join(), gathered.join(), pumped)
    });
    back_home(&home);
    if let Some((folder, inputs)) = listed {
        // A listing has the resident keep each file it names that is large
        // enough for it to keep, as a search does, so the next listing of it is cut
        // through the file's lattice.
        for input in &inputs {
            let path = folder.join(input);
            match std::fs::metadata(&path) {
                Ok(about) if about.is_file() => crate::cli_grep::note_for_a_listing(&path, about.len()),
                Ok(_folder_or_other) => {}
                Err(why) => trex::trace::event(format_args!("{}: {why}; not held for the listing", path.display())),
            }
        }
    }
    let mut messages = match said {
        Ok(Ok(said)) => lines_of(&said),
        Ok(Err(why)) => vec![format!("trex resident: the command's messages: {why}")],
        Err(panic) => vec![format!("trex resident: the thread reading the command's messages panicked: {}", panic_text(panic.as_ref()))],
    };
    if let Err(why) = pumped {
        messages.push(format!("trex resident: the command's output: {why}"));
    }
    let status = match ran {
        Ok(Ok(code)) => match (0..=u8::MAX).find(|&status| ExitCode::from(status) == code) {
            Some(status) => status,
            None => {
                messages.push("trex resident: the command's exit status is not a byte".to_string());
                2
            }
        },
        Ok(Err(why)) => {
            messages.push(format!("trex resident: {why}"));
            2
        }
        Err(panic) => {
            messages.push(format!("trex resident: the command's thread panicked: {}", panic_text(panic.as_ref())));
            2
        }
    };
    (status, messages)
}

/// The lines of `said`, a command's standard error, each a message the asker is
/// sent with its line feed.
fn lines_of(said: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(said);
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    if text.is_empty() || text.ends_with('\n') {
        lines.pop();
    }
    lines
}

/// Go back to the resident's own folder after an ask.
fn back_home(home: &Path) {
    if let Err(why) = std::env::set_current_dir(home) {
        eprintln!("trex resident: back to {}: {why}", home.display());
    }
}

/// Run the command `args` name through this binary's live resident, where that is
/// worth it, and say how it ended; `None` leaves the run to itself. A scan and the
/// listings, head, tail and lines, ask here, grep asking for itself. A run asks
/// where it reads no standard input, its output is not a terminal, it may ask a
/// resident and one is running, and a listing follows nothing. A listing asks only
/// for the windows a kept file's lattice cuts faster than the disk, a numbered
/// tail and a range of lines, and only where every input it names is a file large
/// enough for the resident to keep, `SKETCH_FROM` bytes or more: every other listing
/// runs alone, having read its words and, for such a window, the sizes of its
/// files. A scan asks where the files it names come to `WORTH_ASKING` bytes or
/// more. A scan or a listing starts no resident; it asks one a grep started.
pub(crate) fn through_a_resident(args: &[String]) -> Option<ExitCode> {
    use std::io::{IsTerminal, Write};
    let (command, words) = args.split_first()?;
    let listing = crate::cli_lines::Listing::named(command);
    if (command != "scan" && listing.is_none()) || trex::resident::turned_off() || trex::resident::serving() || std::io::stdout().is_terminal() {
        return None;
    }
    let inputs = match listing {
        Some(which) => {
            let may = crate::cli_lines::a_resident_may_list(which, words)?;
            if !may.gains {
                return None;
            }
            may.inputs
        }
        None if words.iter().any(|word| word == "-" || word == "--text") => return None,
        None => words.to_vec(),
    };
    // A scan adds up the bytes of the files it names, and a listing keeps the
    // size of the smallest. A folder or another input that is not a file has
    // size 0 here, so a listing that names one runs alone. A word that names no
    // file this run can read, a pattern among them, adds nothing and has size 0,
    // and the trace says why: the command itself says what is wrong with a file
    // it cannot read, through a resident as alone.
    let mut named = 0u64;
    let mut least = u64::MAX;
    for word in &inputs {
        match std::fs::metadata(word) {
            Ok(about) if about.is_file() => {
                named += about.len();
                least = least.min(about.len());
            }
            Ok(_folder_or_other) => least = 0,
            Err(why) => {
                trex::trace::event(format_args!("{word}: {why}; it counts nothing toward asking a resident"));
                least = 0;
            }
        }
    }
    let worth_asking = match listing {
        Some(_listing) => least >= trex::route_table::SKETCH_FROM,
        None => named >= crate::cli_grep::WORTH_ASKING,
    };
    if !worth_asking {
        return None;
    }
    trex::resident::alive()?;
    let folder = match std::env::current_dir() {
        Ok(folder) => folder.to_str()?.to_string(),
        Err(_the_run_alone_reports_what_it_cannot_read) => return None,
    };
    let ask = trex::resident::Ask { command: command.clone(), folder, args: words.to_vec(), terminal: false, dumb: false, grep_colors: None };
    let wrote = |result: std::io::Result<()>| {
        if let Err(why) = result {
            if why.kind() == std::io::ErrorKind::BrokenPipe {
                std::process::exit(0);
            }
            eprintln!("trex: {why}");
            std::process::exit(2);
        }
    };
    let text = |text: &[u8]| wrote(std::io::stdout().lock().write_all(text));
    let message = |message: &[u8]| wrote(std::io::stderr().lock().write_all(message));
    match trex::resident::ask(&ask, text, message) {
        trex::resident::Asked::NotTaken => None,
        trex::resident::Asked::Done(status) => {
            wrote(std::io::stdout().lock().flush());
            trex::trace::rung(command, "the resident", named as usize);
            Some(ExitCode::from(status))
        }
    }
}

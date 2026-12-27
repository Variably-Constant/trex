//! How the pages of the wiki are written: short paragraphs and table cells,
//! plain words, each example in the tabs of all four languages, and links that
//! open a page and a heading of the wiki.
//!
//! These tests read the pages and run nothing. A failing test lists every
//! place as `PAGE:LINE: what is wrong`, with the path of the page under
//! wiki/content.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One page: its path under wiki/content and its lines.
struct Page {
    name: String,
    lines: Vec<String>,
}

/// Every page of the wiki, in the order of their paths.
fn pages() -> Vec<Page> {
    let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("wiki").join("content");
    let mut files = Vec::new();
    super::markdown_under(&content, &mut files);
    files.sort();
    let read = |file: &PathBuf| {
        let text = std::fs::read_to_string(file).unwrap_or_else(|e| panic!("read {}: {e}", file.display()));
        let name = file.strip_prefix(&content).expect("a page is under wiki/content");
        Page { name: name.to_string_lossy().replace('\\', "/"), lines: text.lines().map(String::from).collect() }
    };
    let pages: Vec<Page> = files.iter().map(read).collect();
    assert!(pages.len() > 200, "only {} pages were found under {}", pages.len(), content.display());
    pages
}

/// Every page of the wiki and the READMEs of the repository, of crates.io and
/// of PyPI, without the author's own statement about AI tools.
fn pages_and_readmes() -> Vec<Page> {
    let read = |name: &str| {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(name);
        let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("read {}: {e}", file.display()));
        let line = |line: &str| if line.starts_with("The author used Claude") { String::new() } else { line.to_string() };
        Page { name: name.to_string(), lines: text.lines().map(line).collect() }
    };
    let mut all = pages();
    all.extend(["README.md", "README.crates.md", "python/README.md"].map(read));
    all
}

/// What a line of a page is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Line<'a> {
    /// The settings at the top of the page.
    Front,
    /// The line that opens a code block, with the word after its backticks.
    Opens(&'a str),
    Code,
    Closes,
    Text,
}

/// Each line of `page` with its number, counted from one, and what it is.
fn lines_of(page: &Page) -> Vec<(usize, &str, Line<'_>)> {
    let mut front = page.lines.first().is_some_and(|l| l == "---");
    let mut inside = false;
    let mut out = Vec::new();
    for (at, line) in page.lines.iter().enumerate() {
        let kind = if front {
            front = at == 0 || line != "---";
            Line::Front
        } else if let Some(language) = line.trim_start().strip_prefix("```") {
            inside = !inside;
            if inside { Line::Opens(language.trim()) } else { Line::Closes }
        } else if inside {
            Line::Code
        } else {
            Line::Text
        };
        out.push((at + 1, line.as_str(), kind));
    }
    out
}

/// `line` with the word `CODE` in place of each code span.
fn without_code(line: &str) -> String {
    let run = |text: &str, at: usize| text.as_bytes()[at..].iter().take_while(|b| **b == b'`').count();
    // The place of the next run of exactly `ticks` backticks.
    let closing = |text: &str, ticks: usize| {
        let mut at = 0;
        while at < text.len() {
            let here = run(text, at);
            if here == ticks {
                return Some(at);
            }
            at += here.max(1);
        }
        None
    };
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find('`') {
        let ticks = run(rest, at);
        let Some(len) = closing(&rest[at + ticks..], ticks) else { break };
        out.push_str(&rest[..at]);
        out.push_str("CODE");
        rest = &rest[at + ticks + len + ticks..];
    }
    out.push_str(rest);
    out
}

/// The target of each link of `line`, and the line with the text of each link
/// in place of the link.
fn links_of(line: &str) -> (Vec<String>, String) {
    let mut targets = Vec::new();
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find("](") {
        let Some(end) = rest[at..].find(')') else { break };
        targets.push(rest[at + 2..at + end].to_string());
        out.push_str(&rest[..at]);
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    (targets, out.replace('[', ""))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Heading,
    Paragraph,
    Item,
    Cell,
}

/// A heading, a paragraph, a list item or a table cell: the line where it
/// starts, and its text without code, link targets and emphasis marks.
struct Block {
    kind: Kind,
    line: usize,
    text: String,
}

fn blocks_of(page: &Page) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut open: Option<Block> = None;
    for (line, raw, kind) in lines_of(page) {
        if let (Line::Front, Some(title)) = (kind, raw.strip_prefix("title: ")) {
            out.push(Block { kind: Kind::Heading, line, text: title.trim_matches('"').to_string() });
        }
        // A box starts with a line such as `> [!WARNING]`, and each of its
        // lines with `>`.
        let text = raw.trim();
        let text = text.strip_prefix('>').map_or(text, str::trim);
        if kind != Line::Text || text.is_empty() || text.starts_with("{{<") || text.starts_with("[!") {
            out.extend(open.take());
            continue;
        }
        let bullet = text.strip_prefix("- ").or_else(|| text.strip_prefix("* "));
        let numbered = text.trim_start_matches(|c: char| c.is_ascii_digit());
        let item = bullet.or_else(|| numbered.strip_prefix(". ").filter(|_| numbered.len() < text.len()));
        let plain = links_of(&without_code(item.unwrap_or(text))).1.replace(['*', '_'], "");
        if item.is_some() {
            out.extend(open.take());
            open = Some(Block { kind: Kind::Item, line, text: plain.trim().to_string() });
        } else if text.starts_with('#') {
            out.extend(open.take());
            out.push(Block { kind: Kind::Heading, line, text: plain.trim_start_matches('#').trim().to_string() });
        } else if text.starts_with('|') {
            out.extend(open.take());
            if !text.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
                let row = plain.trim_matches('|').replace("\\|", "\0");
                out.extend(row.split('|').map(|cell| Block { kind: Kind::Cell, line, text: cell.trim().replace('\0', "|") }));
            }
        } else if let Some(block) = &mut open {
            block.text = format!("{} {}", block.text, plain.trim());
        } else {
            open = Some(Block { kind: Kind::Paragraph, line, text: plain.trim().to_string() });
        }
    }
    out.extend(open);
    out
}

/// The length of the longest sentence of `text`, in words. A sentence ends at
/// a `.`, a `!` or a `?` with a capital letter after it.
fn longest_sentence(text: &str) -> usize {
    let (mut longest, mut length) = (0, 0);
    let mut words = text.split_whitespace().peekable();
    while let Some(word) = words.next() {
        length += 1;
        longest = longest.max(length);
        let starts = |next: &&str| next.starts_with(|c: char| c.is_ascii_uppercase() || c == '(');
        if word.ends_with(['.', '!', '?']) && words.peek().is_some_and(starts) {
            length = 0;
        }
    }
    longest
}

/// Fails with the places in `wrong`, one on each line.
fn none_wrong(what: &str, wrong: &[String]) {
    assert!(wrong.is_empty(), "{} {what}:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn every_paragraph_list_item_table_cell_and_sentence_is_short() {
    let mut wrong = Vec::new();
    for page in pages_and_readmes() {
        for Block { kind, line, text } in blocks_of(&page) {
            let limit = match kind {
                Kind::Heading => 12,
                Kind::Paragraph => 80,
                Kind::Item => 40,
                Kind::Cell => 30,
            };
            let words = text.split_whitespace().count();
            if words > limit {
                wrong.push(format!("{}:{line}: {kind:?} of {words} words, the most is {limit}", page.name));
            }
            let sentence = longest_sentence(&text);
            if sentence > 32 {
                wrong.push(format!("{}:{line}: a sentence of {sentence} words, the most is 32", page.name));
            }
        }
    }
    none_wrong("texts are too long", &wrong);
}

/// Words and phrases that no page has, since each has a plain word in its
/// place. A program returns, prints, reads or has something: it does not
/// answer, say, ask, hold or carry. A page describes the present version.
const NOT_PLAIN: [&str; 82] = [
    "answer", "answers", "answered", "answering", "says", "saying", "say so", "sees", "tells", "asks", "asked",
    "asking", "learns", "learnt", "speaks", "speaking", "refuses", "admits", "yields", "settles", "hands", "handed",
    "handing", "reach", "reaches", "reached", "reaching", "hold", "holds", "holding", "held", "carry", "carries",
    "carried", "carrying", "stands", "standing", "stood", "sits", "sitting", "lies", "lying", "pays", "paying", "buys",
    "buying", "bought", "whatever", "budget", "cliff", "goes by", "room to", "out of the box", "under the hood",
    "for free", "at a glance", "comes with", "come with", "by hand", "reads nothing", "read nothing", "part from",
    "parts from", "simply", "easily", "seamless", "seamlessly", "powerful", "robust", "leverage", "leverages",
    "leveraging", "note that", "previously", "formerly", "originally", "retired", "anymore", "no longer", "was once",
    "by the way", "by the rule",
];

#[test]
fn every_page_uses_plain_words() {
    let mut wrong = Vec::new();
    for page in pages_and_readmes() {
        for Block { line, text, .. } in blocks_of(&page) {
            let words: Vec<String> = text
                .split(|c: char| !c.is_alphanumeric() && c != '\'')
                .filter(|w| !w.is_empty())
                .map(str::to_lowercase)
                .collect();
            let words = format!(" {} ", words.join(" "));
            for not_plain in NOT_PLAIN {
                if words.contains(&format!(" {not_plain} ")) {
                    wrong.push(format!("{}:{line}: `{not_plain}`", page.name));
                }
            }
        }
        for (line, text, _) in lines_of(&page) {
            if text.contains(['\u{2013}', '\u{2014}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}']) {
                wrong.push(format!("{}:{line}: a long dash or a curly quote", page.name));
            }
        }
    }
    none_wrong("places have a word or a sign that is not plain", &wrong);
}

#[test]
fn every_table_cell_and_list_item_starts_with_a_capital_letter() {
    let mut wrong = Vec::new();
    for page in pages_and_readmes() {
        for Block { kind, line, text } in blocks_of(&page) {
            if matches!(kind, Kind::Cell | Kind::Item) && text.starts_with(|c: char| c.is_lowercase() || c == '(') {
                wrong.push(format!("{}:{line}: `{text}`", page.name));
            }
        }
    }
    none_wrong("cells and items start with a small letter", &wrong);
}

/// The names of the tabs, in the order every page has them.
const TABS: [&str; 4] = ["CLI", "Rust", "Python", "PowerShell"];

/// The pages about one language only, whose examples need no tabs.
const ONE_LANGUAGE: [&str; 5] =
    ["docs/explanation/", "docs/reference/cli/", "docs/reference/rust/", "docs/reference/python/", "docs/reference/powershell/"];

/// The groups of tabs without one of the languages, since that language has no
/// such example: the page, the heading above the group, and the language.
///
/// The command line has no pieces of a stream to push, no function that
/// calculates a new text, and no gzip reader. Rust searches the bytes it is
/// given, so it has no message about a binary file. The review in PowerShell
/// needs a console, and the examples run without one.
const WITHOUT: [(&str, &str, &str); 7] = [
    ("docs/how-to/identify-and-read-other-files/search-binary-files.md", "A binary file is refused", "Rust"),
    ("docs/how-to/identify-and-read-other-files/search-binary-files.md", "A text in a compressed part is not found", "CLI"),
    ("docs/how-to/read-and-change-code/rename-across-files.md", "Calculate the new text", "CLI"),
    ("docs/how-to/search-files/search-a-live-stream.md", "Search pieces inside your own program", "CLI"),
    ("docs/how-to/search-files/search-a-live-stream.md", "A second example: stop an upload with a card number in it", "CLI"),
    ("docs/reference/rewriting/functions.md", "", "CLI"),
    ("docs/reference/rewriting/review.md", "", "PowerShell"),
];

/// The commands without tabs, since only the command line has them or since
/// the example is their message: the page, and the start of the command. The
/// front page shows the default command by itself, and a search in all four
/// languages below it.
const COMMAND_LINE_ONLY: [(&str, &str); 9] = [
    ("_index.md", "$ trex "),
    ("docs/how-to/grammars-words-and-compression/measure-how-far-text-compresses.md", "$ trex compress "),
    ("docs/how-to/search-files/search-a-live-stream.md", "$ trex scan '\\R{>1s}' app.log --follow --count"),
    ("docs/how-to/search-files/search-like-grep.md", "$ trex grep "),
    ("docs/how-to/search-files/the-default-command.md", "$ trex time app.log"),
    ("docs/how-to/search-files/the-default-command.md", "$ trex '\"ERROR\" .*' app.log"),
    ("docs/reference/axes/seam.md", "$ trex seam --recover moby.txt"),
    ("docs/reference/records/log-entries.md", "$ trex head 9 checkout.log"),
    ("docs/reference/tools/compression.md", "$ trex compress "),
];

#[test]
fn every_example_is_in_the_tabs_of_all_four_languages() {
    let mut wrong = Vec::new();
    let mut unused: BTreeSet<String> = WITHOUT.iter().map(|(page, heading, tab)| format!("{page}: {heading}: {tab}")).collect();
    unused.extend(COMMAND_LINE_ONLY.iter().map(|(page, command)| format!("{page}: {command}")));
    for page in pages() {
        let name = page.name.as_str();
        let shared = !ONE_LANGUAGE.iter().any(|one| name.starts_with(one));
        let mut heading = "";
        let mut group: Option<(usize, Vec<&str>)> = None;
        let mut console = false;
        for (line, text, kind) in lines_of(&page) {
            match kind {
                Line::Opens(language) => console = language == "console",
                Line::Closes => console = false,
                Line::Text if text.starts_with('#') => heading = text.trim_start_matches('#').trim(),
                Line::Text if text.starts_with("{{< tabs") => group = Some((line, Vec::new())),
                Line::Text if text.starts_with("{{< tab name=\"") => match &mut group {
                    Some((_, tabs)) => tabs.push(text.split('"').nth(1).expect("a name after the quote")),
                    None => wrong.push(format!("{name}:{line}: a tab outside of a group")),
                },
                Line::Text if text.starts_with("{{< /tabs") => {
                    let Some((start, tabs)) = group.take() else {
                        wrong.push(format!("{name}:{line}: the end of a group of tabs without its start"));
                        continue;
                    };
                    let ordered: Vec<&str> = TABS.into_iter().filter(|tab| tabs.contains(tab)).collect();
                    if tabs != ordered {
                        wrong.push(format!("{name}:{start}: the tabs are {tabs:?}, and the order is {TABS:?}"));
                    }
                    for tab in TABS.into_iter().filter(|tab| shared && !tabs.contains(tab)) {
                        if WITHOUT.contains(&(name, heading, tab)) {
                            unused.remove(&format!("{name}: {heading}: {tab}"));
                        } else {
                            wrong.push(format!("{name}:{start}: {heading}: no tab for {tab}"));
                        }
                    }
                }
                Line::Code if console && shared && group.is_none() => {
                    if !(text.starts_with("$ trex ") || text.starts_with("$ printf ")) {
                        continue;
                    }
                    match COMMAND_LINE_ONLY.iter().find(|(page, command)| *page == name && text.starts_with(*command)) {
                        Some((page, command)) => {
                            unused.remove(&format!("{page}: {command}"));
                        }
                        None => wrong.push(format!("{name}:{line}: no tabs for `{text}`")),
                    }
                }
                _ => {}
            }
        }
        if let Some((start, _)) = group {
            wrong.push(format!("{name}:{start}: the start of a group of tabs without its end"));
        }
    }
    wrong.extend(unused.into_iter().map(|entry| format!("no page has this exception any more, so take it out: {entry}")));
    none_wrong("examples are not in the tabs of all four languages", &wrong);
}

/// The code blocks the tests of the four languages read, and the ones that
/// show text or another program. A block with any other word is an example
/// that nothing runs.
const LANGUAGES: [&str; 9] =
    ["console", "rust", "rust,standalone_crate", "python", "powershell", "text", "sh", "toml", "yaml"];

#[test]
fn every_code_block_names_a_language_the_tests_read() {
    let mut wrong = Vec::new();
    for page in pages() {
        for (line, _, kind) in lines_of(&page) {
            if let Line::Opens(language) = kind
                && !LANGUAGES.contains(&language)
            {
                wrong.push(format!("{}:{line}: `{language}`", page.name));
            }
        }
    }
    none_wrong("code blocks name another language", &wrong);
}

/// The pages with commands that install or build TREX. No test runs these
/// commands, so their blocks have no prompt.
const WITHOUT_A_PROMPT: [&str; 3] = [
    "docs/reference/powershell/_index.md",
    "docs/reference/powershell/build-the-module.md",
    "docs/tutorial/getting-started.md",
];

#[test]
fn every_session_has_a_prompt() {
    // The test of each language runs the lines that start with its prompt.
    let prompts = BTreeMap::from([("console", "$ "), ("python", ">>> "), ("powershell", "PS> ")]);
    let mut unused: BTreeSet<&str> = WITHOUT_A_PROMPT.into_iter().collect();
    let mut wrong = Vec::new();
    for page in pages() {
        let mut waits = None;
        for (line, text, kind) in lines_of(&page) {
            match kind {
                Line::Opens(language) => waits = prompts.get(language).map(|prompt| (line, *prompt)),
                Line::Code if waits.is_some_and(|(_, prompt)| text.starts_with(prompt)) => waits = None,
                Line::Closes => {
                    let Some((start, prompt)) = waits.take() else { continue };
                    if WITHOUT_A_PROMPT.contains(&page.name.as_str()) {
                        unused.remove(page.name.as_str());
                    } else {
                        wrong.push(format!("{}:{start}: no line starts with `{prompt}`, so no test runs this block", page.name));
                    }
                }
                _ => {}
            }
        }
    }
    wrong.extend(unused.into_iter().map(|name| format!("each session of this page has a prompt, so take it out of the list: {name}")));
    none_wrong("sessions have no prompt", &wrong);
}

/// The address of the page `name` on the site: `/docs/how-to/` for
/// `docs/how-to/_index.md`, and `/docs/how-to/x/` for `docs/how-to/x.md`.
fn address(name: &str) -> String {
    let path = name.strip_suffix("_index.md").or_else(|| name.strip_suffix(".md")).expect("a page is a .md file");
    if path.is_empty() { "/".to_string() } else { format!("/{}/", path.trim_end_matches('/')) }
}

/// The address that the link `target` opens from the page at `from`.
fn opened(from: &str, target: &str) -> String {
    let base = if target.starts_with('/') { "" } else { from };
    let mut parts: Vec<&str> = base.split('/').filter(|part| !part.is_empty()).collect();
    for part in target.split('/') {
        match part {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            part => parts.push(part),
        }
    }
    if parts.is_empty() { "/".to_string() } else { format!("/{}/", parts.join("/")) }
}

/// The id the site gives a heading: its text in lower case, a hyphen in place
/// of each space, and no sign other than letters, digits, `-` and `_`.
fn heading_id(text: &str) -> String {
    let kept = |c: char| match c {
        ' ' => Some('-'),
        c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
        _ => None,
    };
    text.trim().chars().filter_map(kept).flat_map(char::to_lowercase).collect()
}

#[test]
fn every_link_opens_a_page_and_a_heading() {
    let pages = pages();
    let mut headings: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for page in &pages {
        let ids = headings.entry(address(&page.name)).or_default();
        for (_, text, kind) in lines_of(page) {
            if kind == Line::Text && text.starts_with('#') {
                let title = text.trim_start_matches('#');
                let id = heading_id(&if title.contains("](") { links_of(title).1 } else { title.to_string() });
                // The second heading with one text has `-1` after its id.
                let again = (1..).map(|n| format!("{id}-{n}")).find(|next| !ids.contains(next)).expect("a number");
                if !ids.insert(id) {
                    ids.insert(again);
                }
            }
        }
    }
    let mut wrong = Vec::new();
    let mut links = 0usize;
    for page in &pages {
        let from = address(&page.name);
        for (line, text, kind) in lines_of(page) {
            if kind != Line::Text {
                continue;
            }
            for target in links_of(&without_code(text)).0 {
                if target.contains("://") {
                    continue;
                }
                links += 1;
                let (place, id) = target.split_once('#').unwrap_or((&target, ""));
                let to = if place.is_empty() { from.clone() } else { opened(&from, place) };
                match headings.get(&to) {
                    None => wrong.push(format!("{}:{line}: `{target}` opens no page", page.name)),
                    Some(ids) if !id.is_empty() && !ids.contains(id) => {
                        wrong.push(format!("{}:{line}: `{target}` opens no heading", page.name));
                    }
                    Some(_) => {}
                }
            }
        }
    }
    assert!(links > 1000, "only {links} links were found");
    none_wrong("links open nothing", &wrong);
}

/// The site takes the summary of a page from the table of its folder, so every
/// page and folder is in a row of two cells of the `_index.md` beside it.
#[test]
fn every_page_is_in_the_table_of_its_folder() {
    let pages = pages();
    let mut rows: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for page in pages.iter().filter(|page| page.name.ends_with("_index.md")) {
        let from = address(&page.name);
        let listed = rows.entry(from.clone()).or_default();
        for (_, text, kind) in lines_of(page) {
            let row = without_code(text);
            if kind == Line::Text && row.starts_with("| [") && row.matches(" | ").count() == 1 {
                listed.extend(links_of(&row).0.first().map(|target| opened(&from, target)));
            }
        }
    }
    let mut wrong = Vec::new();
    for page in &pages {
        let own = address(&page.name);
        let folder = own.trim_end_matches('/').rsplit_once('/').map_or("", |(folder, _)| folder);
        // The front page has cards in place of a table.
        if folder.is_empty() {
            continue;
        }
        match rows.get(&format!("{folder}/")) {
            None => wrong.push(format!("{}: its folder has no _index.md", page.name)),
            Some(listed) if !listed.contains(&own) => {
                wrong.push(format!("{}: not in the table of {folder}/", page.name));
            }
            Some(_) => {}
        }
    }
    none_wrong("pages are not in the table of their folder", &wrong);
}

#[test]
fn a_page_is_read_as_its_texts_and_its_links() {
    let text = "---\ntitle: A page\n---\n\nOne `a | b` two\nthree [four](../x/).\n\n| A | B |\n|---|---|\n| `x\\|y` | C \\| d |\n\n- First\n  item\n- Second\n\n```console\n$ trex a\n```\n## Next *step*\n1. Third\n";
    let page = Page { name: "docs/a.md".to_string(), lines: text.lines().map(String::from).collect() };
    let found: Vec<(Kind, usize, String)> = blocks_of(&page).into_iter().map(|b| (b.kind, b.line, b.text)).collect();
    let want = [
        (Kind::Heading, 2, "A page"),
        (Kind::Paragraph, 5, "One CODE two three four."),
        (Kind::Cell, 8, "A"),
        (Kind::Cell, 8, "B"),
        (Kind::Cell, 10, "CODE"),
        (Kind::Cell, 10, "C | d"),
        (Kind::Item, 12, "First item"),
        (Kind::Item, 14, "Second"),
        (Kind::Heading, 19, "Next step"),
        (Kind::Item, 20, "Third"),
    ];
    assert_eq!(found, want.map(|(kind, line, text)| (kind, line, text.to_string())));
    assert_eq!(longest_sentence("One two. Three four five! six (Seven) eight. (Nine) ten"), 6);
    let addresses = ["_index.md", "docs/a/_index.md", "docs/a/b.md"].map(address);
    assert_eq!(addresses, ["/", "/docs/a/", "/docs/a/b/"]);
    assert_eq!([opened("/docs/a/b/", "../c/"), opened("/docs/a/b/", "/docs/"), opened("/docs/", "../")], ["/docs/a/c/", "/docs/", "/"]);
    assert_eq!(heading_id(" `A || B`: the 2nd way"), "a--b-the-2nd-way");
}

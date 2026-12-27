---
title: Files and records
linkTitle: Files and records
weight: 5
---

## Search a folder

`files::collect` finds files, and `files::read_source` reads one. `LineIndex` changes a position into a line and a column. Both count from 1:

```rust,standalone_crate
use trex::files::{LineIndex, WalkOptions, collect, read_source};

let folder = std::env::temp_dir().join("trex-wiki-files");
std::fs::create_dir_all(&folder).expect("make the folder");
std::fs::write(folder.join("app.log"), "09:14:02 ok\n09:14:05 login failed\n").expect("write app.log");
std::fs::write(folder.join("db.log"), "09:14:03 ok\n").expect("write db.log");
std::fs::write(folder.join("notes.txt"), "failed\n").expect("write notes.txt");

let options = WalkOptions { globs: vec!["*.log".to_string()], ..WalkOptions::default() };
let (files, errors) = collect(&[folder.display().to_string()], &options);
assert_eq!((files.len(), errors.len()), (2, 0));

let failed = trex::parse(r#""failed""#).expect("valid pattern");
let mut places = Vec::new();
for file in &files {
    let raw = read_source(file).expect("read the file");
    let text = trex::encoding::decode(raw);
    let lines = LineIndex::new(&text);
    for span in trex::scan(&failed, &text) {
        places.push(lines.line_col(&text, span.start()));
    }
}
assert_eq!(places, [(2, 16)]);
```

`read_source` returns the bytes of the file. `encoding::decode` changes UTF-16 and UTF-32 into UTF-8, and removes a byte order mark. It leaves all other bytes unchanged. `encoding::read_text(path)` reads and converts one text file, and returns an error for a file that is not text.

| Field of `WalkOptions` | Effect |
|---|---|
| `globs` | Takes only file names such as `*.log`, or leaves out names such as `!*.min.js`. |
| `types`, `types_not` | Takes or leaves out types of files, such as `rust`. |
| `hidden` | Takes hidden files too. |
| `no_ignore` | Also takes the files that a `.gitignore` file excludes. |
| `follow` | Follows symbolic links. |
| `no_open` | Does not open archives, compressed files and other files with parts. |
| `archives_only` | Opens archives and compressed files, but not programs, databases and media files. |
| `contents` | `Contents::Text`, the default, reads a compressed file as the text inside, and the rows of a table as lines. `Contents::Stored` reads the bytes in the file. |
| `sort` | The order of the files. |

`files::Walk` is an iterator over the same files. Use it for a large folder. `files::input_at` returns the one file at a path,
such as `app.log.gz` or `release.zip/docs/README.md`.

| Method of a `Source` | Result |
|---|---|
| `name()` | The name. A file in an archive is named after both, such as `release.zip/docs/README.md`. |
| `is_binary(&bytes)` | `true` if a search leaves it out. A part of a program or a database that you named is not left out. |
| `by_texts()` | A part of a program with each of its texts on a line, or `None`. |
| `written_to()` | The path for a changed text, or an error for a file inside another file. |

## Read a part of a file

`window::window_of` takes the first lines, the last lines or a range of lines from a text:

```rust
use trex::records::RecordUnit;
use trex::window::{Select, window_of};

let log = b"09:14:02 ok\n09:14:05 login failed\n09:14:09 ok\n";
let last = window_of(log, Select::Tail(2), &RecordUnit::Line).expect("two lines");
assert_eq!(last.bytes, b"09:14:05 login failed\n09:14:09 ok\n");
assert_eq!((last.byte_base, last.line_base), (Some(12), Some(1)));
```

`byte_base` is the position of the part in the text, and `line_base` is the number of the lines before it. `window::read_file` reads a part of a file without the rest.

| `Select` | Part |
|---|---|
| `Select::Head(20)` | The first 20 records. |
| `Select::Tail(20)` | The last 20 records. |
| `Select::parse_range("100..200")` | A range, with both ends. |

## Search records

A `records::Query` finds records in which some patterns are present and others are absent. In this log, each record starts with a time:

```rust
use trex::records::{Quantifier, Query, RecordUnit};

let log = b"09:14:02 login ann\nfailed\n09:14:05 login ben\nok\n09:14:09 login cat\nfailed after retry\n";
let query = Query {
    quantifier: Quantifier::All,
    positives: vec![trex::parse(r#""failed""#).expect("valid pattern")],
    set: None,
    negatives: vec![trex::parse(r#""retry""#).expect("valid pattern")],
    unit: RecordUnit::Start(trex::parse(r"^ \T").expect("valid pattern")),
};
let hits = query.hits(log, &trex::ShapeSet::new(), false).expect("records");
assert_eq!(hits.len(), 1);
assert_eq!(&log[hits[0].start..hits[0].end], b"09:14:02 login ann\nfailed\n");
```

`RecordUnit::parse("paragraph")` reads the name of a [record unit](../../records/record-units/). `unit.records(text)` returns the start and the end of each record.

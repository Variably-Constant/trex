//! `--sum --avg --min --max` and `--pN` over a typed capture on `count-by`
//! and `top`, the percentile methods, the exact average, and the refusals
//! that happen before anything is scanned.
//!
//! These run the binary: the flags, the refusal messages and the column
//! layout are what a caller sees and none is reachable from the library.

use std::process::{Command, Output};

fn trex(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_trex")).args(args).output().expect("run trex")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn ok(args: &[&str]) -> String {
    let out = trex(args);
    assert!(out.status.success(), "{}", stderr(&out));
    stdout(&out)
}

/// Four sizes under two keys. The keys are single words on purpose: the
/// lexer splits `a.example` at the dot, so a `\W` register would bind only
/// `example` and the table would group by a key the test did not intend.
const SIZES: &str = "alpha 1KB\nbeta 8KB\nalpha 2KB\nalpha 4KB\n";

/// Four sizes under one key, so a percentile's rank is between two observed
/// values and the four methods can disagree. Three values put the position
/// on a value and every method agrees, which proves nothing about any of them.
const FOUR: &str = "alpha 10B\nalpha 20B\nalpha 30B\nalpha 40B\n";

#[test]
fn a_sum_and_an_average_read_in_the_kinds_base_unit() {
    // Bytes, on KB of 1000: 1000 + 2000 + 4000 is 7000 over three matches.
    let table = ok(&["count-by", "\\W:h \\Z:s", "${h}", "--text", SIZES, "--sum", "${s}"]);
    assert!(table.contains("7000"), "{table}");
    assert!(table.contains("8000"), "{table}");

    // The average of those three is exact and terminates.
    let avg = ok(&["count-by", "\\W:h \\Z:s", "${h}", "--text", SIZES, "--avg", "${s}"]);
    assert!(avg.contains("2333.(3)"), "{avg}");

    // The same average as a fraction in lowest terms.
    let rat = ok(&[
        "count-by", "\\W:h \\Z:s", "${h}", "--text", SIZES, "--avg", "${s}", "--avg-form",
        "rational",
    ]);
    assert!(rat.contains("7000/3"), "{rat}");
}

/// An average whose exact repeating decimal is longer than a format's width
/// can pad prints whole in the table: 1 over 65,537 repeats 65,536 digits,
/// since 10 is a primitive root of the prime 65,537.
#[test]
fn an_average_longer_than_a_format_width_prints_whole() {
    let mut text = String::from("a 1\n");
    for _ in 1..65_537 {
        text.push_str("a 0\n");
    }
    let path = std::env::temp_dir().join(format!("trex-aggregates-long-average-{}.txt", std::process::id()));
    std::fs::write(&path, &text).expect("the input writes");
    let out = trex(&["count-by", "\\W:h \\N:v", "${h}", path.to_str().expect("the path is UTF-8"), "--avg", "${v}"]);
    std::fs::remove_file(&path).expect("the input is removed");
    assert!(out.status.success(), "{}", stderr(&out));
    let table = stdout(&out);
    let row = table.lines().find(|line| line.starts_with('a')).expect("the key's row");
    let cell = row.split_whitespace().last().expect("the average's cell");
    assert!(cell.starts_with("0.(") && cell.ends_with(')') && cell.len() > 65_535, "a cell of {} characters", cell.len());
}

#[test]
fn min_and_max_read_the_ends_of_the_order() {
    let table = ok(&[
        "count-by", "\\W:h \\Z:s", "${h}", "--text", SIZES, "--min", "${s}", "--max", "${s}",
    ]);
    assert!(table.contains("1000"), "{table}");
    assert!(table.contains("4000"), "{table}");
}

#[test]
fn the_four_percentile_methods_differ_where_the_position_is_between_values() {
    // Four values, 10 20 30 40 bytes, so p50 is between the second and
    // third and the methods differ. Three values would put it on one and every
    // method would agree, which would prove nothing.
    let run = |method: &str| {
        ok(&[
            "count-by", "\\W:h \\Z:s", "${h}", "--text", FOUR, "--p50", "${s}", "--percentile",
            method,
        ])
    };
    assert!(run("nearest").contains(" 20"), "{}", run("nearest"));
    assert!(run("lower").contains(" 20"), "{}", run("lower"));
    // Interpolated, and exact: halfway between 20 and 30.
    assert!(run("linear").contains(" 25"), "{}", run("linear"));
    // A byte size is numeric, so hybrid interpolates it as linear does.
    assert!(run("hybrid").contains(" 25"), "{}", run("hybrid"));

    // p95 over the same four is the last value under nearest.
    let p95 = ok(&[
        "count-by", "\\W:h \\Z:s", "${h}", "--text", FOUR, "--p95", "${s}", "--percentile",
        "nearest",
    ]);
    assert!(p95.contains(" 40"), "{p95}");
}

#[test]
fn any_percentile_from_0_to_100_is_a_column() {
    // Nearest rank over 10 20 30 40: p0 is the first value, p75 the third,
    // p100 the last.
    let table = ok(&[
        "count-by", "\\W:h \\Z:s", "${h}", "--text", FOUR, "--p0", "${s}", "--p75", "${s}", "--p100",
        "${s}",
    ]);
    let lines: Vec<&str> = table.lines().collect();
    assert_eq!(lines.len(), 2, "{table}");
    let heading: Vec<&str> = lines[0].split("  ").map(str::trim).filter(|c| !c.is_empty()).collect();
    assert_eq!(heading, ["count", "--p0 s", "--p75 s", "--p100 s"], "{table}");
    let row: Vec<&str> = lines[1].split_whitespace().collect();
    assert_eq!(row, ["alpha", "4", "10", "30", "40"], "{table}");
}

#[test]
fn a_percentile_past_100_is_refused_by_its_flag() {
    for flag in ["--p101", "--p1000", "--p99999999999999999999"] {
        let out = trex(&["count-by", "\\W:h \\Z:s", "${h}", "--text", FOUR, flag, "${s}"]);
        assert!(!out.status.success(), "{flag} should be refused: {}", stdout(&out));
        let said = stderr(&out);
        assert!(said.contains(flag), "{flag}: {said}");
        assert!(said.contains("past 100"), "{flag}: {said}");
    }
}

#[test]
fn several_aggregates_make_several_columns() {
    let table = ok(&[
        "count-by", "\\W:h \\Z:s", "${h}", "--text", SIZES, "--sum", "${s}", "--min", "${s}",
        "--max", "${s}",
    ]);
    // The heading names each column by its flag and its capture, so two
    // aggregates over one capture are told apart.
    assert!(table.contains("--sum s"), "{table}");
    assert!(table.contains("--min s"), "{table}");
    assert!(table.contains("--max s"), "{table}");
}

#[test]
fn an_aggregate_a_kind_cannot_carry_is_refused_before_the_scan() {
    // A word carries no value to sum, and the refusal names the register, the
    // kind and the kinds the aggregate takes.
    let out = trex(&["count-by", "\\W:w", "${w}", "--text", "hello there", "--sum", "${w}"]);
    assert!(!out.status.success());
    let said = stderr(&out);
    assert!(said.contains("--sum"), "{said}");
    assert!(said.contains("word"), "{said}");
    assert!(said.contains("number"), "{said}");

    // A version orders but does not add, so --sum is refused and --min is not.
    let bad = trex(&["count-by", "\\V:v", "${v}", "--text", "v1.2.3", "--sum", "${v}"]);
    assert!(!bad.status.success(), "{}", stdout(&bad));
    assert!(stderr(&bad).contains("version"), "{}", stderr(&bad));
    let good = trex(&["count-by", "\\V:v", "${v}", "--text", "v1.2.3", "--min", "${v}"]);
    assert!(good.status.success(), "{}", stderr(&good));
}

#[test]
fn linear_is_refused_where_it_cannot_interpolate_and_hybrid_is_not() {
    let args = ["count-by", "\\V:v", "${v}", "--text", "v1.2.3 v1.10.0", "--p50", "${v}"];
    let mut linear = args.to_vec();
    linear.extend_from_slice(&["--percentile", "linear"]);
    let out = trex(&linear);
    assert!(!out.status.success(), "{}", stdout(&out));
    let said = stderr(&out);
    assert!(said.contains("linear"), "{said}");
    assert!(said.contains("version"), "{said}");
    // The message names the ways through rather than only refusing.
    assert!(said.contains("hybrid"), "{said}");

    let mut hybrid = args.to_vec();
    hybrid.extend_from_slice(&["--percentile", "hybrid"]);
    let out = trex(&hybrid);
    assert!(out.status.success(), "{}", stderr(&out));
}

#[test]
fn an_aggregate_naming_no_single_capture_is_refused() {
    // A slice of text is not a value to sum, and a composite names two.
    for spec in ["${s:upper}", "${h}/${s}", "${nosuch}"] {
        let out = trex(&["count-by", "\\W:h \\Z:s", "${h}", "--text", SIZES, "--sum", spec]);
        assert!(!out.status.success(), "{spec} should be refused: {}", stdout(&out));
        assert!(stderr(&out).contains("--sum"), "{spec}: {}", stderr(&out));
    }
}

#[test]
fn a_bad_method_or_form_names_the_word_back() {
    for (flag, bad) in [("--percentile", "median"), ("--avg-form", "decimal")] {
        let out =
            trex(&["count-by", "\\Z:s", "${s}", "--text", SIZES, "--sum", "${s}", flag, bad]);
        assert!(!out.status.success(), "{flag} {bad} should fail");
        let said = stderr(&out);
        assert!(said.contains(bad), "{flag}: {said}");
        assert!(said.contains(flag), "{flag}: {said}");
    }
}

#[test]
fn the_json_report_carries_the_columns() {
    let out = ok(&[
        "count-by", "\\W:h \\Z:s", "${h}", "--text", SIZES, "--sum", "${s}", "--json",
    ]);
    assert!(out.contains("\"--sum s\""), "{out}");
    assert!(out.contains("7000"), "{out}");
}

/// A pattern, its text, the flags of the columns, the cells of the row and a
/// part of the JSON report.
type Case = (&'static str, &'static str, &'static [&'static str], &'static [&'static str], &'static str);

/// A table prints every kind of value in its usual written form, without the
/// quotes and the braces of its JSON form, which `--json` still prints.
#[test]
fn a_table_prints_each_kind_of_value_in_its_written_form() {
    let cases: [Case; 6] = [
        ("\\W:k \\$:v", "a $120.50 a $35.25", &["--sum", "--max", "--avg"], &["155.75", "120.5", "77.875"], "\"--sum v\":\"155.75\""),
        ("\\W:k \\%:v", "a 5.5% a 3%", &["--sum", "--max"], &["8.5", "5.5"], "\"--max v\":\"5.5\""),
        ("\\W:k \\V:v", "a v1.2.3 a v1.10.0", &["--min", "--max"], &["1.2.3", "1.10.0"], "\"--min v\":{\"parts\": [1, 2, 3]}"),
        ("\\W:k \\I:v", "a 10.0.0.7 a 10.0.0.12", &["--min", "--max"], &["10.0.0.7", "10.0.0.12"], "\"--min v\":\"167772167\""),
        (
            "\\W:k \\T:v",
            "a 2026-10-08T09:00:01Z a 2026-10-08T09:00:02.5+02:00",
            &["--min", "--max"],
            &["2026-10-08T09:00:02.5+02:00", "2026-10-08T09:00:01Z"],
            "\"--max v\":1791450001",
        ),
        (
            "\\W:k \\{quantity}:v",
            "a 5 kg a 2 kg a 30 kg",
            &["--sum", "--min", "--avg", "--p50"],
            &["37000 g", "2000 g", "12333.(3) g", "5000 g"],
            "\"--sum v\":37000",
        ),
    ];
    for (pattern, text, flags, cells, json) in cases {
        let mut args = vec!["count-by", pattern, "${k}", "--text", text];
        for flag in flags {
            args.extend([*flag, "${v}"]);
        }
        let table = ok(&args);
        let row = table.lines().nth(1).expect("the row of the key");
        let printed: Vec<&str> = row.split("  ").map(str::trim).filter(|cell| !cell.is_empty()).skip(2).collect();
        assert_eq!(printed, cells, "{table}");
        args.push("--json");
        let report = ok(&args);
        assert!(report.contains(json), "{report}");
    }
}

/// A run that gives no key reads its file name as the key: the error names the
/// file. A key of fixed text that is not a file name is one row for all.
#[test]
fn a_file_name_read_as_the_key_is_refused() {
    let path = std::env::temp_dir().join(format!("trex-aggregates-no-key-{}.txt", std::process::id()));
    std::fs::write(&path, "a 1\nb 2\n").expect("the input writes");
    let file = path.to_str().expect("the path is UTF-8");
    let missing = trex(&["top", "\\W", file]);
    let fixed = trex(&["count-by", "\\N:n", "all numbers", file, "--sum", "${n}"]);
    std::fs::remove_file(&path).expect("the input is removed");
    assert!(!missing.status.success(), "{}", stdout(&missing));
    let said = format!("trex top: '{file}' is read as the key, and it is the name of a file; give a key such as '${{0}}' before the files\n");
    assert_eq!(stderr(&missing).replace("\r\n", "\n"), said);
    assert_eq!(stdout(&fixed), "             count  --sum n\nall numbers      2        3\n", "{}", stderr(&fixed));
}

/// Quantities of two families have no sum, no average and no order, and a
/// message names the families and the key.
#[test]
fn quantities_of_two_families_have_no_total() {
    let text = "a 5 kg a 3 GHz b 2 kg";
    let out = trex(&["count-by", "\\W:k \\{quantity}:v", "${k}", "--text", text, "--sum", "${v}", "--max", "${v}"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "     count  --sum v  --max v\na        2        -        -\nb        1   2000 g   2000 g\n");
    let why = "has no value for 1 of 2 keys: 'a' has quantities of different families, as mass and frequency; \
               add {family:mass} to the pattern to use one family";
    assert_eq!(stderr(&out).replace("\r\n", "\n"), format!("trex: --sum v {why}\ntrex: --max v {why}\n"));
    let one = ok(&["count-by", "\\W:k \\{quantity}{family:mass}:v", "${k}", "--text", text, "--sum", "${v}"]);
    assert_eq!(one, "     count  --sum v\na        1   5000 g\nb        1   2000 g\n");
}

#[test]
fn a_table_with_no_aggregate_writes_the_count_after_the_key() {
    // The rows a caller asking for no aggregate sees: no heading, no columns,
    // the count straight after the key.
    let plain = ok(&["count-by", "\\W:h \\Z:s", "${h}", "--text", SIZES]);
    assert_eq!(plain, "alpha  3\nbeta   1\n");
}

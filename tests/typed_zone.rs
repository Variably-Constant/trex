//! A naive timestamp read in the zone the process sets. The zone is a
//! process-wide setting, so this test is a process of its own: the tests in
//! tests/typed_predicates.rs read naive timestamps in UTC while they run.

use trex::{parse, scan};

/// The instant the test reads: 2026-09-15T00:00:00Z, UTC.
const NOW: i64 = 1_789_430_400;

#[test]
fn a_naive_timestamp_takes_the_zone_the_process_sets() {
    trex::set_now(Some(NOW));
    trex::set_tz_offset(0);
    let log = "2026-09-14T23:30:00 late\n";
    let pat = parse("\\T{age<1h}").unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(scan(&pat, log.as_bytes()).len(), 1, "read as UTC it is half an hour old");
    // Read as +02:00 it is 21:30Z, two and a half hours old.
    trex::set_tz_offset(7200);
    let pat = parse("\\T{age<1h}").unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(scan(&pat, log.as_bytes()).len(), 0);
    trex::set_tz_offset(0);
}

//! Where the library's own messages go while it runs: a device call that
//! failed and was answered on the host, a spill file that could not be
//! removed, a resident's trouble with its folders. Each is said as a line on
//! the standard error unless a program has set a sink for them with
//! [`set_sink`], which then takes each message, its text without a newline.
//! The `trex` command sets one that first writes the lines it has printed, so
//! a message reads after them where both streams go to one place.

use crate::set_once::SetOnce;

/// The sink a program set for the messages, set at most once.
static SINK: SetOnce<fn(&str)> = SetOnce::new();

/// Hand every message said from now on to `sink`.
///
/// # Errors
///
/// `sink` itself, given back, where a sink was set before.
pub fn set_sink(sink: fn(&str)) -> Result<(), fn(&str)> {
    SINK.set(sink)
}

/// Say `message`: to the sink a program set, or as a line on the standard
/// error where none was set.
pub fn say(message: std::fmt::Arguments<'_>) {
    match SINK.get() {
        Some(sink) => sink(&message.to_string()),
        None => eprintln!("{message}"),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// How many times the test's sink has been handed the test's own message.
    static HEARD: AtomicUsize = AtomicUsize::new(0);

    /// The message the test says, which no other part of the library says.
    const MARKED: &str = "a message said by the sink's own test";

    /// A sink that counts the test's message and says every other one as the
    /// library says it with no sink, so another test's messages still print.
    fn counting(message: &str) {
        if message == MARKED {
            HEARD.fetch_add(1, Ordering::Relaxed);
        } else {
            eprintln!("{message}");
        }
    }

    #[test]
    fn a_sink_set_takes_each_message_and_a_second_sink_is_given_back() {
        super::set_sink(counting).expect("no other test sets a sink");
        super::say(format_args!("a message said by the sink's {} test", "own"));
        assert_eq!(HEARD.load(Ordering::Relaxed), 1);
        let second: fn(&str) = |_message| {};
        let given_back = super::set_sink(second).expect_err("a sink is set already");
        assert!(std::ptr::fn_addr_eq(given_back, second), "the second sink is the one given back");
        super::say(format_args!("{MARKED}"));
        assert_eq!(HEARD.load(Ordering::Relaxed), 2, "the first sink still takes the messages");
    }
}

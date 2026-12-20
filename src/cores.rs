//! The count of cores this process may run on, read once.
//!
//! The standard library reads the count anew at every call, and on Linux a
//! reading opens the cgroup files beside the affinity mask, some tens of
//! microseconds each. Work is sized by the count at many sites, several in one
//! command, so the count is read once a process and kept.

/// How many threads this process may run at once, as
/// `std::thread::available_parallelism` reads it at the first call; one where
/// the count cannot be read, which the trace names on the ladder "cores".
#[must_use]
pub fn count() -> usize {
    static COUNT: crate::set_once::SetOnce<usize> = crate::set_once::SetOnce::new();
    *COUNT.get_or_build(|| match std::thread::available_parallelism() {
        Ok(threads) => threads.get(),
        Err(why) => {
            crate::trace::rung("cores", "the count of cores cannot be read, so work runs on one", why.to_string().len());
            1
        }
    })
}

#[cfg(test)]
mod tests {
    /// The count is the standard library's, and the same at every call.
    #[test]
    fn the_count_is_read_once_and_kept() {
        let first = super::count();
        assert_eq!(super::count(), first);
        match std::thread::available_parallelism() {
            Ok(threads) => assert_eq!(first, threads.get()),
            Err(why) => assert_eq!(first, 1, "the count cannot be read ({why}), so it is one"),
        }
    }
}

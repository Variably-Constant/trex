//! A thread's held buffers lent out of their thread-local for one call, which come
//! back however the call ends.

/// A thread's held buffers lent out of their thread-local for one call, and put
/// back when this drops: when the call returns, and when an unwind passes it. An
/// unwind then frees none of the buffers, and the thread's next call finds their
/// pages mapped.
pub(crate) struct Lent<W: Default + 'static> {
    home: &'static std::thread::LocalKey<std::cell::Cell<W>>,
    /// The buffers, out of `home` while this lives.
    pub(crate) held: W,
}

impl<W: Default + 'static> Lent<W> {
    /// Take the buffers out of `home`, which has empty ones while this lives.
    pub(crate) fn take(home: &'static std::thread::LocalKey<std::cell::Cell<W>>) -> Lent<W> {
        Lent { home, held: home.take() }
    }

    /// The buffers, moved out for the caller to put back: `home` has empty
    /// ones until then.
    pub(crate) fn keep(mut self) -> W {
        std::mem::take(&mut self.held)
    }
}

impl<W: Default + 'static> Drop for Lent<W> {
    fn drop(&mut self) {
        self.home.set(std::mem::take(&mut self.held));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        static HELD_HERE: std::cell::Cell<Vec<u32>> = const { std::cell::Cell::new(Vec::new()) };
    }

    /// Lent buffers come back to their thread-local when the call returns and
    /// when it unwinds, and stay out when kept.
    #[test]
    fn lent_buffers_come_back_however_the_call_ends() {
        HELD_HERE.set(vec![7; 1000]);
        let returned = {
            let lent = Lent::take(&HELD_HERE);
            lent.held.len()
        };
        assert_eq!(returned, 1000);
        assert_eq!(HELD_HERE.take().len(), 1000, "back after a return");
        HELD_HERE.set(vec![7; 1000]);
        let unwound = std::panic::catch_unwind(|| {
            let lent = Lent::take(&HELD_HERE);
            assert!(HELD_HERE.take().is_empty(), "out while lent");
            panic!("a stop at {}", lent.held.len())
        });
        assert!(unwound.is_err());
        assert_eq!(HELD_HERE.take().len(), 1000, "back after an unwind");
        HELD_HERE.set(vec![7; 1000]);
        let kept = Lent::take(&HELD_HERE).keep();
        assert_eq!(kept.len(), 1000);
        assert!(HELD_HERE.take().is_empty(), "out while kept");
    }
}

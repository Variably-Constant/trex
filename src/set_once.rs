//! A value set at most once and read without waiting on another thread.
//!
//! A [`std::sync::OnceLock`] makes a caller that comes while another is setting
//! it wait for that one to finish, which is a lock. A [`SetOnce`] keeps its
//! value behind one pointer that a set swaps in by compare-and-swap: a set that
//! comes second gives its value back, and a read before any set finds nothing,
//! so no caller ever waits on another.

// The pointer is the one unsafe matter here. It is null or came from
// `Box::into_raw` in `SetOnce::set`, which publishes it with release ordering
// and is the only writer, and only `Drop` and `SetOnce::into_inner`, which own
// the cell, turn it back into a box. So a read through it, with acquire
// ordering, sees the whole value, and the value lives as long as the cell.
#![allow(unsafe_code)]

use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

/// A value set at most once and read without waiting.
pub struct SetOnce<T> {
    /// The value, boxed, or null before a set.
    value: AtomicPtr<T>,
    /// The cell owns a `T`, which it drops.
    owns: PhantomData<T>,
}

// SAFETY: every thread holding a shared cell reads `&T` from it, which needs
// `T: Sync`, and a value set through a shared cell is dropped by whichever
// thread drops the cell, which needs `T: Send`.
unsafe impl<T: Send + Sync> Sync for SetOnce<T> {}

impl<T> SetOnce<T> {
    /// A cell with nothing in it.
    #[must_use]
    pub const fn new() -> Self {
        SetOnce { value: AtomicPtr::new(std::ptr::null_mut()), owns: PhantomData }
    }

    /// The value, once a set has put it there.
    #[must_use]
    pub fn get(&self) -> Option<&T> {
        // SAFETY: by the module's contract the pointer is null or a box's that
        // lives as long as the cell, which `self` borrows.
        unsafe { self.value.load(Ordering::Acquire).as_ref() }
    }

    /// Puts `value` in the cell where nothing is there yet.
    ///
    /// # Errors
    ///
    /// `value` itself, given back, where a set came first.
    pub fn set(&self, value: T) -> Result<(), T> {
        let boxed = Box::into_raw(Box::new(value));
        match self.value.compare_exchange(std::ptr::null_mut(), boxed, Ordering::Release, Ordering::Relaxed) {
            Ok(_empty) => Ok(()),
            // SAFETY: the box was made above and, the swap having failed, never
            // published, so this is its one owner.
            Err(_first) => Err(*unsafe { Box::from_raw(boxed) }),
        }
    }

    /// The value, built by `build` where nothing is there yet. Callers that race
    /// here each build, the first to set is kept and the others' values are
    /// dropped, so a build must be harmless to repeat.
    pub fn get_or_build(&self, build: impl FnOnce() -> T) -> &T {
        if let Some(value) = self.get() {
            return value;
        }
        match self.set(build()) {
            Ok(()) => {}
            // Another caller's value came first, and is the one kept.
            Err(raced) => drop(raced),
        }
        self.get().expect("a value is set, by this caller or one before it")
    }

    /// The value, taking the cell.
    #[must_use]
    pub fn into_inner(mut self) -> Option<T> {
        let value = std::mem::replace(self.value.get_mut(), std::ptr::null_mut());
        // SAFETY: by the module's contract a non-null pointer is a box's, and the
        // cell is owned here and holds null from now on, so the box is taken once.
        (!value.is_null()).then(|| *unsafe { Box::from_raw(value) })
    }
}

impl<T> Default for SetOnce<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Drop for SetOnce<T> {
    fn drop(&mut self) {
        let value = *self.value.get_mut();
        if !value.is_null() {
            // SAFETY: as in `into_inner`: the cell is owned here, so the box is
            // taken once.
            drop(unsafe { Box::from_raw(value) });
        }
    }
}

/// A value one caller builds, read without waiting: the first caller to ask
/// takes the build, and a caller that comes while it builds goes on without
/// the value rather than wait for it. For a value whose build claims what two
/// builders must not both claim, such as a device. A build that panics leaves
/// the cell empty for good.
pub struct ClaimOnce<T> {
    /// The value, once the caller that took the build has set it.
    value: SetOnce<T>,
    /// Whether a caller has taken the build.
    claimed: AtomicBool,
}

impl<T> ClaimOnce<T> {
    /// A cell nobody has built.
    #[must_use]
    pub const fn new() -> Self {
        ClaimOnce { value: SetOnce::new(), claimed: AtomicBool::new(false) }
    }

    /// The value, once the caller that took the build has set it.
    #[must_use]
    pub fn get(&self) -> Option<&T> {
        self.value.get()
    }

    /// The value, built by `build` where no caller has taken the build yet;
    /// `None` for a caller that comes while another is building it.
    pub fn get_or_claim(&self, build: impl FnOnce() -> T) -> Option<&T> {
        if let Some(value) = self.value.get() {
            return Some(value);
        }
        if self.claimed.swap(true, Ordering::AcqRel) {
            return self.value.get();
        }
        let set = self.value.set(build());
        assert!(set.is_ok(), "only the caller that took the build sets the value");
        self.value.get()
    }
}

impl<T> Default for ClaimOnce<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::{ClaimOnce, SetOnce};

    #[test]
    fn the_first_set_is_kept_and_a_second_given_back() {
        let cell = SetOnce::new();
        assert_eq!(cell.get(), None);
        cell.set(1).expect("an empty cell takes the first set");
        assert_eq!(cell.set(2).expect_err("a second set is given back"), 2);
        assert_eq!(cell.get(), Some(&1));
        assert_eq!(cell.get_or_build(|| 3), &1);
        assert_eq!(cell.into_inner(), Some(1));
    }

    #[test]
    fn an_empty_cell_builds_once_asked() {
        let cell = SetOnce::new();
        assert_eq!(cell.get_or_build(|| 7), &7);
        assert_eq!(cell.get(), Some(&7));
        assert_eq!(SetOnce::<u8>::new().into_inner(), None);
    }

    #[test]
    fn racing_sets_keep_one_value_and_give_back_the_rest() {
        let cell = SetOnce::new();
        let kept: usize = std::thread::scope(|scope| {
            let sets: Vec<_> = (0..8_usize)
                .map(|k| {
                    let cell = &cell;
                    scope.spawn(move || match cell.set(k) {
                        Ok(()) => 1,
                        Err(given_back) => {
                            assert_eq!(given_back, k, "a set that comes second gets its own value back");
                            0
                        }
                    })
                })
                .collect();
            sets.into_iter().map(|set| set.join().expect("a set does not panic")).sum()
        });
        assert_eq!(kept, 1);
        assert!(cell.get().is_some_and(|k| *k < 8));
    }

    #[test]
    fn a_value_is_dropped_once_with_its_cell() {
        let held = std::rc::Rc::new(());
        let cell = SetOnce::new();
        cell.set(std::rc::Rc::clone(&held)).expect("an empty cell takes the first set");
        assert_eq!(std::rc::Rc::strong_count(&held), 2);
        drop(cell);
        assert_eq!(std::rc::Rc::strong_count(&held), 1);
    }

    #[test]
    fn a_caller_that_comes_while_another_builds_goes_on_without_the_value() {
        use std::sync::atomic::{AtomicU8, Ordering};
        let cell = ClaimOnce::new();
        let stage = AtomicU8::new(0);
        let wait_for = |want: u8| {
            while stage.load(Ordering::Acquire) != want {
                std::thread::yield_now();
            }
        };
        std::thread::scope(|scope| {
            let builder = scope.spawn(|| {
                cell.get_or_claim(|| {
                    stage.store(1, Ordering::Release);
                    wait_for(2);
                    5
                })
                .copied()
            });
            wait_for(1);
            assert_eq!(cell.get_or_claim(|| 6), None, "the build is taken, and nobody waits for it");
            stage.store(2, Ordering::Release);
            assert_eq!(builder.join().expect("the build does not panic"), Some(5));
        });
        assert_eq!(cell.get_or_claim(|| 7), Some(&5));
    }
}

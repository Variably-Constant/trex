//! Elements written past a sink's length, into room made ahead.
//!
//! A decoder's loop appends through a [`Writer`], which holds the first
//! element's place, the count written and the room as values of its own, so
//! the loop keeps them in registers, and which hands the count back when it
//! is done. A match is a copy of bytes written earlier, made in steps that
//! may write a few bytes past its end, into room the writer has seen to.
//! What it appends to is a [`Sink`]: a vector, or a
//! [`Buffer`](crate::spill::Buffer), whose bytes may be in address space
//! reserved ahead. Where the system refuses the memory for more room, the
//! writer appends nothing and says what was refused, a [`Refused`].
//!
//! Writing past a length is unsafe code, which this module allows; each block
//! states what makes it sound, and Miri runs the module's tests.

#![allow(unsafe_code)]

use crate::spill::Refused;

/// What a [`Writer`] appends to. It gives the writer the first element's
/// place, the count written and the room, makes more room when the writer
/// runs out, and takes the count written back.
pub(crate) trait Sink {
    /// What it holds.
    type Item: Copy;

    /// The first element's place, how many elements are written and how
    /// many have room.
    fn parts(&mut self) -> (*mut Self::Item, usize, usize);

    /// Takes `len` elements as written, makes room for `more` past them, and
    /// gives the first element's place and the room now.
    ///
    /// # Errors
    ///
    /// [`Refused::Memory`] where the system refuses the memory for the room,
    /// with the `len` elements taken and the place and the room as they
    /// were.
    ///
    /// # Safety
    ///
    /// The first `len` elements from the place this sink last gave are
    /// written, and `len` is no more than the room it gave.
    unsafe fn grown(&mut self, len: usize, more: usize) -> Result<(*mut Self::Item, usize), Refused>;

    /// Takes `len` elements as written.
    ///
    /// # Safety
    ///
    /// As [`Sink::grown`].
    unsafe fn written(&mut self, len: usize);
}

impl<T: Copy> Sink for Vec<T> {
    type Item = T;

    fn parts(&mut self) -> (*mut T, usize, usize) {
        (self.as_mut_ptr(), self.len(), self.capacity())
    }

    unsafe fn grown(&mut self, len: usize, more: usize) -> Result<(*mut T, usize), Refused> {
        // SAFETY: the first `len` elements are written, inside the capacity,
        // by the caller's contract.
        unsafe { self.set_len(len) };
        crate::spill::grow(self, more, false)?;
        Ok((self.as_mut_ptr(), self.capacity()))
    }

    unsafe fn written(&mut self, len: usize) {
        // SAFETY: the first `len` elements are written, inside the capacity,
        // by the caller's contract.
        unsafe { self.set_len(len) };
    }
}

/// A sink appended to through a pointer. `len` elements are written and
/// `cap` have room. The sink's own length is set by [`Writer::finish`]. A
/// writer dropped without it leaves the sink holding what it held and what
/// was written before the writer last made room. The places past `len`,
/// inside the room, may hold what a copy's steps wrote past it; they are no
/// part of the sink until written again and counted.
pub(crate) struct Writer<'s, S: Sink> {
    sink: &'s mut S,
    ptr: *mut S::Item,
    len: usize,
    cap: usize,
}

/// Hands `sink` the `len` elements written, has it make room for `more` past
/// them, and gives its first element's place and its room.
///
/// # Errors
///
/// [`Refused::Memory`] where the system refuses the memory, with the place
/// and the room as they were.
#[cold]
#[inline(never)]
fn try_grown<S: Sink>(sink: &mut S, len: usize, more: usize) -> Result<(*mut S::Item, usize), Refused> {
    // SAFETY: the writer has written the first `len` elements from the place
    // the sink last gave, inside the room it gave.
    unsafe { sink.grown(len, more) }
}

impl<'s, S: Sink> Writer<'s, S> {
    /// A writer that appends to `sink`.
    pub(crate) fn new(sink: &'s mut S) -> Self {
        let (ptr, len, cap) = sink.parts();
        Writer { sink, ptr, len, cap }
    }

    /// How many elements are written.
    #[inline(always)]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// The elements written, in order.
    #[inline(always)]
    pub(crate) fn as_slice(&self) -> &[S::Item] {
        // SAFETY: the sink's place is valid for its room, of which the first
        // `len` elements are written, and `len` never passes what was
        // written. The writer holds the sink's only borrow, and the slice
        // borrows the writer, so nothing writes the elements while the slice
        // lives.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    /// Appends `value`.
    ///
    /// # Errors
    ///
    /// [`Refused::Memory`] where the sink could not make room, with nothing
    /// appended.
    #[inline(always)]
    pub(crate) fn try_push(&mut self, value: S::Item) -> Result<(), Refused> {
        if self.len == self.cap {
            (self.ptr, self.cap) = try_grown(self.sink, self.len, 1)?;
        }
        // SAFETY: `len < cap`, so the place is inside the room.
        unsafe { self.ptr.add(self.len).write(value) };
        self.len += 1;
        Ok(())
    }

    /// Appends `values`, in order, by one copy.
    ///
    /// # Errors
    ///
    /// [`Refused::Memory`] where the sink could not make room, with nothing
    /// appended.
    #[inline(always)]
    pub(crate) fn try_extend_from_slice(&mut self, values: &[S::Item]) -> Result<(), Refused> {
        if self.cap - self.len < values.len() {
            (self.ptr, self.cap) = try_grown(self.sink, self.len, values.len())?;
        }
        // SAFETY: the `values.len()` places from `len` are inside the room,
        // and `values` is borrowed apart from the sink, which the writer
        // holds alone, so the two do not overlap.
        unsafe { std::ptr::copy_nonoverlapping(values.as_ptr(), self.ptr.add(self.len), values.len()) };
        self.len += values.len();
        Ok(())
    }

    /// Appends `count` values in order, each the next one `next` gives, into
    /// room made for all of them first: a run whose values are each a write
    /// through one place that moves on, with no check of the room, so the
    /// loop that reads them keeps no length and no room of its own.
    ///
    /// # Errors
    ///
    /// What `refused` makes of [`Refused::Memory`] where the sink could not
    /// make the room, with nothing appended; the first error `next` gives,
    /// with the values before it appended.
    #[inline(always)]
    pub(crate) fn try_extend_with<E>(&mut self, count: usize, refused: impl FnOnce(Refused) -> E, mut next: impl FnMut() -> Result<S::Item, E>) -> Result<(), E> {
        if self.cap - self.len < count {
            (self.ptr, self.cap) = try_grown(self.sink, self.len, count).map_err(refused)?;
        }
        // SAFETY: the `count` places from `len` are inside the room, and each
        // is written once, in order, before `len` counts it; `next` cannot
        // reach the writer, which this call borrows alone.
        unsafe {
            let start = self.ptr.add(self.len);
            let end = start.add(count);
            let mut at = start;
            while at < end {
                match next() {
                    Ok(value) => {
                        at.write(value);
                        at = at.add(1);
                    }
                    Err(e) => {
                        self.len += at.offset_from_unsigned(start);
                        return Err(e);
                    }
                }
            }
        }
        self.len += count;
        Ok(())
    }

    /// Sets the sink's length to what was written.
    pub(crate) fn finish(self) {
        // SAFETY: the first `len` elements are written, inside the room.
        unsafe { self.sink.written(self.len) };
    }
}

/// How many bytes past a copy its steps may write: a copy whose source
/// starts sixteen bytes back or more makes a first step of sixteen bytes
/// whatever its length, none included, and one no longer than its distance
/// goes on sixteen bytes a step.
pub(crate) const OVERRUN: usize = 16;

/// For a copy from `distance` bytes back, one to seven, by its distance:
/// how far past the source's start the copy's fifth to eighth bytes are
/// read, four less a multiple of `distance` and no more than `distance`, so
/// each is read from a byte at its own place in the pattern that is written
/// already.
const SPREAD_IN: [usize; 8] = [0, 1, 2, 1, 0, 4, 4, 4];

/// For a copy from `distance` bytes back, one to seven: how far back its
/// ninth to sixteenth bytes are read, the smallest multiple of `distance`
/// that is eight or more.
const STEP8_BACK: [usize; 8] = [0, 8, 8, 9, 8, 10, 12, 14];

/// For a copy from `distance` bytes back, one to seven: how far back each
/// sixteen bytes after its sixteenth are read, the smallest multiple of
/// `distance` that is sixteen or more.
const STEP16_BACK: [usize; 8] = [0, 16, 16, 18, 16, 20, 18, 21];

/// How many bytes a copy from one to seven bytes back writes in steps of
/// eight and sixteen before its steps double: a short match is copied in
/// those steps alone, and a long run past them in steps that grow as a copy
/// of its own pattern doubles.
const STEPPED: usize = 64;

/// For a copy from `distance` bytes back, one to seven: how far back the
/// first of its doubling steps reads, the largest multiple of `distance`
/// that is sixteen or under, all of it bytes the copy has written already.
const DOUBLE_FROM: [usize; 8] = [0, 16, 16, 15, 16, 15, 12, 14];

impl<S: Sink<Item = u8>> Writer<'_, S> {
    /// Appends `count` bytes copied from `distance` bytes back, in order,
    /// so a copy that overlaps what it copies repeats it.
    ///
    /// # Errors
    ///
    /// [`Refused::Memory`] where the sink could not make room, with nothing
    /// appended.
    ///
    /// # Panics
    ///
    /// If `distance` is zero or reaches before the first byte.
    #[inline(always)]
    pub(crate) fn try_copy_back(&mut self, distance: usize, count: usize) -> Result<(), Refused> {
        assert!(distance != 0 && distance <= self.len, "a copy from before the first byte");
        // Room for the copy and for the bytes its steps may write past it.
        if self.cap - self.len < count + OVERRUN {
            (self.ptr, self.cap) = try_grown(self.sink, self.len, count + OVERRUN)?;
        }
        // SAFETY: the `count + OVERRUN` places from `len` are inside the
        // room. Every byte read is one written before: the source starts
        // `distance` back, at or after the first byte, and each step reads
        // no further than the bytes the steps before it wrote. A step's
        // source ends where its destination starts or before, so the two
        // never overlap. With the source sixteen bytes back or more the first
        // step is sixteen bytes, and with it eight back or more eight, made
        // whatever the count, none included: it reads only bytes before the
        // copy. A copy longer than that step and no longer than its distance
        // goes on in steps of the same size; each byte it keeps is read from
        // before the copy, and what a step reads from inside the copy lands
        // past its end. A copy longer than its distance from eight bytes back
        // or more is copied from its source in steps that double: the first
        // `distance` bytes, the first step's again among them, then each step
        // as many as the source holds before the step's destination,
        // `distance` and the bytes already copied. A copy from one to seven
        // bytes back writes its first eight bytes whatever the count, four one
        // at a time and four read from `SPREAD_IN` past the source's start,
        // which the first four have written where they reach past it; then
        // eight read from `STEP8_BACK` back and sixteen a step from
        // `STEP16_BACK` back, each the smallest multiple of `distance` that
        // reaches past what its step writes, so it reads the copy's own
        // pattern and nothing before the source. Past `STEPPED` bytes its
        // steps double: the first reads from `DOUBLE_FROM` back, and each
        // after it from twice as far back as the one before, each as many
        // bytes as it reads back and no more than are left. Every step reads
        // a multiple of `distance` back, from bytes the copy has written,
        // since the steps before it wrote at least as many as it reads back,
        // and its source ends where its destination starts.
        unsafe {
            let to = self.ptr.add(self.len);
            let from = to.sub(distance);
            'steps: {
                if distance >= 16 {
                    to.cast::<u128>().write_unaligned(from.cast::<u128>().read_unaligned());
                    if count <= 16 {
                        break 'steps;
                    }
                    if count <= distance {
                        let mut i = 16;
                        while i < count {
                            let word = from.add(i).cast::<u128>().read_unaligned();
                            to.add(i).cast::<u128>().write_unaligned(word);
                            i += 16;
                        }
                        break 'steps;
                    }
                } else if distance >= 8 {
                    to.cast::<u64>().write_unaligned(from.cast::<u64>().read_unaligned());
                    if count <= 8 {
                        break 'steps;
                    }
                    if count <= distance {
                        let mut i = 8;
                        while i < count {
                            let word = from.add(i).cast::<u64>().read_unaligned();
                            to.add(i).cast::<u64>().write_unaligned(word);
                            i += 8;
                        }
                        break 'steps;
                    }
                } else {
                    for k in 0..4 {
                        to.add(k).write(from.add(k).read());
                    }
                    to.add(4).cast::<u32>().write_unaligned(from.add(SPREAD_IN[distance]).cast::<u32>().read_unaligned());
                    if count <= 8 {
                        break 'steps;
                    }
                    to.add(8).cast::<u64>().write_unaligned(to.add(8).sub(STEP8_BACK[distance]).cast::<u64>().read_unaligned());
                    if count <= 16 {
                        break 'steps;
                    }
                    let back = STEP16_BACK[distance];
                    let stepped = count.min(STEPPED);
                    let mut i = 16;
                    while i < stepped {
                        let word = to.add(i).sub(back).cast::<u128>().read_unaligned();
                        to.add(i).cast::<u128>().write_unaligned(word);
                        i += 16;
                    }
                    let mut step = DOUBLE_FROM[distance];
                    while i < count {
                        let n = (count - i).min(step);
                        std::ptr::copy_nonoverlapping(to.add(i).sub(step), to.add(i), n);
                        i += n;
                        step += step;
                    }
                    break 'steps;
                }
                let mut copied = 0;
                while copied < count {
                    let n = (count - copied).min(distance + copied);
                    std::ptr::copy_nonoverlapping(from, to.add(copied), n);
                    copied += n;
                }
            }
        }
        self.len += count;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{OVERRUN, STEPPED, Sink, Writer};
    use crate::spill::{Buffer, Refused};

    /// A buffer of no bytes in a megabyte of reserved address space, none of
    /// it backed by memory, whatever room is asked.
    fn reserved(_room: usize) -> Buffer {
        Buffer::reserved(1 << 20).expect("address space for a megabyte")
    }

    /// Runs `$test`, a test of the writer that takes a sink's kind in words
    /// and what makes an empty sink of bytes with room for a count, over
    /// every kind of sink of bytes.
    macro_rules! over_each_sink {
        ($test:ident) => {
            $test("a vector", Vec::<u8>::with_capacity);
            $test("a buffer in a vector", Buffer::with_capacity);
            $test("a buffer in reserved address space", reserved);
        };
    }

    /// A sink of bytes that a test fills by one copy before it makes a
    /// writer over it.
    trait Fill: Sink<Item = u8> + AsRef<[u8]> {
        /// Appends `bytes`.
        fn fill(&mut self, bytes: &[u8]);
    }

    impl Fill for Vec<u8> {
        fn fill(&mut self, bytes: &[u8]) {
            self.extend_from_slice(bytes);
        }
    }

    impl Fill for Buffer {
        fn fill(&mut self, bytes: &[u8]) {
            self.extend_from_slice(bytes);
        }
    }

    /// A writer appends what `try_push` and `try_copy_back` are given: a
    /// copy that does not overlap, one that repeats a byte and one that
    /// repeats a longer stretch, from any room. The sink holds it after
    /// `finish`.
    fn appends_what_a_byte_at_a_time_copy_makes<S: Sink<Item = u8> + AsRef<[u8]>>(kind: &str, with_room: impl Fn(usize) -> S) {
        // Each row: the bytes pushed first, how far back the copy reads, and
        // how many bytes it appends.
        let rows: [(&[u8], usize, usize); 8] =
            [(b"abcdef", 6, 6), (b"abcdef", 6, 3), (b"abcdef", 1, 9), (b"abcdef", 2, 9), (b"abcdef", 3, 300), (b"abcdef", 5, 7), (b"abcdef", 4, 258), (b"a", 1, 258)];
        for (first, distance, count) in rows {
            let mut expected = first.to_vec();
            for _ in 0..count {
                let b = expected[expected.len() - distance];
                expected.push(b);
            }
            for room in [0, 1, first.len(), first.len() + count, 4096] {
                let mut made = with_room(room);
                let mut writer = Writer::new(&mut made);
                for &b in first {
                    writer.try_push(b).expect("room the system gives");
                }
                writer.try_copy_back(distance, count).expect("room the system gives");
                assert_eq!(writer.len(), expected.len(), "{kind}: distance {distance}, count {count}, room {room}");
                writer.finish();
                assert_eq!(made.as_ref(), expected, "{kind}: distance {distance}, count {count}, room {room}");
            }
        }
    }

    #[test]
    fn a_writer_appends_what_a_byte_at_a_time_copy_makes() {
        over_each_sink!(appends_what_a_byte_at_a_time_copy_makes);
    }

    /// A writer reads back what it wrote through each of its forms, from any
    /// room, and again after the sink has grown, which moves a vector's
    /// bytes.
    fn reads_back_what_it_wrote<S: Sink<Item = u8> + AsRef<[u8]>>(kind: &str, with_room: impl Fn(usize) -> S) {
        for room in [0, 1, 7, 64] {
            let mut made = with_room(room);
            let mut writer = Writer::new(&mut made);
            let mut expected: Vec<u8> = Vec::new();
            assert_eq!(writer.as_slice(), expected.as_slice(), "{kind}: room {room}, nothing written");
            writer.try_push(b'a').expect("room the system gives");
            expected.push(b'a');
            assert_eq!(writer.as_slice(), expected.as_slice(), "{kind}: room {room}, after a push");
            writer.try_extend_from_slice(b"bcdefghij").expect("room the system gives");
            expected.extend_from_slice(b"bcdefghij");
            assert_eq!(writer.as_slice(), expected.as_slice(), "{kind}: room {room}, after a slice");
            writer.try_copy_back(3, 40).expect("room the system gives");
            for _ in 0..40 {
                let b = expected[expected.len() - 3];
                expected.push(b);
            }
            assert_eq!(writer.as_slice(), expected.as_slice(), "{kind}: room {room}, after a copy");
            writer.try_extend_from_slice(&[7u8; 300]).expect("room the system gives");
            expected.extend_from_slice(&[7u8; 300]);
            assert_eq!(writer.as_slice(), expected.as_slice(), "{kind}: room {room}, after a growth");
            writer.finish();
            assert_eq!(made.as_ref(), expected.as_slice(), "{kind}: room {room}, the sink");
        }
    }

    #[test]
    fn a_writer_reads_back_what_it_wrote_through_every_form_and_after_growth() {
        over_each_sink!(reads_back_what_it_wrote);
    }

    /// A copy whose source starts sixteen bytes back or more makes a first
    /// step of sixteen bytes, and one starting eight to fifteen back a first
    /// step of eight, whatever the count, none included; a copy no longer
    /// than its distance goes on in steps of that size, and a longer one in
    /// steps that double. One starting one to seven back writes its first
    /// eight bytes whatever the count, then eight more and sixteen a step.
    /// The sink holds exactly what a byte-at-a-time copy makes, whatever the
    /// count and the room to spare, and a byte pushed after the copy lands
    /// right after it.
    fn copies_in_steps_and_makes_no_other_bytes<S: Fill>(kind: &str, with_room: impl Fn(usize) -> S) {
        let first: Vec<u8> = (0..300u32).map(|k| (k * 7 + 3) as u8).collect();
        for distance in [1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 16, 17, 32, 300] {
            for count in 0..=40 {
                let mut expected = first.clone();
                for _ in 0..count {
                    let b = expected[expected.len() - distance];
                    expected.push(b);
                }
                expected.push(0xA5);
                for spare in [0, count, count + OVERRUN, 64] {
                    let mut made = with_room(first.len() + spare);
                    made.fill(&first);
                    let mut writer = Writer::new(&mut made);
                    writer.try_copy_back(distance, count).expect("room the system gives");
                    writer.try_push(0xA5).expect("room the system gives");
                    writer.finish();
                    assert_eq!(made.as_ref(), expected, "{kind}: distance {distance}, count {count}, spare {spare}");
                }
            }
        }
    }

    #[test]
    fn a_writer_copies_in_steps_of_eight_and_sixteen_and_makes_no_other_bytes() {
        over_each_sink!(copies_in_steps_and_makes_no_other_bytes);
    }

    /// A copy longer than its distance, at every distance from 1 to 16 and
    /// at every count from one past the distance to two past three times
    /// it, and at 258 and 300, repeats the bytes it starts from as a
    /// byte-at-a-time copy does, from every room to spare, and a byte pushed
    /// after it lands right after it.
    fn copies_longer_than_their_distance_repeat_them<S: Fill>(kind: &str, with_room: impl Fn(usize) -> S) {
        let first: Vec<u8> = (0..40u32).map(|k| (k * 11 + 1) as u8).collect();
        for distance in 1..=16 {
            for count in (distance + 1..=distance * 3 + 2).chain([258, 300]) {
                let mut expected = first.clone();
                for _ in 0..count {
                    let b = expected[expected.len() - distance];
                    expected.push(b);
                }
                expected.push(0xA5);
                for spare in [0, count, count + OVERRUN] {
                    let mut made = with_room(first.len() + spare);
                    made.fill(&first);
                    let mut writer = Writer::new(&mut made);
                    writer.try_copy_back(distance, count).expect("room the system gives");
                    writer.try_push(0xA5).expect("room the system gives");
                    writer.finish();
                    assert_eq!(made.as_ref(), expected, "{kind}: distance {distance}, count {count}, spare {spare}");
                }
            }
        }
    }

    #[test]
    fn a_writer_copies_a_run_longer_than_its_distance_as_a_byte_at_a_time_copy_does() {
        over_each_sink!(copies_longer_than_their_distance_repeat_them);
    }

    /// A copy from one to seven bytes back longer than its stepped stretch
    /// goes on in steps that double. At every count from a little under the
    /// stretch's end to several doublings past it, and at runs of thousands
    /// of bytes, it makes what a byte-at-a-time copy makes, from every room
    /// to spare, and a byte pushed after it lands right after it. Under Miri
    /// the counts are those of the first doublings and one long run.
    fn copies_long_runs_from_under_eight_back<S: Fill>(kind: &str, with_room: impl Fn(usize) -> S) {
        let first: Vec<u8> = (0..40u32).map(|k| (k * 11 + 1) as u8).collect();
        let counts: Vec<usize> = if cfg!(miri) {
            (STEPPED - 1..=STEPPED + 40).chain([300]).collect()
        } else {
            (STEPPED - 17..=STEPPED + 300).chain([1023, 1024, 1025, 4096, 4111, 10_007]).collect()
        };
        for distance in 1..=7 {
            for &count in &counts {
                let mut expected = first.clone();
                for _ in 0..count {
                    let b = expected[expected.len() - distance];
                    expected.push(b);
                }
                expected.push(0xA5);
                for spare in [0, count, count + OVERRUN] {
                    let mut made = with_room(first.len() + spare);
                    made.fill(&first);
                    let mut writer = Writer::new(&mut made);
                    writer.try_copy_back(distance, count).expect("room the system gives");
                    writer.try_push(0xA5).expect("room the system gives");
                    writer.finish();
                    assert_eq!(made.as_ref(), expected, "{kind}: distance {distance}, count {count}, spare {spare}");
                }
            }
        }
    }

    #[test]
    fn a_writer_copies_a_long_run_from_one_to_seven_bytes_back_as_a_byte_at_a_time_copy_does() {
        over_each_sink!(copies_long_runs_from_under_eight_back);
    }

    /// A writer appends a slice of any length, none included, where its last
    /// element ends, from any room; what is pushed or copied after the slice
    /// lands right after it, a copy may read the slice's bytes, and the sink
    /// holds it all after `finish`. Elements of four bytes are appended the
    /// same way.
    #[test]
    fn a_writer_appends_a_slice_and_what_follows_lands_after_it() {
        fn appends<S: Sink<Item = u8> + AsRef<[u8]>>(kind: &str, with_room: impl Fn(usize) -> S) {
            let run: Vec<u8> = (0..700u32).map(|k| (k * 13 + 5) as u8).collect();
            for room in [0, 1, 16, 699, 700, 4096] {
                for len in [0, 1, 15, 16, 17, 700] {
                    let mut expected = vec![b'<'];
                    expected.extend_from_slice(&run[..len]);
                    expected.push(b'>');
                    expected.extend_from_slice(&run[len..]);
                    for _ in 0..40 {
                        let b = expected[expected.len() - 702];
                        expected.push(b);
                    }
                    let mut made = with_room(room);
                    let mut writer = Writer::new(&mut made);
                    writer.try_push(b'<').expect("room the system gives");
                    writer.try_extend_from_slice(&run[..len]).expect("room the system gives");
                    writer.try_extend_from_slice(&[]).expect("no room to make");
                    writer.try_push(b'>').expect("room the system gives");
                    writer.try_extend_from_slice(&run[len..]).expect("room the system gives");
                    writer.try_copy_back(702, 40).expect("room the system gives");
                    assert_eq!(writer.len(), expected.len(), "{kind}: a slice of {len}, room {room}");
                    writer.finish();
                    assert_eq!(made.as_ref(), expected, "{kind}: a slice of {len}, room {room}");
                }
            }
        }
        over_each_sink!(appends);
        let mut entries: Vec<u32> = vec![7];
        let mut writer = Writer::new(&mut entries);
        writer.try_extend_from_slice(&[1, 2, 3]).expect("room the system gives");
        writer.try_push(9).expect("room the system gives");
        writer.finish();
        assert_eq!(entries, [7, 1, 2, 3, 9]);
    }

    /// A writer appends a run of any length, none included, of the values a
    /// step gives, from any room, as a push at a time appends them; a step
    /// that fails ends the run with the values before it appended and what
    /// follows landing right after them; and a run the sink is refused room
    /// for appends nothing and says what was refused.
    #[test]
    fn a_writer_appends_a_run_as_a_push_at_a_time_does_and_stops_where_a_step_fails() {
        fn runs<S: Sink<Item = u8> + AsRef<[u8]>>(kind: &str, with_room: impl Fn(usize) -> S) {
            let values: Vec<u8> = (0..300u32).map(|k| (k * 29 + 3) as u8).collect();
            for room in [0, 1, 16, 300, 4096] {
                for len in [0, 1, 15, 16, 17, 300] {
                    for fails in [None, Some(0), Some(len / 2)] {
                        let fails = fails.filter(|&at| at < len);
                        let mut made = with_room(room);
                        let mut writer = Writer::new(&mut made);
                        writer.try_push(b'<').expect("room the system gives");
                        let mut next = values[..len].iter().enumerate();
                        let run = writer.try_extend_with(len, |refused| refused.to_string(), || match next.next() {
                            Some((at, _)) if Some(at) == fails => Err(format!("a step fails at {at}")),
                            Some((_, &value)) => Ok(value),
                            None => Err("past the run".to_string()),
                        });
                        let kept = fails.unwrap_or(len);
                        assert_eq!(run, fails.map_or(Ok(()), |at| Err(format!("a step fails at {at}"))), "{kind}: a run of {len}, room {room}");
                        writer.try_push(b'>').expect("room the system gives");
                        let mut expected = vec![b'<'];
                        expected.extend_from_slice(&values[..kept]);
                        expected.push(b'>');
                        assert_eq!(writer.as_slice(), expected.as_slice(), "{kind}: a run of {len} failing at {fails:?}, room {room}");
                        writer.finish();
                        assert_eq!(made.as_ref(), expected, "{kind}: a run of {len} failing at {fails:?}, room {room}");
                    }
                }
            }
        }
        over_each_sink!(runs);
        let mut sink = Ceilinged { bytes: Vec::with_capacity(4), most: 10 };
        let mut writer = Writer::new(&mut sink);
        writer.try_extend_with(8, |refused| refused, || Ok(b'a')).expect("room under the ceiling");
        let mut stepped = 0;
        let refused = writer.try_extend_with(
            3,
            |refused| refused,
            || {
                stepped += 1;
                Ok(b'b')
            },
        );
        assert_eq!((refused, stepped, writer.len()), (Err(Refused::Memory { bytes: 11 }), 0, 8), "the step was not called and nothing was appended");
        writer.finish();
        assert_eq!(sink.bytes, b"aaaaaaaa");
    }

    /// A writer dropped without `finish` leaves a vector whose every byte was
    /// written: the bytes it held, and those written before it last made room.
    #[test]
    fn a_writer_dropped_early_leaves_only_written_bytes() {
        let mut made: Vec<u8> = b"xy".to_vec();
        made.reserve(2);
        let room = made.capacity() - made.len();
        let written: Vec<u8> = (0..=room).map(|k| b'a' + (k % 26) as u8).collect();
        {
            let mut writer = Writer::new(&mut made);
            for &b in &written {
                writer.try_push(b).expect("room the system gives");
            }
        }
        // The last push found the room full, so the vector took the bytes
        // written until then. The byte pushed after them is not in it.
        let mut expected = b"xy".to_vec();
        expected.extend_from_slice(&written[..room]);
        assert_eq!(made, expected);
    }

    /// A writer dropped without `finish` leaves a buffer holding the bytes it
    /// held and those written before the writer last made room, and not the
    /// byte written after: a buffer in a vector, one in reserved address
    /// space with more of it to back, and one whose address space is full,
    /// which moves to a vector.
    #[test]
    fn a_writer_dropped_early_leaves_a_buffer_only_its_written_bytes() {
        let two_steps = Buffer::reserved(2 << 20).expect("address space for two megabytes");
        for (kind, mut made) in [("a vector", Buffer::new()), ("address space with more to back", two_steps), ("address space that is full", reserved(0))] {
            made.extend_from_slice(b"xy");
            // All of the room but three bytes is filled, so the fourth byte
            // pushed finds it full.
            let fill = vec![b'.'; made.capacity() - made.len() - 3];
            made.extend_from_slice(&fill);
            let mut expected = made.to_vec();
            {
                let mut writer = Writer::new(&mut made);
                for b in *b"abcd" {
                    writer.try_push(b).expect("room the system gives");
                }
            }
            expected.extend_from_slice(b"abc");
            assert!(made == expected, "{kind}: {} bytes held where {} were written before the room ran out", made.len(), expected.len());
        }
    }

    #[test]
    #[should_panic(expected = "a copy from before the first byte")]
    fn a_copy_from_before_the_first_byte_is_refused() {
        let mut made: Vec<u8> = Vec::new();
        let mut writer = Writer::new(&mut made);
        writer.try_push(b'a').expect("room the system gives");
        writer.try_copy_back(2, 1).expect("a copy refused before any room is asked");
    }

    /// A sink of bytes in a vector that grows by what is asked alone and is
    /// refused room past `most` bytes, as a system with no more memory
    /// refuses it.
    struct Ceilinged {
        bytes: Vec<u8>,
        most: usize,
    }

    impl Sink for Ceilinged {
        type Item = u8;

        fn parts(&mut self) -> (*mut u8, usize, usize) {
            self.bytes.parts()
        }

        unsafe fn grown(&mut self, len: usize, more: usize) -> Result<(*mut u8, usize), Refused> {
            // SAFETY: the first `len` bytes are written, inside the
            // capacity, by the caller's contract.
            unsafe { self.bytes.set_len(len) };
            if len + more > self.most {
                return Err(Refused::Memory { bytes: len + more });
            }
            self.bytes.reserve_exact(more);
            Ok((self.bytes.as_mut_ptr(), self.bytes.capacity()))
        }

        unsafe fn written(&mut self, len: usize) {
            // SAFETY: as in `grown`.
            unsafe { self.bytes.set_len(len) };
        }
    }

    /// A writer whose sink is refused room says what was refused and appends
    /// nothing: neither a byte pushed, nor a slice, nor a copy. It goes on
    /// where room is had, and its sink holds what it wrote before.
    #[test]
    fn a_writer_refused_room_says_so_and_keeps_what_it_wrote() {
        let mut sink = Ceilinged { bytes: Vec::with_capacity(4), most: 10 };
        let mut writer = Writer::new(&mut sink);
        writer.try_extend_from_slice(b"abcdefgh").expect("room under the ceiling");
        for b in *b"ij" {
            writer.try_push(b).expect("room under the ceiling");
        }
        assert_eq!(writer.try_push(b'k'), Err(Refused::Memory { bytes: 11 }));
        assert_eq!(writer.try_extend_from_slice(b"kl"), Err(Refused::Memory { bytes: 12 }));
        assert_eq!(writer.try_copy_back(3, 2), Err(Refused::Memory { bytes: 10 + 2 + OVERRUN }));
        assert_eq!(writer.len(), 10, "nothing was appended");
        writer.finish();
        assert_eq!(sink.bytes, b"abcdefghij");
        sink.most = 40;
        let mut writer = Writer::new(&mut sink);
        writer.try_copy_back(3, 2).expect("room under the ceiling");
        writer.try_extend_from_slice(b"kl").expect("room under the ceiling");
        writer.finish();
        assert_eq!(sink.bytes, b"abcdefghijhikl");
    }

    /// A vector and a buffer asked for room past what an address counts
    /// refuse it, taking the elements written and keeping their place.
    #[test]
    fn a_writer_s_sinks_refuse_room_past_what_an_address_counts() {
        fn refuses<S: Sink + AsRef<[S::Item]>>(kind: &str, mut sink: S)
        where
            S::Item: PartialEq + std::fmt::Debug,
        {
            let (at, len, room) = sink.parts();
            let held = sink.as_ref()[..len].to_vec();
            // SAFETY: the sink's own length is written, inside its room.
            assert_eq!(unsafe { sink.grown(len, usize::MAX) }, Err(Refused::Memory { bytes: usize::MAX }), "{kind}");
            assert_eq!(sink.parts(), (at, len, room), "{kind}: the place and the room as they were");
            assert_eq!(sink.as_ref(), held, "{kind}: the elements as they were");
        }
        refuses("a vector of bytes", b"abc".to_vec());
        refuses("a vector of four-byte elements", vec![1u32, 2, 3]);
        refuses("a buffer in a vector", Buffer::from(b"abc".to_vec()));
        let mut reserved = reserved(0);
        reserved.extend_from_slice(b"abc");
        refuses("a buffer in reserved address space", reserved);
    }

    /// Zero bytes the allocator gave a vector are the vector's own: it reads
    /// them, writes them, grows past them, shrinks and gives them back, each
    /// with the layout they were given with, which Miri checks.
    #[test]
    fn zero_bytes_from_the_allocator_are_a_vector_s_own() {
        for len in [0, 1, 7, 64, 4097] {
            let mut zeros = match crate::spill::zeroed(len) {
                Ok(zeros) => zeros,
                Err(refused) => panic!("{len} zero bytes: {refused}"),
            };
            assert_eq!((zeros.len(), zeros.capacity()), (len, len));
            assert!(zeros.iter().all(|&b| b == 0), "{len} bytes, each zero");
            for (k, b) in zeros.iter_mut().enumerate() {
                *b = k as u8;
            }
            zeros.extend_from_slice(b"grown");
            let expected: Vec<u8> = (0..len).map(|k| k as u8).chain(*b"grown").collect();
            assert_eq!(zeros, expected);
            zeros.truncate(len / 2);
            zeros.shrink_to_fit();
            assert_eq!(zeros, expected[..len / 2]);
        }
    }
}

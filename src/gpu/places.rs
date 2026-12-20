//! The places a print can start, found on the device over bytes kept there.
//!
//! A resident holds the device, and the files it has searched stay in device
//! memory between asks, so a search of a file it holds reads no file at all: the
//! kernel in `kernels/places.cu` answers with a [`PlaceMap`] across the whole file,
//! and the host reads only the lines around the places it marks. The file's bytes
//! are mapped for the length of an ask and never longer, since on Windows a mapping
//! that outlives one would keep other programs from saving the file.
//!
//! A file is known by its path, its length and when it was last written, so one
//! that changes is read again. Files are held up to [`Device::budget`], half of the
//! device's memory, the least recently searched leaving first, and a file past
//! that is read the normal way: this limits what is kept, never what is searched.

// Mapping a file is the one unsafe act here: the mapping lives no longer than the
// `Found` that owns it, and a file cut short under it is the same hazard any mapped
// read has, which the resident's asker survives by searching for itself.
#![allow(unsafe_code)]

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use cudarc::driver::{CudaSlice, CudaStream, DevicePtr};
use flynnel::gpu_peer::{GpuPeer, GpuPeerConfig, WideKernel, device_memory_in_use};
use memmap2::Mmap;

use crate::byte_search::PlaceMap;
use crate::byte_simd::{PRINT_WIDTH, Prints};
use crate::lattice::{CHUNK, Feeds, FirstNul, Present, Pyramid, Utf8Edges};

/// PTX compiled from `kernels/places.cu` at build time (see `build.rs`).
const PTX: &str = include_str!(env!("TREX_PLACES_PTX"));
/// How many bytes of a file one word of a [`PlaceMap`] covers.
const SLOT_BYTES: usize = PlaceMap::SLOT_BYTES;
/// How many threads a block of the kernel's grid holds.
const BLOCK_THREADS: u32 = 256;
/// How many words `trex_cuts` writes for each chunk.
const CUT_WORDS: usize = 16;

/// What the device reads of a kept file once, for every search of it after: a
/// pyramid of each cut over the file's whole chunks.
#[derive(Debug)]
pub struct Cuts {
    /// The line feeds of a span, shared with a search that streams the file by
    /// the device's places.
    pub feeds: Arc<Pyramid<Feeds>>,
    /// Where a span's first NUL is.
    pub first_nul: Pyramid<FirstNul>,
    /// Which byte values a span holds.
    pub present: Pyramid<Present>,
    /// What a span does to a reader of UTF-8.
    pub utf8: Pyramid<Utf8Edges>,
}

/// The file at `path`, its length, and when it was last written, in ns since the
/// epoch. A write time that cannot be read, the trace saying why, or that is
/// earlier than the epoch is 0 for every version of a file, which leaves the
/// length to tell a changed file from the one held.
fn opened(path: &Path) -> Result<(File, u64, u128), String> {
    let shown = path.display();
    let file = File::open(path).map_err(|e| format!("{shown}: {e}"))?;
    let about = file.metadata().map_err(|e| format!("{shown}: {e}"))?;
    let modified = match about.modified().map(|modified| modified.duration_since(UNIX_EPOCH)) {
        Ok(Ok(since)) => since.as_nanos(),
        Ok(Err(_before_the_epoch)) => 0,
        Err(why) => {
            crate::trace::event(format_args!("{shown}: its write time: {why}; its length alone tells it changed"));
            0
        }
    };
    Ok((file, about.len(), modified))
}

/// What [`Device::find`] finds for a file.
pub struct Found {
    /// The file's bytes, mapped for as long as this lives.
    pub bytes: Mmap,
    /// Where a print can start in them.
    pub places: PlaceMap,
    /// Where the first NUL is, read once for as long as the file is held.
    pub first_nul: Option<usize>,
    /// The file's cuts, read once for as long as the file is held.
    pub cuts: Arc<Cuts>,
}

/// A file kept on the device.
struct Held {
    path: PathBuf,
    len: u64,
    /// When it was last written, in ns since the epoch.
    modified: u128,
    bytes: CudaSlice<u8>,
    bitmap: CudaSlice<u32>,
    first_nul: Option<usize>,
    cuts: Arc<Cuts>,
    /// When it was last searched, in searches.
    last_search: u64,
}

impl Held {
    /// What it takes of the budget.
    fn cost(&self) -> u64 {
        self.len + (self.bitmap.len() as u64) * 4
    }
}

/// The device, and the files kept on it.
pub struct Device {
    peer: GpuPeer,
    kernel: WideKernel,
    /// Reads every cut of each chunk of a file as it is kept.
    cuts_kernel: WideKernel,
    stream: Arc<CudaStream>,
    /// The rows of the print being searched for.
    table: CudaSlice<u8>,
    /// The most bytes of files to keep.
    budget: u64,
    /// The bytes of files kept.
    held_bytes: u64,
    files: Vec<Held>,
    searches: u64,
    /// Files searched that are not held as they are now, to take onto the device
    /// while no ask is being answered.
    pending: Vec<PathBuf>,
}

impl Device {
    /// Start the device, which takes as long as a device takes.
    ///
    /// # Errors
    ///
    /// Why there is no device to use.
    pub fn start() -> Result<Device, String> {
        let peer = GpuPeer::init(GpuPeerConfig { vram_blocks: 0, ..GpuPeerConfig::default() }).map_err(|e| format!("the device: {e:?}"))?;
        let kernel = peer.load_wide_kernel_ptx(PTX, "trex_places").map_err(|e| format!("the kernel: {e:?}"))?;
        let cuts_kernel = peer.load_wide_kernel_ptx(PTX, "trex_cuts").map_err(|e| format!("the cuts kernel: {e:?}"))?;
        let stream = Arc::clone(peer.wide_stream());
        let (_used, total) = device_memory_in_use().ok_or("the device says nothing of its memory")?;
        let table = stream.alloc_zeros::<u8>(256 * PRINT_WIDTH).map_err(|e| format!("the print's table: {e:?}"))?;
        Ok(Device { peer, kernel, cuts_kernel, stream, table, budget: total / 2, held_bytes: 0, files: Vec::new(), searches: 0, pending: Vec::new() })
    }

    /// The most bytes of files this keeps: half the device's memory.
    #[must_use]
    pub fn budget(&self) -> u64 {
        self.budget
    }

    /// Whether a file of this path is held, as it was when taken: [`Device::find`]
    /// says whether it is still the file there.
    #[must_use]
    pub fn holds(&self, path: &Path) -> bool {
        self.files.iter().any(|held| held.path == path)
    }

    /// The paths of the files held.
    #[must_use]
    pub fn held_paths(&self) -> Vec<PathBuf> {
        self.files.iter().map(|held| held.path.clone()).collect()
    }

    /// Note the file at `path`, to be taken by [`Device::take_next`], as a search
    /// of a file the device does not hold notes it.
    pub fn note(&mut self, path: &Path) {
        if !self.pending.iter().any(|noted| noted == path) {
            self.pending.push(path.to_path_buf());
        }
    }

    /// Where `prints` can start in the file at `path`, where the device holds it as
    /// it is now. A file it does not hold is noted, to be taken once the ask is
    /// answered, and `None` leaves this search to the cores, so no search waits for
    /// a file to reach the device. `None` too where the file is too short to have an
    /// answer.
    ///
    /// # Errors
    ///
    /// What reading the file or running the device gives.
    pub fn find(&mut self, path: &Path, prints: &Prints) -> Result<Option<Found>, String> {
        let shown = path.display();
        let (file, len, modified) = opened(path)?;
        let Some(held) = self.held_now(path, len, modified) else {
            return Ok(None);
        };
        // SAFETY: as the module's header says.
        let bytes = unsafe { Mmap::map(&file) }.map_err(|e| format!("{shown}: {e}"))?;
        let places = self.places_in(held, path, len, prints)?;
        let on_device = &self.files[held];
        Ok(Some(Found { bytes, places, first_nul: on_device.first_nul, cuts: Arc::clone(&on_device.cuts) }))
    }

    /// Where the file at `path`, `len` bytes long and last written at `modified`,
    /// is held as it is now, counted as searched. A file it does not hold is noted,
    /// and one too short to have an answer is neither.
    fn held_now(&mut self, path: &Path, len: u64, modified: u128) -> Option<usize> {
        if len < 8 {
            return None;
        }
        self.drop_stale(path, len, modified);
        let Some(held) = self.files.iter().position(|held| held.path == path) else {
            self.note(path);
            return None;
        };
        self.searches += 1;
        self.files[held].last_search = self.searches;
        Some(held)
    }

    /// Where `prints` can start in held file `held`, the file at `path`, `len`
    /// bytes long, as the kernel finds them.
    fn places_in(&mut self, held: usize, path: &Path, len: u64, prints: &Prints) -> Result<PlaceMap, String> {
        let shown = path.display();
        let words = u32::try_from(len / 4).map_err(|_past_the_kernels_count| format!("{shown}: too long for the device"))?;
        let slots = u32::try_from(self.files[held].bitmap.len()).map_err(|_past_the_kernels_count| format!("{shown}: too long for the device"))?;
        self.stream.memcpy_htod(&prints.table()[..], &mut self.table).map_err(|e| format!("the print's table: {e:?}"))?;
        let on_device = &self.files[held];
        let (bytes_at, _bytes_record) = on_device.bytes.device_ptr(&self.stream);
        let (table_at, _table_record) = self.table.device_ptr(&self.stream);
        let (bitmap_at, _bitmap_record) = on_device.bitmap.device_ptr(&self.stream);
        self.peer.launch_wide(&self.kernel, 0, BLOCK_THREADS, &[bytes_at, table_at, bitmap_at], &[slots, words]).map_err(|e| format!("the kernel: {e:?}"))?;
        let bitmap = self.stream.clone_dtoh(&on_device.bitmap).map_err(|e| format!("the kernel's answer: {e:?}"))?;
        let answered = (len as usize / 4 - 1) * 4;
        Ok(PlaceMap::new(bitmap, answered))
    }

    /// Take onto the device the first file noted and not yet taken, read as it is
    /// now: `None` where none is left, else whether it could be taken. A file past
    /// the budget stays with the cores.
    pub fn take_next(&mut self) -> Option<Result<(), String>> {
        if self.pending.is_empty() {
            return None;
        }
        let path = self.pending.remove(0);
        Some(self.take(&path))
    }

    /// Take the file at `path` onto the device as it is now.
    fn take(&mut self, path: &Path) -> Result<(), String> {
        let (file, len, modified) = opened(path)?;
        self.drop_stale(path, len, modified);
        if len < 8 || self.files.iter().any(|held| held.path == path) {
            return Ok(());
        }
        // SAFETY: as the module's header says.
        let bytes = unsafe { Mmap::map(&file) }.map_err(|e| format!("{}: {e}", path.display()))?;
        self.keep(path, len, modified, &bytes)?;
        Ok(())
    }

    /// Let go of `path` where it is held as anything other than it is now.
    fn drop_stale(&mut self, path: &Path, len: u64, modified: u128) {
        if let Some(at) = self.files.iter().position(|held| held.path == path && (held.len != len || held.modified != modified)) {
            self.held_bytes -= self.files.swap_remove(at).cost();
        }
    }

    /// Put `bytes`, the file at `path`, on the device, making room for it, and say
    /// where it is held. `None` where it does not fit the budget.
    fn keep(&mut self, path: &Path, len: u64, modified: u128, bytes: &[u8]) -> Result<Option<usize>, String> {
        let slots = (len as usize / 4).div_ceil(SLOT_BYTES / 4);
        let cost = len + slots as u64 * 4;
        if cost > self.budget {
            return Ok(None);
        }
        while self.held_bytes + cost > self.budget {
            let Some(oldest) = (0..self.files.len()).min_by_key(|&at| self.files[at].last_search) else { break };
            self.held_bytes -= self.files.swap_remove(oldest).cost();
        }
        let whole_words = bytes.len() / 4 * 4;
        let on_device = self.stream.clone_htod(&bytes[..whole_words]).map_err(|e| format!("{}: {e:?}", path.display()))?;
        let bitmap = self.stream.alloc_zeros::<u32>(slots).map_err(|e| format!("{}: {e:?}", path.display()))?;
        let cuts = self.cuts(&on_device, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        let first_nul = cuts.first_nul.span(bytes, 0).at.map(|at| at as usize);
        self.held_bytes += cost;
        self.files.push(Held { path: path.to_path_buf(), len, modified, bytes: on_device, bitmap, first_nul, cuts: Arc::new(cuts), last_search: 0 });
        Ok(Some(self.files.len() - 1))
    }

    /// Every cut of `bytes`, which `on_device` holds the whole words of: the device
    /// reads each whole chunk once, in one launch, and the bytes past the last one
    /// are read by whatever span reaches them.
    fn cuts(&self, on_device: &CudaSlice<u8>, bytes: &[u8]) -> Result<Cuts, String> {
        let chunks = bytes.len() / CHUNK;
        let (mut feeds, mut first_nul, mut present, mut utf8) = (Vec::with_capacity(chunks), Vec::with_capacity(chunks), Vec::with_capacity(chunks), Vec::with_capacity(chunks));
        if chunks > 0 {
            let slot_count = u32::try_from(chunks).map_err(|_past_the_kernels_count| "too long for the device".to_string())?;
            let read = self.stream.alloc_zeros::<u32>(chunks * CUT_WORDS).map_err(|e| format!("the cuts: {e:?}"))?;
            let (bytes_at, _bytes_record) = on_device.device_ptr(&self.stream);
            let (read_at, _read_record) = read.device_ptr(&self.stream);
            self.peer.launch_wide(&self.cuts_kernel, 0, BLOCK_THREADS, &[bytes_at, read_at], &[slot_count]).map_err(|e| format!("the cuts kernel: {e:?}"))?;
            let words = self.stream.clone_dtoh(&read).map_err(|e| format!("the cuts: {e:?}"))?;
            let (read_chunks, _none_left) = words.as_chunks::<CUT_WORDS>();
            for chunk in read_chunks {
                feeds.push(Feeds(u64::from(chunk[0])));
                first_nul.push(FirstNul { len: CHUNK as u64, at: (chunk[1] != u32::MAX).then_some(u64::from(chunk[1])) });
                present.push(Present(std::array::from_fn(|word| u64::from(chunk[2 + 2 * word]) | (u64::from(chunk[3 + 2 * word]) << 32))));
                utf8.push(Utf8Edges(std::array::from_fn(|entry| if entry < 8 { ((chunk[10] >> (entry * 4)) & 15) as u8 } else { (chunk[11] & 15) as u8 })));
            }
        }
        Ok(Cuts { feeds: Arc::new(Pyramid::over(feeds)), first_nul: Pyramid::over(first_nul), present: Pyramid::over(present), utf8: Pyramid::over(utf8) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lattice::Cut;

    /// Clean text with stretches of every kind of byte a cut tells apart among it:
    /// line feeds, NULs, characters of two to four bytes and bytes no character is
    /// made of, `len` bytes from `seed`.
    fn mixed(len: usize, seed: u64) -> Vec<u8> {
        let units: [&[u8]; 8] = [b"\n", b"\0", "\u{e9}".as_bytes(), "\u{20ac}".as_bytes(), "\u{1f600}".as_bytes(), b"\xff", b"\x80", b"\xe2\x82"];
        let mut state = seed;
        let mut out = Vec::with_capacity(len + 8);
        while out.len() < len {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let pick = (state >> 58) as usize;
            if (out.len() / (3 * CHUNK)).is_multiple_of(2) || pick < 40 {
                out.extend_from_slice(if pick.is_multiple_of(9) { b"line\n" } else { b"word " });
            } else {
                out.extend_from_slice(units[pick % units.len()]);
            }
        }
        out.truncate(len);
        out
    }

    /// The device reads every cut of a kept file as the cores read it, span by
    /// span, and the file's first NUL with them.
    #[test]
    fn the_device_reads_every_cut_as_the_cores_do() {
        if !crate::gpu::device_available() {
            eprintln!("no CUDA device present; the device's cuts were not compared");
            return;
        }
        let mut device = Device::start().expect("a device that is present starts");
        let bytes = mixed(9 * CHUNK + 777, 5);
        let held = device.keep(Path::new("mixed"), bytes.len() as u64, 0, &bytes).expect("the device takes it").expect("it fits the budget");
        let cuts = Arc::clone(&device.files[held].cuts);
        for at in (0..bytes.len()).step_by(313) {
            for len in [0, 1, CHUNK - 1, CHUNK, 3 * CHUNK + 5, bytes.len()] {
                let end = (at + len).min(bytes.len());
                let span = &bytes[at..end];
                assert_eq!(cuts.feeds.span(span, at), Feeds::of(span), "line feeds {at}..{end}");
                assert_eq!(cuts.first_nul.span(span, at), FirstNul::of(span), "first NUL {at}..{end}");
                assert_eq!(cuts.present.span(span, at), Present::of(span), "byte values {at}..{end}");
                assert_eq!(cuts.utf8.span(span, at), Utf8Edges::of(span), "UTF-8 {at}..{end}");
            }
        }
        assert_eq!(device.files[held].first_nul, FirstNul::of(&bytes).at.map(|at| at as usize));
    }
}

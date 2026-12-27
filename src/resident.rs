//! A process that keeps warm what is slow to start, for the short runs after it.
//!
//! A run over a large input leaves a resident behind it, and the runs after it
//! ask the resident where the job is worth asking, so they start no worker pool of
//! their own. It exits by itself after [`IDLE_LIMIT`] with nothing asked.
//!
//! Everything passes through a folder of mapped files private to the user and
//! named for the binary, so two builds never speak to each other: a state file of
//! a few words, a frame ring each way, and three doorbells. The one line between
//! an asker and the resident is claimed by a compare-and-swap, and a line someone
//! else holds means the run searches for itself, so no run waits for another. A
//! resident that ends before a byte was shown means the same.
//!
//! The folder also holds the record of the build it belongs to, the log a started
//! resident writes its messages to, and on Windows the copy of the binary it runs
//! from, since a running binary cannot be replaced there and a rebuild or an
//! upgrade must not wait on a resident. A resident removes the folders of builds
//! no run can start again.
//!
//! The resident runs one ask at a time, and each piece of an answer carries the
//! number of its ask, so a run takes only its own answer. Each side beats while it
//! waits, and a beat gone stale only has the OS asked whether that side's process
//! ended: a side that pauses, or a run whose reader has stopped reading, is waited
//! for however long that takes. The ask an ended asker left is given up at the next
//! write with no room, and the line is freed once the resident is idle.
//!
//! `TREX_RESIDENT=off` keeps a run from asking a resident or starting one.

// The words of the state file are shared with other processes through a mapping,
// which is what makes the casts here sound: the file is created at the size of
// [`Words`] or larger, the mapping lives as long as the `Line` that holds it, and
// every field is an atomic.
#![allow(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use memmap2::MmapMut;
use subetha_cxc::cross_process_waker::{CrossProcessWaker, WakerError};
use subetha_cxc::frame_ring::FrameRing;
use subetha_cxc::shared_ring::RingError;

/// How long a resident waits for an ask before it exits.
pub const IDLE_LIMIT: Duration = Duration::from_secs(600);

/// How often each side says it is alive.
const BEAT: Duration = Duration::from_millis(200);
/// How old a beat is before the OS is asked whether its side has ended.
const STALE_MS: u64 = 2_000;
/// The file in a resident's folder whose lock it holds for as long as it runs.
const LOCK: &str = "lock";
/// How long a folder with no record of its build goes unchanged before it is taken
/// to be left over, far longer than a run takes to write the record.
const SETTLED: Duration = Duration::from_secs(60);
/// What the state file opens with once a resident has laid it out.
const MAGIC: u64 = 0x7472_6578_5245_5331;
/// How many descriptors a frame ring holds.
const FRAMES: usize = 256;
/// How large a descriptor is.
const FRAME_SLOT: usize = 64;
/// How many bytes a frame ring holds, half of which one frame can take.
const FRAME_BYTES: usize = 1 << 22;
/// The most bytes of text one frame carries.
const MOST_TEXT: usize = 1 << 20;
/// How many waiters a doorbell holds.
const WAITERS: usize = 4;

/// A frame of bytes for the standard output.
const TEXT: u8 = 0;
/// A frame of bytes for the standard error.
const MESSAGE: u8 = 1;
/// The last frame of an answer, holding the exit status.
const DONE: u8 = 2;
/// The last frame of an ask the resident could not take, with nothing shown.
const DECLINED: u8 = 3;

/// What a run tells a resident: its command line and where it was given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    /// The command, the first word after `trex`.
    pub command: String,
    /// The folder the run was started in.
    pub folder: String,
    /// The words after the command's name.
    pub args: Vec<String>,
    /// Whether the run's standard output is a terminal.
    pub terminal: bool,
    /// Whether `TERM` says that terminal shows no colors.
    pub dumb: bool,
    /// `GREP_COLORS`.
    pub grep_colors: Option<String>,
}

impl Ask {
    fn encoded(&self) -> Vec<u8> {
        fn text(out: &mut Vec<u8>, text: &str) {
            out.extend_from_slice(&(text.len() as u32).to_le_bytes());
            out.extend_from_slice(text.as_bytes());
        }
        let mut out = vec![u8::from(self.terminal), u8::from(self.dumb), u8::from(self.grep_colors.is_some())];
        text(&mut out, &self.command);
        text(&mut out, &self.folder);
        text(&mut out, self.grep_colors.as_deref().unwrap_or(""));
        out.extend_from_slice(&(self.args.len() as u32).to_le_bytes());
        for arg in &self.args {
            text(&mut out, arg);
        }
        out
    }

    fn decoded(bytes: &[u8]) -> Option<Ask> {
        fn number(bytes: &[u8], at: &mut usize) -> Option<usize> {
            let word: [u8; 4] = bytes.get(*at..*at + 4)?.try_into().expect("four bytes");
            *at += 4;
            Some(u32::from_le_bytes(word) as usize)
        }
        fn text(bytes: &[u8], at: &mut usize) -> Option<String> {
            let len = number(bytes, at)?;
            match std::str::from_utf8(bytes.get(*at..*at + len)?) {
                Ok(held) => {
                    *at += len;
                    Some(held.to_string())
                }
                Err(_not_text) => None,
            }
        }
        let [terminal, dumb, colors, ..] = *bytes else { return None };
        let mut at = 3;
        let command = text(bytes, &mut at)?;
        let folder = text(bytes, &mut at)?;
        let grep_colors = text(bytes, &mut at)?;
        let count = number(bytes, &mut at)?;
        let args = (0..count).map(|_arg| text(bytes, &mut at)).collect::<Option<Vec<String>>>()?;
        Some(Ask { command, folder, args, terminal: terminal != 0, dumb: dumb != 0, grep_colors: (colors != 0).then_some(grep_colors) })
    }
}

/// What came of asking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// Nothing was shown, and the run has to search for itself.
    NotTaken,
    /// The resident answered, with this exit status.
    Done(u8),
}

/// The payload a resident's handler unwinds with when its asker has gone, which
/// ends the ask and nothing else.
pub struct AskerGone;

/// The words of the state file.
#[repr(C)]
struct Words {
    magic: AtomicU64,
    pid: AtomicU64,
    /// When the resident last said it was alive, in ms since the epoch.
    beat: AtomicU64,
    /// The pid of the asker holding the line, or 0.
    claim: AtomicU64,
    /// When that asker last said it was alive.
    asker_beat: AtomicU64,
    /// Asks posted, which the door counts.
    asked: AtomicU64,
    /// Frames the resident has sent.
    sent: AtomicU64,
    /// Frames the asker has taken.
    taken: AtomicU64,
    /// Set to ask the resident to exit.
    stop: AtomicU64,
    /// The number of the last ask posted, which each piece of its answer carries.
    numbered: AtomicU64,
}

/// The files both sides map.
struct Line {
    map: MmapMut,
    ask: FrameRing,
    answer: FrameRing,
    /// Rings the resident when an ask is posted.
    door: CrossProcessWaker,
    /// Rings the asker when a frame is sent.
    answered: CrossProcessWaker,
    /// Rings the resident when a frame is taken.
    room: CrossProcessWaker,
    /// The file whose lock the resident holds for as long as it runs.
    lock: PathBuf,
}

/// A frame ring's error as an I/O one.
fn ring_error(why: RingError) -> io::Error {
    io::Error::other(format!("a frame ring: {why:?}"))
}

/// A doorbell's error as an I/O one.
fn bell_error(why: WakerError) -> io::Error {
    io::Error::other(format!("a doorbell: {why:?}"))
}

impl Line {
    fn words(&self) -> &Words {
        // SAFETY: as the module's header says, the mapping holds a `Words` and
        // lives as long as `self`.
        unsafe { &*self.map.as_ptr().cast::<Words>() }
    }

    /// Lay the files of `folder` out empty, for a resident that holds `lock`.
    fn create(folder: &Path, lock: &Path) -> io::Result<Line> {
        let state = OpenOptions::new().read(true).write(true).create(true).truncate(true).open(folder.join("state"))?;
        state.set_len(std::mem::size_of::<Words>() as u64)?;
        // SAFETY: the file is private to this user's folder and only this module
        // writes it, through atomics.
        let map = unsafe { MmapMut::map_mut(&state)? };
        Ok(Line {
            map,
            ask: FrameRing::reset(folder.join("ask"), FRAMES, FRAME_SLOT, FRAME_BYTES).map_err(ring_error)?,
            answer: FrameRing::reset(folder.join("answer"), FRAMES, FRAME_SLOT, FRAME_BYTES).map_err(ring_error)?,
            door: CrossProcessWaker::reset(folder.join("door"), WAITERS).map_err(bell_error)?,
            answered: CrossProcessWaker::reset(folder.join("answered"), WAITERS).map_err(bell_error)?,
            room: CrossProcessWaker::reset(folder.join("room"), WAITERS).map_err(bell_error)?,
            lock: lock.to_path_buf(),
        })
    }

    /// Map what `folder` holds, where a resident holding `lock` is alive in it. A
    /// file a live resident laid out that cannot be read is an error, and no resident
    /// is none. A resident whose beat is stale counts as alive until the OS says it
    /// has ended.
    fn open(folder: &Path, lock: &Path) -> io::Result<Option<Line>> {
        let state = match OpenOptions::new().read(true).write(true).open(folder.join("state")) {
            Ok(state) => state,
            Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(why) => return Err(why),
        };
        if (state.metadata()?.len() as usize) < std::mem::size_of::<Words>() {
            return Ok(None);
        }
        // SAFETY: as in `create`, and the length is checked above.
        let map = unsafe { MmapMut::map_mut(&state)? };
        let live = {
            // SAFETY: as in `words`; this borrow ends before `map` moves.
            let words = unsafe { &*map.as_ptr().cast::<Words>() };
            words.magic.load(Ordering::Acquire) == MAGIC && (beat_is_fresh(&words.beat) || !resident_ended(words, lock))
        };
        if !live {
            return Ok(None);
        }
        Ok(Some(Line {
            map,
            ask: FrameRing::open(folder.join("ask"), FRAMES, FRAME_SLOT, FRAME_BYTES).map_err(ring_error)?,
            answer: FrameRing::open(folder.join("answer"), FRAMES, FRAME_SLOT, FRAME_BYTES).map_err(ring_error)?,
            door: CrossProcessWaker::open(folder.join("door"), WAITERS).map_err(bell_error)?,
            answered: CrossProcessWaker::open(folder.join("answered"), WAITERS).map_err(bell_error)?,
            room: CrossProcessWaker::open(folder.join("room"), WAITERS).map_err(bell_error)?,
            lock: lock.to_path_buf(),
        }))
    }
}

/// The line to this binary's live resident, if it has one.
fn live_line() -> Option<Line> {
    let folder = folder()?;
    match Line::open(&folder, &folder.join(LOCK)) {
        Ok(line) => line,
        Err(why) => {
            crate::message::say(format_args!("trex: the resident's files: {why}"));
            None
        }
    }
}

/// Now, in ms since the epoch, which both sides of a line read alike.
fn now_ms() -> u64 {
    ms_since_1970(SystemTime::now())
}

/// `at` in ms since 1970: 0 where `at` is before 1970, said in the trace.
fn ms_since_1970(at: SystemTime) -> u64 {
    match at.duration_since(UNIX_EPOCH) {
        Ok(since) => since.as_millis() as u64,
        Err(why) => {
            crate::trace::event(format_args!("the system clock reads before 1970 ({why}); a beat is stamped 0"));
            0
        }
    }
}

/// Whether `beat` is within [`STALE_MS`] of now, on either side of it. A stale one
/// says only that its side has been quiet, as a process paused or starved of its core
/// is, or as anything is across a step in the clock, either way, so it is a reason to
/// ask the OS and no more.
fn beat_is_fresh(beat: &AtomicU64) -> bool {
    now_ms().abs_diff(beat.load(Ordering::Acquire)) <= STALE_MS
}

/// Whether the OS says process `pid` has ended. One it cannot say of counts as still
/// running: that keeps a line busy, which leaves runs to search for themselves, where
/// the other mistake would take a live process for gone. So does a process that has
/// taken the id of one that ended, until it ends too.
#[cfg(windows)]
fn process_ended(pid: u64) -> bool {
    use core::ffi::c_void;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_OBJECT_0: u32 = 0;
    /// What `GetLastError` says of a process id that names no running process.
    const ERROR_INVALID_PARAMETER: i32 = 87;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    let pid = match u32::try_from(pid) {
        Ok(pid) => pid,
        Err(_no_process_has_an_id_this_long) => return true,
    };
    // SAFETY: the call takes a process id and gives a handle of this process's own,
    // or none.
    let process = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
    if process.is_null() {
        return io::Error::last_os_error().raw_os_error() == Some(ERROR_INVALID_PARAMETER);
    }
    // SAFETY: `process` is this process's own handle, from the call above, waited on
    // for no time and then closed once.
    let waited = unsafe { WaitForSingleObject(process, 0) };
    // SAFETY: as above.
    if unsafe { CloseHandle(process) } == 0 {
        crate::trace::say(format_args!("trex: closing a process's handle: {}", io::Error::last_os_error()));
    }
    waited == WAIT_OBJECT_0
}

/// Whether the OS says process `pid` has ended, one of another user's holding the id
/// meaning the one that had it has, since a resident's folder is private to its user.
/// One it cannot say of counts as still running, and so does a process that has taken
/// the id of one that ended, until it ends too, and one ended that its parent has not
/// yet waited for.
#[cfg(unix)]
fn process_ended(pid: u64) -> bool {
    let pid = match libc::pid_t::try_from(pid) {
        Ok(pid) => pid,
        Err(_no_process_has_an_id_this_long) => return true,
    };
    // SAFETY: a signal of 0 asks whether the process is there and sends nothing.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return false;
    }
    matches!(io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH | libc::EPERM))
}

/// Elsewhere there is no asking, and a stale beat is all there is to go on.
#[cfg(not(any(windows, unix)))]
fn process_ended(_pid: u64) -> bool {
    true
}

/// Whether the resident whose words these are has ended: the OS says its process
/// has, or nothing holds the lock it holds for as long as it runs, which a process
/// that has taken its id does not hold.
fn resident_ended(words: &Words, lock: &Path) -> bool {
    process_ended(words.pid.load(Ordering::Acquire)) || !lock_is_held(lock)
}

/// Whether a process holds the lock on the file at `lock`. A file that cannot be
/// opened is held by nothing: one that is not there in silence, and any other
/// with what kept it from opening said in the trace. A lock that cannot be tried
/// counts as held.
fn lock_is_held(lock: &Path) -> bool {
    let file = match File::options().read(true).write(true).open(lock) {
        Ok(file) => file,
        Err(none) if none.kind() == io::ErrorKind::NotFound => return false,
        Err(why) => {
            crate::trace::event(format_args!("{}: {why}; a lock that cannot be opened is held by nothing", lock.display()));
            return false;
        }
    };
    match file.try_lock() {
        Ok(()) => false,
        Err(std::fs::TryLockError::WouldBlock) => true,
        Err(std::fs::TryLockError::Error(_cannot_tell)) => true,
    }
}

/// How a wait on a doorbell waits: in the kernel's park at once, with no rounds
/// of pausing and no monitor phase before it. The two sides of an ask each run
/// a process's worth of work between rings, so a wake that costs the kernel's
/// tens of microseconds is lost in them, and a waiter that spins or watches the
/// line meanwhile burns a core the other side could use.
const PARK_AT_ONCE: subetha_cxc::wait_plan::Plan = subetha_cxc::wait_plan::Plan { spin_rounds: 0, monitor: None };

/// Wait on `bell` for its count to reach `target`, for as long as `longest`,
/// unless `ready` says the wait is over already. The wait parks at once
/// ([`PARK_AT_ONCE`]).
fn wait_on(bell: &CrossProcessWaker, target: u64, longest: Duration, ready: impl Fn() -> bool) -> Result<(), WakerError> {
    let token = match bell.try_park(target) {
        Ok(token) => token,
        Err(WakerError::Full) => {
            std::thread::yield_now();
            return Ok(());
        }
        Err(other) => return Err(other),
    };
    if ready() {
        bell.release(token);
        return Ok(());
    }
    match bell.wait_with_plan(token, Some(longest), &PARK_AT_ONCE) {
        Ok(()) | Err(WakerError::Timeout) => Ok(()),
        Err(other) => Err(other),
    }
}

/// The file whose presence keeps every run of every trex build of this user
/// from asking or starting a resident, whatever the run's environment: beside
/// the residents' folders on Windows, in the user's configuration folder
/// elsewhere, where it lasts past a restart.
#[must_use]
pub fn switch_file() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
    } else {
        match std::env::var_os("XDG_CONFIG_HOME") {
            Some(config) => PathBuf::from(config),
            None => PathBuf::from(std::env::var_os("HOME")?).join(".config"),
        }
    };
    Some(base.join("trex").join("resident.off"))
}

/// Whether `TREX_RESIDENT` turns the resident off. The variable takes `off`
/// alone; not set or blank, it leaves the resident on.
///
/// # Errors
///
/// Any other value.
pub(crate) fn off_from_env() -> Result<bool, String> {
    match crate::environment::text_of("TREX_RESIDENT")?.as_deref() {
        None => Ok(false),
        Some("off") => Ok(true),
        Some(value) => Err(format!("TREX_RESIDENT is {value:?}; it takes off or no value")),
    }
}

/// What keeps this process from asking or starting a resident, where anything
/// does: TREX_RESIDENT=off in its environment, or the switch file
/// [`switch_file`] names, looked for at each call, so a process started before
/// the switch was turned obeys it from then on.
#[must_use]
pub fn turned_off_by() -> Option<Off> {
    match off_from_env() {
        Ok(true) => return Some(Off::Environment),
        Ok(false) => {}
        Err(why) => crate::trace::event(format_args!("{why}; the resident is taken to be on")),
    }
    let file = switch_file()?;
    match std::fs::metadata(&file) {
        Ok(_there) => Some(Off::Switch(file)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => {
            crate::trace::event(format_args!("{}: {e}; the resident is taken to be on", file.display()));
            None
        }
    }
}

/// Whether this process is kept from asking or starting a resident, as
/// [`turned_off_by`] says.
#[must_use]
pub fn turned_off() -> bool {
    turned_off_by().is_some()
}

/// What keeps a process from asking or starting a resident.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Off {
    /// TREX_RESIDENT=off in the process's environment.
    Environment,
    /// The switch file, at this path.
    Switch(PathBuf),
}

/// Write the switch file, which keeps every run of every trex build of this
/// user from asking or starting a resident, where `off`; remove it where not.
/// Gives the file.
///
/// # Errors
///
/// No place for the switch on this host, or a file that cannot be written or
/// removed.
pub fn switch(off: bool) -> Result<PathBuf, String> {
    let file = switch_file().ok_or_else(|| "no place for the resident's switch on this host".to_string())?;
    if off {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        }
        std::fs::write(&file, b"").map_err(|e| format!("{}: {e}", file.display()))?;
    } else {
        match std::fs::remove_file(&file) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", file.display())),
        }
    }
    Ok(file)
}

/// Whether this process is a resident serving its folder, set once [`serve`] holds
/// the folder's lock: a command it runs for an asker never asks a resident itself.
static SERVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether this process is a resident serving its folder.
#[must_use]
pub fn serving() -> bool {
    SERVING.load(Ordering::Acquire)
}

/// What a build is known by: the path of its binary, the binary's length and when
/// it was written, one to a line, so a rebuilt binary is a build of its own. The
/// length and the write time are [`crate::route_table::stamp`] of the binary,
/// which writes 0 for a write time before 1970 or one that cannot be read, said in
/// the trace. A binary that cannot be read, or whose path is not text, has none, and
/// what kept one that is there from being read is said in the trace.
fn identity(exe: &Path) -> Option<String> {
    let about = match std::fs::metadata(exe) {
        Ok(about) => about,
        Err(gone) if gone.kind() == io::ErrorKind::NotFound => return None,
        Err(why) => {
            crate::trace::event(format_args!("{}: {why}; a binary that cannot be read is no build", exe.display()));
            return None;
        }
    };
    let (len, written) = crate::route_table::stamp(&about);
    Some(format!("{}\n{len}\n{written}\n", exe.to_str()?))
}

/// The folder that holds a folder for each build with a resident, private to the
/// user.
fn builds() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
    } else {
        match std::env::var_os("XDG_RUNTIME_DIR") {
            Some(runtime) => PathBuf::from(runtime),
            None => PathBuf::from(std::env::var_os("HOME")?).join(".cache"),
        }
    };
    Some(base.join("trex").join("resident"))
}

/// The folder of the build `build` names, by its 64-bit FNV-1a hash, which every
/// build of trex computes alike.
fn folder_of(build: &str) -> Option<PathBuf> {
    let hash = build.bytes().fold(0xCBF2_9CE4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3));
    Some(builds()?.join(format!("{hash:016x}")))
}

/// The folder a resident of this binary keeps its files in.
#[must_use]
pub fn folder() -> Option<PathBuf> {
    match std::env::current_exe() {
        Ok(exe) => folder_of(&identity(&exe)?),
        Err(_no_path) => None,
    }
}

/// The pid of the live resident of this binary, if there is one.
#[must_use]
pub fn alive() -> Option<u64> {
    Some(live_line()?.words().pid.load(Ordering::Acquire))
}

/// Ask a live resident to exit, and say whether there was one.
#[must_use]
pub fn stop() -> bool {
    match live_line() {
        Some(line) => {
            line.words().stop.store(1, Ordering::Release);
            let asked = line.words().asked.fetch_add(1, Ordering::AcqRel) + 1;
            line.door.wake_up_to(asked);
            true
        }
        None => false,
    }
}

/// Start a resident of this binary, detached from this run, once the record of its
/// build is in its folder. On Windows it runs from a copy of the binary there.
///
/// # Errors
///
/// What laying out the folder, copying the binary or starting the process gives.
pub fn start() -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let build = identity(&exe).ok_or_else(|| io::Error::other("a binary that cannot be read, or whose path is not text"))?;
    let folder = folder_of(&build).ok_or_else(|| io::Error::other("no folder for a resident on this host"))?;
    std::fs::create_dir_all(&folder)?;
    std::fs::write(folder.join("source"), &build)?;
    #[cfg(windows)]
    let exe = runnable_copy(&exe, &folder)?;
    spawn_detached(&exe, &folder, std::process::id())
}

/// Record in `folder`, the folder of the build a resident serves, the binary it
/// was started from where no record names one. A run that starts a resident
/// records it before it starts it, naming the binary the resident runs a copy of;
/// a resident started any other way records it here. Another build's resident
/// never clears the folder of a build whose resident holds its lock.
///
/// # Errors
///
/// What reading the binary or writing the record gives.
fn record_build(folder: &Path) -> io::Result<()> {
    if folder.join("source").try_exists()? {
        return Ok(());
    }
    let exe = std::env::current_exe()?;
    let build = identity(&exe).ok_or_else(|| io::Error::other("a binary that cannot be read, or whose path is not text"))?;
    std::fs::write(folder.join("source"), build)
}

/// The copy of `exe` in `folder` that a resident runs from, made once for each
/// build. It is written under a name of its own and then renamed, so no run starts
/// a copy cut short, and a copy another run made first serves as well.
#[cfg(windows)]
fn runnable_copy(exe: &Path, folder: &Path) -> io::Result<PathBuf> {
    let copy = folder.join("trex.exe");
    if copy.try_exists()? {
        return Ok(copy);
    }
    let partial = folder.join(format!("trex.{}.partial", std::process::id()));
    std::fs::copy(exe, &partial)?;
    match std::fs::rename(&partial, &copy) {
        Ok(()) => Ok(copy),
        Err(why) => {
            std::fs::remove_file(&partial)?;
            if copy.try_exists()? { Ok(copy) } else { Err(why) }
        }
    }
}

/// Start `exe` as the resident of `folder`, which waits for process `starter` to
/// exit before it starts its pool and the device, with no console and none of this
/// run's handles. Asked to hand a child any handle, Windows hands it every handle
/// marked for inheritance, so a resident started that way would hold open a pipe
/// this run writes to, and whatever reads the pipe would wait for the resident to
/// exit. The resident leaves this run's job where the job allows it, so closing the
/// job leaves it running.
#[cfg(windows)]
fn spawn_detached(exe: &Path, folder: &Path, starter: u32) -> io::Result<()> {
    use core::ffi::c_void;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    /// `STARTUPINFOW`, of which the call reads only the size here.
    #[repr(C)]
    struct StartupInfo {
        size: u32,
        texts: [*mut u16; 3],
        window: [u32; 8],
        show: [u16; 2],
        extra: *mut u8,
        standard: [*mut c_void; 3],
    }
    /// `PROCESS_INFORMATION`.
    #[repr(C)]
    struct Started {
        process: *mut c_void,
        thread: *mut c_void,
        ids: [u32; 2],
    }
    const _: () = assert!(size_of::<StartupInfo>() == if cfg!(target_pointer_width = "64") { 104 } else { 68 });
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    const ERROR_ACCESS_DENIED: i32 = 5;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateProcessW(
            application: *const u16,
            line: *mut u16,
            process_security: *const c_void,
            thread_security: *const c_void,
            inherit_handles: i32,
            flags: u32,
            environment: *const c_void,
            directory: *const u16,
            startup: *const StartupInfo,
            started: *mut Started,
        ) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    let wide = |text: &OsStr| text.encode_wide().chain([0]).collect::<Vec<u16>>();
    let application = wide(exe.as_os_str());
    let directory = wide(folder.as_os_str());
    let starter = starter.to_string();
    let mut line = Vec::new();
    for word in [exe.as_os_str(), OsStr::new("resident"), OsStr::new("--folder"), folder.as_os_str(), OsStr::new("--after"), OsStr::new(&starter)] {
        if !line.is_empty() {
            line.push(u16::from(b' '));
        }
        quoted(word, &mut line);
    }
    line.push(0);
    let startup = StartupInfo {
        size: size_of::<StartupInfo>() as u32,
        texts: [null_mut(); 3],
        window: [0; 8],
        show: [0; 2],
        extra: null_mut(),
        standard: [null_mut(); 3],
    };
    let mut started_with = |flags: u32| {
        let mut started = Started { process: null_mut(), thread: null_mut(), ids: [0; 2] };
        // SAFETY: the strings end in a NUL and outlive the call, `line` is this
        // process's own buffer for the call to write in, `startup` gives its own
        // size, and the call alone writes `started`. The `0` after the two null
        // security attributes passes no handle to inherit.
        let made = unsafe { CreateProcessW(application.as_ptr(), line.as_mut_ptr(), null(), null(), 0, flags, null(), directory.as_ptr(), &startup, &mut started) };
        if made == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: both handles are this process's own, from the call above, and
        // each is closed once.
        let closed = unsafe { [CloseHandle(started.thread), CloseHandle(started.process)] };
        if closed.contains(&0) { Err(io::Error::last_os_error()) } else { Ok(()) }
    };
    match started_with(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB) {
        // A job that keeps its children refuses to let one leave.
        Err(why) if why.raw_os_error() == Some(ERROR_ACCESS_DENIED) => started_with(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP),
        started => started,
    }
}

/// Add `word` to a Windows command line as one word, as the C runtime splits a
/// line: in quotes, with a run of backslashes doubled where a quote follows it.
#[cfg(windows)]
fn quoted(word: &std::ffi::OsStr, line: &mut Vec<u16>) {
    use std::os::windows::ffi::OsStrExt;
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    line.push(QUOTE);
    let mut backslashes = 0;
    for unit in word.encode_wide() {
        match unit {
            BACKSLASH => backslashes += 1,
            QUOTE => {
                line.extend(std::iter::repeat_n(BACKSLASH, backslashes + 1));
                backslashes = 0;
            }
            _other => backslashes = 0,
        }
        line.push(unit);
    }
    line.extend(std::iter::repeat_n(BACKSLASH, backslashes));
    line.push(QUOTE);
}

/// Start `exe` as the resident of `folder`, which waits for process `starter` to
/// exit before it starts its pool and the device, with none of this run's standard
/// streams, in a process group of its own so a signal to this run's group leaves
/// it running.
#[cfg(not(windows))]
fn spawn_detached(exe: &Path, folder: &Path, starter: u32) -> io::Result<()> {
    use std::process::{Command, Stdio};
    let mut command = Command::new(exe);
    command.arg("resident").arg("--folder").arg(folder).arg("--after").arg(starter.to_string());
    command.current_dir(folder).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.spawn().map(drop)
}

/// Wait for process `pid` to exit, as a resident waits for the run that started it,
/// so the pool and the device it starts take nothing from that run's search. A
/// process gone already is no wait.
///
/// # Errors
///
/// What opening or waiting on the process gives, other than its being gone.
#[cfg(windows)]
pub fn wait_for_exit(pid: u32) -> io::Result<()> {
    use core::ffi::c_void;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const INFINITE: u32 = 0xFFFF_FFFF;
    const WAIT_FAILED: u32 = 0xFFFF_FFFF;
    /// What `GetLastError` says of a process id that names no running process.
    const ERROR_INVALID_PARAMETER: i32 = 87;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    // SAFETY: the call takes a process id and gives a handle of this process's own,
    // or none.
    let process = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
    if process.is_null() {
        let why = io::Error::last_os_error();
        return if why.raw_os_error() == Some(ERROR_INVALID_PARAMETER) { Ok(()) } else { Err(why) };
    }
    // SAFETY: `process` is this process's own handle, from the call above, waited
    // on and then closed once.
    let waited = unsafe { WaitForSingleObject(process, INFINITE) };
    let waited = if waited == WAIT_FAILED { Err(io::Error::last_os_error()) } else { Ok(()) };
    // SAFETY: as above.
    if unsafe { CloseHandle(process) } == 0 {
        return waited.and(Err(io::Error::last_os_error()));
    }
    waited
}

/// Wait for process `pid` to exit, asking every 10 ms whether it is still there.
///
/// # Errors
///
/// What asking about the process gives, other than its being gone.
#[cfg(unix)]
pub fn wait_for_exit(pid: u32) -> io::Result<()> {
    let pid = match libc::pid_t::try_from(pid) {
        Ok(pid) => pid,
        Err(why) => return Err(io::Error::other(why)),
    };
    loop {
        // SAFETY: a signal of 0 asks whether the process is there and sends nothing.
        if unsafe { libc::kill(pid, 0) } != 0 {
            let why = io::Error::last_os_error();
            // A process of another user's holds the id now, so the run has exited.
            return if matches!(why.raw_os_error(), Some(libc::ESRCH | libc::EPERM)) { Ok(()) } else { Err(why) };
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Elsewhere a resident does not wait.
///
/// # Errors
///
/// None.
#[cfg(not(any(windows, unix)))]
pub fn wait_for_exit(_pid: u32) -> io::Result<()> {
    Ok(())
}

/// Send this process's standard error to the log in `folder`, since a resident
/// started in the background has none of its own. `trex resident status` names
/// the log.
///
/// # Errors
///
/// What opening the log or pointing the standard error at it gives.
pub fn keep_messages_in(folder: &Path) -> io::Result<()> {
    let log = || OpenOptions::new().create(true).append(true).open(folder.join("log"));
    // The trace keeps a handle of its own, so a command run for an asker, whose
    // standard error is the asker's while it runs, sends the asker no trace line.
    // Where the trace was given a log first it keeps that one, and this handle,
    // given back, is closed.
    match crate::trace::send_to(log()?) {
        Ok(()) => {}
        Err(_the_trace_keeps_its_first_log) => {}
    }
    point_standard_error_at(log()?)
}

#[cfg(windows)]
fn point_standard_error_at(log: File) -> io::Result<()> {
    use std::os::windows::io::IntoRawHandle;
    /// `(DWORD)-12`, the standard error's slot.
    const STD_ERROR_HANDLE: u32 = 0xFFFF_FFF4;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetStdHandle(slot: u32, handle: *mut core::ffi::c_void) -> i32;
    }
    // SAFETY: the handle is this process's own and stays open for the rest of the
    // process, since nothing closes a raw handle once `log` gives it up.
    if unsafe { SetStdHandle(STD_ERROR_HANDLE, log.into_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn point_standard_error_at(log: File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: both descriptors are this process's own; descriptor 2 keeps a copy
    // of the log's, which closes when `log` drops.
    if unsafe { libc::dup2(log.as_raw_fd(), 2) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(any(windows, unix)))]
fn point_standard_error_at(_log: File) -> io::Result<()> {
    Ok(())
}

/// Ask a live resident to run `ask`, handing `text` and `message` what it shows.
/// A line someone else holds, or a resident that goes away before showing
/// anything, comes to [`Asked::NotTaken`], so the caller searches for itself.
pub fn ask(ask: &Ask, mut text: impl FnMut(&[u8]), mut message: impl FnMut(&[u8])) -> Asked {
    let Some(line) = live_line() else {
        return Asked::NotTaken;
    };
    let words = line.words();
    let me = u64::from(std::process::id());
    if words.claim.compare_exchange(0, me, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return Asked::NotTaken;
    }
    words.asker_beat.store(now_ms(), Ordering::Release);
    let answer = held_line(&line, me, ask, &mut text, &mut message);
    words.claim.store(0, Ordering::Release);
    answer
}

/// [`ask`] once process `me` has claimed the line. Each ask is posted with its
/// number, and a piece that carries another number belongs to an answer nobody is
/// waiting for, and is dropped.
fn held_line(line: &Line, me: u64, ask: &Ask, text: &mut impl FnMut(&[u8]), message: &mut impl FnMut(&[u8])) -> Asked {
    let Some(number) = post_ask(line, ask) else {
        return Asked::NotTaken;
    };
    answer_of(line, me, number, text, message)
}

/// Post `ask` on `line` with the next number and ring its door: the ask's number,
/// or `None` where it was not posted, said in the trace.
fn post_ask(line: &Line, ask: &Ask) -> Option<u64> {
    let words = line.words();
    let number = words.numbered.fetch_add(1, Ordering::AcqRel) + 1;
    let mut posted = number.to_le_bytes().to_vec();
    posted.extend_from_slice(&ask.encoded());
    match line.ask.send(&posted) {
        Ok(_class) => {}
        Err(why) => {
            crate::trace::event(format_args!("the ask was not posted: {}", ring_error(why)));
            return None;
        }
    }
    let posted = words.asked.fetch_add(1, Ordering::AcqRel) + 1;
    line.door.wake_up_to(posted);
    Some(number)
}

/// The answer to the ask numbered `number` on `line`, which process `me` holds,
/// handing `text` and `message` what it shows.
fn answer_of(line: &Line, me: u64, number: u64, text: &mut impl FnMut(&[u8]), message: &mut impl FnMut(&[u8])) -> Asked {
    let words = line.words();
    let mut taken = words.taken.load(Ordering::Acquire);
    let mut frame = Vec::new();
    let mut shown = false;
    let mut last_beat = Instant::now();
    loop {
        match line.answer.recv_into(&mut frame) {
            Ok(_class) => {
                taken += 1;
                words.taken.store(taken, Ordering::Release);
                line.room.wake_up_to(taken);
                let Some((tag, of_ask, piece)) = piece_of(&frame) else {
                    return Asked::NotTaken;
                };
                if of_ask != number {
                    continue;
                }
                match (tag, piece) {
                    (TEXT, bytes) => {
                        shown = true;
                        text(bytes);
                    }
                    (MESSAGE, bytes) => {
                        shown = true;
                        message(bytes);
                    }
                    (DONE, [status]) => return Asked::Done(*status),
                    _declined_or_unreadable => return Asked::NotTaken,
                }
            }
            Err(RingError::Empty) => {
                if last_beat.elapsed() >= BEAT {
                    words.asker_beat.store(now_ms(), Ordering::Release);
                    last_beat = Instant::now();
                    if !beat_is_fresh(&words.beat) && resident_ended(words, &line.lock) {
                        return gone(shown, message);
                    }
                    // Only an ended process has its line taken from it, so this run
                    // was taken for one, and no answer is coming.
                    if words.claim.load(Ordering::Acquire) != me {
                        return gone(shown, message);
                    }
                }
                let waited = wait_on(&line.answered, taken + 1, BEAT, || words.sent.load(Ordering::Acquire) > taken);
                if let Err(why) = waited {
                    message(format!("trex: the resident's doorbell: {why:?}\n").as_bytes());
                    return gone(shown, message);
                }
            }
            Err(other) => {
                message(format!("trex: the resident's answer: {other:?}\n").as_bytes());
                return gone(shown, message);
            }
        }
    }
}

/// What an ask comes to when the resident goes away: with nothing shown the run
/// searches for itself, and past that it says so and fails.
fn gone(shown: bool, message: &mut impl FnMut(&[u8])) -> Asked {
    if shown {
        message(b"trex: the resident stopped before it finished\n");
        Asked::Done(2)
    } else {
        Asked::NotTaken
    }
}

/// The bytes before a piece's own in a frame: its tag and the number of its ask.
const PIECE_HEAD: usize = 1 + size_of::<u64>();

/// A frame of an answer read as its tag, the number of its ask and the piece it
/// carries. `None` where it is too short to be one.
fn piece_of(frame: &[u8]) -> Option<(u8, u64, &[u8])> {
    let (&tag, rest) = frame.split_first()?;
    let (number, piece) = rest.split_first_chunk::<{ size_of::<u64>() }>()?;
    Some((tag, u64::from_le_bytes(*number), piece))
}

/// Where a resident's handler writes the standard output of an ask.
pub struct Answering<'l> {
    line: &'l Line,
    /// The number of the ask, which each piece of its answer carries.
    number: u64,
    /// Whether the asker has been shown anything, so a failure cannot be retried.
    shown: bool,
}

impl Answering<'_> {
    /// Send one frame, waiting for room for as long as the asker's process lives,
    /// since a reader that has stopped reading stops the asker but ends nothing. A
    /// line let go or asked on again means the answer reaches nobody, and a resident
    /// asked to stop waits on no reader.
    fn send(&self, tag: u8, bytes: &[u8]) -> io::Result<()> {
        let words = self.line.words();
        if words.claim.load(Ordering::Acquire) == 0 || words.numbered.load(Ordering::Acquire) != self.number {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let mut frame = Vec::with_capacity(bytes.len() + PIECE_HEAD);
        frame.push(tag);
        frame.extend_from_slice(&self.number.to_le_bytes());
        frame.extend_from_slice(bytes);
        loop {
            match self.line.answer.send(&frame) {
                Ok(_class) => {
                    let sent = words.sent.fetch_add(1, Ordering::AcqRel) + 1;
                    self.line.answered.wake_up_to(sent);
                    return Ok(());
                }
                Err(RingError::Full) => {
                    let asker_ended = !beat_is_fresh(&words.asker_beat) && process_ended(words.claim.load(Ordering::Acquire));
                    if asker_ended || words.stop.load(Ordering::Acquire) != 0 {
                        return Err(io::ErrorKind::BrokenPipe.into());
                    }
                    let target = words.taken.load(Ordering::Acquire) + 1;
                    wait_on(&self.line.room, target, BEAT, || words.taken.load(Ordering::Acquire) >= target).map_err(bell_error)?;
                }
                Err(other) => return Err(ring_error(other)),
            }
        }
    }
}

impl Write for Answering<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        for part in bytes.chunks(MOST_TEXT) {
            self.send(TEXT, part)?;
            self.shown = true;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Take `folder`'s lock and run asks through `answer`, which gives each its exit
/// status and the messages it has for the standard error, until a stop or
/// [`IDLE_LIMIT`] with nothing asked. Once the lock is held the build's record is
/// in the folder (`record_build`), however the resident was started, and the
/// folders of other builds no run can start again are cleared. `prepare` runs
/// then, before a run can find the resident, and `between` after each answer is
/// sent, for work no asker waits on. A resident already holding the lock ends this
/// one at once, which is how two started together come to one.
///
/// # Errors
///
/// What laying out the folder or recording the build gives.
pub fn serve(
    folder: &Path,
    prepare: impl FnOnce(),
    mut answer: impl FnMut(Ask, &mut Answering<'_>) -> (u8, Vec<String>),
    mut between: impl FnMut(),
) -> io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let lock = File::options().read(true).write(true).create(true).truncate(false).open(folder.join(LOCK))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Ok(()),
        Err(std::fs::TryLockError::Error(why)) => return Err(why),
    }
    SERVING.store(true, Ordering::Release);
    record_build(folder)?;
    clear_other_builds(folder);
    prepare();
    let line = Arc::new(Line::create(folder, &folder.join(LOCK))?);
    let words = line.words();
    words.pid.store(u64::from(std::process::id()), Ordering::Release);
    words.beat.store(now_ms(), Ordering::Release);
    words.magic.store(MAGIC, Ordering::Release);
    std::env::set_current_dir(folder)?;
    let leaving = Arc::new(AtomicBool::new(false));
    let beating = {
        let (line, leaving) = (Arc::clone(&line), Arc::clone(&leaving));
        std::thread::spawn(move || {
            while !leaving.load(Ordering::Acquire) {
                line.words().beat.store(now_ms(), Ordering::Release);
                std::thread::sleep(BEAT);
            }
        })
    };
    let mut asked = words.asked.load(Ordering::Acquire);
    let mut idle_from = Instant::now();
    let mut held = Vec::new();
    let outcome = loop {
        if words.stop.load(Ordering::Acquire) != 0 || idle_from.elapsed() >= IDLE_LIMIT {
            break Ok(());
        }
        match line.ask.recv_into(&mut held) {
            Ok(_class) => {
                asked = asked.max(words.asked.load(Ordering::Acquire));
                run_ask(&line, &held, &mut answer);
                std::env::set_current_dir(folder)?;
                between();
                idle_from = Instant::now();
            }
            Err(RingError::Empty) => {
                if let Err(why) = free_a_gone_asker(&line, &mut held) {
                    break Err(why);
                }
                let target = asked + 1;
                if let Err(why) = wait_on(&line.door, target, Duration::from_secs(1), || words.asked.load(Ordering::Acquire) >= target) {
                    break Err(bell_error(why));
                }
                asked = asked.max(words.asked.load(Ordering::Acquire));
            }
            Err(other) => break Err(ring_error(other)),
        }
    };
    words.magic.store(0, Ordering::Release);
    leaving.store(true, Ordering::Release);
    match beating.join() {
        Ok(()) => outcome,
        Err(_beat_panicked) => outcome.and(Err(io::Error::other("the beat thread panicked"))),
    }
}

/// Remove the folders of builds no run can start again, binaries since rebuilt,
/// replaced or removed, where no resident of theirs still runs. What cannot be
/// removed is said in the log and left for the next resident.
fn clear_other_builds(folder: &Path) {
    let Some(builds) = folder.parent() else {
        return;
    };
    let others = match std::fs::read_dir(builds) {
        Ok(others) => others,
        Err(why) => {
            crate::message::say(format_args!("trex resident: {}: {why}", builds.display()));
            return;
        }
    };
    for other in others {
        let other = match other {
            Ok(other) => other,
            Err(why) => {
                crate::message::say(format_args!("trex resident: {}: {why}", builds.display()));
                continue;
            }
        };
        match other.file_type() {
            Ok(kind) if kind.is_dir() => {}
            Ok(_not_a_folder) => continue,
            Err(why) => {
                crate::message::say(format_args!("trex resident: {}: {why}", other.path().display()));
                continue;
            }
        }
        let other = other.path();
        if other == folder {
            continue;
        }
        match unreachable_build(&other) {
            Ok(true) => {
                if let Err(why) = std::fs::remove_dir_all(&other) {
                    crate::message::say(format_args!("trex resident: removing {}: {why}", other.display()));
                }
            }
            Ok(false) => {}
            Err(why) => crate::message::say(format_args!("trex resident: {}: {why}", other.display())),
        }
    }
}

/// Whether `other` is the folder of a build no run can start again, with no
/// resident of its own running: its record names a binary that has changed or
/// gone, or it has no record and has gone unchanged for [`SETTLED`], since a run
/// that starts a resident writes the record first.
fn unreachable_build(other: &Path) -> io::Result<bool> {
    let left_over = match std::fs::read_to_string(other.join("source")) {
        Ok(record) => record.lines().next().is_none_or(|exe| identity(Path::new(exe)).as_deref() != Some(record.as_str())),
        Err(why) if why.kind() == io::ErrorKind::NotFound => match std::fs::metadata(other)?.modified()?.elapsed() {
            Ok(unchanged) => unchanged >= SETTLED,
            Err(_changed_after_now) => false,
        },
        Err(why) => return Err(why),
    };
    if !left_over {
        return Ok(false);
    }
    let lock = match File::options().read(true).write(true).open(other.join(LOCK)) {
        Ok(lock) => lock,
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(true),
        Err(why) => return Err(why),
    };
    match lock.try_lock() {
        Ok(()) => Ok(true),
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(why)) => Err(why),
    }
}

/// Send `messages`, then the frame `last` that ends an answer. An asker gone by
/// then has nothing left to tell, and is passed over in silence. A frame that
/// cannot be sent for another cause, a doorbell's or the ring's, is said in the
/// trace, which keeps its own handle of the resident's log and writes to no
/// asker.
fn finish(answering: &Answering<'_>, messages: &[String], last: &[u8]) {
    for told in messages {
        match answering.send(MESSAGE, format!("{told}\n").as_bytes()) {
            Ok(()) => {}
            Err(gone) if gone.kind() == io::ErrorKind::BrokenPipe => return,
            Err(why) => {
                crate::trace::event(format_args!("a message of an answer was not sent: {why}"));
                return;
            }
        }
    }
    match answering.send(last[0], &last[1..]) {
        Ok(()) => {}
        Err(gone) if gone.kind() == io::ErrorKind::BrokenPipe => {}
        Err(why) => crate::trace::event(format_args!("the end of an answer was not sent: {why}")),
    }
}

/// Run one ask and send what it comes to. A panic ends the ask, not the resident.
fn run_ask(line: &Line, held: &[u8], answer: &mut impl FnMut(Ask, &mut Answering<'_>) -> (u8, Vec<String>)) {
    // A run posts every ask with its number, so bytes with none are no run's.
    let Some((number, held)) = held.split_first_chunk::<{ size_of::<u64>() }>() else {
        return;
    };
    let mut answering = Answering { line, number: u64::from_le_bytes(*number), shown: false };
    let Some(ask) = Ask::decoded(held) else {
        finish(&answering, &[], &[DECLINED]);
        return;
    };
    match catch_unwind(AssertUnwindSafe(|| answer(ask, &mut answering))) {
        Ok((status, messages)) => finish(&answering, &messages, &[DONE, status]),
        Err(payload) if payload.is::<AskerGone>() => {}
        Err(_panicked) if !answering.shown => finish(&answering, &[], &[DECLINED]),
        Err(_panicked) => finish(&answering, &["trex: the resident failed partway".to_string()], &[DONE, 2]),
    }
}

/// With nothing being asked, free a line whose asker's process has ended, and drop
/// what it left in the ring. An asker still running holds the line and the answer
/// waiting there, however long it has been quiet.
fn free_a_gone_asker(line: &Line, held: &mut Vec<u8>) -> io::Result<()> {
    let words = line.words();
    let claim = words.claim.load(Ordering::Acquire);
    if claim == 0 || beat_is_fresh(&words.asker_beat) || !process_ended(claim) {
        return Ok(());
    }
    loop {
        match line.answer.recv_into(held) {
            Ok(_class) => {
                words.taken.fetch_add(1, Ordering::AcqRel);
            }
            Err(RingError::Empty) => break,
            Err(other) => return Err(ring_error(other)),
        }
    }
    words.claim.store(0, Ordering::Release);
    Ok(())
}

/// The process's standard output and error pointed at two pipes for the length of
/// a command run for an asker, and put back as they were when this is dropped,
/// the standard output's buffer written to its pipe first. It holds this process's
/// own handles, so one thread makes it and drops it.
pub struct Swapped {
    #[cfg(windows)]
    before: [*mut core::ffi::c_void; 2],
    #[cfg(unix)]
    before: [libc::c_int; 2],
}

/// The standard output's and the standard error's slots, `(DWORD)-11` and
/// `(DWORD)-12`.
#[cfg(windows)]
const STD_SLOTS: [u32; 2] = [0xFFFF_FFF5, 0xFFFF_FFF4];

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetStdHandle(slot: u32) -> *mut core::ffi::c_void;
    fn SetStdHandle(slot: u32, handle: *mut core::ffi::c_void) -> i32;
}

impl Swapped {
    /// Point the standard output at `out` and the standard error at `err`, pipes
    /// the caller keeps open for as long as it keeps the returned value.
    ///
    /// # Errors
    ///
    /// What writing out the standard output's buffer or pointing either handle
    /// gives, with both put back as they were.
    #[cfg(windows)]
    pub fn to(out: &std::io::PipeWriter, err: &std::io::PipeWriter) -> io::Result<Swapped> {
        use std::os::windows::io::AsRawHandle;
        io::stdout().flush()?;
        // SAFETY: the call reads this process's own standard handles.
        let swapped = Swapped { before: STD_SLOTS.map(|slot| unsafe { GetStdHandle(slot) }) };
        for (slot, to) in STD_SLOTS.into_iter().zip([out.as_raw_handle(), err.as_raw_handle()]) {
            // SAFETY: `to` is a pipe this process holds, open for as long as the
            // swap, and dropping `swapped` puts back what was there.
            if unsafe { SetStdHandle(slot, to) } == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(swapped)
    }

    /// As on Windows, by copies of the descriptors 1 and 2.
    ///
    /// # Errors
    ///
    /// What writing out the standard output's buffer, copying a descriptor or
    /// pointing one gives, with both put back as they were.
    #[cfg(unix)]
    pub fn to(out: &std::io::PipeWriter, err: &std::io::PipeWriter) -> io::Result<Swapped> {
        use std::os::fd::AsRawFd;
        io::stdout().flush()?;
        // SAFETY: the calls copy descriptors this process holds.
        let before = [1, 2].map(|fd| unsafe { libc::dup(fd) });
        if before.iter().any(|&saved| saved < 0) {
            let why = io::Error::last_os_error();
            for saved in before.into_iter().filter(|&saved| saved >= 0) {
                // SAFETY: `saved` is a copy made above and closed once.
                if unsafe { libc::close(saved) } != 0 {
                    crate::trace::say(format_args!("trex resident: closing a copy of a standard descriptor: {}", io::Error::last_os_error()));
                }
            }
            return Err(why);
        }
        let swapped = Swapped { before };
        for (fd, to) in [1, 2].into_iter().zip([out.as_raw_fd(), err.as_raw_fd()]) {
            // SAFETY: both descriptors are this process's, and dropping `swapped`
            // puts back what was there.
            if unsafe { libc::dup2(to, fd) } < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(swapped)
    }

    /// Nowhere else can a command's output be pointed at an asker.
    ///
    /// # Errors
    ///
    /// Always, the host having no way this knows.
    #[cfg(not(any(windows, unix)))]
    pub fn to(_out: &std::io::PipeWriter, _err: &std::io::PipeWriter) -> io::Result<Swapped> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

impl Drop for Swapped {
    fn drop(&mut self) {
        if let Err(why) = io::stdout().flush() {
            crate::trace::say(format_args!("trex resident: writing out a command's output: {why}"));
        }
        #[cfg(windows)]
        for (slot, handle) in STD_SLOTS.into_iter().zip(self.before) {
            // SAFETY: `handle` was this slot's before the swap and is still this
            // process's.
            if unsafe { SetStdHandle(slot, handle) } == 0 {
                crate::trace::say(format_args!("trex resident: putting back a standard handle: {}", io::Error::last_os_error()));
            }
        }
        #[cfg(unix)]
        for (fd, saved) in [1, 2].into_iter().zip(self.before) {
            // SAFETY: `saved` is the copy `to` made of `fd`, put back and closed
            // once.
            if unsafe { libc::dup2(saved, fd) } < 0 {
                crate::trace::say(format_args!("trex resident: putting back a standard descriptor: {}", io::Error::last_os_error()));
            }
            // SAFETY: as above.
            if unsafe { libc::close(saved) } != 0 {
                crate::trace::say(format_args!("trex resident: closing a copy of a standard descriptor: {}", io::Error::last_os_error()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line laid out in a folder of the test's own, as a resident holding its lock
    /// lays one out, with the lock it holds, and this process as that resident.
    fn a_resident_line(name: &str) -> (PathBuf, Line, File) {
        let root = std::env::temp_dir().join(format!("trex_resident_line_{name}_{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("a folder");
        let held = File::options().read(true).write(true).create(true).truncate(false).open(root.join(LOCK)).expect("a lock file");
        held.try_lock().expect("the lock");
        let line = Line::create(&root, &root.join(LOCK)).expect("the line's files");
        line.words().pid.store(u64::from(std::process::id()), Ordering::Release);
        line.words().beat.store(now_ms(), Ordering::Release);
        line.words().magic.store(MAGIC, Ordering::Release);
        (root, line, held)
    }

    /// The id of a process that has ended, and the child that keeps the id from being
    /// used again, on the hosts where a handle does.
    fn an_ended_process() -> (u64, std::process::Child) {
        let mut child = std::process::Command::new(std::env::current_exe().expect("the test's binary"))
            .arg("--list")
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("a child");
        child.wait().expect("the child ends");
        (u64::from(child.id()), child)
    }

    /// Put in `line`'s answer ring a frame of an ask numbered `number`.
    fn send_a_piece(line: &Line, tag: u8, number: u64, piece: &[u8]) {
        let mut frame = vec![tag];
        frame.extend_from_slice(&number.to_le_bytes());
        frame.extend_from_slice(piece);
        line.answer.send(&frame).expect("room in the ring");
        line.words().sent.fetch_add(1, Ordering::AcqRel);
    }

    /// A wait on a doorbell parks at once and comes back when the bell is rung up to
    /// its target, long before its longest, and comes back at its longest where
    /// nothing rings it.
    #[test]
    fn a_wait_parks_at_once_and_wakes_when_its_bell_is_rung() {
        let (root, line, held) = a_resident_line("park");
        let bell = root.join("answered");
        let ringer = std::thread::spawn(move || {
            let ours = CrossProcessWaker::open(bell, WAITERS).expect("the bell, opened as another process opens it");
            std::thread::sleep(Duration::from_millis(50));
            ours.wake_up_to(1);
        });
        let started = Instant::now();
        wait_on(&line.answered, 1, Duration::from_secs(20), || false).expect("the wait");
        assert!(started.elapsed() < Duration::from_secs(10), "the ring woke the wait: {:?}", started.elapsed());
        ringer.join().expect("the ringing thread");
        let unrung = Instant::now();
        wait_on(&line.answered, 2, Duration::from_millis(100), || false).expect("a wait nothing rings");
        assert!(unrung.elapsed() >= Duration::from_millis(90), "a wait nothing rings lasts its longest: {:?}", unrung.elapsed());
        drop(line);
        drop(held);
        std::fs::remove_dir_all(&root).expect("the test's folder goes");
    }

    /// A beat is fresh only near now: an old one is stale, and so is one ahead of the
    /// clock, which a clock stepped back leaves, so the OS is asked about either.
    #[test]
    fn a_beat_is_fresh_only_near_now() {
        let beat = AtomicU64::new(now_ms());
        assert!(beat_is_fresh(&beat));
        beat.store(now_ms() - 60_000, Ordering::Release);
        assert!(!beat_is_fresh(&beat));
        beat.store(now_ms() + 60_000, Ordering::Release);
        assert!(!beat_is_fresh(&beat));
    }

    /// The OS tells a process that has ended from one that is running, and an id too
    /// long to name a process reads as ended.
    #[test]
    fn the_os_tells_a_process_that_ended_from_one_that_is_running() {
        assert!(!process_ended(u64::from(std::process::id())));
        let (ended, _child) = an_ended_process();
        assert!(process_ended(ended));
        assert!(process_ended(u64::MAX));
    }

    /// A beat is stamped in ms since 1970, and a clock that reads before 1970
    /// stamps 0 and says so in the trace.
    #[test]
    fn a_beat_before_1970_is_stamped_0() {
        assert_eq!(ms_since_1970(UNIX_EPOCH + Duration::from_millis(5)), 5);
        let earlier = UNIX_EPOCH.checked_sub(Duration::from_secs(1)).expect("a time before 1970 is held here");
        assert_eq!(ms_since_1970(earlier), 0);
    }

    /// A build is known by its binary's path and the route table's stamp of the
    /// binary.
    #[test]
    fn a_build_is_known_by_its_binarys_path_and_stamp() {
        let exe = std::env::current_exe().expect("the test's binary");
        let (len, written) = crate::route_table::stamp(&std::fs::metadata(&exe).expect("the test binary's metadata"));
        assert!(written > 0, "a binary written after 1970 has a write time");
        let path = exe.to_str().expect("a path that is text");
        assert_eq!(identity(&exe), Some(format!("{path}\n{len}\n{written}\n")));
    }

    /// A lock counts as held only while something holds it, and a file that is not
    /// there is held by nothing.
    #[test]
    fn a_lock_is_held_only_while_something_holds_it() {
        let (root, line, held) = a_resident_line("lock");
        assert!(lock_is_held(&root.join(LOCK)));
        assert!(!resident_ended(line.words(), &line.lock), "this process runs and holds the lock");
        drop(held);
        assert!(!lock_is_held(&root.join(LOCK)));
        assert!(resident_ended(line.words(), &line.lock), "nothing holds the lock, whoever has the id");
        assert!(!lock_is_held(&root.join("no such file")));
    }

    /// A line stays with an asker that has been quiet for as long as its process runs,
    /// with the answer waiting there for it, and goes once its process has ended.
    #[test]
    fn a_quiet_asker_keeps_its_line_and_its_answer_until_its_process_ends() {
        let (_root, line, _held) = a_resident_line("quiet");
        let words = line.words();
        let mut held_frame = Vec::new();
        words.claim.store(u64::from(std::process::id()), Ordering::Release);
        words.asker_beat.store(now_ms() - 60_000, Ordering::Release);
        send_a_piece(&line, DONE, 1, &[0]);
        free_a_gone_asker(&line, &mut held_frame).expect("the ring reads");
        assert_eq!(words.claim.load(Ordering::Acquire), u64::from(std::process::id()), "a running process keeps its line");
        assert_eq!(words.taken.load(Ordering::Acquire), 0, "and the answer waiting for it");

        let (ended, _child) = an_ended_process();
        words.claim.store(ended, Ordering::Release);
        words.asker_beat.store(now_ms(), Ordering::Release);
        free_a_gone_asker(&line, &mut held_frame).expect("the ring reads");
        assert_eq!(words.claim.load(Ordering::Acquire), ended, "a fresh beat needs no asking");
        words.asker_beat.store(now_ms() - 60_000, Ordering::Release);
        free_a_gone_asker(&line, &mut held_frame).expect("the ring reads");
        assert_eq!(words.claim.load(Ordering::Acquire), 0, "an ended process does not");
        assert_eq!(words.taken.load(Ordering::Acquire), 1, "and what it left goes");
        assert!(matches!(line.answer.recv_into(&mut held_frame), Err(RingError::Empty)));
    }

    /// A run takes only the pieces of its own ask: what an earlier ask left in the
    /// ring, its last piece among them, is dropped, and the answer is its own.
    #[test]
    fn a_run_drops_the_pieces_of_an_answer_to_another_ask() {
        let (root, resident, _held) = a_resident_line("numbered");
        send_a_piece(&resident, TEXT, 99, b"the answer to an earlier ask");
        send_a_piece(&resident, DONE, 99, &[1]);
        let asker = Line::open(&root, &root.join(LOCK)).expect("the line's files").expect("a live resident");
        let me = u64::from(std::process::id());
        asker.words().claim.store(me, Ordering::Release);
        let ask = Ask { command: "this ask's own answer".into(), folder: String::new(), args: Vec::new(), terminal: false, dumb: false, grep_colors: None };
        let mut text = Vec::new();
        let asked = std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut held_frame = Vec::new();
                while let Err(RingError::Empty) = resident.ask.recv_into(&mut held_frame) {
                    std::thread::yield_now();
                }
                run_ask(&resident, &held_frame, &mut |ask: Ask, out: &mut Answering<'_>| {
                    out.write_all(ask.command.as_bytes()).expect("the asker holds the line");
                    (7, Vec::new())
                });
            });
            held_line(&asker, me, &ask, &mut |bytes: &[u8]| text.extend_from_slice(bytes), &mut |_message: &[u8]| {})
        });
        assert_eq!(asked, Asked::Done(7));
        assert_eq!(text, b"this ask's own answer");
    }

    /// An answer stops at the first piece once nobody is waiting for it: the line let
    /// go, or asked on again.
    #[test]
    fn an_answer_stops_once_nobody_waits_for_it() {
        let (_root, line, _held) = a_resident_line("nobody");
        let words = line.words();
        words.numbered.store(5, Ordering::Release);
        words.claim.store(u64::from(std::process::id()), Ordering::Release);
        let answering = Answering { line: &line, number: 5, shown: false };
        answering.send(TEXT, b"a piece").expect("the asker holds the line");
        words.numbered.store(6, Ordering::Release);
        assert_eq!(answering.send(TEXT, b"a piece").expect_err("asked on again").kind(), io::ErrorKind::BrokenPipe);
        words.numbered.store(5, Ordering::Release);
        words.claim.store(0, Ordering::Release);
        assert_eq!(answering.send(TEXT, b"a piece").expect_err("let go").kind(), io::ErrorKind::BrokenPipe);
    }

    /// A run that finds its line gone from it leaves rather than wait on an answer
    /// that is not coming, searching for itself where nothing was shown.
    #[test]
    fn a_run_whose_line_was_taken_from_it_leaves() {
        let (root, resident, _held) = a_resident_line("taken");
        let asker = Line::open(&root, &root.join(LOCK)).expect("the line's files").expect("a live resident");
        let ask = Ask { command: "grep".into(), folder: String::new(), args: Vec::new(), terminal: false, dumb: false, grep_colors: None };
        let me = u64::from(std::process::id());
        // The beat stays fresh by this thread, as a resident's does, and no claim is
        // this run's, so only the claim can end the wait.
        let ended = AtomicBool::new(false);
        let asked = std::thread::scope(|scope| {
            scope.spawn(|| {
                while !ended.load(Ordering::Acquire) {
                    resident.words().beat.store(now_ms(), Ordering::Release);
                    std::thread::sleep(BEAT);
                }
            });
            let asked = held_line(&asker, me, &ask, &mut |_text: &[u8]| {}, &mut |_message: &[u8]| {});
            ended.store(true, Ordering::Release);
            asked
        });
        assert_eq!(asked, Asked::NotTaken);
    }

    /// An ask comes back as it went, whatever its words hold.
    #[test]
    fn an_ask_reads_as_it_was_written() {
        for ask in [
            Ask { command: "grep".into(), folder: "C:\\Temp\\a b".into(), args: vec!["-c".into(), "caf\u{e9}".into(), String::new()], terminal: true, dumb: false, grep_colors: Some("mt=01;32".into()) },
            Ask { command: String::new(), folder: String::new(), args: Vec::new(), terminal: false, dumb: true, grep_colors: None },
            Ask { command: "scan".into(), folder: "/x".into(), args: vec!["-e".into()], terminal: false, dumb: false, grep_colors: Some(String::new()) },
        ] {
            assert_eq!(Ask::decoded(&ask.encoded()).as_ref(), Some(&ask));
        }
    }

    /// Bytes cut short read as no ask, at every length.
    #[test]
    fn an_ask_cut_short_reads_as_none() {
        let ask = Ask { command: "scan".into(), folder: "here".into(), args: vec!["-c".into(), "x".into()], terminal: true, dumb: false, grep_colors: Some("a".into()) };
        let bytes = ask.encoded();
        for len in 0..bytes.len() {
            assert_eq!(Ask::decoded(&bytes[..len]), None, "{len}");
        }
    }

    /// A folder is left over when the binary its record names has changed or gone,
    /// or when it has no record and has gone unchanged a while, and never while a
    /// resident holds its lock.
    #[test]
    fn a_folder_is_left_over_only_when_no_run_can_start_its_build() {
        let root = std::env::temp_dir().join(format!("trex_resident_unit_{}", std::process::id()));
        let other = root.join("other");
        std::fs::create_dir_all(&other).expect("a folder");
        assert!(!unreachable_build(&other).expect("a folder just made"), "a folder a run may be laying out");
        std::fs::write(other.join("source"), "/no/such/folder/trex.exe\n1\n2\n").expect("a record");
        assert!(unreachable_build(&other).expect("a record of a binary gone"));
        let lock = File::create(other.join("lock")).expect("a lock file");
        lock.try_lock().expect("the lock");
        assert!(!unreachable_build(&other).expect("a held lock"), "a resident still runs there");
        drop(lock);
        assert!(unreachable_build(&other).expect("a free lock"));
        let exe = std::env::current_exe().expect("the test's binary");
        std::fs::write(other.join("source"), identity(&exe).expect("the test binary's identity")).expect("a record");
        assert!(!unreachable_build(&other).expect("a record of a binary that runs"));
        std::fs::remove_dir_all(&root).expect("the test's own folder");
    }

    /// A word on a command line keeps its spaces and quotes, and the backslashes
    /// before a quote or the line's own closing quote double.
    #[cfg(windows)]
    #[test]
    fn a_quoted_word_doubles_the_backslashes_before_a_quote() {
        for (word, line) in [
            ("C:\\Program Files\\TREX\\trex.exe", "\"C:\\Program Files\\TREX\\trex.exe\""),
            ("C:\\folder\\", "\"C:\\folder\\\\\""),
            ("say \"hi\"", "\"say \\\"hi\\\"\""),
            ("a\\\"b", "\"a\\\\\\\"b\""),
            ("", "\"\""),
        ] {
            let mut quoted_line = Vec::new();
            quoted(std::ffi::OsStr::new(word), &mut quoted_line);
            assert_eq!(String::from_utf16(&quoted_line).expect("text"), line, "{word}");
        }
    }
}

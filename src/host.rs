//! The host as the operating system reports it. Its caches, read once: the
//! bytes of the last-level cache a group of cores shares and of one core's
//! L2. A reading that keeps a working set in cache sizes it by these; where
//! the host says nothing, each is `None`, the note says why, and the reading
//! takes the path that needs no cache. Its memory: what the process may use,
//! the physical memory or less where a job object's limit (Windows) or a
//! cgroup's (Linux) is smaller, which sizes what a process keeps; and what it
//! can take now, read at each call, which decides what a reading keeps in
//! memory. And the disk a spill file takes, reserved before a byte of it is
//! written, so a full disk is an error rather than a fault when a page is
//! first written.
//!
//! The calls a platform makes are foreign functions on Windows, macOS,
//! FreeBSD and the other Unixes, so this module allows unsafe code for those
//! calls alone.
#![allow(unsafe_code)]


/// Whether this platform has a memory probe, so [`available_memory`] gives a
/// figure: Windows, Linux, Android, macOS and FreeBSD.
pub const MEMORY_PROBE: bool = cfg!(any(windows, target_os = "linux", target_os = "android", target_os = "macos", target_os = "freebsd"));

/// The cache sizes the host reports.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Caches {
    /// The bytes of one core's L2 cache.
    pub l2_bytes: Option<u64>,
    /// The bytes of the last-level cache a group of cores shares: the L3
    /// where there is one, else the L2.
    pub last_level_bytes: Option<u64>,
    /// What the host said where it did not give a size.
    pub note: Option<String>,
}

/// The host's caches, probed on the first call and kept for the process.
/// Two first calls at once may each probe; one answer is kept.
#[must_use]
pub fn caches() -> &'static Caches {
    static CACHES: crate::set_once::SetOnce<Caches> = crate::set_once::SetOnce::new();
    CACHES.get_or_build(probe)
}

/// `caches` with the last level filled in from the L2 where no L3 is
/// reported. The probes of Windows, Linux and macOS call it; the others
/// report no cache.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn settled(mut caches: Caches) -> Caches {
    if caches.last_level_bytes.is_none() {
        caches.last_level_bytes = caches.l2_bytes;
    }
    caches
}

/// The larger of `current` and `bytes`, for the probes that read the caches
/// one row at a time.
#[cfg(any(windows, target_os = "linux"))]
fn largest(current: Option<u64>, bytes: u64) -> Option<u64> {
    Some(current.map_or(bytes, |c| c.max(bytes)))
}

#[cfg(windows)]
fn probe() -> Caches {
    /// One row of the processor information table: the processors the row
    /// is about, what it relates, and a union of sixteen bytes; for a cache
    /// row the union is the level, the associativity, the line size, the
    /// size and the kind, in that order.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Row {
        mask: usize,
        relationship: u32,
        rest: [u64; 2],
    }
    const RELATION_CACHE: u32 = 2;
    const KIND_INSTRUCTION: u32 = 1;
    const KIND_TRACE: u32 = 3;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalProcessorInformation(buffer: *mut Row, length: *mut u32) -> i32;
    }
    let mut length: u32 = 0;
    // SAFETY: a null buffer with a length of zero asks for the table's size,
    // which the call writes to `length` and nothing else.
    unsafe { GetLogicalProcessorInformation(std::ptr::null_mut(), &mut length) };
    let count = (length as usize).div_ceil(size_of::<Row>());
    if count == 0 {
        return Caches { note: Some(format!("GetLogicalProcessorInformation gave no table: {}", std::io::Error::last_os_error())), ..Caches::default() };
    }
    let mut table = vec![Row { mask: 0, relationship: 0, rest: [0; 2] }; count];
    let mut length = u32::try_from(count * size_of::<Row>()).expect("the table's byte count came from the first call as a u32");
    // SAFETY: `table` holds `length` bytes of rows, and the call fills at
    // most that many, writing the bytes it filled to `length`.
    let filled = unsafe { GetLogicalProcessorInformation(table.as_mut_ptr(), &mut length) };
    if filled == 0 {
        return Caches { note: Some(format!("GetLogicalProcessorInformation refused a table of {length} bytes: {}", std::io::Error::last_os_error())), ..Caches::default() };
    }
    let rows = (length as usize / size_of::<Row>()).min(table.len());
    let mut caches = Caches::default();
    for row in &table[..rows] {
        if row.relationship != RELATION_CACHE {
            continue;
        }
        let head = row.rest[0].to_le_bytes();
        let level = head[0];
        let size = u64::from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]));
        let kind = u32::try_from(row.rest[1] & 0xFFFF_FFFF).expect("the low half of a word");
        if size == 0 || kind == KIND_INSTRUCTION || kind == KIND_TRACE {
            continue;
        }
        match level {
            2 => caches.l2_bytes = largest(caches.l2_bytes, size),
            3 => caches.last_level_bytes = largest(caches.last_level_bytes, size),
            _ => {}
        }
    }
    if caches.l2_bytes.is_none() && caches.last_level_bytes.is_none() {
        caches.note = Some(format!("GetLogicalProcessorInformation gave {rows} rows and no data cache of level two or three"));
    }
    settled(caches)
}

#[cfg(target_os = "linux")]
fn probe() -> Caches {
    let base = std::path::Path::new("/sys/devices/system/cpu/cpu0/cache");
    let mut caches = Caches::default();
    // The entries are numbered without a gap, so the first absent one ends
    // the list.
    for index in 0.. {
        let dir = base.join(format!("index{index}"));
        if !dir.is_dir() {
            if index == 0 {
                caches.note = Some(format!("{} lists no cache", base.display()));
            }
            break;
        }
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).map_err(|e| format!("{}/{name}: {e}", dir.display()));
        let level = match read("level") {
            Ok(level) => level,
            Err(why) => {
                caches.note = Some(why);
                continue;
            }
        };
        let kind = match read("type") {
            Ok(kind) => kind,
            Err(why) => {
                caches.note = Some(why);
                continue;
            }
        };
        if kind.trim() == "Instruction" {
            continue;
        }
        let size = match read("size") {
            Ok(size) => size,
            Err(why) => {
                caches.note = Some(why);
                continue;
            }
        };
        let bytes = match sysfs_bytes(size.trim()) {
            Ok(bytes) => bytes,
            Err(why) => {
                caches.note = Some(format!("{}/size: {why}", dir.display()));
                continue;
            }
        };
        match level.trim() {
            "2" => caches.l2_bytes = largest(caches.l2_bytes, bytes),
            "3" => caches.last_level_bytes = largest(caches.last_level_bytes, bytes),
            _ => {}
        }
    }
    settled(caches)
}

/// The bytes a sysfs size names: a count with a K or M suffix.
///
/// # Errors
///
/// A size that is not a count, naming it.
#[cfg(target_os = "linux")]
fn sysfs_bytes(size: &str) -> Result<u64, String> {
    let (digits, scale) = match size.strip_suffix('K') {
        Some(d) => (d, 1024),
        None => match size.strip_suffix('M') {
            Some(d) => (d, 1024 * 1024),
            None => (size, 1),
        },
    };
    digits.parse::<u64>().map(|n| n * scale).map_err(|e| format!("{size}: {e}"))
}

#[cfg(target_os = "macos")]
fn probe() -> Caches {
    use std::ffi::{CStr, c_char, c_int, c_void};
    unsafe extern "C" {
        fn sysctlbyname(name: *const c_char, value: *mut c_void, length: *mut usize, new: *mut c_void, new_length: usize) -> c_int;
    }
    let read = |name: &CStr| -> Result<u64, String> {
        let mut value: u64 = 0;
        let mut length = size_of::<u64>();
        // SAFETY: `value` is eight writable bytes and `length` says so; the
        // call writes the integer the name holds into them.
        let result = unsafe { sysctlbyname(name.as_ptr(), std::ptr::from_mut(&mut value).cast(), &mut length, std::ptr::null_mut(), 0) };
        if result != 0 {
            return Err(format!("sysctl {}: {}", name.to_string_lossy(), std::io::Error::last_os_error()));
        }
        if value == 0 {
            return Err(format!("sysctl {} is zero", name.to_string_lossy()));
        }
        Ok(value)
    };
    let mut caches = Caches::default();
    match read(c"hw.l2cachesize").or_else(|_| read(c"hw.perflevel0.l2cachesize")) {
        Ok(bytes) => caches.l2_bytes = Some(bytes),
        Err(why) => caches.note = Some(why),
    }
    match read(c"hw.l3cachesize") {
        Ok(bytes) => caches.last_level_bytes = Some(bytes),
        Err(why) => {
            if caches.l2_bytes.is_none() {
                caches.note = Some(why);
            }
        }
    }
    settled(caches)
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn probe() -> Caches {
    Caches { note: Some("no cache probe on this platform".to_string()), ..Caches::default() }
}

/// The bytes of memory the process can take now: the physical memory it can
/// take without the host paging, or less where a limit on the process leaves
/// it less. On Windows that is `ullAvailPhys`, or less: `ullAvailPageFile`,
/// what the system can still commit, and the room left under the limits of
/// the job object the process is in, its limit for one process less what this
/// process has committed and its limit for the whole job less what the job has
/// committed; on Linux and Android `MemAvailable`, or the room left under the
/// limits of the cgroups the process is in; on macOS and FreeBSD the free and
/// inactive pages. Read at each call, since other processes move it.
///
/// # Errors
///
/// What the host said where it gave no figure.
#[cfg(windows)]
pub fn available_memory() -> Result<u64, String> {
    let status = memory_status()?;
    let mut available = status.available_physical.min(status.available_page_file);
    let job = job_limits()?;
    if let Some(limit) = job.process {
        available = available.min(limit.saturating_sub(process_commit()?));
    }
    if let Some(limit) = job.whole {
        available = available.min(limit.saturating_sub(job_commit()?));
    }
    Ok(available)
}

/// The bytes of memory the process may use: the host's physical memory, or
/// less where a limit on the process is smaller. On Windows that is
/// `ullTotalPhys`, or less: `ullTotalPageFile`, the most the system may
/// commit, and the limits of the job object the process is in, for one
/// process and for the whole job (GlobalMemoryStatusEx reports neither job
/// limit); on Linux and Android `MemTotal`, or the smallest limit of the
/// cgroups the process is in; `hw.memsize` on macOS and `hw.physmem` on
/// FreeBSD.
///
/// # Errors
///
/// What the host said where it gave no figure.
#[cfg(windows)]
pub fn total_memory() -> Result<u64, String> {
    let status = memory_status()?;
    let mut total = status.total_physical.min(status.total_page_file);
    let job = job_limits()?;
    for limit in [job.process, job.whole].into_iter().flatten() {
        total = total.min(limit);
    }
    Ok(total)
}

/// The bytes a limit on the process holds it to, where that limit is below
/// the memory it could use with none: on Windows the smaller of the limits of
/// the job object the process is in, for one process and for the whole job,
/// where it is below `ullTotalPhys` and `ullTotalPageFile`; on Linux and
/// Android the smallest limit of the cgroups the process is in, where it is
/// below `MemTotal`. `None` where no limit holds the process below that, and
/// on every other platform. A limit it gives is what [`total_memory`] gives.
///
/// # Errors
///
/// What the host said where it gave no figure.
#[cfg(windows)]
pub(crate) fn memory_cap() -> Result<Option<u64>, String> {
    let status = memory_status()?;
    let job = job_limits()?;
    let unlimited = status.total_physical.min(status.total_page_file);
    Ok([job.process, job.whole].into_iter().flatten().min().filter(|&cap| cap < unlimited))
}

/// The memory status `GlobalMemoryStatusEx` fills: its own length, the load,
/// then the physical, page-file and virtual totals with what is available of
/// each, and the extended virtual memory available.
#[cfg(windows)]
#[repr(C)]
struct MemoryStatus {
    length: u32,
    load: u32,
    total_physical: u64,
    available_physical: u64,
    total_page_file: u64,
    available_page_file: u64,
    total_virtual: u64,
    available_virtual: u64,
    available_extended_virtual: u64,
}

/// The host's memory status as `GlobalMemoryStatusEx` reads it now.
///
/// # Errors
///
/// The host's refusal.
#[cfg(windows)]
fn memory_status() -> Result<MemoryStatus, String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(status: *mut MemoryStatus) -> i32;
    }
    let mut status = MemoryStatus {
        length: u32::try_from(size_of::<MemoryStatus>()).expect("the status is 64 bytes"),
        load: 0,
        total_physical: 0,
        available_physical: 0,
        total_page_file: 0,
        available_page_file: 0,
        total_virtual: 0,
        available_virtual: 0,
        available_extended_virtual: 0,
    };
    // SAFETY: `status` is a MEMORYSTATUSEX whose length field holds its
    // size, as the call requires, and the call writes the rest of it.
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return Err(format!("GlobalMemoryStatusEx: {}", std::io::Error::last_os_error()));
    }
    Ok(status)
}

/// The memory limits of a job object: the most one of its processes may
/// commit, and the most all of them may commit together, each `None` where
/// the job sets no such limit; both `None` for a process in no job.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct JobLimits {
    process: Option<u64>,
    whole: Option<u64>,
}

/// The extended limits `QueryInformationJobObject` fills: the basic limits,
/// the I/O counters, the memory limits and the memory peaks.
#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct ExtendedLimits {
    per_process_user_time: i64,
    per_job_user_time: i64,
    flags: u32,
    minimum_working_set: usize,
    maximum_working_set: usize,
    active_processes: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
    io: [u64; 6],
    process_memory: usize,
    job_memory: usize,
    peak_process_memory: usize,
    peak_job_memory: usize,
}

/// The flag of a job's limit on what one of its processes may commit.
#[cfg(windows)]
const JOB_OBJECT_LIMIT_PROCESS_MEMORY: u32 = 0x100;

/// The flag of a job's limit on what all of its processes may commit together.
#[cfg(windows)]
const JOB_OBJECT_LIMIT_JOB_MEMORY: u32 = 0x200;

/// The memory limits of the job object this process is in, the immediate one
/// where jobs are nested, so a limit set only on a job further out is not
/// read; none for a process in no job.
///
/// # Errors
///
/// The host's refusal to say whether the process is in a job, or to give the
/// job's limits.
#[cfg(windows)]
fn job_limits() -> Result<JobLimits, String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn IsProcessInJob(process: *mut std::ffi::c_void, job: *mut std::ffi::c_void, result: *mut i32) -> i32;
    }
    let mut in_job = 0i32;
    // SAFETY: the pseudo handle GetCurrentProcess gives names this process and
    // needs no closing; a null job asks about any job; `in_job` is the BOOL
    // the call writes.
    if unsafe { IsProcessInJob(GetCurrentProcess(), std::ptr::null_mut(), &mut in_job) } == 0 {
        return Err(format!("IsProcessInJob: {}", std::io::Error::last_os_error()));
    }
    if in_job == 0 {
        return Ok(JobLimits::default());
    }
    job_limits_of(std::ptr::null_mut())
}

/// The memory limits of `job`, or of this process's immediate job where `job`
/// is null.
///
/// # Errors
///
/// The host's refusal to give the job's limits.
#[cfg(windows)]
fn job_limits_of(job: *mut std::ffi::c_void) -> Result<JobLimits, String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryInformationJobObject(job: *mut std::ffi::c_void, class: i32, info: *mut std::ffi::c_void, length: u32, returned: *mut u32) -> i32;
    }
    const EXTENDED_LIMIT_INFORMATION: i32 = 9;
    let mut limits = ExtendedLimits::default();
    let length = u32::try_from(size_of::<ExtendedLimits>()).expect("the limits are 144 bytes");
    // SAFETY: `limits` is a JOBOBJECT_EXTENDED_LIMIT_INFORMATION of `length`
    // bytes, which the call fills, and the count of bytes returned is not
    // asked for.
    if unsafe { QueryInformationJobObject(job, EXTENDED_LIMIT_INFORMATION, (&raw mut limits).cast(), length, std::ptr::null_mut()) } == 0 {
        return Err(format!("QueryInformationJobObject: {}", std::io::Error::last_os_error()));
    }
    let limit = |flag: u32, bytes: usize| ((limits.flags & flag) != 0).then_some(bytes as u64);
    Ok(JobLimits { process: limit(JOB_OBJECT_LIMIT_PROCESS_MEMORY, limits.process_memory), whole: limit(JOB_OBJECT_LIMIT_JOB_MEMORY, limits.job_memory) })
}

/// The bytes this process has committed, its private usage as
/// `K32GetProcessMemoryInfo` gives it.
///
/// # Errors
///
/// The host's refusal.
#[cfg(windows)]
fn process_commit() -> Result<u64, String> {
    /// The process's memory counters: their own length, the page faults, the
    /// working set, pool and page-file sizes with their peaks, and the private
    /// usage.
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        length: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        quota_peak_paged_pool: usize,
        quota_paged_pool: usize,
        quota_peak_non_paged_pool: usize,
        quota_non_paged_pool: usize,
        page_file: usize,
        peak_page_file: usize,
        private: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn K32GetProcessMemoryInfo(process: *mut std::ffi::c_void, counters: *mut Counters, length: u32) -> i32;
    }
    let length = u32::try_from(size_of::<Counters>()).expect("the counters fit a u32's count of bytes");
    let mut counters = Counters { length, ..Counters::default() };
    // SAFETY: the pseudo handle GetCurrentProcess gives names this process and
    // needs no closing; `counters` is a PROCESS_MEMORY_COUNTERS_EX whose
    // length field and `length` both give its size, which the call fills.
    if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, length) } == 0 {
        return Err(format!("K32GetProcessMemoryInfo: {}", std::io::Error::last_os_error()));
    }
    Ok(counters.private as u64)
}

/// The bytes all processes of this process's immediate job have committed
/// together, as `QueryInformationJobObject` gives the job's memory use.
///
/// # Errors
///
/// The host's refusal.
#[cfg(windows)]
fn job_commit() -> Result<u64, String> {
    /// The job's memory use: what its processes commit now, and the most they
    /// have committed together.
    #[repr(C)]
    #[derive(Default)]
    struct Usage {
        now: u64,
        peak: u64,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryInformationJobObject(job: *mut std::ffi::c_void, class: i32, info: *mut std::ffi::c_void, length: u32, returned: *mut u32) -> i32;
    }
    const MEMORY_USAGE_INFORMATION: i32 = 28;
    let mut usage = Usage::default();
    let length = u32::try_from(size_of::<Usage>()).expect("the use is 16 bytes");
    // SAFETY: a null job names this process's immediate job; `usage` is a
    // JOBOBJECT_MEMORY_USAGE_INFORMATION of `length` bytes, which the call
    // fills, and the count of bytes returned is not asked for.
    if unsafe { QueryInformationJobObject(std::ptr::null_mut(), MEMORY_USAGE_INFORMATION, (&raw mut usage).cast(), length, std::ptr::null_mut()) } == 0 {
        return Err(format!("QueryInformationJobObject: {}", std::io::Error::last_os_error()));
    }
    Ok(usage.now)
}

/// The bytes of memory the process can take now: the physical memory it can
/// take without the host paging, or less where a limit on the process leaves
/// it less. On Windows that is `ullAvailPhys`, or `ullAvailPageFile`, the
/// memory the process may still commit, where that is smaller, as a job
/// object's memory limit makes it; on Linux and Android `MemAvailable`, or
/// the room left under the limits of the cgroups the process is in; on macOS
/// and FreeBSD the free and inactive pages. Read at each call, since other
/// processes move it.
///
/// # Errors
///
/// What the host said where it gave no figure.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn available_memory() -> Result<u64, String> {
    let text = std::fs::read_to_string("/proc/meminfo").map_err(|e| format!("/proc/meminfo: {e}"))?;
    let mut available = meminfo_available(&text)?;
    for group in limiting_groups() {
        available = available.min(group.room()?);
    }
    Ok(available)
}

/// The bytes of memory the process may use: the host's physical memory, or
/// less where a limit on the process is smaller. On Windows that is
/// `ullTotalPhys`, or `ullTotalPageFile`, the most the process may commit,
/// where that is smaller, as a job object's memory limit makes it; on Linux
/// and Android `MemTotal`, or the smallest limit of the cgroups the process
/// is in; `hw.memsize` on macOS and `hw.physmem` on FreeBSD.
///
/// # Errors
///
/// What the host said where it gave no figure.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn total_memory() -> Result<u64, String> {
    let text = std::fs::read_to_string("/proc/meminfo").map_err(|e| format!("/proc/meminfo: {e}"))?;
    let mut total = meminfo_bytes(&text, "MemTotal")?;
    for group in limiting_groups() {
        total = total.min(group.limit);
    }
    Ok(total)
}

/// The bytes a limit on the process holds it to, where that limit is below
/// the memory it could use with none: on Windows the smaller of the limits of
/// the job object the process is in, for one process and for the whole job,
/// where it is below `ullTotalPhys` and `ullTotalPageFile`; on Linux and
/// Android the smallest limit of the cgroups the process is in, where it is
/// below `MemTotal`. `None` where no limit holds the process below that, and
/// on every other platform. A limit it gives is what [`total_memory`] gives.
///
/// # Errors
///
/// What the host said where it gave no figure.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) fn memory_cap() -> Result<Option<u64>, String> {
    let text = std::fs::read_to_string("/proc/meminfo").map_err(|e| format!("/proc/meminfo: {e}"))?;
    let unlimited = meminfo_bytes(&text, "MemTotal")?;
    Ok(limiting_groups().iter().map(|group| group.limit).min().filter(|&cap| cap < unlimited))
}

/// The bytes the `MemAvailable` line of a `/proc/meminfo` text names.
///
/// # Errors
///
/// A text with no such line, or one whose count is not kilobytes.
#[cfg(any(test, target_os = "linux", target_os = "android"))]
fn meminfo_available(text: &str) -> Result<u64, String> {
    meminfo_bytes(text, "MemAvailable")
}

/// The bytes the `field` line of a `/proc/meminfo` text names.
///
/// # Errors
///
/// A text with no such line, or one whose count is not kilobytes.
#[cfg(any(test, target_os = "linux", target_os = "android"))]
fn meminfo_bytes(text: &str, field: &str) -> Result<u64, String> {
    let line = text
        .lines()
        .find_map(|line| line.strip_prefix(field).and_then(|rest| rest.strip_prefix(':')))
        .ok_or_else(|| format!("/proc/meminfo has no {field} line"))?;
    let count = line.trim().strip_suffix("kB").ok_or_else(|| format!("{field}:{line} is not in kB"))?;
    let kilobytes = count.trim().parse::<u64>().map_err(|e| format!("{field}:{line}: {e}"))?;
    Ok(kilobytes * 1024)
}

/// A cgroup whose memory limit binds the process: the limit, and the file
/// that holds the bytes the group uses now.
#[cfg(any(test, target_os = "linux", target_os = "android"))]
#[derive(Clone, Debug, PartialEq, Eq)]
struct Group {
    /// The bytes the group may use.
    limit: u64,
    /// The file that holds the bytes the group uses now: `memory.current`
    /// under cgroup v2, `memory.usage_in_bytes` under v1.
    usage: std::path::PathBuf,
}

#[cfg(any(target_os = "linux", target_os = "android"))]
impl Group {
    /// The bytes the group may still take, read now.
    ///
    /// # Errors
    ///
    /// The usage file could not be read or has no count of bytes.
    fn room(&self) -> Result<u64, String> {
        let text = std::fs::read_to_string(&self.usage).map_err(|e| format!("{}: {e}", self.usage.display()))?;
        room_left(self.limit, &text).map_err(|why| format!("{}: {why}", self.usage.display()))
    }
}

/// The bytes left under `limit` once a group uses what the usage file's
/// `text` counts, none where it uses more.
///
/// # Errors
///
/// A text that is not a count of bytes.
#[cfg(any(test, target_os = "linux", target_os = "android"))]
fn room_left(limit: u64, text: &str) -> Result<u64, String> {
    let used = text.trim().parse::<u64>().map_err(|e| format!("{text:?} is not a count of bytes: {e}"))?;
    Ok(limit.saturating_sub(used))
}

/// The cgroups whose memory limits bind the process, found on the first call
/// and kept for the process. Two first calls at once may each look; one
/// answer is kept.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn limiting_groups() -> &'static [Group] {
    static GROUPS: crate::set_once::SetOnce<Vec<Group>> = crate::set_once::SetOnce::new();
    GROUPS.get_or_build(|| groups(&|path: &std::path::Path| std::fs::read_to_string(path)))
}

/// The cgroups whose memory limits bind the process, read through `read`:
/// its groups as `/proc/self/cgroup` names them, placed in the hierarchies
/// `/proc/self/mountinfo` mounts, each walked up to the top of its mount.
/// Under cgroup v2 a group binds where its `memory.max` holds a count, and
/// under v1 where its `memory.limit_in_bytes` does. The nearest group comes
/// first; there are none where the host has no cgroups.
#[cfg(any(test, target_os = "linux", target_os = "android"))]
fn groups(read: &dyn Fn(&std::path::Path) -> std::io::Result<String>) -> Vec<Group> {
    let Some(own) = text_at(read, std::path::Path::new("/proc/self/cgroup")) else {
        return Vec::new();
    };
    let Some(mounts) = text_at(read, std::path::Path::new("/proc/self/mountinfo")) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for hierarchy in [Hierarchy::V2, Hierarchy::V1] {
        if let (Some(path), Some(mount)) = (hierarchy.own_path(&own), hierarchy.mount(&mounts)) {
            found.extend(hierarchy.limits(read, &mount.folder_of(path), &mount.point));
        }
    }
    found
}

/// The text of the file at `path` as `read` gives it, or `None` where there
/// is no such file or it cannot be read. The trace says why for any reason
/// but the file's absence, which only says the host keeps no such file.
#[cfg(any(test, target_os = "linux", target_os = "android"))]
fn text_at(read: &dyn Fn(&std::path::Path) -> std::io::Result<String>, path: &std::path::Path) -> Option<String> {
    match read(path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            crate::trace::event(format_args!("{} could not be read, so it limits no memory here: {e}", path.display()));
            None
        }
    }
}

/// A cgroup hierarchy that can limit memory: the unified v2 hierarchy, or
/// v1's memory controller.
#[cfg(any(test, target_os = "linux", target_os = "android"))]
#[derive(Clone, Copy, Debug)]
enum Hierarchy {
    V2,
    V1,
}

#[cfg(any(test, target_os = "linux", target_os = "android"))]
impl Hierarchy {
    /// The file that holds a group's memory limit.
    fn limit_file(self) -> &'static str {
        match self {
            Hierarchy::V2 => "memory.max",
            Hierarchy::V1 => "memory.limit_in_bytes",
        }
    }

    /// The file that holds the bytes a group uses now.
    fn usage_file(self) -> &'static str {
        match self {
            Hierarchy::V2 => "memory.current",
            Hierarchy::V1 => "memory.usage_in_bytes",
        }
    }

    /// The process's group in this hierarchy, from a `/proc/self/cgroup`
    /// text: the line `0::<group>` under v2, and the line whose controllers
    /// name `memory` under v1.
    fn own_path(self, text: &str) -> Option<&str> {
        text.lines().find_map(|line| {
            let mut fields = line.splitn(3, ':');
            let id = fields.next()?;
            let controllers = fields.next()?;
            let path = fields.next()?;
            let ours = match self {
                Hierarchy::V2 => id == "0" && controllers.is_empty(),
                Hierarchy::V1 => controllers.split(',').any(|controller| controller == "memory"),
            };
            if ours { Some(path) } else { None }
        })
    }

    /// Where this hierarchy is mounted, from a `/proc/self/mountinfo` text:
    /// the first mount of file system type `cgroup2` under v2, and of type
    /// `cgroup` with the `memory` option under v1.
    fn mount(self, text: &str) -> Option<Mount> {
        text.lines().find_map(|line| {
            let (head, tail) = line.split_once(" - ")?;
            let mut head = head.split(' ');
            let root = head.nth(3)?;
            let point = head.next()?;
            let mut tail = tail.split(' ');
            let kind = tail.next()?;
            let options = tail.nth(1)?;
            let ours = match self {
                Hierarchy::V2 => kind == "cgroup2",
                Hierarchy::V1 => kind == "cgroup" && options.split(',').any(|option| option == "memory"),
            };
            if ours { Some(Mount { root: unescaped(root).into(), point: unescaped(point).into() }) } else { None }
        })
    }

    /// The groups with a memory limit from `folder` up to `top`, the top
    /// included, the nearest first.
    fn limits(self, read: &dyn Fn(&std::path::Path) -> std::io::Result<String>, folder: &std::path::Path, top: &std::path::Path) -> Vec<Group> {
        let mut found = Vec::new();
        let mut at = Some(folder);
        while let Some(here) = at {
            let file = here.join(self.limit_file());
            if let Some(text) = text_at(read, &file) {
                match limit_count(&text) {
                    Ok(Some(limit)) => found.push(Group { limit, usage: here.join(self.usage_file()) }),
                    Ok(None) => {}
                    Err(why) => crate::trace::event(format_args!("{} limits no memory here: {why}", file.display())),
                }
            }
            at = if here == top { None } else { here.parent().filter(|parent| parent.starts_with(top)) };
        }
        found
    }
}

/// Where a cgroup hierarchy is mounted: the group the mount shows at its top,
/// and the folder it is mounted on.
#[cfg(any(test, target_os = "linux", target_os = "android"))]
#[derive(Clone, Debug, PartialEq, Eq)]
struct Mount {
    /// The group the mount shows at its top, `/` for the whole hierarchy.
    root: std::path::PathBuf,
    /// The folder the hierarchy is mounted on.
    point: std::path::PathBuf,
}

#[cfg(any(test, target_os = "linux", target_os = "android"))]
impl Mount {
    /// The folder that holds the group `path` names: under the mount point,
    /// past the mount's own top; the mount point itself where the group is
    /// outside that top, as it is to a container that sees its own group as
    /// the top.
    fn folder_of(&self, path: &str) -> std::path::PathBuf {
        let path = std::path::Path::new(path);
        if path.starts_with(&self.root) {
            self.point.join(path.strip_prefix(&self.root).expect("a path that starts with the root strips it"))
        } else {
            self.point.clone()
        }
    }
}

/// The limit in a cgroup's limit file: `None` for `max`, which sets none.
///
/// # Errors
///
/// A text that is neither `max` nor a count of bytes.
#[cfg(any(test, target_os = "linux", target_os = "android"))]
fn limit_count(text: &str) -> Result<Option<u64>, String> {
    match text.trim() {
        "max" => Ok(None),
        count => count.parse::<u64>().map(Some).map_err(|e| format!("{count:?} is neither max nor a count of bytes: {e}")),
    }
}

/// A path from `/proc/self/mountinfo` with its octal escapes, `\040` for a
/// space and the like, turned back into the characters they stand for. An
/// escape is read only where it stands for an ASCII character, as every
/// escape the kernel writes there does, so the text stays UTF-8.
#[cfg(any(test, target_os = "linux", target_os = "android"))]
fn unescaped(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escape = bytes.get(i + 1..i + 4).filter(|digits| {
            bytes[i] == b'\\' && (b'0'..=b'1').contains(&digits[0]) && digits[1..].iter().all(|digit| (b'0'..=b'7').contains(digit))
        });
        match escape {
            Some(digits) => {
                out.push(((digits[0] - b'0') << 6) | ((digits[1] - b'0') << 3) | (digits[2] - b'0'));
                i += 4;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).expect("ASCII escapes read inside UTF-8 text leave it UTF-8")
}

/// The integer the sysctl `name` holds, four or eight bytes of it, zero
/// included.
///
/// # Errors
///
/// The host's refusal, naming the sysctl.
#[cfg(any(target_os = "macos", target_os = "freebsd"))]
fn sysctl_number(name: &std::ffi::CStr) -> Result<u64, String> {
    use std::ffi::{c_char, c_int, c_void};
    unsafe extern "C" {
        fn sysctlbyname(name: *const c_char, value: *mut c_void, length: *mut usize, new: *mut c_void, new_length: usize) -> c_int;
    }
    let mut value: u64 = 0;
    let mut length = size_of::<u64>();
    // SAFETY: `value` is eight writable bytes and `length` says so; the call
    // writes the integer the name holds into them, its low bytes first for a
    // four-byte integer on these little-endian hosts.
    let result = unsafe { sysctlbyname(name.as_ptr(), std::ptr::from_mut(&mut value).cast(), &mut length, std::ptr::null_mut(), 0) };
    if result != 0 {
        return Err(format!("sysctl {}: {}", name.to_string_lossy(), std::io::Error::last_os_error()));
    }
    Ok(value)
}

/// The bytes of one page, as the sysctl `name` gives them.
///
/// # Errors
///
/// The host's refusal, or a page of no bytes.
#[cfg(any(target_os = "macos", target_os = "freebsd"))]
fn page_bytes(name: &std::ffi::CStr) -> Result<u64, String> {
    match sysctl_number(name)? {
        0 => Err(format!("sysctl {} is zero", name.to_string_lossy())),
        page => Ok(page),
    }
}

/// The bytes of memory the process can take now: the physical memory it can
/// take without the host paging, or less where a limit on the process leaves
/// it less. On Windows that is `ullAvailPhys`, or `ullAvailPageFile`, the
/// memory the process may still commit, where that is smaller, as a job
/// object's memory limit makes it; on Linux and Android `MemAvailable`, or
/// the room left under the limits of the cgroups the process is in; on macOS
/// and FreeBSD the free and inactive pages. Read at each call, since other
/// processes move it.
///
/// # Errors
///
/// What the host said where it gave no figure.
#[cfg(target_os = "macos")]
pub fn available_memory() -> Result<u64, String> {
    /// The virtual memory statistics the call fills, 38 words: the free,
    /// active, inactive and wired page counts lead the record.
    #[repr(C)]
    struct Statistics {
        free: u32,
        active: u32,
        inactive: u32,
        wired: u32,
        rest: [u32; 34],
    }
    const HOST_VM_INFO64: i32 = 4;
    unsafe extern "C" {
        fn mach_host_self() -> u32;
        fn host_statistics64(host: u32, flavor: i32, info: *mut i32, count: *mut u32) -> i32;
    }
    let mut stats = Statistics { free: 0, active: 0, inactive: 0, wired: 0, rest: [0; 34] };
    let mut count = u32::try_from(size_of::<Statistics>() / size_of::<i32>()).expect("a record of 38 words");
    // SAFETY: `stats` holds `count` words, and the call fills at most that
    // many with the host's virtual memory statistics.
    let result = unsafe { host_statistics64(mach_host_self(), HOST_VM_INFO64, std::ptr::from_mut(&mut stats).cast(), &mut count) };
    if result != 0 {
        return Err(format!("host_statistics64 returned {result}"));
    }
    let page = page_bytes(c"hw.pagesize")?;
    Ok((u64::from(stats.free) + u64::from(stats.inactive)) * page)
}

/// The bytes of memory the process may use: the host's physical memory, or
/// less where a limit on the process is smaller. On Windows that is
/// `ullTotalPhys`, or `ullTotalPageFile`, the most the process may commit,
/// where that is smaller, as a job object's memory limit makes it; on Linux
/// and Android `MemTotal`, or the smallest limit of the cgroups the process
/// is in; `hw.memsize` on macOS and `hw.physmem` on FreeBSD.
///
/// # Errors
///
/// What the host said where it gave no figure.
#[cfg(target_os = "macos")]
pub fn total_memory() -> Result<u64, String> {
    sysctl_number(c"hw.memsize")
}

/// The bytes of memory the process may use: the host's physical memory, or
/// less where a limit on the process is smaller. On Windows that is
/// `ullTotalPhys`, or `ullTotalPageFile`, the most the process may commit,
/// where that is smaller, as a job object's memory limit makes it; on Linux
/// and Android `MemTotal`, or the smallest limit of the cgroups the process
/// is in; `hw.memsize` on macOS and `hw.physmem` on FreeBSD.
///
/// # Errors
///
/// What the host said where it gave no figure.
#[cfg(target_os = "freebsd")]
pub fn total_memory() -> Result<u64, String> {
    sysctl_number(c"hw.physmem")
}

/// The bytes of memory the process can take now: the physical memory it can
/// take without the host paging, or less where a limit on the process leaves
/// it less. On Windows that is `ullAvailPhys`, or `ullAvailPageFile`, the
/// memory the process may still commit, where that is smaller, as a job
/// object's memory limit makes it; on Linux and Android `MemAvailable`, or
/// the room left under the limits of the cgroups the process is in; on macOS
/// and FreeBSD the free and inactive pages. Read at each call, since other
/// processes move it.
///
/// # Errors
///
/// What the host said where it gave no figure.
#[cfg(target_os = "freebsd")]
pub fn available_memory() -> Result<u64, String> {
    let free = sysctl_number(c"vm.stats.vm.v_free_count")?;
    let inactive = sysctl_number(c"vm.stats.vm.v_inactive_count")?;
    let page = page_bytes(c"vm.stats.vm.v_page_size")?;
    Ok((free + inactive) * page)
}

/// The bytes of memory the process can take now: the physical memory it can
/// take without the host paging, or less where a limit on the process leaves
/// it less. On Windows that is `ullAvailPhys`, or `ullAvailPageFile`, the
/// memory the process may still commit, where that is smaller, as a job
/// object's memory limit makes it; on Linux and Android `MemAvailable`, or
/// the room left under the limits of the cgroups the process is in; on macOS
/// and FreeBSD the free and inactive pages. Read at each call, since other
/// processes move it.
///
/// # Errors
///
/// Always, on a platform with no memory probe, saying so.
#[cfg(not(any(windows, target_os = "linux", target_os = "android", target_os = "macos", target_os = "freebsd")))]
pub fn available_memory() -> Result<u64, String> {
    Err("no memory probe on this platform".to_string())
}

/// Lower the calling thread below the host's usual priority, for work nothing
/// waits on, which then gives way to any thread at the usual priority: on Windows
/// to `THREAD_PRIORITY_LOWEST`, on Linux and Android its nice value to 19, and on
/// macOS its quality of service to background.
///
/// # Errors
///
/// The host's refusal, or a platform with no such priority, saying so.
pub fn this_thread_in_the_background() -> Result<(), String> {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
        }
        const THREAD_PRIORITY_LOWEST: i32 = -2;
        // SAFETY: the pseudo handle GetCurrentThread gives names the calling
        // thread and needs no closing.
        if unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST) } == 0 {
            return Err(format!("SetThreadPriority: {}", std::io::Error::last_os_error()));
        }
        Ok(())
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        unsafe extern "C" {
            fn setpriority(which: i32, who: u32, priority: i32) -> i32;
        }
        const PRIO_PROCESS: i32 = 0;
        // SAFETY: on Linux a nice value belongs to a thread, and `who` 0 names
        // the calling one.
        if unsafe { setpriority(PRIO_PROCESS, 0, 19) } != 0 {
            return Err(format!("setpriority: {}", std::io::Error::last_os_error()));
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(class: u32, relative: i32) -> i32;
        }
        const QOS_CLASS_BACKGROUND: u32 = 0x09;
        // SAFETY: the call changes only the calling thread's quality of service.
        match unsafe { pthread_set_qos_class_self_np(QOS_CLASS_BACKGROUND, 0) } {
            0 => Ok(()),
            error => Err(format!("pthread_set_qos_class_self_np: error {error}")),
        }
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "android", target_os = "macos")))]
    {
        Err("no background priority on this platform".to_string())
    }
}

/// The bytes of a page of the host's virtual memory, as GNU grep takes it:
/// `dwPageSize` from `GetSystemInfo` on Windows and `sysconf(_SC_PAGESIZE)` on
/// Unix.
///
/// # Errors
///
/// The host's refusal, or a platform with no such call, saying so.
pub fn page_size() -> Result<usize, String> {
    #[cfg(windows)]
    {
        /// The system information `GetSystemInfo` fills: the processor
        /// architecture, the page size, the lowest and highest addresses an
        /// application can take, the processors active, their count and type,
        /// the granularity of an allocation, and the processor's level and
        /// revision.
        #[repr(C)]
        struct SystemInfo {
            architecture: u32,
            page_size: u32,
            lowest_address: *mut std::ffi::c_void,
            highest_address: *mut std::ffi::c_void,
            active_processors: usize,
            processors: u32,
            processor_type: u32,
            allocation_granularity: u32,
            processor_level: u16,
            processor_revision: u16,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetSystemInfo(info: *mut SystemInfo);
        }
        let mut info = SystemInfo {
            architecture: 0,
            page_size: 0,
            lowest_address: std::ptr::null_mut(),
            highest_address: std::ptr::null_mut(),
            active_processors: 0,
            processors: 0,
            processor_type: 0,
            allocation_granularity: 0,
            processor_level: 0,
            processor_revision: 0,
        };
        // SAFETY: `info` is a SYSTEM_INFO, which the call fills, and the call
        // cannot fail.
        unsafe { GetSystemInfo(&mut info) };
        usize::try_from(info.page_size).map_err(|e| format!("GetSystemInfo's page size {}: {e}", info.page_size))
    }
    #[cfg(unix)]
    {
        // SAFETY: sysconf reads one of the host's settings and takes nothing of
        // the caller's.
        let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        usize::try_from(size).map_err(|e| format!("sysconf(_SC_PAGESIZE) gave {size} ({e}): {}", std::io::Error::last_os_error()))
    }
    #[cfg(not(any(windows, unix)))]
    {
        Err("no page size probe on this platform".to_string())
    }
}

/// The bytes of memory the process may use: the host's physical memory, or
/// less where a limit on the process is smaller. On Windows that is
/// `ullTotalPhys`, or `ullTotalPageFile`, the most the process may commit,
/// where that is smaller, as a job object's memory limit makes it; on Linux
/// and Android `MemTotal`, or the smallest limit of the cgroups the process
/// is in; `hw.memsize` on macOS and `hw.physmem` on FreeBSD.
///
/// # Errors
///
/// Always, on a platform with no memory probe, saying so.
#[cfg(not(any(windows, target_os = "linux", target_os = "android", target_os = "macos", target_os = "freebsd")))]
pub fn total_memory() -> Result<u64, String> {
    Err("no memory probe on this platform".to_string())
}

/// The bytes a limit on the process holds it to, where that limit is below
/// the memory it could use with none: on Windows the smaller of the limits of
/// the job object the process is in, for one process and for the whole job,
/// where it is below `ullTotalPhys` and `ullTotalPageFile`; on Linux and
/// Android the smallest limit of the cgroups the process is in, where it is
/// below `MemTotal`. `None` where no limit holds the process below that, and
/// on every other platform, as here. A limit it gives is what
/// [`total_memory`] gives.
///
/// # Errors
///
/// None on this platform, which reads no limit on a process.
#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
pub(crate) fn memory_cap() -> Result<Option<u64>, String> {
    Ok(None)
}

/// The bytes the disk holding `folder` has free for this process to write:
/// `GetDiskFreeSpaceExW`'s free bytes available to the caller on Windows.
///
/// # Errors
///
/// The host's refusal.
#[cfg(windows)]
pub fn free_disk(folder: &std::path::Path) -> Result<u64, String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(directory: *const u16, available: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    }
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut available = 0u64;
    // SAFETY: `wide` is a NUL-terminated path, `available` a u64 the call
    // writes, and the two totals it may skip are null.
    if unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, std::ptr::null_mut(), std::ptr::null_mut()) } == 0 {
        return Err(format!("GetDiskFreeSpaceExW on {}: {}", folder.display(), std::io::Error::last_os_error()));
    }
    Ok(available)
}

/// The bytes the file system holding `folder` has free for an unprivileged
/// writer: `statvfs`'s available blocks times its fragment size.
///
/// # Errors
///
/// The host's refusal, or a path holding a NUL byte.
#[cfg(unix)]
pub fn free_disk(folder: &std::path::Path) -> Result<u64, String> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(folder.as_os_str().as_bytes()).map_err(|e| format!("{}: {e}", folder.display()))?;
    // SAFETY: a statvfs is plain integers, so all zeros is one.
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `path` is a NUL-terminated path and `stats` a statvfs the call
    // fills.
    if unsafe { libc::statvfs(path.as_ptr(), &mut stats) } != 0 {
        return Err(format!("statvfs on {}: {}", folder.display(), std::io::Error::last_os_error()));
    }
    #[allow(clippy::useless_conversion, reason = "the field widths differ between Unixes")]
    let free = u64::from(stats.f_bavail).saturating_mul(u64::from(stats.f_frsize));
    Ok(free)
}

/// The bytes free on the disk holding `folder`: no probe on a platform with
/// neither Windows's call nor `statvfs`.
///
/// # Errors
///
/// Always, saying so.
#[cfg(not(any(windows, unix)))]
pub fn free_disk(_folder: &std::path::Path) -> Result<u64, String> {
    Err("no disk probe on this platform".to_string())
}

/// Reserves the disk for `file`, open for writing, to be `bytes` long, so a
/// later write to any byte of it finds its block allocated: `posix_fallocate`
/// on Linux, Android and FreeBSD, `F_PREALLOCATE` on macOS. Where the file
/// system takes no reservation, the free space it reports must hold `bytes`.
/// Windows allocates a file's clusters when its length is set, so nothing is
/// done there.
///
/// # Errors
///
/// The disk has no room for `bytes`, or the host refused to say how much
/// room it has.
#[cfg(windows)]
pub fn reserve(_file: &std::fs::File, _bytes: u64) -> Result<(), String> {
    Ok(())
}

/// Reserves the disk for `file`, open for writing, to be `bytes` long, so a
/// later write to any byte of it finds its block allocated: `posix_fallocate`
/// on Linux, Android and FreeBSD, `F_PREALLOCATE` on macOS. Where the file
/// system takes no reservation, the free space it reports must hold `bytes`.
/// Windows allocates a file's clusters when its length is set, so nothing is
/// done there.
///
/// # Errors
///
/// The disk has no room for `bytes`, or the host refused to say how much
/// room it has.
#[cfg(unix)]
pub fn reserve(file: &std::fs::File, bytes: u64) -> Result<(), String> {
    use std::os::fd::AsRawFd;
    let fd = file.as_raw_fd();
    let len = libc::off_t::try_from(bytes).map_err(|e| format!("{bytes} bytes is past the largest file offset: {e}"))?;
    match allocate(fd, len) {
        Allocated::Yes => Ok(()),
        Allocated::Full(why) => Err(format!("no room for {bytes} bytes: {why}")),
        Allocated::Unsupported => {
            let free = free_space(fd)?;
            if free < bytes { Err(format!("{free} bytes free where {bytes} are needed")) } else { Ok(()) }
        }
    }
}

/// What a reservation came to.
#[cfg(unix)]
enum Allocated {
    /// The blocks are reserved.
    Yes,
    /// The disk has no room, or the host refused for this reason.
    Full(std::io::Error),
    /// The file system takes no reservation.
    Unsupported,
}

#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd"))]
fn allocate(fd: libc::c_int, len: libc::off_t) -> Allocated {
    // SAFETY: `fd` is the open file's descriptor, and the call takes no
    // pointer.
    match unsafe { libc::posix_fallocate(fd, 0, len) } {
        0 => Allocated::Yes,
        libc::EINVAL | libc::EOPNOTSUPP => Allocated::Unsupported,
        error => Allocated::Full(std::io::Error::from_raw_os_error(error)),
    }
}

#[cfg(target_os = "macos")]
fn allocate(fd: libc::c_int, len: libc::off_t) -> Allocated {
    // Contiguous blocks first, then any blocks, as the call allows.
    for flags in [libc::F_ALLOCATECONTIG | libc::F_ALLOCATEALL, libc::F_ALLOCATEALL] {
        let mut store = libc::fstore_t { fst_flags: flags, fst_posmode: libc::F_PEOFPOSMODE, fst_offset: 0, fst_length: len, fst_bytesalloc: 0 };
        // SAFETY: `fd` is the open file's descriptor and `store` a filled
        // fstore_t the call reads and writes.
        if unsafe { libc::fcntl(fd, libc::F_PREALLOCATE, std::ptr::from_mut(&mut store)) } != -1 {
            return Allocated::Yes;
        }
    }
    let error = std::io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ENOTSUP | libc::EINVAL) => Allocated::Unsupported,
        _ => Allocated::Full(error),
    }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_os = "macos"))))]
fn allocate(_fd: libc::c_int, _len: libc::off_t) -> Allocated {
    Allocated::Unsupported
}

/// The bytes the file system holding `fd` has free for an unprivileged
/// writer.
///
/// # Errors
///
/// The host's refusal.
#[cfg(unix)]
fn free_space(fd: libc::c_int) -> Result<u64, String> {
    // SAFETY: a statvfs is plain integers, so all zeros is one.
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `fd` is an open descriptor and `stats` a statvfs the call fills.
    if unsafe { libc::fstatvfs(fd, &mut stats) } != 0 {
        return Err(format!("fstatvfs: {}", std::io::Error::last_os_error()));
    }
    #[allow(clippy::useless_conversion, reason = "the field widths differ between Unixes")]
    let free = u64::from(stats.f_bavail).saturating_mul(u64::from(stats.f_frsize));
    Ok(free)
}

/// Reserves the disk for a file: nothing to do on a platform with no files to
/// reserve.
///
/// # Errors
///
/// None.
#[cfg(not(any(windows, unix)))]
pub fn reserve(_file: &std::fs::File, _bytes: u64) -> Result<(), String> {
    Ok(())
}

/// Address space reserved ahead of the memory that backs it: a stretch of
/// addresses no other allocation takes, backed by memory a part at a time
/// and given back whole.
///
/// On Windows a stretch is `VirtualAlloc` with `MEM_RESERVE`, backed with
/// `MEM_COMMIT`, unbacked with `VirtualFree` and `MEM_DECOMMIT` and given
/// back with `MEM_RELEASE`. On Unix it is an anonymous private `mmap` with no
/// access, backed with `mprotect` to read and write, unbacked by a new
/// mapping with no access over the part, and given back with `munmap`. A
/// stretch that is reserved and not backed counts against no memory on
/// either. Under Miri, which runs none of those calls, the allocator takes
/// their place: the stretch is one allocation, never initialized, so Miri
/// catches a read of any byte nothing wrote, backed or not. A platform with
/// neither call reserves nothing.
pub(crate) mod addresses {
    use std::ptr::NonNull;

    /// A stretch of `bytes` addresses, none backed by memory, or `None`
    /// where `bytes` is 0 or the system has no such stretch to give.
    pub(crate) fn reserve(bytes: usize) -> Option<NonNull<u8>> {
        if bytes == 0 {
            return None;
        }
        system::reserve(bytes)
    }

    /// Backs the addresses from `from` to `to` bytes past `start` with
    /// memory that can be read and written; whether the system did.
    ///
    /// # Safety
    ///
    /// `start` is a stretch [`reserve`] gave and that is not yet given back,
    /// `from` and `to` are whole pages, in order and inside it.
    pub(crate) unsafe fn back(start: NonNull<u8>, from: usize, to: usize) -> bool {
        // SAFETY: the caller's contract is this function's.
        from == to || unsafe { system::back(start, from, to) }
    }

    /// Takes the memory back from the addresses from `from` to `to` bytes
    /// past `start`, which stay reserved; whether the system did.
    ///
    /// # Safety
    ///
    /// As [`back`], and nothing reads or writes those addresses until they
    /// are backed again.
    pub(crate) unsafe fn unback(start: NonNull<u8>, from: usize, to: usize) -> bool {
        // SAFETY: the caller's contract is this function's.
        from == to || unsafe { system::unback(start, from, to) }
    }

    /// Gives back the stretch of `bytes` addresses at `start`, backed or
    /// not; whether the system took it.
    ///
    /// # Safety
    ///
    /// `start` is a stretch [`reserve`] gave for `bytes` and that is not yet
    /// given back, and nothing reads or writes it after this.
    pub(crate) unsafe fn release(start: NonNull<u8>, bytes: usize) -> bool {
        // SAFETY: the caller's contract is this function's.
        unsafe { system::release(start, bytes) }
    }

    #[cfg(all(windows, not(miri)))]
    mod system {
        use std::ffi::c_void;
        use std::ptr::NonNull;

        const MEM_COMMIT: u32 = 0x1000;
        const MEM_RESERVE: u32 = 0x2000;
        const MEM_DECOMMIT: u32 = 0x4000;
        const MEM_RELEASE: u32 = 0x8000;
        const PAGE_NOACCESS: u32 = 0x01;
        const PAGE_READWRITE: u32 = 0x04;

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn VirtualAlloc(address: *mut c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
            fn VirtualFree(address: *mut c_void, size: usize, kind: u32) -> i32;
        }

        pub(super) fn reserve(bytes: usize) -> Option<NonNull<u8>> {
            // SAFETY: a reservation of addresses the system chooses touches
            // no memory in use.
            NonNull::new(unsafe { VirtualAlloc(std::ptr::null_mut(), bytes, MEM_RESERVE, PAGE_NOACCESS) }.cast())
        }

        pub(super) unsafe fn back(start: NonNull<u8>, from: usize, to: usize) -> bool {
            // SAFETY: the range is whole pages inside a stretch this module
            // reserved, by the caller's contract.
            !unsafe { VirtualAlloc(start.as_ptr().add(from).cast(), to - from, MEM_COMMIT, PAGE_READWRITE) }.is_null()
        }

        pub(super) unsafe fn unback(start: NonNull<u8>, from: usize, to: usize) -> bool {
            // SAFETY: as in `back`, and nothing uses the range, by the
            // caller's contract.
            unsafe { VirtualFree(start.as_ptr().add(from).cast(), to - from, MEM_DECOMMIT) != 0 }
        }

        pub(super) unsafe fn release(start: NonNull<u8>, _bytes: usize) -> bool {
            // SAFETY: `start` is a reservation's first address and nothing
            // uses it after this, by the caller's contract. A release takes
            // the whole reservation and is given no size.
            unsafe { VirtualFree(start.as_ptr().cast(), 0, MEM_RELEASE) != 0 }
        }
    }

    #[cfg(all(unix, not(miri)))]
    mod system {
        use std::ptr::NonNull;

        pub(super) fn reserve(bytes: usize) -> Option<NonNull<u8>> {
            // SAFETY: an anonymous mapping at an address the system chooses
            // touches no memory in use.
            let start = unsafe { libc::mmap(std::ptr::null_mut(), bytes, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANON, -1, 0) };
            if start == libc::MAP_FAILED { None } else { NonNull::new(start.cast()) }
        }

        pub(super) unsafe fn back(start: NonNull<u8>, from: usize, to: usize) -> bool {
            // SAFETY: the range is whole pages inside a mapping this module
            // made, by the caller's contract.
            unsafe { libc::mprotect(start.as_ptr().add(from).cast(), to - from, libc::PROT_READ | libc::PROT_WRITE) == 0 }
        }

        pub(super) unsafe fn unback(start: NonNull<u8>, from: usize, to: usize) -> bool {
            // SAFETY: as in `back`, and nothing uses the range, by the
            // caller's contract: a new mapping with no access placed over
            // it drops its pages and keeps its addresses.
            let over = unsafe {
                libc::mmap(start.as_ptr().add(from).cast(), to - from, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_FIXED, -1, 0)
            };
            over != libc::MAP_FAILED
        }

        pub(super) unsafe fn release(start: NonNull<u8>, bytes: usize) -> bool {
            // SAFETY: the mapping is this module's, of `bytes`, and nothing
            // uses it after this, by the caller's contract.
            unsafe { libc::munmap(start.as_ptr().cast(), bytes) == 0 }
        }
    }

    #[cfg(miri)]
    mod system {
        use std::alloc::Layout;
        use std::ptr::NonNull;

        /// A page, the alignment the system's stretches have.
        const PAGE: usize = 4096;

        /// The layout of a stretch of `bytes`, or `None` for one longer
        /// than an allocation may be.
        fn layout(bytes: usize) -> Option<Layout> {
            if bytes > isize::MAX as usize - (PAGE - 1) {
                return None;
            }
            Some(Layout::from_size_align(bytes, PAGE).expect("a size that rounds up to no more than an allocation may be"))
        }

        pub(super) fn reserve(bytes: usize) -> Option<NonNull<u8>> {
            // SAFETY: the layout has a size above 0, which `reserve` in the
            // module above sees to.
            NonNull::new(unsafe { std::alloc::alloc(layout(bytes)?) })
        }

        pub(super) unsafe fn back(_start: NonNull<u8>, _from: usize, _to: usize) -> bool {
            true
        }

        pub(super) unsafe fn unback(_start: NonNull<u8>, _from: usize, _to: usize) -> bool {
            true
        }

        pub(super) unsafe fn release(start: NonNull<u8>, bytes: usize) -> bool {
            let layout = layout(bytes).expect("the layout the stretch was allocated with");
            // SAFETY: `start` came from `reserve` with this layout and
            // nothing uses it after this, by the caller's contract.
            unsafe { std::alloc::dealloc(start.as_ptr(), layout) };
            true
        }
    }

    #[cfg(not(any(windows, unix, miri)))]
    mod system {
        use std::ptr::NonNull;

        pub(super) fn reserve(_bytes: usize) -> Option<NonNull<u8>> {
            None
        }

        pub(super) unsafe fn back(_start: NonNull<u8>, _from: usize, _to: usize) -> bool {
            false
        }

        pub(super) unsafe fn unback(_start: NonNull<u8>, _from: usize, _to: usize) -> bool {
            false
        }

        pub(super) unsafe fn release(_start: NonNull<u8>, _bytes: usize) -> bool {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(any(windows, target_os = "linux"))]
    fn the_host_reports_an_l2_and_a_last_level_no_smaller_than_it() {
        let found = caches();
        let l2 = found.l2_bytes.expect("an L2 size");
        let last = found.last_level_bytes.expect("a last-level size");
        assert!(l2 >= 64 * 1024 && last >= l2, "{found:?}");
        assert!(std::ptr::eq(caches(), found), "the probe is kept for the process");
    }

    #[test]
    #[cfg(any(windows, target_os = "linux", target_os = "macos", target_os = "freebsd"))]
    fn the_host_reports_the_memory_the_process_may_use_and_can_take_now() {
        let bytes = available_memory().expect("the host reports the memory the process can take now");
        assert!(bytes > 0, "{bytes}");
        let total = total_memory().expect("the host reports the memory the process may use");
        assert!(total >= bytes, "{total} against {bytes} available");
    }

    /// The memory limits a job is given are the limits read back from it, for
    /// one process and for the whole job, and a new job reads none.
    #[test]
    #[cfg(windows)]
    fn a_job_s_memory_limits_read_as_they_were_set() {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreateJobObjectW(attributes: *mut std::ffi::c_void, name: *const u16) -> *mut std::ffi::c_void;
            fn SetInformationJobObject(job: *mut std::ffi::c_void, class: i32, info: *mut std::ffi::c_void, length: u32) -> i32;
            fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
        }
        // SAFETY: no attributes and no name make an unnamed job of the default
        // security, whose handle this test closes; no process is put in it.
        let job = unsafe { CreateJobObjectW(std::ptr::null_mut(), std::ptr::null()) };
        assert!(!job.is_null(), "{}", std::io::Error::last_os_error());
        let unset = job_limits_of(job);
        let mut given = ExtendedLimits {
            flags: JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_JOB_MEMORY,
            process_memory: 1 << 30,
            job_memory: 3 << 30,
            ..ExtendedLimits::default()
        };
        let length = u32::try_from(size_of::<ExtendedLimits>()).expect("the limits are 144 bytes");
        // SAFETY: `given` is a JOBOBJECT_EXTENDED_LIMIT_INFORMATION of `length`
        // bytes, which the call reads.
        let set = unsafe { SetInformationJobObject(job, 9, (&raw mut given).cast(), length) };
        let set_error = std::io::Error::last_os_error();
        let read = job_limits_of(job);
        // SAFETY: `job` is the handle CreateJobObjectW gave, closed once.
        let closed = unsafe { CloseHandle(job) };
        assert_eq!(unset, Ok(JobLimits::default()), "a new job sets no memory limit");
        assert_ne!(set, 0, "{set_error}");
        assert_eq!(read, Ok(JobLimits { process: Some(1 << 30), whole: Some(3 << 30) }));
        assert_ne!(closed, 0, "the job's handle closes");
    }

    /// Inside a job that limits what one process or the whole job may commit,
    /// the memory the process may use and what it can take now are no more
    /// than that limit; the lane checks and gates run the suite in such a job.
    #[test]
    #[cfg(windows)]
    fn the_memory_the_process_may_use_is_held_under_its_job_s_limits() {
        let limits = job_limits().expect("the job's limits read");
        let total = total_memory().expect("the host reports the memory the process may use");
        let available = available_memory().expect("the host reports the memory the process can take now");
        for limit in [limits.process, limits.whole].into_iter().flatten() {
            assert!(total <= limit && available <= limit, "{total} and {available} under a limit of {limit}");
        }
    }

    /// A limit that holds the process below the host's memory is the memory
    /// the process may use, which the lattice's default share is a part of.
    #[test]
    #[cfg(any(windows, target_os = "linux", target_os = "android"))]
    fn a_limit_below_the_host_s_memory_is_the_memory_the_process_may_use() {
        let total = total_memory().expect("the host reports the memory the process may use");
        let cap = memory_cap().expect("the host says whether a limit holds the process below its memory");
        assert!(cap.is_none_or(|cap| cap == total), "a limit of {cap:?} where the process may use {total}");
    }

    #[test]
    #[cfg(any(windows, unix))]
    fn the_host_reports_a_page_of_a_power_of_two_bytes() {
        let page = page_size().expect("the host reports its page size");
        assert!(page.is_power_of_two() && page >= 4096, "{page}");
    }

    /// A stretch of addresses is reserved with no memory behind it and
    /// backed a part at a time: fresh memory reads as zeros and holds what
    /// is written, a part taken back and backed again reads as zeros while
    /// the part beside it keeps its bytes, and the stretch is given back
    /// whole. No stretch is reserved for no bytes.
    #[test]
    #[cfg(all(any(windows, unix), not(miri)))]
    fn a_stretch_of_addresses_is_backed_a_part_at_a_time() {
        let page = page_size().expect("the host reports its page size");
        let start = addresses::reserve(64 * page).expect("a stretch of 64 pages");
        // SAFETY: every range backed, unbacked and read is whole pages
        // inside the 64 reserved, a byte is read or written only while its
        // page is backed, and nothing uses the stretch after its release.
        unsafe {
            assert!(addresses::back(start, 0, 2 * page));
            let first = std::slice::from_raw_parts_mut(start.as_ptr(), 2 * page);
            assert!(first.iter().all(|&b| b == 0), "fresh memory reads as zeros");
            first.fill(7);
            assert!(addresses::back(start, 2 * page, 5 * page));
            let more = std::slice::from_raw_parts(start.as_ptr(), 5 * page);
            assert!(more[..2 * page].iter().all(|&b| b == 7) && more[2 * page..].iter().all(|&b| b == 0), "more memory leaves what was written");
            assert!(addresses::unback(start, page, 5 * page));
            assert!(addresses::back(start, page, 2 * page));
            let again = std::slice::from_raw_parts(start.as_ptr(), 2 * page);
            assert!(again[..page].iter().all(|&b| b == 7) && again[page..].iter().all(|&b| b == 0), "memory taken back and backed again reads as zeros");
            assert!(addresses::release(start, 64 * page));
        }
        assert!(addresses::reserve(0).is_none(), "no bytes reserve nothing");
    }

    #[test]
    fn mem_available_is_read_from_meminfo_in_bytes() {
        let text = "MemTotal:       16314356 kB\nMemFree:          912345 kB\nMemAvailable:    8123456 kB\nBuffers:            1234 kB\n";
        assert_eq!(meminfo_available(text).expect("a MemAvailable line"), 8_123_456 * 1024);
        assert!(meminfo_available("MemTotal: 1 kB\n").expect_err("no MemAvailable line").contains("no MemAvailable"));
        assert!(meminfo_available("MemAvailable: 12 MB\n").expect_err("not in kB").contains("kB"));
        assert!(meminfo_available("MemAvailable: lots kB\n").expect_err("not a count").contains("lots"));
        assert_eq!(meminfo_bytes(text, "MemTotal").expect("a MemTotal line"), 16_314_356 * 1024);
        assert!(meminfo_bytes("MemTotalish: 1 kB\n", "MemTotal").expect_err("no MemTotal line").contains("no MemTotal"));
    }

    #[test]
    fn a_cgroup_limit_reads_max_as_none_and_a_count_as_its_bytes() {
        assert_eq!(limit_count("max\n").expect("max"), None);
        assert_eq!(limit_count("4294967296\n").expect("a count"), Some(4 << 30));
        assert!(limit_count("lots").expect_err("neither max nor a count").contains("lots"));
        assert_eq!(room_left(4 << 30, "1073741824\n").expect("a count"), 3 << 30);
        assert_eq!(room_left(1 << 30, "2147483648\n").expect("a count"), 0, "a group past its limit has no room");
        assert!(room_left(1 << 30, "many").expect_err("not a count").contains("many"));
    }

    #[test]
    fn the_process_groups_are_read_from_its_cgroup_lines() {
        let text = "12:memory:/user.slice/app\n11:cpu,cpuacct:/user.slice\n0::/user.slice/user-1000.slice/session-2.scope\n";
        assert_eq!(Hierarchy::V2.own_path(text), Some("/user.slice/user-1000.slice/session-2.scope"));
        assert_eq!(Hierarchy::V1.own_path(text), Some("/user.slice/app"));
        assert_eq!(Hierarchy::V1.own_path("0::/\n"), None, "a host with only v2 has no v1 memory group");
        assert_eq!(Hierarchy::V2.own_path("4:memory:/a\n"), None, "a host with only v1 has no v2 group");
    }

    #[test]
    fn the_cgroup_mounts_are_read_from_mountinfo_with_their_escapes() {
        let text = "24 31 0:22 / /sys/fs/cgroup rw,nosuid shared:9 - cgroup2 cgroup2 rw,nsdelegate\n\
                    35 24 0:30 /docker/abc /sys/fs/cgroup/memory rw,nosuid - cgroup cgroup rw,memory\n\
                    36 24 0:31 / /sys/fs/cgroup/cpu rw - cgroup cgroup rw,cpu,cpuacct\n";
        assert_eq!(Hierarchy::V2.mount(text), Some(Mount { root: "/".into(), point: "/sys/fs/cgroup".into() }));
        assert_eq!(Hierarchy::V1.mount(text), Some(Mount { root: "/docker/abc".into(), point: "/sys/fs/cgroup/memory".into() }));
        assert_eq!(Hierarchy::V1.mount("36 24 0:31 / /sys/fs/cgroup/cpu rw - cgroup cgroup rw,cpu\n"), None, "a v1 mount without the memory controller limits no memory");
        assert_eq!(unescaped("/mnt/a\\040b"), "/mnt/a b");
        assert_eq!(unescaped("/a\\134b\\0"), "/a\\b\\0", "a backslash escape is read, and one cut short is kept as written");
        assert_eq!(unescaped("/a\\400"), "/a\\400", "an escape past ASCII is kept as written");
    }

    #[test]
    fn a_group_folder_is_its_path_under_the_mount_past_the_mount_root() {
        let whole = Mount { root: "/".into(), point: "/sys/fs/cgroup".into() };
        assert_eq!(whole.folder_of("/user.slice/app.scope"), std::path::PathBuf::from("/sys/fs/cgroup/user.slice/app.scope"));
        assert_eq!(whole.folder_of("/"), std::path::PathBuf::from("/sys/fs/cgroup"));
        let docker = Mount { root: "/docker/abc".into(), point: "/sys/fs/cgroup/memory".into() };
        assert_eq!(docker.folder_of("/docker/abc/inner"), std::path::PathBuf::from("/sys/fs/cgroup/memory/inner"));
        assert_eq!(docker.folder_of("/docker/abcdef"), std::path::PathBuf::from("/sys/fs/cgroup/memory"), "a group whose name only begins with the root's is outside it");
        assert_eq!(docker.folder_of("/elsewhere"), std::path::PathBuf::from("/sys/fs/cgroup/memory"));
    }

    #[test]
    fn the_limiting_groups_are_found_walking_up_from_the_process_group() {
        let files: Vec<(std::path::PathBuf, &str)> = [
            ("/proc/self/cgroup", "0::/user.slice/app.scope\n"),
            ("/proc/self/mountinfo", "24 31 0:22 / /sys/fs/cgroup rw - cgroup2 cgroup2 rw\n"),
            ("/sys/fs/cgroup/user.slice/app.scope/memory.max", "4294967296\n"),
            ("/sys/fs/cgroup/user.slice/memory.max", "max\n"),
            ("/sys/fs/cgroup/memory.max", "8589934592\n"),
            ("/sys/fs/memory.max", "1\n"),
        ]
        .into_iter()
        .map(|(path, text)| (std::path::PathBuf::from(path), text))
        .collect();
        let read = |path: &std::path::Path| -> std::io::Result<String> {
            match files.iter().find(|(name, _)| name.as_path() == path) {
                Some((_, text)) => Ok((*text).to_string()),
                None => Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
            }
        };
        let found = groups(&read);
        assert_eq!(
            found,
            vec![
                Group { limit: 4 << 30, usage: std::path::PathBuf::from("/sys/fs/cgroup/user.slice/app.scope/memory.current") },
                Group { limit: 8 << 30, usage: std::path::PathBuf::from("/sys/fs/cgroup/memory.current") },
            ],
            "the nearest group first, a group of max passed over, nothing read above the mount"
        );
        let none = |_: &std::path::Path| -> std::io::Result<String> { Err(std::io::Error::from(std::io::ErrorKind::NotFound)) };
        assert_eq!(groups(&none), Vec::new(), "a host with no cgroups has no limiting group");
    }
}

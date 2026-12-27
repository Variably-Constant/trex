//! Which instruction-set rung this CPU can run, and which extensions beside
//! it, resolved once.
//!
//! TREX ships every rung of its SIMD ladders in one binary and lets the
//! running CPU choose, so the build stays portable and a machine with
//! AVX-512 uses it without a separate artifact. That choice has to be made
//! somewhere, and making it at each call site costs a load and a bit test
//! per call - the entropy pass would run it once per chunk, the literal
//! search once per search.
//!
//! [`tier`] and [`extras`] resolve the whole question once per process, each
//! held in an atomic that its first calls set to the same value without
//! waiting on one another, and hand back values every ladder can match on.
//! `std::is_x86_feature_detected!` already avoids re-issuing CPUID after its
//! first use, so what this removes is the repeated probe and the scattering
//! of the policy, not the instruction.
//!
//! # The rungs
//!
//! On x86-64 the rungs are the psABI microarchitecture levels, the sets
//! rustc's `target-cpu=x86-64-v2` and its siblings name. Each names the exact
//! features its bodies may use, because `#[target_feature]` on a body the CPU
//! cannot run is undefined behavior and the promise here is what discharges
//! it:
//!
//! - [`Tier::V4`] - `avx512f`, `avx512bw`, `avx512cd`, `avx512dq` and
//!   `avx512vl`, and everything below.
//! - [`Tier::V3`] - `avx`, `avx2`, `bmi1`, `bmi2`, `f16c`, `fma`, `lzcnt` and
//!   `movbe`, and everything below.
//! - [`Tier::V2`] - `sse3`, `ssse3`, `sse4.1`, `sse4.2`, `popcnt`,
//!   `cmpxchg16b` and LAHF and SAHF in 64-bit mode, and everything below.
//! - [`Tier::V1`] - `sse2`, which is architectural on x86-64.
//!
//! On arm64 the rung above scalar is [`Tier::Neon`], Advanced SIMD, which is
//! architectural there. Every other architecture reports [`Tier::Scalar`], so
//! the scalar body is the portable floor rather than a fallback that never
//! runs.
//!
//! # The rung is a floor, not a menu
//!
//! [`Tier`] is ordered, and a rung implies every rung below it on its own
//! architecture: a host that reports [`Tier::V4`] can also run the v3 and v1
//! bodies. A ladder matches from the top and falls through, so adding a rung
//! above does not disturb the ones under it. The order between the two
//! architectures' rungs means nothing; [`Tier::Neon`] comes before
//! [`Tier::V1`] so that a comparison against any x86-64 rung is false on
//! arm64.
//!
//! # Extras
//!
//! An extension no rung includes is an extra, and [`Extras`] says which ones
//! a body may use. A body that uses one names both the extra and the rung it
//! builds on, and its ladder checks both, so the extra runs only where the
//! rung under it is allowed.
//!
//! # Capping
//!
//! `TREX_CPU_MAX` caps the rung, so one machine can run every rung's bodies.
//! It takes `scalar`, `x86-64`, `x86-64-v2`, `x86-64-v3` or `x86-64-v4` on
//! x86-64 and `scalar` or `neon` on arm64, and `native` or an empty value for
//! no cap; a cap above the host gives the host's rung. Any other value panics
//! at the first [`tier`] call and names the values it takes, so a sweep with
//! a mistyped cap cannot run at the top rung and read as capped.
//!
//! `TREX_CPU_EXTRAS=none` turns every extra off, so a sweep can run each
//! rung's bodies without them; `native` or an empty value keeps the host's.
//! Any other value panics at the first [`extras`] call.

use std::sync::atomic::{AtomicU8, AtomicU16, Ordering};

/// The highest ladder rung this CPU can run, under any `TREX_CPU_MAX` cap.
///
/// Ordered from least to most capable within an architecture, so a ladder
/// can compare rather than enumerate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tier {
    /// The target's baseline instructions and nothing more.
    #[default]
    Scalar,
    /// arm64's Advanced SIMD. Architectural on arm64, so every arm64 host
    /// reaches at least this.
    Neon,
    /// x86-64's baseline, `sse2` included. Every x86-64 host reaches at least
    /// this.
    V1,
    /// The x86-64-v2 level: `sse3`, `ssse3`, `sse4.1`, `sse4.2`, `popcnt`,
    /// `cmpxchg16b`, and LAHF and SAHF in 64-bit mode.
    V2,
    /// The x86-64-v3 level: `avx`, `avx2`, `bmi1`, `bmi2`, `f16c`, `fma`,
    /// `lzcnt` and `movbe`.
    V3,
    /// The x86-64-v4 level: `avx512f`, `avx512bw`, `avx512cd`, `avx512dq`
    /// and `avx512vl`.
    V4,
}

impl Tier {
    /// The rung's name, the value `TREX_CPU_MAX` takes for it, for a bench or
    /// a diagnostic that reports which body actually ran.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Tier::Scalar => "scalar",
            Tier::Neon => "neon",
            Tier::V1 => "x86-64",
            Tier::V2 => "x86-64-v2",
            Tier::V3 => "x86-64-v3",
            Tier::V4 => "x86-64-v4",
        }
    }

    /// The rung a name gives, the inverse of [`Tier::name`], on any
    /// architecture.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Tier> {
        RUNGS.into_iter().find(|t| t.name() == name)
    }

    /// The rungs this build's architecture has, lowest first: the values
    /// `TREX_CPU_MAX` takes here besides `native`.
    #[must_use]
    pub fn of_this_arch() -> &'static [Tier] {
        #[cfg(target_arch = "x86_64")]
        {
            &[Tier::Scalar, Tier::V1, Tier::V2, Tier::V3, Tier::V4]
        }
        #[cfg(target_arch = "aarch64")]
        {
            &[Tier::Scalar, Tier::Neon]
        }
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        {
            &[Tier::Scalar]
        }
    }
}

/// The extensions beyond the rung that a body may use, each as the host
/// reports it, within the cap, and under `TREX_CPU_EXTRAS`.
///
/// An extra is set only where the cap allows the lowest rung it can run on,
/// so `TREX_CPU_MAX=scalar` leaves none; a body that needs a higher rung
/// than that checks the rung as well.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Extras {
    /// x86-64 `pclmulqdq`: carry-less multiply on 128-bit lanes. Its CRC
    /// folding body builds on [`Tier::V2`].
    pub pclmulqdq: bool,
    /// x86-64 `vpclmulqdq`: carry-less multiply on 256-bit lanes at
    /// [`Tier::V3`] and 512-bit lanes at [`Tier::V4`].
    pub vpclmulqdq: bool,
    /// x86-64 `avx512vnni`: byte and word dot products that accumulate into
    /// 32-bit lanes, at [`Tier::V4`].
    pub avx512vnni: bool,
    /// x86-64 `gfni`: affine transforms and multiplies over the bytes'
    /// Galois field, at the rung of the lane width a body uses.
    pub gfni: bool,
    /// x86-64 `avx512vbmi2`: byte and word compress and expand, and shifts
    /// across two concatenated lanes, at [`Tier::V4`].
    pub avx512vbmi2: bool,
    /// arm64 `crc`: the CRC-32 and CRC-32C instructions.
    pub crc: bool,
    /// arm64 `pmull`: 64-bit polynomial multiply.
    pub pmull: bool,
    /// arm64 `dotprod`: byte dot products that accumulate into 32-bit lanes.
    pub dotprod: bool,
}

/// Every rung, in [`Tier`]'s order: [`TIER`] holds a rung as one more than
/// its place here.
const RUNGS: [Tier; 6] = [Tier::Scalar, Tier::Neon, Tier::V1, Tier::V2, Tier::V3, Tier::V4];

/// The rung [`tier`] resolved, one more than its place in [`RUNGS`], or zero
/// before any call has resolved it.
static TIER: AtomicU8 = AtomicU8::new(0);

/// The extras [`extras`] resolved, as [`Extras::bits`] with [`RESOLVED`]
/// beside them, or zero before any call has resolved them.
static EXTRAS: AtomicU16 = AtomicU16::new(0);

/// The bit [`EXTRAS`] sets once the extras are resolved, above the eight
/// extras' own.
const RESOLVED: u16 = 1 << 8;

/// The rung this CPU can run under any `TREX_CPU_MAX` cap, probed on first
/// call and reused after. First calls that come together each probe, and
/// each stores the same rung, so no call waits on another.
///
/// A ladder calls this once and matches on the result, rather than probing
/// each feature at each call site.
///
/// # Panics
///
/// On the first call, where `TREX_CPU_MAX` is set to a value that names no
/// rung of this architecture, `native` or empty, or to bytes that are not
/// Unicode.
#[must_use]
#[inline]
pub fn tier() -> Tier {
    match TIER.load(Ordering::Relaxed) {
        0 => resolve_tier(),
        held => RUNGS[usize::from(held - 1)],
    }
}

/// [`tier`] where no call has resolved it yet: the probe under the cap,
/// stored for the calls after.
#[cold]
fn resolve_tier() -> Tier {
    let cap = cap_from_env().unwrap_or_else(|why| panic!("{why}"));
    let resolved = capped(probe(), cap);
    let place = RUNGS.iter().position(|&r| r == resolved).expect("every rung is in RUNGS");
    TIER.store(u8::try_from(place + 1).expect("six rungs"), Ordering::Relaxed);
    resolved
}

/// The extras a body may use, probed on first call and reused after, as
/// [`tier`] is.
///
/// # Panics
///
/// On the first call, where `TREX_CPU_EXTRAS` is set to a value other than
/// `none`, `native` or empty, or to bytes that are not Unicode, or where
/// [`tier`] panics.
#[must_use]
#[inline]
pub fn extras() -> Extras {
    let held = EXTRAS.load(Ordering::Relaxed);
    if held & RESOLVED != 0 { Extras::from_bits(held) } else { resolve_extras() }
}

/// [`extras`] where no call has resolved them yet: the probe within the
/// rung and under `TREX_CPU_EXTRAS`, stored for the calls after.
#[cold]
fn resolve_extras() -> Extras {
    let on = extras_from_env().unwrap_or_else(|why| panic!("{why}"));
    let resolved = if on { within(probe_extras(), tier()) } else { Extras::default() };
    EXTRAS.store(resolved.bits() | RESOLVED, Ordering::Relaxed);
    resolved
}

impl Extras {
    /// The extras as eight bits, `pclmulqdq` lowest, in the fields' order.
    fn bits(self) -> u16 {
        [self.pclmulqdq, self.vpclmulqdq, self.avx512vnni, self.gfni, self.avx512vbmi2, self.crc, self.pmull, self.dotprod]
            .iter()
            .enumerate()
            .fold(0, |bits, (i, &on)| bits | (u16::from(on) << i))
    }

    /// The extras whose [`Extras::bits`] are the low eight bits of `bits`.
    fn from_bits(bits: u16) -> Extras {
        let on = |i: u32| (bits >> i) & 1 == 1;
        Extras {
            pclmulqdq: on(0),
            vpclmulqdq: on(1),
            avx512vnni: on(2),
            gfni: on(3),
            avx512vbmi2: on(4),
            crc: on(5),
            pmull: on(6),
            dotprod: on(7),
        }
    }
}

/// The cap `TREX_CPU_MAX` names, `None` where it is unset.
///
/// # Errors
///
/// A value that names no rung of this architecture.
pub(crate) fn cap_from_env() -> Result<Option<Tier>, String> {
    match crate::environment::text_of("TREX_CPU_MAX")? {
        Some(value) => parse_cap(&value),
        None => Ok(None),
    }
}

/// Whether `TREX_CPU_EXTRAS` keeps the host's extras, as it does where it is
/// unset.
///
/// # Errors
///
/// A value other than `none` and `native`.
pub(crate) fn extras_from_env() -> Result<bool, String> {
    match crate::environment::text_of("TREX_CPU_EXTRAS")? {
        Some(value) => parse_extras(&value),
        None => Ok(true),
    }
}

/// The cap a `TREX_CPU_MAX` value names: `None` for `native` or empty, a rung
/// of this architecture by its name, and an error naming the values taken
/// for anything else.
fn parse_cap(value: &str) -> Result<Option<Tier>, String> {
    let v = value.trim();
    if v.is_empty() || v == "native" {
        return Ok(None);
    }
    match Tier::of_this_arch().iter().find(|t| t.name() == v) {
        Some(t) => Ok(Some(*t)),
        None => {
            let names: Vec<&str> = Tier::of_this_arch().iter().map(|t| t.name()).collect();
            Err(format!("TREX_CPU_MAX is {value:?}; it takes {} or native", names.join(", ")))
        }
    }
}

/// Whether a `TREX_CPU_EXTRAS` value keeps the host's extras: `none` turns
/// them off, `native` or empty keeps them, and anything else is an error.
fn parse_extras(value: &str) -> Result<bool, String> {
    match value.trim() {
        "" | "native" => Ok(true),
        "none" => Ok(false),
        _ => Err(format!("TREX_CPU_EXTRAS is {value:?}; it takes none or native")),
    }
}

/// The host's rung lowered to the cap. A cap never raises the rung, so a
/// body reached under it is one the CPU can run.
fn capped(host: Tier, cap: Option<Tier>) -> Tier {
    match cap {
        Some(c) if c < host => c,
        _ => host,
    }
}

/// The host's extras with each one cleared where the rung is below the
/// lowest rung it can run on: x86-64-v1 for `pclmulqdq` and `gfni`, whose
/// 128-bit forms need only SSE2; x86-64-v3 for `vpclmulqdq`, whose narrowest
/// form is 256 bits; x86-64-v4 for `avx512vnni` and `avx512vbmi2`; and NEON
/// for the arm64 extras.
fn within(host: Extras, rung: Tier) -> Extras {
    let x86 = |floor: Tier| rung >= floor;
    let arm = rung == Tier::Neon;
    Extras {
        pclmulqdq: host.pclmulqdq && x86(Tier::V1),
        vpclmulqdq: host.vpclmulqdq && x86(Tier::V3),
        avx512vnni: host.avx512vnni && x86(Tier::V4),
        gfni: host.gfni && x86(Tier::V1),
        avx512vbmi2: host.avx512vbmi2 && x86(Tier::V4),
        crc: host.crc && arm,
        pmull: host.pmull && arm,
        dotprod: host.dotprod && arm,
    }
}

#[cfg(target_arch = "x86_64")]
fn probe() -> Tier {
    macro_rules! all {
        ($($feature:tt),+) => { true $(&& std::is_x86_feature_detected!($feature))+ };
    }
    // The levels are cumulative, so each is tested only above the one under
    // it, and the first that fails ends the climb.
    if !all!("sse2") {
        // Unreachable on a conforming x86-64, which guarantees sse2; kept
        // because the probe promises a total answer rather than assuming one.
        return Tier::Scalar;
    }
    if !(all!("sse3", "ssse3", "sse4.1", "sse4.2", "popcnt", "cmpxchg16b") && lahf_sahf()) {
        return Tier::V1;
    }
    if !all!("avx", "avx2", "bmi1", "bmi2", "f16c", "fma", "lzcnt", "movbe") {
        return Tier::V2;
    }
    if !all!("avx512f", "avx512bw", "avx512cd", "avx512dq", "avx512vl") {
        return Tier::V3;
    }
    Tier::V4
}

/// LAHF and SAHF in 64-bit mode, which the v2 level includes and the
/// detection macro does not name: CPUID leaf `0x8000_0001`, ECX bit 0, where
/// the extended leaves reach that far.
#[cfg(target_arch = "x86_64")]
fn lahf_sahf() -> bool {
    use std::arch::x86_64::__cpuid;
    __cpuid(0x8000_0000).eax >= 0x8000_0001 && __cpuid(0x8000_0001).ecx & 1 == 1
}

#[cfg(target_arch = "aarch64")]
fn probe() -> Tier {
    if std::arch::is_aarch64_feature_detected!("neon") { Tier::Neon } else { Tier::Scalar }
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
fn probe() -> Tier {
    Tier::Scalar
}

#[cfg(target_arch = "x86_64")]
fn probe_extras() -> Extras {
    Extras {
        pclmulqdq: std::is_x86_feature_detected!("pclmulqdq"),
        vpclmulqdq: std::is_x86_feature_detected!("vpclmulqdq"),
        avx512vnni: std::is_x86_feature_detected!("avx512vnni"),
        gfni: std::is_x86_feature_detected!("gfni"),
        avx512vbmi2: std::is_x86_feature_detected!("avx512vbmi2"),
        ..Extras::default()
    }
}

#[cfg(target_arch = "aarch64")]
fn probe_extras() -> Extras {
    Extras {
        crc: std::arch::is_aarch64_feature_detected!("crc"),
        pmull: std::arch::is_aarch64_feature_detected!("pmull"),
        dotprod: std::arch::is_aarch64_feature_detected!("dotprod"),
        ..Extras::default()
    }
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
fn probe_extras() -> Extras {
    Extras::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tier_is_stable_across_calls() {
        // A ladder reads this on a hot path and must not see it move.
        let first = tier();
        for _ in 0..1000 {
            assert_eq!(tier(), first, "the resolved tier must not change within a process");
        }
    }

    #[test]
    fn the_rungs_are_ordered_by_capability() {
        assert!(Tier::V4 > Tier::V3);
        assert!(Tier::V3 > Tier::V2);
        assert!(Tier::V2 > Tier::V1);
        assert!(Tier::V1 > Tier::Scalar);
        assert!(Tier::Neon > Tier::Scalar);
        // On arm64 a ladder's test against an x86-64 rung must come out false.
        assert!(Tier::Neon < Tier::V1, "neon must order below every x86-64 rung");
        assert!(RUNGS.windows(2).all(|w| w[0] < w[1]), "the rungs the resolved tier is held by, in order: {RUNGS:?}");
    }

    #[test]
    fn the_extras_held_as_bits_read_back_as_the_extras() {
        for bits in 0..=u8::MAX {
            let extras = Extras::from_bits(u16::from(bits));
            assert_eq!(extras.bits(), u16::from(bits), "{extras:?}");
            assert_eq!(Extras::from_bits(extras.bits() | RESOLVED), extras, "the resolved bit is no extra");
        }
        let one = Extras { avx512vnni: true, ..Extras::default() };
        assert_eq!(one.bits(), 1 << 2, "avx512vnni is the third field");
    }

    #[test]
    fn every_name_gives_its_rung_back() {
        for t in [Tier::Scalar, Tier::Neon, Tier::V1, Tier::V2, Tier::V3, Tier::V4] {
            assert_eq!(Tier::from_name(t.name()), Some(t), "{t:?} named {}", t.name());
        }
        assert_eq!(Tier::from_name("avx2"), None);
        assert_eq!(Tier::from_name("x86-64-v5"), None);
    }

    #[test]
    fn this_arch_lists_its_rungs_from_scalar_up() {
        let rungs = Tier::of_this_arch();
        assert_eq!(rungs.first(), Some(&Tier::Scalar));
        assert!(rungs.windows(2).all(|w| w[0] < w[1]), "rungs out of order: {rungs:?}");
        assert!(rungs.contains(&probe()), "the probe answered {:?}, not a rung here", probe());
    }

    #[test]
    fn a_cap_reads_this_archs_names_and_native() {
        assert_eq!(parse_cap(""), Ok(None));
        assert_eq!(parse_cap("native"), Ok(None));
        assert_eq!(parse_cap(" native "), Ok(None));
        for t in Tier::of_this_arch() {
            assert_eq!(parse_cap(t.name()), Ok(Some(*t)));
        }
        for wrong in ["avx2", "v3", "x86-64-v5", "AVX512", "x86_64"] {
            let e = parse_cap(wrong).expect_err(wrong);
            assert!(e.contains("scalar") && e.contains("native"), "{wrong}: {e}");
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn an_arm64_name_is_no_cap_on_x86_64() {
        assert!(parse_cap("neon").is_err(), "neon names no x86-64 rung");
    }

    #[test]
    fn a_cap_lowers_the_rung_and_never_raises_it() {
        assert_eq!(capped(Tier::V4, Some(Tier::V2)), Tier::V2);
        assert_eq!(capped(Tier::V4, Some(Tier::Scalar)), Tier::Scalar);
        assert_eq!(capped(Tier::V2, Some(Tier::V4)), Tier::V2);
        assert_eq!(capped(Tier::V3, None), Tier::V3);
        assert_eq!(capped(Tier::Neon, Some(Tier::Scalar)), Tier::Scalar);
        assert_eq!(capped(Tier::Neon, Some(Tier::Neon)), Tier::Neon);
    }

    #[test]
    fn the_extras_switch_reads_none_and_native() {
        assert_eq!(parse_extras(""), Ok(true));
        assert_eq!(parse_extras("native"), Ok(true));
        assert_eq!(parse_extras("none"), Ok(false));
        assert!(parse_extras("off").is_err());
        assert!(parse_extras("vpclmulqdq").is_err());
    }

    #[test]
    fn an_extra_is_cleared_below_the_lowest_rung_it_runs_on() {
        let all = Extras {
            pclmulqdq: true,
            vpclmulqdq: true,
            avx512vnni: true,
            gfni: true,
            avx512vbmi2: true,
            crc: true,
            pmull: true,
            dotprod: true,
        };
        assert_eq!(within(all, Tier::Scalar), Extras::default());
        let v1 = within(all, Tier::V1);
        assert!(v1.pclmulqdq && v1.gfni);
        assert!(!v1.vpclmulqdq && !v1.avx512vnni && !v1.avx512vbmi2);
        let v3 = within(all, Tier::V3);
        assert!(v3.pclmulqdq && v3.gfni && v3.vpclmulqdq);
        assert!(!v3.avx512vnni && !v3.avx512vbmi2);
        let v4 = within(all, Tier::V4);
        assert!(v4.pclmulqdq && v4.vpclmulqdq && v4.avx512vnni && v4.gfni && v4.avx512vbmi2);
        assert!(!v4.crc && !v4.pmull && !v4.dotprod, "no arm64 extra on an x86-64 rung");
        let neon = within(all, Tier::Neon);
        assert!(neon.crc && neon.pmull && neon.dotprod);
        assert!(!neon.pclmulqdq && !neon.vpclmulqdq && !neon.gfni, "no x86-64 extra on neon");
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn every_x86_64_host_probes_at_least_v1() {
        // sse2 is architectural on x86-64, so a Scalar answer from the probe
        // means the probe failed rather than that the CPU is old.
        assert!(probe() >= Tier::V1, "x86-64 guarantees sse2; probe returned {:?}", probe());
    }

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn every_arm64_host_probes_neon() {
        assert_eq!(probe(), Tier::Neon, "Advanced SIMD is architectural on arm64");
    }

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn the_tier_agrees_with_a_direct_probe_on_arm64() {
        // As on x86-64: the cached rung is the one the feature test gives,
        // lowered to the cap this process runs under.
        let host = if std::arch::is_aarch64_feature_detected!("neon") { Tier::Neon } else { Tier::Scalar };
        let want = match cap_from_env().expect("TREX_CPU_MAX names a rung") {
            Some(c) if c < host => c,
            _ => host,
        };
        assert_eq!(tier(), want, "the cached tier disagrees with a direct probe under the cap");
        eprintln!("this host reaches the {} rung and runs at {}", host.name(), tier().name());
    }

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn the_extras_agree_with_a_direct_probe_on_arm64() {
        let on = extras_from_env().expect("TREX_CPU_EXTRAS is none or native");
        let rung = tier();
        let want = |has: bool| on && has && rung == Tier::Neon;
        let got = extras();
        assert_eq!(got.crc, want(std::arch::is_aarch64_feature_detected!("crc")));
        assert_eq!(got.pmull, want(std::arch::is_aarch64_feature_detected!("pmull")));
        assert_eq!(got.dotprod, want(std::arch::is_aarch64_feature_detected!("dotprod")));
        assert!(
            !got.pclmulqdq && !got.vpclmulqdq && !got.avx512vnni && !got.gfni && !got.avx512vbmi2,
            "no x86-64 extra on arm64"
        );
        eprintln!("extras here: {got:?}");
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn the_tier_agrees_with_a_direct_probe() {
        // The cached answer must be the one the feature tests give, lowered
        // to the cap this process runs under, or the ladder dispatches on
        // something other than this CPU.
        let has = |f: &[bool]| f.iter().all(|b| *b);
        let v1 = std::is_x86_feature_detected!("sse2");
        let v2 = v1
            && has(&[
                std::is_x86_feature_detected!("sse3"),
                std::is_x86_feature_detected!("ssse3"),
                std::is_x86_feature_detected!("sse4.1"),
                std::is_x86_feature_detected!("sse4.2"),
                std::is_x86_feature_detected!("popcnt"),
                std::is_x86_feature_detected!("cmpxchg16b"),
                lahf_sahf(),
            ]);
        let v3 = v2
            && has(&[
                std::is_x86_feature_detected!("avx"),
                std::is_x86_feature_detected!("avx2"),
                std::is_x86_feature_detected!("bmi1"),
                std::is_x86_feature_detected!("bmi2"),
                std::is_x86_feature_detected!("f16c"),
                std::is_x86_feature_detected!("fma"),
                std::is_x86_feature_detected!("lzcnt"),
                std::is_x86_feature_detected!("movbe"),
            ]);
        let v4 = v3
            && has(&[
                std::is_x86_feature_detected!("avx512f"),
                std::is_x86_feature_detected!("avx512bw"),
                std::is_x86_feature_detected!("avx512cd"),
                std::is_x86_feature_detected!("avx512dq"),
                std::is_x86_feature_detected!("avx512vl"),
            ]);
        let host = match (v1, v2, v3, v4) {
            (_, _, _, true) => Tier::V4,
            (_, _, true, _) => Tier::V3,
            (_, true, _, _) => Tier::V2,
            (true, _, _, _) => Tier::V1,
            _ => Tier::Scalar,
        };
        let want = match cap_from_env().expect("TREX_CPU_MAX names a rung") {
            Some(c) if c < host => c,
            _ => host,
        };
        assert_eq!(tier(), want, "the cached tier disagrees with a direct probe under the cap");
        eprintln!("this host reaches the {} rung and runs at {}", host.name(), tier().name());
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn the_extras_agree_with_a_direct_probe() {
        let on = extras_from_env().expect("TREX_CPU_EXTRAS is none or native");
        let rung = tier();
        let want = |has: bool, floor: Tier| on && has && rung >= floor;
        let got = extras();
        assert_eq!(got.pclmulqdq, want(std::is_x86_feature_detected!("pclmulqdq"), Tier::V1));
        assert_eq!(got.vpclmulqdq, want(std::is_x86_feature_detected!("vpclmulqdq"), Tier::V3));
        assert_eq!(got.avx512vnni, want(std::is_x86_feature_detected!("avx512vnni"), Tier::V4));
        assert_eq!(got.gfni, want(std::is_x86_feature_detected!("gfni"), Tier::V1));
        assert_eq!(got.avx512vbmi2, want(std::is_x86_feature_detected!("avx512vbmi2"), Tier::V4));
        assert!(!got.crc && !got.pmull && !got.dotprod, "no arm64 extra on x86-64");
        eprintln!("extras here: {got:?}");
    }

    /// What `read` reads of each whole chunk of `bytes`, one after another on
    /// this thread, as the lattice hands a reading its chunks.
    fn each_chunk<T>(bytes: &[u8], read: impl Fn(&[u8]) -> T) {
        for chunk in bytes.as_chunks::<{ crate::lattice::CHUNK }>().0 {
            std::hint::black_box(read(chunk));
        }
    }

    /// `bytes` in base64's standard alphabet, padded.
    fn base64_of(bytes: &[u8]) -> Vec<u8> {
        const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = Vec::with_capacity(bytes.len().div_ceil(3) * 4);
        for three in bytes.chunks(3) {
            let word = three.iter().fold(0u32, |word, &byte| word << 8 | u32::from(byte)) << (8 * (3 - three.len()));
            for place in 0..4 {
                out.push(if place <= three.len() { ALPHABET[(word >> (18 - 6 * place)) as usize & 63] } else { b'=' });
            }
        }
        out
    }

    /// What the spectral scan's search takes of the first `window` bytes of
    /// `bytes`: the sums of the products at each lag to `lags`, the running
    /// byte sums, the mean, and the variance times the length.
    fn search_inputs(bytes: &[u8], window: usize, lags: usize) -> (Vec<i32>, Vec<i64>, f64, f64) {
        let mut cross = vec![0i32; lags - 1];
        crate::period_simd::seed_lagged(&mut cross, bytes, 0, window);
        let mut prefix = vec![0i64];
        let mut squares = 0i64;
        for &b in &bytes[..window] {
            prefix.push(prefix[prefix.len() - 1] + i64::from(b));
            squares += i64::from(b) * i64::from(b);
        }
        let n = window as f64;
        let m = prefix[window] as f64 / n;
        (cross, prefix, m, squares as f64 - n * m * m)
    }

    /// One round of where each ladder spends its time over the text file
    /// `TREX_LADDER_FIXTURE` names, for a runner that calls it once a round
    /// under each cap of the rung: the readings the lattice keeps, each beside
    /// the form a byte at a step that its kernel is held to where one is kept,
    /// the kernels the decoders call, and the loops that have no kernel, a
    /// chunk of the lattice at a time over the file's first four megabytes
    /// where the lattice hands chunks, the whole of them or of the first
    /// megabyte elsewhere, in an order the round `TREX_ROUND` names rotates.
    /// A file under four megabytes is read whole, as many times as make four.
    /// The arms over UTF-16 read the file `TREX_LADDER_UNITS` names where one
    /// is named. Each arm prints its milliseconds.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_LADDER_FIXTURE and TREX_ROUND"]
    fn where_each_ladder_spends_its_time() {
        use crate::encoding::Encoding;
        use crate::encoding::utf16::NulParity;
        use crate::lattice::key::Digest;
        use crate::lattice::{ByteCounts, Cut, Feeds, FirstNul, LineEnds, Present, Utf8Edges, Utf16Units};
        const MB: usize = 1 << 20;
        // The spectral scan's window, the bytes it moves on by, and the lags
        // it reads, at its shipped settings.
        const WINDOW: usize = 512;
        const HOP: usize = 64;
        const LAGS: usize = 128;
        let path = std::env::var("TREX_LADDER_FIXTURE").expect("TREX_LADDER_FIXTURE names the text file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let all = std::fs::read(&path).expect("the fixture reads");
        assert!(all.len() >= 64 * 1024, "the fixture holds 64 KB");
        // The file's first four megabytes, or all of a shorter file, in whole
        // chunks; the first megabyte of those; and how many times an arm reads
        // its bytes, so that a short file is read for as long as a long one.
        let four = &all[..all.len().min(4 * MB) / crate::lattice::CHUNK * crate::lattice::CHUNK];
        let one = &four[..four.len().min(MB)];
        let times = 4 * MB / four.len();
        // The UTF-16 the arms over code units read: the file
        // `TREX_LADDER_UNITS` names, past its byte order mark, or the first
        // megabyte as little-endian UTF-16 where none is named.
        let (units, order): (Vec<u8>, Encoding) = match std::env::var("TREX_LADDER_UNITS") {
            Ok(file) => {
                let marked = std::fs::read(&file).expect("the UTF-16 file reads");
                let order = match marked.get(..2) {
                    Some([0xFF, 0xFE]) => Encoding::Utf16Le,
                    Some([0xFE, 0xFF]) => Encoding::Utf16Be,
                    _no_mark => panic!("{file} opens with no UTF-16 byte order mark"),
                };
                (marked[2..].to_vec(), order)
            }
            Err(std::env::VarError::NotPresent) => (String::from_utf8_lossy(one).encode_utf16().flat_map(u16::to_le_bytes).collect(), Encoding::Utf16Le),
            Err(std::env::VarError::NotUnicode(name)) => panic!("TREX_LADDER_UNITS is not Unicode: {name:?}"),
        };
        let coded = base64_of(one);
        let unit: fn([u8; 2]) -> u16 = if order == Encoding::Utf16Be { u16::from_be_bytes } else { u16::from_le_bytes };
        // Each reading with a kernel is the reading of the form it is held
        // to, over the fixture's own bytes, before either is timed.
        for chunk in four.as_chunks::<{ crate::lattice::CHUNK }>().0 {
            assert_eq!(Present::of(chunk), crate::lattice::present_a_byte_a_step(chunk));
            assert_eq!(Utf8Edges::of(chunk), crate::lattice::utf8_edges_by_the_standard_library(chunk));
            assert_eq!(LineEnds::of(chunk), crate::lattice::line_ends_a_byte_a_step(chunk));
            assert_eq!(Utf16Units::of(chunk).0, crate::encoding::utf16_units_a_byte_a_step(chunk) as u64);
        }
        for chunk in units.chunks(crate::lattice::CHUNK) {
            assert_eq!(NulParity::of(chunk), crate::encoding::utf16::nul_parity_a_pair_a_step(chunk));
            assert_eq!(crate::encoding::utf16::read_piece(chunk, unit), crate::encoding::utf16::read_piece_a_unit_a_step(chunk, unit));
        }
        assert_eq!(crate::decoded::entropy(one).to_bits(), crate::decoded::entropy_a_byte_a_step(one).to_bits());
        assert_eq!(crate::measured::text_by_controls(one), crate::measured::text_by_controls_a_byte_a_step(one));
        assert_eq!(crate::span_simd::byte_sums(four), crate::measured::byte_sums_a_byte_a_step(four));
        assert_eq!(crate::span_simd::lagged_products(four, 80), crate::measured::lagged_products_a_byte_a_step(four, 80));
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 55] = [
            ("feeds a chunk", Box::new(|| each_chunk(four, Feeds::of))),
            ("first nul a chunk", Box::new(|| each_chunk(four, FirstNul::of))),
            ("present a chunk", Box::new(|| each_chunk(four, Present::of))),
            ("present a byte a step a chunk", Box::new(|| each_chunk(four, crate::lattice::present_a_byte_a_step))),
            ("utf8 edges a chunk", Box::new(|| each_chunk(four, Utf8Edges::of))),
            ("utf8 edges by the standard library a chunk", Box::new(|| each_chunk(four, crate::lattice::utf8_edges_by_the_standard_library))),
            ("the four byte cuts a chunk", Box::new(|| each_chunk(four, <((Feeds, FirstNul), (Present, Utf8Edges))>::of))),
            ("content key digest a chunk", Box::new(|| each_chunk(four, Digest::of))),
            ("byte counts a chunk", Box::new(|| each_chunk(four, ByteCounts::of))),
            ("line ends a chunk", Box::new(|| each_chunk(four, LineEnds::of))),
            ("line ends a byte a step a chunk", Box::new(|| each_chunk(four, crate::lattice::line_ends_a_byte_a_step))),
            ("utf16 units a chunk", Box::new(|| each_chunk(four, Utf16Units::of))),
            ("utf16 units a byte a step a chunk", Box::new(|| each_chunk(four, crate::encoding::utf16_units_a_byte_a_step))),
            ("nul parity a chunk", Box::new(|| each_chunk(&units, NulParity::of))),
            ("nul parity a pair a step a chunk", Box::new(|| each_chunk(&units, crate::encoding::utf16::nul_parity_a_pair_a_step))),
            ("utf8 by the standard library a chunk", Box::new(|| each_chunk(four, |chunk| std::str::from_utf8(chunk).is_ok()))),
            ("utf8 by the kernel a chunk", Box::new(|| each_chunk(four, crate::utf8_simd::is_utf8))),
            ("utf8 by the kernel whole", Box::new(|| {
                std::hint::black_box(crate::utf8_simd::is_utf8(four));
            })),
            ("utf8 by the standard library whole", Box::new(|| {
                std::hint::black_box(std::str::from_utf8(four).is_ok());
            })),
            ("gzip crc32 a chunk", Box::new(|| each_chunk(four, crate::inflate::crc32))),
            ("gzip crc32 whole", Box::new(|| {
                std::hint::black_box(crate::inflate::crc32(four));
            })),
            ("bzip2 crc32 whole", Box::new(|| {
                std::hint::black_box(crate::bzip2::crc32(four));
            })),
            ("xz crc64 whole", Box::new(|| {
                std::hint::black_box(crate::xz::crc64(four));
            })),
            ("adler32 whole", Box::new(|| {
                std::hint::black_box(crate::inflate::adler32(four));
            })),
            ("utf16 to utf8 whole", Box::new(|| {
                std::hint::black_box(crate::encoding::decode_units(&units, order));
            })),
            ("utf16 lattice decode", Box::new(|| {
                std::hint::black_box(crate::encoding::utf16::decode(&units, order, 0));
            })),
            ("utf16 pieces one after another", Box::new(|| each_chunk(&units, |chunk| crate::encoding::utf16::read_piece(chunk, unit)))),
            ("utf16 pieces a unit a step one after another", Box::new(|| each_chunk(&units, |chunk| crate::encoding::utf16::read_piece_a_unit_a_step(chunk, unit)))),
            ("utf16 pieces across the cores", Box::new(|| {
                std::hint::black_box(crate::lattice::per_chunk(&units, |chunk| crate::encoding::utf16::read_piece(chunk, unit), crate::encoding::utf16::Piece::default()));
            })),
            ("utf16 pieces a unit a step across the cores", Box::new(|| {
                std::hint::black_box(crate::lattice::per_chunk(&units, |chunk| crate::encoding::utf16::read_piece_a_unit_a_step(chunk, unit), crate::encoding::utf16::Piece::default()));
            })),
            // The reading across the cores once more, after an arm across
            // the cores as its reference is: the first of them comes after two
            // arms on one thread and wakes the threads.
            ("utf16 pieces across the cores, the threads awake", Box::new(|| {
                std::hint::black_box(crate::lattice::per_chunk(&units, |chunk| crate::encoding::utf16::read_piece(chunk, unit), crate::encoding::utf16::Piece::default()));
            })),
            ("base64 decode", Box::new(|| {
                std::hint::black_box(crate::decoded::base64(&coded));
            })),
            ("quote positions", Box::new(|| {
                for _ in 0..8 {
                    let mut quotes = crate::byte_simd::QuotePositions::new(one);
                    let (mut at, mut seen) = (0usize, 0usize);
                    while let Some(place) = quotes.next_at_or_after(at) {
                        seen += 1;
                        at = place + 1;
                    }
                    std::hint::black_box(seen);
                }
            })),
            ("find an absent word", Box::new(|| {
                for _ in 0..16 {
                    std::hint::black_box(crate::byte_simd::find(one, std::hint::black_box(b"zyzzyva")));
                }
            })),
            ("find an absent phrase", Box::new(|| {
                for _ in 0..16 {
                    std::hint::black_box(crate::byte_simd::find(one, std::hint::black_box(b"the zyzzyva")));
                }
            })),
            ("finder for an absent word", Box::new(|| {
                let finder = crate::byte_simd::Finder::new(b"zyzzyva");
                for _ in 0..16 {
                    std::hint::black_box(finder.find(std::hint::black_box(one)));
                }
            })),
            ("lex", Box::new(|| {
                std::hint::black_box(crate::lexer::lex(one));
            })),
            ("spectral field", Box::new(|| {
                std::hint::black_box(crate::spectral::analyze(one));
            })),
            ("period sums slid", Box::new(|| {
                let mut cross = vec![0i32; LAGS - 1];
                crate::period_simd::seed_lagged(&mut cross, one, 0, WINDOW);
                for end in (WINDOW..=one.len() - HOP).step_by(HOP) {
                    crate::period_simd::slide_lagged(&mut cross, one, end - WINDOW..end + HOP - WINDOW, end..end + HOP);
                }
                std::hint::black_box(cross);
            })),
            ("period sums slid a byte a step", Box::new(|| {
                // The scan knows its lags as it runs, so this form is not
                // handed their count as one the compiler can build in.
                let lags = std::hint::black_box(LAGS);
                let mut cross = vec![0i32; lags - 1];
                crate::period_simd::seed_lagged_a_byte_a_step(&mut cross, one, 0, WINDOW, lags);
                for end in (WINDOW..=one.len() - HOP).step_by(HOP) {
                    crate::period_simd::slide_lagged_a_byte_a_step(&mut cross, one, end - WINDOW..end + HOP - WINDOW, end..end + HOP, lags);
                }
                std::hint::black_box(cross);
            })),
            ("period search", Box::new(|| {
                let (cross, prefix, m, denom) = search_inputs(one, WINDOW, LAGS);
                for _ in 0..one.len() / HOP {
                    std::hint::black_box(crate::period_simd::strongest_lag(std::hint::black_box(&cross), &prefix, m, denom));
                }
            })),
            ("period search a lag a step", Box::new(|| {
                let (cross, prefix, m, denom) = search_inputs(one, WINDOW, LAGS);
                for _ in 0..one.len() / HOP {
                    std::hint::black_box(crate::period_simd::strongest_lag_a_lag_a_step(std::hint::black_box(&cross), &prefix, m, denom));
                }
            })),
            ("byte sums whole", Box::new(|| {
                std::hint::black_box(crate::span_simd::byte_sums(four));
            })),
            ("byte sums a byte a step whole", Box::new(|| {
                std::hint::black_box(crate::measured::byte_sums_a_byte_a_step(four));
            })),
            ("lagged products whole", Box::new(|| {
                std::hint::black_box(crate::span_simd::lagged_products(four, 80));
            })),
            ("lagged products a byte a step whole", Box::new(|| {
                std::hint::black_box(crate::measured::lagged_products_a_byte_a_step(four, 80));
            })),
            ("correlation at a lag", Box::new(|| {
                std::hint::black_box(crate::measured::correlation_at(one, 80));
            })),
            ("lag autocorrelation", Box::new(|| {
                std::hint::black_box(crate::measured::lag_autocorrelation(one, 65_536, 4));
            })),
            ("autocorrelation by transform", Box::new(|| {
                std::hint::black_box(crate::measured::autocorrelation(one, 4096, 64));
            })),
            ("histogram", Box::new(|| {
                std::hint::black_box(crate::measured::Histogram::of(one));
            })),
            ("text by controls", Box::new(|| {
                std::hint::black_box(crate::measured::text_by_controls(one));
            })),
            ("text by controls a byte a step", Box::new(|| {
                std::hint::black_box(crate::measured::text_by_controls_a_byte_a_step(one));
            })),
            ("entropy", Box::new(|| {
                std::hint::black_box(crate::decoded::entropy(one));
            })),
            ("entropy a byte a step", Box::new(|| {
                std::hint::black_box(crate::decoded::entropy_a_byte_a_step(one));
            })),
            ("copy", Box::new(|| {
                std::hint::black_box(four.to_vec());
            })),
        ];
        for k in 0..arms.len() {
            let (label, arm) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            for _ in 0..times {
                arm();
            }
            println!("arm\t{label}\t{:.6}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }
}

//! Build script: bake the engine's hash, the lexer's letter plane and the CUDA
//! kernels into the binary.
//!
//! The letter plane is a bit a char over the Basic Multilingual Plane, set
//! where `char::is_alphabetic` holds, written to `OUT_DIR` as the static the
//! lexer includes, so a lexer asks one load where the standard library would
//! search its ranges, and no process builds the table when it starts. Beside
//! it go the block marks the lexer's letter run reads: which leads of two and
//! three bytes open a block of chars that are all letters.
//!
//! The engine's hash names the code the library runs, so two builds share the
//! routes' times exactly when that code is the same. It is a 128-bit FNV-1a over
//! the library's files, each by its path, its length and its bytes, and over the
//! build settings cargo hands this script (the features, the optimization level,
//! debug assertions, the target, its CPU features and `RUSTFLAGS`) with the
//! compiler's version. The library's files are those under `src` but `main.rs`
//! and the modules `main.rs` declares, which only the command compiles, and
//! `kernels`, `build.rs`, `Cargo.toml` and `Cargo.lock`. This script runs again
//! only when one of those changes, since cargo compiles the library again each
//! time it runs: an edit to the command alone compiles only the command. A module
//! `main.rs` takes from another path through a `#[path]` attribute counts as the
//! library's.
//!
//! The `gpu` feature is on by default. When it is on and an `nvcc` of CUDA
//! 12.0 or later is available, `nvcc` compiles `kernels/scan.cu` to PTX
//! targeting the `compute_75` virtual architecture (the oldest the CUDA 13
//! toolkit emits; the driver JIT-compiles it up to the running device), and
//! the PTX path is exported so the source embeds it and the runtime loads it
//! through the driver - the deployed binary then needs only an NVIDIA driver
//! of the series the toolkit's PTX asks for. `kernels/compress.cu`, the
//! device coder, is baked the same way only when the `compress` feature is
//! on as well. The `nvcc` used is the one on `PATH`, else `$CUDA_PATH/bin`,
//! else the newest installed toolkit, so a builder picks a toolkit by putting
//! it first. A kernel is baked again only when its source, the `nvcc` that bakes
//! it or the flags change: the three are recorded in a file beside its PTX in
//! `OUT_DIR`, written once the bake succeeds.
//!
//! When no such `nvcc` is found, or it fails, this writes a placeholder
//! instead of failing, so a default build still succeeds and runs CPU-only.
//! With `TREX_REQUIRE_CUDA=1`, which trex's own release builds set, a Windows
//! or Linux build fails instead, so no release for those ships without the
//! kernel. With the feature off (`--no-default-features`) no kernel is baked
//! and the crate builds as pure Rust with no CUDA involvement.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The oldest CUDA toolkit whose `nvcc` bakes the kernels: its PTX loads on
/// drivers from the 525 series up.
const NVCC_FLOOR: (u32, u32) = (12, 0);

/// The flags each kernel is baked with: PTX for the `compute_75` virtual
/// architecture.
const NVCC_FLAGS: [&str; 2] = ["-ptx", "-arch=compute_75"];

fn main() {
    println!("cargo:rerun-if-env-changed=TREX_REQUIRE_CUDA");
    println!("cargo:rerun-if-env-changed=CUDA_PATH");
    let files = library_files();
    for file in &files {
        println!("cargo:rerun-if-changed={}", file.display());
    }
    println!("cargo:rustc-env=TREX_ENGINE_HASH={:032x}", engine_hash(&files));
    write_letter_plane();
    delay_load();
    embed_manifest();
    bake_kernels();
}

/// Write the lexer's letter plane to `OUT_DIR/letter_plane.rs`, the static
/// `LETTER_PLANE` that `src/lexer.rs` includes: a bit a char over the Basic
/// Multilingual Plane, set where `char::is_alphabetic` holds. This script is
/// compiled by the compiler that compiles the library, against the same
/// standard library, so the plane holds that library's answer char for char,
/// and the lexer's tests hold the two equal over every char.
fn write_letter_plane() {
    use std::fmt::Write as _;
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR set by cargo"));
    let mut words = [0u64; 1024];
    for (block, word) in words.iter_mut().enumerate() {
        for bit in 0..64u32 {
            let at = ((block as u32) << 6) | bit;
            if char::from_u32(at).is_some_and(char::is_alphabetic) {
                *word |= 1 << bit;
            }
        }
    }
    let mut text = String::from(
        "/// A bit a char over the Basic Multilingual Plane, set where the char is\n\
         /// alphabetic: written by build.rs from `char::is_alphabetic`.\n\
         static LETTER_PLANE: [u64; 1024] = [\n",
    );
    for word in words {
        writeln!(text, "    {word:#018x},").expect("a String takes a line");
    }
    text.push_str("];\n");
    // A lead byte of two bytes fixes the top five bits of its char's eleven,
    // so it opens a block of 64 chars; a lead of three bytes fixes the top
    // four of sixteen, a block of 4096. A block is marked where every value
    // in it is a char and alphabetic.
    let all_letters = |first: u32, count: u32| {
        (first..first + count).all(|at| char::from_u32(at).is_some_and(char::is_alphabetic))
    };
    text.push_str(
        "/// By a two-byte lead's low five bits: 0xFF where every char of the 64\n\
         /// the lead opens is alphabetic, else 0. Written by build.rs.\n\
         pub(crate) static LETTER_BLOCKS_2: [u8; 32] = [\n",
    );
    for block in 0..32u32 {
        let mark = if all_letters(block << 6, 64) { 0xFF } else { 0 };
        writeln!(text, "    {mark:#04x},").expect("a String takes a line");
    }
    text.push_str("];\n");
    text.push_str(
        "/// By a three-byte lead's low four bits: 0xFF where every char of the\n\
         /// 4096 the lead opens is alphabetic, else 0. Written by build.rs.\n\
         pub(crate) static LETTER_BLOCKS_3: [u8; 16] = [\n",
    );
    for block in 0..16u32 {
        let mark = if all_letters(block << 12, 4096) { 0xFF } else { 0 };
        writeln!(text, "    {mark:#04x},").expect("a String takes a line");
    }
    text.push_str("];\n");
    std::fs::write(out_dir.join("letter_plane.rs"), text).expect("write the letter plane to OUT_DIR");
}

/// Have Microsoft's linker embed `trex.manifest` in the binary: it asks for the
/// caller's rights and names the versions of Windows the binary supports,
/// Windows 10 and 11 among them. Windows treats a binary that names none as
/// written for an older version, and starts it with the compatibility work
/// that brings, which a run waits on.
fn embed_manifest() {
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").expect("CARGO_CFG_TARGET_ENV set by cargo");
    if target_env == "msvc" {
        let folder = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR set by cargo");
        let manifest = Path::new(&folder).join("trex.manifest");
        println!("cargo:rerun-if-changed={}", manifest.display());
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
    }
}

/// Have Microsoft's linker delay-load advapi32.dll and userenv.dll for the
/// binary, so a run maps each at its first call into it. trex never calls its
/// one advapi32 import, ConvertStringSecurityDescriptorToSecurityDescriptorW,
/// subetha-cxc's for a named region or event given a security descriptor,
/// where trex's resident and spill files are file-backed with none; its one
/// userenv import is std's home folder lookup, called only where USERPROFILE
/// is unset. Imported, the two are mapped before main with what they import:
/// msvcrt.dll, sechost.dll and rpcrt4.dll.
fn delay_load() {
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").expect("CARGO_CFG_TARGET_ENV set by cargo");
    if target_env == "msvc" {
        for dll in ["advapi32.dll", "userenv.dll"] {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}");
        }
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
}

/// The files the library is built from, by their paths from the package's
/// folder, in order: those under `src` but `main.rs` and the files of the
/// modules it declares, then those under `kernels`, then `build.rs`,
/// `Cargo.toml`, and `Cargo.lock` where there is one, since cargo runs a script
/// on every build while a path it was told to watch does not exist.
fn library_files() -> Vec<PathBuf> {
    let command = command_modules(Path::new("src/main.rs"));
    let mut files = Vec::new();
    files_under(Path::new("src"), &mut files);
    files.retain(|file| !of_the_command(file, &command));
    files_under(Path::new("kernels"), &mut files);
    for name in ["build.rs", "Cargo.toml", "Cargo.lock"] {
        let file = PathBuf::from(name);
        if file.is_file() {
            files.push(file);
        }
    }
    files
}

/// The names of the modules the command's root `main` declares with `mod name;`,
/// none where there is no such file.
fn command_modules(main: &Path) -> Vec<String> {
    let text = match std::fs::read_to_string(main) {
        Ok(text) => text,
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(why) => panic!("trex: {}: {why}", main.display()),
    };
    let mut names = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let line = line.strip_prefix("pub(crate) ").or_else(|| line.strip_prefix("pub ")).unwrap_or(line);
        if let Some(name) = line.strip_prefix("mod ").and_then(|rest| rest.strip_suffix(';')) {
            names.push(name.trim().to_string());
        }
    }
    names
}

/// Whether `file` is `src/main.rs` or a file of one of the modules `command`
/// names: `src/<name>.rs`, or any file under `src/<name>`.
fn of_the_command(file: &Path, command: &[String]) -> bool {
    let src = Path::new("src");
    file == src.join("main.rs") || command.iter().any(|name| file == src.join(format!("{name}.rs")) || file.starts_with(src.join(name)))
}

/// Every file under `dir`, in order of path.
fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|why| panic!("trex: {}: {why}", dir.display()));
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.unwrap_or_else(|why| panic!("trex: {}: {why}", dir.display()));
        paths.push(entry.path());
    }
    paths.sort();
    for path in paths {
        if path.is_dir() {
            files_under(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// The engine's hash: each of `files` by its path, with `/` between folders, its
/// length and its bytes, then the build settings and the compiler's version.
fn engine_hash(files: &[PathBuf]) -> u128 {
    let mut hash = Fnv128::new();
    for file in files {
        let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("trex: {}: {why}", file.display()));
        hash.write(file.to_string_lossy().replace('\\', "/").as_bytes());
        hash.write(&[0]);
        hash.write(&(bytes.len() as u64).to_le_bytes());
        hash.write(&bytes);
    }
    hash.write(build_settings().as_bytes());
    hash.finish()
}

/// What cargo hands this script that changes the code it compiles, and the
/// compiler's version, one to a line.
fn build_settings() -> String {
    let mut features: Vec<String> = std::env::vars_os().filter_map(|(name, _value)| Some(name.to_str()?.strip_prefix("CARGO_FEATURE_")?.to_string())).collect();
    features.sort();
    let debug_assertions = if std::env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_some() { "on" } else { "off" };
    format!(
        "features={}\nopt-level={}\ndebug-assertions={debug_assertions}\ntarget={}\ntarget-features={}\nrustflags={}\n{}",
        features.join(","),
        setting("OPT_LEVEL"),
        setting("TARGET"),
        setting("CARGO_CFG_TARGET_FEATURE"),
        setting("CARGO_ENCODED_RUSTFLAGS"),
        compiler_version()
    )
}

/// The value of the variable `name`, empty where it is not set.
fn setting(name: &str) -> String {
    match std::env::var(name) {
        Ok(value) => value,
        Err(std::env::VarError::NotPresent) => String::new(),
        Err(std::env::VarError::NotUnicode(value)) => value.to_string_lossy().into_owned(),
    }
}

/// What `rustc -vV` says of the compiler cargo builds with. Where that cannot be
/// read, the reason is hashed in its place and printed as a warning.
fn compiler_version() -> String {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let why = match Command::new(&rustc).arg("-vV").output() {
        Ok(out) if out.status.success() => return String::from_utf8_lossy(&out.stdout).into_owned(),
        Ok(out) => format!("{} -vV exited with {}", rustc.to_string_lossy(), out.status),
        Err(e) => format!("cannot run {} -vV: {e}", rustc.to_string_lossy()),
    };
    println!("cargo:warning=trex: the engine's hash is made without the compiler's version: {why}");
    format!("compiler: {why}\n")
}

/// The 128-bit FNV-1a hash.
struct Fnv128(u128);

impl Fnv128 {
    const OFFSET: u128 = 0x6C62_272E_07BB_0142_62B8_2175_6295_C58D;
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013B;

    fn new() -> Fnv128 {
        Fnv128(Self::OFFSET)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u128::from(byte);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    fn finish(&self) -> u128 {
        self.0
    }
}

/// Bake each kernel the features ask for and export where its PTX is.
fn bake_kernels() {
    // Pure-CPU build: the gpu feature is off (--no-default-features), so
    // there is no kernel to compile.
    if std::env::var_os("CARGO_FEATURE_GPU").is_none() {
        return;
    }

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR set by cargo"));
    // A release build of trex for a platform CUDA ships on must carry the
    // kernel; macOS and FreeBSD have no CUDA toolkit and build CPU-only.
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").expect("CARGO_CFG_TARGET_OS set by cargo");
    let required = std::env::var_os("TREX_REQUIRE_CUDA").is_some_and(|v| v == "1")
        && matches!(target_os.as_str(), "windows" | "linux");

    // gpu is on by default. Bake each kernel; where that fails - no nvcc of
    // the floor or later, or nvcc unable to run (no cl.exe on Windows without
    // vcvars) - write a placeholder so the crate still builds and runs
    // CPU-only, unless the build requires the kernel. The runtime's module
    // load rejects the placeholder, so the device path is simply unavailable.
    let mut warned = false;
    let mut kernels = vec![("kernels/scan.cu", "scan.ptx", "TREX_SCAN_PTX"), ("kernels/places.cu", "places.ptx", "TREX_PLACES_PTX")];
    if std::env::var_os("CARGO_FEATURE_COMPRESS").is_some() {
        kernels.push(("kernels/compress.cu", "compress.ptx", "TREX_COMPRESS_PTX"));
    }
    let nvcc = find_nvcc();
    for (src, out_name, env_var) in kernels {
        let ptx_path = out_dir.join(out_name);
        let baked = match &nvcc {
            Ok(nvcc) => bake_ptx(nvcc, src, &ptx_path),
            Err(why) => Err(why.clone()),
        };
        if let Err(why) = baked {
            assert!(
                !required,
                "trex: TREX_REQUIRE_CUDA=1 and {src} was not baked: {why}. A release build for Windows or \
                 Linux carries the CUDA kernel: install CUDA {}.{} or later and put its nvcc first on PATH, \
                 and on Windows build where Visual Studio's vcvars is found so nvcc finds cl.exe.",
                NVCC_FLOOR.0,
                NVCC_FLOOR.1
            );
            std::fs::write(&ptx_path, "// trex: no CUDA kernel baked at build time\n")
                .expect("write placeholder PTX to OUT_DIR");
            if !warned {
                println!(
                    "cargo:warning=trex: could not bake the CUDA kernels ({why}; on Windows build from a \
                     shell with vcvars so nvcc finds cl.exe). The binary is CPU-only. Build with \
                     --no-default-features for pure CPU."
                );
                warned = true;
            }
        }
        println!("cargo:rustc-env={env_var}={}", ptx_path.display());
    }
}

/// An `nvcc` of [`NVCC_FLOOR`] or later: where it is, and what its `--version`
/// says, which names its toolkit's build.
struct Nvcc {
    path: PathBuf,
    about: String,
}

/// The `nvcc` on `PATH`, else `$CUDA_PATH/bin`'s, else the newest installed
/// toolkit's, with what its `--version` says; or why there is none of
/// [`NVCC_FLOOR`] or later.
fn find_nvcc() -> Result<Nvcc, String> {
    let (path, out) = match Command::new("nvcc").arg("--version").output() {
        Ok(out) if out.status.success() => (PathBuf::from("nvcc"), out),
        _not_on_path => {
            let path = installed_nvcc().ok_or_else(|| "no nvcc found".to_string())?;
            let out = Command::new(&path).arg("--version").output().map_err(|e| format!("cannot run {} --version: {e}", path.display()))?;
            (path, out)
        }
    };
    let about = String::from_utf8_lossy(&out.stdout).into_owned();
    let version = nvcc_version(&path, &about)?;
    if version < NVCC_FLOOR {
        return Err(format!(
            "{} is CUDA {}.{}, older than {}.{}",
            path.display(),
            version.0,
            version.1,
            NVCC_FLOOR.0,
            NVCC_FLOOR.1
        ));
    }
    Ok(Nvcc { path, about })
}

/// Compile the CUDA source `src` to PTX at `ptx_path` through `nvcc`, unless the
/// record beside the PTX says it was baked from the same source by the same
/// `nvcc` with the same flags; or say why it could not be, so the caller falls
/// back to a CPU-only build or fails one that requires the kernel.
fn bake_ptx(nvcc: &Nvcc, src: &str, ptx_path: &Path) -> Result<(), String> {
    let source = std::fs::read(src).map_err(|e| format!("cannot read {src}: {e}"))?;
    let mut hash = Fnv128::new();
    hash.write(&source);
    let record = format!("{}\n{}\n{}\n{:032x}\n", nvcc.path.display(), nvcc.about.trim_end(), NVCC_FLAGS.join(" "), hash.finish());
    let record_path = ptx_path.with_extension("ptx.baked");
    match std::fs::read_to_string(&record_path) {
        Ok(kept) if kept == record && ptx_path.is_file() => return Ok(()),
        Ok(_another_bake) => {}
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => {}
        Err(why) => return Err(format!("cannot read {}: {why}", record_path.display())),
    }
    // The record goes before the bake, so a bake cut short never reads as this one.
    match std::fs::remove_file(&record_path) {
        Ok(()) => {}
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => {}
        Err(why) => return Err(format!("cannot remove {}: {why}", record_path.display())),
    }
    bake(nvcc, src, ptx_path)?;
    std::fs::write(&record_path, record).map_err(|e| format!("cannot write {}: {e}", record_path.display()))
}

/// Run `nvcc` on `src` into `ptx_path`, on Windows inside the vcvars environment
/// as well when it fails alone; or say why it failed.
fn bake(nvcc: &Nvcc, src: &str, ptx_path: &Path) -> Result<(), String> {
    let ptx = ptx_path.to_string_lossy().into_owned();
    let direct = match Command::new(&nvcc.path).args(NVCC_FLAGS).args(["-o", ptx.as_str(), src]).status() {
        Ok(s) if s.success() && ptx_path.exists() => return Ok(()),
        Ok(s) if s.success() => format!("{} wrote no {}", nvcc.path.display(), ptx_path.display()),
        Ok(s) => format!("{} exited with {s}", nvcc.path.display()),
        Err(e) => format!("cannot run {}: {e}", nvcc.path.display()),
    };
    // On Windows nvcc needs cl.exe + its INCLUDE/LIB, which a plain shell lacks; retry inside the
    // standard vcvars environment (auto-located under the VS install dirs) so the bake works without
    // the caller first opening a developer shell.
    #[cfg(windows)]
    if let Some((vcvars, dir)) = find_vcvars().zip(ptx_path.parent()) {
        // cmd /C mangles a `"quoted path" && "quoted path"` line; a .bat file runs cleanly. `call`
        // the vcvars script (sets cl.exe + INCLUDE/LIB) then invoke nvcc in that environment.
        let bat = dir.join("trex_bake.bat");
        let script = format!(
            "@echo off\r\ncall \"{}\" >nul\r\n\"{}\" {} -o \"{ptx}\" \"{src}\"\r\n",
            vcvars.display(),
            nvcc.path.display(),
            NVCC_FLAGS.join(" ")
        );
        std::fs::write(&bat, script).map_err(|e| format!("cannot write {}: {e}", bat.display()))?;
        return match Command::new("cmd").arg("/C").arg(&bat).status() {
            Ok(s) if s.success() && ptx_path.exists() => Ok(()),
            Ok(s) => Err(format!("{direct}, then {s} inside vcvars")),
            Err(e) => Err(format!("{direct}, then cannot run cmd for vcvars: {e}")),
        };
    }
    Err(direct)
}

/// The CUDA release `about`, what `nvcc --version` says, names, as major and
/// minor: the `release 13.3` of `Cuda compilation tools, release 13.3,
/// V13.3.73`.
fn nvcc_version(nvcc: &Path, about: &str) -> Result<(u32, u32), String> {
    let release = about
        .split("release ")
        .nth(1)
        .and_then(|after| after.split([',', ' ', '\r', '\n']).next())
        .ok_or_else(|| format!("{} --version names no CUDA release", nvcc.display()))?;
    let unread = |why: String| format!("{} --version names release {release:?}: {why}", nvcc.display());
    let (major, minor) = release.split_once('.').ok_or_else(|| unread("not MAJOR.MINOR".to_string()))?;
    let major = major.parse::<u32>().map_err(|e| unread(e.to_string()))?;
    let minor = minor.parse::<u32>().map_err(|e| unread(e.to_string()))?;
    Ok((major, minor))
}

/// The entries of the install folder `root`, none where there is no such folder,
/// and none, said as a warning, where it does not read; an entry that does not
/// read is said as a warning and left out.
fn install_entries(root: &Path) -> Vec<std::fs::DirEntry> {
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(why) => {
            println!("cargo:warning=trex: {}: {why}", root.display());
            return Vec::new();
        }
    };
    let mut read = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) => read.push(entry),
            Err(why) => println!("cargo:warning=trex: {}: {why}", root.display()),
        }
    }
    read
}

/// Locate an installed `nvcc` off `PATH`: `$CUDA_PATH/bin`, then the standard
/// CUDA-toolkit install dirs (highest version), so a normal build finds it
/// without a developer shell or a manual edit of `PATH`.
fn installed_nvcc() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "nvcc.exe" } else { "nvcc" };
    if let Some(cuda) = std::env::var_os("CUDA_PATH") {
        let p = PathBuf::from(cuda).join("bin").join(exe);
        if p.exists() {
            return Some(p);
        }
    }
    // Unversioned Linux roots.
    for direct in ["/usr/local/cuda", "/opt/cuda"] {
        let p = PathBuf::from(direct).join("bin").join(exe);
        if p.exists() {
            return Some(p);
        }
    }
    // Versioned install roots (Windows CUDA\v13.1\... ; Linux cuda-13.1) - pick the highest version.
    let roots: &[&str] = if cfg!(windows) { &[r"C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA"] } else { &["/usr/local"] };
    let ver = |name: &str| -> (u32, u32) {
        let s = name.trim_start_matches('v').trim_start_matches("cuda-");
        let mut it = s.split('.').map(|x| x.parse::<u32>().unwrap_or(0));
        (it.next().unwrap_or(0), it.next().unwrap_or(0))
    };
    let mut best: Option<((u32, u32), PathBuf)> = None;
    for root in roots {
        for e in install_entries(Path::new(root)) {
            let name = e.file_name().to_string_lossy().into_owned();
            if !(name.starts_with('v') || name.starts_with("cuda-")) {
                continue;
            }
            let cand = e.path().join("bin").join(exe);
            let v = ver(&name);
            if cand.exists() && best.as_ref().is_none_or(|(bv, _)| v > *bv) {
                best = Some((v, cand));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// Locate a `vcvars64.bat` under the standard Visual Studio install dirs.
#[cfg(windows)]
fn find_vcvars() -> Option<PathBuf> {
    for root in [r"C:\Program Files\Microsoft Visual Studio", r"C:\Program Files (x86)\Microsoft Visual Studio"] {
        for y in install_entries(Path::new(root)) {
            for ed in ["BuildTools", "Community", "Professional", "Enterprise"] {
                let p = y.path().join(ed).join(r"VC\Auxiliary\Build\vcvars64.bat");
                if p.exists() {
                    return Some(p);
                }
            }
        }
    }
    None
}

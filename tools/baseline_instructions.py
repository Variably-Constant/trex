"""Checks that a built library is code for the x86-64 baseline: that no
function but the kernels picked at run time uses what a newer CPU adds.

The kernels are the functions the source of the library's crates marks
`#[target_feature(enable = ...)]`: each runs only where the CPU it runs on has
what it names, and the library holds it beside the baseline code it is picked
over. trex's own are such, and so are those of the crates it takes in, such as
aho-corasick's Teddy searchers, memchr's avx2 module and the instances of
core_arch's intrinsics. Every other function of the library is baseline code,
and this counts, in those functions, each instruction a newer CPU adds: what
x86-64-v2 adds, POPCNT, SSSE3, SSE4.1 and SSE4.2, in their own encoding; BMI2;
any instruction naming a 512-bit register; and any instruction in the AVX
encodings, whose names start with v, which is how a compiler with AVX on
writes every vector operation. A library built for the baseline holds none of
them there, and a library built for a newer CPU holds them all through its
code, so one is enough to fail it. SSE3 is not counted: the baseline build
holds such instructions outside the kernels too, and so does a build for
x86-64-v2.

The C runtime a library links in whole, under +crt-static, picks its paths at
run time as the kernels do: it reads the CPU when it starts, and its memory
functions and its math library take an AVX or FMA path only where the CPU has
it, as memcpy, pow and its pow_fma do. A function is the C runtime's where the
PDB's section contributions put its code in an object from one of the
runtime's libraries, libucrt, libvcruntime or libcmt, so it is told by where
the link took the code from and never by its name. Its instructions past the
baseline are counted on a line of their own and fail nothing.

The source of the crates is read where the build's own cargo metadata puts
it, for the manifest beside the nearest target folder above the library, or
the one --manifest names; core's, with its core_arch, alloc's, std's and
std_detect's, from the rust-src of the toolchain that builds that manifest,
which the library has to have been built by: it spells that rustc's commit in
the paths of its panics. A function is one of the kernels where its name holds
its crate, the modules of the file that marks it and its own name; a function
a macro makes is named from each call of the macro in its file, and one with
a name of its own also from the modules of each file that calls the macro,
where the macro makes it, as twox-hash's dispatch! makes do_avx2. A mark in
trex's own source this cannot name is an error; one elsewhere is passed over,
so its function is judged as code no kernel holds.

Which function an instruction is in is read from the PDB the library's link
wrote, from its record of each function, its start and its length, which a
build with line tables writes; a PDB with no record of trex's functions is
refused, since a function no public symbol names would be taken for the one
before it. The PDB is the one the library's debug directory names, from the
same link: its GUID and age are held against the library's. It is looked for
beside the library, then in the folders one and two below each folder named
target above it, where a package's copy of the library keeps the build it came
from; --pdb names it outright.

The PowerShell module and the Python package ship one library a platform, and
it has to load on any machine of that architecture. A library that is not
x86-64 code is passed with a line saying so.

It reads the disassembly `llvm-objdump` writes, which `rustup component add
llvm-tools` puts in the toolchain's folder, where this looks for it unless
--objdump names another.

Usage: python tools/baseline_instructions.py library [--pdb file]
       [--manifest file] [--objdump path]

Exit status: 0 where the library is baseline code outside the kernels, or is
not x86-64 code; 1 where it is not; 2 where the library, its PDB or the
source could not be read, the PDB holds no record of trex's functions, or the
library was built by another rustc than the manifest's toolchain.
"""
import argparse
import bisect
import collections
import json
import pathlib
import re
import shutil
import struct
import subprocess
import sys

INSTRUCTION = re.compile(rb"^\s*([0-9a-f]+):\s+(\S+)")
BMI2 = {b"shlx", b"shrx", b"sarx", b"bzhi", b"rorx", b"mulx", b"pext", b"pdep"}
# What x86-64-v2 adds to the baseline, in the encoding a build for it writes.
# A build for a CPU with AVX writes the same operations with a v ahead, and
# those are not these.
V2 = {
    # POPCNT
    b"popcnt",
    # SSSE3
    b"pshufb", b"palignr", b"pabsb", b"pabsw", b"pabsd", b"phaddw", b"phaddd", b"phaddsw", b"phsubw", b"phsubd",
    b"phsubsw", b"pmaddubsw", b"pmulhrsw", b"psignb", b"psignw", b"psignd",
    # SSE4.1
    b"pblendw", b"blendps", b"blendpd", b"blendvps", b"blendvpd", b"pblendvb", b"dpps", b"dppd", b"extractps",
    b"insertps", b"movntdqa", b"mpsadbw", b"packusdw", b"pcmpeqq", b"pextrb", b"pextrd", b"pextrq", b"phminposuw",
    b"pinsrb", b"pinsrd", b"pinsrq", b"pmaxsb", b"pmaxsd", b"pmaxuw", b"pmaxud", b"pminsb", b"pminsd", b"pminuw",
    b"pminud", b"pmovsxbw", b"pmovsxbd", b"pmovsxbq", b"pmovsxwd", b"pmovsxwq", b"pmovsxdq", b"pmovzxbw",
    b"pmovzxbd", b"pmovzxbq", b"pmovzxwd", b"pmovzxwq", b"pmovzxdq", b"pmuldq", b"pmulld", b"ptest", b"roundps",
    b"roundpd", b"roundss", b"roundsd",
    # SSE4.2
    b"pcmpestri", b"pcmpestrm", b"pcmpistri", b"pcmpistrm", b"pcmpgtq", b"crc32",
}
# The instructions whose names start with v and are no vector operation: the
# two that check a segment, and those of the virtual machine extensions.
NOT_AVX = {
    b"verr", b"verw", b"vmcall", b"vmclear", b"vmfunc", b"vmlaunch", b"vmload", b"vmmcall", b"vmptrld", b"vmptrst",
    b"vmread", b"vmresume", b"vmrun", b"vmsave", b"vmwrite", b"vmxoff", b"vmxon",
}
# The source's mark of a function picked at run time, and the function it marks.
TARGET_FEATURE = re.compile(r"#\[target_feature\(enable\s*=")
FUNCTION = re.compile(r"\bfn\s+(\$?[A-Za-z_][A-Za-z0-9_]*)")
MACRO = re.compile(r"\bmacro_rules!\s*([A-Za-z_][A-Za-z0-9_]*)")
# How many lines after the mark the function may start: core_arch stacks a
# dozen attributes between them.
LOOKAHEAD = 40
# trex and the two libraries that ship it: a mark of theirs this cannot name
# is an error, and their PDB has to hold a record of their functions.
OWN_CRATES = {b"trex", b"trex_pwrs", b"trex_py"}
# The crate root of a Rust v0 symbol: C, a disambiguator, then the crate's
# name as its length and the name.
CRATE_ROOT = re.compile(rb"C(?:s[0-9A-Za-z]*_)?([1-9][0-9]*)_?")
MSF_MAGIC = b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0"
S_PUB32 = 0x110E
PROCEDURES = {0x110F, 0x1110, 0x1146, 0x1147}
# The C runtime's static libraries: a function whose code the link took from
# an object of one of these is the runtime's own.
C_RUNTIME = {b"libucrt.lib", b"libvcruntime.lib", b"libcmt.lib", b"libucrtd.lib", b"libvcruntimed.lib", b"libcmtd.lib"}
# The version that opens a DBI stream's section contributions where each entry
# carries the COFF section index too, four bytes past the older entry's 28.
SECTION_CONTRIBUTIONS_V2 = 0xEFFE0000 + 20140516


class Unreadable(Exception):
    """A library, its PDB or the source that could not be read, and why."""


def objdump_of(named):
    """The disassembler to run: the one named, the toolchain's own, or one on the path."""
    if named:
        return named
    try:
        sysroot = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True, check=True).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        sysroot = ""
    if sysroot:
        for found in sorted(pathlib.Path(sysroot).glob("lib/rustlib/*/bin/llvm-objdump*")):
            return str(found)
    return shutil.which("llvm-objdump")


def identifier(name):
    """`name` as a mangled Rust symbol spells an identifier: its length, then it."""
    return f"{len(name)}{name}".encode()


def arguments(text, at):
    """The arguments of the call whose opening parenthesis is at `at` in
    `text`, split at the commas outside strings and brackets, each stripped."""
    depth, quoted, escaped, start, found = 0, False, False, at + 1, []
    for k in range(at, len(text)):
        c = text[k]
        if quoted:
            if escaped:
                escaped = False
            elif c == "\\":
                escaped = True
            elif c == '"':
                quoted = False
            continue
        if c == '"':
            quoted = True
        elif c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth == 0:
                found.append(text[start:k].strip())
                return found
        elif c == "," and depth == 1:
            found.append(text[start:k].strip())
            start = k + 1
    return None


def made_by_macro(file, text, lines, at, meta):
    """The functions the macro around line `at` makes where it names one `$meta`:
    the argument in `meta`'s place of each call of the macro in the file."""
    for above in range(at, -1, -1):
        defined = MACRO.search(lines[above])
        if defined:
            break
    else:
        raise Unreadable(f"{file}:{at + 1}: a function named ${meta} outside a macro")
    macro = defined.group(1)
    definition = re.search(rf"\bmacro_rules!\s*{macro}\s*\{{", text)
    matcher = text[definition.end():]
    matcher = matcher[:matcher.index("=>")]
    metas = re.findall(r"\$([A-Za-z_][A-Za-z0-9_]*)\s*:", matcher)
    if meta not in metas:
        raise Unreadable(f"{file}:{at + 1}: ${meta} is no argument of the macro {macro}")
    place = metas.index(meta)
    names = []
    for call in re.finditer(rf"\b{macro}!\s*\(", text):
        given = arguments(text, call.end() - 1)
        if given is None or len(given) <= place or not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", given[place]):
            raise Unreadable(f"{file}: a call of {macro}! that names no function in ${meta}'s place")
        names.append(given[place])
    if not names:
        raise Unreadable(f"{file}: the macro {macro}, which makes functions picked at run time, is never called")
    return names


def closing(text, at):
    """Where the bracket at `at` in `text` closes, the brackets inside strings
    passed over, or None where it never closes."""
    depth, quoted, escaped = 0, False, False
    for k in range(at, len(text)):
        c = text[k]
        if quoted:
            if escaped:
                escaped = False
            elif c == "\\":
                escaped = True
            elif c == '"':
                quoted = False
            continue
        if c == '"':
            quoted = True
        elif c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth == 0:
                return k
    return None


def macro_bodies(text, macro=None):
    """The bodies of the `macro_rules!` definitions in `text`, of `macro` alone
    where it is named, each as the macro's name and the offsets of its body's
    brackets."""
    bodies = []
    for defined in MACRO.finditer(text):
        if macro is not None and defined.group(1) != macro:
            continue
        opening = re.compile(r"\s*[({\[]").match(text, defined.end())
        if opening is None:
            continue
        start = opening.end() - 1
        end = closing(text, start)
        if end is not None:
            bodies.append((defined.group(1), start, end))
    return bodies


def macro_around(bodies, offset):
    """The macro whose body, of `bodies`, holds the offset `offset`, the
    innermost where bodies nest, or None."""
    holding = [(end - start, name) for name, start, end in bodies if start < offset < end]
    return min(holding)[1] if holding else None


def callers_of(root, macro):
    """The modules of each file under `root` that calls the macro `macro`
    outside its own body, as a symbol of a function the macro makes in that
    file spells them: a function a macro makes is made where the macro is
    called."""
    call = re.compile(rf"\b{re.escape(macro)}!\s*[({{\[]")
    places = set()
    for file in sorted(pathlib.Path(root).rglob("*.rs")):
        try:
            text = file.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as e:
            raise Unreadable(f"{file}: {e}") from e
        own = [(start, end) for _, start, end in macro_bodies(text, macro)]
        if any(not any(start < hit.start() < end for start, end in own) for hit in call.finditer(text)):
            parts = file.relative_to(root).with_suffix("").parts
            places.add(tuple(p for p in parts if p not in ("lib", "mod")))
    return sorted(places)


def kernels_in(crate, root, prefix=(), strict=False):
    """The functions the source under `root` marks to be picked at run time,
    each as the names a symbol of it holds: the crate, `prefix`, the modules
    its file names, and the function. A function a macro makes is named from
    each call of the macro in its file where the macro names it; where it has
    a name of its own, it is named from the modules of each file that calls the
    macro as well, since it is made where the macro is called. Where `strict`,
    a mark this cannot name is an error; elsewhere it is passed over, so the
    library's code of its function is judged as code no kernel holds."""
    kernels = set()
    called = {}
    for file in sorted(pathlib.Path(root).rglob("*.rs")):
        try:
            text = file.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as e:
            raise Unreadable(f"{file}: {e}") from e
        lines = text.splitlines()
        parts = file.relative_to(root).with_suffix("").parts
        modules = [p for p in parts if p not in ("lib", "mod")]
        starts, bodies = None, None
        for at, line in enumerate(lines):
            if not TARGET_FEATURE.search(line):
                continue
            found = next((f for f in (FUNCTION.search(after) for after in lines[at + 1:at + LOOKAHEAD]) if f), None)
            if found is None:
                if strict:
                    raise Unreadable(f"{file}:{at + 1}: a target_feature with no function after it")
                continue
            name = found.group(1)
            places = [tuple(modules)]
            if name.startswith("$"):
                try:
                    names = made_by_macro(file, text, lines, at, name[1:])
                except Unreadable:
                    if strict:
                        raise
                    continue
            else:
                names = [name]
                if bodies is None:
                    bodies = macro_bodies(text)
                    starts = [0]
                    for piece in text.splitlines(keepends=True):
                        starts.append(starts[-1] + len(piece))
                macro = macro_around(bodies, starts[at])
                if macro is not None:
                    if macro not in called:
                        called[macro] = callers_of(root, macro)
                    places += called[macro]
            for place in places:
                for made in names:
                    kernels.add((crate, *prefix, *place, made))
    return kernels


def manifest_for(library):
    """The manifest whose build wrote `library`: the one beside the nearest
    folder named target above it."""
    for above in pathlib.Path(library).resolve().parents:
        if above.name == "target" and (above.parent / "Cargo.toml").is_file():
            return above.parent / "Cargo.toml"
    raise Unreadable(f"{library}: no target folder above it beside a Cargo.toml; name the manifest with --manifest")


def crate_roots(manifest):
    """Each crate the build of `manifest` takes in, as the name its symbols
    spell it with and the folder its library's source starts in, from cargo
    metadata."""
    done = subprocess.run(
        ["cargo", "metadata", "--offline", "--format-version", "1", "--manifest-path", str(manifest)],
        capture_output=True,
        text=True,
        cwd=pathlib.Path(manifest).parent,
    )
    if done.returncode != 0:
        raise Unreadable(f"{manifest}: cargo metadata: {done.stderr.strip()}")
    try:
        metadata = json.loads(done.stdout)
    except json.JSONDecodeError as e:
        raise Unreadable(f"{manifest}: cargo metadata wrote no JSON: {e}") from e
    used = {node["id"] for node in metadata["resolve"]["nodes"]}
    roots = []
    for package in metadata["packages"]:
        if package["id"] not in used:
            continue
        for target in package["targets"]:
            if set(target["kind"]) & {"lib", "rlib", "cdylib", "dylib", "staticlib"}:
                roots.append((target["name"].replace("-", "_"), pathlib.Path(target["src_path"]).parent))
                break
    return roots


def toolchain_roots(manifest, image):
    """The source of core, with its core_arch, of alloc, std and std_detect,
    from the rust-src of the toolchain that builds `manifest`, with that
    toolchain's sysroot and commit. The library's bytes, `image`, must spell
    the commit, as the paths in its panics do, so the source is its own."""
    folder = pathlib.Path(manifest).parent
    try:
        sysroot = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True, check=True, cwd=folder)
        version = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True, cwd=folder)
    except (OSError, subprocess.CalledProcessError) as e:
        raise Unreadable(f"rustc in {folder}: {e}") from e
    commit = re.search(r"^commit-hash: ([0-9a-f]{40})$", version.stdout, re.M)
    if commit is None:
        raise Unreadable(f"rustc in {folder} names no commit")
    commit = commit.group(1)
    if f"rustc/{commit}".encode() not in image and f"rustc\\{commit}".encode() not in image:
        raise Unreadable(f"the library was not built by the rustc in {folder}, commit {commit[:9]}, so its rust-src is not the library's source")
    root = pathlib.Path(sysroot.stdout.strip())
    library = root / "lib" / "rustlib" / "src" / "rust" / "library"
    if not (library / "core").is_dir():
        raise Unreadable(f"{root}: no rust-src; rustup component add rust-src for this toolchain")
    roots = [
        ("core", library / "core" / "src", ()),
        ("core", library / "stdarch" / "crates" / "core_arch" / "src", ("core_arch",)),
        ("alloc", library / "alloc" / "src", ()),
        ("std", library / "std" / "src", ()),
        ("std_detect", library / "std_detect" / "src", ()),
    ]
    return roots, root, commit


class Kernels:
    """The functions picked at run time, by their own name, each as the names a
    symbol of it holds."""

    def __init__(self, kernels):
        self.by_name = collections.defaultdict(list)
        for kernel in kernels:
            self.by_name[kernel[-1]].append(kernel)
        self.count = len(kernels)

    def holds(self, name):
        """Whether the symbol `name` is of one of the kernels: whether it holds
        each name of one of them. A mangled Rust name spells a name as its
        length and then it; a procedure record's name is the path itself."""
        if name.startswith((b"_R", b"_ZN")):
            for found in re.finditer(rb"(?=([1-9][0-9]*)_?([A-Za-z_][A-Za-z0-9_]*))", name):
                length, word = int(found.group(1)), found.group(2)
                if len(word) >= length:
                    for kernel in self.by_name.get(word[:length].decode(), ()):
                        if all(identifier(part) in name for part in kernel):
                            return True
            return False
        words = set(re.findall(rb"[A-Za-z_][A-Za-z0-9_]*", name))
        for word in words:
            for kernel in self.by_name.get(word.decode(), ()):
                if all(part.encode() in words for part in kernel):
                    return True
        return False


def kernels_for(manifest, image):
    """The kernels of every crate the library's build takes in, named from
    their source, and a line saying where that source was read."""
    roots = [(crate, root, (), crate.encode() in OWN_CRATES) for crate, root in crate_roots(manifest)]
    toolchain, sysroot, commit = toolchain_roots(manifest, image)
    roots += [(crate, root, prefix, False) for crate, root, prefix in toolchain]
    found = set()
    for crate, root, prefix, strict in roots:
        found |= kernels_in(crate, root, prefix, strict)
    if not any(kernel[0].encode() in OWN_CRATES for kernel in found):
        raise Unreadable(f"{manifest}: no function of trex marked #[target_feature] in its build's source")
    told = f"kernels named from the source of {len(roots) - len(toolchain)} crates in the build of {manifest} and from the rust-src of {sysroot}, rustc {commit[:9]}"
    kernels = Kernels(found)
    kernels.crates = {crate.encode() for crate, _, _, _ in roots}
    return kernels, told


def image_of(library):
    """The library's image base, its sections in order, each its virtual
    address, its size and where its bytes start in the file, and the GUID, age
    and file name of the PDB its debug directory names."""
    try:
        data = pathlib.Path(library).read_bytes()
    except OSError as e:
        raise Unreadable(f"{library}: {e}") from e
    if data[:2] != b"MZ":
        raise Unreadable(f"{library}: no PE image")
    (pe,) = struct.unpack_from("<I", data, 0x3C)
    if data[pe:pe + 4] != b"PE\0\0":
        raise Unreadable(f"{library}: no PE image")
    sections_count, optional_size = struct.unpack_from("<2xH12xH", data, pe + 4)
    optional = pe + 24
    if struct.unpack_from("<H", data, optional)[0] != 0x20B:
        raise Unreadable(f"{library}: not a PE32+ image")
    (base,) = struct.unpack_from("<Q", data, optional + 24)
    debug_rva, debug_size = struct.unpack_from("<II", data, optional + 112 + 6 * 8)
    sections = []
    for k in range(sections_count):
        at = optional + optional_size + 40 * k
        virtual_size, virtual_address, raw_size, raw_at = struct.unpack_from("<IIII", data, at + 8)
        sections.append((virtual_address, max(virtual_size, raw_size), raw_at))
    for virtual_address, size, raw_at in sections:
        if virtual_address <= debug_rva < virtual_address + size:
            first = raw_at + debug_rva - virtual_address
            break
    else:
        raise Unreadable(f"{library}: no debug directory, so no PDB to read its functions from")
    for at in range(first, first + debug_size, 28):
        kind, _size, _rva, pointer = struct.unpack_from("<12xIIII", data, at)
        if kind == 2 and data[pointer:pointer + 4] == b"RSDS":
            guid = data[pointer + 4:pointer + 20]
            (age,) = struct.unpack_from("<I", data, pointer + 20)
            name = data[pointer + 24:data.index(b"\0", pointer + 24)].decode("utf-8", "replace")
            return base, sections, guid, age, name
    raise Unreadable(f"{library}: its debug directory names no PDB")


def streams_of(path):
    """The streams of the PDB at `path`, each as its bytes."""
    try:
        data = pathlib.Path(path).read_bytes()
    except OSError as e:
        raise Unreadable(f"{path}: {e}") from e
    if not data.startswith(MSF_MAGIC):
        raise Unreadable(f"{path}: not a PDB")
    block, _free, _count, directory_bytes, _unused, map_block = struct.unpack_from("<6I", data, len(MSF_MAGIC))
    blocks = (directory_bytes + block - 1) // block
    directory_blocks = struct.unpack_from(f"<{blocks}I", data, map_block * block)
    directory = b"".join(data[b * block:(b + 1) * block] for b in directory_blocks)[:directory_bytes]
    (count,) = struct.unpack_from("<I", directory, 0)
    sizes = struct.unpack_from(f"<{count}I", directory, 4)
    at = 4 + 4 * count
    streams = []
    for size in sizes:
        if size == 0xFFFFFFFF:
            streams.append(b"")
            continue
        used = (size + block - 1) // block
        stream_blocks = struct.unpack_from(f"<{used}I", directory, at)
        at += 4 * used
        streams.append(b"".join(data[b * block:(b + 1) * block] for b in stream_blocks)[:size])
    return streams


def records(stream, start):
    """The symbol records of `stream` from `start` on, each as its kind and body."""
    at = start
    while at + 4 <= len(stream):
        length, kind = struct.unpack_from("<HH", stream, at)
        if length < 2:
            return
        yield kind, stream[at + 4:at + 2 + length]
        at += 2 + length


class Functions:
    """The functions of a library as its PDB names them: each procedure record
    with its start and length, and each public symbol, whose code runs to the
    next symbol's start, by their starts relative to the image base; and the
    pieces of its code the link took from each object, each with the library
    the object came from."""

    def __init__(self, procedures, publics, pieces=()):
        found = {start: (None, name) for start, name in publics.items()}
        found.update(procedures)
        self.starts = sorted(found)
        self.entries = [found[s] for s in self.starts]
        self.pieces = sorted(pieces)
        self.piece_starts = [start for start, _end, _library in self.pieces]

    def library_at(self, rva):
        """The library the object holding the byte at `rva` came from, as the
        link names it, or None where no piece holds it or the object came from
        no library."""
        k = bisect.bisect_right(self.piece_starts, rva) - 1
        if k < 0:
            return None
        _start, end, library = self.pieces[k]
        if rva >= end:
            return None
        return library or None

    def in_c_runtime(self, rva):
        """Whether the byte at `rva` is code the link took from one of the C
        runtime's libraries."""
        library = self.library_at(rva)
        return library is not None and library.replace(b"/", b"\\").rsplit(b"\\", 1)[-1].lower() in C_RUNTIME

    def __len__(self):
        return len(self.starts)

    def name_at(self, rva):
        """The name of the function holding the byte at `rva`, or None where no
        symbol holds it: before the first, or past a procedure's end."""
        k = bisect.bisect_right(self.starts, rva) - 1
        if k < 0:
            return None
        end, name = self.entries[k]
        if end is not None and rva >= end:
            return None
        return name


def functions_of(pdb, guid, age, sections):
    """The functions of the library whose sections `image_of` gives, from its
    PDB, which must be from the link that wrote the library whose GUID and age
    are given."""
    streams = streams_of(pdb)
    if len(streams) < 4:
        raise Unreadable(f"{pdb}: too few streams for a PDB")
    _version, _signature, pdb_age = struct.unpack_from("<III", streams[1], 0)
    if streams[1][12:28] != guid or pdb_age != age:
        raise Unreadable(f"{pdb}: not the PDB of this library's link (its GUID or age differs)")
    dbi = streams[3]
    (_signature, _version, _age, _globals, _build, _publics, _dll, record_stream, _rbld, module_bytes) = struct.unpack_from(
        "<iIIHHHHHHi", dbi, 0
    )
    (contribution_bytes,) = struct.unpack_from("<i", dbi, 28)

    def rva(segment, offset):
        return sections[segment - 1][0] + offset if 1 <= segment <= len(sections) else None

    publics = {}
    for kind, body in records(streams[record_stream], 0):
        if kind == S_PUB32:
            _flags, offset, segment = struct.unpack_from("<IIH", body, 0)
            start = rva(segment, offset)
            if start is not None:
                publics.setdefault(start, body[10:body.index(b"\0", 10)])
    # Each module's record holds its object's name and then the library the
    # object came from, the object's own name again where it came from none.
    libraries = []
    procedures = {}
    at = 64
    while at < 64 + module_bytes:
        stream, size = struct.unpack_from("<HI", dbi, at + 34)
        name_end = dbi.index(b"\0", at + 64)
        library_end = dbi.index(b"\0", name_end + 1)
        libraries.append(dbi[name_end + 1:library_end])
        at = (library_end + 1 + 3) & ~3
        if stream == 0xFFFF or size == 0:
            continue
        for kind, body in records(streams[stream][:size], 4):
            if kind in PROCEDURES:
                (length,) = struct.unpack_from("<I", body, 12)
                offset, segment = struct.unpack_from("<IH", body, 28)
                start = rva(segment, offset)
                if start is not None:
                    procedures.setdefault(start, (start + length, body[35:body.index(b"\0", 35)]))
    # The section contributions follow the modules: each piece of a section the
    # link took from one module's object, by its section, offset, size and the
    # module's index, 16 bytes into the entry.
    pieces = []
    begin = 64 + module_bytes
    if contribution_bytes >= 4:
        (contributions_version,) = struct.unpack_from("<I", dbi, begin)
        width = 32 if contributions_version == SECTION_CONTRIBUTIONS_V2 else 28
        for entry in range(begin + 4, begin + contribution_bytes - width + 1, width):
            segment, _padding, offset, length = struct.unpack_from("<HHii", dbi, entry)
            (module,) = struct.unpack_from("<H", dbi, entry + 16)
            start = rva(segment, offset)
            if start is not None and length > 0 and module < len(libraries):
                pieces.append((start, start + length, libraries[module]))
    if not any(crate_of(name) in OWN_CRATES for _, name in procedures.values()):
        raise Unreadable(
            f"{pdb}: no procedure record of trex's functions in it, so the functions a public symbol does not "
            "name cannot be told apart; build the library with line tables "
            "(CARGO_PROFILE_RELEASE_DEBUG=line-tables-only)"
        )
    return Functions(procedures, publics, pieces)


def pdbs_for(library, pdb_name):
    """Where the PDB named `pdb_name` may be for `library`: beside it, and in a
    folder one or two below each target folder above it, where a copy of the
    library in a package keeps the build it came from."""
    name = pathlib.PureWindowsPath(pdb_name).name
    here = pathlib.Path(library).resolve()
    found = [here.with_name(name)]
    for above in here.parents:
        if above.name == "target":
            found += sorted(above.glob(f"*/{name}")) + sorted(above.glob(f"*/*/{name}"))
    return found


def crate_of(name):
    """The crate a symbol's function is in, or None for one no Rust crate
    names: the first crate root of a v0 symbol, the first identifier of a
    legacy one, and the first part of a procedure record's path."""
    if name.startswith(b"_R"):
        root = CRATE_ROOT.search(name)
        return name[root.end():root.end() + int(root.group(1))] if root else None
    if name.startswith(b"_ZN"):
        first = re.match(rb"_ZN([1-9][0-9]*)", name)
        return name[first.end():first.end() + int(first.group(1))] if first else None
    if b"::" in name:
        return name.split(b"::", 1)[0]
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("library")
    parser.add_argument("--pdb", default="")
    parser.add_argument("--manifest", default="")
    parser.add_argument("--objdump", default="")
    args = parser.parse_args()
    objdump = objdump_of(args.objdump)
    if not objdump:
        print("no llvm-objdump found: rustup component add llvm-tools, or name one with --objdump", file=sys.stderr)
        return 2
    headers = subprocess.run([objdump, "-f", args.library], capture_output=True, text=True)
    if headers.returncode != 0:
        print(f"{args.library}: {headers.stderr.strip()}", file=sys.stderr)
        return 2
    if "x86-64" not in headers.stdout and "x86_64" not in headers.stdout:
        print(f"{args.library}: not x86-64 code, so there is no x86-64 baseline to hold it to")
        return 0
    try:
        base, sections, guid, age, pdb_name = image_of(args.library)
        if args.pdb:
            pdb = pathlib.Path(args.pdb)
            functions = functions_of(pdb, guid, age, sections)
        else:
            refused = []
            for pdb in pdbs_for(args.library, pdb_name):
                if pdb.is_file():
                    try:
                        functions = functions_of(pdb, guid, age, sections)
                        break
                    except Unreadable as e:
                        refused.append(str(e))
            else:
                raise Unreadable(
                    "\n".join(refused)
                    or f"{args.library}: no PDB of its link, {pdb_name}, beside it or in a target folder above it; "
                    "name it with --pdb"
                )
        manifest = pathlib.Path(args.manifest) if args.manifest else manifest_for(args.library)
        try:
            image = pathlib.Path(args.library).read_bytes()
        except OSError as e:
            raise Unreadable(f"{args.library}: {e}") from e
        kernels, told = kernels_for(manifest, image)
    except Unreadable as e:
        print(e, file=sys.stderr)
        return 2
    if not len(functions):
        print(f"{pdb}: no code symbol in it", file=sys.stderr)
        return 2
    kernel_of = {}
    total = 0
    outside = collections.Counter()
    by_function = collections.Counter()
    in_kernels = collections.Counter()
    in_runtime = collections.Counter()
    with subprocess.Popen([objdump, "-d", "--no-show-raw-insn", "-M", "intel", args.library], stdout=subprocess.PIPE) as reading:
        for line in reading.stdout:
            found = INSTRUCTION.match(line)
            if found is None:
                continue
            total += 1
            name = found.group(2)
            kinds = []
            if name in V2:
                kinds.append("x86-64-v2")
            if name in BMI2:
                kinds.append("BMI2")
            if b"zmm" in line:
                kinds.append("512-bit")
            if name.startswith(b"v") and name not in NOT_AVX:
                kinds.append("AVX")
            if not kinds:
                continue
            at = int(found.group(1), 16) - base
            symbol = functions.name_at(at)
            if symbol is None:
                symbol = b"(code no symbol holds)"
                kernel_of[symbol] = (False, None)
            if symbol not in kernel_of:
                kernel_of[symbol] = (kernels.holds(symbol), crate_of(symbol))
            kernel, crate = kernel_of[symbol]
            if kernel:
                in_kernels[crate or b"(no crate)"] += 1
            elif crate is None and functions.in_c_runtime(at):
                in_runtime[symbol] += 1
            else:
                outside.update(kinds)
                by_function[symbol] += 1
    if reading.returncode != 0 or total == 0:
        print(f"{args.library}: llvm-objdump read no instruction from it", file=sys.stderr)
        return 2
    held = sum(by_function.values())
    within = ", ".join(f"{count} in {crate.decode('utf-8', 'replace')}'s" for crate, count in in_kernels.most_common())
    runtime = sum(in_runtime.values())
    print(told)
    print(
        f"{args.library}: {total} instructions; past the x86-64 baseline, {sum(in_kernels.values())} in the kernels "
        f"picked at run time ({within or 'none'}), {runtime} in the C runtime's functions, which pick their paths at "
        f"run time, and {held} outside them ({', '.join(f'{n} {k}' for k, n in sorted(outside.items())) or 'none'})"
    )
    if runtime:
        most = ", ".join(f"{count} in {symbol.decode('utf-8', 'replace')}" for symbol, count in in_runtime.most_common(5))
        print(f"  in the C runtime: {most}, over {len(in_runtime)} of its functions")
    if held:
        for symbol, count in by_function.most_common(10):
            print(f"  {count} in {symbol.decode('utf-8', 'replace')}")
        unread = sorted({crate_of(s) for s in by_function} - kernels.crates - {None})
        if unread:
            print(f"  crates whose source was not read, so none of their kernels is named: {b', '.join(unread).decode('utf-8', 'replace')}")
        print("not baseline code: code other than the kernels picked at run time uses what a newer CPU adds")
        return 1
    print("baseline code: what is past the x86-64 baseline is in the kernels and the C runtime's functions picked at run time alone")
    return 0


if __name__ == "__main__":
    sys.exit(main())

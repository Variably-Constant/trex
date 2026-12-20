"""Holds tools/baseline_instructions.py against a library built for the x86-64
baseline, which it must pass, and against four copies of that library, each
with one instruction of one function written over by an AVX instruction of the
same length (`vpxor xmm0, xmm0, xmm0`): in a function of trex that is no
kernel, which it must fail, naming that function; in a function of one of the
crates trex takes in that is no kernel, which it must fail the same way; in
one of trex's kernels picked at run time, which it must pass; and in one of
the C runtime's functions, which pick their paths at run time, which it must
pass too.

The library's PDB has to hold a procedure record for each function, as a build
with line tables writes it; the copies are written to a folder of their own,
each with the PDB beside it, and the check is handed the manifest of the
library's build, since a copy is in no target folder.

Usage: python tools/test_baseline_instructions.py library [--pdb file]
       [--manifest file] [--objdump path]

Exit status: 0 where the check answers all four as it must, 1 where it does
not, 2 where the library, its PDB or the source could not be read.
"""
import argparse
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import baseline_instructions as check  # noqa: E402

CHECK = HERE / "baseline_instructions.py"
VPXOR = bytes.fromhex("c5f9efc0")
RAW = re.compile(rb"^\s*([0-9a-f]+):\s+((?:[0-9a-f]{2} )+)")
TOOLCHAIN_CRATES = {b"core", b"alloc", b"std", b"std_detect"}


def run_check(library, pdb, manifest, objdump):
    """The check's exit code and output over `library`."""
    command = [sys.executable, "-I", str(CHECK), str(library), "--manifest", str(manifest)]
    if pdb:
        command += ["--pdb", str(pdb)]
    if objdump:
        command += ["--objdump", objdump]
    done = subprocess.run(command, capture_output=True, text=True)
    return done.returncode, done.stdout + done.stderr


def four_byte_instruction(objdump, library, base, start, end):
    """The image-relative address of the first instruction of four bytes in
    `[start, end)`, or None where there is none."""
    listing = subprocess.run(
        [objdump, "-d", "-M", "intel", f"--start-address={base + start:#x}", f"--stop-address={base + end:#x}", str(library)],
        capture_output=True,
    )
    if listing.returncode != 0:
        raise check.Unreadable(f"{library}: {listing.stderr.decode(errors='replace').strip()}")
    for line in listing.stdout.splitlines():
        found = RAW.match(line)
        if found and len(found.group(2).split()) == 4:
            return int(found.group(1), 16) - base
    return None


def written_over(library, pdb_path, sections, rva, folder):
    """A copy of `library` in `folder`, with its PDB beside it, whose four bytes
    at `rva` are the AVX instruction."""
    folder.mkdir()
    copy = folder / pathlib.Path(library).name
    shutil.copyfile(library, copy)
    shutil.copyfile(pdb_path, folder / pathlib.Path(pdb_path).name)
    for virtual_address, size, raw_at in sections:
        if virtual_address <= rva < virtual_address + size:
            with open(copy, "r+b") as image:
                image.seek(raw_at + rva - virtual_address)
                image.write(VPXOR)
            return copy
    raise check.Unreadable(f"{library}: no section holds {rva:#x}")


def where_of(name, start, kernels, functions):
    """Which of the test's places the function `name`, which starts at `start`,
    is: a kernel of trex, a function of trex that is no kernel, one of a crate
    trex takes in that is no kernel, one of the C runtime's, or none of them."""
    crate = check.crate_of(name)
    kernel = kernels.holds(name)
    if crate in check.OWN_CRATES:
        return "kernel" if kernel else "trex"
    if crate is not None and crate not in TOOLCHAIN_CRATES and not kernel:
        return "dependency"
    if crate is None and functions.in_c_runtime(start):
        return "runtime"
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("library")
    parser.add_argument("--pdb", default="")
    parser.add_argument("--manifest", default="")
    parser.add_argument("--objdump", default="")
    args = parser.parse_args()
    objdump = check.objdump_of(args.objdump)
    if not objdump:
        print("no llvm-objdump found: rustup component add llvm-tools, or name one with --objdump", file=sys.stderr)
        return 2
    try:
        base, sections, guid, age, pdb_name = check.image_of(args.library)
        candidates = [pathlib.Path(args.pdb)] if args.pdb else [p for p in check.pdbs_for(args.library, pdb_name) if p.is_file()]
        refused = []
        for pdb_path in candidates:
            try:
                functions = check.functions_of(pdb_path, guid, age, sections)
                break
            except check.Unreadable as e:
                refused.append(str(e))
        else:
            raise check.Unreadable("\n".join(refused) or f"{args.library}: no PDB of its link, {pdb_name}, found; name it with --pdb")
        manifest = pathlib.Path(args.manifest) if args.manifest else check.manifest_for(args.library)
        kernels, _told = check.kernels_for(manifest, pathlib.Path(args.library).read_bytes())
        chosen = {}
        for k, (start, (end, name)) in enumerate(zip(functions.starts, functions.entries)):
            where = where_of(name, start, kernels, functions)
            if where is None or where in chosen:
                continue
            # The C runtime's functions are often named by a public symbol
            # alone, whose code runs to the next symbol's start.
            if end is None:
                if where != "runtime" or k + 1 == len(functions.starts):
                    continue
                end = functions.starts[k + 1]
            rva = four_byte_instruction(objdump, args.library, base, start, end)
            if rva is not None:
                chosen[where] = (name, rva)
            if len(chosen) == 4:
                break
        if len(chosen) < 4:
            raise check.Unreadable(
                f"{pdb_path}: found {sorted(chosen)} of a kernel of trex, a function of trex that is no kernel, one of "
                "another crate that is no kernel and one of the C runtime's, each with an instruction of four bytes; was "
                "the library built with line tables and the C runtime linked in?"
            )
    except (check.Unreadable, OSError) as e:
        print(e, file=sys.stderr)
        return 2
    failures = []
    code, said = run_check(args.library, args.pdb, manifest, args.objdump)
    print(f"the library as built: the check ends with {code}")
    if code != 0:
        failures.append(f"the library as built did not pass:\n{said}")
    with tempfile.TemporaryDirectory() as scratch:
        for where in ("trex", "dependency", "kernel", "runtime"):
            name, rva = chosen[where]
            copy = written_over(args.library, pdb_path, sections, rva, pathlib.Path(scratch) / where)
            code, said = run_check(copy, "", manifest, args.objdump)
            shown = name.decode("utf-8", "replace")
            print(f"an AVX instruction written at {rva:#x} in {shown}: the check ends with {code}")
            if where in ("trex", "dependency") and (code != 1 or shown not in said):
                failures.append(f"an AVX instruction in {shown}, no kernel, did not fail naming it:\n{said}")
            if where == "kernel" and code != 0:
                failures.append(f"an AVX instruction in the kernel {shown} did not pass:\n{said}")
            if where == "runtime" and code != 0:
                failures.append(f"an AVX instruction in the C runtime's {shown} did not pass:\n{said}")
    if failures:
        print("\n".join(failures))
        return 1
    print(
        "the check passed the library as built, failed it with an AVX instruction outside the kernels in trex and in "
        "a crate it takes in, and passed it with one inside a kernel and one in the C runtime"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())

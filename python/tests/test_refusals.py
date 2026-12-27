"""What stops a reading, raised on Python's surface by its kind: OSError for a
spill store the system refused, MemoryError for memory it refused, and
ValueError for a setting the reading does not take, each with the reading's
words. Each case runs in a child process of its own, so a setting or a
memory bound reaches that process alone."""

import json
import os
import subprocess
import sys
import textwrap
from pathlib import Path

import pytest

import trex

# The folder that holds the trex package these tests import, for the child.
PACKAGE_ROOT = Path(trex.__file__).resolve().parent.parent

# What every child runs: a token listing of the bytes it is given, printing
# the exception's type and words, or that none was raised.
LISTING = textwrap.dedent(
    """
    import json

    import trex


    def report(data):
        try:
            trex.tokens(data)
        except Exception as e:
            print(json.dumps({"type": type(e).__name__, "words": str(e)}))
        else:
            print(json.dumps({"type": None, "words": ""}))
    """
)

# A bound on the memory the child may use, `more` bytes past what it uses
# when it is set: the memory it commits, through a job object, on Windows,
# and its address space, through RLIMIT_AS, on Linux.
BOUND = textwrap.dedent(
    """
    import ctypes
    import sys


    def bound(more):
        if sys.platform == "win32":
            from ctypes import wintypes

            class Basic(ctypes.Structure):
                _fields_ = [
                    ("PerProcessUserTimeLimit", ctypes.c_longlong),
                    ("PerJobUserTimeLimit", ctypes.c_longlong),
                    ("LimitFlags", wintypes.DWORD),
                    ("MinimumWorkingSetSize", ctypes.c_size_t),
                    ("MaximumWorkingSetSize", ctypes.c_size_t),
                    ("ActiveProcessLimit", wintypes.DWORD),
                    ("Affinity", ctypes.c_size_t),
                    ("PriorityClass", wintypes.DWORD),
                    ("SchedulingClass", wintypes.DWORD),
                ]

            class Counters(ctypes.Structure):
                _fields_ = [(name, ctypes.c_ulonglong) for name in ("Reads", "Writes", "Others", "ReadBytes", "WriteBytes", "OtherBytes")]

            class Extended(ctypes.Structure):
                _fields_ = [
                    ("BasicLimitInformation", Basic),
                    ("IoInfo", Counters),
                    ("ProcessMemoryLimit", ctypes.c_size_t),
                    ("JobMemoryLimit", ctypes.c_size_t),
                    ("PeakProcessMemoryUsed", ctypes.c_size_t),
                    ("PeakJobMemoryUsed", ctypes.c_size_t),
                ]

            class Memory(ctypes.Structure):
                _fields_ = [("cb", wintypes.DWORD), ("PageFaultCount", wintypes.DWORD)] + [
                    (name, ctypes.c_size_t)
                    for name in (
                        "PeakWorkingSetSize",
                        "WorkingSetSize",
                        "QuotaPeakPagedPoolUsage",
                        "QuotaPagedPoolUsage",
                        "QuotaPeakNonPagedPoolUsage",
                        "QuotaNonPagedPoolUsage",
                        "PagefileUsage",
                        "PeakPagefileUsage",
                        "PrivateUsage",
                    )
                ]

            kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
            kernel32.CreateJobObjectW.restype = wintypes.HANDLE
            kernel32.GetCurrentProcess.restype = wintypes.HANDLE
            me = wintypes.HANDLE(kernel32.GetCurrentProcess())
            held = Memory()
            held.cb = ctypes.sizeof(held)
            if not kernel32.K32GetProcessMemoryInfo(me, ctypes.byref(held), held.cb):
                raise ctypes.WinError(ctypes.get_last_error())
            job = kernel32.CreateJobObjectW(None, None)
            if not job:
                raise ctypes.WinError(ctypes.get_last_error())
            limits = Extended()
            limits.BasicLimitInformation.LimitFlags = 0x100
            limits.ProcessMemoryLimit = held.PrivateUsage + more
            if not kernel32.SetInformationJobObject(wintypes.HANDLE(job), 9, ctypes.byref(limits), ctypes.sizeof(limits)):
                raise ctypes.WinError(ctypes.get_last_error())
            if not kernel32.AssignProcessToJobObject(wintypes.HANDLE(job), me):
                raise ctypes.WinError(ctypes.get_last_error())
        else:
            import resource

            with open("/proc/self/statm", encoding="ascii") as statm:
                held = int(statm.read().split()[0]) * resource.getpagesize()
            resource.setrlimit(resource.RLIMIT_AS, (held + more, held + more))
    """
)


def run_child(tmp_path, body, settings):
    """What the child running `body` after the listing and the bound reports,
    with `settings` added to its environment."""
    script = tmp_path / "child.py"
    script.write_text(LISTING + BOUND + textwrap.dedent(body), encoding="utf-8")
    env = dict(os.environ)
    env.update(settings)
    env["PYTHONPATH"] = str(PACKAGE_ROOT)
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    done = subprocess.run([sys.executable, str(script)], env=env, capture_output=True, text=True, timeout=600, check=False)
    assert done.returncode == 0, done.stderr
    return json.loads(done.stdout.strip().splitlines()[-1])


def test_a_spill_store_the_system_refuses_raises_oserror(tmp_path):
    missing = tmp_path / "missing"
    found = run_child(tmp_path, "report(b'{\"a\": [1, 2], \"b\": \"x\"}')\n", {"TREX_SPILL": "always", "TREX_SPILL_DIR": str(missing)})
    assert found["type"] == "OSError", found
    assert "the system refused the spill store at " + str(missing) in found["words"], found
    assert found["words"].startswith("no way through the lens expression reads this input: "), found
    assert not missing.exists()


def test_a_setting_the_reading_does_not_take_raises_valueerror(tmp_path):
    found = run_child(tmp_path, "report(b'plain words')\n", {"TREX_SPILL": "sometimes"})
    assert found["type"] == "ValueError", found
    assert "TREX_SPILL is sometimes, and the one value it takes is always" in found["words"], found


@pytest.mark.parametrize(
    ("name", "value", "words"),
    [
        ("TREX_CPU_MAX", "fast", 'TREX_CPU_MAX is "fast"; it takes scalar'),
        ("TREX_LATTICE_MEMORY", "lots", 'TREX_LATTICE_MEMORY: "lots" is not a size; it takes a size such as 2GB'),
        ("TREX_PARALLEL_LEX_THRESHOLD", "big", 'TREX_PARALLEL_LEX_THRESHOLD is "big"; it takes a number of bytes'),
    ],
)
def test_a_wrong_variable_raises_valueerror_at_the_import(name, value, words, tmp_path):
    body = "try:\n    import trex\nexcept ValueError as e:\n    print(e)\n"
    env = dict(os.environ)
    env.update({"PYTHONPATH": str(PACKAGE_ROOT), "PYTHONDONTWRITEBYTECODE": "1", name: value})
    # Python looks for a module in the working folder before PYTHONPATH.
    done = subprocess.run([sys.executable, "-c", body], cwd=tmp_path, env=env, capture_output=True, text=True, timeout=600, check=False)
    assert done.returncode == 0, done.stderr
    assert done.stdout.startswith(words), done
    assert done.stderr == "", done


def test_the_module_says_what_it_is():
    assert trex.__doc__.startswith("TREX (Token Regular EXpression) searches text")


@pytest.mark.skipif(sys.platform not in ("win32", "linux"), reason="the child bounds its memory by a job object on Windows and by RLIMIT_AS on Linux; macOS does not hold a process to RLIMIT_AS, and other systems have neither")
def test_memory_the_system_refuses_raises_memoryerror(tmp_path):
    # A gigabyte of zero bytes in a megabyte of gzip, read under a bound of
    # 512 MB past what the child uses when the bound is set.
    body = """
        import zlib

        packer = zlib.compressobj(9, zlib.DEFLATED, 31)
        block = bytes(1 << 20)
        data = b"".join([packer.compress(block) for _ in range(1024)] + [packer.flush()])
        bound(512 << 20)
        report(data)
    """
    found = run_child(tmp_path, body, {})
    assert found["type"] == "MemoryError", found
    assert "the system refused " in found["words"], found
    assert "bytes of memory" in found["words"], found

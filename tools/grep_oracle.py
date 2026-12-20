"""Dump what GNU grep prints for each case, for tests/grep_oracle.rs.

Each case is a command line over a folder of small files, run through GNU grep
under a UTF-8 locale, and the test runs the same line through `trex grep` and
holds the standard output and the exit status to these, byte for byte. The
files are written beside the table, so the test needs neither grep nor Python.

A case whose input holds a NUL or a byte that is not UTF-8 runs through GNU
grep 3.12, which trex grep follows for a binary file: 3.12 turns a file binary
at the 96 KiB read a NUL comes in, rounded up to whole pages, and says so on
the standard error, where 3.0 says so on the standard output. Under -z a NUL
ends a line and makes no file binary, so there only a byte that is not UTF-8
sends a case to 3.12. This script builds 3.12 once under the corpus from its
source, pinned by its SHA-256. Every other case runs through the host's grep,
Git for Windows' 3.0 here.

A pattern goes to grep in a file, by -f: Git's grep on Windows is a Cygwin
program, whose runtime expands braces and globs in a native caller's arguments.
The test gives it by -e, and both read it as one line of patterns.

What the owner's rulings make differ is left out, and each is named here so its
absence reads as a decision:

- A walk with no -r skips hidden and ignored files. Grep has no such walk, so
  every case that reads a directory passes -r, which reads everything.
- A file opening with a UTF-16 or UTF-32 mark is decoded. Grep finds nothing in
  one, so no such file is here.
- -E and -G after one another: the last wins here, and grep 3.0 refuses them.
- `-P` is a raw search, so no case takes it: grep -P is PCRE, and the two are
  different syntaxes by design.
- A line is its own bytes. Git's grep drops a carriage return before a line's
  end on Windows, and -U stops it, so the cases over a CRLF file pass -U.

What grep 3.0 does wrongly by its own account is left out too:

- -w takes a character past ASCII before a match as no word character, where
  its \\w takes the same character as one.
- A reference in a second pattern: -e '(a)\\1' -e '(b)\\1' finds nothing.
- An invalid --color value prints its help and exits 0, where every other
  invalid value is an error; here it is an error too.

--no-ignore-case is newer than grep 3.0, which refuses it, and it has a test of
its own in tests/cli_grep.rs.

A case's walk order is the file system's for grep and path order here, so its
lines are compared sorted.

Lines are tab-separated: the flags joined by NUL in hex or - where there are
none, the pattern's bytes in hex or - where the flags hold it, the standard
input's in hex or - where none is piped, 1 where the lines compare sorted, the
exit status, the standard output in hex.

    python tools/grep_oracle.py              # target/corpus/oracle/grep-3.12/
    python tools/grep_oracle.py --dir PATH   # a corpus elsewhere
"""

from __future__ import annotations

import argparse
import hashlib
import io
import os
import shutil
import subprocess
import sys
import tarfile
import urllib.request
from pathlib import Path

GIT_GREP = r"C:\Program Files\Git\usr\bin\grep.exe"
GIT_SH = r"C:\Program Files\Git\usr\bin\sh.exe"

# GNU grep 3.12's source, pinned by the SHA-256 its release announcement gives.
GREP_312 = {
    "url": "https://ftp.gnu.org/gnu/grep/grep-3.12.tar.gz",
    "sha256": "badda546dfc4b9d97e992e2c35f3b5c7f20522ffcbe2f01ba1e9cdcbe7644cdc",
}

# A Windows build's manifest: the process's code page is UTF-8, so the C
# runtime's locale is UTF-8 and grep reads a stray byte as an encoding error.
UTF8_MANIFEST = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly manifestVersion="1.0" xmlns="urn:schemas-microsoft-com:asm.v1">
  <assemblyIdentity type="win32" name="GNU.grep" version="3.12.0.0"/>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage>
    </windowsSettings>
  </application>
</assembly>
"""


def numbered(count: int, every: int) -> bytes:
    """Lines of text, the word needle in each `every`th."""
    lines = [f"line {k}{' needle' if k % every == 0 else ''}\n" for k in range(1, count + 1)]
    return "".join(lines).encode()


EDGE_LINES = [
    "a", "b", "ab", "aa", "aab", "abab", "*", "*a", "+", "+a", "?", "?a", "{", "{1}", "{1}a", "}", "a{", "a{1", "a{1,2",
    "a{x}", "a{,}", "a{,2}", "^", "^a", "a^", "a^b", "$", "$a", "a$", "a$b", "(", ")", "a)", "(a", "()", "|", "a|b",
    "\\", "a\\", "[", "]", "[]", "[a", "a]", "-", "z", "c", "_", "",
]

CLASS_LINES = [
    "caf\u00e9", "\u00e9", "\u00c9", "\u03b1", "\u0663", "_", "a", "A", "7", "\u00a0", " ", "x y", "\u2160", "\u00a1", "\u2014",
    "\u20ac", "!", "\u2003", "\u3000", "\u0085", "\u00e9caf", "x caf", "caf x", "ab", "\u20ac", "\u00e9\u00e9", "a\u00e9b",
    "\u017f", "S", "s", "K", "k", "ss", "SS", "\u2170", "\u00aa", "\u24d0",
]

FILES: dict[str, bytes] = {
    "edges.txt": "\n".join(EDGE_LINES).encode() + b"\n",
    "classes.txt": "\n".join(CLASS_LINES).encode() + b"\n",
    "one.txt": b"a+b\naab\nfoo|bar\nfoo\n(x)\nx\n",
    "two.txt": b"needle one\nother\nneedle two\nneedles\nthe needle.\n",
    "ctx.txt": numbered(30, 7),
    "dense.txt": numbered(12, 2),
    "noeol.txt": b"needle first\nneedle last",
    "empty.txt": b"",
    "blank.txt": b"\n\n\n",
    "crlf.txt": b"needle one\r\nother\r\n",
    "bin.dat": b"needle bin\n\0\xfftail needle\n",
    "late.bin": numbered(6000, 1000) + b"\0needle after\n" + numbered(10, 2),
    # Its NUL is at byte 187,020, in grep 3.12's second read of 96 KiB.
    "deep.bin": numbered(18000, 1000) + b"\0needle after\n" + numbered(10, 2),
    "stray.txt": b"needle good\nneedle \xff bad\nneedle after\n",
    "a-stray.txt": b"a\xffb\na\xc3b\na\xc3\xa9b\n",
    "bom.txt": b"\xef\xbb\xbfneedle bom\nother\n",
    "words.txt": b"foo\nfoobar foo\nbarfoo\nfoo_bar\nfoo-bar\nfoo foo foo\n",
    "cases.txt": b"Needle\nNEEDLE\nneedle\n",
    "refs.txt": b"abab\nabba\nabcabc\naa\nab\n",
    "dir/sub.txt": b"needle sub\nother\n",
    "dir/note.md": b"needle note\n",
    "dir/deep/low.txt": b"needle low\n",
    "dir/.hid/h.txt": b"needle hidden\n",
    "dir/.hidden.txt": b"needle dot\n",
    # Records closed by NULs, for -z.
    "recs.z": b"needle one\0other\0needle two\0needles\0the needle.\0",
    "lines.z": b"a\nb\0b\na\0ab\0x\n\0aa\0\n\n\0",
    "open.z": b"needle first\0needle last",
    "empty.z": b"a\0\0b\0\0",
    "stray.z": b"needle ok\0needle \xff bad\0needle after\0",
    "cr.z": b"foo\r\0bar\0foo\0",
    "ctx.z": numbered(30, 7).replace(b"\n", b"\0"),
}

BASIC = [
    r"*", r"*a", r"\(*a\)", r"\(*\)", r"a\|*b", r"^*", r"^*a", r"\(^*a\)", r"\+", r"\+a", r"\?", r"\?a", r"\(\+a\)", r"a\|\+b", r"^\+a",
    r"\{1\}", r"\{1\}a", r"\(\{1\}a\)", r"a\|\{1\}b", r"^\{1\}a", r"a\{1", r"a\{1,2", r"a\{x\}", r"a\{,\}", r"a\{,2\}", r"a\{2,1\}",
    r"a\{1\}\{2\}", r"a**", r"a*\+", r"a\+*", r"a\?\?", r"a\{1\}*", r"a^", r"a^b", r"\(^a\)", r"a\|^b", r"x^*", r"$a", r"a$b", r"\(a$\)",
    r"a$\|b", r"$", r"^", r"^$", r"\(^\)", r"\($\)", r"\(", r"\)", r"a\)", r"\(a", r"\(\)", r"\(\)a", r"\|", r"a\|", r"\|a", r"\(\|a\)",
    r"\(a\|\)", r"+", r"?", r"|", r"(", r")", r"{", r"}", r"a+", r"a?", r"a|b", r"(a)", r"a{1}", "\\", r"\\", r"\.", r"\*", r"\[", r"\]",
    r"\^", r"\$", r"\/", r"\-", r"\a", r"\d", r"\t", r"\n", r"\e", r"\y", r"\Z", r"\A", r"\z", r"\G", r"\0", r"\10", r"\(a\)\10",
    r"\(a\)\1", r"\(a\)\|\1", r"\(a\1\)", r"\1\(a\)", r"\(a\)\2",
]

EXTENDED = [
    r"*", r"*a", r"(*a)", r"(*)", r"a|*b", r"|*b", r"^*", r"^*a", r"(^*a)", r"+", r"+a", r"?", r"?a", r"(+a)", r"(?a)", r"a|+b", r"^+a",
    r"^?a", r"{1}", r"{1}a", r"({1}a)", r"a|{1}b", r"^{1}a", r"{", r"{a", r"a{", r"a{1", r"a{1,2", r"a{x}", r"a{,}", r"a{,2}", r"{,2}",
    r"{,}", r"a{2,1}", r"a{1}{2}", r"a{0}", r"(a){0}", r"a{0,0}b", r"a**", r"a*+", r"a+*", r"a??", r"a+?", r"a*?", r"a{1}*", r"a{1}+",
    r"a{1}?", r"(a)+?", r"a^", r"a^b", r"(^a)", r"a|^b", r"x^*", r"$a", r"a$b", r"(a$)", r"a$|b", r"$", r"^", r"^$", r"(^)", r"($)", r"$*",
    r"$+", r"($)*a", r"(^)*a", r"(", r")", r"a)", r"(a", r"()", r"()a", r"|", r"a|", r"|a", r"(|a)", r"(a|)", r"()*", r"()+a", r"(())",
    r"((a))", r"a||b", r"(a||b)", r"\(", r"\)", r"\|", r"\+", r"\?", r"\{", r"\}", r"\{1\}", "\\", r"\\", r"\.", r"\*", r"\[", r"\]",
    r"\^", r"\$", r"\-", r"\d", r"\a", r"\e", r"\y", r"\0", r"\10", r"(a)\10", r"\1", r"(a)\1", r"(a)|\1", r"(a)|b\1", r"(a)\2", r"(a\1)",
]

BRACKETS = [
    r"[]", r"[^]", r"[]]", r"[^]]", r"[[]", r"[^[]", r"[a", r"[a-", r"[a-]", r"[-a]", r"[]a]", r"[a]]", r"[]-a]", r"[z-a]", r"[b-a]",
    r"[a-a]", r"[a-c-e]", r"[--a]", r"[+--]", r"[%--]", r"[[:alpha:]-z]", r"[a-[:alpha:]]", r"[[:alpha:]", r"[[:alpha:]-]", r"[[:alpha]",
    r"[[:alpha", r"[[:", r"[[:]", r"[[:]]", r"[:a]", r"[:a:]", r"[:alpha:]", r"[=a=]", r"[.a.]", r"[[=a=]]", r"[[.a.]]", r"[[=ab=]]",
    r"[[.ab.]]", r"[[=", r"[[.", r"[[.a", r"[[=a", r"[[.-.]]", r"[[.].]]", r"[[.a.]-c]", r"[a-[.c.]]", r"[[=a=]-c]", r"[\]", r"[\\]",
    r"[\a]", r"[\]]", r"[a\]", r"[\w]", r"[\d]", r"[^\]", r"[^[:alpha:]]", r"[^a]", r"[^]a]", r"[^-a]", r"[^^]", r"[a^]", r"[$]", r"[.]",
    r"[*]", r"[[:foo:]]",
]

CLASSES = [
    r"\w", r"\W", r"\s", r"\S", r"\bcaf", r"caf\b", r"\Bcaf", r"\<caf", r"caf\>", r"^.$", r"^.{2}$", r"[^a]", r"[[:alpha:]]", r"[[:digit:]]",
    r"[[:alnum:]]", r"[[:upper:]]", r"[[:lower:]]", r"[[:punct:]]", r"[[:space:]]", r"[[:print:]]", r"[[:graph:]]", r"[[:cntrl:]]",
    r"[[:blank:]]", r"[[:xdigit:]]", "\u00e9", "\u00e9+", r"a.b", r"[^x]",
]


def cases() -> list[dict]:
    """Every case, as flags, a pattern, standard input and whether it sorts."""
    out: list[dict] = []

    def case(flags: list[str], pattern: bytes | str | None, stdin: bytes | None = None, sort: bool = False) -> None:
        held = pattern.encode() if isinstance(pattern, str) else pattern
        out.append({"flags": flags, "pattern": held, "stdin": stdin, "sort": sort})

    for pattern in BASIC:
        case(["-n", "edges.txt"], pattern)
    for pattern in EXTENDED:
        case(["-E", "-n", "edges.txt"], pattern)
    for pattern in BRACKETS:
        case(["-n", "edges.txt"], pattern)
        case(["-E", "-n", "edges.txt"], pattern)
    for pattern in CLASSES:
        case(["-E", "-n", "classes.txt"], pattern)
        case(["-E", "-c", "classes.txt"], pattern)
    for pattern in (r"a.b", r"a[^x]b", r"a\Wb", r"a[[:alpha:]]b"):
        case(["-E", "a-stray.txt"], pattern)
        case(["-E", "-a", "a-stray.txt"], pattern)
        case(["-E", "-c", "a-stray.txt"], pattern)

    for flags in (
        [], ["-n"], ["-H"], ["-b"], ["-c"], ["-l"], ["-L"], ["-q"], ["-o"], ["-ob"], ["-on"], ["-v"], ["-vn"], ["-vc"], ["-vl"], ["-vL"],
        ["-vo"], ["-w"], ["-x"], ["-wo"], ["-m1"], ["-m2"], ["-m1", "-c"], ["-m1", "-v"], ["-m0"], ["-T"], ["-Tn"], ["-Tb"], ["-TH"], ["-TnH"],
        ["-Z", "-H"], ["-Z", "-l"], ["-Z", "-c", "-H"], ["-nb"], ["-nH"], ["-nbH"], ["-cl"], ["-cq"], ["-lq"],
    ):
        case([*flags, "two.txt"], "needle")
        case([*flags, "two.txt", "one.txt"], "needle")
        case([*flags, "one.txt"], "needle")
    for flags in (["-h"], ["-hn"], ["-hc"], ["-hl"]):
        case([*flags, "two.txt", "one.txt", "cases.txt"], "needle")

    for flags in (
        ["-A1"], ["-B1"], ["-C1"], ["-2"], ["-1"], ["-A0"], ["-B0"], ["-C0"], ["-A3", "-B1"], ["-C2", "-A0"], ["-A1", "-C2"], ["-n", "-A1"],
        ["-n", "-B2"], ["-b", "-C1"], ["-H", "-C1"], ["-c", "-A1"], ["-l", "-A1"], ["-q", "-A1"], ["-o", "-A1"], ["-o", "-C1"], ["-on", "-C1"],
        ["-v", "-A1"], ["-v", "-C1"], ["-vn", "-B1"], ["-m1", "-A1"], ["-m1", "-A9"], ["-m2", "-A2"], ["-m1", "-C2"], ["-m1", "-B2"],
        ["--group-separator=XX", "-A1"], ["--no-group-separator", "-A1"], ["--group-separator=", "-A1"], ["-A99"], ["-B99"], ["-T", "-n", "-A1"],
    ):
        for name in ("ctx.txt", "dense.txt"):
            case([*flags, name], "needle")
    case(["-A1", "ctx.txt", "dense.txt"], "needle")
    case(["-n", "-C1", "ctx.txt", "dense.txt"], "needle")

    for flags, pattern in (
        (["-e", "foo", "-e", "needle", "-n", "one.txt", "two.txt"], None),
        (["-F", "-e", "a+b", "-e", "(x)", "one.txt"], None),
        (["-E", "-e", "a+b", "-e", "(x)", "one.txt"], None),
        (["-e", "(a)", "-e", "x", "one.txt"], None),
        (["-e", "", "two.txt"], None),
        (["-c", "-e", "", "two.txt"], None),
        (["-v", "-e", "", "two.txt"], None),
        (["-F", "one.txt"], "a+b"),
        (["-F", "one.txt"], "(x)"),
        (["-F", "-x", "one.txt"], "foo"),
        (["-F", "-w", "words.txt"], "foo"),
        (["-Fi", "cases.txt"], "needle"),
        (["-Fo", "words.txt"], "foo"),
        (["-F", "-c", "one.txt"], ""),
        (["-w", "words.txt"], "foo"),
        (["-wo", "words.txt"], "foo"),
        (["-wc", "words.txt"], "foo"),
        (["-x", "words.txt"], "foo"),
        (["-xv", "words.txt"], "foo"),
        (["-w", "-x", "words.txt"], "foo"),
        (["-E", "-x", "words.txt"], "foo|foobar foo"),
        (["-E", "-w", "words.txt"], "foo|bar"),
        (["-Eo", "words.txt"], "foo|foobar"),
        (["-Eo", "one.txt"], "a|ab|a\\+b"),
        (["-Eob", "words.txt"], "fo*"),
        (["-Eo", "two.txt"], "x*"),
        (["-Eo", "two.txt"], "n*"),
        (["-i", "cases.txt"], "needle"),
        (["-y", "cases.txt"], "NEEDLE"),
        (["-io", "cases.txt"], "NeEdLe"),
        (["-ic", "cases.txt"], "[n]eedle"),
        (["-iv", "cases.txt"], "needle"),
        (["-iE", "cases.txt"], "(N)eedle"),
        (["-iE", "classes.txt"], "\u00c9"),
        (["-iE", "classes.txt"], "s"),
        (["-E", "refs.txt"], r"(ab)\1"),
        (["-E", "refs.txt"], r"(a)(b)\2\1"),
        (["-E", "refs.txt"], r"(a|ab)(c|bcd)\2"),
        (["-Eo", "refs.txt"], r"(a)\1|ab"),
        (["-En", "refs.txt"], r"(a*)\1"),
        (["-Eic", "refs.txt"], r"(A)\1"),
        ([r"-c", "refs.txt"], r"\(ab\)\1"),
        (["blank.txt"], "^$"),
        (["-c", "blank.txt"], "^$"),
        (["-c", "blank.txt"], ""),
        (["-n", "noeol.txt"], "last"),
        (["-c", "noeol.txt"], "needle"),
        (["-v", "noeol.txt"], "first"),
        (["-c", "empty.txt"], ""),
        (["empty.txt"], ""),
        (["-v", "empty.txt"], "x"),
        (["-L", "empty.txt"], "x"),
        (["-U", "crlf.txt"], "one$"),
        (["-U", "crlf.txt"], "one"),
        (["-Uc", "crlf.txt"], "other.$"),
        (["-Uo", "crlf.txt"], "other."),
        (["bom.txt"], "needle"),
        (["bom.txt"], "^needle"),
    ):
        case(flags, pattern)

    for pattern in ("needle", "absent", "tail", "^$"):
        for flags in ([], ["-a"], ["-c"], ["-l"], ["-L"], ["-q"], ["-n"], ["-o"], ["-v"], ["-I"], ["-Ic"], ["-Il"], ["-Iv"], ["-s"], ["-H"], ["--binary-files=text"],
                      ["--binary-files=without-match"], ["--binary-files=binary"], ["-A1"], ["-m1"], ["-U"]):
            for name in ("bin.dat", "late.bin", "deep.bin", "stray.txt"):
                case([*flags, name], pattern)

    colored = ["--color=always"]
    for flags in ([], ["-n"], ["-H"], ["-b"], ["-Hnb"], ["-c"], ["-l"], ["-L"], ["-o"], ["-on"], ["-v"], ["-A1"], ["-B1"], ["-vA1"], ["-Z", "-H"], ["-m1", "-A1"], ["-i"], ["-w"], ["-x"]):
        case([*colored, *flags, "two.txt"], "needle")
        case([*colored, *flags, "ctx.txt", "two.txt"], "needle")
    case([*colored, "two.txt"], "")
    case([*colored, "two.txt"], "^")
    case([*colored, "-E", "two.txt"], "x*")
    case([*colored, "-E", "two.txt"], "n|e")
    case([*colored, "-U", "crlf.txt"], "one")
    case(["--color=never", "two.txt"], "needle")
    case(["--colour=always", "two.txt"], "needle")

    for flags in (
        ["--regexp=needle", "two.txt"], ["--line-number", "two.txt"], ["--line-n", "two.txt"], ["--max-count=1", "two.txt"], ["--max=1", "two.txt"],
        ["-m", "1", "two.txt"], ["-nH", "two.txt"], ["-Hn", "two.txt"], ["two.txt", "-n"], ["two.txt", "--count"], ["--count", "--", "two.txt"],
        ["--with-filename", "two.txt"], ["--no-filename", "two.txt", "one.txt"], ["--files-with-matches", "two.txt", "one.txt"],
        ["--files-without-match", "two.txt", "one.txt"], ["--only-matching", "two.txt"], ["--invert-match", "two.txt"], ["--word-regexp", "two.txt"],
        ["--line-regexp", "two.txt"], ["--quiet", "two.txt"], ["--silent", "two.txt"], ["--no-messages", "two.txt"], ["--byte-offset", "two.txt"],
        ["--after-context=1", "ctx.txt"], ["--before-context=1", "ctx.txt"], ["--context=1", "ctx.txt"], ["-A", "1", "ctx.txt"], ["--ignore-case", "cases.txt"],
        ["--null", "-H", "two.txt"], ["--initial-tab", "-n", "two.txt"], ["--line-buffered", "two.txt"], ["--text", "bin.dat"], ["--extended-regexp", "two.txt"],
        ["--basic-regexp", "two.txt"], ["--fixed-strings", "two.txt"], ["--unix-byte-offsets", "-b", "two.txt"], ["-u", "-b", "two.txt"],
    ):
        case(flags, "needle")
    case(["-ne", "needle", "two.txt"], None)
    case(["--regexp", "needle", "two.txt"], None)
    case(["-1n", "ctx.txt"], "needle")
    case(["-12", "ctx.txt"], "needle")
    case(["-m", "x", "two.txt"], "needle")
    case(["-A", "x", "two.txt"], "needle")
    case(["--binary-files=x", "two.txt"], "needle")
    case(["--nonsense", "two.txt"], "needle")
    case(["-!", "two.txt"], "needle")

    case([], "needle", b"x\nneedle\n")
    case(["-n"], "needle", b"x\nneedle\n")
    case(["-H"], "needle", b"x\nneedle\n")
    case(["-c"], "needle", b"x\nneedle\n")
    case(["-l"], "needle", b"x\nneedle\n")
    case(["-L"], "needle", b"x\n")
    case(["-"], "needle", b"x\nneedle\n")
    case(["-H", "--label=in"], "needle", b"x\nneedle\n")
    case(["--label=in", "-c", "-H", "-"], "needle", b"x\nneedle\n")
    case(["two.txt", "-"], "needle", b"x\nneedle\n")
    case(["-", "two.txt"], "needle", b"x\nneedle\n")
    case(["-v"], "needle", b"x\nneedle\nlast")
    case([], "needle", b"needle\0bin\n")
    case(["-a"], "needle", b"needle\0bin\n")
    case(["-c"], "needle", b"needle\0needle\n")
    case(["-A1"], "needle", b"needle\nafter\nmore\nneedle\n")

    for flags in (
        ["-r", "dir"], ["-rn", "dir"], ["-rc", "dir"], ["-rl", "dir"], ["-rL", "dir"], ["-rh", "dir"], ["-rH", "dir"], ["-R", "dir"], ["--recursive", "dir"],
        ["-r", "--include=*.txt", "dir"], ["-r", "--exclude=*.txt", "dir"], ["-r", "--exclude=*.md", "dir"], ["-r", "--exclude-dir=deep", "dir"],
        ["-r", "--exclude-dir=.hid", "dir"], ["-r", "dir/sub.txt"], ["-r", "dir", "two.txt"], ["-r", "--include=*.md", "dir", "two.txt"],
        ["-d", "recurse", "dir"], ["-d", "skip", "dir", "two.txt"], ["--directories=skip", "dir", "two.txt"],
    ):
        case(flags, "needle", sort=True)

    # -z: a line ends at a NUL, and a line feed is a byte like any other.
    for flags in (
        [], ["-n"], ["-b"], ["-c"], ["-l"], ["-L"], ["-q"], ["-o"], ["-ob"], ["-on"], ["-v"], ["-vn"], ["-vc"], ["-w"], ["-x"], ["-m1"],
        ["-H"], ["-Z", "-H"], ["-Z", "-l"], ["-Tn"], ["-A1"], ["-B1"], ["-C1"], ["-m1", "-A1"], ["-F"], ["-i"], ["--color=always"],
    ):
        case(["-z", *flags, "recs.z"], "needle")
        case(["-z", *flags, "recs.z", "open.z"], "needle")
    for pattern in ("^b", "a$", "^a$", "a.b", "a[^x]b", "^$", "x$", "", r"\(.\)\1", "^a*$"):
        case(["-z", "-n", "lines.z"], pattern)
        case(["-z", "-c", "lines.z"], pattern)
    for flags, pattern in (
        (["-z", "-x", "lines.z"], "a.b"),
        (["-z", "-w", "lines.z"], "b"),
        (["-z", "-o", "lines.z"], "."),
        (["-zE", "lines.z"], r"a\sb"),
        (["-zE", "-o", "lines.z"], r"\s"),
        (["-zE", "-o", "lines.z"], r"(.)\1"),
        (["-z", "-n", "empty.z"], "^$"),
        (["-z", "-c", "empty.z"], ""),
        (["-z", "-v", "empty.z"], "a"),
        (["-z", "stray.z"], "needle"),
        (["-z", "-n", "stray.z"], "needle"),
        (["-z", "-o", "stray.z"], "needle"),
        (["-z", "-c", "stray.z"], "needle"),
        (["-z", "-a", "stray.z"], "needle"),
        (["-z", "-A1", "stray.z"], "ok"),
        (["-z", "cr.z"], "foo$"),
        (["-z", "-c", "cr.z"], "foo.$"),
        (["-z", "-x", "cr.z"], "foo"),
        (["-z", "-n", "-A1", "ctx.z"], "needle"),
        (["-z", "-n", "-C2", "ctx.z"], "needle"),
        (["-z", "-c", "-v", "ctx.z"], "needle"),
        (["-z", "two.txt"], "needle"),
        (["-z", "-c", "two.txt"], "needle"),
        (["-zFx", "recs.z"], "needle one"),
    ):
        case(flags, pattern)
    case(["-z"], "needle", b"needle one\0other\0needle two\0")
    case(["-z", "-n"], "needle", b"x\0needle\0needle last")
    case(["-z", "-c"], "needle", b"needle\nneedle\0needle")

    case(["absent.txt"], "needle")
    case(["-s", "absent.txt"], "needle")
    case(["absent.txt", "two.txt"], "needle")
    case(["-s", "absent.txt", "two.txt"], "needle")
    case(["-q", "absent.txt", "two.txt"], "needle")
    case(["-q", "two.txt", "absent.txt"], "needle")
    case(["-q", "absent.txt", "one.txt"], "needle")
    case(["-qs", "absent.txt"], "needle")
    case(["-c", "absent.txt", "two.txt"], "needle")
    case(["-l", "absent.txt", "two.txt"], "needle")
    return out


def grep_program() -> str:
    """The path of GNU grep here."""
    if os.path.exists(GIT_GREP):
        return GIT_GREP
    found = shutil.which("grep")
    if found is None:
        raise SystemExit("no grep on this host: install Git for Windows or GNU grep")
    return found


def built_grep_312(root: Path) -> list[str]:
    """The command that runs GNU grep 3.12, built under `root`/tools once: its
    source fetched and checked against its pinned SHA-256, extracted keeping
    each file's time so that make finds nothing to regenerate, configured from
    a folder of its own and made, a build already made taken as it is. On
    Windows the build is native, by the gcc and GNU make on the PATH, as
    MinGW-w64's in Strawberry Perl's C:\\Strawberry\\c\\bin, configured by Git
    for Windows' sh, and runs with a manifest that makes its locale UTF-8 and
    under -U, which reads and writes every byte as it is there and does nothing
    on other hosts."""
    home = root / "tools" / "grep-3.12"
    build = home / "build"
    windows = os.name == "nt"
    program = build / "src" / ("grep.exe" if windows else "grep")
    command = [str(program), "-U"] if windows else [str(program)]
    manifest = build / "src" / "grep.exe.manifest"
    if program.is_file():
        if windows and not manifest.is_file():
            manifest.write_text(UTF8_MANIFEST, encoding="utf-8")
        return command
    tree = home / "source" / "grep-3.12"
    if not (tree / "configure").is_file():
        with urllib.request.urlopen(GREP_312["url"]) as response:
            data = response.read()
        digest = hashlib.sha256(data).hexdigest()
        if digest != GREP_312["sha256"]:
            raise SystemExit(f"{GREP_312['url']}: SHA-256 {digest} is not the pinned {GREP_312['sha256']}")
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
            tar.extractall(home / "source", filter="data")
    compiler = shutil.which("gcc") or shutil.which("cc")
    make = shutil.which("gmake") or shutil.which("make")
    if compiler is None or make is None:
        raise SystemExit("GNU grep 3.12 is built here for the cases with a binary input: put a C compiler and GNU make on the PATH")
    env = dict(os.environ, MAKE=Path(make).stem)
    shell = "sh"
    if windows:
        env["PATH"] = os.pathsep.join([str(Path(compiler).parent), str(Path(GIT_SH).parent), env["PATH"]])
        shell = GIT_SH
    build.mkdir(parents=True, exist_ok=True)
    configure = Path(os.path.relpath(tree / "configure", build)).as_posix()
    # The maintainer's GNUmakefile includes a file by abs_top_srcdir, which sh
    # gives as /c/...; a native make opens it by the drive's own form.
    steps = (
        [shell, configure, "--disable-nls", f"CC={Path(compiler).stem}"],
        [make, f"-j{os.cpu_count()}", f"abs_top_srcdir={tree.resolve().as_posix()}"],
    )
    log = home / "build.log"
    print(f"  building GNU grep 3.12 under {build}, its log {log}", flush=True)
    with log.open("wb") as out:
        for k, step in enumerate(steps, 1):
            print(f"  building GNU grep 3.12: {Path(step[1]).name if k == 1 else Path(step[0]).stem}, step {k} of {len(steps)}", flush=True)
            done = subprocess.run(step, cwd=build, env=env, stdout=out, stderr=subprocess.STDOUT, check=False)
            if done.returncode != 0:
                raise SystemExit(f"building GNU grep 3.12: {step[0]} exited {done.returncode}; see {log}")
    if windows:
        manifest.write_text(UTF8_MANIFEST, encoding="utf-8")
    return command


def is_utf8(body: bytes) -> bool:
    """Whether `body` reads as UTF-8 throughout."""
    try:
        body.decode("utf-8")
    except UnicodeDecodeError:
        return False
    return True


def under_z(flags: list[str]) -> bool:
    """Whether `flags` ask for -z, alone or in a cluster of short flags."""
    return any(flag == "--null-data" or (flag.startswith("-") and not flag.startswith("--") and "z" in flag[1:]) for flag in flags)


def binary_input(case: dict, folder: Path) -> bool:
    """Whether `case` reads bytes holding a NUL or a byte that is not UTF-8,
    from its standard input or from a file or folder it names in `folder`.
    Under -z a NUL ends a line and makes no file binary, so there only a byte
    that is not UTF-8 counts."""
    held = [case["stdin"]] if case["stdin"] else []
    for operand in case["flags"]:
        if not operand or operand.startswith("-"):
            continue
        path = folder / operand
        if path.is_file():
            held.append(path.read_bytes())
        elif path.is_dir():
            held += [inner.read_bytes() for inner in sorted(path.rglob("*")) if inner.is_file()]
    nul_ends_lines = under_z(case["flags"])
    return any((b"\0" in body and not nul_ends_lines) or not is_utf8(body) for body in held)


def run(grep: list[str], folder: Path, case: dict) -> tuple[int, bytes]:
    """What the command `grep` says for `case`, run in `folder`."""
    command = list(grep)
    if case["pattern"] is not None:
        held = folder.parent / "pattern.txt"
        held.write_bytes(case["pattern"] + b"\n")
        command += ["-f", str(held)]
    command += case["flags"]
    env = dict(os.environ, LC_ALL="en_US.UTF-8")
    env.pop("GREP_COLORS", None)
    env.pop("GREP_OPTIONS", None)
    done = subprocess.run(command, cwd=folder, input=case["stdin"] or b"", capture_output=True, env=env)
    return done.returncode, done.stdout


def write_all(root: Path) -> None:
    """Write the files and the table under `root`/oracle/grep-3.12, the folder
    of the table whose cases with a binary input grep 3.12 answers."""
    home = root / "oracle" / "grep-3.12"
    folder = home / "files"
    for name, body in FILES.items():
        path = folder / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(body)
    grep = [grep_program()]
    binary_grep = built_grep_312(root)
    table = cases()
    binary_cases = 0
    with (home / "grep.tsv").open("w", encoding="ascii", newline="\n") as out:
        for k, case in enumerate(table, 1):
            binary = binary_input(case, folder)
            if binary:
                binary_cases += 1
            status, stdout = run(binary_grep if binary else grep, folder, case)
            if k % 100 == 0 or k == len(table):
                print(f"  grep oracle: {k} of {len(table)} cases run, {binary_cases} through grep 3.12", flush=True)
            flags = "\0".join(case["flags"]).encode().hex() or "-"
            pattern = "-" if case["pattern"] is None else case["pattern"].hex()
            stdin = "-" if case["stdin"] is None else case["stdin"].hex()
            out.write(f"{flags}\t{pattern}\t{stdin}\t{int(case['sort'])}\t{status}\t{stdout.hex()}\n")
    version = subprocess.run([*grep, "--version"], capture_output=True).stdout.decode().splitlines()[0]
    binary_version = subprocess.run([*binary_grep, "--version"], capture_output=True).stdout.decode().splitlines()[0]
    print(
        f"  grep oracle {home / 'grep.tsv'}: {len(table) - binary_cases} cases by {version},"
        f" {binary_cases} with a binary input by {binary_version}"
    )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--dir", type=Path, default=Path(__file__).resolve().parent.parent / "target" / "corpus")
    args = parser.parse_args()
    write_all(args.dir)
    return 0


if __name__ == "__main__":
    sys.exit(main())

"""Write what Python folds case to, for the tests of TREX's case foldings.

Two files go under target/corpus/oracle/case_folding:

    python_casefold.tsv   what str.casefold, Python's full case folding, folds
                          each character to
    python_texts.tsv      whether each of a list of text pairs is equal as
                          written, with ASCII letters lowercased, lowercased,
                          case-folded, and with compatibility forms
                          decomposed, marks dropped and case folded

python_casefold.tsv opens with a `unicode` line naming the Unicode version of
this interpreter's tables. An `assigned` line gives a run of code points the
version assigns, first and last, in hexadecimal; a test reads a character
outside every run as one this interpreter cannot speak for. A `fold` line
gives a character whose folding is not itself and the characters it folds to.

python_texts.tsv has a row a pair: the two texts as code points in
hexadecimal, separated by spaces, then five columns of 1 or 0: whether the
texts are equal, whether they are with A to Z written as a to z, whether
their str.lower forms are, whether their str.casefold forms are, and whether
they are once each is decomposed to NFKD, its marks are dropped and it is
case-folded, a mark being a character of the general categories Mn, Mc and
Me. Every character of a pair is one this interpreter's Unicode version
assigns.

    python tools/case_folding_oracle.py              # under target/corpus
    python tools/case_folding_oracle.py --dir PATH   # a corpus elsewhere
"""

from __future__ import annotations

import argparse
import sys
import unicodedata
from pathlib import Path

from fetch_corpus import default_dir

# The pairs of characters a raw search under (?i) reads as one letter where
# whole-text lowercase reads two, each as two one-character texts.
LETTER_PAIRS = [
    (0x53, 0x17F), (0x73, 0x17F), (0xB5, 0x39C), (0xB5, 0x3BC), (0x345, 0x399), (0x345, 0x3B9), (0x345, 0x1FBE),
    (0x392, 0x3D0), (0x395, 0x3F5), (0x398, 0x3D1), (0x399, 0x1FBE), (0x39A, 0x3F0), (0x3A0, 0x3D6), (0x3A1, 0x3F1),
    (0x3A3, 0x3C2), (0x3A6, 0x3D5), (0x3B2, 0x3D0), (0x3B5, 0x3F5), (0x3B8, 0x3D1), (0x3B9, 0x1FBE), (0x3BA, 0x3F0),
    (0x3C0, 0x3D6), (0x3C1, 0x3F1), (0x3C2, 0x3C3), (0x3C6, 0x3D5), (0x3D1, 0x3F4), (0x412, 0x1C80), (0x414, 0x1C81),
    (0x41E, 0x1C82), (0x421, 0x1C83), (0x422, 0x1C84), (0x422, 0x1C85), (0x42A, 0x1C86), (0x432, 0x1C80),
    (0x434, 0x1C81), (0x43E, 0x1C82), (0x441, 0x1C83), (0x442, 0x1C84), (0x442, 0x1C85), (0x44A, 0x1C86),
    (0x462, 0x1C87), (0x463, 0x1C87), (0x1C84, 0x1C85), (0x1C88, 0xA64A), (0x1C88, 0xA64B), (0x1E60, 0x1E9B),
    (0x1E61, 0x1E9B),
]

# Texts whose readings differ from one folding to another, as code points.
TEXT_PAIRS = [
    # Two capital sigmas and two small ones; a small and a final sigma.
    ((0x3A3, 0x3A3), (0x3C3, 0x3C3)),
    ((0x3A3, 0x3A3), (0x3C3, 0x3C2)),
    # STRASSE and its spellings with a sharp s, small and capital.
    ((0x53, 0x54, 0x52, 0x41, 0x53, 0x53, 0x45), (0x73, 0x74, 0x72, 0x61, 0xDF, 0x65)),
    ((0x53, 0x54, 0x52, 0x41, 0x53, 0x53, 0x45), (0x53, 0x54, 0x52, 0x41, 0x1E9E, 0x45)),
    ((0x73, 0x74, 0x72, 0x61, 0xDF, 0x65), (0x53, 0x54, 0x52, 0x41, 0x1E9E, 0x45)),
    # A dotted capital I, and i with a combining dot above; a plain i.
    ((0x130,), (0x69, 0x307)),
    ((0x130,), (0x69,)),
    # A capital I and a dotless i.
    ((0x49,), (0x131,)),
    # Accented words in two cases, and without the accent.
    ((0x63, 0x61, 0x66, 0xE9), (0x43, 0x41, 0x46, 0xC9)),
    ((0x63, 0x61, 0x66, 0xE9), (0x63, 0x61, 0x66, 0x65)),
    ((0x43, 0x61, 0x66, 0xE9), (0x63, 0x61, 0x66, 0x65, 0x301)),
    # A word in fullwidth capitals beside its plain letters.
    ((0xFF23, 0xFF21, 0xFF26, 0xFF25), (0x63, 0x61, 0x66, 0x65)),
    # The fi ligature beside its two letters.
    ((0xFB01,), (0x66, 0x69)),
    ((0xFB01,), (0x46, 0x49)),
    # The Kelvin sign and k; the Angstrom sign and a with a ring.
    ((0x212A,), (0x6B,)),
    ((0x212B,), (0xE5,)),
    # Cyrillic and Greek words in two cases, and a pair of different words.
    ((0x43D, 0x430), (0x41D, 0x410)),
    ((0x3C3, 0x3BF, 0x3C6, 0x3CC, 0x3C2), (0x3A3, 0x39F, 0x3A6, 0x38C, 0x3A3)),
    ((0x43D, 0x430), (0x43D, 0x43E)),
    # ASCII words in two cases.
    ((0x63, 0x61, 0x74), (0x43, 0x41, 0x54)),
    ((0x69, 0x73), (0x49, 0x53)),
    ((0x69, 0x73), (0x69, 0x17F)),
    # The three pairs simple folding joins that no single-character case map
    # does: iota and upsilon with dialytika under tonos and under oxia, and the
    # two st ligatures.
    ((0x390,), (0x1FD3,)),
    ((0x3B0,), (0x1FE3,)),
    ((0xFB05,), (0xFB06,)),
    # Characters full folding spells with more letters: the sharp s, small and
    # capital, n after an apostrophe, j with a caron, the ffi ligature, and the
    # Armenian ligature of ech and yiwn.
    ((0xDF,), (0x73, 0x73)),
    ((0x1E9E,), (0xDF,)),
    ((0x149,), (0x2BC, 0x6E)),
    ((0x1F0,), (0x6A, 0x30C)),
    ((0xFB03,), (0x66, 0x66, 0x69)),
    ((0x587,), (0x565, 0x582)),
    # A Cherokee letter in its two cases, which folds to the capital.
    ((0x13A0,), (0xAB70,)),
    # A word opening with a dotted capital I beside its lowercase spelling.
    ((0x130, 0x73, 0x74, 0x61, 0x6E, 0x62, 0x75, 0x6C), (0x69, 0x307, 0x73, 0x74, 0x61, 0x6E, 0x62, 0x75, 0x6C)),
]


def text_of(points) -> str:
    return "".join(chr(point) for point in points)


def ascii_lowered(text: str) -> str:
    """`text` with A to Z written as a to z and every other character kept."""
    return "".join(chr(ord(c) + 32) if "A" <= c <= "Z" else c for c in text)


def folded(text: str) -> str:
    """`text` with compatibility forms decomposed, marks dropped and case
    folded. A mark is a character of the general categories Mn, Mc and Me."""
    decomposed = unicodedata.normalize("NFKD", text)
    return "".join(c for c in decomposed if not unicodedata.category(c).startswith("M")).casefold()


def casefold_lines() -> list[str]:
    lines = [f"unicode\t{unicodedata.unidata_version}"]
    start = None
    for point in range(sys.maxunicode + 2):
        held = point <= sys.maxunicode and not 0xD800 <= point <= 0xDFFF and unicodedata.category(chr(point)) != "Cn"
        if held and start is None:
            start = point
        elif not held and start is not None:
            lines.append(f"assigned\t{start:X}\t{point - 1:X}")
            start = None
    for point in range(sys.maxunicode + 1):
        if 0xD800 <= point <= 0xDFFF:
            continue
        c = chr(point)
        if c.casefold() != c:
            lines.append(f"fold\t{point:X}\t" + " ".join(f"{ord(d):X}" for d in c.casefold()))
    return lines


def text_lines() -> list[str]:
    lines = []
    pairs = [((a,), (b,)) for a, b in LETTER_PAIRS] + TEXT_PAIRS
    for first, second in pairs:
        a, b = text_of(first), text_of(second)
        unassigned = [c for c in a + b if unicodedata.category(c) == "Cn"]
        if unassigned:
            raise SystemExit(f"U+{ord(unassigned[0]):04X} is not in Unicode {unicodedata.unidata_version}, so this interpreter cannot answer for it")
        answers = (a == b, ascii_lowered(a) == ascii_lowered(b), a.lower() == b.lower(), a.casefold() == b.casefold(), folded(a) == folded(b))
        points = lambda text: " ".join(f"{ord(c):X}" for c in text)
        lines.append(f"{points(a)}\t{points(b)}\t" + "\t".join(str(int(answer)) for answer in answers))
    return lines


def write_all(root: Path) -> None:
    out = root / "oracle" / "case_folding"
    out.mkdir(parents=True, exist_ok=True)
    for name, lines in (("python_casefold.tsv", casefold_lines()), ("python_texts.tsv", text_lines())):
        (out / name).write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
        print(f"wrote {out / name} ({len(lines)} lines)")


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Write what Python folds case to.")
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    args = parser.parse_args(argv)
    write_all(args.dir)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

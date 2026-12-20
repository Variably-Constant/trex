"""Write TREX's DICOM data dictionary, src/dicom/dictionary.tsv.

The dictionary is DICOM PS3.6's registry of data elements: each tag with
its value representation (VR), its value multiplicity (VM), its keyword and
its name, and whether the standard has retired it. TREX reads it to type an
implicit-VR data set's values, which carry no VR of their own, and to name
each element of the dicom cut by its keyword. pydicom generates the same
registry from the standard's own XML; this tool writes pydicom's table out
as TREX's:

    dictionary.tsv  one line a tag: the tag as eight hex digits, an `x`
                    standing for any hex digit in a tag the standard
                    repeats over a range of groups (`60xx3000`, an overlay's
                    data in every group from 6000 to 60FF), then the VR, the
                    VM, the keyword, the name and `retired` or nothing

A VR the standard gives as a choice, `US or SS`, is written as pydicom
writes it, both names with ` or ` between. The first lines name the source.

    python tools/dicom_dictionary.py           # pydicom installed, into src/dicom
    python tools/dicom_dictionary.py --out DIR

The registry is the DICOM Standard's, NEMA's, free to use; pydicom's table
is under its MIT licence.
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path


def rows() -> tuple[str, list[tuple[str, str, str, str, str, str]]]:
    """pydicom's version and its dictionary's rows, each tag in order."""
    import pydicom
    from pydicom._dicom_dict import DicomDictionary, RepeatersDictionary

    out: list[tuple[str, str, str, str, str, str]] = []
    for tag, (vr, vm, name, retired, keyword) in DicomDictionary.items():
        out.append((f"{tag:08X}", vr, vm, keyword, name, "retired" if retired else ""))
    for mask, (vr, vm, name, retired, keyword) in RepeatersDictionary.items():
        out.append((mask.upper().replace("X", "x"), vr, vm, keyword, name, "retired" if retired else ""))
    out.sort(key=lambda row: row[0].replace("x", "0"))
    return pydicom.__version__, out


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Write TREX's DICOM data dictionary from pydicom's.")
    parser.add_argument("--out", type=Path, default=Path(__file__).resolve().parent.parent / "src" / "dicom", help="where dictionary.tsv goes")
    args = parser.parse_args(argv)
    version, table = rows()
    args.out.mkdir(parents=True, exist_ok=True)
    lines = [
        f"# TREX's DICOM data dictionary, written by tools/dicom_dictionary.py from pydicom {version}'s _dicom_dict.py.",
        "# Source: DICOM PS3.6, the registry of data elements (NEMA); pydicom's table is under the MIT licence.",
        "# Columns: tag (an x for any hex digit of a repeated group), VR, VM, keyword, name, retired.",
    ]
    for row in table:
        for cell in row:
            if "\t" in cell or "\n" in cell:
                raise SystemExit(f"a dictionary cell holds a tab or a line end: {row!r}")
        lines.append("\t".join(row))
    path = args.out / "dictionary.tsv"
    path.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"{len(table)} tags written to {path}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

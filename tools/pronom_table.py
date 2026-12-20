"""Write TREX's PRONOM signature table from DROID's signature files.

PRONOM, the National Archives' format registry, publishes two files DROID
reads: the signature file, which names every format (its PUID, name,
version, MIME type and extensions) and gives the byte signatures that
identify it, and the container signature file, which identifies the ZIP
and OLE2 formats by the files inside them. This tool compiles both into
the three tables src/pronom holds and TREX embeds:

    formats.tsv     one line a format: puid, TREX's type and category,
                    the name, version, MIME type and extensions, the ids
                    of its signatures and the PUIDs it has priority over
    signatures.tsv  one line a byte sequence: the signature id, where it
                    is anchored (BOF, EOF or VAR) and the sequence in
                    TREX's spelling of PRONOM's own syntax
    containers.tsv  one line a container signature (id, ZIP or OLE2,
                    the PUIDs it names, its description), one a file it
                    looks for (the path and the signatures the file must
                    hold), and the trigger PUIDs that open a container

The spelling of a sequence is PRONOM's: hex bytes, `??` for any byte,
`{n}`, `{n-m}` and `{n-*}` for a gap of n, n to m, or n or more bytes,
`[xx:yy]` for a byte in a range, `[!xx]` for any byte but one, `[&xx]` for
a byte with every bit of a mask set, and `(aa|bb)` for alternatives. The
signature file writes each sequence as an anchor with fragments at
offsets; this tool writes the one string they amount to, and `--check`
compares that string against the registry's own, which the PRONOM export
of each format carries, so a misreading of the fragment layout shows up as
a named difference rather than as a signature that never matches.

A format's TREX type is its first extension, lowercase, through the names
TREX gives the formats it reads itself (a `jpg` extension is TREX's
`jpeg`); a format with no extension takes its PUID, `fmt-1084`. Its
category comes from PRONOM's format type (Word Processor is a document,
Image (Raster) an image), then from its MIME type's top level, then
`data`. The format types come from the PRONOM export the corpus holds and,
for a format the export lacks, from the registry's own page for the PUID.

    python tools/pronom_table.py --fetch            # the shipped versions into src/pronom
    python tools/pronom_table.py --from-dir DIR --out OUT   # a corpus's own files into OUT
    python tools/pronom_table.py --check DIR        # compare the compiled sequences with the export

The data is Crown copyright, licensed under the Open Government Licence
v3.0; the tables say so in their first lines.
"""

from __future__ import annotations

import argparse
import hashlib
import re
import sys
import time
import urllib.request
import xml.etree.ElementTree as ElementTree
from dataclasses import dataclass, field
from pathlib import Path

SIGNATURE_VERSION = 125
CONTAINER_DATE = "20260119"
SIGNATURE_URL = "https://cdn.nationalarchives.gov.uk/documents/DROID_SignatureFile_V{version}.xml"
CONTAINER_URL = "https://cdn.nationalarchives.gov.uk/documents/container-signature-{date}.xml"
REGISTRY_URL = "https://pronom.nationalarchives.gov.uk/{puid}.xml"
LICENCE = "Contains public sector information licensed under the Open Government Licence v3.0."

# TREX's name for a format its own detectors read, by the extension PRONOM
# lists first; every other format is named by that extension itself. Where
# an extension also names formats TREX does not read (`exe` is an MS-DOS
# executable as well as a PE file), the entry names the words the format's
# registry name must hold.
# TREX's name for a format the registry lists no extension for, where TREX's
# own detector reads the format: the Compound File, which the registry calls
# the OLE2 Compound Document Format.
PUID_TYPES: dict[str, str] = {"fmt/111": "cfb"}

TREX_TYPES: dict[str, str | tuple[str, str]] = {
    "jpg": "jpeg",
    "jpe": "jpeg",
    "jfif": "jpeg",
    "jfi": "jpeg",
    "jif": "jpeg",
    "htm": "html",
    "tif": "tiff",
    "nef": "tiff",
    "dng": "tiff",
    "cr2": "tiff",
    "arw": "tiff",
    "mid": "midi",
    "kar": "midi",
    "gz": "gzip",
    "tgz": "gzip",
    "bz2": "bzip2",
    "zst": "zstd",
    "lz": "lzip",
    "z": ("compress", "ompress"),
    "exe": ("pe", "Portable Executable"),
    "dll": ("pe", "Portable Executable"),
    "sys": ("pe", "Portable Executable"),
    "ocx": ("pe", "Portable Executable"),
    "scr": ("pe", "Portable Executable"),
    "drv": ("pe", "Portable Executable"),
    "cpl": ("pe", "Portable Executable"),
    "elf": "elf",
    "so": ("elf", "Linkable"),
    "o": ("elf", "Linkable"),
    "ko": ("elf", "Linkable"),
    "axf": ("elf", "Linkable"),
    "dylib": ("macho", "Mach-O"),
    "heic": "heif",
    "hif": "heif",
    "m4a": "mp4",
    "m4b": "mp4",
    "m4p": "mp4",
    "m4v": "mp4",
    "mov": "mp4",
    "3gp": "mp4",
    "3g2": "mp4",
    "f4v": "mp4",
    "f4a": "mp4",
    "f4b": "mp4",
    "f4p": "mp4",
    "jpx": "jp2",
    "jpm": "jp2",
    "jpf": "jp2",
    "j2k": "jp2",
    "dcm": "dicom",
    "icm": "icc",
    "a": ("ar", "rchive"),
    "deb": "ar",
    "aif": "aiff",
    "aifc": "aiff",
    "mk3d": "mkv",
    "m2t": "mpegts",
    "m2ts": "mpegts",
    "sqlite3": ("sqlite", "SQLite"),
    "db3": ("sqlite", "SQLite"),
    "dib": "bmp",
    "wave": "wav",
    "oga": "ogg",
    "ogv": "ogg",
    "opus": "ogg",
    "spx": "ogg",
    "ogx": "ogg",
    "ogm": "ogg",
    "apng": "png",
}

# PRONOM's format types, each with TREX's category; a format naming several
# takes the first it names, in its own order.
FORMAT_TYPE_CATEGORIES = [
    ("Word Processor", "document"),
    ("Presentation", "document"),
    ("Spreadsheet", "document"),
    ("Page Description", "document"),
    ("Email", "document"),
    ("Text (Mark-up)", "text"),
    ("Text (Structured)", "text"),
    ("Text (Unstructured)", "text"),
    ("Image (Raster)", "image"),
    ("Image (Vector)", "image"),
    ("Audio", "audio"),
    ("Video", "video"),
    ("Database", "database"),
    ("Aggregate", "archive"),
    ("Model", "model"),
    ("Dataset", "data"),
    ("GIS", "data"),
]

MIME_CATEGORIES = {"image": "image", "audio": "audio", "video": "video", "text": "text", "font": "font", "model": "model"}


def local(tag: str) -> str:
    """An element's name without its namespace."""
    return tag.rsplit("}", 1)[-1]


def children(element: ElementTree.Element, name: str) -> list[ElementTree.Element]:
    return [c for c in element if local(c.tag) == name]


def child_text(element: ElementTree.Element, name: str) -> str:
    found = children(element, name)
    return (found[0].text or "").strip() if found else ""


@dataclass
class Format:
    puid: str
    droid_id: str
    name: str
    version: str
    mime: str
    extensions: list[str]
    signature_ids: list[str]
    priority_over_ids: list[str]
    format_type: str = ""

    def slug(self) -> str:
        """TREX's type for the format."""
        named = PUID_TYPES.get(self.puid)
        if named is not None:
            return named
        if not self.extensions:
            return self.puid.replace("/", "-")
        first = self.extensions[0].lower()
        alias = TREX_TYPES.get(first)
        if isinstance(alias, tuple):
            name, needed = alias
            return name if needed in self.name else first
        return alias if alias is not None else first

    def category(self) -> str:
        """TREX's category: the first of the registry's format types, in the
        order the registry lists them, that maps to one; else the MIME type's
        top level; else data."""
        mapped = dict(FORMAT_TYPE_CATEGORIES)
        found = [mapped[named] for named in (t.strip() for t in self.format_type.split(",")) if named in mapped]
        # A format typed as both GIS and Image (Raster) is an image before
        # it is data.
        for category in found:
            if category != "data":
                return category
        if found:
            return found[0]
        top = self.mime.split("/", 1)[0].lower()
        return MIME_CATEGORIES.get(top, "data")


@dataclass
class ContainerSignature:
    id: str
    container_type: str
    description: str
    # Each file the container must hold: its path and the ids of the
    # signatures its bytes must match, none for a file whose presence is
    # the whole test.
    files: list[tuple[str, list[str]]] = field(default_factory=list)
    puids: list[str] = field(default_factory=list)


def gap(low: int, high: int | None) -> str:
    """A gap of `low` to `high` bytes in PRONOM's spelling; nothing for a
    gap of none, `{n-*}` where `high` is unbounded. A maximum under the
    minimum is the minimum, as DROID reads a subsequence's offsets."""
    if high is None:
        return f"{{{low}-*}}"
    high = max(high, low)
    if low == 0 and high == 0:
        return ""
    if low == high:
        return f"{{{low}}}"
    return f"{{{low}-{high}}}"


def normalize_fragment(text: str) -> str:
    """A fragment or sequence as the signature file writes it, uppercase hex
    with its classes, and no white space."""
    return re.sub(r"\s+", "", text or "").upper()


def normalize_value(text: str) -> str:
    """A sequence in PRONOM's own syntax, as the export or the container
    file writes it, in the spelling the tables use: no white space outside
    quotes, quoted text as hex, quoted characters in a class as hex, `*` as
    `{0-*}`, `{n-n}` as `{n}`, and uppercase hex."""
    out: list[str] = []
    i = 0
    while i < len(text):
        c = text[i]
        if c == "'":
            end = text.index("'", i + 1)
            out.append("".join(f"{b:02X}" for b in text[i + 1 : end].encode("latin-1")))
            i = end + 1
            continue
        if c.isspace():
            i += 1
            continue
        if c == "[":
            end = text.index("]", i)
            inner = text[i + 1 : end]
            inner = re.sub(r"'(.)'", lambda m: f"{ord(m.group(1)):02X}", inner)
            negated = inner.lstrip().startswith("!")
            items = inner.lstrip().lstrip("!").split()
            if len(items) > 1 and negated:
                raise ValueError(f"{text!r}: a negated set of several values is not written in the tables")
            # Several values in one pair of brackets are a set, any one of
            # them; the tables write a set as alternatives.
            spelled = [f"[{item.replace('-', ':').upper()}]" if "-" in item or "&" in item or len(item) > 2 else item.upper() for item in items]
            if len(spelled) == 1:
                out.append(f"[!{spelled[0].strip('[]')}]" if negated else (spelled[0] if spelled[0].startswith("[") else f"[{spelled[0]}]"))
            else:
                out.append("(" + "|".join(spelled) + ")")
            i = end + 1
            continue
        if c == "*":
            out.append("{0-*}")
            i += 1
            continue
        if c == "{":
            end = text.index("}", i)
            inner = text[i + 1 : end].replace(" ", "")
            if "-" in inner:
                low, high = inner.split("-", 1)
                out.append(gap(int(low), None if high == "*" else int(high)) or "{0}")
            else:
                out.append(gap(int(inner), int(inner)) or "{0}")
            i = end + 1
            continue
        out.append(c.upper())
        i += 1
    return "".join(out)


def subsequence_text(sub: ElementTree.Element) -> str:
    """One subsequence as the string of its fragments and anchor."""
    anchor = normalize_fragment(child_text(sub, "Sequence"))
    lefts: dict[int, tuple[int, int, list[str]]] = {}
    rights: dict[int, tuple[int, int, list[str]]] = {}
    for frag in sub:
        name = local(frag.tag)
        if name not in ("LeftFragment", "RightFragment"):
            continue
        position = int(frag.get("Position", "1"))
        low = int(frag.get("MinOffset", "0"))
        high = int(frag.get("MaxOffset", str(low)))
        side = lefts if name == "LeftFragment" else rights
        entry = side.setdefault(position, (low, high, []))
        entry[2].append(normalize_fragment(frag.text))
    parts: list[str] = []
    for position in sorted(lefts, reverse=True):
        low, high, texts = lefts[position]
        parts.append(alternatives(texts))
        parts.append(gap(low, high))
    parts.append(anchor)
    for position in sorted(rights):
        low, high, texts = rights[position]
        parts.append(gap(low, high))
        parts.append(alternatives(texts))
    return "".join(parts)


def alternatives(texts: list[str]) -> str:
    """The alternatives at one position, in one order whatever order the
    file wrote them in, so two spellings of one signature compare equal."""
    unique = sorted(set(texts))
    return unique[0] if len(unique) == 1 else "(" + "|".join(unique) + ")"


def canonical(text: str) -> str:
    """`text` with `??` as the gap `{1}`, adjacent gaps summed and the
    alternatives inside each group sorted, so two spellings of one
    sequence compare equal."""
    text = text.replace("??", "{1}")
    text = re.sub(r"\(([^()]*)\)", lambda m: "(" + "|".join(sorted(m.group(1).split("|"))) + ")", text)
    while True:
        merged = re.sub(r"\{(\d+)(?:-(\d+|\*))?\}\{(\d+)(?:-(\d+|\*))?\}", merge_gaps, text, count=1)
        if merged == text:
            return text
        text = merged


def merge_gaps(m: re.Match[str]) -> str:
    low = int(m.group(1)) + int(m.group(3))
    first = m.group(2) if m.group(2) is not None else m.group(1)
    second = m.group(4) if m.group(4) is not None else m.group(3)
    high = None if "*" in (first, second) else int(first) + int(second)
    return gap(low, high) or "{0}"


def bytes_only(text: str) -> str:
    """`text` with every gap taken out, the bytes and classes alone."""
    return re.sub(r"\{[^}]*\}", "", text)


def byte_sequence_text(sequence: ElementTree.Element) -> tuple[str, str]:
    """A byte sequence's anchor (`BOF`, `EOF` or `VAR`) and its text, the
    subsequences in position order with the gaps between them."""
    reference = sequence.get("Reference", "")
    anchor = {"BOFoffset": "BOF", "EOFoffset": "EOF"}.get(reference, "VAR")
    subs = sorted(children(sequence, "SubSequence"), key=lambda s: int(s.get("Position", "1")))
    parts: list[str] = []
    if anchor == "EOF":
        for sub in subs:
            low = int(sub.get("SubSeqMinOffset", "0"))
            high_text = sub.get("SubSeqMaxOffset")
            high = low if high_text is None else int(high_text)
            parts.append(subsequence_text(sub))
            parts.append(gap(low, high))
        return anchor, "".join(parts)
    for index, sub in enumerate(subs):
        low = int(sub.get("SubSeqMinOffset", "0"))
        high_text = sub.get("SubSeqMaxOffset")
        if high_text is not None:
            high: int | None = int(high_text)
        elif index == 0 and anchor == "BOF":
            high = low
        else:
            high = None
        if index == 0 and anchor == "VAR":
            # A variable sequence starts anywhere; a minimum alone says how
            # far in.
            parts.append(gap(low, None) if low > 0 else "")
        else:
            parts.append(gap(low, high))
        parts.append(subsequence_text(sub))
    return anchor, "".join(parts)


def read_signature_file(path: Path) -> tuple[dict[str, list[tuple[str, str]]], dict[str, Format], str]:
    """The signature file's internal signatures, each id with its byte
    sequences, its formats by PUID, and its version."""
    tree = ElementTree.parse(path)
    root = tree.getroot()
    signatures: dict[str, list[tuple[str, str]]] = {}
    for collection in children(root, "InternalSignatureCollection"):
        for signature in children(collection, "InternalSignature"):
            sequences = [byte_sequence_text(s) for s in children(signature, "ByteSequence")]
            signatures[signature.get("ID", "")] = sequences
    formats: dict[str, Format] = {}
    for collection in children(root, "FileFormatCollection"):
        for element in children(collection, "FileFormat"):
            puid = element.get("PUID", "")
            formats[puid] = Format(
                puid=puid,
                droid_id=element.get("ID", ""),
                name=element.get("Name", ""),
                version=element.get("Version", "") or "",
                mime=element.get("MIMEType", "") or "",
                extensions=[c.text.strip() for c in children(element, "Extension") if c.text and c.text.strip()],
                signature_ids=[c.text.strip() for c in children(element, "InternalSignatureID") if c.text],
                priority_over_ids=[c.text.strip() for c in children(element, "HasPriorityOverFileFormatID") if c.text],
            )
    return signatures, formats, root.get("Version", "")


def read_container_file(path: Path) -> tuple[list[ContainerSignature], dict[str, list[tuple[str, str]]], list[tuple[str, str]], str]:
    """The container signature file's signatures, the internal signatures
    their files hold (ids prefixed `c`), its trigger PUIDs with their
    container type, and its version."""
    tree = ElementTree.parse(path)
    root = tree.getroot()
    internal: dict[str, list[tuple[str, str]]] = {}
    found: list[ContainerSignature] = []
    for collection in children(root, "ContainerSignatures"):
        for element in children(collection, "ContainerSignature"):
            signature = ContainerSignature(
                id=element.get("Id", ""), container_type=element.get("ContainerType", ""), description=child_text(element, "Description")
            )
            for files in children(element, "Files"):
                for ordinal, file in enumerate(children(files, "File")):
                    ids: list[str] = []
                    for binary in children(file, "BinarySignatures"):
                        for inner in children(binary, "InternalSignatureCollection"):
                            for sig in children(inner, "InternalSignature"):
                                sequences = []
                                for s in children(sig, "ByteSequence"):
                                    anchor, text = byte_sequence_text_container(s)
                                    sequences.append((anchor, text))
                                # The container file writes one internal
                                # signature id under several container
                                # signatures, and under several files of
                                # one, each with bytes of its own, so a
                                # signature is keyed by all three.
                                sig_id = f"c{signature.id}.{ordinal}.{sig.get('ID', '')}"
                                internal[sig_id] = sequences
                                ids.append(sig_id)
                    signature.files.append((child_text(file, "Path"), ids))
            found.append(signature)
    by_id = {s.id: s for s in found}
    for mappings in children(root, "FileFormatMappings"):
        for mapping in children(mappings, "FileFormatMapping"):
            signature = by_id.get(mapping.get("signatureId", ""))
            if signature is not None:
                signature.puids.append(mapping.get("Puid", ""))
    triggers: list[tuple[str, str]] = []
    for element in children(root, "TriggerPuids"):
        for trigger in children(element, "TriggerPuid"):
            triggers.append((trigger.get("ContainerType", ""), trigger.get("Puid", "")))
    return found, internal, triggers, root.get("signatureVersion", "")


def byte_sequence_text_container(sequence: ElementTree.Element) -> tuple[str, str]:
    """A container file's byte sequence, whose `Sequence` text is in
    PRONOM's own syntax rather than the signature file's hex."""
    reference = sequence.get("Reference", "")
    anchor = {"BOFoffset": "BOF", "EOFoffset": "EOF"}.get(reference, "VAR")
    subs = sorted(children(sequence, "SubSequence"), key=lambda s: int(s.get("Position", "1")))
    parts: list[str] = []
    for index, sub in enumerate(subs):
        low = int(sub.get("SubSeqMinOffset", "0"))
        high_text = sub.get("SubSeqMaxOffset")
        high = int(high_text) if high_text is not None else (low if index == 0 else None)
        body = normalize_value(child_text(sub, "Sequence"))
        if anchor == "EOF":
            parts.append(body)
            parts.append(gap(low, high if high is not None else low))
        elif anchor == "VAR" and index == 0:
            parts.append(gap(low, None) if low > 0 else "")
            parts.append(body)
        else:
            parts.append(gap(low, high))
            parts.append(body)
    return anchor, "".join(parts)


def export_format_types(export_dirs: list[Path]) -> dict[str, str]:
    """Each PUID's format types from the PRONOM export's per-format files."""
    found: dict[str, str] = {}
    for base in export_dirs:
        for path in list(base.glob("fmt/*.xml")) + list(base.glob("x-fmt/*.xml")):
            try:
                tree = ElementTree.parse(path)
            except ElementTree.ParseError:
                continue
            puid = ""
            types = ""
            for element in tree.iter():
                name = local(element.tag)
                if name == "FormatTypes" and element.text:
                    types = element.text.strip()
                elif name == "FileFormatIdentifier":
                    if child_text(element, "IdentifierType") == "PUID":
                        puid = child_text(element, "Identifier")
            if puid:
                found[puid] = types
    return found


def registry_format_type(puid: str, cache: Path) -> str:
    """A PUID's format types from the registry's own page, cached under
    `cache`."""
    cache.mkdir(parents=True, exist_ok=True)
    path = cache / (puid.replace("/", "-") + ".xml")
    if not path.is_file():
        request = urllib.request.Request(REGISTRY_URL.format(puid=puid), headers={"User-Agent": "trex-pronom-table"})
        with urllib.request.urlopen(request, timeout=120) as response:
            path.write_bytes(response.read())
        time.sleep(0.2)
    try:
        tree = ElementTree.parse(path)
    except ElementTree.ParseError:
        return ""
    for element in tree.iter():
        if local(element.tag) == "FormatTypes" and element.text:
            return element.text.strip()
    return ""


def fill_format_types(formats: dict[str, Format], export_dirs: list[Path], registry_cache: Path | None) -> tuple[int, int, int]:
    """Gives every format its type: from the export where it has it, from
    the registry where `registry_cache` is given, else none. Returns how
    many came from each and how many have none."""
    exported = export_format_types(export_dirs)
    from_export = from_registry = none = 0
    missing = [p for p in formats if p not in exported]
    for index, puid in enumerate(sorted(formats)):
        fmt = formats[puid]
        if puid in exported:
            fmt.format_type = exported[puid]
            from_export += 1
        elif registry_cache is not None:
            fmt.format_type = registry_format_type(puid, registry_cache)
            from_registry += 1
            if from_registry % 50 == 0:
                print(f"  registry pages read: {from_registry} of {len(missing)}", flush=True)
        if not fmt.format_type:
            none += 1
    return from_export, from_registry, none


def write_tables(
    out: Path,
    formats: dict[str, Format],
    signatures: dict[str, list[tuple[str, str]]],
    containers: list[ContainerSignature],
    container_signatures: dict[str, list[tuple[str, str]]],
    triggers: list[tuple[str, str]],
    header: list[str],
) -> None:
    out.mkdir(parents=True, exist_ok=True)
    id_to_puid = {f.droid_id: f.puid for f in formats.values()}
    lead = [f"# {line}" for line in header] + [f"# {LICENCE}"]
    lines = lead + ["# puid\ttype\tcategory\tname\tversion\tmime\textensions\tsignatures\tpriority_over\tformat_type"]
    for puid in sorted(formats, key=puid_key):
        f = formats[puid]
        over = [id_to_puid[i] for i in f.priority_over_ids if i in id_to_puid]
        lines.append(
            "\t".join(
                [
                    f.puid,
                    f.slug(),
                    f.category(),
                    f.name,
                    f.version,
                    f.mime,
                    ",".join(f.extensions),
                    ",".join(f.signature_ids),
                    ",".join(over),
                    f.format_type,
                ]
            )
        )
    (out / "formats.tsv").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    lines = lead + ["# signature\tanchor\tsequence"]
    for sig_id in sorted(signatures, key=int):
        for anchor, text in signatures[sig_id]:
            lines.append(f"{sig_id}\t{anchor}\t{text}")
    (out / "signatures.tsv").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    lines = lead + [
        "# container\tid\tZIP|OLE2\tpuids\tdescription",
        "# file\tcontainer id\tpath\tsignatures",
        "# signature\tid\tanchor\tsequence",
        "# trigger\tZIP|OLE2\tpuid",
    ]
    for c in containers:
        lines.append(f"container\t{c.id}\t{c.container_type}\t{','.join(c.puids)}\t{c.description}")
        for path, ids in c.files:
            lines.append(f"file\t{c.id}\t{path}\t{','.join(ids)}")
    for sig_id in sorted(container_signatures, key=lambda s: tuple(int(part) for part in s[1:].split("."))):
        for anchor, text in container_signatures[sig_id]:
            lines.append(f"signature\t{sig_id}\t{anchor}\t{text}")
    for container_type, puid in triggers:
        lines.append(f"trigger\t{container_type}\t{puid}")
    (out / "containers.tsv").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")


def puid_key(puid: str) -> tuple[str, int]:
    prefix, _, number = puid.rpartition("/")
    return (prefix, int(number) if number.isdigit() else 0)


def sha256_of(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def fetch(url: str, dest: Path) -> Path:
    """`url` downloaded to `dest` where it is not there yet."""
    if dest.is_file():
        return dest
    dest.parent.mkdir(parents=True, exist_ok=True)
    print(f"fetching {url}", flush=True)
    request = urllib.request.Request(url, headers={"User-Agent": "trex-pronom-table"})
    with urllib.request.urlopen(request, timeout=300) as response:
        dest.write_bytes(response.read())
    return dest


def build(signature_path: Path, container_path: Path, export_dirs: list[Path], registry_cache: Path | None, out: Path, command: str) -> None:
    signatures, formats, version = read_signature_file(signature_path)
    containers, container_signatures, triggers, container_version = read_container_file(container_path)
    print(f"signature file V{version}: {len(formats)} formats, {len(signatures)} signatures; container file {container_path.name}: {len(containers)} signatures", flush=True)
    from_export, from_registry, none = fill_format_types(formats, export_dirs, registry_cache)
    print(f"format types: {from_export} from the export, {from_registry} from the registry, {none} with none", flush=True)
    header = [
        f"TREX's PRONOM table, written by tools/pronom_table.py ({command}).",
        f"Source: {signature_path.name} (version {version}, sha256 {sha256_of(signature_path)})",
        f"        {container_path.name} (version {container_version}, sha256 {sha256_of(container_path)})",
        "Format types from the PRONOM export and the registry's format pages.",
    ]
    write_tables(out, formats, signatures, containers, container_signatures, triggers, header)
    print(f"wrote {out / 'formats.tsv'}, {out / 'signatures.tsv'} and {out / 'containers.tsv'}", flush=True)


def check(skeleton_dir: Path) -> int:
    """Compares every compiled byte sequence with the export's own text for
    the same signature id; prints each difference and returns their
    count."""
    signature_path = next(skeleton_dir.glob("DROID_SignatureFile_V*.xml"))
    export = next(skeleton_dir.glob("pronom-export-*"))
    signatures, _formats, _version = read_signature_file(signature_path)
    expected: dict[str, list[tuple[str, str]]] = {}
    for path in list(export.glob("fmt/*.xml")) + list(export.glob("x-fmt/*.xml")):
        tree = ElementTree.parse(path)
        for signature in tree.iter():
            if local(signature.tag) != "InternalSignature":
                continue
            sig_id = child_text(signature, "SignatureID")
            sequences = []
            for seq in children(signature, "ByteSequence"):
                position = child_text(seq, "PositionType")
                offset = child_text(seq, "Offset")
                max_offset = child_text(seq, "MaxOffset")
                value = canonical(normalize_value(child_text(seq, "ByteSequenceValue")))
                # The export's maximum offset is the range past the offset;
                # the signature file writes the sum, the farthest start.
                low = int(offset) if offset else 0
                high = low + int(max_offset) if max_offset else low
                if position == "Absolute from BOF":
                    sequences.append(("BOF", canonical(gap(low, high) + value)))
                elif position == "Absolute from EOF":
                    sequences.append(("EOF", canonical(value + gap(low, high))))
                else:
                    # A gap at either end of a variable sequence says
                    # nothing about where it is, and the signature file
                    # leaves both out.
                    value = re.sub(r"\{[^}]*\}$", "", value)
                    value = re.sub(r"^\{(\d+)\}", lambda m: f"{{{m.group(1)}-*}}", value)
                    sequences.append(("VAR", canonical((gap(low, None) if low > 0 else "") + value)))
            expected[sig_id] = sequences
    unlisted = 0
    offsets = 0
    differences = 0
    compared = 0
    for sig_id, sequences in sorted(signatures.items(), key=lambda kv: int(kv[0])):
        want = expected.get(sig_id)
        if want is None:
            unlisted += 1
            continue
        compared += 1
        got = sorted((anchor, canonical(text)) for anchor, text in sequences)
        want = sorted(want)
        if got == want:
            continue
        if [(a, bytes_only(t)) for a, t in got] == [(a, bytes_only(t)) for a, t in want]:
            offsets += 1
            print(f"signature {sig_id}: the same bytes, the signature file's offsets: {got} against the export's {want}")
            continue
        differences += 1
        print(f"signature {sig_id}:")
        print(f"  compiled {got}")
        print(f"  export   {want}")
    print(f"{compared} signatures compared: {differences} read differently, {offsets} with the signature file's own offsets, {unlisted} signatures the export does not list")
    return differences


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Write TREX's PRONOM table from DROID's signature files.")
    parser.add_argument("--fetch", action="store_true", help=f"fetch V{SIGNATURE_VERSION} and the {CONTAINER_DATE} container file and write src/pronom")
    parser.add_argument("--version", type=int, default=SIGNATURE_VERSION, help="the signature file version to fetch")
    parser.add_argument("--container", default=CONTAINER_DATE, help="the container signature file date to fetch")
    parser.add_argument("--from-dir", type=Path, help="a directory holding a signature file, a container file and a PRONOM export, such as the corpus's skeleton source")
    parser.add_argument("--out", type=Path, help="where the three tables go")
    parser.add_argument("--check", type=Path, help="compare the compiled sequences of this directory's signature file with its export")
    parser.add_argument("--cache", type=Path, default=Path(__file__).resolve().parent.parent / "target" / "pronom", help="where fetched files and registry pages are kept")
    args = parser.parse_args(argv)
    root = Path(__file__).resolve().parent.parent
    if args.check is not None:
        return 1 if check(args.check) else 0
    if args.from_dir is not None:
        out = args.out or root / "src" / "pronom"
        signature_path = next(args.from_dir.glob("DROID_SignatureFile_V*.xml"))
        container_path = next(args.from_dir.glob("container-signature-*.xml"))
        export_dirs = list(args.from_dir.glob("pronom-export-*"))
        build(signature_path, container_path, export_dirs, None, out, f"--from-dir {args.from_dir.name}")
        return 0
    if args.fetch:
        out = args.out or root / "src" / "pronom"
        signature_path = fetch(SIGNATURE_URL.format(version=args.version), args.cache / f"DROID_SignatureFile_V{args.version}.xml")
        container_path = fetch(CONTAINER_URL.format(date=args.container), args.cache / f"container-signature-{args.container}.xml")
        export_dirs = list((root / "target" / "corpus").glob("skeleton-*/pronom-export-*"))
        build(signature_path, container_path, export_dirs, args.cache / "registry", out, f"--fetch --version {args.version} --container {args.container}")
        return 0
    parser.print_help()
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

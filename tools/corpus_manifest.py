"""Write tools/corpus.tsv: what each corpus file is, as its source says.

The expectation for a file comes from the source's own naming, never from
TREX's reading of it: file-type and small name each file by its extension,
and the PRONOM skeleton suite names each file by its PUID. A PUID, or an
extension the registry lists for a format it has a signature for, is named
as TREX's PRONOM table (src/pronom, written by tools/pronom_table.py) names
it: TREX's own type where TREX reads the format itself, else the format's
first extension, in the category the registry's format type gives, or
TREX's own where its detector reads the format. Where the standard library reads a format's
header, the fields it gives are expected too: Python's wave, zipfile,
tarfile and sqlite3 modules, and struct over the PNG, GIF, BMP, gzip, MIDI,
class and wasm headers. The JSON parsing test suite's files are named by
what Python's json module reads of them. A file the source names as a format neither TREX
nor the registry knows by its bytes is expected to read as no format TREX
knows.

The exceptions table holds the files whose bytes contradict their names,
each with the reason, reviewed by hand.

    python tools/corpus_manifest.py          # reads target/corpus, writes tools/corpus.tsv
    python tools/corpus_manifest.py --dir P  # a corpus elsewhere

Columns: source, path within the source, type, category, fields. A type of
`-` is a file of no format TREX knows; a category of `*` is any; the fields
are `name=value` pairs the detection must give, or empty.
"""

from __future__ import annotations

import argparse
import csv
import io
import math
import re
import sqlite3
import struct
import sys
import tarfile
import tempfile
import wave
import zipfile
from pathlib import Path

import json_oracle
from fetch_corpus import SOURCES, default_dir, source_dir

# The type and the category a file's extension names, for the formats TREX
# knows; `o` is an ELF object file and `reg` a UTF-16 registry export.
KNOWN = {
    "png": ("png", "image"),
    "apng": ("png", "image"),
    "gif": ("gif", "image"),
    "jpg": ("jpeg", "image"),
    "jpeg": ("jpeg", "image"),
    "bmp": ("bmp", "image"),
    "webp": ("webp", "image"),
    "svg": ("svg", "image"),
    "wav": ("wav", "audio"),
    "flac": ("flac", "audio"),
    "ogg": ("ogg", "audio"),
    "oga": ("ogg", "audio"),
    "opus": ("ogg", "audio"),
    "spx": ("ogg", "audio"),
    "ogv": ("ogg", "video"),
    "ogm": ("ogg", "video"),
    "ogx": ("ogg", "*"),
    "mid": ("midi", "music"),
    "midi": ("midi", "music"),
    "kar": ("midi", "music"),
    "rmi": ("rmi", "music"),
    "pdf": ("pdf", "document"),
    "gz": ("gzip", "compressed"),
    "bz2": ("bzip2", "compressed"),
    "xz": ("xz", "compressed"),
    "zst": ("zstd", "compressed"),
    "tar": ("tar", "archive"),
    "exe": ("pe", "executable"),
    "elf": ("elf", "executable"),
    "o": ("elf", "executable"),
    "macho": ("macho", "executable"),
    "class": ("class", "code"),
    "wasm": ("wasm", "code"),
    "sqlite": ("sqlite", "database"),
    "json": ("json", "text"),
    "yaml": ("yaml", "text"),
    "yml": ("yaml", "text"),
    "txt": ("-", "text"),
    "csv": ("csv", "text"),
    "log": ("log", "text"),
    "reg": ("utf-16le", "text"),
    "heic": ("heif", "image"),
    "heif": ("heif", "image"),
    "avif": ("avif", "image"),
    "cr3": ("cr3", "image"),
    "mp4": ("mp4", "video"),
    "m4v": ("mp4", "video"),
    "mov": ("mp4", "video"),
    "3gp": ("mp4", "video"),
    "3g2": ("mp4", "video"),
    "f4v": ("mp4", "video"),
    "f4p": ("mp4", "video"),
    "mj2": ("mj2", "video"),
    "jp2": ("jp2", "image"),
    "jpx": ("jp2", "image"),
    "jpm": ("jp2", "image"),
    "m4a": ("mp4", "audio"),
    "m4b": ("mp4", "audio"),
    "m4p": ("mp4", "audio"),
    "f4a": ("mp4", "audio"),
    "f4b": ("mp4", "audio"),
    "ttf": ("ttf", "font"),
    "otf": ("otf", "font"),
    "ttc": ("ttc", "font"),
    "woff": ("woff", "font"),
    "woff2": ("woff2", "font"),
    "eot": ("eot", "font"),
    "bpg": ("bpg", "image"),
    "flif": ("flif", "image"),
    "tif": ("tiff", "image"),
    "tiff": ("tiff", "image"),
    "nef": ("tiff", "image"),
    "dng": ("tiff", "image"),
    "cr2": ("tiff", "image"),
    "arw": ("tiff", "image"),
    "dcm": ("dicom", "image"),
    "icc": ("icc", "image"),
    "ar": ("ar", "archive"),
    "deb": ("ar", "archive"),
    "rar": ("rar", "archive"),
    "lz": ("lzip", "compressed"),
    "z": ("compress", "compressed"),
    "br": ("brotli", "compressed"),
    "ac3": ("ac3", "audio"),
    "dwg": ("dwg", "image"),
    "stl": ("stl", "model"),
    "ply": ("ply", "model"),
    "glb": ("glb", "model"),
    "gltf": ("gltf", "model"),
    "aif": ("aiff", "audio"),
    "aiff": ("aiff", "audio"),
    "aifc": ("aiff", "audio"),
    "mp3": ("mp3", "audio"),
    "mp2": ("mp2", "audio"),
    "mpa": ("mp2", "audio"),
    "mp1": ("mp1", "audio"),
    "mkv": ("mkv", "video"),
    "mka": ("mkv", "video"),
    "mk3d": ("mkv", "video"),
    "webm": ("webm", "video"),
    "avi": ("avi", "video"),
    "flv": ("flv", "video"),
    "ts": ("mpegts", "video"),
    "mts": ("mpegts", "video"),
    "m2ts": ("mpegts", "video"),
    "m2t": ("mpegts", "video"),
    "zip": ("zip", "archive"),
    "cfb": ("cfb", "archive"),
}

# Files whose bytes contradict their names, each with the reason: the type,
# the category and the fields to expect instead.
SUITE = "skeleton-suite-pronom-export-2017-09-20-sig-file-v92"
MOVED = "a skeleton of the 2017 suite the V125 signature file no longer names"
SHORT_LOG = "a container log of fewer lines than the twenty the log detector reads"
VARIED_LOG = "a container log whose messages vary, so fewer than six lines in ten are in a template two or more lines share"
EXCEPTIONS: dict[tuple[str, str], tuple[str, str, str, str]] = {
    ("small", "dosexecutable.exe"): ("exe", "data", "", "an MZ executable with no PE header, the registry's MS-DOS Executable"),
    ("small", "newexecutable.exe"): ("exe", "data", "", "an MZ executable whose header points at an NE header, the registry's MS-DOS Executable by its MZ mark"),
    ("small", "linearexecutable.exe"): ("exe", "data", "", "an MZ executable whose header points at an LX header, the registry's MS-DOS Executable by its MZ mark before the code detector reads its bytes"),
    ("small", "json.json"): ("-", "text", "", "the scalar 0, and a JSON document is an object or an array"),
    ("small", "pdf.pdf"): ("-", "text", "", "a header of %PDF-1. with no minor version"),
    ("small", "cobol.cob"): ("-", "text", "", "COBOL source; .cob is the registry's Caligari trueSpace format, whose signature it lacks"),
    ("small", "html-2.0.html"): ("-", "text", "", "a doctype written PUBLIC\" with no space before the quote, which the registry's HTML signatures need"),
    ("small", "html-3.2.html"): ("-", "text", "", "a doctype written PUBLIC\" with no space before the quote, which the registry's HTML signatures need"),
    ("small", "html-4.0-strict.html"): ("-", "text", "", "a doctype written PUBLIC\" with no space before the quote, which the registry's HTML signatures need"),
    ("small", "html-4.01-frameset.html"): ("-", "text", "", "a doctype written PUBLIC\" with no space before the quote, which the registry's HTML signatures need"),
    ("small", "html-4.01-strict.html"): ("-", "text", "", "a doctype written PUBLIC\" with no space before the quote, which the registry's HTML signatures need"),
    ("small", "html-4.01-transitional.html"): ("-", "text", "", "a doctype written PUBLIC\" with no space before the quote, which the registry's HTML signatures need"),
    ("small", "xhtml5.xhtml"): ("xml", "text", "", "an XHTML document with no doctype and no title, so neither of the registry's XHTML signatures names it, and it is the XML document it is"),
    ("small", "inform-6.inf"): ("-", "text", "", "Inform 6 source; .inf is the registry's Setup Information File, whose [Version] section it lacks"),
    ("small", "pbm.pbm"): ("-", "text", "", "a stub of eight bytes the registry's PBM signature does not match"),
    ("small", "pbmb.pbm"): ("pbmb", "data", "", "a binary PBM, P4, which the registry lists under pbmb with no format type, so data"),
    ("small", "pgm.pgm"): ("-", "text", "", "a stub of ten bytes the registry's PGM signature does not match"),
    ("small", "ppm.ppm"): ("ppm", "image", "", "an ASCII PPM, which the registry types as an image; the binary PPM it lists first has no type"),
    ("small", "rtf.rtf"): ("-", "text", "", "{\\rtf1} alone; the registry's RTF signatures need the character set that follows"),
    ("small", "whitespace.ws"): ("-", "text", "", "three line feeds; .ws is the registry's WordStar document, whose signature they are not"),
    ("small", "WindowsMediaVideo.wmv"): ("asf", "audio", "", "an ASF header with none of the streams the registry's Windows Media Video signature names, so the generic format, audio there"),
    ("file-type", "fixture/fixture-json.webp"): ("json", "text", "root=object depth=2", "a JSON document named .webp"),
    ("file-type", "fixture/fixture-v7.tar"): ("tar", "archive", "", "a V7 tar with no ustar magic; the registry's tar signature names it where TREX's own reader needs the magic, so it carries no entry fields"),
    ("file-type", "fixture/fixture-password-protected.xls"): ("docx", "document", "", "an encrypted Office document, fmt/494, whose EncryptionInfo and EncryptedPackage streams the registry's container signature names under its .xls name; the format's first extension in the registry is docx"),
    ("pngsuite", "xcrn0g04.png"): ("-", "data", "", "PngSuite's broken file with carriage returns added to the signature, so no PNG opens it"),
    ("pngsuite", "xlfn0g04.png"): ("-", "data", "", "PngSuite's broken file with line feeds added to the signature, so no PNG opens it"),
    ("pngsuite", "xs1n0g01.png"): ("-", "data", "", "PngSuite's broken file whose signature has its first byte wrong, so no PNG opens it"),
    ("pngsuite", "xs2n0g01.png"): ("-", "data", "", "PngSuite's broken file whose signature has its second byte wrong, so no PNG opens it"),
    ("pngsuite", "xs4n0g01.png"): ("-", "data", "", "PngSuite's broken file whose signature has its fourth byte wrong, so no PNG opens it"),
    ("pngsuite", "xs7n0g01.png"): ("-", "data", "", "PngSuite's broken file whose signature has its seventh byte wrong, so no PNG opens it"),
    ("giflib", "pic/sample.ico"): ("-", "text", "", "giflib's sample icon description, text lines of screen width, height and colors for its X11 viewer, not the Windows icon the registry lists under .ico"),
    ("file-type", "fixture/fixture-ascii.cpio"): ("-", "data", "", "an odc cpio archive opening 070707; the registry's cpio signature is the binary form's C7 71"),
    ("file-type", "fixture/fixture-id3v2.aac"): ("-", "data", "", "an ID3 tag before the ADTS frames, further than the registry's ADTS signature looks past it"),
    ("file-type", "fixture/fixture-hp1.jls"): ("jpeg", "image", "", "a JPEG-LS file, which opens with JPEG's start of image; the registry's JPEG-LS format has no signature, so its raw JPEG signature names it"),
    ("file-type", "fixture/fixture-hp2.jls"): ("jpeg", "image", "", "a JPEG-LS file, which opens with JPEG's start of image; the registry's JPEG-LS format has no signature, so its raw JPEG signature names it"),
    ("file-type", "fixture/fixture-hp3.jls"): ("jpeg", "image", "", "a JPEG-LS file, which opens with JPEG's start of image; the registry's JPEG-LS format has no signature, so its raw JPEG signature names it"),
    ("file-type", "fixture/fixture-normal.jls"): ("jpeg", "image", "", "a JPEG-LS file, which opens with JPEG's start of image; the registry's JPEG-LS format has no signature, so its raw JPEG signature names it"),
    ("file-type", "fixture/fixture-unicode-tests.dat"): ("-", "data", "", "a Windows registry hive, regf, which the registry has no signature for; .dat is a database extension there"),
    ("file-type", "fixture/fixture-utf8-bom.xml"): ("utf-8", "text", "", "XML behind a UTF-8 byte order mark, which TREX reads as the encoding first"),
    ("file-type", "fixture/fixture-vtt-eof.vtt"): ("-", "text", "", "the WebVTT header alone; the registry's signature needs a cue timing after it"),
    ("file-type", "fixture/fixture-vtt-linebreak.vtt"): ("-", "text", "", "a cue timing two bytes after the WebVTT header, where the registry's signature needs five or more"),
    ("file-type", "fixture/fixture-vtt-space.vtt"): ("-", "text", "", "a cue timing one byte after the WebVTT header, where the registry's signature needs five or more"),
    ("file-type", "fixture/fixture-vtt-tab.vtt"): ("-", "text", "", "a cue timing one byte after the WebVTT header, where the registry's signature needs five or more"),
    ("file-type", "fixture/fixture.fbx"): ("fmt-1009", "model", "", "a binary FBX, which the registry names fmt/1009 with no extension and types as a model; .fbx is the text form's extension there"),
    ("file-type", "fixture/fixture.key"): ("zip", "archive", "", "an iWork bundle cut short, with no end of central directory record, so the container signatures cannot open it"),
    ("file-type", "fixture/fixture.numbers"): ("zip", "archive", "", "an iWork bundle cut short, with no end of central directory record, so the container signatures cannot open it"),
    ("file-type", "fixture/fixture.pages"): ("zip", "archive", "", "an iWork bundle cut short, with no end of central directory record, so the container signatures cannot open it"),
    ("file-type", "fixture/fixture.mobi"): ("amr", "document", "", "a Mobipocket file that is also a Kindle eBook, which the registry gives priority and lists under amr first"),
    ("file-type", "fixture/fixture.mpg"): ("m1v", "video", "", "an MPEG-1 elementary stream, which the registry lists under m1v; .mpg is a second extension there"),
    ("file-type", "fixture/fixture2.mpg"): ("m1v", "video", "", "an MPEG-1 elementary stream, which the registry lists under m1v; .mpg is a second extension there"),
    ("file-type", "fixture/fixture.ps.mpg"): ("mpeg", "video", "", "an MPEG-1 program stream, which the registry lists under mpeg"),
    ("file-type", "fixture/fixture.sub.mpg"): ("-", "data", "", "an MPEG-2 program stream, a pack header of 0x44, which the registry's MPEG-2 signature does not match"),
    ("file-type", "fixture/fixture.ps"): ("-", "text", "", "PostScript opening %!PS with no %!PS-Adobe- version line, which the registry's signatures need"),
    ("file-type", "fixture/fixture.stl"): ("stl", "model", "", "an ASCII STL, a model; the text category is the EBU subtitle format's of the same extension"),
    ("file-type", "fixture/fixture.shp"): ("shp", "data", "", "an ESRI shapefile, which the registry types as GIS, so data; the 3D Studio shape file of the same extension is a model"),
    ("file-type", "fixture/fixture.vcf"): ("vcard", "text", "", "a vCard 3.0, which the registry lists under vcard before vcf; .vcf is also the Variant Call Format's"),
    ("file-type", "fixture/fixture.wmv.asf"): ("asf", "video", "", "Windows Media Video, which the registry lists under asf as video"),
    ("file-type", "fixture/fixture2.eps"): ("ai", "image", "", "an EPS with Adobe Illustrator 88's creator comment, which the registry's Illustrator signature names with priority over EPS"),
    ("skeleton", f"{SUITE}/fmt/fmt-1062-signature-id-1435.3fr"): ("-", "data", "", "its 3FR signature gained a second sequence since 2017, so only the generic TIFF signature, fmt/353, matches the stub, and the 3FR fragments outside that signature are not zero, so TREX's refusal of the zero directory offset stands"),
    ("skeleton", "skeleton-container-suite-20170920/ole2/fmt-442-container-signature-id-13000.vsd"): ("vsd", "image", "", "the generic Visio container signature is the Visio 2000-2002 and 2003-2010 signatures too, so the registry's priorities keep those two, and the first listed, x-fmt/258, is a vector image"),
    ("skeleton", "skeleton-container-suite-20170920/ole2/fmt-443-container-signature-id-13020.vsd"): ("vsd", "image", "", "the Visio 2003-2010 container signature is the Visio 2000-2002 signature too, and that format, x-fmt/258, is listed first as a vector image"),
    ("skeleton", "skeleton-container-suite-20170920/ole2/x-fmt-243-container-signature-id-4000.mpp"): ("cfb", "archive", "", "the V125 container signature reads the CompObj stream's bytes, which this 2017 stub leaves as zeros"),
    ("skeleton", "skeleton-container-suite-20170920/ole2/x-fmt-252-container-signature-id-5000.pub"): ("cfb", "archive", "", "the V125 container signature reads the Contents stream's bytes, where this 2017 stub holds the text 'File empty'"),
    ("skeleton", "skeleton-container-suite-20170920/ole2/x-fmt-253-container-signature-id-5010.pub"): ("cfb", "archive", "", "the V125 container signature reads the Contents stream's bytes, where this 2017 stub holds the text 'File empty'"),
    ("skeleton", "skeleton-container-suite-20170920/ole2/x-fmt-257-container-signature-id-5020.pub"): ("cfb", "archive", "", "the V125 container signature reads the Contents stream's bytes, where this 2017 stub holds the text 'File empty'"),
    ("skeleton", f"{SUITE}/fmt/fmt-123-signature-id-177.eps"): ("ps", "document", "", "read by the V125 signature file as PostScript 2.0, x-fmt/406; its EPS 2.0 signature moved since 2017"),
    ("skeleton", f"{SUITE}/fmt/fmt-134-signature-id-266.mp3"): ("-", "data", "", "an MP3 skeleton of the 2017 suite; the V125 signatures need ten frames in a row"),
    ("skeleton", f"{SUITE}/fmt/fmt-134-signature-id-267.mp3"): ("-", "data", "", "an MP3 skeleton of the 2017 suite; the V125 signatures need ten frames in a row"),
    ("skeleton", f"{SUITE}/fmt/fmt-134-signature-id-268.mp3"): ("-", "data", "", "an MP3 skeleton of the 2017 suite; the V125 signatures need ten frames in a row"),
    ("skeleton", f"{SUITE}/fmt/fmt-134-signature-id-269.mp3"): ("-", "data", "", "an MP3 skeleton of the 2017 suite; the V125 signatures need ten frames in a row"),
    ("skeleton", f"{SUITE}/fmt/fmt-134-signature-id-279.mp3"): ("-", "data", "", "an MP3 skeleton of the 2017 suite; the V125 signatures need ten frames in a row"),
    ("skeleton", f"{SUITE}/fmt/fmt-134-signature-id-280.mp3"): ("-", "data", "", "an MP3 skeleton of the 2017 suite; the V125 signatures need ten frames in a row"),
    ("skeleton", f"{SUITE}/fmt/fmt-134-signature-id-281.mp3"): ("-", "data", "", "an MP3 skeleton of the 2017 suite; the V125 signatures need ten frames in a row"),
    ("skeleton", f"{SUITE}/fmt/fmt-134-signature-id-282.mp3"): ("-", "data", "", "an MP3 skeleton of the 2017 suite; the V125 signatures need ten frames in a row"),
    ("skeleton", f"{SUITE}/fmt/fmt-435-signature-id-652.dxf"): ("-", "data", "", MOVED),
    ("skeleton", f"{SUITE}/fmt/fmt-532-signature-id-835.dxf"): ("-", "data", "", MOVED),
    ("skeleton", f"{SUITE}/fmt/fmt-470-signature-id-734.tbk"): ("-", "data", "", MOVED),
    ("skeleton", f"{SUITE}/fmt/fmt-61-signature-id-78.xls"): ("-", "data", "", MOVED),
    ("skeleton", f"{SUITE}/fmt/fmt-62-signature-id-78.xlw"): ("-", "data", "", MOVED),
    ("skeleton", f"{SUITE}/fmt/fmt-670-signature-id-1003.p7m"): ("-", "data", "", MOVED),
    ("skeleton", f"{SUITE}/x-fmt/x-fmt-106-signature-id-603.slk"): ("-", "text", "", MOVED),
    ("skeleton", f"{SUITE}/x-fmt/x-fmt-416-signature-id-339.hqx"): ("-", "text", "", MOVED),
    ("skeleton", f"{SUITE}/x-fmt/x-fmt-429-signature-id-471.mht"): ("-", "data", "", MOVED),
    ("skeleton", f"{SUITE}/x-fmt/x-fmt-66-signature-id-270.mdb"): ("-", "data", "", MOVED),
    ("skeleton", f"{SUITE}/fmt/fmt-651-signature-id-982.qct"): ("qcd", "document", "", "read by the V125 signature file as the QuarkXPress Data File, x-fmt/182, which it gives priority"),
    ("skeleton", f"{SUITE}/fmt/fmt-651-signature-id-983.qct"): ("qcd", "document", "", "read by the V125 signature file as the QuarkXPress Data File, x-fmt/182, which it gives priority"),
    ("skeleton", f"{SUITE}/fmt/fmt-652-signature-id-984.qct"): ("qcd", "document", "", "read by the V125 signature file as the QuarkXPress Data File, x-fmt/182, which it gives priority"),
    ("skeleton", f"{SUITE}/fmt/fmt-685-signature-id-1011.qxp"): ("qcd", "document", "", "read by the V125 signature file as the QuarkXPress Data File, x-fmt/182, which it gives priority"),
    ("skeleton", f"{SUITE}/fmt/fmt-685-signature-id-1012.qxp"): ("qcd", "document", "", "read by the V125 signature file as the QuarkXPress Data File, x-fmt/182, which it gives priority"),
    ("skeleton", f"{SUITE}/fmt/fmt-898-signature-id-1245.zif"): ("btf", "image", "", "read by the V125 signature file as BigTIFF, fmt/1917"),
    ("skeleton", f"{SUITE}/fmt/fmt-577-signature-id-919.ics"): ("tsv", "text", "", "a header of two tab-separated fields on two lines, which TREX's table reader reads first"),
    ("skeleton", f"{SUITE}/fmt/fmt-578-signature-id-920.ics"): ("tsv", "text", "", "a header of two tab-separated fields on two lines, which TREX's table reader reads first"),
    ("file-type", "fixture/fixture-win95.reg"): ("-", "text", "", "a REGEDIT4 export in ANSI text, not UTF-16"),
    ("file-type", "fixture/fixture.wasm"): ("-", "data", "", "a pre-release module of version 13; a module is version 1"),
    ("midi-tests", "midi/test-empty-file.mid"): ("empty", "data", "", "a file of no bytes, named as a MIDI file"),
    ("midi-tests", "midi/test-not-a-midi-file.mid"): ("-", "text", "", "the words `not a midi file`, named as a MIDI file"),
    ("skeleton", "skeleton-suite-pronom-export-2017-09-20-sig-file-v92/fmt/fmt-96-signature-id-990.htm"): ("utf-16le", "text", "encoding=utf-16le byte_order_mark=false", "the UTF-16 signature of HTML, which is UTF-16 text"),
    ("skeleton", "skeleton-suite-pronom-export-2017-09-20-sig-file-v92/x-fmt/x-fmt-451-signature-id-243.skb"): ("utf-16le", "text", "encoding=utf-16le byte_order_mark=true", "the model's UTF-16 header alone, which is UTF-16 text"),
    ("skeleton", "skeleton-suite-pronom-export-2017-09-20-sig-file-v92/fmt/fmt-318-signature-id-412.djvu"): ("base64", "encoded", "", "four bytes of the base64 alphabet whose decode is text; an input that short is either"),
    ("skeleton", "skeleton-suite-pronom-export-2017-09-20-sig-file-v92/fmt/fmt-336-signature-id-447.thn"): ("base64", "encoded", "", "four bytes of the base64 alphabet whose decode is text; an input that short is either"),
    ("skeleton", "skeleton-suite-pronom-export-2017-09-20-sig-file-v92/fmt/fmt-952-signature-id-1309.tta"): ("base64", "encoded", "", "four bytes of the base64 alphabet whose decode is text; an input that short is either"),
    ("skeleton", "skeleton-suite-pronom-export-2017-09-20-sig-file-v92/fmt/fmt-953-signature-id-1310.tta"): ("base64", "encoded", "", "four bytes of the base64 alphabet whose decode is text; an input that short is either"),
    ("skeleton", "skeleton-suite-pronom-export-2017-09-20-sig-file-v92/fmt/fmt-945-signature-id-1288.ogv"): ("ogg", "audio", "", "a page with no packet, so the stream's category is the default"),
    ("skeleton", "skeleton-suite-pronom-export-2017-09-20-sig-file-v92/fmt/fmt-945-signature-id-1289.ogv"): ("ogg", "audio", "", "a page with no packet, so the stream's category is the default"),
    ("flac", "faulty/06 - missing streaminfo metadata block.flac"): ("-", "data", "", "no stream info block first"),
    ("flac", "faulty/07 - other metadata blocks preceding streaminfo metadata block.flac"): ("-", "data", "", "another block before the stream info block"),
    ("flac", "uncommon/10 - file starting at frame header.flac"): ("-", "data", "", "no fLaC marker"),
    ("flac", "uncommon/11 - file starting with unparsable data.flac"): ("-", "data", "", "no fLaC marker"),
    ("loghub", "OpenStack/OpenStack_2k.log"): ("-", "text", "", "a log whose every line opens with the log file's own name, so no stamp or number leads it within the tokens the log detector reads"),
    ("loghub", "HPC/HPC_2k.log"): ("-", "text", "", "a log sample whose lines are out of time order: its lead, an entry number, goes down on 1,165 of its 1,999 steps, so it moves as no clock"),
    ("file-type", "fixture/fixture-mjpeg.mov"): ("mp4", "video", "", "a QuickTime movie with no ftyp atom, which the registry's QuickTime signature names where TREX's own reader needs the atom"),
    ("file-type", "fixture/fixture-moov.mov"): ("mp4", "video", "", "a QuickTime movie with no ftyp atom, which the registry's QuickTime signature names where TREX's own reader needs the atom"),
    ("file-type", "fixture/fixture.ttc"): ("-", "data", "", "the collection tag and one byte, five bytes in all"),
    ("small", "rar14.rar"): ("-", "data", "", "RAR 1.4, whose mark is RE~^, before the Rar! mark"),
    ("xz", "tests/files/bad-0-header_magic.xz"): ("-", "data", "", "xz's test file with one byte of the header magic wrong, so no xz opens it"),
    ("xz", "tests/files/bad-1-v1-magic-1.lz"): ("-", "data", "", "xz's lzip test file with the first magic byte wrong, so no lzip opens it"),
    ("xz", "tests/files/bad-1-v1-magic-2.lz"): ("-", "data", "", "xz's lzip test file with the fourth magic byte wrong, so no lzip opens it"),
    ("xz", "tests/files/bad-1-v1-dict-1.lz"): ("-", "data", "", "xz's lzip test file whose dictionary size byte codes under 4 KiB, which the lzip header check refuses"),
    ("xz", "tests/files/bad-1-v1-dict-2.lz"): ("-", "data", "", "xz's lzip test file whose dictionary size byte codes over 512 MiB, which the lzip header check refuses"),
    ("xz", "tests/files/unsupported-1-v234.lz"): ("-", "data", "", "xz's lzip test file with a version byte of 234, where the lzip header check takes 0 or 1"),
    ("lzip", "testsuite/fox_s11.lz"): ("-", "data", "", "lzip's test file whose dictionary size byte codes 2 KiB, under the 4 KiB the lzip header check takes"),
    ("lzip", "testsuite/fox_v2.lz"): ("-", "data", "", "lzip's test file with a version byte of 2, where the lzip header check takes 0 or 1"),
    ("bzip2", "sample1.ref"): ("dvi", "document", "", "bzip2's first sample as it is before compression, a TeX DVI file the registry names by its signature"),
    ("bzip2", "sample2.ref"): ("dvi", "document", "", "bzip2's second sample as it is before compression, a TeX DVI file the registry names by its signature"),
    ("zstd", "tests/golden-compression/huffman-compressed-larger"): ("zstd", "compressed", "", "a zstd frame the compressor's golden test takes as its input, named with no extension"),
    ("zstd", "tests/golden-compression/http"): ("xml", "text", "", "an XML document, a VAST ad response, that the compressor's golden test takes as its input, named with no extension"),
    ("brotli", "random_org_10k.bin"): ("random", "random", "", "ten thousand bytes from random.org, which TREX measures as random; .bin is the registry's extension for a format these bytes are not"),
    ("brotli", "compressed_file"): ("brotli", "compressed", "", "an input of the suite that is itself a brotli stream, the bytes of alice29.txt.compressed, which a whole decode names"),
    ("libtiff", "depth/summary.txt"): ("tsv", "text", "", "a list of the depth pictures, each line a file name and its description after a tab, a two-column table by TREX's column signals"),
    ("loghub", "HealthApp/HealthApp_2k.log"): ("csv", "text", "separator=bar columns=4 records=2000 header=false", "a log whose every line but one is four fields split at '|', a time, a component, a process and a message, so it reads whole as a table, and a log is measured only where no reading names a type"),
    ("jsontestsuite", "test_parsing/i_string_utf16BE_no_BOM.json"): ("utf-16be", "text", "encoding=utf-16be byte_order_mark=false", "a JSON array in UTF-16BE with no byte order mark, as its name says, which the strict UTF-16 decode reads, with the JSON inside it"),
    ("jsontestsuite", "test_parsing/i_string_utf16LE_no_BOM.json"): ("utf-16le", "text", "encoding=utf-16le byte_order_mark=false", "a JSON array in UTF-16LE with no byte order mark, as its name says, which the strict UTF-16 decode reads, with the JSON inside it"),
    ("loghub-hadoop", "application_1445062781478_0011/container_1445062781478_0011_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0011/container_1445062781478_0011_01_000014.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0012/container_1445062781478_0012_01_000003.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0012/container_1445062781478_0012_01_000005.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0012/container_1445062781478_0012_01_000007.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0012/container_1445062781478_0012_01_000010.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0012/container_1445062781478_0012_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0013/container_1445062781478_0013_01_000006.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0013/container_1445062781478_0013_01_000010.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0013/container_1445062781478_0013_02_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0013/container_1445062781478_0013_02_000016.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0014/container_1445062781478_0014_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0014/container_1445062781478_0014_01_000015.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0015/container_1445062781478_0015_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0016/container_1445062781478_0016_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0016/container_1445062781478_0016_01_000014.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0016/container_1445062781478_0016_01_000015.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0017/container_1445062781478_0017_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0017/container_1445062781478_0017_01_000015.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0018/container_1445062781478_0018_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0019/container_1445062781478_0019_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0019/container_1445062781478_0019_01_000015.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0020/container_1445062781478_0020_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0020/container_1445062781478_0020_01_000012.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0020/container_1445062781478_0020_01_000014.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0020/container_1445062781478_0020_01_000015.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445062781478_0020/container_1445062781478_0020_01_000016.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445076437777_0001/container_1445076437777_0001_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445076437777_0001/container_1445076437777_0001_02_000012.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445076437777_0001/container_1445076437777_0001_02_000013.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445076437777_0001/container_1445076437777_0001_02_000014.log"): ("-", "text", "", SHORT_LOG),
    ("loghub-hadoop", "application_1445076437777_0002/container_1445076437777_0002_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445076437777_0002/container_1445076437777_0002_01_000014.log"): ("-", "text", "", SHORT_LOG),
    ("loghub-hadoop", "application_1445076437777_0003/container_1445076437777_0003_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445076437777_0004/container_1445076437777_0004_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445076437777_0005/container_1445076437777_0005_01_000012.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445076437777_0005/container_1445076437777_0005_01_000016.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0003/container_1445087491445_0003_01_000014.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0003/container_1445087491445_0003_01_000015.log"): ("-", "text", "", SHORT_LOG),
    ("loghub-hadoop", "application_1445087491445_0003/container_1445087491445_0003_01_000020.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0004/container_1445087491445_0004_01_000012.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0004/container_1445087491445_0004_01_000014.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0004/container_1445087491445_0004_01_000019.log"): ("-", "text", "", SHORT_LOG),
    ("loghub-hadoop", "application_1445087491445_0004/container_1445087491445_0004_02_000006.log"): ("-", "text", "", SHORT_LOG),
    ("loghub-hadoop", "application_1445087491445_0004/container_1445087491445_0004_02_000007.log"): ("-", "text", "", SHORT_LOG),
    ("loghub-hadoop", "application_1445087491445_0005/container_1445087491445_0005_01_000009.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0005/container_1445087491445_0005_01_000010.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0005/container_1445087491445_0005_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0005/container_1445087491445_0005_01_000012.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0005/container_1445087491445_0005_01_000014.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0005/container_1445087491445_0005_01_000015.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0005/container_1445087491445_0005_01_000016.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0005/container_1445087491445_0005_01_000026.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0005/container_1445087491445_0005_01_000027.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0006/container_1445087491445_0006_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0007/container_1445087491445_0007_01_000009.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0008/container_1445087491445_0008_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0009/container_1445087491445_0009_01_000008.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0009/container_1445087491445_0009_01_000012.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0010/container_1445087491445_0010_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0010/container_1445087491445_0010_01_000013.log"): ("-", "text", "", SHORT_LOG),
    ("loghub-hadoop", "application_1445087491445_0010/container_1445087491445_0010_01_000014.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445087491445_0010/container_1445087491445_0010_01_000015.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445094324383_0003/container_1445094324383_0003_01_000005.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445094324383_0003/container_1445094324383_0003_01_000015.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445094324383_0003/container_1445094324383_0003_01_000016.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445094324383_0003/container_1445094324383_0003_01_000019.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445094324383_0004/container_1445094324383_0004_01_000006.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445094324383_0004/container_1445094324383_0004_01_000008.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445094324383_0004/container_1445094324383_0004_01_000012.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445094324383_0004/container_1445094324383_0004_01_000016.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445094324383_0004/container_1445094324383_0004_01_000019.log"): ("-", "text", "", SHORT_LOG),
    ("loghub-hadoop", "application_1445094324383_0005/container_1445094324383_0005_01_000012.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445094324383_0005/container_1445094324383_0005_01_000013.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445094324383_0005/container_1445094324383_0005_01_000014.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445094324383_0005/container_1445094324383_0005_01_000017.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445094324383_0005/container_1445094324383_0005_01_000018.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445144423722_0020/container_1445144423722_0020_02_000006.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445144423722_0020/container_1445144423722_0020_02_000010.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445144423722_0020/container_1445144423722_0020_02_000012.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445144423722_0020/container_1445144423722_0020_02_000017.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445144423722_0020/container_1445144423722_0020_02_000018.log"): ("-", "text", "", SHORT_LOG),
    ("loghub-hadoop", "application_1445144423722_0020/container_1445144423722_0020_02_000019.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445144423722_0021/container_1445144423722_0021_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445144423722_0021/container_1445144423722_0021_01_000013.log"): ("-", "text", "", SHORT_LOG),
    ("loghub-hadoop", "application_1445144423722_0022/container_1445144423722_0022_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445144423722_0023/container_1445144423722_0023_02_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445144423722_0024/container_1445144423722_0024_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445144423722_0024/container_1445144423722_0024_01_000013.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445175094696_0001/container_1445175094696_0001_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445175094696_0002/container_1445175094696_0002_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445175094696_0002/container_1445175094696_0002_01_000016.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445175094696_0002/container_1445175094696_0002_01_000017.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445175094696_0003/container_1445175094696_0003_01_000010.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445175094696_0003/container_1445175094696_0003_01_000015.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445175094696_0004/container_1445175094696_0004_01_000010.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445175094696_0005/container_1445175094696_0005_01_000010.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0001/container_1445182159119_0001_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0003/container_1445182159119_0003_01_000016.log"): ("-", "text", "", SHORT_LOG),
    ("loghub-hadoop", "application_1445182159119_0004/container_1445182159119_0004_01_000006.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0004/container_1445182159119_0004_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0004/container_1445182159119_0004_01_000014.log"): ("-", "text", "", SHORT_LOG),
    ("loghub-hadoop", "application_1445182159119_0011/container_1445182159119_0011_01_000009.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0011/container_1445182159119_0011_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0012/container_1445182159119_0012_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0012/container_1445182159119_0012_01_000013.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0013/container_1445182159119_0013_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0014/container_1445182159119_0014_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0014/container_1445182159119_0014_01_000015.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0015/container_1445182159119_0015_01_000007.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0015/container_1445182159119_0015_01_000008.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0015/container_1445182159119_0015_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0016/container_1445182159119_0016_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0017/container_1445182159119_0017_01_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0017/container_1445182159119_0017_01_000014.log"): ("-", "text", "", SHORT_LOG),
    ("loghub-hadoop", "application_1445182159119_0018/container_1445182159119_0018_01_000003.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0018/container_1445182159119_0018_02_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0019/container_1445182159119_0019_02_000011.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0019/container_1445182159119_0019_02_000013.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0019/container_1445182159119_0019_02_000014.log"): ("-", "text", "", VARIED_LOG),
    ("loghub-hadoop", "application_1445182159119_0019/container_1445182159119_0019_02_000015.log"): ("-", "text", "", SHORT_LOG),
    ("loghub-hadoop", "application_1445182159119_0020/container_1445182159119_0020_01_000013.log"): ("-", "text", "", VARIED_LOG),
}

GZIP_SYSTEMS = {
    0: "fat", 1: "amiga", 2: "vms", 3: "unix", 4: "vm/cms", 5: "atari", 6: "hpfs", 7: "macintosh", 8: "z-system",
    9: "cp/m", 10: "tops-20", 11: "ntfs", 12: "qdos", 13: "riscos",
}


def shown(name: str, value: object) -> str:
    """`name=value` as a detect line writes it: a text value holding a space,
    a quote, a backslash or a control character is quoted and escaped."""
    if isinstance(value, bool):
        return f"{name}={'true' if value else 'false'}"
    if isinstance(value, int):
        return f"{name}={value}"
    text = str(value)
    if text and all(not c.isspace() and c.isprintable() and c not in '"\\' for c in text):
        return f"{name}={text}"
    escaped = text.replace("\\", "\\\\").replace('"', '\\"')
    return f'{name}="{escaped}"'


def is_text(data: bytes) -> bool:
    """Well-formed UTF-8 whose control characters other than the whitespace
    ones and escape are fewer than 2% of its bytes, and where it holds any,
    whose entropy is 1 bit a byte at least, as TREX's measured rule reads
    text."""
    try:
        data.decode("utf-8")
    except UnicodeDecodeError:
        return False
    controls = sum(1 for b in data if b < 0x20 and b not in (9, 10, 11, 12, 13, 27))
    if controls == 0:
        return True
    counts = [0] * 256
    for b in data:
        counts[b] += 1
    entropy = -sum(c / len(data) * math.log2(c / len(data)) for c in counts if c)
    return controls < 0.02 * len(data) and entropy >= 1.0


def png_fields(data: bytes) -> str:
    width, height = struct.unpack(">II", data[16:24])
    return f"width={width} height={height}"


def gif_fields(data: bytes) -> str:
    width, height = struct.unpack("<HH", data[6:10])
    return f"width={width} height={height}"


def bmp_fields(data: bytes) -> str:
    header = struct.unpack("<I", data[14:18])[0]
    if header == 12:
        width, height, _, bits = struct.unpack("<HHHH", data[18:26])
    else:
        width, height, _, bits = struct.unpack("<iiHH", data[18:30])
    return f"width={abs(width)} height={abs(height)} bits_per_pixel={bits}"


def wav_fields(data: bytes) -> str:
    try:
        with wave.open(io.BytesIO(data)) as held:
            parts = [
                f"sample_rate={held.getframerate()}",
                f"channels={held.getnchannels()}",
                f"bits_per_sample={8 * held.getsampwidth()}",
                f"samples={held.getnframes()}",
            ]
    except (wave.Error, EOFError):
        return ""
    return " ".join(parts)


def zip_fields(data: bytes) -> str:
    """The entries the central directory counts, and the name in the first
    local file header where it has one."""
    try:
        with zipfile.ZipFile(io.BytesIO(data)) as held:
            infos = held.infolist()
    except zipfile.BadZipFile:
        return ""
    parts = [f"entries={len(infos)}"]
    if data[:4] == b"PK\x03\x04":
        length = struct.unpack("<H", data[26:28])[0]
        if length > 0:
            parts.append(shown("first_entry", data[30 : 30 + length].decode("utf-8", "replace")))
    return " ".join(parts)


def gzip_fields(data: bytes) -> str:
    return f"method=deflate operating_system={GZIP_SYSTEMS.get(data[9], 'unknown')}"


def tar_fields(data: bytes) -> str:
    try:
        with tarfile.open(fileobj=io.BytesIO(data)) as held:
            members = held.getmembers()
    except tarfile.TarError:
        return ""
    parts = [f"entries={len(members)}"]
    if members:
        parts.append(shown("first_entry", members[0].name))
    return " ".join(parts)


def sqlite_fields(data: bytes) -> str:
    with tempfile.NamedTemporaryFile(suffix=".sqlite", delete=False) as held:
        held.write(data)
        path = held.name
    try:
        connection = sqlite3.connect(path)
        try:
            page_size = connection.execute("PRAGMA page_size").fetchone()[0]
            encoding = connection.execute("PRAGMA encoding").fetchone()[0].lower()
        finally:
            connection.close()
    except sqlite3.DatabaseError:
        return ""
    finally:
        Path(path).unlink(missing_ok=True)
    return f"page_size={page_size} encoding={encoding}"


def class_fields(data: bytes) -> str:
    minor, major = struct.unpack(">HH", data[4:8])
    return f"version={major}.{minor}"


def wasm_fields(data: bytes) -> str:
    return f"version={struct.unpack('<I', data[4:8])[0]}"


def midi_fields(data: bytes) -> str:
    form, tracks, division = struct.unpack(">HHH", data[8:14])
    parts = [f"format={form}", f"tracks={tracks}"]
    if division < 0x8000:
        parts.append(f"ticks_per_beat={division}")
    return " ".join(parts)


def log_fields(data: bytes) -> str:
    """The lines a log holds, a last line without a line feed counted."""
    lines = data.count(b"\n") + (0 if not data or data.endswith(b"\n") else 1)
    return f"lines={lines}"


def table_fields(data: bytes, separator: str, name: str) -> str:
    """The separator, the fields most records hold and the records, as
    Python's csv module reads the table in its strict mode, a line that holds
    nothing no record."""
    rows = [row for row in csv.reader(io.StringIO(data.decode("utf-8"), newline=""), delimiter=separator, strict=True) if row]
    counts: dict[int, int] = {}
    for row in rows:
        counts[len(row)] = counts.get(len(row), 0) + 1
    columns = max(counts, key=lambda fields: (counts[fields], fields))
    return f"separator={name} columns={columns} records={len(rows)}"


def csv_fields(data: bytes) -> str:
    return table_fields(data, ",", "comma")


def tsv_fields(data: bytes) -> str:
    return table_fields(data, "\t", "tab")


FIELDS = {
    "log": log_fields,
    "csv": csv_fields,
    "tsv": tsv_fields,
    "png": png_fields,
    "gif": gif_fields,
    "bmp": bmp_fields,
    "wav": wav_fields,
    "zip": zip_fields,
    "gzip": gzip_fields,
    "tar": tar_fields,
    "sqlite": sqlite_fields,
    "class": class_fields,
    "wasm": wasm_fields,
    "midi": midi_fields,
}


def fields_of(kind: str, data: bytes) -> str:
    reader = FIELDS.get(kind)
    if reader is None:
        return ""
    try:
        return reader(data)
    except (struct.error, IndexError, csv.Error, UnicodeDecodeError):
        return ""


def structure(data: bytes) -> tuple[str, str]:
    """What no format TREX knows reads as: `empty` for no bytes, else `-`
    with the category text or data."""
    if not data:
        return ("empty", "data")
    return ("-", "text" if is_text(data) else "data")


def marked_text(data: bytes) -> tuple[str, str] | None:
    """The encoding a byte order mark declares, for a file its source names
    as text in that encoding."""
    marks = [
        (b"\xff\xfe\x00\x00", "utf-32le"),
        (b"\x00\x00\xfe\xff", "utf-32be"),
        (b"\xff\xfe", "utf-16le"),
        (b"\xfe\xff", "utf-16be"),
        (b"\xef\xbb\xbf", "utf-8"),
    ]
    for mark, encoding in marks:
        if data.startswith(mark):
            return (encoding, "text")
    return None


# The category TREX's own detector gives a type, which stays when the
# registry names the same format; a name the detectors give two categories
# (`ogg`) is left to the registry.
TREX_CATEGORIES: dict[str, str] = {}
for _kind, _category in KNOWN.values():
    if _category != "*" and TREX_CATEGORIES.setdefault(_kind, _category) != _category:
        TREX_CATEGORIES[_kind] = "*"
TREX_CATEGORIES = {kind: category for kind, category in TREX_CATEGORIES.items() if category != "*"}

CFB_MAGIC = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"


class Registry:
    """TREX's PRONOM table, src/pronom, which names each format by its PUID
    as detection does: its type, its category, and whether a byte signature
    or a ZIP container signature names it."""

    def __init__(self) -> None:
        table = Path(__file__).resolve().parent.parent / "src" / "pronom"
        # puid: (type, category, named by a byte signature, extensions)
        self.formats: dict[str, tuple[str, str, bool, list[str]]] = {}
        # puid: the PUIDs it has priority over
        self.over: dict[str, list[str]] = {}
        for line in (table / "formats.tsv").read_text(encoding="utf-8").splitlines():
            if not line or line.startswith("#"):
                continue
            puid, kind, category, _name, _version, _mime, extensions, signatures, over, _format_type = line.split("\t")
            self.formats[puid] = (kind, category, bool(signatures), [e.lower() for e in extensions.split(",") if e])
            self.over[puid] = [p for p in over.split(",") if p]
        zipped: set[str] = set()
        ole2d: set[str] = set()
        for line in (table / "containers.tsv").read_text(encoding="utf-8").splitlines():
            if line.startswith("container\t"):
                _tag, _id, kind, puids, _description = line.split("\t")
                named = zipped if kind == "ZIP" else ole2d
                named.update(p for p in puids.split(",") if p)
        # The formats TREX names by their bytes: those with a byte signature,
        # and those a container signature names over the members of a ZIP
        # archive or a Compound File.
        self.zipped = zipped
        self.ole2d = ole2d
        # The extensions of the formats an OLE2 container signature names.
        self.ole2_extensions: set[str] = {e for puid in ole2d if puid in self.formats for e in self.formats[puid][3]}
        self.by_bytes: set[str] = {puid for puid, (_, _, signed, _) in self.formats.items() if signed} | zipped | ole2d
        # extension: (type, category, named by a byte signature); a format
        # named by the extension itself comes before one that lists it
        # among others, so `.ppm` is the Portable Pixmap, not a format that
        # takes `ppm` as a second extension.
        self.by_extension: dict[str, tuple[str, str, bool]] = {}
        for first_only in (True, False):
            for puid in sorted(self.formats, key=puid_order):
                if puid not in self.by_bytes:
                    continue
                kind, category, signed, extensions = self.formats[puid]
                for extension in extensions[:1] if first_only else extensions:
                    self.by_extension.setdefault(extension, (kind, TREX_CATEGORIES.get(kind, category), signed))

    def by_puid(self, puid: str, data: bytes = b"") -> tuple[str, str]:
        """The type and the category a PUID names. A format the registry
        gives priority over one TREX reads itself, a GeoTIFF over a TIFF,
        a PDF/A over a PDF, is read by TREX's own detector first where the
        bytes pass that detector's header check, so it is that type."""
        kind, category, _signed, _extensions = self.formats[puid]
        if kind not in TREX_CATEGORIES and kind != "mp4":
            for under in self.over.get(puid, []):
                under_kind = self.formats.get(under, ("", "", False, []))[0]
                reads = TREX_READS.get(under_kind)
                if reads is not None and reads(data):
                    kind = under_kind
                    break
        if kind == "mp4":
            return ("mp4", mp4_category(data))
        return (kind, TREX_CATEGORIES.get(kind, category))


def tiff_reads(data: bytes) -> bool:
    return data[:4] in (b"II*\0", b"MM\0*") and len(data) >= 8 and struct.unpack("<I" if data[:2] == b"II" else ">I", data[4:8])[0] >= 8


def pdf_reads(data: bytes) -> bool:
    return data[:5] == b"%PDF-" and len(data) >= 8 and data[5:6].isdigit() and data[6:7] == b"." and data[7:8].isdigit()


def wav_reads(data: bytes) -> bool:
    return data[:4] == b"RIFF" and data[8:12] == b"WAVE"


def mp4_reads(data: bytes) -> bool:
    return len(data) >= 12 and data[4:8] == b"ftyp" and data[8:12].rstrip(b" \0") != b""


def zip_reads(data: bytes) -> bool:
    """Whether TREX's ZIP detector confirms the bytes: a local file header
    with a version at most 63 and a compression method ZIP defines."""
    methods = (0, 1, 2, 3, 4, 5, 6, 8, 9, 10, 12, 14, 18, 19, 20, 93, 94, 95, 96, 97, 98, 99)
    return data[:4] == b"PK\x03\x04" and len(data) >= 10 and struct.unpack("<H", data[4:6])[0] <= 63 and struct.unpack("<H", data[8:10])[0] in methods


# The header checks of the TREX detectors that the registry's formats
# specialize, so the manifest expects TREX's own type only where TREX's
# detector reads the bytes.
TREX_READS = {"tiff": tiff_reads, "pdf": pdf_reads, "wav": wav_reads, "mp4": mp4_reads}


def mp4_category(data: bytes) -> str:
    """The category TREX gives an ISO base media file, by its major brand:
    the audio brands are audio, the rest video."""
    brand = data[8:12].rstrip(b" \0") if data[4:8] == b"ftyp" else b""
    return "audio" if brand in (b"M4A", b"M4B", b"M4P", b"f4a", b"f4b", b"F4A", b"F4B") else "video"


def puid_order(puid: str) -> tuple[str, int]:
    prefix, _, number = puid.rpartition("/")
    return (prefix, int(number) if number.isdigit() else 0)


def by_name(path: Path, data: bytes, registry: Registry) -> tuple[str, str]:
    """The type and the category `path`'s name says: TREX's own type for an
    extension TREX reads itself, the registry's for one it has a signature
    for, `-` and the structure where it names neither."""
    if not data:
        return structure(data)
    name = path.name
    extension = name.rsplit(".", 1)[1].lower() if "." in name else name.lower()
    if "utf16" in name or extension == "reg":
        marked = marked_text(data)
        if marked is not None:
            return marked
    if data.startswith(CFB_MAGIC):
        # A Compound File is one whatever its name says. file-type names its
        # Compound File fixtures `<name>.<format>.cfb`, so the format's
        # extension is the one before `.cfb`. A Compound File whose extension
        # the registry names through an OLE2 container signature is that
        # format; any other is the Compound File it is.
        stem = name[: -len(".cfb")] if extension == "cfb" else name
        inner = stem.rsplit(".", 1)[1].lower() if "." in stem else extension
        if inner in registry.ole2_extensions and inner in registry.by_extension:
            kind, category, _signed = registry.by_extension[inner]
            return (kind, category)
        return KNOWN["cfb"]
    if extension in KNOWN:
        return KNOWN[extension]
    if name.startswith("macho"):
        return ("macho", "executable")
    if extension in registry.by_extension:
        kind, category, _signed = registry.by_extension[extension]
        if kind == "mp4":
            return ("mp4", mp4_category(data))
        return (kind, category)
    # A ZIP archive the registry names no further, an Android package or
    # an iWork document, is the archive it is.
    if data.startswith(b"PK\x03\x04"):
        return ("zip", "archive")
    return structure(data)


def named_rows(root: Path, source: str, registry: Registry) -> list[tuple[str, str, str, str, str]]:
    rows = []
    base = source_dir(root, source)
    for path in sorted(p for p in base.rglob("*") if p.is_file() and p.name != ".complete"):
        data = path.read_bytes()
        kind, category = by_name(path, data, registry)
        fields = fields_of(kind, data)
        rows.append((source, path.relative_to(base).as_posix(), kind, category, fields))
    return rows


def brotli_rows(root: Path, registry: Registry) -> list[tuple[str, str, str, str, str]]:
    """The rows of the brotli source, which names a compressed stream by the
    original's name with `.compressed` after it, and a variant with a number
    after that: a brotli stream where the original has bytes, and a file of no
    format TREX knows where it is empty, since a stream of no bytes names no
    format to a reader; the originals by their names."""
    base = source_dir(root, "brotli")
    rows = []
    for path in sorted(p for p in base.rglob("*") if p.is_file() and p.name != ".complete"):
        data = path.read_bytes()
        if ".compressed" in path.name:
            original = base / path.name.split(".compressed", 1)[0]
            kind, category = ("brotli", "compressed") if original.stat().st_size else structure(data)
        else:
            kind, category = by_name(path, data, registry)
        rows.append(("brotli", path.relative_to(base).as_posix(), kind, category, fields_of(kind, data)))
    return rows


def typed_rows(root: Path, source: str, kind: str, category: str) -> list[tuple[str, str, str, str, str]]:
    """The rows of a source whose every file its source names as one format:
    the ripgrep releases are gzip tarballs and the SQLite samples databases."""
    rows = []
    base = source_dir(root, source)
    for path in sorted(p for p in base.rglob("*") if p.is_file() and p.name != ".complete"):
        rows.append((source, path.relative_to(base).as_posix(), kind, category, fields_of(kind, path.read_bytes())))
    return rows


def skeleton_rows(root: Path, registry: Registry) -> list[tuple[str, str, str, str, str]]:
    """Each skeleton as its PUID names it. An OLE2 container skeleton is the
    format its container signature names through the Compound File's
    streams, or the Compound File it is where the shipped table no longer
    holds a container signature for its PUID. A byte-signature skeleton of a
    ZIP-based format is the ZIP archive TREX's own detector confirms: the
    format's byte signature alone ranks under that reading, and its
    container signature, which would confirm it, has no members to read
    here."""
    base = source_dir(root, "skeleton")
    rows = []
    puid_of = re.compile(r"^(x-fmt|fmt)-(\d+)-(container-)?signature-id-\d+")
    for path in sorted(p for p in base.rglob("*") if p.is_file() and p.suffix.lower() not in (".xml", "") and p.name != ".complete"):
        match = puid_of.match(path.name)
        if match is None:
            continue
        puid = f"{match.group(1)}/{match.group(2)}"
        if path.parent.name == "ole2" and puid not in registry.ole2d:
            rows.append(("skeleton", path.relative_to(base).as_posix(), "cfb", "archive", ""))
            continue
        data = path.read_bytes()
        kind, category = registry.by_puid(puid, data)
        if path.parent.parent.name == SUITE and kind not in TREX_CATEGORIES and zip_reads(data):
            kind, category = ("zip", "archive")
        rows.append(("skeleton", path.relative_to(base).as_posix(), kind, category, ""))
    return rows


def flac_rows(root: Path) -> list[tuple[str, str, str, str, str]]:
    base = source_dir(root, "flac")
    rows = []
    for path in sorted(p for p in base.rglob("*.flac") if p.is_file()):
        rows.append(("flac", path.relative_to(base).as_posix(), "flac", "audio", ""))
    return rows


def json_suite_rows(root: Path) -> list[tuple[str, str, str, str, str]]:
    """The rows of the JSON parsing test suite, which names each file of
    test_parsing by what a parser must do with it, y_ read it, n_ refuse it
    and i_ either, and holds in test_transform texts parsers read
    differently. Python's json module, read as tools/json_oracle.py reads
    with it, decides each row: a text whose root is an object or an array is
    JSON, with its root and depth as fields; a text whose root is a scalar,
    which detection does not name JSON, and a file Python refuses are no
    format TREX knows, or text in the encoding a byte order mark declares. A
    y_ file Python refuses, or an n_ file it reads, stops the manifest: the
    suite and the oracle disagree there."""
    base = source_dir(root, "jsontestsuite")
    rows = []
    for path in sorted(p for p in base.rglob("*") if p.is_file() and p.name != ".complete"):
        data = path.read_bytes()
        name = path.relative_to(base).as_posix()
        try:
            value = json_oracle.read_text(data)
        except (ValueError, RecursionError) as refused:
            if path.name.startswith("y_"):
                raise SystemExit(f"jsontestsuite/{name}: the suite says a parser reads it, and Python's json refuses it: {refused}") from refused
            rows.append(("jsontestsuite", name, *(marked_text(data) or structure(data)), ""))
            continue
        if path.name.startswith("n_"):
            raise SystemExit(f"jsontestsuite/{name}: the suite says a parser refuses it, and Python's json reads it")
        kind = json_oracle.kind_of(value)
        if kind in ("object", "array"):
            rows.append(("jsontestsuite", name, "json", "text", f"root={kind} depth={json_oracle.depth_of(value)}"))
        else:
            rows.append(("jsontestsuite", name, *structure(data), ""))
    return rows


# The sources whose every table opens with a header row, as each says:
# csv-spectrum's expected readings key every row by the first row's names,
# and every loghub table's first line names its columns.
HEADED = ("csv-spectrum", "loghub")


def headed(row: tuple[str, str, str, str, str]) -> tuple[str, str, str, str, str]:
    """`row` with `header=true` among its fields where its source says the
    table opens with a header."""
    source, path, kind, category, fields = row
    if source in HEADED and kind == "csv" and (source, path) not in EXCEPTIONS:
        fields = f"{fields} header=true".strip()
    return (source, path, kind, category, fields)


def random_rows(root: Path) -> list[tuple[str, str, str, str, str]]:
    """The random source's one file, which its source says is random bytes."""
    base = source_dir(root, "random")
    return [("random", path.relative_to(base).as_posix(), "random", "random", "") for path in sorted(base.glob("*.bin"))]


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Write tools/corpus.tsv from the corpus's own naming.")
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    args = parser.parse_args(argv)
    for name in SOURCES:
        if not (source_dir(args.dir, name) / ".complete").is_file():
            raise SystemExit(f"{source_dir(args.dir, name)} is absent; run python tools/fetch_corpus.py first")
    registry = Registry()
    rows = (
        named_rows(args.dir, "file-type", registry)
        + named_rows(args.dir, "small", registry)
        + named_rows(args.dir, "pngsuite", registry)
        + named_rows(args.dir, "giflib", registry)
        + named_rows(args.dir, "libjpeg-turbo", registry)
        + named_rows(args.dir, "libtiff", registry)
        + named_rows(args.dir, "xz", registry)
        + named_rows(args.dir, "bzip2", registry)
        + named_rows(args.dir, "zstd", registry)
        + brotli_rows(args.dir, registry)
        + named_rows(args.dir, "lzip", registry)
        + skeleton_rows(args.dir, registry)
        + flac_rows(args.dir)
        + named_rows(args.dir, "loghub", registry)
        + named_rows(args.dir, "loghub-hadoop", registry)
        + random_rows(args.dir)
        + typed_rows(args.dir, "rg-arm64", "gzip", "compressed")
        + typed_rows(args.dir, "rg-x86-64", "gzip", "compressed")
        + typed_rows(args.dir, "rg-x86", "gzip", "compressed")
        + [row for name in SOURCES if name.startswith("sqlite-") for row in typed_rows(args.dir, name, "sqlite", "database")]
        + typed_rows(args.dir, "chinook", "sqlite", "database")
        + named_rows(args.dir, "midi-tests", registry)
        + [row for name in SOURCES if name.startswith("mutopia-") for row in named_rows(args.dir, name, registry)]
        + json_suite_rows(args.dir)
        + named_rows(args.dir, "csv-spectrum", registry)
        + named_rows(args.dir, "schemastore", registry)
    )
    rows = [headed(row) for row in rows]
    out = [
        "# What each corpus file is, as its source says; written by tools/corpus_manifest.py.",
        "# Columns: source, path, type (- for no format TREX knows), category (* for any), fields.",
    ]
    for name, source in SOURCES.items():
        out.append(f"#dir\t{name}\t{name}-{source['pin']}")
    for source, path, kind, category, fields in rows:
        exception = EXCEPTIONS.get((source, path))
        if exception is not None:
            kind, category, fields, _ = exception
        out.append("\t".join((source, path, kind, category, fields)))
    target = Path(__file__).resolve().parent / "corpus.tsv"
    target.write_text("\n".join(out) + "\n", encoding="utf-8", newline="\n")
    print(f"{len(rows)} rows written to {target}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

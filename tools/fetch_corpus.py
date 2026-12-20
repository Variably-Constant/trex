"""Fetch the real-file corpus the detection tests read.

Forty-nine public sources, each pinned to a commit, a release or a file and
checked against its SHA-256, are downloaded and extracted under
target/corpus, one directory a source, named <source>-<pin>. A source
already extracted is left alone unless --force asks for it again. The
detection test in src/detect.rs reads the corpus from the same directory,
or from the one TREX_CORPUS names, and fails naming this script when it is
absent. After the sources, tools/sqlite_oracle.py writes under
target/corpus/oracle what the SQLite engine reads from each database the
corpus holds, for the rows cut's tests, tools/midi_oracle.py what the mido
library reads from each MIDI file, for the events cut's, tools/cfb_oracle.py
what olefile reads from each Compound File, for the cfb walk's,
tools/png_oracle.py what Pillow reads from each PNG, for the png lens's,
tools/gif_oracle.py what Pillow reads from each frame of each GIF, for the
gif lens's, tools/jpeg_oracle.py what Pillow and imagecodecs read from each
JPEG, for the jpeg lens's, tools/tiff_oracle.py what Pillow, tifffile and
imagecodecs read from each directory of each TIFF, for the tiff lens's, and
tools/compressed_oracle.py what Python's lzma and bz2 modules and the
zstandard, brotli, unlzw3 and py7zr packages decode from each xz, lzip,
LZMA-alone, bzip2, zstd, brotli and compress stream and each 7z archive,
for the compressed lenses', tools/audio_oracle.py what soundfile reads
from each AIFF and FLAC file, for the aiff and flac lenses', and
tools/container_oracle.py what ffmpeg's demuxers read through PyAV from
each MP3, Matroska, WebM, AVI, FLV and MPEG transport stream, for the
container detectors', tools/time_oracle.py the time line's made fixtures and
the packet times PyAV, the silent runs soundfile and the log stamps Python's
datetime read from them and from the corpus's timed files, for the time
line's, tools/json_oracle.py what Python's json module reads
from each JSON text and from JSON Lines files written from the JSON suite,
for the json and jsonl cuts', tools/csv_oracle.py what its csv module reads
from each table and from the tables written from them, for the csv cut's,
tools/xml_oracle.py what its xml.etree reads over expat from each XML
document, the conformance suite's with its catalog, for the xml cut's,
tools/yaml_oracle.py what PyYAML reads from each YAML stream and the YAML
suite's own JSON of each test, for the yaml cut's,
tools/raw_regex_oracle.py what its re module finds for each raw search over
each of its inputs, for the raw search's, tools/can_oracle.py what cantools
reads, scaling off, of each signal of each frame of a candump log under its
DBC, for the candump lens's and the bits cut's, tools/grep_oracle.py what GNU
grep prints for each command line, the host's grep and, for an input holding
a NUL or a byte that is not UTF-8, a GNU grep 3.12 it builds under
target/corpus/tools once, for trex grep's, and tools/case_folding_oracle.py
what Python's str.casefold folds each character to, for the case foldings'.
tools/pronom_table.py writes TREX's PRONOM tables from the skeleton suite's
own signature files, so the tests read each skeleton through the table it
was made from.

    python tools/fetch_corpus.py                 every source
    python tools/fetch_corpus.py --only small    one source, repeatable
    python tools/fetch_corpus.py --no-oracles    the sources alone, no oracle written
    python tools/fetch_corpus.py --dir PATH      another directory

Sources:
  file-type  sindresorhus/file-type, MIT: fixture/, about 270 real files,
             one or more a type, across every category (68.7 MB).
  small      mathiasbynens/small, the author's copyright waiver: the
             smallest valid file of about a hundred formats (19 KB).
  pngsuite   Willem van Schaik's PngSuite of 2017-07-19, free to use and
             distribute: 176 PNGs over every color type, bit depth,
             interlace mode, filter and palette, with fourteen files broken
             on purpose, in their signature, header, checksums, color type
             or depth (68 KB).
  giflib     giflib 5.2.2's pic/ directory from Debian's source pool, the
             MIT licence: eight GIFs, among them an animation of 33
             interlaced frames with comments, one of six frames with a
             local color table, transparency and a loop count, a
             transparent interlaced image, and GIF87a images (447 KB).
  libjpeg-turbo
             libjpeg-turbo 3.1.1's testimages/ directory, the IJG and
             3-clause BSD licences: a baseline JPEG at 4:2:0 with its PPM
             original, the same image coded with the arithmetic coder and
             with twelve-bit samples, 16-bit PPM and PGM references, BMP
             images and ICC profiles (2.5 MB).
  libtiff    libtiff's test pictures, pics-3.8.0 from the OSGeo download
             site, the libtiff licence with the depth series in the public
             domain: sixty TIFFs over PackBits, LZW, Deflate, CCITT Group 3,
             old and new JPEG, SGILog and ThunderScan compression, strips and
             tiles, contiguous and planar samples, palette, YCbCr and CMYK
             color, and samples of one to thirty-two bits and sixty-four-bit
             floats, with a raw Group 3 fax file (3.4 MB).
  jsontestsuite
             nst/JSONTestSuite, MIT: test_parsing, 318 files, 95 a parser
             must read, 188 it must refuse and 35 it may read either way,
             and test_transform, 22 files parsers read differently (347 KB).
  csv-spectrum
             max-mapper/csv-spectrum, BSD-2-Clause: csvs/, twelve tables,
             each opening with a header row, over the quoting cases RFC 4180
             names (541 bytes).
  xmlts      the W3C XML conformance test suite of 2013-09-23, which the W3C
             XML Core Working Group keeps, each contributor's tests under
             its own copyright notice, Sun's, James Clark's, Fuji Xerox's,
             NIST's and OASIS's, IBM's and the University of Edinburgh's:
             2585 tests over XML 1.0 and 1.1 and Namespaces in XML, each
             valid, invalid, not well-formed or an error by its catalog
             (2.6 MB).
  yaml-test-suite
             yaml/yaml-test-suite's data release of 2022-01-17, MIT: 402
             tests, each with its input, the events a parser gives, the
             JSON it loads as where it has one, and a mark on the 94 a
             parser must refuse (92 KB).
  schemastore
             SchemaStore/schemastore, Apache-2.0: the YAML of src/test and
             src/negative_test, 932 real configuration files over 233
             schemas, 63 GitHub workflows among them, that meet or break
             their schema and are YAML either way (1.4 MB).
  whatwg-encoding
             whatwg/encoding, CC BY 4.0: the Encoding Standard's
             indexes.json and encodings.json, the index table of every
             legacy encoding and the labels that name each encoding
             (527 KB).
  unicode-ebcdic
             the Unicode Consortium's mappings of the EBCDIC code pages 037,
             500, 875 and 1026, version 2.00, under the Unicode License v3:
             each page's bytes as Unicode, one file a page (35 KB).
  unicode-casefolding
             the Unicode Consortium's CaseFolding.txt of Unicode 18.0.0,
             under the Unicode License v3: each character that folds, with
             what it folds to by simple and by full case folding (88 KB).
  xz         XZ Utils 5.6.3's tests/files directory from the tukaani-project
             release tag, the BSD Zero Clause License: ninety-five files
             for a decoder's edges, most made by hand in a hex editor, each
             named good, bad or unsupported for what it tests: .xz streams
             with every check type, empty, concatenated and padded streams,
             LZMA2 chunks of every kind, the delta, PowerPC and ARM64
             filters, block headers and indexes broken one field at a
             time, with LZMA-alone and lzip files beside them, and the
             README that describes each (78 KB).
  bzip2      bzip2 1.0.8's three sample files from sourceware.org, the
             bzip2 licence: two TeX DVI files and a text file as .bz2 with
             their .ref originals, the text one compressing 120 KB into
             235 bytes (538 KB).
  zstd       zstd 1.5.6's tests/golden-* directories from the facebook/zstd
             release tag, the BSD licence: four frames read for their
             bytes, a 128 KB block, an empty block, an RLE first block and
             a block of zero sequences, two frames broken on purpose, four
             inputs the compressor's golden tests round-trip, and a
             dictionary missing symbols (596 KB).
  brotli     google/brotli's tests/testdata at v1.0.9, MIT, fetched file by
             file since the release tarballs leave it out: thirty-one
             originals with their .compressed streams, among them the
             Canterbury texts alice29, asyoulik, lcet10 and plrabn12, the
             empty stream in nineteen framings, backward references of
             65536, random bytes stored as they are, and 256 KB of zeros;
             bb.binast, 12 MB of BinAST, is left out (3.1 MB).
  lzip       lzip 1.24's testsuite from GNU Savannah, GPLv2 or later: the
             fox sentence as .lz with a bad CRC, a zero CRC, a wrong
             dictionary size, a wrong data size, a wrong member size, a
             version 2 member and six members, with and without trailing
             data, test.txt with its .lz, and an .lz of an empty member
             (77 KB).
  skeleton   the PRONOM skeleton test suite v92, zlib licence, Zenodo
             record 1004423: a header-only skeleton for every byte
             signature in the PRONOM registry, the container skeletons,
             and the DROID signature file that names each PUID (2.7 MB).
  flac       ietf-wg-cellar/flac-test-files, CC0: FLAC files in three
             groups, subset, uncommon and faulty (210 MB).
  loghub     logpai/loghub, the Loghub licence: sixteen systems' real log
             samples of 2000 lines each, with their template tables as CSV
             (11 MB).
  loghub-hadoop
             Loghub's full Hadoop logs, Zenodo record 8196385 (version v8),
             CC BY 4.0, whose authors ask users to name logpai/loghub and
             cite the Loghub paper: 978 container logs from 55 runs of
             WordCount and PageRank on a Hadoop cluster, normal and with
             failures injected, 129 of them with Java stack traces under
             stamped lines, and a README and the list of abnormal runs
             (48.6 MB).
  random     the Internet Archive item MiB_Random_Data, public domain: one
             mebibyte of bytes random.org drew from atmospheric noise on
             2010-01-01 (1 MB).
  rg-arm64   BurntSushi/ripgrep's 14.1.1 release tarball for
             aarch64-unknown-linux-gnu, MIT or Unlicense: a gzip tar holding
             one static ELF of real arm64 machine code, kept as the tarball
             so the container walk reads it (2 MB).
  rg-x86-64  the same release for x86_64-unknown-linux-musl: a static ELF of
             x86-64 code (2.6 MB).
  rg-x86     the same release for i686-unknown-linux-gnu: a static ELF of
             32-bit x86 code (2.4 MB).
  sqlite-demo01, sqlite-multilinetext, sqlite-ssb, sqlite-kjv-u8,
  sqlite-kjv-u16be, sqlite-manyblobs, sqlite-wal-be, sqlite-wal-le
             SQLite's own sample database files, sqlite.org/test-dbs at
             check-in c87c1f6575, public domain, one file a source since
             the repository's tarball needs a login: a Fossil repository
             with WITHOUT ROWID tables, FTS shadow tables and blobs (504 KB);
             text holding line breaks (632 KB); the star schema benchmark
             with a WITHOUT ROWID table of 60176 rows (4.1 MB); the King
             James Bible in UTF-8 (4.7 MB) and in UTF-16BE (8.5 MB), the
             same text twice; blobs over 512-byte pages, so overflow chains
             (17.4 MB); and two 4 KB databases in WAL mode written on a
             big-endian and a little-endian host.
  chinook    lerocha/chinook-database's Chinook_Sqlite.sqlite at v1.4.5,
             MIT: the Chinook sample database of eleven tables (1 MB).
  midi-tests jazz-soft/test-midi-files, MIT: the midi/ directory of 77
             Standard MIDI Files for a reader's edges, formats 0, 1 and 2,
             running status, delta times of two to four bytes, an SMPTE
             offset, system exclusive and registered parameter messages,
             karaoke text, tempo tracks, and files that are corrupt, empty,
             or hold messages a file is not meant to (248 KB).
  mutopia-bwv846, mutopia-cherubic, mutopia-easter
             the Mutopia Project, public domain, one file a source: Bach's
             prelude in C from the first book of the Well-Tempered Clavier
             (BWV 846, 4.7 KB, three tracks), Alyabyev's Cherubic Hymn for
             four voices (5.7 KB, five tracks) and an anonymous Easter hymn
             for four voices (2.8 KB, four tracks), each a format 1 file
             LilyPond wrote with tempo, time signature, key signature and
             track name events.
  kuksa-can  eclipse-kuksa/kuksa-can-provider at commit 4133db0, Apache-2.0,
             its DBC from Josh Wardell's model3dbc, MIT: two candump -l
             traces of a 2018 Tesla Model 3, candump.log, 191831 frames of
             three messages (9.2 MB), and candump-2021-12-08_151848.log.xz,
             3697075 frames of classic CAN, kept xz-compressed (16.4 MB,
             164 MB as text), and Model3CAN.dbc, the database both are
             decoded under (322 KB).
  trimesh    mikedh/trimesh at the commit of its 5.2.1 release, MIT:
             models/, the 228 files trimesh's own tests read, among them 30
             PLY, 28 STL, 15 GLB and 4 glTF files beside OBJ, OFF, 3MF, DAE,
             STEP and DXF models (29.2 MB).
  pydicom    pydicom at the commit of its 3.0.2 release, MIT:
             src/pydicom/data/test_files, 176 files, 163 of them DICOM files
             with a preamble, over implicit and explicit VR in either byte
             order, deflated data sets, and frames in RLE, JPEG baseline,
             extended and lossless, JPEG-LS, JPEG 2000 and HTJ2K (2.6 MB).
  pydicom-data
             pydicom/pydicom-data, MIT: data_store/data, the 85 larger test
             files pydicom fetches when a test asks for one, 80 of them with
             a preamble (59.4 MB).
  dcm-qa-nih, dcm-qa-ts, dcm-qa-12bit, dcm-qa-jpg, dcm-qa-me
             five of the validation sets dcm2niix is tested on, from Chris
             Rorden's neurolabusc repositories, each kept to its In/
             directory and its Ref/ directory, the NIfTI and JSON sidecars
             dcm2niix wrote from In/: 608 slices of GE and Siemens MRI
             series (16.8 MB, Ref/ 5.4 MB, BSD 2-Clause); one image in nine
             files, implicit and explicit VR little-endian, explicit
             big-endian, RLE, JPEG lossless, JPEG-LS and JPEG 2000 (2.6 MB,
             Ref/ 2.6 MB, BSD 2-Clause); three images of 12 stored bits,
             signed and unsigned (1.1 MB, Ref/ 0.9 MB, BSD 2-Clause); 14 JPEG
             baseline, extended and lossless images with the pixel values
             dcmtk and GDCM expect (4.3 MB, Ref/ 3.8 MB, CC0); and 114 slices
             of multi-echo field maps and fMRI (17.2 MB, Ref/ 2.4 MB, the BSD
             licence).
"""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import io
import shutil
import subprocess
import sys
import tarfile
import urllib.request
import zipfile
from pathlib import Path

SOURCES = {
    "file-type": {
        "pin": "7702ad1",
        "url": "https://codeload.github.com/sindresorhus/file-type/tar.gz/7702ad14ed70a1985d059c0988b7af1c41ce9473",
        "sha256": "393257b367e569c3f7d865ff51d89fba1b56717e3ad62ad6fe65cdeda68b53db",
        "kind": "tar",
        "keep": "fixture/",
    },
    "small": {
        "pin": "267b39f",
        "url": "https://codeload.github.com/mathiasbynens/small/tar.gz/267b39f682598eebb0dafe7590b1504be79b5cad",
        "sha256": "b59cc8af3f0f4558909fba464b98073d24a09c4afb23250d30c43265514cb4c8",
        "kind": "tar",
        "keep": "",
    },
    "skeleton": {
        "pin": "v92",
        "url": "https://zenodo.org/api/records/1004423/files/skeleton-test-suite-2017-09-20-sig-file-v92.zip/content",
        "sha256": "955068ebc37f174bb5fccf8b04afa5c7ae788f30d2ad2fd442950958f4fa6a45",
        "kind": "zip",
        "keep": "",
    },
    "flac": {
        "pin": "aa7b0c6",
        "url": "https://codeload.github.com/ietf-wg-cellar/flac-test-files/tar.gz/aa7b0c6cf32994c106ae517a08134c28a96ff5b2",
        "sha256": "36de2310155b4084011fbd56f24603dfef91a26c5433e3f92bd21995b45089c3",
        "kind": "tar",
        "keep": "",
    },
    "loghub": {
        "pin": "dd61d09",
        "url": "https://codeload.github.com/logpai/loghub/tar.gz/dd61d0952749ee7963bde24220d1be5ede023033",
        "sha256": "5f9be72c166b81ef6518c61bba0efa46efae634f8c8b1bceb15fee00eb16a14c",
        "kind": "tar",
        "keep": "",
    },
    "loghub-hadoop": {
        "pin": "v8",
        "url": "https://zenodo.org/api/records/8196385/files/Hadoop.zip/content",
        "sha256": "79e63c6521e90ae164754a29d13e04e0c6c5e782490a7fe1e2b124f4f5737ced",
        "kind": "zip",
        "keep": "",
    },
    "pngsuite": {
        "pin": "2017jul19",
        "url": "http://www.schaik.com/pngsuite/PngSuite-2017jul19.tgz",
        "sha256": "0294b244c95a8342c01b00010cf34abdcabc7c6a34fd0fe1bd963917537bfdc8",
        "kind": "tar",
        "keep": "",
    },
    "giflib": {
        "pin": "5.2.2",
        "url": "http://deb.debian.org/debian/pool/main/g/giflib/giflib_5.2.2.orig.tar.gz",
        "sha256": "be7ffbd057cadebe2aa144542fd90c6838c6a083b5e8a9048b8ee3b66b29d5fb",
        "kind": "tar",
        "keep": "pic/",
    },
    "libjpeg-turbo": {
        "pin": "3.1.1",
        "url": "https://github.com/libjpeg-turbo/libjpeg-turbo/archive/refs/tags/3.1.1.tar.gz",
        "sha256": "304165ae11e64ab752e9cfc07c37bfdc87abd0bfe4bc699e59f34036d9c84f72",
        "kind": "tar",
        "keep": "testimages/",
    },
    "libtiff": {
        "pin": "pics-3.8.0",
        "url": "https://download.osgeo.org/libtiff/pics-3.8.0.tar.gz",
        "sha256": "e0e34732b61e1ce49eff2c7a079994c856d2a5f772f5228c84678272bc6829a9",
        "kind": "tar",
        "keep": "",
    },
    # The JSON parsing test suite: test_parsing/ holds the files a parser
    # must accept (y_), must refuse (n_) or may read either way (i_), and
    # test_transform/ the files whose reading parsers differ on.
    "jsontestsuite": {
        "pin": "1ef36fa",
        "url": "https://codeload.github.com/nst/JSONTestSuite/tar.gz/1ef36fa01286573e846ac449e8683f8833c5b26a",
        "sha256": "32ab2fb37cc26679dbd9164dbb7053bcef10134643d53cb0cef45de7680dcdcc",
        "kind": "tar",
        "keep": "test_",
    },
    # The CSV test suite: twelve files, each opening with a header row, the
    # quoting cases RFC 4180 names. The archive host serves it under its
    # owner's name, max-mapper, and follows no redirect.
    "csv-spectrum": {
        "pin": "d30e80f",
        "url": "https://codeload.github.com/max-mapper/csv-spectrum/tar.gz/d30e80f8b99d2eecb3778f1d7b9ed1cb425502ec",
        "sha256": "5b8ddb407b11fc44cf363041a5372c003adc801f13078a279ba726e81850a7ed",
        "kind": "tar",
        "keep": "csvs/",
    },
    # The W3C XML conformance test suite: its catalogs name each test's type
    # (valid, invalid, not-wf, error), the entities it needs and the edition
    # it tests.
    "xmlts": {
        "pin": "20130923",
        "url": "https://www.w3.org/XML/Test/xmlts20130923.tar.gz",
        "sha256": "9b61db9f5dbffa545f4b8d78422167083a8568c59bd1129f94138f936cf6fc1f",
        "kind": "tar",
        "keep": "",
    },
    # The YAML test suite's dated data release: a directory a test, each with
    # its name in `===`, the input in.yaml, the events a parser gives in
    # test.event, the JSON it reads as in in.json where it has one, and an
    # `error` file where the input is to be refused.
    "yaml-test-suite": {
        "pin": "data-2022-01-17",
        "url": "https://codeload.github.com/yaml/yaml-test-suite/tar.gz/refs/tags/data-2022-01-17",
        "sha256": "ccae49c1d010d27c20d315969a97752f95b14642fc1e73755db4eb2df4bb0256",
        "kind": "tar",
        "keep": "",
    },
    # SchemaStore's test files, real configuration files each schema is
    # checked against: src/test holds files that meet their schema and
    # src/negative_test files that break it, YAML either way; the YAML alone
    # is kept.
    "schemastore": {
        "pin": "8324c4f",
        "url": "https://codeload.github.com/SchemaStore/schemastore/tar.gz/8324c4fe6ccf1698c05d053e8b9d4c4a08c23a1f",
        "sha256": "b95a9b552802ed075249f65669a968aa5ab694dd65deaf5c7d2a35624ce19bcc",
        "kind": "tar",
        "keep": ("src/test/", "src/negative_test/"),
        "suffixes": (".yaml", ".yml"),
    },
    # The WHATWG Encoding Standard's index tables and the labels that name
    # each encoding.
    "whatwg-encoding": {
        "pin": "2c3853e",
        "url": "https://raw.githubusercontent.com/whatwg/encoding/2c3853e461afd718be198772170d024e427aee21/",
        "sha256": "a0a6a4bdd4d0d215612a1fa0a1ae23950890abd25bdc0d7be58d60a84a5caa77",
        "kind": "files",
        "keep": "",
        "files": {
            "indexes.json": "b7c8961095f0b4cae8f4a16a5011e7c84047a60c1277e28ee8df9e56074ee509",
            "encodings.json": "078212b3697f60b81225b6671bd9da2604497abff0aa8e96e4d46605c02ac9e7",
        },
    },
    # The Unicode Consortium's mappings of the EBCDIC code pages, the
    # encodings XML 1.0's Appendix F detects beside UTF-8, UTF-16 and UTF-32.
    "unicode-ebcdic": {
        "pin": "2.00",
        "url": "https://www.unicode.org/Public/MAPPINGS/VENDORS/MICSFT/EBCDIC/",
        "sha256": "2d1cce5a226ce2e8d9e2a4e05664a6357516785308098c423293e4f4e50446f1",
        "kind": "files",
        "keep": "",
        "files": {
            "CP037.TXT": "794ec1593c5bc95c2df9efb388ba8943b770db163a1076002cde647a268566b1",
            "CP500.TXT": "b7c0a76359e222e5b51045d9c591b682b8d7a23a5629d909dc663d34daf2fcf0",
            "CP875.TXT": "3a68a8705bd680dd113887784c110dc464b6212d96ed688fe57997b27092200f",
            "CP1026.TXT": "b400aa5868fadd78e335e0abb4d57e589da899719e9c238dd469fb4780cc79b5",
        },
    },
    # The Unicode Consortium's case foldings, which tools/case_folding_table.py
    # writes TREX's fold table from and the fold's tests read.
    "unicode-casefolding": {
        "pin": "18.0.0",
        "url": "https://www.unicode.org/Public/18.0.0/ucd/",
        "sha256": "a004797658a457bec4dc11683e39f69249ea3b595b752dbea6721c4c9f587b0d",
        "kind": "files",
        "keep": "",
        "files": {
            "CaseFolding.txt": "a004797658a457bec4dc11683e39f69249ea3b595b752dbea6721c4c9f587b0d",
        },
    },
    # The compressed-format test suites, each kept to its test directory.
    "xz": {
        "pin": "v5.6.3",
        "url": "https://github.com/tukaani-project/xz/archive/refs/tags/v5.6.3.tar.gz",
        "sha256": "1256ba1212249569e572ffe412635becbe4b033145ba30ff24dcb7e9c6c04b27",
        "kind": "tar",
        "keep": "tests/files/",
    },
    "bzip2": {
        "pin": "1.0.8",
        "url": "https://sourceware.org/pub/bzip2/bzip2-1.0.8.tar.gz",
        "sha256": "ab5a03176ee106d3f0fa90e381da478ddae405918153cca248e682cd0c4a2269",
        "kind": "tar",
        "keep": "sample",
    },
    "zstd": {
        "pin": "v1.5.6",
        "url": "https://github.com/facebook/zstd/archive/refs/tags/v1.5.6.tar.gz",
        "sha256": "30f35f71c1203369dc979ecde0400ffea93c27391bfd2ac5a9715d2173d92ff7",
        "kind": "tar",
        "keep": "tests/golden-",
    },
    # A set of files fetched one by one, each name appended to `url` and
    # checked against its own SHA-256 in `files`; `sha256` is the SHA-256 of
    # those digests concatenated in order, which the marker records.
    "brotli": {
        "pin": "v1.0.9",
        "url": "https://raw.githubusercontent.com/google/brotli/v1.0.9/tests/testdata/",
        "sha256": "152cf6608c60f185d521e0dd13e58aebc9c14f0772eaa3722f61ed0b8a102a5b",
        "kind": "files",
        "keep": "",
        "files": {
            "10x10y": "41bd4c895e9fb36d74bc97db5092872a24267e3b0455ff6152b0d262faa00d49",
            "10x10y.compressed": "d666afc0f6c35d8d7796175aa9a68f16ba59afedee946d4bce9167f6c86e0b84",
            "64x": "be4d3ed1fc5f5cfa00735b28605a975f3293fa235d23abb1d9dea380fba0fb87",
            "64x.compressed": "f0273c38c6a55c1d9ccb047da04bacdc4bb07acc44ff83871e6b3490dfc2c313",
            "alice29.txt": "7467306ee0feed4971260f3c87421154a05be571d944e9cb021a5713700c38f0",
            "alice29.txt.compressed": "69e902ef5cd9247302e4f66c313271bcff32eeb38e5eec7ca7744cf98106d5c2",
            "asyoulik.txt": "eaa3526fe53859f34ecdf255712f9ecf0b2c903451d4755b2edaa2e2599cb0fc",
            "asyoulik.txt.compressed": "605f6bdf129de59fb490f55180f3183e44ff7e2eab88ee931bd51a3757434404",
            "backward65536": "a6dbac2165542001c574fe1d5ed6ca646203660c228cac57b47a9fec68c20217",
            "backward65536.compressed": "757a524ce5fb43ea5e150b919ff635fd494142508d779f39e48e29ba1f61fb86",
            "compressed_file": "69e902ef5cd9247302e4f66c313271bcff32eeb38e5eec7ca7744cf98106d5c2",
            "compressed_file.compressed": "ee6a6e2c37f742596f6fd5a11f186c70687b60b46f4998795d4e8f33d14eccb0",
            "compressed_repeated": "9538e078cb2d9493befede2c004dafcfcbf5a3caf0329285e7d4d49b48da0734",
            "compressed_repeated.compressed": "5839e626bc601d2d7e121408a0af76676369de5dc5102329ffc05ef16f0b16b7",
            "empty": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "empty.compressed": "67586e98fad27da0b9968bc039a1ef34c939b9b8e523a8bef89d478608c5ecf6",
            "empty.compressed.00": "67586e98fad27da0b9968bc039a1ef34c939b9b8e523a8bef89d478608c5ecf6",
            "empty.compressed.01": "ac38783f6a3b2fe3b579718d6ba8493a456d800665b4433a0e7c823cff90a603",
            "empty.compressed.02": "ef1534d0c6cfe8a961a19e64689dc8ba07d92b0498121852cc77c7fab995e9e2",
            "empty.compressed.03": "433a0fdd4ca1453e5a512cfbbea0a51b8fd138de3198e064f8ed8f23f6b83572",
            "empty.compressed.04": "e25be31e89368225296188140d8db9b7c6aef9060329a255bae3ac60b12cc2b1",
            "empty.compressed.05": "89e451d0952dc7cef33e71a58cbf816825c210cfb5e9a61e0aa5f98d14b46302",
            "empty.compressed.06": "83d9749292117a7555982bfdbec3c4bd6eebc4ccd972e62d55f08e74217a1adb",
            "empty.compressed.07": "f8acfa9c2f5dc317a07919235f2c987d7632516e035bd75a41f0e5da8752cf6e",
            "empty.compressed.08": "4e07408562bedb8b60ce05c1decfe3ad16b72230967de01f640b7e4729b49fce",
            "empty.compressed.09": "ef2d127de37b942baad06145e54b0c619a1f22327b2ebbcfbec78f5564afe39d",
            "empty.compressed.10": "7902699be42c8a8e46fbbb4501726517e86b22c56a189f7625a6da49081b2451",
            "empty.compressed.11": "19581e27de7ced00ff1ce50b2047e7a567c76b1cbaebabe5ef03f7c3017bb5b7",
            "empty.compressed.12": "41b805ea7ac014e23556e98bb374702a08344268f92489a02f0880849394a1e4",
            "empty.compressed.13": "380918b946a526640a40df5dced6516794f3d97bbd9e6bb553d037c4439f31c3",
            "empty.compressed.14": "8a8de823d5ed3e12746a62ef169bcf372be0ca44f0a1236abc35df05d96928e1",
            "empty.compressed.15": "58f7b0780592032e4d8602a3e8690fb2c701b2e1dd546e703445aabd6469734d",
            "empty.compressed.16": "592b1bea772c8f6478bbf8ee7965c9697887d68fbbe07224c5d1680056cbe6de",
            "empty.compressed.17": "95a77d2d0275fa7d30042c567a78025d5b79ed96967873de8d57e1d152b890c4",
            "empty.compressed.18": "1f3710654b87dc9a31778bfb09d476dca2dc96ac63f0d0ef9f6de17f363a1b2b",
            "lcet10.txt": "5314ba1dbb03f471df88bec6cd120a938ef60d0fd3511c5c1dce61bf7463245f",
            "lcet10.txt.compressed": "0b35d0fdd8513ccceee08d5a4a0e771aa0ed6b8647ffeba75ac956b1b6e9fd44",
            "mapsdatazrh": "bf076e57b5e6a8b648f1f0f1d7815cafcdf36c636ec08a547380b56685458101",
            "mapsdatazrh.compressed": "a01fb86df686ca38d90aeead4a7c49392937ac05367bed390fb0d878dd5b626b",
            "monkey": "937ad127fe0e373e0e267d11905f2bca154f40fe6fd438b6ddcce40de2ddcd99",
            "monkey.compressed": "37bcdd7a42a6c5b119926d5af0f0d4e9162304592a2ded12c8fe9b06bf3908d9",
            "plrabn12.txt": "07e2e0b461af78c7c647cb53dab39de560198e16f799b4516eccf0fbd69f764c",
            "plrabn12.txt.compressed": "9470506129c6e067e36e3c85cd72fc83ee1ec88b01276a89e714ec9b5b47daa4",
            "quickfox": "d7a8fbb307d7809469ca9abcb0082e4f8d5651e46d3cdb762d02d0bf37c9e592",
            "quickfox.compressed": "319f52f063ba1fd6b50414d4f7f4ef77694bece4fa41f63968d96a375a8cfb02",
            "quickfox_repeated": "254fdc641d1a65d0b1e427e4b0a1e16a96a5242adb98af71833782ba99c3dd82",
            "quickfox_repeated.compressed": "f732c7cfd6e33481e99352ed901b90647a6177dc3e34f5d1de1658c24e2d6e5a",
            "random_chunks": "e6b4d849e895842c08539eb2ace3a55ffee2f51128c5d3800ded75c2eeb163f7",
            "random_org_10k.bin": "3035553aebbac63be49232495f41022bd9de43c6818917f3865e12ce8808b39e",
            "random_org_10k.bin.compressed": "b20da1957453441b81ecfed5dea559fe00eb1cc89c6647c1c3348dc645830497",
            "ukkonooa": "1fb2529b0c6fbf80a60d2bb4c20efba2fff6cecb0c52d42693d404501064f407",
            "ukkonooa.compressed": "92f59fc5a282056ef34c9521920baf3bf609ca57c8abd5a286fb4833aede421e",
            "x": "4b68ab3847feda7d6c62c1fbcbeebfa35eab7351ed5e78f4ddadea5df64b8015",
            "x.compressed": "cd094a625b695542a1d37b3a11ea849d8db9584a2f9df4e60cf6158bb39bbf61",
            "x.compressed.00": "69619f0d475e644c35ffeab36b4868a16a7382518d848c3a9a2c91db722c83ae",
            "x.compressed.01": "7ff671e6adc5e24be8269e7345ebcf16d94766ffcd95323e137e848c972efe47",
            "x.compressed.02": "c8d419e71a8bded7281954eda0a0f3cbe5aeeae31920fd5075b993089ce7cb0a",
            "x.compressed.03": "42db916a1a0954936cdb099292d10851228037eba679af5bbe402106ef209aa5",
            "xyzzy": "7609128715518308672067aab169e24944ead24e3d732aab8a8f0b7013a65564",
            "xyzzy.compressed": "c3f042a6be42887f842324d0e39dabd0d873e1676cd3dd2d7e2824242b318f14",
            "zeros": "8a39d2abd3999ab73c34db2476849cddf303ce389b35826850f9a700589b4a90",
            "zeros.compressed": "d1236d7fdab24209a747aa471f1bf33765b27adfd676355d4b4b310195dca49f",
        },
    },
    "lzip": {
        "pin": "1.24",
        "url": "https://download.savannah.gnu.org/releases/lzip/lzip-1.24.tar.gz",
        "sha256": "d42659229b10e066eeb6e81eb673cdd893b672e512d26719c2d95975556ca56c",
        "kind": "tar",
        "keep": "testsuite/",
    },
    # A single file: `keep` is the name it is saved under.
    "random": {
        "pin": "2010-01-01",
        "url": "https://archive.org/download/MiB_Random_Data/2010-01-01.bin",
        "sha256": "47cf3622bc761614ecc22491fb429289b2f037030d73a82727bb8bd6699d1ca7",
        "kind": "file",
        "keep": "2010-01-01.bin",
    },
    # ripgrep's release tarballs, each a gzip tar holding one static ELF of
    # real machine code; kept as the tarball, so the container walk reads the
    # ELF and its sections as a scan does.
    "rg-arm64": {
        "pin": "14.1.1",
        "url": "https://github.com/BurntSushi/ripgrep/releases/download/14.1.1/ripgrep-14.1.1-aarch64-unknown-linux-gnu.tar.gz",
        "sha256": "c827481c4ff4ea10c9dc7a4022c8de5db34a5737cb74484d62eb94a95841ab2f",
        "kind": "file",
        "keep": "ripgrep-14.1.1-aarch64-unknown-linux-gnu.tar.gz",
    },
    "rg-x86-64": {
        "pin": "14.1.1",
        "url": "https://github.com/BurntSushi/ripgrep/releases/download/14.1.1/ripgrep-14.1.1-x86_64-unknown-linux-musl.tar.gz",
        "sha256": "4cf9f2741e6c465ffdb7c26f38056a59e2a2544b51f7cc128ef28337eeae4d8e",
        "kind": "file",
        "keep": "ripgrep-14.1.1-x86_64-unknown-linux-musl.tar.gz",
    },
    "rg-x86": {
        "pin": "14.1.1",
        "url": "https://github.com/BurntSushi/ripgrep/releases/download/14.1.1/ripgrep-14.1.1-i686-unknown-linux-gnu.tar.gz",
        "sha256": "2ce1beccb27ce9ad8e26593be52b15e8da0ee7bf3e0e59d5553ab3333a087a4e",
        "kind": "file",
        "keep": "ripgrep-14.1.1-i686-unknown-linux-gnu.tar.gz",
    },
    # SQLite's sample database files, one file a source, each pinned to the
    # check-in and to its SHA-256.
    "sqlite-demo01": {
        "pin": "c87c1f6575",
        "url": "https://sqlite.org/test-dbs/raw/demo01.db?ci=c87c1f65759eca4580a0574a682c0cd2",
        "sha256": "e58a2a9761432aff628b7dfa9dc1e1188c4b28bb70da16f2f499a24a26f77673",
        "kind": "file",
        "keep": "demo01.db",
    },
    "sqlite-multilinetext": {
        "pin": "c87c1f6575",
        "url": "https://sqlite.org/test-dbs/raw/multilinetext.db?ci=c87c1f65759eca4580a0574a682c0cd2",
        "sha256": "4475071c6f4827bfb038ae4a9cfbe8c2314ef11c9efb84321b548f304c040841",
        "kind": "file",
        "keep": "multilinetext.db",
    },
    "sqlite-ssb": {
        "pin": "c87c1f6575",
        "url": "https://sqlite.org/test-dbs/raw/ssb-small.db?ci=c87c1f65759eca4580a0574a682c0cd2",
        "sha256": "5f17db6c96e9d652acd6c0e49bd7281e38d27098511e2b80f86c15c618b14ca8",
        "kind": "file",
        "keep": "ssb-small.db",
    },
    "sqlite-kjv-u8": {
        "pin": "c87c1f6575",
        "url": "https://sqlite.org/test-dbs/raw/kjvbible-u8.db?ci=c87c1f65759eca4580a0574a682c0cd2",
        "sha256": "a384063e99cdb5a4af666fb5d707643f4510095f66189e8542f610f20e90a654",
        "kind": "file",
        "keep": "kjvbible-u8.db",
    },
    "sqlite-kjv-u16be": {
        "pin": "c87c1f6575",
        "url": "https://sqlite.org/test-dbs/raw/kjvbible-u16be.db?ci=c87c1f65759eca4580a0574a682c0cd2",
        "sha256": "9668b3bc47c0b39163e3b9481c0ccb0b7fdfed935aea4e69ba52b0cf4fe0db69",
        "kind": "file",
        "keep": "kjvbible-u16be.db",
    },
    "sqlite-manyblobs": {
        "pin": "c87c1f6575",
        "url": "https://sqlite.org/test-dbs/raw/manyblobs-512.db?ci=c87c1f65759eca4580a0574a682c0cd2",
        "sha256": "a305a0bca4e2693ac7cc8c92efc4e0b3c424fc2eedc5943cbfd1c2c1861e58f5",
        "kind": "file",
        "keep": "manyblobs-512.db",
    },
    "sqlite-wal-be": {
        "pin": "c87c1f6575",
        "url": "https://sqlite.org/test-dbs/raw/bigendianwal.db?ci=c87c1f65759eca4580a0574a682c0cd2",
        "sha256": "d5e682388e4a3c56642a69f40f9cf65dffd572a64ba354de9b84382883cfc4cb",
        "kind": "file",
        "keep": "bigendianwal.db",
    },
    "sqlite-wal-le": {
        "pin": "c87c1f6575",
        "url": "https://sqlite.org/test-dbs/raw/littleendianwal.db?ci=c87c1f65759eca4580a0574a682c0cd2",
        "sha256": "bc22c7612c530f9c348b0b32706b8aebff76de03242a59ac72e149914d2242d9",
        "kind": "file",
        "keep": "littleendianwal.db",
    },
    "chinook": {
        "pin": "v1.4.5",
        "url": "https://github.com/lerocha/chinook-database/releases/download/v1.4.5/Chinook_Sqlite.sqlite",
        "sha256": "bdf635be69850bd3be09c9a2dbeef7ddfb80036bd3ef3381383cd03b61e4a61a",
        "kind": "file",
        "keep": "Chinook_Sqlite.sqlite",
    },
    # Standard MIDI Files: a reader's test suite pinned to a commit, and
    # public domain pieces from the Mutopia Project, one file a source,
    # each pinned by its Mutopia number and its SHA-256.
    "midi-tests": {
        "pin": "ee79d9e",
        "url": "https://codeload.github.com/jazz-soft/test-midi-files/tar.gz/ee79d9e3b093a048cc09ea017aee8e8834452d2d",
        "sha256": "1c53a6caabf2996738eb97df23bd05545d770d78060f7814e65d2c079b32a600",
        "kind": "tar",
        "keep": "midi/",
    },
    "mutopia-bwv846": {
        "pin": "5",
        "url": "https://www.mutopiaproject.org/ftp/BachJS/BWV846/wtk1-prelude1/wtk1-prelude1.mid",
        "sha256": "874e07d0479542971bfceaf420d6117da8d602d89d26eea4610e7dd1ef58bf26",
        "kind": "file",
        "keep": "wtk1-prelude1.mid",
    },
    "mutopia-cherubic": {
        "pin": "1361",
        "url": "https://www.mutopiaproject.org/ftp/AlyabyevA/alyabyev-cherubic/alyabyev-cherubic.mid",
        "sha256": "24c6c4c8deaf179571186cc71cf15186ef097174f6fcb769644d3f30701afc07",
        "kind": "file",
        "keep": "alyabyev-cherubic.mid",
    },
    "mutopia-easter": {
        "pin": "442",
        "url": "https://www.mutopiaproject.org/ftp/Anonymous/Easter/Easter.mid",
        "sha256": "1897e74c9ea808e4fd9448572e535b628b451aa663a5ed169667f3391427315b",
        "kind": "file",
        "keep": "Easter.mid",
    },
    # A CAN bus trace and the database that decodes it, from one repository
    # pinned to a commit: the repository is Apache-2.0, and the DBC is Josh
    # Wardell's model3dbc, MIT.
    "kuksa-can": {
        "pin": "4133db0",
        "url": "https://raw.githubusercontent.com/eclipse-kuksa/kuksa-can-provider/4133db0914f5e54d159dab63a0266d72c3558369/",
        "sha256": "5430feda1b2d3cbc17cecdd47e438b7e87349670ccdfe2ac037e2afde7bac4c1",
        "kind": "files",
        "keep": "",
        "files": {
            "candump.log": "a47687a2efc115e4cbfa4c2738049eb7987dde68fff6251002966cd5f886b2b5",
            "Model3CAN.dbc": "d54df533fc82f3dab11ddd0f5ae4d846f22c0a24b111d8cba2b93e79caf60151",
            "candump-2021-12-08_151848.log.xz": "ffd4400a6da5f9793986c011eca37ba3aa7e95c84b02438283ac31ba7d4e6419",
        },
    },
    # 3-D models: trimesh's test models at the commit of its 5.2.1 release,
    # kept to models/.
    "trimesh": {
        "pin": "7fe4ac4",
        "url": "https://codeload.github.com/mikedh/trimesh/tar.gz/7fe4ac4405ba5af02756c2db729da6822510304c",
        "sha256": "0d14f7e58b38255e4483df77ba51b649714ca8050505c2f404dd5488eaf37fcb",
        "kind": "tar",
        "keep": "models/",
    },
    # DICOM files: pydicom's test files at the commit of its 3.0.2 release,
    # the larger ones it keeps in pydicom-data, and five of the validation
    # sets dcm2niix is tested on, each kept to its DICOM input.
    "pydicom": {
        "pin": "20aa4b7",
        "url": "https://codeload.github.com/pydicom/pydicom/tar.gz/20aa4b73aef76bffb6fbc46a8827588dfa9bb89d",
        "sha256": "fd470be3f2e213245f2e08378fb54a2ecc032d1271bc0e11bda21e411c938a7b",
        "kind": "tar",
        "keep": "src/pydicom/data/test_files/",
    },
    "pydicom-data": {
        "pin": "abc42b9",
        "url": "https://codeload.github.com/pydicom/pydicom-data/tar.gz/abc42b90985fb6cf385aa4af766d2c9c94a257a4",
        "sha256": "bac83cfb644b777efbf52ed65f6f8171bf259edf1c01eae1c432226af98ac951",
        "kind": "tar",
        "keep": "data_store/data/",
    },
    "dcm-qa-nih": {
        "pin": "fc359a0",
        "url": "https://codeload.github.com/neurolabusc/dcm_qa_nih/tar.gz/fc359a0960f005a1a5d894a09041863d4a5882d3",
        "sha256": "b146defaf41e346666f6bc4bbc9d0eb2789f8106eb262409ebb2359b7477737f",
        "kind": "tar",
        "keep": ("In/", "Ref/"),
    },
    "dcm-qa-ts": {
        "pin": "5ba8c4d",
        "url": "https://codeload.github.com/neurolabusc/dcm_qa_ts/tar.gz/5ba8c4d8d3c9831b4fd4a2e5f9b842ee00098b13",
        "sha256": "50a464ec96b43e3c76aa09b4c581efbed01a1e7765303e23e9290cd86f6645b1",
        "kind": "tar",
        "keep": ("In/", "Ref/"),
    },
    "dcm-qa-12bit": {
        "pin": "953703a",
        "url": "https://codeload.github.com/neurolabusc/dcm_qa_12bit/tar.gz/953703a78f01324bb8e5ea71edc4beb75bae8cef",
        "sha256": "287ec19c68e44c8f259469f764b1ebab420e723d33d8073987b2773ebd6883bb",
        "kind": "tar",
        "keep": ("In/", "Ref/"),
    },
    "dcm-qa-jpg": {
        "pin": "982b8dc",
        "url": "https://codeload.github.com/neurolabusc/dcm_qa_jpg/tar.gz/982b8dccbc206e02f22846cef18db99321b86526",
        "sha256": "1992ef825499c847db7bb4a9ee43d3c9beed0f63541a9d8574e325aeb74eb851",
        "kind": "tar",
        "keep": ("In/", "Ref/"),
    },
    "dcm-qa-me": {
        "pin": "4e66e86",
        "url": "https://codeload.github.com/neurolabusc/dcm_qa_me/tar.gz/4e66e8635cc8dfc7a22654480f748839fe38d822",
        "sha256": "4e6511fb4ae02c4eab311f26bb03c5b9922e233e91fd851a0f4967852e5fdeb4",
        "kind": "tar",
        "keep": ("In/", "Ref/"),
    },
}

MARKER = ".complete"


def default_dir() -> Path:
    return Path(__file__).resolve().parent.parent / "target" / "corpus"


def source_dir(root: Path, name: str) -> Path:
    return root / f"{name}-{SOURCES[name]['pin']}"


def download(url: str, sha256: str) -> bytes:
    """The bytes at `url`, whose SHA-256 is `sha256`."""
    request = urllib.request.Request(url, headers={"User-Agent": "trex-corpus-fetch"})
    with urllib.request.urlopen(request, timeout=120) as response:
        data = response.read()
    digest = hashlib.sha256(data).hexdigest()
    if digest != sha256:
        raise SystemExit(f"{url}: SHA-256 {digest} is not the pinned {sha256}; nothing extracted")
    return data


def strip_first(path: str) -> str:
    """`path` without its first component, the archive's top directory."""
    return path.split("/", 1)[1] if "/" in path else ""


def extract_tar(data: bytes, dest: Path, keep: str | tuple[str, ...], suffixes: tuple[str, ...] = ()) -> int:
    """Extracts the members under `keep`, a prefix or a tuple of them, and
    where `suffixes` names any, only those whose names end with one of them;
    their top directory stripped where the archive has one, a flat archive's
    members keeping their names."""
    count = 0
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
        members = tar.getmembers()
        flat = any("/" not in member.name for member in members if member.isfile())
        for member in members:
            inner = member.name if flat else strip_first(member.name)
            if not member.isfile() or not inner.startswith(keep):
                continue
            if suffixes and not inner.endswith(suffixes):
                continue
            target = dest / inner
            target.parent.mkdir(parents=True, exist_ok=True)
            source = tar.extractfile(member)
            if source is None:
                continue
            with source, open(target, "wb") as out:
                shutil.copyfileobj(source, out)
            count += 1
    return count


def extract_zip(data: bytes, dest: Path) -> int:
    """Extracts a zip, its top directory stripped where it has one, a flat
    zip's members keeping their names, and every zip inside it beside the
    place it was found."""
    count = 0
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        members = archive.infolist()
        flat = any("/" not in info.filename for info in members if not info.is_dir())
        for info in members:
            inner = info.filename if flat else strip_first(info.filename)
            if info.is_dir() or not inner:
                continue
            target = dest / inner
            target.parent.mkdir(parents=True, exist_ok=True)
            held = archive.read(info)
            if inner.lower().endswith(".zip"):
                count += extract_zip(held, target.with_suffix(""))
                continue
            target.write_bytes(held)
            count += 1
    return count


def fetch(root: Path, name: str, force: bool) -> None:
    source = SOURCES[name]
    dest = source_dir(root, name)
    marker = dest / MARKER
    if marker.is_file() and marker.read_text().strip() == source["sha256"] and not force:
        print(f"present {name} at {dest}")
        return
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)
    print(f"fetching {name} from {source['url']}", flush=True)
    if source["kind"] == "files":
        count = 0
        for file_name, digest in source["files"].items():
            (dest / file_name).write_bytes(download(source["url"] + file_name, digest))
            count += 1
            print(f"  {name}: {file_name}, {len(source['files']) - count} to go", flush=True)
    else:
        data = download(source["url"], source["sha256"])
        if source["kind"] == "tar":
            count = extract_tar(data, dest, source["keep"], tuple(source.get("suffixes", ())))
            if count == 0:
                raise SystemExit(f"{name}: no file of the archive is under {source['keep']!r} once its top directory is stripped")
        elif source["kind"] == "file":
            (dest / source["keep"]).write_bytes(data)
            count = 1
        else:
            count = extract_zip(data, dest)
    marker.write_text(source["sha256"] + "\n")
    print(f"fetched {name} to {dest}: {count} files")


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Fetch the real-file corpus the detection tests read.")
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    parser.add_argument("--only", action="append", choices=sorted(SOURCES), help="fetch this source alone; repeatable")
    parser.add_argument("--force", action="store_true", help="fetch a source again where it is present")
    parser.add_argument("--no-oracles", action="store_true", help="fetch the sources alone and write no oracle")
    args = parser.parse_args(argv)
    for name in args.only or sorted(SOURCES):
        fetch(args.dir, name, args.force)
    if args.no_oracles:
        return 0
    import sqlite_oracle

    sqlite_oracle.write_all(args.dir)
    write_midi_oracle(args.dir)
    write_cfb_oracle(args.dir)
    write_png_oracle(args.dir)
    write_gif_oracle(args.dir)
    write_jpeg_oracle(args.dir)
    write_tiff_oracle(args.dir)
    write_compressed_oracle(args.dir)
    write_audio_oracle(args.dir)
    write_container_oracle(args.dir)
    write_time_oracle(args.dir)
    write_json_oracle(args.dir)
    write_csv_oracle(args.dir)
    write_xml_oracle(args.dir)
    write_yaml_oracle(args.dir)
    write_raw_regex_oracle(args.dir)
    write_can_oracle(args.dir)
    write_grep_oracle(args.dir)
    write_case_folding_oracle(args.dir)
    write_pronom_oracle(args.dir)
    return 0


def write_pronom_oracle(root: Path) -> None:
    """Writes TREX's PRONOM tables from the skeleton suite's own signature
    file, container file and export, under target/corpus/oracle/pronom/v92,
    so the tests read every skeleton through the table it was made from."""
    import pronom_table

    base = source_dir(root, "skeleton")
    out = root / "oracle" / "pronom" / "v92"
    if (out / "formats.tsv").is_file():
        print(f"present PRONOM oracle at {out}")
        return
    pronom_table.build(
        next(base.glob("DROID_SignatureFile_V*.xml")),
        next(base.glob("container-signature-*.xml")),
        list(base.glob("pronom-export-*")),
        None,
        out,
        f"--from-dir {base.name}",
    )


def write_midi_oracle(root: Path) -> None:
    """Writes the MIDI oracle with mido: here where this interpreter has it,
    else through the Python binding's venv at target/pyvenv, which the test
    setup installs it into."""
    here = Path(__file__).resolve().parent
    if importlib.util.find_spec("mido") is not None:
        import midi_oracle

        midi_oracle.write_all(root)
        return
    venv = here.parent / "target" / "pyvenv" / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
    if not venv.is_file():
        raise SystemExit("the MIDI oracle needs mido: pip install mido==1.3.3 here, or into the Python binding's venv at target/pyvenv")
    subprocess.run([str(venv), "-u", str(here / "midi_oracle.py"), "--dir", str(root)], check=True)


def write_cfb_oracle(root: Path) -> None:
    """Writes the Compound File oracle with olefile: here where this
    interpreter has it, else through the Python binding's venv at
    target/pyvenv, which the test setup installs it into."""
    here = Path(__file__).resolve().parent
    if importlib.util.find_spec("olefile") is not None:
        import cfb_oracle

        cfb_oracle.write_all(root)
        return
    venv = here.parent / "target" / "pyvenv" / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
    if not venv.is_file():
        raise SystemExit("the Compound File oracle needs olefile: pip install olefile==0.47 here, or into the Python binding's venv at target/pyvenv")
    subprocess.run([str(venv), "-u", str(here / "cfb_oracle.py"), "--dir", str(root)], check=True)


def write_png_oracle(root: Path) -> None:
    """Writes the PNG oracle with Pillow: here where this interpreter has it,
    else through the Python binding's venv at target/pyvenv, which the test
    setup installs it into."""
    here = Path(__file__).resolve().parent
    if importlib.util.find_spec("PIL") is not None:
        import png_oracle

        png_oracle.write_all(root)
        return
    venv = here.parent / "target" / "pyvenv" / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
    if not venv.is_file():
        raise SystemExit("the PNG oracle needs Pillow: pip install pillow==12.1.1 here, or into the Python binding's venv at target/pyvenv")
    subprocess.run([str(venv), "-u", str(here / "png_oracle.py"), "--dir", str(root)], check=True)


def write_gif_oracle(root: Path) -> None:
    """Writes the GIF oracle with Pillow: here where this interpreter has it,
    else through the Python binding's venv at target/pyvenv, which the test
    setup installs it into."""
    here = Path(__file__).resolve().parent
    if importlib.util.find_spec("PIL") is not None:
        import gif_oracle

        gif_oracle.write_all(root)
        return
    venv = here.parent / "target" / "pyvenv" / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
    if not venv.is_file():
        raise SystemExit("the GIF oracle needs Pillow: pip install pillow==12.1.1 here, or into the Python binding's venv at target/pyvenv")
    subprocess.run([str(venv), "-u", str(here / "gif_oracle.py"), "--dir", str(root)], check=True)


def write_jpeg_oracle(root: Path) -> None:
    """Writes the JPEG oracle with Pillow and imagecodecs: here where this
    interpreter has both, else through the Python binding's venv at
    target/pyvenv, which the test setup installs them into."""
    here = Path(__file__).resolve().parent
    if importlib.util.find_spec("PIL") is not None and importlib.util.find_spec("imagecodecs") is not None:
        import jpeg_oracle

        jpeg_oracle.write_all(root)
        return
    venv = here.parent / "target" / "pyvenv" / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
    if not venv.is_file():
        raise SystemExit("the JPEG oracle needs Pillow and imagecodecs: pip install pillow==12.1.1 imagecodecs==2026.10.10 here, or into the Python binding's venv at target/pyvenv")
    subprocess.run([str(venv), "-u", str(here / "jpeg_oracle.py"), "--dir", str(root)], check=True)


def write_tiff_oracle(root: Path) -> None:
    """Writes the TIFF oracle with Pillow, tifffile and imagecodecs: here where
    this interpreter has all three, else through the Python binding's venv at
    target/pyvenv, which the test setup installs them into."""
    here = Path(__file__).resolve().parent
    if all(importlib.util.find_spec(name) is not None for name in ("PIL", "tifffile", "imagecodecs")):
        import tiff_oracle

        tiff_oracle.write_all(root)
        return
    venv = here.parent / "target" / "pyvenv" / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
    if not venv.is_file():
        raise SystemExit("the TIFF oracle needs Pillow, tifffile and imagecodecs: pip install pillow==12.1.1 tifffile==2026.9.20 imagecodecs==2026.10.10 here, or into the Python binding's venv at target/pyvenv")
    subprocess.run([str(venv), "-u", str(here / "tiff_oracle.py"), "--dir", str(root)], check=True)


def write_compressed_oracle(root: Path) -> None:
    """Writes the compressed-format oracle with the zstandard, brotli, unlzw3
    and py7zr packages over the standard library's lzma and bz2: here where
    this interpreter has all four, else through the Python binding's venv
    at target/pyvenv, which the test setup installs them into."""
    here = Path(__file__).resolve().parent
    if all(importlib.util.find_spec(name) is not None for name in ("zstandard", "brotli", "unlzw3", "py7zr")):
        import compressed_oracle

        compressed_oracle.write_all(root)
        return
    venv = here.parent / "target" / "pyvenv" / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
    if not venv.is_file():
        raise SystemExit("the compressed oracle needs zstandard, brotli, unlzw3 and py7zr: pip install zstandard==0.25.0 brotli==1.2.0 unlzw3==0.2.3 py7zr==1.1.4 here, or into the Python binding's venv at target/pyvenv")
    subprocess.run([str(venv), "-u", str(here / "compressed_oracle.py"), "--dir", str(root)], check=True)


def write_audio_oracle(root: Path) -> None:
    """Writes the AIFF and FLAC oracle with soundfile: here where this
    interpreter has it, else through the Python binding's venv at
    target/pyvenv, which the test setup installs it into."""
    here = Path(__file__).resolve().parent
    if importlib.util.find_spec("soundfile") is not None and importlib.util.find_spec("numpy") is not None:
        import audio_oracle

        audio_oracle.write_all(root)
        return
    venv = here.parent / "target" / "pyvenv" / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
    if not venv.is_file():
        raise SystemExit("the audio oracle needs soundfile: pip install soundfile==0.14.0 here, or into the Python binding's venv at target/pyvenv")
    subprocess.run([str(venv), "-u", str(here / "audio_oracle.py"), "--dir", str(root)], check=True)


def write_container_oracle(root: Path) -> None:
    """Writes the container oracle with PyAV: here where this interpreter has
    it, else through the Python binding's venv at target/pyvenv, which the
    test setup installs it into."""
    here = Path(__file__).resolve().parent
    if importlib.util.find_spec("av") is not None:
        import container_oracle

        container_oracle.write_all(root)
        return
    venv = here.parent / "target" / "pyvenv" / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
    if not venv.is_file():
        raise SystemExit("the container oracle needs PyAV: pip install av==19.0.1 here, or into the Python binding's venv at target/pyvenv")
    subprocess.run([str(venv), "-u", str(here / "container_oracle.py"), "--dir", str(root)], check=True)


def write_time_oracle(root: Path) -> None:
    """Writes the time line's fixtures and their oracle with PyAV, soundfile
    and numpy: here where this interpreter has them, else through the Python
    binding's venv at target/pyvenv, which the test setup installs them into.
    ffmpeg on the PATH writes the MP4 and Matroska fixtures."""
    here = Path(__file__).resolve().parent
    if all(importlib.util.find_spec(name) is not None for name in ("av", "soundfile", "numpy")):
        import time_oracle

        time_oracle.write_all(root)
        return
    venv = here.parent / "target" / "pyvenv" / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
    if not venv.is_file():
        raise SystemExit("the time oracle needs PyAV, soundfile and numpy: pip install av==19.0.1 soundfile==0.14.0 numpy here, or into the Python binding's venv at target/pyvenv")
    subprocess.run([str(venv), "-u", str(here / "time_oracle.py"), "--dir", str(root)], check=True)


def write_json_oracle(root: Path) -> None:
    """Writes the JSON oracle with the standard library's json module, here."""
    import json_oracle

    json_oracle.write_all(root)


def write_csv_oracle(root: Path) -> None:
    """Writes the CSV oracle with the standard library's csv module, here."""
    import csv_oracle

    csv_oracle.write_all(root)


def write_xml_oracle(root: Path) -> None:
    """Writes the XML oracle with the standard library's xml.etree, here."""
    import xml_oracle

    xml_oracle.write_all(root)


def write_yaml_oracle(root: Path) -> None:
    """Writes the YAML oracle with PyYAML: here where this interpreter has
    it, else through the Python binding's venv at target/pyvenv, which the
    test setup installs it into."""
    here = Path(__file__).resolve().parent
    if importlib.util.find_spec("yaml") is not None:
        import yaml_oracle

        yaml_oracle.write_all(root)
        return
    venv = here.parent / "target" / "pyvenv" / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
    if not venv.is_file():
        raise SystemExit("the YAML oracle needs PyYAML: pip install pyyaml==6.0.3 here, or into the Python binding's venv at target/pyvenv")
    subprocess.run([str(venv), "-u", str(here / "yaml_oracle.py"), "--dir", str(root)], check=True)


def write_raw_regex_oracle(root: Path) -> None:
    """Writes the raw search oracle with the standard library's re module, here."""
    import raw_regex_oracle

    raw_regex_oracle.write_all(root)


def write_can_oracle(root: Path) -> None:
    """Writes the CAN oracle with cantools: here where this interpreter has
    it, else through the Python binding's venv at target/pyvenv, which the
    test setup installs it into."""
    here = Path(__file__).resolve().parent
    if importlib.util.find_spec("cantools") is not None:
        import can_oracle

        can_oracle.write_all(root)
        return
    venv = here.parent / "target" / "pyvenv" / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
    if not venv.is_file():
        raise SystemExit("the CAN oracle needs cantools: pip install cantools==45.1.2 here, or into the Python binding's venv at target/pyvenv")
    subprocess.run([str(venv), "-u", str(here / "can_oracle.py"), "--dir", str(root)], check=True)


def write_grep_oracle(root: Path) -> None:
    """Writes what GNU grep prints for each case, with grep on this host."""
    import grep_oracle

    grep_oracle.write_all(root)


def write_case_folding_oracle(root: Path) -> None:
    """Writes what str.casefold folds each character to, with this interpreter."""
    import case_folding_oracle

    case_folding_oracle.write_all(root)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

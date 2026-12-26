"""Writes the binary files under tests/documented that the wiki's examples read.

    python tools/documented_files.py [FOLDER]

FOLDER is tests/documented when it is left out. The files are:

    downloads/invoice        a PDF document with no file extension
    downloads/photo.txt      a PNG image named as a text file
    downloads/backup.dat     a log compressed with gzip
    downloads/customers.old  an SQLite database
    downloads/meeting.txt    text in UTF-16, as Windows Notepad can save it
    downloads/vault.img      random bytes, as an encrypted volume has
    release.zip              a release with its settings and a log
    letter.docx              a Word document with one sentence
    libreport.so             a Linux shared library: a header, three short
                             functions and its constant strings
    song.mid                 a MIDI file with four bars of the Ode to Joy
    clip.avi                 a video of three pictures with a tone
    plate.stl                a 3D model of a plate, 40 by 20 by 3 millimeters
    icon.png                 a PNG image of 8 by 4 pixels
    scan.dcm                 a DICOM image of 4 by 4 pixels
    shop.db                  an SQLite database with customers and orders
    firmware.bin             a device image with a version string, a PNG logo
                             and settings compressed with gzip
    staff.dat                sixty records of 20 bytes with no line ends

Every name, address and server in them is made up, on the example domains.
Dates and random bytes are fixed, so a run with the same zlib and SQLite
writes the same bytes. The compressed bytes can differ under another zlib,
and the wiki's outputs quote the files as they are committed.
"""

import gzip
import io
import pathlib
import random
import sqlite3
import struct
import sys
import tempfile
import zipfile
import zlib

# The time every gzip file is given, in seconds since 1970, and the same time
# as the ZIP format writes it.
WHEN = 1772438400
ZIP_WHEN = (2026, 3, 2, 8, 0, 0)

ORDERS = """\
2026-03-01 09:14:02 INFO order 4410 received from anna@example.com
2026-03-01 09:14:03 INFO payment accepted for order 4410
2026-03-01 09:20:41 WARN stock low for item 118
2026-03-01 09:31:17 INFO order 4411 received from ben@example.com
2026-03-01 09:31:22 ERROR payment timeout for order 4411
2026-03-01 09:32:22 INFO payment accepted for order 4411
"""

MEETING = "Meeting notes\r\nMove the backup server to the new rack.\r\nAnna orders the cables.\r\n"

APP_TOML = """\
listen = "0.0.0.0:8080"
timeout = 30

[database]
host = "db.example.com"
timeout = 5
"""

LOGGING_TOML = """\
level = "info"
folder = "/var/log/shop"
"""

STARTUP_LOG = """\
2026-03-02 08:00:01 INFO shop 2.4.1 starting
2026-03-02 08:00:02 INFO settings read from config/app.toml
2026-03-02 08:00:07 ERROR database timeout after 5s
2026-03-02 08:00:08 INFO retrying
2026-03-02 08:00:08 INFO ready on port 8080
"""

README = """\
Shop 2.4.1

Copy config/app.toml to /etc/shop and start the service.
"""

DEVICE_CONF = """\
hostname=router-14
admin_url=https://192.0.2.1/login
update_url=http://updates.example.com/router
snmp_community=public
"""


def pdf():
    text = b"BT /F1 12 Tf 72 720 Td (Invoice 2026-0117, total 1,240.00 EUR) Tj ET"
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
        b"<< /Length %d >>\nstream\n%s\nendstream" % (len(text), text),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ]
    out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    places = []
    for number, body in enumerate(objects, 1):
        places.append(len(out))
        out += b"%d 0 obj\n%s\nendobj\n" % (number, body)
    table = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    for place in places:
        out += b"%010d 00000 n \n" % place
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, table)
    return bytes(out)


def disk(width, height):
    """The pixels of a light disk on a blue ground, row by row."""
    return [
        [
            (232, 236, 240) if (2 * x - width) ** 2 + (2 * y - height) ** 2 < height * height * 3 // 4 else (24, 60, 110)
            for x in range(width)
        ]
        for y in range(height)
    ]


def bar():
    """The pixels of a red bar on a white ground, row by row."""
    white, red = (255, 255, 255), (208, 32, 32)
    full, middle = [white] * 8, [white] + [red] * 6 + [white]
    return [full, middle, middle, full]


def png(pixels):
    rows = b"".join(b"\0" + b"".join(bytes(pixel) for pixel in row) for row in pixels)

    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))

    header = struct.pack(">IIBBBBB", len(pixels[0]), len(pixels), 8, 2, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(rows, 9))
        + chunk(b"IEND", b"")
    )


def song():
    """Four bars of the Ode to Joy: a track with the tempo, one with the melody and one with the chords."""

    def number(n):
        """A length as MIDI writes it, seven bits in a byte."""
        out = [n & 0x7F]
        while n > 0x7F:
            n >>= 7
            out.insert(0, (n & 0x7F) | 0x80)
        return bytes(out)

    def track(events):
        """A track of (tick, message) pairs, each written after the time since the one before it."""
        body, last = b"", 0
        for tick, message in events:
            body += number(tick - last) + message
            last = tick
        body += b"\x00\xff\x2f\x00"
        return b"MTrk" + struct.pack(">I", len(body)) + body

    def meta(kind, data):
        return bytes([0xFF, kind]) + number(len(data)) + data

    beat = 480
    tempo = [
        (0, meta(0x03, b"Ode to Joy")),
        (0, meta(0x51, (500000).to_bytes(3, "big"))),
        (0, meta(0x58, bytes([4, 2, 24, 8]))),
        (0, meta(0x59, bytes([0, 0]))),
    ]
    melody, at = [(0, meta(0x03, b"Melody")), (0, bytes([0xC0, 73]))], 0
    lengths = [beat] * 12 + [beat * 3 // 2, beat // 2, beat * 2]
    for pitch, length in zip((64, 64, 65, 67, 67, 65, 64, 62, 60, 60, 62, 64, 64, 62, 62), lengths, strict=True):
        melody += [(at, bytes([0x90, pitch, 100])), (at + length, bytes([0x80, pitch, 0]))]
        at += length
    chords = [(0, meta(0x03, b"Chords")), (0, bytes([0xC1, 0]))]
    for bar_number, pitches in enumerate(((48, 52, 55), (43, 47, 50), (48, 52, 55), (43, 47, 50))):
        start = bar_number * beat * 4
        chords += [(start, bytes([0x91, pitch, 70])) for pitch in pitches]
        chords += [(start + beat * 4, bytes([0x81, pitch, 0])) for pitch in pitches]
    return b"MThd" + struct.pack(">IHHH", 6, 1, 3, beat) + track(tempo) + track(melody) + track(chords)


def clip():
    """An AVI video without compression: a red square moves to the right in three pictures, with a tone of 500 Hz."""
    width, height, pictures, rate = 16, 8, 3, 8000

    def chunk(name, body):
        return name + struct.pack("<I", len(body)) + body + bytes(len(body) % 2)

    def group(kind, *parts):
        return chunk(b"LIST", kind + b"".join(parts))

    def picture(number):
        """The pixels as AVI stores them: the lowest row first, and blue, green and red in each pixel."""
        square = range(1 + 5 * number, 5 + 5 * number)
        rows = [b"".join(b"\x20\x20\xd0" if x in square and 2 <= y < 6 else b"\xff\xff\xff" for x in range(width)) for y in range(height)]
        return b"".join(reversed(rows))

    size = width * height * 3
    samples = rate // 10
    tone = (b"\xb4" * 8 + b"\x4c" * 8) * (samples // 16)
    stream = "<4s4sIHHIIIIIIIIHHHH"
    video = struct.pack(stream, b"vids", b"DIB ", 0, 0, 0, 0, 1, 10, 0, pictures, size, 0, 0, 0, 0, width, height)
    sound = struct.pack(stream, b"auds", bytes(4), 0, 0, 0, 0, 1, rate, 0, samples * pictures, samples, 0, 1, 0, 0, 0, 0)
    header = group(
        b"hdrl",
        chunk(b"avih", struct.pack("<14I", 100_000, 10 * size + rate, 0, 0x10, pictures, 0, 2, size, width, height, 0, 0, 0, 0)),
        group(b"strl", chunk(b"strh", video), chunk(b"strf", struct.pack("<IiiHHIIiiII", 40, width, height, 1, 24, 0, size, 0, 0, 0, 0))),
        group(b"strl", chunk(b"strh", sound), chunk(b"strf", struct.pack("<HHIIHH", 1, 1, rate, rate, 1, 8))),
    )
    data, index = b"", b""
    for number in range(pictures):
        for name, body in ((b"00db", picture(number)), (b"01wb", tone)):
            index += name + struct.pack("<III", 0x10, 4 + len(data), len(body))
            data += chunk(name, body)
    return chunk(b"RIFF", b"AVI " + header + group(b"movi", data) + chunk(b"idx1", index))


def plate(length, width, height):
    """A box as an STL model: two triangles a side, each with the direction the side faces."""
    corners = [(x, y, z) for z in (0, height) for y in (0, width) for x in (0, length)]
    sides = (
        ((0, 0, -1), (0, 2, 3, 1)),
        ((0, 0, 1), (4, 5, 7, 6)),
        ((0, -1, 0), (0, 1, 5, 4)),
        ((0, 1, 0), (2, 6, 7, 3)),
        ((-1, 0, 0), (0, 4, 6, 2)),
        ((1, 0, 0), (1, 3, 7, 5)),
    )
    facets = b""
    for facing, (a, b, c, d) in sides:
        for triangle in ((a, b, c), (a, c, d)):
            numbers = [*facing, *(value for corner in triangle for value in corners[corner])]
            facets += struct.pack("<12fH", *numbers, 0)
    return b"plate 40 x 20 x 3 mm".ljust(80, b" ") + struct.pack("<I", 2 * len(sides)) + facets


def scan():
    """A DICOM image: what it shows, whose it is, its size and its values."""

    def element(group, number, kind, value):
        if len(value) % 2:
            value += b"\0" if kind == b"UI" else b" "
        long = kind == b"OW"
        size = b"\0\0" + struct.pack("<I", len(value)) if long else struct.pack("<H", len(value))
        return struct.pack("<HH", group, number) + kind + size + value

    def short(value):
        return struct.pack("<H", value)

    kind, name = b"1.2.840.10008.5.1.4.1.1.2", b"2.25.20260302"
    about = element(2, 0x02, b"UI", kind) + element(2, 0x03, b"UI", name) + element(2, 0x10, b"UI", b"1.2.840.10008.1.2.1")
    values = [100 * (x + 4 * y) for y in range(4) for x in range(4)]
    data = (
        element(0x08, 0x16, b"UI", kind)
        + element(0x08, 0x18, b"UI", name)
        + element(0x08, 0x20, b"DA", b"20260302")
        + element(0x08, 0x60, b"CS", b"CT")
        + element(0x10, 0x10, b"PN", b"Berg^Anna")
        + element(0x10, 0x20, b"LO", b"P-17")
        + element(0x18, 0x50, b"DS", b"2.5")
        + element(0x28, 0x02, b"US", short(1))
        + element(0x28, 0x04, b"CS", b"MONOCHROME2")
        + element(0x28, 0x10, b"US", short(4))
        + element(0x28, 0x11, b"US", short(4))
        + element(0x28, 0x100, b"US", short(16))
        + element(0x28, 0x101, b"US", short(12))
        + element(0x28, 0x102, b"US", short(11))
        + element(0x28, 0x103, b"US", short(0))
        + element(0x7FE0, 0x10, b"OW", struct.pack("<16H", *values))
    )
    return b"\0" * 128 + b"DICM" + element(2, 0, b"UL", struct.pack("<I", len(about))) + about + data


def gz(name, text):
    out = io.BytesIO()
    with gzip.GzipFile(filename=name, mode="wb", compresslevel=9, fileobj=out, mtime=WHEN) as file:
        file.write(text.encode())
    return out.getvalue()


def database(statements):
    with tempfile.TemporaryDirectory() as folder:
        path = pathlib.Path(folder) / "made.db"
        link = sqlite3.connect(path)
        link.execute("PRAGMA page_size = 1024")
        for statement, rows in statements:
            if rows is None:
                link.execute(statement)
            else:
                link.executemany(statement, rows)
        link.commit()
        link.close()
        made = bytearray(path.read_bytes())
    # Bytes 96 to 99 are the version number of the SQLite library that wrote
    # the file last. A fixed number keeps the file the same under any library.
    made[96:100] = struct.pack(">I", 3045000)
    return bytes(made)


def customers_db():
    return database([
        ("CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT, city TEXT)", None),
        ("INSERT INTO customers VALUES (?, ?, ?)", [
            (1, "Anna Berg", "Oslo"),
            (2, "Ben Okafor", "Leeds"),
            (3, "Carla Diaz", "Porto"),
        ]),
    ])


def shop_db():
    return database([
        ("CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT, email TEXT)", None),
        ("CREATE TABLE orders (id INTEGER PRIMARY KEY, customer INTEGER, total REAL, status TEXT, note TEXT)", None),
        ("INSERT INTO customers VALUES (?, ?, ?)", [
            (1, "Anna Berg", "anna@example.com"),
            (2, "Ben Okafor", "ben@example.com"),
            (3, "Carla Diaz", "carla@example.org"),
        ]),
        ("INSERT INTO orders VALUES (?, ?, ?, ?, ?)", [
            (4410, 1, 59.9, "paid", None),
            (4411, 2, 120.0, "refunded", "damaged in transit"),
            (4412, 1, 18.5, "paid", "gift, no invoice"),
            (4413, 3, 940.0, "open", "waiting for stock"),
        ]),
    ])


def release_zip():
    return zipped((
        ("README.txt", README),
        ("config/app.toml", APP_TOML),
        ("config/logging.toml", LOGGING_TOML),
        ("startup.log", STARTUP_LOG),
    ))


def zipped(files):
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for name, text in files:
            entry = zipfile.ZipInfo(name, ZIP_WHEN)
            entry.compress_type = zipfile.ZIP_DEFLATED
            entry.create_system = 3
            entry.external_attr = 0o644 << 16
            archive.writestr(entry, text)
    return out.getvalue()


def letter_docx():
    word = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
    parts = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"
    start = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
    files = (
        ("[Content_Types].xml", start
            + '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
            + '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            + f'<Override PartName="/word/document.xml" ContentType="{parts}"/></Types>'),
        ("_rels/.rels", start
            + '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            + '<Relationship Id="rId1" Target="word/document.xml" '
            + 'Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument"/></Relationships>'),
        ("word/document.xml", start
            + f'<w:document xmlns:w="{word}"><w:body><w:p><w:r><w:t>Dear Anna, the cables arrive on Monday.</w:t></w:r></w:p></w:body></w:document>'),
    )
    return zipped(files)


def shared_library():
    strings = b"\0".join((
        b"report-agent/2.4.1",
        b"https://updates.example.com/v2/latest.json",
        b"https://telemetry.example.net/ingest",
        b"/etc/report/agent.toml",
        b"cannot open the settings file",
        b"connection to 192.0.2.15:9100 failed",
    )) + b"\0"
    names = b"\0.text\0.rodata\0.shstrtab\0"
    text_at, code_length = 64, 96
    strings_at = text_at + code_length

    def address(text, after):
        """The distance from the instruction that ends at `after` in the code to a string."""
        return struct.pack("<i", strings_at + strings.index(text) - text_at - after)

    # The first function sends a report: it calls the second one and returns 1
    # or 0. The second opens a socket and calls the third, which returns the
    # address of the settings file's name.
    code = (
        bytes.fromhex("55 4889e5 4883ec20 897dfc")  # push rbp; mov rbp, rsp; sub rsp, 32; mov [rbp-4], edi
        + bytes.fromhex("488d3d") + address(b"https://telemetry", 0x12)  # lea rdi, the address of the server
        + bytes.fromhex("e819000000 85c0 7407")  # call 0x30; test eax, eax; je 0x22
        + bytes.fromhex("b801000000 eb02 31c0 c9 c3")  # mov eax, 1; jmp 0x24; xor eax, eax; leave; ret
        + bytes.fromhex("662e0f1f840000000000")  # a nop of ten bytes
        + bytes.fromhex("55 4889e5 4883ec10")  # push rbp; mov rbp, rsp; sub rsp, 16
        + bytes.fromhex("b829000000 0f05 4885c0 7805")  # mov eax, 41; syscall; test rax, rax; js 0x49
        + bytes.fromhex("e807000000 c9 c3 0f1f440000")  # call 0x50; leave; ret; a nop of five bytes
        + bytes.fromhex("488d05") + address(b"/etc/report", 0x57)  # lea rax, the name of the settings file
        + bytes.fromhex("c3 0f1f840000000000")  # ret; a nop of eight bytes
    )
    assert len(code) == code_length
    names_at = strings_at + len(strings)
    table_at = (names_at + len(names) + 7) // 8 * 8
    header = b"\x7fELF\x02\x01\x01" + bytes(9) + struct.pack(
        "<HHIQQQIHHHHHH", 3, 62, 1, 0, 0, table_at, 0, 64, 56, 0, 64, 4, 3
    )

    def section(name, kind, flags, at, size, align):
        return struct.pack("<IIQQQQIIQQ", name, kind, flags, at, at, size, 0, 0, align, 0)

    table = (
        bytes(64)
        + section(1, 1, 6, text_at, len(code), 16)
        + section(7, 1, 2, strings_at, len(strings), 1)
        + section(15, 3, 0, names_at, len(names), 1)
    )
    body = header + code + strings + names
    return body + bytes(table_at - len(body)) + table


def staff():
    """Sixty records of 20 bytes with no line ends: a number, a name, a state and a year."""
    names = ("ALICE", "BOB", "CAROL", "DAVID", "ERIN", "FRANK", "GRACE", "HENRY", "IRIS", "JACK", "KIM", "LEO", "MARIA")
    states = ("NY", "CA", "TX", "WA", "OR")
    records = (f"{n:04}{names[n % len(names)]:<10}{states[n % len(states)]}{2012 + n * 7 % 13}" for n in range(60))
    return "".join(records).encode()


def firmware():
    out = bytearray(b"FWIM" + struct.pack("<HHI", 3, 2, 8192))
    out += b"router-fw 3.2.0 build 1187\0"
    out += b"\xff" * (512 - len(out))
    out += png(disk(32, 16))
    out += b"\xff" * (4096 - len(out))
    out += gz("device.conf", DEVICE_CONF)
    out += b"\xff" * (8192 - len(out))
    return bytes(out)


def main():
    folder = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else pathlib.Path(__file__).resolve().parent.parent / "tests" / "documented"
    files = {
        "downloads/invoice": pdf(),
        "downloads/photo.txt": png(disk(48, 32)),
        "downloads/backup.dat": gz("orders.log", ORDERS),
        "downloads/customers.old": customers_db(),
        "downloads/meeting.txt": b"\xff\xfe" + MEETING.encode("utf-16-le"),
        "downloads/vault.img": random.Random(4096).randbytes(4096),
        "release.zip": release_zip(),
        "letter.docx": letter_docx(),
        "libreport.so": shared_library(),
        "song.mid": song(),
        "clip.avi": clip(),
        "plate.stl": plate(40, 20, 3),
        "icon.png": png(bar()),
        "scan.dcm": scan(),
        "shop.db": shop_db(),
        "firmware.bin": firmware(),
        "staff.dat": staff(),
    }
    for name, body in files.items():
        path = folder / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(body)
        print(f"{len(body):7} {name}")


if __name__ == "__main__":
    main()

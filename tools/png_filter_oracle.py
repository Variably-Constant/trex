"""The pixels src/png_simd.rs's tests hold it to, from Pillow.

For every sample layout whose pixel takes a whole number of bytes, and a run of
widths around the registers' sizes, builds a PNG of ten rows of the seeded stream,
each row's filter byte being (row + width) mod 5, so every filter meets the first
row and every other row. Pillow decodes the file, and this tool's own reading of
the filters, written from PNG's specification, must give what Pillow gives: Pillow
keeps only the high byte of a sixteen-bit sample outside gray, makes sixteen-bit
gray with alpha into RGBA, and gives gray's two bytes through its I;16B raw mode.
Prints one Rust table row: the color type, the bit depth, the width, and the CRC-32
of the rows' samples as the file holds them.

    python -u -I -X utf8 tools/png_filter_oracle.py
"""
import io
import struct
import zlib

from PIL import Image

KINDS = [(0, 8, 1), (0, 16, 2), (4, 8, 2), (4, 16, 4), (2, 8, 3), (2, 16, 6), (6, 8, 4), (6, 16, 8)]
WIDTHS = [1, 2, 3, 5, 7, 8, 15, 16, 17, 31, 33, 65, 100, 257]
HEIGHT = 10
MASK = (1 << 64) - 1


def stream(n):
    x = 0x9E3779B97F4A7C15
    out = bytearray()
    for _ in range(n):
        x ^= (x << 13) & MASK
        x ^= x >> 7
        x ^= (x << 17) & MASK
        out.append((x >> 40) & 0xFF)
    return bytes(out)


def predicted(a, b, c):
    p = a + b - c
    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    return b if pb <= pc else c


def unfiltered(filtered, row_bytes, step):
    out = bytearray()
    prior = bytes(row_bytes)
    for y in range(HEIGHT):
        at = y * (row_bytes + 1)
        kind = filtered[at]
        file = filtered[at + 1 : at + 1 + row_bytes]
        row = bytearray(row_bytes)
        for x in range(row_bytes):
            a = row[x - step] if x >= step else 0
            b = prior[x]
            c = prior[x - step] if x >= step else 0
            guess = (0, a, b, (a + b) >> 1, predicted(a, b, c))[kind]
            row[x] = (file[x] + guess) & 0xFF
        out += row
        prior = row
    return bytes(out)


def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


def png(width, depth, color, filtered):
    header = struct.pack(">IIBBBBB", width, HEIGHT, depth, color, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(filtered)) + chunk(b"IEND", b"")


def main():
    for color, depth, step in KINDS:
        for width in WIDTHS:
            row_bytes = width * step
            bytes_of_rows = stream(HEIGHT * row_bytes)
            filtered = bytearray()
            for y in range(HEIGHT):
                filtered.append((y + width) % 5)
                filtered += bytes_of_rows[y * row_bytes : (y + 1) * row_bytes]
            pixels = unfiltered(filtered, row_bytes, step)
            image = Image.open(io.BytesIO(png(width, depth, color, bytes(filtered))))
            image.load()
            if depth == 8:
                seen, want = image.tobytes(), pixels
            elif color == 0:
                seen, want = image.tobytes("raw", "I;16B"), pixels
            elif color == 4:
                seen = image.tobytes()
                want = b"".join(bytes([pixels[i], pixels[i], pixels[i], pixels[i + 2]]) for i in range(0, len(pixels), 4))
            else:
                seen, want = image.tobytes(), pixels[0::2]
            if seen != want:
                raise SystemExit(f"Pillow and the specification differ at color {color}, depth {depth}, width {width}")
            print(f"        ({color}, {depth}, {width}, 0x{zlib.crc32(pixels):08X}),")


if __name__ == "__main__":
    main()

"""The CRC values src/crc_simd.rs's tests hold it to, from Python's zlib and lzma.

Prints one Rust table row for each length: the length, gzip's CRC-32 of the
seeded stream's first bytes, bzip2's, Ogg's and xz's CRC-64. bzip2 and Ogg read a
byte's high bit first: a high-bit-first CRC is the low-bit-first CRC of the bytes
with their bits reversed, reversed back, so zlib.crc32 gives both. bzip2 starts
from all ones and inverts the end, as zlib does. Ogg starts from zero and does not
invert: zlib.crc32(d, s) is the complement of the raw update from the complement
of s, so a start of all ones runs the raw update from zero. The CRC-64 is the check
liblzma writes into an xz stream, read from the eight bytes before the index,
which the footer's backward size places; no bytes make no block and no check, and
their CRC is zero.

    python -u -I -X utf8 tools/crc_oracle.py
"""
import lzma
import zlib

LENGTHS = [
    0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129, 255, 256, 257,
    511, 512, 513, 1023, 1024, 1025, 4095, 4096, 4097, 65535, 65536, 1048577,
]
REVERSED = bytes(int(f"{b:08b}"[::-1], 2) for b in range(256))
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


def reflect32(v):
    return int(f"{v:032b}"[::-1], 2)


def crc64(data):
    if not data:
        return 0
    xz = lzma.compress(data, format=lzma.FORMAT_XZ, check=lzma.CHECK_CRC64, preset=0)
    index_at = len(xz) - 12 - (int.from_bytes(xz[-8:-4], "little") + 1) * 4
    return int.from_bytes(xz[index_at - 8 : index_at], "little")


def main():
    data = stream(max(LENGTHS))
    for n in LENGTHS:
        part = data[:n]
        turned = part.translate(REVERSED)
        gzip = zlib.crc32(part) & 0xFFFFFFFF
        bzip2 = reflect32(zlib.crc32(turned) & 0xFFFFFFFF)
        ogg = reflect32(~zlib.crc32(turned, 0xFFFFFFFF) & 0xFFFFFFFF)
        print(f"        ({n}, 0x{gzip:08X}, 0x{bzip2:08X}, 0x{ogg:08X}, 0x{crc64(part):016X}),")


if __name__ == "__main__":
    main()

"""The Adler-32 values src/adler_simd.rs's tests hold it to, from Python's zlib.

Prints one Rust table row for each length: the length, the Adler-32 of the seeded
stream's first bytes, and of that many bytes of 0xFF, the bytes that bring the
sums closest to overflow.

    python -u -I -X utf8 tools/adler_oracle.py
"""
import zlib

LENGTHS = [
    0, 1, 2, 3, 4, 7, 8, 9, 15, 16, 17, 31, 32, 33, 47, 48, 63, 64, 65, 79, 80, 95, 96, 111, 112, 127, 128, 129,
    255, 256, 257, 1023, 1024, 1025, 5503, 5504, 5505, 5535, 5536, 5537, 5551, 5552, 5553, 11104, 11105, 65535,
    65536, 1048577,
]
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


def main():
    data = stream(max(LENGTHS))
    for n in LENGTHS:
        print(f"        ({n}, 0x{zlib.adler32(data[:n]):08X}, 0x{zlib.adler32(bytes([0xFF]) * n):08X}),")


if __name__ == "__main__":
    main()

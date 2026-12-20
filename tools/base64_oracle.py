"""The base64 texts src/base64_simd.rs's tests hold it to, from Python's base64.

For each length, the seeded stream's first bytes in the standard alphabet with
padding and in the URL-safe alphabet without it. Prints one Rust table row: the
length, the CRC-32 of the standard text, of the URL-safe one, and of the bytes,
which Python's decoders give back from both texts.

    python -u -I -X utf8 tools/base64_oracle.py
"""
import base64
import zlib

LENGTHS = [0, 1, 2, 3, 4, 11, 12, 13, 23, 24, 25, 47, 48, 49, 95, 96, 97, 191, 192, 193, 1000, 4096, 65537]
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
        part = data[:n]
        standard = base64.b64encode(part)
        url = base64.urlsafe_b64encode(part).rstrip(b"=")
        if base64.b64decode(standard) != part or base64.urlsafe_b64decode(url + b"=" * (-len(url) % 4)) != part:
            raise SystemExit(f"Python's decoders do not give back {n} bytes")
        print(f"        ({n}, 0x{zlib.crc32(standard):08X}, 0x{zlib.crc32(url):08X}, 0x{zlib.crc32(part):08X}),")


if __name__ == "__main__":
    main()

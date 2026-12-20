"""The byte histograms src/measured.rs's tests hold Histogram::of to, from numpy.

For each input and length: numpy's count of each byte value over the input's first
bytes, and over each of its four lanes, the bytes at places 0, 1, 2 and 3 modulo 4,
each histogram as one number, the sum over the values v of the count of v times
1,000,003 to the power v, modulo 2^61 - 1. Input 0 is the seeded stream, 1 zeros,
2 a line of prose repeated. Prints one Rust table row for each.

    python -u -I -X utf8 tools/histogram_oracle.py
"""
import numpy as np

LENGTHS = [0, 1, 3, 4, 5, 63, 64, 255, 256, 257, 1000, 4096, 65537]
MASK = (1 << 64) - 1
MODULUS = (1 << 61) - 1
BASE = 1_000_003
PROSE = b"The quick brown fox jumps over the lazy dog, and the dog sleeps on. "


def stream(n):
    x = 0x9E3779B97F4A7C15
    out = bytearray()
    for _ in range(n):
        x ^= (x << 13) & MASK
        x ^= x >> 7
        x ^= (x << 17) & MASK
        out.append((x >> 40) & 0xFF)
    return np.frombuffer(bytes(out), dtype=np.uint8)


def digest(values):
    counts = np.bincount(values, minlength=256)
    total, power = 0, 1
    for c in counts:
        total = (total + int(c) * power) % MODULUS
        power = power * BASE % MODULUS
    return total


def main():
    longest = max(LENGTHS)
    prose = np.frombuffer((PROSE * (longest // len(PROSE) + 1))[:longest], dtype=np.uint8)
    inputs = [stream(longest), np.zeros(longest, dtype=np.uint8), prose]
    for kind, data in enumerate(inputs):
        for n in LENGTHS:
            part = data[:n]
            lanes = ", ".join(str(digest(part[j::4])) for j in range(4))
            print(f"        ({kind}, {n}, {digest(part)}, {lanes}),")


if __name__ == "__main__":
    main()

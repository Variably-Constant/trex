"""The integer sums src/span_simd.rs's tests hold it to, from numpy.

For each length and lag: the sum of the seeded stream's first bytes, the sum of
their squares, the sum of the products of each byte and the byte the lag on, and
the squares and the products over that many bytes of 0xFF, the bytes that bring
the sums nearest to carrying. Prints one Rust table row for each.

    python -u -I -X utf8 tools/span_oracle.py
"""
import numpy as np

CASES = [
    (0, 1), (1, 1), (15, 1), (16, 1), (17, 2), (63, 3), (64, 1), (65, 64), (127, 7), (128, 17),
    (1000, 1), (1000, 2), (1000, 65), (4096, 300), (65536, 1), (65537, 4096), (262144, 3), (1048576, 1), (1048613, 777),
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
    return np.frombuffer(bytes(out), dtype=np.uint8).astype(np.uint64)


def products(a, lag):
    return int((a[:-lag] * a[lag:]).sum()) if lag < len(a) else 0


def main():
    seeded = stream(max(n for n, _ in CASES))
    for n, lag in CASES:
        part, ones = seeded[:n], np.full(n, 255, dtype=np.uint64)
        print(f"        ({n}, {lag}, {int(part.sum())}, {int((part * part).sum())}, {products(part, lag)}, {int((ones * ones).sum())}, {products(ones, lag)}),")


if __name__ == "__main__":
    main()

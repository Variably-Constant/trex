"""The period scan's sums and search src/period_simd.rs's tests hold it to, from numpy.

For each input, window and count of lags: the window's sums of the products of each
byte and the byte each lag on, as one number (each lag's sum times its place from
one, added), and the search's answer: the lag of the greatest correlation above zero,
the first where two are equal, and that correlation's bits, each lag's correlation its
sum centered on the window's mean over the window's variance times its length, in the
order of the period scan's own arithmetic, every step a float64 one. Prints one Rust
table row for each.

    python -u -I -X utf8 tools/period_oracle.py
"""
import struct

import numpy as np

# (input, window, lags asked, window's end): input 0 is the seeded stream, 1 a period
# of 37 under its low bits.
CASES = [
    (0, 512, 128, 512), (0, 512, 128, 4096), (0, 512, 128, 9999), (0, 256, 64, 300), (0, 100, 50, 5000),
    (0, 64, 32, 64), (0, 8, 4, 1000), (0, 4096, 1000, 8192), (0, 512, 7, 2000), (0, 512, 9, 2000), (0, 512, 10, 2000),
    (1, 512, 128, 512), (1, 512, 128, 4096), (1, 512, 128, 9999), (1, 256, 64, 300), (1, 100, 50, 5000),
    (1, 64, 32, 64), (1, 8, 4, 1000), (1, 4096, 1000, 8192), (1, 512, 7, 2000), (1, 512, 9, 2000), (1, 512, 10, 2000),
]
LENGTH = 10_000
MASK = (1 << 64) - 1


def stream(n):
    x = 0x9E3779B97F4A7C15
    out = bytearray()
    for _ in range(n):
        x ^= (x << 13) & MASK
        x ^= x >> 7
        x ^= (x << 17) & MASK
        out.append((x >> 40) & 0xFF)
    return np.frombuffer(bytes(out), dtype=np.uint8).astype(np.int64)


def periodic(seeded):
    i = np.arange(len(seeded), dtype=np.int64)
    return ((i % 37) * 7 + (seeded & 15)) & 255


def search(window, cross, hi):
    win = len(window)
    prefix = np.concatenate([np.zeros(1, dtype=np.int64), np.cumsum(window)])
    n = float(win)
    m = float(prefix[win]) / n
    denom = float(np.dot(window, window)) - n * m * m
    if not denom > np.finfo(np.float64).eps:
        return 0, 0.0
    lags = np.arange(2, hi + 1, dtype=np.int64)
    a = (prefix[win - lags] - prefix[0]).astype(np.float64)
    b = (prefix[win] - prefix[lags]).astype(np.float64)
    length = (win - lags).astype(np.float64)
    c = np.array(cross, dtype=np.float64)
    corr = (c - m * (a + b)) + (length * m) * m
    r = corr / denom
    best_lag, best = 0, 0.0
    for lag, value in zip(lags, r):
        if value > best:
            best_lag, best = int(lag), float(value)
    return best_lag, best


def main():
    seeded = stream(LENGTH)
    inputs = [seeded, periodic(seeded)]
    for kind, win, max_lag, end in CASES:
        hi = min(max_lag, win // 2)
        window = inputs[kind][end - win:end]
        cross = [int(np.dot(window[:win - lag], window[lag:])) for lag in range(2, hi + 1)]
        digest = sum(place * c for place, c in enumerate(cross, start=1))
        lag, best = search(window, cross, hi)
        bits = struct.unpack("<Q", struct.pack("<d", best))[0]
        print(f"        ({kind}, {win}, {max_lag}, {end}, {digest}, {lag}, 0x{bits:016X}),")


if __name__ == "__main__":
    main()

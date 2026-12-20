"""The UTF-16 readings src/utf16_simd.rs's tests hold it to, from Python's codecs.

For each mix of kinds of unit and each length, draws that many units: ASCII, control,
two-byte, three-byte, a surrogate pair, a high or a low surrogate with no partner,
each kind one eighth of the draws its mix gives it. Prints one Rust table row: the
mix, the length, and the CRC-32 of the UTF-8 Python's decoder makes of them with a
surrogate with no partner replaced. The two byte orders are checked to give the
same.

    python -u -I -X utf8 tools/utf16_oracle.py
"""
import zlib

MIXES = [b"aaaaaaaa", b"aaaaaa22", b"22222222", b"33333333", b"aa223333", b"aaa23ppp", b"aaaaaaac", b"aa23pphl"]
LENGTHS = [0, 1, 2, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 100, 257, 1000, 4099]
MASK = (1 << 64) - 1


def drawn(count, mix, seed):
    x = 0x9E3779B97F4A7C15 ^ seed
    out = []
    while len(out) < count:
        x ^= (x << 13) & MASK
        x ^= x >> 7
        x ^= (x << 17) & MASK
        v = (x >> 16) & 0xFFFF
        kind = mix[x & 7]
        if kind == ord("a"):
            out.append(v % 0x60 + 0x20)
        elif kind == ord("c"):
            out.append(v % 0x20)
        elif kind == ord("2"):
            out.append(v % 0x780 + 0x80)
        elif kind == ord("3"):
            out.append(v % 0x4000 + 0x4E00)
        elif kind == ord("p"):
            out.append(v % 0x400 + 0xD800)
            out.append(((x >> 32) & 0xFFFF) % 0x400 + 0xDC00)
        elif kind == ord("h"):
            out.append(v % 0x400 + 0xD800)
        else:
            out.append(v % 0x400 + 0xDC00)
    return out[:count]


def main():
    for m, mix in enumerate(MIXES):
        for n in LENGTHS:
            units = drawn(n, mix, m * 10_000 + n)
            little = b"".join(u.to_bytes(2, "little") for u in units)
            big = b"".join(u.to_bytes(2, "big") for u in units)
            text = little.decode("utf-16-le", "replace").encode("utf-8")
            if text != big.decode("utf-16-be", "replace").encode("utf-8"):
                raise SystemExit(f"the byte orders differ at mix {m}, {n} units")
            print(f"        ({m}, {n}, 0x{zlib.crc32(text):08X}),")


if __name__ == "__main__":
    main()

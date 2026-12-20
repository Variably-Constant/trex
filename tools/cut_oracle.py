"""The counts src/cut_simd.rs's tests hold it to, from Python's bytes and codecs.

For each kind of input and each length, draws whole pieces of the kind until the
bytes reach the length: text with every line ending, text of every UTF-8 width,
and bytes thick with zeros. Prints one Rust table row: the kind, the length
asked for, the line feeds, the carriage returns, the line feeds right after a
carriage return, the UTF-16 code units the bytes make as UTF-8 text, the zero
bytes at even and at odd places, and the counts of each byte value as one
number, the sum over the values v of the count of v times 1,000,003 to the power
v, modulo 2^61 - 1. Then, for a few of the lengths, a row of the byte values the
bytes hold, one bit for each, the bit of value v bit v & 63 of word v >> 6.

    python -u -I -X utf8 tools/cut_oracle.py
"""

KINDS = [
    ["a", "b", " ", "\n", "\r\n", "\r", "\n\n", "\r\r\n", "word", "\t"],
    ["a", "e", "é", "中", "\U0001F600", " ", "\n", " ", "\U0010FFFF", "z"],
    ["\0", "\0\0", "a", "\0b", "c\0", "\n", "ab", "\0\0\0", "\r\n", "x"],
]
LENGTHS = [0, 1, 2, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129, 255, 256, 1000, 2048, 4096, 4097, 65536, 70001, 1048581]
HELD_LENGTHS = [0, 1, 7, 8, 9, 2048, 70001]
MASK = (1 << 64) - 1
MODULUS = (1 << 61) - 1


def drawn(kind, count):
    x = 0x9E3779B97F4A7C15 ^ (kind * 1_000_003 + count)
    out = bytearray()
    while len(out) < count:
        x ^= (x << 13) & MASK
        x ^= x >> 7
        x ^= (x << 17) & MASK
        out += KINDS[kind][(x >> 33) % len(KINDS[kind])].encode("utf-8")
    return bytes(out)


def digest(b):
    total, power = 0, 1
    for value in range(256):
        total = (total + b.count(bytes([value])) * power) % MODULUS
        power = power * 1_000_003 % MODULUS
    return total


def held(b):
    words = [0, 0, 0, 0]
    for value in set(b):
        words[value >> 6] |= 1 << (value & 63)
    return ", ".join(f"0x{word:016X}" for word in words)


def main():
    for kind in range(len(KINDS)):
        for n in LENGTHS:
            b = drawn(kind, n)
            units = len(b.decode("utf-8").encode("utf-16-le")) // 2
            feeds, returns, pairs = b.count(b"\n"), b.count(b"\r"), b.count(b"\r\n")
            print(f"        ({kind}, {n}, {feeds}, {returns}, {pairs}, {units}, {b[0::2].count(0)}, {b[1::2].count(0)}, {digest(b)}),")
    print("the values held:")
    for kind in range(len(KINDS)):
        for n in HELD_LENGTHS:
            print(f"        ({kind}, {n}, [{held(drawn(kind, n))}]),")


if __name__ == "__main__":
    main()

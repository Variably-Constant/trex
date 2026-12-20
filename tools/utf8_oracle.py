"""The UTF-8 verdicts src/utf8_simd.rs's tests hold it to, from Python's codecs.

For each length, 2,000 cases: a text of many-byte characters repeated and cut to
that length, which can cut a character, with one byte set to a drawn value at a
drawn place. A case's verdict is 1 where Python's strict UTF-8 decoder takes it
and 0 where it refuses. Prints one Rust table row for each length: the length and
the CRC-32 of the verdicts' bytes.

    python -u -I -X utf8 tools/utf8_oracle.py
"""
import zlib

TEXT = "plain ascii words héllo wörld ñandú €uro 日本語のテキスト 😀🎉 Grüße Здравствуйте مرحبا "
LENGTHS = [0, 1, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129, 1000, 4097]
COUNT = 2000
MASK = (1 << 64) - 1


def verdict(case):
    try:
        case.decode("utf-8", "strict")
    except UnicodeDecodeError:
        return 0
    return 1


def main():
    bytes_of_text = TEXT.encode("utf-8")
    for length in LENGTHS:
        whole = (bytes_of_text * (length // len(bytes_of_text) + 1))[:length]
        x = 0x9E3779B97F4A7C15 ^ length
        verdicts = bytearray()
        for _ in range(COUNT):
            x ^= (x << 13) & MASK
            x ^= x >> 7
            x ^= (x << 17) & MASK
            case = bytearray(whole)
            if length > 0:
                case[(x >> 8) % length] = x & 0xFF
            verdicts.append(verdict(bytes(case)))
        print(f"        ({length}, 0x{zlib.crc32(bytes(verdicts)):08X}),")


if __name__ == "__main__":
    main()

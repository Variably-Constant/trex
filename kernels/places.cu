// The places a print can start, found across bytes resident on the device.
//
// `table` holds three rows of 256 bytes, one for each offset into a place, whose
// bits are the groups a byte at that offset can belong to. A place fits where the
// three rows share a bit. The answer is a bitmap of a fixed size, which no number
// of places can overflow: one word for each 512 words of `bytes`, and in it one bit
// for each 16, set where a place starts in those 64 bytes. Each thread of the grid
// owns one word of the bitmap, so no two threads write the same word.
//
// A place reads into the word after its own, so the last word of `bytes` has no
// answer here, and the host reads those bytes itself.
extern "C" __global__ void trex_places(
    const unsigned* bytes,
    const unsigned char* table,
    unsigned* bitmap,
    unsigned slots,
    unsigned words)
{
    unsigned slot = blockIdx.x * blockDim.x + threadIdx.x;
    if (slot >= slots) return;
    unsigned first = slot << 9;
    unsigned out = 0;
    for (unsigned i = 0; i < 512; ++i) {
        unsigned k = first + i;
        if (k + 1 >= words) break;
        unsigned long long both = ((unsigned long long)bytes[k + 1] << 32) | bytes[k];
        for (unsigned p = 0; p < 4; ++p) {
            unsigned groups = table[(unsigned)(both >> (8 * p)) & 255];
            if (groups == 0) continue;
            groups &= table[256 + ((unsigned)(both >> (8 * p + 8)) & 255)];
            if (groups == 0) continue;
            groups &= table[512 + ((unsigned)(both >> (8 * p + 16)) & 255)];
            if (groups != 0) {
                out |= 1u << (i >> 4);
                break;
            }
        }
    }
    bitmap[slot] = out;
}

// The reader of UTF-8 one byte at a time, as the host's Utf8Edges reads it: state
// 0 is between characters, 1 is broken for good, and 2 to 8 are the continuation
// bytes a character still needs with the ranges its next one may take.
__device__ unsigned trex_utf8_step(unsigned state, unsigned byte)
{
    switch (state) {
    case 0:
        if (byte < 0x80u) return 0;
        if (byte >= 0xC2u && byte <= 0xDFu) return 2;
        if (byte == 0xE0u) return 4;
        if ((byte >= 0xE1u && byte <= 0xECu) || byte == 0xEEu || byte == 0xEFu) return 3;
        if (byte == 0xEDu) return 5;
        if (byte == 0xF0u) return 7;
        if (byte >= 0xF1u && byte <= 0xF3u) return 6;
        if (byte == 0xF4u) return 8;
        return 1;
    case 2: return (byte >= 0x80u && byte <= 0xBFu) ? 0 : 1;
    case 3: return (byte >= 0x80u && byte <= 0xBFu) ? 2 : 1;
    case 4: return (byte >= 0xA0u && byte <= 0xBFu) ? 2 : 1;
    case 5: return (byte >= 0x80u && byte <= 0x9Fu) ? 2 : 1;
    case 6: return (byte >= 0x80u && byte <= 0xBFu) ? 3 : 1;
    case 7: return (byte >= 0x90u && byte <= 0xBFu) ? 3 : 1;
    case 8: return (byte >= 0x80u && byte <= 0x8Fu) ? 3 : 1;
    default: return 1;
    }
}

// Every cut the host's ladder reads of a slot, for each whole slot of 512 words of
// `bytes`, sixteen words a slot in `cuts`: the line feeds it holds; the offset of
// its first NUL, or all ones; the 256 bits of the byte values it holds; and for
// each of the nine states a UTF-8 reader can enter it in, the state it leaves in,
// four bits each, eight in one word and the ninth in the next. None of it depends
// on a pattern, so a file kept on the device is read for it once. Each thread
// owns one slot.
extern "C" __global__ void trex_cuts(
    const unsigned* bytes,
    unsigned* cuts,
    unsigned slots)
{
    unsigned slot = blockIdx.x * blockDim.x + threadIdx.x;
    if (slot >= slots) return;
    const unsigned* words = bytes + (slot << 9);
    const unsigned char* at = (const unsigned char*)words;
    unsigned feeds = 0;
    unsigned nul = 0xFFFFFFFFu;
    unsigned held[8] = {0, 0, 0, 0, 0, 0, 0, 0};
    for (unsigned k = 0; k < 512; ++k) {
        unsigned word = words[k];
        feeds += __popc(__vcmpeq4(word, 0x0A0A0A0Au)) >> 3;
        unsigned zeros = __vcmpeq4(word, 0u);
        if (zeros != 0 && nul == 0xFFFFFFFFu) nul = (k << 2) + ((__ffs(zeros) - 1) >> 3);
        for (unsigned b = 0; b < 4; ++b) {
            unsigned byte = (word >> (b << 3)) & 255u;
            unsigned bit = 1u << (byte & 31u);
            #pragma unroll
            for (unsigned w = 0; w < 8; ++w) held[w] |= ((byte >> 5) == w) ? bit : 0u;
        }
    }
    // Whatever state a reader enters in, by the first byte that is not a
    // continuation byte it is between characters or broken, so one reading from
    // there serves every entry.
    unsigned first = 0;
    while (first < 2048u && (at[first] & 0xC0u) == 0x80u) ++first;
    unsigned rest = 0;
    for (unsigned i = first; i < 2048u && rest != 1; ) {
        if (rest == 0 && (i & 3u) == 0 && (words[i >> 2] & 0x80808080u) == 0) {
            i += 4;
            continue;
        }
        rest = trex_utf8_step(rest, at[i]);
        ++i;
    }
    unsigned edges = 0;
    unsigned ninth = 0;
    for (unsigned entry = 0; entry < 9; ++entry) {
        unsigned state = entry;
        for (unsigned i = 0; i < first && state != 1; ++i) state = trex_utf8_step(state, at[i]);
        unsigned leaves = (first == 2048u) ? state : (state == 0 ? rest : 1u);
        if (entry < 8) edges |= leaves << (entry << 2); else ninth = leaves;
    }
    unsigned* out = cuts + (slot << 4);
    out[0] = feeds;
    out[1] = nul;
    #pragma unroll
    for (unsigned w = 0; w < 8; ++w) out[2 + w] = held[w];
    out[10] = edges;
    out[11] = ninth;
    out[12] = 0;
    out[13] = 0;
    out[14] = 0;
    out[15] = 0;
}

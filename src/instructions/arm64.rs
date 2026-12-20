//! A classifier for arm64 machine code: four bytes a word, little-endian,
//! each read by its encoding group into its class, its mnemonic where the
//! group names one, its immediate, its offset and its branch target. Every
//! word is an instruction of four bytes; a word of an unallocated group is
//! `invalid`, and bytes after the last whole word are one invalid
//! instruction.

use super::{shape_of, Class, Instr, Mark};

const COND: [&str; 16] =
    ["b.eq", "b.ne", "b.cs", "b.cc", "b.mi", "b.pl", "b.vs", "b.vc", "b.hi", "b.ls", "b.ge", "b.lt", "b.gt", "b.le", "b.al", "b.nv"];

/// `value`, a field of `bits` bits, sign-extended.
fn signed(value: u32, bits: u32) -> i64 {
    let shift = 64 - bits;
    (i64::from(value) << shift) >> shift
}

/// The name, class and width of a load or store of one register by its size
/// and opc fields.
fn load_store(size: u32, opc: u32, vector: bool) -> (&'static str, Class, u16) {
    if vector {
        let bits: u16 = match (size, opc >> 1) {
            (0, 1) => 128,
            (s, _) => 8 << s,
        };
        return (if opc & 1 == 1 { "ldr" } else { "str" }, Class::Vector, bits);
    }
    let bits: u16 = 8 << size;
    let name = match (size, opc) {
        (0, 0) => "strb",
        (0, 1) => "ldrb",
        (0, _) => "ldrsb",
        (1, 0) => "strh",
        (1, 1) => "ldrh",
        (1, _) => "ldrsh",
        (2, 2) => "ldrsw",
        (3, 2) => return ("prfm", Class::Nop, 64),
        (_, 0) => "str",
        _ => "ldr",
    };
    (name, Class::Mov, bits)
}

/// The word `w` at offset `at`, classified.
fn classify(w: u32, at: usize) -> Instr {
    use Class::{Arith, Branch, Call, Compare, Invalid, Jump, Logic, Mov, Nop, Ret, Syscall, System, Vector};
    let pc = at as i64;
    let mut i = Instr { len: 4, opcode: w >> 24, size: if w >> 31 == 1 { 64 } else { 32 }, ..Instr::default() };
    // The bits of the word that are a number, zeroed in the shape.
    let mut mask = 0u32;
    let rd = w & 31;
    let rn = (w >> 5) & 31;
    let sf64 = w >> 31 == 1;
    let mut set = |class: Class, name: &'static str| {
        i.class = class;
        i.mnemonic = Some(name);
    };
    match (w >> 25) & 0xF {
        0b0000 => {
            if w >> 16 == 0 {
                set(System, "udf");
                i.imm = Some(i64::from(w & 0xFFFF));
                mask = 0xFFFF;
            } else {
                i.class = Invalid;
            }
        }
        0b0010 => set(Vector, "sve"),
        0b0001 | 0b0011 => i.class = Invalid,
        0b1000 | 0b1001 => match (w >> 23) & 7 {
            0 | 1 => {
                let imm = signed(((w >> 5) & 0x7FFFF) << 2 | ((w >> 29) & 3), 21);
                mask = (3 << 29) | (0x7FFFF << 5);
                i.size = 64;
                if sf64 {
                    set(Mov, "adrp");
                    i.imm = Some(imm << 12);
                    i.target = Some((pc & !0xFFF) + (imm << 12));
                } else {
                    set(Mov, "adr");
                    i.imm = Some(imm);
                    i.target = Some(pc + imm);
                }
            }
            2 | 3 => {
                let sub = (w >> 30) & 1 == 1;
                let flags = (w >> 29) & 1 == 1;
                let imm12 = (w >> 10) & 0xFFF;
                let imm = i64::from(imm12) << (12 * ((w >> 22) & 1));
                i.imm = Some(imm);
                mask = 0xFFF << 10;
                if flags && rd == 31 {
                    set(Compare, if sub { "cmp" } else { "cmn" });
                } else if !sub && !flags && imm12 == 0 && (rd == 31 || rn == 31) {
                    set(Mov, "mov");
                    if rd == 29 && rn == 31 {
                        i.mark = Mark::SetFrame;
                    }
                } else {
                    set(Arith, match (sub, flags) {
                        (false, false) => "add",
                        (false, true) => "adds",
                        (true, false) => "sub",
                        (true, true) => "subs",
                    });
                    if sub && !flags && rd == 31 && rn == 31 {
                        i.frame = u32::try_from(imm).unwrap_or(u32::MAX);
                    }
                }
            }
            4 => {
                i.imm = Some(i64::from((w >> 10) & 0x1FFF));
                mask = 0x1FFF << 10;
                match (w >> 29) & 3 {
                    0 => set(Logic, "and"),
                    1 => set(Logic, "orr"),
                    2 => set(Logic, "eor"),
                    _ => set(if rd == 31 { Compare } else { Logic }, if rd == 31 { "tst" } else { "ands" }),
                }
            }
            5 => {
                let imm16 = (w >> 5) & 0xFFFF;
                i.imm = Some(i64::from(imm16) << (16 * ((w >> 21) & 3)));
                mask = 0xFFFF << 5;
                match (w >> 29) & 3 {
                    0 => set(Mov, "movn"),
                    2 => set(Mov, "movz"),
                    3 => set(Mov, "movk"),
                    _ => i.class = Invalid,
                }
            }
            6 => {
                i.imm = Some(i64::from((w >> 16) & 0x3F));
                mask = 0xFFF << 10;
                match (w >> 29) & 3 {
                    0 => set(Logic, "sbfm"),
                    1 => set(Logic, "bfm"),
                    2 => set(Logic, "ubfm"),
                    _ => i.class = Invalid,
                }
            }
            _ => {
                set(Logic, "extr");
                i.imm = Some(i64::from((w >> 10) & 0x3F));
                mask = 0x3F << 10;
            }
        },
        0b1010 | 0b1011 => {
            if (w >> 26) & 0x1F == 0b00101 {
                let imm = signed(w & 0x3FF_FFFF, 26) << 2;
                mask = 0x3FF_FFFF;
                set(if sf64 { Call } else { Jump }, if sf64 { "bl" } else { "b" });
                i.imm = Some(imm);
                i.target = Some(pc + imm);
                i.size = 64;
            } else if (w >> 25) & 0x3F == 0b011010 {
                let imm = signed((w >> 5) & 0x7FFFF, 19) << 2;
                mask = 0x7FFFF << 5;
                set(Branch, if (w >> 24) & 1 == 1 { "cbnz" } else { "cbz" });
                i.imm = Some(imm);
                i.target = Some(pc + imm);
            } else if (w >> 25) & 0x3F == 0b011011 {
                let imm = signed((w >> 5) & 0x3FFF, 14) << 2;
                mask = 0x3FFF << 5;
                set(Branch, if (w >> 24) & 1 == 1 { "tbnz" } else { "tbz" });
                i.imm = Some(imm);
                i.target = Some(pc + imm);
            } else if (w >> 25) == 0x2A {
                let imm = signed((w >> 5) & 0x7FFFF, 19) << 2;
                mask = 0x7FFFF << 5;
                set(Branch, COND[(w & 15) as usize]);
                i.imm = Some(imm);
                i.target = Some(pc + imm);
                i.size = 64;
            } else if w >> 24 == 0xD4 {
                i.imm = Some(i64::from((w >> 5) & 0xFFFF));
                mask = 0xFFFF << 5;
                i.size = 64;
                match ((w >> 21) & 7, w & 3) {
                    (0, 1) => set(Syscall, "svc"),
                    (0, 2) => set(Syscall, "hvc"),
                    (0, 3) => set(Syscall, "smc"),
                    (1, 0) => set(System, "brk"),
                    (2, 0) => set(System, "hlt"),
                    (5, 1..=3) => set(System, "dcps"),
                    _ => i.class = Invalid,
                }
            } else if w >> 24 == 0xD5 {
                i.size = 64;
                if w >> 12 == 0xD5032 {
                    let name = match (w >> 5) & 0x7F {
                        0 => "nop",
                        1 => "yield",
                        2 => "wfe",
                        3 => "wfi",
                        4 => "sev",
                        5 => "sevl",
                        0x20 | 0x22 | 0x24 | 0x26 => "bti",
                        _ => "hint",
                    };
                    set(Nop, name);
                } else if w >> 12 == 0xD5033 {
                    set(System, match (w >> 5) & 7 {
                        2 => "clrex",
                        4 => "dsb",
                        5 => "dmb",
                        6 => "isb",
                        _ => "barrier",
                    });
                } else if (w >> 19) & 3 >= 2 {
                    set(System, if (w >> 21) & 1 == 1 { "mrs" } else { "msr" });
                } else if (w >> 19) & 3 == 1 {
                    set(System, "sys");
                } else {
                    set(System, "msr");
                }
            } else if w >> 25 == 0b1101011 {
                i.size = 64;
                match (w >> 21) & 0xF {
                    0 => set(Jump, "br"),
                    1 => set(Call, "blr"),
                    2 => set(Ret, "ret"),
                    4 => set(System, "eret"),
                    5 => set(System, "drps"),
                    8 => set(Jump, "braa"),
                    9 => set(Call, "blraa"),
                    _ => i.class = Invalid,
                }
            } else {
                i.class = Invalid;
            }
        }
        0b0100 | 0b0110 | 0b1100 | 0b1110 => {
            let vector = (w >> 26) & 1 == 1;
            match (w >> 28) & 3 {
                0 => {
                    if vector {
                        set(Vector, if (w >> 22) & 1 == 1 { "ld1" } else { "st1" });
                    } else {
                        set(Mov, if (w >> 22) & 1 == 1 { "ldxr" } else { "stxr" });
                        i.size = 8 << (w >> 30);
                    }
                }
                1 => {
                    let imm = signed((w >> 5) & 0x7FFFF, 19) << 2;
                    mask = 0x7FFFF << 5;
                    set(if vector { Vector } else { Mov }, "ldr");
                    i.imm = Some(imm);
                    i.target = Some(pc + imm);
                    i.size = if (w >> 30) & 1 == 1 { 64 } else { 32 };
                }
                2 => {
                    let load = (w >> 22) & 1 == 1;
                    let opc = w >> 30;
                    let scale = if vector { 2 + opc } else { 2 + (opc >> 1) };
                    let imm = signed((w >> 15) & 0x7F, 7) << scale;
                    i.disp = Some(imm);
                    mask = 0x7F << 15;
                    let pre = (w >> 23) & 3 == 3;
                    set(if vector { Vector } else { Mov }, if load { "ldp" } else { "stp" });
                    i.size = if vector { 32 << opc } else if opc == 2 { 64 } else { 32 };
                    if !load && pre && rn == 31 && imm < 0 {
                        i.frame = u32::try_from(-imm).unwrap_or(u32::MAX);
                        if !vector && rd == 29 && (w >> 10) & 31 == 30 {
                            i.mark = Mark::PushFrame;
                        }
                    }
                }
                _ => {
                    let size = w >> 30;
                    let opc = (w >> 22) & 3;
                    let (name, class, bits) = load_store(size, opc, vector);
                    set(class, name);
                    i.size = bits;
                    if (w >> 24) & 1 == 1 {
                        i.disp = Some(i64::from((w >> 10) & 0xFFF) << size);
                        mask = 0xFFF << 10;
                    } else {
                        let imm9 = signed((w >> 12) & 0x1FF, 9);
                        match (w >> 10) & 3 {
                            0 => {
                                set(class, match name {
                                    "ldr" => "ldur",
                                    "str" => "stur",
                                    other => other,
                                });
                                i.disp = Some(imm9);
                                mask = 0x1FF << 12;
                            }
                            1 => {
                                i.disp = Some(imm9);
                                mask = 0x1FF << 12;
                            }
                            2 => {
                                if (w >> 21) & 1 == 0 {
                                    i.disp = Some(imm9);
                                    mask = 0x1FF << 12;
                                }
                            }
                            _ => {
                                i.disp = Some(imm9);
                                mask = 0x1FF << 12;
                                if opc & 1 == 0 && rn == 31 && imm9 < 0 {
                                    i.frame = u32::try_from(-imm9).unwrap_or(u32::MAX);
                                }
                            }
                        }
                    }
                }
            }
        }
        0b0101 | 0b1101 => {
            if (w >> 28) & 1 == 0 {
                let imm6 = (w >> 10) & 0x3F;
                if (w >> 24) & 1 == 0 {
                    let n = (w >> 21) & 1;
                    i.imm = Some(i64::from(imm6));
                    mask = 0x3F << 10;
                    match ((w >> 29) & 3, n) {
                        (0, 0) => set(Logic, "and"),
                        (0, _) => set(Logic, "bic"),
                        (1, 0) if rn == 31 && imm6 == 0 => set(Mov, "mov"),
                        (1, 0) => set(Logic, "orr"),
                        (1, _) => set(Logic, if rn == 31 { "mvn" } else { "orn" }),
                        (2, 0) => set(Logic, "eor"),
                        (2, _) => set(Logic, "eon"),
                        (3, 0) if rd == 31 => set(Compare, "tst"),
                        (3, 0) => set(Logic, "ands"),
                        _ => set(Logic, "bics"),
                    }
                } else {
                    let sub = (w >> 30) & 1 == 1;
                    let flags = (w >> 29) & 1 == 1;
                    if (w >> 21) & 1 == 0 {
                        i.imm = Some(i64::from(imm6));
                        mask = 0x3F << 10;
                    } else {
                        i.imm = Some(i64::from((w >> 10) & 7));
                        mask = 7 << 10;
                    }
                    if flags && rd == 31 {
                        set(Compare, if sub { "cmp" } else { "cmn" });
                    } else if sub && !flags && rn == 31 {
                        set(Arith, "neg");
                    } else {
                        set(Arith, match (sub, flags) {
                            (false, false) => "add",
                            (false, true) => "adds",
                            (true, false) => "sub",
                            (true, true) => "subs",
                        });
                    }
                }
            } else if (w >> 24) & 1 == 0 {
                match (w >> 21) & 7 {
                    0 => set(Arith, match ((w >> 30) & 1, (w >> 29) & 1) {
                        (0, 0) => "adc",
                        (0, _) => "adcs",
                        (_, 0) => "sbc",
                        _ => "sbcs",
                    }),
                    1 => set(Logic, "setf"),
                    2 => set(Compare, if (w >> 30) & 1 == 1 { "ccmp" } else { "ccmn" }),
                    4 => set(Mov, match ((w >> 30) & 1, (w >> 10) & 3) {
                        (0, 0) => "csel",
                        (0, _) => "csinc",
                        (_, 0) => "csinv",
                        _ => "csneg",
                    }),
                    6 if (w >> 30) & 1 == 1 => set(Logic, match (w >> 10) & 0x3F {
                        0 => "rbit",
                        1 => "rev16",
                        2 => "rev32",
                        3 => "rev",
                        4 => "clz",
                        _ => "cls",
                    }),
                    6 => match (w >> 10) & 0x3F {
                        2 => set(Arith, "udiv"),
                        3 => set(Arith, "sdiv"),
                        8 => set(Logic, "lsl"),
                        9 => set(Logic, "lsr"),
                        10 => set(Logic, "asr"),
                        11 => set(Logic, "ror"),
                        16..=23 => set(Arith, "crc32"),
                        _ => i.class = Invalid,
                    },
                    _ => i.class = Invalid,
                }
            } else {
                let ra = (w >> 10) & 31;
                match ((w >> 21) & 7, (w >> 15) & 1) {
                    (0, 0) => set(Arith, if ra == 31 { "mul" } else { "madd" }),
                    (0, _) => set(Arith, if ra == 31 { "mneg" } else { "msub" }),
                    (1, 0) => set(Arith, "smaddl"),
                    (1, _) => set(Arith, "smsubl"),
                    (2, 0) => set(Arith, "smulh"),
                    (5, 0) => set(Arith, "umaddl"),
                    (5, _) => set(Arith, "umsubl"),
                    (6, 0) => set(Arith, "umulh"),
                    _ => i.class = Invalid,
                }
            }
        }
        _ => {
            set(Vector, if (w >> 28) & 1 == 1 { "fp" } else { "simd" });
            i.size = if (w >> 30) & 1 == 1 { 128 } else { 64 };
        }
    }
    if i.class == Invalid {
        i.mnemonic = None;
    }
    i.shape = shape_of(&(w & !mask).to_le_bytes(), &[]);
    i
}

/// The instruction opening `b` at offset `at` of its section: the word's
/// classification, or, for fewer than four bytes, one invalid instruction of
/// what is left.
#[must_use]
pub fn decode(b: &[u8], at: usize) -> Instr {
    match b.first_chunk::<4>() {
        Some(word) => classify(u32::from_le_bytes(*word), at),
        None => Instr { len: b.len().clamp(1, 3) as u8, class: Class::Invalid, mnemonic: Some("db"), ..Instr::default() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(word: u32) -> Instr {
        decode(&word.to_le_bytes(), 0x1000)
    }

    fn lcm(i: Instr) -> (u8, Class, &'static str) {
        (i.len, i.class, i.mnemonic.unwrap_or(""))
    }

    #[test]
    fn the_encoding_groups_read() {
        use Class::*;
        let cases: &[(u32, (u8, Class, &str))] = &[
            (0xD503_201F, (4, Nop, "nop")),
            (0xD503_203F, (4, Nop, "yield")),
            (0xD503_245F, (4, Nop, "bti")),
            (0xD65F_03C0, (4, Ret, "ret")),
            (0x9400_0010, (4, Call, "bl")),
            (0x1400_0002, (4, Jump, "b")),
            (0x5400_0041, (4, Branch, "b.ne")),
            (0x5400_0040, (4, Branch, "b.eq")),
            (0xB400_0040, (4, Branch, "cbz")),
            (0x3500_0040, (4, Branch, "cbnz")),
            (0x3600_0040, (4, Branch, "tbz")),
            (0xB700_0040, (4, Branch, "tbnz")),
            (0xD400_0001, (4, Syscall, "svc")),
            (0xD400_0002, (4, Syscall, "hvc")),
            (0xD420_0000, (4, System, "brk")),
            (0xD440_0000, (4, System, "hlt")),
            (0xD61F_0000, (4, Jump, "br")),
            (0xD63F_0000, (4, Call, "blr")),
            (0xD69F_03E0, (4, System, "eret")),
            (0xD503_3FDF, (4, System, "isb")),
            (0xD503_3BBF, (4, System, "dmb")),
            (0xD51B_4200, (4, System, "msr")),
            (0xD53B_4200, (4, System, "mrs")),
            (0xA9BF_7BFD, (4, Mov, "stp")),
            (0xA8C1_7BFD, (4, Mov, "ldp")),
            (0xA900_0000, (4, Mov, "stp")),
            (0x9100_03FD, (4, Mov, "mov")),
            (0x9100_03E0, (4, Mov, "mov")),
            (0x9100_0400, (4, Arith, "add")),
            (0xD100_43FF, (4, Arith, "sub")),
            (0xF100_001F, (4, Compare, "cmp")),
            (0x7100_001F, (4, Compare, "cmp")),
            (0xB100_001F, (4, Compare, "cmn")),
            (0xF940_0000, (4, Mov, "ldr")),
            (0xF900_0000, (4, Mov, "str")),
            (0xB940_0000, (4, Mov, "ldr")),
            (0x3940_0000, (4, Mov, "ldrb")),
            (0x3900_0000, (4, Mov, "strb")),
            (0x7940_0000, (4, Mov, "ldrh")),
            (0xB980_0000, (4, Mov, "ldrsw")),
            (0xF81F_0FE0, (4, Mov, "str")),
            (0xF85F_83E0, (4, Mov, "ldur")),
            (0xF840_0400, (4, Mov, "ldr")),
            (0xF862_6800, (4, Mov, "ldr")),
            (0xF980_0000, (4, Nop, "prfm")),
            (0x5800_0000, (4, Mov, "ldr")),
            (0xC85F_7C00, (4, Mov, "ldxr")),
            (0x3D40_0000, (4, Vector, "ldr")),
            (0x4C40_7000, (4, Vector, "ld1")),
            (0xD280_0020, (4, Mov, "movz")),
            (0xF2A0_0020, (4, Mov, "movk")),
            (0x9280_0000, (4, Mov, "movn")),
            (0x9000_0000, (4, Mov, "adrp")),
            (0x1000_0000, (4, Mov, "adr")),
            (0xAA00_03E0, (4, Mov, "mov")),
            (0xAA01_0000, (4, Logic, "orr")),
            (0x8A01_0000, (4, Logic, "and")),
            (0xCA01_0000, (4, Logic, "eor")),
            (0xAA21_03E0, (4, Logic, "mvn")),
            (0xEB01_001F, (4, Compare, "cmp")),
            (0xEB01_0000, (4, Arith, "subs")),
            (0xCB01_0000, (4, Arith, "sub")),
            (0x8B01_0000, (4, Arith, "add")),
            (0xCB01_03E0, (4, Arith, "neg")),
            (0x8B21_4000, (4, Arith, "add")),
            (0x6A00_001F, (4, Compare, "tst")),
            (0x1200_0000, (4, Logic, "and")),
            (0xB200_0000, (4, Logic, "orr")),
            (0xF240_001F, (4, Compare, "tst")),
            (0x9B01_7C00, (4, Arith, "mul")),
            (0x9B01_0800, (4, Arith, "madd")),
            (0x9AC1_0800, (4, Arith, "udiv")),
            (0x9AC1_2000, (4, Logic, "lsl")),
            (0x9A81_0000, (4, Mov, "csel")),
            (0x9A81_0400, (4, Mov, "csinc")),
            (0xFA41_0800, (4, Compare, "ccmp")),
            (0x9A01_0000, (4, Arith, "adc")),
            (0xDAC0_1000, (4, Logic, "clz")),
            (0xD37F_F800, (4, Logic, "ubfm")),
            (0x9340_FC00, (4, Logic, "sbfm")),
            (0x93C0_0000, (4, Logic, "extr")),
            (0x4EA0_1C00, (4, Vector, "simd")),
            (0x1E60_4000, (4, Vector, "fp")),
            (0x0400_0000, (4, Vector, "sve")),
            (0x0000_0000, (4, System, "udf")),
            (0x0000_0001, (4, System, "udf")),
            (0x0200_0000, (4, Invalid, "")),
            (0x0600_0000, (4, Invalid, "")),
        ];
        for (word, want) in cases {
            assert_eq!(lcm(d(*word)), *want, "{word:08x}");
        }
    }

    #[test]
    fn numbers_targets_frames_and_marks_are_read() {
        let bl = d(0x9400_0010);
        assert_eq!((bl.imm, bl.target), (Some(0x40), Some(0x1040)));
        assert_eq!(d(0x97FF_FFFF).target, Some(0x0FFC), "a negative displacement");
        assert_eq!(d(0x1400_0002).target, Some(0x1008));
        assert_eq!(d(0x5400_0041).target, Some(0x1008));
        assert_eq!(d(0xB400_0040).target, Some(0x1008));
        assert_eq!(d(0x3600_0040).target, Some(0x1008));
        assert_eq!(d(0x5800_0000 | (4 << 5)).target, Some(0x1010), "a literal load");
        assert_eq!(d(0x9000_0000).target, Some(0x1000), "adrp is page-relative");
        assert_eq!(d(0x9000_0000 | (1 << 29)).target, Some(0x2000));
        assert_eq!(d(0x1000_0020).target, Some(0x1004), "immhi of one is four bytes");
        assert_eq!(d(0x3000_0000).target, Some(0x1001), "immlo of one is one byte");
        let stp = d(0xA9BF_7BFD);
        assert_eq!((stp.disp, stp.frame, stp.mark, stp.size), (Some(-16), 16, Mark::PushFrame, 64));
        assert_eq!(d(0xA9BE_7BFD).frame, 32);
        assert_eq!(d(0xA900_7BFD).frame, 0, "a signed-offset stp reserves nothing");
        assert_eq!(d(0xA8C1_7BFD).disp, Some(16));
        assert_eq!(d(0xA9BF_53F3).mark, Mark::None, "stp x19, x20 is no frame push");
        assert_eq!(d(0x9100_03FD).mark, Mark::SetFrame);
        assert_eq!(d(0x9100_03E0).mark, Mark::None);
        let sub = d(0xD100_43FF);
        assert_eq!((sub.imm, sub.frame), (Some(0x10), 0x10));
        assert_eq!(d(0xD140_43FF).imm, Some(0x10 << 12), "a shifted immediate");
        assert_eq!(d(0xD100_4000).frame, 0, "sub x0 reserves nothing");
        assert_eq!(d(0xF81F_0FE0).frame, 16, "a pre-indexed store below sp");
        assert_eq!(d(0xF81F_0FE0).disp, Some(-16));
        assert_eq!(d(0x9100_0400).imm, Some(1));
        assert_eq!(d(0xF940_0400).disp, Some(8), "the unsigned offset is scaled");
        assert_eq!(d(0xB940_0400).disp, Some(4));
        assert_eq!(d(0x3940_0400).disp, Some(1));
        assert_eq!(d(0xF85F_83E0).disp, Some(-8));
        assert_eq!(d(0xD280_0020).imm, Some(1));
        assert_eq!(d(0xF2A0_0020).imm, Some(0x10000));
        assert_eq!(d(0xD400_0001).imm, Some(0));
        assert_eq!(d(0xD400_0441).imm, Some(0x22));
        assert_eq!(d(0xD420_0000).imm, Some(0));
        assert_eq!(d(0x0000_0007).imm, Some(7));
        assert_eq!(d(0x7100_001F).size, 32);
        assert_eq!(d(0xF100_001F).size, 64);
        assert_eq!(d(0x3940_0000).size, 8);
        assert_eq!(d(0x7940_0000).size, 16);
        assert_eq!(d(0x3D40_0000).size, 8);
        assert_eq!(d(0x3DC0_0000).size, 128);
        assert_eq!(d(0x4EA0_1C00).size, 128);
        assert_eq!(d(0x0EA0_1C00).size, 64);
        assert_eq!(d(0x9400_0010).opcode, 0x94);
        assert_eq!(d(0x9400_0010).shape, d(0x9400_0020).shape, "two bl share a shape");
        assert_ne!(d(0x9400_0010).shape, d(0x1400_0010).shape);
        assert_eq!(d(0xF940_0400).shape, d(0xF940_0800).shape);
        assert_ne!(d(0xF940_0400).shape, d(0xF940_0401).shape, "another register is another shape");
        assert!(d(0xD503_201F).is_fill() && d(0xD420_0000).is_fill() && d(0).is_fill() && !d(0xD65F_03C0).is_fill());
        assert_eq!(d(0x9400_0010).magnitude(), 7);
        assert_eq!(d(0xD65F_03C0).magnitude(), 0);
        let short = decode(&[0x1F, 0x20, 0xD5], 0);
        assert_eq!((short.len, short.class, short.mnemonic), (3, Class::Invalid, Some("db")));
        assert_eq!(decode(&[0x1F], 0).len, 1);
    }
}

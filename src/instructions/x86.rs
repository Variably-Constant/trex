//! A length decoder for x86 machine code in its 16, 32 and 64-bit modes: the
//! legacy, REX, VEX and EVEX prefixes, the one-, two- and three-byte opcode
//! maps, ModRM, SIB, the displacement and the immediate, so that one
//! instruction's bytes are told from the next's and its class, mnemonic and
//! numeric operands are read. The one- and two-byte maps and the ModRM
//! groups name their mnemonic; a VEX, EVEX, 0F38 or 0F3A encoded
//! instruction is `vector` with its opcode kept as a number, except the BMI
//! instructions, which are named.

use super::{shape_of, Class, Flags, Instr, Mark};

/// The mode the code runs in, which sets how wide an operand and an address
/// are unless a prefix says otherwise, and which opcodes read at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Bits16,
    Bits32,
    Bits64,
}

impl Mode {
    /// The mode of `bits`: 16, 32, or 64 for anything else.
    #[must_use]
    pub fn of_bits(bits: u8) -> Mode {
        match bits {
            16 => Mode::Bits16,
            32 => Mode::Bits32,
            _ => Mode::Bits64,
        }
    }
}

/// What follows the opcode and its ModRM: nothing, an immediate of a fixed
/// or an operand-sized width, a far pointer, a memory offset of the address
/// size, a branch displacement, or enter's two immediates.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tail {
    None,
    Ib,
    Iw,
    Iz,
    Iv,
    Ap,
    Ob,
    Jb,
    Jz,
    IwIb,
}

/// One opcode's row: its mnemonic (empty for a group the ModRM byte names),
/// its class, whether a ModRM byte follows, what follows that, whether its
/// operand is a byte, and whether 64-bit mode dropped it.
#[derive(Clone, Copy)]
struct Op {
    name: &'static str,
    class: Class,
    modrm: bool,
    tail: Tail,
    byte: bool,
    not64: bool,
}

const fn row(name: &'static str, class: Class, modrm: bool, tail: Tail) -> Op {
    Op { name, class, modrm, tail, byte: false, not64: false }
}

const fn as_byte(op: Op) -> Op {
    Op { byte: true, ..op }
}

const fn not64(op: Op) -> Op {
    Op { not64: true, ..op }
}

/// No instruction.
const NONE: Op = row("", Class::Invalid, false, Tail::None);

const ALU: [(&str, Class); 8] = [
    ("add", Class::Arith),
    ("or", Class::Logic),
    ("adc", Class::Arith),
    ("sbb", Class::Arith),
    ("and", Class::Logic),
    ("sub", Class::Arith),
    ("xor", Class::Logic),
    ("cmp", Class::Compare),
];
const JCC: [&str; 16] = ["jo", "jno", "jb", "jae", "je", "jne", "jbe", "ja", "js", "jns", "jp", "jnp", "jl", "jge", "jle", "jg"];
const CMOV: [&str; 16] = [
    "cmovo", "cmovno", "cmovb", "cmovae", "cmove", "cmovne", "cmovbe", "cmova", "cmovs", "cmovns", "cmovp", "cmovnp", "cmovl", "cmovge",
    "cmovle", "cmovg",
];
const SETCC: [&str; 16] =
    ["seto", "setno", "setb", "setae", "sete", "setne", "setbe", "seta", "sets", "setns", "setp", "setnp", "setl", "setge", "setle", "setg"];
const SHIFT: [&str; 8] = ["rol", "ror", "rcl", "rcr", "shl", "shr", "sal", "sar"];
const GRP3: [(&str, Class); 8] = [
    ("test", Class::Compare),
    ("test", Class::Compare),
    ("not", Class::Logic),
    ("neg", Class::Arith),
    ("mul", Class::Arith),
    ("imul", Class::Arith),
    ("div", Class::Arith),
    ("idiv", Class::Arith),
];
const GRP5: [(&str, Class); 8] = [
    ("inc", Class::Arith),
    ("dec", Class::Arith),
    ("call", Class::Call),
    ("call", Class::Call),
    ("jmp", Class::Jump),
    ("jmp", Class::Jump),
    ("push", Class::Stack),
    ("", Class::Invalid),
];

/// The mandatory prefix an SSE instruction is named by: F2 or F3 over 66,
/// as the hardware takes them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pfx {
    None,
    P66,
    F3,
    F2,
}

/// The name of a two-form SSE opcode: `ps` with no prefix, `pd` with 66.
fn sse2(pfx: Pfx, ps: &'static str, pd: &'static str) -> &'static str {
    if pfx == Pfx::P66 { pd } else { ps }
}

/// The name of a four-form SSE opcode by its mandatory prefix.
fn sse4(pfx: Pfx, ps: &'static str, pd: &'static str, ss: &'static str, sd: &'static str) -> &'static str {
    match pfx {
        Pfx::None => ps,
        Pfx::P66 => pd,
        Pfx::F3 => ss,
        Pfx::F2 => sd,
    }
}

/// The one-byte map.
fn one_byte(op: u8, mode: Mode) -> Op {
    use Class::{Arith, Branch, Call, Compare, Jump, Logic, Mov, Nop, Ret, Stack, String, Syscall, System, Vector};
    let long = mode == Mode::Bits64;
    match op {
        0x00..=0x3F if op & 7 < 6 => {
            let (name, class) = ALU[usize::from(op >> 3)];
            match op & 7 {
                0 | 2 => as_byte(row(name, class, true, Tail::None)),
                1 | 3 => row(name, class, true, Tail::None),
                4 => as_byte(row(name, class, false, Tail::Ib)),
                _ => row(name, class, false, Tail::Iz),
            }
        }
        0x06 | 0x0E | 0x16 | 0x1E => not64(row("push", Stack, false, Tail::None)),
        0x07 | 0x17 | 0x1F => not64(row("pop", Stack, false, Tail::None)),
        0x27 => not64(row("daa", Arith, false, Tail::None)),
        0x2F => not64(row("das", Arith, false, Tail::None)),
        0x37 => not64(row("aaa", Arith, false, Tail::None)),
        0x3F => not64(row("aas", Arith, false, Tail::None)),
        0x40..=0x47 => not64(row("inc", Arith, false, Tail::None)),
        0x48..=0x4F => not64(row("dec", Arith, false, Tail::None)),
        0x50..=0x57 => row("push", Stack, false, Tail::None),
        0x58..=0x5F => row("pop", Stack, false, Tail::None),
        0x60 => not64(row("pusha", Stack, false, Tail::None)),
        0x61 => not64(row("popa", Stack, false, Tail::None)),
        0x62 => not64(row("bound", Compare, true, Tail::None)),
        0x63 if long => row("movsxd", Mov, true, Tail::None),
        0x63 => row("arpl", System, true, Tail::None),
        0x68 => row("push", Stack, false, Tail::Iz),
        0x69 => row("imul", Arith, true, Tail::Iz),
        0x6A => row("push", Stack, false, Tail::Ib),
        0x6B => row("imul", Arith, true, Tail::Ib),
        0x6C => as_byte(row("insb", String, false, Tail::None)),
        0x6D => row("ins", String, false, Tail::None),
        0x6E => as_byte(row("outsb", String, false, Tail::None)),
        0x6F => row("outs", String, false, Tail::None),
        0x70..=0x7F => row(JCC[usize::from(op & 15)], Branch, false, Tail::Jb),
        0x80 => as_byte(row("", Arith, true, Tail::Ib)),
        0x81 => row("", Arith, true, Tail::Iz),
        0x82 => not64(as_byte(row("", Arith, true, Tail::Ib))),
        0x83 => row("", Arith, true, Tail::Ib),
        0x84 => as_byte(row("test", Compare, true, Tail::None)),
        0x85 => row("test", Compare, true, Tail::None),
        0x86 => as_byte(row("xchg", Mov, true, Tail::None)),
        0x87 => row("xchg", Mov, true, Tail::None),
        0x88 | 0x8A => as_byte(row("mov", Mov, true, Tail::None)),
        0x89 | 0x8B | 0x8C | 0x8E => row("mov", Mov, true, Tail::None),
        0x8D => row("lea", Mov, true, Tail::None),
        0x8F => row("", Stack, true, Tail::None),
        0x90 => row("nop", Nop, false, Tail::None),
        0x91..=0x97 => row("xchg", Mov, false, Tail::None),
        0x98 => row("cwde", Mov, false, Tail::None),
        0x99 => row("cdq", Mov, false, Tail::None),
        0x9A => not64(row("call", Call, false, Tail::Ap)),
        0x9B => row("fwait", Vector, false, Tail::None),
        0x9C => row("pushf", Stack, false, Tail::None),
        0x9D => row("popf", Stack, false, Tail::None),
        0x9E => row("sahf", Mov, false, Tail::None),
        0x9F => row("lahf", Mov, false, Tail::None),
        0xA0 | 0xA2 => as_byte(row("mov", Mov, false, Tail::Ob)),
        0xA1 | 0xA3 => row("mov", Mov, false, Tail::Ob),
        0xA4 => as_byte(row("movsb", String, false, Tail::None)),
        0xA5 => row("movs", String, false, Tail::None),
        0xA6 => as_byte(row("cmpsb", String, false, Tail::None)),
        0xA7 => row("cmps", String, false, Tail::None),
        0xA8 => as_byte(row("test", Compare, false, Tail::Ib)),
        0xA9 => row("test", Compare, false, Tail::Iz),
        0xAA => as_byte(row("stosb", String, false, Tail::None)),
        0xAB => row("stos", String, false, Tail::None),
        0xAC => as_byte(row("lodsb", String, false, Tail::None)),
        0xAD => row("lods", String, false, Tail::None),
        0xAE => as_byte(row("scasb", String, false, Tail::None)),
        0xAF => row("scas", String, false, Tail::None),
        0xB0..=0xB7 => as_byte(row("mov", Mov, false, Tail::Ib)),
        0xB8..=0xBF => row("mov", Mov, false, Tail::Iv),
        0xC0 => as_byte(row("", Logic, true, Tail::Ib)),
        0xC1 => row("", Logic, true, Tail::Ib),
        0xC2 => row("ret", Ret, false, Tail::Iw),
        0xC3 => row("ret", Ret, false, Tail::None),
        0xC4 => not64(row("les", Mov, true, Tail::None)),
        0xC5 => not64(row("lds", Mov, true, Tail::None)),
        0xC6 => as_byte(row("", Mov, true, Tail::Ib)),
        0xC7 => row("", Mov, true, Tail::Iz),
        0xC8 => row("enter", Stack, false, Tail::IwIb),
        0xC9 => row("leave", Stack, false, Tail::None),
        0xCA => row("retf", Ret, false, Tail::Iw),
        0xCB => row("retf", Ret, false, Tail::None),
        0xCC => row("int3", System, false, Tail::None),
        0xCD => row("int", Syscall, false, Tail::Ib),
        0xCE => not64(row("into", Syscall, false, Tail::None)),
        0xCF => row("iret", Ret, false, Tail::None),
        0xD0 | 0xD2 => as_byte(row("", Logic, true, Tail::None)),
        0xD1 | 0xD3 => row("", Logic, true, Tail::None),
        0xD4 => not64(row("aam", Arith, false, Tail::Ib)),
        0xD5 => not64(row("aad", Arith, false, Tail::Ib)),
        0xD6 => not64(row("salc", Arith, false, Tail::None)),
        0xD7 => row("xlat", Mov, false, Tail::None),
        0xD8..=0xDF => row("", Vector, true, Tail::None),
        0xE0 => row("loopne", Branch, false, Tail::Jb),
        0xE1 => row("loope", Branch, false, Tail::Jb),
        0xE2 => row("loop", Branch, false, Tail::Jb),
        0xE3 => row("jcxz", Branch, false, Tail::Jb),
        0xE4 => as_byte(row("in", System, false, Tail::Ib)),
        0xE5 => row("in", System, false, Tail::Ib),
        0xE6 => as_byte(row("out", System, false, Tail::Ib)),
        0xE7 => row("out", System, false, Tail::Ib),
        0xE8 => row("call", Call, false, Tail::Jz),
        0xE9 => row("jmp", Jump, false, Tail::Jz),
        0xEA => not64(row("jmp", Jump, false, Tail::Ap)),
        0xEB => row("jmp", Jump, false, Tail::Jb),
        0xEC => as_byte(row("in", System, false, Tail::None)),
        0xED => row("in", System, false, Tail::None),
        0xEE => as_byte(row("out", System, false, Tail::None)),
        0xEF => row("out", System, false, Tail::None),
        0xF1 => row("int1", System, false, Tail::None),
        0xF4 => row("hlt", System, false, Tail::None),
        0xF5 => row("cmc", Logic, false, Tail::None),
        0xF6 => as_byte(row("", Arith, true, Tail::None)),
        0xF7 => row("", Arith, true, Tail::None),
        0xF8 => row("clc", Logic, false, Tail::None),
        0xF9 => row("stc", Logic, false, Tail::None),
        0xFA => row("cli", System, false, Tail::None),
        0xFB => row("sti", System, false, Tail::None),
        0xFC => row("cld", Logic, false, Tail::None),
        0xFD => row("std", Logic, false, Tail::None),
        0xFE => as_byte(row("", Arith, true, Tail::None)),
        0xFF => row("", Arith, true, Tail::None),
        _ => NONE,
    }
}

/// The MMX and SSE2 integer opcodes of the two-byte map, named alike with
/// and without the 66 prefix, and the few among them a prefix renames.
fn sse_int(op: u8, pfx: Pfx) -> &'static str {
    match op {
        0x60 => "punpcklbw",
        0x61 => "punpcklwd",
        0x62 => "punpckldq",
        0x63 => "packsswb",
        0x64 => "pcmpgtb",
        0x65 => "pcmpgtw",
        0x66 => "pcmpgtd",
        0x67 => "packuswb",
        0x68 => "punpckhbw",
        0x69 => "punpckhwd",
        0x6A => "punpckhdq",
        0x6B => "packssdw",
        0x6C => "punpcklqdq",
        0x6D => "punpckhqdq",
        0x6E => "movd",
        0x6F | 0x7F => sse4(pfx, "movq", "movdqa", "movdqu", "movq"),
        0x74 => "pcmpeqb",
        0x75 => "pcmpeqw",
        0x76 => "pcmpeqd",
        0x7C => sse2(pfx, "haddps", "haddpd"),
        0x7D => sse2(pfx, "hsubps", "hsubpd"),
        0x7E => sse4(pfx, "movd", "movd", "movq", "movd"),
        0xD0 => sse2(pfx, "addsubps", "addsubpd"),
        0xD1 => "psrlw",
        0xD2 => "psrld",
        0xD3 => "psrlq",
        0xD4 => "paddq",
        0xD5 => "pmullw",
        0xD6 => sse4(pfx, "movq", "movq", "movq2dq", "movdq2q"),
        0xD7 => "pmovmskb",
        0xD8 => "psubusb",
        0xD9 => "psubusw",
        0xDA => "pminub",
        0xDB => "pand",
        0xDC => "paddusb",
        0xDD => "paddusw",
        0xDE => "pmaxub",
        0xDF => "pandn",
        0xE0 => "pavgb",
        0xE1 => "psraw",
        0xE2 => "psrad",
        0xE3 => "pavgw",
        0xE4 => "pmulhuw",
        0xE5 => "pmulhw",
        0xE6 => sse4(pfx, "cvttpd2dq", "cvttpd2dq", "cvtdq2pd", "cvtpd2dq"),
        0xE7 => sse2(pfx, "movntq", "movntdq"),
        0xE8 => "psubsb",
        0xE9 => "psubsw",
        0xEA => "pminsw",
        0xEB => "por",
        0xEC => "paddsb",
        0xED => "paddsw",
        0xEE => "pmaxsw",
        0xEF => "pxor",
        0xF0 => "lddqu",
        0xF1 => "psllw",
        0xF2 => "pslld",
        0xF3 => "psllq",
        0xF4 => "pmuludq",
        0xF5 => "pmaddwd",
        0xF6 => "psadbw",
        0xF7 => sse2(pfx, "maskmovq", "maskmovdqu"),
        0xF8 => "psubb",
        0xF9 => "psubw",
        0xFA => "psubd",
        0xFB => "psubq",
        0xFC => "paddb",
        0xFD => "paddw",
        _ => "paddd",
    }
}

/// The two-byte map, after the 0F escape.
fn two_byte(op: u8, pfx: Pfx) -> Op {
    use Class::{Arith, Branch, Compare, Logic, Mov, Nop, Stack, Syscall, System, Vector};
    let v = |name| row(name, Vector, true, Tail::None);
    match op {
        0x00 | 0x01 => row("", System, true, Tail::None),
        0x02 => row("lar", System, true, Tail::None),
        0x03 => row("lsl", System, true, Tail::None),
        0x05 => row("syscall", Syscall, false, Tail::None),
        0x06 => row("clts", System, false, Tail::None),
        0x07 => row("sysret", Syscall, false, Tail::None),
        0x08 => row("invd", System, false, Tail::None),
        0x09 => row("wbinvd", System, false, Tail::None),
        0x0B => row("ud2", System, false, Tail::None),
        0x0D => row("prefetchw", Nop, true, Tail::None),
        0x0E => row("femms", Vector, false, Tail::None),
        0x10 | 0x11 => v(sse4(pfx, "movups", "movupd", "movss", "movsd")),
        0x12 => v(sse4(pfx, "movlps", "movlpd", "movsldup", "movddup")),
        0x13 => v(sse2(pfx, "movlps", "movlpd")),
        0x14 => v(sse2(pfx, "unpcklps", "unpcklpd")),
        0x15 => v(sse2(pfx, "unpckhps", "unpckhpd")),
        0x16 => v(sse4(pfx, "movhps", "movhpd", "movshdup", "movhps")),
        0x17 => v(sse2(pfx, "movhps", "movhpd")),
        0x18 => row("", Nop, true, Tail::None),
        0x19..=0x1F => row("nop", Nop, true, Tail::None),
        0x20..=0x23 => row("mov", System, true, Tail::None),
        0x28 | 0x29 => v(sse2(pfx, "movaps", "movapd")),
        0x2A => v(sse4(pfx, "cvtpi2ps", "cvtpi2pd", "cvtsi2ss", "cvtsi2sd")),
        0x2B => v(sse2(pfx, "movntps", "movntpd")),
        0x2C => v(sse4(pfx, "cvttps2pi", "cvttpd2pi", "cvttss2si", "cvttsd2si")),
        0x2D => v(sse4(pfx, "cvtps2pi", "cvtpd2pi", "cvtss2si", "cvtsd2si")),
        0x2E => v(sse2(pfx, "ucomiss", "ucomisd")),
        0x2F => v(sse2(pfx, "comiss", "comisd")),
        0x30 => row("wrmsr", System, false, Tail::None),
        0x31 => row("rdtsc", System, false, Tail::None),
        0x32 => row("rdmsr", System, false, Tail::None),
        0x33 => row("rdpmc", System, false, Tail::None),
        0x34 => row("sysenter", Syscall, false, Tail::None),
        0x35 => row("sysexit", Syscall, false, Tail::None),
        0x37 => row("getsec", System, false, Tail::None),
        0x40..=0x4F => row(CMOV[usize::from(op & 15)], Mov, true, Tail::None),
        0x50 => v(sse2(pfx, "movmskps", "movmskpd")),
        0x51 => v(sse4(pfx, "sqrtps", "sqrtpd", "sqrtss", "sqrtsd")),
        0x52 => v(sse4(pfx, "rsqrtps", "rsqrtps", "rsqrtss", "rsqrtss")),
        0x53 => v(sse4(pfx, "rcpps", "rcpps", "rcpss", "rcpss")),
        0x54 => v(sse2(pfx, "andps", "andpd")),
        0x55 => v(sse2(pfx, "andnps", "andnpd")),
        0x56 => v(sse2(pfx, "orps", "orpd")),
        0x57 => v(sse2(pfx, "xorps", "xorpd")),
        0x58 => v(sse4(pfx, "addps", "addpd", "addss", "addsd")),
        0x59 => v(sse4(pfx, "mulps", "mulpd", "mulss", "mulsd")),
        0x5A => v(sse4(pfx, "cvtps2pd", "cvtpd2ps", "cvtss2sd", "cvtsd2ss")),
        0x5B => v(sse4(pfx, "cvtdq2ps", "cvtps2dq", "cvttps2dq", "cvtdq2ps")),
        0x5C => v(sse4(pfx, "subps", "subpd", "subss", "subsd")),
        0x5D => v(sse4(pfx, "minps", "minpd", "minss", "minsd")),
        0x5E => v(sse4(pfx, "divps", "divpd", "divss", "divsd")),
        0x5F => v(sse4(pfx, "maxps", "maxpd", "maxss", "maxsd")),
        0x60..=0x6F | 0x74..=0x76 | 0x7C..=0x7F | 0xD0..=0xFE => v(sse_int(op, pfx)),
        0x70 => row(sse4(pfx, "pshufw", "pshufd", "pshufhw", "pshuflw"), Vector, true, Tail::Ib),
        0x71..=0x73 => row("", Vector, true, Tail::Ib),
        0x77 => row("emms", Vector, false, Tail::None),
        0x78 => row("vmread", System, true, Tail::None),
        0x79 => row("vmwrite", System, true, Tail::None),
        0x80..=0x8F => row(JCC[usize::from(op & 15)], Branch, false, Tail::Jz),
        0x90..=0x9F => as_byte(row(SETCC[usize::from(op & 15)], Mov, true, Tail::None)),
        0xA0 | 0xA8 => row("push", Stack, false, Tail::None),
        0xA1 | 0xA9 => row("pop", Stack, false, Tail::None),
        0xA2 => row("cpuid", System, false, Tail::None),
        0xA3 => row("bt", Compare, true, Tail::None),
        0xA4 => row("shld", Logic, true, Tail::Ib),
        0xA5 => row("shld", Logic, true, Tail::None),
        0xAA => row("rsm", System, false, Tail::None),
        0xAB => row("bts", Logic, true, Tail::None),
        0xAC => row("shrd", Logic, true, Tail::Ib),
        0xAD => row("shrd", Logic, true, Tail::None),
        0xAE => row("", System, true, Tail::None),
        0xAF => row("imul", Arith, true, Tail::None),
        0xB0 => as_byte(row("cmpxchg", Arith, true, Tail::None)),
        0xB1 => row("cmpxchg", Arith, true, Tail::None),
        0xB2 => row("lss", Mov, true, Tail::None),
        0xB3 => row("btr", Logic, true, Tail::None),
        0xB4 => row("lfs", Mov, true, Tail::None),
        0xB5 => row("lgs", Mov, true, Tail::None),
        0xB6 | 0xB7 => row("movzx", Mov, true, Tail::None),
        0xB8 => row(if pfx == Pfx::F3 { "popcnt" } else { "jmpe" }, Arith, true, Tail::None),
        0xB9 => row("ud1", System, true, Tail::None),
        0xBA => row("", Logic, true, Tail::Ib),
        0xBB => row("btc", Logic, true, Tail::None),
        0xBC => row(if pfx == Pfx::F3 { "tzcnt" } else { "bsf" }, Arith, true, Tail::None),
        0xBD => row(if pfx == Pfx::F3 { "lzcnt" } else { "bsr" }, Arith, true, Tail::None),
        0xBE | 0xBF => row("movsx", Mov, true, Tail::None),
        0xC0 => as_byte(row("xadd", Arith, true, Tail::None)),
        0xC1 => row("xadd", Arith, true, Tail::None),
        0xC2 => row(sse4(pfx, "cmpps", "cmppd", "cmpss", "cmpsd"), Vector, true, Tail::Ib),
        0xC3 => row("movnti", Mov, true, Tail::None),
        0xC4 => row("pinsrw", Vector, true, Tail::Ib),
        0xC5 => row("pextrw", Vector, true, Tail::Ib),
        0xC6 => row(sse2(pfx, "shufps", "shufpd"), Vector, true, Tail::Ib),
        0xC7 => row("", Arith, true, Tail::None),
        0xC8..=0xCF => row("bswap", Mov, false, Tail::None),
        0xFF => row("ud0", System, true, Tail::None),
        _ => NONE,
    }
}

/// The x87 opcodes, D8 to DF, named by their ModRM byte.
fn x87(op: u8, m: u8) -> &'static str {
    let reg = usize::from((m >> 3) & 7);
    if m >> 6 != 3 {
        return match op {
            0xD8 | 0xDC => ["fadd", "fmul", "fcom", "fcomp", "fsub", "fsubr", "fdiv", "fdivr"][reg],
            0xD9 => ["fld", "fpu", "fst", "fstp", "fldenv", "fldcw", "fnstenv", "fnstcw"][reg],
            0xDA | 0xDE => ["fiadd", "fimul", "ficom", "ficomp", "fisub", "fisubr", "fidiv", "fidivr"][reg],
            0xDB => ["fild", "fisttp", "fist", "fistp", "fpu", "fld", "fpu", "fstp"][reg],
            0xDD => ["fld", "fisttp", "fst", "fstp", "frstor", "fpu", "fnsave", "fnstsw"][reg],
            _ => ["fild", "fisttp", "fist", "fistp", "fbld", "fild", "fbstp", "fistp"][reg],
        };
    }
    match (op, m) {
        (0xD8, _) => ["fadd", "fmul", "fcom", "fcomp", "fsub", "fsubr", "fdiv", "fdivr"][reg],
        (0xD9, 0xC0..=0xC7) => "fld",
        (0xD9, 0xC8..=0xCF) => "fxch",
        (0xD9, 0xD0) => "fnop",
        (0xD9, 0xE0) => "fchs",
        (0xD9, 0xE1) => "fabs",
        (0xD9, 0xE4) => "ftst",
        (0xD9, 0xE5) => "fxam",
        (0xD9, 0xE8) => "fld1",
        (0xD9, 0xE9) => "fldl2t",
        (0xD9, 0xEA) => "fldl2e",
        (0xD9, 0xEB) => "fldpi",
        (0xD9, 0xEC) => "fldlg2",
        (0xD9, 0xED) => "fldln2",
        (0xD9, 0xEE) => "fldz",
        (0xD9, 0xF0) => "f2xm1",
        (0xD9, 0xF1) => "fyl2x",
        (0xD9, 0xF2) => "fptan",
        (0xD9, 0xF3) => "fpatan",
        (0xD9, 0xF4) => "fxtract",
        (0xD9, 0xF5) => "fprem1",
        (0xD9, 0xF6) => "fdecstp",
        (0xD9, 0xF7) => "fincstp",
        (0xD9, 0xF8) => "fprem",
        (0xD9, 0xF9) => "fyl2xp1",
        (0xD9, 0xFA) => "fsqrt",
        (0xD9, 0xFB) => "fsincos",
        (0xD9, 0xFC) => "frndint",
        (0xD9, 0xFD) => "fscale",
        (0xD9, 0xFE) => "fsin",
        (0xD9, 0xFF) => "fcos",
        (0xDA, 0xC0..=0xC7) => "fcmovb",
        (0xDA, 0xC8..=0xCF) => "fcmove",
        (0xDA, 0xD0..=0xD7) => "fcmovbe",
        (0xDA, 0xD8..=0xDF) => "fcmovu",
        (0xDA, 0xE9) => "fucompp",
        (0xDB, 0xC0..=0xC7) => "fcmovnb",
        (0xDB, 0xC8..=0xCF) => "fcmovne",
        (0xDB, 0xD0..=0xD7) => "fcmovnbe",
        (0xDB, 0xD8..=0xDF) => "fcmovnu",
        (0xDB, 0xE2) => "fnclex",
        (0xDB, 0xE3) => "fninit",
        (0xDB, 0xE8..=0xEF) => "fucomi",
        (0xDB, 0xF0..=0xF7) => "fcomi",
        (0xDC, _) => ["fadd", "fmul", "fcom", "fcomp", "fsubr", "fsub", "fdivr", "fdiv"][reg],
        (0xDD, 0xC0..=0xC7) => "ffree",
        (0xDD, 0xD0..=0xD7) => "fst",
        (0xDD, 0xD8..=0xDF) => "fstp",
        (0xDD, 0xE0..=0xE7) => "fucom",
        (0xDD, 0xE8..=0xEF) => "fucomp",
        (0xDE, 0xD9) => "fcompp",
        (0xDE, _) => ["faddp", "fmulp", "fcomp", "fcompp", "fsubrp", "fsubp", "fdivrp", "fdivp"][reg],
        (0xDF, 0xE0) => "fnstsw",
        (0xDF, 0xE8..=0xEF) => "fucomip",
        (0xDF, 0xF0..=0xF7) => "fcomip",
        _ => "fpu",
    }
}

/// The name, class and tail of a group opcode of the one-byte map, chosen by
/// its ModRM byte; `None` for an opcode that is no group.
fn group1(op: u8, m: u8) -> Option<(&'static str, Class, Tail)> {
    let reg = usize::from((m >> 3) & 7);
    let mod3 = m >> 6 == 3;
    Some(match op {
        0x80 | 0x82 | 0x83 => (ALU[reg].0, ALU[reg].1, Tail::Ib),
        0x81 => (ALU[reg].0, ALU[reg].1, Tail::Iz),
        0xC0 | 0xC1 => (SHIFT[reg], Class::Logic, Tail::Ib),
        0xD0..=0xD3 => (SHIFT[reg], Class::Logic, Tail::None),
        0xF6 => (GRP3[reg].0, GRP3[reg].1, if reg < 2 { Tail::Ib } else { Tail::None }),
        0xF7 => (GRP3[reg].0, GRP3[reg].1, if reg < 2 { Tail::Iz } else { Tail::None }),
        0xFE => match reg {
            0 => ("inc", Class::Arith, Tail::None),
            1 => ("dec", Class::Arith, Tail::None),
            _ => ("", Class::Invalid, Tail::None),
        },
        0xFF => (GRP5[reg].0, GRP5[reg].1, Tail::None),
        0x8F => match reg {
            0 => ("pop", Class::Stack, Tail::None),
            _ => ("", Class::Invalid, Tail::None),
        },
        0xC6 => match (reg, mod3) {
            (0, _) => ("mov", Class::Mov, Tail::Ib),
            (7, true) => ("xabort", Class::System, Tail::Ib),
            _ => ("", Class::Invalid, Tail::None),
        },
        0xC7 => match (reg, mod3) {
            (0, _) => ("mov", Class::Mov, Tail::Iz),
            (7, true) => ("xbegin", Class::Jump, Tail::Jz),
            _ => ("", Class::Invalid, Tail::None),
        },
        0xD8..=0xDF => (x87(op, m), Class::Vector, Tail::None),
        _ => return None,
    })
}

/// The name, class and tail of a group opcode of the two-byte map, chosen by
/// its ModRM byte and the mandatory prefix; `None` for an opcode that is no
/// group.
fn group2(op: u8, m: u8, pfx: Pfx) -> Option<(&'static str, Class, Tail)> {
    use Class::{Arith, Compare, Invalid, Logic, Nop, System, Vector};
    let reg = usize::from((m >> 3) & 7);
    let mod3 = m >> 6 == 3;
    let none = Tail::None;
    Some(match op {
        0x00 => (["sldt", "str", "lldt", "ltr", "verr", "verw", "", ""][reg], if reg < 6 { System } else { Invalid }, none),
        0x01 if mod3 => (
            match m {
                0xC1 => "vmcall",
                0xC2 => "vmlaunch",
                0xC3 => "vmresume",
                0xC4 => "vmxoff",
                0xC8 => "monitor",
                0xC9 => "mwait",
                0xCA => "clac",
                0xCB => "stac",
                0xD0 => "xgetbv",
                0xD1 => "xsetbv",
                0xD5 => "xend",
                0xD6 => "xtest",
                0xF8 => "swapgs",
                0xF9 => "rdtscp",
                _ => "sys",
            },
            System,
            none,
        ),
        0x01 => (["sgdt", "sidt", "lgdt", "lidt", "smsw", "rstorssp", "lmsw", "invlpg"][reg], System, none),
        0x18 => (["prefetchnta", "prefetcht0", "prefetcht1", "prefetcht2", "nop", "nop", "nop", "nop"][reg], Nop, none),
        0x1E if pfx == Pfx::F3 && m == 0xFA => ("endbr64", Nop, none),
        0x1E if pfx == Pfx::F3 && m == 0xFB => ("endbr32", Nop, none),
        0x71 => (["", "", "psrlw", "", "psraw", "", "psllw", ""][reg], if matches!(reg, 2 | 4 | 6) { Vector } else { Invalid }, Tail::Ib),
        0x72 => (["", "", "psrld", "", "psrad", "", "pslld", ""][reg], if matches!(reg, 2 | 4 | 6) { Vector } else { Invalid }, Tail::Ib),
        0x73 => (
            ["", "", "psrlq", "psrldq", "", "", "psllq", "pslldq"][reg],
            if matches!(reg, 2 | 3 | 6 | 7) { Vector } else { Invalid },
            Tail::Ib,
        ),
        0xAE if mod3 => match (reg, pfx) {
            (5, Pfx::None) => ("lfence", System, none),
            (6, Pfx::None) => ("mfence", System, none),
            (7, Pfx::None) => ("sfence", System, none),
            (0, Pfx::F3) => ("rdfsbase", System, none),
            (1, Pfx::F3) => ("rdgsbase", System, none),
            (2, Pfx::F3) => ("wrfsbase", System, none),
            (3, Pfx::F3) => ("wrgsbase", System, none),
            _ => ("", Invalid, none),
        },
        0xAE => (["fxsave", "fxrstor", "ldmxcsr", "stmxcsr", "xsave", "xrstor", "xsaveopt", "clflush"][reg], System, none),
        0xBA => (["", "", "", "", "bt", "bts", "btr", "btc"][reg], if reg == 4 { Compare } else if reg > 4 { Logic } else { Invalid }, Tail::Ib),
        0xC7 => match (reg, mod3) {
            (1, false) => ("cmpxchg8b", Arith, none),
            (3, false) => ("xrstors", System, none),
            (4, false) => ("xsavec", System, none),
            (5, false) => ("xsaves", System, none),
            (6, false) => ("vmptrld", System, none),
            (6, true) => ("rdrand", Arith, none),
            (7, false) => ("vmptrst", System, none),
            (7, true) => (if pfx == Pfx::F3 { "rdpid" } else { "rdseed" }, Arith, none),
            _ => ("", Invalid, none),
        },
        _ => return None,
    })
}

/// A little-endian number of 1, 2, 4 or 8 bytes, sign-extended.
fn signed(bytes: &[u8]) -> i64 {
    match *bytes {
        [a] => i64::from(a as i8),
        [a, b] => i64::from(i16::from_le_bytes([a, b])),
        [a, b, c, d] => i64::from(i32::from_le_bytes([a, b, c, d])),
        [a, b, c, d, e, f, g, h] => i64::from_le_bytes([a, b, c, d, e, f, g, h]),
        _ => 0,
    }
}

/// A little-endian number of up to 8 bytes, zero-extended.
fn unsigned(bytes: &[u8]) -> i64 {
    let mut word = [0u8; 8];
    let n = bytes.len().min(8);
    word[..n].copy_from_slice(&bytes[..n]);
    i64::from_le_bytes(word)
}

/// The stack bytes an immediate reserves: none where it is negative or past
/// what a frame can be.
fn reserved(imm: Option<i64>) -> u32 {
    match imm.map(u32::try_from) {
        Some(Ok(bytes)) => bytes,
        Some(Err(_a_negative_or_oversized_reservation)) => 0,
        None => 0,
    }
}

/// The bytes a ModRM byte at `p` brings after itself (a SIB byte and a
/// displacement), the displacement, and where the displacement's bytes are;
/// `None` where the input ends inside them.
fn modrm_tail(b: &[u8], p: usize, adsize16: bool) -> Option<(usize, Option<i64>, (usize, usize))> {
    let m = *b.get(p)?;
    let (md, rm) = (m >> 6, m & 7);
    if md == 3 {
        return Some((0, None, (0, 0)));
    }
    let (sib, disp_len) = if adsize16 {
        (0, match (md, rm) {
            (0, 6) | (2, _) => 2,
            (1, _) => 1,
            _ => 0,
        })
    } else {
        let sib = rm == 4;
        let base = if sib { b.get(p + 1)? & 7 } else { rm };
        let disp_len = match md {
            0 if (!sib && rm == 5) || (sib && base == 5) => 4,
            0 => 0,
            1 => 1,
            _ => 4,
        };
        (usize::from(sib), disp_len)
    };
    let start = p + 1 + sib;
    let bytes = b.get(start..start + disp_len)?;
    let disp = if disp_len > 0 { Some(signed(bytes)) } else { None };
    Some((sib + disp_len, disp, (start, start + disp_len)))
}

/// The widths a mode and its prefixes settle on.
struct Sizes {
    /// The operand size in bits.
    opsize: u16,
    /// Whether addresses are 16-bit.
    adsize16: bool,
    /// The address size in bits.
    adsize: u16,
}

/// A VEX-encoded instruction, at the C4 or C5 byte `p`.
fn vex(b: &[u8], mut p: usize, first: u8, mode: Mode, mut flags: Flags, sizes: &Sizes) -> Option<Instr> {
    flags.vex = true;
    let (map, l, pp, w) = if first == 0xC5 {
        let b1 = *b.get(p + 1)?;
        p += 2;
        (1u8, (b1 >> 2) & 1, b1 & 3, 0u8)
    } else {
        let b1 = *b.get(p + 1)?;
        let b2 = *b.get(p + 2)?;
        p += 3;
        (b1 & 0x1F, (b2 >> 2) & 1, b2 & 3, b2 >> 7)
    };
    let op = *b.get(p)?;
    p += 1;
    let (name, class, modrm, imm8): (Option<&'static str>, Class, bool, bool) = match map {
        1 => match op {
            0x77 => (Some(if l == 1 { "vzeroall" } else { "vzeroupper" }), Class::Vector, false, false),
            0x70..=0x73 | 0xC2 | 0xC4 | 0xC5 | 0xC6 => (None, Class::Vector, true, true),
            _ => (None, Class::Vector, true, false),
        },
        2 => match op {
            0xF2 => (Some("andn"), Class::Logic, true, false),
            0xF3 => (Some("blsi"), Class::Logic, true, false),
            0xF5 => (
                Some(match pp {
                    0 => "bzhi",
                    2 => "pext",
                    _ => "pdep",
                }),
                Class::Logic,
                true,
                false,
            ),
            0xF6 => (Some("mulx"), Class::Arith, true, false),
            0xF7 => (
                Some(match pp {
                    0 => "bextr",
                    1 => "shlx",
                    2 => "sarx",
                    _ => "shrx",
                }),
                Class::Logic,
                true,
                false,
            ),
            _ => (None, Class::Vector, true, false),
        },
        3 => match op {
            0xF0 => (Some("rorx"), Class::Logic, true, true),
            _ => (None, Class::Vector, true, true),
        },
        _ => return None,
    };
    let (mut disp, mut disp_range) = (None, (0, 0));
    if modrm {
        let (extra, d, range) = modrm_tail(b, p, sizes.adsize16)?;
        disp = d;
        disp_range = range;
        p += 1 + extra;
    }
    let (imm, imm_range) = if imm8 {
        let v = *b.get(p)?;
        p += 1;
        (Some(i64::from(v as i8)), (p - 1, p))
    } else {
        (None, (0, 0))
    };
    if p > 15 {
        return None;
    }
    let size = if class == Class::Vector {
        if l == 1 { 256 } else { 128 }
    } else if w == 1 && mode == Mode::Bits64 {
        64
    } else {
        32
    };
    let escape = match map {
        1 => 0x0F00,
        2 => 0x0F_3800,
        _ => 0x0F_3A00,
    };
    Some(Instr {
        len: p as u8,
        class,
        mnemonic: name,
        opcode: escape | u32::from(op),
        imm,
        disp,
        target: None,
        size,
        flags,
        shape: shape_of(&b[..p], &[disp_range, imm_range]),
        frame: 0,
        mark: Mark::None,
    })
}

/// An EVEX-encoded instruction, at the 62 byte `p`.
fn evex(b: &[u8], mut p: usize, mut flags: Flags, sizes: &Sizes) -> Option<Instr> {
    flags.evex = true;
    let p0 = *b.get(p + 1)?;
    let p2 = *b.get(p + 3)?;
    let op = *b.get(p + 4)?;
    p += 5;
    let map = p0 & 7;
    if !matches!(map, 1..=3 | 5 | 6) {
        return None;
    }
    let imm8 = match map {
        3 => true,
        1 => matches!(op, 0x70..=0x73 | 0xC2 | 0xC4 | 0xC5 | 0xC6),
        _ => false,
    };
    let (extra, disp, disp_range) = modrm_tail(b, p, sizes.adsize16)?;
    p += 1 + extra;
    let (imm, imm_range) = if imm8 {
        let v = *b.get(p)?;
        p += 1;
        (Some(i64::from(v as i8)), (p - 1, p))
    } else {
        (None, (0, 0))
    };
    if p > 15 {
        return None;
    }
    let size = match (p2 >> 5) & 3 {
        0 => 128,
        1 => 256,
        _ => 512,
    };
    let escape = match map {
        1 => 0x0F00,
        2 => 0x0F_3800,
        3 => 0x0F_3A00,
        other => u32::from(other) << 8,
    };
    Some(Instr {
        len: p as u8,
        class: Class::Vector,
        mnemonic: None,
        opcode: escape | u32::from(op),
        imm,
        disp,
        target: None,
        size,
        flags,
        shape: shape_of(&b[..p], &[disp_range, imm_range]),
        frame: 0,
        mark: Mark::None,
    })
}

/// Which map the opcode came from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Map {
    One,
    Two,
    M38,
    M3A,
    Now,
}

/// The instruction opening `b`, in `mode`, at offset `at` of its section;
/// `None` where the bytes are no instruction or end inside one.
fn decode_inner(b: &[u8], mode: Mode, at: usize) -> Option<Instr> {
    let long = mode == Mode::Bits64;
    let mut p = 0usize;
    let mut flags = Flags::default();
    let (mut p66, mut p67, mut rep) = (false, false, None::<u8>);
    loop {
        if p >= 14 {
            return None;
        }
        match *b.get(p)? {
            0xF0 => flags.lock = true,
            byte @ (0xF2 | 0xF3) => rep = Some(byte),
            0x66 => p66 = true,
            0x67 => p67 = true,
            0x26 | 0x2E | 0x36 | 0x3E | 0x64 | 0x65 => {}
            _ => break,
        }
        p += 1;
    }
    let mut rex = 0u8;
    if long && let Some(&r @ 0x40..=0x4F) = b.get(p) {
        rex = r;
        flags.rex = true;
        p += 1;
    }
    let rex_w = rex & 8 != 0;
    let sizes = Sizes {
        opsize: match mode {
            Mode::Bits16 => if p66 { 32 } else { 16 },
            Mode::Bits32 => if p66 { 16 } else { 32 },
            Mode::Bits64 => if rex_w { 64 } else if p66 { 16 } else { 32 },
        },
        adsize16: matches!((mode, p67), (Mode::Bits16, false) | (Mode::Bits32, true)),
        adsize: match mode {
            Mode::Bits16 => if p67 { 32 } else { 16 },
            Mode::Bits32 => if p67 { 16 } else { 32 },
            Mode::Bits64 => if p67 { 32 } else { 64 },
        },
    };
    let pfx = match rep {
        Some(0xF3) => Pfx::F3,
        Some(_) => Pfx::F2,
        None if p66 => Pfx::P66,
        None => Pfx::None,
    };
    let first = *b.get(p)?;
    if (first == 0xC4 || first == 0xC5) && (long || b.get(p + 1)? & 0xC0 == 0xC0) {
        return vex(b, p, first, mode, flags, &sizes);
    }
    if first == 0x62 && (long || b.get(p + 1)? & 0xC0 == 0xC0) {
        return evex(b, p, flags, &sizes);
    }
    let (op, opcode, map, byte) = if first == 0x0F {
        let second = *b.get(p + 1)?;
        match second {
            0x38 => {
                let third = *b.get(p + 2)?;
                p += 3;
                let op = match (third, pfx) {
                    (0xF0 | 0xF1, Pfx::F2) => row("crc32", Class::Arith, true, Tail::None),
                    (0xF0 | 0xF1, Pfx::None) => row("movbe", Class::Mov, true, Tail::None),
                    _ => row("", Class::Vector, true, Tail::None),
                };
                (op, 0x0F_3800 | u32::from(third), Map::M38, third)
            }
            0x3A => {
                let third = *b.get(p + 2)?;
                p += 3;
                (row("", Class::Vector, true, Tail::Ib), 0x0F_3A00 | u32::from(third), Map::M3A, third)
            }
            0x0F => {
                p += 2;
                (row("3dnow", Class::Vector, true, Tail::Ib), 0x0F0F, Map::Now, 0x0F)
            }
            _ => {
                p += 2;
                (two_byte(second, pfx), 0x0F00 | u32::from(second), Map::Two, second)
            }
        }
    } else {
        p += 1;
        (one_byte(first, mode), u32::from(first), Map::One, first)
    };
    if op.class == Class::Invalid || (op.not64 && long) {
        return None;
    }
    let mut name = op.name;
    let mut class = op.class;
    let mut tail = op.tail;
    let mut modrm = None;
    let mut sib = None;
    let (mut disp, mut disp_range) = (None, (0, 0));
    if op.modrm {
        let m = *b.get(p)?;
        modrm = Some(m);
        let resolved = match map {
            Map::One => group1(byte, m),
            Map::Two => group2(byte, m, pfx),
            _ => None,
        };
        if let Some((n, c, t)) = resolved {
            if c == Class::Invalid {
                return None;
            }
            name = n;
            class = c;
            tail = t;
        }
        let (extra, d, range) = modrm_tail(b, p, sizes.adsize16)?;
        if m >> 6 != 3 && m & 7 == 4 && !sizes.adsize16 {
            sib = b.get(p + 1).copied();
        }
        disp = d;
        disp_range = range;
        p += 1 + extra;
    }
    let imm_width = match tail {
        Tail::None => 0,
        Tail::Ib | Tail::Jb => 1,
        Tail::Iw => 2,
        Tail::Iz => if sizes.opsize == 16 { 2 } else { 4 },
        Tail::Iv => usize::from(sizes.opsize / 8),
        Tail::Ap => 2 + if sizes.opsize == 16 { 2 } else { 4 },
        Tail::Ob => usize::from(sizes.adsize / 8),
        Tail::Jz => if long || sizes.opsize != 16 { 4 } else { 2 },
        Tail::IwIb => 3,
    };
    let imm_start = p;
    let imm_bytes = b.get(p..p + imm_width)?;
    p += imm_width;
    if p > 15 {
        return None;
    }
    let mut imm = match tail {
        Tail::None | Tail::Ob => None,
        Tail::Ap => Some(unsigned(&imm_bytes[..imm_width - 2])),
        Tail::IwIb => Some(unsigned(&imm_bytes[..2])),
        _ => Some(signed(imm_bytes)),
    };
    if tail == Tail::Ob {
        disp = Some(unsigned(imm_bytes));
        disp_range = (imm_start, p);
    }
    let mut target = None;
    if matches!(tail, Tail::Jb | Tail::Jz)
        && let Some(rel) = imm
    {
        target = Some(at as i64 + p as i64 + rel);
    }
    // The 3DNow suffix selects the instruction: an opcode byte, not a
    // number.
    let opcode = if map == Map::Now { 0x0F_0F00 | u32::from(imm_bytes.first().copied().unwrap_or(0)) } else { opcode };
    if map == Map::Now {
        imm = None;
    }
    let imm_range = if map == Map::Now || tail == Tail::Ob { (0, 0) } else { (imm_start, p) };
    if map == Map::One && first == 0x90 {
        if rex & 1 != 0 {
            name = "xchg";
            class = Class::Mov;
        } else if pfx == Pfx::F3 {
            name = "pause";
        }
    }
    flags.rep = rep.is_some() && map == Map::One && first != 0x90;
    let word = if long {
        if p66 { 2 } else { 8 }
    } else {
        u32::from(sizes.opsize / 8)
    };
    let mut frame = 0u32;
    let mut mark = Mark::None;
    let reg = modrm.map_or(0, |m| (m >> 3) & 7);
    let mod3 = modrm.is_some_and(|m| m >> 6 == 3);
    if map == Map::One {
        match first {
            0x50..=0x57 => {
                frame = word;
                if first == 0x55 && rex & 1 == 0 {
                    mark = Mark::PushFrame;
                }
            }
            0x06 | 0x0E | 0x16 | 0x1E | 0x9C => frame = word,
            0xFF if reg == 6 => frame = word,
            0x89 if modrm == Some(0xE5) && rex & 5 == 0 => mark = Mark::SetFrame,
            0x8B if modrm == Some(0xEC) && rex & 5 == 0 => mark = Mark::SetFrame,
            0x8D if !mod3 && reg == 5 && modrm.is_some_and(|m| m & 7 == 4) && sib.is_some_and(|s| s & 0x3F == 0x24) && rex & 5 == 0 => {
                mark = Mark::SetFrame;
            }
            0x81 | 0x83 if reg == 5 && modrm == Some(0xEC) && rex & 1 == 0 => frame = reserved(imm),
            0xC8 => frame = reserved(imm),
            _ => {}
        }
    }
    let size: u16 = if op.byte {
        8
    } else if class == Class::Vector {
        match map {
            Map::Two if pfx == Pfx::None && matches!(byte, 0x60..=0x7F | 0xD0..=0xFE) => 64,
            Map::Now => 64,
            Map::One => 0,
            _ => 128,
        }
    } else if long && matches!(class, Class::Stack | Class::Call | Class::Jump | Class::Branch | Class::Ret) && !rex_w {
        if p66 { 16 } else { 64 }
    } else {
        sizes.opsize
    };
    Some(Instr {
        len: p as u8,
        class,
        mnemonic: if name.is_empty() { None } else { Some(name) },
        opcode,
        imm,
        disp,
        target,
        size,
        flags,
        shape: shape_of(&b[..p], &[disp_range, imm_range]),
        frame,
        mark,
    })
}

/// The instruction opening `b`, in `mode`, at offset `at` of its section. A
/// byte that opens no instruction, or opens one the input ends inside, is one
/// invalid instruction of one byte, named `db`.
#[must_use]
pub fn decode(b: &[u8], mode: Mode, at: usize) -> Instr {
    decode_inner(b, mode, at).unwrap_or(Instr {
        len: 1,
        class: Class::Invalid,
        mnemonic: Some("db"),
        opcode: u32::from(b.first().copied().unwrap_or(0)),
        size: 8,
        ..Instr::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d64(bytes: &[u8]) -> Instr {
        decode(bytes, Mode::Bits64, 0x100)
    }

    fn d32(bytes: &[u8]) -> Instr {
        decode(bytes, Mode::Bits32, 0x100)
    }

    fn d16(bytes: &[u8]) -> Instr {
        decode(bytes, Mode::Bits16, 0x100)
    }

    /// Length, class and mnemonic, the three every row of a map is checked
    /// on.
    fn lcm(i: Instr) -> (u8, Class, &'static str) {
        (i.len, i.class, i.mnemonic.unwrap_or(""))
    }

    /// Bytes and what they must decode to: length, class and mnemonic.
    type Case<'a> = (&'a [u8], (u8, Class, &'a str));

    #[test]
    fn the_one_byte_map_reads_in_64_bit_mode() {
        use Class::*;
        let cases: &[Case] = &[
            (&[0x55], (1, Stack, "push")),
            (&[0x41, 0x55], (2, Stack, "push")),
            (&[0x5D], (1, Stack, "pop")),
            (&[0x48, 0x89, 0xE5], (3, Mov, "mov")),
            (&[0x48, 0x8B, 0xEC], (3, Mov, "mov")),
            (&[0x48, 0x83, 0xEC, 0x20], (4, Arith, "sub")),
            (&[0x48, 0x81, 0xEC, 0x00, 0x01, 0x00, 0x00], (7, Arith, "sub")),
            (&[0xE8, 0x10, 0x00, 0x00, 0x00], (5, Call, "call")),
            (&[0xE9, 0xFB, 0xFF, 0xFF, 0xFF], (5, Jump, "jmp")),
            (&[0xEB, 0xFE], (2, Jump, "jmp")),
            (&[0x74, 0x05], (2, Branch, "je")),
            (&[0xE2, 0xFE], (2, Branch, "loop")),
            (&[0xC3], (1, Ret, "ret")),
            (&[0xC2, 0x08, 0x00], (3, Ret, "ret")),
            (&[0xCF], (1, Ret, "iret")),
            (&[0xCD, 0x80], (2, Syscall, "int")),
            (&[0xCC], (1, System, "int3")),
            (&[0xF4], (1, System, "hlt")),
            (&[0x90], (1, Nop, "nop")),
            (&[0x66, 0x90], (2, Nop, "nop")),
            (&[0xF3, 0x90], (2, Nop, "pause")),
            (&[0x41, 0x90], (2, Mov, "xchg")),
            (&[0x48, 0x8B, 0x05, 0x10, 0x00, 0x00, 0x00], (7, Mov, "mov")),
            (&[0x48, 0x8B, 0x45, 0xF8], (4, Mov, "mov")),
            (&[0x48, 0x8B, 0x04, 0x24], (4, Mov, "mov")),
            (&[0x48, 0x8B, 0x44, 0x24, 0x08], (5, Mov, "mov")),
            (&[0x48, 0x8B, 0x84, 0x24, 0x00, 0x01, 0x00, 0x00], (8, Mov, "mov")),
            (&[0x48, 0x8B, 0x04, 0x25, 0x00, 0x00, 0x00, 0x10], (8, Mov, "mov")),
            (&[0x8B, 0x05, 0x00, 0x00, 0x00, 0x00], (6, Mov, "mov")),
            (&[0xFF, 0x15, 0x00, 0x00, 0x00, 0x00], (6, Call, "call")),
            (&[0xFF, 0x25, 0x00, 0x00, 0x00, 0x00], (6, Jump, "jmp")),
            (&[0xFF, 0xD0], (2, Call, "call")),
            (&[0xFF, 0xE0], (2, Jump, "jmp")),
            (&[0xFF, 0x35, 0x00, 0x00, 0x00, 0x00], (6, Stack, "push")),
            (&[0xFF, 0xC0], (2, Arith, "inc")),
            (&[0xFE, 0xC8], (2, Arith, "dec")),
            (&[0xB8, 0x01, 0x00, 0x00, 0x00], (5, Mov, "mov")),
            (&[0x48, 0xB8, 1, 2, 3, 4, 5, 6, 7, 8], (10, Mov, "mov")),
            (&[0x66, 0xB8, 0x34, 0x12], (4, Mov, "mov")),
            (&[0xB0, 0xFF], (2, Mov, "mov")),
            (&[0x48, 0xC7, 0xC0, 0xFF, 0xFF, 0xFF, 0xFF], (7, Mov, "mov")),
            (&[0xC7, 0x44, 0x24, 0x08, 0x01, 0x00, 0x00, 0x00], (8, Mov, "mov")),
            (&[0xC6, 0x45, 0x00, 0x01], (4, Mov, "mov")),
            (&[0x85, 0xC0], (2, Compare, "test")),
            (&[0xF7, 0xC1, 0x01, 0x00, 0x00, 0x00], (6, Compare, "test")),
            (&[0xF6, 0xC1, 0x01], (3, Compare, "test")),
            (&[0xF7, 0xF1], (2, Arith, "div")),
            (&[0xF7, 0xD8], (2, Arith, "neg")),
            (&[0x48, 0xF7, 0xD0], (3, Logic, "not")),
            (&[0x31, 0xC0], (2, Logic, "xor")),
            (&[0x80, 0x7C, 0x24, 0x10, 0x00], (5, Compare, "cmp")),
            (&[0x83, 0xF8, 0x01], (3, Compare, "cmp")),
            (&[0x81, 0xF8, 0x00, 0x01, 0x00, 0x00], (6, Compare, "cmp")),
            (&[0x3C, 0x05], (2, Compare, "cmp")),
            (&[0x3D, 0x00, 0x01, 0x00, 0x00], (5, Compare, "cmp")),
            (&[0x83, 0xC4, 0x20], (3, Arith, "add")),
            (&[0xC1, 0xE0, 0x02], (3, Logic, "shl")),
            (&[0xD1, 0xE0], (2, Logic, "shl")),
            (&[0xD3, 0xE8], (2, Logic, "shr")),
            (&[0x48, 0xC1, 0xF8, 0x3F], (4, Logic, "sar")),
            (&[0x6B, 0xC0, 0x0A], (3, Arith, "imul")),
            (&[0x69, 0xC0, 0xE8, 0x03, 0x00, 0x00], (6, Arith, "imul")),
            (&[0x48, 0x63, 0xC8], (3, Mov, "movsxd")),
            (&[0x48, 0x8D, 0x05, 0x00, 0x00, 0x00, 0x00], (7, Mov, "lea")),
            (&[0x48, 0x8D, 0x6C, 0x24, 0x20], (5, Mov, "lea")),
            (&[0x68, 0x00, 0x10, 0x00, 0x00], (5, Stack, "push")),
            (&[0x6A, 0x01], (2, Stack, "push")),
            (&[0xC8, 0x10, 0x00, 0x00], (4, Stack, "enter")),
            (&[0xC9], (1, Stack, "leave")),
            (&[0x9C], (1, Stack, "pushf")),
            (&[0xF3, 0xA4], (2, String, "movsb")),
            (&[0xF3, 0x48, 0xA5], (3, String, "movs")),
            (&[0xF3, 0xAA], (2, String, "stosb")),
            (&[0xF2, 0xAE], (2, String, "scasb")),
            (&[0xA1, 0, 0, 0, 0, 0, 0, 0, 0x10], (9, Mov, "mov")),
            (&[0x67, 0xA1, 0, 0, 0, 0x10], (6, Mov, "mov")),
            (&[0xD9, 0xC9], (2, Vector, "fxch")),
            (&[0xDD, 0x44, 0x24, 0x08], (4, Vector, "fld")),
            (&[0xD9, 0xE8], (2, Vector, "fld1")),
            (&[0xDE, 0xC1], (2, Vector, "faddp")),
            (&[0xDF, 0xE0], (2, Vector, "fnstsw")),
            (&[0xDB, 0xE3], (2, Vector, "fninit")),
            (&[0x9B], (1, Vector, "fwait")),
            (&[0xF0, 0x0F, 0xB1, 0x0A], (4, Arith, "cmpxchg")),
            (&[0x99], (1, Mov, "cdq")),
            (&[0x98], (1, Mov, "cwde")),
            (&[0xFC], (1, Logic, "cld")),
            (&[0xFA], (1, System, "cli")),
            (&[0xEC], (1, System, "in")),
            (&[0xE6, 0x80], (2, System, "out")),
        ];
        for (bytes, want) in cases {
            assert_eq!(lcm(d64(bytes)), *want, "{bytes:02x?}");
        }
    }

    #[test]
    fn the_two_and_three_byte_maps_read() {
        use Class::*;
        let cases: &[Case] = &[
            (&[0x0F, 0x05], (2, Syscall, "syscall")),
            (&[0x0F, 0x34], (2, Syscall, "sysenter")),
            (&[0x0F, 0x0B], (2, System, "ud2")),
            (&[0x0F, 0xA2], (2, System, "cpuid")),
            (&[0x0F, 0x31], (2, System, "rdtsc")),
            (&[0x0F, 0x1F, 0x00], (3, Nop, "nop")),
            (&[0x0F, 0x1F, 0x40, 0x00], (4, Nop, "nop")),
            (&[0x0F, 0x1F, 0x44, 0x00, 0x00], (5, Nop, "nop")),
            (&[0x66, 0x0F, 0x1F, 0x44, 0x00, 0x00], (6, Nop, "nop")),
            (&[0x0F, 0x1F, 0x80, 0x00, 0x00, 0x00, 0x00], (7, Nop, "nop")),
            (&[0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00], (8, Nop, "nop")),
            (&[0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00], (9, Nop, "nop")),
            (&[0x66, 0x2E, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00], (10, Nop, "nop")),
            (&[0x66, 0x66, 0x2E, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00], (11, Nop, "nop")),
            (&[0xF3, 0x0F, 0x1E, 0xFA], (4, Nop, "endbr64")),
            (&[0x0F, 0x18, 0x08], (3, Nop, "prefetcht0")),
            (&[0x0F, 0x84, 0x00, 0x01, 0x00, 0x00], (6, Branch, "je")),
            (&[0x0F, 0x8F, 0x00, 0x00, 0x00, 0x00], (6, Branch, "jg")),
            (&[0x0F, 0xB6, 0xC0], (3, Mov, "movzx")),
            (&[0x0F, 0xBE, 0x45, 0x00], (4, Mov, "movsx")),
            (&[0x0F, 0xAF, 0xC1], (3, Arith, "imul")),
            (&[0x0F, 0x44, 0xC1], (3, Mov, "cmove")),
            (&[0x0F, 0x94, 0xC0], (3, Mov, "sete")),
            (&[0x0F, 0xA3, 0xC1], (3, Compare, "bt")),
            (&[0x0F, 0xBA, 0xE0, 0x03], (4, Compare, "bt")),
            (&[0x0F, 0xBA, 0xE8, 0x03], (4, Logic, "bts")),
            (&[0x0F, 0xC8], (2, Mov, "bswap")),
            (&[0xF3, 0x0F, 0xB8, 0xC1], (4, Arith, "popcnt")),
            (&[0xF3, 0x0F, 0xBC, 0xC1], (4, Arith, "tzcnt")),
            (&[0x0F, 0xBD, 0xC1], (3, Arith, "bsr")),
            (&[0x0F, 0xC1, 0x02], (3, Arith, "xadd")),
            (&[0x0F, 0xAE, 0xF0], (3, System, "mfence")),
            (&[0x0F, 0xAE, 0x5C, 0x24, 0x08], (5, System, "stmxcsr")),
            (&[0x0F, 0x01, 0xD0], (3, System, "xgetbv")),
            (&[0x0F, 0x01, 0xF9], (3, System, "rdtscp")),
            (&[0x0F, 0xC7, 0xF0], (3, Arith, "rdrand")),
            (&[0x66, 0x0F, 0x6F, 0x44, 0x24, 0x10], (6, Vector, "movdqa")),
            (&[0xF3, 0x0F, 0x6F, 0x06], (4, Vector, "movdqu")),
            (&[0x0F, 0x6F, 0xC1], (3, Vector, "movq")),
            (&[0x66, 0x0F, 0xEF, 0xC0], (4, Vector, "pxor")),
            (&[0x0F, 0x57, 0xC0], (3, Vector, "xorps")),
            (&[0x66, 0x0F, 0x57, 0xC0], (4, Vector, "xorpd")),
            (&[0xF2, 0x0F, 0x10, 0x05, 0x00, 0x00, 0x00, 0x00], (8, Vector, "movsd")),
            (&[0xF3, 0x0F, 0x10, 0xC1], (4, Vector, "movss")),
            (&[0x0F, 0x28, 0xC1], (3, Vector, "movaps")),
            (&[0xF3, 0x0F, 0x5A, 0xC1], (4, Vector, "cvtss2sd")),
            (&[0x66, 0x0F, 0x70, 0xC0, 0x1B], (5, Vector, "pshufd")),
            (&[0x66, 0x0F, 0x73, 0xD8, 0x08], (5, Vector, "psrldq")),
            (&[0x0F, 0xC6, 0xC1, 0x00], (4, Vector, "shufps")),
            (&[0x0F, 0x77], (2, Vector, "emms")),
            (&[0x66, 0x0F, 0x3A, 0x0F, 0xC1, 0x08], (6, Vector, "")),
            (&[0x66, 0x0F, 0x38, 0x00, 0xC1], (5, Vector, "")),
            (&[0x0F, 0x38, 0xF0, 0x06], (4, Mov, "movbe")),
            (&[0xF2, 0x0F, 0x38, 0xF1, 0xC1], (5, Arith, "crc32")),
            (&[0x0F, 0x0F, 0xC1, 0xB4], (4, Vector, "3dnow")),
            (&[0x0F, 0x20, 0xC0], (3, System, "mov")),
        ];
        for (bytes, want) in cases {
            assert_eq!(lcm(d64(bytes)), *want, "{bytes:02x?}");
        }
        assert_eq!(d64(&[0x66, 0x0F, 0x3A, 0x0F, 0xC1, 0x08]).opcode, 0x0F_3A0F);
        assert_eq!(d64(&[0x66, 0x0F, 0x3A, 0x0F, 0xC1, 0x08]).imm, Some(8));
        assert_eq!(d64(&[0x0F, 0x0F, 0xC1, 0xB4]).opcode, 0x0F_0FB4);
        assert_eq!(d64(&[0x0F, 0x0F, 0xC1, 0xB4]).imm, None);
        assert_eq!(d64(&[0x0F, 0x6F, 0xC1]).size, 64);
        assert_eq!(d64(&[0x66, 0x0F, 0x6F, 0xC1]).size, 128);
    }

    #[test]
    fn vex_and_evex_encodings_read() {
        let i = d64(&[0xC5, 0xF8, 0x77]);
        assert_eq!((i.len, i.class, i.mnemonic, i.flags.vex), (3, Class::Vector, Some("vzeroupper"), true));
        let i = d64(&[0xC5, 0xFD, 0x6F, 0x06]);
        assert_eq!((i.len, i.class, i.mnemonic, i.size, i.opcode), (4, Class::Vector, None, 256, 0x0F6F));
        let i = d64(&[0xC4, 0xE2, 0x79, 0x18, 0x06]);
        assert_eq!((i.len, i.size, i.opcode), (5, 128, 0x0F_3818));
        let i = d64(&[0xC4, 0xE2, 0x79, 0x18, 0x05, 0x10, 0x00, 0x00, 0x00]);
        assert_eq!((i.len, i.disp), (9, Some(0x10)));
        let i = d64(&[0xC4, 0xE3, 0x79, 0x0F, 0xC1, 0x08]);
        assert_eq!((i.len, i.imm, i.opcode), (6, Some(8), 0x0F_3A0F));
        let i = d64(&[0xC4, 0xE2, 0xF8, 0xF7, 0xC1]);
        assert_eq!((i.len, i.class, i.mnemonic, i.size), (5, Class::Logic, Some("bextr"), 64));
        assert_eq!(d64(&[0xC4, 0xE2, 0x79, 0xF7, 0xC1]).mnemonic, Some("shlx"));
        assert_eq!(d64(&[0xC4, 0xE2, 0x7B, 0xF7, 0xC1]).mnemonic, Some("shrx"));
        assert_eq!(d64(&[0xC4, 0xE3, 0x7B, 0xF0, 0xC1, 0x05]).mnemonic, Some("rorx"));
        let i = d64(&[0x62, 0xF1, 0x7D, 0x48, 0x6F, 0x06]);
        assert_eq!((i.len, i.class, i.size, i.flags.evex, i.opcode), (6, Class::Vector, 512, true, 0x0F6F));
        assert_eq!(d64(&[0x62, 0xF1, 0x7D, 0x28, 0x6F, 0x06]).size, 256);
        let i = d64(&[0x62, 0xF1, 0x7D, 0x08, 0x6F, 0x46, 0x01]);
        assert_eq!((i.len, i.size, i.disp), (7, 128, Some(1)));
        let i = d64(&[0x62, 0xF3, 0x7D, 0x08, 0x1F, 0xC1, 0x04]);
        assert_eq!((i.len, i.imm), (7, Some(4)));
        // C4 with a map the VEX space does not have is no instruction in
        // 64-bit mode; in 32-bit mode the same bytes are les.
        assert_eq!(lcm(d64(&[0xC4, 0x06])), (1, Class::Invalid, "db"));
        assert_eq!(lcm(d32(&[0xC4, 0x06])), (2, Class::Mov, "les"));
        assert_eq!(lcm(d32(&[0xC5, 0xFD, 0x6F, 0x06])), (4, Class::Vector, ""));
        assert_eq!(lcm(d32(&[0x62, 0x06])), (2, Class::Compare, "bound"));
        assert_eq!(lcm(d32(&[0x62, 0xF1, 0x7D, 0x48, 0x6F, 0x06])), (6, Class::Vector, ""));
    }

    #[test]
    fn numbers_targets_flags_frames_and_marks_are_read() {
        let i = d64(&[0xE8, 0x10, 0x00, 0x00, 0x00]);
        assert_eq!((i.imm, i.target, i.size), (Some(0x10), Some(0x115), 64));
        assert_eq!(d64(&[0xE9, 0xFB, 0xFF, 0xFF, 0xFF]).target, Some(0x100));
        assert_eq!(d64(&[0xEB, 0xFE]).target, Some(0x100));
        assert_eq!(d64(&[0x74, 0x05]).target, Some(0x107));
        assert_eq!(d64(&[0x0F, 0x84, 0x00, 0x01, 0x00, 0x00]).target, Some(0x206));
        assert_eq!(d64(&[0xFF, 0x15, 0x00, 0x00, 0x00, 0x00]).target, None);
        assert_eq!(d64(&[0x48, 0x8B, 0x05, 0x10, 0x00, 0x00, 0x00]).disp, Some(0x10));
        assert_eq!(d64(&[0x48, 0x8B, 0x45, 0xF8]).disp, Some(-8));
        assert_eq!(d64(&[0x48, 0x8B, 0x04, 0x24]).disp, None);
        assert_eq!(d64(&[0x48, 0x8B, 0x04, 0x25, 0x00, 0x00, 0x00, 0x10]).disp, Some(0x1000_0000));
        assert_eq!(d64(&[0xA1, 0, 0, 0, 0, 0, 0, 0, 0x10]).disp, Some(0x1000_0000_0000_0000));
        assert_eq!(d64(&[0x67, 0xA1, 0, 0, 0, 0x10]).disp, Some(0x1000_0000));
        assert_eq!(d64(&[0xB0, 0xFF]).imm, Some(-1));
        assert_eq!(d64(&[0x48, 0xC7, 0xC0, 0xFF, 0xFF, 0xFF, 0xFF]).imm, Some(-1));
        assert_eq!(d64(&[0x48, 0xB8, 1, 2, 3, 4, 5, 6, 7, 8]).imm, Some(0x0807_0605_0403_0201));
        assert_eq!(d64(&[0xC7, 0x44, 0x24, 0x08, 0x01, 0x00, 0x00, 0x00]).imm, Some(1));
        assert_eq!(d64(&[0xC7, 0x44, 0x24, 0x08, 0x01, 0x00, 0x00, 0x00]).disp, Some(8));
        assert_eq!(d64(&[0xC2, 0x08, 0x00]).imm, Some(8));
        assert_eq!(d64(&[0xCD, 0x80]).imm, Some(-128), "an immediate is signed at its width");
        assert_eq!(d64(&[0xC8, 0x10, 0x00, 0x02]).imm, Some(0x10));
        let push = d64(&[0x55]);
        assert_eq!((push.frame, push.mark, push.size), (8, Mark::PushFrame, 64));
        assert_eq!((d64(&[0x41, 0x55]).frame, d64(&[0x41, 0x55]).mark), (8, Mark::None));
        assert_eq!(d64(&[0x66, 0x50]).frame, 2);
        assert_eq!(d64(&[0x48, 0x89, 0xE5]).mark, Mark::SetFrame);
        assert_eq!(d64(&[0x48, 0x8B, 0xEC]).mark, Mark::SetFrame);
        assert_eq!(d64(&[0x4C, 0x89, 0xE5]).mark, Mark::None, "mov rbp, r12 sets no frame");
        assert_eq!(d64(&[0x48, 0x8D, 0x6C, 0x24, 0x20]).mark, Mark::SetFrame);
        assert_eq!(d64(&[0x48, 0x83, 0xEC, 0x20]).frame, 0x20);
        assert_eq!(d64(&[0x48, 0x81, 0xEC, 0x00, 0x01, 0x00, 0x00]).frame, 0x100);
        assert_eq!(d64(&[0x83, 0xEC, 0x10]).frame, 0x10);
        assert_eq!(d64(&[0x48, 0x83, 0xC4, 0x20]).frame, 0, "add rsp reserves nothing");
        assert_eq!(d64(&[0x48, 0x83, 0xED, 0x20]).frame, 0, "sub rbp reserves nothing");
        assert_eq!(d64(&[0x48, 0x83, 0xEC, 0xF0]).frame, 0, "a negative immediate reserves nothing");
        assert_eq!(d64(&[0xC8, 0x10, 0x00, 0x00]).frame, 0x10);
        assert_eq!(d64(&[0xFF, 0x35, 0x00, 0x00, 0x00, 0x00]).frame, 8);
        assert_eq!(d64(&[0x9C]).frame, 8);
        let rep = d64(&[0xF3, 0xA4]);
        assert!(rep.flags.rep && !rep.flags.lock);
        assert!(!d64(&[0xF3, 0x0F, 0x6F, 0x06]).flags.rep, "a mandatory prefix is no rep");
        assert!(!d64(&[0xF3, 0x90]).flags.rep);
        assert!(d64(&[0xF3, 0xC3]).flags.rep);
        assert!(d64(&[0xF0, 0x0F, 0xB1, 0x0A]).flags.lock);
        assert!(d64(&[0x48, 0x89, 0xE5]).flags.rex && !d64(&[0x89, 0xE5]).flags.rex);
        assert_eq!(d64(&[0xB0, 0xFF]).size, 8);
        assert_eq!(d64(&[0x66, 0xB8, 0x34, 0x12]).size, 16);
        assert_eq!(d64(&[0xB8, 1, 0, 0, 0]).size, 32);
        assert_eq!(d64(&[0x48, 0x89, 0xE5]).size, 64);
        assert_eq!(d64(&[0xC3]).size, 64);
        assert_eq!(d64(&[0x0F, 0x94, 0xC0]).size, 8);
        assert_eq!(d64(&[0xDD, 0x44, 0x24, 0x08]).size, 0);
        let (a, b) = (d64(&[0xE8, 0x10, 0x00, 0x00, 0x00]), d64(&[0xE8, 0x20, 0x00, 0x00, 0x00]));
        assert_eq!(a.shape, b.shape, "two calls share a shape");
        assert_ne!(a.shape, d64(&[0xE9, 0x10, 0x00, 0x00, 0x00]).shape);
        assert_eq!(d64(&[0x48, 0x8B, 0x45, 0xF8]).shape, d64(&[0x48, 0x8B, 0x45, 0x10]).shape);
        assert_ne!(d64(&[0x48, 0x8B, 0x45, 0xF8]).shape, d64(&[0x48, 0x8B, 0x4D, 0xF8]).shape, "another register is another shape");
        assert_eq!(d64(&[0x48, 0x83, 0xEC, 0x20]).magnitude(), 6);
        assert_eq!(d64(&[0x48, 0x8B, 0x05, 0x10, 0x00, 0x00, 0x00]).magnitude(), 5);
        assert_eq!(d64(&[0x48, 0xB8, 1, 2, 3, 4, 5, 6, 7, 8]).magnitude(), 60);
        assert_eq!(d64(&[0xC3]).magnitude(), 0);
        assert!(d64(&[0xCC]).is_fill() && d64(&[0x90]).is_fill() && d64(&[0x0F, 0x0B]).is_fill() && !d64(&[0xC3]).is_fill());
    }

    #[test]
    fn what_is_no_instruction_is_one_byte_named_db() {
        for bytes in [&[0x06][..], &[0x0F, 0x04], &[0x60], &[0xD6], &[0x9A, 0, 0, 0, 0, 0, 0], &[0xEA, 0, 0, 0, 0, 0, 0], &[0xCE], &[0x82, 0xC0, 0x01]] {
            assert_eq!(lcm(d64(bytes)), (1, Class::Invalid, "db"), "{bytes:02x?} in 64-bit mode");
        }
        for bytes in [&[0xE8, 0x00, 0x00][..], &[0x48], &[0x66], &[0xF0], &[0x0F], &[0x8B], &[0x8B, 0x05, 0, 0], &[0xC5], &[0x62, 0xF1]] {
            assert_eq!(lcm(d64(bytes)), (1, Class::Invalid, "db"), "{bytes:02x?} cut short");
        }
        let mut many = vec![0x66; 15];
        many.push(0x90);
        assert_eq!(lcm(d64(&many)), (1, Class::Invalid, "db"), "fifteen prefixes are no instruction");
        assert_eq!(lcm(d64(&[0xFE, 0xD0])), (1, Class::Invalid, "db"), "group 4 has two members");
        assert_eq!(lcm(d64(&[0xFF, 0xF8])), (1, Class::Invalid, "db"), "group 5 has seven");
        assert_eq!(lcm(d64(&[0x8F, 0xC8])), (1, Class::Invalid, "db"));
        assert_eq!(d64(&[0x06]).opcode, 6);
        assert_eq!(d64(&[]).len, 1);
    }

    #[test]
    fn the_32_bit_mode_reads_what_64_bit_dropped() {
        use Class::*;
        let cases: &[Case] = &[
            (&[0x55], (1, Stack, "push")),
            (&[0x89, 0xE5], (2, Mov, "mov")),
            (&[0x83, 0xEC, 0x10], (3, Arith, "sub")),
            (&[0xE8, 0x00, 0x00, 0x00, 0x00], (5, Call, "call")),
            (&[0x66, 0xE8, 0x00, 0x00], (4, Call, "call")),
            (&[0x40], (1, Arith, "inc")),
            (&[0x48], (1, Arith, "dec")),
            (&[0x60], (1, Stack, "pusha")),
            (&[0x06], (1, Stack, "push")),
            (&[0x27], (1, Arith, "daa")),
            (&[0x9A, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10], (7, Call, "call")),
            (&[0xEA, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10], (7, Jump, "jmp")),
            (&[0xA1, 0x00, 0x00, 0x00, 0x10], (5, Mov, "mov")),
            (&[0x67, 0xA1, 0x00, 0x10], (4, Mov, "mov")),
            (&[0x8B, 0x05, 0x00, 0x00, 0x00, 0x10], (6, Mov, "mov")),
            (&[0x63, 0xC8], (2, System, "arpl")),
            (&[0xCE], (1, Syscall, "into")),
            (&[0xD4, 0x0A], (2, Arith, "aam")),
            (&[0x0F, 0x05], (2, Syscall, "syscall")),
            (&[0x82, 0xC0, 0x01], (3, Arith, "add")),
            (&[0x41, 0x90], (1, Arith, "inc")),
        ];
        for (bytes, want) in cases {
            assert_eq!(lcm(d32(bytes)), *want, "{bytes:02x?}");
        }
        assert_eq!((d32(&[0x55]).frame, d32(&[0x55]).mark), (4, Mark::PushFrame));
        assert_eq!(d32(&[0x89, 0xE5]).mark, Mark::SetFrame);
        assert_eq!(d32(&[0x83, 0xEC, 0x10]).frame, 0x10);
        assert_eq!(d32(&[0x66, 0xE8, 0x00, 0x00]).target, Some(0x104));
        assert_eq!(d32(&[0x9A, 0x00, 0x10, 0x00, 0x00, 0x34, 0x12]).imm, Some(0x1000));
        assert!(!d32(&[0x48]).flags.rex);
        assert_eq!(d32(&[0xC3]).size, 32);
    }

    #[test]
    fn the_16_bit_mode_has_its_own_widths_and_addressing() {
        use Class::*;
        let cases: &[Case] = &[
            (&[0xB8, 0x34, 0x12], (3, Mov, "mov")),
            (&[0x66, 0xB8, 0x78, 0x56, 0x34, 0x12], (6, Mov, "mov")),
            (&[0x8B, 0x46, 0x08], (3, Mov, "mov")),
            (&[0x8B, 0x06, 0x34, 0x12], (4, Mov, "mov")),
            (&[0x8B, 0x84, 0x34, 0x12], (4, Mov, "mov")),
            (&[0x8B, 0x04], (2, Mov, "mov")),
            (&[0x8B, 0x05], (2, Mov, "mov")),
            (&[0x67, 0x8B, 0x04, 0x24], (4, Mov, "mov")),
            (&[0x67, 0x8B, 0x05, 0x00, 0x00, 0x00, 0x10], (7, Mov, "mov")),
            (&[0xE8, 0x00, 0x00], (3, Call, "call")),
            (&[0x66, 0xE8, 0x00, 0x00, 0x00, 0x00], (6, Call, "call")),
            (&[0xCD, 0x21], (2, Syscall, "int")),
            (&[0xC3], (1, Ret, "ret")),
            (&[0xEB, 0x05], (2, Jump, "jmp")),
            (&[0x74, 0x03], (2, Branch, "je")),
            (&[0x9A, 0x00, 0x00, 0x00, 0x10], (5, Call, "call")),
            (&[0x66, 0x9A, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10], (8, Call, "call")),
            (&[0xA1, 0x00, 0x10], (3, Mov, "mov")),
            (&[0x67, 0xA1, 0x00, 0x00, 0x00, 0x10], (6, Mov, "mov")),
            (&[0xC4, 0x06, 0x34, 0x12], (4, Mov, "les")),
            (&[0x81, 0xEC, 0x00, 0x01], (4, Arith, "sub")),
            (&[0x3D, 0x34, 0x12], (3, Compare, "cmp")),
            (&[0x68, 0x34, 0x12], (3, Stack, "push")),
        ];
        for (bytes, want) in cases {
            assert_eq!(lcm(d16(bytes)), *want, "{bytes:02x?}");
        }
        assert_eq!((d16(&[0x55]).frame, d16(&[0x55]).mark), (2, Mark::PushFrame));
        assert_eq!(d16(&[0x89, 0xE5]).mark, Mark::SetFrame);
        assert_eq!(d16(&[0x8B, 0x06, 0x34, 0x12]).disp, Some(0x1234));
        assert_eq!(d16(&[0x8B, 0x46, 0xF8]).disp, Some(-8));
        assert_eq!(d16(&[0xE8, 0x00, 0x00]).target, Some(0x103));
        assert_eq!(d16(&[0xE8, 0xFD, 0xFF]).target, Some(0x100));
        assert_eq!(d16(&[0xB8, 0x34, 0x12]).size, 16);
        assert_eq!(d16(&[0x66, 0xB8, 0x78, 0x56, 0x34, 0x12]).size, 32);
        assert_eq!(d16(&[0x81, 0xEC, 0x00, 0x01]).frame, 0x100);
    }
}

//! The instructions cut: machine code read as one token an instruction, its
//! class in the token's kind and its architecture in the reading's layout,
//! so a pattern matches a call, a return, a syscall or a function prologue in
//! a code section the way it matches a word in text.
//!
//! x86 is decoded by [`x86`], one length decoder for its 16, 32 and 64-bit
//! modes; arm64 by [`arm64`], four bytes a word classified by its encoding
//! group. Both give an [`Instr`]: the length, the class, the mnemonic where
//! the maps name one, the opcode, the immediate, the displacement, the branch
//! target, the operand size, the prefix flags, the shape the echo axis keys
//! on, the stack bytes the instruction reserves, and its part in a prologue.
//!
//! Over the instructions the cut lays basic blocks as its partition, each
//! ending after a branch, a jump, a return or a syscall, or before an
//! instruction some branch in the section reaches, with the roles `entry`,
//! `body`, `exit`, `pad` and `data`; and two layers, the functions (from each
//! entry to the next) and the prologues (the frame-pointer idiom). Every unit
//! folds to its instruction count, its bytes, its calls, its branches and the
//! stack bytes it reserves.

pub mod arm64;
pub mod x86;

use crate::ast::UnitField;
use crate::detect::{Field, FieldValue};
use crate::lens::{CutInput, Cutting, Layout};
use crate::spill::{Placement, ReadError, SpillError, Store, Writer};
use crate::supertoken::{Folds, Layer, Role, SuperToken, UnitsWriter};
use crate::token::{Token, TokenKind};

/// What an instruction does, as one vocabulary over every architecture.
/// Surface atoms: `\{instruction}` is every class; `\{call}`, `\{ret}`,
/// `\{jump}`, `\{branch}`, `\{syscall}` and `\{nop}` name one.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Class {
    /// A call: `call`, `bl`, `blr`.
    Call,
    /// A return: `ret`, `iret`, arm64's `ret`.
    Ret,
    /// An unconditional jump: `jmp`, `b`, `br`.
    Jump,
    /// A conditional branch: `jcc`, `loop`, `b.cond`, `cbz`, `tbz`.
    Branch,
    /// Data movement: `mov`, `lea`, `movzx`, `cmovcc`, `setcc`, `xchg`, loads
    /// and stores, `adr`, `csel`.
    Mov,
    /// The stack: `push`, `pop`, `enter`, `leave`, `pushf`, `popf`.
    Stack,
    /// Arithmetic: `add`, `sub`, `inc`, `dec`, `neg`, `mul`, `imul`, `div`,
    /// `adc`, `sbb`, `madd`, `udiv`.
    Arith,
    /// Logic, shifts, rotates and bit operations: `and`, `or`, `xor`, `not`,
    /// `shl`, `sar`, `bts`, `bfm`, `extr`, and the flag writes `clc`, `cld`.
    Logic,
    /// A compare or a test: `cmp`, `test`, `bt`, `cmn`, `tst`, `ccmp`.
    Compare,
    /// A string operation: `movs`, `stos`, `lods`, `scas`, `cmps`, `ins`,
    /// `outs`.
    String,
    /// A system call or software interrupt: `syscall`, `sysenter`, `int`,
    /// `svc`, `hvc`, `smc`, and their returns.
    Syscall,
    /// System and privileged instructions, traps and fences: `hlt`, `cli`,
    /// `cpuid`, `rdtsc`, `int3`, `ud2`, `msr`, `brk`, `dmb`.
    System,
    /// A no-operation or a hint: `nop`, `pause`, `endbr64`, `prefetch`,
    /// `yield`, `wfe`.
    Nop,
    /// SIMD and floating point: x87, MMX, SSE, AVX, AVX-512, NEON, SVE.
    Vector,
    /// Bytes that decode as no instruction of the architecture.
    Invalid,
}

impl Class {
    /// Every class, in code order.
    pub const ALL: [Class; 15] = [
        Class::Call,
        Class::Ret,
        Class::Jump,
        Class::Branch,
        Class::Mov,
        Class::Stack,
        Class::Arith,
        Class::Logic,
        Class::Compare,
        Class::String,
        Class::Syscall,
        Class::System,
        Class::Nop,
        Class::Vector,
        Class::Invalid,
    ];

    /// The class's code, 0 to 14, in the order of [`Self::ALL`].
    #[must_use]
    pub fn code(self) -> u8 {
        Class::ALL.iter().position(|&c| c == self).map_or(0, |p| p as u8)
    }

    /// The class of `code`, where one has it.
    #[must_use]
    pub fn from_code(code: u8) -> Option<Class> {
        Class::ALL.get(usize::from(code)).copied()
    }

    /// The class's name, as a pattern writes it and a listing shows it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Class::Call => "call",
            Class::Ret => "ret",
            Class::Jump => "jump",
            Class::Branch => "branch",
            Class::Mov => "mov",
            Class::Stack => "stack",
            Class::Arith => "arith",
            Class::Logic => "logic",
            Class::Compare => "compare",
            Class::String => "string_op",
            Class::Syscall => "syscall",
            Class::System => "system",
            Class::Nop => "nop",
            Class::Vector => "vector",
            Class::Invalid => "invalid",
        }
    }

    /// The class `name` writes, where one does.
    #[must_use]
    pub fn parse(name: &str) -> Option<Class> {
        Class::ALL.iter().copied().find(|c| c.name() == name)
    }

    /// Whether an instruction of this class ends a basic block: control
    /// leaves the straight line after it.
    #[must_use]
    pub fn ends_block(self) -> bool {
        matches!(self, Class::Jump | Class::Branch | Class::Ret | Class::Syscall)
    }
}

/// The prefixes and encodings an instruction carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    /// An x86 `lock` prefix.
    pub lock: bool,
    /// An x86 `rep`, `repe` or `repne` prefix on a one-byte-map instruction.
    pub rep: bool,
    /// An x86 REX prefix, in 64-bit mode.
    pub rex: bool,
    /// A VEX encoding.
    pub vex: bool,
    /// An EVEX encoding.
    pub evex: bool,
}

/// An instruction's part in the frame-pointer prologue.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mark {
    #[default]
    None,
    /// `push rbp`, `push ebp`, or arm64's `stp x29, x30, [sp, #-N]!`.
    PushFrame,
    /// `mov rbp, rsp`, `lea rbp, [rsp + N]`, or arm64's `mov x29, sp`.
    SetFrame,
}

/// One decoded instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Instr {
    /// Its length in bytes, 1 to 15; 1 for a byte that is no instruction.
    pub len: u8,
    pub class: Class,
    /// Its mnemonic, where the maps name one; `None` for a VEX, EVEX, 0F38
    /// or 0F3A encoded instruction.
    pub mnemonic: Option<&'static str>,
    /// The opcode as a number: x86's escape and opcode bytes (`0xE8`,
    /// `0x0F05`, `0x0F38F0`), arm64's top byte of the word.
    pub opcode: u32,
    /// The immediate, sign-extended from its width; a branch's relative
    /// displacement.
    pub imm: Option<i64>,
    /// The displacement of a memory operand, or the offset a load or store
    /// adds to its base.
    pub disp: Option<i64>,
    /// Where a branch, call or PC-relative address lands: the offset in the
    /// section, which can be outside it.
    pub target: Option<i64>,
    /// The operand size in bits, 0 where the instruction has none.
    pub size: u16,
    pub flags: Flags,
    /// The shape the echo axis keys on: the encoding with its immediate and
    /// displacement zeroed, hashed.
    pub shape: u64,
    /// The stack bytes the instruction reserves: a push's word, a `sub sp`'s
    /// immediate, an `enter`'s frame, a pre-indexed store's step.
    pub frame: u32,
    pub mark: Mark,
}

impl Default for Instr {
    fn default() -> Self {
        Instr {
            len: 1,
            class: Class::Invalid,
            mnemonic: None,
            opcode: 0,
            imm: None,
            disp: None,
            target: None,
            size: 0,
            flags: Flags::default(),
            shape: 0,
            frame: 0,
            mark: Mark::None,
        }
    }
}

impl Instr {
    /// Whether the instruction is fill between functions: a no-op or a trap
    /// a linker pads with.
    #[must_use]
    pub fn is_fill(self) -> bool {
        self.class == Class::Nop
            || matches!(self.mnemonic, Some("int3" | "int1" | "ud0" | "ud1" | "ud2" | "udf" | "brk" | "hlt"))
    }

    /// The bit length of the largest immediate or displacement, 0 where the
    /// instruction has neither: what the magnitude axis reads.
    #[must_use]
    pub fn magnitude(self) -> u32 {
        [self.imm, self.disp].into_iter().flatten().map(|v| 64 - v.unsigned_abs().leading_zeros()).max().unwrap_or(0)
    }
}

/// A hash of `bytes`, the ranges in `zeroed` read as zero: the shape of an
/// encoding apart from the numbers it carries.
#[must_use]
pub fn shape_of(bytes: &[u8], zeroed: &[(usize, usize)]) -> u64 {
    use std::hash::BuildHasher;
    let mut copy: [u8; 16] = [0; 16];
    let n = bytes.len().min(16);
    copy[..n].copy_from_slice(&bytes[..n]);
    for &(start, end) in zeroed {
        for b in copy.iter_mut().take(end.min(n)).skip(start) {
            *b = 0;
        }
    }
    crate::fxhash::FxBuild::process().hash_one(&copy[..n])
}

/// The architectures the cut decodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Arch {
    X86,
    Arm64,
}

impl Arch {
    /// The architecture `name` writes: `x86-64`, `x86_64`, `amd64` and
    /// `x64` are x86 at 64 bits, `x86`, `i386` and `i686` x86 at 32, `x86-16`
    /// x86 at 16, `arm64` and `aarch64` arm64; with the bits the name
    /// implies.
    #[must_use]
    pub fn parse(name: &str) -> Option<(Arch, u8)> {
        match name.to_ascii_lowercase().as_str() {
            "x86-64" | "x86_64" | "amd64" | "x64" => Some((Arch::X86, 64)),
            "x86" | "i386" | "i686" | "ia32" => Some((Arch::X86, 32)),
            "x86-16" | "8086" | "i8086" | "i286" => Some((Arch::X86, 16)),
            "arm64" | "aarch64" => Some((Arch::Arm64, 64)),
            _ => None,
        }
    }
}

/// How a section's bytes are read: the architecture and its mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CodeLayout {
    pub arch: Arch,
    /// 16, 32 or 64 for x86; 64 for arm64.
    pub bits: u8,
}

impl CodeLayout {
    /// The layout of `arch` at `bits`, where the pair is one the cut
    /// decodes.
    #[must_use]
    pub fn new(arch: Arch, bits: u8) -> Option<CodeLayout> {
        match (arch, bits) {
            (Arch::X86, 16 | 32 | 64) | (Arch::Arm64, 64) => Some(CodeLayout { arch, bits }),
            _ => None,
        }
    }

    /// The layout's name as the `architecture` field writes it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match (self.arch, self.bits) {
            (Arch::X86, 16) => "x86-16",
            (Arch::X86, 32) => "x86",
            (Arch::X86, _) => "x86-64",
            (Arch::Arm64, _) => "arm64",
        }
    }

    /// The layout as the fields detection gave: `architecture`, and `bits`
    /// where it is given and the architecture is x86.
    ///
    /// # Errors
    ///
    /// The fields name an architecture the cut does not decode, or a bit
    /// width it has no mode for.
    pub fn from_fields(fields: &[Field]) -> Result<Option<CodeLayout>, String> {
        let text = |name: &str| {
            fields.iter().find(|f| f.name == name).and_then(|f| match &f.value {
                FieldValue::Text(s) => Some(s.as_str()),
                _ => None,
            })
        };
        let int = |name: &str| {
            fields.iter().find(|f| f.name == name).and_then(|f| match &f.value {
                FieldValue::Integer(n) => Some(*n),
                _ => None,
            })
        };
        let Some(name) = text("architecture") else {
            return Ok(None);
        };
        let Some((arch, implied)) = Arch::parse(name) else {
            return Err(format!(
                "the fields give the architecture {name}, which the cut does not decode; x86-64, x86, x86-16 and arm64 are read"
            ));
        };
        let bits = match (arch, int("bits")) {
            (Arch::X86, Some(b)) => match u8::try_from(b) {
                Ok(b) => b,
                Err(e) => return Err(format!("the fields give {b} bits, which is no mode ({e})")),
            },
            _ => implied,
        };
        match CodeLayout::new(arch, bits) {
            Some(layout) => Ok(Some(layout)),
            None => Err(format!("the fields give {name} at {bits} bits, and the modes are x86 at 16, 32 or 64 and arm64 at 64")),
        }
    }

    /// The layout the measured code detector names for headerless bytes;
    /// `None` where it names none the cut decodes.
    #[must_use]
    pub fn detected(bytes: &[u8]) -> Option<CodeLayout> {
        let found = crate::measured::binary(bytes);
        let code = found.iter().find(|t| t.name == "code")?;
        match CodeLayout::from_fields(&code.fields) {
            Ok(Some(layout)) => Some(layout),
            Ok(None) => None,
            Err(_an_architecture_or_a_bit_width_the_cut_does_not_decode) => None,
        }
    }

    /// The layout with the keys of a lens body applied: `arch` names the
    /// architecture, `bits` the mode. With no base, `arch` is required.
    ///
    /// # Errors
    ///
    /// A key the body does not have, a value that does not read, or an
    /// architecture and mode the cut has no decoder for.
    pub fn with_params(base: Option<CodeLayout>, params: &[(String, String)]) -> Result<CodeLayout, String> {
        let (mut arch, mut bits) = match base {
            Some(b) => (Some(b.arch), Some(b.bits)),
            None => (None, None),
        };
        let bits_given = params.iter().any(|(k, _)| k == "bits" || k == "mode");
        for (key, value) in params {
            match key.as_str() {
                "arch" | "architecture" => {
                    let Some((a, implied)) = Arch::parse(value) else {
                        return Err(format!(
                            "instructions{{arch={value}}}: x86-64, x86, x86-16 and arm64 are the architectures read"
                        ));
                    };
                    arch = Some(a);
                    if !bits_given {
                        bits = Some(implied);
                    }
                }
                "bits" | "mode" => match value.parse::<u8>() {
                    Ok(b) => bits = Some(b),
                    Err(e) => return Err(format!("instructions{{bits={value}}}: {e}")),
                },
                other => return Err(format!("instructions{{{other}}}: the keys are arch and bits")),
            }
        }
        let Some(arch) = arch else {
            return Err(
                "instructions{...}: name the architecture, arch=x86-64, arch=x86, arch=x86-16 or arch=arm64".to_string()
            );
        };
        let bits = bits.unwrap_or(64);
        CodeLayout::new(arch, bits)
            .ok_or_else(|| format!("instructions{{bits={bits}}}: the modes are x86 at 16, 32 or 64 bits and arm64 at 64"))
    }

    /// The layout as fields: `architecture` and `bits`.
    #[must_use]
    pub fn fields(self) -> Vec<Field> {
        vec![Field::text("architecture", self.name()), Field::int("bits", u64::from(self.bits))]
    }

    /// The instruction at `at` in `bytes`.
    #[must_use]
    pub fn decode(self, bytes: &[u8], at: usize) -> Instr {
        match bytes.get(at..) {
            Some(rest) => self.decode_token(rest, at),
            None => Instr::default(),
        }
    }

    /// The instruction `bytes` open, where they are at `at` in their section:
    /// a token's own bytes decoded, with the branch target read against the
    /// token's place.
    #[must_use]
    pub fn decode_token(self, bytes: &[u8], at: usize) -> Instr {
        match self.arch {
            Arch::X86 => x86::decode(bytes, x86::Mode::of_bits(self.bits), at),
            Arch::Arm64 => arm64::decode(bytes, at),
        }
    }

    /// Every instruction of `bytes` with its offset, in order; bytes after
    /// the last whole instruction are one invalid instruction.
    #[must_use]
    pub fn decode_all(self, bytes: &[u8]) -> Vec<(usize, Instr)> {
        let mut out = Vec::with_capacity(bytes.len() / 4 + 1);
        let mut at = 0;
        while at < bytes.len() {
            let instr = self.decode(bytes, at);
            let len = usize::from(instr.len).clamp(1, bytes.len() - at);
            out.push((at, Instr { len: len as u8, ..instr }));
            at += len;
        }
        out
    }
}

/// What the instructions cut keeps of each instruction it decoded: where it
/// is, its length, class, prologue mark and stack frame, its branch target
/// where `has_target`, and whether it is fill. Its fields have fixed places
/// in memory, so a store of them can go to a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Decoded {
    pub(crate) at: u64,
    pub(crate) target: i64,
    pub(crate) frame: u32,
    pub(crate) len: u8,
    pub(crate) class: Class,
    pub(crate) mark: Mark,
    pub(crate) has_target: bool,
    pub(crate) fill: bool,
}

impl Decoded {
    /// The record of `instr`, decoded at `at`.
    fn of(at: usize, instr: Instr) -> Decoded {
        Decoded {
            at: at as u64,
            target: instr.target.unwrap_or(0),
            frame: instr.frame,
            len: instr.len,
            class: instr.class,
            mark: instr.mark,
            has_target: instr.target.is_some(),
            fill: instr.is_fill(),
        }
    }

    /// Where the instruction's branch, call or PC-relative address lands.
    fn target(self) -> Option<i64> {
        self.has_target.then_some(self.target)
    }

    /// The byte after the instruction.
    fn end(self) -> usize {
        (self.at + u64::from(self.len)) as usize
    }
}

/// Where an instruction token is: the layout of its section and its offset
/// in it, which decoding its bytes and reading its branch target need.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InstrAt {
    pub layout: CodeLayout,
    pub at: usize,
}

/// The fold of a block, a function or a prologue: sums over its
/// instructions. Its fields have fixed places in memory, so a reading can
/// keep its folds in a store.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CodeFold {
    /// How many instructions.
    pub len: u32,
    /// How many bytes.
    pub bytes: u32,
    /// How many calls.
    pub calls: u32,
    /// How many branches and jumps.
    pub branches: u32,
    /// The stack bytes reserved: pushes, `sub sp` immediates, `enter`
    /// frames, pre-indexed stores below the stack pointer.
    pub frame: u32,
}

impl CodeFold {
    fn add(&mut self, instr: Decoded) {
        self.len += 1;
        self.bytes += u32::from(instr.len);
        self.calls += u32::from(instr.class == Class::Call);
        self.branches += u32::from(matches!(instr.class, Class::Branch | Class::Jump));
        self.frame = self.frame.saturating_add(instr.frame);
    }

    /// The fold's value for `field`, where the field is one a code unit has.
    #[must_use]
    pub fn field(self, field: UnitField) -> Option<f64> {
        Some(match field {
            UnitField::Len => f64::from(self.len),
            UnitField::Bytes => f64::from(self.bytes),
            UnitField::Calls => f64::from(self.calls),
            UnitField::Branches => f64::from(self.branches),
            UnitField::Frame => f64::from(self.frame),
            _ => return None,
        })
    }
}

/// The index of the instruction of `decoded` starting at `offset`, where one
/// does: a target before the section or inside an instruction is none.
fn boundary(decoded: &[Decoded], offset: i64) -> Option<usize> {
    let offset = match u64::try_from(offset) {
        Ok(offset) => offset,
        Err(_a_target_before_the_section) => return None,
    };
    let k = decoded.partition_point(|d| d.at < offset);
    decoded.get(k).is_some_and(|d| d.at == offset).then_some(k)
}

/// The end of the prologue opening at instruction `i`: the frame push, the
/// frame set within the next three instructions, and a stack reservation
/// right after it where there is one.
fn prologue_at(decoded: &[Decoded], i: usize) -> Option<usize> {
    if decoded[i].mark != Mark::PushFrame {
        return None;
    }
    let set = (i + 1..=(i + 3).min(decoded.len() - 1)).find(|&k| decoded[k].mark == Mark::SetFrame)?;
    let mut end = set + 1;
    if end < decoded.len() && decoded[end].frame > 0 && decoded[end].class == Class::Arith {
        end += 1;
    }
    Some(end)
}

/// An instruction's flag: it opens a block.
const LEADER: u8 = 1;
/// An instruction's flag: it opens a function.
const ENTRY: u8 = 2;
/// No prologue opens at the instruction.
const NO_PROLOGUE: u64 = u64::MAX;

/// Gives `block` each block of `decoded` with its fold, and `function` each
/// function with its fold, in order, as `flags` mark where they open.
fn walk_blocks(decoded: &[Decoded], flags: &[u8], mut block: impl FnMut(SuperToken, CodeFold), mut function: impl FnMut(SuperToken, CodeFold)) {
    let mut close = |start: usize, end: usize, fold: CodeFold| {
        if end > start {
            function(SuperToken { start: decoded[start].at as usize, end: decoded[end - 1].end(), depth: 0, role: Role::Function }, fold);
        }
    };
    let n = decoded.len();
    let mut start = 0;
    let mut open: Option<(usize, usize, CodeFold)> = None;
    for i in 1..=n {
        if i < n && flags[i] & LEADER == 0 {
            continue;
        }
        let run = &decoded[start..i];
        let mut fold = CodeFold::default();
        for &d in run {
            fold.add(d);
        }
        let role = if run.iter().all(|d| d.class == Class::Invalid) {
            Role::Data
        } else if run.iter().all(|d| d.fill) {
            Role::Pad
        } else if flags[start] & ENTRY != 0 {
            Role::Entry
        } else if run.last().is_some_and(|d| d.class == Class::Ret) {
            Role::Exit
        } else {
            Role::Body
        };
        block(SuperToken { start: decoded[start].at as usize, end: decoded[i - 1].end(), depth: 0, role }, fold);
        if matches!(role, Role::Pad | Role::Data) {
            if let Some((fs, fe, ff)) = open.take() {
                close(fs, fe, ff);
            }
        } else {
            if flags[start] & ENTRY != 0
                && let Some((fs, fe, ff)) = open.take()
            {
                close(fs, fe, ff);
            }
            let (fs, _, mut ff) = open.unwrap_or((start, start, CodeFold::default()));
            for &d in run {
                ff.add(d);
            }
            open = Some((fs, i, ff));
        }
        start = i;
    }
    if let Some((fs, fe, ff)) = open {
        close(fs, fe, ff);
    }
}

/// The blocks over `decoded` as supertokens with their folds, and the
/// functions and prologues as layers. Where each instruction opens a block or
/// a function, and where a prologue opening at it ends, are kept in stores
/// made at the instructions' count; the blocks and the functions are counted
/// first, then written into stores made at their counts. Each store is placed
/// by `place`.
///
/// # Errors
///
/// `TREX_SPILL` holds a value it does not take, or a store could not be made
/// or written.
fn units(decoded: &[Decoded], place: &Placement) -> Result<(Store<SuperToken>, Store<CodeFold>, Layer, Layer), SpillError> {
    let n = decoded.len();
    let mut flags: Writer<u8> = Writer::placed(n + 1, place)?;
    flags.push(LEADER | if n > 0 { ENTRY } else { 0 });
    for _ in 0..n {
        flags.push(0);
    }
    let mut prologue_end: Writer<u64> = Writer::placed(n, place)?;
    for _ in 0..n {
        prologue_end.push(NO_PROLOGUE);
    }
    let mark = |flags: &mut Writer<u8>, k: usize, flag: u8| flags.update(k, |f| *f |= flag);
    for (i, &d) in decoded.iter().enumerate() {
        if d.class.ends_block() {
            mark(&mut flags, i + 1, LEADER);
        }
        if matches!(d.class, Class::Jump | Class::Branch | Class::Call)
            && let Some(target) = d.target()
            && let Some(k) = boundary(decoded, target)
        {
            mark(&mut flags, k, if d.class == Class::Call { LEADER | ENTRY } else { LEADER });
        }
        if let Some(end) = prologue_at(decoded, i) {
            prologue_end.update(i, |e| *e = end as u64);
            mark(&mut flags, i, LEADER | ENTRY);
        }
    }
    // Fill after the end of a block opens a block of its own, and the first
    // instruction after it opens a function.
    let mut i = 0;
    while i < n {
        let leads = flags.get(i).is_some_and(|f| f & LEADER != 0);
        if decoded[i].fill && (i == 0 || decoded[i - 1].class.ends_block() || leads) {
            let mut k = i;
            while k < n && decoded[k].fill {
                k += 1;
            }
            if k < n && k > i {
                mark(&mut flags, i, LEADER);
                mark(&mut flags, k, LEADER | ENTRY);
            }
            i = k.max(i + 1);
        } else {
            i += 1;
        }
    }
    let flags = flags.finish()?;
    let prologue_end = prologue_end.finish()?;
    let (mut blocks, mut functions) = (0usize, 0usize);
    walk_blocks(decoded, &flags, |_, _| blocks += 1, |_, _| functions += 1);
    let mut block_units: UnitsWriter<CodeFold> = UnitsWriter::new(blocks, place)?;
    let mut function_units: UnitsWriter<CodeFold> = UnitsWriter::new(functions, place)?;
    walk_blocks(
        decoded,
        &flags,
        |unit, fold| {
            block_units.push(unit, fold);
        },
        |unit, fold| {
            function_units.push(unit, fold);
        },
    );
    let prologues = prologue_end.iter().filter(|&&end| end != NO_PROLOGUE).count();
    let mut prologue_units: UnitsWriter<CodeFold> = UnitsWriter::new(prologues, place)?;
    for (i, &end) in prologue_end.iter().enumerate().filter(|&(_, &end)| end != NO_PROLOGUE) {
        let end = end as usize;
        let mut fold = CodeFold::default();
        for &d in &decoded[i..end] {
            fold.add(d);
        }
        prologue_units.push(SuperToken { start: decoded[i].at as usize, end: decoded[end - 1].end(), depth: 0, role: Role::Prologue }, fold);
    }
    let (block_units, block_folds) = block_units.finish()?;
    let (function_units, function_folds) = function_units.finish()?;
    let (prologue_units, prologue_folds) = prologue_units.finish()?;
    let functions = Layer::new("functions", function_units, Folds::Code(function_folds));
    let prologues = Layer::new("prologues", prologue_units, Folds::Code(prologue_folds));
    Ok((block_units, block_folds, functions, prologues))
}

/// Every instruction of `bytes` under `layout` as [`CodeLayout::decode_all`]
/// decodes it, kept as its [`Decoded`] record in a store made at their count
/// and placed by `place`. The bytes are decoded twice: once to count the
/// instructions, then to write them.
///
/// # Errors
///
/// `TREX_SPILL` holds a value it does not take, or a store could not be made
/// or written.
fn decoded_in(bytes: &[u8], layout: CodeLayout, place: &Placement) -> Result<Store<Decoded>, SpillError> {
    let walk = |each: &mut dyn FnMut(Decoded)| {
        let mut at = 0;
        while at < bytes.len() {
            let instr = layout.decode(bytes, at);
            let len = usize::from(instr.len).clamp(1, bytes.len() - at);
            each(Decoded::of(at, Instr { len: len as u8, ..instr }));
            at += len;
        }
    };
    let mut count = 0usize;
    walk(&mut |_| count += 1);
    let mut out: Writer<Decoded> = Writer::placed(count, place)?;
    walk(&mut |d| {
        out.push(d);
    });
    out.finish()
}

/// The cut over `bytes` under `layout`: one token an instruction, the blocks
/// as supertokens with their folds, the functions and the prologues as
/// layers.
///
/// # Errors
///
/// `TREX_SPILL` holding a value it does not take, as [`ReadError::Invalid`];
/// a store the system would not make or write, as [`ReadError::Refused`].
pub fn cut_as(bytes: &[u8], layout: CodeLayout) -> Result<Cutting, ReadError> {
    Ok(cut_with(bytes, layout, &Placement::Measured)?)
}

/// [`cut_as`], with `place` deciding where each structure is kept.
///
/// # Errors
///
/// What [`cut_as`] reports.
pub(crate) fn cut_with(bytes: &[u8], layout: CodeLayout, place: &Placement) -> Result<Cutting, SpillError> {
    let decoded = decoded_in(bytes, layout, place)?;
    let mut tokens: Writer<Token> = Writer::placed(decoded.len(), place)?;
    for d in decoded.iter() {
        tokens.push(Token::new(TokenKind::Instruction(d.class), d.at as usize, d.end()));
    }
    let (blocks, folds, functions, prologues) = units(&decoded, place)?;
    Ok(Cutting {
        tokens: crate::repeats::Grammar::flat(tokens.finish()?),
        supertokens: blocks,
        folds: Folds::Code(folds),
        layers: vec![functions, prologues],
        layout: Some(Layout::Instructions(layout)),
        axes: None,
        notes: Vec::new(),
    })
}

/// The instructions cut as a lens: the layout from the reading's fields, else
/// from the measured code detector, with the lens body's keys applied over
/// either.
///
/// # Errors
///
/// No layout: the fields name no architecture, the bytes do not read as code
/// of a modelled architecture, and the body gives none; or a body that does
/// not read; or what [`cut_as`] refuses.
pub fn cut(input: &CutInput) -> Result<Cutting, ReadError> {
    let base = CodeLayout::from_fields(input.fields)?.or_else(|| CodeLayout::detected(input.bytes));
    let layout = if input.params.is_empty() {
        match base {
            Some(layout) => layout,
            None => {
                return Err("instructions: the fields name no architecture and the bytes do not read as code of x86-64, x86 or arm64; name one with instructions{arch=x86-64}".into());
            }
        }
    } else {
        CodeLayout::with_params(base, input.params)?
    };
    cut_as(input.bytes, layout)
}

/// The echo keys of `tokens` over `bytes`: each instruction's shape.
#[must_use]
pub fn shape_keys(bytes: &[u8], tokens: &[Token], layout: CodeLayout) -> Vec<u64> {
    tokens.iter().map(|t| layout.decode(bytes, t.start()).shape).collect()
}

/// A number in hex with its sign, `0x10`, `-0x8`, and with `plus` a `+` on a
/// positive one, as an offset is written.
fn hex(v: i64, plus: bool) -> String {
    match (v < 0, plus) {
        (true, _) => format!("-{:#x}", v.unsigned_abs()),
        (false, true) => format!("+{v:#x}"),
        (false, false) => format!("{v:#x}"),
    }
}

/// The listing text of an instruction: the mnemonic, or the class and the
/// opcode where the maps name none, with its immediate, its displacement and
/// its target where it has them.
#[must_use]
pub fn shown(instr: Instr) -> String {
    let mut out = instr.mnemonic.unwrap_or(instr.class.name()).to_string();
    if instr.mnemonic.is_none() && instr.class != Class::Invalid {
        out.push_str(&format!(" opcode={:#x}", instr.opcode));
    }
    match (instr.target, instr.imm) {
        (Some(target), Some(rel)) if instr.class != Class::Mov => {
            out.push_str(&format!(" rel={} -> {}", hex(rel, true), hex(target, false)));
        }
        (Some(target), _) => out.push_str(&format!(" -> {}", hex(target, false))),
        (None, Some(imm)) => out.push_str(&format!(" imm={}", hex(imm, false))),
        (None, None) => {}
    }
    if let Some(disp) = instr.disp {
        out.push_str(&format!(" disp={}", hex(disp, true)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::supertoken::UnitFold;

    #[test]
    fn classes_round_trip_through_their_codes_and_names() {
        for (k, class) in Class::ALL.iter().enumerate() {
            assert_eq!(usize::from(class.code()), k);
            assert_eq!(Class::from_code(class.code()), Some(*class));
            assert_eq!(Class::parse(class.name()), Some(*class));
        }
        assert_eq!(Class::from_code(15), None);
        assert!(Class::Ret.ends_block() && Class::Syscall.ends_block() && !Class::Call.ends_block());
    }

    fn params(s: &str) -> Vec<(String, String)> {
        s.split(',')
            .filter(|p| !p.is_empty())
            .map(|p| p.split_once('=').map_or((p.to_string(), String::new()), |(k, v)| (k.to_string(), v.to_string())))
            .collect()
    }

    #[test]
    fn a_layout_comes_from_fields_a_body_or_nowhere() {
        let fields = vec![Field::text("architecture", "x86-64"), Field::int("bits", 64u64)];
        assert_eq!(CodeLayout::from_fields(&fields).expect("reads"), Some(CodeLayout { arch: Arch::X86, bits: 64 }));
        assert_eq!(
            CodeLayout::from_fields(&[Field::text("architecture", "arm64")]).expect("reads"),
            Some(CodeLayout { arch: Arch::Arm64, bits: 64 })
        );
        assert_eq!(CodeLayout::from_fields(&[Field::text("architecture", "x86")]).expect("reads").map(CodeLayout::name), Some("x86"));
        assert_eq!(
            CodeLayout::from_fields(&[Field::text("architecture", "x86"), Field::int("bits", 16u64)]).expect("reads").map(CodeLayout::name),
            Some("x86-16")
        );
        assert_eq!(CodeLayout::from_fields(&[Field::int("width", 3u64)]).expect("reads"), None);
        assert!(CodeLayout::from_fields(&[Field::text("architecture", "jvm")]).expect_err("refused").contains("jvm"));
        assert!(
            CodeLayout::from_fields(&[Field::text("architecture", "x86"), Field::int("bits", 8u64)]).expect_err("refused").contains("x86 at 8")
        );
        assert_eq!(CodeLayout::with_params(None, &params("arch=x86,bits=16")).expect("reads").name(), "x86-16");
        assert_eq!(CodeLayout::with_params(None, &params("arch=amd64")).expect("reads").bits, 64);
        assert_eq!(CodeLayout::with_params(Some(CodeLayout { arch: Arch::X86, bits: 64 }), &params("bits=32")).expect("reads").name(), "x86");
        assert!(CodeLayout::with_params(None, &params("bits=32")).expect_err("no architecture").contains("name the architecture"));
        assert!(CodeLayout::with_params(None, &params("arch=mips")).expect_err("unknown").contains("mips"));
        assert!(CodeLayout::with_params(None, &params("arch=x86,depth=3")).expect_err("unknown key").contains("depth"));
        assert!(CodeLayout::with_params(None, &params("arch=arm64,bits=32")).expect_err("no mode").contains("arm64 at 64"));
        let shown: Vec<String> = CodeLayout { arch: Arch::Arm64, bits: 64 }.fields().iter().map(Field::shown).collect();
        assert_eq!(shown, ["architecture=arm64", "bits=64"]);
    }

    #[test]
    fn the_shape_zeroes_the_ranges_it_is_given() {
        assert_eq!(shape_of(&[0xE8, 1, 2, 3, 4], &[(1, 5)]), shape_of(&[0xE8, 9, 9, 9, 9], &[(1, 5)]));
        assert_ne!(shape_of(&[0xE8, 1, 2, 3, 4], &[(1, 5)]), shape_of(&[0xE9, 1, 2, 3, 4], &[(1, 5)]));
        assert_ne!(shape_of(&[0xE8, 1, 2, 3, 4], &[]), shape_of(&[0xE8, 9, 9, 9, 9], &[]));
    }

    /// x86-64 code with two functions: a frame-pointer prologue, a call to
    /// the second, a conditional branch, int3 fill, and a leaf that returns.
    fn two_functions() -> Vec<u8> {
        let mut code = vec![
            0x55, // push rbp
            0x48, 0x89, 0xE5, // mov rbp, rsp
            0x48, 0x83, 0xEC, 0x20, // sub rsp, 0x20
            0xE8, 0x0B, 0x00, 0x00, 0x00, // call +0x0B -> 0x18
            0x85, 0xC0, // test eax, eax
            0x74, 0x02, // je +2 -> 0x13
            0x31, 0xC0, // xor eax, eax
            0xC9, // leave      (0x13)
            0xC3, // ret        (0x14)
            0xCC, 0xCC, 0xCC, // int3 fill (0x15..0x18)
        ];
        assert_eq!(code.len(), 0x18);
        code.extend_from_slice(&[0xB8, 0x01, 0x00, 0x00, 0x00, 0xC3]); // mov eax, 1; ret
        code
    }

    /// The cut made in the spill folder is the cut made in memory: the
    /// instructions, the blocks with their folds, and the functions and the
    /// prologues.
    #[test]
    fn the_cut_in_the_spill_folder_is_the_cut_in_memory() {
        let owned = two_functions();
        let code: &[u8] = &owned;
        let layout = CodeLayout { arch: Arch::X86, bits: 64 };
        let folder = std::env::temp_dir().join(format!("trex-instructions-cut-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let spilled = cut_with(code, layout, &Placement::Spill(folder.clone())).expect("cuts spilled");
        let in_memory = cut_with(code, layout, &Placement::Measured).expect("cuts in memory");
        assert!(spilled.tokens.is_spilled() && spilled.supertokens.is_spilled(), "the instructions and the blocks are spilled");
        assert_eq!(spilled.tokens.as_flat(), in_memory.tokens.as_flat());
        assert_eq!(spilled.supertokens, in_memory.supertokens);
        for (a, b) in spilled.layers.iter().zip(&in_memory.layers) {
            assert_eq!((&a.name, &a.units), (&b.name, &b.units));
        }
        let folds = |cut: &Cutting| -> Vec<String> {
            std::iter::once((&cut.folds, cut.supertokens.len()))
                .chain(cut.layers.iter().map(|layer| (&layer.folds, layer.units.len())))
                .flat_map(|(folds, len)| (0..len).map(move |k| format!("{:?}", folds.get(k, code))))
                .collect()
        };
        assert_eq!(folds(&spilled), folds(&in_memory));
        drop((spilled, in_memory));
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn blocks_functions_and_prologues_are_laid_over_x86_64_code() {
        let code = two_functions();
        let layout = CodeLayout { arch: Arch::X86, bits: 64 };
        let cutting = cut_as(&code, layout).expect("cuts");
        let kinds: Vec<&str> = cutting.flat_tokens().iter().map(|t| t.kind.name()).collect();
        assert_eq!(kinds, vec!["instruction"; 14]);
        let classes: Vec<Class> = cutting
            .flat_tokens()
            .iter()
            .map(|t| match t.kind {
                TokenKind::Instruction(c) => c,
                _ => panic!("an instruction"),
            })
            .collect();
        assert_eq!(
            classes,
            [
                Class::Stack,
                Class::Mov,
                Class::Arith,
                Class::Call,
                Class::Compare,
                Class::Branch,
                Class::Logic,
                Class::Stack,
                Class::Ret,
                Class::System,
                Class::System,
                Class::System,
                Class::Mov,
                Class::Ret
            ]
        );
        let blocks: Vec<(usize, usize, Role)> = cutting.supertokens.iter().map(|s| (s.start, s.end, s.role)).collect();
        // The first block runs to the branch; the branch's target 0x13 opens
        // the next; the fill is a pad; the leaf is an entry, a call target,
        // whose one block both opens its function and returns.
        assert_eq!(
            blocks,
            [
                (0, 0x11, Role::Entry),
                (0x11, 0x13, Role::Body),
                (0x13, 0x15, Role::Exit),
                (0x15, 0x18, Role::Pad),
                (0x18, 0x1E, Role::Entry)
            ]
        );
        let folds: Vec<CodeFold> = cutting
            .folds
            .iter(&code)
            .map(|f| match f {
                UnitFold::Code(c) => *c,
                _ => panic!("a code fold"),
            })
            .collect();
        assert_eq!(folds[0], CodeFold { len: 6, bytes: 0x11, calls: 1, branches: 1, frame: 8 + 0x20 });
        assert_eq!(folds[4], CodeFold { len: 2, bytes: 6, calls: 0, branches: 0, frame: 0 });
        assert_eq!(cutting.layers.len(), 2);
        let functions: Vec<(usize, usize)> = cutting.layers[0].units.iter().map(|s| (s.start, s.end)).collect();
        assert_eq!(functions, [(0, 0x15), (0x18, 0x1E)]);
        assert_eq!(cutting.layers[0].folds.get(0, &code), Some(UnitFold::Code(&CodeFold { len: 9, bytes: 0x15, calls: 1, branches: 1, frame: 0x28 })));
        let prologues: Vec<(usize, usize)> = cutting.layers[1].units.iter().map(|s| (s.start, s.end)).collect();
        assert_eq!(prologues, [(0, 8)], "push, mov and the sub rsp");
        assert_eq!(cutting.layers[1].units[0].role, Role::Prologue);
        assert_eq!(cutting.layout, Some(Layout::Instructions(layout)));
        let keys = shape_keys(&code, cutting.flat_tokens(), layout);
        assert_eq!(keys.len(), 14);
        assert_eq!(keys[9], keys[10], "two int3 share a shape");
        assert_ne!(keys[0], keys[1]);
    }

    #[test]
    fn listing_text_names_the_mnemonic_and_its_numbers() {
        let layout = CodeLayout { arch: Arch::X86, bits: 64 };
        let code = two_functions();
        assert_eq!(shown(layout.decode(&code, 0)), "push");
        assert_eq!(shown(layout.decode(&code, 4)), "sub imm=0x20");
        assert_eq!(shown(layout.decode(&code, 8)), "call rel=+0xb -> 0x18");
        assert_eq!(shown(layout.decode(&code, 0x0F)), "je rel=+0x2 -> 0x13");
        assert_eq!(shown(layout.decode(&[0x48, 0x8B, 0x45, 0xF8], 0)), "mov disp=-0x8");
        assert_eq!(shown(layout.decode(&[0xC5, 0xF8, 0x77], 0)), "vzeroupper");
        assert_eq!(shown(layout.decode(&[0xC4, 0xE2, 0x79, 0x18, 0x06], 0)), "vector opcode=0xf3818");
        assert_eq!(shown(layout.decode(&[0x06], 0)), "db");
        let arm = CodeLayout { arch: Arch::Arm64, bits: 64 };
        assert_eq!(shown(arm.decode_token(&0x9400_0010u32.to_le_bytes(), 0x100)), "bl rel=+0x40 -> 0x140");
        assert_eq!(shown(arm.decode(&0xA9BF_7BFDu32.to_le_bytes(), 0)), "stp disp=-0x10");
        assert_eq!(shown(arm.decode_token(&0x9000_0000u32.to_le_bytes(), 0x1234)), "adrp -> 0x1000");
        assert_eq!(shown(arm.decode_token(&0x97FF_FFFFu32.to_le_bytes(), 0x100)), "bl rel=-0x4 -> 0xfc");
    }

    #[test]
    fn patterns_read_instructions_their_fields_blocks_functions_and_prologues() {
        let code = two_functions();
        let reading = crate::lens::read(&code, &crate::lens::parse("instructions{arch=x86-64}").expect("parses")).expect("reads");
        assert_eq!(reading.path, ["instructions"]);
        let count = |p: &str| crate::engine::scan_reading(&crate::parse(p).expect("parses"), &reading).expect("scans").len();
        assert_eq!(count(r"\{instruction}"), 14);
        assert_eq!(count(r"\{call}"), 1);
        assert_eq!(count(r"\{ret}"), 2);
        assert_eq!(count(r"\{stack}"), 2, "the push and the leave");
        assert_eq!(count(r"\{instruction}{mnemonic=sub}"), 1);
        assert_eq!(count(r"\{instruction}{mnemonic!=int3}"), 11);
        assert_eq!(count(r"\{instruction}{imm=0x20}"), 1);
        assert_eq!(count(r"\{instruction}{imm=32}"), 1);
        assert_eq!(count(r"\{instruction}{opcode=0xE8}"), 1);
        assert_eq!(count(r"\{instruction}{target=0x18}"), 1);
        assert_eq!(count(r"\{instruction}{target=0x13}"), 1, "the branch lands at the leave");
        assert_eq!(count(r"\{instruction}{len>=5}"), 2, "the call and mov eax, 1");
        assert_eq!(count(r"\{instruction}{rex=1}"), 2);
        assert_eq!(count(r"\{instruction}{size=64}"), 8);
        assert_eq!(count(r"\{instruction}{size=32}"), 6);
        assert_eq!(count(r"@super:entry \{instruction}"), 8, "the first block's six and the leaf's two");
        assert_eq!(count(r"@super:exit \{instruction}"), 2);
        assert_eq!(count(r"@super:body \{instruction}"), 1, "the xor between the branch and its target");
        assert_eq!(count(r"@super:pad \{instruction}"), 3);
        assert_eq!(count(r"@super:function{calls>=1} \{instruction}"), 9);
        assert_eq!(count(r"@super:function{calls=0} \{instruction}"), 2);
        assert_eq!(count(r"@super:function{frame>=32,branches=1,bytes=21} \{instruction}"), 9);
        assert_eq!(count(r"@super:prologue \{instruction}"), 3);
        assert_eq!(count(r"@super:prologue{len=3,frame=40} \{instruction}"), 3);
        assert_eq!(count(r"@super:entry{len=2} \{instruction}"), 2);
        assert_eq!(count(r"@super \{instruction}"), 5, "a block, a function or the prologue opens at five instructions");
        assert_eq!(count(r"\M{>=5}"), 1, "sub rsp, 0x20 carries a six-bit number");
        assert_eq!(count(r"\M{<=0}"), 10, "ten carry no immediate and no displacement");
        assert_eq!(count(r"\M{>=1}"), 4, "the sub, the call, the branch and mov eax, 1");
        // A pattern reading another stream is refused naming this one, and a
        // body on a code role takes no units.
        let sound = crate::lens::read(&code, &crate::lens::parse("samples{bits=8,channels=1}").expect("parses")).expect("reads");
        let p = crate::parse(r"\{instruction}{len>1}").expect("parses");
        assert!(crate::engine::scan_reading(&p, &sound).expect_err("no code").contains("is for machine code, and the input was read as sound"));
        let p = crate::parse(r"@row \{pixel}").expect("parses");
        assert!(crate::engine::scan_reading(&p, &reading).expect_err("no image").contains("is for a picture, and the input was read as machine code"));
        let p = crate::parse(r"@frame \{sample}").expect("parses");
        assert!(crate::engine::scan_reading(&p, &reading).expect_err("no stream").contains("is for sound, and the input was read as machine code"));
        let refused = crate::parse(r"@super:function{len>1s}").expect_err("no units");
        assert!(refused.msg.contains("takes no units"), "{refused:?}");
        assert!(crate::parse(r"@super:function{period>1}").expect_err("no such field").msg.contains("no field `period`"));
        assert!(crate::parse(r"\{instruction}{opcode=0xZZ}").expect_err("no hex").msg.contains("not a hex number"));
        assert!(crate::parse(r"\{instruction}{color=#ff0000}").is_err());
    }

    fn corpus_dir() -> std::path::PathBuf {
        match std::env::var_os("TREX_CORPUS") {
            Some(dir) => std::path::PathBuf::from(dir),
            None => std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"),
        }
    }

    /// The file at `path` under the corpus source `source`, whose directory
    /// tools/corpus.tsv names in its `#dir` lines.
    fn corpus_file(source: &str, path: &str) -> Vec<u8> {
        let dir = include_str!("../tools/corpus.tsv")
            .lines()
            .filter_map(|line| line.strip_prefix("#dir\t"))
            .find_map(|rest| rest.split_once('\t').filter(|(name, _)| *name == source).map(|(_, dir)| dir))
            .expect("the manifest names the source's directory");
        let file = corpus_dir().join(dir).join(path);
        std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", file.display()))
    }

    /// What a code section decodes to: how many instructions, how many of
    /// them are no instruction, how many branches aimed inside the section
    /// and how many of those land on an instruction, and the units the cut
    /// laid over it.
    struct Measured {
        instructions: usize,
        invalid: usize,
        aimed: usize,
        landed: usize,
        blocks: usize,
        functions: usize,
        prologues: usize,
        calls: usize,
    }

    /// The instructions are read from the cut's own records of them, placed
    /// as the cut places them, and let go before the cut is made, so the test
    /// holds what the cut holds and no more.
    fn measure(bytes: &[u8], layout: CodeLayout) -> Measured {
        let decoded = decoded_in(bytes, layout, &Placement::Measured).expect("decodes");
        let (mut aimed, mut landed) = (0, 0);
        for d in decoded.iter() {
            if matches!(d.class, Class::Jump | Class::Branch | Class::Call)
                && let Some(target) = d.target()
                && target >= 0
                && (target as usize) < bytes.len()
            {
                aimed += 1;
                if boundary(&decoded, target).is_some() {
                    landed += 1;
                }
            }
        }
        let instructions = decoded.len();
        let invalid = decoded.iter().filter(|d| d.class == Class::Invalid).count();
        let calls = decoded.iter().filter(|d| d.class == Class::Call).count();
        drop(decoded);
        let cutting = cut_as(bytes, layout).expect("cuts");
        Measured {
            instructions,
            invalid,
            aimed,
            landed,
            blocks: cutting.supertokens.len(),
            functions: cutting.layers[0].units.len(),
            prologues: cutting.layers[1].units.len(),
            calls,
        }
    }

    /// The code section of an executable: the largest member its header
    /// marks executable, under the layout the member's fields give.
    fn code_section(executable: &[u8]) -> (Vec<u8>, CodeLayout) {
        let opened = crate::archive::open(executable).expect("an executable opens").expect("its headers read");
        let member = opened
            .members
            .iter()
            .filter(|m| m.fields.iter().any(|f| f.name == "executable"))
            .max_by_key(|m| m.bytes.len())
            .expect("a code section");
        let layout =
            CodeLayout::from_fields(&member.fields).expect("the header names an architecture the cut decodes").expect("an architecture");
        (member.bytes.to_vec(), layout)
    }

    fn report(name: &str, layout: CodeLayout, bytes: usize, d: &Measured) {
        eprintln!(
            "{name} {}: {bytes} bytes, {} instructions, {} invalid, {} of {} branches land, {} blocks, {} functions, {} prologues, {} calls",
            layout.name(),
            d.instructions,
            d.invalid,
            d.landed,
            d.aimed,
            d.blocks,
            d.functions,
            d.prologues,
            d.calls
        );
    }

    #[test]
    fn the_test_binary_s_own_code_decodes_whole() {
        let exe = std::fs::read(std::env::current_exe().expect("the test binary has a path")).expect("the test binary reads");
        let (text, layout) = code_section(&exe);
        let d = measure(&text, layout);
        report("the test binary", layout, text.len(), &d);
        assert!(text.len() > 1 << 20, "{} bytes of code", text.len());
        assert!(d.instructions > 100_000);
        assert!(d.invalid * 1000 < d.instructions, "{} of {} instructions decode as none", d.invalid, d.instructions);
        assert!(d.landed * 100 >= d.aimed * 99, "{} of {} branches land on an instruction", d.landed, d.aimed);
        assert!(d.functions > 1000 && d.calls > 10_000 && d.blocks > d.functions, "{} functions, {} calls, {} blocks", d.functions, d.calls, d.blocks);
    }

    #[test]
    fn ripgrep_s_three_architectures_decode_from_the_corpus_tarballs() {
        let root = corpus_dir();
        assert!(
            root.is_dir(),
            "{} is absent: run `python tools/fetch_corpus.py` to fetch the corpus, or name its directory in TREX_CORPUS",
            root.display()
        );
        // The tarballs are pinned, so what each decodes to is a fixed number:
        // the instructions, the branches aimed inside the section, every one
        // of which lands on an instruction, the blocks, the functions, the
        // prologues and the calls. Not one byte of the three decodes as no
        // instruction.
        for (source, file, want, bytes, counts) in [
            (
                "rg-arm64",
                "ripgrep-14.1.1-aarch64-unknown-linux-gnu.tar.gz",
                "arm64",
                3_009_976,
                [752_494, 155_122, 153_013, 5_788, 505, 48_488],
            ),
            (
                "rg-x86-64",
                "ripgrep-14.1.1-x86_64-unknown-linux-musl.tar.gz",
                "x86-64",
                4_176_114,
                [981_080, 157_093, 194_416, 17_819, 1_734, 57_184],
            ),
            ("rg-x86", "ripgrep-14.1.1-i686-unknown-linux-gnu.tar.gz", "x86", 3_535_252, [1_018_668, 161_968, 174_391, 18_872, 1_027, 55_731]),
        ] {
            let tarball = corpus_file(source, file);
            let tar = crate::archive::open(&tarball).expect("a gzip tar opens").expect("it reads");
            let rg = tar.members.iter().find(|m| m.path.ends_with("/rg")).expect("the rg member");
            let (text, layout) = code_section(&rg.bytes);
            assert_eq!(layout.name(), want, "{source}");
            assert_eq!(text.len(), bytes, "{source}");
            let d = measure(&text, layout);
            report(source, layout, text.len(), &d);
            assert_eq!(d.invalid, 0, "{source}: every byte is an instruction's");
            assert_eq!(d.landed, d.aimed, "{source}: every branch aimed inside the section lands on an instruction");
            assert_eq!(
                [d.instructions, d.aimed, d.blocks, d.functions, d.prologues, d.calls],
                counts,
                "{source}: instructions, branches, blocks, functions, prologues, calls"
            );
        }
    }

    #[test]
    fn a_code_section_reads_through_detection_with_its_header_s_architecture() {
        let root = corpus_dir();
        assert!(
            root.is_dir(),
            "{} is absent: run `python tools/fetch_corpus.py` to fetch the corpus, or name its directory in TREX_CORPUS",
            root.display()
        );
        let detect = crate::lens::parse("detect").expect("parses");
        let shapes = crate::ShapeSet::new();
        let section = |file: &str| {
            let macho = corpus_file("file-type", file);
            let opened = crate::archive::open(&macho).expect("opens").expect("reads");
            opened.members.iter().find(|m| m.path == "__TEXT/__text").expect("__text").clone()
        };
        // Twenty bytes of arm64: five instructions, read as code by the
        // header's word, which the measured detector could never give them.
        let text = section("fixture/fixture-arm64.macho");
        let reading = crate::lens::read_member(&text.bytes, &detect, &shapes, &text.fields).expect("reads");
        assert_eq!(reading.path, ["instructions"]);
        assert_eq!(reading.instructions().map(CodeLayout::name), Some("arm64"));
        assert_eq!(reading.tokens.len(), 5);
        let layout = reading.instructions().expect("a layout");
        let listed: Vec<String> = reading.flat_tokens().iter().map(|t| shown(layout.decode(&reading.bytes, t.start()))).collect();
        // A main that returns zero: a frame of sixteen bytes, a zero stored
        // in it, the frame given back, the return.
        assert_eq!(listed, ["sub imm=0x10", "movz imm=0x0", "str disp=+0xc", "add imm=0x10", "ret"], "{listed:?}");
        assert_eq!(reading.supertokens.len(), 1, "one block, ending in the return");
        assert_eq!(reading.supertokens[0].role, Role::Entry);
        assert_eq!(reading.layers[0].units.len(), 1, "one function");
        assert_eq!(reading.layers[0].folds.get(0, &reading.bytes), Some(UnitFold::Code(&CodeFold { len: 5, bytes: 20, calls: 0, branches: 0, frame: 16 })));
        assert_eq!(reading.layers[1].units.len(), 0, "no frame-pointer prologue in a leaf");
        // The 650-byte x86-64 section the same way; without the header's
        // fields the same bytes are no code to detection, being under the
        // measured detector's floor.
        let text = section("fixture/fixture-x86_64.macho");
        let reading = crate::lens::read_member(&text.bytes, &detect, &shapes, &text.fields).expect("reads");
        assert_eq!(reading.path, ["instructions"]);
        assert_eq!(reading.instructions().map(CodeLayout::name), Some("x86-64"));
        assert!(reading.tokens.len() > 100, "{} instructions", reading.tokens.len());
        let plain = crate::lens::read(&text.bytes, &detect).expect("reads");
        assert_eq!(plain.path, ["standard"]);
    }
}

//! The sections of an executable, each a member for the file walk: a PE's by
//! its section table, an ELF's by its section headers, or by its program
//! segments where the sections are stripped, and a Mach-O's by the segments
//! and sections of its load commands, each architecture of a universal
//! binary a member of its own under the CPU's name.

use crate::archive::{Member, Opened, RunOf};
use crate::detect::Field;
use crate::spill::Bytes;

/// The fields a member carries: the executable's `header` fields, and
/// `executable` where the section holds code.
fn member_fields(header: &[Field], code: bool) -> Vec<Field> {
    let mut fields = header.to_vec();
    if code {
        fields.push(Field::flag("executable", true));
    }
    fields
}

fn u16_at(b: &[u8], at: usize, little: bool) -> Option<u16> {
    let bytes = *b.get(at..)?.first_chunk::<2>()?;
    Some(if little { u16::from_le_bytes(bytes) } else { u16::from_be_bytes(bytes) })
}

fn u32_at(b: &[u8], at: usize, little: bool) -> Option<u32> {
    let bytes = *b.get(at..)?.first_chunk::<4>()?;
    Some(if little { u32::from_le_bytes(bytes) } else { u32::from_be_bytes(bytes) })
}

fn u64_at(b: &[u8], at: usize, little: bool) -> Option<u64> {
    let bytes = *b.get(at..)?.first_chunk::<8>()?;
    Some(if little { u64::from_le_bytes(bytes) } else { u64::from_be_bytes(bytes) })
}

/// The text of a NUL-padded name field.
fn name_of(field: &[u8]) -> String {
    let end = field.iter().position(|&c| c == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

/// Whether `head`, the first bytes of a file, opens an executable the walk
/// reads as its sections: a Windows executable, an ELF, a Mach-O, or a
/// universal binary, whose count is under 45 where a Java class file's
/// version is 45 or more.
#[must_use]
pub fn is_executable(head: &[u8]) -> bool {
    head.starts_with(b"MZ")
        || head.starts_with(b"\x7FELF")
        || matches!(head.first_chunk::<4>(), Some([0xFE, 0xED, 0xFA, 0xCE | 0xCF] | [0xCE | 0xCF, 0xFA, 0xED, 0xFE]))
        || (head.starts_with(&[0xCA, 0xFE, 0xBA, 0xBE]) && u32_at(head, 4, false).is_some_and(|n| (1..45).contains(&n)))
}

/// The bytes of a member, the `size` from `offset` of `b`, as `run` gives
/// them, or an error naming it where the input cuts them short.
fn slice(b: &[u8], run: RunOf<'_>, path: &str, offset: usize, size: usize) -> Result<Bytes, String> {
    match offset.checked_add(size) {
        Some(end) if end <= b.len() => run(offset..end).map_err(|why| format!("{path}: {why}")),
        Some(_) | None => Err(format!("{path}: {size} bytes at {offset}, past the input's {} bytes", b.len())),
    }
}

/// The sections of the Windows executable `b`, by its section table.
fn pe(b: &[u8], run: RunOf<'_>) -> Result<Opened, String> {
    let coff = u32_at(b, 0x3C, true).ok_or("a DOS header cut short")? as usize + 4;
    if b.get(coff - 4..coff) != Some(&b"PE\0\0"[..]) {
        return Err(format!("no PE header at {}", coff - 4));
    }
    let count = usize::from(u16_at(b, coff + 2, true).ok_or("a COFF header cut short")?);
    let table = coff + 20 + usize::from(u16_at(b, coff + 16, true).ok_or("a COFF header cut short")?);
    let machine = u16_at(b, coff, true).ok_or("a COFF header cut short")?;
    let mut header = vec![Field::text("architecture", crate::detect::pe_machine(machine))];
    match u16_at(b, coff + 20, true) {
        Some(0x10B) => header.push(Field::int("bits", 32u8)),
        Some(0x20B) => header.push(Field::int("bits", 64u8)),
        _ => {}
    }
    header.push(Field::text("byte_order", "little"));
    let mut opened = Opened { kind: "pe", ..Opened::default() };
    for k in 0..count {
        let at = table + 40 * k;
        let (Some(name), Some(size), Some(offset), Some(characteristics)) =
            (b.get(at..at + 8), u32_at(b, at + 16, true), u32_at(b, at + 20, true), u32_at(b, at + 36, true))
        else {
            return Err(format!("a section table cut short at {at}"));
        };
        if size == 0 {
            continue;
        }
        let path = name_of(name);
        // IMAGE_SCN_CNT_CODE or IMAGE_SCN_MEM_EXECUTE marks a code section.
        let code = characteristics & 0x2000_0020 != 0;
        match slice(b, run, &path, offset as usize, size as usize) {
            Ok(bytes) => opened.members.push(Member { path, bytes, fields: member_fields(&header, code) }),
            Err(e) => opened.errors.push(e),
        }
    }
    Ok(opened)
}

/// The sections of the ELF `b`, named from its string table; its loaded
/// segments where it has no sections.
fn elf(b: &[u8], run: RunOf<'_>) -> Result<Opened, String> {
    let (Some(&class), Some(&data)) = (b.get(4), b.get(5)) else {
        return Err("an ELF identification cut short".to_string());
    };
    let (wide, little) = (class == 2, data == 1);
    let half = |at| u16_at(b, at, little).map(usize::from);
    let word = |at| if wide { u64_at(b, at, little) } else { u32_at(b, at, little).map(u64::from) };
    let cut = || "an ELF header cut short".to_string();
    let machine = u16_at(b, 18, little).ok_or_else(cut)?;
    let carried = vec![
        Field::text("architecture", crate::detect::elf_machine(machine, class)),
        Field::int("bits", if wide { 64u8 } else { 32 }),
        Field::text("byte_order", if little { "little" } else { "big" }),
    ];
    let mut opened = Opened { kind: "elf", ..Opened::default() };
    let (shoff, shentsize, shnum, shstrndx) = if wide {
        (word(0x28).ok_or_else(cut)?, half(0x3A).ok_or_else(cut)?, half(0x3C).ok_or_else(cut)?, half(0x3E).ok_or_else(cut)?)
    } else {
        (word(0x20).ok_or_else(cut)?, half(0x2E).ok_or_else(cut)?, half(0x30).ok_or_else(cut)?, half(0x32).ok_or_else(cut)?)
    };
    // Sections where the whole table is in the input; the loaded segments
    // otherwise, as for a file whose sections were stripped or cut away.
    let table_in = (shoff as usize).checked_add(shentsize * shnum).is_some_and(|end| end <= b.len());
    if shnum > 0 && shentsize > 0 && table_in {
        let header = |k: usize| shoff as usize + shentsize * k;
        let field = |k: usize, at32: usize, at64: usize| word(header(k) + if wide { at64 } else { at32 });
        let strings = {
            let at = header(shstrndx);
            match (field(shstrndx, 16, 24), field(shstrndx, 20, 32)) {
                (Some(offset), Some(size)) => b.get(offset as usize..(offset + size) as usize).unwrap_or(&[]),
                _ => return Err(format!("a section header cut short at {at}")),
            }
        };
        for k in 0..shnum {
            let at = header(k);
            let (Some(name), Some(kind), Some(flags), Some(offset), Some(size)) =
                (u32_at(b, at, little), u32_at(b, at + 4, little), field(k, 8, 8), field(k, 16, 24), field(k, 20, 32))
            else {
                return Err(format!("a section header cut short at {at}"));
            };
            // The null section and a section of no file bytes, .bss among them.
            if matches!(kind, 0 | 8) || size == 0 {
                continue;
            }
            let path = strings.get(name as usize..).map(name_of).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("section-{k}"));
            // SHF_EXECINSTR marks a section of instructions.
            let code = flags & 4 != 0;
            match slice(b, run, &path, offset as usize, size as usize) {
                Ok(bytes) => opened.members.push(Member { path, bytes, fields: member_fields(&carried, code) }),
                Err(e) => opened.errors.push(e),
            }
        }
        return Ok(opened);
    }
    let (phoff, phentsize, phnum) = if wide {
        (word(0x20).ok_or_else(cut)?, half(0x36).ok_or_else(cut)?, half(0x38).ok_or_else(cut)?)
    } else {
        (word(0x1C).ok_or_else(cut)?, half(0x2A).ok_or_else(cut)?, half(0x2C).ok_or_else(cut)?)
    };
    for k in 0..phnum {
        let at = phoff as usize + phentsize * k;
        let (Some(kind), Some(flags), Some(offset), Some(size)) = (
            u32_at(b, at, little),
            u32_at(b, at + if wide { 4 } else { 24 }, little),
            if wide { u64_at(b, at + 8, little) } else { u32_at(b, at + 4, little).map(u64::from) },
            if wide { u64_at(b, at + 32, little) } else { u32_at(b, at + 16, little).map(u64::from) },
        ) else {
            return Err(format!("a program header cut short at {at}"));
        };
        if kind != 1 || size == 0 {
            continue;
        }
        let path = format!("segment-{k}");
        // PF_X marks a segment the program runs.
        let code = flags & 1 != 0;
        match slice(b, run, &path, offset as usize, size as usize) {
            Ok(bytes) => opened.members.push(Member { path, bytes, fields: member_fields(&carried, code) }),
            Err(e) => opened.errors.push(e),
        }
    }
    Ok(opened)
}

/// The sections of the Mach-O `b`, each named segment/section, under
/// `prefix` where it is one architecture of a universal binary.
fn macho(b: &[u8], run: RunOf<'_>, prefix: &str, opened: &mut Opened) -> Result<(), String> {
    let little = matches!(b.first(), Some(0xCE | 0xCF));
    let wide = b.first() == Some(&0xCF) || b.get(3) == Some(&0xCF);
    let word = |at| u32_at(b, at, little);
    let cpu = word(4).ok_or("a Mach-O header cut short")?;
    let ncmds = word(16).ok_or("a Mach-O header cut short")? as usize;
    let header = vec![
        Field::text("architecture", crate::detect::macho_cpu(cpu)),
        Field::int("bits", if wide { 64u8 } else { 32 }),
        Field::text("byte_order", if little { "little" } else { "big" }),
    ];
    let mut p = if wide { 32 } else { 28 };
    for _ in 0..ncmds {
        let (Some(cmd), Some(cmdsize)) = (word(p), word(p + 4)) else {
            return Err(format!("a load command cut short at {p}"));
        };
        let (sections, each) = match (cmd, wide) {
            (1, _) => (word(p + 48).unwrap_or(0) as usize, 68),
            (0x19, _) => (word(p + 64).unwrap_or(0) as usize, 80),
            _ => (0, 0),
        };
        let first = p + if cmd == 1 { 56 } else { 72 };
        for k in 0..sections {
            let at = first + each * k;
            let (Some(sect), Some(seg), Some(size), Some(offset), Some(flags)) = (
                b.get(at..at + 16),
                b.get(at + 16..at + 32),
                if cmd == 1 { word(at + 36).map(u64::from) } else { u64_at(b, at + 40, little) },
                word(at + if cmd == 1 { 40 } else { 48 }),
                word(at + if cmd == 1 { 56 } else { 64 }),
            ) else {
                return Err(format!("a section cut short at {at}"));
            };
            // A zero-fill section has no bytes in the file.
            if offset == 0 || size == 0 {
                continue;
            }
            let path = format!("{prefix}{}/{}", name_of(seg), name_of(sect));
            // S_ATTR_PURE_INSTRUCTIONS or S_ATTR_SOME_INSTRUCTIONS marks a
            // section of instructions.
            let code = flags & 0x8000_0400 != 0;
            match slice(b, run, &path, offset as usize, size as usize) {
                Ok(bytes) => opened.members.push(Member { path, bytes, fields: member_fields(&header, code) }),
                Err(e) => opened.errors.push(e),
            }
        }
        p += cmdsize.max(8) as usize;
    }
    Ok(())
}

/// The sections of the executable `b`, as [`is_executable`] names one; an
/// error where its headers do not read, each member the input cuts short an
/// error beside the members that are read.
///
/// # Errors
///
/// A header cut short or missing, naming the byte.
pub fn members(b: &[u8]) -> Result<Opened, String> {
    members_in(b, &|run| Bytes::copied(&b[run]))
}

/// The sections of the executable `b` as [`members`] reads them, the bytes of
/// each as `run` gives them.
///
/// # Errors
///
/// What [`members`] refuses.
pub(crate) fn members_in(b: &[u8], run: RunOf<'_>) -> Result<Opened, String> {
    if b.starts_with(b"MZ") {
        return pe(b, run);
    }
    if b.starts_with(b"\x7FELF") {
        return elf(b, run);
    }
    let mut opened = Opened { kind: "macho", ..Opened::default() };
    if b.starts_with(&[0xCA, 0xFE, 0xBA, 0xBE]) {
        let count = u32_at(b, 4, false).ok_or("a universal header cut short")? as usize;
        for k in 0..count {
            let at = 8 + 20 * k;
            let (Some(cpu), Some(offset), Some(size)) = (u32_at(b, at, false), u32_at(b, at + 8, false), u32_at(b, at + 12, false))
            else {
                return Err(format!("an architecture entry cut short at {at}"));
            };
            let name = crate::detect::macho_cpu(cpu);
            match slice(b, run, name, offset as usize, size as usize) {
                Ok(arch) => {
                    macho(&arch, &|run| Ok(arch.run(run)), &format!("{name}/"), &mut opened).map_err(|e| format!("{name}: {e}"))?;
                }
                Err(e) => opened.errors.push(e),
            }
        }
        return Ok(opened);
    }
    macho(b, run, "", &mut opened)?;
    Ok(opened)
}

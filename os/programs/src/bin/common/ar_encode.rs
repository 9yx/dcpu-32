//! Write regular GNU/SysV archives and their ELF32 index.
use alloc::{format, vec::Vec};

use super::{ar_archive::{HEADER_SIZE, MAGIC, Member, Metadata}, elf32::Elf};

enum Name {
    Short,
    Long(usize),
    Inline,
}

pub(super) fn encode(members: &[Member<'_>]) -> Result<Vec<u8>, &'static [u8]> {
    let mut names = Vec::new();
    let mut references = Vec::new();
    let mut indices = Vec::new();
    let mut symbols = Vec::new();
    let mut has_object = false;

    for (index, member) in members.iter().enumerate() {
        let reference = if member.name.contains(&b'\n') {
            Name::Inline
        } else if member.name.len() > 15 || member.name.iter().any(u8::is_ascii_whitespace)
        {
            let reference = Name::Long(names.len());
            names.extend_from_slice(&member.name);
            names.extend_from_slice(b"/\n");
            reference
        } else {
            Name::Short
        };
        references.push(reference);
        let elf = Elf::parse_relocatable(&member.data).map_err(|()| b"invalid ELF32 header".as_slice())?;
        if let Some(elf) = elf {
            has_object = true;
            elf.symbols(|symbol| {
                if symbol.definition() {
                    indices.push(index);
                    symbols.extend_from_slice(symbol.name);
                    symbols.push(0);
                }
            }).map_err(|()| b"invalid ELF32 symbol table".as_slice())?;
        }
    }

    // GNU/SysV offsets point to 60-byte member headers, from the archive magic.
    let index_size = if has_object {
        4 + 4 * indices.len() as u64 + symbols.len() as u64
    } else {
        0
    };
    let index_size = index_size + index_size % 2;
    if names.len() % 2 != 0 { names.push(b'\n'); }
    let mut offset = MAGIC.len() as u64;
    if has_object { offset += HEADER_SIZE as u64 + index_size; }
    if !names.is_empty() { offset += (HEADER_SIZE + names.len()) as u64; }

    let mut offsets = Vec::new();
    for (member, reference) in members.iter().zip(&references) {
        offsets.push(offset);
        let size = member_size(member, reference);
        offset += HEADER_SIZE as u64 + size + size % 2;
    }

    let mut out = MAGIC.to_vec();
    if has_object {
        header(&mut out, b"/", Metadata::default(), index_size)?;
        let count = u32::try_from(indices.len()).map_err(|_| b"too many archive symbols".as_slice())?;
        out.extend_from_slice(&count.to_be_bytes());
        for index in indices {
            let offset = u32::try_from(offsets[index]).map_err(|_| b"archive index offset exceeds 32 bits".as_slice())?;
            out.extend_from_slice(&offset.to_be_bytes());
        }
        out.extend_from_slice(&symbols);
        if out.len() % 2 != 0 { out.push(0); }
    }
    if !names.is_empty() {
        header(&mut out, b"//", Metadata::default(), names.len() as u64)?;
        out.extend_from_slice(&names);
    }
    for (member, reference) in members.iter().zip(&references) {
        let name = match reference {
            Name::Short => [&member.name[..], b"/"].concat(),
            Name::Long(offset) => format!("/{offset}").into_bytes(),
            Name::Inline => format!("#1/{}", member.name.len()).into_bytes(),
        };
        let size = member_size(member, reference);
        header(&mut out, &name, member.metadata, size)?;
        if matches!(reference, Name::Inline) { out.extend_from_slice(&member.name); }
        out.extend_from_slice(&member.data);
        if size % 2 != 0 { out.push(b'\n'); }
    }
    Ok(out)
}

fn member_size(member: &Member<'_>, reference: &Name) -> u64 {
    member.data.len() as u64 + if matches!(reference, Name::Inline) { member.name.len() as u64 } else { 0 }
}

fn header(out: &mut Vec<u8>, name: &[u8], metadata: Metadata, size: u64) -> Result<(), &'static [u8]> {
    let mut header = [b' '; HEADER_SIZE];
    let mtime = format!("{}", metadata.mtime);
    let uid = format!("{}", metadata.uid);
    let gid = format!("{}", metadata.gid);
    let mode = format!("{:o}", metadata.mode);
    let size = format!("{size}");
    let fields = [
        (0..16, name),
        (16..28, mtime.as_bytes()),
        (28..34, uid.as_bytes()),
        (34..40, gid.as_bytes()),
        (40..48, mode.as_bytes()),
        (48..58, size.as_bytes()),
    ];
    for (column, field) in fields {
        let Some(destination) = header[column].get_mut(..field.len()) else {
            return Err(b"archive header field does not fit");
        };
        destination.copy_from_slice(field);
    }
    header[58..].copy_from_slice(b"`\n");
    out.extend_from_slice(&header);
    Ok(())
}

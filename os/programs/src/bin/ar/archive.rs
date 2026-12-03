//! GNU/SysV archive framing, plus BSD extended member names on input.
use alloc::{borrow::Cow, format, vec::Vec};

const MAGIC: &[u8] = b"!<arch>\n";
const HEADER_SIZE: usize = 60;

#[derive(Clone, Copy, Default)]
pub(super) struct Metadata {
    pub mtime: i64,
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
}

pub(super) struct Member<'a> {
    pub name: Vec<u8>,
    pub metadata: Metadata,
    pub data: Cow<'a, [u8]>,
}

pub(super) fn valid_name(name: &[u8]) -> bool {
    !name.is_empty() && !matches!(name, b"." | b"..")
        && !name.iter().any(|&byte| matches!(byte, 0 | b'/'))
}

pub(super) fn decode(input: &[u8]) -> Option<Vec<Member<'_>>> {
    let mut remaining = input.strip_prefix(MAGIC)?;
    let mut members = Vec::new();
    let mut long_names = &[][..];
    while !remaining.is_empty() {
        let (header, bytes) = remaining.split_at_checked(HEADER_SIZE)?;
        if &header[58..] != b"`\n" { return None; }
        let name = header[..16].trim_ascii_end();
        let size = number(&header[48..58], 10)?;
        let (mut data, tail) = bytes.split_at_checked(size.try_into().ok()?)?;
        remaining = tail.get(size as usize % 2..)?;
        let name = match name {
            b"/" | b"/SYM64/" => continue,
            b"//" => { long_names = data; continue; }
            name if name.starts_with(b"/") => {
                let offset = number(&name[1..], 10)?.try_into().ok()?;
                let tail = long_names.get(offset..)?;
                let end = tail.windows(2).position(|pair| pair == b"/\n")?;
                &tail[..end]
            }
            name if name.starts_with(b"#1/") => {
                let length = number(&name[3..], 10)?.try_into().ok()?;
                let (name, body) = data.split_at_checked(length)?;
                data = body;
                let end = name.iter().rposition(|&byte| byte != 0).map_or(0, |end| end + 1);
                &name[..end]
            }
            name => name.strip_suffix(b"/").unwrap_or(name),
        };
        if matches!(name, b"__.SYMDEF" | b"__.SYMDEF SORTED" | b"__.SYMDEF_64" | b"__.SYMDEF_64 SORTED") {
            continue;
        }
        if !valid_name(name) { return None; }
        let metadata = Metadata {
            mtime: core::str::from_utf8(header[16..28].trim_ascii()).ok()?.parse().ok()?,
            uid: number(&header[28..34], 10)?.try_into().ok()?,
            gid: number(&header[34..40], 10)?.try_into().ok()?,
            mode: number(&header[40..48], 8)?.try_into().ok()?,
        };
        members.push(Member { name: name.to_vec(), metadata, data: Cow::Borrowed(data) });
    }
    Some(members)
}

fn number(field: &[u8], radix: u32) -> Option<u64> {
    u64::from_str_radix(core::str::from_utf8(field.trim_ascii()).ok()?, radix).ok()
}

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
        has_object |= super::elf::symbols(&member.data, |name| {
            indices.push(index);
            symbols.extend_from_slice(name);
            symbols.push(0);
        }).map_err(|()| b"invalid ELF32 symbol table".as_slice())?;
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

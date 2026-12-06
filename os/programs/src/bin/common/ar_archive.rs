//! Read GNU/SysV archives and BSD extended member names.
use alloc::{borrow::Cow, vec::Vec};
use core::ops::Range;

pub(super) const MAGIC: &[u8] = b"!<arch>\n";
pub(super) const HEADER_SIZE: usize = 60;
pub(super) const MTIME_OFFSET: u64 = 16;
pub(super) const MTIME_LENGTH: usize = 12;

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

pub(super) struct MemberHeader {
    pub name: Vec<u8>,
    pub metadata: Metadata,
    pub data: Range<u64>,
    #[allow(dead_code)] // Used by make to update an individual archive member.
    pub mtime_offset: u64,
}

pub(super) fn valid_name(name: &[u8]) -> bool {
    !name.is_empty() && !matches!(name, b"." | b"..")
        && !name.iter().any(|&byte| matches!(byte, 0 | b'/'))
}

pub(super) fn decode(input: &[u8]) -> Option<Vec<Member<'_>>> {
    let mut members = Vec::new();
    walk(
        input.len() as u64,
        |offset, output| {
            let at = usize::try_from(offset).ok()?;
            output.copy_from_slice(input.get(at..at.checked_add(output.len())?)?);
            Some(())
        },
        |member| {
            members.push(Member {
                name: member.name, metadata: member.metadata,
                data: Cow::Borrowed(&input[member.data.start as usize..member.data.end as usize]),
            });
            true
        },
    )?;
    Some(members)
}

/// Visit member metadata without reading ordinary member data.
/// Returning false from the visitor stops after that member.
pub(super) fn walk(
    end: u64, mut read: impl FnMut(u64, &mut [u8]) -> Option<()>,
    mut visit: impl FnMut(MemberHeader) -> bool,
) -> Option<()> {
    let mut magic = [0; MAGIC.len()];
    let mut header_offset = MAGIC.len() as u64;
    if end < header_offset { return None; }
    read(0, &mut magic)?;
    if magic != MAGIC { return None; }

    let mut long_names = Vec::new();
    while header_offset < end {
        let start = header_offset.checked_add(HEADER_SIZE as u64)?;
        if start > end { return None; }
        let mut header = [0; HEADER_SIZE];
        read(header_offset, &mut header)?;
        if &header[58..] != b"`\n" { return None; }
        let name_field = header[..16].trim_ascii_end();
        let size = number(&header[48..58], 10)?;
        let data_end = start.checked_add(size)?;
        let next = data_end.checked_add(size % 2)?;
        if next > end { return None; }
        let mut data = start..data_end;
        let mtime_offset = header_offset + MTIME_OFFSET;
        header_offset = next;

        let name = match name_field {
            b"/" | b"/SYM64/" => continue,
            b"//" => {
                let length = usize::try_from(size).ok()?;
                long_names.clear();
                long_names.try_reserve_exact(length).ok()?;
                long_names.resize(length, 0);
                read(start, &mut long_names)?;
                continue;
            }
            field if field.starts_with(b"/") => {
                let offset = number(&field[1..], 10)?.try_into().ok()?;
                let tail = long_names.get(offset..)?;
                let end = tail.windows(2).position(|pair| pair == b"/\n")?;
                tail[..end].to_vec()
            }
            field if field.starts_with(b"#1/") => {
                let length = number(&field[3..], 10)?;
                if length > size { return None; }
                let mut name = Vec::new();
                let length_usize = usize::try_from(length).ok()?;
                name.try_reserve_exact(length_usize).ok()?;
                name.resize(length_usize, 0);
                read(start, &mut name)?;
                name.truncate(name.iter().rposition(|&byte| byte != 0).map_or(0, |end| end + 1));
                data.start += length;
                name
            }
            field => field.strip_suffix(b"/").unwrap_or(field).to_vec(),
        };
        if matches!(name.as_slice(), b"__.SYMDEF" | b"__.SYMDEF SORTED" | b"__.SYMDEF_64" | b"__.SYMDEF_64 SORTED") {
            continue;
        }
        if !valid_name(&name) { return None; }
        let time = MTIME_OFFSET as usize;
        let metadata = Metadata {
            mtime: core::str::from_utf8(header[time..time + MTIME_LENGTH].trim_ascii()).ok()?.parse().ok()?,
            uid: number(&header[28..34], 10)?.try_into().ok()?,
            gid: number(&header[34..40], 10)?.try_into().ok()?,
            mode: number(&header[40..48], 8)?.try_into().ok()?,
        };
        if !visit(MemberHeader { name, metadata, data, mtime_offset }) {
            break;
        }
    }
    Some(())
}

fn number(field: &[u8], radix: u32) -> Option<u64> {
    u64::from_str_radix(core::str::from_utf8(field.trim_ascii()).ok()?, radix).ok()
}

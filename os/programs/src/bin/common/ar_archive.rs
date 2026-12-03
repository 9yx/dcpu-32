//! Read GNU/SysV archives and BSD extended member names.
use alloc::{borrow::Cow, vec::Vec};

pub(super) const MAGIC: &[u8] = b"!<arch>\n";
pub(super) const HEADER_SIZE: usize = 60;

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

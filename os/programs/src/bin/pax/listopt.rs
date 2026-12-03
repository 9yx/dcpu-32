//! POSIX pax list-mode formatting from archive header fields.
use super::{
    NAME,
    archive::{Kind, Member, Reader},
    tar,
};
use alloc::{borrow::Cow, format, string::String, vec::Vec};
use dcpu32_programs::{
    calendar::LocalTime,
    calendar_format,
    io::{diagnostic, write_all},
    listing::permissions,
    printf::{self, Spec},
};
use dcpu32_user::{
    EINVAL, EIO,
    stat::{S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG},
};

pub(super) struct ListFormat(Vec<Item>);

enum Item {
    Literal(Vec<u8>),
    Conversion { spec: Spec, key: Vec<u8>, kind: u8 },
}

impl ListFormat {
    pub fn parse(mut input: &[u8]) -> Result<Self, ()> {
        let mut items = Vec::new();
        let mut literal = Vec::new();
        while !input.is_empty() {
            if let Some(rest) = input.strip_prefix(b"%%") {
                literal.push(b'%');
                input = rest;
                continue;
            }
            let Some(rest) = input.strip_prefix(b"%") else {
                literal.push(printf::next_format_byte(&mut input).ok_or(())?);
                continue;
            };
            if !literal.is_empty() {
                items.push(Item::Literal(core::mem::take(&mut literal)));
            }
            input = rest;
            let mut key = keyword(&mut input)?;
            let spec = Spec::modifiers(&mut input).map_err(|_| ())?;
            if key.is_none() {
                key = keyword(&mut input)?;
            }
            let (&kind, rest) = input.split_first().ok_or(())?;
            input = rest;
            let conversion = match kind {
                b'T' | b'M' | b'F' | b'L' => b's',
                b'D' if key.is_none() => b's',
                b'D' => b'u',
                _ => kind,
            };
            let spec = spec.conversion(conversion).map_err(|_| ())?;
            items.push(Item::Conversion {
                spec,
                key: key.unwrap_or_default().to_vec(),
                kind,
            });
        }
        if !literal.is_empty() {
            items.push(Item::Literal(literal));
        }
        Ok(Self(items))
    }

    pub fn write(
        &self,
        reader: &Reader<'_>,
        member: &Member,
        timezone: &[u8],
    ) -> Result<bool, u32> {
        let mut valid = true;
        for item in &self.0 {
            let (spec, key, kind) = match item {
                Item::Literal(bytes) => {
                    write_all(1, bytes)?;
                    continue;
                }
                Item::Conversion { spec, key, kind } => (spec, key, kind),
            };
            let mut spec = *spec;
            let value = match kind {
                b'M' => Cow::Owned(permissions(mode(reader, member, key)?).to_vec()),
                b'T' => Cow::Owned(date(reader, member, key, timezone)?.into_bytes()),
                b'F' | b'L' => pathname(reader, member, key, *kind),
                b'D' if matches!(mode(reader, member, b"")? & S_IFMT, S_IFBLK | S_IFCHR) => {
                    spec = spec.conversion(b's').map_err(|_| EINVAL)?;
                    Cow::Owned(device(reader, member)?.into_bytes())
                }
                b'D' if key.is_empty() => Cow::Borrowed(b" ".as_slice()),
                _ => argument(reader, member, key, *kind)?,
            };
            let mut error = None;
            let stop = spec
                .write(
                    &value,
                    &mut |bytes| {
                        write_all(1, bytes).map_err(|errno| {
                            error = Some(errno);
                            printf::Error::Output
                        })
                    },
                    &mut |arg| {
                        diagnostic(NAME, arg, b"invalid numeric list field");
                        valid = false;
                    },
                )
                .map_err(|_| error.unwrap_or(EINVAL))?;
            if stop {
                break;
            }
        }
        write_all(1, b"\n")?;
        Ok(valid)
    }
}

fn argument<'a>(
    reader: &'a Reader<'_>,
    member: &'a Member,
    key: &[u8],
    kind: u8,
) -> Result<Cow<'a, [u8]>, u32> {
    let value = reader.keyword(member, key).unwrap_or_default();
    if !matches!(kind, b'd' | b'i' | b'o' | b'u' | b'x' | b'X' | b'D') {
        return Ok(Cow::Borrowed(value));
    }
    let number = match reader {
        Reader::Cpio(_)
            if matches!(
                key,
                b"c_dev"
                    | b"c_ino"
                    | b"c_mode"
                    | b"c_uid"
                    | b"c_gid"
                    | b"c_nlink"
                    | b"c_rdev"
                    | b"c_mtime"
                    | b"c_namesize"
                    | b"c_filesize"
            ) =>
        {
            tar::octal(value)?
        }
        Reader::Tar(_)
            if matches!(
                key,
                b"mode"
                    | b"uid"
                    | b"gid"
                    | b"size"
                    | b"mtime"
                    | b"chksum"
                    | b"devmajor"
                    | b"devminor"
            ) && reader.extended(key).is_none() =>
        {
            tar::octal(value)?
        }
        Reader::Tar(_) if matches!(key, b"uid" | b"gid" | b"size") => core::str::from_utf8(value)
            .map_err(|_| EINVAL)?
            .parse::<u64>()
            .map_err(|_| EINVAL)?,
        _ => return Ok(Cow::Borrowed(value)),
    };
    Ok(Cow::Owned(format!("{number}").into_bytes()))
}

fn keyword<'a>(input: &mut &'a [u8]) -> Result<Option<&'a [u8]>, ()> {
    let Some(rest) = input.strip_prefix(b"(") else {
        return Ok(None);
    };
    let close = rest.iter().position(|&byte| byte == b')').ok_or(())?;
    if close == 0 {
        return Err(());
    }
    *input = &rest[close + 1..];
    Ok(Some(&rest[..close]))
}

fn pathname<'a>(
    reader: &'a Reader<'_>,
    member: &'a Member,
    keys: &[u8],
    kind: u8,
) -> Cow<'a, [u8]> {
    let path = if keys.is_empty() {
        Cow::Borrowed(member.name.as_slice())
    } else {
        let fields = keys
            .split(|&byte| byte == b',')
            .filter_map(|key| reader.keyword(member, key))
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>();
        Cow::Owned(fields.join(&b'/'))
    };
    if kind == b'L' && member.kind == Kind::Symlink {
        return Cow::Owned([path.as_ref(), b" -> ", &member.target].concat());
    }
    path
}

fn mode(reader: &Reader<'_>, member: &Member, key: &[u8]) -> Result<u32, u32> {
    let stored = if key.is_empty() {
        member.mode
    } else {
        tar::octal(reader.keyword(member, key).unwrap_or_default())? as u32
    };
    if stored & S_IFMT != 0 {
        return Ok(stored);
    }
    let kind = match member.kind {
        Kind::Directory => S_IFDIR,
        Kind::Symlink => S_IFLNK,
        Kind::Fifo => S_IFIFO,
        Kind::File | Kind::Hardlink => S_IFREG,
        Kind::Unsupported => match reader.keyword(member, b"typeflag") {
            Some(b"3") => S_IFCHR,
            Some(b"4") => S_IFBLK,
            _ => {
                reader
                    .keyword(member, b"c_mode")
                    .map_or(Ok(0), tar::octal)? as u32
                    & S_IFMT
            }
        },
    };
    Ok(stored | kind)
}

fn device(reader: &Reader<'_>, member: &Member) -> Result<String, u32> {
    if let Some(raw) = reader.keyword(member, b"c_rdev") {
        return Ok(format!("{}", tar::octal(raw)?));
    }
    let major = tar::octal(reader.keyword(member, b"devmajor").unwrap_or_default())?;
    let minor = tar::octal(reader.keyword(member, b"devminor").unwrap_or_default())?;
    Ok(format!("{major},{minor}"))
}

fn date(reader: &Reader<'_>, member: &Member, key: &[u8], timezone: &[u8]) -> Result<String, u32> {
    let (key, pattern) = match key.iter().position(|&byte| byte == b'=') {
        Some(split) => (&key[..split], &key[split + 1..]),
        None => (key, b"%b %e %H:%M %Y".as_slice()),
    };
    let checked_key = if key.is_empty() { b"mtime" } else { key };
    if reader.removed(checked_key) {
        return Ok(String::new());
    }
    let epoch = match key {
        b"" | b"mtime" => Some(member.mtime.tv_sec),
        b"atime" => member.atime.map(|time| time.tv_sec),
        _ => match reader.extended(key) {
            Some(bytes) => Some(tar::time(bytes)?.tv_sec),
            None => reader
                .keyword(member, key)
                .map(tar::octal)
                .transpose()?
                .map(|time| time as i64),
        },
    };
    let Some(epoch) = epoch else {
        return Ok(String::new());
    };
    let local = LocalTime::new(epoch, timezone).ok_or(EINVAL)?;
    let mut output = String::new();
    calendar_format::format(
        &mut output,
        core::str::from_utf8(pattern).map_err(|_| EINVAL)?,
        &local,
    )
    .map_err(|_| EIO)?;
    Ok(output)
}

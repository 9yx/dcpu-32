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
    io::{diagnostic, number, write_all},
    listing::permissions,
    printf::{self, Spec},
};
use dcpu32_user::{
    EINVAL, ENOMEM, accounts,
    calendar::{TimeLocale, TimeZone, format::format_localized},
    stat::{S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, Timespec},
};

const FILE_DATA: &[u8] = b"c_filedata";

pub(super) fn write_long(
    reader: &Reader<'_>,
    member: &Member,
    now: Timespec,
    timezone: &TimeZone<'_>,
    locale: &TimeLocale,
) -> Result<(), u32> {
    let entry = Entry {
        reader,
        member,
        payload: b"",
    };
    let mode = mode(&entry, b"")?;
    let links = entry.keyword(b"c_nlink").map_or(Ok(1), tar::octal)?;
    let mut line = permissions(mode).to_vec();
    line.push(b' ');
    line.extend_from_slice(number(links, &mut [0; 20]));
    line.push(b' ');
    append_id(&mut line, &entry, b"uname", member.uid, accounts::user_name);
    line.push(b' ');
    append_id(
        &mut line,
        &entry,
        b"gname",
        member.gid,
        accounts::group_name,
    );
    line.push(b' ');
    if matches!(mode & S_IFMT, S_IFBLK | S_IFCHR) {
        line.extend_from_slice(device(&entry)?.as_bytes());
    } else {
        let size = if member.kind == Kind::Symlink {
            member.target.len() as u64
        } else {
            member.size
        };
        line.extend_from_slice(number(size, &mut [0; 20]));
    }
    line.push(b' ');
    let stamp = line.len();
    if !reader.removed(b"mtime") {
        calendar_format::long_listing_date(
            &mut |bytes| append_date_bytes(&mut line, bytes), member.mtime, now, timezone, locale,
        )?;
    }
    if line.len() == stamp {
        line.extend_from_slice(b"? ? ?");
    }
    line.push(b' ');
    line.extend_from_slice(&member.name);
    if matches!(member.kind, Kind::Symlink | Kind::Hardlink) {
        line.extend_from_slice(if member.kind == Kind::Symlink {
            b" -> "
        } else {
            b" == "
        });
        line.extend_from_slice(&member.target);
    }
    line.push(b'\n');
    write_all(1, &line)
}

fn append_id(
    line: &mut Vec<u8>,
    entry: &Entry<'_, '_>,
    key: &[u8],
    id: u32,
    lookup: impl FnOnce(u32, &mut [u8]) -> Option<usize>,
) {
    let mut name = [0; 128];
    let mut digits = [0; 20];
    let value = if let Some(name) = entry.keyword(key).filter(|name| !name.is_empty()) {
        name
    } else if id == u32::MAX {
        b"?"
    } else if let Some(count) = lookup(id, &mut name) {
        &name[..count]
    } else {
        number(u64::from(id), &mut digits)
    };
    line.extend_from_slice(value);
}

pub(super) struct ListFormat {
    items: Vec<Item>,
    payload: Payload,
}

#[derive(Clone, Copy)]
enum Payload {
    Unused,
    Once { index: usize, limit: u64 },
    Replay(u64),
}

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
        let mut payload = Payload::Unused;
        for (index, item) in items.iter().enumerate() {
            if let Item::Conversion { spec, key, kind } = item {
                if let Some(limit) = data_limit(*spec, key, *kind) {
                    payload = match payload {
                        Payload::Unused
                            if key.as_slice() == FILE_DATA && matches!(kind, b's' | b'c') =>
                        {
                            Payload::Once { index, limit }
                        }
                        Payload::Unused => Payload::Replay(limit),
                        Payload::Once {
                            limit: previous, ..
                        }
                        | Payload::Replay(previous) => Payload::Replay(previous.max(limit)),
                    };
                }
            }
        }
        Ok(Self { items, payload })
    }

    pub fn uses_file_data(&self) -> bool {
        !matches!(self.payload, Payload::Unused)
    }

    pub fn uses_timestamp(&self) -> bool {
        self.items.iter().any(|item| matches!(item, Item::Conversion { kind: b'T', .. }))
    }

    pub fn write(
        &self,
        reader: &mut Reader<'_>,
        member: &Member,
        timezone: Option<&TimeZone<'_>>,
        locale: &TimeLocale,
        original_link: Option<&[u8]>,
    ) -> Result<bool, u32> {
        let mut consumed = false;
        let bytes = match (&mut *reader, self.payload) {
            (Reader::Cpio(_), _) if member.kind == Kind::Symlink => {
                Cow::Borrowed(original_link.unwrap_or(&member.target))
            }
            (Reader::Cpio(reader), Payload::Replay(limit)) => {
                consumed = true;
                Cow::Owned(reader.payload_prefix(member.size, limit)?)
            }
            _ => Cow::Borrowed(b"".as_slice()),
        };
        let mut valid = true;
        for (index, item) in self.items.iter().enumerate() {
            let (spec, key, kind) = match item {
                Item::Literal(bytes) => {
                    write_all(1, bytes)?;
                    continue;
                }
                Item::Conversion { spec, key, kind } => (spec, key, kind),
            };
            if let (Reader::Cpio(cpio), Payload::Once { index: at, limit }) =
                (&mut *reader, self.payload)
            {
                if index == at && member.kind != Kind::Symlink {
                    let count = member.size.min(limit);
                    spec.stream_text(count, &mut |bytes: &[u8]| write_all(1, bytes), || {
                        cpio.payload(count, Some(1))
                    })?;
                    cpio.payload(member.size - count, None)?;
                    consumed = true;
                    continue;
                }
            }
            let mut spec = *spec;
            let entry = Entry {
                reader,
                member,
                payload: &bytes,
            };
            let value = match kind {
                b'M' => Cow::Owned(permissions(mode(&entry, key)?).to_vec()),
                b'T' => Cow::Owned(date(&entry, key, timezone, locale)?),
                b'F' | b'L' => pathname(&entry, key, *kind),
                b'D' if matches!(mode(&entry, b"")? & S_IFMT, S_IFBLK | S_IFCHR) => {
                    spec = spec.conversion(b's').map_err(|_| EINVAL)?;
                    Cow::Owned(device(&entry)?.into_bytes())
                }
                b'D' if key.is_empty() => Cow::Borrowed(b" ".as_slice()),
                _ => argument(&entry, key, *kind)?,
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
        if !consumed {
            reader.payload(member.size, None)?;
        }
        write_all(1, b"\n")?;
        Ok(valid)
    }
}

fn data_limit(spec: Spec, key: &[u8], kind: u8) -> Option<u64> {
    if kind == b'T' && key.split(|&byte| byte == b'=').next() == Some(FILE_DATA)
        || matches!(kind, b'F' | b'L')
            && key.split(|&byte| byte == b',').any(|key| key == FILE_DATA)
    {
        return Some(u64::MAX);
    }
    (key == FILE_DATA).then(|| spec.text_limit().unwrap_or(u64::MAX))
}

struct Entry<'a, 'r> {
    reader: &'a Reader<'r>,
    member: &'a Member,
    payload: &'a [u8],
}

impl<'a> Entry<'a, '_> {
    fn keyword(&self, key: &[u8]) -> Option<&'a [u8]> {
        if key == FILE_DATA && matches!(self.reader, Reader::Cpio(_)) {
            Some(self.payload)
        } else {
            self.reader.keyword(self.member, key)
        }
    }
}

fn argument<'a>(entry: &Entry<'a, '_>, key: &[u8], kind: u8) -> Result<Cow<'a, [u8]>, u32> {
    let value = entry.keyword(key).unwrap_or_default();
    let reader = entry.reader;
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

fn pathname<'a>(entry: &Entry<'a, '_>, keys: &[u8], kind: u8) -> Cow<'a, [u8]> {
    let member = entry.member;
    let path = if keys.is_empty() {
        Cow::Borrowed(member.name.as_slice())
    } else {
        let fields = keys
            .split(|&byte| byte == b',')
            .filter_map(|key| entry.keyword(key))
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>();
        Cow::Owned(fields.join(&b'/'))
    };
    if kind == b'L' && member.kind == Kind::Symlink {
        return Cow::Owned([path.as_ref(), b" -> ", &member.target].concat());
    }
    path
}

fn mode(entry: &Entry<'_, '_>, key: &[u8]) -> Result<u32, u32> {
    let member = entry.member;
    let stored = if key.is_empty() {
        member.mode
    } else {
        tar::octal(entry.keyword(key).unwrap_or_default())? as u32
    };
    if stored & S_IFMT != 0 {
        return Ok(stored);
    }
    let kind = match member.kind {
        Kind::Directory => S_IFDIR,
        Kind::Symlink => S_IFLNK,
        Kind::Fifo => S_IFIFO,
        Kind::File | Kind::Hardlink => S_IFREG,
        Kind::Unsupported => entry.keyword(b"c_mode").map_or(Ok(0), tar::octal)? as u32 & S_IFMT,
        kind => kind.device().ok_or(EINVAL)?.0,
    };
    Ok(stored | kind)
}

fn device(entry: &Entry<'_, '_>) -> Result<String, u32> {
    if let Some(raw) = entry.keyword(b"c_rdev") {
        return Ok(format!("{}", tar::octal(raw)?));
    }
    let major = tar::octal(entry.keyword(b"devmajor").unwrap_or_default())?;
    let minor = tar::octal(entry.keyword(b"devminor").unwrap_or_default())?;
    Ok(format!("{major},{minor}"))
}

fn date(entry: &Entry<'_, '_>, key: &[u8], timezone: Option<&TimeZone<'_>>, locale: &TimeLocale) -> Result<Vec<u8>, u32> {
    let (key, pattern) = match key.iter().position(|&byte| byte == b'=') {
        Some(split) => (&key[..split], &key[split + 1..]),
        None => (key, b"%b %e %H:%M %Y".as_slice()),
    };
    let checked_key = if key.is_empty() { b"mtime" } else { key };
    if entry.reader.removed(checked_key) {
        return Ok(Vec::new());
    }
    let epoch = match key {
        b"" | b"mtime" => Some(entry.member.mtime.tv_sec),
        b"atime" => entry.member.atime.map(|time| time.tv_sec),
        _ => match entry.reader.extended(key) {
            Some(bytes) => Some(tar::time(bytes)?.tv_sec),
            None => entry
                .keyword(key)
                .map(tar::octal)
                .transpose()?
                .map(|time| time as i64),
        },
    };
    let Some(epoch) = epoch else {
        return Ok(Vec::new());
    };
    let local = LocalTime::from_zone(epoch, timezone.ok_or(EINVAL)?).ok_or(EINVAL)?;
    let mut output = Vec::new();
    format_localized(&mut |bytes: &[u8]| append_date_bytes(&mut output, bytes), pattern, &local, locale)?;
    Ok(output)
}

fn append_date_bytes(output: &mut Vec<u8>, bytes: &[u8]) -> Result<(), u32> {
    output.try_reserve(bytes.len()).map_err(|_| ENOMEM)?;
    output.extend_from_slice(bytes);
    Ok(())
}

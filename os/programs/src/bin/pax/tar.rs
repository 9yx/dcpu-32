//! Streaming USTAR framing, including standard pax input overrides.
use super::{
    archive::{Kind, Member},
    stream::{self, Writer},
};
use alloc::{collections::BTreeMap, format, vec::Vec};
use dcpu32_user::{
    EINVAL, EIO, EOVERFLOW,
    path_component::{last_component, parent_component},
    pattern::fnmatch,
    stat::Timespec,
};

pub(super) const BLOCK: usize = 512;
pub(super) const ZERO: [u8; BLOCK] = [0; BLOCK];
const EXTENDED_LIMIT: usize = 64 * 1024;

#[derive(Default)]
pub(super) struct HeaderFields {
    pub delete: Vec<Vec<u8>>,
    pub defaults: BTreeMap<Vec<u8>, Vec<u8>>,
    pub forced: BTreeMap<Vec<u8>, Vec<u8>>,
}

impl HeaderFields {
    pub fn assigned(&self, key: &[u8]) -> Option<&[u8]> {
        self.forced
            .get(key)
            .or_else(|| self.defaults.get(key))
            .map(Vec::as_slice)
    }
}

pub(super) struct Reader<'a> {
    fd: i32,
    first: Option<[u8; super::cpio::HEADER_SIZE]>,
    pub offset: u64,
    pub has_global: bool,
    pub has_extended: bool,
    global: BTreeMap<Vec<u8>, Vec<u8>>,
    local: Vec<(Vec<u8>, Vec<u8>)>,
    last_header: [u8; BLOCK],
    payload_size: u64,
    fields: &'a HeaderFields,
}

impl<'a> Reader<'a> {
    pub fn new(
        fd: i32,
        first: Option<[u8; super::cpio::HEADER_SIZE]>,
        fields: &'a HeaderFields,
    ) -> Self {
        Self {
            fd,
            first,
            offset: 0,
            has_global: false,
            has_extended: false,
            global: BTreeMap::new(),
            local: Vec::new(),
            last_header: ZERO,
            payload_size: 0,
            fields,
        }
    }

    pub fn header(&mut self) -> Result<Option<Member>, u32> {
        let mut block = ZERO;
        self.local.clear();
        loop {
            let mut used = if let Some(first) = self.first.take() {
                block[..first.len()].copy_from_slice(&first);
                first.len()
            } else {
                stream::read_some(self.fd, &mut block)?
            };
            if used == 0 && self.offset == 0 {
                return Ok(None);
            }
            if used != BLOCK {
                stream::exact(self.fd, &mut block[used..])?;
                used = BLOCK;
            }
            if block == ZERO {
                stream::exact(self.fd, &mut block)?;
                return if block == ZERO { Ok(None) } else { Err(EIO) };
            }
            self.offset += used as u64;
            let stored = octal(&block[148..156])?;
            if !matches!(&block[257..263], b"ustar\0" | b"ustar ") || stored != checksum(&block) {
                return Err(EINVAL);
            }
            let flag = block[156];
            if matches!(flag, b'x' | b'g') {
                let size = octal(&block[124..136])?;
                self.has_extended = true;
                // Bound the extended header independently of filesystem pathname lengths.
                let length = usize::try_from(size).map_err(|_| EOVERFLOW)?;
                if length > EXTENDED_LIMIT {
                    return Err(EOVERFLOW);
                }
                let mut data = alloc::vec![0; length];
                stream::exact(self.fd, &mut data)?;
                self.finish_data(size)?;
                let records = parse_records(&data)?;
                if flag == b'g' {
                    self.has_global = true;
                    for (key, value) in records {
                        if value.is_empty() {
                            self.global.remove(&key);
                        } else {
                            self.global.insert(key, value);
                        }
                    }
                    check_record_budget(self.global.iter())?;
                } else {
                    self.local.extend(records);
                    check_record_budget(self.local.iter().map(|(key, value)| (key, value)))?;
                }
                continue;
            }

            let prefix = field(&block[345..500]);
            let base = field(&block[..100]);
            let device = || -> Result<Option<u32>, u32> {
                let component = |key: &[u8], offset| {
                    octal(self.value(key).unwrap_or(&block[offset..offset + 8]))
                };
                let major = u16::try_from(component(b"devmajor", 329)?).ok();
                let minor = u16::try_from(component(b"devminor", 337)?).ok();
                Ok(major.zip(minor).map(|(major, minor)| u32::from(major) << 16 | u32::from(minor)))
            };
            let kind = match flag {
                0 | b'0' | b'7' => Kind::File,
                b'1' => Kind::Hardlink,
                b'2' => Kind::Symlink,
                b'3' => Kind::Character(device()?),
                b'4' => Kind::Block(device()?),
                b'5' => Kind::Directory,
                b'6' => Kind::Fifo,
                _ => Kind::Unsupported,
            };
            let no_data = kind.device().is_some() || kind == Kind::Fifo;
            let mut member = Member {
                name: self.value(b"path").map_or_else(
                    || {
                        if prefix.is_empty() {
                            base.to_vec()
                        } else {
                            [prefix, b"/", base].concat()
                        }
                    },
                    |path| path.to_vec(),
                ),
                target: self
                    .value(b"linkpath")
                    .unwrap_or_else(|| field(&block[157..257]))
                    .to_vec(),
                kind,
                size: if no_data { 0 } else {
                    self.value(b"size").map_or_else(|| octal(&block[124..136]), decimal)?
                },
                mode: octal(&block[100..108])? as u32 & 0o7777,
                uid: self
                    .value(b"uid")
                    .map_or_else(|| octal(&block[108..116]).map(|n| n as u32), decimal)?,
                gid: self
                    .value(b"gid")
                    .map_or_else(|| octal(&block[116..124]).map(|n| n as u32), decimal)?,
                mtime: self.value(b"mtime").map_or_else(
                    || octal(&block[136..148]).map(|n| Timespec::new(n as i64, 0)),
                    time,
                )?,
                atime: self.value(b"atime").map(time).transpose()?,
            };
            if self.removed(b"uid") {
                member.uid = u32::MAX;
            }
            if self.removed(b"gid") {
                member.gid = u32::MAX;
            }
            if self.removed(b"mtime") {
                member.mtime = omitted_time();
            }
            self.last_header = block;
            self.payload_size = if no_data { 0 } else {
                self.raw_value(b"size").map_or_else(|| octal(&block[124..136]), decimal)?
            };
            if member.name.is_empty() {
                return Err(EINVAL);
            }
            return Ok(Some(member));
        }
    }

    pub fn keyword(&self, key: &[u8]) -> Option<&[u8]> {
        if self.removed(key) {
            return None;
        }
        self.value(key).or_else(|| {
            let range = match key {
                b"name" => 0..100,
                b"mode" => 100..108,
                b"uid" => 108..116,
                b"gid" => 116..124,
                b"size" => 124..136,
                b"mtime" => 136..148,
                b"chksum" => 148..156,
                b"typeflag" => 156..157,
                b"linkname" => 157..257,
                b"magic" => 257..263,
                b"version" => 263..265,
                b"uname" => 265..297,
                b"gname" => 297..329,
                b"devmajor" => 329..337,
                b"devminor" => 337..345,
                b"prefix" => 345..500,
                _ => return None,
            };
            let value = field(&self.last_header[range]);
            Some(if key == b"chksum" {
                value.trim_ascii_end()
            } else {
                value
            })
        })
    }

    pub fn removed(&self, key: &[u8]) -> bool {
        !deleted(&self.fields.delete, key) && self.fields.forced.get(key).is_some_and(Vec::is_empty)
    }

    pub fn value(&self, key: &[u8]) -> Option<&[u8]> {
        if deleted(&self.fields.delete, key) {
            return None;
        }
        self.fields
            .forced
            .get(key)
            .or_else(|| self.local_value(key))
            .or_else(|| self.fields.defaults.get(key))
            .or_else(|| self.global.get(key))
            .map(Vec::as_slice)
            .filter(|value| !value.is_empty())
    }

    fn local_value(&self, key: &[u8]) -> Option<&Vec<u8>> {
        self.local
            .iter()
            .rev()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    fn raw_value(&self, key: &[u8]) -> Option<&[u8]> {
        self.local_value(key)
            .or_else(|| self.global.get(key))
            .map(Vec::as_slice)
            .filter(|value| !value.is_empty())
    }

    pub fn copy_member(&mut self, writer: &mut Writer, size: u64) -> Result<(), u32> {
        let mut deleted_through = BTreeMap::new();
        for (index, (key, value)) in self.local.iter().enumerate() {
            let previous = deleted_through.entry(key.as_slice()).or_insert(0);
            if value.is_empty() {
                *previous = index + 1;
            }
        }
        let mut extended = Vec::new();
        for (key, value) in &self.global {
            if !deleted_through.contains_key(key.as_slice()) {
                record(&mut extended, key, value);
            }
        }
        // Keep local record order for extensions with repeated keys.
        for (index, (key, value)) in self.local.iter().enumerate() {
            if index >= deleted_through[key.as_slice()] {
                record(&mut extended, key, value);
            }
        }
        if !extended.is_empty() {
            write_extension(writer, b'x', b"PaxHeaders.append", None, &extended)?;
        }
        writer.bytes(&self.last_header)?;
        writer.payload(self.fd, size)?;
        self.finish_data(size)?;
        writer.bytes(&ZERO[..padding(size)])
    }

    pub fn payload(&mut self, size: u64, output: Option<i32>) -> Result<(), u32> {
        if let Some(output) = output {
            if size > self.payload_size {
                return Err(EINVAL);
            }
            stream::copy(self.fd, Some(output), size)?;
            if size < self.payload_size {
                stream::copy(self.fd, None, self.payload_size - size)?;
            }
        } else {
            stream::copy(self.fd, None, self.payload_size)?;
        }
        self.finish_data(self.payload_size)
    }

    fn finish_data(&mut self, size: u64) -> Result<(), u32> {
        let padding = padding(size) as u64;
        stream::copy(self.fd, None, padding)?;
        self.offset = self
            .offset
            .checked_add(size)
            .and_then(|offset| offset.checked_add(padding))
            .ok_or(EOVERFLOW)?;
        Ok(())
    }
}

pub(super) struct PaxHeader<'a> {
    pub pid: u32,
    pub link_data: bool,
    pub fields: &'a HeaderFields,
    pub extension_name: Option<&'a [u8]>,
    pub global_name: Option<&'a [u8]>,
    pub tmpdir: &'a [u8],
}

pub(super) fn deleted(patterns: &[Vec<u8>], key: &[u8]) -> bool {
    patterns.iter().any(|pattern| fnmatch(pattern, key, 0))
}

pub(super) fn ustar_seconds(time: Timespec) -> Result<u64, u32> {
    let seconds = u64::try_from(time.tv_sec).map_err(|_| EOVERFLOW)?;
    if seconds >= 1 << 33 {
        Err(EOVERFLOW)
    } else {
        Ok(seconds)
    }
}

pub(super) fn write_global(writer: &mut Writer, pax: &PaxHeader<'_>) -> Result<(), u32> {
    let mut extended = Vec::new();
    for (key, value) in &pax.fields.defaults {
        if !deleted(&pax.fields.delete, key) {
            record(&mut extended, key, value);
        }
    }
    if extended.is_empty() {
        return Ok(());
    }
    let pid = format!("{}", pax.pid);
    let fallback = format!("GlobalHead.{}.1", pax.pid);
    let name = match pax.global_name {
        Some(template) => expand_name(template, |code| match code {
            b'n' => Some(b"1"),
            b'p' => Some(pid.as_bytes()),
            _ => None,
        })?,
        None => [pax.tmpdir, b"/", fallback.as_bytes()].concat(),
    };
    write_extension(
        writer,
        b'g',
        &name,
        pax.global_name.is_none().then_some(fallback.as_bytes()),
        &extended,
    )
}

fn check_written_size(fields: &HeaderFields, size: u64) -> Result<(), u32> {
    if !deleted(&fields.delete, b"size") {
        if let Some(value) = fields.assigned(b"size").filter(|value| !value.is_empty()) {
            if decimal::<u64>(value)? != size {
                return Err(EINVAL);
            }
        }
    }
    Ok(())
}

pub(super) fn named_owner(member: &mut Member, owner: Option<&[u8]>, group: Option<&[u8]>) {
    if let Some((uid, _)) = owner.and_then(dcpu32_user::accounts::user_ids) {
        member.uid = uid;
    }
    if let Some(gid) = group.and_then(dcpu32_user::accounts::gid) {
        member.gid = gid;
    }
}

pub(super) fn copy_fields(member: &mut Member, fields: &HeaderFields) -> Result<(), u32> {
    check_written_size(fields, member.size)?;
    let value = |key: &[u8]| {
        fields
            .assigned(key)
            .filter(|_| !deleted(&fields.delete, key))
    };
    if let Some(bytes) = value(b"path").filter(|bytes| !bytes.is_empty()) {
        member.name = bytes.to_vec();
    }
    if matches!(member.kind, Kind::Symlink | Kind::Hardlink) {
        if let Some(bytes) = value(b"linkpath").filter(|bytes| !bytes.is_empty()) {
            member.target = bytes.to_vec();
        }
    }
    if let Some(bytes) = value(b"uid") {
        member.uid = if bytes.is_empty() {
            u32::MAX
        } else {
            decimal(bytes)?
        };
    }
    if let Some(bytes) = value(b"gid") {
        member.gid = if bytes.is_empty() {
            u32::MAX
        } else {
            decimal(bytes)?
        };
    }
    if let Some(bytes) = value(b"atime") {
        member.atime = if bytes.is_empty() {
            None
        } else {
            Some(time(bytes)?)
        };
    }
    if let Some(bytes) = value(b"mtime") {
        member.mtime = if bytes.is_empty() {
            omitted_time()
        } else {
            time(bytes)?
        };
    }
    named_owner(member, value(b"uname"), value(b"gname"));
    Ok(())
}

fn omitted_time() -> Timespec {
    Timespec::new(0, dcpu32_user::stat::UTIME_OMIT)
}

pub(super) fn write(
    writer: &mut Writer,
    member: &Member,
    source: Option<i32>,
    pax: Option<&PaxHeader<'_>>,
) -> Result<(), u32> {
    let mut block = ZERO;
    let mut extended = Vec::new();
    if let Some(pax) = pax {
        check_written_size(pax.fields, member.size)?;
        let omit = |key: &[u8]| deleted(&pax.fields.delete, key);
        let supplied = |key: &[u8]| !omit(key) && pax.fields.assigned(key).is_some();
        let automatic = |key: &[u8]| !omit(key) && !supplied(key);
        for (key, value) in &pax.fields.forced {
            if !omit(key) {
                record(&mut extended, key, value);
            }
        }
        let path_needs_extension =
            !member.name.is_ascii() || put_name(&mut block, &member.name).is_err();
        let link_needs_extension = !member.target.is_ascii() || member.target.len() > 100;
        if core::str::from_utf8(&member.name).is_err()
            || core::str::from_utf8(&member.target).is_err()
        {
            if omit(b"hdrcharset") {
                return Err(EINVAL);
            }
            if automatic(b"hdrcharset") {
                record(&mut extended, b"hdrcharset", b"BINARY");
            }
        }
        if path_needs_extension {
            if omit(b"path") {
                return Err(EOVERFLOW);
            }
            if automatic(b"path") {
                record(&mut extended, b"path", &member.name);
            }
            put_name(&mut block, b"PaxFile")?;
        }
        if link_needs_extension {
            if omit(b"linkpath") {
                return Err(EOVERFLOW);
            }
            if automatic(b"linkpath") {
                record(&mut extended, b"linkpath", &member.target);
            }
        } else {
            put(&mut block[157..257], &member.target)?;
        }
        extended_number(
            &mut block[108..116],
            &mut extended,
            b"uid",
            u64::from(member.uid),
            omit(b"uid"),
            supplied(b"uid"),
        )?;
        extended_number(
            &mut block[116..124],
            &mut extended,
            b"gid",
            u64::from(member.gid),
            omit(b"gid"),
            supplied(b"gid"),
        )?;
        if member.kind == Kind::Hardlink && pax.link_data && source.is_some() && automatic(b"size") {
            // The explicit size distinguishes a zero-byte copy from a plain link.
            if put_octal(&mut block[124..136], member.size).is_err() {
                put_octal(&mut block[124..136], 0)?;
            }
            record(
                &mut extended,
                b"size",
                format!("{}", member.size).as_bytes(),
            );
        } else {
            extended_number(
                &mut block[124..136],
                &mut extended,
                b"size",
                member.size,
                omit(b"size"),
                supplied(b"size"),
            )?;
        }
        let seconds = if omit(b"mtime") {
            ustar_seconds(member.mtime)?
        } else {
            if automatic(b"mtime") {
                record_time(&mut extended, b"mtime", member.mtime);
            }
            ustar_seconds(member.mtime).unwrap_or(0)
        };
        if automatic(b"atime") {
            if let Some(time) = member.atime {
                record_time(&mut extended, b"atime", time);
            }
        }
        put_octal(&mut block[136..148], seconds)?;
        if !extended.is_empty() {
            if let Some(template) = pax.extension_name {
                let name = extension_name(template, &member.name, pax.pid)?;
                if !name.is_ascii() && !path_needs_extension {
                    if omit(b"path") {
                        return Err(EOVERFLOW);
                    }
                    if automatic(b"path") {
                        record(&mut extended, b"path", &member.name);
                    }
                }
                write_extension(writer, b'x', &name, None, &extended)?;
            } else {
                let fallback = format!("PaxHeaders.{}", pax.pid);
                let name = extension_name(b"%d/PaxHeaders.%p/%f", &member.name, pax.pid)
                    .unwrap_or_else(|_| fallback.as_bytes().to_vec());
                write_extension(writer, b'x', &name, Some(fallback.as_bytes()), &extended)?;
            }
        }
    } else {
        put_name(&mut block, &member.name)?;
        put_octal(&mut block[108..116], u64::from(member.uid))?;
        put_octal(&mut block[116..124], u64::from(member.gid))?;
        put_octal(&mut block[124..136], member.size)?;
        put_octal(
            &mut block[136..148],
            u64::try_from(member.mtime.tv_sec).map_err(|_| EOVERFLOW)?,
        )?;
        put(&mut block[157..257], &member.target)?;
    }
    put_octal(&mut block[100..108], u64::from(member.mode))?;
    let kind = match member.kind {
        Kind::File => b'0',
        Kind::Hardlink => b'1',
        Kind::Symlink => b'2',
        Kind::Character(_) => b'3',
        Kind::Block(_) => b'4',
        Kind::Directory => b'5',
        Kind::Fifo => b'6',
        Kind::Unsupported => return Err(EINVAL),
    };
    if let Some((_, number)) = member.kind.device() {
        let number = number.ok_or(EOVERFLOW)?;
        put_octal(&mut block[329..337], u64::from(number >> 16))?;
        put_octal(&mut block[337..345], u64::from(number & u32::from(u16::MAX)))?;
    }
    seal(writer, &mut block, kind)?;
    if member.size != 0 {
        writer.payload(source.ok_or(EINVAL)?, member.size)?;
        writer.bytes(&ZERO[..padding(member.size)])?;
    }
    Ok(())
}

fn put_name(block: &mut [u8; BLOCK], name: &[u8]) -> Result<(), u32> {
    if name.len() <= 100 {
        return put(&mut block[..100], name);
    }
    let split = name
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, &byte)| {
            (byte == b'/'
                && index != 0
                && index <= 155
                && (1..=100).contains(&(name.len() - index - 1)))
            .then_some(index)
        })
        .ok_or(EOVERFLOW)?;
    put(&mut block[345..500], &name[..split])?;
    put(&mut block[..100], &name[split + 1..])
}

fn extension_name(template: &[u8], name: &[u8], pid: u32) -> Result<Vec<u8>, u32> {
    let directory =
        parent_component(name).unwrap_or(if name.starts_with(b"/") { b"/" } else { b"." });
    let base = last_component(name).unwrap_or(b"/");
    let pid = format!("{pid}");
    expand_name(template, |code| match code {
        b'd' => Some(directory),
        b'f' => Some(base),
        b'p' => Some(pid.as_bytes()),
        _ => None,
    })
}

fn expand_name<'a>(
    mut template: &[u8],
    value: impl Fn(u8) -> Option<&'a [u8]>,
) -> Result<Vec<u8>, u32> {
    let mut expanded = Vec::new();
    loop {
        let literal = template
            .iter()
            .position(|&byte| byte == b'%')
            .unwrap_or(template.len());
        append_name(&mut expanded, &template[..literal])?;
        if literal == template.len() {
            return if expanded.is_empty() {
                Err(EINVAL)
            } else {
                Ok(expanded)
            };
        }
        let (&code, tail) = template[literal + 1..].split_first().ok_or(EINVAL)?;
        let value = if code == b'%' {
            b"%"
        } else {
            value(code).ok_or(EINVAL)?
        };
        append_name(&mut expanded, value)?;
        template = tail;
    }
}

fn append_name(name: &mut Vec<u8>, part: &[u8]) -> Result<(), u32> {
    if part.contains(&0) {
        return Err(EINVAL);
    }
    // A USTAR pathname fits in the 155-byte prefix, slash and 100-byte name.
    if part.len() > 256 - name.len() {
        return Err(EOVERFLOW);
    }
    name.extend_from_slice(part);
    Ok(())
}

fn write_extension(
    writer: &mut Writer,
    flag: u8,
    name: &[u8],
    fallback: Option<&[u8]>,
    data: &[u8],
) -> Result<(), u32> {
    if data.len() > EXTENDED_LIMIT {
        return Err(EOVERFLOW);
    }
    let mut header = ZERO;
    match fallback {
        Some(fallback) if !name.is_ascii() => put_name(&mut header, fallback)?,
        Some(fallback) => {
            if put_name(&mut header, name).is_err() {
                put_name(&mut header, fallback)?;
            }
        }
        None => put_name(&mut header, name)?,
    }
    put_octal(&mut header[100..108], 0o644)?;
    put_octal(&mut header[108..116], 0)?;
    put_octal(&mut header[116..124], 0)?;
    put_octal(&mut header[124..136], data.len() as u64)?;
    put_octal(&mut header[136..148], 0)?;
    seal(writer, &mut header, flag)?;
    writer.bytes(data)?;
    writer.bytes(&ZERO[..padding(data.len() as u64)])
}

fn seal(writer: &mut Writer, block: &mut [u8; BLOCK], kind: u8) -> Result<(), u32> {
    block[156] = kind;
    block[257..265].copy_from_slice(b"ustar\x0000");
    let sum = checksum(block);
    put_octal(&mut block[148..155], sum)?;
    block[155] = b' ';
    writer.bytes(block)
}

fn extended_number(
    field: &mut [u8],
    extended: &mut Vec<u8>,
    key: &[u8],
    number: u64,
    suppressed: bool,
    supplied: bool,
) -> Result<(), u32> {
    if put_octal(field, number).is_err() {
        if suppressed {
            return Err(EOVERFLOW);
        }
        if !supplied {
            record(extended, key, format!("{number}").as_bytes());
        }
        put_octal(field, 0)?;
    }
    Ok(())
}

fn record_time(extended: &mut Vec<u8>, key: &[u8], time: Timespec) {
    // Normalize negative fractional instants from the POSIX timespec representation.
    let sign = if time.tv_sec < 0 { "-" } else { "" };
    let mut seconds = time.tv_sec.unsigned_abs();
    let mut nanos = time.tv_nsec;
    if time.tv_sec < 0 && nanos != 0 {
        seconds -= 1;
        nanos = 1_000_000_000 - nanos;
    }
    let value = format!("{sign}{seconds}.{nanos:09}");
    record(extended, key, value.as_bytes());
}

fn record(output: &mut Vec<u8>, key: &[u8], value: &[u8]) {
    let body = key.len() + value.len() + 3;
    let mut length = body + 1;
    while length != body + length.ilog10() as usize + 1 {
        length = body + length.ilog10() as usize + 1;
    }
    output.extend_from_slice(format!("{length} ").as_bytes());
    output.extend_from_slice(key);
    output.push(b'=');
    output.extend_from_slice(value);
    output.push(b'\n');
}

fn padding(size: u64) -> usize {
    ((BLOCK as u64 - size % BLOCK as u64) % BLOCK as u64) as usize
}

fn checksum(block: &[u8; BLOCK]) -> u64 {
    block[..148]
        .iter()
        .chain(&block[156..])
        .map(|&byte| u64::from(byte))
        .sum::<u64>()
        + 8 * u64::from(b' ')
}

pub(super) fn octal(bytes: &[u8]) -> Result<u64, u32> {
    let bytes = bytes.trim_ascii_start();
    let end = bytes
        .iter()
        .position(|&byte| byte == 0 || byte == b' ')
        .unwrap_or(bytes.len());
    if bytes[end..].iter().any(|&byte| byte != 0 && byte != b' ') {
        return Err(EINVAL);
    }
    if end == 0 {
        return Ok(0);
    }
    if !bytes[..end].iter().all(|&byte| matches!(byte, b'0'..=b'7')) {
        return Err(EINVAL);
    }
    u64::from_str_radix(core::str::from_utf8(&bytes[..end]).map_err(|_| EINVAL)?, 8)
        .map_err(|_| EOVERFLOW)
}

fn field(bytes: &[u8]) -> &[u8] {
    &bytes[..bytes
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(bytes.len())]
}

fn put(out: &mut [u8], value: &[u8]) -> Result<(), u32> {
    out.get_mut(..value.len())
        .ok_or(EOVERFLOW)?
        .copy_from_slice(value);
    Ok(())
}

fn put_octal(field: &mut [u8], mut value: u64) -> Result<(), u32> {
    let last = field.len() - 1;
    field[last] = 0;
    for byte in field[..last].iter_mut().rev() {
        *byte = b'0' + (value & 7) as u8;
        value >>= 3;
    }
    if value == 0 { Ok(()) } else { Err(EOVERFLOW) }
}

fn check_record_budget<'a>(
    records: impl Iterator<Item = (&'a Vec<u8>, &'a Vec<u8>)>,
) -> Result<(), u32> {
    let len = records
        .map(|(key, value)| key.len() + value.len() + 3)
        .sum::<usize>();
    if len <= EXTENDED_LIMIT {
        Ok(())
    } else {
        Err(EOVERFLOW)
    }
}

fn parse_records(mut input: &[u8]) -> Result<Vec<(Vec<u8>, Vec<u8>)>, u32> {
    let mut records = Vec::new();
    while !input.is_empty() {
        let space = input.iter().position(|&byte| byte == b' ').ok_or(EINVAL)?;
        let length = decimal::<usize>(&input[..space])?;
        let (record, rest) = input.split_at_checked(length).ok_or(EINVAL)?;
        let record = record
            .get(space + 1..)
            .and_then(|record| record.strip_suffix(b"\n"))
            .ok_or(EINVAL)?;
        let equal = record
            .iter()
            .position(|&byte| byte == b'=')
            .filter(|&i| i > 0)
            .ok_or(EINVAL)?;
        let (key, value) = (&record[..equal], &record[equal + 1..]);
        records.push((key.to_vec(), value.to_vec()));
        input = rest;
    }
    Ok(records)
}

fn decimal<T: core::str::FromStr>(input: &[u8]) -> Result<T, u32> {
    core::str::from_utf8(input)
        .map_err(|_| EINVAL)?
        .parse()
        .map_err(|_| EINVAL)
}

pub(super) fn time(input: &[u8]) -> Result<Timespec, u32> {
    let mut fractions = input.splitn(2, |&byte| byte == b'.');
    let mut seconds = decimal::<i64>(fractions.next().unwrap())?;
    let negative = input.starts_with(b"-");
    let mut nanos = 0;
    if let Some(digits) = fractions.next() {
        if !digits.iter().all(u8::is_ascii_digit) {
            return Err(EINVAL);
        }
        for index in 0..9 {
            nanos = nanos * 10 + i32::from(digits.get(index).copied().unwrap_or(b'0') - b'0');
        }
        // The restored time must not be later than the archived time.
        if negative
            && digits
                .get(9..)
                .is_some_and(|rest| rest.iter().any(|&byte| byte != b'0'))
        {
            nanos += 1;
        }
    }
    if negative && nanos != 0 {
        seconds = seconds.checked_sub(1).ok_or(EOVERFLOW)?;
        nanos = 1_000_000_000 - nanos;
    }
    Ok(Timespec::new(seconds, nanos))
}

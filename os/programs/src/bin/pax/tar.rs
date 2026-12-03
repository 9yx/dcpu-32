//! Streaming USTAR framing, including standard pax input overrides.
use super::stream::{self, Writer};
use alloc::vec::Vec;
use dcpu32_user::{EINVAL, EIO, EOVERFLOW, stat::Timespec};

pub(super) const BLOCK: usize = 512;
pub(super) const ZERO: [u8; BLOCK] = [0; BLOCK];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    File,
    Directory,
    Symlink,
    Hardlink,
    Fifo,
    Unsupported,
}

#[derive(Clone)]
pub(super) struct Member {
    pub name: Vec<u8>,
    pub target: Vec<u8>,
    pub kind: Kind,
    pub size: u64,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub mtime: Timespec,
    pub atime: Option<Timespec>,
}

pub(super) struct Reader {
    pub fd: i32,
    pub offset: u64,
    pub has_global: bool,
    global: Overrides,
    local: Overrides,
}

impl Reader {
    pub fn new(fd: i32) -> Self {
        Self {
            fd,
            offset: 0,
            has_global: false,
            global: Overrides::default(),
            local: Overrides::default(),
        }
    }

    pub fn header(&mut self) -> Result<Option<Member>, u32> {
        let mut block = [0; BLOCK];
        loop {
            let mut used = stream::read_some(self.fd, &mut block)?;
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
            let size = octal(&block[124..136])?;
            let flag = block[156];
            if matches!(flag, b'x' | b'g') {
                // All supported override fields fit well within the guest path limits.
                let length = usize::try_from(size).map_err(|_| EOVERFLOW)?;
                if length > 64 * 1024 {
                    return Err(EOVERFLOW);
                }
                let mut data = alloc::vec![0; length];
                stream::exact(self.fd, &mut data)?;
                self.finish_data(size)?;
                let target = if flag == b'g' {
                    self.has_global = true;
                    &mut self.global
                } else {
                    &mut self.local
                };
                target.read(&data)?;
                continue;
            }

            let prefix = field(&block[345..500]);
            let base = field(&block[..100]);
            let name = if prefix.is_empty() {
                base.to_vec()
            } else {
                [prefix, b"/", base].concat()
            };
            let mut member = Member {
                name,
                target: field(&block[157..257]).to_vec(),
                kind: match flag {
                    0 | b'0' | b'7' => Kind::File,
                    b'1' => Kind::Hardlink,
                    b'2' => Kind::Symlink,
                    b'5' => Kind::Directory,
                    b'6' => Kind::Fifo,
                    _ => Kind::Unsupported,
                },
                size,
                mode: octal(&block[100..108])? as u32 & 0o7777,
                uid: u32::try_from(octal(&block[108..116])?).map_err(|_| EOVERFLOW)?,
                gid: u32::try_from(octal(&block[116..124])?).map_err(|_| EOVERFLOW)?,
                mtime: Timespec::new(
                    i64::try_from(octal(&block[136..148])?).map_err(|_| EOVERFLOW)?,
                    0,
                ),
                atime: None,
            };
            self.global.apply(&mut member);
            core::mem::take(&mut self.local).apply(&mut member);
            if member.name.is_empty() {
                return Err(EINVAL);
            }
            return Ok(Some(member));
        }
    }

    pub fn payload(&mut self, size: u64, output: Option<i32>) -> Result<(), u32> {
        stream::copy(self.fd, output, size)?;
        self.finish_data(size)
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

pub(super) fn write(writer: &mut Writer, member: &Member, source: Option<i32>) -> Result<(), u32> {
    let mut block = ZERO;
    if member.name.len() > 100 {
        let index = member
            .name
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, &byte)| {
                (byte == b'/'
                    && index != 0
                    && index <= 155
                    && member.name.len() - index - 1 <= 100
                    && index + 1 < member.name.len())
                .then_some(index)
            })
            .ok_or(EOVERFLOW)?;
        put(&mut block[345..500], &member.name[..index])?;
        put(&mut block[0..100], &member.name[index + 1..])?;
    } else {
        put(&mut block[0..100], &member.name)?;
    }
    put_octal(&mut block[100..108], u64::from(member.mode))?;
    put_octal(&mut block[108..116], u64::from(member.uid))?;
    put_octal(&mut block[116..124], u64::from(member.gid))?;
    put_octal(&mut block[124..136], member.size)?;
    put_octal(
        &mut block[136..148],
        u64::try_from(member.mtime.tv_sec).map_err(|_| EOVERFLOW)?,
    )?;
    put(&mut block[157..257], &member.target)?;
    block[156] = match member.kind {
        Kind::File => b'0',
        Kind::Hardlink => b'1',
        Kind::Symlink => b'2',
        Kind::Directory => b'5',
        Kind::Fifo => b'6',
        Kind::Unsupported => return Err(EINVAL),
    };
    block[257..265].copy_from_slice(b"ustar\x0000");
    let sum = checksum(&block);
    put_octal(&mut block[148..155], sum)?;
    block[155] = b' ';
    writer.bytes(&block)?;
    if member.size != 0 {
        writer.payload(source.ok_or(EINVAL)?, member.size)?;
        writer.bytes(&ZERO[..padding(member.size)])?;
    }
    Ok(())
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

fn octal(bytes: &[u8]) -> Result<u64, u32> {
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

#[derive(Default)]
struct Overrides {
    name: Option<Vec<u8>>,
    target: Option<Vec<u8>>,
    size: Option<u64>,
    uid: Option<u32>,
    gid: Option<u32>,
    mtime: Option<Timespec>,
    atime: Option<Timespec>,
}

impl Overrides {
    fn read(&mut self, mut input: &[u8]) -> Result<(), u32> {
        while !input.is_empty() {
            let space = input.iter().position(|&byte| byte == b' ').ok_or(EINVAL)?;
            let length = decimal::<usize>(&input[..space])?;
            let (record, rest) = input.split_at_checked(length).ok_or(EINVAL)?;
            let record = record
                .get(space + 1..)
                .and_then(|record| record.strip_suffix(b"\n"))
                .ok_or(EINVAL)?;
            let equal = record.iter().position(|&byte| byte == b'=').ok_or(EINVAL)?;
            let (key, value) = (&record[..equal], &record[equal + 1..]);
            match key {
                b"path" => self.name = optional(value, |value| Ok(value.to_vec()))?,
                b"linkpath" => self.target = optional(value, |value| Ok(value.to_vec()))?,
                b"size" => self.size = optional(value, decimal)?,
                b"uid" => self.uid = optional(value, decimal)?,
                b"gid" => self.gid = optional(value, decimal)?,
                b"mtime" => self.mtime = optional(value, time)?,
                b"atime" => self.atime = optional(value, time)?,
                _ => {}
            }
            input = rest;
        }
        Ok(())
    }

    fn apply(&self, member: &mut Member) {
        if let Some(name) = &self.name {
            member.name.clone_from(name);
        }
        if let Some(target) = &self.target {
            member.target.clone_from(target);
        }
        if let Some(size) = self.size {
            member.size = size;
        }
        if let Some(uid) = self.uid {
            member.uid = uid;
        }
        if let Some(gid) = self.gid {
            member.gid = gid;
        }
        if let Some(time) = self.mtime {
            member.mtime = time;
        }
        if self.atime.is_some() {
            member.atime = self.atime;
        }
    }
}

fn decimal<T: core::str::FromStr>(input: &[u8]) -> Result<T, u32> {
    core::str::from_utf8(input)
        .map_err(|_| EINVAL)?
        .parse()
        .map_err(|_| EINVAL)
}

fn optional<T>(
    input: &[u8],
    parse: impl FnOnce(&[u8]) -> Result<T, u32>,
) -> Result<Option<T>, u32> {
    if input.is_empty() {
        Ok(None)
    } else {
        parse(input).map(Some)
    }
}

fn time(input: &[u8]) -> Result<Timespec, u32> {
    let mut fractions = input.splitn(2, |&byte| byte == b'.');
    let mut seconds = decimal::<i64>(fractions.next().unwrap())?;
    let mut nanos = 0;
    if let Some(digits) = fractions.next() {
        if !digits.iter().all(u8::is_ascii_digit) {
            return Err(EINVAL);
        }
        for index in 0..9 {
            nanos = nanos * 10 + i32::from(digits.get(index).copied().unwrap_or(b'0') - b'0');
        }
    }
    if input.starts_with(b"-") && nanos != 0 {
        seconds = seconds.checked_sub(1).ok_or(EOVERFLOW)?;
        nanos = 1_000_000_000 - nanos;
    }
    Ok(Timespec::new(seconds, nanos))
}

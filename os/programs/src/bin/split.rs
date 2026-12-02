#![no_std]
#![no_main]

use dcpu32_programs::{
    io::{diagnostic, input, write_all},
    split::{Pieces, Size, decimal, next_suffix},
    startup::Startup,
};
use dcpu32_user::{
    AT_FDCWD, EEXIST, EINTR, EINVAL, ENAMETOOLONG, EOVERFLOW, O_CLOEXEC, O_CREAT, O_EXCL,
    O_NONBLOCK, O_SEARCH, O_WRONLY, PATH_MAX, close, fstat, ftruncate, openat, read,
    config::{PC_NAME_MAX, fpathconf}, stat::{S_IFMT, S_IFREG, Stat},
};

dcpu32_programs::entry!(run);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut suffix = 2;
    let mut size = None;
    while let Some(option) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if option == b"--" {
            break;
        }
        let [_, flag, rest @ ..] = option else { return usage() };
        let value = if rest.is_empty() { args.next().unwrap_or(b"") } else { rest };
        match flag {
            b'a' => {
                let Some(length) = decimal(value).and_then(|n| usize::try_from(n.get()).ok()) else {
                    return usage();
                };
                suffix = length;
            }
            b'b' | b'l' if size.is_none() => {
                let Some(limit) = Size::parse(value, *flag == b'b') else { return usage() };
                size = Some(limit);
            }
            _ => return usage(),
        }
    }

    let file = args.next().unwrap_or(b"-");
    let prefix = args.next().unwrap_or(b"x");
    if args.next().is_some() {
        return usage();
    }
    let size = size.unwrap_or_else(|| Size::parse(b"1000", false).unwrap());
    if let Err(error) = input(file, |source| split(source, prefix, suffix, size)) {
        let message = match error {
            ENAMETOOLONG => b"output name is too long".as_slice(),
            EOVERFLOW => b"output suffixes exhausted",
            EINVAL => b"output aliases the input or is not a regular file",
            _ => b"cannot read input or write output files",
        };
        diagnostic(b"split", prefix, message);
        return 1;
    }
    0
}

fn split(source: i32, prefix: &[u8], suffix: usize, size: Size) -> Result<(), u32> {
    if prefix.len().checked_add(suffix).is_none_or(|len| len >= PATH_MAX) {
        return Err(ENAMETOOLONG);
    }
    let (parent, stem) = match prefix.iter().rposition(|&byte| byte == b'/') {
        Some(slash) => prefix.split_at(slash + 1),
        None => (b".".as_slice(), prefix),
    };
    let source_info = fstat(source)?;
    let dir = openat(AT_FDCWD, parent, O_SEARCH | O_CLOEXEC, 0)?;
    let result = (|| {
        let length = stem.len() + suffix;
        if fpathconf(dir, PC_NAME_MAX)?.is_some_and(|max| length > max as usize) {
            return Err(ENAMETOOLONG);
        }
        let mut name = [b'a'; PATH_MAX];
        name[..stem.len()].copy_from_slice(stem);
        let mut output = Output {
            source: source_info, dir, name: &mut name[..length],
            stem: stem.len(), fd: None, available: true,
        };
        let written = write_pieces(source, &mut output, Pieces::new(size));
        written.and(output.finish())
    })();
    result.and(close(dir))
}

fn write_pieces(source: i32, output: &mut Output<'_>, mut pieces: Pieces) -> Result<(), u32> {
    let mut buffer = [0; 4096];
    loop {
        let count = match read(source, &mut buffer) {
            Ok(0) => return Ok(()),
            Ok(count) => count,
            Err(EINTR) => continue,
            Err(error) => return Err(error),
        };
        let mut data = &buffer[..count];
        while !data.is_empty() {
            let (part, complete) = pieces.take(data);
            write_all(output.descriptor()?, part)?;
            data = &data[part.len()..];
            if complete {
                output.finish()?;
                output.available = next_suffix(&mut output.name[output.stem..]);
            }
        }
    }
}

struct Output<'a> {
    source: Stat,
    dir: i32,
    name: &'a mut [u8],
    stem: usize,
    fd: Option<i32>,
    available: bool,
}

impl Output<'_> {
    fn descriptor(&mut self) -> Result<i32, u32> {
        if let Some(fd) = self.fd {
            return Ok(fd);
        }
        if !self.available {
            return Err(EOVERFLOW);
        }
        let flags = O_WRONLY | O_CLOEXEC | O_CREAT | O_NONBLOCK;
        let fd = match openat(self.dir, self.name, flags | O_EXCL, 0o666) {
            Err(EEXIST) => {
                let fd = openat(self.dir, self.name, flags, 0o666)?;
                let checked = (|| {
                    let info = fstat(fd)?;
                    if info.st_mode & S_IFMT != S_IFREG
                        || (info.st_dev, info.st_ino) == (self.source.st_dev, self.source.st_ino)
                    {
                        return Err(EINVAL);
                    }
                    ftruncate(fd, 0)
                })();
                if let Err(error) = checked {
                    let _ = close(fd);
                    return Err(error);
                }
                fd
            }
            result => result?,
        };
        self.fd = Some(fd);
        Ok(fd)
    }

    fn finish(&mut self) -> Result<(), u32> {
        self.fd.take().map_or(Ok(()), close)
    }
}

fn usage() -> i32 {
    diagnostic(b"split", b"", b"usage: split [-l lines|-b bytes[k|m]] [-a suffix_length] [file [prefix]]");
    1
}

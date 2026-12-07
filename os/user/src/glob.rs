//! Pathname expansion over the guest POSIX filesystem client.

use core::ffi::CStr;

use crate::{
    allocator::Buffer,
    dirent::{DirEntry, DIRENT_BYTES, DT_DIR, DT_LNK, DT_UNKNOWN},
    locale_data::collation::CollationRecord,
    pattern::{Component, Pattern, FNM_NOESCAPE},
    stat::{S_IFDIR, S_IFMT},
    AT_EACCESS, ENAMETOOLONG, ENOENT, ENOTDIR, O_CLOEXEC, O_DIRECTORY, O_RDONLY, PATH_MAX, X_OK,
};

pub(crate) const GLOB_ERR: i32 = 1;
pub(crate) const GLOB_MARK: i32 = 2;
pub(crate) const GLOB_NOESCAPE: i32 = 64;

#[derive(Clone, Copy)]
pub(crate) enum Error {
    NoSpace,
    Aborted,
}

#[derive(Clone, Copy)]
struct Branch {
    start: usize,
    suffix: usize,
}

struct Directory(i32);

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = crate::close(self.0);
    }
}

const DIRECTORY_BATCH: usize = dcpu32_os_abi::IO_BUFFER_MAX / DIRENT_BYTES;

pub(crate) fn expand(
    pattern: &[u8], flags: i32, collation: Option<CollationRecord<'static>>,
    on_error: impl FnMut(&CStr, u32) -> bool,
    on_match: impl FnMut(&[u8], bool) -> Result<(), Error>,
) -> Result<(), Error> {
    let match_flags = if flags & GLOB_NOESCAPE != 0 { FNM_NOESCAPE } else { 0 };
    let pattern = Pattern::posix(pattern, match_flags).with_classes(crate::ffi::locale_pattern_class);
    search(pattern, flags, false, collation, on_error, on_match)
}

/// Visit paths that match a shell field with quote metadata. The caller
/// handles sorting and unmatched fields. Returns false if traversal ran
/// out of memory or the visitor asked to stop by returning false.
pub fn expand_shell(
    pattern: Pattern<'_>, collation: Option<CollationRecord<'static>>, mut visit: impl FnMut(&[u8]) -> bool,
) -> bool {
    search(pattern, 0, true, collation, |_, _| false, |path, _| {
        if visit(path) { Ok(()) } else { Err(Error::NoSpace) }
    }).is_ok()
}

fn search<E, M>(
    pattern: Pattern<'_>, flags: i32, shell: bool, collation: Option<CollationRecord<'static>>,
    on_error: E, on_match: M,
) -> Result<(), Error>
where
    E: FnMut(&CStr, u32) -> bool,
    M: FnMut(&[u8], bool) -> Result<(), Error>,
{
    let bytes = pattern.bytes();
    if bytes.is_empty() || bytes.contains(&0) {
        return Ok(());
    }
    let mut search = Search {
        pattern: pattern.filename(), flags, shell, collation, on_error, on_match, path: [0; PATH_MAX],
        pending: Buffer::new(), branches: Buffer::new(),
    };
    search.follow(0, 0, None)?;
    // Keep at most one directory open, even when the pattern has many components.
    while let Some(&Branch { start, suffix }) = search.branches.last() {
        let len = search.pending.len() - start;
        search.path[..len].copy_from_slice(&search.pending[start..]);
        search.pending.truncate(start);
        search.branches.truncate(search.branches.len() - 1);
        search.follow(len, suffix, Some(DT_DIR))?;
    }
    Ok(())
}

struct Search<'a, E, M> {
    pattern: Pattern<'a>,
    flags: i32,
    shell: bool,
    collation: Option<CollationRecord<'static>>,
    on_error: E,
    on_match: M,
    path: [u8; PATH_MAX],
    pending: Buffer<u8>,
    branches: Buffer<Branch>,
}

impl<E, M> Search<'_, E, M>
where
    E: FnMut(&CStr, u32) -> bool,
    M: FnMut(&[u8], bool) -> Result<(), Error>,
{
    fn follow(&mut self, mut len: usize, mut at: usize, mut kind: Option<u8>) -> Result<(), Error> {
        let bytes = self.pattern.bytes();
        let matched_component = kind.is_some();
        loop {
            let separators = bytes[at..].iter().take_while(|&&byte| byte == b'/').count();
            if separators >= PATH_MAX - len {
                return self.length_error(len, separators, |tail| tail.fill(b'/'));
            }
            self.path[len..len + separators].fill(b'/');
            len += separators;
            at += separators;
            if at == bytes.len() {
                return if self.shell && !matched_component { Ok(()) } else { self.finish(len, kind) };
            }

            let end = bytes[at..].iter().position(|&byte| byte == b'/')
                .map_or(bytes.len(), |offset| at + offset);
            let component = self.pattern.slice(at, end);
            if let Some(record) = self.collation {
                if component.has_collating_wildcard(record).map_err(|_| Error::NoSpace)? {
                    return self.scan(len, end, component);
                }
            }
            match component.component(end < bytes.len(), &mut self.path[len..PATH_MAX - 1]) {
                Component::Literal(n) => {
                    if n != 0 {
                        kind = None;
                        len += n;
                    }
                    at = end;
                }
                Component::LongLiteral(literal, length) => {
                    return self.length_error(len, length, |tail| {
                        for (slot, byte) in tail.iter_mut().zip(literal.literal_bytes()) {
                            *slot = byte;
                        }
                    });
                }
                Component::Wildcard(matcher) => return self.scan(len, end, matcher),
                Component::NoMatch => return Ok(()),
            }
        }
    }

    fn error(&mut self, len: usize, errno: u32) -> Result<(), Error> {
        self.path[len] = 0;
        let path = if len == 0 {
            c"."
        } else {
            // Pattern and directory names omit NUL. The terminator is explicit.
            unsafe { CStr::from_bytes_with_nul_unchecked(&self.path[..=len]) }
        };
        Self::report_error(&mut self.on_error, self.flags, path, errno)
    }

    fn length_error(
        &mut self, len: usize, tail_len: usize, write_tail: impl FnOnce(&mut [u8]),
    ) -> Result<(), Error> {
        if self.shell {
            return Ok(());
        }
        let end = len.checked_add(tail_len).ok_or(Error::NoSpace)?;
        let mut path = Buffer::new();
        path.extend(&self.path[..len]).map_err(|_| Error::NoSpace)?;
        path.resize(end.checked_add(1).ok_or(Error::NoSpace)?, 0).map_err(|_| Error::NoSpace)?;
        write_tail(&mut path[len..end]);
        let path = CStr::from_bytes_with_nul(&path).unwrap();
        Self::report_error(&mut self.on_error, self.flags, path, ENAMETOOLONG)
    }

    fn report_error(on_error: &mut E, flags: i32, path: &CStr, errno: u32) -> Result<(), Error> {
        if on_error(path, errno) || flags & GLOB_ERR != 0 {
            return Err(Error::Aborted);
        }
        Ok(())
    }

    fn scan(&mut self, len: usize, suffix: usize, matcher: Pattern<'_>) -> Result<(), Error> {
        let path = if len == 0 { b"." } else { &self.path[..len] };
        let directory = match crate::client::open_internal(path, O_RDONLY | O_DIRECTORY | O_CLOEXEC) {
            Ok(fd) => Directory(fd),
            Err(ENOTDIR) => return Ok(()),
            Err(error) => return self.error(len, error),
        };
        if let Err(error) = crate::faccessat(directory.0, b".", X_OK, AT_EACCESS) {
            return self.error(len, error);
        }
        let mut entries = [DirEntry::EMPTY; DIRECTORY_BATCH];
        loop {
            let count = match crate::read_dir(directory.0, &mut entries, 0) {
                Ok(0) => return Ok(()),
                Ok(count) => count,
                Err(error) => return self.error(len, error),
            };
            for entry in &entries[..count] {
                let name = entry.name();
                if name.is_empty() || name.contains(&b'/')
                    || (self.shell && matches!(name, b"." | b".."))
                {
                    continue;
                }
                let matched = if let Some(record) = self.collation {
                    matcher.matches_with_collation(name, record).map_err(|_| Error::NoSpace)?
                } else {
                    matcher.matches(name)
                };
                if !matched { continue; }
                let end = len + name.len();
                if end >= PATH_MAX {
                    self.length_error(len, name.len(), |tail| tail.copy_from_slice(name))?;
                    continue;
                }
                self.path[len..end].copy_from_slice(name);
                let kind = entry.d_type;
                if suffix == self.pattern.bytes().len() {
                    self.finish(end, Some(kind))?;
                } else if self.is_directory(end, kind)? {
                    let start = self.pending.len();
                    self.pending.extend(&self.path[..end]).map_err(|_| Error::NoSpace)?;
                    self.branches.extend(&[Branch { start, suffix }]).map_err(|_| Error::NoSpace)?;
                }
            }
        }
    }

    fn is_directory(&mut self, len: usize, kind: u8) -> Result<bool, Error> {
        match kind {
            DT_DIR => Ok(true),
            DT_LNK | DT_UNKNOWN => match crate::stat(&self.path[..len]) {
                Ok(info) => Ok(info.st_mode & S_IFMT == S_IFDIR),
                Err(ENOENT | ENOTDIR) => Ok(false),
                Err(error) => self.error(len, error).map(|()| false),
            },
            _ => Ok(false),
        }
    }

    fn finish(&mut self, len: usize, kind: Option<u8>) -> Result<(), Error> {
        if len == 0 {
            return Ok(());
        }
        let path = &self.path[..len];
        let trailing_slash = path.ends_with(b"/");
        let mark = self.flags & GLOB_MARK != 0 && !trailing_slash;
        let dir = match (kind, trailing_slash) {
            (_, true) => match crate::stat(path) {
                Ok(info) if info.st_mode & S_IFMT == S_IFDIR => true,
                Ok(_) | Err(ENOENT | ENOTDIR) => return Ok(()),
                Err(error) => return self.error(len, error),
            },
            (None, false) => match crate::lstat(path) {
                Ok(info) if info.st_mode & S_IFMT == crate::stat::S_IFLNK && mark => {
                    crate::stat(path).is_ok_and(|info| info.st_mode & S_IFMT == S_IFDIR)
                }
                Ok(info) => info.st_mode & S_IFMT == S_IFDIR,
                Err(ENOENT | ENOTDIR) => return Ok(()),
                Err(error) => return self.error(len, error),
            },
            (Some(DT_LNK | DT_UNKNOWN), false) if mark => {
                crate::stat(path).is_ok_and(|info| info.st_mode & S_IFMT == S_IFDIR)
            }
            (Some(kind), false) => kind == DT_DIR,
        };
        (self.on_match)(path, mark && dir)
    }
}

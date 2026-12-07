//! Walk source trees and write archives without publishing incomplete output.
use super::{
    NAME, Options,
    archive::{Format, Kind, Member, Reader},
    extract::clean,
    stream::{Fd, Writer},
    tar,
};
use alloc::{collections::BTreeMap, vec::Vec};
use dcpu32_programs::{io::diagnostic, path::with_path_at};
use dcpu32_user::{
    AT_SYMLINK_NOFOLLOW, EINVAL, ELOOP, ENOENT, O_CLOEXEC, O_DIRECTORY, O_NOFOLLOW,
    O_NONBLOCK, O_RDONLY, PATH_MAX, current_umask,
    dirent::DirEntry,
    fchmod, fstat, fstatat, fsync, futimens, lstat, open, openat, read_dir, readlinkat, realpath, rename,
    stat::{S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, Stat, Timespec},
    temporary::mkstemp,
    unlink, utimensat,
};

pub(super) type Identity = (u32, u64);

pub(super) fn identity(stat: &Stat) -> Identity {
    (stat.st_dev, stat.st_ino)
}

pub(super) struct Source<'a> {
    pub path: &'a [u8],
    pub info: &'a Stat,
    pub follow: bool,
}

impl Source<'_> {
    pub fn open(&self) -> Result<Fd, u32> {
        let flags = O_RDONLY | O_CLOEXEC | O_NONBLOCK | if self.follow { 0 } else { O_NOFOLLOW };
        let fd = Fd(with_path_at(self.path, |dir, name| openat(dir, name, flags, 0))?);
        if identity(&fstat(fd.0)?) != identity(self.info) {
            return Err(EINVAL);
        }
        Ok(fd)
    }

    pub fn restore_atime(&self, fd: i32) -> Result<(), u32> {
        futimens(fd, Some(self.atime_update()))
    }

    fn restore_link_atime(&self) -> Result<(), u32> {
        with_path_at(self.path, |dir, name| {
            let current = fstatat(dir, name, AT_SYMLINK_NOFOLLOW)?;
            if identity(&current) != identity(self.info) {
                return Err(EINVAL);
            }
            if current.st_atim != self.info.st_atim {
                utimensat(dir, name, Some(self.atime_update()), AT_SYMLINK_NOFOLLOW)?;
            }
            Ok(())
        })
    }

    fn atime_update(&self) -> [Timespec; 2] {
        [
            self.info.st_atim,
            Timespec::new(0, dcpu32_user::stat::UTIME_OMIT),
        ]
    }
}

enum Task {
    Visit(Vec<u8>, Vec<u8>),
    Leave,
}

pub(super) struct Walker<'a> {
    options: &'a Options,
    seen: BTreeMap<Identity, Vec<u8>>,
    encode_links: bool,
    excluded: [Option<Identity>; 2],
    pub failed: bool,
}

impl<'a> Walker<'a> {
    pub fn new(options: &'a Options, excluded: [Option<Identity>; 2], encode_links: bool) -> Self {
        Self {
            options,
            seen: BTreeMap::new(),
            encode_links,
            excluded,
            failed: false,
        }
    }

    pub fn walk(
        &mut self,
        root: &[u8],
        emit: &mut impl FnMut(&Member, Option<i32>, &Source<'_>) -> Result<bool, u32>,
    ) -> Result<(), u32> {
        let name = match clean(root, true) {
            Ok(name) => name,
            Err(_) => {
                self.error(root, b"cannot use pathname as an archive member");
                return Ok(());
            }
        };
        let mut tasks = alloc::vec![Task::Visit(root.to_vec(), name)];
        let mut parents = Vec::new();
        while let Some(task) = tasks.pop() {
            match task {
                Task::Visit(path, name) => {
                    self.entry(&path, &name, &mut tasks, &mut parents, emit)?
                }
                Task::Leave => {
                    parents.pop();
                }
            }
        }
        Ok(())
    }

    fn entry(
        &mut self,
        path: &[u8],
        name: &[u8],
        tasks: &mut Vec<Task>,
        parents: &mut Vec<Identity>,
        emit: &mut impl FnMut(&Member, Option<i32>, &Source<'_>) -> Result<bool, u32>,
    ) -> Result<(), u32> {
        let root_dev = parents.first().map(|id| id.0);
        let follow = self.options.follow_all || self.options.follow_operand && root_dev.is_none();
        let flags = if follow { 0 } else { AT_SYMLINK_NOFOLLOW };
        let info = match with_path_at(path, |dir, name| fstatat(dir, name, flags)) {
            Ok(info) => info,
            Err(_) => {
                self.error(path, b"cannot stat source member");
                return Ok(());
            }
        };
        if self.excluded.contains(&Some(identity(&info))) {
            return Ok(());
        }
        let kind = match info.st_mode & S_IFMT {
            S_IFREG => Kind::File,
            S_IFDIR => Kind::Directory,
            S_IFLNK => Kind::Symlink,
            S_IFIFO => Kind::Fifo,
            S_IFCHR => Kind::Character(Some(info.st_rdev)),
            S_IFBLK => Kind::Block(Some(info.st_rdev)),
            _ => {
                self.error(path, b"unsupported source file type");
                return Ok(());
            }
        };
        let mut member = Member {
            name: name.to_vec(),
            kind,
            target: Vec::new(),
            size: 0,
            mode: info.st_mode & 0o7777,
            uid: info.st_uid,
            gid: info.st_gid,
            mtime: info.st_mtim,
            atime: Some(info.st_atim),
        };
        let origin = Source {
            path,
            info: &info,
            follow,
        };
        let mut source = None;
        if kind.tracks_links() {
            if let Some(target) = self.seen.get(&identity(&info)) {
                member.kind = Kind::Hardlink;
                member.target.clone_from(target);
            }
        }
        if kind == Kind::File && (member.kind == Kind::File || self.options.link_data) {
            member.size = u64::try_from(info.st_size).map_err(|_| EINVAL)?;
            if !self.options.link_copy {
                match origin.open() {
                    Ok(fd) => source = Some(fd),
                    Err(_) => {
                        self.error(path, b"cannot open unchanged source member");
                        return Ok(());
                    }
                }
            }
        } else if member.kind == Kind::Symlink {
            let mut buffer = [0; PATH_MAX];
            let Ok(length) = with_path_at(path, |dir, name| readlinkat(dir, name, &mut buffer)) else {
                self.error(path, b"cannot read symbolic link");
                return Ok(());
            };
            member.target.extend_from_slice(&buffer[..length]);
            if self.options.reset_atime && origin.restore_link_atime().is_err() {
                self.error(path, b"cannot restore source access time");
            }
        } else if kind == Kind::Directory && parents.contains(&identity(&info)) {
            diagnostic(NAME, path, b"directory cycle");
            return Err(ELOOP);
        }
        let emitted = emit(&member, source.as_ref().map(|fd| fd.0), &origin);
        if let Some(fd) = source {
            if self.options.reset_atime && origin.restore_atime(fd.0).is_err() {
                self.error(path, b"cannot restore source access time");
            }
        }
        if emitted? && self.encode_links && member.kind.tracks_links() && info.st_nlink > 1 {
            self.seen.insert(identity(&info), member.name);
        }

        let may_descend = !self.options.one_device || root_dev.is_none_or(|dev| dev == info.st_dev);
        if kind == Kind::Directory && !self.options.directory_only && may_descend {
            let flags = O_RDONLY | O_DIRECTORY | O_CLOEXEC | if follow { 0 } else { O_NOFOLLOW };
            let Ok(dir) = with_path_at(path, |dir, name| openat(dir, name, flags, 0)).map(Fd) else {
                self.error(path, b"cannot open source directory");
                return Ok(());
            };
            if !fstat(dir.0).is_ok_and(|opened| identity(&opened) == identity(&info)) {
                self.error(path, b"source directory changed during traversal");
                return Ok(());
            }
            parents.push(identity(&info));
            tasks.push(Task::Leave);
            let start = tasks.len();
            let mut entries = [DirEntry::EMPTY; 8];
            let read = loop {
                let count = match read_dir(dir.0, &mut entries, 0) {
                    Ok(0) => break Ok(()),
                    Ok(count) => count,
                    Err(error) => break Err(error),
                };
                for entry in &entries[..count] {
                    let child = entry.name();
                    if matches!(child, b"." | b"..") {
                        continue;
                    }
                    let source = join(path, child);
                    let destination = if name == b"." {
                        child.to_vec()
                    } else {
                        join(name, child)
                    };
                    tasks.push(Task::Visit(source, destination));
                }
            };
            if self.options.reset_atime && origin.restore_atime(dir.0).is_err() {
                self.error(path, b"cannot restore source access time");
            }
            read?;
            tasks[start..].reverse();
        }
        Ok(())
    }

    fn error(&mut self, path: &[u8], message: &[u8]) {
        diagnostic(NAME, path, message);
        self.failed = true;
    }
}

fn join(parent: &[u8], name: &[u8]) -> Vec<u8> {
    if parent.ends_with(b"/") {
        [parent, name].concat()
    } else {
        [parent, b"/", name].concat()
    }
}

pub(super) struct ArchiveFile {
    pub fd: Fd,
    destination: Vec<u8>,
    temporary: Vec<u8>,
    pub excludes: [Option<Identity>; 2],
    mode: u32,
}

impl ArchiveFile {
    pub fn new(path: &[u8]) -> Result<Self, u32> {
        let (parent, name) = match path.iter().rposition(|&byte| byte == b'/') {
            Some(0) => (b"/".as_slice(), &path[1..]),
            Some(split) => (&path[..split], &path[split + 1..]),
            None => (b".".as_slice(), path),
        };
        if matches!(name, b"" | b"." | b"..") {
            return Err(EINVAL);
        }
        let mut root = [0; PATH_MAX];
        let root = realpath(parent, &mut root)?;
        let destination = join(root, name);
        let old = match lstat(&destination) {
            Ok(info) => Some(info),
            Err(ENOENT) => None,
            Err(error) => return Err(error),
        };
        let mode = old
            .filter(|info| info.st_mode & S_IFMT == S_IFREG)
            .map_or(0o666 & !current_umask()?, |info| info.st_mode & 0o777);
        let mut temporary = join(root, b".pax.XXXXXX");
        let fd = Fd(mkstemp(&mut temporary)?);
        let new = match fstat(fd.0) {
            Ok(info) => info,
            Err(error) => {
                let _ = unlink(&temporary);
                return Err(error);
            }
        };
        Ok(Self {
            fd,
            destination,
            temporary,
            excludes: [Some(identity(&new)), old.map(|info| identity(&info))],
            mode,
        })
    }

    pub fn append(
        &self,
        writer: &mut Writer,
        format: &mut Option<Format>,
    ) -> Result<(BTreeMap<Vec<u8>, Timespec>, u64), u32> {
        let mut times = BTreeMap::new();
        let fd = match open(&self.destination, O_RDONLY | O_CLOEXEC | O_NONBLOCK) {
            Ok(fd) => Fd(fd),
            Err(ENOENT) => return Ok((times, 0)),
            Err(error) => return Err(error),
        };
        if fstat(fd.0)?.st_mode & S_IFMT != S_IFREG {
            return Err(EINVAL);
        }
        let fields = tar::HeaderFields::default();
        let mut reader = Reader::new(fd.0, &fields)?;
        while let Some(member) = reader.header()? {
            reader.payload(member.size, None)?;
            if let Ok(name) = clean(&member.name, false) {
                times.insert(name, member.mtime);
            }
        }
        let (offset, existing_format, max_id, normalize) = match reader {
            Reader::Tar(reader) => {
                let existing = (reader.offset != 0).then_some(if reader.has_extended {
                    Format::Pax
                } else {
                    Format::Ustar
                });
                (reader.offset, existing, 0, reader.has_global)
            }
            Reader::Cpio(reader) => (reader.offset, Some(Format::Cpio), reader.max_id, false),
        };
        if let Some(existing) = existing_format {
            if format.is_some_and(|requested| requested != existing) {
                diagnostic(
                    NAME,
                    &self.destination,
                    b"append format does not match archive",
                );
                return Err(EINVAL);
            }
            *format = Some(existing);
        }
        dcpu32_user::lseek(fd.0, 0, dcpu32_user::SEEK_SET)?;
        if normalize {
            // Limit each global attribute to the original members it governs.
            let mut reader = tar::Reader::new(fd.0, None, &fields);
            while let Some(member) = reader.header()? {
                reader.copy_member(writer, member.size)?;
            }
        } else {
            // Keep the original records, excluding the end marker and padding.
            writer.payload(fd.0, offset)?;
        }
        Ok((times, max_id))
    }

    pub fn publish(mut self) -> Result<(), u32> {
        fchmod(self.fd.0, self.mode)?;
        fsync(self.fd.0)?;
        core::mem::replace(&mut self.fd, Fd(-1)).close()?;
        rename(&self.temporary, &self.destination)?;
        self.temporary.clear();
        Ok(())
    }
}

impl Drop for ArchiveFile {
    fn drop(&mut self) {
        if !self.temporary.is_empty() {
            let _ = unlink(&self.temporary);
        }
    }
}

pub(super) fn finish(mut writer: Writer) -> Result<(), u32> {
    writer.bytes(&tar::ZERO)?;
    writer.bytes(&tar::ZERO)?;
    writer.finish()
}

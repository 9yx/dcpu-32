//! Namespace and file operations shared by the POSIX requests.
use crate::{
    archive::{Archive, BlockDevice, File, MEMBER_PATH_MAX},
    dirent::{DirEntry, DIRENT_BYTES, DT_DIR},
    stat::Stat,
    tmpfs::TmpFs,
    EBUSY, EEXIST, EINVAL, EISDIR, ENOENT, ENOTDIR, EPERM, EROFS, EXDEV,
    O_ACCMODE, O_APPEND, O_CREAT, O_DIRECTORY, O_EXCL, O_RDONLY, O_TRUNC,
};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Node {
    Archive(File),
    TmpRoot,
    TmpFile(usize),
}

impl Node {
    pub(crate) fn is_directory(self) -> bool {
        match self {
            Self::Archive(file) => file.is_directory(),
            Self::TmpRoot => true,
            Self::TmpFile(_) => false,
        }
    }

    pub(crate) fn tmp_pin(self) -> u32 {
        match self {
            Self::TmpFile(index) => 1u32 << index,
            _ => 0,
        }
    }
}

pub(crate) struct FileSystem<'a, D: BlockDevice> {
    archive: Archive<D>,
    tmp: TmpFs<'a>,
}

const TMP_MOUNT: &[u8] = b"tmp";
const TMP_PREFIX: &[u8] = b"tmp/";
const ROOT_END: u64 = 1 << 33;

impl<'a, D: BlockDevice> FileSystem<'a, D> {
    pub(crate) const fn new(device: D) -> Self {
        Self { archive: Archive::new(device), tmp: TmpFs::new(&mut []) }
    }

    pub(crate) const fn set_tmpfs(&mut self, ram: &'a mut [u8]) {
        self.tmp = TmpFs::new(ram);
    }

    pub(crate) fn entry(&mut self, path: &[u8]) -> Result<Node, u32> {
        if path.is_empty() {
            Ok(Node::Archive(File::ROOT))
        } else if path == TMP_MOUNT {
            Ok(Node::TmpRoot)
        } else if let Some(name) = path.strip_prefix(TMP_PREFIX) {
            self.tmp.find(name).map(Node::TmpFile)
        } else {
            self.archive.entry(path).map(Node::Archive)
        }
    }

    pub(crate) fn open(
        &mut self, path: &[u8], directory: bool, flags: u32, mode: u32,
        live: impl FnOnce() -> u32,
    ) -> Result<Node, u32> {
        let create = flags & O_CREAT != 0;
        let directory = directory || flags & O_DIRECTORY != 0;
        let writable = flags & O_ACCMODE != O_RDONLY;
        let truncate = flags & O_TRUNC != 0;
        if flags & (O_CREAT | O_DIRECTORY) == O_CREAT | O_DIRECTORY || (truncate && !writable) {
            return Err(EINVAL);
        }
        let node = match self.entry(path) {
            Ok(_) if create && flags & O_EXCL != 0 => return Err(EEXIST),
            Ok(node) => node,
            Err(ENOENT) if create && !directory => {
                let name = path.strip_prefix(TMP_PREFIX).ok_or(EROFS)?;
                Node::TmpFile(self.tmp.create(name, mode, live)?)
            }
            Err(errno) => return Err(errno),
        };
        if directory && !node.is_directory() {
            return Err(ENOTDIR);
        }
        if writable && node.is_directory() {
            return Err(EISDIR);
        }
        match node {
            Node::Archive(_) if writable => return Err(EROFS),
            Node::TmpFile(index) if truncate => self.tmp.resize(index, 0)?,
            _ => (),
        }
        Ok(node)
    }

    pub(crate) fn unlink(&mut self, node: Node, path: &[u8]) -> Result<(), u32> {
        match node {
            Node::TmpFile(_) => self.tmp.unlink(path.strip_prefix(TMP_PREFIX).ok_or(ENOENT)?),
            Node::TmpRoot => Err(EBUSY),
            Node::Archive(file) if file.is_directory() => Err(EPERM),
            Node::Archive(_) => Err(EROFS),
        }
    }

    pub(crate) fn link(&mut self, source: Node, target: Option<Node>, new_path: &[u8]) -> Result<(), u32> {
        if target.is_some() {
            return Err(EEXIST);
        }
        if source.is_directory() {
            return Err(EPERM);
        }
        match (source, new_path.strip_prefix(TMP_PREFIX)) {
            (Node::TmpFile(index), Some(name)) => self.tmp.link(index, name),
            (Node::Archive(_), None) => Err(EROFS),
            _ => Err(EXDEV),
        }
    }

    pub(crate) fn rename(
        &mut self, source: Node, old_path: &[u8], target: Option<Node>, new_path: &[u8],
    ) -> Result<(), u32> {
        if target.is_some_and(Node::is_directory) && !source.is_directory() {
            return Err(EISDIR);
        }
        if matches!(source, Node::TmpRoot) || matches!(target, Some(Node::TmpRoot)) {
            return Err(EBUSY);
        }
        match (source, new_path.strip_prefix(TMP_PREFIX)) {
            (Node::TmpFile(_), Some(name)) => {
                self.tmp.rename(old_path.strip_prefix(TMP_PREFIX).ok_or(ENOENT)?, name)
            }
            (Node::Archive(_), None) if old_path == new_path => Ok(()),
            (Node::Archive(_), None) => Err(EROFS),
            _ => Err(EXDEV),
        }
    }

    pub(crate) fn resize(&mut self, node: Node, length: u64) -> Result<(), u32> {
        match node {
            Node::TmpFile(index) => self.tmp.resize(index, length),
            Node::Archive(_) => Err(EROFS),
            Node::TmpRoot => Err(EINVAL),
        }
    }

    pub(crate) fn stat(&self, node: Node) -> Stat {
        match node {
            Node::Archive(file) => file.stat(),
            Node::TmpRoot => TmpFs::root_stat(),
            Node::TmpFile(index) => self.tmp.stat(index),
        }
    }

    pub(crate) fn read(&mut self, node: Node, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        match node {
            Node::Archive(file) => self.archive.read(file, offset, output),
            Node::TmpRoot => Err(EISDIR),
            Node::TmpFile(index) => Ok(self.tmp.read(index, offset, output)),
        }
    }

    pub(crate) fn write(
        &mut self, node: Node, offset: u64, flags: u32, input: &[u8],
    ) -> Result<(usize, u64), u32> {
        let Node::TmpFile(index) = node else {
            return Err(EROFS);
        };
        self.tmp.write(index, offset, input, flags & O_APPEND != 0)
    }

    pub(crate) fn directory_path<'b>(
        &mut self, node: Node, output: &'b mut [u8; MEMBER_PATH_MAX],
    ) -> Result<&'b [u8], u32> {
        match node {
            Node::Archive(file) => self.archive.directory_path(file, output),
            Node::TmpRoot => Ok(TMP_MOUNT),
            Node::TmpFile(_) => Err(ENOTDIR),
        }
    }

    pub(crate) fn read_dir(
        &mut self, node: Node, cursor: u64, output: &mut [u8],
    ) -> Result<(usize, u64), u32> {
        match node {
            Node::Archive(file) if file.is_root() => {
                if cursor == ROOT_END {
                    return Ok((0, ROOT_END));
                }
                let (count, next) = self.archive.read_dir(file, cursor, output, |name| name != TMP_MOUNT)?;
                if next != self.archive.directory_end() || output.len() - count < DIRENT_BYTES {
                    return Ok((count, next));
                }
                DirEntry::encode(&mut output[count..count + DIRENT_BYTES], TmpFs::root_stat().st_ino, DT_DIR, TMP_MOUNT);
                Ok((count + DIRENT_BYTES, ROOT_END))
            }
            Node::Archive(file) => self.archive.read_dir(file, cursor, output, |_| true),
            Node::TmpRoot => self.tmp.read_dir(cursor, output, File::ROOT.stat().st_ino),
            Node::TmpFile(_) => Err(ENOTDIR),
        }
    }
}

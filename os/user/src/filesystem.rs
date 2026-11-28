//! Namespace and file operations shared by the POSIX requests.
use crate::{
    archive::{Archive, BlockDevice, File, MEMBER_PATH_MAX},
    dirent::{DirEntry, DIRENT_BYTES, DT_DIR},
    stat::Stat,
    tmpfs::{TmpFs, TmpNode},
    EBUSY, EEXIST, EINVAL, EISDIR, ELOOP, ENOENT, ENOTDIR, EPERM, EROFS, EXDEV,
    O_ACCMODE, O_APPEND, O_CREAT, O_DIRECTORY, O_EXCL, O_RDONLY, O_TRUNC,
};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Node {
    Archive(File),
    Tmp(TmpNode),
}

impl Node {
    pub(crate) fn is_directory(self) -> bool {
        match self {
            Self::Archive(file) => file.is_directory(),
            Self::Tmp(node) => node.is_directory(),
        }
    }

    pub(crate) fn tmp_pin(self) -> u32 {
        match self {
            Self::Tmp(node) => node.pin(),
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
            Ok(Node::Tmp(TmpNode::ROOT))
        } else if let Some(name) = path.strip_prefix(TMP_PREFIX) {
            self.tmp.find(name).map(Node::Tmp)
        } else {
            self.archive.entry(path).map(Node::Archive)
        }
    }

    pub(crate) fn open(
        &mut self, path: &[u8], node: Option<Node>, directory: bool, flags: u32, mode: u32,
        live: impl FnOnce() -> u32,
    ) -> Result<Node, u32> {
        let create = flags & O_CREAT != 0;
        let directory = directory || flags & O_DIRECTORY != 0;
        let writable = flags & O_ACCMODE != O_RDONLY;
        let truncate = flags & O_TRUNC != 0;
        if flags & (O_CREAT | O_DIRECTORY) == O_CREAT | O_DIRECTORY || (truncate && !writable) {
            return Err(EINVAL);
        }
        let node = match node {
            Some(_) if create && flags & O_EXCL != 0 => return Err(EEXIST),
            Some(node) => node,
            None if create && !directory => {
                let name = path.strip_prefix(TMP_PREFIX).ok_or(EROFS)?;
                Node::Tmp(self.tmp.create(name, mode, false, live)?)
            }
            None => return Err(ENOENT),
        };
        if self.is_symlink(node) {
            return Err(ELOOP);
        }
        if directory && !node.is_directory() {
            return Err(ENOTDIR);
        }
        if writable && node.is_directory() {
            return Err(EISDIR);
        }
        match node {
            Node::Archive(_) if writable => return Err(EROFS),
            Node::Tmp(node) if truncate => self.tmp.resize(node, 0)?,
            _ => (),
        }
        Ok(node)
    }

    pub(crate) fn mkdir(
        &mut self, path: &[u8], node: Option<Node>, mode: u32, live: impl FnOnce() -> u32,
    ) -> Result<(), u32> {
        if node.is_some() {
            return Err(EEXIST);
        }
        let name = path.strip_prefix(TMP_PREFIX).ok_or(EROFS)?;
        self.tmp.create(name, mode, true, live).map(|_| ())
    }

    pub(crate) fn symlink(
        &mut self, path: &[u8], node: Option<Node>, target: &[u8], live: impl FnOnce() -> u32,
    ) -> Result<(), u32> {
        if node.is_some() {
            return Err(EEXIST);
        }
        let name = path.strip_prefix(TMP_PREFIX).ok_or(EROFS)?;
        self.tmp.symlink(name, target, live)
    }

    pub(crate) fn is_symlink(&self, node: Node) -> bool {
        match node {
            Node::Archive(file) => file.is_symlink(),
            Node::Tmp(node) => self.tmp.is_symlink(node),
        }
    }

    pub(crate) fn read_link(&mut self, node: Node, output: &mut [u8]) -> Result<usize, u32> {
        match node {
            Node::Archive(file) => self.archive.read_link(file, output),
            Node::Tmp(node) if self.tmp.is_symlink(node) => Ok(self.tmp.read(node, 0, output)),
            Node::Tmp(_) => Err(EINVAL),
        }
    }

    pub(crate) fn remove(&mut self, node: Node, path: &[u8], directory: bool) -> Result<(), u32> {
        if directory && !node.is_directory() {
            return Err(ENOTDIR);
        }
        match node {
            Node::Tmp(TmpNode::ROOT) => Err(EBUSY),
            Node::Archive(file) if directory && file.is_root() => Err(EBUSY),
            _ if !directory && node.is_directory() => Err(EPERM),
            Node::Tmp(_) => self.tmp.unlink(path.strip_prefix(TMP_PREFIX).ok_or(ENOENT)?, directory),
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
            (Node::Tmp(node), Some(name)) => self.tmp.link(node, name),
            (Node::Archive(_), None) => Err(EROFS),
            _ => Err(EXDEV),
        }
    }

    pub(crate) fn rename(
        &mut self, source: Node, old_path: &[u8], target: Option<Node>, new_path: &[u8],
    ) -> Result<(), u32> {
        if let Some(target) = target {
            match (source.is_directory(), target.is_directory()) {
                (false, true) => return Err(EISDIR),
                (true, false) => return Err(ENOTDIR),
                _ => (),
            }
        }
        if matches!(source, Node::Tmp(TmpNode::ROOT)) || matches!(target, Some(Node::Tmp(TmpNode::ROOT))) {
            return Err(EBUSY);
        }
        match (source, new_path.strip_prefix(TMP_PREFIX)) {
            (Node::Tmp(_), Some(name)) => {
                let old = old_path.strip_prefix(TMP_PREFIX).ok_or(ENOENT)?;
                self.tmp.rename(old, name, MEMBER_PATH_MAX - TMP_PREFIX.len())
            }
            (Node::Archive(_), None) if old_path == new_path => Ok(()),
            (Node::Archive(_), None) => Err(EROFS),
            _ => Err(EXDEV),
        }
    }

    pub(crate) fn resize(&mut self, node: Node, length: u64) -> Result<(), u32> {
        match node {
            Node::Tmp(node) if !node.is_directory() => self.tmp.resize(node, length),
            Node::Archive(_) => Err(EROFS),
            Node::Tmp(_) => Err(EINVAL),
        }
    }

    pub(crate) fn stat(&self, node: Node) -> Stat {
        match node {
            Node::Archive(file) => file.stat(),
            Node::Tmp(node) => self.tmp.stat(node),
        }
    }

    pub(crate) fn read(&mut self, node: Node, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        match node {
            Node::Archive(file) => self.archive.read(file, offset, output),
            Node::Tmp(node) if node.is_directory() => Err(EISDIR),
            Node::Tmp(node) => Ok(self.tmp.read(node, offset, output)),
        }
    }

    pub(crate) fn write(
        &mut self, node: Node, offset: u64, flags: u32, input: &[u8],
    ) -> Result<(usize, u64), u32> {
        let Node::Tmp(node) = node else {
            return Err(EROFS);
        };
        if node.is_directory() {
            return Err(EISDIR);
        }
        self.tmp.write(node, offset, input, flags & O_APPEND != 0)
    }

    pub(crate) fn directory_path<'b>(
        &mut self, node: Node, output: &'b mut [u8; MEMBER_PATH_MAX],
    ) -> Result<&'b [u8], u32> {
        match node {
            Node::Archive(file) => self.archive.directory_path(file, output),
            Node::Tmp(node) if node.is_directory() => self.tmp.directory_path(node, TMP_MOUNT, output),
            Node::Tmp(_) => Err(ENOTDIR),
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
                let inode = self.tmp.stat(TmpNode::ROOT).st_ino;
                DirEntry::encode(&mut output[count..count + DIRENT_BYTES], inode, DT_DIR, TMP_MOUNT);
                Ok((count + DIRENT_BYTES, ROOT_END))
            }
            Node::Archive(file) => self.archive.read_dir(file, cursor, output, |_| true),
            Node::Tmp(node) if node.is_directory() => self.tmp.read_dir(node, cursor, output, File::ROOT.stat().st_ino),
            Node::Tmp(_) => Err(ENOTDIR),
        }
    }
}

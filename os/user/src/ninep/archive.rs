//! Read-only implementation of the 9P export port using the existing parser.

use super::{DirectoryEntry, Qid, StatFs, Tree};
use crate::{
    archive::{Archive, BlockDevice, DirectoryVisit, File, MEMBER_PATH_MAX},
    credentials::{AccessSubject, EXECUTE, READ},
    dirent::{DT_DIR, DT_LNK, DT_REG},
    stat::Stat,
    EACCES, EINVAL, ELOOP, ENAMETOOLONG, ENOENT, ENOTDIR, EOVERFLOW, EROFS, O_CREAT, O_DIRECTORY,
    O_NOFOLLOW, O_NONBLOCK, O_RDWR, O_TRUNC, O_WRONLY,
};

use super::wire::OPEN_LARGEFILE;

/// The construction site provides the authenticated UID, GID and groups.
/// The wire attach may select the root of this export using an empty aname.
pub struct ArchiveExport<'a, D: BlockDevice> {
    archive: Archive<D>,
    uid: u32,
    subject: AccessSubject<'a>,
}

impl<'a, D: BlockDevice> ArchiveExport<'a, D> {
    pub const fn new(device: D, uid: u32, gid: u32, groups: &'a [u32]) -> Self {
        Self {
            archive: Archive::new(device),
            uid,
            subject: AccessSubject::new(uid, gid, groups),
        }
    }
}

#[derive(Clone, Copy)]
pub struct ArchiveNode(File);

impl<D: BlockDevice> Tree for ArchiveExport<'_, D> {
    type Node = ArchiveNode;

    fn stat_fs(&mut self, _node: ArchiveNode) -> Result<StatFs, u32> {
        Ok(StatFs::from_posix(super::USTAR_SUPER_MAGIC, self.archive.statvfs()))
    }

    fn boot_mount(&self, ArchiveNode(file): ArchiveNode) -> Result<(&[u8], bool), u32> {
        if !file.is_root() {
            return Err(EINVAL);
        }
        Ok((b"", false))
    }

    fn attach(&mut self, _user: &[u8], uid: u32, export: &[u8]) -> Result<ArchiveNode, u32> {
        if uid != self.uid {
            return Err(EACCES);
        }
        if !export.is_empty() {
            return Err(ENOENT);
        }
        Ok(ArchiveNode(File::ROOT))
    }

    fn walk(&mut self, parent: ArchiveNode, name: &[u8]) -> Result<ArchiveNode, u32> {
        let ArchiveNode(parent) = parent;
        if !parent.is_directory() {
            return Err(ENOTDIR);
        }
        self.subject.permits(parent.access, EXECUTE)?;
        let mut path = [0; MEMBER_PATH_MAX];
        let directory = self.archive.directory_path(parent, &mut path)?;
        if name == b".." {
            return match directory.iter().rposition(|&byte| byte == b'/') {
                Some(split) => self.archive.entry(&directory[..split]).map(ArchiveNode),
                None => Ok(ArchiveNode(File::ROOT)),
            };
        }
        let mut start = directory.len();
        if start != 0 {
            *path.get_mut(start).ok_or(ENAMETOOLONG)? = b'/';
            start += 1;
        }
        let end = start + name.len();
        path.get_mut(start..end)
            .ok_or(ENAMETOOLONG)?
            .copy_from_slice(name);
        self.archive.entry(&path[..end]).map(ArchiveNode)
    }

    fn qid(&self, ArchiveNode(file): ArchiveNode) -> Qid {
        let kind = if file.is_directory() {
            DT_DIR
        } else if file.is_symlink() {
            DT_LNK
        } else {
            DT_REG
        };
        Qid::from_dirent(kind, file.inode())
    }

    fn sync(&mut self, _node: ArchiveNode, _data_only: bool) -> Result<(), u32> {
        Ok(())
    }

    fn stat(&self, ArchiveNode(file): ArchiveNode) -> Stat {
        file.stat()
    }

    fn link_count(&mut self, ArchiveNode(file): ArchiveNode) -> Result<Option<u32>, u32> {
        self.archive.link_count(file).map(Some)
    }

    fn read_link(
        &mut self,
        ArchiveNode(file): ArchiveNode,
        output: &mut [u8],
    ) -> Result<usize, u32> {
        if file.size > output.len() as u64 && file.is_symlink() {
            return Err(EOVERFLOW);
        }
        self.archive.read_link(file, output)
    }

    fn open(&mut self, ArchiveNode(file): ArchiveNode, flags: u32) -> Result<(), u32> {
        if flags & (O_CREAT | O_WRONLY | O_RDWR | O_TRUNC) != 0 {
            return Err(EROFS);
        }
        if flags & !(OPEN_LARGEFILE | O_DIRECTORY | O_NOFOLLOW | O_NONBLOCK) != 0 {
            return Err(EINVAL);
        }
        if file.is_symlink() {
            return Err(ELOOP);
        }
        if flags & O_DIRECTORY != 0 && !file.is_directory() {
            return Err(ENOTDIR);
        }
        self.subject.permits(file.access, READ)
    }

    fn read(
        &mut self,
        ArchiveNode(file): ArchiveNode,
        offset: u64,
        output: &mut [u8],
    ) -> Result<usize, u32> {
        self.archive.read(file, offset, output)
    }

    fn visit_directory(
        &mut self,
        ArchiveNode(dir): ArchiveNode,
        offset: u64,
        mut visit: impl FnMut(DirectoryEntry<'_>) -> bool,
    ) -> Result<(), u32> {
        self.archive
            .visit_directory(dir, offset, |inode, next, kind, name| {
                if visit(DirectoryEntry {
                    qid: Qid::from_dirent(kind, inode),
                    next,
                    kind,
                    name,
                }) {
                    DirectoryVisit::Continue
                } else {
                    DirectoryVisit::StopBefore
                }
            })?;
        Ok(())
    }
}

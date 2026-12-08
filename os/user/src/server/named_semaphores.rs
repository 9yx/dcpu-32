//! The POSIX service owns names, permissions and first publication.

use crate::tmpfs::TmpPins;
use super::Server;
use crate::{
    archive::BlockDevice, config::SEM_VALUE_MAX, descriptors::OpenFile,
    filesystem::Node, pathname::{named_object_name, ResolvedEntry}, stat::{S_IFMT, S_IFREG},
    protocol::{SEM_OPEN_BYTES, SEM_OPEN_EXTENDED, SEM_OPEN_EXTENDED_MAX, SEM_OPEN_FULL, SEM_OPEN_HEADER, SEM_OPEN_LEGACY_MAX},
    tmpfs::{TmpNode, SEMAPHORES},
    EEXIST, EINVAL, EIO, EMFILE, ENAMETOOLONG, ENOENT, O_CLOEXEC, O_CREAT, O_EXCL, O_RDWR,
};
use dcpu32_os_abi::vm::{SharedMapRequest, PAGE_SIZE, PROT_READ, PROT_WRITE};

impl<D: BlockDevice> Server<'_, D> {
    pub(super) fn open_named_semaphore(
        &mut self, slot: usize, caller: u32, flags: u32, size: usize, process_pins: TmpPins,
    ) -> Result<(u32, u64), u32> {
        let mut bytes = [0; SEM_OPEN_BYTES];
        let input = bytes.get_mut(..size).ok_or(ENAMETOOLONG)?;
        if input.len() < SEM_OPEN_HEADER || flags & !(O_CREAT | O_EXCL) != 0 {
            return Err(EINVAL);
        }
        (self.copy_input)(caller, input)?;
        let (header, tail) = input.split_at(SEM_OPEN_HEADER);
        let mode = u32::from_le_bytes(header[..4].try_into().unwrap());
        let initial = u32::from_le_bytes(header[4..8].try_into().unwrap());
        let encoded_count = u32::from_le_bytes(header[8..].try_into().unwrap());
        let version = SEM_OPEN_EXTENDED | SEM_OPEN_FULL;
        let count = (encoded_count & !version) as usize;
        let capacity = match encoded_count & version {
            0 => SEM_OPEN_LEGACY_MAX,
            SEM_OPEN_EXTENDED => SEM_OPEN_EXTENDED_MAX,
            SEM_OPEN_FULL => SEMAPHORES,
            _ => return Err(EINVAL),
        };
        if count > capacity || tail.len() < count * 8 {
            return Err(EINVAL);
        }
        let (known, name) = tail.split_at(count * 8);
        let name = named_object_name(name)?;
        let found = self.fs.named_object_entry(TmpNode::SEM_ROOT, name)?;
        let existing = found.parts().0;
        let credentials = self.processes[slot].credentials;
        if let Some(node) = existing {
            if flags & (O_CREAT | O_EXCL) == O_CREAT | O_EXCL {
                return Err(EEXIST);
            }
            let status = self.fs.stat(node)?;
            if status.st_mode & S_IFMT != S_IFREG || status.st_size != 4 {
                return Err(EIO);
            }
            let inode = status.st_ino;
            if known.chunks_exact(8).any(|entry| entry == inode.to_le_bytes()) {
                self.fs.require_access(credentials.effective(), node, crate::credentials::READ | crate::credentials::WRITE)?;
                return Ok((0, inode));
            }
        } else if flags & O_CREAT == 0 {
            return Err(ENOENT);
        } else if initial > SEM_VALUE_MAX {
            return Err(EINVAL);
        }
        if count == capacity {
            return Err(EMFILE);
        }

        let open_flags = (flags & O_CREAT) | O_RDWR | O_CLOEXEC;
        let fd = self.processes[slot].descriptors.open(open_flags, &mut self.files, |files, description| {
            self.fs.open(Some(description), found, &credentials, open_flags, mode & 0o777,
                         || files.tmp_pins() | process_pins, || Err(EINVAL))
        })?.fd;
        let OpenFile::Filesystem(index) = self.processes[slot].descriptors.get(fd)? else {
            unreachable!("semaphore export contains regular files")
        };
        let node = self.files.file_ref(index).node;
        let created = existing.is_none();
        let result = (|| {
            if created {
                self.fs.initialize_semaphore(node, initial)?;
            }
            let status = self.fs.stat(node)?;
            if status.st_size != 4 {
                return Err(EIO);
            }
            let request = SharedMapRequest {
                address: 0, length: PAGE_SIZE, protection: PROT_READ | PROT_WRITE, flags: 0, offset: 0,
            };
            let address = self.map_shared_request(slot, caller, fd, request)?;
            Ok((address, status.st_ino))
        })();
        self.processes[slot].descriptors.close(fd, &mut self.files).expect("temporary semaphore descriptor");
        if result.is_err() && created {
            let entry = ResolvedEntry::Child { parent: Node::temporary(TmpNode::SEM_ROOT), name, node: Some(node) };
            self.fs.remove(entry, &credentials, false)?;
        }
        result
    }
}

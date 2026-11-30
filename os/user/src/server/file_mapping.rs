//! Keep the open description until the kernel drops its last mapped page.
use dcpu32_os_abi::vm::{
    PreparedMapping, SharedMapRequest, SharedMapping, MAP_FIXED, PAGE_SIZE,
    PROT_EXEC, PROT_READ, PROT_WRITE,
};

use crate::{
    archive::BlockDevice, descriptors::OpenFile, stat::{S_IFMT, S_IFREG, Stat},
    EACCES, EINVAL, EIO, ENODEV, ENOMEM, ENOTSUP, EOVERFLOW, F_GETFL, O_ACCMODE, O_RDWR,
};

use super::Server;

pub(super) type Publish = fn(u32, PreparedMapping, u32) -> Result<u32, u32>;
pub(super) type MapShared = fn(
    u32, SharedMapping, &mut dyn FnMut(&mut [u8]) -> Result<(), u32>,
) -> Result<u32, u32>;

impl<D: BlockDevice> Server<'_, D> {
    pub const fn with_mapping_publish(mut self, publish: Publish) -> Self {
        self.publish_mapping = publish;
        self
    }

    pub const fn with_shared_mapping(mut self, map: MapShared) -> Self {
        self.map_shared = map;
        self
    }

    fn mapping_file(&mut self, slot: usize, fd: u32) -> Result<(usize, Stat), u32> {
        let OpenFile::Filesystem(index) = self.processes[slot].descriptors.get(fd)? else {
            return Err(ENODEV);
        };
        let description = *self.files.file_ref(index);
        if !description.can_read() {
            return Err(EACCES);
        }
        let stat = self.fs.stat(description.node)?;
        if stat.st_mode & S_IFMT != S_IFREG {
            return Err(ENODEV);
        }
        Ok((index, stat))
    }

    pub(super) fn publish_file_mapping(
        &mut self, slot: usize, caller: u32, fd: u32, size: usize,
    ) -> Result<u32, u32> {
        if size != PreparedMapping::BYTES {
            return Err(EINVAL);
        }
        let (index, _) = self.mapping_file(slot, fd)?;
        let mut bytes = [0; PreparedMapping::BYTES];
        (self.copy_input)(caller, &mut bytes)?;
        let mapping = PreparedMapping::from_bytes(bytes);
        let lease = self.files.retain_mapping(index)?;
        let result = (self.publish_mapping)(caller, mapping, lease);
        if result.is_err() {
            self.files.release_mapping(lease);
        }
        result
    }

    pub(super) fn map_shared_file(
        &mut self, slot: usize, caller: u32, fd: u32, size: usize,
    ) -> Result<u32, u32> {
        if size != SharedMapRequest::BYTES {
            return Err(EINVAL);
        }
        let mut bytes = [0; SharedMapRequest::BYTES];
        (self.copy_input)(caller, &mut bytes)?;
        let request = SharedMapRequest::from_bytes(bytes);
        if request.length == 0 || request.flags & !MAP_FIXED != 0
            || request.offset % u64::from(PAGE_SIZE) != 0
            || request.protection & !(PROT_READ | PROT_WRITE | PROT_EXEC) != 0
        {
            return Err(EINVAL);
        }
        if request.offset > i64::MAX as u64 - u64::from(request.length) {
            return Err(EOVERFLOW);
        }
        let writable = request.protection & PROT_WRITE != 0;
        if writable && self.processes[slot].descriptors.fcntl(fd, F_GETFL, 0, &mut self.files)?
            & O_ACCMODE != O_RDWR
        {
            return Err(EACCES);
        }
        let (index, stat) = self.mapping_file(slot, fd)?;
        let node = self.files.file_ref(index).node;
        if !self.fs.immutable_file(node)? {
            return Err(ENOTSUP);
        }
        if writable {
            return Err(EACCES);
        }
        let rounded = request.length.checked_add(PAGE_SIZE - 1).ok_or(ENOMEM)? & !(PAGE_SIZE - 1);
        let bytes = (stat.st_size.max(0) as u64).saturating_sub(request.offset).min(u64::from(rounded)) as u32;
        let (lease, fresh) = self.files.retain_shared_mapping(index, (stat.st_dev, stat.st_ino))?;
        let mapping = SharedMapping { request, lease, bytes, staging: 0 };
        let result = (self.map_shared)(caller, mapping, &mut |mut output| {
            let mut offset = request.offset;
            while !output.is_empty() {
                let count = self.fs.read(node, offset, output)?;
                if count == 0 {
                    return Err(EIO);
                }
                output = output.get_mut(count..).ok_or(EIO)?;
                offset += count as u64;
            }
            Ok(())
        });
        if result.is_err() && fresh {
            self.files.release_mapping(lease);
        }
        result
    }

    pub fn release_file_mappings(&mut self, mut leases: u64) {
        while leases != 0 {
            let bit = leases.trailing_zeros();
            leases &= leases - 1;
            self.files.release_mapping(bit + 1);
        }
        self.fs.close_released(self.files.take_closed_remote());
    }
}

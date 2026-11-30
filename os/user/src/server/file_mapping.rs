//! Keep the open description until the kernel drops its last mapped page.
use dcpu32_os_abi::vm::{PreparedMapping, PROT_WRITE};

use crate::{archive::BlockDevice, descriptors::OpenFile, stat::{S_IFMT, S_IFREG}, EACCES, EINVAL, ENODEV, ENOTSUP};

use super::Server;

pub(super) type Publish = fn(u32, PreparedMapping, u32, bool) -> Result<u32, u32>;

impl<D: BlockDevice> Server<'_, D> {
    pub const fn with_mapping_publish(mut self, publish: Publish) -> Self {
        self.publish_mapping = publish;
        self
    }

    pub(super) fn publish_file_mapping(
        &mut self, slot: usize, caller: u32, fd: u32, size: usize, shared: bool,
    ) -> Result<u32, u32> {
        if size != PreparedMapping::BYTES {
            return Err(EINVAL);
        }
        let OpenFile::Filesystem(index) = self.processes[slot].descriptors.get(fd)? else {
            return Err(ENODEV);
        };
        let description = *self.files.file_ref(index);
        if !description.can_read() {
            return Err(EACCES);
        }
        if self.fs.stat(description.node)?.st_mode & S_IFMT != S_IFREG {
            return Err(ENODEV);
        }
        let mut bytes = [0; PreparedMapping::BYTES];
        (self.copy_input)(caller, &mut bytes)?;
        let mapping = PreparedMapping::from_bytes(bytes);
        if shared {
            if mapping.protection & PROT_WRITE != 0 && !description.can_write() {
                return Err(EACCES);
            }
            if !self.fs.immutable_file(description.node)? {
                return Err(ENOTSUP);
            }
        }
        let lease = self.files.retain_mapping(index)?;
        let result = (self.publish_mapping)(caller, mapping, lease, shared);
        if result.is_err() {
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

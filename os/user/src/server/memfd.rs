use super::*;
use crate::memfd::*;

impl<D: BlockDevice> Request<'_, '_, D> {
    pub(super) fn create_memfd(
        &mut self,
        caller: u32,
        flags: u32,
        length: usize,
    ) -> Result<u32, u32> {
        validate_flags(flags)?;
        let mut name = [0; NAME_MAX + 1];
        let wire = name.get_mut(..length).ok_or(EINVAL)?;
        if wire.is_empty() {
            return Err(EINVAL);
        }
        (self.copy_input)(caller, wire)?;
        let label = wire.strip_suffix(&[0]).ok_or(EINVAL)?;
        if label.contains(&0) {
            return Err(EINVAL);
        }
        let open_flags = O_RDWR
            | if flags & MFD_CLOEXEC != 0 {
                O_CLOEXEC
            } else {
                0
            };
        let fd = self
            .descriptors
            .open(open_flags, self.files, |files, _| {
                self.fs.open_memfd(self.credentials, flags, &|| {
                    files.tmp_pins() | self.process_pins
                })
            })?
            .fd;
        let OpenFile::Filesystem(index) = self.descriptors.get(fd)? else {
            unreachable!()
        };
        self.files.name_memfd(index, label);
        self.fs.proc_memfd(self.files.file_ref(index).node,label);
        Ok(fd)
    }

    pub(super) fn file_seals(&mut self, fd: u32, op: u32, mask: u32) -> Result<u32, u32> {
        let OpenFile::Filesystem(index) = self.descriptors.get(fd)? else {
            return Err(EINVAL);
        };
        let file = *self.files.file_ref(index);
        if !file.memfd {
            let stat=self.fs.stat(file.node)?;
            if !self.fs.is_memfd(file.node,stat.st_ino){return Err(EINVAL)}
        }
        let current = self.fs.file_seals(file.node, F_GET_SEALS, 0)?;
        if op == F_GET_SEALS {
            return Ok(current);
        }
        if !file.can_write() {
            return Err(EPERM);
        }
        let executable = mask & F_SEAL_EXEC != 0 && self.fs.stat(file.node)?.st_mode & 0o111 != 0;
        let next = merged(current, mask, executable)?;
        if (next & !current) & F_SEAL_WRITE != 0 {
            if let Some(lease) = file
                .node
                .locking_file()
                .and_then(|object| self.files.shared_mapping_lease(object))
            {
                if (self.writable_mapping_leases)(1 << (lease - 1))? != 0 {
                    return Err(crate::EBUSY);
                }
            }
        }
        self.fs.file_seals(file.node, F_ADD_SEALS, mask)?;
        Ok(0)
    }
}

//! Discover file uses from the POSIX server's process and descriptor state.
use super::{Credentials, FinalLink, Node, OpenFile, Server, WorkingDirectory, pathname};
use crate::{
    EINVAL, EPERM, Message, PATH_MAX,
    archive::BlockDevice,
    file_usage::{CURRENT_DIRECTORY, FILESYSTEM, OPEN, RECORD_BYTES, ROOT_DIRECTORY},
    filesystem::{FileSystem, LookupMetadata},
    protocol::FILE_USAGE,
};
use dcpu32_os_abi::MAX_TASKS;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    device: u32,
    inode: u64,
}

impl Identity {
    fn of<D: BlockDevice>(fs: &mut FileSystem<'_, D>, node: Node) -> Result<Self, u32> {
        let stat = fs.resolved_metadata(node, LookupMetadata::Identity)?;
        Ok(Self { device: stat.st_dev, inode: stat.st_ino })
    }

    fn matches(self, other: Self, filesystem: bool) -> bool {
        self.device == other.device && (filesystem || self.inode == other.inode)
    }
}

impl<D: BlockDevice> Server<'_, D> {
    pub(super) fn file_usage(
        &mut self, caller: u32, request: Message, credentials: Credentials, cwd: WorkingDirectory,
    ) -> Result<u32, u32> {
        if !credentials.privileged() {
            return Err(EPERM);
        }
        let [operation, path_length, _, capacity] = request;
        if operation & !FILESYSTEM != FILE_USAGE || !(1..PATH_MAX).contains(&(path_length as usize))
            || (capacity as usize) < PATH_MAX
        {
            return Err(EINVAL);
        }
        let mut path = [0; PATH_MAX];
        let path = &mut path[..path_length as usize];
        (self.copy_input)(caller, path)?;
        if path.contains(&0) {
            return Err(EINVAL);
        }
        let (target, terminal) = pathname::with_entry(
            &mut self.fs, &cwd.relative(), credentials.effective(), path, FinalLink::Follow,
            |fs, entry| {
                let node = entry.existing()?;
                Ok((Identity::of(fs, node)?, node.terminal_device()))
            },
        )?;
        let filesystem = operation & FILESYSTEM != 0;
        let root = Identity::of(&mut self.fs, WorkingDirectory::ROOT.node())?;
        let root_usage = if target.matches(root, filesystem) { ROOT_DIRECTORY } else { 0 };
        let console = terminal.is_some() || (filesystem && target.device == crate::filesystem::DEV_MOUNT_ID);
        let mut response = [0; MAX_TASKS * RECORD_BYTES];
        let mut length = 0;
        for process in self.processes.iter().filter(|process| process.alive) {
            let mut usage = root_usage;
            if target.matches(Identity::of(&mut self.fs, process.cwd.node())?, filesystem) {
                usage |= CURRENT_DIRECTORY;
            }
            let tables = self.fd_groups.for_process(process.pid);
            for file in self.processes.iter().enumerate()
                .filter(|(index, _)| tables & (1 << index) != 0)
                .flat_map(|(_, owner)| owner.descriptors.open_files()) {
                let matches = match file {
                    OpenFile::Filesystem(index) => {
                        let node = self.files.file_ref(index).node;
                        target.matches(Identity::of(&mut self.fs, node)?, filesystem)
                            || (console && node.terminal_device().is_some())
                    }
                    OpenFile::Console(..) => console,
                    OpenFile::Pipe(..) => false,
                    OpenFile::Socket(index) => self.files.socket_binding(index).is_some_and(|(device, inode)| {
                        target.matches(Identity { device, inode }, filesystem)
                    }),
                };
                if matches {
                    usage |= OPEN;
                    break;
                }
            }
            if usage != 0 {
                for value in [process.pid, process.credentials.user.real, usage] {
                    response[length..length + 4].copy_from_slice(&value.to_le_bytes());
                    length += 4;
                }
            }
        }
        if length != 0 {
            (self.copy_caller)(caller, &response[..length])?;
        }
        Ok(length as u32)
    }
}

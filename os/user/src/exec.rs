//! Staging for execve. Only the trusted server passes pointers to the kernel.
//! Clients send path and arguments as independent inline IPC chunks.
use crate::tmpfs::TmpPins;
use crate::{
    archive::BlockDevice, credentials::{Credentials, FileAccess, EXECUTE}, filesystem::{FileSystem, Node},
    pathname::ResolvedEntry,
    stat::{Stat, S_IFMT, S_IFREG},
    E2BIG, EACCES, EINVAL, ENOMEM,
};
use dcpu32_os_abi::{exec_argument_bytes, ARG_MAX, EXEC_ARG_HEADER_BYTES, EXEC_ARG_MAX};

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
mod search;
#[cfg(target_arch = "dcpu32")]
pub(crate) use search::execvp_with_args;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) use search::exec_path;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) use crate::config::DEFAULT_PATH;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub use search::{execvp, execvp_iter};

#[cfg(any(target_arch = "dcpu32", test, all(target_arch="aarch64",target_os="none")))]
pub(crate) struct Arguments {
    bytes: [u8; EXEC_ARG_MAX],
    used: usize,
    counts: [u16; 2],
}

#[cfg(any(target_arch = "dcpu32", test, all(target_arch="aarch64",target_os="none")))]
impl Arguments {
    pub(crate) fn new() -> Self {
        Self { bytes: [0; EXEC_ARG_MAX], used: EXEC_ARG_HEADER_BYTES, counts: [0; 2] }
    }

    pub(crate) fn push(&mut self, group: usize, string: &[u8]) -> Result<(), u32> {
        if string.len() >= self.bytes.len() - self.used {
            return Err(E2BIG);
        }
        let end = self.used + string.len();
        let count = self.counts[0] as usize + self.counts[1] as usize + 1;
        if exec_argument_bytes(end + 1 - EXEC_ARG_HEADER_BYTES, count) > ARG_MAX {
            return Err(E2BIG);
        }
        if string.contains(&0) {
            return Err(EINVAL);
        }
        self.bytes[self.used..end].copy_from_slice(string);
        self.bytes[end] = 0;
        self.used = end + 1;
        self.counts[group] += 1;
        Ok(())
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    fn set_shell_arguments(&mut self, path: &[u8]) -> Result<(), u32> {
        let separator = path.starts_with(b"-") || path.starts_with(b"+");
        let prefix = [Some(b"sh".as_slice()), separator.then_some(b"--".as_slice()), Some(path)];
        let argc = self.counts[0].saturating_sub(1) + 2 + u16::from(separator);
        let tail = if self.counts[0] == 0 {
            EXEC_ARG_HEADER_BYTES
        } else {
            self.bytes[EXEC_ARG_HEADER_BYTES..self.used]
                .iter()
                .position(|&byte| byte == 0)
                .ok_or(EINVAL)? + EXEC_ARG_HEADER_BYTES + 1
        };
        let next = EXEC_ARG_HEADER_BYTES
            + prefix.iter().flatten().map(|value| value.len() + 1).sum::<usize>();
        let used = next + self.used - tail;
        let count = argc as usize + self.counts[1] as usize;
        if exec_argument_bytes(used - EXEC_ARG_HEADER_BYTES, count) > ARG_MAX {
            return Err(E2BIG);
        }

        // Move the original argv[1..] and environment together.
        self.bytes.copy_within(tail..self.used, next);
        let mut start = EXEC_ARG_HEADER_BYTES;
        for value in prefix.into_iter().flatten() {
            let end = start + value.len();
            self.bytes[start..end].copy_from_slice(value);
            self.bytes[end] = 0;
            start = end + 1;
        }
        self.counts[0] = argc;
        self.used = used;
        Ok(())
    }

    pub(crate) fn encoded(&mut self) -> &[u8] {
        self.bytes[..2].copy_from_slice(&self.counts[0].to_le_bytes());
        self.bytes[2..EXEC_ARG_HEADER_BYTES].copy_from_slice(&self.counts[1].to_le_bytes());
        &self.bytes[..self.used]
    }
}

/// One transfer per live PID. A zero expected size marks an inactive request.
pub(crate) struct ExecTransfer {
    bytes: [u8; EXEC_ARG_MAX],
    size: usize,
    received: usize,
    file: Option<Node>,
}

fn executable_access(stat: Stat, credentials: &Credentials) -> Result<FileAccess, u32> {
    if stat.st_mode & S_IFMT != S_IFREG {
        return Err(EACCES);
    }
    let access = FileAccess { mode: stat.st_mode, uid: stat.st_uid, gid: stat.st_gid };
    credentials.effective().permits(access, EXECUTE)?;
    Ok(access)
}

impl ExecTransfer {
    pub(crate) fn selected(&self)->Option<Node>{self.file}

    pub(crate) const fn new() -> Self {
        Self { bytes: [0; EXEC_ARG_MAX], size: 0, received: 0, file: None }
    }

    pub(crate) fn reset<D: BlockDevice>(&mut self, fs: &mut FileSystem<'_, D>) {
        self.size = 0;
        self.received = 0;
        if let Some(handle) = self.file.take().and_then(Node::remote_handle) {
            fs.release_remote(handle);
        }
    }

    pub(crate) fn tmp_pin(&self) -> TmpPins {
        self.file.map_or(TmpPins::EMPTY, Node::tmp_pin)
    }

    pub(crate) fn begin<D: BlockDevice>(&mut self, size: usize, fs: &mut FileSystem<'_, D>) -> Result<(), u32> {
        self.reset(fs);
        if size > EXEC_ARG_MAX {
            return Err(E2BIG);
        }
        if size < EXEC_ARG_HEADER_BYTES {
            return Err(EINVAL);
        }
        self.size = size;
        Ok(())
    }

    pub(crate) fn buffer<D: BlockDevice>(&mut self, size: usize, fs: &mut FileSystem<'_, D>) -> Result<&mut [u8], u32> {
        self.begin(size, fs)?;
        Ok(&mut self.bytes[..size])
    }

    pub(crate) fn set_file<D: BlockDevice>(
        &mut self, found: ResolvedEntry<'_>, fs: &mut FileSystem<'_, D>, credentials: &Credentials,
    ) -> Result<(), u32> {
        let file = found.existing()?;
        let stat = fs.stat(file)?;
        executable_access(stat, credentials)?;
        let held=fs.pin_executable(file,found.remote_object())?;
        fs.proc_opened(&found,held);
        self.file=Some(held);
        Ok(())
    }

    /// Returns the image's identity only after preparation succeeds.
    pub(crate) fn append<D: BlockDevice>(
        &mut self,
        offset: usize,
        chunk: &[u8],
        fs: &mut FileSystem<'_, D>,
        credentials: &Credentials,
        image: &mut [u8],
        stage: ExecStaging,
        prepare: impl FnMut(&[u8], &[u8]) -> Result<(), u32>,
    ) -> Result<Option<FileAccess>, u32> {
        let file = self.file.ok_or(EINVAL)?;
        if offset != self.received || chunk.len() > self.size - self.received {
            return Err(EINVAL);
        }
        let end = offset + chunk.len();
        self.bytes[offset..end].copy_from_slice(chunk);
        self.received = end;
        if end != self.size {
            return Ok(None);
        }
        Self::prepare_image(file, &self.bytes[..end], fs, credentials, image, stage, prepare)
            .map(Some)
    }

    pub(crate) fn prepare_image<D: BlockDevice>(
        file: Node, args: &[u8], fs: &mut FileSystem<'_, D>, credentials: &Credentials,
        image: &mut [u8], stage: ExecStaging, mut prepare: impl FnMut(&[u8], &[u8]) -> Result<(), u32>,
    ) -> Result<FileAccess, u32> {
        let argc = u16::from_le_bytes([args[0], args[1]]) as usize;
        let envc = u16::from_le_bytes([args[2], args[3]]) as usize;
        let strings = &args[EXEC_ARG_HEADER_BYTES..];
        if exec_argument_bytes(strings.len(), argc + envc) > ARG_MAX {
            return Err(E2BIG);
        }
        if (!strings.is_empty() && strings.last() != Some(&0))
            || strings.iter().filter(|&&b| b == 0).count() != argc + envc
        {
            return Err(EINVAL);
        }
        let stat = fs.stat(file)?;
        let mut identity = executable_access(stat, credentials)?;
        identity.mode = fs.exec_mode(file, identity.mode)?;
        let file_size = u64::try_from(stat.st_size).map_err(|_| ENOMEM)?;
        let file_length = u32::try_from(file_size).unwrap_or(u32::MAX);
        // ARM64 authenticates the complete ELF, including its signed trailer.
        let layout = if cfg!(all(target_arch="aarch64",target_os="none")) || file_size <= image.len() as u64 {
            dcpu32_os_abi::elf::Staging::prefix(file_length)
        } else {
            dcpu32_os_abi::elf::Staging::plan(file_length, |offset, bytes| {
                fs.read_image(file, u64::from(offset), bytes)
            })?
        };
        let size = layout.size();
        let mut load = |buffer: &mut [u8]| {
            let elf = layout.fill(file_length, buffer, |offset, bytes| {
                fs.read_image(file, u64::from(offset), bytes)
            })?;
            prepare(elf, args)
        };
        if let Some(elf) = image.get_mut(..size) {
            load(elf)?;
        } else {
            stage(size, &mut load)?;
        }
        Ok(identity)
    }
}

/// Run the loader once with temporary writable storage of at least the requested size.
pub type ExecStaging = fn(usize, &mut dyn FnMut(&mut [u8]) -> Result<(), u32>) -> Result<(), u32>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argument_counts_terminators_and_limits() {
        let mut a = Arguments::new();
        a.push(0, b"foo").unwrap();
        a.push(0, b"").unwrap();
        a.push(1, b"A=B").unwrap();
        assert_eq!(a.encoded(), b"\x02\0\x01\0foo\0\0A=B\0");
        assert_eq!(a.push(1, b"A\0B"), Err(EINVAL));
        let mut full = Arguments::new();
        let limit = crate::config::sysconf(crate::config::SC_ARG_MAX).unwrap().unwrap() as usize;
        let text_bytes = limit - exec_argument_bytes(0, 1);
        full.push(0, &[1; ARG_MAX][..text_bytes - 1]).unwrap();
        assert_eq!(full.encoded().len(), text_bytes + EXEC_ARG_HEADER_BYTES);
        assert_eq!(full.push(1, b""), Err(E2BIG));
        let mut many = Arguments::new();
        // An empty string costs one NUL and one four-byte pointer.
        for _ in 0..(limit - 8) / 5 {
            many.push(1, b"").unwrap();
        }
        assert_eq!(many.push(1, b""), Err(E2BIG));
    }
}

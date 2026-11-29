//! 9P adapter for the POSIX boot filesystem ports.

use super::{
    wire::{EPROTO, MAX_WALK},
    tmp_mount::TmpMount, Client, Fid, Opened, Qid, Walk,
};
use crate::{
    archive::MEMBER_PATH_MAX,
    dirent::{DirEntry, DIRENT_BYTES},
    filesystem::TemporaryPort,
    pathname::AbsolutePath,
    protocol::ABSOLUTE_MEMBER_MAX,
    server::{ArchivePort, RemoteHandle},
    stat::Stat,
    EBADF, EMFILE, ENOENT, EOVERFLOW, O_RDONLY,
};

type Exchange = fn(&mut [u8], usize) -> Result<usize, u32>;
// One root and two walking fids can be live in addition to the open files.
const OPEN_FILES: usize = 13;

#[derive(Clone, Copy)]
struct OpenFile {
    file: Opened,
    directory: Option<AbsolutePath>,
}

pub struct ArchiveMount<'a> {
    pub(super) client: Client<'a, Exchange>,
    pub(super) tmp: Option<TmpMount>,
    root: Option<Fid>,
    files: [Option<OpenFile>; OPEN_FILES],
}

impl<'a> ArchiveMount<'a> {
    pub const fn new(frame: &'a mut [u8], exchange: Exchange) -> Self {
        Self {
            client: Client::new(frame, exchange),
            root: None,
            tmp: None,
            files: [None; OPEN_FILES],
        }
    }

    pub const fn with_tmpfs(mut self) -> Self {
        self.tmp = Some(TmpMount::new());
        self
    }

    pub(super) fn root(&mut self) -> Result<Fid, u32> {
        if let Some(root) = self.root {
            return Ok(root);
        }
        self.client.negotiate()?;
        // The kernel authorizes the POSIX service to speak for its callers.
        let (root, _) = self.client.attach(0, b"root", b"")?;
        self.root = Some(root);
        Ok(root)
    }

    fn walk(&mut self, path: &[u8]) -> Result<Fid, u32> {
        let root = self.root()?;
        self.walk_from(root, path).map(|(fid, _)| fid)
    }

    pub(super) fn walk_from(&mut self, root: Fid, path: &[u8]) -> Result<(Fid, Option<Qid>), u32> {
        let mut current = root;
        let mut components = path
            .split(|&byte| byte == b'/')
            .filter(|part| !part.is_empty())
            .peekable();
        loop {
            let mut names = [&[][..]; MAX_WALK];
            let mut count = 0;
            for part in components.by_ref().take(MAX_WALK) {
                names[count] = part;
                count += 1;
            }
            let result = self.client.walk(current, &names[..count]);
            if current != root {
                let _ = self.client.clunk(current);
            }
            let (fid, qid) = match result? {
                Walk::Complete { fid, qid } => (fid, qid),
                Walk::Partial { .. } => return Err(ENOENT),
            };
            if components.peek().is_none() {
                return Ok((fid, qid));
            }
            current = fid;
        }
    }

    fn with_fid<T>(
        &mut self,
        path: &[u8],
        use_fid: impl FnOnce(&mut Client<'a, Exchange>, Fid) -> Result<T, u32>,
    ) -> Result<T, u32> {
        let fid = self.walk(path)?;
        let result = use_fid(&mut self.client, fid);
        let closed = self.client.clunk(fid);
        result.and_then(|value| closed.map(|()| value))
    }

    fn file(&self, handle: RemoteHandle) -> Result<OpenFile, u32> {
        self.files
            .get(handle.index())
            .copied()
            .flatten()
            .ok_or(EBADF)
    }
}

impl ArchivePort for ArchiveMount<'_> {
    fn stat(&mut self, path: &[u8]) -> Result<Stat, u32> {
        self.with_fid(path, |client, fid| {
            client.getattr(fid, 1).map(|(_, stat)| stat)
        })
    }

    fn read_link(&mut self, path: &[u8], output: &mut [u8]) -> Result<usize, u32> {
        self.with_fid(path, |client, fid| {
            let mut target = [0; MEMBER_PATH_MAX];
            let count = client.read_link(fid, &mut target)?.min(output.len());
            output[..count].copy_from_slice(&target[..count]);
            Ok(count)
        })
    }

    fn open(&mut self, path: &[u8], stat: Stat, directory: bool) -> Result<RemoteHandle, u32> {
        let slot = self.files.iter().position(Option::is_none).ok_or(EMFILE)?;
        let fid = self.walk(path)?;
        let result = self.client.open(fid, O_RDONLY).and_then(|file| {
            if file.qid.path == stat.st_ino {
                Ok(file)
            } else {
                Err(EPROTO)
            }
        });
        let file = match result {
            Ok(file) => file,
            Err(errno) => {
                let _ = self.client.clunk(fid);
                return Err(errno);
            }
        };
        self.files[slot] = Some(OpenFile {
            file,
            directory: directory.then(|| AbsolutePath::from_member(path)),
        });
        Ok(RemoteHandle::new(slot))
    }

    fn sync(&mut self, handle: RemoteHandle, data_only: bool) -> Result<(), u32> {
        let file = self.file(handle)?.file;
        self.client.sync(file, data_only)
    }

    fn read(&mut self, handle: RemoteHandle, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        self.read_open(self.file(handle)?.file, offset, output)
    }

    fn read_dir(
        &mut self, handle: RemoteHandle, cursor: u64, output: &mut [u8], hide: Option<&[u8]>,
    ) -> Result<(usize, u64, bool), u32> {
        self.list_open(self.file(handle)?.file, cursor, output, hide)
    }

    fn temporary(&mut self) -> Option<&mut dyn TemporaryPort> {
        if self.tmp.is_some() { Some(self) } else { None }
    }

    fn directory<'b>(
        &self,
        handle: RemoteHandle,
        output: &'b mut [u8; ABSOLUTE_MEMBER_MAX],
    ) -> Result<&'b [u8], u32> {
        let path = self.file(handle)?.directory.ok_or(crate::ENOTDIR)?;
        let bytes = path.member();
        output[..bytes.len()].copy_from_slice(bytes);
        Ok(&output[..bytes.len()])
    }

    fn close(&mut self, handle: RemoteHandle) {
        if let Some(file) = self.files[handle.index()].take() {
            let _ = self.client.clunk(file.file.fid);
        }
    }
}

impl ArchiveMount<'_> {
    pub(super) fn read_open(&mut self, file: Opened, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let limit = self.client.transfer_limit(file);
        let mut done = 0;
        while done < output.len() {
            let chunk = (output.len() - done).min(limit);
            let position = offset.checked_add(done as u64).ok_or(EOVERFLOW)?;
            let count = match self
                .client
                .read(file, position, &mut output[done..done + chunk])
            {
                Ok(count) => count,
                Err(_) if done != 0 => return Ok(done),
                Err(errno) => return Err(errno),
            };
            done += count;
            if count < chunk || count == 0 {
                break;
            }
        }
        Ok(done)
    }

    pub(super) fn list_open(
        &mut self,
        file: Opened,
        mut cursor: u64,
        output: &mut [u8],
        hide: Option<&[u8]>,
    ) -> Result<(usize, u64, bool), u32> {
        let mut written = 0;
        while output.len() - written >= DIRENT_BYTES {
            let mut page = self.client.read_directory(file, cursor, usize::MAX)?;
            let mut seen = false;
            while let Some(record) = page.next_entry()? {
                seen = true;
                let name = record.name;
                if record.next == cursor
                    || name.is_empty()
                    || name.len() > 255
                    || name.contains(&b'/')
                    || name.contains(&0)
                {
                    return Err(EPROTO);
                }
                cursor = record.next;
                if hide == Some(name) {
                    continue;
                }
                DirEntry::encode(
                    &mut output[written..written + DIRENT_BYTES],
                    record.qid.path,
                    record.kind,
                    name,
                );
                written += DIRENT_BYTES;
                if output.len() - written < DIRENT_BYTES {
                    return Ok((written, cursor, false));
                }
            }
            if !seen {
                return Ok((written, cursor, true));
            }
        }
        Ok((written, cursor, false))
    }
}

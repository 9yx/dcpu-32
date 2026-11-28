//! Output adapter for the POSIX archive port. The isolated export is immutable.

use super::{
    wire::{EPROTO, MAX_WALK},
    Client, Fid, Opened, Walk,
};
use crate::{
    archive::MEMBER_PATH_MAX,
    pathname::AbsolutePath,
    server::{ArchivePort, RemoteHandle},
    stat::Stat,
    EBADF, EMFILE, ENOENT, O_RDONLY,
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
    client: Client<'a, Exchange>,
    root: Option<Fid>,
    files: [Option<OpenFile>; OPEN_FILES],
}

impl<'a> ArchiveMount<'a> {
    pub const fn new(frame: &'a mut [u8], exchange: Exchange) -> Self {
        Self {
            client: Client::new(frame, exchange),
            root: None,
            files: [None; OPEN_FILES],
        }
    }

    fn root(&mut self) -> Result<Fid, u32> {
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
            current = match result? {
                Walk::Complete { fid, .. } => fid,
                Walk::Partial { .. } => return Err(ENOENT),
            };
            if components.peek().is_none() {
                return Ok(current);
            }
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

    fn read(&mut self, handle: RemoteHandle, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let file = self.file(handle)?.file;
        self.client.read(file, offset, output)
    }

    fn directory<'b>(
        &self,
        handle: RemoteHandle,
        output: &'b mut [u8; MEMBER_PATH_MAX],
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

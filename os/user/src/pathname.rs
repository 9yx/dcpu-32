//! Per-process pathname transfer. Lookup consumes the staged path, so a
//! retry starts with a new pathname.
use crate::{
    archive::{BlockDevice, MEMBER_PATH_MAX},
    filesystem::{FileSystem, Node},
    protocol::PATH_MAX,
    tmpfs::TmpNode,
    EINVAL, ENAMETOOLONG, ENOENT, ENOTDIR, O_ACCMODE, O_APPEND, O_CLOEXEC, O_CLOFORK,
    O_CREAT, O_DIRECTORY, O_EXCL, O_NONBLOCK, O_TRUNC,
};

#[derive(Clone, Copy)]
pub(crate) enum WorkingDirectory {
    Archive(AbsolutePath),
    Temporary(TmpNode),
}

impl WorkingDirectory {
    pub(crate) const ROOT: Self = Self::Archive(AbsolutePath::ROOT);

    pub(crate) fn at(node: Node, path: AbsolutePath) -> Self {
        match node {
            Node::Archive(_) => Self::Archive(path),
            Node::Tmp(node) => Self::Temporary(node),
        }
    }

    pub(crate) fn absolute<D: BlockDevice>(self, fs: &mut FileSystem<'_, D>) -> Result<AbsolutePath, u32> {
        match self {
            Self::Archive(path) => Ok(path),
            Self::Temporary(node) => {
                let mut output = [0; MEMBER_PATH_MAX];
                fs.directory_path(Node::Tmp(node), &mut output).map(AbsolutePath::from_member)
            }
        }
    }

    pub(crate) fn tmp_pin(self) -> u32 {
        match self {
            Self::Archive(_) => 0,
            Self::Temporary(node) => node.pin(),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct AbsolutePath {
    bytes: [u8; PATH_MAX],
    len: usize,
}

impl AbsolutePath {
    pub(crate) const ROOT: Self = {
        let mut bytes = [0; PATH_MAX];
        bytes[0] = b'/';
        Self { bytes, len: 1 }
    };

    pub(crate) fn from_member(member: &[u8]) -> Self {
        let mut path = Self::ROOT;
        path.len += member.len();
        path.bytes[1..path.len].copy_from_slice(member);
        path
    }

    pub(crate) fn c_string(&self) -> &[u8] {
        &self.bytes[..=self.len]
    }

    pub(crate) fn member(&self) -> &[u8] {
        &self.bytes[1..self.len]
    }

    fn parent(&mut self) {
        if let Some(slash) = self.member().iter().rposition(|&byte| byte == b'/') {
            self.len = slash + 1;
        } else {
            self.len = 1;
        }
        self.bytes[self.len] = 0;
    }

    fn push(&mut self, component: &[u8]) -> Result<(), u32> {
        let start = self.len + usize::from(self.len > 1);
        let end = start + component.len();
        if end >= self.bytes.len() {
            return Err(ENAMETOOLONG);
        }
        if start > self.len {
            self.bytes[self.len] = b'/';
        }
        self.bytes[start..end].copy_from_slice(component);
        self.bytes[end] = 0;
        self.len = end;
        Ok(())
    }
}

pub(crate) struct Pathname {
    data: [u8; PATH_MAX - 1],
    size: usize,
    received: usize,
    pub(crate) flags: u32,
    pub(crate) mode: u32,
    operation: u32,
}

impl Pathname {
    pub(crate) const fn new() -> Self {
        Self { data: [0; PATH_MAX - 1], size: 0, received: 0, flags: 0, mode: 0, operation: 0 }
    }

    pub(crate) fn begin(&mut self, operation: u32, size: usize, flags: u32, mode: u32) -> Result<u32, u32> {
        self.size = 0;
        self.received = 0;
        if size == 0 {
            return Err(ENOENT);
        }
        if size > self.data.len() {
            return Err(ENAMETOOLONG);
        }
        validate_open_flags(flags)?;
        self.flags = flags;
        self.mode = mode;
        self.operation = operation;
        self.size = size;
        Ok(0)
    }

    pub(crate) fn is_for(&self, operation: u32) -> bool {
        self.size != 0 && self.operation == operation
    }

    pub(crate) fn append(&mut self, offset: usize, bytes: &[u8]) -> Result<bool, u32> {
        let end = self.received + bytes.len();
        if offset != self.received || bytes.is_empty() || end > self.size || bytes.contains(&0) {
            self.size = 0;
            return Err(EINVAL);
        }
        self.data[offset..end].copy_from_slice(bytes);
        self.received = end;
        Ok(end == self.size)
    }

    pub(crate) fn take<D: BlockDevice>(
        &mut self, cwd: &WorkingDirectory, fs: &mut FileSystem<'_, D>,
    ) -> Result<(Node, AbsolutePath), u32> {
        self.take_with(cwd, fs, existing)
    }

    pub(crate) fn take_with<D: BlockDevice, T>(
        &mut self, cwd: &WorkingDirectory, fs: &mut FileSystem<'_, D>,
        leaf: impl FnOnce(&mut FileSystem<'_, D>, &[u8], bool) -> Result<T, u32>,
    ) -> Result<(T, AbsolutePath), u32> {
        let size = core::mem::take(&mut self.size);
        if size == 0 || self.received != size {
            return Err(EINVAL);
        }
        lookup(fs, cwd, &self.data[..size], leaf)
    }

    pub(crate) fn ends_in_dot(&self) -> bool {
        ends_in_dot(&self.data[..self.size])
    }

    pub(crate) fn is_absolute(&self) -> Result<bool, u32> {
        if self.size == 0 || self.received != self.size {
            return Err(EINVAL);
        }
        Ok(self.data[0] == b'/')
    }
}

pub(crate) fn validate_open_flags(flags: u32) -> Result<(), u32> {
    let allowed = O_ACCMODE | O_APPEND | O_CLOEXEC | O_CLOFORK | O_CREAT
        | O_DIRECTORY | O_EXCL | O_NONBLOCK | O_TRUNC;
    if flags & !allowed != 0 || flags & O_ACCMODE == O_ACCMODE {
        return Err(EINVAL);
    }
    Ok(())
}

pub(crate) fn ends_in_dot(path: &[u8]) -> bool {
    path.rsplit(|&byte| byte == b'/')
        .find(|component| !component.is_empty())
        .is_some_and(|component| matches!(component, b"." | b".."))
}

pub(crate) fn resolve<D: BlockDevice>(
    fs: &mut FileSystem<'_, D>, cwd: &WorkingDirectory, path: &[u8],
) -> Result<(Node, AbsolutePath), u32> {
    lookup(fs, cwd, path, existing)
}

pub(crate) fn resolve_target<D: BlockDevice>(
    fs: &mut FileSystem<'_, D>, cwd: &WorkingDirectory, path: &[u8], missing_directory_error: u32,
) -> Result<(Option<Node>, AbsolutePath), u32> {
    lookup(fs, cwd, path, |fs, name, directory| match existing(fs, name, directory) {
        Ok(node) => Ok(Some(node)),
        Err(ENOENT) if !directory => Ok(None),
        Err(ENOENT) => Err(missing_directory_error),
        Err(errno) => Err(errno),
    })
}

fn existing<D: BlockDevice>(fs: &mut FileSystem<'_, D>, name: &[u8], directory: bool) -> Result<Node, u32> {
    let node = fs.entry(name)?;
    if directory && !node.is_directory() { Err(ENOTDIR) } else { Ok(node) }
}

pub(crate) fn lookup<D: BlockDevice, T>(
    fs: &mut FileSystem<'_, D>, cwd: &WorkingDirectory, path: &[u8],
    leaf: impl FnOnce(&mut FileSystem<'_, D>, &[u8], bool) -> Result<T, u32>,
) -> Result<(T, AbsolutePath), u32> {
    let mut normalized = if path.starts_with(b"/") { AbsolutePath::ROOT } else { cwd.absolute(fs)? };
    let mut parts = path.split(|&byte| byte == b'/').filter(|part| !part.is_empty()).peekable();
    while let Some(part) = parts.next() {
        match part {
            b"." => continue,
            b".." => {
                normalized.parent();
                continue;
            }
            _ => (),
        }
        normalized.push(part)?;
        if parts.peek().is_none() {
            let directory = path.ends_with(b"/");
            return Ok((leaf(fs, normalized.member(), directory)?, normalized));
        }
        if !fs.entry(normalized.member())?.is_directory() {
            return Err(ENOTDIR);
        }
    }
    let entry = leaf(fs, normalized.member(), true)?;
    Ok((entry, normalized))
}

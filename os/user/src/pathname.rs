//! Per-process pathname transfer. Lookup consumes the staged path, so a
//! retry starts with a new pathname.
use crate::{
    archive::{BlockDevice, File},
    credentials::{AccessSubject, Credentials, EXECUTE},
    filesystem::{FileSystem, Node},
    protocol::{ABSOLUTE_MEMBER_MAX, PATH_MAX},
    stat::{Stat, S_IFLNK, S_IFMT},
    tmpfs::TmpNode,
    EINVAL, ELOOP, ENAMETOOLONG, ENOENT, ENOTDIR, O_ACCMODE, O_APPEND, O_CLOEXEC, O_CLOFORK,
    O_CREAT, O_DIRECTORY, O_DSYNC, O_EXCL, O_EXEC, O_NOFOLLOW, O_NONBLOCK, O_RDONLY, O_RDWR, O_SEARCH,
    O_SYNC, O_TRUNC, O_WRONLY,
};

#[derive(Clone, Copy)]
pub(crate) enum WorkingDirectory {
    Archive(Node, AbsolutePath),
    Remote(Node),
    Temporary(TmpNode),
}

impl WorkingDirectory {
    pub(crate) const ROOT: Self = Self::Archive(Node::Archive(File::ROOT), AbsolutePath::ROOT);

    pub(crate) fn at(node: Node, path: AbsolutePath) -> Self {
        match node {
            Node::Archive(_) => Self::Archive(node, path),
            Node::Remote(stat, _) => Self::Archive(Node::Remote(stat, None), path),
            Node::Tmp(node) => Self::Temporary(node),
        }
    }

    pub(crate) fn node(&self) -> Node {
        match *self {
            Self::Archive(node, _) => node,
            Self::Remote(node) => node,
            Self::Temporary(node) => Node::Tmp(node),
        }
    }

    pub(crate) fn relative(&self) -> SearchBase {
        SearchBase { directory: *self, search_authorized: false }
    }

    pub(crate) fn absolute<D: BlockDevice>(&self, fs: &mut FileSystem<'_, D>) -> Result<AbsolutePath, u32> {
        match *self {
            Self::Archive(_, path) => Ok(path),
            Self::Remote(_) | Self::Temporary(_) => {
                let mut output = [0; ABSOLUTE_MEMBER_MAX];
                fs.directory_path(self.node(), &mut output).map(AbsolutePath::from_member)
            }
        }
    }

    pub(crate) fn tmp_pin(self) -> u32 {
        match self {
            Self::Archive(..) | Self::Remote(_) => 0,
            Self::Temporary(node) => node.pin(),
        }
    }

    pub(crate) fn remote(self) -> Option<crate::filesystem::RemoteHandle> {
        match self {
            Self::Remote(node) => node.remote_handle(),
            _ => None,
        }
    }
}

pub(crate) struct SearchBase {
    pub(crate) directory: WorkingDirectory,
    pub(crate) search_authorized: bool,
}

impl SearchBase {
    fn require_search<D: BlockDevice>(
        &self, fs: &mut FileSystem<'_, D>, subject: AccessSubject<'_>,
    ) -> Result<(), u32> {
        if !self.search_authorized && !subject.privileged() {
            fs.require_access(subject, self.directory.node(), EXECUTE)?;
        }
        Ok(())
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
        &mut self, base: &SearchBase, fs: &mut FileSystem<'_, D>, credentials: &Credentials,
        final_link: FinalLink,
    ) -> Result<Resolved, u32> {
        lookup(fs, base, credentials.effective(), self.consume()?, final_link)
    }

    pub(crate) fn take_entry<D: BlockDevice>(
        &mut self, base: &SearchBase, fs: &mut FileSystem<'_, D>, credentials: &Credentials,
        final_link: FinalLink,
    ) -> Result<ResolvedEntry<'_>, u32> {
        lookup_entry(fs, base, credentials.effective(), self.consume()?, final_link)
    }

    pub(crate) fn take_open<D: BlockDevice>(
        &mut self, base: &SearchBase, fs: &mut FileSystem<'_, D>, credentials: &Credentials, flags: u32,
    ) -> Result<ResolvedEntry<'_>, u32> {
        lookup_open(fs, base, credentials.effective(), self.consume()?, flags)
    }

    pub(crate) fn take_stat<D: BlockDevice>(
        &mut self, base: &SearchBase, fs: &mut FileSystem<'_, D>, credentials: &Credentials,
        final_link: FinalLink,
    ) -> Result<Stat, u32> {
        let path = self.consume()?;
        let subject = credentials.effective();
        if matches!(base.directory, WorkingDirectory::Temporary(_) | WorkingDirectory::Remote(_))
            && single_name(path)
        {
            let parent = base.directory.node();
            base.require_search(fs, subject)?;
            if let Some(stat) = fs.stat_child(parent, path)? {
                if !matches!(final_link, FinalLink::Follow) || stat.st_mode & S_IFMT != S_IFLNK {
                    return Ok(stat);
                }
            }
        }
        let node = lookup(fs, base, subject, path, final_link)?.existing()?;
        fs.stat(node)
    }

    fn consume(&mut self) -> Result<&[u8], u32> {
        let size = core::mem::take(&mut self.size);
        if size == 0 || self.received != size {
            return Err(EINVAL);
        }
        Ok(&self.data[..size])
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
        | O_DIRECTORY | O_DSYNC | O_EXCL | O_NOFOLLOW | O_NONBLOCK | O_SYNC | O_TRUNC;
    if flags & !allowed != 0
        || !matches!(flags & O_ACCMODE, O_RDONLY | O_WRONLY | O_RDWR | O_SEARCH | O_EXEC)
    {
        return Err(EINVAL);
    }
    Ok(())
}

pub(crate) fn ends_in_dot(path: &[u8]) -> bool {
    path.rsplit(|&byte| byte == b'/')
        .find(|component| !component.is_empty())
        .is_some_and(|component| matches!(component, b"." | b".."))
}

#[derive(Clone, Copy)]
pub(crate) enum FinalLink {
    Follow,
    // Inspect the link itself unless the pathname requires a directory.
    NoFollow,
    // Namespace mutations act on the named entry, including with a slash.
    Entry,
}

impl FinalLink {
    pub(crate) fn for_open(flags: u32) -> Self {
        if flags & (O_CREAT | O_EXCL) == O_CREAT | O_EXCL {
            Self::Entry
        } else if flags & O_NOFOLLOW != 0 {
            Self::NoFollow
        } else {
            Self::Follow
        }
    }
}

pub(crate) struct Resolved {
    pub(crate) path: AbsolutePath,
    pub(crate) node: Option<Node>,
    pub(crate) directory: bool,
    pub(crate) parent: Node,
}

impl Resolved {
    pub(crate) fn existing(&self) -> Result<Node, u32> {
        let node = self.node.ok_or(ENOENT)?;
        if self.directory && !node.is_directory() {
            return Err(ENOTDIR);
        }
        Ok(node)
    }
}

pub(crate) enum ResolvedEntry<'a> {
    Path(Resolved),
    Child { parent: Node, name: &'a [u8], node: Option<Node> },
}

pub(crate) enum EntryName<'a> {
    Member(&'a [u8]),
    Child(&'a [u8]),
}

impl ResolvedEntry<'_> {
    pub(crate) fn parts(&self) -> (Option<Node>, Node, bool, EntryName<'_>) {
        match self {
            Self::Path(found) => (found.node, found.parent, found.directory, EntryName::Member(found.path.member())),
            Self::Child { parent, name, node } => (*node, *parent, false, EntryName::Child(name)),
        }
    }
}

impl<'a> EntryName<'a> {
    pub(crate) fn basename(&self) -> &'a [u8] {
        match self {
            Self::Member(path) => path.rsplit(|&byte| byte == b'/').next().unwrap(),
            Self::Child(name) => name,
        }
    }

    pub(crate) fn member(&self) -> Result<&'a [u8], u32> {
        match self {
            Self::Member(path) => Ok(path),
            Self::Child(_) => Err(crate::EIO),
        }
    }
}

fn single_name(path: &[u8]) -> bool {
    !path.is_empty() && !path.contains(&b'/') && !matches!(path, b"." | b"..")
}

pub(crate) fn lookup_entry<'a, D: BlockDevice>(
    fs: &mut FileSystem<'_, D>, base: &SearchBase, subject: AccessSubject<'_>,
    path: &'a [u8], final_link: FinalLink,
) -> Result<ResolvedEntry<'a>, u32> {
    if let WorkingDirectory::Temporary(parent) = base.directory {
        if single_name(path) {
            base.require_search(fs, subject)?;
            let node = match fs.tmp_child(parent, path) {
                Ok(node) => Some(node),
                Err(ENOENT) => None,
                Err(error) => return Err(error),
            };
            if !matches!(final_link, FinalLink::Follow) || !node.is_some_and(|node| fs.is_symlink(Node::Tmp(node))) {
                return Ok(ResolvedEntry::Child { parent: Node::Tmp(parent), name: path, node: node.map(Node::Tmp) });
            }
        }
    }
    lookup(fs, base, subject, path, final_link).map(ResolvedEntry::Path)
}

pub(crate) fn lookup_open<'a, D: BlockDevice>(
    fs: &mut FileSystem<'_, D>, base: &SearchBase, subject: AccessSubject<'_>, path: &'a [u8], flags: u32,
) -> Result<ResolvedEntry<'a>, u32> {
    let final_link = FinalLink::for_open(flags);
    if let WorkingDirectory::Remote(parent) = base.directory {
        if flags & O_CREAT == 0 && single_name(path) {
            base.require_search(fs, subject)?;
            if let Some(stat) = fs.stat_child(parent, path)? {
                if !matches!(final_link, FinalLink::Follow) || stat.st_mode & S_IFMT != S_IFLNK {
                    let node = Some(Node::Remote(stat, None));
                    return Ok(ResolvedEntry::Child { parent, name: path, node });
                }
            }
        }
    }
    lookup_entry(fs, base, subject, path, final_link)
}

pub(crate) const SYMLOOP_MAX: usize = 40;

pub(crate) fn lookup<D: BlockDevice>(
    fs: &mut FileSystem<'_, D>, base: &SearchBase, subject: AccessSubject<'_>,
    path: &[u8], final_link: FinalLink,
) -> Result<Resolved, u32> {
    if path.is_empty() {
        return Err(ENOENT);
    }
    let absolute = path.starts_with(b"/");
    let mut normalized = if absolute { AbsolutePath::ROOT } else { base.directory.absolute(fs)? };
    let mut enclosing = Some(if absolute { Node::Archive(File::ROOT) } else { base.directory.node() });
    let mut search_authorized = !absolute && base.search_authorized;
    let mut expanded = [0; PATH_MAX - 1];
    let mut expanded_len = 0;
    let mut followed = 0;
    let mut start = 0;
    loop {
        let input = if followed == 0 { path } else { &expanded[..expanded_len] };
        while start < input.len() && input[start] == b'/' {
            start += 1;
        }
        let parent = match enclosing {
            Some(node) => node,
            None => fs.entry(normalized.member())?,
        };
        if start == input.len() {
            return Ok(Resolved {
                node: Some(parent), path: normalized, directory: true, parent,
            });
        }
        if !search_authorized && !subject.privileged() {
            fs.require_access(subject, parent, EXECUTE)?;
        }
        let mut end = start;
        while end < input.len() && input[end] != b'/' {
            end += 1;
        }
        let part = &input[start..end];
        let mut next = end;
        while next < input.len() && input[next] == b'/' {
            next += 1;
        }
        start = next;
        match part {
            b"." => continue,
            b".." => {
                normalized.parent();
                enclosing = None;
                search_authorized = false;
                continue;
            }
            _ => (),
        }
        normalized.push(part)?;
        let last = next == input.len();
        let trailing = end != input.len();
        let node = match fs.entry(normalized.member()) {
            Ok(node) => node,
            Err(ENOENT) if last => {
                return Ok(Resolved { node: None, path: normalized, directory: trailing, parent });
            }
            Err(errno) => return Err(errno),
        };
        let follow = !last || match final_link {
            FinalLink::Follow => true,
            FinalLink::NoFollow => trailing,
            FinalLink::Entry => false,
        };
        if follow && fs.is_symlink(node) {
            if followed == SYMLOOP_MAX {
                return Err(ELOOP);
            }
            let mut target = [0; PATH_MAX - 1];
            let size = fs.read_link(node, normalized.member(), &mut target)?;
            if size == 0 {
                return Err(ENOENT);
            }
            let target = &target[..size];
            let suffix = if target.iter().all(|&byte| byte == b'/') { next } else { end };
            let new_len = size + input.len() - suffix;
            if new_len > expanded.len() {
                return Err(ENAMETOOLONG);
            }
            if followed == 0 {
                expanded[size..new_len].copy_from_slice(&path[suffix..]);
            } else {
                expanded.copy_within(suffix..expanded_len, size);
            }
            expanded[..size].copy_from_slice(target);
            expanded_len = new_len;
            followed += 1;
            start = 0;
            if target.starts_with(b"/") {
                normalized = AbsolutePath::ROOT;
                enclosing = Some(Node::Archive(File::ROOT));
                search_authorized = false;
            } else {
                normalized.parent();
                enclosing = Some(parent);
            }
        } else if last {
            return Ok(Resolved { node: Some(node), path: normalized, directory: trailing, parent });
        } else if !node.is_directory() {
            return Err(ENOTDIR);
        } else {
            enclosing = Some(node);
            search_authorized = false;
        }
    }
}

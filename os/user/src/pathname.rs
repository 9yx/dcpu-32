//! Per-process pathname transfer. Lookup consumes the staged path, so a
//! retry starts with a new pathname.
use crate::tmpfs::TmpPins;
use crate::{
    archive::{BlockDevice, File},
    credentials::{AccessSubject, Credentials, EXECUTE},
    filesystem::{FileSystem, LinkSource, LookupHandle, LookupMetadata, Node, RemoteEntry, RemoteObject},
    protocol::{ABSOLUTE_MEMBER_MAX, PATH_MAX},
    stat::{Stat, S_IFLNK, S_IFMT},
    tmpfs::TmpNode,
    EINVAL, ELOOP, ENAMETOOLONG, ENOENT, ENOTDIR, O_ACCMODE, O_APPEND, O_CLOEXEC, O_CLOFORK,
    O_CREAT, O_DIRECTORY, O_DSYNC, O_EXCL, O_EXEC, O_NOCTTY, O_NOFOLLOW, O_NONBLOCK, O_RDONLY, O_RDWR, O_SEARCH,
    O_RSYNC, O_SYNC, O_TRUNC, O_TTY_INIT, O_WRONLY,
};

mod anchored;
pub(crate) mod mounts;

#[derive(Clone, Copy)]
pub(crate) struct WorkingDirectory {
    pub(crate) mount: usize,
    backing: DirectoryBase,
}

#[derive(Clone, Copy)]
enum DirectoryBase {
    Archive(Node, AbsolutePath),
    Remote(Node),
    Temporary(TmpNode),
}

impl WorkingDirectory {
    pub(crate) const ROOT: Self = Self { mount: 0, backing: DirectoryBase::Archive(Node::Archive(File::ROOT), AbsolutePath::ROOT) };

    pub(crate) fn at(node: Node, path: AbsolutePath) -> Self {
        let backing = match node {
            Node::Archive(_) => DirectoryBase::Archive(node, path),
            Node::Remote(stat, _) | Node::RemoteDevice(stat, ..) => DirectoryBase::Archive(Node::Remote(stat, None), path),
            Node::Tmp(node, _) | Node::TmpDevice(node, _) => DirectoryBase::Temporary(node),
        };
        Self { mount: 0, backing }
    }

    pub(crate) fn in_mount(mut self, mount: usize) -> Self {
        self.mount = mount;
        self
    }

    pub(crate) fn held(node: Node) -> Self {
        let backing = match node {
            Node::Tmp(n, _) => DirectoryBase::Temporary(n),
            _ => DirectoryBase::Remote(node),
        };
        Self { mount: 0, backing }
    }

    pub(crate) fn node(&self) -> Node {
        match self.backing {
            DirectoryBase::Archive(node, _) => node,
            DirectoryBase::Remote(node) => node,
            DirectoryBase::Temporary(node) => Node::temporary(node),
        }
    }

    pub(crate) fn relative(&self) -> SearchBase {
        SearchBase { directory: *self, search_authorized: false, mount_serial: None }
    }

    pub(crate) fn absolute<D: BlockDevice>(&self, fs: &mut FileSystem<'_, D>) -> Result<AbsolutePath, u32> {
        match self.backing {
            DirectoryBase::Archive(_, path) => Ok(path),
            DirectoryBase::Remote(_) | DirectoryBase::Temporary(_) => {
                let mut output = [0; ABSOLUTE_MEMBER_MAX];
                fs.directory_path(self.node(), &mut output).map(AbsolutePath::from_member)
            }
        }
    }

    pub(crate) fn tmp_pin(self) -> TmpPins {
        match self.backing {
            DirectoryBase::Archive(..) | DirectoryBase::Remote(_) => TmpPins::EMPTY,
            DirectoryBase::Temporary(node) => node.pin(),
        }
    }

    pub(crate) fn remote(self) -> Option<crate::filesystem::RemoteHandle> {
        match self.backing {
            DirectoryBase::Remote(node) => node.remote_handle(),
            _ => None,
        }
    }
}

pub(crate) struct SearchBase {
    pub(crate) mount_serial: Option<u32>,
    pub(crate) directory: WorkingDirectory,
    pub(crate) search_authorized: bool,
}

impl SearchBase {
    fn network_relative(&self, path: &[u8]) -> bool {
        !path.starts_with(b"/") && self.directory.remote().is_some_and(|handle| handle.mount() >= 2)
    }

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

    /// Reconstruct the name in this namespace from the backing directory
    /// and each covered mountpoint, including the old root after a pivot.
    pub(crate) fn visible<D: BlockDevice>(mut self, fs: &mut FileSystem<'_, D>, mut mount: usize) -> Result<Self, u32> {
        if !fs.mounts.translated() { return Ok(self); }
        let mut bytes = [0; ABSOLUTE_MEMBER_MAX];
        let mut start = bytes.len();
        loop {
            let (root, covered) = fs.mounts.tree().origin(mount)?;
            let prefix = fs.mounts.anchor(root)?.absolute(fs)?;
            let path = self.member();
            let suffix = if prefix.member().is_empty() {
                path
            } else if path == prefix.member() {
                &[]
            } else {
                path.strip_prefix(prefix.member()).and_then(|tail| tail.strip_prefix(b"/")).ok_or(ENOENT)?
            };
            if !suffix.is_empty() {
                if start < bytes.len() {
                    start = start.checked_sub(1).ok_or(ENAMETOOLONG)?;
                    bytes[start] = b'/';
                }
                let end = start;
                start = end.checked_sub(suffix.len()).ok_or(ENAMETOOLONG)?;
                bytes[start..end].copy_from_slice(suffix);
            }
            let Some(parent) = covered else { return Ok(Self::from_member(&bytes[start..])); };
            self = fs.mounts.anchor(parent.directory)?.absolute(fs)?;
            mount = parent.mount;
        }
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

    pub(crate) fn push(&mut self, component: &[u8]) -> Result<(), u32> {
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

    pub(crate) fn completes(&self, operation: u32, offset: usize, len: usize) -> bool {
        self.is_for(operation) && offset == self.received && self.size - self.received == len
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

    pub(crate) fn take_open<D: BlockDevice, T>(
        &mut self, base: &SearchBase, fs: &mut FileSystem<'_, D>, credentials: &Credentials, flags: u32,
        use_entry: impl FnOnce(&mut FileSystem<'_, D>, ResolvedEntry<'_>) -> Result<T, u32>,
    ) -> Result<T, u32> {
        with_open(fs, base, credentials.effective(), self.consume()?, flags, use_entry)
    }

    pub(crate) fn take_entry<D: BlockDevice, T>(
        &mut self, base: &SearchBase, fs: &mut FileSystem<'_, D>, credentials: &Credentials,
        final_link: FinalLink,
        use_entry: impl FnOnce(&mut FileSystem<'_, D>, ResolvedEntry<'_>) -> Result<T, u32>,
    ) -> Result<T, u32> {
        with_entry(fs, base, credentials.effective(), self.consume()?, final_link, use_entry)
    }

    pub(crate) fn take_stat<D: BlockDevice>(
        &mut self, base: &SearchBase, fs: &mut FileSystem<'_, D>, credentials: &Credentials,
        final_link: FinalLink, metadata: LookupMetadata,
    ) -> Result<Stat, u32> {
        Self::stat(base, fs, credentials, self.consume()?, final_link, metadata)
    }

    pub(crate) fn stat<D: BlockDevice>(
        base: &SearchBase, fs: &mut FileSystem<'_, D>, credentials: &Credentials, path: &[u8],
        final_link: FinalLink, metadata: LookupMetadata,
    ) -> Result<Stat, u32> {
        let subject = credentials.effective();
        if metadata == LookupMetadata::Full
            && !fs.mounts.translated() && matches!(base.directory.backing, DirectoryBase::Temporary(_) | DirectoryBase::Remote(_))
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
        if base.network_relative(path) {
            return anchored::resolve(fs, base, subject, path, final_link, metadata, |fs, entry| {
                fs.resolved_metadata(entry.existing()?, metadata)
            });
        }
        match lookup_with_limit(fs, base, subject, path, final_link, SYMLOOP_MAX, metadata) {
            Err(ENAMETOOLONG) if !path.starts_with(b"/") => {
                anchored::resolve(fs, base, subject, path, final_link, metadata, |fs, entry| {
                    let (node, _, directory, _) = entry.parts();
                    let node = node.ok_or(ENOENT)?;
                    if directory && !node.is_directory() { return Err(ENOTDIR) }
                    fs.resolved_metadata(node, metadata)
                })
            }
            result => fs.resolved_metadata(result?.existing()?, metadata),
        }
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
    // Opening a device never assigns a controlling terminal to a session.
    let allowed = O_ACCMODE | O_APPEND | O_CLOEXEC | O_CLOFORK | O_CREAT
        | O_DIRECTORY | O_DSYNC | O_EXCL | O_NOCTTY | O_NOFOLLOW | O_NONBLOCK | O_RSYNC | O_SYNC | O_TRUNC | O_TTY_INIT;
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
    // Tlink needs the fid of the named object, even when it is a symlink.
    LinkEntry,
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
    inherited_mount: bool,
    pub(crate) mount: usize,
    pub(crate) magic: Option<crate::filesystem::proc_links::Target>,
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
    Walked { mount: usize, node: Node, handle: Option<LookupHandle> },
    Anchored {
        mount: usize,
        parent: Node,
        parent_handle: Option<LookupHandle>,
        name: &'a [u8],
        node: Option<Node>,
        node_handle: Option<LookupHandle>,
        directory: bool,
    },
}

pub(crate) enum EntryName<'a> {
    Member(&'a [u8]),
    Child(&'a [u8]),
    Walked(Option<LookupHandle>),
    AnchoredChild {
        parent: LookupHandle,
        name: &'a [u8],
        node: Option<LookupHandle>,
    },
}

pub(crate) fn named_object_name(name: &[u8]) -> Result<&[u8], u32> {
    let member = name.strip_prefix(b"/").ok_or(EINVAL)?;
    if matches!(member, b"" | b"." | b"..") || member.contains(&b'/') || member.contains(&0) {
        return Err(EINVAL);
    }
    crate::tmpfs::TmpFs::check_name(member)?;
    Ok(member)
}

impl ResolvedEntry<'_> {
    pub fn mount_serial(&self, base: &SearchBase, mounts: &mounts::MountNamespaces) -> Option<u32> {
        let mount = self.mount(base);
        let inherited = match self {
            Self::Path(found) => found.inherited_mount,
            _ => mount == base.directory.mount,
        };
        if inherited {
            if let Some(serial) = base.mount_serial { return Some(serial); }
        }
        mounts.serial(mount)
    }

    pub fn mount(&self, base: &SearchBase) -> usize {
        match self {
            Self::Path(found) => found.mount,
            Self::Anchored { mount, .. } | Self::Walked { mount, .. } => *mount,
            Self::Child { .. } => base.directory.mount,
        }
    }

    pub(crate) fn existing(&self) -> Result<Node, u32> {
        let (node, _, directory, _) = self.parts();
        let node = node.ok_or(ENOENT)?;
        if directory && !node.is_directory() {
            return Err(ENOTDIR);
        }
        Ok(node)
    }

    pub(crate) fn remote_object(&self) -> Option<RemoteObject<'_>> {
        match self {
            Self::Path(found) => Some(RemoteObject::Path(found.path.member())),
            Self::Walked { handle, .. } | Self::Anchored { node_handle: handle, .. } => {
                handle.map(RemoteObject::Lookup)
            }
            Self::Child { .. } => None,
        }
    }

    pub(crate) fn parts(&self) -> (Option<Node>, Node, bool, EntryName<'_>) {
        match self {
            Self::Path(found) => (found.node, found.parent, found.directory, EntryName::Member(found.path.member())),
            Self::Child { parent, name, node } => (*node, *parent, false, EntryName::Child(name)),
            Self::Walked { node, handle, .. } => (Some(*node), *node, false, EntryName::Walked(*handle)),
            Self::Anchored { parent, parent_handle, name, node, node_handle, directory, .. } => {
                let name = parent_handle.map_or(EntryName::Child(name), |parent| EntryName::AnchoredChild {
                    parent, name, node: *node_handle,
                });
                (*node, *parent, *directory, name)
            }
        }
    }
}

impl<'a> EntryName<'a> {
    pub(crate) fn basename(&self) -> Result<&'a [u8], u32> {
        match self {
            Self::Member(path) => Ok(path.rsplit(|&byte| byte == b'/').next().unwrap()),
            Self::Child(name) | Self::AnchoredChild { name, .. } => Ok(name),
            Self::Walked(_) => Err(crate::EIO),
        }
    }

    pub(crate) fn member(&self) -> Result<&'a [u8], u32> {
        match self {
            Self::Member(path) => Ok(path),
            Self::Child(_) | Self::Walked(_) | Self::AnchoredChild { .. } => Err(crate::EIO),
        }
    }

    pub(crate) fn remote_entry(&self) -> Result<RemoteEntry<'a>, u32> {
        match self {
            Self::Member(path) => Ok(RemoteEntry::Path(path)),
            Self::AnchoredChild { parent, name, .. } => Ok(RemoteEntry::Anchored(*parent, name)),
            _ => Err(crate::EIO),
        }
    }

    pub(crate) fn link_source(&self) -> Result<LinkSource<'a>, u32> {
        match self {
            Self::Member(path) => Ok(LinkSource::Path(path)),
            Self::AnchoredChild { node: Some(fid), .. } => Ok(LinkSource::Held(*fid)),
            _ => Err(crate::EIO),
        }
    }
}

fn single_name(path: &[u8]) -> bool {
    !path.is_empty() && !path.contains(&b'/') && !matches!(path, b"." | b"..")
}

fn lookup_entry<'a, D: BlockDevice>(
    fs: &mut FileSystem<'_, D>, base: &SearchBase, subject: AccessSubject<'_>,
    path: &'a [u8], final_link: FinalLink,
) -> Result<ResolvedEntry<'a>, u32> {
    if let DirectoryBase::Temporary(parent) = base.directory.backing {
        if !fs.mounts.translated() && single_name(path) {
            base.require_search(fs, subject)?;
            let node = match fs.tmp_child(parent, path) {
                Ok(node) => Some(node),
                Err(ENOENT) => None,
                Err(error) => return Err(error),
            };
            if !matches!(final_link, FinalLink::Follow) || !node.is_some_and(|node| fs.is_symlink(Node::temporary(node))) {
                return Ok(ResolvedEntry::Child { parent: Node::temporary(parent), name: path, node: node.map(Node::temporary) });
            }
        }
    }
    lookup(fs, base, subject, path, final_link).map(ResolvedEntry::Path)
}

fn lookup_open<'a, D: BlockDevice>(
    fs: &mut FileSystem<'_, D>, base: &SearchBase, subject: AccessSubject<'_>, path: &'a [u8], flags: u32,
) -> Result<ResolvedEntry<'a>, u32> {
    let final_link = FinalLink::for_open(flags);
    if let DirectoryBase::Remote(parent) = base.directory.backing {
        if !fs.mounts.translated() && flags & O_CREAT == 0 && single_name(path) {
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

pub(crate) fn with_open<D: BlockDevice, T>(
    fs: &mut FileSystem<'_, D>, base: &SearchBase, subject: AccessSubject<'_>, path: &[u8], flags: u32,
    use_entry: impl FnOnce(&mut FileSystem<'_, D>, ResolvedEntry<'_>) -> Result<T, u32>,
) -> Result<T, u32> {
    if base.network_relative(path) {
        return anchored::resolve(fs, base, subject, path, FinalLink::for_open(flags), LookupMetadata::Full, use_entry);
    }
    let result = lookup_open(fs, base, subject, path, flags);
    with_relative_fallback(fs, base, subject, path, FinalLink::for_open(flags), result, use_entry)
}

pub(crate) fn with_entry<D: BlockDevice, T>(
    fs: &mut FileSystem<'_, D>, base: &SearchBase, subject: AccessSubject<'_>, path: &[u8], final_link: FinalLink,
    use_entry: impl FnOnce(&mut FileSystem<'_, D>, ResolvedEntry<'_>) -> Result<T, u32>,
) -> Result<T, u32> {
    if base.network_relative(path) {
        return anchored::resolve(fs, base, subject, path, final_link, LookupMetadata::Full, use_entry);
    }
    let result = lookup_entry(fs, base, subject, path, final_link);
    with_relative_fallback(fs, base, subject, path, final_link, result, use_entry)
}

fn with_relative_fallback<D: BlockDevice, T>(
    fs: &mut FileSystem<'_, D>, base: &SearchBase, subject: AccessSubject<'_>, path: &[u8], final_link: FinalLink,
    result: Result<ResolvedEntry<'_>, u32>,
    use_entry: impl FnOnce(&mut FileSystem<'_, D>, ResolvedEntry<'_>) -> Result<T, u32>,
) -> Result<T, u32> {
    match result {
        Err(ENAMETOOLONG) if !path.starts_with(b"/") => {
            anchored::resolve(fs, base, subject, path, final_link, LookupMetadata::Full, use_entry)
        }
        result => use_entry(fs, result?),
    }
}

pub(crate) const SYMLOOP_MAX: usize = 40;

#[derive(Clone, Copy)]
struct Component {
    start: usize,
    end: usize,
    next: usize,
    last: bool,
    trailing: bool,
}

fn component(bytes: &[u8], mut start: usize) -> Option<Component> {
    while start < bytes.len() && bytes[start] == b'/' { start += 1; }
    if start == bytes.len() { return None; }
    let mut end = start;
    while end < bytes.len() && bytes[end] != b'/' { end += 1; }
    let mut next = end;
    while next < bytes.len() && bytes[next] == b'/' { next += 1; }
    Some(Component { start, end, next, last: next == bytes.len(), trailing: end != bytes.len() })
}

impl FinalLink {
    fn follows(self, part: Component) -> bool {
        !part.last || match self {
            Self::Follow => true,
            Self::NoFollow => part.trailing,
            Self::Entry | Self::LinkEntry => false,
        }
    }
}

struct LinkPath<'a> {
    original: &'a [u8],
    expanded: [u8; PATH_MAX - 1],
    length: usize,
    followed: usize,
}

impl<'a> LinkPath<'a> {
    fn new(original: &'a [u8]) -> Self {
        Self { original, expanded: [0; PATH_MAX - 1], length: 0, followed: 0 }
    }

    fn bytes(&self) -> &[u8] {
        if self.followed == 0 { self.original } else { &self.expanded[..self.length] }
    }

    fn replace_link(&mut self, part: Component, target: &[u8]) -> Result<(), u32> {
        if target.is_empty() { return Err(ENOENT); }
        let suffix = if target.iter().all(|&byte| byte == b'/') { part.next } else { part.end };
        let length = target.len() + self.bytes().len() - suffix;
        if length > self.expanded.len() { return Err(ENAMETOOLONG); }
        if self.followed == 0 {
            self.expanded[target.len()..length].copy_from_slice(&self.original[suffix..]);
        } else {
            self.expanded.copy_within(suffix..self.length, target.len());
        }
        self.expanded[..target.len()].copy_from_slice(target);
        self.length = length;
        self.followed += 1;
        Ok(())
    }
}

pub(crate) fn lookup<D: BlockDevice>(
    fs: &mut FileSystem<'_, D>, base: &SearchBase, subject: AccessSubject<'_>,
    path: &[u8], final_link: FinalLink,
) -> Result<Resolved, u32> {
    lookup_with_limit(fs, base, subject, path, final_link, SYMLOOP_MAX, LookupMetadata::Full)
}

fn lookup_with_limit<D: BlockDevice>(
    fs: &mut FileSystem<'_, D>, base: &SearchBase, subject: AccessSubject<'_>,
    path: &[u8], final_link: FinalLink, link_limit: usize, metadata: LookupMetadata,
) -> Result<Resolved, u32> {
    if path.is_empty() {
        return Err(ENOENT);
    }
    let absolute = path.starts_with(b"/");
    let root = fs.mounts.tree().root();
    let mut inherited_mount = !absolute;
    let mut mount = if absolute { root.mount } else { base.directory.mount };
    let initial = if absolute { fs.mounts.anchor(root.directory)? } else { base.directory };
    let mut normalized = initial.absolute(fs)?;
    let mut enclosing = Some(initial.node());
    let mut search_authorized = !absolute && base.search_authorized;
    let mut input = LinkPath::new(path);
    let mut start = 0;
    loop {
        let parent = match enclosing {
            Some(node) => node,
            None => fs.lookup_entry(normalized.member(), metadata)?,
        };
        let Some(part) = component(input.bytes(), start) else {
            return Ok(Resolved {
                inherited_mount, mount, magic: None, node: Some(parent), path: normalized, directory: true, parent,
            });
        };
        if !search_authorized && !subject.privileged() {
            fs.require_access(subject, parent, EXECUTE)?;
        }
        start = part.next;
        let name = &input.bytes()[part.start..part.end];
        match name {
            b"." => continue,
            b".." => {
                if fs.mounts.translated() {
                    let location = mounts::Location { mount, directory: mounts::DirectoryId::of(parent) };
                    let Some(origin) = fs.mounts.tree().parent_origin(location) else { continue };
                    if origin != location {
                        normalized = fs.mounts.anchor(origin.directory)?.absolute(fs)?;
                        mount = origin.mount;
                        inherited_mount = false;
                    }
                }
                normalized.parent();
                enclosing = None;
                search_authorized = false;
                continue;
            }
            _ => (),
        }
        normalized.push(name)?;
        let mut node = match fs.lookup_entry(normalized.member(), metadata) {
            Ok(node) => node,
            Err(ENOENT) if part.last => {
                return Ok(Resolved { inherited_mount, mount, magic: None, node: None, path: normalized, directory: part.trailing, parent });
            }
            Err(errno) => return Err(errno),
        };
        if fs.mounts.translated() && node.is_directory() {
            let location = mounts::Location { mount, directory: mounts::DirectoryId::of(node) };
            let visible = fs.mounts.tree().enter(location);
            if visible != location {
                let anchor = fs.mounts.anchor(visible.directory)?;
                normalized = anchor.absolute(fs)?;
                node = anchor.node();
                mount = visible.mount;
                inherited_mount = false;
            }
        }
        if final_link.follows(part) && fs.is_symlink(node) {
            if input.followed == link_limit {
                return Err(ELOOP);
            }
            if let Some(target)=fs.proc_target(node)? {
                let held=fs.proc_node(target)?;
                if part.last {return Ok(Resolved {inherited_mount, mount, magic:Some(target),node:Some(held),path:normalized,directory:part.trailing,parent});}
                if !held.is_directory(){return Err(ENOTDIR)}
                let mut member=[0;crate::protocol::ABSOLUTE_MEMBER_MAX];
                normalized=AbsolutePath::from_member(fs.directory_path(held,&mut member)?);
                enclosing=Some(held);
                search_authorized=false;
                continue;
            }
            let mut target = [0; PATH_MAX - 1];
            let size = fs.read_link(node, normalized.member(), &mut target)?;
            let target = &target[..size];
            input.replace_link(part, target)?;
            start = 0;
            if target.starts_with(b"/") {
                let directory = fs.mounts.anchor(root.directory)?;
                normalized = directory.absolute(fs)?;
                enclosing = Some(directory.node());
                mount = root.mount;
                inherited_mount = false;
                search_authorized = false;
            } else {
                normalized.parent();
                enclosing = Some(parent);
            }
        } else if part.last {
            return Ok(Resolved { inherited_mount, mount, magic:None, node: Some(node), path: normalized, directory: part.trailing, parent });
        } else if !node.is_directory() {
            return Err(ENOTDIR);
        } else {
            enclosing = Some(node);
            search_authorized = false;
        }
    }
}

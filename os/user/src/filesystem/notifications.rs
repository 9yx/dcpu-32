//! Generate inode notifications after a successful operation on a mounted filesystem.
use crate::tmpfs::TmpPins;
use super::*;
use crate::linux_inotify::*;
const NAMES: usize = 255;
#[derive(Clone, Copy)]
struct Link {
    parent: Id,
    name: [u8; NAMES],
    len: u8,
}
impl Link {
    fn new(parent: Id, name: &[u8]) -> Option<Self> {
        if name.len() > NAMES || name.is_empty() {
            return None;
        }
        let mut out = Self {
            parent,
            name: [0; NAMES],
            len: name.len() as u8,
        };
        out.name[..name.len()].copy_from_slice(name);
        Some(out)
    }
    fn bytes(&self) -> &[u8] {
        &self.name[..self.len as usize]
    }
    fn same(&self, other: &Self) -> bool {
        self.parent == other.parent && self.bytes() == other.bytes()
    }
}
#[derive(Clone, Copy)]
struct Opened {
    id: Id,
    dir: bool,
    writable: bool,
    link: Option<Link>,
    unlinked: bool,
    deleted: bool,
}
pub(super) struct Locations {
    root: Option<Id>,
    end: usize,
    files: [Option<Opened>; super::REMOTE_MOUNTS * 32 + crate::descriptors::FILE_DESCRIPTIONS],
}
impl Locations {
    pub(super) const fn new() -> Self {
        Self {
            root: None,
            end: 0,
            files: [None; super::REMOTE_MOUNTS * 32 + crate::descriptors::FILE_DESCRIPTIONS],
        }
    }
}
impl<D: BlockDevice> FileSystem<'_, D> {
    fn notice_stat(&mut self, node: Node) -> Option<Stat> {
        match node {
            Node::Remote(s, _) | Node::RemoteDevice(s, ..) => Some(s),
            Node::Archive(f) if !f.is_root() || self.remote.is_none() => Some(f.stat()),
            _ => self.stat(node).ok(),
        }
    }
    fn object_id(&mut self, node: Node) -> Option<Id> {
        match node {
            Node::Tmp(t, _) | Node::TmpDevice(t, _) => {
                self.temp().identity(t).ok().map(|(dev, ino)| Id(dev, ino))
            }
            Node::Archive(f) if f.is_root() && self.remote.is_some() => {
                if self.locations.root.is_none() {
                    let s = self.notice_stat(node)?;
                    self.locations.root = Some(Id(s.st_dev, s.st_ino));
                }
                self.locations.root
            }
            _ => self.notice_stat(node).map(|s| Id(s.st_dev, s.st_ino)),
        }
    }

    fn name_at(&mut self, entry: &ResolvedEntry<'_>) -> Option<Link> {
        let (_, parent, _, name) = entry.parts();
        let name = name.basename().ok()?;
        Link::new(self.object_id(parent)?, name)
    }
    fn notice_target(&mut self, e: &ResolvedEntry<'_>) -> Option<(Id, bool, u32)> {
        if !self.notices.active() && self.locations.end == 0 && !self.proc_links.has_names() {
            return None;
        }
        let node = e.existing().ok()?;
        let s = self.notice_stat(node)?;
        Some((Id(s.st_dev, s.st_ino), node.is_directory(), s.st_nlink))
    }
    fn entry_event(&mut self, e: &ResolvedEntry<'_>, event: u32, cookie: u32) {
        if let Some(l) = self.name_at(e) {
            self.notices.send(l.parent, event, cookie, l.bytes(), false);
        }
    }
    fn location_index(node: Node) -> Option<usize> {
        if let Some(h) = node.remote_handle() {
            Some(h.mount() * 32 + h.index())
        } else if let Node::Tmp(_, Some(slot)) = node {
            Some(super::REMOTE_MOUNTS * 32 + usize::from(slot))
        } else {
            None
        }
    }
    fn open_notice(&mut self, entry: &ResolvedEntry<'_>, node: Node, flags: u32) {
        // Keep the dentry of an open fid, including files opened before a watch.
        let Some(id) = self.object_id(node) else {
            return;
        };
        let link = self.name_at(entry);
        let dir = node.is_directory();
        let mode = if dir { IN_ISDIR } else { 0 };
        let o = Opened {
            id,
            dir,
            writable: matches!(flags & O_ACCMODE, O_WRONLY | O_RDWR),
            link,
            unlinked: false,
            deleted: false,
        };
        if let Some(i) = Self::location_index(node) {
            self.locations.end = self.locations.end.max(i + 1);
            self.locations.files[i] = Some(o);
        }
        if !self.notices.active() {
            return;
        }
        if entry.parts().0.is_none() {
            self.entry_event(entry, IN_CREATE | mode, 0);
        }
        if flags & O_TRUNC != 0 && entry.parts().0.is_some() {
            self.open_event(o, IN_MODIFY);
        }
        self.open_event(o, IN_OPEN);
    }
    fn open_event(&mut self, o: Opened, event: u32) {
        let flags = event | if o.dir { IN_ISDIR } else { 0 };
        self.notices.send(o.id, flags, 0, &[], false);
        if let Some(l) = o.link {
            self.notices.send(l.parent, flags, 0, l.bytes(), o.unlinked);
        }
    }
    fn node_event(&mut self, node: Node, event: u32) {
        if !self.notices.active() {
            return;
        }
        if let Some(o) = Self::location_index(node).and_then(|i| self.locations.files[i]) {
            self.open_event(o, event);
        } else if let Some(s) = self.notice_stat(node) {
            self.notices.send(
                Id(s.st_dev, s.st_ino),
                event | if node.is_directory() { IN_ISDIR } else { 0 },
                0,
                &[],
                false,
            );
        }
    }
    fn removed(&mut self, old: Option<(Id, bool, u32)>, e: &ResolvedEntry<'_>) {
        let Some((id, dir, links)) = old else { return };
        if let Some(name) = self.name_at(e) {
            for loc in self.locations.files[..self.locations.end].iter_mut().flatten() {
                if loc.id == id && loc.link.is_some_and(|l| l.same(&name)) {
                    loc.unlinked = true;
                }
            }
        }
        let open = self.locations.files[..self.locations.end].iter().flatten().any(|o| o.id == id);
        self.notices.send(
            id,
            IN_ATTRIB | if dir { IN_ISDIR } else { 0 },
            0,
            &[],
            false,
        );
        if dir || links <= 1 && !open {
            self.notices.send(
                id,
                IN_DELETE_SELF | if dir { IN_ISDIR } else { 0 },
                0,
                &[],
                false,
            );
        }
        if links <= 1 {
            for o in self
                .locations.files[..self.locations.end].iter_mut()
                .flatten()
                .filter(|o| o.id == id)
            {
                o.deleted = true;
            }
        }
    }
    fn moved(&mut self, old: &ResolvedEntry<'_>, new: &ResolvedEntry<'_>) {
        let Some(old) = self.name_at(old) else { return };
        let new = self.name_at(new);
        for o in self.locations.files[..self.locations.end].iter_mut().flatten() {
            if !o.unlinked && o.link.is_some_and(|l| l.same(&old)) {
                o.link = new;
            }
        }
    }
    fn close_index(&mut self, i: usize) {
        if let Some(o) = self.locations.files[i].take() {
            while self.locations.end > 0 && self.locations.files[self.locations.end - 1].is_none() {
                self.locations.end -= 1;
            }
            if self.notices.active() {
                self.open_event(
                    o,
                    if o.writable {
                        IN_CLOSE_WRITE
                    } else {
                        IN_CLOSE_NOWRITE
                    },
                );
                if o.deleted
                    && !self
                        .locations.files[..self.locations.end].iter()
                        .flatten()
                        .any(|item| item.id == o.id)
                {
                    self.notices.send(o.id, IN_DELETE_SELF, 0, &[], false);
                }
            }
        }
    }
    pub(crate) fn close_tmp_notice(&mut self, i: usize) {
        self.close_index(super::REMOTE_MOUNTS * 32 + i);
    }
    pub(super) fn close_notices(&mut self, closed: [u32; super::REMOTE_MOUNTS]) {
        for (mount, mut bits) in closed.into_iter().enumerate() {
            while bits != 0 {
                let index = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                self.close_index(mount * 32 + index);
            }
        }
    }
    pub(crate) fn open(
        &mut self,
        description: Option<u16>,
        found: ResolvedEntry<'_>,
        credentials: &Credentials,
        flags: u32,
        mode: u32,
        live: impl Fn() -> TmpPins,
        open_terminal: impl FnOnce() -> Result<Option<crate::pty::PtyId>, u32>,
    ) -> Result<OpenTarget, u32> {
        let mut result = self.open_inner(&found, credentials, flags, mode, live, open_terminal)?;
        let node = match &mut result {
            OpenTarget::File(n) | OpenTarget::Fifo(n, ..) | OpenTarget::Pipe(n,..) => n,
        };
        if let Node::Tmp(_, slot) = node {
            *slot = description;
        }
        let node = *node;
        self.proc_opened(&found,node);
        self.open_notice(&found, node, flags);
        Ok(result)
    }
    pub(crate) fn bind_socket(
        &mut self,
        found: ResolvedEntry<'_>,
        credentials: &Credentials,
        live: impl Fn() -> TmpPins,
    ) -> Result<(u32, u64), u32> {
        let result = self.bind_socket_inner(&found, credentials, live)?;
        if self.notices.active() {
            self.entry_event(&found, IN_CREATE, 0);
        }
        Ok(result)
    }
    pub(crate) fn mkdir(
        &mut self,
        found: ResolvedEntry<'_>,
        credentials: &Credentials,
        mode: u32,
        live: impl Fn() -> TmpPins,
    ) -> Result<(), u32> {
        let result = self.mkdir_inner(&found, credentials, mode, live)?;
        if self.notices.active() {
            self.entry_event(&found, IN_CREATE | IN_ISDIR, 0);
        }
        Ok(result)
    }
    pub(crate) fn make_special(
        &mut self,
        found: ResolvedEntry<'_>,
        credentials: &Credentials,
        mode: u32,
        kind: SpecialFile,
        live: impl Fn() -> TmpPins,
    ) -> Result<(), u32> {
        let result = self.make_special_inner(&found, credentials, mode, kind, live)?;
        if self.notices.active() {
            self.entry_event(&found, IN_CREATE, 0);
        }
        Ok(result)
    }
    pub(crate) fn make_device(
        &mut self,
        found: ResolvedEntry<'_>,
        credentials: &Credentials,
        mode: u32,
        device: u32,
        authorized: bool,
        live: impl Fn() -> TmpPins,
    ) -> Result<(), u32> {
        let result = self.make_device_inner(&found, credentials, mode, device, authorized, live)?;
        if self.notices.active() {
            self.entry_event(&found, IN_CREATE, 0);
        }
        Ok(result)
    }
    pub(crate) fn symlink(
        &mut self,
        found: ResolvedEntry<'_>,
        credentials: &Credentials,
        target: &[u8],
        live: impl Fn() -> TmpPins,
    ) -> Result<(), u32> {
        let result = self.symlink_inner(&found, credentials, target, live)?;
        if self.notices.active() {
            self.entry_event(&found, IN_CREATE, 0);
        }
        Ok(result)
    }
    pub(crate) fn link(
        &mut self,
        source: ResolvedEntry<'_>,
        target: ResolvedEntry<'_>,
        credentials: &Credentials,
    ) -> Result<(), u32> {
        let result = self.link_inner(&source, &target, credentials)?;
        if self.notices.active() {
            self.entry_event(&target, IN_CREATE, 0);
            if let Some(id) = source.existing().ok().and_then(|node| self.object_id(node)) {
                self.notices.send(id, IN_ATTRIB, 0, &[], false);
            }
        }
        Ok(result)
    }
    pub(crate) fn remove(
        &mut self,
        found: ResolvedEntry<'_>,
        credentials: &Credentials,
        directory: bool,
    ) -> Result<(), u32> {
        if self.mounts.is_mountpoint(&found) { return Err(crate::EBUSY); }
        let old = self.notice_target(&found);
        let result = self.remove_inner(&found, credentials, directory)?;
        if self.notices.active() {
            self.entry_event(&found, IN_DELETE | if directory { IN_ISDIR } else { 0 }, 0);
        }
        self.proc_remove_name(&found);
        self.removed(old, &found);
        Ok(result)
    }
    pub(crate) fn rename(
        &mut self,
        source: ResolvedEntry<'_>,
        target: ResolvedEntry<'_>,
        credentials: &Credentials,
    ) -> Result<(), u32> {
        if self.mounts.is_mountpoint(&source) || self.mounts.is_mountpoint(&target) { return Err(crate::EBUSY); }
        let old = self.notice_target(&source);
        let replaced = self.notice_target(&target);
        let result = self.rename_inner(&source, &target, credentials)?;
        if let Some((id, dir, _)) = old {
            if replaced.map(|v| v.0) != Some(id) {
                let cookie = self.notices.cookie();
                let mode = if dir { IN_ISDIR } else { 0 };
                self.entry_event(&source, IN_MOVED_FROM | mode, cookie);
                self.entry_event(&target, IN_MOVED_TO | mode, cookie);
                self.notices.send(id, IN_MOVE_SELF | mode, 0, &[], false);
                self.removed(replaced, &target);
                self.proc_move_name(&source,&target);
                self.moved(&source, &target);
            }
        }
        Ok(result)
    }
    pub(crate) fn read(
        &mut self,
        node: Node,
        offset: u64,
        output: &mut [u8],
    ) -> Result<usize, u32> {
        if matches!(node, Node::Remote(stat, _) if crate::ninep::proc_maps_file(stat)) {
            self.publish_map_names()?;
        }
        let result = self.read_inner(node, offset, output)?;
        if result > 0 {
            self.node_event(node, IN_ACCESS);
        }
        Ok(result)
    }
    pub(crate) fn write(
        &mut self,
        node: Node,
        offset: u64,
        flags: u32,
        input: &[u8],
        limit: &mut FileSizeLimit,
    ) -> Result<(usize, u64), u32> {
        let result = self.write_inner(node, offset, flags, input, limit)?;
        if result.0 > 0 {
            self.node_event(node, IN_MODIFY);
        }
        Ok(result)
    }
    pub(crate) fn resize(
        &mut self,
        node: Node,
        length: u64,
        limit: &mut FileSizeLimit,
    ) -> Result<(), u32> {
        let result = self.resize_inner(node, length, limit)?;
        self.node_event(node, IN_MODIFY);
        Ok(result)
    }
    pub(crate) fn allocate(
        &mut self,
        node: Node,
        range: core::ops::Range<u64>,
        limit: &mut FileSizeLimit,
    ) -> Result<(), u32> {
        let result = self.allocate_inner(node, range, limit)?;
        self.node_event(node, IN_MODIFY);
        Ok(result)
    }
    pub(crate) fn chmod(
        &mut self,
        node: Node,
        resolved: Option<RemoteObject<'_>>,
        credentials: &Credentials,
        mode: u32,
    ) -> Result<(), u32> {
        let result = self.chmod_inner(node, resolved, credentials, mode)?;
        self.node_event(node, IN_ATTRIB);
        Ok(result)
    }
    pub(crate) fn chown(
        &mut self,
        node: Node,
        resolved: Option<RemoteObject<'_>>,
        credentials: &Credentials,
        uid: u32,
        gid: u32,
    ) -> Result<(), u32> {
        let result = self.chown_inner(node, resolved, credentials, uid, gid)?;
        self.node_event(node, IN_ATTRIB);
        Ok(result)
    }
    pub(crate) fn chmod_at(
        &mut self,
        entry: &ResolvedEntry<'_>,
        creds: &Credentials,
        mode: u32,
    ) -> Result<(), u32> {
        self.chmod_inner(entry.existing()?, entry.remote_object(), creds, mode)?;
        self.attribute_event(entry);
        Ok(())
    }
    pub(crate) fn chown_at(
        &mut self,
        entry: &ResolvedEntry<'_>,
        creds: &Credentials,
        uid: u32,
        gid: u32,
    ) -> Result<(), u32> {
        self.chown_inner(entry.existing()?, entry.remote_object(), creds, uid, gid)?;
        self.attribute_event(entry);
        Ok(())
    }
    pub(crate) fn times_at(
        &mut self,
        entry: &ResolvedEntry<'_>,
        creds: &Credentials,
        times: [TimeUpdate; 2],
    ) -> Result<(), u32> {
        self.set_times_inner(entry.existing()?, entry.remote_object(), creds, times)?;
        if times != [TimeUpdate::Omit; 2] {
            self.attribute_event(entry);
        }
        Ok(())
    }
    fn attribute_event(&mut self, entry: &ResolvedEntry<'_>) {
        if !self.notices.active() {
            return;
        }
        if let Ok(node) = entry.existing() {
            let event = IN_ATTRIB | if node.is_directory() { IN_ISDIR } else { 0 };
            if let Some(id) = self.object_id(node) {
                self.notices.send(id, event, 0, &[], false);
            }
            self.entry_event(entry, event, 0);
        }
    }

    pub(crate) fn set_times(
        &mut self,
        node: Node,
        resolved: Option<RemoteObject<'_>>,
        credentials: &Credentials,
        times: [TimeUpdate; 2],
    ) -> Result<(), u32> {
        let result = self.set_times_inner(node, resolved, credentials, times)?;
        if times != [TimeUpdate::Omit; 2] {
            self.node_event(node, IN_ATTRIB);
        }
        Ok(result)
    }
}

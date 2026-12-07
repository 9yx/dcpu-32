//! Directory mount crossings for one namespace. The filesystem supplies
//! stable directory identities; neither path strings nor 9P fids are compared.
use super::WorkingDirectory;
use crate::{filesystem::Node, EBUSY, EINVAL, ENOSPC};

use crate::allocator::Buffer;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Location<K> {
    pub mount: usize,
    pub directory: K,
}

#[derive(Clone, Copy)]
struct Mount<K> {
    serial: u32,
    root: K,
    covered: Option<Location<K>>,
}

pub(crate) struct MountTree<K: Copy> {
    root: usize,
    initial: Mount<K>,
    mounts: Buffer<Mount<K>>,
}

impl<K: Copy + Eq> MountTree<K> {
    pub const fn new(root: K) -> Self {
        Self { root: 0, initial: Mount { serial: 1, root, covered: None }, mounts: Buffer::new() }
    }

    fn copy_tree(&self) -> Result<Self, u32> {
        let mut mounts = Buffer::new();
        mounts.extend(&self.mounts)?;
        Ok(Self { root: self.root, initial: self.initial, mounts })
    }

    fn nodes(&self) -> impl Iterator<Item = &Mount<K>> {
        core::iter::once(&self.initial).chain(self.mounts.iter())
    }

    fn node(&self, id: usize) -> Option<&Mount<K>> {
        if id == 0 { Some(&self.initial) } else { self.mounts.get(id - 1) }
    }

    fn node_mut(&mut self, id: usize) -> &mut Mount<K> {
        if id == 0 { &mut self.initial } else { &mut self.mounts[id - 1] }
    }

    pub fn root(&self) -> Location<K> {
        self.mount_root(self.root)
    }

    fn mount_root(&self, id: usize) -> Location<K> {
        Location { mount: id, directory: self.node(id).expect("live mount").root }
    }

    pub fn origin(&self, id: usize) -> Result<(K, Option<Location<K>>), u32> {
        let mount = self.node(id).ok_or(crate::ENOENT)?;
        Ok((mount.root, mount.covered))
    }

    /// Follow mounts stacked on this directory in this particular mount.
    pub fn enter(&self, mut location: Location<K>) -> Location<K> {
        while let Some(id) = self.nodes().position(|m| m.covered == Some(location)) {
            location = self.mount_root(id);
        }
        location
    }

    /// Return the directory from which the backend should walk "..".
    /// At the namespace root the walk stays put.
    pub fn parent_origin(&self, mut location: Location<K>) -> Option<Location<K>> {
        loop {
            let Some(mount) = self.node(location.mount) else { return Some(location) };
            if location.directory != mount.root {
                return Some(location);
            }
            location = mount.covered?;
        }
    }

    pub fn bind(&mut self, source: K, target: Location<K>) -> Result<Location<K>, u32> {
        self.origin(target.mount)?;
        let covered = self.enter(target);
        self.mounts.extend(&[Mount { serial: 0, root: source, covered: Some(covered) }])?;
        Ok(self.mount_root(self.mounts.len()))
    }

    /// Both arguments have already undergone directory lookup, and the caller
    /// checked put_old is underneath new_root (including across child mounts).
    pub fn pivot(&mut self, new_root: Location<K>, put_old: Location<K>) -> Result<(), u32> {
        self.origin(new_root.mount)?;
        self.origin(put_old.mount)?;
        if new_root.mount == self.root || put_old.mount == self.root {
            return Err(EBUSY);
        }
        if new_root != self.mount_root(new_root.mount) {
            return Err(EINVAL);
        }
        let mut ancestor = put_old.mount;
        while ancestor != new_root.mount {
            ancestor = self.node(ancestor).and_then(|m| m.covered).ok_or(EINVAL)?.mount;
        }
        self.node_mut(new_root.mount).covered = None;
        self.node_mut(self.root).covered = Some(put_old);
        self.root = new_root.mount;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(mount: usize, directory: u64) -> Location<u64> { Location { mount, directory } }

    #[test]
    fn private_pivot_moves_old_tree_and_preserves_bind_aliases() {
        let mut parent = MountTree::new(1);
        let jail = parent.bind(20, at(0, 20)).unwrap();
        let same_inode = parent.bind(20, at(0, 30)).unwrap();
        let mut child = parent.copy_tree().unwrap();
        child.pivot(jail, at(jail.mount, 21)).unwrap();
        assert_eq!(child.root(), jail);
        assert_eq!(child.parent_origin(jail), None);
        let old = child.enter(at(jail.mount, 21));
        assert_eq!(old, parent.root());
        assert_eq!(child.parent_origin(old), Some(at(jail.mount, 21)));
        assert_eq!(child.enter(at(old.mount, 20)), at(old.mount, 20));
        assert_eq!(child.enter(at(old.mount, 30)), same_inode);
        assert_eq!(child.enter(at(same_inode.mount, 21)), at(same_inode.mount, 21));
        assert_eq!(parent.enter(at(0, 20)), jail);
        assert_eq!(parent.enter(at(jail.mount, 21)), at(jail.mount, 21));
    }

    #[test]
    fn invalid_pivot_preserves_mounts_and_put_old_can_be_on_a_child_mount() {
        let mut tree = MountTree::new(1);
        let jail = tree.bind(2, at(0, 2)).unwrap();
        let nested = tree.bind(3, at(jail.mount, 3)).unwrap();
        let peer = tree.bind(4, at(0, 4)).unwrap();
        assert_eq!(tree.pivot(at(jail.mount, 8), nested), Err(EINVAL));
        assert_eq!(tree.pivot(jail, peer), Err(EINVAL));
        assert_eq!(tree.pivot(jail, tree.root()), Err(EBUSY));
        assert_eq!(tree.enter(at(0, 2)), jail);
        tree.pivot(jail, nested).unwrap();
        assert_eq!(tree.enter(at(jail.mount, 3)), at(0, 1));
    }
}

/// A directory may be reached through multiple mounts. Its filesystem
/// identity stays independent of the namespace-local mount slot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct DirectoryId(pub u32, pub u64);

impl DirectoryId {
    pub fn of(node: Node) -> Self {
        match node {
            Node::Archive(file) if file.is_root() => BOOT_ROOT,
            Node::Archive(file) => Self(u32::MAX - 1, file.inode()),
            Node::Tmp(node, _) | Node::TmpDevice(node, _) => Self(u32::MAX, node.0 as u64 + 1),
            Node::Remote(stat, _) | Node::RemoteDevice(stat, ..) => Self(stat.st_dev, stat.st_ino),
        }
    }
}

pub(crate) const BOOT_ROOT: DirectoryId = DirectoryId(u32::MAX, 0);
pub(crate) const MOUNT_DEVICE: u32 = u32::MAX - 2;
const GROUPS: usize = dcpu32_os_abi::MAX_TASKS + 2;

#[derive(Clone, Copy)]
struct Member {
    tid: u32,
    pid: u32,
    group: usize,
}

pub(crate) struct MountNamespaces {
    members: [Member; dcpu32_os_abi::MAX_TASKS],
    trees: [MountTree<DirectoryId>; GROUPS],
    anchors: Buffer<(DirectoryId, WorkingDirectory)>,
    pub current: usize,
    next_serial: u32,
}

impl MountNamespaces {
    pub const fn new() -> Self {
        Self {
            members: [Member { tid: 0, pid: 0, group: 0 }; dcpu32_os_abi::MAX_TASKS],
            trees: [const { MountTree::new(BOOT_ROOT) }; GROUPS],
            anchors: Buffer::new(),
            current: 0,
            next_serial: 2,
        }
    }

    pub fn tree(&self) -> &MountTree<DirectoryId> {
        &self.trees[self.current]
    }

    pub fn serial(&self, mount: usize) -> Option<u32> {
        self.tree().node(mount).map(|node| node.serial)
    }

    pub fn translated(&self) -> bool {
        !self.tree().mounts.is_empty()
    }

    pub fn anchor(&self, id: DirectoryId) -> Result<WorkingDirectory, u32> {
        if id == BOOT_ROOT {
            return Ok(WorkingDirectory::ROOT);
        }
        self.anchors.iter().find(|(key, _)| *key == id)
            .map(|&(_, dir)| dir).ok_or(crate::EIO)
    }

    pub fn is_mountpoint(&self, entry: &super::ResolvedEntry<'_>) -> bool {
        let super::ResolvedEntry::Path(found) = entry else { return false; };
        let Some(node) = found.node.filter(|node| node.is_directory()) else { return false; };
        self.translated() && self.tree().origin(found.mount).is_ok_and(|(root, _)| root == DirectoryId::of(node))
    }

    pub fn tmp_pins(&self) -> u32 {
        self.anchors.iter().fold(0, |pins, (_, dir)| pins | dir.tmp_pin())
    }

    /// The caller owns both directory references. Transfer only references
    /// that become new anchors, leaving duplicates for the caller to close.
    pub fn attach(&mut self, bind: bool, dirs: &[WorkingDirectory; 2]) -> Result<[bool; 2], u32> {
        let locations = dirs.map(|dir| Location { mount: dir.mount, directory: DirectoryId::of(dir.node()) });
        let next = if bind { self.next_serial.checked_add(1).ok_or(crate::EOVERFLOW)? } else { self.next_serial };
        let mut take = [false; 2];
        let previous = self.anchors.len();
        for i in 0..2 {
            let id = locations[i].directory;
            if id != BOOT_ROOT && !self.anchors.iter().any(|(key, _)| *key == id) {
                if let Err(errno) = self.anchors.extend(&[(id, dirs[i])]) {
                    self.anchors.truncate(previous);
                    return Err(errno);
                }
                take[i] = true;
            }
        }
        let tree = &mut self.trees[self.current];
        let change = if bind {
            tree.bind(locations[0].directory, locations[1]).map(|location| {
                tree.node_mut(location.mount).serial = self.next_serial;
                self.next_serial = next;
            })
        } else {
            tree.pivot(locations[0], locations[1])
        };
        if let Err(errno) = change {
            self.anchors.truncate(previous);
            return Err(errno);
        }
        Ok(take)
    }

    pub fn group(&self, tid: u32) -> usize {
        dcpu32_os_abi::task_slot(tid).map_or(0, |i| {
            let member = self.members[i];
            if member.tid == tid { member.group } else { 0 }
        })
    }

    pub fn assign(&mut self, tid: u32, pid: u32, group: usize) {
        self.members[dcpu32_os_abi::task_slot(tid).expect("live task")] = Member { tid, pid, group };
    }

    pub fn inherit(&mut self, parent: u32, child: u32, pid: u32) {
        self.assign(child, pid, self.group(parent));
    }

    fn live_groups(&self, files: &crate::descriptors::OpenFiles) -> [bool; GROUPS] {
        let mut used = [false; GROUPS];
        used[0] = true;
        files.mark_inode_slots(MOUNT_DEVICE, &mut used);
        for member in &self.members {
            if member.tid != 0 { used[member.group] = true; }
        }
        used
    }

    pub fn has_anchors(&self) -> bool { !self.anchors.is_empty() }

    pub fn release_unused(&mut self, files: &crate::descriptors::OpenFiles, cursor: &mut usize)
        -> Option<crate::filesystem::RemoteHandle>
    {
        let live = self.live_groups(files);
        while *cursor < self.anchors.len() {
            let (id, dir) = self.anchors[*cursor];
            if self.trees.iter().zip(live).any(|(tree, live)| live && tree.nodes().any(|m|
                m.root == id || m.covered.is_some_and(|point| point.directory == id))) {
                *cursor += 1;
            } else {
                let last = self.anchors.len() - 1;
                self.anchors.swap(*cursor, last);
                self.anchors.truncate(last);
                if let Some(handle) = dir.remote() { return Some(handle); }
            }
        }
        None
    }

    pub fn copy_group(&mut self, tid: u32, files: &crate::descriptors::OpenFiles) -> Result<usize, u32> {
        let used = self.live_groups(files);
        let target = (1..GROUPS).find(|&index| !used[index]).ok_or(ENOSPC)?;
        let mut tree = self.trees[self.group(tid)].copy_tree()?;
        let count = u32::try_from(tree.mounts.len() + 1).map_err(|_| crate::EOVERFLOW)?;
        let next = self.next_serial.checked_add(count).ok_or(crate::EOVERFLOW)?;
        for (mount, serial) in core::iter::once(&mut tree.initial).chain(tree.mounts.iter_mut()).zip(self.next_serial..next) {
            mount.serial = serial;
        }
        self.next_serial = next;
        self.trees[target] = tree;
        Ok(target)
    }

    pub fn reset(&mut self, pid: u32, keep_leader: bool) {
        for member in &mut self.members {
            if member.pid == pid && !(keep_leader && member.tid == pid) { member.tid = 0; }
        }
    }

    pub fn exit(&mut self, tid: u32) {
        if let Some(slot) = dcpu32_os_abi::task_slot(tid) {
            if self.members[slot].tid == tid { self.members[slot].tid = 0; }
        }
    }
}

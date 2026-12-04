//! Directory mount crossings for one namespace. The filesystem supplies
//! stable directory identities; neither path strings nor 9P fids are compared.
use crate::{EBUSY, EINVAL, ENOSPC};

const SLOTS: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Location<K> {
    pub mount: usize,
    pub directory: K,
}

#[derive(Clone, Copy)]
struct Mount<K> {
    root: K,
    covered: Option<Location<K>>,
}

#[derive(Clone, Copy)]
pub(crate) struct MountTree<K> {
    root: usize,
    mounts: [Option<Mount<K>>; SLOTS],
}

impl<K: Copy + Eq> MountTree<K> {
    pub const fn new(root: K) -> Self {
        let mut mounts = [None; SLOTS];
        mounts[0] = Some(Mount { root, covered: None });
        Self { root: 0, mounts }
    }

    pub fn root(&self) -> Location<K> {
        self.mount_root(self.root)
    }

    fn mount_root(&self, id: usize) -> Location<K> {
        Location { mount: id, directory: self.mounts[id].expect("live mount").root }
    }

    /// Follow mounts stacked on this directory in this particular mount.
    pub fn enter(&self, mut location: Location<K>) -> Location<K> {
        while let Some(id) = self.mounts.iter().position(|m| m.is_some_and(|m| m.covered == Some(location))) {
            location = self.mount_root(id);
        }
        location
    }

    /// Return the directory from which the backend should walk "..".
    /// At the namespace root the walk stays put.
    pub fn parent_origin(&self, mut location: Location<K>) -> Option<Location<K>> {
        loop {
            let mount = self.mounts[location.mount].expect("live mount");
            if location.directory != mount.root {
                return Some(location);
            }
            location = mount.covered?;
        }
    }

    pub fn bind(&mut self, source: K, target: Location<K>) -> Result<Location<K>, u32> {
        let covered = self.enter(target);
        let id = self.mounts.iter().position(Option::is_none).ok_or(ENOSPC)?;
        self.mounts[id] = Some(Mount { root: source, covered: Some(covered) });
        Ok(self.mount_root(id))
    }

    /// Both arguments have already undergone directory lookup, and the caller
    /// checked put_old is underneath new_root (including across child mounts).
    pub fn pivot(&mut self, new_root: Location<K>, put_old: Location<K>) -> Result<(), u32> {
        if new_root.mount == self.root || put_old.mount == self.root {
            return Err(EBUSY);
        }
        if new_root != self.mount_root(new_root.mount) {
            return Err(EINVAL);
        }
        let mut ancestor = put_old.mount;
        while ancestor != new_root.mount {
            ancestor = self.mounts[ancestor].and_then(|m| m.covered).ok_or(EINVAL)?.mount;
        }
        self.mounts[new_root.mount].as_mut().unwrap().covered = None;
        self.mounts[self.root].as_mut().unwrap().covered = Some(put_old);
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
        let mut child = parent;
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
    pub current: usize,
}

impl MountNamespaces {
    pub const fn new() -> Self {
        Self {
            members: [Member { tid: 0, pid: 0, group: 0 }; dcpu32_os_abi::MAX_TASKS],
            trees: [MountTree::new(BOOT_ROOT); GROUPS],
            current: 0,
        }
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

    pub fn copy_group(&mut self, tid: u32, files: &crate::descriptors::OpenFiles) -> Result<usize, u32> {
        let mut used = [false; GROUPS];
        files.mark_inode_slots(MOUNT_DEVICE, &mut used);
        for m in &self.members {
            if m.tid != 0 { used[m.group] = true; }
        }
        let target = (1..GROUPS).find(|&index| !used[index]).ok_or(ENOSPC)?;
        self.trees[target] = self.trees[self.group(tid)];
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

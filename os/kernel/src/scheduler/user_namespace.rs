//! User and group IDs in tasks and filesystem credentials are canonical.
//! Map extents translate namespace IDs directly to those canonical IDs.
use super::{BufferOperation, Kernel, State, Task, EINVAL, EPERM, ESRCH, MAX_TASKS};
use dcpu32_os_abi::process::TaskMask;
use dcpu32_os_abi::{capability as cap, process::id_map as abi};

const EXTENTS: usize = abi::MAX_EXTENTS;

#[derive(Clone, Copy, Default)]
pub(super) struct Extent {
    pub inside: u32,
    pub outside: u32,
    pub count: u32,
}

impl Extent {
    const EMPTY: Self = Self { inside: 0, outside: 0, count: 0 };
    const IDENTITY: Self = Self { inside: 0, outside: 0, count: u32::MAX };
}

#[derive(Clone, Copy)]
pub(super) struct IdMap {
    extents: [Extent; EXTENTS],
    len: usize,
}

impl IdMap {
    const EMPTY: Self = Self { extents: [Extent::EMPTY; EXTENTS], len: 0 };
    const ROOT: Self = {
        let mut map = Self::EMPTY;
        map.extents[0] = Extent::IDENTITY;
        map.len = 1;
        map
    };

    fn translate(&self, id: u32, count: u32, outward: bool) -> Option<u32> {
        self.extents[..self.len].iter().find_map(|e| {
            let (from, to) = if outward { (e.inside, e.outside) } else { (e.outside, e.inside) };
            let offset = id.checked_sub(from)?;
            (offset.checked_add(count)? <= e.count).then(|| to + offset)
        })
    }

    pub(super) fn local(&self, id: u32) -> Option<u32> {
        self.translate(id, 1, false)
    }

    pub(super) fn install(&mut self, parent: &Self, requested: &[Extent]) -> Result<(), u32> {
        if self.len != 0 { return Err(EPERM); }
        if requested.is_empty() || requested.len() > EXTENTS { return Err(EINVAL); }
        // Keep the published length zero until every translated extent is valid.
        for (i, &e) in requested.iter().enumerate() {
            if e.count == 0 || e.inside.checked_add(e.count).is_none() || e.outside.checked_add(e.count).is_none() {
                return Err(EINVAL);
            }
            let outside = parent.translate(e.outside, e.count, true).ok_or(EPERM)?;
            let overlaps = |first: u32, old: u32, length: u32| first < old + length && old < first + e.count;
            if self.extents[..i].iter().any(|old| overlaps(e.inside, old.inside, old.count)
                || overlaps(outside, old.outside, old.count)) { return Err(EINVAL); }
            self.extents[i] = Extent { outside, ..e };
        }
        self.len = requested.len();
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(super) struct UserNamespace {
    identity: u32,
    pub open_files: u32,
    pub parent: u8,
    pub owner: u32,
    pub allow_setgroups: bool,
    pub creator_setfcap: bool,
    pub maps: [IdMap; 2],
}

impl UserNamespace {
    pub(super) const ROOT: Self = Self { identity: 0, open_files: 0, parent: 0, owner: 0, allow_setgroups: true, creator_setfcap: true, maps: [IdMap::ROOT; 2] };
    pub(super) fn root_uid(&self) -> Option<u32> {
        self.maps[abi::UID as usize].translate(0, 1, true)
    }

    pub(super) fn may_setgroups(&self) -> bool {
        self.allow_setgroups && self.maps[abi::GID as usize].len != 0
    }

    pub(super) const fn child(parent: u8, owner: u32, allow_setgroups: bool, creator_setfcap: bool) -> Self {
        Self { identity: 0, open_files: 0, parent, owner, allow_setgroups, creator_setfcap, maps: [IdMap::EMPTY; 2] }
    }
}

impl Kernel {
    pub(super) fn translate_ids(&self, owner: usize, groups: u32, ids: [u32; 3]) -> Result<[u32; 3], u32> {
        let reverse = dcpu32_os_abi::process::IDS_TO_CANONICAL;
        if groups & !(reverse | 7) != 0 { return Err(EINVAL); }
        let maps = &self.user_namespaces[self.tasks[owner].user_namespace as usize].maps;
        let mut result = ids;
        for (i, id) in result.iter_mut().enumerate() {
            let map = &maps[((groups >> i) & 1) as usize];
            if groups & reverse == 0 {
                *id = map.local(*id).unwrap_or(65534);
            } else if *id != u32::MAX {
                *id = map.translate(*id, 1, true).ok_or(EINVAL)?;
            }
        }
        Ok(result)
    }

    pub(super) fn create_user_namespace(&mut self, caller: usize, target: u8) {
        let task = &self.tasks[caller];
        let parent = task.user_namespace;
        let identity = (self.user_namespaces[target as usize].identity / MAX_TASKS as u32 + 1)
            * MAX_TASKS as u32 + u32::from(target);
        self.user_namespaces[target as usize] = UserNamespace::child(
            parent, task.user_ids.effective, self.user_namespaces[parent as usize].allow_setgroups,
            task.sets().effective & (1 << cap::SETFCAP) != 0,
        );
        self.user_namespaces[target as usize].identity = identity;
    }

    pub(super) fn free_user_namespace(&self, caller: usize) -> Result<u8, u32> {
        let task = &self.tasks[caller];
        let maps = &self.user_namespaces[task.user_namespace as usize].maps;
        if maps[0].local(task.user_ids.effective).is_none() || maps[1].local(task.group_ids[1]).is_none() {
            return Err(EPERM);
        }
        let mut used: TaskMask = 1;
        let tasks = self.tasks[..self.slot_end].iter().filter(|task| task.state != State::Dead)
            .map(|task| task.user_namespace);
        let files = self.map_files.iter().filter(|file| file.open).flat_map(|file| [file.target, file.opener.namespace]);
        let pid_owners = self.pid_namespace_files.iter().filter(|file| file.pinned()).map(|file| file.owner);
        let open = self.user_namespaces.iter().enumerate()
            .filter(|(_, ns)| ns.open_files != 0).map(|(slot, _)| slot as u8);
        for mut slot in tasks.chain(files).chain(pid_owners).chain(open) {
            while used & (1 << slot) == 0 {
                used |= 1 << slot;
                slot = self.user_namespaces[slot as usize].parent;
            }
        }
        (1..MAX_TASKS).find(|&slot| used & (1 << slot) == 0
            && self.user_namespaces[slot].identity < u32::MAX - MAX_TASKS as u32)
            .map(|slot| slot as u8).ok_or(28)
    }

    pub(super) fn map_row(&self, viewer: usize, target: usize, kind: u32, index: u32) -> Result<[u32; 4], u32> {
        let ns = self.tasks[target].user_namespace;
        self.map_row_in(self.tasks[viewer].user_namespace, ns, kind, index)
    }

    fn map_row_in(&self, viewer: u8, ns: u8, kind: u32, index: u32) -> Result<[u32; 4], u32> {
        let target = &self.user_namespaces[ns as usize];
        let map = target.maps.get(kind as usize).ok_or(EINVAL)?;
        let Some(e) = map.extents[..map.len].get(index as usize) else { return Ok([0; 4]) };
        let outside = if viewer == ns { target.parent } else { viewer };
        let local = self.user_namespaces[outside as usize].maps[kind as usize].local(e.outside);
        Ok([e.inside, local.unwrap_or(u32::MAX), e.count, 0])
    }
}

#[derive(Clone, Copy)]
struct Authority {
    namespace: u8,
    uid: u32,
    gid: u32,
    capabilities: u64,
}

impl Authority {
    fn from_task(task: &Task) -> Self {
        Self { namespace: task.user_namespace, uid: task.user_ids.effective,
            gid: task.group_ids[1], capabilities: task.sets().effective }
    }

    fn capable(self, namespaces: &[UserNamespace; MAX_TASKS], mut target: u8, capability: u32) -> bool {
        while target != self.namespace {
            if target == 0 { return false; }
            let ns = &namespaces[target as usize];
            if ns.parent == self.namespace && ns.owner == self.uid { return true; }
            target = ns.parent;
        }
        self.capabilities & (1 << capability) != 0
    }
}

#[derive(Clone, Copy)]
pub(super) struct MapFile {
    id: u32,
    open: bool,
    kind: u32,
    target: u8,
    opener: Authority,
}

impl MapFile {
    pub(super) const EMPTY: Self = Self { id: 0, open: false, kind: 0, target: 0,
        opener: Authority { namespace: 0, uid: 0, gid: 0, capabilities: 0 } };
}

impl Kernel {
    pub(super) fn user_namespace_file(&mut self, op: u32, id: u32, target: Option<usize>) -> Result<u32, u32> {
        use dcpu32_os_abi::process::pid_namespace_file::{LOOKUP, OPEN, CLOSE};
        if op == CLOSE {
            let slot = self.pinned_user_namespace(id)?;
            self.user_namespaces[slot as usize].open_files -= 1;
            return Ok(0);
        }
        let ns = &mut self.user_namespaces[self.tasks[target.ok_or(EINVAL)?].user_namespace as usize];
        if op == OPEN {
            ns.open_files = ns.open_files.checked_add(1).ok_or(23u32)?;
        } else if op != LOOKUP {
            return Err(EINVAL);
        }
        Ok(ns.identity)
    }

    fn pinned_user_namespace(&self, id: u32) -> Result<u8, u32> {
        let slot = id as usize % MAX_TASKS;
        let ns = &self.user_namespaces[slot];
        if ns.identity == id && ns.open_files > 0 { Ok(slot as u8) } else { Err(EINVAL) }
    }

    pub(super) fn setns_user_file(&mut self, id: u32) {
        use super::{capability::Sets, SERVER};
        let Some(caller) = self.transaction_owner() else { return };
        let namespace = match self.pinned_user_namespace(id) {
            Ok(ns) => ns,
            Err(errno) => return self.tasks[SERVER].error(errno),
        };
        if let Err(errno) = self.may_join_user_namespace(caller, namespace) {
            return self.tasks[SERVER].error(errno);
        }
        self.tasks[caller].user_namespace = namespace;
        self.tasks[caller].capabilities = Some(Sets::NEW_NAMESPACE);
        self.tasks[SERVER].frame.complete(0, 0, [0; 4]);
    }

    pub(super) fn may_join_user_namespace(&self, caller: usize, target: u8) -> Result<(), u32> {
        let task = &self.tasks[caller];
        if task.user_namespace == target || self.tasks[..self.slot_end].iter().enumerate()
            .any(|(i, other)| i != caller && other.process_id == task.process_id && other.alive()) {
            return Err(EINVAL);
        }
        if !self.capable_in(caller, target, cap::SYS_ADMIN) { return Err(EPERM); }
        Ok(())
    }

    pub(super) fn capable_in(&self, caller: usize, namespace: u8, bit: u32) -> bool {
        Authority::from_task(&self.tasks[caller]).capable(&self.user_namespaces, namespace, bit)
    }

    pub(super) fn may_read_namespace(&self, caller: usize, target: usize, saved_gid: u32, filesystem: bool) -> bool {
        let reader = &self.tasks[caller];
        let task = &self.tasks[target];
        if reader.process_id == task.process_id || self.capable_in(caller, task.user_namespace, cap::SYS_PTRACE) {
            return true;
        }
        let ids = task.user_ids;
        let (uid, gid, caps) = if filesystem {
            (reader.user_ids.effective, reader.group_ids[1], reader.sets().effective)
        } else {
            (reader.user_ids.real, reader.group_ids[0], reader.sets().permitted)
        };
        reader.user_namespace == task.user_namespace
            && [ids.real, ids.effective, ids.saved] == [uid; 3]
            && [task.group_ids[0], task.group_ids[1], saved_gid] == [gid; 3]
            && task.sets().permitted & !caps == 0
    }

    fn open_map_file(&mut self, viewer: usize, endpoint: u32, kind: u32) -> Result<u32, u32> {
        if kind > abi::SETGROUPS { return Err(EINVAL); }
        let target = self.proc_target(viewer, endpoint)?;
        let opener = Authority::from_task(&self.tasks[viewer]);
        if !super::process::visible_to(&self.tasks[target], &self.tasks[viewer]) { return Err(ESRCH); }
        let (slot, file) = self.map_files.iter_mut().enumerate()
            .find(|(_, f)| !f.open && f.id <= u32::MAX - MAX_TASKS as u32).ok_or(23u32)?;
        let id = if file.id == 0 { slot as u32 + 1 } else { file.id + MAX_TASKS as u32 };
        *file = MapFile { id, open: true, kind, target: self.tasks[target].user_namespace, opener };
        Ok(id)
    }

    fn install_map(&mut self, file: MapFile, writer: Authority, requested: &[Extent]) -> Result<(), u32> {
        let ns = &self.user_namespaces[file.target as usize];
        if file.target == 0 || (file.opener.namespace != file.target && file.opener.namespace != ns.parent)
            || !file.opener.capable(&self.user_namespaces, file.target, cap::SYS_ADMIN) { return Err(EPERM); }
        let group = file.kind == abi::GID;
        let parent_index = ns.parent as usize;
        let parent = &self.user_namespaces[parent_index].maps[file.kind as usize];
        if !group && requested.iter().any(|e| e.outside == 0) {
            let can_map_root = if file.opener.namespace == file.target { ns.creator_setfcap }
                else { file.opener.capable(&self.user_namespaces, ns.parent, cap::SETFCAP) };
            if !can_map_root { return Err(EPERM); }
        }
        let own = matches!(requested, [e] if e.count == 1 && file.opener.uid == ns.owner
            && (!group || !ns.allow_setgroups)
            && parent.translate(e.outside, 1, true) == Some(if group { file.opener.gid } else { file.opener.uid }));
        let cap = if group { cap::SETGID } else { cap::SETUID };
        if !own && !(writer.capable(&self.user_namespaces, ns.parent, cap)
            && file.opener.capable(&self.user_namespaces, ns.parent, cap)) { return Err(EPERM); }
        let [child, parent] = self.user_namespaces.get_disjoint_mut([file.target as usize, parent_index]).map_err(|_| EINVAL)?;
        child.maps[file.kind as usize].install(&parent.maps[file.kind as usize], requested)
    }

    pub(super) fn proc_map_file(&mut self, caller: usize, id: u32, [op, arg, count, _]: [u32; 4],
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>) {
        let result = (|| {
            if op == abi::OPEN {
                let viewer = self.proc_viewer(caller)?;
                return self.open_map_file(viewer, id, arg).map(|id| [id, 0, 0, 0]);
            }
            let index = id.checked_sub(1).ok_or(EINVAL)? as usize % MAX_TASKS;
            let file = self.map_files[index];
            if !file.open || file.id != id { return Err(EINVAL); }
            match op {
                abi::CLOSE => {
                    self.map_files[index].open = false;
                    Ok([0; 4])
                }
                abi::READ => {
                    self.proc_viewer(caller)?;
                    if file.kind == abi::SETGROUPS {
                        return Ok([self.user_namespaces[file.target as usize].allow_setgroups as u32, 0, 0, 0]);
                    }
                    self.map_row_in(file.opener.namespace, file.target, file.kind, arg)
                }
                abi::WRITE => {
                    let viewer = self.proc_viewer(caller)?;
                    if file.target == 0 { return Err(EPERM); }
                    if file.kind == abi::SETGROUPS {
                        if !file.opener.capable(&self.user_namespaces, file.target, cap::SYS_ADMIN) { return Err(EPERM); }
                        let ns = &mut self.user_namespaces[file.target as usize];
                        match arg {
                            0 if ns.maps[1].len == 0 => ns.allow_setgroups = false,
                            1 if ns.allow_setgroups => (),
                            0 | 1 => return Err(EPERM),
                            _ => return Err(EINVAL),
                        }
                    } else {
                        if count == 0 || count as usize > EXTENTS { return Err(EINVAL); }
                        let mut ranges = [Extent::EMPTY; EXTENTS];
                        let ranges = &mut ranges[..count as usize];
                        let mut address = arg;
                        for chunk in ranges.chunks_mut(32) {
                            let mut bytes = [0; 32 * 12];
                            let bytes = &mut bytes[..chunk.len() * 12];
                            transfer(BufferOperation::ReadUser { root: self.tasks[caller].frame.root, address, output: bytes })?;
                            for (extent, row) in chunk.iter_mut().zip(bytes.chunks_exact(12)) {
                                let word = |n: usize| u32::from_le_bytes(row[n..n + 4].try_into().unwrap());
                                *extent = Extent { inside: word(0), outside: word(4), count: word(8) };
                            }
                            address = address.checked_add(bytes.len() as u32).ok_or(super::EFAULT)?;
                        }
                        self.install_map(file, Authority::from_task(&self.tasks[viewer]), ranges)?;
                    }
                    Ok([0; 4])
                }
                _ => Err(EINVAL),
            }
        })();
        match result {
            Ok(words) => self.tasks[caller].frame.complete(0, 0, words),
            Err(error) => self.tasks[caller].error(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extent(inside: u32, outside: u32, count: u32) -> Extent {
        Extent { inside, outside, count }
    }

    #[test]
    fn file_ownership_translates_each_id_in_its_own_map() {
        let mut kernel = Kernel::new();
        let mut ns = UserNamespace::child(0, 1000, false, false);
        ns.maps[0].install(&IdMap::ROOT, &[extent(0, 1000, 8)]).unwrap();
        ns.maps[1].install(&IdMap::ROOT, &[extent(0, 2000, 8)]).unwrap();
        kernel.user_namespaces[1] = ns;
        kernel.tasks[0].user_namespace = 1;
        let reverse = dcpu32_os_abi::process::IDS_TO_CANONICAL;
        assert_eq!(kernel.translate_ids(0, reverse | 2, [1, 2, u32::MAX]), Ok([1001, 2002, u32::MAX]));
        assert_eq!(kernel.translate_ids(0, 2, [1001, 2002, 9]), Ok([1, 2, 65534]));
        assert_eq!(kernel.translate_ids(0, reverse | 2, [1, 8, u32::MAX]), Err(EINVAL));
    }

    #[test]
    fn inode_capabilities_follow_owner_maps_and_real_id_access_rules() {
        let mut kernel = Kernel::new();
        let mut ns = UserNamespace::child(0, 1000, false, false);
        ns.maps[0].install(&IdMap::ROOT, &[extent(0, 1000, 2)]).unwrap();
        ns.maps[1].install(&IdMap::ROOT, &[extent(0, 2000, 1)]).unwrap();
        kernel.user_namespaces[1] = ns;
        kernel.tasks[0].user_namespace = 1;
        kernel.tasks[0].capabilities = Some(super::super::capability::Sets::NEW_NAMESPACE);
        assert_eq!(kernel.file_caps(0, 1001, 2000, false), cap::FILE_CAPS);
        assert_eq!(kernel.file_caps(0, 1001, 5000, false), 1 << cap::FOWNER);
        assert_eq!(kernel.file_caps(0, 0, 2000, false), 0);
        assert_eq!(kernel.file_caps(0, 1001, 2000, true), 0);
        kernel.tasks[0].user_ids.real = 1000;
        assert_eq!(kernel.file_caps(0, 1001, 2000, true), cap::FILE_CAPS);
    }

    #[test]
    fn only_mapped_root_can_restore_effective_capabilities_at_exec() {
        let mut kernel = Kernel::new();
        let task = &mut kernel.tasks[0];
        task.user_namespace = 1;
        task.user_ids.effective = 1000;
        task.exec_capabilities(Some(1000));
        assert_eq!(task.sets().effective, cap::SUPPORTED);
        task.user_ids.effective = 0;
        task.exec_capabilities(Some(1000));
        assert_eq!(task.sets().effective, 0);
        task.exec_capabilities(None);
        assert_eq!(task.sets().effective, 0);
    }

    #[test]
    fn closing_last_user_namespace_file_allows_reuse_with_a_new_identity() {
        use dcpu32_os_abi::process::pid_namespace_file::{OPEN, CLOSE};
        let mut kernel = Kernel::new();
        let slot = kernel.free_user_namespace(0).unwrap();
        kernel.create_user_namespace(0, slot);
        kernel.tasks[0].user_namespace = slot;
        let old = kernel.user_namespace_file(OPEN, 0, Some(0)).unwrap();
        kernel.tasks[0].user_namespace = 0;
        assert_ne!(kernel.free_user_namespace(0).unwrap(), slot);
        kernel.user_namespace_file(CLOSE, old, None).unwrap();
        assert_eq!(kernel.free_user_namespace(0), Ok(slot));
        kernel.create_user_namespace(0, slot);
        kernel.tasks[0].user_namespace = slot;
        let new = kernel.user_namespace_file(OPEN, 0, Some(0)).unwrap();
        assert_ne!(new, old);
        assert_eq!(kernel.user_namespace_file(CLOSE, old, None), Err(EINVAL));
        assert_eq!(kernel.pinned_user_namespace(new), Ok(slot));
    }

    #[test]
    fn delegated_map_file_keeps_its_openers_authority() {
        let mut kernel = Kernel::new();
        kernel.user_namespaces[1] = UserNamespace::child(0, 1000, true, false);
        let owner = Authority { namespace: 0, uid: 1000, gid: 2000, capabilities: 0 };
        let admin = Authority { capabilities: 1 << cap::SETUID, ..owner };
        let mut file = MapFile { opener: owner, kind: abi::UID, target: 1, ..MapFile::EMPTY };
        let other_uid = [extent(0, 3000, 2)];
        assert_eq!(kernel.install_map(file, admin, &other_uid), Err(EPERM));
        file.opener = admin;
        assert_eq!(kernel.install_map(file, owner, &other_uid), Err(EPERM));
        assert_eq!(kernel.install_map(file, admin, &other_uid), Ok(()));
        file.opener = owner;
        file.kind = abi::GID;
        let own_gid = [extent(0, 2000, 1)];
        assert_eq!(kernel.install_map(file, owner, &own_gid), Err(EPERM));
        kernel.user_namespaces[1].allow_setgroups = false;
        assert_eq!(kernel.install_map(file, owner, &own_gid), Ok(()));
    }

    #[test]
    fn nested_map_validates_all_rows_before_installing() {
        let mut parent = IdMap::EMPTY;
        parent.install(&IdMap::ROOT, &[extent(0, 1000, 4), extent(4, 8000, 4)]).unwrap();
        let mut child = IdMap::EMPTY;
        assert_eq!(child.install(&parent, &[extent(0, 0, 1), extent(2, 3, 2)]), Err(EPERM));
        assert_eq!(child.install(&parent, &[extent(0, 0, 2), extent(3, 1, 1)]), Err(EINVAL));
        assert_eq!(child.install(&parent, &[extent(u32::MAX, 0, 1)]), Err(EINVAL));
        child.install(&parent, &[extent(10, 4, 2)]).unwrap();
        assert_eq!(child.local(8001), Some(11));
        assert_eq!(child.local(1000), None);
        assert_eq!(child.install(&parent, &[extent(0, 0, 1)]), Err(EPERM));
    }
}

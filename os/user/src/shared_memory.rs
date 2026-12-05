//! XSI shared-memory identity and attachment lifetime in the POSIX service.
//!
//! The VM adapter supplies allocation, mapping and unmapping ports. The domain
//! owns names, permissions and attachment counts. A failed VM operation must
//! leave the previous mapping intact.

pub use crate::sysv_ipc::{Caller, Permissions, IPC_CREAT, IPC_EXCL, IPC_PRIVATE};
use crate::{
    ipc_status::{Entry, Facility, FIRST_EVENT, SECOND_EVENT},
    sysv_ipc::{ALTER, READ},
    EEXIST, EINVAL, EMFILE, ENOENT, ENOSPC, EPERM,
};
use dcpu32_os_abi::{task_slot, vm::{END, PAGE_SIZE, START}, MAX_TASKS};

pub const SHMLBA: u32 = PAGE_SIZE;
pub const SEGMENTS_MAX: usize = 8;
pub const ATTACHMENTS_MAX: usize = 8;
pub const SEGMENT_BYTES_MAX: u32 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SegmentStatus {
    pub permissions: Permissions,
    pub size: u32,
    pub last_pid: i32,
    pub creator_pid: i32,
    pub attachments: u32,
    pub attach_time: i64,
    pub detach_time: i64,
    pub change_time: i64,
}

/// Request for an alias of existing storage. The port must map it without
/// replacing any pre-existing mapping and enforce a read-only alias ceiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttachMapping {
    pub storage: u32,
    pub length: u32,
    pub address: Option<u32>,
    pub writable: bool,
}

#[derive(Clone, Copy)]
struct Attachment {
    segment: usize,
    address: u32,
}

#[derive(Clone, Copy)]
struct Process {
    pid: i32,
    space: usize,
}

type Attachments = [Option<Attachment>; ATTACHMENTS_MAX];

struct Segment {
    id: i32,
    key: i32,
    removed: bool,
    report_flags: u32,
    storage: u32,
    status: SegmentStatus,
}

pub struct SharedMemory {
    segments: [Option<Segment>; SEGMENTS_MAX],
    processes: [Option<Process>; MAX_TASKS],
    spaces: [Attachments; MAX_TASKS],
    last_id: i32,
}

impl SharedMemory {
    pub const fn new() -> Self {
        Self { segments: [const { None }; SEGMENTS_MAX], processes: [None; MAX_TASKS], spaces: [[None; ATTACHMENTS_MAX]; MAX_TASKS], last_id: 0 }
    }

    /// Reserve zeroed storage before publishing the new identifier or key.
    pub fn get(
        &mut self, key: i32, size: u32, flags: u32, caller: Caller,
        allocate: impl FnOnce(u32) -> Result<u32, u32>,
    ) -> Result<i32, u32> {
        if key != IPC_PRIVATE {
            if let Some(segment) = self.segments.iter().flatten().find(|segment| !segment.removed && segment.key == key) {
                if flags & (IPC_CREAT | IPC_EXCL) == IPC_CREAT | IPC_EXCL {
                    return Err(EEXIST);
                }
                segment.status.permissions.require_requested(caller, flags)?;
                if size > segment.status.size {
                    return Err(EINVAL);
                }
                return Ok(segment.id);
            }
            if flags & IPC_CREAT == 0 {
                return Err(ENOENT);
            }
        }
        if !(1..=SEGMENT_BYTES_MAX).contains(&size) {
            return Err(EINVAL);
        }
        let slot = self.segments.iter_mut().find(|slot| slot.is_none()).ok_or(ENOSPC)?;
        let id = self.last_id.checked_add(1).ok_or(ENOSPC)?;
        let storage = allocate(rounded(size))?;
        *slot = Some(Segment {
            id, key, storage, removed: false, report_flags: 0,
            status: SegmentStatus {
                permissions: Permissions::new(caller, flags), size,
                last_pid: 0, creator_pid: caller.pid, attachments: 0,
                attach_time: 0, detach_time: 0, change_time: caller.now,
            },
        });
        self.last_id = id;
        Ok(id)
    }

    pub fn status(&self, id: i32, caller: Caller) -> Result<SegmentStatus, u32> {
        let segment = self.segments[self.segment(id)?].as_ref().unwrap();
        segment.status.permissions.require(caller, READ)?;
        Ok(segment.status)
    }

    pub(crate) fn report(&self, caller: Caller, mut emit: impl FnMut(Entry)) -> bool {
        for (index, segment) in self.segments.iter().enumerate() {
            let Some(segment) = segment else { continue; };
            let status = segment.status;
            if !status.permissions.can_report(caller) { continue; }
            let count = self.processes.iter().flatten().filter(|process| {
                self.spaces[process.space].iter().flatten().any(|attachment| attachment.segment == index)
            }).count() as u32;
            emit(Entry {
                facility: Facility::Memory, id: segment.id,
                key: if segment.removed { IPC_PRIVATE } else { segment.key },
                permissions: status.permissions, flags: segment.report_flags,
                outstanding_bytes: 0, count, limit: status.size,
                pids: [status.creator_pid, status.last_pid], times: [status.attach_time, status.detach_time],
                change_time: status.change_time,
            });
        }
        self.last_id != 0
    }

    pub fn set_permissions(&mut self, id: i32, owner: u32, group: u32, mode: u32, caller: Caller) -> Result<(), u32> {
        let slot = self.segment(id)?;
        let status = &mut self.segments[slot].as_mut().unwrap().status;
        if !status.permissions.can_administer(caller) {
            return Err(EPERM);
        }
        status.permissions.owner = owner;
        status.permissions.group = group;
        status.permissions.mode = mode & 0o777;
        status.change_time = caller.now;
        Ok(())
    }

    pub fn remove(&mut self, id: i32, caller: Caller, release: impl FnOnce(u32, u32) -> Result<(), u32>) -> Result<(), u32> {
        let slot = self.segment(id)?;
        let segment = self.segments[slot].as_mut().unwrap();
        if !segment.status.permissions.can_administer(caller) {
            return Err(EPERM);
        }
        if segment.status.attachments == 0 {
            release(segment.storage, rounded(segment.status.size))?;
            self.segments[slot] = None;
        } else {
            segment.removed = true;
        }
        Ok(())
    }

    pub fn attach(
        &mut self, id: i32, caller: Caller, address: u32, round_down: bool, read_only: bool,
        map: impl FnOnce(AttachMapping) -> Result<u32, u32>,
    ) -> Result<u32, u32> {
        let slot = self.segment(id)?;
        let segment = self.segments[slot].as_ref().unwrap();
        segment.status.permissions.require(caller, if read_only { READ } else { READ | ALTER })?;
        let length = rounded(segment.status.size);
        let address = placement(address, length, round_down)?;
        let process_slot = process_slot(caller.pid)?;
        let space = match self.space(caller.pid)? {
            Some(space) => space,
            None => self.free_space()?,
        };
        let attachments = &self.spaces[space];
        let entry = attachments.iter().position(Option::is_none).ok_or(EMFILE)?;
        if let Some(address) = address {
            let end = address + length;
            if attachments.iter().flatten().any(|attachment| {
                let other = self.segments[attachment.segment].as_ref().unwrap();
                address < attachment.address + rounded(other.status.size) && attachment.address < end
            }) {
                return Err(EINVAL);
            }
        }

        let address = map(AttachMapping { storage: segment.storage, length, address, writable: !read_only })?;
        self.processes[process_slot] = Some(Process { pid: caller.pid, space });
        self.spaces[space][entry] = Some(Attachment { segment: slot, address });
        let segment = self.segments[slot].as_mut().unwrap();
        segment.report_flags |= FIRST_EVENT;
        segment.status.attachments += 1;
        segment.status.attach_time = caller.now;
        segment.status.last_pid = caller.pid;
        Ok(address)
    }

    pub fn detach(
        &mut self, address: u32, caller: Caller,
        unmap: impl FnOnce(u32, u32) -> Result<(), u32>,
    ) -> Result<(), u32> {
        let space = self.space(caller.pid)?.ok_or(EINVAL)?;
        let entry = self.spaces[space].iter_mut()
            .find(|entry| entry.is_some_and(|attachment| attachment.address == address))
            .ok_or(EINVAL)?;
        let index = entry.unwrap().segment;
        let segment = self.segments[index].as_mut().unwrap();
        unmap(address, rounded(segment.status.size))?;
        *entry = None;
        mark_detached(segment, caller);
        Ok(())
    }

    fn space(&self, pid: i32) -> Result<Option<usize>, u32> {
        match self.processes[process_slot(pid)?] {
            Some(process) if process.pid != pid => Err(EINVAL),
            process => Ok(process.map(|process| process.space)),
        }
    }

    fn free_space(&self) -> Result<usize, u32> {
        let used = self.processes.iter().flatten().fold(0u32, |mask, p| mask | (1 << p.space));
        let space = used.trailing_ones() as usize;
        if space < MAX_TASKS { Ok(space) } else { Err(ENOSPC) }
    }

    pub fn inherit(&mut self, parent_pid: i32, child: i32, share_vm: bool) -> Result<(), u32> {
        let parent_slot = process_slot(parent_pid)?;
        let child_slot = process_slot(child)?;
        if child_slot == parent_slot || self.processes[child_slot].is_some() {
            return Err(EINVAL);
        }
        let parent = self.space(parent_pid)?;
        let space = if share_vm {
            match parent {
                Some(space) => space,
                None => {
                    let space = self.free_space()?;
                    self.processes[parent_slot] = Some(Process { pid: parent_pid, space });
                    space
                }
            }
        } else {
            let Some(parent) = parent else { return Ok(()) };
            let space = self.free_space()?;
            self.spaces[space] = self.spaces[parent];
            for attachment in self.spaces[space].iter().flatten() {
                self.segments[attachment.segment].as_mut().unwrap().status.attachments += 1;
            }
            space
        };
        self.processes[child_slot] = Some(Process { pid: child, space });
        Ok(())
    }

    /// Exec and exit release the aliases when the last user leaves the space.
    pub fn address_space_released(&mut self, caller: Caller) {
        let Ok(Some(space)) = self.space(caller.pid) else { return };
        self.processes[process_slot(caller.pid).unwrap()] = None;
        if self.processes.iter().flatten().any(|process| process.space == space) {
            return;
        }
        let attachments = core::mem::replace(&mut self.spaces[space], [None; ATTACHMENTS_MAX]);
        for attachment in attachments.into_iter().flatten() {
            mark_detached(self.segments[attachment.segment].as_mut().unwrap(), caller);
        }
    }

    /// Release storage once the final alias has gone. A failed release keeps
    /// the invisible segment available for a later retry.
    pub fn reap(&mut self, mut release: impl FnMut(u32, u32) -> Result<(), u32>) {
        for slot in &mut self.segments {
            let Some(segment) = slot else { continue };
            if segment.removed && segment.status.attachments == 0
                && release(segment.storage, rounded(segment.status.size)).is_ok()
            {
                *slot = None;
            }
        }
    }

    fn segment(&self, id: i32) -> Result<usize, u32> {
        self.segments.iter().position(|slot| slot.as_ref().is_some_and(|segment| !segment.removed && segment.id == id))
            .ok_or(EINVAL)
    }
}

impl Default for SharedMemory {
    fn default() -> Self {
        Self::new()
    }
}

fn process_slot(pid: i32) -> Result<usize, u32> {
    u32::try_from(pid).ok().and_then(task_slot).ok_or(EINVAL)
}

fn mark_detached(segment: &mut Segment, caller: Caller) {
    segment.report_flags |= SECOND_EVENT;
    segment.status.attachments -= 1;
    segment.status.detach_time = caller.now;
    segment.status.last_pid = caller.pid;
}

fn rounded(size: u32) -> u32 {
    size.next_multiple_of(PAGE_SIZE)
}

fn placement(address: u32, length: u32, round_down: bool) -> Result<Option<u32>, u32> {
    if address == 0 {
        return Ok(None);
    }
    let address = if round_down { address & !(SHMLBA - 1) } else { address };
    if address < START || address % SHMLBA != 0 || address.checked_add(length).is_none_or(|end| end > END) {
        return Err(EINVAL);
    }
    Ok(Some(address))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EACCES, EIO, ENOMEM};

    const OWNER: Caller = Caller { pid: 3, effective_uid: 1000, privileged: false, effective_gid: 200, now: 101 };
    const MEMBER: Caller = Caller { pid: 4, effective_uid: 1001, privileged: false, effective_gid: 200, now: 102 };

    #[test]
    fn allocation_precedes_publication_and_preserves_exact_size() {
        let mut memory = SharedMemory::new();
        let size = PAGE_SIZE + 1;
        assert_eq!(memory.get(5, size, IPC_CREAT | 0o640, OWNER, |_| Err(ENOMEM)), Err(ENOMEM));
        assert_eq!(memory.get(5, size, 0, OWNER, |_| panic!()), Err(ENOENT));
        let id = memory.get(5, size, IPC_CREAT | 0o640, OWNER, |length| {
            assert_eq!(length, 2 * PAGE_SIZE);
            Ok(99)
        }).unwrap();
        assert_eq!(id, 1);
        assert_eq!(memory.get(5, 0, 0o400, MEMBER, |_| panic!()), Ok(id));
        assert_eq!(memory.get(5, 0, 0o200, MEMBER, |_| panic!()), Err(EACCES));
        assert_eq!(memory.get(5, size + 1, 0, OWNER, |_| panic!()), Err(EINVAL));
        assert_eq!(memory.get(5, 0, IPC_CREAT | IPC_EXCL, OWNER, |_| panic!()), Err(EEXIST));
        let status = memory.status(id, OWNER).unwrap();
        assert_eq!((status.size, status.creator_pid, status.change_time), (size, OWNER.pid, OWNER.now));
        assert_eq!((status.last_pid, status.attachments, status.attach_time, status.detach_time), (0, 0, 0, 0));
    }

    #[test]
    fn attachment_and_detachment_commit_only_after_the_vm_succeeds() {
        let mut memory = SharedMemory::new();
        let id = memory.get(IPC_PRIVATE, PAGE_SIZE + 1, 0o640, OWNER, |_| Ok(7)).unwrap();
        assert_eq!(memory.attach(id, MEMBER, 0, false, false, |_| panic!()), Err(EACCES));
        assert_eq!(memory.attach(id, MEMBER, START + 1, false, true, |_| panic!()), Err(EINVAL));
        assert_eq!(memory.attach(id, MEMBER, END - PAGE_SIZE, false, true, |_| panic!()), Err(EINVAL));
        assert_eq!(memory.attach(id, MEMBER, START, false, true, |_| Err(ENOMEM)), Err(ENOMEM));
        assert_eq!(memory.status(id, OWNER).unwrap().attachments, 0);
        assert_eq!(memory.attach(id, MEMBER, START + 17, true, true, |request| {
            assert_eq!(request, AttachMapping { storage: 7, length: 2 * PAGE_SIZE, address: Some(START), writable: false });
            Ok(START)
        }), Ok(START));
        assert_eq!(memory.attach(id, MEMBER, START + PAGE_SIZE, false, true, |_| panic!()), Err(EINVAL));
        let status = memory.status(id, OWNER).unwrap();
        assert_eq!((status.attachments, status.attach_time, status.last_pid), (1, MEMBER.now, MEMBER.pid));
        assert_eq!(memory.detach(START + PAGE_SIZE, MEMBER, |_, _| panic!()), Err(EINVAL));
        assert_eq!(memory.detach(START, MEMBER, |_, _| Err(EIO)), Err(EIO));
        assert_eq!(memory.status(id, OWNER), Ok(status));
        let member = Caller { now: 106, ..MEMBER };
        assert_eq!(memory.detach(START, member, |address, length| {
            assert_eq!((address, length), (START, 2 * PAGE_SIZE));
            Ok(())
        }), Ok(()));
        assert_eq!(memory.status(id, OWNER).unwrap().detach_time, 106);
        assert_eq!(memory.status(id, OWNER).unwrap().attachments, 0);
    }

    #[test]
    fn removed_segment_keeps_every_alias_and_releases_storage_once() {
        let mut memory = SharedMemory::new();
        let old = memory.get(6, PAGE_SIZE, IPC_CREAT | 0o660, OWNER, |_| Ok(8)).unwrap();
        for address in [START, START + PAGE_SIZE] {
            memory.attach(old, OWNER, address, false, false, |_| Ok(address)).unwrap();
        }
        assert_eq!(memory.status(old, OWNER).unwrap().attachments, 2);
        assert_eq!(memory.remove(old, MEMBER, |_, _| panic!()), Err(EPERM));
        memory.remove(old, OWNER, |_, _| panic!()).unwrap();
        memory.inherit(OWNER.pid, MEMBER.pid, false).unwrap();
        assert_eq!(memory.attach(old, OWNER, 0, false, false, |_| panic!()), Err(EINVAL));
        assert_eq!(memory.status(old, OWNER), Err(EINVAL));
        assert_eq!(memory.get(6, 0, 0, OWNER, |_| panic!()), Err(ENOENT));
        let new = memory.get(6, PAGE_SIZE, IPC_CREAT | 0o600, OWNER, |_| Ok(9)).unwrap();
        assert_ne!(new, old);
        memory.address_space_released(OWNER);
        memory.reap(|_, _| panic!("child still attached"));
        memory.detach(START, MEMBER, |_, _| Ok(())).unwrap();
        memory.reap(|_, _| panic!("one alias still attached"));
        memory.address_space_released(MEMBER);
        memory.reap(|storage, length| {
            assert_eq!((storage, length), (8, PAGE_SIZE));
            Err(EIO)
        });
        let mut releases = 0;
        memory.reap(|storage, length| {
            releases += 1;
            assert_eq!((storage, length), (8, PAGE_SIZE));
            Ok(())
        });
        assert_eq!(releases, 1);
        memory.reap(|_, _| panic!("storage already released"));
        assert_eq!(memory.status(new, OWNER).unwrap().attachments, 0);
    }

    #[test]
    fn attachment_records_follow_pid_generation_and_new_images() {
        let mut memory = SharedMemory::new();
        let id = memory.get(IPC_PRIVATE, 1, 0o660, OWNER, |_| Ok(10)).unwrap();
        memory.attach(id, OWNER, 0, false, false, |request| {
            assert_eq!((request.address, request.writable), (None, true));
            Ok(START)
        }).unwrap();
        let stale = Caller { pid: OWNER.pid + MAX_TASKS as i32, ..OWNER };
        assert_eq!(memory.inherit(stale.pid, MEMBER.pid, false), Err(EINVAL));
        memory.address_space_released(stale);
        assert_eq!(memory.status(id, OWNER).unwrap().attachments, 1);
        memory.inherit(OWNER.pid, MEMBER.pid, false).unwrap();
        assert_eq!(memory.status(id, OWNER).unwrap().attachments, 2);
        memory.address_space_released(Caller { now: 120, ..MEMBER });
        let status = memory.status(id, OWNER).unwrap();
        assert_eq!((status.attachments, status.detach_time, status.last_pid), (1, 120, MEMBER.pid));
        memory.attach(id, MEMBER, START, false, false, |_| Ok(START)).unwrap();
        assert_eq!(memory.status(id, OWNER).unwrap().attachments, 2);
    }

    #[test]
    fn shared_vm_members_see_late_attachments_and_fork_copies_them_once() {
        let mut memory = SharedMemory::new();
        let id = memory.get(IPC_PRIVATE, 1, 0o660, OWNER, |_| Ok(10)).unwrap();
        memory.inherit(OWNER.pid, MEMBER.pid, true).unwrap();
        memory.attach(id, OWNER, START, false, false, |_| Ok(START)).unwrap();
        memory.detach(START, MEMBER, |_, _| Ok(())).unwrap();
        assert_eq!(memory.detach(START, OWNER, |_, _| panic!()), Err(EINVAL));
        memory.attach(id, MEMBER, START, false, false, |_| Ok(START)).unwrap();
        let forked = Caller { pid: 5, ..OWNER };
        memory.inherit(OWNER.pid, forked.pid, false).unwrap();
        assert_eq!(memory.status(id, OWNER).unwrap().attachments, 2);
        memory.address_space_released(OWNER);
        assert_eq!(memory.status(id, OWNER).unwrap().attachments, 2);
        let reused = Caller { pid: OWNER.pid + MAX_TASKS as i32, ..OWNER };
        assert_eq!(memory.detach(START, reused, |_, _| panic!()), Err(EINVAL));
        memory.attach(id, reused, START, false, false, |_| Ok(START)).unwrap();
        memory.address_space_released(MEMBER);
        assert_eq!(memory.status(id, OWNER).unwrap().attachments, 2);
        memory.detach(START, forked, |_, _| Ok(())).unwrap();
        memory.address_space_released(reused);
        assert_eq!(memory.status(id, OWNER).unwrap().attachments, 0);
    }

    #[test]
    fn control_updates_permissions_and_reclaims_unattached_segment_immediately() {
        let mut memory = SharedMemory::new();
        let id = memory.get(IPC_PRIVATE, 1, 0o600, OWNER, |_| Ok(11)).unwrap();
        assert_eq!(memory.status(id, MEMBER), Err(EACCES));
        assert_eq!(memory.set_permissions(id, MEMBER.effective_uid, 10, 0o7777, MEMBER), Err(EPERM));
        memory.set_permissions(id, MEMBER.effective_uid, 10, 0o7777, Caller { now: 201, ..OWNER }).unwrap();
        let status = memory.status(id, MEMBER).unwrap();
        assert_eq!((status.permissions.mode, status.permissions.creator, status.change_time), (0o777, OWNER.effective_uid, 201));
        assert_eq!(memory.remove(id, MEMBER, |_, _| Err(EIO)), Err(EIO));
        assert_eq!(memory.status(id, MEMBER), Ok(status));
        memory.remove(id, MEMBER, |storage, length| {
            assert_eq!((storage, length), (11, PAGE_SIZE));
            Ok(())
        }).unwrap();
        assert_eq!(memory.status(id, OWNER), Err(EINVAL));
    }

    #[test]
    fn bounded_state_checks_limits_before_invoking_the_vm() {
        let mut memory = SharedMemory::new();
        assert_eq!(memory.get(IPC_PRIVATE, 0, 0, OWNER, |_| panic!()), Err(EINVAL));
        assert_eq!(memory.get(IPC_PRIVATE, SEGMENT_BYTES_MAX + 1, 0, OWNER, |_| panic!()), Err(EINVAL));
        let id = memory.get(IPC_PRIVATE, 1, 0o600, OWNER, |_| Ok(12)).unwrap();
        for storage in 1..SEGMENTS_MAX {
            memory.get(IPC_PRIVATE, 1, 0o600, OWNER, |_| Ok(storage as u32)).unwrap();
        }
        assert_eq!(memory.get(IPC_PRIVATE, 1, 0o600, OWNER, |_| panic!()), Err(ENOSPC));
        for index in 0..ATTACHMENTS_MAX {
            let address = START + index as u32 * PAGE_SIZE;
            memory.attach(id, OWNER, address, false, false, |_| Ok(address)).unwrap();
        }
        assert_eq!(memory.attach(id, OWNER, 0, false, false, |_| panic!()), Err(EMFILE));
        assert_eq!(memory.status(id, OWNER).unwrap().attachments, ATTACHMENTS_MAX as u32);
    }
}

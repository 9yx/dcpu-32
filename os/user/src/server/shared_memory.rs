//! Adapt System V shared-memory requests to the VM ports.

use crate::{
    credentials::Credentials, protocol::*,
    ipc_status::Entry,
    shared_memory::{AttachMapping, Caller, SegmentStatus, SharedMemory},
    stat::Timespec, EINVAL,
};

pub struct SharedMemoryService {
    memory: SharedMemory,
    clock: fn() -> Result<Timespec, u32>,
    allocate: fn(u32) -> Result<u32, u32>,
    release: fn(u32, u32) -> Result<(), u32>,
    attach: fn(u32, AttachMapping) -> Result<u32, u32>,
    detach: fn(u32, u32, u32) -> Result<(), u32>,
}

impl SharedMemoryService {
    pub const fn new(
        clock: fn() -> Result<Timespec, u32>,
        allocate: fn(u32) -> Result<u32, u32>, release: fn(u32, u32) -> Result<(), u32>,
        attach: fn(u32, AttachMapping) -> Result<u32, u32>, detach: fn(u32, u32, u32) -> Result<(), u32>,
    ) -> Self {
        Self { memory: SharedMemory::new(), clock, allocate, release, attach, detach }
    }

    pub(super) fn handles(op: u32) -> bool {
        (SYSV_SHM_GET..=SYSV_SHM_REMOVE).contains(&op)
    }

    pub(super) fn report(&self, pid: u32, credentials: Credentials, emit: impl FnMut(Entry)) -> bool {
        self.memory.report(self.caller(pid, credentials), emit)
    }

    fn caller(&self, pid: u32, credentials: Credentials) -> Caller {
        Caller {
            privileged: credentials.privileged(),
            pid: pid as i32, effective_uid: credentials.user.effective,
            effective_gid: credentials.group.effective,
            now: (self.clock)().map_or(0, |time| time.tv_sec),
        }
    }

    pub(super) fn request(
        &mut self, pid: u32, credentials: Credentials, [op, id, first, second]: Message,
        read: fn(u32, &mut [u8]) -> Result<(), u32>, write: fn(u32, &[u8]) -> Result<(), u32>,
    ) -> Message {
        let caller = self.caller(pid, credentials);
        let id = id as i32;
        let result = match op {
            SYSV_SHM_GET => {
                self.memory.reap(self.release);
                self.memory.get(id, first, second, caller, self.allocate).map(|id| id as u32)
            }
            SYSV_SHM_ATTACH if second & !(SYSV_SHM_RDONLY | SYSV_SHM_RND) == 0 => self.memory.attach(
                id, caller, first, second & SYSV_SHM_RND != 0, second & SYSV_SHM_RDONLY != 0,
                |mapping| (self.attach)(pid, mapping),
            ),
            SYSV_SHM_DETACH if first == 0 && second == 0 => {
                let result = self.memory.detach(id as u32, caller, |address, length| (self.detach)(pid, address, length));
                if result.is_ok() {
                    self.memory.reap(self.release);
                }
                result.map(|()| 0)
            }
            SYSV_SHM_STATUS if first == 0 && second as usize == SYSV_SHM_STATUS_BYTES => self.memory
                .status(id, caller).and_then(|status| write(pid, &encode_status(status))).map(|()| second),
            SYSV_SHM_SET if first == 0 && second == 12 => {
                let mut bytes = [0; 12];
                read(pid, &mut bytes).and_then(|()| {
                    let [owner, group, mode] = core::array::from_fn(|i|
                        u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap()));
                    self.memory.set_permissions(id, owner, group, mode, caller)
                }).map(|()| 0)
            }
            SYSV_SHM_REMOVE if first == 0 && second == 0 => self.memory.remove(id, caller, self.release).map(|()| 0),
            _ => Err(EINVAL),
        };
        match result {
            Ok(value) => [0, value, 0, 0],
            Err(error) => [error, 0, 0, 0],
        }
    }

    pub(super) fn inherit(&mut self, parent: u32, child: u32, share_vm: bool) -> Result<(), u32> {
        self.memory.inherit(parent as i32, child as i32, share_vm)
    }

    pub(super) fn address_space_released(&mut self, pid: u32, credentials: Credentials) {
        self.memory.address_space_released(self.caller(pid, credentials));
        self.memory.reap(self.release);
    }
}

fn encode_status(status: SegmentStatus) -> [u8; SYSV_SHM_STATUS_BYTES] {
    let p = status.permissions;
    let mut bytes = [0; SYSV_SHM_STATUS_BYTES];
    let words = [
        p.owner, p.group, p.creator, p.creator_group, p.mode, status.size,
        status.last_pid as u32, status.creator_pid as u32, status.attachments,
    ];
    for (field, value) in bytes[..36].chunks_exact_mut(4).zip(words) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    for (field, value) in bytes[40..].chunks_exact_mut(8).zip([status.attach_time, status.detach_time, status.change_time]) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

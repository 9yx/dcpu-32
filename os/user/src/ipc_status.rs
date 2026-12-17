//! Read-only System V IPC report shared by the domain and POSIX transport.
pub use crate::sysv_ipc::Permissions;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Facility {
    Queue = 1,
    Memory = 2,
    Semaphore = 4,
}

impl Facility {
    pub const ALL: u32 = 7;

    pub const fn mask(self) -> u32 {
        self as u32
    }
}

pub const WAIT_SEND: u32 = 1;
pub const WAIT_RECEIVE: u32 = 2;
pub const FIRST_EVENT: u32 = 4;
pub const SECOND_EVENT: u32 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub facility: Facility,
    pub id: i32,
    pub key: i32,
    pub permissions: Permissions,
    pub flags: u32,
    pub outstanding_bytes: u32,
    /// Queue depth, number of attached processes, or number of semaphores.
    pub count: u32,
    /// Queue byte limit or memory size.
    pub limit: u32,
    /// Queue sender/receiver or memory creator/last operator.
    pub pids: [i32; 2],
    /// Queue send/receive, memory attach/detach, or semaphore operation time.
    pub times: [i64; 2],
    pub change_time: i64,
}

pub(crate) const HEADER_BYTES: usize = 4;
pub(crate) const ENTRY_BYTES: usize = 80;

impl Entry {
    pub(crate) fn encode(self, output: &mut [u8]) {
        let p = self.permissions;
        let values = [
            self.facility.mask(), self.id as u32, self.key as u32, p.owner, p.group,
            p.creator, p.creator_group, p.mode, self.flags, self.outstanding_bytes,
            self.count, self.limit, self.pids[0] as u32, self.pids[1] as u32,
        ];
        for (field, value) in output[..56].chunks_exact_mut(4).zip(values) {
            field.copy_from_slice(&value.to_le_bytes());
        }
        for (field, value) in output[56..].chunks_exact_mut(8).zip([self.times[0], self.times[1], self.change_time]) {
            field.copy_from_slice(&value.to_le_bytes());
        }
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    fn decode(input: &[u8]) -> Option<Self> {
        let [
            facility, id, key, owner, group, creator, creator_group, mode, flags,
            outstanding_bytes, count, limit, pid1, pid2,
        ] = core::array::from_fn(|index| {
            let at = index * 4;
            u32::from_le_bytes(input[at..at + 4].try_into().unwrap())
        });
        let facility = match facility {
            1 => Facility::Queue, 2 => Facility::Memory, 4 => Facility::Semaphore, _ => return None,
        };
        let time = |offset| i64::from_le_bytes(input[offset..offset + 8].try_into().unwrap());
        Some(Self {
            facility, id: id as i32, key: key as i32, permissions: Permissions { owner, group, creator, creator_group, mode },
            flags, outstanding_bytes, count, limit, pids: [pid1 as i32, pid2 as i32],
            times: [time(56), time(64)], change_time: time(72),
        })
    }
}

/// A coherent snapshot restricted to facilities visible to the caller.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub struct Snapshot {
    data: [u8; dcpu32_os_abi::IO_BUFFER_MAX],
    length: usize,
    used: u32,
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
impl Snapshot {
    pub fn read(mask: u32) -> Result<Self, u32> {
        use crate::{EINVAL, EIO, protocol::SYSV_IPC_SNAPSHOT, transport::call_buffer};
        if mask == 0 || mask & !Facility::ALL != 0 { return Err(EINVAL); }
        let mut data = [0; dcpu32_os_abi::IO_BUFFER_MAX];
        let length = unsafe { call_buffer(SYSV_IPC_SNAPSHOT, mask as i32, data.as_mut_ptr(), data.len())? };
        if !(HEADER_BYTES..=data.len()).contains(&length) || (length - HEADER_BYTES) % ENTRY_BYTES != 0 {
            return Err(EIO);
        }
        let used = u32::from_le_bytes(data[..HEADER_BYTES].try_into().unwrap());
        if used & !mask != 0 || data[HEADER_BYTES..length].chunks_exact(ENTRY_BYTES).any(|record| {
            Entry::decode(record).is_none_or(|entry| used & entry.facility.mask() == 0)
        }) {
            return Err(EIO);
        }
        Ok(Self { data, length, used })
    }

    pub fn used(&self, facility: Facility) -> bool {
        self.used & facility.mask() != 0
    }

    pub fn entries(&self, facility: Facility) -> impl Iterator<Item = Entry> + '_ {
        self.data[HEADER_BYTES..self.length].chunks_exact(ENTRY_BYTES)
            .filter_map(Entry::decode).filter(move |entry| entry.facility == facility)
    }
}

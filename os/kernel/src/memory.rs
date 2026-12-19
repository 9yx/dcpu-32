//! Address-space adapter contracts and file mapping notifications.
use dcpu32_os_abi::vm;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferCopy {
    pub source_root: u32,
    pub source: u32,
    pub destination_root: u32,
    pub destination: u32,
    pub len: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VmRequest {
    pub root: u32,
    pub operation: u32,
    pub address: u32,
    pub length: u32,
    pub protection: u32,
    pub flags: u32,
    pub destination: u32,
    pub address_limit: u32,
    pub backing: Option<MappingBacking>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MappingBacking {
    pub root: u32,
    pub staging: u32,
    pub lease: u32,
    pub bytes: u32,
    pub offset: u64,
    pub max_write: bool,
}

pub(crate) struct MappingEvents {
    released: [u64; vm::MAPPING_BANKS],
    writes: bool,
}

impl MappingEvents {
    pub(crate) const EMPTY: Self = Self { released: [0; vm::MAPPING_BANKS], writes: false };

    pub(crate) fn notify(&mut self, leases: [u64; vm::MAPPING_BANKS], writes: bool) -> bool {
        if !writes && leases.iter().all(|&mask| mask == 0) { return false; }
        for (pending, mask) in self.released.iter_mut().zip(leases) {
            *pending |= mask;
        }
        self.writes |= writes;
        true
    }

    pub(crate) fn take_release(&mut self) -> Option<(usize, u64)> {
        let bank = self.released.iter().position(|&mask| mask != 0)?;
        Some((bank, core::mem::take(&mut self.released[bank])))
    }

    pub(crate) fn take_write(&mut self) -> bool {
        core::mem::take(&mut self.writes)
    }

    pub(crate) fn revive(&mut self, lease: u32) {
        let index = (lease - 1) as usize;
        self.released[index / 64] &= !(1 << (index % 64));
    }
}

#[test]
fn revival_cancels_only_its_lease_and_write_notifications_coalesce() {
    let mut events = MappingEvents::EMPTY;
    let mut leases = [0; vm::MAPPING_BANKS];
    assert!(!events.notify(leases, false));
    leases[0] = 1 << 63;
    assert!(events.notify(leases, true));
    leases[0] = 1;
    assert!(events.notify(leases, true));
    events.revive(64);
    assert_eq!(events.take_release(), Some((0, 1)));
    assert_eq!(events.take_release(), None);
    assert!(events.take_write());
    assert!(!events.take_write());
}

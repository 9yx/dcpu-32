//! Shared PMGRE segment storage and PID-targeted grants in the graphics service.

use dcpu32_os_abi::{task_slot, MAX_TASKS};
use crate::{SharedExtent, SharedRam, EACCES, EBADF, EBUSY, EINVAL, ENOENT, ENOSPC};
use dcpu32_gpi::segment_memory::SEGMENT_BYTES;

pub const GRE_SEGMENT_CONTROL_PATH: &[u8] = b"/dev/gresegctl";
pub const GRE_SEGMENT_DIRECTORY_PATH: &[u8] = b"/dev/gresegs";
pub const GRE_SEGMENT_ALLOCATE: u8 = 1;
pub const GRE_SEGMENT_GRANT: u8 = 2;
pub const GRE_SEGMENT_FLUSH: u8 = 3;
const COMMAND_BYTES: usize = 5;

struct Segment {
    id: u32,
    owner: u32,
    recipients: [u32; MAX_TASKS],
    opens: u32,
    ram: SharedRam,
}

#[derive(Clone, Copy)]
struct Control {
    id: u32,
    pid: u32,
    segment: Option<u32>,
}

pub(super) struct GreSegments {
    allocate: fn(usize) -> Result<SharedRam, u32>,
    controls: [Option<Control>; MAX_TASKS],
    segments: [Option<Segment>; MAX_TASKS],
    next_id: u32,
}

impl GreSegments {
    pub(super) const fn new(allocate: fn(usize) -> Result<SharedRam, u32>) -> Self {
        Self {
            allocate,
            controls: [None; MAX_TASKS],
            segments: [const { None }; MAX_TASKS],
            next_id: 1,
        }
    }

    pub(super) fn open_control(&mut self, pid: u32) -> Result<u32, u32> {
        task_slot(pid).ok_or(EACCES)?;
        let slot = self.controls.iter_mut().find(|slot| slot.is_none()).ok_or(ENOSPC)?;
        let id = self.next_id;
        self.next_id = id.checked_add(1).ok_or(ENOSPC)?;
        *slot = Some(Control { id, pid, segment: None });
        Ok(id)
    }

    pub(super) fn read_control(&self, id: u32, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let control = self.controls.iter().flatten().find(|control| control.id == id).ok_or(EBADF)?;
        let segment = control.segment.ok_or(EINVAL)?.to_le_bytes();
        let start = offset.checked_sub(COMMAND_BYTES as u64).ok_or(EINVAL)?.min(4) as usize;
        let count = output.len().min(4 - start);
        output[..count].copy_from_slice(&segment[start..start + count]);
        Ok(count)
    }

    pub(super) fn write_control(
        &mut self, id: u32, offset: u64, bytes: &[u8], registered: impl Fn(u32) -> bool,
    ) -> Result<usize, u32> {
        let &[op, a, b, c, d] = bytes else { return Err(EINVAL); };
        let value = u32::from_le_bytes([a, b, c, d]);
        let control = self.controls.iter_mut().flatten().find(|control| control.id == id).ok_or(EBADF)?;
        match op {
            GRE_SEGMENT_ALLOCATE if offset == 0 && control.segment.is_none() => {
                if !(1..SEGMENT_BYTES * 256).contains(&value) {
                    return Err(EINVAL);
                }
                let slot = self.segments.iter_mut().find(|slot| slot.is_none()).ok_or(ENOSPC)?;
                let ram = (self.allocate)(value as usize)?;
                *slot = Some(Segment { id, owner: control.pid, recipients: [0; MAX_TASKS], opens: 0, ram });
                control.segment = Some(id);
            }
            GRE_SEGMENT_GRANT if offset >= (COMMAND_BYTES + 4) as u64 => {
                let target = task_slot(value).filter(|_| registered(value)).ok_or(EACCES)?;
                let segment = control.segment.ok_or(EINVAL)?;
                let entry = self.segments.iter_mut().flatten().find(|entry| entry.id == segment).ok_or(ENOENT)?;
                entry.recipients[target] = value;
            }
            GRE_SEGMENT_FLUSH if offset == 0 && value == 0 && control.segment.is_none() => {
                let pid = control.pid;
                self.clear_grants(pid);
                self.reclaim();
            }
            _ => return Err(EINVAL),
        }
        Ok(bytes.len())
    }

    pub(super) fn close_control(&mut self, id: u32) {
        if let Some(slot) = self.controls.iter_mut().find(|slot| slot.is_some_and(|control| control.id == id)) {
            *slot = None;
            if let Some(entry) = self.segments.iter_mut().flatten().find(|entry| entry.id == id) {
                entry.owner = 0;
            }
        }
        self.reclaim();
    }

    pub(super) fn reset_process(&mut self, pid: u32) {
        for control in &mut self.controls {
            if control.is_some_and(|control| control.pid == pid) {
                *control = None;
            }
        }
        for entry in self.segments.iter_mut().flatten() {
            if entry.owner == pid {
                entry.owner = 0;
            }
        }
        self.clear_grants(pid);
        self.reclaim();
    }

    fn clear_grants(&mut self, pid: u32) {
        let Some(slot) = task_slot(pid) else { return; };
        for entry in self.segments.iter_mut().flatten() {
            if entry.recipients[slot] == pid {
                entry.recipients[slot] = 0;
            }
        }
    }

    fn reclaim(&mut self) {
        for slot in &mut self.segments {
            if let Some(entry) = slot.as_mut() {
                if entry.owner == 0 && entry.opens == 0 && entry.recipients == [0; MAX_TASKS]
                    && entry.ram.release().is_ok()
                {
                    *slot = None;
                }
            }
        }
    }

    pub(super) fn size(&self, id: u32) -> Option<usize> {
        self.segments.iter().flatten().find(|entry| entry.id == id).map(|entry| entry.ram.len())
    }

    pub(super) fn open(&mut self, id: u32, pid: u32) -> Result<(), u32> {
        let slot = task_slot(pid).ok_or(EACCES)?;
        let entry = self.segments.iter_mut().flatten().find(|entry| entry.id == id).ok_or(ENOENT)?;
        if entry.owner != pid && entry.recipients[slot] != pid {
            return Err(EACCES);
        }
        entry.opens = entry.opens.checked_add(1).ok_or(EBUSY)?;
        Ok(())
    }

    pub(super) fn close(&mut self, id: u32) {
        if let Some(entry) = self.segments.iter_mut().flatten().find(|entry| entry.id == id) {
            entry.opens -= 1;
        }
        self.reclaim();
    }

    pub(super) fn extent(&self, id: u32) -> Result<SharedExtent, u32> {
        let entry = self.segments.iter().flatten().find(|entry| entry.id == id).ok_or(ENOENT)?;
        Ok(entry.ram.extent(0, entry.ram.len()))
    }

    pub(super) fn read(&self, id: u32, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let entry = self.segments.iter().flatten().find(|entry| entry.id == id).ok_or(ENOENT)?;
        let start = offset.min(entry.ram.len() as u64) as usize;
        let count = output.len().min(entry.ram.len() - start);
        entry.ram.read(start, &mut output[..count]);
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(operation: u8, value: u32) -> [u8; COMMAND_BYTES] {
        let [a, b, c, d] = value.to_le_bytes();
        [operation, a, b, c, d]
    }

    #[test]
    fn grant_names_exact_pid_and_backing_outlives_owner_until_last_open() {
        let mut service = GreSegments::new(SharedRam::allocate);
        let owner = 7;
        let recipient = 9;
        let id = service.open_control(owner).unwrap();
        let size = SEGMENT_BYTES * 17 + 1;
        assert_eq!(service.write_control(id, 0, &command(GRE_SEGMENT_ALLOCATE, size), |_| false), Ok(5));
        assert_eq!(service.extent(id).unwrap().bytes, size);
        assert_eq!(service.open(id, owner), Ok(()));
        assert_eq!(service.open(id, recipient), Err(EACCES));
        let grant = command(GRE_SEGMENT_GRANT, recipient);
        assert_eq!(service.write_control(id, 9, &grant, |_| false), Err(EACCES));
        assert_eq!(service.write_control(id, 9, &grant, |pid| pid == recipient), Ok(5));
        assert_eq!(service.open(id, recipient + MAX_TASKS as u32), Err(EACCES));
        assert_eq!(service.open(id, recipient), Ok(()));
        service.close_control(id);
        service.close(id);
        assert_eq!(service.open(id, owner), Err(EACCES));
        let flush = service.open_control(recipient).unwrap();
        assert_eq!(service.write_control(flush, 0, &command(GRE_SEGMENT_FLUSH, 0), |_| false), Ok(5));
        service.close_control(flush);
        assert_eq!(service.open(id, recipient), Err(EACCES));
        assert_eq!(service.size(id), Some(size as usize));
        service.close(id);
        assert_eq!(service.size(id), None);
    }
}

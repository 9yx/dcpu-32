//! Process-local ownership of the mappings returned by the native PMGRE ABI.

use core::{cell::UnsafeCell, ptr};
use dcpu32_gpi::segment_memory::{ERROR_INVALID_PARAMETER, ERROR_NOT_ENOUGH_MEMORY};
use dcpu32_user::{
    close, ffi::pthread_atfork, fstat, getpid, open, pthread::Mutex, read, vm, EIO, EINVAL,
    O_CLOEXEC, O_RDWR,
    ninep::{GRE_SEGMENT_ALLOCATE, GRE_SEGMENT_CONTROL_PATH, GRE_SEGMENT_DIRECTORY_PATH,
        GRE_SEGMENT_FLUSH, GRE_SEGMENT_GRANT},
};

use super::Mapping;

struct Segment {
    id: u32,
    shared_id: u32,
    owner: Option<(u32, SegmentControl)>,
    mapping: Mapping,
}

struct Registry {
    entries: [Option<Segment>; 256],
    last_id: u32,
    fork_handlers: bool,
}

static LOCK: Mutex = Mutex::new();
struct Storage(UnsafeCell<Registry>);

// All registry access is serialized by LOCK. After fork both processes own
// their copy of the metadata and the kernel tracks each address-space mapping.
unsafe impl Sync for Storage {}

static STORAGE: Storage = Storage(UnsafeCell::new(Registry {
    entries: [const { None }; 256],
    last_id: 0,
    fork_handlers: false,
}));

unsafe extern "C" fn before_fork() {
    LOCK.lock().expect("lock PMGRE mappings before fork");
}

unsafe extern "C" fn after_fork() {
    LOCK.unlock().expect("unlock PMGRE mappings after fork");
}

struct Unlock;

impl Drop for Unlock {
    fn drop(&mut self) {
        LOCK.unlock().expect("unlock PMGRE mappings");
    }
}

fn with_registry<T>(apply: impl FnOnce(&mut Registry) -> Result<T, u32>) -> Result<T, u32> {
    LOCK.lock()?;
    let _unlock = Unlock;
    apply(unsafe { &mut *STORAGE.0.get() })
}

struct SegmentControl(i32);

impl SegmentControl {
    fn open() -> Result<Self, u32> {
        open(GRE_SEGMENT_CONTROL_PATH, O_RDWR | O_CLOEXEC).map(Self)
    }

    fn command(&self, op: u8, value: u32) -> Result<(), u32> {
        let [a, b, c, d] = value.to_le_bytes();
        crate::io::write_all(self.0, &[op, a, b, c, d])
    }

    fn allocate(&self, size: u32) -> Result<u32, u32> {
        self.command(GRE_SEGMENT_ALLOCATE, size)?;
        let mut bytes = [0; 4];
        if read(self.0, &mut bytes)? != bytes.len() {
            return Err(EIO);
        }
        Ok(u32::from_le_bytes(bytes))
    }
}

impl Drop for SegmentControl {
    fn drop(&mut self) {
        let _ = close(self.0);
    }
}

fn map(id: u32) -> Result<Mapping, u32> {
    let mut digits = [0; 20];
    let id = crate::io::number(u64::from(id), &mut digits);
    let prefix = GRE_SEGMENT_DIRECTORY_PATH.len();
    let mut path = [0; GRE_SEGMENT_DIRECTORY_PATH.len() + 1 + 10];
    path[..prefix].copy_from_slice(GRE_SEGMENT_DIRECTORY_PATH);
    path[prefix] = b'/';
    path[prefix + 1..prefix + 1 + id.len()].copy_from_slice(id);
    let fd = open(&path[..prefix + 1 + id.len()], O_RDWR | O_CLOEXEC)?;
    let mapping = (|| {
        let length = usize::try_from(fstat(fd)?.st_size).ok().filter(|&length| length != 0).ok_or(EINVAL)?;
        let address = unsafe {
            vm::mmap(ptr::null_mut(), length, vm::PROT_READ | vm::PROT_WRITE, vm::MAP_SHARED, fd, 0)
        }?;
        Ok(Mapping { address, length })
    })();
    let _ = close(fd);
    mapping
}

impl Registry {
    fn insert(
        &mut self, create: impl FnOnce() -> Result<(u32, Option<(u32, SegmentControl)>, Mapping), u32>,
    ) -> Result<SegmentAllocation, u32> {
        if !self.fork_handlers {
            // These callbacks are part of the application, which outlives every loaded DLL.
            let error = unsafe { pthread_atfork(Some(before_fork), Some(after_fork), Some(after_fork)) };
            if error != 0 {
                return Err(error as u32);
            }
            self.fork_handlers = true;
        }
        let entry = self.entries.iter_mut().find(|entry| entry.is_none()).ok_or(dcpu32_user::ENOSPC)?;
        let id = self.last_id.checked_add(1).ok_or(dcpu32_user::ENOSPC)?;
        let (shared_id, owner, mapping) = create()?;
        *entry = Some(Segment { id, shared_id, owner, mapping });
        self.last_id = id;
        Ok(SegmentAllocation(id))
    }

    fn allocate(&mut self, size: u32) -> Result<SegmentAllocation, u32> {
        self.insert(|| {
            let process = getpid()?;
            let control = SegmentControl::open()?;
            let id = control.allocate(size)?;
            Ok((id, Some((process, control)), map(id)?))
        })
    }

    fn release(entry: &mut Option<Segment>) -> Result<(), u32> {
        if let Some(segment) = entry.as_mut() {
            segment.mapping.unmap().map_err(|_| ERROR_INVALID_PARAMETER)?;
            *entry = None;
        }
        Ok(())
    }
}

pub struct SegmentAllocation(u32);

impl SegmentAllocation {
    /// Returns null after this process flushes the mapping.
    pub fn address(&self) -> *mut u8 {
        self.mapping_info().0
    }

    pub fn size(&self) -> u32 {
        self.mapping_info().1
    }

    pub fn shared_id(&self) -> Option<u32> {
        with_registry(|registry| {
            Ok(registry.entries.iter().flatten().find(|segment| segment.id == self.0)
                .map(|segment| segment.shared_id))
        }).ok().flatten()
    }

    pub fn attach(id: u32) -> Result<Self, u32> {
        with_registry(|registry| registry.insert(|| Ok((id, None, map(id)?))))
    }

    fn mapping_info(&self) -> (*mut u8, u32) {
        with_registry(|registry| {
            let segment = registry.entries.iter().flatten().find(|segment| segment.id == self.0)
                .ok_or(ERROR_INVALID_PARAMETER)?;
            Ok((segment.mapping.address, segment.mapping.length as u32))
        }).unwrap_or((ptr::null_mut(), 0))
    }

    fn release(&self) -> Result<bool, u32> {
        with_registry(|registry| {
            let Some(entry) = registry.entries.iter_mut().find(|entry| {
                entry.as_ref().is_some_and(|segment| segment.id == self.0)
            }) else {
                return Ok(false);
            };
            Registry::release(entry).map(|()| true)
        })
    }
}

impl Drop for SegmentAllocation {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

pub(super) unsafe extern "C" fn change(slot: *mut (), size: u32) -> u32 {
    let slot = slot.cast::<Option<SegmentAllocation>>();
    if !slot.is_aligned() {
        return ERROR_INVALID_PARAMETER;
    }
    let Some(slot) = (unsafe { slot.as_mut() }) else {
        return ERROR_INVALID_PARAMETER;
    };
    if size != 0 {
        if slot.is_some() {
            return ERROR_INVALID_PARAMETER;
        }
        return match with_registry(|registry| registry.allocate(size)) {
            Ok(segment) => {
                *slot = Some(segment);
                0
            }
            Err(dcpu32_user::EINVAL | dcpu32_user::EACCES) => ERROR_INVALID_PARAMETER,
            Err(_) => ERROR_NOT_ENOUGH_MEMORY,
        };
    }

    let Some(segment) = slot.as_ref() else { return ERROR_INVALID_PARAMETER; };
    match segment.release() {
        Ok(released) => {
            *slot = None;
            if released { 0 } else { ERROR_INVALID_PARAMETER }
        }
        Err(_) => ERROR_INVALID_PARAMETER,
    }
}

pub(super) fn flush(clear_grants: bool) -> Result<(), u32> {
    with_registry(|registry| {
        let mut result = Ok(());
        for entry in &mut registry.entries {
            if let Err(error) = Registry::release(entry) {
                result = Err(error);
            }
        }
        if clear_grants {
            SegmentControl::open()?.command(GRE_SEGMENT_FLUSH, 0)?;
        }
        result
    })
}

pub(super) extern "C" fn give(target: u32) -> u32 {
    if target == 0 || target > i32::MAX as u32 {
        return ERROR_INVALID_PARAMETER;
    }
    let result = with_registry(|registry| {
        let caller = getpid()?;
        let mut result = Ok(());
        for segment in registry.entries.iter().flatten() {
            if let Some((owner, control)) = &segment.owner {
                if *owner == caller {
                    if let Err(error) = control.command(GRE_SEGMENT_GRANT, target) {
                        result = Err(error);
                    }
                }
            }
        }
        result
    });
    result.map_or(ERROR_INVALID_PARAMETER, |()| 0)
}

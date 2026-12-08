//! Process-wide keys and the calling thread's lazily allocated values.
use core::{ffi::c_void, mem, ptr, sync::atomic::{AtomicPtr, AtomicU32, AtomicUsize, Ordering::*}};
use crate::{config::{PTHREAD_DESTRUCTOR_ITERATIONS, PTHREAD_KEYS_MAX}, vm, EAGAIN, EINVAL, ENOMEM};

pub type Destructor = unsafe extern "C" fn(*mut c_void);
// Guest instruction addresses are nonzero and four-byte aligned.
const NO_DESTRUCTOR: usize = 1;
const RETIRED: usize = 2;
const INDEX_BITS: u32 = PTHREAD_KEYS_MAX.trailing_zeros();
const INDEX_MASK: u32 = (PTHREAD_KEYS_MAX - 1) as u32;
const LAST_GENERATION: u32 = u32::MAX >> INDEX_BITS;
const _: () = assert!(PTHREAD_KEYS_MAX.is_power_of_two());

struct Key {
    callback: AtomicUsize,
    generation: AtomicU32,
}

impl Key {
    fn callback(&self, generation: u32) -> Option<usize> {
        let callback = self.callback.load(Acquire);
        (callback != 0 && callback != RETIRED && self.generation.load(Acquire) == generation)
            .then_some(callback)
    }
}

static KEYS: [Key; PTHREAD_KEYS_MAX] = [const {
    Key { callback: AtomicUsize::new(0), generation: AtomicU32::new(0) }
}; PTHREAD_KEYS_MAX];

#[derive(Copy, Clone)]
struct Value {
    generation: u32,
    data: *mut c_void,
}

fn thread_values() -> &'static AtomicPtr<Value> {
    // Third word in the thread control block.
    unsafe { &*crate::ffi::__dcpu_errno_location().add(2).cast() }
}

fn decode(key: u32) -> (usize, u32) {
    ((key & INDEX_MASK) as usize, key >> INDEX_BITS)
}

/// # Safety
/// The callback must stay callable while threads may run destructors for this key.
pub unsafe fn create(destructor: Option<Destructor>) -> Result<u32, u32> {
    let callback = destructor.map_or(NO_DESTRUCTOR, |f| f as usize);
    for (index, key) in KEYS.iter().enumerate() {
        if key.callback.compare_exchange(0, callback, AcqRel, Relaxed).is_ok() {
            return Ok((key.generation.load(Relaxed) << INDEX_BITS) | index as u32);
        }
    }
    Err(EAGAIN)
}

pub fn delete(handle: u32) -> Result<(), u32> {
    let (index, generation) = decode(handle);
    let key = &KEYS[index];
    let callback = key.callback(generation).ok_or(EINVAL)?;
    // Never wrap a generation back to a value a long-lived thread could hold.
    if generation < LAST_GENERATION {
        key.generation.compare_exchange(generation, generation + 1, AcqRel, Relaxed).map_err(|_| EINVAL)?;
        key.callback.store(0, Release);
    } else {
        key.callback.compare_exchange(callback, RETIRED, AcqRel, Relaxed).map_err(|_| EINVAL)?;
    }
    Ok(())
}

/// # Safety
/// A non-null value must satisfy the key destructor’s contract until replaced or destroyed.
pub unsafe fn set(handle: u32, data: *const c_void) -> Result<(), u32> {
    let (index, generation) = decode(handle);
    let key = &KEYS[index];
    key.callback(generation).ok_or(EINVAL)?;
    let values = if data.is_null() {
        let values = thread_values().load(Acquire);
        if values.is_null() { return Ok(()); }
        values
    } else {
        values_page()?
    };
    unsafe { values.add(index).write(Value { generation, data: data.cast_mut() }) };
    Ok(())
}

fn values_page() -> Result<*mut Value, u32> {
    let head = thread_values();
    unsafe {
        let cached = head.load(Acquire);
        if !cached.is_null() { return Ok(cached); }
        let page = vm::mmap(ptr::null_mut(), vm::PAGE_SIZE as usize, vm::PROT_READ | vm::PROT_WRITE,
            vm::MAP_PRIVATE | vm::MAP_ANONYMOUS, -1, 0).map_err(|_| ENOMEM)?;
        match head.compare_exchange(ptr::null_mut(), page.cast(), AcqRel, Acquire) {
            Ok(_) => Ok(page.cast()),
            Err(current) => {
                vm::munmap(page, vm::PAGE_SIZE as usize).expect("unused pthread values mapping");
                Ok(current)
            }
        }
    }
}

pub fn get(handle: u32) -> *mut c_void {
    let (index, generation) = decode(handle);
    let values = thread_values().load(Acquire);
    if values.is_null() || KEYS[index].callback(generation).is_none() { return ptr::null_mut(); }
    let value = unsafe { values.add(index).read() };
    if value.generation == generation { value.data } else { ptr::null_mut() }
}

const KEY_STORAGE_BYTES: usize = PTHREAD_KEYS_MAX * mem::size_of::<Value>();
const LOCALE_NAME_OFFSET: usize = KEY_STORAGE_BYTES + mem::size_of::<AtomicPtr<super::emutls::Entry>>();
pub(crate) const LOCALE_NAME_BYTES: usize = vm::PAGE_SIZE as usize - LOCALE_NAME_OFFSET;

pub(super) fn emutls_head(create: bool) -> Result<Option<&'static AtomicPtr<super::emutls::Entry>>, u32> {
    let values = if create { values_page()? } else { thread_values().load(Acquire) };
    Ok((!values.is_null()).then(|| unsafe { &*values.add(PTHREAD_KEYS_MAX).cast() }))
}

pub(crate) fn locale_name_buffer() -> Result<*mut u8, u32> {
    // The remaining part of the thread's values page shares its lifetime.
    Ok(unsafe { values_page()?.cast::<u8>().add(LOCALE_NAME_OFFSET) })
}

pub(super) fn destroy_values() -> Option<crate::signal::SigSet> {
    use crate::signal::{sigfillset, sigprocmask, SIG_BLOCK};

    let head = thread_values();
    let values = head.load(Acquire);
    if values.is_null() { return None; }
    for _ in 0..PTHREAD_DESTRUCTOR_ITERATIONS {
        let mut invoked = false;
        for (index, key) in KEYS.iter().enumerate() {
            let slot = unsafe { values.add(index) };
            let value = unsafe { slot.read() };
            if value.data.is_null() { continue; }
            let Some(callback) = key.callback(value.generation) else { continue };
            if callback == NO_DESTRUCTOR { continue; }
            unsafe {
                (*slot).data = ptr::null_mut();
                let destructor: Destructor = mem::transmute(callback);
                destructor(value.data);
            }
            invoked = true;
        }
        if !invoked { break; }
    }
    // Keep signal handlers out after detaching TLS and until the kernel decides
    // whether this thread returns to run process exit handlers.
    let mask = sigprocmask(SIG_BLOCK, Some(sigfillset())).expect("block signals for thread exit");
    unsafe {
        super::emutls::destroy(&*values.add(PTHREAD_KEYS_MAX).cast());
        head.store(ptr::null_mut(), Release);
        vm::munmap(values.cast(), vm::PAGE_SIZE as usize).expect("live pthread values mapping");
    }
    Some(mask)
}

//! Single-core cooperative scheduler for the signed soft-float ARM64 profile.
//! Never switch during allocation or a POSIX call. No borrow of scheduler
//! state may survive a switch, TLS destructor or application callback.
use std::{
    alloc::{alloc, dealloc, Layout},
    ptr,
    time::Duration,
};

const SLOTS: usize = 8;
const KEYS: usize = 128;
type Dtor = unsafe extern "C" fn(*mut u8);
type Entry = unsafe fn(*mut u8);

struct Task {
    sp: *mut u8,
    stack: Option<(*mut u8, Layout)>,
    entry: Option<(Entry, *mut u8)>,
    tls: [*mut u8; KEYS],
    joining: Option<usize>,
    waiting: *mut u32,
    deadline: Option<Duration>,
    detached: bool,
    done: bool,
}

impl Task {
    const EMPTY: Self = Self {
        sp: ptr::null_mut(),
        stack: None,
        entry: None,
        tls: [ptr::null_mut(); KEYS],
        joining: None,
        waiting: ptr::null_mut(),
        deadline: None,
        detached: false,
        done: false,
    };
}
static mut TASKS: [Task; SLOTS] = [const { Task::EMPTY }; SLOTS];
static mut CURRENT: usize = 0;
static mut DTORS: [Option<Dtor>; KEYS] = [None; KEYS];
static mut NEXT_KEY: usize = 1;

// AAPCS64 nonvolatile registers and return address. Both compilers use
// aarch64-unknown-none-softfloat. SP stays aligned at each call boundary.
std::arch::global_asm!(
    ".text",
    ".global tablet_switch",
    "tablet_switch:",
    "stp x19,x20,[sp,#-96]!",
    "stp x21,x22,[sp,#16]",
    "stp x23,x24,[sp,#32]",
    "stp x25,x26,[sp,#48]",
    "stp x27,x28,[sp,#64]",
    "stp x29,x30,[sp,#80]",
    "mov x2,sp",
    "str x2,[x0]",
    "mov sp,x1",
    "ldp x29,x30,[sp,#80]",
    "ldp x27,x28,[sp,#64]",
    "ldp x25,x26,[sp,#48]",
    "ldp x23,x24,[sp,#32]",
    "ldp x21,x22,[sp,#16]",
    "ldp x19,x20,[sp],#96",
    "ret",
);
extern "C" {
    fn tablet_switch(save: *mut *mut u8, resume: *mut u8);
}

extern "C" fn begin() -> ! {
    unsafe {
        let (entry, arg) = TASKS[CURRENT].entry.take().unwrap();
        entry(arg);
        TASKS[CURRENT].done = true;
        guest_yield();
        std::process::abort()
    }
}

// A completed worker can only be reclaimed from another stack.
unsafe fn reap(id: usize) {
    if id != CURRENT && TASKS[id].done && TASKS[id].detached {
        let (base, layout) = TASKS[id].stack.take().unwrap();
        TASKS[id] = Task::EMPTY;
        dealloc(base, layout);
    }
}

#[no_mangle]
unsafe fn guest_start(size: usize, entry: Entry, arg: *mut u8) -> Result<usize, u32> {
    for i in 1..SLOTS {
        reap(i);
    }
    let id = (1..SLOTS)
        .find(|&i| TASKS[i].stack.is_none())
        .ok_or(11u32)?;
    let layout = Layout::from_size_align(size.max(65536), 16)
        .map_err(|_| 22u32)?
        .pad_to_align();
    let base = alloc(layout);
    if base.is_null() {
        return Err(12);
    }
    let sp = base.add(layout.size() - 96);
    sp.write_bytes(0, 96);
    sp.add(88)
        .cast::<usize>()
        .write(begin as *const () as usize);
    TASKS[id].stack = Some((base, layout));
    TASKS[id].sp = sp;
    TASKS[id].entry = Some((entry, arg));
    Ok(id)
}

#[no_mangle]
fn guest_join(id: usize) {
    unsafe {
        if !TASKS[id].done {
            TASKS[CURRENT].joining = Some(id);
            guest_yield();
            TASKS[CURRENT].joining = None;
        }
        guest_detach(id);
    }
}
#[no_mangle]
fn guest_detach(id: usize) {
    unsafe {
        TASKS[id].detached = true;
        reap(id);
    }
}

#[no_mangle]
fn guest_yield() {
    unsafe {
        let old = CURRENT;
        loop {
            let mut delay = Duration::MAX;
            for step in 1..=SLOTS {
                let i = (old + step) % SLOTS;
                if (i != 0 && TASKS[i].stack.is_none()) || TASKS[i].done {
                    continue;
                }
                if TASKS[i].joining.is_some_and(|id| !TASKS[id].done) {
                    continue;
                }
                if let Some(end) = TASKS[i].deadline {
                    let left = end.saturating_sub(super::guest_now(false));
                    if !left.is_zero() {
                        delay = delay.min(left);
                        continue;
                    }
                } else if !TASKS[i].waiting.is_null() {
                    continue;
                }
                if i != old {
                    CURRENT = i;
                    tablet_switch(&raw mut TASKS[old].sp, TASKS[i].sp);
                }
                return;
            }
            // No runnable threads. Let the POSIX server sleep until the
            // earliest timeout, including when the main thread is parked.
            super::sleep_process(delay.min(Duration::from_secs(1)));
        }
    }
}

pub fn sleep(d: Duration) {
    guest_park(ptr::null_mut(), Some(d));
}

#[no_mangle]
fn guest_park(word: *mut u32, timeout: Option<Duration>) -> bool {
    unsafe {
        TASKS[CURRENT].waiting = word;
        TASKS[CURRENT].deadline = timeout.map(|d| super::guest_now(false).saturating_add(d));
        guest_yield();
        TASKS[CURRENT].waiting = ptr::null_mut();
        TASKS[CURRENT].deadline.take().is_none()
    }
}
#[no_mangle]
fn guest_wake(word: *mut u32, all: bool) -> bool {
    let mut woke = false;
    unsafe {
        for i in 0..SLOTS {
            if TASKS[i].waiting == word {
                TASKS[i].waiting = ptr::null_mut();
                TASKS[i].deadline = None;
                woke = true;
                if !all {
                    break;
                }
            }
        }
    }
    woke
}

#[no_mangle]
fn guest_tls_key(dtor: Option<Dtor>) -> usize {
    unsafe {
        let key = NEXT_KEY;
        if key >= KEYS {
            std::process::abort();
        }
        NEXT_KEY += 1;
        DTORS[key] = dtor;
        key
    }
}
#[no_mangle]
unsafe fn guest_tls_set(key: usize, value: *mut u8) {
    TASKS[CURRENT].tls[key] = value;
}
#[no_mangle]
unsafe fn guest_tls_get(key: usize) -> *mut u8 {
    TASKS[CURRENT].tls[key]
}
#[no_mangle]
fn guest_tls_cleanup() {
    unsafe {
        // Bound reinitialization by destructors that create each other's keys.
        for _ in 0..4 {
            let mut ran = false;
            for key in 1..NEXT_KEY {
                if let Some(drop_value) = DTORS[key] {
                    let value = guest_tls_get(key);
                    if !value.is_null() {
                        guest_tls_set(key, ptr::null_mut());
                        drop_value(value);
                        ran = true;
                    }
                }
            }
            if !ran {
                return;
            }
        }
    }
}

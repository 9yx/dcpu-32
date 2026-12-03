use core::{
    cell::UnsafeCell,
    ffi::c_void,
    mem::MaybeUninit,
    sync::atomic::{compiler_fence, AtomicU32, Ordering},
};
use crate::{
    ffi::PthreadAttr,
    signal::{signal_bit, SigValue},
    transport::{invoke, word_call},
    EAGAIN, EINTR, EINVAL, EIO,
};
use dcpu32_os_abi::{signal::AIO_SIGNAL, sync::{RELEASE_WORD, WAIT_WORD}};

#[derive(Clone, Copy)]
pub(crate) enum Notification {
    Signal { number: u32, value: u32 },
    Thread { function: extern "C" fn(SigValue), value: SigValue, attr: PthreadAttr },
}

impl Notification {
    pub(crate) fn signal(number: i32, value: u32) -> Result<Self, u32> {
        signal_bit(number).ok_or(EINVAL)?;
        Ok(Self::Signal { number: number as u32, value })
    }

    pub(super) fn reserve(self) -> Result<ReservedNotification, u32> {
        match self {
            Self::Signal { number, value } => {
                call(0, 0)?;
                Ok(ReservedNotification::Signal(ReservedSignal { number, value }))
            }
            Self::Thread { function, value, attr } => {
                ReservedThread::start(Callback { function, value }, attr).map(ReservedNotification::Thread)
            }
        }
    }
}

pub(super) enum ReservedNotification {
    Signal(ReservedSignal),
    Thread(ReservedThread),
}

impl ReservedNotification {
    pub(super) fn send(self) {
        match self {
            Self::Signal(signal) => {
                call(signal.number, signal.value).expect("deliver reserved AIO signal");
                core::mem::forget(signal);
            }
            Self::Thread(mut thread) => thread.deliver = true,
        }
    }
}

pub(super) struct ReservedSignal {
    number: u32,
    value: u32,
}

struct Callback {
    function: extern "C" fn(SigValue),
    value: SigValue,
}

struct ThreadSlot {
    in_use: AtomicU32,
    gate: AtomicU32,
    deliver: AtomicU32,
    callback: UnsafeCell<MaybeUninit<Callback>>,
}

// Only the reserver writes callback and only the released thread reads it.
// The thread publishes in_use=0 after copying the callback to its own stack.
unsafe impl Sync for ThreadSlot {}

static THREADS: [ThreadSlot; 2 * super::queue::CAPACITY] = [const {
    ThreadSlot {
        in_use: AtomicU32::new(0),
        gate: AtomicU32::new(0),
        deliver: AtomicU32::new(0),
        callback: UnsafeCell::new(MaybeUninit::uninit()),
    }
}; 2 * super::queue::CAPACITY];

pub(super) fn reset_in_child() {
    for slot in &THREADS {
        slot.in_use.store(0, Ordering::Relaxed);
    }
}

pub(super) struct ReservedThread {
    slot: &'static ThreadSlot,
    deliver: bool,
}

impl ReservedThread {
    fn start(callback: Callback, attr: PthreadAttr) -> Result<Self, u32> {
        let attr = attr.for_notification()?;
        let slot = THREADS.iter().find(|slot| {
            slot.in_use.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok()
        }).ok_or(EAGAIN)?;
        slot.gate.store(1, Ordering::Relaxed);
        unsafe { (*slot.callback.get()).write(callback) };
        let argument = (slot as *const ThreadSlot).cast_mut().cast::<c_void>();
        if let Err(error) = unsafe { attr.spawn(run_callback, argument) } {
            slot.in_use.store(0, Ordering::Release);
            return Err(error);
        }
        Ok(Self { slot, deliver: false })
    }
}

impl Drop for ReservedThread {
    fn drop(&mut self) {
        self.slot.deliver.store(u32::from(self.deliver), Ordering::Relaxed);
        compiler_fence(Ordering::Release);
        // Clear the gate and wake the parked thread in one kernel operation.
        word_call(&self.slot.gate, RELEASE_WORD, [1, 0, 0, 0]).expect("release AIO callback");
    }
}

unsafe extern "C" fn run_callback(argument: *mut c_void) -> *mut c_void {
    let slot = unsafe { &*argument.cast::<ThreadSlot>() };
    while slot.gate.load(Ordering::Acquire) != 0 {
        match word_call(&slot.gate, WAIT_WORD, [1, 0, 0, 0]) {
            Ok(()) | Err(EAGAIN | EINTR) => (),
            Err(error) => panic!("wait for AIO callback: {error}"),
        }
    }
    let deliver = slot.deliver.load(Ordering::Relaxed) != 0;
    let callback = unsafe { (*slot.callback.get()).assume_init_read() };
    slot.in_use.store(0, Ordering::Release);
    if deliver {
        (callback.function)(callback.value);
    }
    core::ptr::null_mut()
}

impl Drop for ReservedSignal {
    fn drop(&mut self) {
        call(u32::MAX, 0).expect("release reserved AIO signal");
    }
}

fn call(operation: u32, value: u32) -> Result<(), u32> {
    let reply = invoke(AIO_SIGNAL, operation, [value, 0, 0, 0]);
    match (reply.status, reply.words[0]) {
        (0, _) => Ok(()),
        (_, 0) => Err(EIO),
        (_, error) => Err(error),
    }
}

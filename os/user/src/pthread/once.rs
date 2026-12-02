//! Process-private one-time initialization. A live initialization carries its PID.
use core::{ffi::c_void, mem::MaybeUninit, sync::atomic::{AtomicU32, Ordering::{Acquire, AcqRel, Release}}};
use dcpu32_os_abi::sync::{NO_DEADLINE, WAIT_WORD, WAKE_WORD};
use crate::{ffi::pthread_cleanup, transport::word_call, EAGAIN, EINTR};

const DONE: u32 = u32::MAX;

#[repr(transparent)]
pub struct Once(AtomicU32);

unsafe extern "C" fn retry(argument: *mut c_void) {
    unsafe { &*argument.cast::<Once>() }.finish(0);
}

impl Once {
    pub const fn new() -> Self { Self(AtomicU32::new(0)) }

    fn finish(&self, state: u32) {
        self.0.store(state, Release);
        word_call(&self.0, WAKE_WORD, [u32::MAX, 0, 0, 0]).expect("wake once waiters");
    }

    pub fn call(&self, initialize: impl FnOnce()) -> Result<(), u32> {
        let mut state = self.0.load(Acquire);
        if state == DONE { return Ok(()); }
        let pid = crate::getpid()?;
        loop {
            if state == DONE { return Ok(()); }
            if state != pid {
                // In a fork child an initializer owned by a vanished thread can be retried.
                match self.0.compare_exchange(state, pid, AcqRel, Acquire) {
                    Ok(_) => break,
                    Err(current) => { state = current; continue; }
                }
            }
            match word_call(&self.0, WAIT_WORD, [pid, NO_DEADLINE, 0, 0]) {
                Ok(()) | Err(EAGAIN | EINTR) => (),
                Err(errno) => return Err(errno),
            }
            state = self.0.load(Acquire);
        }

        let mut record = MaybeUninit::uninit();
        unsafe { pthread_cleanup::__dcpu_cleanup_push(record.as_mut_ptr(), retry, self.0.as_ptr().cast()) };
        initialize();
        unsafe { pthread_cleanup::__dcpu_cleanup_pop(0) };
        self.finish(DONE);
        Ok(())
    }
}

pub(crate) fn after_fork() {
    // The calling thread's initializer frames, unlike its siblings', survived.
    pthread_cleanup::for_each_argument(retry, |argument| {
        let once = unsafe { &*argument.cast::<Once>() };
        once.0.store(crate::getpid().expect("child PID"), Release);
    });
}

use super::*;
use crate::{
    protocol::{URING_BIND, URING_OP},
    sysmem::{Access, Collection, Constraints},
    transport,
    uio::{self, IoVec},
    EINVAL,
};
pub fn setup(entries: u32, params: &mut Params) -> Result<i32, u32> {
    if params.resv != [0; 3] {
        return Err(EINVAL);
    }
    let geometry = RingLayout::new(entries, params.cq_entries, params.flags)?;
    let layout = geometry.params(params.flags);
    let mut buffer = Collection::create(Constraints::bytes(geometry.bytes(), geometry.bytes()), 0)?;
    for (off, value) in [
        (8, layout.sq_entries - 1),
        (12, layout.sq_entries),
        (264, layout.cq_entries - 1),
        (268, layout.cq_entries),
    ] {
        buffer.write_range(0, off, &value.to_le_bytes())?;
    }
    let fd = buffer.open_buffer(Access::ReadWrite)?;
    if let Err(e) =
        transport::call_words([URING_BIND, fd as u32, layout.sq_entries, layout.cq_entries])
    {
        let _ = crate::close(fd);
        return Err(e);
    }
    *params = layout;
    Ok(fd)
}
unsafe fn io(s: &Sqe) -> Result<usize, u32> {
    if s.addr > u32::MAX as u64 {
        return Err(crate::EFAULT);
    }
    let v = IoVec {
        iov_base: s.addr as usize as *mut _,
        iov_len: s.len as usize,
    };
    if s.off != u64::MAX {
        unsafe { uio::positioned_raw(s.fd, &v, 1, s.off as i64, s.opcode == WRITE) }
    } else if s.opcode == WRITE {
        unsafe { uio::write_raw(s.fd, &v, 1) }
    } else {
        unsafe { uio::read_raw(s.fd, &v, 1) }
    }
}
struct Job {
    ring: i32,
    token: u32,
    sqe: Sqe,
}
struct JobSlot {
    owner: core::sync::atomic::AtomicU32,
    job: core::cell::UnsafeCell<core::mem::MaybeUninit<Job>>,
}
// A slot is exclusively claimed before initialization. Its worker releases it
// after copying its Job; a forked process can reuse its private copy.
unsafe impl Sync for JobSlot {}
static JOBS: [JobSlot; dcpu32_os_abi::MAX_TASKS] = [const {
    JobSlot {
        owner: core::sync::atomic::AtomicU32::new(0),
        job: core::cell::UnsafeCell::new(core::mem::MaybeUninit::uninit()),
    }
}; dcpu32_os_abi::MAX_TASKS];
fn complete(fd: i32, token: u32, res: i32) -> Result<(), u32> {
    transport::call_words([URING_OP | (1 << 16), fd as u32, token, res as u32]).map(|_| ())
}
unsafe extern "C" fn run_job(arg: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    let slot = &JOBS[arg as usize];
    let job = unsafe { (*slot.job.get()).assume_init_read() };
    slot.owner.store(0, core::sync::atomic::Ordering::Release);
    let res = transport::call_words([URING_OP | (6 << 16), job.ring as u32, job.token, 0])
        .and_then(|_| unsafe { io(&job.sqe) })
        .map_or_else(|e| -(e as i32), |n| n as i32);
    let _ = crate::close(job.sqe.fd);
    let _ = complete(job.ring, job.token, res);
    let _ = crate::close(job.ring);
    core::ptr::null_mut()
}
fn start_job(token: u32, sqe: Sqe) -> Result<(), u32> {
    use core::sync::atomic::Ordering;
    let pid = crate::getpid()?;
    let (index, slot) = JOBS
        .iter()
        .enumerate()
        .find(|(_, s)| {
            let old = s.owner.load(Ordering::Acquire);
            old != pid
                && s.owner
                    .compare_exchange(old, pid, Ordering::AcqRel, Ordering::Relaxed)
                    .is_ok()
        })
        .ok_or(crate::EAGAIN)?;
    let result = unsafe {
        (*slot.job.get()).write(Job {
            ring: sqe.pad2 as i32,
            token,
            sqe,
        });
        crate::pthread::create(run_job, index as *mut _, true).map(|_| ())
    };
    if result.is_err() {
        slot.owner.store(0, Ordering::Release)
    }
    result
}
/// Submitted read/write SQEs reference buffers in the calling address space.
/// The buffers must remain live until their completion is received.
pub unsafe fn enter(
    fd: i32,
    submit: u32,
    min: u32,
    flags: u32,
    mask: Option<u32>,
) -> Result<u32, u32> {
    if flags & !1 != 0 {
        return Err(EINVAL);
    }
    let mut done = 0;
    while done < submit {
        let mut s = Sqe::default();
        let reply = unsafe {
            transport::call_buffer_words(
                URING_OP | (7 << 16) | ((submit - done).min(BATCH_MAX) << 24),
                fd,
                (&mut s as *mut Sqe).cast(),
                64,
            )
        };
        let batch = match reply {
            Ok(w) => w[1],
            Err(_) if done > 0 => break,
            Err(e) => return Err(e),
        };
        let token = batch & 0x00ff_ffff;
        if token == 0 {
            break;
        }
        if token >= 2 {
            if let Err(e) = start_job(token - 2, s) {
                let _ = crate::close(s.fd);
                let completion = complete(s.pad2 as i32, token - 2, -(e as i32));
                let _ = crate::close(s.pad2 as i32);
                completion?;
            }
        }
        done += batch >> 24;
    }
    if flags & 1 != 0 || done == 0 {
        let request = [
            URING_OP | (2 << 16),
            fd as u32,
            if flags & 1 != 0 { min } else { 0 },
            0,
        ];
        let result = match mask {
            Some(m) => transport::masked_call_words(request, m),
            None => transport::call_words(request),
        };
        if let Err(e) = result {
            if done == 0 {
                return Err(e);
            }
        }
    }
    Ok(done)
}
pub fn probe(fd: i32, out: &mut [u8], entries: u32) -> Result<(), u32> {
    transport::call_words([URING_OP | (3 << 16), fd as u32, 0, 0])?;
    if entries > 256 || out.len() < 16 + entries as usize * 8 {
        return Err(EINVAL);
    }
    let n = entries.min(24) as usize;
    out[..16 + n * 8].fill(0);
    out[0] = WRITE;
    out[1] = n as u8;
    for i in 0..n {
        out[16 + i * 8] = i as u8;
        if OPS.contains(&(i as u8)) {
            out[18 + i * 8] = 1;
        }
    }
    Ok(())
}

pub fn register_files(fd: i32, files: &[i32]) -> Result<(), u32> {
    if files.is_empty() {
        return Err(EINVAL);
    }
    if files.len() > crate::descriptors::OPEN_MAX {
        return Err(crate::EMFILE);
    }
    // The guest ABI stores descriptors as native little-endian 32-bit words.
    let bytes = unsafe {
        core::slice::from_raw_parts(files.as_ptr().cast(), core::mem::size_of_val(files))
    };
    transport::call_read_buffer(URING_OP | (4 << 16), fd as u32, bytes).map(|_| ())
}
pub fn unregister_files(fd: i32) -> Result<(), u32> {
    transport::call_words([URING_OP | (5 << 16), fd as u32, 0, 0]).map(|_| ())
}

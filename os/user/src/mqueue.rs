//! Rust access to POSIX named message queues.
pub use crate::named_message_queue::{Event as NotifyEvent, Limits, MESSAGE_BYTES_MAX, PRIORITY_MAX};
use core::{ffi::c_void, ptr, sync::atomic::{compiler_fence, AtomicU32, Ordering}};
use crate::{
    client::restart_deferred, ffi::PthreadAttr, protocol::*,
    signal::{sigprocmask, SigSet, SigValue, SIG_SETMASK},
    time::{to_micros, Timespec},
    transport::{call, call_buffer, call_exchange_buffer, call_read_buffer, invoke, word_call},
    EAGAIN, EBADF, EINTR, EINVAL, EIO, EMSGSIZE, ENAMETOOLONG,
};
use dcpu32_os_abi::{sync::{RELEASE_WORD, WAIT_WORD}, IO_BUFFER_MAX};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MqAttr {
    pub mq_flags: i32,
    pub mq_maxmsg: i32,
    pub mq_msgsize: i32,
    pub mq_curmsgs: i32,
}

pub fn mq_open(name: &[u8], flags: u32, mode: u32, limits: Option<Limits>) -> Result<i32, u32> {
    let limits = limits.unwrap_or(Limits::DEFAULT);
    let mut buffer = [0; MQ_OPEN_HEADER + crate::tmpfs::NAME_BYTES + 1];
    if name.len() > buffer.len() - MQ_OPEN_HEADER {
        return Err(ENAMETOOLONG);
    }
    buffer[..4].copy_from_slice(&mode.to_le_bytes());
    buffer[4..8].copy_from_slice(&(limits.messages as u32).to_le_bytes());
    buffer[8..12].copy_from_slice(&(limits.message_bytes as u32).to_le_bytes());
    let length = MQ_OPEN_HEADER + name.len();
    buffer[MQ_OPEN_HEADER..length].copy_from_slice(name);
    call_read_buffer(MQ_OPEN, flags, &buffer[..length]).map(|fd| fd as i32)
}

pub fn mq_unlink(name: &[u8]) -> Result<(), u32> {
    if name.is_empty() {
        return Err(EINVAL);
    }
    call_read_buffer(MQ_UNLINK, 0, name).map(|_| ())
}

pub fn mq_close(fd: i32) -> Result<(), u32> {
    call([MQ_CLOSE, fd as u32, 0, 0]).map(|_| ())
}

pub fn mq_notify(fd: i32, event: Option<NotifyEvent>) -> Result<(), u32> {
    let (number, value) = match event {
        None => (MQ_NOTIFY_REMOVE, 0),
        Some(NotifyEvent::None) => (0, 0),
        Some(NotifyEvent::Signal { number, value }) => {
            dcpu32_os_abi::signal::signal_bit(number).ok_or(EINVAL)?;
            (number as u32, value)
        }
    };
    call([MQ_NOTIFY, fd as u32, number, value]).map(|_| ())
}

struct ThreadStart {
    fd: i32,
    function: extern "C" fn(SigValue),
    value: SigValue,
    mask: SigSet,
    pending: AtomicU32,
    error: AtomicU32,
}

/// Deliver one queue notification on a new detached thread.
///
/// # Safety
/// The callback, data it references, and any caller-provided stack have to
/// remain valid until delivery or until the notification thread has exited.
pub unsafe fn mq_notify_thread(
    fd: i32, function: extern "C" fn(SigValue), value: SigValue, attr: PthreadAttr,
) -> Result<(), u32> {
    let attributes = attr.for_notification()?;
    // Keep signal handlers out of both threads until the worker has copied
    // the request and acknowledged its registration.
    let mask = sigprocmask(SIG_SETMASK, Some(u32::MAX))?;
    let request = ThreadStart {
        fd, function, value, mask, pending: AtomicU32::new(1), error: AtomicU32::new(0),
    };
    let result = unsafe { attributes.spawn(notify_thread, ptr::from_ref(&request).cast_mut().cast()) }
        .and_then(|_| {
            while request.pending.load(Ordering::Acquire) != 0 {
                match word_call(&request.pending, WAIT_WORD, [1, 0, 0, 0]) {
                    Ok(()) | Err(EAGAIN | EINTR) => (),
                    Err(error) => panic!("wait for queue registration: {error}"),
                }
            }
            match request.error.load(Ordering::Relaxed) {
                0 => Ok(()),
                error => Err(error),
            }
        });
    sigprocmask(SIG_SETMASK, Some(mask))?;
    result
}

unsafe extern "C" fn notify_thread(argument: *mut c_void) -> *mut c_void {
    let request = unsafe { &*argument.cast::<ThreadStart>() };
    let (fd, function, value, mask) = (request.fd, request.function, request.value, request.mask);
    let status = call([MQ_NOTIFY, fd as u32, MQ_NOTIFY_THREAD, 0]);
    request.error.store(status.as_ref().err().copied().unwrap_or(0), Ordering::Relaxed);
    compiler_fence(Ordering::Release);
    // The registering thread can release its stack after this trap.
    let pending = request.pending.as_ptr() as u32;
    assert_eq!(invoke(RELEASE_WORD, pending, [1, 0, 0, 0]).status, 0);
    if status.is_ok() {
        let delivered = restart_deferred(|| call([MQ_NOTIFY, 0, MQ_NOTIFY_WAIT, 0]));
        if delivered == Ok(1) && sigprocmask(SIG_SETMASK, Some(mask)).is_ok() {
            function(value);
        }
    }
    ptr::null_mut()
}

pub fn mq_getattr(fd: i32) -> Result<MqAttr, u32> {
    let mut bytes = [0; MQ_ATTR_BYTES];
    let length = unsafe { call_buffer(MQ_GETATTR, fd, bytes.as_mut_ptr(), bytes.len())? };
    if length != bytes.len() { return Err(EIO); }
    Ok(decode(bytes))
}

pub fn mq_setattr(fd: i32, flags: i32) -> Result<MqAttr, u32> {
    let mut bytes = [0; MQ_ATTR_BYTES];
    bytes[..4].copy_from_slice(&fd.to_le_bytes());
    bytes[4..8].copy_from_slice(&flags.to_le_bytes());
    let length = call_exchange_buffer(MQ_SETATTR, &mut bytes, MQ_ATTR_BYTES)?;
    if length != bytes.len() { return Err(EIO); }
    Ok(decode(bytes))
}

pub fn mq_send(fd: i32, data: &[u8], priority: u32) -> Result<(), u32> {
    send(fd, data, priority, None)
}

pub fn mq_timedsend(fd: i32, data: &[u8], priority: u32, deadline: Timespec) -> Result<(), u32> {
    send(fd, data, priority, Some(deadline))
}

pub(crate) fn send(fd: i32, data: &[u8], priority: u32, deadline: Option<Timespec>) -> Result<(), u32> {
    crate::pthread::cancellation::pthread_testcancel();
    if data.len() > MESSAGE_BYTES_MAX { return Err(EMSGSIZE); }
    let mut buffer = [0; IO_BUFFER_MAX];
    let start = encode_transfer(&mut buffer, fd, priority, deadline)?;
    let length = start + data.len();
    buffer[start..length].copy_from_slice(data);
    let op = if deadline.is_some() { MQ_TIMEDSEND } else { MQ_SEND };
    restart_deferred(|| call_exchange_buffer(op | CANCELLABLE_IO, &mut buffer[..length], length)).map(|_| ())
}

pub fn mq_receive(fd: i32, output: &mut [u8]) -> Result<(u32, usize), u32> {
    receive(fd, output.len(), None, |_, data| output[..data.len()].copy_from_slice(data))
}

pub fn mq_timedreceive(fd: i32, output: &mut [u8], deadline: Timespec) -> Result<(u32, usize), u32> {
    receive(fd, output.len(), Some(deadline), |_, data| output[..data.len()].copy_from_slice(data))
}

pub(crate) fn receive(
    fd: i32, capacity: usize, deadline: Option<Timespec>, deliver: impl FnOnce(u32, &[u8]),
) -> Result<(u32, usize), u32> {
    crate::pthread::cancellation::pthread_testcancel();
    let capacity = capacity.min(MESSAGE_BYTES_MAX);
    let mut buffer = [0; IO_BUFFER_MAX];
    let header = encode_transfer(&mut buffer, fd, capacity as u32, deadline)?;
    let length = (4 + capacity).max(header);
    let op = if deadline.is_some() { MQ_TIMEDRECEIVE } else { MQ_RECEIVE };
    let count = restart_deferred(|| call_exchange_buffer(op | CANCELLABLE_IO, &mut buffer[..length], header))?;
    if count > capacity { return Err(EIO); }
    let priority = u32::from_le_bytes(buffer[..4].try_into().unwrap());
    deliver(priority, &buffer[4..4 + count]);
    Ok((priority, count))
}

fn encode_transfer(buffer: &mut [u8], fd: i32, value: u32, deadline: Option<Timespec>) -> Result<usize, u32> {
    let Some(deadline) = deadline else {
        buffer[..4].copy_from_slice(&fd.to_le_bytes());
        buffer[4..8].copy_from_slice(&value.to_le_bytes());
        return Ok(8);
    };
    let fd = u16::try_from(fd).map_err(|_| EBADF)?;
    let value = u16::try_from(value).map_err(|_| EINVAL)?;
    buffer[..2].copy_from_slice(&fd.to_le_bytes());
    buffer[2..4].copy_from_slice(&value.to_le_bytes());
    let micros = if !(0..1_000_000_000).contains(&deadline.tv_nsec) {
        MQ_INVALID_DEADLINE
    } else {
        let adjusted = Timespec::new(deadline.tv_sec.max(0), if deadline.tv_sec < 0 { 0 } else { deadline.tv_nsec });
        to_micros(adjusted, true).unwrap_or(MQ_INVALID_DEADLINE - 1).min(MQ_INVALID_DEADLINE - 1)
    };
    buffer[4..MQ_TIMED_HEADER].copy_from_slice(&micros.to_le_bytes());
    Ok(MQ_TIMED_HEADER)
}

fn decode(bytes: [u8; MQ_ATTR_BYTES]) -> MqAttr {
    let [mq_flags, mq_maxmsg, mq_msgsize, mq_curmsgs] = core::array::from_fn(|i|
        i32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap()));
    MqAttr { mq_flags, mq_maxmsg, mq_msgsize, mq_curmsgs }
}

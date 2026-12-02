//! Rust access to POSIX named message queues.
pub use crate::named_message_queue::{Limits, MESSAGE_BYTES_MAX, PRIORITY_MAX};
use crate::{
    client::restart_deferred, protocol::*,
    transport::{call, call_buffer, call_exchange_buffer, call_read_buffer},
    EINVAL, EIO, EMSGSIZE, ENAMETOOLONG,
};
use dcpu32_os_abi::IO_BUFFER_MAX;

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
    if data.len() > MESSAGE_BYTES_MAX { return Err(EMSGSIZE); }
    let mut buffer = [0; IO_BUFFER_MAX];
    buffer[..4].copy_from_slice(&fd.to_le_bytes());
    buffer[4..8].copy_from_slice(&priority.to_le_bytes());
    let length = 8 + data.len();
    buffer[8..length].copy_from_slice(data);
    restart_deferred(|| call_exchange_buffer(MQ_SEND, &mut buffer[..length], length)).map(|_| ())
}

pub fn mq_receive(fd: i32, output: &mut [u8]) -> Result<(u32, usize), u32> {
    receive(fd, output.len(), |_, data| output[..data.len()].copy_from_slice(data))
}

pub(crate) fn receive(
    fd: i32, capacity: usize, deliver: impl FnOnce(u32, &[u8]),
) -> Result<(u32, usize), u32> {
    let capacity = capacity.min(MESSAGE_BYTES_MAX);
    let mut buffer = [0; IO_BUFFER_MAX];
    buffer[..4].copy_from_slice(&fd.to_le_bytes());
    buffer[4..8].copy_from_slice(&(capacity as u32).to_le_bytes());
    let length = (4 + capacity).max(8);
    let count = restart_deferred(|| call_exchange_buffer(MQ_RECEIVE, &mut buffer[..length], 8))?;
    if count > capacity { return Err(EIO); }
    let priority = u32::from_le_bytes(buffer[..4].try_into().unwrap());
    deliver(priority, &buffer[4..4 + count]);
    Ok((priority, count))
}

fn decode(bytes: [u8; MQ_ATTR_BYTES]) -> MqAttr {
    let [mq_flags, mq_maxmsg, mq_msgsize, mq_curmsgs] = core::array::from_fn(|i|
        i32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap()));
    MqAttr { mq_flags, mq_maxmsg, mq_msgsize, mq_curmsgs }
}

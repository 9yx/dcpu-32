//! Output port for IPv4 TCP socket descriptions owned by the POSIX service.
use core::net::SocketAddrV4;

use crate::{
    pipe::End, protocol::*, socket::{MSG_NOSIGNAL, MSG_PEEK},
    EINVAL, EOPNOTSUPP,
};
use dcpu32_os_abi::IO_BUFFER_MAX;

// Leave space for the 9P header and fid, offset, and count within the negotiated 1536-byte frame.
pub(crate) const STREAM_BYTES: usize = 1024;

#[derive(Clone, Copy)]
pub(super) enum StreamRequest {
    Receive { count: usize, inline: bool, peek: bool },
    Send { count: usize, inline: bool, no_signal: bool },
}

impl StreamRequest {
    pub(super) fn handles(op: u32) -> bool {
        matches!(op, READ | WRITE | READ_BUFFER | WRITE_FILE_BUFFER | READ_VECTOR | WRITE_VECTOR | SOCKET_RECV | SOCKET_SEND)
    }

    pub(super) fn parse([header, _, _, length]: Message) -> Result<(Self, bool), u32> {
        let op = header & 0xffff;
        let flags = (header >> 16) as i32;
        let mut dont_wait = false;
        let mut peek = false;
        let mut no_signal = false;
        let inline = matches!(op, READ | WRITE);
        let count = if inline {
            let count = flags as usize;
            if count > INLINE {
                return Err(EINVAL);
            }
            count
        } else {
            let allowed = match op {
                SOCKET_RECV => MSG_PEEK | SOCKET_DONTWAIT,
                SOCKET_SEND => MSG_NOSIGNAL | SOCKET_DONTWAIT | SOCKET_SEND_CAPPED,
                WRITE_FILE_BUFFER => SOCKET_SEND_CAPPED,
                _ => 0,
            };
            if flags & !allowed != 0 {
                return Err(EOPNOTSUPP);
            }
            dont_wait = flags & SOCKET_DONTWAIT != 0;
            peek = flags & MSG_PEEK != 0;
            no_signal = flags & MSG_NOSIGNAL != 0;
            let count = length as usize;
            if count > IO_BUFFER_MAX && !matches!(op, READ_VECTOR | WRITE_VECTOR) {
                return Err(EINVAL);
            }
            count.min(STREAM_BYTES)
        };
        let request = if matches!(op, WRITE | WRITE_FILE_BUFFER | WRITE_VECTOR | SOCKET_SEND) {
            Self::Send { count, inline, no_signal }
        } else {
            Self::Receive { count, inline, peek }
        };
        Ok((request, dont_wait))
    }

    pub(super) fn end(self) -> End {
        match self {
            Self::Receive { .. } => End::Read,
            Self::Send { .. } => End::Write,
        }
    }

    pub(super) fn execute(
        self, network: &mut dyn NetworkPort, handle: u8, staged: &[u8],
        mut copy: impl FnMut(&[u8]) -> Result<(), u32>,
    ) -> Message {
        match self {
            Self::Receive { count: 0, .. } | Self::Send { count: 0, .. } => [0; 4],
            Self::Receive { count, inline, peek } => {
                let mut bytes = [0; INLINE];
                let result = network.receive(handle, count, peek, &mut |data| {
                    if inline {
                        bytes[..data.len()].copy_from_slice(data);
                        Ok(())
                    } else {
                        copy(data)
                    }
                });
                match result {
                    Ok(count) => super::read_reply(count as u32, bytes),
                    Err(errno) => [errno, 0, 0, 0],
                }
            }
            Self::Send { count, no_signal, .. } => match network.send(handle, &staged[..count]) {
                Ok(count) => [0, count as u32, 0, 0],
                Err(errno) => [errno, 0, if no_signal { NO_SIGPIPE } else { 0 }, 0],
            },
        }
    }
}

pub trait NetworkPort {
    /// Returns a handle in the range 0..32 until the last descriptor releases it.
    fn open(&mut self) -> Result<u8, u32>;
    fn close(&mut self, handle: u8);
    fn accept(
        &mut self, listener: u8, deliver_peer: &mut dyn FnMut(SocketAddrV4) -> Result<(), u32>,
    ) -> Result<u8, u32>;
    fn receive(
        &mut self, handle: u8, count: usize, peek: bool,
        deliver: &mut dyn FnMut(&[u8]) -> Result<(), u32>,
    ) -> Result<usize, u32>;
    fn send(&mut self, handle: u8, bytes: &[u8]) -> Result<usize, u32>;
    fn connect(&mut self, handle: u8, address: SocketAddrV4) -> Result<(), u32>;
    fn connect_status(&mut self, handle: u8) -> Result<u32, u32>;
    fn socket_error(&mut self, handle: u8) -> Result<u32, u32>;
    fn events(&mut self, handle: u8) -> Result<i16, u32>;
    fn shutdown(&mut self, handle: u8, receive: bool, send: bool) -> Result<(), u32>;
    fn bind(&mut self, handle: u8, address: SocketAddrV4) -> Result<(), u32>;
    fn listen(&mut self, handle: u8, backlog: i32) -> Result<(), u32>;
    fn endpoint(&mut self, handle: u8, peer: bool) -> Result<SocketAddrV4, u32>;
}

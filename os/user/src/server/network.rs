//! Output port for IPv4 TCP socket descriptions owned by the POSIX service.
use core::net::SocketAddrV4;

pub trait NetworkPort {
    /// Returns a handle in the range 0..32 until the last descriptor releases it.
    fn open(&mut self) -> Result<u8, u32>;
    fn close(&mut self, handle: u8);
    fn accept(
        &mut self, listener: u8, deliver_peer: &mut dyn FnMut(SocketAddrV4) -> Result<(), u32>,
    ) -> Result<u8, u32>;
    fn bind(&mut self, handle: u8, address: SocketAddrV4) -> Result<(), u32>;
    fn listen(&mut self, handle: u8, backlog: i32) -> Result<(), u32>;
    fn endpoint(&mut self, handle: u8, peer: bool) -> Result<SocketAddrV4, u32>;
}

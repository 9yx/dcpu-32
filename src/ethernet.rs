//! Host transport for the virtual Ethernet port, one frame per UDP datagram.

use dcpu32::board::{Board, ETHERNET_FRAME_MAX};
use std::io::{self, ErrorKind};
use std::net::{SocketAddr, UdpSocket};

pub struct Link(UdpSocket);

impl Link {
    pub fn bind(local: SocketAddr, peer: SocketAddr) -> io::Result<Self> {
        let socket = UdpSocket::bind(local)?;
        socket.connect(peer)?;
        socket.set_nonblocking(true)?;
        Ok(Self(socket))
    }

    pub fn receive(&self, board: &mut Board) -> io::Result<()> {
        if !board.ethernet_can_receive() {
            return Ok(());
        }
        // A truncated oversized datagram still exceeds the frame limit.
        let mut frame = [0; ETHERNET_FRAME_MAX + 1];
        match self.0.recv(&mut frame) {
            Ok(length) => {
                board.receive_ethernet(&frame[..length]);
                Ok(())
            }
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted | ErrorKind::ConnectionRefused) => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub fn transmit(&self, board: &mut Board) -> io::Result<()> {
        let Some(frame) = board.ethernet_transmit() else { return Ok(()); };
        match self.0.send(frame) {
            Ok(length) if length == frame.len() => board.complete_ethernet_transmit(),
            Ok(_) => return Err(io::Error::new(ErrorKind::WriteZero, "partial Ethernet datagram")),
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => (),
            Err(error) if error.kind() == ErrorKind::ConnectionRefused => board.complete_ethernet_transmit(),
            Err(error) => return Err(error),
        }
        Ok(())
    }
}

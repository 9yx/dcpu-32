//! 9P exchange adapter for the guest TCP network service.

use core::{
    fmt::{self, Write},
    net::{Ipv4Addr, SocketAddrV4},
};

use super::{Client, Fid, Opened, Walk};
use crate::{server::NetworkPort, EBADF, ENODEV, ENOENT, ENFILE, EIO, O_RDONLY, O_RDWR};

type Exchange = fn(&mut [u8], usize) -> Result<usize, u32>;

#[derive(Clone, Copy)]
struct Connection {
    control: Opened,
    name: [u8; 11],
    name_length: usize,
}

impl Connection {
    fn name(&self) -> &[u8] {
        &self.name[..self.name_length]
    }
}

pub struct NetworkMount<'a> {
    client: Client<'a, Exchange>,
    root: Option<Fid>,
    connections: [Option<Connection>; 4],
}

impl<'a> NetworkMount<'a> {
    pub const fn new(frame: &'a mut [u8], exchange: Exchange) -> Self {
        Self { client: Client::new(frame, exchange), root: None, connections: [None; 4] }
    }

    fn open_file(&mut self, path: &[&[u8]], flags: u32) -> Result<Opened, u32> {
        let root = match self.root {
            Some(root) => root,
            None => {
                self.client.negotiate().map_err(|error| {
                    if error == ENODEV { crate::EAFNOSUPPORT } else { error }
                })?;
                let (root, _) = self.client.attach(0, b"root", b"")?;
                self.root = Some(root);
                root
            }
        };
        let Walk::Complete { fid, .. } = self.client.walk(root, path)? else {
            return Err(ENOENT);
        };
        let result = self.client.open(fid, flags);
        if result.is_err() {
            let _ = self.client.clunk(fid);
        }
        result
    }

    fn connection(&self, handle: u8) -> Result<Connection, u32> {
        self.connections.get(handle as usize).copied().flatten().ok_or(EBADF)
    }

    fn control(&mut self, handle: u8, command: fmt::Arguments<'_>) -> Result<(), u32> {
        let file = self.connection(handle)?.control;
        let mut line = Command { buffer: [0; 48], length: 0 };
        line.write_fmt(command).map_err(|_| EIO)?;
        let bytes = &line.buffer[..line.length];
        if self.client.write(file, 0, bytes)? == bytes.len() { Ok(()) } else { Err(EIO) }
    }
}

impl NetworkPort for NetworkMount<'_> {
    fn open(&mut self) -> Result<u8, u32> {
        let slot = self.connections.iter().position(Option::is_none).ok_or(ENFILE)?;
        let control = self.open_file(&[b"tcp", b"clone"], O_RDWR)?;
        let mut name = [0; 11];
        let result = self.client.read(control, 0, &mut name).and_then(|length| {
            let id = name.get(..length).and_then(|bytes| bytes.strip_suffix(b"\n")).ok_or(EIO)?;
            if id.is_empty() || id[0] == b'0' || !id.iter().all(u8::is_ascii_digit) {
                return Err(EIO);
            }
            Ok(id.len())
        });
        match result {
            Ok(name_length) => {
                self.connections[slot] = Some(Connection { control, name, name_length });
                Ok(slot as u8)
            }
            Err(error) => {
                let _ = self.client.clunk(control.fid);
                Err(error)
            }
        }
    }

    fn close(&mut self, handle: u8) {
        if let Some(connection) = self.connections[handle as usize].take() {
            let _ = self.client.clunk(connection.control.fid);
        }
    }

    fn bind(&mut self, handle: u8, address: SocketAddrV4) -> Result<(), u32> {
        self.control(handle, format_args!("bind {}!{}", address.ip(), address.port()))
    }

    fn listen(&mut self, handle: u8, backlog: i32) -> Result<(), u32> {
        let mut local = self.endpoint(handle, false)?;
        if local.port() == 0 {
            self.bind(handle, local)?;
            local = self.endpoint(handle, false)?;
        }
        self.control(handle, format_args!("listen {} {}", local.port(), backlog.max(0)))
    }

    fn endpoint(&mut self, handle: u8, peer: bool) -> Result<SocketAddrV4, u32> {
        let connection = self.connection(handle)?;
        let name = if peer { b"remote".as_slice() } else { b"local" };
        let file = self.open_file(&[b"tcp", connection.name(), name], O_RDONLY)?;
        let mut bytes = [0; 6];
        let result = self.client.read(file, 0, &mut bytes);
        let release = self.client.clunk(file.fid);
        if result? != bytes.len() {
            return Err(EIO);
        }
        release?;
        Ok(SocketAddrV4::new(
            Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]),
            u16::from_be_bytes([bytes[4], bytes[5]]),
        ))
    }
}

struct Command {
    buffer: [u8; 48],
    length: usize,
}

impl Write for Command {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let end = self.length + text.len();
        self.buffer.get_mut(self.length..end).ok_or(fmt::Error)?.copy_from_slice(text.as_bytes());
        self.length = end;
        Ok(())
    }
}

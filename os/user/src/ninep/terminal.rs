//! Local 9P connection for streams that use the system's UART terminal.

use super::{
    client::ClientState, devices::DeviceNode, server::FileIo, wire::{EPROTO, TREAD, WRITE_HEADER},
    Client, Fid, Opened, Session, StandardDevices, Walk,
};
use crate::{terminal::TerminalDevice, ENXIO, EINVAL};
use dcpu32_os_abi::IO_BUFFER_MAX;

// This connection stays in one process. One frame can carry a full grant.
const FRAME_BYTES: usize = IO_BUFFER_MAX + WRITE_HEADER;
type Exchange<'a> = &'a mut dyn FnMut(&mut [u8], usize) -> Result<usize, u32>;

enum Stream<'a> {
    Idle,
    Read(&'a [u8]),
    Write(&'a mut dyn FnMut(&[u8])),
}

pub struct TerminalConnection {
    request: [u8; FRAME_BYTES],
    reply: [u8; FRAME_BYTES],
    client: ClientState,
    server: Session<StandardDevices>,
    root: Option<Fid>,
}

impl TerminalConnection {
    pub const fn new() -> Self {
        Self {
            request: [0; FRAME_BYTES],
            reply: [0; FRAME_BYTES],
            client: ClientState::NEW,
            server: Session::with_device_capacity(StandardDevices::EMPTY, FRAME_BYTES as u32),
            root: None,
        }
    }

    fn exchange<T>(
        &mut self, mut stream: Stream<'_>,
        call: impl FnOnce(&mut Client<'_, Exchange<'_>>) -> Result<T, u32>,
    ) -> Result<T, u32> {
        let server = &mut self.server;
        let reply = &mut self.reply;
        let mut exchange = |request: &mut [u8], size| {
            let used = server.handle_with_io(&request[..size], reply, 0, |_, node, operation| {
                if !matches!(node, DeviceNode::Tty | DeviceNode::Console) {
                    return Err(ENXIO);
                }
                match (&mut stream, operation) {
                    (Stream::Read(input), FileIo::Read(_, output)) => {
                        let count = input.len().min(output.len());
                        output[..count].copy_from_slice(&input[..count]);
                        Ok(count)
                    }
                    (Stream::Write(emit), FileIo::Write(_, input)) => {
                        emit(input);
                        Ok(input.len())
                    }
                    _ => Err(ENXIO),
                }
            }).map_err(|_| EINVAL)?;
            request[..used].copy_from_slice(&reply[..used]);
            Ok(used)
        };
        let mut client = Client::with_state(&mut self.request, &mut exchange as Exchange<'_>, self.client);
        let result = call(&mut client);
        self.client = client.state();
        result
    }

    pub(super) fn open(
        &mut self, device: TerminalDevice, expected_qid: u64, flags: u32,
    ) -> Result<Opened, u32> {
        let device = DeviceNode::terminal(device);
        let root = if let Some(root) = self.root {
            root
        } else {
            let root = self.exchange(Stream::Idle, |client| {
                client.negotiate()?;
                client.attach(0, b"root", b"").map(|(fid, _)| fid)
            })?;
            self.root = Some(root);
            root
        };
        self.exchange(Stream::Idle, |client| {
            let Walk::Complete { fid, .. } = client.walk(root, &[device.name()])? else {
                return Err(EPROTO);
            };
            let result = client.open(fid, flags).and_then(|file| {
                if file.qid.path == expected_qid { Ok(file) } else { Err(EPROTO) }
            });
            if result.is_err() {
                let _ = client.clunk(fid);
            }
            result
        })
    }

    pub(super) fn read(
        &mut self, file: Opened, count: usize, ready: &[u8],
        deliver: &mut dyn FnMut(&[u8]) -> Result<(), u32>,
    ) -> Result<usize, u32> {
        self.exchange(Stream::Read(ready), |client| {
            let bytes = client.read_packet(TREAD, file, 0, count)?;
            deliver(bytes)?;
            Ok(bytes.len())
        })
    }

    pub(super) fn write(
        &mut self, file: Opened, input: &[u8], emit: &mut dyn FnMut(&[u8]),
    ) -> Result<usize, u32> {
        self.exchange(Stream::Write(emit), |client| client.write(file, 0, input))
    }

    pub(super) fn close(&mut self, fid: Fid) {
        let _ = self.exchange(Stream::Idle, |client| client.clunk(fid));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EACCES, EBADF, EIO, O_RDONLY, O_RDWR, O_WRONLY};

    #[test]
    fn terminal_transfers_use_the_open_fid_and_propagate_copy_errors() {
        let mut connection = TerminalConnection::new();
        let qid = DeviceNode::Tty.qid().path;
        let tty = TerminalDevice::Controlling;
        assert_eq!(connection.open(tty, qid + 1, O_RDWR), Err(EPROTO));
        let input = connection.open(tty, qid, O_RDONLY).unwrap();
        assert_eq!(connection.write(input, b"x", &mut |_| panic!()), Err(EBADF));
        assert_eq!(connection.read(input, 8, b"abc", &mut |_| Err(EIO)), Err(EIO));
        assert_eq!(connection.read(input, 8, b"abc", &mut |bytes| {
            assert_eq!(bytes, b"abc");
            Ok(())
        }), Ok(3));
        connection.close(input.fid);
        assert_eq!(connection.read(input, 8, b"abc", &mut |_| panic!()), Err(EBADF));

        let output = connection.open(tty, qid, O_RDWR).unwrap();
        let data = [0x5a; IO_BUFFER_MAX];
        assert_eq!(connection.write(output, &data, &mut |bytes| assert_eq!(bytes, data)), Ok(data.len()));
        assert_eq!(connection.read(output, 8, b"", &mut |bytes| {
            assert!(bytes.is_empty());
            Ok(())
        }), Ok(0));
        let console = TerminalDevice::SystemConsole;
        let qid = DeviceNode::Console.qid().path;
        assert_eq!(connection.open(console, qid, O_RDONLY), Err(EACCES));
        let output = connection.open(console, qid, O_WRONLY).unwrap();
        assert_eq!(connection.read(output, 8, b"abc", &mut |_| panic!()), Err(EBADF));
        assert_eq!(connection.write(output, b"system", &mut |bytes| assert_eq!(bytes, b"system")), Ok(6));
    }
}

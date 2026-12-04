#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use core::{cell::Cell, ffi::{c_int, c_void}};
    use dcpu32_net::{ethernet::PioEthernet, ninep::{TcpExport, BUFFER_BYTES, SESSIONS}};
    use dcpu32_user::{
        ninep::{Client, Fid, Session, Walk}, stat::Timespec,
        time::{clock_gettime, nanosleep, CLOCK_MONOTONIC}, write, EAGAIN, EIO, EPERM, O_RDONLY, O_RDWR,
    };
    use smoltcp::iface::{Config, Interface, SocketStorage};
    use smoltcp::time::Instant;
    use smoltcp::wire::{EthernetAddress, IpCidr, Ipv4Address};

    dcpu32_user::entry!(run);

    static mut RX: [[u8; BUFFER_BYTES]; SESSIONS] = [[0; BUFFER_BYTES]; SESSIONS];
    static mut TX: [[u8; BUFFER_BYTES]; SESSIONS] = [[0; BUFFER_BYTES]; SESSIONS];

    unsafe extern "C" {
        fn getentropy(buffer: *mut c_void, length: usize) -> c_int;
    }

    fn port_entropy() -> Result<u16, u32> {
        let mut bytes = [0; 2];
        if unsafe { getentropy(bytes.as_mut_ptr().cast(), bytes.len()) } != 0 {
            return Err(EIO);
        }
        Ok(u16::from_ne_bytes(bytes))
    }

    fn now() -> Instant {
        let time = clock_gettime(CLOCK_MONOTONIC).unwrap();
        Instant::from_micros(time.tv_sec * 1_000_000 + i64::from(time.tv_nsec) / 1000)
    }

    fn wait() {
        nanosleep(Timespec::new(0, 1_000_000), None).unwrap();
    }

    fn walked(walk: Result<Walk, u32>) -> Fid {
        let Walk::Complete { fid, .. } = walk.unwrap() else { panic!("partial 9P walk"); };
        fid
    }

    fn run() -> i32 {
        let mut seed = [0; 8];
        if unsafe { getentropy(seed.as_mut_ptr().cast(), seed.len()) } != 0 {
            return 1;
        }
        let mut config = Config::new(EthernetAddress([2, 0, 0, 0, 0, 2]).into());
        config.random_seed = u64::from_ne_bytes(seed);
        // os-image --network grants this process the exclusive PIO page.
        let mut device = unsafe { PioEthernet::new() };
        let mut iface = Interface::new(config, &mut device, now());
        iface.update_ip_addrs(|addresses| {
            addresses.push(IpCidr::new(Ipv4Address::new(10, 77, 0, 2).into(), 24)).unwrap();
        });

        // This single-threaded task owns the socket storage and the Ethernet page.
        let rx = unsafe { &mut *core::ptr::addr_of_mut!(RX) };
        let tx = unsafe { &mut *core::ptr::addr_of_mut!(TX) };
        let mut storage = [SocketStorage::EMPTY; SESSIONS];
        let export = TcpExport::new(iface, device, &mut storage, rx, tx, port_entropy);
        let mut session = Session::new(export, 1536);
        let mut frame = [0; 1536];
        let mut response = [0; 1536];
        let owner = Cell::new(1);
        let mut client = Client::new(&mut frame, |wire: &mut [u8], request| {
            session.tree_mut().poll(now());
            let count = session.handle_for_process(&wire[..request], &mut response, owner.get())
                .map_err(|_| EIO)?;
            wire[..count].copy_from_slice(&response[..count]);
            Ok(count)
        });
        client.negotiate().unwrap();
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let clone = walked(client.walk(root, &[b"tcp", b"clone"]));
        let control = client.open(clone, O_RDWR).unwrap();
        let mut number = [0; 11];
        let length = client.read(control, 0, &mut number).unwrap();
        let id = number[..length].strip_suffix(b"\n").unwrap();
        let bind = b"bind 0.0.0.0!8080";
        assert_eq!(client.write(control, 0, bind).unwrap(), bind.len());
        let command = b"listen 8080 2";
        assert_eq!(client.write(control, 0, command).unwrap(), command.len());
        let accept = walked(client.walk(root, &[b"tcp", id, b"accept"]));
        owner.set(2);
        assert_eq!(client.open(accept, O_RDWR), Err(EPERM));
        owner.set(1);
        client.clunk(accept).unwrap();

        // Keep both accepted connections live before servicing either stream.
        let mut connections = [None; 2];
        for connection in &mut connections {
            let accept = walked(client.walk(root, &[b"tcp", id, b"accept"]));
            let stream = loop {
                match client.open(accept, O_RDWR) {
                    Err(EAGAIN) => wait(),
                    result => break result.unwrap(),
                }
            };
            let mut number = [0; 11];
            let length = client.read(stream, 0, &mut number).unwrap();
            *connection = Some((stream, number, length));
        }

        client.clunk(control.fid).unwrap();
        assert!(matches!(client.walk(root, &[b"tcp", id]), Ok(Walk::Partial { count: 1 })));

        for (index, (stream, number, length)) in connections.map(Option::unwrap).into_iter().enumerate() {
            let accepted = number[..length].strip_suffix(b"\n").unwrap();
            assert_ne!(id, accepted);
            for (name, expected) in [
                (b"local".as_slice(), [10, 77, 0, 2, 0x1f, 0x90]),
                (b"remote".as_slice(), [10, 77, 0, 1, 0x7d, index as u8]),
            ] {
                let address = walked(client.walk(root, &[b"tcp", accepted, name]));
                let address = client.open(address, O_RDONLY).unwrap();
                let mut bytes = [0; 6];
                assert_eq!(client.read(address, 0, &mut bytes), Ok(bytes.len()));
                assert_eq!(bytes, expected);
                client.clunk(address.fid).unwrap();
            }
            let data = walked(client.walk(root, &[b"tcp", accepted, b"data"]));
            owner.set(2);
            assert_eq!(client.open(data, O_RDWR), Err(EPERM));
            owner.set(1);
            let data = client.open(data, O_RDWR).unwrap();
            let status = walked(client.walk(root, &[b"tcp", accepted, b"status"]));
            let status = client.open(status, O_RDONLY).unwrap();

            let mut buffer = [0; 1024];
            let mut handshake_byte = true;
            loop {
                match client.read(data, 0, &mut buffer) {
                    Err(EAGAIN) => wait(),
                    Ok(0) => break,
                    Ok(count) => {
                        let mut remaining = &buffer[..count];
                        if handshake_byte {
                            assert_eq!(remaining[0], 0);
                            remaining = &remaining[1..];
                            handshake_byte = false;
                        }
                        while !remaining.is_empty() {
                            match client.write(data, 0, remaining) {
                                Err(EAGAIN) => wait(),
                                Ok(written) if written != 0 => remaining = &remaining[written..],
                                _ => return 2,
                            }
                        }
                    }
                    Err(_) => return 2,
                }
            }
            client.write(stream, 0, b"hangup").unwrap();
            loop {
                let length = client.read(status, 0, &mut buffer).unwrap();
                if &buffer[..length] == b"closed\n" { break; }
                wait();
            }
            for file in [stream, data, status] {
                client.clunk(file.fid).unwrap();
            }
            assert!(matches!(client.walk(root, &[b"tcp", accepted]), Ok(Walk::Partial { count: 1 })));
        }
        write(1, b"guest TCP echo through 9P complete\n").unwrap();
        0
    }
}

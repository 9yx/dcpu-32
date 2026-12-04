//! The same ELF runs as an ordinary client and as the trusted POSIX broker.
#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use dcpu32_user::{
        exchange_network, getpid, ninep::{Client, Fid, Opened, Walk}, receive, reply, write,
        poll::{POLLIN, POLLOUT, POLLRDNORM}, time::monotonic_micros,
        EACCES, EADDRINUSE, EAFNOSUPPORT, EAGAIN, EMSGSIZE, ENOTCONN, EPERM, O_RDONLY, O_RDWR,
    };

    dcpu32_user::entry!(run);

    fn console(message: &[u8]) {
        for &byte in message {
            unsafe { (0xffff_2004 as *mut u32).write_volatile(u32::from(byte)) };
        }
    }

    fn open(
        client: &mut Client<'_, impl FnMut(&mut [u8], usize) -> Result<usize, u32>>,
        root: Fid, path: &[&[u8]], flags: u32,
    ) -> Opened {
        let Walk::Complete { fid, .. } = client.walk(root, path).unwrap() else { panic!("incomplete walk") };
        client.open(fid, flags).unwrap()
    }

    fn udp_round_trip(
        client: &mut Client<'_, impl FnMut(&mut [u8], usize) -> Result<usize, u32>>, root: Fid,
    ) {
        let control = open(client, root, &[b"udp", b"clone"], O_RDWR);
        let mut number = [0; 11];
        let size = client.read(control, 0, &mut number).unwrap();
        let id = number[..size].strip_suffix(b"\n").unwrap();
        let bind = b"bind 0.0.0.0!8080";
        assert_eq!(client.write(control, 0, bind), Ok(bind.len()));
        let other = open(client, root, &[b"udp", b"clone"], O_RDWR);
        assert_eq!(client.write(other, 0, bind), Err(EADDRINUSE));
        client.clunk(other.fid).unwrap();

        let directory = open(client, root, &[b"udp", id], O_RDONLY);
        client.clunk(directory.fid).unwrap();
        let local = open(client, root, &[b"udp", id, b"local"], O_RDONLY);
        let mut endpoint = [0; 6];
        assert_eq!(client.read(local, 0, &mut endpoint), Ok(6));
        assert_eq!(endpoint, [0, 0, 0, 0, 0x1f, 0x90]);
        client.clunk(local.fid).unwrap();

        let events = open(client, root, &[b"udp", id, b"events"], O_RDONLY);
        let data = open(client, root, &[b"udp", id, b"data"], O_RDWR);
        let mut record = [0; 1478];
        assert_eq!(client.read(data, 0, &mut record), Err(EAGAIN));
        console(b"network 9P UDP ready\n");
        let deadline = monotonic_micros().unwrap() + 1_000_000;
        loop {
            let mut mask = [0; 2];
            assert_eq!(client.read(events, 0, &mut mask), Ok(2));
            if i16::from_le_bytes(mask) & POLLIN != 0 {
                assert_eq!(i16::from_le_bytes(mask), POLLIN | POLLRDNORM | POLLOUT);
                break;
            }
            assert!(monotonic_micros().unwrap() < deadline);
        }
        assert_eq!(client.read(data, 0, &mut record[..7]), Err(EMSGSIZE));
        assert_eq!(client.read(data, 0, &mut record), Ok(record.len()));
        assert_eq!(&record[..6], &[10, 77, 0, 1, 0x7d, 0]);
        assert!(record[6..].iter().enumerate().all(|(index, &byte)| byte == (index % 251) as u8));
        assert_eq!(client.write(data, 0, &record), Ok(record.len()));
        loop {
            match client.read(data, 0, &mut record) {
                Err(EAGAIN) => assert!(monotonic_micros().unwrap() < deadline),
                result => {
                    assert_eq!(result, Ok(6));
                    break;
                }
            }
        }
        assert_eq!(&record[..6], &[10, 77, 0, 1, 0x7d, 0]);
        assert_eq!(client.write(data, 0, &record[..6]), Ok(6));

        let remote = open(client, root, &[b"udp", id, b"remote"], O_RDONLY);
        assert_eq!(client.read(remote, 0, &mut endpoint), Err(ENOTCONN));
        let connect = b"connect 10.77.0.1!32000";
        assert_eq!(client.write(control, 0, connect), Ok(connect.len()));
        assert_eq!(client.read(remote, 0, &mut endpoint), Ok(6));
        assert_eq!(&endpoint, &record[..6]);
        let disconnect = b"disconnect";
        assert_eq!(client.write(control, 0, disconnect), Ok(disconnect.len()));
        assert_eq!(client.read(remote, 0, &mut endpoint), Err(ENOTCONN));

        let broadcast = open(client, root, &[b"udp", id, b"broadcast"], O_RDWR);
        let mut enabled = [0xff];
        assert_eq!(client.read(broadcast, 0, &mut enabled), Ok(1));
        assert_eq!(enabled, [0]);
        let connect = b"connect 255.255.255.255!32000";
        assert_eq!(client.write(control, 0, connect), Err(EACCES));
        let record = b"\xff\xff\xff\xff\x7d\x00broadcast";
        assert_eq!(client.write(data, 0, record), Err(EACCES));
        assert_eq!(client.write(broadcast, 0, &[1]), Ok(1));
        assert_eq!(client.write(data, 0, record), Ok(record.len()));
        for file in [broadcast, remote, events, data, control] {
            client.clunk(file.fid).unwrap();
        }
    }

    fn udp6_round_trip(
        client: &mut Client<'_, impl FnMut(&mut [u8], usize) -> Result<usize, u32>>, root: Fid,
    ) {
        let control = open(client, root, &[b"udp6", b"clone"], O_RDWR);
        let mut number = [0; 11];
        let size = client.read(control, 0, &mut number).unwrap();
        let id = number[..size].strip_suffix(b"\n").unwrap();
        assert!(!matches!(client.walk(root, &[b"udp", id]), Ok(Walk::Complete { .. })));
        assert_eq!(client.write(control, 0, b"bind 0.0.0.0!8081"), Err(EAFNOSUPPORT));
        let bind = b"bind ::!8081";
        assert_eq!(client.write(control, 0, bind), Ok(bind.len()));
        let ipv4 = open(client, root, &[b"udp", b"clone"], O_RDWR);
        let bind = b"bind 0.0.0.0!8081";
        assert_eq!(client.write(ipv4, 0, bind), Ok(bind.len()));
        let mut ipv4_number = [0; 11];
        let size = client.read(ipv4, 0, &mut ipv4_number).unwrap();
        let ipv4_id = ipv4_number[..size].strip_suffix(b"\n").unwrap();
        let ipv4_data = open(client, root, &[b"udp", ipv4_id, b"data"], O_RDWR);

        let local = open(client, root, &[b"udp6", id, b"local"], O_RDONLY);
        let remote = open(client, root, &[b"udp6", id, b"remote"], O_RDONLY);
        let data = open(client, root, &[b"udp6", id, b"data"], O_RDWR);
        let mut endpoint = [0; 18];
        assert_eq!(client.read(local, 0, &mut endpoint), Ok(18));
        assert_eq!(&endpoint[..16], &[0; 16]);
        assert_eq!(&endpoint[16..], &8081u16.to_be_bytes());
        let connect = b"connect fd77::1!32000";
        assert_eq!(client.write(control, 0, connect), Ok(connect.len()));
        assert_eq!(client.read(local, 0, &mut endpoint), Ok(18));
        assert_eq!(&endpoint[..16], &"fd77::2".parse::<core::net::Ipv6Addr>().unwrap().octets());
        assert_eq!(client.read(remote, 0, &mut endpoint), Ok(18));
        assert_eq!(&endpoint[..16], &"fd77::1".parse::<core::net::Ipv6Addr>().unwrap().octets());
        assert_eq!(&endpoint[16..], &32000u16.to_be_bytes());
        let mut oversized = [0; 1471];
        oversized[..18].copy_from_slice(&endpoint);
        assert_eq!(client.write(data, 0, &oversized), Err(EMSGSIZE));

        console(b"network 9P UDP6 ready\n");
        let deadline = monotonic_micros().unwrap() + 1_000_000;
        let mut broadcast = [0; 10];
        loop {
            match client.read(ipv4_data, 0, &mut broadcast) {
                Err(EAGAIN) => assert!(monotonic_micros().unwrap() < deadline),
                result => {
                    assert_eq!(result, Ok(10));
                    break;
                }
            }
        }
        assert_eq!(&broadcast[..6], &[10, 77, 0, 1, 0x7d, 0]);
        assert_eq!(&broadcast[6..], b"ipv4");
        let mut record = [0; 1470];
        for expected in [record.len(), 18] {
            loop {
                match client.read(data, 0, &mut record) {
                    Err(EAGAIN) => assert!(monotonic_micros().unwrap() < deadline),
                    result => {
                        assert_eq!(result, Ok(expected));
                        break;
                    }
                }
            }
            assert_eq!(record[..18], endpoint);
            assert!(record[18..expected].iter().enumerate().all(|(index, &byte)| byte == (index % 251) as u8));
            assert_eq!(client.write(data, 0, &record[..expected]), Ok(expected));
        }
        for file in [ipv4_data, ipv4, local, remote, data, control] {
            client.clunk(file.fid).unwrap();
        }
    }

    fn run() -> i32 {
        if getpid().unwrap() == 1 {
            let mut frame = [0; 1536];
            assert_eq!(exchange_network(&mut frame, 7), Err(EPERM));
            assert_eq!(write(1, b"x"), Ok(1));
            return 0;
        }

        // A service without an active application can negotiate and walk the namespace.
        let mut frame = [0; 1536];
        let mut client = Client::new(&mut frame, exchange_network);
        client.negotiate().unwrap();
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let Walk::Complete { fid, .. } = client.walk(root, &[b"tcp", b"clone"]).unwrap() else {
            return 1;
        };
        assert_eq!(client.open(fid, O_RDWR), Err(EPERM));

        // The kernel authenticates the application for operations on its TCP session.
        let (caller, _) = receive().unwrap();
        let control = client.open(fid, O_RDWR).unwrap();
        let bind = b"bind 10.77.0.2!8080";
        assert_eq!(client.write(control, 0, bind).unwrap(), bind.len());
        let command = b"listen 8080 2";
        assert_eq!(client.write(control, 0, command).unwrap(), command.len());
        let mut number = [0; 11];
        let size = client.read(control, 0, &mut number).unwrap();
        let id = number[..size].strip_suffix(b"\n").unwrap();
        let Walk::Complete { fid: local, .. } = client.walk(root, &[b"tcp", id, b"local"]).unwrap() else {
            return 1;
        };
        let local = client.open(local, O_RDONLY).unwrap();
        let mut endpoint = [0; 6];
        assert_eq!(client.read(local, 0, &mut endpoint), Ok(endpoint.len()));
        assert_eq!(endpoint, [10, 77, 0, 2, 0x1f, 0x90]);
        client.clunk(local.fid).unwrap();
        let Walk::Complete { fid: accept, .. } = client.walk(root, &[b"tcp", id, b"accept"]).unwrap() else {
            return 1;
        };
        assert_eq!(client.open(accept, O_RDWR), Err(EAGAIN));
        client.clunk(accept).unwrap();
        udp_round_trip(&mut client, root);
        udp6_round_trip(&mut client, root);
        client.clunk(control.fid).unwrap();
        assert!(reply(caller, [0, 1, 0, 0]));
        assert!(receive().is_none());

        // The probe owns the console as the image's POSIX broker.
        console(b"network 9P over IPC complete\n");
        0
    }
}

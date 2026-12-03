#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use core::ffi::{c_int, c_void};
    use dcpu32_net::ethernet::PioEthernet;
    use dcpu32_user::{stat::Timespec, time::{clock_gettime, nanosleep, CLOCK_MONOTONIC}, write};
    use smoltcp::iface::{Config, Interface, SocketSet, SocketStorage};
    use smoltcp::socket::tcp::{Socket, SocketBuffer, State};
    use smoltcp::time::Instant;
    use smoltcp::wire::{EthernetAddress, IpCidr, Ipv4Address};

    dcpu32_user::entry!(run);

    unsafe extern "C" {
        fn getentropy(buffer: *mut c_void, length: usize) -> c_int;
    }

    fn now() -> Instant {
        let time = clock_gettime(CLOCK_MONOTONIC).unwrap();
        Instant::from_micros(time.tv_sec * 1_000_000 + i64::from(time.tv_nsec) / 1000)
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

        let mut rx = [0; 4096];
        let mut tx = [0; 4096];
        let mut storage = [SocketStorage::EMPTY; 1];
        let mut sockets = SocketSet::new(&mut storage[..]);
        let mut socket = Socket::new(SocketBuffer::new(&mut rx[..]), SocketBuffer::new(&mut tx[..]));
        socket.listen(8080).unwrap();
        let handle = sockets.add(socket);
        let mut received = 0;
        let mut buffer = [0; 1024];
        loop {
            iface.poll(now(), &mut device, &mut sockets);
            let socket = sockets.get_mut::<Socket>(handle);
            if socket.can_recv() && socket.can_send() {
                let length = (socket.send_capacity() - socket.send_queue()).min(buffer.len());
                let count = socket.recv_slice(&mut buffer[..length]).unwrap();
                assert_eq!(socket.send_slice(&buffer[..count]).unwrap(), count);
                received += count;
            }
            if socket.state() == State::CloseWait && socket.recv_queue() == 0 {
                socket.close();
            }
            if socket.state() == State::Closed {
                if received == 0 {
                    return 2;
                }
                write(1, b"guest TCP echo complete\n").unwrap();
                return 0;
            }
            nanosleep(Timespec::new(0, 1_000_000), None).unwrap();
        }
    }
}

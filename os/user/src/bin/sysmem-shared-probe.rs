#![no_std]
#![no_main]

use dcpu32_user::{
    close, exit, fork, getpid, pipe, read,
    sysmem::{Access, Constraints, PendingCollection, BYTES},
    vm, waitpid, write, EACCES, EAGAIN, EINVAL,
};

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    exit(run())
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    use core::fmt::{self, Write};
    struct Stderr;
    impl Write for Stderr {
        fn write_str(&mut self, msg: &str) -> fmt::Result {
            write(2, msg.as_bytes()).map(|_| ()).map_err(|_| fmt::Error)
        }
    }
    let _ = writeln!(Stderr, "sysmem-shared-probe: {info}");
    exit(127)
}

fn signal(fd: i32) {
    assert_eq!(write(fd, b"+"), Ok(1));
}

fn receive(fd: i32) {
    let mut byte = [0];
    assert_eq!(read(fd, &mut byte), Ok(1));
    assert_eq!(byte, *b"+");
}

fn creator(peer: u32, tx: i32, rx: i32) -> ! {
    {
        let failed = PendingCollection::begin(Constraints::bytes(4096, 8192)).unwrap();
        failed.invite(peer, Access::Read).unwrap();
        assert_eq!(write(tx, &failed.id().to_le_bytes()), Ok(4));
        receive(rx);
        assert_eq!(failed.allocate(), Err(EINVAL));
    }
    let mut negotiation = PendingCollection::begin(Constraints {
        count: (2, 6),
        ..Constraints::bytes(16 * 1024, 128 * 1024)
    })
    .unwrap();
    assert_eq!(write(tx, &negotiation.id().to_le_bytes()), Ok(4));
    receive(rx); // the peer has tried joining without an invitation
    negotiation.invite(peer, Access::Read).unwrap();
    assert_eq!(negotiation.allocate(), Err(EAGAIN));
    signal(tx);
    receive(rx); // peer has supplied its constraints
    negotiation.allocate().unwrap();
    let mut frame = negotiation.map(Access::ReadWrite).unwrap();
    assert_eq!(frame.layout().format, BYTES);
    assert_eq!(frame.layout().width, 64 * 1024);
    assert_eq!(frame.layout().count, 4);
    assert_eq!(frame.layout().stride, 64 * 1024);
    assert_eq!(frame.layout().bytes, 4 * 64 * 1024);
    frame.write_range(3, 4094, b"before!").unwrap();
    signal(tx);
    receive(rx);
    frame.write_range(3, 4094, b"after!!").unwrap();
    // Exit with a live mapping and control fd; the kernel and broker must release them.
    exit(0)
}

fn run() -> i32 {
    let pid = getpid().unwrap();
    let (to_peer, from_creator) = pipe().unwrap();
    let (to_creator, from_peer) = pipe().unwrap();
    let child = fork().unwrap(); // fork before opening sysmem, so the two clients share no handles
    if child == 0 {
        close(to_peer).unwrap();
        close(from_peer).unwrap();
        creator(pid, from_creator, to_creator);
    }
    close(to_creator).unwrap();
    close(from_creator).unwrap();
    let read_id = || {
        let mut bytes = [0; 4];
        assert_eq!(read(to_peer, &mut bytes), Ok(4));
        u32::from_le_bytes(bytes)
    };
    let failed = read_id();
    assert_eq!(
        PendingCollection::join(failed, Constraints::bytes(9000, 9000)).err(),
        Some(EINVAL)
    );
    signal(from_peer);
    let id = read_id();
    let constraints = Constraints {
        row_alignment: 64,
        count: (4, 4),
        ..Constraints::bytes(64 * 1024, 96 * 1024)
    };
    assert_eq!(
        PendingCollection::join(id, constraints).err(),
        Some(EACCES)
    );
    signal(from_peer);
    receive(to_peer);
    let mut participant = PendingCollection::join(id, constraints).unwrap();
    assert_eq!(participant.map(Access::Read).err(), Some(EAGAIN));
    signal(from_peer);
    receive(to_peer);
    assert_eq!(participant.map(Access::ReadWrite).err(), Some(EACCES));
    let mut frame = participant.map(Access::Read).unwrap();
    let mut sample = [0; 7];
    frame.read_range(3, 4094, &mut sample).unwrap();
    assert_eq!(&sample, b"before!");
    assert_eq!(frame.open_buffer(Access::ReadWrite), Err(EACCES));
    assert_eq!(frame.write_range(3, 4094, b"failed"), Err(EACCES));
    let fd = frame.open_buffer(Access::Read).unwrap();
    let rw = vm::PROT_READ | vm::PROT_WRITE;
    assert_eq!(
        unsafe { vm::mmap(core::ptr::null_mut(), 4096, rw, vm::MAP_SHARED, fd, 0) }.err(),
        Some(EACCES)
    );
    let read_only = unsafe {
        vm::mmap(
            core::ptr::null_mut(),
            4096,
            vm::PROT_READ,
            vm::MAP_SHARED,
            fd,
            0,
        )
    }
    .unwrap();
    assert_eq!(unsafe { vm::mprotect(read_only, 4096, rw) }, Err(EACCES));
    unsafe { vm::munmap(read_only, 4096) }.unwrap();
    close(fd).unwrap();
    signal(from_peer);
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    frame.read_range(3, 4094, &mut sample).unwrap();
    assert_eq!(&sample, b"after!!");
    close(to_peer).unwrap();
    close(from_peer).unwrap();
    drop(frame);
    write(1, b"sysmem shared ok\n").unwrap();
    0
}

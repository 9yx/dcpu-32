#![no_std]
#![no_main]

use dcpu32_programs::{io::{number, write_all}, startup::Startup};
use dcpu32_user::{
    execve, exit, fork, geteuid, setuid, waitpid,
    ipc_status::{Facility, Snapshot, WAIT_RECEIVE},
    sysv_message as message, sysv_semaphore as semaphore, sysv_shared_memory as memory,
};

dcpu32_programs::entry!(run; allocator);

const PRIVATE: u32 = message::IPC_CREAT | message::IPC_EXCL | 0o600;
const PUBLIC: u32 = message::IPC_CREAT | message::IPC_EXCL | 0o644;

fn command(path: &[u8], args: &[&[u8]], uid: u32) -> i32 {
    let child = fork().unwrap();
    if child == 0 {
        if uid != geteuid().unwrap() { setuid(uid).unwrap(); }
        let _ = execve(path, args, &[b"TZ=UTC0"]);
        exit(126);
    }
    waitpid(child, 0).unwrap().1
}

fn report(label: &[u8], args: &[&[u8]], uid: u32) {
    write_all(1, label).unwrap();
    assert_eq!(command(b"/bin/ipcs", args, uid), 0);
}

fn run(_: &Startup<'_>) -> i32 {
    report(b"empty\n", &[b"ipcs"], 0);
    let queue = message::msgget(123, PUBLIC).unwrap();
    let private = message::msgget(60, PRIVATE).unwrap();
    message::msgsnd(queue, 1, b"abc", 0).unwrap();
    let receiver = fork().unwrap();
    if receiver == 0 {
        let mut bytes = [0; 8];
        assert_eq!(message::msgrcv(queue, 2, &mut bytes, 0), Ok((2, 1)));
        assert_eq!(bytes[0], b'x');
        exit(0);
    }
    let waiting = (0..256).any(|_| Snapshot::read(Facility::Queue.mask()).unwrap()
        .entries(Facility::Queue).any(|entry| entry.id == queue && entry.flags & WAIT_RECEIVE != 0));
    assert!(waiting);

    let set = semaphore::semget(45, 2, PRIVATE).unwrap();
    semaphore::semop(set, &[semaphore::SemaphoreOperation { index: 0, delta: 1, nowait: false, undo: false }]).unwrap();
    let segment = memory::shmget(-2, 4096, PRIVATE).unwrap();
    let first = memory::shmat(segment, core::ptr::null(), 0).unwrap();
    let second = memory::shmat(segment, core::ptr::null(), 0).unwrap();
    assert_ne!(first, second);

    report(b"all\n", &[b"ipcs", b"-a"], 0);
    report(b"unprivileged\n", &[b"ipcs", b"-qms"], 1000);

    let mut buffer = [0; 20];
    let id = number(segment as u64, &mut buffer);
    assert_eq!(command(b"/bin/ipcrm", &[b"ipcrm", b"-m", id], 0), 0);
    report(b"removed but attached\n", &[b"ipcs", b"-mob"], 0);

    unsafe {
        memory::shmdt(first).unwrap();
        memory::shmdt(second).unwrap();
    }
    report(b"detached\n", &[b"ipcs", b"-m"], 0);
    message::msgsnd(queue, 2, b"x", 0).unwrap();
    assert_eq!(waitpid(receiver, 0), Ok((receiver, 0)));
    message::remove(queue).unwrap();
    message::remove(private).unwrap();
    semaphore::remove(set).unwrap();

    assert_eq!(command(b"/bin/ipcs", &[b"ipcs", b"unexpected"], 0), 512);
    write_all(1, b"ipcs probe passed\n").unwrap();
    0
}

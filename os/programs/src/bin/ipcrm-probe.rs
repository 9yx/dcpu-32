#![no_std]
#![no_main]

use dcpu32_programs::{io::{number, write_all}, startup::Startup};
use dcpu32_user::{
    EINVAL, ENOENT, execve, exit, fork, geteuid, setuid, sysv_message as message,
    sysv_semaphore as semaphore, sysv_shared_memory as memory, waitpid,
};

dcpu32_programs::entry!(run; allocator);

const CREATE: u32 = message::IPC_CREAT | message::IPC_EXCL | 0o666;

fn command(args: &[&[u8]], uid: u32) -> i32 {
    let child = fork().unwrap();
    if child == 0 {
        if uid != geteuid().unwrap() { setuid(uid).unwrap(); }
        let _ = execve(b"/bin/ipcrm", args, &[]);
        exit(126);
    }
    let (_, status) = waitpid(child, 0).unwrap();
    status
}

fn run(_: &Startup<'_>) -> i32 {
    assert_eq!(geteuid(), Ok(0));

    let queue = message::msgget(123, CREATE).unwrap();
    let set = semaphore::semget(45, 2, CREATE).unwrap();
    let segment = memory::shmget(-2, 4096, CREATE).unwrap();
    let mapped = memory::shmat(segment, core::ptr::null(), 0).unwrap();
    unsafe { mapped.write_volatile(42); }

    let mut queue_text = [0; 20];
    let queue_id = number(queue as u64, &mut queue_text);
    assert_eq!(command(&[b"ipcrm", b"-q", queue_id, b"-S055", b"-M", b"0xfffffffe"], 1000), 256);
    assert_eq!(message::msgget(123, 0), Ok(queue));
    assert_eq!(semaphore::semget(45, 0, 0), Ok(set));
    assert_eq!(memory::shmget(-2, 0, 0), Ok(segment));

    assert_eq!(command(&[b"ipcrm", b"-q", queue_id, b"-S055", b"-M", b"0xfffffffe"], 0), 0);
    assert_eq!(message::status(queue), Err(EINVAL));
    assert_eq!(semaphore::status(set), Err(EINVAL));
    assert_eq!(memory::shmget(-2, 0, 0), Err(ENOENT));
    assert_eq!(unsafe { mapped.read_volatile() }, 42);
    unsafe { memory::shmdt(mapped).unwrap(); }
    assert_eq!(memory::status(segment), Err(EINVAL));

    let next_queue = message::msgget(-8, CREATE).unwrap();
    let next_set = semaphore::semget(0, 1, 0o600).unwrap();
    let next_segment = memory::shmget(0, 4096, 0o600).unwrap();
    semaphore::set_permissions(next_set, 1000, 0, 0o600).unwrap();
    let mut set_text = [0; 20];
    let mut segment_text = [0; 20];
    let set_id = number(next_set as u64, &mut set_text);
    let segment_id = number(next_segment as u64, &mut segment_text);
    assert_eq!(command(&[b"ipcrm", b"-s", set_id], 1000), 0);
    assert_eq!(semaphore::status(next_set), Err(EINVAL));

    assert_eq!(command(&[b"ipcrm", b"-Q-8", b"-m", segment_id, b"unexpected"], 0), 512);
    assert_eq!(message::msgget(-8, 0), Ok(next_queue));
    assert!(memory::status(next_segment).is_ok());

    // A missing object does not prevent later independent requests in the invocation.
    assert_eq!(command(&[b"ipcrm", b"-Q99999", b"-Q-8", b"-m", segment_id], 0), 256);
    assert_eq!(message::status(next_queue), Err(EINVAL));
    assert_eq!(memory::status(next_segment), Err(EINVAL));
    assert_eq!(command(&[b"ipcrm", b"-Q", b"0"], 0), 512);
    let final_queue = message::msgget(0, 0o600).unwrap();
    assert_eq!(final_queue, next_queue + 1);
    message::remove(final_queue).unwrap();

    assert_eq!(command(&[b"ipcrm", b"--"], 0), 0);
    write_all(1, b"ipcrm probe passed\n").unwrap();
    0
}

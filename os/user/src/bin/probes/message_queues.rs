use core::ffi::c_void;
use dcpu32_user::{
    close, exit, ffi, fork, pipe, read,
    process::{sched_yield, set_scheduling, snapshot_long, ProcessStatus, SchedParam, WaitChannel, MAX_TASKS, SCHED_OTHER, SCHED_SPORADIC},
    signal::{kill, sigaction, SigAction, SA_RESTART, SIGUSR1},
    sysv_message::{self as queue, IPC_NOWAIT, IPC_PRIVATE, MSG_NOERROR},
    time::Timespec, waitpid, write, E2BIG, EAGAIN, EINTR, EINVAL,
};
use dcpu32_user::message_queue::{EIDRM, ENOMSG};

pub(super) fn check() {
    let id = ffi::msgget(IPC_PRIVATE, 0o600);
    assert!(id > 0);
    let mut bytes = [0; 2];
    assert_eq!(queue::msgrcv(id, 0, &mut bytes, IPC_NOWAIT), Err(ENOMSG));
    assert_eq!(queue::msgsnd(id, 4, b"abc", 0), Ok(()));
    assert_eq!(queue::msgsnd(id, 2, b"xy", 0), Ok(()));
    let status = queue::status(id).unwrap();
    assert_eq!(status.message_count, 2);
    assert_eq!(status.permissions.mode, 0o600);
    assert_eq!(queue::msgrcv(id, 4, &mut bytes, IPC_NOWAIT), Err(E2BIG));
    assert_eq!(queue::msgrcv(id, -4, &mut bytes, 0), Ok((2, 2)));
    assert_eq!(&bytes, b"xy");
    assert_eq!(queue::msgrcv(id, 0, &mut bytes, MSG_NOERROR), Ok((4, 2)));
    assert_eq!(&bytes, b"ab");

    #[repr(C)]
    struct Message {
        kind: i32,
        body: [u8; 2],
    }
    let sent = Message { kind: 7, body: *b"dc" };
    let mut received = Message { kind: 0, body: [0; 2] };
    unsafe {
        assert_eq!(ffi::msgsnd(id, (&sent as *const Message).cast::<c_void>(), 2, 0), 0);
        assert_eq!(ffi::msgrcv(id, (&mut received as *mut Message).cast::<c_void>(), 2, 7, 0), 2);
    }
    assert_eq!((received.kind, received.body), (7, *b"dc"));

    unsafe {
        let mut status = core::mem::MaybeUninit::<queue::QueueStatus>::uninit();
        assert_eq!(ffi::msgctl(id, 2, status.as_mut_ptr()), 0);
        let mut status = status.assume_init();
        status.byte_limit = 1;
        assert_eq!(ffi::msgctl(id, 1, &mut status), 0);
    }
    assert_eq!(queue::status(id).unwrap().byte_limit, 1);
    assert_eq!(queue::msgsnd(id, 1, b"a", 0), Ok(()));
    assert_eq!(queue::msgsnd(id, 1, b"b", IPC_NOWAIT), Err(EAGAIN));
    with_sporadic_child(
        || assert_eq!(queue::msgsnd(id, 3, b"b", 0), Ok(())),
        |_| assert_eq!(queue::msgrcv(id, 0, &mut bytes, 0), Ok((1, 1))),
    );
    assert_eq!(queue::msgrcv(id, 0, &mut bytes, IPC_NOWAIT), Ok((3, 1)));
    assert_eq!(bytes[0], b'b');

    with_sporadic_child(
        || {
            let mut received = [0; 1];
            assert_eq!(queue::msgrcv(id, 7, &mut received, 0), Ok((7, 1)));
            assert_eq!(&received, b"c");
        },
        |_| assert_eq!(queue::msgsnd(id, 7, b"c", 0), Ok(())),
    );
    let previous = sigaction(SIGUSR1, Some(SigAction::handler(ignore, 0, SA_RESTART))).unwrap();
    queue::msgsnd(id, 1, b"a", 0).unwrap();
    with_sporadic_child(
        || assert_eq!(queue::msgsnd(id, 1, b"b", 0), Err(EINTR)),
        |child| assert_eq!(kill(child, SIGUSR1), Ok(())),
    );
    assert_eq!(queue::msgrcv(id, 0, &mut bytes, IPC_NOWAIT), Ok((1, 1)));
    assert_eq!(bytes[0], b'a');
    with_sporadic_child(
        || assert_eq!(queue::msgrcv(id, 0, &mut [0], 0), Err(EINTR)),
        |child| assert_eq!(kill(child, SIGUSR1), Ok(())),
    );
    sigaction(SIGUSR1, Some(previous)).unwrap();
    assert_eq!(queue::status(id).unwrap().message_count, 0);
    with_sporadic_child(
        || assert_eq!(queue::msgrcv(id, 0, &mut [0], 0), Err(EIDRM)),
        |_| assert_eq!(unsafe { ffi::msgctl(id, 0, core::ptr::null_mut()) }, 0),
    );
    assert_eq!(queue::status(id), Err(EINVAL));
}

extern "C" fn ignore(_: i32) {}

fn with_sporadic_child(child_operation: impl FnOnce(), parent_operation: impl FnOnce(i32)) {
    with_child(|| {
        assert_eq!(set_scheduling(0, Some(SCHED_SPORADIC), SchedParam {
            sched_priority: 9,
            sched_ss_low_priority: 2,
            sched_ss_repl_period: Timespec::new(0, 20_000_000),
            sched_ss_init_budget: Timespec::new(0, 2_000_000),
            sched_ss_max_repl: 4,
        }), Ok(SCHED_OTHER));
        child_operation();
    }, parent_operation);
}

pub(super) fn with_child(child_operation: impl FnOnce(), parent_operation: impl FnOnce(i32)) {
    let (ready, announce) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(ready).unwrap();
        assert_eq!(write(announce, b"x"), Ok(1));
        child_operation();
        exit(0);
    }
    close(announce).unwrap();
    assert_eq!(read(ready, &mut [0]), Ok(1));
    close(ready).unwrap();
    let mut tasks = [ProcessStatus::EMPTY; MAX_TASKS];
    for _ in 0..32 {
        let count = snapshot_long(&mut tasks).unwrap();
        if tasks[..count].iter().any(|task| {
            task.pid == child as u32 && task.detail.is_some_and(|detail| detail.wait == WaitChannel::Deferred)
        }) {
            parent_operation(child);
            assert_eq!(waitpid(child, 0), Ok((child, 0)));
            return;
        }
        sched_yield().unwrap();
    }
    panic!("IPC operation did not block");
}

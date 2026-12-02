use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use dcpu32_user::{
    close, exit, fork, pipe, read, waitpid, write, EAGAIN, EINTR, EINVAL,
    semaphore_set::EIDRM,
    signal::{kill, sigaction, SigAction, SA_RESTART, SIGUSR1},
    sysv_semaphore::{self as sem, SemaphoreOperation, IPC_PRIVATE},
};

use super::message_queues::with_child;

const fn op(index: u16, delta: i16) -> SemaphoreOperation {
    SemaphoreOperation { index, delta, nowait: false, undo: false }
}

static SIGNALS: AtomicU32 = AtomicU32::new(0);

extern "C" fn count_signal(_: i32) {
    SIGNALS.fetch_add(1, Relaxed);
}

pub(super) fn check() {
    let id = sem::semget(IPC_PRIVATE, 2, 0o600).unwrap();
    let status = sem::status(id).unwrap();
    assert_eq!((status.count, status.operation_time, status.permissions.mode), (2, 0, 0o600));
    sem::set_values(id, &[3, 0]).unwrap();
    let take = [op(0, -2), op(1, -1)];
    let no_wait = [take[0], SemaphoreOperation { nowait: true, ..take[1] }];
    assert_eq!(sem::semop(id, &no_wait), Err(EAGAIN));
    assert_eq!(sem::value(id, 0), Ok(3));
    with_child(
        || assert_eq!(sem::semop(id, &take), Ok(())),
        |_| {
            assert_eq!(sem::waiting_for_increase(id, 1), Ok(1));
            assert_eq!(sem::value(id, 0), Ok(3));
            sem::set_value(id, 1, 1).unwrap();
        },
    );
    let mut values = [0; 2];
    assert_eq!(sem::values(id, &mut values), Ok(2));
    assert_eq!(values, [1, 0]);
    assert_eq!(sem::waiting_for_increase(id, 1), Ok(0));
    let last = sem::last_operator(id, 0).unwrap();
    assert!(last > 2);

    check_undo(id);
    check_interruptions(id);
    with_child(
        || assert_eq!(sem::semop(id, &[op(0, 0)]), Err(EIDRM)),
        |_| {
            assert_eq!(sem::waiting_for_zero(id, 0), Ok(1));
            sem::remove(id).unwrap();
        },
    );
    assert_eq!(sem::status(id), Err(EINVAL));
}

fn check_undo(id: i32) {
    let (ready, announce) = pipe().unwrap();
    let (release, finish) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(ready).unwrap();
        close(finish).unwrap();
        sem::semop(id, &[SemaphoreOperation { undo: true, ..op(0, -1) }]).unwrap();
        assert_eq!(write(announce, b"x"), Ok(1));
        assert_eq!(read(release, &mut [0]), Ok(1));
        exit(0);
    }
    close(announce).unwrap();
    close(release).unwrap();
    assert_eq!(read(ready, &mut [0]), Ok(1));
    assert_eq!(sem::value(id, 0), Ok(0));
    assert_eq!(write(finish, b"x"), Ok(1));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(sem::value(id, 0), Ok(1));
    close(ready).unwrap();
    close(finish).unwrap();
}

fn check_interruptions(id: i32) {
    let original = sigaction(SIGUSR1, Some(SigAction::handler(count_signal, 0, 0))).unwrap();
    with_child(
        || {
            assert_eq!(sem::semop(id, &[op(0, -1), op(1, -1)]), Err(EINTR));
            assert_eq!(SIGNALS.load(Relaxed), 1);
        },
        |child| assert_eq!(kill(child, SIGUSR1), Ok(())),
    );
    assert_eq!(sem::value(id, 0), Ok(1));
    assert_eq!(sem::waiting_for_increase(id, 1), Ok(0));

    sigaction(SIGUSR1, Some(SigAction::handler(count_signal, 0, SA_RESTART))).unwrap();
    with_child(
        || {
            sem::semop(id, &[op(1, -1)]).unwrap();
            assert_eq!(SIGNALS.load(Relaxed), 1);
        },
        |child| {
            assert_eq!(kill(child, SIGUSR1), Ok(()));
            sem::set_value(id, 1, 1).unwrap();
        },
    );
    assert_eq!(sem::value(id, 1), Ok(0));
    sigaction(SIGUSR1, Some(original)).unwrap();
}

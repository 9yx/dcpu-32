use dcpu32_user::{
    config::SC_MQ_OPEN_MAX, ffi,
    mqueue::{self as mq, Limits},
    time::{clock_gettime, Timespec, CLOCK_REALTIME},
    close, open_mode, unlink, EAGAIN, EINVAL, EMFILE, ENOENT, ENOSPC, EMSGSIZE, ETIMEDOUT,
    O_CREAT, O_EXCL, O_NONBLOCK, O_RDWR,
};

use super::message_queues::with_child;

pub(super) fn check() {
    let name = b"/fork-mq";
    let limits = Limits { messages: 2, message_bytes: 8 };
    let old = mq::mq_open(name, O_CREAT | O_EXCL | O_RDWR, 0o600, Some(limits)).unwrap();
    let separate = mq::mq_open(name, O_RDWR, 0, None).unwrap();
    let attr = mq::mq_getattr(old).unwrap();
    assert_eq!((attr.mq_flags, attr.mq_maxmsg, attr.mq_msgsize, attr.mq_curmsgs), (0, 2, 8, 0));
    let mut output = [0; 8];
    check_deadlines(old, &mut output);
    mq::mq_send(old, b"low", 1).unwrap();
    mq::mq_send(old, b"high", 9).unwrap();
    assert_eq!(mq::mq_receive(old, &mut output[..7]), Err(EMSGSIZE));
    with_child(
        || mq::mq_send(old, b"next", 2).unwrap(),
        |_| {
            assert_eq!(mq::mq_receive(old, &mut output), Ok((9, 4)));
            assert_eq!(&output[..4], b"high");
        },
    );
    assert_eq!(mq::mq_receive(old, &mut output), Ok((2, 4)));
    assert_eq!(&output[..4], b"next");
    assert_eq!(mq::mq_receive(old, &mut output), Ok((1, 3)));
    check_notification(separate);
    with_child(
        || {
            let mut output = [0; 8];
            let now = clock_gettime(CLOCK_REALTIME).unwrap();
            let later = Timespec::new(now.tv_sec + 10, now.tv_nsec);
            assert_eq!(mq::mq_timedreceive(old, &mut output, later), Ok((2, 1)));
            assert_eq!(output[0], b'x');
            assert_eq!(mq::mq_getattr(old).unwrap().mq_flags, O_NONBLOCK as i32);
        },
        |_| {
            mq::mq_setattr(old, O_NONBLOCK as i32).unwrap();
            mq::mq_send(old, b"x", 2).unwrap();
        },
    );
    assert_eq!(mq::mq_getattr(old).unwrap().mq_flags, O_NONBLOCK as i32);
    assert_eq!(mq::mq_getattr(separate).unwrap().mq_flags, 0);
    assert_eq!(mq::mq_receive(old, &mut output), Err(EAGAIN));

    mq::mq_unlink(name).unwrap();
    assert_eq!(mq::mq_open(name, O_RDWR, 0, None), Err(ENOENT));
    let new = mq::mq_open(name, O_CREAT | O_RDWR | O_NONBLOCK, 0o600, Some(limits)).unwrap();
    mq::mq_send(separate, b"old", 4).unwrap();
    assert_eq!(mq::mq_receive(new, &mut output), Err(EAGAIN));
    assert_eq!(mq::mq_receive(old, &mut output), Ok((4, 3)));
    assert_eq!(&output[..3], b"old");
    for queue in [old, separate, new] {
        mq::mq_close(queue).unwrap();
    }
    mq::mq_unlink(name).unwrap();
    check_descriptor_limit();
    check_namespace_capacity();
}

fn check_namespace_capacity() {
    let mut file = *b"/tmp/mq-space-0";
    for digit in b"0123456789abcdef" {
        file[14] = *digit;
        close(open_mode(&file, O_CREAT | O_EXCL | O_RDWR, 0o600).unwrap()).unwrap();
    }
    file[14] = b'g';
    assert_eq!(open_mode(&file, O_CREAT | O_EXCL | O_RDWR, 0o600), Err(ENOSPC));

    let mut name = *b"/mq-space-0";
    let mut descriptors = [0; 8];
    for (index, descriptor) in descriptors.iter_mut().enumerate() {
        name[10] = b'0' + index as u8;
        *descriptor = mq::mq_open(&name, O_CREAT | O_EXCL | O_RDWR, 0o600, None).unwrap();
    }
    for (index, descriptor) in descriptors.into_iter().enumerate() {
        name[10] = b'0' + index as u8;
        mq::mq_unlink(&name).unwrap();
        mq::mq_send(descriptor, b"still open", 1).unwrap();
        mq::mq_close(descriptor).unwrap();
    }
    let reopened = mq::mq_open(&name, O_CREAT | O_EXCL | O_RDWR, 0o600, None).unwrap();
    assert_eq!(mq::mq_getattr(reopened).unwrap().mq_curmsgs, 0);
    mq::mq_unlink(&name).unwrap();
    mq::mq_close(reopened).unwrap();

    for digit in b"0123456789abcdef" {
        file[14] = *digit;
        unlink(&file).unwrap();
    }
}

fn check_descriptor_limit() {
    let name = b"/mq-descriptor-limit";
    let mut descriptors = [0; 8];
    assert_eq!(ffi::sysconf(SC_MQ_OPEN_MAX) as usize, descriptors.len());
    descriptors[0] = mq::mq_open(name, O_CREAT | O_EXCL | O_RDWR, 0o600, None).unwrap();
    for descriptor in &mut descriptors[1..] {
        *descriptor = mq::mq_open(name, O_RDWR, 0, None).unwrap();
    }
    assert_eq!(mq::mq_open(name, O_RDWR, 0, None), Err(EMFILE));
    mq::mq_close(descriptors[0]).unwrap();
    descriptors[0] = mq::mq_open(name, O_RDWR, 0, None).unwrap();
    for descriptor in descriptors {
        mq::mq_close(descriptor).unwrap();
    }
    mq::mq_unlink(name).unwrap();
}

fn check_notification(queue: i32) {
    use dcpu32_user::{
        exit, fork, getuid, waitpid, EBUSY,
        signal::{signal_bit, sigprocmask, sigtimedwait, sigwaitinfo, SIGRTMIN, SIG_SETMASK, SI_MESGQ},
    };

    let mask = signal_bit(SIGRTMIN).unwrap();
    let prior = sigprocmask(SIG_SETMASK, Some(mask)).unwrap();
    let event = Some(mq::NotifyEvent::Signal { number: SIGRTMIN, value: 0x1234_5678 });
    mq::mq_notify(queue, event).unwrap();
    assert_eq!(mq::mq_notify(queue, event), Err(EBUSY));
    with_child(
        || assert_eq!(mq::mq_receive(queue, &mut [0; 8]), Ok((1, 1))),
        |_| mq::mq_send(queue, b"a", 1).unwrap(),
    );
    assert_eq!(sigtimedwait(mask, Timespec::default()).err(), Some(EAGAIN));

    let uid = getuid().unwrap();
    let sender = fork().unwrap();
    if sender == 0 {
        mq::mq_notify(queue, None).unwrap(); // Cannot remove the parent's registration.
        mq::mq_send(queue, b"b", 2).unwrap();
        exit(0);
    }
    assert_eq!(waitpid(sender, 0), Ok((sender, 0)));
    let info = sigwaitinfo(mask).unwrap();
    assert_eq!((info.si_signo, info.si_code, info.si_pid, info.si_uid), (SIGRTMIN, SI_MESGQ, sender, uid));
    assert_eq!(unsafe { info.si_value.sival_int }, 0x1234_5678);
    let mut output = [0; 8];
    assert_eq!(mq::mq_receive(queue, &mut output), Ok((2, 1)));
    assert_eq!(output[0], b'b');

    mq::mq_notify(queue, Some(mq::NotifyEvent::None)).unwrap();
    mq::mq_send(queue, b"n", 0).unwrap();
    mq::mq_notify(queue, event).unwrap(); // SIGEV_NONE still consumes the registration.
    mq::mq_notify(queue, None).unwrap();
    assert_eq!(mq::mq_receive(queue, &mut output), Ok((0, 1)));
    assert_eq!(sigtimedwait(mask, Timespec::default()).err(), Some(EAGAIN));
    sigprocmask(SIG_SETMASK, Some(prior)).unwrap();
}

fn check_deadlines(queue: i32, output: &mut [u8]) {
    let past = Timespec::new(0, 0);
    let invalid = Timespec::new(0, 1_000_000_000);
    assert_eq!(mq::mq_timedreceive(queue, output, past), Err(ETIMEDOUT));
    assert_eq!(mq::mq_timedreceive(queue, output, invalid), Err(EINVAL));
    mq::mq_timedsend(queue, b"x", 1, past).unwrap();
    assert_eq!(mq::mq_timedreceive(queue, output, invalid), Ok((1, 1)));
    assert_eq!(output[0], b'x');

    mq::mq_setattr(queue, O_NONBLOCK as i32).unwrap();
    assert_eq!(mq::mq_timedreceive(queue, output, invalid), Err(EAGAIN));
    mq::mq_setattr(queue, 0).unwrap();
}

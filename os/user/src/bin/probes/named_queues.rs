use dcpu32_user::{
    mqueue::{self as mq, Limits},
    EAGAIN, ENOENT, EMSGSIZE, O_CREAT, O_EXCL, O_NONBLOCK, O_RDWR,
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
    with_child(
        || {
            let mut output = [0; 8];
            assert_eq!(mq::mq_receive(old, &mut output), Ok((2, 1)));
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
}

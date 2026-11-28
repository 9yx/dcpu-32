#![no_std]
#![no_main]

use dcpu32_user::signal::{kill, SIGINT, SIGKILL};
use dcpu32_user::{
    close, exit, fork, getpgrp, getsid, pipe, read, setpgid, setsid, tcgetpgrp, tcsetpgrp, waitpid, write,
    EBADF, ENOTTY, EPERM,
};

dcpu32_user::entry!(run);

fn spin() -> ! {
    loop {
        core::hint::spin_loop();
    }
}

fn run() -> i32 {
    let shell = getpgrp().unwrap();
    assert_eq!(tcgetpgrp(0), Ok(shell));
    assert_eq!(tcgetpgrp(-1), Err(EBADF));
    assert_eq!(tcsetpgrp(0, 0), Err(22));

    let (input, output) = pipe().unwrap();
    assert_eq!(tcgetpgrp(input), Err(ENOTTY));
    close(input).unwrap();
    close(output).unwrap();
    let detached = fork().unwrap();
    if detached == 0 {
        let session = setsid().unwrap();
        assert_eq!(tcgetpgrp(0), Err(ENOTTY));
        assert_eq!(tcsetpgrp(0, session), Err(ENOTTY));
        spin();
    }
    while getsid(detached) == Ok(shell) {
        // The kernel yields on each query so the child can enter its session.
    }
    assert_eq!(getsid(detached), Ok(detached));
    assert_eq!(tcsetpgrp(0, detached), Err(EPERM));

    let leader = fork().unwrap();
    if leader == 0 {
        spin();
    }
    setpgid(leader, leader).unwrap();
    let member = fork().unwrap();
    if member == 0 {
        spin();
    }
    setpgid(member, leader).unwrap();
    assert_eq!(tcsetpgrp(0, leader), Ok(()));
    assert_eq!(tcgetpgrp(0), Ok(leader));
    assert_eq!(write(1, b"foreground ready\n"), Ok(17));
    assert_eq!(waitpid(leader, 0), Ok((leader, SIGINT)));
    assert_eq!(waitpid(member, 0), Ok((member, SIGINT)));
    assert_eq!(kill(detached, 0), Ok(()));

    tcsetpgrp(0, shell).unwrap();
    kill(detached, SIGKILL).unwrap();
    assert_eq!(waitpid(detached, 0), Ok((detached, SIGKILL)));
    let mut line = [0; 8];
    assert_eq!(read(0, &mut line), Ok(4));
    assert_eq!(&line[..4], b"new\n");
    exit(0);
}

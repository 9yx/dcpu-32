#![no_std]
#![no_main]

use dcpu32_user::signal::{
    kill, sigaction, sigprocmask, signal_bit, sigtimedwait, sigwait, SigAction,
    SA_RESTART, SIGCONT, SIGINT, SIGKILL, SIGQUIT, SIGTTIN, SIGTTOU, SIGWINCH,
    SIG_BLOCK, SIG_SETMASK, SIG_UNBLOCK,
};
use dcpu32_user::termios::{WinSize, TCIFLUSH, TCSAFLUSH, TCSANOW, TOSTOP, VINTR, VQUIT, VSUSP};
use dcpu32_user::time::Timespec;
use dcpu32_user::{
    close, ctermid, dup, exit, fcntl, fork, getpgrp, getsid, isatty, open, openat, pipe, read, setpgid, setsid, tcdrain,
    tcflush, tcgetattr, tcgetpgrp, tcgetsid, tcgetwinsize, tcsendbreak, tcsetattr, tcsetpgrp, tcsetwinsize,
    ttyname, waitpid, write, AT_FDCWD, EAGAIN, EBADF, EINTR, EIO, ENOTTY, ENXIO, EPERM,
    F_GETFL, O_NOCTTY, O_RDONLY, O_RDWR, O_WRONLY, WUNTRACED,
};

dcpu32_user::entry!(run);

fn spin() -> ! {
    loop {
        core::hint::spin_loop();
    }
}

fn run() -> i32 {
    let mut name = [0; dcpu32_user::TTY_NAME_MAX];
    let shell = getpgrp().unwrap();
    assert_eq!(tcgetpgrp(0), Ok(shell));
    assert_eq!(tcgetpgrp(-1), Err(EBADF));
    assert_eq!(tcgetsid(1), getsid(0));
    assert_eq!(tcgetsid(-1), Err(EBADF));
    assert_eq!(isatty(-1), Err(EBADF));
    assert_eq!(ttyname(-1, &mut name), Err(EBADF));
    assert_eq!(ctermid(), Ok(c"/dev/tty"));
    let tty = open(b"/dev/tty", O_RDWR | O_NOCTTY).unwrap();
    assert_eq!(tcgetsid(tty), getsid(0));
    assert_eq!(fcntl(tty, F_GETFL, 0), Ok(O_RDWR as i32));
    close(tty).unwrap();
    let directory = open(b"/tmp", O_RDONLY | O_NOCTTY).unwrap();
    assert_eq!(fcntl(directory, F_GETFL, 0), Ok(O_RDONLY as i32));
    close(directory).unwrap();
    let alias = dup(0).unwrap();
    assert_eq!(isatty(alias), Ok(true));
    assert_eq!(ttyname(alias, &mut name), Ok(c"/dev/tty"));
    assert_eq!(tcgetsid(alias), getsid(0));
    close(alias).unwrap();
    assert_eq!(tcsetpgrp(0, 0), Err(22));
    assert_eq!(tcsendbreak(1, 0), Ok(()));
    assert_eq!(dcpu32_user::ffi::tcsendbreak(1, 10), 0);
    assert_eq!(tcsendbreak(-1, 0), Err(EBADF));

    let (input, output) = pipe().unwrap();
    assert_eq!(tcgetpgrp(input), Err(ENOTTY));
    assert_eq!(tcgetsid(input), Err(ENOTTY));
    assert_eq!(isatty(input), Ok(false));
    assert_eq!(ttyname(input, &mut name), Err(ENOTTY));
    assert_eq!(tcgetwinsize(input), Err(ENOTTY));
    assert_eq!(tcsendbreak(input, 0), Err(ENOTTY));
    assert_eq!(tcgetwinsize(-1), Err(EBADF));
    close(input).unwrap();
    close(output).unwrap();
    let detached = fork().unwrap();
    if detached == 0 {
        let tty = open(b"/dev/tty", O_RDWR).unwrap();
        let session = setsid().unwrap();
        assert_eq!(ctermid(), Err(ENOTTY));
        let mut name = [0xffu8; dcpu32_user::L_CTERMID];
        let name_ptr = name.as_mut_ptr().cast();
        assert_eq!(unsafe { dcpu32_user::ffi::ctermid(name_ptr) }, name_ptr);
        assert_eq!(name[0], 0);
        assert_eq!(open(b"/dev/tty", O_RDWR), Err(ENXIO));
        assert_eq!(openat(AT_FDCWD, b"/dev/tty", O_RDWR | O_NOCTTY, 0), Err(ENXIO));
        let console = unsafe { dcpu32_user::ffi::open(c"/dev/console".as_ptr(), (O_WRONLY | O_NOCTTY) as i32) };
        assert!(console >= 0);
        assert_eq!(ctermid(), Err(ENOTTY));
        assert_eq!(tcgetsid(console), Err(ENOTTY));
        let mut name = [0; dcpu32_user::TTY_NAME_MAX];
        assert_eq!(ttyname(console, &mut name), Ok(c"/dev/console"));
        close(console).unwrap();
        assert_eq!(tcgetsid(tty), Err(ENOTTY));
        assert_eq!(isatty(tty), Ok(true));
        assert_eq!(ttyname(tty, &mut name), Ok(c"/dev/tty"));
        close(tty).unwrap();
        assert_eq!(tcgetpgrp(0), Err(ENOTTY));
        assert_eq!(tcgetsid(0), Err(ENOTTY));
        assert_eq!(isatty(0), Ok(true));
        assert_eq!(tcsetpgrp(0, session), Err(ENOTTY));
        spin();
    }
    while getsid(detached) == Ok(shell) {
        // The kernel yields on each query so the child can enter its session.
    }
    assert_eq!(getsid(detached), Ok(detached));
    assert_eq!(tcsetpgrp(0, detached), Err(EPERM));

    window_resize(shell);
    background_output(shell);
    foreground_signal(shell, SIGINT, b"foreground ready\n");

    let initial = tcgetattr(0).unwrap();
    let mut quit = initial;
    quit.c_cc[VINTR] = 0;
    quit.c_cc[VSUSP] = 0;
    quit.c_cc[VQUIT] = b'!';
    tcsetattr(0, TCSANOW, &quit).unwrap();
    foreground_signal(shell, SIGQUIT, b"quit ready\n");
    tcsetattr(0, TCSANOW, &initial).unwrap();

    assert_eq!(kill(detached, 0), Ok(()));
    kill(detached, SIGKILL).unwrap();
    assert_eq!(waitpid(detached, 0), Ok((detached, SIGKILL)));
    background_reader();
    exit(0);
}

fn window_resize(shell: i32) {
    let original = tcgetwinsize(0).unwrap();
    assert_eq!(original, WinSize::INITIAL);
    let changed = WinSize { ws_row: 40, ws_col: 132 };
    let bit = signal_bit(SIGWINCH).unwrap();
    let old_mask = sigprocmask(SIG_BLOCK, Some(bit)).unwrap();
    tcsetwinsize(0, &original).unwrap();
    assert!(matches!(sigtimedwait(bit, Timespec::new(0, 0)), Err(EAGAIN)));
    let ignored = sigaction(SIGTTOU, Some(SigAction::IGNORE)).unwrap();
    let wait_for_resize = || {
        assert_eq!(sigwait(bit), Ok(SIGWINCH));
        assert_eq!(tcgetwinsize(0), Ok(changed));
        exit(0);
    };
    let leader = fork().unwrap();
    if leader == 0 {
        wait_for_resize();
    }
    setpgid(leader, leader).unwrap();
    let member = fork().unwrap();
    if member == 0 {
        wait_for_resize();
    }
    setpgid(member, leader).unwrap();
    tcsetpgrp(0, leader).unwrap();
    tcsetwinsize(1, &changed).unwrap();
    assert_eq!(waitpid(leader, 0), Ok((leader, 0)));
    assert_eq!(waitpid(member, 0), Ok((member, 0)));
    assert!(matches!(sigtimedwait(bit, Timespec::new(0, 0)), Err(EAGAIN)));
    tcsetpgrp(0, shell).unwrap();
    sigaction(SIGTTOU, Some(ignored)).unwrap();
    sigprocmask(SIG_SETMASK, Some(old_mask)).unwrap();
    tcsetwinsize(0, &original).unwrap();
    assert_eq!(tcgetwinsize(0), Ok(original));
}

fn foreground_signal(shell: i32, signal: i32, marker: &[u8]) {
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
    assert_eq!(tcgetsid(0), getsid(0));
    assert_eq!(write(1, marker), Ok(marker.len()));
    assert_eq!(waitpid(leader, 0), Ok((leader, signal)));
    assert_eq!(waitpid(member, 0), Ok((member, signal)));
    tcsetpgrp(0, shell).unwrap();
}

fn await_stop(pid: i32, signal: i32) {
    assert_eq!(waitpid(pid, WUNTRACED), Ok((pid, signal << 8 | 0x7f)));
}

fn background_output(shell: i32) {
    let initial = tcgetattr(0).unwrap();
    assert_eq!(initial.c_lflag & TOSTOP, 0);
    sigaction(SIGTTOU, Some(SigAction::IGNORE)).unwrap();
    let settings = fork().unwrap();
    if settings == 0 {
        setpgid(0, 0).unwrap();
        sigaction(SIGTTOU, Some(SigAction::DEFAULT)).unwrap();
        assert_eq!(write(1, b"free\n"), Ok(5));
        let mut attrs = initial;
        attrs.c_lflag |= TOSTOP;
        assert_eq!(tcsetattr(0, TCSAFLUSH, &attrs), Ok(()));
        assert_eq!(tcgetattr(0), Ok(attrs));
        exit(0);
    }
    await_stop(settings, SIGTTOU);
    assert_eq!(tcgetattr(0), Ok(initial));
    kill(settings, SIGCONT).unwrap();
    await_stop(settings, SIGTTOU);
    tcsetpgrp(0, settings).unwrap();
    kill(settings, SIGCONT).unwrap();
    assert_eq!(waitpid(settings, 0), Ok((settings, 0)));

    sigaction(SIGTTOU, Some(SigAction::DEFAULT)).unwrap();
    assert_eq!(write(1, b"denied"), Err(EIO));
    assert_eq!(read(0, &mut [0]), Err(EIO));
    assert_eq!(tcsetpgrp(0, shell), Err(EIO));
    assert_eq!(tcflush(0, TCIFLUSH), Err(EIO));
    assert_eq!(tcdrain(1), Err(EIO));
    assert_eq!(tcsendbreak(1, 0), Err(EIO));
    sigaction(SIGTTOU, Some(SigAction::IGNORE)).unwrap();
    tcsetpgrp(0, shell).unwrap();

    let writer = fork().unwrap();
    if writer == 0 {
        let group = setpgid(0, 0).and_then(|()| getpgrp()).unwrap();
        let tty = open(b"/dev/tty", O_RDWR).unwrap();
        sigaction(SIGTTOU, Some(SigAction::handler(on_ttou, 0, 0))).unwrap();
        assert_eq!(write(tty, b"denied"), Err(EINTR));
        assert_eq!(tcsetpgrp(0, group), Err(EINTR));
        assert_eq!(tcsetwinsize(0, &WinSize::INITIAL), Err(EINTR));
        assert_eq!(tcflush(0, TCIFLUSH), Err(EINTR));
        assert_eq!(tcdrain(1), Err(EINTR));
        assert_eq!(tcsendbreak(1, 0), Err(EINTR));
        sigaction(SIGTTOU, Some(SigAction::handler(ignore_on_ttou, 0, SA_RESTART))).unwrap();
        assert_eq!(write(1, b"restart\n"), Ok(8));
        assert_eq!(write(1, b"ignore\n"), Ok(7));
        sigaction(SIGTTOU, Some(SigAction::DEFAULT)).unwrap();
        let bit = signal_bit(SIGTTOU);
        sigprocmask(SIG_BLOCK, bit).unwrap();
        assert_eq!(tcflush(0, TCIFLUSH), Ok(()));
        assert_eq!(tcdrain(1), Ok(()));
        assert_eq!(tcsendbreak(1, 0), Ok(()));
        assert_eq!(write(1, b"blocked\n"), Ok(8));
        sigprocmask(SIG_UNBLOCK, bit).unwrap();
        assert_eq!(write(1, b"resumed\n"), Ok(8));
        exit(0);
    }
    await_stop(writer, SIGTTOU);
    tcsetpgrp(0, writer).unwrap();
    kill(writer, SIGCONT).unwrap();
    assert_eq!(waitpid(writer, 0), Ok((writer, 0)));
    tcsetpgrp(0, shell).unwrap();
    tcsetattr(0, TCSANOW, &initial).unwrap();
}

extern "C" fn on_ttou(signal: i32) {
    assert_eq!(signal, SIGTTOU);
}

extern "C" fn ignore_on_ttou(signal: i32) {
    assert_eq!(signal, SIGTTOU);
    sigaction(SIGTTOU, Some(SigAction::IGNORE)).unwrap();
}

fn background_reader() {
    let reader = fork().unwrap();
    if reader == 0 {
        setpgid(0, 0).unwrap();
        let tty = open(b"/dev/tty", O_RDWR).unwrap();
        sigaction(SIGTTIN, Some(SigAction::IGNORE)).unwrap();
        assert_eq!(read(tty, &mut [0]), Err(EIO));
        sigaction(SIGTTIN, Some(SigAction::DEFAULT)).unwrap();
        let bit = signal_bit(SIGTTIN);
        sigprocmask(SIG_BLOCK, bit).unwrap();
        assert_eq!(read(tty, &mut [0]), Err(EIO));
        sigprocmask(SIG_UNBLOCK, bit).unwrap();
        let mut line = [0; 8];
        assert_eq!(read(tty, &mut line), Ok(4));
        assert_eq!(&line[..4], b"new\n");
        exit(0);
    }
    await_stop(reader, SIGTTIN);
    kill(reader, SIGCONT).unwrap();
    await_stop(reader, SIGTTIN);
    assert_eq!(write(1, b"reader resumed\n"), Ok(15));
    tcsetpgrp(0, reader).unwrap();
    kill(reader, SIGCONT).unwrap();
    assert_eq!(waitpid(reader, 0), Ok((reader, 0)));
}

#![no_std]
#![no_main]

use core::{ffi::c_char, ptr};
use dcpu32_user::{
    close, dup, fork, fstat, lseek, open, pipe, pipe2, read, rmdir, stat, umask, unlink, waitpid, write,
    EAGAIN, EBADF, EILSEQ, EINVAL, ENOENT, ENOSPC, EOVERFLOW, ESPIPE, O_NONBLOCK, O_RDWR, O_WRONLY,
    SEEK_CUR, SEEK_END, SEEK_SET,
    ffi::{
        __dcpu_errno_location, clearerr, fclose, fdopen, feof, ferror, fflush, fgetc, fgetpos, fgets,
        fileno, fmemopen, fopen, fputc, fread, freopen, fseek, fseeko, fsetpos, ftell, ftello, fwrite, rewind,
        dprintf, fgetwc, fgetws, fprintf, fputwc, fputws, fwide, mkdtemp, mkstemp,
        setvbuf, snprintf, tmpfile, ungetc, ungetwc, WEOF, _Exit,
    },
};

#[no_mangle]
extern "C" fn _start() -> ! {
    dcpu32_user::exit(run())
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    use core::fmt::Write;

    struct Diagnostic;
    impl Write for Diagnostic {
        fn write_str(&mut self, text: &str) -> core::fmt::Result {
            write(2, text.as_bytes()).map(|_| ()).map_err(|_| core::fmt::Error)
        }
    }

    let _ = writeln!(Diagnostic, "{info}");
    dcpu32_user::exit(127)
}

const FULL: i32 = 0;
const LINE: i32 = 1;
const NONE: i32 = 2;

extern "C" {
    fn pthread_cancel(thread: u32) -> i32;
}

fn run() -> i32 {
    unsafe {
        buffered_file();
        unlocked_stream();
        memory_streams();
        wide_streams();
        growing_memory_stream();
        growing_wide_memory_stream();
        append_and_reopen();
        reopen_existing_descriptor();
        file_mode_modifiers();
        pipe_streams();
        canceled_stream_input();
        canceled_stream_output();
        canceled_stream_open();
        process_streams();
        system_commands();
        abnormal_termination();
        assertion_diagnostic();
        quick_termination();
        formatted();
        wide_formatted();
        formatted_input();
        wide_formatted_input();
        localized_radix();
        localized_whitespace();
        signal_diagnostics();
        temporary_names();
        temporary_file_flags();
        temporary_stream();
        remove_entries();
        stream_capacity();
    }
    let message = b"stdio ok\n";
    i32::from(write(1, message) != Ok(message.len()))
}

unsafe fn canceled_stream_input() {
    use core::{ffi::c_void, sync::atomic::{AtomicBool, Ordering}};
    use dcpu32_user::{
        ffi::{flockfile, ftrylockfile, funlockfile, pthread_create, pthread_join, pthread_self},
        process::sched_yield,
    };

    static STARTED: AtomicBool = AtomicBool::new(false);
    extern "C" fn read_stream(argument: *mut c_void) -> *mut c_void {
        STARTED.store(true, Ordering::Release);
        let mut bytes = [0u8; 2];
        unsafe { fread(bytes.as_mut_ptr().cast(), 1, bytes.len(), argument.cast()) };
        argument
    }

    extern "C" fn read_buffered(argument: *mut c_void) -> *mut c_void {
        assert_eq!(unsafe { pthread_cancel(pthread_self()) }, 0);
        unsafe { fgetc(argument.cast()) };
        argument
    }

    let mut buffer = *b"xy";
    let stream = unsafe { fmemopen(buffer.as_mut_ptr().cast(), buffer.len(), c"r".as_ptr()) };
    assert!(!stream.is_null());
    assert_eq!(unsafe { fgetc(stream) }, i32::from(b'x'));
    let mut thread = 0;
    let mut returned = ptr::null_mut();
    assert_eq!(unsafe { pthread_create(&mut thread, ptr::null(), read_buffered, stream.cast()) }, 0);
    assert_eq!(unsafe { pthread_join(thread, &mut returned) }, 0);
    assert_eq!(returned as usize, usize::MAX);
    assert_eq!(unsafe { fgetc(stream) }, i32::from(b'y'));
    assert_eq!(unsafe { fclose(stream) }, 0);

    for hold_lock in [false, true] {
        let (reader, writer) = pipe().unwrap();
        let stream = unsafe { fdopen(reader, c"r".as_ptr()) };
        assert!(!stream.is_null());
        if hold_lock {
            unsafe { flockfile(stream) };
        }
        STARTED.store(false, Ordering::Relaxed);
        let mut thread = 0;
        assert_eq!(unsafe { pthread_create(&mut thread, ptr::null(), read_stream, stream.cast()) }, 0);
        while !STARTED.load(Ordering::Acquire) {
            sched_yield().unwrap();
        }
        if !hold_lock {
            while unsafe { ftrylockfile(stream) } == 0 {
                unsafe { funlockfile(stream) };
                sched_yield().unwrap();
            }
        }
        sched_yield().unwrap();
        assert_eq!(unsafe { pthread_cancel(thread) }, 0);
        let mut returned = ptr::null_mut();
        // Keep the pipe writer open and the contended lock held until join.
        // The worker has no other means of completing its current wait.
        assert_eq!(unsafe { pthread_join(thread, &mut returned) }, 0);
        assert_eq!(returned as usize, usize::MAX);
        if hold_lock {
            unsafe { funlockfile(stream) };
        }
        assert_eq!(unsafe { ftrylockfile(stream) }, 0);
        unsafe { funlockfile(stream) };
        assert_eq!(unsafe { ferror(stream) }, 0);
        assert_eq!(write(writer, b"z"), Ok(1));
        assert_eq!(unsafe { fgetc(stream) }, i32::from(b'z'));
        assert_eq!(unsafe { fclose(stream) }, 0);
        close(writer).unwrap();
    }
}

unsafe fn canceled_stream_output() {
    use core::ffi::c_void;
    use dcpu32_user::{
        ffi::{ftrylockfile, funlockfile, pthread_create, pthread_join},
        poll::{poll, PollFd, POLLOUT},
        process::sched_yield,
        readv, writev, PIPE_BUF,
    };

    extern "C" fn flush_one(stream: *mut c_void) -> *mut c_void {
        unsafe { fflush(stream.cast()) };
        stream
    }

    extern "C" fn flush_all(_: *mut c_void) -> *mut c_void {
        unsafe { fflush(ptr::null_mut()) };
        ptr::null_mut()
    }

    extern "C" fn read_and_flush(stream: *mut c_void) -> *mut c_void {
        unsafe { fgetc(stream.cast()) };
        stream
    }

    extern "C" fn close_and_flush(stream: *mut c_void) -> *mut c_void {
        unsafe { fclose(stream.cast()) };
        stream
    }

    let flushes: [extern "C" fn(*mut c_void) -> *mut c_void; 4] = [
        flush_one, flush_all, read_and_flush, close_and_flush,
    ];
    for (case, flush) in flushes.into_iter().enumerate() {
        let (reader, writer) = pipe().unwrap();
        let output = unsafe { fdopen(writer, c"w".as_ptr()) };
        assert!(!output.is_null());
        let mut buffer = [0u8; 3 * PIPE_BUF];
        assert_eq!(unsafe { setvbuf(output, buffer.as_mut_ptr().cast(), LINE, buffer.len()) }, 0);

        // Leave room for one atomic block of a flush larger than PIPE_BUF.
        let preload = [b'p'; 4096 - PIPE_BUF];
        assert_eq!(writev(writer, &[&preload]), Ok(preload.len()));
        let mut pending = [b'a'; PIPE_BUF + 1];
        pending[PIPE_BUF] = b'b';
        assert_eq!(unsafe { fwrite(pending.as_ptr().cast(), 1, pending.len(), output) }, pending.len());

        let (input_fd, input_writer) = pipe().unwrap();
        let input = unsafe { fdopen(input_fd, c"r".as_ptr()) };
        assert!(!input.is_null());
        assert_eq!(unsafe { setvbuf(input, ptr::null_mut(), NONE, 0) }, 0);
        assert_eq!(write(input_writer, b"z"), Ok(1));

        let mut thread = 0;
        let argument = if case == 2 { input } else { output };
        assert_eq!(unsafe { pthread_create(&mut thread, ptr::null(), flush, argument.cast()) }, 0);
        let mut watched = [PollFd { fd: writer, events: POLLOUT, revents: 0 }];
        while poll(&mut watched, 0).unwrap() != 0 { sched_yield().unwrap(); }
        // The first block reached the pipe. Keep it full through join.
        assert_eq!(unsafe { pthread_cancel(thread) }, 0);
        let mut returned = ptr::null_mut();
        assert_eq!(unsafe { pthread_join(thread, &mut returned) }, 0);
        assert_eq!(returned as usize, usize::MAX);
        let closed = case == 3;
        if closed {
            assert_eq!(close(writer), Err(EBADF));
        }
        for stream in [input, output].into_iter().take(if closed { 1 } else { 2 }) {
            assert_eq!(unsafe { ftrylockfile(stream) }, 0);
            unsafe { funlockfile(stream) };
            assert_eq!(unsafe { ferror(stream) }, 0);
        }

        let mut queued = [0; 4096];
        assert_eq!(readv(reader, &mut [&mut queued]), Ok(queued.len()));
        assert_eq!(queued[..preload.len()], preload);
        assert_eq!(queued[preload.len()..], [b'a'; PIPE_BUF]);
        let mut suffix = [0; 1];
        if !closed {
            assert_eq!(unsafe { fflush(output) }, 0);
            assert_eq!(unsafe { fclose(output) }, 0);
            assert_eq!(read(reader, &mut suffix), Ok(1));
            assert_eq!(suffix, *b"b");
        }
        assert_eq!(read(reader, &mut suffix), Ok(0));
        assert_eq!(unsafe { fgetc(input) }, i32::from(b'z'));
        assert_eq!(unsafe { fclose(input) }, 0);
        close(input_writer).unwrap();
        close(reader).unwrap();
    }
}

unsafe fn canceled_stream_open() {
    use core::{ffi::c_void, sync::atomic::{AtomicBool, Ordering}};
    use dcpu32_user::{
        fcntl, mkfifo, ENXIO, FD_CLOEXEC, F_GETFD, O_RDONLY,
        ffi::{pthread_create, pthread_join},
        process::sched_yield,
    };

    const FIFO: &core::ffi::CStr = c"/tmp/stdio-cancel-blocked.fifo";
    static STARTED: AtomicBool = AtomicBool::new(false);
    extern "C" fn open_reader(old: *mut c_void) -> *mut c_void {
        STARTED.store(true, Ordering::Release);
        unsafe {
            if old.is_null() {
                fopen(FIFO.as_ptr(), c"r".as_ptr()).cast()
            } else {
                freopen(FIFO.as_ptr(), c"r".as_ptr(), old.cast()).cast()
            }
        }
    }

    mkfifo(FIFO.to_bytes(), 0o600).unwrap();
    for reopen in [false, true] {
        let slot = unsafe { tmpfile() };
        assert!(!slot.is_null());
        let fd = unsafe { fileno(slot) };
        if !reopen {
            assert_eq!(unsafe { fclose(slot) }, 0);
        }
        STARTED.store(false, Ordering::Relaxed);
        let mut thread = 0;
        let old = if reopen { slot.cast() } else { ptr::null_mut() };
        assert_eq!(unsafe { pthread_create(&mut thread, ptr::null(), open_reader, old) }, 0);
        while !STARTED.load(Ordering::Acquire) {
            sched_yield().unwrap();
        }
        // Let the worker submit the pathname and reach the rendezvous.
        // There is no FIFO writer that could complete the open.
        for _ in 0..8 {
            sched_yield().unwrap();
        }
        if reopen {
            assert_eq!(fcntl(fd, F_GETFD, 0), Err(EBADF));
        }
        assert_eq!(unsafe { pthread_cancel(thread) }, 0);
        let mut returned = ptr::null_mut();
        assert_eq!(unsafe { pthread_join(thread, &mut returned) }, 0);
        assert_eq!(returned as usize, usize::MAX);

        assert_eq!(open(FIFO.to_bytes(), O_WRONLY | O_NONBLOCK), Err(ENXIO));
        let reused = unsafe { tmpfile() };
        assert_eq!(reused, slot);
        assert_eq!(unsafe { fileno(reused) }, fd);
        assert_eq!(unsafe { fclose(reused) }, 0);
    }

    let reader = open(FIFO.to_bytes(), O_RDONLY | O_NONBLOCK).unwrap();
    let writer = unsafe { fopen(FIFO.as_ptr(), c"we".as_ptr()) };
    assert!(!writer.is_null());
    assert_eq!(fcntl(unsafe { fileno(writer) }, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    assert_eq!(unsafe { fclose(writer) }, 0);
    close(reader).unwrap();
    unlink(FIFO.to_bytes()).unwrap();
}

unsafe fn stream_capacity() {
    use dcpu32_user::{config::SC_STREAM_MAX, ffi::{stdin, stdout, stderr, sysconf}, EMFILE};

    let child = fork().unwrap();
    if child == 0 {
        assert!(freopen(c"/tmp/no-stdio-capacity-file".as_ptr(), c"r".as_ptr(), stdin).is_null());
        assert_eq!(__dcpu_errno_location().read(), ENOENT as i32);
        assert_eq!(fclose(stdout), 0);
        assert_eq!(fclose(stderr), 0);

        let mut streams = [ptr::null_mut(); 32];
        let mut bytes = [[b'x']; 32];
        assert_eq!(sysconf(SC_STREAM_MAX), streams.len() as i32);
        for (stream, data) in streams.iter_mut().zip(&mut bytes) {
            *stream = fmemopen(data.as_mut_ptr().cast(), data.len(), c"r".as_ptr());
            assert!(!stream.is_null());
        }
        let mut extra = [b'y'];
        assert!(fmemopen(extra.as_mut_ptr().cast(), extra.len(), c"r".as_ptr()).is_null());
        assert_eq!(__dcpu_errno_location().read(), EMFILE as i32);
        for stream in streams {
            assert_eq!(fgetc(stream), b'x' as i32);
            assert_eq!(fclose(stream), 0);
        }
        let stream = fmemopen(extra.as_mut_ptr().cast(), extra.len(), c"r".as_ptr());
        assert!(!stream.is_null());
        assert_eq!(fgetc(stream), b'y' as i32);
        assert_eq!(fclose(stream), 0);
        _Exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
}

unsafe fn abnormal_termination() {
    use core::sync::atomic::{AtomicI32, Ordering::Relaxed};
    use dcpu32_user::{
        ffi::{abort, atexit},
        signal::{raise, sigaction, signal_bit, sigprocmask, SigAction, SIGABRT, SIGUSR1, SIG_BLOCK},
    };

    static HANDLER_PIPE: AtomicI32 = AtomicI32::new(-1);
    unsafe extern "C" fn normal_exit_only() {
        _Exit(99);
    }
    extern "C" fn record_abort(signal: i32) {
        if write(HANDLER_PIPE.load(Relaxed), &[signal as u8]) != Ok(1) {
            _Exit(98);
        }
    }
    extern "C" fn exit_from_handler(_: i32) {
        _Exit(27);
    }
    extern "C" fn abort_from_handler(_: i32) {
        if raise(SIGABRT).is_err() {
            _Exit(96);
        }
        abort();
    }

    let abort_mask = signal_bit(SIGABRT).unwrap();
    let (reader, writer) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(reader).unwrap();
        HANDLER_PIPE.store(writer, Relaxed);
        assert_eq!(atexit(Some(normal_exit_only)), 0);
        let stream = fopen(c"/tmp/abort-buffer".as_ptr(), c"wb".as_ptr());
        assert!(!stream.is_null());
        assert_eq!(setvbuf(stream, ptr::null_mut(), FULL, 64), 0);
        assert_eq!(fputc(i32::from(b'x'), stream), i32::from(b'x'));
        sigaction(SIGABRT, Some(SigAction::handler(record_abort, 0, 0))).unwrap();
        sigaction(SIGUSR1, Some(SigAction::handler(abort_from_handler, abort_mask, 0))).unwrap();
        raise(SIGUSR1).unwrap();
        _Exit(97);
    }
    close(writer).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, SIGABRT)));
    let mut signal = [0; 1];
    assert_eq!(read(reader, &mut signal), Ok(1));
    assert_eq!(signal, [SIGABRT as u8]);
    assert_eq!(read(reader, &mut signal), Ok(0));
    close(reader).unwrap();
    assert_eq!(stat(b"/tmp/abort-buffer").unwrap().st_size, 0);
    unlink(b"/tmp/abort-buffer").unwrap();

    for (action, status) in [
        (SigAction::DEFAULT, SIGABRT),
        (SigAction::IGNORE, SIGABRT),
        (SigAction::handler(exit_from_handler, 0, 0), 27 << 8),
    ] {
        let child = fork().unwrap();
        if child == 0 {
            sigprocmask(SIG_BLOCK, Some(abort_mask)).unwrap();
            sigaction(SIGABRT, Some(action)).unwrap();
            abort();
        }
        assert_eq!(waitpid(child, 0), Ok((child, status)));
    }
}

unsafe fn assertion_diagnostic() {
    use dcpu32_user::{dup2, ffi::{__dcpu_assert_fail, stderr}, signal::SIGABRT};

    unsafe fn fail_assertion() -> ! {
        __dcpu_assert_fail(
            c"value == 42".as_ptr(), c"probe.c".as_ptr(), 37, c"check_value".as_ptr(),
        );
    }

    let child = fork().unwrap();
    if child == 0 {
        let stream = freopen(c"/tmp/assertion".as_ptr(), c"wb".as_ptr(), stderr);
        assert!(!stream.is_null());
        assert_eq!(setvbuf(stream, ptr::null_mut(), FULL, 96), 0);
        fail_assertion();
    }
    assert_eq!(waitpid(child, 0), Ok((child, SIGABRT)));
    let fd = open(b"/tmp/assertion", dcpu32_user::O_RDONLY).unwrap();
    let mut buffer = [0; 96];
    let length = read(fd, &mut buffer).unwrap();
    assert_eq!(&buffer[..length], b"probe.c:37: check_value: Assertion `value == 42' failed.\n");
    close(fd).unwrap();
    unlink(b"/tmp/assertion").unwrap();

    let (reader, writer) = pipe().unwrap();
    close(reader).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(dup2(writer, 2), Ok(2));
        close(writer).unwrap();
        fail_assertion();
    }
    close(writer).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, SIGABRT)));
}

unsafe fn quick_termination() {
    use core::sync::atomic::{AtomicI32, Ordering::Relaxed};
    use dcpu32_user::ffi::{at_quick_exit, atexit, exit, quick_exit};

    static HANDLER_PIPE: AtomicI32 = AtomicI32::new(-1);
    fn record(byte: u8) {
        if write(HANDLER_PIPE.load(Relaxed), &[byte]) != Ok(1) {
            _Exit(98);
        }
    }
    unsafe extern "C" fn first() { record(b'A'); }
    unsafe extern "C" fn filler() { record(b'x'); }
    unsafe extern "C" fn added() { record(b'C'); }
    unsafe extern "C" fn last() {
        record(b'B');
        if at_quick_exit(Some(added)) != 0 {
            _Exit(97);
        }
    }
    unsafe extern "C" fn unexpected() { _Exit(99); }
    unsafe extern "C" fn stop() { _Exit(29); }

    let (reader, writer) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(reader).unwrap();
        HANDLER_PIPE.store(writer, Relaxed);
        assert_eq!(atexit(Some(unexpected)), 0);
        let stream = fopen(c"/tmp/quick-buffer".as_ptr(), c"wb".as_ptr());
        assert!(!stream.is_null());
        assert_eq!(setvbuf(stream, ptr::null_mut(), FULL, 64), 0);
        assert_eq!(fputc(i32::from(b'x'), stream), i32::from(b'x'));

        assert_eq!(at_quick_exit(Some(first)), 0);
        for _ in 0..30 {
            assert_eq!(at_quick_exit(Some(filler)), 0);
        }
        assert_eq!(at_quick_exit(Some(last)), 0);
        assert_ne!(at_quick_exit(Some(unexpected)), 0);
        quick_exit(0x12a);
    }
    close(writer).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0x2a << 8)));
    let mut order = [0; 33];
    assert_eq!(read(reader, &mut order), Ok(order.len()));
    assert_eq!(&order[..2], b"BC");
    assert_eq!(&order[2..32], &[b'x'; 30]);
    assert_eq!(order[32], b'A');
    let mut tail = [0];
    assert_eq!(read(reader, &mut tail), Ok(0));
    close(reader).unwrap();
    assert_eq!(stat(b"/tmp/quick-buffer").unwrap().st_size, 0);
    unlink(b"/tmp/quick-buffer").unwrap();

    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(at_quick_exit(Some(unexpected)), 0);
        assert_eq!(atexit(Some(stop)), 0);
        exit(28);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 29 << 8)));

    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(at_quick_exit(Some(unexpected)), 0);
        assert_eq!(at_quick_exit(Some(stop)), 0);
        quick_exit(30);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 29 << 8)));
}

unsafe fn unlocked_stream() {
    use dcpu32_user::ffi::{
        flockfile, ftrylockfile, funlockfile, getc_unlocked, getchar_unlocked, putc_unlocked,
        putchar_unlocked, stdin, stdout,
    };

    let stream = tmpfile();
    assert!(!stream.is_null());
    __dcpu_errno_location().write(EBADF as i32);
    flockfile(stream);
    assert_eq!(ftrylockfile(stream), 0);
    let child = fork().unwrap();
    if child == 0 {
        _Exit(i32::from(ftrylockfile(stream) != 0));
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));

    use core::sync::atomic::{AtomicU32, Ordering::{Acquire, Release}};
    static STEP: AtomicU32 = AtomicU32::new(0);
    extern "C" fn contend(argument: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
        let stream = argument.cast();
        unsafe {
            assert_ne!(ftrylockfile(stream), 0);
            STEP.store(1, Release);
            assert_eq!(fputc(90, stream), 90);
            STEP.store(2, Release);
        }
        argument
    }
    let mut thread = 0;
    assert_eq!(dcpu32_user::ffi::pthread_create(&mut thread, ptr::null(), contend, stream.cast()), 0);
    while STEP.load(Acquire) == 0 { dcpu32_user::process::sched_yield().unwrap(); }
    let saved_stdout = stdout;
    stdout = stream;
    let wrote = putchar_unlocked(0x141);
    stdout = saved_stdout;
    assert_eq!(wrote, i32::from(b'A'));
    funlockfile(stream);
    assert_eq!(putc_unlocked(0xff, stream), 0xff);
    funlockfile(stream);
    assert_eq!(dcpu32_user::ffi::pthread_join(thread, ptr::null_mut()), 0);
    assert_eq!(STEP.load(Acquire), 2);
    assert_eq!(__dcpu_errno_location().read(), EBADF as i32);

    assert_eq!(fseek(stream, 0, SEEK_SET as i32), 0);
    flockfile(stream);
    let saved_stdin = stdin;
    stdin = stream;
    let read = getchar_unlocked();
    stdin = saved_stdin;
    assert_eq!(read, i32::from(b'A'));
    assert_eq!(getc_unlocked(stream), 0xff);
    assert_eq!(getc_unlocked(stream), 90);
    assert_eq!(getc_unlocked(stream), -1);
    assert_ne!(feof(stream), 0);
    assert_eq!(ferror(stream), 0);
    funlockfile(stream);
    assert_eq!(fclose(stream), 0);
}

unsafe fn wide_streams() {
    let path = c"/tmp/wide-stdio";
    let stream = fopen(path.as_ptr(), c"w+".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(fwide(stream, 0), 0);
    assert_eq!(fputws([65, 255, 10, 0].as_ptr(), stream), 0);
    assert!(fwide(stream, -1) > 0);
    assert_eq!(fputwc(0, stream), 0);
    assert_eq!(fputwc(256, stream), WEOF);
    assert_eq!(__dcpu_errno_location().read(), EILSEQ as i32);
    assert_ne!(ferror(stream), 0);
    rewind(stream);
    assert_eq!(ferror(stream), 0);
    assert_eq!(fgetc(stream), -1);
    assert_eq!(__dcpu_errno_location().read(), EINVAL as i32);
    clearerr(stream);
    let mut line = [9; 6];
    assert_eq!(fgetws(line.as_mut_ptr(), line.len() as i32, stream), line.as_mut_ptr());
    assert_eq!(line, [65, 255, 10, 0, 9, 9]);
    assert_eq!(fgetwc(stream), 0);
    assert_eq!(fgetwc(stream), WEOF);
    assert_ne!(feof(stream), 0);
    assert_eq!(ungetwc(WEOF, stream), WEOF);
    assert_ne!(feof(stream), 0);
    assert_eq!(ungetwc(255, stream), 255);
    assert_eq!(feof(stream), 0);
    assert_eq!(fgetwc(stream), 255);
    assert_eq!(ftell(stream), 4);
    assert_eq!(fgetwc(stream), WEOF);

    assert_eq!(freopen(path.as_ptr(), c"r".as_ptr(), stream), stream);
    assert_eq!(fwide(stream, 0), 0);
    let mut bytes = [0u8; 4];
    assert_eq!(fread(bytes.as_mut_ptr().cast(), 1, 4, stream), 4);
    assert_eq!(bytes, [65, 255, 10, 0]);
    assert!(fwide(stream, 1) < 0);
    assert_eq!(fclose(stream), 0);
    unlink(path.to_bytes()).unwrap();

    let mut output = ptr::null_mut();
    let mut length = 0;
    let stream = dcpu32_user::ffi::open_memstream(&mut output, &mut length);
    assert!(!stream.is_null());
    assert!(fwide(stream, 1) < 0);
    assert_eq!(fclose(stream), 0);
    dcpu32_user::ffi::free(output.cast());
}

unsafe fn memory_streams() {
    let mut buffer = *b"a\0bc!";
    let mut readback = [0; 4];
    let stream = fmemopen(buffer.as_mut_ptr().cast(), 4, c"rb".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(fileno(stream), -1);
    assert_eq!(__dcpu_errno_location().read(), EBADF as i32);
    assert_eq!(fread(readback.as_mut_ptr().cast(), 1, 4, stream), 4);
    assert_eq!(&readback, b"a\0bc");
    assert_eq!(fgetc(stream), -1);
    assert_ne!(feof(stream), 0);
    assert_eq!(fseek(stream, -2, SEEK_END as i32), 0);
    assert_eq!(fgetc(stream), b'b' as i32);
    assert_eq!(fclose(stream), 0);
    assert_eq!(&buffer, b"a\0bc!");

    let stream = fmemopen(buffer.as_mut_ptr().cast(), 4, c"r+b".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(fseek(stream, -1, SEEK_END as i32), 0);
    assert_eq!(fputc(b'X' as i32, stream), b'X' as i32);
    assert_eq!(fclose(stream), 0);
    assert_eq!(&buffer, b"a\0bX!");

    let mut buffer = [b'#'; 8];
    let stream = fmemopen(buffer.as_mut_ptr().cast(), 7, c"w+".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(buffer[0], 0);
    assert_eq!(fseek(stream, 3, SEEK_SET as i32), 0);
    assert_eq!(fwrite(b"xy".as_ptr().cast(), 1, 2, stream), 2);
    assert_eq!(ftell(stream), 5);
    assert_eq!(fflush(ptr::null_mut()), 0);
    assert_eq!(&buffer, b"\0\0\0xy\0##");
    assert_eq!(fseek(stream, -1, SEEK_SET as i32), -1);
    assert_eq!(fseek(stream, 8, SEEK_SET as i32), -1);
    assert_eq!(ftell(stream), 5);
    assert_eq!(fseek(stream, -1, SEEK_END as i32), 0);
    assert_eq!(fgetc(stream), b'y' as i32);
    assert_eq!(fclose(stream), 0);

    let mut buffer = *b"ab\0****";
    let stream = fmemopen(buffer.as_mut_ptr().cast(), buffer.len(), c"ab+".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(ftell(stream), 2);
    rewind(stream);
    assert_eq!(fgetc(stream), b'a' as i32);
    assert_eq!(fseek(stream, 0, SEEK_CUR as i32), 0);
    assert_eq!(fputc(b'c' as i32, stream), b'c' as i32);
    assert_eq!(ftell(stream), 3);
    assert_eq!(fclose(stream), 0);
    assert_eq!(&buffer, b"abc\0***");

    let mut capacity = *b"###";
    let stream = fmemopen(capacity.as_mut_ptr().cast(), 2, c"w".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(fwrite(b"abc".as_ptr().cast(), 1, 3, stream), 3);
    assert_eq!(fflush(stream), -1);
    assert_eq!(__dcpu_errno_location().read(), ENOSPC as i32);
    assert_ne!(ferror(stream), 0);
    assert_eq!(fclose(stream), -1);
    assert_eq!(&capacity, b"ab#");

    let stream = fmemopen(ptr::null_mut(), 16, c"w+".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(fprintf(stream, c"%s:%d".as_ptr(), c"data".as_ptr(), 42i32), 7);
    rewind(stream);
    assert_eq!(fread(readback.as_mut_ptr().cast(), 1, 4, stream), 4);
    assert_eq!(&readback, b"data");
    assert_eq!(freopen(c"/tmp/stream-reopened".as_ptr(), c"w".as_ptr(), stream), stream);
    assert!(fileno(stream) >= 3);
    assert_eq!(fclose(stream), 0);
    unlink(b"/tmp/stream-reopened").unwrap();

    let stream = fmemopen(capacity.as_mut_ptr().cast(), 0, c"r".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(fgetc(stream), -1);
    assert_ne!(feof(stream), 0);
    assert_eq!(fclose(stream), 0);
    assert!(fmemopen(ptr::null_mut(), 8, c"r".as_ptr()).is_null());
    assert_eq!(__dcpu_errno_location().read(), EINVAL as i32);
    assert!(fmemopen(capacity.as_mut_ptr().cast(), 3, c"wx".as_ptr()).is_null());
    assert_eq!(&capacity, b"ab#");
}

unsafe fn growing_wide_memory_stream() {
    use dcpu32_user::ffi::{free, open_wmemstream, Wchar};

    let mut buffer: *mut Wchar = ptr::null_mut();
    let mut length = usize::MAX;
    assert!(open_wmemstream(ptr::null_mut(), &mut length).is_null());
    assert_eq!(__dcpu_errno_location().read(), EINVAL as i32);
    assert_eq!(length, usize::MAX);
    let stream = open_wmemstream(&mut buffer, &mut length);
    assert!(!stream.is_null());
    assert!(fwide(stream, -1) > 0);
    assert_eq!(fflush(ptr::null_mut()), 0);
    assert_eq!(length, 0);
    assert!(!buffer.is_null());
    assert_eq!(buffer.read(), 0);

    assert_eq!(fputws([0x401, 0x10348, 0].as_ptr(), stream), 0);
    assert_eq!(fputwc(0, stream), 0);
    assert_eq!(fputwc(0x20ac, stream), 0x20ac);
    assert_eq!(ftello(stream), 4);
    assert_eq!(fseek(stream, 1, SEEK_SET as i32), 0);
    assert_eq!(fputwc(0x03a9, stream), 0x03a9);
    assert_eq!(fflush(stream), 0);
    assert_eq!(length, 2);
    assert_eq!(core::slice::from_raw_parts(buffer, 5), &[0x401, 0x03a9, 0, 0x20ac, 0]);

    let mut saved = 0;
    assert_eq!(fgetpos(stream, &mut saved), 0);
    assert_eq!(fseeko(stream, 0, SEEK_END as i32), 0);
    assert_eq!(ftello(stream), 4);
    assert_eq!(fsetpos(stream, &saved), 0);
    assert_eq!(ftello(stream), 2);

    let last_position = (isize::MAX as i64 / core::mem::size_of::<Wchar>() as i64) - 1;
    assert_eq!(fseeko(stream, last_position, SEEK_SET as i32), 0);
    assert_eq!(fputwc(0x20ac, stream), WEOF);
    assert_eq!(__dcpu_errno_location().read(), EOVERFLOW as i32);
    assert_ne!(ferror(stream), 0);
    assert_eq!(ftello(stream), last_position);
    clearerr(stream);
    assert_eq!(fseeko(stream, 1024, SEEK_SET as i32), 0);
    assert_eq!(fflush(stream), 0);
    assert_eq!(length, 4);
    assert_eq!(fputwc(0x1f642, stream), 0x1f642);
    assert_eq!(fclose(stream), 0);
    assert_eq!(length, 1025);
    let result = core::slice::from_raw_parts(buffer, length + 1);
    assert_eq!(&result[..4], &[0x401, 0x03a9, 0, 0x20ac]);
    assert!(result[4..1024].iter().all(|&wc| wc == 0));
    assert_eq!(&result[1024..], &[0x1f642, 0]);
    free(buffer.cast());
}

unsafe fn growing_memory_stream() {
    use dcpu32_user::ffi::{free, open_memstream};

    let mut buffer: *mut c_char = ptr::null_mut();
    let mut length = usize::MAX;
    assert!(open_memstream(ptr::null_mut(), &mut length).is_null());
    assert_eq!(__dcpu_errno_location().read(), EINVAL as i32);
    assert_eq!(length, usize::MAX);

    let stream = open_memstream(&mut buffer, &mut length);
    assert!(!stream.is_null());
    assert_eq!(fflush(ptr::null_mut()), 0);
    assert_eq!(length, 0);
    assert!(!buffer.is_null());
    assert_eq!(*buffer, 0);
    assert_eq!(fileno(stream), -1);
    assert_eq!(__dcpu_errno_location().read(), EBADF as i32);

    let content = b"hello\0world";
    assert_eq!(fwrite(content.as_ptr().cast(), 1, content.len(), stream), content.len());
    assert_eq!(fflush(stream), 0);
    assert_eq!(length, content.len());
    assert_eq!(fseeko(stream, 2, SEEK_SET as i32), 0);
    assert_eq!(fputc(b'!' as i32, stream), b'!' as i32);
    assert_eq!(fflush(stream), 0);
    assert_eq!(length, 3);
    assert_eq!(core::slice::from_raw_parts(buffer.cast::<u8>(), 12), b"he!lo\0world\0");

    assert_eq!(fseeko(stream, 0, SEEK_END as i32), 0);
    assert_eq!(ftello(stream), 11);
    assert_eq!(fseeko(stream, 2048, SEEK_SET as i32), 0);
    assert_eq!(fflush(stream), 0);
    assert_eq!(length, 11);
    assert_eq!(fputc(b'Z' as i32, stream), b'Z' as i32);
    assert_eq!(fclose(stream), 0);
    assert_eq!(length, 2049);
    let bytes = core::slice::from_raw_parts(buffer.cast::<u8>(), length + 1);
    assert_eq!(&bytes[..11], b"he!lo\0world");
    assert!(bytes[11..2048].iter().all(|&byte| byte == 0));
    assert_eq!(&bytes[2048..], b"Z\0");

    let file = fopen(c"/tmp/memstream-copy".as_ptr(), c"wb+".as_ptr());
    assert!(!file.is_null());
    assert_eq!(fwrite(buffer.cast(), 1, length, file), length);
    rewind(file);
    let mut readback = [0; 2049];
    assert_eq!(fread(readback.as_mut_ptr().cast(), 1, length, file), length);
    assert_eq!(&readback, &bytes[..length]);
    assert_eq!(fclose(file), 0);
    unlink(b"/tmp/memstream-copy").unwrap();
    free(buffer.cast());

    let stream = open_memstream(&mut buffer, &mut length);
    assert!(!stream.is_null());
    assert_eq!(setvbuf(stream, ptr::null_mut(), FULL, 32), 0);
    assert_eq!(fwrite(content.as_ptr().cast(), 1, content.len(), stream), content.len());
    assert_eq!(fseeko(stream, 2, SEEK_SET as i32), 0);
    assert_eq!(fclose(stream), 0);
    assert_eq!(length, 2);
    assert_eq!(core::slice::from_raw_parts(buffer.cast::<u8>(), 12), b"hello\0world\0");
    free(buffer.cast());
}

unsafe fn process_streams() {
    use dcpu32_user::{fcntl, ECHILD, FD_CLOEXEC, F_GETFD, ffi::{pclose, popen, setenv, unsetenv}};

    assert!(popen(c"exit 0".as_ptr(), c"rw".as_ptr()).is_null());
    assert_eq!(__dcpu_errno_location().read(), EINVAL as i32);
    assert_eq!(setenv(c"POPEN_MARK".as_ptr(), c"kept".as_ptr(), 1), 0);

    let reader = popen(
        c"test \"$POPEN_MARK\" = kept && /bin/echo read; exit 23".as_ptr(),
        c"re".as_ptr(),
    );
    assert!(!reader.is_null());
    assert_eq!(fcntl(fileno(reader), F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    let mut buffer = [0; 8];
    assert_eq!(fread(buffer.as_mut_ptr().cast(), 1, buffer.len(), reader), 5);
    assert_eq!(&buffer[..5], b"read\n");
    assert_eq!(pclose(reader), 23 << 8);
    assert_eq!(unsetenv(c"POPEN_MARK".as_ptr()), 0);

    let bytes = b"a\0b\n";
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(fclose(dcpu32_user::ffi::stdin), 0);
        let writer = popen(c"/bin/cat >/tmp/popen-copy".as_ptr(), c"w".as_ptr());
        assert!(!writer.is_null());
        assert_eq!(fcntl(fileno(writer), F_GETFD, 0), Ok(0));
        // The second shell must not inherit the pipe in stdin's freed FILE slot.
        let other = popen(c"read line; exit 17".as_ptr(), c"we".as_ptr());
        assert!(!other.is_null());
        assert_eq!(fwrite(bytes.as_ptr().cast(), 1, bytes.len(), writer), bytes.len());
        assert_eq!(pclose(writer), 0);
        assert_eq!(pclose(other), 17 << 8);
        _Exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));

    let file = fopen(c"/tmp/popen-copy".as_ptr(), c"rb".as_ptr());
    assert!(!file.is_null());
    assert_eq!(fread(buffer.as_mut_ptr().cast(), 1, buffer.len(), file), bytes.len());
    assert_eq!(&buffer[..bytes.len()], bytes);
    assert_eq!(fclose(file), 0);
    unlink(b"/tmp/popen-copy").unwrap();

    let reaped = popen(c"exit 7".as_ptr(), c"r".as_ptr());
    assert!(!reaped.is_null());
    assert_eq!(waitpid(-1, 0).unwrap().1, 7 << 8);
    let fd = fileno(reaped);
    assert_eq!(pclose(reaped), -1);
    assert_eq!(__dcpu_errno_location().read(), ECHILD as i32);
    assert_eq!(fcntl(fd, F_GETFD, 0), Err(EBADF));
}

unsafe fn system_commands() {
    use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
    use dcpu32_user::{
        ffi::system, getpid,
        signal::{raise, sigaction, signal_bit, sigprocmask, SigAction, SIGCHLD, SIGINT, SIGQUIT,
                 SIGUSR1, SIG_SETMASK},
    };

    static OBSERVED: AtomicU32 = AtomicU32::new(0);
    const CHILD_BLOCKED: u32 = 1 << 31;
    extern "C" fn observe(signal: i32) {
        let mut bits = signal_bit(signal).unwrap();
        if signal == SIGUSR1
            && sigprocmask(SIG_SETMASK, None).unwrap() & signal_bit(SIGCHLD).unwrap() != 0
        {
            bits |= CHILD_BLOCKED;
        }
        OBSERVED.fetch_or(bits, Relaxed);
    }

    assert_eq!(system(ptr::null()), 1);
    assert_eq!(system(c"exit 37".as_ptr()), 37 << 8);

    let mask = sigprocmask(SIG_SETMASK, None).unwrap();
    let handler = SigAction::handler(observe, 0, 0);
    let old_interrupt = sigaction(SIGINT, Some(handler)).unwrap();
    let old_quit = sigaction(SIGQUIT, Some(handler)).unwrap();
    let old_user = sigaction(SIGUSR1, Some(handler)).unwrap();

    let child = fork().unwrap();
    if child == 0 {
        _Exit(42);
    }
    let pid = getpid().unwrap();
    let mut command = [0; 192];
    let length = snprintf(
        command.as_mut_ptr(), command.len(),
        c"kill -INT %u; kill -QUIT %u; kill -USR1 %u; /bin/echo complete >/tmp/system-copy; kill -INT $$; exit 31".as_ptr(),
        pid, pid, pid,
    );
    assert!((0..command.len() as i32).contains(&length));
    assert_eq!(system(command.as_ptr()), SIGINT);
    assert_eq!(OBSERVED.load(Relaxed), signal_bit(SIGUSR1).unwrap() | CHILD_BLOCKED);
    assert_eq!(sigprocmask(SIG_SETMASK, None).unwrap(), mask);
    raise(SIGINT).unwrap();
    raise(SIGQUIT).unwrap();
    assert_eq!(
        OBSERVED.load(Relaxed),
        signal_bit(SIGUSR1).unwrap() | CHILD_BLOCKED
            | signal_bit(SIGINT).unwrap() | signal_bit(SIGQUIT).unwrap(),
    );
    assert_eq!(waitpid(child, 0), Ok((child, 42 << 8)));
    sigaction(SIGINT, Some(old_interrupt)).unwrap();
    sigaction(SIGUSR1, Some(old_user)).unwrap();
    sigaction(SIGQUIT, Some(SigAction::IGNORE)).unwrap();
    assert_eq!(system(c"kill -QUIT $$; exit 31".as_ptr()), 31 << 8);
    assert!(sigaction(SIGQUIT, None).unwrap().is_ignored());
    sigaction(SIGQUIT, Some(old_quit)).unwrap();

    let file = fopen(c"/tmp/system-copy".as_ptr(), c"rb".as_ptr());
    assert!(!file.is_null());
    let mut bytes = [0; 16];
    assert_eq!(fread(bytes.as_mut_ptr().cast(), 1, bytes.len(), file), 9);
    assert_eq!(&bytes[..9], b"complete\n");
    assert_eq!(fclose(file), 0);
    unlink(b"/tmp/system-copy").unwrap();
}

unsafe fn temporary_names() {
    use core::ffi::CStr;
    use dcpu32_user::{ENOENT, ffi::tmpnam, lstat, stat::{S_IFLNK, S_IFMT}, symlink};

    let library = tmpnam(ptr::null_mut());
    assert!(!library.is_null());
    let first = *library.cast::<[u8; 21]>();
    assert_eq!(lstat(CStr::from_ptr(library).to_bytes()), Err(ENOENT));

    // The following candidate is occupied by a dangling symlink.
    let mut blocked = first;
    assert_eq!(blocked[19], b'0');
    blocked[19] = b'1';
    symlink(b"/tmp/tmpnam-missing-target", &blocked[..20]).unwrap();
    assert_eq!(lstat(&blocked[..20]).unwrap().st_mode & S_IFMT, S_IFLNK);

    let mut owned = [0x5a_u8; 22];
    let name = owned.as_mut_ptr().cast();
    assert_eq!(tmpnam(name), name);
    let next = CStr::from_ptr(name).to_bytes();
    assert_ne!(next, &first[..20]);
    assert_ne!(next, &blocked[..20]);
    assert_eq!(lstat(next), Err(ENOENT));
    assert_eq!(owned[21], 0x5a);
    assert_eq!(CStr::from_ptr(library).to_bytes(), &first[..20]);
    assert_eq!(tmpnam(ptr::null_mut()), library);
    assert_ne!(CStr::from_ptr(library).to_bytes(), next);
    unlink(&blocked[..20]).unwrap();

    let mut invalid = *b"/tmp/XXXXX\0";
    assert_eq!(mkstemp(invalid.as_mut_ptr().cast()), -1);
    assert_eq!(__dcpu_errno_location().read(), EINVAL as i32);
    assert_eq!(&invalid, b"/tmp/XXXXX\0");
    let mut absent = *b"/tmp/missing/a-XXXXXX\0";
    assert!(mkdtemp(absent.as_mut_ptr().cast()).is_null());
    assert_eq!(__dcpu_errno_location().read(), ENOENT as i32);
    assert_eq!(&absent, b"/tmp/missing/a-XXXXXX\0");

    let old_mask = umask(0).unwrap();
    let mut directory = *b"/tmp/stdio-dir-XXXXXX\0";
    let name = directory.as_mut_ptr().cast();
    assert_eq!(mkdtemp(name), name);
    let directory = &directory[..directory.len() - 1];
    assert_eq!(stat(directory).unwrap().st_mode & 0o777, 0o700);
    rmdir(directory).unwrap();

    let mut path = *b"/tmp/stdio-file-XXXXXX\0";
    let (receiver, sender) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(receiver).unwrap();
        let fd = mkstemp(path.as_mut_ptr().cast());
        assert!(fd >= 0);
        close(fd).unwrap();
        assert_eq!(write(sender, &path), Ok(path.len()));
        _Exit(0);
    }
    close(sender).unwrap();
    let fd = mkstemp(path.as_mut_ptr().cast());
    assert!(fd >= 0);
    assert_eq!(fstat(fd).unwrap().st_mode & 0o777, 0o600);
    assert_eq!(write(fd, b"x"), Ok(1));
    lseek(fd, 0, SEEK_SET).unwrap();
    let mut byte = [0u8];
    assert_eq!(read(fd, &mut byte), Ok(1));
    assert_eq!(byte, *b"x");
    close(fd).unwrap();

    let mut child_path = [0; b"/tmp/stdio-file-XXXXXX\0".len()];
    assert_eq!(read(receiver, &mut child_path), Ok(child_path.len()));
    close(receiver).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_ne!(path, child_path);
    unlink(&path[..path.len() - 1]).unwrap();
    unlink(&child_path[..child_path.len() - 1]).unwrap();
    umask(old_mask).unwrap();
}

unsafe fn temporary_file_flags() {
    use dcpu32_user::{
        fcntl, FD_CLOEXEC, FD_CLOFORK, F_GETFD, F_GETFL, O_ACCMODE, O_APPEND, O_CLOEXEC,
        O_CLOFORK, O_DSYNC, O_SYNC, ffi::mkostemp,
    };

    let mut path = *b"/tmp/stdio-flags-XXXXXX\0";
    assert_eq!(mkostemp(path.as_mut_ptr().cast(), O_WRONLY as i32), -1);
    assert_eq!(__dcpu_errno_location().read(), EINVAL as i32);
    assert_eq!(&path, b"/tmp/stdio-flags-XXXXXX\0");

    let flags = O_APPEND | O_CLOEXEC | O_CLOFORK | O_DSYNC;
    let fd = mkostemp(path.as_mut_ptr().cast(), flags as i32);
    assert!(fd >= 0);
    assert_eq!(fcntl(fd, F_GETFD, 0), Ok((FD_CLOEXEC | FD_CLOFORK) as i32));
    let status = fcntl(fd, F_GETFL, 0).unwrap() as u32;
    assert_eq!(status & (O_ACCMODE | O_APPEND | O_DSYNC), O_RDWR | O_APPEND | O_DSYNC);
    assert_eq!(write(fd, b"a"), Ok(1));
    assert_eq!(lseek(fd, 0, SEEK_SET), Ok(0));
    assert_eq!(write(fd, b"b"), Ok(1));
    assert_eq!(lseek(fd, 0, SEEK_SET), Ok(0));
    let mut bytes = [0; 2];
    assert_eq!(read(fd, &mut bytes), Ok(2));
    assert_eq!(&bytes, b"ab");
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(fcntl(fd, F_GETFD, 0), Err(EBADF));
        _Exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(fd).unwrap();
    unlink(&path[..path.len() - 1]).unwrap();

    let mut path = *b"/tmp/stdio-sync-XXXXXX";
    let fd = dcpu32_user::temporary::mkostemp(&mut path, O_SYNC).unwrap();
    let status = fcntl(fd, F_GETFL, 0).unwrap() as u32;
    assert_eq!(status & O_SYNC, O_SYNC);
    assert_eq!(write(fd, b"sync"), Ok(4));
    close(fd).unwrap();
    unlink(&path).unwrap();
}

unsafe fn temporary_stream() {
    use dcpu32_user::{dirent::DirEntry, read_dir, EMFILE, O_RDONLY};
    use dcpu32_user::resource::{getrlimit, setrlimit, Rlimit, RLIMIT_NOFILE};

    let mask = umask(0).unwrap();
    extern "C" fn create(_: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
        let stream = tmpfile();
        assert!(!stream.is_null());
        unsafe { assert_eq!(fputc(65, stream), 65); }
        stream.cast()
    }
    let initial = dcpu32_user::statvfs(b"/tmp").unwrap();
    // A failed open must relinquish its reservation even before a FILE exists.
    for _ in 0..64 {
        assert!(fdopen(-1, c"r".as_ptr()).is_null());
        assert_eq!(__dcpu_errno_location().read(), EBADF as i32);
    }
    let mut thread = 0;
    assert_eq!(dcpu32_user::ffi::pthread_create(&mut thread, ptr::null(), create, ptr::null_mut()), 0);
    let b = tmpfile();
    assert!(!b.is_null());
    let mut returned = ptr::null_mut();
    assert_eq!(dcpu32_user::ffi::pthread_join(thread, &mut returned), 0);
    let a = returned.cast::<dcpu32_user::ffi::File>();
    assert!(!a.is_null());
    assert_ne!(a, b);
    assert_eq!(fseek(a, 0, SEEK_SET as i32), 0);
    assert_eq!(fgetc(a), 65);
    assert_eq!(fseek(a, 0, SEEK_SET as i32), 0);
    let fd = fileno(a);
    let info = fstat(fd).unwrap();
    assert_eq!(info.st_mode & 0o777, 0o600);
    assert_eq!(info.st_nlink, 0);
    assert_eq!(fstat(fileno(b)).unwrap().st_nlink, 0);
    assert_ne!(info.st_ino, fstat(fileno(b)).unwrap().st_ino);
    assert_eq!(fclose(b), 0);
    umask(mask).unwrap();

    let data = b"abc\0def";
    assert_eq!(fwrite(data.as_ptr().cast(), 1, data.len(), a), data.len());
    assert_eq!(fseek(a, 0, SEEK_SET as i32), 0);
    let mut buffer = [0; 7];
    assert_eq!(fread(buffer.as_mut_ptr().cast(), 1, buffer.len(), a), buffer.len());
    assert_eq!(&buffer, data);
    let alias = dup(fd).unwrap();
    assert_eq!(fclose(a), 0);
    assert_eq!(fstat(fd), Err(EBADF));
    assert_eq!(fstat(alias).unwrap().st_nlink, 0);
    lseek(alias, 0, SEEK_SET).unwrap();
    assert_eq!(read(alias, &mut buffer), Ok(buffer.len()));
    assert_eq!(&buffer, data);
    close(alias).unwrap();
    assert_eq!(dcpu32_user::statvfs(b"/tmp"), Ok(initial));

    let dir = open(b"/tmp", O_RDONLY).unwrap();
    let limit = getrlimit(RLIMIT_NOFILE).unwrap();
    setrlimit(RLIMIT_NOFILE, Rlimit { rlim_cur: 3, ..limit }).unwrap();
    assert!(tmpfile().is_null());
    assert_eq!(__dcpu_errno_location().read(), EMFILE as i32);
    setrlimit(RLIMIT_NOFILE, limit).unwrap();
    let mut entry = [DirEntry::EMPTY];
    while read_dir(dir, &mut entry, 0).unwrap() != 0 {
        assert!(!entry[0].name().starts_with(b".tmpfile-"));
    }
    close(dir).unwrap();
}

unsafe fn remove_entries() {
    use dcpu32_user::{mkdir, symlink, EBUSY, ENOTDIR, ENOTEMPTY};
    use dcpu32_user::ffi::remove;

    let dir = b"/tmp/remove-probe";
    let dir_c = c"/tmp/remove-probe";
    let file_c = c"/tmp/remove-probe/file";
    let link_c = c"/tmp/remove-link";
    mkdir(dir, 0o700).unwrap();
    let stream = fopen(file_c.as_ptr(), c"wb+".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(fputc(b'X' as i32, stream), b'X' as i32);
    assert_eq!(fflush(stream), 0);
    assert_eq!(remove(dir_c.as_ptr()), -1);
    assert_eq!(__dcpu_errno_location().read(), ENOTEMPTY as i32);

    symlink(dir, link_c.to_bytes()).unwrap();
    assert_eq!(remove(c"/tmp/remove-link/".as_ptr()), -1);
    assert_eq!(__dcpu_errno_location().read(), ENOTDIR as i32);
    assert_eq!(remove(link_c.as_ptr()), 0);
    assert!(stat(file_c.to_bytes()).is_ok());
    assert_eq!(stat(link_c.to_bytes()), Err(ENOENT));
    assert_eq!(dcpu32_user::remove(file_c.to_bytes()), Ok(()));
    assert_eq!(stat(file_c.to_bytes()), Err(ENOENT));
    assert_eq!(fstat(fileno(stream)).unwrap().st_nlink, 0);
    assert_eq!(fseek(stream, 0, SEEK_SET as i32), 0);
    assert_eq!(fgetc(stream), b'X' as i32);
    assert_eq!(fclose(stream), 0);
    assert_eq!(remove(c"/tmp/remove-probe/.".as_ptr()), -1);
    assert_eq!(__dcpu_errno_location().read(), EINVAL as i32);
    assert_eq!(remove(c"/tmp/remove-probe/".as_ptr()), 0);
    assert_eq!(remove(dir_c.as_ptr()), -1);
    assert_eq!(__dcpu_errno_location().read(), ENOENT as i32);
    assert_eq!(remove(c"/tmp".as_ptr()), -1);
    assert_eq!(__dcpu_errno_location().read(), EBUSY as i32);
}

unsafe fn formatted() {
    let mut bytes = [0u8; 64];
    let address = bytes.as_mut_ptr().cast();
    let mut count = -1i16;
    let length = snprintf(
        address, bytes.len(), c"%3$*2$.*1$f:%4$lld:%5$.2s%6$hn".as_ptr(),
        2i32, 6i32, 2.5f64, -4_294_967_297i64, b"abc".as_ptr(), &mut count as *mut i16,
    );
    let expected = b"  2.50:-4294967297:ab";
    assert_eq!(length, expected.len() as i32);
    assert_eq!(i32::from(count), length);
    assert_eq!(&bytes[..length as usize], expected);
    assert_eq!(bytes[length as usize], 0);
    assert_eq!(snprintf(address, 4, c"%+07.1f".as_ptr(), -0.0f64), 7);
    assert_eq!(&bytes[..4], b"-00\0");
    assert_eq!(snprintf(ptr::null_mut(), 0, c"%*d".as_ptr(), i32::MAX, 1i32), i32::MAX);
    assert_eq!(snprintf(ptr::null_mut(), 0, c"%*d!".as_ptr(), i32::MAX, 1i32), -1);
    assert_eq!(__dcpu_errno_location().read(), EOVERFLOW as i32);
    assert_eq!(snprintf(address, bytes.len(), c"%.2ls".as_ptr(), [65i32, 66].as_ptr()), 2);
    assert_eq!(&bytes[..3], b"AB\0");
    assert_eq!(snprintf(address, bytes.len(), c"%C:%.2S".as_ptr(), 67i32, [65i32, 66].as_ptr()), 4);
    assert_eq!(&bytes[..5], b"C:AB\0");
    assert_eq!(snprintf(address, bytes.len(), c"%lc:%.2ls".as_ptr(), 0xffi32, [0x80i32, 0xfe].as_ptr()), 4);
    assert_eq!(&bytes[..5], b"\xff:\x80\xfe\0");
    assert_eq!(snprintf(address, bytes.len(), c"%lc".as_ptr(), 0x100i32), -1);
    assert_eq!(__dcpu_errno_location().read(), EILSEQ as i32);

    let stream = fopen(c"/tmp/formatted".as_ptr(), c"w+".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(fprintf(stream, c"%#x %.0e".as_ptr(), 16u32, 25.0f64), 10);
    assert_eq!(fstat(fileno(stream)).unwrap().st_size, 0);
    assert_eq!(fflush(stream), 0);
    assert_eq!(fstat(fileno(stream)).unwrap().st_size, 10);
    let (reader, writer) = pipe().unwrap();
    assert_eq!(dprintf(writer, c"%d %% %c".as_ptr(), 42i32, 65i32), 6);
    close(writer).unwrap();
    assert_eq!(read(reader, &mut bytes), Ok(6));
    assert_eq!(&bytes[..6], b"42 % A");
    close(reader).unwrap();
    assert_eq!(fclose(stream), 0);
}

unsafe fn wide_formatted() {
    use dcpu32_user::ffi::{free, fwprintf, open_wmemstream, swprintf, Wchar};

    let mut format = b"_%2$05d:%1$.2ls:%3$.1s%4$n\0".map(Wchar::from);
    format[0] = 0x1025;
    let mut output = [-1; 14];
    let mut count = -1;
    let text = [0x401, 0x10348];
    let result = swprintf(
        output.as_mut_ptr(), 13, format.as_ptr(),
        text.as_ptr(), 42i32, b"\xff".as_ptr(), &mut count as *mut i32,
    );
    let mut expected = b"_00042:__:_\0".map(Wchar::from);
    expected[0] = 0x1025;
    expected[7..9].copy_from_slice(&text);
    expected[10] = 255;
    assert_eq!(result, 11);
    assert_eq!(count, result);
    assert_eq!(output[..12], expected);
    assert_eq!(output[12..], [-1, -1]);

    let ascii_format = b"%.1f %% %lc\0".map(Wchar::from);
    assert_eq!(swprintf(output.as_mut_ptr(), 8, ascii_format.as_ptr(), 2.5f64, 0x401u32), 7);
    assert_eq!(output[..8], [50, 46, 53, 32, 37, 32, 0x401, 0]);
    output[7] = -1;
    assert_eq!(swprintf(output.as_mut_ptr(), 7, ascii_format.as_ptr(), 2.5f64, 0x401u32), -1);
    assert_eq!(__dcpu_errno_location().read(), EOVERFLOW as i32);
    assert_eq!(output[6..8], [0, -1]);
    assert_eq!(swprintf(ptr::null_mut(), 0, [0i32].as_ptr()), -1);
    assert_eq!(__dcpu_errno_location().read(), EOVERFLOW as i32);

    let mut address = ptr::null_mut();
    let mut length = 0;
    let stream = open_wmemstream(&mut address, &mut length);
    assert!(!stream.is_null());
    assert_eq!(fwprintf(stream, ascii_format.as_ptr(), 2.5f64, 0x401u32), 7);
    assert_eq!(fclose(stream), 0);
    assert_eq!(length, 7);
    assert_eq!(core::slice::from_raw_parts(address, 8), &[50, 46, 53, 32, 37, 32, 0x401, 0]);
    free(address.cast());

    let path = c"/tmp/wprintf-probe";
    let stream = fopen(path.as_ptr(), c"w+".as_ptr());
    assert!(!stream.is_null());
    let format = b"%d:%c:%s\0".map(Wchar::from);
    assert_eq!(fwprintf(stream, format.as_ptr(), 7i32, 255i32, c"ok".as_ptr()), 6);
    assert!(fwide(stream, 0) > 0);
    assert_eq!(freopen(path.as_ptr(), c"r".as_ptr(), stream), stream);
    let mut bytes = [0u8; 6];
    assert_eq!(fread(bytes.as_mut_ptr().cast(), 1, bytes.len(), stream), 6);
    assert_eq!(&bytes, b"7:\xff:ok");
    assert_eq!(fclose(stream), 0);
    unlink(path.to_bytes()).unwrap();
}

unsafe fn formatted_input() {
    use dcpu32_user::ffi::{free, fscanf, sscanf, Wchar};

    let mut signed = 0i64;
    let mut unsigned = 0u8;
    let mut float = 0.0f32;
    let mut token = [0u8; 4];
    let mut count = -1;
    let input = c" -4294967297 077 0x1.8p+0 (abc):tail";
    let format = c"%lld %hhi %f (%3[a-c])%n";
    assert_eq!(sscanf(
        input.as_ptr(), format.as_ptr(), &mut signed as *mut i64,
        (&mut unsigned as *mut u8).cast::<i8>(), &mut float as *mut f32,
        token.as_mut_ptr().cast::<c_char>(), &mut count as *mut i32,
    ), 4);
    assert_eq!(signed, -4_294_967_297);
    assert_eq!(unsigned, 63);
    assert_eq!(float.to_bits(), 1.5f32.to_bits());
    assert_eq!(&token, b"abc\0");
    assert_eq!(input.to_bytes()[count as usize], b':');

    let mut a = 0;
    let mut b = 0;
    assert_eq!(sscanf(c"8 17,42".as_ptr(), c"%*d %2$d,%1$d".as_ptr(),
                      &mut a as *mut i32, &mut b as *mut i32), 2);
    assert_eq!((a, b), (42, 17));
    assert_eq!(sscanf(c"".as_ptr(), c"%d".as_ptr(), &mut a as *mut i32), -1);
    assert_eq!(sscanf(c"x".as_ptr(), c"%d".as_ptr(), &mut a as *mut i32), 0);
    assert_eq!(sscanf(c"ab".as_ptr(), c"%3c".as_ptr(), token.as_mut_ptr().cast::<c_char>()), 0);

    let mut allocated: *mut Wchar = ptr::null_mut();
    let mut input = [b'x'; 162];
    input[0] = 255;
    input[161] = 0;
    assert_eq!(sscanf(input.as_ptr().cast(), c"%mls".as_ptr(), &mut allocated as *mut *mut Wchar), 1);
    assert!(!allocated.is_null());
    let values = core::slice::from_raw_parts(allocated, 162);
    assert_eq!(values[0], 255);
    assert!(values[1..161].iter().all(|&value| value == i32::from(b'x')));
    assert_eq!(values[161], 0);
    free(allocated.cast());

    let path = c"/tmp/scanf-probe";
    let stream = fopen(path.as_ptr(), c"w+".as_ptr());
    assert!(!stream.is_null());
    let data = b"100er 0xg 123!";
    assert_eq!(fwrite(data.as_ptr().cast(), 1, data.len(), stream), data.len());
    rewind(stream);
    assert_eq!(fscanf(stream, c"%f".as_ptr(), &mut float as *mut f32), 0);
    assert_eq!(ftell(stream), 4);
    assert_eq!(fgetc(stream), i32::from(b'r'));
    assert_eq!(fscanf(stream, c"%i".as_ptr(), &mut a as *mut i32), 0);
    assert_eq!(fgetc(stream), i32::from(b'g'));
    assert_eq!(fscanf(stream, c"%2d".as_ptr(), &mut a as *mut i32), 1);
    assert_eq!(a, 12);
    assert_eq!(fgetc(stream), i32::from(b'3'));
    assert_eq!(fgetc(stream), i32::from(b'!'));
    assert_eq!(fscanf(stream, c"%d".as_ptr(), &mut a as *mut i32), -1);
    assert_ne!(feof(stream), 0);
    assert_eq!(fclose(stream), 0);
    unlink(path.to_bytes()).unwrap();
}

unsafe fn wide_formatted_input() {
    use dcpu32_user::ffi::{free, fwscanf, swscanf, Wchar};

    let mut pattern = b"_%1$2ml[_-_]%2$n:%3$lf!\0".map(Wchar::from);
    pattern[0] = 0x1025;
    pattern[8] = 0x401;
    pattern[10] = 0x403;
    let mut input = b"___:1.25!\0".map(Wchar::from);
    input[..3].copy_from_slice(&[0x1025, 0x401, 0x403]);
    let mut data: *mut Wchar = ptr::null_mut();
    let mut count = 0;
    let mut number = -1.0f64;
    assert_eq!(swscanf(input.as_ptr(), pattern.as_ptr(), &mut data as *mut *mut Wchar,
                       &mut count as *mut i32, &mut number as *mut f64), 2);
    assert_eq!(count, 3);
    assert_eq!(number.to_bits(), 1.25f64.to_bits());
    assert_eq!(core::slice::from_raw_parts(data, 3), [0x401, 0x403, 0]);
    free(data.cast());

    let input = [0x402i32, 0];
    let mut byte = b'?' as c_char;
    __dcpu_errno_location().write(0);
    assert_eq!(swscanf(input.as_ptr(), b"%c\0".map(Wchar::from).as_ptr(), &mut byte as *mut c_char), -1);
    assert_eq!(__dcpu_errno_location().read(), EILSEQ as i32);
    assert_eq!(byte, b'?' as c_char);
    let mut long = [0x402; 160];
    long[159] = 0;
    let mut address: *mut Wchar = ptr::null_mut();
    assert_eq!(swscanf(long.as_ptr(), b"%mls\0".map(Wchar::from).as_ptr(), &mut address as *mut *mut Wchar), 1);
    assert_eq!(core::slice::from_raw_parts(address, long.len()), &long);
    free(address.cast());

    let path = c"/tmp/wscanf-probe";
    let stream = fopen(path.as_ptr(), c"w+".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(fputws(b"100er \xff!\0".map(Wchar::from).as_ptr(), stream), 0);
    rewind(stream);
    let mut value = 0.0f32;
    assert_eq!(fwscanf(stream, b"%f\0".map(Wchar::from).as_ptr(), &mut value as *mut f32), 0);
    assert_eq!(ftell(stream), 4);
    assert_eq!(fgetwc(stream), u32::from(b'r'));
    let mut wc = -1;
    assert_eq!(fwscanf(stream, b" %lc%n\0".map(Wchar::from).as_ptr(), &mut wc as *mut Wchar, &mut count as *mut i32), 1);
    assert_eq!(wc, 255);
    assert_eq!(count, 2);
    assert_eq!(fgetwc(stream), u32::from(b'!'));
    assert_eq!(fclose(stream), 0);
    unlink(path.to_bytes()).unwrap();
}

unsafe fn localized_radix() {
    use dcpu32_user::{
        encoding::conversion::LocaleCodeset,
        ffi::{setenv, setlocale, sscanf, strtod, swprintf, swscanf, unsetenv, wcstod, LC_NUMERIC, Wchar},
        locale_data::Numeric,
        mkdir, open_mode, O_CREAT, O_EXCL,
    };

    let dir = b"/tmp/numeric-radix-probe";
    let file = b"/tmp/numeric-radix-probe/LC_NUMERIC";
    mkdir(dir, 0o700).unwrap();
    let mut record = [0; 128];
    let numeric = Numeric { radix: c"٫", thousands: c"", grouping: c"", separator: None };
    let bytes = numeric.write_encoded_record(LocaleCodeset::UTF8, &mut record).unwrap();
    let fd = open_mode(file, O_WRONLY | O_CREAT | O_EXCL, 0o600).unwrap();
    assert_eq!(write(fd, bytes), Ok(bytes.len()));
    close(fd).unwrap();
    assert_eq!(setenv(c"LOCPATH".as_ptr(), c"/tmp".as_ptr(), 1), 0);
    assert!(!setlocale(LC_NUMERIC, c"numeric-radix-probe".as_ptr()).is_null());

    let mut buffer = [0; 16];
    assert_eq!(snprintf(buffer.as_mut_ptr().cast(), buffer.len(), c"%7.1f".as_ptr(), 1.5f64), 7);
    assert_eq!(&buffer[..8], "   1٫5\0".as_bytes());
    let mut wide = [0; 16];
    assert_eq!(swprintf(wide.as_mut_ptr(), wide.len(), b"%7.1f\0".map(Wchar::from).as_ptr(), 1.5f64), 7);
    assert_eq!(&wide[..8], &[32, 32, 32, 32, 49, 0x66b, 53, 0]);

    let mut end = ptr::null_mut();
    let hex = c"0x1٫8p+1!";
    assert_eq!(strtod(hex.as_ptr(), &mut end), 3.0);
    assert_eq!(end, hex.as_ptr().add(9).cast_mut());
    let partial = c"1\xd9x";
    assert_eq!(strtod(partial.as_ptr(), &mut end), 1.0);
    assert_eq!(end, partial.as_ptr().add(1).cast_mut());
    let text = [49, 0x66b, 53, 33, 0];
    let mut wide_end = ptr::null_mut();
    assert_eq!(wcstod(text.as_ptr(), &mut wide_end), 1.5);
    assert_eq!(wide_end, text.as_ptr().add(3).cast_mut());

    let (mut value, mut count) = (0.0f64, -1i32);
    assert_eq!(sscanf(c"1٫5!".as_ptr(), c"%lf%n".as_ptr(), &mut value as *mut f64, &mut count as *mut i32), 1);
    assert_eq!((value, count), (1.5, 4));
    value = 0.0;
    count = -1;
    assert_eq!(swscanf(text.as_ptr(), b"%lf%n\0".map(Wchar::from).as_ptr(), &mut value as *mut f64, &mut count as *mut i32), 1);
    assert_eq!((value, count), (1.5, 3));
    let mut input = *b"1\xd9\xab5!";
    let stream = fmemopen(input.as_mut_ptr().cast(), input.len(), c"r".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(dcpu32_user::ffi::fscanf(stream, c"%2lf".as_ptr(), &mut value as *mut f64), 0);
    assert_eq!(fgetc(stream), 0xab);
    assert_eq!(fclose(stream), 0);

    assert!(!setlocale(LC_NUMERIC, c"C".as_ptr()).is_null());
    assert_eq!(unsetenv(c"LOCPATH".as_ptr()), 0);
    unlink(file).unwrap();
    rmdir(dir).unwrap();
}

unsafe fn localized_whitespace() {
    use dcpu32_user::{
        encoding::conversion::LocaleCodeset,
        ffi::{isspace, iswspace, setenv, setlocale, sscanf, strtod, strtol, swscanf, unsetenv, wcstod, wcstol, LC_CTYPE, Wchar},
        locale_data::classes::{write_class_record, Class},
        mkdir, open_mode, O_CREAT, O_EXCL,
    };

    let wide_text = [0x2003, 52, 50, 33, 0];
    let mut wide_end = ptr::null_mut();
    assert!(!setlocale(LC_CTYPE, c"C".as_ptr()).is_null());
    assert_eq!(wcstod(wide_text.as_ptr(), &mut wide_end), 0.0);
    assert_eq!(wide_end, wide_text.as_ptr().cast_mut());
    assert!(!setlocale(LC_CTYPE, c"C.UTF-8".as_ptr()).is_null());
    assert_ne!(iswspace(wide_text[0] as u32), 0);
    assert_eq!(wcstod(wide_text.as_ptr(), &mut wide_end), 42.0);
    assert_eq!(wide_end, wide_text.as_ptr().add(3).cast_mut());
    assert_eq!(wcstol(wide_text.as_ptr(), &mut wide_end, 10), 42);
    assert_eq!(wide_end, wide_text.as_ptr().add(3).cast_mut());
    let only_space = [0x2003, 0];
    assert_eq!(wcstol(only_space.as_ptr(), &mut wide_end, 10), 0);
    assert_eq!(wide_end, only_space.as_ptr().cast_mut());

    let utf8_text = c"\u{2003}42!";
    let mut end = ptr::null_mut();
    assert_eq!(strtod(utf8_text.as_ptr(), &mut end), 0.0);
    assert_eq!(end, utf8_text.as_ptr().cast_mut());

    let dir = b"/tmp/numeric-ctype-probe";
    let path = b"/tmp/numeric-ctype-probe/LC_CTYPE";
    mkdir(dir, 0o700).unwrap();
    let mut record = [0; 128];
    let codeset = LocaleCodeset::named(b"CP1251").unwrap();
    let classes = [(' ', Class::Space.bit()), ('\u{a0}', Class::Space.bit())];
    let bytes = write_class_record(codeset, b"", classes.into_iter(),
        [core::iter::empty(), core::iter::empty()],
        core::iter::empty::<(&[u8], core::iter::Empty<char>)>(), &mut record).unwrap();
    let fd = open_mode(path, O_WRONLY | O_CREAT | O_EXCL, 0o600).unwrap();
    assert_eq!(write(fd, bytes), Ok(bytes.len()));
    close(fd).unwrap();
    assert_eq!(setenv(c"LOCPATH".as_ptr(), c"/tmp".as_ptr(), 1), 0);
    assert!(!setlocale(LC_CTYPE, c"numeric-ctype-probe".as_ptr()).is_null());

    assert_ne!(isspace(0xa0), 0);
    assert_ne!(iswspace(0xa0), 0);
    let text = c"\xa042!";
    assert_eq!(strtod(text.as_ptr(), &mut end), 42.0);
    assert_eq!(end, text.as_ptr().add(3).cast_mut());
    assert_eq!(strtol(text.as_ptr(), &mut end, 10), 42);
    assert_eq!(end, text.as_ptr().add(3).cast_mut());
    let (mut value, mut count) = (0i32, -1i32);
    assert_eq!(sscanf(text.as_ptr(), c"%d%n".as_ptr(), &mut value as *mut i32, &mut count as *mut i32), 1);
    assert_eq!((value, count), (42, 3));
    let wide_text = [0xa0, 52, 50, 33, 0];
    let mut double = 0.0f64;
    count = -1;
    assert_eq!(swscanf(wide_text.as_ptr(), b"%lf%n\0".map(Wchar::from).as_ptr(),
        &mut double as *mut f64, &mut count as *mut i32), 1);
    assert_eq!((double, count), (42.0, 3));
    let mut wide = [0i32; 4];
    assert_eq!(sscanf(c"A\xa0B".as_ptr(), c"%ls%n".as_ptr(), wide.as_mut_ptr(), &mut count as *mut i32), 1);
    assert_eq!((&wide[..2], count), (&[65, 0][..], 1));

    assert!(!setlocale(LC_CTYPE, c"C".as_ptr()).is_null());
    assert_eq!(unsetenv(c"LOCPATH".as_ptr()), 0);
    unlink(path).unwrap();
    rmdir(dir).unwrap();
}

unsafe fn signal_diagnostics() {
    use dcpu32_user::{
        ffi::{free, open_wmemstream, perror, psiginfo, psignal, stderr, Wchar},
        signal::{SigInfo, SIGPIPE, SIGTERM},
        ERANGE,
    };

    let original = stderr;
    let errno = __dcpu_errno_location();
    let stream = tmpfile();
    assert!(!stream.is_null());
    errno.write(ERANGE as i32);
    stderr = stream;
    psignal(SIGPIPE, c"pipe".as_ptr());
    stderr = original;
    assert_eq!(errno.read(), ERANGE as i32);
    assert_eq!(fwide(stream, 0), 0);
    rewind(stream);
    let mut buffer = [0u8; 18];
    assert_eq!(fread(buffer.as_mut_ptr().cast(), 1, buffer.len(), stream), buffer.len());
    assert_eq!(&buffer, b"pipe: Broken pipe\n");
    assert_eq!(fclose(stream), 0);

    let mut wide: *mut Wchar = ptr::null_mut();
    let mut length = 0;
    let stream = open_wmemstream(&mut wide, &mut length);
    assert!(!stream.is_null());
    let info = SigInfo { si_signo: SIGTERM, ..SigInfo::EMPTY };
    errno.write(ENOENT as i32);
    stderr = stream;
    psiginfo(&info, ptr::null());
    psignal(-1, c"".as_ptr());
    perror(c"open".as_ptr());
    stderr = original;
    assert_eq!(errno.read(), ENOENT as i32);
    assert!(fwide(stream, 0) > 0);
    assert_eq!(fclose(stream), 0);
    let expected = b"Terminated\nUnknown signal\nopen: No such file or directory\n\0".map(Wchar::from);
    assert_eq!(length + 1, expected.len());
    assert_eq!(core::slice::from_raw_parts(wide, length + 1), &expected);
    free(wide.cast());

    let mut data = *b"read";
    let stream = fmemopen(data.as_mut_ptr().cast(), data.len(), c"r".as_ptr());
    assert!(!stream.is_null());
    errno.write(EINVAL as i32);
    stderr = stream;
    perror(ptr::null());
    stderr = original;
    assert_eq!(errno.read(), EBADF as i32);
    assert_ne!(ferror(stream), 0);
    assert_eq!(fwide(stream, 0), 0);
    clearerr(stream);
    stderr = stream;
    psignal(SIGPIPE, ptr::null());
    stderr = original;
    assert_eq!(errno.read(), EBADF as i32);
    assert_ne!(ferror(stream), 0);
    assert_eq!(fclose(stream), 0);
}

unsafe fn buffered_file() {
    let mut storage = [0u8; 16];
    let stream = fopen(c"/tmp/stdio".as_ptr(), c"w+b".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(setvbuf(stream, storage.as_mut_ptr().cast(), FULL, storage.len()), 0);
    let fd = fileno(stream);
    assert!(fd >= 3);

    assert_eq!(fwrite(b"abc\nxyz".as_ptr().cast(), 1, 7, stream), 7);
    assert_eq!(ftell(stream), 7);
    assert_eq!(fstat(fd).unwrap().st_size, 0);
    assert_eq!(fflush(ptr::null_mut()), 0);
    assert_eq!(fstat(fd).unwrap().st_size, 7);

    rewind(stream);
    assert_eq!(fgetc(stream), i32::from(b'a'));
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(7));
    assert_eq!(ungetc(i32::from(b'X'), stream), i32::from(b'X'));
    let mut position = -1;
    assert_eq!(fgetpos(stream, &mut position), 0);
    assert_eq!(position, 0);
    assert_eq!(fseeko(stream, 1, SEEK_CUR as i32), 0);
    assert_eq!(fgetc(stream), i32::from(b'b'));
    assert_eq!(fflush(stream), 0);
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(2));

    assert_eq!(fsetpos(stream, &position), 0);
    let mut text = [0 as c_char; 8];
    assert_eq!(fgets(text.as_mut_ptr(), text.len() as i32, stream), text.as_mut_ptr());
    assert_eq!(&text[..5], &[97, 98, 99, 10, 0]);
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(7));
    assert_eq!(fflush(ptr::null_mut()), 0);
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(4));
    let mut rest = [0u8; 4];
    assert_eq!(fread(rest.as_mut_ptr().cast(), 2, 2, stream), 1);
    assert_eq!(&rest[..3], b"xyz");
    assert_ne!(feof(stream), 0);
    assert_eq!(ferror(stream), 0);
    text.fill(42);
    assert!(fgets(text.as_mut_ptr(), text.len() as i32, stream).is_null());
    assert_eq!(text, [42; 8]);
    assert_eq!(fseek(stream, -1, SEEK_END as i32), 0);
    assert_eq!(feof(stream), 0);
    assert_eq!(fgetc(stream), i32::from(b'z'));
    let alias = dup(fd).unwrap();
    assert_eq!(fseek(stream, 0, SEEK_SET as i32), 0);
    assert_eq!(fgetc(stream), i32::from(b'a'));
    assert_eq!(fclose(stream), 0);
    assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(1));
    close(alias).unwrap();

    // Exercise delimiter search over multiple refills, including embedded NUL.
    let mut source = *b"1234\0ab\nrest";
    let stream = fmemopen(source.as_mut_ptr().cast(), source.len(), c"r".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(setvbuf(stream, ptr::null_mut(), FULL, 3), 0);
    assert_eq!(fgets(text.as_mut_ptr(), 1, stream), text.as_mut_ptr());
    assert_eq!(text[0], 0);
    assert_eq!(fgets(text.as_mut_ptr(), 4, stream), text.as_mut_ptr());
    assert_eq!(&text[..4], &[49, 50, 51, 0]);
    assert_eq!(ungetc(10, stream), 10);
    assert_eq!(fgets(text.as_mut_ptr(), 8, stream), text.as_mut_ptr());
    assert_eq!(&text[..2], &[10, 0]);
    assert_eq!(fgets(text.as_mut_ptr(), 8, stream), text.as_mut_ptr());
    assert_eq!(&text[..6], &[52, 0, 97, 98, 10, 0]);
    assert_eq!(fgetc(stream), i32::from(b'r'));
    assert_eq!(fclose(stream), 0);
}

unsafe fn append_and_reopen() {
    let fd = open(b"/tmp/stdio", O_RDWR).unwrap();
    let stream = fdopen(fd, c"a".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(ftello(stream), 0);
    assert_eq!(fputc(i32::from(b'!'), stream), i32::from(b'!'));
    assert_eq!(ftello(stream), 8);
    assert_eq!(fstat(fd).unwrap().st_size, 7);
    assert_eq!(freopen(c"/tmp/stdio".as_ptr(), c"r".as_ptr(), stream), stream);
    assert_eq!(fstat(fileno(stream)).unwrap().st_size, 8);
    assert_eq!(fputc(1, stream), -1);
    assert_ne!(ferror(stream), 0);
    clearerr(stream);
    assert_eq!(ferror(stream), 0);
    assert_eq!(fseek(stream, -1, SEEK_END as i32), 0);
    assert_eq!(fgetc(stream), i32::from(b'!'));
    assert_eq!(fclose(stream), 0);

    let fd = open(b"/tmp/stdio", O_WRONLY).unwrap();
    assert!(fdopen(fd, c"r".as_ptr()).is_null());
    assert!(fstat(fd).is_ok());
    close(fd).unwrap();
}

unsafe fn reopen_existing_descriptor() {
    use dcpu32_user::{fcntl, F_GETFD, F_GETFL};

    let path = c"/tmp/reopen-description";
    let stream = fopen(path.as_ptr(), c"w+".as_ptr());
    assert!(!stream.is_null());
    let fd = fileno(stream);
    let alias = dup(fd).unwrap();
    assert_eq!(fputwc(b'a' as i32, stream), b'a' as u32);
    assert_eq!(freopen(ptr::null(), c"r".as_ptr(), stream), stream);
    assert_eq!(fileno(stream), fd);
    assert_eq!(fwide(stream, 0), 0);
    assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(0));
    assert_eq!(fgetc(stream), b'a' as i32);
    assert_eq!(fgetc(stream), -1);
    assert_ne!(feof(stream), 0);
    assert_eq!(fputc(0, stream), -1);
    assert_ne!(ferror(stream), 0);

    assert_eq!(freopen(ptr::null(), c"a+e".as_ptr(), stream), stream);
    assert_eq!((feof(stream), ferror(stream), fwide(stream, 0)), (0, 0, 0));
    assert_eq!(fcntl(fd, F_GETFD, 0), Ok(dcpu32_user::FD_CLOEXEC as i32));
    assert_eq!(fcntl(alias, F_GETFL, 0), Ok((O_RDWR | dcpu32_user::O_APPEND) as i32));
    assert_eq!(fputc(b'b' as i32, stream), b'b' as i32);
    assert_eq!(freopen(ptr::null(), c"r+".as_ptr(), stream), stream);
    assert_eq!(fcntl(alias, F_GETFL, 0), Ok(O_RDWR as i32));
    assert_eq!(fgetc(stream), b'a' as i32);
    assert_eq!(fgetc(stream), b'b' as i32);

    unlink(path.to_bytes()).unwrap();
    assert_eq!(freopen(ptr::null(), c"w+".as_ptr(), stream), stream);
    assert_eq!(fstat(alias).unwrap().st_size, 0);
    assert_eq!(ftello(stream), 0);
    assert_eq!(fclose(stream), 0);
    close(alias).unwrap();

    let stream = fopen(c"/dev/null".as_ptr(), c"r".as_ptr());
    assert!(!stream.is_null());
    let fd = fileno(stream);
    assert!(freopen(ptr::null(), c"w".as_ptr(), stream).is_null());
    assert_eq!(__dcpu_errno_location().read(), EBADF as i32);
    assert_eq!(fcntl(fd, F_GETFD, 0), Err(EBADF));
}

unsafe fn file_mode_modifiers() {
    use dcpu32_user::{fcntl, EEXIST, FD_CLOEXEC, FD_CLOFORK, F_GETFD, O_CLOFORK};

    let path = c"/tmp/stream-modes";
    let stream = fopen(path.as_ptr(), c"axeb+".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(fcntl(fileno(stream), F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    assert_eq!(fputc(i32::from(b'A'), stream), i32::from(b'A'));
    assert_eq!(fclose(stream), 0);

    assert!(fopen(path.as_ptr(), c"ax".as_ptr()).is_null());
    assert_eq!(__dcpu_errno_location().read(), EEXIST as i32);

    let fd = open(path.to_bytes(), O_RDWR | O_CLOFORK).unwrap();
    let stream = fdopen(fd, c"wx+".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(fcntl(fd, F_GETFD, 0), Ok(FD_CLOFORK as i32));
    assert_eq!(fgetc(stream), i32::from(b'A'));
    assert_eq!(fclose(stream), 0);

    let fd = open(path.to_bytes(), O_RDWR | O_CLOFORK).unwrap();
    let stream = fdopen(fd, c"a+xe".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(fcntl(fd, F_GETFD, 0), Ok((FD_CLOEXEC | FD_CLOFORK) as i32));
    assert_eq!(freopen(path.as_ptr(), c"re".as_ptr(), stream), stream);
    assert_eq!(fcntl(fileno(stream), F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    assert_eq!(fgetc(stream), i32::from(b'A'));
    assert_eq!(fclose(stream), 0);
    unlink(path.to_bytes()).unwrap();
}

unsafe fn pipe_streams() {
    let (reader, writer) = pipe2(O_NONBLOCK).unwrap();
    let output = fdopen(writer, c"w".as_ptr());
    assert!(!output.is_null());
    assert_eq!(setvbuf(output, ptr::null_mut(), LINE, 8), 0);
    assert_eq!(fwrite(b"line\nT".as_ptr().cast(), 1, 6, output), 6);
    let mut data = [0; 8];
    assert_eq!(read(reader, &mut data), Ok(5));
    assert_eq!(&data[..5], b"line\n");
    assert_eq!(read(reader, &mut data), Err(EAGAIN));

    let (wake, sender) = pipe().unwrap();
    let input = fdopen(wake, c"r".as_ptr());
    assert!(!input.is_null());
    assert_eq!(setvbuf(input, ptr::null_mut(), NONE, 0), 0);
    assert_eq!(write(sender, b"x"), Ok(1));
    close(sender).unwrap();
    assert_eq!(fgetc(input), i32::from(b'x'));
    assert_eq!(read(reader, &mut data), Ok(1));
    assert_eq!(data[0], b'T');
    assert_eq!(fseek(input, 0, SEEK_CUR as i32), -1);
    assert_eq!(__dcpu_errno_location().read(), ESPIPE as i32);
    assert_eq!(fgetc(input), -1);
    assert_ne!(feof(input), 0);
    assert_eq!(ferror(input), 0);
    assert_eq!(fclose(input), 0);
    assert_eq!(fclose(output), 0);
    assert_eq!(read(reader, &mut data), Ok(0));
    close(reader).unwrap();
}

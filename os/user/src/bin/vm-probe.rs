#![no_std]
#![no_main]

use core::{mem, panic::PanicInfo, ptr, slice};
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use dcpu32_guest::{Args, StartBlock};
use dcpu32_os_abi::vm::START;
use dcpu32_user::resource::{getrlimit, setrlimit, Rlimit, RLIMIT_AS, RLIM_INFINITY};
use dcpu32_user::{
    execve, exit, fork, pipe, read, waitpid, write, EACCES, EINVAL, ENOMEM,
    signal::{
        raise, sigaction, sigaltstack, SigAction, SigInfo, SignalStack, UContext, MINSIGSTKSZ,
        SA_ONSTACK, SEGV_MAPERR, SIGSEGV, SIGSTKSZ, SIGUSR1, SIGUSR2, SS_ONSTACK,
    },
    vm::{mmap, mprotect, msync, munmap, posix_madvise, MAP_ANONYMOUS, MAP_FIXED, MAP_PRIVATE, MAP_SHARED,
         MS_ASYNC, MS_INVALIDATE, MS_SYNC, PAGE_SIZE, POSIX_MADV_DONTNEED, POSIX_MADV_NORMAL,
         POSIX_MADV_RANDOM, POSIX_MADV_SEQUENTIAL, POSIX_MADV_WILLNEED, PROT_EXEC, PROT_NONE,
         PROT_READ, PROT_WRITE},
};

#[path = "probes/named_memory.rs"]
mod named_memory;

const PAGE: usize = PAGE_SIZE as usize;
const PRIVATE: u32 = MAP_PRIVATE | MAP_ANONYMOUS;
const RW: u32 = PROT_READ | PROT_WRITE;
const EXEC_LIMIT: Rlimit = Rlimit { rlim_cur: 512 << 10, rlim_max: 1 << 20 };

fn fill_timer_slots() {
    use dcpu32_user::time::{timer_create, TimerNotification, CLOCK_MONOTONIC};
    for _ in 0..dcpu32_os_abi::TIMER_MAX {
        timer_create(CLOCK_MONOTONIC, Some(TimerNotification::None)).unwrap();
    }
    assert_eq!(timer_create(CLOCK_MONOTONIC, Some(TimerNotification::None)), Err(dcpu32_user::EAGAIN));
}

static EXPECTED_FAULT: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
static OUTER_INFO: AtomicU32 = AtomicU32::new(0);
static INNER_INFO: AtomicU32 = AtomicU32::new(0);

unsafe extern "C" fn fault_handler(
    number: i32, info: *mut dcpu32_user::signal::SigInfo, context: *mut dcpu32_user::signal::UContext,
) {
    let (info, context) = unsafe { (&*info, &*context) };
    assert_eq!(info.si_signo, number);
    let observed = [number as u32, info.si_code as u32, info.si_addr as u32, context.uc_mcontext.pc];
    assert_eq!(observed, core::array::from_fn(|i| EXPECTED_FAULT[i].load(Relaxed)));
    exit(64 + number);
}

unsafe fn check_fault_signals(code: *mut u8, page: *mut u8) {
    use dcpu32_user::signal::{
        sigaction, signal_bit, sigprocmask, SigAction, BUS_ADRALN, ILL_ILLOPC, ILL_PRVOPC,
        SEGV_ACCERR, SEGV_MAPERR, SIGBUS, SIGILL, SIGSEGV, SIG_BLOCK,
    };

    let cases = [
        (SIGSEGV, SEGV_MAPERR, page, 0x7000_0000), // LDW A,[A] after munmap
        (SIGSEGV, SEGV_ACCERR, page, 0x7000_0000), // LDW A,[A] after PROT_NONE
        (SIGBUS, BUS_ADRALN, page.wrapping_add(1), 0x7000_0001), // LDW A,[A+1]
        (SIGILL, ILL_ILLOPC, code, 0xffff_ffff), // Undefined opcode
        (SIGILL, ILL_PRVOPC, code, 0xb400_0006), // CSRR A,PTBR
    ];
    for (number, reason, address, word) in cases {
        let child = fork().unwrap();
        if child == 0 {
            if (number, reason) == (SIGSEGV, SEGV_MAPERR) {
                munmap(page, PAGE).unwrap();
            } else if (number, reason) == (SIGSEGV, SEGV_ACCERR) {
                mprotect(page, PAGE, PROT_NONE).unwrap();
                assert_eq!(posix_madvise(page, PAGE, POSIX_MADV_WILLNEED), Ok(()));
            }
            mprotect(code, PAGE, RW).unwrap();
            code.cast::<u32>().write(word);
            mprotect(code, PAGE, PROT_READ | PROT_EXEC).unwrap();
            let expected = [number as u32, reason as u32, address as u32, code as u32];
            for (field, value) in EXPECTED_FAULT.iter().zip(expected) {
                field.store(value, Relaxed);
            }
            sigaction(number, Some(SigAction::with_info(fault_handler, 0, 0))).unwrap();
            let run: extern "C" fn(*mut u8) = mem::transmute(code);
            run(page);
            exit(99);
        }
        assert_eq!(waitpid(child, 0), Ok((child, (64 + number) << 8)));
    }

    for ignore in [false, true] {
        let child = fork().unwrap();
        if child == 0 {
            if ignore {
                sigaction(SIGSEGV, Some(SigAction::IGNORE)).unwrap();
            } else {
                sigaction(SIGSEGV, Some(SigAction::with_info(fault_handler, 0, 0))).unwrap();
                sigprocmask(SIG_BLOCK, signal_bit(SIGSEGV)).unwrap();
            }
            mprotect(page, PAGE, PROT_NONE).unwrap();
            page.read_volatile();
            exit(99);
        }
        assert_eq!(waitpid(child, 0), Ok((child, SIGSEGV)));
    }
}

unsafe extern "C" fn outer_alt(_: i32, info: *mut SigInfo, context: *mut UContext) {
    let active = unsafe { sigaltstack(None).unwrap() };
    assert_eq!(active.ss_flags, SS_ONSTACK);
    assert_eq!(unsafe { sigaltstack(Some(SignalStack::DISABLED)) }, Err(dcpu32_user::EPERM));
    assert_eq!(unsafe { (*context).uc_stack }, SignalStack { ss_flags: 0, ..active });
    let start = active.ss_sp as usize;
    assert!((start..start + active.ss_size).contains(&(info as usize)));
    OUTER_INFO.store(info as u32, Relaxed);
    raise(SIGUSR2).unwrap();
    assert_eq!(unsafe { (*info).si_signo }, SIGUSR1);
}

unsafe extern "C" fn inner_alt(_: i32, info: *mut SigInfo, context: *mut UContext) {
    let active = unsafe { sigaltstack(None).unwrap() };
    assert_eq!(active.ss_flags, SS_ONSTACK);
    assert_eq!(unsafe { (*context).uc_stack }, active);
    assert!((active.ss_sp as u32..OUTER_INFO.load(Relaxed)).contains(&(info as u32)));
    INNER_INFO.store(info as u32, Relaxed);
}

unsafe fn check_altstack(code: *mut u8) {
    let size = SIGSTKSZ as usize;
    let base = mmap(ptr::null_mut(), size, RW, PRIVATE, -1, 0).unwrap();
    let enabled = SignalStack { ss_sp: base.cast(), ss_size: size, ss_flags: 0 };
    assert_eq!(sigaltstack(None), Ok(SignalStack::DISABLED));
    assert_eq!(sigaltstack(Some(SignalStack { ss_size: MINSIGSTKSZ as usize - 1, ..enabled })),
        Err(ENOMEM));
    assert_eq!(sigaltstack(Some(SignalStack { ss_flags: SS_ONSTACK, ..enabled })), Err(EINVAL));
    let mut previous = enabled;
    assert_eq!(dcpu32_user::ffi::sigaltstack(&enabled, &mut previous), 0);
    assert_eq!(previous, SignalStack::DISABLED);
    assert_eq!(sigaltstack(None), Ok(enabled));

    sigaction(SIGUSR1, Some(SigAction::with_info(outer_alt, 0, SA_ONSTACK))).unwrap();
    sigaction(SIGUSR2, Some(SigAction::with_info(inner_alt, 0, 0))).unwrap();
    raise(SIGUSR1).unwrap();
    assert_ne!(INNER_INFO.load(Relaxed), 0);
    assert_eq!(sigaltstack(None), Ok(enabled));
    assert_eq!(sigaltstack(Some(SignalStack::DISABLED)), Ok(enabled));
    assert_eq!(sigaltstack(Some(enabled)), Ok(SignalStack::DISABLED));

    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(sigaltstack(None), Ok(enabled));
        sigaction(SIGSEGV, Some(SigAction::with_info(fault_handler, 0, SA_ONSTACK))).unwrap();
        mprotect(code, PAGE, RW).unwrap();
        code.cast::<u32>().write(0x2fc3_0000); // SET SP,A
        code.cast::<u32>().add(1).write(0x7000_0000); // LDW A,[A]
        mprotect(code, PAGE, PROT_READ | PROT_EXEC).unwrap();
        let unmapped = 0x6000_0000u32;
        let expected = [SIGSEGV as u32, SEGV_MAPERR as u32, unmapped, code as u32 + 4];
        for (field, value) in EXPECTED_FAULT.iter().zip(expected) {
            field.store(value, Relaxed);
        }
        let run: extern "C" fn(u32) = mem::transmute(code);
        run(unmapped);
        exit(99);
    }
    assert_eq!(waitpid(child, 0), Ok((child, (64 + SIGSEGV) << 8)));
}

#[no_mangle]
unsafe extern "C" fn _start(block: *const StartBlock) -> ! {
    if let Some(block) = unsafe { block.as_ref() } {
        let args = unsafe { Args::from_start(block) }.unwrap();
        if args.get(1) == Some(b"mapping-exec".as_slice()) {
            assert_tmp_slot_available();
            exit(0);
        }
        if args.get(1) == Some(b"shm-cloexec".as_slice()) {
            named_memory::after_exec();
            exit(0);
        }
        if args.get(1) == Some(b"named-memory".as_slice()) {
            unsafe { named_memory::check() };
            let message = b"named memory ok\n";
            exit(i32::from(write(1, message) != Ok(message.len())));
        }
        assert_eq!(args.get(1), Some(b"after-exec".as_slice()));
        assert_eq!(getrlimit(RLIMIT_AS), Ok(EXEC_LIMIT));
        assert_eq!(unsafe { sigaltstack(None) }, Ok(SignalStack::DISABLED));
        assert!(virtual_kib(dcpu32_user::getpid().unwrap()) <= EXEC_LIMIT.rlim_cur / 1024);
        fill_timer_slots();
        let page = unsafe { mmap(ptr::null_mut(), PAGE, RW, PRIVATE, -1, 0) }.unwrap();
        assert_eq!(page as u32, START);
        assert_eq!(unsafe { page.read_volatile() }, 0);
        let message = b"vm ok\n";
        exit(i32::from(write(1, message) != Ok(message.len())));
    }
    unsafe { check_virtual_size() };
    unsafe { mappings() };
    unsafe { shared_mappings() };
    unsafe { named_memory::check() };
    unsafe { file_mappings() };
    unsafe { shared_tmp_file() };
    unsafe { last_shared_mapping_times() };
    unsafe { live_shared_mapping_times() };
    unsafe { mapping_file_lifetime() };
    unsafe { check_address_limit() };
    fill_timer_slots();
    match execve(b"/bin/vm-probe", &[b"vm-probe", b"after-exec"], &[]) {
        Ok(never) => match never {},
        Err(_) => panic!("exec failed"),
    }
}

fn virtual_kib(pid: u32) -> u32 {
    use dcpu32_user::process::{snapshot_with_memory, ProcessStatus, MAX_TASKS};

    let mut records = [ProcessStatus::EMPTY; MAX_TASKS];
    let count = snapshot_with_memory(&mut records).unwrap();
    records[..count].iter().find(|row| row.pid == pid).unwrap().virtual_kib.unwrap()
}

unsafe fn check_virtual_size() {
    use dcpu32_user::{getpid, waitid, P_PID, WEXITED, WNOWAIT};

    let pid = getpid().unwrap();
    let before = virtual_kib(pid);
    assert!(before > 0);
    let base = mmap(ptr::null_mut(), PAGE + 1, PROT_NONE, PRIVATE, -1, 0).unwrap();
    let extra = PAGE_SIZE / 1024;
    assert_eq!(virtual_kib(pid), before + 2 * extra);
    mprotect(base, PAGE, RW).unwrap();
    assert_eq!(virtual_kib(pid), before + 2 * extra);
    assert_eq!(mmap(base, PAGE, RW, PRIVATE | MAP_FIXED, -1, 0), Ok(base));
    assert_eq!(virtual_kib(pid), before + 2 * extra);
    munmap(base, PAGE).unwrap();
    assert_eq!(virtual_kib(pid), before + extra);

    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(virtual_kib(getpid().unwrap()), before + extra);
        exit(0);
    }
    let child_status = waitid(P_PID, child as u32, WEXITED | WNOWAIT).unwrap().unwrap();
    assert_eq!(child_status.status, 0);
    assert_eq!(virtual_kib(child as u32), 0);
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    munmap(base.add(PAGE), PAGE).unwrap();
    assert_eq!(virtual_kib(pid), before);
}

unsafe fn check_address_limit() {
    use dcpu32_user::{ffi, seteuid, EPERM};

    let unlimited = Rlimit { rlim_cur: RLIM_INFINITY, rlim_max: RLIM_INFINITY };
    let mut original = Rlimit { rlim_cur: 0, rlim_max: 0 };
    assert_eq!(unsafe { ffi::getrlimit(RLIMIT_AS, &mut original) }, 0);
    assert_eq!(original, unlimited);
    let cached = core::hint::black_box(ffi::malloc(PAGE));
    assert!(!cached.is_null());
    ffi::free(cached);
    let old = mmap(ptr::null_mut(), EXEC_LIMIT.rlim_cur as usize, RW, PRIVATE, -1, 0).unwrap();
    let last = old.add(EXEC_LIMIT.rlim_cur as usize - PAGE);
    let hole = last.add(PAGE);
    assert_eq!(mprotect(hole, PAGE, RW), Err(ENOMEM));
    last.write_volatile(81);
    let limit = Rlimit { rlim_cur: PAGE_SIZE, ..EXEC_LIMIT };
    assert_eq!(unsafe { ffi::setrlimit(RLIMIT_AS, &limit) }, 0);
    assert_eq!(mmap(ptr::null_mut(), PAGE, PROT_NONE, PRIVATE, -1, 0), Err(ENOMEM));
    assert_eq!(mmap(last, 2 * PAGE, RW, PRIVATE | MAP_FIXED, -1, 0), Err(ENOMEM));
    assert_eq!(last.read_volatile(), 81);
    assert_eq!(mmap(old, 1, RW, PRIVATE | MAP_FIXED, -1, 0), Ok(old));
    let reused = core::hint::black_box(ffi::malloc(PAGE));
    assert_eq!(reused, cached);
    ffi::free(reused);
    assert!(core::hint::black_box(ffi::malloc(128 * 1024)).is_null());
    assert_eq!(unsafe { ffi::__dcpu_errno_location().read() }, ENOMEM as i32);

    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(getrlimit(RLIMIT_AS), Ok(limit));
        assert_eq!(last.read_volatile(), 81);
        seteuid(1001).unwrap();
        assert_eq!(setrlimit(RLIMIT_AS, unlimited), Err(EPERM));
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    let size_before_exec = virtual_kib(dcpu32_user::getpid().unwrap());
    assert!(size_before_exec > EXEC_LIMIT.rlim_cur / 1024);
    assert_eq!(execve(b"/bin/vm-probe", &[b"vm-probe", b"after-exec"], &[]), Err(ENOMEM));
    assert_eq!(virtual_kib(dcpu32_user::getpid().unwrap()), size_before_exec);
    assert_eq!(last.read_volatile(), 81);
    setrlimit(RLIMIT_AS, EXEC_LIMIT).unwrap();
    // The old image is already larger than the new limit. Its pages stay
    // mapped until exec commits the independently measured replacement.
    assert_eq!(mmap(ptr::null_mut(), 1, RW, PRIVATE, -1, 0), Err(ENOMEM));
}

unsafe fn mappings() {
    let hint = 0x4040_0000 as *mut u8;
    assert_eq!(mmap(hint, 0, RW, PRIVATE, -1, 0), Err(EINVAL));
    assert_eq!(mmap(hint, 1, PROT_WRITE | PROT_EXEC, PRIVATE, -1, 0), Err(EACCES));
    assert_eq!(mmap(hint, PAGE, RW, MAP_SHARED, 1, 0), Err(EACCES));
    let base = mmap(ptr::null_mut(), 2 * PAGE + 7, RW, PRIVATE, -1, 0).unwrap();
    assert_eq!(base as u32, START);
    let middle = base.add(PAGE);
    let last = base.add(2 * PAGE);
    assert_eq!(last.add(PAGE - 1).read_volatile(), 0);
    base.write_volatile(19);
    middle.write_volatile(41);
    last.write_volatile(53);
    for hint in [POSIX_MADV_NORMAL, POSIX_MADV_RANDOM, POSIX_MADV_SEQUENTIAL,
                 POSIX_MADV_WILLNEED, POSIX_MADV_DONTNEED] {
        assert_eq!(posix_madvise(base, 2 * PAGE + 1, hint), Ok(()));
    }
    assert_eq!(middle.read_volatile(), 41);
    assert_eq!(posix_madvise(base.add(1), 1, POSIX_MADV_NORMAL), Err(EINVAL));
    assert_eq!(posix_madvise(base, 1, u32::MAX), Err(EINVAL));
    assert_eq!(posix_madvise(ptr::null(), 0, POSIX_MADV_NORMAL), Ok(()));
    assert_eq!(posix_madvise(0xffff_f000 as *const u8, PAGE + 1, POSIX_MADV_NORMAL), Err(ENOMEM));
    munmap(middle, 1).unwrap();
    assert_eq!(posix_madvise(base, 2 * PAGE + 1, POSIX_MADV_NORMAL), Err(ENOMEM));
    let errno = dcpu32_user::ffi::__dcpu_errno_location();
    let saved_errno = errno.read();
    errno.write(37);
    assert_eq!(dcpu32_user::ffi::posix_madvise(middle.cast(), PAGE, 0), ENOMEM as i32);
    assert_eq!(errno.read(), 37);
    errno.write(saved_errno);
    assert_eq!(mprotect(base, 3 * PAGE, PROT_NONE), Err(ENOMEM));
    base.write_volatile(25);
    assert_eq!(last.read_volatile(), 53);
    assert_eq!(mmap(base, 128 << 20, RW, PRIVATE | MAP_FIXED, -1, 0), Err(ENOMEM));
    assert_eq!(base.read_volatile(), 25);
    assert_eq!(mmap(middle, PAGE, RW, PRIVATE | MAP_FIXED, -1, 0), Ok(middle));
    assert_eq!(middle.read_volatile(), 0);
    middle.write_volatile(72);
    assert_eq!(munmap(middle.add(1), PAGE), Err(EINVAL));

    let (reader, writer) = pipe().unwrap();
    let input = [b'a'; 32];
    assert_eq!(write(writer, &input), Ok(input.len()));
    assert_eq!(read(reader, slice::from_raw_parts_mut(last, input.len())), Ok(input.len()));
    assert_eq!(slice::from_raw_parts(last, input.len()), &input);
    dcpu32_user::close(reader).unwrap();
    dcpu32_user::close(writer).unwrap();

    let forked = fork().unwrap();
    if forked == 0 {
        assert_eq!(middle.read_volatile(), 72);
        middle.write_volatile(99);
        exit(0);
    }
    assert_eq!(waitpid(forked, 0), Ok((forked, 0)));
    assert_eq!(middle.read_volatile(), 72);

    let faulting = fork().unwrap();
    if faulting == 0 {
        assert_eq!(middle.read_volatile(), 72); // Populate the TLB before changing rights.
        mprotect(middle, 1, PROT_READ).unwrap();
        middle.write_volatile(7);
        exit(99);
    }
    assert_eq!(waitpid(faulting, 0), Ok((faulting, 11)));
    middle.write_volatile(73);

    let code = mmap(hint, PAGE, RW, PRIVATE, -1, 0).unwrap();
    assert_eq!(code, hint);
    // ADDI A, ZERO, 7 ; JALR ZERO, L, 0
    code.cast::<u32>().write(0x4830_0007);
    code.cast::<u32>().add(1).write(0xa338_0000);
    mprotect(code, PAGE, PROT_READ | PROT_EXEC).unwrap();
    let run: extern "C" fn() -> u32 = mem::transmute(code);
    assert_eq!(run(), 7);
    mprotect(code, PAGE, RW).unwrap();
    code.cast::<u32>().write(0x4830_0009);
    mprotect(code, PAGE, PROT_READ | PROT_EXEC).unwrap();
    assert_eq!(run(), 9);
    check_fault_signals(code, middle);
    check_altstack(code);
    munmap(code, PAGE).unwrap();
    munmap(code, PAGE).unwrap(); // Holes are harmless.
    assert_eq!(base.read_volatile(), 25);
    // Keep the mapping occupied so successful exec retires it with the old root.
}

unsafe fn file_mappings() {
    use dcpu32_user::{close, lseek, open, pread, EBADF, ENODEV, O_RDONLY, SEEK_CUR, SEEK_SET};
    use dcpu32_user::signal::SIGBUS;

    let path = b"/map-source";
    let fd = open(path, O_RDONLY).unwrap();
    assert_eq!(lseek(fd, 37, SEEK_SET), Ok(37));
    let file_offset = PAGE as i64;
    let no_hint = ptr::null_mut();
    assert_eq!(mmap(no_hint, PAGE, RW, MAP_PRIVATE, fd, 1), Err(EINVAL));
    assert_eq!(mmap(no_hint, PAGE, RW, MAP_PRIVATE, -1, 0), Err(EBADF));
    let dir = open(b"/bin", O_RDONLY).unwrap();
    assert_eq!(mmap(no_hint, PAGE, PROT_READ, MAP_PRIVATE, dir, 0), Err(ENODEV));
    close(dir).unwrap();

    let mapped = mmap(no_hint, 3 * PAGE, PROT_READ, MAP_PRIVATE, fd, file_offset).unwrap();
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(37));
    close(fd).unwrap();
    assert_eq!(mapped.read_volatile(), b'B');
    assert_eq!(mapped.add(PAGE - 1).read_volatile(), b'B');
    assert_eq!(mapped.add(PAGE).read_volatile(), b'T');
    assert_eq!(mapped.add(PAGE + 12).read_volatile(), b'T');
    assert_eq!(mapped.add(PAGE + 13).read_volatile(), 0);
    assert_eq!(mapped.add(2 * PAGE - 1).read_volatile(), 0);
    mprotect(mapped, PAGE, RW).unwrap();
    mapped.write_volatile(b'P');
    assert_eq!(posix_madvise(mapped, 3 * PAGE, POSIX_MADV_DONTNEED), Ok(()));
    assert_eq!(mapped.read_volatile(), b'P');
    assert_eq!(msync(mapped, 3 * PAGE, MS_SYNC | MS_INVALIDATE), Ok(()));
    let eof = mapped.add(2 * PAGE);
    for (protection, signal) in [(PROT_READ, SIGBUS), (PROT_NONE, SIGSEGV)] {
        let child = fork().unwrap();
        if child == 0 {
            assert_eq!(mapped.read_volatile(), b'P');
            mprotect(eof, PAGE, protection).unwrap();
            eof.read_volatile();
            exit(99);
        }
        assert_eq!(waitpid(child, 0), Ok((child, signal)));
    }

    let fd = open(path, O_RDONLY).unwrap();
    let mut original = [0];
    assert_eq!(pread(fd, &mut original, file_offset), Ok(1));
    assert_eq!(original[0], b'B');
    assert_eq!(mmap(mapped, PAGE, PROT_WRITE | PROT_EXEC, MAP_PRIVATE | MAP_FIXED, fd, 0), Err(EACCES));
    assert_eq!(mapped.read_volatile(), b'P');
    assert_eq!(mmap(mapped, PAGE, PROT_READ, MAP_PRIVATE | MAP_FIXED, fd, 0), Ok(mapped));
    assert_eq!(mapped.read_volatile(), b'A');
    assert_eq!(mapped.add(PAGE).read_volatile(), b'T');
    close(fd).unwrap();
    munmap(mapped, 3 * PAGE).unwrap();

    let fd = open(path, O_RDONLY).unwrap();
    assert_eq!(mmap(no_hint, PAGE, RW, MAP_SHARED, fd, 0), Err(EACCES));
    let shared = mmap(no_hint, 3 * PAGE, PROT_READ, MAP_SHARED, fd, file_offset).unwrap();
    close(fd).unwrap();
    let independent = open(path, O_RDONLY).unwrap();
    let cached = mmap(no_hint, PAGE, PROT_READ, MAP_SHARED, independent, file_offset).unwrap();
    assert_eq!(cached.read_volatile(), b'B');
    let overlap = mmap(no_hint, 3 * PAGE, PROT_READ, MAP_SHARED, independent, 0).unwrap();
    close(independent).unwrap();
    assert_eq!(overlap.read_volatile(), b'A');
    assert_eq!(overlap.add(PAGE).read_volatile(), b'B');
    assert_eq!(overlap.add(2 * PAGE).read_volatile(), b'T');
    assert_eq!(shared.read_volatile(), b'B');
    assert_eq!(posix_madvise(shared, 3 * PAGE, POSIX_MADV_DONTNEED), Ok(()));
    assert_eq!(shared.read_volatile(), b'B');
    let eof = shared.add(2 * PAGE);
    assert_eq!(mprotect(shared, PAGE, RW), Err(EACCES));
    assert_eq!(mprotect(eof, PAGE, RW), Err(EACCES));
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(shared.add(PAGE + 13).read_volatile(), 0);
        assert_eq!(mmap(shared, PAGE, RW, PRIVATE | MAP_FIXED, -1, 0), Ok(shared));
        shared.write_volatile(b'C');
        mprotect(eof, PAGE, PROT_NONE).unwrap();
        mprotect(eof, PAGE, PROT_READ).unwrap();
        assert_eq!(mprotect(eof, PAGE, RW), Err(EACCES));
        eof.read_volatile();
        exit(99);
    }
    assert_eq!(waitpid(child, 0), Ok((child, SIGBUS)));
    assert_eq!(shared.read_volatile(), b'B');
    assert_eq!(mprotect(shared, PAGE, RW), Err(EACCES));
    munmap(shared, 3 * PAGE).unwrap();
    assert_eq!(cached.read_volatile(), b'B');
    assert_eq!(mprotect(cached, PAGE, RW), Err(EACCES));
    munmap(cached, PAGE).unwrap();
    munmap(overlap, 3 * PAGE).unwrap();
}

const MAPPING_SPARE: &[u8] = b"/tmp/vm-spare";
const MAPPING_CREATE: u32 = dcpu32_user::O_CREAT | dcpu32_user::O_EXCL | dcpu32_user::O_RDWR;

unsafe fn shared_tmp_file() {
    use dcpu32_user::{
        close, fstat, ftruncate, lseek, open, open_mode, pread, pwrite, readv, unlink, O_RDONLY, SEEK_SET,
    };
    use dcpu32_user::signal::SIGBUS;
    use dcpu32_user::stat::Timespec;
    use dcpu32_user::time::{clock_gettime, clock_settime, CLOCK_REALTIME};

    let path = b"/tmp/vm-shared";
    let fd = open_mode(path, MAPPING_CREATE, 0o600).unwrap();
    assert_eq!(pwrite(fd, b"ABCDEFG", PAGE as i64 + 1), Ok(7));
    let readonly_fd = open(path, O_RDONLY).unwrap();
    let mapped = mmap(ptr::null_mut(), 3 * PAGE, PROT_READ, MAP_SHARED, fd, 0).unwrap();
    let readonly = mmap(ptr::null_mut(), 2 * PAGE, PROT_READ, MAP_SHARED, readonly_fd, PAGE as i64).unwrap();
    close(readonly_fd).unwrap();
    let second = mapped.add(PAGE);
    assert_eq!(mapped.read_volatile(), 0);
    assert_eq!(readonly.add(1).read_volatile(), b'A');
    assert_eq!(mprotect(readonly, PAGE, RW), Err(EACCES));
    assert_eq!(mprotect(readonly.add(PAGE), PAGE, RW), Err(EACCES));
    mprotect(second, PAGE, RW).unwrap();

    let times = |fd| {
        let stat = fstat(fd).unwrap();
        (stat.st_mtim, stat.st_ctim)
    };
    let initial = times(fd);
    let clock = clock_gettime(CLOCK_REALTIME).unwrap();
    clock_settime(CLOCK_REALTIME, Timespec::new(clock.tv_sec + 1, 0)).unwrap();
    assert_eq!(msync(readonly, PAGE, MS_SYNC), Ok(()));
    assert_eq!(times(fd), initial);
    second.add(1).write_volatile(b'A');
    assert_eq!(msync(readonly, PAGE, MS_ASYNC), Ok(()));
    let written = times(fd);
    assert_ne!(written.0, initial.0);
    assert_ne!(written.1, initial.1);
    clock_settime(CLOCK_REALTIME, Timespec::new(clock.tv_sec + 2, 0)).unwrap();
    assert_eq!(msync(second, PAGE, MS_SYNC), Ok(()));
    assert_eq!(times(fd), written);

    let buffer = slice::from_raw_parts_mut(second.add(1), 1);
    assert_eq!(lseek(fd, PAGE as i64 + 1, SEEK_SET), Ok(PAGE as i64 + 1));
    assert_eq!(readv(fd, &mut [&mut *buffer]), Ok(1));
    assert_eq!(buffer, b"A");
    assert_eq!(msync(second, 1, MS_SYNC), Ok(()));
    let copied = times(fd);
    assert_ne!(copied.0, written.0);
    assert_ne!(copied.1, written.1);

    let (written_read, written_write) = pipe().unwrap();
    let (resume_read, resume_write) = pipe().unwrap();
    let writer = fork().unwrap();
    if writer == 0 {
        close(written_read).unwrap();
        close(resume_write).unwrap();
        second.add(1).write_volatile(b'A');
        assert_eq!(write(written_write, b"!"), Ok(1));
        close(written_write).unwrap();
        assert_eq!(read(resume_read, &mut [0]), Ok(1));
        close(resume_read).unwrap();
        second.add(1).write_volatile(b'A');
        exit(0);
    }
    close(written_write).unwrap();
    close(resume_read).unwrap();
    assert_eq!(read(written_read, &mut [0]), Ok(1));
    close(written_read).unwrap();
    clock_settime(CLOCK_REALTIME, Timespec::new(clock.tv_sec + 3, 0)).unwrap();
    assert_eq!(msync(readonly, PAGE, MS_SYNC), Ok(()));
    let first_child_write = times(fd);
    assert_ne!(first_child_write, copied);
    clock_settime(CLOCK_REALTIME, Timespec::new(clock.tv_sec + 4, 0)).unwrap();
    assert_eq!(write(resume_write, b"!"), Ok(1));
    close(resume_write).unwrap();
    assert_eq!(waitpid(writer, 0), Ok((writer, 0)));
    assert_eq!(msync(readonly, PAGE, MS_SYNC), Ok(()));
    assert_ne!(times(fd), first_child_write);
    clock_settime(CLOCK_REALTIME, clock).unwrap();

    second.add(2).write_volatile(b'Z');
    let mut buffer = [0; 7];
    assert_eq!(pread(fd, &mut buffer, PAGE as i64 + 1), Ok(7));
    assert_eq!(&buffer, b"AZCDEFG");
    assert_eq!(pwrite(fd, b"xyz12", PAGE as i64 + 2), Ok(5));
    assert_eq!(readonly.add(1).read_volatile(), b'A');
    assert_eq!(readonly.add(2).read_volatile(), b'x');
    assert_eq!(readonly.add(6).read_volatile(), b'2');
    assert_eq!(readonly.add(7).read_volatile(), b'G');

    second.add(8).write_volatile(b'!');
    assert_eq!(fstat(fd).unwrap().st_size, PAGE as i64 + 8);
    assert_eq!(pread(fd, &mut buffer, PAGE as i64 + 8), Ok(0));
    let last = mmap(ptr::null_mut(), PAGE, PROT_READ, MAP_SHARED, fd, PAGE as i64).unwrap();
    assert_eq!(last.add(7).read_volatile(), b'G');
    assert_eq!(last.add(8).read_volatile(), 0);
    munmap(last, PAGE).unwrap();
    second.add(8).write_volatile(b'!');
    ftruncate(fd, PAGE as i64 + 9).unwrap();
    assert_eq!(pread(fd, &mut buffer[..1], PAGE as i64 + 8), Ok(1));
    assert_eq!(buffer[0], 0);
    ftruncate(fd, PAGE as i64 + 8).unwrap();
    close(fd).unwrap();
    unlink(path).unwrap();
    assert_eq!(msync(readonly, 2 * PAGE, MS_SYNC), Ok(()));
    assert_eq!(msync(mapped, 1, MS_ASYNC | MS_INVALIDATE), Ok(()));
    assert_eq!(msync(mapped, 0, MS_SYNC), Ok(()));
    assert_eq!(msync(mapped.add(1), PAGE, MS_SYNC), Err(EINVAL));
    assert_eq!(msync(mapped, PAGE, MS_ASYNC | MS_SYNC), Err(EINVAL));
    assert_eq!(msync(mapped, PAGE, MS_INVALIDATE), Err(EINVAL));

    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(mprotect(readonly, PAGE, RW), Err(EACCES));
        second.add(1).write_volatile(b'Y');
        mapped.add(2 * PAGE).read_volatile();
        exit(99);
    }
    assert_eq!(waitpid(child, 0), Ok((child, SIGBUS)));
    assert_eq!(readonly.add(1).read_volatile(), b'Y');
    munmap(readonly.add(PAGE), PAGE).unwrap();
    assert_eq!(msync(readonly, 2 * PAGE, MS_SYNC), Err(ENOMEM));
    munmap(readonly, PAGE).unwrap();
    munmap(mapped, 3 * PAGE).unwrap();
}

unsafe fn last_shared_mapping_times() {
    use dcpu32_user::{close, fstat, open, open_mode, pwrite, unlink, O_RDONLY};
    use dcpu32_user::signal::{pause, SIGALRM};
    use dcpu32_user::stat::Timespec;
    use dcpu32_user::time::{
        clock_gettime, clock_settime, timer_create, timer_settime, Itimerspec,
        CLOCK_MONOTONIC, CLOCK_REALTIME,
    };

    let path = b"/tmp/vm-unmap-times";
    let fd = open_mode(path, MAPPING_CREATE, 0o600).unwrap();
    assert_eq!(pwrite(fd, b"x", 0), Ok(1));
    let initial = fstat(fd).unwrap();
    let clock = clock_gettime(CLOCK_REALTIME).unwrap();
    clock_settime(CLOCK_REALTIME, Timespec::new(clock.tv_sec + 1, 0)).unwrap();

    let readonly_fd = open(path, O_RDONLY).unwrap();
    assert_eq!(mmap(ptr::null_mut(), PAGE, RW, MAP_SHARED, readonly_fd, 0), Err(EACCES));
    let denied = fstat(fd).unwrap();
    assert_eq!(denied.st_atim, initial.st_atim);
    assert_eq!(denied.st_mtim, initial.st_mtim);
    assert_eq!(denied.st_ctim, initial.st_ctim);
    let reader = mmap(ptr::null_mut(), PAGE, PROT_READ, MAP_SHARED, readonly_fd, 0).unwrap();
    let accessed = fstat(fd).unwrap();
    assert_ne!(accessed.st_atim, initial.st_atim);
    assert_eq!(accessed.st_mtim, initial.st_mtim);
    assert_eq!(accessed.st_ctim, initial.st_ctim);
    assert_eq!(reader.read_volatile(), b'x');
    close(readonly_fd).unwrap();

    let writable = mmap(ptr::null_mut(), PAGE, RW, MAP_SHARED, fd, 0).unwrap();
    let mapped_atime = fstat(fd).unwrap().st_atim;
    writable.write_volatile(b'y');
    munmap(writable, PAGE).unwrap();
    assert_eq!(reader.read_volatile(), b'y');
    munmap(reader, PAGE).unwrap();
    let unmapped = fstat(fd).unwrap();
    assert_ne!(unmapped.st_mtim, initial.st_mtim);
    assert_ne!(unmapped.st_ctim, initial.st_ctim);
    assert_eq!(unmapped.st_atim, mapped_atime);

    clock_settime(CLOCK_REALTIME, Timespec::new(clock.tv_sec + 2, 0)).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        let writable = mmap(ptr::null_mut(), PAGE, RW, MAP_SHARED, fd, 0).unwrap();
        close(fd).unwrap();
        let timer = timer_create(CLOCK_MONOTONIC, None).unwrap();
        writable.write_volatile(b'z');
        timer_settime(timer, 0, Itimerspec {
            it_interval: Timespec::new(0, 0),
            it_value: Timespec::new(0, 10_000_000),
        }).unwrap();
        let _ = pause();
        exit(99);
    }
    assert_eq!(waitpid(child, 0), Ok((child, SIGALRM)));
    let exited = fstat(fd).unwrap();
    assert_ne!(exited.st_mtim, unmapped.st_mtim);
    assert_ne!(exited.st_ctim, unmapped.st_ctim);
    assert_ne!(exited.st_atim, unmapped.st_atim);
    clock_settime(CLOCK_REALTIME, clock).unwrap();
    close(fd).unwrap();
    unlink(path).unwrap();
}

unsafe fn live_shared_mapping_times() {
    use dcpu32_user::{close, fstat, open_mode, pwrite, unlink};
    use dcpu32_user::stat::Timespec;
    use dcpu32_user::time::{clock_gettime, clock_settime, nanosleep, CLOCK_REALTIME};

    let path = b"/tmp/vm-live-map-times";
    let fd = open_mode(path, MAPPING_CREATE, 0o600).unwrap();
    assert_eq!(pwrite(fd, b"x", 0), Ok(1));
    let map = mmap(ptr::null_mut(), PAGE, RW, MAP_SHARED, fd, 0).unwrap();
    let initial = fstat(fd).unwrap();
    let clock = clock_gettime(CLOCK_REALTIME).unwrap();
    let wait = || nanosleep(Timespec::new(0, 250_000_000), None).unwrap();
    let mut previous = initial;
    for (step, byte) in [(1, b'y'), (2, b'z')] {
        clock_settime(CLOCK_REALTIME, Timespec::new(clock.tv_sec + step, 0)).unwrap();
        map.write_volatile(byte);
        wait();
        let written = fstat(fd).unwrap();
        assert_ne!(written.st_mtim, previous.st_mtim);
        assert_ne!(written.st_ctim, previous.st_ctim);
        assert_eq!(written.st_atim, initial.st_atim);
        previous = written;
    }
    wait();
    let clean = fstat(fd).unwrap();
    assert_eq!(clean.st_mtim, previous.st_mtim);
    assert_eq!(clean.st_ctim, previous.st_ctim);
    assert_eq!(map.read_volatile(), b'z');
    munmap(map, PAGE).unwrap();
    clock_settime(CLOCK_REALTIME, clock).unwrap();
    close(fd).unwrap();
    unlink(path).unwrap();
}

fn assert_tmp_slot_available() {
    let fd = dcpu32_user::open_mode(MAPPING_SPARE, MAPPING_CREATE, 0o600).unwrap();
    dcpu32_user::close(fd).unwrap();
    dcpu32_user::unlink(MAPPING_SPARE).unwrap();
}

unsafe fn mapping_file_lifetime() {
    use dcpu32_user::{close, open_mode, unlink, ENOSPC};

    let mut name = *b"/tmp/vm-fill-a";
    for suffix in b'a'..=b'o' {
        *name.last_mut().unwrap() = suffix;
        close(open_mode(&name, MAPPING_CREATE, 0o600).unwrap()).unwrap();
    }
    let path = b"/tmp/vm-deleted";
    for (visibility, exec) in [(MAP_PRIVATE, false), (MAP_PRIVATE, true), (MAP_SHARED, true)] {
        let fd = open_mode(path, MAPPING_CREATE, 0o600).unwrap();
        assert_eq!(write(fd, b"P"), Ok(1));
        let mapped = mmap(ptr::null_mut(), 2 * PAGE, RW, visibility, fd, 0).unwrap();
        assert_eq!(mapped.read_volatile(), b'P');
        close(fd).unwrap();
        unlink(path).unwrap();
        assert_eq!(open_mode(MAPPING_SPARE, MAPPING_CREATE, 0o600), Err(ENOSPC));
        // Replace the only resident file page. The EOF page still pins the file.
        assert_eq!(mmap(mapped, PAGE, RW, PRIVATE | MAP_FIXED, -1, 0), Ok(mapped));
        assert_eq!(mapped.read_volatile(), 0);
        assert_eq!(open_mode(MAPPING_SPARE, MAPPING_CREATE, 0o600), Err(ENOSPC));

        let (reader, writer) = pipe().unwrap();
        let child = fork().unwrap();
        if child == 0 {
            close(writer).unwrap();
            assert_eq!(read(reader, &mut [0]), Ok(1));
            close(reader).unwrap();
            if exec {
                match execve(b"/bin/vm-probe", &[b"vm-probe", b"mapping-exec"], &[]) {
                    Ok(never) => match never {},
                    Err(_) => exit(99),
                }
            }
            exit(0);
        }
        close(reader).unwrap();
        munmap(mapped, 2 * PAGE).unwrap();
        assert_eq!(open_mode(MAPPING_SPARE, MAPPING_CREATE, 0o600), Err(ENOSPC));
        assert_eq!(write(writer, b"U"), Ok(1));
        close(writer).unwrap();
        assert_eq!(waitpid(child, 0), Ok((child, 0)));
        assert_tmp_slot_available();
    }
    for suffix in b'a'..=b'o' {
        *name.last_mut().unwrap() = suffix;
        unlink(&name).unwrap();
    }
}

unsafe fn shared_mappings() {
    use dcpu32_user::close;

    let shared = mmap(ptr::null_mut(), 2 * PAGE, RW, MAP_SHARED | MAP_ANONYMOUS, -1, 0).unwrap();
    let other = shared.add(PAGE);
    assert_eq!(shared.read_volatile(), 0);
    assert_eq!(other.read_volatile(), 0);
    shared.write_volatile(19);
    let (parent_read, child_write) = pipe().unwrap();
    let (child_read, parent_write) = pipe().unwrap();
    let child = fork().unwrap();
    let mut notification = [0];
    if child == 0 {
        close(parent_read).unwrap();
        close(parent_write).unwrap();
        assert_eq!(shared.read_volatile(), 19);
        shared.write_volatile(41);
        other.write_volatile(71);
        assert_eq!(write(child_write, b"!"), Ok(1));
        assert_eq!(read(child_read, &mut notification), Ok(1));
        assert_eq!(shared.read_volatile(), 53);
        mprotect(shared, PAGE, PROT_READ).unwrap();
        assert_eq!(mmap(shared, PAGE, RW, PRIVATE | MAP_FIXED, -1, 0), Ok(shared));
        assert_eq!(shared.read_volatile(), 0);
        shared.write_volatile(99);
        munmap(other, PAGE).unwrap();
        exit(0);
    }
    close(child_read).unwrap();
    close(child_write).unwrap();
    assert_eq!(read(parent_read, &mut notification), Ok(1));
    assert_eq!(shared.read_volatile(), 41);
    shared.write_volatile(53);
    assert_eq!(write(parent_write, b"!"), Ok(1));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(shared.read_volatile(), 53);
    assert_eq!(other.read_volatile(), 71);
    close(parent_read).unwrap();
    close(parent_write).unwrap();
    munmap(shared, 2 * PAGE).unwrap();
}

#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    use core::fmt::{self, Write};

    struct Diagnostic;
    impl Write for Diagnostic {
        fn write_str(&mut self, text: &str) -> fmt::Result {
            dcpu32_user::write(2, text.as_bytes()).map(|_| ()).map_err(|_| fmt::Error)
        }
    }
    let _ = writeln!(Diagnostic, "{info}");
    exit(127)
}

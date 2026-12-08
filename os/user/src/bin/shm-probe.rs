#![no_std]
#![no_main]

use core::{panic::PanicInfo, ptr::null};
use dcpu32_guest::{Args, StartBlock};
use dcpu32_user::{
    execve, exit, fexecve, ffi, fork, getpid, open, waitpid, write, EACCES, EINVAL, ENOENT, O_RDONLY,
    config::SC_XOPEN_SHM,
    sysv_shared_memory::{self as shm, IPC_CREAT, IPC_EXCL, SHM_RDONLY, SHM_RND, SHMLBA},
    vm::{self, MAP_ANONYMOUS, MAP_PRIVATE, PROT_READ, PROT_WRITE},
};

const KEY: i32 = 688;
const PATH: &[u8] = b"/shm-probe";
const PAGE: usize = SHMLBA as usize;
const START: usize = dcpu32_os_abi::vm::START as usize;

#[no_mangle]
unsafe extern "C" fn _start(block: *const StartBlock) -> ! {
    let after_exec = !block.is_null()
        && unsafe { Args::from_start(&*block) }.unwrap().get(1) == Some(b"after-exec");
    if after_exec {
        let id = shm::shmget(KEY, 0, 0).unwrap();
        assert_eq!(shm::status(id).unwrap().attachments, 2);
        assert_eq!(unsafe { shm::shmdt(START as *const u8) }, Err(EINVAL));
        exit(23);
    }
    exercise();
    let text = b"System V shared memory ok\n";
    assert_eq!(write(1, text), Ok(text.len()));
    exit(0);
}

#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    if let Some(location) = info.location() {
        let line = location.line();
        let digits = [
            b'0' + (line / 100 % 10) as u8,
            b'0' + (line / 10 % 10) as u8,
            b'0' + (line % 10) as u8,
            b'\n',
        ];
        let _ = write(2, b"shm probe failed at line ");
        let _ = write(2, &digits);
    }
    exit(127);
}

fn exercise() {
    assert_eq!(ffi::sysconf(SC_XOPEN_SHM), 1);
    let id = shm::shmget(KEY, PAGE + 1, IPC_CREAT | IPC_EXCL | 0o600).unwrap();
    let status = shm::status(id).unwrap();
    assert_eq!(status.size, PAGE as u32 + 1);
    assert_eq!(status.creator_pid, getpid().unwrap() as i32);
    assert_eq!(status.attachments, 0);

    let write_view = shm::shmat(id, null(), 0).unwrap();
    assert_eq!(write_view as usize, START);
    let fixed = (START + 4 * PAGE) as *mut u8;
    let read_view = shm::shmat(id, fixed.wrapping_add(17), SHM_RDONLY | SHM_RND).unwrap();
    assert_eq!(read_view, fixed);
    assert_eq!(unsafe { vm::mprotect(read_view, PAGE, PROT_READ | PROT_WRITE) }, Err(EACCES));
    assert_eq!(unsafe { vm::munmap(write_view, PAGE) }, Err(EINVAL));
    assert_eq!(unsafe { shm::shmdt(write_view.wrapping_add(PAGE)) }, Err(EINVAL));
    assert_eq!(unsafe { read_view.add(PAGE).read_volatile() }, 0);
    unsafe { write_view.add(PAGE).write_volatile(44) };
    assert_eq!(unsafe { read_view.add(PAGE).read_volatile() }, 44);

    let ordinary = unsafe {
        vm::mmap(core::ptr::null_mut(), PAGE, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0)
    }.unwrap();
    unsafe { ordinary.write_volatile(88) };
    assert_eq!(shm::shmat(id, ordinary, SHM_RDONLY), Err(EINVAL));
    assert_eq!(unsafe { ordinary.read_volatile() }, 88);
    unsafe { vm::munmap(ordinary, PAGE) }.unwrap();

    for (index, use_fd) in [false, true].into_iter().enumerate() {
        let child = fork().unwrap();
        if child == 0 {
            assert_eq!(shm::status(id).unwrap().attachments, 4);
            assert_eq!(unsafe { read_view.add(PAGE).read_volatile() }, 44 + index as u8);
            unsafe { write_view.add(PAGE).write_volatile(45 + index as u8) };
            assert_eq!(execve(b"/missing-shm-probe", &[], &[]), Err(ENOENT));
            assert_eq!(shm::status(id).unwrap().attachments, 4);
            let args = [PATH, &b"after-exec"[..]];
            let error = if use_fd {
                let fd = open(PATH, O_RDONLY).unwrap();
                fexecve(fd, &args, &[]).unwrap_err()
            } else {
                execve(PATH, &args, &[]).unwrap_err()
            };
            exit(error as i32);
        }
        assert_eq!(waitpid(child, 0), Ok((child, 23 << 8)));
        assert_eq!(shm::status(id).unwrap().attachments, 2);
        assert_eq!(unsafe { read_view.add(PAGE).read_volatile() }, 45 + index as u8);
    }

    shm::remove(id).unwrap();
    assert_eq!(shm::status(id), Err(EINVAL));
    assert_eq!(shm::shmat(id, null(), 0), Err(EINVAL));
    assert_eq!(shm::shmget(KEY, 0, 0), Err(ENOENT));
    let replacement = shm::shmget(KEY, PAGE + 1, IPC_CREAT | IPC_EXCL | 0o600).unwrap();
    assert_ne!(replacement, id);
    let zero = shm::shmat(replacement, null(), 0).unwrap();
    assert_eq!(unsafe { zero.add(PAGE).read_volatile() }, 0);
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(shm::status(replacement).unwrap().attachments, 2);
        assert_eq!(unsafe { read_view.add(PAGE).read_volatile() }, 46);
        unsafe { shm::shmdt(read_view) }.unwrap();
        exit(11);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 11 << 8)));
    assert_eq!(shm::status(replacement).unwrap().attachments, 1);
    assert_eq!(unsafe { read_view.add(PAGE).read_volatile() }, 46);
    for view in [write_view, read_view, zero] {
        unsafe { shm::shmdt(view) }.unwrap();
    }
    assert_eq!(shm::status(replacement).unwrap().attachments, 0);
    shm::remove(replacement).unwrap();
}

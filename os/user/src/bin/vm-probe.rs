#![no_std]
#![no_main]

use core::{mem, panic::PanicInfo, ptr, slice};
use dcpu32_guest::{Args, StartBlock};
use dcpu32_os_abi::vm::START;
use dcpu32_user::{
    execve, exit, fork, pipe, read, waitpid, write, EACCES, EINVAL, ENOMEM, EOPNOTSUPP,
    vm::{mmap, mprotect, munmap, MAP_ANONYMOUS, MAP_FIXED, MAP_PRIVATE, MAP_SHARED,
         PAGE_SIZE, PROT_EXEC, PROT_NONE, PROT_READ, PROT_WRITE},
};

const PAGE: usize = PAGE_SIZE as usize;
const PRIVATE: u32 = MAP_PRIVATE | MAP_ANONYMOUS;
const RW: u32 = PROT_READ | PROT_WRITE;

#[no_mangle]
unsafe extern "C" fn _start(block: *const StartBlock) -> ! {
    if let Some(block) = unsafe { block.as_ref() } {
        let args = unsafe { Args::from_start(block) }.unwrap();
        assert_eq!(args.get(1), Some(b"after-exec".as_slice()));
        let page = unsafe { mmap(ptr::null_mut(), PAGE, RW, PRIVATE, -1, 0) }.unwrap();
        assert_eq!(page as u32, START);
        assert_eq!(unsafe { page.read_volatile() }, 0);
        let message = b"vm ok\n";
        exit(i32::from(write(1, message) != Ok(message.len())));
    }
    unsafe { mappings() };
    match execve(b"/bin/vm-probe", &[b"vm-probe", b"after-exec"], &[]) {
        Ok(never) => match never {},
        Err(_) => panic!("exec failed"),
    }
}

unsafe fn mappings() {
    let hint = 0x4040_0000 as *mut u8;
    assert_eq!(mmap(hint, 0, RW, PRIVATE, -1, 0), Err(EINVAL));
    assert_eq!(mmap(hint, 1, PROT_WRITE | PROT_EXEC, PRIVATE, -1, 0), Err(EACCES));
    assert_eq!(mmap(hint, PAGE, RW, MAP_SHARED | MAP_ANONYMOUS, -1, 0), Err(EOPNOTSUPP));
    assert_eq!(mmap(hint, PAGE, RW, MAP_PRIVATE, 1, 0), Err(EOPNOTSUPP));
    let base = mmap(ptr::null_mut(), 2 * PAGE + 7, RW, PRIVATE, -1, 0).unwrap();
    assert_eq!(base as u32, START);
    let middle = base.add(PAGE);
    let last = base.add(2 * PAGE);
    assert_eq!(last.add(PAGE - 1).read_volatile(), 0);
    base.write_volatile(19);
    middle.write_volatile(41);
    last.write_volatile(53);
    munmap(middle, 1).unwrap();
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
    munmap(code, PAGE).unwrap();
    munmap(code, PAGE).unwrap(); // Holes are harmless.
    assert_eq!(base.read_volatile(), 25);
    // Keep the mapping occupied so successful exec retires it with the old root.
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    exit(127)
}

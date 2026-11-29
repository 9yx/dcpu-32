#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use core::{alloc::{GlobalAlloc, Layout}, ffi::{c_char, c_void}, ptr, slice};
use dcpu32_user::{
    allocator::Allocator,
    exit, fork, waitpid, write, EINVAL, ENOMEM,
    ffi::{__dcpu_errno_location, aligned_alloc, asprintf, calloc, fclose, fgetc, fopen, free, fwrite,
          getdelim, getline, malloc, posix_memalign, realloc, reallocarray, rewind, ungetc},
};

#[no_mangle]
extern "C" fn _start() -> ! {
    exit(run())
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
    exit(127)
}

#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

fn run() -> i32 {
    unsafe {
        allocator_contract();
        dynamic_stdio();
        environment_oom();
    }
    let message = b"heap ok\n";
    i32::from(write(1, message) != Ok(message.len()))
}

unsafe fn environment_oom() {
    use dcpu32_user::{
        ffi::{environ, getenv, putenv, setenv},
        vm::{mmap, MAP_ANONYMOUS, MAP_PRIVATE, PROT_READ, PROT_WRITE},
    };
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(setenv(c"KEY".as_ptr(), c"kept".as_ptr(), 1), 0);
        let before = ptr::addr_of!(environ).read();
        let old = getenv(c"KEY".as_ptr());
        let map = |length| mmap(ptr::null_mut(), length, PROT_READ | PROT_WRITE,
                                MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        let value = map(64 << 10).unwrap();
        value.write_bytes(b'x', (64 << 10) - 1);
        for length in [1 << 20, 1 << 18, 64 << 10] {
            loop {
                if let Err(error) = map(length) {
                    assert_eq!(error, ENOMEM);
                    break;
                }
            }
        }
        assert_eq!(setenv(c"KEY".as_ptr(), value.cast(), 1), -1);
        assert_eq!(__dcpu_errno_location().read(), ENOMEM as i32);
        assert_eq!(ptr::addr_of!(environ).read(), before);
        assert_eq!(getenv(c"KEY".as_ptr()), old);
        assert_eq!(core::ffi::CStr::from_ptr(old).to_bytes(), b"kept");

        let single_byte = Layout::from_size_align(1, 1).unwrap();
        while !ALLOCATOR.alloc(single_byte).is_null() {}
        assert_eq!(setenv(c"KEY".as_ptr(), c"ignored".as_ptr(), 0), 0);
        assert_eq!(getenv(c"KEY".as_ptr()), old);
        let mut assignments = [*b"V00=1\0"; 40];
        let mut vector = [ptr::null_mut(); 41];
        for (index, assignment) in assignments.iter_mut().enumerate() {
            assignment[1] += (index / 10) as u8;
            assignment[2] += (index % 10) as u8;
            vector[index] = assignment.as_mut_ptr().cast();
        }
        environ = vector.as_mut_ptr();
        assert_eq!(putenv(c"OTHER=2".as_ptr().cast_mut()), -1);
        assert_eq!(__dcpu_errno_location().read(), ENOMEM as i32);
        assert_eq!(ptr::addr_of!(environ).read(), vector.as_mut_ptr());
        assert!(getenv(c"OTHER".as_ptr()).is_null());
        assert_eq!(getenv(c"V39".as_ptr()), vector[39].add(4));
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
}

unsafe fn allocator_contract() {
    let a = malloc(64).cast::<u8>();
    let b = malloc(128);
    let guard = malloc(32).cast::<u8>();
    assert!(!a.is_null() && !b.is_null() && !guard.is_null());
    assert_eq!(a as usize % 8, 0);
    a.write_bytes(19, 64);
    guard.write(61);
    free(b);
    let grown = realloc(a.cast(), 160).cast::<u8>();
    assert_eq!(grown, a);
    assert_eq!(slice::from_raw_parts(grown, 64), &[19; 64]);
    assert!(realloc(grown.cast(), 32 << 20).is_null());
    assert_eq!(__dcpu_errno_location().read(), ENOMEM as i32);
    assert!(reallocarray(grown.cast(), usize::MAX, 7).is_null());
    assert_eq!(slice::from_raw_parts(grown, 64), &[19; 64]);
    let forked = fork().unwrap();
    if forked == 0 {
        assert_eq!(guard.read(), 61);
        free(grown.cast());
        let local = calloc(1, 160);
        assert_eq!(local, grown.cast());
        assert_eq!(local.cast::<u8>().read(), 0);
        free(local);
        exit(0);
    }
    assert_eq!(waitpid(forked, 0), Ok((forked, 0)));
    assert_eq!(grown.read(), 19);
    free(grown.cast());
    let zeroed = calloc(20, 8);
    assert_eq!(zeroed, grown.cast());
    assert_eq!(slice::from_raw_parts(zeroed.cast::<u8>(), 160), &[0; 160]);
    assert_eq!(guard.read(), 61);
    free(zeroed);
    free(guard.cast());

    let mut aligned = ptr::dangling_mut::<c_void>();
    let sentinel = aligned;
    __dcpu_errno_location().write(77);
    assert_eq!(posix_memalign(&mut aligned, 3, 25), EINVAL as i32);
    assert_eq!(aligned, sentinel);
    assert_eq!(__dcpu_errno_location().read(), 77);
    assert_eq!(posix_memalign(&mut aligned, 8192, 17), 0);
    assert_eq!(aligned as usize % 8192, 0);
    free(aligned);
    free(ptr::null_mut());
    assert_eq!(__dcpu_errno_location().read(), 77);
    assert!(aligned_alloc(8, 3).is_null());
    assert_eq!(__dcpu_errno_location().read(), EINVAL as i32);
    let zero = malloc(0);
    assert!(!zero.is_null());
    let replacement = realloc(zero, 0);
    assert!(!replacement.is_null());
    free(replacement);

    let layout = Layout::from_size_align(32, 256).unwrap();
    let block = ALLOCATOR.alloc(layout);
    assert!(!block.is_null());
    block.write_bytes(0xa5, 32);
    let larger = ALLOCATOR.realloc(block, layout, 2048);
    assert!(!larger.is_null());
    assert_eq!(larger as usize % 256, 0);
    assert_eq!(slice::from_raw_parts(larger, 32), &[0xa5; 32]);
    ALLOCATOR.dealloc(larger, Layout::from_size_align(2048, 256).unwrap());

    let mut values = Vec::new();
    values.extend(0..2000u32);
    assert_eq!(values.len(), 2000);
    assert_eq!(values.iter().copied().sum::<u32>(), 1_999_000);
}

unsafe fn dynamic_stdio() {
    let mut formatted: *mut c_char = ptr::null_mut();
    assert_eq!(asprintf(&mut formatted, c"text:%0500u".as_ptr(), 42u32), 505);
    assert_eq!(slice::from_raw_parts(formatted.cast::<u8>(), 5), b"text:");
    assert_eq!(slice::from_raw_parts(formatted.cast::<u8>().add(502), 4), b"042\0");
    free(formatted.cast());
    assert_eq!(asprintf(&mut formatted, c"prefix:%*d".as_ptr(), 32 << 20, 1), -1);
    assert!(formatted.is_null());
    assert_eq!(__dcpu_errno_location().read(), ENOMEM as i32);
    assert_eq!(asprintf(&mut formatted, c"".as_ptr()), 0);
    assert_eq!(formatted.read(), 0);
    free(formatted.cast());

    let stream = fopen(c"/tmp/records".as_ptr(), c"w+".as_ptr());
    assert!(!stream.is_null());
    let body = [b'a'; 600];
    assert_eq!(fwrite(body.as_ptr().cast(), 1, body.len(), stream), body.len());
    assert_eq!(fwrite(b"\0last".as_ptr().cast(), 1, 5, stream), 5);
    rewind(stream);
    let mut capacity = 8;
    let mut line = malloc(capacity).cast::<c_char>();
    assert_eq!(getdelim(&mut line, &mut capacity, 0, stream), 601);
    assert!(capacity >= 602);
    assert_eq!(slice::from_raw_parts(line.cast::<u8>(), 600), &body);
    assert_eq!(slice::from_raw_parts(line.cast::<u8>().add(600), 2), &[0, 0]);
    assert_eq!(getline(&mut line, &mut capacity, stream), 4);
    assert_eq!(slice::from_raw_parts(line.cast::<u8>(), 5), b"last\0");
    __dcpu_errno_location().write(77);
    assert_eq!(getline(&mut line, &mut capacity, stream), -1);
    assert_eq!(__dcpu_errno_location().read(), 77);
    rewind(stream);
    assert_eq!(ungetc(10, stream), 10);
    assert_eq!(getline(&mut line, &mut capacity, stream), 1);
    assert_eq!(fgetc(stream), 97);
    assert_eq!(fclose(stream), 0);
    free(line.cast());
}

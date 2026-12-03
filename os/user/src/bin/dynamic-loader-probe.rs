//! Load an ELF32 shared object through the guest file service.
#![no_std]
#![no_main]

use core::ptr;
use dcpu32_user::{dynamic::{Error, Library}, exit, fork, signal::SIGSEGV, vm, waitpid, write};

dcpu32_user::entry!(run);

extern "C" fn hook() -> u32 { 91 }

fn free_region() -> *mut u8 {
    let length = 128 * 1024;
    let address = unsafe { vm::mmap(ptr::null_mut(), length, vm::PROT_READ, vm::MAP_PRIVATE | vm::MAP_ANONYMOUS, -1, 0) }.unwrap();
    unsafe { vm::munmap(address, length) }.unwrap();
    address
}

fn run() -> i32 {
    let baseline = free_region();
    for _ in 0..3 {
        assert!(matches!(Library::open(b"/libfixture.so"), Err(Error::UndefinedSymbol)));
        assert_eq!(free_region(), baseline);
    }
    let library = Library::open_with(b"/libfixture.so", |name| (name == b"library_hook").then_some(hook as *const () as u32)).unwrap();
    let address = library.symbol(b"address").unwrap().unwrap();
    let getter = unsafe { core::mem::transmute::<*mut u8, extern "C" fn() -> *mut u32>(address) };
    let counter = library.symbol(b"counter").unwrap().unwrap().cast::<u32>();
    assert_eq!(getter(), counter);
    assert_eq!(unsafe { counter.read() }, 0);
    unsafe { counter.write(27) };
    assert_eq!(unsafe { getter().read() }, 27);
    let table = library.symbol(b"function_table").unwrap().unwrap().cast::<u32>();
    assert_eq!(unsafe { table.read() }, address as u32);
    let imported = unsafe { core::mem::transmute::<u32, extern "C" fn() -> u32>(table.add(1).read()) };
    assert_eq!(imported(), 91);
    assert!(library.symbol(b"private_function").unwrap().is_none());
    let child = fork().unwrap();
    if child == 0 {
        unsafe { address.cast::<u32>().write_volatile(0) };
        exit(99);
    }
    let (_, status) = waitpid(child, 0).unwrap();
    assert_eq!(status & 0x7f, SIGSEGV as i32);
    drop(library);
    assert_eq!(free_region(), baseline);
    write(1, b"9P shared object loaded and executed\n").unwrap();
    0
}

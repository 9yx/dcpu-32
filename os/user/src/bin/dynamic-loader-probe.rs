//! Load an ELF32 shared object through the guest file service.
#![no_std]
#![no_main]

use core::{ffi::{c_void, CStr}, mem::MaybeUninit, ptr};
use dcpu32_user::{dynamic::{Error, Library}, exit, ffi, fork, signal::SIGSEGV, vm, waitpid, write};

dcpu32_user::entry!(run);

extern "C" fn hook() -> u32 { 91 }

#[no_mangle]
extern "C" fn program_hook() -> u32 { 101 }

fn free_region() -> *mut u8 {
    let length = 128 * 1024;
    let address = unsafe { vm::mmap(ptr::null_mut(), length, vm::PROT_READ, vm::MAP_PRIVATE | vm::MAP_ANONYMOUS, -1, 0) }.unwrap();
    unsafe { vm::munmap(address, length) }.unwrap();
    address
}

const NOW: i32 = 2;
const LAZY: i32 = 1;
const GLOBAL: i32 = 4;
const LOCAL: i32 = 8;

extern "C" fn check_thread_error(handle: *mut c_void) -> *mut c_void {
    assert!(ffi::dlerror().is_null());
    assert!(unsafe { ffi::dlsym(handle, c"missing-in-thread".as_ptr()) }.is_null());
    assert!(!ffi::dlerror().is_null());
    assert!(ffi::dlerror().is_null());
    ptr::null_mut()
}

fn check_dlfcn() {
    unsafe {
        let process = ffi::dlopen(ptr::null(), NOW);
        assert!(!process.is_null());
        let provider = ffi::dlopen(c"/libprovider.so".as_ptr(), LAZY | LOCAL);
        assert!(!provider.is_null());
        assert!(ffi::dlopen(c"/libfixture.so".as_ptr(), NOW).is_null());
        assert!(!ffi::dlerror().is_null());
        assert!(ffi::dlerror().is_null());
        assert!(ffi::dlsym(process, c"library_hook".as_ptr()).is_null());

        let mut thread = 0;
        assert_eq!(ffi::pthread_create(&mut thread, ptr::null(), check_thread_error, process), 0);
        assert_eq!(ffi::pthread_join(thread, ptr::null_mut()), 0);
        assert!(!ffi::dlerror().is_null());
        assert!(ffi::dlerror().is_null());

        let alias = ffi::dlopen(c"/libalias.so".as_ptr(), NOW | GLOBAL);
        assert_eq!(alias, provider);
        let hook = ffi::dlsym(process, c"library_hook".as_ptr());
        assert!(!hook.is_null());
        let object = ffi::dlopen(c"/libfixture.so".as_ptr(), NOW);
        assert!(!object.is_null());
        let earlier_counter = ffi::dlsym(provider, c"counter".as_ptr()).cast::<u32>();
        let own_counter = ffi::dlsym(object, c"counter".as_ptr()).cast::<u32>();
        assert!(!earlier_counter.is_null() && !own_counter.is_null() && own_counter != earlier_counter);
        let address = ffi::dlsym(object, c"address".as_ptr());
        assert!(!address.is_null());
        let getter = core::mem::transmute::<*mut c_void, extern "C" fn() -> *mut u32>(address);
        assert_eq!(getter(), earlier_counter);
        assert_eq!(earlier_counter.read(), 37);
        assert_eq!(ffi::dlclose(provider), 0);
        assert_eq!(ffi::dlclose(alias), 0);
        assert_eq!(ffi::dlsym(object, c"library_hook".as_ptr()), hook);
        let table = ffi::dlsym(object, c"function_table".as_ptr()).cast::<u32>();
        assert!(!table.is_null());
        assert_eq!(table.add(1).read(), hook as u32);
        let call = core::mem::transmute::<u32, extern "C" fn() -> u32>(table.add(1).read());
        assert_eq!(call(), 93);

        let mut info = MaybeUninit::uninit();
        assert_eq!(ffi::dladdr(hook.cast(), info.as_mut_ptr()), 1);
        let info = info.assume_init();
        assert_eq!(CStr::from_ptr(info.dli_fname), c"/libprovider.so");
        assert_eq!(CStr::from_ptr(info.dli_sname), c"library_hook");
        assert_eq!(info.dli_saddr, hook);
        assert_eq!(info.dli_fbase, hook);

        assert_eq!(ffi::dlclose(object), 0);
        assert!(ffi::dlsym(process, c"library_hook".as_ptr()).is_null());
        assert!(!ffi::dlerror().is_null());
        assert_eq!(ffi::dlclose(process), 0);
    }
}

fn check_needed() {
    unsafe {
        let baseline = free_region();
        let process = ffi::dlopen(ptr::null(), NOW);
        assert!(!process.is_null());
        for _ in 0..3 {
            assert!(ffi::dlopen(c"/libbroken.so".as_ptr(), NOW).is_null());
            assert!(!ffi::dlerror().is_null());
            assert_eq!(free_region(), baseline);
        }
        let library = ffi::dlopen(c"/libneeded.so".as_ptr(), NOW | LOCAL);
        assert!(!library.is_null());
        assert!(ffi::dlsym(process, c"library_hook".as_ptr()).is_null());
        assert!(!ffi::dlerror().is_null());
        let counter = ffi::dlsym(library, c"counter".as_ptr());
        let alias = ffi::dlsym(library, c"counter_alias".as_ptr()).cast::<u32>();
        assert!(!counter.is_null() && !alias.is_null());
        assert_eq!(alias.read(), counter as u32);
        let hook = ffi::dlsym(library, c"library_hook".as_ptr());
        let table = ffi::dlsym(library, c"function_table".as_ptr()).cast::<u32>();
        assert!(!hook.is_null() && !table.is_null());
        assert_eq!(table.add(1).read(), hook as u32);
        let hook = core::mem::transmute::<*mut c_void, extern "C" fn() -> u32>(hook);
        assert_eq!(hook(), 93);
        assert_eq!(ffi::dlclose(library), 0);
        assert_eq!(free_region(), baseline);
        assert_eq!(ffi::dlclose(process), 0);
    }
}

fn check_program_exports() {
    unsafe {
        let process = ffi::dlopen(ptr::null(), NOW);
        assert!(!process.is_null());
        let hook = ffi::dlsym(process, c"program_hook".as_ptr());
        assert!(!hook.is_null());
        for (path, symbolic) in [(c"/libprogram.so", false), (c"/libprogram-symbolic.so", true)] {
            let library = ffi::dlopen(path.as_ptr(), NOW | LOCAL);
            assert!(!library.is_null());
            let own = ffi::dlsym(library, c"program_hook".as_ptr());
            assert!(!own.is_null() && own != hook);
            let slot = ffi::dlsym(library, c"program_hook_slot".as_ptr()).cast::<u32>();
            assert!(!slot.is_null());
            let expected = if symbolic { own } else { hook };
            assert_eq!(slot.read(), expected as u32);
            let invoke = core::mem::transmute::<u32, extern "C" fn() -> u32>(slot.read());
            assert_eq!(invoke(), if symbolic { 102 } else { 101 });
            assert_eq!(ffi::dlclose(library), 0);
        }
        assert_eq!(ffi::dlclose(process), 0);
    }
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
    check_dlfcn();
    check_needed();
    check_program_exports();
    assert_eq!(free_region(), baseline);
    write(1, b"9P shared object loaded and executed\n").unwrap();
    0
}

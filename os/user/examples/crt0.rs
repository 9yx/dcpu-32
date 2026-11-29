//! Optional process entry point for applications defining a C ABI main.
#![no_std]

#[cfg(target_arch = "dcpu32")]
mod entry {
    use core::{
        ffi::{c_char, c_int},
        ptr,
    };
    use dcpu32_guest::StartBlock;

    // Image boot has no startup block. Give main and environ separate empty
    // vectors whose storage stays valid during exit handlers.
    static mut BOOT_ARGV: [*mut c_char; 1] = [ptr::null_mut()];
    static mut BOOT_ENV: [*mut c_char; 1] = [ptr::null_mut()];

    unsafe extern "C" {
        static mut environ: *mut *mut c_char;
        fn main(argc: c_int, argv: *mut *mut c_char) -> c_int;
        fn exit(status: c_int) -> !;
        fn _Exit(status: c_int) -> !;
    }

    /// The OS passes either the loader's process-lifetime block or a null
    /// pointer for a task launched directly from a boot image.
    #[no_mangle]
    pub unsafe extern "C" fn _start(block: *const StartBlock) -> ! {
        let (argc, argv, envp) = match unsafe { block.as_ref() } {
            None => (
                0,
                ptr::addr_of_mut!(BOOT_ARGV).cast(),
                ptr::addr_of_mut!(BOOT_ENV).cast(),
            ),
            Some(block) if block.version == 1 && block.argc <= c_int::MAX as u32
                && !block.argv.is_null() && !block.envp.is_null() => (
                block.argc as c_int,
                block.argv.cast_mut().cast(),
                block.envp.cast_mut().cast(),
            ),
            Some(_) => unsafe { _Exit(127) },
        };
        unsafe {
            environ = envp;
            exit(main(argc, argv))
        }
    }
}

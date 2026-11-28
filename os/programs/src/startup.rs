//! DCPU-32 process entry adapter shared by the user programs.
use core::ffi::{c_char, CStr};
use dcpu32_guest::{Args, StartBlock};

pub struct Startup<'a> {
    args: Option<Args<'a>>,
    env: &'a [*const c_char],
}

impl<'a> Startup<'a> {
    /// # Safety
    /// The optional block, pointer vectors and strings must remain readable
    /// and immutable for 'a, as guaranteed by the OS process entry ABI.
    pub unsafe fn new(block: *const StartBlock) -> Option<Self> {
        let Some(block) = (unsafe { block.as_ref() }) else {
            // A direct boot task starts with A=0, without arguments.
            return Some(Self { args: None, env: &[] });
        };
        let args = unsafe { Args::from_start(block) }?;
        if block.envp.is_null() {
            return None;
        }
        // The exec ABI allows at most 128 environment entries plus the null.
        let count = (0..=128).find(|&i| unsafe { block.envp.add(i).read().is_null() })?;
        let env = unsafe { core::slice::from_raw_parts(block.envp, count) };
        Some(Self { args: Some(args), env })
    }

    pub fn name(&self) -> &'a [u8] {
        self.args.iter().flat_map(Args::iter).next().unwrap_or(b"")
    }

    pub fn operands(&self) -> impl Iterator<Item = &'a [u8]> + '_ {
        self.args.iter().flat_map(Args::iter).skip(1)
    }

    pub fn environment(&self) -> impl ExactSizeIterator<Item = &'a [u8]> + '_ {
        self.env.iter().map(|&ptr| unsafe { CStr::from_ptr(ptr) }.to_bytes())
    }
}

#[macro_export]
macro_rules! entry {
    ($run:path) => {
        #[no_mangle]
        unsafe extern "C" fn _start(block: *const dcpu32_guest::StartBlock) -> ! {
            let Some(startup) = (unsafe { $crate::startup::Startup::new(block) }) else {
                dcpu32_user::exit(126);
            };
            dcpu32_user::exit($run(&startup))
        }

        #[panic_handler]
        fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
            dcpu32_user::exit(125)
        }
    };
}

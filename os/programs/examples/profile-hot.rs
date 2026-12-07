#![no_std]
#![no_main]

use dcpu32_programs::startup::Startup;

dcpu32_programs::entry!(run);

#[no_mangle]
#[inline(never)]
pub extern "C" fn profile_hot_leaf(mut state: u32) -> u32 {
    for _ in 0..2_500_000 {
        state = state.rotate_left(5).wrapping_add(0x1021);
    }
    state
}

// Work after each call keeps both callers on the sampled stack.
#[no_mangle]
#[inline(never)]
pub extern "C" fn profile_hot_middle(seed: u32) -> u32 {
    profile_hot_leaf(seed).wrapping_add(7)
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn profile_hot_outer(seed: u32) -> u32 {
    profile_hot_middle(seed).rotate_right(3)
}

unsafe extern "C" fn worker(_: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    for seed in 0..3 {
        core::hint::black_box(profile_hot_outer(core::hint::black_box(seed)));
    }
    core::ptr::null_mut()
}

fn run(start: &Startup<'_>) -> i32 {
    if start.operands().next() == Some(b"threads") {
        let child = dcpu32_user::fork().unwrap();
        if child == 0 {
            let _ = dcpu32_user::execve(b"/bin/profile-hot", &[b"/bin/profile-hot"], &[]);
            return 126;
        }
        let thread = unsafe { dcpu32_user::pthread::create(worker, core::ptr::null_mut(), false) }.unwrap();
        unsafe { worker(core::ptr::null_mut()); }
        assert_eq!(dcpu32_user::pthread::thread_join(thread), Ok(0));
        assert_eq!(dcpu32_user::waitpid(child, 0), Ok((child, 37 << 8)));
    }

    core::hint::black_box(profile_hot_outer(core::hint::black_box(17)));
    37
}

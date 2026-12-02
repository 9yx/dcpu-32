//! POSIX repeatable process-local pseudo-random sequence.
use core::{ffi::c_char, ptr, sync::atomic::{AtomicU32, Ordering}};

// An odd increment visits all 2^32 states. The MurmurHash3 finalizer
// mixes the counter bits before we return the high 31 bits.
static STATE: AtomicU32 = AtomicU32::new(1);

#[no_mangle]
pub extern "C" fn srand(seed: u32) {
    STATE.store(seed, Ordering::Relaxed);
}

#[no_mangle]
pub extern "C" fn rand() -> i32 {
    let mut value = STATE.fetch_add(0x9e37_79b9, Ordering::Relaxed);
    value = (value ^ (value >> 16)).wrapping_mul(0x85eb_ca6b);
    value = (value ^ (value >> 13)).wrapping_mul(0xc2b2_ae35);
    ((value ^ (value >> 16)) >> 1) as i32
}

const MASK48: u64 = (1 << 48) - 1;
const MULTIPLIER: u64 = 0x5deece66d;
const ADDEND: u16 = 11;

struct Generator48 {
    current: u64,
    multiplier: u64,
    addend: u16,
}

impl Generator48 {
    fn step(&self, x: u64) -> u64 {
        x.wrapping_mul(self.multiplier).wrapping_add(u64::from(self.addend)) & MASK48
    }

    fn set_seed(&mut self, seed: u64) {
        self.current = seed;
        self.multiplier = MULTIPLIER;
        self.addend = ADDEND;
    }
}

static RANDOM_LOCK: crate::pthread::Mutex = crate::pthread::Mutex::new();
static mut GENERATOR: Generator48 = Generator48 {
    current: 0x1234_abcd_330e, multiplier: MULTIPLIER, addend: ADDEND,
};
static mut PREVIOUS: [u16; 3] = [0; 3];

pub(crate) fn reset_random_lock_in_child() {
    RANDOM_LOCK.reset_in_child();
}

fn with_generator<T>(f: impl FnOnce(&mut Generator48) -> T) -> T {
    RANDOM_LOCK.lock().expect("private random mutex");
    let result = f(unsafe { &mut *(&raw mut GENERATOR) });
    RANDOM_LOCK.unlock().expect("private random mutex");
    result
}

fn pack([lo, mid, hi]: [u16; 3]) -> u64 {
    u64::from(lo) | (u64::from(mid) << 16) | (u64::from(hi) << 32)
}

fn words(x: u64) -> [u16; 3] {
    [x as u16, (x >> 16) as u16, (x >> 32) as u16]
}

fn draw() -> u64 {
    with_generator(|g| {
        g.current = g.step(g.current);
        g.current
    })
}

unsafe fn draw_from(state: *mut [u16; 3]) -> u64 {
    let x = pack(unsafe { state.read() });
    let next = with_generator(|g| g.step(x));
    unsafe { state.write(words(next)) };
    next
}

fn fraction(x: u64) -> f64 {
    x as f64 * (1.0 / (1u64 << 48) as f64)
}

#[no_mangle]
pub extern "C" fn drand48() -> f64 { fraction(draw()) }

#[no_mangle]
pub extern "C" fn lrand48() -> i32 { (draw() >> 17) as i32 }

#[no_mangle]
pub extern "C" fn mrand48() -> i32 { (draw() >> 16) as i32 }

/// # Safety
/// state points to three initialized, exclusively accessible words.
#[no_mangle]
pub unsafe extern "C" fn erand48(state: *mut [u16; 3]) -> f64 {
    fraction(unsafe { draw_from(state) })
}

/// # Safety
/// state points to three initialized, exclusively accessible words.
#[no_mangle]
pub unsafe extern "C" fn nrand48(state: *mut [u16; 3]) -> i32 {
    (unsafe { draw_from(state) } >> 17) as i32
}

/// # Safety
/// state points to three initialized, exclusively accessible words.
#[no_mangle]
pub unsafe extern "C" fn jrand48(state: *mut [u16; 3]) -> i32 {
    (unsafe { draw_from(state) } >> 16) as i32
}

#[no_mangle]
pub extern "C" fn srand48(seed: i32) {
    with_generator(|g| g.set_seed((u64::from(seed as u32) << 16) | 0x330e));
}

/// # Safety
/// seed points to three readable words. Access to the returned array must
/// finish before a subsequent call overwrites it.
#[no_mangle]
pub unsafe extern "C" fn seed48(seed: *const [u16; 3]) -> *mut u16 {
    with_generator(|g| unsafe {
        let new = pack(seed.read());
        (&raw mut PREVIOUS).write(words(g.current));
        g.set_seed(new);
        (&raw mut PREVIOUS).cast()
    })
}

/// # Safety
/// params points to seven initialized readable words.
#[no_mangle]
pub unsafe extern "C" fn lcong48(params: *const [u16; 7]) {
    let [x0, x1, x2, a0, a1, a2, c] = unsafe { params.read() };
    with_generator(|g| {
        *g = Generator48 { current: pack([x0, x1, x2]), multiplier: pack([a0, a1, a2]), addend: c };
    });
}

// The first word stores the generator degree and the next write index.
// Keeping the cursor in the byte buffer makes a suspended sequence resumable.
static mut DEFAULT_STATE: [u32; 32] = [0; 32];
static mut ACTIVE_STATE: *mut u32 = ptr::null_mut();

fn separation(degree: usize) -> Option<usize> {
    match degree {
        1 => Some(0),
        7 | 31 => Some(3),
        15 | 63 => Some(1),
        _ => None,
    }
}

unsafe fn step(state: *mut u32, degree: usize, separation: usize, index: usize) -> u32 {
    // The C interface accepts char arrays with byte alignment.
    let slot = unsafe { state.add(index + 1) };
    let old = unsafe { slot.read_unaligned() };
    if degree == 1 {
        let next = old.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7fff_ffff;
        unsafe { slot.write_unaligned(next) };
        return next;
    }

    let lagged = (index + degree - separation) % degree;
    let next = old.wrapping_add(unsafe { state.add(lagged + 1).read_unaligned() });
    let cursor = (index + 1) % degree;
    unsafe {
        slot.write_unaligned(next);
        state.write_unaligned((degree | (cursor << 8)) as u32);
    }
    next >> 1
}

unsafe fn seed_state(state: *mut u32, seed: u32, degree: usize, separation: usize) {
    let seed = if seed == 0 { 1 } else { seed };
    unsafe {
        state.write_unaligned((degree | (separation << 8)) as u32);
        state.add(1).write_unaligned(seed);
    }
    if degree == 1 {
        return;
    }
    let mut word = i64::from(seed as i32);
    for index in 2..=degree {
        word = (word * 16_807).rem_euclid(2_147_483_647);
        unsafe { state.add(index).write_unaligned(word as u32) };
    }
    // Warm up the additive recurrence before returning public outputs.
    for index in 0..10 * degree {
        unsafe { step(state, degree, separation, (index + separation) % degree) };
    }
}

// Use the same lock as the 48-bit family and therefore the same fork reset.
fn with_active_state<T>(operation: impl FnOnce(&mut *mut u32) -> T) -> T {
    RANDOM_LOCK.lock().expect("private random mutex");
    let active = unsafe { &mut *(&raw mut ACTIVE_STATE) };
    if active.is_null() {
        *active = (&raw mut DEFAULT_STATE).cast();
        unsafe { seed_state(*active, 1, 31, 3) };
    }
    let result = operation(active);
    RANDOM_LOCK.unlock().expect("private random mutex");
    result
}

unsafe fn state_layout(state: *mut u32) -> Option<(usize, usize, usize)> {
    let header = unsafe { state.read_unaligned() } as usize;
    let degree = header & 0xff;
    let index = header >> 8;
    (index < degree).then_some((degree, separation(degree)?, index))
}

#[no_mangle]
pub extern "C" fn random() -> i32 {
    with_active_state(|active| {
        let (degree, separation, index) = unsafe { state_layout(*active) }.expect("initialized random state");
        unsafe { step(*active, degree, separation, index) as i32 }
    })
}

#[no_mangle]
pub extern "C" fn srandom(seed: u32) {
    with_active_state(|active| {
        let (degree, separation, _) = unsafe { state_layout(*active) }.expect("initialized random state");
        unsafe { seed_state(*active, seed, degree, separation) };
    });
}

/// # Safety
/// The buffer must remain writable and reserved for this generator while active.
#[no_mangle]
pub unsafe extern "C" fn initstate(seed: u32, state: *mut c_char, size: usize) -> *mut c_char {
    if state.is_null() || size < 8 {
        super::failure(crate::EINVAL as i32);
        return ptr::null_mut();
    }

    let degree = match size {
        8..=31 => 1,
        32..=63 => 7,
        64..=127 => 15,
        128..=255 => 31,
        _ => 63,
    };
    with_active_state(|active| {
        let state = state.cast::<u32>();
        unsafe { seed_state(state, seed, degree, separation(degree).unwrap()) };
        core::mem::replace(active, state).cast()
    })
}

/// # Safety
/// The buffer must come from an earlier initstate or state switch, and remains
/// reserved for this generator while active.
#[no_mangle]
pub unsafe extern "C" fn setstate(state: *mut c_char) -> *mut c_char {
    with_active_state(|active| {
        let state = state.cast::<u32>();
        if state.is_null() || unsafe { state_layout(state) }.is_none() {
            super::failure(crate::EINVAL as i32);
            return ptr::null_mut();
        }
        core::mem::replace(active, state).cast()
    })
}

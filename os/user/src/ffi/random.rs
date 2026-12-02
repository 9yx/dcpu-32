//! POSIX repeatable process-local pseudo-random sequence.
use core::sync::atomic::{AtomicU32, Ordering};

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

static LOCK48: crate::pthread::Mutex = crate::pthread::Mutex::new();
static mut GENERATOR: Generator48 = Generator48 {
    current: 0x1234_abcd_330e, multiplier: MULTIPLIER, addend: ADDEND,
};
static mut PREVIOUS: [u16; 3] = [0; 3];

pub(crate) fn reset_random_lock_in_child() {
    LOCK48.reset_in_child();
}

fn with_generator<T>(f: impl FnOnce(&mut Generator48) -> T) -> T {
    LOCK48.lock().expect("private random mutex");
    let result = f(unsafe { &mut *(&raw mut GENERATOR) });
    LOCK48.unlock().expect("private random mutex");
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

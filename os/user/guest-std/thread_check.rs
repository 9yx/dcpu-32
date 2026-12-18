use std::{
    cell::Cell,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Barrier, Mutex,
    },
    thread,
};

static DROPS: AtomicUsize = AtomicUsize::new(0);
struct Local(Cell<usize>);
impl Drop for Local {
    fn drop(&mut self) {
        DROPS.fetch_add(1, Ordering::SeqCst);
    }
}
thread_local! { static LOCAL:Local=const{Local(Cell::new(0))}; }

pub fn check() {
    LOCAL.with(|v| v.0.set(42));
    let main = thread::current().id();
    let gate = Arc::new(Barrier::new(3));
    let count = Arc::new(Mutex::new(0));
    let mut workers = Vec::new();
    for i in 1..=2 {
        let gate = gate.clone();
        let count = count.clone();
        workers.push(thread::spawn(move || {
            assert_ne!(thread::current().id(), main);
            LOCAL.with(|v| assert_eq!(v.0.replace(i), 0));
            gate.wait();
            for _ in 0..4 {
                let mut value = count.lock().unwrap();
                thread::yield_now();
                *value += i;
                LOCAL.with(|v| assert_eq!(v.0.get(), i));
            }
            thread::current().id()
        }));
    }
    gate.wait();
    for worker in workers {
        let id = worker.thread().id();
        assert_eq!(worker.join().unwrap(), id);
    }
    assert_eq!(DROPS.load(Ordering::SeqCst), 2);
    assert_eq!(*count.lock().unwrap(), 12);
    LOCAL.with(|v| assert_eq!(v.0.get(), 42));
    let full: Vec<_> = (0..7).map(|_| thread::spawn(|| 1)).collect();
    assert!(thread::Builder::new().spawn(|| ()).is_err());
    for worker in full {
        assert_eq!(worker.join().unwrap(), 1);
    }
    let mut value = 0;
    for _ in 0..12 {
        thread::scope(|s| {
            s.spawn(|| value += 1);
        });
    }
    assert_eq!(value, 12);
}

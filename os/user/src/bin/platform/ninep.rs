//! Local IPC entry adapter for a 9P session.
use dcpu32_os_abi::IO_BUFFER_MAX;
use dcpu32_user::{
    copy_from_caller, copy_to_caller,
    ninep::{ReadFrameBuffer, Session, Tree, MIN_MSIZE},
    receive, reply, EIO,
};

const EINVAL: u32 = 22;

static mut INPUT: [u8; IO_BUFFER_MAX] = [0; IO_BUFFER_MAX];
static mut OUTPUT: ReadFrameBuffer<IO_BUFFER_MAX> = ReadFrameBuffer::ZERO;

#[allow(dead_code)]
pub fn serve(tree: impl Tree) -> i32 {
    run(Session::new(tree, IO_BUFFER_MAX as u32))
}

#[allow(dead_code)]
pub fn serve_mounts(tree: impl Tree, capacity: usize) -> i32 {
    run(Session::with_capacity(tree, IO_BUFFER_MAX as u32, capacity).with_local_page_grants())
}

fn run<T: Tree>(mut session: Session<T>) -> i32 {
    // Each service task runs one session for its lifetime, with one request in flight.
    let input = unsafe { &mut *core::ptr::addr_of_mut!(INPUT) };
    let output = unsafe { &mut (*core::ptr::addr_of_mut!(OUTPUT)).bytes };
    while let Some((caller, [request, _, _, capacity])) = receive() {
        let (request, capacity) = (request as usize, capacity as usize);
        let result = input
            .get_mut(..request)
            .filter(|_| request <= capacity && (MIN_MSIZE..=IO_BUFFER_MAX).contains(&capacity))
            .ok_or(EINVAL)
            .and_then(|input| copy_from_caller(caller, input))
            .and_then(|()| {
                session
                    .handle(&input[..request], output)
                    .map_err(|_| EIO)
            })
            .and_then(|size| {
                if size > capacity {
                    return Err(EIO);
                }
                copy_to_caller(caller, &output[..size]).map(|()| size as u32)
            });
        let words = match result {
            Ok(size) => [0, size, 0, 0],
            Err(errno) => [errno, 0, 0, 0],
        };
        if !reply(caller, words) {
            return 1;
        }
    }
    0
}

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use dcpu32_programs::{io::diagnostic, startup::Startup};
use dcpu32_user::{EACCES, EINVAL, ENOENT, EPERM, sysv_message as message, sysv_semaphore as semaphore, sysv_shared_memory as memory};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"ipcrm";

#[derive(Clone, Copy)]
enum Facility { Message, Semaphore, SharedMemory }

enum Identifier { Id(i32), Key(i32) }

struct Request<'a> {
    facility: Facility,
    identifier: Identifier,
    operand: &'a [u8],
}

impl Request<'_> {
    fn remove(&self) -> Result<(), u32> {
        let id = match self.identifier {
            Identifier::Id(id) => id,
            Identifier::Key(key) => match self.facility {
                Facility::Message => message::msgget(key, 0),
                Facility::Semaphore => semaphore::semget(key, 0, 0),
                Facility::SharedMemory => memory::shmget(key, 0, 0),
            }?,
        };
        match self.facility {
            Facility::Message => message::remove(id),
            Facility::Semaphore => semaphore::remove(id),
            Facility::SharedMemory => memory::remove(id),
        }
    }
}

fn run(start: &Startup<'_>) -> i32 {
    let Some(requests) = parse(start) else {
        diagnostic(NAME, b"", b"usage: ipcrm [-q msgid|-Q msgkey|-s semid|-S semkey|-m shmid|-M shmkey] ...");
        return 2;
    };
    let mut status = 0;
    for request in requests {
        if let Err(error) = request.remove() {
            let message: &[u8] = match error {
                EINVAL | ENOENT => b"IPC object not found",
                EPERM | EACCES => b"permission denied",
                _ => b"cannot remove IPC object",
            };
            diagnostic(NAME, request.operand, message);
            status = 1;
        }
    }
    status
}

fn parse<'a>(start: &Startup<'a>) -> Option<Vec<Request<'a>>> {
    let mut args = start.operands();
    let mut requests = Vec::new();
    while let Some(word) = args.next() {
        if word == b"--" {
            return args.next().is_none().then_some(requests);
        }
        let (&flag, rest) = word.strip_prefix(b"-")?.split_first()?;
        let facility = match flag.to_ascii_lowercase() {
            b'q' => Facility::Message,
            b's' => Facility::Semaphore,
            b'm' => Facility::SharedMemory,
            _ => return None,
        };
        let operand = if rest.is_empty() { args.next()? } else { rest };
        let identifier = if flag.is_ascii_uppercase() {
            let key = parse_key(operand)?;
            if key == message::IPC_PRIVATE { return None; }
            Identifier::Key(key)
        } else {
            let id = parse_decimal(operand)?;
            if id <= 0 { return None; }
            Identifier::Id(id)
        };
        requests.push(Request { facility, identifier, operand });
    }
    Some(requests)
}

fn parse_decimal(text: &[u8]) -> Option<i32> {
    core::str::from_utf8(text).ok()?.parse().ok()
}

fn parse_key(text: &[u8]) -> Option<i32> {
    let (negative, digits) = match text {
        [b'-', digits @ ..] => (true, digits),
        [b'+', digits @ ..] => (false, digits),
        _ => (false, text),
    };
    let (radix, digits) = match digits {
        [b'0', b'x' | b'X', digits @ ..] => (16, digits),
        [b'0', _, ..] => (8, digits),
        _ => return parse_decimal(text),
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_hexdigit) { return None; }
    let bits = u32::from_str_radix(core::str::from_utf8(digits).ok()?, radix).ok()?;
    if negative { i32::try_from(-i64::from(bits)).ok() } else { Some(bits as i32) }
}

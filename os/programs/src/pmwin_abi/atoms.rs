use dcpu32_user::{close, open, O_CLOEXEC, O_RDWR};

use super::{queue_record, wire};

fn query<const N: usize>(request: &[u8]) -> Option<[u8; N]> {
    let descriptor = open(wire::PATH, O_RDWR | O_CLOEXEC).ok()?;
    let result = queue_record(descriptor, request);
    let _ = close(descriptor);
    result
}

fn atom_request(table: u32, op: u16, atom: u16) -> [u8; 12] {
    wire::window_request(op, atom, wire::ATOM_REQUEST, table)
}

fn word(table: u32, op: u16, atom: u16) -> Option<u32> {
    query(&atom_request(table, op, atom)).map(u32::from_le_bytes)
}

pub(super) extern "C" fn create(_initial_bytes: u16, _buckets: u16) -> u32 {
    word(0, wire::ATOM_CREATE_TABLE, 0).unwrap_or_default()
}

pub(super) extern "C" fn destroy(table: u32) -> u32 {
    word(table, wire::ATOM_DESTROY_TABLE, 0).unwrap_or(table)
}

pub(super) extern "C" fn system() -> u32 {
    word(0, wire::ATOM_SYSTEM_TABLE, 0).unwrap_or_default()
}

// SAFETY: name is a NUL-terminated string, a !-prefixed two-byte atom,
// or an integer encoded in the low word with a high word of 0xffff.
unsafe fn resolve(table: u32, name: *const u8, add: bool) -> Option<u16> {
    let by_id = if add { wire::ATOM_ADD_ID } else { wire::ATOM_FIND_ID };
    if (name as usize) & !0xffff == 0xffff_0000 {
        return word(table, by_id, name as usize as u16).map(|id| id as u16);
    }
    if name.is_null() { return None; }
    if unsafe { name.read() } == b'!' {
        let bytes = unsafe { [name.add(1).read(), name.add(2).read()] };
        return word(table, by_id, u16::from_le_bytes(bytes)).map(|id| id as u16);
    }

    let mut len = 0;
    while unsafe { name.add(len).read() } != 0 {
        len += 1;
        if len == wire::ATOM_NAME_BYTES { return None; }
    }
    let name = unsafe { core::slice::from_raw_parts(name, len) };
    if let Some(decimal) = name.strip_prefix(b"#") {
        let number = decimal.iter().try_fold(0u16, |value, &digit| {
            if !digit.is_ascii_digit() { return None; }
            value.checked_mul(10)?.checked_add(u16::from(digit - b'0'))
        })?;
        if number == 0 || number >= 0xc000 { return None; }
        return word(table, by_id, number).map(|id| id as u16);
    }

    let op = if add { wire::ATOM_ADD_NAME } else { wire::ATOM_FIND_NAME };
    let mut request = [0; 12 + wire::ATOM_NAME_BYTES - 1];
    request[..12].copy_from_slice(&atom_request(table, op, 0));
    request[12..12 + len].copy_from_slice(name);
    query(&request[..12 + len]).map(u32::from_le_bytes).map(|id| id as u16)
}

pub(super) unsafe extern "C" fn add(table: u32, name: *const u8) -> u16 {
    unsafe { resolve(table, name, true) }.unwrap_or_default()
}

pub(super) unsafe extern "C" fn find(table: u32, name: *const u8) -> u16 {
    unsafe { resolve(table, name, false) }.unwrap_or_default()
}

pub(super) extern "C" fn delete(table: u32, atom: u16) -> u16 {
    word(table, wire::ATOM_DELETE, atom).map(|id| id as u16).unwrap_or(atom)
}

pub(super) extern "C" fn usage(table: u32, atom: u16) -> u16 {
    word(table, wire::ATOM_USAGE, atom).unwrap_or_default() as u16
}

pub(super) extern "C" fn length(table: u32, atom: u16) -> u16 {
    word(table, wire::ATOM_LENGTH, atom).unwrap_or_default() as u16
}

// SAFETY: output must be writable for at least capacity bytes if capacity is nonzero.
pub(super) unsafe extern "C" fn name(table: u32, atom: u16, output: *mut u8, capacity: u16) -> u16 {
    if capacity == 0 || output.is_null() { return 0; }
    let request = atom_request(table, wire::ATOM_NAME, atom);
    let Some(name) = query::<{ wire::ATOM_NAME_BYTES }>(&request) else { return 0; };
    let Some(len) = name.iter().position(|&byte| byte == 0) else { return 0; };
    let len = len.min(usize::from(capacity) - 1);
    unsafe {
        output.copy_from_nonoverlapping(name.as_ptr(), len);
        output.add(len).write(0);
    }
    len as u16
}

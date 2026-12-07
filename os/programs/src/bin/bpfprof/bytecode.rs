//! Map one profile event to its PC or operation and add its measured durations.
use alloc::{vec, vec::Vec};

pub(super) type Insn = (u8, u8, i16, i32);

// key: [event, event == 0 ? pc : operation]
// value: [count, system_us, ipc_us, ready_us, blocked_us], all u64
pub(super) fn profile_histogram(map: i32) -> Vec<Insn> {
    let mut code = vec![
        (0xbf, 0x18, 0, 0),     // r8 = context, preserved across helper calls
        (0x61, 0x83, 12, 0),    // event
        (0x63, 0x3a, -8, 0),
        (0x61, 0x82, 8, 0),     // pc
        (0x15, 3, 1, 0),        // timer samples use the PC
        (0x61, 0x82, 16, 0),    // scheduler and syscall events use the operation
        (0x63, 0x2a, -4, 0),
        (0x18, 0x16, 0, map), (0, 0, 0, 0),
        (0xbf, 0xa7, 0, 0), (0x07, 7, 0, -8), // r7 = &key, r6 = map
        (0xbf, 0x61, 0, 0), (0xbf, 0x72, 0, 0), (0x85, 0, 0, 1),
    ];
    let miss = code.len();
    code.push((0x15, 0, 0, 0));  // if (!value) goto insert
    code.extend([(0xb7, 1, 0, 1), (0xdb, 0x10, 0, 0)]); // value->count += 1
    for field in 0..4 {
        code.push((0x79, 0x81, 24 + field * 8, 0)); // r1 = context duration
        code.push((0xdb, 0x10, 8 + field * 8, 0));  // atomic add to map duration
    }
    code.extend([(0xb7, 0, 0, 0), (0x95, 0, 0, 0)]);
    code[miss].2 = (code.len() - miss - 1) as i16;
    code.push((0x7a, 10, -48, 1)); // insert first observation and all four durations
    for field in 0..4 {
        code.push((0x79, 0x81, 24 + field * 8, 0));
        code.push((0x7b, 0x1a, -40 + field * 8, 0));
    }
    code.extend([
        (0xbf, 0x61, 0, 0), (0xbf, 0x72, 0, 0),
        (0xbf, 0xa3, 0, 0), (0x07, 3, 0, -48),
        (0xb7, 4, 0, 0), (0x85, 0, 0, 2), (0x95, 0, 0, 0),
    ]);
    code
}

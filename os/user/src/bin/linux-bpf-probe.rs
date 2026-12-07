#![no_std]
#![no_main]
use dcpu32_user::{close, dup, exit, ffi, write};

#[no_mangle]
extern "C" fn _start() -> ! {
    run()
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    use core::fmt::Write;
    struct Diagnostic;
    impl Write for Diagnostic {
        fn write_str(&mut self, text: &str) -> core::fmt::Result {
            write(2, text.as_bytes())
                .map(|_| ())
                .map_err(|_| core::fmt::Error)
        }
    }
    let _ = writeln!(Diagnostic, "{info}");
    exit(127)
}

fn call(command: i32, attr: &mut [u32; 20]) -> i32 {
    unsafe { ffi::syscall(280, command, attr.as_mut_ptr(), 80u32) }
}
fn info(fd: i32, out: &mut [u32; 11], capacity: u32) -> u32 {
    let mut attr = [0; 20];
    attr[0] = fd as u32;
    attr[1] = capacity;
    attr[2] = out.as_mut_ptr() as u32;
    assert_eq!(call(15, &mut attr), 0);
    attr[1]
}
fn load_filter(insns: &[(u8, u8, i16, i32)], code: &mut [u8]) -> i32 {
    assert_eq!(code.len(), insns.len() * 8);
    for (out, &(op, regs, off, imm)) in code.chunks_exact_mut(8).zip(insns) {
        out[0] = op;
        out[1] = regs;
        out[2..4].copy_from_slice(&off.to_le_bytes());
        out[4..].copy_from_slice(&imm.to_le_bytes());
    }
    let mut attr = [0; 20];
    attr[0] = 1;
    attr[1] = insns.len() as u32;
    attr[2] = code.as_ptr() as u32;
    attr[4] = c"GPL".as_ptr() as u32;
    let fd = call(5, &mut attr);
    assert!(fd >= 0);
    fd
}

fn sequence_map(kind: u32) {
    let mut attr = [0; 20];
    attr[..4].copy_from_slice(&[kind, 0, 4, 2]);
    let map = call(0, &mut attr);
    assert!(map >= 0);
    attr = [0; 20];
    let mut value = 10u32;
    attr[0] = map as u32;
    attr[4] = core::ptr::addr_of_mut!(value) as u32;
    assert_eq!(call(21, &mut attr), -1);
    assert_eq!(
        unsafe { *ffi::__dcpu_errno_location() },
        dcpu32_user::ENOENT as i32
    );
    assert_eq!(call(2, &mut attr), 0);
    value = 20;
    assert_eq!(call(2, &mut attr), 0);
    assert_eq!(call(2, &mut attr), -1);
    assert_eq!(
        unsafe { *ffi::__dcpu_errno_location() },
        dcpu32_user::E2BIG as i32
    );
    // Push 30 with BPF_EXIST, then return the sum of peek and pop.
    let instructions: [(u8, u8, i16, i32); 19] = [
        (0x18, 0x16, 0, map),
        (0, 0, 0, 0),
        (0xbf, 0xa7, 0, 0),
        (0x07, 7, 0, -4),
        (0x62, 7, 0, 30),
        (0xbf, 0x61, 0, 0),
        (0xbf, 0x72, 0, 0),
        (0xb7, 3, 0, 2),
        (0x85, 0, 0, 87),
        (0xbf, 0x61, 0, 0),
        (0xbf, 0x72, 0, 0),
        (0x85, 0, 0, 89),
        (0x61, 0x78, 0, 0),
        (0xbf, 0x61, 0, 0),
        (0xbf, 0x72, 0, 0),
        (0x85, 0, 0, 88),
        (0x61, 0x70, 0, 0),
        (0x0f, 0x80, 0, 0),
        (0x95, 0, 0, 0),
    ];
    let prog = load_filter(&instructions, &mut [0; 19 * 8]);
    let packet = [0u8; 14];
    let mut prog_attr = [0; 20];
    prog_attr[0] = prog as u32;
    prog_attr[2] = 14;
    prog_attr[4] = packet.as_ptr() as u32;
    assert_eq!(call(10, &mut prog_attr), 0);
    assert_eq!(prog_attr[1], if kind == 22 { 40 } else { 60 });
    assert_eq!(call(1, &mut attr), 0);
    assert_eq!(value, if kind == 22 { 30 } else { 20 });
    assert_eq!(call(21, &mut attr), 0);
    assert_eq!(call(1, &mut attr), -1);
    close(prog).unwrap();
    close(map).unwrap();
}
fn signed_packet_fields() {
    // Clang -O2 -target bpfel -mcpu=v4: high word of (s8)skb->len * (s16)field.
    let instructions = [
        (0x61, 0x16, 0, 0),
        (0xbf, 0xa3, 0, 0),
        (0x07, 0x03, 0, -2),
        (0xb4, 0x02, 0, 0),
        (0xb4, 0x04, 0, 2),
        (0x85, 0x00, 0, 26),
        (0xbf, 0x60, 8, 0),
        (0x89, 0xa1, -2, 0),
        (0x2f, 0x10, 0, 0),
        (0x77, 0x00, 0, 32),
        (0x95, 0x00, 0, 0),
    ];
    let prog = load_filter(&instructions, &mut [0; 11 * 8]);
    let mut packet = [0u8; 14 + 128];
    for (len, field, expected) in [(14, -1i16, u32::MAX), (128, -1, 0), (128, 1, u32::MAX)] {
        packet[14..16].copy_from_slice(&field.to_le_bytes());
        let mut attr = [0; 20];
        attr[0] = prog as u32;
        attr[2] = 14 + len;
        attr[4] = packet.as_ptr() as u32;
        assert_eq!(call(10, &mut attr), 0);
        assert_eq!(attr[1], expected);
    }
    close(prog).unwrap();
}

fn signed_quotient_and_remainder() {
    // Clang -O2 -target bpfel -mcpu=v4: a / b XOR ((u32)(c % b) << 16).
    let instructions = [
        (0xb4, 0x06, 0, 0),
        (0xbf, 0xa3, 0, 0),
        (0x07, 0x03, 0, -6),
        (0xb4, 0x02, 0, 0),
        (0xb4, 0x04, 0, 6),
        (0x85, 0x00, 0, 26),
        (0x89, 0xa1, -4, 0),
        (0x16, 0x01, 6, 0),
        (0x89, 0xa2, -6, 0),
        (0x3c, 0x12, 1, 0),
        (0x89, 0xa6, -2, 0),
        (0x9c, 0x16, 1, 0),
        (0x64, 0x06, 0, 16),
        (0xac, 0x26, 0, 0),
        (0xbc, 0x60, 0, 0),
        (0x95, 0x00, 0, 0),
    ];
    let prog = load_filter(&instructions, &mut [0; 128]);
    for (a, b, c, expected) in [
        (-7i16, 3i16, -8i16, 0x0001_fffe),
        (7, -3, 8, 0xfffd_fffe),
        (7, 0, 8, 0),
    ] {
        let mut packet = [0u8; 14 + 6];
        for (out, field) in packet[14..].chunks_exact_mut(2).zip([a, b, c]) {
            out.copy_from_slice(&field.to_le_bytes());
        }
        let mut attr = [0; 20];
        attr[0] = prog as u32;
        attr[2] = packet.len() as u32;
        attr[4] = packet.as_ptr() as u32;
        assert_eq!(call(10, &mut attr), 0);
        assert_eq!(attr[1], expected);
    }
    close(prog).unwrap();
}

fn swap_packet_length() {
    // LLVM bpfel v4: read skb->len, bswap64, then return the high word.
    let instructions = [
        (0x61, 0x10, 0, 0),
        (0xd7, 0, 0, 64),
        (0x77, 0, 0, 32),
        (0x95, 0, 0, 0),
    ];
    let prog = load_filter(&instructions, &mut [0; 32]);
    let packet = [0u8; 14 + 258];
    for (len, expected) in [(14, 0x0e00_0000), (258, 0x0201_0000)] {
        let mut attr = [0; 20];
        attr[0] = prog as u32;
        attr[2] = 14 + len;
        attr[4] = packet.as_ptr() as u32;
        assert_eq!(call(10, &mut attr), 0);
        assert_eq!(attr[1], expected);
    }
    close(prog).unwrap();
}

fn long_jump() {
    let instructions = [
        (0x61, 0x10, 0, 0),
        (0x15, 0, 2, 14),
        (0xb7, 0, 0, 3),
        (0x06, 0, 0, 1),
        (0xb7, 0, 0, 7),
        (0x95, 0, 0, 0),
    ];
    let prog = load_filter(&instructions, &mut [0; 48]);
    let packet = [0u8; 14 + 15];
    for (len, expected) in [(14, 7), (15, 3)] {
        let mut attr = [0; 20];
        attr[0] = prog as u32;
        attr[2] = 14 + len;
        attr[4] = packet.as_ptr() as u32;
        assert_eq!(call(10, &mut attr), 0);
        assert_eq!(attr[1], expected);
    }
    close(prog).unwrap();
}

fn packet_mark() {
    let instructions = [(0x61, 0x10, 8, 0), (0x95, 0, 0, 0)];
    let prog = load_filter(&instructions, &mut [0; 16]);
    let frame = [0u8; 14];
    let mut ctx = [0u32; 49];
    ctx[2] = 0xff012345;
    let mut attr = [0; 20];
    attr[0] = prog as u32;
    attr[2] = 14;
    attr[4] = frame.as_ptr() as u32;
    assert_eq!(call(10, &mut attr), 0);
    assert_eq!(attr[1], 0);
    attr[12] = ctx.as_ptr() as u32;
    for (size, want) in [(9, 0x45), (12, ctx[2]), (196, ctx[2])] {
        attr[10] = size;
        assert_eq!(call(10, &mut attr), 0);
        assert_eq!(attr[1], want);
    }
    // Signed byte load from the high byte of mark must extend 0xff to all ones.
    let signed = load_filter(&[(0x91, 0x10, 11, 0), (0x95, 0, 0, 0)], &mut [0; 16]);
    attr[0] = signed as u32;
    assert_eq!(call(10, &mut attr), 0);
    assert_eq!(attr[1], u32::MAX);
    close(signed).unwrap();
    attr[0] = prog as u32;
    ctx[48] = 1;
    core::hint::black_box(&ctx);
    assert_eq!(call(10, &mut attr), -1);
    assert_eq!(unsafe { *ffi::__dcpu_errno_location() }, dcpu32_user::E2BIG as i32);
    ctx[4] = 0x800;
    core::hint::black_box(&ctx);
    attr[10] = 192;
    assert_eq!(call(10, &mut attr), -1);
    assert_eq!(unsafe { *ffi::__dcpu_errno_location() }, dcpu32_user::EINVAL as i32);
    close(prog).unwrap();
}

fn packet_context_output() {
    let prog = load_filter(&[(0x61, 0x10, 8, 0), (0x95, 0, 0, 0)], &mut [0; 16]);
    let packet = [0u8; 21];
    let input = [0u32, 0, 0x1234abcd];
    let mut output = [0xa5u8; 196];
    let mut expected = [0u8; 192];
    expected[8..12].copy_from_slice(&input[2].to_le_bytes());
    expected[40] = 1;
    expected[160] = 7;

    let mut attr = [0; 20];
    attr[0] = prog as u32;
    attr[2] = packet.len() as u32;
    attr[4] = packet.as_ptr() as u32;
    attr[10] = 12;
    attr[12] = input.as_ptr() as u32;
    attr[14] = output.as_mut_ptr() as u32;
    for capacity in [9usize, 192, 196] {
        output.fill(0xa5);
        attr[11] = capacity as u32;
        let result = call(10, &mut attr);
        if capacity < expected.len() {
            assert_eq!(result, -1);
            assert_eq!(unsafe { *ffi::__dcpu_errno_location() }, dcpu32_user::ENOSPC as i32);
        } else {
            assert_eq!(result, 0);
        }
        let copied = capacity.min(expected.len());
        assert_eq!(attr[1], input[2]);
        assert_eq!(attr[11], 192);
        assert_eq!(&output[..copied], &expected[..copied]);
        assert!(output[copied..].iter().all(|&b| b == 0xa5));
    }
    output.fill(0xa5);
    attr[3] = 1;
    attr[11] = 196;
    assert_eq!(call(10, &mut attr), -1);
    assert_eq!(unsafe { *ffi::__dcpu_errno_location() }, dcpu32_user::ENOSPC as i32);
    assert_eq!(attr[11], 196);
    assert_eq!(output, [0xa5; 196]);
    attr[3] = 0;
    for (size, pointer) in [(0, output.as_mut_ptr() as u32), (192, 0)] {
        attr[11] = size;
        attr[14] = pointer;
        assert_eq!(call(10, &mut attr), -1);
        assert_eq!(unsafe { *ffi::__dcpu_errno_location() }, dcpu32_user::EINVAL as i32);
    }
    close(prog).unwrap();
}

fn packet_interface_context() {
    // Fold all three words into a value whose byte order identifies each input.
    let prog = load_filter(&[
        (0x61, 0x10, 32, 0), (0x67, 0, 0, 8), (0x61, 0x12, 36, 0),
        (0x4f, 0x20, 0, 0), (0x67, 0, 0, 8), (0x61, 0x12, 40, 0),
        (0x4f, 0x20, 0, 0), (0x95, 0, 0, 0),
    ], &mut [0; 64]);
    let frame = [0xffu8; 14];
    let mut ctx = [0u32; 11];
    let mut output = [0u32; 48];
    let mut attr = [0; 20];
    attr[0] = prog as u32;
    attr[2] = frame.len() as u32;
    attr[4] = frame.as_ptr() as u32;
    attr[10] = 44;
    attr[12] = ctx.as_ptr() as u32;
    attr[11] = 192;
    attr[14] = output.as_mut_ptr() as u32;
    for (priority, ingress, device, want) in [(0, 0, 0, 1), (0xab, 0xcd, 0, 0xabcd01),
                                              (0x21, 0x43, 1, 0x214301)] {
        ctx[8..11].copy_from_slice(&[priority, ingress, device]);
        core::hint::black_box(&ctx);
        assert_eq!(call(10, &mut attr), 0);
        assert_eq!(attr[1], want);
        assert_eq!(&output[8..11], &[priority, ingress, 1]);
    }
    ctx[10] = 17;
    core::hint::black_box(&ctx);
    assert_eq!(call(10, &mut attr), -1);
    assert_eq!(unsafe { *ffi::__dcpu_errno_location() }, dcpu32_user::ENODEV as i32);
    close(prog).unwrap();
}

fn packet_segmentation_context() {
    // Pack the two values seen by the filter into the return register.
    let prog = load_filter(&[
        (0x61, 0x10, 164, 0), (0x67, 0, 0, 16), (0x61, 0x12, 176, 0),
        (0x4f, 0x20, 0, 0), (0x95, 0, 0, 0),
    ], &mut [0; 40]);
    let frame = [0xabu8; 21];
    let mut ctx = [0u32; 48];
    ctx[38..42].copy_from_slice(&[0xdeadbeef, 0xfedcba98, 65536, 65535]);
    ctx[44] = 0x10031;
    ctx[46..48].copy_from_slice(&[0x76543210, 0xba987654]);
    let mut output = [0u32; 48];
    let mut attr = [0; 20];
    attr[0] = prog as u32;
    attr[2] = frame.len() as u32;
    attr[4] = frame.as_ptr() as u32;
    attr[8] = 2;
    attr[10] = 192;
    attr[11] = 192;
    attr[12] = ctx.as_ptr() as u32;
    attr[14] = output.as_mut_ptr() as u32;
    assert_eq!(call(10, &mut attr), 0);
    assert_eq!(attr[1], 0xffff0031);
    let mut expected = ctx;
    expected[10] = 1;
    assert_eq!(output, expected);
    for (wire, segs) in [(6, 1), (65537, 1), (7, 65536)] {
        ctx[40] = wire;
        ctx[41] = segs;
        core::hint::black_box(&ctx);
        assert_eq!(call(10, &mut attr), -1);
        assert_eq!(unsafe { *ffi::__dcpu_errno_location() }, dcpu32_user::EINVAL as i32);
    }
    attr[10] = 0;
    attr[12] = 0;
    assert_eq!(call(10, &mut attr), 0);
    assert_eq!(attr[1], 0);
    assert_eq!(output[40], 7);
    close(prog).unwrap();
}

fn packet_protocol() {
    // Compiled shape of: unsigned filter(struct __sk_buff *skb) { return skb->protocol; }
    let instructions = [(0x61, 0x10, 16, 0), (0x95, 0, 0, 0)];
    let prog = load_filter(&instructions, &mut [0; 16]);
    for (field, prefix, expected) in [
        (0x0800u16, 0xffffu16, 0x0008),
        (0x86dd, 0, 0xdd86),
        (0x0600, 0, 0x0006),
        (0x05ff, 0xffff, 0x0100),
        (2, 0, 0x0400),
    ] {
        let mut frame = [0; 16];
        frame[12..14].copy_from_slice(&field.to_be_bytes());
        frame[14..].copy_from_slice(&prefix.to_be_bytes());
        let mut attr = [0; 20];
        attr[0] = prog as u32;
        attr[2] = frame.len() as u32;
        attr[4] = frame.as_ptr() as u32;
        assert_eq!(call(10, &mut attr), 0);
        assert_eq!(attr[1], expected);
    }
    // AF_UNIX datagrams have no Ethernet protocol, even with an Ethernet-like payload.
    use dcpu32_user::socket::*;
    let (sender, receiver) = socketpair(AF_UNIX, SOCK_DGRAM, 0).unwrap();
    setsockopt(receiver, SOL_SOCKET, SO_ATTACH_BPF, prog).unwrap();
    let mut payload = [0; 16];
    payload[12..14].copy_from_slice(&0x86ddu16.to_be_bytes());
    assert_eq!(send(sender, &payload, 0), Ok(16));
    let mut received = [0; 16];
    assert_eq!(
        recv(receiver, &mut received, MSG_DONTWAIT),
        Err(dcpu32_user::EAGAIN)
    );
    setsockopt(receiver, SOL_SOCKET, SO_DETACH_BPF, 0).unwrap();
    assert_eq!(send(sender, &payload, 0), Ok(16));
    assert_eq!(recv(receiver, &mut received, 0), Ok(16));
    assert_eq!(received, payload);
    close(sender).unwrap();
    close(receiver).unwrap();
    close(prog).unwrap();
}

fn pinned_counter() {
    let mut attr = [0u32; 20];
    attr[..4].copy_from_slice(&[2, 4, 4, 1]);
    let map = call(0, &mut attr);
    assert!(map >= 0);
    let mut metadata = [u32::MAX; 11];
    assert_eq!(info(map, &mut metadata, 40), 40);
    assert_eq!(&metadata[6..10], &[0; 4]);
    // Store key 0 on the stack, look it up, increment the value and return it.
    let instructions: [(u8, u8, i16, i32); 12] = [
        (0x62, 10, -4, 0),
        (0x18, 0x11, 0, map),
        (0, 0, 0, 0),
        (0xbf, 0xa2, 0, 0),
        (0x07, 2, 0, -4),
        (0x85, 0, 0, 1),
        (0x15, 0, 4, 0),
        (0xb7, 1, 0, 1),
        (0xc3, 0x10, 0, 1), // FETCH_ADD leaves the previous count in R1.
        (0x07, 1, 0, 1),
        (0xbf, 0x10, 0, 0),
        (0x95, 0, 0, 0),
    ];
    let prog = load_filter(&instructions, &mut [0; 12 * 8]);
    attr = [0; 20];
    attr[0] = map as u32;
    let key = 0u32;
    let mut value = 77u32;
    attr[2] = core::ptr::addr_of!(key) as u32;
    attr[4] = core::ptr::addr_of_mut!(value) as u32;
    assert_eq!(call(21, &mut attr), -1);
    assert_eq!(unsafe { *ffi::__dcpu_errno_location() }, 524);
    attr = [0; 20];
    attr[0] = map as u32;
    assert_eq!(call(22, &mut attr), 0);
    let alias = dup(map).unwrap();
    attr[0] = alias as u32;
    assert_eq!(call(22, &mut attr), -1);
    attr[2] = core::ptr::addr_of!(key) as u32;
    attr[4] = core::ptr::addr_of_mut!(value) as u32;
    for cmd in [2, 3, 21] {
        assert_eq!(call(cmd, &mut attr), -1);
        assert_eq!(
            unsafe { *ffi::__dcpu_errno_location() },
            dcpu32_user::EPERM as i32
        );
    }
    assert_eq!(call(1, &mut attr), 0);
    assert_eq!(value, 0);
    close(alias).unwrap();
    close(map).unwrap();
    let packet = [0u8; 14];
    for count in 1..=2 {
        attr = [0; 20];
        attr[0] = prog as u32;
        attr[2] = 14;
        attr[4] = packet.as_ptr() as u32;
        assert_eq!(call(10, &mut attr), 0);
        assert_eq!(attr[1], count);
    }
    close(prog).unwrap();
}
fn attached_filter() {
    use dcpu32_user::socket::*;
    let (a, b) = socketpair(AF_UNIX, SOCK_DGRAM, 0).unwrap();
    // Clang -O2 -target bpfel: load(ctx, 0, &limit, 1); return limit;
    let code: [[u8; 8]; 7] = [
        [0xbf, 0xa3, 0, 0, 0, 0, 0, 0],
        [0x07, 3, 0, 0, 0xff, 0xff, 0xff, 0xff], // destination fp-1
        [0xb4, 2, 0, 0, 0, 0, 0, 0],             // offset 0
        [0xb4, 4, 0, 0, 1, 0, 0, 0],             // one byte
        [0x85, 0, 0, 0, 26, 0, 0, 0],            // skb_load_bytes
        [0x71, 0xa0, 0xff, 0xff, 0, 0, 0, 0],
        [0x95, 0, 0, 0, 0, 0, 0, 0],
    ];
    let mut attr = [0; 20];
    attr[0] = 1;
    attr[1] = code.len() as u32;
    attr[2] = code.as_ptr() as u32;
    attr[4] = c"GPL".as_ptr() as u32;
    let fd = call(5, &mut attr);
    assert!(fd >= 0);
    setsockopt(b, SOL_SOCKET, SO_ATTACH_BPF, fd).unwrap();
    close(fd).unwrap();
    assert_eq!(send(a, &[0, 42], 0), Ok(2));
    assert_eq!(send(a, &[2, 17, 99], 0), Ok(3));
    let mut out = [0; 8];
    assert_eq!(recv(b, &mut out, 0), Ok(2));
    assert_eq!(&out[..2], &[2, 17]);
    setsockopt(b, SOL_SOCKET, SO_DETACH_BPF, 0).unwrap();
    assert_eq!(send(a, &[0, 42, 99], 0), Ok(3));
    assert_eq!(recv(b, &mut out, 0), Ok(3));
    assert_eq!(&out[..3], &[0, 42, 99]);
    close(a).unwrap();
    close(b).unwrap();
}
fn run() -> ! {
    let mut attr = [0; 20];
    attr[..4].copy_from_slice(&[1, 4, 4, 8]);
    attr[7] = u32::from_le_bytes(*b"bad-");
    assert_eq!(call(0, &mut attr), -1);
    assert_eq!(
        unsafe { *ffi::__dcpu_errno_location() },
        dcpu32_user::EINVAL as i32
    );
    attr[7..11].fill(u32::from_le_bytes(*b"aaaa"));
    assert_eq!(call(0, &mut attr), -1);
    assert_eq!(
        unsafe { *ffi::__dcpu_errno_location() },
        dcpu32_user::EINVAL as i32
    );
    attr[10] = u32::from_le_bytes(*b"ABC\0");
    let max_name_fd = call(0, &mut attr);
    assert!(max_name_fd >= 0);
    let mut max_name_info = [0; 11];
    assert_eq!(info(max_name_fd, &mut max_name_info, 40), 40);
    assert_eq!(&max_name_info[6..10], &attr[7..11]);
    close(max_name_fd).unwrap();
    attr[7..11].copy_from_slice(&[
        u32::from_le_bytes(*b"rx_1"),
        u32::from_le_bytes(*b".pkt"),
        0,
        u32::MAX,
    ]);
    let map = call(0, &mut attr);
    assert!(map >= 0);
    let alias = dup(map).unwrap();
    let mut metadata = [u32::MAX; 11];
    assert_eq!(info(map, &mut metadata, 44), 40);
    let id = metadata[1];
    assert_ne!(id, 0);
    assert_eq!(&metadata[..6], &[1, id, 4, 4, 8, 0]);
    assert_eq!(&metadata[6..], &[attr[7], attr[8], 0, 0, u32::MAX]);
    metadata.fill(u32::MAX);
    assert_eq!(info(alias, &mut metadata, 8), 8);
    assert_eq!(&metadata[..3], &[1, id, u32::MAX]);
    attr = [0; 20];
    assert_eq!(call(12, &mut attr), 0);
    assert_eq!(attr[1], id);
    attr[0] = id;
    let reopened = call(14, &mut attr);
    assert!(reopened >= 0 && reopened != alias && reopened != map);
    assert_eq!(info(reopened, &mut metadata, 27), 27);
    assert_eq!(metadata[6].to_le_bytes(), [b'r', b'x', b'_', 0xff]);
    assert_eq!(metadata[1], id);
    close(reopened).unwrap();
    assert_eq!(call(12, &mut attr), -1);
    let child = dcpu32_user::fork().unwrap();
    if child == 0 {
        dcpu32_user::setuid(1234).unwrap();
        let mut ids = [0; 20];
        assert_eq!(call(12, &mut ids), -1);
        ids[0] = id;
        assert_eq!(call(14, &mut ids), -1);
        assert_eq!(info(alias, &mut metadata, 8), 8);
        assert_eq!(metadata[1], id);
        exit(0);
    }
    assert_eq!(dcpu32_user::waitpid(child, 0), Ok((child, 0)));
    let key = 17u32;
    let mut value = 234u32;
    attr = [0; 20];
    attr[0] = map as u32;
    attr[2] = core::ptr::addr_of!(key) as u32;
    attr[4] = core::ptr::addr_of_mut!(value) as u32;
    attr[6] = 1;
    assert_eq!(call(2, &mut attr), 0);
    assert_eq!(call(2, &mut attr), -1);
    close(map).unwrap();
    attr[0] = alias as u32;
    attr[6] = 0;
    value = 0;
    assert_eq!(call(1, &mut attr), 0);
    assert_eq!(value, 234);
    value = 0;
    assert_eq!(call(21, &mut attr), 0);
    assert_eq!(value, 234);
    assert_eq!(call(1, &mut attr), -1);
    assert_eq!(
        unsafe { *ffi::__dcpu_errno_location() },
        dcpu32_user::ENOENT as i32
    );
    assert_eq!(call(21, &mut attr), -1);
    assert_eq!(
        unsafe { *ffi::__dcpu_errno_location() },
        dcpu32_user::ENOENT as i32
    );
    assert_eq!(call(2, &mut attr), 0);
    attr[4] = 0;
    assert_eq!(call(3, &mut attr), 0);
    close(alias).unwrap();

    let mut code: [u8; 24] = [
        0xbf, 0x16, 0, 0, 0, 0, 0, 0, 0x28, 0, 0, 0, 12, 0, 0, 0, 0x95, 0, 0, 0, 0, 0, 0, 0,
    ];
    attr = [0; 20];
    attr[0] = 1;
    attr[1] = 3;
    attr[2] = code.as_ptr() as u32;
    attr[4] = c"GPL".as_ptr() as u32;
    let prog = call(5, &mut attr);
    assert!(prog >= 0);
    let mut ids = [0; 20];
    assert_eq!(call(11, &mut ids), 0);
    ids[0] = ids[1];
    let by_id = call(13, &mut ids);
    assert!(by_id >= 0);
    close(by_id).unwrap();
    ids[0] = id;
    assert_eq!(call(14, &mut ids), -1);
    metadata.fill(u32::MAX);
    assert_eq!(info(prog, &mut metadata, 28), 8);
    assert_eq!(metadata[0], 1);
    assert_ne!(metadata[1], 0);
    assert_ne!(metadata[1], id);
    assert_eq!(metadata[2], u32::MAX);
    code[0] = 0xff;
    assert_eq!(call(5, &mut attr), -1);
    core::hint::black_box(&code);
    let mut packet = [0x55u8; 28];
    packet[26..].copy_from_slice(&[0x86, 0xdd]);
    attr = [0; 20];
    attr[0] = prog as u32;
    attr[2] = packet.len() as u32;
    attr[4] = packet.as_ptr() as u32;
    assert_eq!(call(10, &mut attr), 0);
    assert_eq!(attr[1], 0x86dd);
    assert_eq!(attr[3], 28);
    let mut expected = packet;
    expected[..14].fill(0);
    let mut output = [0xa5u8; 32];
    for (hint, copied, status) in [
        (0, 28, 0),
        (7, 7, -1),
        (20, 20, -1),
        (28, 28, 0),
        (32, 28, 0),
    ] {
        output.fill(0xa5);
        attr[1] = 0;
        attr[3] = hint;
        attr[6] = output.as_mut_ptr() as u32;
        attr[8] = 2;
        assert_eq!(call(10, &mut attr), status);
        if status != 0 {
            assert_eq!(
                unsafe { *ffi::__dcpu_errno_location() },
                dcpu32_user::ENOSPC as i32
            );
        }
        assert_eq!(attr[1], 0x86dd);
        assert_eq!(attr[3], 28);
        assert_eq!(&output[..copied], &expected[..copied]);
        assert!(output[copied..].iter().all(|&b| b == 0xa5));
    }
    attr[3] = 7;
    attr[6] = 0;
    assert_eq!(call(10, &mut attr), -1);
    assert_eq!(
        unsafe { *ffi::__dcpu_errno_location() },
        dcpu32_user::ENOSPC as i32
    );
    assert_eq!(attr[3], 28);
    close(prog).unwrap();
    sequence_map(22);
    sequence_map(23);
    packet_context_output();
    packet_interface_context();
    packet_segmentation_context();
    packet_mark();
    packet_protocol();
    long_jump();
    swap_packet_length();
    signed_quotient_and_remainder();
    signed_packet_fields();
    pinned_counter();
    attached_filter();
    write(1, b"Linux eBPF ok\n").unwrap();
    exit(0)
}

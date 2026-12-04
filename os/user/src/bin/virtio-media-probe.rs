#![no_std]
#![no_main]
use dcpu32_user::{
    close, open, read,
    sysmem::{Collection, Constraints},
    write, EAGAIN, EINVAL, O_RDONLY, O_WRONLY,
};
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    dcpu32_user::exit(run())
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    use core::fmt::{self, Write};
    struct Stderr;
    impl Write for Stderr {
        fn write_str(&mut self, message: &str) -> fmt::Result {
            write(2, message.as_bytes())
                .map(|_| ())
                .map_err(|_| fmt::Error)
        }
    }
    let _ = writeln!(Stderr, "virtio-media-probe: {info}");
    dcpu32_user::exit(127)
}

fn run() -> i32 {
    let input = open(b"/dev/input0", O_RDONLY).unwrap();
    let audio = open(b"/dev/audio", O_WRONLY).unwrap();
    let mut buffer = Collection::create(Constraints::bytes(4096, 4096), 0).unwrap();
    buffer
        .write_range(0, 12, &[1, 0, 254, 255, 255, 255, 52, 18])
        .unwrap();
    assert_eq!(buffer.play_pcm(0, 0, 3), Err(EINVAL));
    buffer.play_pcm(0, 12, 8).unwrap();
    assert_eq!(write(audio, &[9, 0, 246, 255]), Ok(4));
    // The test sink waits for the ready marker. Sixteen pages fill the negotiated
    // software buffer and leave the final transfer queued in DMA.
    for _ in 0..16 {
        buffer.play_pcm(0, 0, 4096).unwrap();
    }
    assert_eq!(buffer.play_pcm(0, 0, 4096), Err(EAGAIN));
    let mut event = [0; 8];
    write(1, b"virtio-media ready\n").unwrap();
    let mut matched = [false; 3];
    for _ in 0..10000 {
        match read(input, &mut event) {
            Ok(8) => {
                let kind = u16::from_le_bytes([event[0], event[1]]);
                let code = u16::from_le_bytes([event[2], event[3]]);
                let value = i32::from_le_bytes(event[4..8].try_into().unwrap());
                match (kind, code, value) {
                    (3, 0, 1280) => matched[0] = true,
                    (3, 1, 720) => matched[1] = true,
                    (1, 30, 1) => matched[2] = true,
                    _ => {}
                }
                if matched == [true; 3] && kind == 0 {
                    buffer.play_pcm(0, 0, 4096).unwrap();
                    close(audio).unwrap();
                    close(input).unwrap();
                    write(1, b"virtio-media ok\n").unwrap();
                    return 0;
                }
            }
            Err(EAGAIN) => {
                dcpu32_user::process::sched_yield().unwrap();
            }
            _ => panic!("input read"),
        }
    }
    panic!("media events did not arrive")
}

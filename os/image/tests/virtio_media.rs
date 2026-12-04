//! Real guest POSIX, 9P, sysmem, media drivers and modern MMIO split rings.
use dcpu32_adapters::board::{Board, FileDisk};
use dcpu32_application::runtime::Machine;

#[test]
#[ignore = "built by make -C os virtio-media-check"]
fn shared_pcm_and_window_input_reach_the_guest_and_host() {
    let image = std::fs::read(std::env::var_os("DCPU32_MEDIA_IMAGE").unwrap()).unwrap();
    let archive = std::env::var_os("DCPU32_MEDIA_ARCHIVE").unwrap();
    let mut board = Board::new(64 << 20, &image).unwrap();
    board.attach_virtio_input();
    board.attach_virtio_sound();
    board
        .attach_disk(Box::new(FileDisk::open(archive, true).unwrap()))
        .unwrap();
    let mut m = Machine::new(board, true);
    let mut console = Vec::new();
    let mut sent = false;
    let mut pcm = Vec::new();
    for _ in 0..16000 {
        let (steps, _) = m.run(8192);
        console.extend(m.bus.take_output());
        if !sent && console.ends_with(b"virtio-media ready\n") {
            m.bus.virtio_input_push(&[(3, 0, 1280), (3, 1, 720)]);
            m.bus.virtio_input_push(&[(1, 30, 1)]);
            sent = true;
        }
        if sent {
            while let Some(block) = m.bus.take_virtio_pcm() {
                pcm.extend(block);
            }
        }
        if console.ends_with(b"virtio-media ok\n") {
            assert_eq!(&pcm[..6], &[1, -2, -1, 0x1234, 9, -10]);
            assert_eq!(pcm.len(), 6 + 17 * 2048);
            for period in pcm[6..].chunks_exact(2048) {
                assert!(period[..6].iter().all(|&sample| sample == 0));
                assert_eq!(&period[6..10], &[1, -2, -1, 0x1234]);
                assert!(period[10..].iter().all(|&sample| sample == 0));
            }
            return;
        }
        if steps < 8192 {
            break;
        }
    }
    panic!(
        "PC {:#x} UART {:?}, {} PCM samples",
        m.cpu.state.pc,
        String::from_utf8_lossy(&console),
        pcm.len()
    );
}

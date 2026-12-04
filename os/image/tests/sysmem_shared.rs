//! Exercise the POSIX client and the archive service with no display attached.
use dcpu32_adapters::board::{Board, FileDisk};
use dcpu32_application::runtime::Machine;

#[test]
#[ignore = "requires the guest image from make sysmem-shared-check"]
fn headless_processes_share_negotiated_pages() {
    let image = std::env::var_os("DCPU32_SHARED_IMAGE").unwrap();
    let archive = std::env::var_os("DCPU32_SHARED_ARCHIVE").unwrap();
    let mut board = Board::new(16 << 20, &std::fs::read(image).unwrap()).unwrap();
    board
        .attach_disk(Box::new(FileDisk::open(archive, true).unwrap()))
        .unwrap();
    let mut machine = Machine::new(board, true);
    let mut uart = Vec::new();
    let success = b"sysmem shared ok\n";
    for _ in 0..10_000 {
        let (count, _) = machine.run(4096);
        uart.extend_from_slice(&machine.bus.take_output());
        if uart.windows(success.len()).any(|line| line == success) {
            return;
        }
        if count < 4096 {
            break;
        }
    }
    panic!("guest output: {}", String::from_utf8_lossy(&uart));
}

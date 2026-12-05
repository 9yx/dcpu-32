use dcpu32_adapters::board::{Board, FileDisk};
use dcpu32_application::runtime::Machine;

#[test]
#[ignore = "requires make pmwin-check"]
fn loads_presentation_manager_queue_api_over_9p() {
    let image = std::fs::read(std::env::var_os("DCPU32_PMWIN_IMAGE").unwrap()).unwrap();
    let archive = std::env::var_os("DCPU32_PMWIN_ARCHIVE").unwrap();
    let mut board = Board::new(40 << 20, &image).unwrap();
    board.attach_hgc();
    board.attach_disk(Box::new(FileDisk::open(archive, true).unwrap())).unwrap();
    let mut machine = Machine::new(board, true);
    let mut output = Vec::new();
    let mut idle = 0;
    for _ in 0..30_000 {
        let (steps, _) = machine.run(2048);
        output.extend(machine.bus.take_output());
        let success = b"native PMWIN queue passed\n";
        if output.windows(success.len()).any(|line| line == success) {
            return;
        }
        if steps == 0 {
            idle += 1;
            if idle == 30 { break; }
            machine.bus.tick(10_000);
        }
    }
    panic!("guest output: {}", String::from_utf8_lossy(&output));
}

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
    let mut painted = false;
    let mut child_painted = false;
    let mut pressed = false;
    let mut released = false;
    // Includes the cross-process system atom test before the window and paint checks.
    for _ in 0..50_000 {
        let (steps, _) = machine.run(2048);
        output.extend(machine.bus.take_output());
        let press = b"native PMWIN press key\n";
        if !pressed && output.windows(press.len()).any(|line| line == press) {
            assert!(machine.bus.receive_key(b'A', 0x1e, 0));
            pressed = true;
        }
        let release = b"native PMWIN release key\n";
        if !released && output.windows(release.len()).any(|line| line == release) {
            assert!(pressed);
            assert!(machine.bus.receive_key(b'A', 0x9e, 0));
            released = true;
        }
        let surface = b"native PMWIN surface visible\n";
        if !painted && output.windows(surface.len()).any(|line| line == surface) {
            let hgc = machine.bus.hgc().unwrap();
            assert!(hgc.video_enabled());
            let frame = hgc.frame();
            let offset = (frame.height - 30 - 60) * frame.width + 20;
            assert_ne!(frame.pixels[offset], frame.pixels[offset + 1]);
            assert_eq!(frame.pixels[offset], frame.pixels[offset + 3]);
            assert_eq!(frame.pixels[offset + 1], frame.pixels[offset + 4]);
            painted = true;
        }
        let child = b"native PMWIN child surface visible\n";
        if !child_painted && output.windows(child.len()).any(|line| line == child) {
            assert!(painted);
            let frame = machine.bus.hgc().unwrap().frame();
            let offset = (frame.height - 30 - 60) * frame.width + 20;
            assert_eq!(frame.pixels[offset - 1], frame.pixels[offset]);
            assert_ne!(frame.pixels[offset], frame.pixels[offset + 2]);
            assert_eq!(frame.pixels[offset], frame.pixels[offset + 3]);
            child_painted = true;
        }
        let success = b"native PMWIN queue passed\n";
        if output.windows(success.len()).any(|line| line == success) {
            assert!(released && child_painted);
            let frame = machine.bus.hgc().unwrap().frame();
            let offset = (frame.height - 30 - 60) * frame.width + 20;
            assert_eq!(frame.pixels[offset], frame.pixels[offset + 1]);
            assert_eq!(frame.pixels[offset], frame.pixels[offset + 2]);
            return;
        }
        if steps == 0 {
            idle += 1;
            if idle == 30 { break; }
            machine.bus.tick(10_000);
        } else {
            idle = 0;
        }
    }
    panic!("guest output: {}", String::from_utf8_lossy(&output));
}

use dcpu32_adapters::{
    board::{Board, FileDisk},
    hgc::Intensity,
};
use dcpu32_application::runtime::Machine;

#[test]
#[ignore = "requires the guest image from make vello-check"]
fn vello_scene_reaches_hercules() {
    let image = std::env::var_os("DCPU32_VELLO_IMAGE").unwrap();
    let archive = std::env::var_os("DCPU32_VELLO_ARCHIVE").unwrap();
    let mut board = Board::new(40 << 20, &std::fs::read(image).unwrap()).unwrap();
    board.attach_hgc();
    board
        .attach_disk(Box::new(FileDisk::open(archive, true).unwrap()))
        .unwrap();
    let mut machine = Machine::new(board, true);
    let mut output = Vec::new();
    let marker = b"Vello frame presented\n";
    for _ in 0..50_000 {
        let (count, _) = machine.run(4096);
        output.extend(machine.bus.take_output());
        if output.windows(marker.len()).any(|line| line == marker) {
            let frame = machine.bus.hgc().unwrap().frame();
            assert_eq!((frame.width, frame.height), (720, 348));
            let pixel = |x: usize, y: usize| frame.pixels[y * frame.width + x];
            assert_ne!(pixel(165, 174), Intensity::Off);
            assert_ne!(pixel(250, 115), Intensity::Off);
            assert_eq!(pixel(250, 174), Intensity::Off);
            assert_eq!(pixel(110, 110), Intensity::Off);
            assert_eq!(pixel(700, 330), Intensity::Off);
            return;
        }
        if count < 4096 {
            break;
        }
    }
    panic!("Vello frame did not reach Hercules: {}", String::from_utf8_lossy(&output));
}

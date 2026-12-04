use dcpu32_adapters::{board::{Board, FileDisk}, hgc::Intensity};
use dcpu32_application::runtime::Machine;

#[test]
#[ignore = "requires the guest image from make fontations-check"]
fn opentype_text_reaches_hercules() {
    let image = std::env::var_os("DCPU32_FONT_IMAGE").unwrap();
    let archive = std::env::var_os("DCPU32_FONT_ARCHIVE").unwrap();
    let mut board = Board::new(40 << 20, &std::fs::read(image).unwrap()).unwrap();
    board.attach_hgc();
    board.attach_disk(Box::new(FileDisk::open(archive, true).unwrap())).unwrap();
    let mut machine = Machine::new(board, true);
    let mut output = Vec::new();
    for _ in 0..50_000 {
        let (count, _) = machine.run(4096);
        output.extend(machine.bus.take_output());
        if output.windows(b"Fontations frame presented\n".len())
            .any(|line| line == b"Fontations frame presented\n")
        {
            let frame = machine.bus.hgc().unwrap().frame();
            assert_eq!((frame.width, frame.height), (720, 348));
            let mut ink = 0;
            for (index, intensity) in frame.pixels.iter().enumerate() {
                if *intensity != Intensity::Off {
                    let (x, y) = (index % frame.width, index / frame.width);
                    assert!((0..700).contains(&x) && (0..100).contains(&y));
                    ink += 1;
                }
            }
            assert!(ink > 100, "expected visible text, got {ink} lit pixels");
            return;
        }
        if count < 4096 {
            break;
        }
    }
    panic!("Fontations frame did not reach the display: {}", String::from_utf8_lossy(&output));
}

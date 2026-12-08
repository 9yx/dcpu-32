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
            assert!(output.windows(b"Fontations LC_CTYPE UTF-8\n".len())
                .any(|line| line == b"Fontations LC_CTYPE UTF-8\n"));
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

#[test]
#[ignore = "requires the guest images from make fontations-check"]
fn gpi_text_reaches_virtio_overlay() {
    let image = std::env::var_os("DCPU32_FONT_GPU_IMAGE").unwrap();
    let archive = std::env::var_os("DCPU32_FONT_ARCHIVE").unwrap();
    let mut board = Board::new(64 << 20, &std::fs::read(image).unwrap()).unwrap();
    board.attach_virtio_gpu();
    board.attach_disk(Box::new(FileDisk::open(archive, true).unwrap())).unwrap();
    let mut machine = Machine::new(board, true);
    let mut output = Vec::new();
    const MARKER: &[u8] = b"Fontations overlay presented\n";
    for _ in 0..64_000 {
        let (steps, _) = machine.run(2048);
        output.extend(machine.bus.take_output());
        if output.windows(MARKER.len()).any(|line| line == MARKER) {
            assert!(output.windows(b"Fontations LC_CTYPE UTF-8\n".len())
                .any(|line| line == b"Fontations LC_CTYPE UTF-8\n"));
            let frame = machine.bus.virtio_gpu().unwrap().screen();
            let pixel = |x: usize, y: usize| &frame[(y * 2560 + x) * 4..][..3];
            assert_eq!(pixel(89, 45), [0, 0, 0]);
            assert_eq!(pixel(90, 45), [65, 39, 22]);
            assert_eq!(pixel(509, 140), [65, 39, 22]);
            assert_eq!(pixel(510, 140), [0, 0, 0]);
            assert_eq!(pixel(509, 141), [0, 0, 0]);
            let mut ink = 0;
            for y in 45..141 {
                for x in 90..510 {
                    if pixel(x, y) == [255, 255, 255] { ink += 1; }
                }
            }
            assert!(ink > 100, "expected visible text in GPI overlay, got {ink} lit pixels");
            return;
        }
        if steps < 2048 { break; }
    }
    panic!("Fontations frame did not reach the overlay: {}", String::from_utf8_lossy(&output));
}

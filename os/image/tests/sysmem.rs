//! Test the actual image with make -C os sysmem-check.
use dcpu32_adapters::{board::{Board, FileDisk}, hgc::Intensity};
use dcpu32_application::runtime::Machine;

#[test]
#[ignore = "requires the guest image from make sysmem-check"]
fn mmap_collection_reaches_the_visible_hgc_page() {
    let image = std::env::var_os("DCPU32_SYSMEM_IMAGE").unwrap();
    let archive = std::env::var_os("DCPU32_SYSMEM_ARCHIVE").unwrap();
    let mut board = Board::new(40 << 20, &std::fs::read(image).unwrap()).unwrap();
    board.attach_hgc();
    board.attach_disk(Box::new(FileDisk::open(archive, true).unwrap())).unwrap();
    let mut machine = Machine::new(board, true);
    let mut output = Vec::new();
    let mut verified = 0;
    let expected: [(&[u8], &[usize]); 3] = [
        (b"sysmem visible\n", &[0, 720 * 348 - 1]),
        (b"sysmem nv12\n", &[1]),
        (b"sysmem rgb\n", &[2]),
    ];
    for _ in 0..10_000 {
        let (count, _) = machine.run(4096);
        output.extend_from_slice(&machine.bus.take_output());
        let (marker, lit) = expected[verified];
        if output.ends_with(marker) {
            let frame = machine.bus.hgc().unwrap().frame();
            assert_eq!((frame.width, frame.height), (720, 348));
            for (at, pixel) in frame.pixels.iter().enumerate() {
                assert_eq!(*pixel, if lit.contains(&at) { Intensity::Normal } else { Intensity::Off }, "{at}");
            }
            verified += 1;
            if verified == expected.len() {
                return;
            }
        }
        if count < 4096 {
            break;
        }
    }
    panic!("guest did not present a Sysmem frame: {}", String::from_utf8_lossy(&output));
}

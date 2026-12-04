//! Exercise the guest application through the POSIX server and the 9P graphics export.
use dcpu32_adapters::{
    board::{Board, FileDisk},
    hgc::Intensity,
};
use dcpu32_application::runtime::Machine;

#[test]
#[ignore = "requires the image from make gpi-check"]
fn visible_gpi_frame() {
    let image = std::fs::read(std::env::var_os("DCPU32_GPI_IMAGE").unwrap()).unwrap();
    let archive = std::env::var_os("DCPU32_GRAPHICS_ARCHIVE").unwrap();
    let mut board = Board::new(40 << 20, &image).unwrap();
    board.attach_hgc();
    board
        .attach_disk(Box::new(FileDisk::open(archive, true).unwrap()))
        .unwrap();
    let has_font = std::env::var("DCPU32_GPI_FONT").as_deref() == Ok("1");
    let mut machine = Machine::new(board, true);
    // Both cases load the spooler executable twice through the archive server.
    // The font case also transfers the original module twice and reads two snapshots.
    // With repeated path expansion it publishes the frame at about 459 million steps.
    let limit = if has_font { 500_000_000 } else { 320_000_000 };
    let mut steps = 0;
    let mut idle_ticks = 0;
    let mut output = Vec::new();
    let mut printing = false;
    let mut staged = false;
    let mut delivered = false;
    let met_raw = [0xab, 0x80, 0, 0x99, 0x78, 0x56];
    while steps < limit {
        if printing {
            // Advance the parallel handshake while the headless guest writes.
            machine.bus.tick(10);
        }
        let (count, _) = machine.run(128);
        steps += count;
        output.extend(machine.bus.take_output());
        if output.ends_with(b"native GPI LPT1 raw starting\n") {
            printing = true;
        } else if !staged && output.ends_with(b"native GPI LPT1 queued staged\n") {
            assert!(printing);
            let printed = machine.bus.hgc_mut().unwrap().take_printed();
            let raster = printed.strip_prefix(b"PAGE-ONE\0\r\nBC").expect("direct raw stream");
            let raster = raster.strip_prefix(&met_raw).expect("direct MET raw stream");
            assert_eq!(raster, include_bytes!("../../gpi/tests/fixtures/ibm4201-line-newframe-enddoc.bin"));
            staged = true;
        } else if output.ends_with(b"native GPI LPT1 raw delivered\n") {
            assert!(staged);
            let printed = machine.bus.hgc_mut().unwrap().take_printed();
            let raster = printed.strip_prefix(&met_raw).expect("queued MET raw stream");
            let expected = include_bytes!("../../gpi/tests/fixtures/ibm4201-line-newframe-enddoc.bin");
            let archive = raster.strip_prefix(expected).expect("queued MET raster stream");
            let recorded = archive.strip_prefix(expected).expect("standard spool file read through POSIX");
            let text = recorded.strip_prefix(expected).expect("standard spool file recorded and printed by the guest");
            if has_font {
                assert!(text.starts_with(b"\x1b5\0") && text.windows(2).any(|bytes| bytes == b"\x1bL"),
                    "the queued FOCA glyph must emit raster data: {text:02x?}");
            } else {
                assert!(text.is_empty());
            }
            delivered = true;
            break;
        }
        if count < 128 {
            if idle_ticks == 100 {
                break;
            }
            // A sleeping spooler and its client need the board timer to wake up.
            machine.bus.tick(100_000);
            idle_ticks += 1;
        }
    }
    assert!(delivered, "after {steps} steps: {}", String::from_utf8_lossy(&output));
    steps += machine.run(limit.saturating_sub(steps)).0;
    output.extend(machine.bus.take_output());
    assert!(machine.bus.hgc_mut().unwrap().take_printed().is_empty());
    assert!(
        String::from_utf8_lossy(&output).contains("native GPI frame published"),
        "guest output after {steps} steps: {}",
        String::from_utf8_lossy(&output)
    );
    assert!(String::from_utf8_lossy(&output).contains("native PMGPI and PMGRE exports executed"));
    let modules = std::env::var("DCPU32_GPI_MODULES").as_deref() == Ok("1");
    assert_eq!(
        String::from_utf8_lossy(&output).contains("PMGPI and PMGRE names resolved"),
        modules
    );
    let hgc = machine.bus.hgc().unwrap();
    assert!(hgc.video_enabled());
    let frame = hgc.frame();
    assert_eq!((frame.width, frame.height), (720, 348));
    assert_eq!(
        String::from_utf8_lossy(&output).contains("native public GPI fonts shared across processes"),
        has_font,
    );
    // Resource 1002, glyph A, read independently from the disk's Courier record.
    let glyph = [0x00, 0x00, 0x70, 0x10, 0x28, 0x28, 0x7c, 0x44, 0xee, 0x00];
    // FOCA glyph 280, CP437 byte E0, from the original Courier resource.
    let alpha = [0, 0, 0, 0, 0x32, 0x4c, 0x44, 0x4c, 0x32, 0];
    for (offset, pixel) in frame.pixels.iter().enumerate() {
        let (x, y) = (offset % frame.width, 347 - offset / frame.width);
        let letter = has_font
            && (80..87).contains(&x)
            && (59..=68).contains(&y)
            && glyph[68 - y] & (0x80 >> (x - 80)) != 0;
        let arc = matches!((x, y), (101, 12) | (100, 13) | (99, 12) | (100, 11));
        let vertical_letters = has_font
            && (220..227).contains(&x)
            && [58, 70].into_iter().any(|top| {
                (top - 9..=top).contains(&y) && glyph[top - y] & (0x80 >> (x - 220)) != 0
            });
        let greek = has_font
            && (100..107).contains(&x)
            && (59..=68).contains(&y)
            && alpha[68 - y] & (0x80 >> (x - 100)) != 0;
        let plus = (x == 120 && (9..=15).contains(&y)) || (y == 12 && (117..=123).contains(&x));
        let shaded = (132..140).contains(&x) && (10..14).contains(&y) && (x + y) % 2 == 1;
        let tile = (145..151).contains(&x)
            && (10..14).contains(&y)
            && (((x - 145) % 3 == 1) == (y % 2 == 1));
        let image = matches!((x, y), (156, 14) | (158, 14) | (157, 13));
        let lit = (y == 13 && (168..=170).contains(&x))
            || (x, y) == (163, 13)
            || (x, y) == (67, 12)
            || matches!((x, y), (175, 10) | (177, 10) | (176, 11))
            || (y == 10 && (182..=185).contains(&x))
            || (x == 185 && (11..=12).contains(&y))
            || (y == 8 && (187..190).contains(&x))
            || (x, y) == (192, 12)
            || ((200..=204).contains(&x) && (11..=13).contains(&y))
            || ((211..214).contains(&x) && (12..14).contains(&y))
            || ((246..=252).contains(&x) && (18..=22).contains(&y))
            || ((248..=252).contains(&x) && (23..=24).contains(&y))
            || ((264..268).contains(&x) && (14..16).contains(&y))
            || ((280..=283).contains(&x) && (20..=23).contains(&y))
            || matches!((x, y), (300, 30) | (303, 30) | (306, 30) | (309, 30))
            || ((320..326).contains(&x) && (30..36).contains(&y)
                && !((322..324).contains(&x) && (32..34).contains(&y)))
            || ((332..=338).contains(&x) && (30..=36).contains(&y))
            || image
            || tile
            || shaded
            || matches!((x, y), (128, 11) | (129, 13))
            || plus
            || greek
            || arc
            || vertical_letters
            || letter
            || (y == 12 && (16..=64).contains(&x))
            || (x, y) == (17, 32);
        assert_eq!(
            *pixel,
            if lit {
                Intensity::Normal
            } else {
                Intensity::Off
            },
            "({x},{y})"
        );
    }
}

//! Run with make -C os graphics-check after building the guest image.
use dcpu32_adapters::{
    board::{Board, FileDisk},
    hgc::Intensity,
};
use dcpu32_application::runtime::Machine;

const OEM_CURVE_OUTLINES: &[u8; 768] =
    include_bytes!("../../gdi/tests/fixtures/win101-oem-curve-outlines.bin");
const OEM_FULL_ARCS: &[u8; 384] =
    include_bytes!("../../gdi/tests/fixtures/win101-oem-full-arcs.bin");
const EGA_CURVE_PHASE: &[u8; 768] =
    include_bytes!("../../gdi/tests/fixtures/win101-ega-curve-phase.bin");

#[test]
#[ignore = "requires the guest image from make graphics-check"]
fn native_gdi_reaches_the_visible_hgc_page_through_posix_and_ninep() {
    const STEP_LIMIT: u64 = 100_000_000;
    let image = std::env::var_os("DCPU32_GRAPHICS_IMAGE").unwrap();
    let archive = std::env::var_os("DCPU32_GRAPHICS_ARCHIVE").unwrap();
    let ram_mib = std::env::var("DCPU32_GRAPHICS_RAM_MIB")
        .unwrap()
        .parse::<usize>()
        .unwrap();
    let mut board = Board::new(ram_mib << 20, &std::fs::read(image).unwrap()).unwrap();
    board.attach_hgc();
    board
        .attach_disk(Box::new(FileDisk::open(archive, true).unwrap()))
        .unwrap();
    let mut machine = Machine::new(board, true);
    let mut steps = 0;
    let mut observed_information = false;
    let mut observed_display = false;
    let mut observed_text = false;
    let mut observed_restored = false;
    let mut observed_spool = false;
    let mut transmitting = false;
    let mut output = Vec::new();
    while steps < STEP_LIMIT {
        if transmitting {
            // The headless machine advances device time only on explicit TICKs.
            machine.bus.tick(10);
        }
        let (count, _) = machine.run(128);
        steps += count;
        let written = machine.bus.take_output();
        if !written.is_empty() {
            output.extend_from_slice(&written);
            let hgc = machine.bus.hgc().unwrap();
            let enabled = hgc.video_enabled();
            if output.ends_with(b"GDI information context opened\n") {
                assert!(!enabled, "CreateIC enabled the display");
                observed_information = true;
            } else if output.ends_with(b"GDI display context opened\n") {
                assert!(observed_information, "CreateDC opened before CreateIC");
                assert!(enabled, "CreateDC failed to enable the display");
                observed_display = true;
            } else if output.ends_with(b"GDI LPT1 job staged\n") {
                assert!(machine.bus.hgc_mut().unwrap().take_printed().is_empty());
                observed_spool = true;
                transmitting = true;
            } else if output.ends_with(b"GDI LPT1 job delivered\n") {
                transmitting = false;
            } else if output.ends_with(b"GDI display returned to text\n") {
                assert!(observed_display && enabled);
                let frame = hgc.frame();
                assert_eq!((frame.width, frame.height), (720, 350));
                for page in [0, 0x8000] {
                    let mut cell = [0; 2];
                    assert!(hgc.read_vram(page, &mut cell));
                    assert_eq!(cell, [b' ', 7]);
                }
                observed_text = true;
            } else if output.ends_with(b"GDI graphics mode restored\n") {
                assert!(observed_text && enabled);
                let frame = hgc.frame();
                assert_eq!((frame.width, frame.height), (720, 348));
                for pair in frame.pixels.chunks_exact(2) {
                    assert_eq!(pair, [Intensity::Off, Intensity::Normal]);
                }
                observed_restored = true;
            }
        }
        if count < 128 {
            break;
        }
    }
    let output = String::from_utf8(output).unwrap();
    assert!(observed_restored, "after {steps} steps: {output:?}");
    assert!(observed_spool && output.contains("GDI LPT1 job delivered"));
    let printed = machine.bus.hgc_mut().unwrap().take_printed();
    let expected: Vec<_> = (0..513)
        .map(|index| (index as u8).rotate_left(1))
        .chain(*b"\r\n\x0c")
        .collect();
    assert_eq!(printed, expected);
    assert!(
        output.contains("GDI startup heap verified"),
        "after {steps} steps: {output:?}"
    );
    assert!(
        output.contains("GDI font file verified"),
        "after {steps} steps: {output:?}"
    );
    assert!(
        output.contains("GDI signed stretch verified"),
        "after {steps} steps: {output:?}"
    );
    assert!(
        output.contains("GDI printer file verified"),
        "after {steps} steps: {output:?}"
    );
    assert!(
        output.contains("native GDI frame published"),
        "after {steps} steps: {output:?}"
    );
    assert!(
        steps < STEP_LIMIT,
        "guest did not finish within the step budget"
    );
    assert!(
        machine.bus.hgc().unwrap().video_enabled(),
        "guest must resume display output"
    );
    let frame = machine.bus.hgc().unwrap().frame();
    assert_eq!((frame.width, frame.height), (720, 348));
    for (offset, pixel) in frame.pixels.iter().enumerate() {
        let (x, y) = (offset % frame.width, offset / frame.width);
        let rectangle = (32..176).contains(&x) && (32..120).contains(&y);
        let line = y == 201
            && (48..112).contains(&x)
            && 0xe7u8.rotate_left(((x - 48) & 7) as u32) & 0x80 != 0;
        let in_ellipse = |x: i32, y: i32| {
            let (dx, dy) = (2 * x + 1 - 460, 2 * y + 1 - 88);
            (dx * 24).pow(2) + (dy * 40).pow(2) <= (40i32 * 24).pow(2)
        };
        let (x_pixel, y_pixel) = (x as i32, y as i32);
        let ellipse = in_ellipse(x_pixel, y_pixel)
            && (y_pixel - 1..=y_pixel + 1)
                .any(|y| (x_pixel - 1..=x_pixel + 1).any(|x| !in_ellipse(x, y)));
        let wide_line = (297..319).contains(&x) && (198..202).contains(&y);
        let wide_arc = (300..332).contains(&x) && (230..262).contains(&y) && {
            let (x, y) = (x - 300, y - 230);
            OEM_FULL_ARCS[256 + 4 * y + x / 8] & (0x80 >> (x & 7)) != 0
        };
        let styled_curves = (620..684).contains(&x) && (100..132).contains(&y) && {
            let (x, y) = (x - 620, y - 100);
            OEM_CURVE_OUTLINES[256 + 8 * y + x / 8] & (0x80 >> (x & 7)) != 0
        };
        let ega_curve = (620..652).contains(&x) && (155..179).contains(&y) && {
            let (x, y) = (x - 620, y - 155);
            EGA_CURVE_PHASE[256 + 8 * y + x / 8] & (0x80 >> (x & 7)) != 0
        };
        let hatch = matches!((x, y), (97, 211 | 212) | (100, 213));
        let recorded_fill = (80..83).contains(&x) && (205..207).contains(&y);
        let recorded_frame = matches!((x, y), (84, 205..=207) | (85, 205 | 207));
        let oem = (400..416).contains(&x) && (250..266).contains(&y) && {
            let (x, y) = (x - 400, y - 250);
            matches!(
                (x, y),
                (11..=14, 1) | (1..=5, 2..=5) | (7..=8, 4..=7) | (0..=1, 6..=7)
            ) || x < 4 && (8..10).contains(&y) && (x + y) % 2 == 0
                || x < 5 && (10..14).contains(&y) && (matches!(x, 0 | 4) || y != 12)
        };
        let stretched = (430..438).contains(&x)
            && (250..254).contains(&y)
            && ((x - 430) / 2 + (y - 250) / 2) % 2 == 0;
        let oem_transfer = (450..466).contains(&x) && (250..266).contains(&y) && {
            let (x, y) = (x - 450, y - 250);
            (1..5).contains(&x) && (2..5).contains(&y) && (x + y) % 2 == 0
                || (6..14).contains(&x)
                    && (2..6).contains(&y)
                    && ((x - 6) / 2 + (y - 2) / 2) % 2 == 0
        };
        let oem_text = matches!((x, y), (502 | 521, 274) | (612, 260 | 261 | 279 | 280));
        let packed_bitmap = matches!((x, y), (540 | 544, 270));
        let oem_shapes = (x, y) == (560, 250) || (570..574).contains(&x) && (250..255).contains(&y);
        let oem_paths = matches!((x, y), (560 | 561 | 568, 260));
        let oem_escape = (x, y) == (600, 260);
        let ega_transfer = matches!((x, y), (485 | 495 | 496, 251));
        let expected = if rectangle
            || line
            || wide_line
            || ellipse
            || wide_arc
            || styled_curves
            || ega_curve
            || hatch
            || recorded_fill
            || recorded_frame
            || oem
            || stretched
            || oem_transfer
            || oem_text
            || packed_bitmap
            || oem_shapes
            || oem_paths
            || oem_escape
            || ega_transfer
        {
            Intensity::Normal
        } else {
            Intensity::Off
        };
        assert_eq!(*pixel, expected, "visible HGC pixel at ({x}, {y})");
    }
}

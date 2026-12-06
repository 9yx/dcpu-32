use dcpu32::board::{Board, HGC_POINTER_MANAGED, HGC_POINTER_WARP, HGC_REGS, HGC_VRAM, KEYBOARD_DATA};
use dcpu32::cpu::RunState;
use dcpu32::hgc::{Intensity, FIRST_PORT};
use dcpu32::ports::{Bus, BusError, Mode, Width};
use dcpu32::runtime::Machine;

const IRQ_RAW: u32 = 0xffff_0008;
const IRQ_MASK: u32 = 0xffff_000c;
const IRQ_ACK: u32 = 0xffff_0014;
const GRAPHICS: [u8; 12] = [0x35, 0x2d, 0x2e, 7, 0x5b, 2, 0x57, 0x57, 2, 3, 0, 0];
const TEXT: [u8; 12] = [
    0x61, 0x50, 0x52, 0x0f, 0x19, 6, 0x19, 0x19, 2, 0x0d, 0x0b, 0x0c,
];

fn port_address(port: u16) -> u32 {
    HGC_REGS + u32::from(port - FIRST_PORT) * 4
}

fn read(board: &mut Board, port: u16) -> u8 {
    board
        .read(port_address(port), Width::Word, Mode::Kernel)
        .unwrap() as u8
}

fn write(board: &mut Board, port: u16, value: u8) {
    board
        .write(
            port_address(port),
            Width::Word,
            u32::from(value),
            Mode::Kernel,
        )
        .unwrap();
}

fn crtc(board: &mut Board, register: u8, value: u8) {
    write(board, 0x3b4, register);
    write(board, 0x3b5, value);
}

fn setup(board: &mut Board, registers: &[u8], mode: u8) {
    for (register, &value) in registers.iter().enumerate() {
        crtc(board, register as u8, value);
    }
    write(board, 0x3b8, mode);
}

#[test]
fn keyboard_mailbox_keeps_order_and_asserts_a_level_irq() {
    let mut board = Board::new(16 << 20, &[]).unwrap();
    assert!(!board.receive_key(b'A', 0x1e, 1));
    board.attach_hgc();
    board.write(IRQ_MASK, Width::Word, 16, Mode::Kernel).unwrap();
    assert!(board.receive_key(b'A', 0x1e, 1));
    for _ in 1..30 {
        assert!(board.receive_key(b'A', 0x9e, 0));
    }
    assert!(!board.receive_key(b'B', 0x30, 0));
    assert!(board.receive_pointer(1, 0, 0, 0));
    assert!(board.receive_pointer(2, 0, 0, 0));
    assert!(!board.receive_pointer(2, 0, 1, 1));
    assert_eq!(board.pending(), 16);
    board.write(IRQ_ACK, Width::Word, 16, Mode::Kernel).unwrap();
    assert_eq!(board.pending(), 16);
    assert_eq!(board.read(KEYBOARD_DATA, Width::Word, Mode::User), Ok(0x0001_1e41));
    for _ in 1..30 {
        assert_eq!(board.read(KEYBOARD_DATA, Width::Word, Mode::User), Ok(0x0000_9e41));
    }
    assert_eq!(board.pending(), 16);
    assert_eq!(board.read(KEYBOARD_DATA, Width::Word, Mode::User), Ok(0x8000_0002));
    assert_eq!(board.pending(), 0);
    assert_eq!(board.read(KEYBOARD_DATA, Width::Word, Mode::User), Ok(0));
    assert!(board.receive_pointer(1, 0, 0, 0));
    assert!(board.receive_pointer(2, 0, 0, 0));
    assert!(board.receive_key(b'A', 0x1e, 0));
    assert!(board.receive_pointer(3, 0, 0, 0));
    assert!(board.receive_pointer(3, 0, 1, 1));
    for word in [0x8000_0002, 0x0000_1e41, 0x8000_0003, 0x8048_0003] {
        assert_eq!(board.read(KEYBOARD_DATA, Width::Word, Mode::User), Ok(word));
    }
    assert_eq!(board.pending(), 0);
}

#[test]
fn pointer_warps_publish_the_latest_valid_position_without_asserting_input_irq() {
    let mut board = Board::new(16 << 20, &[]).unwrap();
    assert_eq!(board.write(HGC_POINTER_WARP, Width::Word, 0, Mode::User), Err(BusError));
    board.attach_hgc();
    board.write(IRQ_MASK, Width::Word, 16, Mode::Kernel).unwrap();
    board.write(HGC_POINTER_WARP, Width::Word, 16, Mode::User).unwrap();
    board.write(HGC_POINTER_WARP, Width::Word, 719 | (347 << 16), Mode::User).unwrap();
    assert_eq!(board.write(HGC_POINTER_WARP, Width::Word, 720, Mode::User), Err(BusError));
    assert_eq!(board.pending(), 0);
    assert_eq!(board.take_pointer_warp(), Some((719, 347)));
    assert_eq!(board.take_pointer_warp(), None);
}

#[test]
fn pm_pointer_management_is_a_separate_graphics_register() {
    let mut board = Board::new(16 << 20, &[]).unwrap();
    assert_eq!(board.write(HGC_POINTER_MANAGED, Width::Word, 1, Mode::User), Err(BusError));
    board.attach_hgc();
    assert!(!board.pointer_managed());
    assert_eq!(board.write(HGC_POINTER_MANAGED, Width::Byte, 1, Mode::User), Err(BusError));
    assert_eq!(board.write(HGC_POINTER_MANAGED, Width::Word, 2, Mode::User), Err(BusError));
    board.write(HGC_POINTER_MANAGED, Width::Word, 1, Mode::User).unwrap();
    assert!(board.pointer_managed());
    assert_eq!(board.pending(), 0);
    assert_eq!(board.take_pointer_warp(), None);
    board.write(HGC_POINTER_MANAGED, Width::Word, 0, Mode::User).unwrap();
    assert!(!board.pointer_managed());
}

#[test]
fn graphics_pages_banks_and_board_access() {
    let mut board = Board::new(16 << 20, &[]).unwrap();
    assert_eq!(
        board.read(HGC_VRAM, Width::Byte, Mode::Kernel),
        Err(BusError)
    );
    assert_eq!(
        board.read(port_address(0x3ba), Width::Word, Mode::Kernel),
        Err(BusError)
    );
    assert_eq!(
        board.write(IRQ_MASK, Width::Word, 8, Mode::Kernel),
        Err(BusError)
    );
    board.attach_hgc();

    setup(&mut board, &TEXT, 0x8a);
    assert_eq!(board.hgc().unwrap().frame().height, 350);
    board
        .write(HGC_VRAM + 0xffc, Width::Word, 0x7856_3412, Mode::User)
        .unwrap();
    assert_eq!(
        board.read(HGC_VRAM + 0x1ffc, Width::Word, Mode::User),
        Ok(0x7856_3412)
    );
    assert_eq!(
        board.write(HGC_VRAM + 0x7fff, Width::Half, 0xffff, Mode::Kernel),
        Err(BusError)
    );
    assert_eq!(
        board.read(HGC_VRAM + 0x8000, Width::Byte, Mode::Kernel),
        Err(BusError)
    );
    assert_eq!(board.ram_word(HGC_VRAM), None);
    assert_eq!(board.ram_word(HGC_REGS), None);

    write(&mut board, 0x3bf, 1);
    setup(&mut board, &GRAPHICS, 0x8a);
    assert_eq!(
        board.read(HGC_VRAM + 0x1ffc, Width::Word, Mode::Kernel),
        Ok(0)
    );
    for (bank, byte) in [0x80, 0x40, 0x20, 0x10].into_iter().enumerate() {
        board
            .write(
                HGC_VRAM + bank as u32 * 0x2000,
                Width::Byte,
                byte,
                Mode::Kernel,
            )
            .unwrap();
    }
    board
        .write(HGC_VRAM + 0x55f1, Width::Byte, 8, Mode::Kernel)
        .unwrap();

    let frame = board.hgc().unwrap().frame();
    assert_eq!((frame.width, frame.height), (720, 348));
    for y in 0..4 {
        assert_eq!(frame.pixels[y * 720 + y], Intensity::Normal);
        assert_eq!(frame.pixels[y * 720 + (y + 1) % 4], Intensity::Off);
    }
    assert_eq!(frame.pixels[250 * 720 + 300], Intensity::Normal);
    assert_eq!(frame.pixels[250 * 720 + 299], Intensity::Off);

    write(&mut board, 0x3bf, 3);
    board
        .write(HGC_VRAM + 0x8000, Width::Half, 0x8000, Mode::Kernel)
        .unwrap();
    assert_eq!(
        board.read(HGC_VRAM + 0x8001, Width::Byte, Mode::Kernel),
        Ok(0x80)
    );
    write(&mut board, 0x3b8, 0x8a);
    assert_eq!(
        &board.hgc().unwrap().frame().pixels[..9],
        &[
            Intensity::Off,
            Intensity::Off,
            Intensity::Off,
            Intensity::Off,
            Intensity::Off,
            Intensity::Off,
            Intensity::Off,
            Intensity::Off,
            Intensity::Normal,
        ]
    );
    write(&mut board, 0x3bf, 1);
    assert_eq!(
        board.read(HGC_VRAM + 0x8000, Width::Byte, Mode::Kernel),
        Err(BusError)
    );
    assert_eq!(board.hgc().unwrap().frame().pixels[8], Intensity::Normal);
    write(&mut board, 0x3b8, 0x02);
    assert!(board
        .hgc()
        .unwrap()
        .frame()
        .pixels
        .iter()
        .all(|p| *p == Intensity::Off));
}

#[test]
fn calibrated_status_and_light_pen_follow_explicit_ticks() {
    let mut board = Board::new(16 << 20, &[]).unwrap();
    board.attach_hgc();
    write(&mut board, 0x3bf, 1);
    setup(&mut board, &GRAPHICS, 0x0a);
    board
        .write(HGC_VRAM, Width::Byte, 0x80, Mode::Kernel)
        .unwrap();
    assert_eq!(read(&mut board, 0x3ba), 0x88);
    for _ in 0..3 {
        assert_eq!(read(&mut board, 0x3ba), 0x88);
    }
    board.tick(46);
    assert_eq!(read(&mut board, 0x3ba), 0x81);
    write(&mut board, 0x3b9, 0);
    assert_eq!(read(&mut board, 0x3ba), 0x83);
    write(&mut board, 0x3b0, 17);
    assert_eq!(read(&mut board, 0x3b7), 46);
    assert_eq!(
        board.write(port_address(0x3bb), Width::Byte, 0, Mode::Kernel),
        Err(BusError)
    );
    assert_eq!(
        board.write(port_address(0x3bb), Width::Word, 256, Mode::Kernel),
        Err(BusError)
    );
    assert_eq!(read(&mut board, 0x3ba), 0x83);
    write(&mut board, 0x3bb, 0);
    board.tick(348 * 54 - 46);
    assert_eq!(read(&mut board, 0x3ba), 0);
    board.tick(16 * 54);
    assert_eq!(read(&mut board, 0x3ba), 0x80);
    board.tick(6 * 54);
    assert_eq!(read(&mut board, 0x3ba), 0x88);
}

#[test]
fn text_attributes_cursor_scroll_and_blink() {
    let mut board = Board::new(16 << 20, &[]).unwrap();
    board.attach_hgc();
    setup(&mut board, &TEXT, 0x28);
    crtc(&mut board, 10, 0x20);
    for (cell, value) in [0x0fc4, 0x0120, 0x7020, 0x8720, 0x0741, 0x87db]
        .into_iter()
        .enumerate()
    {
        board
            .write(HGC_VRAM + cell as u32 * 2, Width::Half, value, Mode::Kernel)
            .unwrap();
    }
    let frame = board.hgc().unwrap().frame();
    assert_eq!((frame.width, frame.height), (720, 350));
    assert!((0..14).any(|row| frame.pixels[row * 720 + 8] == Intensity::Bright));
    assert!(frame.pixels[12 * 720 + 9..12 * 720 + 18]
        .iter()
        .all(|p| *p == Intensity::Normal));
    assert_eq!(frame.pixels[18], Intensity::Normal);
    assert_eq!(frame.pixels[27], Intensity::Off);
    assert_eq!(frame.pixels[45], Intensity::Normal);

    board.tick(326_340); // 16 fields of 98 × 370 × 9/16 µs
    assert_eq!(board.hgc().unwrap().frame().pixels[45], Intensity::Off);
    crtc(&mut board, 10, 11);
    crtc(&mut board, 11, 12);
    crtc(&mut board, 15, 3);
    assert_eq!(read(&mut board, 0x3b5), 3);
    assert_eq!(
        board.hgc().unwrap().frame().pixels[11 * 720 + 27],
        Intensity::Normal
    );

    crtc(&mut board, 13, 2);
    assert_eq!(board.hgc().unwrap().frame().pixels[0], Intensity::Off);
    board.tick(20_397);
    assert_eq!(board.hgc().unwrap().frame().pixels[0], Intensity::Normal);
}

#[test]
fn parallel_data_strobe_acknowledgement_and_irq() {
    let mut board = Board::new(16 << 20, &[]).unwrap();
    board.attach_hgc();
    board.write(IRQ_MASK, Width::Word, 8, Mode::Kernel).unwrap();
    write(&mut board, 0x3bc, b'H');
    assert_eq!(read(&mut board, 0x3bc), b'H');
    write(&mut board, 0x3be, 0x1c);
    assert_eq!(read(&mut board, 0x3bd), 0xd8);
    write(&mut board, 0x3be, 0x1d);
    write(&mut board, 0x3be, 0x1d);
    assert_eq!(read(&mut board, 0x3bd), 0x58);
    assert_eq!(board.hgc_mut().unwrap().take_printed(), b"H");
    board.tick(5);
    assert_eq!(read(&mut board, 0x3bd), 0x98);
    assert_eq!(board.pending(), 0);
    board.tick(5);
    assert_eq!(read(&mut board, 0x3bd), 0xd8);
    assert_eq!(board.read(IRQ_RAW, Width::Word, Mode::Kernel), Ok(8));
    assert_eq!(board.pending(), 8);
    board.write(IRQ_ACK, Width::Word, 8, Mode::Kernel).unwrap();
    assert_eq!(board.pending(), 0);
    board.tick(u64::MAX);
    assert_eq!(board.pending(), 0);
}

#[test]
fn guest_example_programs_the_card_through_mmio() {
    let image = dcpu32::assembler::assemble(include_str!("../examples/hgc.s")).unwrap();
    let mut board = Board::new(16 << 20, &image).unwrap();
    board.attach_hgc();
    let mut machine = Machine::new(board, true);
    machine.run(10_000);
    assert_eq!(machine.cpu.state.run, RunState::Halted);
    let frame = machine.bus.hgc().unwrap().frame();
    assert_eq!((frame.width, frame.height), (720, 348));
    assert!(frame.pixels[..720].iter().all(|p| *p == Intensity::Normal));
    assert_eq!(frame.pixels[5 * 720 + 18], Intensity::Normal);
    assert_eq!(frame.pixels[5 * 720 + 19], Intensity::Off);
    assert!(frame
        .pixels
        .chunks_exact(720)
        .all(|line| { line[0] == Intensity::Normal && line[719] == Intensity::Normal }));
    assert!(frame.pixels[347 * 720..]
        .iter()
        .all(|p| *p == Intensity::Normal));
}

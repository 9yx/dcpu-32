//! Run with make -C os user-window-check.
use dcpu32_adapters::{
    board::{Board, FileDisk},
    hgc::Intensity,
};
use dcpu32_application::runtime::Machine;

#[test]
#[ignore = "requires the guest image from make user-window-check"]
fn console_event_closes_the_window_and_user_repaints_hercules() {
    let image = std::env::var_os("DCPU32_USER_WINDOW_IMAGE").unwrap();
    let archive = std::env::var_os("DCPU32_GRAPHICS_ARCHIVE").unwrap();
    let ram = std::env::var("DCPU32_GRAPHICS_RAM_MIB")
        .unwrap()
        .parse::<usize>()
        .unwrap();
    let mut board = Board::new(ram << 20, &std::fs::read(image).unwrap()).unwrap();
    board.attach_hgc();
    board
        .attach_disk(Box::new(FileDisk::open(archive, true).unwrap()))
        .unwrap();
    let mut machine = Machine::new(board, true);
    let mut steps = 0;
    let mut frames = 0;
    let mut loaded_resource = false;
    let mut wait_blink = false;
    let mut dispatched_accelerator = false;
    let mut menu_initializations = 0;
    let mut system_menu_initialized = false;
    let mut system_menu_closed = false;
    let mut edit_text_verified = false;
    let mut button_verified = false;
    let mut directory_loads = 0;
    let mut scrollbar_requests = 0;
    let mut listbox_scrolls = 0;
    let mut listbox_drags = 0;
    let mut dialog_navigations = 0;
    let mut dialog_initialized = false;
    let mut dialog_button_verified = false;
    let mut modal_initialized = false;
    let mut modal_result_verified = false;
    let mut output = Vec::new();
    let mut consumed = 0;
    // Initial desktop, visible and hidden caret, open and canceled menu,
    // closed panel, edit focus, text and blur, checkbox, dialogs and system menu.
    while steps < 960_000_000 {
        let (count, _) = machine.run(256);
        steps += count;
        output.extend(machine.bus.take_output());
        while let Some(end) = output[consumed..].iter().position(|&byte| byte == b'\n') {
            let line = &output[consumed..consumed + end];
            consumed += end + 1;
            if line == b"USER exited" {
                assert!(loaded_resource);
                assert!(dispatched_accelerator);
                assert!(system_menu_closed);
                assert!(edit_text_verified);
                assert!(button_verified);
                assert!(dialog_button_verified);
                assert!(modal_result_verified);
                assert_eq!(directory_loads, 2);
                assert_eq!(scrollbar_requests, 2);
                assert_eq!(listbox_scrolls, 2);
                assert_eq!(listbox_drags, 2);
                assert_eq!(dialog_navigations, 2);
                assert_eq!(frames, 16);
                return;
            }
            if line == b"USER string resource verified" {
                loaded_resource = true;
            }
            if line == b"USER accelerator command verified" {
                assert_eq!(frames, 5);
                assert_eq!(menu_initializations, 2);
                dispatched_accelerator = true;
            }
            if line == b"USER popup initialization verified" {
                assert!(matches!(frames, 3 | 5));
                menu_initializations += 1;
            }
            if line == b"USER system popup initialization verified" {
                assert_eq!(frames, 15);
                system_menu_initialized = true;
            }
            if line == b"USER system menu close verified" {
                assert!(system_menu_initialized);
                assert_eq!(frames, 16);
                system_menu_closed = true;
            }
            if line == b"USER edit text verified" {
                assert_eq!(frames, 7);
                edit_text_verified = true;
            }
            if line == b"USER button checked verified" {
                assert_eq!(frames, 9);
                button_verified = true;
            }
            if line == b"USER dialog initialized verified" {
                assert_eq!(frames, 10);
                dialog_initialized = true;
            }
            if line == b"USER directory via POSIX 9P verified" {
                directory_loads += 1;
            }
            if line == b"USER scrollbar notification verified" {
                scrollbar_requests += 1;
            }
            if line == b"USER listbox scroll verified" {
                listbox_scrolls += 1;
            }
            if line == b"USER listbox drag verified" {
                listbox_drags += 1;
            }
            if line == b"USER dialog navigation verified" {
                dialog_navigations += 1;
            }
            if line == b"USER dialog button verified" {
                assert!(dialog_initialized);
                assert_eq!(frames, 12);
                dialog_button_verified = true;
            }
            if line == b"USER modal initialized verified" {
                assert_eq!(frames, 13);
                modal_initialized = true;
            }
            if line == b"USER modal result verified" {
                assert!(modal_initialized);
                assert_eq!(frames, 14);
                modal_result_verified = true;
            }
            if line != b"USER frame published" {
                continue;
            }
            frames += 1;
            let hgc = machine.bus.hgc().unwrap();
            assert!(hgc.video_enabled());
            let frame = hgc.frame();
            assert_eq!((frame.width, frame.height), (720, 348));
            let pixel = |x, y| frame.pixels[y * 720 + x];
            assert_eq!(pixel(5usize, 5usize), Intensity::Off);
            assert_eq!(pixel(150, 60), Intensity::Normal);
            if frames < 16 {
                assert_eq!(pixel(70, 90), Intensity::Off);
                assert_eq!(pixel(80, 96), Intensity::Normal);
                assert_eq!(pixel(62, 139), Intensity::Off);
                assert_eq!(pixel(61, 139), Intensity::Normal);
            }
            match frames {
                1 | 3 | 5 => {
                    assert_eq!(pixel(201, 103), Intensity::Off);
                    assert_eq!(pixel(209, 103), Intensity::Normal);
                    assert_eq!(pixel(220, 130), Intensity::Off);
                    assert_eq!(pixel(500, 103), Intensity::Normal);
                    assert!(!wait_blink);
                    machine.bus.receive(match frames {
                        1 => b't',
                        3 => b'p',
                        _ => b'c',
                    });
                }
                2 => {
                    assert_eq!(pixel(220, 130), Intensity::Normal);
                    assert_eq!(pixel(222, 130), Intensity::Off);
                    wait_blink = true;
                }
                4 => {
                    assert_eq!(menu_initializations, 1);
                    assert_eq!(pixel(220, 130), Intensity::Normal);
                    assert_eq!(pixel(330, 130), Intensity::Off);
                    machine.bus.receive(0x1b);
                }
                6 => {
                    assert_eq!(pixel(220, 130), Intensity::Normal);
                    assert_eq!(pixel(500, 103), Intensity::Off);
                    machine.bus.receive(b'e');
                }
                7 => {
                    assert_eq!(pixel(62, 160), Intensity::Off);
                    assert_eq!(pixel(70, 160), Intensity::Normal);
                    machine.bus.receive(b'X');
                }
                8 => {
                    assert!(edit_text_verified);
                    assert_eq!(pixel(62, 160), Intensity::Normal);
                    assert_eq!(pixel(62, 162), Intensity::Off);
                    assert_eq!(pixel(70, 160), Intensity::Off);
                    machine.bus.receive(0x1b);
                }
                9 => {
                    assert_eq!(pixel(62, 162), Intensity::Off);
                    assert_eq!(pixel(70, 160), Intensity::Normal);
                    assert_eq!(pixel(64, 193), Intensity::Normal);
                    machine.bus.receive(b'b');
                }
                10 => {
                    assert!(button_verified);
                    assert_eq!(pixel(64, 193), Intensity::Off);
                    machine.bus.receive(b'd');
                }
                11 => {
                    assert!(dialog_initialized);
                    assert_eq!(pixel(614, 44), Intensity::Normal);
                    assert_eq!(pixel(615, 44), Intensity::Off);
                    assert_eq!(pixel(616, 64), Intensity::Off);
                    assert_eq!(pixel(615, 120), Intensity::Off);
                    assert_eq!(pixel(615, 134), Intensity::Normal);
                    assert_eq!(pixel(690, 141), Intensity::Off);
                    assert_eq!(pixel(690, 142), Intensity::Normal);
                    assert_eq!(pixel(702, 146), Intensity::Off);
                    assert_eq!(pixel(702, 147), Intensity::Normal);
                    machine.bus.receive(b'\t');
                }
                12 => {
                    assert_eq!(pixel(616, 64), Intensity::Normal);
                    machine.bus.receive(b' ');
                }
                13 => {
                    assert!(dialog_button_verified);
                    assert_eq!(pixel(614, 44), Intensity::Off);
                    machine.bus.receive(b'm');
                }
                14 => {
                    assert!(modal_initialized);
                    assert_eq!(pixel(614, 44), Intensity::Normal);
                    assert_eq!(pixel(616, 64), Intensity::Off);
                    assert_eq!(pixel(615, 120), Intensity::Off);
                    assert_eq!(pixel(615, 134), Intensity::Normal);
                    assert_eq!(pixel(690, 141), Intensity::Off);
                    assert_eq!(pixel(690, 142), Intensity::Normal);
                    machine.bus.receive(b'\r');
                }
                15 => {
                    assert!(modal_result_verified);
                    assert_eq!(pixel(614, 44), Intensity::Off);
                    machine.bus.receive(b's');
                }
                16 => {
                    assert!(system_menu_initialized);
                    assert_eq!(pixel(41, 51), Intensity::Normal);
                    assert_eq!(pixel(42, 31), Intensity::Off);
                    assert_eq!(pixel(45, 37), Intensity::Normal);
                    machine.bus.receive(b'x');
                }
                _ => panic!("unexpected extra frame"),
            }
        }
        if count == 0 {
            if wait_blink {
                // The guest blocked in poll with a caret deadline and no input.
                wait_blink = false;
                machine.bus.tick(500_000);
            } else {
                break;
            }
        }
    }
    panic!(
        "guest did not finish after {steps} steps: {}",
        String::from_utf8_lossy(&output)
    );
}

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
    let initial_clock_millis = 0x8000_0040_u32;
    board.tick(u64::from(initial_clock_millis) * 1_000);
    board.attach_hgc();
    board
        .attach_disk(Box::new(FileDisk::open(archive, true).unwrap()))
        .unwrap();
    let mut machine = Machine::new(board, true);
    let mut steps = 0;
    let mut frames = 0;
    let mut loaded_resource = false;
    let mut registered_messages_verified = false;
    let mut clipboard_formats_verified = false;
    let mut clipboard_data_verified = false;
    let mut clipboard_bitmap_verified = false;
    let mut clipboard_rendering_verified = false;
    let mut clipboard_window_lifecycle_verified = false;
    let mut clipboard_exec_lifecycle_verified = false;
    let mut posted_session_messages_verified = false;
    let mut sent_session_messages_verified = false;
    let mut clipboard_viewers_verified = false;
    let mut posted_session_clock_pending = false;
    let mut posted_session_clock_advances = 0;
    let mut custom_dialog_text_verified = false;
    let mut boot_clock_verified = false;
    let mut system_metrics_verified = false;
    let mut window_rect_verified = false;
    let mut window_frame_verified = false;
    let mut window_flash_verified = false;
    let mut window_move_verified = false;
    let mut window_size_verified = false;
    let mut standard_scrollbars_verified = false;
    let mut non_client_mouse_verified = false;
    let mut key_state_verified = false;
    let mut timers_verified = false;
    let mut timer_clock_advanced = false;
    let mut system_colors_verified = false;
    let mut control_brush_verified = false;
    let mut rect_drawing_verified = false;
    let mut class_dc_verified = false;
    let mut class_cursor_verified = false;
    let mut class_background_verified = false;
    let mut paint_caret_verified = false;
    let mut retired_paint_verified = false;
    let mut window_queries_verified = false;
    let mut properties_verified = false;
    let mut metadata_verified = false;
    let mut iconic_window_verified = false;
    let mut double_click_verified = false;
    let mut show_window_modes_verified = false;
    let mut zoom_peer_notifications = 0;
    let mut column_tiling_verified = false;
    let mut tiled_divider_verified = false;
    let mut tiled_move_verified = false;
    let mut icon_move_verified = false;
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
    let mut group_boxes = 0;
    let mut custom_button_paints = 0;
    let mut custom_button_disables = 0;
    let mut dialog_initialized = false;
    let mut dialog_button_verified = false;
    let mut dialog_integers_verified = 0;
    let mut modal_initialized = false;
    let mut modal_result_verified = false;
    let mut message_box_verified = false;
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
                assert!(registered_messages_verified);
                assert!(clipboard_formats_verified);
                assert!(clipboard_data_verified);
                assert!(clipboard_bitmap_verified);
                assert!(clipboard_rendering_verified);
                assert!(clipboard_window_lifecycle_verified);
                assert!(clipboard_exec_lifecycle_verified);
                assert!(posted_session_messages_verified);
                assert!(sent_session_messages_verified);
                assert!(clipboard_viewers_verified);
                assert!(loaded_resource);
                assert!(custom_dialog_text_verified);
                assert!(boot_clock_verified);
                assert!(system_metrics_verified);
                assert!(window_rect_verified);
                assert!(window_frame_verified);
                assert!(window_flash_verified);
                assert!(window_move_verified);
                assert!(window_size_verified);
                assert!(standard_scrollbars_verified);
                assert!(non_client_mouse_verified);
                assert!(key_state_verified);
                assert!(timers_verified);
                assert!(system_colors_verified);
                assert!(control_brush_verified);
                assert!(rect_drawing_verified);
                assert!(class_dc_verified);
                assert!(class_cursor_verified);
                assert!(class_background_verified);
                assert!(paint_caret_verified);
                assert!(retired_paint_verified);
                assert!(window_queries_verified);
                assert!(properties_verified);
                assert!(metadata_verified);
                assert!(iconic_window_verified);
                assert!(double_click_verified);
                assert!(show_window_modes_verified);
                assert!(column_tiling_verified);
                assert!(tiled_divider_verified);
                assert!(tiled_move_verified);
                assert!(icon_move_verified);
                assert!(dispatched_accelerator);
                assert!(system_menu_closed);
                assert!(edit_text_verified);
                assert!(button_verified);
                assert!(dialog_button_verified);
                assert_eq!(dialog_integers_verified, 2);
                assert!(modal_result_verified);
                assert!(message_box_verified);
                assert_eq!(directory_loads, 2);
                assert_eq!(scrollbar_requests, 2);
                assert_eq!(listbox_scrolls, 2);
                assert_eq!(listbox_drags, 2);
                assert_eq!(dialog_navigations, 2);
                assert_eq!(group_boxes, 2);
                assert!(custom_button_paints >= 2);
                assert_eq!(custom_button_disables, custom_button_paints);
                assert_eq!(frames, 21);
                return;
            }
            if line == b"USER registered messages verified" {
                assert_eq!(frames, 0);
                registered_messages_verified = true;
            }
            if line == b"USER clipboard formats verified" {
                assert_eq!(frames, 0);
                assert!(registered_messages_verified);
                clipboard_formats_verified = true;
            }
            if line == b"USER clipboard data verified" {
                assert_eq!(frames, 0);
                assert!(clipboard_formats_verified);
                clipboard_data_verified = true;
            }
            if line == b"USER clipboard bitmap verified" {
                assert_eq!(frames, 0);
                assert!(clipboard_data_verified);
                clipboard_bitmap_verified = true;
            }
            if line == b"USER clipboard rendering verified" {
                assert_eq!(frames, 0);
                assert!(clipboard_bitmap_verified);
                clipboard_rendering_verified = true;
            }
            if line == b"USER clipboard window lifecycle verified" {
                assert_eq!(frames, 0);
                assert!(clipboard_rendering_verified);
                clipboard_window_lifecycle_verified = true;
            }
            if line == b"USER clipboard exec lifecycle verified" {
                assert_eq!(frames, 0);
                assert!(clipboard_window_lifecycle_verified);
                clipboard_exec_lifecycle_verified = true;
            }
            if line == b"USER posted session messages verified" {
                assert_eq!(frames, 0);
                assert!(clipboard_exec_lifecycle_verified);
                assert!(!posted_session_clock_pending);
                assert_eq!(posted_session_clock_advances, 2);
                posted_session_messages_verified = true;
            }
            if line == b"USER session reader waiting" || line == b"USER session messages queued" {
                assert!(!posted_session_clock_pending);
                posted_session_clock_pending = true;
            }
            if line == b"USER sent session messages verified" {
                assert_eq!(frames, 0);
                assert!(posted_session_messages_verified);
                sent_session_messages_verified = true;
            }
            if line == b"USER clipboard viewers verified" {
                assert_eq!(frames, 0);
                assert!(posted_session_messages_verified);
                clipboard_viewers_verified = true;
            }
            if line == b"USER string resource verified" {
                loaded_resource = true;
            }
            if line == b"USER custom dialog text verified" {
                assert_eq!(frames, 0);
                custom_dialog_text_verified = true;
            }
            if let Some(sample) = line.strip_prefix(b"USER boot clock ") {
                let sample: u32 = std::str::from_utf8(sample).unwrap().parse().unwrap();
                assert!(sample >= initial_clock_millis);
                assert_eq!(frames, 0);
                boot_clock_verified = true;
            }
            if line == b"USER system metrics verified" {
                assert_eq!(frames, 0);
                system_metrics_verified = true;
            }
            if line == b"USER window rectangle verified" {
                assert_eq!(frames, 0);
                window_rect_verified = true;
            }
            if line == b"USER window frame verified" {
                assert_eq!(frames, 0);
                window_frame_verified = true;
            }
            if line == b"USER window flash verified" {
                assert_eq!(frames, 0);
                assert!(window_frame_verified);
                window_flash_verified = true;
            }
            if line == b"USER window move verified" {
                assert_eq!(frames, 0);
                window_move_verified = true;
            }
            if line == b"USER window size verified" {
                assert_eq!(frames, 0);
                window_size_verified = true;
            }
            if line == b"USER standard scroll bars verified" {
                assert_eq!(frames, 0);
                standard_scrollbars_verified = true;
            }
            if line == b"USER non-client mouse verified" {
                assert_eq!(frames, 0);
                non_client_mouse_verified = true;
            }
            if line == b"USER key state verified" {
                assert_eq!(frames, 0);
                key_state_verified = true;
            }
            if line == b"USER timers verified" {
                assert_eq!(frames, 0);
                assert!(timer_clock_advanced);
                timers_verified = true;
            }
            if line == b"USER system colors verified" {
                assert_eq!(frames, 0);
                system_colors_verified = true;
            }
            if line == b"USER control brush verified" {
                assert_eq!(frames, 0);
                control_brush_verified = true;
            }
            if line == b"USER rectangle drawing verified" {
                assert_eq!(frames, 0);
                rect_drawing_verified = true;
            }
            if line == b"USER class DC handover verified" {
                assert_eq!(frames, 0);
                class_dc_verified = true;
            }
            if line == b"USER class cursor verified" {
                assert_eq!(frames, 0);
                class_cursor_verified = true;
            }
            if line == b"USER class background verified" {
                assert_eq!(frames, 0);
                class_background_verified = true;
            }
            if line == b"USER paint caret verified" {
                assert_eq!(frames, 0);
                paint_caret_verified = true;
            }
            if line == b"USER retired paint verified" {
                assert_eq!(frames, 0);
                retired_paint_verified = true;
            }
            if line == b"USER window queries verified" {
                assert_eq!(frames, 0);
                window_queries_verified = true;
            }
            if line == b"USER window properties verified" {
                assert_eq!(frames, 0);
                properties_verified = true;
            }
            if line == b"USER window metadata verified" {
                assert_eq!(frames, 0);
                metadata_verified = true;
            }
            if line == b"USER iconic window verified" {
                assert_eq!(frames, 0);
                iconic_window_verified = true;
            }
            if line == b"USER double click reopened the icon" {
                assert_eq!(frames, 0);
                double_click_verified = true;
            }
            if line == b"USER zoom peer hidden" {
                assert_eq!(frames, 0);
                assert_eq!(zoom_peer_notifications, 0);
                zoom_peer_notifications = 1;
            }
            if line == b"USER zoom peer shown" {
                assert_eq!(frames, 0);
                assert_eq!(zoom_peer_notifications, 1);
                zoom_peer_notifications = 2;
            }
            if line == b"USER show window modes verified" {
                assert_eq!(frames, 0);
                assert_eq!(zoom_peer_notifications, 2);
                show_window_modes_verified = true;
            }
            if line == b"USER column tiling verified" {
                assert_eq!(frames, 0);
                column_tiling_verified = true;
            }
            if line == b"USER tiled divider verified" {
                assert_eq!(frames, 0);
                tiled_divider_verified = true;
            }
            if line == b"USER tiled move verified" {
                assert_eq!(frames, 0);
                tiled_move_verified = true;
            }
            if line == b"USER icon move verified" {
                assert_eq!(frames, 0);
                icon_move_verified = true;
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
                assert_eq!(frames, 20);
                system_menu_initialized = true;
            }
            if line == b"USER system menu close verified" {
                assert!(system_menu_initialized);
                assert_eq!(frames, 21);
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
            if line == b"USER dialog integers verified" {
                assert!(matches!(frames, 10 | 13));
                dialog_integers_verified += 1;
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
            if line == b"USER group box verified" {
                group_boxes += 1;
            }
            if line == b"USER custom button paint requested" {
                custom_button_paints += 1;
            }
            if line == b"USER custom button disabled paint requested" {
                custom_button_disables += 1;
                assert_eq!(custom_button_disables, custom_button_paints);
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
            if line == b"USER message box returned No" {
                assert_eq!(frames, 16);
                message_box_verified = true;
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
            if frames == 1 {
                assert_eq!(pixel(24, 309), Intensity::Off);
                assert_eq!(pixel(32, 309), Intensity::Normal);
                assert_eq!(pixel(24, 317), Intensity::Normal);
                assert_eq!(pixel(32, 317), Intensity::Off);
                assert_eq!(pixel(68, 310), Intensity::Normal);
                assert_eq!(pixel(69, 310), Intensity::Off);
                assert_eq!(pixel(70, 310), Intensity::Off);
                assert_eq!(pixel(71, 310), Intensity::Normal);
            }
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
                    assert_eq!(pixel(610, 188), Intensity::Off);
                    assert_eq!(pixel(612, 188), Intensity::Normal);
                    assert_eq!(pixel(658, 94), Intensity::Off);
                    assert_eq!(pixel(662, 96), Intensity::Normal);
                    assert_eq!(pixel(666, 97), Intensity::Off);
                    assert_eq!(pixel(678, 97), Intensity::Normal);
                    assert_eq!(pixel(690, 97), Intensity::Off);
                    assert_eq!(pixel(666, 108), Intensity::Normal);
                    assert_eq!(pixel(670, 108), Intensity::Off);
                    assert_eq!(pixel(666, 109), Intensity::Normal);
                    assert_eq!(pixel(670, 109), Intensity::Off);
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
                    assert_eq!(pixel(610, 188), Intensity::Off);
                    assert_eq!(pixel(612, 188), Intensity::Normal);
                    assert_eq!(pixel(658, 94), Intensity::Off);
                    assert_eq!(pixel(662, 96), Intensity::Normal);
                    assert_eq!(pixel(666, 97), Intensity::Off);
                    assert_eq!(pixel(690, 97), Intensity::Off);
                    assert_eq!(pixel(666, 108), Intensity::Normal);
                    assert_eq!(pixel(670, 108), Intensity::Off);
                    assert_eq!(pixel(666, 109), Intensity::Normal);
                    assert_eq!(pixel(670, 109), Intensity::Off);
                    machine.bus.receive(b'\r');
                }
                15 => {
                    assert!(modal_result_verified);
                    assert_eq!(pixel(614, 44), Intensity::Off);
                    machine.bus.receive(b'g');
                }
                16 => {
                    assert_eq!(pixel(120, 156), Intensity::Off);
                    assert_eq!(pixel(590, 156), Intensity::Normal);
                    machine.bus.receive(b'\r');
                }
                17 => {
                    assert!(message_box_verified);
                    assert_eq!(pixel(590, 156), Intensity::Off);
                    assert_eq!(pixel(461, 310), Intensity::Off);
                    machine.bus.receive(b'v');
                }
                18 => {
                    assert_eq!(pixel(460, 310), Intensity::Off);
                    assert_eq!(pixel(461, 310), Intensity::Normal);
                    assert_eq!(pixel(462, 310), Intensity::Off);
                    assert_eq!(pixel(463, 310), Intensity::Normal);
                    machine.bus.receive(b'w');
                }
                19 => {
                    assert_eq!(pixel(461, 310), Intensity::Off);
                    assert_eq!(pixel(501, 320), Intensity::Normal);
                    assert_eq!(pixel(503, 320), Intensity::Normal);
                    machine.bus.receive(b'v');
                }
                20 => {
                    assert_eq!(pixel(501, 320), Intensity::Off);
                    assert_eq!(pixel(503, 320), Intensity::Off);
                    machine.bus.receive(b's');
                }
                21 => {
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
            if boot_clock_verified && !timer_clock_advanced {
                // The guest blocked in poll with a timer deadline and no input.
                assert!(!timers_verified);
                timer_clock_advanced = true;
                machine.bus.tick(5_000);
            } else if posted_session_clock_pending {
                posted_session_clock_pending = false;
                posted_session_clock_advances += 1;
                machine.bus.tick(50_000);
            } else if wait_blink {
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

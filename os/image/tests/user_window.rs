//! Run with make -C os user-window-check.
use dcpu32_adapters::{
    board::{Board, FileDisk, SpeakerPlayback, SpeakerTone},
    hgc::Intensity,
};
use dcpu32_application::runtime::Machine;

#[test]
#[ignore = "requires the guest image from make user-system-menu-check"]
fn system_menu_bitmap_survives_posix_publication_and_repaint() {
    let image = std::env::var_os("DCPU32_USER_MENU_IMAGE").unwrap();
    let archive = std::env::var_os("DCPU32_GRAPHICS_ARCHIVE").unwrap();
    let ram: usize = std::env::var("DCPU32_GRAPHICS_RAM_MIB").unwrap().parse().unwrap();
    let mut board = Board::new(ram << 20, &std::fs::read(image).unwrap()).unwrap();
    board.attach_hgc();
    board.attach_disk(Box::new(FileDisk::open(archive, true).unwrap())).unwrap();
    let mut machine = Machine::new(board, true);
    let mut output = Vec::new();
    for _ in 0..1_000_000 {
        let (steps, _) = machine.run(256);
        output.extend(machine.bus.take_output());
        if output.split(|&byte| byte == b'\n').any(|line| line == b"USER large shared system menu verified") {
            return;
        }
        if steps == 0 {
            break;
        }
    }
    panic!("guest system menu check did not finish: {}", String::from_utf8_lossy(&output));
}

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
    let credits_check = std::env::var_os("DCPU32_USER_CREDITS").is_some();
    let mut desktop_before_credits = None;
    let mut credits_painted = false;
    let mut exit_windows_statuses = 0;
    let mut loaded_resource = false;
    let mut registered_messages_verified = false;
    let mut speaker_waiting = false;
    let mut speaker_verified = false;
    let mut clipboard_formats_verified = false;
    let mut clipboard_data_verified = false;
    let mut clipboard_bitmap_verified = false;
    let mut clipboard_metafile_verified = false;
    let mut clipboard_owner_display_verified = false;
    let mut clipboard_rendering_verified = false;
    let mut clipboard_window_lifecycle_verified = false;
    let mut clipboard_exec_lifecycle_verified = false;
    let mut posted_session_messages_verified = false;
    let mut session_focus_verified = false;
    let mut caret_timer_waiting = false;
    let mut caret_timer_clock_advanced = false;
    let mut hardware_keyboard_waiting = false;
    let mut hardware_overrun_phase = 0;
    let mut modifier_scans_waiting = false;
    let mut held_modifiers_waiting = false;
    let mut transferred_modifiers_waiting = false;
    let mut transparent_buttons_waiting = false;
    let mut hardware_capture_waiting = false;
    let mut swapped_pointer_action = None;
    let mut hardware_hit_test_x = None;
    let mut child_modal_keyboard_waiting = false;
    let mut child_modal_pointer_waiting = false;
    let mut child_layer_checks = 0;
    let mut foreign_window_layer_checks = 0;
    let mut foreign_child_pointer_waiting = false;
    let mut local_child_pointer_waiting = false;
    let mut local_child_pointer_decline_waiting = false;
    let mut child_modal_input_verified = false;
    let mut sent_session_messages_verified = false;
    let mut session_edit_verified = false;
    let mut session_edit_pixels_verified = false;
    let mut session_visibility_verified = false;
    let mut session_enabled_verified = false;
    let mut session_window_existence_verified = false;
    let mut session_popup_query_verified = false;
    let mut session_window_family_verified = false;
    let mut session_geometry_verified = false;
    let mut session_class_names_verified = false;
    let mut session_window_text_verified = false;
    let mut clipboard_viewers_verified = false;
    let mut posted_session_clock_pending = false;
    let mut posted_session_clock_advances = 0;
    let mut custom_dialog_text_verified = false;
    let mut builtin_lifecycle_verified = false;
    let mut boot_clock_verified = false;
    let mut system_metrics_verified = false;
    let mut window_rect_verified = false;
    let mut window_frame_verified = false;
    let mut window_flash_verified = false;
    let mut window_move_verified = false;
    let mut window_size_verified = false;
    let mut standard_scrollbars_verified = false;
    let mut scroll_repeat_clock_advanced = false;
    let mut edit_repeat_waiting = false;
    let mut edit_repeat_clock_advanced = false;
    let mut non_client_mouse_verified = false;
    let mut key_state_verified = false;
    let mut timers_verified = false;
    let mut caps_lock_restored = false;
    let mut timer_clock_advanced = false;
    let mut system_colors_verified = false;
    let mut control_brush_verified = false;
    let mut window_fill_verified = false;
    let mut update_regions_verified = false;
    let mut rect_drawing_verified = false;
    let mut gray_string_verified = false;
    let mut class_dc_verified = false;
    let mut class_cursor_verified = false;
    let mut class_background_verified = false;
    let mut update_erase_verified = false;
    let mut menu_item_state_verified = false;
    let mut bitmap_menu_verified = false;
    let mut popup_checkmark_verified = false;
    let mut paint_caret_verified = false;
    let mut retired_paint_verified = false;
    let mut window_queries_verified = false;
    let mut popup_visibility_verified = false;
    let mut owned_popup_visibility_verified = false;
    let mut zoom_popup_visibility_verified = false;
    let mut properties_verified = false;
    let mut metadata_verified = false;
    let mut non_client_veto_verified = false;
    let mut iconic_window_verified = false;
    let mut fullscreen_pixels_verified = false;
    let mut fullscreen_menu_opened = false;
    let mut icon_open_veto_verified = false;
    let mut double_click_verified = false;
    let mut show_window_modes_verified = false;
    let mut metadata_zoom_peer_notifications = 0;
    let mut zoom_peer_notifications = 0;
    let mut column_tiling_verified = false;
    let mut tiled_divider_verified = false;
    let mut tiled_move_verified = false;
    let mut icon_relayout_verified = false;
    let mut direct_tile_relayout_verified = false;
    let mut icon_move_verified = false;
    let mut wait_blink = false;
    let mut dispatched_accelerator = false;
    let mut dispatched_shift_accelerator = false;
    let mut accelerator_feedback = false;
    let mut menu_initializations = 0;
    let mut system_menu_initialized = false;
    let mut large_shared_system_menu_verified = false;
    let mut system_menu_closed = false;
    let mut edit_text_verified = false;
    let mut button_verified = false;
    let mut directory_loads = 0;
    let mut scrollbar_requests = 0;
    let mut listbox_scrolls = 0;
    let mut listbox_drags = 0;
    let mut listbox_repeat_waiting = false;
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
    let mut uart_break_seen = false;
    let mut uart_modem_states = vec![0];
    let mut uart_framing_verified = false;
    let mut uart_numeric_baud_verified = false;
    let mut uart_seven_bit_output = false;
    let mut observe_modem_outputs = false;
    let mut input_handshake_verified = false;
    let mut software_flow_verified = false;
    let mut flow_characters_verified = false;
    let mut observe_software_flow = false;
    let mut software_flow_bytes = Vec::new();
    let mut input_owner_released = false;
    let mut uart_modem_events_verified = false;
    let mut uart_rx_event_verified = false;
    let mut uart_incoming_break_verified = false;
    let mut uart_modem_wait_ticks = 0;
    let mut uart_cts_verified = false;
    let mut uart_modem_waits_verified = false;
    let mut uart_modem_restore = None;
    let mut uart_overrun_verified = false;
    let mut uart_combined_errors_verified = false;
    let mut uart_parity_verified = false;
    let mut printer_transmitting = false;
    let mut printer_verified = false;
    // Initial desktop, visible and hidden caret, open and canceled menu,
    // closed panel, edit focus, text and blur, checkbox, dialogs and system menu.
    // Include mixed child layer publication, parent teardown, and both ExitWindows probes.
    // The full scenario includes both ExitWindows probes after the last frame.
    while steps < 2_750_000_000 {
        if printer_transmitting {
            machine.bus.tick(10);
        }
        let (count, _) = machine.run(256);
        steps += count;
        uart_break_seen |= machine.bus.uart_break_asserted();
        let modem = machine.bus.uart_modem_outputs();
        if observe_modem_outputs && uart_modem_states.last() != Some(&modem) {
            uart_modem_states.push(modem);
        }
        for byte in machine.bus.take_output() {
            if observe_software_flow && matches!(byte, 0 | 0x11 | 0x13) {
                software_flow_bytes.push(byte);
            } else {
                output.push(byte);
            }
        }
        while let Some(end) = output[consumed..].iter().position(|&byte| byte == b'\n') {
            let line = &output[consumed..consumed + end];
            consumed += end + 1;
            if line == b"USER LPT1 reset pending" {
                let hgc = machine.bus.hgc_mut().unwrap();
                hgc.write_port(0x3bc, b'?');
                hgc.write_port(0x3be, 0x0c);
                hgc.write_port(0x3be, 0x0d);
                assert_eq!(hgc.read_port(0x3bd).unwrap() & 0x80, 0);
                assert_eq!(hgc.take_printed(), b"?");
            }
            if line == b"USER LPT1 ready" {
                let hgc = machine.bus.hgc().unwrap();
                assert_eq!(hgc.read_port(0x3bd).unwrap() & 0xc0, 0xc0);
                assert_eq!(hgc.read_port(0x3be), Some(0x0c));
                printer_transmitting = true;
            }
            if line == b"USER LPT1 delivered" {
                assert!(printer_transmitting);
                assert_eq!(machine.bus.hgc_mut().unwrap().take_printed(), b"USER!");
                printer_transmitting = false;
                printer_verified = true;
            }
            if line == b"USER UART framing opened" {
                assert_eq!(machine.bus.uart_configuration(), 0x0c1e);
            }
            if matches!(line, b"USER UART framing 2400" | b"USER UART rejected framing") {
                assert_eq!(machine.bus.uart_configuration(), 0x301e);
            }
            if line == b"USER UART numeric baud" {
                assert_eq!(machine.bus.uart_configuration(), 0x5d1e);
                uart_numeric_baud_verified = true;
            }
            if line == b"A UART seven-bit output" {
                uart_seven_bit_output = true;
            }
            if line == b"USER UART eight-bit framing" {
                assert_eq!(machine.bus.uart_configuration(), 0x0c07);
                uart_framing_verified = true;
            }
            if line == b"USER modem output probe" {
                assert_eq!(machine.bus.uart_modem_outputs(), 0);
                observe_modem_outputs = true;
            }
            if line == b"USER modem rising probe" {
                observe_modem_outputs = false;
                machine.bus.set_uart_modem_inputs(0xf0);
            }
            if line == b"USER modem falling probe" {
                machine.bus.set_uart_modem_inputs(0xb0);
            }
            if line == b"USER modem verified" {
                uart_modem_events_verified = true;
            }
            if line == b"USER RX event probe" {
                machine.bus.receive(0xda);
                machine.bus.receive(b'\n');
            }
            if line == b"USER RX flag changed probe" {
                machine.bus.receive(b'N');
                machine.bus.receive(b'\n');
            }
            if line == b"USER RX event verified" {
                uart_rx_event_verified = true;
            }
            if line == b"USER incoming break probe" {
                assert!(!machine.bus.uart_break_asserted());
                machine.bus.receive_uart_frame(0);
            }
            if line == b"USER incoming break verified" {
                assert!(!machine.bus.uart_break_asserted());
                uart_incoming_break_verified = true;
            }
            if line == b"USER CTS timeout probe" {
                machine.bus.set_uart_modem_inputs(0xa0);
                uart_modem_wait_ticks = 10;
            }
            if line == b"USER CTS recover probe" {
                assert!(uart_modem_wait_ticks < 10);
                uart_modem_wait_ticks = 0;
                machine.bus.set_uart_modem_inputs(0xb0);
            }
            if line == b"USER CTS timeout verified" {
                uart_cts_verified = true;
            }
            if line == b"USER DSR wait probe" {
                machine.bus.set_uart_modem_inputs(0x90);
                uart_modem_wait_ticks = 3;
                uart_modem_restore = Some(0xb0);
            }
            if line == b"USER DCD restore probe" {
                machine.bus.set_uart_modem_inputs(0x30);
                uart_modem_wait_ticks = 1;
                uart_modem_restore = Some(0xb0);
            }
            if line == b"USER modem waits verified" {
                assert!(uart_modem_restore.is_none());
                uart_modem_waits_verified = true;
            }
            if line == b"USER input handshake probe" {
                assert_eq!(machine.bus.uart_modem_outputs(), 3);
                for &byte in b"ABCD\n" {
                    machine.bus.receive(byte);
                }
            }
            if line == b"USER input handshake stopped" {
                assert_eq!(machine.bus.uart_modem_outputs(), 0);
            }
            if line == b"USER input handshake resumed" {
                assert_eq!(machine.bus.uart_modem_outputs(), 3);
                input_handshake_verified = true;
            }
            if line == b"USER NUL XON probe" {
                machine.bus.receive(0x13);
                machine.bus.receive(0);
            }
            if matches!(line, b"USER NUL XOFF probe" | b"USER discard NUL probe") {
                machine.bus.receive(0);
            }
            if line == b"USER equal flow characters probe" {
                machine.bus.receive(0x13);
            }
            if line == b"USER flow characters verified" {
                flow_characters_verified = true;
            }
            if line == b"USER software input flow probe" {
                observe_software_flow = true;
                assert!(software_flow_bytes.is_empty());
                assert_eq!(machine.bus.uart_modem_outputs(), 3);
                for &byte in b"WXYZ\n" {
                    machine.bus.receive(byte);
                }
            }
            if matches!(line, b"USER software input stopped" | b"USER software input held") {
                assert_eq!(software_flow_bytes, [0x13]);
                assert_eq!(machine.bus.uart_modem_outputs(), 3);
            }
            if line == b"USER software input resumed" {
                assert_eq!(software_flow_bytes, [0x13, 0]);
                observe_software_flow = false;
                assert_eq!(machine.bus.uart_modem_outputs(), 3);
                software_flow_verified = true;
            }
            if line == b"USER input owner probe" {
                assert_eq!(machine.bus.uart_modem_outputs(), 3);
                for &byte in b"xy\n" {
                    machine.bus.receive(byte);
                }
            }
            if line == b"USER input owner throttled" {
                assert_eq!(machine.bus.uart_modem_outputs(), 0);
            }
            if line == b"USER input owner released" {
                assert_eq!(machine.bus.uart_modem_outputs(), 3);
                input_owner_released = true;
            }
            if line == b"USER UART overrun probe" {
                // 7E frame for R, with valid parity and a low first stop bit.
                machine.bus.receive_uart_frame((u16::from(b'R') << 1) | (1 << 8));
                machine.bus.receive(b'\n');
                for _ in 0..255 {
                    machine.bus.receive(b'a');
                }
            }
            if matches!(line, b"USER parity enabled probe" | b"USER parity disabled probe") {
                // XON has even data parity. Deliberately send an inverted parity bit.
                machine.bus.receive_uart_frame((0x11 << 1) | (1 << 8) | (1 << 9));
            }
            if line == b"USER parity verified" {
                uart_parity_verified = true;
            }
            if line == b"USER UART combined errors verified" {
                uart_combined_errors_verified = true;
            }
            if line == b"USER UART overrun verified" {
                uart_overrun_verified = true;
            }
            if line == b"USER large shared system menu verified" {
                large_shared_system_menu_verified = true;
            }
            if line == b"USER exited" {
                assert!(large_shared_system_menu_verified);
                assert_eq!(exit_windows_statuses, 2);
                assert!(printer_verified);
                assert!(uart_overrun_verified);
                assert!(uart_combined_errors_verified);
                assert!(uart_parity_verified);
                assert!(uart_break_seen);
                assert!(uart_framing_verified && uart_seven_bit_output && uart_numeric_baud_verified);
                assert!(uart_modem_events_verified);
                assert!(uart_rx_event_verified);
                assert!(uart_incoming_break_verified);
                assert!(uart_cts_verified);
                assert!(uart_modem_waits_verified);
                assert!(input_handshake_verified);
                assert!(software_flow_verified);
                assert!(flow_characters_verified);
                assert!(input_owner_released);
                assert_eq!(uart_modem_states, [0, 2, 3, 1, 0]);
                assert!(!machine.bus.uart_break_asserted());
                assert!(registered_messages_verified);
                assert!(speaker_verified);
                assert_eq!(hardware_overrun_phase, 4);
                assert!(gray_string_verified);
                assert!(window_fill_verified);
                assert!(update_regions_verified);
                assert!(clipboard_formats_verified);
                assert!(clipboard_data_verified);
                assert!(clipboard_bitmap_verified);
                assert!(clipboard_metafile_verified);
                assert!(clipboard_owner_display_verified);
                assert!(clipboard_rendering_verified);
                assert!(clipboard_window_lifecycle_verified);
                assert!(clipboard_exec_lifecycle_verified);
                assert!(posted_session_messages_verified);
                assert!(session_focus_verified);
                assert!(sent_session_messages_verified);
                assert!(session_edit_pixels_verified);
                assert!(clipboard_viewers_verified);
                assert!(loaded_resource);
                assert!(custom_dialog_text_verified);
                assert!(child_modal_input_verified);
                assert!(builtin_lifecycle_verified);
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
                assert!(caps_lock_restored);
                assert!(system_colors_verified);
                assert!(control_brush_verified);
                assert!(rect_drawing_verified);
                assert!(class_dc_verified);
                assert!(class_cursor_verified);
                assert!(class_background_verified);
                assert!(update_erase_verified);
                assert!(menu_item_state_verified);
                assert!(bitmap_menu_verified);
                assert!(popup_checkmark_verified);
                assert!(paint_caret_verified);
                assert!(retired_paint_verified);
                assert!(window_queries_verified);
                assert!(properties_verified);
                assert!(metadata_verified);
                assert!(non_client_veto_verified);
                assert!(iconic_window_verified);
                assert!(fullscreen_pixels_verified);
                assert!(double_click_verified);
                assert!(show_window_modes_verified);
                assert!(column_tiling_verified);
                assert!(tiled_divider_verified);
                assert!(tiled_move_verified);
                assert!(icon_relayout_verified);
                assert!(direct_tile_relayout_verified);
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
                assert_eq!(child_layer_checks, 5);
                assert_eq!(foreign_window_layer_checks, 2);
                return;
            }
            if line == b"USER ExitWindows status verified" {
                assert_eq!(frames, 21);
                let hgc = machine.bus.hgc().unwrap();
                assert!(hgc.video_enabled());
                let frame = hgc.frame();
                assert_eq!((frame.width, frame.height), (720, 350));
                exit_windows_statuses += 1;
            }
            if line == b"USER registered messages verified" {
                assert_eq!(frames, 0);
                registered_messages_verified = true;
            }
            if line == b"USER speaker waiting" {
                assert!(registered_messages_verified && !speaker_waiting && !speaker_verified);
                speaker_waiting = true;
            }
            if line == b"USER speaker verified" {
                assert!(!speaker_waiting);
                assert_eq!(machine.bus.take_speaker_playback(), None);
                speaker_verified = true;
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
            if line == b"USER clipboard metafile verified" {
                assert_eq!(frames, 0);
                assert!(clipboard_bitmap_verified);
                clipboard_metafile_verified = true;
            }
            if line == b"USER clipboard owner display verified" {
                assert_eq!(frames, 0);
                assert!(clipboard_metafile_verified);
                clipboard_owner_display_verified = true;
            }
            if line == b"USER clipboard rendering verified" {
                assert_eq!(frames, 0);
                assert!(clipboard_owner_display_verified);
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
            if matches!(line, b"USER child layer composed" | b"USER child layer withdrawn") {
                child_layer_checks += 1;
                let frame = machine.bus.hgc().unwrap().frame();
                let expected = if line == b"USER child layer composed" { Intensity::Normal } else { Intensity::Off };
                let covered_black = if line == b"USER child layer composed" { Intensity::Off } else { Intensity::Normal };
                assert_eq!(frame.pixels[720 + 1], covered_black);
                assert_eq!(frame.pixels[720 + 2], Intensity::Normal);
                assert_eq!(frame.pixels[720 + 3], expected);
                assert_eq!(frame.pixels[720 + 7], expected);
                assert_eq!(frame.pixels[720 + 8], Intensity::Off);
            }
            if matches!(line, b"USER child layer covered" | b"USER base child covered") {
                child_layer_checks += 1;
                let frame = machine.bus.hgc().unwrap().frame();
                assert_eq!(frame.pixels[720 + 3], Intensity::Off);
                assert_eq!(frame.pixels[720 + 7], Intensity::Normal);
            }
            if line == b"USER child layer reparented" {
                child_layer_checks += 1;
                let frame = machine.bus.hgc().unwrap().frame();
                assert_eq!(frame.pixels[720 + 3], Intensity::Normal);
                assert_eq!(frame.pixels[720 + 7], Intensity::Off);
            }
            if matches!(line, b"USER foreign window layer attached" | b"USER foreign window layer detached") {
                let expected = if line == b"USER foreign window layer attached" {
                    assert_eq!(foreign_window_layer_checks, 0);
                    Intensity::Normal
                } else {
                    assert_eq!(foreign_window_layer_checks, 1);
                    Intensity::Off
                };
                let frame = machine.bus.hgc().unwrap().frame();
                assert_eq!(frame.pixels[5 * 720 + 5], expected);
                foreign_window_layer_checks += 1;
            }
            if line == b"USER caret timer waiting" {
                assert!(!caret_timer_waiting && !caret_timer_clock_advanced);
                caret_timer_waiting = true;
            }
            if line == b"USER session focus verified" {
                assert!(posted_session_messages_verified);
                assert!(caret_timer_clock_advanced);
                session_focus_verified = true;
            }
            if line == b"USER hardware keyboard waiting" {
                hardware_keyboard_waiting = true;
            }
            if line == b"USER hardware input overrun waiting" {
                assert_eq!(hardware_overrun_phase, 0);
                hardware_overrun_phase = 1;
            }
            if line == b"USER modifier scans waiting" {
                modifier_scans_waiting = true;
            }
            if line == b"USER held modifiers waiting" {
                held_modifiers_waiting = true;
            }
            if line == b"USER transferred modifiers waiting" {
                transferred_modifiers_waiting = true;
            }
            if line == b"USER transparent buttons waiting" {
                transparent_buttons_waiting = true;
            }
            if line == b"USER hardware capture waiting" {
                hardware_capture_waiting = true;
            }
            if line == b"USER swapped pointer down waiting" {
                swapped_pointer_action = Some((1, 1));
            }
            if line == b"USER swapped pointer up waiting" {
                swapped_pointer_action = Some((2, 0));
            }
            if line == b"USER hardware hit test waiting" {
                hardware_hit_test_x = Some(560);
            }
            if line == b"USER next hardware motion waiting" {
                hardware_hit_test_x = Some(562);
            }
            if line == b"USER child modal keyboard waiting" {
                child_modal_keyboard_waiting = true;
            }
            if line == b"USER foreign child pointer waiting" {
                foreign_child_pointer_waiting = true;
            }
            if line == b"USER local child pointer waiting" {
                local_child_pointer_waiting = true;
            }
            if line == b"USER local child pointer decline waiting" {
                local_child_pointer_decline_waiting = true;
            }
            if line == b"USER child modal pointer waiting" {
                child_modal_pointer_waiting = true;
            }
            if line == b"USER child modal session input verified" {
                child_modal_input_verified = true;
            }
            if line == b"USER session reader waiting" || line == b"USER session messages queued" {
                assert!(!posted_session_clock_pending);
                posted_session_clock_pending = true;
            }
            if line == b"USER session visibility verified" {
                assert_eq!(frames, 0);
                session_visibility_verified = true;
            }
            if line == b"USER session enabled state verified" {
                assert!(session_visibility_verified);
                session_enabled_verified = true;
            }
            if line == b"USER session window existence verified" {
                assert!(session_enabled_verified);
                session_window_existence_verified = true;
            }
            if line == b"USER session popup query verified" {
                assert!(session_window_existence_verified);
                session_popup_query_verified = true;
            }
            if line == b"USER session window family verified" {
                assert!(session_popup_query_verified);
                session_window_family_verified = true;
            }
            if line == b"USER session geometry verified" {
                assert!(session_window_family_verified);
                session_geometry_verified = true;
            }
            if line == b"USER session class names verified" {
                assert!(session_geometry_verified);
                session_class_names_verified = true;
            }
            if line == b"USER session window text verified" {
                assert!(session_class_names_verified);
                session_window_text_verified = true;
            }
            if line == b"USER multiline edit verified" {
                session_edit_verified = true;
            }
            if line == b"USER sent session messages verified" {
                assert!(session_edit_verified);
                assert!(session_visibility_verified);
                assert!(session_enabled_verified);
                assert!(session_window_existence_verified);
                assert!(session_popup_query_verified);
                assert!(session_window_family_verified);
                assert!(session_geometry_verified);
                assert!(session_class_names_verified);
                assert!(session_window_text_verified);
                assert_eq!(frames, 0);
                assert!(posted_session_messages_verified);
                sent_session_messages_verified = true;
            }
            if line == b"USER session EDIT pixels verified" {
                assert!(sent_session_messages_verified);
                assert_eq!(frames, 0);
                session_edit_pixels_verified = true;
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
                assert!(builtin_lifecycle_verified);
                assert_eq!(frames, 0);
                custom_dialog_text_verified = true;
            }
            if line == b"USER built-in control lifecycle verified" {
                assert_eq!(frames, 0);
                builtin_lifecycle_verified = true;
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
                assert!(scroll_repeat_clock_advanced);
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
            if line == b"USER OEM input suspended" {
                assert!(timers_verified);
                assert!(machine.bus.receive_key(0x14, 0x3a, 0));
                assert!(machine.bus.receive_key(0x14, 0x3a, 0));
                assert!(machine.bus.receive_key(0x14, 0xba, 0));
                machine.bus.receive(b'!');
                machine.bus.receive(b'?');
            }
            if line == b"USER OEM Caps Lock restored" {
                caps_lock_restored = true;
            }
            if line == b"USER system colors verified" {
                assert_eq!(frames, 0);
                system_colors_verified = true;
            }
            if line == b"USER EDIT repeat waiting" {
                assert!(update_regions_verified);
                assert!(!edit_repeat_waiting && !edit_repeat_clock_advanced);
                edit_repeat_waiting = true;
            }
            if line == b"USER control brush verified" {
                assert!(edit_repeat_clock_advanced);
                assert_eq!(frames, 0);
                control_brush_verified = true;
            }
            if line == b"USER window fill verified" {
                assert!(control_brush_verified);
                assert_eq!(frames, 0);
                window_fill_verified = true;
            }
            if line == b"USER update regions verified" {
                assert_eq!(frames, 0);
                update_regions_verified = true;
            }
            if line == b"USER rectangle drawing verified" {
                assert_eq!(frames, 0);
                rect_drawing_verified = true;
            }
            if line == b"USER gray string verified" {
                assert_eq!(frames, 0);
                gray_string_verified = true;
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
            if line == b"USER update erase verified" {
                assert!(class_background_verified);
                assert_eq!(frames, 0);
                update_erase_verified = true;
            }
            if line == b"USER menu item state verified" {
                assert_eq!(frames, 0);
                menu_item_state_verified = true;
            }
            if line == b"USER bitmap menu verified" {
                assert!(menu_item_state_verified);
                assert_eq!(frames, 0);
                bitmap_menu_verified = true;
            }
            if line == b"USER popup checkmark verified" {
                assert!(bitmap_menu_verified);
                assert_eq!(frames, 0);
                popup_checkmark_verified = true;
            }
            if line == b"USER paint caret verified" {
                assert_eq!(frames, 0);
                paint_caret_verified = true;
            }
            if line == b"USER retired paint verified" {
                assert_eq!(frames, 0);
                retired_paint_verified = true;
            }
            if line == b"USER popup visibility order verified" {
                assert_eq!(frames, 0);
                popup_visibility_verified = true;
            }
            if line == b"USER owner popup visibility verified" {
                assert_eq!(frames, 0);
                owned_popup_visibility_verified = true;
            }
            if line == b"USER zoom popup visibility verified" {
                assert_eq!(frames, 0);
                zoom_popup_visibility_verified = true;
            }
            if line == b"USER window queries verified" {
                assert_eq!(frames, 0);
                assert!(popup_visibility_verified);
                assert!(owned_popup_visibility_verified);
                assert!(zoom_popup_visibility_verified);
                window_queries_verified = true;
            }
            if line == b"USER window properties verified" {
                assert_eq!(frames, 0);
                properties_verified = true;
            }
            if line == b"USER window metadata verified" {
                assert!(non_client_veto_verified);
                assert_eq!(frames, 0);
                assert_eq!(metadata_zoom_peer_notifications, 2);
                metadata_verified = true;
            }
            if line == b"USER non-client creation veto verified" {
                assert_eq!(frames, 0);
                non_client_veto_verified = true;
            }
            if line == b"USER iconic window verified" {
                assert_eq!(frames, 0);
                assert_eq!(zoom_peer_notifications, 2);
                iconic_window_verified = true;
            }
            if line == b"USER icon open veto verified" {
                assert_eq!(frames, 0);
                icon_open_veto_verified = true;
            }
            if line == b"USER double click reopened the icon" {
                assert_eq!(frames, 0);
                assert!(icon_open_veto_verified);
                double_click_verified = true;
            }
            if line == b"USER zoom peer hidden" {
                assert_eq!(frames, 0);
                let count = if metadata_verified { &mut zoom_peer_notifications } else { &mut metadata_zoom_peer_notifications };
                assert_eq!(*count, if iconic_window_verified { 2 } else { 0 });
                *count += 1;
            }
            if line == b"USER zoom peer shown" {
                assert_eq!(frames, 0);
                let count = if metadata_verified { &mut zoom_peer_notifications } else { &mut metadata_zoom_peer_notifications };
                assert_eq!(*count, if iconic_window_verified { 3 } else { 1 });
                *count += 1;
            }
            if line == b"USER show window modes verified" {
                assert!(fullscreen_pixels_verified);
                assert_eq!(frames, 0);
                assert_eq!(zoom_peer_notifications, 4);
                show_window_modes_verified = true;
            }
            if line == b"USER fullscreen client pixels verified" {
                assert!(iconic_window_verified);
                assert!(fullscreen_menu_opened);
                fullscreen_pixels_verified = true;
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
            if line == b"USER icon relayout pixels verified" {
                assert!(tiled_move_verified);
                icon_relayout_verified = true;
            }
            if line == b"USER direct tile relayout verified" {
                assert!(icon_relayout_verified);
                direct_tile_relayout_verified = true;
            }
            if line == b"USER icon move verified" {
                assert_eq!(frames, 0);
                icon_move_verified = true;
            }
            if line == b"USER Shift accelerator verified" {
                assert_eq!(frames, 5);
                assert!(!dispatched_shift_accelerator);
                dispatched_shift_accelerator = true;
                machine.bus.receive(b'c');
            }
            if line == b"USER accelerator feedback frame" {
                assert_eq!(frames, 5);
                assert!(dispatched_shift_accelerator);
                assert!(!dispatched_accelerator);
                assert!(!accelerator_feedback);
                accelerator_feedback = true;
            }
            if line == b"USER accelerator command verified" {
                assert_eq!(frames, 5);
                assert_eq!(menu_initializations, 2);
                assert!(accelerator_feedback);
                dispatched_accelerator = true;
            }
            if line == b"USER popup initialization verified" {
                assert!(matches!(frames, 3 | 5));
                menu_initializations += 1;
            }
            if line == b"USER system popup initialization verified" {
                if frames == 0 {
                    assert!(iconic_window_verified);
                    fullscreen_menu_opened = true;
                } else {
                    assert_eq!(frames, 20);
                    system_menu_initialized = true;
                }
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
            if line == b"USER listbox repeat waiting" {
                assert!(!listbox_repeat_waiting);
                listbox_repeat_waiting = true;
            }
            if line == b"USER listbox drag verified" {
                assert!(!listbox_repeat_waiting);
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
            if credits_check && line == b"USER credits closed" {
                assert!(credits_painted);
                return;
            }
            if line != b"USER frame published" {
                continue;
            }
            frames += 1;
            let hgc = machine.bus.hgc().unwrap();
            assert!(hgc.video_enabled());
            let frame = hgc.frame();
            assert_eq!((frame.width, frame.height), (720, 348));
            if credits_check {
                if let Some(desktop) = &desktop_before_credits {
                    if !credits_painted && frame.pixels != *desktop {
                        credits_painted = true;
                        for (key, scan) in [(0x0d, 0x9c), (0x1b, 0x81), (0x12, 0xb8), (0x10, 0xaa)] {
                            assert!(machine.bus.receive_key(key, scan, 0));
                        }
                        machine.bus.receive(0x1b);
                    }
                } else {
                    desktop_before_credits = Some(frame.pixels.to_vec());
                    for (key, scan) in [(0x10, 0x2a), (0x12, 0x38), (0x1b, 0x01), (0x0d, 0x1c)] {
                        assert!(machine.bus.receive_key(key, scan, 0));
                    }
                }
                continue;
            }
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
                    match frames {
                        1 => machine.bus.receive(b't'),
                        3 => {
                            assert!(machine.bus.receive_key(0x12, 0x38, 0));
                            assert!(machine.bus.receive_key(b'A', 0x1e, 0));
                            assert!(machine.bus.receive_key(b'A', 0x9e, 0));
                            assert!(machine.bus.receive_key(0x12, 0xb8, 0));
                        }
                        _ => {
                            assert!(machine.bus.receive_key(0x70, 0x3b, 0));
                            assert!(machine.bus.receive_key(0x70, 0xbb, 0));
                            assert!(machine.bus.receive_key(0x70, 0x3b, 1));
                            assert!(machine.bus.receive_key(0x70, 0xbb, 1));
                        }
                    }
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
                    assert_eq!(pixel(60, 158), Intensity::Off);
                    assert_eq!(pixel(68, 158), Intensity::Normal);
                    machine.bus.receive(b'X');
                }
                8 => {
                    assert!(edit_text_verified);
                    assert_eq!(pixel(60, 158), Intensity::Normal);
                    assert_eq!(pixel(60, 160), Intensity::Off);
                    assert_eq!(pixel(68, 158), Intensity::Off);
                    machine.bus.receive(0x1b);
                }
                9 => {
                    assert_eq!(pixel(60, 160), Intensity::Off);
                    assert_eq!(pixel(68, 158), Intensity::Normal);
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
                    assert_eq!(pixel(614, 62), Intensity::Off);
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
                    assert_eq!(pixel(614, 62), Intensity::Normal);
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
                    assert_eq!(pixel(614, 62), Intensity::Off);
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
                    assert_eq!(machine.bus.take_pointer_warp(), Some((462, 311)));
                    machine.bus.receive(b'w');
                }
                19 => {
                    assert_eq!(pixel(461, 310), Intensity::Off);
                    assert_eq!(pixel(501, 320), Intensity::Normal);
                    assert_eq!(pixel(503, 320), Intensity::Normal);
                    assert_eq!(machine.bus.take_pointer_warp(), Some((502, 321)));
                    machine.bus.receive(b'v');
                }
                20 => {
                    assert_eq!(pixel(501, 320), Intensity::Off);
                    assert_eq!(pixel(503, 320), Intensity::Off);
                    assert_eq!(machine.bus.take_pointer_warp(), None);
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
            if child_modal_keyboard_waiting {
                child_modal_keyboard_waiting = false;
                assert!(machine.bus.receive_key(9, 0x0f, 0));
                assert!(machine.bus.receive_key(9, 0x8f, 0));
            } else if foreign_child_pointer_waiting {
                foreign_child_pointer_waiting = false;
                assert!(machine.bus.receive_pointer(17, 24, 0, 0));
            } else if local_child_pointer_waiting {
                local_child_pointer_waiting = false;
                assert!(machine.bus.receive_pointer(1, 1, 0, 0));
            } else if local_child_pointer_decline_waiting {
                local_child_pointer_decline_waiting = false;
                assert!(machine.bus.receive_pointer(3, 1, 0, 0));
            } else if child_modal_pointer_waiting {
                child_modal_pointer_waiting = false;
                assert!(machine.bus.receive_pointer(26, 73, 1, 1));
                assert!(machine.bus.receive_pointer(26, 73, 2, 0));
            } else if let Some(x) = hardware_hit_test_x.take() {
                assert!(machine.bus.receive_pointer(x, 250, 0, 0));
            } else if hardware_capture_waiting {
                hardware_capture_waiting = false;
                assert!(machine.bus.receive_pointer(712, 340, 0, 0));
            } else if let Some((action, buttons)) = swapped_pointer_action.take() {
                assert!(machine.bus.receive_pointer(712, 340, action, buttons));
            } else if transparent_buttons_waiting {
                transparent_buttons_waiting = false;
                assert!(machine.bus.receive_pointer(30, 32, 1, 1));
                assert!(machine.bus.receive_pointer(30, 32, 2, 0));
            } else if held_modifiers_waiting {
                held_modifiers_waiting = false;
                assert!(machine.bus.receive_key(0x12, 0x38, 0));
                assert!(machine.bus.receive_key(0x11, 0x1d, 0));
                assert!(machine.bus.receive_key(0x78, 0x43, 0));
            } else if transferred_modifiers_waiting {
                transferred_modifiers_waiting = false;
                for (key, scan) in [
                    (0x78, 0x43), (0x78, 0xc3), (0x11, 0x9d),
                    (0x79, 0x44), (0x79, 0xc4), (0x12, 0xb8),
                ] {
                    assert!(machine.bus.receive_key(key, scan, 0));
                }
            } else if modifier_scans_waiting {
                modifier_scans_waiting = false;
                for (key, scan) in [
                    (0x11, 0x1d), (0x11, 0x1d), (0x11, 0x1d),
                    (0x12, 0x38), (0x12, 0xb8), (0x11, 0x9d),
                ] {
                    assert!(machine.bus.receive_key(key, scan, 0));
                }
            } else if hardware_overrun_phase == 1 {
                for _ in 0..30 {
                    assert!(machine.bus.receive_key(0x78, 0xc3, 0));
                }
                hardware_overrun_phase = 2;
            } else if hardware_overrun_phase == 2 {
                assert!(machine.bus.receive_pointer(30, 32, 0, 0));
                assert!(machine.bus.receive_key(0x79, 0xc4, 0));
                hardware_overrun_phase = 3;
            } else if hardware_overrun_phase == 3 {
                for _ in 0..2 {
                    assert_eq!(
                        machine.bus.take_speaker_playback(),
                        Some(SpeakerPlayback {
                            first: SpeakerTone { divisor: 0x0533, duration_ms: 33 },
                            second: Some(SpeakerTone { divisor: 0x0633, duration_ms: 47 }),
                        }),
                    );
                }
                assert_eq!(machine.bus.take_speaker_playback(), None);
                machine.bus.receive(b'\n');
                hardware_overrun_phase = 4;
            } else if hardware_keyboard_waiting {
                hardware_keyboard_waiting = false;
                assert!(machine.bus.receive_pointer(717, 344, 0, 0));
                assert!(machine.bus.receive_key(0x71, 0x3c, 0));
                assert!(machine.bus.receive_pointer(717, 344, 1, 1));
                assert!(machine.bus.receive_key(0x71, 0xbc, 0));
                assert!(machine.bus.receive_pointer(717, 344, 2, 0));
                for _ in 0..25 {
                    assert!(machine.bus.receive_pointer(717, 344, 2, 0));
                }
                assert!(machine.bus.receive_pointer(718, 345, 0, 0));
                assert!(machine.bus.receive_pointer(719, 346, 0, 0));
                assert!(!machine.bus.receive_pointer(719, 346, 1, 1));
            } else if speaker_waiting {
                assert_eq!(
                    machine.bus.take_speaker_playback(),
                    Some(SpeakerPlayback {
                        first: SpeakerTone { divisor: 0x0533, duration_ms: 33 },
                        second: Some(SpeakerTone { divisor: 0x0633, duration_ms: 47 }),
                    }),
                );
                speaker_waiting = false;
                machine.bus.tick(80_000);
            } else if uart_modem_wait_ticks != 0 {
                uart_modem_wait_ticks -= 1;
                if uart_modem_wait_ticks == 0 {
                    if let Some(levels) = uart_modem_restore.take() {
                        machine.bus.set_uart_modem_inputs(levels);
                    }
                }
                machine.bus.tick(1000);
            } else if boot_clock_verified && !timer_clock_advanced {
                // The guest blocked in poll with a timer deadline and no input.
                assert!(!timers_verified);
                timer_clock_advanced = true;
                // The 83 ms request rounds to two 54,925 us OEM ticks.
                machine.bus.tick(110_000);
            } else if caret_timer_waiting {
                caret_timer_waiting = false;
                caret_timer_clock_advanced = true;
                machine.bus.tick(55_000);
            } else if posted_session_clock_pending {
                posted_session_clock_pending = false;
                posted_session_clock_advances += 1;
                machine.bus.tick(50_000);
            } else if edit_repeat_waiting {
                edit_repeat_waiting = false;
                edit_repeat_clock_advanced = true;
                machine.bus.tick(250_000);
            } else if listbox_repeat_waiting {
                listbox_repeat_waiting = false;
                // The initial 400 ms request rounds up to eight 54,925 us timer quanta.
                machine.bus.tick(450_000);
            } else if window_frame_verified && !scroll_repeat_clock_advanced {
                // The scrollbar probe is waiting in POSIX poll for the initial repeat.
                scroll_repeat_clock_advanced = true;
                machine.bus.tick(250_000);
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

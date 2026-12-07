use std::collections::HashSet;

use dcpu32_adapters::board::{Board, FileDisk};
use dcpu32_application::runtime::Machine;

#[test]
#[ignore = "requires make pmwin-check"]
fn loads_presentation_manager_queue_api_over_9p() {
    let image = std::fs::read(std::env::var_os("DCPU32_PMWIN_IMAGE").unwrap()).unwrap();
    let archive = std::env::var_os("DCPU32_PMWIN_ARCHIVE").unwrap();
    let mut board = Board::new(40 << 20, &image).unwrap();
    board.attach_hgc();
    board.attach_disk(Box::new(FileDisk::open(archive, true).unwrap())).unwrap();
    let mut machine = Machine::new(board, true);
    let mut output = Vec::new();
    let mut lines = HashSet::new();
    let mut line_start = 0;
    let mut idle = 0;
    let mut painted = false;
    let mut child_painted = false;
    let mut pressed = false;
    let mut released = false;
    let mut disabled_input = false;
    let mut accelerator_keys = 0;
    let mut menu_key = false;
    let mut menu_help = false;
    let mut cursor_samples = Vec::new();
    let mut pointer_samples = Vec::new();
    let mut flash_initial = None;
    let mut flashed = false;
    let mut track_phase = 0;
    let mut resize_warp_at = None;
    let mut previous_right = None;
    let mut track_pixels = None;
    let mut hit_test = false;
    let mut sizing_pointer = false;
    let mut sizing_client = false;
    let mut desktop_motion = false;
    // Include the software pointer overlay during the control and painting round trips.
    for chunk in 0..5_000_000 {
        let (steps, _) = machine.run(2048);
        output.extend(machine.bus.take_output());
        while let Some(end) = output[line_start..].iter().position(|&byte| byte == b'\n') {
            let end = line_start + end + 1;
            lines.insert(output[line_start..end].to_vec());
            line_start = end;
        }
        let sizing = b"native PMWIN sizing border\n";
        if !sizing_pointer && lines.contains(&sizing[..]) {
            let height = machine.bus.hgc().unwrap().frame().height as u16;
            assert!(machine.bus.receive_pointer(434, height - 1 - 190, 0, 0));
            sizing_pointer = true;
        }
        let client = b"native PMWIN sizing client\n";
        if !sizing_client && lines.contains(&client[..]) {
            let height = machine.bus.hgc().unwrap().frame().height as u16;
            assert!(machine.bus.receive_pointer(370, height - 1 - 185, 0, 0));
            sizing_client = true;
        }
        let desktop = b"native PMWIN desktop motion\n";
        if !desktop_motion && lines.contains(&desktop[..]) {
            let height = machine.bus.hgc().unwrap().frame().height as u16;
            assert!(machine.bus.receive_pointer(700, height - 1 - 330, 0, 0));
            desktop_motion = true;
        }
        let static_pointer = b"native PMWIN static pointer\n";
        if !hit_test && lines.contains(&static_pointer[..]) {
            let height = machine.bus.hgc().unwrap().frame().height as u16;
            assert!(machine.bus.receive_pointer(102, height - 1 - 85, 1, 1));
            hit_test = true;
        }
        let press = b"native PMWIN press key\n";
        if !pressed && lines.contains(&press[..]) {
            assert!(machine.bus.receive_key(b'A', 0x1e, 0));
            pressed = true;
        }
        let release = b"native PMWIN release key\n";
        if !released && lines.contains(&release[..]) {
            assert!(pressed);
            assert!(machine.bus.receive_key(b'A', 0x9e, 0));
            released = true;
        }
        let disabled = b"native PMWIN disabled hardware input\n";
        if !disabled_input && lines.contains(&disabled[..]) {
            let height = machine.bus.hgc().unwrap().frame().height as u16;
            assert!(machine.bus.receive_key(b'B', 0x30, 0));
            assert!(machine.bus.receive_key(b'B', 0xb0, 0));
            assert!(machine.bus.receive_pointer(27, height - 1 - 39, 1, 1));
            assert!(machine.bus.receive_pointer(28, height - 1 - 39, 2, 0));
            disabled_input = true;
        }
        let menu = b"native PMWIN menu down key\n";
        if !menu_key && lines.contains(&menu[..]) {
            assert!(machine.bus.receive_key(0x28, 0x50, 0));
            assert!(machine.bus.receive_key(0x28, 0xd0, 0));
            menu_key = true;
        }
        let help = b"native PMWIN menu help key\n";
        if !menu_help && lines.contains(&help[..]) {
            assert!(machine.bus.receive_key(0x70, 0x3b, 0));
            assert!(machine.bus.receive_key(0x70, 0xbb, 0));
            menu_help = true;
        }
        if let Some((marker, key, scan, modifiers)) = [
            (&b"native PMWIN accelerator x\n"[..], b'X', 0x2d, 0),
            (&b"native PMWIN accelerator y\n"[..], b'Y', 0x15, 2),
            (&b"native PMWIN accelerator z\n"[..], b'Z', 0x2c, 0),
        ].get(accelerator_keys).copied() {
            if lines.contains(&marker[..]) {
                assert!(machine.bus.receive_key(key, scan, modifiers));
                assert!(machine.bus.receive_key(key, scan | 0x80, modifiers));
                accelerator_keys += 1;
            }
        }
        let surface = b"native PMWIN surface visible\n";
        if !painted && lines.contains(&surface[..]) {
            let hgc = machine.bus.hgc().unwrap();
            assert!(hgc.video_enabled());
            let frame = hgc.frame();
            let offset = (frame.height - 30 - 60) * frame.width + 20;
            assert_ne!(frame.pixels[offset], frame.pixels[offset + 1]);
            assert_eq!(frame.pixels[offset], frame.pixels[offset + 3]);
            assert_eq!(frame.pixels[offset + 1], frame.pixels[offset + 4]);
            painted = true;
        }
        let child = b"native PMWIN child surface visible\n";
        if !child_painted && lines.contains(&child[..]) {
            assert!(painted);
            let frame = machine.bus.hgc().unwrap().frame();
            let offset = (frame.height - 30 - 60) * frame.width + 20;
            assert_eq!(frame.pixels[offset - 1], frame.pixels[offset]);
            assert_ne!(frame.pixels[offset], frame.pixels[offset + 2]);
            assert_eq!(frame.pixels[offset], frame.pixels[offset + 3]);
            child_painted = true;
        }
        let success = b"native PMWIN queue passed\n";
        if let Some(marker) = [
            &b"native PMWIN cursor visible\n"[..],
            &b"native PMWIN cursor painting\n"[..],
            &b"native PMWIN cursor restored\n"[..],
        ].get(cursor_samples.len()) {
            if lines.contains(&marker[..]) {
                let frame = machine.bus.hgc().unwrap().frame();
                let index = (frame.height - 1 - 8) * frame.width + 8;
                let samples = (frame.pixels[index], frame.pixels[index + 3]);
                if cursor_samples.len() == 1 {
                    let (inside, outside) = cursor_samples[0];
                    assert_ne!(inside, samples.0);
                    assert_eq!(outside, samples.1);
                } else if cursor_samples.len() == 2 {
                    assert_eq!(cursor_samples[0], samples);
                }
                cursor_samples.push(samples);
            }
        }
        let flashing = b"native PMWIN cursor flashing\n";
        let flash_done = b"native PMWIN cursor flash complete\n";
        if !flashed && lines.contains(&flashing[..])
            && !lines.contains(&flash_done[..])
        {
            let frame = machine.bus.hgc().unwrap().frame();
            let index = (frame.height - 1 - 8) * frame.width + 8;
            let initial = flash_initial.get_or_insert(frame.pixels[index]);
            flashed = frame.pixels[index] != *initial;
        }
        if let Some(marker) = [
            &b"native PMWIN pointer hidden\n"[..],
            &b"native PMWIN pointer visible\n"[..],
            &b"native PMWIN pointer moved\n"[..],
            &b"native PMWIN pointer custom\n"[..],
            &b"native PMWIN engine pointer moved hotspot\n"[..],
            &b"native PMWIN engine pointer cleared\n"[..],
            &b"native PMWIN pointer restored\n"[..],
        ].get(pointer_samples.len()) {
            if lines.contains(&marker[..]) {
                assert!(machine.bus.pointer_managed());
                let frame = machine.bus.hgc().unwrap().frame();
                let samples = [576, 626].map(|x| {
                    (242..274).flat_map(|y| {
                        frame.pixels[y * frame.width + x..y * frame.width + x + 32].iter().copied()
                    }).collect::<Vec<_>>()
                });
                pointer_samples.push(samples);
            }
        }
        let warp = machine.bus.take_pointer_warp();
        if track_phase == 2 && warp.is_some_and(|(x, _)| x == 564) {
            resize_warp_at = Some(chunk);
        }
        let track_ready = if track_phase < 2 { &b"native PMWIN track ready\n"[..] }
            else { &b"native PMWIN track mouse\n"[..] };
        if track_phase < 4 && lines.contains(&track_ready[..]) {
            let frame = machine.bus.hgc().unwrap().frame();
            let at = |x, y| frame.pixels[(frame.height - 1 - y) * frame.width + x];
            let y = (frame.height - 1 - 132) as u16;
            track_pixels = Some([at(540usize, 120usize), at(542, 122), at(545, 120),
                at(563, 123), at(570, 123), at(575, 123)]);
            // Confirm the visible response to each input before submitting the next.
            match track_phase {
                0 if at(540usize, 120usize) != at(542, 122) => {
                    assert!(machine.bus.receive_key(0x27, 0x4d, 0));
                    assert!(machine.bus.receive_key(0x27, 0xcd, 0));
                    track_phase = 1;
                }
                1 if at(540, 120) == at(575, 120) && at(545, 120) != at(575, 120) => {
                    previous_right = Some(at(563, 123));
                    assert!(machine.bus.receive_key(0x0d, 0x1c, 0));
                    track_phase = 2;
                }
                // Let the guest record its initial pointer position after the warp.
                2 if resize_warp_at.is_some_and(|when| chunk >= when + 256)
                    && previous_right.is_some_and(|pixel| at(563, 123) != pixel) =>
                {
                    assert!(machine.bus.receive_pointer(571, y, 0, 0));
                    track_phase = 3;
                }
                3 if at(563, 123) == at(575, 123) && at(570, 123) != at(575, 123) => {
                    assert!(machine.bus.receive_pointer(571, y, 1, 1));
                    assert!(machine.bus.receive_pointer(571, y, 2, 0));
                    track_phase = 4;
                }
                _ => {}
            }
        }
        if lines.contains(&success[..]) {
            assert!(released && child_painted && hit_test && sizing_pointer && sizing_client && desktop_motion);
            let child = b"native PMWIN sync child exited\n";
            assert!(lines.contains(&child[..]));
            assert_eq!(accelerator_keys, 3);
            assert!(menu_key && menu_help);
            assert_eq!(cursor_samples.len(), 3);
            let [hidden, shown, moved, custom, engine, engine_cleared, restored] = pointer_samples.as_slice() else {
                panic!("expected seven desktop pointer samples");
            };
            assert_ne!(hidden[0], shown[0]);
            assert_eq!(hidden[1], shown[1]);
            assert_eq!(hidden[0], moved[0]);
            assert_ne!(hidden[1], moved[1]);
            assert_eq!(hidden[0], custom[0]);
            assert_ne!(moved[1], custom[1]);
            assert_ne!(hidden[1], custom[1]);
            assert_eq!(hidden[0], engine[0]);
            assert_ne!(hidden[1], engine[1]);
            assert_ne!(custom[1], engine[1]);
            assert_eq!(hidden, engine_cleared);
            assert_eq!(hidden, restored);
            assert!(flashed);
            assert_eq!(track_phase, 4);
            let complete = b"native PMWIN track complete\n";
            assert!(lines.contains(&complete[..]));
            let frame = machine.bus.hgc().unwrap().frame();
            let at = |x, y| frame.pixels[(frame.height - 1 - y) * frame.width + x];
            assert_eq!(at(540usize, 120usize), at(542, 122));
            assert_eq!(at(545, 120), at(542, 122));
            let offset = (frame.height - 30 - 60) * frame.width + 20;
            assert_eq!(frame.pixels[offset], frame.pixels[offset + 1]);
            assert_eq!(frame.pixels[offset], frame.pixels[offset + 2]);
            return;
        }
        if steps == 0 {
            idle += 1;
            if idle == 30 { break; }
            machine.bus.tick(10_000);
        } else {
            idle = 0;
        }
    }
    panic!("guest idle polls: {idle}, track phase: {track_phase}, track pixels: {track_pixels:?}. Output: {}", String::from_utf8_lossy(&output));
}

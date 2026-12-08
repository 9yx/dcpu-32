use super::*;

fn packet(op: u32, body: &[u32]) -> Vec<u8> {
    [op, 0, 0, 0, 0, 0]
        .into_iter()
        .chain(body.iter().copied())
        .flat_map(u32::to_le_bytes)
        .collect()
}

fn run(gpu: &mut Gpu, ram: &[u8], op: u32, body: &[u32]) -> u32 {
    word(&gpu.command(0, &packet(op, body), ram, 0), 0).unwrap()
}

fn overlay(gpu: &mut Gpu, body: &[u32]) -> u32 {
    let response = gpu.command_negotiated(0, &packet(SET_OVERLAY, body), &[], 0, OVERLAY_FEATURE);
    word(&response, 0).unwrap()
}

fn pixel(gpu: &Gpu, x: u32, y: u32) -> &[u8] {
    let start = pixel_offset(x, y, WIDTH);
    &gpu.screen()[start..start + 3]
}

#[test]
fn overlay_layers_clip_scale_blend_and_restore_only_committed_primary() {
    let mut gpu = Gpu::default();
    let old = [10, 20, 30, 0];
    let new = [100, 110, 120, 0];
    let bottom = [200, 150, 100, 0]; // XRGB: padding byte must be ignored.
    let upper = [0, 0, 200, 128];
    let mut ram = [[old; 8].as_flattened(), &bottom, &upper].concat();
    for (id, format, width, height, address) in [(1, 2, 4, 2, 0), (2, 2, 1, 1, 32), (3, 1, 1, 1, 36)] {
        assert_eq!(run(&mut gpu, &ram, 0x101, &[id, format, width, height]), OK);
        assert_eq!(run(&mut gpu, &ram, 0x106, &[id, 1, address, 0, width * height * 4, 0]), OK);
        assert_eq!(run(&mut gpu, &ram, 0x105, &[0, 0, width, height, 0, 0, id, 0]), OK);
    }
    assert_eq!(run(&mut gpu, &ram, 0x103, &[0, 0, 4, 2, 0, 1]), OK);
    gpu.take_damage();

    let low = [0, 2, 0, 0, 1, 1, (-1i32) as u32, 0, 3, 2, 255];
    assert_eq!(run(&mut gpu, &ram, SET_OVERLAY, &low), UNSPEC);
    assert_eq!(gpu.take_damage(), None);
    assert_eq!(overlay(&mut gpu, &low), OK);
    assert_eq!(pixel(&gpu, 0, 0), &bottom[..3]);
    assert_eq!(pixel(&gpu, 2, 0), &old[..3]);
    assert_eq!(gpu.take_damage(), Some(Rect { x: 0, y: 0, width: 2, height: 2 }));

    let high = [3, 3, 0, 0, 1, 1, 1, 0, 1, 1, 128];
    assert_eq!(overlay(&mut gpu, &high), OK);
    assert_eq!(pixel(&gpu, 1, 0), &[150, 112, 125]);
    let mut invalid = high;
    invalid[3] = 1;
    assert_eq!(overlay(&mut gpu, &invalid), INVALID_PARAMETER);
    assert_eq!(pixel(&gpu, 1, 0), &[150, 112, 125]);

    ram[..4].copy_from_slice(&new);
    assert_eq!(run(&mut gpu, &ram, 0x105, &[0, 0, 1, 1, 0, 0, 1, 0]), OK);
    assert_eq!(overlay(&mut gpu, &[0; 11]), OK);
    assert_eq!(pixel(&gpu, 0, 0), &old[..3]);
    assert_eq!(pixel(&gpu, 1, 0), &[7, 15, 73]);
    assert_eq!(run(&mut gpu, &ram, 0x104, &[0, 0, 1, 1, 1, 0]), OK);
    assert_eq!(pixel(&gpu, 0, 0), &new[..3]);
    assert_eq!(overlay(&mut gpu, &[3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]), OK);
    assert_eq!(pixel(&gpu, 1, 0), &old[..3]);
    assert!(gpu.primary.is_none());
}

#[test]
fn cursor_stays_above_overlay_and_its_underlay_tracks_plane_removal() {
    let mut gpu = Gpu::default();
    let mut ram = [0; 64 * 64 * 4];
    ram[..4].copy_from_slice(&[50, 100, 150, 128]);
    for (id, format, width) in [(1, 2, 8), (2, 2, 1), (3, 1, 64)] {
        assert_eq!(run(&mut gpu, &ram, 0x101, &[id, format, width, width]), OK);
        assert_eq!(run(&mut gpu, &ram, 0x106, &[id, 1, 0, 0, width * width * 4, 0]), OK);
    }
    assert_eq!(run(&mut gpu, &ram, 0x103, &[0, 0, 8, 8, 0, 1]), OK);
    assert_eq!(run(&mut gpu, &ram, 0x105, &[0, 0, 64, 64, 0, 0, 3, 0]), OK);
    gpu.command(1, &packet(0x300, &[0, 0, 0, 0, 3, 0, 0, 0]), &ram, 0);
    let cursor = pixel(&gpu, 0, 0).to_vec();
    ram[..4].copy_from_slice(&[200, 40, 100, 0]);
    assert_eq!(run(&mut gpu, &ram, 0x105, &[0, 0, 1, 1, 0, 0, 2, 0]), OK);
    assert_eq!(overlay(&mut gpu, &[0, 2, 0, 0, 1, 1, 0, 0, 1, 1, 255]), OK);
    assert_eq!(pixel(&gpu, 0, 0), &[125, 70, 125]);
    assert_eq!(run(&mut gpu, &ram, 0x102, &[2, 0]), OK); // The plane owns its snapshot.
    let position = packet(MOVE_OVERLAY, &[0, 3, 0]);
    let features = OVERLAY_FEATURE | MOVE_OVERLAY_FEATURE;
    let status = |gpu: &mut Gpu, request: &[u8], negotiated| {
        word(&gpu.command_negotiated(0, request, &[], 0, negotiated), 0).unwrap()
    };
    gpu.take_damage();
    assert_eq!(status(&mut gpu, &position, OVERLAY_FEATURE), UNSPEC);
    assert_eq!(gpu.take_damage(), None);
    assert_eq!(status(&mut gpu, &position, features), OK);
    assert_eq!(pixel(&gpu, 0, 0), cursor);
    assert_eq!(pixel(&gpu, 3, 0), &[200, 40, 100]);
    assert_eq!(gpu.take_damage(), Some(Rect { x: 0, y: 0, width: 4, height: 1 }));
    assert_eq!(status(&mut gpu, &position, features), OK);
    assert_eq!(gpu.take_damage(), None);
    assert_eq!(status(&mut gpu, &packet(MOVE_OVERLAY, &[1, 3, 0]), features), INVALID_PARAMETER);
    assert_eq!(gpu.take_damage(), None);
    gpu.command(1, &packet(0x301, &[0, 3, 0, 0, 0, 0, 0, 0]), &ram, 0);
    assert_eq!(pixel(&gpu, 3, 0), &[125, 70, 125]);
    assert_eq!(overlay(&mut gpu, &[0; 11]), OK);
    assert_eq!(pixel(&gpu, 3, 0), cursor);
    assert_eq!(pixel(&gpu, 0, 0), &[0, 0, 0]);
}

#[test]
fn display_info_and_fence() {
    let mut gpu = Gpu::default();
    let mut request = packet(0x100, &[]);
    request[4] = 1;
    request[8..16].copy_from_slice(&0x34567890abcdef01u64.to_le_bytes());
    let reply = gpu.command(0, &request, &[], 0);
    assert_eq!(reply.len(), 408);
    assert_eq!(word(&reply, 0).unwrap(), DISPLAY_INFO);
    assert_eq!(&request[4..16], &reply[4..16]);
    assert_eq!(
        (word(&reply, 32).unwrap(), word(&reply, 36).unwrap()),
        (WIDTH, HEIGHT)
    );
    assert_eq!(reply[40], 1);
    assert!(reply[48..].iter().all(|v| *v == 0));
}

#[test]
fn strided_scattered_transfer_and_cropped_flush() {
    let mut gpu = Gpu::default();
    let mut ram = vec![0; 128];
    ram[40..43].copy_from_slice(&[11, 12, 13]);
    ram[0..5].copy_from_slice(&[14, 21, 22, 23, 24]);
    ram[13..21].copy_from_slice(&[31, 32, 33, 34, 41, 42, 43, 44]);
    assert_eq!(run(&mut gpu, &ram, 0x101, &[7, 67, 4, 3]), OK);
    assert_eq!(
        run(&mut gpu, &ram, 0x106, &[7, 2, 36, 0, 7, 0, 0, 0, 48, 0]),
        OK
    );
    assert_eq!(run(&mut gpu, &ram, 0x103, &[1, 1, 2, 2, 0, 7]), OK);
    gpu.take_damage();
    assert_eq!(run(&mut gpu, &ram, 0x105, &[1, 1, 2, 2, 4, 0, 7, 0]), OK);
    assert_eq!(&gpu.screen()[..8], &[0; 8]);
    assert_eq!(gpu.take_damage(), None);
    assert_eq!(run(&mut gpu, &ram, 0x104, &[2, 1, 2, 2, 7, 0]), OK);
    assert_eq!(&gpu.screen()[..8], &[0, 0, 0, 0, 23, 22, 21, 24]);
    let row = WIDTH as usize * 4;
    assert_eq!(&gpu.screen()[row + 4..row + 8], &[43, 42, 41, 44]);
    assert_eq!(
        gpu.take_damage(),
        Some(Rect {
            x: 1,
            y: 0,
            width: 1,
            height: 2
        })
    );
    assert_eq!(run(&mut gpu, &ram, 0x102, &[7, 0]), OK);
    assert_eq!(gpu.take_damage(), Some(SCREEN));
    assert_eq!(&gpu.screen()[..8], &[0; 8]);
}

#[test]
fn validates_before_mutating_and_obeys_dma_aperture() {
    let mut gpu = Gpu::default();
    let ram = [81; 16];
    assert_eq!(run(&mut gpu, &ram, 0x101, &[1, 2, 2, 2]), OK);
    let attach = packet(0x106, &[1, 1, 4, 0, 12, 0]);
    assert_eq!(
        word(&gpu.command(0, &attach, &ram, 8), 0),
        Ok(INVALID_PARAMETER)
    );
    assert_eq!(word(&gpu.command(0, &attach, &ram, 4), 0), Ok(OK));
    let full = packet(0x105, &[0, 0, 2, 2, 0, 0, 1, 0]);
    assert_eq!(
        word(&gpu.command(0, &full, &ram, 4), 0),
        Ok(INVALID_PARAMETER)
    );
    let partial = packet(0x105, &[0, 0, 1, 1, 0, 0, 1, 0]);
    assert_eq!(
        word(&gpu.command(0, &partial, &ram, 8), 0),
        Ok(INVALID_PARAMETER)
    );
    assert_eq!(gpu.resources[&1].pixels, [0; 16]);
    assert_eq!(word(&gpu.command(0, &partial, &ram, 4), 0), Ok(OK));
    assert_eq!(gpu.resources[&1].pixels[..4], [81; 4]);
    assert_eq!(
        run(&mut gpu, &ram, 0x105, &[u32::MAX, 0, 2, 1, 0, 0, 1, 0]),
        INVALID_PARAMETER
    );
    assert_eq!(
        run(&mut gpu, &ram, 0x101, &[2, 1, u32::MAX, u32::MAX]),
        OUT_OF_MEMORY
    );
    assert_eq!(run(&mut gpu, &ram, 0x107, &[1, 0]), OK);
    assert_eq!(word(&gpu.command(0, &partial, &ram, 0), 0), Ok(UNSPEC));
}

#[test]
fn cursor_composites_at_hotspot_and_restores_flushed_background() {
    let mut gpu = Gpu::default();
    let mut ram = vec![0; 64 * 64 * 4];
    // Cursor pixel at (1,1) lands on scanout pixel (0,0).
    ram[260..264].copy_from_slice(&[255, 0, 0, 128]);
    for (id, w, h) in [(1, 32, 32), (2, 64, 64)] {
        assert_eq!(run(&mut gpu, &ram, 0x101, &[id, 1, w, h]), OK);
        assert_eq!(run(&mut gpu, &ram, 0x106, &[id, 1, 0, 0, w * h * 4, 0]), OK);
    }
    assert_eq!(run(&mut gpu, &ram, 0x103, &[0, 0, 32, 32, 0, 1]), OK);
    assert_eq!(run(&mut gpu, &ram, 0x105, &[0, 0, 64, 64, 0, 0, 2, 0]), OK);
    gpu.take_damage();
    assert!(gpu
        .command(1, &packet(0x300, &[0, 0, 0, 0, 2, 1, 1, 0]), &ram, 0)
        .is_empty());
    assert_eq!(&gpu.screen()[..3], &[128, 0, 0]);
    ram[..4].copy_from_slice(&[0, 0, 255, 77]);
    assert_eq!(run(&mut gpu, &ram, 0x105, &[0, 0, 1, 1, 0, 0, 1, 0]), OK);
    assert_eq!(run(&mut gpu, &ram, 0x104, &[0, 0, 1, 1, 1, 0]), OK);
    assert_eq!(&gpu.screen()[..3], &[128, 0, 127]);
    gpu.command(
        1,
        &packet(0x301, &[0, u32::MAX, u32::MAX, 0, 0, 0, 0, 0]),
        &ram,
        0,
    );
    assert_eq!(&gpu.screen()[..4], &[0, 0, 255, 77]);
    assert_eq!(
        gpu.take_damage(),
        Some(Rect {
            x: 0,
            y: 0,
            width: 32,
            height: 32
        })
    );
}

#[test]
fn base_formats_produce_identical_scanout_rgb_and_preserve_cursor_alpha() {
    // All eight wire formats use four octets, with the channels in the
    // order named by the format. X is ignored when presenting a cursor.
    for (format, pixel, alpha) in [
        (1, [1, 2, 3, 4], 4),
        (2, [1, 2, 3, 4], 255),
        (3, [4, 3, 2, 1], 4),
        (4, [4, 3, 2, 1], 255),
        (67, [3, 2, 1, 4], 4),
        (68, [4, 1, 2, 3], 255),
        (121, [4, 1, 2, 3], 4),
        (134, [3, 2, 1, 4], 255),
    ] {
        let mut resource = Resource::new(format, 1, 1, 4).unwrap();
        resource
            .attach(&packet(0x106, &[9, 1, 0, 0, 4, 0]), 0, 4)
            .unwrap();
        resource
            .transfer(
                Rect {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                },
                0,
                &pixel,
                0,
            )
            .unwrap();
        assert_eq!(&resource.pixels[..3], &[1, 2, 3], "format {format}");
        assert_eq!(resource.cursor_image(), [1, 2, 3, alpha], "format {format}");
    }
}

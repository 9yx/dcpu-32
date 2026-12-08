#![no_std]
#![no_main]

use dcpu32_user::{
    sysmem::{Collection, Constraints, GPU_HEIGHT, GPU_SCANOUT, GPU_WIDTH, XRGB8888},
    write,
};

dcpu32_user::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

fn draw() -> Result<(), u32> {
    let mut frame = Collection::create(
        Constraints::exact(XRGB8888, GPU_WIDTH, GPU_HEIGHT, 1),
        GPU_SCANOUT,
    )?;
    let stride = frame.layout().stride as usize;
    // Eight color bars span the full scanout. Build one row, then reuse it.
    let mut row = [0u8; GPU_WIDTH as usize * 4];
    for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
        let bar = (x * 8 / GPU_WIDTH as usize) as u8;
        pixel.copy_from_slice(&[
            0u8.wrapping_sub(bar & 1),
            0u8.wrapping_sub((bar >> 1) & 1),
            0u8.wrapping_sub((bar >> 2) & 1),
            0,
        ]);
    }
    for y in 0..GPU_HEIGHT as usize {
        frame.write_range(0, y * stride, &row)?;
    }
    frame.present(0)?;
    write(1, b"virtio-gpu bars\n")?;
    // Only the cyan patch is published, even though a second pixel in RAM changes.
    let cyan = [255, 255, 0, 0];
    let mut patch = [0; 128 * 4];
    for pixel in patch.chunks_exact_mut(4) {
        pixel.copy_from_slice(&cyan);
    }
    frame.write_range(0, 0, &cyan)?;
    for y in 64..128 {
        frame.write_range(0, y * stride + 64 * 4, &patch)?;
    }
    frame.present_rect(0, 64, 64, 128, 64)?;
    write(1, b"virtio-gpu region\n")?;
    let mut layer = Collection::create(Constraints::exact(XRGB8888, 4, 4, 2), 0)?;
    let layer_stride = layer.layout().stride as usize;
    let red = [0, 0, 255, 0, 0, 0, 255, 0];
    layer.write_range(1, layer_stride + 4, &red)?;
    layer.write_range(1, 2 * layer_stride + 4, &red)?;
    frame.present_overlay(0, &layer, 1, [1, 1, 2, 2], [-2, 8], [6, 4], 128)?;
    write(1, b"virtio-gpu overlay\n")?;
    drop(layer);
    frame.move_overlay(0, [2559, 8])?;
    write(1, b"virtio-gpu overlay moved\n")?;
    frame.hide_overlay(0)?;
    write(1, b"virtio-gpu overlay removed\n")?;
    Ok(())
}

fn run() -> i32 {
    if let Err(errno) = draw() {
        let mut msg = *b"virtio-gpu error 000\n";
        for (i, c) in msg[17..20].iter_mut().rev().enumerate() {
            *c = b'0' + (errno / 10u32.pow(i as u32) % 10) as u8;
        }
        let _ = write(2, &msg);
        return 1;
    }
    0
}

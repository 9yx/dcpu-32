//! Exercise the real microkernel, POSIX broker, 9P server, DMA and scanout.
use dcpu32_adapters::board::{Board, FileDisk};
use dcpu32_application::runtime::Machine;

#[test]
#[ignore = "built by make -C os virtio-gpu-check"]
fn sysmem_color_frame_damage_and_overlay() {
    let image = std::fs::read(std::env::var_os("DCPU32_GPU_IMAGE").unwrap()).unwrap();
    let archive = std::env::var_os("DCPU32_GPU_ARCHIVE").unwrap();
    let mut board = Board::new(64 << 20, &image).unwrap();
    board.attach_virtio_gpu();
    board
        .attach_disk(Box::new(FileDisk::open(archive, true).unwrap()))
        .unwrap();
    let mut machine = Machine::new(board, true);
    let mut output = Vec::new();
    let markers = [
        b"virtio-gpu bars\n".as_slice(),
        b"virtio-gpu region\n",
        b"virtio-gpu overlay\n",
        b"virtio-gpu overlay moved\n",
        b"virtio-gpu overlay removed\n",
    ];
    let mut phase = 0;
    for _ in 0..256000 {
        let (steps, _) = machine.run(1024);
        output.extend(machine.bus.take_output());
        if output.ends_with(markers[phase]) {
            let frame = machine.bus.virtio_gpu().unwrap().screen();
            for (at, pixel) in frame.chunks_exact(4).enumerate() {
                let (x, y) = (at % 2560, at / 2560);
                let bar = (x / 320) as u8;
                let expected = if phase == 2 && x < 4 && (8..12).contains(&y) {
                    [0, 0, 128]
                } else if phase == 3 && x == 2559 && (8..12).contains(&y) {
                    [127, 127, 255]
                } else if phase >= 1 && (64..192).contains(&x) && (64..128).contains(&y) {
                    [255, 255, 0]
                } else {
                    [
                        0u8.wrapping_sub(bar & 1),
                        0u8.wrapping_sub((bar >> 1) & 1),
                        0u8.wrapping_sub((bar >> 2) & 1),
                    ]
                };
                assert_eq!(&pixel[..3], &expected, "pixel {x},{y}");
            }
            assert_eq!(frame.len(), 2560 * 1440 * 4);
            phase += 1;
            if phase == markers.len() {
                return;
            }
        }
        if steps < 1024 {
            break;
        }
    }
    panic!(
        "guest output {:?}, PC {:#x}",
        String::from_utf8_lossy(&output),
        machine.cpu.state.pc
    );
}

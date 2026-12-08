use super::*;
use crate::board::{Board, VIRTIO_GPU, VIRTIO_GPU_IRQ};
use crate::virtio::NEEDS_RESET;
use dcpu32_domain::ports::{Bus, Mode, Width};

fn read(board: &mut Board, address: u32) -> u32 {
    board.read(address, Width::Word, Mode::Kernel).unwrap()
}

fn write(board: &mut Board, address: u32, value: u32) {
    board
        .write(address, Width::Word, value, Mode::Kernel)
        .unwrap()
}

fn initialize(board: &mut Board, mode: Mode) {
    let mmio = |board: &mut Board, offset, value| {
        board
            .write(VIRTIO_GPU + offset, Width::Word, value, mode)
            .unwrap()
    };
    mmio(board, 0x070, 1);
    mmio(board, 0x070, 3);
    mmio(board, 0x024, 1);
    mmio(board, 0x020, 1);
    mmio(board, 0x070, 11);
    assert_eq!(board.read(VIRTIO_GPU + 0x070, Width::Word, mode), Ok(11));
    mmio(board, 0x070, 15);
}

fn queue_layout(board: &mut Board, mode: Mode, queue: u32, base: u32) {
    for (offset, value) in [
        (0x030, queue),
        (0x038, 8),
        (0x080, base),
        (0x090, base + 0x100),
        (0x0a0, base + 0x200),
    ] {
        board
            .write(VIRTIO_GPU + offset, Width::Word, value, mode)
            .unwrap();
    }
}

fn descriptor(board: &mut Board, slot: u32, address: u32, size: u32, flags: u16, next: u16) {
    write(board, slot, address);
    write(board, slot + 8, size);
    write(board, slot + 12, u32::from(flags) | u32::from(next) << 16);
}

#[test]
fn mmio_queue_scatter_gather_irq_ack_and_reset() {
    let mut board = Board::new(16 << 20, &[]).unwrap();
    assert_eq!(read(&mut board, VIRTIO_GPU), 0);
    board.attach_virtio_gpu();
    assert_eq!(read(&mut board, VIRTIO_GPU), 0x7472_6976);
    assert_eq!(read(&mut board, VIRTIO_GPU + 4), 2);
    assert_eq!(read(&mut board, VIRTIO_GPU + 8), 16);
    initialize(&mut board, Mode::Kernel);
    assert_eq!(
        board.write(VIRTIO_GPU + 0x070, Width::Word, 0, Mode::User),
        Err(BusError)
    );
    let base = 0x1000;
    queue_layout(&mut board, Mode::Kernel, 0, base);
    write(&mut board, VIRTIO_GPU + 0x044, 1);
    write(&mut board, 0xffff_000c, VIRTIO_GPU_IRQ);

    // One control command split over two readable and two writable descriptors.
    descriptor(&mut board, base, 0x2000, 4, 1, 1);
    descriptor(&mut board, base + 16, 0x3000, 20, 1, 2);
    descriptor(&mut board, base + 32, 0x4000, 24, 3, 3);
    descriptor(&mut board, base + 48, 0x5000, 384, 2, 0);
    write(&mut board, 0x2000, 0x0100); // GET_DISPLAY_INFO
    write(&mut board, base + 0x100, 1 << 16); // avail.idx=1, head=0
    write(&mut board, VIRTIO_GPU + 0x050, 0);
    assert_eq!(read(&mut board, base + 0x200), 1 << 16);
    assert_eq!(read(&mut board, base + 0x204), 0);
    assert_eq!(read(&mut board, base + 0x208), 408);
    assert_eq!(read(&mut board, 0x4000), 0x1101);
    assert_eq!(read(&mut board, 0x5008), 2560);
    assert_eq!(read(&mut board, 0x500c), 1440);
    assert_eq!(board.pending(), VIRTIO_GPU_IRQ);
    write(&mut board, 0xffff_0014, VIRTIO_GPU_IRQ); // level remains high until the source ACK
    assert_eq!(board.pending(), VIRTIO_GPU_IRQ);
    write(&mut board, VIRTIO_GPU + 0x064, 1);
    assert_eq!(board.pending(), 0);

    // A one-way cursor command on its own queue. Driver suppressed the used IRQ.
    let cursor = 0x6000;
    queue_layout(&mut board, Mode::Kernel, 1, cursor);
    write(&mut board, VIRTIO_GPU + 0x044, 1);
    descriptor(&mut board, cursor, 0x7000, 56, 0, 0);
    write(&mut board, 0x7000, 0x0301);
    write(&mut board, cursor + 0x100, (1 << 16) | 1);
    write(&mut board, VIRTIO_GPU + 0x050, 1);
    assert_eq!(read(&mut board, cursor + 0x200), 1 << 16);
    assert_eq!(read(&mut board, cursor + 0x208), 0);
    assert_eq!(board.pending(), 0);

    write(&mut board, VIRTIO_GPU + 0x070, 0);
    assert_eq!(read(&mut board, VIRTIO_GPU + 0x044), 0);
    assert_eq!(read(&mut board, VIRTIO_GPU + 0x070), 0);
    assert_eq!(read(&mut board, VIRTIO_GPU + 0x060), 0);
}

#[test]
fn invalid_features_and_queue_layout_do_not_activate() {
    let mut board = Board::new(16 << 20, &[]).unwrap();
    board.attach_virtio_gpu();
    write(&mut board, VIRTIO_GPU + 0x070, 3);
    write(&mut board, VIRTIO_GPU + 0x020, 1); // unoffered low feature
    write(&mut board, VIRTIO_GPU + 0x070, 11);
    assert_eq!(read(&mut board, VIRTIO_GPU + 0x070), 3);
    queue_layout(&mut board, Mode::Kernel, 0, 0x4000);
    write(&mut board, VIRTIO_GPU + 0x084, 1); // address above guest RAM
    assert_eq!(
        board.write(VIRTIO_GPU + 0x044, Width::Word, 1, Mode::Kernel),
        Err(BusError)
    );
    assert_eq!(read(&mut board, VIRTIO_GPU + 0x044), 0);
    write(&mut board, VIRTIO_GPU + 0x030, 2);
    assert_eq!(read(&mut board, VIRTIO_GPU + 0x034), 0);
}

#[test]
fn overlay_command_requires_the_negotiated_device_feature() {
    let mut board = Board::new(16 << 20, &[]).unwrap();
    board.attach_virtio_gpu();
    let feature = gpu::OVERLAY_FEATURE as u32;
    assert_eq!(read(&mut board, VIRTIO_GPU + 0x010) & feature, feature);
    for (enabled, status) in [(0, 0x1200), (feature, 0x1100)] {
        write(&mut board, VIRTIO_GPU + 0x070, 0);
        write(&mut board, VIRTIO_GPU + 0x024, 0);
        write(&mut board, VIRTIO_GPU + 0x020, enabled);
        initialize(&mut board, Mode::Kernel);
        let queue = 0x1000;
        queue_layout(&mut board, Mode::Kernel, 0, queue);
        write(&mut board, VIRTIO_GPU + 0x044, 1);
        descriptor(&mut board, queue, 0x2000, 68, 1, 1);
        descriptor(&mut board, queue + 16, 0x3000, 24, 2, 0);
        write(&mut board, 0x2000, 0x5000); // Hide plane 0.
        write(&mut board, queue + 0x100, 1 << 16);
        write(&mut board, VIRTIO_GPU + 0x050, 0);
        assert_eq!(read(&mut board, 0x3000), status);
    }
}

#[test]
fn move_overlay_cannot_be_negotiated_without_overlay() {
    let mut board = Board::new(16 << 20, &[]).unwrap();
    board.attach_virtio_gpu();
    let movement = gpu::MOVE_OVERLAY_FEATURE as u32;
    let overlay = gpu::OVERLAY_FEATURE as u32;
    assert_eq!(read(&mut board, VIRTIO_GPU + 0x010) & movement, movement);
    for (enabled, status) in [(movement, 3), (movement | overlay, 11)] {
        write(&mut board, VIRTIO_GPU + 0x070, 0);
        write(&mut board, VIRTIO_GPU + 0x070, 3);
        write(&mut board, VIRTIO_GPU + 0x024, 0);
        write(&mut board, VIRTIO_GPU + 0x020, enabled);
        write(&mut board, VIRTIO_GPU + 0x024, 1);
        write(&mut board, VIRTIO_GPU + 0x020, 1);
        write(&mut board, VIRTIO_GPU + 0x070, 11);
        assert_eq!(read(&mut board, VIRTIO_GPU + 0x070), status);
    }
}

#[test]
fn user_dma_cannot_reach_the_kernel_through_queue_or_descriptor_addresses() {
    let mut board = Board::new(USER_DMA_END, &[]).unwrap();
    board.attach_virtio_gpu();
    initialize(&mut board, Mode::User);
    queue_layout(&mut board, Mode::User, 0, 0x1000);
    assert_eq!(
        board.write(VIRTIO_GPU + 0x044, Width::Word, 1, Mode::User),
        Err(BusError)
    );

    let base = USER_DMA_START as u32;
    queue_layout(&mut board, Mode::User, 0, base);
    board
        .write(VIRTIO_GPU + 0x044, Width::Word, 1, Mode::User)
        .unwrap();
    descriptor(&mut board, base, base + 0x300, 24, 1, 1);
    descriptor(&mut board, base + 16, 0x1000, 408, 2, 0);
    write(&mut board, base + 0x300, 0x100);
    write(&mut board, base + 0x100, 1 << 16);
    board
        .write(VIRTIO_GPU + 0x050, Width::Word, 0, Mode::User)
        .unwrap();
    assert_eq!(read(&mut board, 0x1000), 0);
    assert_eq!(read(&mut board, base + 0x200), 0);
    assert_eq!(read(&mut board, VIRTIO_GPU + 0x070), 15 | NEEDS_RESET);
    assert_eq!(read(&mut board, VIRTIO_GPU + 0x060), 2);
}

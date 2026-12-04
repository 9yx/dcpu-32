use super::*;
use crate::virtio::Mmio;
use dcpu32_domain::ports::Mode;

const BASE: usize = 0x1000;

fn frame(seed: u8, length: usize) -> Vec<u8> {
    (0..length)
        .map(|index| seed.wrapping_add(index as u8))
        .collect()
}

fn put(ram: &mut [u8], address: usize, bytes: &[u8]) {
    ram[address..address + bytes.len()].copy_from_slice(bytes);
}

fn descriptor(
    ram: &mut [u8],
    base: usize,
    slot: usize,
    address: usize,
    length: usize,
    flags: u16,
    next: u16,
) {
    let at = base + 16 * slot;
    put(ram, at, &(address as u64).to_le_bytes());
    put(ram, at + 8, &(length as u32).to_le_bytes());
    put(ram, at + 12, &flags.to_le_bytes());
    put(ram, at + 14, &next.to_le_bytes());
}

fn submit(device: &mut Mmio<Net>, ram: &mut [u8], queue: u32, index: u16, head: u16) {
    let base = BASE + 0x400 * queue as usize;
    let at = base + 0x100;
    put(ram, at + 2, &index.to_le_bytes());
    put(
        ram,
        at + 4 + 2 * usize::from(index - 1),
        &head.to_le_bytes(),
    );
    device.write(0x050, queue, ram, Mode::User).unwrap();
}

fn used(ram: &[u8], queue: u32) -> (u16, u32, u32) {
    let at = BASE + 0x400 * queue as usize + 0x200;
    (
        u16::from_le_bytes(ram[at + 2..at + 4].try_into().unwrap()),
        u32::from_le_bytes(ram[at + 4..at + 8].try_into().unwrap()),
        u32::from_le_bytes(ram[at + 8..at + 12].try_into().unwrap()),
    )
}

fn configure(device: &mut Mmio<Net>, ram: &mut [u8]) {
    for (offset, value) in [(0x070, 1), (0x070, 3), (0x024, 1), (0x020, 1), (0x070, 11)] {
        device.write(offset, value, ram, Mode::User).unwrap();
    }
    assert_eq!(device.read(0x070, Mode::User), Ok(11));
    for queue in 0..2u32 {
        let base = BASE + 0x400 * queue as usize;
        for (offset, value) in [
            (0x030, queue),
            (0x038, 8),
            (0x080, base as u32),
            (0x090, (base + 0x100) as u32),
            (0x0a0, (base + 0x200) as u32),
        ] {
            device.write(offset, value, ram, Mode::User).unwrap();
        }
        put(ram, base + 0x100, &0u16.to_le_bytes());
        device.write(0x044, 1, ram, Mode::User).unwrap();
    }
    device.write(0x070, 15, ram, Mode::User).unwrap();
}

#[test]
fn transmit_queue_forwards_frames_to_the_host_link() {
    let mut ram = vec![0; 0x4000];
    let mut device = Mmio::new(Net::default(), BASE..0x4000);
    configure(&mut device, &mut ram);
    let base = BASE + 0x400;
    let payload = frame(7, 60);
    put(&mut ram, 0x2000, &[0; HEADER]);
    put(&mut ram, 0x2000 + HEADER, &payload);
    descriptor(&mut ram, base, 0, 0x2000, HEADER + payload.len(), 0, 0);
    submit(&mut device, &mut ram, 1, 1, 0);
    assert_eq!(device.device.transmit(), Some(payload.as_slice()));
    assert_eq!(used(&ram, 1), (1, 0, 0));
    assert_eq!(device.read(0x060, Mode::User), Ok(1));
    submit(&mut device, &mut ram, 1, 2, 0);
    assert_eq!(used(&ram, 1).0, 1);
    device.device.complete_transmit();
    device.poll(1, &mut ram);
    assert_eq!(used(&ram, 1).0, 2);
}

#[test]
fn receive_queue_delivers_host_frames_and_waits_for_input() {
    let mut ram = vec![0; 0x4000];
    let mut device = Mmio::new(Net::default(), BASE..0x4000);
    configure(&mut device, &mut ram);
    descriptor(&mut ram, BASE, 0, 0x3000, 2048, 2, 0);
    let host = frame(3, 100);
    assert!(device.device.receive(&host));
    submit(&mut device, &mut ram, 0, 1, 0);
    assert_eq!(used(&ram, 0), (1, 0, (HEADER + host.len()) as u32));
    assert_eq!(&ram[0x3000..0x3000 + HEADER], &[0; HEADER]);
    assert_eq!(
        &ram[0x3000 + HEADER..0x3000 + HEADER + host.len()],
        host.as_slice()
    );
    assert!(device.device.can_receive());
    assert_eq!(device.read(0x060, Mode::User), Ok(1));
    descriptor(&mut ram, BASE, 1, 0x3800, 2048, 2, 0);
    submit(&mut device, &mut ram, 0, 2, 1);
    assert_eq!(used(&ram, 0).0, 1);
}

#[test]
fn descriptors_outside_the_user_aperture_are_rejected() {
    let mut ram = vec![0; 0x4000];
    let mut device = Mmio::new(Net::default(), BASE..0x4000);
    configure(&mut device, &mut ram);
    descriptor(&mut ram, BASE, 0, 0x100, 64, 2, 0);
    submit(&mut device, &mut ram, 0, 1, 0);
    assert_eq!(device.read(0x070, Mode::User), Ok(15 | 64));
    assert_eq!(used(&ram, 0).0, 0);
}

#[test]
fn identity_features_and_config() {
    let mut ram = vec![0; 0x4000];
    let mut device = Mmio::new(Net::default(), BASE..0x4000);
    assert_eq!(device.read(0x000, Mode::Kernel), Ok(0x7472_6976));
    assert_eq!(device.read(0x008, Mode::Kernel), Ok(1));
    assert_eq!(device.read(0x010, Mode::Kernel), Ok(1 << 5));
    device.write(0x014, 1, &mut ram, Mode::Kernel).unwrap();
    assert_eq!(device.read(0x010, Mode::Kernel), Ok(1));
    assert_eq!(device.read_width(0x100, Width::Word, Mode::Kernel), Ok(2));
    assert_eq!(
        device.read_width(0x104, Width::Half, Mode::Kernel),
        Ok(0x0200)
    );
    assert_eq!(
        device.read_width(0x106, Width::Byte, Mode::Kernel),
        Err(BusError)
    );
    assert_eq!(Net::ID, 1);
    assert_eq!(Net::QUEUES, 2);
}

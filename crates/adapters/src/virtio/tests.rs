use super::*;

struct Receiver {
    packet: Option<Vec<u8>>,
    selector: u8,
}

impl Device for Receiver {
    const ID: u32 = 18;
    const QUEUES: usize = 1;

    fn features(&self) -> u64 {
        1 << 5
    }

    fn reset(&mut self) {
        self.packet = None;
        self.selector = 0;
    }

    fn read_config(&self, offset: u32, width: Width) -> Result<u32, BusError> {
        if (offset, width) == (1, Width::Byte) {
            Ok(self.selector.into())
        } else {
            Err(BusError)
        }
    }

    fn write_config(&mut self, offset: u32, width: Width, value: u32) -> Result<(), BusError> {
        if (offset, width) != (1, Width::Byte) {
            return Err(BusError);
        }
        self.selector = value as u8;
        Ok(())
    }

    fn command(
        &mut self,
        q: usize,
        input: &[u8],
        capacity: usize,
        _: &[u8],
        _: usize,
        features: u64,
    ) -> Result<Option<Vec<u8>>, ()> {
        assert_eq!((q, input.len(), features), (0, 0, (1 << 32) | (1 << 5)));
        if self.packet.as_ref().is_some_and(|p| p.len() > capacity) {
            return Err(());
        }
        Ok(self.packet.take())
    }
}

fn receiver() -> Mmio<Receiver> {
    Mmio::new(
        Receiver {
            packet: None,
            selector: 0,
        },
        0x1000..0x2000,
    )
}

fn configure(rx: &mut Mmio<Receiver>, ram: &mut [u8]) {
    for (offset, value) in [
        (0x70, 1),
        (0x70, 3),
        (0x20, 1 << 5),
        (0x24, 1),
        (0x20, 1),
        (0x70, 11),
        (0x38, 4),
        (0x80, 0x1000),
        (0x90, 0x1100),
        (0xa0, 0x1200),
        (0x44, 1),
        (0x70, 15),
    ] {
        rx.write(offset, value, ram, Mode::User).unwrap();
    }
}

#[test]
fn config_fields_and_feature_pages_belong_to_the_selected_device() {
    let mut rx = receiver();
    let mut ram = vec![0; 0x4000];
    assert_eq!(rx.read(0x08, Mode::User), Ok(18));
    assert_eq!(rx.read(0x10, Mode::User), Ok(1 << 5));
    rx.write(0x14, 1, &mut ram, Mode::User).unwrap();
    assert_eq!(rx.read(0x10, Mode::User), Ok(1));
    rx.write_width(0x101, Width::Byte, 42, &mut ram, Mode::User)
        .unwrap();
    assert_eq!(rx.read_width(0x101, Width::Byte, Mode::User), Ok(42));
    assert_eq!(rx.read_width(0x101, Width::Half, Mode::User), Err(BusError));
    assert_eq!(rx.read_width(0x34, Width::Half, Mode::User), Err(BusError));
    configure(&mut rx, &mut ram);
    rx.config_changed();
    assert_eq!(rx.read(0xfc, Mode::User), Ok(1));
    assert_eq!(rx.read(0x60, Mode::User), Ok(2));
    rx.write(0x70, 0, &mut ram, Mode::User).unwrap();
    assert_eq!(rx.read_width(0x101, Width::Byte, Mode::User), Ok(0));
    assert!(!rx.irq());
}

#[test]
fn deferred_receive_retains_the_head_until_input_and_checks_the_same_dma_window() {
    let mut rx = receiver();
    let mut ram = vec![0; 0x4000];
    configure(&mut rx, &mut ram);
    ram[0x1000..0x1008].copy_from_slice(&0x1300u64.to_le_bytes());
    ram[0x1008..0x100c].copy_from_slice(&8u32.to_le_bytes());
    ram[0x100c..0x100e].copy_from_slice(&2u16.to_le_bytes()); // writable queue descriptor
    ram[0x1102] = 1;
    rx.write(0x50, 0, &mut ram, Mode::User).unwrap();
    assert_eq!(ram[0x1202], 0);
    assert!(!rx.irq());
    rx.device.packet = Some(vec![1, 2, 3]);
    rx.poll(0, &mut ram);
    assert_eq!(&ram[0x1300..0x1304], &[1, 2, 3, 0]);
    assert_eq!(ram[0x1202], 1);
    assert_eq!(ram[0x1208], 3);
    assert_eq!(rx.read(0x60, Mode::User), Ok(1));
    rx.write(0x64, 1, &mut ram, Mode::User).unwrap();

    // A receive posted after the first completion points into another device's aperture.
    ram[0x1000..0x1008].copy_from_slice(&0x3000u64.to_le_bytes());
    ram[0x1102] = 2;
    rx.device.packet = Some(vec![4]);
    rx.poll(0, &mut ram);
    assert_eq!(ram[0x3000], 0);
    assert_eq!(ram[0x1202], 1);
    assert_eq!(rx.read(0x60, Mode::User), Ok(2));
    assert_eq!(rx.read(0x70, Mode::User), Ok(15 | NEEDS_RESET));
}

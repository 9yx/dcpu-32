use dcpu32_win_user::comm::{build_comm_dcb, DeviceControlBlock};

#[test]
fn serial_fields_follow_oem_token_order() {
    let mut dcb = DeviceControlBlock::default();
    assert_eq!(build_comm_dcb(b"com9: 110,,,,p,unused\0suffix", &mut dcb), 0);
    assert_eq!((dcb.id, dcb.baud_rate, dcb.parity, dcb.byte_size, dcb.stop_bits), (8, 110, 2, 7, 2));
    assert_eq!((dcb.flags, dcb.xon_limit, dcb.xoff_limit), (1, 10, 10));
    assert_eq!((dcb.rls_timeout, dcb.cts_timeout, dcb.dsr_timeout), (u32::MAX, u32::MAX, u32::MAX));
    for (prefix, rate) in [(b"11", 110), (b"15", 150), (b"30", 300), (b"50", 600),
                            (b"12", 1200), (b"24", 2400), (b"48", 4800), (b"96", 9600)] {
        let mut settings = *b"COM2:00ignored,odd,8,2";
        settings[5..7].copy_from_slice(prefix);
        assert_eq!(build_comm_dcb(&settings, &mut dcb), 0);
        assert_eq!((dcb.id, dcb.baud_rate, dcb.parity, dcb.byte_size, dcb.stop_bits), (1, rate, 1, 8, 2));
        assert_eq!(dcb.cts_timeout, 0);
    }
}

#[test]
fn parallel_device_uses_fixed_configuration() {
    let mut dcb = DeviceControlBlock::default();
    for (name, id) in [(&b"LPT3:bad"[..], 130), (b"prn", 128)] {
        assert_eq!(build_comm_dcb(name, &mut dcb), 0);
        assert_eq!((dcb.id, dcb.baud_rate, dcb.parity, dcb.byte_size, dcb.stop_bits), (id, 9600, 0, 8, 1));
    }
}

#[test]
fn omitted_and_rejected_fields_leave_observable_state() {
    let mut dcb = DeviceControlBlock::default();
    assert_eq!(build_comm_dcb(b"AUX:96,e,", &mut dcb), 0);
    assert_eq!((dcb.parity, dcb.byte_size), (0, 0));
    assert_eq!(build_comm_dcb(b"COM2:9600,o,6", &mut dcb), -1);
    assert_eq!((dcb.id, dcb.baud_rate, dcb.parity, dcb.byte_size), (1, 9600, 1, 0));
    assert_eq!(build_comm_dcb(b"COM3:600", &mut dcb), -1);
    assert_eq!(dcb, DeviceControlBlock { id: 2, ..Default::default() });
    assert_eq!(build_comm_dcb(b"LPT4", &mut dcb), -1);
    assert_eq!(dcb, DeviceControlBlock::default());
}

#[test]
fn open_ports_preserve_oem_driver_counts_and_single_byte_pushback() {
    use dcpu32_win_user::comm::{CommDevice, CommPorts};
    struct Device { input: std::vec::IntoIter<i8>, writes: usize }
    impl CommDevice for Device {
        fn receive(&mut self) -> i8 { self.input.next().unwrap_or(0) }
        fn transmit(&mut self, _: u8) -> bool {
            self.writes += 1;
            self.writes < 3
        }
    }
    let mut ports = CommPorts::new();
    let bind = |dcb: &DeviceControlBlock, rx, tx| {
        assert_eq!((rx, tx), (24, 32));
        assert_eq!((dcb.id, dcb.parity, dcb.byte_size), (1, 2, 7));
        Ok(Device { input: vec![65, -1, 66, 0].into_iter(), writes: 0 })
    };
    assert_eq!(ports.open_comm(b"COM22", 0, 0, |_, _, _| panic!()), -1);
    assert_eq!(ports.open_comm(b"COM2", 24, 32, |_, _, _| Err(-4)), -4);
    assert_eq!(ports.open_comm(b"com2:", 24, 32, bind), 1);
    assert_eq!(ports.open_comm(b"COM2", 0, 0, |_, _, _| panic!()), -2);
    assert_eq!(ports.unget_comm_char(1, 255), 0);
    assert_eq!(ports.unget_comm_char(1, 7), -1);
    assert_eq!(ports.read_comm(1, &mut []), 0);
    let mut bytes = [0; 4];
    assert_eq!(ports.read_comm(1, &mut bytes), -2);
    assert_eq!(bytes, [255, 65, 0, 0]);
    assert_eq!(ports.read_comm(1, &mut bytes), 1);
    assert_eq!(bytes[0], 66);
    assert_eq!(ports.write_comm(1, b"abc"), -2);
    assert_eq!(ports.unget_comm_char(1, 0), 0);
    assert_eq!(ports.close_comm(1), 0);
    assert_eq!(ports.close_comm(1), -1);
    assert_eq!(ports.unget_comm_char(1, 2), -1);
    assert_eq!(ports.write_comm(1, b""), -1);
    assert_eq!(ports.read_comm(1, &mut bytes), 0);
    assert_eq!(ports.open_comm(b"COM2", 24, 32, bind), 1);
    assert_eq!(ports.read_comm(1, &mut bytes[..1]), 1);
    assert_eq!(bytes[0], 0);
    assert_eq!(ports.open_comm(b"LPT2:", 0, 0, |dcb, _, _| {
        assert_eq!((dcb.id, dcb.parity, dcb.byte_size), (129, 0, 8));
        Ok(Device { input: vec![1].into_iter(), writes: 0 })
    }), 129);
    assert_eq!(ports.unget_comm_char(129, 1), -1);
    assert_eq!(ports.read_comm(129, &mut bytes), 0);
    assert_eq!(ports.write_comm(129, b"x"), 1);
}

#[test]
fn flushing_one_queue_preserves_pushback_and_parallel_driver_errors() {
    use dcpu32_win_user::comm::{CommDevice, CommPorts, CommQueue, CE_MODE};
    struct Device { input: i8, output_full: bool }
    impl CommDevice for Device {
        fn receive(&mut self) -> i8 { core::mem::take(&mut self.input) }
        fn transmit(&mut self, _: u8) -> bool { !core::mem::replace(&mut self.output_full, true) }
        fn flush_queue(&mut self, queue: CommQueue) -> u32 {
            match queue {
                CommQueue::Input => self.input = 0,
                CommQueue::Output => self.output_full = false,
            }
            self.pending_errors()
        }
        fn set_output_suspended(&mut self, suspend: bool) -> u32 {
            self.output_full = suspend;
            self.pending_errors()
        }
        fn pending_errors(&self) -> u32 { 4 }
    }
    let bind = |_: &DeviceControlBlock, _, _| Ok(Device { input: 65, output_full: true });
    let mut ports = CommPorts::new();
    assert_eq!(ports.flush_comm(42, 0), CE_MODE);
    assert_eq!(ports.flush_comm(0, 0), CE_MODE);
    assert_eq!(ports.open_comm(b"COM1", 1, 1, bind), 0);
    assert_eq!(ports.unget_comm_char(0, 255), 0);
    assert_eq!(ports.flush_comm(0, 257), 4);
    let mut bytes = [0; 2];
    assert_eq!(ports.read_comm(0, &mut bytes), 1);
    assert_eq!(bytes, [255, 0]);
    assert_eq!(ports.write_comm(0, b"A"), 0);
    assert_eq!(ports.flush_comm(0, 2), 4);
    assert_eq!(ports.write_comm(0, b"A"), 1);
    assert_eq!(ports.escape_comm_function(0, 258), 4);
    assert_eq!(ports.write_comm(0, b"A"), 1);
    assert_eq!(ports.escape_comm_function(0, 1), 4);
    assert_eq!(ports.write_comm(0, b"A"), 0);
    assert_eq!(ports.escape_comm_function(0, 7), 4);
    assert_eq!(ports.escape_comm_function(0, 3), CE_MODE);
    assert_eq!(ports.open_comm(b"LPT1", 0, 0, bind), 128);
    assert_eq!(ports.escape_comm_function(128, 2), 4);
    assert_eq!(ports.escape_comm_function(128, 7), CE_MODE);
    assert_eq!(ports.flush_comm(128, 0), 4);
    assert_eq!(ports.write_comm(128, b"A"), 0);
}

#[test]
fn status_acknowledges_driver_errors_and_counts_pushback_without_consuming_it() {
    use dcpu32_win_user::comm::{CommDevice, CommPorts, CommStatus, CE_MODE};
    struct Device(u32);
    impl CommDevice for Device {
        fn receive(&mut self) -> i8 { 0 }
        fn transmit(&mut self, _: u8) -> bool { true }
        fn take_status(&mut self, id: u8, out: &mut CommStatus) -> u32 {
            assert_eq!(id, 0);
            *out = CommStatus { flags: 8, input_bytes: 3, output_bytes: 2 };
            core::mem::take(&mut self.0)
        }
    }
    let mut ports = CommPorts::new();
    let mut status = CommStatus::default();
    assert_eq!(ports.get_comm_error(0, &mut status), CE_MODE);
    assert_eq!(ports.open_comm(b"COM1", 0, 0, |_, _, _| Ok(Device(0x10))), 0);
    assert_eq!(ports.unget_comm_char(0, 0), 0);
    assert_eq!(ports.get_comm_error(0, &mut status), 0x10);
    assert_eq!(status, CommStatus { flags: 8, input_bytes: 4, output_bytes: 2 });
    assert_eq!(ports.get_comm_error(0, &mut status), 0);
    assert_eq!(status.input_bytes, 4);
    assert_eq!(ports.read_comm(0, &mut [0]), 1);
    assert_eq!(ports.get_comm_error(0, &mut status), 0);
    assert_eq!(status.input_bytes, 3);
}

#[test]
fn break_controls_observe_oem_serial_port_asymmetry() {
    use dcpu32_win_user::comm::{CommDevice, CommPorts, CE_MODE};
    use std::cell::Cell;
    struct Line<'a>(&'a Cell<bool>);
    impl CommDevice for Line<'_> {
        fn receive(&mut self) -> i8 { 0 }
        fn transmit(&mut self, _: u8) -> bool { true }
        fn pending_errors(&self) -> u32 { 16 }
        fn set_break_line(&mut self, asserted: bool) -> u32 {
            self.0.set(asserted);
            self.pending_errors()
        }
    }
    for (name, id) in [(b"COM1", 0), (b"COM2", 1), (b"COM3", 2), (b"LPT3", 130)] {
        let line = Cell::new(false);
        let mut ports = CommPorts::new();
        assert_eq!(ports.open_comm(name, 0, 0, |_, _, _| Ok(Line(&line))), id as i32);
        let status = if id == 2 { CE_MODE } else { 16 };
        assert_eq!(ports.set_comm_break(0x100 | id), status);
        assert_eq!(line.get(), id <= 1);
        assert_eq!(ports.clear_comm_break(id), status);
        assert_eq!(line.get(), id == 1);
        assert_eq!(ports.close_comm(id), 0);
        assert_eq!(ports.clear_comm_break(id), CE_MODE);
    }
}

#[test]
fn event_reference_observes_driver_updates_and_selective_acknowledgement() {
    use dcpu32_win_user::comm::{CommDevice, CommPorts, CE_MODE};
    use core::sync::atomic::Ordering::Relaxed;
    struct Device;
    impl CommDevice for Device {
        fn receive(&mut self) -> i8 { 0 }
        fn transmit(&mut self, _: u8) -> bool { true }
    }
    let ports = CommPorts::<Device>::new();
    let live = ports.set_comm_event_mask(0x101, 0x8000_0007).unwrap();
    ports.record_comm_events(1, 0x8000_000b);
    assert_eq!(live.load(Relaxed), 0x8000_0003);
    assert_eq!(ports.get_comm_event_mask(1, 2), 0x8000_0003);
    assert_eq!(live.load(Relaxed), 0x8000_0001);
    assert!(core::ptr::eq(live, ports.set_comm_event_mask(1, 6).unwrap()));
    assert_eq!(ports.get_comm_event_mask(1, 0), 0x8000_0001);
    ports.record_comm_events(1, 4);
    assert_eq!(live.load(Relaxed), 4);
    for id in [0, 128, 129, 130] {
        assert_eq!(ports.set_comm_event_mask(id, 1).unwrap().load(Relaxed), 0);
    }
    assert!(ports.set_comm_event_mask(2, 1).is_none());
    assert_eq!(ports.get_comm_event_mask(2, 0), CE_MODE);
}

#[test]
fn priority_char_uses_serial_driver_or_parallel_byte_output() {
    use dcpu32_win_user::comm::{CommDevice, CommPorts, CE_MODE, CE_TXFULL};
    struct Device { priority: Option<u8> }
    impl CommDevice for Device {
        fn receive(&mut self) -> i8 { 0 }
        fn transmit(&mut self, byte: u8) -> bool { assert_eq!(byte, 0xfe); true }
        fn pending_errors(&self) -> u32 { 16 }
        fn transmit_priority(&mut self, byte: u8) -> u32 {
            assert_eq!(byte, 0xff);
            if self.priority.is_some() { return CE_TXFULL; }
            self.priority = Some(byte);
            0
        }
    }
    let mut ports = CommPorts::new();
    for (name, id) in [(b"COM2", 1), (b"LPT1", 128), (b"COM3", 2)] {
        assert_eq!(ports.open_comm(name, 0, 0, |_, _, _| Ok(Device { priority: None })), id);
    }
    assert_eq!(ports.transmit_comm_char(257, 0x1ff), 0);
    assert_eq!(ports.transmit_comm_char(1, 255), CE_TXFULL);
    assert_eq!(ports.transmit_comm_char(128, 0x1fe), 16);
    assert_eq!(ports.transmit_comm_char(2, 0), CE_MODE);
}

#[test]
fn serial_state_checks_framing_before_baud_and_keeps_oem_rate_range() {
    let mut state = DeviceControlBlock { byte_size: 4, parity: 0, flags: 7, ..Default::default() };
    assert_eq!(state.validate_serial_state(), Err(-11));
    assert_eq!(state.flags, 3);
    state.byte_size = 7;
    for rate in [50, 1234, 19200] {
        state.baud_rate = rate;
        assert_eq!(state.validate_serial_state(), Ok(()));
    }
    for rate in [49, 19201, u32::MAX] {
        state.baud_rate = rate;
        assert_eq!(state.validate_serial_state(), Err(-12));
    }
    state.byte_size = 8;
    state.parity = 2;
    state.flags = 7;
    assert_eq!(state.validate_serial_state(), Err(-11));
    assert_eq!(state.flags, 7);
}

#[test]
fn software_flow_directions_follow_independent_driver_bits() {
    for (flags, receive, send) in [
        (0, false, false),
        (0x0001, true, false),
        (0x0200, false, true),
        (0x0201, true, true),
        (0x2201, true, false),
        (0x4201, true, false),
    ] {
        let dcb = DeviceControlBlock { flags, ..Default::default() };
        assert_eq!((dcb.recognizes_xon_xoff(), dcb.sends_xon_xoff()), (receive, send));
    }
}

#[test]
fn escape_modem_commands_dispatch_only_to_supported_serial_ports() {
    use dcpu32_win_user::comm::{CommDevice, CommModemLine, CommPorts, CE_MODE};

    struct Device;
    impl CommDevice for Device {
        fn receive(&mut self) -> i8 { 0 }
        fn transmit(&mut self, _: u8) -> bool { true }
        fn set_modem_line(&mut self, line: CommModemLine, asserted: bool) -> u32 {
            match (line, asserted) {
                (CommModemLine::Rts, true) => 3,
                (CommModemLine::Rts, false) => 4,
                (CommModemLine::Dtr, true) => 5,
                (CommModemLine::Dtr, false) => 6,
            }
        }
    }

    let mut ports = CommPorts::new();
    assert_eq!(ports.open_comm(b"COM2", 16, 16, |_, _, _| Ok(Device)), 1);
    assert_eq!(ports.open_comm(b"COM3", 16, 16, |_, _, _| Ok(Device)), 2);
    for command in 3..=6 {
        assert_eq!(ports.escape_comm_function(1, command | 0x100), command);
        assert_eq!(ports.escape_comm_function(2, command), CE_MODE);
    }
}

#[test]
fn modem_timeouts_preserve_the_oem_ready_and_refused_exits() {
    use dcpu32_win_user::comm::{ModemWriteDecision::{Ready, Refuse, Wait}, ModemWriteTimeouts};

    let dcb = DeviceControlBlock {
        cts_timeout: 3,
        dsr_timeout: u32::MAX,
        rls_timeout: 7,
        ..Default::default()
    };
    let timeouts = ModemWriteTimeouts::from_dcb(&dcb);
    assert!(!ModemWriteTimeouts::default().enabled());
    assert_eq!(timeouts.begin(0).sample(0xb0, 0), Ready);
    let mut cts = timeouts.begin(0);
    assert_eq!(cts.sample(0xa0, 2999), Wait);
    assert_eq!(cts.sample(0xa0, 3000), Refuse);
    let mut dsr = timeouts.begin(0);
    assert_eq!(dsr.sample(0x90, 100000), Wait);
    assert_eq!(dsr.sample(0xb0, 101000), Ready);
    let mut dcd = timeouts.begin(0);
    assert_eq!(dcd.sample(0x30, 0), Wait);
    assert_eq!(dcd.sample(0xb0, 1000), Refuse);
    assert_eq!(timeouts.begin(1000).sample(0xb0, 1000), Ready);
}

#[test]
fn uart_register_configuration_uses_oem_frame_encoding() {
    let mut dcb = DeviceControlBlock::default();
    assert_eq!(build_comm_dcb(b"COM1:9600,E,7,1", &mut dcb), 0);
    assert_eq!(dcb.uart_configuration(), 0x0c1e);
    dcb.baud_rate = 2400;
    assert_eq!(dcb.uart_configuration(), 0x301e);
    dcb.parity = 0;
    dcb.byte_size = 8;
    dcb.stop_bits = 0;
    assert_eq!(dcb.uart_configuration(), 0x3003);
}

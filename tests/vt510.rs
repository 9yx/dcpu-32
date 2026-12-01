//! Exercise both directions of the actual development supervisor's UART service.
use dcpu32::{
    assembler::{assemble, assemble_at},
    cpu::RunState,
    user::{executable, load, PROGRAM_BASE},
};
use dcpu32_vt510::{Key, Rendition, Terminal};

#[test]
fn guest_uses_vt52_display_keyboard_and_mode_switch_over_uart() {
    let queries = b"\x1b[?2l\x9b\xd9\xa2\xa4\xd8\x9b\xda";
    let reply = b"\x1b/Z\x1bA";
    let bytes = |data: &[u8]| {
        data.iter()
            .chain(&[0])
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(",")
    };
    let program = format!(
        r#"
        LA I,query
    send:
        LDBU B,[I]
        BEQ B,ZERO,read
        ADDI I,I,1
        LI EX,1
        SYS
        JMP send
    read:
        LA I,reply
    check:
        LDBU J,[I]
        BEQ J,ZERO,finish
        ADDI I,I,1
        LI EX,2
        SYS
        BNE B,J,bad
        JMP check
    finish:
        LI B,27
        LI EX,1
        SYS
        LI B,60
        LI EX,1
        SYS
        LI EX,0
        SYS
    bad:
        JMP bad
    query: .byte {}
    reply: .byte {}
    "#,
        bytes(queries),
        bytes(reply)
    );
    let elf = executable(&assemble_at(&program, PROGRAM_BASE).unwrap()).unwrap();
    let handler = assemble(include_str!("../examples/handler.s")).unwrap();
    let mut machine = load(16 << 20, &handler, &elf, &[], &[], true).unwrap();
    let mut terminal = Terminal::default();

    machine.run(4000);
    assert_eq!(machine.cpu.state.run, RunState::Waiting);
    let report = terminal.feed(&machine.bus.take_output());
    assert_eq!(terminal.screen().cell(2, 4).unwrap().ch, 'X');
    let key = terminal.encode_key(Key::Up);
    for byte in report.into_iter().chain(key) {
        machine.bus.receive(byte);
    }
    machine.run(4000);
    assert_eq!(machine.cpu.state.run, RunState::Halted);
    terminal.feed(&machine.bus.take_output());
    assert_eq!(terminal.encode_key(Key::Up), b"\x1b[A");
    assert_eq!(terminal.feed(b"\x1b[c"), b"\x1b[?1;0c");
}

#[test]
fn guest_reads_terminal_report_and_a_key_after_wfi() {
    // Keep the register ABI the same as a Rust guest's dev::write/read_byte.
    let program = r#"
        LA I, query
    send:
        LDBU B,[I]
        BEQ B,ZERO,expect
        ADDI I,I,1
        LI EX,1
        SYS
        JMP send
    expect:
        LA I, report
    check:
        LDBU J,[I]
        BEQ J,ZERO,key
        ADDI I,I,1
        LI EX,2
        SYS
        BNE B,J,bad
        JMP check
    key:
        LI EX,2
        SYS
        ADDI B,B,-32
        LI EX,1
        SYS
        LI EX,0
        SYS
    bad:
        JMP bad
    query: .byte 27,91,55,43,112,27,99,27,91,54,49,34,112,27,91,34,118,27,91,63,54,110,27,91,54,110
           .byte 27,91,54,50,59,49,34,112,65,66,67,27,91,52,59,55,72
           .byte 27,91,50,36,126,27,91,49,36,125,79,75,27,91,48,36,125
           .byte 27,91,54,110,27,91,63,54,110,27,91,34,118
           .byte 27,91,49,55,59,49,59,49,59,49,59,49,59,51,42,121,0
    report: .byte 27,91,55,42,113,19,17,27,91,49,59,49,82
            .byte 27,91,52,59,55,82,27,91,52,59,55,59,49,82
            .byte 27,91,50,52,59,56,48,59,49,59,49,59,49,59,34,119
            .byte 27,80,49,55,33,126,70,70,51,65,27,92,0
    "#;
    let elf = executable(&assemble_at(program, PROGRAM_BASE).unwrap()).unwrap();
    let handler = assemble(include_str!("../examples/handler.s")).unwrap();
    let mut machine = load(16 << 20, &handler, &elf, &[], &[], true).unwrap();
    let mut tty = Terminal::default();
    machine.run(4000);
    assert_eq!(machine.cpu.state.run, RunState::Waiting);
    let reply = tty.feed(&machine.bus.take_output());
    assert_eq!(reply, b"\x1b[7*q\x13\x11\x1b[1;1R\x1b[4;7R\x1b[4;7;1R\x1b[24;80;1;1;1;\"w\x1bP17!~FF3A\x1b\\");
    assert_eq!(tty.display().cell(24, 0).ch, 'O');
    assert_eq!(tty.display().cell(24, 1).ch, 'K');
    for byte in reply {
        machine.bus.receive(byte);
    }
    machine.run(4000);
    assert_eq!(machine.cpu.state.run, RunState::Waiting);
    for byte in tty.encode_key(Key::Character('q')) {
        machine.bus.receive(byte);
    }
    machine.run(4000);
    assert_eq!(machine.cpu.state.run, RunState::Halted);
    let output = machine.bus.take_output();
    assert_eq!(output, b"Q");
    tty.feed(&output);
    assert_eq!(tty.screen().cell(3, 6).unwrap().ch, 'Q');
}

#[test]
fn guest_round_trips_vt510_cursor_state_over_uart() {
    let setup = b"\x1b[2 P\x1b[3;12r\x1b[?69h\x1b[4;10s\x1b[?6h\x1b[?7h\x1b[2;7H\x1b[1;4;5;7m\x1b[1\"q\x1b*0\x1b/MX\x1bN\x1b[1$w";
    let mutate = b"\x1b[3 P\x1b[?6l\x1b[22;5H\x1b[0m\x1b[0\"q\x1b*B\x1b/A";
    let report = b"\x1bP1$u4;10;2;O;A;K;0;2;H;BB0M\x1b\\";
    let script = setup
        .iter()
        .chain(mutate)
        .chain(&[0])
        .map(u8::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let program = format!(
        r#"
        LA I, script
    send:
        LDBU B,[I]
        BEQ B,ZERO,replay
        ADDI I,I,1
        LI EX,1
        SYS
        JMP send
    replay:
        LI I,0
        LI J,{}
        LI Z,4
    receive:
        LI EX,2
        SYS
        BNE I,Z,echo
        LI B,116
    echo:
        LI EX,1
        SYS
        ADDI I,I,1
        BNE I,J,receive
        LI B,113
        LI EX,1
        SYS
        LI EX,0
        SYS
    script: .byte {script}
    "#,
        report.len()
    );
    let elf = executable(&assemble_at(&program, PROGRAM_BASE).unwrap()).unwrap();
    let handler = assemble(include_str!("../examples/handler.s")).unwrap();
    let mut machine = load(16 << 20, &handler, &elf, &[], &[], true).unwrap();
    let mut tty = Terminal::default();
    machine.run(4000);
    assert_eq!(machine.cpu.state.run, RunState::Waiting);
    let reply = tty.feed(&machine.bus.take_output());
    assert_eq!(reply, report);
    assert_eq!(tty.screen().active_page(), 3);
    for (index, byte) in reply.into_iter().enumerate() {
        machine.bus.receive(byte);
        machine.run(4000);
        let expected = if index + 1 == report.len() {
            RunState::Halted
        } else {
            RunState::Waiting
        };
        assert_eq!(machine.cpu.state.run, expected);
        assert!(tty.feed(&machine.bus.take_output()).is_empty());
    }
    assert_eq!(tty.screen().active_page(), 2);
    assert_eq!(tty.feed(b"\x1b[6n"), b"\x1b[3;2R");
    let cell = tty.screen().cell(4, 3).unwrap();
    assert_eq!(cell.ch, '─');
    assert_eq!(
        cell.rendition,
        Rendition {
            bold: true,
            underline: true,
            blink: true,
            inverse: true,
            protected: true,
            ..Rendition::default()
        }
    );
}

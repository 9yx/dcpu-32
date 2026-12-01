//! Exercise both directions of the actual development supervisor's UART service.
use dcpu32::{
    assembler::{assemble, assemble_at},
    cpu::RunState,
    user::{executable, load, PROGRAM_BASE},
};
use dcpu32_vt510::{Key, Terminal};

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
    query: .byte 27,91,52,59,55,72
           .byte 27,91,50,36,126,27,91,49,36,125,79,75,27,91,48,36,125
           .byte 27,91,54,110,27,91,34,118,0
    report: .byte 27,91,52,59,55,82
            .byte 27,91,50,52,59,56,48,59,49,59,49,59,49,59,34,119,0
    "#;
    let elf = executable(&assemble_at(program, PROGRAM_BASE).unwrap()).unwrap();
    let handler = assemble(include_str!("../examples/handler.s")).unwrap();
    let mut machine = load(16 << 20, &handler, &elf, &[], &[], true).unwrap();
    let mut tty = Terminal::default();
    machine.run(4000);
    assert_eq!(machine.cpu.state.run, RunState::Waiting);
    let reply = tty.feed(&machine.bus.take_output());
    assert_eq!(reply, b"\x1b[4;7R\x1b[24;80;1;1;1;\"w");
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

use dcpu32::assembler::{assemble, assemble_at};
use dcpu32::cpu::RunState;
use dcpu32::user::{executable, load, PROGRAM_BASE};

#[test]
fn static_user_program_reads_argv_and_calls_guest_supervisor() {
    let app = assemble_at(include_str!("../examples/argv.s"), PROGRAM_BASE).unwrap();
    let elf = executable(&app).unwrap();
    let handler = assemble(include_str!("../examples/handler.s")).unwrap();
    for cached in [true, false] {
        for first in ["p", "pr", "pro", "prog"] {
            let argv = [first.to_owned(), "Q".into()];
            let mut machine =
                load(16 << 20, &handler, &elf, &argv, &["K=V".into()], cached).unwrap();
            let (steps, retired) = machine.run(100);
            assert_eq!(steps, retired, "the sample must not fault");
            assert_eq!(machine.bus.take_output(), b"Q");
            assert_eq!(machine.cpu.state.run, RunState::Halted);
            assert_eq!(machine.cpu.state.cause, 1);
        }
    }
}

#[test]
fn launch_data_cannot_overwrite_an_application_segment() {
    let mut elf = executable(&[0; 4]).unwrap();
    // Request a valid RX segment at precisely the extra launch block page.
    elf[24..28].copy_from_slice(&0x80000000u32.to_le_bytes());
    elf[60..64].copy_from_slice(&0x80000000u32.to_le_bytes());
    assert!(load(16 << 20, &[0; 4], &elf, &[], &[], true).is_err());
}

#[test]
fn user_stack_grows_independently_of_entry_data() {
    let app = assemble_at(
        "ADDI SP,SP,-16\nSTW ZERO,[SP]\nSTW ZERO,[SP+4]\nLDW A,[A+4]\nSYS",
        PROGRAM_BASE,
    )
    .unwrap();
    let mut m = load(
        16 << 20,
        &assemble("HALT").unwrap(),
        &executable(&app).unwrap(),
        &["prog".into()],
        &[],
        true,
    )
    .unwrap();
    assert_eq!(m.run(20), (6, 6));
    assert_eq!(m.cpu.state.reg(0), 1);
}

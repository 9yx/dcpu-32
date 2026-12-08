#![no_std]
#![no_main]

extern crate alloc;
#[path = "tsort/graph.rs"]
mod graph;
#[path = "common/display.rs"]
mod display;
#[path = "common/lines.rs"]
mod lines;

use dcpu32_programs::{fields::blank_fields, io::{diagnostic, input, write_all}, startup::Startup};
use graph::Graph;
use lines::{BufferedOutput, for_each_line};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut count_cycles = false;
    while let Some(arg) = args.next_if(|arg| arg.len() > 1 && arg[0] == b'-') {
        if arg == b"--" { break; }
        if !arg[1..].iter().all(|&flag| flag == b'w') { return usage(); }
        count_cycles = true;
    }
    let file = args.next().unwrap_or(b"-");
    if args.next().is_some() { return usage(); }

    let mut graph = Graph::default();
    let mut first = None;
    let decode = display::from_environment(false, true);
    let read = input(file, |fd| for_each_line(fd, |line| {
        for word in blank_fields(line, &decode) {
            let item = graph.item(word);
            if let Some(previous) = first.take() {
                graph.precedes(previous, item);
            } else {
                first = Some(item);
            }
        }
        Ok(())
    }));
    if read.is_err() || first.is_some() {
        diagnostic(b"tsort", file, if read.is_err() { b"cannot read input" } else { b"unpaired item" });
        return 125;
    }
    let mut cycles = 0;
    let result = graph.order(|graph, members| {
        cycles = (cycles + 1).min(124);
        write_all(2, b"tsort: cycle:")?;
        for &id in members {
            write_all(2, b" ")?;
            write_all(2, graph.name(id))?;
        }
        write_all(2, b"\n")
    }).and_then(|ordered| {
        let mut out = BufferedOutput::new(1);
        for id in ordered {
            out.append(graph.name(id))?;
            out.append(b"\n")?;
        }
        out.flush()
    });
    if result.is_err() {
        diagnostic(b"tsort", b"", b"cannot write output");
        return 125;
    }
    if count_cycles { cycles } else { 0 }
}

fn usage() -> i32 {
    diagnostic(b"tsort", b"", b"usage: tsort [-w] [file]");
    125
}

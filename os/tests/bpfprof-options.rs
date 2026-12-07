extern crate alloc;
#[path = "../programs/src/bin/bpfprof/options.rs"]
mod options;
use options::{Options, Target};

#[test]
fn command_arguments_are_passed_even_if_they_match_profiler_options() {
    let mut args = [b"--cpu".as_slice(), b"--follow", b"./program", b"-p", b"42"].into_iter();
    let (opts, target) = Options::parse(&mut args).unwrap();
    assert!(matches!(target, Target::Command(b"./program")));
    assert!(opts.cpu && opts.follow && !opts.timing);
    assert_eq!(args.collect::<Vec<_>>(), [b"-p".as_slice(), b"42"]);
}

#[test]
fn pid_attach_validates_positive_numbers_and_rejects_an_extra_command() {
    for argv in [vec![b"-p".as_slice(), b"0"], vec![b"-p", b"-2"], vec![b"-p", b"4294967296"],
                 vec![b"-p", b"1", b"./program"], vec![b"--cpu", b"--interval", b"0", b"x"]] {
        assert!(Options::parse(&mut argv.into_iter()).is_none());
    }
    let argv = [b"-p".as_slice(), b"9", b"--timing", b"--duration", b"250"];
    let (opts, target) = Options::parse(&mut argv.into_iter()).unwrap();
    assert!(matches!(target, Target::Process(9)));
    assert!(opts.timing);
    assert_eq!(opts.duration_us, Some(250000));
}

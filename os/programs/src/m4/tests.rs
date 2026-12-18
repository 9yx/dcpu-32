use super::*;

#[derive(Default)]
struct Fixture(Bytes);
impl Host for Fixture {
    fn load(&mut self, path: &[u8]) -> Result<Bytes> {
        match path {
            b"/value" => Ok(b"VALUE\n".to_vec()),
            b"/part" => Ok(b"included\n".to_vec()),
            b"/macros" => Ok(include_bytes!("../../../tests/m4.in").to_vec()),
            _ => Err(b"not found"),
        }
    }
    fn write(&mut self, fd: i32, data: &[u8]) -> Result<()> {
        assert_eq!(fd, 1);
        self.0.extend(data);
        Ok(())
    }
    fn command(&mut self, command: &[u8]) -> Result<i32> {
        assert_eq!(command, b"echo child");
        self.0.extend(b"child\n");
        Ok(0)
    }
    fn temporary(&mut self, _: &mut [u8]) -> Result<()> {
        Err(INVALID)
    }
}

#[test]
fn guest_script_and_ordered_operands() {
    let mut host = Fixture::default();
    let args =
        b"/macros -DVALUE=one /value -UVALUE /value -D VALUE=two /value -U VALUE -s -- /value";
    assert_eq!(
        Processor::default().run(&mut host, args.split(|&v| v == b' ')),
        Ok(0)
    );
    assert_eq!(host.0,b"[alpha:beta]\ntemporary\n[1:2]\n35\nincluded\nfirst\ndeferred\nchild\n0\none\nVALUE\ntwo\n#line 1 \"/value\"\nVALUE\n");
}

fn check(input: &[u8], expected: &[u8]) {
    let mut host = Fixture::default();
    let mut p = Processor::default();
    p.scan(&mut host, input.to_vec()).unwrap();
    p.flush(&mut host).unwrap();
    assert_eq!(host.0, expected);
}

#[test]
fn rescan_joins_remaining_input_and_respects_quoting() {
    check(b"len incr define", b"len incr define");
    check(
        b"define(`show',`[$#:$1:$2]')define(`pair',`a,b')show(pair) show(`pair')",
        b"[2:a:b] [1:a,b:]",
    );
    check(b"define(`f',`$1')define(`g',``f'')g(hello) g()(hello)", b"f f(hello)");
    check(b"define(`a',`incr')a(2) a()(2)", b"incr 3");
    check(
        b"changequote([,])define([abc],[X])[abc] abc # abc\n",
        b"abc X # abc\n",
    );
    check(
        b"eval(15,16,3) substr(abcdef,2,2) translit(abc,abc,xy) index(pq,q)",
        b"00f cd xy 1",
    );
    check(b"ifelse(1,2,no,3,3,yes,no) ifdef(`len',ok,no)", b"yes ok");
}

#[test]
fn bounded_failures() {
    for input in [
        b"define(`x',`x')x".as_slice(),
        b"`unclosed",
        b"len(",
        b"eval(2/0)",
        b"include(missing)",
    ] {
        assert!(Processor::default()
            .scan(&mut Fixture::default(), input.to_vec())
            .is_err());
    }
}

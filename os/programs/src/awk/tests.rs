use super::*;
#[derive(Default)]
struct Fixture {
    out: String,
    lines: Vec<String>,
}
impl Host for Fixture {
    fn print(&mut self, _: Option<(&str, bool)>, text: &str) -> Result<()> {
        self.out.push_str(text);
        Ok(())
    }
    fn getline(&mut self, _: &str, _: bool) -> Result<Option<String>> {
        Ok(self.lines.pop())
    }
    fn close(&mut self, _: &str) -> Result<i32> {
        Ok(0)
    }
}
fn run(src: &str, lines: &[&str]) -> Result<(i32, String)> {
    let mut p = Program::new(src)?;
    let mut f = Fixture::default();
    if p.begin(&mut f)? {
        p.file("test");
        for s in lines {
            if !p.record(s, &mut f)? {
                break;
            }
        }
    }
    Ok((p.end(&mut f)?, f.out))
}
#[test]
fn arithmetic_and_unicode() {
    assert_eq!(
        run(
            r#"BEGIN { printf "math %.2f\n", sqrt(20); print 123.5 + 2.5 }"#,
            &[]
        ),
        Ok((0, "math 4.47\n126\n".into()))
    );
    assert_eq!(
        run("{print length($0), substr($0,2,1)}", &["xЖz"]),
        Ok((0, "3 Ж\n".into()))
    );
    assert_eq!(
        run(
            r#"BEGIN{print 2+3*4, -2^2, 0 && 1/0, sprintf("%03d", 9)}"#,
            &[]
        ),
        Ok((0, "14 -4 0 009\n".into()))
    );
}
#[test]
fn fields_and_aggregates() {
    let src = r#"BEGIN{FS=":";pattern="^a"} $1 ~ pattern { total[$1] += $2 } END { print total["alpha"] }"#;
    assert_eq!(
        run(src, &["alpha:5", "beta:7", "alpha:11"]),
        Ok((0, "16\n".into()))
    );
    assert_eq!(
        run(r#"BEGIN{FS="."} {print NF, $2}"#, &["a.b."]),
        Ok((0, "3 b\n".into()))
    );
    assert_eq!(
        run(
            r#"BEGIN{FS="[,:]+"} /abc/ {print $2, NR, FNR}"#,
            &["x:y", "abc::,z"]
        ),
        Ok((0, "z 2 2\n".into()))
    );
    assert_eq!(
        run(
            r#"{n[$1]++} END{for(k in n) sum+=n[k]; print sum}"#,
            &["a", "b", "a"]
        ),
        Ok((0, "3\n".into()))
    );
}
#[test]
fn input_and_exit() {
    let mut p=Program::new(r#"BEGIN { while ((getline line < path) > 0) ++n; close(path); print n; exit 7 } END{ print "end" }"#).unwrap();
    let mut f = Fixture {
        lines: vec!["x".into(), "y".into()],
        ..Default::default()
    };
    assert!(!p.begin(&mut f).unwrap());
    assert_eq!(p.end(&mut f), Ok(7));
    assert_eq!(f.out, "2\nend\n");
    assert_eq!(
        run(
            r#"BEGIN { cmd = "echo pipe"; if ((cmd | getline line) != 1) exit 1; print line; if (close(cmd) != 0) exit 1 }"#,
            &[]
        ),
        Ok((1, String::new()))
    );
}
#[test]
fn reject_invalid_and_unbounded_programs() {
    for s in [
        "{",
        "BEGIN{print 1/0}",
        "{if (}",
        "BEGIN{while(1){}}",
        "BEGIN{print $(-1)}",
    ] {
        assert!(run(s, &[]).is_err(), "{s}");
    }
}

#[test]
fn iterate_fields_and_rebuild_records() {
    assert_eq!(
        run(
            "{for(i=1;i<=NF;i++) total+=$i} END{print total}",
            &["1 2", "3 4"]
        ),
        Ok((0, "10\n".into()))
    );
    assert_eq!(
        run(r#"BEGIN{OFS=":"} {$2=toupper($2);print}"#, &["a b"]),
        Ok((0, "a:B\n".into()))
    );
    assert_eq!(
        run(r#"BEGIN{i=0;for(;i<3;)i++;print i}"#, &[]),
        Ok((0, "3\n".into()))
    );
}

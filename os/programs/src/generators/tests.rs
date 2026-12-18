use super::*;
const SCANNER: &str = include_str!("../../../tests/generators/scanner.l");
const GRAMMAR: &str = include_str!("../../../tests/generators/grammar.y");
const WORD: &str = include_str!("../../../tests/generators/word.y");
const STANDALONE: &str = include_str!("../../../tests/generators/standalone.l");
#[test]
fn generation() {
    let scanner = lex::generate(SCANNER).unwrap();
    assert!(scanner.contains("return NUMBER;"));
    let calc = yacc::generate(GRAMMAR, "yy", false).unwrap();
    assert!(calc.header.contains("#define NUMBER 257"));
    assert!(calc.source.contains("YYSTYPE yyval;"));
    let word = yacc::generate(WORD, "calc", true).unwrap();
    assert!(word.header.contains("#define WORD 257"));
    assert!(word.source.contains("#define yyparse calcparse"));
    assert!(word.source.contains("#define yylex calclex"));
    assert!(word.source.contains("#define YYDEBUG 1"));
    assert!(!word.source.contains("#line"));
    assert!(word.report.contains("state 0") && word.report.contains("start : WORD"));
    assert!(lex::generate(STANDALONE)
        .unwrap()
        .contains("printf(\"<%s>\", yytext);"));
}

#[test]
fn invalid_inputs() {
    for spec in ["%%\n[0-9 ;", "%%\n{missing} ;", "%%\na* ;", "%%\na {"] {
        assert!(lex::generate(spec).is_err(), "{spec}");
    }
    for spec in [
        "%%\ns: missing;",
        "%%\ns:'a' {$$=$2;};",
        "%token A 400 B 400\n%%\ns:A;",
        "%%\ns: '{' {",
    ] {
        assert!(yacc::generate(spec, "yy", false).is_err(), "{spec}");
    }
}

extern crate std;
use std::{
    fs,
    io::Write as IoWrite,
    process::{Command, Stdio},
};

#[test]
fn generated_c_executes() {
    let dir = std::env::temp_dir().join(format!("dcpu32-generators-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
    let compile = |files: &[&str]| {
        let result = Command::new("cc")
            .current_dir(&dir)
            .args(["-std=c99", "-Wall", "-Werror", "-o", "check"])
            .args(files)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    };
    let run = |input: &str, output: &str, status: i32| {
        let mut p = Command::new(dir.join("check"))
            .current_dir(&dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        p.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let result = p.wait_with_output().unwrap();
        assert_eq!(result.status.code(), Some(status));
        assert_eq!(result.stdout, output.as_bytes());
    };
    let calc = yacc::generate(GRAMMAR, "yy", false).unwrap();
    let word = yacc::generate(WORD, "calc", true).unwrap();
    write("standalone.c", &lex::generate(STANDALONE).unwrap());
    write("lex.yy.c", &lex::generate(SCANNER).unwrap());
    write("y.tab.h", &calc.header);
    write("y.tab.c", &calc.source);
    write("calc.tab.c", &word.source);
    write("calc.tab.h", &word.header);
    write("calc.output", &word.report);
    write(
        "portable.c",
        &yacc::generate(WORD, "yy", false).unwrap().source,
    );
    let summary = Command::new("cksum")
        .current_dir(&dir)
        .args([
            "standalone.c",
            "lex.yy.c",
            "y.tab.h",
            "y.tab.c",
            "calc.tab.c",
            "calc.tab.h",
            "calc.output",
            "portable.c",
        ])
        .output()
        .unwrap();
    assert!(summary.status.success());
    write("main.c", "int yylex(void); int main(void){return yylex();}");
    compile(&["standalone.c", "main.c"]);
    run("a123b45\n", "a<123>b<45>\n", 0);
    write("main.c","int yyparse(void); int yyerror(const char *s){return 1;} int main(void){return yyparse();}");
    compile(&["lex.yy.c", "y.tab.c", "main.c"]);
    run("12+30\n", "42\n", 0);
    run("1+\n", "", 1);
    compile(&["portable.c", "main.c"]);
    run("a", "accepted\n", 0);
    run("b", "", 1);
    write("prefix.c","#include \"calc.tab.h\"\nint calcerror(const char *s){return 1;} int main(void){return calcparse();}");
    compile(&["calc.tab.c", "prefix.c"]);
    run("a\n", "accepted\n", 0);

    let expr = yacc::generate(
        r#"%token NUMBER
%left '+' '-'
%left '*'
%%
start: expr { printf("%d\n", $1); /* } $5 */ };
expr: NUMBER | expr '+' expr { $$=$1+$3; }
    | expr '-' expr { $$=$1-$3; }
    | expr '*' expr { $$=$1*$3; }
    | '(' expr ')' { $$=$2; };
%%
"#,
        "yy",
        false,
    )
    .unwrap();
    write("expr.c", &expr.source);
    compile(&["lex.yy.c", "expr.c", "main.c"]);
    run("12-3-1+2*5", "18\n", 0);
    run("(2+3)*4", "20\n", 0);
    // FOLLOW(right) includes '=', but reducing right before '=' here
    // would incorrectly reject assignments. This grammar is LALR, not SLR.
    let assignment = yacc::generate(
        "%token NUMBER\n%%\nstart: left '=' right | right; left: '*' right | NUMBER; right: left;",
        "yy",
        false,
    )
    .unwrap();
    assert!(!assignment.report.contains("conflict"));
    write("assignment.c", &assignment.source);
    compile(&["lex.yy.c", "assignment.c", "main.c"]);
    run("*1=2", "", 0);
    run("1=2=3", "", 1);
    let list = yacc::generate("%token NUMBER\n%%\nlist: | list NUMBER ';' ;", "yy", false).unwrap();
    write("list.c", &list.source);
    compile(&["lex.yy.c", "list.c", "main.c"]);
    run("", "", 0);
    run("1;2;", "", 0);
    run("1;2", "", 1);
    let scanner =
        lex::generate("letter [a-z]\n%%\n\"if\" return 1;\n{letter}+ return 2;\n%%\n").unwrap();
    write("overlap.c", &scanner);
    write("scan.c", "int yylex(void); int main(void){return yylex();}");
    compile(&["overlap.c", "scan.c"]);
    run("if", "", 1);
    run("iff", "", 2);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        String::from_utf8(summary.stdout).unwrap(),
        include_str!("../../../tests/generators/cksum.txt")
    );
}

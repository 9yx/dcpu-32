# Portable OpenBSD Yacc

Source from [ibara/yacc at 84fb35c](https://github.com/ibara/yacc/tree/84fb35c388f3ae877f5164ea480d4020fad1ec65).
The [copyright notices](LICENSE) apply to the imported source. The program
uses the guest's POSIX libc for input, temporary files, and output.

Run `make -C os shell` from the repository root, then enter these commands in
the guest shell. The generator creates `/tmp/y.tab.c`.

```sh
cd /tmp
printf '%s\n' '%token WORD' '%%' 'start : WORD ;' > grammar.y
yacc grammar.y
```

Start in `main.c`, follow grammar input in `reader.c` and generated C output
in `output.c` and `skeleton.c`. The two `liby-*.c` files provide the default
`main` and `yyerror` entry points in `/usr/lib/liby.a`.
`make shell-check` runs the guest generation test.

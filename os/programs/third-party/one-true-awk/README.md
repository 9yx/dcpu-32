# One True Awk

Source from [onetrueawk/awk at 72e9b56c](https://github.com/onetrueawk/awk/tree/72e9b56caddb4a6f8d1405315a5183c26b8650a4).
The upstream [license](LICENSE) applies to these sources. The guest links the
interpreter with its POSIX C runtime. To follow file input and output, start
with `main.c`, follow record input in `lib.c` and see redirection in `run.c`.
The guest check is registered in `make shell-check`.

Run `make -C os shell` from the repository root, then enter this command in
the guest shell.

```sh
printf '%s\n' 'red 3' 'blue 4' | awk '{ sum += $2 } END { print sum }'
```

It prints `7`.

The parser and dispatch table are checked in so normal guest builds require no
parser generator. Regenerate them from this directory using GNU Bison 3.8.2
and a host C compiler.

```sh
bison --no-lines -d awkgram.y
build=$(mktemp -d)
trap 'rm -rf -- "$build"' EXIT
cc -std=c17 -D_POSIX_C_SOURCE=200809L -O2 maketab.c -o "$build/maketab"
"$build/maketab" awkgram.tab.h > proctab.c
```

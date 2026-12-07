# Portable OpenBSD m4

Source from [ibara/m4 at db1c369](https://github.com/ibara/m4/tree/db1c369dac8768fbbe26000614e27a42b08c8f56).
The [copyright notices](LICENSE) apply to the imported source. The program
uses the guest's POSIX libc for input, output, and process operations.

Run `make -C os shell` from the repository root, then enter this command in
the guest shell. It prints `35`.

```sh
printf '%s\n' 'eval((3+4)*5)' | m4
```

Start in `main.c` for option handling and input, then follow `eval.c` for
expansion and `gnum4.c` for subprocesses. The integration uses guest
diagnostics and applies `-D` and `-U` in order between file operands.
`make shell-check` runs the guest regression.

The checked-in parser and scanner keep guest builds independent of host
generators. To regenerate them from this directory, use Bison 3.8.2 and
Flex 2.6.4.

```sh
bison --no-lines -d -o parser.c parser.y
flex -L -o tokenizer.c tokenizer.l
```

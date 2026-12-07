# OpenBSD Flex

The [OpenBSD Flex sources](https://github.com/openbsd/src/tree/2f49e19b4e34af3b678e1a4b0271b7b2ac17feec/usr.bin/lex)
are distributed under the [included license](LICENSE). The guest installs
`/bin/lex` in POSIX compatibility mode and `/usr/lib/libl.a` with the default
`main` and `yywrap`. The generator invokes the guest's `/bin/m4 -P` through
the POSIX pipe and process interfaces.

Build with `make -C os shell` and boot the guest with at least 32 MiB for this
example. The generator writes `/tmp/lex.yy.c`.

```sh
cd /tmp
printf '%s\n' '%%' '[0-9]+ ECHO;' '%%' > scanner.l
lex -n scanner.l
```

Start in `main.c`, follow rule input in `parse.y` and `scan.l`, then follow
output from `gen.c` through `filter.c`. `make -C os shell-check` compares the
generated source in the direct and 9P shell profiles.

The build uses checked-in generated files. Regenerate `parse.c` and
`parse.h` with `bison --no-lines -d -o parse.c parse.y` and `scan.c` with
`flex -L -o scan.c scan.l`. To regenerate the scanner skeleton:

```sh
sed -e 's/m4_/m4postproc_/g' -e 's/m4preproc_/m4_/g' flex.skl |
    m4 -I. -P -DFLEX_MAJOR_VERSION=2 -DFLEX_MINOR_VERSION=5 -DFLEX_SUBMINOR_VERSION=39 |
    sed 's/m4postproc_/m4_/g' | sh mkskel.sh > skel.c
```

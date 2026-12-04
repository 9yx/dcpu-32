#!/bin/sh
set -eu

last=
for arg do last=$arg; done
if [ "$last" = "-vV" ]; then
    if [ -n "$DCPU32_INNER_RUSTC_WRAPPER" ]; then
        set -- "$DCPU32_INNER_RUSTC_WRAPPER" "$@"
    fi
    "$@"
    printf 'DCPU-32 backend: %s\n' "$DCPU32_BACKEND_HASH"
else
    # Include the backend identity in the arguments seen by compiler caches.
    case " $* " in
        *" --target dcpu32-unknown-none-elf "*)
            set -- "$@" --cfg "dcpu32_llvm_backend=\"$DCPU32_BACKEND_HASH\""
            ;;
    esac
    if [ -n "$DCPU32_INNER_RUSTC_WRAPPER" ]; then
        set -- "$DCPU32_INNER_RUSTC_WRAPPER" "$@"
    fi
    exec "$@"
fi

#!/bin/sh
# Linker for the ARM64EC build that RECORDS for the compiler (docs/macos.md, "A build by the record of a run"), and for
# that build alone: arm64ec-mingw-link.sh with what LLVM's profile runtime needs besides. The build by the record is
# linked as always, and so is every build that is given out.
#
#     CARGO_TARGET_ARM64EC_PC_WINDOWS_MSVC_LINKER=$PWD/tools/macos/arm64ec-pgo-link.sh cargo build ...
#
# rustc's profile runtime for this target was built by Microsoft's compiler:
# - with /GS, whose three helpers llvm-mingw does not have. Those here keep the stack's shape and CHECK NOTHING;
# - it names libraries of its own (uuid), looked for where llvm-mingw keeps them.
# And LLVM calls main and the C library's four memory functions by a second name, `<name>.local`, in a build with
# counters; for ARM64EC no object has that name, so each is told to be the function itself.
set -e
here=$(cd "$(dirname "$0")" && pwd)
MINGW="${VICTORY_LLVM_MINGW:-$here/../../target/llvm-mingw}"
[ -x "$MINGW/bin/arm64ec-w64-mingw32-clang" ] || { echo "arm64ec-pgo-link: no llvm-mingw at $MINGW (VICTORY_LLVM_MINGW)" >&2; exit 1; }
out=
for a in "$@"; do
    case "$a" in /OUT:*|/out:*) out=${a#*:} ;; esac
done
[ -n "$out" ] || { echo "arm64ec-pgo-link: no /OUT: among the arguments" >&2; exit 1; }
gs="$out.gs"
trap 'rm -f "$gs.s" "$gs.o"' EXIT
cat > "$gs.s" <<'S'
    .text
    .globl "#__security_push_cookie"
    .p2align 2
"#__security_push_cookie":
    sub sp, sp, #16
    ret
    .globl "#__security_pop_cookie"
    .p2align 2
"#__security_pop_cookie":
    add sp, sp, #16
    ret
    .globl "#__GSHandlerCheck"
    .p2align 2
"#__GSHandlerCheck":
    mov w0, #1
    ret
S
"$MINGW/bin/arm64ec-w64-mingw32-clang" -c "$gs.s" -o "$gs.o"
for n in main memset memcpy memmove memcmp; do
    set -- "$@" "/alternatename:$n.local=$n" "/alternatename:#$n.local=#$n"
done
"$here/arm64ec-mingw-link.sh" "$@" "$gs.o" "/LIBPATH:$MINGW/aarch64-w64-mingw32/lib"

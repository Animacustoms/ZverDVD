#!/bin/sh
# Linker for `arm64ec-pc-windows-msvc` on macOS without Microsoft's libraries: LLVM's `lld-link` with what llvm-mingw
# itself links a program for this target with (mingw-w64's start-up code and import libraries, compiler-rt). Nothing
# has to be fetched from Microsoft, and nothing of Microsoft's is in the program. In place of arm64ec-lld-link.sh:
#
#     CARGO_TARGET_ARM64EC_PC_WINDOWS_MSVC_LINKER=$PWD/tools/macos/arm64ec-mingw-link.sh cargo build --target arm64ec-pc-windows-msvc ..
#
# rustc names Microsoft's libraries for this target; this script gives it llvm-mingw's of the same name
# (`kernel32.lib` is `libkernel32.a`), leaves out `/defaultlib:msvcrt` and `softintrin.lib`, and adds the start-up
# objects and the runtime in the order llvm-mingw's own clang puts them (`arm64ec-w64-mingw32-clang -###`).
#
# One name is in neither: `type_info`'s table of functions, which Rust's code for panics points at from the description
# of its exception (Microsoft's static library has it; mingw-w64's vcruntime140 and Wine's do not export it). Nothing
# reads through that pointer when a panic is caught (the description is compared by its name), so two empty words are
# made for it here.
#
# Entry thunks and their unwinding data (found by Nina, 27 December 2026). Every call from x86-64 code into a native
# function goes through an entry thunk, one for each kind of signature, and the linker keeps the first it meets of
# each. mingw-w64's start-up object (crt2.o), which stands first, has five of the commonest (i8$v, i8$i8,
# i8$i8i8i8i8, v$v, v$i8i8i8i8i8) and its C library one more (i8$varargs); they are built in mingw's way, in which
# a thunk's unwinding data is not tied to it, and the linker drops that data as unused. A walk of the stack then
# ended at such a thunk: a crash in a native function that x86-64 code called was told with its stack cut there
# (crates/victory-loader/src/kept_registers.rs has the test). So an object with functions of those six signatures,
# built the way rustc's own are (--target=arm64ec-pc-windows-msvc: the unwinding data tied to the thunk), is given
# to the linker before crt2.o, and its thunks are the ones kept. Its functions are called by nothing.
#
# The C of the program's own libraries is built in mingw's way too (tools/macos/arm64ec-cc.sh), and the same happens
# to a thunk the linker meets first in one of them: five more signatures, from mimalloc, in the first program that was
# looked at (i8$i8i8i8i8i8i8, i8$i8i8i8i8i8i8i8i8, v$varargs, i8$i8di8, v$i8i8i8i8i8i8i8i8; the same day). They are in
# that object as well. After the link, tools/macos/arm64ec-thunk-records.py looks at every entry thunk of what was
# linked; when one has no unwinding data there is no program, the thunk is named, and a function of its signature is
# to be added below (in the name of a thunk, i8 is an integer or a pointer, d a double, v nothing).
#
# So as not to find them one at a time (a tenth, i8$ of ten i8, came with the next program linked), the object has
# a function for every signature of none to twelve integers or pointers, giving one back or nothing, and the three
# others met. Exit thunks, through which native code calls x86-64 code, lose their data the same way (ten or eleven
# of each program's had none when they were first counted, the same day; Nina's guess): the object has a call
# through a pointer of each of the same signatures, which brings an exit thunk with its data. The check refuses a
# program for an exit thunk without its data as for an entry thunk; the mend is then a call of that signature here.
#
# VICTORY_ENTRY_THUNKS=own in the environment (off without it): the entry thunks, through which every call from x86-64
# code into a native function goes, are written again without loads and stores of pairs of vector registers
# (tools/macos/arm64ec-entry-thunks.py says why and how) and given to the linker before everything else: of sections
# alike it keeps the first. What was written, and what was left as the compiler's and why, is said in a file beside
# the program, <program>.entry-thunks.txt. cargo does not know of this variable: a program built with it and one built
# without are told apart by that file, and are to be built into folders of their own.
#
# Ours (27 December 2026); the libraries are those of llvm-mingw 20261202 (tools/macos/get-llvm-mingw.sh gets it and
# says where it is kept).
set -e
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
if [ -n "${VICTORY_LLVM_MINGW:-}" ] && [ -x "$VICTORY_LLVM_MINGW/bin/lld-link" ]; then
    MINGW="$VICTORY_LLVM_MINGW"
elif [ -x "$ROOT/target/llvm-mingw/bin/lld-link" ]; then
    MINGW="$ROOT/target/llvm-mingw"
else
    echo "arm64ec-mingw-link: no llvm-mingw at $ROOT/target/llvm-mingw (or VICTORY_LLVM_MINGW)" >&2
    exit 1
fi
LIB="$MINGW/aarch64-w64-mingw32/lib"
RT=$(ls "$MINGW"/lib/clang/*/lib/windows/libclang_rt.builtins-aarch64.a 2>/dev/null | head -1)
[ -f "$LIB/crt2.o" ] && [ -n "$RT" ] || { echo "arm64ec-mingw-link: $MINGW has no runtime for arm64ec" >&2; exit 1; }

out=
for a in "$@"; do
    case "$a" in
        /OUT:*|/out:*) out=${a#*:} ;;
    esac
done
[ -n "$out" ] || { echo "arm64ec-mingw-link: no /OUT: among the arguments" >&2; exit 1; }
# (Beside the program, so that two links at once do not share it.)
stub="$out.type_info"
trap 'rm -f "$stub.c" "$stub.o"' EXIT
printf 'void *victory_type_info_vftable[2] __asm__("??_7type_info@@6B@") = { 0, 0 };\n' > "$stub.c"
"$MINGW/bin/arm64ec-w64-mingw32-clang" -O2 -c "$stub.c" -o "$stub.o"

records="$out.thunk_records"
trap 'rm -f "$stub.c" "$stub.o" "$records.c" "$records.o"' EXIT
cat > "$records.c" <<'RECORDS'
typedef long long i;
i victory_entry_i8_0(void) { return 1; }
void victory_entry_v_0(void) {}
i victory_exit_i8_0(i (*to)(void)) { return to() + 1; }
void victory_exit_v_0(void (*to)(void), i *z) { to(); *z = 0; }
i victory_entry_i8_1(i a) { return a; }
void victory_entry_v_1(i a) {}
i victory_exit_i8_1(i (*to)(i), i a) { return to(a) + 1; }
void victory_exit_v_1(void (*to)(i), i a, i *z) { to(a); *z = 0; }
i victory_entry_i8_2(i a, i b) { return a; }
void victory_entry_v_2(i a, i b) {}
i victory_exit_i8_2(i (*to)(i, i), i a, i b) { return to(a, b) + 1; }
void victory_exit_v_2(void (*to)(i, i), i a, i b, i *z) { to(a, b); *z = 0; }
i victory_entry_i8_3(i a, i b, i c) { return a; }
void victory_entry_v_3(i a, i b, i c) {}
i victory_exit_i8_3(i (*to)(i, i, i), i a, i b, i c) { return to(a, b, c) + 1; }
void victory_exit_v_3(void (*to)(i, i, i), i a, i b, i c, i *z) { to(a, b, c); *z = 0; }
i victory_entry_i8_4(i a, i b, i c, i d) { return a; }
void victory_entry_v_4(i a, i b, i c, i d) {}
i victory_exit_i8_4(i (*to)(i, i, i, i), i a, i b, i c, i d) { return to(a, b, c, d) + 1; }
void victory_exit_v_4(void (*to)(i, i, i, i), i a, i b, i c, i d, i *z) { to(a, b, c, d); *z = 0; }
i victory_entry_i8_5(i a, i b, i c, i d, i e) { return a; }
void victory_entry_v_5(i a, i b, i c, i d, i e) {}
i victory_exit_i8_5(i (*to)(i, i, i, i, i), i a, i b, i c, i d, i e) { return to(a, b, c, d, e) + 1; }
void victory_exit_v_5(void (*to)(i, i, i, i, i), i a, i b, i c, i d, i e, i *z) { to(a, b, c, d, e); *z = 0; }
i victory_entry_i8_6(i a, i b, i c, i d, i e, i f) { return a; }
void victory_entry_v_6(i a, i b, i c, i d, i e, i f) {}
i victory_exit_i8_6(i (*to)(i, i, i, i, i, i), i a, i b, i c, i d, i e, i f) { return to(a, b, c, d, e, f) + 1; }
void victory_exit_v_6(void (*to)(i, i, i, i, i, i), i a, i b, i c, i d, i e, i f, i *z) { to(a, b, c, d, e, f); *z = 0; }
i victory_entry_i8_7(i a, i b, i c, i d, i e, i f, i g) { return a; }
void victory_entry_v_7(i a, i b, i c, i d, i e, i f, i g) {}
i victory_exit_i8_7(i (*to)(i, i, i, i, i, i, i), i a, i b, i c, i d, i e, i f, i g) { return to(a, b, c, d, e, f, g) + 1; }
void victory_exit_v_7(void (*to)(i, i, i, i, i, i, i), i a, i b, i c, i d, i e, i f, i g, i *z) { to(a, b, c, d, e, f, g); *z = 0; }
i victory_entry_i8_8(i a, i b, i c, i d, i e, i f, i g, i h) { return a; }
void victory_entry_v_8(i a, i b, i c, i d, i e, i f, i g, i h) {}
i victory_exit_i8_8(i (*to)(i, i, i, i, i, i, i, i), i a, i b, i c, i d, i e, i f, i g, i h) { return to(a, b, c, d, e, f, g, h) + 1; }
void victory_exit_v_8(void (*to)(i, i, i, i, i, i, i, i), i a, i b, i c, i d, i e, i f, i g, i h, i *z) { to(a, b, c, d, e, f, g, h); *z = 0; }
i victory_entry_i8_9(i a, i b, i c, i d, i e, i f, i g, i h, i j) { return a; }
void victory_entry_v_9(i a, i b, i c, i d, i e, i f, i g, i h, i j) {}
i victory_exit_i8_9(i (*to)(i, i, i, i, i, i, i, i, i), i a, i b, i c, i d, i e, i f, i g, i h, i j) { return to(a, b, c, d, e, f, g, h, j) + 1; }
void victory_exit_v_9(void (*to)(i, i, i, i, i, i, i, i, i), i a, i b, i c, i d, i e, i f, i g, i h, i j, i *z) { to(a, b, c, d, e, f, g, h, j); *z = 0; }
i victory_entry_i8_10(i a, i b, i c, i d, i e, i f, i g, i h, i j, i k) { return a; }
void victory_entry_v_10(i a, i b, i c, i d, i e, i f, i g, i h, i j, i k) {}
i victory_exit_i8_10(i (*to)(i, i, i, i, i, i, i, i, i, i), i a, i b, i c, i d, i e, i f, i g, i h, i j, i k) { return to(a, b, c, d, e, f, g, h, j, k) + 1; }
void victory_exit_v_10(void (*to)(i, i, i, i, i, i, i, i, i, i), i a, i b, i c, i d, i e, i f, i g, i h, i j, i k, i *z) { to(a, b, c, d, e, f, g, h, j, k); *z = 0; }
i victory_entry_i8_11(i a, i b, i c, i d, i e, i f, i g, i h, i j, i k, i l) { return a; }
void victory_entry_v_11(i a, i b, i c, i d, i e, i f, i g, i h, i j, i k, i l) {}
i victory_exit_i8_11(i (*to)(i, i, i, i, i, i, i, i, i, i, i), i a, i b, i c, i d, i e, i f, i g, i h, i j, i k, i l) { return to(a, b, c, d, e, f, g, h, j, k, l) + 1; }
void victory_exit_v_11(void (*to)(i, i, i, i, i, i, i, i, i, i, i), i a, i b, i c, i d, i e, i f, i g, i h, i j, i k, i l, i *z) { to(a, b, c, d, e, f, g, h, j, k, l); *z = 0; }
i victory_entry_i8_12(i a, i b, i c, i d, i e, i f, i g, i h, i j, i k, i l, i m) { return a; }
void victory_entry_v_12(i a, i b, i c, i d, i e, i f, i g, i h, i j, i k, i l, i m) {}
i victory_exit_i8_12(i (*to)(i, i, i, i, i, i, i, i, i, i, i, i), i a, i b, i c, i d, i e, i f, i g, i h, i j, i k, i l, i m) { return to(a, b, c, d, e, f, g, h, j, k, l, m) + 1; }
void victory_exit_v_12(void (*to)(i, i, i, i, i, i, i, i, i, i, i, i), i a, i b, i c, i d, i e, i f, i g, i h, i j, i k, i l, i m, i *z) { to(a, b, c, d, e, f, g, h, j, k, l, m); *z = 0; }
int victory_entry_i8_varargs(const char *f, ...) { return f[0]; }
void victory_entry_v_varargs(const char *f, ...) { *(char *)f = 0; }
i victory_entry_i8_i8di8(i a, double b, i c) { return a + (i)b - c; }
void *const victory_thunk_records[] = {
    victory_entry_i8_0, victory_entry_v_0, victory_exit_i8_0, victory_exit_v_0,
    victory_entry_i8_1, victory_entry_v_1, victory_exit_i8_1, victory_exit_v_1,
    victory_entry_i8_2, victory_entry_v_2, victory_exit_i8_2, victory_exit_v_2,
    victory_entry_i8_3, victory_entry_v_3, victory_exit_i8_3, victory_exit_v_3,
    victory_entry_i8_4, victory_entry_v_4, victory_exit_i8_4, victory_exit_v_4,
    victory_entry_i8_5, victory_entry_v_5, victory_exit_i8_5, victory_exit_v_5,
    victory_entry_i8_6, victory_entry_v_6, victory_exit_i8_6, victory_exit_v_6,
    victory_entry_i8_7, victory_entry_v_7, victory_exit_i8_7, victory_exit_v_7,
    victory_entry_i8_8, victory_entry_v_8, victory_exit_i8_8, victory_exit_v_8,
    victory_entry_i8_9, victory_entry_v_9, victory_exit_i8_9, victory_exit_v_9,
    victory_entry_i8_10, victory_entry_v_10, victory_exit_i8_10, victory_exit_v_10,
    victory_entry_i8_11, victory_entry_v_11, victory_exit_i8_11, victory_exit_v_11,
    victory_entry_i8_12, victory_entry_v_12, victory_exit_i8_12, victory_exit_v_12,
    victory_entry_i8_varargs, victory_entry_v_varargs, victory_entry_i8_i8di8,
};
RECORDS
"$MINGW/bin/clang" --target=arm64ec-pc-windows-msvc -O2 -c "$records.c" -o "$records.o"

first=
case "${VICTORY_ENTRY_THUNKS:-}" in
    own)
        thunks="$out.entry-thunks"
        trap 'rm -f "$stub.c" "$stub.o" "$records.c" "$records.o" "$thunks.s" "$thunks.o"' EXIT
        # (The arguments as rustc gave them: its objects and libraries; options and names that are no files are passed over.)
        python3 -I "$ROOT/tools/macos/arm64ec-entry-thunks.py" --out "$thunks.s" --report "$thunks.txt" "$@"
        "$MINGW/bin/arm64ec-w64-mingw32-clang" -c "$thunks.s" -o "$thunks.o"
        first="$thunks.o" ;;
    "") rm -f "$out.entry-thunks.txt" ;;
    *) echo "arm64ec-mingw-link: VICTORY_ENTRY_THUNKS=$VICTORY_ENTRY_THUNKS: unknown (own)" >&2; exit 1 ;;
esac

for a in "$@"; do
    case "$a" in
        @*) echo "arm64ec-mingw-link: a response file ($a) is not read here" >&2; exit 1 ;;
        /defaultlib:msvcrt|/DEFAULTLIB:msvcrt|softintrin.lib) ;;
        /*) set -- "$@" "$a" ;;
        *.lib)
            name=$(printf '%s' "${a%.lib}" | tr 'A-Z' 'a-z')
            [ -f "$LIB/lib$name.a" ] || { echo "arm64ec-mingw-link: llvm-mingw has no lib$name.a for $a" >&2; exit 1; }
            set -- "$@" "$LIB/lib$name.a" ;;
        *) set -- "$@" "$a" ;;
    esac
    shift
done

status=0
"$MINGW/bin/lld-link" /lldmingw /entry:mainCRTStartup /subsystem:console "/MAP:$out.map" \
    ${first:+"$first"} "$records.o" "$LIB/crt2.o" "$LIB/crtbegin.o" \
    "$@" "$stub.o" \
    "$LIB/libmingw32.a" "$RT" "$LIB/libmoldname.a" "$LIB/libmingwex.a" "$LIB/libmsvcrt.a" "$LIB/libvcruntime140.a" \
    "$LIB/libadvapi32.a" "$LIB/libshell32.a" "$LIB/libuser32.a" "$LIB/libkernel32.a" \
    "$LIB/libmingw32.a" "$RT" "$LIB/libmingwex.a" "$LIB/libmsvcrt.a" "$LIB/libkernel32.a" \
    "$LIB/crtend.o" || status=$?
[ $status -eq 0 ] || exit $status
# Every entry thunk of what was linked has its unwinding data, or there is no program (those above are mended by
# name; this is what says so when another signature, linker or library brings the loss back). Nothing is said when
# all have; the counts are written beside the program, <program>.thunk-records.txt.
said=$(python3 -I "$ROOT/tools/macos/arm64ec-thunk-records.py" "$out" "$out.map" --readobj "$MINGW/bin/llvm-readobj" 2>&1) || {
    printf '%s\n' "$said" >&2
    echo "arm64ec-mingw-link: $out is not kept (its map is left: $out.map)" >&2
    rm -f "$out"
    exit 1
}
# (What it counted, exit thunks too, beside the program.)
printf '%s\n' "$said" > "$out.thunk-records.txt"
rm -f "$out.map"

#!/usr/bin/env python3
"""Whether every entry thunk of a linked native ARM64 program (ARM64EC) has its unwinding data.

    arm64ec-thunk-records.py PROGRAM.exe PROGRAM.map [--readobj LLVM_READOBJ]

Every call from x86-64 code into a native function goes through an entry thunk. A thunk without unwinding data is
a leaf to the system: a walk of the stack from a native function that x86-64 code called ends there, and so does the
stack in a crash report (found on 27 December 2026; tools/macos/arm64ec-mingw-link.sh says how the commonest thunks
had lost theirs and what is done about it). That is mended for six signatures, by name; another linker, compiler or
C library can bring it back for those or for others, and nothing would say so. This says so.

It reads the linker's map for the places of the `$ientry_thunk$...` symbols and asks llvm-readobj for the program's
unwinding records (`--unwind`), and names each thunk whose place has none. The exit thunks (`$iexit_thunk$...`) are
looked at the same way. Exit 0 when every thunk of both kinds has one, 1 when some have
none, 2 when it could not tell (no thunk found in the map, no record read: then the map or the tool is not what it
was written for, and that is to be looked at, not passed).

Ours (27 December 2026); the check is Nina's (her reading of e9a3eb17). The map's lines are read loosely, any line
that names such a symbol and has an address of the image in it. The link calls it for every native program
(arm64ec-mingw-link.sh); the first it was run on, the tests of apps/victory, had five thunks without (from mimalloc's
C), and they are mended there now.
"""
import os
import re
import subprocess
import sys

THUNK = "$ientry_thunk$"
# A call of native code's into x86-64 code goes through an exit thunk; one without unwinding data would end a walk
# that comes up from the x86-64 code. They are looked at the same way and a program is refused for them as well
# (Nina's, her readings of 6d182a95 and 4602c50f: ten or eleven of each program's had none when first counted, none
# has since arm64ec-mingw-link.sh brings them, and a count in a file nobody reads would let the loss come back).
EXIT_THUNK = "$iexit_thunk$"


def fail(code, why):
    sys.stderr.write(f"arm64ec-thunk-records: {why}\n")
    sys.exit(code)


def thunks(map_path, base, end, kind=THUNK):
    """{address: name} of the thunks of `kind` (the entry thunks) the map names."""
    found = {}
    with open(map_path, errors="replace") as f:
        for line in f:
            if kind not in line:
                continue
            # (Microsoft's compiler names a thunk's records too, $unwind$$ientry_thunk$..: those are data, not thunks.)
            if any(w + kind in line for w in ("$unwind$", "$pdata$")):
                continue
            name = next((word for word in line.split() if kind in word), None)
            # An address of the image: 16 hexadecimal digits (the map's "Rva+Base"), or 8 of an RVA where it has no such.
            places = [int(word, 16) for word in re.findall(r"\b[0-9a-fA-F]{16}\b", line)]
            places = [p for p in places if base <= p < end]
            if name is None or not places:
                continue
            found.setdefault(places[0], name)
    return found


def records(readobj, program):
    """The starts of the functions that have an unwinding record, and the image's base as the tool says it."""
    out = subprocess.run([readobj, "--unwind", "--file-headers", program], capture_output=True, text=True)
    if out.returncode != 0:
        fail(2, f"{readobj} --unwind: {out.stderr.strip()[:300]}")
    starts = {int(m, 16) for m in re.findall(r"^\s*Function: (?:\S+ \()?(0x[0-9A-Fa-f]+)\)?\s*$", out.stdout, re.M)}
    base = re.search(r"^\s*ImageBase: (0x[0-9A-Fa-f]+)", out.stdout, re.M)
    size = re.search(r"^\s*SizeOfImage: (\d+)", out.stdout, re.M)
    if not starts or base is None or size is None:
        fail(2, "no unwinding record, or no image base, read from the program")
    return starts, int(base.group(1), 16), int(size.group(1))


def main():
    args = sys.argv[1:]
    readobj = None
    if "--readobj" in args:
        at = args.index("--readobj")
        readobj = args[at + 1]
        del args[at:at + 2]
    if len(args) != 2:
        fail(2, __doc__)
    program, map_path = args
    if readobj is None:
        root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
        readobj = os.path.join(os.environ.get("VICTORY_LLVM_MINGW") or os.path.join(root, "target", "llvm-mingw"), "bin", "llvm-readobj")
    starts, base, size = records(readobj, program)
    named = thunks(map_path, base, base + size)
    if not named:
        fail(2, f"no entry thunk found in {map_path}: not a map of this linker's, or not a native program")
    without = sorted((place, name) for place, name in named.items() if place not in starts)
    print(f"arm64ec-thunk-records: {len(named)} entry thunks, {len(named) - len(without)} with unwinding data, {len(without)} without")
    for place, name in without:
        print(f"  WITHOUT: {name} at {place:#x}")
    leaving = thunks(map_path, base, base + size, EXIT_THUNK)
    bare = sorted((place, name) for place, name in leaving.items() if place not in starts)
    print(f"arm64ec-thunk-records: {len(leaving)} exit thunks, {len(leaving) - len(bare)} with unwinding data, {len(bare)} without")
    for place, name in bare:
        print(f"  WITHOUT: {name} at {place:#x}")
    if not leaving:
        fail(2, f"no exit thunk found in {map_path}: a native program has them (the name in the map may be another)")
    sys.exit(1 if without or bare else 0)


if __name__ == "__main__":
    main()

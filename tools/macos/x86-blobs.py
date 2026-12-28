#!/usr/bin/env python3
"""The x86-64 routines of the recording threads as bytes, for the native ARM64 build of the program (ARM64EC).

That build cannot have x86-64 assembly in it, and the title, which stays x86-64 code, calls these routines by their
addresses. So they are assembled here, from the very text the x86-64 build assembles (the `global_asm!` of each source
below: nothing is written twice), and kept in the repository as bytes; the program puts them in executable memory, where
they are x86-64 code to the translator (`victory_loader::x86_blob`).

What differs from the x86-64 build's own, and only because the bytes do not know where the program's functions are:

- `call {name}` is `call qword ptr [rip + victory_slot_name]`, the function's address in a word after the code;
- `[rip + {name}]`, a word of the program's that the routine reads, is such a word too, which holds the value itself
  (only a read into a register, or a jump by it: anything else is refused).

The words are filled in when the bytes are placed.

    tools/macos/x86-blobs.py            writes the generated files
    tools/macos/x86-blobs.py --check    says whether they are what the sources give now (exit 1 if not)

Needs a clang that assembles for x86_64-w64-mingw32: llvm-mingw's (target/llvm-mingw, or VICTORY_LLVM_MINGW) or
Homebrew's llvm.
"""

import os
import re
import struct
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

# (the source with the `global_asm!`, the generated file, the constant's name, the path of `Blob` from there)
# A name of None: the source has functions of assembly instead (`#[unsafe(naked)]`, `naked_asm!`), and each is a
# constant by its own name in capitals, all in the one generated file.
BLOBS = [
    ("crates/victory-loader/src/after.rs", "crates/victory-loader/src/x86_blob/after.rs", "AFTER", "super::Blob"),
    ("crates/victory-loader/src/replay.rs", "crates/victory-loader/src/x86_blob/replay.rs", "REPLAY", "super::Blob"),
    (
        "apps/victory/src/record_threads/install.rs",
        "apps/victory/src/record_threads/x86_blob.rs",
        "INSTALL",
        "victory_loader::x86_blob::Blob",
    ),
    ("crates/victory-loader/src/silent_lock.rs", "crates/victory-loader/src/x86_blob/silent_lock.rs", None, "super::Blob"),
    ("crates/victory-loader/src/stale_job.rs", "crates/victory-loader/src/x86_blob/stale_job.rs", None, "super::Blob"),
    ("crates/victory-loader/src/batch_wait.rs", "crates/victory-loader/src/x86_blob/batch_wait.rs", None, "super::Blob"),
    # (Two more guards of the title's code that the profiles set.)
    ("crates/victory-loader/src/first_level.rs", "crates/victory-loader/src/x86_blob/first_level.rs", None, "super::Blob"),
    ("crates/victory-loader/src/instance_list.rs", "crates/victory-loader/src/x86_blob/instance_list.rs", "GUARDS", "super::Blob"),
    # (The program's own copy, fill and compare, for the title's calls of them in the native ARM64 build.)
    ("crates/victory-alloc/src/own.rs", "apps/victory/src/own_copy/own_bytes.rs", "OWN", "victory_loader::x86_blob::Blob"),
    ("apps/victory/src/own_copy.rs", "apps/victory/src/own_copy/front_bytes.rs", "FRONT", "victory_loader::x86_blob::Blob"),
    # (The prompts' update of a text, in the middle of a function of the title's: the keyboard and mouse modes.)
    (
        "crates/victory-hle/src/full/nativeprompts.rs",
        "crates/victory-hle/src/full/nativeprompts/update_bytes.rs",
        "UPDATE",
        "victory_loader::x86_blob::Blob",
    ),
    # (A test's: x86-64 code that calls a native function and says what became of xmm6 to xmm15.)
    ("crates/victory-loader/src/kept_registers.rs", "crates/victory-loader/src/x86_blob/kept_registers.rs", "KEPT", "super::Blob"),
]


def fail(why):
    sys.exit("x86-blobs: " + why)


def tools():
    """The clang that assembles for x86_64-w64-mingw32, with its arguments."""
    for place in (os.environ.get("VICTORY_LLVM_MINGW"), os.path.join(ROOT, "target/llvm-mingw")):
        if place and os.path.exists(os.path.join(place, "bin/x86_64-w64-mingw32-clang")):
            return [os.path.join(place, "bin/x86_64-w64-mingw32-clang")]
    if os.path.exists("/opt/homebrew/opt/llvm/bin/clang"):
        return ["/opt/homebrew/opt/llvm/bin/clang", "--target=x86_64-w64-mingw32"]
    fail("no clang for x86_64-w64-mingw32 (target/llvm-mingw, VICTORY_LLVM_MINGW or Homebrew's llvm)")


def literal(src, at):
    """The string literal that starts at src[at] == '"': its text, and where it ends."""
    end = at + 1
    while src[end] != '"':
        if src[end] == "\\":
            fail("an escape in the assembly's text: not read here")
        end += 1
    return src[at + 1 : end], end + 1


def template(src, path):
    """The text of the file's `global_asm!`, and the names it is given (`name = sym ..`).

    Several of them are one text, in the file's order (to the compiler they are one piece of assembly too). A name is
    then called by the thing of the program's it stands for, in small letters (`go = sym GO_SET` is `go_set`), since
    each block may give the same name to another thing; with one block the names are the block's own."""
    starts = [m.end() for m in re.finditer(r"std::arch::global_asm!\(", src)]
    if not starts:
        fail(f"{path}: no global_asm!")
    whole, all_names = "", []
    for start in starts:
        text, names, at = pieces_from(src, start, path)
        if not re.match(r"[\s,]*\);", src[at:]):
            fail(f"{path}: a global_asm! does not end after its names")
        if len(starts) > 1:
            for name, thing in names:
                text = text.replace("{" + name + "}", "{" + thing.lower() + "}")
            names = [(thing.lower(), thing) for _, thing in names]
        whole += ("\n" if whole else "") + text
        all_names += [name for name, _ in names if name not in all_names]
    return whole, all_names


def functions(src, path):
    """The file's functions of assembly: each one's name, text and names."""
    found = []
    for m in re.finditer(r"#\[unsafe\(naked\)\]\s*(?:pub(?:\([\w:]+\))?\s+)?unsafe extern \"\w+\" fn (\w+)\([^)]*\)\s*\{\s*core::arch::naked_asm!\(", src):
        text, names, at = pieces_from(src, m.end(), path)
        if not re.match(r"[\s,]*\)\s*;?\s*\}", src[at:]):
            fail(f"{path}: {m.group(1)}: the naked_asm! does not end after its names")
        found.append((m.group(1), text, [name for name, _ in names]))
    if not found:
        fail(f"{path}: no function of assembly")
    return found


def pieces_from(src, start, path):
    """The pieces of text from `start` on as one text, the names after them, and where those end."""
    macros = {}
    for m in re.finditer(r"macro_rules!\s+(\w+)\s*\{\s*\(\)\s*=>\s*\{\s*", src):
        macros[m.group(1)], end = literal(src, m.end())
        if not re.match(r"\s*\}\s*;?\s*\}", src[end:]):
            fail(f"{path}: the macro {m.group(1)}! is more than one piece of text")
    at, text, depth, pieces = start, "", 0, 0
    while True:
        rest = src[at:]
        blank = re.match(r"(?:[\s,]|//[^\n]*\n)+", rest)
        if blank:
            at += blank.end()
            continue
        if rest.startswith("concat!("):
            # (At the top a concat! is a piece like any other: a line of its own after the piece before.)
            text += "\n" if pieces and not depth else ""
            pieces += 1
            at, depth = at + len("concat!("), depth + 1
        elif rest.startswith('"'):
            piece, at = literal(src, at)
            # (Pieces given one after another are lines of their own to the compiler; inside concat! they are one text.)
            text += ("\n" if pieces and not depth else "") + piece
            pieces += 0 if depth else 1
        elif re.match(r"(\w+)!\(\)", rest):
            m = re.match(r"(\w+)!\(\)", rest)
            if m.group(1) not in macros:
                fail(f"{path}: the macro {m.group(1)}! is not one of the file's")
            text += ("\n" if pieces and not depth else "") + macros[m.group(1)]
            pieces += 0 if depth else 1
            at += m.end()
        elif rest.startswith(")") and depth:
            at, depth = at + 1, depth - 1
        else:
            break
    names = []
    while True:
        m = re.match(r"(?:[\s,]|//[^\n]*\n)*(\w+)\s*=\s*sym\s+(?:\w+::)*(\w+)", src[at:])
        if not m:
            break
        names.append((m.group(1), m.group(2)))
        at += m.end()
    return text, names, at


def assembly(text, names, path):
    """The text for the assembler: the program's own names as words after the code."""
    used = []

    def slot(m):
        if m.group(2) not in names:
            fail(f"{path}: {{{m.group(2)}}} is not among the names")
        if m.group(2) not in used:
            used.append(m.group(2))
        return m.group(1) + "[rip + victory_slot_" + m.group(2) + "]"

    # A word of the program's is read into a register, or a jump goes by it: its address taken (`lea`) or a store to it
    # would mean something else in the bytes, where the word is a copy in memory that cannot be written.
    read = re.compile(
        r"\s*(?:\w+:\s*)?(?:(?:mov|add|sub|cmp|and|or|xor|test)\s+\w+,\s*\[rip \+ \{\w+\}\]"
        r"|(?:jmp|call)\s+(?:qword ptr\s+)?\[rip \+ \{\w+\}\]"
        r"|(?:cmp|test)\s+(?:byte|word|dword|qword) ptr \[rip \+ \{\w+\}\],\s*\w+)\s*$"
    )
    for line in text.split("\n"):
        if "{" in line and not re.match(r"\s*(?:\w+:\s*)?call \{\w+\}\s*$", line) and not read.match(line):
            fail(f"{path}: a name is used in a way not known here: {line.strip()}")
    text = re.sub(r"(call )\{(\w+)\}", lambda m: slot(m).replace("call ", "call qword ptr "), text)
    text = re.sub(r"()\[rip \+ \{(\w+)\}\]", slot, text)
    if "{" in text or "}" in text:
        fail(f"{path}: a name is used in a way not known here: " + re.search(r".*[{}].*", text).group(0).strip())
    if sorted(used) != sorted(names):
        fail(f"{path}: names not used: {sorted(set(names) - set(used))}")
    words = "".join(f"    .globl victory_slot_{n}\nvictory_slot_{n}:\n    .quad 0\n" for n in names)
    return (
        "    .intel_syntax noprefix\n    .text\n    .globl victory_blob_start\nvictory_blob_start:\n"
        + text
        + "\n    .globl victory_blob_end\nvictory_blob_end:\n    .balign 8, 0xCC\n"
        + words
    )


def assembled(asm, path):
    """The code's bytes, its labels (name, offset) and the unwinding data (`.xdata`), if it has any."""
    with tempfile.TemporaryDirectory() as d:
        s, o = os.path.join(d, "blob.s"), os.path.join(d, "blob.o")
        with open(s, "w") as f:
            f.write(asm)
        r = subprocess.run(tools() + ["-c", "-x", "assembler", s, "-o", o], capture_output=True, text=True)
        if r.returncode != 0:
            fail(f"{path}: the assembler: {r.stderr}")
        obj = open(o, "rb").read()
    # The object file (COFF), read here: its sections, its symbols, and what the assembler left to a linker.
    machine, sections, _, symbols_at, symbols, optional, _ = struct.unpack_from("<HHIIIHH", obj, 0)
    if machine != 0x8664 or optional != 0:
        fail(f"{path}: not an x86-64 object")
    strings = symbols_at + 18 * symbols

    def name_of(raw):
        if raw[:4] == b"\0\0\0\0":
            at = strings + struct.unpack("<I", raw[4:])[0]
            return obj[at : obj.index(b"\0", at)].decode()
        return raw.rstrip(b"\0").decode()

    section = {}
    for i in range(sections):
        at = 20 + 40 * i
        size, data_at, relocs_at, _, relocs = struct.unpack_from("<IIIIH", obj, at + 16)
        section[name_of(obj[at : at + 8])] = (i + 1, bytearray(obj[data_at : data_at + size]), relocs_at, relocs)
    if ".text" not in section:
        fail(f"{path}: no code")
    text_number, code, relocs_at, relocs = section[".text"]
    symbol, labels, i = [], [], 0
    while i < symbols:
        at = symbols_at + 18 * i
        value, number, _, storage, aux = struct.unpack_from("<IhHBB", obj, at + 8)
        name = name_of(obj[at : at + 8])
        symbol += [(name, value, number)] + [None] * aux
        if number == text_number and storage == 2:
            labels.append((name, value))
        i += 1 + aux
    # A name of the code's own that the assembler left for a linker is put in here: all of it is one piece.
    for i in range(relocs):
        at, index, kind = struct.unpack_from("<IIH", obj, relocs_at + 10 * i)
        name, value, number = symbol[index]
        if kind != 4 or number != text_number:
            fail(f"{path}: the code names {name}, which is not its own (relocation of kind {kind})")
        addend = struct.unpack_from("<i", code, at)[0]
        struct.pack_into("<i", code, at, value + addend - (at + 4))
    xdata = bytes(section[".xdata"][1]) if ".xdata" in section else b""
    if ".xdata" in section and section[".xdata"][3]:
        fail(f"{path}: the unwinding data names something (a handler): not kept here")
    labels.sort(key=lambda label: (label[1], label[0]))
    # The words are the last of the code.
    end = dict(labels)["victory_blob_end"]
    if len(code) % 8 or any(code[at] != 0 for name, at in labels if name.startswith("victory_slot_") for at in range(at, at + 8)):
        fail(f"{path}: the words after the code are not as expected")
    if end > len(code):
        fail(f"{path}: the code's end is past its bytes")
    return bytes(code), labels, xdata


def rust(source, name, blob, code, labels, xdata, more=False):
    def rows(data):
        lines = [", ".join(f"0x{b:02x}" for b in data[at : at + 20]) for at in range(0, len(data), 20)]
        return "".join(f"        {line},\n" for line in lines)

    marks = "".join(f'        ("{label}", {at:#x}),\n' for label, at in labels)
    head = (
        ""
        if more
        else f"// GENERATED by tools/macos/x86-blobs.py from the assembly in {source}: not to be edited.\n"
        f"// (`tools/macos/x86-blobs.py --check` says whether it is still what that assembly gives.)\n\n"
    )
    return (
        head
        + f"/// The x86-64 code of `{source}`'s assembly (`{name}`), its labels, and its unwinding data.\n"
        + f"pub(crate) static {name}: {blob} = {blob} {{\n"
        f"    code: &[\n{rows(code)}    ],\n"
        f"    labels: &[\n{marks}    ],\n"
        f"    unwind: &[\n{rows(xdata)}    ],\n"
        f"}};\n"
    )


def main():
    check = sys.argv[1:] == ["--check"]
    if sys.argv[1:] and not check:
        fail("usage: x86-blobs.py [--check]")
    stale = []
    for source, generated, name, blob in BLOBS:
        src = open(os.path.join(ROOT, source)).read()
        each = [(name, *template(src, source))] if name else [(f.upper(), text, names) for f, text, names in functions(src, source)]
        out, said = "", []
        for constant, text, names in each:
            code, labels, xdata = assembled(assembly(text, names, source), source)
            out += ("\n" if out else "") + rust(source, constant, blob, code, labels, xdata, bool(out))
            said.append(f"{constant}: {len(code)} bytes of code, {len(labels)} labels, {len(xdata)} bytes of unwinding data")
        path = os.path.join(ROOT, generated)
        if check:
            if not os.path.exists(path) or open(path).read() != out:
                stale.append(generated)
        else:
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "w") as f:
                f.write(out)
            print(f"x86-blobs: {generated}: " + "; ".join(said))
    if stale:
        fail("not what the sources give now: " + ", ".join(stale) + " (run tools/macos/x86-blobs.py)")
    if check:
        print("x86-blobs: the generated files are what the sources give")


if __name__ == "__main__":
    main()

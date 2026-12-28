#!/usr/bin/env python3
"""Entry thunks of our own for the native ARM64 build of the program (ARM64EC), without loads and stores of PAIRS of
vector registers.

    arm64ec-entry-thunks.py --out THUNKS.s [--report FILE] OBJECT_OR_ARCHIVE...
    arm64ec-entry-thunks.py --self-test

Every call from x86-64 code into a native function of the program goes through an entry thunk, which the compiler
makes, one for each kind of signature (`$ientry_thunk$cdecl$i8$i8i8` and so on; 38 in the program of 27 December
2026). x86-64 code may count on xmm6 to xmm15 whole, native code keeps the low halves of v8 to v15 alone, so the
thunk saves v6 to v15 whole and brings them back: five `stp q, q` and five `ldp q, q`. In a process of an ARM64 Wine
one such instruction costs about 2.3 ns (measured on 27 December 2026, crates/victory-alloc/src/own_arm.rs and
.cargo/config.toml say more), which makes some 23 ns of every such call. The compiler's setting that takes such
pairs out of ordinary code (`slow-paired-128`) does not reach the thunks, nor do `disable-ldp` and `disable-stp`.

The thunks are COMDAT sections, of which the linker keeps the first it meets. So this script reads the objects that
are about to be linked, takes each entry thunk the compiler made, and writes it again as assembly with the same
name, to be assembled and given to the linker before all of them:

- each `stp qA, qB, [sp, ...]` of the thunk's start and each `ldp qA, qB, [sp, ...]` of its end becomes two single
  `str` or `ldr` at the same places of the stack, with the unwind directives of single registers;
- what else the start and the end hold (`str x19`, `stp x29, x30`, `add x29, sp`) is written as it was, with its
  directive;
- all between is the compiler's own, word for word (`.inst`), but for the instructions that name a symbol, which
  name it again.

A thunk in which anything else is met is left as the compiler's, and the report says which and why. Nothing is run
or measured here; arm64ec-mingw-link.sh calls this with VICTORY_ENTRY_THUNKS=own in the environment.

Measured the same day, in a small program (an ARM64 Wine 11.23, no game): a call from x86-64 code into a native
function costs 29.5 to 31.8 ns through the compiler's thunks and 29.5 to 29.6 through these; on six threads at once
37.0 to 37.6 and 33.6. So 0 to 3 ns a call, not 23: it is the LOADS of pairs that are slow there (64 bytes by two of
them 11.0 ns; stores of pairs cost what single ones do), and a thunk's five do not show in the cost of the whole
call. This stays off, behind its variable.

Ours (27 December 2026). The way is Nina's (her reading of dc1586a5).
"""
import struct
import sys

ARM64EC = 0xA641
PREFIX = "$ientry_thunk$"
# IMAGE_REL_ARM64_*
BRANCH26, PAGEBASE_REL21, PAGEOFFSET_12A, PAGEOFFSET_12L = 3, 4, 6, 7


class Left(Exception):
    """This thunk is left as the compiler's."""


def members(data):
    """The files of an archive (an .rlib, an .a), or the file itself."""
    if not data.startswith(b"!<arch>\n"):
        yield data
        return
    at = 8
    while at + 60 <= len(data):
        name, size = data[at:at + 16], int(data[at + 48:at + 58].split()[0] or b"0")
        body = data[at + 60:at + 60 + size]
        if name.startswith(b"#1/"):  # (BSD: the name lies before the file)
            body = body[int(name[3:].split()[0]):]
        yield body
        at += 60 + size + (size & 1)


def coff(data):
    """(sections, symbols) of an ARM64EC object, or None for anything else (bitcode, metadata, another machine)."""
    if len(data) < 56:
        return None
    big = data[:4] == b"\0\0\xff\xff"
    if big:
        version, machine = struct.unpack_from("<HH", data, 4)
        if version < 2 or machine != ARM64EC:
            return None
        count, symbols_at, symbols = struct.unpack_from("<III", data, 44)
        headers, record, number = 56, 20, "<i"
    else:
        machine, count, _, symbols_at, symbols, optional, _ = struct.unpack_from("<HHIIIHH", data, 0)
        if machine != ARM64EC:
            return None
        headers, record, number = 20 + optional, 18, "<h"
    strings = symbols_at + symbols * record

    def text(raw):
        if raw[:4] == b"\0\0\0\0":
            start = strings + struct.unpack_from("<I", raw, 4)[0]
            return data[start:data.index(b"\0", start)].decode("latin-1")
        return raw.rstrip(b"\0").decode("latin-1")

    sections = []
    for i in range(count):
        h = headers + 40 * i
        raw = data[h:h + 8].rstrip(b"\0")
        if raw.startswith(b"/"):
            start = strings + int(raw[1:])
            raw = data[start:data.index(b"\0", start)]
        size, at, relocs_at = struct.unpack_from("<III", data, h + 16)
        relocs, _, flags = struct.unpack_from("<HHI", data, h + 32)
        if flags & 0x01000000:  # (more than 65535 relocations: no thunk has them)
            relocs = -1
        sections.append({"name": raw.decode("latin-1"), "data": data[at:at + size], "relocs_at": relocs_at, "relocs": relocs, "flags": flags, "selection": None, "symbols": []})
    table, i = [], 0
    while i < symbols:
        s = symbols_at + i * record
        value = struct.unpack_from("<I", data, s + 8)[0]
        section = struct.unpack_from(number, data, s + 12)[0]
        kind, storage, aux = struct.unpack_from("<HBB", data, s + record - 4)
        name = text(data[s:s + 8])
        table.append({"name": name, "value": value, "section": section, "storage": storage})
        table.extend([None] * aux)
        if 0 < section <= count:
            sections[section - 1]["symbols"].append((name, value, storage))
            # The section's own symbol: its second record says how the linker chooses among sections alike.
            if storage == 3 and value == 0 and aux and name == sections[section - 1]["name"]:
                sections[section - 1]["selection"] = data[s + record + 14]
        i += 1 + aux
    for sec in sections:
        sec["relocations"] = {}
        for r in range(max(sec["relocs"], 0)):
            where, symbol, kind = struct.unpack_from("<IIH", data, sec["relocs_at"] + 10 * r)
            sec["relocations"][where] = (table[symbol], kind)
    return sections, table


def pair(word):
    """(load, how, first, second, base, offset) of a load or store of a pair of vector registers of 128 bits."""
    if word >> 30 != 2 or (word >> 27) & 7 != 5 or not (word >> 26) & 1:
        return None
    how = {1: "post", 2: "at", 3: "pre"}.get((word >> 23) & 7)
    if how is None:
        return None
    offset = (word >> 15) & 0x7F
    offset = (offset - 128 if offset & 0x40 else offset) * 16
    return bool((word >> 22) & 1), how, word & 31, (word >> 10) & 31, (word >> 5) & 31, offset


def singles(word):
    """The two single instructions for a pair on the stack, each with its unwind directive; None for any other word."""
    p = pair(word)
    if p is None:
        return None
    load, how, first, second, base, offset = p
    if base != 31:
        raise Left("a pair of vector registers that is not on the stack")
    op = "ldr" if load else "str"
    if how == "at":
        if offset < 0:
            raise Left("a pair of vector registers below the stack pointer")
        return [(f"{op} q{first}, [sp, #{offset}]", f".seh_save_any_reg q{first}, {offset}"),
                (f"{op} q{second}, [sp, #{offset + 16}]", f".seh_save_any_reg q{second}, {offset + 16}")]
    if how == "pre" and not load and -256 <= offset < 0:
        return [(f"str q{first}, [sp, #{offset}]!", f".seh_save_any_reg_x q{first}, {-offset}"),
                (f"str q{second}, [sp, #16]", f".seh_save_any_reg q{second}, 16")]
    if how == "post" and load and 0 < offset <= 255:
        return [(f"ldr q{second}, [sp, #16]", f".seh_save_any_reg q{second}, 16"),
                (f"ldr q{first}, [sp], #{offset}", f".seh_save_any_reg_x q{first}, {offset}")]
    raise Left("a pair of vector registers that moves the stack pointer in a way not known here")


def frame(word, start):
    """An instruction of a thunk's start (or of its end) that is none of a pair, with its unwind directive."""
    rt, rn, rt2 = word & 31, (word >> 5) & 31, (word >> 10) & 31
    load = "ld" if not start else "st"
    # stp / ldp x29, x30, [sp, #n]
    if word & 0xFFC00000 == (0xA9000000 if start else 0xA9400000) and (rt, rt2, rn) == (29, 30, 31):
        n = ((word >> 15) & 0x7F) * 8
        if not word & 0x00200000 and n <= 504:
            return f"{load}p x29, x30, [sp, #{n}]", f".seh_save_fplr {n}"
    # stp / ldp of two registers the function keeps, one after the other
    if word & 0xFFC00000 == (0xA9000000 if start else 0xA9400000) and rn == 31 and 19 <= rt <= 27 and rt2 == rt + 1:
        n = ((word >> 15) & 0x7F) * 8
        if not word & 0x00200000 and n <= 504:
            return f"{load}p x{rt}, x{rt2}, [sp, #{n}]", f".seh_save_regp x{rt}, {n}"
    # str / ldr of one register the function keeps
    # (The unwind code holds no more than 504; the assembler takes a larger number and writes another register for it.)
    if word & 0xFFC00000 == (0xF9000000 if start else 0xF9400000) and rn == 31 and 19 <= rt <= 28:
        n = ((word >> 10) & 0xFFF) * 8
        if n > 504:
            raise Left(f"a register kept {n} bytes up the stack, more than its unwind code can say")
        return f"{load}r x{rt}, [sp, #{n}]", f".seh_save_reg x{rt}, {n}"
    # add x29, sp, #n
    # (Its unwind code counts in eights, to 2040.)
    if start and word & 0xFFC003FF == 0x910003FD:
        n = (word >> 10) & 0xFFF
        if n % 8 or n > 2040:
            raise Left(f"a frame pointer {n} bytes up the stack, which its unwind code cannot say")
        return f"add x29, sp, #{n}", f".seh_add_fp {n}"
    return None


def relative(word):
    """Whether the instruction reckons from its own address."""
    return (word & 0x7C000000 == 0x14000000 or word & 0xFF000010 == 0x54000000 or word & 0x7E000000 == 0x34000000
            or word & 0x7E000000 == 0x36000000 or word & 0x1F000000 == 0x10000000 or word & 0x3B000000 == 0x18000000)


def named(word, symbol, kind):
    """An instruction that names a symbol, as text."""
    if symbol is None or symbol["storage"] != 2:
        raise Left("an instruction that names a symbol no other file can see")
    name = '"' + symbol["name"] + '"'
    rd, rn = word & 31, (word >> 5) & 31
    if kind == PAGEBASE_REL21 and word & 0x9F000000 == 0x90000000 and word & 0x60FFFFE0 == 0:
        return f"adrp x{rd}, {name}"
    if kind == PAGEOFFSET_12L and word & 0xFFC00000 == 0xF9400000 and word & 0x003FFC00 == 0:
        return f"ldr x{rd}, [x{rn}, :lo12:{name}]"
    if kind == PAGEOFFSET_12A and word & 0xFFC00000 == 0x91000000 and word & 0x003FFC00 == 0:
        return f"add x{rd}, x{rn}, :lo12:{name}"
    if kind == BRANCH26 and word & 0x7C000000 == 0x14000000 and word & 0x03FFFFFF == 0:
        return f"{'bl' if word >> 31 else 'b'} {name}"
    raise Left(f"a kind of reference to a symbol not known here ({kind}, {word:#010x})")


def again(name, section):
    """The thunk as assembly of our own, and how many pairs it had."""
    if section["selection"] != 2:
        raise Left(f"its section is not one of which the linker keeps any ({section['selection']})")
    functions = [s for s in section["symbols"] if s[2] == 2]
    if functions != [(name, 0, 2)]:
        raise Left("its section holds more than the thunk")
    code = section["data"]
    if section["relocs"] < 0 or len(code) % 4 or len(code) < 8:
        raise Left("its size or its relocations are not a thunk's")
    words = list(struct.unpack(f"<{len(code) // 4}I", code))
    relocations = section["relocations"]
    last = len(words) - 1
    if words[last] & 0xFFFFFC1F != 0xD61F0000:
        raise Left("it does not end in a jump through a register")
    # The start: pairs on the stack and what else a start may hold, until anything else.
    start, pairs, n = [], 0, 0
    while n < last and n * 4 not in relocations:
        both = singles(words[n])
        if both is None:
            one = frame(words[n], True)
            if one is None:
                break
            start.append(one)
        else:
            start.extend(both)
            pairs += 1
        n += 1
    # (A start that ends anywhere else was cut short by something not known here, and what it holds after that would
    # stand in the middle without its unwind directive.)
    if not start or not start[-1][0].startswith("add x29, sp, #"):
        raise Left("its start does not end in the frame pointer being set")
    # The end, from the jump back.
    end, m = [], last
    while m > n and (m - 1) * 4 not in relocations:
        both = singles(words[m - 1])
        if both is None:
            one = frame(words[m - 1], False)
            if one is None:
                break
            end[:0] = [one]
        else:
            end[:0] = both
            pairs += 1
        m -= 1
    if not pairs:
        raise Left("no pair of vector registers in it")
    # What the end brings back is what the start kept, each from its own place, and the stack goes up by what it went
    # down (Lada's): an end cut short by something not known here would leave a stretch where the unwinding is wrong.
    kept = sorted(directive for _, directive in start if not directive.startswith(".seh_add_fp"))
    if kept != sorted(directive for _, directive in end):
        raise Left("its end does not bring back what its start kept")
    middle = []
    for i in range(n, m):
        word = words[i]
        if pair(word) is not None:
            raise Left("a pair of vector registers outside its start and its end")
        if i * 4 in relocations:
            middle.append(named(word, *relocations[i * 4]))
        elif relative(word):
            raise Left(f"an instruction that reckons from its own address ({word:#010x})")
        else:
            middle.append(f".inst {word:#010x}")
    if any(4 * i in relocations for i in list(range(n)) + list(range(m, last + 1))):
        raise Left("a reference to a symbol in its start or its end")
    quoted = '"' + name + '"'
    out = [f'    .def {quoted}; .scl 2; .type 32; .endef',
           f'    .section {section["name"]},"xr",discard,{quoted}',
           f'    .globl {quoted}',
           '    .p2align 2',
           f'{quoted}:',
           f'.seh_proc {quoted}']
    for text, directive in start:
        out += [f"    {text}", f"    {directive}"]
    out.append("    .seh_endprologue")
    out += [f"    {text}" for text in middle]
    out.append("    .seh_startepilogue")
    for text, directive in end:
        out += [f"    {text}", f"    {directive}"]
    out.append("    .seh_endepilogue")
    out.append(f"    br x{(words[last] >> 5) & 31}")
    out += ["    .seh_endfunclet", "    .seh_endproc", ""]
    return "\n".join(out), pairs


def thunks(paths):
    """Each entry thunk met in the files, once: its name, and its section in the first file that has it."""
    met, unread = {}, []
    for path in paths:
        try:
            with open(path, "rb") as f:
                data = f.read()
        except OSError:
            continue  # (an option of the linker's, or a library named and not found here)
        for member in members(data):
            try:
                parsed = coff(member)
            except (struct.error, ValueError, IndexError) as why:
                # (An ARM64EC object by its first bytes, and not read: said in the report.)
                unread.append(f"{path}: {type(why).__name__}: {why}")
                continue
            if parsed is None:
                continue
            for section in parsed[0]:
                for name, _, storage in section["symbols"]:
                    if storage == 2 and name.startswith(PREFIX):
                        met.setdefault(name, section)
    return met, unread


def written(paths):
    met, unread = thunks(paths)
    text, ours, left, pairs = [], [], [], 0
    for name in sorted(met):
        try:
            one, had = again(name, met[name])
        except Left as why:
            left.append(f"{name}: {why}")
            continue
        text.append(one)
        ours.append(name)
        pairs += had
    report = [f"entry thunks: {len(met)} met, {len(ours)} written again without pairs of vector registers ({pairs} pairs, {2 * pairs} single loads and stores in their place), {len(left)} left as the compiler's"]
    report += [f"  ours: {name}" for name in ours] + [f"  LEFT: {why}" for why in left] + [f"  NOT READ: {why}" for why in unread]
    if not ours:
        sys.stderr.write("\n".join(report) + "\n")
        sys.exit("arm64ec-entry-thunks: no entry thunk was written again: the program would be the compiler's own with a file that says otherwise")
    return "\n".join(text), "\n".join(report) + "\n"


def self_test():
    """An object made here with one thunk in it, the words of one in the program of 27 December 2026."""
    words = [0xADBA9FE6, 0xAD0127E8, 0xAD022FEA, 0xAD0337EC, 0xAD043FEE, 0xF90053F3, 0xA90AFBFD, 0x9102A3FD, 0xAA0003F3, 0xD63F0120,
             0x90000008, 0xF9400100, 0xAA1303E8, 0xA94AFBFD, 0xF94053F3, 0xAD443FEE, 0xAD4337EC, 0xAD422FEA, 0xAD4127E8, 0xACC59FE6, 0xD61F0000]
    name, section_name = "$ientry_thunk$cdecl$m16$i8", ".wowthk$aa"
    code = struct.pack(f"<{len(words)}I", *words)
    strings = b"".join(s.encode() + b"\0" for s in (section_name, name, "__os_arm64x_dispatch_ret"))
    at = {section_name: 4, name: 4 + len(section_name) + 1, "__os_arm64x_dispatch_ret": 4 + len(section_name) + 1 + len(name) + 1}
    symbol = lambda n, value, section, storage, aux: struct.pack("<IIIhHBB", 0, at[n], value, section, 0x20 if storage == 2 and section else 0, storage, aux)
    table = symbol(section_name, 0, 1, 3, 1) + struct.pack("<IHHIHBBH", len(code), 2, 0, 0, 0, 2, 0, 0) + symbol(name, 0, 1, 2, 0) + symbol("__os_arm64x_dispatch_ret", 0, 0, 2, 0)
    relocs = struct.pack("<IIH", 40, 3, PAGEBASE_REL21) + struct.pack("<IIH", 44, 3, PAGEOFFSET_12L)
    data_at = 20 + 40
    header = struct.pack("<HHIIIHH", ARM64EC, 1, 0, data_at + len(code) + len(relocs), 4, 0, 0)
    section = f"/{at[section_name]}".encode().ljust(8, b"\0") + struct.pack("<IIIIIIHHI", 0, 0, len(code), data_at, data_at + len(code), 0, 2, 0, 0x60501020)
    obj = header + section + code + relocs + table + struct.pack("<I", 4 + len(strings)) + strings
    archive = b"!<arch>\n" + b"x.o/".ljust(16) + b"0".ljust(12) + b"0".ljust(6) + b"0".ljust(6) + b"644".ljust(8) + str(len(obj)).encode().ljust(10) + b"`\n" + obj
    for data in (obj, archive):
        (sections, _), = [coff(m) for m in members(data)]
        relocations = dict(sections[0]["relocations"])
        text, pairs = again(name, sections[0])
        want = """    .def "$ientry_thunk$cdecl$m16$i8"; .scl 2; .type 32; .endef
    .section .wowthk$aa,"xr",discard,"$ientry_thunk$cdecl$m16$i8"
    .globl "$ientry_thunk$cdecl$m16$i8"
    .p2align 2
"$ientry_thunk$cdecl$m16$i8":
.seh_proc "$ientry_thunk$cdecl$m16$i8"
    str q6, [sp, #-176]!
    .seh_save_any_reg_x q6, 176
    str q7, [sp, #16]
    .seh_save_any_reg q7, 16
    str q8, [sp, #32]
    .seh_save_any_reg q8, 32
    str q9, [sp, #48]
    .seh_save_any_reg q9, 48
    str q10, [sp, #64]
    .seh_save_any_reg q10, 64
    str q11, [sp, #80]
    .seh_save_any_reg q11, 80
    str q12, [sp, #96]
    .seh_save_any_reg q12, 96
    str q13, [sp, #112]
    .seh_save_any_reg q13, 112
    str q14, [sp, #128]
    .seh_save_any_reg q14, 128
    str q15, [sp, #144]
    .seh_save_any_reg q15, 144
    str x19, [sp, #160]
    .seh_save_reg x19, 160
    stp x29, x30, [sp, #168]
    .seh_save_fplr 168
    add x29, sp, #168
    .seh_add_fp 168
    .seh_endprologue
    .inst 0xaa0003f3
    .inst 0xd63f0120
    adrp x8, "__os_arm64x_dispatch_ret"
    ldr x0, [x8, :lo12:"__os_arm64x_dispatch_ret"]
    .inst 0xaa1303e8
    .seh_startepilogue
    ldp x29, x30, [sp, #168]
    .seh_save_fplr 168
    ldr x19, [sp, #160]
    .seh_save_reg x19, 160
    ldr q14, [sp, #128]
    .seh_save_any_reg q14, 128
    ldr q15, [sp, #144]
    .seh_save_any_reg q15, 144
    ldr q12, [sp, #96]
    .seh_save_any_reg q12, 96
    ldr q13, [sp, #112]
    .seh_save_any_reg q13, 112
    ldr q10, [sp, #64]
    .seh_save_any_reg q10, 64
    ldr q11, [sp, #80]
    .seh_save_any_reg q11, 80
    ldr q8, [sp, #32]
    .seh_save_any_reg q8, 32
    ldr q9, [sp, #48]
    .seh_save_any_reg q9, 48
    ldr q7, [sp, #16]
    .seh_save_any_reg q7, 16
    ldr q6, [sp], #176
    .seh_save_any_reg_x q6, 176
    .seh_endepilogue
    br x0
    .seh_endfunclet
    .seh_endproc
"""
        if text != want or pairs != 10:
            sys.stdout.write(text)
            sys.exit(f"arm64ec-entry-thunks: the self-test's thunk is not written as expected ({pairs} pairs)")
    # What must be left: a pair in the middle, a branch, a section of another kind.
    cases = (
        (lambda w: w[:9] + [0xAD0127E8] + w[10:], "outside its start"),
        (lambda w: w[:9] + [0x14000002] + w[10:], "reckons from its own address"),
        # (sub sp, sp, #16 before the frame pointer is set; and one before the frame pointer comes back)
        (lambda w: w[:6] + [0xD10043FF] + w[6:], "does not end in the frame pointer"),
        (lambda w: w[:14] + [0xD10043FF] + w[14:], "does not bring back"),
    )
    for change, why in cases:
        changed = change(words)
        sections[0]["data"] = struct.pack(f"<{len(changed)}I", *changed)
        # (The two references to the symbol stand where they stood.)
        moved = len(changed) - len(words) if changed[:10] != words[:10] else 0
        sections[0]["relocations"] = {where + 4 * moved: what for where, what in relocations.items()}
        try:
            again(name, sections[0])
            sys.exit("arm64ec-entry-thunks: a thunk that must be left was written")
        except Left as left:
            if why not in str(left):
                sys.exit(f"arm64ec-entry-thunks: left for another reason: {left}")
    print("arm64ec-entry-thunks: self-test ok")


def main():
    args = sys.argv[1:]
    if args == ["--self-test"]:
        return self_test()
    out = report = None
    while args and args[0] in ("--out", "--report"):
        if args[0] == "--out":
            out = args[1]
        else:
            report = args[1]
        args = args[2:]
    if out is None:
        sys.exit(__doc__)
    text, said = written(args)
    with open(out, "w") as f:
        f.write("// Made by tools/macos/arm64ec-entry-thunks.py from the objects of this link.\n" + text)
    if report:
        with open(report, "w") as f:
            f.write(said)
    sys.stderr.write(said.splitlines()[0] + "\n")


if __name__ == "__main__":
    main()

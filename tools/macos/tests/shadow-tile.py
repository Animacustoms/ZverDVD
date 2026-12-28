#!/usr/bin/env python3
"""Checks what VICTORY_SHADOW_TILE_WAVES makes of its two programs: in the translation with the switch (<hash>.1.dxil)
both reductions over the wave, the smallest and the largest depth, are stored for the other half of the wave and put
together with its own; in the one without it (<hash>.0.dxil) neither is.
Usage: shadow-tile.py <folder>, the folder the test shadow_tile::tests::the_titles_two_programs_lose_one_branch of
victory-gpu wrote (VICTORY_TEST_DUMP_OUT; the programs are the title's and are not in the repository).
LLVM_DIS names llvm-dis (Homebrew's by default)."""
import os, re, subprocess, sys

DIS = os.environ.get("LLVM_DIS", "/opt/homebrew/opt/llvm/bin/llvm-dis")


def bits(data):
    return "".join(format(byte, "08b")[::-1] for byte in data)


def packed(text, width):
    """The bits of a string's characters, 8 or 7 each, or 6-bit groups of five with a bit for "more" (width 6)."""
    if width != 6:
        return "".join(format(ord(c), f"0{width}b")[::-1] for c in text)
    out = ""
    for value in map(ord, text):
        while True:
            low, value = value & 31, value >> 5
            out += format(low | (32 if value else 0), "06b")[::-1]
            if not value:
                break
    return out


def readable(bitcode):
    """The data layout gives i8 and i1 32 bits, which llvm-dis refuses: 8 there."""
    text = bits(bitcode)
    for old, new in (("i8:32", "i8:08"), ("i1:32", "i1:08")):
        for width in (8, 7, 6):
            was, now = packed(old, width), packed(new, width)
            at = text.find(was)
            if len(was) == len(now) and at >= 0:
                text = text[:at] + now + text[at + len(was):]
                break
    return bytes(int(text[i:i + 8][::-1], 2) for i in range(0, len(text), 8))


def assembly(path):
    data = open(path, "rb").read()
    code = data[data.index(b"BC\xc0\xde"):]
    code = readable(code[:16384]) + code[16384:]
    done = subprocess.run([DIS, "-", "-o", "-"], input=code, capture_output=True)
    if done.returncode:
        sys.exit(f"{path}: {done.stderr.decode()[:300]}")
    return done.stdout.decode("latin1")


def handed_over(text):
    """For the smallest (2) and the largest (3): is the half's answer stored in the halves' memory, a barrier for the
    group next, and the two halves' answers, read from there, put together by the same operation."""
    found = {}
    for value, kind in re.findall(r"(%\d+) = call float @dx\.op\.waveActiveOp\.f32\(i32 119, float %\d+, i8 ([23]), i8 0\)", text):
        operation = {"2": 36, "3": 35}[kind]  # FMin, FMax
        after = text[text.index(f"{value} = call float"):]
        after = after[:after.find("\n\n")]  # (the rest of its block)
        steps = re.search(
            rf"(%\d+) = bitcast float {value} to i32\n.*?getelementptr \[8 x i32\], ptr addrspace\(3\) (@exchange\d+), .*?"
            rf"store i32 \1, ptr addrspace\(3\) %\d+, align 4\n\s+call void @dx\.op\.barrier\(i32 80, i32 9\)\n"
            rf".*?\2, .*?load i32.*?\2, .*?load i32.*?call float @dx\.op\.binary\.f32\(i32 {operation}, ",
            after, re.S)
        found.setdefault(kind, []).append(bool(steps))
    return found


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    names = sorted(n[:16] for n in os.listdir(sys.argv[1]) if n.endswith(".1.dxil"))
    if len(names) != 2:
        sys.exit(f"{len(names)} programs in {sys.argv[1]}, not two")
    wrong = 0
    for name in names:
        for switch, expected in ((0, False), (1, True)):
            text = assembly(os.path.join(sys.argv[1], f"{name}.{switch}.dxil"))
            found = handed_over(text)
            good = found == {"2": [expected], "3": [expected]}
            wrong += not good
            print(f"{name}, switch {switch}: smallest {found.get('2')}, largest {found.get('3')}, "
                  f"{text.count('call void @dx.op.barrier(')} barriers: {'ok' if good else 'WRONG'}")
    sys.exit(1 if wrong else 0)


if __name__ == "__main__":
    main()

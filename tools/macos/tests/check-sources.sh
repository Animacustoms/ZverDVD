#!/bin/bash
# tools/macos/check-sources.py with a made-up program and made-up sources: a piece of the program is found in each way a source can
# hold it, and what may be there is let through. Usage: tools/macos/tests/check-sources.sh
# Touches nothing outside a temporary folder of its own.
set -uo pipefail
repo=$(cd "$(dirname "$0")/../../.." && pwd)
tmp=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "${tmp:?}"' EXIT
python3 -I - "$repo/tools/macos/check-sources.py" "$tmp" <<'P' || exit 1
import os, random, subprocess, sys
script, tmp = sys.argv[1:]
rng = random.Random(1)
game = bytearray(rng.randrange(256) for _ in range(300_000))
piece = bytes(range(0x81, 0x81 + 24))                      # what a source takes from it
for at in (1, 1003, 299_976):                              # its first bytes, an odd place, its last
    game[at:at + 24] = piece
os.makedirs(tmp + '/game/deeper')
letters = bytes(range(0x21, 0x21 + 24))
game[7001:7025] = letters
open(tmp + '/game/deeper/program', 'wb').write(game)
words = [int.from_bytes(piece[i:i + 4], 'little') for i in range(0, 24, 4)]
hexes = lambda b: ', '.join(f'0x{v:02x}' for v in b)
n = 0
def run(name, data):
    global n
    n += 1
    top = f'{tmp}/{n}'
    os.makedirs(os.path.dirname(f'{top}/{name}'))
    open(f'{top}/{name}', 'wb').write(data if isinstance(data, bytes) else data.encode())
    r = subprocess.run([sys.executable, '-I', script, top, '--program', tmp + '/game/deeper/program'], capture_output=True, text=True)
    return r.returncode, r.stdout + r.stderr
def refused(what, data, length, name='a/b.rs', line=2):
    code, said = run(name, data)
    assert code == 1 and f'REFUSED {name}:{line}: {length} bytes in a row' in said, (what, code, said)
def passes(what, data, name='a/b.rs'):
    code, said = run(name, data)
    assert code == 0, (what, code, said)
refused('bytes', f'\nconst A: [u8; 24] = [{hexes(piece)}];\n', 24)
refused('over two lines, with a word between', f'\nconst A: &[u8] = &[{hexes(piece[:8])}, // the start\n    {hexes(piece[8:16])}];\n', 16)
refused('words', '\nlet w = [' + ', '.join(f'0x{w:08X}u32' for w in words) + '];\n', 24)
refused('words with a line under each four digits', '\nlet w = [' + ', '.join(f'0x{w >> 16:04x}_{w & 0xffff:04x}' for w in words) + '];\n', 24)
refused('decimal', '\nlet w = [' + ', '.join(str(b) for b in piece) + '];\n', 24)
refused('a string of escapes', '\nlet w = b"' + ''.join(f'\\x{b:02x}' for b in piece[:13]) + '";\n', 13)
refused('spelled out', '\n# ' + ' '.join(f'{b:02X}' for b in piece[2:20]) + '\n', 18, 'notes.md')
refused('in one word', '\n"' + piece.hex() + '"\n', 24, 'x.json')
refused('among others', f'\nlet w = [{hexes(b"abcdefg")}, {hexes(piece[:14])}, {hexes(b"hijklmn")}];\n', 14)
refused('beside a number too large for a byte', f'\nf(0x27EFC9, {hexes(piece[:15])});\n', 15)
refused('a table of rows', '\nlet w = [[' + '], ['.join(hexes(piece[i:i + 4]) for i in range(0, 24, 4)) + ']];\n', 24)
refused('letters among them', "\nlet w = [" + ', '.join("b'" + chr(b) + "'" if chr(b).isalpha() else hex(b) for b in letters) + '];\n', 24)
refused('a # that is a letter', "\nlet w = [" + ', '.join("b'#'" if v == 0x23 else hex(v) for v in letters) + '];\n', 24)
refused('in a patch', '+a\n+let w = [' + hexes(piece[:8]) + ',\n+' + hexes(piece[8:16]) + '];\n', 16, 'a.patch')
# (A row cut into two pieces, neither of them long enough by itself.)
refused('an assembler\'s bytes in two strings', f'\nasm!(".byte {hexes(piece[:10])}",\n    // the rest\n    ".byte {hexes(piece[10:15])}", "ret");\n', 15)
refused('an assembler\'s bytes on two lines', f'\n  .byte {hexes(piece[:10])}\n  .byte {hexes(piece[10:15])}\n', 15, 'a/b.s')
refused('an assembler\'s bytes behind a written end of line', f'\n".byte {hexes(piece[:10])}\\n.byte {hexes(piece[10:15])}\\n"\n', 15, 'a/b.c')
a, b = hexes(piece[:10]), hexes(piece[10:15])
refused('strings of C with their ends of line', f'\n".byte {a}\\n"\n    ".byte {b}\\n"\n', 15, 'a/b.c')
refused('an end of line and a tab', f'\n".byte {a}\\n\\t.byte {b}\\n\\t"\n', 15, 'a/b.c')
refused('a semicolon and another string', f'\n".byte {a};"\n    ".byte {b};"\n', 15, 'a/b.c')
refused('a comment with numbers between', f'\n  .byte {a}  # 10, 11 of 0x18\n  .byte {b}\n', 15, 'a/b.s')
refused('a comment of the other kind', f'\n".byte {a}" /* 7, 8 */\n    ".byte {b}"\n', 15, 'a/b.c')
escaped = lambda b: '"' + ''.join(f'\\x{v:02x}' for v in b) + '"'
refused('a string of escapes in two', f'\nchar w[] = {escaped(piece[:10])}\n    {escaped(piece[10:15])};\n', 15, 'a/b.c')
def says(what, data, words):
    code, said = run('a/b.rs', data)
    assert code == 1 and words in said, (what, words, said)
says('which numbers', f'let w = [1, 2, 3, {hexes(piece[:14])}, 7];\n', '14 bytes in a row that the title has too, as numbers of 1, the 4. to the 17. of the row')
says('which words', 'let w = [7, ' + ', '.join(f'0x{w:08X}' for w in words[:4]) + '];\n', '16 bytes in a row that the title has too, as numbers of 4, the 2. to the 5. of the row')
says('behind a number too large', f'let w = [5, 0x27EFC9, {hexes(piece[:15])}];\n', 'as numbers of 1, the 3. to the 17. of the row')
# Two pieces of the title's that overlap here and are apart there make no longer one.
apart = bytes(range(0xc1, 0xcf))
game[9001:9014], game[9101:9114] = apart[:13], apart[1:]
open(tmp + '/game/deeper/program', 'wb').write(game)
says('apart in the title', f'let w = [{hexes(apart)}];\n', ' 13 bytes in a row')
both = f'let w = [{hexes(piece[:16])}, 1, 2, 3, {hexes(letters[:14])}];\n'
says('the longer of two in a row', both, ' 16 bytes in a row that the title has too, as numbers of 1, the 1. to the 16. of the row')
says('and the shorter', both, ' 14 bytes in a row that the title has too, as numbers of 1, the 20. to the 33. of the row')
# What was looked at is let through at its place of the row, and nothing else of that row is.
import hashlib
row = piece[:16] + bytes([1, 2, 3]) + letters[:14]
own = open(script).read()
def knowing(where):
    global script
    script = tmp + '/knowing.py'
    open(script, 'w').write(own.replace('KNOWN = {', f"KNOWN = {{('a/b.rs', '{hashlib.sha256(row).hexdigest()}'): ('{where}', 'a test'),", 1))
was = script
knowing('1:1-16'); says('the place not looked at', both, 'check-sources: 1 places'); says('is named', both, ' the 20. to the 33. of the row')
knowing('1:1-16 1:20-33'); passes('both looked at', both)
knowing('1:1-15 1:20-33'); says('a longer one than was looked at', both, ' the 1. to the 16. of the row')
knowing('2:1-16 1:20-33'); says('in another width', both, ' the 1. to the 16. of the row')
script = was
passes('twelve in a row', f'let w = [{hexes(piece[:12])}];\n')
passes('an instruction between the bytes', f'asm!(".byte {hexes(piece[:10])}", "nop", ".byte {hexes(piece[10:15])}");\n')
passes('its own numbers', 'let w = [' + ', '.join(str(v) for v in range(1, 16)) + '];\n')
game[5000:5032] = bytes(32)
passes('zeros', 'let w = [' + ', '.join(['0u8'] * 32) + '];\n')
passes('the one table that is no text', b'\0\1\2', 'crates/victory-formats/src/bcpack-tables.bin')
code, said = run('a.bin', b'\0\1\2')
assert code == 1 and 'a.bin: is no text' in said, said
def ask(*more):
    r = subprocess.run([sys.executable, '-I', script, f'{tmp}/{n}', *more], capture_output=True, text=True)
    return r.returncode, r.stdout + r.stderr
passes('nothing', 'fn main() {}\n')
code, said = ask('--program', tmp + '/none')
assert code == 1 and 'not there' in said, said
open(tmp + '/empty', 'wb').close()
for what in ([], ['--program', tmp + '/empty']):           # never "none is there" of what was not looked at
    code, said = ask(*what)
    assert code == 2 and 'NOT CHECKED against the program' in said and 'none is there' not in said, said
print('PASS check-sources')
P

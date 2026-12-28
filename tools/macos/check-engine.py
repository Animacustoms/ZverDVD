#!/usr/bin/env python3
"""Looks through every file of an engine that is to be given away, and refuses (exit 1) what may not be in it:
    python3 -I tools/macos/check-engine.py <folder> --apple <a toolkit's redist/lib> [--home <folder>] [--user <name>]
    python3 -I tools/macos/check-engine.py <folder> --list-apple        only names Apple's files in it, one a line
    python3 -I tools/macos/check-engine.py <folder> --only-paths        refuses this Mac's paths alone, in names, bytes, links and in
        archives within (.tar.*): for the sources
    python3 -I tools/macos/check-engine.py <folder> --only-apple --apple <redist/lib>    refuses these alone: for files as they
        came, for a new signature or a stripped file no longer says whose it was
- a file of Apple's: by name, by the folder Apple builds in (in each Windows library of its toolkit, and these carry Wine's mark
  too), by its signature, by a link to it, and by its bytes, compared with the toolkit's own;
- a Windows program or library that is neither Wine's own (Wine writes its mark into each it builds) nor ours: Microsoft's.
  Its fonts have no mark, and names Microsoft's have too: they must name Wine or who drew them for it. Its winmd files say
  nothing of it: only the ones it has by name;
- a victory.exe of another kind than its folder is for (arm64ec-pc-windows-msvc: arm64ec, any other: x86_64) or than
  engine.json names (x86_64, or arm64ec,x86_64), one that it names and that is not there, or one with Microsoft's C library
  built into it;
- this Mac: the home folder or the account's name in a path, in the bytes of any file, as text of 8 or of 16 bits;
- what a player has or a game holds: Wine folders, settings, saves, logs, the game's packages;
- links that lead out of the folder.
tools/macos/package-engine.sh runs it before it packs, and on what it packed. It changes nothing."""
import argparse, hashlib, json, os, tarfile, re, subprocess, sys

OURS = {'victory.exe', 'victory_metal.dll', 'bridge-check.exe'}
APPLES = re.compile(r'd3dmetal|metalirconverter|libdxcompiler|d3dshared|crossarchitecture|libdxilconv|libdxccontainer|nvngx-on-metalfx', re.I)
MACH = (b'\xcf\xfa\xed\xfe', b'\xca\xfe\xba\xbe')
FONT = re.compile(r'\.(fon|ttf|ttc|otf|fnt)$', re.I)
DREW = [n.encode(c) for n in ('Huw D M Davies', 'Timoshkov', 'Wine') for c in ('utf-8', 'utf-16-le', 'utf-16-be')]
WINMD = re.compile(r'(^|/)share/wine/winmd/windows\.(applicationmodel|globalization|graphics|media|networking|perception|storage'
                   r'|system|ui|ui\.xaml)\.winmd$')
# What Microsoft's C library, linked into a program, leaves of where it was built.
MSVC = (b'\\vctools\\crt\\', b'minkernel\\crts\\', b'/vctools/crt/')
PLAYERS = re.compile(r'^(system|user|userdef)\.reg$|^settings\.json$|^victory\.toml$|^(saves|storage|dosdevices|drive_c|runs|wineprefix.*)$'
                     r'|\.(rpf|log|stamp|xvd|xvc|msixvc|dsym|pdb|dmg|pkg|p12|mobileprovision)$', re.I)


def digest(path):
    h = hashlib.sha256()
    with open(path, 'rb') as f:
        while part := f.read(1 << 20):
            h.update(part)
    return h.hexdigest()


def apples(path):
    """Why a file is one of Apple's toolkit; None: no sign of it."""
    if APPLES.search(os.path.basename(path)):
        return "a name of Apple's toolkit"
    if os.path.islink(path):
        return "a link to a file of Apple's" if APPLES.search(os.readlink(path)) else None
    if os.path.isdir(path):
        return None
    with open(path, 'rb') as f:
        data = f.read()
    if data[:2] == b'MZ' and b'com.apple.xbs' in data:
        return 'built by Apple'
    if data[:4] in MACH:
        said = subprocess.run(['/usr/bin/codesign', '-dv', path], capture_output=True, text=True).stderr
        if re.search(r'^Identifier=com\.apple\.', said, re.M):
            return 'signed by Apple'
    return None


def kind(data):
    """What a program for Windows is: x86_64, arm64ec (its header says x86-64 too, and its load configuration names the
    metadata of its ARM64 code), or None for any other."""
    pe = int.from_bytes(data[0x3c:0x40], 'little')
    if data[:2] != b'MZ' or data[pe:pe + 4] != b'PE\0\0':
        return None
    word = lambda at, size=4: int.from_bytes(data[at:at + size], 'little')
    if word(pe + 4, 2) != 0x8664 or word(pe + 24, 2) != 0x20b:
        return None
    table = pe + 24 + word(pe + 20, 2)
    rva = word(pe + 24 + 112 + 10 * 8) if word(pe + 24 + 108) > 10 else 0
    for n in range(word(pe + 6, 2)):
        s = table + n * 40
        start, size = word(s + 12), max(word(s + 8), word(s + 16))
        if rva and start <= rva < start + size:
            at = word(s + 20) + rva - start
            # CHPEMetadataPointer, 0xC8 into IMAGE_LOAD_CONFIG_DIRECTORY64; an older, shorter one ends before it.
            return 'arm64ec' if word(at) >= 0xd0 and word(at + 0xc8, 8) else 'x86_64'
    return 'x86_64'


def files(top):
    for folder, folders, names in os.walk(top):
        for name in sorted(folders + names):
            yield os.path.join(folder, name)


def needles_of(home, user):
    paths = {home.rstrip('/'), f'/{user}/', home.rstrip('/').replace('/', '\\'), f'\\{user}\\'}
    return [n for p in paths for n in (p.encode(), p.encode('utf-16-le'))]


def look_paths(top, home, user):
    bad, count, size, needles = [], 0, 0, needles_of(home, user)
    names = lambda *said: any(n in os.fsencode(s) for s in said for n in needles)
    for path in files(top):
        rel = os.path.relpath(path, top)
        link = os.path.islink(path)
        if names('/' + rel, os.readlink(path) if link else ''):
            bad.append(f"{rel}: its name or where it leads names this Mac's folders or account")
        if link or os.path.isdir(path):
            continue
        with open(path, 'rb') as f:
            data = f.read()
        count, size = count + 1, size + len(data)
        if any(n in data for n in needles):
            bad.append(f"{rel}: names this Mac's folders or account")
        if re.search(r'\.(tar(\.\w+)?|tgz)$', rel):
            with tarfile.open(path) as t:
                for m in t:
                    inside = t.extractfile(m).read() if m.isreg() else b''
                    count, size = count + 1, size + len(inside)
                    if re.search(r'\.(tar(\.\w+)?|tgz|gz|xz|bz2|zst|7z|zip)$', m.name):
                        print(f'not looked into: {rel}, {m.name} in it')
                    if names('/' + m.name, m.linkname, m.uname and f'/{m.uname}/') or any(n in inside for n in needles):
                        bad.append(f"{rel}, {m.name} in it: names this Mac's folders or account")
        elif re.search(r'\.(gz|xz|bz2|zst|7z)$', rel):
            print(f'not looked into: {rel}')
        elif rel.endswith('.zip'):
            bad.append(f'{rel}: an archive this does not look into')
    return bad, count, size


def look(top, apple, home, user, only_apple=False):
    bad = []
    said, found = [], []
    try:
        with open(os.path.join(top, 'target/engine/engine.json')) as f:
            said = str(json.load(f).get('build') or '').split(',')
    except (OSError, ValueError, AttributeError):
        pass
    say = lambda path, why: bad.append(f'{os.path.relpath(path, top)}: {why}')
    known = {digest(p) for p in files(apple) if os.path.isfile(p) and not os.path.islink(p) and os.path.getsize(p)}
    if not known:
        sys.exit(f"check-engine: no files of Apple's in {apple}: nothing to compare with")
    needles = needles_of(home, user)
    count = size = 0
    for path in files(top):
        name = os.path.basename(path)
        if why := apples(path):
            say(path, why)
        if not only_apple and PLAYERS.search(name):
            say(path, "a player's, a game's or a build's file")
        if os.path.islink(path):
            to = os.readlink(path)
            if only_apple:
                pass
            elif os.path.isabs(to) or not os.path.realpath(path).startswith(os.path.realpath(top) + os.sep):
                say(path, f'a link that leads out ({to})')
            elif not os.path.exists(path):
                say(path, f'a link to nothing ({to})')
            continue
        if os.path.isdir(path):
            continue
        with open(path, 'rb') as f:
            data = f.read()
        count, size = count + 1, size + len(data)
        if data and hashlib.sha256(data).hexdigest() in known:
            say(path, "the same bytes as a file of Apple's toolkit")
        if only_apple:
            continue
        if name == 'victory.exe':
            is_, want = kind(data), 'arm64ec' if 'arm64ec-pc-windows-msvc' in path.split(os.sep) else 'x86_64'
            found.append(is_)
            if is_ != want:
                say(path, f'is {is_ or "no program for x86-64 or ARM64EC"}, and lies where {want} does')
            elif is_ not in said:
                say(path, f'is {is_}, and engine.json says {",".join(said) or "nothing"}')
            if any(m in data for m in MSVC):
                say(path, "has Microsoft's C library in it")
        if FONT.search(name):
            if not any(n in data for n in DREW):
                say(path, "a font that does not say it is Wine's")
        elif data[:2] == b'MZ' and name not in OURS and not WINMD.search(path) and data[0x40:0x50] not in (b'Wine builtin DLL', b'Wine placeholder'):
            say(path, "a Windows file that is neither Wine's nor ours")
        if any(n in data for n in needles):
            say(path, "names this Mac's folders or account")
    if not only_apple and found:
        for build in said:
            if build and build not in found:
                bad.append(f'target/engine/engine.json: names a victory.exe that is not there ({build})')
    return bad, count, size


if __name__ == '__main__':
    a = argparse.ArgumentParser()
    a.add_argument('folder'), a.add_argument('--apple'), a.add_argument('--list-apple', action='store_true')
    a.add_argument('--only-apple', action='store_true'), a.add_argument('--only-paths', action='store_true'), a.add_argument('--kind', action='store_true')
    a.add_argument('--home', default=os.path.expanduser('~')), a.add_argument('--user', default=os.path.basename(os.path.expanduser('~')))
    o = a.parse_args()
    if o.kind:  # <folder> is then a program: says which kind it is
        with open(o.folder, 'rb') as f:
            print(kind(f.read()) or 'another')
        sys.exit(0)
    if o.list_apple:
        found = [os.path.relpath(p, o.folder) for p in files(o.folder) if apples(p)]
        print('\n'.join('/' + f for f in found))
        sys.exit(0)
    if not o.apple and not o.only_paths:
        sys.exit("check-engine: --apple: a toolkit's redist/lib to compare with")
    for folder in (o.folder,) if o.only_paths else (o.folder, o.apple):
        if not os.path.isdir(folder):
            sys.exit(f'check-engine: no folder {folder}')
    if not o.user or len(o.home.rstrip('/')) < 4:
        sys.exit('check-engine: whose Mac this is has to be known')
    bad, count, size = look_paths(o.folder, o.home, o.user) if o.only_paths else look(o.folder, o.apple, o.home, o.user, o.only_apple)
    for line in bad:
        print('REFUSED ' + line)
    if bad:
        sys.exit(f'check-engine: {len(bad)} things may not be given away')
    print(f'check-engine: {count} files, {size / 1e6:.0f} MB: nothing ' + ("of Apple's" if o.only_apple else "that names this Mac" if o.only_paths else 'in them that may not be given away'))

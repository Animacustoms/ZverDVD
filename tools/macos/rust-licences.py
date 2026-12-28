#!/usr/bin/env python3
"""The licences of the Rust packages that go into victory.exe and victory-unpack, in one file for a ready-made engine.

    tools/macos/rust-licences.py           writes tools/macos/licences/Rust-packages.txt
    tools/macos/rust-licences.py --check   says whether that file still names the packages Cargo.lock brings (exit 1: no)

After a change of Cargo.lock or of the Rust version. The texts are those the packages bring, as cargo has them on this Mac, and
those of Rust's own library from the list that comes with the toolchain, and three it lacks from licences/rust-std (below);
nothing is downloaded. Where a package lets one choose,
MIT is taken. A package under terms this does not know, or without a text, stops it: whoever adds one looks at it first.
"""
import html, json, os, re, subprocess, sys
root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.realpath(__file__))))
out = os.path.join(root, 'tools/macos/licences/Rust-packages.txt')
programs = [('victory', 'x86_64-pc-windows-gnullvm'), ('victory', 'arm64ec-pc-windows-msvc'), ('victory-unpack', 'aarch64-apple-darwin')]
# What the packages' own words for their licence come to for us: all of it goes with GPL version 3.
known = {'MIT', 'Apache-2.0', 'BSD-3-Clause', 'Zlib', '0BSD', 'Unlicense', 'CC0-1.0', 'MIT-0', 'Apache-2.0 WITH LLVM-exception'}
# Texts of a licence not taken, or that only say which there are.
other = re.compile(r'(?i)^(copying|unlicense|.*(apache|zlib|0bsd|cc0|a2llvm).*)$')
# Texts in a package's sources, of what it has from somebody else.
inside = {'regex-syntax': ['src/unicode_tables/LICENSE-UNICODE'], 'tracing-core': ['src/spin/LICENSE'],
          'libdeflate-sys': ['libdeflate/COPYING'], 'libmimalloc-sys': ['c_src/mimalloc/v3/LICENSE'],
          'tracing-subscriber': ['src/fmt/time/datetime.rs'], 'fast-bcpack': ['THIRD_PARTY_NOTICES.md']}
# As far as the section with this in its title only: it and the one behind it say that their whole notices are in files taken already.
as_far_as = {'fast-bcpack': ' BC6H reconstruction\n'}
# Files that say whose work is in a package too, looked at: nothing in them beside its licence.
looked_at = {('opus-pure', 'ATTRIBUTION.md')}
# Says MIT in every file and in Cargo.toml, but brings no text of it: its own copyright line, and MIT's words.
no_text = {'iced-x86': 'Copyright (C) 2018-present iced project and contributors'}
# Rust's own library: what it is built with for Windows, as far as the list that comes with the toolchain has it.
std = ['cfg-if', 'gimli', 'hashbrown', 'rustc-demangle', 'windows-link']
# And three that list has no text of. They are in licences/rust-std word for word, from the projects' repositories (27 December
# 2026: rust-lang/compiler-builtins and gimli-rs/addr2line, as the library of this Rust has them). With another Rust read anew.
std_rust = '1.98.1'
std_files = [('addr2line-0.25.1.txt', "addr2line 0.25.1 (in Rust's own library, for the stack traces of the x86-64 victory.exe)"),
             ('compiler_builtins.txt', "compiler_builtins (in Rust's own library)"), ('libm.txt', "libm (in compiler_builtins)")]


def run(*words):
    done = subprocess.run(words, cwd=root, stdout=subprocess.PIPE, text=True)
    if done.returncode:
        sys.exit('rust-licences: %s: code %d' % (' '.join(words[:2]), done.returncode))
    return done.stdout


def packages():
    """(name, version) of every package from outside whose code is in one of the programs."""
    found = set()
    for name, target in programs:
        for line in run('cargo', 'tree', '--offline', '--locked', '-e', 'normal,no-proc-macro', '--prefix', 'none',
                        '--format', '{p}', '-p', name, '--target', target).splitlines():
            line = line.removesuffix(' (*)').strip()
            if line and '(/' not in line:
                p, v = line.split()[:2]
                found.add((p, v[1:]))
    return sorted(found)


def tidy(text):
    return '\n'.join(l.rstrip() for l in text.replace('\r\n', '\n').strip('\n').split('\n'))


def main():
    asked = packages()
    if sys.argv[1:] == ['--check']:
        with open(out, encoding='utf-8') as f:
            has = re.findall(r'(?m)^- (\S+) (\S+): ', f.read().split('\n====', 1)[0])
        if sorted(has) != [(n, v) for n, v in asked]:
            print('rust-licences: not as Cargo.lock has it: %s' % ', '.join(' '.join(x) for x in sorted(set(has) ^ set(asked))), file=sys.stderr)
            sys.exit(1)
        return
    if sys.argv[1:]:
        sys.exit(__doc__)
    where = {(p['name'], p['version']): p for p in json.loads(run('cargo', 'metadata', '--offline', '--locked', '--format-version', '1'))['packages']}
    texts, rows, mit = {}, [], None     # text -> who

    def add(who, text):
        texts.setdefault(tidy(text), []).append(who)

    for name, version in asked:
        p = where[name, version]
        folder, says = os.path.dirname(p['manifest_path']), p['license'] or ''
        words = {w.strip(' ()') for w in re.split(r' OR | AND |/', says)}
        if not words or words - known:
            sys.exit('rust-licences: %s %s: %r: look at it first' % (name, version, says))
        rows.append('- %s %s: %s' % (name, version, says.replace('/', ' OR ')))
        who = '%s %s' % (name, version)
        files = sorted(f for f in os.listdir(folder) if re.match(r'(?i)(licen[cs]e|copying|unlicense|notice)', f) and os.path.isfile(os.path.join(folder, f)))
        for f in os.listdir(folder):
            if re.search(r'(?i)third.?party|attribution|^authors|copyright|credits', f) and f not in inside.get(name, []) and (name, f) not in looked_at:
                sys.exit('rust-licences: %s: %s: look at it first' % (who, f))
        taken = [f for f in files if not other.match(f)] or [f for f in files if re.search(r'(?i)apache|_A2$', f)]
        if name in no_text:
            continue
        # (MIT where it may be chosen; and where it may not, the text there is.)
        if not taken:
            sys.exit('rust-licences: %s: no text of its licence (%s)' % (who, ', '.join(files) or 'no file'))
        for f in taken + inside.get(name, []):
            with open(os.path.join(folder, f), encoding='utf-8') as t:
                text = t.read()
            if f.endswith('.rs'):       # the comment at its top
                lines = []
                for l in text.split('\n'):
                    if not l.startswith('//'):
                        break
                    lines.append(l[3:])
                text = '\n'.join(lines)
            if f in inside.get(name, []) and name in as_far_as:
                if as_far_as[name] not in text:
                    sys.exit('rust-licences: %s: %s is another one now: look at it first' % (who, f))
                text = text[:text.rindex('\n## ', 0, text.index(as_far_as[name]))]
            if mit is None and f == 'LICENSE-MIT' and 'Permission is hereby granted' in text:
                mit = text[text.index('Permission is hereby granted'):]
            add(who + (' (a part of it)' if f in inside.get(name, []) else ''), text)
    for name, line in no_text.items():
        for n, v in asked:
            if n == name:
                add('%s %s (it says "MIT" and brings no text: these are its copyright line and the words of that licence)' % (n, v), line + '\n\n' + mit)

    # Rust's own library.
    rust = run('rustc', '--version').split()[1]
    with open(os.path.join(run('rustc', '--print', 'sysroot').strip(), 'share/doc/rust/COPYRIGHT-library.html'), encoding='utf-8') as f:
        page = f.read()
    if rust != std_rust:
        sys.exit("rust-licences: Rust %s; licences/rust-std was read for %s: look whether its texts are still those" % (rust, std_rust))
    for file, who in std_files:
        with open(os.path.join(root, 'tools/macos/licences/rust-std', file), encoding='utf-8') as f:
            add(who, f.read())
    parts = {}
    for section in page.split('<h3>')[1:]:
        title = re.match(r'\W*(\S+)-(\d+\.\d+\.\d+)\s*</h3>', section)
        if title:
            parts.setdefault(title[1], []).append((tuple(map(int, title[2].split('.'))), title[2], section))
    # (Its tables of characters, library/core/src/unicode.)
    if not re.search(r'library/core/src/unicode.{0,200}?Unicode-3\.0.{0,200}?1991-2024 Unicode, Inc', page, re.S):
        sys.exit("rust-licences: Rust's list says something else of its Unicode tables: look at it first")
    table = re.search(r'<pre>\s*(UNICODE LICENSE V3.*?)</pre>', page, re.S)
    add("The tables in library/core/src/unicode of Rust's own library: Unicode-3.0, Copyright 1991-2024 Unicode, Inc", html.unescape(table[1]))
    for name in std:
        _, version, section = max(parts[name])
        for f, text in re.findall(r'<summary><code>([^<]*)</code></summary>\s*<pre>(.*?)</pre>', section, re.S):
            if not other.match(f) and re.match(r'(?i)licen', f):
                add('%s %s (in Rust\'s own library)' % (name, version), html.unescape(text))

    with open(out, 'w', encoding='utf-8') as f:
        f.write('''The Rust packages in victory.exe and victory-unpack, and the licences they are under.
(Written by tools/macos/rust-licences.py out of what the packages bring. Where one may choose, MIT is taken.)

''' + '\n'.join(rows) + '''

And Rust's own library, %s: MIT OR Apache-2.0, copyright The Rust Project Developers (https://thanks.rust-lang.org), with parts
under other permissive terms: %s.
For its stack traces the x86-64 victory.exe may also have older versions of adler2, memchr, miniz_oxide and object, whose notices
are the ones below.
''' % (rust, ', '.join(std + ['addr2line', 'compiler_builtins', 'libm', "Unicode's tables"])))
        for text, who in sorted(texts.items(), key=lambda t: t[1][0]):
            f.write('\n%s\n%s\n%s\n\n%s\n' % ('=' * 100, '\n'.join(who), '-' * 100, text))
    print('%d packages, %d texts' % (len(asked), len(texts)))


main()

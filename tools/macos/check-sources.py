#!/usr/bin/env python3
"""Looks for the title's bytes in our own sources, and refuses (exit 1) where some are:
    python3 -I tools/macos/check-sources.py <folder or file of sources>... --program <file>
Every row of numbers and every string of escaped or spelled-out bytes in a text file is taken as bytes, in each width its numbers
allow, and looked for in the title's program. From 13 bytes in a row that both have it is refused:
short patterns that find a place are allowed (docs/asset-policy.md), and a piece of a function is not. A file that is no text is
refused too, but for the ones named below. Without the program it says NOT CHECKED and ends with 2.
The title's shaders are not looked at here: they are packed, and their words need another rule; package-engine.sh asks for a program
that does it (--check-shaders). Says the file, the line, how many bytes and which numbers of the row, never the bytes. It changes
nothing.
What the title has in common with everybody (a public table) is named in KNOWN once someone has looked.
A row of an assembler's `.byte` goes on in the next `.byte`, and a string in the one right behind it
(from the first that has an escape on: letters alone in front of it are not taken in).
Not seen: a row broken by something else than numbers (Some(0x48), a name, `_`), one put together from several, bytes spelled out
over several lines, words written in the other order of bytes, fractions (a table of f32), instructions written by their names, and
what is in an archive."""
import argparse, hashlib, os, re, sys

LEAST = 13
# Fewer different bytes than this in a row say nothing: counters, zeros, masks.
VARIED = 6
NOT_TEXT = {'crates/victory-formats/src/bcpack-tables.bin'}  # xtask/src/policy.rs, EXCEPTIONS
PICTURES = re.compile(r'^docs/images/[^/]+\.(png|jpg|jpeg|gif)$')
# (file, sha256 of the row's bytes as said beside REFUSED): the places of the row that were looked at (how many bytes a number has:
# the first of its numbers - the last), and why they are not the title's. A row that grows is looked at anew, and so is another
# place of a known one.
# (Each looked at and given its reason on 27 December 2026.)
KNOWN = {
    ('crates/victory-formats/src/bcpack.rs', 'c95d6044fbf2a31fe4cf264f12e5a544c213e489ff65547e2cadaa64d316a1c8'):
        ('2:1-7', "the order of a BC4 block's indices, by the format's description"),
    ('crates/victory-formats/src/bcpack.rs', 'e3fd6a0a483c5b121ce5f2ca94a5a3b5115f6a02a4605cd7c903f9b76f3ec7db'):
        ('2:1-8', 'a test of ours: it counts up'),
    ('crates/victory-formats/src/gfx.rs', 'b05bb429d54336bfc4029c150efaf65ef9bf1d831b18283202c23ab761a411f0'):
        ('2:1-7', 'a test of ours: it counts up'),
    ('crates/victory-formats/src/xma.rs', '30963ddc9803d3aeeb920404aae87c40e04d3760138325e3fa7b6a79f0198a61'):
        ('2:1-8', 'a test of ours: powers of two'),
    ('crates/victory-formats/src/xma/tables.rs', '1e65779a24ce108bbceaab1c4ca35b329b3d5f9d35fdaa4cf6d980fd10302c5e'):
        ('2:3-28 2:28-53 2:53-78 2:78-103 2:103-114', "a run-length table of WMA Pro, on which XMA2 stands: FFmpeg's (wmaprodata.h, LGPL-2.1+), equal number for number"),
    ('crates/victory-formats/src/xma/tables.rs', '51da25ed3bf0fd2a36c68401de0b1b8ae5895b117c39236874f8c9486bdea6c9'):
        ('2:2-152 2:152-192 2:192-212 2:212-222', "a run-length table of WMA Pro, on which XMA2 stands: FFmpeg's (wmaprodata.h, LGPL-2.1+), equal number for number"),
    ('crates/victory-formats/src/xma/tables.rs', 'ad263deaf0cbd68aea28bf329cfb0677d3930ca0fe1f6688030aa1ba9d2a8772'):
        ('1:1-102 1:103-132', "a run-length table of WMA Pro, on which XMA2 stands: FFmpeg's (wmaprodata.h, LGPL-2.1+), equal number for number"),
    ('crates/victory-formats/src/xma/tables.rs', 'cb00a06027d246f74b2dd7867885e9509103e0aca9b5307a3bd945394f12985a'):
        ('1:1-152 1:153-192 1:193-212', "a run-length table of WMA Pro, on which XMA2 stands: FFmpeg's (wmaprodata.h, LGPL-2.1+), equal number for number"),
    ('crates/victory-formats/src/xma/tables.rs', 'd9987a283feb2d1599fdcb8df1f60df32558817de46f758690a51c2aafcc305d'):
        ('1:1-28 1:29-53 1:54-78 1:79-103', "a run-length table of WMA Pro, on which XMA2 stands: FFmpeg's (wmaprodata.h, LGPL-2.1+), equal number for number"),
    ('crates/victory-formats/src/xma/tables.rs', 'f11bc8dc03a205ef5f6be1bf65dba8f050784896bd1b82cfc9cfa58a5d7a821e'):
        ('2:2-102 2:102-132 2:132-142 2:142-148 2:143-149', "a run-length table of WMA Pro, on which XMA2 stands: FFmpeg's (wmaprodata.h, LGPL-2.1+), equal number for number"),
    ('crates/victory-game/src/cityhash.rs', '56570082321ce8867adfdeee8f7117aa508b80b0fc4a42c0bdaa9c336567caa9'):
        ('8:1-2', 'a constant of the public CityHash64'),
    ('crates/victory-gpu/src/alias.rs', 'a46b67c8fb1c4c35fdfc8387c647f8c442a84e1520334a92a127f740b4c1dd5c'):
        ('2:1-12', 'a test of ours: it counts up'),
    ('crates/victory-gpu/src/alias.rs', 'adc4289fa7f0c65f72ac49b058d1368e7028ab84cd7c91eb027b4a589d21bbc6'):
        ('2:1-12', 'a test of ours: it counts up'),
    ('crates/victory-gpu/src/host/unwaited.rs', '6ba866520d5b41853627ff9a283137bc3a4108297f9acfa3cbd5c5f9b272e09c'):
        ('2:1-8', 'a test of ours: it counts up'),
    ('crates/victory-gpu/src/list/metal.rs', 'af1a1f2a95051050b174f60a4e0407ed7fbe1f6005297e32f011b248f0793d1f'):
        ('2:1-7', 'a test of ours: it counts up'),
    ('crates/victory-gpu/src/shadow.rs', '2497c41485a531dbc0d0935f112fd9c7aabf2adef9252b9cc9c3b4258f66f8ad'):
        ('2:1-12', 'a test of ours: it counts up'),
    ('crates/victory-gpu/src/shadow.rs', '36030fcc7e566294905b49a720eb45bf962209d2ee1c9b73e2b7bc7ae8830376'):
        ('1:1-15', 'a test of ours: it counts up'),
    ('crates/victory-gpu/src/shadow.rs', '3e3fee421bdb332857c5c68641b624a6aea091ca67795901ec5543430ca06d20'):
        ('2:1-15', 'a test of ours: it counts up'),
    ('crates/victory-gpu/src/shadow.rs', 'c134697f24ad667c5710712a2d9f88806ec7d8c18405326b2e802e97a89f339a'):
        ('2:1-10', 'a test of ours: it counts up'),
    ('crates/victory-gpu/src/shadow.rs', 'f25cd258eb0f814a860d55666156f67e0c0d5eb212e3bfe0fbc1acdeeff7cc77'):
        ('4:1-4', 'a test of ours: it counts up'),
    ('crates/victory-gpu/src/snapshot_spans.rs', '44e0828a473da6f95be2b40f41fba4dd10dae9a4bd27a10b7c4fd6eeecb8ee0a'):
        ('2:1-7', 'a test of ours: it counts up'),
    ('crates/victory-hle/src/full/nativeprompts.rs', 'ed22eb67cbc8983220b7ab1fe54264119af5d3a41b36ee3708cfd625c64885c7'):
        ('2:1-7', "Windows' key codes (VK_OEM), which count up"),
    ('crates/victory-hle/src/full/nativeprompts/resolve.rs', 'db07b41e69401e3811f0377538ea3ab063fe9caabcab3f573c9cf9e656701942'):
        ('2:1-7', 'a test of ours: it counts up'),
    ('crates/victory-hle/src/modules/dstorage.rs', 'c95d6044fbf2a31fe4cf264f12e5a544c213e489ff65547e2cadaa64d316a1c8'):
        ('2:1-7', "the order of a BC4 block's indices, by the format's description"),
    ('crates/victory-hle/src/modules/gameinput_ds.rs', '6cc60708b3d956074a9dd462fc3270cdbb9139d1d24ec5c9a31cdc4ba34d5598'):
        ('2:1-7', 'a test of ours: it counts up'),
    ('crates/victory-hle/src/modules/rpcrt4.rs', '73b2a277aa01fb869a65215b7d78c832e5e10ab987e0811795a4973a69e9ce6c'):
        ('2:1-11', 'a test of ours: it counts up'),
    ('crates/victory-hle/src/modules/xgame.rs', '058f42d70dc58a9cc77e25f8492181bbaa7db1ca2a6efbb84ff1d3705c7d67e8'):
        ('1:1-17', 'a test of ours: it counts up'),
    ('crates/victory-hle/src/modules/xgame.rs', '54229fde4fcf9b3ecb03f9703559d51331a630103d133fcdd0f75d07b789b9e2'):
        ('2:1-17', 'a test of ours: it counts up'),
    ('crates/victory-loader/src/masked.rs', 'e3fd6a0a483c5b121ce5f2ca94a5a3b5115f6a02a4605cd7c903f9b76f3ec7db'):
        ('2:1-8', 'a test of ours: it counts up'),
    ('crates/victory-metal-proto/src/lib.rs', '882c73ade6a87817d08f6af2172682c750c532c88cb9b9c3b8daeb25d7dd5930'):
        ('2:1-7', 'a test of ours: it counts up'),
    ('crates/victory-shader/src/emit/bitcode/opt/lds_bounds.rs', 'dbc2d238f946eb4b0cf9c2610d0d7db1d3e820b54b378ca1d5d0a833293c0f71'):
        ('2:5-12', 'a test of ours: it counts up'),
    ('crates/victory-shader/src/emit/bvh_tests.rs', 'd37b4a9b7cb7e15dd7da623cffd9b7013c2191e3d89e7c1138460b6e13f615cc'):
        ('2:2-12', 'a test of ours: it counts up'),
    ('crates/victory-shader/src/emit/container.rs', '411d3f1d2390ff3f482ac8df4e730780bb081a192f283d2f373138fd101dc8fe'):
        ('4:1-4', 'the four words MD5 begins with (RFC 1321)'),
    ('crates/victory-shader/src/emit/lower/tests.rs', '7abe0717696ea3e3a44ade5a35042634c22e22e89d8525165e580f385eb24b1a'):
        ('4:1-4', 'a test of ours: it counts up'),
    ('crates/victory-shader/src/native.rs', 'e3fd6a0a483c5b121ce5f2ca94a5a3b5115f6a02a4605cd7c903f9b76f3ec7db'):
        ('2:1-8', 'a test of ours: it counts up'),
    ('tools/macos/tests/picture-fit.sh', '124a36c1f95ed8ff01c29a2935b1631d5f48ae39576506e18e18f68b31e89894'):
        ('4:1-4', 'a test of ours: 1920 and 1080 beside small numbers'),
    ('tools/macos/tests/picture-fit.sh', 'f14f5607b7c23c55a1334cacc2435de39d1e9727bcbd2559b256cfc5c5f5257e'):
        ('4:7-10', 'a test of ours: 1920 and 1080 beside small numbers'),
    ('crates/victory-formats/src/gfx.rs', 'fbbbb81126ddb50f0427ae2aab0db740472535c8f3c728a86833455f68757a7e'):
        ('2:9-15', "numbers of SWF tags, by the format's description: 32 to 37 are the title's too"),
    ('crates/victory-game/src/pipelines.rs', 'a048a5d7b21290d292253dec8bed836a965e819d9ed329707290536d469971a5'):
        ('2:3-11', 'stencil masks of ours to try: the powers of two among them'),
    ('crates/victory-hle/src/full/keymap/routes.rs', '883ac492a58bb4668b27df6ee9898cf6ac0311015a9359cb4f5649a495c74c00'):
        ('2:1-9 2:9-16 2:23-30 2:32-38', 'key codes that Windows gives to no key of a PC layout: they count up in stretches'),
    ('crates/victory-metal-host/src/identity.rs', '9a1e93eead62713c1c92792f4706f57562f24e4d97dc9a4401027eb461cafbbe'):
        ('2:1-8', 'a test of ours: first elements to either side of 8, 16 and 32, after 0 to 5'),
    ('crates/victory-shader/src/emit/fast_math_tests.rs', '4b3002f7309d185c70981dad0c12aaa9dea7aea0fc7816a6e923f81fd48805fa'):
        ('4:7-11', "a test of ours: fractions at the edges; 1.0, 2.0 and 0.1 in a row are the title's too"),
    # (These looked at on 28 December 2026.)
    ('apps/victory/src/own_copy/own_bytes.rs', 'ea0152868d8e961ec74aca54742b3e91a19d44f53e8be6f7b264b7cf551dd42d'):
        ('1:235-247 1:371-383', "our own assembly (own.rs): the assembler's filler before a loop (nop)"),
    ('crates/victory-formats/src/bcpack/hybrid.rs', 'c95d6044fbf2a31fe4cf264f12e5a544c213e489ff65547e2cadaa64d316a1c8'):
        ('2:1-7', "the order of a BC4 block's indices, by the format's description"),
    ('crates/victory-formats/src/bcpack/hybrid.rs', 'e3fd6a0a483c5b121ce5f2ca94a5a3b5115f6a02a4605cd7c903f9b76f3ec7db'):
        ('2:1-8', 'a test of ours: it counts up'),
    ('crates/victory-formats/src/bcpack/hybrid/blocks.rs', '6153a98a252f4448f558b487d4589869b4929c2ef2182c4454f7712c886dfe1d'):
        ('2:1-7', "the order of a BC4 block's indices, by the format's description"),
    ('crates/victory-formats/src/bcpack/hybrid/blocks.rs', 'b8fe5ff83ffd1d96388bbb035ce8f9103c5dd6c058caef7bfdee7461980f447e'):
        ('2:8-14', 'places of our own record: 12 to 17, counting up, after a 255'),
    ('crates/victory-formats/src/bcpack/hybrid/blocks.rs', '71660d28d78db7e103cb87d8456c4a3b786e545698225b6ffbcdbccb7cbd67c3'):
        ('1:1-16', 'places of our own record: 4 to 19, counting up'),
    ('crates/victory-formats/src/bcpack/hybrid/blocks.rs', 'be72bb463dd13c0b68bab39b0f799de0cf179a2bffb8846166a14b3160e3f3cf'):
        ('2:1-16', 'places of our own record: 4 to 19, counting up'),
    ('crates/victory-loader/src/clzero.rs', '016da03de0d443e53e829216a60d7cf9bbc8d4f28a4417491c8e17646e3d5fff'):
        ('2:1-7', 'a test of ours: 0x90 to 0x96, counting up'),
    ('crates/victory-loader/src/x86_blob/kept_registers.rs', 'e5fdc9bd2f1e0ab83958b7ba54f6046ff418403f6fba5fca41859169dd253db2'):
        ('1:254-268', 'our own assembly (kept_registers.rs): the end of a function, a register taken back and the stack let go'),
    ('crates/victory-loader/src/x86_blob/replay.rs', '183e8639306c5b8dd7a3eeee27c4c767c9de5c64b09f37e9836c23e1533451f4'):
        ('1:60-102 1:184-219 1:289-324 1:397-424', "our own assembly (replay.rs): the argument registers put on the stack and taken back, and a function's end"),
    ('crates/victory-neon/c/blake3_impl.h', '5a33fcfec23c49d91bcf58ce2472dc9f3662cd086bd29fc44af2e14567238a30'):
        ('4:1-8', "BLAKE3's own C: the eight words it begins with, SHA-256's (FIPS 180-4)"),
    ('crates/victory-neon/c/blake3_impl.h', '3a81d3d3a5e7c15b1f375a4794ad29decccbf387670109d66f63a8b8efa85a8d'):
        ('2:1-17', "BLAKE3's own C: the first row of its public message schedule, 0 to 15"),
    ('crates/victory-neon/c/blake3_impl.h', 'f3fe6ba54c6b20583b0c77cbfd4dec75e25d2861f84fe4120018aeb68946328b'):
        ('1:1-16', "BLAKE3's own C: the first row of its public message schedule, 0 to 15"),
    # (Opus, a public codec: the tables of its reference, libopus 1.5.2 of xiph.org, each compared with it number by number.)
    ('crates/victory-hle/src/opus/celt/mod.rs', 'fe258e3e5b1540cf3c00784262af00d78dc2f3d908aabc94c50718a7c66a7a7d'):
        ('2:1-8', "a table of Opus: libopus 1.5.2's (celt/celt_encoder.c, intensity_thresholds; BSD-3-Clause), equal number for number"),
    ('crates/victory-hle/src/opus/celt/modes.rs', 'cc8195057e49a695cf099e10f3ff9b5a5eb8a1d80f6a78de1801a5f05fa0f291'):
        ('2:50-57 2:58-65 2:66-73 2:74-81', "a table of Opus: libopus 1.5.2's (celt/static_modes_fixed.h, cache_bits50; BSD-3-Clause), equal number for number"),
    ('crates/victory-hle/src/opus/celt/modes.rs', '6172cdeb92fe8a55295f07e552b5007dac6535e493323dc9e1aa0e6b311af348'):
        ('2:1-9', "a table of Opus: libopus 1.5.2's (celt/modes.c, eband5ms; BSD-3-Clause), equal number for number"),
    ('crates/victory-hle/src/opus/celt/pvq.rs', '13989ee59ff8258bd3980a11b341d7e6833aa81c3fa29d21131be1fe23b7dbcf'):
        ('1:354-368 1:368-381 1:369-383', "a table of Opus: libopus 1.5.2's (celt/cwrs.c, CELT_PVQ_U_DATA, the one without CUSTOM_MODES; BSD-3-Clause), equal number for number"),
    ('crates/victory-hle/src/opus/celt/rate.rs', '99d3d1413a6a30b08e638a81db3234834e832e783d5ed3c1a3b6cf669a90fbef'):
        ('2:8-15', "a table of Opus: libopus 1.5.2's (celt/rate.c, LOG2_FRAC_TABLE; BSD-3-Clause), equal number for number"),
    ('crates/victory-hle/src/opus/silk/control_snr.rs', '7fc8e245d8e4d8d33c3994f2bf31c0f4b4179f5e48b0173c144e92f54773af56'):
        ('1:66-83 1:84-99 1:123-135 1:136-155', "a table of Opus: libopus 1.5.2's (silk/control_SNR.c, silk_TargetRate_MB_21; BSD-3-Clause), equal number for number"),
    ('crates/victory-hle/src/opus/silk/control_snr.rs', 'edd6bf1d1670344fb83cd5fb7d46726fc8f93de4a6dc06e2cdd0dc0061d96416'):
        ('2:57-65 2:65-83 2:83-99 2:99-111 2:111-122 2:122-135 2:135-155', "a table of Opus: libopus 1.5.2's (silk/control_SNR.c, silk_TargetRate_MB_21; BSD-3-Clause), equal number for number"),
    ('crates/victory-hle/src/opus/silk/control_snr.rs', '0b0d25ef112cef5020a7535a35743a71601da341fd906d450c35e9d28c7bde91'):
        ('1:50-64 1:69-81', "a table of Opus: libopus 1.5.2's (silk/control_SNR.c, silk_TargetRate_WB_21; BSD-3-Clause), equal number for number"),
    ('crates/victory-hle/src/opus/silk/control_snr.rs', '4f9a0d899938f4e06f87141fbf2a6dcb23a5e0f44dc92fa45a61a918fde61754'):
        ('2:49-64 2:68-81 2:81-88', "a table of Opus: libopus 1.5.2's (silk/control_SNR.c, silk_TargetRate_WB_21; BSD-3-Clause), equal number for number"),
    ('crates/victory-hle/src/opus/silk/tables.rs', '789adc8ae11180a028c643acb0c1574c2940ba3007ffd390634a5559bc45e2bc'):
        ('1:12-41', "a table of Opus: libopus 1.5.2's (silk/tables_gain.c, silk_delta_gain_iCDF; BSD-3-Clause), equal number for number"),
    ('crates/victory-hle/src/opus/silk/tables.rs', '9ccdbe227cb102fa82bf74329caeef72702512bae0853da06a4c4df2d8d77dbc'):
        ('1:6-18', "a table of Opus: libopus 1.5.2's (silk/tables_pulses_per_block.c, silk_pulses_per_block_iCDF, its first row; BSD-3-Clause), equal number for number"),
    ('crates/victory-hle/src/opus/silk/tables.rs', '020df106160933f38609ad311539032ecb6ebe7dac42dbb4abab2e688e9c11b5'):
        ('1:6-18', "a table of Opus: libopus 1.5.2's (silk/tables_pulses_per_block.c, silk_pulses_per_block_iCDF, its second row; BSD-3-Clause), equal number for number"),
    # (These looked at on 31 December 2026.)
    ('crates/victory-gpu/src/light_grow.rs', '0656ee43f37a429628c19469b617f943f1ce308e856685d933e9c46ef07e54d4'):
        ('2:1-7', 'a test of ours: it counts up'),
    ('crates/victory-gpu/src/light_grow.rs', '49658628021619b4c17b7b5327f66bee220e6d9425b45918d0a211af95023338'):
        ('2:2-8', 'a test of ours: it counts up'),
    ('tools/macos/tests/whole-primitives.sh', '40994d9dc61de32b8f4572a76cbcccb3a80a5314c9dd91376acdc6d658bcb8e2'):
        ('2:5-11', 'a test of ours: it counts up'),
}

LARGEST = 2 << 30  # the title's packages are not to be read by mistake
NUMBER = r"(?:b'(?:[^'\\\n]|\\x[0-9a-fA-F]{2}|\\.)'|" r'(?:0[xX][0-9a-fA-F_]+|\d[\d_]*)(?:[ui](?:8|16|32|64|128|size)|[uUlL]+)?)'
# (Brackets between numbers are no end: a table of rows is one row.)
BETWEEN = r'(?:[\s\[\](){}&]|//[^\n]*\n|/\*[^*]*\*/)*'
# (`.byte 1, 2", ".byte 3`, or the same over lines, with ends of line written out or comments between: one row to the assembler.)
NEXT_BYTES = r'(?:[\s",;]|\\[nt]|//[^\n]*\n|/\*[^*]*\*/|#[^\n]*\n)*\.byte\s+'
ROW = re.compile(rf'(?<![\w.]){NUMBER}(?:(?:{BETWEEN},{BETWEEN}|{NEXT_BYTES}){NUMBER})+(?![\w.])')
LITERAL = r'"((?:[^"\\]|\\.|\\\n)*)"'
ESCAPED = re.compile(r'"(?:[^"\\\n]|\\.|\\\n)*\\x(?:[^"\\]|\\.|\\\n)*"(?:\s*b?"(?:[^"\\]|\\.|\\\n)*")*')
SPELLED = re.compile(r'(?<![\w])[0-9a-fA-F]{2}(?:[ \t]+[0-9a-fA-F]{2}){7,}(?![\w])')
JOINED = re.compile(r'(?<![\w])(?:0x)?((?:[0-9a-fA-F]{2}){13,})(?![\w])')
ESCAPES = {'n': 10, 'r': 13, 't': 9, '0': 0, '\\': 92, '"': 34, "'": 39}


def value(w):
    if w[0] == 'b':
        w = w[2:-1]
        return int(w[2:], 16) if w[:2] == '\\x' else ESCAPES.get(w[1], 63) if w[0] == '\\' else ord(w) & 255
    w = re.sub(r'(?i)(?<=[0-9a-f_])(?:[ui](?:8|16|32|64|128|size)|(?<!x)[ul]+)$', '', w).replace('_', '')
    return int(w, 0 if w[:2] in ('0x', '0X') else 10)


def runs(text, skip=lambda numbers, size: False, mix=lambda numbers: numbers):
    """(where, bytes, how many bytes a number has, which number of the row is its first) of each run of literal bytes in a text.
    (`skip`: a row not to be read in this width; `mix`: its numbers in
    another order. Both for the program that looks at the shaders.)"""
    for m in ROW.finditer(text):
        n = [value(w) for w in re.findall(NUMBER, re.sub(r'//[^\n]*|/\*[^*]*\*/|(?<!b\')#[^\n]*', '', m[0]))]
        n = mix(n)
        for size in (1, 2, 4, 8):
            if skip(n, size):
                continue
            # (A number too large for this width ends a stretch, and does not hide the others.)
            run, first = b'', 0
            for k, v in enumerate(n + [1 << 200]):
                if v < 1 << 8 * size:
                    run += v.to_bytes(size, 'little')
                    continue
                if len(run) >= LEAST:
                    yield m.start(), run, size, first
                run, first = b'', k + 1
    for m in ESCAPED.finditer(text):
        out = bytearray()
        inside = ''.join(re.findall(LITERAL, m[0], re.S))
        for e in re.finditer(r'\\x([0-9a-fA-F]{2})|\\\n\s*|\\(.)|([^\\])', inside, re.S):
            if e[1]:
                out.append(int(e[1], 16))
            elif e[2]:
                out.append(ESCAPES.get(e[2], 63))
            elif e[3]:
                out += e[3].encode()
        yield m.start(), bytes(mix(list(out))), 1, 0
    for m in SPELLED.finditer(text):
        yield m.start(), bytes(mix(list(bytes.fromhex(m[0])))), 1, 0
    for m in JOINED.finditer(text):
        yield m.start(), bytes(mix(list(bytes.fromhex(m[1])))), 1, 0


def rows(text, *how):
    """(where, bytes) of each of the `runs`."""
    return ((at, run) for at, run, _, _ in runs(text, *how))


def sources(tops):
    """(name, path) of every file in the folders and files given."""
    for top in tops:
        if os.path.isfile(top):
            yield os.path.basename(top), top
        for folder, folders, names in os.walk(top):
            folders.sort()
            for name in sorted(names):
                path = os.path.join(folder, name)
                yield os.path.relpath(path, top), path


def looked_at(rel, known, size, a, z):
    """Whether this place of the row is one of KNOWN's, or inside one."""
    where = KNOWN.get((rel, known), ('', ''))[0]
    return any(int(n) == size and int(x) <= a and z <= int(y) for n, x, y in re.findall(r'(\d+):(\d+)-(\d+)', where))


def windows(tops):
    """What to look for: 13 bytes -> the places in our sources that have them; and the files that are no text; and
    how many windows were left out as saying nothing."""
    want, bad, left = {}, [], 0
    for rel, path in sources(tops):
        with open(path, 'rb') as f:
            data = f.read()
        if rel in NOT_TEXT or PICTURES.match(rel):
            continue
        try:
            text = data.decode()
        except UnicodeDecodeError:
            text = '\0'
        if '\0' in text:
            bad.append(f'{rel}: is no text')
            continue
        if rel.endswith(('.patch', '.diff')):  # (without the sign at a line's beginning, so that a row goes on over lines)
            text = re.sub(r'(?m)^[-+ ]', '', text)
        for at, run, size, first in runs(text):
            known = hashlib.sha256(run).hexdigest()
            line = text.count('\n', 0, at) + 1
            for i in range(len(run) - LEAST + 1):
                w = run[i:i + LEAST]
                if len(set(w)) >= VARIED:
                    want.setdefault(w, set()).add((rel, line, known, size, first, i))
                else:
                    left += 1
    return want, bad, left


def find(want, data, np, keys, by_key):
    """The windows of `want` that are in `data`, and where: by their first eight bytes at each of the eight ways to lay words over it."""
    found = {}
    for shift in range(8):
        n = (len(data) - shift) // 8
        if n <= 0:
            continue
        words = np.frombuffer(data, dtype='<u8', count=n, offset=shift)
        for start in range(0, n, 1 << 22):
            part = words[start:start + (1 << 22)]
            at = np.minimum(np.searchsorted(keys, part), len(keys) - 1)
            for i in np.nonzero(keys[at] == part)[0]:
                p = shift + 8 * (start + int(i))
                for w in by_key[data[p:p + 8]]:
                    if data[p:p + LEAST] == w:
                        found.setdefault(w, set()).add(p)
    return found


def main():
    a = argparse.ArgumentParser()
    a.add_argument('sources', nargs='+'), a.add_argument('--program')
    o = a.parse_args()
    try:
        import numpy as np
    except ImportError:
        sys.exit('check-sources: this needs numpy (python3 -m pip install numpy)')
    for s in o.sources:
        if not os.path.exists(s):
            sys.exit(f'check-sources: no {s}')
    if o.program and not os.path.isfile(o.program):
        sys.exit('check-sources: the --program is not there')
    games = [o.program] if o.program else []
    if any(os.path.getsize(g) > LARGEST for g in games):
        sys.exit('check-sources: a file of the title larger than 2 GiB: a package, not the program')
    missing = not sum(map(os.path.getsize, games))
    want, bad, left = windows(o.sources)
    by_key = {}
    for w in want:
        by_key.setdefault(w[:8], []).append(w)
    keys = np.array(sorted(int.from_bytes(k, 'little') for k in by_key), dtype='<u8')
    places, looked, passed = {}, 0, 0
    for g in games:
        with open(g, 'rb') as f:
            data = f.read()
        looked += len(data)
        for w, there in (find(want, data, np, keys, by_key) if len(keys) else {}).items():
            for *place, i in want[w]:
                places.setdefault(tuple(place), {})[i] = there
    for (rel, line, known, size, first), at in sorted(places.items()):
        # (Every stretch of windows that follow one another, here and in the title: place there -> how many came before.
        # Not the longest alone: another in the same row would be seen only once that one is gone.)
        stretches, before, last = [], {}, None
        for i in sorted(at):
            before = {p: (before.get(p - 1, 0) if last == i - 1 else 0) + 1 for p in at[i]}
            longest = max(before.values())
            if stretches and last == i - 1 and longest == stretches[-1][0] + 1:
                stretches.pop()
            stretches.append((longest, i))
            last = i
        for long, end in stretches:
            a, z = first + (end - long + 1) // size + 1, first + (end + LEAST - 1) // size + 1
            if looked_at(rel, known, size, a, z):
                passed += 1
                continue
            bad.append(f'{rel}:{line}: {long + LEAST - 1} bytes in a row that the title has too, as numbers of {size}, '
                       f'the {a}. to the {z}. of the row (sha256 of the row: {known})')
    if missing:
        print('NOT CHECKED against the program: not given, or empty')
    for b in bad:
        print('REFUSED ' + b)
    if bad:
        sys.exit(f'check-sources: {len(bad)} places: take them out, or name them in KNOWN once it is sure that they are not the title\'s')
    if missing:
        sys.exit(2)
    print(f'check-sources: {left} pieces of fewer than {VARIED} different bytes left out')
    print(f'check-sources: {len(want)} pieces of our sources looked for in {len(games)} files, {looked / 1e6:.0f} MB: none is there'
          + (f', but for {passed} places of KNOWN' if passed else ''))


if __name__ == '__main__':
    main()

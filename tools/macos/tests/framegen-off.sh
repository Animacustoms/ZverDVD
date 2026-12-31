#!/bin/sh
# With the frame generator off the switches beside it (VICTORY_FRAMEGEN_PACE, _READY, _EVEN and the others) do nothing in the
# Metal bridge: the launcher passes them always, for the menu over the game can turn the generator on while the game runs.
# Read from the source, nothing is built or run: each function that reads one of them is called by the generator's own
# functions alone (they begin with fg_), and those are entered in few places, each behind `fg_on()` or `fg_mode() != 0`.
cd "$(dirname "$0")/.." || exit 2
sh metal-bridge-m4.sh > /dev/null || exit 2
{ cat metal-bridge.sh; sh metal-bridge-m4.sh; sh metal-bridge-menu.sh; } | python3 -c '
import re, sys
lines = sys.stdin.read().split("\n")
where, now = {}, None
for i, l in enumerate(lines):
    m = re.match(r"^(?:static |inline )*[A-Za-z_][\w<> *]*?\b([A-Za-z_]\w*)\s*\(", l)
    if m and not l.rstrip().endswith(";") and ("{" in l or lines[i + 1].startswith("{")): now = m.group(1)
    where[i] = now
    if l.startswith("}") or (now and l.startswith("static") and l.rstrip().endswith("}")): now = None
code = [re.sub(r"//.*", "", l) for l in lines]
readers = {where[i] for i, l in enumerate(code) if re.search(r"getenv\(\"VICTORY_FRAMEGEN_", l)}
fault = []
if len(readers) < 8 or not all(r and r.startswith("fg_") for r in readers): fault.append("the readers are not the ones known: %s" % sorted(map(str, readers)))
own = {f for f in where.values() if f and f.startswith("fg_")}
# (fg_env, fg_mode and fg_on ask VICTORY_FRAMEGEN itself; the tests of the generator, fg_frame_test and fgt_, are no run.)
free = {"fg_env", "fg_mode", "fg_on", "fg_mvfg", "fg_would"}
reach, grew = set(readers), True
while grew:
    grew = False
    for i, l in enumerate(code):
        f = where[i]
        if f in own and f not in reach and any(re.search(r"\b%s\b" % r, l) for r in reach): reach.add(f); grew = True
seen = 0
for i, l in enumerate(code):
    if where[i] in own or where[i] is None or where[i].startswith("fgt_") or l.startswith("static"): continue
    for r in reach - free:
        if re.search(r"\b%s\s*\(" % r, l):
            seen += 1
            before = " ".join(code[max(0, i - 3):i]) + l.split(r)[0]
            if "fg_on()" not in before and "fg_mode() != 0 && " not in l.split(r)[0]: fault.append("line %d, %s: %s" % (i + 1, where[i], lines[i].strip()[:140]))
if not seen: fault.append("no way into the generator was found: the look is wrong")
print("framegen-off: %d readers, %d functions reach them, entered in %d places" % (len(readers), len(reach), seen))
for f in fault: print("framegen-off: NOT behind fg_on():", f)
sys.exit(bool(fault))'

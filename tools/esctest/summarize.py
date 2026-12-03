import re, sys
text = open(sys.argv[1], encoding="utf-8", errors="replace").read()
skip = re.compile(r"Change(Special|Dynamic)?Color|Winops|XtermSave|TiteInhibit|Reset(Special)?Color")
blocks = re.split(r"\n\*\*\* TEST ", text)[1:]
n = 0
for b in blocks:
    name = b.split(" FAILED", 1)[0]
    if skip.search(name):
        continue
    # exception line: first non-indented line after the traceback frames
    lines = b.splitlines()
    exc = ""
    for i, l in enumerate(lines):
        if re.match(r"^[A-Za-z_.]+(Exception|Error|Failure)\b.*|^esctypes\.", l):
            exc = " | ".join(x.strip() for x in lines[i:i + 3] if x.strip())[:260]
            break
    print(name, "::", exc)
    n += 1
print(n, "in-scope failures", file=sys.stderr)

#!/usr/bin/env python3
"""Prepare a private, patched Python 3 copy of esctest for running against vt520-testhost.

esctest (https://gitlab.freedesktop.org/terminal-wg/esctest, GPL-2.0) is Python 2 and needs a
Unix tty. This script takes an upstream checkout, converts it with lib2to3 and applies the
edits listed below. The result is for local testing only: do not commit or redistribute it.

Usage:
    python prepare.py <upstream esctest/esctest dir> <output dir>

lib2to3 was removed from Python 3.13, so the conversion step runs in WSL (python3 there) if the
local Python lacks it. Set VT520_HOST to the vt520-testhost executable before running esctest.py.
"""
import os
import re
import shutil
import subprocess
import sys


def convert_with_2to3(out):
    try:
        import lib2to3  # noqa: F401
        subprocess.check_call([sys.executable, "-m", "lib2to3", "-w", "-n", out])
        return
    except ImportError:
        pass
    real = os.path.realpath(out).replace("\\", "/")
    wsl_out = "/mnt/" + real[0].lower() + real[2:]  # C:/x -> /mnt/c/x (wslpath is unreliable here)
    subprocess.check_call(["wsl", "-e", "sh", "-c", f"cd '{wsl_out}' && python3 -m lib2to3 -w -n . >/dev/null"])


def edit(path, old, new, count=1, regex=False, flags=0):
    s = open(path, encoding="utf-8").read()
    if regex:
        s2, n = re.subn(old, new, s, flags=flags)
        if n == 0:
            raise SystemExit(f"{path}: pattern not found: {old[:50]!r}")
    else:
        if old not in s:
            raise SystemExit(f"{path}: text not found: {old[:50]!r}")
        s2 = s.replace(old, new) if count == 0 else s.replace(old, new, count)
    open(path, "w", encoding="utf-8", newline="\n").write(s2)


IO_INIT = '''_proc = None
_q = queue.Queue()

def _pump():
  while True:
    b = _proc.stdout.read(1)
    if not b:
      _q.put(None)
      return
    _q.put(b)

def Init():
  global _proc
  _proc = subprocess.Popen([os.environ["VT520_HOST"]], stdin=subprocess.PIPE,
                           stdout=subprocess.PIPE, bufsize=0)
  threading.Thread(target=_pump, daemon=True).start()

def Shutdown():
  try:
    _proc.stdin.close()
    _proc.wait(timeout=5)
  except Exception:
    _proc.kill()

def Write(s, sideChannelOk=True):
  global gSideChannel
  if sideChannelOk and gSideChannel is not None:
    gSideChannel.write(s)
  _proc.stdin.write(s.encode("latin-1"))
  _proc.stdin.flush()
'''

# Progress reporting, added to esctest.py just before RunTest. esctest prints its log only when the
# run is over; this prints one line per test, on stderr, as soon as the test has run.
HELPERS = '''import sys as _sys
import time as _time

_t0 = _time.time()
_last_error = ""

def _note_error(e):
  global _last_error
  lines = str(e).strip().splitlines()
  _last_error = type(e).__name__ + (": " + lines[0][:300] if lines else "")

def _load_baseline():
  """The expected failures (tools/esctest/baseline.txt), if VT520_BASELINE names it."""
  expected = {}
  path = os.environ.get("VT520_BASELINE")
  if path:
    for line in open(path, encoding="utf-8"):
      line = line.strip()
      if line and not line.startswith("#"):
        name, _, category = line.partition(" ")
        expected[name] = category.strip()
  return expected

_baseline = _load_baseline()

def _progress(i, n, name, status):
  global _last_error
  word = "PASS" if status else ("SKIP" if status is None else "FAIL")
  note = ""
  if _baseline:
    if status is False:
      note = "  (expected: %s)" % _baseline[name] if name in _baseline else "  ** UNEXPECTED **"
    elif status and name in _baseline:
      note = "  (in the baseline, but passes now)"
  print("[%3d/%d %4ds] %s  %s%s" % (i, n, _time.time() - _t0, word, name, note), file=_sys.stderr, flush=True)
  if status is False and _last_error:
    print("             " + _last_error, file=_sys.stderr, flush=True)
  _last_error = ""

def RunTest(name, method):'''

IO_READ = '''def read(n):
  """Try to read n bytes. Times out if it takes more than the timeout to read any byte."""
  s = ""
  for i in range(n):
    try:
      b = _q.get(timeout=escargs.args.timeout)
    except queue.Empty:
      raise esctypes.InternalError("Timeout waiting to read.")
    if b is None:
      raise esctypes.InternalError("Host closed the connection.")
    s += b.decode("latin-1")
  return s
'''


def main():
    src, out = sys.argv[1], sys.argv[2]
    if os.path.exists(out):
        shutil.rmtree(out)
    shutil.copytree(src, out, ignore=shutil.ignore_patterns("*.pyc", "__pycache__"))
    convert_with_2to3(out)
    p = lambda f: os.path.join(out, f)

    # 1. Talk to the headless host over pipes instead of a tty. Strings are latin-1.
    edit(p("escio.py"), "import tty\n", "import subprocess\nimport threading\nimport queue\n")
    s = open(p("escio.py"), encoding="utf-8").read()
    s = re.sub(r"def Init\(\):.*?def Write\(s, sideChannelOk=True\):.*?stdout_fd\.write\(s\)\n",
               lambda m: IO_INIT, s, flags=re.S)
    s = re.sub(r"def read\(n\):.*", lambda m: IO_READ, s, flags=re.S)
    open(p("escio.py"), "w", encoding="utf-8", newline="\n").write(s)

    # 2. Python 3 fixes.
    edit(p("esctest.py"), "#!/usr/bin/python2.7", "#!/usr/bin/env python3")
    edit(p("esctest.py"), 'open(escargs.args.logfile, "w")',
         'open(escargs.args.logfile, "w", encoding="utf-8", errors="replace")')
    edit(p("esclog.py"), 'open(escargs.args.logfile, "w")',
         'open(escargs.args.logfile, "w", encoding="utf-8", errors="replace")')
    edit(p("tests/decaln.py"), "size.width() / 2", "size.width() // 2", count=0)
    edit(p("tests/decaln.py"), "size.height() / 2", "size.height() // 2", count=0)
    edit(p("tests/decset.py"), "size.width() / 8", "size.width() // 8")

    # 3. A "vt520" expected terminal: no known-bug expectations, xterm-style screen reading.
    edit(p("escargs.py"), 'choices=("iTerm2", "xterm")', 'choices=("iTerm2", "xterm", "vt520")')
    edit(p("esc.py"), 'def blank():\n  if escargs.args.expected_terminal == "xterm":',
         'def blank():\n  if escargs.args.expected_terminal in ("xterm", "vt520"):')
    s = open(p("escutil.py"), encoding="utf-8").read()
    s = s.replace('    if escargs.args.expected_terminal == "xterm":\n      esccmd.XTERM_WINOPS(esccmd.WINOP_REPORT_SCREEN_SIZE_PIXELS)',
                  '    if escargs.args.expected_terminal in ("xterm", "vt520"):\n      esccmd.XTERM_WINOPS(esccmd.WINOP_REPORT_SCREEN_SIZE_PIXELS)')
    s = s.replace('    # esctest is only asking for one cell at a time, which simplifies things.\n    if escargs.args.expected_terminal == "xterm":',
                  '    # esctest is only asking for one cell at a time, which simplifies things.\n    if escargs.args.expected_terminal in ("xterm", "vt520"):')
    # 4. Per the manual, DECRQCRA with Pp=0 checksums ALL pages and ignores the rectangle.
    #    esctest (like xterm) sends 0 to mean "current page"; ask for page 1 instead.
    s = s.replace("esccmd.DECRQCRA(Pid, 0, rect)", "esccmd.DECRQCRA(Pid, 1, rect)")
    open(p("escutil.py"), "w", encoding="utf-8", newline="\n").write(s)

    # 5. Expected device attributes from EK-VT520-RM.
    edit(p("tests/da.py"), '    elif escargs.args.expected_terminal == "iTerm2":\n      # TODO: Determine',
         '    elif escargs.args.expected_terminal == "vt520":\n'
         '      expected = [65, 1, 2, 7, 9, 12, 18, 19, 21, 23, 24, 42, 44, 45, 46]\n'
         '    elif escargs.args.expected_terminal == "iTerm2":\n      # TODO: Determine')
    edit(p("tests/da2.py"), '    elif escargs.args.expected_terminal == "iTerm2":\n      AssertEQ(params[0], 0)',
         '    elif escargs.args.expected_terminal == "vt520":\n'
         '      AssertEQ(params, [64, 20, 1])\n'
         '    elif escargs.args.expected_terminal == "iTerm2":\n      AssertEQ(params[0], 0)')
    # 6. Progress: one line per test on stderr as it finishes (esctest prints its log only at the end).
    edit(p("esctest.py"), "def RunTest(name, method):\n", HELPERS + "\n")
    edit(p("esctest.py"), "    ok = False\n    esclog.LogError(\"*** TEST %s FAILED:\" % name)\n",
         "    ok = False\n    _note_error(e)\n    esclog.LogError(\"*** TEST %s FAILED:\" % name)\n")
    edit(p("esctest.py"), "  for name, method in MatchingNamesAndMethods():\n    status = RunTest(name, method)\n",
         "  items = list(MatchingNamesAndMethods())\n  for i, (name, method) in enumerate(items, 1):\n    status = RunTest(name, method)\n    _progress(i, len(items), name, status)\n")
    print("prepared", out)


if __name__ == "__main__":
    main()

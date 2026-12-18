"""Damaged copies of real papers: does Glyphbind report an error or crash?
Every STEP-th file of the list (up to 30 MB) is damaged in four ways (cut at 50 % and at 90 % of
its length; 20 and 200 random bytes overwritten) and given to "glyphbind text" and to
"glyphbind bench" (open, render and text of the first 3 pages).
Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
Usage: python run_damaged.py GLYPHBIND_EXE OUT_DIR APPDATA_DIR FILE_LIST [STEP]
GLYPHBIND_EXE may be the word mupdf: the same damaged copies are then given to MuPDF (PyMuPDF).
"""
import sys, os, subprocess, csv, random

exe, out, appdata, listing = sys.argv[1:5]
step = int(sys.argv[5]) if len(sys.argv) > 5 else 6
env = dict(os.environ, APPDATA=appdata)
files = [l.rstrip('\n') for l in open(listing, encoding='utf-8') if l.strip()]
bad, txt = os.path.join(out, 'damaged.pdf'), os.path.join(out, 'damaged.txt')

MUPDF = """
import sys, fitz
fitz.TOOLS.mupdf_display_errors(False)
try:
    with fitz.open(sys.argv[2]) as d:
        for n, pg in enumerate(d):
            if sys.argv[1] == 'text':
                pg.get_text()
            elif n < 3:
                pg.get_pixmap(dpi=150)
                pg.get_text()
except Exception:
    sys.exit(1)
"""


def run(args):
    """ok, error (clean message), panic or timeout."""
    cmd = [exe] + args
    if exe == 'mupdf':  # reference: MuPDF in a process of its own (text of all pages, or drawing 3 pages)
        cmd = [sys.executable, '-I', '-c', MUPDF, args[0], args[-1] if args[0] == 'bench' else args[1]]
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    try:
        err = p.communicate(timeout=60)[1].decode('utf-8', 'replace')
    except subprocess.TimeoutExpired:
        # the whole process tree: on Windows the command line runs inside a second program
        subprocess.run(['taskkill', '/T', '/F', '/PID', str(p.pid)], capture_output=True) if os.name == 'nt' else p.kill()
        p.communicate()
        return 'timeout'
    if 'panicked' in err or p.returncode not in (0, 1, 2):
        return 'panic'
    return 'ok' if p.returncode == 0 else 'error'


out_csv = open(os.path.join(out, 'damaged.csv'), 'w', newline='', encoding='utf-8')
w = csv.writer(out_csv)
w.writerow(['id', 'damage', 'text', 'bench'])
for i in range(0, len(files), step):
    if os.path.getsize(files[i]) > 30e6:
        continue
    data = open(files[i], 'rb').read()
    rng = random.Random(i)
    for kind in ('cut50', 'cut90', 'bytes20', 'bytes200'):
        if kind.startswith('cut'):
            d = data[:len(data) * int(kind[3:]) // 100]
        else:
            d = bytearray(data)
            for _ in range(int(kind[5:])):
                d[rng.randrange(len(d))] = rng.randrange(256)
        open(bad, 'wb').write(d)
        res = [run(['text', bad, txt]), run(['bench', '--no-accuracy', '--repeat', '1', '--pages', '3', bad])]
        w.writerow([i, kind] + res)
        out_csv.flush()
        if 'timeout' in res or 'panic' in res:  # keep the input for diagnosis
            os.replace(bad, os.path.join(out, 'damaged_%d_%s.pdf' % (i, kind)))
    print(i, len(files), flush=True)
for f in (bad, txt):
    if os.path.exists(f):
        os.remove(f)
print('done', flush=True)

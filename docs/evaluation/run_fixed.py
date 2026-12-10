"""Text agreement of another Glyphbind build with MuPDF (same measures as run.py, text only).
Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
Usage: python run_fixed.py GLYPHBIND_EXE OUT_DIR APPDATA_DIR FILE_LIST
"""
import sys, os, subprocess, time, csv, re, collections, unicodedata
import fitz

exe, out, appdata, listing = sys.argv[1:5]
env = dict(os.environ, APPDATA=appdata)
files = [l.rstrip('\n') for l in open(listing, encoding='utf-8') if l.strip()]
tok = re.compile(r'\w\w+', re.U)

def bag(t):
    return collections.Counter(tok.findall(unicodedata.normalize('NFKC', t).lower()))

def grams(t):
    s = ''.join(c for c in unicodedata.normalize('NFKC', t).lower() if c.isalnum())
    return collections.Counter(s[i:i + 5] for i in range(len(s) - 4))

def f1(a, b):
    if not a and not b:
        return ''
    inter = sum((a & b).values())
    if inter == 0:
        return 0.0
    p, r = inter / sum(a.values()), inter / sum(b.values())
    return round(2 * p * r / (p + r), 4)

w = csv.writer(open(os.path.join(out, 'results_fixed.csv'), 'w', newline='', encoding='utf-8'))
w.writerow(['id', 'g_text_exit', 'g_text_s', 'g_chars', 'f1_g_m', 'c5_g_m'])
gt = os.path.join(out, 'g2.txt')
for i, path in enumerate(files):
    if os.path.exists(gt):
        os.remove(gt)
    t = time.perf_counter()
    try:
        code = subprocess.run([exe, 'text', path, gt], env=env, capture_output=True, timeout=600).returncode
    except subprocess.TimeoutExpired:
        code = 'timeout'
    s = time.perf_counter() - t
    try:
        g = open(gt, encoding='utf-8', errors='replace').read()
    except OSError:
        g = ''
    try:
        with fitz.open(path) as d:
            m = '\n'.join(pg.get_text() for pg in d)
    except Exception:
        m = ''
    w.writerow([i, code, round(s, 3), len(g.strip()), f1(bag(g), bag(m)) if g.strip() and m.strip() else '', f1(grams(g), grams(m)) if g.strip() and m.strip() else ''])
    if i % 50 == 0:
        print(i, len(files), flush=True)
print('done', flush=True)

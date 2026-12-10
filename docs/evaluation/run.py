"""Benchmark of Glyphbind against MuPDF and Xpdf on a folder corpus of PDFs (read-only).
Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
Usage: python run.py GLYPHBIND_EXE OUT_DIR APPDATA_DIR FILE_LIST
"""
import sys, os, subprocess, time, csv, re, statistics, collections, unicodedata
import fitz

exe, out, appdata, listing = sys.argv[1:5]
env = dict(os.environ, APPDATA=appdata)
files = [l.rstrip('\n') for l in open(listing, encoding='utf-8') if l.strip()]
res = os.path.join(out, 'results.csv')
done = set()
if os.path.exists(res):
    done = {r['id'] for r in csv.DictReader(open(res, encoding='utf-8'))}
cols = ['id', 'size_mb', 'pages', 'g_bench_exit', 'g_open_ms', 'g_render_ms', 'g_text_ms', 'g_peak_mb',
        'm_ok', 'm_open_ms', 'm_render_ms', 'm_text_ms',
        'g_text_exit', 'g_text_s', 'g_chars', 'x_text_exit', 'x_text_s', 'x_chars', 'm_full_s', 'm_chars',
        'f1_g_m', 'f1_x_m', 'f1_g_x', 'c5_g_m', 'c5_x_m', 'c5_g_x', 'scan', 'note']
f = open(res, 'a', newline='', encoding='utf-8')
w = csv.DictWriter(f, cols)
if not done:
    w.writeheader()
tok = re.compile(r'\w\w+', re.U)

def bag(t):
    return collections.Counter(tok.findall(unicodedata.normalize('NFKC', t).lower()))

def grams(t):
    # Whitespace-free: letters and digits only, as overlapping 5-character pieces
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

def run(cmd, timeout):
    t = time.perf_counter()
    try:
        p = subprocess.run(cmd, env=env, capture_output=True, timeout=timeout)
        return p.returncode, time.perf_counter() - t, p.stdout.decode('utf-8', 'replace'), p.stderr.decode('utf-8', 'replace')
    except subprocess.TimeoutExpired:
        return 'timeout', time.perf_counter() - t, '', ''

def read(p):
    try:
        return open(p, encoding='utf-8', errors='replace').read()
    except OSError:
        return ''

for i, path in enumerate(files):
    fid = str(i)
    if fid in done:
        continue
    r = dict.fromkeys(cols, '')
    r['id'] = fid
    r['size_mb'] = round(os.path.getsize(path) / 1e6, 3)
    notes = []
    # Glyphbind: in-process timings from its own bench command (single thread, median of 3)
    code, _, so, se = run([exe, 'bench', '--no-accuracy', '--repeat', '3', '--pages', '10', path], 600)
    r['g_bench_exit'] = code
    for line in so.splitlines():
        m = re.match(r'.*,(\d+),([\d.]+),([\d.]+),([\d.]+),([\d.]+)$', line)
        if m:
            r['pages'], _, r['g_open_ms'], r['g_render_ms'], r['g_text_ms'] = m.groups()
        m = re.match(r'# peak memory: (\d+) MB', line)
        if m:
            r['g_peak_mb'] = m.group(1)
    if code != 0:
        notes.append('bench: ' + (se.strip().splitlines() or ['?'])[-1][:120])
    # MuPDF: the same measurements in-process
    try:
        o, rn, tx = [], [], []
        for _ in range(3):
            t = time.perf_counter(); d = fitz.open(path); o.append((time.perf_counter() - t) * 1000)
            n = min(10, d.page_count)
            t = time.perf_counter()
            for p in range(n):
                d[p].get_pixmap(dpi=150)
            rn.append((time.perf_counter() - t) * 1000 / max(n, 1))
            t = time.perf_counter()
            for p in range(n):
                d[p].get_text()
            tx.append((time.perf_counter() - t) * 1000 / max(n, 1))
            if not r['pages']:
                r['pages'] = d.page_count
            d.close()
        r['m_ok'] = 1
        r['m_open_ms'], r['m_render_ms'], r['m_text_ms'] = (round(statistics.median(v), 2) for v in (o, rn, tx))
    except Exception as e:
        r['m_ok'] = 0; notes.append('mupdf: ' + str(e)[:100])
    # Whole-document text: the three tools
    gt, xt = os.path.join(out, 'g.txt'), os.path.join(out, 'x.txt')
    for p in (gt, xt):
        if os.path.exists(p):
            os.remove(p)
    r['g_text_exit'], s, _, se = run([exe, 'text', path, gt], 600); r['g_text_s'] = round(s, 3)
    if r['g_text_exit'] != 0:
        notes.append('text: ' + (se.strip().splitlines() or ['?'])[-1][:120])
    r['x_text_exit'], s, _, _ = run(['pdftotext', '-enc', 'UTF-8', path, xt], 600); r['x_text_s'] = round(s, 3)
    g, x, m = read(gt), read(xt), ''
    try:
        t = time.perf_counter()
        with fitz.open(path) as d:
            m = '\n'.join(pg.get_text() for pg in d)
        r['m_full_s'] = round(time.perf_counter() - t, 3)
    except Exception as e:
        notes.append('mupdf text: ' + str(e)[:100])
    r['g_chars'], r['x_chars'], r['m_chars'] = len(g.strip()), len(x.strip()), len(m.strip())
    bg, bx, bm = bag(g), bag(x), bag(m)
    r['f1_g_m'], r['f1_x_m'], r['f1_g_x'] = f1(bg, bm), f1(bx, bm), f1(bg, bx)
    cg, cx, cm = grams(g), grams(x), grams(m)
    r['c5_g_m'], r['c5_x_m'], r['c5_g_x'] = f1(cg, cm), f1(cx, cm), f1(cg, cx)
    try:
        # Scanned paper: a picture covers most of each of the first pages
        with fitz.open(path) as d:
            k = min(3, d.page_count); big = 0
            for pn in range(k):
                pg = d[pn]; area = abs(pg.rect)
                if any(abs(fitz.Rect(i['bbox'])) > 0.8 * area for i in pg.get_image_info()):
                    big += 1
            r['scan'] = 1 if k and big == k else 0
    except Exception:
        pass
    r['note'] = '; '.join(notes)
    w.writerow(r); f.flush()
    if i % 25 == 0:
        print(i, len(files), flush=True)
print('done', flush=True)

"""Agreement of rendered pages between Glyphbind and MuPDF: one page per file at 72 dpi, grey,
averaged over 4 x 4 pixel blocks (so that anti-aliasing does not count), then the mean absolute
difference in grey levels (0 to 255).
Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
Usage: python run_render.py GLYPHBIND_EXE OUT_DIR APPDATA_DIR FILE_LIST
"""
import sys, os, subprocess, csv
import fitz
import numpy as np
from PIL import Image

exe, out, appdata, listing = sys.argv[1:5]
env = dict(os.environ, APPDATA=appdata)
files = [l.rstrip('\n') for l in open(listing, encoding='utf-8') if l.strip()]
keep = os.path.join(out, 'render_pages'); os.makedirs(keep, exist_ok=True)

def blocks(a):
    h, w = a.shape[0] // 4 * 4, a.shape[1] // 4 * 4
    return a[:h, :w].reshape(h // 4, 4, w // 4, 4).mean(axis=(1, 3))

w = csv.writer(open(os.path.join(out, 'render.csv'), 'w', newline='', encoding='utf-8'))
w.writerow(['id', 'page', 'mad', 'note'])
tif = os.path.join(out, 'g.tif')
for i, path in enumerate(files):
    note, mad, page = '', '', ''
    try:
        with fitz.open(path) as d:
            page = 1 + i % d.page_count
            pm = d[page - 1].get_pixmap(dpi=72, colorspace=fitz.csGRAY, alpha=False)
            m = np.frombuffer(pm.samples, dtype=np.uint8).reshape(pm.height, pm.width).astype(np.float32)
        if os.path.exists(tif):
            os.remove(tif)
        p = subprocess.run([exe, 'convert', path, tif, '--dpi', '72', '--pages', str(page)], env=env, capture_output=True, timeout=300)
        if p.returncode != 0 or not os.path.exists(tif):
            note = 'glyphbind: ' + (p.stderr.decode('utf-8', 'replace').strip().splitlines() or ['?'])[-1][:100]
        else:
            with Image.open(tif) as im:
                g = np.asarray(im.convert('L'), dtype=np.float32)
            if abs(g.shape[0] - m.shape[0]) > 3 or abs(g.shape[1] - m.shape[1]) > 3:
                note = 'size %s vs %s' % (g.shape, m.shape)
            h, wd = min(g.shape[0], m.shape[0]), min(g.shape[1], m.shape[1])
            gb, mb = blocks(g[:h, :wd]), blocks(m[:h, :wd])
            mad = round(float(np.abs(gb - mb).mean()), 3)
            if mad > 4:  # keep the pair for inspection
                Image.fromarray(np.hstack([g[:h, :wd], m[:h, :wd]]).astype(np.uint8)).save(os.path.join(keep, '%04d_p%d_%.1f.png' % (i, page, mad)))
    except Exception as e:
        note = (note + ' ' + str(e)[:100]).strip()
    w.writerow([i, page, mad, note])
    if i % 50 == 0:
        print(i, len(files), flush=True)
print('done', flush=True)

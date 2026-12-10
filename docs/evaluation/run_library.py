"""Library index: build time, size and query times (whole process, index load included).
Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
Usage: python run_library.py GLYPHBIND_EXE OUT_DIR APPDATA_DIR FOLDER
"""
import sys, os, subprocess, time, json, statistics, re

exe, out, appdata, folder = sys.argv[1:5]
env = dict(os.environ, APPDATA=appdata)
idx = os.path.join(out, 'library.bin')
if os.path.exists(idx):
    os.remove(idx)
t = time.perf_counter()
p = subprocess.run([exe, 'library', '--index', idx, 'index', folder], env=env, capture_output=True)
build = time.perf_counter() - t
msg = (p.stdout.decode('utf-8', 'replace') + p.stderr.decode('utf-8', 'replace')).strip()
t = time.perf_counter()
subprocess.run([exe, 'library', '--index', idx, 'index', folder], env=env, capture_output=True)
update = time.perf_counter() - t
queries = ['ringwoodite', 'shock melt vein', '"high-pressure polymorph"', 'bridgmanite raman', 'ringwoodite 20-25 GPa', 'majorite year:2010-2020',
           'wadsleyite olivine transformation kinetics', '"back-scattered electron"', 'zzzznotaword', 'jadeite']
times, hits = [], {}
for qy in queries:
    runs = []
    for _ in range(5):
        t = time.perf_counter()
        r = subprocess.run([exe, 'library', '--index', idx, 'search', qy], env=env, capture_output=True)
        runs.append(time.perf_counter() - t)
    times.append(statistics.median(runs))
    hits[qy] = len([l for l in r.stdout.decode('utf-8', 'replace').splitlines() if l.strip()])
t = time.perf_counter(); subprocess.run([exe, '--version'], env=env, capture_output=True); start = time.perf_counter() - t
res = {'lib_build_s': '%.0f' % build, 'lib_update_s': '%.1f' % update, 'lib_size_mb': '%.1f' % (os.path.getsize(idx) / 1e6), 'lib_msg': msg[-300:],
       'lib_query_med_ms': '%.0f' % (statistics.median(times) * 1000), 'lib_query_max_ms': '%.0f' % (max(times) * 1000), 'lib_n_queries': len(queries),
       'lib_start_ms': '%.0f' % (start * 1000), 'lib_query_times_ms': {q: round(t * 1000) for q, t in zip(queries, times)}, 'lib_output_lines': hits}
json.dump(res, open(os.path.join(out, 'library.json'), 'w', encoding='utf-8'), indent=1)
print(json.dumps(res, indent=1))

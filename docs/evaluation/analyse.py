"""Summary statistics and figures from the benchmark results (results.csv and the optional
results_fixed.csv, render.csv, library.json, tests.json in the same folder).
Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

Usage: python analyse.py RESULTS_DIR OUT_STATS_JSON FIGURES_DIR
"""
import csv
import json
import os
import statistics as st
import sys

import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

src, out_json, figs = sys.argv[1:4]
plt.rcParams["font.family"] = "Times New Roman"
plt.rcParams["font.size"] = 10


def load(name):
    p = os.path.join(src, name)
    return list(csv.DictReader(open(p, encoding="utf-8"))) if os.path.exists(p) else []


def num(rows, key, cond=lambda r: True):
    v = []
    for r in rows:
        if cond(r) and r.get(key) not in ("", None):
            try:
                v.append(float(r[key]))
            except ValueError:
                pass
    return v


def q(v, p):
    v = sorted(v)
    if not v:
        return float("nan")
    k = (len(v) - 1) * p
    lo, hi = int(k), min(int(k) + 1, len(v) - 1)
    return v[lo] + (v[hi] - v[lo]) * (k - lo)


def med(v):
    return st.median(v) if v else float("nan")


def f1(x):
    return "%.1f" % x


def f2(x):
    return "%.2f" % x


def f3(x):
    return "%.3f" % x


rows = load("results.csv")
R = {}
n = len(rows)
ok = lambda r: r["g_bench_exit"] == "0" and r["m_ok"] == "1"
both = [r for r in rows if ok(r)]
R["n_files"] = n
R["n_pages"] = int(sum(num(rows, "pages")))
R["n_pages_fmt"] = format(R["n_pages"], ",")
R["total_gb"] = f2(sum(num(rows, "size_mb")) / 1000)
R["size_med_mb"] = f1(med(num(rows, "size_mb")))
R["size_max_mb"] = "%.0f" % max(num(rows, "size_mb"))
R["pages_med"] = "%.0f" % med(num(rows, "pages"))
R["pages_max"] = "%.0f" % max(num(rows, "pages"))
R["n_scan"] = sum(r["scan"] == "1" for r in rows)
R["n_born"] = n - R["n_scan"]

# Robustness
R["g_bench_fail"] = sum(r["g_bench_exit"] != "0" for r in rows)
R["g_text_fail"] = sum(r["g_text_exit"] != "0" for r in rows)
R["g_timeout"] = sum("timeout" in (r["g_bench_exit"], r["g_text_exit"]) for r in rows)
R["m_fail"] = sum(r["m_ok"] != "1" for r in rows)
R["x_fail"] = sum(r["x_text_exit"] != "0" for r in rows)
R["g_empty"] = sum(r["g_text_exit"] == "0" and r["g_chars"] == "0" for r in rows)
R["m_empty"] = sum(r["m_chars"] == "0" for r in rows)
R["x_empty"] = sum(r["x_text_exit"] == "0" and r["x_chars"] == "0" for r in rows)
R["empty_all_three"] = sum(r["g_chars"] == "0" and r["m_chars"] == "0" and r["x_chars"] == "0" for r in rows)
R["empty_any"] = sum("0" in (r["g_chars"], r["m_chars"], r["x_chars"]) for r in rows)
R["fail_notes"] = sorted({r["note"] for r in rows if r["note"]})[:30]

# Speed (per-file values; each is the median of three runs)
for tool in "gm":
    for k in ("open_ms", "render_ms", "text_ms"):
        v = num(both, tool + "_" + k)
        R["%s_%s_med" % (tool, k)] = f1(med(v))
        R["%s_%s_q1" % (tool, k)] = f1(q(v, 0.25))
        R["%s_%s_q3" % (tool, k)] = f1(q(v, 0.75))
        R["%s_%s_p95" % (tool, k)] = f1(q(v, 0.95))
for k in ("open_ms", "render_ms", "text_ms"):
    ratio = [float(r["g_" + k]) / float(r["m_" + k]) for r in both if float(r["m_" + k]) > 0 and float(r["g_" + k]) > 0]
    R["ratio_%s_med" % k] = f2(med(ratio))
    R["ratio_%s_q1" % k] = f2(q(ratio, 0.25))
    R["ratio_%s_q3" % k] = f2(q(ratio, 0.75))
    R["g_faster_%s_pct" % k] = "%.0f" % (100 * sum(x < 1 for x in ratio) / max(len(ratio), 1))
R["text_ratio_fmt"] = "%.1f" % float(R["ratio_text_ms_med"])
mem = num(rows, "g_peak_mb")
R["mem_med"], R["mem_p95"], R["mem_max"] = "%.0f" % med(mem), "%.0f" % q(mem, 0.95), "%.0f" % max(mem)
# Peak memory against file size, for the largest files
big = sorted(((float(r["size_mb"]), float(r["g_peak_mb"])) for r in rows if r["g_peak_mb"]), reverse=True)[:3]
R["mem_big"] = "; ".join("%.0f MB file: %.0f MB" % b for b in big)

R["mem_over_200"] = sum(x > 200 for x in mem)
bigrow = max(rows, key=lambda r: float(r["size_mb"]))
R["big_size_mb"], R["big_pages"] = "%.0f" % float(bigrow["size_mb"]), format(int(bigrow["pages"]), ",")
R["big_g_open_s"], R["big_m_open_s"] = f2(float(bigrow["g_open_ms"]) / 1000), f2(float(bigrow["m_open_ms"]) / 1000)
R["big_peak_gb"] = f1(float(bigrow["g_peak_mb"]) / 1000)
R["big_g_text_s"], R["big_x_text_s"], R["big_m_text_s"] = ("%.0f" % float(bigrow[k]) for k in ("g_text_s", "x_text_s", "m_full_s"))

# Whole-document text from the command line (process start included)
gt, xt, mt = num(rows, "g_text_s"), num(rows, "x_text_s"), num(rows, "m_full_s")
R["g_text_s_med"], R["x_text_s_med"], R["m_full_s_med"] = f2(med(gt)), f2(med(xt)), f2(med(mt))
R["g_text_total_min"], R["x_text_total_min"], R["m_text_total_min"] = f1(sum(gt) / 60), f1(sum(xt) / 60), f1(sum(mt) / 60)

# Agreement of the text
has = lambda r: r["g_chars"] not in ("", "0") and r["m_chars"] not in ("", "0") and r["x_chars"] not in ("", "0")
txt = [r for r in rows if has(r)]
R["n_text"] = len(txt)
for name, sel in (("all", lambda r: True), ("born", lambda r: r["scan"] == "0"), ("scan", lambda r: r["scan"] == "1")):
    R["n_text_" + name] = sum(sel(r) for r in txt)
    for k in ("f1_g_m", "f1_x_m", "f1_g_x", "c5_g_m", "c5_x_m", "c5_g_x"):
        v = num(txt, k, sel)
        R["%s_%s_med" % (k, name)] = f3(med(v))
        R["%s_%s_q1" % (k, name)] = f3(q(v, 0.25))
        R["%s_%s_p10" % (k, name)] = f3(q(v, 0.10))
R["g_chars_ratio_med"] = f3(med([float(r["g_chars"]) / float(r["m_chars"]) for r in txt]))
R["low_c5"] = sum(float(r["c5_g_m"]) < 0.9 for r in txt if r["c5_g_m"])
R["low_c5_x"] = sum(float(r["c5_x_m"]) < 0.9 for r in txt if r["c5_x_m"])

# Files in which only Glyphbind's characters disagree (the two references agree with each other)
lost = lambda g, x: g < 0.5 and x >= 0.8
part = lambda g, x: 0.5 <= g < 0.9 and x >= 0.9
R["dec_fail"] = sum(lost(float(r["c5_g_m"]), float(r["c5_x_m"])) for r in txt)
R["dec_part"] = sum(part(float(r["c5_g_m"]), float(r["c5_x_m"])) for r in txt)
R["g_only_empty"] = sum(r["g_chars"] == "0" and r["m_chars"] != "0" and r["x_chars"] != "0" for r in rows)
R["f1_g_low_born"] = sum(float(r["f1_g_m"]) < 0.9 for r in txt if r["scan"] == "0")
R["f1_x_low_born"] = sum(float(r["f1_x_m"]) < 0.9 for r in txt if r["scan"] == "0")

# After the repair of word-space detection
fixed = {r["id"]: r for r in load("results_fixed.csv")}
if fixed:
    pairs = [(r, fixed[r["id"]]) for r in txt if r["id"] in fixed and fixed[r["id"]].get("f1_g_m") not in ("", None)]
    R["n_fixed"] = len(pairs)
    for name, sel in (("all", lambda r: True), ("born", lambda r: r["scan"] == "0"), ("scan", lambda r: r["scan"] == "1")):
        v = [float(b["f1_g_m"]) for a, b in pairs if sel(a)]
        R["fix_f1_g_m_%s_med" % name], R["fix_f1_g_m_%s_q1" % name], R["fix_f1_g_m_%s_p10" % name] = f3(med(v)), f3(q(v, 0.25)), f3(q(v, 0.10))
        v = [float(b["c5_g_m"]) for a, b in pairs if sel(a)]
        R["fix_c5_g_m_%s_med" % name] = f3(med(v))
    R["fix_dec_fail"] = sum(lost(float(b["c5_g_m"]), float(a["c5_x_m"])) for a, b in pairs)
    R["fix_dec_part"] = sum(part(float(b["c5_g_m"]), float(a["c5_x_m"])) for a, b in pairs)
    R["fix_f1_g_low_born"] = sum(float(b["f1_g_m"]) < 0.9 for a, b in pairs if a["scan"] == "0")
    R["fix_text_fail"] = sum(r["g_text_exit"] != "0" for r in fixed.values())
    R["fix_only_empty"] = sum(fixed[r["id"]]["g_chars"] == "0" and r["m_chars"] != "0" for r in rows if r["id"] in fixed)
    R["fix_c5_worse"] = sum(float(b["c5_g_m"]) < float(a["c5_g_m"]) - 0.005 for a, b in pairs)
    R["fix_c5_better"] = sum(float(b["c5_g_m"]) > float(a["c5_g_m"]) + 0.005 for a, b in pairs)
    sel = lambda a: lost(float(a["c5_g_m"]), float(a["c5_x_m"])) or part(float(a["c5_g_m"]), float(a["c5_x_m"]))
    R["fix_c5_better_other"] = sum(float(b["c5_g_m"]) > float(a["c5_g_m"]) + 0.005 and not sel(a) for a, b in pairs)
    for name, sel in (("born", lambda r: r["scan"] == "0"), ("scan", lambda r: r["scan"] == "1")):
        v = [float(b["c5_g_m"]) for a, b in pairs if sel(a)]
        R["fix_c5_g_m_%s_p10" % name] = f3(q(v, 0.10))
    R["dec_any"] = R["dec_fail"] + R["dec_part"] + R["g_only_empty"]
    R["dec_left"] = R["fix_dec_fail"] + R["fix_dec_part"] + R["fix_only_empty"]
    R["dec_repaired"] = R["dec_any"] - R["dec_left"]
    R["fix_improved"] = sum(float(b["f1_g_m"]) > float(a["f1_g_m"]) + 0.005 for a, b in pairs)
    R["fix_worse"] = sum(float(b["f1_g_m"]) < float(a["f1_g_m"]) - 0.005 for a, b in pairs)

# Agreement of the rendering
ren = load("render.csv")
if ren:
    d = num(ren, "mad")
    R["n_render"] = len(d)
    R["render_fail"] = sum(r["mad"] == "" for r in ren)
    R["mad_med"], R["mad_p90"], R["mad_p99"], R["mad_max"] = f2(med(d)), f2(q(d, 0.90)), f2(q(d, 0.99)), f2(max(d))
    R["mad_over4"] = sum(x > 4 for x in d)
    R["mad_over10"] = sum(x > 10 for x in d)

for tag, name in (("fix", "damaged_fixed.csv"), ("mu", "damaged_mupdf.csv")):
    d2 = load(name)
    for res in ("ok", "error", "panic", "timeout"):
        if d2:
            R["dam_%s_text_%s" % (tag, res)] = sum(r["text"] == res for r in d2)
dam = load("damaged.csv")
if dam:
    R["dam_n"] = len(dam)
    R["dam_files"] = len({r["id"] for r in dam})
    for col in ("text", "bench"):
        for res in ("ok", "error", "panic", "timeout"):
            R["dam_%s_%s" % (col, res)] = sum(r[col] == res for r in dam)
    R["dam_panic_any"] = sum("panic" in (r["text"], r["bench"]) for r in dam)
    R["dam_timeout_any"] = sum("timeout" in (r["text"], r["bench"]) for r in dam)

for extra in ("library.json", "tests.json", "static.json"):
    p = os.path.join(src, extra)
    if os.path.exists(p):
        R.update(json.load(open(p, encoding="utf-8")))

json.dump(R, open(out_json, "w", encoding="utf-8"), indent=1)


def ecdf(ax, v, label, style):
    v = sorted(v)
    ax.plot(v, [(i + 1) / len(v) for i in range(len(v))], style, label=label, lw=1.3, color="black")


os.makedirs(figs, exist_ok=True)
fig, axes = plt.subplots(1, 3, figsize=(7.4, 2.6), dpi=300)
for ax, k, title in zip(axes, ("open_ms", "render_ms", "text_ms"), ("(a) Open a file (ms)", "(b) Render a page at 150 dpi (ms)", "(c) Text of a page (ms)")):
    ecdf(ax, num(both, "g_" + k), "Glyphbind 0.3.10", "-")
    ecdf(ax, num(both, "m_" + k), "MuPDF 1.26.10", "--")
    ax.set_xscale("log"); ax.set_xlabel(title); ax.set_ylim(0, 1); ax.grid(True, which="major", lw=0.3, color="#bbbbbb")
axes[0].set_ylabel("Fraction of files")
axes[0].legend(frameon=False, fontsize=8, loc="lower right")
fig.tight_layout()
fig.savefig(os.path.join(figs, "fig3_speed.png"), bbox_inches="tight", pad_inches=0.05)

fig, axes = plt.subplots(1, 2, figsize=(7.0, 2.8), dpi=300)
ecdf(axes[0], num(txt, "f1_g_m"), "Glyphbind 0.3.10 vs MuPDF", "-")
if fixed:
    ecdf(axes[0], [float(b["f1_g_m"]) for a, b in pairs], "Glyphbind, repaired, vs MuPDF", "-.")
ecdf(axes[0], num(txt, "f1_x_m"), "Xpdf vs MuPDF", "--")
axes[0].set_xlabel("(a) Word agreement (F1)"); axes[0].set_ylabel("Fraction of files"); axes[0].set_xlim(0.4, 1.0)
ecdf(axes[1], num(txt, "c5_g_m"), "Glyphbind 0.3.10 vs MuPDF", "-")
if fixed:
    ecdf(axes[1], [float(b["c5_g_m"]) for a, b in pairs], "Glyphbind, repaired, vs MuPDF", "-.")
ecdf(axes[1], num(txt, "c5_x_m"), "Xpdf vs MuPDF", "--")
axes[1].set_xlabel("(b) Character 5-gram agreement (F1)"); axes[1].set_xlim(0.4, 1.0)
for ax in axes:
    ax.set_ylim(0, 1); ax.grid(True, lw=0.3, color="#bbbbbb")
axes[0].legend(frameon=False, fontsize=8, loc="upper left")
fig.tight_layout()
fig.savefig(os.path.join(figs, "fig4_text.png"), bbox_inches="tight", pad_inches=0.05)
print(json.dumps({k: v for k, v in R.items() if k != "fail_notes"}, indent=0)[:6000])
print("notes:", R["fail_notes"])

"""Checks listing.md against the Microsoft Store's length limits for each field.
Run from the project folder:  python packaging/store/check_listing.py
Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
"""
import re
import sys
from pathlib import Path

text = (Path(__file__).parent / "listing.md").read_text(encoding="utf-8")
fields = {m.group(1).strip(): m.group(2).strip() for m in re.finditer(r"^## (.+?)\n(.*?)(?=^## |\Z)", text, re.S | re.M)}

problems = []


def limit(name, n):
    value = fields.get(name, "")
    if not value:
        problems.append(f"{name}: empty")
    elif len(value) > n:
        problems.append(f"{name}: {len(value)} characters, limit {n}")
    else:
        print(f"ok  {name}: {len(value)} / {n} characters")


limit("Product name", 256)
limit("Short title", 50)
limit("Short description", 1000)
limit("Description", 10000)
limit("What's new in this version", 1500)
limit("Copyright and trademark info", 200)

features = [l[2:].strip() for l in fields.get("Product features", "").splitlines() if l.startswith("- ")]
if len(features) > 20:
    problems.append(f"Product features: {len(features)}, limit 20")
for f in features:
    if len(f) > 200:
        problems.append(f"Product feature over 200 characters: {f}")
print(f"ok  Product features: {len(features)} / 20, longest {max(map(len, features))} / 200 characters")

terms = [l.strip() for l in fields.get("Search terms", "").splitlines() if l.strip()]
words = sum(len(t.split()) for t in terms)
if len(terms) > 7 or any(len(t) > 30 for t in terms) or words > 21:
    problems.append(f"Search terms: {len(terms)} terms (limit 7), longest {max(map(len, terms))} characters (limit 30), {words} words (limit 21)")
else:
    print(f"ok  Search terms: {len(terms)} / 7 terms, {words} / 21 words")

for name, value in fields.items():
    if "YOUR-VERCEL-ADDRESS" in value:
        print(f"todo {name}: put in your website's address")

if problems:
    print("\n".join("FAIL " + p for p in problems))
    sys.exit(1)

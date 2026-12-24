#!/usr/bin/env python3
"""Collect the licences of everything Papermoth is made of into LICENCES.txt and app/src/licences.gz.
Run it again after changing the libraries: python3 tools/licences.py"""
import collections, gzip, json, os, re, subprocess, sys

here = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
meta = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked"], cwd=here, check=True, capture_output=True).stdout)
packs = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
start = [i for i in meta["workspace_members"]]
seen, todo = set(), list(start)
while todo:
    i = todo.pop()
    if i in seen:
        continue
    seen.add(i)
    for d in nodes[i]["deps"]:
        # What only the tests or the build use is not part of the program.
        if any(k["kind"] is None for k in d["dep_kinds"]):
            todo.append(d["pkg"])

def files(p):
    d = os.path.dirname(p["manifest_path"])
    out = []
    for dd in (d, os.path.join(d, "LICENSES"), os.path.join(d, "licenses")):
        if os.path.isdir(dd):
            for f in sorted(os.listdir(dd)):
                if re.match(r"(?i)(licen[cs]e|copying|copyright|notice|unlicense|ofl)", f) and os.path.isfile(os.path.join(dd, f)):
                    out.append(os.path.join(dd, f))
    if p.get("license_file"):
        f = os.path.join(d, p["license_file"])
        if f not in out and os.path.isfile(f):
            out.append(f)
    return out

def clean(t):
    return "\n".join(l.rstrip() for l in t.replace("\r\n", "\n").strip().split("\n"))

own = {p for p in start}
texts, who, bare, listed = {}, collections.defaultdict(list), [], []
for i in sorted(seen, key=lambda i: (packs[i]["name"].lower(), packs[i]["version"])):
    p = packs[i]
    if i in own:
        continue
    n = f'{p["name"]} {p["version"]}'
    listed.append(f'{n}  ({p.get("license") or "see its text below"})')
    fs = files(p)
    if not fs:
        bare.append(n)
    for f in fs:
        t = clean(open(f, encoding="utf-8", errors="replace").read())
        k = re.sub(r"\s+", " ", t)
        texts[k] = t
        who[k].append(n)

o = ["PAPERMOTH", "", "Papermoth is made of its own code and of the free libraries listed here. Thank you to everyone who wrote them.", "",
     "Pages are drawn by hayro, by Laurenz Stampfl and others, changed in places for Papermoth. The window is made with egui, by Emil Ernerfeldt and others.",
     "Scanning, cleaning up pages and reading words is shared with Simple Scan.", "", f"{len(listed)} LIBRARIES", ""] + listed
o += ["", "", "THEIR LICENCES", ""]
for k in sorted(texts, key=lambda k: (-len(who[k]), who[k][0].lower())):
    names = sorted(set(who[k]), key=str.lower)
    o += ["=" * 78, "For: " + ", ".join(names), "=" * 78, "", texts[k], "", ""]
if bare:
    o += ["=" * 78, "These name their licence in the list above and bring no text of their own: " + ", ".join(bare), ""]
t = "\n".join(o)
open(os.path.join(here, "LICENCES.txt"), "w", encoding="utf-8").write(t)
open(os.path.join(here, "app/src/licences.gz"), "wb").write(gzip.compress(t.encode(), 9, mtime=0))
print(f"{len(listed)} libraries, {len(texts)} different texts, {len(bare)} without a text, {len(t) // 1000} KB")
odd = [l for l in listed if not re.search(r"MIT|Apache|BSD|ISC|Zlib|Unlicense|CC0|0BSD|BSL|Unicode|MPL|OFL|CDLA", l)]
print("to look at:", odd)
for w in ("MPL", "OFL", "CDLA", "LGPL", "GPL"):
    print(w, [l for l in listed if w in l and not re.search(r"MIT|Apache", l)])
